//! One window at a time, with the whole space for it.

use crate::{
    geometry::{Direction, Point},
    id::WindowId,
    layout::{
        Arrangement, Group, Layout, LayoutCommand, Placement, Plan, Step, Target, WindowCommand,
        hovered,
    },
};

/// The windows in their order, and the one that is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Monocle {
    order: Vec<WindowId>,
    revealed: Option<WindowId>,
}

impl Monocle {
    fn position(&self, window: WindowId) -> Option<usize> {
        self.order.iter().position(|other| *other == window)
    }
}

impl Layout for Monocle {
    fn groups(&self) -> Vec<Group> {
        self.order.iter().copied().map(Group::from).collect()
    }

    fn insert(&mut self, group: Group, target: Target, _: &Arrangement<'_>) {
        let (near, after) = match target {
            Target::Default(near) => (near, 1),
            Target::Beside(near, Direction::Left | Direction::Up) => (Some(near), 0),
            Target::Beside(near, _) | Target::With(near) => (Some(near), 1),
        };
        let near = near.and_then(|near| self.position(near));
        let place = near.map_or(self.order.len(), |near| near + after);
        self.order.splice(place..place, group.windows);
    }

    fn take(&mut self, window: WindowId, _: bool) -> Option<Group> {
        let place = self.position(window)?;
        Some(self.order.remove(place).into())
    }

    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool {
        let before = self.clone();
        match *command {
            LayoutCommand::Reveal(window) | LayoutCommand::Use(window) => {
                self.revealed = Some(window);
            }
            LayoutCommand::Window(window, command) => {
                let Some(place) = self.position(window) else {
                    return false;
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
                        self.order.remove(place);
                        let end = if last { self.order.len() } else { 0 };
                        self.order.insert(end, window);
                    }
                    _ => {}
                }
            }
            LayoutCommand::Put(window, target) => {
                if let Some(group) = self.take(window, false) {
                    self.insert(group, target, input);
                }
            }
            LayoutCommand::View(_)
            | LayoutCommand::Resize { .. }
            | LayoutCommand::MoveBoundary { .. } => {}
        }
        *self != before
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        plan.clear();
        let present = self.order.iter().filter(|window| input.has(**window));
        let revealed = self.revealed.filter(|window| input.has(*window));
        let shown = revealed.or(present.clone().next().copied());
        plan.placements.extend(present.map(|window| Placement {
            window: *window,
            rect: input.area,
            is_visible: Some(*window) == shown,
        }));
    }

    /// The next window comes after the last one again.
    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
        let windows = &plan.placements;
        let place = windows.iter().position(|other| other.window == from)?;
        let next = match step {
            Step::First => 0,
            Step::Last => windows.len() - 1,
            Step::Toward(Direction::Right | Direction::Down) => (place + 1) % windows.len(),
            Step::Toward(Direction::Left | Direction::Up) => {
                (place + windows.len() - 1) % windows.len()
            }
        };
        Some(windows[next].window)
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        Some(Target::With(hovered(plan, dragged, at)?.window))
    }
}

#[cfg(test)]
#[path = "monocle_tests.rs"]
mod tests;
