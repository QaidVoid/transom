//! Deals with the questions of other programs.

use std::{sync::Arc, thread::JoinHandle, time::Duration};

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
}

impl Office {
    /// `reader` is the thread that reads the configuration when the bell rings.
    pub(crate) fn new(server: Option<Server>, bell: Bell, reader: JoinHandle<()>) -> Self {
        Self {
            server,
            bell,
            reader,
            has_audience: false,
            state: None,
            answers: Vec::new(),
            waiting: Vec::new(),
        }
    }

    /// Does what a program asks for.
    pub(crate) fn take(&mut self, call: Call, compositor: &mut Compositor, now: Duration) {
        let (id, question) = match call {
            Call::Audience(has_audience) => {
                self.has_audience = has_audience;
                self.state = None;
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
        for (id, answer) in self.answers.drain(..) {
            server.reply(id, answer);
        }
    }
}
