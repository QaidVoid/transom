use super::*;
use crate::{
    Action, Change, Changes, Direction, Gaps, Input, LayoutKind, NewWindow, OutputId, OutputRef,
    Refusal, Settings, Step, Switch, WindowCommand, WindowRef, WindowState, WorkspaceRef,
    snap::Part,
    state::tests::{Desk, focus, number, settings},
};

impl Desk {
    fn open_floating(&mut self, width: i32, height: i32) -> WindowId {
        self.open_as(NewWindow {
            size: Some(Size { width, height }),
            floating: Some(true),
            ..NewWindow::default()
        })
    }

    fn open_dialog(&mut self, parent: WindowId) -> WindowId {
        self.open_as(NewWindow {
            parent: Some(parent),
            size: Some(SMALL),
            ..NewWindow::default()
        })
    }

    fn float(&mut self, window: WindowId, command: FloatCommand) -> Changes {
        self.act(Action::Float {
            window: Some(window),
            command,
        })
    }

    fn resize_output(&mut self, output: OutputId, width: i32, height: i32) {
        let area = Rect::new(0, 0, width, height);
        self.apply(Input::OutputChanged {
            output,
            area,
            usable: area,
        });
    }

    fn own(&mut self, window: WindowId, parent: Option<WindowId>) -> Result<Changes, Refusal> {
        self.try_apply(Input::WindowOwned {
            window,
            parent,
            is_modal: false,
        })
    }

    fn is_floating(&self, window: WindowId) -> bool {
        self.state.window(window).unwrap().is_floating
    }

    /// The windows of the current workspace from the lowest to the highest.
    fn order(&self) -> Vec<WindowId> {
        let plan = self.plan(self.state.current_workspace());
        plan.placements.iter().map(|other| other.window).collect()
    }
}

fn app(name: &str) -> NewWindow {
    NewWindow {
        app: Some(name.to_owned()),
        size: Some(SMALL),
        floating: Some(true),
        ..NewWindow::default()
    }
}

fn app_on(output: OutputId) -> NewWindow {
    NewWindow {
        workspace: WorkspaceRef::On(OutputRef::Id(output)),
        ..app("mail")
    }
}

fn desk_with(floating: FloatingSettings) -> (Desk, OutputId) {
    let (mut desk, output) = desk();
    desk.apply(Input::Configured(Settings {
        floating,
        ..settings(&[1, 2])
    }));
    (desk, output)
}

const SMALL: Size = Size {
    width: 300,
    height: 200,
};

fn desk() -> (Desk, OutputId) {
    let mut desk = Desk::with_fixed(&[1, 2]);
    let output = desk.plug("A");
    (desk, output)
}

#[test]
fn a_window_stays_in_its_corner_when_the_output_changes() {
    let (mut desk, output) = desk();
    let window = desk.open_floating(400, 300);
    assert_eq!(desk.rect(window), Rect::new(760, 390, 400, 300));
    desk.resize_output(output, 2560, 1440);
    assert_eq!(desk.rect(window), Rect::new(1080, 570, 400, 300));

    let by = Point { x: 1070, y: 560 };
    desk.float(window, FloatCommand::MoveBy(by));
    assert_eq!(desk.rect(window), Rect::new(2150, 1130, 400, 300));
    desk.resize_output(output, 1280, 720);
    assert_eq!(desk.rect(window), Rect::new(870, 410, 400, 300));
}

#[test]
fn a_window_that_is_larger_than_its_output_stays_in_reach_and_returns() {
    let (mut desk, output) = desk();
    let window = desk.open_as(NewWindow {
        floating: Some(true),
        spot: Some(Spot {
            x: Anchor::Start(1500),
            y: Anchor::Start(900),
            size: Some((Length::Pixels(400), Length::Pixels(30))),
        }),
        ..NewWindow::default()
    });
    let before = desk.rect(window);
    for (width, height) in [(800, 600), (300, 10), (20, 2000)] {
        desk.resize_output(output, width, height);
        let area = Rect::new(0, 0, width, height);
        let reach = i64::from(width.min(48)) * i64::from(height.min(24));
        assert!(desk.rect(window).common(area) >= reach, "{width} {height}");
    }
    desk.resize_output(output, 1920, 1080);
    assert_eq!(desk.rect(window), before);

    let far = i32::MAX;
    for (x, y) in [(far, far), (-far, 0), (0, -far), (i32::MIN, i32::MIN)] {
        desk.float(window, FloatCommand::MoveBy(Point { x, y }));
        assert!(desk.rect(window).common(Rect::new(0, 0, 1920, 1080)) >= 48 * 24);
    }
}

#[test]
fn a_size_that_is_a_share_follows_the_output() {
    let (mut desk, output) = desk();
    let window = desk.open_floating(400, 300);
    let half = Change::To(Length::Share(500_000));
    desk.change(WindowCommand::Width(half));
    assert_eq!(desk.rect(window), Rect::new(480, 390, 960, 300));
    desk.resize_output(output, 1000, 1080);
    assert_eq!(desk.rect(window), Rect::new(250, 390, 500, 300));
}

#[test]
fn a_window_that_floats_for_a_while_gets_both_places_back() {
    let (mut desk, _) = desk();
    let windows = [desk.open(), desk.open(), desk.open()];
    desk.act(focus(Step::Toward(Direction::Left)));
    desk.change(WindowCommand::CycleWidth { forward: true });
    let tiled = desk.rect(windows[1]);

    desk.float(windows[1], FloatCommand::Set(Switch::Toggle));
    assert_eq!(desk.rect(windows[2]).left(), desk.rect(windows[0]).right());
    desk.apply(Input::WindowSized {
        window: windows[1],
        size: SMALL,
    });
    desk.float(windows[1], FloatCommand::MoveBy(Point { x: 123, y: 45 }));
    let floating = desk.rect(windows[1]);
    assert_eq!((floating.width(), floating.height()), (300, 200));

    desk.float(windows[1], FloatCommand::Set(Switch::Toggle));
    assert_eq!(desk.rect(windows[1]), tiled);
    desk.apply(Input::WindowSized {
        window: windows[1],
        size: Size {
            width: tiled.width(),
            height: tiled.height(),
        },
    });
    desk.float(windows[1], FloatCommand::Set(Switch::On));
    assert_eq!(desk.rect(windows[1]), floating);
}

#[test]
fn a_client_that_rounds_its_size_does_not_make_the_window_drift() {
    let (mut desk, _) = desk();
    let window = desk.open_floating(400, 300);
    let right = desk.rect(window).right();
    for by in [-7, -13, 5, -1, 16] {
        desk.float(
            window,
            FloatCommand::ResizeBy {
                x: Grip::Start,
                y: Grip::None,
                by: Point { x: by, y: 9 },
            },
        );
        let asked = desk.rect(window);
        let size = Size {
            width: asked.width() / 10 * 10,
            height: 300,
        };
        desk.apply(Input::WindowSized { window, size });
        let plan = desk.plan(desk.state.current_workspace());
        let covered = desk.state.covered(plan.placement(window).unwrap(), size);
        assert_eq!((covered.width(), covered.right()), (size.width, right));
        assert_eq!(desk.rect(window), asked);
    }
    assert_eq!(desk.rect(window), Rect::new(760, 390, 400, 300));
}

#[test]
fn an_edge_stops_where_the_program_accepts_no_other_size() {
    let (mut desk, _) = desk();
    let window = desk.open_floating(400, 300);
    let size = |width, height| Size { width, height };
    desk.apply(Input::WindowLimited {
        window,
        limits: Limits {
            min: size(200, 0),
            max: size(500, 0),
        },
    });
    let mut drag = |x| {
        let by = Point { x, y: 0 };
        let (x, y) = (Grip::Start, Grip::None);
        desk.float(window, FloatCommand::ResizeBy { x, y, by });
        let rect = desk.rect(window);
        (rect.left(), rect.right())
    };
    assert_eq!(drag(5000), (960, 1160));
    assert_eq!(drag(-5000), (660, 1160));
}

#[test]
fn windows_float_by_themselves_when_tiling_makes_no_sense() {
    let (mut desk, _) = desk();
    let limits = Limits {
        min: SMALL,
        max: SMALL,
    };
    let fixed = NewWindow {
        limits,
        ..NewWindow::default()
    };
    let splash = desk.open_as(fixed.clone());
    let tiled = desk.open_as(NewWindow {
        floating: Some(false),
        ..fixed
    });
    let main = desk.open();
    let dialog = desk.open_dialog(main);
    let floating = [splash, tiled, main, dialog].map(|window| desk.is_floating(window));
    assert_eq!(floating, [true, false, false, true]);
    assert_eq!(desk.rect(splash).width(), 300);
}

#[test]
fn a_floating_workspace_places_windows_beside_each_other() {
    let (mut desk, _) = desk();
    let workspace = desk.state.current_workspace();
    let tiled = [desk.open(), desk.open()];
    let before = desk.plan(workspace);
    desk.act(Action::SetLayout {
        workspace: number(1),
        layout: LayoutKind::Floating,
    });
    for window in tiled {
        assert!(desk.is_floating(window));
        desk.apply(Input::WindowSized {
            window,
            size: SMALL,
        });
    }
    let windows: Vec<_> = (0..10).map(|_| desk.open_floating(300, 200)).collect();
    for (index, window) in windows.iter().enumerate() {
        let rect = desk.rect(*window);
        assert!(Rect::new(0, 0, 1920, 1080).common(rect) == 300 * 200);
        for other in tiled.iter().chain(&windows[index + 1..]) {
            assert!(!rect.overlaps(desk.rect(*other)));
        }
    }

    for window in windows {
        desk.apply(Input::WindowClosed(window));
    }
    desk.act(Action::SetLayout {
        workspace: number(1),
        layout: LayoutKind::Scroller,
    });
    assert_eq!(desk.plan(workspace), before);
}

#[test]
fn large_windows_do_not_hide_each_other_exactly() {
    let (mut desk, _) = desk();
    let windows: Vec<_> = (0..5).map(|_| desk.open_floating(1800, 1000)).collect();
    let mut corners: Vec<_> = windows
        .iter()
        .map(|window| (desk.rect(*window).left(), desk.rect(*window).top()))
        .collect();
    corners.sort_unstable();
    corners.dedup();
    assert_eq!(corners.len(), 5);
}

#[test]
fn a_dialog_opens_where_its_parent_is_and_above_it() {
    let (mut desk, _) = desk();
    let parent = desk.open_floating(600, 400);
    desk.float(parent, FloatCommand::MoveBy(Point { x: -300, y: 100 }));
    let other = desk.open_floating(500, 500);
    desk.show(2);
    let elsewhere = NewWindow {
        workspace: number(2),
        parent: Some(parent),
        size: Some(SMALL),
        ..NewWindow::default()
    };
    let dialog = desk.open_as(elsewhere);
    assert_eq!(desk.home(dialog), 1);
    assert_eq!(desk.rect(dialog).center(), desk.rect(parent).center());

    desk.show(1);
    assert_eq!(desk.order(), [parent, dialog, other]);
    desk.float(other, FloatCommand::Lower);
    assert_eq!(desk.order(), [other, parent, dialog]);
    desk.float(dialog, FloatCommand::Lower);
    assert_eq!(desk.order(), [parent, dialog, other]);
    desk.float(dialog, FloatCommand::Raise);
    assert_eq!(desk.order(), [other, parent, dialog]);
}

#[test]
fn a_dialog_goes_where_its_parent_goes_and_takes_it_along() {
    let (mut desk, _) = desk();
    let parent = desk.open();
    let dialog = desk.open_dialog(parent);
    let nested = desk.open_dialog(dialog);
    let homes = |desk: &Desk| [parent, dialog, nested].map(|window| desk.home(window));
    desk.act(Action::SendToWorkspace {
        window: Some(parent),
        whole_group: true,
        workspace: number(2),
        follow: false,
    });
    assert_eq!(homes(&desk), [2; 3]);
    desk.act(Action::SendToWorkspace {
        window: Some(dialog),
        whole_group: false,
        workspace: number(1),
        follow: false,
    });
    assert_eq!(homes(&desk), [1; 3]);
    assert_eq!(desk.order(), [parent, dialog, nested]);
}

#[test]
fn a_dialog_is_seen_only_with_its_parent() {
    let (mut desk, _) = desk();
    let parent = desk.open();
    let dialog = desk.open_dialog(parent);
    desk.act(Action::SetLayout {
        workspace: number(1),
        layout: LayoutKind::Monocle,
    });
    assert!(desk.is_visible(parent) && desk.is_visible(dialog));
    let other = desk.open();
    assert!(!desk.is_visible(parent) && !desk.is_visible(dialog));

    desk.apply(Input::WindowClosed(other));
    assert_eq!(desk.state.focused_window(), Some(dialog));
    assert!(desk.is_visible(parent) && desk.is_visible(dialog));
    desk.apply(Input::WindowClosed(dialog));
    assert_eq!(desk.state.focused_window(), Some(parent));
}

#[test]
fn a_parent_that_is_named_late_gathers_its_dialog() {
    let (mut desk, _) = desk();
    let parent = desk.open_on(number(2));
    let window = desk.open();
    let nested = desk.open_dialog(window);
    desk.own(window, Some(parent)).unwrap();
    assert_eq!([window, nested].map(|window| desk.home(window)), [2, 2]);
    assert!(desk.is_floating(window));

    let next = desk.open();
    desk.own(window, Some(next)).unwrap();
    assert_eq!([window, nested].map(|window| desk.home(window)), [1, 1]);

    let before = desk.rect(window);
    desk.own(window, None).unwrap();
    assert_eq!((desk.home(window), desk.rect(window)), (1, before));
    assert!(desk.is_floating(window));
}

#[test]
fn a_dialog_outlives_the_window_it_belongs_to() {
    let (mut desk, _) = desk();
    let main = desk.open();
    let dialog = desk.open_dialog(main);
    let nested = desk.open_dialog(dialog);
    let before = desk.rect(nested);

    desk.apply(Input::WindowClosed(dialog));
    assert_eq!(desk.state.window(nested).unwrap().parent, Some(main));
    desk.apply(Input::WindowClosed(main));
    assert_eq!(desk.state.window(nested).unwrap().parent, None);
    assert!(desk.is_floating(nested) && desk.is_visible(nested));
    assert_eq!(desk.rect(nested), before);
}

#[test]
fn windows_cannot_belong_to_each_other_in_a_circle_or_without_end() {
    let (mut desk, _) = desk();
    let first = desk.open();
    let second = desk.open_dialog(first);
    let third = desk.open_dialog(second);
    for (window, parent) in [(first, first), (first, second), (first, third)] {
        assert_eq!(desk.own(window, Some(parent)), Err(Refusal::OwnParent));
    }

    let mut top = first;
    let refused = (0..200).find_map(|_| {
        let above = desk.open();
        let result = desk.own(top, Some(above));
        top = above;
        result.err()
    });
    assert_eq!(refused, Some(Refusal::NestedTooDeep));
    let mut last = third;
    for _ in 0..200 {
        last = desk.open_dialog(last);
    }
}

#[test]
fn the_focus_goes_between_floating_windows_and_to_the_tiles() {
    let (mut desk, _) = desk();
    let tiled = desk.open();
    let left = desk.open_floating(400, 300);
    let right = desk.open_floating(400, 300);
    desk.float(left, FloatCommand::MoveBy(Point { x: -100, y: 0 }));
    desk.float(right, FloatCommand::Place(Spot::default()));
    let mut after = |action| {
        desk.act(action);
        desk.state.focused_window().unwrap()
    };
    let toward = |direction| focus(Step::Toward(direction));
    assert_eq!(after(toward(Direction::Left)), left);
    assert_eq!(after(toward(Direction::Left)), left);
    assert_eq!(after(toward(Direction::Right)), right);
    assert_eq!(after(Action::FocusOtherLayer), tiled);
    assert_eq!(after(Action::FocusOtherLayer), right);
}

#[test]
fn a_dialog_that_somebody_tiles_goes_beside_the_window_used_last() {
    let (mut desk, _) = desk();
    let first = desk.open();
    let last = desk.open();
    desk.act(focus(Step::First));
    let dialog = desk.open_dialog(first);
    desk.float(dialog, FloatCommand::Set(Switch::Off));
    let left = |window| desk.rect(window).left();
    assert!(left(first) < left(dialog) && left(dialog) < left(last));
}

#[test]
fn a_dialog_is_seen_when_there_is_no_space_for_its_parent() {
    let (mut desk, output) = desk();
    let parent = desk.open();
    let dialog = desk.open_dialog(parent);
    let area = Rect::new(0, 0, 300, 20);
    desk.apply(Input::OutputChanged {
        output,
        area,
        usable: area,
    });
    desk.apply(Input::Configured(Settings {
        gaps: Gaps {
            outer: 10,
            ..Gaps::default()
        },
        ..Settings::default()
    }));
    let plan = desk.plan(desk.state.current_workspace());
    assert_eq!(plan.placement(parent), None);
    assert!(desk.is_visible(dialog));
}

#[test]
fn a_tiled_dialog_that_the_layout_hides_stays_hidden_above_its_fullscreen_parent() {
    let mut desk = Desk::default();
    desk.plug("A");
    let parent = desk.open();
    let dialogs = [desk.open_dialog(parent), desk.open_dialog(parent)];
    for dialog in dialogs {
        desk.float(dialog, FloatCommand::Set(Switch::Off));
    }
    desk.act(Action::SetLayout {
        workspace: WorkspaceRef::Current,
        layout: LayoutKind::Monocle,
    });
    desk.act(Action::FocusWindow(WindowRef::Id(parent)));
    let seen = |desk: &Desk| [parent, dialogs[0], dialogs[1]].map(|id| desk.is_visible(id));
    assert_eq!(seen(&desk), [true, false, false]);
    desk.set(parent, WindowState::Fullscreen, Switch::On);
    assert_eq!(seen(&desk), [true, false, false]);
}

fn spaced_desk() -> (Desk, OutputId) {
    let (mut desk, output) = desk();
    let mut settings = settings(&[1, 2]);
    (settings.gaps.inner, settings.gaps.outer) = (8, 8);
    desk.apply(Input::Configured(settings));
    (desk, output)
}

/// Moves the lower right corner of a window and then all of it.
fn put(desk: &mut Desk, window: WindowId, grow: (i32, i32), by: (i32, i32)) -> Rect {
    desk.float(
        window,
        FloatCommand::ResizeBy {
            x: Grip::End,
            y: Grip::End,
            by: Point {
                x: grow.0,
                y: grow.1,
            },
        },
    );
    desk.float(window, FloatCommand::MoveBy(Point { x: by.0, y: by.1 }));
    desk.rect(window)
}

#[test]
fn a_window_returns_to_its_size_and_place_on_each_output() {
    let (mut desk, left) = desk();
    let right = desk.plug("B");
    let mut rects = Vec::new();
    for (output, grow, by) in [(left, (90, 60), (400, 90)), (right, (-50, 20), (-300, -70))] {
        let window = desk.open_as(app_on(output));
        rects.push((output, put(&mut desk, window, grow, by)));
        desk.apply(Input::WindowClosed(window));
    }
    assert_ne!(rects[0].1, rects[1].1);
    for (output, rect) in rects {
        let other = desk.open_as(NewWindow {
            app: Some("other".into()),
            ..app_on(output)
        });
        assert_ne!(desk.rect(other), rect);
        let window = desk.open_as(app_on(output));
        assert_eq!(desk.rect(window), rect);
    }
}

#[test]
fn a_window_that_returns_is_inside_an_output_that_became_smaller() {
    let (mut desk, output) = desk();
    let window = desk.open_as(app("mail"));
    put(&mut desk, window, (900, 500), (1500, 800));
    desk.apply(Input::WindowClosed(window));
    desk.resize_output(output, 1000, 600);
    let window = desk.open_as(app("mail"));
    assert_eq!(desk.rect(window), Rect::new(0, 0, 1000, 600));
}

#[test]
fn a_place_of_another_size_still_counts() {
    let (mut desk, _) = desk();
    let window = desk.open_as(app("mail"));
    let rect = put(&mut desk, window, (0, 0), (-500, 200));
    desk.apply(Input::WindowClosed(window));
    let window = desk.open_as(NewWindow {
        size: Some(Size {
            width: 500,
            height: 100,
        }),
        ..app("mail")
    });
    assert_eq!(desk.rect(window).size().width, 500);
    assert_eq!(desk.rect(window).left(), rect.left());
}

#[test]
fn a_window_that_returns_does_not_hide_another_one_of_its_program() {
    let (mut desk, _) = desk();
    let window = desk.open_as(app("mail"));
    let rect = put(&mut desk, window, (40, 40), (300, 100));
    desk.apply(Input::WindowClosed(window));
    let rects = [(); 3].map(|()| {
        let window = desk.open_as(app("mail"));
        desk.rect(window)
    });
    assert_eq!(rects[0], rect);
    for (rect, other) in [(0, 1), (0, 2), (1, 2)] {
        assert_ne!(rects[rect], rects[other]);
        assert_eq!(rects[rect].size(), rects[other].size());
    }
}

#[test]
fn only_a_place_that_the_user_chose_is_remembered() {
    let (mut desk, _) = desk();
    let blocker = desk.open_as(app("other"));
    let window = desk.open_as(app("mail"));
    let beside = desk.rect(window);
    desk.apply(Input::WindowClosed(window));
    desk.apply(Input::WindowClosed(blocker));
    let window = desk.open_as(app("mail"));
    assert_ne!(desk.rect(window), beside);
    assert_eq!(desk.rect(window).center(), Point { x: 960, y: 540 });

    let rect = put(&mut desk, window, (40, 40), (300, 100));
    let dialog = desk.open_as(NewWindow {
        parent: Some(window),
        ..app("mail")
    });
    put(&mut desk, dialog, (0, 0), (-600, 0));
    desk.apply(Input::WindowClosed(window));
    desk.apply(Input::WindowClosed(dialog));
    let window = desk.open_as(app("mail"));
    assert_eq!(desk.rect(window), rect);
}

#[test]
fn a_rule_wins_over_the_place_that_is_remembered() {
    let (mut desk, _) = desk();
    let window = desk.open_as(app("mail"));
    let rect = put(&mut desk, window, (100, 100), (300, 100));
    desk.apply(Input::WindowClosed(window));

    let corner = Spot {
        x: Anchor::End(10),
        y: Anchor::End(10),
        size: None,
    };
    let window = desk.open_as(NewWindow {
        spot: Some(corner),
        ..app("mail")
    });
    let found = desk.rect(window);
    assert_eq!((found.right(), found.bottom()), (1910, 1070));
    assert_eq!(found.size(), rect.size());
    desk.apply(Input::WindowClosed(window));

    let window = desk.open_as(NewWindow {
        lengths: [Some(Length::Pixels(600)), None],
        ..app("mail")
    });
    let found = desk.rect(window);
    assert_eq!((found.width(), found.height()), (600, rect.height()));
    assert_eq!(found.top(), rect.top());
}

#[test]
fn windows_with_a_size_from_a_rule_do_not_cover_each_other() {
    let (mut desk, _) = desk();
    let sized = NewWindow {
        size: None,
        lengths: [Some(Length::Pixels(500)), Some(Length::Pixels(400))],
        ..app("mail")
    };
    let rects = [(); 3].map(|()| {
        let window = desk.open_as(sized.clone());
        desk.rect(window)
    });
    for (index, rect) in rects.iter().enumerate() {
        assert_eq!((rect.width(), rect.height()), (500, 400));
        assert!(
            rects[index + 1..]
                .iter()
                .all(|other| !rect.overlaps(*other))
        );
    }
}

#[test]
fn nothing_is_remembered_when_the_user_does_not_want_that() {
    let (mut desk, _) = desk_with(FloatingSettings {
        remember: false,
        ..FloatingSettings::default()
    });
    let window = desk.open_as(app("mail"));
    let rect = desk.rect(window);
    put(&mut desk, window, (100, 100), (300, 100));
    desk.apply(Input::WindowClosed(window));
    let window = desk.open_as(app("mail"));
    assert_eq!(desk.rect(window), rect);
}

#[test]
fn windows_open_around_the_pointer_when_the_user_wants_that() {
    let (mut desk, _) = desk_with(FloatingSettings {
        place: FloatingPlace::Pointer,
        ..FloatingSettings::default()
    });
    let mut open_at = |x, y| {
        let window = desk.open_as(NewWindow {
            pointer: Some(Point { x, y }),
            ..app("mail")
        });
        desk.rect(window)
    };
    assert_eq!(open_at(500, 700).center(), Point { x: 500, y: 700 });
    assert_eq!(open_at(1900, 5), Rect::new(1620, 0, 300, 200));
    assert_eq!(open_at(4000, 500).center(), Point { x: 960, y: 540 });
}

#[test]
fn windows_open_in_the_center_when_the_user_wants_that() {
    let (mut desk, _) = desk_with(FloatingSettings {
        place: FloatingPlace::Center,
        ..FloatingSettings::default()
    });
    let first = desk.open_as(app("mail"));
    let second = desk.open_as(app("other"));
    assert_eq!(desk.rect(first).center(), Point { x: 960, y: 540 });
    assert!(desk.rect(second).overlaps(desk.rect(first)));
    assert_ne!(desk.rect(second), desk.rect(first));
}

#[test]
fn a_window_comes_to_the_front_when_the_user_wants_that() {
    for (raise, by_click, by_key) in [
        (Raise::Never, false, false),
        (Raise::OnClick, true, false),
        (Raise::OnFocus, true, true),
    ] {
        let (mut desk, output) = desk_with(FloatingSettings {
            raise,
            ..FloatingSettings::default()
        });
        let lower = desk.open_as(app("mail"));
        let upper = desk.open_as(app("other"));
        desk.act(Action::FocusWindow(WindowRef::Id(lower)));
        assert_eq!(desk.order().last() == Some(&lower), by_key, "{raise:?}");
        desk.float(upper, FloatCommand::Raise);
        desk.apply(Input::Pointer {
            output,
            window: Some(lower),
            is_pressed: true,
        });
        assert_eq!(desk.order().last() == Some(&lower), by_click, "{raise:?}");
    }
}

#[test]
fn a_dialog_does_not_change_where_its_program_opens() {
    let (mut desk, _) = desk();
    let window = desk.open_as(app("mail"));
    let rect = put(&mut desk, window, (40, 40), (300, 100));
    desk.apply(Input::WindowClosed(window));
    let window = desk.open_as(app("mail"));
    let dialog = desk.open_as(NewWindow {
        parent: Some(window),
        ..app("mail")
    });
    put(&mut desk, dialog, (0, 0), (-600, 0));
    desk.apply(Input::WindowClosed(dialog));
    desk.apply(Input::WindowClosed(window));
    let window = desk.open_as(app("mail"));
    assert_eq!(desk.rect(window), rect);
}

#[test]
fn a_part_can_be_taken_and_left_by_the_same_command() {
    let (mut desk, output) = spaced_desk();
    let window = desk.open_as(app("mail"));
    let rect = put(&mut desk, window, (100, 50), (300, 100));
    desk.float(window, FloatCommand::Snap(Part::Right));
    let right = desk.rect(window);
    desk.float(window, FloatCommand::Snap(Part::Left));
    let left = desk.rect(window);
    assert_eq!(left.size(), right.size());
    assert_eq!((left.left(), right.right()), (8, 1912));
    assert_eq!(left.right() + 8, right.left());

    desk.resize_output(output, 1000, 600);
    assert_eq!(desk.rect(window), Rect::new(8, 8, 488, 584));
    desk.resize_output(output, 1920, 1080);
    desk.float(window, FloatCommand::Snap(Part::Left));
    assert_eq!(desk.rect(window), rect);
}

#[test]
fn a_window_that_is_moved_out_of_a_part_gets_its_earlier_size() {
    let (mut desk, _) = spaced_desk();
    let window = desk.open_as(app("mail"));
    let size = put(&mut desk, window, (100, 50), (300, 100)).size();
    desk.float(window, FloatCommand::Snap(Part::UpperLeft));
    desk.apply(Input::WindowSized {
        window,
        size: desk.rect(window).size(),
    });
    desk.float(window, FloatCommand::MoveBy(Point { x: 100, y: 20 }));
    let rect = desk.rect(window);
    assert_eq!((rect.left(), rect.top(), rect.size()), (108, 28, size));
}

#[test]
fn a_window_that_refuses_the_size_of_a_part_stays_at_the_outer_edge() {
    let (mut desk, _) = spaced_desk();
    let window = desk.open_as(NewWindow {
        limits: Limits {
            min: Size::default(),
            max: SMALL,
        },
        ..app("mail")
    });
    desk.float(window, FloatCommand::Snap(Part::LowerRight));
    let rect = desk.rect(window);
    assert_eq!((rect.right(), rect.bottom()), (1912, 1072));
    assert_eq!(rect.size(), SMALL);
}

#[test]
fn a_window_goes_from_edge_to_edge_and_no_further() {
    let (mut desk, _) = spaced_desk();
    let other = desk.open_as(app("other"));
    let window = desk.open_as(app("mail"));
    let start = |x, y| {
        FloatCommand::Place(Spot {
            x: Anchor::Start(x),
            y: Anchor::Start(y),
            size: None,
        })
    };
    desk.float(other, start(1000, 400));
    desk.float(window, start(100, 450));
    let mut stops = Vec::new();
    for _ in 0..5 {
        desk.float(window, FloatCommand::Push(Direction::Right));
        stops.push(desk.rect(window).right());
    }
    assert_eq!(stops, [992, 1300, 1912, 1912, 1912]);

    desk.float(window, start(100, 450));
    desk.float(window, FloatCommand::StretchToEdge(Direction::Right));
    desk.float(window, FloatCommand::StretchToEdge(Direction::Down));
    assert_eq!(desk.rect(window), Rect::new(100, 450, 892, 622));
}

#[test]
fn a_window_in_a_half_changes_from_what_one_sees() {
    let (mut desk, _) = spaced_desk();
    let window = desk.open_as(app("mail"));
    desk.float(window, FloatCommand::Snap(Part::Right));
    let half = desk.rect(window);
    desk.apply(Input::WindowSized {
        window,
        size: half.size(),
    });
    desk.change(WindowCommand::Width(Change::By(Length::Pixels(-100))));
    let rect = desk.rect(window);
    assert_eq!(
        (rect.width(), rect.height()),
        (half.width() - 100, half.height())
    );
    assert_eq!(rect.right(), half.right());
}

#[test]
fn a_window_that_is_centered_or_leaves_its_half_has_the_size_that_its_program_likes() {
    let (mut desk, _) = spaced_desk();
    let window = desk.open_as(app("mail"));
    for center in [true, false] {
        desk.float(window, FloatCommand::Snap(Part::Left));
        desk.apply(Input::WindowSized {
            window,
            size: desk.rect(window).size(),
        });
        if center {
            desk.change(WindowCommand::Center);
        } else {
            desk.float(window, FloatCommand::Snap(Part::Left));
        }
        assert_eq!(desk.rect(window).center(), Point { x: 960, y: 540 });
        assert_eq!(desk.rect(window).size(), SMALL);
    }
}

#[test]
fn a_maximized_window_does_not_stop_the_one_above_it() {
    let (mut desk, _) = spaced_desk();
    let large = desk.open_as(app("other"));
    desk.set(large, WindowState::Maximized, Switch::On);
    let window = desk.open_as(app("mail"));
    for _ in 0..3 {
        desk.float(window, FloatCommand::Push(Direction::Left));
    }
    assert_eq!(desk.rect(window).left(), 8);
}
