use super::*;
use crate::{
    Action, FloatCommand, FloatingSettings, LayoutKind, Limits, NewOutput, NewWindow,
    OutputIdentity, Settings, Size, Switch, WindowRef, WindowState, WorkspaceRef,
    input::Input,
    state::tests::{Desk, number, settings},
};

const SMALL: Size = Size {
    width: 300,
    height: 200,
};

fn at(x: i32, y: i32) -> Point {
    Point { x, y }
}

/// Two outputs of 1920 by 1080 beside each other, of which the left one is
/// active.
fn two_outputs(layout: LayoutKind) -> (Desk, [OutputId; 2]) {
    let mut desk = Desk::with_fixed(&[]);
    let outputs = [("A", 0), ("B", 1920)].map(|(name, left)| {
        let changes = desk.apply(Input::OutputAdded(NewOutput {
            identity: OutputIdentity(name.into()),
            other_names: Vec::new(),
            area: Rect::new(left, 0, 1920, 1080),
            is_virtual: false,
        }));
        changes.new_output.unwrap()
    });
    for output in outputs {
        desk.act(Action::SetLayout {
            workspace: WorkspaceRef::On(crate::OutputRef::Id(output)),
            layout,
        });
    }
    (desk, outputs)
}

impl Desk {
    fn take(&mut self, window: WindowId, kind: DragKind, at: Point) {
        self.apply(Input::DragStarted { window, kind, at });
    }

    fn drag(&mut self, window: WindowId, kind: DragKind, from: Point, to: Point) {
        self.take(window, kind, from);
        self.apply(Input::DragMoved(to));
        self.apply(Input::DragEnded);
    }

    fn float_at(&mut self, x: i32, y: i32) -> WindowId {
        let window = self.open_as(NewWindow {
            floating: Some(true),
            size: Some(SMALL),
            ..NewWindow::default()
        });
        let spot = Spot {
            x: crate::Anchor::Start(x),
            y: crate::Anchor::Start(y),
            size: None,
        };
        self.act(Action::Float {
            window: Some(window),
            command: FloatCommand::Place(spot),
        });
        window
    }

    fn shown_on(&self, output: OutputId) -> WorkspaceId {
        self.state.output(output).unwrap().shown().unwrap()
    }

    fn at(&self, window: WindowId) -> WorkspaceId {
        self.state.window(window).unwrap().at
    }

    /// The tiles of a workspace with their left and upper edges.
    fn tiles(&self, id: WorkspaceId) -> Vec<(WindowId, i32, i32)> {
        let mut tiles: Vec<_> = self.plan(id).placements;
        tiles.sort_by_key(|tile| (tile.rect.left(), tile.rect.top()));
        let tiles = tiles.iter();
        tiles
            .map(|tile| (tile.window, tile.rect.left(), tile.rect.top()))
            .collect()
    }
}

#[test]
fn a_floating_window_dropped_on_another_output_stays_below_the_pointer() {
    let (mut desk, [left, right]) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(1500, 300);
    desk.take(window, DragKind::Move, at(1510, 310));
    desk.apply(Input::DragMoved(at(1960, 400)));
    let hand = Rect::new(1950, 390, 300, 200);
    assert_eq!(desk.state.in_hand().unwrap().rect, hand);
    assert_eq!(desk.at(window), desk.shown_on(left));
    desk.apply(Input::DragEnded);
    assert_eq!(desk.at(window), desk.shown_on(right));
    assert_eq!(desk.rect(window), hand);
    assert_eq!(desk.state.focused_window(), Some(window));
    assert_eq!(desk.state.in_hand(), None);
}

#[test]
fn a_floating_window_that_is_dropped_lies_above_the_others() {
    let (mut desk, [left, _]) = two_outputs(LayoutKind::Scroller);
    let (lower, upper) = (desk.float_at(0, 0), desk.float_at(600, 0));
    desk.drag(lower, DragKind::Move, at(10, 10), at(610, 10));
    let plan = desk.plan(desk.shown_on(left));
    let order: Vec<_> = plan.placements.iter().map(|it| it.window).collect();
    assert_eq!(order, [upper, lower]);
}

#[test]
fn a_window_keeps_floating_when_it_is_dropped_among_tiles() {
    let (mut desk, [left, right]) = two_outputs(LayoutKind::Scroller);
    desk.act(Action::SetLayout {
        workspace: WorkspaceRef::On(crate::OutputRef::Id(left)),
        layout: LayoutKind::Floating,
    });
    let window = desk.open_as(NewWindow {
        size: Some(SMALL),
        ..NewWindow::default()
    });
    let rect = desk.rect(window);
    let from = at(rect.left() + 5, rect.top() + 5);
    desk.drag(window, DragKind::Move, from, at(2500, 500));
    assert_eq!(desk.at(window), desk.shown_on(right));
    assert!(desk.state.window(window).unwrap().is_floating);
    assert_eq!(desk.rect(window), Rect::new(2495, 495, 300, 200));
}

#[test]
fn a_dragged_window_goes_to_the_workspace_that_was_shown_meanwhile() {
    let (mut desk, [left, _]) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(100, 100);
    let first = desk.at(window);
    desk.take(window, DragKind::Move, at(110, 110));
    desk.show(3);
    assert_ne!(desk.shown_on(left), first);
    desk.apply(Input::DragEnded);
    assert_eq!(desk.at(window), desk.shown_on(left));
    assert_eq!(desk.rect(window), Rect::new(100, 100, 300, 200));
}

#[test]
fn a_maximized_window_that_is_dragged_away_gets_its_usual_size() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(100, 100);
    desk.set(window, WindowState::Maximized, Switch::On);
    desk.take(window, DragKind::Move, at(960, 0));
    desk.apply(Input::DragMoved(at(965, 5)));
    assert_eq!(desk.rect(window), Rect::new(0, 0, 1920, 1080));
    assert_eq!(desk.state.in_hand(), None);
    desk.apply(Input::DragMoved(at(1000, 400)));
    let hand = desk.state.in_hand().unwrap().rect;
    assert_eq!(hand, Rect::new(850, 400, 300, 200));
    desk.apply(Input::DragMoved(at(962, 2)));
    desk.apply(Input::DragEnded);
    assert!(desk.state.window(window).unwrap().is_maximized);
}

#[test]
fn a_size_limit_stops_the_edge_and_not_the_opposite_one() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(500, 500);
    let size = |width, height| Size { width, height };
    desk.apply(Input::WindowLimited {
        window,
        limits: Limits {
            min: size(200, 150),
            max: size(400, 0),
        },
    });
    desk.take(window, DragKind::Resize(None), at(510, 510));
    for (to, rect) in [
        (at(900, 900), Rect::new(600, 550, 200, 150)),
        (at(0, 410), Rect::new(400, 400, 400, 300)),
        (at(500, 520), Rect::new(490, 510, 310, 190)),
    ] {
        desk.apply(Input::DragMoved(to));
        assert_eq!(desk.rect(window), rect);
    }
}

#[test]
fn the_edge_that_did_not_move_stays_when_the_program_takes_another_size() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(500, 500);
    let edges = DragKind::Resize(Some([Grip::Start, Grip::None]));
    desk.drag(window, edges, at(500, 600), at(445, 600));
    let taken = Size {
        width: 350,
        height: 200,
    };
    desk.apply(Input::WindowSized {
        window,
        size: taken,
    });
    let covered = |desk: &Desk| {
        let plan = desk.plan(desk.at(window));
        desk.state.covered(plan.placement(window).unwrap(), taken)
    };
    assert_eq!(covered(&desk), Rect::new(450, 500, 350, 200));
    desk.take(window, edges, at(450, 600));
    desk.apply(Input::DragMoved(at(440, 600)));
    assert_eq!(desk.rect(window), Rect::new(440, 500, 360, 200));
}

#[test]
fn a_size_that_was_tried_out_is_forgotten() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(500, 500);
    desk.take(window, DragKind::Resize(None), at(510, 510));
    desk.apply(Input::DragMoved(at(410, 410)));
    let size = desk.rect(window).size();
    desk.apply(Input::WindowSized { window, size });
    desk.apply(Input::DragMoved(at(510, 510)));
    desk.apply(Input::DragEnded);
    assert_eq!(desk.rect(window), Rect::new(500, 500, 300, 200));
}

#[test]
fn the_nearest_edge_or_corner_is_dragged() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(0, 0);
    use Grip::{End, None, Start};
    for (from, grips) in [
        (at(10, 10), [Start, Start]),
        (at(290, 190), [End, End]),
        (at(150, 10), [None, Start]),
        (at(10, 100), [Start, None]),
        (at(120, 100), [Start, None]),
        (at(155, 120), [None, End]),
    ] {
        desk.take(window, DragKind::Resize(Option::None), from);
        assert_eq!(desk.state.drag().unwrap().grips, Some(grips), "{from:?}");
        desk.apply(Input::DragEnded);
    }
}

#[test]
fn a_column_is_resized_at_either_side() {
    let (mut desk, [left, _]) = two_outputs(LayoutKind::Scroller);
    let (a, b) = (desk.open(), desk.open());
    let id = desk.shown_on(left);
    assert_eq!(desk.tiles(id), [(a, 0, 0), (b, 960, 0)]);
    desk.drag(b, DragKind::Resize(None), at(970, 500), at(870, 500));
    assert_eq!(desk.rect(b), Rect::new(860, 0, 1060, 1080));
    assert_eq!(desk.rect(a), Rect::new(-100, 0, 960, 1080));
    desk.drag(a, DragKind::Resize(None), at(850, 500), at(750, 500));
    let rect = desk.rect(a);
    assert_eq!((rect.width(), desk.rect(b).left()), (860, rect.right()));
}

#[test]
fn the_line_between_two_tiles_follows_the_pointer() {
    let (mut desk, [left, _]) = two_outputs(LayoutKind::Tile);
    let [a, b, c] = [desk.open(), desk.open(), desk.open()];
    let id = desk.shown_on(left);
    assert_eq!(desk.tiles(id), [(a, 0, 0), (b, 1056, 0), (c, 1056, 540)]);
    let corner = DragKind::Resize(Some([Grip::Start, Grip::Start]));
    desk.drag(c, corner, at(1060, 550), at(1160, 450));
    let tiles = desk.tiles(id);
    let is_near = |one: i32, other: i32| (one - other).abs() <= 1;
    assert!(is_near(tiles[1].1, 1156) && is_near(tiles[2].2, 440));
    let before = desk.state.clone();
    desk.drag(a, DragKind::Resize(None), at(10, 500), at(200, 500));
    assert_eq!(desk.tiles(id), tiles);
    assert_eq!(desk.state.focused_window(), Some(a));
    assert_ne!(before, desk.state);
}

#[test]
fn a_tile_goes_where_it_is_dropped() {
    let (mut desk, [left, right]) = two_outputs(LayoutKind::Scroller);
    let (a, b) = (desk.open(), desk.open());
    let id = desk.shown_on(left);
    desk.take(b, DragKind::Move, at(1500, 500));
    assert_eq!(desk.state.landing(), None);
    desk.apply(Input::DragMoved(at(480, 1000)));
    let landing = desk.state.landing().unwrap();
    assert_eq!(
        (landing.output, landing.rect),
        (left, Rect::new(0, 540, 960, 540))
    );
    assert_eq!(desk.tiles(id), [(a, 0, 0), (b, 960, 0)]);
    desk.apply(Input::DragEnded);
    assert_eq!(desk.tiles(id), [(a, 0, 0), (b, 0, 540)]);

    desk.take(b, DragKind::Move, at(100, 600));
    desk.apply(Input::DragMoved(at(2500, 500)));
    let landing = desk.state.landing().unwrap();
    assert_eq!(landing.output, right);
    desk.apply(Input::DragEnded);
    assert_eq!(desk.at(b), desk.shown_on(right));
    assert_eq!(desk.state.focused_window(), Some(b));

    desk.drag(a, DragKind::Move, at(100, 100), at(1930, 500));
    assert_eq!(
        desk.tiles(desk.shown_on(right)),
        [(a, 1920, 0), (b, 2880, 0)]
    );
}

#[test]
fn a_tile_that_changes_places_in_the_master_area_stays_there() {
    let (mut desk, [left, _]) = two_outputs(LayoutKind::Tile);
    let [a, b, c] = [desk.open(), desk.open(), desk.open()];
    let id = desk.shown_on(left);
    let order = |desk: &Desk| -> Vec<_> { desk.tiles(id).iter().map(|it| it.0).collect() };
    for y in [100, 1000] {
        desk.drag(c, DragKind::Move, at(1500, 800), at(500, y));
        assert_eq!(order(&desk), [c, a, b], "{y}");
        desk.drag(c, DragKind::Move, at(500, y), at(1500, 1000));
        assert_eq!(order(&desk), [a, b, c], "{y}");
    }
}

#[test]
fn a_tile_that_stays_in_view_shows_the_place_that_it_gets() {
    let (mut desk, _) = two_outputs(LayoutKind::Tile);
    let [elsewhere, _, _, c] = [desk.open(), desk.open(), desk.open(), desk.open()];
    desk.drag(elsewhere, DragKind::Move, at(500, 500), at(2500, 500));
    for to in [
        (500, 100),
        (1500, 900),
        (1500, 100),
        (2500, 100),
        (500, 900),
    ] {
        desk.take(c, DragKind::Move, desk.rect(c).center());
        desk.apply(Input::DragMoved(at(to.0, to.1)));
        let landing = desk.state.landing().unwrap();
        desk.apply(Input::DragEnded);
        assert_eq!(desk.rect(c), landing.rect, "{to:?}");
    }
}

#[test]
fn a_tile_that_is_dropped_on_a_floating_workspace_floats_below_the_pointer() {
    let (mut desk, [_, right]) = two_outputs(LayoutKind::Scroller);
    desk.act(Action::SetLayout {
        workspace: WorkspaceRef::On(crate::OutputRef::Id(right)),
        layout: LayoutKind::Floating,
    });
    let window = desk.open();
    desk.take(window, DragKind::Move, at(480, 540));
    desk.apply(Input::DragMoved(at(2800, 500)));
    let landing = desk.state.landing().unwrap();
    assert_eq!(
        (landing.output, landing.rect.center()),
        (right, at(2800, 500))
    );
    desk.apply(Input::DragEnded);
    assert_eq!(desk.at(window), desk.shown_on(right));
    assert_eq!(desk.rect(window), landing.rect);
}

#[test]
fn a_window_that_opens_does_not_undo_a_resize() {
    let (mut desk, [left, _]) = two_outputs(LayoutKind::Tile);
    let (a, b) = (desk.open(), desk.open());
    let id = desk.shown_on(left);
    desk.take(b, DragKind::Resize(None), at(1060, 500));
    desk.apply(Input::DragMoved(at(1160, 500)));
    let new = desk.open_quietly();
    desk.apply(Input::DragMoved(at(1260, 500)));
    let line = desk.rect(a).right();
    assert!((line - 1256).abs() <= 1, "{line}");
    assert_eq!(desk.tiles(id).len(), 3);
    assert_eq!(desk.rect(new).left(), line);
}

#[test]
fn a_window_that_is_resized_is_seen_again_after_another_one_was_used_meanwhile() {
    let (mut desk, _) = two_outputs(LayoutKind::Monocle);
    let (first, second) = (desk.open(), desk.open());
    let focus = |window| Action::FocusWindow(WindowRef::Id(window));
    desk.take(second, DragKind::Resize(None), at(1800, 1000));
    desk.act(focus(first));
    desk.apply(Input::DragMoved(at(1700, 900)));
    desk.act(focus(second));
    let plan = desk.plan(desk.state.current_workspace());
    let seen = plan.placements.iter().filter(|tile| tile.is_visible);
    assert_eq!(seen.map(|tile| tile.window).collect::<Vec<_>>(), [second]);
}

#[test]
fn a_drag_ends_when_its_window_cannot_follow_any_more() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(0, 0);
    type Way = (DragKind, fn(&mut Desk, WindowId));
    let ways: [Way; 5] = [
        (DragKind::Move, |desk, window| {
            desk.set(window, WindowState::Minimized, Switch::On);
            desk.act(Action::FocusWindow(crate::WindowRef::Id(window)));
        }),
        (DragKind::Move, |desk, window| {
            desk.set(window, WindowState::Fullscreen, Switch::On);
            desk.set(window, WindowState::Fullscreen, Switch::Off);
        }),
        (DragKind::Resize(None), |desk, _| {
            desk.show(3);
            desk.show(1);
        }),
        (DragKind::Resize(None), |desk, window| {
            desk.act(Action::Float {
                window: Some(window),
                command: FloatCommand::Set(Switch::Toggle),
            });
            desk.act(Action::Float {
                window: Some(window),
                command: FloatCommand::Set(Switch::Toggle),
            });
        }),
        (DragKind::Move, |desk, window| {
            desk.apply(Input::WindowClosed(window));
        }),
    ];
    for (kind, change) in ways {
        desk.take(window, kind, at(10, 10));
        change(&mut desk, window);
        assert_eq!(desk.state.drag(), None);
        assert_eq!(
            desk.try_apply(Input::DragMoved(at(50, 50))),
            Err(Refusal::NothingDragged)
        );
    }
}

#[test]
fn what_is_not_in_view_or_fills_everything_cannot_be_dragged() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(0, 0);
    let elsewhere = desk.open_on(number(3));
    let refused = |desk: &mut Desk, window, kind| {
        let at = at(10, 10);
        let start = Input::DragStarted { window, kind, at };
        desk.try_apply(start) == Err(Refusal::NotDraggable)
    };
    assert!(refused(&mut desk, elsewhere, DragKind::Move));
    let nothing = DragKind::Resize(Some([Grip::None; 2]));
    assert!(refused(&mut desk, window, nothing));
    desk.set(window, WindowState::Maximized, Switch::On);
    assert!(refused(&mut desk, window, DragKind::Resize(None)));
    desk.set(window, WindowState::Fullscreen, Switch::On);
    assert!(refused(&mut desk, window, DragKind::Move));
}

impl Desk {
    fn hand(&self) -> Rect {
        self.state.in_hand().unwrap().rect
    }

    fn lands_at(&self) -> Option<Rect> {
        self.state.landing().map(|landing| landing.rect)
    }

    fn space_out(&mut self) {
        let mut settings = settings(&[]);
        (settings.gaps.inner, settings.gaps.outer) = (8, 8);
        self.apply(Input::Configured(settings));
    }

    fn with_floating(&mut self, floating: FloatingSettings) {
        let settings = Settings {
            floating,
            ..settings(&[])
        };
        self.apply(Input::Configured(settings));
    }

    fn snap(&mut self, window: WindowId, part: Part) {
        self.act(Action::Float {
            window: Some(window),
            command: FloatCommand::Snap(part),
        });
    }
}

#[test]
fn a_window_that_is_moved_sticks_to_edges_that_are_close() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    desk.space_out();
    let window = desk.float_at(500, 500);
    desk.float_at(1000, 500);
    desk.take(window, DragKind::Move, at(600, 600));
    for (to, left, top) in [
        ((790, 640), 692, 540),
        ((779, 640), 679, 540),
        ((1410, 640), 1308, 540),
        ((1110, 805), 1000, 708),
        ((120, 109), 8, 8),
        ((800, 1000), 700, 900),
        ((800, 965), 700, 872),
    ] {
        desk.apply(Input::DragMoved(at(to.0, to.1)));
        assert_eq!(
            (desk.hand().left(), desk.hand().top()),
            (left, top),
            "{to:?}"
        );
        assert_eq!(desk.lands_at(), None);
    }
    desk.apply(Input::DragMoved(at(790, 640)));
    desk.apply(Input::DragHandled(Handling::Free));
    assert_eq!(desk.hand().left(), 690);
    desk.apply(Input::DragHandled(Handling::Usual));
    let hand = desk.hand();
    desk.apply(Input::DragEnded);
    assert_eq!(desk.rect(window), hand);
}

#[test]
fn an_edge_that_is_dragged_sticks_and_the_others_stay() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    desk.space_out();
    let window = desk.float_at(500, 500);
    desk.float_at(1000, 505);
    let kind = DragKind::Resize(Some([Grip::End, Grip::None]));
    desk.take(window, kind, at(800, 600));
    desk.apply(Input::DragMoved(at(985, 600)));
    assert_eq!(desk.rect(window), Rect::new(500, 500, 492, 200));
    desk.apply(Input::DragHandled(Handling::Free));
    assert_eq!(desk.rect(window), Rect::new(500, 500, 485, 200));
}

#[test]
fn a_window_dropped_at_an_edge_gets_the_part_that_was_shown() {
    let (mut desk, [_, right]) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(500, 500);
    let usable = Rect::new(1920, 40, 1920, 1040);
    desk.apply(Input::OutputChanged {
        output: right,
        area: Rect::new(1920, 0, 1920, 1080),
        usable,
    });
    for to in [at(1925, 500), at(3839, 1070), at(2500, 1079), at(2500, 3)] {
        let from = desk.rect(window).center();
        desk.take(window, DragKind::Move, from);
        desk.apply(Input::DragMoved(at(2700, 300)));
        assert_eq!(desk.hand().size(), SMALL);
        assert_eq!(desk.lands_at(), None);
        desk.apply(Input::DragMoved(to));
        let landing = desk.lands_at().unwrap();
        assert!(landing.overlaps(usable) && landing.top() >= 40);
        desk.apply(Input::DragEnded);
        assert_eq!(desk.rect(window), landing);
        assert_eq!(desk.at(window), desk.shown_on(right));
    }
    assert!(desk.state.window(window).unwrap().is_maximized);

    desk.take(window, DragKind::Move, at(2500, 500));
    desk.apply(Input::DragMoved(at(1925, 500)));
    desk.apply(Input::DragHandled(Handling::Free));
    assert_eq!(desk.lands_at(), None);
}

#[test]
fn a_window_in_a_half_gives_way_when_it_is_only_touched() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    let window = desk.float_at(500, 500);
    desk.snap(window, Part::Left);
    let half = desk.rect(window);
    desk.drag(window, DragKind::Move, at(300, 300), at(310, 305));
    assert_eq!(desk.rect(window), half);

    let kind = DragKind::Resize(Some([Grip::End, Grip::None]));
    desk.drag(
        window,
        kind,
        at(half.right(), 300),
        at(half.right() - 200, 300),
    );
    assert_eq!(desk.rect(window).size().width, half.width() - 200);
    assert_eq!(desk.rect(window).size().height, half.height());
    assert_eq!(desk.rect(window).left(), half.left());
}

#[test]
fn a_held_key_turns_a_tile_into_a_floating_window_and_back() {
    let (mut desk, [_, right]) = two_outputs(LayoutKind::Tile);
    let tiles = [(); 3].map(|()| desk.open());
    let before = desk.tiles(desk.state.current_workspace());
    let window = tiles[1];
    let from = desk.rect(window).center();
    desk.take(window, DragKind::Move, from);
    desk.apply(Input::DragMoved(at(2500, 500)));
    desk.apply(Input::DragHandled(Handling::Switch));
    let landing = desk.lands_at().unwrap();
    desk.apply(Input::DragEnded);
    assert!(desk.state.window(window).unwrap().is_floating);
    assert_eq!(
        (desk.at(window), desk.rect(window)),
        (desk.shown_on(right), landing)
    );

    let target = before.iter().find(|(tile, ..)| *tile == window).unwrap();
    desk.take(window, DragKind::Move, desk.rect(window).center());
    desk.apply(Input::DragHandled(Handling::Switch));
    desk.apply(Input::DragMoved(at(target.1 + 300, target.2 + 400)));
    let landing = desk.lands_at().unwrap();
    desk.apply(Input::DragEnded);
    assert!(!desk.state.window(window).unwrap().is_floating);
    assert_eq!(desk.rect(window), landing);
    assert_eq!(desk.tiles(desk.at(window)).len(), 3);
}

#[test]
fn a_tile_floats_after_a_drag_when_the_user_wants_that() {
    let (mut desk, _) = two_outputs(LayoutKind::Scroller);
    desk.with_floating(FloatingSettings {
        drag_out: true,
        ..FloatingSettings::default()
    });
    let [first, second] = [desk.open(), desk.open()];
    desk.drag(
        first,
        DragKind::Move,
        desk.rect(first).center(),
        at(1000, 600),
    );
    assert!(desk.state.window(first).unwrap().is_floating);
    assert_eq!(desk.rect(first).center(), at(1000, 600));

    desk.act(Action::FocusWindow(crate::WindowRef::Id(second)));
    desk.take(second, DragKind::Move, desk.rect(second).center());
    desk.apply(Input::DragHandled(Handling::Switch));
    desk.apply(Input::DragMoved(at(2500, 500)));
    desk.apply(Input::DragEnded);
    assert!(!desk.state.window(second).unwrap().is_floating);
}

#[test]
fn a_window_that_never_was_a_tile_gets_the_place_that_was_shown() {
    let (mut desk, _) = two_outputs(LayoutKind::Tile);
    let tiles = [desk.open(), desk.open()];
    let window = desk.float_at(500, 500);
    desk.take(window, DragKind::Move, at(600, 600));
    desk.apply(Input::DragHandled(Handling::Switch));
    let over = desk.rect(tiles[1]);
    desk.apply(Input::DragMoved(at(over.center().x, over.top() + 50)));
    let landing = desk.lands_at().unwrap();
    desk.apply(Input::DragEnded);
    assert_eq!(desk.rect(window), landing);
    assert!(desk.rect(window).bottom() <= desk.rect(tiles[1]).top());
}
