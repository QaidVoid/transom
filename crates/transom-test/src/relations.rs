use std::collections::HashMap;

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop, protocol::wl_registry::WlRegistry,
};
use wayland_protocols::{
    wp::alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    xdg::{
        dialog::v1::client::{xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1},
        foreign::zv2::client::{
            zxdg_exported_v2::{self, ZxdgExportedV2},
            zxdg_exporter_v2::ZxdgExporterV2,
            zxdg_imported_v2::ZxdgImportedV2,
            zxdg_importer_v2::ZxdgImporterV2,
        },
        system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
        toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
    },
};

use crate::{Client, Place, Window, client::State};

/// What a client says about its windows beyond their name and title.
#[derive(Debug, Default)]
pub(crate) struct Relations {
    alpha: Option<WpAlphaModifierV1>,
    dialogs: Option<XdgWmDialogV1>,
    modal: HashMap<Window, XdgDialogV1>,
    exporter: Option<ZxdgExporterV2>,
    importer: Option<ZxdgImporterV2>,
    bell: Option<XdgSystemBellV1>,
    tags: Option<XdgToplevelTagManagerV1>,
    exported: Option<ZxdgExportedV2>,
    handle: Option<String>,
}

impl Relations {
    pub(crate) fn bind(
        &mut self,
        registry: &WlRegistry,
        (name, interface): (u32, &str),
        handle: &QueueHandle<State>,
    ) {
        match interface {
            "wp_alpha_modifier_v1" => self.alpha = Some(registry.bind(name, 1, handle, ())),
            "xdg_wm_dialog_v1" => self.dialogs = Some(registry.bind(name, 1, handle, ())),
            "zxdg_exporter_v2" => self.exporter = Some(registry.bind(name, 1, handle, ())),
            "zxdg_importer_v2" => self.importer = Some(registry.bind(name, 1, handle, ())),
            "xdg_system_bell_v1" => self.bell = Some(registry.bind(name, 1, handle, ())),
            "xdg_toplevel_tag_manager_v1" => {
                self.tags = Some(registry.bind(name, 1, handle, ()));
            }
            _ => {}
        }
    }
}

fn offered<T: Proxy + Clone>(global: Option<&T>) -> T {
    let name = T::interface().name;
    let global = global.unwrap_or_else(|| panic!("the compositor does not offer {name}"));
    global.clone()
}

/// The parent of a window that belongs to another client.
#[derive(Debug)]
pub struct ForeignParent(ZxdgImportedV2);

impl ForeignParent {
    /// Ends the relation.
    pub fn end(self) {
        self.0.destroy();
    }
}

impl Client {
    /// Makes a window as opaque as this part of the largest number, from its next
    /// commit on.
    pub fn set_alpha(&mut self, window: Window, alpha: u32) {
        let manager = offered(self.state().relations.alpha.as_ref());
        let surface = self.surface_at(Place::Main(window)).expect("it exists");
        let modifier = manager.get_surface(surface, &self.handle(), ());
        modifier.set_multiplier(alpha);
    }

    /// Says that a window has to be dealt with before its parent, or not any
    /// more.
    ///
    /// # Panics
    ///
    /// Panics when it says the same twice.
    pub fn set_modal(&mut self, window: Window, is_modal: bool) {
        let known = self.state_mut().relations.modal.remove(&window);
        assert_ne!(known.is_some(), is_modal, "this was said before");
        if let Some(dialog) = known {
            dialog.destroy();
            return;
        }
        let manager = offered(self.state().relations.dialogs.as_ref());
        let dialog = manager.get_xdg_dialog(self.toplevel(window), &self.handle(), ());
        dialog.set_modal();
        self.state_mut().relations.modal.insert(window, dialog);
    }

    /// Gives a window a tag, which says what kind of window it is.
    pub fn set_tag(&mut self, window: Window, tag: &str) {
        let manager = offered(self.state().relations.tags.as_ref());
        manager.set_toplevel_tag(self.toplevel(window), tag.to_owned());
    }

    /// Rings the bell, for a surface or for none.
    pub fn ring(&mut self, place: Option<Place>) {
        let bell = offered(self.state().relations.bell.as_ref());
        bell.ring(place.and_then(|place| self.surface_at(place)));
    }

    /// Lets other clients refer to a window. The name for it comes with the next
    /// events.
    pub fn export(&mut self, window: Window) {
        let exporter = offered(self.state().relations.exporter.as_ref());
        let surface = self.surface_at(Place::Main(window)).expect("it exists");
        let exported = exporter.export_toplevel(surface, &self.handle(), ());
        self.state_mut().relations.exported = Some(exported);
    }

    /// Lets nobody refer to the window any more.
    pub fn end_export(&mut self) {
        if let Some(exported) = self.state_mut().relations.exported.take() {
            exported.destroy();
        }
    }

    /// The name under which others can refer to the window.
    pub fn exported(&self) -> Option<&str> {
        self.state().relations.handle.as_deref()
    }

    /// Lets a window belong to one of another client.
    pub fn set_foreign_parent(&mut self, window: Window, name: &str) -> ForeignParent {
        let importer = offered(self.state().relations.importer.as_ref());
        let imported = importer.import_toplevel(name.to_owned(), &self.handle(), ());
        let surface = self.surface_at(Place::Main(window)).expect("it exists");
        imported.set_parent_of(surface);
        ForeignParent(imported)
    }
}

impl Dispatch<ZxdgExportedV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            state.relations.handle = Some(handle);
        }
    }
}

delegate_noop!(State: WpAlphaModifierV1);
delegate_noop!(State: WpAlphaModifierSurfaceV1);
delegate_noop!(State: XdgWmDialogV1);
delegate_noop!(State: XdgDialogV1);
delegate_noop!(State: XdgSystemBellV1);
delegate_noop!(State: XdgToplevelTagManagerV1);
delegate_noop!(State: ZxdgExporterV2);
delegate_noop!(State: ZxdgImporterV2);
delegate_noop!(State: ignore ZxdgImportedV2);
