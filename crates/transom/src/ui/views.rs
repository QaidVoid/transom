//! The views that Transom itself shows.

use smithay::utils::{Logical, Size as Space};
use smudge::{
    core::{stylesheet::Stylesheet, window::scale},
    prelude::{
        Align, AnyElement, Element, IntoElement, Justify, Panel, Size, button, column, label, px,
        row, scroll,
    },
};
use transom_config::{Bind, Binds, Mistake};

use super::{MARGIN, Notice, Wish, Wishes};
use crate::{modes::Offer, monitors::Refused};

/// How many mistakes are shown at once.
const MAX_MISTAKES: usize = 3;

/// How many letters of a line are shown.
const MAX_LINE: usize = 160;

/// The width of a column of binds, in logical pixels.
const COLUMN: f64 = 380.0;

/// The space between two columns.
const GAP: f64 = 32.0;

/// How much of an output the list of binds leaves free on every side.
const BESIDE: f64 = 40.0;

/// How the views look.
pub(super) fn stylesheet() -> Stylesheet {
    Stylesheet::parse("transom.css", include_str!("style.css"))
}

/// Binds that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Group {
    pub(super) name: String,
    pub(super) binds: Vec<Listed>,
}

/// A bind as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listed {
    /// The names of the keys for each stroke of a chord.
    pub(super) keys: Vec<Vec<String>>,
    /// The names of other keys that do the same in place of the last one.
    pub(super) others: Vec<String>,
    pub(super) text: String,
}

impl From<&Bind> for Listed {
    fn from(bind: &Bind) -> Self {
        Self {
            keys: bind.keys.iter().map(|stroke| stroke.names()).collect(),
            others: Vec::new(),
            text: bind.description(),
        }
    }
}

/// The binds in the order of what they do. Those that differ only in the last
/// key become one.
fn listed<'a>(binds: impl Iterator<Item = &'a Bind>) -> Vec<Listed> {
    let mut binds: Vec<_> = binds.map(Listed::from).collect();
    let modifiers = |bind: &Listed| match &bind.keys[..] {
        [keys] => keys.split_last().map(|(_, held)| held.to_vec()),
        _ => None,
    };
    binds.sort_by_cached_key(|bind| (bind.text.clone(), modifiers(bind)));
    binds.dedup_by(|bind, first| {
        let is_same = bind.text == first.text
            && modifiers(bind).is_some()
            && modifiers(bind) == modifiers(first);
        if is_same {
            first.others.extend(bind.keys[0].pop());
        }
        is_same
    });
    binds
}

/// All binds in groups, first those without a mode.
pub(super) fn groups(binds: &Binds) -> Vec<Group> {
    let mut main: Vec<_> = binds.main.iter().map(|bind| (bind.topic(), bind)).collect();
    main.sort_by_key(|(topic, _)| *topic);
    let main = main.chunk_by(|(a, _), (b, _)| a == b).map(|binds| Group {
        name: binds[0].0.name().to_owned(),
        binds: listed(binds.iter().map(|(_, bind)| *bind)),
    });
    let modes = binds.modes.iter().map(|(name, mode)| Group {
        name: format!("In the mode {name}"),
        binds: listed(mode.binds.iter()),
    });
    main.chain(modes).collect()
}

/// Puts groups into columns, from the left to the right, so that the highest
/// column is as low as possible.
fn columns(groups: Vec<Group>, count: usize) -> Vec<Vec<Group>> {
    let height = |group: &Group| group.binds.len() + 2;
    let is_enough = |limit: usize| {
        let (mut columns, mut filled) = (1, 0);
        for own in groups.iter().map(height) {
            if filled + own > limit {
                columns += 1;
                filled = 0;
            }
            filled += own;
        }
        columns <= count
    };
    let highest = groups.iter().map(height).max().unwrap_or(0);
    let all = groups.iter().map(height).sum();
    let limit = (highest..all)
        .find(|limit| is_enough(*limit))
        .unwrap_or(all);
    let mut columns: Vec<Vec<Group>> = Vec::new();
    let mut filled = 0;
    for group in groups {
        let own = height(&group);
        match columns.last_mut() {
            Some(column) if filled + own <= limit => {
                column.push(group);
                filled += own;
            }
            _ => {
                columns.push(vec![group]);
                filled = own;
            }
        }
    }
    columns
}

/// The width of a line of `count` logical pixels that fills whole physical ones
/// at the scale of the output.
fn line(count: f32) -> f32 {
    let scale = scale();
    (count * scale).round().max(1.0) / scale
}

/// A frame around the content of a view, which leaves space for its shadow.
fn notice(class: &'static str, content: Element<Panel>) -> Element<Panel> {
    column().child(content.class("notice").class(class).border(|| line(1.0)))
}

/// A text on a background of its own.
fn boxed(class: &'static str, text: String) -> Element<Panel> {
    row().class(class).child(label(text))
}

/// The list of all binds on an output with this much space.
pub(super) fn binds(groups: Vec<Group>, room: Space<f64, Logical>) -> Element<Panel> {
    let beside = 2.0 * (BESIDE + MARGIN);
    let count = ((room.w - beside + GAP) / (COLUMN + GAP)).floor();
    let count = (count as usize).clamp(1, 4);
    let height = (room.h - beside - 60.0).max(80.0);
    let list: AnyElement = if groups.is_empty() {
        label("The configuration has no binds.")
            .class("muted")
            .into_any()
    } else {
        let columns = columns(groups, count).into_iter().map(|groups| {
            column()
                .width(px(COLUMN as f32))
                .gap(Size::new(0.0, 18.0))
                .children(groups.into_iter().map(group))
        });
        let columns = row()
            .align_items(Align::Start)
            .gap(Size::new(GAP as f32, 0.0))
            .class("columns")
            .children(columns);
        scroll(columns).max_height(px(height as f32)).into_any()
    };
    let heading = row()
        .justify_content(Justify::SpaceBetween)
        .align_items(Align::Center)
        .child(label("Binds").class("heading"))
        .child(label("Any key hides this list").class("muted"));
    notice("binds", column().child(heading).child(list))
}

fn group(group: Group) -> Element<Panel> {
    column()
        .class("group")
        .child(label(group.name).class("topic"))
        .children(group.binds.into_iter().map(bind))
}

fn bind(bind: Listed) -> Element<Panel> {
    let key = |name| boxed("key", name).border(|| line(1.0));
    let gap = Size::new(4.0, 0.0);
    let strokes = bind.keys.into_iter().map(|keys| {
        let keys = keys.into_iter().map(key);
        row().gap(gap).children(keys)
    });
    let others = bind.others.into_iter().map(|name| {
        let or = label("or").class("muted");
        row()
            .gap(gap)
            .align_items(Align::Center)
            .child(or)
            .child(key(name))
    });
    let keys = row()
        .shrink(0.0)
        .gap(Size::new(if others.len() > 0 { 4.0 } else { 12.0 }, 0.0))
        .children(strokes)
        .children(others);
    row()
        .class("bind")
        .justify_content(Justify::SpaceBetween)
        .align_items(Align::Center)
        .child(label(bind.text).shrink(1.0))
        .child(keys)
}

/// What is wrong in the configuration. A click takes it away.
pub(super) fn mistakes(mistakes: &[Mistake], is_first: bool, wishes: Wishes) -> Element<Panel> {
    let heading = match mistakes.len() {
        0 | 1 => "There is a mistake in the configuration".to_owned(),
        count => format!("There are {count} mistakes in the configuration"),
    };
    let more = mistakes.len().saturating_sub(MAX_MISTAKES);
    let more = (more > 0).then(|| label(format!("{more} more are in the log.")).class("muted"));
    let consequence = match is_first {
        true => "The settings of the first start are used until it is corrected.",
        false => "The settings from before stay in use until it is corrected.",
    };
    let content = column()
        .child(label(heading).class("heading"))
        .children(mistakes.iter().take(MAX_MISTAKES).map(mistake))
        .children(more)
        .child(label(consequence).class("muted"))
        .on_press(move || wishes.borrow_mut().push(Wish::Close(Notice::Mistakes)));
    notice("mistakes", content)
}

/// Which monitors are not as the settings say. A click takes it away.
pub(super) fn refused(refused: &[Refused], wishes: Wishes) -> Element<Panel> {
    let content = column()
        .child(label("Some settings of monitors do not work").class("heading"))
        .children(refused.iter().map(|refused| {
            let instead = match refused.instead {
                Some(Offer {
                    size: (width, height),
                    refresh,
                    ..
                }) => format!(
                    "It shows {width} × {height} at {:.0} Hz instead.",
                    f64::from(refresh) / 1000.0
                ),
                None => "It stays off.".to_owned(),
            };
            column()
                .class("mistake")
                .child(label(refused.connector.clone()).class("place"))
                .child(label(format!("{}.", sentence(&refused.reason.to_string()))))
                .child(label(instead).class("help"))
        }))
        .on_press(move || wishes.borrow_mut().push(Wish::Close(Notice::Mistakes)));
    notice("mistakes", content)
}

fn mistake(mistake: &Mistake) -> Element<Panel> {
    let (line, column_) = mistake.at;
    let place = mistake.file.as_ref();
    let place = place.map(|file| label(format!("{file}:{line}:{column_}")).class("place"));
    let code: String = mistake.line.trim().chars().take(MAX_LINE).collect();
    let code = (!code.is_empty()).then(|| boxed("code", code));
    let help = mistake.help.as_ref();
    let help = help.map(|help| label(sentence(help)).class("help"));
    column()
        .class("mistake")
        .children(place)
        .child(label(sentence(&mistake.message)))
        .children(code)
        .children(help)
}

/// A text with a capital letter at its start.
fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// The question whether to end the session. Escape means no.
pub(super) fn quit(wishes: Wishes) -> Element<Panel> {
    let end = std::rc::Rc::clone(&wishes);
    let stay = button("Stay").border(|| line(2.0)).on_press(move || {
        wishes.borrow_mut().push(Wish::Close(Notice::Quit));
    });
    let end = button("End the session")
        .class("end")
        .border(|| line(2.0))
        .autofocus()
        .on_press(move || end.borrow_mut().push(Wish::Quit));
    let choices = row()
        .class("choices")
        .justify_content(Justify::End)
        .child(stay)
        .child(end);
    let content = column()
        .child(label("End the session?").class("heading"))
        .child(label("All programs that run in it are closed.").class("muted"))
        .child(choices);
    notice("quit", content)
}

#[cfg(test)]
#[path = "views_tests.rs"]
mod tests;
