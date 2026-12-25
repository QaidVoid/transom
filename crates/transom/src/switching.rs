//! Turns monitors on and off and gives them other modes, all of them together.

use smithay::output::Output;
use tracing::{debug, info, warn};

use crate::{
    backend::Backend,
    modes::Offer,
    monitors::{Head, Lit, Refusal, Shown},
    render::Element,
};

/// How often a monitor may fail that the graphics card should be able to drive.
/// It is probably gone then.
const TRIES: usize = 3;

/// What every output shows, from the topmost element to the lowest.
pub(crate) type Pictures<'a> = [OutputPicture<'a>];

/// What one output shows.
pub(crate) type OutputPicture<'a> = (Output, Vec<Element<'a>>);

/// What a change led to.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// The monitors that show something now.
    pub(crate) shown: Vec<Shown>,
    /// The outputs that lost what they showed.
    pub(crate) touched: Vec<Output>,
}

/// A change of the monitors that is going on.
pub(crate) struct Switching<'a> {
    backend: &'a mut Backend,
    heads: &'a [Head],
    /// The outputs may have to be drawn again while others change.
    pictures: &'a Pictures<'a>,
    before: Vec<Shown>,
    shown: Vec<Shown>,
    touched: Vec<Output>,
}

impl<'a> Switching<'a> {
    /// Starts with the monitors that are `shown` at present.
    pub(crate) fn new(
        backend: &'a mut Backend,
        heads: &'a [Head],
        pictures: &'a Pictures<'a>,
        shown: Vec<Shown>,
    ) -> Self {
        Self {
            backend,
            heads,
            pictures,
            before: shown.clone(),
            shown,
            touched: Vec::new(),
        }
    }

    fn finish(self) -> Outcome {
        Outcome {
            shown: self.shown,
            touched: self.touched,
        }
    }

    /// Lets exactly these monitors show something. When that is not possible,
    /// they are as before afterwards, or as close to that as possible.
    pub(crate) fn change(mut self, wanted: &[Lit]) -> (Outcome, Result<(), Refusal>) {
        if !self.backend.test(wanted) {
            return (self.finish(), Err(Refusal::Driver));
        }
        if self.reach(wanted) {
            return (self.finish(), Ok(()));
        }
        warn!("the monitors could not be changed, so they go back");
        let before: Vec<_> = self.before.iter().map(|shown| shown.lit.clone()).collect();
        if !(self.backend.test(&before) && self.reach(&before)) {
            self.rescue(&before);
        }
        (self.finish(), Err(Refusal::Driver))
    }

    /// Lets these monitors show something, as far as that is possible.
    pub(crate) fn follow(mut self, wanted: &[Lit]) -> Outcome {
        if !(self.backend.test(wanted) && self.reach(wanted)) {
            self.rescue(wanted);
        }
        self.finish()
    }

    /// Does one step after the other until exactly these monitors show
    /// something. Returns false after the first step that fails.
    ///
    /// Steps that make the graphics card work less come first.
    fn reach(&mut self, wanted: &[Lit]) -> bool {
        self.turn_off_others(wanted);
        let mut steps: Vec<_> = wanted.iter().map(|lit| (self.gain(lit), lit)).collect();
        steps.sort_by_key(|(gain, _)| *gain);
        steps.into_iter().all(|(_, lit)| self.step(lit))
    }

    /// How many pixels a monitor needs in a second beyond what it has.
    fn gain(&self, lit: &Lit) -> i64 {
        let mut shown = self.shown.iter();
        let present = shown.find(|shown| shown.lit.is(lit));
        lit.mode.rate() - present.map_or(0, |shown| shown.lit.mode.rate())
    }

    fn turn_off_others(&mut self, wanted: &[Lit]) {
        let is_other = |shown: &mut Shown| !wanted.iter().any(|lit| lit.is(&shown.lit));
        for shown in self.shown.extract_if(.., is_other) {
            info!(output = shown.output.name(), "turned off a monitor");
            self.backend.turn_off(&shown.output, self.pictures);
        }
    }

    /// Turns one monitor on, or gives it another mode. Returns whether it shows
    /// something in this mode now.
    fn step(&mut self, lit: &Lit) -> bool {
        let name = &lit.connector;
        let (size, refresh) = (lit.mode.size, lit.mode.refresh);
        if let Some(shown) = self.shown.iter_mut().find(|shown| shown.lit.is(lit)) {
            if shown.lit.mode == lit.mode {
                return true;
            }
            let is_done = self.backend.set_mode(&shown.output, lit, self.pictures);
            if is_done {
                info!(
                    output = name,
                    ?size,
                    refresh,
                    "changed the mode of a monitor"
                );
                shown.lit.mode = lit.mode;
                self.touched.push(shown.output.clone());
            }
            return is_done;
        }
        let mut heads = self.heads.iter();
        let Some(head) = heads.find(|head| head.is(&lit.connector, &lit.monitor)) else {
            return false;
        };
        let mut before = self.before.iter();
        let output = match before.find(|shown| shown.lit.is(lit)) {
            Some(shown) => {
                let mode = Some(lit.mode.into());
                shown.output.change_current_state(mode, None, None, None);
                shown.output.clone()
            }
            None => head.output(lit.mode),
        };
        if !self.backend.turn_on(&output, lit, self.pictures) {
            return false;
        }
        info!(output = name, ?size, refresh, monitor = ?lit.monitor, "turned on a monitor");
        self.touched.push(output.clone());
        self.shown.push(Shown {
            lit: lit.clone(),
            output,
        });
        true
    }

    /// Turns on as many of these monitors as possible, one after the other, in
    /// any mode that works. Those that show something already come first.
    fn rescue(&mut self, wanted: &[Lit]) {
        debug!("trying one monitor after the other");
        self.turn_off_others(wanted);
        let is_on = |lit: &Lit| self.shown.iter().any(|shown| shown.lit.is(lit));
        let (present, new): (Vec<_>, Vec<_>) = wanted.iter().partition(|lit| is_on(lit));
        for wish in present {
            self.try_mode(wish, wish.mode);
        }
        for wish in new {
            let modes = self.modes(wish);
            let mut tries = 0;
            let works = |mode: Offer| {
                if tries == TRIES {
                    return false;
                }
                let result = self.try_mode(wish, mode);
                tries += usize::from(result == Some(false));
                result == Some(true)
            };
            if !modes.into_iter().any(works) {
                let name = &wish.connector;
                warn!(output = name, "a monitor could not be turned on");
            }
        }
    }

    /// Gives a monitor a mode next to those that show something. Returns whether
    /// that worked, or nothing when the graphics card refused it at once.
    fn try_mode(&mut self, wish: &Lit, mode: Offer) -> Option<bool> {
        let lit = Lit {
            mode,
            ..wish.clone()
        };
        let others = self.shown.iter().filter(|shown| !shown.lit.is(&lit));
        let mut together: Vec<_> = others.map(|shown| shown.lit.clone()).collect();
        together.push(lit.clone());
        self.backend.test(&together).then(|| self.step(&lit))
    }

    /// The wanted mode of a monitor, and all others that need no more, the best
    /// one first.
    fn modes(&self, wish: &Lit) -> Vec<Offer> {
        let mut heads = self.heads.iter();
        let head = heads.find(|head| head.is(&wish.connector, &wish.monitor));
        let offers = head.into_iter().flat_map(|head| &head.offers).copied();
        let mut others: Vec<_> = offers
            .filter(|offer| !offer.is_interlaced && *offer != wish.mode)
            .filter(|offer| offer.rate() <= wish.mode.rate())
            .collect();
        others.sort_by_key(|offer| std::cmp::Reverse(offer.rate()));
        others.insert(0, wish.mode);
        others
    }
}

#[cfg(test)]
#[path = "switching_tests.rs"]
mod tests;
