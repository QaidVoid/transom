//! A backend without a display. It draws into memory, on the processor, and
//! only when it is asked to.

use std::{io, os::unix::net::UnixStream, time::Duration};

use calloop::EventLoop;
use smithay::{
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    utils::Transform,
};

use crate::{
    backend::Backend,
    compositor::Compositor,
    gl::{self, CreateError, Device},
    render,
};

pub use crate::render::{DrawError, Picture};

/// The properties of a virtual output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualOutput {
    /// Width in physical pixels.
    pub width: u16,
    /// Height in physical pixels.
    pub height: u16,
    /// The number of physical pixels for each logical one.
    pub scale: f64,
    /// Refresh rate in thousandths of a hertz.
    pub refresh: u32,
}

impl VirtualOutput {
    pub(crate) fn create(self) -> Output {
        let mode = Mode {
            size: (i32::from(self.width), i32::from(self.height)).into(),
            refresh: i32::try_from(self.refresh).unwrap_or(i32::MAX),
        };
        let output = Output::new(
            "HEADLESS-1".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Transom".to_owned(),
                model: "Virtual output".to_owned(),
                serial_number: "1".to_owned(),
            },
        );
        output.set_preferred(mode);
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Fractional(self.scale)),
            Some((0, 0).into()),
        );
        output
    }
}

/// The reasons why the headless backend can fail.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The compositor could not talk to its clients.
    #[error("the connection to the clients broke")]
    Io(#[from] io::Error),
    /// The event loop does not work.
    #[error("the event loop failed")]
    Loop(#[from] calloop::Error),
    /// There is no renderer.
    #[error(transparent)]
    Renderer(#[from] CreateError),
    /// The output could not be drawn.
    #[error(transparent)]
    Draw(#[from] DrawError),
}

/// A compositor that runs without a display.
#[derive(Debug)]
pub struct Headless {
    event_loop: EventLoop<'static, Compositor>,
    compositor: Compositor,
}

impl Headless {
    /// Starts a compositor with one virtual output, which draws with `device`.
    ///
    /// # Errors
    ///
    /// Fails when the device cannot be used or the compositor cannot start.
    pub fn new(output: VirtualOutput, device: &Device) -> Result<Self, Error> {
        let event_loop = EventLoop::try_new()?;
        let backend = Backend::Headless(Box::new(gl::renderer(device)?));
        let compositor = Compositor::new(output.create(), backend, event_loop.handle())?;
        Ok(Self {
            event_loop,
            compositor,
        })
    }

    /// Adds the client at the other end of `stream`.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be registered.
    pub fn connect(&mut self, stream: UnixStream) -> Result<(), Error> {
        Ok(self.compositor.connect(stream)?)
    }

    /// Handles every request that has arrived and returns their number.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks.
    pub fn dispatch(&mut self) -> Result<usize, Error> {
        self.event_loop
            .dispatch(Duration::ZERO, &mut self.compositor)?;
        Ok(self.compositor.dispatch()?)
    }

    /// Acts as if the output had just shown a frame at the time `now`.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks.
    pub fn refresh(&mut self, now: Duration) -> Result<(), Error> {
        self.compositor.draw_frame(now)?;
        Ok(self.compositor.flush()?)
    }

    /// Draws the output and returns the result.
    ///
    /// # Errors
    ///
    /// Fails when a GL operation fails.
    pub fn picture(&mut self) -> Result<Picture, Error> {
        let (backend, output, surfaces) = self.compositor.scene();
        Ok(render::picture(backend.renderer(), output, surfaces)?)
    }
}
