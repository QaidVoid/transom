use super::*;
use crate::load::tests::{error, valid};

#[test]
fn a_panel_rule_is_about_the_whole_name_and_no_exception() {
    let rules = valid(
        r#"panel_rules = [
          { panels = [{ name = "chat.*" }, { name = "mail" }]
            except = [{ name = "chat-bar" }]
            live = { hide_from = streams } }
        ]"#,
    );
    let hide_from = |name| rules.panel_rules.privacy(name).hide_from;
    assert_eq!(hide_from("chat-popup"), HideFrom::Streams);
    assert_eq!(hide_from("mail"), HideFrom::Streams);
    assert_eq!(hide_from("chat-bar"), HideFrom::Nobody);
    assert_eq!(hide_from("mailbox"), HideFrom::Nobody);
}

#[test]
fn the_last_panel_rule_that_says_something_counts() {
    let rules = valid(
        r#"panel_rules = [
          { live = { hide_from = captures, hide_as = nothing } }
          { panels = [{ name = "bar" }], live = { hide_from = nobody } }
        ]"#,
    );
    let bar = rules.panel_rules.privacy("bar");
    assert_eq!(bar.hide_from, HideFrom::Nobody);
    assert_eq!(bar.hide_as, HideAs::Nothing);
    assert_eq!(rules.panel_rules.privacy("dock"), Privacy::STRICTEST);
}

#[test]
fn a_mistake_in_the_name_of_a_panel_is_shown_where_it_is() {
    let text = error("panel_rules = [\n  { panels = [{ name = \"(bar\" }] }\n]");
    assert!(
        text.contains("not a regular expression: unclosed group"),
        "{text}"
    );
    assert!(text.contains(":2:"), "{text}");
}
