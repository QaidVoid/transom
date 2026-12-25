//! What happens to some windows without being asked for.

use std::time::Duration;

use regex::{RegexSet, RegexSetBuilder, SetMatches};
use serde::Deserialize;
use stav::{AttrPath, Diagnostic, Evaluated, FileDiagnostic, SourceSpan, Span};
use transom_core::{Anchor, Length, OutputIdentity, PinTo, WorkspaceRef};

use transom_ipc as ipc;

use crate::{
    action::InModel,
    privacy::{HideAs, HideFrom},
};

/// How much memory the compiled patterns for one kind of text may take, in
/// bytes. Hundreds of ordinary ones need a few percent of it.
const MAX_COMPILED: usize = 32 * 1024 * 1024;

/// The rules for windows, in their order.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    rules: Vec<Rule>,
    app_ids: Patterns,
    titles: Patterns,
    tags: Patterns,
    /// The windows that scratchpads take, by the names of these.
    scratchpads: Vec<(String, Vec<Fit>)>,
}

#[derive(Debug, Clone, PartialEq)]
struct Rule {
    windows: Vec<Fit>,
    except: Vec<Fit>,
    open: Opening,
    when: SourceState,
    live: Live,
}

/// What a window has to be. The numbers are places in the pattern sets.
#[derive(Debug, Clone, PartialEq)]
struct Fit {
    app_id: Option<usize>,
    title: Option<usize>,
    tag: Option<usize>,
    x11: Option<bool>,
    first: Option<Duration>,
}

/// Regular expressions that are all tried in one pass over a text.
#[derive(Debug, Clone)]
pub(crate) struct Patterns(RegexSet);

impl Patterns {
    pub(crate) fn matches(&self, text: &str) -> SetMatches {
        self.0.matches(text)
    }
}

impl PartialEq for Patterns {
    fn eq(&self, other: &Self) -> bool {
        self.0.patterns() == other.0.patterns()
    }
}

/// What a window says about itself. A text that it did not give is empty.
#[derive(Debug, Clone, Copy, Default)]
pub struct Identity<'a> {
    /// The name of its application.
    pub app_id: &'a str,
    /// Its title.
    pub title: &'a str,
    /// The kind of window that it is for its program.
    pub tag: &'a str,
    /// Whether its program uses X11.
    pub is_x11: bool,
    /// How long after the start of the session it opened.
    pub opened: Duration,
}

/// Where a window is and in which state.
#[derive(Debug, Clone, Copy)]
pub struct Situation<'a> {
    /// What its output is recognized by.
    pub output: &'a str,
    /// What else its output is called.
    pub output_names: &'a [OutputIdentity],
    /// The number of its workspace.
    pub workspace: u32,
    /// The name of its workspace.
    pub workspace_name: Option<&'a str>,
    /// Whether it floats.
    pub is_floating: bool,
    /// Whether it has the focus.
    pub has_focus: bool,
}

/// The rules that are about one window. This holds until its [`Identity`]
/// changes or other rules are loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matching {
    rules: Vec<usize>,
    scratchpads: Vec<usize>,
}

/// How a window opens. A field without a value leaves things as they would be
/// without rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opening {
    /// Where it opens, and the index of the rule that says so.
    pub workspace: Option<(WorkspaceRef, usize)>,
    /// Whether it floats.
    pub is_floating: Option<bool>,
    /// Where it floats.
    pub position: Option<(Anchor, Anchor)>,
    /// Its width.
    pub width: Option<Length>,
    /// Its height.
    pub height: Option<Length>,
    /// Whether it is maximized.
    pub is_maximized: Option<bool>,
    /// Whether it is fullscreen.
    pub is_fullscreen: Option<bool>,
    /// Whether it gets the focus.
    pub focus: Option<bool>,
    /// On which other workspaces it is shown too.
    pub pin: Option<PinTo>,
}

/// What the rules say about a window for now. A field without a value leaves
/// things as they would be without rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Live {
    /// What happens when its program asks for the focus.
    pub focus_requests: Option<FocusRequests>,
    /// Whether it is told that its edges touch others.
    #[serde(rename = "tiled_edges")]
    pub has_tiled_edges: Option<bool>,
    /// Whether what its program copies outlives the program.
    pub keep_clipboard: Option<bool>,
    /// Who draws its edges.
    pub decorations: Option<Decorations>,
    /// Who cannot see it.
    pub hide_from: Option<HideFrom>,
    /// What these see instead.
    pub hide_as: Option<HideAs>,
}

impl Live {
    /// The settings that have another value in `next`.
    pub fn differences(&self, next: &Self) -> impl Iterator<Item = ipc::Difference> {
        let fields = [
            (
                "focus_requests",
                self.focus_requests.map(word),
                next.focus_requests.map(word),
            ),
            (
                "tiled_edges",
                self.has_tiled_edges.map(word),
                next.has_tiled_edges.map(word),
            ),
            (
                "keep_clipboard",
                self.keep_clipboard.map(word),
                next.keep_clipboard.map(word),
            ),
            (
                "decorations",
                self.decorations.map(word),
                next.decorations.map(word),
            ),
            (
                "hide_from",
                self.hide_from.map(word),
                next.hide_from.map(word),
            ),
            ("hide_as", self.hide_as.map(word), next.hide_as.map(word)),
        ];
        let different = fields
            .into_iter()
            .filter(|(_, before, after)| before != after);
        different.map(|(setting, before, after)| ipc::Difference {
            setting: setting.to_owned(),
            before,
            after,
        })
    }
}

/// The name that the configuration has for a value of one word.
fn word(value: impl std::fmt::Debug) -> String {
    format!("{value:?}").to_lowercase()
}

/// Who draws the edges of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decorations {
    /// The compositor, which draws a line around it.
    Server,
    /// The program, usually with a title bar.
    Client,
}

/// What to do when a program asks for the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusRequests {
    /// Give it the focus.
    Allow,
    /// Mark the window.
    Urgent,
    /// Do nothing.
    Ignore,
}

impl Rules {
    /// Finds the rules that are about a window. This tries every pattern, so
    /// keep the result.
    pub fn matching(&self, window: &Identity<'_>) -> Matching {
        let app_ids = self.app_ids.matches(window.app_id);
        let titles = self.titles.matches(window.title);
        let tags = self.tags.matches(window.tag);
        let fits = |fit: &Fit| {
            fit.app_id.is_none_or(|index| app_ids.matched(index))
                && fit.title.is_none_or(|index| titles.matched(index))
                && fit.tag.is_none_or(|index| tags.matched(index))
                && fit.x11.is_none_or(|x11| x11 == window.is_x11)
                && fit.first.is_none_or(|first| window.opened <= first)
        };
        let is_about = |rule: &Rule| {
            (rule.windows.is_empty() || rule.windows.iter().any(fits))
                && !rule.except.iter().any(fits)
        };
        let rules = self.rules.iter().enumerate();
        let scratchpads = self.scratchpads.iter().enumerate();
        Matching {
            rules: rules
                .filter(|(_, rule)| is_about(rule))
                .map(|(index, _)| index)
                .collect(),
            scratchpads: scratchpads
                .filter(|(_, (_, windows))| windows.iter().any(fits))
                .map(|(index, _)| index)
                .collect(),
        }
    }

    /// Whether the scratchpad with this name takes a window of another program
    /// than its own. `matching` has to come from these rules.
    pub fn fits_scratchpad(&self, matching: &Matching, name: &str) -> bool {
        let mut scratchpads = matching.scratchpads.iter();
        scratchpads.any(|index| self.scratchpads.get(*index).is_some_and(|it| it.0 == name))
    }

    /// How a window opens. `matching` has to come from these rules.
    pub fn opening(&self, matching: &Matching) -> Opening {
        let mut opening = Opening::default();
        for rule in self.get(matching) {
            let Opening {
                workspace,
                is_floating,
                position,
                width,
                height,
                is_maximized,
                is_fullscreen,
                focus,
                pin,
            } = &rule.open;
            replace(&mut opening.workspace, workspace);
            replace(&mut opening.is_floating, is_floating);
            replace(&mut opening.position, position);
            replace(&mut opening.width, width);
            replace(&mut opening.height, height);
            replace(&mut opening.is_maximized, is_maximized);
            replace(&mut opening.is_fullscreen, is_fullscreen);
            replace(&mut opening.focus, focus);
            replace(&mut opening.pin, pin);
        }
        opening
    }

    /// What holds for a window as it is now. `matching` has to come from
    /// these rules.
    pub fn live(&self, matching: &Matching, situation: &Situation<'_>) -> Live {
        let mut live = Live::default();
        for rule in self.get(matching) {
            if rule.when.fits(situation) {
                let Live {
                    focus_requests,
                    has_tiled_edges,
                    keep_clipboard,
                    decorations,
                    hide_from,
                    hide_as,
                } = &rule.live;
                replace(&mut live.focus_requests, focus_requests);
                replace(&mut live.has_tiled_edges, has_tiled_edges);
                replace(&mut live.keep_clipboard, keep_clipboard);
                replace(&mut live.decorations, decorations);
                replace(&mut live.hide_from, hide_from);
                replace(&mut live.hide_as, hide_as);
            }
        }
        live
    }

    fn get<'a>(&'a self, matching: &'a Matching) -> impl Iterator<Item = &'a Rule> {
        matching
            .rules
            .iter()
            .filter_map(|index| self.rules.get(*index))
    }
}

pub(crate) fn replace<T: Clone>(old: &mut Option<T>, new: &Option<T>) {
    if new.is_some() {
        old.clone_from(new);
    }
}

/// A rule in the shape of the prelude.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    windows: Vec<SourceMatch>,
    except: Vec<SourceMatch>,
    open: SourceOpening,
    when: SourceState,
    live: Live,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceMatch {
    app_id: Option<String>,
    title: Option<String>,
    tag: Option<String>,
    x11: Option<bool>,
    first_seconds: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceOpening {
    workspace: Option<ipc::WorkspaceRef>,
    floating: Option<bool>,
    position: Option<SourcePosition>,
    width: Option<ipc::Length>,
    height: Option<ipc::Length>,
    maximized: Option<bool>,
    fullscreen: Option<bool>,
    focus: Option<bool>,
    pin: Option<ipc::PinTo>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourcePosition {
    x: ipc::Anchor,
    y: ipc::Anchor,
}

impl SourcePosition {
    pub(crate) fn anchors(self) -> (Anchor, Anchor) {
        (self.x.in_model(), self.y.in_model())
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceState {
    output: Option<String>,
    workspace: Option<SourceWorkspaceName>,
    floating: Option<bool>,
    focused: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum SourceWorkspaceName {
    Number { number: u32 },
    Named { name: String },
}

impl SourceState {
    fn fits(&self, window: &Situation<'_>) -> bool {
        self.output.as_ref().is_none_or(|output| {
            let mut names = window.output_names.iter();
            output == window.output || names.any(|name| name.0 == *output)
        }) && self
            .workspace
            .as_ref()
            .is_none_or(|workspace| match workspace {
                SourceWorkspaceName::Number { number } => *number == window.workspace,
                SourceWorkspaceName::Named { name } => Some(name.as_str()) == window.workspace_name,
            })
            && self
                .floating
                .is_none_or(|floating| floating == window.is_floating)
            && self
                .focused
                .is_none_or(|focused| focused == window.has_focus)
    }
}

/// Patterns of one kind of text, each with its place in the files.
#[derive(Default)]
pub(crate) struct Collected {
    patterns: Vec<String>,
    paths: Vec<[String; 5]>,
}

impl Collected {
    pub(crate) fn add(&mut self, pattern: Option<String>, path: [&str; 5]) -> Option<usize> {
        self.patterns.push(pattern?);
        self.paths.push(path.map(str::to_owned));
        Some(self.patterns.len() - 1)
    }

    pub(crate) fn compile(
        self,
        evaluated: &Evaluated,
        errors: &mut Vec<FileDiagnostic>,
    ) -> Patterns {
        let whole = |pattern: &String| format!(r"\A(?:{pattern})\z");
        let build = |patterns: &[String]| {
            RegexSetBuilder::new(patterns.iter().map(whole))
                .size_limit(MAX_COMPILED)
                .build()
        };
        match build(&self.patterns) {
            Ok(set) => return Patterns(set),
            Err(error) => {
                let before = errors.len();
                for (pattern, path) in self.patterns.iter().zip(&self.paths) {
                    if let Err(error) = regex::Regex::new(pattern) {
                        errors.push(pattern_error(evaluated, path, &error));
                    }
                }
                if let (true, Some(path)) = (errors.len() == before, self.paths.last()) {
                    errors.push(pattern_error(evaluated, path, &error));
                }
            }
        }
        Patterns(RegexSet::empty())
    }
}

fn pattern_error(evaluated: &Evaluated, path: &[String], error: &regex::Error) -> FileDiagnostic {
    let place: Option<SourceSpan> = evaluated.spans(&AttrPath::new(path)).into_iter().next();
    let message = match error {
        regex::Error::CompiledTooBig(_) => {
            "the regular expressions of the rules need too much memory".to_owned()
        }
        other => {
            let text = other.to_string();
            let reason = text.lines().last().unwrap_or_default();
            let reason = reason.trim_start_matches("error: ");
            format!("this is not a regular expression: {reason}")
        }
    };
    let span = place
        .as_ref()
        .map_or(Span { start: 0, end: 0 }, |place| place.span);
    FileDiagnostic {
        file: place.map(|place| place.file),
        diagnostic: Diagnostic::error("rule", span, message),
    }
}

/// Reads the rules and compiles their patterns. The result is only usable
/// when there is no error.
pub(crate) fn read(
    sources: Vec<Source>,
    scratchpads: impl Iterator<Item = (String, Vec<SourceMatch>)>,
    evaluated: &Evaluated,
    errors: &mut Vec<FileDiagnostic>,
) -> Rules {
    let mut app_ids = Collected::default();
    let mut titles = Collected::default();
    let mut tags = Collected::default();
    let mut rules = Vec::with_capacity(sources.len());
    let mut read = |at: [&str; 3], matches: Vec<SourceMatch>| -> Vec<Fit> {
        let matches = matches.into_iter().enumerate();
        matches
            .map(|(index, source)| {
                let index = index.to_string();
                let path = |name| [at[0], at[1], at[2], &index, name];
                Fit {
                    app_id: app_ids.add(source.app_id, path("app_id")),
                    title: titles.add(source.title, path("title")),
                    tag: tags.add(source.tag, path("tag")),
                    x11: source.x11,
                    first: source.first_seconds.map(Duration::from_secs),
                }
            })
            .collect()
    };
    for (index, source) in sources.into_iter().enumerate() {
        let rule = index.to_string();
        rules.push(Rule {
            windows: read(["rules", &rule, "windows"], source.windows),
            except: read(["rules", &rule, "except"], source.except),
            open: source.open.into_opening(index),
            when: source.when,
            live: source.live,
        });
    }
    let scratchpads = scratchpads.map(|(name, windows)| {
        let windows = read(["scratchpads", &name, "windows"], windows);
        (name, windows)
    });
    let scratchpads = scratchpads.collect();
    Rules {
        rules,
        scratchpads,
        app_ids: app_ids.compile(evaluated, errors),
        titles: titles.compile(evaluated, errors),
        tags: tags.compile(evaluated, errors),
    }
}

impl SourceOpening {
    fn into_opening(self, rule: usize) -> Opening {
        Opening {
            workspace: self.workspace.map(|workspace| (workspace.in_model(), rule)),
            is_floating: self.floating,
            position: self.position.map(SourcePosition::anchors),
            width: self.width.map(InModel::in_model),
            height: self.height.map(InModel::in_model),
            is_maximized: self.maximized,
            is_fullscreen: self.fullscreen,
            focus: self.focus,
            pin: self.pin.map(InModel::in_model),
        }
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
