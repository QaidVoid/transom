//! A backend without a display. It draws into memory, on the processor, and
//! only when it is asked to.

use std::{io, os::unix::net::UnixStream, time::Duration};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::{self, OutputDamageTracker},
            element::{
                Kind,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::{GlesError, GlesRenderer, GlesTexture},
        },
    },
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    utils::{Rectangle, Transform},
};

use crate::{
    compositor::Compositor,
    gl::{self, CreateError},
};

const BACKGROUND: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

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

/// The reasons why the headless backend can fail.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The compositor could not talk to its clients.
    #[error("the connection to the clients broke")]
    Io(#[from] io::Error),
    /// There is no renderer.
    #[error(transparent)]
    Renderer(#[from] CreateError),
    /// A GL operation failed.
    #[error("the output could not be drawn")]
    Gles(#[from] GlesError),
    /// The windows could not be drawn.
    #[error("the windows could not be drawn")]
    Draw(#[from] damage::Error<GlesError>),
}

/// What an output shows at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Picture {
    /// The red, green, blue and alpha values at a position counted from the
    /// top left corner.
    ///
    /// # Panics
    ///
    /// Panics when the position lies outside the picture.
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        assert!(
            x < self.width && y < self.height,
            "({x}, {y}) lies outside a picture of {} by {}",
            self.width,
            self.height,
        );
        let start = (y * self.width + x) * 4;
        std::array::from_fn(|channel| self.pixels[start + channel])
    }
}

/// A compositor that runs without a display.
#[derive(Debug)]
pub struct Headless {
    compositor: Compositor,
    renderer: GlesRenderer,
}

impl Headless {
    /// Starts a compositor with one virtual output.
    ///
    /// # Errors
    ///
    /// Fails when software GL is missing or the compositor cannot start.
    pub fn new(output: VirtualOutput) -> Result<Self, Error> {
        let mode = Mode {
            size: (i32::from(output.width), i32::from(output.height)).into(),
            refresh: i32::try_from(output.refresh).unwrap_or(i32::MAX),
        };
        let target = Output::new(
            "HEADLESS-1".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Transom".to_owned(),
                model: "Virtual output".to_owned(),
                serial_number: "1".to_owned(),
            },
        );
        target.set_preferred(mode);
        target.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Fractional(output.scale)),
            Some((0, 0).into()),
        );
        Ok(Self {
            compositor: Compositor::new(target)?,
            renderer: gl::software_renderer()?,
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
        Ok(self.compositor.dispatch()?)
    }

    /// Acts as if the output had just shown a frame at the time `now`.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks.
    pub fn refresh(&mut self, now: Duration) -> Result<(), Error> {
        Ok(self.compositor.send_frame_callbacks(now)?)
    }

    /// Draws the output and returns the result.
    ///
    /// # Errors
    ///
    /// Fails when a GL operation fails.
    pub fn picture(&mut self) -> Result<Picture, Error> {
        let output = self.compositor.output();
        let scale = output.current_scale().fractional_scale();
        let size = output
            .current_mode()
            .expect("a virtual output always has a mode")
            .size;
        let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);

        let mut elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = Vec::new();
        for surface in self.compositor.surfaces() {
            elements.extend(render_elements_from_surface_tree::<
                _,
                WaylandSurfaceRenderElement<GlesRenderer>,
            >(
                &mut self.renderer,
                surface,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            ));
        }

        let mut texture: GlesTexture =
            self.renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?;
        let mut target = self.renderer.bind(&mut texture)?;
        OutputDamageTracker::from_output(output).render_output(
            &mut self.renderer,
            &mut target,
            0,
            &elements,
            BACKGROUND,
        )?;
        let mapping = self.renderer.copy_framebuffer(
            &target,
            Rectangle::from_size(buffer_size),
            Fourcc::Abgr8888,
        )?;
        Ok(Picture {
            width: usize::try_from(size.w).expect("the width comes from an unsigned number"),
            height: usize::try_from(size.h).expect("the height comes from an unsigned number"),
            pixels: self.renderer.map_texture(&mapping)?.to_vec(),
        })
    }
}
