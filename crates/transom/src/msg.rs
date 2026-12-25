//! `transom msg`, which asks a running session for something.

use std::{
    error::Error,
    ffi::OsString,
    fmt::{self, Display},
    io::{self, ErrorKind, Write},
};

use serde_json::Value;
use transom_ipc::{
    Affected, Answer, Bind, Client, Counters, Device, Difference, Event, Mode, Output, Panel, Pin,
    Preview, Request, State, Turn, Window, Workspace,
};

const HELP: &str = "\
Usage: transom msg [--json] QUESTION
       transom msg [--window ID] do ACTION
       transom msg reload

Asks the session that this program runs in for something.

Questions:
  outputs       The monitors, with the names that the configuration can use
  devices       The input devices, with the names that `device` can use
  workspaces    The workspaces
  windows       The windows
  panels        The panels, wallpapers and other surfaces outside of windows
  binds         What the keys do
  counters      What became of the frames of each output
  state         Everything except binds and counters
  pick          The window that you click on, or none after Escape
  events        The state, and then every change until the session ends

Commands:
  do ACTION     Does what a bind can do, such as `transom msg do 'focus(left)'`
  preview FILE  Says what would change with the configuration in FILE
  reload        Reads the configuration again, and says what is wrong with it

Options:
      --json       Prints JSON, with one value on each line
      --window ID  Does it with this window instead of the focused one
  -h, --help       Prints this text
";

/// Asks for what the arguments say, and prints the answer.
pub(crate) fn run(mut arguments: impl Iterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let (mut is_json, mut window, mut request) = (false, None, None);
    while let Some(argument) = arguments.next() {
        let argument = argument.to_str().ok_or("an argument is not valid text")?;
        match argument {
            "-h" | "--help" => return Ok(io::stdout().write_all(HELP.as_bytes())?),
            "--json" => is_json = true,
            "--window" => {
                let id = arguments.next();
                let id = id.and_then(|id| id.to_str()?.parse().ok());
                window = Some(id.ok_or("`--window` needs the number of a window")?);
            }
            _ if request.is_some() => {
                return Err(format!("{argument:?} is too much, see `transom msg --help`").into());
            }
            "do" => {
                let action = arguments.next().ok_or("`do` needs an action")?;
                let action = action.to_str().ok_or("the action is not valid text")?;
                let action = transom_config::action(action)
                    .map_err(|error| format!("this is no action\n{error}"))?;
                request = Some(Request::Do {
                    action,
                    window: None,
                });
            }
            "preview" => {
                let path = arguments.next().ok_or("`preview` needs a file")?;
                let path = std::path::absolute(path)?;
                request = Some(Request::Preview { path });
            }
            name => request = Some(question(name)?),
        }
    }
    let mut request = request.ok_or("a question is missing, see `transom msg --help`")?;
    if window.is_some() {
        match &mut request {
            Request::Do { window: about, .. } => *about = window,
            _ => return Err("`--window` belongs to `do`".into()),
        }
    }
    let mut client = Client::connect()?;
    let answer = client.ask(&request)?;
    let result = print(&answer, is_json).and_then(|()| match request {
        Request::Events => follow(&mut client, is_json),
        _ => Ok(()),
    });
    match result {
        Err(error) if is_broken_pipe(&*error) => Ok(()),
        result => result,
    }
}

fn question(name: &str) -> Result<Request, String> {
    Ok(match name {
        "outputs" => Request::Outputs,
        "devices" => Request::Devices,
        "workspaces" => Request::Workspaces,
        "windows" => Request::Windows,
        "panels" => Request::Panels,
        "binds" => Request::Binds,
        "counters" => Request::Counters,
        "state" => Request::State,
        "events" => Request::Events,
        "reload" => Request::Reload,
        "pick" => Request::PickWindow,
        _ => {
            return Err(format!(
                "unknown question {name:?}, see `transom msg --help`"
            ));
        }
    })
}

/// Whether nobody reads the output any more.
fn is_broken_pipe(error: &(dyn Error + 'static)) -> bool {
    let error = error.downcast_ref::<io::Error>();
    error.is_some_and(|error| error.kind() == ErrorKind::BrokenPipe)
}

fn follow(client: &mut Client, is_json: bool) -> Result<(), Box<dyn Error>> {
    let mut state = State::default();
    loop {
        let event = match client.next_event() {
            Err(transom_ipc::Error::Closed) => return Ok(()),
            event => event?,
        };
        let mut out = io::stdout().lock();
        if is_json {
            serde_json::to_writer(&mut out, &event).map_err(io::Error::from)?;
            writeln!(out)?;
        } else {
            write!(out, "{}", Told(&event, &state))?;
        }
        out.flush()?;
        state.apply(event);
    }
}

fn print(answer: &Answer, is_json: bool) -> Result<(), Box<dyn Error>> {
    let mut out = io::stdout().lock();
    if is_json {
        if let Value::Object(answer) = serde_json::to_value(answer)? {
            for value in answer.values() {
                writeln!(out, "{value}")?;
            }
        }
        return Ok(());
    }
    match answer {
        Answer::Done => {}
        Answer::State(state) => write!(out, "{}", Everything(state))?,
        Answer::Outputs(outputs) => write!(out, "{}", Lines(outputs))?,
        Answer::Devices(devices) => write!(out, "{}", Lines(devices))?,
        Answer::Workspaces(workspaces) => {
            let mut workspaces: Vec<_> = workspaces.iter().collect();
            workspaces.sort_by_key(|workspace| (workspace.is_scratch, workspace.number));
            write!(out, "{}", Lines(&workspaces))?;
        }
        Answer::Preview(preview) => write!(out, "{}", Draft(preview))?,
        Answer::Window(window) => write!(out, "{}", Lines(&[&**window]))?,
        Answer::Windows(windows) => write!(out, "{}", Lines(windows))?,
        Answer::Panels(panels) => write!(out, "{}", Lines(panels))?,
        Answer::Binds(binds) => write!(out, "{}", Lines(binds))?,
        Answer::Counters(counters) => write!(out, "{}", Lines(counters))?,
    }
    Ok(())
}

/// Something that is written for a person.
trait Readable {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}

impl<T: Readable> Readable for &T {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        T::write(self, f)
    }
}

/// Writes each thing on lines of its own.
struct Lines<'a, T>(&'a [T]);

impl<T: Readable> Display for Lines<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for item in self.0 {
            item.write(f)?;
            writeln!(f)?;
        }
        Ok(())
    }
}

/// Writes the names of those that are true, in brackets.
fn marks(f: &mut fmt::Formatter<'_>, marks: &[(bool, &str)]) -> fmt::Result {
    let marks: Vec<_> = marks.iter().filter(|it| it.0).map(|it| it.1).collect();
    if marks.is_empty() {
        return Ok(());
    }
    write!(f, " ({})", marks.join(", "))
}

fn mode(mode: &Mode) -> String {
    format!("{}x{}@{}", mode.width, mode.height, mode.refresh)
}

impl Readable for Output {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.connector)?;
        marks(
            f,
            &[
                (self.is_focused, "focused"),
                (self.is_virtual, "virtual"),
                (self.mode.is_none(), "off"),
            ],
        )?;
        if self.name != self.connector {
            write!(f, "\n  also       {:?}", self.name)?;
        }
        let monitor = [&self.make, &self.model, &self.serial];
        let monitor: Vec<_> = monitor.into_iter().flatten().map(String::as_str).collect();
        if !monitor.is_empty() {
            write!(f, "\n  monitor    {}", monitor.join(" "))?;
        }
        if let Some(present) = &self.mode {
            let area = &self.area;
            write!(f, "\n  mode       {:?}", mode(present))?;
            write!(f, "\n  scale      {}", self.scale)?;
            match self.turn {
                Turn::Upright => {}
                Turn::Left => write!(f, "\n  turned     to the left")?,
                Turn::Around => write!(f, "\n  turned     upside down")?,
                Turn::Right => write!(f, "\n  turned     to the right")?,
            }
            write!(f, "\n  place      {}, {}", area.x, area.y)?;
            write!(f, "\n  size       {}x{}", area.width, area.height)?;
        }
        let modes: Vec<_> = self.modes.iter().map(mode).collect();
        write!(f, "\n  can show   {}", modes.join(" "))
    }
}

impl Readable for Device {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = self.kind.as_deref().unwrap_or("other");
        write!(f, "{kind:<14} {:?}", self.name)
    }
}

impl Readable for Workspace {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.is_scratch {
            true => f.write_str("   ")?,
            false => write!(f, "{:<3}", self.number)?,
        }
        if let Some(name) = &self.name {
            write!(f, " {name:?}")?;
        }
        let layout = format!("{:?}", self.layout).to_lowercase();
        write!(f, " {layout}")?;
        match &self.output {
            Some(output) => write!(f, " on {output}")?,
            None => write!(f, " without an output")?,
        }
        marks(
            f,
            &[
                (self.is_focused, "focused"),
                (self.is_shown && !self.is_focused, "shown"),
                (self.is_kept, "kept"),
                (self.is_scratch, "scratch"),
            ],
        )
    }
}

impl Readable for Window {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:<4} {:?} {:?}", self.id, self.app_id, self.title)?;
        let scratchpad = self.scratchpad.as_ref();
        let scratchpad = scratchpad.map(|name| format!("in the scratchpad {name:?}"));
        let pin = match &self.pin {
            None => "",
            Some(Pin::Output) => "pinned to the output",
            Some(Pin::Everywhere) => "pinned everywhere",
            Some(Pin::Workspaces(_)) => "pinned to workspaces",
        };
        marks(
            f,
            &[
                (self.is_focused, "focused"),
                (self.is_urgent, "urgent"),
                (self.is_floating, "floating"),
                (self.is_maximized, "maximized"),
                (self.is_fullscreen, "fullscreen"),
                (self.is_minimized, "minimized"),
                (scratchpad.is_some(), scratchpad.as_deref().unwrap_or("")),
                (self.pin.is_some(), pin),
            ],
        )
    }
}

impl Readable for Panel {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let layer = format!("{:?}", self.layer).to_lowercase();
        write!(f, "{layer:<11} {:?} on {}", self.name, self.output)
    }
}

impl Readable for Bind {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(mode) = &self.mode {
            write!(f, "[{mode}] ")?;
        }
        let keys: Vec<_> = self.keys.iter().map(|keys| keys.join("+")).collect();
        write!(f, "{:<28} {}", keys.join(" "), self.text)
    }
}

impl Readable for Counters {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} drawn, {} direct, {} skipped, {} refused, {} missed",
            self.output, self.drawn, self.direct, self.skipped, self.refused, self.missed
        )
    }
}

/// What another configuration would change.
struct Draft<'a>(&'a Preview);

impl Display for Draft<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Preview { settings, windows } = self.0;
        if settings.is_empty() && windows.is_empty() {
            return writeln!(f, "nothing would change");
        }
        write!(f, "{}", Lines(settings))?;
        for window in windows {
            let Affected {
                id, app_id, title, ..
            } = window;
            write!(
                f,
                "\nwindow {id} {app_id:?} {title:?}\n{}",
                Lines(&window.settings)
            )?;
        }
        Ok(())
    }
}

impl Readable for Difference {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.setting)?;
        let lines = [("-", &self.before), ("+", &self.after)];
        for (sign, value) in lines {
            if let Some(value) = value {
                write!(f, "\n  {sign} {value}")?;
            }
        }
        Ok(())
    }
}

struct Everything<'a>(&'a State);

impl Display for Everything<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.0;
        write!(f, "Outputs\n{}", Lines(&state.outputs))?;
        write!(f, "\nWorkspaces\n{}", Lines(&state.workspaces))?;
        write!(f, "\nWindows\n{}", Lines(&state.windows))?;
        write!(f, "\nPanels\n{}", Lines(&state.panels))?;
        write!(f, "\nDevices\n{}", Lines(&state.devices))?;
        let keyboard = &state.keyboard;
        let layout = keyboard.layouts.get(keyboard.active);
        writeln!(
            f,
            "\nKeyboard layout {}",
            layout.map_or("unknown", |name| name)
        )?;
        if let Some(mode) = &keyboard.mode {
            writeln!(f, "Mode {mode}")?;
        }
        if let Some(mistakes) = &state.configuration.mistakes {
            writeln!(f, "\nThe configuration has mistakes\n{mistakes}")?;
        }
        Ok(())
    }
}

/// An event, and the state from before it.
struct Told<'a>(&'a Event, &'a State);

impl Display for Told<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(event, before) = self;
        let mut line = |what: &str, thing: &dyn Readable| {
            write!(f, "{what:<18}")?;
            thing.write(f)?;
            writeln!(f)
        };
        match event {
            Event::State(state) => writeln!(f, "{}", Everything(state)),
            Event::Outputs(outputs) => write!(f, "outputs\n{}", Lines(outputs)),
            Event::Workspace(it) => line("workspace", it),
            Event::WorkspaceGone { id } => {
                let gone = before.workspaces.iter().find(|it| it.id == *id);
                gone.map_or(Ok(()), |it| line("workspace gone", it))
            }
            Event::Window(it) => line("window", it),
            Event::WindowGone { id } => {
                let gone = before.windows.iter().find(|it| it.id == *id);
                gone.map_or(Ok(()), |it| line("window gone", it))
            }
            Event::Panels(panels) => write!(f, "panels\n{}", Lines(panels)),
            Event::Devices(devices) => write!(f, "devices\n{}", Lines(devices)),
            Event::Keyboard(keyboard) => {
                let layout = keyboard.layouts.get(keyboard.active);
                let layout = layout.map_or("unknown", |name| name);
                let mode = keyboard.mode.as_deref().unwrap_or("none");
                writeln!(f, "{:<18}layout {layout}, mode {mode}", "keyboard")
            }
            Event::Configuration(it) => match &it.mistakes {
                Some(mistakes) => writeln!(f, "configuration with mistakes\n{mistakes}"),
                None => writeln!(f, "configuration loaded"),
            },
        }
    }
}
