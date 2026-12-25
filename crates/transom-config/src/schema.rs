//! The settings in the shape of the prelude, and their way into the model.
//!
//! Every type here mirrors a type of the prelude. A field that only one side
//! has is an error when a configuration is read.

use std::collections::BTreeMap;

use serde::Deserialize;
use stav::{Diagnostics, Evaluated};
use transom_core::{
    Centering, FixedWorkspace, FloatingPlace, FloatingSettings, Gaps, OutputIdentity, Raise,
    ScratchpadSettings, ScrollerSettings, Settings, Spot, TileSettings,
};

use transom_ipc as ipc;

use crate::{
    action::InModel,
    binds::{self, SourceBind, SourceModKey, SourceMode},
    clipboard::Clipboard,
    config::{Config, Program, SandboxGrant},
    cursor,
    devices::{DeviceKinds, DeviceSettings, Devices},
    dragging, keyboard,
    keys::Modifiers,
    notices::Notices,
    outputs::{Gpu, OutputSettings},
    privacy, rules,
    written::Written,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    workspaces: BTreeMap<String, SourceWorkspace>,
    scratch_workspaces: BTreeMap<String, SourceScratchWorkspace>,
    dynamic_workspaces: bool,
    show_again_goes_back: bool,
    focus_follows_pointer: bool,
    layout: SourceLayout,
    gpu: Gpu,
    outputs: BTreeMap<String, OutputSettings>,
    keyboard: keyboard::Source,
    input: DeviceKinds,
    devices: BTreeMap<String, DeviceSettings>,
    cursor: cursor::Source,
    clipboard: Clipboard,
    dragging: dragging::Source,
    notices: Notices,
    mod_key: SourceModKey,
    chord_timeout_ms: u64,
    pub(crate) binds: BTreeMap<String, ipc::Action>,
    detailed_binds: BTreeMap<String, SourceBind>,
    modes: BTreeMap<String, SourceMode>,
    rules: Vec<rules::Source>,
    panel_rules: Vec<privacy::Source>,
    scratchpads: BTreeMap<String, SourceScratchpad>,
    programs: BTreeMap<String, Program>,
    startup: Vec<String>,
    locker: Option<String>,
    env: BTreeMap<String, String>,
    strict_protocols: bool,
    sandbox_grants: Vec<SandboxGrant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceWorkspace {
    number: u32,
    output: Option<String>,
    layout: Option<ipc::LayoutName>,
    startup: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceScratchWorkspace {
    layout: Option<ipc::LayoutName>,
    startup: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceScratchpad {
    program: Option<String>,
    windows: Vec<rules::SourceMatch>,
    position: Option<rules::SourcePosition>,
    width: Option<ipc::Length>,
    height: Option<ipc::Length>,
    hide_without_focus: bool,
    everywhere: bool,
    group: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceLayout {
    usual: ipc::LayoutName,
    gaps: SourceGaps,
    border: i32,
    scroller: SourceScroller,
    tile: SourceTile,
    floating: SourceFloating,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceGaps {
    inner: i32,
    outer: i32,
    none_when_alone: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceScroller {
    default_width: ipc::Length,
    preset_widths: Vec<ipc::Length>,
    preset_heights: Vec<ipc::Length>,
    centering: SourceCentering,
    center_single: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SourceCentering {
    Never,
    Always,
    OnOverflow,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceTile {
    side: ipc::Direction,
    share: f64,
    masters: u32,
    new_is_master: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceFloating {
    place: SourcePlace,
    remember: bool,
    raise: SourceRaise,
    snap: i32,
    drag_out: bool,
    pins_over_fullscreen: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SourcePlace {
    Free,
    Center,
    Pointer,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SourceRaise {
    Never,
    OnClick,
    OnFocus,
}

impl Source {
    /// Turns the settings of an evaluated configuration into those of the
    /// compositor.
    pub(crate) fn into_config(self, evaluated: &Evaluated) -> Result<Config, Diagnostics> {
        let mut source = self;
        let mut errors = Vec::new();
        let matches = source.scratchpads.iter_mut();
        let matches = matches.map(|(name, it)| (name.clone(), std::mem::take(&mut it.windows)));
        let matches = matches.filter(|(_, windows)| !windows.is_empty());
        let rules = rules::read(source.rules, matches, evaluated, &mut errors);
        let panel_rules = privacy::read(source.panel_rules, evaluated, &mut errors);
        let layouts = source.keyboard.layouts.clone();
        let keyboard = keyboard::read(source.keyboard, evaluated, &mut errors);
        let mut reader = binds::Reader {
            evaluated,
            main: Modifiers {
                logo: matches!(source.mod_key, SourceModKey::Super),
                alt: matches!(source.mod_key, SourceModKey::Alt),
                ..Modifiers::default()
            },
            errors,
        };
        let binds = binds::Source {
            chord_timeout_ms: source.chord_timeout_ms,
            binds: source.binds,
            detailed_binds: source.detailed_binds,
            modes: source.modes,
        };
        let known = binds::Known {
            programs: source.programs.keys().collect(),
            scratch_workspaces: source.scratch_workspaces.keys().collect(),
            layouts: &layouts,
        };
        let binds = reader.read(binds, &known);
        if !reader.errors.is_empty() {
            return Err(evaluated.diagnostics(reader.errors));
        }
        let startups = source.workspaces.values();
        let startups = startups.map(|source| (source.number, source.startup.clone()));
        let workspace_startup = startups.collect();
        let mut scratch_workspaces = BTreeMap::new();
        let mut scratch_workspace_startup = BTreeMap::new();
        for (name, source) in source.scratch_workspaces {
            let layout = source.layout.map(InModel::in_model);
            scratch_workspaces.insert(name.clone(), layout);
            scratch_workspace_startup.insert(name, source.startup);
        }
        let started = source.scratchpads.iter();
        let started = started.filter_map(|(name, it)| Some((name.clone(), it.program.clone()?)));
        let scratchpad_programs = started.collect();
        let scratchpads = source.scratchpads.into_iter();
        let scratchpads = scratchpads.map(|(name, it)| (name, it.into())).collect();
        let mut fixed: Vec<_> = source.workspaces.into_iter().map(fixed_workspace).collect();
        fixed.sort_by_key(|workspace| workspace.number);
        let SourceLayout {
            usual,
            gaps,
            border,
            scroller,
            tile,
            floating,
        } = source.layout;
        Ok(Config {
            settings: Settings {
                fixed,
                dynamic: source.dynamic_workspaces,
                show_again_goes_back: source.show_again_goes_back,
                focus_follows_pointer: source.focus_follows_pointer,
                gaps: gaps.into(),
                layout: usual.in_model(),
                scroller: scroller.into(),
                tile: tile.into(),
                floating: floating.into(),
                scratch_workspaces,
                scratchpads,
            },
            border,
            gpu: source.gpu,
            outputs: source.outputs,
            keyboard,
            devices: Devices {
                kinds: source.input,
                named: source.devices,
            },
            cursor: source.cursor.into(),
            clipboard: source.clipboard,
            dragging: source.dragging.into(),
            notices: source.notices,
            binds,
            rules,
            panel_rules,
            programs: source.programs,
            startup: source.startup,
            workspace_startup,
            scratch_workspace_startup,
            scratchpad_programs,
            locker: source.locker,
            env: source.env,
            strict_protocols: source.strict_protocols,
            sandbox_grants: source.sandbox_grants,
            written: Written(evaluated.value().clone()),
        })
    }
}

fn fixed_workspace((name, source): (String, SourceWorkspace)) -> FixedWorkspace {
    FixedWorkspace {
        number: source.number,
        name: Some(name),
        output: source.output.map(OutputIdentity),
        layout: source.layout.map(InModel::in_model),
    }
}

impl From<SourceScratchpad> for ScratchpadSettings {
    fn from(source: SourceScratchpad) -> Self {
        let size = source.width.zip(source.height);
        let size = size.map(|(width, height)| (width.in_model(), height.in_model()));
        let has_place = source.position.is_some() || size.is_some();
        let (x, y) = source
            .position
            .map(rules::SourcePosition::anchors)
            .unwrap_or_default();
        Self {
            has_program: source.program.is_some(),
            spot: has_place.then_some(Spot { x, y, size }),
            hides_without_focus: source.hide_without_focus,
            is_everywhere: source.everywhere,
            group: source.group,
        }
    }
}

impl From<SourceGaps> for Gaps {
    fn from(source: SourceGaps) -> Self {
        Self {
            inner: source.inner,
            outer: source.outer,
            none_when_alone: source.none_when_alone,
        }
    }
}

impl From<SourceScroller> for ScrollerSettings {
    fn from(source: SourceScroller) -> Self {
        let lengths =
            |source: Vec<ipc::Length>| source.into_iter().map(InModel::in_model).collect();
        Self {
            default_width: source.default_width.in_model(),
            preset_widths: lengths(source.preset_widths),
            preset_heights: lengths(source.preset_heights),
            centering: match source.centering {
                SourceCentering::Never => Centering::Never,
                SourceCentering::Always => Centering::Always,
                SourceCentering::OnOverflow => Centering::OnOverflow,
            },
            center_single: source.center_single,
        }
    }
}

impl From<SourceTile> for TileSettings {
    fn from(source: SourceTile) -> Self {
        Self {
            side: source.side.in_model(),
            share: millionths(source.share).unsigned_abs(),
            masters: source.masters,
            new_is_master: source.new_is_master,
        }
    }
}

impl From<SourceFloating> for FloatingSettings {
    fn from(source: SourceFloating) -> Self {
        Self {
            place: match source.place {
                SourcePlace::Free => FloatingPlace::Free,
                SourcePlace::Center => FloatingPlace::Center,
                SourcePlace::Pointer => FloatingPlace::Pointer,
            },
            remember: source.remember,
            raise: match source.raise {
                SourceRaise::Never => Raise::Never,
                SourceRaise::OnClick => Raise::OnClick,
                SourceRaise::OnFocus => Raise::OnFocus,
            },
            snap: source.snap,
            drag_out: source.drag_out,
            pins_over_fullscreen: source.pins_over_fullscreen,
        }
    }
}

/// The unit in which the model counts parts of a space.
pub(crate) fn millionths(fraction: f64) -> i32 {
    (fraction * 1_000_000.0).round() as i32
}
