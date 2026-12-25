//! A connection to a running compositor.

use std::{
    collections::VecDeque,
    env,
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
};

use crate::{
    message::{Answer, Message, PROTOCOL, Request, SOCKET_VARIABLE},
    state::Event,
};

/// A connection to a running compositor. Every call blocks until there is an
/// answer.
#[derive(Debug)]
pub struct Client {
    stream: BufReader<UnixStream>,
    line: String,
    /// The events that arrived while somebody waited for an answer.
    events: VecDeque<Event>,
}

/// The reasons why the compositor does not answer as expected.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// This process does not run in a session of Transom.
    #[error("{SOCKET_VARIABLE} is not set, so there is no session to talk to")]
    NoSession,
    /// The socket does not work.
    #[error("the connection to {} does not work", .0.display())]
    Socket(PathBuf, #[source] io::Error),
    /// The connection broke.
    #[error("the connection broke")]
    Broken(#[from] io::Error),
    /// The compositor closed the connection.
    #[error("the session ended")]
    Closed,
    /// The compositor said something that this version does not understand.
    #[error("the compositor said something unknown")]
    Unknown(#[from] serde_json::Error),
    /// The compositor has another version of the messages.
    #[error("the compositor speaks version {0} of the messages, and not {PROTOCOL}")]
    Version(u32),
    /// The compositor refused a request.
    #[error("{0}")]
    Refused(String),
}

impl Client {
    /// Connects to the session that this process runs in.
    ///
    /// # Errors
    ///
    /// Fails when there is no such session, or when it has another version of
    /// the messages.
    pub fn connect() -> Result<Self, Error> {
        let path = env::var_os(SOCKET_VARIABLE).ok_or(Error::NoSession)?;
        Self::connect_to(Path::new(&path))
    }

    /// Connects to the session with this socket.
    ///
    /// # Errors
    ///
    /// Fails when nobody listens there, or somebody with another version of the
    /// messages.
    pub fn connect_to(path: &Path) -> Result<Self, Error> {
        let stream = UnixStream::connect(path);
        let stream = stream.map_err(|error| Error::Socket(path.to_owned(), error))?;
        let mut client = Self {
            stream: BufReader::new(stream),
            line: String::new(),
            events: VecDeque::new(),
        };
        match client.read()? {
            Message::Transom { protocol, .. } if protocol == PROTOCOL => Ok(client),
            Message::Transom { protocol, .. } => Err(Error::Version(protocol)),
            Message::Error(reason) => Err(Error::Refused(reason)),
            Message::Answer(_) | Message::Event(_) => Err(Error::Closed),
        }
    }

    /// Asks for something and waits for the answer.
    ///
    /// # Errors
    ///
    /// Fails when the compositor refuses the request, and when the connection
    /// broke.
    pub fn ask(&mut self, request: &Request) -> Result<Answer, Error> {
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        self.stream.get_mut().write_all(&line)?;
        loop {
            match self.read()? {
                Message::Answer(answer) => return Ok(answer),
                Message::Error(reason) => return Err(Error::Refused(reason)),
                Message::Event(event) => self.events.push_back(event),
                Message::Transom { .. } => {}
            }
        }
    }

    /// Waits for the next event. There are none before a request for
    /// [`Request::Events`].
    ///
    /// # Errors
    ///
    /// Fails when the connection broke.
    pub fn next_event(&mut self) -> Result<Event, Error> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Ok(event);
            }
            if let Message::Event(event) = self.read()? {
                return Ok(event);
            }
        }
    }

    fn read(&mut self) -> Result<Message, Error> {
        self.line.clear();
        if self.stream.read_line(&mut self.line)? == 0 {
            return Err(Error::Closed);
        }
        Ok(serde_json::from_str(&self.line)?)
    }
}
