//! The messages. Each one is a JSON value on a line of its own.

use serde::{Deserialize, Serialize};

use crate::{
    action::Action,
    state::{Device, Event, Output, Panel, State, Window, Workspace},
};

/// The version of the messages. It grows with every change that an older
/// program could misunderstand. New fields and new events are no such change, so
/// ignore those that you do not know.
pub const PROTOCOL: u32 = 1;

/// The environment variable with the path of the socket.
pub const SOCKET_VARIABLE: &str = "TRANSOM_SOCKET";

/// The longest request, in bytes with the end of the line.
pub const MAX_REQUEST: usize = 64 * 1024;

/// What a program can ask for. The answers come in the order of the requests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Everything at once.
    State,
    /// The outputs.
    Outputs,
    /// The input devices.
    Devices,
    /// The workspaces.
    Workspaces,
    /// The windows.
    Windows,
    /// The surfaces outside of windows.
    Panels,
    /// What the keys do.
    Binds,
    /// What became of the frames of each output.
    Counters,
    /// The whole state and then every change of it, as
    /// [events](Message::Event). Other requests still work.
    Events,
    /// Does something.
    Do {
        /// What to do.
        action: Action,
        /// The number of the window that it is about, in place of the focused
        /// one.
        #[serde(default)]
        window: Option<u64>,
    },
    /// Reads the configuration again.
    Reload,
}

/// What the compositor says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Message {
    /// The first message of every connection.
    Transom {
        /// The version of the compositor.
        version: String,
        /// The version of the messages, see [`PROTOCOL`].
        protocol: u32,
    },
    /// The answer to a request.
    Answer(Answer),
    /// Why a request was refused. Nothing happened then.
    Error(String),
    /// Something changed. Only a connection that asked for the
    /// [events](Request::Events) gets this.
    Event(Event),
}

/// The answer to a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// It was done, and there is nothing to say about it.
    Done,
    /// Everything at once.
    State(Box<State>),
    /// The outputs.
    Outputs(Vec<Output>),
    /// The input devices.
    Devices(Vec<Device>),
    /// The workspaces.
    Workspaces(Vec<Workspace>),
    /// The windows.
    Windows(Vec<Window>),
    /// The surfaces outside of windows.
    Panels(Vec<Panel>),
    /// What the keys do.
    Binds(Vec<Bind>),
    /// What became of the frames of each output.
    Counters(Vec<Counters>),
}

/// Keys and what they do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bind {
    /// The mode in which it works, or nothing for the usual one.
    pub mode: Option<String>,
    /// The names of the keys that are held together, for each step of a chord.
    pub keys: Vec<Vec<String>>,
    /// What it does, in words.
    pub text: String,
}

/// What became of the frames of an output since it appeared.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    /// The connector of the output.
    pub output: String,
    /// Frames that were drawn and accepted by the display.
    pub drawn: u64,
    /// Frames that the display put together without drawing.
    pub direct: u64,
    /// Frames that were not drawn, because they would have looked the same.
    pub skipped: u64,
    /// Frames that failed or that the display did not take.
    pub refused: u64,
    /// Refreshes that passed while a finished frame should have been visible.
    pub missed: u64,
    /// Pixels that were drawn again in all drawn frames.
    pub pixels: u64,
}
