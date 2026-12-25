//! A backend that shows the output in a window of another session.

use std::os::fd::OwnedFd;

use smithay::{
    backend::{
        renderer::{Frame, Renderer, damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEventLoop, WinitGraphicsBackend},
    },
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::winit::{dpi::LogicalSize, window::WindowAttributes},
    utils::{Physical, Size, Transform},
};

use crate::render::{self, DrawError, Element};

/// The refresh rate in thousandths of a hertz when the other session does not
/// say one.
const USUAL_REFRESH: i32 = 60_000;

/// The window.
#[derive(Debug)]
pub(crate) struct Nested {
    window: WinitGraphicsBackend<GlesRenderer>,
    is_ready: bool,
}

impl Nested {
    /// Opens the window. The second result is where its events come from.
    pub(crate) fn open() -> Result<(Self, WinitEventLoop), winit::Error> {
        let attributes = WindowAttributes::default()
            .with_title("Transom")
            .with_surface_size(LogicalSize::new(1280.0, 800.0));
        let (window, events) = winit::init_from_attributes(attributes)?;
        window.window().set_cursor_visible(false);
        let nested = Self {
            window,
            is_ready: false,
        };
        Ok((nested, events))
    }

    /// The output that the window stands for.
    pub(crate) fn output(&self) -> Output {
        let output = Output::new(
            "NESTED-1".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Transom".to_owned(),
                model: "Window".to_owned(),
                serial_number: "1".to_owned(),
            },
        );
        output.change_current_state(None, Some(Transform::Normal), None, Some((0, 0).into()));
        self.fit(
            &output,
            self.window.window_size(),
            self.window.scale_factor(),
        );
        output
    }

    /// Gives the output the size and scale of the window.
    pub(crate) fn fit(&self, output: &Output, size: Size<i32, Physical>, scale: f64) {
        let monitor = self.window.window().current_monitor();
        let mode = Mode {
            size: (size.w.max(1), size.h.max(1)).into(),
            refresh: monitor
                .and_then(|monitor| monitor.current_video_mode())
                .and_then(|mode| mode.refresh_rate_millihertz())
                .and_then(|refresh| i32::try_from(refresh.get()).ok())
                .unwrap_or(USUAL_REFRESH),
        };
        let old = output.current_mode();
        output.change_current_state(Some(mode), None, Some(Scale::Fractional(scale)), None);
        output.set_preferred(mode);
        if let Some(old) = old.filter(|old| *old != mode) {
            output.delete_mode(old);
        }
    }

    pub(crate) fn renderer(&mut self) -> &mut GlesRenderer {
        self.window.renderer()
    }

    /// Whether the window can take a frame. When it cannot, this asks it for a
    /// call of [`refreshed`](Self::refreshed).
    pub(crate) fn is_ready(&self) -> bool {
        if !self.is_ready {
            self.window.window().request_redraw();
        }
        self.is_ready
    }

    /// Notes that the other session is done with the last frame.
    pub(crate) fn refreshed(&mut self) {
        self.is_ready = true;
    }

    /// Draws what changed into the window and returns the number of pixels.
    pub(crate) fn present(
        &mut self,
        output: &Output,
        damage: &mut OutputDamageTracker,
        elements: &[Element<'_>],
        is_complete: bool,
    ) -> Result<(u64, Option<OwnedFd>), DrawError> {
        let age = self.buffer_age(render::extent(output).0)?;
        let age = if is_complete { 0 } else { age };
        let (areas, sync) = {
            let (renderer, mut target) = self.window.bind()?;
            let frame =
                damage.render_output(renderer, &mut target, age, elements, render::BACKGROUND)?;
            (frame.damage, frame.sync)
        };
        let finished = render::reading(self.window.renderer(), elements, &sync);
        self.is_ready = false;
        self.window.submit(areas.map(Vec::as_slice))?;
        self.window.window().request_redraw();
        Ok((render::pixels(areas), finished))
    }

    /// How many frames ago the next buffer of the window was drawn, or zero
    /// when its content is useless.
    ///
    /// The window tells that only while it is the target of drawing, so this
    /// starts with a frame in which nothing happens.
    fn buffer_age(&mut self, size: Size<i32, Physical>) -> Result<usize, DrawError> {
        {
            let (renderer, mut target) = self.window.bind()?;
            let frame = renderer.render(&mut target, size, Transform::Normal)?;
            let _nothing = frame.finish()?;
        }
        Ok(self.window.buffer_age().unwrap_or(0))
    }
}
