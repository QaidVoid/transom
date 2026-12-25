//! The actions in the shape of the prelude, and their way into the model.

use serde::Deserialize;
use transom_core::{
    Action, Anchor, Change, Direction, DragKind, FloatCommand, Length, OutputIdentity, OutputRef,
    PinTo, Point, Spot, Step, Switch, ViewChange, WindowCommand, WindowRef, WindowState,
    WorkspaceRef,
};

use crate::{
    binds::{Command, Start},
    keyboard::LayoutChoice,
    outputs::{OutputChange, OutputMode, OutputPosition, Turn},
    schema::{SourceDirection, SourceLayoutName, SourceLength, millionths},
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Source {
    ShowWorkspace {
        workspace: Workspace,
    },
    SendToWorkspace {
        workspace: Workspace,
        whole_group: bool,
        follow: bool,
    },
    MoveWorkspace {
        way: Way,
        workspace: Workspace,
    },
    SendWorkspaceToOutput {
        output: Output,
        workspace: Workspace,
    },
    RenameWorkspace {
        name: Option<String>,
        workspace: Workspace,
    },
    ToggleKeepWorkspace {
        workspace: Workspace,
    },
    SetLayout {
        layout: SourceLayoutName,
        workspace: Workspace,
    },
    MoveView {
        pixels: i32,
        workspace: Workspace,
    },
    CloseWindow,
    Focus {
        step: SourceStep,
        across_outputs: bool,
    },
    FocusWindow {
        window: OtherWindow,
    },
    FocusOtherLayer,
    Scratchpad {
        name: String,
        switch: SourceSwitch,
    },
    PutInScratchpad {
        name: String,
    },
    TakeFromScratchpad,
    Pin {
        to: SourcePinTo,
    },
    Unpin,
    Move {
        direction: SourceDirection,
        whole_group: bool,
    },
    MoveToEdge {
        way: Way,
    },
    TakeNextIn,
    PutLastOut,
    Width {
        change: Resize,
    },
    Height {
        change: Resize,
    },
    CycleWidth {
        way: Way,
    },
    CycleHeight {
        way: Way,
    },
    ResetHeight,
    ToggleFullWidth,
    FillWidth,
    ToggleTabbed,
    Promote,
    AddMasters {
        count: i32,
    },
    Center,
    CenterVisible,
    Float {
        switch: SourceSwitch,
    },
    Place {
        x: SourceAnchor,
        y: SourceAnchor,
        size: Option<FloatSize>,
    },
    MoveBy {
        right: i32,
        down: i32,
    },
    Raise,
    Lower,
    Maximize {
        switch: SourceSwitch,
    },
    Fullscreen {
        switch: SourceSwitch,
    },
    Minimize {
        switch: SourceSwitch,
    },
    Spawn {
        command: Vec<String>,
    },
    SpawnShell {
        line: String,
    },
    StartProgram {
        name: String,
    },
    EnterMode {
        name: String,
    },
    LeaveMode,
    UseKeyboardLayout {
        layout: Layout,
    },
    ToggleInhibit,
    FreePointer,
    TurnMonitorsOff,
    ChangeOutput {
        output: Output,
        change: SourceOutputChange,
        confirm: bool,
    },
    KeepOutputs,
    RestoreOutputs,
    ShowBinds {
        switch: SourceSwitch,
    },
    Quit {
        ask: bool,
    },
    DragToMove,
    DragToResize,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Layout {
    Next,
    Previous,
    Named { name: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Workspace {
    Current,
    Next,
    Previous,
    Last,
    Number { number: u32 },
    Named { name: String },
    On { output: Output },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Output {
    Current,
    Next,
    Toward { direction: SourceDirection },
    Named { name: String },
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Way {
    Forward,
    Backward,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceStep {
    Left,
    Right,
    Up,
    Down,
    First,
    Last,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OtherWindow {
    Last,
    Urgent,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceSwitch {
    On,
    Off,
    Toggle,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SourcePinTo {
    Output,
    Everywhere,
    Workspaces { workspaces: Vec<Workspace> },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Resize {
    To { length: SourceLength },
    ByShare { fraction: f64 },
    ByPx { pixels: i32 },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SourceAnchor {
    Start { pixels: i32 },
    Center { pixels: i32 },
    End { pixels: i32 },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FloatSize {
    width: SourceLength,
    height: SourceLength,
}

impl From<Source> for Command {
    fn from(source: Source) -> Self {
        let change = |command| Action::ChangeWindow {
            window: None,
            command,
        };
        let float = |command| Action::Float {
            window: None,
            command,
        };
        let state = |state, switch: SourceSwitch| Action::SetState {
            window: None,
            state,
            switch: switch.into(),
        };
        let action = match source {
            Source::Spawn { command } => return Self::Start(Start::Command(command)),
            Source::SpawnShell { line } => return Self::Start(Start::Line(line)),
            Source::StartProgram { name } => return Self::Start(Start::Program(name)),
            Source::EnterMode { name } => return Self::EnterMode(name),
            Source::LeaveMode => return Self::LeaveMode,
            Source::UseKeyboardLayout { layout } => return Self::UseLayout(layout.into()),
            Source::ToggleInhibit => return Self::ToggleInhibit,
            Source::FreePointer => return Self::FreePointer,
            Source::TurnMonitorsOff => return Self::TurnMonitorsOff,
            Source::ChangeOutput {
                output,
                change,
                confirm,
            } => {
                return Self::ChangeOutput {
                    output: output.into(),
                    change: change.into(),
                    confirm,
                };
            }
            Source::KeepOutputs => return Self::KeepOutputs,
            Source::RestoreOutputs => return Self::RestoreOutputs,
            Source::ShowBinds { switch } => return Self::ShowBinds(switch.into()),
            Source::Quit { ask } => return Self::Quit { ask },
            Source::DragToMove => return Self::Drag(DragKind::Move),
            Source::DragToResize => return Self::Drag(DragKind::Resize(None)),
            Source::ShowWorkspace { workspace } => Action::ShowWorkspace(workspace.into()),
            Source::SendToWorkspace {
                workspace,
                whole_group,
                follow,
            } => Action::SendToWorkspace {
                window: None,
                whole_group,
                workspace: workspace.into(),
                follow,
            },
            Source::MoveWorkspace { way, workspace } => Action::ReorderWorkspace {
                workspace: workspace.into(),
                forward: way.is_forward(),
            },
            Source::SendWorkspaceToOutput { output, workspace } => Action::SendWorkspaceToOutput {
                workspace: workspace.into(),
                output: output.into(),
            },
            Source::RenameWorkspace { name, workspace } => Action::RenameWorkspace {
                workspace: workspace.into(),
                name,
            },
            Source::ToggleKeepWorkspace { workspace } => {
                Action::ToggleKeepWorkspace(workspace.into())
            }
            Source::SetLayout { layout, workspace } => Action::SetLayout {
                workspace: workspace.into(),
                layout: layout.into(),
            },
            Source::MoveView { pixels, workspace } => Action::MoveView {
                workspace: workspace.into(),
                change: ViewChange::By(pixels),
            },
            Source::CloseWindow => Action::CloseWindow(None),
            Source::Focus {
                step,
                across_outputs,
            } => Action::Focus {
                step: step.into(),
                across_outputs,
            },
            Source::FocusWindow { window } => Action::FocusWindow(match window {
                OtherWindow::Last => WindowRef::Last,
                OtherWindow::Urgent => WindowRef::Urgent,
            }),
            Source::FocusOtherLayer => Action::FocusOtherLayer,
            Source::Scratchpad { name, switch } => Action::ShowScratchpad {
                name,
                switch: switch.into(),
            },
            Source::PutInScratchpad { name } => Action::PutInScratchpad {
                window: None,
                name: Some(name),
            },
            Source::TakeFromScratchpad => Action::PutInScratchpad {
                window: None,
                name: None,
            },
            Source::Pin { to } => Action::Pin {
                window: None,
                to: Some(to.into()),
            },
            Source::Unpin => Action::Pin {
                window: None,
                to: None,
            },
            Source::Move {
                direction,
                whole_group,
            } => change(WindowCommand::Move {
                direction: direction.into(),
                whole_group,
            }),
            Source::MoveToEdge { way } => change(WindowCommand::MoveToEdge {
                last: way.is_forward(),
            }),
            Source::TakeNextIn => change(WindowCommand::Join),
            Source::PutLastOut => change(WindowCommand::Expel),
            Source::Width { change: by } => change(WindowCommand::Width(by.into())),
            Source::Height { change: by } => change(WindowCommand::Height(by.into())),
            Source::CycleWidth { way } => change(WindowCommand::CycleWidth {
                forward: way.is_forward(),
            }),
            Source::CycleHeight { way } => change(WindowCommand::CycleHeight {
                forward: way.is_forward(),
            }),
            Source::ResetHeight => change(WindowCommand::ResetHeight),
            Source::ToggleFullWidth => change(WindowCommand::ToggleFullWidth),
            Source::FillWidth => change(WindowCommand::FillWidth),
            Source::ToggleTabbed => change(WindowCommand::ToggleTabbed),
            Source::Promote => change(WindowCommand::Promote),
            Source::AddMasters { count } => change(WindowCommand::MasterCount(count)),
            Source::Center => change(WindowCommand::Center),
            Source::CenterVisible => change(WindowCommand::CenterVisible),
            Source::Float { switch } => float(FloatCommand::Set(switch.into())),
            Source::Place { x, y, size } => float(FloatCommand::Place(Spot {
                x: x.into(),
                y: y.into(),
                size: size.map(|size| (size.width.into(), size.height.into())),
            })),
            Source::MoveBy { right, down } => {
                float(FloatCommand::MoveBy(Point { x: right, y: down }))
            }
            Source::Raise => float(FloatCommand::Raise),
            Source::Lower => float(FloatCommand::Lower),
            Source::Maximize { switch } => state(WindowState::Maximized, switch),
            Source::Fullscreen { switch } => state(WindowState::Fullscreen, switch),
            Source::Minimize { switch } => state(WindowState::Minimized, switch),
        };
        Self::Model(action)
    }
}

impl From<Layout> for LayoutChoice {
    fn from(source: Layout) -> Self {
        match source {
            Layout::Next => Self::Next,
            Layout::Previous => Self::Previous,
            Layout::Named { name } => Self::Named(name),
        }
    }
}

impl From<Workspace> for WorkspaceRef {
    fn from(source: Workspace) -> Self {
        match source {
            Workspace::Current => Self::Current,
            Workspace::Next => Self::Next,
            Workspace::Previous => Self::Previous,
            Workspace::Last => Self::Last,
            Workspace::Number { number } => Self::Number(number),
            Workspace::Named { name } => Self::Name(name),
            Workspace::On { output } => Self::On(output.into()),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SourceOutputChange {
    Enabled {
        switch: SourceSwitch,
    },
    Mode {
        width: u16,
        height: u16,
        refresh: Option<f64>,
    },
    Scale {
        factor: f64,
    },
    Turn {
        turn: Turn,
    },
    Position {
        x: i32,
        y: i32,
    },
}

impl From<SourceOutputChange> for OutputChange {
    fn from(source: SourceOutputChange) -> Self {
        match source {
            SourceOutputChange::Enabled { switch } => Self::Enabled(switch.into()),
            SourceOutputChange::Mode {
                width,
                height,
                refresh,
            } => Self::Mode(OutputMode {
                width,
                height,
                refresh,
            }),
            SourceOutputChange::Scale { factor } => Self::Scale(factor),
            SourceOutputChange::Turn { turn } => Self::Turn(turn),
            SourceOutputChange::Position { x, y } => Self::Position(OutputPosition { x, y }),
        }
    }
}

impl From<Output> for OutputRef {
    fn from(source: Output) -> Self {
        match source {
            Output::Current => Self::Active,
            Output::Next => Self::Next,
            Output::Toward { direction } => Self::Toward(direction.into()),
            Output::Named { name } => Self::Identity(OutputIdentity(name)),
        }
    }
}

impl Way {
    fn is_forward(self) -> bool {
        self == Self::Forward
    }
}

impl From<SourceStep> for Step {
    fn from(source: SourceStep) -> Self {
        match source {
            SourceStep::Left => Self::Toward(Direction::Left),
            SourceStep::Right => Self::Toward(Direction::Right),
            SourceStep::Up => Self::Toward(Direction::Up),
            SourceStep::Down => Self::Toward(Direction::Down),
            SourceStep::First => Self::First,
            SourceStep::Last => Self::Last,
        }
    }
}

impl From<SourceSwitch> for Switch {
    fn from(source: SourceSwitch) -> Self {
        match source {
            SourceSwitch::On => Self::On,
            SourceSwitch::Off => Self::Off,
            SourceSwitch::Toggle => Self::Toggle,
        }
    }
}

impl From<SourcePinTo> for PinTo {
    fn from(source: SourcePinTo) -> Self {
        match source {
            SourcePinTo::Output => Self::Output,
            SourcePinTo::Everywhere => Self::Everywhere,
            SourcePinTo::Workspaces { workspaces } => {
                Self::Workspaces(workspaces.into_iter().map(Into::into).collect())
            }
        }
    }
}

impl From<Resize> for Change {
    fn from(source: Resize) -> Self {
        match source {
            Resize::To { length } => Self::To(length.into()),
            Resize::ByShare { fraction } => Self::By(Length::Share(millionths(fraction))),
            Resize::ByPx { pixels } => Self::By(Length::Pixels(pixels)),
        }
    }
}

impl From<SourceAnchor> for Anchor {
    fn from(source: SourceAnchor) -> Self {
        match source {
            SourceAnchor::Start { pixels } => Self::Start(pixels),
            SourceAnchor::Center { pixels } => Self::Center(pixels),
            SourceAnchor::End { pixels } => Self::End(pixels),
        }
    }
}
