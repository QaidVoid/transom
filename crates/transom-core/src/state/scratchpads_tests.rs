use crate::{
    Action, Anchor, Change, Changes, FloatCommand, Input, Length, Limits, NewWindow, OutputId,
    OutputRef, PinTo, Point, Rect, Refusal, ScratchpadSettings, Size, Spot, Start, Switch,
    WindowCommand, WindowId, WindowRef, WindowState, WorkspaceRef,
    state::tests::{Desk, by_user, desk_with_panel, number, screen},
};

fn show(desk: &mut Desk, switch: Switch) -> Changes {
    desk.act(Action::ShowScratchpad {
        name: "notes".into(),
        switch,
    })
}

/// Uses these settings for the scratchpad with the notes, and others for one
/// that belongs to the same group.
fn set_up(desk: &mut Desk, notes: ScratchpadSettings) {
    let mut settings = desk.state.settings.clone();
    let music = ScratchpadSettings {
        group: notes.group.clone(),
        ..ScratchpadSettings::default()
    };
    settings.scratchpads = [("notes".into(), notes), ("music".into(), music)].into();
    desk.apply(Input::Configured(settings));
}

/// Lets the scratchpad with the notes have a program.
fn give_program(desk: &mut Desk) {
    set_up(
        desk,
        ScratchpadSettings {
            has_program: true,
            ..ScratchpadSettings::default()
        },
    );
}

fn put(desk: &mut Desk, window: WindowId, name: Option<&str>) {
    desk.act(Action::PutInScratchpad {
        window: Some(window),
        name: name.map(Into::into),
    });
}

fn started(number: u64, window: Option<WindowId>) -> Input {
    Input::ScratchpadStarted {
        name: "notes".into(),
        number,
        window,
        select: true,
    }
}

fn is_seen(desk: &Desk, window: WindowId) -> bool {
    let plan = desk.plan(desk.state.current_workspace());
    let placement = plan.placement(window);
    placement.is_some_and(|placement| placement.is_visible)
}

#[test]
fn a_scratchpad_starts_its_program_once_and_then_shows_and_hides_its_window() {
    let (mut desk, _) = desk_with_panel();
    give_program(&mut desk);
    let other = desk.open();
    let changes = show(&mut desk, Switch::Toggle);
    let start = Start {
        scratchpad: "notes".into(),
        number: 1,
    };
    assert_eq!(changes.start, Some(start));
    let window = desk.open();
    desk.apply(started(1, Some(window)));
    assert!(is_seen(&desk, window));
    assert!(desk.state.window(window).unwrap().is_floating);
    assert_eq!(desk.state.focused_window(), Some(window));

    for _ in 0..2 {
        assert_eq!(show(&mut desk, Switch::Toggle).start, None);
        assert!(!is_seen(&desk, window));
        assert_eq!(desk.state.focused_window(), Some(other));
        show(&mut desk, Switch::Toggle);
        assert_eq!(desk.state.focused_window(), Some(window));
    }
    desk.apply(Input::WindowClosed(window));
    assert_eq!(show(&mut desk, Switch::On).start.unwrap().number, 2);
}

#[test]
fn a_second_press_while_a_program_starts_only_hides_its_window() {
    let (mut desk, _) = desk_with_panel();
    give_program(&mut desk);
    let other = desk.open();
    show(&mut desk, Switch::Toggle);
    assert_eq!(show(&mut desk, Switch::Toggle).start, None);
    let window = desk.open_quietly();
    desk.apply(started(1, Some(window)));
    assert!(!is_seen(&desk, window));
    assert_eq!(desk.state.focused_window(), Some(other));
    show(&mut desk, Switch::Toggle);
    assert!(is_seen(&desk, window));
}

#[test]
fn a_window_that_arrives_after_its_start_is_an_ordinary_one() {
    let (mut desk, _) = desk_with_panel();
    give_program(&mut desk);
    show(&mut desk, Switch::On);
    desk.apply(started(1, None));
    let late = desk.open();
    let result = desk.try_apply(started(1, Some(late)));
    assert_eq!(result, Err(Refusal::StartIsOver));

    show(&mut desk, Switch::On);
    let result = desk.try_apply(started(1, Some(late)));
    assert_eq!(result, Err(Refusal::StartIsOver));
    assert_eq!(desk.state.window(late).unwrap().scratchpad, None);
    assert!(is_seen(&desk, late));
}

#[test]
fn a_tile_returns_from_a_scratchpad_to_its_place() {
    let (mut desk, _) = desk_with_panel();
    let window = desk.open();
    desk.open();
    desk.act(Action::FocusWindow(WindowRef::Id(window)));
    let before = desk.plan(desk.state.current_workspace());
    put(&mut desk, window, Some("notes"));
    assert!(!is_seen(&desk, window));
    desk.show(2);
    show(&mut desk, Switch::On);
    assert!(is_seen(&desk, window));
    assert_eq!(desk.home(window), 1);
    put(&mut desk, window, None);
    assert!(!is_seen(&desk, window));
    desk.act(Action::FocusWindow(WindowRef::Id(window)));
    assert_eq!(desk.current(), 1);
    assert_eq!(desk.plan(desk.state.current_workspace()), before);
}

#[test]
fn what_was_changed_in_a_scratchpad_stays_changed_outside() {
    let float = |desk: &mut Desk, window, switch| {
        desk.act(Action::Float {
            window: Some(window),
            command: FloatCommand::Set(switch),
        })
    };
    let (mut desk, _) = desk_with_panel();
    let windows = [desk.open(), desk.open()];
    for window in windows {
        float(&mut desk, window, Switch::Off);
        put(&mut desk, window, Some("notes"));
        show(&mut desk, Switch::On);
        assert!(desk.state.window(window).unwrap().is_floating);
        if window == windows[0] {
            float(&mut desk, window, Switch::On);
        }
        desk.set(window, WindowState::Fullscreen, Switch::On);
        put(&mut desk, window, None);
        assert_eq!(desk.rect(window), screen());
    }
    let is_floating = |window| desk.state.window(window).unwrap().is_floating;
    assert_eq!(windows.map(is_floating), [true, false]);
}

#[test]
fn a_pinned_window_goes_through_a_scratchpad_with_its_own_states() {
    let (mut desk, _) = desk_with_panel();
    let right = desk.plug("B");
    let window = desk.open_as(NewWindow {
        floating: Some(true),
        ..NewWindow::default()
    });
    desk.act(Action::Pin {
        window: None,
        to: Some(PinTo::Everywhere),
    });
    put(&mut desk, window, Some("notes"));
    desk.act(Action::ShowWorkspace(WorkspaceRef::On(OutputRef::Id(
        right,
    ))));
    assert!(!is_seen(&desk, window));
    show(&mut desk, Switch::On);
    assert!(is_seen(&desk, window));

    desk.set(window, WindowState::Fullscreen, Switch::On);
    desk.set(window, WindowState::Minimized, Switch::On);
    assert!(!is_seen(&desk, window));
    show(&mut desk, Switch::On);
    assert!(is_seen(&desk, window));
    show(&mut desk, Switch::Off);
    desk.act(Action::Pin {
        window: Some(window),
        to: None,
    });
    assert!(!is_seen(&desk, window));
    desk.act(Action::FocusWindow(WindowRef::Id(window)));
    assert_eq!(desk.state.active_output(), Some(right));
    assert_eq!(desk.state.focused_window(), Some(window));
    let plan = desk.plan(desk.state.current_workspace());
    assert_eq!(plan.fullscreen, Some(window));

    put(&mut desk, window, None);
    assert!(!is_seen(&desk, window));
    assert_eq!(desk.home(window), 1);
    desk.show(1);
    assert!(is_seen(&desk, window));
}

#[test]
fn a_scratchpad_is_hidden_when_its_workspace_vanishes() {
    let mut desk = Desk::default();
    desk.plug("A");
    let window = desk.open();
    desk.set(window, WindowState::Fullscreen, Switch::On);
    put(&mut desk, window, Some("notes"));
    desk.show(2);
    show(&mut desk, Switch::On);
    assert!(is_seen(&desk, window));
    desk.show(1);
    assert!(!is_seen(&desk, window));
    show(&mut desk, Switch::Toggle);
    assert!(is_seen(&desk, window));
    assert_eq!(desk.rect(window), screen());
}

#[test]
fn hiding_gives_the_focus_to_another_window_when_the_last_one_is_gone() {
    let (mut desk, _) = desk_with_panel();
    let first = desk.open();
    let last = desk.open();
    let window = desk.open();
    put(&mut desk, window, Some("notes"));
    assert_eq!(desk.state.focused_window(), Some(last));
    show(&mut desk, Switch::On);
    desk.apply(Input::WindowClosed(last));
    assert_eq!(desk.state.focused_window(), Some(window));
    show(&mut desk, Switch::Off);
    assert_eq!(desk.state.focused_window(), Some(first));
}

#[test]
fn a_scratchpad_has_one_window_and_keeps_the_size_it_got() {
    let (mut desk, _) = desk_with_panel();
    let windows = [desk.open(), desk.open()];
    put(&mut desk, windows[0], Some("notes"));
    let second = by_user(Action::PutInScratchpad {
        window: Some(windows[1]),
        name: Some("notes".into()),
    });
    let taken = Err(Refusal::ScratchpadTaken("notes".into()));
    assert_eq!(desk.try_apply(second), taken);

    show(&mut desk, Switch::On);
    let width = Change::To(Length::Pixels(500));
    desk.change(WindowCommand::Width(width));
    show(&mut desk, Switch::Off);
    desk.show(2);
    show(&mut desk, Switch::On);
    assert_eq!(desk.rect(windows[0]).width(), 500);
    desk.act(Action::SendToWorkspace {
        window: None,
        whole_group: false,
        workspace: number(1),
        follow: true,
    });
    assert!(is_seen(&desk, windows[0]));
}

#[test]
fn an_open_scratchpad_can_get_the_current_workspace_as_its_home() {
    let (mut desk, _) = desk_with_panel();
    let window = desk.open();
    put(&mut desk, window, Some("notes"));
    desk.show(2);
    show(&mut desk, Switch::On);
    desk.send(2, false);
    put(&mut desk, window, None);
    assert!(is_seen(&desk, window));
    desk.show(1);
    assert!(!is_seen(&desk, window));
}

#[test]
fn a_tile_whose_size_became_fixed_returns_from_a_scratchpad_as_a_tile() {
    let (mut desk, _) = desk_with_panel();
    let window = desk.open();
    let before = desk.rect(window);
    let size = Size {
        width: 300,
        height: 200,
    };
    let limits = Limits {
        min: size,
        max: size,
    };
    desk.apply(Input::WindowLimited { window, limits });
    put(&mut desk, window, Some("notes"));
    put(&mut desk, window, None);
    assert_eq!(desk.rect(window), before);
}

#[test]
fn a_started_scratchpad_opens_in_the_center_unless_it_has_a_spot() {
    let corner = Spot {
        x: Anchor::Start(0),
        y: Anchor::Start(0),
        size: None,
    };
    for (spot, is_centered) in [(None, true), (Some(corner), false)] {
        let (mut desk, usable) = desk_with_panel();
        give_program(&mut desk);
        let size = Some(Size {
            width: 600,
            height: 400,
        });
        let other = NewWindow {
            size,
            floating: Some(true),
            ..NewWindow::default()
        };
        desk.open_as(other.clone());
        show(&mut desk, Switch::On);
        let window = desk.open_as(NewWindow { spot, ..other });
        desk.apply(started(1, Some(window)));
        assert_eq!(desk.rect(window).center() == usable.center(), is_centered);

        let by = Point { x: 50, y: 30 };
        desk.act(Action::Float {
            window: Some(window),
            command: FloatCommand::MoveBy(by),
        });
        let moved = desk.rect(window);
        show(&mut desk, Switch::Off);
        show(&mut desk, Switch::On);
        assert_eq!(desk.rect(window), moved);
    }
}

/// The place that a window has while its scratchpad is open.
fn shown(desk: &mut Desk, window: WindowId) -> Rect {
    show(desk, Switch::On);
    assert!(is_seen(desk, window));
    desk.rect(window)
}

fn focus_output(desk: &mut Desk, output: OutputId) {
    let there = WorkspaceRef::On(OutputRef::Id(output));
    desk.act(Action::ShowWorkspace(there));
}

#[test]
fn a_scratchpad_without_a_window_and_a_program_cannot_be_shown() {
    let (mut desk, _) = desk_with_panel();
    let show = by_user(Action::ShowScratchpad {
        name: "notes".into(),
        switch: Switch::On,
    });
    let nothing = Err(Refusal::NothingToStart("notes".into()));
    assert_eq!(desk.try_apply(show), nothing);
}

#[test]
fn a_scratchpad_has_its_own_place_and_remembers_changes_for_each_output() {
    let (mut desk, usable) = desk_with_panel();
    let left = desk.state.active_output().unwrap();
    let right = desk.plug("B");
    let spot = Spot {
        x: Anchor::Center(0),
        y: Anchor::Start(0),
        size: Some((Length::Share(1_000_000), Length::Pixels(400))),
    };
    let settings = ScratchpadSettings {
        spot: Some(spot),
        ..ScratchpadSettings::default()
    };
    set_up(&mut desk, settings.clone());
    focus_output(&mut desk, left);
    let window = desk.open();
    put(&mut desk, window, Some("notes"));

    let first = shown(&mut desk, window);
    assert_eq!((first.width(), first.height()), (usable.width(), 400));
    assert_eq!(first.top(), usable.top());
    desk.change(WindowCommand::Height(Change::To(Length::Pixels(600))));
    let changed = desk.rect(window);
    assert_eq!(changed.height(), 600);

    focus_output(&mut desk, right);
    let other = shown(&mut desk, window);
    assert_eq!(other.height(), 400);
    focus_output(&mut desk, left);
    assert_eq!(shown(&mut desk, window), changed);

    desk.apply(Input::WindowClosed(window));
    let next = desk.open();
    put(&mut desk, next, Some("notes"));
    assert_eq!(shown(&mut desk, next), changed);

    let smaller = Spot {
        size: Some((Length::Pixels(300), Length::Pixels(200))),
        ..spot
    };
    set_up(
        &mut desk,
        ScratchpadSettings {
            spot: Some(smaller),
            ..settings
        },
    );
    show(&mut desk, Switch::Off);
    assert_eq!(shown(&mut desk, next).width(), 300);
}

#[test]
fn a_scratchpad_can_hide_when_another_window_gets_the_focus() {
    let (mut desk, _) = desk_with_panel();
    set_up(
        &mut desk,
        ScratchpadSettings {
            hides_without_focus: true,
            ..ScratchpadSettings::default()
        },
    );
    let tiles = [desk.open(), desk.open()];
    let window = desk.open();
    put(&mut desk, window, Some("notes"));
    shown(&mut desk, window);
    let dialog = desk.open_as(NewWindow {
        parent: Some(window),
        ..NewWindow::default()
    });
    assert!(is_seen(&desk, window));
    desk.apply(Input::WindowClosed(dialog));
    assert!(is_seen(&desk, window));

    desk.act(Action::FocusWindow(WindowRef::Id(tiles[0])));
    assert!(!is_seen(&desk, window));
    assert_eq!(desk.state.focused_window(), Some(tiles[0]));

    shown(&mut desk, window);
    desk.show(2);
    desk.show(1);
    assert!(!is_seen(&desk, window));
    assert_eq!(desk.state.focused_window(), Some(tiles[0]));
}

#[test]
fn a_scratchpad_can_be_on_every_workspace_while_it_is_open() {
    let mut desk = Desk::default();
    desk.plug("A");
    set_up(
        &mut desk,
        ScratchpadSettings {
            is_everywhere: true,
            ..ScratchpadSettings::default()
        },
    );
    let window = desk.open();
    desk.open();
    put(&mut desk, window, Some("notes"));
    desk.show(2);
    shown(&mut desk, window);
    for number in [1, 2, 3] {
        desk.show(number);
        assert!(is_seen(&desk, window), "workspace {number}");
    }
    show(&mut desk, Switch::Toggle);
    desk.show(1);
    assert!(!is_seen(&desk, window));

    shown(&mut desk, window);
    put(&mut desk, window, None);
    assert_eq!(desk.state.window(window).unwrap().pin, None);
    desk.show(2);
    assert!(!is_seen(&desk, window));
}

#[test]
fn only_one_scratchpad_of_a_group_is_open() {
    let (mut desk, _) = desk_with_panel();
    set_up(
        &mut desk,
        ScratchpadSettings {
            has_program: true,
            group: Some("tools".into()),
            ..ScratchpadSettings::default()
        },
    );
    let tile = desk.open();
    let [notes, music] = [desk.open(), desk.open()];
    put(&mut desk, notes, Some("notes"));
    put(&mut desk, music, Some("music"));
    shown(&mut desk, notes);
    desk.act(Action::ShowScratchpad {
        name: "music".into(),
        switch: Switch::On,
    });
    assert_eq!([notes, music].map(|id| is_seen(&desk, id)), [false, true]);
    assert_eq!(desk.state.focused_window(), Some(music));
    shown(&mut desk, notes);
    assert!(!is_seen(&desk, music));
    show(&mut desk, Switch::Off);
    assert_eq!(desk.state.focused_window(), Some(tile));

    desk.apply(Input::WindowClosed(notes));
    let number = show(&mut desk, Switch::On).start.unwrap().number;
    desk.act(Action::ShowScratchpad {
        name: "music".into(),
        switch: Switch::On,
    });
    let late = desk.open();
    desk.apply(started(number, Some(late)));
    assert_eq!([late, music].map(|id| is_seen(&desk, id)), [false, true]);
}

#[test]
fn a_scratchpad_on_every_workspace_can_hide_when_its_workspace_vanishes() {
    let mut desk = Desk::default();
    desk.plug("A");
    set_up(
        &mut desk,
        ScratchpadSettings {
            hides_without_focus: true,
            is_everywhere: true,
            ..ScratchpadSettings::default()
        },
    );
    let window = desk.open();
    let tile = desk.open();
    put(&mut desk, window, Some("notes"));
    desk.show(2);
    shown(&mut desk, window);
    desk.act(Action::FocusWindow(WindowRef::Id(tile)));
    assert_eq!(desk.state.focused_window(), Some(tile));
    assert!(!is_seen(&desk, window));
}
