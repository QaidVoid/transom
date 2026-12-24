//! Draws the surfaces of clients.

use smithay::{
    backend::{
        SwapBuffersError,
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
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Physical, Rectangle, Size, Transform},
};

/// What is seen where there is no window.
pub(crate) const BACKGROUND: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The reasons why an output cannot be drawn.
#[derive(Debug, thiserror::Error)]
pub enum DrawError {
    /// A GL operation failed.
    #[error("the output could not be drawn")]
    Gles(#[from] GlesError),
    /// The windows could not be drawn.
    #[error("the windows could not be drawn")]
    Windows(#[from] damage::Error<GlesError>),
    /// The finished picture could not be shown.
    #[error("the picture could not be shown")]
    Show(#[from] SwapBuffersError),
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

/// The size of an output in physical pixels, and its scale.
pub(crate) fn extent(output: &Output) -> (Size<i32, Physical>, f64) {
    let mode = output.current_mode().expect("every output has a mode");
    (mode.size, output.current_scale().fractional_scale())
}

/// Turns the surfaces and everything that belongs to them into something that
/// can be drawn.
pub(crate) fn elements<'a>(
    renderer: &mut GlesRenderer,
    surfaces: impl Iterator<Item = &'a WlSurface>,
    scale: f64,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let mut elements = Vec::new();
    for surface in surfaces {
        elements.extend(render_elements_from_surface_tree::<
            _,
            WaylandSurfaceRenderElement<GlesRenderer>,
        >(
            renderer, surface, (0, 0), scale, 1.0, Kind::Unspecified
        ));
    }
    elements
}

/// Draws an output into memory.
pub(crate) fn picture<'a>(
    renderer: &mut GlesRenderer,
    output: &Output,
    surfaces: impl Iterator<Item = &'a WlSurface>,
) -> Result<Picture, DrawError> {
    let (size, scale) = extent(output);
    let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
    let elements = elements(renderer, surfaces, scale);
    let mut texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?;
    let mut target = renderer.bind(&mut texture)?;
    OutputDamageTracker::new(size, scale, Transform::Normal).render_output(
        renderer,
        &mut target,
        0,
        &elements,
        BACKGROUND,
    )?;
    let mapping =
        renderer.copy_framebuffer(&target, Rectangle::from_size(buffer_size), Fourcc::Abgr8888)?;
    Ok(Picture {
        width: usize::try_from(size.w).expect("a width is never negative"),
        height: usize::try_from(size.h).expect("a height is never negative"),
        pixels: renderer.map_texture(&mapping)?.to_vec(),
    })
}
