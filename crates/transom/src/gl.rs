//! Creates the GL renderer.
//!
//! This is the only module that may contain unsafe code, because the renderer
//! cannot be created without it.

#![expect(
    unsafe_code,
    reason = "Smithay marks the creation of displays and renderers as unsafe"
)]

use std::path::PathBuf;

use smithay::backend::{
    egl::{self, EGLContext, EGLDevice, EGLDisplay},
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

/// Creates a renderer that needs no display.
///
/// Two properties make the unsafe calls sound. Nothing else in the process
/// terminates EGL displays, so the display stays valid for as long as Smithay
/// uses it. The context is created here and moved into the renderer, so it
/// cannot be current on another thread.
///
/// # Errors
///
/// Fails when GL cannot be set up on the device.
pub fn renderer(device: &Device) -> Result<GlesRenderer, CreateError> {
    let display = unsafe { EGLDisplay::new(device.0.clone()) }?;
    let context = EGLContext::new(&display)?;
    Ok(unsafe { GlesRenderer::new(context) }?)
}
