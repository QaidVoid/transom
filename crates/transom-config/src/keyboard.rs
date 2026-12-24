//! The layouts of the keyboard and what holding a key does.

use std::{collections::BTreeSet, time::Duration};

use serde::Deserialize;
use stav::{AttrPath, Diagnostic, Evaluated, FileDiagnostic, SourceSpan, Span};
use xkbcommon::xkb::{self, Keycode, Keymap, Keysym};

use crate::matcher::Repeat;

/// The settings of the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyboard {
    /// The layouts in their order, at least one.
    pub layouts: Vec<KeyboardLayout>,
    /// The layouts and options as a keymap in version 1 of the text format of
    /// XKB.
    pub keymap: String,
    /// How long a key is held before it repeats.
    pub repeat_delay: Duration,
    /// How often a held key repeats in a second, at least once.
    pub repeat_rate: u32,
    /// Whether Num Lock is on at the start.
    pub num_lock: bool,
}

/// A layout of the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardLayout {
    /// Its name in the configuration, such as `us(dvorak)`.
    pub name: String,
    /// Whether it writes every letter from `a` to `z` without modifiers.
    pub is_latin: bool,
}

/// Another layout of the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutChoice {
    /// The one after the present one, or the first.
    Next,
    /// The one before the present one, or the last.
    Previous,
    /// The one with this name.
    Named(String),
}

impl Keyboard {
    /// How the keys of binds repeat, which is how all keys do.
    pub fn repeat(&self) -> Repeat {
        Repeat {
            delay: self.repeat_delay,
            interval: Duration::from_secs(1) / self.repeat_rate,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub layouts: Vec<String>,
    options: Vec<String>,
    repeat_delay_ms: u64,
    repeat_rate: u32,
    num_lock: bool,
}

/// Compiles the keymap. The result is only usable when there is no new error.
pub(crate) fn read(
    source: Source,
    evaluated: &Evaluated,
    errors: &mut Vec<FileDiagnostic>,
) -> Keyboard {
    let context = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
    let mut report = |field: &str, index: usize, message: String| {
        let path = AttrPath::new(["keyboard", field, &index.to_string()]);
        errors.push(error(evaluated, &path, message));
    };
    let mut is_usable = true;
    for (index, name) in source.layouts.iter().enumerate() {
        if !is_plain(name, "()") {
            is_usable = false;
            report("layouts", index, unknown_layout(name));
        }
    }
    for (index, option) in source.options.iter().enumerate() {
        if !is_plain(option, ":") {
            is_usable = false;
            report("options", index, format!("`{option}` is not an option"));
        }
    }
    let keymap = is_usable
        .then(|| compile(&context, &source.layouts, &source.options))
        .flatten();
    if is_usable && keymap.is_none() {
        let mut is_explained = false;
        for (index, name) in source.layouts.iter().enumerate() {
            if compile(&context, std::slice::from_ref(name), &[]).is_none() {
                is_explained = true;
                report("layouts", index, unknown_layout(name));
            }
        }
        if !is_explained {
            let message = "these layouts and options do not work together".to_owned();
            report("layouts", 0, message);
        }
    }
    let is_latin = |index| {
        keymap
            .as_ref()
            .is_some_and(|keymap| is_latin(keymap, index))
    };
    let names = (0..).zip(source.layouts);
    Keyboard {
        layouts: names
            .map(|(index, name)| KeyboardLayout {
                name,
                is_latin: is_latin(index),
            })
            .collect(),
        repeat_delay: Duration::from_millis(source.repeat_delay_ms),
        repeat_rate: source.repeat_rate,
        num_lock: source.num_lock,
        keymap: keymap.map_or_else(String::new, |it| {
            it.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
        }),
    }
}

/// Whether a name has only letters, digits, a few signs that names have, and
/// these `others`. Everything else has a meaning of its own for XKB.
fn is_plain(name: &str, others: &str) -> bool {
    let is_plain = |it: char| it.is_ascii_alphanumeric() || "_-./".contains(it);
    !name.is_empty() && name.chars().all(|it| is_plain(it) || others.contains(it))
}

fn unknown_layout(name: &str) -> String {
    format!("there is no keyboard layout named `{name}`")
}

fn compile(context: &xkb::Context, layouts: &[String], options: &[String]) -> Option<Keymap> {
    let split = |name: &str| match name.split_once('(') {
        Some((layout, variant)) => Some((layout.to_owned(), variant.strip_suffix(')')?.to_owned())),
        None => Some((name.to_owned(), String::new())),
    };
    let names: Option<Vec<_>> = layouts.iter().map(|name| split(name)).collect();
    let (layouts, variants): (Vec<_>, Vec<_>) = names?.into_iter().unzip();
    let count = layouts.len();
    Keymap::new_from_names(
        context,
        "",
        "",
        &layouts.join(","),
        &variants.join(","),
        Some(options.join(",")),
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .filter(|keymap| usize::try_from(keymap.num_layouts()) == Ok(count))
}

fn is_latin(keymap: &Keymap, layout: u32) -> bool {
    let codes = keymap.min_keycode().raw()..=keymap.max_keycode().raw();
    let symbols: BTreeSet<Keysym> = codes
        .flat_map(|code| keymap.key_get_syms_by_level(Keycode::new(code), layout, 0))
        .copied()
        .collect();
    ('a'..='z').all(|letter| symbols.contains(&Keysym::from_char(letter)))
}

fn error(evaluated: &Evaluated, path: &AttrPath, message: String) -> FileDiagnostic {
    let place: Option<SourceSpan> = evaluated.spans(path).into_iter().next();
    let span = place
        .as_ref()
        .map_or(Span { start: 0, end: 0 }, |place| place.span);
    FileDiagnostic {
        file: place.map(|place| place.file),
        diagnostic: Diagnostic::error("keyboard", span, message),
    }
}
