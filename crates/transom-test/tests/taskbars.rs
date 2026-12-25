//! What taskbars and workspace switchers of other projects see and do.

use std::collections::BTreeSet;

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_core::{Action, OutputRef, Switch, WindowState, WorkspaceRef};
use transom_test::{ClientId, Harness, ListedWindow, VirtualMonitor, VirtualOutput, Window, any};

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

fn monitor(connector: &str) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.into(),
        serial: Some(connector.into()),
        modes: vec![(300, 200, 60_000)],
    }
}

fn open(harness: &mut Harness, title: &str) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].create_window();
    harness[client].set_app_id(window, "app");
    harness[client].set_title(window, title);
    harness[client].commit(window);
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 100, 100, [255; 3]);
    harness.settle();
    (client, window)
}

/// Connects a taskbar that knows everything.
fn taskbar(harness: &mut Harness) -> ClientId {
    let bar = harness.connect();
    harness[bar].open_taskbar();
    harness.settle();
    bar
}

fn titles(windows: &[ListedWindow]) -> Vec<&str> {
    windows.iter().map(|window| &*window.title).collect()
}

#[test]
fn a_taskbar_lists_the_windows_and_follows_them() {
    let mut harness = Harness::new(OUTPUT);
    open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    let (client, window) = open(&mut harness, "two");
    assert_eq!(titles(harness[bar].listed_windows()), ["one", "two"]);
    let two = harness[bar].listed_window("two");
    assert_eq!(two.app_id, "app");
    assert_eq!(two.states, ["activated"]);
    assert_eq!(two.outputs, BTreeSet::from([0]));
    assert_eq!(harness[bar].listed_window("one").states, [""; 0]);

    harness[client].set_title(window, "three");
    harness.settle();
    assert_eq!(titles(harness[bar].listed_windows()), ["one", "three"]);
    harness[client].close(window);
    harness.settle();
    assert_eq!(titles(harness[bar].listed_windows()), ["one"]);
    assert_eq!(harness[bar].listed_window("one").states, ["activated"]);
}

#[test]
fn a_taskbar_changes_and_closes_windows() {
    let mut harness = Harness::new(OUTPUT);
    let (client, window) = open(&mut harness, "one");
    open(&mut harness, "two");
    let bar = taskbar(&mut harness);
    let seat = harness[bar].seat().clone();
    let one = harness[bar].listed_window("one").handle.clone();
    let states = |harness: &mut Harness, title| {
        harness.settle();
        harness[bar].listed_window(title).states.clone()
    };

    one.activate(&seat);
    assert_eq!(states(&mut harness, "one"), ["activated"]);
    assert_eq!(states(&mut harness, "two"), [""; 0]);
    one.set_fullscreen(None);
    assert_eq!(states(&mut harness, "one"), ["activated", "fullscreen"]);
    one.unset_fullscreen();
    one.set_maximized();
    assert_eq!(states(&mut harness, "one"), ["maximized", "activated"]);
    one.unset_maximized();
    one.set_minimized();
    assert_eq!(states(&mut harness, "one"), ["minimized"]);
    assert_eq!(states(&mut harness, "two"), ["activated"]);
    one.activate(&seat);
    assert_eq!(states(&mut harness, "one"), ["activated"]);

    one.close();
    harness.settle();
    assert!(harness[client].is_asked_to_close(window));
}

#[test]
fn a_dialog_is_listed_with_its_parent() {
    let mut harness = Harness::new(OUTPUT);
    let (client, window) = open(&mut harness, "main");
    let dialog = harness[client].create_window();
    harness[client].set_title(dialog, "dialog");
    harness[client].set_parent(dialog, Some(window));
    harness[client].commit(dialog);
    harness.settle();
    harness[client].acknowledge(dialog);
    harness[client].draw(dialog, 50, 50, [255; 3]);
    let bar = taskbar(&mut harness);
    let main = harness[bar].listed_window("main").handle.clone();
    let parent = harness[bar].listed_window("dialog").parent.clone();
    assert_eq!(parent, Some(main));
}

#[test]
fn programs_that_record_can_name_a_window() {
    let mut harness = Harness::new(OUTPUT);
    let (client, window) = open(&mut harness, "one");
    open(&mut harness, "two");
    let bars = [taskbar(&mut harness), taskbar(&mut harness)];
    let [first, second] = bars.map(|bar| {
        let names = harness[bar].named_windows().iter();
        let names = names.map(|it| (it.title.clone(), it.identifier.clone()));
        names.collect::<BTreeSet<_>>()
    });
    assert_eq!(first, second);
    assert_eq!(first.len(), 2);
    harness[client].set_title(window, "new");
    harness.settle();
    let mut names = harness[bars[0]].named_windows().iter();
    assert!(names.any(|it| it.title == "new" && it.app_id == "app"));
    harness[client].close(window);
    harness.settle();
    assert_eq!(harness[bars[0]].named_windows().len(), 1);
}

#[test]
fn a_switcher_shows_workspaces_with_the_next_commit() {
    let mut harness = Harness::new(OUTPUT);
    open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    let [group] = harness[bar].workspace_groups() else {
        panic!("there is one group for each output");
    };
    assert_eq!(group.outputs, BTreeSet::from([0]));
    let group = group.handle.clone();
    let places = |harness: &Harness| {
        let workspaces = harness[bar].listed_workspaces().iter();
        let workspaces = workspaces.map(|it| (it.name.clone(), it.place, it.is_active));
        workspaces.collect::<Vec<_>>()
    };
    let [one, two] = ["1", "2"].map(|name| harness[bar].listed_workspace(name).clone());
    assert_eq!(one.group.as_ref(), Some(&group));
    assert_eq!(
        places(&harness),
        [("1".into(), 0, true), ("2".into(), 1, false)]
    );

    two.handle.activate();
    harness.settle();
    assert!(!harness[bar].listed_workspace("2").is_active);
    harness[bar].commit_workspaces();
    harness.settle();
    assert_eq!(
        places(&harness),
        [("1".into(), 0, false), ("2".into(), 1, true)]
    );
}

#[test]
fn a_switcher_hears_only_about_changes_of_workspaces() {
    let mut harness = Harness::new(OUTPUT);
    let (client, window) = open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    let updates = harness[bar].workspace_updates();
    harness[client].set_title(window, "new");
    harness.settle();
    assert_eq!(harness[bar].workspace_updates(), updates);
}

#[test]
fn a_switcher_does_not_list_scratch_workspaces() {
    let mut harness = Harness::new(OUTPUT);
    let mut config = Config::default();
    let scratch = &mut config.settings.scratch_workspaces;
    scratch.insert("music".into(), None);
    harness.configure(&config);
    let bar = taskbar(&mut harness);
    harness.act(Action::ShowScratchWorkspace {
        name: "music".into(),
        switch: Switch::On,
    });
    harness.settle();
    let late = taskbar(&mut harness);
    for bar in [bar, late] {
        let workspaces = harness[bar].listed_workspaces().iter();
        let workspaces = workspaces.map(|it| (it.name.as_str(), it.is_active));
        assert_eq!(workspaces.collect::<Vec<_>>(), [("1", true)]);
    }
}

#[test]
fn workspaces_and_windows_follow_the_monitors() {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &Config::default());
    let second = harness.output_at("DP-2").expect("it is on");
    let there = WorkspaceRef::On(OutputRef::Id(second));
    harness.act(Action::ShowWorkspace(there));
    open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    assert_eq!(harness[bar].workspace_groups().len(), 2);
    let outputs = harness[bar].listed_window("one").outputs.clone();
    assert_eq!(outputs.len(), 1);

    harness.unplug("DP-2");
    assert_eq!(harness[bar].workspace_groups().len(), 1);
    let left = harness[bar].workspace_groups()[0].clone();
    let workspaces = harness[bar].listed_workspaces();
    assert!(
        workspaces
            .iter()
            .all(|it| it.group.as_ref() == Some(&left.handle))
    );
    assert_ne!(harness[bar].listed_window("one").outputs, outputs);

    harness.plug(&monitor("DP-2"));
    assert_eq!(harness[bar].workspace_groups().len(), 2);
    let one = harness[bar].listed_window("one");
    assert_eq!(one.outputs.len(), 1);
    assert_ne!(one.outputs, left.outputs);
}

#[test]
fn a_monitor_in_place_of_another_gets_its_windows_and_workspaces() {
    let mut harness = Harness::on_monitors(&[monitor("DP-1")], &Config::default());
    open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    harness.plug(&VirtualMonitor {
        serial: Some("other".into()),
        ..monitor("DP-1")
    });
    let new = BTreeSet::from([1]);
    assert_eq!(harness[bar].listed_window("one").outputs, new);
    let [group] = harness[bar].workspace_groups() else {
        panic!("there is one group for each output");
    };
    assert_eq!(group.outputs, new);
}

#[test]
fn a_switcher_moves_a_workspace_to_another_monitor() {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &Config::default());
    open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    let window = harness[bar].listed_window("one").outputs.clone();
    let mut groups = harness[bar].workspace_groups().iter();
    let other = groups.find(|it| it.outputs != window).cloned();
    let other = other.expect("there is another monitor");
    let mut workspaces = harness[bar].listed_workspaces().iter();
    let home = workspaces.find(|it| it.is_active && it.group.as_ref() != Some(&other.handle));
    home.expect("a workspace is shown")
        .handle
        .assign(&other.handle);
    harness[bar].commit_workspaces();
    harness.settle();
    assert_eq!(harness[bar].listed_window("one").outputs, other.outputs);
}

#[test]
fn an_output_that_is_bound_later_is_known_to_windows_and_groups() {
    let mut harness = Harness::new(OUTPUT);
    open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    harness[bar].bind_output_again();
    harness.settle();
    let both = BTreeSet::from([0, 1]);
    assert_eq!(harness[bar].listed_window("one").outputs, both);
    assert_eq!(harness[bar].workspace_groups()[0].outputs, both);
}

#[test]
fn a_taskbar_that_stops_learns_of_nothing_new() {
    let mut harness = Harness::new(OUTPUT);
    let (client, window) = open(&mut harness, "one");
    let bar = taskbar(&mut harness);
    harness[bar].stop_taskbar();
    harness.settle();
    open(&mut harness, "two");
    harness[client].set_title(window, "new");
    harness.settle();
    assert_eq!(titles(harness[bar].listed_windows()), ["new"]);
}

#[test]
fn a_name_with_strange_characters_reaches_a_switcher() {
    let mut harness = Harness::new(OUTPUT);
    let bar = taskbar(&mut harness);
    let name = Some(format!("a\0b\n{}", "ü".repeat(5000)));
    let workspace = transom_ipc::WorkspaceRef::Current;
    let rename = transom_ipc::Action::RenameWorkspace { name, workspace };
    harness.ask(rename, None).expect("it can have any name");
    let name = &harness[bar].listed_workspaces()[0].name;
    assert!(name.starts_with("abü"), "{name}");
}

/// Compares what a taskbar knows with what is true.
fn check(harness: &Harness, bar: ClientId) {
    let state = harness.known();
    let listed: BTreeSet<_> = harness[bar]
        .listed_windows()
        .iter()
        .map(|it| {
            (
                it.title.clone(),
                it.states.contains(&"activated"),
                it.outputs.len(),
            )
        })
        .collect();
    let true_ones = state.windows.iter().map(|it| {
        let mut workspaces = state.workspaces.iter();
        let workspace = workspaces.find(|its| its.id == it.workspace);
        let has_output = workspace.is_some_and(|it| it.output.is_some());
        (it.title.clone(), it.is_focused, usize::from(has_output))
    });
    assert_eq!(listed, true_ones.collect());
    let listed: BTreeSet<_> = harness[bar]
        .listed_workspaces()
        .iter()
        .map(|it| (it.place, it.is_active, it.is_urgent, it.group.is_some()))
        .collect();
    let true_ones = state.workspaces.iter().map(|it| {
        let mut windows = state.windows.iter();
        let is_urgent = windows.any(|its| its.is_urgent && its.workspace == it.id);
        let place = u32::try_from(it.place).expect("there are few");
        (place, it.is_shown, is_urgent, it.output.is_some())
    });
    assert_eq!(listed, true_ones.collect());
    let named = harness[bar].named_windows().iter().map(|it| &it.title);
    let true_ones = state.windows.iter().map(|it| &it.title);
    assert_eq!(named.collect::<BTreeSet<_>>(), true_ones.collect());
}

fn play(random: &mut Unstructured<'_>) -> Result<()> {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &Config::default());
    let bar = taskbar(&mut harness);
    let mut windows = Vec::new();
    let mut is_plugged = true;
    while !random.is_empty() {
        match random.int_in_range(0..=9)? {
            0..=1 if windows.len() < 5 => {
                let title = format!("{}", windows.len());
                windows.push(open(&mut harness, &title));
            }
            2 if !windows.is_empty() => {
                let index = random.choose_index(windows.len())?;
                let (client, window) = windows.swap_remove(index);
                harness[client].close(window);
            }
            3 => {
                match is_plugged {
                    true => harness.unplug("DP-2"),
                    false => harness.plug(&monitor("DP-2")),
                }
                is_plugged = !is_plugged;
            }
            4 if !harness[bar].listed_windows().is_empty() => {
                let window = random.choose(harness[bar].listed_windows())?;
                let state = [WindowState::Maximized, WindowState::Minimized];
                match (random.choose(&state)?, random.arbitrary()?) {
                    (WindowState::Maximized, true) => window.handle.set_maximized(),
                    (WindowState::Maximized, _) => window.handle.unset_maximized(),
                    (_, true) => window.handle.set_minimized(),
                    (..) => window.handle.unset_minimized(),
                }
            }
            5 => {
                let workspace = random.choose(harness[bar].listed_workspaces())?;
                workspace.handle.activate();
                harness[bar].commit_workspaces();
            }
            _ => {
                let _ = harness.ask(any(random)?, None);
            }
        }
        harness.settle();
        check(&harness, bar);
    }
    Ok(())
}

#[test]
fn a_taskbar_always_knows_what_is_true() {
    arbtest::arbtest(play).budget_ms(3_000);
}
