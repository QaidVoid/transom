//! The settings in the shape of the prelude, and their way into the model.
//!
//! Every type here mirrors a type of the prelude. A field that only one side
//! has is an error when a configuration is read.

use std::collections::BTreeMap;

use serde::Deserialize;
use stav::{Diagnostics, Evaluated};
use transom_core::{
    Centering, Direction, FixedWorkspace, Gaps, LayoutKind, Length, OutputIdentity,
    ScrollerSettings, Settings, TileSettings,
};

use crate::{
    action,
    binds::{self, SourceBind, SourceModKey, SourceMode},
    clipboard::Clipboard,
    config::{Config, Program, SandboxGrant},
    cursor,
    devices::{DeviceKinds, DeviceSettings, Devices},
    dragging, keyboard,
    keys::Modifiers,
    notices::Notices,
    outputs::{Gpu, OutputSettings},
    rules,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    workspaces: BTreeMap<String, SourceWorkspace>,
    dynamic_workspaces: bool,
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
    binds: BTreeMap<String, action::Source>,
    detailed_binds: BTreeMap<String, SourceBind>,
    modes: BTreeMap<String, SourceMode>,
    rules: Vec<rules::Source>,
    programs: BTreeMap<String, Program>,
    startup: Vec<String>,
    env: BTreeMap<String, String>,
    strict_protocols: bool,
    sandbox_grants: Vec<SandboxGrant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceWorkspace {
    number: u32,
    output: Option<String>,
    layout: Option<SourceLayoutName>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceLayout {
    usual: SourceLayoutName,
    gaps: SourceGaps,
    border: i32,
    scroller: SourceScroller,
    tile: SourceTile,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceLayoutName {
    Scroller,
    Tile,
    Monocle,
    Floating,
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
    default_width: SourceLength,
    preset_widths: Vec<SourceLength>,
    preset_heights: Vec<SourceLength>,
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
    side: SourceDirection,
    share: f64,
    masters: u32,
    new_is_master: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceDirection {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SourceLength {
    Share { fraction: f64 },
    Px { pixels: i32 },
}

impl Source {
    /// Turns the settings of an evaluated configuration into those of the
    /// compositor.
    pub(crate) fn into_config(self, evaluated: &Evaluated) -> Result<Config, Diagnostics> {
        let source = self;
        let mut errors = Vec::new();
        let rules = rules::read(source.rules, evaluated, &mut errors);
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
        let mut fixed: Vec<_> = source.workspaces.into_iter().map(fixed_workspace).collect();
        fixed.sort_by_key(|workspace| workspace.number);
        let SourceLayout {
            usual,
            gaps,
            border,
            scroller,
            tile,
        } = source.layout;
        Ok(Config {
            settings: Settings {
                fixed,
                dynamic: source.dynamic_workspaces,
                focus_follows_pointer: source.focus_follows_pointer,
                gaps: gaps.into(),
                layout: usual.into(),
                scroller: scroller.into(),
                tile: tile.into(),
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
            programs: source.programs,
            startup: source.startup,
            env: source.env,
            strict_protocols: source.strict_protocols,
            sandbox_grants: source.sandbox_grants,
        })
    }
}

fn fixed_workspace((name, source): (String, SourceWorkspace)) -> FixedWorkspace {
    FixedWorkspace {
        number: source.number,
        name: Some(name),
        output: source.output.map(OutputIdentity),
        layout: source.layout.map(Into::into),
    }
}

impl From<SourceLayoutName> for LayoutKind {
    fn from(source: SourceLayoutName) -> Self {
        match source {
            SourceLayoutName::Scroller => Self::Scroller,
            SourceLayoutName::Tile => Self::Tile,
            SourceLayoutName::Monocle => Self::Monocle,
            SourceLayoutName::Floating => Self::Floating,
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
        let lengths = |source: Vec<SourceLength>| source.into_iter().map(Into::into).collect();
        Self {
            default_width: source.default_width.into(),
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
            side: source.side.into(),
            share: millionths(source.share).unsigned_abs(),
            masters: source.masters,
            new_is_master: source.new_is_master,
        }
    }
}

impl From<SourceDirection> for Direction {
    fn from(source: SourceDirection) -> Self {
        match source {
            SourceDirection::Left => Self::Left,
            SourceDirection::Right => Self::Right,
            SourceDirection::Up => Self::Up,
            SourceDirection::Down => Self::Down,
        }
    }
}

impl From<SourceLength> for Length {
    fn from(source: SourceLength) -> Self {
        match source {
            SourceLength::Share { fraction } => Self::Share(millionths(fraction)),
            SourceLength::Px { pixels } => Self::Pixels(pixels),
        }
    }
}

/// The unit in which the model counts parts of a space.
pub(crate) fn millionths(fraction: f64) -> i32 {
    (fraction * 1_000_000.0).round() as i32
}
