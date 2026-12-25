//! Decides which clients may use the protocols that reach beyond their own
//! windows.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
};

use transom_config::{Config, Protocol, SandboxGrant};

/// Where a client comes from. The compositor finds that out by itself and
/// never asks the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The compositor started it, over a connection of its own, because the
    /// configuration lists its protocols under this name.
    Program(String),
    /// It runs in a sandbox.
    Sandbox {
        /// The name of the sandbox engine, if it gave one.
        engine: Option<String>,
        /// The name that the engine gave to the application, if it gave one.
        app_id: Option<String>,
    },
    /// Anything else that runs as the user.
    Ordinary,
}

/// Who may use an interface that the compositor offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Everyone,
    Privileged(Protocol),
}

/// The rule for every interface that the compositor offers. One that is
/// missing here is hidden from every client.
fn access(interface: &str) -> Option<Access> {
    Some(match interface {
        "wl_compositor"
        | "wl_data_device_manager"
        | "wl_output"
        | "wl_seat"
        | "wl_shm"
        | "wl_subcompositor"
        | "wp_alpha_modifier_v1"
        | "wp_commit_timing_manager_v1"
        | "wp_cursor_shape_manager_v1"
        | "wp_fifo_manager_v1"
        | "wp_fractional_scale_manager_v1"
        | "wp_linux_drm_syncobj_manager_v1"
        | "wp_pointer_warp_v1"
        | "wp_presentation"
        | "wp_single_pixel_buffer_manager_v1"
        | "wp_viewporter"
        | "xdg_activation_v1"
        | "xdg_system_bell_v1"
        | "xdg_toplevel_tag_manager_v1"
        | "xdg_wm_base"
        | "xdg_wm_dialog_v1"
        | "zwp_idle_inhibit_manager_v1"
        | "zwp_keyboard_shortcuts_inhibit_manager_v1"
        | "zwp_linux_dmabuf_v1"
        | "zwp_pointer_constraints_v1"
        | "zwp_primary_selection_device_manager_v1"
        | "zwp_relative_pointer_manager_v1"
        | "zwp_text_input_manager_v3"
        | "zxdg_decoration_manager_v1"
        | "zxdg_exporter_v2"
        | "zxdg_importer_v2"
        | "zxdg_output_manager_v1" => Access::Everyone,
        _ => Access::Privileged(privilege(interface)?),
    })
}

/// The beginnings of the names of privileged interfaces. The objects that a
/// client creates through one of them have the same beginning.
const PRIVILEGED: [(&str, Protocol); 19] = [
    ("ext_data_control_", Protocol::DataControl),
    (
        "ext_foreign_toplevel_image_capture_source_",
        Protocol::Capture,
    ),
    ("ext_foreign_toplevel_", Protocol::ForeignWindows),
    ("ext_idle_", Protocol::IdleNotify),
    ("ext_image_", Protocol::Capture),
    ("ext_output_image_capture_source_", Protocol::Capture),
    ("ext_session_lock_", Protocol::SessionLock),
    ("ext_workspace_", Protocol::ForeignWindows),
    ("wp_security_context_", Protocol::SecurityContext),
    ("zwlr_data_control_", Protocol::DataControl),
    ("zwlr_foreign_toplevel_", Protocol::ForeignWindows),
    ("zwlr_gamma_control_", Protocol::Gamma),
    ("zwlr_layer_", Protocol::LayerShell),
    ("zwlr_output_", Protocol::OutputManagement),
    ("zwlr_screencopy_", Protocol::Capture),
    ("zwlr_virtual_pointer_", Protocol::VirtualInput),
    ("zwp_input_method_", Protocol::InputMethod),
    ("zwp_input_popup_surface_", Protocol::InputMethod),
    ("zwp_virtual_keyboard_", Protocol::VirtualInput),
];

/// What a client needs for an object with this interface, if that is anything.
pub(crate) fn privilege(interface: &str) -> Option<Protocol> {
    let mut known = PRIVILEGED.iter();
    let (_, protocol) = known.find(|(name, _)| interface.starts_with(name))?;
    Some(*protocol)
}

/// What the configuration says about privileged protocols.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trust {
    is_strict: bool,
    programs: BTreeMap<String, BTreeSet<Protocol>>,
    sandboxes: Vec<SandboxGrant>,
}

impl Trust {
    /// Trusts nobody.
    pub(crate) fn none() -> Self {
        Self {
            is_strict: true,
            programs: BTreeMap::new(),
            sandboxes: Vec::new(),
        }
    }

    fn allows(&self, source: &Source, protocol: Protocol) -> bool {
        match source {
            Source::Program(name) => self
                .programs
                .get(name)
                .is_some_and(|protocols| protocols.contains(&protocol)),
            Source::Sandbox {
                engine: Some(engine),
                app_id: Some(app_id),
            } => {
                let mut grants = self.sandboxes.iter();
                protocol != Protocol::SecurityContext
                    && grants.any(|grant| {
                        grant.engine == *engine
                            && grant.app_id == *app_id
                            && grant.protocols.contains(&protocol)
                    })
            }
            Source::Sandbox { .. } => false,
            Source::Ordinary => !self.is_strict,
        }
    }
}

impl From<&Config> for Trust {
    fn from(config: &Config) -> Self {
        let programs = config.programs.iter();
        Self {
            is_strict: config.strict_protocols,
            programs: programs
                .filter_map(|(name, program)| Some((name.clone(), program.protocols.clone()?)))
                .collect(),
            sandboxes: config.sandbox_grants.clone(),
        }
    }
}

/// The present rules, which every client looks at through its [`Pass`].
#[derive(Debug, Clone)]
pub(crate) struct Rules(Arc<RwLock<Trust>>);

impl Rules {
    pub(crate) fn new() -> Self {
        Self(Arc::new(RwLock::new(Trust::none())))
    }

    pub(crate) fn set(&self, trust: Trust) {
        *self.0.write().unwrap_or_else(|error| error.into_inner()) = trust;
    }

    pub(crate) fn pass(&self, source: Source) -> Pass {
        Pass {
            source,
            rules: self.clone(),
        }
    }
}

/// What a client carries with it to be let in or not.
#[derive(Debug)]
pub(crate) struct Pass {
    source: Source,
    rules: Rules,
}

impl Pass {
    /// Whether the client may see and use an interface.
    pub(crate) fn admits(&self, interface: &str) -> bool {
        match access(interface) {
            Some(Access::Everyone) => true,
            Some(Access::Privileged(protocol)) => self.allows(protocol),
            None => false,
        }
    }

    /// Whether the client may use a privileged protocol now.
    pub(crate) fn allows(&self, protocol: Protocol) -> bool {
        let rules = self.rules.0.read();
        rules.is_ok_and(|trust| trust.allows(&self.source, protocol))
    }
}
