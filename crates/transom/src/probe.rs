//! Asks a graphics card what is connected to it, and what it could show.

use std::io;

use smithay::{
    backend::{allocator::Fourcc, drm::DrmDevice},
    output::Mode as OutputMode,
    reexports::drm::control::{
        AtomicCommitFlags, Device, Mode, ModeFlags, ModeTypeFlags, ResourceHandle,
        atomic::AtomicModeReq,
        connector::{self, State},
        crtc, framebuffer, plane,
        property::{self, Value},
    },
};

use crate::{edid::Monitor, modes::Offer, monitors::Head};

/// A connector with a monitor.
#[derive(Debug)]
pub(crate) struct Connected {
    info: connector::Info,
    monitor: Monitor,
    /// The parts of the graphics card that can drive it, the present one first.
    pub(crate) crtcs: Vec<crtc::Handle>,
    /// What says that the connection does not work, if it does not.
    failure: Option<property::Handle>,
}

/// What a connector says about its connection when that works.
const LINK_WORKS: property::RawValue = 0;

/// What a part of the graphics card should show on a monitor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Route {
    pub(crate) connector: connector::Handle,
    pub(crate) crtc: crtc::Handle,
    pub(crate) mode: Mode,
}

impl Connected {
    /// The name of the connector, such as `DP-1`.
    pub(crate) fn name(&self) -> String {
        let info = &self.info;
        format!("{}-{}", info.interface().as_str(), info.interface_id())
    }

    pub(crate) fn handle(&self) -> connector::Handle {
        self.info.handle()
    }

    /// The mode that this offer stands for.
    pub(crate) fn mode(&self, wanted: Offer) -> Option<Mode> {
        let mut modes = self.info.modes().iter();
        modes.find(|mode| offer(mode) == wanted).copied()
    }

    /// Sets the connection up again if it does not work. Returns whether that
    /// was necessary.
    ///
    /// # Errors
    ///
    /// Fails when the graphics card cannot do it.
    pub(crate) fn mend(&self, device: &DrmDevice) -> io::Result<bool> {
        let Some(property) = self.failure else {
            return Ok(false);
        };
        device.set_property(self.handle(), property, LINK_WORKS)?;
        Ok(true)
    }

    /// What there is to know about the monitor.
    pub(crate) fn head(&self) -> Head {
        let (width, height) = self.info.size().unwrap_or_default();
        let millimeters = |size: u32| i32::try_from(size).unwrap_or(0);
        Head {
            connector: self.name(),
            monitor: self.monitor.clone(),
            offers: self.info.modes().iter().map(offer).collect(),
            size: (millimeters(width), millimeters(height)),
            subpixel: self.info.subpixel().into(),
            is_virtual: false,
        }
    }
}

/// Every connector with a monitor that shows a desktop, in the order of the
/// graphics card.
pub(crate) fn connected(device: &DrmDevice) -> io::Result<Vec<Connected>> {
    let resources = device.resource_handles()?;
    let mut found = Vec::new();
    for connector in resources.connectors() {
        let info = device.get_connector(*connector, true)?;
        let is_headset = property(device, *connector, "non-desktop")
            .and_then(|(info, value)| info.value_type().convert_value(value).as_boolean());
        if info.state() != State::Connected || is_headset == Some(true) {
            continue;
        }
        let present = info.current_encoder().and_then(|encoder| {
            let encoder = device.get_encoder(encoder).ok()?;
            encoder.crtc()
        });
        let encoders = info.encoders().iter();
        let possible = encoders
            .filter_map(|encoder| device.get_encoder(*encoder).ok())
            .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()));
        let monitor = property(device, *connector, "EDID")
            .and_then(|(info, value)| info.value_type().convert_value(value).as_blob())
            .and_then(|blob| device.get_property_blob(blob).ok())
            .and_then(|data| Monitor::read(&data));
        let link = property(device, *connector, "link-status");
        let failure = link.filter(|(_, value)| *value != LINK_WORKS);
        found.push(Connected {
            failure: failure.map(|(info, _)| info.handle()),
            crtcs: present.into_iter().chain(possible).collect(),
            monitor: monitor.unwrap_or_default(),
            info,
        });
    }
    Ok(found)
}

/// What a part of the graphics card says about something.
fn property(
    device: &DrmDevice,
    object: impl ResourceHandle,
    name: &str,
) -> Option<(property::Info, property::RawValue)> {
    let properties = device.get_properties(object).ok()?;
    properties.into_iter().find_map(|(property, value)| {
        let info = device.get_property(property).ok()?;
        (info.name().to_str() == Ok(name)).then_some((info, value))
    })
}

fn offer(mode: &Mode) -> Offer {
    Offer {
        size: mode.size(),
        refresh: u32::try_from(OutputMode::from(*mode).refresh).unwrap_or(0),
        is_preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
        is_interlaced: mode.flags().contains(ModeFlags::INTERLACE),
    }
}

/// Asks the driver whether exactly these monitors can show something at the same
/// time, without the other pictures that a graphics card can lay over one
/// another. This changes nothing. Old drivers cannot say it.
///
/// # Errors
///
/// Fails when they cannot, or when nobody knows.
pub(crate) fn test(device: &DrmDevice, routes: &[Route]) -> io::Result<()> {
    if !device.is_atomic() || routes.is_empty() {
        return Ok(());
    }
    let sizes = routes.iter().map(|route| route.mode.size());
    let size = sizes.fold((0, 0), |size, (width, height)| {
        (size.0.max(u32::from(width)), size.1.max(u32::from(height)))
    });
    let buffer = device.create_dumb_buffer(size, Fourcc::Xrgb8888, 32)?;
    let result = device.add_framebuffer(&buffer, 24, 32).and_then(|picture| {
        let result = test_with(device, routes, picture);
        device.destroy_framebuffer(picture).and(result)
    });
    device.destroy_dumb_buffer(buffer).and(result)
}

/// Asks whether all monitors can show a part of the same picture.
fn test_with(device: &DrmDevice, routes: &[Route], picture: framebuffer::Handle) -> io::Result<()> {
    let mut request = Request {
        device,
        properties: AtomicModeReq::new(),
    };
    let resources = device.resource_handles()?;
    let route_of = |crtc| routes.iter().find(|route| route.crtc == crtc);
    for connector in resources.connectors() {
        let route = routes.iter().find(|route| route.connector == *connector);
        let crtc = Value::CRTC(route.map(|route| route.crtc));
        request.set(*connector, "CRTC_ID", crtc)?;
    }
    let mut blobs = Vec::new();
    for crtc in resources.crtcs() {
        let route = route_of(*crtc);
        let mode = match route {
            Some(route) => device.create_property_blob(&route.mode)?,
            None => Value::Blob(0),
        };
        blobs.extend(match mode {
            Value::Blob(blob) if route.is_some() => Some(blob),
            _ => None,
        });
        request.set(*crtc, "MODE_ID", mode)?;
        request.set(*crtc, "ACTIVE", Value::Boolean(route.is_some()))?;
    }
    let mut planes = Vec::new();
    for route in routes {
        let plane = main_plane(device, route.crtc, &planes)?;
        planes.push(plane);
        let (width, height) = route.mode.size();
        let (width, height) = (u64::from(width), u64::from(height));
        for (name, value) in [
            ("FB_ID", Value::Framebuffer(Some(picture))),
            ("CRTC_ID", Value::CRTC(Some(route.crtc))),
            ("SRC_X", Value::UnsignedRange(0)),
            ("SRC_Y", Value::UnsignedRange(0)),
            ("SRC_W", Value::UnsignedRange(width << 16)),
            ("SRC_H", Value::UnsignedRange(height << 16)),
            ("CRTC_X", Value::SignedRange(0)),
            ("CRTC_Y", Value::SignedRange(0)),
            ("CRTC_W", Value::UnsignedRange(width)),
            ("CRTC_H", Value::UnsignedRange(height)),
        ] {
            request.set(plane, name, value)?;
        }
    }
    for plane in device.plane_handles()? {
        if !planes.contains(&plane) {
            request.set(plane, "FB_ID", Value::Framebuffer(None))?;
            request.set(plane, "CRTC_ID", Value::CRTC(None))?;
        }
    }
    let flags = AtomicCommitFlags::TEST_ONLY | AtomicCommitFlags::ALLOW_MODESET;
    let result = device.atomic_commit(flags, request.properties);
    for blob in blobs {
        device.destroy_property_blob(blob)?;
    }
    result
}

/// The plane that shows the main picture of `crtc` and that nobody has.
fn main_plane(
    device: &DrmDevice,
    crtc: crtc::Handle,
    taken: &[plane::Handle],
) -> io::Result<plane::Handle> {
    let planes = device.planes(&crtc).map_err(io::Error::other)?;
    let planes = planes.primary.iter().map(|plane| plane.handle);
    let free: Vec<_> = planes.filter(|plane| !taken.contains(plane)).collect();
    let has_it = |plane: &&plane::Handle| {
        let info = device.get_plane(**plane);
        info.is_ok_and(|info| info.crtc() == Some(crtc))
    };
    let plane = free.iter().find(has_it).or(free.first());
    plane.copied().ok_or(io::ErrorKind::NotFound.into())
}

/// Changes that a driver gets all at once.
struct Request<'a> {
    device: &'a DrmDevice,
    properties: AtomicModeReq,
}

impl Request<'_> {
    fn set(&mut self, object: impl ResourceHandle, name: &str, value: Value<'_>) -> io::Result<()> {
        let (info, _) = property(self.device, object, name).ok_or(io::ErrorKind::NotFound)?;
        self.properties.add_property(object, info.handle(), value);
        Ok(())
    }
}

/// Gives each one of its wishes to as many as possible. Nobody gets the same,
/// and earlier wishes are better.
pub(crate) fn assign<T: Copy + PartialEq>(wishes: &[Vec<T>]) -> Vec<Option<T>> {
    let mut given = vec![None; wishes.len()];
    for index in 0..wishes.len() {
        give(index, wishes, &mut given, &mut Vec::new());
    }
    given
}

/// Gives one of its wishes to `index`, and something else to the one that had
/// it. Returns whether that is possible.
fn give<T: Copy + PartialEq>(
    index: usize,
    wishes: &[Vec<T>],
    given: &mut [Option<T>],
    tried: &mut Vec<T>,
) -> bool {
    for wish in &wishes[index] {
        if tried.contains(wish) {
            continue;
        }
        tried.push(*wish);
        let owner = given.iter().position(|it| *it == Some(*wish));
        if owner.is_none_or(|owner| give(owner, wishes, given, tried)) {
            given[index] = Some(*wish);
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
