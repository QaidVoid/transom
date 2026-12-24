//! A backend that shows the output in a window of another session.

use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEventLoop, WinitGraphicsBackend},
    },
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        wayland_server::protocol::wl_surface::WlSurface,
        winit::{dpi::LogicalSize, window::WindowAttributes},
    },
    utils::{Physical, Size, Transform},
};

use crate::render::{self, DrawError};

/// The refresh rate in thousandths of a hertz when the other session does not
/// say one.
const USUAL_REFRESH: i32 = 60_000;

/// The window.
#[derive(Debug)]
pub(crate) struct Nested {
    window: WinitGraphicsBackend<GlesRenderer>,
}

impl Nested {
    /// Opens the window. The second result is where its events come from.
    pub(crate) fn open() -> Result<(Self, WinitEventLoop), winit::Error> {
        let attributes = WindowAttributes::default()
            .with_title("Transom")
            .with_surface_size(LogicalSize::new(1280.0, 800.0));
        let (window, events) = winit::init_from_attributes(attributes)?;
        Ok((Self { window }, events))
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

    pub(crate) fn schedule(&self) {
        self.window.window().request_redraw();
    }

    pub(crate) fn draw<'a>(
        &mut self,
        output: &Output,
        surfaces: impl Iterator<Item = &'a WlSurface>,
    ) -> Result<(), DrawError> {
        let (size, scale) = render::extent(output);
        {
            let (renderer, mut target) = self.window.bind()?;
            let elements = render::elements(renderer, surfaces, scale);
            OutputDamageTracker::new(size, scale, Transform::Flipped180).render_output(
                renderer,
                &mut target,
                0,
                &elements,
                render::BACKGROUND,
            )?;
        }
        Ok(self.window.submit(None)?)
    }
}
