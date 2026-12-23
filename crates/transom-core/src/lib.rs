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
mod state;
mod workspace;

pub use geometry::{Axis, Point, Rect, Size, Split};
pub use id::{OutputId, WindowId, WorkspaceId};
pub use input::{
    Action, Changes, Definition, FixedWorkspace, Input, NewOutput, Origin, OutputIdentity, Refusal,
    Settings, WorkspaceRef,
};
pub use layout::{
    Arrangement, Boundary, Direction, Gaps, Group, GroupPlacement, Layout, LayoutCommand,
    Placement, Plan, Target, WindowInfo,
};
pub use permission::{ActionKind, Allowed, Permissions};
pub use state::{Output, State, Window};
pub use workspace::{MAX_WORKSPACE_NUMBER, Workspace};
