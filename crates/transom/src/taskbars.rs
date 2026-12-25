//! Tells other shells about windows and workspaces, and does what they ask for.
//!
//! What they learn comes from the same description of the session that programs
//! get on the socket. Each list compares it with what it was told before.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use smithay::{
    output::Output,
    reexports::{
        wayland_protocols::ext::workspace::v1::server::{
            ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1, GroupCapabilities},
            ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1, WorkspaceCapabilities},
            ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
        },
        wayland_protocols_wlr::foreign_toplevel::v1::server::{
            zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
            zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
            protocol::wl_output::WlOutput,
        },
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        foreign_toplevel_list::{ForeignToplevelListHandler, ForeignToplevelListState},
    },
};
use transom_config::Command;
use transom_core::{
    Action, Origin, OutputRef, Switch, WindowRef, WindowState, WorkspaceId, WorkspaceRef,
};
use transom_ipc as ipc;

use crate::{
    compositor::State,
    screen::Screen,
    virtual_input::{Listed, Offer},
};

/// The longest name of a workspace that is told, in bytes. A message cannot
/// have more than 4096 altogether.
const LONGEST_NAME: usize = 1024;

/// The first version of the list of windows that knows about fullscreen.
const SINCE_FULLSCREEN: u32 = 2;

/// The first version of the list of windows that knows about parents.
const SINCE_PARENT: u32 = 3;

/// Everybody who wants to know about windows and workspaces.
#[derive(Debug)]
pub(crate) struct Taskbars {
    windows: Vec<WindowList>,
    workspaces: Vec<WorkspaceList>,
    /// The windows with the names by which programs can record them.
    pub(crate) names: ForeignToplevelListState,
}

/// The windows that a client was told about.
#[derive(Debug)]
struct WindowList {
    /// Missing when the client wants no new windows any more.
    manager: Option<ZwlrForeignToplevelManagerV1>,
    told: Arc<ipc::State>,
    handles: BTreeMap<u64, Shown<ZwlrForeignToplevelHandleV1>>,
}

/// The workspaces that a client was told about.
#[derive(Debug)]
struct WorkspaceList {
    manager: ExtWorkspaceManagerV1,
    /// Missing until the client was told anything.
    told: Option<Arc<ipc::State>>,
    /// One for each output, by its connector.
    groups: BTreeMap<String, Shown<ExtWorkspaceGroupHandleV1>>,
    handles: BTreeMap<u64, ExtWorkspaceHandleV1>,
    /// What the client asked for since the last commit.
    wishes: Vec<Wish>,
}

/// An object of a client that knows its output.
#[derive(Debug)]
struct Shown<T> {
    object: T,
    output: Option<Output>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Wish {
    Show(u64),
    /// Moves a workspace to the output with this connector.
    Assign(u64, String),
}

/// The number of the window or workspace that an object is about.
#[derive(Debug)]
pub(crate) struct Numbered(u64);

/// The connector of the output that a group of workspaces is about.
#[derive(Debug)]
pub(crate) struct OnOutput(String);

impl Taskbars {
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, ZwlrForeignToplevelManagerV1, _>(3, Offer);
        display.create_global::<State, ExtWorkspaceManagerV1, _>(1, Offer);
        Self {
            windows: Vec::new(),
            workspaces: Vec::new(),
            names: ForeignToplevelListState::new::<State>(display),
        }
    }

    /// Whether anybody has to know when something changes.
    pub(crate) fn has_audience(&self) -> bool {
        !self.windows.is_empty() || !self.workspaces.is_empty()
    }

    /// Tells everybody what is different now.
    pub(crate) fn follow(
        &mut self,
        state: &Arc<ipc::State>,
        screens: &[Screen],
        display: &DisplayHandle,
    ) {
        self.windows
            .retain(|list| list.manager.is_some() || !list.handles.is_empty());
        for list in &mut self.windows {
            if !Arc::ptr_eq(&list.told, state) {
                list.follow(state, screens, display);
            }
        }
        for list in &mut self.workspaces {
            let told = list.told.as_ref();
            if !told.is_some_and(|told| Arc::ptr_eq(told, state)) {
                list.follow(state, screens, display);
            }
        }
    }

    /// Tells a client which windows and workspaces are on an output that it
    /// learned about just now.
    pub(crate) fn output_bound(&self, output: &Output, object: &WlOutput) {
        let is_on = |place: &Option<Output>| place.as_ref() == Some(output);
        for list in &self.windows {
            for shown in list.handles.values().filter(|it| is_on(&it.output)) {
                if shown.object.id().same_client_as(&object.id()) {
                    shown.object.output_enter(object);
                    shown.object.done();
                }
            }
        }
        for list in &self.workspaces {
            for shown in list.groups.values().filter(|it| is_on(&it.output)) {
                if shown.object.id().same_client_as(&object.id()) {
                    shown.object.output_enter(object);
                    list.manager.done();
                }
            }
        }
    }
}

fn find<'a>(screens: &'a [Screen], connector: Option<&str>) -> Option<&'a Output> {
    let mut outputs = screens.iter().map(|screen| &screen.output);
    outputs.find(|output| Some(output.name().as_str()) == connector)
}

/// Numbers as they are sent in an array.
fn array(numbers: impl IntoIterator<Item = u32>) -> Vec<u8> {
    let numbers = numbers.into_iter();
    numbers.flat_map(u32::to_ne_bytes).collect()
}

/// The connector of the output to which a window belongs.
fn output_of<'a>(state: &'a ipc::State, window: &ipc::Window) -> Option<&'a str> {
    let mut workspaces = state.workspaces.iter();
    let workspace = workspaces.find(|it| it.id == window.workspace)?;
    workspace.output.as_deref()
}

impl<T: Resource> Shown<T> {
    /// Tells the client about another output. `tell` gets the object of the
    /// client for an output, and whether it is the new one.
    fn move_to(&mut self, output: Option<&Output>, tell: impl Fn(&T, &WlOutput, bool)) -> bool {
        if self.output.as_ref() == output {
            return false;
        }
        let former = std::mem::replace(&mut self.output, output.cloned());
        if let Some(client) = self.object.client() {
            for (output, is_new) in [(former.as_ref(), false), (output, true)] {
                for object in output.iter().flat_map(|it| it.client_outputs(&client)) {
                    tell(&self.object, &object, is_new);
                }
            }
        }
        true
    }
}

impl WindowList {
    fn follow(&mut self, state: &Arc<ipc::State>, screens: &[Screen], display: &DisplayHandle) {
        let told = std::mem::replace(&mut self.told, state.clone());
        let mut new = BTreeSet::new();
        if let Some(manager) = &self.manager
            && let Some(client) = manager.client()
        {
            for window in &state.windows {
                if told.windows.iter().any(|it| it.id == window.id) {
                    continue;
                }
                let version = manager.version();
                let data = Numbered(window.id);
                if let Ok(object) = client.create_resource::<_, _, State>(display, version, data) {
                    manager.toplevel(&object);
                    let output = None;
                    self.handles.insert(window.id, Shown { object, output });
                    new.insert(window.id);
                }
            }
        }
        for window in &state.windows {
            let former = told.windows.iter().find(|it| it.id == window.id);
            let output = find(screens, output_of(state, window));
            self.describe(window, former, new.contains(&window.id), output);
        }
        let gone = told.windows.iter().filter(|old| {
            let mut windows = state.windows.iter();
            !windows.any(|it| it.id == old.id)
        });
        for window in gone {
            if let Some(handle) = self.handles.remove(&window.id) {
                handle.object.closed();
            }
        }
    }

    fn describe(
        &mut self,
        window: &ipc::Window,
        former: Option<&ipc::Window>,
        is_new: bool,
        output: Option<&Output>,
    ) {
        let parent = window.parent.and_then(|id| self.handles.get(&id));
        let parent = parent.map(|parent| parent.object.clone());
        let Some(shown) = self.handles.get_mut(&window.id) else {
            return;
        };
        let version = shown.object.version();
        let mut is_changed = is_new;
        if former.is_none_or(|it| it.title != window.title) {
            shown.object.title(window.title.clone());
            is_changed = true;
        }
        if former.is_none_or(|it| it.app_id != window.app_id) {
            shown.object.app_id(window.app_id.clone());
            is_changed = true;
        }
        is_changed |= shown.move_to(output, |window, output, is_new| match is_new {
            true => window.output_enter(output),
            false => window.output_leave(output),
        });
        if former.is_none_or(|it| states(it, version) != states(window, version)) {
            shown.object.state(states(window, version));
            is_changed = true;
        }
        let had = former.and_then(|it| it.parent);
        if had != window.parent && version >= SINCE_PARENT {
            shown.object.parent(parent.as_ref());
            is_changed = true;
        }
        if is_changed {
            shown.object.done();
        }
    }
}

fn states(window: &ipc::Window, version: u32) -> Vec<u8> {
    use zwlr_foreign_toplevel_handle_v1::State;
    let states = [
        (window.is_maximized, State::Maximized),
        (window.is_minimized, State::Minimized),
        (window.is_focused, State::Activated),
        (
            window.is_fullscreen && version >= SINCE_FULLSCREEN,
            State::Fullscreen,
        ),
    ];
    let set = states.into_iter().filter(|(is_set, _)| *is_set);
    array(set.map(|(_, state)| state.into()))
}

impl WorkspaceList {
    /// Tells the client about groups before what is in them, and empties a group
    /// before it goes.
    fn follow(&mut self, state: &Arc<ipc::State>, screens: &[Screen], display: &DisplayHandle) {
        let mut has_moved = false;
        for screen in screens {
            if let Some(group) = self.groups.get_mut(&screen.output.name()) {
                has_moved |= group.move_to(Some(&screen.output), tell_group);
            }
        }
        let told = self.told.replace(state.clone());
        if told.as_ref().is_some_and(|told| is_same(told, state)) {
            if has_moved {
                self.manager.done();
            }
            return;
        }
        let told = told.unwrap_or_default();
        let Some(client) = self.manager.client() else {
            return;
        };
        for screen in screens {
            let connector = screen.output.name();
            if self.groups.contains_key(&connector) || lit(&told).any(|it| it == connector) {
                continue;
            }
            let data = OnOutput(connector.clone());
            if let Ok(object) = client.create_resource::<_, _, State>(display, 1, data) {
                self.manager.workspace_group(&object);
                object.capabilities(GroupCapabilities::empty());
                let mut group = Shown {
                    object,
                    output: None,
                };
                group.move_to(Some(&screen.output), tell_group);
                self.groups.insert(connector, group);
            }
        }
        for workspace in ordinary(state) {
            let former = told.workspaces.iter().find(|it| it.id == workspace.id);
            if former.is_none() {
                let data = Numbered(workspace.id);
                if let Ok(object) = client.create_resource::<_, _, State>(display, 1, data) {
                    self.manager.workspace(&object);
                    let can = WorkspaceCapabilities::Activate | WorkspaceCapabilities::Assign;
                    object.capabilities(can);
                    self.handles.insert(workspace.id, object);
                }
            }
            self.describe(workspace, former, &told, state);
        }
        for old in ordinary(&told) {
            if !ordinary(state).any(|it| it.id == old.id)
                && let Some(handle) = self.handles.remove(&old.id)
            {
                self.leave(&handle, old.output.as_deref());
                handle.removed();
            }
        }
        let is_gone = |connector: &str| find(screens, Some(connector)).is_none();
        let gone = self
            .groups
            .extract_if(.., |connector, _| is_gone(connector));
        for (_, mut group) in gone {
            group.move_to(None, tell_group);
            group.object.removed();
        }
        self.manager.done();
    }

    fn leave(&self, handle: &ExtWorkspaceHandleV1, connector: Option<&str>) {
        if let Some(group) = connector.and_then(|it| self.groups.get(it)) {
            group.object.workspace_leave(handle);
        }
    }

    fn describe(
        &self,
        workspace: &ipc::Workspace,
        former: Option<&ipc::Workspace>,
        told: &ipc::State,
        state: &ipc::State,
    ) {
        let Some(handle) = self.handles.get(&workspace.id) else {
            return;
        };
        if former.is_none_or(|it| (it.number, &it.name) != (workspace.number, &workspace.name)) {
            handle.name(name(workspace));
        }
        let had = former.and_then(|it| it.output.as_deref());
        let output = workspace.output.as_deref();
        if former.is_none() || had != output {
            self.leave(handle, had);
        }
        if former.is_none_or(|it| it.place != workspace.place) {
            let place = u32::try_from(workspace.place).unwrap_or(u32::MAX);
            handle.coordinates(array([place]));
        }
        if former.is_none_or(|it| look(it, told) != look(workspace, state)) {
            handle.state(look(workspace, state));
        }
        if (former.is_none() || had != output)
            && let Some(group) = output.and_then(|it| self.groups.get(it))
        {
            group.object.workspace_enter(handle);
        }
    }
}

/// The workspaces that are in lists. The scratch ones are not, because they
/// have no place among the others.
fn ordinary(state: &ipc::State) -> impl Iterator<Item = &ipc::Workspace> {
    state.workspaces.iter().filter(|it| !it.is_scratch)
}

/// Whether nothing changed that a list of workspaces contains.
fn is_same(told: &ipc::State, state: &ipc::State) -> bool {
    let looks = |state: &ipc::State| {
        let looks = ordinary(state).map(|it| look(it, state));
        looks.collect::<Vec<_>>()
    };
    ordinary(told).eq(ordinary(state)) && lit(told).eq(lit(state)) && looks(told) == looks(state)
}

/// The connectors of the outputs that show something.
fn lit(state: &ipc::State) -> impl Iterator<Item = &str> {
    let lit = state.outputs.iter().filter(|it| it.mode.is_some());
    lit.map(|it| it.connector.as_str())
}

fn tell_group(group: &ExtWorkspaceGroupHandleV1, output: &WlOutput, is_new: bool) {
    match is_new {
        true => group.output_enter(output),
        false => group.output_leave(output),
    }
}

/// The name of a workspace, or its number when it has none. Names can come from
/// other programs, so what no message can carry is left out.
fn name(workspace: &ipc::Workspace) -> String {
    let Some(name) = &workspace.name else {
        return workspace.number.to_string();
    };
    let mut name: String = name.chars().filter(|it| !it.is_control()).collect();
    name.truncate(name.floor_char_boundary(LONGEST_NAME));
    name
}

fn look(workspace: &ipc::Workspace, state: &ipc::State) -> ext_workspace_handle_v1::State {
    let mut windows = state.windows.iter();
    let is_urgent = windows.any(|it| it.is_urgent && it.workspace == workspace.id);
    let mut look = ext_workspace_handle_v1::State::empty();
    look.set(ext_workspace_handle_v1::State::Active, workspace.is_shown);
    look.set(ext_workspace_handle_v1::State::Urgent, is_urgent);
    look
}

impl State {
    /// Does what a taskbar asks for. Something that is not possible, for example
    /// because the window is gone, changes nothing.
    fn act_for_taskbar(&mut self, action: Action) {
        let now = self.windows.now();
        let _ = self.execute(&Command::Model(action), Origin::Program, now);
    }

    fn workspace_with(&self, number: u64) -> Option<WorkspaceId> {
        let model = &self.windows.model;
        let shown = model.outputs().flat_map(|(_, output)| output.workspaces());
        let mut all = shown.chain(model.waiting_workspaces());
        all.find(|id| id.number() == number).copied()
    }

    fn fulfill(&mut self, wish: Wish) {
        let (Wish::Show(number) | Wish::Assign(number, _)) = wish;
        let Some(id) = self.workspace_with(number) else {
            return;
        };
        let workspace = WorkspaceRef::Id(id);
        self.act_for_taskbar(match wish {
            Wish::Show(_) => Action::ShowWorkspace(workspace),
            Wish::Assign(_, connector) => {
                let mut screens = self.screens.iter();
                let Some(screen) = screens.find(|it| it.output.name() == connector) else {
                    return;
                };
                Action::SendWorkspaceToOutput {
                    workspace,
                    output: OutputRef::Id(screen.id),
                }
            }
        });
    }

    /// Notes a wish that comes true with the next commit.
    fn wish(&mut self, object: &ExtWorkspaceHandleV1, wish: Wish) {
        let mut lists = self.taskbars.workspaces.iter_mut();
        let list = lists.find(|list| list.handles.values().any(|it| it == object));
        if let Some(list) = list
            && !list.wishes.contains(&wish)
        {
            list.wishes.push(wish);
        }
    }
}

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.taskbars.names
    }
}

impl GlobalDispatch2<ZwlrForeignToplevelManagerV1, State> for Offer {
    fn bind(
        &self,
        state: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrForeignToplevelManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        state.taskbars.windows.push(WindowList {
            manager: Some(init.init(resource, Listed)),
            told: Arc::default(),
            handles: BTreeMap::new(),
        });
    }
}

impl Dispatch2<ZwlrForeignToplevelManagerV1, State> for Listed {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        manager: &ZwlrForeignToplevelManagerV1,
        request: zwlr_foreign_toplevel_manager_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Request::Stop = request {
            manager.finished();
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, manager: &ZwlrForeignToplevelManagerV1) {
        for list in &mut state.taskbars.windows {
            if list.manager.as_ref() == Some(manager) {
                list.manager = None;
            }
        }
    }
}

impl Dispatch2<ZwlrForeignToplevelHandleV1, State> for Numbered {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        handle: &ZwlrForeignToplevelHandleV1,
        request: zwlr_foreign_toplevel_handle_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::{Error, Request};
        let Some(id) = state.windows.with_number(self.0) else {
            return;
        };
        let window = Some(id);
        let set = |state, switch| Action::SetState {
            window,
            state,
            switch,
        };
        let action = match request {
            Request::SetMaximized => set(WindowState::Maximized, Switch::On),
            Request::UnsetMaximized => set(WindowState::Maximized, Switch::Off),
            Request::SetMinimized => set(WindowState::Minimized, Switch::On),
            Request::UnsetMinimized => set(WindowState::Minimized, Switch::Off),
            Request::Activate { .. } => Action::FocusWindow(WindowRef::Id(id)),
            Request::Close => Action::CloseWindow(window),
            Request::SetFullscreen { output } => {
                let output = output.as_ref().and_then(Output::from_resource);
                let mut screens = state.screens.iter();
                if let Some(output) = output
                    && let Some(screen) = screens.find(|screen| screen.output == output)
                {
                    let workspace = WorkspaceRef::On(OutputRef::Id(screen.id));
                    state.act_for_taskbar(Action::SendToWorkspace {
                        window,
                        whole_group: false,
                        workspace,
                        follow: true,
                    });
                }
                set(WindowState::Fullscreen, Switch::On)
            }
            Request::UnsetFullscreen => set(WindowState::Fullscreen, Switch::Off),
            Request::SetRectangle { width, height, .. } if width < 0 || height < 0 => {
                handle.post_error(Error::InvalidRectangle, "a size cannot be negative");
                return;
            }
            _ => return,
        };
        state.act_for_taskbar(action);
    }

    fn destroyed(&self, state: &mut State, _: ClientId, handle: &ZwlrForeignToplevelHandleV1) {
        for list in &mut state.taskbars.windows {
            if list
                .handles
                .get(&self.0)
                .is_some_and(|it| it.object == *handle)
            {
                list.handles.remove(&self.0);
            }
        }
    }
}

impl GlobalDispatch2<ExtWorkspaceManagerV1, State> for Offer {
    fn bind(
        &self,
        state: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtWorkspaceManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        state.taskbars.workspaces.push(WorkspaceList {
            manager: init.init(resource, Listed),
            told: None,
            groups: BTreeMap::new(),
            handles: BTreeMap::new(),
            wishes: Vec::new(),
        });
    }
}

impl Dispatch2<ExtWorkspaceManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        manager: &ExtWorkspaceManagerV1,
        request: ext_workspace_manager_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        match request {
            ext_workspace_manager_v1::Request::Commit => {
                let mut lists = state.taskbars.workspaces.iter_mut();
                let list = lists.find(|list| list.manager == *manager);
                let wishes = list.map(|list| std::mem::take(&mut list.wishes));
                for wish in wishes.into_iter().flatten() {
                    state.fulfill(wish);
                }
            }
            ext_workspace_manager_v1::Request::Stop => manager.finished(),
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, manager: &ExtWorkspaceManagerV1) {
        let lists = &mut state.taskbars.workspaces;
        lists.retain(|list| list.manager != *manager);
    }
}

impl Dispatch2<ExtWorkspaceGroupHandleV1, State> for OnOutput {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ExtWorkspaceGroupHandleV1,
        _: ext_workspace_group_handle_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _: ClientId, group: &ExtWorkspaceGroupHandleV1) {
        for list in &mut state.taskbars.workspaces {
            if list
                .groups
                .get(&self.0)
                .is_some_and(|it| it.object == *group)
            {
                list.groups.remove(&self.0);
            }
        }
    }
}

impl Dispatch2<ExtWorkspaceHandleV1, State> for Numbered {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        handle: &ExtWorkspaceHandleV1,
        request: ext_workspace_handle_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        use ext_workspace_handle_v1::Request;
        match request {
            Request::Activate => state.wish(handle, Wish::Show(self.0)),
            Request::Assign { workspace_group } => {
                if let Some(OnOutput(connector)) = workspace_group.data::<OnOutput>() {
                    state.wish(handle, Wish::Assign(self.0, connector.clone()));
                }
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, handle: &ExtWorkspaceHandleV1) {
        for list in &mut state.taskbars.workspaces {
            if list.handles.get(&self.0) == Some(handle) {
                list.handles.remove(&self.0);
            }
        }
    }
}
