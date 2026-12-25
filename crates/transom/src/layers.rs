//! Panels, wallpapers and other surfaces that belong to an output and not to a
//! window.

use smithay::{
    backend::renderer::{
        element::{Id, Kind, solid::SolidColorRenderElement},
        gles::GlesRenderer,
        utils::{CommitCounter, with_renderer_surface_state},
    },
    output::Output,
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerSurface, WlrLayerShellHandler,
            WlrLayerShellState,
        },
        xdg::PopupSurface,
    },
};
use transom_config::{PanelRules, Privacy};
use transom_core::{Input, OutputId, Rect};

use crate::{
    compositor::State,
    render::{self, Element},
    scene,
    targets::{Owner, Targets},
    viewer::{BOX, Look, Viewer},
    windows::Windows,
};

/// The largest distance or length that a client is believed to mean.
const LARGEST: i32 = u16::MAX as i32;

/// All panels, from the oldest to the newest.
#[derive(Debug)]
pub(crate) struct Layers {
    shell: WlrLayerShellState,
    list: Vec<Panel>,
    /// Whether a panel changed in a way that moves it or something else.
    is_stale: bool,
    focus: Option<Focus>,
    /// Missing until a configuration is loaded.
    rules: Option<PanelRules>,
}

/// A surface that belongs to an output.
#[derive(Debug)]
struct Panel {
    surface: LayerSurface,
    output: OutputId,
    /// Whether its client wants to show it.
    is_open: bool,
    wish: Wish,
    /// Where it begins on its output.
    place: Point<i32, Logical>,
    /// What its program calls it.
    name: String,
    privacy: Privacy,
    /// Names the plain area that hides it from some viewers.
    cover: Id,
}

/// The panel to which the user gave the keyboard.
#[derive(Debug)]
struct Focus {
    panel: WlSurface,
    /// The window that had the focus then. The panel loses the keyboard when
    /// another one gets it.
    window: Option<WlSurface>,
}

/// What a client said about its panel with the last commit.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wish {
    layer: Layer,
    /// Width and height, where zero means as much as there is.
    size: Size<i32, Logical>,
    anchor: Anchor,
    /// How much space it wants for itself. A negative one says that it ignores
    /// the space of others.
    zone: i32,
    /// The edge at which it wants that space, when its anchors do not say it.
    edge: Option<Anchor>,
    /// The distance from the left and right edge, and from the upper and lower
    /// one.
    margins: [(i32, i32); 2],
    keyboard: KeyboardInteractivity,
    /// The size of its picture, while it has one.
    picture: Option<Size<i32, Logical>>,
}

impl Wish {
    fn new(layer: Layer) -> Self {
        Self {
            layer,
            size: Size::default(),
            anchor: Anchor::empty(),
            zone: 0,
            edge: None,
            margins: [(0, 0); 2],
            keyboard: KeyboardInteractivity::None,
            picture: None,
        }
    }

    fn read(surface: &LayerSurface) -> Self {
        let size = |size: Size<i32, Logical>| {
            Size::from((size.w.clamp(0, LARGEST), size.h.clamp(0, LARGEST)))
        };
        let margin = |margin: i32| margin.clamp(-LARGEST, LARGEST);
        let picture = with_renderer_surface_state(surface.wl_surface(), |state| {
            state.view().map(|view| size(view.dst))
        });
        surface.with_cached_state(|state| Self {
            layer: state.layer,
            size: size(state.size),
            anchor: state.anchor,
            zone: i32::from(state.exclusive_zone).clamp(-1, LARGEST),
            edge: state.exclusive_edge,
            margins: [
                (margin(state.margin.left), margin(state.margin.right)),
                (margin(state.margin.top), margin(state.margin.bottom)),
            ],
            keyboard: state.keyboard_interactivity,
            picture: picture.flatten(),
        })
    }

    /// The edge at which it takes space away from others.
    fn reserved_edge(&self) -> Option<Anchor> {
        if self.zone <= 0 || self.edge.is_some() {
            return self.edge.filter(|_| self.zone > 0);
        }
        let edges = self.anchor;
        let [horizontal, vertical] = EDGES.map(|[start, end]| start | end);
        let sides = [
            (Anchor::TOP, horizontal),
            (Anchor::BOTTOM, horizontal),
            (Anchor::LEFT, vertical),
            (Anchor::RIGHT, vertical),
        ];
        let mut sides = sides.into_iter();
        let side = sides.find(|(edge, across)| edges == *edge || edges == *edge | *across);
        side.map(|(edge, _)| edge)
    }

    /// Where it begins with the size that it has, and the size that it is asked
    /// to have.
    fn place(&self, bounds: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let along = |axis: usize, (start, length): (i32, i32), wanted: i32, taken: Option<i32>| {
            let [is_before, is_after] = EDGES[axis].map(|edge| self.anchor.contains(edge));
            let (before, after) = self.margins[axis];
            let before = if is_before { before } else { 0 };
            let after = if is_after { after } else { 0 };
            let space = length - before - after;
            let given = if wanted == 0 { space.max(1) } else { wanted };
            let spare = space - taken.unwrap_or(given);
            let at = match (is_before, is_after) {
                (true, false) => 0,
                (true, true) if wanted == 0 => 0,
                (false, true) => spare,
                _ => spare / 2,
            };
            (given, start + before + at)
        };
        let (Rectangle { loc, size }, taken) = (bounds, self.picture);
        let (width, x) = along(0, (loc.x, size.w), self.size.w, taken.map(|it| it.w));
        let (height, y) = along(1, (loc.y, size.h), self.size.h, taken.map(|it| it.h));
        Rectangle::new((x, y).into(), (width, height).into())
    }

    /// Takes the space that it wants for itself away from an area.
    fn reserve(&self, area: &mut Rectangle<i32, Logical>) {
        let Some(edge) = self.reserved_edge() else {
            return;
        };
        let [(left, right), (top, bottom)] = self.margins;
        let taken = |margin: i32, length: i32| (self.zone + margin).clamp(0, length);
        let (width, height) = (area.size.w, area.size.h);
        if edge == Anchor::TOP {
            area.loc.y += taken(top, height);
            area.size.h -= taken(top, height);
        } else if edge == Anchor::BOTTOM {
            area.size.h -= taken(bottom, height);
        } else if edge == Anchor::LEFT {
            area.loc.x += taken(left, width);
            area.size.w -= taken(left, width);
        } else {
            area.size.w -= taken(right, width);
        }
    }
}

/// The left and right edge, and the upper and lower one.
const EDGES: [[Anchor; 2]; 2] = [[Anchor::LEFT, Anchor::RIGHT], [Anchor::TOP, Anchor::BOTTOM]];

/// From the topmost layer to the lowest.
const LAYERS: [Layer; 4] = [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background];

/// Places panels on an output of this size. Those that want space for
/// themselves come first, from the topmost layer to the lowest. Returns the
/// place of each, and the space that is left for windows.
///
/// A panel without a picture gets a place but takes no space away yet.
fn arrange(
    output: Size<i32, Logical>,
    panels: &[Wish],
) -> (Vec<Rectangle<i32, Logical>>, Rectangle<i32, Logical>) {
    let whole = Rectangle::from_size(output);
    let mut usable = whole;
    let mut places = vec![whole; panels.len()];
    for is_reserving in [true, false] {
        for layer in LAYERS {
            for (place, panel) in places.iter_mut().zip(panels) {
                let has_edge = panel.reserved_edge().is_some();
                if panel.layer != layer || has_edge != is_reserving {
                    continue;
                }
                let bounds = if panel.zone < 0 { whole } else { usable };
                *place = panel.place(bounds);
                if panel.picture.is_some() {
                    panel.reserve(&mut usable);
                }
            }
        }
    }
    (places, usable)
}

impl Panel {
    /// Whether it can be seen at the moment. A fullscreen window lies above
    /// everything but the topmost layer.
    fn is_shown(&self, windows: &Windows) -> bool {
        let is_covered = self.wish.layer != Layer::Overlay && windows.covers(self.output);
        self.wish.picture.is_some() && !is_covered
    }

    /// Whether it gets the keyboard without being asked.
    fn wants_all_keys(&self) -> bool {
        let is_above = matches!(self.wish.layer, Layer::Overlay | Layer::Top);
        is_above && self.wish.keyboard == KeyboardInteractivity::Exclusive
    }
}

impl Layers {
    pub(crate) fn new(shell: WlrLayerShellState) -> Self {
        Self {
            shell,
            list: Vec::new(),
            is_stale: false,
            focus: None,
            rules: None,
        }
    }

    /// Uses other rules.
    pub(crate) fn configure(&mut self, rules: &PanelRules) {
        for panel in &mut self.list {
            panel.privacy = rules.privacy(&panel.name);
        }
        self.rules = Some(rules.clone());
    }

    /// Who can see a panel.
    pub(crate) fn privacy(&self, surface: &WlSurface) -> Option<Privacy> {
        self.find(surface).map(|panel| panel.privacy)
    }

    fn find(&self, surface: &WlSurface) -> Option<&Panel> {
        let mut list = self.list.iter();
        list.find(|panel| panel.surface.wl_surface() == surface)
    }

    pub(crate) fn is_panel(&self, surface: &WlSurface) -> bool {
        self.find(surface).is_some()
    }

    /// Whether a panel belongs to an output, no matter if it can be seen.
    pub(crate) fn is_on(&self, surface: &WlSurface, output: OutputId) -> bool {
        self.find(surface)
            .is_some_and(|panel| panel.output == output)
    }

    /// The output that shows a panel, and where the panel begins on it.
    pub(crate) fn place(
        &self,
        surface: &WlSurface,
        windows: &Windows,
    ) -> Option<(OutputId, Point<i32, Logical>)> {
        let panel = self.find(surface).filter(|panel| panel.is_shown(windows))?;
        Some((panel.output, panel.place))
    }

    /// The name, the output and the layer of every panel that is shown.
    pub(crate) fn describe(&self) -> impl Iterator<Item = (&str, OutputId, Layer)> {
        let open = self.list.iter().filter(|panel| panel.is_open);
        open.map(|panel| (panel.name.as_str(), panel.output, panel.wish.layer))
    }

    /// The surfaces of all panels.
    pub(crate) fn all(&self) -> impl Iterator<Item = &WlSurface> {
        self.list.iter().map(|panel| panel.surface.wl_surface())
    }

    /// The surfaces of all panels of an output.
    pub(crate) fn surfaces(&self, output: OutputId) -> impl Iterator<Item = &WlSurface> + Clone {
        let list = self.list.iter();
        list.filter(move |panel| panel.output == output)
            .map(|panel| panel.surface.wl_surface())
    }

    /// The panel that takes all keys. It is the newest one of the topmost
    /// layer.
    pub(crate) fn exclusive(&self, windows: &Windows) -> Option<&WlSurface> {
        let list = self.list.iter();
        let wanting = list.filter(|panel| panel.wants_all_keys() && panel.is_shown(windows));
        let first = wanting.max_by_key(|panel| panel.wish.layer == Layer::Overlay);
        first.map(|panel| panel.surface.wl_surface())
    }

    /// The panel that has the keyboard.
    pub(crate) fn focused(&self, windows: &Windows) -> Option<&WlSurface> {
        let given = self.focus.as_ref().map(|focus| &focus.panel);
        self.exclusive(windows).or(given)
    }

    /// Gives a panel the keyboard when it accepts that, or takes it away from
    /// the one that has it.
    pub(crate) fn focus(&mut self, panel: Option<&WlSurface>, windows: &Windows) {
        let panel = panel.and_then(|panel| self.find(panel));
        let panel = panel.filter(|panel| panel.wish.keyboard != KeyboardInteractivity::None);
        self.focus = panel.map(|panel| Focus {
            panel: panel.surface.wl_surface().clone(),
            window: windows.focused().cloned(),
        });
    }

    /// Takes the keyboard away from a panel that does not want it any more, or
    /// when a window got the focus.
    pub(crate) fn check_focus(&mut self, windows: &Windows) {
        let stays = self.focus.as_ref().is_some_and(|focus| {
            focus.window.as_ref() == windows.focused()
                && self.find(&focus.panel).is_some_and(|panel| {
                    panel.wish.keyboard != KeyboardInteractivity::None && panel.is_shown(windows)
                })
        });
        if !stays {
            self.focus = None;
        }
    }

    /// Follows a commit of the main surface of a panel.
    pub(crate) fn commit(&mut self, surface: &WlSurface) {
        let mut list = self.list.iter_mut();
        let Some(panel) = list.find(|panel| panel.surface.wl_surface() == surface) else {
            return;
        };
        let wish = Wish::read(&panel.surface);
        let is_open = wish.picture.is_some() || panel.wish.picture.is_none();
        self.is_stale |= wish != panel.wish || is_open != panel.is_open;
        (panel.wish, panel.is_open) = (wish, is_open);
    }

    /// Lets the panels find their places again, because an output changed.
    pub(crate) fn disturb(&mut self) {
        self.is_stale = true;
    }

    /// Places the panels of an output and tells their clients. Returns the
    /// space that is left for windows.
    fn arrange(&mut self, output: OutputId, size: Size<i32, Logical>) -> Rectangle<i32, Logical> {
        let list = self.list.iter_mut();
        let mut panels: Vec<_> = list
            .filter(|panel| panel.output == output && panel.is_open)
            .collect();
        let wishes: Vec<_> = panels.iter().map(|panel| panel.wish).collect();
        let (places, usable) = arrange(size, &wishes);
        for (panel, place) in panels.iter_mut().zip(places) {
            panel.place = place.loc;
            let surface = &panel.surface;
            surface.with_pending_state(|state| state.size = Some(place.size));
            surface.send_pending_configure();
        }
        usable
    }

    /// Adds what is seen of some layers on an output.
    pub(crate) fn elements(
        &self,
        renderer: &mut GlesRenderer,
        layers: &[Layer],
        (output, scale): (OutputId, f64),
        viewer: Viewer,
        elements: &mut Vec<Element<'_>>,
    ) {
        for (panel, at) in self.pictures(layers, output, scale) {
            match viewer.look(panel.privacy) {
                Look::Open => {}
                Look::Missing => continue,
                Look::Boxed => {
                    let size = panel.wish.picture.unwrap_or_default();
                    let size = scene::pixel(size.to_point(), scale).to_size();
                    let (id, area) = (panel.cover.clone(), Rectangle::new(at, size));
                    let commit = CommitCounter::default();
                    let kind = Kind::Unspecified;
                    let cover = SolidColorRenderElement::new(id, area, commit, BOX, kind);
                    elements.push(cover.into());
                    continue;
                }
            }
            let surface = panel.surface.wl_surface();
            let parts = render::surface(renderer, surface, at, scale, Kind::Unspecified);
            elements.extend(parts.into_iter().map(Element::from));
        }
    }

    /// Notes what the pointer can hit, in the order of
    /// [`elements`](Self::elements).
    pub(crate) fn aim(
        &self,
        layers: &[Layer],
        output: OutputId,
        scale: f64,
        targets: &mut Targets,
    ) {
        for (panel, at) in self.pictures(layers, output, scale) {
            let surface = panel.surface.wl_surface();
            targets.add_surface(&Owner::Panel(surface.clone()), surface, at, None);
        }
    }

    /// The panels of some layers with their places, from the topmost one to
    /// the lowest.
    fn pictures(
        &self,
        layers: &[Layer],
        output: OutputId,
        scale: f64,
    ) -> impl Iterator<Item = (&Panel, Point<i32, Physical>)> {
        layers.iter().flat_map(move |layer| {
            let list = self.list.iter().rev();
            let list = list.filter(move |panel| {
                let is_here = panel.output == output && panel.wish.layer == *layer;
                is_here && panel.wish.picture.is_some()
            });
            list.map(move |panel| {
                let at = panel.place.to_f64().to_physical(scale).to_i32_round();
                (panel, at)
            })
        })
    }
}

/// The layers above and below the windows of an output. While a viewer sees that
/// one of them is fullscreen, only the topmost layer is there.
pub(crate) fn around(
    windows: &Windows,
    output: OutputId,
    viewer: Viewer,
) -> (&'static [Layer], &'static [Layer]) {
    if windows.covers_for(viewer, output) {
        (&[Layer::Overlay], &[])
    } else {
        LAYERS.split_at(2)
    }
}

impl State {
    /// Places the panels again after something changed, and tells the windows
    /// how much space is left. Returns whether anything changed.
    pub(crate) fn arrange_layers(&mut self) -> bool {
        if !std::mem::take(&mut self.layers.is_stale) {
            return false;
        }
        for screen in &self.screens {
            let area = render::area(&screen.output);
            let size = Size::from((area.width(), area.height()));
            let Rectangle { loc, size } = self.layers.arrange(screen.id, size);
            let usable = Rect::new(area.left() + loc.x, area.top() + loc.y, size.w, size.h);
            self.windows.tell(Input::OutputChanged {
                output: screen.id,
                area,
                usable,
            });
        }
        true
    }

    /// Closes the panels of an output that goes away.
    pub(crate) fn close_layers(&mut self, output: OutputId) {
        let is_gone = |panel: &mut Panel| panel.output == output;
        let gone: Vec<_> = self.layers.list.extract_if(.., is_gone).collect();
        for panel in gone {
            self.dismiss_popups_of(panel.surface.wl_surface());
            panel.surface.send_close();
        }
    }
}

impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layers.shell
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        layer: Layer,
        name: String,
    ) {
        let output = match output {
            None => self.windows.model.active_output(),
            Some(output) => {
                let output = Output::from_resource(&output);
                let mut screens = self.screens.iter();
                let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
                screen.map(|screen| screen.id)
            }
        };
        match output {
            Some(output) => self.layers.list.push(Panel {
                surface,
                output,
                is_open: false,
                wish: Wish::new(layer),
                place: Point::default(),
                privacy: self
                    .layers
                    .rules
                    .as_ref()
                    .map_or(Privacy::STRICTEST, |rules| rules.privacy(&name)),
                name,
                cover: Id::new(),
            }),
            None => surface.send_close(),
        }
    }

    fn new_popup(&mut self, parent: LayerSurface, popup: PopupSurface) {
        self.add_popup(popup, parent.wl_surface().clone());
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        let surface = surface.wl_surface();
        self.dismiss_popups_of(surface);
        self.layers
            .list
            .retain(|panel| panel.surface.wl_surface() != surface);
        self.layers.is_stale = true;
    }
}

#[cfg(test)]
#[path = "layers_tests.rs"]
mod tests;
