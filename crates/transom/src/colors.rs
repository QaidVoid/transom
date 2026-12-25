//! Lets programs change the colors of monitors, as a night light does.

use std::{fs::File, os::fd::OwnedFd, os::unix::fs::FileExt};

use smithay::{
    output::Output,
    reexports::{
        wayland_protocols_wlr::gamma_control::v1::server::{
            zwlr_gamma_control_manager_v1::{self, ZwlrGammaControlManagerV1},
            zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
        },
        wayland_server::{Client, DataInit, DisplayHandle, New, Resource, backend::ClientId},
    },
    wayland::{Dispatch2, GlobalDispatch2},
};
use tracing::{debug, warn};
use transom_core::OutputId;

use crate::{
    backend::Backend,
    compositor::State,
    screen::Screen,
    virtual_input::{Listed, Offer},
};

/// The programs that decide about the colors of an output, at most one for each.
#[derive(Debug, Default)]
pub(crate) struct Colors(Vec<Control>);

#[derive(Debug)]
struct Control {
    object: ZwlrGammaControlV1,
    output: OutputId,
    /// The number of steps from dark to bright.
    steps: usize,
    /// How bright each step is, first for red, then for green and for blue.
    table: Option<Vec<u16>>,
}

impl Colors {
    /// Offers the protocol to programs that may change colors.
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, ZwlrGammaControlManagerV1, _>(1, Offer);
        Self::default()
    }

    /// Tells programs that their outputs are gone.
    pub(crate) fn follow(&mut self, screens: &[Screen]) {
        self.0.retain(|control| {
            let is_there = screens.iter().any(|screen| screen.id == control.output);
            if !is_there {
                control.object.failed();
            }
            is_there
        });
    }

    /// Gives an output its colors. A program that wants something that the
    /// output cannot do is told so, and the colors are the usual ones then.
    pub(crate) fn apply(&mut self, backend: &mut Backend, output: &Output, id: OutputId) {
        let place = self.0.iter().position(|control| control.output == id);
        let table = place.and_then(|place| self.0[place].table.as_deref());
        if backend.set_colors(output, table) {
            return;
        }
        if let Some(place) = place.filter(|_| table.is_some()) {
            warn!(output = output.name(), "the colors could not be changed");
            self.0.swap_remove(place).object.failed();
            backend.set_colors(output, None);
        }
    }
}

/// Reads a table that a client sent. Nothing maps the memory of the client, which
/// could become smaller at any time.
fn read_table(file: OwnedFd, steps: usize) -> Option<Vec<u16>> {
    let mut bytes = vec![0; steps * 3 * size_of::<u16>()];
    File::from(file).read_exact_at(&mut bytes, 0).ok()?;
    let numbers = bytes.as_chunks().0.iter();
    Some(numbers.map(|bytes| u16::from_ne_bytes(*bytes)).collect())
}

impl State {
    fn recolor(&mut self, output: OutputId) {
        let mut screens = self.screens.iter_mut();
        if let Some(screen) = screens.find(|screen| screen.id == output) {
            screen.recolor();
        }
    }
}

impl GlobalDispatch2<ZwlrGammaControlManagerV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrGammaControlManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ZwlrGammaControlManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ZwlrGammaControlManagerV1,
        request: zwlr_gamma_control_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        let zwlr_gamma_control_manager_v1::Request::GetGammaControl { id, output } = request else {
            return;
        };
        let object = init.init(id, Listed);
        let output = Output::from_resource(&output);
        let mut screens = state.screens.iter();
        let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
        let screen = screen.filter(|screen| {
            let mut controls = state.colors.0.iter();
            !controls.any(|control| control.output == screen.id)
        });
        let steps = screen.and_then(|screen| state.backend.color_steps(&screen.output));
        let Some((screen, steps)) = screen.zip(steps) else {
            debug!("a program cannot change the colors of an output");
            object.failed();
            return;
        };
        object.gamma_size(steps);
        state.colors.0.push(Control {
            object,
            output: screen.id,
            steps: steps as usize,
            table: None,
        });
    }
}

impl Dispatch2<ZwlrGammaControlV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwlrGammaControlV1,
        request: zwlr_gamma_control_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        let zwlr_gamma_control_v1::Request::SetGamma { fd } = request else {
            return;
        };
        let mut controls = state.colors.0.iter_mut();
        let Some(control) = controls.find(|control| control.object == *object) else {
            return;
        };
        let Some(table) = read_table(fd, control.steps) else {
            object.post_error(
                zwlr_gamma_control_v1::Error::InvalidGamma,
                "the file needs a number for every step of every color",
            );
            return;
        };
        control.table = Some(table);
        let output = control.output;
        state.recolor(output);
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwlrGammaControlV1) {
        let mut controls = state.colors.0.iter();
        if let Some(place) = controls.position(|control| control.object == *object) {
            let output = state.colors.0.swap_remove(place).output;
            state.recolor(output);
        }
    }
}
