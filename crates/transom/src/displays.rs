//! The monitors of a graphics card.

use std::{collections::BTreeMap, io};

use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmError, DrmNode,
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::{GbmFramebufferExporter, NodeFilter},
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        renderer::gles::GlesRenderer,
        session::{
            Session,
            libseat::{self, LibSeatSession},
        },
    },
    output::{Mode, Output, PhysicalProperties, Scale},
    reexports::{
        drm::control::{
            Device, ModeFlags, ModeTypeFlags,
            connector::{self, State},
            crtc, property,
        },
        rustix::fs::OFlags,
    },
    utils::{DeviceFd, Transform},
};
use tracing::{info, warn};
use transom_config::OutputSettings;

use crate::{
    edid::Monitor,
    gl::{self, CreateError},
    gpus::Gpu,
    modes::{self, Offer},
    render::{self, DrawError, Element},
};

/// The formats of the pictures, the best one first.
const FORMATS: [Fourcc; 2] = [Fourcc::Argb8888, Fourcc::Abgr8888];

type Buffers = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
type Manager = DrmOutputManager<Buffers, Exporter, (), DrmDeviceFd>;
type Display = DrmOutput<Buffers, Exporter, (), DrmDeviceFd>;

/// The reasons why the monitors cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// The seat did not hand out the graphics card.
    #[error("the graphics card could not be opened")]
    Seat(#[from] libseat::Error),
    /// The graphics card cannot control monitors.
    #[error("the graphics card cannot control monitors")]
    Card(#[from] DrmError),
    /// The graphics card has no memory for pictures.
    #[error("the graphics card has no memory for pictures")]
    Memory(#[from] io::Error),
    /// There is no renderer.
    #[error(transparent)]
    Renderer(#[from] CreateError),
    /// There is nothing to show something on.
    #[error("no monitor is connected that works")]
    NoMonitor,
}

/// The monitors of one graphics card, and the renderer that draws on it.
#[derive(Debug)]
pub(crate) struct Displays {
    renderer: GlesRenderer,
    manager: Manager,
    shown: Vec<(Output, Display)>,
}

/// A connector with a monitor.
#[derive(Debug)]
struct Connected {
    info: connector::Info,
    monitor: Monitor,
    /// The parts of the graphics card that can drive it, the present one first.
    crtcs: Vec<crtc::Handle>,
}

impl Displays {
    /// Opens a graphics card. The second result tells when a picture became
    /// visible.
    pub(crate) fn open(
        session: &mut LibSeatSession,
        gpu: &Gpu,
    ) -> Result<(Self, DrmDeviceNotifier), OpenError> {
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
        let card = session.open(&gpu.card, flags)?;
        let card = DrmDeviceFd::new(DeviceFd::from(card));
        let (device, events) = DrmDevice::new(card.clone(), true)?;
        let gbm = GbmDevice::new(card)?;
        let renderer = gl::renderer_for(gbm.clone())?;
        let formats = renderer.egl_context().dmabuf_render_formats().clone();
        let node = DrmNode::from_path(gpu.render.as_ref().unwrap_or(&gpu.card)).ok();
        let importable = node.map_or(NodeFilter::None, NodeFilter::Node);
        let manager = DrmOutputManager::new(
            device,
            GbmAllocator::new(
                gbm.clone(),
                GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
            ),
            GbmFramebufferExporter::new(gbm.clone(), importable),
            Some(gbm),
            FORMATS,
            formats,
        );
        let displays = Self {
            renderer,
            manager,
            shown: Vec::new(),
        };
        Ok((displays, events))
    }

    /// Turns on every monitor that is connected, from the left to the right.
    /// One that does not work stays dark.
    pub(crate) fn turn_on(
        &mut self,
        settings: &BTreeMap<String, OutputSettings>,
    ) -> Result<Vec<Output>, OpenError> {
        let connected = connected(self.manager.device())?;
        let wishes: Vec<_> = connected.iter().map(|it| it.crtcs.clone()).collect();
        let mut end = 0;
        for (connected, crtc) in connected.iter().zip(assign(&wishes)) {
            let name = connected.name();
            let Some(crtc) = crtc else {
                warn!(
                    output = name,
                    "the graphics card cannot drive more monitors"
                );
                continue;
            };
            let Some((mode, output)) = connected.output(settings) else {
                warn!(output = name, "the monitor offers no picture size");
                continue;
            };
            output.change_current_state(None, None, None, Some((end, 0).into()));
            let display = self.manager.lock().initialize_output(
                crtc,
                mode,
                &[connected.info.handle()],
                &output,
                None,
                &mut self.renderer,
                &DrmOutputRenderElements::<_, Element<'_>>::default(),
            );
            match display {
                Ok(display) => {
                    let area = render::area(&output);
                    info!(
                        output = name,
                        width = area.width(),
                        height = area.height(),
                        refresh = output.current_mode().map(|mode| mode.refresh),
                        monitor = ?connected.monitor,
                        "turned on a monitor"
                    );
                    end = area.right();
                    self.shown.push((output, display));
                }
                Err(error) => warn!(output = name, %error, "a monitor could not be turned on"),
            }
        }
        if self.shown.is_empty() {
            return Err(OpenError::NoMonitor);
        }
        Ok(self
            .shown
            .iter()
            .map(|(output, _)| output.clone())
            .collect())
    }

    pub(crate) fn renderer(&mut self) -> &mut GlesRenderer {
        &mut self.renderer
    }

    /// Whether the monitors belong to this session at present.
    pub(crate) fn is_ready(&self) -> bool {
        self.manager.device().is_active()
    }

    /// Leaves the monitors to another session.
    pub(crate) fn pause(&mut self) {
        self.manager.pause();
    }

    /// Takes the monitors back. What they showed is forgotten.
    pub(crate) fn resume(&mut self) -> Result<(), DrmError> {
        self.manager.lock().activate(true)?;
        for (output, display) in &self.shown {
            if let Err(error) = display.frame_submitted() {
                warn!(output = output.name(), %error, "a frame was lost");
            }
            display.with_compositor(|display| display.reset_state())?;
        }
        Ok(())
    }

    /// Draws what changed and hands it to a monitor. Returns the number of
    /// pixels, or nothing when the picture is the same as before.
    pub(crate) fn present(
        &mut self,
        output: &Output,
        elements: &[Element<'_>],
        is_complete: bool,
    ) -> Result<Option<u64>, DrawError> {
        let display = self
            .shown
            .iter_mut()
            .find_map(|(other, display)| (other == output).then_some(display))
            .expect("every output has a monitor");
        if is_complete {
            display.with_compositor(|display| display.reset_buffer_ages());
        }
        let frame = display
            .render_frame(
                &mut self.renderer,
                elements,
                render::BACKGROUND,
                FrameFlags::empty(),
            )
            .map_err(|error| DrawError::Monitor(Box::new(error)))?;
        if frame.is_empty {
            return Ok(None);
        }
        let needs_wait = frame.needs_sync();
        let PrimaryPlaneElement::Swapchain(picture) = &frame.primary_element else {
            unreachable!("pictures of clients are never shown directly");
        };
        if needs_wait && picture.sync.wait().is_err() {
            warn!(output = output.name(), "a frame may be shown too early");
        }
        let pixels = picture.damage.raw().next().map_or(0, |areas| {
            let sizes = areas.map(|area| i64::from(area.size.w) * i64::from(area.size.h));
            sizes.sum::<i64>().unsigned_abs()
        });
        drop(frame);
        display
            .queue_frame(())
            .map_err(|error| DrawError::Monitor(Box::new(error)))?;
        Ok(Some(pixels))
    }

    /// Notes that the frame which was on the way to a monitor is visible.
    /// Returns its output.
    pub(crate) fn shown(&mut self, crtc: crtc::Handle) -> Option<&Output> {
        let mut shown = self.shown.iter();
        let (output, display) = shown.find(|(_, display)| display.crtc() == crtc)?;
        if let Err(error) = display.frame_submitted() {
            warn!(output = output.name(), %error, "a frame was lost");
        }
        Some(output)
    }
}

impl Connected {
    /// The name of the connector, such as `DP-1`.
    fn name(&self) -> String {
        let info = &self.info;
        format!("{}-{}", info.interface().as_str(), info.interface_id())
    }

    /// The output that stands for the monitor, and its mode. Returns nothing
    /// when the monitor has none.
    fn output(
        &self,
        settings: &BTreeMap<String, OutputSettings>,
    ) -> Option<(smithay::reexports::drm::control::Mode, Output)> {
        let name = self.name();
        let Monitor {
            make,
            model,
            serial,
        } = &self.monitor;
        let settings = settings.values().find(|settings| {
            settings.is_for(&name, make.as_deref(), model.as_deref(), serial.as_deref())
        });
        let offers: Vec<_> = self.info.modes().iter().map(offer).collect();
        let wanted = settings.and_then(|settings| settings.mode);
        let found = wanted.and_then(|wanted| modes::wanted(&offers, wanted));
        if let Some(wanted) = wanted.filter(|_| found.is_none()) {
            warn!(output = name, ?wanted, "the monitor does not offer this");
        }
        let mode = self.info.modes()[found.or_else(|| modes::best(&offers))?];
        let unknown = || "Unknown".to_owned();
        let (width, height) = self.info.size().unwrap_or_default();
        let millimeters = |size: u32| i32::try_from(size).unwrap_or(0);
        let output = Output::new(
            name,
            PhysicalProperties {
                size: (millimeters(width), millimeters(height)).into(),
                subpixel: self.info.subpixel().into(),
                make: make.clone().unwrap_or_else(unknown),
                model: model.clone().unwrap_or_else(unknown),
                serial_number: serial.clone().unwrap_or_else(unknown),
            },
        );
        for other in self.info.modes() {
            output.add_mode(Mode::from(*other));
        }
        output.set_preferred(Mode::from(mode));
        output.change_current_state(
            Some(Mode::from(mode)),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            None,
        );
        Some((mode, output))
    }
}

/// Every connector with a monitor that shows a desktop, in the order of the
/// graphics card.
fn connected(device: &DrmDevice) -> io::Result<Vec<Connected>> {
    let resources = device.resource_handles()?;
    let mut found = Vec::new();
    for connector in resources.connectors() {
        let info = device.get_connector(*connector, true)?;
        let is_headset = property(device, *connector, "non-desktop")
            .and_then(|(info, value)| info.value_type().convert_value(value).as_boolean());
        if info.state() != State::Connected || is_headset == Some(true) {
            continue;
        }
        let present = info.current_encoder().and_then(|encoder| {
            let encoder = device.get_encoder(encoder).ok()?;
            encoder.crtc()
        });
        let encoders = info.encoders().iter();
        let possible = encoders
            .filter_map(|encoder| device.get_encoder(*encoder).ok())
            .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()));
        let monitor = property(device, *connector, "EDID")
            .and_then(|(info, value)| info.value_type().convert_value(value).as_blob())
            .and_then(|blob| device.get_property_blob(blob).ok())
            .and_then(|data| Monitor::read(&data));
        found.push(Connected {
            crtcs: present.into_iter().chain(possible).collect(),
            monitor: monitor.unwrap_or_default(),
            info,
        });
    }
    Ok(found)
}

/// What a connector says about something.
fn property(
    device: &DrmDevice,
    connector: connector::Handle,
    name: &str,
) -> Option<(property::Info, property::RawValue)> {
    let properties = device.get_properties(connector).ok()?;
    properties.into_iter().find_map(|(property, value)| {
        let info = device.get_property(property).ok()?;
        (info.name().to_str() == Ok(name)).then_some((info, value))
    })
}

fn offer(mode: &smithay::reexports::drm::control::Mode) -> Offer {
    Offer {
        size: mode.size(),
        refresh: u32::try_from(Mode::from(*mode).refresh).unwrap_or(0),
        is_preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
        is_interlaced: mode.flags().contains(ModeFlags::INTERLACE),
    }
}

/// Gives each one of its wishes to as many as possible. Nobody gets the same,
/// and earlier wishes are better.
fn assign<T: Copy + PartialEq>(wishes: &[Vec<T>]) -> Vec<Option<T>> {
    let mut given = vec![None; wishes.len()];
    for index in 0..wishes.len() {
        give(index, wishes, &mut given, &mut Vec::new());
    }
    given
}

/// Gives one of its wishes to `index`, and something else to the one that had
/// it. Returns whether that is possible.
fn give<T: Copy + PartialEq>(
    index: usize,
    wishes: &[Vec<T>],
    given: &mut [Option<T>],
    tried: &mut Vec<T>,
) -> bool {
    for wish in &wishes[index] {
        if tried.contains(wish) {
            continue;
        }
        tried.push(*wish);
        let owner = given.iter().position(|it| *it == Some(*wish));
        if owner.is_none_or(|owner| give(owner, wishes, given, tried)) {
            given[index] = Some(*wish);
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "displays_tests.rs"]
mod tests;
