use super::assign;

#[test]
fn monitors_keep_what_drives_them_when_possible() {
    assert_eq!(assign(&[vec![2, 0, 1], vec![1, 0, 2]]), [Some(2), Some(1)]);
}

#[test]
fn a_monitor_makes_room_for_one_with_fewer_choices() {
    let wishes = [vec![0, 1, 2], vec![0, 1], vec![0]];
    assert_eq!(assign(&wishes), [Some(2), Some(1), Some(0)]);
}

#[test]
fn a_monitor_too_many_stays_dark() {
    assert_eq!(
        assign(&[vec![0], vec![0], vec![1]]),
        [Some(0), None, Some(1)]
    );
}
