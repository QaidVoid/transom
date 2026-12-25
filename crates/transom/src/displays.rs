//! The monitors of a graphics card.

use std::{io, time::Duration};

use smithay::{
    backend::{
        allocator::{
            Buffer as _, Format, Fourcc,
            dmabuf::Dmabuf,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmError, DrmNode,
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::{GbmFramebufferExporter, NodeFilter},
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        renderer::{
            element::{
                Element as _, Id, RenderElementPresentationState, RenderElementStates,
                RenderingReason,
            },
            gles::GlesRenderer,
            utils::CommitCounter,
        },
        session::{
            Session,
            libseat::{self, LibSeatSession},
        },
    },
    output::Output,
    reexports::{
        drm::control::{Device as _, crtc},
        rustix::fs::OFlags,
    },
    utils::DeviceFd,
    wayland::dmabuf::{DmabufFeedback, get_dmabuf},
};
use tracing::{debug, info, warn};

use crate::{
    backend::{Accepted, RecoverError, Way, Work},
    gl::{self, CreateError},
    gpus::Gpu,
    monitors::{Head, Lit},
    offers,
    probe::{self, Connected, Route},
    render::{self, DrawError, Element},
    session::now,
    switching::Pictures,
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
}

/// The monitors of one graphics card, and the renderer that draws on it.
#[derive(Debug)]
pub(crate) struct Displays {
    renderer: GlesRenderer,
    /// What a new renderer is made for.
    memory: GbmDevice<DrmDeviceFd>,
    manager: Manager,
    /// The device that draws, whose buffers the monitors can show.
    node: Option<DrmNode>,
    shown: Vec<Screen>,
    /// What was connected when somebody looked last.
    connected: Vec<Connected>,
    /// What the last test was about.
    routes: Vec<Route>,
}

/// A monitor that is on.
#[derive(Debug)]
struct Screen {
    output: Output,
    display: Display,
    /// What was drawn last.
    drawn: Option<CommitCounter>,
    planes: Planes,
    /// What a client that fills it should know about memory.
    offer: Option<DmabufFeedback>,
}

/// Where a monitor takes its picture from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Planes {
    /// Whether the picture of a client is the whole picture.
    is_direct: bool,
    /// Whether the cursor is a picture of its own.
    has_cursor: bool,
    /// The number of other pictures of clients that lie above or below.
    overlays: usize,
    /// Why the picture of a client that fills the monitor is not shown
    /// directly, and what its memory is like if it comes from a GPU.
    obstacle: Option<(Obstacle, Option<Format>)>,
}

/// What keeps a monitor from showing the picture of a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Obstacle {
    /// Something lies above it, or shines through.
    Others,
    /// Its memory is not one that a monitor can read.
    Memory,
    /// The driver refused it.
    Driver,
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
            Some(gbm.clone()),
            FORMATS,
            formats,
        );
        let displays = Self {
            renderer,
            memory: gbm,
            manager,
            node,
            shown: Vec::new(),
            connected: Vec::new(),
            routes: Vec::new(),
        };
        Ok((displays, events))
    }

    /// The number of the device in the system.
    pub(crate) fn id(&self) -> u64 {
        self.manager.device().device_id()
    }

    /// The monitors that are connected.
    pub(crate) fn heads(&mut self) -> Vec<Head> {
        match probe::connected(self.manager.device()) {
            Ok(connected) => self.connected = connected,
            Err(error) => warn!(%error, "the monitors could not be listed"),
        }
        self.connected.iter().map(Connected::head).collect()
    }

    /// Whether exactly these monitors can show something at the same time. This
    /// changes nothing.
    pub(crate) fn test(&mut self, wanted: &[Lit]) -> bool {
        self.routes = self.routes(wanted);
        if self.routes.len() < wanted.len() {
            debug!("the graphics card cannot drive that many monitors");
            return false;
        }
        let result = probe::test(self.manager.device(), &self.routes);
        if let Err(error) = &result {
            debug!(%error, ?wanted, "the graphics card cannot do this");
        }
        result.is_ok()
    }

    /// What drives each monitor. Those that show something keep what they have.
    fn routes(&self, wanted: &[Lit]) -> Vec<Route> {
        let present = |lit: &Lit| {
            let mut shown = self.shown.iter();
            let screen = shown.find(|screen| screen.output.name() == lit.connector)?;
            Some(screen.display.crtc())
        };
        let kept: Vec<_> = wanted.iter().filter_map(present).collect();
        let connected = |lit: &Lit| {
            let mut connected = self.connected.iter();
            connected.find(|it| it.name() == lit.connector)
        };
        let wishes: Vec<_> = wanted
            .iter()
            .map(|lit| match (present(lit), connected(lit)) {
                (Some(crtc), _) => vec![crtc],
                (None, Some(connected)) => {
                    let mut crtcs = connected.crtcs.clone();
                    crtcs.retain(|crtc| !kept.contains(crtc));
                    crtcs
                }
                (None, None) => Vec::new(),
            })
            .collect();
        let given = wanted.iter().zip(probe::assign(&wishes));
        given
            .filter_map(|(lit, crtc)| {
                let connected = connected(lit)?;
                Some(Route {
                    connector: connected.handle(),
                    crtc: crtc?,
                    mode: connected.mode(lit.mode)?,
                })
            })
            .collect()
    }

    /// The route to a monitor from the last test.
    fn route(&self, lit: &Lit) -> Option<Route> {
        let mut connected = self.connected.iter();
        let connected = connected.find(|it| it.name() == lit.connector)?;
        let mut routes = self.routes.iter();
        let route = routes.find(|route| route.connector == connected.handle())?;
        Some(Route {
            mode: connected.mode(lit.mode)?,
            ..*route
        })
    }

    /// Lets a monitor show something. The last test has to include it. Returns
    /// whether that worked.
    pub(crate) fn turn_on(&mut self, output: &Output, lit: &Lit, pictures: &Pictures<'_>) -> bool {
        let Some(route) = self.route(lit) else {
            return false;
        };
        let card = self.id();
        let pictures = self.contents(pictures);
        let display = self.manager.lock().initialize_output(
            route.crtc,
            route.mode,
            &[route.connector],
            output,
            None,
            &mut self.renderer,
            &pictures,
        );
        match display {
            Ok(display) => {
                let readable = display.with_compositor(|display| {
                    let plane = display.surface().plane_info();
                    plane.formats.clone()
                });
                let offer = offers::direct(&self.renderer, card, readable);
                self.shown.push(Screen {
                    offer,
                    output: output.clone(),
                    display,
                    drawn: None,
                    planes: Planes::default(),
                });
                true
            }
            Err(error) => {
                let output = &lit.connector;
                warn!(output, %error, "a monitor could not be turned on");
                false
            }
        }
    }

    /// Gives a monitor another mode. Returns whether that worked.
    pub(crate) fn set_mode(&mut self, output: &Output, lit: &Lit, pictures: &Pictures<'_>) -> bool {
        let Some(route) = self.route(lit) else {
            return false;
        };
        let pictures = self.contents(pictures);
        let mut shown = self.shown.iter_mut();
        let Some(screen) = shown.find(|screen| screen.output == *output) else {
            return false;
        };
        let result = screen
            .display
            .use_mode(route.mode, &mut self.renderer, &pictures);
        if let Err(error) = &result {
            let output = &lit.connector;
            warn!(output, %error, "a monitor did not take another mode");
        }
        result.is_ok()
    }

    /// Lets a monitor show nothing any more.
    pub(crate) fn turn_off(&mut self, output: &Output, pictures: &Pictures<'_>) {
        self.shown.retain(|screen| screen.output != *output);
        let pictures = self.contents(pictures);
        let mut manager = self.manager.lock();
        if let Err(error) = manager.try_to_restore_modifiers(&mut self.renderer, &pictures) {
            debug!(%error, "the other monitors keep the slower memory");
        }
    }

    /// Lets a monitor sleep until its next frame.
    pub(crate) fn darken(&mut self, output: &Output) {
        let screen = self.shown.iter().find(|screen| screen.output == *output);
        let cleared = screen.map(|screen| screen.display.with_compositor(|it| it.clear()));
        if let Some(Err(error)) = cleared {
            warn!(output = output.name(), %error, "a monitor could not be turned off");
        }
    }

    /// How many steps from dark to bright a monitor has, if its colors can be
    /// changed.
    pub(crate) fn color_steps(&mut self, output: &Output) -> Option<u32> {
        let screen = self.shown.iter().find(|screen| screen.output == *output)?;
        let manager = self.manager.lock();
        let crtc = manager.device().get_crtc(screen.display.crtc()).ok()?;
        Some(crtc.gamma_length()).filter(|steps| *steps > 1)
    }

    /// Changes how bright a monitor shows every step of red, green and blue.
    /// Without a table it shows them as they are. Returns whether that worked.
    pub(crate) fn set_colors(&mut self, output: &Output, table: Option<&[u16]>) -> bool {
        let Some(steps) = self.color_steps(output).map(|steps| steps as usize) else {
            return table.is_none();
        };
        let mut shown = self.shown.iter();
        let screen = shown.find(|screen| screen.output == *output);
        let crtc = screen.map(|screen| screen.display.crtc());
        let usual: Vec<_> = match table {
            Some(_) => Vec::new(),
            None => (0..steps * 3).map(|it| plain(it % steps, steps)).collect(),
        };
        let table = table.unwrap_or(&usual);
        let Some(crtc) = crtc.filter(|_| table.len() == steps * 3) else {
            return false;
        };
        let (red, others) = table.split_at(steps);
        let (green, blue) = others.split_at(steps);
        let manager = self.manager.lock();
        let result = manager.device().set_gamma(crtc, red, green, blue);
        if let Err(error) = &result {
            debug!(output = output.name(), %error, "the colors of a monitor stay as they are");
        }
        result.is_ok()
    }

    /// The pictures in the way in which the library wants them.
    fn contents<'a, 'b>(
        &self,
        pictures: &'a Pictures<'b>,
    ) -> DrmOutputRenderElements<GlesRenderer, &'a Element<'b>> {
        let mut contents = DrmOutputRenderElements::with_capacity(pictures.len());
        for (output, elements) in pictures {
            let mut shown = self.shown.iter();
            if let Some(screen) = shown.find(|screen| screen.output == *output) {
                contents.add_output(&screen.display.crtc(), render::BACKGROUND.into(), elements);
            }
        }
        contents
    }

    /// Notes that the renderer can read a buffer of a client. Unless the client
    /// said that it comes from another device, a monitor may show it directly.
    pub(crate) fn adopt(&self, buffer: &Dmabuf) {
        if buffer.node().is_none() {
            buffer.set_node(self.node);
        }
    }

    pub(crate) fn renderer(&mut self) -> &mut GlesRenderer {
        &mut self.renderer
    }

    /// What a client that fills an output should know about memory.
    pub(crate) fn offer(&self, output: &Output) -> Option<&DmabufFeedback> {
        let mut shown = self.shown.iter();
        shown
            .find(|screen| screen.output == *output)?
            .offer
            .as_ref()
    }

    /// Whether the monitors belong to this session at present.
    pub(crate) fn is_ready(&self) -> bool {
        self.manager.device().is_active()
    }

    /// Leaves the monitors to another session.
    pub(crate) fn pause(&mut self) {
        self.manager.pause();
    }

    /// Whether the GPU was reset and forgot what the renderer made.
    pub(crate) fn is_lost(&mut self) -> bool {
        gl::is_lost(&mut self.renderer)
    }

    /// Takes the monitors back, with a new renderer if the old one is lost.
    ///
    /// # Errors
    ///
    /// Fails when the graphics card does not belong to this session or does not
    /// work yet. It is left alone then.
    pub(crate) fn recover(&mut self) -> Result<(), RecoverError> {
        if self.is_lost() {
            self.renderer = gl::renderer_for(self.memory.clone())?;
            for Screen { display, .. } in &self.shown {
                display.with_compositor(|display| display.reset_buffers());
            }
        }
        let result = self.resume();
        if result.is_err() {
            self.pause();
        }
        Ok(result?)
    }

    /// Lets the graphics card connect again to monitors that it lost, for
    /// example because of a bad cable. It uses less speed for that if necessary
    /// and says so as if the monitor had changed.
    pub(crate) fn mend(&self) {
        let device = self.manager.device();
        for connected in &self.connected {
            let name = connected.name();
            if self.shown.iter().all(|screen| screen.output.name() != name) {
                continue;
            }
            match connected.mend(device) {
                Ok(false) => {}
                Ok(true) => info!(output = name, "the connection to a monitor is set up again"),
                Err(error) => warn!(output = name, %error, "a monitor stays without connection"),
            }
        }
    }

    /// Takes the monitors back. What they showed is forgotten.
    fn resume(&mut self) -> Result<(), DrmError> {
        self.manager.lock().activate(true)?;
        for Screen {
            output, display, ..
        } in &self.shown
        {
            if let Err(error) = display.frame_submitted() {
                warn!(output = output.name(), %error, "a frame was lost");
            }
            display.with_compositor(|display| display.reset_state())?;
        }
        Ok(())
    }

    /// Makes a frame that was started at `start` and hands it to a monitor.
    /// Returns nothing when the monitor shows it already.
    ///
    /// The driver is asked first whether the monitor can show a picture the way
    /// it is meant to. It can still refuse the frame after that.
    pub(crate) fn present(
        &mut self,
        output: &Output,
        elements: &[Element<'_>],
        way: Way,
        start: Duration,
    ) -> Result<Option<Accepted>, DrawError> {
        let Screen {
            display,
            drawn,
            planes,
            ..
        } = self
            .shown
            .iter_mut()
            .find(|screen| screen.output == *output)
            .expect("every output has a monitor");
        if way == Way::Complete {
            display.with_compositor(|display| display.reset_buffer_ages());
        }
        let flags = match way {
            Way::Any => FrameFlags::DEFAULT | FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY,
            Way::Drawn | Way::Complete => FrameFlags::empty(),
        };
        let frame = display
            .render_frame(&mut self.renderer, elements, render::BACKGROUND, flags)
            .map_err(|error| DrawError::Monitor(Box::new(error)))?;
        if frame.is_empty {
            return Ok(None);
        }
        let present = Planes {
            is_direct: matches!(frame.primary_element, PrimaryPlaneElement::Element(_)),
            has_cursor: frame.cursor_element.is_some(),
            overlays: frame.overlay_elements.len(),
            obstacle: obstacle(&mut self.renderer, elements, &frame.states, output),
        };
        if *planes != present {
            debug!(output = output.name(), planes = ?present, "the picture is made of other parts");
            *planes = present;
        }
        let mut accepted = Accepted {
            pixels: 0,
            work: Work::Unknown,
            finished: None,
            direct: direct(elements, &frame.states),
            until: None,
        };
        if let PrimaryPlaneElement::Swapchain(picture) = &frame.primary_element
            && drawn.replace(picture.damage.current_commit()) != *drawn
        {
            if frame.needs_sync() && picture.sync.wait().is_err() {
                warn!(output = output.name(), "a frame may be shown too early");
            }
            accepted.pixels = picture.damage.raw().next().map_or(0, |areas| {
                let sizes = areas.map(|area| i64::from(area.size.w) * i64::from(area.size.h));
                sizes.sum::<i64>().unsigned_abs()
            });
            accepted.finished = picture.sync.export();
            accepted.work = match accepted.finished {
                Some(_) => Work::Measured,
                None => Work::Took(now().saturating_sub(start)),
            };
        }
        drop(frame);
        display
            .queue_frame(())
            .map_err(|error| DrawError::Monitor(Box::new(error)))?;
        Ok(Some(accepted))
    }

    /// Notes that the frame which was on the way to a monitor is visible.
    /// Returns its output.
    pub(crate) fn shown(&mut self, crtc: crtc::Handle) -> Option<&Output> {
        let mut shown = self.shown.iter();
        let Screen {
            output, display, ..
        } = shown.find(|screen| screen.display.crtc() == crtc)?;
        if let Err(error) = display.frame_submitted() {
            warn!(output = output.name(), %error, "a frame was lost");
        }
        Some(output)
    }
}

/// How bright a step is when nobody changed the colors.
fn plain(step: usize, steps: usize) -> u16 {
    let brightest = usize::from(u16::MAX);
    u16::try_from(step * brightest / (steps - 1)).unwrap_or(u16::MAX)
}

/// The elements whose buffers a monitor reads itself.
fn direct(elements: &[Element<'_>], states: &RenderElementStates) -> Vec<Id> {
    let is_direct = |element: &&Element<'_>| {
        let state = states.element_render_state(element.id().clone());
        state.is_some_and(|state| {
            state.presentation_state == RenderElementPresentationState::ZeroCopy
        })
    };
    let direct = elements.iter().filter(is_direct);
    direct.map(|element| element.id().clone()).collect()
}

/// Why the picture of a client that fills an output is not shown directly, and
/// what its memory is like. Returns nothing when it is, or when there is none.
fn obstacle(
    renderer: &mut GlesRenderer,
    elements: &[Element<'_>],
    states: &RenderElementStates,
    output: &Output,
) -> Option<(Obstacle, Option<Format>)> {
    let (element, is_below) = render::filler(elements, states, output)?;
    let state = states.element_render_state(element.id().clone())?;
    let RenderElementPresentationState::Rendering { reason } = state.presentation_state else {
        return None;
    };
    let obstacle = match reason {
        _ if is_below => Obstacle::Others,
        Some(RenderingReason::ScanoutFailed) => Obstacle::Driver,
        _ => Obstacle::Memory,
    };
    let buffer = render::shared_buffer(renderer, element);
    let format = buffer.and_then(|buffer| Some(get_dmabuf(&buffer).ok()?.format()));
    Some((obstacle, format))
}
