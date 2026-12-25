//! The socket on which other programs ask for things.
//!
//! A thread of its own reads the requests and writes the answers, so that no
//! program can delay a frame. It answers what it can from the last state that
//! the compositor told it. Everything else is a [`Question`] to the compositor.

use std::{
    collections::BTreeMap,
    fs, io,
    io::{ErrorKind, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use calloop::channel::{Channel, Sender, channel};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use tracing::warn;
use transom_ipc::{Action, Answer, Event, MAX_REQUEST, Message, PROTOCOL, Request, State};

use crate::bell::Bell;

/// How many programs can be connected at once.
const MAX_CONNECTIONS: usize = 64;

/// How many bytes may wait for a program that does not read them. Nothing more
/// is done for it until it does.
const MAX_UNREAD: usize = 64 * 1024;

/// How long to wait before the next try when a connection cannot be accepted.
const PAUSE: Duration = Duration::from_millis(100);

/// What the thread wants from the compositor.
#[derive(Debug)]
pub(crate) enum Call {
    /// Whether there is any program that wants to know the state.
    Audience(bool),
    /// A program asks something. It needs a [reply](Server::reply).
    Question(ConnectionId, Question),
    /// A program ended before it got a reply.
    Left(ConnectionId),
}

/// A request that only the compositor can deal with.
#[derive(Debug)]
pub(crate) enum Question {
    Binds,
    Counters,
    Do { action: Action, window: Option<u64> },
    Reload,
    PickWindow,
    Preview(PathBuf),
}

/// Names a connection to a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ConnectionId(u64);

#[derive(Debug)]
enum News {
    State(Arc<State>),
    Reply(ConnectionId, Result<Answer, String>),
}

/// The side of the compositor. The thread ends with it.
#[derive(Debug)]
pub(crate) struct Server {
    path: PathBuf,
    news: Option<mpsc::Sender<News>>,
    bell: Bell,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens at `path`. What a compositor left there when it crashed is
    /// replaced.
    pub(crate) fn start(path: PathBuf) -> io::Result<(Self, Channel<Call>)> {
        let listener = listen(&path)?;
        let bell = Bell::new()?;
        let (news, receiver) = mpsc::channel();
        let (calls, questions) = channel();
        let desk = Desk {
            listener,
            news: receiver,
            bell: bell.clone(),
            calls,
            state: None,
            connections: BTreeMap::new(),
            last: 0,
        };
        let thread = thread::Builder::new()
            .name("socket".into())
            .spawn(move || desk.run())?;
        let server = Self {
            path,
            news: Some(news),
            bell,
            thread: Some(thread),
        };
        Ok((server, questions))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Tells the programs what is true now.
    pub(crate) fn publish(&self, state: Arc<State>) {
        self.send(News::State(state));
    }

    /// Answers a question. Publish what it changed before.
    pub(crate) fn reply(&self, to: ConnectionId, answer: Result<Answer, String>) {
        self.send(News::Reply(to, answer));
    }

    fn send(&self, news: News) {
        if let Some(sender) = &self.news
            && sender.send(news).is_ok()
        {
            self.bell.ring();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.news = None;
        self.bell.ring();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn listen(path: &Path) -> io::Result<UnixListener> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// The side of the programs.
#[derive(Debug)]
struct Desk {
    listener: UnixListener,
    news: mpsc::Receiver<News>,
    bell: Bell,
    calls: Sender<Call>,
    /// The last state, or nothing until the compositor told one after the first
    /// program came.
    state: Option<Arc<State>>,
    connections: BTreeMap<ConnectionId, Connection>,
    last: u64,
}

impl Desk {
    fn run(mut self) {
        while self.wait() {
            self.bell.has_rung();
            let goes_on = self.follow_news();
            self.accept();
            for (id, connection) in &mut self.connections {
                let was_silent = connection.is_silent;
                connection.read();
                if connection.is_waiting && connection.is_silent && !was_silent {
                    let _ = self.calls.send(Call::Left(*id));
                }
                if let Some(state) = &self.state {
                    connection.serve(*id, state, &self.calls);
                }
                connection.write();
            }
            let was_empty = self.connections.is_empty();
            self.connections.retain(|_, it| !it.is_over());
            if !was_empty && self.connections.is_empty() {
                self.state = None;
                let _ = self.calls.send(Call::Audience(false));
            }
            if !goes_on {
                return;
            }
        }
    }

    /// Waits until there is something to do. Returns false when that is not
    /// possible.
    fn wait(&self) -> bool {
        let mut files = vec![
            PollFd::new(&self.bell, PollFlags::IN),
            PollFd::new(&self.listener, PollFlags::IN),
        ];
        for connection in self.connections.values() {
            let wish = connection.wish();
            if !wish.is_empty() {
                files.push(PollFd::new(&connection.stream, wish));
            }
        }
        let mut connections = self.connections.values();
        let can_go_on = connections.any(|it| it.can_go_on(self.state.as_ref()));
        let patience = can_go_on.then(Timespec::default);
        match poll(&mut files, patience.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => true,
            Err(error) => {
                warn!(%error, "programs cannot ask for anything any more");
                false
            }
        }
    }

    /// Takes in what the compositor told. Returns false when it ends.
    fn follow_news(&mut self) -> bool {
        loop {
            match self.news.try_recv() {
                Ok(News::State(state)) => self.state = Some(state),
                Ok(News::Reply(id, answer)) => {
                    if let Some(connection) = self.connections.get_mut(&id) {
                        connection.is_waiting = false;
                        if let Some(state) = &self.state {
                            connection.catch_up(state);
                        }
                        connection.answer(answer);
                    }
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    fn accept(&mut self) {
        loop {
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(error) => {
                    warn!(%error, "a program could not connect");
                    thread::sleep(PAUSE);
                    return;
                }
            };
            let Ok(mut connection) = Connection::new(stream) else {
                continue;
            };
            if self.connections.len() >= MAX_CONNECTIONS {
                connection.answer(Err("too many programs are connected".into()));
                connection.write();
                continue;
            }
            connection.say(&Message::Transom {
                version: env!("CARGO_PKG_VERSION").into(),
                protocol: PROTOCOL,
            });
            if self.connections.is_empty() {
                let _ = self.calls.send(Call::Audience(true));
            }
            self.last += 1;
            self.connections.insert(ConnectionId(self.last), connection);
        }
    }
}

/// A connection to a program.
#[derive(Debug)]
struct Connection {
    stream: UnixStream,
    /// What it said and nobody dealt with yet.
    input: Vec<u8>,
    /// What it did not read yet.
    output: Vec<u8>,
    /// Whether the compositor owes it a reply. No other request is dealt with
    /// until then.
    is_waiting: bool,
    /// Whether it says nothing more.
    is_silent: bool,
    /// Whether it does not listen any more.
    is_deaf: bool,
    /// The last state that its events led to, when it wants events.
    follows: Option<Arc<State>>,
}

impl Connection {
    fn new(stream: UnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            input: Vec::new(),
            output: Vec::new(),
            is_waiting: false,
            is_silent: false,
            is_deaf: false,
            follows: None,
        })
    }

    /// What has to happen to the file before there is something to do.
    fn wish(&self) -> PollFlags {
        let mut wish = PollFlags::empty();
        wish.set(
            PollFlags::IN,
            !self.is_silent && self.input.len() < MAX_REQUEST,
        );
        wish.set(PollFlags::OUT, !self.output.is_empty());
        wish
    }

    /// Whether there is something to do that does not depend on any file.
    fn can_go_on(&self, state: Option<&Arc<State>>) -> bool {
        let Some(state) = state.filter(|_| self.output.is_empty()) else {
            return false;
        };
        let is_behind = self
            .follows
            .as_ref()
            .is_some_and(|known| !Arc::ptr_eq(known, state));
        let has_request = !self.is_waiting
            && (self.input.contains(&b'\n') || self.is_silent && !self.input.is_empty());
        is_behind || has_request
    }

    fn is_over(&self) -> bool {
        let has_nothing_to_say = self.output.is_empty() && self.follows.is_none();
        self.is_silent
            && self.input.is_empty()
            && !self.is_waiting
            && (self.is_deaf || has_nothing_to_say)
    }

    fn read(&mut self) {
        while !self.is_silent && self.input.len() < MAX_REQUEST {
            let room = MAX_REQUEST - self.input.len();
            let mut buffer = [0; 4096];
            let buffer = &mut buffer[..room.min(4096)];
            match self.stream.read(buffer) {
                Ok(0) => self.is_silent = true,
                Ok(length) => self.input.extend_from_slice(&buffer[..length]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(_) => self.is_silent = true,
            }
        }
    }

    fn write(&mut self) {
        let mut written = 0;
        while written < self.output.len() {
            match self.stream.write(&self.output[written..]) {
                Ok(length) => written += length,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.is_deaf = true;
                    written = self.output.len();
                }
            }
        }
        self.output.drain(..written);
    }

    /// Deals with the requests that arrived, in their order.
    fn serve(&mut self, id: ConnectionId, state: &Arc<State>, calls: &Sender<Call>) {
        if self.output.is_empty() {
            self.catch_up(state);
        }
        let input = std::mem::take(&mut self.input);
        let mut rest = &input[..];
        while !self.is_waiting && self.output.len() < MAX_UNREAD && !rest.is_empty() {
            let end = rest.iter().position(|byte| *byte == b'\n');
            let line = match end {
                Some(end) => {
                    let line = &rest[..end];
                    rest = &rest[end + 1..];
                    line
                }
                None if self.is_silent => std::mem::take(&mut rest),
                None if rest.len() >= MAX_REQUEST => {
                    self.answer(Err(format!(
                        "a request has at most {MAX_REQUEST} bytes, so the connection ends"
                    )));
                    self.is_silent = true;
                    self.follows = None;
                    rest = &[];
                    break;
                }
                None => break,
            };
            match serde_json::from_slice(line) {
                Ok(request) => self.deal_with(request, id, state, calls),
                Err(error) => self.answer(Err(format!("this is not a request: {error}"))),
            }
        }
        self.input = rest.to_vec();
    }

    fn deal_with(
        &mut self,
        request: Request,
        id: ConnectionId,
        state: &Arc<State>,
        calls: &Sender<Call>,
    ) {
        self.catch_up(state);
        let question = match request {
            Request::Binds => Question::Binds,
            Request::Counters => Question::Counters,
            Request::Do { action, window } => Question::Do { action, window },
            Request::Reload => Question::Reload,
            Request::Preview { path } => Question::Preview(path),
            Request::PickWindow => Question::PickWindow,
            Request::State => return self.answer(Ok(Answer::State(Box::new((**state).clone())))),
            Request::Outputs => return self.answer(Ok(Answer::Outputs(state.outputs.clone()))),
            Request::Devices => return self.answer(Ok(Answer::Devices(state.devices.clone()))),
            Request::Workspaces => {
                return self.answer(Ok(Answer::Workspaces(state.workspaces.clone())));
            }
            Request::Windows => return self.answer(Ok(Answer::Windows(state.windows.clone()))),
            Request::Panels => return self.answer(Ok(Answer::Panels(state.panels.clone()))),
            Request::Events => {
                self.answer(Ok(Answer::Done));
                self.say(&Message::Event(Event::State(Box::new((**state).clone()))));
                self.follows = Some(state.clone());
                return;
            }
        };
        self.is_waiting = calls.send(Call::Question(id, question)).is_ok();
    }

    /// Sends the events that lead to this state, if it wants any. A program that
    /// reads slowly gets fewer events, which lead to the same state.
    fn catch_up(&mut self, state: &Arc<State>) {
        let Some(known) = &self.follows else {
            return;
        };
        if Arc::ptr_eq(known, state) {
            return;
        }
        for event in known.changes(state) {
            self.say(&Message::Event(event));
        }
        self.follows = Some(state.clone());
    }

    fn answer(&mut self, answer: Result<Answer, String>) {
        self.say(&match answer {
            Ok(answer) => Message::Answer(answer),
            Err(reason) => Message::Error(reason),
        });
    }

    fn say(&mut self, message: &Message) {
        if self.is_deaf {
            return;
        }
        let start = self.output.len();
        match serde_json::to_writer(&mut self.output, message) {
            Ok(()) => self.output.push(b'\n'),
            Err(error) => {
                warn!(%error, "a message could not be written");
                self.output.truncate(start);
            }
        }
    }
}
