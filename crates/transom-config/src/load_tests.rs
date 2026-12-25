use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    time::Duration,
};

use transom_core::{
    Action, ActionKind, Anchor, Centering, Change, Direction, DragKind, FixedWorkspace,
    FloatCommand, FloatingPlace, FloatingSettings, Gaps, Grip, LayoutKind, Length,
    MAX_WORKSPACE_NUMBER, OutputIdentity, OutputRef, Part, PinTo, Point, Raise, ScratchpadSettings,
    ScrollerSettings, Settings, Spot, Step, Switch, TileSettings, ViewChange, WindowCommand,
    WindowRef, WindowState, WorkspaceRef,
};

use super::*;
use crate::{
    Acceleration, ClickMethod, Clipboard, Cursor, DeviceKind, DeviceKinds, DeviceSettings, Devices,
    Dragging, Gpu, LayoutChoice, MouseButton, Notices, OutputChange, OutputMode, OutputPosition,
    OutputSettings, ScrollMethod, TapButtons, Turn,
    binds::{Bind, Binds, Command, Mode, Start},
    config::{Program, Protocol, SandboxGrant},
    keys::{Modifiers, Stroke, Trigger},
};
use xkbcommon::xkb::Keysym;

fn read(files: &[(&str, &str)]) -> Result<Config, Invalid> {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader = loader.with_file(format!("config/{name}"), *text);
    }
    evaluate(loader, Path::new("config/transom.stav"))
}

pub(crate) fn valid(text: &str) -> Config {
    read(&[("transom.stav", text)]).unwrap_or_else(|error| panic!("{error}"))
}

fn invalid(text: &str) -> Invalid {
    let result = read(&[("transom.stav", text)]);
    result.expect_err("this has a mistake")
}

pub(crate) fn error(text: &str) -> String {
    invalid(text).to_string()
}

#[test]
fn an_empty_file_gives_the_usual_layouts() {
    let config = Config::default();
    assert_eq!(config, valid(""));
    assert_eq!(config.settings.scroller, ScrollerSettings::default());
    assert_eq!(config.settings.tile, TileSettings::default());
    assert_eq!(config.settings.layout, LayoutKind::Scroller);
}

fn spawn(command: &[&str]) -> Command {
    Command::Start(Start::Command(
        command.iter().copied().map(Into::into).collect(),
    ))
}

/// A bind without options whose keys are still missing.
fn bind(command: Command) -> Bind {
    Bind {
        keys: Vec::new(),
        commands: [command].into(),
        repeat: false,
        cooldown: Duration::ZERO,
        when_locked: false,
        inhibitable: true,
        title: None,
    }
}

#[test]
fn every_setting_reaches_the_model() {
    let config = valid(
        r#"
        workspace web { number = 2, output = "DP-1", layout = tile, startup = ["bar"] }
        workspace code { number = 1 }
        scratch_workspace music { layout = monocle, startup = ["sound"] }
        scratch_workspace mail {}
        dynamic_workspaces = false
        show_again_goes_back = true
        focus_follows_pointer = true

        layout {
          usual = monocle
          gaps { inner = 4, outer = 6, none_when_alone = true }
          border = 3
          scroller {
            default_width = px(900)
            preset_widths = [share(0.25), px(700)]
            preset_heights = [share(0.75)]
            centering = on_overflow
            center_single = true
          }
          tile { side = up, share = 0.6, masters = 2, new_is_master = true }
          floating { place = pointer, remember = false, raise = on_focus, snap = 20, drag_out = true, pins_over_fullscreen = false }
        }

        gpu { render = "/dev/dri/card7", ignored = ["/dev/dri/card8"] }
        output desk {
          connector = "DP-1", make = "ABC", model = "D", serial = "E"
          mode = { width = 2560, height = 1440, refresh = 169.9 }
          scale = 1.25
          turn = left
          position = { x = -10, y = 20 }
          enabled = false
        }

        mod_key = alt
        chord_timeout_ms = 500
        binds."Mod+Q" = close_window
        bind "ScrollUp" {
          run = [spawn(["up"]), leave_mode]
          repeat = true
          cooldown_ms = 150
          when_locked = true
          inhibitable = false
          title = "Up"
        }
        mode resize { binds."Escape" = leave_mode, timeout_ms = 3000 }
        program bar { command = ["bar", "--top"], protocols = [layer_shell, capture] }
        program sound { command = ["sound"] }
        startup = ["sound", "bar"]
        locker = "bar"
        scratchpad sound {
          program = "sound", width = share(1), height = px(300)
          position = { x = center(0), y = start(5) }
          hide_without_focus = true, everywhere = true, group = "tools"
        }
        scratchpad notes {}
        env { EDITOR = "vi" }
        clipboard { primary = false, keep = false }
        notices.mistakes = false
        input {
          touchpad {
            tap = true, tap_buttons = middle_right, tap_and_drag = false, drag_lock = true,
            click_method = fingers, off_while_typing = false, off_with_mouse = true,
            natural_scroll = true, scroll_method = two_fingers
          }
          trackball { scroll_method = button, scroll_button = other(277), scroll_button_lock = true }
        }
        device "Some mouse" {
          enabled = true, speed = -0.5, acceleration = flat, left_handed = true,
          middle_emulation = true, output = "DP-1", calibration = [1, 0, 0.5, 0, 1, 0]
        }
        dragging {
          edge = 5, scroll_after_ms = 6, scroll_speed = 7, switch_after_ms = 800, raise_after_ms = 9,
        }
        strict_protocols = true
        sandbox_grants = [
          { engine = "org.flatpak", app_id = "org.example.Recorder", protocols = [capture] },
        ]
        "#,
    );
    let program = |command: &[&str], protocols: Option<&[Protocol]>| Program {
        command: command.iter().copied().map(Into::into).collect(),
        protocols: protocols.map(|protocols| protocols.iter().copied().collect()),
    };
    let expected = Config {
        settings: Settings {
            fixed: vec![
                FixedWorkspace {
                    number: 1,
                    name: Some("code".into()),
                    output: None,
                    layout: None,
                },
                FixedWorkspace {
                    number: 2,
                    name: Some("web".into()),
                    output: Some(OutputIdentity("DP-1".into())),
                    layout: Some(LayoutKind::Tile),
                },
            ],
            dynamic: false,
            show_again_goes_back: true,
            focus_follows_pointer: true,
            gaps: Gaps {
                inner: 4,
                outer: 6,
                none_when_alone: true,
            },
            layout: LayoutKind::Monocle,
            scroller: ScrollerSettings {
                default_width: Length::Pixels(900),
                preset_widths: vec![Length::Share(250_000), Length::Pixels(700)],
                preset_heights: vec![Length::Share(750_000)],
                centering: Centering::OnOverflow,
                center_single: true,
            },
            tile: TileSettings {
                side: Direction::Up,
                share: 600_000,
                masters: 2,
                new_is_master: true,
            },
            floating: FloatingSettings {
                place: FloatingPlace::Pointer,
                remember: false,
                raise: Raise::OnFocus,
                snap: 20,
                drag_out: true,
                pins_over_fullscreen: false,
            },
            scratch_workspaces: BTreeMap::from([
                ("music".into(), Some(LayoutKind::Monocle)),
                ("mail".into(), None),
            ]),
            scratchpads: BTreeMap::from([
                (
                    "sound".into(),
                    ScratchpadSettings {
                        has_program: true,
                        spot: Some(Spot {
                            x: Anchor::Center(0),
                            y: Anchor::Start(5),
                            size: Some((Length::Share(1_000_000), Length::Pixels(300))),
                        }),
                        hides_without_focus: true,
                        is_everywhere: true,
                        group: Some("tools".into()),
                    },
                ),
                ("notes".into(), ScratchpadSettings::default()),
            ]),
        },
        border: 3,
        gpu: Gpu {
            render: Some("/dev/dri/card7".into()),
            ignored: vec!["/dev/dri/card8".into()],
        },
        outputs: BTreeMap::from([(
            "desk".into(),
            OutputSettings {
                is_virtual: false,
                connector: Some("DP-1".into()),
                make: Some("ABC".into()),
                model: Some("D".into()),
                serial: Some("E".into()),
                mode: Some(OutputMode {
                    width: 2560,
                    height: 1440,
                    refresh: Some(169.9),
                }),
                scale: 1.25,
                turn: Turn::Left,
                position: Some(OutputPosition { x: -10, y: 20 }),
                enabled: false,
            },
        )]),
        keyboard: Config::default().keyboard,
        cursor: Config::default().cursor,
        clipboard: Clipboard {
            has_primary: false,
            keep: false,
        },
        notices: Notices { mistakes: false },
        devices: Devices {
            kinds: DeviceKinds {
                touchpad: DeviceSettings {
                    tap: Some(true),
                    tap_buttons: Some(TapButtons::MiddleRight),
                    tap_and_drag: Some(false),
                    drag_lock: Some(true),
                    click_method: Some(ClickMethod::Fingers),
                    off_while_typing: Some(false),
                    off_with_mouse: Some(true),
                    natural_scroll: Some(true),
                    scroll_method: Some(ScrollMethod::TwoFingers),
                    ..DeviceSettings::default()
                },
                trackball: DeviceSettings {
                    scroll_method: Some(ScrollMethod::Button),
                    scroll_button: Some(MouseButton::Other { code: 277 }),
                    scroll_button_lock: Some(true),
                    ..DeviceSettings::default()
                },
                ..DeviceKinds::default()
            },
            named: BTreeMap::from([(
                "Some mouse".to_owned(),
                DeviceSettings {
                    enabled: Some(true),
                    speed: Some(-0.5),
                    acceleration: Some(Acceleration::Flat),
                    left_handed: Some(true),
                    middle_emulation: Some(true),
                    output: Some("DP-1".to_owned()),
                    calibration: Some([1.0, 0.0, 0.5, 0.0, 1.0, 0.0]),
                    ..DeviceSettings::default()
                },
            )]),
        },
        dragging: Dragging {
            edge: 5,
            scroll_after: Duration::from_millis(6),
            scroll_speed: 7,
            switch_after: Duration::from_millis(800),
            raise_after: Some(Duration::from_millis(9)),
        },
        binds: Binds {
            main: vec![
                Bind {
                    keys: vec![Stroke {
                        modifiers: Modifiers {
                            alt: true,
                            ..Modifiers::default()
                        },
                        trigger: Trigger::Symbol(Keysym::q),
                    }],
                    ..bind(Command::Model(Action::CloseWindow(None)))
                },
                Bind {
                    keys: vec![Stroke {
                        modifiers: Modifiers::default(),
                        trigger: Trigger::Scroll(Direction::Up),
                    }],
                    commands: [spawn(&["up"]), Command::LeaveMode].into(),
                    repeat: true,
                    cooldown: Duration::from_millis(150),
                    when_locked: true,
                    inhibitable: false,
                    title: Some("Up".into()),
                },
            ],
            modes: BTreeMap::from([(
                "resize".into(),
                Mode {
                    binds: vec![Bind {
                        keys: vec![Stroke {
                            modifiers: Modifiers::default(),
                            trigger: Trigger::Symbol(Keysym::Escape),
                        }],
                        ..bind(Command::LeaveMode)
                    }],
                    timeout: Some(Duration::from_secs(3)),
                },
            )]),
            chord_timeout: Duration::from_millis(500),
        },
        rules: Config::default().rules,
        panel_rules: Config::default().panel_rules,
        programs: BTreeMap::from([
            (
                "bar".into(),
                program(
                    &["bar", "--top"],
                    Some(&[Protocol::Capture, Protocol::LayerShell]),
                ),
            ),
            ("sound".into(), program(&["sound"], None)),
        ]),
        startup: vec!["sound".into(), "bar".into()],
        workspace_startup: [(1, Vec::new()), (2, vec!["bar".into()])].into(),
        scratch_workspace_startup: [
            ("mail".into(), Vec::new()),
            ("music".into(), vec!["sound".into()]),
        ]
        .into(),
        scratchpad_programs: [("sound".into(), "sound".into())].into(),
        locker: Some("bar".into()),
        env: BTreeMap::from([("EDITOR".into(), "vi".into())]),
        strict_protocols: true,
        sandbox_grants: vec![SandboxGrant {
            engine: "org.flatpak".into(),
            app_id: "org.example.Recorder".into(),
            protocols: BTreeSet::from([Protocol::Capture]),
        }],
        written: config.written.clone(),
    };
    assert_eq!(config, expected);
}

#[test]
fn every_choice_of_a_setting_can_be_made() {
    let layouts = ["scroller", "tile", "monocle", "floating"].map(|name| {
        let config = valid(&format!("layout.usual = {name}"));
        config.settings.layout
    });
    assert_eq!(layouts, LayoutKind::ALL);

    let centering = ["never", "always", "on_overflow"].map(|name| {
        let config = valid(&format!("layout.scroller.centering = {name}"));
        config.settings.scroller.centering
    });
    assert_eq!(
        centering,
        [Centering::Never, Centering::Always, Centering::OnOverflow]
    );

    let names = variants("Protocol").join(", ");
    let text = format!("program all {{ command = [\"all\"], protocols = [{names}] }}");
    let protocols = valid(&text).programs["all"].protocols.clone();
    assert_eq!(
        protocols.map(|it| it.len()),
        Some(variants("Protocol").len())
    );
}

/// The names of the variants that a type of the prelude has.
fn variants(name: &str) -> Vec<&'static str> {
    let (_, rest) = PRELUDE
        .split_once(&format!("\ntype {name} =\n"))
        .expect("the prelude has the type");
    rest.lines()
        .take_while(|line| line.starts_with("  "))
        .filter_map(|line| line.trim_start().strip_prefix("| "))
        .map(|line| line.split('(').next().unwrap_or(line))
        .collect()
}

fn change(command: WindowCommand) -> Action {
    Action::ChangeWindow {
        window: None,
        command,
    }
}

fn float(command: FloatCommand) -> Action {
    Action::Float {
        window: None,
        command,
    }
}

fn state(state: WindowState, switch: Switch) -> Action {
    Action::SetState {
        window: None,
        state,
        switch,
    }
}

fn pin(to: Option<PinTo>) -> Action {
    Action::Pin { window: None, to }
}

fn focus(step: Step) -> Action {
    Action::Focus {
        step,
        across_outputs: false,
    }
}

fn show(workspace: WorkspaceRef) -> Action {
    Action::ShowWorkspace(workspace)
}

fn actions() -> Vec<(&'static str, Action)> {
    use Direction::{Down, Left, Right, Up};
    vec![
        ("show_workspace(current)", show(WorkspaceRef::Current)),
        ("show_workspace(next)", show(WorkspaceRef::Next)),
        ("show_workspace(previous)", show(WorkspaceRef::Previous)),
        ("show_workspace(last)", show(WorkspaceRef::Last)),
        ("show_workspace(number(3))", show(WorkspaceRef::Number(3))),
        (
            "show_workspace(named(\"web\"))",
            show(WorkspaceRef::Name("web".into())),
        ),
        (
            "show_workspace(on(toward(up)))",
            show(WorkspaceRef::On(OutputRef::Toward(Up))),
        ),
        (
            "scratch_workspace(\"music\")",
            Action::ShowScratchWorkspace {
                name: "music".into(),
                switch: Switch::Toggle,
            },
        ),
        (
            "send_to_workspace(number(2))",
            Action::SendToWorkspace {
                window: None,
                whole_group: false,
                workspace: WorkspaceRef::Number(2),
                follow: true,
            },
        ),
        (
            "send_to_workspace(next, whole_group = true, follow = false)",
            Action::SendToWorkspace {
                window: None,
                whole_group: true,
                workspace: WorkspaceRef::Next,
                follow: false,
            },
        ),
        (
            "move_workspace(backward)",
            Action::ReorderWorkspace {
                workspace: WorkspaceRef::Current,
                forward: false,
            },
        ),
        (
            "send_workspace_to_output(next)",
            Action::SendWorkspaceToOutput {
                workspace: WorkspaceRef::Current,
                output: OutputRef::Next,
            },
        ),
        (
            "send_workspace_to_output(named(\"DP-2\"), workspace = last)",
            Action::SendWorkspaceToOutput {
                workspace: WorkspaceRef::Last,
                output: OutputRef::Identity(OutputIdentity("DP-2".into())),
            },
        ),
        (
            "rename_workspace(\"mail\")",
            Action::RenameWorkspace {
                workspace: WorkspaceRef::Current,
                name: Some("mail".into()),
            },
        ),
        (
            "rename_workspace()",
            Action::RenameWorkspace {
                workspace: WorkspaceRef::Current,
                name: None,
            },
        ),
        (
            "toggle_keep_workspace()",
            Action::ToggleKeepWorkspace(WorkspaceRef::Current),
        ),
        (
            "set_layout(tile)",
            Action::SetLayout {
                workspace: WorkspaceRef::Current,
                layout: LayoutKind::Tile,
            },
        ),
        (
            "move_view(-200)",
            Action::MoveView {
                workspace: WorkspaceRef::Current,
                change: ViewChange::By(-200),
            },
        ),
        ("close_window", Action::CloseWindow(None)),
        ("focus(left)", focus(Step::Toward(Left))),
        ("focus(right)", focus(Step::Toward(Right))),
        ("focus(up)", focus(Step::Toward(Up))),
        ("focus(down)", focus(Step::Toward(Down))),
        ("focus(first)", focus(Step::First)),
        (
            "focus(last, across_outputs = true)",
            Action::Focus {
                step: Step::Last,
                across_outputs: true,
            },
        ),
        ("focus_window(last)", Action::FocusWindow(WindowRef::Last)),
        (
            "focus_window(urgent)",
            Action::FocusWindow(WindowRef::Urgent),
        ),
        ("focus_other_layer", Action::FocusOtherLayer),
        (
            "scratchpad(\"notes\")",
            Action::ShowScratchpad {
                name: "notes".into(),
                switch: Switch::Toggle,
            },
        ),
        (
            "put_in_scratchpad(\"notes\")",
            Action::PutInScratchpad {
                window: None,
                name: Some("notes".into()),
            },
        ),
        (
            "take_from_scratchpad",
            Action::PutInScratchpad {
                window: None,
                name: None,
            },
        ),
        ("pin(output)", pin(Some(PinTo::Output))),
        ("pin(everywhere)", pin(Some(PinTo::Everywhere))),
        (
            "pin(workspaces([number(1), named(\"web\")]))",
            pin(Some(PinTo::Workspaces(vec![
                WorkspaceRef::Number(1),
                WorkspaceRef::Name("web".into()),
            ]))),
        ),
        ("unpin", pin(None)),
        (
            "move(right, whole_group = true)",
            change(WindowCommand::Move {
                direction: Right,
                whole_group: true,
            }),
        ),
        (
            "toggle_pin()",
            Action::TogglePin {
                window: None,
                to: PinTo::Output,
            },
        ),
        (
            "move_to_edge(forward)",
            change(WindowCommand::MoveToEdge { last: true }),
        ),
        ("take_next_in", change(WindowCommand::Join)),
        ("put_last_out", change(WindowCommand::Expel)),
        (
            "width(to(share(0.5)))",
            change(WindowCommand::Width(Change::To(Length::Share(500_000)))),
        ),
        (
            "width(by_px(-50))",
            change(WindowCommand::Width(Change::By(Length::Pixels(-50)))),
        ),
        (
            "height(by_share(0.1))",
            change(WindowCommand::Height(Change::By(Length::Share(100_000)))),
        ),
        (
            "cycle_width()",
            change(WindowCommand::CycleWidth { forward: true }),
        ),
        (
            "cycle_height(backward)",
            change(WindowCommand::CycleHeight { forward: false }),
        ),
        ("reset_height", change(WindowCommand::ResetHeight)),
        ("toggle_full_width", change(WindowCommand::ToggleFullWidth)),
        ("fill_width", change(WindowCommand::FillWidth)),
        ("toggle_tabbed", change(WindowCommand::ToggleTabbed)),
        ("promote", change(WindowCommand::Promote)),
        ("add_masters(-1)", change(WindowCommand::MasterCount(-1))),
        ("center", change(WindowCommand::Center)),
        ("center_visible", change(WindowCommand::CenterVisible)),
        ("float()", float(FloatCommand::Set(Switch::Toggle))),
        (
            "place(start(20), center())",
            float(FloatCommand::Place(Spot {
                x: Anchor::Start(20),
                y: Anchor::Center(0),
                size: None,
            })),
        ),
        (
            "place(end(), end(8), FloatSize { width = share(0.25), height = px(300) })",
            float(FloatCommand::Place(Spot {
                x: Anchor::End(0),
                y: Anchor::End(8),
                size: Some((Length::Share(250_000), Length::Pixels(300))),
            })),
        ),
        (
            "move_by(right = 10, down = -20)",
            float(FloatCommand::MoveBy(Point { x: 10, y: -20 })),
        ),
        ("push(left)", float(FloatCommand::Push(Direction::Left))),
        (
            "stretch(up, 30)",
            float(FloatCommand::ResizeBy {
                x: Grip::None,
                y: Grip::Start,
                by: Point { x: 0, y: -30 },
            }),
        ),
        (
            "stretch_to_edge(down)",
            float(FloatCommand::StretchToEdge(Direction::Down)),
        ),
        (
            "snap(upper_left)",
            float(FloatCommand::Snap(Part::UpperLeft)),
        ),
        ("raise", float(FloatCommand::Raise)),
        ("lower", float(FloatCommand::Lower)),
        ("maximize(on)", state(WindowState::Maximized, Switch::On)),
        (
            "fullscreen()",
            state(WindowState::Fullscreen, Switch::Toggle),
        ),
        ("minimize(off)", state(WindowState::Minimized, Switch::Off)),
    ]
}

#[test]
fn every_action_can_be_bound() {
    let model = actions()
        .into_iter()
        .map(|(text, action)| (text, Command::Model(action)));
    let change = |change| Command::ChangeOutput {
        output: OutputRef::Next,
        change,
        confirm: false,
    };
    let others = [
        ("spawn([\"foot\", \"-e\"])", spawn(&["foot", "-e"])),
        (
            "spawn_shell(\"a | b\")",
            Command::Start(Start::Line("a | b".into())),
        ),
        (
            "start_program(\"bar\")",
            Command::Start(Start::Program("bar".into())),
        ),
        (
            "enter_mode(\"resize\")",
            Command::EnterMode("resize".into()),
        ),
        ("leave_mode", Command::LeaveMode),
        ("drag_to_move", Command::Drag(DragKind::Move)),
        ("drag_to_resize", Command::Drag(DragKind::Resize(None))),
        (
            "use_keyboard_layout(next)",
            Command::UseLayout(LayoutChoice::Next),
        ),
        (
            "use_keyboard_layout(previous)",
            Command::UseLayout(LayoutChoice::Previous),
        ),
        (
            "use_keyboard_layout(named(\"us\"))",
            Command::UseLayout(LayoutChoice::Named("us".into())),
        ),
        ("toggle_inhibit", Command::ToggleInhibit),
        ("free_pointer", Command::FreePointer),
        ("turn_monitors_off", Command::TurnMonitorsOff),
        ("keep_outputs", Command::KeepOutputs),
        ("restore_outputs", Command::RestoreOutputs),
        ("return_pointer", Command::ReturnPointer),
        (
            "create_virtual_output(\"tablet\", 1280, 800, scale = 1.5)",
            Command::CreateVirtualOutput {
                name: "tablet".into(),
                mode: OutputMode {
                    width: 1280,
                    height: 800,
                    refresh: Some(60.0),
                },
                scale: 1.5,
            },
        ),
        (
            "remove_virtual_output(\"tablet\")",
            Command::RemoveVirtualOutput("tablet".into()),
        ),
        ("show_binds()", Command::ShowBinds(Switch::Toggle)),
        ("quit()", Command::Quit { ask: true }),
        (
            "change_output(current, scale(1.5), confirm = true)",
            Command::ChangeOutput {
                output: OutputRef::Active,
                change: OutputChange::Scale(1.5),
                confirm: true,
            },
        ),
        (
            "change_output(next, enabled(toggle))",
            change(OutputChange::Enabled(Switch::Toggle)),
        ),
        (
            "change_output(next, mode(1920, 1080))",
            change(OutputChange::Mode(OutputMode {
                width: 1920,
                height: 1080,
                refresh: None,
            })),
        ),
        (
            "change_output(next, turn(right))",
            change(OutputChange::Turn(Turn::Right)),
        ),
        (
            "change_output(next, position(-5, 6))",
            change(OutputChange::Position(OutputPosition { x: -5, y: 6 })),
        ),
    ];
    let table: Vec<_> = model.chain(others).collect();
    let mut text = String::from(
        "program bar { command = [\"bar\"] }\nmode resize { timeout_ms = 1000 }\nscratch_workspace music {}\n",
    );
    for (index, (action, _)) in table.iter().enumerate() {
        writeln!(text, "binds.\"button:{}\" = {action}", index + 300)
            .expect("a string takes any text");
    }
    let binds = valid(&text).binds.main;
    assert_eq!(binds.len(), table.len());
    for bind in binds {
        let Trigger::Button(code) = bind.keys[0].trigger else {
            panic!("everything is bound to a button")
        };
        let (text, command) = &table[code as usize - 300];
        assert_eq!(&*bind.commands, std::slice::from_ref(command), "{text}");
    }

    let tried: BTreeSet<_> = table
        .iter()
        .map(|(text, _)| text.split('(').next().unwrap_or(text))
        .collect();
    assert_eq!(tried, variants("Action").into_iter().collect());
}

#[test]
fn everything_that_the_model_can_do_can_be_bound_apart_from_dragging() {
    let table = actions();
    let kinds: BTreeSet<_> = table.iter().map(|(_, action)| action.kind()).collect();
    let missing: Vec<_> = ActionKind::ALL
        .into_iter()
        .filter(|kind| !kinds.contains(kind))
        .collect();
    assert_eq!(missing, [ActionKind::MoveBoundary]);

    let commands: BTreeSet<_> = table
        .iter()
        .filter_map(|(_, action)| match action {
            Action::ChangeWindow { command, .. } => Some(match command {
                WindowCommand::Move { .. } => 0,
                WindowCommand::MoveToEdge { .. } => 1,
                WindowCommand::Join => 2,
                WindowCommand::Expel => 3,
                WindowCommand::Width(_) => 4,
                WindowCommand::CycleWidth { .. } => 5,
                WindowCommand::ToggleFullWidth => 6,
                WindowCommand::FillWidth => 7,
                WindowCommand::Height(_) => 8,
                WindowCommand::CycleHeight { .. } => 9,
                WindowCommand::ResetHeight => 10,
                WindowCommand::ToggleTabbed => 11,
                WindowCommand::Promote => 12,
                WindowCommand::MasterCount(_) => 13,
                WindowCommand::Center => 14,
                WindowCommand::CenterVisible => 15,
            }),
            _ => None,
        })
        .collect();
    assert_eq!(commands, (0..16).collect());
}

/// Everything that the list of all binds says about these binds.
fn listed(text: &str) -> Vec<(String, String)> {
    let binds = valid(text).binds.main;
    let list = binds.iter().map(|bind| {
        let keys: Vec<_> = bind.keys.iter().map(|it| it.names().join(" ")).collect();
        (keys.join(", "), bind.description())
    });
    list.collect()
}

#[test]
fn a_bind_is_listed_with_its_keys_and_with_what_it_does() {
    let list = listed(
        r#"
        binds."Mod+Shift+q" = close_window
        binds."Mod+K, Ctrl+Return" = spawn(["foot", "-e", "top"])
        binds."Mod+MouseLeft" = drag_to_move
        binds."Mod+minus" = width(by_share(-0.1))
        binds."Mod+3" = show_workspace(number(3))
        bind "XF86AudioMute" { run = [spawn_shell("mute")], title = "Mute" }
        bind "Mod+F1" { run = [] }
        "#,
    );
    let expected = [
        ("Super 3", "Show workspace 3"),
        ("Super K, Ctrl Return", "Run foot -e top"),
        ("Super MouseLeft", "Drag the window"),
        ("Super Shift Q", "Close the window"),
        ("Super -", "Reduce the width by 10%"),
        ("Super F1", "Do nothing"),
        ("AudioMute", "Mute"),
    ];
    let expected = expected.map(|(keys, text)| (keys.to_owned(), text.to_owned()));
    assert_eq!(list, expected);
}

#[test]
fn a_mistake_says_where_it_is_and_what_would_correct_it() {
    let text = "binds.\"Mod+W\" = close_window\n  binds.\"Mod+Q\" = close_windw";
    let mistakes: Vec<_> = invalid(text).mistakes().collect();
    let [mistake] = &mistakes[..] else {
        panic!("there is one mistake: {mistakes:?}");
    };
    let file = mistake.file.as_deref().unwrap_or_default();
    assert!(file.ends_with("transom.stav"), "{file}");
    assert_eq!(mistake.at, (2, 19));
    assert_eq!(mistake.line, "  binds.\"Mod+Q\" = close_windw");
    let help = mistake.help.as_deref().unwrap_or_default();
    assert!(help.contains("close_window"), "{help}");
}

#[test]
fn a_misspelled_action_gets_a_suggestion() {
    let text = error("binds.\"Mod+Q\" = close_windw");
    assert!(text.contains("transom.stav:1:"), "{text}");
    assert!(text.contains("did you mean `close_window`?"), "{text}");
}

#[test]
fn output_settings_that_name_no_output_are_refused() {
    let error = error("output desk { mode = { width = 800, height = 600 } }");
    assert!(error.contains("say which output this is"), "{error}");
}

#[test]
fn output_settings_apply_when_all_that_they_name_fits() {
    let config = valid(r#"output desk { make = "ABC", serial = "1" }"#);
    let is_for = |make, serial| config.outputs["desk"].is_for("DP-9", make, Some("D"), serial);
    assert!(is_for(Some("ABC"), Some("1")));
    assert!(!is_for(Some("ABC"), Some("2")));
    assert!(!is_for(Some("ABC"), None));
}

#[test]
fn a_value_out_of_range_is_refused() {
    let text = error("layout.gaps.inner = 5000");
    assert!(text.contains("0..=1000"), "{text}");
}

#[test]
fn two_workspaces_cannot_have_the_same_number_or_name() {
    let text = error("workspace a { number = 1 }\nworkspace b { number = 1 }");
    assert!(
        text.contains("two workspaces have the same number"),
        "{text}"
    );
    let text = error("workspace a { number = 1 }\nscratch_workspace a {}");
    assert!(text.contains("have the same name"), "{text}");
}

#[test]
fn the_largest_number_of_a_workspace_is_that_of_the_model() {
    let text = |number| format!("workspace a {{ number = {number} }}");
    let config = valid(&text(MAX_WORKSPACE_NUMBER));
    assert_eq!(config.settings.fixed[0].number, MAX_WORKSPACE_NUMBER);
    error(&text(MAX_WORKSPACE_NUMBER + 1));
}

#[test]
fn a_program_that_starts_by_itself_has_to_exist() {
    for setting in [
        "startup = [\"bar\"]",
        "locker = \"bar\"",
        "workspace a { number = 1, startup = [\"bar\"] }",
        "scratch_workspace a { startup = [\"bar\"] }",
    ] {
        let text = error(setting);
        assert!(text.contains("a program that is not in"), "{text}");
    }
}

#[test]
fn a_configuration_that_computes_too_much_ends_with_a_message() {
    let text = error(
        "layout.gaps.inner = fold(range(0, 90000), 0, fn(a: Int, i: Int) =\n  \
         fold(range(0, 90000), a, fn(b: Int, j: Int) = (b + i * j) % 9))",
    );
    assert!(text.contains("transom.stav:1:"), "{text}");
    assert!(text.contains("limit"), "{text}");
}

#[test]
fn a_long_list_of_errors_is_cut() {
    let mistakes: String = (0..500)
        .map(|index| format!("binds.\"{index}\" = nonsense\n"))
        .collect();
    let text = error(&mistakes);
    assert_eq!(text.matches("error[").count(), MAX_SHOWN);
    assert!(text.ends_with("and 480 more errors\n"), "{text}");
}

#[test]
fn own_values_win_over_those_of_an_included_file() {
    let theme = "layout.gaps.inner = default(20)\nlayout.gaps.outer = default(30)\n";
    let own = "include \"./theme/current.stav\"\nlayout.gaps.inner = 2\n";
    let config = read(&[("transom.stav", own), ("theme/current.stav", theme)]);
    let gaps = config.expect("both files are valid").settings.gaps;
    assert_eq!((gaps.inner, gaps.outer), (2, 30));
}

/// The strokes of the only bind.
fn keys(text: &str) -> Vec<Stroke> {
    let config = valid(&format!("binds.\"{text}\" = close_window"));
    config.binds.main[0].keys.clone()
}

fn stroke(modifiers: [bool; 5], trigger: Trigger) -> Stroke {
    let [logo, alt, alt_gr, ctrl, shift] = modifiers;
    Stroke {
        modifiers: Modifiers {
            logo,
            alt,
            alt_gr,
            ctrl,
            shift,
        },
        trigger,
    }
}

#[test]
fn keys_can_be_named_in_every_way() {
    const NONE: [bool; 5] = [false; 5];
    const LOGO: [bool; 5] = [true, false, false, false, false];
    let symbol = Trigger::Symbol;
    let expected = [
        (
            "Super+Alt+AltGr+Ctrl+Shift+Return",
            stroke([true; 5], symbol(Keysym::Return)),
        ),
        (
            "mod + control + q",
            stroke([true, false, false, true, false], symbol(Keysym::q)),
        ),
        ("Mod+Q", stroke(LOGO, symbol(Keysym::q))),
        ("Mod+BracketLeft", stroke(LOGO, symbol(Keysym::bracketleft))),
        ("Page_Down", stroke(NONE, symbol(Keysym::Page_Down))),
        (
            "XF86AudioRaiseVolume",
            stroke(NONE, symbol(Keysym::XF86_AudioRaiseVolume)),
        ),
        ("Mod+Ö", stroke(LOGO, symbol(Keysym::odiaeresis))),
        ("Mod+;", stroke(LOGO, symbol(Keysym::semicolon))),
        ("Mod+code:24", stroke(LOGO, Trigger::Code(24))),
        ("Mod+MouseLeft", stroke(LOGO, Trigger::Button(0x110))),
        ("button:277", stroke(NONE, Trigger::Button(277))),
        (
            "Mod+ScrollDown",
            stroke(LOGO, Trigger::Scroll(Direction::Down)),
        ),
    ];
    for (text, stroke) in expected {
        assert_eq!(keys(text), [stroke], "{text}");
    }
    assert_eq!(
        keys("Mod+K, c"),
        [
            stroke(LOGO, symbol(Keysym::k)),
            stroke(NONE, symbol(Keysym::c))
        ]
    );
}

#[test]
fn wrong_keys_are_reported_at_their_place() {
    let expected = [
        (
            "Mod+Retrun",
            "there is no key named `Retrun`",
            "did you mean `Return`?",
        ),
        (
            "Mod+ScrolUp",
            "no key named `ScrolUp`",
            "did you mean `ScrollUp`?",
        ),
        (
            "Sper+Q",
            "`Sper` is not a modifier",
            "did you mean `Super`?",
        ),
        ("Mod+Shift", "a key after the modifiers", ""),
        ("Mod++", "a key is missing here", "is named `plus`"),
        ("Mod+K,", "a key is missing here", "is named `comma`"),
        ("", "a key is missing here", ""),
        ("code:x", "no key named `code:x`", ""),
        ("Mod+a\\u{0}b", "there is no key named", ""),
        ("Mod+\\u{0}", "there is no key named", ""),
    ];
    for (keys, message, help) in expected {
        let text = error(&format!("env.A = \"1\"\nbinds.\"{keys}\" = close_window"));
        assert!(text.contains("transom.stav:2:"), "{keys}: {text}");
        assert!(text.contains(message), "{keys}: {text}");
        assert!(text.contains(help), "{keys}: {text}");
    }
}

#[test]
fn keys_that_are_bound_twice_are_reported_with_both_places() {
    let text =
        error("binds.\"Mod+Shift+Q\" = close_window\nbind \"shift+super+q\" { run = [unpin] }");
    assert!(text.contains("these keys are bound twice"), "{text}");
    assert!(text.contains("transom.stav:1:"), "{text}");
    assert!(text.contains("transom.stav:2:"), "{text}");
}

#[test]
fn a_chord_cannot_start_with_the_keys_of_another_bind() {
    let text = error(
        "binds.\"Mod+K, Mod+C\" = unpin\nbinds.\"Mod+K, Mod+D\" = unpin\nbinds.\"Mod+K\" = raise",
    );
    let message = "this chord starts with keys that already do something";
    assert_eq!(text.matches(message).count(), 2, "{text}");
}

#[test]
fn the_same_keys_can_be_bound_in_two_modes() {
    let config = valid(
        "binds.\"q\" = unpin\nmode a { binds.\"q\" = leave_mode }\nmode b { binds.\"q\" = leave_mode }",
    );
    assert_eq!(config.binds.modes.len(), 2);
}

#[test]
fn a_mode_has_to_have_a_way_out() {
    let text = error("mode resize { binds.\"h\" = width(by_px(-10)) }");
    assert!(text.contains("nothing leaves the mode `resize`"), "{text}");
    valid("mode a { binds.\"b\" = enter_mode(\"b\") }\nmode b { timeout_ms = 1000 }");
}

#[test]
fn only_a_button_can_drag_a_window() {
    for keys in ["Mod+D", "Mod+ScrollUp", "Mod+MouseLeft, Mod+D"] {
        let text = error(&format!("binds.\"{keys}\" = drag_to_move"));
        let message = "only a mouse button can drag a window";
        assert!(text.contains(message), "{text}");
    }
    valid("binds.\"Mod+K, Mod+MouseRight\" = drag_to_resize");
}

#[test]
fn a_bind_cannot_name_what_does_not_exist() {
    let text = error("binds.\"a\" = start_program(\"bar\")");
    assert!(text.contains("there is no program named `bar`"), "{text}");
    let text = error("binds.\"a\" = enter_mode(\"resize\")");
    assert!(text.contains("there is no mode named `resize`"), "{text}");
    let text = error("binds.\"a\" = scratch_workspace(\"music\")");
    let missing = "there is no scratch workspace named `music`";
    assert!(text.contains(missing), "{text}");
}

#[test]
fn the_settings_of_the_keyboard_are_read() {
    let keyboard = valid(
        r#"
        keyboard {
          layouts = ["us", "us(dvorak)", "ru"]
          options = ["compose:ralt", "ctrl:nocaps"]
          repeat_delay_ms = 300
          repeat_rate = 50
          num_lock = true
        }
        "#,
    )
    .keyboard;
    let layouts = keyboard.layouts.iter();
    let layouts: Vec<_> = layouts.map(|it| (it.name.as_str(), it.is_latin)).collect();
    assert_eq!(layouts, [("us", true), ("us(dvorak)", true), ("ru", false)]);
    let repeat = keyboard.repeat();
    assert_eq!(repeat.delay, Duration::from_millis(300));
    assert_eq!(repeat.interval, Duration::from_millis(20));
    assert!(keyboard.num_lock);
}

#[test]
fn the_settings_of_the_cursor_are_read() {
    let cursor = valid(
        r#"cursor { theme = "Paper", size = 32, hide_when_typing = true, hide_after_ms = 5000 }"#,
    )
    .cursor;
    assert_eq!(
        cursor,
        Cursor {
            theme: Some("Paper".to_owned()),
            size: Some(32),
            hide_when_typing: true,
            hide_after: Some(Duration::from_secs(5)),
        }
    );
    let text = error("cursor.size = 5");
    assert!(text.contains("5 is not in 8..=256"), "{text}");
}

#[test]
fn an_unknown_keyboard_layout_is_reported_at_its_place() {
    for name in ["usa", "us(dworak)", "us(", "us,de", "", "u\\0s"] {
        let text = error(&format!(
            "keyboard.layouts = [\n  \"us\",\n  \"{name}\",\n]"
        ));
        assert!(text.contains("transom.stav:3:"), "{text}");
        assert!(text.contains("no keyboard layout named"), "{text}");
    }
    let text = error("keyboard.options = [\"ctrl:nocaps,grp:win_space_toggle\"]");
    assert!(text.contains("is not an option"), "{text}");
    let text = error("binds.\"a\" = use_keyboard_layout(named(\"de\"))");
    assert!(text.contains("not in `keyboard.layouts`"), "{text}");
}

#[test]
fn only_small_steps_repeat_unless_the_bind_says_otherwise() {
    let repeats = |text: &str| valid(text).binds.main[0].repeat;
    assert!(repeats("binds.\"a\" = focus(left)"));
    assert!(repeats("binds.\"a\" = show_workspace(next)"));
    assert!(!repeats("binds.\"a\" = show_workspace(number(1))"));
    assert!(!repeats("binds.\"a\" = close_window"));
    assert!(!repeats("bind \"a\" { run = [focus(left), close_window] }"));
    assert!(!repeats(
        "bind \"a\" { run = [focus(left)], repeat = false }"
    ));
    assert!(repeats(
        "bind \"a\" { run = [close_window], repeat = true }"
    ));
}

#[test]
fn the_settings_of_a_device_count_more_than_those_of_its_kind() {
    let text = r#"
        input { touchpad { tap = true, speed = 0.5 }, mouse.speed = 0.1 }
        device "Pad" { speed = -1 }
    "#;
    let devices = read(&[("transom.stav", text)]).expect("it is fine").devices;
    let touchpad = Some(DeviceKind::Touchpad);
    let named = devices.settings_of(touchpad, "Pad");
    assert_eq!((named.tap, named.speed), (Some(true), Some(-1.0)));
    let other = devices.settings_of(touchpad, "Another");
    assert_eq!((other.tap, other.speed), (Some(true), Some(0.5)));
    let keyboard = devices.settings_of(Some(DeviceKind::Keyboard), "Keys");
    assert_eq!(keyboard, DeviceSettings::default());
}
