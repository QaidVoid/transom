//! Outputs, workspaces, windows, layouts and focus.
//!
//! The model is deterministic and knows nothing about the display protocol,
//! rendering or time. [`State`] holds all of it, and [`State::apply`] is the
//! only way to change it.

mod geometry;
mod id;
mod input;
mod state;
mod workspace;

pub use geometry::Rect;
pub use id::{OutputId, WindowId, WorkspaceId};
pub use input::{
    Action, Changes, FixedWorkspace, Input, NewOutput, OutputIdentity, Refusal, Settings,
    WorkspaceRef,
};
pub use state::{Output, State, Window};
pub use workspace::{MAX_WORKSPACE_NUMBER, Workspace};
