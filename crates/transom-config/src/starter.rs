//! The configuration of somebody who has not written one yet.

use std::path::Path;

use stav::MemoryLoader;

use crate::{Config, load::evaluate};

const TEXT: &str = include_str!("starter.stav");

/// The terminals to choose from. The first one is in the text.
const TERMINALS: [&str; 6] = [
    r#"["foot"]"#,
    r#"["ghostty"]"#,
    r#"["kitty"]"#,
    r#"["alacritty"]"#,
    r#"["wezterm"]"#,
    r#"["konsole"]"#,
];

/// The launchers to choose from. The first one is in the text.
const LAUNCHERS: [&str; 6] = [
    r#"["fuzzel"]"#,
    r#"["wofi", "--show", "drun"]"#,
    r#"["tofi-drun", "--drun-launch=true"]"#,
    r#"["wmenu-run"]"#,
    r#"["bemenu-run"]"#,
    r#"["rofi", "-show", "drun"]"#,
];

/// The text of a configuration to begin with. It uses a terminal and a launcher
/// that `is_installed`, if there is one of those that it knows.
pub fn starter(is_installed: impl Fn(&str) -> bool) -> String {
    let name = |command: &str| command.split('"').nth(1).map(str::to_owned);
    let found = |commands: &[&'static str]| {
        let mut commands = commands.iter().copied();
        commands.find(|command| name(command).is_some_and(|name| is_installed(&name)))
    };
    let mut text = TEXT.to_owned();
    for commands in [TERMINALS, LAUNCHERS] {
        if let Some(command) = found(&commands) {
            text = text.replacen(commands[0], command, 1);
        }
    }
    text
}

impl Config {
    /// The settings of a text that [`starter`] made.
    ///
    /// # Panics
    ///
    /// Panics when the text has a mistake.
    pub fn starter(text: &str) -> Self {
        let path = "built-in/transom.stav";
        evaluate(MemoryLoader::new().with_file(path, text), Path::new(path))
            .unwrap_or_else(|error| panic!("the first configuration does not work: {error}"))
    }
}

#[cfg(test)]
#[path = "starter_tests.rs"]
mod tests;
