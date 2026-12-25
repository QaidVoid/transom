//! Tells clients which outputs show their surfaces, and how large to draw them.

use smithay::{
    output::Output,
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    wayland::{
        compositor::{
            SurfaceData, TraversalAction, send_surface_state, with_surface_tree_downward,
        },
        fractional_scale::{FractionalScaleHandler, with_fractional_scale},
        output::OutputHandler,
    },
};
use transom_core::OutputId;

use crate::{compositor::State, screen::Screen};

/// Marks a surface whose client was told where it is.
#[derive(Debug)]
struct Told;

/// Where a surface is seen.
struct Spread<'a, F> {
    screens: &'a [Screen],
    /// Whether an output shows the surface.
    shows: F,
    /// The output that decides about the scale. That is the one with the
    /// largest scale of those that show the surface.
    main: Option<&'a Output>,
}

impl<'a, F: Fn(&Screen) -> bool> Spread<'a, F> {
    /// When no output shows the surface, `home` is the one that would.
    fn new(screens: &'a [Screen], shows: F, home: Option<OutputId>) -> Self {
        let shown = screens.iter().filter(|screen| shows(screen));
        let largest = shown.max_by(|a, b| a.scale().total_cmp(&b.scale()));
        let home = || screens.iter().find(|screen| Some(screen.id) == home);
        let main = largest.or_else(home).map(|screen| &screen.output);
        Self {
            screens,
            shows,
            main,
        }
    }

    /// Tells the client of a surface what changed for it and for everything
    /// that belongs to it.
    fn tell(&self, surface: &WlSurface) {
        with_surface_tree_downward(
            surface,
            (),
            |_, _, ()| TraversalAction::DoChildren(()),
            |surface, states, ()| self.tell_one(surface, states),
            |_, _, ()| true,
        );
    }

    fn tell_one(&self, surface: &WlSurface, states: &SurfaceData) {
        states.data_map.insert_if_missing_threadsafe(|| Told);
        if let Some(main) = self.main {
            let scale = main.current_scale();
            let fraction = scale.fractional_scale();
            with_fractional_scale(states, |state| state.set_preferred_scale(fraction));
            let transform = main.current_transform();
            send_surface_state(surface, states, scale.integer_scale(), transform);
        }
        for screen in self.screens {
            if (self.shows)(screen) {
                screen.output.enter(surface);
            } else {
                screen.output.leave(surface);
            }
        }
    }
}

/// Whether a surface or something that belongs to it is not known yet.
fn is_new(surface: &WlSurface) -> bool {
    let mut is_new = false;
    with_surface_tree_downward(
        surface,
        (),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| is_new |= states.data_map.get::<Told>().is_none(),
        |_, _, ()| true,
    );
    is_new
}

impl State {
    /// Tells the clients of all windows, panels and popups where they are now.
    pub(crate) fn tell_outputs(&self) {
        let hosts = self.windows.all().chain(self.layers.all());
        for host in hosts.chain(self.lock.all()) {
            let spread = self.spread(host);
            spread.tell(host);
            let popups = self.popups.surfaces();
            for (popup, _) in popups.filter(|(_, owner)| *owner == host) {
                spread.tell(popup);
            }
        }
    }

    /// Tells the client of a new surface where it will be, so that its first
    /// picture has the right size already. `host` is the window or panel that
    /// `root` belongs to.
    pub(crate) fn greet(&self, root: &WlSurface, host: &WlSurface) {
        let is_known = self.windows.is_window(host) || self.layers.is_panel(host);
        if is_known && is_new(root) {
            self.spread(host).tell(root);
        }
    }

    fn spread(&self, host: &WlSurface) -> Spread<'_, impl Fn(&Screen) -> bool> {
        let shows = move |screen: &Screen| {
            let is_shown = self.windows.is_shown(host, screen.id);
            is_shown || self.layers.is_on(host, screen.id) || self.lock.is_on(host, screen.id)
        };
        Spread::new(&self.screens, shows, self.windows.home_of(host))
    }

    /// Tells the clients of the cursor and of what it carries where the pointer
    /// is.
    pub(crate) fn tell_cursor(&self) {
        let Some(location) = self.cursor.location() else {
            return;
        };
        let mut surfaces = self.cursor.surfaces().peekable();
        if surfaces.peek().is_some() {
            let shows = |screen: &Screen| screen.bounds().contains(location);
            let spread = Spread::new(&self.screens, shows, None);
            surfaces.for_each(|surface| spread.tell(surface));
        }
    }

    /// Forgets a surface that is gone.
    pub(crate) fn forget_outputs(&self, surface: &WlSurface) {
        for screen in &self.screens {
            screen.output.leave(surface);
        }
    }
}

impl OutputHandler for State {
    fn output_bound(&mut self, output: Output, object: WlOutput) {
        self.taskbars.output_bound(&output, &object);
    }
}

impl FractionalScaleHandler for State {}
