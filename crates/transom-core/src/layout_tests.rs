use super::*;
use crate::{
    geometry::{Axis, nearest},
    id::Ids,
};

const AREA: (i32, i32) = (1000, 600);

pub(crate) fn infos(windows: &[WindowId]) -> Vec<WindowInfo> {
    let info = |id: &WindowId| WindowInfo {
        id: *id,
        min: Size::default(),
    };
    windows.iter().map(info).collect()
}

pub(crate) fn arrangement<'a>(windows: &'a [WindowInfo], focused: WindowId) -> Arrangement<'a> {
    Arrangement {
        area: Rect::new(0, 0, AREA.0, AREA.1),
        gap: 10,
        windows,
        focused: Some(focused),
    }
}

pub(crate) fn plan_of(layout: &impl Layout, input: &Arrangement<'_>) -> Plan {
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

fn next_to(plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
    let Step::Toward(direction) = step else {
        return None;
    };
    let others = plan.placements.iter();
    let others = others.map(|other| (other.window, other.rect));
    nearest(plan.placement(from)?.rect, direction, others)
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
            LayoutCommand::View(_) | LayoutCommand::Window(..) => {}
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

    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
        next_to(plan, from, step)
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

    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
        next_to(plan, from, step)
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

    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
        next_to(plan, from, step)
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        let hit = hovered(plan, dragged, at)?;
        Some(Target::Beside(hit.window, direction_at(hit.rect, at)))
    }
}

/// Fills a layout with four windows and tries everything that every layout
/// has to stand. Returns it with its windows.
pub(crate) fn exercise<L: Layout + std::fmt::Debug>(mut layout: L) -> (L, Vec<WindowId>) {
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
