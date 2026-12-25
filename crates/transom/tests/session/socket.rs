//! What programs experience on the socket for requests.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    thread,
};

use rustix::process::Signal;
use transom_ipc::{
    Action, Answer, Client, Error, Event, MAX_REQUEST, Message, Request, State, WorkspaceRef,
};

use crate::home::{Home, PATIENCE, Session, wait_for};

/// Starts a session and waits for its socket.
fn start(home: &Home) -> (Session, PathBuf) {
    let session = home.start(&[]);
    let path = home.socket("transom-wayland-1.sock");
    wait_for("the socket", || UnixStream::connect(&path).ok());
    (session, path)
}

/// Connects without any help, and reads the greeting.
fn connect(path: &Path) -> BufReader<UnixStream> {
    let stream = UnixStream::connect(path).expect("somebody listens");
    let limit = Some(PATIENCE);
    stream.set_read_timeout(limit).expect("there is a limit");
    stream.set_write_timeout(limit).expect("there is a limit");
    let mut stream = BufReader::new(stream);
    let greeting = read(&mut stream);
    assert!(matches!(greeting, Message::Transom { .. }), "{greeting:?}");
    stream
}

fn read(stream: &mut BufReader<UnixStream>) -> Message {
    let mut line = String::new();
    stream.read_line(&mut line).expect("there is a message");
    serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error} in {line:?}"))
}

fn say(stream: &mut BufReader<UnixStream>, text: &str) {
    let result = stream.get_mut().write_all(text.as_bytes());
    result.expect("the request can be sent");
}

fn show(number: u32) -> Request {
    Request::Do {
        action: Action::ShowWorkspace {
            workspace: WorkspaceRef::Number { number },
        },
        window: None,
    }
}

fn state(client: &mut Client) -> State {
    match client.ask(&Request::State) {
        Ok(Answer::State(state)) => *state,
        answer => panic!("{answer:?} is not the state"),
    }
}

#[test]
fn only_the_user_can_open_the_socket_and_it_ends_with_the_session() {
    let home = Home::new("socket-end");
    let (mut session, path) = start(&home);
    let mode = fs::metadata(&path)
        .expect("the socket exists")
        .permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    let mut client = Client::connect_to(&path).expect("somebody listens");
    session.signal(Signal::TERM);
    assert!(!path.exists());
    assert!(client.ask(&Request::State).is_err());
}

#[test]
fn events_arrive_before_the_answer_to_what_caused_them() {
    let home = Home::new("socket-order");
    let (_session, path) = start(&home);
    let mut stream = connect(&path);
    say(&mut stream, "\"events\"\n");
    assert_eq!(read(&mut stream), Message::Answer(Answer::Done));
    let Message::Event(Event::State(mut known)) = read(&mut stream) else {
        panic!("the first event is the state");
    };
    let request = serde_json::to_string(&show(4)).expect("it can be written");
    say(&mut stream, &format!("{request}\n"));
    loop {
        match read(&mut stream) {
            Message::Event(event) => known.apply(event),
            Message::Answer(Answer::Done) => break,
            message => panic!("{message:?} is unexpected"),
        }
    }
    let shown = known.workspaces.iter().find(|it| it.is_shown);
    assert_eq!(shown.map(|it| it.number), Some(4));
}

#[test]
fn a_question_sees_what_the_request_before_it_did() {
    let home = Home::new("socket-pipeline");
    let (_session, path) = start(&home);
    let mut stream = connect(&path);
    let request = serde_json::to_string(&show(6)).expect("it can be written");
    say(&mut stream, &format!("{request}\n\"workspaces\"\n"));
    assert_eq!(read(&mut stream), Message::Answer(Answer::Done));
    let Message::Answer(Answer::Workspaces(workspaces)) = read(&mut stream) else {
        panic!("the second answer is about workspaces");
    };
    assert!(workspaces.iter().any(|it| it.number == 6 && it.is_shown));
}

#[test]
fn a_program_that_reads_its_events_late_still_ends_with_the_present_state() {
    let home = Home::new("socket-late");
    let (_session, path) = start(&home);
    let mut late = Client::connect_to(&path).expect("somebody listens");
    late.ask(&Request::Events).expect("there are events");
    let mut busy = Client::connect_to(&path).expect("somebody listens");
    for round in 0..3_000 {
        busy.ask(&show(1 + round % 7)).expect("it can be shown");
    }
    let present = state(&mut busy);
    let mut known = State::default();
    while known != present {
        known.apply(late.next_event().expect("there are more events"));
    }
}

#[test]
fn every_request_gets_an_answer_even_when_nobody_reads_it_for_a_while() {
    const COUNT: usize = 20_000;
    let home = Home::new("socket-flood");
    let (_session, path) = start(&home);
    let mut stream = connect(&path);
    let writer = stream.get_ref().try_clone().expect("it can be shared");
    let writing = thread::spawn(move || {
        let mut writer = writer;
        let requests = "\"state\"\n".repeat(COUNT);
        writer.write_all(requests.as_bytes()).is_ok()
    });
    let mut other = Client::connect_to(&path).expect("somebody listens");
    for _ in 0..200 {
        state(&mut other);
    }
    for _ in 0..COUNT {
        let answer = read(&mut stream);
        assert!(matches!(answer, Message::Answer(Answer::State(_))));
    }
    assert!(writing.join().expect("the thread does not panic"));
}

#[test]
fn half_a_request_holds_nobody_up() {
    let home = Home::new("socket-half");
    let (_session, path) = start(&home);
    let mut half = connect(&path);
    say(&mut half, "{\"do\":{\"act");
    let mut other = Client::connect_to(&path).expect("somebody listens");
    state(&mut other);
    say(&mut half, "ion\":\"leave_mode\"}}\n");
    let message = read(&mut half);
    assert_eq!(message, Message::Answer(Answer::Done));
}

#[test]
fn what_is_no_request_is_refused_and_the_next_one_still_works() {
    let home = Home::new("socket-nonsense");
    let (_session, path) = start(&home);
    let mut stream = connect(&path);
    say(&mut stream, "\n{\"nonsense\":[]}\n\u{0}\n\"windows\"\n");
    for _ in 0..3 {
        let message = read(&mut stream);
        assert!(matches!(message, Message::Error(_)), "{message:?}");
    }
    assert_eq!(read(&mut stream), Message::Answer(Answer::Windows(vec![])));
}

#[test]
fn a_request_without_an_end_ends_the_connection() {
    let home = Home::new("socket-long");
    let (_session, path) = start(&home);
    let mut stream = connect(&path);
    say(&mut stream, &"x".repeat(MAX_REQUEST));
    let message = read(&mut stream);
    assert!(matches!(message, Message::Error(_)), "{message:?}");
    let mut rest = String::new();
    let _ = stream.read_to_string(&mut rest);
    assert_eq!(rest, "");
    state(&mut Client::connect_to(&path).expect("somebody listens"));
}

#[test]
fn a_hundred_programs_at_once_leave_room_for_later_ones() {
    let home = Home::new("socket-crowd");
    let (_session, path) = start(&home);
    let crowd: Vec<_> = (0..100).map(|_| Client::connect_to(&path)).collect();
    let refused = crowd.iter().filter(|it| it.is_err()).count();
    assert!((1..100).contains(&refused), "{refused} were refused");
    for result in &crowd {
        if let Err(error) = result {
            assert!(matches!(error, Error::Refused(_)), "{error}");
        }
    }
    drop(crowd);
    let mut client = wait_for("room", || Client::connect_to(&path).ok());
    state(&mut client);
}

#[test]
fn a_program_that_leaves_at_once_still_gets_its_way() {
    let home = Home::new("socket-hasty");
    let (_session, path) = start(&home);
    let request = serde_json::to_string(&show(5)).expect("it can be written");
    let mut stream = connect(&path);
    say(&mut stream, &format!("\"state\"\n{request}"));
    drop(stream);
    let mut client = Client::connect_to(&path).expect("somebody listens");
    wait_for("the workspace", || {
        let state = state(&mut client);
        let mut shown = state.workspaces.iter().filter(|it| it.is_shown);
        shown.any(|it| it.number == 5).then_some(())
    });
}

#[test]
fn reading_the_configuration_again_says_what_is_wrong() {
    let home = Home::new("socket-reload");
    fs::create_dir_all(home.socket("../config/transom")).expect("there is room");
    let config = "config/transom/transom.stav";
    home.write(config, "layout.usual = tile\n");
    let (_session, path) = start(&home);
    let mut client = Client::connect_to(&path).expect("somebody listens");
    client.ask(&Request::Reload).expect("there is no mistake");
    let generation = state(&mut client).configuration.generation;
    home.write(config, "layout.usual = nonsense\n");
    let refusal = client.ask(&Request::Reload);
    let refusal = refusal.expect_err("there is a mistake").to_string();
    assert!(refusal.contains("nonsense"), "{refusal}");
    let configuration = state(&mut client).configuration;
    assert_eq!(configuration.generation, generation);
    assert!(configuration.mistakes.is_some());
}

#[test]
fn a_preview_changes_nothing_and_says_what_is_wrong() {
    let home = Home::new("socket-preview");
    let (_session, path) = start(&home);
    let mut client = Client::connect_to(&path).expect("somebody listens");
    let before = state(&mut client);
    let preview = |client: &mut Client, text| {
        let path = home.write("draft.stav", text);
        client.ask(&Request::Preview { path })
    };
    let answer = preview(&mut client, "dynamic_workspaces = false\n");
    let Ok(Answer::Preview(found)) = answer else {
        panic!("{answer:?} is no preview");
    };
    let settings: Vec<_> = found.settings.iter().map(|it| &*it.setting).collect();
    assert!(settings.contains(&"dynamic_workspaces"), "{settings:?}");
    let refusal = preview(&mut client, "dynamic_workspaces = 3\n");
    let refusal = refusal.expect_err("there is a mistake").to_string();
    assert!(refusal.contains("draft.stav"), "{refusal}");
    assert_eq!(state(&mut client), before);
}

#[test]
fn a_program_in_the_session_can_use_the_command() {
    let home = Home::new("socket-command");
    let output = home.socket("../output");
    let program = env!("CARGO_BIN_EXE_transom");
    let script = format!(
        "{{ {program} msg do 'show_workspace(number(3))' &&
            {program} msg --json workspaces &&
            {program} msg do 'show_workspace(number(0))' 2>&1; echo $?; }} > {0}.new;
         mv {0}.new {0}",
        output.display()
    );
    let _session = home.start(&["--", "sh", "-c", &script]);
    let text = wait_for("the output", || fs::read_to_string(&output).ok());
    let mut lines = text.lines();
    let workspaces: Vec<transom_ipc::Workspace> =
        serde_json::from_str(lines.next().expect("there is an answer")).expect("it is JSON");
    assert!(workspaces.iter().any(|it| it.number == 3 && it.is_focused));
    assert_eq!(lines.next_back(), Some("1"));
}
