//! The way of a key: to a bind, or to the window that has the keyboard.

use std::{
    io, sync::PoisonError, sync::atomic::AtomicBool, sync::atomic::Ordering, time::Duration,
};

use smithay::{
    backend::input::{InputTime, KeyState},
    input::{
        Seat, SeatHandler, SeatState,
        keyboard::{
            KeyboardHandle, KeyboardSource, Keycode, Keysym, KeysymHandle, Layout, ModifiersState,
            XkbConfig, xkb,
        },
        pointer::CursorImageStatus,
    },
    reexports::wayland_server::{Client, DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    utils::{IsAlive, SERIAL_COUNTER},
    wayland::{
        compositor::with_states,
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState,
            KeyboardShortcutsInhibitor, KeyboardShortcutsInhibitorSeat,
        },
        pointer_constraints::PointerConstraintsHandler,
    },
};
use tracing::warn;
use transom_config::{Answer, Command, Config, Held, LayoutChoice, Matcher, Modifiers, Press};
use transom_core::{Action, Origin};

use crate::compositor::State;

/// The distance between the codes of the kernel and those of XKB.
pub(crate) const XKB_OFFSET: u32 = 8;

/// The keyboard of the user, and what the binds do with it.
#[derive(Debug)]
pub(crate) struct Keyboard {
    pub(crate) seat: Seat<State>,
    pub(crate) handle: KeyboardHandle<State>,
    matcher: Matcher,
    settings: transom_config::Keyboard,
    /// Whether the settings are those of a user, who may have chosen the active
    /// layout among them.
    is_configured: bool,
    /// The modifiers that the window with the keyboard knows about.
    told: ModifiersState,
    /// The symbols of the pressed key. It is kept only for its memory.
    symbols: Vec<Keysym>,
}

/// Marks a surface from which the user took the keys of the binds back.
#[derive(Debug, Default)]
struct KeysTakenBack(AtomicBool);

impl Keyboard {
    /// Offers a keyboard with the settings of `config`.
    pub(crate) fn new(
        seats: &mut SeatState<State>,
        display: &DisplayHandle,
        config: Config,
    ) -> io::Result<Self> {
        let settings = config.keyboard;
        let mut seat = seats.new_wl_seat(display, "seat0");
        let names = XkbConfig {
            layout: "us",
            options: Some(String::new()),
            ..XkbConfig::default()
        };
        let (delay, rate) = repeat(&settings);
        let flags = xkb::CONTEXT_NO_ENVIRONMENT_NAMES;
        let handle = seat
            .add_keyboard_with_context_flags(names, delay, rate, flags)
            .map_err(io::Error::other)?;
        Ok(Self {
            seat,
            handle,
            matcher: Matcher::new(config.binds, settings.repeat()),
            settings,
            is_configured: false,
            told: ModifiersState::default(),
            symbols: Vec::new(),
        })
    }

    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.matcher.deadline()
    }

    /// The place of the active layout in the settings.
    fn layout(&self) -> usize {
        let layout = self.handle.modifier_state().serialized.layout_effective;
        usize::try_from(layout).unwrap_or_default()
    }

    /// The object with which the focused window asked for the keys of binds.
    fn inhibitor(&self) -> Option<KeyboardShortcutsInhibitor> {
        let surface = self.handle.current_focus()?;
        self.seat.keyboard_shortcuts_inhibitor_for_surface(&surface)
    }

    fn is_inhibited(&self) -> bool {
        let inhibitor = self.inhibitor();
        inhibitor.is_some_and(|it| it.is_active()) && self.matcher.has_way_out()
    }

    /// Finds out what to do about a button or a step of a wheel.
    pub(crate) fn press(&mut self, press: Press<'_>, is_nested: bool, now: Duration) -> Answer {
        let modifiers = modifiers(&self.handle.modifier_state(), is_nested);
        let is_inhibited = self.is_inhibited();
        self.matcher.press(press, modifiers, is_inhibited, now)
    }

    /// Whether a window may see that a button goes up.
    pub(crate) fn release_button(&mut self, code: u32, is_nested: bool) -> bool {
        let modifiers = modifiers(&self.handle.modifier_state(), is_nested);
        self.matcher.release(Held::Button(code), modifiers)
    }

    /// Whether a button or a step of a wheel would belong to a bind.
    pub(crate) fn wants(&self, press: Press<'_>, is_nested: bool) -> bool {
        let modifiers = modifiers(&self.handle.modifier_state(), is_nested);
        self.matcher.wants(press, modifiers, self.is_inhibited())
    }

    /// Finds out what to do about a key. `before` are the modifiers without
    /// it, and `after` those with it.
    fn decide(
        &mut self,
        is_pressed: bool,
        [before, after]: [Modifiers; 2],
        key: &KeysymHandle<'_>,
        now: Duration,
    ) -> Answer {
        let keycode = key.raw_code();
        let code = keycode.raw();
        if !is_pressed {
            return match self.matcher.release(Held::Key(code), after) {
                true => Answer::Pass,
                false => Answer::Take,
            };
        }
        self.symbols.clear();
        {
            let xkb = key.xkb().lock().unwrap_or_else(PoisonError::into_inner);
            let active = xkb.active_layout();
            let mut add = |layout| {
                let symbols = xkb.raw_syms_for_key_in_layout(keycode, layout);
                self.symbols.extend_from_slice(symbols);
            };
            add(active);
            let mut layouts = (0..).map(Layout).zip(&self.settings.layouts);
            let is_latin = layouts
                .clone()
                .any(|(layout, it)| layout == active && it.is_latin);
            let latin = layouts.find(|(_, it)| it.is_latin);
            if let Some((latin, _)) = latin.filter(|_| !is_latin) {
                add(latin);
            }
        }
        let is_inhibited = self.is_inhibited();
        let press = Press::Key {
            code,
            symbols: &self.symbols,
        };
        self.matcher.press(press, before, is_inhibited, now)
    }
}

/// The delay in milliseconds and the rate, as the protocol wants them.
fn repeat(settings: &transom_config::Keyboard) -> (i32, i32) {
    let delay = settings.repeat_delay.as_millis();
    let [delay, rate] = [delay, settings.repeat_rate.into()]
        .map(|number| i32::try_from(number).unwrap_or(i32::MAX));
    (delay, rate)
}

impl State {
    /// Uses the binds, layouts and other settings of another configuration.
    /// The active layout stays when the user can have chosen it and there is
    /// still one with its name.
    pub(crate) fn configure_keyboard(&mut self, config: &Config, now: Duration) {
        let keyboard = &mut self.keyboard;
        let new = &config.keyboard;
        keyboard
            .matcher
            .configure(config.binds.clone(), new.repeat(), now);
        let layout = keyboard.layout();
        let old = std::mem::replace(&mut keyboard.settings, new.clone());
        let was_configured = std::mem::replace(&mut keyboard.is_configured, true);
        let handle = keyboard.handle.clone();
        let (delay, rate) = repeat(new);
        if repeat(&old) != (delay, rate) {
            handle.change_repeat_info(rate, delay);
        }
        let locks = handle.modifier_state();
        let num_lock = match old.num_lock == new.num_lock {
            true => locks.num_lock,
            false => new.num_lock,
        };
        if old.keymap != new.keymap {
            if let Err(error) = handle.set_keymap_from_string(self, new.keymap.clone()) {
                warn!(%error, "the keyboard layouts could not be changed");
                self.keyboard.settings = old;
                return;
            }
            let layout = old.layouts.get(layout).filter(|_| was_configured);
            let name = layout.map(|layout| &layout.name);
            let place = new.layouts.iter().position(|it| Some(&it.name) == name);
            self.lock_modifiers(locks.caps_lock, num_lock);
            self.use_layout(place.unwrap_or(0));
        } else if locks.num_lock != num_lock {
            self.lock_modifiers(locks.caps_lock, num_lock);
            self.use_layout(layout);
        }
    }

    /// Sets the modifiers that stay without being held. The first layout is
    /// active afterwards.
    fn lock_modifiers(&mut self, caps_lock: bool, num_lock: bool) {
        let handle = &self.keyboard.handle;
        handle.set_modifier_state(ModifiersState {
            caps_lock,
            num_lock,
            ..handle.modifier_state()
        });
    }

    fn use_layout(&mut self, layout: usize) {
        let layout = Layout(u32::try_from(layout).unwrap_or_default());
        let handle = self.keyboard.handle.clone();
        handle.with_xkb_state(self, |mut xkb| xkb.set_layout(layout));
    }

    /// Handles a key that goes down or up. `code` is that of XKB.
    pub(crate) fn key(&mut self, code: Keycode, is_pressed: bool, now: Duration) {
        if code.raw() < XKB_OFFSET {
            return;
        }
        self.focus_keyboard();
        self.repeat_binds(now);
        let is_nested = self.is_nested();
        let handle = self.keyboard.handle.clone();
        let before = handle.modifier_state();
        let state = match is_pressed {
            true => KeyState::Pressed,
            false => KeyState::Released,
        };
        let mut is_cancelled = false;
        let answer = handle.input_intercept(
            KeyboardSource::MAIN,
            self,
            code,
            state,
            |state, after, key| {
                let is_escape = key.modified_sym() == Keysym::Escape;
                if is_pressed && is_escape && state.carries() {
                    state.keyboard.matcher.take(Held::Key(code.raw()));
                    is_cancelled = true;
                    return Answer::Take;
                }
                let modifiers = [&before, after].map(|it| modifiers(it, is_nested));
                state.keyboard.decide(is_pressed, modifiers, &key, now)
            },
        );
        match answer {
            None => return,
            Some((Answer::Pass, is_changed)) => {
                let time = input_time(now);
                let serial = SERIAL_COUNTER.next_serial();
                let focus = handle.current_focus();
                self.presses.note(serial, focus.as_ref(), now);
                handle.input_forward(self, code, state, serial, time, is_changed);
                if is_changed {
                    self.keyboard.told = handle.modifier_state();
                }
                let mut symbols = self.keyboard.symbols.iter();
                let is_modifier = symbols.any(|symbol| symbol.is_modifier_key());
                if is_pressed && !is_modifier {
                    self.presses.typed(focus.as_ref());
                    if self.cursor.typed() {
                        self.change_cursor();
                    }
                }
            }
            Some((Answer::Take, _)) if is_cancelled => self.cancel_carrying(now),
            Some((Answer::Take, _)) => {}
            Some((Answer::Run(commands), _)) => self.run(&commands),
        }
        self.focus_keyboard();
        self.tell_modifiers();
    }

    /// Lets go of every key, because nobody will say when they go up.
    pub(crate) fn release_keys(&mut self, now: Duration) {
        let mut held: Vec<_> = self.keyboard.handle.pressed_keys().into_iter().collect();
        held.sort_unstable();
        for code in held {
            self.key(code, false, now);
        }
    }

    /// Runs the bind whose keys are held, when it is time to do that again.
    /// Gives a chord up that nobody completed.
    pub(crate) fn repeat_binds(&mut self, now: Duration) {
        if let Some(commands) = self.keyboard.matcher.advance(now) {
            self.run(&commands);
        }
        self.tell_modifiers();
    }

    /// Does what a bind says. The matcher has changed the mode already, and
    /// only a button can drag a window.
    pub(crate) fn run(&mut self, commands: &[Command]) {
        for command in commands {
            match command {
                Command::Model(action) => {
                    if matches!(action, Action::Focus { .. } | Action::FocusWindow(_)) {
                        self.layers.focus(None, &self.windows);
                    }
                    self.windows.act(action.clone(), Origin::User);
                }
                Command::Start(start) => self.starts.push(start.clone()),
                Command::UseLayout(choice) => self.choose_layout(choice),
                Command::ToggleInhibit => self.toggle_inhibit(),
                Command::EnterMode(_) | Command::LeaveMode | Command::Drag(_) => {}
            }
        }
    }

    fn choose_layout(&mut self, choice: &LayoutChoice) {
        let layouts = &self.keyboard.settings.layouts;
        let active = self.keyboard.layout();
        let layout = match choice {
            LayoutChoice::Next => Some((active + 1) % layouts.len()),
            LayoutChoice::Previous => Some((active + layouts.len() - 1) % layouts.len()),
            LayoutChoice::Named(name) => layouts.iter().position(|it| it.name == *name),
        };
        if let Some(layout) = layout {
            self.use_layout(layout);
        }
    }

    /// Takes the keys of the binds back from the focused window, or lets it
    /// have them again. Nothing happens when it did not ask for them.
    fn toggle_inhibit(&self) {
        let Some(inhibitor) = self.keyboard.inhibitor() else {
            return;
        };
        let was_active = inhibitor.is_active();
        with_states(inhibitor.wl_surface(), |states| {
            let mark = states
                .data_map
                .get_or_insert_threadsafe(KeysTakenBack::default);
            mark.0.store(was_active, Ordering::Relaxed);
        });
        if was_active {
            inhibitor.inactivate();
        } else {
            inhibitor.activate();
        }
    }

    /// Gives the keyboard to the surface that should have it. While the pointer
    /// carries something, the surface that has it keeps it. Some programs forget
    /// what is dragged over them when they get the keyboard.
    pub(crate) fn focus_keyboard(&mut self) {
        self.layers.check_focus(&self.windows);
        self.check_grabs();
        let handle = &self.keyboard.handle;
        let owner = self.popups.focused().or(self.holder()).cloned();
        let present = handle.current_focus();
        let is_kept = self.carries() && present.as_ref().is_some_and(IsAlive::alive);
        if present != owner && !is_kept {
            self.give_keyboard(owner);
        }
    }

    /// The panel or window that has the keyboard, apart from popups.
    pub(crate) fn holder(&self) -> Option<&WlSurface> {
        self.layers
            .focused(&self.windows)
            .or(self.windows.focused())
    }

    fn give_keyboard(&mut self, owner: Option<WlSurface>) {
        self.offer_selections(owner.as_ref());
        let handle = self.keyboard.handle.clone();
        handle.set_focus(self, owner, SERIAL_COUNTER.next_serial());
        self.keyboard.told = handle.modifier_state();
    }

    /// Tells the focused window about modifiers that changed with a key that
    /// it did not see. While a chord waits, it learns nothing.
    pub(crate) fn tell_modifiers(&mut self) {
        let handle = self.keyboard.handle.clone();
        let modifiers = handle.modifier_state();
        if modifiers.serialized != self.keyboard.told.serialized
            && !self.keyboard.matcher.is_waiting()
        {
            handle.advertise_modifier_state(self);
            self.keyboard.told = modifiers;
        }
    }

    /// Follows a client that begins to listen to the keyboard. When it has the
    /// focus, it was told about every key that is held, also about those that
    /// it will not see the release of. This tells it again without them.
    pub(crate) fn listens(&mut self, client: &Client) {
        let focus = self.keyboard.handle.current_focus();
        let is_wrong = self.keyboard.matcher.holds_back()
            && focus.as_ref().and_then(Resource::client).as_ref() == Some(client);
        if is_wrong {
            self.give_keyboard(None);
            self.give_keyboard(focus);
        }
    }
}

/// The time as clients learn it.
pub(crate) fn input_time(now: Duration) -> InputTime {
    InputTime::from_micros(u64::try_from(now.as_micros()).unwrap_or(0))
}

/// The modifiers as binds see them. In a window of another session, Super
/// belongs to that session, so Super and Alt change places.
fn modifiers(state: &ModifiersState, is_nested: bool) -> Modifiers {
    let (logo, alt) = match is_nested {
        true => (state.alt, state.logo),
        false => (state.logo, state.alt),
    };
    Modifiers {
        logo,
        alt,
        alt_gr: state.iso_level3_shift,
        ctrl: state.ctrl,
        shift: state.shift,
    }
}

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seats
    }

    fn cursor_image(&mut self, _: &Seat<Self>, image: CursorImageStatus) {
        if self.pointer.drag.is_none() {
            self.cursor.set_image(image);
            self.change_cursor();
        }
    }
}

impl PointerConstraintsHandler for State {}

impl KeyboardShortcutsInhibitHandler for State {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.inhibitors
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        let was_taken_back = with_states(inhibitor.wl_surface(), |states| {
            let mark = states.data_map.get::<KeysTakenBack>();
            mark.is_some_and(|mark| mark.0.load(Ordering::Relaxed))
        });
        if self.keyboard.matcher.has_way_out() && !was_taken_back {
            inhibitor.activate();
        }
    }
}
