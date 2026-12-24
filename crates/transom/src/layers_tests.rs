use arbtest::arbitrary::{Result, Unstructured};

use super::*;

fn output() -> Size<i32, Logical> {
    Size::from((200, 100))
}

/// A panel that is shown with exactly the size that it is asked to have.
fn panel(layer: Layer, anchor: Anchor, size: (i32, i32), zone: i32) -> Wish {
    let mut wish = Wish {
        size: size.into(),
        anchor,
        zone,
        ..Wish::new(layer)
    };
    wish.picture = Some(wish.place(Rectangle::from_size(output())).size);
    wish
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (width, height).into())
}

const WIDE: Anchor = Anchor::LEFT.union(Anchor::RIGHT);
const HIGH: Anchor = Anchor::TOP.union(Anchor::BOTTOM);

#[test]
fn a_panel_takes_space_only_at_an_edge_that_its_anchors_or_its_client_name() {
    let corner = Anchor::TOP | Anchor::LEFT;
    let cases = [
        (Anchor::TOP, None, rect(0, 10, 200, 90)),
        (WIDE | Anchor::BOTTOM, None, rect(0, 0, 200, 90)),
        (HIGH | Anchor::LEFT, None, rect(10, 0, 190, 100)),
        (HIGH | Anchor::RIGHT, None, rect(0, 0, 190, 100)),
        (corner, None, rect(0, 0, 200, 100)),
        (corner, Some(Anchor::TOP), rect(0, 10, 200, 90)),
        (corner, Some(Anchor::LEFT), rect(10, 0, 190, 100)),
        (WIDE, None, rect(0, 0, 200, 100)),
        (WIDE | HIGH, None, rect(0, 0, 200, 100)),
        (Anchor::empty(), None, rect(0, 0, 200, 100)),
    ];
    for (anchor, edge, usable) in cases {
        let wish = Wish {
            edge,
            ..panel(Layer::Top, anchor, (10, 10), 10)
        };
        assert_eq!(arrange(output(), &[wish]).1, usable, "{anchor:?} {edge:?}");
    }
}

#[test]
fn panels_with_a_space_of_their_own_do_not_lie_on_each_other() {
    let top = Anchor::TOP | WIDE;
    let panels = [
        panel(Layer::Background, WIDE | HIGH, (0, 0), -1),
        panel(Layer::Top, WIDE | HIGH, (0, 0), 0),
        panel(Layer::Bottom, HIGH | Anchor::LEFT, (30, 0), 30),
        panel(Layer::Top, top, (0, 10), 10),
        panel(Layer::Top, top, (0, 20), 20),
    ];
    let (places, usable) = arrange(output(), &panels);
    assert_eq!(usable, rect(30, 30, 170, 70));
    assert_eq!(places[0], rect(0, 0, 200, 100));
    assert_eq!(places[1].size, usable.size);
    assert_eq!(places[2], rect(0, 30, 30, 70));
    assert_eq!(places[3], rect(0, 0, 200, 10));
    assert_eq!(places[4], rect(0, 10, 200, 20));
}

#[test]
fn a_margin_counts_only_at_an_edge_that_a_panel_is_anchored_to() {
    let margins = [(5, 7), (3, 4)];
    let place = |anchor| {
        let wish = Wish {
            margins,
            ..panel(Layer::Top, anchor, (20, 10), 10)
        };
        let (places, usable) = arrange(output(), &[wish]);
        (places[0].loc, usable)
    };
    assert_eq!(place(Anchor::TOP), ((90, 3).into(), rect(0, 13, 200, 87)));
    let end = Anchor::BOTTOM | Anchor::RIGHT;
    assert_eq!(place(end), ((173, 86).into(), rect(0, 0, 200, 100)));
    assert_eq!(place(WIDE).0, (89, 45).into());
}

/// No client can name numbers that break something or that leave the output
/// with less than no space.
fn anything(input: &mut Unstructured<'_>) -> Result<()> {
    let output = Size::from((
        input.int_in_range(1..=LARGEST)?,
        input.int_in_range(1..=100)?,
    ));
    let mut panels = Vec::new();
    while !input.is_empty() {
        let mut number = |least: i32| match input.int_in_range(0..=3)? {
            0 => Ok(least),
            1 => Ok(LARGEST),
            _ => input.int_in_range(least.max(-50)..=50),
        };
        let size = (number(0)?, number(0)?);
        let zone = number(-1)?;
        let margins = [
            (number(-LARGEST)?, number(-LARGEST)?),
            (number(-LARGEST)?, number(-LARGEST)?),
        ];
        let picture = (number(0)?, number(0)?);
        let edges = [Anchor::TOP, Anchor::BOTTOM, Anchor::LEFT, Anchor::RIGHT];
        panels.push(Wish {
            size: size.into(),
            zone,
            margins,
            anchor: Anchor::from_bits_truncate(input.arbitrary()?),
            edge: input.arbitrary::<bool>()?.then_some(*input.choose(&edges)?),
            picture: input.arbitrary::<bool>()?.then_some(picture.into()),
            ..Wish::new(*input.choose(&LAYERS)?)
        });
    }
    let (places, usable) = arrange(output, &panels);
    assert!(Rectangle::from_size(output).contains_rect(usable));
    assert!(usable.size.w >= 0 && usable.size.h >= 0);
    assert!(places.iter().all(|place| !place.is_empty()));
    Ok(())
}

#[test]
fn no_wish_of_a_panel_takes_more_than_the_output() {
    arbtest::arbtest(anything);
}
