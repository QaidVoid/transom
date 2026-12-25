//! Draws the surfaces of clients.

use std::os::fd::OwnedFd;

use smithay::{
    backend::{
        SwapBuffersError,
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::{self, OutputDamageTracker},
            element::{
                Element as _, Kind, RenderElement, RenderElementStates, UnderlyingStorage,
                memory::MemoryRenderBufferRenderElement,
                solid::SolidColorRenderElement,
                surface::{KindEvaluation, render_elements_from_surface_tree},
                utils::{CropRenderElement, RescaleRenderElement},
            },
            gles::{GlesError, GlesRenderer, GlesTarget, GlesTexture},
            sync::SyncPoint,
            utils::Buffer,
        },
    },
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::dmabuf::get_dmabuf,
};
use transom_core::Rect;

use crate::surface::SurfacePicture;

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
    /// The picture could not be drawn or shown on a monitor.
    #[error("the picture for the monitor failed")]
    Monitor(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The display did not take the finished picture.
    #[error("the display refused the picture")]
    Refused,
}

/// What an output shows at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Picture {
    /// The width and height in pixels.
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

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

/// The buffer of a client that an element reads, when it is memory of a GPU.
/// Everything else is copied before it is drawn.
pub(crate) fn shared_buffer(renderer: &mut GlesRenderer, element: &Element<'_>) -> Option<Buffer> {
    match element.underlying_storage(renderer)? {
        UnderlyingStorage::Wayland(buffer) if get_dmabuf(buffer).is_ok() => Some(buffer.clone()),
        _ => None,
    }
}

/// What can be read once the GPU has read the buffers of clients in a frame.
/// Without such buffers there is nothing to wait for, and then this asks for
/// nothing. Software GL sometimes crashes when it is asked by several threads.
pub(crate) fn reading(
    renderer: &mut GlesRenderer,
    elements: &[Element<'_>],
    frame: &SyncPoint,
) -> Option<OwnedFd> {
    let mut elements = elements.iter();
    let reads = elements.any(|element| shared_buffer(renderer, element).is_some());
    reads.then(|| frame.export()).flatten()
}

/// The topmost element that fills an output, apart from the cursor, and whether
/// something lies above it.
pub(crate) fn filler<'a, 'b>(
    elements: &'a [Element<'b>],
    states: &RenderElementStates,
    output: &Output,
) -> Option<(&'a Element<'b>, bool)> {
    let (size, scale) = extent(output);
    let area = Rectangle::from_size(size);
    let is_visible = |element: &&Element<'_>| {
        let state = states.element_render_state(element.id().clone());
        element.kind() != Kind::Cursor && state.is_some_and(|state| state.visible_area > 0)
    };
    let mut visible = elements.iter().filter(is_visible).enumerate();
    let (above, element) =
        visible.find(|(_, element)| element.geometry(scale.into()).contains_rect(area))?;
    Some((element, above > 0))
}

/// The size of an output in physical pixels, as a person sees it, and its scale.
pub(crate) fn extent(output: &Output) -> (Size<i32, Physical>, f64) {
    let mode = output.current_mode().expect("every output has a mode");
    let size = output.current_transform().transform_size(mode.size);
    (size, output.current_scale().fractional_scale())
}

/// The place of an output among the others, in logical pixels. This has the
/// exact size, also when that is not a whole number.
pub(crate) fn bounds(output: &Output) -> Rectangle<f64, Logical> {
    let (size, scale) = extent(output);
    let at = output.current_location().to_f64();
    Rectangle::new(at, size.to_f64().to_logical(scale))
}

/// The place of an output among the others, in whole logical pixels.
pub(crate) fn area(output: &Output) -> Rect {
    let (size, scale) = extent(output);
    let size = size.to_f64().to_logical(scale).to_i32_round::<i32>();
    let at = output.current_location();
    Rect::new(at.x, at.y, size.w, size.h)
}

smithay::render_elements! {
    /// Something that is drawn.
    pub(crate) Element<='a, GlesRenderer>;
    /// A picture of a client.
    Surface = SurfacePicture,
    /// A part of a picture of a client.
    Part = CropRenderElement<SurfacePicture>,
    /// The last picture of a client that is gone.
    Kept = &'a SurfacePicture,
    /// The cursor of a theme, or something that Transom itself shows.
    Own = RescaleRenderElement<MemoryRenderBufferRenderElement<GlesRenderer>>,
    /// An area with one color.
    Solid = SolidColorRenderElement,
}

/// The picture of a surface and everything that belongs to it.
pub(crate) fn surface(
    renderer: &mut GlesRenderer,
    surface: &WlSurface,
    at: Point<i32, Physical>,
    scale: f64,
    kind: impl Into<KindEvaluation>,
) -> Vec<SurfacePicture> {
    render_elements_from_surface_tree(renderer, surface, at, scale, 1.0, kind)
}

/// The number of pixels in a list of areas.
pub(crate) fn pixels(areas: Option<&Vec<Rectangle<i32, Physical>>>) -> u64 {
    let sizes = areas.into_iter().flatten().map(|area| area.size);
    sizes
        .map(|size| u64::from(size.w.unsigned_abs()) * u64::from(size.h.unsigned_abs()))
        .sum()
}

/// Draws an output from nothing.
pub(crate) fn picture(
    renderer: &mut GlesRenderer,
    output: &Output,
    elements: &[Element<'_>],
) -> Result<Picture, DrawError> {
    let (size, scale) = extent(output);
    let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
    let mut texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?;
    let mut target = renderer.bind(&mut texture)?;
    OutputDamageTracker::new(size, scale, Transform::Normal).render_output(
        renderer,
        &mut target,
        0,
        elements,
        BACKGROUND,
    )?;
    read(renderer, &target, size)
}

/// Copies a finished picture.
pub(crate) fn read(
    renderer: &mut GlesRenderer,
    target: &GlesTarget<'_>,
    size: Size<i32, Physical>,
) -> Result<Picture, DrawError> {
    let area = Rectangle::from_size(size.to_logical(1).to_buffer(1, Transform::Normal));
    let mapping = renderer.copy_framebuffer(target, area, Fourcc::Abgr8888)?;
    Ok(Picture {
        width: usize::try_from(size.w).expect("a width is never negative"),
        height: usize::try_from(size.h).expect("a height is never negative"),
        pixels: renderer.map_texture(&mapping)?.to_vec(),
    })
}
