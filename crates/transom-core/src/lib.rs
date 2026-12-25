//! Outputs, workspaces, windows, layouts and focus.
//!
//! The model is deterministic and knows nothing about the display protocol,
//! rendering or time. [`State`] holds all of it, and [`State::apply`] is the
//! only way to change it.

mod builtin;
mod floating;
mod geometry;
mod id;
mod input;
mod layout;
mod monocle;
mod permission;
mod scroller;
mod snap;
mod state;
mod tile;
mod workspace;

pub use builtin::LayoutKind;
pub use floating::{
    Anchor, FloatCommand, FloatingPlace, FloatingSettings, Grip, Limits, Raise, Spot,
};
pub use geometry::{Axis, Direction, Point, Rect, Share, Size, Split};
pub use id::{OutputId, WindowId, WorkspaceId};
pub use input::{
    Action, Changes, Definition, FixedWorkspace, Input, NewOutput, NewWindow, Origin,
    OutputIdentity, OutputRef, PinTo, Refusal, ScratchpadSettings, Settings, Start, Switch,
    WindowRef, WindowState, WorkspaceRef,
};
pub use layout::{
    Arrangement, Boundary, Change, Gaps, Group, GroupPlacement, Height, Layout, LayoutCommand,
    Length, Placement, Plan, Step, Target, ViewChange, WindowCommand, WindowInfo,
};
pub use permission::{ActionKind, Allowed, Permissions};
pub use scroller::{Centering, ScrollerSettings};
pub use snap::Part;
pub use state::{Drag, DragKind, Handling, Landing, Output, Pin, State, Window};
pub use tile::TileSettings;
pub use workspace::{MAX_WORKSPACE_NUMBER, Workspace};
