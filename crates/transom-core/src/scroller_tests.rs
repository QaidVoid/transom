use super::*;
use crate::{
    geometry::Size,
    layout::{
        Change, WindowInfo,
        tests::{exercise, infos, plan_of},
    },
};

const HALF: Length = Length::Share(500_000);

/// Three columns `a | b,c | d` in an area of 1000 by 610 pixels with gaps of
/// 10 pixels, so that half of the width is 495 pixels and half of the height
/// is 300. The window `b` was revealed last.
struct Strip {
    layout: Scroller,
    windows: Vec<WindowId>,
    infos: Vec<WindowInfo>,
}

impl Strip {
    fn new(settings: ScrollerSettings) -> Self {
        let mut ids = crate::id::Ids::default();
        let windows: Vec<_> = (0..4).map(|_| ids.window()).collect();
        let infos = infos(&windows);
        let mut strip = Self {
            layout: Scroller::new(settings),
            windows,
            infos,
        };
        let [a, b, c, d] = strip.windows[..] else {
            unreachable!()
        };
        for (window, target) in [
            (a, Target::Default(None)),
            (b, Target::Default(Some(a))),
            (c, Target::Beside(b, Direction::Down)),
            (d, Target::Default(Some(b))),
        ] {
            let infos = strip.infos.clone();
            strip.layout.insert(window.into(), target, &input(&infos));
        }
        strip.tell(LayoutCommand::Reveal(b));
        strip
    }

    fn window(&self, name: char) -> WindowId {
        self.windows[name as usize - 'a' as usize]
    }

    fn name(&self, window: WindowId) -> char {
        let place = self.windows.iter().position(|other| *other == window);
        (b'a' + place.unwrap() as u8) as char
    }

    fn tell(&mut self, command: LayoutCommand) -> bool {
        self.layout.command(&command, &input(&self.infos))
    }

    fn act(&mut self, name: char, command: WindowCommand) -> bool {
        let changed = self.tell(LayoutCommand::Window(self.window(name), command));
        self.reveal(name);
        changed
    }

    fn reveal(&mut self, name: char) {
        self.tell(LayoutCommand::Reveal(self.window(name)));
    }

    fn plan(&self) -> Plan {
        plan_of(&self.layout, &input(&self.infos))
    }

    /// The columns from left to right, each with its left edge, its windows
    /// and its width. Windows below each other are joined with a comma, and
    /// tabs with a plus.
    fn picture(&self) -> String {
        let plan = self.plan();
        let mut columns: Vec<(Rect, String)> = Vec::new();
        for placement in &plan.placements {
            let name = self.name(placement.window);
            match columns.last_mut() {
                Some((rect, names)) if rect.left() == placement.rect.left() => {
                    let is_tab = rect.top() == placement.rect.top();
                    names.push(if is_tab { '+' } else { ',' });
                    names.push(name);
                }
                _ => columns.push((placement.rect, name.to_string())),
            }
        }
        let columns = columns.into_iter();
        let columns =
            columns.map(|(rect, names)| format!("{} {names} {}", rect.left(), rect.width()));
        columns.collect::<Vec<_>>().join(" | ")
    }

    fn heights(&self) -> (i32, i32) {
        let plan = self.plan();
        let height = |name| plan.placement(self.window(name)).unwrap().rect.height();
        (height('b'), height('c'))
    }
}

impl Default for Strip {
    fn default() -> Self {
        Self::new(ScrollerSettings {
            preset_heights: vec![HALF, Length::Share(1_000_000)],
            ..ScrollerSettings::default()
        })
    }
}

fn input(windows: &[WindowInfo]) -> Arrangement<'_> {
    Arrangement {
        area: Rect::new(0, 0, 1000, 610),
        gap: 10,
        windows,
        focused: None,
    }
}

fn sideways(direction: Direction, whole_group: bool) -> WindowCommand {
    WindowCommand::Move {
        direction,
        whole_group,
    }
}

#[test]
fn a_scroller_stands_what_every_layout_has_to() {
    exercise(Scroller::default());
}

#[test]
fn each_command_gives_its_picture() {
    use Direction::{Down, Left, Right, Up};
    use WindowCommand as Do;
    let start = "0 a 495 | 505 b,c 495 | 1010 d 495";
    assert_eq!(Strip::default().picture(), start);

    let by = |share| Do::Width(Change::By(Length::Share(share)));
    let table = [
        ('b', sideways(Up, true), start),
        (
            'b',
            sideways(Down, true),
            "0 a 495 | 505 c,b 495 | 1010 d 495",
        ),
        (
            'c',
            sideways(Up, false),
            "0 a 495 | 505 c,b 495 | 1010 d 495",
        ),
        (
            'b',
            sideways(Left, true),
            "0 b,c 495 | 505 a 495 | 1010 d 495",
        ),
        (
            'b',
            sideways(Right, true),
            "-505 a 495 | 0 d 495 | 505 b,c 495",
        ),
        ('a', sideways(Left, true), start),
        (
            'd',
            sideways(Right, true),
            "-505 a 495 | 0 b,c 495 | 505 d 495",
        ),
        (
            'b',
            sideways(Left, false),
            "-505 a 495 | 0 b 495 | 505 c 495 | 1010 d 495",
        ),
        (
            'b',
            sideways(Right, false),
            "-505 a 495 | 0 c 495 | 505 b 495 | 1010 d 495",
        ),
        ('a', sideways(Right, false), "0 b,c,a 495 | 505 d 495"),
        ('d', sideways(Left, false), "0 a 495 | 505 b,c,d 495"),
        (
            'b',
            Do::MoveToEdge { last: false },
            "0 b,c 495 | 505 a 495 | 1010 d 495",
        ),
        (
            'b',
            Do::MoveToEdge { last: true },
            "-505 a 495 | 0 d 495 | 505 b,c 495",
        ),
        ('b', Do::Join, "0 a 495 | 505 b,c,d 495"),
        ('a', Do::Join, "0 a,b 495 | 505 c 495 | 1010 d 495"),
        (
            'b',
            Do::Expel,
            "0 a 495 | 505 b 495 | 1010 c 495 | 1515 d 495",
        ),
        ('a', Do::Expel, start),
        ('b', by(-100_000), "0 a 495 | 505 b,c 394 | 909 d 495"),
        ('a', by(100_000), "0 a 596 | 606 b,c 495 | 1111 d 495"),
        (
            'b',
            Do::Width(Change::To(Length::Pixels(700))),
            "-205 a 495 | 300 b,c 700 | 1010 d 495",
        ),
        (
            'b',
            Do::CycleWidth { forward: true },
            "-168 a 495 | 337 b,c 663 | 1010 d 495",
        ),
        (
            'b',
            Do::CycleWidth { forward: false },
            "0 a 495 | 505 b,c 326 | 841 d 495",
        ),
        (
            'b',
            Do::ToggleFullWidth,
            "-505 a 495 | 0 b,c 1000 | 1010 d 495",
        ),
        ('d', Do::FillWidth, "-1010 a 495 | -505 b,c 495 | 0 d 1000"),
        ('b', Do::ToggleTabbed, "0 a 495 | 505 b+c 495 | 1010 d 495"),
        ('b', Do::Center, "-253 a 495 | 252 b,c 495 | 757 d 495"),
    ];
    for (window, command, expected) in table {
        let mut strip = Strip::default();
        let changed = strip.act(window, command);
        assert_eq!(strip.picture(), expected, "{window} {command:?}");
        let mut untouched = Strip::default();
        untouched.reveal(window);
        let differs = untouched.picture() != expected;
        assert_eq!(changed, differs, "{window} {command:?}");
    }
}

#[test]
fn the_columns_in_view_can_share_the_space_that_is_left() {
    let mut strip = Strip::default();
    strip.act('a', WindowCommand::Width(Change::To(Length::Pixels(200))));
    strip.act('b', WindowCommand::Width(Change::To(Length::Pixels(300))));
    strip.act('d', WindowCommand::Width(Change::To(Length::Pixels(900))));
    strip.reveal('a');
    assert_eq!(strip.picture(), "0 a 200 | 210 b,c 300 | 520 d 900");

    strip.act('a', WindowCommand::CenterVisible);
    assert_eq!(strip.picture(), "245 a 200 | 455 b,c 300 | 765 d 900");

    strip.act('b', WindowCommand::FillWidth);
    assert_eq!(strip.picture(), "0 a 200 | 210 b,c 790 | 1010 d 900");
}

#[test]
fn preset_widths_cycle_in_both_directions() {
    let mut strip = Strip::default();
    let mut widths = |forward| {
        [(); 3].map(|()| {
            strip.act('a', WindowCommand::CycleWidth { forward });
            strip
                .plan()
                .placement(strip.window('a'))
                .unwrap()
                .rect
                .width()
        })
    };
    assert_eq!(widths(true), [663, 326, 495]);
    assert_eq!(widths(false), [326, 663, 495]);
}

#[test]
fn heights_follow_the_window_that_has_one_of_its_own() {
    let mut strip = Strip::default();
    assert_eq!(strip.heights(), (300, 300));

    let grow = WindowCommand::Height(Change::By(Length::Share(100_000)));
    strip.act('b', grow);
    assert_eq!(strip.heights(), (362, 238));
    strip.act('b', WindowCommand::ResetHeight);
    assert_eq!(strip.heights(), (300, 300));

    let full = Length::Share(1_000_000);
    strip.act('b', WindowCommand::Height(Change::To(full)));
    let (b, c) = strip.heights();
    assert_eq!(b + c, 600);
    assert!(c >= 1);

    strip.act('d', WindowCommand::CycleHeight { forward: true });
    let height = |strip: &Strip| {
        strip
            .plan()
            .placement(strip.window('d'))
            .unwrap()
            .rect
            .height()
    };
    assert_eq!(height(&strip), 300);
    strip.act('d', WindowCommand::CycleHeight { forward: true });
    assert_eq!(height(&strip), 610);
}

#[test]
fn a_window_that_joins_is_as_high_as_the_others() {
    let mut strip = Strip::default();
    let rows = strip.plan().boundaries;
    let line = rows.iter().position(|line| !line.moves_sideways).unwrap();
    strip.tell(LayoutCommand::MoveBoundary {
        index: line,
        by: 100,
    });
    assert_eq!(strip.heights(), (400, 200));

    strip.act('d', sideways(Direction::Left, false));
    let plan = strip.plan();
    let height = plan.placement(strip.window('d')).unwrap().rect.height();
    assert!((190..=200).contains(&height), "{height}");
}

#[test]
fn a_dragged_line_changes_the_column_before_it() {
    let mut strip = Strip::default();
    strip.tell(LayoutCommand::MoveBoundary { index: 0, by: -95 });
    assert_eq!(strip.picture(), "0 a 400 | 410 b,c 495 | 915 d 495");
    let lines = strip.plan().boundaries;
    let last = lines.len() - 1;
    strip.tell(LayoutCommand::MoveBoundary { index: last, by: 5 });
    assert_eq!(strip.picture(), "0 a 400 | 410 b,c 495 | 915 d 500");
}

#[test]
fn the_view_stays_when_a_column_farther_left_goes_away() {
    let mut strip = Strip::default();
    strip.reveal('d');
    assert_eq!(strip.picture(), "-505 a 495 | 0 b,c 495 | 505 d 495");
    strip.layout.take(strip.window('a'), true);
    assert_eq!(strip.picture(), "0 b,c 495 | 505 d 495");
}

#[test]
fn the_view_moves_as_the_settings_say() {
    let mut strip = Strip::new(ScrollerSettings {
        centering: Centering::Always,
        ..ScrollerSettings::default()
    });
    assert_eq!(strip.picture(), "-253 a 495 | 252 b,c 495 | 757 d 495");
    strip.reveal('a');
    assert_eq!(strip.picture(), "252 a 495 | 757 b,c 495 | 1262 d 495");

    let mut strip = Strip::new(ScrollerSettings {
        centering: Centering::OnOverflow,
        ..ScrollerSettings::default()
    });
    strip.reveal('d');
    assert_eq!(strip.picture(), "-505 a 495 | 0 b,c 495 | 505 d 495");
    strip.act('d', WindowCommand::Width(Change::To(Length::Pixels(700))));
    strip.reveal('a');
    assert_eq!(strip.picture(), "252 a 495 | 757 b,c 495 | 1262 d 700");
}

#[test]
fn a_column_that_is_alone_can_be_centered() {
    let mut strip = Strip::new(ScrollerSettings {
        center_single: true,
        ..ScrollerSettings::default()
    });
    for name in ['a', 'd'] {
        strip.layout.take(strip.window(name), true);
    }
    strip.reveal('b');
    assert_eq!(strip.picture(), "252 b,c 495");
}

#[test]
fn a_view_that_is_held_does_not_follow_the_focus() {
    let mut strip = Strip::default();
    strip.tell(LayoutCommand::View(ViewChange::Hold));
    strip.tell(LayoutCommand::View(ViewChange::By(300)));
    let panned = "-300 a 495 | 205 b,c 495 | 710 d 495";
    assert_eq!(strip.picture(), panned);
    strip.reveal('a');
    assert_eq!(strip.picture(), panned);

    let mut kept = Strip {
        layout: strip.layout.clone(),
        windows: strip.windows.clone(),
        infos: strip.infos.clone(),
    };
    kept.tell(LayoutCommand::View(ViewChange::Release { cancel: false }));
    assert_eq!(kept.picture(), panned);
    kept.reveal('d');
    assert_eq!(kept.picture(), "-505 a 495 | 0 b,c 495 | 505 d 495");

    strip.tell(LayoutCommand::View(ViewChange::Release { cancel: true }));
    assert_eq!(strip.picture(), "0 a 495 | 505 b,c 495 | 1010 d 495");
}

#[test]
fn the_view_cannot_be_moved_away_from_all_columns() {
    let mut strip = Strip::default();
    for by in [i32::MAX, i32::MIN] {
        strip.tell(LayoutCommand::View(ViewChange::Hold));
        strip.tell(LayoutCommand::View(ViewChange::By(by)));
        assert!(strip.plan().placements.iter().any(|other| other.is_visible));
    }
}

#[test]
fn a_view_can_be_moved_without_showing_what_is_past_the_ends() {
    let mut strip = Strip::default();
    let mut moved = |by| {
        strip.tell(LayoutCommand::View(ViewChange::Within(by)));
        strip.picture()
    };
    assert_eq!(moved(-10), "0 a 495 | 505 b,c 495 | 1010 d 495");
    assert_eq!(moved(100), "-100 a 495 | 405 b,c 495 | 910 d 495");
    assert_eq!(moved(i32::MAX), "-505 a 495 | 0 b,c 495 | 505 d 495");
}

#[test]
fn steps_go_to_the_window_used_last_in_a_column() {
    let mut strip = Strip::default();
    strip.reveal('c');
    let step = |strip: &Strip, from, step| {
        let next = strip
            .layout
            .neighbor(&strip.plan(), strip.window(from), step);
        next.map(|window| strip.name(window))
    };
    let toward = Step::Toward;
    assert_eq!(step(&strip, 'a', toward(Direction::Right)), Some('c'));
    assert_eq!(step(&strip, 'd', toward(Direction::Left)), Some('c'));
    assert_eq!(step(&strip, 'c', toward(Direction::Up)), Some('b'));
    assert_eq!(step(&strip, 'c', toward(Direction::Down)), None);
    assert_eq!(step(&strip, 'a', toward(Direction::Left)), None);
    assert_eq!(step(&strip, 'c', Step::First), Some('a'));
    assert_eq!(step(&strip, 'a', Step::Last), Some('d'));

    strip.infos.remove(2);
    assert_eq!(step(&strip, 'a', toward(Direction::Right)), Some('b'));
    strip.infos.remove(1);
    assert_eq!(step(&strip, 'a', toward(Direction::Right)), Some('d'));
}

#[test]
fn a_window_can_be_dropped_beside_and_into_a_column() {
    let mut strip = Strip::default();
    let target = |strip: &Strip, x, y| {
        let dragged = [strip.window('a')];
        strip
            .layout
            .drop_target(&strip.plan(), &dragged, Point { x, y })
    };
    let (b, c) = (strip.window('b'), strip.window('c'));
    let beside = |window, direction| Some(Target::Beside(window, direction));
    assert_eq!(target(&strip, 510, 150), beside(b, Direction::Left));
    assert_eq!(target(&strip, 750, 605), beside(c, Direction::Down));
    assert_eq!(target(&strip, 100, 100), None);
    strip.act('b', WindowCommand::ToggleTabbed);
    assert_eq!(target(&strip, 750, 5), Some(Target::With(b)));
}

#[test]
fn a_column_is_never_narrower_than_its_windows() {
    let mut strip = Strip::default();
    strip.infos[2].min = Size {
        width: 640,
        height: 0,
    };
    strip.reveal('b');
    assert_eq!(strip.picture(), "-145 a 495 | 360 b,c 640 | 1010 d 495");
}

#[test]
fn a_huge_window_leaves_the_others_their_width() {
    let mut strip = Strip::default();
    let before = strip.plan();
    strip.infos[0].min.width = i32::MAX;
    let widths = |plan: &Plan| {
        let others = plan.placements[1..].iter();
        others.map(|other| other.rect.width()).collect::<Vec<_>>()
    };
    for window in ['a', 'd'] {
        strip.reveal(window);
        assert_eq!(widths(&strip.plan()), widths(&before));
    }
}

#[test]
fn huge_windows_do_not_reach_into_the_one_in_view() {
    let mut strip = Strip::default();
    for info in &mut strip.infos {
        info.min.width = i32::MAX;
    }
    for window in ['a', 'c', 'd'] {
        strip.reveal(window);
        let plan = strip.plan();
        let (seen, hidden): (Vec<&Placement>, Vec<&Placement>) =
            plan.placements.iter().partition(|other| other.is_visible);
        let is_apart = |one: &Placement| !hidden.iter().any(|it| it.rect.overlaps(one.rect));
        assert!(!seen.is_empty() && seen.into_iter().all(is_apart));
    }
}
