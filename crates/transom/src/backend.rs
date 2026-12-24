//! What shows the picture.

use smithay::{
    backend::renderer::gles::GlesRenderer, output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
};

use crate::{nested::Nested, render::DrawError};

/// The place where the picture goes, together with the renderer that draws
/// for it.
#[derive(Debug)]
pub(crate) enum Backend {
    /// Nobody sees the picture. It is drawn only for those who ask for it.
    Headless(Box<GlesRenderer>),
    /// A window in another session.
    Nested(Box<Nested>),
}

impl Backend {
    pub(crate) fn renderer(&mut self) -> &mut GlesRenderer {
        match self {
            Self::Headless(renderer) => renderer,
            Self::Nested(nested) => nested.renderer(),
        }
    }

    /// Asks for a call of [`draw`](Self::draw) as soon as the display is ready
    /// for it. The owner of a headless backend decides that itself.
    pub(crate) fn schedule(&self) {
        match self {
            Self::Headless(_) => {}
            Self::Nested(nested) => nested.schedule(),
        }
    }

    /// Shows the surfaces, which go from the topmost one to the lowest.
    pub(crate) fn draw<'a>(
        &mut self,
        output: &Output,
        surfaces: impl Iterator<Item = &'a WlSurface>,
    ) -> Result<(), DrawError> {
        match self {
            Self::Headless(_) => Ok(()),
            Self::Nested(nested) => nested.draw(output, surfaces),
        }
    }
}
