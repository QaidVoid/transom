//! What is true about the model whatever anybody does with it.

mod random;

use std::collections::BTreeMap;

use arbitrary::Unstructured;

#[test]
fn no_input_breaks_the_model() {
    arbtest::arbtest(|bytes| random::run(bytes).map(|_| ()))
        .size_min(1 << 10)
        .size_max(1 << 14)
        .budget_ms(6_000);
}

#[test]
fn every_pair_of_opposite_actions_restores_the_geometry() {
    let mut undone = BTreeMap::new();
    for seed in 1..=120_u64 {
        let mut last = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let next = || {
            last ^= last << 13;
            last ^= last >> 7;
            last ^= last << 17;
            last.to_be_bytes()[0]
        };
        let bytes: Vec<_> = std::iter::repeat_with(next).take(1 << 12).collect();
        let desk = random::run(&mut Unstructured::new(&bytes));
        for (name, count) in desk.expect("the bytes are enough").undone {
            *undone.entry(name).or_insert(0) += count;
        }
    }
    assert_eq!(undone.len(), 18, "{undone:?}");
}
