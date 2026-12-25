use std::time::Duration;

use smithay::backend::renderer::utils::CommitCounter;

use super::Pace;

const REFRESH: Duration = Duration::from_millis(6);

/// Draws for a second. The picture is another one after each `interval`.
fn play(pace: &mut Pace, start: Duration, interval: Duration) -> Duration {
    let end = start + Duration::from_secs(1);
    let mut now = start;
    while now < end {
        let picture = now.as_nanos() / interval.as_nanos();
        let picture = usize::try_from(picture).expect("there are few pictures");
        pace.follow(CommitCounter::from(picture), now);
        now += REFRESH;
    }
    end
}

#[test]
fn a_video_is_worth_a_plane_while_other_things_change_faster() {
    let mut pace = Pace::default();
    play(&mut pace, Duration::ZERO, Duration::from_millis(42));
    assert!(pace.is_moving());
}

#[test]
fn a_blinking_cursor_is_not_worth_a_plane() {
    let mut pace = Pace::default();
    play(&mut pace, Duration::ZERO, Duration::from_millis(500));
    assert!(!pace.is_moving());
}

#[test]
fn a_video_that_stops_is_not_worth_a_plane_any_more() {
    let mut pace = Pace::default();
    let end = play(&mut pace, Duration::ZERO, Duration::from_millis(42));
    play(&mut pace, end, Duration::from_secs(3600));
    assert!(!pace.is_moving());
}
