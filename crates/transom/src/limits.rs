//! How much one client may take for itself, so that a broken or hostile one
//! cannot stop the others.

use std::sync::atomic::{AtomicU32, Ordering};

use smithay::{
    reexports::{
        wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
        wayland_server::{
            Client, DisplayHandle, Resource,
            protocol::{wl_buffer::WlBuffer, wl_shm_pool::WlShmPool, wl_surface::WlSurface},
        },
    },
    wayland::{
        compositor::with_states,
        shell::xdg::{XdgPopupSurfaceData, XdgShellState, XdgToplevelSurfaceData},
    },
};
use tracing::warn;

/// How many bytes may wait for a client that does not read them. One that is
/// busy for a while, such as a game that loads, stays connected.
pub(crate) const MAX_WAITING: usize = 1 << 20;

/// How many sandboxes may connect programs at a time. Each keeps two files open,
/// also when the client that opened it is gone.
pub(crate) const MAX_SANDBOXES: usize = 1 << 8;

/// How many objects of any kind a client may have at a time. Programs with many
/// windows need a few thousand.
const MAX_OBJECTS: usize = 1 << 16;

/// How many a client may have of something that takes more memory than others,
/// or that keeps a file open.
const MAX_COSTLY: usize = 1 << 12;

/// How many configures the windows and popups of a client may have without an
/// answer. Each is kept until then.
const MAX_UNANSWERED: usize = 1 << 12;

/// After how many requests the objects of a client are counted again. It has at
/// most this many more than allowed.
const COUNTED_EVERY: u32 = 1 << 12;

/// The number of the error that a client gets. Every protocol counts its own from
/// zero, so this is none of theirs.
pub(crate) const OWN_ERROR: u32 = u32::MAX;

/// Why the state of a surface can be used.
const UNPOISONED: &str = "nobody panicked with the surface locked";

/// Counts what a client has.
#[derive(Debug, Default)]
pub(crate) struct Meter {
    uncounted: AtomicU32,
}

impl Meter {
    /// Notes a request to an object. A client that has too much is disconnected.
    /// It ends only after the request, because it cannot be taken away while the
    /// request is handled.
    pub(crate) fn note(
        &self,
        object: &impl Resource,
        client: &Client,
        handle: &DisplayHandle,
        shell: &XdgShellState,
    ) {
        let uncounted = self.uncounted.fetch_add(1, Ordering::Relaxed);
        if uncounted < COUNTED_EVERY || !object.is_alive() {
            return;
        }
        let is_silent = unanswered(client, shell) > MAX_UNANSWERED;
        let silence = is_silent.then_some("configures without an answer");
        if let Some(excess) = excess(client, handle).or(silence) {
            warn!(excess, "a client with too much is disconnected");
            object.post_error(OWN_ERROR, format!("the client has too many {excess}"));
        } else {
            self.uncounted.store(0, Ordering::Relaxed);
        }
    }
}

/// How many configures wait for an answer of the client.
fn unanswered(client: &Client, shell: &XdgShellState) -> usize {
    let is_own = |surface: &WlSurface| surface.client().as_ref() == Some(client);
    let windows = shell.toplevel_surfaces().iter();
    let windows = windows.filter(|window| is_own(window.wl_surface()));
    let popups = shell.popup_surfaces().iter();
    let popups = popups.filter(|popup| is_own(popup.wl_surface()));
    let of_windows = windows.map(|window| {
        with_states(window.wl_surface(), |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            let role = data.map(|data| data.lock().expect(UNPOISONED));
            role.map_or(0, |role| role.pending_configures().len())
        })
    });
    let of_popups = popups.map(|popup| {
        with_states(popup.wl_surface(), |states| {
            let data = states.data_map.get::<XdgPopupSurfaceData>();
            let role = data.map(|data| data.lock().expect(UNPOISONED));
            role.map_or(0, |role| role.pending_configures().len())
        })
    });
    of_windows.chain(of_popups).sum()
}

/// What a client has too many of.
fn excess(client: &Client, handle: &DisplayHandle) -> Option<&'static str> {
    let costly = [
        WlSurface::interface().name,
        WlBuffer::interface().name,
        WlShmPool::interface().name,
        WpLinuxDrmSyncobjTimelineV1::interface().name,
    ];
    let mut objects = 0;
    let mut counts = [0; 4];
    let counted = handle
        .backend_handle()
        .with_all_objects_for(client.id(), |object| {
            objects += 1;
            let name = object.interface().name;
            if let Some(index) = costly.iter().position(|costly| *costly == name) {
                counts[index] += 1;
            }
        });
    counted.ok()?;
    let mut counts = costly.into_iter().zip(counts);
    let costly = counts.find(|(_, count)| *count > MAX_COSTLY);
    let name = costly.map(|(name, _)| name);
    name.or((objects > MAX_OBJECTS).then_some("objects"))
}
