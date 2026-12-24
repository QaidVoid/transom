//! What users copy and paste, and what is left of it when a program ends.
//!
//! Programs hand the content to each other directly. While the one that copied
//! something is there, it stays the source. The compositor reads the content
//! as well, right after it was copied, and becomes the source when the program
//! is gone.

use std::{
    any::Any,
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsRawFd, OwnedFd},
    rc::Rc,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken, generic::Generic};
use rustix::{
    fs::{self, OFlags},
    pipe::{PipeFlags, fcntl_getpipe_size, pipe_with},
};
use smithay::{
    input::Seat,
    reexports::{
        wayland_protocols::wp::primary_selection::zv1::server::zwp_primary_selection_device_manager_v1,
        wayland_server::{
            Client, DisplayHandle, Resource,
            protocol::{wl_data_device_manager, wl_surface::WlSurface},
        },
    },
    wayland::selection::{
        SelectionHandler, SelectionSource, SelectionTarget,
        data_device::{
            DataDeviceHandler, DataDeviceState, SelectionRequestError, WaylandDndGrabHandler,
            request_data_device_client_selection, set_data_device_focus, set_data_device_selection,
        },
        ext_data_control,
        primary_selection::{
            PrimarySelectionHandler, PrimarySelectionState, clear_primary_selection,
            set_primary_focus,
        },
        wlr_data_control,
    },
};
use tracing::debug;
use transom_config::Config;

use crate::compositor::{Compositor, State};

/// How many bytes of one copy are kept.
const LIMIT: usize = 16 * 1024 * 1024;

/// How many bytes are read or written before others get their turn.
const STEP: usize = 1024 * 1024;

/// How long a program may take to write one type, and how long one may read
/// nothing of what it pastes.
const PATIENCE: Duration = Duration::from_secs(5);

/// A program that is killed ends what it writes too early. Its connection
/// breaks at the same moment, so what ended this short a time before that
/// cannot be trusted.
const DOUBT: Duration = Duration::from_millis(50);

/// How many types of one copy are kept.
const MAX_TYPES: usize = 64;

/// How many programs can paste kept content at the same time.
const MAX_PASTES: usize = 64;

/// The types that are read first, because most programs understand them.
const PREFERRED: [&str; 8] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
    "text/uri-list",
    "text/html",
    "image/png",
];

/// The type with which programs mark a password.
const SECRET: &str = "x-kde-passwordManagerHint";

/// A type that no program can offer, because the protocol cannot carry it.
const IMPOSSIBLE: &str = "\0";

#[derive(Debug)]
pub(crate) struct Clipboard {
    data: DataDeviceState,
    primary: PrimarySelectionState,
    ext: ext_data_control::DataControlState,
    wlr: wlr_data_control::DataControlState,
    settings: transom_config::Clipboard,
    /// Whether new clients may see the primary selection.
    shows_primary: Arc<AtomicBool>,
    /// Whether something was selected since the last turn.
    is_primary_new: bool,
    origin: Origin,
    /// The last copy, as long as its program is there.
    copy: Option<Copy>,
    /// What is left of the last copy.
    kept: Option<Arc<Vec<Content>>>,
    pastes: Vec<Paste>,
    /// Something to hand over when asking whether there is a source.
    nothing: OwnedFd,
}

/// Which kind of protocol a client used last to say something about a
/// selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// The one for programs with the focus.
    Window,
    /// One that works at any time, so nobody knows what the content is from.
    Tool,
}

/// One type of something that was copied.
#[derive(Debug)]
pub(crate) struct Content {
    mime: String,
    bytes: Vec<u8>,
    /// When it was complete.
    ended: Duration,
}

impl Clipboard {
    pub(crate) fn new(handle: &DisplayHandle, config: &Config) -> io::Result<Self> {
        let shows_primary = Arc::new(AtomicBool::new(config.clipboard.has_primary));
        let is_shown = shows_primary.clone();
        let filter = move |_: &Client| is_shown.load(Ordering::Relaxed);
        let primary = PrimarySelectionState::new_with_filter::<State, _>(handle, filter);
        Ok(Self {
            data: DataDeviceState::new::<State>(handle),
            ext: ext_data_control::DataControlState::new::<State, _>(
                handle,
                Some(&primary),
                |_| true,
            ),
            wlr: wlr_data_control::DataControlState::new::<State, _>(
                handle,
                Some(&primary),
                |_| true,
            ),
            primary,
            settings: config.clipboard,
            shows_primary,
            is_primary_new: false,
            origin: Origin::Tool,
            copy: None,
            kept: None,
            pastes: Vec::new(),
            nothing: File::open("/dev/null")?.into(),
        })
    }

    pub(crate) fn deadline(&self) -> Option<Duration> {
        let reading = self.copy.as_ref().and_then(|copy| copy.reading.as_ref());
        let pastes = self.pastes.iter().filter_map(|paste| paste.until);
        pastes.chain(reading.map(|reading| reading.until)).min()
    }

    /// Whether the program is gone that copied something.
    fn has_lost_source(&self, seat: &Seat<State>) -> bool {
        self.nothing.try_clone().is_ok_and(|nothing| {
            let answer = request_data_device_client_selection(seat, IMPOSSIBLE.to_owned(), nothing);
            matches!(answer, Err(SelectionRequestError::NoSelection))
        })
    }
}

/// Wakes the event loop when something can be read or written, until it is
/// dropped.
#[derive(Debug)]
struct Wake {
    event_loop: LoopHandle<'static, Compositor>,
    token: RegistrationToken,
}

impl Wake {
    fn new(
        event_loop: &LoopHandle<'static, Compositor>,
        pipe: &Rc<File>,
        interest: Interest,
    ) -> io::Result<Self> {
        let source = Generic::new(pipe.clone(), interest, Mode::Level);
        let token = event_loop
            .insert_source(source, |_, _, _| Ok(PostAction::Continue))
            .map_err(|refusal| io::Error::other(refusal.error))?;
        Ok(Self {
            event_loop: event_loop.clone(),
            token,
        })
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        self.event_loop.remove(self.token);
    }
}

/// Something that was copied, whose program is still there.
#[derive(Debug)]
struct Copy {
    /// The types that are still to be read, the next one at the end.
    wanted: Vec<String>,
    reading: Option<Reading>,
    contents: Vec<Content>,
}

impl Copy {
    fn new(types: Vec<String>) -> Self {
        Self {
            wanted: wanted(types),
            reading: None,
            contents: Vec::new(),
        }
    }

    /// Reads what has arrived, and asks for the next type when one is
    /// complete. A program that takes too long is not asked again.
    fn elapse(
        &mut self,
        seat: &Seat<State>,
        event_loop: &LoopHandle<'static, Compositor>,
        now: Duration,
    ) {
        loop {
            let Some(reading) = &mut self.reading else {
                let Some(mime) = self.wanted.pop() else {
                    return;
                };
                match Reading::start(seat, event_loop, mime, now) {
                    Ok(reading) => self.reading = Some(reading),
                    Err(error) => debug!(%error, "copied content could not be read"),
                }
                continue;
            };
            let used: usize = self.contents.iter().map(|it| it.bytes.len()).sum();
            let progress = reading.read(LIMIT - used);
            if progress == Progress::Waiting {
                if reading.until <= now {
                    self.reading = None;
                    self.wanted.clear();
                }
                return;
            }
            let read = self.reading.take();
            let read = read.filter(|it| progress == Progress::Complete && !it.bytes.is_empty());
            self.contents.extend(read.map(|reading| Content {
                mime: reading.mime,
                bytes: reading.bytes,
                ended: now,
            }));
        }
    }
}

/// The types worth reading, the first one at the end. A program can offer the
/// same picture in many formats and has to make each one, so this takes only
/// one of them.
fn wanted(mut types: Vec<String>) -> Vec<String> {
    types.truncate(MAX_TYPES);
    types.sort_by_key(|mime| {
        let mut preferred = PREFERRED.iter();
        let rank = preferred.position(|preferred| preferred == mime);
        rank.unwrap_or(PREFERRED.len())
    });
    let mut has_picture = false;
    types.retain(|mime| {
        let is_picture = mime.starts_with("image/") && !mime.contains("svg");
        !is_picture || !std::mem::replace(&mut has_picture, true)
    });
    types.reverse();
    types
}

/// One type of a copy that its program is writing.
#[derive(Debug)]
struct Reading {
    mime: String,
    bytes: Vec<u8>,
    pipe: Rc<File>,
    until: Duration,
    _wake: Wake,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    Waiting,
    Complete,
    /// It broke, or there is too much of it.
    Useless,
}

impl Reading {
    fn start(
        seat: &Seat<State>,
        event_loop: &LoopHandle<'static, Compositor>,
        mime: String,
        now: Duration,
    ) -> io::Result<Self> {
        let (ours, theirs) = pipe_with(PipeFlags::CLOEXEC)?;
        fs::fcntl_setfl(&ours, OFlags::NONBLOCK)?;
        let pipe = Rc::new(File::from(ours));
        let wake = Wake::new(event_loop, &pipe, Interest::READ)?;
        request_data_device_client_selection(seat, mime.clone(), theirs)
            .map_err(io::Error::other)?;
        Ok(Self {
            mime,
            bytes: Vec::new(),
            pipe,
            until: now + PATIENCE,
            _wake: wake,
        })
    }

    /// Reads what is there. More than `limit` bytes are useless.
    fn read(&mut self, limit: usize) -> Progress {
        let most = STEP.min(limit + 1 - self.bytes.len());
        let mut part = (&*self.pipe).take(u64::try_from(most).unwrap_or(u64::MAX));
        let result = part.read_to_end(&mut self.bytes);
        if self.bytes.len() > limit {
            return Progress::Useless;
        }
        match result {
            Ok(count) if count < most => Progress::Complete,
            Ok(_) => Progress::Waiting,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Progress::Waiting,
            Err(_) => Progress::Useless,
        }
    }
}

/// A program that pastes something that was kept.
#[derive(Debug)]
struct Paste {
    contents: Arc<Vec<Content>>,
    index: usize,
    written: usize,
    pipe: Rc<File>,
    /// When it is given up, unless it reads something before. Nothing before
    /// its first turn.
    until: Option<Duration>,
    _wake: Wake,
}

impl Paste {
    /// Opens the pipe once more, because the program could make the one that
    /// it gave block again at any time.
    fn new(
        event_loop: &LoopHandle<'static, Compositor>,
        contents: Arc<Vec<Content>>,
        index: usize,
        target: &OwnedFd,
    ) -> io::Result<Self> {
        fcntl_getpipe_size(target)?;
        let path = format!("/proc/self/fd/{}", target.as_raw_fd());
        let flags = OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let pipe = Rc::new(File::from(fs::open(path, flags, fs::Mode::empty())?));
        let wake = Wake::new(event_loop, &pipe, Interest::WRITE)?;
        Ok(Self {
            contents,
            index,
            written: 0,
            pipe,
            until: None,
            _wake: wake,
        })
    }

    /// Writes as much as there is space for. Returns whether something is
    /// left to do.
    fn elapse(&mut self, now: Duration) -> bool {
        let bytes = &self.contents[self.index].bytes;
        let before = self.written;
        let end = bytes.len().min(before + STEP);
        while self.written < end {
            match (&*self.pipe).write(&bytes[self.written..end]) {
                Ok(count) => self.written += count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => return false,
            }
        }
        if self.written > before {
            self.until = None;
        }
        self.written < bytes.len() && now < *self.until.get_or_insert(now + PATIENCE)
    }
}

/// Whether a client asks to be told about selections from now on.
pub(crate) fn begins_to_listen(request: &dyn Any) -> bool {
    use wl_data_device_manager::Request as Data;
    use zwp_primary_selection_device_manager_v1::Request as Primary;
    matches!(request.downcast_ref(), Some(Data::GetDataDevice { .. }))
        || matches!(request.downcast_ref(), Some(Primary::GetDevice { .. }))
}

impl State {
    pub(crate) fn configure_clipboard(&mut self, config: &Config) {
        let settings = config.clipboard;
        let clipboard = &mut self.clipboard;
        clipboard.settings = settings;
        clipboard.is_primary_new = true;
        let has_primary = settings.has_primary;
        clipboard
            .shows_primary
            .store(has_primary, Ordering::Relaxed);
    }

    /// Lets the client of the surface with the keyboard paste. It should learn
    /// about that before it gets the keyboard.
    pub(crate) fn offer_selections(&self, owner: Option<&WlSurface>) {
        let seat = &self.keyboard.seat;
        let client = owner.and_then(Resource::client);
        set_data_device_focus::<Self>(&self.display, seat, client.clone());
        set_primary_focus::<Self>(&self.display, seat, client);
    }

    /// Tells a client what it can paste, when it has the keyboard already and
    /// begins to listen only now.
    pub(crate) fn offer_selections_late(&self, client: &Client) {
        let focus = self.keyboard.handle.current_focus();
        if focus.as_ref().and_then(Resource::client).as_ref() == Some(client) {
            self.offer_selections(None);
            self.offer_selections(focus.as_ref());
        }
    }

    /// Goes on with everything that is read and written, and takes over for a
    /// program that is gone.
    pub(crate) fn elapse_clipboard(&mut self, now: Duration) {
        let clipboard = &mut self.clipboard;
        let seat = &self.keyboard.seat;
        let is_unwanted = clipboard.is_primary_new && !clipboard.settings.has_primary;
        clipboard.is_primary_new = false;
        if is_unwanted {
            clear_primary_selection::<Self>(&self.display, seat);
        }
        if clipboard.copy.is_some() && clipboard.has_lost_source(seat) {
            let contents = clipboard.copy.take().map(|copy| copy.contents);
            self.keep_contents(contents.unwrap_or_default(), now);
        } else if let Some(copy) = &mut clipboard.copy {
            copy.elapse(seat, &self.event_loop, now);
        }
        self.clipboard.pastes.retain_mut(|paste| paste.elapse(now));
    }

    /// Becomes the source of what was read before its program ended. Whoever
    /// still pastes something older is cut off, so that there is never more
    /// than one such copy in memory.
    fn keep_contents(&mut self, mut contents: Vec<Content>, now: Duration) {
        contents.retain(|content| content.ended + DOUBT <= now);
        if contents.is_empty() {
            return;
        }
        let types = contents.iter().map(|content| content.mime.clone());
        let types = types.collect();
        let contents = Arc::new(contents);
        let seat = &self.keyboard.seat;
        set_data_device_selection::<Self>(&self.display, seat, types, Arc::downgrade(&contents));
        self.clipboard.pastes.clear();
        self.clipboard.kept = Some(contents);
    }

    /// Whether what was copied just now may outlive its program. It is known
    /// which client copied it, but not from which of its windows, so all of
    /// them have to agree.
    fn may_keep(&self) -> bool {
        let focus = self.keyboard.handle.current_focus();
        let client = focus.as_ref().and_then(Resource::client);
        let keeps = self.clipboard.settings.keep;
        self.clipboard.origin == Origin::Window
            && client.is_some_and(|client| self.windows.may_keep(&client, keeps))
    }
}

impl SelectionHandler for State {
    /// It goes away as soon as something else is copied, although clients can
    /// hold on to what they were offered.
    type SelectionUserData = Weak<Vec<Content>>;

    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        if target == SelectionTarget::Primary {
            self.clipboard.is_primary_new = true;
            return;
        }
        let types = source.filter(|_| self.may_keep());
        let types = types.map(|source| source.mime_types());
        let types = types.filter(|types| !types.iter().any(|mime| mime == SECRET));
        self.clipboard.copy = types.map(Copy::new);
        self.clipboard.kept = None;
    }

    fn send_selection(
        &mut self,
        _: SelectionTarget,
        mime: String,
        target: OwnedFd,
        _: Seat<Self>,
        contents: &Weak<Vec<Content>>,
    ) {
        let Some(contents) = contents.upgrade() else {
            return;
        };
        let Some(index) = contents.iter().position(|content| content.mime == mime) else {
            return;
        };
        let pastes = &mut self.clipboard.pastes;
        if pastes.len() == MAX_PASTES {
            pastes.remove(0);
        }
        match Paste::new(&self.event_loop, contents, index, &target) {
            Ok(paste) => pastes.push(paste),
            Err(error) => debug!(%error, "a program could not paste"),
        }
    }
}

impl DataDeviceHandler for State {
    /// Every request to copy something goes through here right before
    /// [`SelectionHandler::new_selection`], which does not say where it is
    /// from.
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        self.clipboard.origin = Origin::Window;
        &mut self.clipboard.data
    }
}

impl WaylandDndGrabHandler for State {}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.clipboard.primary
    }
}

impl ext_data_control::DataControlHandler for State {
    fn data_control_state(&mut self) -> &mut ext_data_control::DataControlState {
        self.clipboard.origin = Origin::Tool;
        &mut self.clipboard.ext
    }
}

impl wlr_data_control::DataControlHandler for State {
    fn data_control_state(&mut self) -> &mut wlr_data_control::DataControlState {
        self.clipboard.origin = Origin::Tool;
        &mut self.clipboard.wlr
    }
}
