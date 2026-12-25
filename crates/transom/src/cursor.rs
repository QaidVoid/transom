//! The picture that shows where the pointer is.

use std::{
    collections::{HashMap, hash_map::Entry},
    env,
    path::PathBuf,
    sync::PoisonError,
    time::Duration,
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                self, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                utils::RescaleRenderElement,
            },
            gles::{GlesError, GlesRenderer},
        },
    },
    input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Physical, Point, Rectangle, Transform},
    wayland::compositor::{SurfaceAttributes, with_states},
};
use tracing::warn;

use crate::{
    cursor_theme::{self, Design, Theme},
    render::{self, Element},
};

/// The size when nobody chose one.
const USUAL_SIZE: u16 = 24;

/// The least time that a picture of an animated cursor is shown.
const SHORTEST: Duration = Duration::from_millis(10);

/// What decides about the cursor when the configuration does not.
#[derive(Debug, Clone)]
pub(crate) struct Defaults {
    /// Where themes are. Without a directory, the built-in arrow is used.
    pub(crate) directories: Vec<PathBuf>,
    pub(crate) theme: String,
    pub(crate) size: u16,
}

impl Defaults {
    /// Knows no theme.
    pub(crate) fn none() -> Self {
        Self {
            directories: Vec::new(),
            theme: "default".to_owned(),
            size: USUAL_SIZE,
        }
    }

    /// Uses what other programs of the user use.
    pub(crate) fn from_environment() -> Self {
        let text = |name| env::var(name).ok().filter(|value| !value.is_empty());
        let size = text("XCURSOR_SIZE").and_then(|size| size.parse().ok());
        let none = Self::none();
        Self {
            directories: cursor_theme::usual_directories(),
            theme: text("XCURSOR_THEME").unwrap_or(none.theme),
            size: size
                .filter(|size| (8..=256).contains(size))
                .unwrap_or(none.size),
        }
    }

    /// The name of the theme and the size that a configuration leads to.
    pub(crate) fn resolve(&self, settings: &transom_config::Cursor) -> (String, u16) {
        let theme = settings.theme.as_ref().unwrap_or(&self.theme);
        (theme.clone(), settings.size.unwrap_or(self.size))
    }
}

/// The cursor and what it shows.
#[derive(Debug)]
struct Icon {
    surface: WlSurface,
    /// Where it begins, seen from the pointer.
    start: Point<i32, Logical>,
    /// The window or panel that it was dragged out of.
    origin: Option<WlSurface>,
}

/// What a viewer may see of the cursor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Visible {
    /// Whether it is there at all.
    pub(crate) has_image: bool,
    /// Whether it has the shape that a client gave it. Otherwise it is the
    /// usual arrow.
    pub(crate) has_shape: bool,
    /// Whether what it carries is there.
    pub(crate) has_icon: bool,
}

impl Visible {
    pub(crate) const ALL: Self = Self {
        has_image: true,
        has_shape: true,
        has_icon: true,
    };

    pub(crate) const NOTHING: Self = Self {
        has_image: false,
        has_shape: false,
        has_icon: false,
    };
}

#[derive(Debug)]
pub(crate) struct Cursor {
    defaults: Defaults,
    settings: transom_config::Cursor,
    theme: Theme,
    size: u16,
    /// The cursors that were used, by their name and the bits of the scale.
    loaded: HashMap<(CursorIcon, u64), Loaded>,
    image: CursorImageStatus,
    /// What the pointer carries, and where that begins relative to it.
    carried: Option<Icon>,
    /// Where the pointer is among the outputs. Nobody knows that before it is
    /// used for the first time.
    location: Option<Point<f64, Logical>>,
    /// How far the picture extends from the pointer at most.
    reach: f64,
    is_hidden: bool,
    hides: Option<Duration>,
    now: Duration,
    /// When the present image was chosen.
    start: Duration,
    /// When the next picture of an animation follows.
    next: Option<Duration>,
}

/// A picture of a theme as a part of a frame.
type Themed = RescaleRenderElement<MemoryRenderBufferRenderElement<GlesRenderer>>;

/// A cursor that is ready to be drawn.
#[derive(Debug)]
struct Loaded {
    pictures: Vec<Picture>,
    stretch: f64,
}

#[derive(Debug)]
struct Picture {
    buffer: MemoryRenderBuffer,
    hotspot: Point<f64, Physical>,
    delay: Duration,
}

impl Cursor {
    pub(crate) fn new(defaults: Defaults) -> Self {
        let settings = transom_config::Cursor::default();
        let (name, size) = defaults.resolve(&settings);
        Self {
            theme: Theme::new(name, defaults.directories.clone()),
            size,
            defaults,
            settings,
            loaded: HashMap::new(),
            image: CursorImageStatus::default_named(),
            carried: None,
            location: None,
            reach: f64::from(size),
            is_hidden: false,
            hides: None,
            now: Duration::ZERO,
            start: Duration::ZERO,
            next: None,
        }
    }

    /// Uses the settings of another configuration.
    pub(crate) fn configure(&mut self, settings: &transom_config::Cursor) {
        let (name, size) = self.defaults.resolve(settings);
        self.theme = Theme::new(name, self.defaults.directories.clone());
        self.size = size;
        self.settings = settings.clone();
        self.loaded.clear();
        self.wake();
    }

    /// The name of the theme, and the size.
    pub(crate) fn theme(&self) -> (&str, u16) {
        (self.theme.name(), self.size)
    }

    pub(crate) fn location(&self) -> Option<Point<f64, Logical>> {
        self.location
    }

    /// Whether the picture may be seen in an area while the pointer is at
    /// `location`.
    pub(crate) fn touches(
        &self,
        area: Rectangle<f64, Logical>,
        location: Point<f64, Logical>,
    ) -> bool {
        let nearest = location.constrain(area);
        let distance = location - nearest;
        distance.x.abs().max(distance.y.abs()) <= self.reach
    }

    pub(crate) fn move_to(&mut self, location: Point<f64, Logical>) {
        self.location = Some(location);
    }

    /// Shows the cursor, because the user uses the pointer. Returns whether it
    /// was hidden.
    pub(crate) fn wake(&mut self) -> bool {
        self.hides = self.settings.hide_after.map(|delay| self.now + delay);
        std::mem::take(&mut self.is_hidden)
    }

    /// Follows a key that a window gets. Returns whether the cursor hides now.
    pub(crate) fn typed(&mut self) -> bool {
        self.settings.hide_when_typing && !std::mem::replace(&mut self.is_hidden, true)
    }

    /// Notes the present time. Returns whether something looks different.
    pub(crate) fn elapse(&mut self, now: Duration) -> bool {
        self.now = now;
        let is_over = |time: &mut Duration| *time <= now;
        let hides = self.hides.take_if(is_over).is_some();
        let is_next = self.next.take_if(is_over).is_some();
        (hides && !std::mem::replace(&mut self.is_hidden, true)) || (is_next && !self.is_hidden)
    }

    /// The time at which [`elapse`](Self::elapse) has something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        [self.hides, self.next].into_iter().flatten().min()
    }

    /// Uses what a client asked for.
    pub(crate) fn set_image(&mut self, image: CursorImageStatus) {
        if self.image != image {
            self.start = self.now;
        }
        self.image = image;
    }

    /// Shows a surface next to the pointer, or none any more. `origin` is the
    /// window or panel that it was dragged out of, if anybody knows that.
    pub(crate) fn carry(&mut self, surface: Option<WlSurface>, origin: Option<WlSurface>) {
        self.carried = surface.map(|surface| Icon {
            start: moved(&surface).unwrap_or_default(),
            surface,
            origin,
        });
    }

    /// The window or panel that something was dragged out of. The outer value is
    /// missing when nothing is carried.
    pub(crate) fn origin(&self) -> Option<Option<&WlSurface>> {
        self.carried.as_ref().map(|icon| icon.origin.as_ref())
    }

    /// Follows a commit of a surface that is used as the cursor or next to it.
    /// When it moves its content, the place of the pointer in it moves the
    /// other way.
    pub(crate) fn committed(&mut self, surface: &WlSurface) {
        let carried = self
            .carried
            .as_mut()
            .filter(|icon| icon.surface == *surface);
        let is_hotspot = with_states(surface, |states| {
            states.data_map.get::<CursorImageSurfaceData>().is_some()
        });
        if carried.is_none() && !is_hotspot {
            return;
        }
        let Some(delta) = moved(surface) else {
            return;
        };
        if let Some(Icon { start, .. }) = carried {
            *start = Point::from((
                start.x.saturating_add(delta.x),
                start.y.saturating_add(delta.y),
            ));
        }
        with_states(surface, |states| {
            if let Some(data) = states.data_map.get::<CursorImageSurfaceData>() {
                let mut data = data.lock().unwrap_or_else(PoisonError::into_inner);
                data.hotspot -= delta;
            }
        });
    }

    /// The surfaces that clients use as the cursor and next to it.
    pub(crate) fn surfaces(&self) -> impl Iterator<Item = &WlSurface> + use<'_> {
        let image = match &self.image {
            CursorImageStatus::Surface(surface) => Some(surface),
            _ => None,
        };
        let carried = self.carried.as_ref().map(|icon| &icon.surface);
        let surfaces = image.into_iter().chain(carried);
        surfaces.filter(|surface| surface.is_alive())
    }

    /// Everything that is seen of the cursor and of what it carries on an output
    /// with this area among the others.
    pub(crate) fn elements(
        &mut self,
        renderer: &mut GlesRenderer,
        area: Rectangle<f64, Logical>,
        scale: f64,
        visible: Visible,
        elements: &mut Vec<Element<'_>>,
    ) {
        let is_near = |location: &Point<_, _>| self.touches(area, *location);
        let Some(location) = self.location.filter(is_near) else {
            return;
        };
        let point = location - area.loc;
        if !self.is_hidden && visible.has_image {
            self.draw_image(renderer, point, scale, visible.has_shape, elements);
        }
        let carried = self.carried.as_ref().filter(|_| visible.has_icon);
        if let Some(Icon { surface, start, .. }) = carried.filter(|it| it.surface.is_alive()) {
            let at = (point + start.to_f64()).to_physical(scale).to_i32_round();
            let parts = render::surface(renderer, surface, at, scale, Kind::Unspecified);
            let point = point.to_physical(scale).to_i32_round();
            self.reach = reach(&parts, point, scale).max(self.reach);
            elements.extend(parts.into_iter().map(Element::from));
        }
    }

    /// The picture of the cursor alone, with its point at the origin.
    pub(crate) fn image(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
        has_shape: bool,
        elements: &mut Vec<Element<'_>>,
    ) {
        if !self.is_hidden {
            self.draw_image(renderer, Point::default(), scale, has_shape, elements);
        }
    }

    fn draw_image(
        &mut self,
        renderer: &mut GlesRenderer,
        point: Point<f64, Logical>,
        scale: f64,
        has_shape: bool,
        elements: &mut Vec<Element<'_>>,
    ) {
        let icon = match &self.image {
            _ if !has_shape => CursorIcon::Default,
            CursorImageStatus::Hidden => return,
            CursorImageStatus::Surface(surface) if surface.is_alive() => {
                let start = point - hotspot(surface).to_f64();
                let at = start.to_physical(scale).to_i32_round();
                let kind = Kind::Cursor;
                let parts = render::surface(renderer, surface, at, scale, kind);
                let point = point.to_physical(scale).to_i32_round();
                self.reach = reach(&parts, point, scale).max(self.reach);
                elements.extend(parts.into_iter().map(Element::from));
                return;
            }
            CursorImageStatus::Surface(_) => CursorIcon::Default,
            CursorImageStatus::Named(icon) => *icon,
        };
        let loaded = match self.loaded.entry((icon, scale.to_bits())) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let design = self.theme.load(icon, self.size, scale);
                let design = design.or_else(|| {
                    let usual = CursorIcon::Default;
                    self.theme.load(usual, self.size, scale)
                });
                let arrow = || cursor_theme::arrow(self.size, scale);
                entry.insert(Loaded::new(&design.unwrap_or_else(arrow)))
            }
        };
        let (picture, left) = loaded.at(self.now.saturating_sub(self.start));
        let next = left.map(|left| self.now + left);
        self.next = [self.next, next].into_iter().flatten().min();
        let stretch = loaded.stretch;
        let start = point.to_physical(scale) - picture.hotspot.upscale(stretch);
        let start = start.to_i32_round();
        match picture.draw(renderer, start, scale, stretch) {
            Ok(element) => {
                let parts = std::slice::from_ref(&element);
                let point = point.to_physical(scale).to_i32_round();
                self.reach = reach(parts, point, scale).max(self.reach);
                elements.push(element.into());
            }
            Err(error) => warn!(%error, "the cursor could not be drawn"),
        }
    }
}

impl Loaded {
    fn new(design: &Design) -> Self {
        let pictures = design.pictures.iter().map(|picture| {
            let pixels = |number: u32| i32::try_from(number).expect("pictures are small");
            let size = (pixels(picture.width), pixels(picture.height));
            let format = Fourcc::Argb8888;
            let data = &picture.pixels;
            Picture {
                buffer: MemoryRenderBuffer::from_slice(
                    data,
                    format,
                    size,
                    1,
                    Transform::Normal,
                    None,
                ),
                hotspot: Point::from(picture.hotspot).to_f64(),
                delay: picture.delay.max(SHORTEST),
            }
        });
        Self {
            pictures: pictures.collect(),
            stretch: design.stretch,
        }
    }

    /// The picture that is shown after this time, and how long it stays.
    fn at(&self, elapsed: Duration) -> (&Picture, Option<Duration>) {
        let round: Duration = self.pictures.iter().map(|picture| picture.delay).sum();
        let first = self.pictures.first().expect("a cursor has a picture");
        if self.pictures.len() == 1 {
            return (first, None);
        }
        let mut left = nanos(elapsed) % nanos(round);
        for picture in &self.pictures {
            let delay = nanos(picture.delay);
            if left < delay {
                return (picture, Some(Duration::from_nanos(delay - left)));
            }
            left -= delay;
        }
        (first, Some(first.delay))
    }
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

impl Picture {
    /// Draws the picture so that one of its pixels takes `stretch` pixels of
    /// the output, whatever the scale of the output is.
    fn draw(
        &self,
        renderer: &mut GlesRenderer,
        at: Point<i32, Physical>,
        scale: f64,
        stretch: f64,
    ) -> Result<Themed, GlesError> {
        let (place, kind) = (at.to_f64(), Kind::Cursor);
        let buffer = &self.buffer;
        let picture = MemoryRenderBufferRenderElement::from_buffer(
            renderer, place, buffer, None, None, None, kind,
        )?;
        Ok(RescaleRenderElement::from_element(
            picture,
            at,
            stretch / scale,
        ))
    }
}

/// How far elements extend from a point, in logical pixels.
fn reach(elements: &[impl element::Element], from: Point<i32, Physical>, scale: f64) -> f64 {
    let distances = elements.iter().flat_map(|element| {
        let area = element.geometry(scale.into());
        let end = area.loc + area.size.to_point();
        [area.loc - from, end - from]
    });
    let distances = distances.map(|distance| distance.x.abs().max(distance.y.abs()));
    f64::from(distances.max().unwrap_or(0)) / scale
}

/// The place of the pointer in a surface that is used as the cursor.
fn hotspot(surface: &WlSurface) -> Point<i32, Logical> {
    with_states(surface, |states| {
        let data = states.data_map.get::<CursorImageSurfaceData>();
        let data = data.map(|data| data.lock().unwrap_or_else(PoisonError::into_inner));
        data.map(|data| data.hotspot).unwrap_or_default()
    })
}

/// How far the last commit of a surface moved its content.
fn moved(surface: &WlSurface) -> Option<Point<i32, Logical>> {
    with_states(surface, |states| {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        attributes.current().buffer_delta.take()
    })
}
