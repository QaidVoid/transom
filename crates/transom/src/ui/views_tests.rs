use std::fs;

use transom_config::{Binds, load};

use super::{Group, Listed, columns, groups, stylesheet};

const CONFIG: &str = r#"
binds."Mod+1" = show_workspace(number(1))
binds."Mod+Q" = close_window
binds."Mod+X" = close_window
binds."Mod+Shift+X" = close_window
binds."Mod+K, Mod+T" = spawn(["foot"])
binds."Mod+R" = enter_mode("resize")
bind "Mod+W" { run = [close_window, focus(left)], title = "Get rid of it" }
mode resize { binds."Escape" = leave_mode }
"#;

fn configured(name: &str, text: &str) -> Binds {
    let directory = std::env::temp_dir().join(name);
    fs::create_dir_all(&directory).expect("the directory for tests can be written");
    let path = directory.join("transom.stav");
    fs::write(&path, text).expect("the directory for tests can be written");
    load(&path).unwrap_or_else(|error| panic!("{error}")).binds
}

fn lines(groups: &[Group]) -> Vec<String> {
    let lines = groups.iter().flat_map(|group| {
        group.binds.iter().map(|bind| {
            let mut keys: Vec<_> = bind.keys.iter().map(|keys| keys.join("+")).collect();
            keys.extend(bind.others.iter().map(|key| format!("or {key}")));
            format!("{}: {} = {}", group.name, keys.join(", "), bind.text)
        })
    });
    lines.collect()
}

#[test]
fn the_list_has_every_bind_once_below_what_it_is_about() {
    let groups = groups(&configured("the_list_has_every_bind", CONFIG));
    let expected = [
        "Programs: Super+K, Super+T = Run foot",
        "Windows: Super+Q, or X = Close the window",
        "Windows: Super+Shift+X = Close the window",
        "Windows: Super+W = Get rid of it",
        "Workspaces: Super+1 = Show workspace 1",
        "Session: Super+R = Enter the mode resize",
        "In the mode resize: Escape = Leave the mode",
    ];
    assert_eq!(lines(&groups), expected);
    for count in 1..=4 {
        let columns = columns(groups.clone(), count);
        assert!(columns.len() <= count, "{count}");
        assert_eq!(columns.concat(), groups, "{count}");
    }
}

#[test]
fn every_rule_of_the_stylesheet_is_understood() {
    let sheet = stylesheet();
    assert!(sheet.diagnostics().is_empty(), "{:?}", sheet.diagnostics());
}

#[test]
fn the_list_is_as_low_as_possible() {
    let group = |count: usize| Group {
        name: String::new(),
        binds: vec![
            Listed {
                keys: Vec::new(),
                others: Vec::new(),
                text: String::new(),
            };
            count
        ],
    };
    let groups = [10, 4, 4, 10, 1, 1].map(group).to_vec();
    let columns = columns(groups, 3);
    assert_eq!(columns.len(), 3);
    let binds = |column: &Vec<Group>| column.iter().map(|it| it.binds.len()).sum::<usize>();
    assert_eq!(columns.iter().map(binds).max(), Some(14));
}
