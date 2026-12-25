use crate::{
    Action, Changes, Direction, Input, NewWindow, Origin, OutputId, OutputIdentity, OutputRef,
    Permissions, Rect, Refusal, Settings, Step, Switch, WindowCommand, WindowId, WindowRef,
    WindowState, WorkspaceRef,
    state::tests::{Desk, by_user, desk_with_panel, focus},
};

fn go_to(window: WindowId) -> Action {
    Action::FocusWindow(WindowRef::Id(window))
}

fn follow_pointer(desk: &mut Desk) {
    desk.apply(Input::Configured(Settings {
        focus_follows_pointer: true,
        ..Settings::default()
    }));
}

/// Columns `a | b, c | d` that were used in the order of their names.
fn desk_with_columns() -> (Desk, [WindowId; 4]) {
    let (mut desk, _) = desk_with_panel();
    let windows = [desk.open(), desk.open(), desk.open(), desk.open()];
    desk.act(go_to(windows[1]));
    desk.change(WindowCommand::Join);
    for window in windows {
        desk.act(go_to(window));
    }
    (desk, windows)
}

/// Two outputs beside each other, the left one with three columns.
fn two_outputs() -> (Desk, [OutputId; 2], [WindowId; 3]) {
    let mut desk = Desk::default();
    let outputs = [desk.plug("A"), desk.plug("B")];
    let area = Rect::new(1920, 0, 1920, 1080);
    desk.apply(Input::OutputChanged {
        output: outputs[1],
        area,
        usable: area,
    });
    let windows = [desk.open(), desk.open(), desk.open()];
    (desk, outputs, windows)
}

#[test]
fn a_closed_window_gives_the_focus_to_the_neighbor_used_last() {
    let (mut desk, [a, b, c, d]) = desk_with_columns();
    let mut close = |window| {
        desk.act(go_to(window));
        desk.apply(Input::WindowClosed(window));
        desk.state.focused_window()
    };
    assert_eq!(close(b), Some(c));
    assert_eq!(close(c), Some(d));
    assert_eq!(close(d), Some(a));
    assert_eq!(close(a), None);
}

#[test]
fn a_minimized_window_gives_the_focus_to_a_neighbor() {
    let (mut desk, [a, _, c, d]) = desk_with_columns();
    desk.act(go_to(a));
    desk.act(go_to(d));
    desk.set(d, WindowState::Minimized, Switch::On);
    assert_eq!(desk.state.focused_window(), Some(c));
}

#[test]
fn closing_in_any_order_leaves_the_focus_on_a_window_that_accepts_it() {
    for order in 0..24 {
        let (mut desk, windows) = desk_with_columns();
        let refusing = desk.open_as(NewWindow {
            accepts_focus: false,
            ..NewWindow::default()
        });
        let mut left = windows.to_vec();
        let mut order = order;
        while !left.is_empty() {
            assert!(left.contains(&desk.state.focused_window().unwrap()));
            let next = left.remove(order % left.len());
            order /= left.len() + 1;
            desk.apply(Input::WindowClosed(next));
        }
        assert_eq!(desk.state.focused_window(), None);
        assert!(desk.is_visible(refusing));
    }
}

#[test]
fn a_step_passes_over_a_window_that_refuses_the_focus() {
    let (mut desk, _) = desk_with_panel();
    let first = desk.open();
    let last = desk.open_quietly();
    desk.open_as(NewWindow {
        accepts_focus: false,
        ..NewWindow::default()
    });
    assert_eq!(desk.state.focused_window(), Some(first));
    desk.act(focus(Step::Toward(Direction::Right)));
    assert_eq!(desk.state.focused_window(), Some(last));
    desk.act(focus(Step::Toward(Direction::Left)));
    assert_eq!(desk.state.focused_window(), Some(first));
}

#[test]
fn an_empty_output_can_be_focused_directly_and_by_a_step() {
    let (mut desk, [left, right], windows) = two_outputs();
    let step = |across_outputs| Action::Focus {
        step: Step::Toward(Direction::Right),
        across_outputs,
    };
    assert_eq!(desk.act(step(false)), Changes::default());
    desk.act(step(true));
    assert_eq!(desk.state.active_output(), Some(right));
    assert_eq!(desk.state.focused_window(), None);

    for (output, expected) in [
        (OutputRef::Toward(Direction::Left), left),
        (OutputRef::Next, right),
        (OutputRef::Next, left),
        (OutputRef::Identity(OutputIdentity("B".into())), right),
        (OutputRef::Id(left), left),
    ] {
        desk.act(Action::ShowWorkspace(WorkspaceRef::On(output)));
        assert_eq!(desk.state.active_output(), Some(expected));
        assert_eq!(desk.state.chosen_output(), Some(expected));
    }
    assert_eq!(desk.state.focused_window(), Some(windows[2]));
}

#[test]
fn a_pointer_that_passes_makes_an_output_active_but_does_not_choose_it() {
    let (mut desk, [left, right], windows) = two_outputs();
    let only = desk.open_on(WorkspaceRef::On(OutputRef::Id(right)));
    let point = |desk: &mut Desk, output, window, is_pressed| {
        desk.apply(Input::Pointer {
            output,
            window,
            is_pressed,
        })
    };
    let outputs = |desk: &Desk| (desk.state.active_output(), desk.state.chosen_output());
    let ignored = point(&mut desk, right, Some(only), false);
    assert_eq!(ignored, Changes::default());

    follow_pointer(&mut desk);
    point(&mut desk, right, Some(only), false);
    assert_eq!(desk.state.focused_window(), Some(only));
    assert_eq!(outputs(&desk), (Some(right), Some(left)));

    desk.apply(Input::WindowClosed(only));
    assert_eq!(desk.state.focused_window(), None);
    assert_eq!(outputs(&desk), (Some(right), Some(left)));
    point(&mut desk, right, None, true);
    assert_eq!(outputs(&desk), (Some(right), Some(right)));
    point(&mut desk, left, Some(windows[1]), true);
    assert_eq!(desk.state.focused_window(), Some(windows[1]));
    assert_eq!(outputs(&desk), (Some(left), Some(left)));
}

#[test]
fn a_passing_pointer_does_not_move_the_view_below_it() {
    let (mut desk, [left, _], windows) = two_outputs();
    follow_pointer(&mut desk);
    desk.act(go_to(windows[1]));
    desk.change(WindowCommand::Center);
    let before = desk.rect(windows[0]);
    desk.apply(Input::Pointer {
        output: left,
        window: Some(windows[0]),
        is_pressed: false,
    });
    assert_eq!(desk.state.focused_window(), Some(windows[0]));
    assert_eq!(desk.rect(windows[0]), before);
    desk.act(focus(Step::Last));
    desk.act(focus(Step::First));
    assert_eq!(desk.rect(windows[0]).left(), 0);
}

#[test]
fn a_modal_dialog_takes_the_focus_in_place_of_its_parent() {
    let (mut desk, _) = desk_with_panel();
    let parent = desk.open();
    let other = desk.open();
    let dialog = desk.open_as(NewWindow {
        parent: Some(parent),
        is_modal: true,
        select: false,
        ..NewWindow::default()
    });
    assert_eq!(desk.state.focused_window(), Some(other));
    desk.act(focus(Step::First));
    assert_eq!(desk.state.focused_window(), Some(dialog));
    desk.apply(Input::WindowClosed(dialog));
    assert_eq!(desk.state.focused_window(), Some(parent));

    let late = desk.open_quietly();
    let owned = |is_modal| Input::WindowOwned {
        window: late,
        parent: Some(parent),
        is_modal,
    };
    desk.apply(owned(false));
    assert_eq!(desk.state.focused_window(), Some(parent));
    desk.apply(owned(true));
    assert_eq!(desk.state.focused_window(), Some(late));
}

#[test]
fn a_modal_dialog_keeps_the_focus_when_it_stands_alone() {
    let (mut desk, _) = desk_with_panel();
    let parent = desk.open();
    let dialog = desk.open_as(NewWindow {
        parent: Some(parent),
        is_modal: true,
        ..NewWindow::default()
    });
    assert_eq!(desk.state.focused_window(), Some(dialog));
    desk.apply(Input::WindowOwned {
        window: dialog,
        parent: None,
        is_modal: true,
    });
    assert_eq!(desk.state.focused_window(), Some(dialog));
    desk.act(Action::FocusWindow(WindowRef::Last));
    assert_eq!(desk.state.focused_window(), Some(parent));
}

#[test]
fn the_last_and_the_urgent_window_are_found_on_every_workspace() {
    let (mut desk, _) = desk_with_panel();
    let here = desk.open();
    desk.show(2);
    let there = desk.open();
    let hidden = desk.open();
    desk.set(hidden, WindowState::Minimized, Switch::On);
    let mut go = |window| {
        desk.act(Action::FocusWindow(window));
        (desk.current(), desk.state.focused_window())
    };
    assert_eq!(go(WindowRef::Id(here)), (1, Some(here)));
    assert_eq!(go(WindowRef::Last), (2, Some(there)));
    assert_eq!(go(WindowRef::Last), (1, Some(here)));
    assert_eq!(go(WindowRef::Id(hidden)), (2, Some(hidden)));
    go(WindowRef::Id(here));

    let urgent = || by_user(Action::FocusWindow(WindowRef::Urgent));
    assert_eq!(desk.try_apply(urgent()), Err(Refusal::NoSuchWindow));
    for window in [here, hidden, there] {
        desk.apply(Input::WindowUrgent(window));
    }
    assert_eq!(desk.state.focused_window(), Some(here));
    let mut next = || {
        desk.apply(urgent());
        desk.state.focused_window()
    };
    assert_eq!([next(), next()], [Some(there), Some(hidden)]);
    assert_eq!(desk.try_apply(urgent()), Err(Refusal::NoSuchWindow));
}

#[test]
fn a_window_that_refuses_the_focus_does_not_cover_the_one_that_has_it() {
    let (mut desk, _) = desk_with_panel();
    let refusing = desk.open_as(NewWindow {
        accepts_focus: false,
        is_fullscreen: true,
        ..NewWindow::default()
    });
    let covers = |desk: &Desk| desk.plan(desk.state.current_workspace()).fullscreen;
    assert_eq!(covers(&desk), Some(refusing));
    desk.show(2);
    let window = desk.open();
    desk.act(Action::SendToWorkspace {
        window: Some(refusing),
        whole_group: false,
        workspace: WorkspaceRef::Current,
        follow: true,
    });
    assert_eq!(desk.state.focused_window(), Some(window));
    assert_eq!(covers(&desk), None);
    assert!(desk.is_visible(window));
}

#[test]
fn a_closed_dialog_gives_the_focus_to_a_parent_that_was_named_late() {
    let (mut desk, _) = desk_with_panel();
    let parent = desk.open();
    desk.open();
    let dialog = desk.open_as(NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    });
    desk.apply(Input::WindowOwned {
        window: dialog,
        parent: Some(parent),
        is_modal: false,
    });
    desk.apply(Input::WindowClosed(dialog));
    assert_eq!(desk.state.focused_window(), Some(parent));
}

#[test]
fn a_modal_dialog_has_the_focus_when_it_falls_back_to_its_parent() {
    let (mut desk, _) = desk_with_panel();
    let other = desk.open();
    let parent = desk.open();
    let floating = desk.open_as(NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    });
    let dialog = desk.open_as(NewWindow {
        parent: Some(parent),
        is_modal: true,
        select: false,
        ..NewWindow::default()
    });
    desk.apply(Input::WindowClosed(floating));
    assert_eq!(desk.state.focused_window(), Some(dialog));
    desk.act(Action::FocusOtherLayer);
    assert_eq!(desk.state.focused_window(), Some(other));
}

#[test]
fn a_program_that_asks_for_the_focus_does_not_choose_the_output() {
    let (mut desk, [left, right], _) = two_outputs();
    let window = desk.open_on(WorkspaceRef::On(OutputRef::Id(right)));
    for (origin, chosen) in [(Origin::Client, left), (Origin::Program, right)] {
        desk.act(Action::ShowWorkspace(WorkspaceRef::On(OutputRef::Id(left))));
        desk.apply(Input::Action {
            action: go_to(window),
            origin,
            permissions: Permissions::default(),
        });
        assert_eq!(desk.state.active_output(), Some(right));
        assert_eq!(desk.state.chosen_output(), Some(chosen));
    }
}
