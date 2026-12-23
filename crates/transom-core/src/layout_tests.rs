use super::*;
use crate::{geometry::Axis, id::Ids};

const AREA: (i32, i32) = (1000, 600);

fn infos(windows: &[WindowId]) -> Vec<WindowInfo> {
    let info = |id: &WindowId| WindowInfo {
        id: *id,
        min: Size::default(),
    };
    windows.iter().map(info).collect()
}

fn arrangement<'a>(windows: &'a [WindowInfo], focused: WindowId) -> Arrangement<'a> {
    Arrangement {
        area: Rect::new(0, 0, AREA.0, AREA.1),
        gap: 10,
        windows,
        focused: Some(focused),
    }
}

fn plan_of(layout: &impl Layout, input: &Arrangement<'_>) -> Plan {
    let mut plan = Plan::default();
    layout.arrange(input, &mut plan);
    plan
}

fn place(window: WindowId, rect: Rect, area: Rect) -> Placement {
    Placement {
        window,
        rect,
        is_visible: rect.overlaps(area),
    }
}

fn direction_at(rect: Rect, at: Point) -> Direction {
    let x = (at.x - rect.left()) * 2 - rect.width();
    let y = (at.y - rect.top()) * 2 - rect.height();
    match (
        x.abs() * rect.height() > y.abs() * rect.width(),
        x < 0,
        y < 0,
    ) {
        (true, true, _) => Direction::Left,
        (true, false, _) => Direction::Right,
        (false, _, true) => Direction::Up,
        (false, _, false) => Direction::Down,
    }
}

fn hovered(plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Placement> {
    let is_hit = |placement: &&Placement| {
        placement.is_visible && placement.rect.contains(at) && !dragged.contains(&placement.window)
    };
    plan.placements.iter().rev().find(is_hit).copied()
}

fn nearest(plan: &Plan, from: WindowId, direction: Direction) -> Option<WindowId> {
    let from = plan.placement(from)?.rect;
    let distance = |to: Rect| match direction {
        Direction::Left => from.left() - to.right(),
        Direction::Right => to.left() - from.right(),
        Direction::Up => from.top() - to.bottom(),
        Direction::Down => to.top() - from.bottom(),
    };
    let candidates = plan.placements.iter();
    candidates
        .filter(|other| distance(other.rect) >= 0)
        .min_by_key(|other| distance(other.rect))
        .map(|other| other.window)
}

/// Columns on a strip that is wider than the area.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Scroller {
    columns: Vec<Group>,
    view: (usize, i32),
}

impl Scroller {
    fn column_of(&self, window: WindowId) -> Option<usize> {
        let mut columns = self.columns.iter();
        columns.position(|column| column.windows.contains(&window))
    }

    fn lefts(&self, input: &Arrangement<'_>) -> Vec<Option<i32>> {
        let mut left = 0;
        let columns = self.columns.iter().map(|column| {
            let takes_part = column.windows.iter().any(|window| input.has(*window));
            let start = takes_part.then_some(left);
            if takes_part {
                left += column.width.unwrap_or(400) + input.gap;
            }
            start
        });
        columns.collect()
    }
}

impl Layout for Scroller {
    fn contains(&self, window: WindowId) -> bool {
        self.column_of(window).is_some()
    }

    fn insert(&mut self, group: Group, target: Target, _: &Arrangement<'_>) {
        let (window, after) = match target {
            Target::Default(window) => (window, 1),
            Target::Beside(window, Direction::Left) => (Some(window), 0),
            Target::Beside(window, Direction::Right) => (Some(window), 1),
            Target::Beside(window, _) | Target::With(window) => {
                let column = self.column_of(window).unwrap();
                self.columns[column].windows.extend(group.windows);
                return;
            }
        };
        let near = window.and_then(|window| self.column_of(window));
        let index = near.map_or(self.columns.len(), |column| column + after);
        self.columns.insert(index, group);
        if index <= self.view.0 && self.columns.len() > 1 {
            self.view.0 += 1;
        }
    }

    fn take(&mut self, window: WindowId, whole_group: bool) -> Option<Group> {
        let index = self.column_of(window)?;
        if whole_group || self.columns[index].windows.len() == 1 {
            if index < self.view.0 {
                self.view.0 -= 1;
            }
            return Some(self.columns.remove(index));
        }
        let column = &mut self.columns[index];
        column.windows.retain(|other| *other != window);
        if column.selected == window {
            column.selected = column.windows[0];
        }
        Some(window.into())
    }

    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool {
        let before = self.clone();
        match *command {
            LayoutCommand::Reveal(window) => {
                let index = self.column_of(window).unwrap();
                self.columns[index].selected = window;
                let rect = plan_of(self, input).placement(window).unwrap().rect;
                if rect.left() < input.area.left() || rect.right() > input.area.right() {
                    self.view = (index, 0);
                }
            }
            LayoutCommand::Pan(by) => self.view.1 += by,
            LayoutCommand::MoveBoundary { index, by } => {
                let width = &mut self.columns[index].width;
                *width = Some((width.unwrap_or(400) + by).max(1));
            }
        }
        *self != before
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        plan.clear();
        let lefts = self.lefts(input);
        let anchor = lefts.iter().skip(self.view.0).flatten().next();
        let shift = anchor.copied().unwrap_or(0) + self.view.1;
        for (column, left) in self.columns.iter().zip(lefts) {
            let Some(left) = left else { continue };
            let width = column.width.unwrap_or(400);
            let rect = Rect::new(left - shift, 0, width, input.area.height());
            let windows = column.windows.iter().filter(|window| input.has(**window));
            let windows: Vec<_> = windows.copied().collect();
            plan.boundaries.push(Boundary {
                rect: Rect::new(rect.right(), 0, input.gap, rect.height()),
                moves_sideways: true,
            });
            if column.tabbed {
                for window in &windows {
                    let mut placement = place(*window, rect, input.area);
                    placement.is_visible &= *window == column.selected;
                    plan.placements.push(placement);
                }
                plan.groups.push(GroupPlacement {
                    windows,
                    selected: column.selected,
                    rect,
                });
                continue;
            }
            let split = rect.split(Axis::Vertical, input.gap, &vec![1; windows.len()]);
            plan.overflow |= !split.fits;
            for (window, rect) in windows.iter().zip(split.parts) {
                plan.placements.push(place(*window, rect, input.area));
            }
        }
    }

    fn neighbor(&self, _: &Plan, from: WindowId, direction: Direction) -> Option<WindowId> {
        let column = self.column_of(from)?;
        let windows = &self.columns[column].windows;
        let row = windows.iter().position(|window| *window == from)?;
        match direction {
            Direction::Left => Some(self.columns.get(column.checked_sub(1)?)?.selected),
            Direction::Right => Some(self.columns.get(column + 1)?.selected),
            Direction::Up => windows.get(row.checked_sub(1)?).copied(),
            Direction::Down => windows.get(row + 1).copied(),
        }
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        let hit = hovered(plan, dragged, at)?;
        Some(Target::Beside(hit.window, direction_at(hit.rect, at)))
    }
}

/// Nested splits and tabs. With `automatic`, a new window splits the one it
/// is dropped on and never joins it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Tree {
    root: Option<Node>,
    automatic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Tabs(Group),
    Split(Axis, [u32; 2], Box<[Node; 2]>),
}

impl Node {
    fn windows(&self) -> Vec<WindowId> {
        match self {
            Self::Tabs(group) => group.windows.clone(),
            Self::Split(_, _, children) => children.iter().flat_map(Self::windows).collect(),
        }
    }

    fn leaf(&mut self, window: WindowId) -> Option<&mut Self> {
        if !self.windows().contains(&window) {
            return None;
        }
        match self {
            Self::Tabs(_) => Some(self),
            Self::Split(_, _, children) => children.iter_mut().find_map(|node| node.leaf(window)),
        }
    }

    fn without(self, window: WindowId, whole: bool, taken: &mut Option<Group>) -> Option<Self> {
        match self {
            Self::Tabs(mut group) => {
                if !group.windows.contains(&window) {
                    return Some(Self::Tabs(group));
                }
                if whole || group.windows.len() == 1 {
                    *taken = Some(group);
                    return None;
                }
                *taken = Some(window.into());
                group.windows.retain(|other| *other != window);
                group.selected = group.windows[0];
                Some(Self::Tabs(group))
            }
            Self::Split(axis, weights, children) => {
                let children = children.map(|node| node.without(window, whole, taken));
                match children {
                    [Some(first), Some(second)] => {
                        Some(Self::Split(axis, weights, Box::new([first, second])))
                    }
                    [first, second] => first.or(second),
                }
            }
        }
    }

    fn arrange(&self, rect: Rect, input: &Arrangement<'_>, plan: &mut Plan) {
        match self {
            Self::Tabs(group) => {
                let here = group.windows.iter().filter(|window| input.has(**window));
                let windows: Vec<_> = here.copied().collect();
                let selected = if input.has(group.selected) {
                    group.selected
                } else {
                    windows[0]
                };
                for window in &windows {
                    let mut placement = place(*window, rect, input.area);
                    placement.is_visible &= *window == selected;
                    plan.placements.push(placement);
                }
                if group.tabbed {
                    plan.groups.push(GroupPlacement {
                        windows,
                        selected,
                        rect,
                    });
                }
            }
            Self::Split(axis, weights, children) => {
                let takes_part = |node: &&Node| node.windows().iter().any(|id| input.has(*id));
                let present: Vec<_> = children.iter().filter(takes_part).collect();
                if let [only] = present[..] {
                    return only.arrange(rect, input, plan);
                }
                let split = rect.split(*axis, input.gap, weights);
                plan.overflow |= !split.fits;
                let (first, second) = (split.parts[0], split.parts[1]);
                let sideways = *axis == Axis::Horizontal;
                let line = if sideways {
                    let width = second.left() - first.right();
                    Rect::new(first.right(), rect.top(), width, rect.height())
                } else {
                    let height = second.top() - first.bottom();
                    Rect::new(rect.left(), first.bottom(), rect.width(), height)
                };
                plan.boundaries.push(Boundary {
                    rect: line,
                    moves_sideways: sideways,
                });
                children[0].arrange(first, input, plan);
                children[1].arrange(second, input, plan);
            }
        }
    }

    fn resize(&mut self, rect: Rect, input: &Arrangement<'_>, index: &mut usize, by: i32) {
        let Self::Split(axis, weights, children) = self else {
            return;
        };
        let takes_part = |node: &Node| node.windows().iter().any(|id| input.has(*id));
        let present = children.each_ref().map(takes_part);
        if present != [true, true] {
            let place = usize::from(present[1]);
            return children[place].resize(rect, input, index, by);
        }
        let parts = rect.split(*axis, input.gap, weights).parts;
        if *index == 0 {
            let length = |rect: Rect| match axis {
                Axis::Horizontal => rect.width(),
                Axis::Vertical => rect.height(),
            };
            let both = length(parts[0]) + length(parts[1]);
            let first = (length(parts[0]) + by).clamp(1, both - 1);
            *weights = [first as u32 - 1, (both - first) as u32 - 1];
            *index = usize::MAX;
            return;
        }
        *index = index.wrapping_sub(1);
        for (child, rect) in children.iter_mut().zip(parts) {
            if *index != usize::MAX {
                child.resize(rect, input, index, by);
            }
        }
    }
}

impl Layout for Tree {
    fn contains(&self, window: WindowId) -> bool {
        let root = self.root.as_ref();
        root.is_some_and(|root| root.windows().contains(&window))
    }

    fn insert(&mut self, group: Group, target: Target, input: &Arrangement<'_>) {
        let Some(root) = &mut self.root else {
            self.root = Some(Node::Tabs(group));
            return;
        };
        let last = *root.windows().last().unwrap();
        let (window, direction) = match target {
            Target::Beside(window, direction) => (window, direction),
            Target::With(window) if !self.automatic => {
                if let Some(Node::Tabs(tabs)) = root.leaf(window) {
                    tabs.windows.extend(group.windows);
                    tabs.selected = group.selected;
                    tabs.tabbed = true;
                }
                return;
            }
            Target::Default(near) => {
                let near = near.unwrap_or(last);
                let mut plan = Plan::default();
                root.arrange(input.area, input, &mut plan);
                let rect = plan.placement(near).map(|placement| placement.rect);
                let is_wide = rect.is_none_or(|rect| rect.width() >= rect.height());
                let direction = if is_wide {
                    Direction::Right
                } else {
                    Direction::Down
                };
                (near, direction)
            }
            Target::With(window) => (window, Direction::Right),
        };
        let leaf = root.leaf(window).unwrap();
        let old = std::mem::replace(leaf, Node::Tabs(group.clone()));
        let new = Node::Tabs(group);
        let (axis, children) = match direction {
            Direction::Left => (Axis::Horizontal, [new, old]),
            Direction::Right => (Axis::Horizontal, [old, new]),
            Direction::Up => (Axis::Vertical, [new, old]),
            Direction::Down => (Axis::Vertical, [old, new]),
        };
        *leaf = Node::Split(axis, [1, 1], Box::new(children));
    }

    fn take(&mut self, window: WindowId, whole_group: bool) -> Option<Group> {
        let mut taken = None;
        let root = self.root.take()?;
        self.root = root.without(window, whole_group, &mut taken);
        taken
    }

    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool {
        let before = self.clone();
        let Some(root) = &mut self.root else {
            return false;
        };
        match *command {
            LayoutCommand::Reveal(window) => {
                if let Some(Node::Tabs(group)) = root.leaf(window) {
                    group.selected = window;
                }
            }
            LayoutCommand::Pan(_) => {}
            LayoutCommand::MoveBoundary { mut index, by } => {
                root.resize(input.area, input, &mut index, by);
            }
        }
        *self != before
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        plan.clear();
        if let Some(root) = &self.root
            && root.windows().iter().any(|window| input.has(*window))
        {
            root.arrange(input.area, input, plan);
        }
    }

    fn neighbor(&self, plan: &Plan, from: WindowId, direction: Direction) -> Option<WindowId> {
        nearest(plan, from, direction)
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        let hit = hovered(plan, dragged, at)?;
        let middle = hit.rect.shrink(hit.rect.width().min(hit.rect.height()) / 4);
        if middle.contains(at) && !self.automatic {
            return Some(Target::With(hit.window));
        }
        Some(Target::Beside(hit.window, direction_at(hit.rect, at)))
    }
}

/// One large window and a stack beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Master {
    order: Vec<WindowId>,
    share: [u32; 2],
}

fn insert_in_order(order: &mut Vec<WindowId>, group: Group, target: Target) {
    let (window, after) = match target {
        Target::Default(window) => (window, 1),
        Target::Beside(window, Direction::Left | Direction::Up) => (Some(window), 0),
        Target::Beside(window, _) | Target::With(window) => (Some(window), 1),
    };
    let near = window.and_then(|near| order.iter().position(|window| *window == near));
    let index = near.map_or(order.len(), |place| place + after);
    order.splice(index..index, group.windows);
}

fn take_from_order(order: &mut Vec<WindowId>, window: WindowId) -> Option<Group> {
    let index = order.iter().position(|other| *other == window)?;
    Some(order.remove(index).into())
}

impl Layout for Master {
    fn contains(&self, window: WindowId) -> bool {
        self.order.contains(&window)
    }

    fn insert(&mut self, group: Group, target: Target, _: &Arrangement<'_>) {
        insert_in_order(&mut self.order, group, target);
    }

    fn take(&mut self, window: WindowId, _: bool) -> Option<Group> {
        take_from_order(&mut self.order, window)
    }

    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool {
        let LayoutCommand::MoveBoundary { index: 0, by } = *command else {
            return false;
        };
        let parts = input.area.split(Axis::Horizontal, input.gap, &self.share);
        let [first, second] = parts.parts[..] else {
            return false;
        };
        let both = first.width() + second.width();
        let first = (first.width() + by).clamp(1, both - 1);
        let before = std::mem::replace(
            &mut self.share,
            [first as u32 - 1, (both - first) as u32 - 1],
        );
        self.share != before
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        plan.clear();
        let present = self.order.iter().filter(|window| input.has(**window));
        let present: Vec<_> = present.copied().collect();
        let Some((master, stack)) = present.split_first() else {
            return;
        };
        if stack.is_empty() {
            plan.placements.push(place(*master, input.area, input.area));
            return;
        }
        let sides = input.area.split(Axis::Horizontal, input.gap, &self.share);
        let (left, right) = (sides.parts[0], sides.parts[1]);
        plan.boundaries.push(Boundary {
            rect: Rect::new(
                left.right(),
                left.top(),
                right.left() - left.right(),
                left.height(),
            ),
            moves_sideways: true,
        });
        plan.placements.push(place(*master, left, input.area));
        let split = right.split(Axis::Vertical, input.gap, &vec![1; stack.len()]);
        plan.overflow = !sides.fits || !split.fits;
        for (window, rect) in stack.iter().zip(split.parts) {
            plan.placements.push(place(*window, rect, input.area));
        }
    }

    fn neighbor(&self, plan: &Plan, from: WindowId, direction: Direction) -> Option<WindowId> {
        nearest(plan, from, direction)
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        let hit = hovered(plan, dragged, at)?;
        Some(Target::Beside(hit.window, direction_at(hit.rect, at)))
    }
}

/// The windows, the area, the gap and the focus that a result was made for.
type Question = (Vec<WindowId>, Rect, i32, Option<WindowId>);

/// A layout whose rectangles are computed somewhere else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Remote {
    order: Vec<WindowId>,
    answer: Option<(Question, Vec<Rect>)>,
}

impl Remote {
    fn question(&self, input: &Arrangement<'_>) -> Question {
        let present = self.order.iter().filter(|window| input.has(**window));
        (
            present.copied().collect(),
            input.area,
            input.gap,
            input.focused,
        )
    }
}

impl Layout for Remote {
    fn contains(&self, window: WindowId) -> bool {
        self.order.contains(&window)
    }

    fn insert(&mut self, group: Group, target: Target, _: &Arrangement<'_>) {
        insert_in_order(&mut self.order, group, target);
    }

    fn take(&mut self, window: WindowId, _: bool) -> Option<Group> {
        take_from_order(&mut self.order, window)
    }

    fn command(&mut self, _: &LayoutCommand, _: &Arrangement<'_>) -> bool {
        false
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        plan.clear();
        let question = self.question(input);
        plan.waiting = self
            .answer
            .as_ref()
            .is_none_or(|(asked, _)| *asked != question);
        let rects = match &self.answer {
            Some((asked, rects)) if asked.0 == question.0 => rects.clone(),
            _ => vec![input.area; question.0.len()],
        };
        for (window, rect) in question.0.into_iter().zip(rects) {
            plan.placements.push(place(window, rect, input.area));
        }
    }

    fn neighbor(&self, plan: &Plan, from: WindowId, direction: Direction) -> Option<WindowId> {
        nearest(plan, from, direction)
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        let hit = hovered(plan, dragged, at)?;
        Some(Target::Beside(hit.window, direction_at(hit.rect, at)))
    }
}

/// Fills a layout with four windows and tries everything that every layout
/// has to stand. Returns it with its windows.
fn exercise<L: Layout + std::fmt::Debug>(mut layout: L) -> (L, Vec<WindowId>) {
    let mut ids = Ids::default();
    let windows: Vec<_> = (0..4).map(|_| ids.window()).collect();
    let all = infos(&windows);
    for (count, window) in windows.iter().enumerate() {
        let near = count.checked_sub(1).map(|before| windows[before]);
        let input = arrangement(&all[..count], *window);
        layout.insert((*window).into(), Target::Default(near), &input);
        assert!(layout.contains(*window));
    }
    let input = arrangement(&all, windows[3]);
    let whole = plan_of(&layout, &input);
    let mut placed: Vec<_> = whole.placements.iter().map(|other| other.window).collect();
    placed.sort();
    assert_eq!(placed, windows);

    let fewer = [all[0], all[2], all[3]];
    let without = plan_of(&layout, &arrangement(&fewer, windows[3]));
    assert!(without.placement(windows[1]).is_none());
    assert_eq!(without.placements.len(), 3);
    assert_eq!(plan_of(&layout, &input), whole);

    let empty = Rect::new(0, 0, 0, 0);
    let nowhere = plan_of(
        &layout,
        &Arrangement {
            area: empty,
            ..input
        },
    );
    assert!(nowhere.placements.iter().all(|other| !other.is_visible));

    let before = layout.clone();
    let taken = layout.take(windows[3], true).unwrap();
    assert!(!layout.contains(windows[3]));
    layout.insert(taken, Target::Default(Some(windows[2])), &input);
    assert_eq!(layout.take(ids.window(), false), None);
    let mut placed = plan_of(&layout, &input).placements;
    placed.sort_by_key(|other| other.window);
    assert_eq!(placed.len(), 4);
    (before, windows)
}

#[test]
fn a_scrolling_strip_fits_the_interface() {
    let (mut strip, windows) = exercise(Scroller::default());
    let all = infos(&windows);
    let input = arrangement(&all, windows[3]);
    assert!(
        !plan_of(&strip, &input)
            .placement(windows[3])
            .unwrap()
            .is_visible
    );
    assert!(strip.command(&LayoutCommand::Reveal(windows[3]), &input));
    assert!(
        plan_of(&strip, &input)
            .placement(windows[3])
            .unwrap()
            .is_visible
    );

    let left = |strip: &Scroller| {
        plan_of(strip, &input)
            .placement(windows[3])
            .unwrap()
            .rect
            .left()
    };
    let before = left(&strip);
    strip.take(windows[0], true);
    assert_eq!(left(&strip), before);
    assert!(strip.command(&LayoutCommand::Pan(-50), &input));
    assert_eq!(left(&strip), before + 50);

    let index = strip.column_of(windows[2]).unwrap();
    strip.command(&LayoutCommand::MoveBoundary { index, by: 30 }, &input);
    let width = plan_of(&strip, &input)
        .placement(windows[2])
        .unwrap()
        .rect
        .width();
    assert_eq!(width, 430);
}

#[test]
fn a_tree_with_tabs_fits_the_interface() {
    let (mut tree, windows) = exercise(Tree::default());
    let all = infos(&windows);
    let input = arrangement(&all, windows[1]);
    let plan = plan_of(&tree, &input);
    let onto = plan.placement(windows[0]).unwrap().rect;
    let middle = Point {
        x: (onto.left() + onto.right()) / 2,
        y: (onto.top() + onto.bottom()) / 2,
    };
    let target = tree.drop_target(&plan, &windows[1..2], middle).unwrap();
    assert_eq!(target, Target::With(windows[0]));

    let dragged = tree.take(windows[1], false).unwrap();
    tree.insert(dragged, target, &input);
    let plan = plan_of(&tree, &input);
    assert_eq!(plan.groups[0].windows, windows[..2]);
    assert!(!plan.placement(windows[0]).unwrap().is_visible);

    let tabs = tree.take(windows[0], true).unwrap();
    tree.insert(tabs, Target::Beside(windows[3], Direction::Left), &input);
    let groups = plan_of(&tree, &input).groups;
    assert_eq!(
        (&groups[0].windows[..], groups[0].selected),
        (&windows[..2], windows[1])
    );

    let line = plan_of(&tree, &input).boundaries[0].rect;
    tree.command(&LayoutCommand::MoveBoundary { index: 0, by: 60 }, &input);
    let moved = plan_of(&tree, &input).boundaries[0].rect;
    assert!((moved.left() + moved.top() - line.left() - line.top() - 60).abs() <= 1);
}

#[test]
fn a_master_with_a_visitor_fits_the_interface() {
    let (mut master, windows) = exercise(Master {
        order: Vec::new(),
        share: [1, 1],
    });
    let all = infos(&windows);
    let input = arrangement(&all, windows[0]);
    let with_visitor = plan_of(&master, &input);
    let without = plan_of(&master, &arrangement(&all[1..], windows[1]));
    assert_eq!(without.placement(windows[1]).unwrap().rect.left(), 0);
    assert_eq!(plan_of(&master, &input), with_visitor);

    master.command(&LayoutCommand::MoveBoundary { index: 0, by: 100 }, &input);
    let width = plan_of(&master, &input)
        .placement(windows[0])
        .unwrap()
        .rect
        .width();
    assert_eq!(width, 595);
}

#[test]
fn a_tree_that_splits_by_the_pointer_fits_the_interface() {
    let (mut tree, windows) = exercise(Tree {
        automatic: true,
        ..Tree::default()
    });
    let all = infos(&windows);
    let input = arrangement(&all, windows[0]);
    let plan = plan_of(&tree, &input);
    let onto = plan.placement(windows[0]).unwrap().rect;
    let near_the_top = Point {
        x: (onto.left() + onto.right()) / 2,
        y: onto.top() + 5,
    };
    let target = tree
        .drop_target(&plan, &windows[3..], near_the_top)
        .unwrap();
    let dragged = tree.take(windows[3], false).unwrap();
    tree.insert(dragged, target, &input);
    let plan = plan_of(&tree, &input);
    let rect = |window: WindowId| plan.placement(window).unwrap().rect;
    assert!(rect(windows[3]).bottom() < rect(windows[0]).top());
}

#[test]
fn a_layout_that_is_computed_elsewhere_fits_the_interface() {
    let (mut remote, windows) = exercise(Remote::default());
    let all = infos(&windows);
    let input = arrangement(&all, windows[0]);
    assert!(plan_of(&remote, &input).waiting);

    let question = remote.question(&input);
    let rects = vec![Rect::new(5, 5, 50, 50); 4];
    remote.answer = Some((question, rects.clone()));
    let plan = plan_of(&remote, &input);
    assert!(!plan.waiting);
    assert_eq!(plan.placements[0].rect, rects[0]);

    let later = plan_of(&remote, &arrangement(&all, windows[1]));
    assert!(later.waiting);
    assert_eq!(later.placements[0].rect, rects[0]);
}

#[test]
fn a_window_that_is_alone_can_have_no_gaps() {
    let area = Rect::new(0, 0, 100, 100);
    let gaps = Gaps {
        inner: 4,
        outer: 10,
        none_when_alone: true,
    };
    assert_eq!(gaps.apply(area, 1), (area, 0));
    assert_eq!(gaps.apply(area, 2), (Rect::new(10, 10, 80, 80), 4));
}
