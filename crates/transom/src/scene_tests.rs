use super::*;

fn rectangle(place: i32, length: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((place, place).into(), (length, length).into())
}

/// Every way in which a window with a line around it can lie on the pixels.
fn each_window(mut check: impl FnMut(f64, i32, i32, i32)) {
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        for border in 0..=2 {
            for place in -8..8 {
                for length in 20..28 {
                    check(scale, border, place, length);
                }
            }
        }
    }
}

#[test]
fn the_line_is_on_all_sides_and_the_picture_keeps_its_size() {
    each_window(|scale, border, place, length| {
        let what = format!("{length} at {place} with {border} at {scale}");
        let content = length - 2 * border;
        let inside = rectangle(place + border, content);
        let space = Space::new(rectangle(place, length), inside, scale, false);
        let before = space.inside.loc.x - space.outside.loc.x;
        let after = space.outside.size.w - before - space.inside.size.w;
        assert!(before.min(after) >= border.min(1), "{what}");
        assert!((before - after).abs() <= 1 + border, "{what}");

        let picture = pixel((content, content).into(), scale).x;
        let is_whole = space.inside.size.w == picture;
        assert_eq!(space.is_tight, !is_whole, "{what}");
        assert!(space.inside.size.w >= picture - 1, "{what}");
    });
}

#[test]
fn neighbors_share_their_edge() {
    each_window(|scale, border, place, length| {
        let space = |place| {
            let inside = rectangle(place + border, length - 2 * border);
            Space::new(rectangle(place, length), inside, scale, false).outside
        };
        let (left, right) = (space(place), space(place + length));
        assert_eq!(left.loc.x + left.size.w, right.loc.x);
    });
}

#[test]
fn the_line_of_a_floating_window_is_the_same_on_all_sides() {
    each_window(|scale, border, place, length| {
        let content = length - 2 * border;
        let inside = rectangle(place + border, content);
        let space = Space::new(rectangle(place, length), inside, scale, true);
        let before = space.inside.loc.x - space.outside.loc.x;
        let after = space.outside.size.w - before - space.inside.size.w;
        assert_eq!(before, after);
        assert!(!space.is_tight);
    });
}
