//! Who may use the protocols that reach beyond a client's own windows.

use std::{
    collections::BTreeSet,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
};

use transom_config::{Config, Program, Protocol, SandboxGrant};
use transom_test::{
    ClientId, Edges, Harness, KeyboardInteractivity, Layer, PanelWish, Source, VirtualOutput,
};

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 64,
    height: 48,
    scale: 1.0,
    refresh: 60_000,
};

/// The global of each privileged protocol that the compositor has so far.
const PRIVILEGED: [(Protocol, &str); 19] = [
    (Protocol::Capture, "zwlr_screencopy_manager_v1"),
    (Protocol::Capture, "ext_image_copy_capture_manager_v1"),
    (
        Protocol::Capture,
        "ext_output_image_capture_source_manager_v1",
    ),
    (
        Protocol::Capture,
        "ext_foreign_toplevel_image_capture_source_manager_v1",
    ),
    (Protocol::SecurityContext, "wp_security_context_manager_v1"),
    (Protocol::LayerShell, "zwlr_layer_shell_v1"),
    (Protocol::DataControl, "ext_data_control_manager_v1"),
    (Protocol::DataControl, "zwlr_data_control_manager_v1"),
    (Protocol::InputMethod, "zwp_input_method_manager_v2"),
    (Protocol::VirtualInput, "zwp_virtual_keyboard_manager_v1"),
    (Protocol::VirtualInput, "zwlr_virtual_pointer_manager_v1"),
    (Protocol::SessionLock, "ext_session_lock_manager_v1"),
    (Protocol::IdleNotify, "ext_idle_notifier_v1"),
    (Protocol::Gamma, "zwlr_gamma_control_manager_v1"),
    (Protocol::OutputManagement, "zwlr_output_manager_v1"),
    (Protocol::OutputManagement, "zwlr_output_power_manager_v1"),
    (Protocol::ForeignWindows, "ext_foreign_toplevel_list_v1"),
    (Protocol::ForeignWindows, "ext_workspace_manager_v1"),
    (Protocol::ForeignWindows, "zwlr_foreign_toplevel_manager_v1"),
];

const PROTOCOLS: [Protocol; 11] = [
    Protocol::Capture,
    Protocol::VirtualInput,
    Protocol::InputMethod,
    Protocol::DataControl,
    Protocol::LayerShell,
    Protocol::SessionLock,
    Protocol::IdleNotify,
    Protocol::ForeignWindows,
    Protocol::Gamma,
    Protocol::OutputManagement,
    Protocol::SecurityContext,
];

fn program(protocols: &[Protocol]) -> Program {
    Program {
        command: vec!["any".to_owned()],
        protocols: Some(protocols.iter().copied().collect()),
    }
}

fn named(name: &str) -> Source {
    Source::Program(name.to_owned())
}

fn sandbox(engine: Option<&str>, app_id: Option<&str>) -> Source {
    Source::Sandbox {
        engine: engine.map(str::to_owned),
        app_id: app_id.map(str::to_owned),
    }
}

/// A panel along the upper edge.
const BAR: PanelWish = PanelWish {
    layer: Layer::Top,
    size: (0, 10),
    edges: Edges::Top.union(Edges::Left).union(Edges::Right),
    zone: 0,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::None,
};

/// A strict configuration, in which each protocol is granted to the program and
/// to the sandboxed application with its name.
fn strict() -> Config {
    let names = PROTOCOLS.map(|protocol| (protocol, format!("{protocol:?}")));
    Config {
        strict_protocols: true,
        programs: names
            .iter()
            .map(|(protocol, name)| (name.clone(), program(&[*protocol])))
            .collect(),
        sandbox_grants: names
            .iter()
            .map(|(protocol, name)| SandboxGrant {
                engine: "engine".to_owned(),
                app_id: name.clone(),
                protocols: BTreeSet::from([*protocol]),
            })
            .collect(),
        ..Config::default()
    }
}

/// The privileged globals that a client from `origin` is offered.
fn privileged(harness: &mut Harness, source: Source) -> BTreeSet<String> {
    let client = harness.connect_from(source);
    let everyone = harness.connect_from(sandbox(None, None));
    let offers = harness[client].offers();
    let usual = harness[everyone].offers();
    assert!(usual.is_subset(&offers), "ordinary protocols are for all");
    offers.difference(&usual).map(|&it| it.to_owned()).collect()
}

fn all_privileged() -> BTreeSet<String> {
    PRIVILEGED.map(|(_, name)| name.to_owned()).into()
}

/// The globals of one privileged protocol.
fn globals_of(protocol: Protocol) -> BTreeSet<String> {
    let globals = PRIVILEGED.iter().filter(|(it, _)| *it == protocol);
    globals.map(|(_, name)| (*name).to_owned()).collect()
}

#[test]
fn ordinary_programs_may_do_everything_unless_the_rules_are_strict() {
    let mut harness = Harness::new(OUTPUT);
    assert_eq!(privileged(&mut harness, Source::Ordinary), all_privileged());
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&strict());
    assert_eq!(privileged(&mut harness, Source::Ordinary), BTreeSet::new());
}

#[test]
fn a_program_with_a_list_of_protocols_gets_exactly_those() {
    let mut harness = Harness::new(OUTPUT);
    for is_strict in [false, true] {
        harness.configure(&Config {
            strict_protocols: is_strict,
            ..strict()
        });
        for (protocol, _) in PRIVILEGED {
            let offers = privileged(&mut harness, named(&format!("{protocol:?}")));
            assert_eq!(offers, globals_of(protocol));
        }
        let offers = privileged(&mut harness, named("Capture"));
        assert!(!offers.contains("wp_security_context_manager_v1"));
        assert_eq!(privileged(&mut harness, named("other")), BTreeSet::new());
    }
}

#[test]
fn a_sandboxed_program_gets_only_what_was_granted_to_both_of_its_names() {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&Config {
        strict_protocols: false,
        ..strict()
    });
    for (protocol, _) in PRIVILEGED {
        let name = format!("{protocol:?}");
        let granted = privileged(&mut harness, sandbox(Some("engine"), Some(&name)));
        let expected = if protocol == Protocol::SecurityContext {
            BTreeSet::new()
        } else {
            globals_of(protocol)
        };
        assert_eq!(granted, expected);
        for origin in [
            sandbox(Some("engine"), None),
            sandbox(None, Some(&name)),
            sandbox(Some("other"), Some(&name)),
            sandbox(Some("engine"), Some("other")),
        ] {
            assert_eq!(privileged(&mut harness, origin), BTreeSet::new());
        }
    }
}

#[test]
fn a_client_that_uses_what_it_was_never_shown_is_disconnected() {
    let mut harness = Harness::new(OUTPUT);
    let honest = harness.connect();
    let curious = harness.connect_from(sandbox(Some("engine"), Some("app")));
    let number = harness[honest].number_of("wp_security_context_manager_v1");

    harness[honest].take_sandboxes(number);
    harness.settle();
    assert!(!harness[honest].is_lost());

    harness[curious].take_sandboxes(number);
    harness.settle();
    assert!(harness[curious].is_lost());
}

/// Connects a program through a sandbox that `creator` opens for it.
fn connect_through_sandbox(
    harness: &mut Harness,
    creator: ClientId,
    app_id: Option<&str>,
) -> ClientId {
    let name = format!("transom-test-{}-{app_id:?}", std::process::id());
    let address = SocketAddr::from_abstract_name(name).expect("the name is short");
    let listener = UnixListener::bind_addr(&address).expect("the name is free");
    let (_open, end) = UnixStream::pair().expect("a socket pair can be created");
    harness[creator].open_sandbox(&listener, &end, Some("engine"), app_id);
    harness.settle();
    let stream = UnixStream::connect_addr(&address).expect("the sandbox listens");
    harness.settle();
    harness.add(stream)
}

#[test]
fn a_program_that_connects_through_a_sandbox_stays_in_it() {
    let mut harness = Harness::new(OUTPUT);
    let engine = harness.connect();
    for app_id in [Some("app"), None] {
        let app = connect_through_sandbox(&mut harness, engine, app_id);
        let offers = harness[app].offers();
        assert!(offers.contains("xdg_wm_base"), "{offers:?}");
        for (_, interface) in PRIVILEGED {
            assert!(!offers.contains(interface), "{offers:?}");
        }
    }
}

#[test]
fn a_program_cannot_open_sandboxes_without_end() {
    let mut harness = Harness::new(OUTPUT);
    let creator = harness.connect();
    let mut open = |index: u32| {
        let name = format!("transom-test-{}-many-{index}", std::process::id());
        let address = SocketAddr::from_abstract_name(name).expect("the name is short");
        let listener = UnixListener::bind_addr(&address).expect("the name is free");
        let (open, end) = UnixStream::pair().expect("a socket pair can be created");
        harness[creator].open_sandbox(&listener, &end, None, None);
        harness.settle();
        drop(listener);
        UnixStream::connect_addr(&address).ok().map(|_| open)
    };
    let ends: Vec<_> = (0..300).map_while(&mut open).collect();
    assert!((100..300).contains(&ends.len()), "{}", ends.len());
    drop(ends);
    open(300);
    assert!(open(301).is_some());
}

#[test]
fn a_client_that_loses_the_permission_for_what_it_uses_is_disconnected() {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&strict());
    let user = harness.connect_from(sandbox(Some("engine"), Some("LayerShell")));
    let other = harness.connect_from(sandbox(Some("engine"), Some("DataControl")));
    let panel = harness[user].open_panel(None, BAR);
    harness.settle();
    assert!(harness[user].panel_size(panel).is_some());

    harness.configure(&strict());
    harness.settle();
    assert!(!harness[user].is_lost());

    harness[user].expect_to_be_lost();
    let mut config = strict();
    let grants = &mut config.sandbox_grants;
    grants.retain(|grant| grant.app_id != "LayerShell");
    harness.configure(&config);
    harness.settle();
    assert!(harness[user].is_lost());
    assert!(!harness[other].is_lost());
}
