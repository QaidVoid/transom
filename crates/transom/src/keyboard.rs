//! The way of a key: to a bind, or to the window that has the keyboard.

use std::{
    io, sync::PoisonError, sync::atomic::AtomicBool, sync::atomic::Ordering, time::Duration,
};

use smithay::{
    backend::input::{InputTime, KeyState},
    input::{
        Seat, SeatHandler, SeatState,
        keyboard::{
            KeyboardHandle, KeyboardSource, Keycode, KeymapFile, KeymapFileId, Keysym,
            KeysymHandle, Layout, LedState, ModifiersState, XkbConfig, xkb,
        },
        pointer::CursorImageStatus,
    },
    reexports::wayland_server::{
        Client, DisplayHandle, Resource,
        protocol::{
            wl_keyboard::{self, WlKeyboard},
            wl_surface::WlSurface,
        },
    },
    utils::{IsAlive, SERIAL_COUNTER},
    wayland::{
        compositor::with_states,
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState,
            KeyboardShortcutsInhibitor, KeyboardShortcutsInhibitorSeat,
        },
    },
};
use tracing::{debug, warn};
use transom_config::{
    Answer, Binds, Command, Config, Held, LayoutChoice, Matcher, Modifiers, Press,
};
use transom_core::{Action, Origin, Switch};

use crate::{compositor::State, control::Impossible, pick::Pick, ui, virtual_input::Doer};

/// The distance between the codes of the kernel and those of XKB.
pub(crate) const XKB_OFFSET: u32 = 8;

/// The keyboard of the user, and what the binds do with it.
#[derive(Debug)]
pub(crate) struct Keyboard {
    pub(crate) seat: Seat<State>,
    pub(crate) handle: KeyboardHandle<State>,
    pub(crate) matcher: Matcher,
    settings: transom_config::Keyboard,
    /// Whether the settings are those of a user, who may have chosen the active
    /// layout among them.
    is_configured: bool,
    /// The modifiers of the user that the window with the keyboard knows about.
    told: ModifiersState,
    /// The program whose keys the window with the keyboard heard last, unless
    /// that was the user.
    foreign: Option<Foreign>,
    /// The codes of the keys that the window with the keyboard believes to be
    /// down, and who pressed them. Nobody else has such a key at the same time.
    down: Vec<(u32, Doer)>,
    /// The symbols of the pressed key. It is kept only for its memory.
    symbols: Vec<Keysym>,
}

/// What the codes of keys mean.
#[derive(Debug, Clone)]
pub(crate) struct Voice {
    pub(crate) keymap: KeymapFile,
    pub(crate) modifiers: ModifiersState,
}

/// What a client believes because a program typed into it.
#[derive(Debug)]
struct Foreign {
    client: Client,
    keymap: KeymapFileId,
    modifiers: ModifiersState,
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
            foreign: None,
            down: Vec::new(),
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

    /// The modifiers that count for a button or a wheel. Those of a program count
    /// after it typed something, until the user does something.
    fn modifiers_for_pointer(&self, is_nested: bool) -> Modifiers {
        match &self.foreign {
            Some(foreign) => modifiers(&foreign.modifiers, false),
            None => modifiers(&self.handle.modifier_state(), is_nested),
        }
    }

    pub(crate) fn shift_and_ctrl(&self) -> [bool; 2] {
        let modifiers = self.modifiers_for_pointer(false);
        [modifiers.shift, modifiers.ctrl]
    }

    /// The number of the active layout, and the active mode of binds.
    pub(crate) fn present(&self) -> (usize, Option<&str>) {
        (self.layout(), self.matcher.mode())
    }

    /// The names of the layouts, as in the configuration.
    pub(crate) fn names_of_layouts(&self) -> Vec<String> {
        let layouts = self.settings.layouts.iter();
        layouts.map(|layout| layout.name.clone()).collect()
    }

    /// The binds in use.
    pub(crate) fn binds(&self) -> &Binds {
        self.matcher.binds()
    }

    /// Keeps the release of a key from the window, because it did not get the
    /// press.
    pub(crate) fn take_key(&mut self, code: u32) {
        self.matcher.take(Held::Key(code));
    }

    /// Finds out what to do about a button or a step of a wheel.
    pub(crate) fn press(&mut self, press: Press<'_>, is_nested: bool, now: Duration) -> Answer {
        let modifiers = self.modifiers_for_pointer(is_nested);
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
        let modifiers = self.modifiers_for_pointer(is_nested);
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
        self.press_key(code, before, now)
    }

    /// Finds out what to do about a key of a program. `code` belongs to no other
    /// key, and `symbols` are what the program calls it.
    pub(crate) fn decide_for_program(
        &mut self,
        code: u32,
        is_pressed: bool,
        symbols: &[Keysym],
        [before, after]: [Modifiers; 2],
        now: Duration,
    ) -> Answer {
        self.symbols.clear();
        self.symbols.extend_from_slice(symbols);
        if is_pressed {
            return self.press_key(code, before, now);
        }
        match self.matcher.release(Held::Key(code), after) {
            true => Answer::Pass,
            false => Answer::Take,
        }
    }

    fn press_key(&mut self, code: u32, modifiers: Modifiers, now: Duration) -> Answer {
        let is_inhibited = self.is_inhibited();
        let press = Press::Key {
            code,
            symbols: &self.symbols,
        };
        self.matcher.press(press, modifiers, is_inhibited, now)
    }

    /// Takes a key from those that the window with the keyboard believes to be
    /// down. Returns whether it was there.
    fn lift(&mut self, code: u32, doer: &Doer) -> bool {
        let mut down = self.down.iter();
        let index = down.position(|(it, by)| *it == code && by == doer);
        index.map(|index| self.down.swap_remove(index)).is_some()
    }

    /// The codes of the keys that the window with the keyboard believes to be
    /// down because of somebody.
    pub(crate) fn keys_of(&self, is_it: impl Fn(&Doer) -> bool) -> Vec<u32> {
        let down = self.down.iter().filter(|(_, doer)| is_it(doer));
        down.map(|(code, _)| *code).collect()
    }

    /// What the keys of the user mean at this moment.
    pub(crate) fn voice(&self) -> Voice {
        Voice {
            keymap: self.handle.keymap_file(),
            modifiers: self.handle.modifier_state(),
        }
    }

    /// Whether the user holds a key that the window with the keyboard does not
    /// know about.
    fn holds_back(&self) -> bool {
        let is_known = |key: &Keycode| {
            let mut down = self.down.iter();
            down.any(|(code, doer)| *code == key.raw() && *doer == Doer::User)
        };
        !self.handle.pressed_keys().iter().all(is_known)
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
        self.resume();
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
            self.writing.set_repeat(delay, rate);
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
        self.idle.note(now);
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
        let is_for_view = is_pressed && self.ui.takes_all();
        let mut event = None;
        let is_waking = is_pressed && self.wake_monitors(now);
        let answer = handle.input_intercept(
            KeyboardSource::MAIN,
            self,
            code,
            state,
            |state, after, key| {
                let is_escape = key.modified_sym() == Keysym::Escape;
                if is_pressed && is_escape && (state.carries() || state.pointer.pick == Pick::Open)
                {
                    state.keyboard.matcher.take(Held::Key(code.raw()));
                    is_cancelled = true;
                    return Answer::Take;
                }
                let terminal = terminal(key.modified_sym()).filter(|_| is_pressed && !is_nested);
                if terminal.is_some() {
                    state.keyboard.matcher.take(Held::Key(code.raw()));
                    state.terminal = terminal;
                    return Answer::Take;
                }
                if is_waking {
                    state.keyboard.matcher.take(Held::Key(code.raw()));
                    return Answer::Take;
                }
                if is_for_view {
                    event = ui::key_event(key.modified_sym(), after);
                    state.keyboard.matcher.take(Held::Key(code.raw()));
                    return Answer::Take;
                }
                let modifiers = [&before, after].map(|it| modifiers(it, is_nested));
                let answer = state.keyboard.decide(is_pressed, modifiers, &key, now);
                match is_pressed {
                    true => state.end_list(code.raw(), key.modified_sym(), answer, now),
                    false => answer,
                }
            },
        );
        match answer {
            None => return,
            Some((Answer::Pass, is_changed)) => {
                let after = self.keyboard.voice();
                let before = Voice {
                    modifiers: before,
                    ..after.clone()
                };
                let voices = [&before, &after];
                if !self.compose(&Doer::User, code.raw(), is_pressed, voices, now) {
                    self.pass_key(code, is_pressed, is_changed, now);
                }
                if is_pressed {
                    self.typed();
                }
            }
            Some((Answer::Take, _)) if is_cancelled && self.carries() => {
                self.cancel_carrying(now);
            }
            Some((Answer::Take, _)) if is_cancelled => self.pick_with(None, now),
            Some((Answer::Take, _)) => {}
            Some((Answer::Run(commands), _)) => self.run(&commands),
        }
        if is_for_view {
            self.key_for_view(event, now);
        }
        self.focus_keyboard();
        self.tell_modifiers();
        self.handle_drag();
    }

    /// Hides the list of binds because a key goes down. When that key is no
    /// bind, nobody else gets it.
    pub(crate) fn end_list(
        &mut self,
        code: u32,
        symbol: Keysym,
        answer: Answer,
        now: Duration,
    ) -> Answer {
        if symbol.is_modifier_key() || !self.ui.lists_binds() {
            return answer;
        }
        let is_about_list = |command: &Command| matches!(command, Command::ShowBinds(_));
        match &answer {
            Answer::Run(commands) if commands.iter().any(is_about_list) => return answer,
            Answer::Run(_) | Answer::Take => {}
            Answer::Pass => self.keyboard.take_key(code),
        }
        self.show_binds(Some(false), now);
        match answer {
            Answer::Pass => Answer::Take,
            answer => answer,
        }
    }

    /// Gives a key of the user to the window with the keyboard. That one does not
    /// learn that a key goes up when somebody else pressed the same one since.
    fn pass_key(&mut self, code: Keycode, is_pressed: bool, is_changed: bool, now: Duration) {
        if is_pressed {
            self.free_key(code.raw(), now);
            self.keyboard.down.push((code.raw(), Doer::User));
        } else if !self.keyboard.lift(code.raw(), &Doer::User) {
            return;
        }
        self.resume();
        let state = match is_pressed {
            true => KeyState::Pressed,
            false => KeyState::Released,
        };
        let serial = SERIAL_COUNTER.next_serial();
        let handle = self.keyboard.handle.clone();
        let focus = handle.current_focus();
        self.presses.note(serial, focus.as_ref(), now);
        handle.input_forward(self, code, state, serial, input_time(now), is_changed);
        if is_changed {
            self.keyboard.told = handle.modifier_state();
        }
    }

    /// Notes that the last key typed something, unless it is a modifier.
    pub(crate) fn typed(&mut self) {
        let mut symbols = self.keyboard.symbols.iter();
        if symbols.any(|symbol| symbol.is_modifier_key()) {
            return;
        }
        let focus = self.keyboard.handle.current_focus();
        self.presses.typed(focus.as_ref());
        if self.cursor.typed() {
            self.change_cursor();
        }
    }

    /// Gives a key of a program to the window with the keyboard. The voices are
    /// those before and after it.
    pub(crate) fn speak(
        &mut self,
        doer: &Doer,
        code: u32,
        is_pressed: bool,
        [before, after]: [&Voice; 2],
        now: Duration,
    ) {
        let is_known = !is_pressed && self.keyboard.lift(code, doer);
        if is_pressed {
            self.free_key(code, now);
        }
        if is_pressed || is_known {
            self.tell_voice(before);
            self.send_key(code, is_pressed, now);
        }
        if is_pressed {
            self.keyboard.down.push((code, doer.clone()));
        }
        self.tell_voice(after);
    }

    /// Lets go of a key that somebody holds, before another one presses it.
    pub(crate) fn free_key(&mut self, code: u32, now: Duration) {
        let mut down = self.keyboard.down.iter();
        let Some(index) = down.position(|(it, _)| *it == code) else {
            return;
        };
        let (_, doer) = self.keyboard.down.swap_remove(index);
        if doer == Doer::User {
            let handle = self.keyboard.handle.clone();
            let serial = SERIAL_COUNTER.next_serial();
            let time = input_time(now);
            handle.input_forward(self, code.into(), KeyState::Released, serial, time, false);
        } else {
            self.send_key(code, false, now);
        }
    }

    /// Tells the window with the keyboard about a key that is not one of the
    /// user.
    fn send_key(&mut self, code: u32, is_pressed: bool, now: Duration) {
        let focus = self.keyboard.handle.current_focus();
        let Some(client) = focus.as_ref().and_then(Resource::client) else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        self.presses.note(serial, focus.as_ref(), now);
        let state = match is_pressed {
            true => wl_keyboard::KeyState::Pressed,
            false => wl_keyboard::KeyState::Released,
        };
        let time = input_time(now).millis();
        for keyboard in self.keyboard.handle.client_keyboards(&client) {
            keyboard.key(serial.into(), time, code - XKB_OFFSET, state);
        }
    }

    /// Tells the window with the keyboard what the keys of a program mean, if it
    /// does not know that yet.
    pub(crate) fn tell_voice(&mut self, voice: &Voice) {
        let keyboard = &mut self.keyboard;
        let focus = keyboard.handle.current_focus();
        let Some(client) = focus.as_ref().and_then(Resource::client) else {
            return;
        };
        let (keymap, told) = match &keyboard.foreign {
            Some(foreign) => (foreign.keymap, foreign.modifiers),
            None => (keyboard.handle.keymap_file().id(), keyboard.told),
        };
        let is_other = voice.keymap.id() != keymap;
        let modifiers = voice.modifiers.serialized;
        if is_other || modifiers != told.serialized {
            let serial = SERIAL_COUNTER.next_serial().into();
            for keyboard in keyboard.handle.client_keyboards(&client) {
                if is_other {
                    send_keymap(&voice.keymap, &keyboard);
                }
                keyboard.modifiers(
                    serial,
                    modifiers.depressed,
                    modifiers.latched,
                    modifiers.locked,
                    modifiers.layout_effective,
                );
            }
        }
        keyboard.foreign = Some(Foreign {
            client,
            keymap: voice.keymap.id(),
            modifiers: voice.modifiers,
        });
    }

    /// Lets the client that heard a program last hear the user again. Returns
    /// whether there was one.
    pub(crate) fn resume(&mut self) -> bool {
        let Some(foreign) = self.keyboard.foreign.take() else {
            return false;
        };
        let handle = self.keyboard.handle.clone();
        let keymap = handle.keymap_file();
        if keymap.id() != foreign.keymap {
            for keyboard in handle.client_keyboards(&foreign.client) {
                send_keymap(&keymap, &keyboard);
            }
        }
        handle.advertise_modifier_state(self);
        self.keyboard.told = handle.modifier_state();
        true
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
            if matches!(
                command,
                Command::EnterMode(_) | Command::LeaveMode | Command::Drag(_)
            ) {
                continue;
            }
            if let Err(reason) = self.execute(command, Origin::User, self.windows.now()) {
                debug!(%reason, ?command, "a bind did nothing");
            }
        }
    }

    /// Does one thing that somebody asked for.
    ///
    /// # Errors
    ///
    /// Fails when it is not possible. Nothing happens then.
    pub(crate) fn execute(
        &mut self,
        command: &Command,
        origin: Origin,
        now: Duration,
    ) -> Result<(), Impossible> {
        match command {
            Command::Model(action) => {
                if matches!(action, Action::Focus { .. } | Action::FocusWindow(_)) {
                    self.layers.focus(None, &self.windows);
                }
                self.windows.act(action.clone(), origin)?;
            }
            Command::Start(start) => self.starts.push((start.clone(), None)),
            Command::UseLayout(choice) => self.choose_layout(choice)?,
            Command::ToggleInhibit => self.toggle_inhibit(),
            Command::FreePointer => self.free_pointer(now),
            Command::TurnMonitorsOff => self.turn_monitors_off(),
            Command::ChangeOutput {
                output,
                change,
                confirm,
            } => self.change_output(output, *change, *confirm, now)?,
            Command::KeepOutputs => self.monitors.keep(),
            Command::RestoreOutputs => self.monitors.restore(),
            Command::CreateVirtualOutput { name, mode, scale } => {
                self.create_virtual_output(name, *mode, *scale, now)?;
            }
            Command::RemoveVirtualOutput(name) => self.remove_virtual_output(name, now)?,
            Command::ReturnPointer => self.leave_virtual_outputs(origin, now)?,
            Command::ShowBinds(switch) => {
                let is_shown = match switch {
                    Switch::On => Some(true),
                    Switch::Off => Some(false),
                    Switch::Toggle => None,
                };
                self.show_binds(is_shown, now);
            }
            Command::Quit { ask } => self.quit(*ask, now),
            Command::EnterMode(name) => {
                if !self.keyboard.matcher.set_mode(Some(name), now) {
                    return Err(Impossible::NoMode(name.clone()));
                }
            }
            Command::LeaveMode => {
                self.keyboard.matcher.set_mode(None, now);
            }
            Command::Drag(_) => return Err(Impossible::NeedsButton),
        }
        Ok(())
    }

    fn choose_layout(&mut self, choice: &LayoutChoice) -> Result<(), Impossible> {
        let layouts = &self.keyboard.settings.layouts;
        let active = self.keyboard.layout();
        let layout = match choice {
            LayoutChoice::Next => Some((active + 1) % layouts.len()),
            LayoutChoice::Previous => Some((active + layouts.len() - 1) % layouts.len()),
            LayoutChoice::Named(name) => layouts.iter().position(|it| it.name == *name),
        };
        self.use_layout(layout.ok_or(Impossible::NoLayout)?);
        Ok(())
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
        let owner = match self.lock.is_open() {
            true => self.popups.focused().or(self.holder()),
            false => self.lock_focus(),
        };
        let owner = owner.cloned();
        let present = handle.current_focus();
        let is_kept =
            self.lock.is_open() && self.carries() && present.as_ref().is_some_and(IsAlive::alive);
        if present != owner && !is_kept {
            self.give_keyboard(owner);
        }
        self.follow_writing();
    }

    /// The panel or window that has the keyboard, apart from popups.
    pub(crate) fn holder(&self) -> Option<&WlSurface> {
        self.layers
            .focused(&self.windows)
            .or(self.windows.focused())
    }

    fn give_keyboard(&mut self, owner: Option<WlSurface>) {
        self.resume();
        self.keyboard.down.retain(|(_, doer)| *doer == Doer::User);
        self.offer_selections(owner.as_ref());
        let handle = self.keyboard.handle.clone();
        handle.set_focus(self, owner, SERIAL_COUNTER.next_serial());
        self.keyboard.told = handle.modifier_state();
    }

    /// Tells the focused window about modifiers that changed with a key that
    /// it did not see. While a chord waits, it learns nothing.
    pub(crate) fn tell_modifiers(&mut self) {
        let voice = self.keyboard.voice();
        let is_told = voice.modifiers.serialized == self.keyboard.told.serialized;
        if !self.keyboard.matcher.is_waiting() && !self.tell_method(&Doer::User, &voice) && !is_told
        {
            self.hear_user();
        }
    }

    /// Lets the window with the keyboard know the keymap and the modifiers of
    /// the user, whoever it heard last.
    pub(crate) fn hear_user(&mut self) {
        let modifiers = self.keyboard.handle.modifier_state();
        if !self.resume() && modifiers.serialized != self.keyboard.told.serialized {
            let handle = self.keyboard.handle.clone();
            handle.advertise_modifier_state(self);
            self.keyboard.told = modifiers;
        }
    }

    /// Follows a client that begins to listen to the keyboard. When it has the
    /// focus, it was told about every key that is held, also about those that
    /// it will not see the release of. This tells it again without them.
    pub(crate) fn listens(&mut self, client: &Client) {
        let focus = self.keyboard.handle.current_focus();
        let is_wrong = self.keyboard.holds_back()
            && focus.as_ref().and_then(Resource::client).as_ref() == Some(client);
        if is_wrong {
            self.give_keyboard(None);
            self.give_keyboard(focus);
        }
    }
}

fn send_keymap(keymap: &KeymapFile, keyboard: &WlKeyboard) {
    if let Err(error) = keymap.send(keyboard) {
        warn!(%error, "a client could not get a keymap");
    }
}

/// The time as clients learn it.
pub(crate) fn input_time(now: Duration) -> InputTime {
    InputTime::from_micros(u64::try_from(now.as_micros()).unwrap_or(0))
}

/// The number of the terminal that a key switches to, as `Ctrl+Alt+F2` does.
fn terminal(symbol: Keysym) -> Option<i32> {
    let first = Keysym::XF86_Switch_VT_1.raw();
    let index = symbol
        .raw()
        .checked_sub(first)
        .filter(|index| *index < 12)?;
    i32::try_from(index + 1).ok()
}

/// The modifiers as binds see them. In a window of another session, Super
/// belongs to that session, so Super and Alt change places.
pub(crate) fn modifiers(state: &ModifiersState, is_nested: bool) -> Modifiers {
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
        if self.pointer.drag.is_none() && self.pointer.pick != Pick::Open {
            self.cursor.set_image(image);
            self.change_cursor();
        }
    }

    fn led_state_changed(&mut self, _: &Seat<Self>, lights: LedState) {
        self.devices.set_lights(lights);
    }
}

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
