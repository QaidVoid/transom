//! The way of the pointer: to binds, or to what is below it.

use std::time::Duration;

use smithay::{
    backend::input::{
        Axis, AxisRelativeDirection, AxisSource, ButtonState, InputBackend, PointerAxisEvent,
    },
    input::{
        Seat,
        pointer::{AxisFrame, ButtonEvent, MotionEvent, PointerHandle},
        tablet::TabletSeatHandler,
    },
    reexports::wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, SERIAL_COUNTER, Serial},
};
use transom_config::{Answer, Command, Press};
use transom_core::{Direction, Input, OutputId, WindowId};

use crate::{
    compositor::{State, root},
    keyboard::input_time,
    pick::Pick,
    targets::{self, Hit},
    virtual_input::Doer,
};

/// One step of a wheel, in the units of the kernel.
const STEP: i32 = 120;

/// The most steps that count at once.
const MOST_STEPS: i32 = 10;

/// How far a window scrolls for one step of a wheel.
const STEP_DISTANCE: f64 = 15.0;

/// The pointer of the user, and what it does.
#[derive(Debug)]
pub(crate) struct Pointer {
    pub(crate) handle: PointerHandle<State>,
    /// The surface that has the pointer, and where it begins among the
    /// outputs.
    pub(crate) target: Option<Target>,
    /// The buttons whose press a client may know about.
    pub(crate) held: Vec<Held>,
    /// The buttons that are down, and who pressed them first. Until that one
    /// lets go, nobody else can press them.
    down: Vec<(u32, Doer)>,
    /// The button that holds a window which the user moves or resizes. Until it
    /// goes up, no client has the pointer.
    pub(crate) drag: Option<u32>,
    /// Whether Shift and Ctrl have been held since before the drag. They count
    /// only when they are pressed after it began.
    pub(crate) held_before: [bool; 2],
    /// Whether the next click picks a window for another program.
    pub(crate) pick: Pick,
    /// The client whose surfaces all get the pointer although a button is held,
    /// because it opened a menu with that one.
    roams: Option<Client>,
    /// What the model believes that the pointer is over.
    over: Option<(OutputId, Option<WindowId>)>,
    /// How far the wheel turned towards the next step, for each axis.
    turned: [i32; 2],
    /// The number of the last event with which a surface got the pointer.
    pub(crate) entered: Option<Serial>,
    /// The last place that a device gave which knows places and no distances.
    pub(crate) given: Option<Point<f64, Logical>>,
    /// The surface from which the user took the pointer back.
    pub(crate) freed: Option<WlSurface>,
}

type Target = (WlSurface, Point<f64, Logical>);

/// A button that is held.
#[derive(Debug)]
pub(crate) struct Held {
    code: u32,
    serial: Serial,
}

/// A movement of a wheel, or of fingers on a touchpad.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scroll {
    /// What moved.
    pub source: ScrollSource,
    /// The movement to the right.
    pub x: ScrollAxis,
    /// The movement downwards.
    pub y: ScrollAxis,
}

/// What a user scrolls with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScrollSource {
    /// A wheel, which turns in steps.
    #[default]
    Wheel,
    /// A wheel that is tilted to the side.
    WheelTilt,
    /// Fingers on a touchpad.
    Finger,
    /// Something else that has no steps.
    Continuous,
}

/// A movement along one axis.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScrollAxis {
    /// The distance in logical pixels.
    pub distance: f64,
    /// How far a wheel turned, where 120 is one step.
    pub turned: i32,
    /// Whether the content moves against the movement of the hand.
    pub is_inverted: bool,
    /// Whether the fingers were lifted.
    pub is_over: bool,
}

impl Scroll {
    /// A wheel that turned by this many steps to the right and downwards.
    pub fn steps(x: i32, y: i32) -> Self {
        let axis = |steps: i32| ScrollAxis {
            distance: f64::from(steps) * STEP_DISTANCE,
            turned: steps * STEP,
            ..ScrollAxis::default()
        };
        Self {
            source: ScrollSource::Wheel,
            x: axis(x),
            y: axis(y),
        }
    }

    pub(crate) fn from_event<B: InputBackend>(event: &impl PointerAxisEvent<B>) -> Self {
        let source = match event.source() {
            AxisSource::Wheel => ScrollSource::Wheel,
            AxisSource::WheelTilt => ScrollSource::WheelTilt,
            AxisSource::Finger => ScrollSource::Finger,
            AxisSource::Continuous => ScrollSource::Continuous,
        };
        let axis = |axis| {
            let distance = event.amount(axis);
            let turned = event.amount_v120(axis).unwrap_or(0.0);
            let most = f64::from(STEP * MOST_STEPS);
            #[expect(clippy::cast_possible_truncation, reason = "the number is small")]
            let steps = turned.round().clamp(-most, most) as i32;
            ScrollAxis {
                distance: distance.unwrap_or(turned / f64::from(STEP) * STEP_DISTANCE),
                turned: steps,
                is_inverted: event.relative_direction(axis) == AxisRelativeDirection::Inverted,
                is_over: source == ScrollSource::Finger && distance == Some(0.0),
            }
        };
        Self {
            source,
            x: axis(Axis::Horizontal),
            y: axis(Axis::Vertical),
        }
    }
}

impl Pointer {
    /// Offers a pointer.
    pub(crate) fn new(seat: &mut Seat<State>) -> Self {
        Self {
            handle: seat.add_pointer(),
            target: None,
            held: Vec::new(),
            down: Vec::new(),
            drag: None,
            held_before: [false; 2],
            pick: Pick::Idle,
            roams: None,
            over: None,
            turned: [0; 2],
            entered: None,
            given: None,
            freed: None,
        }
    }

    /// The button whose press had this number, when it is still held on a
    /// surface of the client.
    pub(crate) fn held_since(&self, serial: Serial, client: Option<&Client>) -> Option<u32> {
        let (holder, _) = self.target.as_ref()?;
        let mut held = self.held.iter();
        let held = held.find(|held| held.serial == serial)?;
        (holder.client().as_ref() == client).then_some(held.code)
    }

    /// Forgets which surface has the pointer, because none has it any more.
    pub(crate) fn let_go(&mut self) {
        self.target = None;
        self.roams = None;
    }
}

impl State {
    /// Puts the pointer at a place among the outputs, or at the nearest one that
    /// an output shows, and tells everybody who has to know.
    pub(crate) fn place_pointer(&mut self, location: Point<f64, Logical>, now: Duration) {
        let location = self.nearest(location);
        let old = self.cursor.location();
        self.wake_cursor(now);
        self.cursor.move_to(location);
        for screen in &mut self.screens {
            let is_near = |location| self.cursor.touches(screen.bounds(), location);
            if is_near(location) || old.is_some_and(is_near) {
                screen.change();
            }
        }
        self.follow_drag(location);
        self.point_at_ui(location, now);
        let (output, hit) = self.hit(location);
        let is_free = self.pointer.held.is_empty()
            && self.pointer.drag.is_none()
            && self.popups.owner().is_none();
        let over = output.map(|output| (output, hit.window));
        let target = self.target(hit.surface);
        self.point_at(target, location, now);
        if is_free && self.lock.is_open() && self.pointer.over != over {
            self.pointer.over = over;
            if let Some((output, window)) = over {
                self.windows.tell(Input::Pointer {
                    output,
                    window,
                    is_pressed: false,
                });
            }
        }
    }

    /// The nearest place that an output shows.
    pub(crate) fn nearest(&self, location: Point<f64, Logical>) -> Point<f64, Logical> {
        let places = self.screens.iter().map(|screen| {
            let mut area = screen.bounds();
            let pixel = 1.0 / screen.scale();
            area.size.w -= pixel;
            area.size.h -= pixel;
            let place = location.constrain(area);
            let distance = place - location;
            (place, distance.x.hypot(distance.y))
        });
        let nearest = places.min_by(|(_, a), (_, b)| a.total_cmp(b));
        nearest.map_or(location, |(place, _)| place)
    }

    /// What lies at a place in the frames that can be seen at this moment.
    pub(crate) fn hit(&self, location: Point<f64, Logical>) -> (Option<OutputId>, Hit) {
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| screen.bounds().contains(location));
        let Some(screen) = screen else {
            return (None, Hit::default());
        };
        if self.ui.takes_pointer(location) {
            return (Some(screen.id), Hit::default());
        }
        let start = screen.bounds().loc;
        let mut hit = screen.targets().hit(location - start);
        if let Some((_, origin)) = &mut hit.surface {
            *origin += start;
        }
        (Some(screen.id), hit)
    }

    /// The surface that gets the pointer when `below` is under it. While a
    /// button is held, that is the one on which it was pressed, or none when
    /// that one is gone. While a menu is open, only its client gets it, and
    /// while the user drags or picks a window, nobody does. What the user
    /// carries can go to every client that wants it.
    fn target(&self, below: Option<Target>) -> Option<Target> {
        if self.pointer.drag.is_some() || self.pointer.pick == Pick::Open {
            return None;
        }
        if let Some(carried) = &self.carried {
            let is_for = |(surface, _): &Target| {
                let client = surface.client();
                client.is_some_and(|client| carried.is_for(&client))
            };
            return below.filter(is_for);
        }
        let is_held = !self.pointer.held.is_empty() || self.is_locked();
        let roams = self.pointer.roams.clone().filter(|_| is_held);
        if roams.is_some() || !is_held {
            let owner = roams.or_else(|| self.popups.owner());
            let is_allowed = |(surface, _): &Target| {
                owner.is_none() || surface.client() == owner || self.is_suggestion(surface)
            };
            return below.filter(is_allowed);
        }
        let (holder, origin) = self.pointer.target.clone()?;
        if !targets::can_be_seen(&holder) {
            return None;
        }
        let present = self.origin_of(&holder);
        Some((holder, present.unwrap_or(origin)))
    }

    /// Whether a surface belongs to what the input method shows.
    fn is_suggestion(&self, surface: &WlSurface) -> bool {
        self.popups.suggestions.host_of(&root(surface)).is_some()
    }

    /// Where a surface that can be seen begins among the outputs.
    pub(crate) fn origin_of(&self, surface: &WlSurface) -> Option<Point<f64, Logical>> {
        self.screens.iter().find_map(|screen| {
            let origin = screen.targets().origin_of(surface)?;
            Some(origin + screen.bounds().loc)
        })
    }

    /// Finds out again what the pointer is over, because the outputs changed.
    pub(crate) fn aim(&mut self, now: Duration) {
        let Some(location) = self.cursor.location() else {
            return;
        };
        let (_, hit) = self.hit(location);
        let target = self.target(hit.surface);
        if target == self.pointer.target {
            return;
        }
        if self.is_locked() && target.is_some() {
            self.pointer.target = target;
        } else {
            self.point_at(target, location, now);
        }
    }

    /// Puts the pointer back on an output, because they changed their places.
    pub(crate) fn keep_pointer(&mut self) {
        if let Some(location) = self.cursor.location() {
            self.cursor.move_to(self.nearest(location));
            self.change_cursor();
        }
    }

    /// Tells the clients where the pointer is.
    pub(crate) fn point_at(
        &mut self,
        target: Option<Target>,
        location: Point<f64, Logical>,
        now: Duration,
    ) {
        let handle = self.pointer.handle.clone();
        let serial = SERIAL_COUNTER.next_serial();
        let time = input_time(now);
        let is_alive = |(surface, _): &Target| surface.is_alive();
        let had_it = self.pointer.target.as_ref().is_some_and(is_alive);
        if target.is_none() && had_it && handle.is_grabbed() && !self.carries() {
            handle.unset_grab(self, serial, time);
        }
        let surface = |target: &Option<Target>| target.as_ref().map(|(it, _)| it.id());
        if surface(&target) != surface(&self.pointer.target) {
            self.pointer.entered = Some(serial);
        }
        self.pointer.target.clone_from(&target);
        let event = MotionEvent {
            location,
            serial,
            time,
        };
        handle.motion(self, target, &event);
        handle.frame(self);
    }

    /// Lets the pointer go to every surface of a client that opens a menu, even
    /// though the button with which it was opened is still held.
    pub(crate) fn let_pointer_go(&mut self, client: Option<Client>, serial: Serial) {
        let holder = self.pointer.target.as_ref();
        let holder = holder.and_then(|(surface, _)| surface.client());
        if !self.pointer.held.is_empty() && holder.is_some() && holder == client {
            self.pointer.roams = client;
            let handle = self.pointer.handle.clone();
            handle.unset_grab(self, serial, input_time(self.windows.now()));
            handle.frame(self);
        }
    }

    /// Handles a button that goes down or up. `code` is that of the kernel.
    pub(crate) fn button(&mut self, code: u32, is_pressed: bool, doer: &Doer, now: Duration) {
        self.idle.note(now);
        let mut down = self.pointer.down.iter();
        if down.any(|(it, by)| *it == code && by != doer) {
            return;
        }
        self.pointer.down.retain(|(it, _)| *it != code);
        if is_pressed {
            self.pointer.down.push((code, doer.clone()));
        }
        if *doer == Doer::User {
            self.hear_user();
        }
        self.focus_keyboard();
        self.repeat_binds(now);
        self.wake_cursor(now);
        self.aim(now);
        let serial = SERIAL_COUNTER.next_serial();
        if self.passes(code, is_pressed, serial, now) {
            let state = match is_pressed {
                true => ButtonState::Pressed,
                false => ButtonState::Released,
            };
            let handle = self.pointer.handle.clone();
            let target = self.pointer.target.as_ref();
            self.presses
                .note(serial, target.map(|(surface, _)| surface), now);
            let event = ButtonEvent {
                serial,
                time: input_time(now),
                button: code,
                state,
            };
            handle.button(self, &event);
            handle.frame(self);
            self.finish_carrying(now);
            self.aim(now);
        }
        self.focus_keyboard();
        self.tell_modifiers();
    }

    /// Ends what the held buttons began. No client learns about their release,
    /// so none may have the pointer.
    pub(crate) fn forget_buttons(&mut self, now: Duration) {
        let handle = self.pointer.handle.clone();
        for held in std::mem::take(&mut self.pointer.held) {
            let event = ButtonEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time: input_time(now),
                button: held.code,
                state: ButtonState::Released,
            };
            handle.button(self, &event);
        }
        handle.frame(self);
    }

    /// Whether a button goes to a client and not to a bind. The first one that
    /// does also picks the window.
    fn passes(&mut self, code: u32, is_pressed: bool, serial: Serial, now: Duration) -> bool {
        let is_known = self.pointer.held.iter().any(|held| held.code == code);
        if !is_pressed {
            self.release_drag(code);
            self.pointer.held.retain(|held| held.code != code);
            self.press_on_ui(code, false, now);
            return self.keyboard.release_button(code, self.is_nested()) && is_known;
        }
        if is_known {
            return false;
        }
        if self.ui.takes_all() {
            self.press_on_ui(code, true, now);
            return false;
        }
        if self.pointer.pick == Pick::Open {
            self.pick_with(Some(code), now);
            return false;
        }
        match self
            .keyboard
            .press(Press::Button(code), self.is_nested(), now)
        {
            Answer::Pass if self.pointer.drag.is_some() || self.carries() => false,
            Answer::Pass if self.press_on_ui(code, true, now) => {
                self.dismiss_grabs();
                false
            }
            Answer::Pass => {
                let is_first = self.pointer.held.is_empty() && !self.is_locked();
                if is_first && self.lock.is_open() {
                    self.click(now);
                }
                self.pointer.freed = None;
                self.pointer.roams = None;
                self.pointer.held.push(Held { code, serial });
                true
            }
            Answer::Take => false,
            Answer::Run(commands) => {
                for command in commands.iter() {
                    if let Command::Drag(kind) = command {
                        self.drag_below(*kind, code, now);
                    }
                }
                self.run(&commands);
                false
            }
        }
    }

    /// Closes the menus that are not below the pointer, and picks the window or
    /// panel that is.
    pub(crate) fn click(&mut self, now: Duration) {
        let hit = self.cursor.location().map(|location| self.hit(location));
        let owner = self.popups.owner();
        let surface = hit.as_ref().and_then(|(_, hit)| hit.surface.as_ref());
        let is_beside = surface.is_some_and(|(surface, _)| self.is_suggestion(surface));
        let client = surface.and_then(|(surface, _)| surface.client());
        if owner.is_some() && client != owner && !is_beside {
            self.dismiss_grabs();
            self.aim(now);
        }
        if let Some((Some(output), hit)) = hit {
            self.windows.tell(Input::Pointer {
                output,
                window: hit.window,
                is_pressed: true,
            });
            self.layers.focus(hit.panel.as_ref(), &self.windows);
            self.focus_keyboard();
        }
    }

    /// Handles a wheel or fingers on a touchpad.
    pub(crate) fn scroll(&mut self, scroll: Scroll, doer: &Doer, now: Duration) {
        self.idle.note(now);
        if *doer == Doer::User {
            self.hear_user();
        }
        self.focus_keyboard();
        self.repeat_binds(now);
        self.wake_cursor(now);
        self.aim(now);
        let source = match scroll.source {
            ScrollSource::Wheel => AxisSource::Wheel,
            ScrollSource::WheelTilt => AxisSource::WheelTilt,
            ScrollSource::Finger => AxisSource::Finger,
            ScrollSource::Continuous => AxisSource::Continuous,
        };
        let mut frame = AxisFrame::new(input_time(now)).source(source);
        let mut is_empty = true;
        for (index, axis, part) in [
            (0, Axis::Horizontal, scroll.x),
            (1, Axis::Vertical, scroll.y),
        ] {
            let is_bound = part.turned != 0 && !self.ui.takes_all();
            if is_bound && self.turn(index, part.turned, now) {
                continue;
            }
            if part.is_over {
                frame = frame.stop(axis);
            } else if part.turned == 0 && part.distance == 0.0 {
                continue;
            }
            if part.turned != 0 {
                frame = frame.v120(axis, part.turned);
            }
            let direction = match part.is_inverted {
                true => AxisRelativeDirection::Inverted,
                false => AxisRelativeDirection::Identical,
            };
            frame = frame
                .value(axis, part.distance)
                .relative_direction(axis, direction);
            is_empty = false;
        }
        if !is_empty && !self.scroll_ui(&scroll, now) {
            let handle = self.pointer.handle.clone();
            handle.axis(self, frame);
            handle.frame(self);
        }
        self.focus_keyboard();
        self.tell_modifiers();
    }

    /// Runs the binds for a wheel that turned. Returns whether there is one,
    /// even when the wheel has not turned by a whole step yet.
    fn turn(&mut self, axis: usize, turned: i32, now: Duration) -> bool {
        let direction = match (axis, turned > 0) {
            (0, false) => Direction::Left,
            (0, true) => Direction::Right,
            (_, false) => Direction::Up,
            (_, true) => Direction::Down,
        };
        let press = Press::Scroll(direction);
        let is_nested = self.is_nested();
        let sum = &mut self.pointer.turned[axis];
        if !self.keyboard.wants(press, is_nested) {
            *sum = 0;
            return false;
        }
        if sum.signum() != turned.signum() {
            *sum = 0;
        }
        *sum += turned;
        let steps = (*sum / STEP).unsigned_abs();
        *sum %= STEP;
        for _ in 0..steps {
            if let Answer::Run(commands) = self.keyboard.press(press, is_nested, now) {
                self.run(&commands);
            }
        }
        true
    }

    /// Shows a hidden cursor again.
    fn wake_cursor(&mut self, now: Duration) {
        if self.cursor.elapse(now) | self.cursor.wake() {
            self.change_cursor();
        }
    }

    /// Lets every output draw that may show the cursor.
    pub(crate) fn change_cursor(&mut self) {
        let Some(location) = self.cursor.location() else {
            return;
        };
        for screen in &mut self.screens {
            if self.cursor.touches(screen.bounds(), location) {
                screen.change();
            }
        }
    }
}

impl TabletSeatHandler for State {
    type ToolFocus = WlSurface;
}
