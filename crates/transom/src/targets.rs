//! What the pointer can hit in a frame.

use std::{ops::Range, sync::PoisonError};

use smithay::{
    backend::renderer::utils::{RendererSurfaceStateUserData, with_renderer_surface_state},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::compositor::{
        RectangleKind, SurfaceAttributes, SurfaceData, TraversalAction, get_parent,
        with_surface_tree_downward,
    },
};
use transom_core::WindowId;

use crate::scene::Space;

/// Everything in a frame that the pointer can hit, as it was when the frame was
/// drawn. What a client changes afterwards counts only once it can be seen.
///
/// All places are relative to the output.
#[derive(Debug, Default)]
pub(crate) struct Targets {
    scale: f64,
    /// From the topmost one to the lowest.
    list: Vec<Target>,
    /// The input regions of all surfaces, one after the other.
    regions: Vec<(RectangleKind, Rectangle<i32, Logical>)>,
}

/// What a surface belongs to in the end.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Owner {
    Window(WindowId),
    Panel(WlSurface),
    /// What is shown while the session is locked.
    Lock,
}

#[derive(Debug)]
enum Target {
    Surface {
        owner: Owner,
        surface: WlSurface,
        origin: Point<f64, Logical>,
        size: Size<i32, Logical>,
        /// The place of its input region in the list, unless all of it takes
        /// input.
        region: Option<Range<usize>>,
        /// The only part of the output on which it can be seen.
        part: Option<Rectangle<i32, Physical>>,
    },
    /// The line around a window.
    Line { window: WindowId, space: Space },
    /// An area that hides what is below it. It belongs to a window, or to one
    /// that is gone.
    Area {
        window: Option<WindowId>,
        area: Rectangle<i32, Physical>,
    },
}

/// What is below the pointer.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Hit {
    pub(crate) window: Option<WindowId>,
    /// The panel, when there is no window.
    pub(crate) panel: Option<WlSurface>,
    /// The surface, and where it begins on the output.
    pub(crate) surface: Option<(WlSurface, Point<f64, Logical>)>,
}

impl Targets {
    /// Forgets everything and starts a frame with this scale.
    pub(crate) fn start(&mut self, scale: f64) {
        self.scale = scale;
        self.list.clear();
        self.regions.clear();
    }

    /// Adds a surface and everything that belongs to it below what is there
    /// already. `at` is where the surface begins.
    pub(crate) fn add_surface(
        &mut self,
        owner: &Owner,
        surface: &WlSurface,
        at: Point<i32, Physical>,
        part: Option<Rectangle<i32, Physical>>,
    ) {
        let place = |states: &SurfaceData, origin: Point<f64, Logical>| {
            let state = states.data_map.get::<RendererSurfaceStateUserData>()?;
            let view = state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .view()?;
            Some((origin + view.offset.to_f64(), view.dst))
        };
        with_surface_tree_downward(
            surface,
            at.to_f64().to_logical(self.scale),
            |_, states, origin| match place(states, *origin) {
                Some((origin, _)) => TraversalAction::DoChildren(origin),
                None => TraversalAction::SkipChildren,
            },
            |surface, states, origin| {
                let Some((origin, size)) = place(states, *origin) else {
                    return;
                };
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                let region = attributes.current().input_region.as_ref().map(|region| {
                    let start = self.regions.len();
                    self.regions.extend_from_slice(&region.rects);
                    start..self.regions.len()
                });
                self.list.push(Target::Surface {
                    owner: owner.clone(),
                    surface: surface.clone(),
                    origin,
                    size,
                    region,
                    part,
                });
            },
            |_, _, _| true,
        );
    }

    pub(crate) fn add_line(&mut self, window: WindowId, space: Space) {
        self.list.push(Target::Line { window, space });
    }

    pub(crate) fn add_area(&mut self, window: Option<WindowId>, area: Rectangle<i32, Physical>) {
        self.list.push(Target::Area { window, area });
    }

    /// What lies at a point.
    pub(crate) fn hit(&self, point: Point<f64, Logical>) -> Hit {
        let pixel = point.to_physical(self.scale).to_i32_floor();
        for target in &self.list {
            match target {
                Target::Surface {
                    owner,
                    surface,
                    origin,
                    size,
                    region,
                    part,
                } => {
                    let inside = point - *origin;
                    let is_hit = part.is_none_or(|part| part.contains(pixel))
                        && Rectangle::from_size(size.to_f64()).contains(inside)
                        && self.takes(region.as_ref(), inside.to_i32_floor());
                    if is_hit {
                        let surface = can_be_seen(surface).then(|| (surface.clone(), *origin));
                        let (window, panel) = match owner {
                            Owner::Window(window) => (Some(*window), None),
                            Owner::Panel(panel) => (None, Some(panel.clone())),
                            Owner::Lock => (None, None),
                        };
                        return Hit {
                            window,
                            panel,
                            surface,
                        };
                    }
                }
                Target::Line { window, space } => {
                    if space.outside.contains(pixel) && !space.inside.contains(pixel) {
                        return Hit {
                            window: Some(*window),
                            ..Hit::default()
                        };
                    }
                }
                Target::Area { window, area } => {
                    if area.contains(pixel) {
                        return Hit {
                            window: *window,
                            ..Hit::default()
                        };
                    }
                }
            }
        }
        Hit::default()
    }

    /// Whether an input region has a point. Later parts of it change what the
    /// earlier ones said.
    fn takes(&self, region: Option<&Range<usize>>, point: Point<i32, Logical>) -> bool {
        let Some(region) = region else {
            return true;
        };
        let mut parts = self.regions[region.clone()].iter().rev();
        let last = parts.find(|(_, part)| part.contains(point));
        matches!(last, Some((RectangleKind::Add, _)))
    }

    /// Where a surface begins on the output.
    pub(crate) fn origin_of(&self, wanted: &WlSurface) -> Option<Point<f64, Logical>> {
        self.list.iter().find_map(|target| match target {
            Target::Surface {
                surface, origin, ..
            } if surface == wanted => Some(*origin),
            _ => None,
        })
    }
}

/// Whether a surface and all those that it belongs to still have a picture.
pub(crate) fn can_be_seen(surface: &WlSurface) -> bool {
    let has_picture = |surface: &WlSurface| {
        let picture = || with_renderer_surface_state(surface, |state| state.view().is_some());
        surface.is_alive() && picture() == Some(true)
    };
    let mut surface = surface.clone();
    loop {
        if !has_picture(&surface) {
            return false;
        }
        match get_parent(&surface) {
            Some(parent) => surface = parent,
            None => return true,
        }
    }
}
