//! An endless strip of columns that scrolls sideways.

use crate::{
    floating::Grip,
    geometry::{Axis, Direction, Point, Rect, Share, divide},
    id::WindowId,
    layout::{
        Arrangement, Boundary, Group, GroupPlacement, Height, Layout, LayoutCommand, Length,
        Placement, Plan, Step, Target, ViewChange, WindowCommand, direction_at, hovered, move_line,
    },
};

/// The settings of the scroller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollerSettings {
    /// The width of a new column.
    pub default_width: Length,
    /// The widths to choose from, from narrow to wide.
    pub preset_widths: Vec<Length>,
    /// The heights to choose from, from low to high.
    pub preset_heights: Vec<Length>,
    /// When the focused column goes to the center.
    pub centering: Centering,
    /// Whether a column that is alone is always centered.
    pub center_single: bool,
}

impl Default for ScrollerSettings {
    fn default() -> Self {
        let third = Length::Share(333_333);
        let half = Length::Share(500_000);
        let two_thirds = Length::Share(666_667);
        Self {
            default_width: half,
            preset_widths: vec![third, half, two_thirds],
            preset_heights: vec![third, half, two_thirds],
            centering: Centering::Never,
            center_single: false,
        }
    }
}

/// When the focused column goes to the center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Centering {
    /// The view moves only as far as it takes to show the whole column.
    Never,
    /// It is always in the center.
    Always,
    /// It goes to the center when it does not fit beside the one that had the
    /// focus before.
    OnOverflow,
}

/// The columns and the part of them that is in view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scroller {
    settings: ScrollerSettings,
    columns: Vec<Group>,
    view: View,
    held: Option<Held>,
    /// Whether somebody moved the view, so that it stays there until another
    /// window is revealed.
    is_free: bool,
    revealed: Option<WindowId>,
}

/// The view is tied to a column, so that it stays when something changes
/// farther left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct View {
    column: usize,
    /// Where the left edge of the column is, seen from that of the area.
    left: i32,
}

/// The view as it was before somebody took hold of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    window: Option<WindowId>,
    left: i32,
    is_free: bool,
}

/// A column that takes part, with its distance from the left edge of the area.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    index: usize,
    left: i64,
    width: i32,
}

impl Shown {
    fn right(&self) -> i64 {
        self.left + i64::from(self.width)
    }

    fn is_whole(&self, space: i64) -> bool {
        self.left >= 0 && self.right() <= space
    }

    fn rect(&self, area: Rect) -> Rect {
        let left = narrow(i64::from(area.left()) + self.left);
        let left = left.clamp(-FAR_AWAY, FAR_AWAY - self.width);
        Rect::new(left, area.top(), self.width, area.height())
    }
}

impl Scroller {
    pub(crate) fn new(settings: ScrollerSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    pub(crate) fn configure(&mut self, settings: &ScrollerSettings) {
        self.settings.clone_from(settings);
    }

    fn column_of(&self, window: WindowId) -> Option<usize> {
        self.columns
            .iter()
            .position(|column| column.windows.contains(&window))
    }

    fn width(&self, column: &Group, input: &Arrangement<'_>) -> i32 {
        let width = if column.is_full_width {
            input.area.width()
        } else {
            let length = column.width.unwrap_or(self.settings.default_width);
            length.resolve(input.area.width(), input.gap)
        };
        let taking_part = input.windows.iter();
        taking_part
            .filter(|info| column.windows.contains(&info.id))
            .map(|info| info.min.width)
            .fold(width, i32::max)
            .min(FAR_AWAY / 4)
    }

    /// The columns that take part, from left to right.
    fn shown(&self, input: &Arrangement<'_>) -> Vec<Shown> {
        let mut shown = Vec::with_capacity(self.columns.len());
        let mut left = 0;
        for (index, column) in self.columns.iter().enumerate() {
            if column.windows.iter().any(|window| input.has(*window)) {
                let width = self.width(column, input);
                shown.push(Shown { index, left, width });
                left += i64::from(width) + i64::from(input.gap);
            }
        }
        let mut columns = shown.iter();
        let anchor = columns
            .find(|column| column.index >= self.view.column)
            .or(shown.last())
            .map_or(0, |column| column.left);
        for column in &mut shown {
            column.left += i64::from(self.view.left) - anchor;
        }
        shown
    }

    fn look_at(&mut self, column: usize, left: i64) {
        let left = narrow(left);
        self.view = View { column, left };
    }

    /// Ties the view to a column, so that this one stays where it is when
    /// something changes.
    fn anchor(&mut self, index: usize, input: &Arrangement<'_>) {
        let shown = self.shown(input);
        if let Some(column) = shown.iter().find(|column| column.index == index) {
            self.look_at(index, column.left);
        }
    }

    /// Brings a column into view, by the rules of the settings.
    fn reveal(&mut self, window: WindowId, input: &Arrangement<'_>) {
        let Some(index) = self.column_of(window) else {
            return;
        };
        self.columns[index].selected = window;
        let before = self.revealed.replace(window);
        let shown = self.shown(input);
        let space = i64::from(input.area.width());
        let is_left_alone = self.held.is_some() || (self.is_free && before == Some(window));
        let is_in_view = |column: &Shown| column.right() > 0 && column.left < space;
        if is_left_alone && shown.iter().any(is_in_view) {
            return;
        }
        self.is_free = false;
        let Some(column) = shown.iter().find(|column| column.index == index) else {
            return;
        };
        let width = i64::from(column.width);
        let center = (space - width) / 2;
        let nearest = column.left.min(space - width).max(0);
        let without_blank = || {
            let shift = nearest - column.left;
            let first = shown[0].left + shift;
            let last = shown[shown.len() - 1].right() + shift;
            nearest - first.max(0) + (space - last).clamp(0, (-first).max(0))
        };
        let left = match self.settings.centering {
            _ if shown.len() == 1 && self.settings.center_single => center,
            Centering::Always => center,
            Centering::Never => without_blank(),
            Centering::OnOverflow if nearest == column.left => nearest,
            Centering::OnOverflow => {
                let before = before.and_then(|window| self.column_of(window));
                let before = shown.iter().find(|column| Some(column.index) == before);
                let fits = before.is_some_and(|before| {
                    let from = before.left.min(column.left);
                    before.right().max(column.right()) - from <= space
                });
                if fits { without_blank() } else { center }
            }
        };
        self.look_at(index, left);
    }

    fn insert_column(&mut self, index: usize, mut column: Group) {
        column.width.get_or_insert(self.settings.default_width);
        column
            .heights
            .resize(column.windows.len(), Height::default());
        if index <= self.view.column && !self.columns.is_empty() {
            self.view.column += 1;
        }
        self.columns.insert(index, column);
    }

    fn remove_column(&mut self, index: usize) -> Group {
        if index < self.view.column {
            self.view.column -= 1;
        }
        self.columns.remove(index)
    }

    /// Adds windows to a column, at a place in it.
    fn join(&mut self, index: usize, row: usize, group: Group) {
        let column = &mut self.columns[index];
        let height = column.usual_height();
        column.selected = group.selected;
        column
            .heights
            .splice(row..row, group.windows.iter().map(|_| height));
        column.windows.splice(row..row, group.windows);
    }

    /// Takes one window out of a column that has others.
    fn leave(&mut self, index: usize, row: usize) -> Group {
        let column = &mut self.columns[index];
        let window = column.windows.remove(row);
        column.heights.remove(row);
        if column.selected == window {
            column.selected = column.windows[row.min(column.windows.len() - 1)];
        }
        Group::from(window)
    }

    fn change(&mut self, window: WindowId, command: WindowCommand, input: &Arrangement<'_>) {
        let Some(index) = self.column_of(window) else {
            return;
        };
        self.anchor(index, input);
        self.is_free &= self.revealed != Some(window);
        let column = &self.columns[index];
        let row = column.row(window);
        let is_alone = column.windows.len() == 1;
        match command {
            WindowCommand::Move {
                direction: direction @ (Direction::Up | Direction::Down),
                ..
            } => {
                let other = match direction {
                    Direction::Up => row.checked_sub(1),
                    _ => Some(row + 1).filter(|row| *row < column.windows.len()),
                };
                if let Some(other) = other {
                    let column = &mut self.columns[index];
                    column.windows.swap(row, other);
                    column.heights.swap(row, other);
                }
            }
            WindowCommand::Move {
                direction,
                whole_group: true,
            } => {
                let target = match direction {
                    Direction::Left => index.checked_sub(1),
                    _ => Some(index + 1).filter(|index| *index < self.columns.len()),
                };
                if let Some(target) = target {
                    self.move_column(index, target);
                }
            }
            WindowCommand::Move { direction, .. } if is_alone => {
                let target = match direction {
                    Direction::Left => index.checked_sub(1),
                    _ => Some(index + 1).filter(|index| *index < self.columns.len()),
                };
                if let Some(target) = target {
                    let group = self.remove_column(index);
                    let target = if target > index { target - 1 } else { target };
                    self.join(target, self.columns[target].windows.len(), group);
                }
            }
            WindowCommand::Move { direction, .. } => {
                let width = self.columns[index].width;
                let mut group = self.leave(index, row);
                group.width = width;
                let target = if direction == Direction::Left {
                    index
                } else {
                    index + 1
                };
                self.insert_column(target, group);
            }
            WindowCommand::MoveToEdge { last } => {
                let target = if last { self.columns.len() - 1 } else { 0 };
                self.move_column(index, target);
            }
            WindowCommand::Join => {
                if let Some(next) = self.columns.get(index + 1) {
                    let is_alone = next.windows.len() == 1;
                    let group = if is_alone {
                        self.remove_column(index + 1)
                    } else {
                        self.leave(index + 1, 0)
                    };
                    let selected = self.columns[index].selected;
                    self.join(index, self.columns[index].windows.len(), group);
                    self.columns[index].selected = selected;
                }
            }
            WindowCommand::Expel => {
                if !is_alone {
                    let width = self.columns[index].width;
                    let mut group = self.leave(index, self.columns[index].windows.len() - 1);
                    group.width = width;
                    self.insert_column(index + 1, group);
                }
            }
            WindowCommand::Width(change) => {
                let now = self.width(&self.columns[index], input);
                let set = self.columns[index].width;
                let set = set.unwrap_or(self.settings.default_width);
                let width = change.apply(Some(set), now, input.area.width(), input.gap);
                self.set_width(index, width);
            }
            WindowCommand::CycleWidth { forward } => {
                let now = self.width(&self.columns[index], input);
                let space = input.area.width();
                let presets = &self.settings.preset_widths;
                if let Some(next) = next_preset(presets, now, space, input.gap, forward) {
                    self.set_width(index, next);
                }
            }
            WindowCommand::ToggleFullWidth => {
                let column = &mut self.columns[index];
                column.is_full_width = !column.is_full_width;
            }
            WindowCommand::FillWidth => self.fill_width(index, input),
            WindowCommand::Height(change) => {
                let (now, space) = self.height(index, window, input);
                let height = &mut self.columns[index].heights[row];
                let set = match *height {
                    Height::Fixed(length) => Some(length),
                    Height::Auto(_) => None,
                };
                *height = Height::Fixed(change.apply(set, now, space, input.gap));
            }
            WindowCommand::CycleHeight { forward } => {
                let (now, space) = self.height(index, window, input);
                let presets = &self.settings.preset_heights;
                if let Some(next) = next_preset(presets, now, space, input.gap, forward) {
                    self.columns[index].heights[row] = Height::Fixed(next);
                }
            }
            WindowCommand::ResetHeight => {
                self.columns[index].heights[row] = Height::default();
                self.columns[index].heights[row] = self.columns[index].usual_height();
            }
            WindowCommand::ToggleTabbed => {
                let column = &mut self.columns[index];
                column.tabbed = !column.tabbed;
            }
            WindowCommand::Promote | WindowCommand::MasterCount(_) => {}
            WindowCommand::Center => {
                let width = self.width(&self.columns[index], input);
                self.look_at(index, i64::from(input.area.width() - width) / 2);
                self.is_free = true;
            }
            WindowCommand::CenterVisible => {
                if let Some((first, width)) = self.whole_in_view(index, input) {
                    self.look_at(first, (i64::from(input.area.width()) - width) / 2);
                    self.is_free = true;
                }
            }
        }
    }

    fn move_column(&mut self, index: usize, target: usize) {
        if index != target {
            let column = self.remove_column(index);
            self.insert_column(target, column);
        }
    }

    fn set_width(&mut self, index: usize, width: Length) {
        let column = &mut self.columns[index];
        column.width = Some(width);
        column.is_full_width = false;
    }

    /// The height of a window and that of its column.
    fn height(&self, index: usize, window: WindowId, input: &Arrangement<'_>) -> (i32, i32) {
        let space = input.area.height();
        let rows = self.rows(&self.columns[index], input.area, input).0;
        let found = rows.iter().find(|(other, _)| *other == window);
        (found.map_or(space, |(_, rect)| rect.height()), space)
    }

    /// The first of the columns that are wholly in view, when this one is
    /// among them, and the width of all of them.
    fn whole_in_view(&self, index: usize, input: &Arrangement<'_>) -> Option<(usize, i64)> {
        let shown = self.shown(input);
        let space = i64::from(input.area.width());
        let mut whole = shown.iter().filter(|column| column.is_whole(space));
        whole.clone().find(|column| column.index == index)?;
        let first = whole.next()?;
        let last = whole.next_back().unwrap_or(first);
        Some((first.index, last.right() - first.left))
    }

    fn fill_width(&mut self, index: usize, input: &Arrangement<'_>) {
        let space = input.area.width();
        let now = self.width(&self.columns[index], input);
        let in_view = self.whole_in_view(index, input);
        let (first, used) = in_view.unwrap_or((index, i64::from(now)));
        let free = (i64::from(space) - used).max(0);
        let width = narrow(i64::from(now) + free);
        self.set_width(index, Length::share_of(width, space, input.gap));
        self.look_at(first, 0);
    }

    /// The windows of a column that take part, from top to bottom, and
    /// whether they fit.
    fn rows(
        &self,
        column: &Group,
        rect: Rect,
        input: &Arrangement<'_>,
    ) -> (Vec<(WindowId, Rect)>, bool) {
        let rows = column.windows.iter().zip(&column.heights);
        let rows: Vec<_> = rows
            .filter(|(window, _)| input.has(**window))
            .map(|(window, height)| {
                let min = input.min(*window, Axis::Vertical).max(1);
                let need = match height {
                    Height::Fixed(length) => length.resolve(rect.height(), input.gap).max(min),
                    Height::Auto(_) => min,
                };
                (*window, *height, need)
            })
            .collect();
        let place = |rects: Vec<Rect>| {
            let windows = rows.iter().map(|(window, ..)| *window);
            windows.zip(rects).collect()
        };

        let count = rows.len() as i64;
        let space = i64::from(rect.height()) - i64::from(input.gap) * (count - 1).max(0);
        let needed: i64 = rows.iter().map(|(.., need)| i64::from(*need)).sum();
        if needed > space {
            let equal = rect.height().unsigned_abs() / count.max(1) as u32;
            let shares = rows.iter().map(|(_, height, need)| match height {
                Height::Fixed(_) => need.unsigned_abs().into(),
                Height::Auto(_) => equal.into(),
            });
            let shares: Vec<_> = shares.collect();
            let split = rect.split(Axis::Vertical, input.gap, &shares);
            return (place(split.parts), split.fits);
        }

        let mut left = space;
        let mut shares = Vec::with_capacity(rows.len());
        for (_, height, need) in &rows {
            match height {
                Height::Fixed(_) => left -= i64::from(*need),
                Height::Auto(weight) => shares.push(Share {
                    weight: *weight,
                    min: Some(*need),
                }),
            }
        }
        let mut shared = divide(left as i32, &shares).into_iter();
        let mut top = rect.top();
        let rects = rows.iter().map(|(_, height, need)| {
            let height = match height {
                Height::Fixed(_) => *need,
                Height::Auto(_) => shared.next().unwrap_or(*need),
            };
            let row = Rect::new(rect.left(), top, rect.width(), height);
            top = row.bottom().saturating_add(input.gap);
            row
        });
        (place(rects.collect()), true)
    }

    /// Moves the line below a row. All rows then share the column in the
    /// proportion that they have on the screen.
    fn move_row(&mut self, index: usize, row: usize, by: i32, input: &Arrangement<'_>) {
        let rows = self.rows(&self.columns[index], input.area, input).0;
        let mut heights: Vec<_> = rows.iter().map(|(_, rect)| rect.height()).collect();
        move_line(&mut heights, row, by);
        let usual = heights.iter().sum::<i32>() / heights.len() as i32;
        let column = &mut self.columns[index];
        for (window, height) in column.windows.iter().zip(&mut column.heights) {
            let shown = rows.iter().position(|(other, _)| other == window);
            let new = shown.map_or(usual, |row| heights[row]);
            *height = Height::Auto((new - 1).max(1).unsigned_abs());
        }
    }

    /// Moves a window next to another one, which stays where it is.
    fn put(&mut self, window: WindowId, target: Target, input: &Arrangement<'_>) {
        let (Target::Beside(near, _) | Target::With(near)) = target else {
            return;
        };
        let (Some(index), Some(other)) = (self.column_of(window), self.column_of(near)) else {
            return;
        };
        if window == near {
            return;
        }
        let before = self.clone();
        self.anchor(other, input);
        let width = self.columns[index].width;
        if let Some(mut group) = self.take(window, false) {
            group.width = width;
            self.insert(group, target, input);
        }
        let order = |scroller: &Self| -> Vec<_> {
            let columns = scroller.columns.iter();
            columns.map(|column| column.windows.clone()).collect()
        };
        if order(self) == order(&before) {
            *self = before;
        } else {
            self.is_free &= self.revealed != Some(window);
        }
    }

    /// Drags edges of a window. A column gets wider or narrower on the side of
    /// its edge, and the lines between its rows move.
    fn drag(&mut self, window: WindowId, [x, y]: [Grip; 2], by: Point, input: &Arrangement<'_>) {
        let Some(index) = self.column_of(window) else {
            return;
        };
        let shown = self.shown(input);
        let shown = shown.iter().find(|column| column.index == index);
        if let Some(column) = shown.filter(|_| x != Grip::None && by.x != 0) {
            let more = match x {
                Grip::Start => by.x.saturating_neg(),
                _ => by.x,
            };
            let width = column.width.saturating_add(more).max(1);
            let width = Length::share_of(width, input.area.width(), input.gap);
            self.set_width(index, width);
            let width = self.width(&self.columns[index], input);
            let left = match x {
                Grip::Start => column.right() - i64::from(width),
                _ => column.left,
            };
            self.look_at(index, left);
        }
        let mut plan = Plan::default();
        self.arrange(input, &mut plan);
        if let Some(index) = plan
            .line_at(window, Axis::Vertical, y)
            .filter(|_| by.y != 0)
        {
            self.command(&LayoutCommand::MoveBoundary { index, by: by.y }, input);
        }
    }

    fn change_view(&mut self, change: ViewChange, input: &Arrangement<'_>) {
        match change {
            ViewChange::Hold => {
                let anchor = self.columns.get(self.view.column);
                self.held.get_or_insert(Held {
                    window: anchor.map(|column| column.selected),
                    left: self.view.left,
                    is_free: self.is_free,
                });
            }
            ViewChange::By(by) | ViewChange::Within(by) => {
                let shown = self.shown(input);
                let (Some(first), Some(last)) = (shown.first(), shown.last()) else {
                    return;
                };
                let width = i64::from(input.area.width());
                let (start, end) = match change {
                    ViewChange::Within(_) => (0, width),
                    _ => (width / 2, width / 2),
                };
                let to_first = (first.left - start).min(0);
                let to_last = (last.right() - end).max(0);
                let by = i64::from(by).clamp(to_first, to_last);
                self.view.left = narrow(i64::from(self.view.left) - by);
                self.is_free |= self.held.is_none();
            }
            ViewChange::Release { cancel } => {
                let Some(held) = self.held.take() else {
                    return;
                };
                self.is_free = !cancel || held.is_free;
                let column = held.window.and_then(|window| self.column_of(window));
                if let Some(column) = column.filter(|_| cancel) {
                    self.look_at(column, i64::from(held.left));
                }
            }
        }
    }
}

impl Layout for Scroller {
    fn groups(&self) -> Vec<Group> {
        self.columns.clone()
    }

    fn insert(&mut self, group: Group, target: Target, _: &Arrangement<'_>) {
        let (window, direction) = match target {
            Target::Default(window) => (window, Direction::Right),
            Target::Beside(window, direction) => (Some(window), direction),
            Target::With(window) => (Some(window), Direction::Down),
        };
        let near = window.and_then(|window| Some((window, self.column_of(window)?)));
        let Some((window, column)) = near else {
            return self.insert_column(self.columns.len(), group);
        };
        let row = self.columns[column].row(window);
        match direction {
            Direction::Left => self.insert_column(column, group),
            Direction::Right => self.insert_column(column + 1, group),
            Direction::Up => self.join(column, row, group),
            Direction::Down => self.join(column, row + 1, group),
        }
    }

    fn take(&mut self, window: WindowId, whole_group: bool) -> Option<Group> {
        let index = self.column_of(window)?;
        let column = &self.columns[index];
        if whole_group || column.windows.len() == 1 {
            return Some(self.remove_column(index));
        }
        Some(self.leave(index, column.row(window)))
    }

    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool {
        let before = self.clone();
        match *command {
            LayoutCommand::Reveal(window) => self.reveal(window, input),
            LayoutCommand::Use(window) => {
                if let Some(index) = self.column_of(window) {
                    self.columns[index].selected = window;
                    self.revealed = Some(window);
                    self.is_free = true;
                }
            }
            LayoutCommand::Window(window, command) => self.change(window, command, input),
            LayoutCommand::View(change) => self.change_view(change, input),
            LayoutCommand::Put(window, target) => self.put(window, target, input),
            LayoutCommand::Resize { window, grips, by } => self.drag(window, grips, by, input),
            LayoutCommand::MoveBoundary { mut index, by } => {
                for column in self.shown(input) {
                    if index == 0 {
                        self.anchor(column.index, input);
                        let width = column.width.saturating_add(by).max(1);
                        let width = Length::share_of(width, input.area.width(), input.gap);
                        self.set_width(column.index, width);
                        break;
                    }
                    index -= 1;
                    let group = &self.columns[column.index];
                    let present = group.windows.iter().filter(|window| input.has(**window));
                    let lines = if group.tabbed { 0 } else { present.count() - 1 };
                    if index < lines {
                        self.move_row(column.index, index, by, input);
                        break;
                    }
                    index -= lines;
                }
            }
        }
        let looks_the_same = self.shown(input) == before.shown(input);
        if looks_the_same {
            self.view = before.view;
        }
        *self != before
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        plan.clear();
        for shown in self.shown(input) {
            let rect = shown.rect(input.area);
            let column = &self.columns[shown.index];
            plan.boundaries.push(Boundary {
                rect: Rect::new(rect.right(), rect.top(), input.gap, rect.height()),
                moves_sideways: true,
            });
            let place = |window, rect: Rect, is_in_front| Placement {
                window,
                rect,
                is_visible: is_in_front && rect.overlaps(input.area),
            };
            if column.tabbed {
                let present = column.windows.iter().filter(|window| input.has(**window));
                let windows: Vec<_> = present.copied().collect();
                let selected = if input.has(column.selected) {
                    column.selected
                } else {
                    windows[0]
                };
                let tabs = windows.iter();
                plan.placements
                    .extend(tabs.map(|window| place(*window, rect, *window == selected)));
                plan.groups.push(GroupPlacement {
                    windows,
                    selected,
                    rect,
                });
                continue;
            }
            let (rows, fits) = self.rows(column, rect, input);
            plan.overflow |= !fits;
            for pair in rows.windows(2) {
                let (above, below) = (pair[0].1, pair[1].1);
                let height = below.top() - above.bottom();
                plan.boundaries.push(Boundary {
                    rect: Rect::new(rect.left(), above.bottom(), rect.width(), height),
                    moves_sideways: false,
                });
            }
            plan.placements.extend(
                rows.into_iter()
                    .map(|(window, rect)| place(window, rect, true)),
            );
        }
    }

    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
        let takes_part = |window: WindowId| plan.placement(window).is_some();
        let windows = |column: &Group| -> Vec<_> {
            let windows = column.windows.iter().copied();
            windows.filter(|window| takes_part(*window)).collect()
        };
        let in_front = |column: &Group| {
            Some(column.selected)
                .filter(|window| takes_part(*window))
                .or(windows(column).first().copied())
        };
        let index = self.column_of(from)?;
        let row = windows(&self.columns[index])
            .into_iter()
            .position(|window| window == from)?;
        let mut before = self.columns[..index].iter();
        let mut after = self.columns[index + 1..].iter();
        match step {
            Step::Toward(Direction::Left) => before.rev().find_map(in_front),
            Step::Toward(Direction::Right) => after.find_map(in_front),
            Step::Toward(Direction::Up) => {
                let above = row.checked_sub(1)?;
                windows(&self.columns[index]).get(above).copied()
            }
            Step::Toward(Direction::Down) => windows(&self.columns[index]).get(row + 1).copied(),
            Step::First => before.find_map(in_front).or(Some(from)),
            Step::Last => after.rev().find_map(in_front).or(Some(from)),
        }
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        let hit = hovered(plan, dragged, at)?;
        let is_tab = plan
            .groups
            .iter()
            .any(|group| group.windows.contains(&hit.window));
        let direction = direction_at(hit.rect, at);
        if is_tab && matches!(direction, Direction::Up | Direction::Down) {
            return Some(Target::With(hit.window));
        }
        Some(Target::Beside(hit.window, direction))
    }
}

/// A distance that is out of view on every output. A column has at most a
/// quarter of this width. So one that is limited to this distance keeps its
/// width, and does not reach a column that is in view.
const FAR_AWAY: i32 = 1 << 24;

fn narrow(length: i64) -> i32 {
    length.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// The preset that follows a length, starting again at the other end.
fn next_preset(
    presets: &[Length],
    now: i32,
    space: i32,
    gap: i32,
    forward: bool,
) -> Option<Length> {
    let resolve = |length: &&Length| length.resolve(space, gap);
    if forward {
        let next = presets.iter().find(|length| resolve(length) > now + 1);
        next.or(presets.first()).copied()
    } else {
        let mut presets = presets.iter().rev();
        let last = presets.clone().next();
        presets
            .find(|length| resolve(length) < now - 1)
            .or(last)
            .copied()
    }
}

#[cfg(test)]
#[path = "scroller_tests.rs"]
mod tests;
