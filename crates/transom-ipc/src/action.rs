//! The actions, in the same shape as in the configuration.
//!
//! In JSON, an action without arguments is its name, such as `"close_window"`.
//! One with arguments is an object, such as `{"focus": {"step": "left"}}`.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// Something that a user can do. Where an action is about a window, it is the
/// focused one, unless the [request](crate::Request::Do) names another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Shows a workspace on its output.
    ShowWorkspace {
        /// The workspace.
        workspace: WorkspaceRef,
    },
    /// Shows or hides a scratch workspace.
    ScratchWorkspace {
        /// The name of the workspace.
        name: String,
        /// Whether it is shown.
        #[serde(default)]
        switch: Switch,
    },
    /// Moves the window to another workspace.
    SendToWorkspace {
        /// The target.
        workspace: WorkspaceRef,
        /// Whether the others in its group move too.
        #[serde(default)]
        whole_group: bool,
        /// Whether the focus goes there as well.
        #[serde(default = "yes")]
        follow: bool,
    },
    /// Moves a workspace by one step in the order of its output.
    MoveWorkspace {
        /// Where it moves.
        way: Way,
        /// The workspace.
        #[serde(default)]
        workspace: WorkspaceRef,
    },
    /// Moves a workspace to another output and shows it there.
    SendWorkspaceToOutput {
        /// The target.
        output: OutputRef,
        /// The workspace.
        #[serde(default)]
        workspace: WorkspaceRef,
    },
    /// Gives a workspace a name, or takes it away.
    RenameWorkspace {
        /// The new name.
        #[serde(default)]
        name: Option<String>,
        /// The workspace.
        #[serde(default)]
        workspace: WorkspaceRef,
    },
    /// Keeps a workspace when it is empty, or no longer.
    ToggleKeepWorkspace {
        /// The workspace.
        #[serde(default)]
        workspace: WorkspaceRef,
    },
    /// Gives a workspace another layout.
    SetLayout {
        /// The layout.
        layout: LayoutName,
        /// The workspace.
        #[serde(default)]
        workspace: WorkspaceRef,
    },
    /// Moves the view of a scroller.
    MoveView {
        /// How far to the right, in logical pixels.
        pixels: i32,
        /// The workspace.
        #[serde(default)]
        workspace: WorkspaceRef,
    },
    /// Asks the window to close.
    CloseWindow,
    /// Gives the focus to a neighbor.
    Focus {
        /// Which one.
        step: Step,
        /// Whether it can be on another output.
        #[serde(default)]
        across_outputs: bool,
    },
    /// Gives the focus to a window anywhere.
    FocusWindow {
        /// Which one.
        #[serde(default)]
        window: OtherWindow,
    },
    /// Goes from the tiled windows to the floating ones, or back.
    FocusOtherLayer,
    /// Shows or hides the window of a scratchpad.
    Scratchpad {
        /// The name of the scratchpad.
        name: String,
        /// Whether it is shown.
        #[serde(default)]
        switch: Switch,
    },
    /// Puts the window into a scratchpad.
    PutInScratchpad {
        /// The name of the scratchpad.
        name: String,
    },
    /// Takes the window out of its scratchpad.
    TakeFromScratchpad,
    /// Shows the window on several workspaces.
    Pin {
        /// Which ones.
        to: PinTo,
    },
    /// Pins the window, or ends the pin when it has this one already.
    TogglePin {
        /// Which ones.
        #[serde(default)]
        to: PinTo,
    },
    /// Ends a pin.
    Unpin,
    /// Moves the window by one step.
    Move {
        /// Where to.
        direction: Direction,
        /// Whether the others in its group move too.
        #[serde(default)]
        whole_group: bool,
    },
    /// Moves the window to an end of the layout.
    MoveToEdge {
        /// To which end.
        way: Way,
    },
    /// Takes the next window into the group.
    TakeNextIn,
    /// Puts the last window out of the group.
    PutLastOut,
    /// Changes the width.
    Width {
        /// By how much.
        change: Resize,
    },
    /// Changes the height.
    Height {
        /// By how much.
        change: Resize,
    },
    /// Uses the next width of the settings.
    CycleWidth {
        /// Whether wider ones come first.
        #[serde(default)]
        way: Way,
    },
    /// Uses the next height of the settings.
    CycleHeight {
        /// Whether higher ones come first.
        #[serde(default)]
        way: Way,
    },
    /// Shares the height equally again.
    ResetHeight,
    /// Uses the full width, or the one from before.
    ToggleFullWidth,
    /// Makes the window as wide as the free space in the view.
    FillWidth,
    /// Shows the windows of the group as tabs, or below each other.
    ToggleTabbed,
    /// Makes the window the first master.
    Promote,
    /// Changes the number of masters.
    AddMasters {
        /// By how many.
        count: i32,
    },
    /// Moves the group to the center.
    Center,
    /// Moves all visible groups to the center.
    CenterVisible,
    /// Lets the window float, or tiles it.
    Float {
        /// Whether it floats.
        #[serde(default)]
        switch: Switch,
    },
    /// Gives a floating window a place.
    Place {
        /// The place from the left to the right.
        x: Anchor,
        /// The place from the top to the bottom.
        y: Anchor,
        /// The size, if it changes.
        #[serde(default)]
        size: Option<FloatSize>,
    },
    /// Moves a floating window.
    MoveBy {
        /// How far to the right, in logical pixels.
        right: i32,
        /// How far down, in logical pixels.
        down: i32,
    },
    /// Moves a floating window to the next edge of another one or of the space.
    Push {
        /// Where it goes.
        direction: Direction,
    },
    /// Moves one edge of a floating window. The others stay.
    Stretch {
        /// The edge.
        direction: Direction,
        /// How far it moves outwards, in logical pixels.
        pixels: i32,
    },
    /// Moves one edge of a floating window to the next edge of another one or
    /// of the space.
    StretchToEdge {
        /// The edge.
        direction: Direction,
    },
    /// Gives a floating window a half or a quarter of the space, or its earlier
    /// place when it has that part already.
    Snap {
        /// The half or the quarter.
        to: Part,
    },
    /// Puts the window above the other floating ones.
    Raise,
    /// Puts the window below the other floating ones.
    Lower,
    /// Lets the window fill the space that panels leave free.
    Maximize {
        /// Whether it does.
        #[serde(default)]
        switch: Switch,
    },
    /// Lets the window fill its output.
    Fullscreen {
        /// Whether it does.
        #[serde(default)]
        switch: Switch,
    },
    /// Puts the window out of the way.
    Minimize {
        /// Whether it is.
        #[serde(default)]
        switch: Switch,
    },
    /// Runs a program.
    Spawn {
        /// The program and its arguments.
        command: Vec<String>,
    },
    /// Runs a line in the shell.
    SpawnShell {
        /// The line.
        line: String,
    },
    /// Starts a program of the configuration.
    StartProgram {
        /// Its name there.
        name: String,
    },
    /// Makes a mode of the configuration active.
    EnterMode {
        /// Its name there.
        name: String,
    },
    /// Goes back to the usual binds.
    LeaveMode,
    /// Uses another layout of the keyboard.
    UseKeyboardLayout {
        /// Which one.
        layout: OtherLayout,
    },
    /// Takes the keys of the binds back from a window, or gives them to it.
    ToggleInhibit,
    /// Takes the pointer back from a window.
    FreePointer,
    /// Turns all monitors off until the next input of the user.
    TurnMonitorsOff,
    /// Changes an output until the session ends or its settings change.
    ChangeOutput {
        /// The output.
        output: OutputRef,
        /// What changes.
        change: OutputChange,
        /// Whether the change goes away unless
        /// [`KeepOutputs`](Self::KeepOutputs) follows.
        #[serde(default)]
        confirm: bool,
    },
    /// Keeps the changes of outputs that would go away.
    KeepOutputs,
    /// Takes these changes back at once.
    RestoreOutputs,
    /// Creates an output without a monitor until the session ends.
    CreateVirtualOutput {
        /// Its name, which no other output has.
        name: String,
        /// The width in pixels.
        #[serde(default = "usual_width")]
        width: u16,
        /// The height in pixels.
        #[serde(default = "usual_height")]
        height: u16,
        /// The refresh rate in hertz.
        #[serde(default = "usual_refresh")]
        refresh: f64,
        /// The number of physical pixels for each logical one.
        #[serde(default = "usual_scale")]
        scale: f64,
    },
    /// Removes such an output.
    RemoveVirtualOutput {
        /// Its name.
        name: String,
    },
    /// Brings the pointer and the focus back from a virtual output to the
    /// nearest monitor.
    ReturnPointer,
    /// Shows a list of all binds, or hides it.
    ShowBinds {
        /// Whether it is shown.
        #[serde(default)]
        switch: Switch,
    },
    /// Ends the session.
    Quit {
        /// Whether the user has to confirm it.
        #[serde(default = "yes")]
        ask: bool,
    },
    /// Moves the window below the pointer until the button goes up. Only a bind
    /// of a button can do this.
    DragToMove,
    /// Resizes the window below the pointer until the button goes up. Only a
    /// bind of a button can do this.
    DragToResize,
}

/// A way to say which workspace is meant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceRef {
    /// The one with the focus.
    #[default]
    Current,
    /// The next one on the output.
    Next,
    /// The one before on the output.
    Previous,
    /// The one that was shown before the current one.
    Last,
    /// The one with a number.
    Number {
        /// The number, from 1 to 9999.
        number: u32,
    },
    /// The one with a name.
    Named {
        /// The name.
        name: String,
    },
    /// The one that an output shows.
    On {
        /// The output.
        output: OutputRef,
    },
}

/// A way to say which output is meant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputRef {
    /// The one with the focus.
    Current,
    /// The next one from the left to the right.
    Next,
    /// The nearest one in a direction.
    Toward {
        /// The direction.
        direction: Direction,
    },
    /// The one with a name.
    Named {
        /// Its connector, its name in the configuration, or the maker, the
        /// model and the serial number with spaces in between.
        name: String,
    },
}

/// Toward the end, or toward the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// Toward the end.
    #[default]
    Forward,
    /// Toward the start.
    Backward,
}

/// A direction on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// To the left.
    Left,
    /// To the right.
    Right,
    /// Up.
    Up,
    /// Down.
    Down,
}

/// A half or a quarter of the space that panels leave free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// The left half.
    Left,
    /// The right half.
    Right,
    /// The upper half.
    Upper,
    /// The lower half.
    Lower,
    /// The upper left quarter.
    UpperLeft,
    /// The upper right quarter.
    UpperRight,
    /// The lower left quarter.
    LowerLeft,
    /// The lower right quarter.
    LowerRight,
}

/// A step from one window to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// To the left.
    Left,
    /// To the right.
    Right,
    /// Up.
    Up,
    /// Down.
    Down,
    /// To the start of the layout.
    First,
    /// To the end of the layout.
    Last,
}

/// A window other than the focused one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtherWindow {
    /// The one that had the focus before.
    #[default]
    Last,
    /// The one that asked for attention last.
    Urgent,
}

/// Whether something is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    /// It is on.
    On,
    /// It is off.
    Off,
    /// It becomes what it is not now.
    #[default]
    Toggle,
}

/// The name of a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutName {
    /// Columns on an endless strip.
    Scroller,
    /// A master area with a stack beside it.
    Tile,
    /// One window at a time.
    Monocle,
    /// Every window floats.
    Floating,
}

/// Where a pinned window is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PinTo {
    /// On every workspace of its output.
    #[default]
    Output,
    /// On every workspace.
    Everywhere,
    /// On these workspaces.
    Workspaces {
        /// At least one.
        workspaces: Vec<WorkspaceRef>,
    },
}

/// A change of a length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Resize {
    /// It becomes this long.
    To {
        /// The new length.
        length: Length,
    },
    /// It changes by a part of the space.
    ByShare {
        /// The part, from -10 to 10.
        fraction: f64,
    },
    /// It changes by a number of logical pixels.
    ByPx {
        /// The number.
        pixels: i32,
    },
}

/// A length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Length {
    /// A part of the space.
    Share {
        /// The part, from 0.01 to 10.
        fraction: f64,
    },
    /// A number of logical pixels.
    Px {
        /// The number, from 1 on.
        pixels: i32,
    },
}

/// A place on one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Anchor {
    /// At the left or upper edge.
    Start {
        /// The distance to it.
        #[serde(default)]
        pixels: i32,
    },
    /// At the center.
    Center {
        /// The distance to it.
        #[serde(default)]
        pixels: i32,
    },
    /// At the right or lower edge.
    End {
        /// The distance to it.
        #[serde(default)]
        pixels: i32,
    },
}

/// The size of a floating window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloatSize {
    /// The width.
    pub width: Length,
    /// The height.
    pub height: Length,
}

/// Another layout of the keyboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum OtherLayout {
    /// The next one in the configuration.
    Next,
    /// The one before.
    Previous,
    /// The one with a name.
    Named {
        /// Its name in the configuration.
        name: String,
    },
}

/// A change of an output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputChange {
    /// Turns it on or off.
    Enabled {
        /// Whether it is on.
        switch: Switch,
    },
    /// Gives it another size and refresh rate.
    Mode {
        /// The width in pixels.
        width: u16,
        /// The height in pixels.
        height: u16,
        /// The refresh rate in hertz. Without one, it is the highest.
        #[serde(default)]
        refresh: Option<f64>,
    },
    /// Gives it another number of pixels for each logical one.
    Scale {
        /// The number, from 0.5 to 8.
        factor: f64,
    },
    /// Turns its picture.
    Turn {
        /// How it is turned afterwards.
        turn: Turn,
    },
    /// Moves it to another place among the outputs.
    Position {
        /// How far it is to the right, in logical pixels.
        x: i32,
        /// How far it is down.
        y: i32,
    },
}

/// How a picture is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    /// It is not turned.
    Upright,
    /// A quarter clockwise.
    Right,
    /// Upside down.
    Around,
    /// A quarter counterclockwise.
    Left,
}

/// A value of an action that is not possible.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct NotPossible(String);

const PIXELS: RangeInclusive<i32> = -65_535..=65_535;

/// The places on one axis that an output can have, in logical pixels.
pub const PLACES: RangeInclusive<i32> = -100_000..=100_000;

/// The scales that an output can have.
pub const SCALES: RangeInclusive<f64> = 0.5..=8.0;

fn yes() -> bool {
    true
}

fn usual_width() -> u16 {
    1920
}

fn usual_height() -> u16 {
    1080
}

fn usual_refresh() -> f64 {
    60.0
}

fn usual_scale() -> f64 {
    1.0
}

impl Action {
    /// Checks that all values are possible. The configuration has the same
    /// limits.
    ///
    /// # Errors
    ///
    /// Fails for a value that no action can have, such as the workspace 0.
    pub fn check(&self) -> Result<(), NotPossible> {
        match self {
            Self::ShowWorkspace { workspace }
            | Self::SendToWorkspace { workspace, .. }
            | Self::MoveWorkspace { workspace, .. }
            | Self::SendWorkspaceToOutput { workspace, .. }
            | Self::RenameWorkspace { workspace, .. }
            | Self::ToggleKeepWorkspace { workspace }
            | Self::SetLayout { workspace, .. } => workspace.check(),
            Self::MoveView { pixels, workspace } => {
                within("the distance", *pixels, PIXELS)?;
                workspace.check()
            }
            Self::Pin {
                to: PinTo::Workspaces { workspaces },
            }
            | Self::TogglePin {
                to: PinTo::Workspaces { workspaces },
            } => {
                not_empty("the list of workspaces", workspaces)?;
                workspaces.iter().try_for_each(WorkspaceRef::check)
            }
            Self::Width { change } | Self::Height { change } => match change {
                Resize::To { length } => length.check(),
                Resize::ByShare { fraction } => within("the part", *fraction, -10.0..=10.0),
                Resize::ByPx { pixels } => within("the change", *pixels, PIXELS),
            },
            Self::AddMasters { count } => within("the number of masters", *count, -100..=100),
            Self::Place { x, y, size } => {
                x.check()?;
                y.check()?;
                size.iter()
                    .flat_map(|size| [&size.width, &size.height])
                    .try_for_each(Length::check)
            }
            Self::MoveBy { right, down } => [right, down]
                .into_iter()
                .try_for_each(|pixels| within("the distance", *pixels, PIXELS)),
            Self::Stretch { pixels, .. } => within("the distance", *pixels, PIXELS),
            Self::Spawn { command } => not_empty("the command", command),
            Self::ChangeOutput { change, .. } => change.check(),
            Self::CreateVirtualOutput {
                width,
                height,
                refresh,
                scale,
                ..
            } => {
                let mode = OutputChange::Mode {
                    width: *width,
                    height: *height,
                    refresh: Some(*refresh),
                };
                mode.check()?;
                OutputChange::Scale { factor: *scale }.check()
            }
            _ => Ok(()),
        }
    }
}

impl WorkspaceRef {
    fn check(&self) -> Result<(), NotPossible> {
        match self {
            Self::Number { number } => within("the number of a workspace", *number, 1..=9_999),
            _ => Ok(()),
        }
    }
}

impl Length {
    fn check(&self) -> Result<(), NotPossible> {
        match self {
            Self::Share { fraction } => within("the part", *fraction, 0.01..=10.0),
            Self::Px { pixels } => within("the length", *pixels, 1..=65_535),
        }
    }
}

impl Anchor {
    fn check(&self) -> Result<(), NotPossible> {
        let (Self::Start { pixels } | Self::Center { pixels } | Self::End { pixels }) = self;
        within("the distance", *pixels, PIXELS)
    }
}

impl OutputChange {
    fn check(&self) -> Result<(), NotPossible> {
        match self {
            Self::Mode {
                width,
                height,
                refresh,
            } => {
                within("the width", *width, 1..=u16::MAX)?;
                within("the height", *height, 1..=u16::MAX)?;
                refresh.map_or(Ok(()), |refresh| {
                    within("the refresh rate", refresh, 1.0..=1_000.0)
                })
            }
            Self::Scale { factor } => within("the scale", *factor, SCALES),
            Self::Position { x, y } => {
                within("the place", *x, PLACES)?;
                within("the place", *y, PLACES)
            }
            Self::Enabled { .. } | Self::Turn { .. } => Ok(()),
        }
    }
}

fn within<T: PartialOrd + std::fmt::Display>(
    what: &str,
    value: T,
    range: RangeInclusive<T>,
) -> Result<(), NotPossible> {
    if range.contains(&value) {
        return Ok(());
    }
    let (start, end) = range.into_inner();
    Err(NotPossible(format!(
        "{what} has to be from {start} to {end}, and not {value}"
    )))
}

fn not_empty<T>(what: &str, list: &[T]) -> Result<(), NotPossible> {
    match list.is_empty() {
        true => Err(NotPossible(format!("{what} is empty"))),
        false => Ok(()),
    }
}
