//! What windows say about themselves and about each other beyond their name and
//! title: dialogs, their kind, and the bell.

use smithay::{
    reexports::{
        wayland_protocols::xdg::{
            dialog::v1::server::{
                xdg_dialog_v1::{self, XdgDialogV1},
                xdg_wm_dialog_v1::{self, XdgWmDialogV1},
            },
            shell::server::xdg_toplevel::XdgToplevel,
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
            protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        alpha_modifier::AlphaModifierState,
        compositor::with_states,
        shell::xdg::{
            ToplevelSurface, XdgShellHandler, XdgToplevelSurfaceData, dialog::ToplevelDialogHint,
        },
        xdg_system_bell::{XdgSystemBellHandler, XdgSystemBellState},
        xdg_toplevel_tag::{XdgToplevelTagHandler, XdgToplevelTagManager},
    },
};

use crate::{
    compositor::{State, root},
    virtual_input::{Listed, Offer},
};

/// Offers the protocols of this module.
pub(crate) fn offer(display: &DisplayHandle) {
    AlphaModifierState::new::<State>(display);
    display.create_global::<State, XdgWmDialogV1, _>(1, Offer);
    XdgSystemBellState::new::<State>(display);
    XdgToplevelTagManager::new::<State>(display);
}

/// Notes what kind of dialog a window is. Returns what it was before.
fn set_kind(toplevel: &ToplevelSurface, kind: ToplevelDialogHint) -> ToplevelDialogHint {
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        let role = data.map(|data| data.lock().expect("nobody panicked with it locked"));
        let kind = role.map(|mut role| std::mem::replace(&mut role.dialog_hint, kind));
        kind.unwrap_or_default()
    })
}

/// Marks an object that says what kind of dialog this window is. The window does
/// not know the object, because two that know each other would never be freed.
#[derive(Debug)]
struct DialogOf(XdgToplevel);

impl DialogOf {
    fn set(&self, state: &mut State, kind: ToplevelDialogHint) {
        if let Some(toplevel) = state.xdg_shell_state().get_toplevel(&self.0)
            && set_kind(&toplevel, kind) != kind
        {
            state.windows.adopted(&toplevel);
        }
    }
}

impl GlobalDispatch2<XdgWmDialogV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<XdgWmDialogV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<XdgWmDialogV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        manager: &XdgWmDialogV1,
        request: xdg_wm_dialog_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        let xdg_wm_dialog_v1::Request::GetXdgDialog { id, toplevel } = request else {
            return;
        };
        let window = state.xdg_shell_state().get_toplevel(&toplevel);
        init.init(id, DialogOf(toplevel));
        let Some(window) = window else {
            return;
        };
        if set_kind(&window, ToplevelDialogHint::Dialog) == ToplevelDialogHint::Unknown {
            state.windows.adopted(&window);
        } else {
            manager.post_error(
                xdg_wm_dialog_v1::Error::AlreadyUsed,
                "the window is a dialog already",
            );
        }
    }
}

impl Dispatch2<XdgDialogV1, State> for DialogOf {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &XdgDialogV1,
        request: xdg_dialog_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        match request {
            xdg_dialog_v1::Request::SetModal => self.set(state, ToplevelDialogHint::Modal),
            xdg_dialog_v1::Request::UnsetModal => self.set(state, ToplevelDialogHint::Dialog),
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, _: &XdgDialogV1) {
        self.set(state, ToplevelDialogHint::Unknown);
    }
}

impl XdgToplevelTagHandler for State {
    fn set_tag(&mut self, toplevel: XdgToplevel, _: String) {
        if let Some(toplevel) = self.xdg_shell_state().get_toplevel(&toplevel) {
            self.windows.renamed(&toplevel);
        }
    }
}

impl XdgSystemBellHandler for State {
    fn ring(&mut self, surface: Option<WlSurface>) {
        if let Some(surface) = surface.map(|surface| root(&surface)) {
            let host = self.popups.host_of(&surface).unwrap_or(&surface);
            self.windows.rang(host);
        }
    }
}
