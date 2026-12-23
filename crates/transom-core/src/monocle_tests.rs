use super::*;
use crate::layout::tests::{arrangement, exercise, infos, plan_of};

#[test]
fn a_monocle_shows_one_window_and_cycles_through_the_rest() {
    let (mut monocle, windows) = exercise(Monocle::default());
    let all = infos(&windows);
    let input = arrangement(&all, windows[0]);
    let mut seen = Vec::new();
    let mut shown = windows[0];
    for _ in 0..windows.len() {
        monocle.command(&LayoutCommand::Reveal(shown), &input);
        let plan = plan_of(&monocle, &input);
        let visible: Vec<_> = plan.placements.iter().filter(|p| p.is_visible).collect();
        assert_eq!(visible.len(), 1);
        assert_eq!((visible[0].window, visible[0].rect), (shown, input.area));
        seen.push(shown);
        let next = Step::Toward(Direction::Right);
        shown = monocle.neighbor(&plan, shown, next).unwrap();
    }
    assert_eq!((seen, shown), (windows.clone(), windows[0]));

    let plan = plan_of(&monocle, &input);
    let back = Step::Toward(Direction::Left);
    assert_eq!(monocle.neighbor(&plan, shown, back), Some(windows[3]));

    let without_the_shown_one = arrangement(&all[..3], windows[0]);
    let plan = plan_of(&monocle, &without_the_shown_one);
    assert!(plan.placement(windows[0]).unwrap().is_visible);
}
