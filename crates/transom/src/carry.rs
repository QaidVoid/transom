//! Things that the user drags from one client to another, such as a file.

use std::{any::Any, time::Duration};

use smithay::{
    input::{
        Seat,
        dnd::{DnDGrab, DndGrabHandler, DndTarget, GrabType, Source},
        pointer::{CursorIcon, CursorImageStatus, Focus, GrabStartData},
    },
    reexports::wayland_server::{
        Client, Resource,
        protocol::{wl_data_source::WlDataSource, wl_surface::WlSurface},
    },
    utils::{IsAlive, Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::selection::data_device::WaylandDndGrabHandler,
};
use transom_core::{
    Action, Direction, Input, Origin, OutputId, OutputRef, ViewChange, WindowId, WindowRef,
    WorkspaceId, WorkspaceRef,
};

use crate::{compositor::State, keyboard::input_time};

/// How often the view moves while the pointer is at an edge.
const TICK: Duration = Duration::from_millis(4);

/// Something that the pointer carries until its button goes up.
#[derive(Debug)]
pub(crate) struct Carried {
    owner: Owner,
    before: Before,
    /// The workspaces whose views do not follow the focus for now.
    held: Vec<WorkspaceId>,
    edge: Option<Edge>,
    hover: Option<Hover>,
    end: Option<End>,
}

/// What a client lets the user carry.
#[derive(Debug)]
enum Owner {
    /// Something for all clients.
    Source(WlDataSource),
    /// Something for nobody but the client of this surface.
    Surface(WlSurface),
}

/// What the user saw when it began.
#[derive(Debug)]
struct Before {
    /// The outputs with the numbers of their workspaces, and the scratch
    /// workspaces that cover these.
    shown: Vec<(OutputId, u32, Option<WorkspaceId>)>,
    active: Option<OutputId>,
    focused: Option<WindowId>,
}

/// An edge of an output that the pointer is at.
#[derive(Debug)]
struct Edge {
    output: OutputId,
    side: Direction,
    /// When something happens next, or up to when the view has moved.
    from: Duration,
    /// The part of a pixel by which the view still has to move.
    rest: f64,
}

/// A window that the pointer is over.
#[derive(Debug)]
struct Hover {
    window: WindowId,
    /// When it comes to the front, unless it did already.
    raise: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// Somebody took it.
    Taken,
    Cancelled,
}

impl Owner {
    fn new(source: &dyn Any) -> Option<Self> {
        let data = source.downcast_ref::<WlDataSource>().cloned();
        let surface = || source.downcast_ref::<WlSurface>().cloned();
        data.map(Self::Source)
            .or_else(|| surface().map(Self::Surface))
    }

    fn client(&self) -> Option<Client> {
        match self {
            Self::Source(source) => source.client(),
            Self::Surface(surface) => surface.client(),
        }
    }

    fn is_alive(&self) -> bool {
        match self {
            Self::Source(source) => source.alive(),
            Self::Surface(surface) => surface.alive(),
        }
    }
}

impl Carried {
    /// Whether a client may learn that the pointer carries this over it.
    pub(crate) fn is_for(&self, client: &Client) -> bool {
        let is_shared = matches!(self.owner, Owner::Source(_));
        is_shared || self.owner.client().as_ref() == Some(client)
    }

    /// When there is something to do although the pointer rests.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let edge = self.edge.as_ref().map(|edge| match edge.side {
            Direction::Left | Direction::Right => edge.from + TICK,
            Direction::Up | Direction::Down => edge.from,
        });
        let raise = self.hover.as_ref().and_then(|hover| hover.raise);
        [edge, raise].into_iter().flatten().min()
    }
}

/// The edge of an area at which a place is, and how deep in it, from zero to
/// one. In a corner, that is the nearest one.
fn edge_at(
    area: Rectangle<f64, Logical>,
    place: Point<f64, Logical>,
    width: u16,
) -> Option<(Direction, f64)> {
    let (start, end) = (area.loc, area.loc + area.size.to_point());
    let distances = [
        (Direction::Left, place.x - start.x),
        (Direction::Right, end.x - place.x),
        (Direction::Up, place.y - start.y),
        (Direction::Down, end.y - place.y),
    ];
    let nearest = distances
        .into_iter()
        .min_by(|(_, a), (_, b)| a.total_cmp(b));
    let width = f64::from(width);
    nearest
        .filter(|(_, distance)| *distance < width)
        .map(|(side, distance)| (side, 1.0 - distance / width))
}

impl State {
    /// Whether the pointer carries something.
    pub(crate) fn carries(&self) -> bool {
        self.carried.is_some()
    }

    fn before(&self) -> Before {
        let model = &self.windows.model;
        let shown = model.outputs().filter_map(|(id, output)| {
            let workspace = model.workspace(output.shown()?)?;
            Some((id, workspace.number, output.above()))
        });
        Before {
            shown: shown.collect(),
            active: model.active_output(),
            focused: model.focused_window(),
        }
    }

    /// Lets go of what is carried, as if it had never been taken.
    pub(crate) fn cancel_carrying(&mut self, now: Duration) {
        if self.carried.is_some() {
            let location = self.cursor.location().unwrap_or_default();
            self.point_at(None, location, now);
            let handle = self.pointer.handle.clone();
            handle.unset_grab(self, SERIAL_COUNTER.next_serial(), input_time(now));
            self.forget_buttons(now);
            self.finish_carrying(now);
        }
    }

    /// Moves the view and changes the workspace when the pointer is at an edge,
    /// and brings the window below it to the front.
    pub(crate) fn elapse_carrying(&mut self, now: Duration) {
        let mut carried = self.carried.iter();
        if carried.any(|carried| carried.end.is_none() && !carried.owner.is_alive()) {
            self.cancel_carrying(now);
        }
        self.finish_carrying(now);
        let location = self.cursor.location();
        if let Some(location) = location.filter(|_| self.carries()) {
            self.hold_views();
            self.push_edge(location, now);
            self.raise_below(location, now);
        }
    }

    /// Lets no view follow the focus that can be seen now.
    fn hold_views(&mut self) {
        let Some(carried) = &mut self.carried else {
            return;
        };
        let shown = self.windows.model.outputs();
        let shown = shown.flat_map(|(_, output)| output.in_view());
        let new: Vec<_> = shown.filter(|id| !carried.held.contains(id)).collect();
        carried.held.extend(&new);
        for id in new {
            self.move_view(WorkspaceRef::Id(id), ViewChange::Hold);
        }
    }

    fn move_view(&mut self, workspace: WorkspaceRef, change: ViewChange) {
        let action = Action::MoveView { workspace, change };
        let _ = self.windows.act(action, Origin::User);
    }

    fn show_workspace(&mut self, workspace: WorkspaceRef) {
        let action = Action::ShowWorkspace(workspace);
        let _ = self.windows.act(action, Origin::User);
    }

    fn push_edge(&mut self, location: Point<f64, Logical>, now: Duration) {
        let Some(carried) = &mut self.carried else {
            return;
        };
        let settings = &self.dragging;
        let mut screens = self.screens.iter();
        let near = screens.find_map(|screen| {
            let area = screen.bounds();
            let is_here = area.contains(location);
            let edge = is_here.then(|| edge_at(area, location, settings.edge));
            edge.flatten().map(|edge| (screen.id, edge))
        });
        let Some((output, (side, depth))) = near else {
            carried.edge = None;
            return;
        };
        let is_same = |edge: &&mut Edge| edge.output == output && edge.side == side;
        let edge = match carried.edge.as_mut().filter(is_same) {
            Some(edge) => edge,
            None => carried.edge.insert(Edge {
                output,
                side,
                from: now
                    + match side {
                        Direction::Left | Direction::Right => settings.scroll_after,
                        Direction::Up | Direction::Down => settings.switch_after,
                    },
                rest: 0.0,
            }),
        };
        if now < edge.from {
            return;
        }
        let on_output = WorkspaceRef::On(OutputRef::Id(output));
        let toward_end = matches!(side, Direction::Right | Direction::Down);
        if matches!(side, Direction::Up | Direction::Down) {
            edge.from = now + settings.switch_after;
            self.show_workspace(on_output);
            self.show_workspace(match toward_end {
                true => WorkspaceRef::Next,
                false => WorkspaceRef::Previous,
            });
            return;
        }
        let elapsed = (now - edge.from).as_secs_f64();
        edge.from = now;
        edge.rest += f64::from(settings.scroll_speed) * depth * elapsed;
        #[expect(clippy::cast_possible_truncation, reason = "it saturates")]
        let distance = edge.rest as i32;
        edge.rest -= f64::from(distance);
        if distance != 0 {
            let by = if toward_end { distance } else { -distance };
            self.move_view(on_output, ViewChange::Within(by));
        }
    }

    fn raise_below(&mut self, location: Point<f64, Logical>, now: Duration) {
        let (output, hit) = self.hit(location);
        let Some(carried) = &mut self.carried else {
            return;
        };
        let Some((output, window)) = output.zip(hit.window) else {
            carried.hover = None;
            return;
        };
        let is_same = |hover: &&mut Hover| hover.window == window;
        let hover = match carried.hover.as_mut().filter(is_same) {
            Some(hover) => hover,
            None => carried.hover.insert(Hover {
                window,
                raise: self.dragging.raise_after.map(|delay| now + delay),
            }),
        };
        if hover.raise.take_if(|raise| *raise <= now).is_some() {
            self.windows.tell(Input::Pointer {
                output,
                window: Some(window),
                is_pressed: true,
            });
        }
    }

    /// Follows the end that the pointer brought about. A client that took
    /// something gets the focus like after a click.
    pub(crate) fn finish_carrying(&mut self, now: Duration) {
        let Some(carried) = self.carried.take_if(|carried| carried.end.is_some()) else {
            return;
        };
        let is_cancelled = carried.end == Some(End::Cancelled);
        self.change_cursor();
        self.cursor.carry(None, None);
        self.cursor.set_image(CursorImageStatus::default_named());
        self.change_cursor();
        if is_cancelled {
            self.go_back(&carried.before);
        }
        for id in carried.held {
            let change = ViewChange::Release {
                cancel: is_cancelled,
            };
            self.move_view(WorkspaceRef::Id(id), change);
        }
        if !is_cancelled {
            let target = self.pointer.target.as_ref();
            let client = target.and_then(|(surface, _)| surface.client());
            self.click(now);
            self.presses.drop_on(client);
        }
    }

    /// Shows the same workspaces as before, and gives the focus back.
    fn go_back(&mut self, before: &Before) {
        for (output, number, above) in &before.shown {
            let model = &self.windows.model;
            let Some(now) = model.output(*output) else {
                continue;
            };
            let shown = now.shown().and_then(|id| model.workspace(id));
            let is_other = shown.is_some_and(|shown| shown.number != *number);
            if is_other || now.above() != *above {
                self.show_workspace(WorkspaceRef::On(OutputRef::Id(*output)));
                self.show_workspace(WorkspaceRef::Number(*number));
                if let Some(above) = above {
                    self.show_workspace(WorkspaceRef::Id(*above));
                }
            }
        }
        if let Some(active) = before.active
            && self.windows.model.active_output() != Some(active)
        {
            self.show_workspace(WorkspaceRef::On(OutputRef::Id(active)));
        }
        if let Some(window) = before.focused
            && self.windows.model.focused_window() != Some(window)
        {
            let action = Action::FocusWindow(WindowRef::Id(window));
            let _ = self.windows.act(action, Origin::User);
        }
    }
}

impl WaylandDndGrabHandler for State {
    /// Takes something along that a client offers. That has to come from a
    /// button which the user pressed on this client and still holds.
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        kind: GrabType,
    ) {
        let owner = Owner::new(&source);
        let client = owner.as_ref().and_then(Owner::client);
        let button = self.pointer.held_since(serial, client.as_ref());
        let place = self.cursor.location();
        let is_free = kind == GrabType::Pointer && !self.carries() && self.pointer.drag.is_none();
        let (Some(owner), Some(button), Some(location), true) = (owner, button, place, is_free)
        else {
            source.cancel();
            return;
        };
        let start = GrabStartData {
            focus: None,
            button,
            location,
        };
        let origin = self.pointer.target.as_ref();
        let origin = origin.map(|(surface, _)| self.popups.owner_of(surface));
        let grab = DnDGrab::new_pointer(&self.display, start, source, seat);
        self.carried = Some(Carried {
            owner,
            before: self.before(),
            held: Vec::new(),
            edge: None,
            hover: None,
            end: None,
        });
        let handle = self.pointer.handle.clone();
        handle.set_grab(self, grab, serial, Focus::Clear);
        handle.frame(self);
        self.pointer.let_go();
        self.cursor.carry(icon, origin);
        let image = CursorImageStatus::Named(CursorIcon::Grabbing);
        self.cursor.set_image(image);
        self.change_cursor();
        self.aim(self.windows.now());
    }
}

/// Smithay calls this while nobody else can use the pointer, so it only notes
/// what happened.
impl DndGrabHandler for State {
    fn dropped(
        &mut self,
        target: Option<DndTarget<'_, Self>>,
        validated: bool,
        _: Seat<Self>,
        _: Point<f64, Logical>,
    ) {
        if let Some(carried) = &mut self.carried {
            let is_private = matches!(carried.owner, Owner::Surface(_));
            let is_taken = validated || (is_private && target.is_some());
            let end = if is_taken { End::Taken } else { End::Cancelled };
            carried.end = Some(end);
        }
    }

    fn cancelled(&mut self, _: Seat<Self>, _: Point<f64, Logical>) {
        if let Some(carried) = &mut self.carried {
            carried.end = Some(End::Cancelled);
        }
    }
}
