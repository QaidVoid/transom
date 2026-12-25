//! What a bind does, in words for the user.

use std::fmt;

use transom_core::{
    Action, Change, Direction, DragKind, FloatCommand, LayoutKind, Length, OutputRef, Part, PinTo,
    Step, Switch, ViewChange, WindowCommand, WindowRef, WindowState, WorkspaceRef,
};

use transom_ipc::Turn;

use crate::{
    binds::{Bind, Command, Start},
    keyboard::LayoutChoice,
    outputs::OutputChange,
};

/// What a bind is about, in the order of a list of all binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Topic {
    /// Starting programs.
    Programs,
    /// One window and the focus.
    Windows,
    /// The sizes and places of windows.
    Layout,
    /// Workspaces and what is on them.
    Workspaces,
    /// The monitors.
    Outputs,
    /// Everything else about the session.
    Session,
}

impl Topic {
    /// The name of the topic.
    pub fn name(self) -> &'static str {
        match self {
            Self::Programs => "Programs",
            Self::Windows => "Windows",
            Self::Layout => "Layout",
            Self::Workspaces => "Workspaces",
            Self::Outputs => "Outputs",
            Self::Session => "Session",
        }
    }
}

impl Bind {
    /// What a list of all binds says about this one. That is its title, or
    /// otherwise a description of what it does.
    pub fn description(&self) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        if self.commands.is_empty() {
            return "Do nothing".to_owned();
        }
        let commands: Vec<_> = self.commands.iter().map(Command::to_string).collect();
        commands.join(", then ")
    }

    /// What the bind is about. The first thing that it does counts.
    pub fn topic(&self) -> Topic {
        self.commands.first().map_or(Topic::Session, Command::topic)
    }
}

impl Command {
    fn topic(&self) -> Topic {
        match self {
            Self::Start(_) => Topic::Programs,
            Self::Drag(DragKind::Move) => Topic::Windows,
            Self::Drag(DragKind::Resize(_)) => Topic::Layout,
            Self::TurnMonitorsOff
            | Self::ChangeOutput { .. }
            | Self::KeepOutputs
            | Self::RestoreOutputs
            | Self::CreateVirtualOutput { .. }
            | Self::RemoveVirtualOutput(_)
            | Self::ReturnPointer => Topic::Outputs,
            Self::UseLayout(_)
            | Self::ToggleInhibit
            | Self::FreePointer
            | Self::ShowBinds(_)
            | Self::Quit { .. }
            | Self::EnterMode(_)
            | Self::LeaveMode => Topic::Session,
            Self::Model(action) => match action {
                Action::ShowWorkspace(_)
                | Action::ShowScratchWorkspace { .. }
                | Action::SendToWorkspace { .. }
                | Action::ReorderWorkspace { .. }
                | Action::SendWorkspaceToOutput { .. }
                | Action::RenameWorkspace { .. }
                | Action::ToggleKeepWorkspace(_) => Topic::Workspaces,
                Action::MoveView { .. }
                | Action::MoveBoundary { .. }
                | Action::SetLayout { .. }
                | Action::Float { .. } => Topic::Layout,
                Action::ChangeWindow { command, .. } => match command {
                    WindowCommand::Move { .. } | WindowCommand::MoveToEdge { .. } => Topic::Windows,
                    _ => Topic::Layout,
                },
                _ => Topic::Windows,
            },
        }
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(action) => action_text(action, f),
            Self::Start(Start::Command(command)) => write!(f, "Run {}", command.join(" ")),
            Self::Start(Start::Line(line)) => write!(f, "Run {line}"),
            Self::Start(Start::Program(name)) => write!(f, "Start {name}"),
            Self::UseLayout(LayoutChoice::Next) => f.write_str("Use the next keyboard layout"),
            Self::UseLayout(LayoutChoice::Previous) => {
                f.write_str("Use the previous keyboard layout")
            }
            Self::UseLayout(LayoutChoice::Named(name)) => {
                write!(f, "Use the keyboard layout {name}")
            }
            Self::ToggleInhibit => f.write_str("Take the binds back from a window"),
            Self::FreePointer => f.write_str("Take the pointer back from a window"),
            Self::TurnMonitorsOff => f.write_str("Turn the monitors off"),
            Self::ChangeOutput { output, change, .. } => {
                let output = Output(output);
                match change {
                    OutputChange::Enabled(Switch::On) => write!(f, "Turn {output} on"),
                    OutputChange::Enabled(Switch::Off) => write!(f, "Turn {output} off"),
                    OutputChange::Enabled(Switch::Toggle) => write!(f, "Turn {output} on or off"),
                    OutputChange::Mode(mode) => {
                        write!(f, "Set {output} to {}x{}", mode.width, mode.height)
                    }
                    OutputChange::Scale(scale) => write!(f, "Set the scale of {output} to {scale}"),
                    OutputChange::Turn(turn) => {
                        let turn = match turn {
                            Turn::Upright => "upright",
                            Turn::Right => "to the right",
                            Turn::Around => "upside down",
                            Turn::Left => "to the left",
                        };
                        write!(f, "Turn the picture of {output} {turn}")
                    }
                    OutputChange::Position(at) => {
                        write!(f, "Move {output} to {}, {}", at.x, at.y)
                    }
                }
            }
            Self::KeepOutputs => f.write_str("Keep the changes of outputs"),
            Self::RestoreOutputs => f.write_str("Take the changes of outputs back"),
            Self::CreateVirtualOutput { name, .. } => {
                write!(f, "Create the virtual output {name}")
            }
            Self::RemoveVirtualOutput(name) => write!(f, "Remove the virtual output {name}"),
            Self::ReturnPointer => f.write_str("Return from a virtual output"),
            Self::EnterMode(name) => write!(f, "Enter the mode {name}"),
            Self::LeaveMode => f.write_str("Leave the mode"),
            Self::Drag(DragKind::Move) => f.write_str("Drag the window"),
            Self::Drag(DragKind::Resize(_)) => f.write_str("Resize the window by dragging"),
            Self::ShowBinds(Switch::Off) => f.write_str("Hide the list of binds"),
            Self::ShowBinds(_) => f.write_str("Show this list"),
            Self::Quit { .. } => f.write_str("End the session"),
        }
    }
}

fn action_text(action: &Action, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match action {
        Action::ShowWorkspace(workspace) => write!(f, "Show {}", Workspace(workspace)),
        Action::ShowScratchWorkspace { name, switch } => match switch {
            Switch::On => write!(f, "Show the scratch workspace {name}"),
            Switch::Off => write!(f, "Hide the scratch workspace {name}"),
            Switch::Toggle => write!(f, "Show or hide the scratch workspace {name}"),
        },
        Action::SendToWorkspace {
            whole_group,
            workspace,
            ..
        } => {
            let what = if *whole_group { "group" } else { "window" };
            write!(f, "Send the {what} to {}", Workspace(workspace))
        }
        Action::ReorderWorkspace { workspace, forward } => {
            let way = if *forward { "forward" } else { "backward" };
            write!(f, "Move {} {way}", Workspace(workspace))
        }
        Action::SendWorkspaceToOutput { workspace, output } => {
            write!(f, "Send {} to {}", Workspace(workspace), Output(output))
        }
        Action::RenameWorkspace {
            workspace,
            name: Some(name),
        } => write!(f, "Name {} {name}", Workspace(workspace)),
        Action::RenameWorkspace { workspace, .. } => {
            write!(f, "Take the name of {} away", Workspace(workspace))
        }
        Action::ToggleKeepWorkspace(workspace) => {
            write!(f, "Keep {} when it is empty", Workspace(workspace))
        }
        Action::CloseWindow(_) => f.write_str("Close the window"),
        Action::Focus { step, .. } => write!(f, "Focus the window {}", step_text(*step)),
        Action::FocusWindow(WindowRef::Urgent) => {
            f.write_str("Focus the window that asks for attention")
        }
        Action::FocusWindow(_) => f.write_str("Focus the previous window"),
        Action::ShowScratchpad { name, switch } => match switch {
            Switch::On => write!(f, "Show the scratchpad {name}"),
            Switch::Off => write!(f, "Hide the scratchpad {name}"),
            Switch::Toggle => write!(f, "Show or hide the scratchpad {name}"),
        },
        Action::PutInScratchpad {
            name: Some(name), ..
        } => write!(f, "Put the window into the scratchpad {name}"),
        Action::PutInScratchpad { .. } => f.write_str("Take the window out of its scratchpad"),
        Action::Pin { to, .. } => match to {
            Some(PinTo::Output) => f.write_str("Pin the window to its output"),
            Some(PinTo::Everywhere) => f.write_str("Pin the window everywhere"),
            Some(PinTo::Workspaces(_)) => f.write_str("Pin the window to some workspaces"),
            None => f.write_str("Unpin the window"),
        },
        Action::TogglePin { .. } => f.write_str("Pin or unpin the window"),
        Action::ChangeWindow { command, .. } => window_text(command, f),
        Action::MoveView { change, .. } => match change {
            ViewChange::By(pixels) if *pixels < 0 => f.write_str("Move the view to the left"),
            _ => f.write_str("Move the view to the right"),
        },
        Action::MoveBoundary { .. } => f.write_str("Move the line between windows"),
        Action::SetLayout { layout, .. } => {
            let name = match layout {
                LayoutKind::Scroller => "scroller",
                LayoutKind::Tile => "tile",
                LayoutKind::Monocle => "monocle",
                LayoutKind::Floating => "floating",
            };
            write!(f, "Use the layout {name}")
        }
        Action::Float { command, .. } => f.write_str(match command {
            FloatCommand::Set(Switch::On) => "Let the window float",
            FloatCommand::Set(Switch::Off) => "Tile the window",
            FloatCommand::Set(Switch::Toggle) => "Let the window float or tile it",
            FloatCommand::Push(_) => "Move the window to the next edge",
            FloatCommand::ResizeBy { .. } | FloatCommand::StretchToEdge(_) => {
                "Move an edge of the window"
            }
            FloatCommand::Snap(part) => match part {
                Part::Left => "Put the window in the left half",
                Part::Right => "Put the window in the right half",
                Part::Upper => "Put the window in the upper half",
                Part::Lower => "Put the window in the lower half",
                Part::UpperLeft => "Put the window in the upper left quarter",
                Part::UpperRight => "Put the window in the upper right quarter",
                Part::LowerLeft => "Put the window in the lower left quarter",
                Part::LowerRight => "Put the window in the lower right quarter",
            },
            FloatCommand::Raise => "Raise the window",
            FloatCommand::Lower => "Lower the window",
            _ => "Place the floating window",
        }),
        Action::SetState { state, switch, .. } => {
            let (on, off) = match state {
                WindowState::Maximized => ("Maximize the window", "Unmaximize the window"),
                WindowState::Fullscreen => ("Show the window fullscreen", "Leave fullscreen"),
                WindowState::Minimized => ("Minimize the window", "Unminimize the window"),
            };
            f.write_str(if *switch == Switch::Off { off } else { on })
        }
        Action::FocusOtherLayer => f.write_str("Focus the floating or the tiled windows"),
    }
}

fn window_text(command: &WindowCommand, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match command {
        WindowCommand::Move {
            direction,
            whole_group,
        } => {
            let what = if *whole_group { "group" } else { "window" };
            return write!(f, "Move the {what} {}", direction_text(*direction));
        }
        WindowCommand::Width(change) => return size_text("width", *change, f),
        WindowCommand::Height(change) => return size_text("height", *change, f),
        WindowCommand::MasterCount(count) if *count < 0 => "Have fewer masters",
        WindowCommand::MasterCount(_) => "Have more masters",
        WindowCommand::MoveToEdge { last: true } => "Move the group to the end",
        WindowCommand::MoveToEdge { last: false } => "Move the group to the start",
        WindowCommand::Join => "Take the next window into the group",
        WindowCommand::Expel => "Put the last window out of the group",
        WindowCommand::CycleWidth { forward: true } => "Use the next width",
        WindowCommand::CycleWidth { forward: false } => "Use the previous width",
        WindowCommand::CycleHeight { forward: true } => "Use the next height",
        WindowCommand::CycleHeight { forward: false } => "Use the previous height",
        WindowCommand::ResetHeight => "Share the height again",
        WindowCommand::ToggleFullWidth => "Use the full width",
        WindowCommand::FillWidth => "Fill the free width",
        WindowCommand::ToggleTabbed => "Show the group as tabs",
        WindowCommand::Promote => "Make the window a master",
        WindowCommand::Center => "Center the group",
        WindowCommand::CenterVisible => "Center the groups in view",
    })
}

fn size_text(what: &str, change: Change, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let amount = |length: Length| match length {
        Length::Share(share) => format!("{}%", f64::from(share.unsigned_abs()) / 10_000.0),
        Length::Pixels(pixels) => format!("{} pixels", pixels.unsigned_abs()),
    };
    match change {
        Change::To(length) => write!(f, "Set the {what} to {}", amount(length)),
        Change::By(length) => {
            let (Length::Share(number) | Length::Pixels(number)) = length;
            let verb = if number < 0 { "Reduce" } else { "Increase" };
            write!(f, "{verb} the {what} by {}", amount(length))
        }
    }
}

fn step_text(step: Step) -> &'static str {
    match step {
        Step::Toward(direction) => match direction {
            Direction::Left => "on the left",
            Direction::Right => "on the right",
            Direction::Up => "above",
            Direction::Down => "below",
        },
        Step::First => "at the start",
        Step::Last => "at the end",
    }
}

fn direction_text(direction: Direction) -> &'static str {
    match direction {
        Direction::Left => "left",
        Direction::Right => "right",
        Direction::Up => "up",
        Direction::Down => "down",
    }
}

struct Workspace<'a>(&'a WorkspaceRef);

impl fmt::Display for Workspace<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            WorkspaceRef::Current | WorkspaceRef::Id(_) => f.write_str("the workspace"),
            WorkspaceRef::Next => f.write_str("the next workspace"),
            WorkspaceRef::Previous => f.write_str("the workspace before"),
            WorkspaceRef::Last => f.write_str("the last workspace"),
            WorkspaceRef::Number(number) => write!(f, "workspace {number}"),
            WorkspaceRef::Name(name) => write!(f, "the workspace {name}"),
            WorkspaceRef::On(output) => write!(f, "the workspace on {}", Output(output)),
        }
    }
}

struct Output<'a>(&'a OutputRef);

impl fmt::Display for Output<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            OutputRef::Active | OutputRef::Id(_) => f.write_str("the output"),
            OutputRef::Next => f.write_str("the next output"),
            OutputRef::Toward(direction) => match direction {
                Direction::Left => f.write_str("the output on the left"),
                Direction::Right => f.write_str("the output on the right"),
                Direction::Up => f.write_str("the output above"),
                Direction::Down => f.write_str("the output below"),
            },
            OutputRef::Identity(identity) => f.write_str(&identity.0),
        }
    }
}
