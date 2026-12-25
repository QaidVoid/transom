//! What other people may not see in recordings and pictures of the session.

use serde::Deserialize;
use stav::{Evaluated, FileDiagnostic};

use crate::rules::{Collected, Patterns, replace};

/// Who cannot see something. The later ones include those before them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HideFrom {
    /// Everybody can see it.
    #[default]
    Nobody,
    /// Programs that record the session or take pictures of it.
    Streams,
    /// Also the pictures that Transom itself takes for the user.
    Captures,
}

/// What is there instead of something that is hidden.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HideAs {
    /// A plain area of the same size.
    #[default]
    Box,
    /// Whatever lies below it.
    Nothing,
}

/// Who can see something, and what the others see.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Privacy {
    /// Who cannot see it.
    pub hide_from: HideFrom,
    /// What these see instead.
    pub hide_as: HideAs,
}

impl Privacy {
    /// For something about which nothing is known, so that it is safe in any
    /// case.
    pub const STRICTEST: Self = Self {
        hide_from: HideFrom::Captures,
        hide_as: HideAs::Nothing,
    };
}

/// The rules for panels, in their order.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelRules {
    rules: Vec<Rule>,
    names: Patterns,
}

/// The numbers are places in the pattern set.
#[derive(Debug, Clone, PartialEq)]
struct Rule {
    panels: Vec<Option<usize>>,
    except: Vec<Option<usize>>,
    live: Living,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Living {
    hide_from: Option<HideFrom>,
    hide_as: Option<HideAs>,
}

impl PanelRules {
    /// Who can see a panel with this name. This tries every pattern, so keep the
    /// result.
    pub fn privacy(&self, name: &str) -> Privacy {
        let names = self.names.matches(name);
        let fits = |fit: &Option<usize>| fit.is_none_or(|index| names.matched(index));
        let (mut hide_from, mut hide_as) = (None, None);
        for rule in &self.rules {
            let is_about = rule.panels.is_empty() || rule.panels.iter().any(fits);
            if is_about && !rule.except.iter().any(fits) {
                replace(&mut hide_from, &rule.live.hide_from);
                replace(&mut hide_as, &rule.live.hide_as);
            }
        }
        Privacy {
            hide_from: hide_from.unwrap_or_default(),
            hide_as: hide_as.unwrap_or_default(),
        }
    }
}

/// A rule in the shape of the prelude.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    panels: Vec<SourceMatch>,
    except: Vec<SourceMatch>,
    live: Living,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceMatch {
    name: Option<String>,
}

/// Reads the rules and compiles their patterns. The result is only usable
/// when there is no error.
pub(crate) fn read(
    sources: Vec<Source>,
    evaluated: &Evaluated,
    errors: &mut Vec<FileDiagnostic>,
) -> PanelRules {
    let mut names = Collected::default();
    let mut rules = Vec::with_capacity(sources.len());
    for (index, source) in sources.into_iter().enumerate() {
        let rule = index.to_string();
        let mut read = |field: &str, matches: Vec<SourceMatch>| {
            let matches = matches.into_iter().enumerate();
            matches
                .map(|(index, source)| {
                    let path = ["panel_rules", &rule, field, &index.to_string(), "name"];
                    names.add(source.name, path)
                })
                .collect()
        };
        rules.push(Rule {
            panels: read("panels", source.panels),
            except: read("except", source.except),
            live: source.live,
        });
    }
    PanelRules {
        rules,
        names: names.compile(evaluated, errors),
    }
}

#[cfg(test)]
#[path = "privacy_tests.rs"]
mod tests;
