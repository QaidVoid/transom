//! Creates the GL renderer.
//!
//! Besides the one that writes into shared memory, this is the only module that
//! may contain unsafe code. The renderer cannot be created without it, and neither can a context that survives a reset of the
//! GPU.

#![expect(
    unsafe_code,
    reason = "Smithay marks the creation of displays and renderers as unsafe, and has \
              no function for contexts that report a reset"
)]

use std::{
    cell::Cell,
    ffi::c_void,
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex, PoisonError},
};

use smithay::backend::{
    allocator::gbm::GbmDevice,
    drm::DrmDeviceFd,
    egl::{
        self, EGLContext, EGLDevice, EGLDisplay, EGLError, ffi::egl as raw,
        native::EGLNativeDisplay, wrap_egl_call_bool, wrap_egl_call_ptr,
    },
    renderer::gles::{GlesError, GlesRenderer, ffi::NO_ERROR},
};

use tracing::debug;

/// The reasons why a renderer cannot be created.
#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    /// The system has no GL implementation that runs on the processor.
    #[error("no software GL implementation was found, install the one that comes with Mesa")]
    NoSoftwareDevice,
    /// The display or its context could not be set up.
    #[error("EGL could not be set up")]
    Egl(#[from] egl::Error),
    /// The context lacks something the renderer needs.
    #[error("the GL renderer could not be created")]
    Gles(#[from] GlesError),
}

/// Something that can run GL without a display.
#[derive(Debug, Clone)]
pub struct Device(EGLDevice);

impl Device {
    /// The processor.
    ///
    /// # Errors
    ///
    /// Fails when no software implementation of GL is installed.
    pub fn software() -> Result<Self, CreateError> {
        EGLDevice::enumerate()?
            .find(EGLDevice::is_software)
            .map(Self)
            .ok_or(CreateError::NoSoftwareDevice)
    }

    /// The GPUs of this machine, each with the path of its render node.
    ///
    /// # Errors
    ///
    /// Fails when the system cannot list its devices.
    pub fn gpus() -> Result<Vec<(PathBuf, Self)>, CreateError> {
        let gpu = |device: EGLDevice| {
            let path = device.render_device_path().ok()?;
            Some((path, Self(device)))
        };
        Ok(EGLDevice::enumerate()?
            .filter(|device| !device.is_software())
            .filter_map(gpu)
            .collect())
    }
}

/// Every EGL display that was opened. They stay open until the process ends.
///
/// Smithay terminates a display with its last user, without a lock. A new user
/// on another thread could then get one that ends at the same moment.
static OPEN: Mutex<Vec<EGLDisplay>> = Mutex::new(Vec::new());

/// Creates a renderer that needs no display.
///
/// # Errors
///
/// Fails when GL cannot be set up on the device.
pub fn renderer(device: &Device) -> Result<GlesRenderer, CreateError> {
    create(device.0.clone())
}

/// Creates a renderer for the memory of a graphics card, whose pictures its
/// monitors can show.
///
/// # Errors
///
/// Fails when GL cannot be set up on the graphics card.
pub(crate) fn renderer_for(memory: GbmDevice<DrmDeviceFd>) -> Result<GlesRenderer, CreateError> {
    create(memory)
}

/// Creates a renderer.
///
/// Two properties make the unsafe calls sound. Nothing in the process
/// terminates an EGL display, because this module keeps all of them open, so
/// the display stays valid for as long as Smithay uses it. The context is
/// created here and moved into the renderer, so it cannot be current on another
/// thread.
fn create(native: impl EGLNativeDisplay + 'static) -> Result<GlesRenderer, CreateError> {
    let display = display(native)?;
    let context = reporting(&display).or_else(|error| {
        debug!(%error, "the driver cannot say when the GPU is reset");
        EGLContext::new(&display)
    })?;
    Ok(unsafe { GlesRenderer::new(context) }?)
}

/// What belongs to a context that says when the GPU was reset. The context ends
/// with this.
#[derive(Debug)]
struct Reporting {
    display: *const c_void,
    context: *const c_void,
    /// Whether the GPU was reset. The driver may say so only once.
    is_lost: Cell<bool>,
}

impl Drop for Reporting {
    /// Destroys the context. The display is still open, because this module
    /// keeps all of them open. Nobody else destroys the context, because Smithay
    /// leaves that to whoever made it, and nobody uses it afterwards, because it
    /// owns this value.
    fn drop(&mut self) {
        unsafe { raw::DestroyContext(self.display, self.context) };
    }
}

/// Creates a context that says when the GPU was reset. Without that wish, some
/// drivers end the process instead. It has a version of GL with fences, because
/// Smithay would wait for the GPU after every step otherwise.
///
/// The unsafe calls are sound for these reasons. The display is open and stays
/// so, and with it its configurations. Both lists of attributes end with `NONE`
/// and live until the calls return. The driver writes at most one configuration
/// and one number, to places that hold exactly that. Smithay gets handles that
/// come from the same EGL library and that are valid until the context, which
/// owns the value that destroys them, is gone.
fn reporting(display: &EGLDisplay) -> Result<EGLContext, egl::Error> {
    let handle = **display.get_display_handle();
    let wanted = [
        raw::SURFACE_TYPE,
        0,
        raw::RENDERABLE_TYPE,
        raw::OPENGL_ES3_BIT,
        raw::NONE,
    ]
    .map(|attribute| attribute as i32);
    let (mut config, mut count) = (ptr::null(), 0);
    wrap_egl_call_bool(|| unsafe {
        raw::ChooseConfig(handle, wanted.as_ptr(), &raw mut config, 1, &raw mut count)
    })
    .map_err(egl::Error::ConfigFailed)?;
    if count < 1 || config.is_null() {
        return Err(egl::Error::ConfigFailed(EGLError::BadConfig));
    }
    let attributes = [
        raw::CONTEXT_MAJOR_VERSION,
        3,
        raw::CONTEXT_MINOR_VERSION,
        2,
        raw::CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY,
        raw::LOSE_CONTEXT_ON_RESET,
        raw::NONE,
    ]
    .map(|attribute| attribute as i32);
    let context = wrap_egl_call_ptr(|| unsafe {
        raw::CreateContext(handle, config, raw::NO_CONTEXT, attributes.as_ptr())
    })
    .map_err(egl::Error::CreationFailed)?;
    let owner = Reporting {
        display: handle,
        context,
        is_lost: Cell::new(false),
    };
    let context = unsafe { EGLContext::from_raw(handle, config, context) }?;
    context.user_data().insert_if_missing(|| owner);
    Ok(context)
}

/// Whether the GPU was reset since the renderer was created. Nothing that the
/// renderer made exists any more then. This stays unknown when the driver
/// cannot say it.
///
/// The unsafe call is sound, because it only asks for a number. Contexts that
/// report a reset are made for a version of GL that has this function.
pub(crate) fn is_lost(renderer: &mut GlesRenderer) -> bool {
    let known = |renderer: &GlesRenderer| {
        let reporting = renderer.egl_context().user_data().get::<Reporting>();
        reporting.map(|reporting| reporting.is_lost.get())
    };
    if known(renderer) != Some(false) {
        return known(renderer) == Some(true);
    }
    let status = renderer.with_context(|gl| unsafe { gl.GetGraphicsResetStatus() });
    let is_lost = !matches!(status, Ok(NO_ERROR));
    if let Some(reporting) = renderer.egl_context().user_data().get::<Reporting>() {
        reporting.is_lost.set(is_lost);
    }
    is_lost
}

/// Opens a display, or uses the one that is open already. The display keeps
/// what it was opened for, such as the graphics card.
fn display(native: impl EGLNativeDisplay + 'static) -> Result<EGLDisplay, egl::Error> {
    let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let display = unsafe { EGLDisplay::new(native) }?;
    let handle = display.get_display_handle();
    let is_it = |other: &EGLDisplay| Arc::ptr_eq(&other.get_display_handle(), &handle);
    if !open.iter().any(is_it) {
        open.push(display.clone());
    }
    Ok(display)
}
