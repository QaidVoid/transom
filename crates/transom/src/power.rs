//! Lets monitors sleep one by one, and tells programs which ones do.

use smithay::{
    output::Output,
    reexports::{
        wayland_protocols_wlr::output_power_management::v1::server::{
            zwlr_output_power_manager_v1::{self, ZwlrOutputPowerManagerV1},
            zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
        },
    },
    wayland::{Dispatch2, GlobalDispatch2},
};
use tracing::info;
use transom_core::OutputId;

use crate::{
    compositor::State,
    screen::Screen,
    virtual_input::{Listed, Offer},
};

/// The programs that watch or change whether monitors sleep.
#[derive(Debug, Default)]
pub(crate) struct Power(Vec<Switch>);

/// What a program knows about one output.
#[derive(Debug)]
struct Switch {
    object: ZwlrOutputPowerV1,
    output: OutputId,
    is_dark: bool,
}

impl Power {
    /// Offers the protocol to programs that may change outputs.
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, ZwlrOutputPowerManagerV1, _>(1, Offer);
        Self::default()
    }

    /// Tells programs which outputs sleep, wake or are gone.
    pub(crate) fn tell(&mut self, screens: &[Screen]) {
        self.0.retain_mut(|switch| {
            let mut screens = screens.iter();
            let Some(screen) = screens.find(|screen| screen.id == switch.output) else {
                switch.object.failed();
                return false;
            };
            if std::mem::replace(&mut switch.is_dark, screen.is_dark) != screen.is_dark {
                switch.object.mode(mode(screen.is_dark));
            }
            true
        });
    }
}

fn mode(is_dark: bool) -> Mode {
    match is_dark {
        true => Mode::Off,
        false => Mode::On,
    }
}

impl State {
    /// Whether every monitor sleeps. Virtual outputs never do.
    pub(crate) fn is_dark(&self) -> bool {
        let mut screens = self.screens.iter().filter(|screen| !screen.is_virtual);
        let is_there = screens.clone().next().is_some();
        is_there && screens.all(|screen| screen.is_dark)
    }

    /// Lets all monitors sleep until the user does something.
    pub(crate) fn turn_monitors_off(&mut self) {
        let outputs: Vec<_> = self.screens.iter().map(|screen| screen.id).collect();
        for output in outputs {
            self.darken(output);
        }
    }

    /// Lets a monitor sleep. The user can wake it only when all others sleep as
    /// well. A window of another session cannot sleep, and neither can a virtual
    /// output.
    fn darken(&mut self, output: OutputId) {
        let mut screens = self.screens.iter_mut();
        let screen = screens.find(|screen| screen.id == output && !screen.is_dark);
        let screen = screen.filter(|screen| !screen.is_virtual);
        if let Some(screen) = screen.filter(|_| self.backend.can_darken()) {
            info!(output = screen.output.name(), "a monitor sleeps");
            screen.is_dark = true;
            self.backend.darken(&screen.output);
        }
    }

    /// Lets the monitors show something again that sleep and that `wakes` picks.
    pub(crate) fn light(&mut self, wakes: impl Fn(&Screen) -> bool) {
        let screens = self.screens.iter_mut();
        for screen in screens.filter(|screen| screen.is_dark && wakes(screen)) {
            info!(output = screen.output.name(), "a monitor wakes");
            screen.light();
            self.monitors.is_stale |= self.monitors.is_doubtful;
        }
    }
}

impl GlobalDispatch2<ZwlrOutputPowerManagerV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrOutputPowerManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ZwlrOutputPowerManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ZwlrOutputPowerManagerV1,
        request: zwlr_output_power_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        let zwlr_output_power_manager_v1::Request::GetOutputPower { id, output } = request else {
            return;
        };
        let object = init.init(id, Listed);
        let output = Output::from_resource(&output);
        let mut screens = state.screens.iter();
        let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
        let is_possible = |screen: &&Screen| screen.is_virtual || state.backend.can_darken();
        let Some(screen) = screen.filter(is_possible) else {
            object.failed();
            return;
        };
        object.mode(mode(screen.is_dark));
        state.power.0.push(Switch {
            object,
            output: screen.id,
            is_dark: screen.is_dark,
        });
    }
}

impl Dispatch2<ZwlrOutputPowerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwlrOutputPowerV1,
        request: zwlr_output_power_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        let zwlr_output_power_v1::Request::SetMode { mode } = request else {
            return;
        };
        let mut switches = state.power.0.iter();
        let output = switches.find(|switch| switch.object == *object);
        let output = output.map(|switch| switch.output);
        match (mode, output) {
            (WEnum::Value(Mode::Off), Some(output)) => {
                state.darken(output);
                if state
                    .screens
                    .iter()
                    .any(|it| it.id == output && it.is_virtual)
                {
                    object.mode(Mode::On);
                }
            }
            (WEnum::Value(Mode::On), Some(output)) => state.light(|screen| screen.id == output),
            (WEnum::Value(_), _) => {}
            (WEnum::Unknown(_), _) => object.post_error(
                zwlr_output_power_v1::Error::InvalidMode,
                "a monitor is on or off",
            ),
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwlrOutputPowerV1) {
        state.power.0.retain(|switch| switch.object != *object);
    }
}
