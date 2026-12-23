use super::Rect;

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
