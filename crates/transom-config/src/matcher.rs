//! Finds the bind for what is pressed.

use std::{sync::Arc, time::Duration};

use transom_core::Direction;
use xkbcommon::xkb::Keysym;

use crate::{
    binds::{Bind, Binds, Command},
    keys::{Modifiers, Stroke, Trigger},
};

/// Something that the user pressed or turned.
#[derive(Debug, Clone, Copy)]
pub enum Press<'a> {
    /// A key.
    Key {
        /// Its XKB code.
        code: u32,
        /// The symbols by which a bind can name it, the most fitting one
        /// first. That is the symbol without modifiers in the active
        /// keyboard layout, and then the one of a Latin layout, so that
        /// letters work in every layout.
        symbols: &'a [Keysym],
    },
    /// A mouse button, by its Linux code.
    Button(u32),
    /// One step of a wheel.
    Scroll(Direction),
}

/// Something that can be held and released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// A key, by its XKB code.
    Key(u32),
    /// A mouse button, by its Linux code.
    Button(u32),
}

/// What to do with something that was pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// No bind wants it, so it goes to the window.
    Pass,
    /// It belongs to a bind that has nothing to do now. The window must not
    /// see it.
    Take,
    /// The window must not see it, and these commands are to be done in their
    /// order. The matcher has already changed its mode.
    Run(Arc<[Command]>),
}

/// How fast binds repeat while their keys are held.
#[derive(Debug, Clone, Copy)]
pub struct Repeat {
    /// The time until the first repetition.
    pub delay: Duration,
    /// The time between two repetitions.
    pub interval: Duration,
}

/// Compares what is pressed with the binds. It knows the active mode, the
/// chord that was begun, and which keys a window must not see the release of.
///
/// It has no clock. Every time is the time since any fixed moment, and may
/// not go backwards.
#[derive(Debug)]
pub struct Matcher {
    binds: Binds,
    repeat: Repeat,
    locked: bool,
    mode: Option<ActiveMode>,
    /// The strokes of a chord that was begun.
    chord: Vec<Stroke>,
    /// When the chord is given up.
    chord_end: Duration,
    /// Everything held whose press was not passed on.
    taken: Vec<Held>,
    repeating: Option<Repeating>,
    /// What cannot run yet, and until when.
    cooling: Vec<(Arc<[Command]>, Duration)>,
}

#[derive(Debug)]
struct ActiveMode {
    name: String,
    end: Option<Duration>,
}

#[derive(Debug)]
struct Repeating {
    held: Held,
    modifiers: Modifiers,
    commands: Arc<[Command]>,
    interval: Duration,
    next: Duration,
}

impl Matcher {
    /// Creates a matcher without an active mode.
    pub fn new(binds: Binds, repeat: Repeat) -> Self {
        Self {
            binds,
            repeat,
            locked: false,
            mode: None,
            chord: Vec::new(),
            chord_end: Duration::ZERO,
            taken: Vec::new(),
            repeating: None,
            cooling: Vec::new(),
        }
    }

    /// Uses other binds. What is held stays held, so that no window sees the
    /// release of a key without its press. The mode and the chord end.
    pub fn configure(&mut self, binds: Binds, repeat: Repeat, now: Duration) {
        self.binds = binds;
        self.repeat = repeat;
        self.cooling.clear();
        self.set_mode(None, now);
    }

    /// Whether the user can take the keys back from a window that has all of
    /// them. Without that, no window should get them.
    pub fn has_way_out(&self) -> bool {
        let mut commands = self.binds.main.iter().flat_map(|bind| bind.commands.iter());
        commands.any(|command| *command == Command::ToggleInhibit)
    }

    /// Whether something is held that no window knows about.
    pub fn holds_back(&self) -> bool {
        !self.taken.is_empty()
    }

    /// The name of the active mode.
    pub fn mode(&self) -> Option<&str> {
        self.mode.as_ref().map(|mode| mode.name.as_str())
    }

    /// Whether a chord was begun and waits for its next keys.
    pub fn is_waiting(&self) -> bool {
        !self.chord.is_empty()
    }

    /// Whether a press would belong to a bind or to a chord that waits. Nothing
    /// changes by asking.
    pub fn wants(&self, press: Press<'_>, modifiers: Modifiers, inhibited: bool) -> bool {
        self.is_waiting() || self.find(press, modifiers, inhibited).is_some()
    }

    /// Handles a press. `modifiers` are those held at that moment, without
    /// the pressed key itself. `inhibited` says that the focused window gets
    /// the keys of binds. The binds of a mode work even then, because the user
    /// chose the mode and has to be able to leave it.
    pub fn press(
        &mut self,
        press: Press<'_>,
        modifiers: Modifiers,
        inhibited: bool,
        now: Duration,
    ) -> Answer {
        self.expire(now);
        if let Some(mode) = &mut self.mode {
            let timeout = self.binds.modes[&mode.name].timeout;
            mode.end = timeout.map(|timeout| now + timeout);
        }
        let is_modifier = matches!(press, Press::Key { symbols: [first, ..], .. }
            if first.is_modifier_key());
        if !is_modifier {
            self.repeating = None;
        }
        let answer = match self.find(press, modifiers, inhibited) {
            Some((stroke, bind)) if bind.keys.len() > self.chord.len() + 1 => {
                self.chord.push(stroke);
                self.chord_end = now + self.binds.chord_timeout;
                Answer::Take
            }
            Some((stroke, bind)) => {
                let bind = bind.clone();
                self.chord.clear();
                self.run(&bind, press.held(), stroke.modifiers, now)
            }
            None if self.chord.is_empty() => Answer::Pass,
            None => {
                if !is_modifier {
                    self.chord.clear();
                }
                Answer::Take
            }
        };
        if answer != Answer::Pass
            && let Some(held) = press.held()
        {
            self.take(held);
        }
        answer
    }

    /// Keeps something that was pressed from the window, although no bind wants
    /// it.
    pub fn take(&mut self, held: Held) {
        if !self.taken.contains(&held) {
            self.taken.push(held);
        }
    }

    /// Handles a release. `modifiers` are those still held after it.
    ///
    /// Returns whether the window may see it, which is the case when it saw
    /// the press.
    pub fn release(&mut self, held: Held, modifiers: Modifiers) -> bool {
        self.repeating
            .take_if(|repeating| repeating.held == held || !modifiers.include(repeating.modifiers));
        match self.taken.iter().position(|taken| *taken == held) {
            Some(index) => {
                self.taken.swap_remove(index);
                false
            }
            None => true,
        }
    }

    /// When to call [`advance`](Self::advance) next, if nothing is pressed or
    /// released before.
    pub fn deadline(&self) -> Option<Duration> {
        let chord = self.is_waiting().then_some(self.chord_end);
        let mode = self.mode.as_ref().and_then(|mode| mode.end);
        let repeat = self.repeating.as_ref().map(|repeating| repeating.next);
        [chord, mode, repeat].into_iter().flatten().min()
    }

    /// Lets time pass. Gives up a chord or a mode whose time is over, and
    /// returns the commands of a bind that repeats now. Repetitions that were
    /// missed are left out.
    pub fn advance(&mut self, now: Duration) -> Option<Arc<[Command]>> {
        self.expire(now);
        let repeating = self.repeating.as_mut()?;
        if now < repeating.next {
            return None;
        }
        repeating.next = now + repeating.interval;
        let commands = Arc::clone(&repeating.commands);
        self.change_mode(&commands, now);
        Some(commands)
    }

    /// Makes a mode active, or the main binds with `None`. Returns whether
    /// the mode exists. Without it nothing changes.
    pub fn set_mode(&mut self, name: Option<&str>, now: Duration) -> bool {
        let mode = match name {
            None => None,
            Some(name) => {
                let Some(mode) = self.binds.modes.get(name) else {
                    return false;
                };
                Some(ActiveMode {
                    name: name.to_owned(),
                    end: mode.timeout.map(|timeout| now + timeout),
                })
            }
        };
        self.mode = mode;
        self.chord.clear();
        self.repeating = None;
        true
    }

    /// Says whether the session is locked. Then only the binds that allow it
    /// work, and no mode is active.
    pub fn set_locked(&mut self, locked: bool, now: Duration) {
        self.locked = locked;
        self.set_mode(None, now);
    }

    fn expire(&mut self, now: Duration) {
        if self.is_waiting() && self.chord_end <= now {
            self.chord.clear();
        }
        let mode_end = self.mode.as_ref().and_then(|mode| mode.end);
        if mode_end.is_some_and(|end| end <= now) {
            self.set_mode(None, now);
        }
        self.cooling.retain(|(_, end)| *end > now);
    }

    /// The bind that the press completes or continues.
    fn find(
        &self,
        press: Press<'_>,
        modifiers: Modifiers,
        inhibited: bool,
    ) -> Option<(Stroke, &Bind)> {
        let binds = match &self.mode {
            Some(mode) => &self.binds.modes[&mode.name].binds,
            None => &self.binds.main,
        };
        let find = |trigger| {
            let stroke = Stroke { modifiers, trigger };
            let bind = binds.iter().find(|bind| {
                (bind.when_locked || !self.locked)
                    && !(bind.inhibitable && inhibited && self.mode.is_none())
                    && bind
                        .keys
                        .strip_prefix(self.chord.as_slice())
                        .is_some_and(|rest| rest.first() == Some(&stroke))
            })?;
            Some((stroke, bind))
        };
        match press {
            Press::Key { code, symbols } => find(Trigger::Code(code)).or_else(|| {
                let mut symbols = symbols.iter().copied();
                symbols.find_map(|symbol| find(Trigger::Symbol(symbol)))
            }),
            Press::Button(code) => find(Trigger::Button(code)),
            Press::Scroll(direction) => find(Trigger::Scroll(direction)),
        }
    }

    fn run(
        &mut self,
        bind: &Bind,
        held: Option<Held>,
        modifiers: Modifiers,
        now: Duration,
    ) -> Answer {
        let cooling = |(commands, _): &(Arc<[Command]>, _)| Arc::ptr_eq(commands, &bind.commands);
        if self.cooling.iter().any(cooling) {
            return Answer::Take;
        }
        if !bind.cooldown.is_zero() {
            let end = now + bind.cooldown;
            self.cooling.push((Arc::clone(&bind.commands), end));
        }
        if let Some(held) = held.filter(|_| bind.repeat) {
            self.repeating = Some(Repeating {
                held,
                modifiers,
                commands: Arc::clone(&bind.commands),
                interval: self.repeat.interval.max(bind.cooldown),
                next: now + self.repeat.delay.max(bind.cooldown),
            });
        }
        self.change_mode(&bind.commands, now);
        Answer::Run(Arc::clone(&bind.commands))
    }

    fn change_mode(&mut self, commands: &[Command], now: Duration) {
        for command in commands {
            match command {
                Command::EnterMode(name) => {
                    self.set_mode(Some(name), now);
                }
                Command::LeaveMode => {
                    self.set_mode(None, now);
                }
                _ => {}
            }
        }
    }
}

impl Press<'_> {
    fn held(self) -> Option<Held> {
        match self {
            Self::Key { code, .. } => Some(Held::Key(code)),
            Self::Button(code) => Some(Held::Button(code)),
            Self::Scroll(_) => None,
        }
    }
}

#[cfg(test)]
#[path = "matcher_tests.rs"]
mod tests;
