//! Tells programs when the user has done nothing for a while, and lets a
//! visible window prevent that.

use std::time::Duration;

use smithay::{
    reexports::{
        wayland_protocols::ext::idle_notify::v1::server::{
            ext_idle_notification_v1::{self, ExtIdleNotificationV1},
            ext_idle_notifier_v1::{self, ExtIdleNotifierV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
            protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
    },
};

use crate::{
    compositor::State,
    virtual_input::{Listed, Offer},
};

/// Knows when the user did something last, and who wants to hear about it.
#[derive(Debug)]
pub(crate) struct Idle {
    notices: Vec<Notice>,
    /// The surfaces that keep the session awake while they are visible, once
    /// for every time that a client asked for it.
    inhibitors: Vec<WlSurface>,
    /// When the user did something last.
    active: Duration,
    /// Whether that was after the last call of [`tell`](Self::tell).
    is_active: bool,
    /// When a surface kept the session awake last.
    awake: Duration,
    is_awake: bool,
}

/// A program that wants to know when nothing happened for some time.
#[derive(Debug)]
struct Notice {
    object: ExtIdleNotificationV1,
    after: Duration,
    /// Whether only the user counts, and no surface.
    is_strict: bool,
    start: Duration,
    is_idle: bool,
}

impl Idle {
    /// Offers the protocols about an idle user.
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        IdleInhibitManagerState::new::<State>(display);
        display.create_global::<State, ExtIdleNotifierV1, _>(2, Offer);
        Self {
            notices: Vec::new(),
            inhibitors: Vec::new(),
            active: Duration::ZERO,
            is_active: false,
            awake: Duration::ZERO,
            is_awake: false,
        }
    }

    /// Notes that the user did something, or a program that acts for the user.
    pub(crate) fn note(&mut self, now: Duration) {
        self.active = now;
        self.is_active = true;
    }

    /// When the next program has to be told that nothing happened.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let waiting = self.notices.iter().filter(|notice| !notice.is_idle);
        waiting.filter_map(|notice| self.end(notice)).min()
    }

    /// When a program has to be told that nothing happened, unless a surface
    /// prevents it.
    fn end(&self, notice: &Notice) -> Option<Duration> {
        let start = notice.start.max(self.active);
        let start = match notice.is_strict {
            true => start,
            false if self.is_awake => return None,
            false => start.max(self.awake),
        };
        Some(start.saturating_add(notice.after))
    }

    /// Tells everybody what changed. `is_awake` says whether a visible surface
    /// keeps the session awake.
    fn tell(&mut self, is_awake: bool, now: Duration) {
        if is_awake || self.is_awake {
            self.awake = now;
        }
        self.is_awake = is_awake;
        let is_active = std::mem::take(&mut self.is_active);
        let mut notices = std::mem::take(&mut self.notices);
        for notice in &mut notices {
            let is_over = is_active || (is_awake && !notice.is_strict);
            if notice.is_idle && is_over {
                notice.is_idle = false;
                notice.object.resumed();
            }
            if !notice.is_idle && self.end(notice).is_some_and(|end| end <= now) {
                notice.is_idle = true;
                notice.object.idled();
            }
        }
        self.notices = notices;
    }
}

impl State {
    /// Tells programs whether the user is idle. A surface that nobody can see
    /// keeps nothing awake.
    pub(crate) fn follow_idle(&mut self, now: Duration) {
        let Self {
            idle,
            screens,
            backend,
            monitors,
            ..
        } = self;
        idle.inhibitors.retain(Resource::is_alive);
        let is_seen = !monitors.is_dark && backend.is_seen();
        let mut inhibitors = idle.inhibitors.iter();
        let is_awake =
            is_seen && inhibitors.any(|surface| screens.iter().any(|it| it.shows(surface)));
        idle.tell(is_awake, now);
    }
}

impl IdleInhibitHandler for State {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        let mut inhibitors = self.idle.inhibitors.iter();
        if let Some(place) = inhibitors.position(|known| *known == surface) {
            self.idle.inhibitors.swap_remove(place);
        }
    }
}

impl GlobalDispatch2<ExtIdleNotifierV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtIdleNotifierV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ExtIdleNotifierV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ExtIdleNotifierV1,
        request: ext_idle_notifier_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use ext_idle_notifier_v1::Request;
        let (id, timeout, is_strict) = match request {
            Request::GetIdleNotification { id, timeout, .. } => (id, timeout, false),
            Request::GetInputIdleNotification { id, timeout, .. } => (id, timeout, true),
            _ => return,
        };
        let start = state.windows.now();
        state.idle.notices.push(Notice {
            object: init.init(id, Listed),
            after: Duration::from_millis(timeout.into()),
            is_strict,
            start,
            is_idle: false,
        });
    }
}

impl Dispatch2<ExtIdleNotificationV1, State> for Listed {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ExtIdleNotificationV1,
        _: ext_idle_notification_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ExtIdleNotificationV1) {
        state.idle.notices.retain(|notice| notice.object != *object);
    }
}
