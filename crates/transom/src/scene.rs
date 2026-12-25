//! What the outputs show, from the windows that are there.

use std::time::Duration;

use smithay::{
    backend::renderer::{
        element::{Id, Kind, solid::SolidColorRenderElement},
        utils::CommitCounter,
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Size},
};
use transom_config::Privacy;
use transom_core::{OutputId, Placement, WindowId};

use crate::{render::Element, surface::SurfacePicture};

/// What all outputs show.
#[derive(Debug, Default)]
pub(crate) struct Scene {
    pub(crate) outputs: Vec<View>,
}

/// What one output shows.
#[derive(Debug)]
pub(crate) struct View {
    pub(crate) output: OutputId,
    /// The windows from the lowest to the highest.
    pub(crate) shown: Vec<Shown>,
    /// Whether one of them is fullscreen.
    pub(crate) is_covered: bool,
    /// Whether a scratch workspace covers what is not above.
    pub(crate) is_dimmed: bool,
}

/// A window that can be seen.
#[derive(Debug, Clone)]
pub(crate) struct Shown {
    pub(crate) placement: Placement,
    /// The width of the line around it.
    pub(crate) border: i32,
    pub(crate) frame: Frame,
    /// Whether it has the size that the user gives it with the pointer, even
    /// when its picture has another one.
    pub(crate) is_led: bool,
    /// Whether its edges have nothing to do with those of other windows.
    pub(crate) is_floating: bool,
    /// Whether it lies above what a scratch workspace covers.
    pub(crate) is_above: bool,
    /// What it waits for before it can be seen.
    pub(crate) arrival: Option<Arrival>,
}

/// A window that comes from another output. Outputs refresh at different
/// moments, so it can be seen only when the other one shows a picture without
/// it. Otherwise it would be on both for a moment.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Arrival {
    pub(crate) from: OutputId,
    /// The number of the last picture of that output that can have it.
    last: Option<u64>,
    /// When it is seen in any case.
    pub(crate) until: Duration,
}

/// The pictures of an output, by their numbers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pictures {
    /// The one that was drawn last.
    pub(crate) drawn: u64,
    /// The one that is visible.
    pub(crate) visible: u64,
}

impl Arrival {
    /// Whether the window can be seen. `pictures` are those of the other
    /// output, if that shows any.
    fn is_over(&mut self, pictures: Option<Pictures>, now: Duration) -> bool {
        pictures.is_none_or(|pictures| {
            let last = *self.last.get_or_insert(pictures.drawn);
            pictures.visible > last || self.until <= now
        })
    }
}

impl Scene {
    /// The windows of an output that can be seen, from the lowest to the
    /// highest.
    pub(crate) fn on(&self, output: OutputId) -> impl DoubleEndedIterator<Item = &Shown> {
        let shown = self.view(output).into_iter().flat_map(|view| &view.shown);
        shown.filter(|shown| shown.arrival.is_none())
    }

    /// Replaces what is shown until now. A window that comes from another output
    /// waits for that one, until `until` at most.
    pub(crate) fn replace(&mut self, mut next: Self, until: Duration) {
        let views = next.outputs.iter();
        let shown = views.flat_map(|view| view.shown.iter().map(|shown| (view.output, shown)));
        let arrivals: Vec<_> = shown
            .map(|(output, shown)| self.arrival(shown.placement.window, output, until))
            .map(|arrival| arrival.filter(|(window, it)| !next.has(it.from, *window)))
            .collect();
        let shown = next.outputs.iter_mut().flat_map(|view| &mut view.shown);
        for (shown, arrival) in shown.zip(arrivals) {
            shown.arrival = arrival.map(|(_, arrival)| arrival);
        }
        *self = next;
    }

    /// What a window waits for when it is on this output from now on.
    fn arrival(
        &self,
        window: WindowId,
        to: OutputId,
        until: Duration,
    ) -> Option<(WindowId, Arrival)> {
        let known = self.outputs.iter().filter_map(|view| {
            let mut shown = view.shown.iter();
            let shown = shown.find(|shown| shown.placement.window == window)?;
            Some((view.output, shown.arrival))
        });
        let known: Vec<_> = known.collect();
        if known
            .iter()
            .any(|(on, arrival)| *on == to && arrival.is_none())
        {
            return None;
        }
        let (from, arrival) = known.first()?;
        let arrival = arrival.unwrap_or(Arrival {
            from: *from,
            last: None,
            until,
        });
        Some((window, arrival))
    }

    fn has(&self, output: OutputId, window: WindowId) -> bool {
        let shown = self.view(output).into_iter().flat_map(|view| &view.shown);
        shown
            .map(|shown| shown.placement.window)
            .any(|other| other == window)
    }

    /// Lets windows be seen that waited for another output. Returns whether
    /// there are any.
    pub(crate) fn admit(
        &mut self,
        pictures: impl Fn(OutputId) -> Option<Pictures>,
        now: Duration,
    ) -> bool {
        let mut is_changed = false;
        for shown in self.outputs.iter_mut().flat_map(|view| &mut view.shown) {
            let is_over = |arrival: &mut Arrival| arrival.is_over(pictures(arrival.from), now);
            if shown.arrival.as_mut().is_some_and(is_over) {
                shown.arrival = None;
                is_changed = true;
            }
        }
        is_changed
    }

    /// When the first window is seen in any case that waits for an output.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let shown = self.outputs.iter().flat_map(|view| &view.shown);
        shown.filter_map(|shown| Some(shown.arrival?.until)).min()
    }

    /// Whether a fullscreen window covers an output.
    pub(crate) fn is_covered(&self, output: OutputId) -> bool {
        self.view(output).is_some_and(|view| view.is_covered)
    }

    /// Whether a scratch workspace covers what an output shows.
    pub(crate) fn is_dimmed(&self, output: OutputId) -> bool {
        self.view(output).is_some_and(|view| view.is_dimmed)
    }

    fn view(&self, output: OutputId) -> Option<&View> {
        self.outputs.iter().find(|view| view.output == output)
    }

    pub(crate) fn windows(&self) -> impl Iterator<Item = WindowId> {
        let shown = self.outputs.iter().flat_map(|view| &view.shown);
        shown.map(|shown| shown.placement.window)
    }

    /// Shows a window above all others on some outputs and nowhere else.
    pub(crate) fn lift(&mut self, window: &Shown, is_on: impl Fn(OutputId) -> bool) {
        for view in &mut self.outputs {
            let is_other = |other: &Shown| other.placement.window != window.placement.window;
            view.shown.retain(is_other);
            if is_on(view.output) {
                view.shown.push(Shown {
                    is_above: true,
                    ..window.clone()
                });
            }
        }
    }

    /// Where a window is shown. One that the user moves across outputs is on
    /// several.
    pub(crate) fn find(&self, window: WindowId) -> Option<(OutputId, &Shown)> {
        self.outputs.iter().find_map(|view| {
            let mut shown = view.shown.iter();
            let shown = shown.find(|shown| shown.placement.window == window)?;
            Some((view.output, shown))
        })
    }
}

/// The space of a window on an output, in physical pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Space {
    /// With the line around it.
    pub(crate) outside: Rectangle<i32, Physical>,
    /// Without the line around it.
    pub(crate) inside: Rectangle<i32, Physical>,
    /// Whether the picture of the window may be larger than the inside.
    pub(crate) is_tight: bool,
}

impl Space {
    /// Puts both rectangles, which are given relative to the output, on whole
    /// pixels.
    ///
    /// The inside begins on a pixel and has the size that the picture of a
    /// client has at this scale, so that the picture is not stretched. The
    /// outer edges are where those of the neighbors are. The line between them
    /// takes the pixel by which the two can differ. A window that is floating
    /// has no neighbors, so its line is the same on all sides.
    pub(crate) fn new(
        outside: Rectangle<i32, Logical>,
        inside: Rectangle<i32, Logical>,
        scale: f64,
        is_floating: bool,
    ) -> Self {
        let (start, inner) = (pixel(outside.loc, scale), pixel(inside.loc, scale));
        let wanted = pixel(inside.size.to_point(), scale);
        let end = match is_floating {
            true => inner + wanted + (inner - start),
            false => pixel(outside.loc + outside.size.to_point(), scale),
        };
        let line = i32::from(outside != inside);
        let room = end - inner - Point::from((line, line));
        let size = Point::<i32, Physical>::from((wanted.x.min(room.x), wanted.y.min(room.y)));
        let size = Point::from((size.x.max(0), size.y.max(0)));
        Self {
            outside: Rectangle::new(start, (end - start).to_size()),
            inside: Rectangle::new(inner, size.to_size()),
            is_tight: size != wanted,
        }
    }
}

/// The pixel at which something is.
pub(crate) fn pixel(at: Point<i32, Logical>, scale: f64) -> Point<i32, Physical> {
    at.to_f64().to_physical(scale).to_i32_round()
}

/// The last picture of a window that is gone, for as long as the others have
/// not taken its place.
#[derive(Debug)]
pub(crate) struct Ghost {
    pub(crate) window: WindowId,
    pub(crate) output: OutputId,
    pub(crate) surface: WlSurface,
    pub(crate) space: Space,
    pub(crate) picture: Vec<SurfacePicture>,
    /// Who could see it when it was made.
    pub(crate) privacy: Privacy,
}

/// The line around a window, and what fills it where the window is missing.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    edges: [Id; 4],
    cover: Id,
    filling: Id,
    commit: CommitCounter,
    color: [f32; 4],
}

impl Frame {
    pub(crate) fn new(color: [f32; 4]) -> Self {
        Self {
            edges: std::array::from_fn(|_| Id::new()),
            cover: Id::new(),
            filling: Id::new(),
            commit: CommitCounter::default(),
            color,
        }
    }

    pub(crate) fn set_color(&mut self, color: [f32; 4]) {
        if self.color != color {
            self.color = color;
            self.commit.increment();
        }
    }

    /// Something that nobody sees. It lies above the picture of a window for as
    /// long as that is cut, so that the whole space is drawn again when it is
    /// not cut any more, even if the client says that less has changed.
    pub(crate) fn cover(&self, space: Space) -> Element<'static> {
        let (id, area) = (self.cover.clone(), space.inside);
        let kind = Kind::Unspecified;
        SolidColorRenderElement::new(id, area, CommitCounter::default(), [0.0; 4], kind).into()
    }

    /// Fills the space inside of the line.
    pub(crate) fn fill(&self, space: Space, color: [f32; 4]) -> Element<'static> {
        let (id, area) = (self.filling.clone(), space.inside);
        let kind = Kind::Unspecified;
        SolidColorRenderElement::new(id, area, self.commit, color, kind).into()
    }

    pub(crate) fn draw(&self, space: Space, elements: &mut Vec<Element<'_>>) {
        let Space {
            outside, inside, ..
        } = space;
        let end = |rect: Rectangle<i32, Physical>| rect.loc + rect.size.to_point();
        let between = |x: i32, y: i32, end_x: i32, end_y: i32| {
            let size = Size::from(((end_x - x).max(0), (end_y - y).max(0)));
            Rectangle::new(Point::from((x, y)), size)
        };
        let (start, outer) = (outside.loc, end(outside));
        let (inner_start, inner) = (inside.loc, end(inside));
        let sides = [
            between(start.x, start.y, outer.x, inner_start.y),
            between(start.x, inner.y, outer.x, outer.y),
            between(start.x, inner_start.y, inner_start.x, inner.y),
            between(inner.x, inner_start.y, outer.x, inner.y),
        ];
        for (id, side) in self.edges.iter().zip(sides) {
            let kind = Kind::Unspecified;
            let edge =
                SolidColorRenderElement::new(id.clone(), side, self.commit, self.color, kind);
            elements.push(edge.into());
        }
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
