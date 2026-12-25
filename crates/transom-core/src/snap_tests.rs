use super::*;

const PARTS: [Part; 8] = [
    Part::Left,
    Part::Right,
    Part::Upper,
    Part::Lower,
    Part::UpperLeft,
    Part::UpperRight,
    Part::LowerLeft,
    Part::LowerRight,
];

#[test]
fn parts_meet_with_the_gap_between_them_and_fill_the_space() {
    for (area, gap) in [
        (Rect::new(10, 20, 1001, 701), 0),
        (Rect::new(-1925, 33, 1366, 735), 7),
    ] {
        let rects = PARTS.map(|part| part.resolve(area, gap));
        let [
            left,
            right,
            upper,
            lower,
            upper_left,
            upper_right,
            lower_left,
            lower_right,
        ] = rects;
        for (first, second) in [
            (left, right),
            (upper_left, upper_right),
            (lower_left, lower_right),
        ] {
            assert_eq!(first.right() + gap, second.left());
            assert_eq!((first.left(), second.right()), (area.left(), area.right()));
        }
        for (first, second) in [
            (upper, lower),
            (upper_left, lower_left),
            (upper_right, lower_right),
        ] {
            assert_eq!(first.bottom() + gap, second.top());
            assert_eq!((first.top(), second.bottom()), (area.top(), area.bottom()));
        }
        for (half, quarter) in [(left, upper_left), (right, lower_right)] {
            assert_eq!(half.width(), quarter.width());
            assert_eq!(half.height(), area.height());
        }
    }
}

#[test]
fn each_edge_and_corner_of_an_output_has_its_part() {
    let output = Rect::new(1920, 0, 1920, 1080);
    for (x, y, zone) in [
        (1925, 500, Some(Zone::Part(Part::Left))),
        (1925, 200, Some(Zone::Part(Part::UpperLeft))),
        (1925, 1000, Some(Zone::Part(Part::LowerLeft))),
        (3839, 500, Some(Zone::Part(Part::Right))),
        (3839, 0, Some(Zone::Part(Part::UpperRight))),
        (3839, 1079, Some(Zone::Part(Part::LowerRight))),
        (2500, 11, Some(Zone::Maximized)),
        (2500, 1068, Some(Zone::Part(Part::Lower))),
        (2500, 12, None),
        (2500, 1067, None),
        (1932, 200, None),
        (3827, 200, None),
    ] {
        assert_eq!(Zone::at(Point { x, y }, output, 12), zone, "{x} {y}");
    }
}
