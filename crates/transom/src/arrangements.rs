//! Tells programs about all connected monitors, and lets them arrange these.
//!
//! What a program wants is a whole arrangement. It is used as a whole or not at
//! all, and only when the program knew the present state.

use smithay::{
    reexports::{
        wayland_protocols_wlr::output_management::v1::server::{
            zwlr_output_configuration_head_v1::{self, ZwlrOutputConfigurationHeadV1},
            zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
            zwlr_output_head_v1::ZwlrOutputHeadV1,
            zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
            zwlr_output_mode_v1::ZwlrOutputModeV1,
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
        },
    },
    utils::Transform,
    wayland::{Dispatch2, GlobalDispatch2},
};
use tracing::debug;
use transom_config::{OutputChange, OutputMode, OutputPosition};
use transom_core::Switch;
use transom_ipc::{PLACES, SCALES};

use crate::{
    compositor::State,
    edid::Monitor,
    modes::Offer as Picture,
    monitors::{self, Head, Monitors},
    virtual_input::{Listed, Offer},
};

/// The version of the protocol. The next one is about refresh rates that vary.
const VERSION: u32 = 3;

/// The first version that tells the maker, the model and the serial number.
const SINCE_MAKER: u32 = 2;

/// The programs that watch or arrange the monitors.
#[derive(Debug)]
pub(crate) struct Arrangements {
    managers: Vec<Manager>,
    plans: Vec<Plan>,
    /// What programs were told last.
    shapes: Vec<Shape>,
    /// Counts how often that changed.
    serial: u32,
    /// Whether something may have changed since then.
    pub(crate) is_stale: bool,
}

/// How a connected monitor is.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    head: Head,
    /// Missing when it is off.
    lit: Option<Arrangement>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Arrangement {
    mode: Picture,
    position: (i32, i32),
    transform: Transform,
    scale: f64,
}

/// What one program knows.
#[derive(Debug)]
struct Manager {
    object: ZwlrOutputManagerV1,
    /// The state that it knows. Missing at the start.
    serial: Option<u32>,
    heads: Vec<Known>,
}

/// What a program knows about a monitor.
#[derive(Debug)]
struct Known {
    object: ZwlrOutputHeadV1,
    shape: Shape,
    modes: Vec<(ZwlrOutputModeV1, Picture)>,
}

/// An arrangement that a program wants.
#[derive(Debug)]
struct Plan {
    object: ZwlrOutputConfigurationV1,
    /// The state that the program knew.
    serial: u32,
    is_used: bool,
    parts: Vec<Part>,
}

/// What a program wants from one monitor.
#[derive(Debug)]
struct Part {
    head: ZwlrOutputHeadV1,
    /// Missing when the monitor should be off.
    wish: Option<(ZwlrOutputConfigurationHeadV1, Wish)>,
}

#[derive(Debug, Default)]
struct Wish {
    /// The inner value is missing when no monitor has such a mode.
    mode: Option<Option<OutputMode>>,
    position: Option<(i32, i32)>,
    transform: Option<Transform>,
    scale: Option<f64>,
}

/// Marks an object that belongs to a plan.
#[derive(Debug)]
pub(crate) struct OfPlan(ZwlrOutputConfigurationV1);

impl Wish {
    /// The changes of a monitor that is on afterwards. Returns nothing when no
    /// monitor can be like this.
    fn changes(&self) -> Option<Vec<OutputChange>> {
        let mut changes = vec![OutputChange::Enabled(Switch::On)];
        if let Some(mode) = self.mode {
            changes.push(OutputChange::Mode(mode?));
        }
        if let Some((x, y)) = self.position {
            let is_possible = PLACES.contains(&x) && PLACES.contains(&y);
            let position = is_possible.then_some(OutputPosition { x, y });
            changes.push(OutputChange::Position(position?));
        }
        if let Some(transform) = self.transform {
            let turn = (!transform.flipped()).then(|| monitors::turn(transform));
            changes.push(OutputChange::Turn(turn?));
        }
        if let Some(scale) = self.scale {
            let scale = SCALES.contains(&scale).then_some(scale);
            changes.push(OutputChange::Scale(scale?));
        }
        Some(changes)
    }
}

impl Shape {
    fn is(&self, other: &Self) -> bool {
        self.head.is(&other.head.connector, &other.head.monitor)
    }
}

/// How the connected monitors are now.
fn shapes(monitors: &Monitors) -> Vec<Shape> {
    let shape = |head: &Head| {
        let mut shown = monitors.shown.iter();
        let shown = shown.find(|shown| head.is(&shown.lit.connector, &shown.lit.monitor));
        let lit = shown.map(|shown| Arrangement {
            mode: shown.lit.mode,
            position: shown.output.current_location().into(),
            transform: shown.output.current_transform(),
            scale: shown.output.current_scale().fractional_scale(),
        });
        let mut head = head.clone();
        let present = lit.map(|lit| lit.mode);
        head.offers
            .retain(|offer| !offer.is_interlaced || Some(*offer) == present);
        Shape { head, lit }
    };
    monitors.heads().iter().map(shape).collect()
}

impl Known {
    /// Introduces a monitor to a program.
    fn new(
        manager: &ZwlrOutputManagerV1,
        client: &Client,
        shape: &Shape,
        display: &DisplayHandle,
    ) -> Option<Self> {
        let version = manager.version();
        let object = client.create_resource::<_, _, State>(display, version, Listed);
        let object: ZwlrOutputHeadV1 = object.ok()?;
        manager.head(&object);
        let Head {
            connector,
            monitor,
            size,
            ..
        } = &shape.head;
        let Monitor {
            make,
            model,
            serial,
        } = monitor;
        object.name(connector.clone());
        let words = [make, model].into_iter().flatten().cloned();
        let words: Vec<_> = words.chain([format!("({connector})")]).collect();
        object.description(words.join(" "));
        if *size != (0, 0) {
            object.physical_size(size.0, size.1);
        }
        if version >= SINCE_MAKER {
            make.iter().for_each(|make| object.make(make.clone()));
            model.iter().for_each(|model| object.model(model.clone()));
            let serial = serial.iter();
            serial.for_each(|serial| object.serial_number(serial.clone()));
        }
        let mut known = Self {
            object,
            shape: Shape {
                head: shape.head.clone(),
                lit: None,
            },
            modes: Vec::new(),
        };
        known.offer(client, display);
        known.object.enabled(0);
        known.arrange(shape.lit);
        Some(known)
    }

    /// Tells which modes the monitor has.
    fn offer(&mut self, client: &Client, display: &DisplayHandle) {
        for (mode, _) in self.modes.drain(..) {
            mode.finished();
        }
        for offer in &self.shape.head.offers {
            let version = self.object.version();
            let mode = client.create_resource::<_, _, State>(display, version, Listed);
            let Ok(mode) = mode else {
                return;
            };
            let mode: ZwlrOutputModeV1 = mode;
            self.object.mode(&mode);
            mode.size(offer.size.0.into(), offer.size.1.into());
            mode.refresh(i32::try_from(offer.refresh).unwrap_or(i32::MAX));
            if offer.is_preferred {
                mode.preferred();
            }
            self.modes.push((mode, *offer));
        }
    }

    /// Tells what the monitor shows.
    fn arrange(&mut self, lit: Option<Arrangement>) {
        let before = std::mem::replace(&mut self.shape.lit, lit);
        if before.is_some() != lit.is_some() {
            self.object.enabled(lit.is_some().into());
        }
        let Some(lit) = lit else {
            return;
        };
        if before.map(|it| it.mode) != Some(lit.mode) {
            let mut modes = self.modes.iter();
            let mode = modes.find(|(mode, offer)| *offer == lit.mode && mode.is_alive());
            if let Some((mode, _)) = mode {
                self.object.current_mode(mode);
            }
        }
        if before.map(|it| it.position) != Some(lit.position) {
            self.object.position(lit.position.0, lit.position.1);
        }
        if before.map(|it| it.transform) != Some(lit.transform) {
            self.object.transform(lit.transform.into());
        }
        if before.map(|it| it.scale) != Some(lit.scale) {
            self.object.scale(lit.scale);
        }
    }

    fn finish(self) {
        for (mode, _) in self.modes {
            mode.finished();
        }
        self.object.finished();
    }
}

impl Manager {
    /// Tells a program what changed since it was told last.
    fn follow(&mut self, shapes: &[Shape], serial: u32, display: &DisplayHandle) {
        let Some(client) = self.object.client() else {
            return;
        };
        let is_gone = |known: &mut Known| !shapes.iter().any(|shape| shape.is(&known.shape));
        let gone = self.heads.extract_if(.., is_gone);
        gone.for_each(Known::finish);
        for shape in shapes {
            let mut heads = self.heads.iter_mut();
            let Some(known) = heads.find(|known| known.shape.is(shape)) else {
                let known = Known::new(&self.object, &client, shape, display);
                self.heads.extend(known);
                continue;
            };
            if known.shape.head != shape.head {
                known.shape.head = shape.head.clone();
                known.offer(&client, display);
                known.arrange(None);
            }
            known.arrange(shape.lit);
        }
        self.serial = Some(serial);
        self.object.done(serial);
    }
}

impl Arrangements {
    /// Offers the protocol to programs that may arrange monitors.
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, ZwlrOutputManagerV1, _>(VERSION, Offer);
        Self {
            managers: Vec::new(),
            plans: Vec::new(),
            shapes: Vec::new(),
            serial: 0,
            is_stale: true,
        }
    }

    /// Tells every program that does not know the present state.
    fn tell(&mut self, monitors: &Monitors, display: &DisplayHandle) {
        if self.managers.is_empty() {
            return;
        }
        if std::mem::take(&mut self.is_stale) {
            let shapes = shapes(monitors);
            if self.shapes != shapes {
                self.shapes = shapes;
                self.serial = self.serial.wrapping_add(1);
            }
        }
        for manager in &mut self.managers {
            if manager.serial != Some(self.serial) {
                manager.follow(&self.shapes, self.serial, display);
            }
        }
    }

    fn known(&self) -> impl Iterator<Item = &Known> {
        self.managers.iter().flat_map(|manager| &manager.heads)
    }

    fn plan(&mut self, object: &ZwlrOutputConfigurationV1) -> Option<&mut Plan> {
        let plan = self.plans.iter_mut().find(|plan| plan.object == *object)?;
        if plan.is_used {
            object.post_error(
                zwlr_output_configuration_v1::Error::AlreadyUsed,
                "this arrangement was used already",
            );
            return None;
        }
        Some(plan)
    }

    /// Whether the program knew the present state when it made this plan, and
    /// still listens to changes.
    fn is_current(&self, plan: &Plan) -> bool {
        let is_known = |part: &Part| self.known().any(|known| known.object == part.head);
        plan.serial == self.serial && plan.parts.iter().all(is_known)
    }

    /// What a plan changes, by the places of the monitors among those that are
    /// connected.
    ///
    /// # Errors
    ///
    /// Fails when the plan leaves out a monitor.
    fn changes(
        &self,
        plan: &Plan,
        monitors: &Monitors,
    ) -> Result<Option<Vec<(usize, OutputChange)>>, Incomplete> {
        let mut changes = Vec::new();
        for (place, head) in monitors.heads().iter().enumerate() {
            let is_for = |part: &&Part| {
                let mut known = self.known();
                let known = known.find(|known| known.object == part.head);
                known.is_some_and(|known| {
                    let known = &known.shape.head;
                    head.is(&known.connector, &known.monitor)
                })
            };
            let part = plan.parts.iter().find(is_for).ok_or(Incomplete)?;
            let wanted = match &part.wish {
                None => vec![OutputChange::Enabled(Switch::Off)],
                Some((_, wish)) => match wish.changes() {
                    Some(changes) => changes,
                    None => return Ok(None),
                },
            };
            changes.extend(wanted.into_iter().map(|change| (place, change)));
        }
        Ok(Some(changes))
    }
}

/// A plan says nothing about one of the monitors.
struct Incomplete;

impl State {
    /// Tells programs how the monitors are arranged, when that changed.
    pub(crate) fn tell_arrangements(&mut self) {
        self.arrangements.tell(&self.monitors, &self.display);
    }

    /// Uses the plan of a program, or only finds out whether that is possible.
    fn use_plan(&mut self, object: &ZwlrOutputConfigurationV1, is_test: bool) {
        self.tell_arrangements();
        let Some(plan) = self.arrangements.plan(object) else {
            return;
        };
        plan.is_used = true;
        let mut plans = self.arrangements.plans.iter();
        let Some(plan) = plans.find(|plan| plan.object == *object) else {
            return;
        };
        if !self.arrangements.is_current(plan) {
            object.cancelled();
            return;
        }
        let Ok(changes) = self.arrangements.changes(plan, &self.monitors) else {
            object.post_error(
                zwlr_output_configuration_v1::Error::UnconfiguredHead,
                "an arrangement needs every monitor",
            );
            return;
        };
        let now = self.windows.now();
        let result = match changes {
            None => Err(monitors::Refusal::Impossible),
            Some(changes) if is_test => self.test_outputs(&changes, now),
            Some(changes) => self.change_outputs(&changes, false, now),
        };
        match result {
            Ok(()) => object.succeeded(),
            Err(error) => {
                debug!(%error, "the monitors stay as they are");
                object.failed();
            }
        }
    }

    /// Adds a monitor to a plan.
    fn add_part(
        &mut self,
        object: &ZwlrOutputConfigurationV1,
        head: ZwlrOutputHeadV1,
        wish: Option<ZwlrOutputConfigurationHeadV1>,
    ) {
        let Some(plan) = self.arrangements.plan(object) else {
            return;
        };
        if plan.parts.iter().any(|part| part.head == head) {
            object.post_error(
                zwlr_output_configuration_v1::Error::AlreadyConfiguredHead,
                "a monitor appears twice in an arrangement",
            );
            return;
        }
        let wish = wish.map(|object| (object, Wish::default()));
        plan.parts.push(Part { head, wish });
    }

    /// The mode that an object of a program stands for.
    ///
    /// # Errors
    ///
    /// Fails when the mode belongs to another monitor.
    fn mode_of(
        &self,
        head: &ZwlrOutputHeadV1,
        mode: &ZwlrOutputModeV1,
    ) -> Result<Option<OutputMode>, zwlr_output_configuration_head_v1::Error> {
        for known in self.arrangements.known() {
            let mut modes = known.modes.iter();
            if let Some((_, offer)) = modes.find(|(object, _)| object == mode) {
                return match known.object == *head {
                    true => Ok(Some(OutputMode {
                        width: offer.size.0,
                        height: offer.size.1,
                        refresh: Some(f64::from(offer.refresh) / 1000.0),
                    })),
                    false => Err(zwlr_output_configuration_head_v1::Error::InvalidMode),
                };
            }
        }
        Ok(None)
    }

    /// Notes what a program wants from a monitor.
    ///
    /// # Errors
    ///
    /// Fails when it wants the same thing twice, or something without a meaning.
    fn add_wish(
        &mut self,
        plan: &ZwlrOutputConfigurationV1,
        object: &ZwlrOutputConfigurationHeadV1,
        request: &zwlr_output_configuration_head_v1::Request,
    ) -> Result<(), zwlr_output_configuration_head_v1::Error> {
        use zwlr_output_configuration_head_v1::{Error, Request};
        let is_mine = |part: &Part| part.wish.as_ref().is_some_and(|(it, _)| it == object);
        let Some(plan) = self.arrangements.plan(plan) else {
            return Ok(());
        };
        let Some(head) = plan.parts.iter().find(|part| is_mine(part)) else {
            return Ok(());
        };
        let head = head.head.clone();
        let object_of_plan = plan.object.clone();
        let mut wanted = Wish::default();
        match request {
            Request::SetMode { mode } => wanted.mode = Some(self.mode_of(&head, mode)?),
            Request::SetCustomMode {
                width,
                height,
                refresh,
            } => {
                if *width <= 0 || *height <= 0 || *refresh < 0 {
                    return Err(Error::InvalidCustomMode);
                }
                let size = u16::try_from(*width).ok().zip(u16::try_from(*height).ok());
                let refresh = (*refresh > 0).then(|| f64::from(*refresh) / 1000.0);
                wanted.mode = Some(size.map(|(width, height)| OutputMode {
                    width,
                    height,
                    refresh,
                }));
            }
            Request::SetPosition { x, y } => wanted.position = Some((*x, *y)),
            Request::SetTransform {
                transform: WEnum::Value(transform),
            } => wanted.transform = Some((*transform).into()),
            Request::SetTransform { .. } => return Err(Error::InvalidTransform),
            Request::SetScale { scale } if *scale <= 0.0 => return Err(Error::InvalidScale),
            Request::SetScale { scale } => wanted.scale = Some(*scale),
            _ => return Ok(()),
        }
        let plan = self.arrangements.plan(&object_of_plan);
        let part = plan.and_then(|plan| plan.parts.iter_mut().find(|part| is_mine(part)));
        let Some((_, wish)) = part.and_then(|part| part.wish.as_mut()) else {
            return Ok(());
        };
        let is_repeated = (wish.mode.is_some() && wanted.mode.is_some())
            || (wish.position.is_some() && wanted.position.is_some())
            || (wish.transform.is_some() && wanted.transform.is_some())
            || (wish.scale.is_some() && wanted.scale.is_some());
        if is_repeated {
            return Err(Error::AlreadySet);
        }
        *wish = Wish {
            mode: wish.mode.or(wanted.mode),
            position: wish.position.or(wanted.position),
            transform: wish.transform.or(wanted.transform),
            scale: wish.scale.or(wanted.scale),
        };
        Ok(())
    }
}

impl GlobalDispatch2<ZwlrOutputManagerV1, State> for Offer {
    fn bind(
        &self,
        state: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrOutputManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        state.arrangements.managers.push(Manager {
            object: init.init(resource, Listed),
            serial: None,
            heads: Vec::new(),
        });
        state.tell_arrangements();
    }
}

impl Dispatch2<ZwlrOutputManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwlrOutputManagerV1,
        request: zwlr_output_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use zwlr_output_manager_v1::Request;
        match request {
            Request::CreateConfiguration { id, serial } => {
                state.arrangements.plans.push(Plan {
                    object: init.init(id, Listed),
                    serial,
                    is_used: false,
                    parts: Vec::new(),
                });
            }
            Request::Stop => object.finished(),
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwlrOutputManagerV1) {
        let managers = &mut state.arrangements.managers;
        managers.retain(|manager| manager.object != *object);
    }
}

impl Dispatch2<ZwlrOutputConfigurationV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwlrOutputConfigurationV1,
        request: zwlr_output_configuration_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use zwlr_output_configuration_v1::Request;
        match request {
            Request::EnableHead { id, head } => {
                let wish = init.init(id, OfPlan(object.clone()));
                state.add_part(object, head, Some(wish));
            }
            Request::DisableHead { head } => state.add_part(object, head, None),
            Request::Apply => state.use_plan(object, false),
            Request::Test => state.use_plan(object, true),
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwlrOutputConfigurationV1) {
        let plans = &mut state.arrangements.plans;
        plans.retain(|plan| plan.object != *object);
    }
}

impl Dispatch2<ZwlrOutputConfigurationHeadV1, State> for OfPlan {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwlrOutputConfigurationHeadV1,
        request: zwlr_output_configuration_head_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        if let Err(error) = state.add_wish(&self.0, object, &request) {
            object.post_error(error, "a monitor cannot be asked for this");
        }
    }
}

impl Dispatch2<ZwlrOutputHeadV1, State> for Listed {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ZwlrOutputHeadV1,
        _: <ZwlrOutputHeadV1 as Resource>::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }
}

impl Dispatch2<ZwlrOutputModeV1, State> for Listed {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ZwlrOutputModeV1,
        _: <ZwlrOutputModeV1 as Resource>::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }
}
