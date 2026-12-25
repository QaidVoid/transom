use crate::{
    Action, DragKind, Input, LayoutKind, NewWindow, Origin, OutputId, OutputRef, Permissions,
    PinTo, Plan, Point, Rect, Refusal, Settings, Step, Switch, WindowId, WindowRef, WindowState,
    WorkspaceRef,
    permission::Allowed,
    state::tests::{Desk, by_user, fixed, focus, number},
};

fn music() -> WorkspaceRef {
    WorkspaceRef::Name("music".into())
}

fn show_music(switch: Switch) -> Action {
    Action::ShowScratchWorkspace {
        name: "music".into(),
        switch,
    }
}

fn toggle(desk: &mut Desk) {
    let changes = desk.apply(by_user(show_music(Switch::Toggle)));
    assert!(changes.workspaces);
    let active = desk.state.active_output().unwrap();
    assert!(changes.arrange.contains(&active));
}

/// One output with two workspaces, and a scratch workspace with tiles.
fn desk() -> Desk {
    let mut desk = Desk::default();
    desk.plug("A");
    configure(&mut desk, &[("music", Some(LayoutKind::Tile))]);
    desk
}

fn configure(desk: &mut Desk, scratch: &[(&str, Option<LayoutKind>)]) {
    let scratch = scratch.iter();
    desk.apply(Input::Configured(Settings {
        fixed: [1, 2, 3].map(fixed).to_vec(),
        scratch_workspaces: scratch
            .map(|(name, layout)| ((*name).into(), *layout))
            .collect(),
        ..Settings::default()
    }));
}

fn open_above(desk: &mut Desk) -> WindowId {
    desk.open_as(NewWindow {
        workspace: music(),
        select: true,
        ..NewWindow::default()
    })
}

/// The number of the workspace below on an output, and whether another one is
/// above.
fn view(desk: &Desk, output: OutputId) -> (u32, bool) {
    let output = desk.state.output(output).unwrap();
    (
        desk.number(output.shown().unwrap()),
        output.above().is_some(),
    )
}

fn below(desk: &Desk) -> Plan {
    let output = desk.state.active_output().unwrap();
    desk.plan(desk.state.output(output).unwrap().shown().unwrap())
}

#[test]
fn a_scratch_workspace_covers_another_one_and_gives_the_focus_back() {
    let mut desk = desk();
    let output = desk.state.active_output().unwrap();
    let tiles = [desk.open(), desk.open()];
    desk.act(focus(Step::First));
    let before = below(&desk);
    toggle(&mut desk);
    assert_eq!(view(&desk, output), (1, true));
    assert_eq!(desk.state.focused_window(), None);
    let above = [desk.open(), desk.open()];
    assert_eq!(desk.state.focused_window(), Some(above[1]));
    let front = desk.plan(desk.state.current_workspace());
    assert_eq!(front.placements.len(), 2);
    let workspace = desk.state.workspace(desk.state.current_workspace());
    assert_eq!(workspace.unwrap().layout(), LayoutKind::Tile);
    assert_eq!(below(&desk), before);

    toggle(&mut desk);
    assert_eq!(view(&desk, output), (1, false));
    assert_eq!(desk.state.focused_window(), Some(tiles[0]));
    assert_eq!(below(&desk), before);
    toggle(&mut desk);
    assert_eq!(desk.state.focused_window(), Some(above[1]));
    assert_eq!(desk.plan(desk.state.current_workspace()), front);
}

#[test]
fn the_workspace_below_can_change_while_a_scratch_workspace_covers_it() {
    let mut desk = desk();
    let output = desk.state.active_output().unwrap();
    let tiles = [desk.open(), desk.open()];
    toggle(&mut desk);
    let above = open_above(&mut desk);
    desk.apply(Input::WindowClosed(tiles[1]));
    let new = desk.open_as(NewWindow {
        workspace: number(1),
        select: true,
        ..NewWindow::default()
    });
    assert_eq!(view(&desk, output), (1, true));
    assert_eq!(desk.state.focused_window(), Some(above));
    toggle(&mut desk);
    assert_eq!(desk.state.focused_window(), Some(new));

    toggle(&mut desk);
    desk.show(2);
    assert_eq!(view(&desk, output), (2, false));
    toggle(&mut desk);
    desk.act(Action::ShowWorkspace(WorkspaceRef::Next));
    assert_eq!(view(&desk, output), (3, false));
    toggle(&mut desk);
    desk.act(Action::ShowWorkspace(WorkspaceRef::Last));
    assert_eq!(view(&desk, output), (2, false));
}

#[test]
fn a_window_below_a_scratch_workspace_can_be_picked_but_not_by_passing_over_it() {
    let mut desk = desk();
    let output = desk.state.active_output().unwrap();
    let mut settings = desk.state.settings.clone();
    settings.focus_follows_pointer = true;
    desk.apply(Input::Configured(settings));
    let tile = desk.open();
    let above = open_above(&mut desk);
    toggle(&mut desk);
    let mut pointer = |is_pressed| {
        desk.apply(Input::Pointer {
            output,
            window: Some(tile),
            is_pressed,
        });
        (view(&desk, output).1, desk.state.focused_window())
    };
    assert_eq!(pointer(false), (true, Some(above)));
    assert_eq!(pointer(true), (false, Some(tile)));

    desk.act(Action::FocusWindow(WindowRef::Id(above)));
    assert_eq!(view(&desk, output), (1, true));
    desk.act(Action::FocusWindow(WindowRef::Id(tile)));
    assert_eq!(view(&desk, output), (1, false));
}

#[test]
fn a_scratch_workspace_goes_to_the_output_in_use() {
    let mut desk = desk();
    let left = desk.state.active_output().unwrap();
    let right = desk.plug("B");
    let area = Rect::new(1920, 0, 1000, 700);
    desk.apply(Input::OutputChanged {
        output: right,
        area,
        usable: area,
    });
    let window = open_above(&mut desk);
    toggle(&mut desk);
    let there = |output| Action::ShowWorkspace(WorkspaceRef::On(OutputRef::Id(output)));
    desk.act(there(right));
    assert!(view(&desk, left).1);
    toggle(&mut desk);
    assert_eq!(
        [left, right].map(|output| view(&desk, output).1),
        [false, true]
    );
    assert!(desk.rect(window).left() >= 1920);

    desk.act(there(left));
    desk.act(there(right));
    assert!(view(&desk, right).1);
    assert_eq!(desk.state.focused_window(), Some(window));
    desk.apply(Input::OutputRemoved(right));
    assert!(!view(&desk, left).1);
    toggle(&mut desk);
    assert_eq!(desk.state.focused_window(), Some(window));
    assert!(desk.rect(window).left() < 1920);
}

#[test]
fn pinned_windows_float_above_a_scratch_workspace_but_tiles_stay_below() {
    let mut desk = desk();
    let tiles = [desk.open(), desk.open()];
    let video = desk.open_as(NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    });
    for window in [tiles[0], video] {
        desk.act(Action::Pin {
            window: Some(window),
            to: Some(PinTo::Workspaces(vec![number(1), music()])),
        });
    }
    let before = below(&desk).placement(tiles[1]).cloned();
    let rect = desk.rect(video);
    toggle(&mut desk);
    let current = desk.state.current_workspace();
    let at = |desk: &Desk, window| desk.state.window(window).unwrap().at;
    assert_eq!(at(&desk, video), current);
    assert_eq!(desk.rect(video), rect);
    assert_ne!(at(&desk, tiles[0]), current);
    assert_eq!(below(&desk).placement(tiles[1]).cloned(), before);
    toggle(&mut desk);
    assert_eq!(at(&desk, video), desk.state.current_workspace());

    desk.show(2);
    toggle(&mut desk);
    let current = desk.state.current_workspace();
    assert_eq!([tiles[0], video].map(|id| at(&desk, id)), [current; 2]);
}

#[test]
fn a_fullscreen_window_stays_so_below_a_scratch_workspace() {
    let mut desk = desk();
    let game = desk.open();
    desk.set(game, WindowState::Fullscreen, Switch::On);
    toggle(&mut desk);
    let above = open_above(&mut desk);
    assert_eq!(below(&desk).fullscreen, Some(game));
    assert_eq!(desk.state.focused_window(), Some(above));
    toggle(&mut desk);
    assert_eq!(desk.state.focused_window(), Some(game));
}

#[test]
fn a_scratch_workspace_has_no_place_among_the_others() {
    let mut desk = desk();
    toggle(&mut desk);
    let current = WorkspaceRef::Current;
    let actions = [
        Action::ReorderWorkspace {
            workspace: current.clone(),
            forward: true,
        },
        Action::RenameWorkspace {
            workspace: current.clone(),
            name: Some("x".into()),
        },
        Action::ToggleKeepWorkspace(current.clone()),
        Action::SendWorkspaceToOutput {
            workspace: current,
            output: OutputRef::Active,
        },
    ];
    for action in actions {
        let result = desk.try_apply(by_user(action));
        assert_eq!(result, Err(Refusal::ScratchWorkspace));
    }
    let unknown = by_user(Action::ShowScratchWorkspace {
        name: "none".into(),
        switch: Switch::On,
    });
    assert_eq!(desk.try_apply(unknown), Err(Refusal::NoSuchWorkspace));
}

#[test]
fn a_scratch_workspace_that_the_settings_do_not_name_any_more_becomes_an_ordinary_one() {
    let mut desk = desk();
    configure(&mut desk, &[("music", None), ("empty", None)]);
    let output = desk.state.active_output().unwrap();
    let window = open_above(&mut desk);
    toggle(&mut desk);
    configure(&mut desk, &[]);
    assert_eq!(view(&desk, output), (1, false));
    assert_eq!(desk.home(window), 4);
    assert_eq!(desk.state.named("empty"), None);
    desk.show(4);
    assert_eq!(desk.state.focused_window(), Some(window));

    configure(&mut desk, &[("music", None)]);
    assert_eq!(desk.home(window), 4);
    toggle(&mut desk);
    assert_eq!(view(&desk, output), (4, true));
}

#[test]
fn a_window_that_is_dropped_on_a_scratch_workspace_belongs_to_it() {
    let mut desk = desk();
    let output = desk.state.active_output().unwrap();
    toggle(&mut desk);
    let area = Rect::new(1920, 0, 1000, 700);
    let right = desk.plug("B");
    desk.apply(Input::OutputChanged {
        output: right,
        area,
        usable: area,
    });
    let there = WorkspaceRef::On(OutputRef::Id(right));
    desk.act(Action::ShowWorkspace(there));
    let window = desk.open();
    desk.apply(Input::DragStarted {
        window,
        kind: DragKind::Move,
        at: Point { x: 2000, y: 100 },
    });
    desk.apply(Input::DragMoved(Point { x: 500, y: 300 }));
    desk.apply(Input::DragEnded);
    let at = desk.state.window(window).unwrap().at;
    assert_eq!(desk.state.output(output).unwrap().above(), Some(at));
}

#[test]
fn a_program_shows_only_the_scratch_workspaces_that_it_may_use() {
    let mut desk = desk();
    let mut asks = |workspaces| {
        desk.try_apply(Input::Action {
            action: show_music(Switch::On),
            origin: Origin::Program,
            permissions: Permissions {
                actions: Allowed::All,
                workspaces,
            },
        })
    };
    let none = Allowed::Only([].into());
    assert_eq!(asks(none), Err(Refusal::WorkspaceNotAllowed));
    assert!(asks(Allowed::All).is_ok());
}

#[test]
fn a_fixed_workspace_and_a_scratch_workspace_cannot_have_the_same_name() {
    let mut desk = desk();
    let mut settings = desk.state.settings.clone();
    settings.fixed[0].name = Some("music".into());
    let result = desk.try_apply(Input::Configured(settings));
    assert_eq!(result, Err(Refusal::NameTwice("music".into())));
}

#[test]
fn showing_a_scratch_workspace_again_goes_back_to_what_it_covers() {
    let mut desk = desk();
    let output = desk.state.active_output().unwrap();
    let mut settings = desk.state.settings.clone();
    settings.show_again_goes_back = true;
    desk.apply(Input::Configured(settings));
    desk.show(3);
    desk.show(2);
    for is_above in [true, false] {
        desk.act(Action::ShowWorkspace(music()));
        assert_eq!(view(&desk, output), (2, is_above));
    }
}
