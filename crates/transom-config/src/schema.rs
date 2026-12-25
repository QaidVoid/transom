//! The settings in the shape of the prelude, and their way into the model.
//!
//! Every type here mirrors a type of the prelude. A field that only one side
//! has is an error when a configuration is read.

use std::collections::BTreeMap;

use serde::Deserialize;
use stav::{Diagnostics, Evaluated};
use transom_core::{
    Centering, FixedWorkspace, FloatingPlace, FloatingSettings, Gaps, OutputIdentity, Raise,
    ScrollerSettings, Settings, TileSettings,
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
        let source = self;
        let mut errors = Vec::new();
        let rules = rules::read(source.rules, evaluated, &mut errors);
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
        let binds = reader.read(binds, &source.programs, &layouts);
        if !reader.errors.is_empty() {
            return Err(evaluated.diagnostics(reader.errors));
        }
        let startups = source.workspaces.values();
        let startups = startups.map(|source| (source.number, source.startup.clone()));
        let workspace_startup = startups.collect();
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
