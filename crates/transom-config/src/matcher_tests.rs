use transom_core::Action;

use super::*;
use crate::load::tests::valid;

const NONE: Modifiers = Modifiers {
    logo: false,
    alt: false,
    alt_gr: false,
    ctrl: false,
    shift: false,
};
const LOGO: Modifiers = Modifiers { logo: true, ..NONE };

const BINDS: &str = r#"
chord_timeout_ms = 1000
binds."Mod+K, Mod+C" = close_window
binds."Mod+K, Mod+D" = unpin
binds."Mod+Q" = close_window
binds."Mod+L" = focus(right)
binds."Mod+R" = enter_mode("resize")
binds."Mod+MouseLeft" = raise
bind "Mod+ScrollUp" { run = [show_workspace(next)], cooldown_ms = 150 }
bind "XF86AudioMute" { run = [spawn(["mute"])], when_locked = true }
bind "Mod+Escape" { run = [spawn(["escape"])], inhibitable = false }
bind "Mod+X" { run = [] }
mode resize {
  binds."h" = width(by_px(-10))
  binds."Escape" = leave_mode
  timeout_ms = 3000
}
"#;

fn at(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn matcher(text: &str) -> Matcher {
    matcher_of(valid(text).binds)
}

fn matcher_of(binds: Binds) -> Matcher {
    let repeat = Repeat {
        delay: at(400),
        interval: at(40),
    };
    Matcher::new(binds, repeat)
}

/// Presses the key with this symbol, whose code is the symbol too.
fn press(matcher: &mut Matcher, symbol: Keysym, modifiers: Modifiers, now: u64) -> Answer {
    let key = Press::Key {
        code: symbol.raw(),
        symbols: &[symbol],
    };
    matcher.press(key, modifiers, false, at(now))
}

fn release(matcher: &mut Matcher, symbol: Keysym, modifiers: Modifiers) -> bool {
    matcher.release(Held::Key(symbol.raw()), modifiers)
}

fn model(answer: &Answer) -> &Action {
    match answer {
        Answer::Run(commands) => match &commands[..] {
            [Command::Model(action)] => action,
            other => panic!("one action was expected, not {other:?}"),
        },
        other => panic!("an action was expected, not {other:?}"),
    }
}

#[test]
fn a_bind_needs_exactly_its_modifiers() {
    let mut matcher = matcher(BINDS);
    let more = Modifiers {
        shift: true,
        ..LOGO
    };
    assert_eq!(press(&mut matcher, Keysym::q, NONE, 0), Answer::Pass);
    assert_eq!(press(&mut matcher, Keysym::q, more, 1), Answer::Pass);
    let answer = press(&mut matcher, Keysym::q, LOGO, 2);
    assert_eq!(model(&answer), &Action::CloseWindow(None));
}

#[test]
fn the_window_sees_a_release_only_after_its_press() {
    let mut matcher = matcher(BINDS);
    press(&mut matcher, Keysym::a, NONE, 0);
    press(&mut matcher, Keysym::q, LOGO, 1);
    assert!(!release(&mut matcher, Keysym::q, NONE));
    assert!(release(&mut matcher, Keysym::a, NONE));

    let answer = matcher.press(Press::Button(0x110), LOGO, false, at(2));
    assert!(matches!(answer, Answer::Run(_)));
    assert!(!matcher.release(Held::Button(0x110), NONE));
    let answer = matcher.press(Press::Button(0x110), NONE, false, at(3));
    assert_eq!(answer, Answer::Pass);
    assert!(matcher.release(Held::Button(0x110), NONE));
}

#[test]
fn a_symbol_of_the_active_layout_goes_before_one_of_the_latin_layout() {
    let mut matcher =
        matcher("binds.\"a\" = raise\nbinds.\"b\" = lower\nbinds.\"code:50\" = unpin");
    let mut press = |code, symbols: &[Keysym]| {
        let answer = matcher.press(Press::Key { code, symbols }, NONE, false, at(0));
        model(&answer).clone()
    };
    let raise = press(1, &[Keysym::a]);
    let lower = press(2, &[Keysym::b]);
    assert_ne!(raise, lower);
    assert_eq!(press(3, &[Keysym::b, Keysym::a]), lower);
    assert_eq!(press(4, &[Keysym::Cyrillic_ef, Keysym::a]), raise);
    assert_eq!(
        press(50, &[Keysym::a]),
        Action::Pin {
            window: None,
            to: None
        }
    );
}

#[test]
fn a_chord_runs_after_its_last_keys() {
    let mut matcher = matcher(BINDS);
    assert_eq!(press(&mut matcher, Keysym::k, LOGO, 0), Answer::Take);
    assert_eq!(matcher.deadline(), Some(at(1000)));
    assert!(!release(&mut matcher, Keysym::k, LOGO));
    let answer = press(&mut matcher, Keysym::c, LOGO, 900);
    assert_eq!(model(&answer), &Action::CloseWindow(None));
    assert!(!matcher.is_waiting());
    assert_eq!(press(&mut matcher, Keysym::c, LOGO, 950), Answer::Pass);
}

#[test]
fn a_modifier_does_not_end_a_chord_but_another_key_does() {
    let mut matcher = matcher(BINDS);
    press(&mut matcher, Keysym::k, LOGO, 0);
    assert_eq!(press(&mut matcher, Keysym::Super_L, NONE, 1), Answer::Take);
    assert!(matcher.is_waiting());
    assert_eq!(press(&mut matcher, Keysym::q, LOGO, 2), Answer::Take);
    assert!(!matcher.is_waiting());
    let answer = press(&mut matcher, Keysym::q, LOGO, 3);
    assert_eq!(model(&answer), &Action::CloseWindow(None));
}

#[test]
fn a_mode_replaces_the_binds_until_it_ends() {
    let mut matcher = matcher(BINDS);
    press(&mut matcher, Keysym::r, LOGO, 0);
    assert_eq!(matcher.mode(), Some("resize"));
    assert_eq!(press(&mut matcher, Keysym::q, LOGO, 1), Answer::Pass);
    assert!(matches!(
        press(&mut matcher, Keysym::h, NONE, 2),
        Answer::Run(_)
    ));
    release(&mut matcher, Keysym::h, NONE);
    press(&mut matcher, Keysym::Escape, NONE, 3);
    assert_eq!(matcher.mode(), None);
    assert_eq!(press(&mut matcher, Keysym::h, NONE, 4), Answer::Pass);
}

#[test]
fn a_mode_ends_when_no_key_is_pressed_for_a_while() {
    let mut matcher = matcher(BINDS);
    assert!(matcher.set_mode(Some("resize"), at(0)));
    press(&mut matcher, Keysym::a, NONE, 2000);
    assert_eq!(matcher.deadline(), Some(at(5000)));
    matcher.advance(at(4999));
    assert_eq!(matcher.mode(), Some("resize"));
    matcher.advance(at(5000));
    assert_eq!(matcher.mode(), None);
    assert!(!matcher.set_mode(Some("other"), at(5001)));
}

#[test]
fn a_held_key_repeats_until_it_or_its_modifier_is_released() {
    let mut matcher = matcher(BINDS);
    for released in [Keysym::l, Keysym::Super_L] {
        press(&mut matcher, Keysym::l, LOGO, 0);
        assert_eq!(matcher.deadline(), Some(at(400)));
        assert_eq!(matcher.advance(at(399)), None);
        assert!(matcher.advance(at(400)).is_some());
        assert_eq!(matcher.deadline(), Some(at(440)));
        assert!(matcher.advance(at(1000)).is_some());
        assert_eq!(matcher.deadline(), Some(at(1040)));
        release(&mut matcher, Keysym::a, LOGO);
        assert!(matcher.deadline().is_some());
        release(&mut matcher, released, NONE);
        assert_eq!(matcher.deadline(), None);
    }
}

#[test]
fn a_cooldown_swallows_steps_that_come_too_fast() {
    let mut matcher = matcher(BINDS);
    let mut scroll = |now| matcher.press(Press::Scroll(Direction::Up), LOGO, false, at(now));
    assert!(matches!(scroll(0), Answer::Run(_)));
    assert_eq!(scroll(149), Answer::Take);
    assert!(matches!(scroll(150), Answer::Run(_)));
}

#[test]
fn only_binds_that_allow_it_work_while_the_session_is_locked() {
    let mut matcher = matcher(BINDS);
    matcher.set_mode(Some("resize"), at(0));
    matcher.set_locked(true, at(1));
    let mute = Keysym::XF86_AudioMute;
    assert!(matches!(press(&mut matcher, mute, NONE, 2), Answer::Run(_)));
    assert_eq!(press(&mut matcher, Keysym::q, LOGO, 3), Answer::Pass);
    assert_eq!(press(&mut matcher, Keysym::k, LOGO, 4), Answer::Pass);
    matcher.set_locked(false, at(5));
    assert!(matches!(
        press(&mut matcher, Keysym::q, LOGO, 6),
        Answer::Run(_)
    ));
}

#[test]
fn a_window_that_wants_all_keys_gets_those_that_may_be_inhibited() {
    let mut matcher = matcher(BINDS);
    let mut press = |symbol: Keysym| {
        let key = Press::Key {
            code: symbol.raw(),
            symbols: &[symbol],
        };
        matcher.press(key, LOGO, true, at(0))
    };
    assert_eq!(press(Keysym::q), Answer::Pass);
    assert!(matches!(press(Keysym::Escape), Answer::Run(_)));
}

#[test]
fn a_mode_can_be_left_even_when_a_window_wants_all_keys() {
    let mut matcher = matcher(BINDS);
    matcher.set_mode(Some("resize"), at(0));
    let escape = Press::Key {
        code: 9,
        symbols: &[Keysym::Escape],
    };
    let answer = matcher.press(escape, NONE, true, at(1));
    assert!(matches!(answer, Answer::Run(_)));
    assert_eq!(matcher.mode(), None);
}

#[test]
fn a_window_does_not_see_the_release_of_a_key_that_was_taken_before_a_reload() {
    let mut matcher = matcher(BINDS);
    press(&mut matcher, Keysym::q, LOGO, 0);
    let other = matcher_of(valid("").binds);
    matcher.configure(other.binds, other.repeat, at(1));
    assert!(!release(&mut matcher, Keysym::q, LOGO));
    assert_eq!(press(&mut matcher, Keysym::q, LOGO, 2), Answer::Pass);
}

#[test]
fn the_way_out_cannot_be_given_to_a_window() {
    for action in ["toggle_inhibit", "free_pointer"] {
        let bind = format!("bind \"Mod+Escape\" {{ run = [{action}], inhibitable = true }}");
        let mut matcher = matcher_of(valid(&bind).binds);
        assert_eq!(matcher.has_way_out(), action == "toggle_inhibit");
        let escape = Press::Key {
            code: 9,
            symbols: &[Keysym::Escape],
        };
        let answer = matcher.press(escape, LOGO, true, at(0));
        assert!(matches!(answer, Answer::Run(_)), "{action}");
    }
}

#[test]
fn a_bind_without_actions_only_takes_the_keys() {
    let mut matcher = matcher(BINDS);
    let answer = press(&mut matcher, Keysym::x, LOGO, 0);
    assert!(matches!(answer, Answer::Run(commands) if commands.is_empty()));
    assert_eq!(matcher.deadline(), None);
}

/// Presses and releases keys in random orders with random pauses, and
/// compares what a window sees with what it should see.
#[test]
fn a_chord_that_is_not_completed_keeps_its_keys_and_ends() {
    let binds = valid(BINDS).binds;
    arbtest::arbtest(|random| {
        let mut matcher = matcher_of(binds.clone());
        let mut now = 0;
        press(&mut matcher, Keysym::Super_L, NONE, now);
        press(&mut matcher, Keysym::k, LOGO, now);
        assert!(matcher.is_waiting());
        let mut held = vec![(Keysym::Super_L, true), (Keysym::k, false)];
        let mut begun = Some(now);
        for _ in 0..random.int_in_range(1..=60)? {
            now += random.int_in_range(0..=300)?;
            matcher.advance(at(now));
            if begun.is_some_and(|begun| now >= begun + 1000) {
                assert!(!matcher.is_waiting(), "the chord outlived its timeout");
            }
            let keys = [Keysym::Super_L, Keysym::k, Keysym::c, Keysym::a, Keysym::q];
            let key = *random.choose(&keys)?;
            let position = held.iter().position(|(other, _)| *other == key);
            let logo = |held: &[(Keysym, bool)]| Modifiers {
                logo: held.iter().any(|(key, _)| *key == Keysym::Super_L),
                ..NONE
            };
            if let Some(position) = position {
                let (_, seen) = held.remove(position);
                assert_eq!(release(&mut matcher, key, logo(&held)), seen);
                continue;
            }
            let waiting = matcher.is_waiting();
            let answer = press(&mut matcher, key, logo(&held), now);
            if waiting {
                assert_ne!(answer, Answer::Pass, "a key of a chord was passed on");
            }
            if !waiting && matcher.is_waiting() {
                begun = Some(now);
            }
            held.push((key, answer == Answer::Pass));
        }
        matcher.advance(at(now + 1000));
        assert!(!matcher.is_waiting());
        Ok(())
    })
    .size_min(256)
    .size_max(512);
}
