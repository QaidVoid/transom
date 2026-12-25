//! A client that locks the session.

use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};

use crate::{Client, client::State};

/// Something that a client shows on an output while the session is locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cover(pub(crate) usize);

/// What became of the last request to lock the session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LockAnswer {
    /// Nobody said anything yet.
    #[default]
    Pending,
    /// The session is locked.
    Locked,
    /// The compositor refused, or the lock is over.
    Finished,
}

#[derive(Debug, Default)]
pub(crate) struct Locker {
    lock: Option<ExtSessionLockV1>,
    answer: LockAnswer,
    covers: Vec<CoverState>,
}

#[derive(Debug)]
struct CoverState {
    surface: WlSurface,
    role: ExtSessionLockSurfaceV1,
    configure: Option<(u32, (i32, i32))>,
    is_acknowledged: bool,
}

impl Locker {
    pub(crate) fn surface(&self, cover: Cover) -> &WlSurface {
        &self.covers[cover.0].surface
    }

    pub(crate) fn cover_of(&self, surface: &WlSurface) -> Option<Cover> {
        let mut covers = self.covers.iter();
        covers.position(|it| it.surface == *surface).map(Cover)
    }
}

impl Client {
    /// Asks for the session to be locked.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn lock(&mut self) {
        let manager: ExtSessionLockManagerV1 = self.bind_offer(1);
        let lock = manager.lock(&self.handle(), ());
        let locker = &mut self.state_mut().locker;
        locker.lock = Some(lock);
        locker.answer = LockAnswer::Pending;
    }

    /// What became of the last request to lock the session.
    pub fn lock_answer(&self) -> LockAnswer {
        self.state().locker.answer
    }

    /// Begins to show something on an output, given by its place in the list of
    /// outputs of the client.
    ///
    /// # Panics
    ///
    /// Panics when the client did not ask for the session to be locked.
    pub fn cover(&mut self, output: usize) -> Cover {
        let surface = self.create_surface();
        let state = self.state();
        let cover = Cover(state.locker.covers.len());
        let lock = state.locker.lock.as_ref();
        let lock = lock.expect("the client wants to lock the session");
        let output = &state.outputs.list[output];
        let role = lock.get_lock_surface(&surface, output, &self.handle(), cover);
        self.state_mut().locker.covers.push(CoverState {
            surface,
            role,
            configure: None,
            is_acknowledged: false,
        });
        cover
    }

    /// The last size that the compositor gave a cover.
    pub fn cover_size(&self, cover: Cover) -> Option<(i32, i32)> {
        Some(self.state().locker.covers[cover.0].configure?.1)
    }

    /// Accepts the size of a cover and fills it with one color.
    ///
    /// # Panics
    ///
    /// Panics when the cover has no size.
    pub fn draw_cover(&mut self, cover: Cover, color: [u8; 3]) {
        let covers = &mut self.state_mut().locker.covers;
        let state = &mut covers[cover.0];
        let (serial, size) = state.configure.expect("the cover has a size");
        if !std::mem::replace(&mut state.is_acknowledged, true) {
            state.role.ack_configure(serial);
        }
        let surface = state.surface.clone();
        self.fill_surface(&surface, size, color);
    }

    /// Ends the lock because the user may have the session back.
    ///
    /// # Panics
    ///
    /// Panics when the client did not lock the session.
    pub fn unlock(&mut self) {
        let lock = self.end_lock();
        lock.unlock_and_destroy();
    }

    /// Takes a request to lock the session back.
    ///
    /// # Panics
    ///
    /// Panics when the client did not ask for that.
    pub fn give_lock_up(&mut self) {
        let lock = self.end_lock();
        lock.destroy();
    }

    fn end_lock(&mut self) -> ExtSessionLockV1 {
        let lock = self.state_mut().locker.lock.take();
        lock.expect("the client wants to lock the session")
    }
}

delegate_noop!(State: ExtSessionLockManagerV1);

impl Dispatch<ExtSessionLockV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.locker.answer = match event {
            ext_session_lock_v1::Event::Locked => LockAnswer::Locked,
            _ => LockAnswer::Finished,
        };
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, Cover> for State {
    fn event(
        state: &mut Self,
        _: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        cover: &Cover,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            let cover = &mut state.locker.covers[cover.0];
            let size = [width, height].map(|side| i32::try_from(side).expect("it is small"));
            cover.configure = Some((serial, size.into()));
            cover.is_acknowledged = false;
        }
    }
}
