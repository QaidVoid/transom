//! A client that sends anything. It writes the bytes itself, because a library
//! would refuse what is not allowed.

use std::{
    collections::HashMap,
    fmt,
    fs::File,
    io::{ErrorKind, IoSlice, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, OwnedFd},
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
    process,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use arbitrary::{Result, Unstructured};
use rustix::{
    fs::{MemfdFlags, ftruncate, memfd_create},
    net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg},
};
use transom_core::{Action, WindowRef};
use wayland_client::{
    Proxy,
    backend::protocol::{AllowNull, ArgumentType, Interface, MessageDesc},
    protocol::{
        wl_callback::WlCallback, wl_compositor::WlCompositor,
        wl_data_device_manager::WlDataDeviceManager, wl_display::WlDisplay, wl_output::WlOutput,
        wl_registry::WlRegistry, wl_seat::WlSeat, wl_shm::WlShm, wl_subcompositor::WlSubcompositor,
    },
};
use wayland_protocols::{
    ext::{
        data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1,
        foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1,
        image_capture_source::v1::client::{
            ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
            ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        },
        image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
        session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        workspace::v1::client::ext_workspace_manager_v1::ExtWorkspaceManagerV1,
    },
    wp::{
        alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1,
        commit_timing::v1::client::wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
        cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        fifo::v1::client::wp_fifo_manager_v1::WpFifoManagerV1,
        fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
        linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        linux_drm_syncobj::v1::client::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
        pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1,
        presentation_time::client::wp_presentation::WpPresentation,
        primary_selection::zv1::client::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
        relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1,
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        viewporter::client::wp_viewporter::WpViewporter,
    },
    xdg::{
        activation::v1::client::xdg_activation_v1::XdgActivationV1,
        decoration::zv1::client::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1,
        foreign::zv2::client::{
            zxdg_exporter_v2::ZxdgExporterV2, zxdg_importer_v2::ZxdgImporterV2,
        },
        shell::client::xdg_wm_base::XdgWmBase,
        system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
        toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
        xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1,
    },
};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
};
use wayland_protocols_wlr::{
    data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
    gamma_control::v1::client::zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
    layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1,
    output_management::v1::client::zwlr_output_manager_v1::ZwlrOutputManagerV1,
    output_power_management::v1::client::zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
    screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
    virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
};

use crate::Harness;

const A: u32 = 30;
const SHIFT: u32 = 42;
const LEFT: u32 = 0x110;

/// The number of the object that every connection begins with.
const DISPLAY: u32 = 1;

/// How many bytes the files have that this client shares.
const SHARED: u32 = 1 << 18;

/// How many numbers from events are remembered. Many of them are serials.
const REMEMBERED: usize = 16;

/// Everything that the compositor offers.
fn known() -> [&'static Interface; 54] {
    [
        WlCompositor::interface(),
        WlDataDeviceManager::interface(),
        WlOutput::interface(),
        WlSeat::interface(),
        WlShm::interface(),
        WlSubcompositor::interface(),
        ExtDataControlManagerV1::interface(),
        ExtForeignToplevelImageCaptureSourceManagerV1::interface(),
        ExtForeignToplevelListV1::interface(),
        ExtIdleNotifierV1::interface(),
        ExtImageCopyCaptureManagerV1::interface(),
        ExtOutputImageCaptureSourceManagerV1::interface(),
        ExtSessionLockManagerV1::interface(),
        ExtWorkspaceManagerV1::interface(),
        WpAlphaModifierV1::interface(),
        WpCommitTimingManagerV1::interface(),
        WpCursorShapeManagerV1::interface(),
        WpFifoManagerV1::interface(),
        WpFractionalScaleManagerV1::interface(),
        WpLinuxDrmSyncobjManagerV1::interface(),
        WpPointerWarpV1::interface(),
        WpPresentation::interface(),
        WpSecurityContextManagerV1::interface(),
        WpSinglePixelBufferManagerV1::interface(),
        WpViewporter::interface(),
        XdgActivationV1::interface(),
        XdgSystemBellV1::interface(),
        XdgToplevelTagManagerV1::interface(),
        XdgWmBase::interface(),
        XdgWmDialogV1::interface(),
        ZwlrDataControlManagerV1::interface(),
        ZwlrForeignToplevelManagerV1::interface(),
        ZwlrGammaControlManagerV1::interface(),
        ZwlrLayerShellV1::interface(),
        ZwlrOutputManagerV1::interface(),
        ZwlrOutputPowerManagerV1::interface(),
        ZwlrScreencopyManagerV1::interface(),
        ZwlrVirtualPointerManagerV1::interface(),
        ZwpIdleInhibitManagerV1::interface(),
        ZwpInputMethodManagerV2::interface(),
        ZwpKeyboardShortcutsInhibitManagerV1::interface(),
        ZwpLinuxDmabufV1::interface(),
        ZwpPointerConstraintsV1::interface(),
        ZwpPrimarySelectionDeviceManagerV1::interface(),
        ZwpRelativePointerManagerV1::interface(),
        ZwpTextInputManagerV3::interface(),
        ZwpVirtualKeyboardManagerV1::interface(),
        ZxdgDecorationManagerV1::interface(),
        ZxdgExporterV2::interface(),
        ZxdgImporterV2::interface(),
        ZxdgOutputManagerV1::interface(),
        WlDisplay::interface(),
        WlRegistry::interface(),
        WlCallback::interface(),
    ]
}

/// Requests that almost always end the connection when their arguments are
/// picked blindly. A client that sends them often does not get far.
const FATAL: [(&str, &str); 18] = [
    ("ext_image_copy_capture_frame_v1", "attach_buffer"),
    ("ext_image_copy_capture_frame_v1", "damage_buffer"),
    ("ext_image_copy_capture_manager_v1", "create_session"),
    ("ext_image_copy_capture_session_v1", "create_frame"),
    ("wl_registry", "bind"),
    ("wl_seat", "get_touch"),
    ("wl_surface", "destroy"),
    ("xdg_surface", "ack_configure"),
    ("xdg_surface", "destroy"),
    ("xdg_surface", "get_popup"),
    ("xdg_surface", "get_toplevel"),
    ("xdg_wm_base", "destroy"),
    ("zwlr_layer_surface_v1", "ack_configure"),
    ("zwlr_screencopy_frame_v1", "copy"),
    ("zwlr_screencopy_frame_v1", "copy_with_damage"),
    ("wl_display", "get_registry"),
    ("wl_shm_pool", "resize"),
    ("zwp_linux_buffer_params_v1", "create"),
];

impl Harness {
    /// Lets up to three hostile clients at a time do anything, while the user
    /// moves the pointer, clicks and types. All of them are gone in the end.
    pub fn disturb(&mut self, input: &mut Unstructured<'_>) {
        let mut clients = Vec::new();
        while !input.is_empty() && self.disturb_once(&mut clients, input).is_ok() {}
    }

    fn disturb_once(
        &mut self,
        clients: &mut Vec<Hostile>,
        input: &mut Unstructured<'_>,
    ) -> Result<()> {
        clients.retain(Hostile::is_connected);
        if clients.len() < 3 {
            clients.push(self.connect_hostile());
        }
        for client in &mut *clients {
            for _ in 0..input.int_in_range(1..=8)? {
                client.act(input)?;
            }
        }
        match input.int_in_range(0..=9)? {
            0 => self.point(input.int_in_range(0..=299)?.into(), 100.0),
            1 => {
                self.press_button(LEFT);
                self.release_button(LEFT);
            }
            2 => self.tap(&[SHIFT, A]),
            3 => self.act(Action::FocusWindow(WindowRef::Last)),
            4 => self.advance(Duration::from_millis(input.int_in_range(0..=2_000)?)),
            5 => self.show(),
            _ => self.settle(),
        }
        for client in clients {
            client.read();
        }
        Ok(())
    }
}

/// A part of a request.
#[derive(Debug)]
pub enum Argument<'a> {
    /// A number of any kind, or the number of an object.
    Number(u32),
    /// A text, or none.
    Text(Option<&'a str>),
    /// Any bytes.
    Bytes(&'a [u8]),
    /// A file.
    File(OwnedFd),
}

#[derive(Clone, Copy)]
struct Object {
    id: u32,
    interface: &'static Interface,
    version: u32,
}

/// A window that this client tries to show.
#[derive(Debug)]
struct Shown {
    surface: u32,
    role: u32,
    configure: Option<u32>,
}

/// A client that sends anything, whether it is allowed or not.
pub struct Hostile {
    stream: Option<UnixStream>,
    objects: Vec<Object>,
    interfaces: HashMap<u32, (&'static Interface, u32)>,
    globals: Vec<(u32, &'static Interface, u32)>,
    next: u32,
    input: Vec<u8>,
    numbers: Vec<u32>,
    name: String,
    windows: Vec<Shown>,
    /// The panels whose last configure has no answer yet.
    panels: Vec<(u32, u32)>,
    bound: HashMap<&'static str, u32>,
    error: Option<String>,
}

/// Leaves out the descriptions of the protocols, which refer to each other.
impl fmt::Debug for Hostile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Hostile")
            .field("windows", &self.windows)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl Hostile {
    pub(crate) fn new(stream: UnixStream) -> Self {
        stream
            .set_nonblocking(true)
            .expect("a socket can be made nonblocking");
        let mut client = Self {
            stream: Some(stream),
            objects: Vec::new(),
            interfaces: HashMap::new(),
            globals: Vec::new(),
            next: DISPLAY,
            input: Vec::new(),
            numbers: Vec::new(),
            name: String::new(),
            windows: Vec::new(),
            panels: Vec::new(),
            bound: HashMap::new(),
            error: None,
        };
        client.add(WlDisplay::interface(), 1);
        client.request(DISPLAY, "get_registry", Vec::new());
        client
    }

    /// Whether the compositor still talks to it.
    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    /// Why the compositor disconnected it, if it said that.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Ends the connection.
    pub fn leave(&mut self) {
        self.stream = None;
    }

    fn add(&mut self, interface: &'static Interface, version: u32) -> u32 {
        let id = self.next;
        self.next += 1;
        self.interfaces.insert(id, (interface, version));
        self.objects.push(Object {
            id,
            interface,
            version,
        });
        id
    }

    /// Begins to use something that the compositor offers, in its newest version.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer it.
    pub fn bind(&mut self, name: &str) -> u32 {
        let mut globals = self.globals.iter();
        let global = globals.find(|(_, interface, _)| interface.name == name);
        let (global, interface, version) = *global.unwrap_or_else(|| panic!("no {name}"));
        self.bind_as(global, interface, version)
    }

    fn bind_as(&mut self, global: u32, interface: &'static Interface, version: u32) -> u32 {
        let id = self.next;
        let arguments = vec![
            Argument::Number(global),
            Argument::Text(Some(interface.name)),
            Argument::Number(version),
            Argument::Number(id),
        ];
        self.send(DISPLAY + 1, 0, arguments);
        self.add(interface, version)
    }

    /// Something that the compositor offers and that this client uses again and
    /// again.
    fn shared(&mut self, name: &'static str) -> u32 {
        if let Some(id) = self.bound.get(name) {
            return *id;
        }
        let id = self.bind(name);
        self.bound.insert(name, id);
        id
    }

    /// Sends a request with this name. When it creates something, that comes
    /// back, and its place among the arguments is filled in.
    ///
    /// # Panics
    ///
    /// Panics when there is no such request.
    pub fn request(
        &mut self,
        object: u32,
        name: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Option<u32> {
        let (interface, version) = self.interfaces[&object];
        let mut requests = interface.requests.iter();
        let opcode = requests.position(|request| request.name == name);
        let opcode = opcode.unwrap_or_else(|| panic!("{interface} has no {name}"));
        let request = &interface.requests[opcode];
        let mut arguments = arguments.into_iter();
        let complete = request.signature.iter().map(|kind| match kind {
            ArgumentType::NewId => Argument::Number(self.next),
            _ => arguments.next().expect("there are enough arguments"),
        });
        let complete = complete.collect();
        if request.is_destructor {
            self.objects.retain(|it| it.id != object);
        }
        self.finish(object, opcode, request, complete, version)
    }

    fn finish(
        &mut self,
        object: u32,
        opcode: usize,
        request: &MessageDesc,
        arguments: Vec<Argument<'_>>,
        version: u32,
    ) -> Option<u32> {
        self.send(object, opcode, arguments);
        request
            .child_interface
            .map(|child| self.add(child, version))
    }

    fn send(&mut self, object: u32, opcode: usize, arguments: Vec<Argument<'_>>) {
        let mut bytes = Vec::new();
        let mut files = Vec::new();
        for argument in arguments {
            let mut data = |data: &[u8], end: &[u8]| {
                let length = u32::try_from(data.len() + end.len()).expect("it is short");
                bytes.extend(length.to_ne_bytes());
                bytes.extend(data);
                bytes.extend(end);
                bytes.resize(bytes.len().next_multiple_of(4), 0);
            };
            match argument {
                Argument::Number(number) => bytes.extend(number.to_ne_bytes()),
                Argument::Text(Some(text)) => data(text.as_bytes(), &[0]),
                Argument::Text(None) => bytes.extend([0; 4]),
                Argument::Bytes(array) => data(array, &[]),
                Argument::File(file) => files.push(file),
            }
        }
        let size = u32::try_from(bytes.len() + 8).expect("a request is short");
        let opcode = u32::try_from(opcode).expect("there are few requests");
        let mut message = Vec::with_capacity(bytes.len() + 8);
        message.extend(object.to_ne_bytes());
        message.extend((size << 16 | opcode).to_ne_bytes());
        message.extend(bytes);
        self.send_bytes(&message, &files);
    }

    /// Sends bytes with files. When the compositor does not read them, they are
    /// lost.
    pub fn send_bytes(&mut self, bytes: &[u8], files: &[OwnedFd]) {
        let Some(stream) = &self.stream else {
            return;
        };
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        let files: Vec<_> = files.iter().map(AsFd::as_fd).collect();
        if !files.is_empty() {
            control.push(SendAncillaryMessage::ScmRights(&files));
        }
        let flags = SendFlags::NOSIGNAL | SendFlags::DONTWAIT;
        let sent = sendmsg(stream, &[IoSlice::new(bytes)], &mut control, flags);
        if sent.is_err_and(|error| error != rustix::io::Errno::AGAIN) {
            self.read();
            self.stream = None;
        }
    }

    /// Reads the events that arrived, and returns how many bytes that were.
    pub fn read(&mut self) -> usize {
        let mut bytes = [0; 4096];
        let mut total = 0;
        while let Some(stream) = &mut self.stream {
            match stream.read(&mut bytes) {
                Ok(0) => self.stream = None,
                Ok(length) => {
                    self.input.extend(&bytes[..length]);
                    total += length;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => self.stream = None,
            }
        }
        let input = std::mem::take(&mut self.input);
        let mut rest = input.as_slice();
        while let Some((sender, opcode, body, after)) = split(rest) {
            self.follow(sender, opcode, body);
            rest = after;
        }
        self.input = rest.to_vec();
        total
    }

    fn follow(&mut self, sender: u32, opcode: usize, mut body: &[u8]) {
        let (interface, version) = self.interfaces[&sender];
        let event = &interface.events[opcode];
        let mut numbers = Vec::new();
        let mut texts = Vec::new();
        for kind in event.signature {
            match kind {
                ArgumentType::Fd => {}
                ArgumentType::Str(_) | ArgumentType::Array => {
                    let length = usize::try_from(number(&mut body)).expect("it fits");
                    let (data, rest) = body.split_at(length.next_multiple_of(4));
                    let text = &data[..length.saturating_sub(1)];
                    texts.push(String::from_utf8_lossy(text).into_owned());
                    body = rest;
                }
                _ => numbers.push(number(&mut body)),
            }
        }
        if let Some(child) = event.child_interface {
            let places = event.signature.iter();
            let mut places = places.filter(|kind| {
                !matches!(
                    kind,
                    ArgumentType::Fd | ArgumentType::Str(_) | ArgumentType::Array
                )
            });
            let place = places.position(|kind| *kind == ArgumentType::NewId);
            let id = numbers[place.expect("the event creates something")];
            self.interfaces.insert(id, (child, version));
            self.objects.push(Object {
                id,
                interface: child,
                version,
            });
        }
        match (interface.name, event.name) {
            ("wl_display", "error") => self.error = texts.pop(),
            ("wl_registry", "global") => {
                let name = &texts[0];
                let interface = known().into_iter().find(|known| known.name == name);
                let interface = interface.unwrap_or_else(|| panic!("{name} is new, so add it"));
                self.globals.push((numbers[0], interface, numbers[1]));
            }
            ("xdg_surface", "configure") => {
                for window in &mut self.windows {
                    if window.role == sender {
                        window.configure = Some(numbers[0]);
                    }
                }
            }
            ("zwlr_layer_surface_v1", "configure") => self.panels.push((sender, numbers[0])),
            ("zxdg_exported_v2", "handle") | ("xdg_activation_token_v1", "done") => {
                self.name = texts.remove(0);
            }
            _ => {}
        }
        self.numbers.extend(numbers);
        let excess = self.numbers.len().saturating_sub(REMEMBERED);
        self.numbers.drain(..excess);
    }

    /// Does something. Often that is allowed, because a client that is
    /// disconnected right away finds nothing. It never locks the session, which
    /// would rightly take that away from the others.
    ///
    /// # Errors
    ///
    /// Fails when the input is used up.
    pub fn act(&mut self, input: &mut Unstructured<'_>) -> Result<()> {
        if self.globals.is_empty() {
            return Ok(());
        }
        match input.int_in_range(0..=299)? {
            0..=29 => {
                let (name, interface, version) = *input.choose(&self.globals)?;
                let version = input.int_in_range(1..=version)?;
                if interface.name != ExtSessionLockManagerV1::interface().name {
                    self.bind_as(name, interface, version);
                }
            }
            30..=36 if self.windows.len() < 8 => {
                self.open_window();
            }
            30..=60 => self.show_window(input)?,
            61..=65 => {
                if let Some((panel, serial)) = self.panels.pop() {
                    self.request(panel, "ack_configure", vec![Argument::Number(serial)]);
                }
            }
            66 => {
                let bytes: [u8; 16] = input.arbitrary()?;
                let length = input.int_in_range(1..=16)?;
                self.send_bytes(&bytes[..length], &[]);
            }
            67 => self.leave(),
            _ => self.request_any(input)?,
        }
        Ok(())
    }

    /// Asks for a window, without waiting for an answer.
    pub fn open_window(&mut self) -> u32 {
        let compositor = self.shared("wl_compositor");
        let shell = self.shared("xdg_wm_base");
        let mut create = |object, name, arguments| {
            let created = self.request(object, name, arguments);
            created.expect("the request creates something")
        };
        let surface = create(compositor, "create_surface", Vec::new());
        let role = create(shell, "get_xdg_surface", vec![Argument::Number(surface)]);
        create(role, "get_toplevel", Vec::new());
        self.request(surface, "commit", Vec::new());
        self.windows.push(Shown {
            surface,
            role,
            configure: None,
        });
        surface
    }

    /// The oldest object of a kind that it still has.
    pub fn first(&self, name: &str) -> Option<u32> {
        let mut objects = self.objects.iter();
        let object = objects.find(|object| object.interface.name == name)?;
        Some(object.id)
    }

    /// Creates a picture.
    pub fn buffer(&mut self, width: u32, height: u32) -> u32 {
        let shm = self.shared("wl_shm");
        let arguments = vec![Argument::File(file(&[])), Argument::Number(SHARED)];
        let pool = self.request(shm, "create_pool", arguments);
        let pool = pool.expect("the request creates a pool");
        let arguments = [0, width, height, width * 4, 0].map(Argument::Number);
        let buffer = self.request(pool, "create_buffer", arguments.into());
        self.request(pool, "destroy", Vec::new());
        buffer.expect("the request creates a buffer")
    }

    fn show_window(&mut self, input: &mut Unstructured<'_>) -> Result<()> {
        if !self.windows.is_empty() {
            let index = input.choose_index(self.windows.len())?;
            let size = (input.int_in_range(1..=64)?, input.int_in_range(1..=64)?);
            self.show(index, size);
        }
        Ok(())
    }

    /// Gives its first window a picture, if the compositor has answered.
    pub fn show_first(&mut self, width: u32, height: u32) {
        self.show(0, (width, height));
    }

    fn show(&mut self, index: usize, (width, height): (u32, u32)) {
        let Shown {
            surface,
            role,
            configure,
        } = self.windows[index];
        let Some(serial) = configure else {
            return;
        };
        self.windows[index].configure = None;
        let buffer = self.buffer(width, height);
        self.request(role, "ack_configure", vec![Argument::Number(serial)]);
        let arguments = [buffer, 0, 0].map(Argument::Number);
        self.request(surface, "attach", arguments.into());
        let arguments = [0, 0, width, height].map(Argument::Number);
        self.request(surface, "damage", arguments.into());
        self.request(surface, "commit", Vec::new());
    }

    fn request_any(&mut self, input: &mut Unstructured<'_>) -> Result<()> {
        let mut kinds: Vec<_> = self.objects.iter().map(|it| it.interface.name).collect();
        kinds.sort_unstable();
        kinds.dedup();
        let kind = *input.choose(&kinds)?;
        let objects = (0..self.objects.len()).filter(|it| self.objects[*it].interface.name == kind);
        let index = *input.choose(&objects.collect::<Vec<_>>())?;
        let object = self.objects[index];
        let requests = object.interface.requests;
        if requests.is_empty() {
            return Ok(());
        }
        let opcode = input.choose_index(requests.len())?;
        let request = &requests[opcode];
        if request.since > object.version || request.is_destructor && input.ratio(9, 10)? {
            return Ok(());
        }
        if FATAL.contains(&(kind, request.name)) && input.ratio(49, 50)? {
            return Ok(());
        }
        let is_careful = input.ratio(29, 30)?;
        if is_careful && request.name == "keymap" {
            let text = crate::keymap_of("ab");
            let size = u32::try_from(text.len() + 1).expect("a keymap is short");
            let arguments = vec![
                Argument::Number(1),
                Argument::File(file(text.as_bytes())),
                Argument::Number(size),
            ];
            self.finish(object.id, opcode, request, arguments, object.version);
            return Ok(());
        }
        let text = self.text(input)?;
        let bytes: [u8; 24] = input.arbitrary()?;
        let mut kinds = request.arg_interfaces.iter();
        let mut arguments = Vec::new();
        for kind in request.signature {
            arguments.push(match kind {
                ArgumentType::Int if is_careful && request.name == "attach" => Argument::Number(0),
                ArgumentType::Int if is_careful && request.name == "create_pool" => {
                    Argument::Number(SHARED)
                }
                ArgumentType::Int | ArgumentType::Uint => Argument::Number(self.number(input)?),
                ArgumentType::Fixed => Argument::Number(self.number(input)?.wrapping_mul(256)),
                ArgumentType::Str(AllowNull::Yes) if input.ratio(1, 4)? => Argument::Text(None),
                ArgumentType::Str(_) => Argument::Text(Some(&text)),
                ArgumentType::Object(null) => {
                    let kind = kinds.next().expect("every object has a kind");
                    let fits = |object: &&Object| object.interface.name == kind.name;
                    let is_strict = input.ratio(39, 40)?;
                    let objects = self.objects.iter().filter(|it| !is_strict || fits(it));
                    let objects: Vec<_> = objects.map(|object| object.id).collect();
                    let is_none = *null == AllowNull::Yes && input.ratio(1, 4)?;
                    if objects.is_empty() || is_none {
                        if *null == AllowNull::No {
                            return Ok(());
                        }
                        Argument::Number(0)
                    } else {
                        Argument::Number(*input.choose(&objects)?)
                    }
                }
                ArgumentType::NewId => Argument::Number(self.next),
                ArgumentType::Array => Argument::Bytes(&bytes[..input.int_in_range(0..=24)?]),
                ArgumentType::Fd => Argument::File(match request.name {
                    "create_listener" if is_careful => socket(),
                    _ if input.ratio(9, 10)? => file(&[]),
                    _ => File::open("/dev/null").expect("it exists").into(),
                }),
            });
        }
        if request.is_destructor && input.ratio(49, 50)? {
            self.objects.swap_remove(index);
            self.bound.retain(|_, id| *id != object.id);
            self.windows
                .retain(|window| window.surface != object.id && window.role != object.id);
        }
        self.finish(object.id, opcode, request, arguments, object.version);
        Ok(())
    }

    fn number(&self, input: &mut Unstructured<'_>) -> Result<u32> {
        let extremes = [
            0,
            u32::MAX,
            i32::MAX.cast_unsigned(),
            i32::MIN.cast_unsigned(),
            SHARED,
        ];
        Ok(match input.int_in_range(0..=29)? {
            0..=2 => 0,
            3..=14 => input.int_in_range(1..=4)?,
            15..=23 => input.int_in_range(1..=300)?,
            24..=27 if !self.numbers.is_empty() => *input.choose(&self.numbers)?,
            24..=28 => *input.choose(&extremes)?,
            _ => input.arbitrary()?,
        })
    }

    fn text(&self, input: &mut Unstructured<'_>) -> Result<String> {
        Ok(match input.int_in_range(0..=5)? {
            0 => String::new(),
            1 | 2 => "text/plain;charset=utf-8".to_owned(),
            3 => self.name.clone(),
            4 => "\u{1f600}".repeat(input.int_in_range(0..=700)?),
            _ => input.arbitrary::<&str>()?.replace('\0', ""),
        })
    }
}

/// A file that can be shared as memory and begins with some bytes.
fn file(bytes: &[u8]) -> OwnedFd {
    let file = memfd_create("hostile", MemfdFlags::CLOEXEC).expect("there is memory");
    let mut file = File::from(file);
    file.write_all(bytes).expect("there is memory");
    ftruncate(&file, SHARED.into()).expect("it can grow");
    file.into()
}

/// A socket on which programs in a sandbox could connect.
fn socket() -> OwnedFd {
    static LAST: AtomicU32 = AtomicU32::new(0);
    let number = LAST.fetch_add(1, Ordering::Relaxed);
    let name = format!("transom-test-{}-{number}", process::id());
    let address = SocketAddr::from_abstract_name(name).expect("the name is short");
    let socket = UnixListener::bind_addr(&address).expect("a socket can be created");
    socket.into()
}

fn number(body: &mut &[u8]) -> u32 {
    let (number, rest) = body.split_first_chunk().expect("the event is complete");
    *body = rest;
    u32::from_ne_bytes(*number)
}

/// Splits the first event off: who sent it, its number, its content and what
/// comes after it.
fn split(mut input: &[u8]) -> Option<(u32, usize, &[u8], &[u8])> {
    let all = input;
    if input.len() < 8 {
        return None;
    }
    let (sender, word) = (number(&mut input), number(&mut input));
    let size = usize::try_from(word >> 16).ok()?;
    let body = all.get(8..size)?;
    let opcode = usize::try_from(word & 0xffff).ok()?;
    Some((sender, opcode, body, &all[size..]))
}
