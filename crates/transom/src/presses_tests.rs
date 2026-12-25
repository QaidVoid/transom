use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
};

use rustix::process::{Signal, getpid, kill_process};

use super::*;

#[test]
fn a_program_that_a_started_one_starts_belongs_to_the_same_scratchpad() {
    let sleep = ["-c", "sleep 60 & echo $!; wait"];
    let mut shell = Command::new("sh");
    let mut shell = shell
        .args(sleep)
        .stdout(Stdio::piped())
        .spawn()
        .expect("there is a shell");
    let mut line = String::new();
    let output = shell.stdout.take().expect("it was asked for");
    BufReader::new(output)
        .read_line(&mut line)
        .expect("it can be read");
    let child = line.trim().parse().expect("the shell says the number");
    let child = Pid::from_raw(child).expect("it is a process");

    let mut presses = Presses::default();
    presses.started(Pid::from_child(&shell), Some(Purpose::Scratchpad(7)));
    let own = presses.scratchpad_of(getpid());
    let found = presses.scratchpad_of(child);
    kill_process(child, Signal::TERM).expect("it is there");
    shell.wait().expect("it ends");
    assert_eq!(found, Some(Purpose::Scratchpad(7)));
    assert_eq!(own, None);
}
