//! Runs the program itself, without a display and in directories of its own.

use std::{
    env, fs,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

mod home;
mod socket;

use home::{Home, wait_for};
use rustix::process::{Resource, Rlimit, Signal, getrlimit, setrlimit};
use transom_ipc::State;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::{Event, WlRegistry},
};

struct Registry;

impl Dispatch<WlRegistry, GlobalListContents> for Registry {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The names of everything that a compositor offers on its socket.
fn offers(socket: &Path) -> Vec<String> {
    let stream = UnixStream::connect(socket).expect("the compositor listens");
    let connection = Connection::from_socket(stream).expect("the socket is connected");
    let (globals, _) = registry_queue_init::<Registry>(&connection).expect("it answers");
    let globals = globals.contents().clone_list();
    globals.into_iter().map(|global| global.interface).collect()
}

/// A shell command that writes something into a file of the directory.
fn write_to(home: &Home, name: &str, text: &str) -> String {
    let path = home.0.join(name);
    format!("echo \"{text}\" > {0}.new; mv {0}.new {0}", path.display())
}

#[test]
fn a_program_finds_the_compositor_that_started_it() {
    let home = Home::new("finds");
    let script = write_to(&home, "name", "$WAYLAND_DISPLAY ${DISPLAY-none}");
    let _session = home.start(&["--", "sh", "-c", &script]);
    assert_eq!(home.line("name"), "wayland-1 none");
    let offers = offers(&home.socket("wayland-1"));
    for needed in [
        "wl_compositor",
        "wl_subcompositor",
        "wl_shm",
        "wp_viewporter",
        "wp_single_pixel_buffer_manager_v1",
    ] {
        assert!(offers.iter().any(|offer| offer == needed), "{offers:?}");
    }
}

#[test]
fn a_program_starts_with_a_token_for_the_focus() {
    let home = Home::new("token");
    let script = write_to(&home, "token", "$XDG_ACTIVATION_TOKEN $DESKTOP_STARTUP_ID");
    let _session = home.start(&["--", "sh", "-c", &script]);
    let line = home.line("token");
    let (token, id) = line.split_once(' ').expect("there are two");
    assert!(!token.is_empty());
    assert_eq!(token, id);
}

#[test]
fn two_sessions_run_beside_each_other() {
    let home = Home::new("two");
    let mut first = home.start(&["--", "sh", "-c", &write_to(&home, "a", "$WAYLAND_DISPLAY")]);
    assert_eq!(home.line("a"), "wayland-1");
    let _second = home.start(&["--", "sh", "-c", &write_to(&home, "b", "$WAYLAND_DISPLAY")]);
    assert_eq!(home.line("b"), "wayland-2");
    first.signal(Signal::TERM);
    offers(&home.socket("wayland-2"));
}

#[test]
fn a_session_that_ends_leaves_no_socket() {
    let home = Home::new("ends");
    let mut session = home.start(&["--", "sh", "-c", &write_to(&home, "a", "x")]);
    home.line("a");
    assert!(session.signal(Signal::TERM).success());
    let left: Vec<_> = fs::read_dir(home.0.join("run"))
        .expect("it exists")
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_session_ends_when_its_time_is_over() {
    let home = Home::new("limit");
    let mut session = home.start(&["--timeout", "1"]);
    assert!(session.end().success());
}

#[test]
fn a_crash_leaves_a_report() {
    let home = Home::new("report");
    let mut session = home.start(&["--panic", "0"]);
    assert!(!session.end().success());
    let path = home.0.join("state/transom/wayland-1.panic");
    let report = fs::read_to_string(path).expect("there is a report");
    assert!(report.contains("session.rs"), "{report}");
    assert!(report.contains("this was asked for"), "{report}");
    assert!(home.log("wayland-1").contains("this was asked for"));
}

#[test]
fn a_socket_left_by_a_crash_is_used_again() {
    let home = Home::new("crash");
    let mut crashed = home.start(&["--", "sh", "-c", &write_to(&home, "a", "x")]);
    home.line("a");
    crashed.signal(Signal::KILL);
    assert!(home.socket("wayland-1").exists());
    let _session = home.start(&["--", "sh", "-c", &write_to(&home, "b", "$WAYLAND_DISPLAY")]);
    assert_eq!(home.line("b"), "wayland-1");
    offers(&home.socket("wayland-1"));
}

#[test]
fn the_programs_of_the_configuration_start_with_its_environment() {
    let home = Home::new("startup");
    let script = home.write("taste.sh", &write_to(&home, "a", "$FLAVOR"));
    let config = home.write(
        "my.stav",
        &format!(
            r#"
            env {{ FLAVOR = "sour" }}
            program taste {{ command = ["sh", "{}"] }}
            startup = ["taste"]
            "#,
            script.display(),
        ),
    );
    let _session = home.start(&["--config", config.to_str().expect("the path is text")]);
    assert_eq!(home.line("a"), "sour");
}

#[test]
fn programs_get_the_x11_display_of_the_configuration() {
    let home = Home::new("x11");
    let config = home.write("my.stav", "env { DISPLAY = \":7\" }\n");
    let config = config.to_str().expect("the path is text");
    let script = write_to(&home, "a", "$DISPLAY");
    let _session = home.start(&["--config", config, "--", "sh", "-c", &script]);
    assert_eq!(home.line("a"), ":7");
}

#[test]
fn windows_open_on_the_workspace_that_their_programs_start_for() {
    if Command::new("foot").arg("--version").output().is_err() {
        eprintln!("NOT CHECKED: foot is not installed");
        return;
    }
    let home = Home::new("workspaces");
    let gate = home.0.join("gate");
    let program = |name: &str, more: &str| {
        format!(
            "program {name} {{ command = [\"sh\", \"-c\", \"{}\"]{more} }}\n",
            format_args!(
                "while ! test -e {}; do sleep 0.05; done; exec foot -a {name}",
                gate.display()
            ),
        )
    };
    let config = home.write(
        "my.stav",
        &[
            "workspace one { number = 1 }\n",
            "workspace two { number = 2, startup = [\"plain\", \"trusted\"] }\n",
            &program("plain", ""),
            &program("trusted", ", protocols = [layer_shell]"),
        ]
        .concat(),
    );
    let script = format!(
        "msg='{} msg'; $msg do 'show_workspace(number(2))'; sleep 0.5; \
         $msg do 'show_workspace(number(1))'; touch {}; \
         while $msg --json state > {2}.new; do mv {2}.new {2}; sleep 0.1; done",
        env!("CARGO_BIN_EXE_transom"),
        gate.display(),
        home.0.join("state.json").display(),
    );
    let config = config.to_str().expect("the path is text");
    let _session = home.start(&["--config", config, "--", "sh", "-c", &script]);
    let state = wait_for("two windows", || {
        let text = fs::read_to_string(home.0.join("state.json")).ok()?;
        let state: State = serde_json::from_str(&text).expect("it is a state");
        (state.windows.len() == 2).then_some(state)
    });
    let two = state.workspaces.iter().find(|it| it.number == 2);
    let two = two.expect("it always exists");
    assert!(!two.is_shown);
    assert!(state.windows.iter().all(|it| it.workspace == two.id));
}

#[test]
fn a_common_screenshot_tool_takes_a_picture() {
    let has_tool = Command::new("grim").arg("-h").output().is_ok();
    if !has_tool {
        eprintln!("NOT CHECKED: grim is not installed");
        return;
    }
    let home = Home::new("grim");
    let config = home.write("my.stav", "binds { \"Mod+Q\" = close_window }\n");
    let config = config.to_str().expect("the path is text");
    let picture = home.0.join("picture.ppm");
    let script = format!(
        "{} msg do 'show_binds()'; while grim -t ppm {1}.new; do mv {1}.new {1}; sleep 0.2; done",
        env!("CARGO_BIN_EXE_transom"),
        picture.display(),
    );
    let _session = home.start(&["--config", config, "--", "sh", "-c", &script]);
    wait_for("a picture of the list", || {
        let picture = fs::read(&picture).ok()?;
        let pixels = picture.strip_prefix(b"P6\n1920 1080\n255\n");
        let pixels = pixels.expect("it has the size of the output");
        assert_eq!(pixels.len(), 1920 * 1080 * 3);
        assert_eq!(pixels[..3], [0; 3]);
        pixels.iter().any(|value| *value > 0).then_some(())
    });
}

#[test]
fn a_program_still_starts_when_the_configuration_has_a_mistake() {
    let home = Home::new("mistake");
    let config = home.write("my.stav", "focus_folows_pointer = true\n");
    let config = config.to_str().expect("the path is text");
    let script = write_to(&home, "a", "started");
    let _session = home.start(&["--config", config, "--", "sh", "-c", &script]);
    assert_eq!(home.line("a"), "started");
    let log = home.log("wayland-1");
    assert!(
        log.contains("did you mean `focus_follows_pointer`?"),
        "{log}"
    );
}

#[test]
fn a_program_that_ended_does_not_stay_as_a_zombie() {
    let home = Home::new("zombie");
    let script = write_to(&home, "pid", "$$");
    let _session = home.start(&["--", "sh", "-c", &script]);
    let status = PathBuf::from(format!("/proc/{}", home.line("pid")));
    wait_for("the program to vanish", || (!status.exists()).then_some(()));
}

/// The variable that turns the next test into a program of another one.
const WITNESS: &str = "TRANSOM_TEST_WITNESS";

/// Checks nothing by itself. The test after it lets a session run it, and it
/// writes down what the compositor offers to it.
#[test]
fn a_witness_of_the_session() {
    let Some(path) = env::var_os(WITNESS) else {
        return;
    };
    let connection = Connection::connect_to_env().expect("the compositor accepts it");
    let (globals, _) = registry_queue_init::<Registry>(&connection).expect("it answers");
    let globals = globals.contents().clone_list();
    let names: Vec<_> = globals.into_iter().map(|global| global.interface).collect();
    fs::write(path, names.join(" ") + "\n").expect("the file can be written");
}

#[test]
fn only_the_named_program_gets_the_protocols_that_it_lists() {
    let home = Home::new("named");
    let witness = env::current_exe().expect("the test has a path");
    let config = home.write(
        "my.stav",
        &format!(
            r#"
            strict_protocols = true
            env {{ {WITNESS} = "{}" }}
            program engine {{
              command = ["{}", "--exact", "a_witness_of_the_session"],
              protocols = [security_context],
            }}
            startup = ["engine"]
            "#,
            home.0.join("seen").display(),
            witness.display(),
        ),
    );
    let _session = home.start(&["--config", config.to_str().expect("the path is text")]);
    let privileged = "wp_security_context_manager_v1";
    assert!(home.line("seen").contains(privileged));
    let others = offers(&home.socket("wayland-1"));
    assert!(!others.iter().any(|offer| offer == privileged));
}

#[test]
fn programs_keep_the_usual_precision_of_timers() {
    let usual = Command::new("cat").arg("/proc/self/timerslack_ns").output();
    let usual = String::from_utf8(usual.expect("it runs").stdout).expect("it is a number");
    let home = Home::new("timers");
    let script = write_to(&home, "a", "$(cat /proc/self/timerslack_ns)");
    let _session = home.start(&["--", "sh", "-c", &script]);
    assert_eq!(home.line("a"), usual.trim());
}

#[test]
fn only_the_compositor_may_have_many_files_open() {
    let usual = Rlimit {
        current: Some(1_000),
        ..getrlimit(Resource::Nofile)
    };
    setrlimit(Resource::Nofile, usual).expect("the limit can be lower");
    let home = Home::new("files");
    let script = write_to(&home, "a", "$(ulimit -Sn)");
    let session = home.start(&["--", "sh", "-c", &script]);
    assert_eq!(home.line("a"), "1000");
    let limits = fs::read_to_string(format!("/proc/{}/limits", session.0.id()));
    let limits = limits.expect("the program is running");
    let line = limits
        .lines()
        .find(|line| line.starts_with("Max open files"));
    let mut words = line.expect("the kernel tells").split_whitespace().skip(3);
    assert_eq!(words.next(), words.next());
}

#[test]
fn a_session_without_clients_sleeps() {
    let home = Home::new("sleeps");
    let session = home.start(&["--", "sh", "-c", &write_to(&home, "a", "x")]);
    home.line("a");
    let status = format!("/proc/{}/status", session.0.id());
    let wakeups = || -> u64 {
        let text = fs::read_to_string(&status).expect("the program is running");
        text.lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))
            .and_then(|number| number.trim().parse().ok())
            .expect("the kernel counts wakeups")
    };
    wait_for("the main thread to sleep", || {
        let before = wakeups();
        thread::sleep(Duration::from_secs(2));
        (wakeups() == before).then_some(())
    });
}

#[test]
fn a_saved_change_is_used_and_a_mistake_changes_nothing() {
    let home = Home::new("reload");
    let program = format!(
        "programs.once.command = [\"sh\", \"-c\", \"echo x >> {}\"]\nstartup = [\"once\"]\n",
        home.0.join("starts").display()
    );
    let config = home.write("my.stav", &program);
    let config = config.to_str().expect("the path is text");
    let _session = home.start(&["--config", config]);
    let _ = home.line("starts");
    let socket = home.socket("wayland-1");
    let has_panels = || {
        offers(&socket)
            .iter()
            .any(|name| name == "zwlr_layer_shell_v1")
    };
    assert!(has_panels());

    home.write("my.stav", &format!("{program}strict_protocols = true\n"));
    wait_for("the new settings", || (!has_panels()).then_some(()));
    home.write("my.stav", "strict_protocols = maybe\n");
    wait_for("the mistake in the log", || {
        home.log("wayland-1")
            .contains("nothing changes")
            .then_some(())
    });
    assert!(!has_panels());
    assert_eq!(home.line("starts"), "x");
}

#[test]
fn privileged_protocols_are_protected_after_a_mistake_at_the_start() {
    let home = Home::new("cautious");
    let config = home.write("my.stav", "strict_protocols = maybe\n");
    let script = write_to(&home, "a", "started");
    let config = config.to_str().expect("the path is text");
    let _session = home.start(&["--config", config, "--", "sh", "-c", &script]);
    home.line("a");
    let offers = offers(&home.socket("wayland-1"));
    assert!(!offers.iter().any(|name| name == "zwlr_layer_shell_v1"));
}

#[test]
fn the_first_start_writes_a_configuration_and_no_other_start_changes_it() {
    let home = Home::new("first");
    let script = write_to(&home, "a", "started");
    let start = || home.start(&["--timeout", "1", "--", "sh", "-c", &script]);
    let path = home.0.join("config/transom/transom.stav");
    assert!(start().end().success());
    let text = fs::read_to_string(&path).expect("it was written");
    assert!(text.contains("Mod+Return"));
    assert!(!home.log("wayland-1").contains("mistakes"));

    fs::write(&path, "strict_protocols = true\n").expect("the file can be written");
    assert!(start().end().success());
    let text = fs::read_to_string(&path).expect("it is still there");
    assert_eq!(text, "strict_protocols = true\n");
}

#[test]
fn a_check_says_where_a_mistake_is() {
    let home = Home::new("check");
    let check = |text: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_transom"))
            .arg("check")
            .arg(home.write("my.stav", text))
            .output()
            .expect("the program can be started");
        let errors = String::from_utf8(output.stderr).expect("it is text");
        (output.status.success(), errors)
    };
    assert_eq!(check("strict_protocols = true\n"), (true, String::new()));
    let (is_fine, errors) = check("\nstrict_protocols = maybe\n");
    assert!(!is_fine);
    assert!(errors.contains("my.stav:2:"), "{errors}");
}
