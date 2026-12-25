//! Changes of the layout that become visible in one picture.
//!
//! A change asks some windows for another size. What the outputs show stays as
//! it was until all of these windows have drawn themselves again, or until
//! they had enough time for it. The commit of a window that is ready earlier
//! is held back, so its old picture stays valid without a copy.

use std::{collections::VecDeque, time::Duration};

use smithay::{utils::Serial, wayland::compositor::Barrier};
use transom_core::WindowId;

use crate::scene::Scene;

/// How long the windows have to draw themselves again.
const LIMIT: Duration = Duration::from_millis(150);

/// The changes that are not visible yet, from the oldest to the newest.
#[derive(Debug, Default)]
pub(crate) struct Transactions {
    queue: VecDeque<Transaction>,
    /// Whether a window that a waiting scene shows is gone. Nothing is shown
    /// until [`add`](Self::add) brings a scene without it.
    is_outdated: bool,
}

#[derive(Debug)]
struct Transaction {
    scene: Scene,
    until: Duration,
    waits: Vec<Wait>,
    /// These hold the commits of the windows that are ready.
    barriers: Vec<Barrier>,
}

/// A window that has to draw itself again.
#[derive(Debug)]
struct Wait {
    window: WindowId,
    /// The configure that it has to answer.
    serial: Serial,
    /// The first configure whose size must not be seen earlier.
    since: Serial,
    /// Whether one of its commits is held back.
    is_held: bool,
    /// Once it has answered, these tell whether its picture can be shown.
    answer: Option<Vec<Barrier>>,
}

impl Wait {
    fn is_over(&self) -> bool {
        let answer = self.answer.as_ref();
        answer.is_some_and(|answer| answer.iter().all(Barrier::is_signaled))
    }

    fn is_answered_by(&self, window: WindowId, serial: Serial) -> bool {
        self.window == window && self.answer.is_none() && self.serial <= serial
    }
}

impl Transactions {
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Shows a scene once all windows are ready for it. `missing` are those
    /// that have not drawn themselves for it yet, with the configures that
    /// they have to answer. Returns the scene when it can be shown at once.
    pub(crate) fn add(
        &mut self,
        scene: Scene,
        missing: impl Iterator<Item = (WindowId, Serial)>,
        now: Duration,
    ) -> Option<Scene> {
        let is_known = |window, serial| {
            let mut known = self.queue.iter().flat_map(|it| &it.waits);
            known.any(|wait| wait.window == window && wait.serial == serial)
        };
        let waits: Vec<_> = missing
            .filter(|(window, serial)| !is_known(*window, *serial))
            .map(|(window, serial)| Wait {
                window,
                serial,
                since: serial,
                is_held: false,
                answer: None,
            })
            .collect();
        let is_outdated = std::mem::take(&mut self.is_outdated);
        if waits.is_empty() {
            let Some(last) = self.queue.back_mut() else {
                return Some(scene);
            };
            last.scene = scene;
            return None;
        }
        self.queue.push_back(Transaction {
            scene,
            until: now + LIMIT,
            waits,
            barriers: vec![Barrier::new(false)],
        });
        if is_outdated {
            self.merge(0, self.queue.len() - 1);
        }
        None
    }

    /// Notes a commit of a window. `serial` is the last configure that the
    /// client acknowledged, and `conditions` tell when the content can be shown.
    /// Returns what holds the commit back, if anything does.
    pub(crate) fn answer(
        &mut self,
        window: WindowId,
        serial: Option<Serial>,
        conditions: &[Barrier],
    ) -> Option<Barrier> {
        let is_answered = |transaction: &Transaction| {
            let mut waits = transaction.waits.iter();
            serial.is_some_and(|serial| waits.any(|wait| wait.is_answered_by(window, serial)))
        };
        let first = self.queue.iter().position(is_answered);
        let last = self.queue.iter().rposition(is_answered);
        if let (Some(first), Some(last)) = (first, last) {
            self.merge(first, last);
            let mut waits = self.queue[first].waits.iter_mut();
            if let Some(wait) = waits.find(|wait| wait.window == window) {
                wait.answer = Some(conditions.to_vec());
            }
        }
        let held = self.queue.iter_mut().rev().find_map(|transaction| {
            let mut waits = transaction.waits.iter_mut();
            let wait = waits.find(|wait| wait.window == window)?;
            wait.is_held |= serial.is_some_and(|serial| wait.since <= serial);
            wait.is_held.then_some(&transaction.barriers)
        });
        held?.last().cloned()
    }

    /// What holds back everything that must not be seen before the newest
    /// change.
    pub(crate) fn last(&self) -> Option<Barrier> {
        self.queue.back()?.barriers.last().cloned()
    }

    /// Stops waiting for a window that is gone.
    pub(crate) fn forget(&mut self, window: WindowId) {
        for transaction in &mut self.queue {
            transaction.waits.retain(|wait| wait.window != window);
        }
        if let Some(last) = self.queue.len().checked_sub(1) {
            self.merge(0, last);
            self.is_outdated = true;
        }
    }

    /// Makes one change of several, because a client answered only the last
    /// of them. The oldest one decides how much time is left.
    fn merge(&mut self, first: usize, last: usize) {
        let mut merged: Option<Transaction> = None;
        for next in self.queue.drain(first..=last) {
            merged = Some(match merged {
                None => next,
                Some(mut merged) => {
                    for mut wait in next.waits {
                        let mut earlier = merged.waits.iter();
                        let earlier = earlier.position(|it| it.window == wait.window);
                        if let Some(earlier) = earlier {
                            let earlier = merged.waits.swap_remove(earlier);
                            wait.since = earlier.since;
                            wait.is_held |= earlier.is_held;
                        }
                        merged.waits.push(wait);
                    }
                    merged.barriers.extend(next.barriers);
                    merged.scene = next.scene;
                    merged
                }
            });
        }
        if let Some(merged) = merged {
            self.queue.insert(first, merged);
        }
    }

    /// Takes the oldest change when all its windows are ready or its time is
    /// over. The commits that it held can go on. Returns its scene and the
    /// windows that were too late.
    pub(crate) fn finish(&mut self, now: Duration) -> Option<(Scene, Vec<WindowId>)> {
        let oldest = self.queue.front()?;
        let is_over = oldest.until <= now || oldest.waits.iter().all(Wait::is_over);
        if self.is_outdated || !is_over {
            return None;
        }
        let done = self.queue.pop_front()?;
        done.barriers.iter().for_each(Barrier::signal);
        let late = done.waits.iter().filter(|wait| !wait.is_over());
        let late = late.map(|wait| wait.window).collect();
        Some((done.scene, late))
    }

    /// The time at which the oldest change becomes visible even if a window is
    /// not ready.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.queue.front().map(|transaction| transaction.until)
    }
}
