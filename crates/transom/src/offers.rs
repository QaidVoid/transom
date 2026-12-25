//! What clients learn about the memory that they may share.
//!
//! Without another wish, that is everything the renderer can read. The memory of
//! another GPU is among that when it is linear, which every GPU can write to.

use std::{fs::File, os::fd::OwnedFd};

use smithay::{
    backend::{
        allocator::Format,
        drm::{DrmDeviceFd, DrmNode},
        egl::EGLDevice,
        renderer::{
            ImportDma,
            gles::{Capability, GlesRenderer},
        },
    },
    reexports::{
        rustix::fs::Dev,
        wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags,
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::DeviceFd,
    wayland::{
        compositor::with_states,
        dmabuf::{DmabufFeedback, DmabufFeedbackBuilder, DmabufState, SurfaceDmabufFeedbackState},
        drm_syncobj::{DrmSyncobjState, supports_syncobj_eventfd},
    },
};

use crate::compositor::State;

/// Every version of the protocol that tells clients about memory.
const VERSIONS: std::ops::RangeInclusive<u32> = 3..=6;

/// Lets clients share GPU buffers, when a GPU does the drawing and can read
/// any. `usual` is what they learn about them.
///
/// A renderer on the processor accepts ordinary memory too. A client could
/// shrink that afterwards, and reading it would then end the compositor.
pub(crate) fn dmabuf(
    renderer: &GlesRenderer,
    usual: Option<&DmabufFeedback>,
    handle: &DisplayHandle,
) -> DmabufState {
    let mut state = DmabufState::new();
    let formats = renderer.dmabuf_formats();
    if gpu(renderer).is_none() || formats.iter().next().is_none() {
        return state;
    }
    match usual {
        Some(usual) => {
            state.create_global_with_default_feedback::<State>(handle, usual);
        }
        None => {
            state.create_global::<State>(handle, formats);
        }
    }
    state
}

/// What clients learn about the memory that a renderer reads. There is nothing
/// when it draws on the processor or does not know its device.
pub(crate) fn usual(renderer: &GlesRenderer) -> Option<DmabufFeedback> {
    builder(renderer)?.build().ok()
}

/// The same for a client that fills a display. It should use one of the
/// `readable` kinds of memory if it can, because the display with this device
/// reads them itself.
pub(crate) fn direct(
    renderer: &GlesRenderer,
    device: Dev,
    readable: impl IntoIterator<Item = Format>,
) -> Option<DmabufFeedback> {
    let formats = renderer.dmabuf_formats();
    let readable = readable.into_iter();
    let readable = readable.filter(|format| formats.contains(format));
    let builder = builder(renderer)?;
    let builder = builder.add_preference_tranche(device, TrancheFlags::Scanout, readable, VERSIONS);
    builder.build().ok()
}

fn builder(renderer: &GlesRenderer) -> Option<DmabufFeedbackBuilder> {
    let formats = renderer.dmabuf_formats();
    formats.iter().next()?;
    Some(DmabufFeedbackBuilder::new(
        node(renderer)?.dev_id(),
        formats,
    ))
}

/// Tells the client of a surface which memory it should use, if it asked for
/// that and does not know it yet.
pub(crate) fn tell(surface: &WlSurface, offer: &DmabufFeedback) {
    with_states(surface, |states| {
        if let Some(state) = SurfaceDmabufFeedbackState::from_states(states) {
            state.set_feedback(offer);
        }
    });
}

/// The GPU of a renderer, unless that draws on the processor.
fn gpu(renderer: &GlesRenderer) -> Option<EGLDevice> {
    let device = EGLDevice::device_for_display(renderer.egl_context().display()).ok()?;
    (!device.is_software()).then_some(device)
}

/// The file of the GPU of a renderer that only draws.
pub(crate) fn node(renderer: &GlesRenderer) -> Option<DrmNode> {
    gpu(renderer)?.try_get_render_node().ok()?
}

/// Lets clients say themselves when a buffer is finished, and learn when it is
/// free again. This needs a GPU that tells when it has finished a frame.
pub(crate) fn explicit_sync(
    renderer: &GlesRenderer,
    handle: &DisplayHandle,
) -> Option<DrmSyncobjState> {
    if !renderer.capabilities().contains(&Capability::ExportFence) {
        return None;
    }
    let node = node(renderer)?;
    let file = File::options()
        .read(true)
        .write(true)
        .open(node.dev_path()?);
    let device = DrmDeviceFd::new(DeviceFd::from(OwnedFd::from(file.ok()?)));
    supports_syncobj_eventfd(&device).then(|| DrmSyncobjState::new::<State>(handle, device))
}
