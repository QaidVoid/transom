//! What Transom itself shows above everything else, and the input for it.
//!
//! Nothing of this exists until something is shown for the first time. Until
//! then, not even a font is loaded.

use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                utils::RescaleRenderElement,
            },
            gles::GlesRenderer,
        },
    },
    input::keyboard::ModifiersState,
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
};
use smudge::{
    core::{
        input::{InputEvent, Key, KeyEvent, Modifiers, Pointer, PointerButton},
        window::{Capability, SurfaceId, WindowHandle},
    },
    embed::{EmbedError, Embedded, PixelFormat, PixelTarget, Presentation, key_from_keysym},
    prelude::{Color, ColorScheme, IntoElement, Size as ViewSize, WindowAttributes, panel},
};
use tracing::warn;
use transom_config::{Invalid, Keysym};
use transom_core::OutputId;

use crate::{compositor::State, pointer::Scroll, render::Element as Drawn, screen::Screen};

mod views;

/// The space around a view for its shadow, in logical pixels. It takes no input.
const MARGIN: f64 = 24.0;

/// How often the views may react to themselves before the next frame.
const MAX_ROUNDS: usize = 8;

const BUTTONS: [(u32, PointerButton); 3] = [
    (0x110, PointerButton::Primary),
    (0x111, PointerButton::Secondary),
    (0x112, PointerButton::Middle),
];

/// Something that can be shown, once each. The later ones are above the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Notice {
    /// What is wrong in the configuration, or what does not work of it.
    Mistakes,
    /// The list of all binds.
    Binds,
    /// The question whether to end the session. It takes all input.
    Quit,
}

/// What somebody asked for with a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    Close(Notice),
    Quit,
}

/// Where the views leave their wishes.
type Wishes = Rc<RefCell<Vec<Wish>>>;

/// Everything that Transom itself shows.
#[derive(Debug, Default)]
pub(crate) struct Ui {
    app: Option<App>,
    /// In the order of [`Notice`].
    views: Vec<View>,
    /// The view on which a button was pressed, and the buttons that are down.
    held: Option<(Notice, Vec<u32>)>,
    /// The view that knows that the pointer is over it.
    hovered: Option<Notice>,
    /// Whether nobody can see or use the views, because the session is locked.
    pub(crate) is_hidden: bool,
}

struct App {
    embedded: Embedded,
    /// The same moment on both clocks.
    start: (Instant, Duration),
    now: Rc<Cell<Duration>>,
    wishes: Wishes,
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App").finish_non_exhaustive()
    }
}

struct View {
    notice: Notice,
    window: WindowHandle,
    /// The output that shows it.
    output: Option<OutputId>,
    /// Its place among the outputs, with the space around it.
    area: Rectangle<f64, Logical>,
    /// The size and scale that it was given.
    given: Option<(ViewSize, f64)>,
    /// Its place on the output.
    at: Point<i32, Physical>,
    buffer: MemoryRenderBuffer,
}

impl fmt::Debug for View {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("View")
            .field("notice", &self.notice)
            .field("area", &self.area)
            .finish_non_exhaustive()
    }
}

impl App {
    fn new(now: Duration) -> Self {
        let start = (Instant::now(), now);
        let time = Rc::new(Cell::new(now));
        let clock = {
            let time = Rc::clone(&time);
            move || start.0 + time.get().saturating_sub(start.1)
        };
        let attributes = WindowAttributes::new();
        let mut embedded = Embedded::new(clock, [Capability::SeveralWindows], attributes, panel);
        embedded.with_app(|app| {
            app.set_color_scheme(Some(ColorScheme::Dark));
            app.add_stylesheet(views::stylesheet());
        });
        embedded.take_requests();
        Self {
            embedded,
            start,
            now: time,
            wishes: Wishes::default(),
        }
    }

    /// Lets the views react to the time and to what they did themselves.
    fn advance(&mut self, now: Duration) {
        self.now.set(now);
        for _ in 0..MAX_ROUNDS {
            if self.deadline().is_none_or(|at| at > now) {
                return;
            }
            self.embedded.advance();
            self.embedded.take_requests();
        }
    }

    fn deadline(&self) -> Option<Duration> {
        let at = self.embedded.wants_advance()?;
        Some(self.start.1 + at.saturating_duration_since(self.start.0))
    }
}

impl View {
    fn surface(&self) -> SurfaceId {
        self.window.id()
    }

    /// The part that takes input.
    fn body(&self) -> Rectangle<f64, Logical> {
        let mut body = self.area;
        body.loc += Point::from((MARGIN, MARGIN));
        body.size.w -= 2.0 * MARGIN;
        body.size.h -= 2.0 * MARGIN;
        body
    }

    /// A place among the outputs as the view sees it.
    fn inside(&self, location: Point<f64, Logical>) -> smudge::prelude::Point {
        let place = location - self.area.loc;
        smudge::prelude::Point {
            x: place.x as f32,
            y: place.y as f32,
        }
    }

    /// Gives the view the size that it wants and a place on a screen. Returns
    /// whether something looks different.
    fn arrange(&mut self, embedded: &mut Embedded, screen: &Screen) -> bool {
        let (bounds, scale) = (screen.bounds(), screen.scale());
        let room = ViewSize::new(bounds.size.w as f32, bounds.size.h as f32);
        let Some(wanted) = embedded.wanted_size(self.surface(), room) else {
            return false;
        };
        let wanted = ViewSize::new(
            wanted.width.ceil().min(room.width),
            wanted.height.ceil().min(room.height),
        );
        if self.given != Some((wanted, scale)) {
            self.given = Some((wanted, scale));
            embedded.configure(self.surface(), wanted, scale as f32);
            if let Some((width, height)) = embedded.pixel_size(self.surface()) {
                self.buffer = buffer(width as i32, height as i32);
            }
        }
        let (width, height) = embedded.pixel_size(self.surface()).unwrap_or_default();
        let size = Size::<_, Physical>::from((width as i32, height as i32));
        let whole = bounds.size.to_physical_precise_round::<_, i32>(scale);
        let y = match self.notice {
            Notice::Mistakes => 0,
            Notice::Binds | Notice::Quit => (whole.h - size.h) / 2,
        };
        let at = Point::from(((whole.w - size.w) / 2, y));
        let is_moved = std::mem::replace(&mut self.at, at) != at
            || self.output.replace(screen.id) != Some(screen.id);
        self.area = Rectangle::new(
            bounds.loc + at.to_f64().to_logical(scale),
            size.to_f64().to_logical(scale),
        );
        is_moved || embedded.needs_render(self.surface())
    }

    fn render(&mut self, embedded: &mut Embedded) -> Result<(), EmbedError> {
        let surface = self.surface();
        let Some((width, height)) = embedded.pixel_size(surface) else {
            return Ok(());
        };
        let mut token = None;
        self.buffer.render().draw(|pixels| {
            let mut target = PixelTarget {
                pixels,
                width,
                height,
                stride: width * 4,
                format: PixelFormat::Abgr8888,
                age: 1,
            };
            let frame = embedded.render_cpu(surface, &mut target)?;
            token = Some(frame.token);
            let written = frame.written.iter().map(|part| {
                let [x, y] = [part.x, part.y].map(|it| it as i32);
                let [w, h] = [part.width, part.height].map(|it| it as i32);
                Rectangle::new((x, y).into(), (w, h).into())
            });
            Ok(written.collect())
        })?;
        if let Some(token) = token {
            embedded.presented(token, Presentation::Shown);
        }
        Ok(())
    }
}

fn buffer(width: i32, height: i32) -> MemoryRenderBuffer {
    MemoryRenderBuffer::new(
        Fourcc::Abgr8888,
        (width, height),
        1,
        Transform::Normal,
        None,
    )
}

impl Ui {
    /// Shows a view, instead of the one that was shown for the same notice.
    fn open<E: IntoElement + 'static>(
        &mut self,
        notice: Notice,
        now: Duration,
        build: impl FnOnce(Wishes) -> E + 'static,
    ) {
        let output = self.close(notice, now);
        let app = self.app.get_or_insert_with(|| App::new(now));
        app.now.set(now);
        let wishes = Rc::clone(&app.wishes);
        let attributes = WindowAttributes::new().clear_color(Color::TRANSPARENT);
        let opened = app
            .embedded
            .open_surface(attributes, move || ((), build(wishes)));
        let (window, ()) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                warn!(%error, ?notice, "a notice cannot be shown");
                return;
            }
        };
        if notice == Notice::Quit {
            app.embedded.set_focus(Some(window.id()));
        }
        let view = View {
            notice,
            window,
            output,
            area: Rectangle::default(),
            given: None,
            at: Point::default(),
            buffer: buffer(1, 1),
        };
        let place = self.views.partition_point(|it| it.notice < notice);
        self.views.insert(place, view);
    }

    /// Closes a view. Returns the output that showed it.
    fn close(&mut self, notice: Notice, now: Duration) -> Option<OutputId> {
        let index = self.views.iter().position(|view| view.notice == notice)?;
        let view = self.views.remove(index);
        if let Some(app) = &mut self.app {
            app.now.set(now);
            app.embedded.close_surface(view.surface());
        }
        self.held = self.held.take().filter(|(it, _)| *it != notice);
        self.hovered = self.hovered.filter(|it| *it != notice);
        view.output
    }

    fn is_shown(&self, notice: Notice) -> bool {
        self.views.iter().any(|view| view.notice == notice)
    }

    /// Whether one of the views wants to have all input.
    pub(crate) fn takes_all(&self) -> bool {
        !self.is_hidden && self.is_shown(Notice::Quit)
    }

    /// Whether the list of all binds is shown.
    pub(crate) fn lists_binds(&self) -> bool {
        !self.is_hidden && self.is_shown(Notice::Binds)
    }

    /// Whether the pointer belongs to a view when it is at this place among the
    /// outputs.
    pub(crate) fn takes_pointer(&self, location: Point<f64, Logical>) -> bool {
        let is_held = self.held.is_some() && !self.is_hidden;
        self.takes_all() || is_held || self.view_at(location).is_some()
    }

    fn view_at(&self, location: Point<f64, Logical>) -> Option<Notice> {
        let mut views = self.views.iter().rev().filter(|_| !self.is_hidden);
        let view = views.find(|view| view.body().contains(location) || view.notice == Notice::Quit);
        view.map(|view| view.notice)
    }

    fn tell(&mut self, notice: Notice, now: Duration, event: InputEvent) {
        let mut views = self.views.iter();
        if let Some(view) = views.find(|view| view.notice == notice)
            && let Some(app) = &mut self.app
        {
            app.now.set(now);
            app.embedded.handle_event(view.surface(), event);
        }
    }

    fn inside(&self, notice: Notice, at: Point<f64, Logical>) -> smudge::prelude::Point {
        let mut views = self.views.iter();
        let view = views.find(|view| view.notice == notice);
        view.map(|view| view.inside(at)).unwrap_or_default()
    }

    fn point(&mut self, location: Point<f64, Logical>, now: Duration) {
        if self.views.is_empty() {
            return;
        }
        let holder = self.held.as_ref().map(|(notice, _)| *notice);
        let target = holder.or_else(|| self.view_at(location));
        let pointer = Pointer::MOUSE;
        if let Some(left) = self.hovered.filter(|_| self.hovered != target) {
            self.tell(left, now, InputEvent::PointerLeft { pointer });
        }
        self.hovered = target;
        if let Some(notice) = target {
            let position = self.inside(notice, location);
            self.tell(notice, now, InputEvent::PointerMoved { position, pointer });
        }
    }

    /// Presses a button at a place that belongs to a view.
    fn press(&mut self, code: u32, location: Point<f64, Logical>, now: Duration) {
        let holder = self.held.as_ref().map(|(notice, _)| *notice);
        let Some(notice) = holder.or_else(|| self.view_at(location)) else {
            return;
        };
        let (_, codes) = self.held.get_or_insert_with(|| (notice, Vec::new()));
        codes.push(code);
        self.tell_button(notice, code, true, location, now);
    }

    /// Lets go of a button. Returns whether it was pressed on a view.
    fn release(&mut self, code: u32, location: Point<f64, Logical>, now: Duration) -> bool {
        let Some((notice, codes)) = &mut self.held else {
            return false;
        };
        let notice = *notice;
        let Some(index) = codes.iter().position(|it| *it == code) else {
            return false;
        };
        codes.swap_remove(index);
        if codes.is_empty() {
            self.held = None;
        }
        self.tell_button(notice, code, false, location, now);
        true
    }

    fn tell_button(
        &mut self,
        notice: Notice,
        code: u32,
        is_pressed: bool,
        location: Point<f64, Logical>,
        now: Duration,
    ) {
        let position = self.inside(notice, location);
        let pointer = Pointer::MOUSE;
        let Some((_, button)) = BUTTONS.into_iter().find(|(it, _)| *it == code) else {
            return;
        };
        let event = match is_pressed {
            true => InputEvent::PointerDown {
                position,
                button,
                pointer,
            },
            false => InputEvent::PointerUp {
                position,
                button,
                pointer,
            },
        };
        self.tell(notice, now, event);
    }

    /// Lets the views react, and puts them on the outputs. A view stays on its
    /// output, and one without any goes to the `active` one.
    pub(crate) fn arrange(
        &mut self,
        screens: &mut [Screen],
        active: Option<OutputId>,
        now: Duration,
    ) {
        let Some(app) = &mut self.app else {
            return;
        };
        app.advance(now);
        for view in &mut self.views {
            let mut wanted = [view.output, active].into_iter().flatten();
            let index = wanted.find_map(|id| screens.iter().position(|screen| screen.id == id));
            if let Some(screen) = index.and_then(|index| screens.get_mut(index))
                && view.arrange(&mut app.embedded, screen)
            {
                screen.change();
            }
        }
        app.advance(now);
    }

    /// Draws the views on an output that have changed.
    pub(crate) fn render(&mut self, output: OutputId) {
        let Some(app) = &mut self.app else {
            return;
        };
        for view in &mut self.views {
            let is_here = view.output == Some(output);
            if is_here
                && app.embedded.needs_render(view.surface())
                && let Err(error) = view.render(&mut app.embedded)
            {
                warn!(%error, notice = ?view.notice, "a notice could not be drawn");
            }
        }
        app.advance(app.now.get());
    }

    /// Whether something on an output has changed since it was drawn.
    pub(crate) fn is_moving(&self, output: OutputId) -> bool {
        let Some(app) = self.app.as_ref().filter(|_| !self.is_hidden) else {
            return false;
        };
        let mut views = self.views.iter();
        views.any(|view| view.output == Some(output) && app.embedded.needs_render(view.surface()))
    }

    /// The pictures of the views on an output, from the topmost one to the
    /// lowest.
    pub(crate) fn elements(
        &self,
        renderer: &mut GlesRenderer,
        output: OutputId,
        scale: f64,
        elements: &mut Vec<Drawn<'_>>,
    ) {
        let views = self.views.iter().rev();
        for view in views.filter(|view| view.output == Some(output)) {
            let (at, buffer) = (view.at, &view.buffer);
            let kind = Kind::Unspecified;
            let picture = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                at.to_f64(),
                buffer,
                None,
                None,
                None,
                kind,
            );
            match picture {
                Ok(picture) => {
                    let picture = RescaleRenderElement::from_element(picture, at, 1.0 / scale);
                    elements.push(picture.into());
                }
                Err(error) => warn!(%error, "a notice could not be drawn"),
            }
        }
    }

    /// When the views have something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.app.as_ref().and_then(App::deadline)
    }
}

impl State {
    /// Shows what is wrong in the configuration. `is_first` says that there was
    /// no other one before, so that the built-in settings are used.
    pub(crate) fn show_mistakes(&mut self, error: &Invalid, is_first: bool, now: Duration) {
        let mistakes: Vec<_> = error.mistakes().collect();
        self.ui.open(Notice::Mistakes, now, move |wishes| {
            views::mistakes(&mistakes, is_first, wishes)
        });
        self.follow_ui(now);
    }

    /// Shows which monitors are not as the settings say.
    pub(crate) fn show_refused(&mut self, now: Duration) {
        let refused = self.monitors.refused.clone();
        self.ui.open(Notice::Mistakes, now, move |wishes| {
            views::refused(&refused, wishes)
        });
        self.follow_ui(now);
    }

    /// Takes the mistakes away, because there are none any more.
    pub(crate) fn hide_mistakes(&mut self, now: Duration) {
        self.close_notice(Notice::Mistakes, now);
    }

    /// Shows the list of all binds or hides it.
    pub(crate) fn show_binds(&mut self, is_shown: Option<bool>, now: Duration) {
        let was_shown = self.ui.is_shown(Notice::Binds);
        match is_shown.unwrap_or(!was_shown) {
            true if !was_shown => self.open_binds(now),
            false => self.close_notice(Notice::Binds, now),
            true => {}
        }
    }

    fn open_binds(&mut self, now: Duration) {
        let groups = views::groups(self.keyboard.binds());
        let active = self.windows.model.active_output();
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| Some(screen.id) == active);
        let screen = screen.or(self.screens.first());
        let room = screen
            .map(|screen| screen.bounds().size)
            .unwrap_or_default();
        self.ui
            .open(Notice::Binds, now, move |_| views::binds(groups, room));
        self.follow_ui(now);
    }

    /// Lists the binds of another configuration, if the list is shown.
    pub(crate) fn refresh_binds(&mut self, now: Duration) {
        if self.ui.is_shown(Notice::Binds) {
            self.open_binds(now);
        }
    }

    /// Ends the session, or asks before.
    pub(crate) fn quit(&mut self, ask: bool, now: Duration) {
        if !ask {
            self.is_over = true;
            return;
        }
        if !self.ui.is_shown(Notice::Quit) {
            self.free_pointer(now);
            self.ui.open(Notice::Quit, now, views::quit);
            self.follow_ui(now);
        }
    }

    fn close_notice(&mut self, notice: Notice, now: Duration) {
        if let Some(output) = self.ui.close(notice, now) {
            let mut screens = self.screens.iter_mut();
            if let Some(screen) = screens.find(|screen| screen.id == output) {
                screen.change();
            }
        }
    }

    /// Does what somebody asked for in a view, and shows what that changed.
    pub(crate) fn follow_ui(&mut self, now: Duration) {
        let wishes = self.ui.app.as_ref().map(|app| app.wishes.take());
        for wish in wishes.unwrap_or_default() {
            match wish {
                Wish::Close(notice) => self.close_notice(notice, now),
                Wish::Quit => self.is_over = true,
            }
        }
        let active = self.windows.model.active_output();
        self.ui.arrange(&mut self.screens, active, now);
    }

    /// Tells the views where the pointer is.
    pub(crate) fn point_at_ui(&mut self, location: Point<f64, Logical>, now: Duration) {
        self.ui.point(location, now);
        self.follow_ui(now);
    }

    /// Gives a button to the views. Returns whether it belongs to one. The list
    /// of binds goes away when it is pressed somewhere else.
    pub(crate) fn press_on_ui(&mut self, code: u32, is_pressed: bool, now: Duration) -> bool {
        let Some(location) = self.cursor.location() else {
            return false;
        };
        let is_taken = if !is_pressed {
            self.ui.release(code, location, now)
        } else if self.ui.takes_pointer(location) {
            self.ui.press(code, location, now);
            true
        } else if self.ui.lists_binds() {
            self.close_notice(Notice::Binds, now);
            true
        } else {
            false
        };
        if is_taken {
            self.follow_ui(now);
        }
        is_taken
    }

    /// Lets a view scroll. Returns whether the pointer belongs to one.
    pub(crate) fn scroll_ui(&mut self, scroll: &Scroll, now: Duration) -> bool {
        let Some(location) = self.cursor.location() else {
            return false;
        };
        if !self.ui.takes_pointer(location) {
            return false;
        }
        if let Some(notice) = self.ui.view_at(location) {
            let delta = smudge::prelude::Point {
                x: scroll.x.distance as f32,
                y: scroll.y.distance as f32,
            };
            self.ui.tell(notice, now, InputEvent::Wheel { delta });
            self.follow_ui(now);
        }
        true
    }

    /// Gives a key that goes down to the view that takes all input. Escape
    /// closes it.
    pub(crate) fn key_for_view(&mut self, event: Option<KeyEvent>, now: Duration) {
        match event {
            Some(event) if event.key == Key::Escape => self.close_notice(Notice::Quit, now),
            Some(event) => self.ui.tell(Notice::Quit, now, InputEvent::Key(event)),
            None => {}
        }
        self.follow_ui(now);
    }
}

/// A key that goes down, as the views want it. Returns nothing for one that means nothing.
pub(crate) fn key_event(symbol: Keysym, modifiers: &ModifiersState) -> Option<KeyEvent> {
    let text = symbol.key_char().filter(|it| !it.is_control());
    let text = text.map(String::from);
    Some(KeyEvent {
        key: key_from_keysym(symbol.raw(), text.as_deref())?,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            shift: modifiers.shift,
            control: modifiers.ctrl,
            alt: modifiers.alt,
            meta: modifiers.logo,
        },
        text,
    })
}
