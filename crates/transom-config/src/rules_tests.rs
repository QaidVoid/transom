use super::*;
use crate::load::tests::{error, valid};

fn rules(text: &str) -> Rules {
    valid(&format!("rules = [\n{text}\n]")).rules
}

fn window<'a>(app_id: &'a str, title: &'a str) -> Identity<'a> {
    Identity {
        app_id,
        title,
        ..Identity::default()
    }
}

/// Whether the only rule is about the window.
fn is_about(rules: &Rules, window: &Identity<'_>) -> bool {
    rules.matching(window).rules == [0]
}

const PLACE: Situation<'_> = Situation {
    output: "DP-1",
    output_names: &[],
    workspace: 3,
    workspace_name: Some("web"),
    is_floating: false,
    has_focus: true,
};

#[test]
fn a_rule_is_about_windows_that_fit_one_description_and_no_exception() {
    let rules = rules(
        r#"{
          windows = [{ app_id = "firefox|zen", title = "Picture.*" }, { app_id = "mpv" }]
          except = [{ title = ".*private.*" }]
        }"#,
    );
    let is_about = |app_id, title| is_about(&rules, &window(app_id, title));
    assert!(is_about("firefox", "Picture-in-Picture"));
    assert!(is_about("zen", "Picture-in-Picture"));
    assert!(is_about("mpv", "a film"));
    assert!(!is_about("firefox", "a page"));
    assert!(!is_about("mpv", "a private film"));
}

#[test]
fn a_pattern_has_to_fit_the_whole_text() {
    let rules = rules(r#"{ windows = [{ app_id = "code|zed" }] }"#);
    assert!(is_about(&rules, &window("code", "")));
    assert!(!is_about(&rules, &window("vscode", "")));
    assert!(!is_about(&rules, &window("zed-preview", "")));
}

#[test]
fn an_empty_pattern_fits_a_window_without_a_name() {
    let rules = rules(r#"{ windows = [{ app_id = "", title = "Drop" }] }"#);
    assert!(is_about(&rules, &window("", "Drop")));
    assert!(!is_about(&rules, &window("other", "Drop")));
}

#[test]
fn a_rule_can_ask_for_the_tag_the_protocol_and_the_time() {
    let rules = rules(r#"{ windows = [{ tag = "main", x11 = true, first_seconds = 30 }] }"#);
    let window = Identity {
        tag: "main",
        is_x11: true,
        opened: Duration::from_secs(30),
        ..Identity::default()
    };
    assert!(is_about(&rules, &window));
    let others = [
        Identity {
            tag: "tool",
            ..window
        },
        Identity {
            is_x11: false,
            ..window
        },
        Identity {
            opened: Duration::from_secs(31),
            ..window
        },
    ];
    for other in others {
        assert!(!is_about(&rules, &other), "{other:?}");
    }
}

#[test]
fn every_choice_about_opening_reaches_the_window() {
    let rules = rules(
        r#"{ open = {
          workspace = named("web")
          floating = true
          position = { x = end(32), y = start(24) }
          width = px(640)
          height = share(0.5)
          maximized = false
          fullscreen = true
          focus = false
          pin = everywhere
        } }"#,
    );
    let expected = Opening {
        workspace: Some((WorkspaceRef::Name("web".into()), 0)),
        is_floating: Some(true),
        position: Some((Anchor::End(32), Anchor::Start(24))),
        width: Some(Length::Pixels(640)),
        height: Some(Length::Share(500_000)),
        is_maximized: Some(false),
        is_fullscreen: Some(true),
        focus: Some(false),
        pin: Some(PinTo::Everywhere),
    };
    let matching = rules.matching(&Identity::default());
    assert_eq!(rules.opening(&matching), expected);
}

#[test]
fn a_later_rule_replaces_only_what_it_says() {
    let rules = rules(
        r#"
        { open = { floating = true, focus = false, workspace = number(1) } },
        { windows = [{ app_id = "a" }], open = { focus = true, workspace = number(2) } },
        { windows = [{ app_id = "b" }], open = { floating = false } },
        "#,
    );
    let opening = rules.opening(&rules.matching(&window("a", "")));
    assert_eq!(opening.is_floating, Some(true));
    assert_eq!(opening.focus, Some(true));
    assert_eq!(opening.workspace, Some((WorkspaceRef::Number(2), 1)));
}

#[test]
fn what_is_live_follows_the_state_of_the_window() {
    let rules = rules(
        r#"
        { live = { focus_requests = allow } },
        { when = { floating = true }, live = { focus_requests = urgent } },
        {
          when = { output = "DP-1", workspace = named("web"), focused = false }
          live = { focus_requests = ignore }
        },
        { when = { workspace = number(4) }, live = { focus_requests = urgent } },
        "#,
    );
    let matching = rules.matching(&Identity::default());
    let requests = |situation| rules.live(&matching, &situation).focus_requests;
    assert_eq!(requests(PLACE), Some(FocusRequests::Allow));
    let floating = Situation {
        is_floating: true,
        ..PLACE
    };
    assert_eq!(requests(floating), Some(FocusRequests::Urgent));
    let away = Situation {
        has_focus: false,
        ..PLACE
    };
    assert_eq!(requests(away), Some(FocusRequests::Ignore));
    let elsewhere = Situation {
        output: "DP-2",
        ..away
    };
    assert_eq!(requests(elsewhere), Some(FocusRequests::Allow));
    let names = [OutputIdentity("DP-1".into())];
    let renamed = Situation {
        output_names: &names,
        ..elsewhere
    };
    assert_eq!(requests(renamed), Some(FocusRequests::Ignore));
    let fourth = Situation {
        workspace: 4,
        workspace_name: None,
        ..away
    };
    assert_eq!(requests(fourth), Some(FocusRequests::Urgent));
}

#[test]
fn a_wrong_pattern_is_reported_at_its_place() {
    let text = error(
        "rules = [\n  { windows = [{ app_id = \"a\" }] },\n  { except = [{ title = \"(b\" }] },\n]",
    );
    assert!(text.contains("transom.stav:3:"), "{text}");
    assert!(
        text.contains("not a regular expression: unclosed group"),
        "{text}"
    );
}

#[test]
fn patterns_that_need_too_much_memory_are_refused() {
    let text = error(r#"rules = [{ windows = [{ title = "((\\w{100}){100}){100}" }] }]"#);
    assert!(text.contains("need too much memory"), "{text}");
}

#[test]
fn a_scratchpad_takes_only_windows_that_fit() {
    let rules = valid(
        r#"
        program chat { command = ["chat"] }
        scratchpad chat { program = "chat", windows = [{ app_id = "Chat" }, { title = "Chat .*" }] }
        scratchpad notes { windows = [{ app_id = "Notes" }] }
        scratchpad any {}
        "#,
    )
    .rules;
    let takes = |app_id, title| {
        let matching = rules.matching(&window(app_id, title));
        ["chat", "notes", "any", "none"].map(|name| rules.fits_scratchpad(&matching, name))
    };
    assert_eq!(takes("Chat", ""), [true, false, false, false]);
    assert_eq!(
        takes("x", "Chat with somebody"),
        [true, false, false, false]
    );
    assert_eq!(takes("Notes", ""), [false, true, false, false]);
    assert_eq!(takes("x", ""), [false; 4]);
}

#[test]
fn mistakes_in_a_scratchpad_are_reported() {
    let text = error("scratchpad a {\n  windows = [{ app_id = \"(b\" }]\n}");
    assert!(text.contains("transom.stav:2:"), "{text}");
    let text = error("scratchpad a { program = \"none\" }");
    assert!(text.contains("not in `programs`"), "{text}");
    let text = error("scratchpad a { width = px(100) }");
    assert!(text.contains("belong together"), "{text}");
}
