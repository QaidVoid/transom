//! The windows of clients: how they enter the model, and what the model tells
//! them.

use std::{collections::BTreeSet, time::Duration};

use smithay::{
    backend::renderer::{
        element::{Kind, utils::CropRenderElement},
        gles::GlesRenderer,
        utils::with_renderer_surface_state,
    },
    desktop::utils::bbox_from_surface_tree,
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
            shell::server::{xdg_toplevel, xdg_wm_base},
        },
        wayland_server::{
            Client, DisplayHandle, Resource,
            backend::{ClientId, protocol::ProtocolError},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Physical, Point, Rectangle, SERIAL_COUNTER, Serial, Size},
    wayland::{
        compositor::{Barrier, SurfaceData, with_states},
        foreign_toplevel_list::{ForeignToplevelHandle, ForeignToplevelListState},
        shell::xdg::{
            ShellClient, SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData,
            dialog::ToplevelDialogHint,
        },
        xdg_toplevel_tag::XdgToplevelTagSurfaceData,
    },
};
use tracing::{debug, info, warn};
use transom_config::{
    Decorations, FocusRequests, HideFrom, Identity, Live, Matching, Opening, Privacy, Rules,
    Situation,
};
use transom_core::{
    Action, Anchor, Change, Changes, Definition, FloatCommand, Input, Landing, Limits, NewWindow,
    Origin, OutputId, OutputRef, Permissions, Pin, Placement, Plan, Rect, Refusal, Spot,
    State as Model, Switch, WindowCommand, WindowId, WindowRef, WindowState, WorkspaceId,
    WorkspaceRef,
};

use transom_ipc as ipc;

use crate::{
    compositor::{State, attention},
    pace,
    render::{self, Element},
    scene::{self, Frame, Ghost, Pictures, Scene, Shown, Space, View},
    targets::{Owner, Targets},
    transaction::Transactions,
    viewer::{BOX, Look, Viewer},
};

/// The largest width and height that a client is believed to have.
const LARGEST: i32 = u16::MAX as i32;

/// How long a program that was started for a scratchpad has to open its window.
const SLOW_START: Duration = Duration::from_secs(30);

/// How long a window can take to open in another program after the one that was
/// started for it ended.
const HANDOVER: Duration = Duration::from_secs(5);

/// How long a window waits at most until the output that it leaves shows a
/// picture without it.
const PARTING: Duration = Duration::from_millis(150);

/// The color of the line around the focused window.
const FOCUSED: [f32; 4] = [0.37, 0.64, 0.98, 1.0];

/// The color of the line around the other windows.
const UNFOCUSED: [f32; 4] = [0.24, 0.26, 0.30, 1.0];

/// The same two for windows that are pinned.
const FOCUSED_PIN: [f32; 4] = [0.98, 0.72, 0.35, 1.0];
const UNFOCUSED_PIN: [f32; 4] = [0.52, 0.40, 0.22, 1.0];

/// The color of the line around the windows of a client that does not answer.
const STUCK: [f32; 4] = [0.92, 0.34, 0.30, 1.0];

/// The color that lies above the place where a dragged tile would go.
const LANDING: [f32; 4] = [0.09, 0.16, 0.24, 0.25];

/// What darkens the workspace that a scratch workspace covers.
const DIM: [f32; 4] = [0.0, 0.0, 0.0, 0.5];

/// The width of the line around that place.
const LANDING_LINE: i32 = 2;

/// How long a client may take to answer before it counts as stuck.
const PATIENCE: Duration = Duration::from_secs(5);

/// The edges of a window that can touch others.
const EDGES: [xdg_toplevel::State; 4] = [
    xdg_toplevel::State::TiledLeft,
    xdg_toplevel::State::TiledRight,
    xdg_toplevel::State::TiledTop,
    xdg_toplevel::State::TiledBottom,
];

/// A workspace from the settings, by what tells it apart there.
#[derive(Debug)]
pub(crate) enum FirstUse {
    /// A fixed one, by its number.
    Fixed(u32),
    /// A scratch workspace, by its name.
    Scratch(String),
}

/// All windows, and what the configuration says about them.
#[derive(Debug)]
pub(crate) struct Windows {
    pub(crate) model: Model,
    rules: Rules,
    /// When the session started.
    start: Duration,
    /// The time of the last call from outside.
    now: Duration,
    /// What the outputs show.
    scene: Scene,
    /// The pictures of windows that are gone and still part of the scene.
    ghosts: Vec<Ghost>,
    transactions: Transactions,
    /// Counts the configurations that were loaded.
    generation: u32,
    border: i32,
    list: Vec<Window>,
    questions: Vec<Question>,
    /// The clients that will be ended.
    unresponsive: Vec<Client>,
    /// The place that a dragged tile would take, and what shows it.
    landing: Option<Landing>,
    landing_frame: Frame,
    /// Darkens what a scratch workspace covers.
    dim_frame: Frame,
    /// Where the pointer is among the outputs.
    pub(crate) pointer: Option<transom_core::Point>,
    /// The numbers of the fixed workspaces that were shown, and the names of the
    /// scratch workspaces.
    used: BTreeSet<u32>,
    used_scratch: BTreeSet<String>,
    /// The programs that were started for scratchpads and have no window yet.
    starts: Vec<Awaited>,
    /// Whether the windows may have to be told something.
    is_stale: bool,
    /// Whether [`describe`](Self::describe) may say something else than before.
    pub(crate) has_news: bool,
}

/// A window of a client, whether or not it can be seen already.
#[derive(Debug)]
struct Window {
    toplevel: ToplevelSurface,
    /// The process that connected its client to the compositor.
    process: Option<i32>,
    /// Its name in the model, from its first picture to its last.
    id: Option<WindowId>,
    created: Duration,
    matching: Matching,
    /// Who can see it because of a parent that it does not have any more.
    inherited: Option<Privacy>,
    opening: Opening,
    /// Whether the rules for opening are over, because the user did something
    /// with the window or one of them came late already.
    is_settled: bool,
    request: Request,
    border: i32,
    /// The size that it was asked to have, and since which configure.
    asked: Option<(Serial, Option<transom_core::Size>)>,
    /// The size in the last configure.
    sent: Option<Size<i32, Logical>>,
    /// The last configure that asked for another size than the window has.
    resized: Option<Serial>,
    /// Whether the outputs did not wait any longer for that size.
    is_late: bool,
    /// Whether the user gives it another size with the pointer. It is then
    /// asked for one size at a time, and nobody waits for it.
    is_led: bool,
    /// Whether its client took its picture away, but the commit that does so
    /// is not applied yet.
    is_leaving: bool,
    /// Whether the protocol wants a configure even when nothing changed.
    is_waiting: bool,
    /// What stands for the window in the list from which programs choose what to
    /// record.
    entry: Option<ForeignToplevelHandle>,
    /// Whether the entry says what is true.
    is_listed: bool,
    /// The start for a scratchpad whose token its client used for it.
    start: Option<u64>,
    /// Whether the client asks who draws the edges, and whom it wants to.
    decoration: Option<Option<Mode>>,
    frame: Frame,
}

/// A program that was started for a scratchpad and has no window yet.
#[derive(Debug)]
struct Awaited {
    /// The name of the scratchpad.
    scratchpad: String,
    number: u64,
    /// Whether the program was asked for.
    is_begun: bool,
    /// Until when its window belongs to the scratchpad.
    until: Duration,
    /// The windows that were open before.
    others: BTreeSet<WindowId>,
}

/// What a client asked for before its window opened.
#[derive(Debug, Default)]
struct Request {
    is_maximized: bool,
    is_fullscreen: bool,
    output: Option<OutputId>,
}

/// A question whether a client is still there.
#[derive(Debug)]
struct Question {
    client: ShellClient,
    until: Duration,
    /// Whether the time is over.
    is_late: bool,
}

/// What a window should be told.
#[derive(Debug, Clone, Copy)]
struct Wish {
    /// The size of its content, or none when the client chooses.
    size: Option<transom_core::Size>,
    /// Whether it may take another size whenever it likes.
    is_free: bool,
    border: i32,
    bounds: transom_core::Size,
    has_focus: bool,
    is_pinned: bool,
    is_stuck: bool,
    is_maximized: bool,
    is_fullscreen: bool,
    has_tiled_edges: bool,
    /// Whether the user drags one of its edges.
    is_resizing: bool,
    /// Who draws its edges.
    decorations: Mode,
    /// Whether another size would come from the user who drags something.
    can_be_led: bool,
}

impl Windows {
    /// There are no windows yet.
    pub(crate) fn new(start: Duration, config: &transom_config::Config) -> Self {
        Self {
            model: Model::new(),
            rules: config.rules.clone(),
            start,
            now: start,
            scene: Scene::default(),
            ghosts: Vec::new(),
            transactions: Transactions::default(),
            generation: 0,
            border: config.border,
            list: Vec::new(),
            questions: Vec::new(),
            unresponsive: Vec::new(),
            pointer: None,
            used: BTreeSet::new(),
            used_scratch: BTreeSet::new(),
            starts: Vec::new(),
            landing: None,
            landing_frame: Frame::new(FOCUSED),
            dim_frame: Frame::new(DIM),
            is_stale: false,
            has_news: true,
        }
    }

    /// Uses another configuration.
    pub(crate) fn configure(&mut self, config: &transom_config::Config) {
        self.generation += 1;
        self.border = config.border;
        self.rules = config.rules.clone();
        for index in 0..self.list.len() {
            let matching = self.matching(index);
            let window = &mut self.list[index];
            window.opening = self.rules.opening(&matching);
            window.matching = matching;
        }
        for ghost in &mut self.ghosts {
            ghost.privacy = Privacy::STRICTEST;
        }
        self.tell(Input::Configured(config.settings.clone()));
        self.is_stale = true;
    }

    /// Changes the model and does what follows from that. Something that the
    /// model refuses changes nothing.
    pub(crate) fn tell(&mut self, input: Input) -> Changes {
        self.try_to(input).unwrap_or_else(|refusal| {
            debug!(%refusal, "nothing was changed");
            Changes::default()
        })
    }

    /// Changes the model like [`tell`](Self::tell).
    ///
    /// # Errors
    ///
    /// Fails when the model refuses it. Nothing changes then.
    fn try_to(&mut self, input: Input) -> Result<Changes, Refusal> {
        let changes = self.model.apply(input)?;
        self.has_news = true;
        self.is_stale |= changes.windows || changes.focus || !changes.arrange.is_empty();
        for id in &changes.close {
            self.close(*id);
        }
        if let Some(start) = &changes.start {
            self.starts.push(Awaited {
                scratchpad: start.scratchpad.clone(),
                number: start.number,
                is_begun: false,
                until: self.now + SLOW_START,
                others: self.model.windows().map(|(id, _)| id).collect(),
            });
        }
        Ok(changes)
    }

    /// Does what somebody asked for.
    ///
    /// # Errors
    ///
    /// Fails when the model refuses it. Nothing changes then.
    pub(crate) fn act(&mut self, action: Action, origin: Origin) -> Result<(), Refusal> {
        if matches!(origin, Origin::User | Origin::Program)
            && let Some(id) = subject(&action, self.model.focused_window())
            && let Some(window) = self.list.iter_mut().find(|it| it.id == Some(id))
        {
            window.is_settled = true;
        }
        self.try_to(self::action(action, origin)).map(drop)
    }

    /// Lets the user take hold of a window. Returns whether that is possible.
    pub(crate) fn start_drag(&mut self, id: WindowId, input: Input) -> bool {
        self.tell(input);
        let has_started = self.model.drag().is_some_and(|drag| drag.window == id);
        let window = self.list.iter_mut().find(|it| it.id == Some(id));
        if let Some(window) = window.filter(|_| has_started) {
            window.is_settled = true;
        }
        has_started
    }

    pub(crate) fn add(&mut self, toplevel: ToplevelSurface, process: Option<i32>) {
        self.list.push(Window {
            toplevel,
            process,
            id: None,
            created: self.now,
            matching: Matching::default(),
            inherited: None,
            opening: Opening::default(),
            is_settled: false,
            request: Request::default(),
            border: self.border,
            asked: None,
            sent: None,
            resized: None,
            is_late: false,
            is_led: false,
            is_leaving: false,
            is_waiting: false,
            entry: None,
            is_listed: false,
            start: None,
            decoration: None,
            frame: Frame::new(UNFOCUSED),
        });
        self.identify(self.list.len() - 1);
    }

    pub(crate) fn remove(&mut self, toplevel: &ToplevelSurface) {
        if let Some(index) = self.position(toplevel.wl_surface()) {
            self.unmap(index);
            let window = self.list.remove(index);
            if let Some(entry) = window.entry {
                entry.send_closed();
            }
        }
    }

    fn position(&self, surface: &WlSurface) -> Option<usize> {
        let mut windows = self.list.iter();
        windows.position(|window| window.toplevel.wl_surface() == surface)
    }

    /// Whether a surface belongs to an output, no matter if it can be seen
    /// there. One that can be seen belongs to the outputs that show it, even
    /// when it will go to another one in a moment.
    pub(crate) fn is_on(&self, root: &WlSurface, output: OutputId) -> bool {
        let index = self.position(root);
        index.is_some_and(|index| self.belongs_to(&self.list[index], output))
    }

    fn belongs_to(&self, window: &Window, output: OutputId) -> bool {
        let mut shown = self.scene.on(output);
        shown.any(|it| Some(it.placement.window) == window.id) || self.home(window) == Some(output)
    }

    /// Whether an output shows a window.
    pub(crate) fn is_shown(&self, surface: &WlSurface, output: OutputId) -> bool {
        let id = self.id_of(surface);
        let mut shown = self.scene.on(output);
        id.is_some() && shown.any(|it| Some(it.placement.window) == id)
    }

    /// The output to which a window belongs, also before it opens.
    pub(crate) fn home_of(&self, surface: &WlSurface) -> Option<OutputId> {
        self.home(&self.list[self.position(surface)?])
    }

    /// The surfaces of all windows.
    pub(crate) fn all(&self) -> impl Iterator<Item = &WlSurface> {
        self.list.iter().map(|window| window.toplevel.wl_surface())
    }

    fn home(&self, window: &Window) -> Option<OutputId> {
        let Some(id) = window.id else {
            return self.model.active_output();
        };
        if let Some((output, _)) = self.scene.find(id) {
            return Some(output);
        }
        let window = self.model.window(id)?;
        self.model.workspace(window.at)?.output
    }

    /// The surface of the window with the focus.
    pub(crate) fn focused(&self) -> Option<&WlSurface> {
        let id = self.model.focused_window()?;
        let window = self.list.iter().find(|window| window.id == Some(id))?;
        Some(window.toplevel.wl_surface())
    }

    /// Whether a fullscreen window covers an output.
    pub(crate) fn covers(&self, output: OutputId) -> bool {
        self.scene.is_covered(output)
    }

    /// Whether a viewer sees a fullscreen window that covers an output.
    pub(crate) fn covers_for(&self, viewer: Viewer, output: OutputId) -> bool {
        let area = self.model.output(output).map(|output| output.area);
        let mut shown = self.scene.on(output);
        self.covers(output)
            && !shown.any(|shown| {
                let is_all = Some(shown.placement.rect) == area;
                is_all && self.look(shown.placement.window, viewer) == Look::Missing
            })
    }

    /// Who can see a window. A dialog is as private as the window that it belongs
    /// to, unless a rule says something else about it. When a window is gone,
    /// nobody knows any more, so it is private.
    pub(crate) fn privacy(&self, id: WindowId) -> Privacy {
        let (mut hide_from, mut hide_as) = (None, None);
        let mut next = Some(id);
        while let Some(id) = next {
            let mut windows = self.list.iter();
            let window = windows.find(|window| window.id == Some(id));
            let Some((window, known)) = window.zip(self.model.window(id)) else {
                return Privacy::STRICTEST;
            };
            let live = self.live(&self.model, window, id);
            let inherited = window.inherited;
            hide_from = hide_from.or(live.hide_from);
            hide_from = hide_from.or(inherited.map(|privacy| privacy.hide_from));
            hide_as = hide_as.or(live.hide_as);
            hide_as = hide_as.or(inherited.map(|privacy| privacy.hide_as));
            next = known.parent;
        }
        Privacy {
            hide_from: hide_from.unwrap_or_default(),
            hide_as: hide_as.unwrap_or_default(),
        }
    }

    /// Lets some windows stay as private as a parent that they are about to lose.
    /// They still show the same.
    fn bequeath(
        &mut self,
        parent: WindowId,
        is_child: impl Fn(WindowId, &transom_core::Window) -> bool,
    ) {
        let privacy = self.privacy(parent);
        if privacy.hide_from == HideFrom::Nobody {
            return;
        }
        for window in &mut self.list {
            let known = window.id.and_then(|id| Some((id, self.model.window(id)?)));
            if known.is_some_and(|(id, known)| is_child(id, known)) {
                window.inherited = Some(privacy);
            }
        }
    }

    /// How a window looks, or the kept picture of one that is gone.
    pub(crate) fn look(&self, id: WindowId, viewer: Viewer) -> Look {
        if viewer == Viewer::Display {
            return Look::Open;
        }
        let ghost = self.ghosts.iter().find(|ghost| ghost.window == id);
        viewer.look(ghost.map_or_else(|| self.privacy(id), |ghost| ghost.privacy))
    }

    /// The open window that other programs know by this number.
    pub(crate) fn with_number(&self, number: u64) -> Option<WindowId> {
        let mut ids = self.list.iter().filter_map(|window| window.id);
        ids.find(|id| id.number() == number)
    }

    /// The open window that this entry in the list for other programs stands for.
    pub(crate) fn with_entry(&self, entry: &ForeignToplevelHandle) -> Option<WindowId> {
        let mut windows = self.list.iter();
        let is_it = |known: &ForeignToplevelHandle| known.matches(entry);
        windows
            .find(|window| window.entry.as_ref().is_some_and(is_it))?
            .id
    }

    /// The main surface of an open window.
    pub(crate) fn surface_of(&self, id: WindowId) -> Option<&WlSurface> {
        let mut windows = self.list.iter();
        let window = windows.find(|window| window.id == Some(id))?;
        Some(window.toplevel.wl_surface())
    }

    /// How many configurations were loaded.
    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    /// Keeps the list of windows up to date from which programs choose what to
    /// record.
    pub(crate) fn list_for_others(&mut self, list: &mut ForeignToplevelListState) {
        for window in &mut self.list {
            if window.id.is_none() {
                if let Some(entry) = window.entry.take() {
                    list.remove_toplevel(&entry);
                }
                window.is_listed = false;
            } else if !std::mem::replace(&mut window.is_listed, true) {
                with_texts(&window.toplevel, |[app_id, title, _]| match &window.entry {
                    None => window.entry = Some(list.new_toplevel::<State>(title, app_id)),
                    Some(entry) => {
                        entry.send_title(title);
                        entry.send_app_id(app_id);
                        entry.send_done();
                    }
                });
            }
        }
    }

    /// What other programs may know about the open windows.
    pub(crate) fn describe(&self) -> Vec<ipc::Window> {
        let focused = self.model.focused_window();
        let mut windows: Vec<_> = self
            .list
            .iter()
            .filter_map(|window| {
                let id = window.id?;
                let model = self.model.window(id)?;
                let area = self.scene.find(id).and_then(|(output, shown)| {
                    let inside = content(shown.placement.rect, shown.border);
                    let output = self.model.output(output)?;
                    Some(ipc::Area {
                        x: inside.left() + output.area.left(),
                        y: inside.top() + output.area.top(),
                        width: inside.width(),
                        height: inside.height(),
                    })
                });
                let (app_id, title) = with_texts(&window.toplevel, |[app_id, title, _]| {
                    (app_id.to_owned(), title.to_owned())
                });
                Some(ipc::Window {
                    id: id.number(),
                    title,
                    app_id,
                    pid: window.process,
                    workspace: model.at.number(),
                    parent: model.parent.map(WindowId::number),
                    area,
                    is_focused: focused == Some(id),
                    is_urgent: model.urgent.is_some(),
                    is_floating: model.is_floating,
                    is_maximized: model.is_maximized,
                    is_fullscreen: model.is_fullscreen,
                    is_minimized: model.is_minimized,
                    scratchpad: model.scratchpad.clone(),
                    pin: model.pin.as_ref().map(|pin| match pin {
                        Pin::Output => ipc::Pin::Output,
                        Pin::Everywhere => ipc::Pin::Everywhere,
                        Pin::Workspaces(ids) => {
                            ipc::Pin::Workspaces(ids.iter().map(|id| id.number()).collect())
                        }
                    }),
                })
            })
            .collect();
        windows.sort_unstable_by_key(|window| window.id);
        windows
    }

    /// The surfaces of all windows that belong to an output.
    pub(crate) fn surfaces(&self, output: OutputId) -> impl Iterator<Item = &WlSurface> + Clone {
        self.list
            .iter()
            .filter(move |window| self.belongs_to(window, output))
            .map(|window| window.toplevel.wl_surface())
    }

    pub(crate) fn is_window(&self, surface: &WlSurface) -> bool {
        self.position(surface).is_some()
    }

    /// The name of an open window in the model.
    pub(crate) fn id_of(&self, surface: &WlSurface) -> Option<WindowId> {
        self.list[self.position(surface)?].id
    }

    /// The open window of a client whose main surface has this number in its
    /// connection.
    pub(crate) fn window_of(&self, client: &ClientId, surface: u32) -> Option<WindowId> {
        let is_it = |window: &&Window| {
            let main = window.toplevel.wl_surface();
            main.id().protocol_id() == surface && main.client().is_some_and(|it| it.id() == *client)
        };
        self.list.iter().find(is_it)?.id
    }

    /// The output that shows a window, and where the window begins on it,
    /// without its shadow and the line around it.
    pub(crate) fn place(&self, surface: &WlSurface) -> Option<(OutputId, Point<i32, Logical>)> {
        let window = &self.list[self.position(surface)?];
        let (id, shown) = self.scene.find(window.id?)?;
        let (_, inside) = self.areas(window, shown, self.model.output(id)?);
        Some((id, inside.loc))
    }

    /// Follows a commit of the main surface of a window.
    pub(crate) fn commit(&mut self, surface: &WlSurface) {
        let Some(index) = self.position(surface) else {
            return;
        };
        let has_picture = with_renderer_surface_state(surface, |state| state.buffer().is_some());
        let has_picture = has_picture.unwrap_or(false);
        let window = &mut self.list[index];
        if window.is_leaving {
            window.is_leaving = has_picture;
            self.list[index].matching = self.matching(index);
            return;
        }
        window.is_late &= window.missing().is_some();
        self.is_stale |= window.is_led;
        match (window.id, has_picture) {
            (None, false) => self.prepare(index),
            (None, true) => self.map(index),
            (Some(id), _) => self.measure(index, id),
        }
    }

    /// Tells a window that is not open yet what it will be. This tries it out
    /// on a copy of the model, so the other windows do not notice anything
    /// before there is something to see.
    fn prepare(&mut self, index: usize) {
        let mut future = self.model.clone();
        let new = self.new_window(index);
        let Some(id) = self.open(&mut future, index, new) else {
            return;
        };
        let mut plan = Plan::default();
        if let Some(window) = future.window(id) {
            future.arrange(window.at, &mut plan);
        }
        let wish = self.wish(&future, &plan, id, &self.list[index]);
        let bare = Wish {
            size: None,
            is_free: true,
            border: self.border,
            bounds: transom_core::Size::default(),
            has_focus: false,
            is_pinned: false,
            is_stuck: false,
            is_maximized: false,
            is_fullscreen: false,
            has_tiled_edges: false,
            is_resizing: false,
            can_be_led: false,
            decorations: Mode::ServerSide,
        };
        self.list[index].fulfil(wish.unwrap_or(bare));
    }

    /// Opens a window that has its first picture.
    fn map(&mut self, index: usize) {
        let new = self.new_window(index);
        let has_focus = new.select;
        let start = self.start_of(&self.list[index]).map(|start| start.number);
        let mut model = std::mem::take(&mut self.model);
        let id = self.open(&mut model, index, new);
        self.model = model;
        self.starts.retain(|other| Some(other.number) != start);
        let Some(id) = id else {
            return;
        };
        let opening = self.rules.opening(&self.list[index].matching);
        let window = &mut self.list[index];
        window.id = Some(id);
        let is_missed = !has_focus && opening.focus.is_none() && start.is_none();
        window.opening = opening;
        self.is_stale = true;
        if is_missed {
            self.tell(Input::WindowUrgent(id));
        }
        self.measure(index, id);
        let surface = self.list[index].toplevel.wl_surface().clone();
        for child in 0..self.list.len() {
            let child = self.list[child].toplevel.clone();
            if child.parent().as_ref() == Some(&surface) {
                self.adopted(&child);
            }
        }
    }

    /// Closes a window whose client takes the picture away. The client may
    /// show it again, and it then starts anew.
    pub(crate) fn leave(&mut self, surface: &WlSurface) {
        let index = self.position(surface);
        let index = index.filter(|index| self.list[*index].id.is_some());
        if let Some(index) = index {
            self.unmap(index);
            self.list[index].is_leaving = true;
        }
    }

    fn unmap(&mut self, index: usize) {
        let window = &mut self.list[index];
        window.request = Request::default();
        window.asked = None;
        window.sent = None;
        window.resized = None;
        window.is_late = false;
        window.is_led = false;
        window.is_settled = false;
        window.created = self.now;
        if let Some(id) = window.id {
            self.bequeath(id, |_, child| child.parent == Some(id));
            self.list[index].id = None;
            self.transactions.forget(id);
            self.is_stale = true;
            self.tell(Input::WindowClosed(id));
        }
        self.list[index].inherited = None;
    }

    /// Tells the model how large a window is and which sizes it accepts.
    fn measure(&mut self, index: usize, id: WindowId) {
        let window = &self.list[index];
        let border = window.border;
        let limits = limits(&window.toplevel, border);
        let size = window.has_answered().then(|| {
            let size = geometry(window.toplevel.wl_surface()).size;
            framed(size, border)
        });
        let Some(known) = self.model.window(id) else {
            return;
        };
        let is_new_size = known.size != size && size.is_some();
        if known.limits != limits {
            self.tell(Input::WindowLimited { window: id, limits });
        }
        if let Some(size) = size.filter(|_| is_new_size) {
            self.tell(Input::WindowSized { window: id, size });
        }
    }

    fn matching(&self, index: usize) -> Matching {
        self.matching_in(&self.rules, &self.list[index])
    }

    fn matching_in(&self, rules: &Rules, window: &Window) -> Matching {
        with_texts(&window.toplevel, |[app_id, title, tag]| {
            rules.matching(&Identity {
                app_id,
                title,
                tag,
                is_x11: false,
                opened: window.created.saturating_sub(self.start),
            })
        })
    }

    /// Finds the rules for a window that says something new about itself. One
    /// that is open already follows them once, and only until the user did
    /// something with it.
    pub(crate) fn renamed(&mut self, toplevel: &ToplevelSurface) {
        self.has_news = true;
        if let Some(index) = self.position(toplevel.wl_surface()) {
            self.list[index].is_listed = false;
            self.identify(index);
        }
    }

    fn identify(&mut self, index: usize) {
        let matching = self.matching(index);
        let window = &mut self.list[index];
        let Some(id) = window.id else {
            window.matching = matching;
            if window.toplevel.is_initial_configure_sent() {
                self.prepare(index);
            }
            return;
        };
        if window.matching == matching {
            return;
        }
        let opening = self.rules.opening(&matching);
        window.matching = matching;
        self.is_stale = true;
        if window.is_settled || window.opening == opening {
            return;
        }
        window.is_settled = true;
        let earlier = std::mem::replace(&mut window.opening, opening.clone());
        let late = self.late(id, &earlier, &opening);
        for (action, origin) in late {
            self.tell(self::action(action, origin));
        }
    }

    /// What an open window has to do to follow rules that did not fit before.
    fn late(&self, id: WindowId, old: &Opening, new: &Opening) -> Vec<(Action, Origin)> {
        let window = Some(id);
        let mut actions = Vec::new();
        if let Some((workspace, rule)) = new
            .workspace
            .clone()
            .filter(|_| new.workspace != old.workspace)
        {
            let action = Action::SendToWorkspace {
                window,
                whole_group: false,
                workspace,
                follow: false,
            };
            actions.push((action, self.rule(rule)));
        }
        let mut change = |action| actions.push((action, Origin::Default));
        if let Some(floats) = new
            .is_floating
            .filter(|_| new.is_floating != old.is_floating)
        {
            change(Action::Float {
                window,
                command: FloatCommand::Set(on(floats)),
            });
        }
        let states = [
            (WindowState::Maximized, old.is_maximized, new.is_maximized),
            (
                WindowState::Fullscreen,
                old.is_fullscreen,
                new.is_fullscreen,
            ),
        ];
        for (state, old, new) in states {
            if let Some(is_on) = new.filter(|_| new != old) {
                change(Action::SetState {
                    window,
                    state,
                    switch: on(is_on),
                });
            }
        }
        if (new.position, new.width, new.height) != (old.position, old.width, old.height) {
            if let Some((x, y)) = new.position {
                let command = FloatCommand::Place(spot(x, y, new));
                change(Action::Float { window, command });
            }
            sizes(id, new).into_iter().for_each(&mut change);
        }
        if new.pin.is_some() && new.pin != old.pin {
            change(Action::Pin {
                window,
                to: new.pin.clone(),
            });
        }
        if new.focus == Some(true) && old.focus != new.focus {
            change(Action::FocusWindow(WindowRef::Id(id)));
        }
        actions
    }

    fn rule(&self, index: usize) -> Origin {
        Origin::Rule(Definition {
            index: u32::try_from(index).unwrap_or(u32::MAX),
            generation: self.generation,
        })
    }

    /// Whether the user went on typing into another program after dealing with
    /// that of a window, or went away from the workspace that it was started for.
    /// A dialog counts as one of the program that it is for, even if another one
    /// shows it.
    fn is_unexpected(&self, window: &Window) -> bool {
        let focused = self.focused().and_then(Resource::client);
        let parent = window.toplevel.parent();
        let parent = parent.and_then(|parent| parent.client());
        let client = parent.or_else(|| window.toplevel.wl_surface().client());
        let workspace = client.as_ref();
        let workspace = workspace.and_then(|client| attention(client).workspace());
        if workspace.is_some_and(|id| {
            !self
                .model
                .outputs()
                .any(|(_, output)| output.in_view().any(|shown| shown == id))
        }) {
            return true;
        }
        let clients = focused.zip(client);
        clients.is_some_and(|(focused, client)| attention(&focused).is_newer(attention(&client)))
    }

    /// The workspaces from the settings that are shown for the first time.
    pub(crate) fn first_uses(&mut self) -> Vec<(WorkspaceId, FirstUse)> {
        let shown = self
            .model
            .outputs()
            .flat_map(|(_, output)| output.in_view());
        let new = shown.filter_map(|id| {
            let workspace = self.model.workspace(id)?;
            let number = workspace.number;
            let used = match &workspace.name {
                Some(name) if workspace.is_scratch => {
                    let is_new = !self.used_scratch.contains(name);
                    is_new.then(|| FirstUse::Scratch(name.clone()))
                }
                _ => {
                    let is_new = workspace.fixed && !self.used.contains(&number);
                    is_new.then_some(FirstUse::Fixed(number))
                }
            };
            Some((id, used?))
        });
        let new: Vec<_> = new.collect();
        for (_, used) in &new {
            match used {
                FirstUse::Fixed(number) => self.used.insert(*number),
                FirstUse::Scratch(name) => self.used_scratch.insert(name.clone()),
            };
        }
        new
    }

    /// Everything that is known about a window before it opens.
    fn new_window(&self, index: usize) -> NewWindow {
        let window = &self.list[index];
        let opening = self.rules.opening(&window.matching);
        let parent = window.toplevel.parent();
        let parent = parent.and_then(|parent| self.list[self.position(&parent)?].id);
        let client = window.toplevel.wl_surface().client();
        let started_for = client.and_then(|client| attention(&client).workspace());
        let started_for = started_for.filter(|id| self.model.workspace(*id).is_some());
        let (workspace, origin) = match (&opening.workspace, started_for, window.request.output) {
            (Some((workspace, rule)), ..) => (workspace.clone(), self.rule(*rule)),
            (None, Some(id), _) => (WorkspaceRef::Id(id), Origin::Default),
            (None, None, Some(output)) => (WorkspaceRef::On(OutputRef::Id(output)), Origin::Client),
            (None, None, None) => (WorkspaceRef::Current, Origin::Default),
        };
        let app = with_texts(&window.toplevel, |[app_id, ..]| app_id.to_owned());
        NewWindow {
            workspace,
            select: opening.focus.unwrap_or(!self.is_unexpected(window)),
            origin,
            app: Some(app).filter(|app| !app.is_empty()),
            pointer: self.pointer,
            parent,
            is_modal: is_modal(&window.toplevel),
            limits: limits(&window.toplevel, self.border),
            lengths: [opening.width, opening.height],
            floating: opening.is_floating,
            spot: opening.position.map(|(x, y)| spot(x, y, &opening)),
            is_maximized: opening.is_maximized.unwrap_or(window.request.is_maximized),
            is_fullscreen: opening
                .is_fullscreen
                .unwrap_or(window.request.is_fullscreen),
            ..NewWindow::default()
        }
    }

    fn open(&self, model: &mut Model, index: usize, new: NewWindow) -> Option<WindowId> {
        let select = new.select;
        let opened = model.apply(Input::WindowOpened(new));
        let id = opened.ok()?.new_window?;
        if let Some(start) = self.start_of(&self.list[index])
            && let Err(refusal) = model.apply(start.over(Some(id), select))
        {
            debug!(%refusal, "a scratchpad did not take its window");
        }
        let opening = self.rules.opening(&self.list[index].matching);
        let is_floating = model.window(id).is_some_and(|window| window.is_floating);
        let mut actions = if is_floating {
            Vec::new()
        } else {
            sizes(id, &opening)
        };
        if opening.pin.is_some() {
            actions.push(Action::Pin {
                window: Some(id),
                to: opening.pin,
            });
        }
        for action in actions {
            if let Err(refusal) = model.apply(self::action(action, Origin::Default)) {
                debug!(%refusal, "a rule could not be followed");
            }
        }
        Some(id)
    }

    /// What a window should be told when the model is in this state. `plan`
    /// is the one of its workspace.
    fn wish(&self, model: &Model, plan: &Plan, id: WindowId, client: &Window) -> Option<Wish> {
        let window = model.window(id)?;
        let workspace = model.workspace(window.at)?;
        let output = model.output(workspace.output?)?;
        let rect = plan.placement(id)?.rect;
        let is_covering =
            plan.fullscreen == Some(id) || (window.is_maximized && rect == output.usable);
        let border = if is_covering { 0 } else { self.border };
        let is_free = window.is_floating && !is_covering;
        let is_unknown =
            window.size.is_none() && window.spot.is_none_or(|spot| spot.size.is_none());
        let has_focus = model.focused_window() == Some(id);
        let live = self.live(model, client, id);
        let drag = model.drag();
        let is_held = drag.is_some_and(|drag| drag.window == id);
        let is_resize = drag.is_some_and(|drag| drag.grips.is_some());
        Some(Wish {
            size: (!is_free || !is_unknown).then(|| content(rect, border).size()),
            is_free,
            border,
            bounds: content(output.usable, self.border).size(),
            has_focus,
            is_pinned: window.pin.is_some(),
            is_stuck: self.is_stuck(&client.toplevel.client()),
            is_maximized: window.is_maximized,
            is_fullscreen: window.is_fullscreen,
            has_tiled_edges: live
                .has_tiled_edges
                .unwrap_or(!window.is_floating || window.part.is_some()),
            is_resizing: is_held && is_resize,
            can_be_led: is_held || is_resize,
            decorations: match live.decorations {
                Some(Decorations::Client) => Mode::ClientSide,
                Some(Decorations::Server) | None => Mode::ServerSide,
            },
        })
    }

    /// What these rules say about the open windows, where that is not what the
    /// ones in use say.
    pub(crate) fn preview(&self, rules: &Rules) -> Vec<ipc::Affected> {
        let affected = self.list.iter().filter_map(|window| {
            let id = window.id?;
            let situation = situation(&self.model, id)?;
            let old = self.rules.live(&window.matching, &situation);
            let new = rules.live(&self.matching_in(rules, window), &situation);
            let settings: Vec<_> = old.differences(&new).collect();
            let text = |[app_id, title, _]: [&str; 3]| (app_id.to_owned(), title.to_owned());
            let (app_id, title) = with_texts(&window.toplevel, text);
            (!settings.is_empty()).then(|| ipc::Affected {
                id: id.number(),
                app_id,
                title,
                settings,
            })
        });
        affected.collect()
    }

    fn live(&self, model: &Model, client: &Window, id: WindowId) -> Live {
        let situation = situation(model, id);
        situation.map_or_else(Live::default, |it| self.rules.live(&client.matching, &it))
    }

    /// Lets the oldest change become visible when it is ready. The commits
    /// that waited for it have to be applied before the next picture.
    pub(crate) fn settle(&mut self, now: Duration) -> bool {
        let Some((scene, late)) = self.transactions.finish(now) else {
            return false;
        };
        for window in &mut self.list {
            window.is_late |= window.id.is_some_and(|id| late.contains(&id));
        }
        self.show(scene);
        self.has_news = true;
        true
    }

    fn show(&mut self, scene: Scene) {
        self.scene.replace(scene, self.now + PARTING);
        let shown: Vec<_> = self.scene.windows().collect();
        self.ghosts.retain(|ghost| shown.contains(&ghost.window));
    }

    /// Lets windows be seen that waited until another output let them go.
    /// Returns whether there are any.
    pub(crate) fn admit(
        &mut self,
        pictures: impl Fn(OutputId) -> Option<Pictures>,
        now: Duration,
    ) -> bool {
        self.scene.admit(pictures, now)
    }

    /// Whether [`refresh`](Self::refresh) has something to do.
    pub(crate) fn is_stale(&self) -> bool {
        self.is_stale
    }

    /// Whether everything that changed is visible.
    pub(crate) fn is_settled(&self) -> bool {
        self.transactions.is_empty() && self.scene.deadline().is_none()
    }

    /// The clients of all windows.
    pub(crate) fn clients(&self) -> Vec<Client> {
        let mut clients: Vec<Client> = Vec::new();
        for window in &self.list {
            let client = window.toplevel.wl_surface().client();
            clients.extend(client.filter(|client| !clients.contains(client)));
        }
        clients
    }

    /// Whether what a client copies may outlive it. All its windows have to
    /// agree. `keeps` counts for those that no rule says anything about.
    pub(crate) fn may_keep(&self, client: &Client, keeps: bool) -> bool {
        let is_own = |window: &&Window| {
            let owner = window.toplevel.wl_surface().client();
            owner.as_ref() == Some(client)
        };
        let may_keep = |window: &Window| {
            let live = window.id.map(|id| self.live(&self.model, window, id));
            live.and_then(|live| live.keep_clipboard).unwrap_or(keeps)
        };
        let mut own = self.list.iter().filter(is_own).peekable();
        own.peek().is_some() && own.all(may_keep)
    }

    /// Looks at a commit before it is applied. `conditions` tell when its
    /// content can be shown. Returns what else holds it back, if anything does.
    pub(crate) fn hold(
        &mut self,
        root: &WlSurface,
        surface: &WlSurface,
        conditions: &[Barrier],
    ) -> Option<Barrier> {
        if self.ghosts.iter().any(|ghost| ghost.surface == *root) {
            return self.transactions.last();
        }
        let id = self.list[self.position(root)?].id?;
        if root != surface {
            return self.transactions.answer(id, None, conditions);
        }
        let serial = with_states(surface, last_acknowledged);
        self.transactions.answer(id, serial, conditions)
    }

    /// Keeps the picture of a window that is about to go away, until the
    /// others take its place.
    pub(crate) fn keep(
        &mut self,
        renderer: &mut GlesRenderer,
        surface: &WlSurface,
        scale: impl Fn(OutputId) -> Option<f64>,
    ) {
        let window = self.position(surface).map(|index| &self.list[index]);
        let Some((id, window)) = window.and_then(|window| Some((window.id?, window))) else {
            return;
        };
        let Some((output_id, shown)) = self.scene.find(id) else {
            return;
        };
        let Some((output, scale)) = self.model.output(output_id).zip(scale(output_id)) else {
            return;
        };
        if self.ghosts.iter().all(|ghost| ghost.window != id) {
            let (space, at) = self.space(window, shown, output, scale);
            self.ghosts.push(Ghost {
                window: id,
                output: output_id,
                surface: surface.clone(),
                space,
                privacy: self.privacy(id),
                picture: render::surface(renderer, surface, at, scale, Kind::Unspecified),
            });
        }
    }

    /// Forgets the pictures of windows that are gone, because the renderer that
    /// they were made with does not exist any more.
    pub(crate) fn forget_pictures(&mut self) {
        self.ghosts
            .iter_mut()
            .for_each(|ghost| ghost.picture.clear());
    }

    /// Tells every window what changed for it since the last time. Returns
    /// whether something looks different at once.
    pub(crate) fn refresh(&mut self) -> bool {
        if !std::mem::take(&mut self.is_stale) {
            return false;
        }
        self.has_news = true;
        let mut plan = Plan::default();
        let mut is_told = vec![false; self.list.len()];
        let workspaces = self.model.workspaces();
        let hosted = workspaces.filter(|(_, workspace)| workspace.output.is_some());
        let workspaces: Vec<_> = hosted.map(|(id, _)| id).collect();
        for workspace in workspaces {
            self.model.arrange(workspace, &mut plan);
            for placement in &plan.placements {
                let is_it = |window: &Window| window.id == Some(placement.window);
                let is_here = self
                    .model
                    .window(placement.window)
                    .is_some_and(|it| it.at == workspace);
                let Some(index) = self.list.iter().position(is_it).filter(|_| is_here) else {
                    continue;
                };
                let wish = self.wish(&self.model, &plan, placement.window, &self.list[index]);
                if let Some(wish) = wish {
                    self.list[index].fulfil(wish);
                    is_told[index] = true;
                }
            }
        }
        for (window, is_told) in self.list.iter_mut().zip(is_told) {
            if !is_told && window.id.is_some() {
                window.rest();
            }
        }
        let scene = self.compose();
        let visible: BTreeSet<_> = self.scene.windows().chain(scene.windows()).collect();
        let windows = self.list.iter();
        let windows = windows.filter(|window| !window.is_late && !window.is_led);
        let missing = windows.filter_map(|window| {
            let id = window.id.filter(|id| visible.contains(id))?;
            Some((id, window.missing()?))
        });
        let scene = self.transactions.add(scene, missing, self.now);
        let is_visible = scene.is_some();
        match (scene, self.in_hand()) {
            (Some(scene), _) => self.show(scene),
            (None, Some(shown)) => self.scene.lift(&shown, reached(&self.model, &shown)),
            (None, None) => {}
        }
        let landing = self.model.landing();
        let has_moved = std::mem::replace(&mut self.landing, landing) != landing;
        is_visible || has_moved || self.model.in_hand().is_some()
    }

    /// The window that the user moves above all others.
    fn in_hand(&self) -> Option<Shown> {
        self.shown(&self.model.in_hand()?)
    }

    fn shown(&self, placement: &Placement) -> Option<Shown> {
        let mut windows = self.list.iter();
        let window = windows.find(|window| window.id == Some(placement.window))?;
        Some(Shown {
            placement: *placement,
            border: window.border,
            frame: window.frame.clone(),
            is_led: window.is_led,
            is_floating: self
                .model
                .window(placement.window)
                .is_some_and(|window| window.is_floating),
            is_above: false,
            arrival: None,
        })
    }

    /// What the outputs should show.
    fn compose(&self) -> Scene {
        let mut scene = Scene::default();
        let mut plan = Plan::default();
        for (id, output) in self.model.outputs() {
            let mut view = View {
                output: id,
                shown: Vec::new(),
                is_covered: false,
                is_dimmed: output.above().is_some(),
            };
            for workspace in output.in_view() {
                plan.clear();
                self.model.arrange(workspace, &mut plan);
                let visible = plan.placements.iter().filter(|it| it.is_visible);
                let shown = visible.filter_map(|placement| self.shown(placement));
                view.shown.extend(shown.map(|shown| Shown {
                    is_above: output.above() == Some(workspace),
                    ..shown
                }));
                view.is_covered |= plan.fullscreen.is_some();
            }
            scene.outputs.push(view);
        }
        if let Some(shown) = self.in_hand() {
            scene.lift(&shown, reached(&self.model, &shown));
        }
        scene
    }

    /// The space of a window on an output, and where its surface starts.
    fn space(
        &self,
        window: &Window,
        shown: &Shown,
        output: &transom_core::Output,
        scale: f64,
    ) -> (Space, Point<i32, Physical>) {
        let (outside, inside) = self.areas(window, shown, output);
        let picture = geometry(window.toplevel.wl_surface());
        let taken = framed(picture.size, shown.border);
        let covered = on_output(self.model.covered(&shown.placement, taken), output);
        let start = covered.loc + Point::from((shown.border, shown.border));
        let at = scene::pixel(start, scale) - scene::pixel(picture.loc, scale);
        (Space::new(outside, inside, scale, shown.is_floating), at)
    }

    /// The areas of a window on an output, with and without the line around it.
    fn areas(
        &self,
        window: &Window,
        shown: &Shown,
        output: &transom_core::Output,
    ) -> (Rectangle<i32, Logical>, Rectangle<i32, Logical>) {
        let picture = geometry(window.toplevel.wl_surface());
        let taken = framed(picture.size, shown.border);
        let given = shown.placement.rect;
        let size = match (window.is_late, window.has_acknowledged()) {
            _ if shown.is_led => given.size(),
            (false, _) => taken,
            (true, true) => transom_core::Size {
                width: taken.width.min(given.width()),
                height: taken.height.min(given.height()),
            },
            (true, false) => given.size(),
        };
        let covered = self.model.covered(&shown.placement, size);
        let inside = on_output(content(covered, shown.border), output);
        (on_output(covered, output), inside)
    }

    /// Notes what the pointer can hit on an output, in the order of
    /// [`elements`](Self::elements).
    pub(crate) fn aim(&self, id: OutputId, scale: f64, targets: &mut Targets) {
        let Some(output) = self.model.output(id) else {
            return;
        };
        let on = id;
        for shown in self.scene.on(id).rev() {
            let id = shown.placement.window;
            if let Some(ghost) = self.ghosts.iter().find(|ghost| ghost.window == id) {
                if ghost.output == on {
                    targets.add_area(None, ghost.space.outside);
                }
                continue;
            }
            let mut windows = self.list.iter();
            let Some(window) = windows.find(|window| window.id == Some(id)) else {
                continue;
            };
            let (space, at) = self.space(window, shown, output, scale);
            let is_cut = window.is_late || shown.is_led;
            let part = (is_cut || space.is_tight).then_some(space.inside);
            let owner = Owner::Window(id);
            targets.add_surface(&owner, window.toplevel.wl_surface(), at, part);
            match is_cut {
                true => targets.add_area(Some(id), space.outside),
                false => targets.add_line(id, space),
            }
        }
    }

    /// Adds everything that an output shows, from the topmost element to the
    /// lowest.
    pub(crate) fn elements<'a>(
        &'a self,
        renderer: &mut GlesRenderer,
        id: OutputId,
        scale: f64,
        (viewer, now): (Viewer, Duration),
        elements: &mut Vec<Element<'a>>,
    ) {
        let Some(output) = self.model.output(id) else {
            return;
        };
        if let Some(landing) = self.landing.filter(|landing| landing.output == id) {
            let space = |rect| on_output(rect, output);
            let rect = landing.rect;
            let inside = space(rect.shrink(LANDING_LINE));
            let space = Space::new(space(rect), inside, scale, false);
            self.landing_frame.draw(space, elements);
            elements.push(self.landing_frame.fill(space, LANDING));
        }
        let on = id;
        let mut dim = self.scene.is_dimmed(id).then(|| {
            let whole = on_output(output.area, output);
            self.dim_frame
                .fill(Space::new(whole, whole, scale, false), DIM)
        });
        for shown in self.scene.on(id).rev() {
            if !shown.is_above {
                elements.extend(dim.take());
            }
            let id = shown.placement.window;
            let look = self.look(id, viewer);
            if look == Look::Missing {
                continue;
            }
            if let Some(ghost) = self.ghosts.iter().find(|ghost| ghost.window == id) {
                if ghost.output == on && look == Look::Boxed {
                    elements.push(shown.frame.fill(ghost.space, BOX));
                    shown.frame.draw(ghost.space, elements);
                } else if ghost.output == on {
                    elements.extend(ghost.picture.iter().map(Element::from));
                    shown.frame.draw(ghost.space, elements);
                }
                continue;
            }
            let mut windows = self.list.iter();
            let Some(window) = windows.find(|window| window.id == Some(id)) else {
                continue;
            };
            let (space, at) = self.space(window, shown, output, scale);
            if look == Look::Boxed {
                elements.push(shown.frame.fill(space, BOX));
                shown.frame.draw(space, elements);
                continue;
            }
            let surface = window.toplevel.wl_surface();
            let picture = render::surface(renderer, surface, at, scale, pace::kind_at(now));
            let is_cut = window.is_late || shown.is_led;
            if is_cut || space.is_tight {
                let parts = picture.into_iter().filter_map(|surface| {
                    CropRenderElement::from_element(surface, scale, space.inside)
                });
                elements.push(shown.frame.cover(space));
                elements.extend(parts.map(Element::from));
                if shown.is_led || (is_cut && !window.has_acknowledged()) {
                    elements.push(shown.frame.fill(space, UNFOCUSED));
                }
            } else {
                elements.extend(picture.into_iter().map(Element::from));
            }
            if space.outside != space.inside {
                shown.frame.draw(space, elements);
            }
        }
        elements.extend(dim);
    }

    /// Follows a client that agrees to a configure. When it was late, its
    /// window looks different now.
    pub(crate) fn acknowledged(&mut self, surface: &WlSurface) {
        let window = self.position(surface).map(|index| &self.list[index]);
        self.is_stale |= window.is_some_and(|window| window.is_late);
    }

    /// Follows a client that asks who draws the edges of a window, and whom it
    /// wants to do that. Without `decoration`, it does not ask any more. Every
    /// question gets an answer, also when nothing changes.
    pub(crate) fn decorated(
        &mut self,
        toplevel: &ToplevelSurface,
        decoration: Option<Option<Mode>>,
    ) {
        let Some(index) = self.position(toplevel.wl_surface()) else {
            return;
        };
        let window = &mut self.list[index];
        window.decoration = decoration;
        window.is_waiting |= decoration.is_some();
        self.is_stale = true;
        if window.id.is_none() && toplevel.is_initial_configure_sent() {
            self.prepare(index);
        }
    }

    /// Follows a new parent of a window, and whether it is a modal dialog.
    pub(crate) fn adopted(&mut self, toplevel: &ToplevelSurface) {
        let Some(index) = self.position(toplevel.wl_surface()) else {
            return;
        };
        let parent = toplevel.parent();
        let parent = parent.and_then(|parent| self.list[self.position(&parent)?].id);
        if let Some(window) = self.list[index].id {
            let former = self.model.window(window).and_then(|known| known.parent);
            if let Some(former) = former.filter(|former| Some(*former) != parent) {
                self.bequeath(former, |child, _| child == window);
            }
            let input = Input::WindowOwned {
                window,
                parent,
                is_modal: is_modal(toplevel),
            };
            self.tell(input);
        }
    }

    /// Follows a client that wants its window to be maximized or fullscreen,
    /// or not any more.
    pub(crate) fn requested(
        &mut self,
        toplevel: &ToplevelSurface,
        state: WindowState,
        is_on: bool,
        output: Option<OutputId>,
    ) {
        let Some(index) = self.position(toplevel.wl_surface()) else {
            return;
        };
        let window = &mut self.list[index];
        window.is_waiting = true;
        self.is_stale = true;
        let Some(id) = window.id else {
            match state {
                WindowState::Maximized => window.request.is_maximized = is_on,
                WindowState::Fullscreen => window.request.is_fullscreen = is_on,
                WindowState::Minimized => {}
            }
            window.request.output = output.or(window.request.output);
            if window.toplevel.is_initial_configure_sent() {
                self.prepare(index);
            }
            return;
        };
        if let Some(output) = output {
            let action = Action::SendToWorkspace {
                window: Some(id),
                whole_group: false,
                workspace: WorkspaceRef::On(OutputRef::Id(output)),
                follow: false,
            };
            if self.home(&self.list[index]) != Some(output) {
                self.tell(self::action(action, Origin::Client));
            }
        }
        let action = Action::SetState {
            window: Some(id),
            state,
            switch: on(is_on),
        };
        self.tell(self::action(action, Origin::Client));
    }

    /// The programs that have to be started for scratchpads, by the names of these
    /// and with the numbers of the starts.
    pub(crate) fn take_starts(&mut self) -> Vec<(String, u64)> {
        let new = self.starts.iter_mut().filter(|start| !start.is_begun);
        new.map(|start| {
            start.is_begun = true;
            (start.scratchpad.clone(), start.number)
        })
        .collect()
    }

    /// Notes that a program ended that was started for a scratchpad. It may have
    /// handed over to one that runs already, unless it failed.
    pub(crate) fn start_ended(&mut self, number: u64, is_success: bool) {
        let mut starts = self.starts.iter_mut();
        let Some(start) = starts.find(|start| start.number == number) else {
            return;
        };
        if is_success {
            start.until = start.until.min(self.now + HANDOVER);
        } else {
            self.give_up(number);
        }
    }

    /// Ends the wait for the window of a scratchpad.
    fn give_up(&mut self, number: u64) {
        let position = self.starts.iter().position(|start| start.number == number);
        let Some(start) = position.map(|index| self.starts.remove(index)) else {
            return;
        };
        warn!(
            scratchpad = start.scratchpad,
            "no window came for a scratchpad"
        );
        self.tell(start.over(None, false));
    }

    /// The start to which a window belongs that opens now: that of its token, of
    /// its program, or of a scratchpad that takes windows like this one.
    fn start_of(&self, window: &Window) -> Option<&Awaited> {
        if window.toplevel.parent().is_some() {
            return None;
        }
        let find = |number| {
            self.starts
                .iter()
                .find(|start| Some(start.number) == number)
        };
        let client = window.toplevel.wl_surface().client();
        let program = client.and_then(|client| attention(&client).scratchpad());
        let fits = |start: &&Awaited| self.takes(start, window);
        find(window.start)
            .or_else(|| find(program))
            .or_else(|| self.starts.iter().find(fits))
    }

    fn takes(&self, start: &Awaited, window: &Window) -> bool {
        self.rules
            .fits_scratchpad(&window.matching, &start.scratchpad)
    }

    /// Lets a scratchpad have a window that is open already, because the program
    /// that was started for it asked for the focus of that. One that was there
    /// before has to fit. Returns whether it is in the scratchpad now.
    fn hand_over(&mut self, index: usize, number: u64) -> bool {
        let window = &self.list[index];
        let starts = &self.starts;
        let start = starts.iter().find(|start| start.number == number);
        let Some((start, id)) = start.zip(window.id) else {
            return false;
        };
        let is_new = !start.others.contains(&id);
        let is_free = self
            .model
            .window(id)
            .is_some_and(|known| known.scratchpad.is_none() && known.parent.is_none());
        if !is_free || !(is_new || self.takes(start, window)) {
            return false;
        }
        let input = start.over(Some(id), !self.is_unexpected(window));
        self.starts.retain(|start| start.number != number);
        self.tell(input);
        true
    }

    /// Follows a client that asks for the focus. `press` is the moment of what
    /// the user did for that, when the client could prove it. A window that does
    /// not get the focus is marked. `start` is the number of the start for a
    /// scratchpad, when the proof comes from that.
    pub(crate) fn activate(&mut self, surface: &WlSurface, press: Option<u64>, start: Option<u64>) {
        let Some(index) = self.position(surface) else {
            return;
        };
        if self.list[index].id.is_none() {
            self.list[index].start = start;
        }
        let window = &self.list[index];
        let requests = window
            .id
            .and_then(|id| self.live(&self.model, window, id).focus_requests);
        if let Some((client, press)) = surface.client().zip(press) {
            attention(&client).wanted(press);
        }
        let Some(id) = window.id else {
            if window.toplevel.is_initial_configure_sent() {
                self.prepare(index);
            }
            return;
        };
        if start.is_some_and(|start| self.hand_over(index, start)) {
            return;
        }
        let window = &self.list[index];
        let is_wanted = match requests {
            Some(FocusRequests::Ignore) => return,
            Some(FocusRequests::Allow) => true,
            Some(FocusRequests::Urgent) => false,
            None => press.is_some() && !self.is_unexpected(window),
        };
        self.tell(match is_wanted {
            true => action(Action::FocusWindow(WindowRef::Id(id)), Origin::Client),
            false => Input::WindowUrgent(id),
        });
    }

    /// Follows a program that wants the user to look at a window.
    pub(crate) fn rang(&mut self, surface: &WlSurface) {
        let window = self.position(surface).map(|index| &self.list[index]);
        let Some((window, id)) = window.and_then(|window| Some((window, window.id?))) else {
            return;
        };
        let requests = self.live(&self.model, window, id).focus_requests;
        if requests != Some(FocusRequests::Ignore) {
            self.tell(Input::WindowUrgent(id));
        }
    }

    /// Asks a window to close, and its client whether it is still there. When
    /// it did not answer the last time, the client is ended.
    fn close(&mut self, id: WindowId) {
        let Some(window) = self.list.iter().find(|window| window.id == Some(id)) else {
            return;
        };
        let client = window.toplevel.client();
        if self.is_stuck(&client) {
            info!("a client that does not answer is ended");
            self.unresponsive
                .extend(window.toplevel.wl_surface().client());
            return;
        }
        window.toplevel.send_close();
        if client.send_ping(SERIAL_COUNTER.next_serial()).is_ok() {
            self.questions.push(Question {
                client,
                until: self.now + PATIENCE,
                is_late: false,
            });
        }
    }

    /// Ends the clients that did not answer. This must not happen while a request
    /// is handled, because the request may come from one of them.
    pub(crate) fn end_unresponsive(&mut self, display: &DisplayHandle) {
        for client in self.unresponsive.drain(..) {
            let error = ProtocolError {
                code: xdg_wm_base::Error::Unresponsive.into(),
                object_id: 0,
                object_interface: String::new(),
                message: "the client did not answer".to_owned(),
            };
            client.kill(display, error);
        }
    }

    fn is_stuck(&self, client: &ShellClient) -> bool {
        let mut questions = self.questions.iter();
        questions.any(|question| question.is_late && question.client == *client)
    }

    /// Notes that a client answered or is gone.
    pub(crate) fn answered(&mut self, client: &ShellClient) {
        self.is_stale |= self.is_stuck(client);
        self.questions.retain(|question| question.client != *client);
    }

    /// The time at which [`elapse`](Self::elapse) has something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let waiting = self.questions.iter().filter(|question| !question.is_late);
        let questions = waiting.map(|question| question.until);
        let starts = self.starts.iter().map(|start| start.until);
        questions
            .chain(starts)
            .chain(self.transactions.deadline())
            .chain(self.scene.deadline())
            .min()
    }

    /// The time of the last call of [`elapse`](Self::elapse).
    pub(crate) fn now(&self) -> Duration {
        self.now
    }

    /// Notes the present time, and marks the clients that did not answer.
    pub(crate) fn elapse(&mut self, now: Duration) {
        self.now = now;
        for question in &mut self.questions {
            if !question.is_late && question.until <= now {
                question.is_late = true;
                self.is_stale = true;
                info!("a client does not answer");
            }
        }
        let late = self.starts.iter().filter(|start| start.until <= now);
        let late: Vec<_> = late.map(|start| start.number).collect();
        for number in late {
            self.give_up(number);
        }
    }
}

impl Awaited {
    /// What the model learns when the wait is over, with the window that came and
    /// whether it gets the focus.
    fn over(&self, window: Option<WindowId>, select: bool) -> Input {
        Input::ScratchpadStarted {
            name: self.scratchpad.clone(),
            number: self.number,
            window,
            select,
        }
    }
}

impl Window {
    /// Whether the last commit came after the client agreed to what it was
    /// asked for last.
    fn has_answered(&self) -> bool {
        self.asked.is_none_or(|(serial, _)| self.agreed_to(serial))
    }

    /// The configure that asked for another size, if the window does not
    /// follow it yet.
    fn missing(&self) -> Option<Serial> {
        self.resized.filter(|serial| !self.agreed_to(*serial))
    }

    /// Whether the client knows the last size that it was asked for. It may
    /// still have to draw itself, or its picture does not depend on that.
    fn has_acknowledged(&self) -> bool {
        let answer = with_states(self.toplevel.wl_surface(), last_acknowledged);
        self.resized.is_none_or(|serial| answer >= Some(serial))
    }

    fn agreed_to(&self, serial: Serial) -> bool {
        self.toplevel.with_cached_state(|state| {
            let answer = state.last_acked.as_ref();
            answer.is_some_and(|answer| answer.serial >= serial)
        })
    }

    /// Tells a window that has no place anywhere that it is not the active one.
    fn rest(&mut self) {
        self.toplevel.with_pending_state(|state| {
            state.states.unset(xdg_toplevel::State::Activated);
        });
        if std::mem::take(&mut self.is_waiting) {
            self.toplevel.send_configure();
        } else {
            self.toplevel.send_pending_configure();
        }
    }

    /// Sends a configure when something is new for the window.
    fn fulfil(&mut self, wish: Wish) {
        self.border = wish.border;
        self.frame.set_color(match wish {
            Wish { is_stuck: true, .. } => STUCK,
            Wish { border: 0, .. } => UNFOCUSED,
            Wish {
                has_focus,
                is_pinned: true,
                ..
            } => [UNFOCUSED_PIN, FOCUSED_PIN][usize::from(has_focus)],
            Wish {
                has_focus: true, ..
            } => FOCUSED,
            _ => UNFOCUSED,
        });
        let taken = geometry(self.toplevel.wl_surface()).size;
        let taken = transom_core::Size {
            width: taken.w,
            height: taken.h,
        };
        let has_picture = self.id.is_some();
        let is_asked = self.asked.is_some_and(|(_, size)| size == wish.size);
        let is_answered = has_picture && self.has_answered();
        let is_taken = is_answered && wish.size == Some(taken);
        let is_content = wish.is_free && (is_asked || is_taken);
        self.is_led = wish.can_be_led && (self.is_led || !(is_content || is_asked));
        if self.is_led && self.missing().is_some() {
            return;
        }

        self.toplevel.with_pending_state(|state| {
            let mut set = |flag, is_on| {
                if is_on {
                    state.states.set(flag);
                } else {
                    state.states.unset(flag);
                }
            };
            set(xdg_toplevel::State::Activated, wish.has_focus);
            set(xdg_toplevel::State::Maximized, wish.is_maximized);
            set(xdg_toplevel::State::Fullscreen, wish.is_fullscreen);
            set(xdg_toplevel::State::Resizing, wish.is_resizing);
            for edge in EDGES {
                set(edge, wish.has_tiled_edges);
            }
            state.decoration_mode = self.decoration.map(|_| wish.decorations);
            state.bounds = Some((wish.bounds.width, wish.bounds.height).into());
            if !is_content {
                state.size = wish.size.map(|size| (size.width, size.height).into());
            }
        });
        let is_new =
            !self.toplevel.is_initial_configure_sent() || self.toplevel.has_pending_changes();
        if !is_new && !self.is_waiting {
            return;
        }
        if is_content && is_answered {
            self.toplevel
                .with_pending_state(|state| state.size = Some((taken.width, taken.height).into()));
        }
        self.is_waiting = false;
        let size = self.toplevel.with_pending_state(|state| state.size);
        let has_it = is_answered && size == Some((taken.width, taken.height).into());
        let is_resize = size.is_some() && size != self.sent && !has_it;
        let serial = self.toplevel.send_configure();
        self.sent = size;
        if is_resize {
            self.resized = Some(serial);
        }
        self.asked = Some((serial, wish.size));
    }
}

/// The window that an action places somewhere or gives another size.
fn subject(action: &Action, focused: Option<WindowId>) -> Option<WindowId> {
    match action {
        Action::SendToWorkspace { window, .. }
        | Action::PutInScratchpad { window, .. }
        | Action::Pin { window, .. }
        | Action::TogglePin { window, .. }
        | Action::ChangeWindow { window, .. }
        | Action::Float { window, .. }
        | Action::SetState { window, .. } => window.or(focused),
        _ => None,
    }
}

fn action(action: Action, origin: Origin) -> Input {
    Input::Action {
        action,
        origin,
        permissions: Permissions::default(),
    }
}

fn on(is_on: bool) -> Switch {
    if is_on { Switch::On } else { Switch::Off }
}

/// How a window gets the size that rules give it. A place comes with its own
/// size when the rules give both lengths.
fn sizes(id: WindowId, opening: &Opening) -> Vec<Action> {
    let window = Some(id);
    if opening.position.is_some() && opening.width.is_some() && opening.height.is_some() {
        return Vec::new();
    }
    let width = opening.width.map(|it| WindowCommand::Width(Change::To(it)));
    let height = opening
        .height
        .map(|it| WindowCommand::Height(Change::To(it)));
    let commands = width.into_iter().chain(height);
    commands
        .map(|command| Action::ChangeWindow { window, command })
        .collect()
}

fn spot(x: Anchor, y: Anchor, opening: &Opening) -> Spot {
    Spot {
        x,
        y,
        size: opening.width.zip(opening.height),
    }
}

/// What rules can ask about a window that an output has.
fn situation(model: &Model, id: WindowId) -> Option<Situation<'_>> {
    let window = model.window(id)?;
    let workspace = model.workspace(window.at)?;
    let output = model.output(workspace.output?)?;
    Some(Situation {
        output: &output.identity.0,
        output_names: &output.other_names,
        workspace: workspace.number,
        workspace_name: workspace.name.as_deref(),
        is_floating: window.is_floating,
        has_focus: model.focused_window() == Some(id),
    })
}

/// Whether a window has to be dealt with before its parent.
fn is_modal(toplevel: &ToplevelSurface) -> bool {
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        let data = data.and_then(|data| data.lock().ok());
        data.is_some_and(|data| data.dialog_hint == ToplevelDialogHint::Modal)
    })
}

/// Gives the name of the application of a window, its title and its tag to
/// `action`.
fn with_texts<T>(toplevel: &ToplevelSurface, action: impl FnOnce([&str; 3]) -> T) -> T {
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        let data = data.and_then(|data| data.lock().ok());
        let app_id = data.as_ref().and_then(|data| data.app_id.as_deref());
        let title = data.as_ref().and_then(|data| data.title.as_deref());
        let tag = states.data_map.get::<XdgToplevelTagSurfaceData>();
        let tag = tag.and_then(XdgToplevelTagSurfaceData::tag);
        action([app_id, title, tag.as_deref()].map(Option::unwrap_or_default))
    })
}

/// The last configure that a client agreed to, whether or not it has drawn
/// anything since.
fn last_acknowledged(states: &SurfaceData) -> Option<Serial> {
    let data = states.data_map.get::<XdgToplevelSurfaceData>()?.lock();
    Some(data.ok()?.last_acked.as_ref()?.serial)
}

/// The part of a surface that is the window or the popup, without shadows.
pub(crate) fn geometry(surface: &WlSurface) -> Rectangle<i32, Logical> {
    let given = with_states(surface, |states| {
        let mut state = states.cached_state.get::<SurfaceCachedState>();
        state.current().geometry
    });
    let Rectangle { loc, size } = given.unwrap_or_else(|| bbox_from_surface_tree(surface, (0, 0)));
    let sane = |place: i32| place.clamp(-LARGEST, LARGEST);
    Rectangle::new((sane(loc.x), sane(loc.y)).into(), size)
}

/// The sizes that a client accepts, with the line around the window.
fn limits(toplevel: &ToplevelSurface, border: i32) -> Limits {
    let (min, max) = with_states(toplevel.wl_surface(), |states| {
        let mut state = states.cached_state.get::<SurfaceCachedState>();
        let state = state.current();
        (state.min_size, state.max_size)
    });
    let framed = |length: i32| match length {
        ..=0 => 0,
        _ => length.min(LARGEST) + 2 * border,
    };
    let framed = |size: Size<i32, Logical>| transom_core::Size {
        width: framed(size.w),
        height: framed(size.h),
    };
    Limits {
        min: framed(min),
        max: framed(max),
    }
}

/// The size of a window with the line around it.
fn framed(size: Size<i32, Logical>, border: i32) -> transom_core::Size {
    transom_core::Size {
        width: size.w.clamp(1, LARGEST) + 2 * border,
        height: size.h.clamp(1, LARGEST) + 2 * border,
    }
}

/// The space of a window without the line around it.
fn content(rect: Rect, border: i32) -> Rect {
    let length = |length: i32| (length - 2 * border).max(1);
    Rect::new(
        rect.left() + border,
        rect.top() + border,
        length(rect.width()),
        length(rect.height()),
    )
}

/// The outputs on which a part of a window would be.
fn reached(model: &Model, shown: &Shown) -> impl Fn(OutputId) -> bool {
    move |id| {
        let output = model.output(id);
        output.is_some_and(|output| output.area.overlaps(shown.placement.rect))
    }
}

/// A rectangle relative to an output.
fn on_output(rect: Rect, output: &transom_core::Output) -> Rectangle<i32, Logical> {
    let rect = rectangle(rect);
    let origin = Point::from((output.area.left(), output.area.top()));
    Rectangle::new(rect.loc - origin, rect.size)
}

fn rectangle(rect: Rect) -> Rectangle<i32, Logical> {
    Rectangle::new(
        (rect.left(), rect.top()).into(),
        (rect.width(), rect.height()).into(),
    )
}
