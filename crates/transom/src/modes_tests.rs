use transom_config::OutputMode;

use super::{Offer, best, wanted};

/// What a monitor for 170 Hz offers. The one that it prefers is the slowest at
/// its size.
fn offers() -> Vec<Offer> {
    let offer = |size, refresh| Offer {
        size,
        refresh,
        is_preferred: false,
        is_interlaced: false,
    };
    vec![
        Offer {
            is_preferred: true,
            ..offer((2560, 1440), 59_951)
        },
        offer((2560, 1440), 169_900),
        offer((2560, 1440), 143_970),
        offer((3840, 2160), 60_000),
        Offer {
            is_interlaced: true,
            ..offer((1920, 1080), 200_000)
        },
        offer((1920, 1080), 60_000),
        offer((1920, 1080), 119_880),
    ]
}

fn mode(width: u16, height: u16, refresh: Option<f64>) -> OutputMode {
    OutputMode {
        width,
        height,
        refresh,
    }
}

#[test]
fn a_monitor_shows_its_preferred_size_as_often_as_it_can() {
    assert_eq!(best(&offers()), Some(1));
}

#[test]
fn a_monitor_that_prefers_nothing_shows_its_first_size() {
    let offers = &offers()[4..];
    assert_eq!(best(offers), Some(2));
    assert_eq!(best(&[]), None);
}

#[test]
fn a_monitor_that_only_offers_half_pictures_still_shows_something() {
    assert_eq!(best(&offers()[4..5]), Some(0));
}

#[test]
fn a_wanted_refresh_rate_may_be_rounded() {
    let wanted = |refresh| wanted(&offers(), mode(2560, 1440, Some(refresh)));
    assert_eq!(wanted(170.0), Some(1));
    assert_eq!(wanted(144.0), Some(2));
    assert_eq!(wanted(60.0), Some(0));
    assert_eq!(wanted(100.0), None);
}

#[test]
fn a_wanted_size_without_a_refresh_rate_takes_the_highest() {
    assert_eq!(wanted(&offers(), mode(1920, 1080, None)), Some(6));
    assert_eq!(wanted(&offers(), mode(1280, 720, None)), None);
}
