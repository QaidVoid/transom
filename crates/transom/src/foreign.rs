//! Windows to which windows of other programs may belong, such as the one for
//! which a file chooser of another process opens.

use std::fmt::Write;

use rustix::{
    io,
    rand::{GetRandomFlags, getrandom},
};
use smithay::{
    reexports::{
        wayland_protocols::xdg::foreign::zv2::server::{
            zxdg_exported_v2::{self, ZxdgExportedV2},
            zxdg_exporter_v2::{self, ZxdgExporterV2},
            zxdg_imported_v2::{self, ZxdgImportedV2},
            zxdg_importer_v2::{self, ZxdgImporterV2},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
            protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        compositor::with_states,
        shell::{
            is_toplevel_equivalent, is_valid_parent,
            xdg::{XdgShellHandler, XdgToplevelSurfaceData},
        },
    },
};
use tracing::warn;

use crate::{
    compositor::State,
    virtual_input::{Listed, Offer},
};

/// Offers the protocol of this module.
pub(crate) fn offer(display: &DisplayHandle) {
    display.create_global::<State, ZxdgExporterV2, _>(1, Offer);
    display.create_global::<State, ZxdgImporterV2, _>(1, Offer);
}

/// All windows that programs let others refer to.
#[derive(Debug, Default)]
pub(crate) struct Exports {
    list: Vec<Export>,
}

#[derive(Debug)]
struct Export {
    object: ZxdgExportedV2,
    /// What others have to know to refer to the window.
    name: String,
    surface: WlSurface,
    imports: Vec<Import>,
}

#[derive(Debug)]
struct Import {
    object: ZxdgImportedV2,
    child: Option<WlSurface>,
}

/// A name that nobody can guess.
fn secret() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom(&mut bytes, GetRandomFlags::empty())?;
    Ok(bytes.iter().fold(String::new(), |mut name, byte| {
        let _ = write!(name, "{byte:02x}");
        name
    }))
}

impl State {
    fn export(&mut self, object: ZxdgExportedV2, surface: WlSurface) {
        match secret() {
            Ok(name) => {
                object.handle(name.clone());
                self.exports.list.push(Export {
                    object,
                    name,
                    surface,
                    imports: Vec::new(),
                });
            }
            Err(error) => warn!(%error, "a window cannot be shared without random numbers"),
        }
    }

    fn import(&mut self, object: ZxdgImportedV2, name: &str) {
        let mut exports = self.exports.list.iter_mut();
        match exports.find(|export| export.name == name) {
            Some(export) => export.imports.push(Import {
                object,
                child: None,
            }),
            None => object.destroyed(),
        }
    }

    /// Lets a window belong to the one that `object` refers to. The relation is
    /// checked before anything else, because a window that belonged to itself
    /// would have no end.
    fn adopt(&mut self, object: &ZxdgImportedV2, child: WlSurface) {
        let mut exports = self.exports.list.iter_mut();
        let found = exports.find_map(|export| {
            let mut imports = export.imports.iter_mut();
            let import = imports.find(|import| import.object == *object)?;
            Some((import, &export.surface))
        });
        let Some((import, parent)) = found else {
            return;
        };
        if !is_toplevel_equivalent(&child) || !is_valid_parent(&child, parent) {
            object.post_error(
                zxdg_imported_v2::Error::InvalidSurface,
                "the surface cannot belong to that window",
            );
            return;
        }
        let parent = parent.clone();
        let former = import.child.replace(child.clone());
        if let Some(former) = former.filter(|former| *former != child) {
            self.abandon(&former, &parent);
        }
        self.set_parent(&child, Some(parent));
    }

    /// Ends the relation of a window to its parent, if it still has that one.
    fn abandon(&mut self, child: &WlSurface, parent: &WlSurface) {
        let toplevel = self.xdg_shell_state().toplevel_surfaces().iter();
        let mut toplevel = toplevel.filter(|toplevel| toplevel.wl_surface() == child);
        if toplevel.any(|toplevel| toplevel.parent().as_ref() == Some(parent)) {
            self.set_parent(child, None);
        }
    }

    fn set_parent(&mut self, child: &WlSurface, parent: Option<WlSurface>) {
        let mut toplevels = self.xdg_shell_state().toplevel_surfaces().iter();
        let toplevel = toplevels.find(|toplevel| toplevel.wl_surface() == child);
        let Some(toplevel) = toplevel.cloned() else {
            return;
        };
        with_states(child, |states| {
            if let Some(role) = states.data_map.get::<XdgToplevelSurfaceData>() {
                role.lock()
                    .expect("nobody panicked with the window locked")
                    .parent = parent;
            }
        });
        self.parent_changed(toplevel);
    }
}

impl GlobalDispatch2<ZxdgExporterV2, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZxdgExporterV2>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl GlobalDispatch2<ZxdgImporterV2, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZxdgImporterV2>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ZxdgExporterV2, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        exporter: &ZxdgExporterV2,
        request: zxdg_exporter_v2::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_exporter_v2::Request::ExportToplevel { id, surface } = request {
            let object = init.init(id, Listed);
            if is_toplevel_equivalent(&surface) {
                state.export(object, surface);
            } else {
                exporter.post_error(
                    zxdg_exporter_v2::Error::InvalidSurface,
                    "only windows can be exported",
                );
            }
        }
    }
}

impl Dispatch2<ZxdgExportedV2, State> for Listed {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ZxdgExportedV2,
        _: zxdg_exported_v2::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZxdgExportedV2) {
        let mut exports = state.exports.list.iter();
        let Some(index) = exports.position(|export| export.object == *object) else {
            return;
        };
        let export = state.exports.list.swap_remove(index);
        for import in export.imports {
            import.object.destroyed();
            if let Some(child) = import.child {
                state.abandon(&child, &export.surface);
            }
        }
    }
}

impl Dispatch2<ZxdgImporterV2, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ZxdgImporterV2,
        request: zxdg_importer_v2::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_importer_v2::Request::ImportToplevel { id, handle } = request {
            state.import(init.init(id, Listed), &handle);
        }
    }
}

impl Dispatch2<ZxdgImportedV2, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZxdgImportedV2,
        request: zxdg_imported_v2::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        if let zxdg_imported_v2::Request::SetParentOf { surface } = request {
            state.adopt(object, surface);
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZxdgImportedV2) {
        let mut exports = state.exports.list.iter_mut();
        let ended = exports.find_map(|export| {
            let mut imports = export.imports.iter();
            let index = imports.position(|import| import.object == *object)?;
            let import = export.imports.swap_remove(index);
            Some((import.child?, export.surface.clone()))
        });
        if let Some((child, parent)) = ended {
            state.abandon(&child, &parent);
        }
    }
}
