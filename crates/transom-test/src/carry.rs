use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, event_created_child,
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::DndAction,
        wl_data_offer::WlDataOffer,
        wl_data_source::{self, WlDataSource},
        wl_surface::WlSurface,
    },
};

use crate::{
    Board, Client, Copied, Pasted, Place, Window, Written,
    client::State,
    clipboard::{Object, Offer},
};

/// Something that the compositor told a client about what the user drags over
/// it. Positions are relative to the surface.
#[derive(Debug, Clone, PartialEq)]
pub enum CarryEvent {
    /// It came over this surface at this position, with these types.
    Entered(Place, (f64, f64), Vec<String>),
    /// It moved to this position.
    Moved((f64, f64)),
    /// It is not over the client any more.
    Left,
    /// The user let go of it.
    Dropped,
}

/// What a client knows about something that the user drags over it, and about
/// what the user drags out of it.
#[derive(Debug, Default)]
pub(crate) struct Carries {
    /// The type that the client takes, if any.
    wanted: Option<String>,
    offer: Option<WlDataOffer>,
    /// What was dropped, until the client has taken it.
    dropped: Option<WlDataOffer>,
    events: Vec<CarryEvent>,
    icon: Option<WlSurface>,
    /// What the client let the user drag that somebody took completely.
    finished: Vec<Copied>,
}

impl Client {
    /// Lets the user drag something out of a window, with the button that was
    /// pressed last. `icon` is the side and the color of the square that goes
    /// with the pointer.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn start_carrying(
        &mut self,
        window: Window,
        contents: &[(&str, Written)],
        icon: Option<(i32, [u8; 3])>,
    ) -> Copied {
        let handle = self.handle();
        let press = self.last_press().unwrap_or_default();
        let origin = self.surface(window).clone();
        let icon = icon.map(|(side, color)| (self.create_icon(), side, color));
        let selections = self.selections();
        let id = selections.next();
        let manager = selections.data.as_ref().expect("there is a clipboard");
        let source = manager.create_data_source(&handle, id);
        for (mime, _) in contents {
            source.offer((*mime).to_owned());
        }
        source.set_actions(DndAction::Copy | DndAction::Move);
        let device = selections.data_device.as_ref().expect("the client listens");
        let surface = icon.as_ref().map(|(surface, ..)| surface);
        device.start_drag(Some(&source), &origin, surface, press);
        selections.add(Object::Data(source), contents);
        if let Some((_, side, color)) = icon {
            self.redraw_icon(side, color, (0, 0));
        }
        id
    }

    /// Lets the user drag something out of a window that is for nobody else.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn start_carrying_privately(&mut self, window: Window) {
        let press = self.last_press().unwrap_or_default();
        let origin = self.surface(window).clone();
        let device = self.selections().data_device.as_ref();
        let device = device.expect("the client listens");
        device.start_drag(None, &origin, None, press);
    }

    fn create_icon(&mut self) -> WlSurface {
        let icon = self.create_surface();
        self.carries().icon = Some(icon.clone());
        icon
    }

    /// Draws what goes with the pointer again, and moves its content.
    ///
    /// # Panics
    ///
    /// Panics when nothing goes with the pointer.
    pub fn redraw_icon(&mut self, side: i32, color: [u8; 3], by: (i32, i32)) {
        let icon = self.carries().icon.clone();
        self.fill(&icon.expect("there is an icon"), side, color, by);
    }

    /// Takes this type from now on when the user drags something over the
    /// client that has it, or nothing.
    pub fn want_carried(&mut self, mime: Option<&str>) {
        self.carries().wanted = mime.map(str::to_owned);
    }

    /// What the compositor said since the last call about something that the
    /// user drags over this client.
    pub fn take_carry_events(&mut self) -> Vec<CarryEvent> {
        std::mem::take(&mut self.carries().events)
    }

    /// Begins to read what was dropped on this client.
    ///
    /// # Panics
    ///
    /// Panics when nothing was dropped.
    pub fn take_dropped(&mut self, mime: &str) -> Pasted {
        let offer = self.carries().dropped.clone();
        let offer = offer.expect("something was dropped");
        self.receive(Offer::Data(offer), mime, true)
    }

    /// Says that it has everything that it wants of what was dropped.
    ///
    /// # Panics
    ///
    /// Panics when nothing was dropped.
    pub fn finish_dropped(&mut self) {
        let offer = self.carries().dropped.take();
        let offer = offer.expect("something was dropped");
        offer.finish();
        offer.destroy();
    }

    /// Whether the client that took something said that it has everything.
    pub fn is_finished(&mut self, carried: Copied) -> bool {
        self.carries().finished.contains(&carried)
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event;
        match event {
            Event::DataOffer { id } => state.selections.found(id.id()),
            Event::Selection { id } => {
                let offer = id.map(Offer::Data);
                state.selections.select(Board::Clipboard, offer);
            }
            Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                let place = state.place(&surface).expect("the surface exists");
                let types = id.as_ref().and_then(|id| state.selections.types(&id.id()));
                let types = types.unwrap_or_default().to_vec();
                let carries = &mut state.carries;
                if let Some(offer) = &id {
                    let wanted = carries.wanted.clone();
                    let wanted = wanted.filter(|wanted| types.contains(wanted));
                    let actions = match wanted {
                        Some(_) => DndAction::Copy,
                        None => DndAction::None,
                    };
                    offer.accept(serial, wanted);
                    offer.set_actions(actions, actions);
                }
                carries.offer = id;
                let event = CarryEvent::Entered(place, (x, y), types);
                carries.events.push(event);
            }
            Event::Motion { x, y, .. } => {
                state.carries.events.push(CarryEvent::Moved((x, y)));
            }
            Event::Leave => {
                state.carries.offer = None;
                state.carries.events.push(CarryEvent::Left);
            }
            Event::Drop => {
                state.carries.dropped = state.carries.offer.take();
                state.carries.events.push(CarryEvent::Dropped);
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataSource, Copied> for State {
    fn event(
        state: &mut Self,
        _: &WlDataSource,
        event: wl_data_source::Event,
        copied: &Copied,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                state.selections.write(*copied, mime_type, fd);
            }
            wl_data_source::Event::Cancelled => state.selections.cancel(*copied),
            wl_data_source::Event::DndFinished => state.carries.finished.push(*copied),
            _ => {}
        }
    }
}
