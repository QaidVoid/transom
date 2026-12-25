//! Programs change the colors of outputs, and nothing of that stays behind.

use std::{io::pipe, os::fd::AsFd, time::Duration};

use transom_config::Config;
use transom_test::{ClientId, ColorControl, Harness, OutputId, VirtualMonitor};

const STEPS: usize = 256;

fn start() -> (Harness, OutputId) {
    let mut harness = Harness::on_monitors(&[monitor("DP-1")], &Config::default());
    harness.show();
    let output = harness.first_output();
    (harness, output)
}

fn monitor(connector: &str) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.into(),
        serial: Some(connector.into()),
        modes: vec![(100, 80, 60_000)],
    }
}

/// Colors with less blue.
fn warm(blue: u16) -> Vec<u16> {
    (0..3 * STEPS)
        .map(|place| match place / STEPS {
            2 => blue,
            _ => u16::MAX,
        })
        .collect()
}

/// A program that asked for control over the colors of the first output.
fn night_light(harness: &mut Harness) -> (ClientId, ColorControl) {
    let client = harness.connect();
    let control = harness[client].control_colors(0);
    harness.settle();
    (client, control)
}

#[test]
fn colors_that_a_program_changed_are_normal_again_when_it_ends() {
    let ends: [fn(&mut Harness, ClientId, ColorControl); 2] = [
        |harness, client, control| harness[client].release_colors(control),
        |harness, client, _| harness[client].crash(),
    ];
    for end in ends {
        let (mut harness, output) = start();
        let (client, control) = night_light(&mut harness);
        assert_eq!(harness[client].color_steps(control), Some(256));
        assert_eq!(harness.colors(output), None);
        for blue in [500, 300] {
            harness[client].set_colors(control, &warm(blue));
            harness.show();
            assert_eq!(harness.colors(output), Some(warm(blue)));
        }
        end(&mut harness, client, control);
        harness.show();
        assert_eq!(harness.colors(output), None);
        let (next, control) = night_light(&mut harness);
        assert_eq!(harness[next].color_steps(control), Some(256));
    }
}

#[test]
fn only_one_program_at_a_time_decides_about_the_colors_of_an_output() {
    let (mut harness, output) = start();
    harness.plug(&monitor("DP-2"));
    let (first, control) = night_light(&mut harness);
    harness[first].set_colors(control, &warm(500));
    let (second, refused) = night_light(&mut harness);
    assert_eq!(harness[second].color_steps(refused), None);
    harness[second].set_colors(refused, &warm(1));
    harness[second].release_colors(refused);
    harness.show();
    assert_eq!(harness.colors(output), Some(warm(500)));

    let other = harness[second].control_colors(1);
    harness.settle();
    harness[second].set_colors(other, &warm(7));
    harness.show();
    let there = harness.output_at("DP-2").expect("it is on");
    assert_eq!(harness.colors(there), Some(warm(7)));
    assert_eq!(harness.colors(output), Some(warm(500)));

    harness.unplug("DP-2");
    harness.settle();
    assert_eq!(harness[second].color_steps(other), None);
}

#[test]
fn colors_return_with_a_monitor_that_was_dark() {
    let (mut harness, output) = start();
    let (client, control) = night_light(&mut harness);
    harness[client].set_colors(control, &warm(500));
    harness.show();
    let switch = harness[client].power_switch(0);
    harness[client].set_power(switch, false);
    harness.settle();
    assert_eq!(harness.colors(output), None);
    harness[client].set_colors(control, &warm(400));
    harness.settle();
    harness[client].set_power(switch, true);
    harness.show();
    assert_eq!(harness.colors(output), Some(warm(400)));

    harness.pause();
    harness.resume();
    harness.show();
    assert_eq!(harness.colors(output), Some(warm(400)));
}

#[test]
fn a_program_learns_that_the_display_refuses_its_colors() {
    let (mut harness, output) = start();
    let (client, control) = night_light(&mut harness);
    harness[client].set_colors(control, &warm(500));
    harness.show();
    harness.keep_colors();
    harness[client].set_colors(control, &warm(300));
    harness.show();
    assert_eq!(harness[client].color_steps(control), None);
    assert_eq!(harness.colors(output), None);
}

#[test]
fn a_table_that_cannot_be_read_ends_only_the_client_that_sent_it() {
    let (reader, _writer) = pipe().expect("a pipe can be created");
    for is_pipe in [false, true] {
        let (mut harness, output) = start();
        let other = harness.connect();
        let (client, control) = night_light(&mut harness);
        harness[client].expect_to_be_lost();
        match is_pipe {
            true => harness[client].send_colors(control, reader.as_fd()),
            false => harness[client].set_colors(control, &warm(500)[1..]),
        }
        harness.advance(Duration::from_secs(1));
        assert!(harness[client].is_lost());
        assert!(!harness[other].is_lost());
        assert_eq!(harness.colors(output), None);
    }
}
