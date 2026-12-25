use std::collections::BTreeSet;

use super::State;
use crate::layout::Layout;
use crate::{
    Action, ActionKind, Allowed, Change, Changes, Direction, FixedWorkspace, FloatCommand, Gaps,
    Input, LayoutKind, Length, Limits, NewOutput, NewWindow, Origin, OutputId, OutputIdentity,
    OutputRef, Permissions, Pin, Plan, Rect, Refusal, ScratchpadSettings, Settings, Size, Step,
    Switch, ViewChange, WindowCommand, WindowId, WindowRef, WindowState, WorkspaceId, WorkspaceRef,
};

/// A state that is checked after every input.
#[derive(Default)]
pub(crate) struct Desk {
    pub(crate) state: State,
}

impl Desk {
    pub(crate) fn with_fixed(numbers: &[u32]) -> Self {
        let mut desk = Self::default();
        desk.fix(numbers);
        desk
    }

    pub(crate) fn apply(&mut self, input: Input) -> Changes {
        self.try_apply(input).expect("the input is applied")
    }

    pub(crate) fn try_apply(&mut self, input: Input) -> Result<Changes, Refusal> {
        let before = self.state.clone();
        let result = self.state.apply(input);
        self.check();
        match &result {
            Ok(changes) if *changes == Changes::default() => assert_eq!(self.state, before),
            Ok(_) => {}
            Err(_) => assert_eq!(self.state, before),
        }
        result
    }

    pub(crate) fn check(&self) {
        let state = &self.state;
        for (id, workspace) in &state.workspaces {
            let mut stack = workspace.stack.clone();
            stack.retain(|window| state.windows[window].at == *id);
            stack.sort();
            let floating = state.windows().filter(|(_, window)| window.is_floating);
            let floating = floating.filter(|(_, window)| window.at == *id);
            assert!(floating.map(|(window, _)| window).eq(stack));
        }
        for (id, window) in state.windows() {
            if let Some(parent) = window.parent {
                let parent = state.window(parent).unwrap();
                assert_eq!((parent.home, parent.at), (window.home, window.at), "{id:?}");
                assert_eq!((&window.pin, &window.scratchpad), (&None, &None));
            }
        }

        let mut listed = Vec::new();
        for id in state.waiting_workspaces() {
            assert_eq!(state.workspace(*id).unwrap().output, None);
            listed.push(*id);
        }
        for (output, info) in state.outputs() {
            assert!(info.workspaces().contains(&info.shown().unwrap()));
            if state.settings.dynamic && !info.is_virtual {
                assert!(state.is_disposable(*info.workspaces().last().unwrap()));
            }
            for id in info.workspaces() {
                assert_eq!(state.workspace(*id).unwrap().output, Some(output));
                listed.push(*id);
            }
        }
        for (output, info) in state.outputs() {
            if let Some(above) = info.above() {
                assert_eq!(state.workspace(above).unwrap().output, Some(output));
            }
        }
        for (id, workspace) in &state.workspaces {
            if workspace.is_scratch {
                assert_eq!((workspace.number, workspace.fixed), (0, false));
                assert_eq!(workspace.output.is_none(), state.active_output().is_none());
                listed.push(*id);
            }
        }
        let unique: BTreeSet<_> = listed.iter().copied().collect();
        assert_eq!(unique.len(), listed.len());
        assert!(unique.iter().eq(state.workspaces.keys()));

        let workspaces = || state.workspaces.values();
        let ordinary = || workspaces().filter(|workspace| !workspace.is_scratch);
        let numbers: BTreeSet<_> = ordinary().map(|workspace| workspace.number).collect();
        assert_eq!(numbers.len(), ordinary().count());
        let names: Vec<_> = workspaces()
            .filter_map(|other| other.name.as_ref())
            .collect();
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), names.len());

        for (id, window) in state.windows() {
            let places = workspaces().filter(|workspace| workspace.windows.contains(&id));
            assert!(state.workspace(window.at).unwrap().windows.contains(&id));
            let name = &state.window(state.root(id)).unwrap().scratchpad;
            if name.is_some() && state.pin(id).is_none() {
                assert!(places.count() <= 2, "{id:?}");
            } else if state.pin(id).is_none() {
                assert_eq!((window.home, places.count()), (window.at, 1), "{id:?}");
            } else if let Some(Pin::Workspaces(listed)) = &window.pin {
                assert!(listed.contains(&window.home));
                assert!(listed.iter().all(|id| state.workspaces.contains_key(id)));
            }
        }
        for (id, workspace) in &state.workspaces {
            let mut placed: Vec<_> = self.plan(*id).placements;
            let known = workspace.layout.groups().into_iter();
            let known: Vec<_> = known.flat_map(|group| group.windows).collect();
            let mut tiled = workspace.windows.iter();
            assert!(tiled.all(|window| {
                let info = &state.windows[window];
                info.is_floating || info.at != *id || known.contains(window)
            }));
            assert!(known.iter().all(|id| workspace.windows.contains(id)));
            let has_tiles = !state.scene(*id).area.is_empty();
            let has_floating = !state.usable(*id).is_empty();

            placed.sort_by_key(|placement| placement.window);
            let mut windows = workspace.windows.clone();
            let covers_all = self.plan(*id).fullscreen;
            let last_tile = state.last_tile(*id);
            windows.retain(|window| state.windows[window].at == *id && state.is_present(*window));
            windows.retain(|id| match state.windows[id].is_floating {
                _ if covers_all == Some(*id) => true,
                true => has_floating,
                false if state.windows[id].is_maximized && Some(*id) == last_tile => has_floating,
                false => has_tiles,
            });
            windows.sort();
            let placed: Vec<_> = placed.iter().map(|placement| placement.window).collect();
            assert_eq!(
                placed,
                windows,
                "{:?} {:?}",
                state.usable(*id),
                state.windows
            );
        }
    }

    pub(crate) fn plan(&self, id: WorkspaceId) -> Plan {
        let mut plan = Plan::default();
        self.state.arrange(id, &mut plan);
        plan
    }

    /// Where a window is on the workspace that shows it.
    pub(crate) fn rect(&self, window: WindowId) -> Rect {
        let at = self.state.window(window).unwrap().at;
        self.plan(at).placement(window).unwrap().rect
    }

    pub(crate) fn is_visible(&self, window: WindowId) -> bool {
        let at = self.state.window(window).unwrap().at;
        self.plan(at).placement(window).unwrap().is_visible
    }

    pub(crate) fn change(&mut self, command: WindowCommand) -> Changes {
        self.act(Action::ChangeWindow {
            window: None,
            command,
        })
    }

    pub(crate) fn pan(&mut self, change: ViewChange) -> Changes {
        self.act(Action::MoveView {
            workspace: WorkspaceRef::Current,
            change,
        })
    }

    pub(crate) fn act(&mut self, action: Action) -> Changes {
        self.apply(by_user(action))
    }

    pub(crate) fn plug(&mut self, name: &str) -> OutputId {
        self.plug_as(name, false)
    }

    pub(crate) fn plug_as(&mut self, name: &str, is_virtual: bool) -> OutputId {
        let changes = self.apply(Input::OutputAdded(NewOutput {
            identity: OutputIdentity(name.into()),
            other_names: Vec::new(),
            area: Rect::new(0, 0, 1920, 1080),
            is_virtual,
        }));
        changes.new_output.unwrap()
    }

    pub(crate) fn open_as(&mut self, window: NewWindow) -> WindowId {
        self.apply(Input::WindowOpened(window)).new_window.unwrap()
    }

    pub(crate) fn set(&mut self, window: WindowId, state: WindowState, switch: Switch) -> Changes {
        self.act(Action::SetState {
            window: Some(window),
            state,
            switch,
        })
    }

    pub(crate) fn unplug(&mut self, output: OutputId) -> Changes {
        self.apply(Input::OutputRemoved(output))
    }

    pub(crate) fn fix(&mut self, numbers: &[u32]) -> Changes {
        self.apply(Input::Configured(settings(numbers)))
    }

    pub(crate) fn open(&mut self) -> WindowId {
        self.open_on(WorkspaceRef::Current)
    }

    pub(crate) fn open_on(&mut self, workspace: WorkspaceRef) -> WindowId {
        let changes = self.apply(Input::WindowOpened(NewWindow {
            workspace,
            ..NewWindow::default()
        }));
        changes.new_window.unwrap()
    }

    /// Opens a window that does not become the selected one.
    pub(crate) fn open_quietly(&mut self) -> WindowId {
        let changes = self.apply(Input::WindowOpened(NewWindow {
            workspace: WorkspaceRef::Current,
            select: false,
            ..NewWindow::default()
        }));
        changes.new_window.unwrap()
    }

    pub(crate) fn show(&mut self, number: u32) -> Changes {
        self.act(Action::ShowWorkspace(WorkspaceRef::Number(number)))
    }

    pub(crate) fn send(&mut self, number: u32, follow: bool) -> Changes {
        self.act(Action::SendToWorkspace {
            window: None,
            whole_group: false,
            workspace: WorkspaceRef::Number(number),
            follow,
        })
    }

    pub(crate) fn numbers(&self, output: OutputId) -> Vec<u32> {
        let order = self.state.output(output).unwrap().workspaces();
        order.iter().map(|id| self.number(*id)).collect()
    }

    pub(crate) fn number(&self, id: WorkspaceId) -> u32 {
        self.state.workspace(id).unwrap().number
    }

    pub(crate) fn current(&self) -> u32 {
        self.number(self.state.current_workspace())
    }

    pub(crate) fn home(&self, window: WindowId) -> u32 {
        self.number(self.state.window(window).unwrap().home)
    }
}

pub(crate) fn focus(step: Step) -> Action {
    Action::Focus {
        step,
        across_outputs: false,
    }
}

pub(crate) fn by_user(action: Action) -> Input {
    Input::Action {
        action,
        origin: Origin::User,
        permissions: Permissions::default(),
    }
}

pub(crate) fn settings(numbers: &[u32]) -> Settings {
    Settings {
        fixed: numbers.iter().map(|number| fixed(*number)).collect(),
        ..Settings::default()
    }
}

pub(crate) fn fixed(number: u32) -> FixedWorkspace {
    FixedWorkspace {
        number,
        name: None,
        output: None,
        layout: None,
    }
}

pub(crate) fn number(number: u32) -> WorkspaceRef {
    WorkspaceRef::Number(number)
}

#[test]
fn what_happened_without_an_output_is_there_when_the_first_one_appears() {
    let mut desk = Desk::with_fixed(&[1, 2, 3]);
    let first = desk.open();
    let second = desk.open_on(number(3));
    let closed = desk.open_on(number(2));
    desk.apply(Input::WindowClosed(closed));
    desk.show(2);
    desk.act(Action::SendToWorkspace {
        window: Some(first),
        whole_group: false,
        workspace: number(2),
        follow: false,
    });

    let output = desk.plug("A");

    assert_eq!(desk.numbers(output), [1, 2, 3, 4]);
    assert_eq!(desk.current(), 2);
    assert_eq!((desk.home(first), desk.home(second)), (2, 3));
    assert_eq!(desk.state.focused_window(), Some(first));
    assert!(desk.state.waiting_workspaces().is_empty());
}

#[test]
fn a_session_starts_on_the_first_fixed_workspace() {
    let desk = Desk::with_fixed(&[1, 2]);
    assert_eq!(desk.current(), 1);
}

#[test]
fn every_output_has_one_empty_workspace_after_all_others() {
    let mut desk = Desk::with_fixed(&[1, 3]);
    let a = desk.plug("A");
    let b = desk.plug("B");
    assert_eq!(desk.numbers(a), [1, 3, 5]);
    assert_eq!(desk.numbers(b), [4]);

    desk.act(Action::ShowWorkspace(WorkspaceRef::Id(
        desk.state.output(b).unwrap().shown().unwrap(),
    )));
    desk.open();
    assert_eq!(desk.numbers(a), [1, 3, 5]);
    assert_eq!(desk.numbers(b), [4, 6]);
}

#[test]
fn a_number_that_nobody_has_is_there_while_it_is_used() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let output = desk.plug("A");

    desk.show(9);
    assert_eq!(desk.numbers(output), [1, 2, 9]);
    desk.show(1);
    assert_eq!(desk.numbers(output), [1, 2, 3]);

    desk.show(9);
    let window = desk.open();
    desk.show(1);
    assert_eq!(desk.numbers(output), [1, 2, 9, 10]);
    desk.apply(Input::WindowClosed(window));
    assert_eq!(desk.numbers(output), [1, 2, 3]);
}

#[test]
fn a_window_can_be_sent_to_a_number_that_nobody_has() {
    let mut desk = Desk::with_fixed(&[1]);
    let output = desk.plug("A");
    let stays = desk.open();
    let goes = desk.open();

    desk.send(9, false);
    assert_eq!((desk.current(), desk.home(goes)), (1, 9));
    assert_eq!(desk.state.focused_window(), Some(stays));

    desk.send(7, true);
    assert_eq!((desk.current(), desk.home(stays)), (7, 7));
    assert_eq!(desk.numbers(output), [1, 7, 9, 10]);
}

#[test]
fn without_dynamic_workspaces_only_the_fixed_ones_can_be_reached() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    desk.apply(Input::Configured(Settings {
        dynamic: false,
        ..settings(&[1, 2])
    }));
    assert_eq!(desk.numbers(output), [1, 2]);

    let show = by_user(Action::ShowWorkspace(number(9)));
    assert_eq!(desk.try_apply(show), Err(Refusal::NoSuchWorkspace));

    let window = desk.open_on(number(9));
    assert_eq!(desk.home(window), 1);

    let second = desk.plug("B");
    assert_eq!(desk.numbers(second), [3]);
}

#[test]
fn a_fixed_workspace_takes_its_number_and_moves_no_window() {
    let mut desk = Desk::with_fixed(&[1]);
    let output = desk.plug("A");
    desk.show(3);
    let window = desk.open();
    let home = desk.state.window(window).unwrap().home;

    desk.fix(&[1, 2, 3]);

    assert_eq!(desk.state.window(window).unwrap().home, home);
    assert_eq!(desk.state.current_workspace(), home);
    assert_eq!(desk.numbers(output), [1, 2, 3, 4, 5]);
    assert_eq!(desk.home(window), 4);
}

#[test]
fn a_workspace_that_leaves_the_settings_stays_as_long_as_it_is_used() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let mut named = settings(&[1, 2]);
    named.fixed[1].name = Some("web".into());
    desk.apply(Input::Configured(named));
    let window = desk.open_on(WorkspaceRef::Name("web".into()));

    desk.fix(&[1]);
    assert_eq!(desk.home(window), 2);
    let home = desk.state.window(window).unwrap().home;
    assert_eq!(
        desk.state.workspace(home).unwrap().name.as_deref(),
        Some("web")
    );

    desk.apply(Input::WindowClosed(window));
    assert_eq!(desk.numbers(output), [1, 2]);
    let gone = by_user(Action::ShowWorkspace(WorkspaceRef::Name("web".into())));
    assert_eq!(desk.try_apply(gone), Err(Refusal::NoSuchWorkspace));
}

#[test]
fn a_fixed_workspace_goes_to_its_output_when_that_appears() {
    let mut desk = Desk::default();
    let mut settings = settings(&[1, 2, 3]);
    settings.fixed[1].output = Some(OutputIdentity("B".into()));
    desk.apply(Input::Configured(settings));
    let a = desk.plug("A");
    desk.show(2);

    let b = desk.plug("B");

    assert_eq!(desk.numbers(a), [1, 3, 4]);
    assert_eq!(desk.numbers(b), [2, 5]);
    assert_eq!(desk.state.active_output(), Some(b));
    assert_eq!(desk.current(), 2);
}

#[test]
fn a_virtual_output_gets_no_workspace_by_itself() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let window = desk.open();
    let screen = desk.plug_as("stream", true);

    assert_eq!(desk.numbers(screen), [3]);
    assert_eq!(desk.state.active_output(), None);
    assert_eq!(desk.home(window), 1);

    let monitor = desk.plug("A");
    assert_eq!(desk.numbers(monitor), [1, 2, 4]);
    assert_eq!(desk.state.active_output(), Some(monitor));
}

#[test]
fn a_workspace_that_the_user_moves_to_an_output_is_shown_there() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let a = desk.plug("A");
    let b = desk.plug("B");
    let window = desk.open();

    desk.act(Action::SendWorkspaceToOutput {
        workspace: WorkspaceRef::Current,
        output: OutputRef::Id(b),
    });

    assert_eq!(desk.numbers(a), [2, 3]);
    assert_eq!(desk.numbers(b), [1, 4]);
    assert_eq!(desk.state.active_output(), Some(b));
    assert_eq!(desk.state.focused_window(), Some(window));
}

#[test]
fn moving_a_workspace_in_the_order_keeps_its_number() {
    let mut desk = Desk::with_fixed(&[1, 2, 3]);
    let output = desk.plug("A");
    let forward = |forward| Action::ReorderWorkspace {
        workspace: WorkspaceRef::Current,
        forward,
    };

    desk.act(forward(true));
    assert_eq!(desk.numbers(output), [2, 1, 3, 4]);
    desk.act(forward(true));
    assert_eq!(desk.act(forward(true)), Changes::default());
    assert_eq!(desk.numbers(output), [2, 3, 1, 4]);

    desk.act(Action::ShowWorkspace(WorkspaceRef::Previous));
    assert_eq!(desk.current(), 3);
}

#[test]
fn going_back_returns_to_the_workspace_shown_before() {
    let mut desk = Desk::with_fixed(&[1, 2, 3]);
    desk.plug("A");
    let back = by_user(Action::ShowWorkspace(WorkspaceRef::Last));
    assert_eq!(desk.try_apply(back.clone()), Err(Refusal::NoSuchWorkspace));

    desk.show(3);
    desk.apply(back.clone());
    assert_eq!(desk.current(), 1);
    desk.apply(back);
    assert_eq!(desk.current(), 3);
}

#[test]
fn showing_the_same_workspace_again_goes_back_when_the_user_wants_that() {
    let mut desk = Desk::default();
    desk.apply(Input::Configured(Settings {
        show_again_goes_back: true,
        ..settings(&[1, 2, 3])
    }));
    desk.plug("A");
    desk.show(1);
    assert_eq!(desk.current(), 1);
    desk.show(3);
    desk.show(3);
    assert_eq!(desk.current(), 1);
    desk.show(1);
    assert_eq!(desk.current(), 3);

    let by_program = |action| Input::Action {
        action,
        origin: Origin::Program,
        permissions: Permissions::default(),
    };
    desk.apply(by_program(Action::ShowWorkspace(number(3))));
    assert_eq!(desk.current(), 3);
    desk.act(Action::ShowWorkspace(WorkspaceRef::Current));
    desk.act(Action::ShowWorkspace(WorkspaceRef::Next));
    desk.act(Action::ShowWorkspace(WorkspaceRef::Next));
    assert_ne!(desk.current(), 1);

    desk.fix(&[1, 2, 3]);
    desk.show(1);
    desk.show(1);
    assert_eq!(desk.current(), 1);
}

#[test]
fn a_kept_workspace_stays_when_it_is_empty() {
    let mut desk = Desk::with_fixed(&[1]);
    let output = desk.plug("A");
    desk.show(5);
    desk.act(Action::ToggleKeepWorkspace(WorkspaceRef::Current));
    desk.show(1);
    assert_eq!(desk.numbers(output), [1, 5, 6]);

    desk.act(Action::ToggleKeepWorkspace(number(5)));
    assert_eq!(desk.numbers(output), [1, 2]);
}

#[test]
fn a_name_belongs_to_one_workspace() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    desk.plug("A");
    let rename = |target| {
        by_user(Action::RenameWorkspace {
            workspace: number(target),
            name: Some("web".into()),
        })
    };
    desk.apply(rename(1));
    assert_eq!(
        desk.try_apply(rename(2)),
        Err(Refusal::NameTwice("web".into()))
    );

    let mut settings = settings(&[1, 2]);
    settings.fixed[1].name = Some("web".into());
    desk.apply(Input::Configured(settings));
    desk.act(Action::ShowWorkspace(WorkspaceRef::Name("web".into())));
    assert_eq!(desk.current(), 2);
}

#[test]
fn settings_that_contradict_themselves_are_refused() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let mut configure = |fixed| {
        desk.try_apply(Input::Configured(Settings {
            fixed,
            ..Settings::default()
        }))
    };
    assert_eq!(
        configure(vec![fixed(4), fixed(4)]),
        Err(Refusal::NumberTwice(4))
    );
    assert_eq!(configure(vec![fixed(0)]), Err(Refusal::InvalidNumber(0)));
    let web = |number| FixedWorkspace {
        name: Some("web".into()),
        ..fixed(number)
    };
    assert_eq!(
        configure(vec![web(1), web(2)]),
        Err(Refusal::NameTwice("web".into()))
    );
}

#[test]
fn a_window_that_opens_in_the_background_leaves_the_focus_alone() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let focused = desk.open();

    let changes = desk.apply(Input::WindowOpened(NewWindow {
        workspace: WorkspaceRef::Current,
        select: false,
        ..NewWindow::default()
    }));

    assert!(!changes.focus);
    assert!(changes.arrange.contains(&output));
    assert_eq!(desk.state.focused_window(), Some(focused));
}

#[test]
fn closing_the_focused_window_focuses_the_one_used_before() {
    let mut desk = Desk::default();
    desk.plug("A");
    let first = desk.open();
    let second = desk.open();

    let changes = desk.apply(Input::WindowClosed(second));
    assert!(changes.focus);
    assert_eq!(desk.state.focused_window(), Some(first));
    assert_eq!(
        desk.try_apply(Input::WindowClosed(second)),
        Err(Refusal::NoSuchWindow)
    );
}

#[test]
fn a_change_out_of_sight_draws_nothing() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    desk.plug("A");
    let changes = desk.apply(Input::WindowOpened(NewWindow {
        workspace: number(2),
        ..NewWindow::default()
    }));
    assert!(changes.arrange.is_empty() && !changes.focus);
    assert_eq!(desk.show(1), Changes::default());
}

#[test]
fn a_workspace_belongs_to_the_first_output_it_is_shown_on() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let screen = desk.plug_as("stream", true);
    desk.act(Action::SendWorkspaceToOutput {
        workspace: number(1),
        output: OutputRef::Id(screen),
    });

    desk.show(2);

    let workspace = desk.state.workspace(desk.state.current_workspace());
    let identity = Some(OutputIdentity("stream".into()));
    assert_eq!(workspace.unwrap().preferred, identity);
}

#[test]
fn a_workspace_belongs_to_an_output_by_any_of_its_names() {
    let monitor = |connector: &str| {
        Input::OutputAdded(NewOutput {
            identity: OutputIdentity("ABC Wide 123".into()),
            other_names: ["desk", connector]
                .map(|name| OutputIdentity(name.into()))
                .into(),
            area: Rect::new(1920, 0, 1920, 1080),
            is_virtual: false,
        })
    };
    let mut desk = Desk::default();
    let other = desk.plug("A");
    let mut settings = settings(&[1, 2]);
    settings.fixed[1].output = Some(OutputIdentity("desk".into()));
    desk.apply(Input::Configured(settings));
    let output = desk.apply(monitor("DP-1")).new_output.unwrap();
    assert!(desk.numbers(output).contains(&2));

    desk.unplug(output);
    assert!(desk.numbers(other).contains(&2));
    let output = desk.apply(monitor("DP-2")).new_output.unwrap();
    assert!(desk.numbers(output).contains(&2));

    desk.apply(Input::OutputRenamed {
        output,
        other_names: vec![OutputIdentity("wall".into())],
    });
    let find = |name: &str| WorkspaceRef::On(OutputRef::Identity(OutputIdentity(name.into())));
    let show = |name| by_user(Action::ShowWorkspace(find(name)));
    assert_eq!(desk.try_apply(show("desk")), Err(Refusal::NoSuchOutput));
    assert!(desk.try_apply(show("wall")).is_ok());
}

/// Three outputs with two fixed workspaces and one window on each.
fn three_outputs() -> (Desk, [OutputId; 3]) {
    let mut desk = Desk::default();
    let mut settings = settings(&[1, 2, 3, 4, 5, 6]);
    for (fixed, output) in settings
        .fixed
        .iter_mut()
        .zip(["A", "A", "B", "B", "C", "C"])
    {
        fixed.output = Some(OutputIdentity(output.into()));
    }
    desk.apply(Input::Configured(settings));
    let outputs = ["A", "B", "C"].map(|name| desk.plug(name));
    for number in [6, 4, 2] {
        desk.show(number);
        desk.open();
    }
    (desk, outputs)
}

fn fixed_on(desk: &Desk, output: OutputId) -> Vec<u32> {
    let numbers = desk.numbers(output).into_iter();
    numbers.filter(|number| *number <= 6).collect()
}

fn shown_on(desk: &Desk, output: OutputId) -> u32 {
    desk.number(desk.state.output(output).unwrap().shown().unwrap())
}

#[test]
fn workspaces_return_to_their_outputs_in_any_order() {
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for leaving in orders {
        for count in 1..=3 {
            for returning in orders {
                let (mut desk, mut outputs) = three_outputs();
                let focused = desk.state.focused_window();
                desk.act(Action::ReorderWorkspace {
                    workspace: number(4),
                    forward: false,
                });
                let gone = &leaving[..count];
                for place in gone {
                    desk.unplug(outputs[*place]);
                    assert_eq!(desk.state.focused_window(), focused);
                }
                for place in returning.iter().filter(|place| gone.contains(place)) {
                    outputs[*place] = desk.plug(["A", "B", "C"][*place]);
                    assert_eq!(desk.state.focused_window(), focused);
                }

                let [a, b, c] = outputs;
                assert_eq!(fixed_on(&desk, a), [1, 2], "{gone:?} {returning:?}");
                assert_eq!(fixed_on(&desk, b), [4, 3], "{gone:?} {returning:?}");
                assert_eq!(fixed_on(&desk, c), [5, 6], "{gone:?} {returning:?}");
                assert_eq!([a, b, c].map(|id| shown_on(&desk, id)), [2, 4, 6]);
                assert_eq!(desk.state.active_output(), Some(a));
            }
        }
    }
}

#[test]
fn a_workspace_that_the_user_moved_does_not_return() {
    let (mut desk, [a, b, c]) = three_outputs();
    desk.unplug(a);
    desk.unplug(b);
    desk.act(Action::SendWorkspaceToOutput {
        workspace: number(1),
        output: OutputRef::Id(c),
    });

    let b = desk.plug("B");
    let a = desk.plug("A");

    assert_eq!(fixed_on(&desk, a), [2]);
    assert_eq!(fixed_on(&desk, b), [3, 4]);
    assert_eq!(fixed_on(&desk, c), [5, 6, 1]);
}

#[test]
fn the_other_output_shows_what_it_showed_before() {
    let (mut desk, [a, b, c]) = three_outputs();
    desk.unplug(c);
    desk.unplug(a);
    assert_eq!((desk.current(), shown_on(&desk, b)), (2, 2));

    desk.plug("A");
    assert_eq!((desk.current(), shown_on(&desk, b)), (2, 4));
}

#[test]
fn an_unplugged_output_leaves_its_windows_to_people_and_not_to_a_virtual_output() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let monitor = desk.plug("A");
    let screen = desk.plug_as("stream", true);
    let window = desk.open();

    let changes = desk.unplug(monitor);

    assert_eq!(desk.state.waiting_workspaces().len(), 3);
    assert_eq!(desk.state.output(screen).unwrap().workspaces().len(), 1);
    assert_eq!(desk.state.active_output(), None);
    assert_eq!(desk.state.focused_window(), Some(window));
    assert!(changes.arrange.is_empty());

    let other = desk.plug("B");
    assert_eq!(fixed_on(&desk, other)[..2], [1, 2]);
    assert_eq!(desk.state.focused_window(), Some(window));
}

#[test]
fn a_virtual_output_that_goes_away_gives_its_windows_back() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let monitor = desk.plug("A");
    let screen = desk.plug_as("stream", true);
    let window = desk.open();
    desk.act(Action::SendWorkspaceToOutput {
        workspace: number(1),
        output: OutputRef::Id(screen),
    });

    desk.unplug(screen);
    assert_eq!(desk.state.active_output(), Some(monitor));
    assert_eq!(desk.state.focused_window(), Some(window));

    let screen = desk.plug_as("stream", true);
    assert_eq!(desk.home(window), 1);
    assert_eq!(shown_on(&desk, screen), 1);
    assert_eq!(desk.state.active_output(), Some(monitor));
}

#[test]
fn an_output_that_changes_its_size_is_arranged_again() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let mut resize = |width| {
        let area = Rect::new(0, 0, width, 1080);
        desk.apply(Input::OutputChanged {
            output,
            area,
            usable: area,
        })
    };
    assert!(resize(1280).arrange.contains(&output));
    assert_eq!(resize(1280), Changes::default());
}

#[test]
fn an_output_that_is_there_cannot_appear_again() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let again = Input::OutputAdded(NewOutput {
        identity: OutputIdentity("A".into()),
        other_names: Vec::new(),
        area: Rect::default(),
        is_virtual: false,
    });
    assert_eq!(desk.try_apply(again), Err(Refusal::OutputExists));
    desk.unplug(output);
    assert_eq!(
        desk.try_apply(Input::OutputRemoved(output)),
        Err(Refusal::NoSuchOutput)
    );
}

/// One action of every kind for the focused window and its workspace.
fn every_action(output: OutputId, window: WindowId) -> Vec<Action> {
    let workspace = WorkspaceRef::Current;
    vec![
        Action::ShowWorkspace(workspace.clone()),
        Action::SendToWorkspace {
            window: None,
            whole_group: false,
            workspace: workspace.clone(),
            follow: true,
        },
        Action::ReorderWorkspace {
            workspace: workspace.clone(),
            forward: true,
        },
        Action::SendWorkspaceToOutput {
            workspace: workspace.clone(),
            output: OutputRef::Id(output),
        },
        Action::RenameWorkspace {
            workspace: workspace.clone(),
            name: None,
        },
        Action::ToggleKeepWorkspace(workspace.clone()),
        Action::CloseWindow(None),
        focus(Step::First),
        Action::ChangeWindow {
            window: None,
            command: WindowCommand::Center,
        },
        Action::MoveView {
            workspace: workspace.clone(),
            change: ViewChange::Hold,
        },
        Action::MoveBoundary {
            workspace: workspace.clone(),
            index: 0,
            by: 1,
        },
        Action::SetLayout {
            workspace,
            layout: LayoutKind::Monocle,
        },
        Action::FocusOtherLayer,
        Action::FocusWindow(WindowRef::Id(window)),
        Action::Pin {
            window: None,
            to: None,
        },
        Action::ShowScratchpad {
            name: "notes".into(),
            switch: Switch::On,
        },
        Action::PutInScratchpad {
            window: None,
            name: None,
        },
        Action::SetState {
            window: None,
            state: WindowState::Maximized,
            switch: Switch::On,
        },
        Action::Float {
            window: None,
            command: FloatCommand::Set(Switch::Toggle),
        },
    ]
}

#[test]
fn an_action_needs_its_permission_and_that_of_the_workspace() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let notes = ScratchpadSettings {
        has_program: true,
        ..ScratchpadSettings::default()
    };
    desk.apply(Input::Configured(Settings {
        scratchpads: [("notes".into(), notes)].into(),
        ..desk.state.settings.clone()
    }));
    let output = desk.plug("A");
    let window = desk.open();
    let actions = every_action(output, window);
    let kinds: BTreeSet<_> = actions.iter().map(Action::kind).collect();
    assert_eq!(kinds.len(), ActionKind::ALL.len());

    for action in actions {
        let kind = action.kind();
        let mut other_kinds = kinds.clone();
        other_kinds.remove(&kind);
        let current = desk.state.current_workspace();
        let others = desk.state.workspaces.keys().copied();
        let others: BTreeSet<_> = others.filter(|id| *id != current).collect();
        let mut with = |actions, workspaces| {
            desk.try_apply(Input::Action {
                action: action.clone(),
                origin: Origin::Program,
                permissions: Permissions {
                    actions,
                    workspaces,
                },
            })
        };
        assert_eq!(
            with(Allowed::Only(other_kinds), Allowed::All),
            Err(Refusal::ActionNotAllowed(kind))
        );
        assert_eq!(
            with(Allowed::All, Allowed::Only(others)),
            Err(Refusal::WorkspaceNotAllowed)
        );
        let enough = Allowed::Only([current].into());
        assert!(with(Allowed::Only([kind].into()), enough).is_ok());
    }
}

#[test]
fn a_limited_program_cannot_reach_other_workspaces_by_number() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    desk.plug("A");
    desk.open();
    let own = desk.state.current_workspace();
    for (target, refusal) in [
        (2, Refusal::WorkspaceNotAllowed),
        (9, Refusal::NoSuchWorkspace),
    ] {
        let result = desk.try_apply(Input::Action {
            action: Action::SendToWorkspace {
                window: None,
                whole_group: false,
                workspace: number(target),
                follow: false,
            },
            origin: Origin::Program,
            permissions: Permissions {
                actions: Allowed::All,
                workspaces: Allowed::Only([own].into()),
            },
        });
        assert_eq!(result, Err(refusal));
    }
}

#[test]
fn closing_a_window_asks_it_and_draws_nothing() {
    let mut desk = Desk::default();
    desk.plug("A");
    let window = desk.open();
    let changes = desk.act(Action::CloseWindow(None));
    assert_eq!(
        changes,
        Changes {
            close: [window].into(),
            ..Changes::default()
        }
    );
    assert!(desk.state.window(window).is_some());
}

#[test]
fn a_window_knows_who_chose_its_workspace() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    desk.plug("A");
    let window = desk.open();
    let placed_by = |desk: &Desk| desk.state.window(window).unwrap().placed_by;
    assert_eq!(placed_by(&desk), Origin::Default);
    desk.send(2, false);
    assert_eq!(placed_by(&desk), Origin::User);
}

/// Two columns, of which the second has three windows as tabs.
fn desk_with_tabs() -> (Desk, WindowId, Vec<WindowId>) {
    let mut desk = Desk::with_fixed(&[1, 2]);
    desk.plug("A");
    let alone = desk.open();
    let tabs: Vec<_> = (0..3).map(|_| desk.open()).collect();
    for _ in 1..tabs.len() {
        desk.act(focus(Step::Toward(Direction::Left)));
    }
    for _ in 1..tabs.len() {
        desk.change(WindowCommand::Join);
    }
    desk.change(WindowCommand::ToggleTabbed);
    (desk, alone, tabs)
}

#[test]
fn a_column_of_tabs_goes_to_another_workspace_and_back_unchanged() {
    let (mut desk, alone, tabs) = desk_with_tabs();
    desk.change(WindowCommand::CycleWidth { forward: true });
    let focused = desk.state.focused_window();
    let before = desk.plan(desk.state.current_workspace()).groups;
    let mut members = before[0].windows.clone();
    members.sort();
    assert_eq!(members, tabs);

    let mut send = |target, whole_group| {
        desk.act(Action::SendToWorkspace {
            window: None,
            whole_group,
            workspace: number(target),
            follow: true,
        });
        let homes: Vec<_> = tabs.iter().map(|window| desk.home(*window)).collect();
        let groups = desk.plan(desk.state.current_workspace()).groups;
        (homes, desk.state.focused_window(), groups)
    };
    let (homes, focus, groups) = send(2, true);
    assert_eq!((homes, focus), (vec![2; 3], focused));
    assert_eq!(groups[0].windows, before[0].windows);
    let (homes, focus, groups) = send(1, true);
    assert_eq!((homes, focus, groups), (vec![1; 3], focused, before));
    let (homes, _, _) = send(2, false);
    assert_eq!(homes.iter().filter(|home| **home == 2).count(), 1);
    assert_eq!(desk.home(alone), 1);
}

#[test]
fn a_file_is_dragged_to_a_column_three_screens_away() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let target = desk.open();
    let source = (0..7).map(|_| desk.open()).last().unwrap();
    assert!(!desk.is_visible(target));

    desk.pan(ViewChange::Hold);
    let changes = desk.pan(ViewChange::By(-3 * 1920));
    assert_eq!(changes.arrange, [output].into());
    assert!(desk.is_visible(target) && !desk.is_visible(source));
    assert_eq!(desk.state.focused_window(), Some(source));

    desk.open_quietly();
    assert!(desk.is_visible(target));
    desk.pan(ViewChange::Release { cancel: false });
    assert!(desk.is_visible(target));
    desk.act(focus(Step::Toward(Direction::Left)));
    assert!(desk.is_visible(desk.state.focused_window().unwrap()));
}

#[test]
fn a_new_window_opens_beside_the_focused_one_and_is_in_view() {
    let mut desk = Desk::default();
    desk.plug("A");
    let windows: Vec<_> = (0..3).map(|_| desk.open()).collect();
    desk.act(focus(Step::First));
    assert_eq!(desk.state.focused_window(), Some(windows[0]));
    let new = desk.open();
    assert!(desk.is_visible(new));
    let left = |window| desk.rect(window).left();
    assert!(left(windows[0]) < left(new) && left(new) < left(windows[1]));
}

#[test]
fn a_column_goes_to_the_monitor_on_the_left() {
    let mut desk = Desk::default();
    let place = |desk: &mut Desk, output, x| {
        let area = Rect::new(x, 0, 1920, 1080);
        desk.apply(Input::OutputChanged {
            output,
            area,
            usable: area,
        });
    };
    let right = desk.plug("A");
    let left = desk.plug("B");
    let far = desk.plug("C");
    let nowhere = desk.plug_as("V", true);
    place(&mut desk, right, 4000);
    place(&mut desk, far, 0);
    place(&mut desk, left, 2000);
    place(&mut desk, nowhere, 1000);
    let window = desk.open();

    let toward = |direction| Action::SendToWorkspace {
        window: None,
        whole_group: true,
        workspace: WorkspaceRef::On(OutputRef::Toward(direction)),
        follow: true,
    };
    let host = |desk: &Desk| {
        let home = desk.state.window(window).unwrap().home;
        desk.state.workspace(home).unwrap().output
    };
    for expected in [left, far] {
        desk.act(toward(Direction::Left));
        assert_eq!(host(&desk), Some(expected));
        assert_eq!(desk.state.active_output(), Some(expected));
    }
    assert_eq!(desk.act(toward(Direction::Left)), Changes::default());
    assert_eq!(desk.act(toward(Direction::Up)), Changes::default());
}

#[test]
fn windows_stay_clear_of_panels_and_gaps() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let window = desk.open();
    let usable = Rect::new(0, 40, 1920, 1040);
    desk.apply(Input::OutputChanged {
        output,
        area: Rect::new(0, 0, 1920, 1080),
        usable,
    });
    desk.change(WindowCommand::ToggleFullWidth);
    assert_eq!(desk.rect(window), usable);

    let gaps = Gaps {
        inner: 6,
        outer: 10,
        none_when_alone: false,
    };
    let changes = desk.apply(Input::Configured(Settings {
        gaps,
        ..Settings::default()
    }));
    assert_eq!(changes.arrange, [output].into());
    assert!(!changes.workspaces);
    assert_eq!(desk.rect(window), usable.shrink(10));
}

#[test]
fn an_absurd_smallest_size_does_not_hide_other_windows() {
    let mut desk = Desk::default();
    desk.plug("A");
    let windows: Vec<_> = (0..3).map(|_| desk.open()).collect();
    let min = Size {
        width: i32::MAX,
        height: i32::MAX,
    };
    desk.apply(Input::WindowLimited {
        window: windows[1],
        limits: Limits {
            min,
            ..Limits::default()
        },
    });
    for (step, window) in [(Step::First, windows[0]), (Step::Last, windows[2])] {
        desk.act(focus(step));
        assert_eq!(desk.state.focused_window(), Some(window));
        assert_eq!(desk.rect(window).width(), 960);
        assert!(desk.is_visible(window));
        assert!(!desk.rect(window).overlaps(desk.rect(windows[1])));
    }
}

#[test]
fn a_view_that_was_moved_still_shows_something_on_a_smaller_output() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let window = desk.open();
    desk.change(WindowCommand::Center);
    assert_eq!(desk.rect(window).left(), 480);
    let area = Rect::new(0, 0, 400, 300);
    desk.apply(Input::OutputChanged {
        output,
        area,
        usable: area,
    });
    assert!(desk.is_visible(window));
}

fn set_layout(layout: LayoutKind) -> Action {
    Action::SetLayout {
        workspace: WorkspaceRef::Current,
        layout,
    }
}

#[test]
fn a_layout_returns_as_it_was_with_the_windows_of_today() {
    let (mut desk, alone, tabs) = desk_with_tabs();
    desk.change(WindowCommand::CycleWidth { forward: true });
    let workspace = desk.state.current_workspace();
    let before = desk.plan(workspace);

    desk.act(set_layout(LayoutKind::Monocle));
    assert_eq!(
        desk.state.workspace(workspace).unwrap().layout(),
        LayoutKind::Monocle
    );
    assert_eq!(
        desk.act(set_layout(LayoutKind::Monocle)),
        Changes::default()
    );
    desk.act(set_layout(LayoutKind::Scroller));
    assert_eq!(desk.plan(workspace), before);

    desk.act(set_layout(LayoutKind::Tile));
    desk.apply(Input::WindowClosed(tabs[0]));
    let new = desk.open();
    desk.act(set_layout(LayoutKind::Scroller));
    let plan = desk.plan(workspace);
    let mut members = plan.groups[0].windows.clone();
    members.sort();
    assert_eq!(members, tabs[1..]);
    for window in [alone, new] {
        assert!(plan.placement(window).is_some());
    }
}

#[test]
fn settings_change_the_layout_unless_somebody_chose_one() {
    let mut desk = Desk::with_fixed(&[1, 2, 3]);
    desk.plug("A");
    desk.act(set_layout(LayoutKind::Monocle));
    let own = FixedWorkspace {
        layout: Some(LayoutKind::Scroller),
        ..fixed(2)
    };
    desk.apply(Input::Configured(Settings {
        layout: LayoutKind::Tile,
        fixed: vec![fixed(1), own, fixed(3)],
        ..Settings::default()
    }));
    let layouts: Vec<_> = (1..=4)
        .map(|number| {
            let id = desk.state.numbered(number).unwrap();
            desk.state.workspace(id).unwrap().layout()
        })
        .collect();
    let (scroller, tile) = (LayoutKind::Scroller, LayoutKind::Tile);
    assert_eq!(layouts, [LayoutKind::Monocle, scroller, tile, tile]);
}

#[test]
fn panels_that_cover_everything_leave_no_place_for_windows() {
    let mut desk = Desk::default();
    let output = desk.plug("A");
    let window = desk.open();
    let workspace = desk.state.current_workspace();
    let area = Rect::new(0, 0, 1920, 1080);
    let mut cover = |usable| {
        desk.apply(Input::OutputChanged {
            output,
            area,
            usable,
        });
        desk.plan(workspace).placements.len()
    };
    assert_eq!(cover(Rect::new(0, 1080, 1920, 0)), 0);
    assert_eq!(cover(area), 1);
    assert_eq!(desk.state.focused_window(), Some(window));
}

pub(crate) fn screen() -> Rect {
    Rect::new(0, 0, 1920, 1080)
}

/// A desk with a panel at the top, and the space below it.
pub(crate) fn desk_with_panel() -> (Desk, Rect) {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let output = desk.plug("A");
    let usable = Rect::new(0, 40, 1920, 1040);
    desk.apply(Input::OutputChanged {
        output,
        area: screen(),
        usable,
    });
    (desk, usable)
}

#[test]
fn a_window_that_leaves_its_states_in_any_order_is_where_it_was() {
    use WindowState::{Fullscreen, Maximized, Minimized};
    let orders = [
        [Maximized, Fullscreen, Minimized],
        [Maximized, Minimized, Fullscreen],
        [Fullscreen, Maximized, Minimized],
        [Fullscreen, Minimized, Maximized],
        [Minimized, Maximized, Fullscreen],
        [Minimized, Fullscreen, Maximized],
    ];
    for floating in [false, true] {
        for enter in orders {
            for leave in orders {
                let (mut desk, usable) = desk_with_panel();
                desk.open();
                let window = desk.open_as(NewWindow {
                    floating: Some(floating),
                    size: Some(Size {
                        width: 300,
                        height: 200,
                    }),
                    ..NewWindow::default()
                });
                let before = desk.plan(desk.state.current_workspace());
                for state in enter {
                    desk.set(window, state, Switch::On);
                }
                for (index, state) in leave.into_iter().enumerate() {
                    let is_on = |state| leave[index..].contains(&state);
                    let plan = desk.plan(desk.state.current_workspace());
                    let expected = if is_on(Minimized) {
                        None
                    } else if is_on(Fullscreen) {
                        Some(screen())
                    } else {
                        Some(usable)
                    };
                    let rect = plan.placement(window).map(|placement| placement.rect);
                    assert_eq!(rect, expected, "{enter:?} {leave:?}");
                    let is_fullscreen = rect == Some(screen());
                    assert_eq!(plan.fullscreen, is_fullscreen.then_some(window));
                    desk.set(window, state, Switch::Off);
                }
                let after = desk.plan(desk.state.current_workspace());
                assert_eq!(after, before, "{enter:?} {leave:?}");
            }
        }
    }
}

#[test]
fn the_fullscreen_window_used_last_covers_its_output_with_its_dialog() {
    let (mut desk, _) = desk_with_panel();
    let windows = [desk.open(), desk.open()];
    for window in windows {
        desk.set(window, WindowState::Fullscreen, Switch::On);
    }
    let dialog = desk.open_as(NewWindow {
        parent: Some(windows[0]),
        ..NewWindow::default()
    });
    let shown = |desk: &Desk| {
        let plan = desk.plan(desk.state.current_workspace());
        let visible = plan.placements.iter().filter(|other| other.is_visible);
        let visible: Vec<_> = visible.map(|other| other.window).collect();
        (plan.fullscreen, visible)
    };
    assert_eq!(shown(&desk), (Some(windows[0]), vec![windows[0], dialog]));

    desk.act(focus(Step::Toward(Direction::Right)));
    desk.act(Action::FocusOtherLayer);
    desk.act(focus(Step::Toward(Direction::Right)));
    assert_eq!(shown(&desk), (Some(windows[1]), vec![windows[1]]));

    desk.apply(Input::WindowClosed(windows[1]));
    assert_eq!(shown(&desk), (Some(windows[0]), vec![windows[0], dialog]));
}

#[test]
fn a_floating_window_opens_above_a_fullscreen_one_without_changing_it() {
    let (mut desk, _) = desk_with_panel();
    let below = desk.open_as(NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    });
    let game = desk.open();
    desk.set(game, WindowState::Fullscreen, Switch::On);
    let terminal = desk.open_as(NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    });
    assert_eq!(desk.rect(game), screen());
    let visible = |desk: &Desk| [below, game, terminal].map(|window| desk.is_visible(window));
    assert_eq!(visible(&desk), [false, true, true]);
    desk.act(Action::FocusOtherLayer);
    assert_eq!(desk.state.focused_window(), Some(game));
    assert_eq!(visible(&desk), [false, true, false]);
}

#[test]
fn a_tile_that_is_used_after_a_maximized_one_is_visible() {
    let (mut desk, usable) = desk_with_panel();
    let maximized = desk.open();
    desk.set(maximized, WindowState::Maximized, Switch::On);
    assert_eq!(desk.rect(maximized), usable);
    let other = desk.open();
    assert!(desk.is_visible(other));
    assert_eq!(desk.rect(other).left(), desk.rect(maximized).right());
    desk.act(focus(Step::First));
    assert_eq!(desk.rect(maximized), usable);
    assert!(!desk.is_visible(other));
}

#[test]
fn a_maximized_floating_window_stays_so_below_the_others() {
    let (mut desk, usable) = desk_with_panel();
    let mut open = || {
        desk.open_as(NewWindow {
            floating: Some(true),
            size: Some(Size {
                width: 300,
                height: 200,
            }),
            ..NewWindow::default()
        })
    };
    let (first, maximized, last) = (open(), open(), open());
    desk.set(maximized, WindowState::Maximized, Switch::On);
    assert_eq!(desk.rect(maximized), usable);
    let visible = |desk: &Desk| [first, last].map(|window| desk.is_visible(window));
    assert_eq!(visible(&desk), [false, true]);

    desk.apply(Input::WindowClosed(last));
    desk.set(maximized, WindowState::Minimized, Switch::On);
    assert_eq!(desk.state.focused_window(), Some(first));
    desk.set(maximized, WindowState::Minimized, Switch::Off);
    assert_eq!(desk.state.focused_window(), Some(maximized));
    assert!(!desk.is_visible(first));
    desk.apply(Input::WindowClosed(maximized));
    assert!(desk.is_visible(first));
}

#[test]
fn minimizing_moves_the_focus_on_and_leaves_no_space() {
    let (mut desk, _) = desk_with_panel();
    let windows = [desk.open(), desk.open(), desk.open()];
    let dialog = desk.open_as(NewWindow {
        parent: Some(windows[2]),
        ..NewWindow::default()
    });
    let column = desk.rect(windows[2]);
    desk.set(windows[2], WindowState::Minimized, Switch::On);
    let plan = desk.plan(desk.state.current_workspace());
    assert_eq!(plan.placements.len(), 2);
    assert_eq!(desk.state.focused_window(), Some(windows[1]));

    for window in &windows[..2] {
        desk.set(*window, WindowState::Minimized, Switch::On);
    }
    assert_eq!(desk.state.focused_window(), None);
    let nothing = desk.try_apply(by_user(Action::CloseWindow(None)));
    assert_eq!(nothing, Err(Refusal::NothingFocused));

    for window in [windows[0], windows[1], dialog] {
        desk.set(window, WindowState::Minimized, Switch::Off);
    }
    assert_eq!(desk.rect(windows[2]), column);
    assert_eq!(desk.state.focused_window(), Some(dialog));
}

#[test]
fn a_fullscreen_tile_moves_with_its_column_and_keeps_its_place() {
    let (mut desk, _) = desk_with_panel();
    let windows = [desk.open(), desk.open()];
    desk.act(focus(Step::First));
    desk.change(WindowCommand::Join);
    let columns = |desk: &Desk| windows.map(|window| desk.rect(window));
    let before = columns(&desk);
    desk.set(windows[0], WindowState::Fullscreen, Switch::On);
    for target in [2, 1] {
        desk.act(Action::SendToWorkspace {
            window: None,
            whole_group: true,
            workspace: number(target),
            follow: true,
        });
        assert_eq!(windows.map(|window| desk.home(window)), [target; 2]);
        assert_eq!(desk.rect(windows[0]), screen());
    }
    desk.set(windows[0], WindowState::Fullscreen, Switch::Off);
    assert_eq!(columns(&desk), before);
}

#[test]
fn a_minimized_window_that_starts_to_float_comes_back_floating() {
    let (mut desk, _) = desk_with_panel();
    let window = desk.open();
    desk.set(window, WindowState::Minimized, Switch::On);
    desk.act(Action::Float {
        window: Some(window),
        command: FloatCommand::Set(Switch::On),
    });
    desk.set(window, WindowState::Minimized, Switch::Off);
    assert_eq!(
        desk.rect(window).size(),
        Size {
            width: 960,
            height: 520,
        }
    );
}

#[test]
fn a_window_used_after_a_fullscreen_one_brings_its_dialogs() {
    let (mut desk, _) = desk_with_panel();
    let floating = || NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    };
    let window = desk.open_as(floating());
    let game = desk.open();
    desk.set(game, WindowState::Fullscreen, Switch::On);
    let dialog = desk.open_as(NewWindow {
        parent: Some(window),
        select: false,
        ..NewWindow::default()
    });
    desk.act(Action::FocusOtherLayer);
    assert_eq!(desk.state.focused_window(), Some(window));
    let plan = desk.plan(desk.state.current_workspace());
    let order: Vec<_> = plan.placements.iter().map(|other| other.window).collect();
    assert_eq!(order, [game, window, dialog]);
    assert!(desk.is_visible(window) && desk.is_visible(dialog));
}

#[test]
fn a_parent_that_is_named_late_comes_in_front_of_a_fullscreen_window() {
    let (mut desk, _) = desk_with_panel();
    let floating = || NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    };
    let parent = desk.open_as(floating());
    let game = desk.open();
    desk.set(game, WindowState::Fullscreen, Switch::On);
    let dialog = desk.open_as(floating());
    desk.apply(Input::WindowOwned {
        window: dialog,
        parent: Some(parent),
        is_modal: false,
    });
    assert_eq!(desk.state.focused_window(), Some(dialog));
    let visible = [game, parent, dialog].map(|window| desk.is_visible(window));
    assert_eq!(visible, [true; 3]);
}

#[test]
fn a_window_made_smaller_and_larger_by_the_same_share_has_its_size_again() {
    for (kind, floats) in [
        (LayoutKind::Scroller, false),
        (LayoutKind::Scroller, true),
        (LayoutKind::Tile, false),
    ] {
        for length in 1201..1240 {
            let mut desk = Desk::default();
            let output = desk.plug("A");
            let area = Rect::new(0, 0, length, length);
            desk.apply(Input::OutputChanged {
                output,
                area,
                usable: area,
            });
            desk.act(Action::SetLayout {
                workspace: WorkspaceRef::Current,
                layout: kind,
            });
            let [_, middle, _] = [desk.open(), desk.open(), desk.open()];
            let window = Some(middle);
            desk.act(Action::ChangeWindow {
                window,
                command: WindowCommand::Join,
            });
            desk.act(Action::Float {
                window,
                command: FloatCommand::Set(if floats { Switch::On } else { Switch::Off }),
            });
            let before = desk.rect(middle).size();
            for by in [-100_000, 100_000, 50_000, -50_000] {
                let change = Change::By(Length::Share(by));
                for command in [WindowCommand::Width(change), WindowCommand::Height(change)] {
                    desk.act(Action::ChangeWindow { window, command });
                }
            }
            let after = desk.rect(middle).size();
            assert_eq!(after, before, "{kind:?} {floats} {length}");
        }
    }
}
