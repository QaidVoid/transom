use super::*;

const VISIBLE: (i32, i32) = (100, 80);

/// All mixes of adjustments that a client can allow.
fn mixes() -> impl Iterator<Item = ConstraintAdjustment> {
    (0..64).map(ConstraintAdjustment::from_bits_truncate)
}

fn visible() -> Rectangle<i32, Logical> {
    Rectangle::from_size(VISIBLE.into())
}

/// Where a popup could begin on one axis when it opens next to an area of 10
/// that begins at `at`: on the side that `direction` names, and on the other.
fn sides(at: i32, length: i32, direction: i32) -> [i32; 2] {
    let side = |direction| match direction {
        -1 => at - length,
        0 => at + 5 - length / 2,
        _ => at + 10,
    };
    [side(direction), side(-direction)]
}

/// Whether what the client allows is enough to make an axis wholly visible.
fn can_fit(sides: [i32; 2], length: i32, space: i32, [flip, slide, resize]: [bool; 3]) -> bool {
    let sides = &sides[..if flip { 2 } else { 1 }];
    sides.iter().any(|start| {
        let fits = *start >= 0 && start + length <= space;
        let touches = start + length > 0 && *start < space;
        fits || (slide && (length <= space || resize)) || (resize && touches)
    })
}

#[test]
fn a_popup_is_wholly_visible_whenever_its_client_allows_enough() {
    let places = [-300, -5, 0, 20, 45, 75, 90, 95, 300];
    let lengths = [16, 60, 120];
    for allowed in mixes() {
        let has = |flag| allowed.contains(flag);
        let flags_x = [
            has(ConstraintAdjustment::FlipX),
            has(ConstraintAdjustment::SlideX),
            has(ConstraintAdjustment::ResizeX),
        ];
        let flags_y = [
            has(ConstraintAdjustment::FlipY),
            has(ConstraintAdjustment::SlideY),
            has(ConstraintAdjustment::ResizeY),
        ];
        for (index, side) in (0..9).zip([
            (0, 0),
            (0, -1),
            (0, 1),
            (-1, 0),
            (1, 0),
            (-1, -1),
            (-1, 1),
            (1, -1),
            (1, 1),
        ]) {
            for ((x, y), (width, height)) in places
                .iter()
                .flat_map(|x| places.iter().map(move |y| (*x, *y)))
                .flat_map(|at| lengths.map(|width| (at, (width, 60))))
            {
                let positioner = PositionerState {
                    rect_size: (width, height).into(),
                    anchor_rect: Rectangle::new((x, y).into(), (10, 10).into()),
                    anchor_edges: Anchor::try_from(index).expect("there are nine sides"),
                    gravity: Gravity::try_from(index).expect("there are nine sides"),
                    constraint_adjustment: allowed,
                    ..PositionerState::default()
                };
                let place = fit(positioner, Some(visible()));
                let can = can_fit(sides(x, width, side.0), width, VISIBLE.0, flags_x)
                    && can_fit(sides(y, height, side.1), height, VISIBLE.1, flags_y);
                let is_wrong = visible().contains_rect(place) != can;
                assert!(!is_wrong, "{positioner:?} was placed at {place:?}");
                if allowed.is_empty() {
                    let at = (sides(x, width, side.0)[0], sides(y, height, side.1)[0]);
                    assert_eq!(place, Rectangle::new(at.into(), (width, height).into()));
                }
                if !flags_x[2] {
                    assert_eq!(place.size.w, width);
                }
                if !flags_y[2] {
                    assert_eq!(place.size.h, height);
                }
            }
        }
    }
}

#[test]
fn numbers_that_nobody_can_mean_do_no_harm() {
    let all = ConstraintAdjustment::from_bits_truncate(63);
    for far in [i32::MIN, i32::MAX] {
        let positioner = PositionerState {
            rect_size: (i32::MAX, 0).into(),
            anchor_rect: Rectangle::new((far, far).into(), (i32::MAX, i32::MAX).into()),
            offset: (far, far).into(),
            constraint_adjustment: all,
            ..PositionerState::default()
        };
        let place = fit(sane(positioner), Some(visible()));
        assert!(place.size.w > 0 && place.size.h > 0);
        fit(sane(positioner), None);
    }
}
