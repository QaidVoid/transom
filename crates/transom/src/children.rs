//! The places of the surfaces that belong to another surface.
//!
//! A client moves such a child with a request, which counts from the next commit
//! of the parent on and not from a commit of the child.

use std::sync::Arc;

use smithay::{
    reexports::wayland_server::{
        DisplayHandle, Resource, backend::ObjectId, protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point},
    wayland::compositor::{
        Cacheable, SubsurfaceCachedState, SurfaceData, TraversalAction, get_children, get_parent,
        with_states, with_surface_tree_downward,
    },
};

type Place = (ObjectId, Point<i32, Logical>);

/// Where the children of a surface are, as of one of its commits.
#[derive(Clone, Default)]
struct Places(Option<Arc<[Place]>>);

impl Places {
    fn of(&self, child: &WlSurface) -> Option<Point<i32, Logical>> {
        let mut places = self.0.iter().flat_map(|places| places.iter());
        places
            .find(|(id, _)| *id == child.id())
            .map(|(_, place)| *place)
    }
}

impl Cacheable for Places {
    fn commit(&mut self, _: &DisplayHandle) -> Self {
        self.clone()
    }

    fn merge_into(self, into: &mut Self, _: &DisplayHandle) {
        *into = self;
    }
}

/// Makes the latest places of all children a part of the commit that a surface
/// is about to do.
pub(crate) fn note(surface: &WlSurface) {
    let children = get_children(surface);
    if children.is_empty() {
        return;
    }
    let wishes = || children.iter().map(|child| (child, wish(child)));
    let is_known = with_states(surface, |states| {
        let mut places = states.cached_state.get::<Places>();
        let places = places.pending();
        wishes().all(|(child, wish)| places.of(child) == Some(wish))
    });
    if !is_known {
        let places = wishes().map(|(child, wish)| (child.id(), wish)).collect();
        with_states(surface, |states| {
            states.cached_state.get::<Places>().pending().0 = Some(places);
        });
    }
}

/// Puts a surface and everything that belongs to it where the parents had it
/// when they last committed.
pub(crate) fn settle(surface: &WlSurface) {
    let parent = get_parent(surface);
    let known = parent.map(|parent| with_states(&parent, latest));
    with_surface_tree_downward(
        surface,
        known.unwrap_or_default(),
        |_, states, _| TraversalAction::DoChildren(latest(states)),
        |surface, states, places| {
            if let Some(place) = places.of(surface) {
                let mut state = states.cached_state.get::<SubsurfaceCachedState>();
                state.current().location = place;
            }
        },
        |_, _, _| true,
    );
}

fn latest(states: &SurfaceData) -> Places {
    states.cached_state.get::<Places>().current().clone()
}

fn wish(child: &WlSurface) -> Point<i32, Logical> {
    with_states(child, |states| {
        let mut state = states.cached_state.get::<SubsurfaceCachedState>();
        state.pending().location
    })
}
