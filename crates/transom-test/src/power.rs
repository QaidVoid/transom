//! A client that lets monitors sleep.

use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
    zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
};

use crate::{Client, client::State};

/// A switch with which a client lets a monitor sleep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerSwitch(usize);

/// What a client is told about a monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    /// It shows something.
    On,
    /// It sleeps.
    Off,
    /// It is gone, or it cannot sleep.
    Failed,
}

/// The switches of a client, with what it was told about each of them.
#[derive(Debug, Default)]
pub(crate) struct PowerSwitches(Vec<(ZwlrOutputPowerV1, Vec<PowerEvent>)>);

impl Client {
    /// Gets a switch for an output, given by its place in the list of outputs of
    /// the client.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn power_switch(&mut self, output: usize) -> PowerSwitch {
        let manager: ZwlrOutputPowerManagerV1 = self.bind_offer(1);
        let state = self.state();
        let switch = PowerSwitch(state.power.0.len());
        let output = &state.outputs.list[output];
        let object = manager.get_output_power(output, &self.handle(), switch);
        self.state_mut().power.0.push((object, Vec::new()));
        switch
    }

    /// Lets the monitor of a switch sleep or wake.
    pub fn set_power(&mut self, switch: PowerSwitch, is_on: bool) {
        let mode = if is_on { Mode::On } else { Mode::Off };
        self.state().power.0[switch.0].0.set_mode(mode);
    }

    /// Everything that the client was told about a switch since the last call.
    pub fn power_events(&mut self, switch: PowerSwitch) -> Vec<PowerEvent> {
        std::mem::take(&mut self.state_mut().power.0[switch.0].1)
    }
}

delegate_noop!(State: ZwlrOutputPowerManagerV1);

impl Dispatch<ZwlrOutputPowerV1, PowerSwitch> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputPowerV1,
        event: zwlr_output_power_v1::Event,
        switch: &PowerSwitch,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.power.0[switch.0].1.push(match event {
            zwlr_output_power_v1::Event::Mode {
                mode: WEnum::Value(Mode::On),
            } => PowerEvent::On,
            zwlr_output_power_v1::Event::Mode { .. } => PowerEvent::Off,
            _ => PowerEvent::Failed,
        });
    }
}
