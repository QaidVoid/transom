//! Deals with the questions of other programs.

use std::{
    io,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use calloop::channel::{Channel, Sender, channel};
use transom_config::{Config, Invalid};

use transom_ipc::{Answer, State};

use crate::{
    bell::Bell,
    compositor::Compositor,
    server::{Call, ConnectionId, Question, Server},
};

/// Deals with the questions of other programs, and tells them what changes.
///
/// Every request that is more than reading the state goes through
/// [`take`](Self::take).
#[derive(Debug)]
pub(crate) struct Office {
    server: Option<Server>,
    /// Lets the configuration be read again.
    bell: Bell,
    /// Reads the configuration, until that is not possible any more.
    reader: JoinHandle<()>,
    has_audience: bool,
    /// What the programs know.
    state: Option<Arc<State>>,
    /// The answers that are given after the changes that belong to them.
    answers: Vec<(ConnectionId, Result<Answer, String>)>,
    /// Those who wait until the configuration was read.
    waiting: Vec<ConnectionId>,
    /// Those who wait until the user picks a window.
    picking: Vec<ConnectionId>,
    /// Reads the configurations that somebody wants to try, one after the other.
    drafts: mpsc::Sender<(ConnectionId, PathBuf)>,
}

/// A configuration that somebody wants to try.
#[derive(Debug)]
pub(crate) struct Draft {
    from: ConnectionId,
    config: Result<Box<Config>, Invalid>,
}

impl Office {
    /// `reader` is the thread that reads the configuration when the bell rings.
    /// Give every draft from the channel to [`compare`](Self::compare).
    pub(crate) fn new(
        server: Option<Server>,
        bell: Bell,
        reader: JoinHandle<()>,
    ) -> io::Result<(Self, Channel<Draft>)> {
        let (drafts, paths) = mpsc::channel();
        let (sender, results) = channel();
        thread::Builder::new()
            .name("drafts".into())
            .spawn(move || read_drafts(&paths, &sender))?;
        let office = Self {
            drafts,
            server,
            bell,
            reader,
            has_audience: false,
            state: None,
            answers: Vec::new(),
            waiting: Vec::new(),
            picking: Vec::new(),
        };
        Ok((office, results))
    }

    /// Does what a program asks for.
    pub(crate) fn take(&mut self, call: Call, compositor: &mut Compositor, now: Duration) {
        let (id, question) = match call {
            Call::Audience(has_audience) => {
                self.has_audience = has_audience;
                self.state = None;
                return;
            }
            Call::Left(id) => {
                let was_picking = !self.picking.is_empty();
                self.picking.retain(|it| *it != id);
                if was_picking && self.picking.is_empty() {
                    compositor.cancel_pick(now);
                }
                return;
            }
            Call::Question(id, question) => (id, question),
        };
        let answer = match question {
            Question::Binds => Ok(Answer::Binds(compositor.list_binds())),
            Question::Counters => Ok(Answer::Counters(compositor.counters())),
            Question::Do { action, window } => compositor
                .act_for_program(action, window, now)
                .map(|()| Answer::Done),
            Question::Preview(path) => match self.drafts.send((id, path)) {
                Ok(()) => return,
                Err(_) => Err("no other configuration can be read".into()),
            },
            Question::PickWindow => match compositor.start_pick(now) {
                Ok(()) => {
                    self.picking.push(id);
                    return;
                }
                Err(reason) => Err(reason),
            },
            Question::Reload if self.reader.is_finished() => {
                Err("the configuration cannot be read again".into())
            }
            Question::Reload => {
                self.waiting.push(id);
                self.bell.ring();
                return;
            }
        };
        self.answers.push((id, answer));
    }

    /// Notes what became of the configuration that was read.
    pub(crate) fn has_read(&mut self, result: &Result<(), String>) {
        let waiting = self.waiting.drain(..);
        let answer = result.clone().map(|()| Answer::Done);
        self.answers.extend(waiting.map(|id| (id, answer.clone())));
    }

    /// Says what a configuration would change.
    pub(crate) fn compare(&mut self, draft: Draft, compositor: &Compositor) {
        let answer = match draft.config {
            Ok(config) => Ok(Answer::Preview(compositor.preview(&config))),
            Err(error) => Err(error.to_string()),
        };
        self.answers.push((draft.from, answer));
    }

    /// Tells the programs what changed, and then gives the answers.
    pub(crate) fn publish(&mut self, compositor: &mut Compositor) {
        let Some(server) = &self.server else {
            return;
        };
        if self.has_audience
            && let Some(state) = compositor.news(self.state.as_deref())
        {
            let state = Arc::new(state);
            self.state = Some(state.clone());
            server.publish(state);
        }
        if let Some(window) = compositor.take_pick() {
            let window = window.ok_or("no window was picked");
            let answer = window.map(|window| Answer::Window(Box::new(window)));
            let answer = answer.map_err(str::to_owned);
            let picking = self.picking.drain(..);
            self.answers.extend(picking.map(|id| (id, answer.clone())));
        }
        for (id, answer) in self.answers.drain(..) {
            server.reply(id, answer);
        }
    }
}

fn read_drafts(paths: &mpsc::Receiver<(ConnectionId, PathBuf)>, results: &Sender<Draft>) {
    for (from, path) in paths {
        let config = transom_config::load(&path).map(Box::new);
        if results.send(Draft { from, config }).is_err() {
            return;
        }
    }
}
