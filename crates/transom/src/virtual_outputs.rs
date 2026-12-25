//! Outputs without a monitor. They take part in everything, but only programs
//! can see them, so the user needs a way back from them.

use std::time::Duration;

use transom_config::OutputMode;
use transom_core::{Action, Origin, OutputId, OutputRef, WorkspaceRef};

use crate::{
    compositor::State, control::Impossible, monitors::Refusal, screen::Screen, switching::Outcome,
};

impl State {
    /// Creates a virtual output, which is there at once.
    ///
    /// # Errors
    ///
    /// Fails when no output can get this name.
    pub(crate) fn create_virtual_output(
        &mut self,
        name: &str,
        mode: OutputMode,
        scale: f64,
        now: Duration,
    ) -> Result<(), Refusal> {
        if self.screens.iter().any(|it| it.output.name() == name) {
            return Err(Refusal::BadName);
        }
        self.monitors.create(name, mode, scale)?;
        self.follow_virtual_outputs(now);
        Ok(())
    }

    /// Removes a virtual output that was created. Its workspaces go to a monitor.
    ///
    /// # Errors
    ///
    /// Fails when there is none with this name, or when it is one of the
    /// configuration.
    pub(crate) fn remove_virtual_output(
        &mut self,
        name: &str,
        now: Duration,
    ) -> Result<(), Refusal> {
        self.monitors.remove(name)?;
        self.follow_virtual_outputs(now);
        Ok(())
    }

    /// Shows the virtual outputs that are wanted, and leaves the monitors as they
    /// are.
    fn follow_virtual_outputs(&mut self, now: Duration) {
        let shown = self.monitors.shown.iter();
        let outcome = Outcome {
            shown: shown.filter(|it| !it.lit.is_virtual).cloned().collect(),
            touched: Vec::new(),
        };
        self.show_monitors(self.monitors.wishes(), outcome, now);
    }

    /// Where Transom itself tells the user something. That is the active output,
    /// but a virtual one only when there is no monitor.
    pub(crate) fn output_for_notices(&self) -> Option<OutputId> {
        let active = self.windows.model.active_output();
        let mut monitors = self.screens.iter().filter(|screen| !screen.is_virtual);
        let first = monitors.clone().next();
        let monitor = monitors.find(|screen| Some(screen.id) == active).or(first);
        monitor.map(|screen| screen.id).or(active)
    }

    /// Brings the pointer and the focus back to the nearest monitor, each only
    /// when it is on a virtual output.
    ///
    /// # Errors
    ///
    /// Fails when the focus cannot go there.
    pub(crate) fn leave_virtual_outputs(
        &mut self,
        origin: Origin,
        now: Duration,
    ) -> Result<(), Impossible> {
        let location = self.cursor.location().unwrap_or_default();
        let distance = |screen: &&Screen| {
            let way = location.constrain(screen.bounds()) - location;
            way.x.hypot(way.y)
        };
        let monitors = self.screens.iter().filter(|screen| !screen.is_virtual);
        let nearest = monitors.min_by(|a, b| distance(a).total_cmp(&distance(b)));
        let Some((home, bounds)) = nearest.map(|screen| (screen.id, screen.bounds())) else {
            return Ok(());
        };
        if self.cursor.location().is_some() && !bounds.contains(location) {
            self.free_pointer(now);
            self.place_pointer(bounds.loc + bounds.size.downscale(2.0).to_point(), now);
        }
        let active = self.windows.model.active_output();
        let is_away = |screen: &Screen| screen.is_virtual && Some(screen.id) == active;
        if self.screens.iter().any(is_away) {
            let back = WorkspaceRef::On(OutputRef::Id(home));
            self.windows.act(Action::ShowWorkspace(back), origin)?;
        }
        Ok(())
    }
}
