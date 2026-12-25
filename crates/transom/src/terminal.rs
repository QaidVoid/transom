//! A session on the monitors of this machine, started from a terminal.

use std::{io, time::Duration};

use calloop::{Dispatcher, EventLoop, LoopHandle};
use smithay::{
    backend::{
        drm::{DrmEvent, DrmEventMetadata, DrmEventTime},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        session::{
            Event, Session,
            libseat::{self, LibSeatSession, LibSeatSessionNotifier},
        },
        udev::{UdevBackend, UdevEvent},
    },
    reexports::{
        input::{Libinput, event::EventTrait},
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind,
    },
};
use tracing::{error, info};
use transom_config::Config;

use crate::{
    backend::Backend,
    compositor::Compositor,
    displays::{Displays, OpenError as DisplayError},
    feedback::Sight,
    gpus::{self, Missing},
    input,
    session::now,
};

/// How long the start waits until the session may use the devices.
const PATIENCE: Duration = Duration::from_secs(5);

/// The reasons why a session cannot use the devices of this machine.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// Nobody hands out the devices.
    #[error("there is no seat for this session, start `elogind` or `seatd` and use a terminal")]
    Seat(#[from] libseat::Error),
    /// Another session has the devices.
    #[error("another session uses the monitors")]
    Busy,
    /// There is no graphics card to use.
    #[error(transparent)]
    Card(#[from] Missing),
    /// The monitors cannot be used.
    #[error(transparent)]
    Displays(#[from] DisplayError),
    /// Monitors are connected, but none of them can show anything.
    #[error("no monitor is connected that works")]
    NoMonitor,
    /// The keyboards and mice cannot be used.
    #[error("the input devices could not be opened")]
    Input,
    /// The event loop does not work.
    #[error("the event loop failed")]
    Loop(#[from] calloop::Error),
    /// The compositor could not be set up.
    #[error("the compositor could not be set up")]
    Io(#[from] io::Error),
}

/// Takes the monitors and the input devices of the seat that this process
/// belongs to. The second result can switch to another terminal.
///
/// The settings of the graphics cards are read here, so that one which has to
/// be left alone is never opened.
pub(crate) fn open(
    handle: &LoopHandle<'static, Compositor>,
    config: &Config,
) -> Result<(Compositor, LibSeatSession), OpenError> {
    let (mut session, events) = LibSeatSession::new()?;
    let events = wait(events, &session)?;
    let gpu = gpus::find(&session.seat(), &config.gpu)?;
    info!(card = %gpu.card.display(), render = ?gpu.render, "chose a graphics card");
    let (displays, frames) = Displays::open(&mut session, &gpu)?;
    let card = displays.id();
    let backend = Backend::Displays(Box::new(displays));
    let mut compositor = Compositor::new(backend, handle.clone(), now())?;
    if !compositor.use_monitors(&config.outputs, now()) {
        return Err(OpenError::NoMonitor);
    }
    let insert_failed = |error: calloop::Error| OpenError::Loop(error);
    handle
        .insert_source(frames, |event, metadata, compositor| match event {
            DrmEvent::VBlank(crtc) => compositor.appeared(crtc, sight(metadata.as_ref())),
            DrmEvent::Error(error) => error!(%error, "the graphics card failed"),
        })
        .map_err(|error| insert_failed(error.into()))?;

    handle
        .insert_source(
            UdevBackend::new(session.seat())?,
            move |event, _, compositor| {
                if matches!(event, UdevEvent::Changed { device_id } if device_id == card) {
                    compositor.look_at_monitors();
                }
            },
        )
        .map_err(|error| insert_failed(error.into()))?;

    let mut devices = Libinput::new_with_udev(LibinputSessionInterface::from(session.clone()));
    devices
        .udev_assign_seat(&session.seat())
        .map_err(|()| OpenError::Input)?;
    handle
        .insert_source(
            LibinputInputBackend::new(devices.clone()),
            |event, (), compositor| handle_input(event, compositor),
        )
        .map_err(|error| insert_failed(error.into()))?;
    handle
        .insert_source(events, move |event, (), compositor| match event {
            Event::PauseSession => {
                info!("another session uses the monitors now");
                devices.suspend();
                compositor.pause(now());
            }
            Event::ActivateSession => {
                info!("the monitors belong to this session again");
                if devices.resume().is_err() {
                    error!("the input devices could not be opened again");
                }
                compositor.resume(now());
            }
        })
        .map_err(|error| insert_failed(error.into()))?;
    Ok((compositor, session))
}

fn handle_input(event: InputEvent<LibinputInputBackend>, compositor: &mut Compositor) {
    let output = match &event {
        InputEvent::PointerMotionAbsolute { event } => {
            let device = event.device();
            compositor.output_of(&device)
        }
        _ => None,
    };
    match event {
        InputEvent::DeviceAdded { device } => compositor.devices().add(device),
        InputEvent::DeviceRemoved { device } => compositor.devices().remove(&device),
        event => input::handle(event, output, compositor, now()),
    }
}

/// Waits until the session may open devices.
fn wait(
    events: LibSeatSessionNotifier,
    session: &LibSeatSession,
) -> Result<LibSeatSessionNotifier, OpenError> {
    if session.is_active() {
        return Ok(events);
    }
    let mut event_loop: EventLoop<'_, ()> = EventLoop::try_new()?;
    let events = Dispatcher::new(events, |_, (), ()| {});
    let token = event_loop.handle().register_dispatcher(events.clone())?;
    let end = now() + PATIENCE;
    while !session.is_active() {
        let left = end.saturating_sub(now());
        if left.is_zero() {
            return Err(OpenError::Busy);
        }
        event_loop.dispatch(left, &mut ())?;
    }
    event_loop.handle().remove(token);
    drop(event_loop);
    Ok(events.into_source_inner())
}

/// When a frame became visible, or the present time when the graphics card uses
/// another clock.
fn sight(metadata: Option<&DrmEventMetadata>) -> Sight {
    let kind = Kind::Vsync | Kind::HwCompletion;
    let (at, kind) = match metadata.map(|metadata| metadata.time) {
        Some(DrmEventTime::Monotonic(at)) if !at.is_zero() => (at, kind | Kind::HwClock),
        _ => (now(), kind),
    };
    Sight {
        at,
        sequence: metadata.map_or(0, |metadata| metadata.sequence.into()),
        kind,
    }
}
