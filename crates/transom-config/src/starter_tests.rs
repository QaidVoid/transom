use stav::{Host, ImportRoot};
use transom_core::{Action, WorkspaceRef};

use super::*;
use crate::{Command, Start, interface, load::evaluate};

fn commands(config: &Config) -> Vec<&Command> {
    let binds = config.binds.main.iter();
    binds.flat_map(|bind| bind.commands.iter()).collect()
}

/// What an editor finds in a configuration, with no more than the interface.
fn problems(text: &str) -> Vec<String> {
    let loader = MemoryLoader::new().with_file("config/transom.stav", text);
    let (host, mut root) =
        Host::from_interface("transom.stav", &interface(), loader).expect("the interface is fine");
    root.entries.push("config/transom.stav".into());
    root.import_roots.push(ImportRoot::new("config"));
    match stav::check(&host, &root) {
        Ok(_) => Vec::new(),
        Err(errors) => errors
            .iter()
            .map(|item| item.diagnostic.message.clone())
            .collect(),
    }
}

#[test]
fn the_first_configuration_can_do_what_one_needs_at_first() {
    let config = Config::starter(&starter(|_| false));
    let commands = commands(&config);
    let has = |wanted: &Command| commands.contains(&wanted);
    assert!(has(&Command::Quit { ask: true }));
    assert!(has(&Command::FreePointer));
    assert!(has(&Command::KeepOutputs));
    assert!(has(&Command::ReturnPointer));
    assert!(has(&Command::Start(Start::Command(vec!["foot".into()]))));
    assert!(has(&Command::Start(Start::Program("launcher".into()))));
    for number in 1..=9 {
        let action = Action::ShowWorkspace(WorkspaceRef::Number(number));
        assert!(has(&Command::Model(action)), "workspace {number}");
    }
}

#[test]
fn the_first_configuration_uses_programs_that_are_installed() {
    for (index, terminal) in TERMINALS.iter().enumerate() {
        let launcher = LAUNCHERS[index];
        let is_installed = |name: &str| [*terminal, launcher].iter().any(|it| it.contains(name));
        let config = Config::starter(&starter(is_installed));
        let command = commands(&config)
            .into_iter()
            .find_map(|command| match command {
                Command::Start(Start::Command(command)) => Some(format!("{command:?}")),
                _ => None,
            });
        assert_eq!(command.as_deref(), Some(*terminal));
        assert_eq!(
            format!("{:?}", config.programs["launcher"].command),
            launcher
        );
    }
}

#[test]
fn the_settings_that_are_only_suggested_have_no_mistakes() {
    let (_, suggested) = TEXT
        .split_once("Some more settings")
        .expect("there are some");
    let lines = suggested.lines().filter_map(|line| line.strip_prefix("# "));
    let settings: Vec<_> = lines.filter(|line| line.contains(" = ")).collect();
    assert!(settings.len() > 5);
    let text = settings.join("\n");
    let path = "built-in/transom.stav";
    let loader = MemoryLoader::new().with_file(path, text);
    evaluate(loader, Path::new(path)).unwrap_or_else(|error| panic!("{error}"));
}

#[test]
fn an_editor_finds_a_misspelled_action_with_the_interface() {
    assert_eq!(problems(TEXT), Vec::<String>::new());
    let problems = problems(&TEXT.replacen("= close_window", "= close_windwo", 1));
    assert!(
        problems
            .iter()
            .any(|problem| problem.contains("close_windwo")),
        "{problems:?}"
    );
}

#[test]
fn the_first_configuration_is_formatted() {
    assert_eq!(stav::format(TEXT).as_deref(), Ok(TEXT));
}
