//! The way of an action into the model.

use transom_core::{
    Action, Anchor, Change, Direction, DragKind, FloatCommand, Grip, LayoutKind, Length,
    OutputIdentity, OutputRef, Part, PinTo, Point, Spot, Step, Switch, ViewChange, WindowCommand,
    WindowRef, WindowState, WorkspaceRef,
};
use transom_ipc as ipc;

use crate::{
    binds::{Command, Start},
    keyboard::LayoutChoice,
    outputs::{OutputChange, OutputMode, OutputPosition},
    schema::millionths,
};

/// Something that has another type in the model.
pub(crate) trait InModel {
    /// That type.
    type Model;

    fn in_model(self) -> Self::Model;
}

impl From<ipc::Action> for Command {
    fn from(source: ipc::Action) -> Self {
        let change = |command| Action::ChangeWindow {
            window: None,
            command,
        };
        let float = |command| Action::Float {
            window: None,
            command,
        };
        let state = |state, switch: ipc::Switch| Action::SetState {
            window: None,
            state,
            switch: switch.in_model(),
        };
        let action = match source {
            ipc::Action::Spawn { command } => return Self::Start(Start::Command(command)),
            ipc::Action::SpawnShell { line } => return Self::Start(Start::Line(line)),
            ipc::Action::StartProgram { name } => return Self::Start(Start::Program(name)),
            ipc::Action::EnterMode { name } => return Self::EnterMode(name),
            ipc::Action::LeaveMode => return Self::LeaveMode,
            ipc::Action::UseKeyboardLayout { layout } => return Self::UseLayout(layout.in_model()),
            ipc::Action::ToggleInhibit => return Self::ToggleInhibit,
            ipc::Action::FreePointer => return Self::FreePointer,
            ipc::Action::TurnMonitorsOff => return Self::TurnMonitorsOff,
            ipc::Action::ChangeOutput {
                output,
                change,
                confirm,
            } => {
                return Self::ChangeOutput {
                    output: output.in_model(),
                    change: change.in_model(),
                    confirm,
                };
            }
            ipc::Action::KeepOutputs => return Self::KeepOutputs,
            ipc::Action::RestoreOutputs => return Self::RestoreOutputs,
            ipc::Action::CreateVirtualOutput {
                name,
                width,
                height,
                refresh,
                scale,
            } => {
                return Self::CreateVirtualOutput {
                    name,
                    mode: OutputMode {
                        width,
                        height,
                        refresh: Some(refresh),
                    },
                    scale,
                };
            }
            ipc::Action::RemoveVirtualOutput { name } => return Self::RemoveVirtualOutput(name),
            ipc::Action::ReturnPointer => return Self::ReturnPointer,
            ipc::Action::ShowBinds { switch } => return Self::ShowBinds(switch.in_model()),
            ipc::Action::Quit { ask } => return Self::Quit { ask },
            ipc::Action::DragToMove => return Self::Drag(DragKind::Move),
            ipc::Action::DragToResize => return Self::Drag(DragKind::Resize(None)),
            ipc::Action::ShowWorkspace { workspace } => Action::ShowWorkspace(workspace.in_model()),
            ipc::Action::ScratchWorkspace { name, switch } => Action::ShowScratchWorkspace {
                name,
                switch: switch.in_model(),
            },
            ipc::Action::SendToWorkspace {
                workspace,
                whole_group,
                follow,
            } => Action::SendToWorkspace {
                window: None,
                whole_group,
                workspace: workspace.in_model(),
                follow,
            },
            ipc::Action::MoveWorkspace { way, workspace } => Action::ReorderWorkspace {
                workspace: workspace.in_model(),
                forward: is_forward(way),
            },
            ipc::Action::SendWorkspaceToOutput { output, workspace } => {
                Action::SendWorkspaceToOutput {
                    workspace: workspace.in_model(),
                    output: output.in_model(),
                }
            }
            ipc::Action::RenameWorkspace { name, workspace } => Action::RenameWorkspace {
                workspace: workspace.in_model(),
                name,
            },
            ipc::Action::ToggleKeepWorkspace { workspace } => {
                Action::ToggleKeepWorkspace(workspace.in_model())
            }
            ipc::Action::SetLayout { layout, workspace } => Action::SetLayout {
                workspace: workspace.in_model(),
                layout: layout.in_model(),
            },
            ipc::Action::MoveView { pixels, workspace } => Action::MoveView {
                workspace: workspace.in_model(),
                change: ViewChange::By(pixels),
            },
            ipc::Action::CloseWindow => Action::CloseWindow(None),
            ipc::Action::Focus {
                step,
                across_outputs,
            } => Action::Focus {
                step: step.in_model(),
                across_outputs,
            },
            ipc::Action::FocusWindow { window } => Action::FocusWindow(match window {
                ipc::OtherWindow::Last => WindowRef::Last,
                ipc::OtherWindow::Urgent => WindowRef::Urgent,
            }),
            ipc::Action::FocusOtherLayer => Action::FocusOtherLayer,
            ipc::Action::Scratchpad { name, switch } => Action::ShowScratchpad {
                name,
                switch: switch.in_model(),
            },
            ipc::Action::PutInScratchpad { name } => Action::PutInScratchpad {
                window: None,
                name: Some(name),
            },
            ipc::Action::TakeFromScratchpad => Action::PutInScratchpad {
                window: None,
                name: None,
            },
            ipc::Action::Pin { to } => Action::Pin {
                window: None,
                to: Some(to.in_model()),
            },
            ipc::Action::TogglePin { to } => Action::TogglePin {
                window: None,
                to: to.in_model(),
            },
            ipc::Action::Unpin => Action::Pin {
                window: None,
                to: None,
            },
            ipc::Action::Move {
                direction,
                whole_group,
            } => change(WindowCommand::Move {
                direction: direction.in_model(),
                whole_group,
            }),
            ipc::Action::MoveToEdge { way } => change(WindowCommand::MoveToEdge {
                last: is_forward(way),
            }),
            ipc::Action::TakeNextIn => change(WindowCommand::Join),
            ipc::Action::PutLastOut => change(WindowCommand::Expel),
            ipc::Action::Width { change: by } => change(WindowCommand::Width(by.in_model())),
            ipc::Action::Height { change: by } => change(WindowCommand::Height(by.in_model())),
            ipc::Action::CycleWidth { way } => change(WindowCommand::CycleWidth {
                forward: is_forward(way),
            }),
            ipc::Action::CycleHeight { way } => change(WindowCommand::CycleHeight {
                forward: is_forward(way),
            }),
            ipc::Action::ResetHeight => change(WindowCommand::ResetHeight),
            ipc::Action::ToggleFullWidth => change(WindowCommand::ToggleFullWidth),
            ipc::Action::FillWidth => change(WindowCommand::FillWidth),
            ipc::Action::ToggleTabbed => change(WindowCommand::ToggleTabbed),
            ipc::Action::Promote => change(WindowCommand::Promote),
            ipc::Action::AddMasters { count } => change(WindowCommand::MasterCount(count)),
            ipc::Action::Center => change(WindowCommand::Center),
            ipc::Action::CenterVisible => change(WindowCommand::CenterVisible),
            ipc::Action::Float { switch } => float(FloatCommand::Set(switch.in_model())),
            ipc::Action::Place { x, y, size } => float(FloatCommand::Place(Spot {
                x: x.in_model(),
                y: y.in_model(),
                size: size.map(|size| (size.width.in_model(), size.height.in_model())),
            })),
            ipc::Action::MoveBy { right, down } => {
                float(FloatCommand::MoveBy(Point { x: right, y: down }))
            }
            ipc::Action::Push { direction } => float(FloatCommand::Push(direction.in_model())),
            ipc::Action::Stretch { direction, pixels } => float(stretch(direction, pixels)),
            ipc::Action::StretchToEdge { direction } => {
                float(FloatCommand::StretchToEdge(direction.in_model()))
            }
            ipc::Action::Snap { to } => float(FloatCommand::Snap(to.in_model())),
            ipc::Action::Raise => float(FloatCommand::Raise),
            ipc::Action::Lower => float(FloatCommand::Lower),
            ipc::Action::Maximize { switch } => state(WindowState::Maximized, switch),
            ipc::Action::Fullscreen { switch } => state(WindowState::Fullscreen, switch),
            ipc::Action::Minimize { switch } => state(WindowState::Minimized, switch),
        };
        Self::Model(action)
    }
}

impl InModel for ipc::OtherLayout {
    type Model = LayoutChoice;

    fn in_model(self) -> LayoutChoice {
        let source = self;
        match source {
            ipc::OtherLayout::Next => LayoutChoice::Next,
            ipc::OtherLayout::Previous => LayoutChoice::Previous,
            ipc::OtherLayout::Named { name } => LayoutChoice::Named(name),
        }
    }
}

impl InModel for ipc::WorkspaceRef {
    type Model = WorkspaceRef;

    fn in_model(self) -> WorkspaceRef {
        let source = self;
        match source {
            ipc::WorkspaceRef::Current => WorkspaceRef::Current,
            ipc::WorkspaceRef::Next => WorkspaceRef::Next,
            ipc::WorkspaceRef::Previous => WorkspaceRef::Previous,
            ipc::WorkspaceRef::Last => WorkspaceRef::Last,
            ipc::WorkspaceRef::Number { number } => WorkspaceRef::Number(number),
            ipc::WorkspaceRef::Named { name } => WorkspaceRef::Name(name),
            ipc::WorkspaceRef::On { output } => WorkspaceRef::On(output.in_model()),
        }
    }
}

impl InModel for ipc::OutputChange {
    type Model = OutputChange;

    fn in_model(self) -> OutputChange {
        let source = self;
        match source {
            ipc::OutputChange::Enabled { switch } => OutputChange::Enabled(switch.in_model()),
            ipc::OutputChange::Mode {
                width,
                height,
                refresh,
            } => OutputChange::Mode(OutputMode {
                width,
                height,
                refresh,
            }),
            ipc::OutputChange::Scale { factor } => OutputChange::Scale(factor),
            ipc::OutputChange::Turn { turn } => OutputChange::Turn(turn),
            ipc::OutputChange::Position { x, y } => OutputChange::Position(OutputPosition { x, y }),
        }
    }
}

impl InModel for ipc::OutputRef {
    type Model = OutputRef;

    fn in_model(self) -> OutputRef {
        let source = self;
        match source {
            ipc::OutputRef::Current => OutputRef::Active,
            ipc::OutputRef::Next => OutputRef::Next,
            ipc::OutputRef::Toward { direction } => OutputRef::Toward(direction.in_model()),
            ipc::OutputRef::Named { name } => OutputRef::Identity(OutputIdentity(name)),
        }
    }
}

fn is_forward(way: ipc::Way) -> bool {
    way == ipc::Way::Forward
}

impl InModel for ipc::Step {
    type Model = Step;

    fn in_model(self) -> Step {
        let source = self;
        match source {
            ipc::Step::Left => Step::Toward(Direction::Left),
            ipc::Step::Right => Step::Toward(Direction::Right),
            ipc::Step::Up => Step::Toward(Direction::Up),
            ipc::Step::Down => Step::Toward(Direction::Down),
            ipc::Step::First => Step::First,
            ipc::Step::Last => Step::Last,
        }
    }
}

impl InModel for ipc::Switch {
    type Model = Switch;

    fn in_model(self) -> Switch {
        let source = self;
        match source {
            ipc::Switch::On => Switch::On,
            ipc::Switch::Off => Switch::Off,
            ipc::Switch::Toggle => Switch::Toggle,
        }
    }
}

impl InModel for ipc::PinTo {
    type Model = PinTo;

    fn in_model(self) -> PinTo {
        let source = self;
        match source {
            ipc::PinTo::Output => PinTo::Output,
            ipc::PinTo::Everywhere => PinTo::Everywhere,
            ipc::PinTo::Workspaces { workspaces } => {
                PinTo::Workspaces(workspaces.into_iter().map(InModel::in_model).collect())
            }
        }
    }
}

impl InModel for ipc::Resize {
    type Model = Change;

    fn in_model(self) -> Change {
        let source = self;
        match source {
            ipc::Resize::To { length } => Change::To(length.in_model()),
            ipc::Resize::ByShare { fraction } => Change::By(Length::Share(millionths(fraction))),
            ipc::Resize::ByPx { pixels } => Change::By(Length::Pixels(pixels)),
        }
    }
}

impl InModel for ipc::Anchor {
    type Model = Anchor;

    fn in_model(self) -> Anchor {
        let source = self;
        match source {
            ipc::Anchor::Start { pixels } => Anchor::Start(pixels),
            ipc::Anchor::Center { pixels } => Anchor::Center(pixels),
            ipc::Anchor::End { pixels } => Anchor::End(pixels),
        }
    }
}

impl InModel for ipc::LayoutName {
    type Model = LayoutKind;

    fn in_model(self) -> LayoutKind {
        match self {
            Self::Scroller => LayoutKind::Scroller,
            Self::Tile => LayoutKind::Tile,
            Self::Monocle => LayoutKind::Monocle,
            Self::Floating => LayoutKind::Floating,
        }
    }
}

/// Moves one edge outwards.
fn stretch(direction: ipc::Direction, pixels: i32) -> FloatCommand {
    let (x, y, right, down) = match direction {
        ipc::Direction::Left => (Grip::Start, Grip::None, -pixels, 0),
        ipc::Direction::Right => (Grip::End, Grip::None, pixels, 0),
        ipc::Direction::Up => (Grip::None, Grip::Start, 0, -pixels),
        ipc::Direction::Down => (Grip::None, Grip::End, 0, pixels),
    };
    let by = Point { x: right, y: down };
    FloatCommand::ResizeBy { x, y, by }
}

impl InModel for ipc::Part {
    type Model = Part;

    fn in_model(self) -> Part {
        match self {
            Self::Left => Part::Left,
            Self::Right => Part::Right,
            Self::Upper => Part::Upper,
            Self::Lower => Part::Lower,
            Self::UpperLeft => Part::UpperLeft,
            Self::UpperRight => Part::UpperRight,
            Self::LowerLeft => Part::LowerLeft,
            Self::LowerRight => Part::LowerRight,
        }
    }
}

impl InModel for ipc::Direction {
    type Model = Direction;

    fn in_model(self) -> Direction {
        match self {
            Self::Left => Direction::Left,
            Self::Right => Direction::Right,
            Self::Up => Direction::Up,
            Self::Down => Direction::Down,
        }
    }
}

impl InModel for ipc::Length {
    type Model = Length;

    fn in_model(self) -> Length {
        match self {
            Self::Share { fraction } => Length::Share(millionths(fraction)),
            Self::Px { pixels } => Length::Pixels(pixels),
        }
    }
}
