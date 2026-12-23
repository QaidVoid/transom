use super::{Axis, Rect, Share, divide};

#[test]
fn extreme_values_give_a_rectangle_that_can_be_calculated_with() {
    for x in [i32::MIN, -1, 0, i32::MAX] {
        for width in [i32::MIN, -1, 0, 1, i32::MAX] {
            let rect = Rect::new(x, x, width, width);
            assert!(rect.width() >= 0 && rect.height() >= 0, "{rect:?}");
            assert_eq!(rect.left() + rect.width(), rect.right());
            assert_eq!(rect.top() + rect.height(), rect.bottom());
        }
    }
}

#[test]
fn parts_and_gaps_cover_the_rectangle_when_there_is_room() {
    for length in 0..80 {
        for gap in [0, 1, 7] {
            for weights in [&[1][..], &[1, 1, 1], &[5, 1, 0, 9], &[u32::MAX, 1]] {
                let rect = Rect::new(-9, 3, length, 5);
                let shares: Vec<_> = weights.iter().copied().map(Share::from).collect();
                let split = rect.split(Axis::Horizontal, gap, &shares);
                let count = weights.len() as i32;
                assert_eq!(split.fits, length >= gap * (count - 1) + count);
                assert!(split.parts.iter().all(|part| part.width() >= 1));
                let gap = if split.fits { gap } else { 0 };
                for pair in split.parts.windows(2) {
                    assert_eq!(pair[0].right() + gap, pair[1].left());
                }
                assert_eq!(split.parts[0].left(), rect.left());
                if split.fits {
                    assert_eq!(split.parts.last().unwrap().right(), rect.right());
                }
            }
        }
    }
}

#[test]
fn a_part_that_needs_more_takes_it_from_the_others() {
    let share = |weight, min| Share {
        weight,
        min: Some(min),
    };
    let equal = [share(1, 500), share(1, 0), share(1, 0)];
    assert_eq!(divide(900, &equal), [500, 200, 200]);
    let chain = [share(6, 0), share(3, 350), share(1, 200)];
    assert_eq!(divide(1000, &chain), [450, 350, 200]);
    assert_eq!(divide(400, &equal), [133, 134, 133]);
}
