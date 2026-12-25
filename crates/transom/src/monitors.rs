//! Decides which monitors are on, what they show, and where they stand.

use std::{collections::BTreeMap, time::Duration};

use smithay::{
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    utils::{Logical, Physical, Point, Size, Transform},
};
use tracing::{info, warn};
use transom_config::{OutputChange, OutputMode, OutputSettings, Turn};
use transom_core::{OutputIdentity, OutputRef};

use crate::{
    edid::Monitor,
    modes::{self, Offer},
};

/// How long a change waits for somebody who says that it is good.
const TRIAL: Duration = Duration::from_secs(15);

/// What a virtual output shows when nothing else is wanted.
const USUAL_MODE: OutputMode = OutputMode {
    width: 1920,
    height: 1080,
    refresh: None,
};

/// The finest step of a scale. Programs learn about scales in this unit.
const SCALE_STEPS: f64 = 120.0;

/// A monitor that is connected, or an output that stands for none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Head {
    /// The name of the connector, such as `DP-1`.
    pub(crate) connector: String,
    pub(crate) monitor: Monitor,
    /// What it can show.
    pub(crate) offers: Vec<Offer>,
    /// The width and height in millimeters, or zeros.
    pub(crate) size: (i32, i32),
    pub(crate) subpixel: Subpixel,
    /// Whether there is no monitor, so only programs can see what it shows.
    pub(crate) is_virtual: bool,
}

/// A monitor that shows something, or should.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lit {
    pub(crate) connector: String,
    pub(crate) monitor: Monitor,
    pub(crate) mode: Offer,
    pub(crate) is_virtual: bool,
}

/// A monitor that shows something, and the output that stands for it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shown {
    pub(crate) lit: Lit,
    pub(crate) output: Output,
}

/// How a monitor should be.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wish {
    pub(crate) lit: Lit,
    pub(crate) scale: f64,
    pub(crate) turn: Turn,
    pub(crate) position: Option<(i32, i32)>,
    pub(crate) names: Names,
}

/// What an output is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Names {
    /// What it is recognized by when it returns.
    pub(crate) identity: OutputIdentity,
    pub(crate) others: Vec<OutputIdentity>,
}

/// The settings that the user gave a monitor by hand.
#[derive(Debug, Clone, PartialEq)]
struct ByHand {
    connector: String,
    monitor: Monitor,
    settings: OutputSettings,
}

/// A change that goes away again unless somebody keeps it.
#[derive(Debug, Clone)]
struct Trial {
    until: Duration,
    before: Vec<ByHand>,
}

/// A monitor that is not as the settings say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) connector: String,
    pub(crate) reason: Refusal,
    /// What it shows, unless it is off.
    pub(crate) instead: Option<Offer>,
}

/// The monitors, and what is wanted from them. Virtual outputs are among them,
/// after the real ones.
#[derive(Debug, Default)]
pub(crate) struct Monitors {
    settings: BTreeMap<String, OutputSettings>,
    /// The virtual outputs that the settings do not mention.
    created: Vec<(String, OutputSettings)>,
    heads: Vec<Head>,
    pub(crate) shown: Vec<Shown>,
    by_hand: Vec<ByHand>,
    trial: Option<Trial>,
    /// Those that are not as the settings say.
    pub(crate) refused: Vec<Refused>,
    /// Whether the user turned off the last monitor by hand, and nothing was
    /// connected or disconnected since.
    is_empty: bool,
    /// Whether something may have been connected or disconnected.
    pub(crate) is_stale: bool,
    /// Whether a monitor that sleeps may be gone.
    pub(crate) is_doubtful: bool,
}

/// The reasons why the monitors stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Refusal {
    /// There is no such monitor.
    #[error("no such monitor is connected")]
    NoSuchMonitor,
    /// The monitor cannot show pictures like this.
    #[error("the monitor does not offer this mode")]
    NoSuchMode,
    /// No monitor can be like this.
    #[error("no monitor can be like this")]
    Impossible,
    /// The graphics card cannot do this.
    #[error("the graphics card cannot do this")]
    Driver,
    /// Another output has this name, or no output can have it.
    #[error("an output cannot get this name")]
    BadName,
    /// The output comes from the configuration.
    #[error("the configuration has this output, so it can only be turned off")]
    Configured,
}

impl Head {
    /// Whether this is the monitor that is meant.
    pub(crate) fn is(&self, connector: &str, monitor: &Monitor) -> bool {
        self.connector == connector && self.monitor == *monitor
    }

    /// What the monitor says about itself, when that tells it apart.
    fn data(&self) -> Option<String> {
        let Monitor {
            make,
            model,
            serial,
        } = &self.monitor;
        let serial = serial.as_ref()?;
        let known = [make, model].into_iter().flatten().chain([serial]);
        Some(known.map(String::as_str).collect::<Vec<_>>().join(" "))
    }

    /// An output that stands for this monitor in a mode.
    pub(crate) fn output(&self, mode: Offer) -> Output {
        let unknown = |text: &Option<String>| text.clone().unwrap_or_else(|| "Unknown".to_owned());
        let output = Output::new(
            self.connector.clone(),
            PhysicalProperties {
                size: self.size.into(),
                subpixel: self.subpixel,
                make: unknown(&self.monitor.make),
                model: unknown(&self.monitor.model),
                serial_number: unknown(&self.monitor.serial),
            },
        );
        for offer in &self.offers {
            output.add_mode((*offer).into());
        }
        if let Some(best) = modes::best(&self.offers) {
            output.set_preferred(self.offers[best].into());
        }
        let normal = (Some(Transform::Normal), Some(Scale::Fractional(1.0)));
        output.change_current_state(Some(mode.into()), normal.0, normal.1, None);
        output
    }
}

impl From<Offer> for Mode {
    fn from(offer: Offer) -> Self {
        Self {
            size: (i32::from(offer.size.0), i32::from(offer.size.1)).into(),
            refresh: i32::try_from(offer.refresh).unwrap_or(i32::MAX),
        }
    }
}

impl Lit {
    pub(crate) fn is(&self, other: &Self) -> bool {
        self.connector == other.connector && self.monitor == other.monitor
    }
}

impl Wish {
    /// How the picture is turned to compensate for the way in which the monitor
    /// is mounted.
    pub(crate) fn transform(&self) -> Transform {
        match self.turn {
            Turn::Upright => Transform::Normal,
            Turn::Left => Transform::_90,
            Turn::Around => Transform::_180,
            Turn::Right => Transform::_270,
        }
    }

    /// The width and height in logical pixels.
    fn size(&self) -> Size<i32, Logical> {
        let size: Size<i32, Physical> = Mode::from(self.lit.mode).size;
        let size = self.transform().transform_size(size);
        size.to_f64().to_logical(self.scale).to_i32_round()
    }
}

impl Monitors {
    /// Uses other settings. What the user changed by hand stays, unless the
    /// settings are different now.
    pub(crate) fn configure(&mut self, settings: &BTreeMap<String, OutputSettings>) {
        if self.settings != *settings {
            self.settings.clone_from(settings);
            let is_created = |it: &ByHand| {
                let mut created = self.created.iter();
                created.any(|(name, _)| *name == it.connector)
            };
            self.by_hand.retain(is_created);
            self.trial = None;
            self.is_stale = true;
        }
    }

    /// The monitors that are connected.
    pub(crate) fn heads(&self) -> &[Head] {
        &self.heads
    }

    /// The time at which a change goes away again.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.trial.as_ref().map(|trial| trial.until)
    }

    /// Takes a change back when nobody kept it in time.
    pub(crate) fn elapse(&mut self, now: Duration) {
        if self.deadline().is_some_and(|until| until <= now) {
            info!("nobody kept the change of the monitors, so it is undone");
            self.restore();
        }
    }

    /// Keeps the change that is on trial.
    pub(crate) fn keep(&mut self) {
        self.trial = None;
    }

    /// Takes the change back that is on trial.
    pub(crate) fn restore(&mut self) {
        if let Some(trial) = self.trial.take() {
            self.by_hand = trial.before;
            self.is_empty = false;
            self.is_stale = true;
        }
    }

    /// Changes the settings of monitors by hand, each given by its place among
    /// those that are connected. Returns what makes the changes undone, for the
    /// case that the graphics card refuses them.
    pub(crate) fn change(
        &mut self,
        changes: &[(usize, OutputChange)],
        confirm: bool,
        now: Duration,
    ) -> Result<Undo, Refusal> {
        let mut changed: Vec<ByHand> = Vec::new();
        for (head, change) in changes {
            let head = self.heads.get(*head).ok_or(Refusal::NoSuchMonitor)?;
            if let OutputChange::Mode(mode) = change
                && !head.is_virtual
                && modes::wanted(&head.offers, *mode).is_none()
            {
                return Err(Refusal::NoSuchMode);
            }
            let is_same = |it: &ByHand| head.is(&it.connector, &it.monitor);
            if let Some(known) = changed.iter_mut().find(|it| is_same(it)) {
                change.apply(&mut known.settings);
                continue;
            }
            let mut settings = self.settings_of(head).cloned().unwrap_or_default();
            settings.enabled = self.shown_by(head).is_some();
            change.apply(&mut settings);
            changed.push(ByHand {
                connector: head.connector.clone(),
                monitor: head.monitor.clone(),
                settings,
            });
        }
        let undo = Undo {
            by_hand: self.by_hand.clone(),
            trial: self.trial.clone(),
            is_empty: self.is_empty,
        };
        self.by_hand.retain(|old| {
            let mut changed = changed.iter();
            !changed.any(|new| new.connector == old.connector && new.monitor == old.monitor)
        });
        self.by_hand.extend(changed);
        self.is_empty = self.are_all_off();
        if confirm || self.is_empty {
            let before = self.trial.take().map(|trial| trial.before);
            self.trial = Some(Trial {
                until: now + TRIAL,
                before: before.unwrap_or_else(|| undo.by_hand.clone()),
            });
        }
        Ok(undo)
    }

    /// Forgets a change that was refused.
    pub(crate) fn undo(&mut self, undo: Undo) {
        self.by_hand = undo.by_hand;
        self.trial = undo.trial;
        self.is_empty = undo.is_empty;
    }

    /// Creates a virtual output. Another one that was removed and had this name
    /// has no influence on it.
    pub(crate) fn create(
        &mut self,
        name: &str,
        mode: OutputMode,
        scale: f64,
    ) -> Result<(), Refusal> {
        let is_taken = self.heads.iter().any(|head| head.connector == *name)
            || self.settings.contains_key(name);
        if is_taken || !is_usable(name) {
            return Err(Refusal::BadName);
        }
        let trial = self.trial.iter_mut().map(|trial| &mut trial.before);
        for by_hand in trial.chain([&mut self.by_hand]) {
            by_hand.retain(|it| it.connector != *name);
        }
        let settings = OutputSettings {
            is_virtual: true,
            mode: Some(mode),
            scale,
            ..OutputSettings::default()
        };
        self.created.push((name.to_owned(), settings));
        self.add_virtual_heads();
        Ok(())
    }

    /// Removes a virtual output that was created.
    pub(crate) fn remove(&mut self, name: &str) -> Result<(), Refusal> {
        let place = self.created.iter().position(|(known, _)| known == name);
        let Some(place) = place else {
            let is_configured = |head: &Head| head.is_virtual && head.connector == *name;
            return Err(match self.heads.iter().any(is_configured) {
                true => Refusal::Configured,
                false => Refusal::NoSuchMonitor,
            });
        };
        self.created.remove(place);
        self.add_virtual_heads();
        Ok(())
    }

    /// Brings the virtual outputs among the monitors up to date. A monitor that
    /// has the same name takes the place of one.
    fn add_virtual_heads(&mut self) {
        self.heads.retain(|head| !head.is_virtual);
        let configured = self.settings.iter();
        let configured = configured.filter(|(name, it)| it.is_virtual && is_usable(name));
        let created = self.created.iter().map(|(name, settings)| (name, settings));
        for (name, settings) in configured.chain(created) {
            if self.heads.iter().any(|head| head.connector == *name) {
                continue;
            }
            let monitor = virtual_monitor();
            let mut by_hand = self.by_hand.iter();
            let by_hand = by_hand.find(|it| it.connector == *name && it.monitor == monitor);
            let settings = by_hand.map_or(settings, |it| &it.settings);
            self.heads.push(Head {
                connector: name.clone(),
                monitor,
                offers: vec![settings.mode.unwrap_or(USUAL_MODE).into()],
                size: (0, 0),
                subpixel: Subpixel::Unknown,
                is_virtual: true,
            });
        }
    }

    /// Learns which monitors are connected now. Some of those that sleep look as
    /// if they were disconnected, or say nothing about themselves. The ones for
    /// which `sleeps` is true stay as they were, unless there is certainly
    /// another one in their place.
    pub(crate) fn connect(&mut self, mut heads: Vec<Head>, sleeps: impl Fn(&Output) -> bool) {
        self.is_doubtful = false;
        let shown = self.shown.iter().filter(|shown| sleeps(&shown.output));
        for Shown { lit, .. } in shown {
            let mut before = self.heads.iter();
            let before = before.find(|head| head.is(&lit.connector, &lit.monitor));
            let present = heads
                .iter_mut()
                .find(|head| head.connector == lit.connector);
            match (before, present) {
                (Some(before), None) => heads.push(before.clone()),
                (Some(before), Some(present))
                    if present.monitor == Monitor::default() && present != before =>
                {
                    *present = before.clone();
                }
                _ => continue,
            }
            self.is_doubtful = true;
        }
        if !self.heads.iter().filter(|head| !head.is_virtual).eq(&heads) {
            self.heads = heads;
            self.is_empty = false;
        }
        self.add_virtual_heads();
    }

    /// The connected monitor that has this name.
    pub(crate) fn find(&self, reference: &OutputRef) -> Option<usize> {
        let OutputRef::Identity(name) = reference else {
            return None;
        };
        let names: Vec<_> = self.heads.iter().map(|head| self.names(head)).collect();
        let exact = names.iter().position(|names| names.identity == *name);
        exact.or_else(|| names.iter().position(|names| names.others.contains(name)))
    }

    /// The connected monitor that this output stands for.
    pub(crate) fn head_of(&self, output: &Output) -> Option<usize> {
        let shown = self.shown.iter().find(|shown| shown.output == *output)?;
        let Lit {
            connector, monitor, ..
        } = &shown.lit;
        self.heads
            .iter()
            .position(|head| head.is(connector, monitor))
    }

    /// The virtual outputs that show something when the outputs are as wanted.
    pub(crate) fn virtual_outputs(&self, wishes: &[Wish]) -> Vec<Shown> {
        let wanted = wishes.iter().map(|wish| &wish.lit);
        let shown = wanted.filter(|lit| lit.is_virtual).filter_map(|lit| {
            let mut shown = self.shown.iter();
            let output = match shown.find(|shown| shown.lit.is(lit)) {
                Some(shown) => shown.output.clone(),
                None => {
                    let mut heads = self.heads.iter();
                    let head = heads.find(|head| head.is(&lit.connector, &lit.monitor));
                    head?.output(lit.mode)
                }
            };
            Some(Shown {
                lit: lit.clone(),
                output,
            })
        });
        shown.collect()
    }

    /// The settings that fit a monitor, without those by hand.
    fn configured(&self, head: &Head) -> Option<(&String, &OutputSettings)> {
        let Monitor {
            make,
            model,
            serial,
        } = &head.monitor;
        if head.is_virtual {
            let configured = self.settings.get_key_value(&head.connector);
            return configured.filter(|(_, settings)| settings.is_virtual);
        }
        self.settings.iter().find(|(_, settings)| {
            settings.is_for(
                &head.connector,
                make.as_deref(),
                model.as_deref(),
                serial.as_deref(),
            )
        })
    }

    fn settings_of(&self, head: &Head) -> Option<&OutputSettings> {
        let mut by_hand = self.by_hand.iter();
        let by_hand = by_hand.find(|other| head.is(&other.connector, &other.monitor));
        let mut created = self.created.iter();
        let created = created.find(|(name, _)| head.is_virtual && *name == head.connector);
        by_hand
            .map(|other| &other.settings)
            .or_else(|| self.configured(head).map(|(_, settings)| settings))
            .or(created.map(|(_, settings)| settings))
    }

    /// What a monitor is called. It is recognized by what it says about itself.
    /// When it says nothing that tells it apart, or another one says the same,
    /// the connector decides.
    pub(crate) fn names(&self, head: &Head) -> Names {
        let connector = &head.connector;
        let same = |shown: &&Shown| shown.lit.connector == *connector;
        let data = head.data();
        let is_unique = |data: &String| {
            let others = self.heads.iter().filter(|it| it.connector != *connector);
            others.filter_map(Head::data).all(|other| other != *data)
        };
        let configured = self.configured(head).map(|(name, _)| name.clone());
        let given = self.shown.iter().find(same).and_then(|shown| {
            let names = shown.output.user_data().get::<OutputIdentity>()?;
            (shown.lit.monitor == head.monitor).then(|| names.0.clone())
        });
        let identity = given
            .or_else(|| data.clone().filter(is_unique))
            .unwrap_or_else(|| connector.clone());
        let mut others: Vec<_> = [configured, Some(connector.clone()), data]
            .into_iter()
            .flatten()
            .filter(|name| *name != identity)
            .map(OutputIdentity)
            .collect();
        others.dedup();
        Names {
            identity: OutputIdentity(identity),
            others,
        }
    }

    /// How the connected monitors should be. When the settings turn off all real
    /// ones, nobody could use the session, so all of them are on then. Only the
    /// user can do that by hand.
    pub(crate) fn wishes(&self) -> Vec<Wish> {
        let is_forced = !self.is_empty && self.are_all_off();
        let heads = self.heads.iter();
        heads
            .filter_map(|head| self.wish(head, is_forced && !head.is_virtual))
            .collect()
    }

    /// Whether there are real monitors, and the settings turn off all of them.
    fn are_all_off(&self) -> bool {
        let mut monitors = self.heads.iter().filter(|head| !head.is_virtual).peekable();
        let is_on = |head: &Head| self.wish(head, false).is_some();
        monitors.peek().is_some() && !monitors.any(is_on)
    }

    /// How the monitors should be when only some of them change. The others stay
    /// as they are, even when the settings want something from them that did not
    /// work.
    pub(crate) fn wishes_for(&self, changes: &[(usize, OutputChange)]) -> Vec<Wish> {
        let changed = |wish: &Wish| {
            let mut changed = changes.iter().filter_map(|(head, _)| self.heads.get(*head));
            changed.any(|head| head.is(&wish.lit.connector, &wish.lit.monitor))
        };
        let mut wishes = self.wishes();
        wishes.retain_mut(|wish| {
            if changed(wish) {
                return true;
            }
            let mut shown = self.shown.iter();
            let present = shown.find(|shown| shown.lit.is(&wish.lit));
            wish.lit.mode = present.map_or(wish.lit.mode, |shown| shown.lit.mode);
            present.is_some()
        });
        wishes
    }

    /// The mode of a monitor, unless it is off.
    fn shown_by(&self, head: &Head) -> Option<Offer> {
        let mut shown = self.shown.iter().map(|shown| &shown.lit);
        let lit = shown.find(|lit| head.is(&lit.connector, &lit.monitor));
        lit.map(|lit| lit.mode)
    }

    /// Finds out which monitors are not as the settings say. Returns whether
    /// these are others than before.
    pub(crate) fn compare(&mut self) -> bool {
        let heads = self.heads.iter();
        let refused: Vec<_> = heads.filter_map(|head| self.refused(head)).collect();
        if self.refused == refused {
            return false;
        }
        for Refused {
            connector,
            reason,
            instead,
        } in &refused
        {
            warn!(output = connector, %reason, ?instead, "the settings do not work");
        }
        self.refused = refused;
        true
    }

    fn refused(&self, head: &Head) -> Option<Refused> {
        let settings = self.settings_of(head);
        if settings.is_some_and(|settings| !settings.enabled) {
            return None;
        }
        let instead = self.shown_by(head);
        let mode = settings.and_then(|settings| settings.mode);
        let reason = match (mode, instead) {
            (None, Some(_)) => return None,
            (None, None) => Refusal::Driver,
            (Some(mode), instead) => match modes::wanted(&head.offers, mode) {
                Some(wanted) if instead == Some(head.offers[wanted]) => return None,
                Some(_) => Refusal::Driver,
                None => Refusal::NoSuchMode,
            },
        };
        Some(Refused {
            connector: head.connector.clone(),
            reason,
            instead,
        })
    }

    fn wish(&self, head: &Head, with_disabled: bool) -> Option<Wish> {
        let usual = OutputSettings::default();
        let settings = self.settings_of(head).unwrap_or(&usual);
        if !settings.enabled && !with_disabled {
            return None;
        }
        let name = &head.connector;
        let found = settings
            .mode
            .and_then(|mode| modes::wanted(&head.offers, mode));
        let present = || {
            let shown = settings.mode.and(self.shown_by(head))?;
            let mut offers = head.offers.iter();
            offers.position(|offer| *offer == shown)
        };
        let mode = found.or_else(present).or_else(|| modes::best(&head.offers));
        let Some(mode) = mode else {
            warn!(output = name, "the monitor offers no picture size");
            return None;
        };
        Some(Wish {
            lit: Lit {
                connector: name.clone(),
                monitor: head.monitor.clone(),
                mode: head.offers[mode],
                is_virtual: head.is_virtual,
            },
            scale: (settings.scale * SCALE_STEPS).round() / SCALE_STEPS,
            turn: settings.turn,
            position: settings.position.map(|position| (position.x, position.y)),
            names: self.names(head),
        })
    }
}

/// How a picture is turned, see [`Wish::transform`].
pub(crate) fn turn(transform: Transform) -> Turn {
    match transform {
        Transform::_90 | Transform::Flipped90 => Turn::Left,
        Transform::_180 | Transform::Flipped180 => Turn::Around,
        Transform::_270 | Transform::Flipped270 => Turn::Right,
        Transform::Normal | Transform::Flipped => Turn::Upright,
    }
}

/// What the settings by hand were before a change.
#[derive(Debug)]
pub(crate) struct Undo {
    by_hand: Vec<ByHand>,
    trial: Option<Trial>,
    is_empty: bool,
}

/// Whether an output can have this name.
fn is_usable(name: &str) -> bool {
    !name.is_empty() && !name.contains(char::is_control)
}

/// What a virtual output says about itself.
fn virtual_monitor() -> Monitor {
    Monitor {
        make: Some("Transom".to_owned()),
        model: Some("Virtual output".to_owned()),
        serial: None,
    }
}

/// The places of the upper left corners. Monitors without a place stand to the
/// right of all others, in their order. `taken` is the right edge of the outputs
/// that are not among them.
pub(crate) fn places(wishes: &[Wish], taken: Option<i32>) -> Vec<Point<i32, Logical>> {
    let right = |(wish, (x, _)): (&Wish, (i32, i32))| x + wish.size().w;
    let fixed = wishes
        .iter()
        .filter_map(|wish| Some((wish, wish.position?)));
    let mut end = fixed.map(right).chain(taken).max().unwrap_or(0);
    let place = |wish: &Wish| {
        let place = wish.position.unwrap_or((end, 0));
        if wish.position.is_none() {
            end += wish.size().w;
        }
        place.into()
    };
    wishes.iter().map(place).collect()
}

#[cfg(test)]
#[path = "monitors_tests.rs"]
mod tests;
