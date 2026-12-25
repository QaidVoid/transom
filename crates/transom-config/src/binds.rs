//! What the keys do, and the checks of it that need more than a schema.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use serde::Deserialize;
use stav::{AttrPath, Diagnostic, Evaluated, FileDiagnostic, SourceSpan};
use transom_core::{
    Action, Change, DragKind, FloatCommand, OutputRef, Switch, WindowCommand, WorkspaceRef,
};

use transom_ipc as ipc;

use crate::{
    keyboard::LayoutChoice,
    keys::{self, Modifiers, Stroke},
    outputs::{OutputChange, OutputMode},
};

/// How many errors get a suggestion. Finding one is slow, and nobody reads
/// more.
const MAX_SUGGESTIONS: usize = 20;

/// All binds.
#[derive(Debug, Clone, PartialEq)]
pub struct Binds {
    /// The binds outside of any mode.
    pub main: Vec<Bind>,
    /// The modes, by name.
    pub modes: BTreeMap<String, Mode>,
    /// How long a chord waits for its next keys.
    pub chord_timeout: Duration,
}

/// A set of binds that replaces the main ones while it is active.
#[derive(Debug, Clone, PartialEq)]
pub struct Mode {
    /// The binds of the mode.
    pub binds: Vec<Bind>,
    /// How long the mode stays without a key press. It stays until a bind
    /// leaves it when this is `None`.
    pub timeout: Option<Duration>,
}

/// Keys and what they do.
#[derive(Debug, Clone, PartialEq)]
pub struct Bind {
    /// What has to be pressed, one after the other. There is at least one, and
    /// no bind of the same mode starts with the keys of another one.
    pub keys: Vec<Stroke>,
    /// What happens then, in this order. When there is nothing, the keys are
    /// only kept from the window.
    pub commands: Arc<[Command]>,
    /// Whether this happens again and again while the last key is held.
    pub repeat: bool,
    /// How long the bind does nothing after it did something.
    pub cooldown: Duration,
    /// Whether it also works while the session is locked.
    pub when_locked: bool,
    /// Whether a window can ask to get the keys instead.
    pub inhibitable: bool,
    /// What the list of all binds says about it.
    pub title: Option<String>,
}

/// Something that a bind does.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Changes the windows or workspaces.
    Model(Action),
    /// Starts a program.
    Start(Start),
    /// Uses another layout of the keyboard. One that is named exists.
    UseLayout(LayoutChoice),
    /// Lets the window have the keys of the binds that it asked for, or takes
    /// them back. Its own keys always work.
    ToggleInhibit,
    /// Takes the pointer back from the program that locked it or keeps it inside
    /// of a region.
    FreePointer,
    /// Turns all monitors off until the user presses or moves something.
    TurnMonitorsOff,
    /// Changes an output until the session ends.
    ChangeOutput {
        /// The output. One that is off can only be named.
        output: OutputRef,
        /// What becomes different.
        change: OutputChange,
        /// Whether the change goes away again unless
        /// [`KeepOutputs`](Self::KeepOutputs) follows soon.
        confirm: bool,
    },
    /// Keeps the changes of outputs that would go away.
    KeepOutputs,
    /// Takes the changes of outputs back that would go away.
    RestoreOutputs,
    /// Creates an output without a monitor.
    CreateVirtualOutput {
        /// Its name, which no other output has.
        name: String,
        /// Its size and refresh rate.
        mode: OutputMode,
        /// The number of physical pixels for each logical one.
        scale: f64,
    },
    /// Removes the output with this name that was created like that.
    RemoveVirtualOutput(String),
    /// Brings the pointer and the focus back from a virtual output.
    ReturnPointer,
    /// Shows a list of all binds or hides it.
    ShowBinds(Switch),
    /// Ends the session.
    Quit {
        /// Whether the user has to confirm it.
        ask: bool,
    },
    /// Makes the mode with this name active. It exists.
    EnterMode(String),
    /// Goes back to the main binds.
    LeaveMode,
    /// Moves or resizes the window below the pointer until the button goes up.
    /// Only a bind of a button does this.
    Drag(DragKind),
}

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// A program with these arguments, at least one.
    Command(Vec<String>),
    /// A line in the shell.
    Line(String),
    /// The program with this name in
    /// [`Config::programs`](crate::Config::programs).
    Program(String),
}

impl Command {
    /// Whether this takes something back from a window that wants to have it all.
    fn is_way_out(&self) -> bool {
        matches!(self, Self::ToggleInhibit | Self::FreePointer)
    }

    /// Whether holding a key should do this again and again when the user
    /// says nothing about it. That suits small steps.
    fn is_step(&self) -> bool {
        let Self::Model(action) = self else {
            return false;
        };
        let neighbor = |workspace: &WorkspaceRef| {
            matches!(workspace, WorkspaceRef::Next | WorkspaceRef::Previous)
        };
        match action {
            Action::Focus { .. } | Action::MoveView { .. } | Action::ReorderWorkspace { .. } => {
                true
            }
            Action::ShowWorkspace(workspace) | Action::SendToWorkspace { workspace, .. } => {
                neighbor(workspace)
            }
            Action::ChangeWindow { command, .. } => matches!(
                command,
                WindowCommand::Move { .. }
                    | WindowCommand::Width(Change::By(_))
                    | WindowCommand::Height(Change::By(_))
            ),
            Action::Float { command, .. } => {
                matches!(
                    command,
                    FloatCommand::MoveBy(_) | FloatCommand::ResizeBy { .. }
                )
            }
            _ => false,
        }
    }
}

/// The settings about binds in the shape of the prelude.
pub(crate) struct Source {
    pub chord_timeout_ms: u64,
    pub binds: BTreeMap<String, ipc::Action>,
    pub detailed_binds: BTreeMap<String, SourceBind>,
    pub modes: BTreeMap<String, SourceMode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceModKey {
    Super,
    Alt,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceBind {
    run: Vec<ipc::Action>,
    repeat: Option<bool>,
    cooldown_ms: u64,
    when_locked: bool,
    inhibitable: bool,
    title: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceMode {
    binds: BTreeMap<String, ipc::Action>,
    detailed_binds: BTreeMap<String, SourceBind>,
    timeout_ms: Option<u64>,
}

impl From<ipc::Action> for SourceBind {
    fn from(action: ipc::Action) -> Self {
        Self {
            run: vec![action],
            repeat: None,
            cooldown_ms: 0,
            when_locked: false,
            inhibitable: true,
            title: None,
        }
    }
}

/// The names that binds may use.
pub(crate) struct Known<'a> {
    pub programs: BTreeSet<&'a String>,
    pub scratch_workspaces: BTreeSet<&'a String>,
    pub layouts: &'a [String],
}

/// Reads the binds and collects their mistakes, each at its place in the
/// files.
pub(crate) struct Reader<'a> {
    pub evaluated: &'a Evaluated,
    pub main: Modifiers,
    pub errors: Vec<FileDiagnostic>,
}

impl Reader<'_> {
    /// Reads all binds. They are only usable when there is no error.
    pub(crate) fn read(&mut self, source: Source, known: &Known<'_>) -> Binds {
        let modes: Vec<_> = source.modes.keys().cloned().collect();
        let mut check = |reader: &mut Self, path: &[&str], commands: &[Command]| {
            for command in commands {
                let missing = match command {
                    Command::Start(Start::Program(name)) if !known.programs.contains(name) => {
                        format!("there is no program named `{name}`")
                    }
                    Command::Model(Action::ShowScratchWorkspace { name, .. })
                        if !known.scratch_workspaces.contains(name) =>
                    {
                        format!("there is no scratch workspace named `{name}`")
                    }
                    Command::EnterMode(name) if !modes.contains(name) => {
                        format!("there is no mode named `{name}`")
                    }
                    Command::UseLayout(LayoutChoice::Named(name))
                        if !known.layouts.contains(name) =>
                    {
                        format!("`{name}` is not in `keyboard.layouts`")
                    }
                    _ => continue,
                };
                reader.error(path, missing, None);
            }
        };
        let main = self.read_binds(&[], source.binds, source.detailed_binds, &mut check);
        let mut modes = BTreeMap::new();
        for (name, source) in source.modes {
            let path = ["modes", name.as_str()];
            let binds = self.read_binds(&path, source.binds, source.detailed_binds, &mut check);
            let leaves = |command: &Command| {
                matches!(command, Command::LeaveMode)
                    || matches!(command, Command::EnterMode(other) if *other != name)
            };
            let mut commands = binds.iter().flat_map(|bind| bind.commands.iter());
            if source.timeout_ms.is_none() && !commands.any(leaves) {
                let help = "bind a key to `leave_mode` in it, or give it a `timeout_ms`";
                let message = format!("nothing leaves the mode `{name}`");
                self.error(&path, message, Some(help.to_owned()));
            }
            let timeout = source.timeout_ms.map(Duration::from_millis);
            modes.insert(name, Mode { binds, timeout });
        }
        Binds {
            main,
            modes,
            chord_timeout: Duration::from_millis(source.chord_timeout_ms),
        }
    }

    fn read_binds(
        &mut self,
        path: &[&str],
        short: BTreeMap<String, ipc::Action>,
        detailed: BTreeMap<String, SourceBind>,
        check: &mut impl FnMut(&mut Self, &[&str], &[Command]),
    ) -> Vec<Bind> {
        let short = short
            .into_iter()
            .map(|(keys, action)| ("binds", keys, action.into()));
        let detailed = detailed
            .into_iter()
            .map(|(keys, bind)| ("detailed_binds", keys, bind));
        let mut read: Vec<(Bind, Option<SourceSpan>)> = Vec::new();
        for (field, text, source) in short.chain(detailed) {
            let path = [path, &[field, text.as_str()]].concat();
            let keys = match keys::parse(&text, self.main) {
                Ok(keys) => keys,
                Err(error) => {
                    let wanted = self.errors.len() < MAX_SUGGESTIONS;
                    let help = wanted.then(|| error.help()).flatten();
                    self.error(&path, error.message(), help);
                    continue;
                }
            };
            let bind = source.with_keys(keys);
            check(self, &path, &bind.commands);
            let drags = |command: &Command| matches!(command, Command::Drag(_));
            let last = bind.keys.last().map(|stroke| stroke.trigger);
            let is_button = matches!(last, Some(keys::Trigger::Button(_)));
            if !is_button && bind.commands.iter().any(drags) {
                let help = "bind it to a button such as `Mod+MouseLeft`";
                let message = "only a mouse button can drag a window".to_owned();
                self.error(&path, message, Some(help.to_owned()));
            }
            read.push((bind, self.place(&path)));
        }
        self.report_conflicts(&read);
        read.into_iter().map(|(bind, _)| bind).collect()
    }

    /// Reports binds that can never run, because the same keys or the start
    /// of them already do something.
    fn report_conflicts(&mut self, binds: &[(Bind, Option<SourceSpan>)]) {
        let mut sorted: Vec<_> = binds.iter().collect();
        sorted.sort_by_cached_key(|(bind, _)| bind.keys.iter().map(order).collect::<Vec<_>>());
        let mut shorter = None::<&(Bind, Option<SourceSpan>)>;
        for entry in sorted {
            let (bind, place) = entry;
            let Some((first, first_place)) =
                shorter.filter(|(shorter, _)| bind.keys.starts_with(&shorter.keys))
            else {
                shorter = Some(entry);
                continue;
            };
            let message = if first.keys.len() == bind.keys.len() {
                "these keys are bound twice"
            } else {
                "this chord starts with keys that already do something"
            };
            let mut diagnostic = Diagnostic::error("bind", span(place), message);
            if let Some(first) = first_place {
                diagnostic = diagnostic.with_label(Some(first.file), first.span, "the other bind");
            }
            self.push(place, diagnostic);
        }
    }

    fn error(&mut self, path: &[&str], message: String, help: Option<String>) {
        let place = self.place(path);
        let diagnostic = Diagnostic::error("bind", span(&place), message).with_optional_help(help);
        self.push(&place, diagnostic);
    }

    fn push(&mut self, place: &Option<SourceSpan>, diagnostic: Diagnostic) {
        self.errors.push(FileDiagnostic {
            file: place.as_ref().map(|place| place.file),
            diagnostic,
        });
    }

    fn place(&self, path: &[&str]) -> Option<SourceSpan> {
        let path = AttrPath::new(path.iter().copied());
        self.evaluated.spans(&path).into_iter().next()
    }
}

fn span(place: &Option<SourceSpan>) -> stav::Span {
    let nowhere = stav::Span { start: 0, end: 0 };
    place.as_ref().map_or(nowhere, |place| place.span)
}

/// Any order in which equal strokes stand together.
fn order(stroke: &Stroke) -> impl Ord + use<> {
    use keys::Trigger;
    let Modifiers {
        logo,
        alt,
        alt_gr,
        ctrl,
        shift,
    } = stroke.modifiers;
    let trigger = match stroke.trigger {
        Trigger::Symbol(symbol) => (0, symbol.raw()),
        Trigger::Code(code) => (1, code),
        Trigger::Button(code) => (2, code),
        Trigger::Scroll(direction) => (3, direction as u32),
    };
    ([logo, alt, alt_gr, ctrl, shift], trigger)
}

impl SourceBind {
    fn with_keys(self, keys: Vec<Stroke>) -> Bind {
        let commands: Arc<[Command]> = self.run.into_iter().map(Command::from).collect();
        Bind {
            keys,
            repeat: self
                .repeat
                .unwrap_or_else(|| !commands.is_empty() && commands.iter().all(Command::is_step)),
            cooldown: Duration::from_millis(self.cooldown_ms),
            when_locked: self.when_locked,
            inhibitable: self.inhibitable && !commands.iter().any(Command::is_way_out),
            title: self.title,
            commands,
        }
    }
}
