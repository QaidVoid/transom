//! The windows of clients: how they enter the model, and what the model tells
//! them.

use std::time::Duration;

use smithay::{
    backend::renderer::{
        element::{Id, Kind, solid::SolidColorRenderElement},
        gles::GlesRenderer,
        utils::{CommitCounter, with_renderer_surface_state},
    },
    desktop::utils::bbox_from_surface_tree,
    reexports::{
        wayland_protocols::xdg::shell::server::{xdg_toplevel, xdg_wm_base},
        wayland_server::{
            Resource, backend::protocol::ProtocolError, protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Physical, Point, Rectangle, SERIAL_COUNTER, Serial, Size},
    wayland::{
        compositor::with_states,
        shell::xdg::{ShellClient, SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData},
    },
};
use tracing::{debug, info};
use transom_config::{Identity, Live, Matching, Opening, Rules, Situation};
use transom_core::{
    Action, Anchor, Change, Changes, Definition, FloatCommand, Input, Limits, NewWindow, Origin,
    OutputId, OutputRef, Permissions, Plan, Rect, Spot, State as Model, Switch, WindowCommand,
    WindowId, WindowRef, WindowState, WorkspaceRef,
};

use crate::render::{self, Element};

/// The largest width and height that a client is believed to have.
const LARGEST: i32 = u16::MAX as i32;

/// The color of the line around the focused window.
const FOCUSED: [f32; 4] = [0.37, 0.64, 0.98, 1.0];

/// The color of the line around the other windows.
const UNFOCUSED: [f32; 4] = [0.24, 0.26, 0.30, 1.0];

/// The color of the line around the windows of a client that does not answer.
const STUCK: [f32; 4] = [0.92, 0.34, 0.30, 1.0];

/// How long a client may take to answer before it counts as stuck.
const PATIENCE: Duration = Duration::from_secs(5);

/// The edges of a window that can touch others.
const EDGES: [xdg_toplevel::State; 4] = [
    xdg_toplevel::State::TiledLeft,
    xdg_toplevel::State::TiledRight,
    xdg_toplevel::State::TiledTop,
    xdg_toplevel::State::TiledBottom,
];

/// All windows, and what the configuration says about them.
#[derive(Debug)]
pub(crate) struct Windows {
    pub(crate) model: Model,
    rules: Rules,
    /// When the session started.
    start: Duration,
    /// The time of the last call from outside.
    now: Duration,
    /// What each output shows, as of the last refresh.
    shown: Vec<(OutputId, Plan)>,
    /// Counts the configurations that were loaded.
    generation: u32,
    border: i32,
    list: Vec<Window>,
    questions: Vec<Question>,
    /// Whether the windows may have to be told something.
    is_stale: bool,
}

/// A window of a client, whether or not it can be seen already.
#[derive(Debug)]
struct Window {
    toplevel: ToplevelSurface,
    /// Its name in the model, from its first picture to its last.
    id: Option<WindowId>,
    created: Duration,
    matching: Matching,
    opening: Opening,
    /// Whether the rules for opening are over, because the user did something
    /// with the window or one of them came late already.
    is_settled: bool,
    request: Request,
    border: i32,
    /// The size that it was asked to have, and since which configure.
    asked: Option<(Serial, Option<transom_core::Size>)>,
    /// Whether the protocol wants a configure even when nothing changed.
    is_waiting: bool,
    frame: Frame,
}

/// What a client asked for before its window opened.
#[derive(Debug, Default)]
struct Request {
    is_maximized: bool,
    is_fullscreen: bool,
    output: Option<OutputId>,
}

/// The line around a window.
#[derive(Debug)]
struct Frame {
    edges: [Id; 4],
    commit: CommitCounter,
    color: [f32; 4],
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
    is_stuck: bool,
    is_maximized: bool,
    is_fullscreen: bool,
    has_tiled_edges: bool,
}

impl Windows {
    /// There are no windows yet, and the built-in configuration applies.
    pub(crate) fn new(start: Duration) -> Self {
        let config = transom_config::Config::default();
        Self {
            model: Model::new(),
            rules: config.rules,
            start,
            now: start,
            shown: Vec::new(),
            generation: 0,
            border: config.border,
            list: Vec::new(),
            questions: Vec::new(),
            is_stale: false,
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
        self.tell(Input::Configured(config.settings.clone()));
        self.is_stale = true;
    }

    /// Changes the model and does what follows from that. Something that the
    /// model refuses changes nothing.
    pub(crate) fn tell(&mut self, input: Input) -> Changes {
        let changes = match self.model.apply(input) {
            Ok(changes) => changes,
            Err(refusal) => {
                debug!(%refusal, "nothing was changed");
                return Changes::default();
            }
        };
        self.is_stale |= changes.windows || changes.focus || !changes.arrange.is_empty();
        for id in &changes.close {
            self.close(*id);
        }
        changes
    }

    /// Does what somebody asked for.
    pub(crate) fn act(&mut self, action: Action, origin: Origin) {
        if origin == Origin::User
            && let Some(id) = subject(&action, self.model.focused_window())
            && let Some(window) = self.list.iter_mut().find(|it| it.id == Some(id))
        {
            window.is_settled = true;
        }
        self.tell(self::action(action, origin));
    }

    pub(crate) fn add(&mut self, toplevel: ToplevelSurface) {
        self.list.push(Window {
            toplevel,
            id: None,
            created: self.now,
            matching: Matching::default(),
            opening: Opening::default(),
            is_settled: false,
            request: Request::default(),
            border: self.border,
            asked: None,
            is_waiting: false,
            frame: Frame {
                edges: std::array::from_fn(|_| Id::new()),
                commit: CommitCounter::default(),
                color: UNFOCUSED,
            },
        });
        self.identify(self.list.len() - 1);
    }

    pub(crate) fn remove(&mut self, toplevel: &ToplevelSurface) {
        if let Some(index) = self.position(toplevel.wl_surface()) {
            self.unmap(index);
            self.list.remove(index);
        }
    }

    fn position(&self, surface: &WlSurface) -> Option<usize> {
        let mut windows = self.list.iter();
        windows.position(|window| window.toplevel.wl_surface() == surface)
    }

    /// The output that a surface belongs to, whether or not it can be seen.
    pub(crate) fn output_of(&self, root: &WlSurface) -> Option<OutputId> {
        self.home(&self.list[self.position(root)?])
    }

    fn home(&self, window: &Window) -> Option<OutputId> {
        let Some(id) = window.id else {
            return self.model.active_output();
        };
        let window = self.model.window(id)?;
        self.model.workspace(window.at)?.output
    }

    /// The surfaces of all windows that belong to an output.
    pub(crate) fn surfaces(&self, output: OutputId) -> impl Iterator<Item = &WlSurface> + Clone {
        self.list
            .iter()
            .filter(move |window| self.home(window) == Some(output))
            .map(|window| window.toplevel.wl_surface())
    }

    /// Follows a commit of the main surface of a window.
    pub(crate) fn commit(&mut self, surface: &WlSurface) {
        let Some(index) = self.position(surface) else {
            return;
        };
        let has_picture = with_renderer_surface_state(surface, |state| state.buffer().is_some());
        match (self.list[index].id, has_picture.unwrap_or(false)) {
            (None, false) => self.prepare(index),
            (None, true) => self.map(index),
            (Some(id), true) => self.measure(index, id),
            (Some(_), false) => self.unmap(index),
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
            is_stuck: false,
            is_maximized: false,
            is_fullscreen: false,
            has_tiled_edges: false,
        };
        self.list[index].fulfil(wish.unwrap_or(bare));
    }

    /// Opens a window that has its first picture.
    fn map(&mut self, index: usize) {
        let new = self.new_window(index);
        let mut model = std::mem::take(&mut self.model);
        let id = self.open(&mut model, index, new);
        self.model = model;
        let Some(id) = id else {
            return;
        };
        let opening = self.rules.opening(&self.list[index].matching);
        let window = &mut self.list[index];
        window.id = Some(id);
        window.opening = opening;
        self.is_stale = true;
        self.measure(index, id);
        let surface = self.list[index].toplevel.wl_surface().clone();
        for child in 0..self.list.len() {
            let child = self.list[child].toplevel.clone();
            if child.parent().as_ref() == Some(&surface) {
                self.adopted(&child);
            }
        }
    }

    /// Closes a window that has no picture any more. The client may show it
    /// again, and it then starts anew.
    fn unmap(&mut self, index: usize) {
        let window = &mut self.list[index];
        window.request = Request::default();
        window.asked = None;
        window.is_settled = false;
        window.created = self.now;
        if let Some(id) = window.id.take() {
            self.tell(Input::WindowClosed(id));
        }
        self.list[index].matching = self.matching(index);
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
        let window = &self.list[index];
        with_texts(&window.toplevel, |app_id, title| {
            self.rules.matching(&Identity {
                app_id,
                title,
                tag: "",
                is_x11: false,
                opened: window.created.saturating_sub(self.start),
            })
        })
    }

    /// Finds the rules for a window that says something new about itself. One
    /// that is open already follows them once, and only until the user did
    /// something with it.
    pub(crate) fn renamed(&mut self, toplevel: &ToplevelSurface) {
        if let Some(index) = self.position(toplevel.wl_surface()) {
            self.identify(index);
        }
    }

    fn identify(&mut self, index: usize) {
        let matching = self.matching(index);
        if self.list[index].matching == matching {
            return;
        }
        let opening = self.rules.opening(&matching);
        let window = &mut self.list[index];
        window.matching = matching;
        self.is_stale = true;
        let Some(id) = window.id else {
            if window.toplevel.is_initial_configure_sent() {
                self.prepare(index);
            }
            return;
        };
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

    /// Everything that is known about a window before it opens.
    fn new_window(&self, index: usize) -> NewWindow {
        let window = &self.list[index];
        let opening = self.rules.opening(&window.matching);
        let parent = window.toplevel.parent();
        let parent = parent.and_then(|parent| self.list[self.position(&parent)?].id);
        let (workspace, origin) = match (&opening.workspace, window.request.output) {
            (Some((workspace, rule)), _) => (workspace.clone(), self.rule(*rule)),
            (None, Some(output)) => (WorkspaceRef::On(OutputRef::Id(output)), Origin::Client),
            (None, None) => (WorkspaceRef::Current, Origin::Default),
        };
        NewWindow {
            workspace,
            select: opening.focus.unwrap_or(true),
            origin,
            parent,
            limits: limits(&window.toplevel, self.border),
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
        let opened = model.apply(Input::WindowOpened(new));
        let id = opened.ok()?.new_window?;
        let opening = self.rules.opening(&self.list[index].matching);
        let mut actions = sizes(id, &opening);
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
        Some(Wish {
            size: (!is_free || !is_unknown).then(|| content(rect, border).size()),
            is_free,
            border,
            bounds: content(output.usable, self.border).size(),
            has_focus,
            is_stuck: self.is_stuck(&client.toplevel.client()),
            is_maximized: window.is_maximized,
            is_fullscreen: window.is_fullscreen,
            has_tiled_edges: live.has_tiled_edges.unwrap_or(!window.is_floating),
        })
    }

    fn live(&self, model: &Model, client: &Window, id: WindowId) -> Live {
        let situation = || {
            let window = model.window(id)?;
            let workspace = model.workspace(window.at)?;
            let output = model.output(workspace.output?)?;
            Some(Situation {
                output: &output.identity.0,
                workspace: workspace.number,
                workspace_name: workspace.name.as_deref(),
                is_floating: window.is_floating,
                has_focus: model.focused_window() == Some(id),
            })
        };
        let situation = situation();
        situation.map_or_else(Live::default, |it| self.rules.live(&client.matching, &it))
    }

    /// Tells every window what changed for it since the last time. Returns
    /// whether something may look different.
    pub(crate) fn refresh(&mut self) -> bool {
        if !std::mem::take(&mut self.is_stale) {
            return false;
        }
        let mut plan = Plan::default();
        let mut is_told = vec![false; self.list.len()];
        let outputs = self.model.outputs().map(|(_, output)| output);
        let workspaces: Vec<_> = outputs
            .flat_map(|output| output.workspaces())
            .copied()
            .collect();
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
        self.shown.clear();
        for (id, output) in self.model.outputs() {
            let mut plan = Plan::default();
            if let Some(workspace) = output.shown() {
                self.model.arrange(workspace, &mut plan);
            }
            self.shown.push((id, plan));
        }
        true
    }

    /// Everything that an output shows, from the topmost element to the lowest.
    pub(crate) fn elements(
        &self,
        renderer: &mut GlesRenderer,
        id: OutputId,
        scale: f64,
    ) -> Vec<Element> {
        let mut elements = Vec::new();
        let shown = self.shown.iter().find(|(output, _)| *output == id);
        let (Some((_, plan)), Some(output)) = (shown, self.model.output(id)) else {
            return elements;
        };
        let origin = Point::from((output.area.left(), output.area.top()));
        let visible = plan.placements.iter().rev().filter(|it| it.is_visible);
        for placement in visible {
            let is_it = |window: &&Window| window.id == Some(placement.window);
            let Some(window) = self.list.iter().find(is_it) else {
                continue;
            };
            let outside = rectangle(self.model.covered(placement));
            let inside = rectangle(content(self.model.covered(placement), window.border));
            let surface = window.toplevel.wl_surface();
            let at = inside.loc - geometry(surface).loc - origin;
            let at = at.to_f64().to_physical(scale).to_i32_round();
            render::surface(renderer, surface, at, scale, &mut elements);
            if window.border > 0 {
                let round = |mut rect: Rectangle<i32, Logical>| {
                    rect.loc -= origin;
                    rect.to_f64().to_physical(scale).to_i32_round()
                };
                window
                    .frame
                    .draw(round(outside), round(inside), &mut elements);
            }
        }
        elements
    }

    /// Follows a new parent of a window.
    pub(crate) fn adopted(&mut self, toplevel: &ToplevelSurface) {
        let Some(index) = self.position(toplevel.wl_surface()) else {
            return;
        };
        let parent = toplevel.parent();
        let parent = parent.and_then(|parent| self.list[self.position(&parent)?].id);
        if let Some(window) = self.list[index].id {
            let input = Input::WindowOwned {
                window,
                parent,
                is_modal: false,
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

    /// Asks a window to close, and its client whether it is still there. When
    /// it did not answer the last time, the client is ended.
    fn close(&mut self, id: WindowId) {
        let Some(window) = self.list.iter().find(|window| window.id == Some(id)) else {
            return;
        };
        let client = window.toplevel.client();
        if self.is_stuck(&client) {
            info!("a client that does not answer is ended");
            let surface = window.toplevel.wl_surface();
            if let (Some(client), Some(handle)) = (surface.client(), surface.handle().upgrade()) {
                let error = ProtocolError {
                    code: xdg_wm_base::Error::Unresponsive.into(),
                    object_id: 0,
                    object_interface: String::new(),
                    message: "the client did not answer".to_owned(),
                };
                client.kill(&handle.into(), error);
            }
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
        waiting.map(|question| question.until).min()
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
    }
}

impl Window {
    /// Whether the last commit came after the client agreed to what it was
    /// asked for last.
    fn has_answered(&self) -> bool {
        let Some((serial, _)) = self.asked else {
            return true;
        };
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
        let is_taken = has_picture && self.has_answered() && wish.size == Some(taken);
        let is_content = wish.is_free && (is_asked || is_taken);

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
            for edge in EDGES {
                set(edge, wish.has_tiled_edges);
            }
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
        if is_content && has_picture && self.has_answered() {
            self.toplevel
                .with_pending_state(|state| state.size = Some((taken.width, taken.height).into()));
        }
        self.is_waiting = false;
        let serial = self.toplevel.send_configure();
        self.asked = Some((serial, wish.size));
    }
}

impl Frame {
    fn set_color(&mut self, color: [f32; 4]) {
        if self.color != color {
            self.color = color;
            self.commit.increment();
        }
    }

    fn draw(
        &self,
        outside: Rectangle<i32, Physical>,
        inside: Rectangle<i32, Physical>,
        elements: &mut Vec<Element>,
    ) {
        let (left, top) = (outside.loc.x, outside.loc.y);
        let (right, bottom) = (left + outside.size.w, top + outside.size.h);
        let (inner_right, inner_bottom) =
            (inside.loc.x + inside.size.w, inside.loc.y + inside.size.h);
        let between = |x: i32, y: i32, end_x: i32, end_y: i32| {
            Rectangle::new(
                (x, y).into(),
                Size::from(((end_x - x).max(0), (end_y - y).max(0))),
            )
        };
        let sides = [
            between(left, top, right, inside.loc.y),
            between(left, inner_bottom, right, bottom),
            between(left, inside.loc.y, inside.loc.x, inner_bottom),
            between(inner_right, inside.loc.y, right, inner_bottom),
        ];
        for (id, side) in self.edges.iter().zip(sides) {
            let edge = SolidColorRenderElement::new(
                id.clone(),
                side,
                self.commit,
                self.color,
                Kind::Unspecified,
            );
            elements.push(edge.into());
        }
    }
}

/// The window that an action places somewhere or gives another size.
fn subject(action: &Action, focused: Option<WindowId>) -> Option<WindowId> {
    match action {
        Action::SendToWorkspace { window, .. }
        | Action::PutInScratchpad { window, .. }
        | Action::Pin { window, .. }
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

/// Gives the name of the application and the title of a window to `action`.
fn with_texts<T>(toplevel: &ToplevelSurface, action: impl FnOnce(&str, &str) -> T) -> T {
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        let data = data.and_then(|data| data.lock().ok());
        let app_id = data.as_ref().and_then(|data| data.app_id.as_deref());
        let title = data.as_ref().and_then(|data| data.title.as_deref());
        action(app_id.unwrap_or_default(), title.unwrap_or_default())
    })
}

/// The part of a surface that is the window, without shadows.
fn geometry(surface: &WlSurface) -> Rectangle<i32, Logical> {
    let given = with_states(surface, |states| {
        let mut state = states.cached_state.get::<SurfaceCachedState>();
        state.current().geometry
    });
    given.unwrap_or_else(|| bbox_from_surface_tree(surface, (0, 0)))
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

fn rectangle(rect: Rect) -> Rectangle<i32, Logical> {
    Rectangle::new(
        (rect.left(), rect.top()).into(),
        (rect.width(), rect.height()).into(),
    )
}
