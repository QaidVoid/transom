use super::*;
use crate::{
    geometry::Size,
    id::Ids,
    layout::{
        Length, WindowInfo,
        tests::{exercise, infos, plan_of},
    },
};

fn area() -> Rect {
    Rect::new(0, 0, 1010, 610)
}

/// Windows `a`, `b` and so on in an area of 1010 by 610 pixels with gaps of
/// 10 pixels, with the master area on half of it.
struct Desk {
    layout: Tile,
    infos: Vec<WindowInfo>,
}

impl Desk {
    fn new(count: usize, settings: TileSettings) -> Self {
        let mut ids = Ids::default();
        let windows: Vec<_> = (0..count).map(|_| ids.window()).collect();
        let mut desk = Self {
            layout: Tile::new(settings),
            infos: infos(&windows),
        };
        let infos = desk.infos.clone();
        for window in windows {
            let near = desk.layout.revealed;
            let target = Target::Default(near);
            desk.layout.insert(window.into(), target, &input(&infos));
            desk.tell(LayoutCommand::Reveal(window));
        }
        desk
    }

    fn half(count: usize) -> Self {
        Self::on(count, Direction::Left)
    }

    fn on(count: usize, side: Direction) -> Self {
        Self::new(
            count,
            TileSettings {
                side,
                share: 500_000,
                ..TileSettings::default()
            },
        )
    }

    fn window(&self, name: char) -> WindowId {
        self.infos[name as usize - 'a' as usize].id
    }

    fn name(&self, window: WindowId) -> char {
        let place = self.infos.iter().position(|info| info.id == window);
        (b'a' + place.unwrap() as u8) as char
    }

    fn tell(&mut self, command: LayoutCommand) -> bool {
        self.layout.command(&command, &input(&self.infos))
    }

    fn act(&mut self, name: char, command: WindowCommand) -> bool {
        self.tell(LayoutCommand::Window(self.window(name), command))
    }

    fn plan(&self) -> Plan {
        plan_of(&self.layout, &input(&self.infos))
    }

    /// Every window in its order, with its place and size.
    fn picture(&self) -> String {
        let placements = self.plan().placements.into_iter();
        let words = placements.map(|Placement { window, rect, .. }| {
            let name = self.name(window);
            let (x, y) = (rect.left(), rect.top());
            format!("{name} {x},{y} {}x{}", rect.width(), rect.height())
        });
        words.collect::<Vec<_>>().join(" | ")
    }

    fn step(&self, name: char, step: Step) -> Option<char> {
        let next = self.layout.neighbor(&self.plan(), self.window(name), step);
        next.map(|window| self.name(window))
    }
}

fn input(windows: &[WindowInfo]) -> Arrangement<'_> {
    Arrangement {
        area: area(),
        gap: 10,
        windows,
        focused: None,
    }
}

#[test]
fn a_tile_layout_stands_what_every_layout_has_to() {
    exercise(Tile::default());
}

#[test]
fn the_master_area_can_be_on_every_side() {
    for (side, expected) in [
        (
            Direction::Left,
            "a 0,0 500x610 | b 510,0 500x300 | c 510,310 500x300",
        ),
        (
            Direction::Right,
            "a 510,0 500x610 | b 0,0 500x300 | c 0,310 500x300",
        ),
        (
            Direction::Up,
            "a 0,0 1010x300 | b 0,310 500x300 | c 510,310 500x300",
        ),
        (
            Direction::Down,
            "a 0,310 1010x300 | b 0,0 500x300 | c 510,0 500x300",
        ),
    ] {
        assert_eq!(Desk::on(3, side).picture(), expected, "{side:?}");
    }
    assert_eq!(Desk::half(1).picture(), "a 0,0 1010x610");
}

#[test]
fn each_command_gives_its_picture() {
    use WindowCommand as Do;
    let start = "a 0,0 500x610 | b 510,0 500x300 | c 510,310 500x300";
    let toward = |direction| Do::Move {
        direction,
        whole_group: false,
    };
    let wider = Change::By(Length::Pixels(100));
    for (window, command, expected) in [
        (
            'b',
            toward(Direction::Down),
            "a 0,0 500x610 | c 510,0 500x300 | b 510,310 500x300",
        ),
        (
            'c',
            toward(Direction::Left),
            "c 0,0 500x610 | b 510,0 500x300 | a 510,310 500x300",
        ),
        ('a', toward(Direction::Left), start),
        (
            'c',
            Do::Promote,
            "c 0,0 500x610 | b 510,0 500x300 | a 510,310 500x300",
        ),
        (
            'a',
            Do::Promote,
            "b 0,0 500x610 | a 510,0 500x300 | c 510,310 500x300",
        ),
        (
            'c',
            Do::MoveToEdge { last: false },
            "c 0,0 500x610 | a 510,0 500x300 | b 510,310 500x300",
        ),
        (
            'a',
            Do::MasterCount(1),
            "a 0,0 500x300 | b 0,310 500x300 | c 510,0 500x610",
        ),
        (
            'a',
            Do::MasterCount(-1),
            "a 0,0 1010x197 | b 0,207 1010x196 | c 0,413 1010x197",
        ),
        (
            'a',
            Do::MasterCount(9),
            "a 0,0 1010x197 | b 0,207 1010x196 | c 0,413 1010x197",
        ),
        (
            'a',
            Do::Width(wider),
            "a 0,0 600x610 | b 610,0 400x300 | c 610,310 400x300",
        ),
        (
            'b',
            Do::Width(wider),
            "a 0,0 400x610 | b 410,0 600x300 | c 410,310 600x300",
        ),
        (
            'b',
            Do::Height(wider),
            "a 0,0 500x610 | b 510,0 500x400 | c 510,410 500x200",
        ),
        ('a', Do::Height(wider), start),
    ] {
        let mut desk = Desk::half(3);
        let changed = desk.act(window, command);
        assert_eq!(desk.picture(), expected, "{window} {command:?}");
        assert_eq!(changed, expected != start, "{window} {command:?}");
    }
}

#[test]
fn tiles_and_gaps_cover_the_area_whenever_there_is_room() {
    for side in [
        Direction::Left,
        Direction::Right,
        Direction::Up,
        Direction::Down,
    ] {
        for count in 1..=50 {
            for masters in [0, 1, 3, 60] {
                let mut desk = Desk::on(count, side);
                desk.layout.masters = Some(masters);
                let plan = desk.plan();
                let is_upright = desk.layout.axis() == Axis::Horizontal;
                let stack = count.saturating_sub(masters as usize);
                let longest = (count - stack).max(stack) as i32;
                let across = if is_upright { 610 } else { 1010 };
                let has_room = across >= longest + 10 * (longest - 1);
                assert_eq!(plan.overflow, !has_room, "{side:?} {count} {masters}");

                let rects: Vec<_> = plan.placements.iter().map(|other| other.rect).collect();
                assert!(rects.iter().all(|rect| !rect.is_empty()));
                for (index, rect) in rects.iter().enumerate() {
                    assert!(!rects[index + 1..].iter().any(|other| rect.overlaps(*other)));
                }
                if has_room {
                    let size = |rect: &Rect| i64::from(rect.width()) * i64::from(rect.height());
                    let tiles: i64 = rects.iter().map(size).sum();
                    let lines: i64 = plan.boundaries.iter().map(|line| size(&line.rect)).sum();
                    assert_eq!(tiles + lines, size(&area()), "{side:?} {count} {masters}");
                }
            }
        }
    }
}

#[test]
fn a_new_window_goes_to_the_stack_or_becomes_the_master() {
    let names = |desk: &Desk| -> String {
        let order = desk.layout.order.iter();
        order.map(|window| desk.name(*window)).collect()
    };
    assert_eq!(names(&Desk::half(4)), "abcd");
    let new_is_master = TileSettings {
        new_is_master: true,
        ..TileSettings::default()
    };
    assert_eq!(names(&Desk::new(4, new_is_master)), "dcba");

    let mut desk = Desk::half(4);
    let last = desk.layout.take(desk.window('d'), false).unwrap();
    let near_master = Target::Default(Some(desk.window('a')));
    desk.layout.masters = Some(2);
    let infos = desk.infos.clone();
    desk.layout.insert(last, near_master, &input(&infos));
    assert_eq!(names(&desk), "abdc");
}

#[test]
fn a_dragged_line_follows_the_pointer() {
    for side in [
        Direction::Left,
        Direction::Right,
        Direction::Up,
        Direction::Down,
    ] {
        let mut desk = Desk::on(4, side);
        for index in 0..3 {
            for by in [40, -25, 1] {
                let place = |desk: &Desk| {
                    let rect = desk.plan().boundaries[index].rect;
                    rect.left() + rect.top()
                };
                let before = place(&desk);
                assert!(desk.tell(LayoutCommand::MoveBoundary { index, by }));
                assert_eq!(place(&desk), before + by, "{side:?} {index}");
            }
        }
        assert!(!desk.tell(LayoutCommand::MoveBoundary { index: 9, by: 5 }));
    }
}

#[test]
fn stepping_into_the_other_area_returns_to_the_window_used_there() {
    let mut desk = Desk::half(4);
    let toward = Step::Toward;
    for name in ['c', 'a'] {
        desk.tell(LayoutCommand::Reveal(desk.window(name)));
    }
    assert_eq!(desk.step('a', toward(Direction::Right)), Some('c'));
    assert_eq!(desk.step('c', toward(Direction::Left)), Some('a'));
    assert_eq!(desk.step('c', toward(Direction::Up)), Some('b'));
    assert_eq!(desk.step('a', toward(Direction::Left)), None);
    assert_eq!(desk.step('c', Step::First), Some('a'));
    assert_eq!(desk.step('a', Step::Last), Some('d'));
}

#[test]
fn a_window_gets_the_smallest_size_it_needs_when_there_is_room() {
    let mut desk = Desk::half(3);
    desk.infos[2].min = Size {
        width: 700,
        height: 450,
    };
    assert_eq!(
        desk.picture(),
        "a 0,0 300x610 | b 310,0 700x150 | c 310,160 700x450"
    );
    desk.infos[2].min.width = 5000;
    assert!(desk.picture().starts_with("a 0,0 500x610"));
}

#[test]
fn a_window_is_dropped_before_or_after_the_one_below_it() {
    let desk = Desk::half(3);
    let dragged = [desk.window('a')];
    let target = |x, y| {
        let at = Point { x, y };
        desk.layout.drop_target(&desk.plan(), &dragged, at)
    };
    let beside = |name, direction| Some(Target::Beside(desk.window(name), direction));
    assert_eq!(target(600, 350), beside('c', Direction::Up));
    assert_eq!(target(600, 590), beside('c', Direction::Down));
    assert_eq!(target(509, 590), beside('c', Direction::Down));
    assert_eq!(target(495, 50), None);
}
