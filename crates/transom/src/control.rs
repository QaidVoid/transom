//! What other programs may know about the session, and what they can do.

use std::{sync::Arc, time::Duration};

use smithay::wayland::shell::wlr_layer::Layer;
use transom_config::{Bind, Command, Config, DeviceKind, Start};
use transom_core::{Action, LayoutKind, Origin, OutputId, WindowRef, WorkspaceId};
use transom_ipc as ipc;

use crate::{compositor::Compositor, modes::Offer, monitors, pick::Pick};

/// The reasons why something that somebody asked for does not happen.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Impossible {
    #[error(transparent)]
    Windows(#[from] transom_core::Refusal),
    #[error(transparent)]
    Output(#[from] monitors::Refusal),
    #[error(transparent)]
    Value(#[from] ipc::NotPossible),
    #[error("there is no window {0}")]
    NoWindow(u64),
    #[error("this action is not about a window")]
    NotAboutWindow,
    #[error("the configuration has no program {0:?}")]
    NoProgram(String),
    #[error("the configuration has no mode {0:?}")]
    NoMode(String),
    #[error("the configuration has no such keyboard layout")]
    NoLayout,
    #[error("only a bind of a button can do this")]
    NeedsButton,
}

impl Compositor {
    /// Updates what other programs know when it may have changed.
    pub(crate) fn refresh_known(&mut self) {
        let state = &mut self.state;
        let has_news = std::mem::take(&mut state.has_news)
            | std::mem::take(&mut state.windows.has_news)
            | self.known.as_ref().is_none_or(|known| {
                let (active, mode) = state.keyboard.present();
                known.keyboard.active != active || known.keyboard.mode.as_deref() != mode
            });
        if !has_news {
            return;
        }
        let next = self.describe();
        if self.known.as_deref() != Some(&next) {
            self.known = Some(Arc::new(next));
        }
    }

    /// The state of the session.
    pub fn describe(&self) -> ipc::State {
        let state = &self.state;
        let (active, mode) = state.keyboard.present();
        ipc::State {
            outputs: self.outputs(),
            workspaces: self.workspaces(),
            windows: state.windows.describe(),
            panels: self.panels(),
            devices: state.devices.describe(),
            keyboard: ipc::Keyboard {
                layouts: state.keyboard.names_of_layouts(),
                active,
                mode: mode.map(str::to_owned),
            },
            configuration: ipc::Configuration {
                generation: state.windows.generation(),
                mistakes: self.mistakes.clone(),
            },
        }
    }

    fn connector(&self, id: OutputId) -> Option<String> {
        let mut screens = self.state.screens.iter();
        let screen = screens.find(|screen| screen.id == id)?;
        Some(screen.output.name())
    }

    fn outputs(&self) -> Vec<ipc::Output> {
        let state = &self.state;
        let model = &state.windows.model;
        let shown = state.screens.iter().filter_map(|screen| {
            let output = &screen.output;
            let known = model.output(screen.id)?;
            let head = state.monitors.head_of(output);
            let head = head.and_then(|head| state.monitors.heads().get(head));
            let monitor = head.map(|head| head.monitor.clone()).unwrap_or_default();
            let modes = output.modes().into_iter().map(mode);
            Some(ipc::Output {
                connector: output.name(),
                name: known.identity.0.clone(),
                make: monitor.make,
                model: monitor.model,
                serial: monitor.serial,
                mode: output.current_mode().map(mode),
                modes: match head {
                    Some(head) => head.offers.iter().copied().map(offer).collect(),
                    None => modes.collect(),
                },
                scale: output.current_scale().fractional_scale(),
                turn: monitors::turn(output.current_transform()),
                area: ipc::Area {
                    x: known.area.left(),
                    y: known.area.top(),
                    width: known.area.width(),
                    height: known.area.height(),
                },
                is_focused: model.active_output() == Some(screen.id),
                is_virtual: known.is_virtual,
            })
        });
        let mut outputs: Vec<_> = shown.collect();
        for head in state.monitors.heads() {
            if outputs.iter().any(|it| it.connector == head.connector) {
                continue;
            }
            let monitor = head.monitor.clone();
            outputs.push(ipc::Output {
                connector: head.connector.clone(),
                name: state.monitors.names(head).identity.0,
                make: monitor.make,
                model: monitor.model,
                serial: monitor.serial,
                mode: None,
                modes: head.offers.iter().copied().map(offer).collect(),
                scale: 1.0,
                turn: ipc::Turn::Upright,
                area: ipc::Area::default(),
                is_focused: false,
                is_virtual: head.is_virtual,
            });
        }
        outputs.sort_by(|a, b| a.connector.cmp(&b.connector));
        outputs
    }

    fn workspaces(&self) -> Vec<ipc::Workspace> {
        let model = &self.state.windows.model;
        let current = model.current_workspace();
        let describe = |id: WorkspaceId, place, output: Option<&String>, is_shown| {
            let workspace = model.workspace(id)?;
            Some(ipc::Workspace {
                id: id.number(),
                number: workspace.number,
                name: workspace.name.clone(),
                output: output.cloned(),
                place,
                layout: match workspace.layout() {
                    LayoutKind::Scroller => ipc::LayoutName::Scroller,
                    LayoutKind::Tile => ipc::LayoutName::Tile,
                    LayoutKind::Monocle => ipc::LayoutName::Monocle,
                    LayoutKind::Floating => ipc::LayoutName::Floating,
                },
                is_shown,
                is_focused: is_shown && id == current,
                is_kept: workspace.fixed || workspace.kept,
                is_scratch: workspace.is_scratch,
                window: model
                    .selected_window(id)
                    .map(transom_core::WindowId::number),
            })
        };
        let mut workspaces = Vec::new();
        for (id, output) in model.outputs() {
            let connector = self.connector(id);
            for (place, id) in output.workspaces().iter().enumerate() {
                let is_shown = output.shown() == Some(*id);
                workspaces.extend(describe(*id, place, connector.as_ref(), is_shown));
            }
        }
        for (place, id) in model.waiting_workspaces().iter().enumerate() {
            workspaces.extend(describe(*id, place, None, false));
        }
        for (id, workspace) in model.workspaces().filter(|(_, it)| it.is_scratch) {
            let output = workspace.output;
            let above = output.and_then(|output| model.output(output)?.above());
            let connector = output.and_then(|output| self.connector(output));
            workspaces.extend(describe(id, 0, connector.as_ref(), above == Some(id)));
        }
        workspaces.sort_unstable_by_key(|workspace| workspace.id);
        workspaces
    }

    fn panels(&self) -> Vec<ipc::Panel> {
        let panels = self.state.layers.describe();
        let panels = panels.filter_map(|(name, output, layer)| {
            Some(ipc::Panel {
                name: name.to_owned(),
                output: self.connector(output)?,
                layer: match layer {
                    Layer::Background => ipc::Layer::Background,
                    Layer::Bottom => ipc::Layer::Bottom,
                    Layer::Top => ipc::Layer::Top,
                    Layer::Overlay => ipc::Layer::Overlay,
                },
            })
        });
        panels.collect()
    }

    /// What the keys do.
    pub fn list_binds(&self) -> Vec<ipc::Bind> {
        let binds = self.state.keyboard.binds();
        let describe = |mode: Option<&String>, bind: &Bind| ipc::Bind {
            mode: mode.cloned(),
            keys: bind.keys.iter().map(|stroke| stroke.names()).collect(),
            text: bind.description(),
        };
        let main = binds.main.iter().map(|bind| describe(None, bind));
        let modes = binds.modes.iter().flat_map(|(name, mode)| {
            let binds = mode.binds.iter();
            binds.map(move |bind| describe(Some(name), bind))
        });
        main.chain(modes).collect()
    }

    /// What became of the frames of each output.
    pub fn counters(&self) -> Vec<ipc::Counters> {
        let screens = self.state.screens.iter();
        let counters = screens.map(|screen| ipc::Counters {
            output: screen.output.name(),
            drawn: screen.counts.drawn,
            direct: screen.counts.direct,
            skipped: screen.counts.skipped,
            refused: screen.counts.refused,
            missed: screen.counts.missed,
            pixels: screen.counts.pixels,
        });
        counters.collect()
    }

    /// What would change with this configuration.
    pub fn preview(&self, config: &Config) -> ipc::Preview {
        let present = self.config.as_ref();
        ipc::Preview {
            settings: present
                .map(|present| present.written.differences(&config.written))
                .unwrap_or_default(),
            windows: self.state.windows.preview(&config.rules),
        }
    }

    /// Lets the user pick a window with the next click.
    ///
    /// # Errors
    ///
    /// Fails with the reason when the pointer is busy.
    pub fn start_pick(&mut self, now: Duration) -> Result<(), String> {
        match self.state.start_pick(now) {
            true => Ok(()),
            false => Err("the pointer is busy".into()),
        }
    }

    /// Ends the picking of a window that nobody waits for any more.
    pub(crate) fn cancel_pick(&mut self, now: Duration) {
        if self.state.pointer.pick == Pick::Open {
            self.state.pick_with(None, now);
        }
        self.state.pointer.pick = Pick::Idle;
    }

    /// What the user picked since the last call: nothing yet, or no window, or
    /// this one.
    pub fn take_pick(&mut self) -> Option<Option<ipc::Window>> {
        let Pick::Done(id) = self.state.pointer.pick else {
            return None;
        };
        self.state.pointer.pick = Pick::Idle;
        let windows = self.state.windows.describe();
        let mut windows = windows.into_iter();
        Some(id.and_then(|id| windows.find(|window| window.id == id.number())))
    }

    /// Does what another program asks for, with the window that it names or
    /// with the focused one.
    ///
    /// # Errors
    ///
    /// Fails with the reason when this is not possible. Nothing happens then.
    pub fn act_for_program(
        &mut self,
        action: ipc::Action,
        window: Option<u64>,
        now: Duration,
    ) -> Result<(), String> {
        let result = self.try_for_program(action, window, now);
        result.map_err(|reason| reason.to_string())
    }

    fn try_for_program(
        &mut self,
        action: ipc::Action,
        window: Option<u64>,
        now: Duration,
    ) -> Result<(), Impossible> {
        action.check()?;
        let mut command = Command::from(action);
        if let Some(number) = window {
            let id = self.state.windows.with_number(number);
            let id = id.ok_or(Impossible::NoWindow(number))?;
            let Command::Model(action) = command else {
                return Err(Impossible::NotAboutWindow);
            };
            let action = match action {
                Action::FocusWindow(_) => Some(Action::FocusWindow(WindowRef::Id(id))),
                action => action.about(id),
            };
            command = Command::Model(action.ok_or(Impossible::NotAboutWindow)?);
        }
        if let Command::Start(Start::Program(name)) = &command {
            let config = self.config.as_ref();
            if !config.is_some_and(|config| config.programs.contains_key(name)) {
                return Err(Impossible::NoProgram(name.clone()));
            }
        }
        self.state.execute(&command, Origin::Program, now)
    }
}

/// The name that the configuration has for a kind of device.
pub(crate) fn name_of(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Keyboard => "keyboard",
        DeviceKind::Mouse => "mouse",
        DeviceKind::Touchpad => "touchpad",
        DeviceKind::Trackball => "trackball",
        DeviceKind::PointingStick => "pointing_stick",
        DeviceKind::Tablet => "tablet",
        DeviceKind::Touchscreen => "touchscreen",
    }
}

fn mode(mode: smithay::output::Mode) -> ipc::Mode {
    ipc::Mode {
        width: u16::try_from(mode.size.w).unwrap_or(u16::MAX),
        height: u16::try_from(mode.size.h).unwrap_or(u16::MAX),
        refresh: f64::from(mode.refresh) / 1000.0,
    }
}

fn offer(offer: Offer) -> ipc::Mode {
    ipc::Mode {
        width: offer.size.0,
        height: offer.size.1,
        refresh: f64::from(offer.refresh) / 1000.0,
    }
}
