//! The layouts that come with the window manager.

use crate::{
    geometry::Point,
    id::WindowId,
    input::Settings,
    layout::{Arrangement, Group, Layout, LayoutCommand, Plan, Step, Target},
    monocle::Monocle,
    scroller::Scroller,
    tile::Tile,
};

/// The name of a layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LayoutKind {
    /// Columns on an endless strip.
    #[default]
    Scroller,
    /// A master area with a stack beside it.
    Tile,
    /// One window at a time.
    Monocle,
    /// Every window floats, apart from those that somebody tiled. The layout
    /// that the workspace had before arranges these.
    Floating,
}

impl LayoutKind {
    /// Every layout.
    pub const ALL: [Self; 4] = [Self::Scroller, Self::Tile, Self::Monocle, Self::Floating];
}

/// Any of the layouts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BuiltIn {
    Scroller(Scroller),
    Tile(Tile),
    Monocle(Monocle),
}

macro_rules! each {
    ($layout:expr, $inner:ident => $result:expr) => {
        match $layout {
            BuiltIn::Scroller($inner) => $result,
            BuiltIn::Tile($inner) => $result,
            BuiltIn::Monocle($inner) => $result,
        }
    };
}

impl BuiltIn {
    pub(crate) fn new(kind: LayoutKind, settings: &Settings) -> Self {
        match kind {
            LayoutKind::Scroller | LayoutKind::Floating => {
                Self::Scroller(Scroller::new(settings.scroller.clone()))
            }
            LayoutKind::Tile => Self::Tile(Tile::new(settings.tile.clone())),
            LayoutKind::Monocle => Self::Monocle(Monocle::default()),
        }
    }

    pub(crate) fn kind(&self) -> LayoutKind {
        match self {
            Self::Scroller(_) => LayoutKind::Scroller,
            Self::Tile(_) => LayoutKind::Tile,
            Self::Monocle(_) => LayoutKind::Monocle,
        }
    }

    pub(crate) fn configure(&mut self, settings: &Settings) {
        match self {
            Self::Scroller(scroller) => scroller.configure(&settings.scroller),
            Self::Tile(tile) => tile.configure(&settings.tile),
            Self::Monocle(_) => {}
        }
    }

    /// Takes over the windows of another layout. Those that this one still
    /// remembers keep their place.
    pub(crate) fn take_over(&mut self, other: &Self, input: &Arrangement<'_>) {
        let groups = other.groups();
        let is_there =
            |window: &WindowId| groups.iter().any(|group| group.windows.contains(window));
        let known: Vec<_> = self
            .groups()
            .into_iter()
            .flat_map(|own| own.windows)
            .collect();
        for window in known.iter().filter(|window| !is_there(window)) {
            self.take(*window, false);
        }
        let mut before = None;
        for mut group in groups {
            let last = group.windows.last().copied();
            group.leave_out(&known);
            if !group.windows.is_empty() {
                self.insert(group, Target::Default(before), input);
            }
            before = last;
        }
    }
}

impl Layout for BuiltIn {
    fn groups(&self) -> Vec<Group> {
        each!(self, layout => layout.groups())
    }

    fn insert(&mut self, group: Group, target: Target, input: &Arrangement<'_>) {
        each!(self, layout => layout.insert(group, target, input));
    }

    fn take(&mut self, window: WindowId, whole_group: bool) -> Option<Group> {
        each!(self, layout => layout.take(window, whole_group))
    }

    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool {
        each!(self, layout => layout.command(command, input))
    }

    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan) {
        if input.area.is_empty() {
            return plan.clear();
        }
        each!(self, layout => layout.arrange(input, plan));
    }

    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId> {
        each!(self, layout => layout.neighbor(plan, from, step))
    }

    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target> {
        each!(self, layout => layout.drop_target(plan, dragged, at))
    }
}
