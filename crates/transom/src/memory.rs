//! Displays that nobody sees. Each keeps a few buffers in turn, as a monitor
//! does, and can show the picture of a client that fills it.

use std::time::Duration;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Frame, ImportMemWl, Offscreen, Renderer,
            damage::OutputDamageTracker,
            element::{Element as _, Kind, RenderElement, UnderlyingStorage},
            gles::{GlesRenderer, GlesTexture},
            utils,
        },
    },
    output::Output,
    utils::{Physical, Rectangle, Transform},
};

use crate::{
    backend::Way,
    render::{self, DrawError, Element, Picture},
};

/// The renderer of all virtual displays, and the displays.
#[derive(Debug)]
pub(crate) struct Memory {
    pub(crate) renderer: GlesRenderer,
    displays: Vec<(Output, Display)>,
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
    objections: u32,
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
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taken {
    /// The number of pixels that were drawn.
    pub(crate) pixels: u64,
    /// By how many refreshes it is late.
    pub(crate) late: u32,
    /// How long it took to draw it.
    pub(crate) work: Duration,
}

#[derive(Debug)]
struct Buffer {
    texture: GlesTexture,
    drawn: usize,
}

impl Memory {
    pub(crate) fn new(renderer: GlesRenderer) -> Self {
        Self {
            renderer,
            displays: Vec::new(),
        }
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
        let display = self.display(output).1;
        display.takes_pictures = true;
        display.objections = objections;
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
        let (renderer, display) = self.display(output);
        if way == Way::Any && display.takes_pictures {
            let area = Rectangle::from_size(render::extent(output).0);
            let picture = whole_picture(renderer, elements, area);
            if display.objections > 0 {
                display.objections -= 1;
            } else if let Some(picture) = picture {
                return display.take(Source::Client(picture), 0);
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
        buffer.drawn = display.drawn;
        display.take(Source::Own(next), pixels)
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
    /// Takes a frame, unless it has to be refused.
    fn take(&mut self, source: Source, pixels: u64) -> Result<Taken, DrawError> {
        if self.refusals > 0 {
            self.refusals -= 1;
            return Err(DrawError::Refused);
        }
        self.coming = Some(source);
        Ok(Taken {
            pixels,
            late: std::mem::take(&mut self.delay),
            work: self.work,
        })
    }
}

/// The buffer of a client that is everything there is to see, pixel by pixel.
fn whole_picture(
    renderer: &mut GlesRenderer,
    elements: &[Element<'_>],
    area: Rectangle<i32, Physical>,
) -> Option<utils::Buffer> {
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
        UnderlyingStorage::Wayland(buffer) => Some(buffer.clone()),
        _ => None,
    }
}
