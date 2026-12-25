//! A client that changes the colors of outputs.

use std::os::fd::{AsFd, BorrowedFd};

use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
    zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
};

use crate::{Client, client::State, virtual_input::file_with};

/// Control over the colors of an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorControl(usize);

/// The controls of a client, with the number of steps of each output as long as
/// the control works.
#[derive(Debug, Default)]
pub(crate) struct ColorControls(Vec<(ZwlrGammaControlV1, Option<u32>)>);

impl Client {
    /// Asks for control over the colors of an output, given by its place in the
    /// list of outputs of the client.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn control_colors(&mut self, output: usize) -> ColorControl {
        let manager: ZwlrGammaControlManagerV1 = self.bind_offer(1);
        let state = self.state();
        let control = ColorControl(state.colors.0.len());
        let output = &state.outputs.list[output];
        let object = manager.get_gamma_control(output, &self.handle(), control);
        self.state_mut().colors.0.push((object, None));
        control
    }

    /// How many steps from dark to bright the output has. Returns nothing when
    /// the client has no control over it.
    pub fn color_steps(&self, control: ColorControl) -> Option<u32> {
        self.state().colors.0[control.0].1
    }

    /// Says how bright each step of red is, then of green and blue.
    ///
    /// # Panics
    ///
    /// Panics when there is no memory for the table.
    pub fn set_colors(&mut self, control: ColorControl, table: &[u16]) {
        let bytes: Vec<_> = table.iter().flat_map(|it| it.to_ne_bytes()).collect();
        self.send_colors(control, file_with(&bytes).as_fd());
    }

    /// Sends any file as the table of colors.
    pub fn send_colors(&mut self, control: ColorControl, file: BorrowedFd<'_>) {
        self.state().colors.0[control.0].0.set_gamma(file);
    }

    /// Gives the control over the colors back.
    pub fn release_colors(&mut self, control: ColorControl) {
        self.state().colors.0[control.0].0.destroy();
    }
}

delegate_noop!(State: ZwlrGammaControlManagerV1);

impl Dispatch<ZwlrGammaControlV1, ColorControl> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrGammaControlV1,
        event: zwlr_gamma_control_v1::Event,
        control: &ColorControl,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.colors.0[control.0].1 = match event {
            zwlr_gamma_control_v1::Event::GammaSize { size } => Some(size),
            _ => None,
        };
    }
}
