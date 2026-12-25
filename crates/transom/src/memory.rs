//! Displays that nobody sees. Each keeps a few buffers in turn, as a monitor
//! does, and can show the picture of a client that fills it.

use std::{collections::VecDeque, os::fd::OwnedFd, time::Duration};

use smithay::{
    backend::{
        allocator::{Fourcc, Modifier},
        renderer::{
            Bind, Color32F, Frame, ImportDma, ImportMemWl, Offscreen, Renderer,
            damage::OutputDamageTracker,
            element::{Element as _, Id, Kind, RenderElement, UnderlyingStorage},
            gles::{GlesError, GlesRenderer, GlesTexture},
            utils,
        },
    },
    output::Output,
    utils::{Physical, Rectangle, Transform},
    wayland::dmabuf::DmabufFeedback,
};

use crate::{
    backend::{RecoverError, Way},
    gl::{self, CreateError, Device},
    monitors::{Head, Lit},
    offers,
    render::{self, DrawError, Element, Picture},
};

/// How many steps from dark to bright a display has.
const COLOR_STEPS: u32 = 256;

/// The renderer of all virtual displays, and the displays.
#[derive(Debug)]
pub(crate) struct Memory {
    pub(crate) renderer: GlesRenderer,
    device: Device,
    trouble: Trouble,
    displays: Vec<(Output, Display)>,
    heads: Vec<Head>,
    /// How many pixels all monitors together may show in a second, in
    /// thousandths.
    limit: Option<i64>,
    /// Whether no display takes other colors.
    pub(crate) keeps_colors: bool,
    /// What becomes of the next changes of monitors.
    fates: VecDeque<Fate>,
}

/// What becomes of a change of one monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// It works.
    Works,
    /// It fails, although the graphics card said that it can do it.
    Fails,
    /// It fails, because the monitor at this connector is unplugged meanwhile.
    Unplugs(String),
}

/// The buffers of one display, and how it behaves next.
#[derive(Debug, Default)]
struct Display {
    buffers: [Option<Buffer>; 3],
    drawn: usize,
    coming: Option<Source>,
    visible: Option<Source>,
    refusals: u32,
    delay: u32,
    work: Duration,
    takes_pictures: bool,
    /// What a client that fills it should know about memory. The display reads
    /// what is linear.
    offer: Option<DmabufFeedback>,
    objections: u32,
    /// How many pixels its mode shows in a second, in thousandths.
    rate: i64,
    /// The table with other colors than usual.
    colors: Option<Vec<u16>>,
}

/// What does not work at present.
#[derive(Debug, Default)]
struct Trouble {
    /// Whether another session is shown.
    is_away: bool,
    /// Whether the GPU forgot what the renderer made.
    is_lost: bool,
    /// Whether it does that during the next frame.
    breaks: bool,
    /// How many of the next attempts to get the display back fail.
    resistance: u32,
}

/// Where a display reads its picture from.
#[derive(Debug, Clone)]
enum Source {
    /// The own buffer with this number.
    Own(usize),
    /// The buffer of a client, which the client does not get back meanwhile.
    Client(utils::Buffer),
}

/// What became of a frame that a display took.
#[derive(Debug)]
pub(crate) struct Taken {
    /// The number of pixels that were drawn.
    pub(crate) pixels: u64,
    /// By how many refreshes it is late.
    pub(crate) late: u32,
    /// How long it took to draw it.
    pub(crate) work: Duration,
    /// This can be read once the GPU is done with it.
    pub(crate) finished: Option<OwnedFd>,
    /// The elements that it reads from the buffers of clients.
    pub(crate) direct: Vec<Id>,
}

#[derive(Debug)]
struct Buffer {
    texture: GlesTexture,
    drawn: usize,
}

impl Memory {
    /// Creates a place for pictures that are drawn with `device`.
    ///
    /// # Errors
    ///
    /// Fails when the device cannot be used.
    pub(crate) fn new(device: &Device) -> Result<Self, CreateError> {
        Ok(Self {
            renderer: gl::renderer(device)?,
            device: device.clone(),
            trouble: Trouble::default(),
            displays: Vec::new(),
            heads: Vec::new(),
            limit: None,
            keeps_colors: false,
            fates: VecDeque::new(),
        })
    }

    /// Lets the GPU forget everything, or do that during the next frame.
    pub(crate) fn lose(&mut self, is_drawing: bool) {
        self.trouble.is_lost = !is_drawing;
        self.trouble.breaks = is_drawing;
    }

    /// Lets the next attempts to get the display back fail.
    pub(crate) fn resist(&mut self, attempts: u32) {
        self.trouble.resistance = attempts;
    }

    pub(crate) fn pause(&mut self) {
        self.trouble.is_away = true;
    }

    pub(crate) fn is_ready(&self) -> bool {
        !self.trouble.is_away
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.trouble.is_lost
    }

    pub(crate) fn recover(&mut self) -> Result<(), RecoverError> {
        if self.trouble.resistance > 0 {
            self.trouble.resistance -= 1;
            return Err(RecoverError::NotReady);
        }
        if self.trouble.is_lost {
            self.renderer = gl::renderer(&self.device)?;
            for (_, display) in &mut self.displays {
                display.buffers = Default::default();
            }
        }
        self.trouble = Trouble::default();
        for (_, display) in &mut self.displays {
            display.darken();
        }
        Ok(())
    }

    /// Connects a monitor in place of the one at the same connector.
    pub(crate) fn connect(&mut self, head: Head) {
        self.disconnect(&head.connector.clone());
        self.heads.push(head);
    }

    pub(crate) fn disconnect(&mut self, connector: &str) {
        self.heads.retain(|head| head.connector != *connector);
    }

    /// Lets all monitors together show at most this many pixels in a second, in
    /// thousandths.
    pub(crate) fn limit(&mut self, rate: Option<i64>) {
        self.limit = rate;
    }

    /// Decides what becomes of the next changes. Those after them work.
    pub(crate) fn decide(&mut self, fates: impl IntoIterator<Item = Fate>) {
        self.fates = fates.into_iter().collect();
    }

    pub(crate) fn heads(&self) -> Vec<Head> {
        self.heads.clone()
    }

    pub(crate) fn test(&self, wanted: &[Lit]) -> bool {
        let rate = wanted.iter().map(|lit| lit.mode.rate()).sum::<i64>();
        self.limit.is_none_or(|limit| rate <= limit)
    }

    /// Turns a monitor on, which is black until its first frame.
    pub(crate) fn turn_on(&mut self, output: &Output, lit: &Lit) -> bool {
        let works = self.works(output, lit);
        if works {
            self.start(output, lit);
        }
        works
    }

    /// Gives a monitor another mode, which is black until its next frame.
    pub(crate) fn set_mode(&mut self, output: &Output, lit: &Lit) -> bool {
        let works = self.works(output, lit);
        if works {
            self.remove(output);
            self.start(output, lit);
        }
        works
    }

    fn start(&mut self, output: &Output, lit: &Lit) {
        let display = Display {
            rate: lit.mode.rate(),
            ..Display::default()
        };
        self.displays.push((output.clone(), display));
    }

    fn works(&mut self, output: &Output, lit: &Lit) -> bool {
        match self.fates.pop_front() {
            None | Some(Fate::Works) => {}
            Some(Fate::Fails) => return false,
            Some(Fate::Unplugs(connector)) => {
                self.disconnect(&connector);
                return false;
            }
        }
        let others = self.displays.iter().filter(|(other, _)| other != output);
        let rate = others.map(|(_, display)| display.rate).sum::<i64>() + lit.mode.rate();
        let mut heads = self.heads.iter();
        self.limit.is_none_or(|limit| rate <= limit)
            && heads.any(|head| head.is(&lit.connector, &lit.monitor))
    }

    /// Lets a display be black until its next frame.
    pub(crate) fn darken(&mut self, output: &Output) {
        let mut displays = self.displays.iter_mut();
        if let Some((_, display)) = displays.find(|(other, _)| other == output) {
            display.darken();
        }
    }

    /// The table with other colors than usual that a display has.
    pub(crate) fn colors(&self, output: &Output) -> Option<&[u16]> {
        let mut displays = self.displays.iter();
        let (_, display) = displays.find(|(other, _)| other == output)?;
        display.colors.as_deref()
    }

    pub(crate) fn color_steps(&self, output: &Output) -> Option<u32> {
        let mut displays = self.displays.iter();
        displays
            .any(|(other, _)| other == output)
            .then_some(COLOR_STEPS)
    }

    pub(crate) fn set_colors(&mut self, output: &Output, table: Option<&[u16]>) -> bool {
        let mut displays = self.displays.iter_mut();
        let display = displays.find(|(other, _)| other == output);
        let is_done = display.is_some() && !(self.keeps_colors && table.is_some());
        if let Some((_, display)) = display.filter(|_| is_done) {
            display.colors = table.map(Into::into);
        }
        is_done
    }

    pub(crate) fn add(&mut self, output: Output) {
        self.displays.push((output, Display::default()));
    }

    pub(crate) fn remove(&mut self, output: &Output) {
        self.displays.retain(|(other, _)| other != output);
    }

    /// Lets a display refuse the next frames.
    pub(crate) fn refuse(&mut self, output: &Output, frames: u32) {
        self.display(output).1.refusals = frames;
    }

    /// Lets the next frame of a display come this many refreshes too late.
    pub(crate) fn delay(&mut self, output: &Output, refreshes: u32) {
        self.display(output).1.delay = refreshes;
    }

    /// Lets a display take this long for every frame that is drawn.
    pub(crate) fn slow_down(&mut self, output: &Output, work: Duration) {
        self.display(output).1.work = work;
    }

    /// Lets a display show the picture of a client that fills it, except in the
    /// next frames, where a test says that it cannot.
    pub(crate) fn take_pictures(&mut self, output: &Output, objections: u32) {
        let (renderer, display) = self.display(output);
        display.takes_pictures = true;
        display.objections = objections;
        display.offer = offers::node(renderer).and_then(|node| {
            let formats = renderer.dmabuf_formats().into_iter();
            let linear = formats.filter(|format| format.modifier == Modifier::Linear);
            offers::direct(renderer, node.dev_id(), linear)
        });
    }

    /// What a client that fills an output should know about memory.
    pub(crate) fn offer(&self, output: &Output) -> Option<&DmabufFeedback> {
        let mut displays = self.displays.iter();
        let (_, display) = displays.find(|(other, _)| other == output)?;
        display.offer.as_ref()
    }

    fn display(&mut self, output: &Output) -> (&mut GlesRenderer, &mut Display) {
        let display = self
            .displays
            .iter_mut()
            .find_map(|(other, display)| (other == output).then_some(display))
            .expect("every virtual output has a display");
        (&mut self.renderer, display)
    }

    /// Hands a frame to the display. That is the picture of a client when the
    /// display can take it. Otherwise it is the buffer that was not used for
    /// the longest time, after everything was drawn into it.
    pub(crate) fn present(
        &mut self,
        output: &Output,
        damage: &mut OutputDamageTracker,
        elements: &[Element<'_>],
        way: Way,
    ) -> Result<Taken, DrawError> {
        self.trouble.is_lost |= std::mem::take(&mut self.trouble.breaks);
        if self.trouble.is_lost {
            return Err(GlesError::FramebufferBindingError.into());
        }
        let (renderer, display) = self.display(output);
        if way == Way::Any && display.takes_pictures {
            let area = Rectangle::from_size(render::extent(output).0);
            let picture = whole_picture(renderer, elements, area);
            if display.objections > 0 {
                display.objections -= 1;
            } else if let Some((id, picture)) = picture {
                let mut taken = display.take(Source::Client(picture), 0, None)?;
                taken.direct.push(id);
                return Ok(taken);
            }
        }
        let visible = match display.visible {
            Some(Source::Own(visible)) => Some(visible),
            _ => None,
        };
        let next = (0..display.buffers.len())
            .filter(|index| Some(*index) != visible)
            .min_by_key(|index| display.buffers[*index].as_ref().map(|buffer| buffer.drawn))
            .expect("there are more buffers than one");
        let buffer = match &mut display.buffers[next] {
            Some(buffer) => buffer,
            empty => {
                let size = render::extent(output).0.to_logical(1);
                let size = size.to_buffer(1, Transform::Normal);
                empty.insert(Buffer {
                    texture: renderer.create_buffer(Fourcc::Abgr8888, size)?,
                    drawn: 0,
                })
            }
        };
        display.drawn += 1;
        let is_usable = buffer.drawn > 0 && way != Way::Complete;
        let age = if is_usable {
            display.drawn - buffer.drawn
        } else {
            0
        };
        buffer.drawn = 0;
        let mut target = renderer.bind(&mut buffer.texture)?;
        let result =
            damage.render_output(renderer, &mut target, age, elements, render::BACKGROUND)?;
        let pixels = render::pixels(result.damage);
        drop(target);
        let finished = render::reading(renderer, elements, &result.sync);
        buffer.drawn = display.drawn;
        display.take(Source::Own(next), pixels, finished)
    }

    /// Makes the frame that was on the way the visible one.
    pub(crate) fn show(&mut self, output: &Output) {
        let display = self.display(output).1;
        if let Some(coming) = display.coming.take() {
            display.visible = Some(coming);
        }
    }

    /// What a display shows at present, or nothing before its first frame.
    pub(crate) fn picture(&mut self, output: &Output) -> Result<Option<Picture>, DrawError> {
        let size = render::extent(output).0;
        let (renderer, display) = self.display(output);
        match &display.visible {
            Some(Source::Own(index)) => {
                let buffer = display.buffers[*index].as_mut();
                let buffer = buffer.expect("a visible buffer was drawn");
                let target = renderer.bind(&mut buffer.texture)?;
                render::read(renderer, &target, size).map(Some)
            }
            Some(Source::Client(buffer)) => {
                let picture = renderer.import_shm_buffer(buffer, None, &[])?;
                let area = size.to_logical(1).to_buffer(1, Transform::Normal);
                let mut texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, area)?;
                let mut target = renderer.bind(&mut texture)?;
                let mut frame = renderer.render(&mut target, size, Transform::Normal)?;
                let whole = [Rectangle::from_size(size)];
                let normal = Transform::Normal;
                frame.clear(Color32F::BLACK, &whole)?;
                Frame::render_texture_at(
                    &mut frame,
                    &picture,
                    (0, 0).into(),
                    1,
                    1.0,
                    normal,
                    &whole,
                    &whole,
                    1.0,
                )?;
                let _finished = frame.finish()?;
                render::read(renderer, &target, size).map(Some)
            }
            None => Ok(None),
        }
    }
}

impl Display {
    fn darken(&mut self) {
        self.visible = None;
        self.coming = None;
        self.colors = None;
    }

    /// Takes a frame, unless it has to be refused.
    fn take(
        &mut self,
        source: Source,
        pixels: u64,
        finished: Option<OwnedFd>,
    ) -> Result<Taken, DrawError> {
        if self.refusals > 0 {
            self.refusals -= 1;
            return Err(DrawError::Refused);
        }
        self.coming = Some(source);
        Ok(Taken {
            pixels,
            late: std::mem::take(&mut self.delay),
            work: self.work,
            finished,
            direct: Vec::new(),
        })
    }
}

/// The buffer of a client that is everything there is to see, pixel by pixel.
fn whole_picture(
    renderer: &mut GlesRenderer,
    elements: &[Element<'_>],
    area: Rectangle<i32, Physical>,
) -> Option<(Id, utils::Buffer)> {
    let mut visible = elements.iter().filter(|element| {
        let geometry = element.geometry(1.0.into());
        geometry.overlaps(area)
    });
    let element = visible.next()?;
    let has_size = element.src().size
        == area
            .size
            .to_logical(1)
            .to_buffer(1, Transform::Normal)
            .to_f64();
    let is_opaque = element
        .opaque_regions(1.0.into())
        .iter()
        .any(|it| it.size == area.size);
    let fits = element.geometry(1.0.into()) == area && has_size && is_opaque;
    let is_plain = element.transform() == Transform::Normal && element.kind() != Kind::Cursor;
    if !fits || !is_plain {
        return None;
    }
    match element.underlying_storage(renderer)? {
        UnderlyingStorage::Wayland(buffer) => Some((element.id().clone(), buffer.clone())),
        _ => None,
    }
}
