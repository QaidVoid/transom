//! The settings as the rest of the compositor reads them.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use transom_core::Settings;

use crate::{
    binds::Binds,
    clipboard::Clipboard,
    cursor::Cursor,
    devices::Devices,
    dragging::Dragging,
    keyboard::Keyboard,
    notices::Notices,
    outputs::{Gpu, OutputSettings},
    privacy::PanelRules,
    rules::Rules,
    written::Written,
};

/// Everything that a user can configure.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// The settings of the workspaces and layouts.
    pub settings: Settings,
    /// The width of the line around windows, in logical pixels.
    pub border: i32,
    /// Which graphics card draws.
    pub gpu: Gpu,
    /// The settings of outputs, by a name of the user's choice.
    pub outputs: BTreeMap<String, OutputSettings>,
    /// The layouts of the keyboard and how it repeats keys.
    pub keyboard: Keyboard,
    /// How keyboards, mice and other input devices behave.
    pub devices: Devices,
    /// How the pointer looks and when it hides.
    pub cursor: Cursor,
    /// How copying and pasting works.
    pub clipboard: Clipboard,
    /// What happens while something is dragged out of a window.
    pub dragging: Dragging,
    /// What Transom shows without being asked.
    pub notices: Notices,
    /// What the keys do.
    pub binds: Binds,
    /// What happens to some windows without being asked for.
    pub rules: Rules,
    /// What happens to some panels.
    pub panel_rules: PanelRules,
    /// The programs that can be started, by name.
    pub programs: BTreeMap<String, Program>,
    /// The names of the programs that start with the session, in their order.
    /// Each of them is in [`programs`](Self::programs).
    pub startup: Vec<String>,
    /// The names of the programs that start when a fixed workspace is shown for
    /// the first time, by the number of that. Each of them is in
    /// [`programs`](Self::programs).
    pub workspace_startup: BTreeMap<u32, Vec<String>>,
    /// The same for the scratch workspaces, by their names.
    pub scratch_workspace_startup: BTreeMap<String, Vec<String>>,
    /// The name of the program that is started when the one that locked the
    /// session died. It is in [`programs`](Self::programs).
    pub locker: Option<String>,
    /// The names of the programs that scratchpads start, by the names of these.
    /// Each of them is in [`programs`](Self::programs).
    pub scratchpad_programs: BTreeMap<String, String>,
    /// Environment variables for every started program.
    pub env: BTreeMap<String, String>,
    /// Whether only programs that list their protocols may use privileged ones.
    pub strict_protocols: bool,
    /// The privileged protocols that programs in a sandbox may use.
    pub sandbox_grants: Vec<SandboxGrant>,
    /// The same settings as the user wrote them.
    pub written: Written,
}

/// What a program in a sandbox may use.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxGrant {
    /// The name of the sandbox engine.
    pub engine: String,
    /// The name that the engine gives to the application.
    pub app_id: String,
    /// The privileged protocols that it may use.
    pub protocols: BTreeSet<Protocol>,
}

/// A program that Transom starts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    /// The program and its arguments, at least one.
    pub command: Vec<String>,
    /// The only privileged protocols that it may use. Without them, it is
    /// treated like a program that Transom did not start.
    pub protocols: Option<BTreeSet<Protocol>>,
}

/// A protocol that lets a program see or control more than its own windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// Reading what the screen or a window shows.
    Capture,
    /// Keyboards and pointers that a program controls.
    VirtualInput,
    /// Composing text for other programs.
    InputMethod,
    /// Reading and writing the clipboard at any time.
    DataControl,
    /// Panels, wallpapers and other surfaces outside of windows.
    LayerShell,
    /// Locking the session.
    SessionLock,
    /// Learning when the user has done nothing for a while.
    IdleNotify,
    /// Listing and controlling the windows of other programs.
    ForeignWindows,
    /// Changing the colors of an output.
    Gamma,
    /// Changing modes, places and power of outputs.
    OutputManagement,
    /// Creating connections for sandboxed programs.
    SecurityContext,
}
