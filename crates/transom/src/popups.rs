//! Menus and other short-lived surfaces that belong to a window or a panel.

use smithay::{
    backend::renderer::{element::Kind, gles::GlesRenderer},
    reexports::{
        wayland_protocols::xdg::shell::server::{
            xdg_positioner::{Anchor, ConstraintAdjustment, Gravity},
            xdg_wm_base,
        },
        wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Physical, Point, Rectangle, SERIAL_COUNTER, Serial, Size},
    wayland::shell::xdg::{PopupSurface, PositionerState},
};
use tracing::debug;
use transom_config::Privacy;
use transom_core::OutputId;

use crate::{
    compositor::{State, root},
    layers::Layers,
    render::{self, Element},
    suggestions::Suggestions,
    targets::{self, Owner, Targets},
    viewer::{Look, Viewer},
    windows::{self, Windows},
};

/// All popups, from the oldest to the newest. Each one follows its parent.
#[derive(Debug, Default)]
pub(crate) struct Popups {
    list: Vec<Popup>,
    /// The window or panel that had the keyboard when the first grab began.
    focus: Option<WlSurface>,
    /// The popups of the input method, which lie above all others.
    pub(crate) suggestions: Suggestions,
}

/// What popups can belong to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hosts<'a> {
    pub(crate) windows: &'a Windows,
    pub(crate) layers: &'a Layers,
}

impl Hosts<'_> {
    /// The output that shows a window or panel, and where that begins on it.
    pub(crate) fn place(&self, host: &WlSurface) -> Option<(OutputId, Point<i32, Logical>)> {
        let window = self.windows.place(host);
        window.or_else(|| self.layers.place(host, self.windows))
    }

    /// Whether a window or panel belongs to an output, no matter if it can be
    /// seen there.
    pub(crate) fn is_on(&self, host: &WlSurface, output: OutputId) -> bool {
        self.windows.is_on(host, output) || self.layers.is_on(host, output)
    }

    /// Whether a viewer sees a window or panel as it is, and with it everything
    /// that belongs to it.
    pub(crate) fn are_open(&self, host: &WlSurface, viewer: Viewer) -> bool {
        let window = || Some(self.windows.privacy(self.windows.id_of(host)?));
        let privacy = || window().or_else(|| self.layers.privacy(host));
        viewer == Viewer::Display
            || viewer.look(privacy().unwrap_or(Privacy::STRICTEST)) == Look::Open
    }

    fn owner(&self, host: &WlSurface) -> Option<Owner> {
        let panel = || {
            self.layers
                .is_panel(host)
                .then(|| Owner::Panel(host.clone()))
        };
        self.windows.id_of(host).map(Owner::Window).or_else(panel)
    }
}

#[derive(Debug)]
struct Popup {
    surface: PopupSurface,
    /// The surface that it was opened from, which can be another popup.
    parent: WlSurface,
    /// The window or panel that it belongs to in the end.
    host: WlSurface,
    /// Whether it takes the keyboard and closes with a click elsewhere.
    has_grab: bool,
}

impl Popups {
    fn find(&self, surface: &WlSurface) -> Option<&Popup> {
        let mut list = self.list.iter();
        list.find(|popup| popup.surface.wl_surface() == surface)
    }

    /// The window or panel that a popup belongs to.
    pub(crate) fn host_of(&self, surface: &WlSurface) -> Option<&WlSurface> {
        let host = self.find(surface).map(|popup| &popup.host);
        host.or_else(|| self.suggestions.host_of(surface))
    }

    /// The window or panel that any surface belongs to in the end. A surface that
    /// belongs to neither is returned as it is.
    pub(crate) fn owner_of(&self, surface: &WlSurface) -> WlSurface {
        let root = root(surface);
        self.host_of(&root).cloned().unwrap_or(root)
    }

    /// The surfaces of all popups with what they belong to.
    pub(crate) fn surfaces(&self) -> impl Iterator<Item = (&WlSurface, &WlSurface)> + Clone {
        let list = self.list.iter();
        let shown = self.suggestions.shown();
        list.map(|popup| (popup.surface.wl_surface(), &popup.host))
            .chain(shown.map(|(surface, host, _)| (surface, host)))
    }

    /// The newest popup with a grab.
    fn top(&self) -> Option<&Popup> {
        self.list.iter().rfind(|popup| popup.has_grab)
    }

    /// The only client that gets the pointer, if a popup wants that.
    pub(crate) fn owner(&self) -> Option<Client> {
        self.top()?.surface.wl_surface().client()
    }

    /// The popup that has the keyboard.
    pub(crate) fn focused(&self) -> Option<&WlSurface> {
        let mut grabs = self.list.iter().rev().filter(|popup| popup.has_grab);
        let shown = grabs.find(|popup| targets::can_be_seen(popup.surface.wl_surface()));
        shown.map(|popup| popup.surface.wl_surface())
    }

    /// Where a surface begins, counted from what it belongs to. For a window or
    /// panel, that is zero.
    pub(crate) fn offset(&self, surface: &WlSurface) -> Point<i32, Logical> {
        let mut offset = Point::default();
        let mut next = self.find(surface);
        while let Some(popup) = next {
            let place = popup.surface.with_committed_state(|state| {
                let geometry = state.map(|state| state.geometry);
                geometry.unwrap_or_default().loc
            });
            offset += place;
            next = self.find(&popup.parent);
        }
        offset
    }

    /// Closes the popups that fit, together with all that were opened from
    /// them. Returns whether there were any.
    fn dismiss(&mut self, is_it: impl Fn(&Popup) -> bool) -> bool {
        let mut gone: Vec<Popup> = Vec::new();
        for popup in std::mem::take(&mut self.list) {
            let mut parents = gone.iter().map(|parent| parent.surface.wl_surface());
            if is_it(&popup) || parents.any(|parent| *parent == popup.parent) {
                gone.push(popup);
            } else {
                self.list.push(popup);
            }
        }
        for popup in gone.iter().rev() {
            popup.surface.send_popup_done();
        }
        !gone.is_empty()
    }

    /// Adds everything that is seen of popups on an output.
    pub(crate) fn elements(
        &self,
        renderer: &mut GlesRenderer,
        hosts: Hosts<'_>,
        (output, scale): (OutputId, f64),
        viewer: Viewer,
        elements: &mut Vec<Element<'_>>,
    ) {
        let above = self.places_above(hosts, output, scale);
        let above = above.filter(|(_, host, _)| hosts.are_open(host, viewer));
        let others = self.list.iter().rev();
        let others = others.filter(|popup| hosts.are_open(&popup.host, viewer));
        let others = others.filter_map(|popup| {
            let at = self.place(popup, hosts, output, scale)?;
            Some((popup.surface.wl_surface(), at))
        });
        for (surface, at) in above.map(|(surface, _, at)| (surface, at)).chain(others) {
            let parts = render::surface(renderer, surface, at, scale, Kind::Unspecified);
            elements.extend(parts.into_iter().map(Element::from));
        }
    }

    /// Adds a window with its popups as it looks alone, without anything around
    /// it. It begins at the origin.
    pub(crate) fn portrait(
        &self,
        renderer: &mut GlesRenderer,
        window: &WlSurface,
        scale: f64,
        elements: &mut Vec<Element<'_>>,
    ) {
        let popups = self.list.iter().rev();
        let popups = popups.filter(|popup| popup.host == *window);
        let popups = popups.map(|popup| popup.surface.wl_surface());
        for surface in popups.chain([window]) {
            let at = self.offset(surface) - windows::geometry(surface).loc;
            let at = at.to_f64().to_physical(scale).to_i32_round();
            let parts = render::surface(renderer, surface, at, scale, Kind::Unspecified);
            elements.extend(parts.into_iter().map(Element::from));
        }
    }

    /// Notes what the pointer can hit, in the order of
    /// [`elements`](Self::elements).
    pub(crate) fn aim(
        &self,
        hosts: Hosts<'_>,
        output: OutputId,
        scale: f64,
        targets: &mut Targets,
    ) {
        for (surface, host, at) in self.places_above(hosts, output, scale) {
            if let Some(owner) = hosts.owner(host) {
                targets.add_surface(&owner, surface, at, None);
            }
        }
        for popup in self.list.iter().rev() {
            let place = self.place(popup, hosts, output, scale);
            if let Some((at, owner)) = place.zip(hosts.owner(&popup.host)) {
                targets.add_surface(&owner, popup.surface.wl_surface(), at, None);
            }
        }
    }

    /// The surfaces of the input method that an output shows, with what the text
    /// belongs to and where they begin.
    fn places_above(
        &self,
        hosts: Hosts<'_>,
        output: OutputId,
        scale: f64,
    ) -> impl Iterator<Item = (&WlSurface, &WlSurface, Point<i32, Physical>)> {
        self.suggestions
            .shown()
            .filter_map(move |(surface, host, at)| {
                let place = hosts.place(host);
                let (_, start) = place.filter(|(place, _)| *place == output)?;
                let at = (start + at).to_f64().to_physical(scale);
                Some((surface, host, at.to_i32_round()))
            })
    }

    /// Where the surface of a popup begins on an output, if what it belongs to
    /// is shown there.
    fn place(
        &self,
        popup: &Popup,
        hosts: Hosts<'_>,
        output: OutputId,
        scale: f64,
    ) -> Option<Point<i32, Physical>> {
        let (_, host) = hosts
            .place(&popup.host)
            .filter(|(place, _)| *place == output)?;
        let surface = popup.surface.wl_surface();
        let at = host + self.offset(surface) - windows::geometry(surface).loc;
        Some(at.to_f64().to_physical(scale).to_i32_round())
    }
}

impl State {
    pub(crate) fn hosts(&self) -> Hosts<'_> {
        Hosts {
            windows: &self.windows,
            layers: &self.layers,
        }
    }

    /// Follows a client that opens a popup from a window, a panel or another
    /// popup.
    pub(crate) fn add_popup(&mut self, surface: PopupSurface, parent: WlSurface) {
        let host = self.popups.host_of(&parent);
        let is_host = self.windows.is_window(&parent) || self.layers.is_panel(&parent);
        match host.or(is_host.then_some(&parent)).cloned() {
            Some(host) => self.popups.list.push(Popup {
                surface,
                parent,
                host,
                has_grab: false,
            }),
            None => surface.send_popup_done(),
        }
    }

    /// Follows a popup that its client closed or took the picture away from.
    pub(crate) fn remove_popup(&mut self, surface: &WlSurface) {
        let Some(host) = self.popups.host_of(surface).cloned() else {
            return;
        };
        let list = &mut self.popups.list;
        list.retain(|popup| popup.surface.wl_surface() != surface);
        self.dismiss_popups(|popup| popup.parent == *surface);
        self.change(&host);
    }

    /// Follows a commit of the main surface of a popup.
    pub(crate) fn commit_popup(&mut self, surface: &WlSurface) {
        if self.popups.suggestions.host_of(surface).is_some() {
            self.arrange_suggestions();
        }
        let Some(popup) = self.popups.find(surface) else {
            return;
        };
        if popup.surface.get_parent_surface().is_none() {
            self.remove_popup(surface);
        } else if !popup.surface.is_initial_configure_sent() {
            let popup = &popup.surface;
            let positioner = popup.with_pending_state(|state| state.positioner);
            self.arrange(popup, positioner);
            if let Err(error) = popup.send_configure() {
                debug!(%error, "a popup was not placed");
            }
        }
    }

    /// Follows a client that wants its popup to have another place.
    pub(crate) fn move_popup(
        &mut self,
        surface: &PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        if self.popups.find(surface.wl_surface()).is_some() {
            self.arrange(surface, positioner);
            surface.send_repositioned(token);
        }
    }

    /// Places the popups again that want to follow what they belong to.
    pub(crate) fn follow_hosts(&self) {
        for popup in &self.popups.list {
            let popup = &popup.surface;
            let positioner = popup.with_committed_state(|state| {
                let positioner = state.map(|state| state.positioner);
                positioner.filter(|positioner| positioner.reactive)
            });
            if let Some(positioner) = positioner {
                self.arrange(popup, positioner);
                if let Err(error) = popup.send_pending_configure() {
                    debug!(%error, "a popup was not placed again");
                }
            }
        }
    }

    /// Decides where a popup goes, so that it lies on the output that shows
    /// what it belongs to. The client learns it with the next configure.
    fn arrange(&self, popup: &PopupSurface, positioner: PositionerState) {
        let visible = self.popups.find(popup.wl_surface()).and_then(|popup| {
            let (output, host) = self.hosts().place(&popup.host)?;
            let mut screens = self.screens.iter();
            let size = screens.find(|screen| screen.id == output)?.bounds().size;
            let parent = host + self.popups.offset(&popup.parent);
            let start = Point::default() - parent;
            Some(Rectangle::new(start, size.to_i32_floor()))
        });
        popup.with_pending_state(|state| {
            state.positioner = positioner;
            state.geometry = fit(sane(positioner), visible);
        });
    }

    /// Lets a popup have the keyboard and close with a click elsewhere, when
    /// its client asks for that because of something that the user did. A
    /// popup of the topmost one with a grab needs no reason of its own.
    pub(crate) fn grab_popup(&mut self, surface: &PopupSurface, serial: Serial) {
        let surface = surface.wl_surface();
        let Some(popup) = self.popups.find(surface) else {
            return;
        };
        let client = surface.client();
        let top = self.popups.top().map(|top| top.surface.wl_surface());
        let is_on_top = top.is_none_or(|top| *top == popup.parent);
        if !is_on_top && self.popups.owner() == client {
            surface.post_error(
                xdg_wm_base::Error::NotTheTopmostPopup,
                "the parent of a popup with a grab has to be the topmost one",
            );
            return;
        }
        let is_first = top.is_none();
        let is_free = self.layers.exclusive(&self.windows).is_none();
        let may_focus =
            self.holder() == Some(&popup.host) || (is_free && self.layers.is_panel(&popup.host));
        let may_focus = may_focus && self.lock.is_open();
        let has_reason = !is_first || self.presses.has(serial, client.as_ref());
        if !is_on_top || !may_focus || !has_reason {
            debug!("a popup without a reason was refused");
            self.dismiss_popups(|popup| popup.surface.wl_surface() == surface);
            return;
        }
        let mut list = self.popups.list.iter_mut();
        if let Some(popup) = list.find(|popup| popup.surface.wl_surface() == surface) {
            popup.has_grab = true;
        }
        if is_first {
            self.popups.focus = self.holder().cloned();
        }
        self.let_pointer_go(client, SERIAL_COUNTER.next_serial());
    }

    /// Closes all popups of a window or panel.
    pub(crate) fn dismiss_popups_of(&mut self, host: &WlSurface) {
        self.dismiss_popups(|popup| popup.host == *host);
    }

    /// Closes all popups with a grab.
    pub(crate) fn dismiss_grabs(&mut self) {
        self.dismiss_popups(|popup| popup.has_grab);
    }

    /// Closes the popups with a grab when another window or panel got the
    /// keyboard.
    pub(crate) fn check_grabs(&mut self) {
        let is_lost = self.popups.focus.as_ref() != self.holder();
        if is_lost && self.popups.top().is_some() {
            self.dismiss_grabs();
        }
    }

    fn dismiss_popups(&mut self, is_it: impl Fn(&Popup) -> bool) {
        if self.popups.dismiss(is_it) {
            for screen in &mut self.screens {
                screen.change();
            }
        }
    }
}

/// The largest distance or length that a client is believed to mean.
const LARGEST: i32 = u16::MAX as i32;

/// The same popup without numbers that nobody can calculate with.
fn sane(mut positioner: PositionerState) -> PositionerState {
    let length = |length: i32| length.clamp(1, LARGEST);
    let place = |place: i32| place.clamp(-LARGEST, LARGEST);
    let PositionerState {
        rect_size: size,
        anchor_rect: anchor,
        offset,
        ..
    } = &mut positioner;
    *size = Size::from((length(size.w), length(size.h)));
    anchor.size = Size::from((length(anchor.size.w), length(anchor.size.h)));
    for point in [&mut anchor.loc, offset] {
        *point = Point::from((place(point.x), place(point.y)));
    }
    positioner
}

/// Places a popup into `visible`, as far as its client allows that. Both are
/// relative to the parent. Without `visible`, it goes where the client wants it
/// first.
///
/// The protocol wants a popup back on its first side when it does not fit on
/// the other one either. When it would be cut off there, this still tries the
/// other side together with the remaining adjustments.
fn fit(
    positioner: PositionerState,
    visible: Option<Rectangle<i32, Logical>>,
) -> Rectangle<i32, Logical> {
    let Some(visible) = visible else {
        return positioner.get_geometry();
    };
    let first = positioner.get_unconstrained_geometry(visible);
    if visible.contains_rect(first) {
        return first;
    }
    let (x, y) = (ConstraintAdjustment::FlipX, ConstraintAdjustment::FlipY);
    let allowed = positioner.constraint_adjustment;
    let flips = [x, y, x | y].into_iter();
    let mut others = flips
        .filter(|flip| allowed.contains(*flip))
        .map(|flip| flipped(positioner, flip).get_unconstrained_geometry(visible));
    let fitting = others.find(|place| visible.contains_rect(*place));
    fitting.unwrap_or(first)
}

/// The same popup on the other side of its anchor.
fn flipped(mut positioner: PositionerState, flip: ConstraintAdjustment) -> PositionerState {
    let turn = |side: u32| {
        let turns = [
            (ConstraintAdjustment::FlipX, ACROSS_X),
            (ConstraintAdjustment::FlipY, ACROSS_Y),
        ];
        let turns = turns.iter().filter(|(axis, _)| flip.contains(*axis));
        turns.fold(side, |side, (_, across)| {
            let index = usize::try_from(side).ok();
            index
                .and_then(|index| across.get(index))
                .map_or(side, |it| *it)
        })
    };
    if let Ok(anchor) = Anchor::try_from(turn(positioner.anchor_edges.into())) {
        positioner.anchor_edges = anchor;
    }
    if let Ok(gravity) = Gravity::try_from(turn(positioner.gravity.into())) {
        positioner.gravity = gravity;
    }
    positioner
}

/// The other side for each side of a rectangle, from left to right. Sides have
/// the numbers of the protocol: none, top, bottom, left, right, top left,
/// bottom left, top right and bottom right.
const ACROSS_X: [u32; 9] = [0, 1, 2, 4, 3, 7, 8, 5, 6];

/// The same from top to bottom.
const ACROSS_Y: [u32; 9] = [0, 2, 1, 3, 4, 6, 5, 8, 7];

#[cfg(test)]
#[path = "popups_tests.rs"]
mod tests;
