use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsFd, OwnedFd},
};

use rustix::{
    fs::{OFlags, fcntl_setfl},
    pipe::{PipeFlags, pipe_with},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    backend::ObjectId,
    delegate_noop, event_created_child,
    protocol::{
        wl_data_device::WlDataDevice,
        wl_data_device_manager::WlDataDeviceManager,
        wl_data_offer::{self, WlDataOffer},
        wl_data_source::WlDataSource,
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
    },
};
use wayland_protocols::{
    ext::data_control::v1::client::{
        ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
        ext_data_control_manager_v1::ExtDataControlManagerV1,
        ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
        ext_data_control_source_v1::{self, ExtDataControlSourceV1},
    },
    wp::primary_selection::zv1::client::{
        zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
        zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
        zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
        zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
    },
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};

use crate::{Client, client::State};

/// The protocol with which a client copies and pastes, and what it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Board {
    /// What programs with the focus copy.
    Clipboard,
    /// What is selected in the program with the focus.
    Primary,
    /// The clipboard, for a tool that never has the focus.
    ToolClipboard,
    /// What is selected, for a tool that never has the focus.
    ToolPrimary,
    /// The clipboard, for a tool that knows only the older protocol.
    OldToolClipboard,
    /// What is selected, for a tool that knows only the older protocol.
    OldToolPrimary,
}

/// What a client writes when somebody wants what it copied.
#[derive(Debug, Clone)]
pub enum Written {
    /// All of it.
    Bytes(Vec<u8>),
    /// This, but without ever saying that it is complete.
    Unfinished(Vec<u8>),
    /// This many zeros.
    Zeros(u64),
}

impl From<&str> for Written {
    fn from(text: &str) -> Self {
        Self::Bytes(text.into())
    }
}

/// Identifies something that a [`Client`] copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Copied(usize);

/// Identifies something that a [`Client`] pastes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pasted(usize);

#[derive(Debug, Default)]
pub(crate) struct Selections {
    pub(crate) data: Option<WlDataDeviceManager>,
    primary: Option<ZwpPrimarySelectionDeviceManagerV1>,
    tools: Option<ExtDataControlManagerV1>,
    old_tools: Option<ZwlrDataControlManagerV1>,
    pub(crate) data_device: Option<WlDataDevice>,
    primary_device: Option<ZwpPrimarySelectionDeviceV1>,
    tool_device: Option<ExtDataControlDeviceV1>,
    old_tool_device: Option<ZwlrDataControlDeviceV1>,
    types: Vec<(ObjectId, Vec<String>)>,
    offers: BTreeMap<Board, Offer>,
    sources: Vec<SourceState>,
    writing: Vec<Writing>,
    pastes: Vec<PasteState>,
}

#[derive(Debug, Clone)]
pub(crate) enum Offer {
    Data(WlDataOffer),
    Primary(ZwpPrimarySelectionOfferV1),
    Tool(ExtDataControlOfferV1),
    OldTool(ZwlrDataControlOfferV1),
}

#[derive(Debug)]
pub(crate) enum Object {
    Data(WlDataSource),
    Primary(ZwpPrimarySelectionSourceV1),
    Tool(ExtDataControlSourceV1),
    OldTool(ZwlrDataControlSourceV1),
}

#[derive(Debug)]
struct SourceState {
    object: Object,
    contents: Vec<(String, Written)>,
    asked: Vec<String>,
    is_cancelled: bool,
}

/// Something that somebody else reads from this client.
#[derive(Debug)]
struct Writing {
    content: Written,
    pipe: File,
    written: usize,
}

#[derive(Debug)]
struct PasteState {
    pipe: Option<File>,
    bytes: Vec<u8>,
    is_read: bool,
}

macro_rules! each {
    ($kind:ident, $value:expr, $it:ident => $action:expr) => {
        match $value {
            $kind::Data($it) => $action,
            $kind::Primary($it) => $action,
            $kind::Tool($it) => $action,
            $kind::OldTool($it) => $action,
        }
    };
}

impl Offer {
    fn id(&self) -> ObjectId {
        each!(Self, self, offer => offer.id())
    }
}

impl Writing {
    /// Writes what fits. Returns whether something is left, and whether
    /// anything happened.
    fn go_on(&mut self) -> (bool, bool) {
        let before = self.written;
        loop {
            let result = match &self.content {
                Written::Bytes(bytes) | Written::Unfinished(bytes) => {
                    self.pipe.write(&bytes[self.written..])
                }
                Written::Zeros(count) => {
                    let left = usize::try_from(*count).unwrap_or(usize::MAX) - self.written;
                    self.pipe.write(&[0; 4096][..left.min(4096)])
                }
            };
            match result {
                Ok(0) => {
                    let is_unfinished = matches!(self.content, Written::Unfinished(_));
                    return (is_unfinished, !is_unfinished || self.written > before);
                }
                Ok(count) => self.written += count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    return (true, self.written > before);
                }
                Err(_) => return (false, true),
            }
        }
    }
}

impl Selections {
    /// Writes and reads as much as possible. Returns how often that did
    /// something.
    pub(crate) fn go_on(&mut self) -> usize {
        let mut events = 0;
        self.writing.retain_mut(|writing| {
            let (is_left, has_moved) = writing.go_on();
            events += usize::from(has_moved);
            is_left
        });
        for paste in &mut self.pastes {
            let Some(pipe) = paste.pipe.as_mut().filter(|_| paste.is_read) else {
                continue;
            };
            let before = paste.bytes.len();
            match pipe.read_to_end(&mut paste.bytes) {
                Ok(_) => {
                    paste.pipe = None;
                    events += 1;
                }
                Err(error) => {
                    assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
                    events += usize::from(paste.bytes.len() > before);
                }
            }
        }
        events
    }

    /// Ends everything like a process that ends.
    pub(crate) fn end(&mut self) {
        self.writing.clear();
        self.pastes.clear();
    }

    /// Takes what the compositor offers under this name, if it is one of the
    /// protocols for copying.
    pub(crate) fn bind(
        &mut self,
        registry: &WlRegistry,
        (name, interface): (u32, &str),
        handle: &QueueHandle<State>,
    ) {
        if interface == WlDataDeviceManager::interface().name {
            self.data = Some(registry.bind(name, 3, handle, ()));
        } else if interface == ZwpPrimarySelectionDeviceManagerV1::interface().name {
            self.primary = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ExtDataControlManagerV1::interface().name {
            self.tools = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ZwlrDataControlManagerV1::interface().name {
            self.old_tools = Some(registry.bind(name, 2, handle, ()));
        }
    }

    /// Asks to be told about selections, as far as that did not happen yet.
    pub(crate) fn listen(&mut self, seat: &WlSeat, handle: &QueueHandle<State>) {
        if let (Some(manager), None) = (&self.data, &self.data_device) {
            self.data_device = Some(manager.get_data_device(seat, handle, ()));
        }
        if let (Some(manager), None) = (&self.primary, &self.primary_device) {
            self.primary_device = Some(manager.get_device(seat, handle, ()));
        }
        if let (Some(manager), None) = (&self.tools, &self.tool_device) {
            self.tool_device = Some(manager.get_data_device(seat, handle, ()));
        }
        if let (Some(manager), None) = (&self.old_tools, &self.old_tool_device) {
            self.old_tool_device = Some(manager.get_data_device(seat, handle, ()));
        }
    }

    /// The name of what is copied or dragged next.
    pub(crate) fn next(&self) -> Copied {
        Copied(self.sources.len())
    }

    /// Keeps something that others can have now.
    pub(crate) fn add(&mut self, object: Object, contents: &[(&str, Written)]) {
        let contents = contents.iter();
        self.sources.push(SourceState {
            object,
            contents: contents
                .map(|(mime, content)| ((*mime).to_owned(), content.clone()))
                .collect(),
            asked: Vec::new(),
            is_cancelled: false,
        });
    }

    /// Notes that nobody wants something any more.
    pub(crate) fn cancel(&mut self, copied: Copied) {
        self.sources[copied.0].is_cancelled = true;
    }

    /// The types of something that is offered.
    pub(crate) fn types(&self, offer: &ObjectId) -> Option<&[String]> {
        let mut types = self.types.iter();
        let types = types.find(|(id, _)| id == offer);
        types.map(|(_, types)| types.as_slice())
    }

    pub(crate) fn found(&mut self, offer: ObjectId) {
        self.types.push((offer, Vec::new()));
    }

    fn describe(&mut self, offer: &ObjectId, mime: String) {
        let mut types = self.types.iter_mut();
        let (_, types) = types
            .find(|(id, _)| id == offer)
            .expect("an offer is announced before its types");
        types.push(mime);
    }

    pub(crate) fn select(&mut self, board: Board, offer: Option<Offer>) {
        match offer {
            Some(offer) => self.offers.insert(board, offer),
            None => self.offers.remove(&board),
        };
    }

    pub(crate) fn write(&mut self, source: Copied, mime: String, pipe: OwnedFd) {
        let source = &mut self.sources[source.0];
        let mut contents = source.contents.iter();
        let content = contents.find(|(known, _)| *known == mime);
        let content = content.expect("the client offered this type").1.clone();
        source.asked.push(mime);
        fcntl_setfl(&pipe, OFlags::NONBLOCK).expect("a pipe need not block");
        self.writing.push(Writing {
            content,
            pipe: pipe.into(),
            written: 0,
        });
    }
}

impl Client {
    /// Copies something, given as its types and what is written for each.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn copy(&mut self, board: Board, contents: &[(&str, Written)]) -> Copied {
        let handle = self.handle();
        let press = self.last_press().unwrap_or_default();
        let selections = self.selections();
        let id = selections.next();
        let types = contents.iter().map(|(mime, _)| (*mime).to_owned());
        let object = match board {
            Board::Clipboard => {
                let manager = selections.data.as_ref().expect("there is a clipboard");
                let source = manager.create_data_source(&handle, id);
                types.for_each(|mime| source.offer(mime));
                let device = selections.data_device.as_ref().expect("the client listens");
                device.set_selection(Some(&source), press);
                Object::Data(source)
            }
            Board::Primary => {
                let manager = selections.primary.as_ref().expect("text can be selected");
                let source = manager.create_source(&handle, id);
                types.for_each(|mime| source.offer(mime));
                let device = &selections.primary_device;
                let device = device.as_ref().expect("the client listens");
                device.set_selection(Some(&source), press);
                Object::Primary(source)
            }
            Board::ToolClipboard | Board::ToolPrimary => {
                let manager = selections.tools.as_ref().expect("tools are allowed");
                let source = manager.create_data_source(&handle, id);
                types.for_each(|mime| source.offer(mime));
                let device = selections.tool_device.as_ref().expect("the client listens");
                match board {
                    Board::ToolClipboard => device.set_selection(Some(&source)),
                    _ => device.set_primary_selection(Some(&source)),
                }
                Object::Tool(source)
            }
            Board::OldToolClipboard | Board::OldToolPrimary => {
                let manager = selections.old_tools.as_ref().expect("tools are allowed");
                let source = manager.create_data_source(&handle, id);
                types.for_each(|mime| source.offer(mime));
                let device = &selections.old_tool_device;
                let device = device.as_ref().expect("the client listens");
                match board {
                    Board::OldToolClipboard => device.set_selection(Some(&source)),
                    _ => device.set_primary_selection(Some(&source)),
                }
                Object::OldTool(source)
            }
        };
        selections.add(object, contents);
        id
    }

    /// Empties the clipboard.
    ///
    /// # Panics
    ///
    /// Panics when the client does not listen to it.
    pub fn clear_clipboard(&mut self) {
        let press = self.last_press().unwrap_or_default();
        let device = self.selections().data_device.as_ref();
        device
            .expect("the client listens")
            .set_selection(None, press);
    }

    /// Does not offer something any more that it copied.
    pub fn withdraw(&mut self, copied: Copied) {
        each!(Object, &self.selections().sources[copied.0].object, source => source.destroy());
    }

    /// Whether the compositor said that something else was copied since.
    pub fn is_replaced(&mut self, copied: Copied) -> bool {
        self.selections().sources[copied.0].is_cancelled
    }

    /// The types that somebody wanted to have, in their order.
    pub fn asked(&mut self, copied: Copied) -> &[String] {
        &self.selections().sources[copied.0].asked
    }

    /// The types of what this client can paste, or nothing when there is
    /// nothing.
    pub fn offered(&mut self, board: Board) -> Option<&[String]> {
        let selections = self.selections();
        let id = selections.offers.get(&board)?.id();
        selections.types(&id)
    }

    /// Begins to paste what it can paste now.
    ///
    /// # Panics
    ///
    /// Panics when there is nothing to paste.
    pub fn paste(&mut self, board: Board, mime: &str) -> Pasted {
        self.start_paste(board, mime, true)
    }

    /// Asks for what it can paste now, but never reads it.
    ///
    /// # Panics
    ///
    /// Panics when there is nothing to paste.
    pub fn paste_without_reading(&mut self, board: Board, mime: &str) -> Pasted {
        self.start_paste(board, mime, false)
    }

    fn start_paste(&mut self, board: Board, mime: &str, is_read: bool) -> Pasted {
        let selections = self.selections();
        let offer = selections.offers.get(&board);
        let offer = offer.expect("there is something to paste").clone();
        self.receive(offer, mime, is_read)
    }

    pub(crate) fn receive(&mut self, offer: Offer, mime: &str, is_read: bool) -> Pasted {
        let (ours, theirs) = pipe_with(PipeFlags::CLOEXEC).expect("a pipe can be created");
        fcntl_setfl(&ours, OFlags::NONBLOCK).expect("a pipe need not block");
        each!(Offer, offer, offer => offer.receive(mime.to_owned(), theirs.as_fd()));
        self.flush();
        let selections = self.selections();
        selections.pastes.push(PasteState {
            pipe: Some(ours.into()),
            bytes: Vec::new(),
            is_read,
        });
        Pasted(selections.pastes.len() - 1)
    }

    /// Reads this many bytes, or as many as there are now.
    ///
    /// # Panics
    ///
    /// Panics when the pipe breaks.
    pub fn read_part(&mut self, pasted: Pasted, len: usize) {
        let paste = &mut self.selections().pastes[pasted.0];
        let pipe = paste.pipe.as_mut().expect("it is not complete");
        let mut part = vec![0; len];
        let count = pipe.read(&mut part).expect("there is something to read");
        paste.bytes.extend_from_slice(&part[..count]);
    }

    /// Starts to read everything that it did not read so far.
    pub fn read(&mut self, pasted: Pasted) {
        self.selections().pastes[pasted.0].is_read = true;
    }

    /// What was pasted, once it is complete.
    pub fn pasted(&mut self, pasted: Pasted) -> Option<&[u8]> {
        let paste = &self.selections().pastes[pasted.0];
        paste.pipe.is_none().then_some(paste.bytes.as_slice())
    }

    /// Forgets what the compositor said about selections and asks again.
    pub fn renew_selections(&mut self) {
        let selections = self.selections();
        if let Some(device) = selections.data_device.take() {
            device.release();
        }
        if let Some(device) = selections.primary_device.take() {
            device.destroy();
        }
        selections.offers.clear();
        self.listen_to_selections();
    }
}

macro_rules! offers {
    ($($offer:ident, $module:ident;)*) => {$(
        impl Dispatch<$offer, ()> for State {
            fn event(
                state: &mut Self,
                offer: &$offer,
                event: $module::Event,
                (): &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let $module::Event::Offer { mime_type } = event {
                    state.selections.describe(&offer.id(), mime_type);
                }
            }
        }
    )*};
}

offers! {
    WlDataOffer, wl_data_offer;
    ZwpPrimarySelectionOfferV1, zwp_primary_selection_offer_v1;
    ExtDataControlOfferV1, ext_data_control_offer_v1;
    ZwlrDataControlOfferV1, zwlr_data_control_offer_v1;
}

macro_rules! sources {
    ($($source:ident, $module:ident;)*) => {$(
        impl Dispatch<$source, Copied> for State {
            fn event(
                state: &mut Self,
                _: &$source,
                event: $module::Event,
                copied: &Copied,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $module::Event::Send { mime_type, fd } => {
                        state.selections.write(*copied, mime_type, fd);
                    }
                    $module::Event::Cancelled => {
                        state.selections.cancel(*copied);
                    }
                    _ => {}
                }
            }
        }
    )*};
}

sources! {
    ZwpPrimarySelectionSourceV1, zwp_primary_selection_source_v1;
    ExtDataControlSourceV1, ext_data_control_source_v1;
    ZwlrDataControlSourceV1, zwlr_data_control_source_v1;
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_primary_selection_device_v1::Event::DataOffer { offer } => {
                state.selections.found(offer.id());
            }
            zwp_primary_selection_device_v1::Event::Selection { id } => {
                let offer = id.map(Offer::Primary);
                state.selections.select(Board::Primary, offer);
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (ZwpPrimarySelectionOfferV1, ()),
    ]);
}

macro_rules! tools {
    ($($device:ident, $module:ident, $offer:ident, $kind:ident, $clipboard:ident, $primary:ident;)*) => {$(
        impl Dispatch<$device, ()> for State {
            fn event(
                state: &mut Self,
                _: &$device,
                event: $module::Event,
                (): &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let selections = &mut state.selections;
                match event {
                    $module::Event::DataOffer { id } => selections.found(id.id()),
                    $module::Event::Selection { id } => {
                        selections.select(Board::$clipboard, id.map(Offer::$kind));
                    }
                    $module::Event::PrimarySelection { id } => {
                        selections.select(Board::$primary, id.map(Offer::$kind));
                    }
                    _ => {}
                }
            }

            event_created_child!(State, $device, [
                $module::EVT_DATA_OFFER_OPCODE => ($offer, ()),
            ]);
        }
    )*};
}

tools! {
    ExtDataControlDeviceV1, ext_data_control_device_v1, ExtDataControlOfferV1, Tool, ToolClipboard, ToolPrimary;
    ZwlrDataControlDeviceV1, zwlr_data_control_device_v1, ZwlrDataControlOfferV1, OldTool, OldToolClipboard, OldToolPrimary;
}

delegate_noop!(State: WlDataDeviceManager);
delegate_noop!(State: ZwpPrimarySelectionDeviceManagerV1);
delegate_noop!(State: ExtDataControlManagerV1);
delegate_noop!(State: ZwlrDataControlManagerV1);
