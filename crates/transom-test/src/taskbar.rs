//! A client that lists the windows and workspaces of others, like a taskbar.

use std::collections::BTreeSet;

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, event_created_child, protocol::wl_output::WlOutput,
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
        ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
    },
    workspace::v1::client::{
        ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
        ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
        ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
    },
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use crate::{Client, client::State};

/// What a taskbar knows about a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedWindow {
    /// The object for requests about it.
    pub handle: ZwlrForeignToplevelHandleV1,
    /// Its title.
    pub title: String,
    /// The name of its application.
    pub app_id: String,
    /// The names of what is on: `maximized`, `minimized`, `activated` or
    /// `fullscreen`.
    pub states: Vec<&'static str>,
    /// The window that it belongs to.
    pub parent: Option<ZwlrForeignToplevelHandleV1>,
    /// The places of its outputs in the list of outputs of the client.
    pub outputs: BTreeSet<usize>,
}

/// What a taskbar knows about a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedWorkspace {
    /// The object for requests about it.
    pub handle: ExtWorkspaceHandleV1,
    /// Its name.
    pub name: String,
    /// Its place among the others of its group.
    pub place: u32,
    /// Whether its output shows it.
    pub is_active: bool,
    /// Whether a window on it asked for attention.
    pub is_urgent: bool,
    /// The group in which it is.
    pub group: Option<ExtWorkspaceGroupHandleV1>,
}

/// A group of workspaces, which is there for one or more outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceGroup {
    /// The object for requests about it.
    pub handle: ExtWorkspaceGroupHandleV1,
    /// The places of its outputs in the list of outputs of the client.
    pub outputs: BTreeSet<usize>,
}

/// A window in the list from which programs choose what to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedWindow {
    pub(crate) handle: ExtForeignToplevelHandleV1,
    /// What tells it apart for every program.
    pub identifier: String,
    /// Its title.
    pub title: String,
    /// The name of its application.
    pub app_id: String,
}

#[derive(Debug, Default)]
pub(crate) struct Taskbar {
    windows: Vec<ListedWindow>,
    names: Vec<NamedWindow>,
    groups: Vec<WorkspaceGroup>,
    workspaces: Vec<ListedWorkspace>,
    workspace_manager: Option<ExtWorkspaceManagerV1>,
    window_manager: Option<ZwlrForeignToplevelManagerV1>,
    /// The windows of which something changed since the last `done`.
    open: BTreeSet<u32>,
    are_workspaces_open: bool,
    /// How often the workspaces were described.
    workspace_updates: usize,
}

impl Client {
    /// Begins to list windows and workspaces.
    pub fn open_taskbar(&mut self) {
        let window_manager = Some(self.bind_offer(3));
        let workspace_manager = Some(self.bind_offer(1));
        let _: ExtForeignToplevelListV1 = self.bind_offer(1);
        let taskbar = &mut self.state_mut().taskbar;
        taskbar.window_manager = window_manager;
        taskbar.workspace_manager = workspace_manager;
    }

    /// The windows that the client lists, in the order in which it learned of
    /// them.
    ///
    /// # Panics
    ///
    /// Panics when the compositor did not say that a description is complete.
    pub fn listed_windows(&self) -> &[ListedWindow] {
        let taskbar = &self.state().taskbar;
        assert!(taskbar.open.is_empty(), "a window is half described");
        &taskbar.windows
    }

    /// The window with this title.
    ///
    /// # Panics
    ///
    /// Panics when the client does not list exactly one.
    pub fn listed_window(&self, title: &str) -> &ListedWindow {
        let windows = self.listed_windows().iter();
        let mut windows = windows.filter(|window| window.title == title);
        match (windows.next(), windows.next()) {
            (Some(window), None) => window,
            _ => panic!("{title:?} is not listed once"),
        }
    }

    /// The windows in the list for programs that record.
    pub fn named_windows(&self) -> &[NamedWindow] {
        &self.state().taskbar.names
    }

    /// The groups of workspaces that the client lists.
    ///
    /// # Panics
    ///
    /// Panics when the compositor did not say that the description is complete.
    pub fn workspace_groups(&self) -> &[WorkspaceGroup] {
        let taskbar = &self.state().taskbar;
        assert!(!taskbar.are_workspaces_open, "they are half described");
        &taskbar.groups
    }

    /// The workspaces that the client lists, in the order in which it learned of
    /// them.
    ///
    /// # Panics
    ///
    /// Panics when the compositor did not say that the description is complete.
    pub fn listed_workspaces(&self) -> &[ListedWorkspace] {
        let taskbar = &self.state().taskbar;
        assert!(!taskbar.are_workspaces_open, "they are half described");
        &taskbar.workspaces
    }

    /// The workspace with this name.
    ///
    /// # Panics
    ///
    /// Panics when the client does not list it.
    pub fn listed_workspace(&self, name: &str) -> &ListedWorkspace {
        let mut workspaces = self.listed_workspaces().iter();
        let workspace = workspaces.find(|workspace| workspace.name == name);
        workspace.unwrap_or_else(|| panic!("{name:?} is not listed"))
    }

    /// How often the compositor described the workspaces.
    pub fn workspace_updates(&self) -> usize {
        self.state().taskbar.workspace_updates
    }

    /// Lets the compositor do what the client asked for with workspaces.
    ///
    /// # Panics
    ///
    /// Panics without a taskbar.
    pub fn commit_workspaces(&self) {
        let manager = self.state().taskbar.workspace_manager.as_ref();
        manager.expect("there is a taskbar").commit();
    }

    /// Asks for no more windows and workspaces.
    ///
    /// # Panics
    ///
    /// Panics without a taskbar.
    pub fn stop_taskbar(&self) {
        let taskbar = &self.state().taskbar;
        let manager = taskbar.window_manager.as_ref();
        manager.expect("there is a taskbar").stop();
        let manager = taskbar.workspace_manager.as_ref();
        manager.expect("there is a taskbar").stop();
    }
}

impl Taskbar {
    fn window(&mut self, handle: &ZwlrForeignToplevelHandleV1) -> &mut ListedWindow {
        self.open.insert(handle.id().protocol_id());
        let mut windows = self.windows.iter_mut();
        let window = windows.find(|window| window.handle == *handle);
        window.expect("the window is not closed")
    }

    fn workspace(&mut self, handle: &ExtWorkspaceHandleV1) -> &mut ListedWorkspace {
        self.are_workspaces_open = true;
        let mut workspaces = self.workspaces.iter_mut();
        let workspace = workspaces.find(|workspace| workspace.handle == *handle);
        workspace.expect("the workspace is not removed")
    }

    fn group(&mut self, handle: &ExtWorkspaceGroupHandleV1) -> &mut WorkspaceGroup {
        self.are_workspaces_open = true;
        let mut groups = self.groups.iter_mut();
        let group = groups.find(|group| group.handle == *handle);
        group.expect("the group is not removed")
    }

    fn name(&mut self, handle: &ExtForeignToplevelHandleV1) -> &mut NamedWindow {
        let mut names = self.names.iter_mut();
        let window = names.find(|window| window.handle == *handle);
        window.expect("the window is not closed")
    }
}

fn enter(outputs: &mut BTreeSet<usize>, list: &[WlOutput], output: &WlOutput) {
    let index = list.iter().position(|it| it == output);
    let is_new = outputs.insert(index.expect("the client knows the output"));
    assert!(is_new, "an output is entered twice");
}

fn leave(outputs: &mut BTreeSet<usize>, list: &[WlOutput], output: &WlOutput) {
    let index = list.iter().position(|it| it == output);
    let was_there = outputs.remove(&index.expect("the client knows the output"));
    assert!(was_there, "an output is left that was not entered");
}

fn numbers(array: &[u8]) -> Vec<u32> {
    let (numbers, rest) = array.as_chunks();
    assert!(rest.is_empty(), "the array has whole numbers");
    numbers.iter().map(|it| u32::from_ne_bytes(*it)).collect()
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } => {
                state.taskbar.open.insert(toplevel.id().protocol_id());
                state.taskbar.windows.push(ListedWindow {
                    handle: toplevel,
                    title: String::new(),
                    app_id: String::new(),
                    states: Vec::new(),
                    parent: None,
                    outputs: BTreeSet::new(),
                });
            }
            _ => state.taskbar.window_manager = None,
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let window = state.taskbar.window(handle);
        let list = &state.outputs.list;
        match event {
            Event::Title { title } => window.title = title,
            Event::AppId { app_id } => window.app_id = app_id,
            Event::OutputEnter { output } => enter(&mut window.outputs, list, &output),
            Event::OutputLeave { output } => leave(&mut window.outputs, list, &output),
            Event::State { state } => {
                let names = ["maximized", "minimized", "activated", "fullscreen"];
                let states = numbers(&state).into_iter();
                window.states = states.map(|state| names[state as usize]).collect();
            }
            Event::Parent { parent } => window.parent = parent,
            Event::Done => {
                state.taskbar.open.remove(&handle.id().protocol_id());
            }
            Event::Closed => {
                state.taskbar.open.remove(&handle.id().protocol_id());
                state.taskbar.windows.retain(|it| it.handle != *handle);
                handle.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.taskbar.names.push(NamedWindow {
                handle: toplevel,
                identifier: String::new(),
                title: String::new(),
                app_id: String::new(),
            });
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;
        let window = state.taskbar.name(handle);
        match event {
            Event::Identifier { identifier } => window.identifier = identifier,
            Event::Title { title } => window.title = title,
            Event::AppId { app_id } => window.app_id = app_id,
            Event::Closed => {
                state.taskbar.names.retain(|it| it.handle != *handle);
                handle.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_workspace_manager_v1::Event;
        let taskbar = &mut state.taskbar;
        taskbar.are_workspaces_open = true;
        match event {
            Event::WorkspaceGroup { workspace_group } => taskbar.groups.push(WorkspaceGroup {
                handle: workspace_group,
                outputs: BTreeSet::new(),
            }),
            Event::Workspace { workspace } => taskbar.workspaces.push(ListedWorkspace {
                handle: workspace,
                name: String::new(),
                place: 0,
                is_active: false,
                is_urgent: false,
                group: None,
            }),
            Event::Done => {
                taskbar.are_workspaces_open = false;
                taskbar.workspace_updates += 1;
            }
            _ => {
                taskbar.are_workspaces_open = false;
                taskbar.workspace_manager = None;
            }
        }
    }

    event_created_child!(State, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        group: &ExtWorkspaceGroupHandleV1,
        event: ext_workspace_group_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_workspace_group_handle_v1::Event;
        let list = &state.outputs.list;
        let taskbar = &mut state.taskbar;
        match event {
            Event::OutputEnter { output } => {
                enter(&mut taskbar.group(group).outputs, list, &output);
            }
            Event::OutputLeave { output } => {
                leave(&mut taskbar.group(group).outputs, list, &output);
            }
            Event::WorkspaceEnter { workspace } => {
                let former = &mut taskbar.workspace(&workspace).group;
                assert_eq!(*former, None, "a workspace is in two groups");
                *former = Some(group.clone());
            }
            Event::WorkspaceLeave { workspace } => {
                let former = taskbar.workspace(&workspace).group.take();
                assert_eq!(former.as_ref(), Some(group));
            }
            Event::Removed => {
                let is_in = |it: &ListedWorkspace| it.group.as_ref() == Some(group);
                assert!(!taskbar.workspaces.iter().any(is_in), "it is not empty");
                taskbar.groups.retain(|it| it.handle != *group);
                group.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_workspace_handle_v1::Event;
        let workspace = state.taskbar.workspace(handle);
        match event {
            Event::Name { name } => workspace.name = name,
            Event::Coordinates { coordinates } => workspace.place = numbers(&coordinates)[0],
            Event::State { state } => {
                let state = state.into_result().expect("the state is known");
                workspace.is_active = state.contains(ext_workspace_handle_v1::State::Active);
                workspace.is_urgent = state.contains(ext_workspace_handle_v1::State::Urgent);
            }
            Event::Removed => {
                assert_eq!(workspace.group, None, "it is still in a group");
                state.taskbar.workspaces.retain(|it| it.handle != *handle);
                handle.destroy();
            }
            _ => {}
        }
    }
}
