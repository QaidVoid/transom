use arbtest::arbitrary::Result;
use smithay::output::Subpixel;

use super::*;
use crate::{
    edid::Monitor,
    gl::Device,
    memory::{Fate, Memory},
};

fn offer(width: u16, refresh: u32) -> Offer {
    Offer {
        size: (width, 10),
        refresh,
        is_preferred: false,
        is_interlaced: false,
    }
}

fn head(connector: &str) -> Head {
    Head {
        connector: connector.into(),
        monitor: Monitor::default(),
        offers: vec![offer(40, 60), offer(40, 30), offer(20, 60), offer(10, 60)],
        size: (0, 0),
        subpixel: Subpixel::Unknown,
        is_virtual: false,
    }
}

/// Monitors at three connectors, and what they show.
struct Desk {
    backend: Backend,
    heads: Vec<Head>,
    shown: Vec<Shown>,
}

impl Desk {
    fn new() -> Self {
        let device = Device::software().expect("software GL is installed");
        let mut memory = Memory::new(&device).expect("software GL works");
        let heads = ["A", "B", "C"].map(head).to_vec();
        heads.iter().cloned().for_each(|head| memory.connect(head));
        Self {
            backend: Backend::Headless(Box::new(memory)),
            heads,
            shown: Vec::new(),
        }
    }

    fn memory(&mut self) -> &mut Memory {
        match &mut self.backend {
            Backend::Headless(memory) => memory,
            _ => unreachable!("the test uses simulated monitors"),
        }
    }

    fn switching(&mut self) -> Switching<'_> {
        let shown = self.shown.clone();
        Switching::new(&mut self.backend, &self.heads, &[], shown)
    }

    fn change(&mut self, wanted: &[(&str, usize)]) -> bool {
        let wanted = self.wanted(wanted);
        let (outcome, result) = self.switching().change(&wanted);
        self.shown = outcome.shown;
        result.is_ok()
    }

    fn follow(&mut self, wanted: &[(&str, usize)]) {
        let wanted = self.wanted(wanted);
        self.shown = self.switching().follow(&wanted).shown;
    }

    fn wanted(&self, wanted: &[(&str, usize)]) -> Vec<Lit> {
        let lit = |(connector, mode): &(&str, usize)| Lit {
            connector: (*connector).into(),
            monitor: Monitor::default(),
            mode: self.heads[0].offers[*mode],
            is_virtual: false,
        };
        wanted.iter().map(lit).collect()
    }

    /// The connectors that show something, with their modes.
    fn state(&self) -> Vec<(&str, usize)> {
        let mode = |lit: &Lit| {
            let mut offers = self.heads[0].offers.iter();
            offers.position(|offer| *offer == lit.mode)
        };
        let shown = self.shown.iter().map(|shown| &shown.lit);
        let mut state: Vec<_> = shown
            .map(|lit| (&*lit.connector, mode(lit).expect("the mode was offered")))
            .collect();
        state.sort_unstable();
        state
    }
}

#[test]
fn a_change_that_fails_halfway_goes_back() {
    let mut desk = Desk::new();
    assert!(desk.change(&[("A", 0)]));
    let output = desk.shown[0].output.clone();
    desk.memory().decide([Fate::Works, Fate::Fails]);
    assert!(!desk.change(&[("B", 2), ("C", 0)]));
    assert_eq!(desk.state(), [("A", 0)]);
    assert_eq!(desk.shown[0].output, output);
}

#[test]
fn a_monitor_that_does_not_go_back_gets_another_mode() {
    let mut desk = Desk::new();
    assert!(desk.change(&[("A", 0)]));
    desk.memory()
        .decide([Fate::Works, Fate::Fails, Fate::Fails, Fate::Fails]);
    assert!(!desk.change(&[("B", 2), ("C", 0)]));
    assert_eq!(desk.state(), [("A", 1)]);
}

#[test]
fn a_monitor_that_is_unplugged_during_a_change_does_not_stop_the_others() {
    let mut desk = Desk::new();
    assert!(desk.change(&[("A", 0), ("B", 0)]));
    desk.memory().decide([Fate::Unplugs("B".into())]);
    desk.follow(&[("A", 1), ("B", 1), ("C", 1)]);
    assert_eq!(desk.state(), [("A", 1), ("B", 0), ("C", 1)]);
}

#[test]
fn monitors_that_need_too_much_together_get_what_is_left() {
    let mut desk = Desk::new();
    desk.memory().limit(Some(40 * 10 * 60 + 20 * 10 * 60));
    desk.follow(&[("A", 0)]);
    desk.follow(&[("A", 0), ("B", 0)]);
    assert_eq!(desk.state(), [("A", 0), ("B", 1)]);
}

#[test]
fn a_monitor_makes_room_before_another_one_needs_it() {
    let mut desk = Desk::new();
    desk.memory().limit(Some(40 * 10 * 60 + 10 * 10 * 60));
    assert!(desk.change(&[("A", 0), ("B", 3)]));
    assert!(desk.change(&[("B", 0), ("A", 3)]));
    assert_eq!(desk.state(), [("A", 3), ("B", 0)]);
}

#[test]
fn a_change_that_fails_leaves_a_monitor_that_works() {
    arbtest::arbtest(|bytes| {
        let mut desk = Desk::new();
        desk.follow(&[("A", 0)]);
        let fates = (0..8).map(|_| {
            Ok(match bytes.int_in_range(0..=2)? {
                0 => Fate::Fails,
                _ => Fate::Works,
            })
        });
        let fates: Vec<_> = fates.collect::<Result<_>>()?;
        let failures = fates.iter().filter(|fate| **fate == Fate::Fails).count();
        desk.memory().decide(fates.clone());
        let is_done = desk.change(&[("B", 1), ("C", 0)]);
        if is_done {
            assert_eq!(desk.state(), [("B", 1), ("C", 0)]);
        } else if failures < TRIES + 2 {
            assert!(!desk.shown.is_empty(), "{fates:?}");
        }
        Ok(())
    })
    .budget_ms(2_000);
}
