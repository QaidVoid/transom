//! Lets the outputs follow the monitors that are connected and what the user
//! wants from them.

use std::time::Duration;

use smithay::{
    output::{Output, Scale},
    utils::Point,
};
use tracing::warn;
use transom_config::OutputChange;
use transom_core::{Input, OutputId, OutputIdentity, OutputRef};

use crate::{
    compositor::State,
    monitors::{self, Refusal, Shown, Wish},
    render,
    screen::Screen,
    switching::{Outcome, Switching},
};

impl State {
    /// Notes that monitors may have been connected or disconnected, or that
    /// they are not what they were.
    pub(crate) fn look_at_monitors(&mut self) {
        self.monitors.is_stale = true;
        self.recovery.doubt();
    }

    /// Uses the monitors that are connected in the way that the settings say,
    /// when something changed. Nothing happens while all of them sleep.
    ///
    /// Returns whether other monitors than before are not as the settings say.
    pub(crate) fn follow_monitors(&mut self, now: Duration) -> bool {
        self.monitors.elapse(now);
        if self.is_dark() || !self.monitors.is_stale {
            return false;
        }
        let Some(heads) = self.backend.heads() else {
            return false;
        };
        self.monitors.is_stale = false;
        self.has_news = true;
        let screens = &self.screens;
        let sleeps = |output: &Output| {
            let mut screens = screens.iter();
            screens.any(|screen| screen.is_dark && screen.output == *output)
        };
        self.monitors.connect(heads, sleeps);
        let wishes = self.monitors.wishes();
        let outcome = self.switch(&wishes, now, |switching, wanted| switching.follow(wanted));
        self.show_monitors(wishes, outcome, now);
        self.backend.mend();
        self.monitors.compare()
    }

    /// Changes an output by hand. When it may need less than before, the others
    /// can get what did not work for them until now.
    ///
    /// # Errors
    ///
    /// Fails when there is no such output, or when it cannot be like this.
    /// Everything is as before then.
    pub(crate) fn change_output(
        &mut self,
        output: &OutputRef,
        change: OutputChange,
        confirm: bool,
        now: Duration,
    ) -> Result<(), Refusal> {
        let live = self.windows.model.find_output(output).ok();
        let screen = live.and_then(|id| self.screens.iter().find(|screen| screen.id == id));
        let head = screen.and_then(|screen| self.monitors.head_of(&screen.output));
        let head = head.or_else(|| self.monitors.find(output));
        let head = head.ok_or(Refusal::NoSuchMonitor)?;
        self.change_outputs(&[(head, change)], confirm, now)
    }

    /// Changes several outputs by hand, all of them or none. Each is given by its
    /// place among the connected monitors.
    ///
    /// # Errors
    ///
    /// Fails when they cannot be like this. Everything is as before then.
    pub(crate) fn change_outputs(
        &mut self,
        changes: &[(usize, OutputChange)],
        confirm: bool,
        now: Duration,
    ) -> Result<(), Refusal> {
        let undo = self.monitors.change(changes, confirm, now)?;
        self.has_news = true;
        let wishes = self.monitors.wishes_for(changes);
        let mut result = Ok(());
        let outcome = self.switch(&wishes, now, |switching, wanted| {
            let (outcome, answer) = switching.change(wanted);
            result = answer;
            outcome
        });
        let mut changes = changes.iter().map(|(_, change)| change);
        if result.is_err() {
            self.monitors.undo(undo);
        } else if changes.any(|it| matches!(it, OutputChange::Mode(_) | OutputChange::Enabled(_))) {
            self.look_at_monitors();
        }
        self.show_monitors(self.monitors.wishes(), outcome, now);
        result
    }

    /// Finds out whether outputs can change like this, without doing it.
    ///
    /// # Errors
    ///
    /// Fails with the reason when they cannot.
    pub(crate) fn test_outputs(
        &mut self,
        changes: &[(usize, OutputChange)],
        now: Duration,
    ) -> Result<(), Refusal> {
        let undo = self.monitors.change(changes, false, now)?;
        let wishes = self.monitors.wishes_for(changes);
        self.monitors.undo(undo);
        let wanted = wishes.into_iter().map(|wish| wish.lit);
        let wanted: Vec<_> = wanted.filter(|lit| !lit.is_virtual).collect();
        match self.backend.test(&wanted) {
            true => Ok(()),
            false => Err(Refusal::Driver),
        }
    }

    /// Lets the monitors show something again when all of them slept, because the
    /// user did something. Returns whether they did.
    pub(crate) fn wake_monitors(&mut self, now: Duration) -> bool {
        if !self.is_dark() {
            return false;
        }
        self.idle.note(now);
        self.light(|_| true);
        true
    }

    /// Lets the graphics card do what is wanted. It has nothing to do with virtual
    /// outputs, which are not in the outcome.
    fn switch(
        &mut self,
        wishes: &[Wish],
        now: Duration,
        apply: impl FnOnce(Switching<'_>, &[monitors::Lit]) -> Outcome,
    ) -> Outcome {
        let wanted = wishes.iter().map(|wish| &wish.lit);
        let wanted: Vec<_> = wanted.filter(|lit| !lit.is_virtual).cloned().collect();
        let shown = self.monitors.shown.iter();
        let shown: Vec<_> = shown.filter(|it| !it.lit.is_virtual).cloned().collect();
        let is_same = wanted.len() == shown.len()
            && wanted
                .iter()
                .all(|lit| shown.iter().any(|shown| shown.lit == *lit));
        if is_same {
            return Outcome {
                shown,
                touched: Vec::new(),
            };
        }
        let (backend, heads, pictures) = self.stage(now);
        apply(Switching::new(backend, heads, &pictures, shown), &wanted)
    }

    /// Tells the model and the clients about the monitors that show something
    /// now, and about the virtual outputs that are wanted.
    pub(crate) fn show_monitors(&mut self, mut wishes: Vec<Wish>, outcome: Outcome, now: Duration) {
        let Outcome { mut shown, touched } = outcome;
        shown.extend(self.monitors.virtual_outputs(&wishes));
        let pointer = self.pointer_place();
        let mode = |wish: &Wish| shown.iter().find(|shown| shown.lit.is(&wish.lit));
        wishes.retain_mut(|wish| {
            let found = mode(wish);
            wish.lit.mode = found.map_or(wish.lit.mode, |shown| shown.lit.mode);
            found.is_some()
        });
        let before = std::mem::replace(&mut self.monitors.shown, shown);
        let is_shown = |output: &Output| {
            let mut shown = self.monitors.shown.iter();
            shown.any(|shown| shown.output == *output)
        };
        let gone = before.iter().filter(|shown| !is_shown(&shown.output));
        let gone: Vec<_> = gone.filter_map(|shown| self.id_of(&shown.output)).collect();
        for id in gone {
            self.remove_output(id, now);
        }
        self.arrangements.is_stale = true;
        let mut is_changed = false;
        let is_other = |screen: &&Screen| {
            let mut shown = self.monitors.shown.iter();
            !shown.any(|shown| shown.output == screen.output)
        };
        let taken = self.screens.iter().filter(is_other).map(|screen| {
            let area = render::area(&screen.output);
            area.left() + area.width()
        });
        let places = monitors::places(&wishes, taken.max());
        for (wish, place) in wishes.iter().zip(places) {
            let mut shown = self.monitors.shown.iter();
            let Some(Shown { output, .. }) = shown.find(|shown| shown.lit.is(&wish.lit)) else {
                continue;
            };
            let output = output.clone();
            let mode = wish.lit.mode.into();
            let transform = wish.transform();
            let is_same = output.current_mode() == Some(mode)
                && output.current_transform() == transform
                && output.current_scale().fractional_scale().to_bits() == wish.scale.to_bits()
                && output.current_location() == place;
            if !is_same {
                let scale = Scale::Fractional(wish.scale);
                let old = output.current_mode().filter(|_| wish.lit.is_virtual);
                output.change_current_state(Some(mode), Some(transform), Some(scale), Some(place));
                if let Some(old) = old.filter(|old| *old != mode) {
                    output.set_preferred(mode);
                    output.delete_mode(old);
                }
            }
            is_changed |= !is_same;
            match self.id_of(&output) {
                Some(id) => {
                    let transform = self.backend.transform();
                    let mut screens = self.screens.iter_mut();
                    let screen = screens.find(|screen| screen.id == id);
                    let screen = screen.expect("an output with an id has a screen");
                    if !is_same {
                        screen.fit(transform);
                    }
                    if touched.contains(&output) {
                        screen.light();
                    }
                    self.windows.tell(Input::OutputRenamed {
                        output: id,
                        other_names: wish.names.others.clone(),
                    });
                }
                None => {
                    let identity = wish.names.identity.clone();
                    output.user_data().insert_if_missing(|| identity);
                    is_changed = true;
                    let is_virtual = wish.lit.is_virtual;
                    let names = wish.names.clone();
                    if self.show_output(output, names, is_virtual).is_none() {
                        warn!(
                            output = wish.lit.connector,
                            "there is such an output already"
                        );
                    }
                }
            }
        }
        if is_changed {
            self.layers.disturb();
            self.return_pointer(pointer);
        }
    }

    fn id_of(&self, output: &Output) -> Option<OutputId> {
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| screen.output == *output)?;
        Some(screen.id)
    }

    /// The output below the pointer, and where on it that is, from `(0, 0)` to
    /// `(1, 1)`.
    fn pointer_place(&self) -> Option<(OutputId, (f64, f64))> {
        let location = self.cursor.location()?;
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| screen.bounds().contains(location))?;
        let bounds = screen.bounds();
        let at = location - bounds.loc;
        Some((screen.id, (at.x / bounds.size.w, at.y / bounds.size.h)))
    }

    /// Lets the pointer stay where it is on its output, wherever that is now.
    fn return_pointer(&mut self, place: Option<(OutputId, (f64, f64))>) {
        if let Some((id, (x, y))) = place
            && let Some(screen) = self.screens.iter().find(|screen| screen.id == id)
        {
            let bounds = screen.bounds();
            let at = Point::from((bounds.size.w * x, bounds.size.h * y));
            self.cursor.move_to(bounds.loc + at);
        }
        self.keep_pointer();
    }
}

/// The names of an output that nobody unplugs.
pub(crate) fn plain_names(output: &Output) -> monitors::Names {
    monitors::Names {
        identity: OutputIdentity(output.name()),
        others: Vec::new(),
    }
}
