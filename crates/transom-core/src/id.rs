//! Names for the things in the model.

/// Names one connection of an output. A monitor that is plugged in again gets
/// another id and keeps its [`OutputIdentity`](crate::OutputIdentity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutputId(u64);

/// Names a workspace, whatever its number or name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspaceId(u64);

/// Names a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(u64);

/// Gives out ids in ascending order and never the same one twice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ids {
    last: u64,
}

impl Ids {
    pub(crate) fn output(&mut self) -> OutputId {
        OutputId(self.next())
    }

    pub(crate) fn workspace(&mut self) -> WorkspaceId {
        WorkspaceId(self.next())
    }

    pub(crate) fn window(&mut self) -> WindowId {
        WindowId(self.next())
    }

    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}

impl WorkspaceId {
    /// The number behind this name, for those who cannot hold the name itself.
    pub fn number(self) -> u64 {
        self.0
    }
}

impl WindowId {
    /// The number behind this name, for those who cannot hold the name itself.
    pub fn number(self) -> u64 {
        self.0
    }
}
