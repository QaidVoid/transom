use crate::{
    Action, DragKind, FloatCommand, Input, LayoutKind, NewWindow, OutputId, OutputRef, PinTo,
    Point, Rect, Settings, Step, Switch, WindowCommand, WindowId, WindowRef, WindowState,
    WorkspaceRef,
    state::tests::{Desk, desk_with_panel, fixed, focus, number, screen},
};

fn pin(desk: &mut Desk, window: WindowId, to: Option<PinTo>) {
    desk.act(Action::Pin {
        window: Some(window),
        to,
    });
}

fn floating() -> NewWindow {
    NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    }
}

/// The number of the workspace that shows a window, if one does.
fn shown_at(desk: &Desk, window: WindowId) -> Option<u32> {
    let mut found = Vec::new();
    for (_, output) in desk.state.outputs() {
        let shown = output.shown().unwrap();
        let is_there = desk.plan(shown).placement(window).is_some();
        found.extend(is_there.then_some(desk.number(shown)));
    }
    assert!(found.len() < 2);
    found.pop()
}

fn look_at(desk: &mut Desk, output: OutputId) {
    let output = WorkspaceRef::On(OutputRef::Id(output));
    desk.act(Action::ShowWorkspace(output));
}

/// Two outputs of different sizes. The left one shows workspace 1 of 1 and 3
/// with columns, the right one workspace 2 with a main window.
fn two_outputs() -> (Desk, [OutputId; 2]) {
    let mut desk = Desk::default();
    let outputs = [desk.plug("A"), desk.plug("B")];
    let area = Rect::new(1920, 0, 1000, 700);
    desk.apply(Input::OutputChanged {
        output: outputs[1],
        area,
        usable: area,
    });
    let mut settings = Settings {
        fixed: [1, 2, 3].map(fixed).to_vec(),
        ..Settings::default()
    };
    settings.fixed[1].layout = Some(LayoutKind::Tile);
    desk.apply(Input::Configured(settings));
    desk.act(Action::SendWorkspaceToOutput {
        workspace: number(2),
        output: OutputRef::Id(outputs[1]),
    });
    desk.show(2);
    desk.show(1);
    (desk, outputs)
}

#[test]
fn a_pin_to_an_output_is_on_each_of_its_workspaces_with_its_dialogs() {
    let (mut desk, [_, right]) = two_outputs();
    let video = desk.open_as(floating());
    let dialog = desk.open_as(NewWindow {
        parent: Some(video),
        ..NewWindow::default()
    });
    pin(&mut desk, dialog, Some(PinTo::Output));
    let corner = Point { x: 700, y: 300 };
    desk.act(Action::Float {
        window: Some(video),
        command: FloatCommand::MoveBy(corner),
    });
    let rect = desk.rect(video);
    for workspace in [3, 1, 3] {
        desk.show(workspace);
        assert_eq!(shown_at(&desk, video), Some(workspace));
        assert_eq!(shown_at(&desk, dialog), Some(workspace));
        assert_eq!(desk.rect(video), rect);
        assert_eq!(desk.home(video), 1);
    }
    look_at(&mut desk, right);
    assert_eq!(shown_at(&desk, video), Some(3));
}

#[test]
fn a_pinned_window_follows_the_output_that_the_user_chooses() {
    let (mut desk, [left, right]) = two_outputs();
    let tiles = [desk.open(), desk.open()];
    let other = desk.open_on(number(2));
    desk.act(focus(Step::First));
    pin(&mut desk, tiles[1], Some(PinTo::Everywhere));
    let before = desk.rect(tiles[1]);

    let mut settings = desk.state.settings.clone();
    settings.focus_follows_pointer = true;
    desk.apply(Input::Configured(settings));
    let pointer = |desk: &mut Desk, is_pressed| {
        desk.apply(Input::Pointer {
            output: right,
            window: Some(other),
            is_pressed,
        });
        shown_at(desk, tiles[1])
    };
    assert_eq!(pointer(&mut desk, false), Some(1));
    assert_eq!(pointer(&mut desk, true), Some(2));
    assert_eq!(desk.state.focused_window(), Some(other));
    assert!(desk.rect(tiles[1]).left() >= 1920);
    assert!(desk.rect(tiles[1]).width() < 1000);

    look_at(&mut desk, left);
    assert_eq!(shown_at(&desk, tiles[1]), Some(1));
    assert_eq!(desk.rect(tiles[1]), before);
}

#[test]
fn a_third_output_outside_the_list_does_not_get_the_window() {
    let (mut desk, [left, right]) = two_outputs();
    let third = desk.plug("C");
    let window = desk.open();
    pin(
        &mut desk,
        window,
        Some(PinTo::Workspaces(vec![number(1), number(2)])),
    );
    look_at(&mut desk, right);
    assert_eq!(shown_at(&desk, window), Some(2));
    look_at(&mut desk, third);
    assert_eq!(shown_at(&desk, window), Some(2));
    look_at(&mut desk, left);
    desk.show(3);
    assert_eq!(shown_at(&desk, window), Some(2));
}

#[test]
fn a_pinned_window_has_the_focus_only_when_it_had_it_or_nobody_else_can() {
    let mut desk = Desk::with_fixed(&[1, 2, 3]);
    desk.plug("A");
    let other = desk.open_on(number(2));
    let first = desk.open_on(number(1));
    desk.show(1);
    let video = desk.open_as(floating());
    pin(&mut desk, video, Some(PinTo::Output));

    desk.show(2);
    assert_eq!(desk.state.focused_window(), Some(video));
    desk.act(Action::FocusWindow(WindowRef::Id(other)));
    desk.show(1);
    assert_eq!(desk.state.focused_window(), Some(first));
    desk.show(3);
    assert_eq!(desk.state.focused_window(), Some(video));
}

#[test]
fn pinning_and_unpinning_leaves_the_other_workspaces_as_they_were() {
    let (mut desk, [_, right]) = two_outputs();
    let window = desk.open();
    desk.open();
    for workspace in [2, 2, 3] {
        desk.open_on(number(workspace));
    }
    let plans = |desk: &Desk| {
        let workspaces = desk.state.workspaces.keys();
        workspaces.map(|id| desk.plan(*id)).collect::<Vec<_>>()
    };
    let before = plans(&desk);
    pin(&mut desk, window, Some(PinTo::Everywhere));
    look_at(&mut desk, right);
    assert_eq!(shown_at(&desk, window), Some(2));
    desk.show(1);
    pin(&mut desk, window, None);
    assert_eq!(plans(&desk), before);

    pin(&mut desk, window, Some(PinTo::Everywhere));
    look_at(&mut desk, right);
    pin(&mut desk, window, None);
    desk.show(1);
    assert_eq!(shown_at(&desk, window), Some(2));
    assert_eq!(desk.home(window), 2);
}

#[test]
fn a_workspace_remembers_the_place_of_a_pinned_tile() {
    let mut desk = Desk::with_fixed(&[1, 2]);
    desk.plug("A");
    let first = desk.open();
    let pinned = desk.open();
    let last = desk.open();
    desk.act(Action::FocusWindow(WindowRef::Id(first)));
    desk.change(WindowCommand::Join);
    desk.change(WindowCommand::ToggleTabbed);
    pin(&mut desk, pinned, Some(PinTo::Output));
    let before = desk.plan(desk.state.current_workspace());
    assert!(!desk.is_visible(pinned));

    desk.show(2);
    assert_eq!(shown_at(&desk, pinned), Some(2));
    assert!(desk.is_visible(pinned));
    desk.open();
    desk.show(1);
    assert_eq!(desk.plan(desk.state.current_workspace()), before);
    desk.act(Action::FocusWindow(WindowRef::Id(last)));
    desk.show(2);
    let count = desk.plan(desk.state.current_workspace()).placements.len();
    assert_eq!(count, 2);
}

#[test]
fn a_column_moves_without_the_window_that_another_workspace_shows() {
    let (mut desk, [left, right]) = two_outputs();
    let windows = [desk.open(), desk.open(), desk.open()];
    for _ in 0..2 {
        desk.act(focus(Step::First));
        desk.change(WindowCommand::Join);
    }
    pin(
        &mut desk,
        windows[1],
        Some(PinTo::Workspaces(vec![number(1), number(2)])),
    );
    look_at(&mut desk, right);
    assert_eq!(shown_at(&desk, windows[1]), Some(2));
    desk.act(Action::SendToWorkspace {
        window: Some(windows[0]),
        whole_group: true,
        workspace: number(3),
        follow: false,
    });
    assert_eq!(windows.map(|window| desk.home(window)), [3, 1, 3]);
    look_at(&mut desk, left);
    assert_eq!(shown_at(&desk, windows[1]), Some(1));
    desk.show(3);
    let lefts = [windows[0], windows[2]].map(|window| desk.rect(window).left());
    assert_eq!(lefts[0], lefts[1]);
}

#[test]
fn sending_a_pinned_window_elsewhere_adds_that_workspace_to_its_list() {
    let mut desk = Desk::with_fixed(&[1, 2, 3]);
    desk.plug("A");
    let window = desk.open();
    pin(
        &mut desk,
        window,
        Some(PinTo::Workspaces(vec![number(1), number(2)])),
    );
    desk.show(3);
    assert_eq!(shown_at(&desk, window), None);
    desk.act(Action::SendToWorkspace {
        window: Some(window),
        whole_group: false,
        workspace: number(3),
        follow: false,
    });
    for workspace in [3, 2, 1] {
        desk.show(workspace);
        assert_eq!(shown_at(&desk, window), Some(workspace));
    }
    assert_eq!(desk.home(window), 3);
}

#[test]
fn a_fullscreen_pin_covers_another_fullscreen_window_only_when_it_is_used() {
    let (mut desk, [left, right]) = two_outputs();
    let game = desk.open_on(number(2));
    desk.set(game, WindowState::Fullscreen, Switch::On);
    let video = desk.open();
    desk.set(video, WindowState::Fullscreen, Switch::On);
    let other = desk.open();
    pin(&mut desk, video, Some(PinTo::Everywhere));
    let covers = |desk: &Desk| desk.plan(desk.state.current_workspace()).fullscreen;

    look_at(&mut desk, right);
    assert_eq!(shown_at(&desk, video), Some(2));
    assert_eq!(covers(&desk), Some(game));
    desk.act(Action::FocusWindow(WindowRef::Id(video)));
    assert_eq!(covers(&desk), Some(video));
    look_at(&mut desk, left);
    assert_eq!(covers(&desk), Some(video));
    assert_eq!(desk.rect(video), screen());
    desk.act(Action::FocusWindow(WindowRef::Id(other)));
    assert_eq!(covers(&desk), None);
}

#[test]
fn a_held_window_stays_on_its_output_until_that_goes_away() {
    let (mut desk, [left, right]) = two_outputs();
    let window = desk.open_as(floating());
    pin(&mut desk, window, Some(PinTo::Everywhere));
    let at = desk.rect(window).center();
    desk.apply(Input::DragStarted {
        window,
        kind: DragKind::Move,
        at,
    });
    look_at(&mut desk, right);
    assert_eq!(shown_at(&desk, window), Some(1));
    desk.unplug(left);
    assert!(shown_at(&desk, window).is_some());
    let left = desk.plug("A");
    look_at(&mut desk, left);
    desk.apply(Input::DragEnded);
    look_at(&mut desk, right);
    let shown = desk.state.output(right).unwrap().shown().unwrap();
    assert_eq!(shown_at(&desk, window), Some(desk.number(shown)));
}

#[test]
fn a_window_whose_pinned_parent_closes_stays_where_it_is() {
    let (mut desk, _) = desk_with_panel();
    let parent = desk.open();
    let dialog = desk.open_as(NewWindow {
        parent: Some(parent),
        ..NewWindow::default()
    });
    pin(&mut desk, parent, Some(PinTo::Everywhere));
    desk.show(2);
    desk.apply(Input::WindowClosed(parent));
    assert_eq!(desk.home(dialog), 2);
    desk.show(1);
    assert_eq!(shown_at(&desk, dialog), None);
}

#[test]
fn the_home_of_a_pinned_window_stays_while_nobody_has_visited_it() {
    let mut desk = Desk::default();
    desk.plug("A");
    let window = desk.open();
    desk.show(2);
    let other = desk.open();
    let home = WorkspaceRef::Id(desk.state.current_workspace());
    desk.show(1);
    pin(&mut desk, window, Some(PinTo::Workspaces(vec![home])));
    desk.show(3);
    desk.apply(Input::WindowClosed(other));
    assert_eq!(desk.home(window), 2);
    desk.show(2);
    assert_eq!(shown_at(&desk, window), Some(2));
}

#[test]
fn a_fullscreen_pin_covers_the_other_output_again_when_it_returns() {
    let (mut desk, [left, right]) = two_outputs();
    let video = desk.open_on(number(2));
    let there = desk.open_on(number(2));
    desk.open_on(number(3));
    look_at(&mut desk, right);
    desk.act(Action::FocusWindow(WindowRef::Id(video)));
    desk.set(video, WindowState::Fullscreen, Switch::On);
    let listed = vec![number(2), number(3)];
    pin(&mut desk, video, Some(PinTo::Workspaces(listed)));
    look_at(&mut desk, left);
    let other = desk.state.output(right).unwrap().shown().unwrap();
    assert_eq!(desk.plan(other).fullscreen, Some(video));

    desk.show(3);
    assert_eq!(shown_at(&desk, video), Some(3));
    assert!(desk.is_visible(there));
    desk.show(1);
    assert_eq!(desk.plan(other).fullscreen, Some(video));
}

#[test]
fn a_focused_pin_that_returns_leaves_the_other_output_covered() {
    let (mut desk, [left, right]) = two_outputs();
    let note = desk.open_on(number(3));
    let film = desk.open_on(number(2));
    look_at(&mut desk, right);
    let other = desk.state.output(right).unwrap().shown().unwrap();
    let listed = vec![number(3), WorkspaceRef::Id(other)];
    pin(&mut desk, note, Some(PinTo::Workspaces(listed)));
    desk.act(Action::FocusWindow(WindowRef::Id(film)));
    desk.set(film, WindowState::Fullscreen, Switch::On);
    look_at(&mut desk, left);
    desk.show(3);
    desk.act(Action::FocusWindow(WindowRef::Id(note)));
    assert_eq!(shown_at(&desk, note), Some(3));

    desk.show(1);
    assert_eq!(desk.state.window(note).unwrap().at, other);
    assert_eq!(desk.plan(other).fullscreen, Some(film));
}

#[test]
fn a_focused_pin_returns_with_its_workspace_when_the_output_comes_back() {
    let (mut desk, [_, right]) = two_outputs();
    let film = desk.open();
    desk.set(film, WindowState::Fullscreen, Switch::On);
    look_at(&mut desk, right);
    desk.open();
    let note = desk.open();
    pin(&mut desk, note, Some(PinTo::Everywhere));
    let workspace = desk.state.window(note).unwrap().at;

    desk.unplug(right);
    desk.plug("B");
    assert_eq!(desk.state.window(note).unwrap().at, workspace);
    assert_eq!(desk.state.focused_window(), Some(note));
    let shown = desk.state.window(film).unwrap().at;
    assert_eq!(desk.plan(shown).fullscreen, Some(film));
}

#[test]
fn a_pinned_window_lies_above_the_others_with_its_dialogs() {
    let (mut desk, _) = desk_with_panel();
    let [pinned, other] = [(); 2].map(|()| desk.open_as(floating()));
    let dialog = desk.open_as(NewWindow {
        parent: Some(pinned),
        ..NewWindow::default()
    });
    pin(&mut desk, pinned, Some(PinTo::Output));
    desk.act(Action::Float {
        window: Some(other),
        command: FloatCommand::Raise,
    });
    let order = |desk: &Desk| -> Vec<_> {
        let plan = desk.plan(desk.state.current_workspace());
        plan.placements.iter().map(|it| it.window).collect()
    };
    assert_eq!(order(&desk), [other, pinned, dialog]);
    pin(&mut desk, pinned, None);
    assert_eq!(order(&desk), [pinned, dialog, other]);
}

#[test]
fn a_pinned_window_stays_above_a_fullscreen_one_unless_the_user_wants_that_less() {
    for is_above in [true, false] {
        let (mut desk, _) = desk_with_panel();
        let mut settings = Settings::default();
        settings.floating.pins_over_fullscreen = is_above;
        desk.apply(Input::Configured(settings));
        let pinned = desk.open_as(floating());
        pin(&mut desk, pinned, Some(PinTo::Output));
        let usual = desk.open_as(floating());
        let game = desk.open();
        desk.set(game, WindowState::Fullscreen, Switch::On);
        assert_eq!(desk.is_visible(pinned), is_above);
        assert!(!desk.is_visible(usual));
        assert!(desk.is_visible(game));
        desk.set(pinned, WindowState::Maximized, Switch::On);
        desk.act(Action::FocusWindow(WindowRef::Id(game)));
        assert!(!desk.is_visible(pinned));
    }
}

#[test]
fn the_same_command_pins_and_unpins() {
    let (mut desk, _) = two_outputs();
    let window = desk.open_as(floating());
    let toggle = |desk: &mut Desk, to| {
        desk.act(Action::TogglePin { window: None, to });
        desk.state.window(window).unwrap().pin.is_some()
    };
    assert!(toggle(&mut desk, PinTo::Output));
    assert!(toggle(&mut desk, PinTo::Everywhere));
    assert!(!toggle(&mut desk, PinTo::Everywhere));
}

#[test]
fn a_maximized_pin_does_not_cover_the_window_that_is_used() {
    let (mut desk, _) = desk_with_panel();
    let pinned = desk.open_as(floating());
    pin(&mut desk, pinned, Some(PinTo::Output));
    desk.set(pinned, WindowState::Maximized, Switch::On);
    let window = desk.open_as(floating());
    assert_eq!(desk.state.focused_window(), Some(window));
    assert!(desk.is_visible(window));
}

#[test]
fn a_fullscreen_window_covers_a_pinned_tile() {
    let (mut desk, _) = desk_with_panel();
    let pinned = desk.open();
    pin(&mut desk, pinned, Some(PinTo::Output));
    let game = desk.open();
    desk.set(game, WindowState::Fullscreen, Switch::On);
    assert!(!desk.is_visible(pinned));
}

#[test]
fn a_picked_window_has_the_focus_although_a_pinned_one_that_had_it_follows() {
    let (mut desk, [left, right]) = two_outputs();
    let pinned = desk.open();
    let near = desk.open();
    let far = desk.open_on(number(2));
    let there = desk.state.window(far).unwrap().at;
    assert_eq!(desk.state.workspace(there).unwrap().output, Some(right));
    pin(&mut desk, pinned, Some(PinTo::Everywhere));

    desk.act(Action::FocusWindow(WindowRef::Id(pinned)));
    desk.act(Action::FocusWindow(WindowRef::Id(far)));
    assert_eq!(shown_at(&desk, pinned), Some(2));
    assert_eq!(desk.state.focused_window(), Some(far));

    desk.act(Action::FocusWindow(WindowRef::Id(pinned)));
    desk.apply(Input::Pointer {
        output: left,
        window: Some(near),
        is_pressed: true,
    });
    assert_eq!(shown_at(&desk, pinned), Some(1));
    assert_eq!(desk.state.focused_window(), Some(near));

    desk.act(Action::FocusWindow(WindowRef::Id(pinned)));
    look_at(&mut desk, right);
    assert_eq!(desk.state.focused_window(), Some(pinned));
}
