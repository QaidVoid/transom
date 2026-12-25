use stav::MemoryLoader;
use transom_ipc::Difference;

use crate::load::evaluate;

/// What is different in the second configuration.
fn differences(old: &str, new: &str) -> Vec<Difference> {
    let [old, new] = [old, new].map(|text| {
        let loader = MemoryLoader::new().with_file("config/transom.stav", text);
        let config = evaluate(loader, "config/transom.stav".as_ref());
        config.unwrap_or_else(|error| panic!("{error}"))
    });
    old.written.differences(&new.written)
}

fn difference(setting: &str, before: Option<&str>, after: Option<&str>) -> Difference {
    Difference {
        setting: setting.into(),
        before: before.map(Into::into),
        after: after.map(Into::into),
    }
}

#[test]
fn only_what_changed_is_different() {
    let old = r#"layout.border = 2
        binds."Mod+Q" = close_window
        binds."Mod+W" = focus(left)
        env.LANG = "C""#;
    let new = r#"layout.border = 3
        binds."Mod+Q" = close_window
        binds."Mod+W" = focus(right, across_outputs = true)
        binds."Mod+E" = quit()"#;
    let focus = |step, across| format!("focus(step = {step}, across_outputs = {across})");
    let mut found = differences(old, new);
    found.sort_by(|a, b| a.setting.cmp(&b.setting));
    assert_eq!(
        found,
        [
            difference("binds.\"Mod+E\"", None, Some("quit(ask = true)")),
            difference(
                "binds.\"Mod+W\"",
                Some(&focus("left", false)),
                Some(&focus("right", true))
            ),
            difference("env.LANG", Some("\"C\""), None),
            difference("layout.border", Some("2"), Some("3")),
        ]
    );
    assert_eq!(differences(old, old), []);
}

#[test]
fn a_rule_in_front_of_others_is_one_difference() {
    let one = r#"rules = [{ windows = [{ app_id = "one" }], live = { tiled_edges = true } }]"#;
    let two = r#"rules = [
        { windows = [{ app_id = "two" }] },
        { windows = [{ app_id = "one" }], live = { tiled_edges = true } },
    ]"#;
    let found = differences(one, two);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].setting, "rules[0]");
    assert_eq!(found[0].before, None);
    let rule = r#"{ windows = [{ app_id = "two" }] }"#;
    assert_eq!(found[0].after.as_deref(), Some(rule));

    let other = one.replace("tiled_edges = true", "tiled_edges = false");
    let edges = difference("rules[0].live.tiled_edges", Some("true"), Some("false"));
    assert_eq!(differences(one, &other), [edges]);
}
