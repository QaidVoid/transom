//! A master area with a stack beside it.

use crate::{
    geometry::{Axis, Direction, Point, Rect, Share, nearest},
    id::WindowId,
    layout::{
        Arrangement, Boundary, Change, Group, Layout, LayoutCommand, Placement, Plan, Step, Target,
        WindowCommand, hovered, move_line,
    },
};

/// The settings of the tile layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileSettings {
    /// Where the master area is.
    pub side: Direction,
    /// The part of the space that the master area has, in millionths.
    pub share: u32,
    /// How many windows the master area has.
    pub masters: u32,
    /// Whether a new window becomes the first master. Otherwise it goes to
    /// the stack.
    pub new_is_master: bool,
}

impl Default for TileSettings {
    fn default() -> Self {
        Self {
            side: Direction::Left,
            share: 550_000,
            masters: 1,
            new_is_master: false,
        }
    }
}

/// The weight of a window that has the usual size.
const USUAL: u32 = 1 << 16;

/// The windows in one order, of which the first ones are masters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tile {
    settings: TileSettings,
    order: Vec<WindowId>,
    /// The size of each place in the order, compared with the others beside
    /// it. Two windows that change places also change their size.
    weights: Vec<u32>,
    masters: Option<u32>,
    /// The weights of the two areas, that of the masters first.
    split: Option<[u32; 2]>,
    revealed: Option<WindowId>,
    /// The window that was revealed last in the other area.
    across: Option<WindowId>,
}

/// One of the two areas, or the only one.
struct Side {
    rect: Rect,
    places: Vec<usize>,
    rects: Vec<Rect>,
}

impl Tile {
    pub(crate) fn new(settings: TileSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    pub(crate) fn configure(&mut self, settings: &TileSettings) {
        self.settings.clone_from(settings);
    }

    fn position(&self, window: WindowId) -> Option<usize> {
        self.order.iter().position(|other| *other == window)
    }

    fn masters(&self) -> usize {
        self.masters.unwrap_or(self.settings.masters) as usize
    }

    /// The axis along which the two areas are beside each other.
    fn axis(&self) -> Axis {
        match self.settings.side {
            Direction::Left | Direction::Right => Axis::Horizontal,
            Direction::Up | Direction::Down => Axis::Vertical,
        }
    }

    /// The areas that have windows, that of the masters first, and whether
    /// everything fits.
    fn sides(&self, input: &Arrangement<'_>) -> (Vec<Side>, bool) {
        let (axis, across) = (self.axis(), self.axis().other());
        let is_present = |place: &usize| input.has(self.order[*place]);
        let mut masters: Vec<_> = (0..self.order.len()).filter(is_present).collect();
        let stack = masters.split_off(self.masters().min(masters.len()));
        let min = |place: usize, axis| input.min(self.order[place], axis);

        let (areas, mut fits) = if masters.is_empty() || stack.is_empty() {
            (vec![(input.area, [masters, stack].concat())], true)
        } else {
            let share = self.settings.share.clamp(1, 999_999);
            let weights = self.split.unwrap_or([share, 1_000_000 - share]);
            let mut areas = [(masters, weights[0]), (stack, weights[1])];
            let is_last = matches!(self.settings.side, Direction::Right | Direction::Down);
            if is_last {
                areas.reverse();
            }
            let shares = areas.each_ref().map(|(places, weight)| Share {
                weight: *weight,
                min: places.iter().map(|place| min(*place, axis)).max(),
            });
            let split = input.area.split(axis, input.gap, &shares);
            let places = areas.into_iter().map(|(places, _)| places);
            let mut areas: Vec<_> = split.parts.into_iter().zip(places).collect();
            if is_last {
                areas.reverse();
            }
            (areas, split.fits)
        };

        let sides = areas.into_iter().map(|(rect, places)| {
            let share = |place: &usize| Share {
                weight: self.weights[*place],
                min: Some(min(*place, across)),
            };
            let shares: Vec<_> = places.iter().map(share).collect();
            let split = rect.split(across, input.gap, &shares);
            fits &= split.fits;
            Side {
                rect,
                places,
                rects: split.parts,
            }
        });
        (sides.collect(), fits)
    }

    fn insert_at(&mut self, place: usize, windows: Vec<WindowId>) {
        let weights = windows.iter().map(|_| USUAL);
        self.weights.splice(place..place, weights);
        self.order.splice(place..place, windows);
    }

    /// Gives the windows of one area these lengths, as far as they fit.
    fn set_lengths(&mut self, places: &[usize], lengths: &[i32]) {
        let spare = |length: &i32| i64::from((*length - 1).max(0));
        let total = lengths.iter().map(spare).sum::<i64>().max(1);
        let whole = i64::from(USUAL) * places.len() as i64;
        for (place, length) in places.iter().zip(lengths) {
            let weight = spare(length) * whole / total;
            self.weights[*place] = weight.clamp(1, i64::from(u32::MAX)) as u32;
        }
    }

    fn set_split(&mut self, masters: i32, both: i32) {
        let masters = masters.clamp(1, (both - 1).max(1));
        let weight = |length: i32| (length - 1).max(1).unsigned_abs();
        self.split = Some([weight(masters), weight(both - masters)]);
    }

    fn resize(&mut self, window: WindowId, axis: Axis, change: Change, input: &Arrangement<'_>) {
        let sides = self.sides(input).0;
        let is_here = |place: &usize| self.order[*place] == window;
        let Some(index) = sides
            .iter()
            .position(|side| side.places.iter().any(is_here))
        else {
            return;
        };
        let new = |now, space| change.apply_to_pixels(now, space, input.gap);
        if axis == self.axis() {
            let [masters, stack] = &sides[..] else {
                return;
            };
            let both = masters.rect.length(axis) + stack.rect.length(axis);
            let length = new(sides[index].rect.length(axis), input.area.length(axis));
            let length = if index == 0 {
                length
            } else {
                both.saturating_sub(length)
            };
            return self.set_split(length, both);
        }
        let side = &sides[index];
        let row = side.places.iter().position(is_here).unwrap_or(0);
        let mut lengths: Vec<_> = side.rects.iter().map(|rect| rect.length(axis)).collect();
        let whole: i32 = lengths.iter().sum();
        let others = whole - lengths[row];
        if others == 0 {
            return;
        }
        let length = new(lengths[row], side.rect.length(axis));
        let length = length.clamp(1, (whole - lengths.len() as i32 + 1).max(1));
        for other in &mut lengths {
            *other = (i64::from(*other) * i64::from(whole - length) / i64::from(others)) as i32;
        }
        lengths[row] = length;
        self.set_lengths(&side.places, &lengths);
    }

    fn change(&mut self, window: WindowId, command: WindowCommand, input: &Arrangement<'_>) {
        let Some(place) = self.position(window) else {
            return;
        };
        match command {
            WindowCommand::Move { direction, .. } => {
                let mut plan = Plan::default();
                self.arrange(input, &mut plan);
                let other = self.neighbor(&plan, window, Step::Toward(direction));
                if let Some(other) = other.and_then(|other| self.position(other)) {
                    self.order.swap(place, other);
                }
            }
            WindowCommand::MoveToEdge { last } => {
                let window = self.order.remove(place);
                let end = if last { self.order.len() } else { 0 };
                self.order.insert(end, window);
            }
            WindowCommand::Promote => {
                let first_of_stack = self.masters().max(1);
                let other = if place == 0 { first_of_stack } else { 0 };
                if other < self.order.len() {
                    self.order.swap(place, other);
                }
            }
            WindowCommand::MasterCount(by) => {
                let now = self.masters().min(self.order.len()) as u32;
                let new = now.saturating_add_signed(by).min(self.order.len() as u32);
                if new != now {
                    self.masters = Some(new);
                }
            }
            WindowCommand::Width(change) => self.resize(window, Axis::Horizontal, change, input),
            WindowCommand::Height(change) => self.resize(window, Axis::Vertical, change, input),
            WindowCommand::ResetHeight => self.weights[place] = USUAL,
            WindowCommand::Join
            | WindowCommand::Expel
            | WindowCommand::CycleWidth { .. }
            | WindowCommand::ToggleFullWidth
            | WindowCommand::FillWidth
            | WindowCommand::CycleHeight { .. }
            | WindowCommand::ToggleTabbed
            | WindowCommand::Center
            | WindowCommand::CenterVisible => {}
        }
    }

    /// Moves a window next to another one. Every place keeps its size.
    fn put(&mut self, window: WindowId, target: Target) {
        let (near, is_after) = match target {
            Target::Default(_) => return,
            Target::Beside(near, Direction::Left | Direction::Up) => (near, false),
            Target::Beside(near, _) | Target::With(near) => (near, true),
        };
        let place = self.position(window);
        if let Some(place) = place.filter(|_| near != window && self.position(near).is_some()) {
            self.order.remove(place);
            let near = self.position(near).unwrap_or_default();
            self.order.insert(near + usize::from(is_after), window);
        }
    }

    fn reveal(&mut self, window: WindowId) {
        let is_master = |window| self.position(window) < Some(self.masters());
        if let Some(before) = self.revealed
            && is_master(before) != is_master(window)
        {
            self.across = Some(before);
        }
        self.revealed = Some(window);
    }
}

impl Layout for Tile {
    fn groups(&self) -> Vec<Group> {
        self.order.iter().copied().map(Group::from).collect()
    }

    fn insert(&mut self, group: Group, target: Target, _: &Arrangement<'_>) {
        let end = self.order.len();
        let place = match target {
            Target::Default(_) if self.settings.new_is_master => 0,
            Target::Default(near) => {
                let near = near.and_then(|near| self.position(near));
                near.map_or(end, |near| (near + 1).max(self.masters()).min(end))
            }
            Target::Beside(near, Direction::Left | Direction::Up) => {
                self.position(near).unwrap_or(end)
            }
            Target::Beside(near, _) | Target::With(near) => {
                self.position(near).map_or(end, |near| near + 1)
            }
        };
        self.insert_at(place, group.windows);
    }

    fn take(&mut self, window: WindowId, _: bool) -> Option<Group> {
        let place = self.position(window)?;
        self.weights.remove(place);
        Some(self.order.remove(place).into())
    }

    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool {
        let before = self.clone();
        match *command {
            LayoutCommand::Reveal(window) | LayoutCommand::Use(window) => self.reveal(window),
            LayoutCommand::View(_) => {}
            LayoutCommand::Window(window, command) => self.change(window, command, input),
            LayoutCommand::Put(window, target) => self.put(window, target),
            LayoutCommand::Resize { window, grips, by } => {
                let axes = [(Axis::Horizontal, by.x), (Axis::Vertical, by.y)];
                for ((axis, by), grip) in axes.into_iter().zip(grips) {
                    let mut plan = Plan::default();
                    self.arrange(input, &mut plan);
                    let line = plan.line_at(window, axis, grip).filter(|_| by != 0);
                    if let Some(index) = line {
                        self.command(&LayoutCommand::MoveBoundary { index, by }, input);
                    }
                }
            }
            LayoutCommand::MoveBoundary { mut index, by } => {
                let (axis, sides) = (self.axis(), self.sides(input).0);
                if let [masters, stack] = &sides[..] {
                    if index == 0 {
                        let is_last =
                            matches!(self.settings.side, Direction::Right | Direction::Down);
                        let by = if is_last { by.saturating_neg() } else { by };
                        let length = masters.rect.length(axis);
                        let both = length + stack.rect.length(axis);
                        self.set_split(length.saturating_add(by), both);
                        return *self != before;
                    }
                    index -= 1;
                }
                for side in sides {
                    let lines = side.places.len().saturating_sub(1);
                    if index < lines {
                        let rects = side.rects.iter();
                        let mut lengths: Vec<_> =
                            rects.map(|rect| rect.length(axis.other())).collect();
                        move_line(&mut lengths, index, by);
                        self.set_lengths(&side.places, &lengths);
                        break;
                    }
                    index -= lines;
                }
            }
        }
        *self != before
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        plan.clear();
        let axis = self.axis();
        let (sides, fits) = self.sides(input);
        plan.overflow = !fits;
        if let [masters, stack] = &sides[..] {
            plan.boundaries
                .push(Boundary::between(masters.rect, stack.rect, axis));
        }
        for side in &sides {
            for pair in side.rects.windows(2) {
                let line = Boundary::between(pair[0], pair[1], axis.other());
                plan.boundaries.push(line);
            }
            for (place, rect) in side.places.iter().zip(&side.rects) {
                plan.placements.push(Placement {
                    window: self.order[*place],
                    rect: *rect,
                    is_visible: rect.overlaps(input.area),
                });
            }
        }
    }

    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
        let windows = plan.placements.iter().map(|placement| placement.window);
        let direction = match step {
            Step::First => return windows.min_by_key(|window| self.position(*window)),
            Step::Last => return windows.max_by_key(|window| self.position(*window)),
            Step::Toward(direction) => direction,
        };
        let from = plan.placement(from)?.rect;
        let others = || {
            plan.placements
                .iter()
                .map(|other| (other.window, other.rect))
        };
        let next = nearest(from, direction, others())?;
        let beside = |rect: Rect| nearest(from, direction, [((), rect)].into_iter()).is_some();
        let is_across = |rect: Rect| match self.axis() {
            Axis::Horizontal => {
                matches!(direction, Direction::Left | Direction::Right) && beside(rect)
            }
            Axis::Vertical => matches!(direction, Direction::Up | Direction::Down) && beside(rect),
        };
        let across = self.across.and_then(|window| plan.placement(window));
        let across = across.filter(|placement| is_across(placement.rect));
        Some(across.map_or(next, |placement| placement.window))
    }

    /// A window goes before or after the one below the pointer, whichever keeps
    /// it in the area of that one.
    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        let hit = hovered(plan, dragged, at)?;
        let middle = hit.rect.center();
        let is_after = match self.axis() {
            Axis::Horizontal => at.y >= middle.y,
            Axis::Vertical => at.x >= middle.x,
        };
        let present = self.order.iter();
        let mut present = present.filter(|window| plan.placement(**window).is_some());
        let is_master =
            present.clone().position(|other| *other == hit.window) < Some(self.masters());
        let mut others = present.by_ref().filter(|window| !dragged.contains(window));
        let place = others.position(|other| *other == hit.window)?;
        let is_beside = |is_after| (place + usize::from(is_after) < self.masters()) == is_master;
        let side = match (self.axis(), is_after == is_beside(is_after)) {
            (Axis::Horizontal, false) => Direction::Up,
            (Axis::Horizontal, true) => Direction::Down,
            (Axis::Vertical, false) => Direction::Left,
            (Axis::Vertical, true) => Direction::Right,
        };
        Some(Target::Beside(hit.window, side))
    }
}

#[cfg(test)]
#[path = "tile_tests.rs"]
mod tests;
