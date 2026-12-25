//! Creates the GL renderer.
//!
//! This is the only module that may contain unsafe code, because the renderer
//! cannot be created without it.

#![expect(
    unsafe_code,
    reason = "Smithay marks the creation of displays and renderers as unsafe"
)]

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use smithay::backend::{
    allocator::gbm::GbmDevice,
    drm::DrmDeviceFd,
    egl::{self, EGLContext, EGLDevice, EGLDisplay, native::EGLNativeDisplay},
    renderer::gles::{GlesError, GlesRenderer},
};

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
#[derive(Debug)]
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
    let context = EGLContext::new(&display(native)?)?;
    Ok(unsafe { GlesRenderer::new(context) }?)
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
