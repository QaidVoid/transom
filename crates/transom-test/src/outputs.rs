use std::collections::BTreeSet;

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    backend::ObjectId,
    delegate_noop,
    protocol::{
        wl_output::{self, WlOutput},
        wl_registry::WlRegistry,
        wl_surface::{self, WlSurface},
    },
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
            wp_fractional_scale_v1::{self, WpFractionalScaleV1},
        },
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
    xdg::xdg_output::zv1::client::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1,
        zxdg_output_v1::{self, ZxdgOutputV1},
    },
};

use crate::{Client, Place, Window, client::State};

/// What a client knows about outputs and about where its surfaces are.
#[derive(Debug, Default)]
pub(crate) struct Outputs {
    pub(crate) list: Vec<WlOutput>,
    /// The numbers under which the compositor offered them.
    names: Vec<u32>,
    scales: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    areas: Option<ZxdgOutputManagerV1>,
    /// The width, the height and the refresh rate of every mode that an output
    /// has or had.
    modes: Vec<(ObjectId, (i32, i32, i32))>,
    /// The place and the size of outputs, in logical pixels.
    logical: Vec<((i32, i32), (i32, i32))>,
    logical_outputs: Vec<ZxdgOutputV1>,
    surfaces: Vec<(ObjectId, Knowledge)>,
    viewports: Vec<(ObjectId, WpViewport)>,
}

/// What a client was told about a surface.
#[derive(Debug, Default)]
struct Knowledge {
    outputs: BTreeSet<usize>,
    buffer_scale: Option<i32>,
    /// The scale in parts of 120.
    fraction: Option<u32>,
}

impl Outputs {
    pub(crate) fn bind(
        &mut self,
        registry: &WlRegistry,
        (name, interface): (u32, &str),
        handle: &QueueHandle<State>,
    ) {
        if interface == WlOutput::interface().name {
            self.list.push(registry.bind(name, 3, handle, ()));
            self.names.push(name);
        } else if interface == WpFractionalScaleManagerV1::interface().name {
            self.scales = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpViewporter::interface().name {
            self.viewporter = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ZxdgOutputManagerV1::interface().name {
            self.areas = Some(registry.bind(name, 3, handle, ()));
        }
        if let Some(areas) = &self.areas {
            for index in self.logical.len()..self.list.len() {
                let output = areas.get_xdg_output(&self.list[index], handle, index);
                self.logical_outputs.push(output);
                self.logical.push(Default::default());
            }
        }
    }

    /// Gives an output back that is gone. It keeps its place in the list.
    pub(crate) fn forget(&mut self, name: u32) {
        if let Some(index) = self.names.iter().position(|known| *known == name) {
            if let Some(logical) = self.logical_outputs.get(index) {
                logical.destroy();
            }
            self.list[index].release();
        }
    }

    fn knowledge(&mut self, surface: ObjectId) -> &mut Knowledge {
        let mut surfaces = self.surfaces.iter();
        let index = surfaces.position(|(known, _)| *known == surface);
        let index = index.unwrap_or_else(|| {
            self.surfaces.push((surface, Knowledge::default()));
            self.surfaces.len() - 1
        });
        &mut self.surfaces[index].1
    }

    fn known(&self, surface: &WlSurface) -> Option<&Knowledge> {
        let mut surfaces = self.surfaces.iter();
        let found = surfaces.find(|(known, _)| *known == surface.id());
        found.map(|(_, knowledge)| knowledge)
    }
}

impl Client {
    /// Binds the first output once more. It gets the last place in the list.
    pub fn bind_output_again(&mut self) {
        let output = self.bind_offer(3);
        let outputs = &mut self.state_mut().outputs;
        outputs.names.push(outputs.names[0]);
        outputs.list.push(output);
    }

    /// The outputs that a surface is on, by their places in the order in which
    /// they were added.
    pub fn outputs_of(&self, place: Place) -> Vec<usize> {
        let known = self.surface_at(place).map(|it| self.outputs().known(it));
        let known = known.flatten();
        known.map_or_else(Vec::new, |known| known.outputs.iter().copied().collect())
    }

    /// The scale in whole numbers that the compositor wants for a surface.
    pub fn buffer_scale(&self, place: Place) -> Option<i32> {
        self.outputs().known(self.surface_at(place)?)?.buffer_scale
    }

    /// The exact scale that the compositor wants for a surface, once the client
    /// asked for it.
    pub fn exact_scale(&self, place: Place) -> Option<f64> {
        let known = self.outputs().known(self.surface_at(place)?)?;
        known.fraction.map(|fraction| f64::from(fraction) / 120.0)
    }

    /// Asks for the exact scale of a surface from now on.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that, or when there is no such
    /// surface.
    pub fn ask_for_scale(&mut self, place: Place) {
        let surface = self.surface_at(place).expect("there is a surface");
        let scales = self.outputs().scales.as_ref();
        let scales = scales.expect("the compositor offers exact scales");
        scales.get_fractional_scale(surface, &self.handle(), surface.id());
    }

    /// How many outputs the compositor has offered to this client so far.
    pub fn known_outputs(&self) -> usize {
        self.outputs().list.len()
    }

    /// The width, the height and the refresh rate of every mode of an output that
    /// this client was told.
    pub fn output_modes(&self, output: usize) -> Vec<(i32, i32, i32)> {
        let outputs = self.outputs();
        let output = outputs.list[output].id();
        let modes = outputs.modes.iter().filter(|(of, _)| *of == output);
        modes.map(|(_, mode)| *mode).collect()
    }

    /// The place and the size of an output, in logical pixels.
    pub fn output_area(&self, output: usize) -> ((i32, i32), (i32, i32)) {
        self.outputs().logical[output]
    }

    /// Fills a window with columns that have the first and the second color in
    /// turn. The picture has the exact scale that the compositor asked for,
    /// while the size is in logical pixels.
    ///
    /// # Panics
    ///
    /// Panics when the client does not know that scale.
    pub fn draw_exactly(
        &mut self,
        window: Window,
        (width, height): (i32, i32),
        colors: [[u8; 3]; 2],
    ) {
        let handle = self.handle();
        let surface = self.surface(window).clone();
        let known = self.outputs().known(&surface);
        let fraction = known.and_then(|known| known.fraction);
        let fraction = i32::try_from(fraction.expect("the scale is known")).expect("it is small");
        let scaled = |length: i32| (length * fraction + 60) / 120;

        let outputs = self.outputs_mut();
        let mut viewports = outputs.viewports.iter();
        let viewport = viewports.find(|(known, _)| *known == surface.id());
        let viewport = viewport.map(|(_, viewport)| viewport.clone());
        let viewport = viewport.unwrap_or_else(|| {
            let viewporter = outputs.viewporter.as_ref();
            let viewporter = viewporter.expect("the compositor offers viewports");
            let viewport = viewporter.get_viewport(&surface, &handle, ());
            outputs.viewports.push((surface.id(), viewport.clone()));
            viewport
        });
        viewport.set_destination(width, height);
        self.draw_columns(window, (scaled(width), scaled(height)), colors);
    }
}

impl Dispatch<WlSurface, ()> for State {
    fn event(
        state: &mut Self,
        surface: &WlSurface,
        event: wl_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let outputs = &mut state.outputs;
        let find = |wanted: &WlOutput| {
            let mut list = outputs.list.iter();
            list.position(|output| output == wanted)
        };
        match event {
            wl_surface::Event::Enter { output } => {
                let output = find(&output).expect("the output exists");
                let is_new = outputs.knowledge(surface.id()).outputs.insert(output);
                assert!(is_new, "a surface came to an output twice");
            }
            wl_surface::Event::Leave { output } => {
                let output = find(&output).expect("the output exists");
                let was_there = outputs.knowledge(surface.id()).outputs.remove(&output);
                assert!(was_there, "a surface left an output that it was not on");
            }
            wl_surface::Event::PreferredBufferScale { factor } => {
                outputs.knowledge(surface.id()).buffer_scale = Some(factor);
            }
            _ => {}
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ObjectId> for State {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.outputs.knowledge(surface.clone()).fraction = Some(scale);
        }
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Mode {
            width,
            height,
            refresh,
            ..
        } = event
        {
            let mode = (width, height, refresh);
            state.outputs.modes.push((output.id(), mode));
        }
    }
}

impl Dispatch<ZxdgOutputV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        output: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let (place, size) = &mut state.outputs.logical[*output];
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => *place = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => *size = (width, height),
            _ => {}
        }
    }
}

delegate_noop!(State: WpFractionalScaleManagerV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: ZxdgOutputManagerV1);
