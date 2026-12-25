//! What an input method shows next to the text, such as the words to choose from.

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::utils::bbox_from_surface_tree,
    reexports::{
        wayland_protocols_misc::zwp_input_method_v2::server::zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{compositor::State, windows};

/// The surfaces of the input method, and the caret next to which they lie. They
/// are shown only while there is a caret.
#[derive(Debug, Default)]
pub(crate) struct Suggestions {
    list: Vec<Suggestion>,
    caret: Option<Caret>,
}

#[derive(Debug)]
struct Suggestion {
    role: ZwpInputPopupSurfaceV2,
    surface: WlSurface,
    /// Where it begins, counted from what the text belongs to.
    at: Point<i32, Logical>,
    /// The place of the caret that the input method knows.
    told: Option<Rectangle<i32, Logical>>,
}

#[derive(Debug)]
struct Caret {
    /// The surface with the text.
    surface: WlSurface,
    /// The window or panel that it belongs to.
    host: WlSurface,
    /// The place on the surface, if the client told it.
    area: Option<Rectangle<i32, Logical>>,
}

impl Suggestions {
    /// The window or panel at which one of these surfaces is shown.
    pub(crate) fn host_of(&self, surface: &WlSurface) -> Option<&WlSurface> {
        let host = &self.caret.as_ref()?.host;
        let mut list = self.list.iter();
        list.any(|it| it.surface == *surface).then_some(host)
    }

    /// The surfaces that are shown, with what the text belongs to and where they
    /// begin from there.
    pub(crate) fn shown(
        &self,
    ) -> impl Iterator<Item = (&WlSurface, &WlSurface, Point<i32, Logical>)> + Clone {
        let caret = self.caret.as_ref();
        caret.into_iter().flat_map(|caret| {
            let list = self.list.iter();
            list.map(|it| (&it.surface, &caret.host, it.at))
        })
    }
}

/// Where something of this size lies next to a caret. It is below the caret, or
/// above it when there is no space below.
fn beside(
    caret: Rectangle<i32, Logical>,
    size: Size<i32, Logical>,
    visible: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let (start, end) = (visible.loc, visible.loc + visible.size);
    let below = caret.loc.y + caret.size.h;
    let above = caret.loc.y - size.h;
    let y = match below + size.h > end.y && above >= start.y {
        true => above,
        false => below,
    };
    let y = y.min(end.y - size.h).max(start.y);
    let x = caret.loc.x.min(end.x - size.w).max(start.x);
    Point::from((x, y))
}

impl State {
    pub(crate) fn add_suggestions(&mut self, role: ZwpInputPopupSurfaceV2, surface: WlSurface) {
        self.popups.suggestions.list.push(Suggestion {
            role,
            surface,
            at: Point::default(),
            told: None,
        });
        self.arrange_suggestions();
    }

    pub(crate) fn remove_suggestions(&mut self, role: &ZwpInputPopupSurfaceV2) {
        self.change_suggestions();
        let list = &mut self.popups.suggestions.list;
        list.retain(|it| it.role != *role);
    }

    /// Forgets a surface that is gone, if it is one of them.
    pub(crate) fn forget_suggestion(&mut self, surface: &WlSurface) {
        if self.popups.suggestions.host_of(surface).is_some() {
            self.change_suggestions();
        }
        let list = &mut self.popups.suggestions.list;
        list.retain(|it| it.surface != *surface);
    }

    /// Follows the caret to another place, on the surface with the text. Without
    /// one, nothing is shown.
    pub(crate) fn set_caret(
        &mut self,
        caret: Option<(WlSurface, Option<Rectangle<i32, Logical>>)>,
    ) {
        self.change_suggestions();
        self.popups.suggestions.caret = caret.map(|(surface, area)| {
            let host = self.popups.host_of(&surface).unwrap_or(&surface).clone();
            Caret {
                surface,
                host,
                area,
            }
        });
        self.arrange_suggestions();
        self.change_suggestions();
    }

    /// Lets the output draw again that shows them.
    fn change_suggestions(&mut self) {
        let suggestions = &self.popups.suggestions;
        let host = suggestions.caret.as_ref().map(|caret| caret.host.clone());
        if let Some(host) = host.filter(|_| !suggestions.list.is_empty()) {
            self.change(&host);
        }
    }

    /// Places them again on the output that shows the text.
    pub(crate) fn arrange_suggestions(&mut self) {
        let Some(caret) = &self.popups.suggestions.caret else {
            return;
        };
        let place = self.hosts().place(&caret.host);
        let mut screens = self.screens.iter();
        let screen = place.and_then(|(output, at)| {
            let screen = screens.find(|screen| screen.id == output)?;
            Some((at, screen.bounds().size.to_i32_floor()))
        });
        let Some((at, size)) = screen else {
            return;
        };
        let visible = Rectangle::new(Point::default() - at, size);
        let window = windows::geometry(&caret.surface);
        let area = caret.area.unwrap_or_else(|| {
            let corner = window.loc + Point::from((0, window.size.h));
            Rectangle::new(corner, Size::default())
        });
        let origin = self.popups.offset(&caret.surface) - window.loc;
        let area = Rectangle::new(area.loc + origin, area.size);
        for suggestion in &mut self.popups.suggestions.list {
            let surface = &suggestion.surface;
            let has_picture = with_renderer_surface_state(surface, |state| state.view().is_some());
            if has_picture != Some(true) {
                continue;
            }
            let bounds = bbox_from_surface_tree(surface, (0, 0));
            suggestion.at = beside(area, bounds.size, visible) - bounds.loc;
            let caret = Rectangle::new(area.loc - suggestion.at, area.size);
            if suggestion.told != Some(caret) && suggestion.role.is_alive() {
                let Rectangle { loc, size } = caret;
                suggestion
                    .role
                    .text_input_rectangle(loc.x, loc.y, size.w, size.h);
                suggestion.told = Some(caret);
            }
        }
    }
}
