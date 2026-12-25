//! The messages that programs exchange with a running compositor, and a small
//! blocking [client](Client).
//!
//! The socket is at the path in the environment variable [`SOCKET_VARIABLE`].
//! The compositor begins with a [`Message::Transom`]. After that, a program
//! sends one [`Request`] on each line, and gets one [`Message`] for each.

mod action;
mod client;
mod message;
mod state;

pub use action::{
    Action, Anchor, Direction, FloatSize, LayoutName, Length, NotPossible, OtherLayout,
    OtherWindow, OutputChange, OutputRef, PLACES, Part, PinTo, Resize, SCALES, Step, Switch, Turn,
    Way, WorkspaceRef,
};
pub use client::{Client, Error};
pub use message::{
    Affected, Answer, Bind, Counters, Difference, MAX_REQUEST, Message, PROTOCOL, Preview, Request,
    SOCKET_VARIABLE,
};
pub use state::{
    Area, Configuration, Device, Event, Keyboard, Layer, Mode, Output, Panel, Pin, State, Window,
    Workspace,
};
