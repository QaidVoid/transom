//! Hides the session until the program that locked it says that the user may have
//! it back.
//!
//! From the moment of the request, every new frame shows only what that program
//! draws, above an opaque area, and nothing else gets input. The program learns
//! that the session is locked when every output that a person can see shows such
//! a frame.

use std::time::Duration;

use smithay::{
    backend::renderer::{
        element::{Id, Kind, solid::SolidColorRenderElement},
        gles::GlesRenderer,
        utils::CommitCounter,
    },
    input::pointer::CursorImageStatus,
    output::Output,
    reexports::{
        wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1,
        wayland_server::{
            DisplayHandle, Resource,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        },
    },
    utils::{Point, Rectangle, Size},
    wayland::session_lock::{
        LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
    },
};
use tracing::{info, warn};
use transom_config::Start;
use transom_core::OutputId;

use crate::{
    compositor::State,
    pick::Pick,
    render::{self, Element},
    screen::Screen,
    targets::{Owner, Targets},
};

/// What is seen where the program that locks the session draws nothing. It is not
/// black, so that a monitor that shows it does not look as if it were off.
const PLAIN: [f32; 4] = [0.06, 0.07, 0.10, 1.0];

/// The least time between two starts of a program that locks the session.
const PAUSE: Duration = Duration::from_secs(5);

/// Whether the session can be used, and who decides that.
#[derive(Debug)]
pub(crate) struct Lock {
    manager: SessionLockManagerState,
    phase: Phase,
    covers: Vec<Cover>,
    /// Stands for the opaque area below the covers.
    plain: Id,
    /// The name of the program that is started when the last one died.
    program: Option<String>,
    /// The earliest time for that.
    next_start: Duration,
}

#[derive(Debug)]
enum Phase {
    Open,
    /// A program wants the session to be locked, and does not know yet that it
    /// is.
    Closing {
        locker: SessionLocker,
        /// Whether it took over from one that died.
        was_closed: bool,
    },
    Closed(ExtSessionLockV1),
    /// The program that locked the session died.
    Abandoned,
}

/// What the program that locks the session shows on an output.
#[derive(Debug)]
struct Cover {
    surface: LockSurface,
    output: OutputId,
}

impl Lock {
    /// Offers to lock the session to programs that may do that.
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        Self {
            manager: SessionLockManagerState::new::<State, _>(display, |_| true),
            phase: Phase::Open,
            covers: Vec::new(),
            plain: Id::new(),
            program: None,
            next_start: Duration::ZERO,
        }
    }

    /// Chooses the program that is started when the one that locked the session
    /// died.
    pub(crate) fn configure(&mut self, program: Option<&String>) {
        self.program = program.cloned();
    }

    /// Whether the session can be seen and used.
    pub(crate) fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Open)
    }

    /// The program that decides about the lock, while it is alive.
    fn owner(&self) -> Option<&ExtSessionLockV1> {
        let owner = match &self.phase {
            Phase::Open | Phase::Abandoned => None,
            Phase::Closing { locker, .. } => Some(locker.ext_session_lock()),
            Phase::Closed(lock) => Some(lock),
        };
        owner.filter(|lock| lock.is_alive())
    }

    /// When a program has to be started.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let is_missed = matches!(self.phase, Phase::Abandoned) && self.program.is_some();
        is_missed.then_some(self.next_start)
    }

    /// Everything that the program shows, on all outputs.
    pub(crate) fn all(&self) -> impl Iterator<Item = &WlSurface> {
        self.covers.iter().map(|cover| cover.surface.wl_surface())
    }

    /// What the program shows on an output.
    pub(crate) fn surfaces(&self, output: OutputId) -> impl Iterator<Item = &WlSurface> + Clone {
        let covers = self.covers.iter();
        let covers = covers.filter(move |cover| cover.output == output);
        covers.map(|cover| cover.surface.wl_surface())
    }

    /// Whether a surface belongs to the lock and is on an output.
    pub(crate) fn is_on(&self, surface: &WlSurface, output: OutputId) -> bool {
        self.surfaces(output).any(|known| known == surface)
    }

    /// Adds everything that an output shows instead of the session.
    pub(crate) fn elements(
        &self,
        renderer: &mut GlesRenderer,
        screen: &Screen,
        elements: &mut Vec<Element<'_>>,
    ) {
        let (size, scale) = render::extent(&screen.output);
        for surface in self.surfaces(screen.id) {
            let at = Point::default();
            let parts = render::surface(renderer, surface, at, scale, Kind::Unspecified);
            elements.extend(parts.into_iter().map(Element::from));
        }
        let (id, area) = (self.plain.clone(), Rectangle::from_size(size));
        let commit = CommitCounter::default();
        let plain = SolidColorRenderElement::new(id, area, commit, PLAIN, Kind::Unspecified);
        elements.push(plain.into());
    }

    /// Notes what the pointer can hit instead of the session.
    pub(crate) fn aim(&self, output: OutputId, targets: &mut Targets) {
        for surface in self.surfaces(output) {
            targets.add_surface(&Owner::Lock, surface, Point::default(), None);
        }
    }
}

impl State {
    /// The surface that gets the keyboard while the session is locked. That is the
    /// one on the output with the pointer, if there is one.
    pub(crate) fn lock_focus(&self) -> Option<&WlSurface> {
        let location = self.cursor.location();
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| {
            let bounds = screen.bounds();
            location.is_some_and(|location| bounds.contains(location))
        });
        let near = screen.and_then(|screen| self.lock.surfaces(screen.id).next());
        near.or_else(|| self.lock.all().next())
    }

    /// Notes that the program that locked the session died, starts another one,
    /// and gives everything that the program shows the size of its output.
    pub(crate) fn follow_lock(&mut self, now: Duration) {
        if self.lock.is_open() {
            return;
        }
        let is_abandoned = matches!(self.lock.phase, Phase::Abandoned);
        if self.lock.owner().is_none() && !is_abandoned {
            warn!("the program that locked the session is gone, so it stays locked");
            self.lock.phase = Phase::Abandoned;
            self.change_screens();
        }
        if self.lock.deadline().is_some_and(|time| time <= now)
            && let Some(name) = &self.lock.program
        {
            self.starts.push(Start::Program(name.clone()));
            self.lock.next_start = now + PAUSE;
        }
        let Self { lock, screens, .. } = self;
        let owner = lock.owner().cloned();
        lock.covers.retain(|cover| {
            let mut screens = screens.iter();
            let screen = screens.find(|screen| screen.id == cover.output);
            let is_owned = owner.as_ref() == Some(cover.surface.ext_session_lock());
            let Some(screen) = screen.filter(|_| is_owned && cover.surface.alive()) else {
                return false;
            };
            fit(&cover.surface, screen);
            cover.surface.send_configure();
            true
        });
    }

    /// Tells the program that the session is locked, once nobody can see it any
    /// more.
    pub(crate) fn confirm_lock(&mut self) {
        let is_seen = !self.monitors.is_dark && self.backend.is_seen();
        let is_hidden = !is_seen || self.screens.iter().all(Screen::hides_session);
        if !is_hidden || self.lock.owner().is_none() {
            return;
        }
        match std::mem::replace(&mut self.lock.phase, Phase::Abandoned) {
            Phase::Closing { locker, .. } => {
                info!("the session is locked");
                self.lock.phase = Phase::Closed(locker.ext_session_lock().clone());
                locker.lock();
            }
            other => self.lock.phase = other,
        }
    }

    /// Takes the session away from everything that shows it or gets input. This
    /// happens during the request, because a key can follow before the next frame.
    fn close_session(&mut self, now: Duration) {
        self.ui.is_hidden = true;
        self.keyboard.matcher.set_locked(true, now);
        self.screens.iter_mut().for_each(Screen::forget_targets);
        self.cancel_carrying(now);
        if let Some(button) = self.pointer.drag {
            self.release_drag(button);
        }
        self.dismiss_grabs();
        if self.pointer.pick == Pick::Open {
            self.pick_with(None, now);
        }
        self.focus_keyboard();
        self.check_hold(now);
        if let Some(location) = self.cursor.location() {
            self.point_at(None, location, now);
        }
        self.forget_buttons(now);
        self.cursor.set_image(CursorImageStatus::default_named());
        self.change_screens();
    }

    fn open_session(&mut self) {
        info!("the session is not locked any more");
        self.lock.phase = Phase::Open;
        self.lock.covers.clear();
        self.ui.is_hidden = false;
        let now = self.windows.now();
        self.keyboard.matcher.set_locked(false, now);
        self.screens.iter_mut().for_each(Screen::forget_targets);
        self.cursor.set_image(CursorImageStatus::default_named());
        self.change_screens();
    }

    fn change_screens(&mut self) {
        self.screens.iter_mut().for_each(Screen::change);
    }
}

/// Asks for a picture that fills an output.
fn fit(surface: &LockSurface, screen: &Screen) {
    let area = render::area(&screen.output);
    let [width, height] = [area.width(), area.height()].map(i32::unsigned_abs);
    surface.with_pending_state(|state| state.size = Some(Size::from((width, height))));
}

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.lock.manager
    }

    fn lock(&mut self, locker: SessionLocker) {
        if self.lock.owner().is_some() {
            info!("a program cannot lock the session, because another one did");
            return;
        }
        let was_closed = !self.lock.is_open();
        self.lock.covers.clear();
        self.lock.phase = Phase::Closing { locker, was_closed };
        self.close_session(self.windows.now());
    }

    fn unlock(&mut self) {
        self.open_session();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        if self.lock.owner() != Some(surface.ext_session_lock()) {
            return;
        }
        let output = Output::from_resource(&output);
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
        if let Some(screen) = screen {
            fit(&surface, screen);
            let output = screen.id;
            self.lock.covers.push(Cover { surface, output });
            self.tell_outputs();
        }
    }

    fn lock_destroyed(&mut self, lock: &ExtSessionLockV1) {
        let Phase::Closing { locker, was_closed } = &self.lock.phase else {
            return;
        };
        if locker.ext_session_lock() != lock {
            return;
        }
        if *was_closed {
            self.lock.phase = Phase::Abandoned;
            self.lock.covers.clear();
            self.change_screens();
        } else {
            self.open_session();
        }
    }
}
