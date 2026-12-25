use super::*;
use transom_config::OutputPosition;

fn head(connector: &str, serial: Option<&str>) -> Head {
    Head {
        connector: connector.into(),
        monitor: Monitor {
            make: Some("ABC".into()),
            model: Some("Wide".into()),
            serial: serial.map(Into::into),
        },
        offers: vec![Offer {
            size: (1920, 1080),
            refresh: 60_000,
            is_preferred: true,
            is_interlaced: false,
        }],
        size: (0, 0),
        subpixel: Subpixel::Unknown,
        is_virtual: false,
    }
}

fn monitors(heads: &[Head], settings: &[(&str, OutputSettings)]) -> Monitors {
    let mut monitors = Monitors::default();
    let settings = settings.iter().cloned();
    monitors.configure(&settings.map(|(name, it)| (name.into(), it)).collect());
    monitors.connect(heads.to_vec(), |_| false);
    monitors
}

fn at(connector: &str) -> OutputSettings {
    OutputSettings {
        connector: Some(connector.into()),
        ..OutputSettings::default()
    }
}

fn names(monitors: &Monitors) -> Vec<(String, Vec<String>)> {
    let names = monitors.heads().iter().map(|head| monitors.names(head));
    names
        .map(|names| {
            let others = names.others.into_iter().map(|name| name.0);
            (names.identity.0, others.collect())
        })
        .collect()
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn a_monitor_is_recognized_by_its_data_unless_another_one_has_the_same() {
    let heads = [
        head("DP-1", Some("1")),
        head("DP-2", None),
        head("DP-3", Some("3")),
        head("DP-4", Some("3")),
    ];
    let expected = [
        ("ABC Wide 1", words(&["desk", "DP-1"])),
        ("DP-2", words(&[])),
        ("DP-3", words(&["ABC Wide 3"])),
        ("DP-4", words(&["ABC Wide 3"])),
    ];
    let expected = expected.map(|(identity, others)| (identity.to_owned(), others));
    assert_eq!(names(&monitors(&heads, &[("desk", at("DP-1"))])), expected);
}

#[test]
fn a_monitor_that_is_on_keeps_its_identity_when_its_twin_arrives() {
    let mut monitors = monitors(&[head("DP-1", Some("1"))], &[]);
    let wish = monitors.wishes().remove(0);
    let output = monitors.heads()[0].output(wish.lit.mode);
    let identity = wish.names.identity;
    output.user_data().insert_if_missing(|| identity);
    let lit = wish.lit;
    monitors.shown.push(Shown { lit, output });
    monitors.connect(
        vec![head("DP-1", Some("1")), head("DP-2", Some("1"))],
        |_| false,
    );
    let identities = names(&monitors).into_iter().map(|(identity, _)| identity);
    assert_eq!(identities.collect::<Vec<_>>(), ["ABC Wide 1", "DP-2"]);
}

#[test]
fn a_monitor_that_says_nothing_while_it_sleeps_is_the_same_one() {
    let known = head("DP-1", Some("1"));
    let mut monitors = monitors(std::slice::from_ref(&known), &[]);
    let lit = monitors.wishes().remove(0).lit;
    let output = known.output(lit.mode);
    monitors.shown.push(Shown { lit, output });
    let silent = Head {
        monitor: Monitor::default(),
        offers: Vec::new(),
        ..known.clone()
    };
    monitors.connect(vec![silent.clone()], |_| true);
    assert_eq!(monitors.heads(), [known]);
    monitors.connect(vec![silent.clone()], |_| false);
    assert_eq!(monitors.heads(), [silent]);
}

#[test]
fn monitors_without_a_place_follow_the_furthest_one() {
    let placed = OutputSettings {
        position: Some(OutputPosition { x: 500, y: -40 }),
        scale: 1.5,
        ..at("DP-2")
    };
    let turned = OutputSettings {
        turn: Turn::Left,
        ..at("DP-1")
    };
    let heads = ["DP-1", "DP-2", "DP-3"].map(|connector| head(connector, None));
    let monitors = monitors(&heads, &[("a", placed), ("b", turned)]);
    let places = places(&monitors.wishes(), None).into_iter();
    let places: Vec<_> = places.map(|place| (place.x, place.y)).collect();
    assert_eq!(places, [(1780, 0), (500, -40), (2860, 0)]);
}

#[test]
fn a_scale_is_one_that_programs_can_be_told() {
    let odd = OutputSettings {
        scale: 1.33,
        ..at("DP-1")
    };
    let monitors = monitors(&[head("DP-1", None)], &[("a", odd)]);
    let steps = monitors.wishes()[0].scale * 120.0;
    assert!((steps - 160.0).abs() < 1e-9, "{steps}");
}
