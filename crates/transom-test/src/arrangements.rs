//! A client that watches and arranges the monitors.

use std::collections::BTreeMap;

use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop, event_created_child,
    protocol::wl_output::Transform,
};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::{self, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};

use crate::{Client, client::State};

/// What a client knows about a connected monitor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HeadInfo {
    /// Its maker, model and serial number.
    pub data: [Option<String>; 3],
    /// The width, the height and the refresh rate of each mode.
    pub modes: Vec<(i32, i32, i32)>,
    /// Whether it shows something.
    pub is_on: bool,
    /// The place of its mode in the list.
    pub mode: Option<usize>,
    /// The place of its upper left corner.
    pub position: (i32, i32),
    /// Its scale.
    pub scale: f64,
    /// How its picture is turned.
    pub transform: Option<Transform>,
}

/// What a client wants from a monitor. It leaves out what is missing here.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadWish<'a> {
    /// The connector of a monitor and the place of one of its modes.
    pub mode: Option<(&'a str, usize)>,
    /// A width, a height and a refresh rate.
    pub custom_mode: Option<(i32, i32, i32)>,
    /// The place of its upper left corner.
    pub position: Option<(i32, i32)>,
    /// Its scale.
    pub scale: Option<f64>,
    /// How its picture is turned.
    pub transform: Option<Transform>,
}

/// An arrangement that a client sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan(usize);

/// What became of an arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAnswer {
    /// Nobody said anything yet.
    Pending,
    /// The monitors are arranged like this, or could be.
    Succeeded,
    /// The monitors cannot be like this.
    Failed,
    /// The client did not know the present state.
    Cancelled,
}

#[derive(Debug)]
struct Head {
    object: ZwlrOutputHeadV1,
    connector: String,
    info: HeadInfo,
    modes: Vec<ZwlrOutputModeV1>,
}

/// Everything about monitors that a client knows and sent.
#[derive(Debug, Default)]
pub(crate) struct Arrangements {
    manager: Option<ZwlrOutputManagerV1>,
    serial: Option<u32>,
    heads: Vec<Head>,
    plans: Vec<(ZwlrOutputConfigurationV1, PlanAnswer)>,
}

impl Arrangements {
    fn head(&mut self, object: &ZwlrOutputHeadV1) -> &mut Head {
        let mut heads = self.heads.iter_mut();
        let head = heads.find(|head| head.object == *object);
        head.expect("the monitor was introduced")
    }

    fn named(&self, connector: &str) -> &Head {
        let mut heads = self.heads.iter();
        let head = heads.find(|head| head.connector == connector);
        head.expect("the client knows this monitor")
    }
}

impl Client {
    /// Begins to watch the monitors.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn watch_heads(&mut self) {
        self.state_mut().arrangements.manager = Some(self.bind_offer(3));
    }

    /// Does not want to know about monitors any more.
    ///
    /// # Panics
    ///
    /// Panics when the client does not watch them.
    pub fn stop_watching_heads(&mut self) {
        let manager = self.state().arrangements.manager.as_ref();
        manager.expect("the client watches").stop();
    }

    /// The connected monitors by their connectors.
    pub fn heads(&self) -> BTreeMap<String, HeadInfo> {
        let heads = self.state().arrangements.heads.iter();
        heads
            .map(|head| (head.connector.clone(), head.info.clone()))
            .collect()
    }

    /// The state of the monitors that the client knows, as a number.
    ///
    /// # Panics
    ///
    /// Panics when the client was told nothing yet.
    pub fn heads_serial(&self) -> u32 {
        let serial = self.state().arrangements.serial;
        serial.expect("the client knows the monitors")
    }

    /// Sends an arrangement that starts from a known state, and does not use it
    /// yet. Monitors without a wish are off.
    ///
    /// # Panics
    ///
    /// Panics when the client does not know one of the monitors.
    pub fn plan(&mut self, serial: u32, wishes: &[(&str, Option<HeadWish<'_>>)]) -> Plan {
        let handle = self.handle();
        let state = &mut self.state_mut().arrangements;
        let plan = Plan(state.plans.len());
        let manager = state.manager.as_ref().expect("the client watches");
        let object = manager.create_configuration(serial, &handle, plan);
        for (connector, wish) in wishes {
            let head = &state.named(connector).object;
            let Some(wish) = wish else {
                object.disable_head(head);
                continue;
            };
            let part = object.enable_head(head, &handle, ());
            if let Some((connector, mode)) = wish.mode {
                part.set_mode(&state.named(connector).modes[mode]);
            }
            if let Some((width, height, refresh)) = wish.custom_mode {
                part.set_custom_mode(width, height, refresh);
            }
            if let Some((x, y)) = wish.position {
                part.set_position(x, y);
            }
            if let Some(scale) = wish.scale {
                part.set_scale(scale);
            }
            if let Some(transform) = wish.transform {
                part.set_transform(transform);
            }
        }
        state.plans.push((object, PlanAnswer::Pending));
        plan
    }

    /// Wants the monitors to be arranged like this.
    pub fn apply_plan(&mut self, plan: Plan) {
        self.state().arrangements.plans[plan.0].0.apply();
    }

    /// Asks whether the monitors could be arranged like this.
    pub fn test_plan(&mut self, plan: Plan) {
        self.state().arrangements.plans[plan.0].0.test();
    }

    /// What became of an arrangement.
    pub fn plan_answer(&self, plan: Plan) -> PlanAnswer {
        self.state().arrangements.plans[plan.0].1
    }
}

delegate_noop!(State: ZwlrOutputConfigurationHeadV1);

impl Dispatch<ZwlrOutputManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputManagerV1,
        event: zwlr_output_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let known = &mut state.arrangements;
        match event {
            zwlr_output_manager_v1::Event::Head { head } => known.heads.push(Head {
                object: head,
                connector: String::new(),
                info: HeadInfo::default(),
                modes: Vec::new(),
            }),
            zwlr_output_manager_v1::Event::Done { serial } => known.serial = Some(serial),
            _ => {}
        }
    }

    event_created_child!(State, ZwlrOutputManagerV1, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputHeadV1, ()> for State {
    fn event(
        state: &mut Self,
        object: &ZwlrOutputHeadV1,
        event: zwlr_output_head_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_output_head_v1::Event;
        if matches!(event, Event::Finished) {
            state.arrangements.heads.retain(|it| it.object != *object);
            return;
        }
        let head = state.arrangements.head(object);
        let info = &mut head.info;
        match event {
            Event::Name { name } => head.connector = name,
            Event::Make { make } => info.data[0] = Some(make),
            Event::Model { model } => info.data[1] = Some(model),
            Event::SerialNumber { serial_number } => info.data[2] = Some(serial_number),
            Event::Mode { mode } => {
                head.modes.push(mode);
                info.modes.push((0, 0, 0));
            }
            Event::Enabled { enabled } => info.is_on = enabled != 0,
            Event::CurrentMode { mode } => {
                info.mode = head.modes.iter().position(|it| *it == mode);
            }
            Event::Position { x, y } => info.position = (x, y),
            Event::Transform {
                transform: WEnum::Value(transform),
            } => info.transform = Some(transform),
            Event::Scale { scale } => info.scale = scale,
            _ => {}
        }
    }

    event_created_child!(State, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputModeV1, ()> for State {
    fn event(
        state: &mut Self,
        object: &ZwlrOutputModeV1,
        event: zwlr_output_mode_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_output_mode_v1::Event;
        for head in &mut state.arrangements.heads {
            let Some(place) = head.modes.iter().position(|it| it == object) else {
                continue;
            };
            let mode = &mut head.info.modes[place];
            match event {
                Event::Size { width, height } => (mode.0, mode.1) = (width, height),
                Event::Refresh { refresh } => mode.2 = refresh,
                Event::Finished => {
                    head.modes.remove(place);
                    head.info.modes.remove(place);
                    head.info.mode = None;
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, Plan> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputConfigurationV1,
        event: zwlr_output_configuration_v1::Event,
        plan: &Plan,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.arrangements.plans[plan.0].1 = match event {
            zwlr_output_configuration_v1::Event::Succeeded => PlanAnswer::Succeeded,
            zwlr_output_configuration_v1::Event::Failed => PlanAnswer::Failed,
            _ => PlanAnswer::Cancelled,
        };
    }
}
