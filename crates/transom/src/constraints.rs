//! Lets programs lock the pointer in its place, keep it inside of a region, or
//! put it somewhere else. Games and drawing tools need that.

use std::{sync::PoisonError, time::Duration};

use smithay::{
    backend::renderer::utils::RendererSurfaceStateUserData,
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::wayland_server::{
        Resource,
        protocol::{wl_pointer::WlPointer, wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, Serial},
    wayland::{
        compositor::{SurfaceAttributes, with_states},
        pointer_constraints::{
            ConstraintRemove, PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
        },
        pointer_warp::PointerWarpHandler,
    },
};

use crate::{
    compositor::{State, root},
    keyboard::input_time,
};

/// How often the distance to the edge of a region is halved. That is far less
/// than a pixel at the end, also for the largest movements.
const HALVINGS: usize = 24;

/// What a program does with the pointer now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    Locked,
    Confined,
}

/// Where a program shows the cursor that it draws while the pointer is locked.
fn hint(constraint: &PointerConstraint) -> Option<Point<f64, Logical>> {
    match constraint {
        PointerConstraint::Locked(lock) => lock.cursor_position_hint(),
        PointerConstraint::Confined(_) => None,
    }
}

/// Whether a surface takes input at a point.
fn takes(surface: &WlSurface, point: Point<f64, Logical>) -> bool {
    with_states(surface, |states| {
        let state = states.data_map.get::<RendererSurfaceStateUserData>();
        let view = state.and_then(|state| {
            let state = state.lock().unwrap_or_else(PoisonError::into_inner);
            state.view()
        });
        let is_inside =
            view.is_some_and(|view| Rectangle::from_size(view.dst.to_f64()).contains(point));
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        let region = attributes.current().input_region.as_ref();
        is_inside && region.is_none_or(|region| region.contains(point.to_i32_floor::<i32>()))
    })
}

impl State {
    /// Moves the pointer by a distance, as a mouse does. `raw` is the distance
    /// without acceleration.
    pub(crate) fn push_pointer(
        &mut self,
        distance: Point<f64, Logical>,
        raw: Point<f64, Logical>,
        now: Duration,
    ) {
        let location = self.cursor.location().unwrap_or_default();
        self.steer(location + distance, distance, raw, now);
    }

    /// Moves the pointer to a place among the outputs, or to the nearest one
    /// that an output shows.
    pub(crate) fn move_pointer(&mut self, location: Point<f64, Logical>, now: Duration) {
        let before = self.pointer.given.replace(location);
        let distance = location - before.unwrap_or(location);
        self.steer(location, distance, distance, now);
    }

    fn steer(
        &mut self,
        wanted: Point<f64, Logical>,
        distance: Point<f64, Logical>,
        raw: Point<f64, Logical>,
        now: Duration,
    ) {
        self.idle.note(now);
        let handle = self.pointer.handle.clone();
        let target = self.pointer.target.clone();
        if distance != Point::default() || raw != Point::default() {
            let event = RelativeMotionEvent {
                delta: distance,
                delta_unaccel: raw,
                time: input_time(now),
            };
            handle.relative_motion(self, target.clone(), &event);
        }
        let place = match self.pointer_hold().zip(target) {
            Some((Hold::Locked, _)) => {
                handle.frame(self);
                return;
            }
            Some((Hold::Confined, (surface, origin))) => {
                let from = self.cursor.location().unwrap_or(wanted);
                self.confine(&surface, origin, from, self.nearest(wanted))
            }
            None => wanted,
        };
        self.place_pointer(place, now);
    }

    /// The nearest place to `to` that a program leaves to the pointer, seen from
    /// where it is. It slides along the edges.
    fn confine(
        &self,
        surface: &WlSurface,
        origin: Point<f64, Logical>,
        from: Point<f64, Logical>,
        to: Point<f64, Logical>,
    ) -> Point<f64, Logical> {
        let is_open = |place| self.leaves(surface, place - origin);
        if is_open(to) {
            return to;
        }
        let reach = |from: Point<f64, Logical>, to: Point<f64, Logical>| {
            if is_open(to) {
                return to;
            }
            let (mut near, mut far) = (from, to);
            for _ in 0..HALVINGS {
                let middle = near + (far - near).downscale(2.0);
                match is_open(middle) {
                    true => near = middle,
                    false => far = middle,
                }
            }
            near
        };
        let aside = reach(from, Point::from((to.x, from.y)));
        reach(aside, Point::from((aside.x, to.y)))
    }

    /// Whether the program lets the pointer be at a point of its surface.
    fn leaves(&self, surface: &WlSurface, point: Point<f64, Logical>) -> bool {
        let is_in_region = with_pointer_constraint(surface, &self.pointer.handle, |constraint| {
            constraint.is_some_and(|constraint| {
                let region = constraint.region();
                region.is_none_or(|region| region.contains(point.to_i32_floor::<i32>()))
            })
        });
        is_in_region && takes(surface, point)
    }

    /// What the program below the pointer does with it.
    fn pointer_hold(&self) -> Option<Hold> {
        let (surface, _) = self.pointer.target.as_ref()?;
        if !surface.is_alive() {
            return None;
        }
        with_pointer_constraint(surface, &self.pointer.handle, |constraint| {
            let constraint = constraint.filter(|constraint| constraint.is_active())?;
            Some(match *constraint {
                PointerConstraint::Locked(_) => Hold::Locked,
                PointerConstraint::Confined(_) => Hold::Confined,
            })
        })
    }

    /// Whether a program keeps the pointer in its place.
    pub(crate) fn is_locked(&self) -> bool {
        self.pointer_hold() == Some(Hold::Locked)
    }

    /// Lets the program below the pointer hold it when it wants to and has the
    /// keyboard, and takes the pointer back when that is over.
    pub(crate) fn check_hold(&mut self, now: Duration) {
        let Some((surface, origin)) = self.pointer.target.clone() else {
            return;
        };
        let Some(location) = self.cursor.location().filter(|_| surface.is_alive()) else {
            return;
        };
        let has_keyboard = self.has_keyboard(&surface);
        if !has_keyboard {
            self.pointer.freed = None;
        }
        let is_freed = self.pointer.freed.as_ref() == Some(&surface);
        let is_allowed = has_keyboard && !is_freed && !self.carries();
        let handle = self.pointer.handle.clone();
        let hint = with_pointer_constraint(&surface, &handle, |constraint| {
            let constraint = constraint?;
            if constraint.is_active() {
                let hint = hint(&constraint).filter(|_| !is_allowed);
                if !is_allowed {
                    constraint.deactivate();
                }
                return hint;
            }
            let place = (location - origin).to_i32_floor::<i32>();
            let region = constraint.region();
            if is_allowed && region.is_none_or(|region| region.contains(place)) {
                constraint.activate();
            }
            None
        });
        if let Some(hint) = hint {
            self.follow_hint(&surface, hint, now);
        }
    }

    /// Whether the keyboard is with a surface, or with something that belongs to
    /// the same window or panel.
    fn has_keyboard(&self, surface: &WlSurface) -> bool {
        let host = |surface: &WlSurface| {
            let root = root(surface);
            self.popups.host_of(&root).cloned().unwrap_or(root)
        };
        let holder = self.keyboard.handle.current_focus();
        holder.is_some_and(|holder| host(&holder) == host(surface))
    }

    /// Takes the pointer back from the program that holds it. That one can have
    /// it again after a click or when it gets the focus.
    pub(crate) fn free_pointer(&mut self, now: Duration) {
        if self.pointer_hold().is_some() {
            let target = self.pointer.target.as_ref();
            self.pointer.freed = target.map(|(surface, _)| surface.clone());
            self.check_hold(now);
        }
    }

    /// Puts the pointer where a program showed its own cursor.
    fn follow_hint(&mut self, surface: &WlSurface, hint: Point<f64, Logical>, now: Duration) {
        let target = self.pointer.target.as_ref();
        let target = target.filter(|(target, _)| target == surface && target.is_alive());
        if let Some((_, origin)) = target
            && takes(surface, hint)
        {
            self.place_pointer(*origin + hint, now);
        }
    }
}

impl PointerConstraintsHandler for State {
    fn remove_constraint(
        &mut self,
        surface: &WlSurface,
        _: &PointerHandle<Self>,
        removal: ConstraintRemove,
    ) {
        if let ConstraintRemove::Destroyed(constraint) = removal
            && constraint.is_active()
            && let Some(hint) = hint(&constraint)
        {
            self.follow_hint(surface, hint, self.windows.now());
        }
    }
}

impl PointerWarpHandler for State {
    fn warp_pointer(
        &mut self,
        surface: WlSurface,
        _: WlPointer,
        place: Point<f64, Logical>,
        serial: Serial,
    ) {
        let hold = self.pointer_hold();
        let Some((holder, _)) = &self.pointer.target else {
            return;
        };
        let is_theirs = holder.client() == surface.client() && self.pointer.entered == Some(serial);
        let may_leave = match hold {
            Some(Hold::Locked) => false,
            Some(Hold::Confined) => *holder == surface && self.leaves(&surface, place),
            None => true,
        };
        if is_theirs
            && may_leave
            && takes(&surface, place)
            && let Some(origin) = self.origin_of(&surface)
        {
            self.place_pointer(origin + place, self.windows.now());
        }
    }
}
