//! Creates the GL renderer.
//!
//! This is the only module that may contain unsafe code, because the renderer
//! cannot be created without it.

#![expect(
    unsafe_code,
    reason = "Smithay marks the creation of displays and renderers as unsafe"
)]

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

/// Creates a renderer that runs on the processor and needs neither a GPU nor a
/// display.
///
/// Two properties make the unsafe calls sound. Nothing else in the process
/// creates or terminates EGL displays, so the display stays valid for as long
/// as Smithay uses it. The context is created here and moved into the renderer,
/// so it cannot be current on another thread.
///
/// # Errors
///
/// Fails when no software implementation of GL is installed, or when it cannot
/// be set up.
pub fn software_renderer() -> Result<GlesRenderer, CreateError> {
    let device = EGLDevice::enumerate()?
        .find(EGLDevice::is_software)
        .ok_or(CreateError::NoSoftwareDevice)?;
    let display = unsafe { EGLDisplay::new(device) }?;
    let context = EGLContext::new(&display)?;
    Ok(unsafe { GlesRenderer::new(context) }?)
}
