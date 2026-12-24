use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    protocol::{wl_region::WlRegion, wl_registry::WlRegistry},
};
use wayland_protocols::wp::{
    pointer_constraints::zv1::client::{
        zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
        zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1,
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    },
};

use crate::{Client, Place, client::State};

/// A wish of a client to hold the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold(usize);

/// What a client does with the pointer when it holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldKind {
    /// The pointer stays where it is.
    Lock,
    /// The pointer stays inside of a region.
    Confine,
}

/// A distance by which the mouse moved, as the compositor told it, with and
/// without acceleration.
pub type Movement = ((f64, f64), (f64, f64));

/// The corner and the size of a rectangle.
type Area = ((i32, i32), (i32, i32));

/// What a client needs to hold the pointer.
#[derive(Debug, Default)]
pub(crate) struct Holds {
    manager: Option<ZwpPointerConstraintsV1>,
    movements: Option<ZwpRelativePointerManagerV1>,
    warp: Option<WpPointerWarpV1>,
    list: Vec<(Object, bool)>,
    moved: Vec<Movement>,
}

#[derive(Debug)]
enum Object {
    Lock(ZwpLockedPointerV1),
    Confine(ZwpConfinedPointerV1),
}

impl Holds {
    pub(crate) fn bind(
        &mut self,
        registry: &WlRegistry,
        (name, interface): (u32, &str),
        handle: &QueueHandle<State>,
    ) {
        if interface == ZwpPointerConstraintsV1::interface().name {
            self.manager = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ZwpRelativePointerManagerV1::interface().name {
            self.movements = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpPointerWarpV1::interface().name {
            self.warp = Some(registry.bind(name, 1, handle, ()));
        }
    }

    fn change(&mut self, hold: Hold, is_active: bool) {
        let was_active = &mut self.list[hold.0].1;
        assert_ne!(*was_active, is_active, "the compositor said that already");
        *was_active = is_active;
    }
}

impl Client {
    fn holds(&mut self) -> &mut Holds {
        &mut self.state_mut().holds
    }

    fn region(&self, ((x, y), (width, height)): Area) -> WlRegion {
        let region = self.create_region();
        region.add(x, y, width, height);
        region
    }

    /// Asks to hold the pointer when it is on a surface, only in an area of it
    /// if there is one. A hold that does not last is over once it ends.
    ///
    /// # Panics
    ///
    /// Panics when there is no such surface.
    pub fn hold_pointer(
        &mut self,
        place: Place,
        kind: HoldKind,
        area: Option<Area>,
        lasts: bool,
    ) -> Hold {
        let handle = self.handle();
        let surface = self.surface_at(place).expect("there is a surface").clone();
        let pointer = self.mouse().clone();
        let region = area.map(|area| self.region(area));
        let lifetime = match lasts {
            true => Lifetime::Persistent,
            false => Lifetime::Oneshot,
        };
        let holds = self.holds();
        let id = Hold(holds.list.len());
        let manager = holds.manager.as_ref().expect("the pointer can be held");
        let region = region.as_ref();
        let object = match kind {
            HoldKind::Lock => Object::Lock(
                manager.lock_pointer(&surface, &pointer, region, lifetime, &handle, id),
            ),
            HoldKind::Confine => Object::Confine(
                manager.confine_pointer(&surface, &pointer, region, lifetime, &handle, id),
            ),
        };
        holds.list.push((object, false));
        id
    }

    /// Whether the client holds the pointer.
    pub fn holds_pointer(&mut self, hold: Hold) -> bool {
        self.holds().list[hold.0].1
    }

    /// Gives the pointer back for good.
    pub fn end_hold(&mut self, hold: Hold) {
        let (object, is_active) = &mut self.holds().list[hold.0];
        *is_active = false;
        match object {
            Object::Lock(object) => object.destroy(),
            Object::Confine(object) => object.destroy(),
        }
    }

    /// Tells where the client draws its own cursor while the pointer is locked.
    /// This counts from the next commit of the surface on.
    ///
    /// # Panics
    ///
    /// Panics when the pointer is only confined.
    pub fn hint(&mut self, hold: Hold, (x, y): (f64, f64)) {
        match &self.holds().list[hold.0].0 {
            Object::Lock(object) => object.set_cursor_position_hint(x, y),
            Object::Confine(_) => panic!("only a lock has a hint"),
        }
    }

    /// Asks to be told how the mouse moves.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn listen_to_mouse(&mut self) {
        let (handle, pointer) = (self.handle(), self.mouse().clone());
        let manager = self.holds().movements.as_ref();
        let manager = manager.expect("movements of the mouse are told");
        manager.get_relative_pointer(&pointer, &handle, ());
    }

    /// How the mouse moved since the last call.
    pub fn take_movements(&mut self) -> Vec<Movement> {
        std::mem::take(&mut self.holds().moved)
    }

    /// Asks to put the pointer at a place of a surface. `serial` is the number
    /// with which the client got the pointer.
    ///
    /// # Panics
    ///
    /// Panics when there is no such surface.
    pub fn warp_pointer(&mut self, place: Place, (x, y): (f64, f64), serial: u32) {
        let surface = self.surface_at(place).expect("there is a surface").clone();
        let pointer = self.mouse().clone();
        let warp = self.holds().warp.as_ref();
        let warp = warp.expect("the pointer can be put somewhere");
        warp.warp_pointer(&surface, &pointer, x, y, serial);
    }
}

impl Dispatch<ZwpLockedPointerV1, Hold> for State {
    fn event(
        state: &mut Self,
        _: &ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        hold: &Hold,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let is_active = matches!(event, zwp_locked_pointer_v1::Event::Locked);
        state.holds.change(*hold, is_active);
    }
}

impl Dispatch<ZwpConfinedPointerV1, Hold> for State {
    fn event(
        state: &mut Self,
        _: &ZwpConfinedPointerV1,
        event: zwp_confined_pointer_v1::Event,
        hold: &Hold,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let is_active = matches!(event, zwp_confined_pointer_v1::Event::Confined);
        state.holds.change(*hold, is_active);
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            state.holds.moved.push(((dx, dy), (dx_unaccel, dy_unaccel)));
        }
    }
}

delegate_noop!(State: ZwpPointerConstraintsV1);
delegate_noop!(State: ZwpRelativePointerManagerV1);
delegate_noop!(State: WpPointerWarpV1);
