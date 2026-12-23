//! Outputs, workspaces, windows, layouts and focus.
//!
//! The model is deterministic and knows nothing about the display protocol,
//! rendering or time. [`State`] holds all of it, and [`State::apply`] is the
//! only way to change it.

mod geometry;
mod id;
mod input;
mod layout;
mod permission;
mod scroller;
mod state;
mod workspace;

pub use geometry::{Axis, Direction, Point, Rect, Size, Split};
pub use id::{OutputId, WindowId, WorkspaceId};
pub use input::{
    Action, Changes, Definition, FixedWorkspace, Input, NewOutput, Origin, OutputIdentity,
    OutputRef, Refusal, Settings, WorkspaceRef,
};
pub use layout::{
    Arrangement, Boundary, Change, Gaps, Group, GroupPlacement, Height, Layout, LayoutCommand,
    Length, Placement, Plan, Step, Target, ViewChange, WindowCommand, WindowInfo,
};
pub use permission::{ActionKind, Allowed, Permissions};
pub use scroller::{Centering, ScrollerSettings};
pub use state::{Output, State, Window};
pub use workspace::{MAX_WORKSPACE_NUMBER, Workspace};
