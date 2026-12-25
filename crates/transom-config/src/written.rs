//! The settings as the user wrote them, to compare two configurations.

use std::fmt::Write;

use stav::{AttrPath, Value, string_literal};
use transom_ipc::Difference;

/// Every setting, with the name and the value that it has in Stav.
#[derive(Debug, Clone, PartialEq)]
pub struct Written(pub(crate) Value);

impl Written {
    /// What is different in `next`, in the order of the settings.
    pub fn differences(&self, next: &Self) -> Vec<Difference> {
        let mut differences = Vec::new();
        compare(&mut Vec::new(), &self.0, &next.0, &mut differences);
        differences
    }
}

fn compare(path: &mut Vec<String>, old: &Value, new: &Value, found: &mut Vec<Difference>) {
    if old == new {
        return;
    }
    match (old, new) {
        (Value::Struct { fields: old, .. }, Value::Struct { fields: new, .. })
        | (Value::Map(old), Value::Map(new)) => compare_fields(path, old, new, found),
        (Value::List(old), Value::List(new)) if [old, new].into_iter().all(|it| has_fields(it)) => {
            compare_items(path, old, new, found);
        }
        _ => found.push(difference(path, Some(old), Some(new))),
    }
}

fn has_fields(list: &[Value]) -> bool {
    list.iter().all(|item| matches!(item, Value::Struct { .. }))
}

fn compare_fields(
    path: &mut Vec<String>,
    old: &[(String, Value)],
    new: &[(String, Value)],
    found: &mut Vec<Difference>,
) {
    let find = |list: &'_ [(String, Value)], name: &str| list.iter().position(|(it, _)| it == name);
    for (name, old) in old {
        path.push(name.clone());
        match find(new, name) {
            Some(index) => compare(path, old, &new[index].1, found),
            None => found.push(difference(path, Some(old), None)),
        }
        path.pop();
    }
    for (name, new) in new.iter().filter(|(name, _)| find(old, name).is_none()) {
        path.push(name.clone());
        found.push(difference(path, None, Some(new)));
        path.pop();
    }
}

/// Compares lists such as that of the rules. What is the same at the start and
/// at the end of both is left out, so one that is added does not change all
/// after it.
fn compare_items(
    path: &mut Vec<String>,
    old: &[Value],
    new: &[Value],
    found: &mut Vec<Difference>,
) {
    let is_same = |(old, new): &(&Value, &Value)| old == new;
    let start = old.iter().zip(new).take_while(is_same).count();
    let (old, new) = (&old[start..], &new[start..]);
    let end = old.iter().rev().zip(new.iter().rev());
    let end = end.take_while(is_same).count();
    let (old, new) = (&old[..old.len() - end], &new[..new.len() - end]);
    let name = path.pop().unwrap_or_default();
    let mut at = |index: usize, action: &mut dyn FnMut(&mut Vec<String>)| {
        path.push(format!("{name}[{}]", start + index));
        action(path);
        path.pop();
    };
    if old.len() == new.len() {
        for (index, (old, new)) in old.iter().zip(new).enumerate() {
            at(index, &mut |path| compare(path, old, new, found));
        }
    } else {
        for (index, old) in old.iter().enumerate() {
            at(index, &mut |path| {
                found.push(difference(path, Some(old), None))
            });
        }
        for (index, new) in new.iter().enumerate() {
            at(index, &mut |path| {
                found.push(difference(path, None, Some(new)))
            });
        }
    }
    path.push(name);
}

fn difference(path: &[String], old: Option<&Value>, new: Option<&Value>) -> Difference {
    let steps: Vec<_> = path.iter().map(|step| step_text(step)).collect();
    Difference {
        setting: steps.join("."),
        before: old.map(text),
        after: new.map(text),
    }
}

/// A step of a path, where the place in a list stays outside of the quotes.
fn step_text(step: &str) -> String {
    let (name, place) = match step.strip_suffix(']').and_then(|it| it.rsplit_once('[')) {
        Some((name, place)) if place.bytes().all(|it| it.is_ascii_digit()) => {
            (name, format!("[{place}]"))
        }
        _ => (step, String::new()),
    };
    format!("{}{place}", AttrPath::new([name]))
}

/// Whether a field with this value is worth a mention.
fn says_something(value: &Value) -> bool {
    match value {
        Value::None => false,
        Value::List(items) | Value::Set(items) => !items.is_empty(),
        Value::Struct { fields, .. } | Value::Map(fields) => {
            fields.iter().any(|(_, value)| says_something(value))
        }
        _ => true,
    }
}

/// The value as one could write it.
fn text(value: &Value) -> String {
    let mut text = String::new();
    write(&mut text, value);
    text
}

fn write(out: &mut String, value: &Value) {
    match value {
        Value::None => out.push_str("none"),
        Value::Bool(it) => push(out, it),
        Value::Int(it) => push(out, it),
        Value::Float(it) => push(out, it),
        Value::Str(it) | Value::Ref(it) | Value::Symbol { text: it, .. } => {
            out.push_str(&string_literal(it));
        }
        Value::Path { rel, .. } => out.push_str(&string_literal(rel)),
        Value::Bytes(bytes) => push(out, format_args!("{} bytes", bytes.len())),
        Value::List(items) | Value::Set(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                out.push_str(if index == 0 { "" } else { ", " });
                write(out, item);
            }
            out.push(']');
        }
        Value::Struct { fields, .. } | Value::Map(fields) => {
            out.push('{');
            for (index, (name, value)) in
                fields.iter().filter(|it| says_something(&it.1)).enumerate()
            {
                out.push_str(if index == 0 { " " } else { ", " });
                push(out, format_args!("{} = ", AttrPath::new([name])));
                write(out, value);
            }
            out.push_str(" }");
        }
        Value::Variant { name, fields, .. } => {
            out.push_str(name);
            if let Some(fields) = fields {
                out.push('(');
                for (index, (name, value)) in fields.iter().enumerate() {
                    out.push_str(if index == 0 { "" } else { ", " });
                    push(out, format_args!("{name} = "));
                    write(out, value);
                }
                out.push(')');
            }
        }
    }
}

fn push(out: &mut String, value: impl std::fmt::Display) {
    let _ = write!(out, "{value}");
}

#[cfg(test)]
#[path = "written_tests.rs"]
mod tests;
