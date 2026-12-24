//! Displays that nobody sees. Each keeps a few buffers in turn, as a monitor
//! does.

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    output::Output,
    utils::Transform,
};

use crate::render::{self, DrawError, Element, Picture};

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
    coming: Option<usize>,
    visible: Option<usize>,
    refusals: u32,
    delay: u32,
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

    fn display(&mut self, output: &Output) -> (&mut GlesRenderer, &mut Display) {
        let display = self
            .displays
            .iter_mut()
            .find_map(|(other, display)| (other == output).then_some(display))
            .expect("every virtual output has a display");
        (&mut self.renderer, display)
    }

    /// Draws into the buffer that was not used for the longest time and hands
    /// it to the display. Returns the number of pixels that were drawn, and by
    /// how many refreshes the frame is late.
    pub(crate) fn present(
        &mut self,
        output: &Output,
        damage: &mut OutputDamageTracker,
        elements: &[Element<'_>],
        is_complete: bool,
    ) -> Result<(u64, u32), DrawError> {
        let (renderer, display) = self.display(output);
        let next = (0..display.buffers.len())
            .filter(|index| Some(*index) != display.visible)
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
        let is_usable = buffer.drawn > 0 && !is_complete;
        let age = if is_usable {
            display.drawn - buffer.drawn
        } else {
            0
        };
        buffer.drawn = 0;
        let mut target = renderer.bind(&mut buffer.texture)?;
        let result =
            damage.render_output(renderer, &mut target, age, elements, render::BACKGROUND)?;
        buffer.drawn = display.drawn;
        if display.refusals > 0 {
            display.refusals -= 1;
            return Err(DrawError::Refused);
        }
        display.coming = Some(next);
        let delay = std::mem::take(&mut display.delay);
        Ok((render::pixels(result.damage), delay))
    }

    /// Makes the frame that was on the way the visible one.
    pub(crate) fn show(&mut self, output: &Output) {
        let display = self.display(output).1;
        display.visible = display.coming.take().or(display.visible);
    }

    /// What a display shows at present, or nothing before its first frame.
    pub(crate) fn picture(&mut self, output: &Output) -> Result<Option<Picture>, DrawError> {
        let (renderer, display) = self.display(output);
        let visible = display.visible.and_then(|it| display.buffers[it].as_mut());
        let Some(buffer) = visible else {
            return Ok(None);
        };
        let target = renderer.bind(&mut buffer.texture)?;
        render::read(renderer, &target, render::extent(output).0).map(Some)
    }
}
