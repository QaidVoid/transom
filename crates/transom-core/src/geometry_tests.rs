use super::{Axis, Rect};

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
                let split = rect.split(Axis::Horizontal, gap, weights);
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
