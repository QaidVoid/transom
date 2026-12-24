use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop, protocol::wl_registry::WlRegistry,
};
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
};

use crate::{Client, Window, client::State};

/// What a client needs to ask for the focus.
#[derive(Debug, Default)]
pub(crate) struct Activation {
    manager: Option<XdgActivationV1>,
    token: Option<String>,
}

impl Activation {
    pub(crate) fn bind(
        &mut self,
        registry: &WlRegistry,
        (name, interface): (u32, &str),
        handle: &QueueHandle<State>,
    ) {
        if interface == XdgActivationV1::interface().name {
            self.manager = Some(registry.bind(name, 1, handle, ()));
        }
    }
}

impl Client {
    /// Asks for a token that lets a program have the focus. `press` is the
    /// number of the key or button for which this happens.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer tokens.
    pub fn ask_for_token(&mut self, press: Option<u32>) {
        let handle = self.handle();
        let manager = self.activation().manager.as_ref();
        let manager = manager.expect("the compositor offers tokens");
        let token = manager.get_activation_token(&handle, ());
        if let Some(press) = press {
            token.set_serial(press, self.seat());
        }
        token.commit();
    }

    /// The last token that arrived.
    pub fn take_token(&mut self) -> Option<String> {
        self.activation().token.take()
    }

    /// Asks for the focus.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer tokens.
    pub fn activate(&mut self, window: Window, token: &str) {
        let surface = self.surface(window).clone();
        let manager = self.activation().manager.as_ref();
        let manager = manager.expect("the compositor offers tokens");
        manager.activate(token.to_owned(), &surface);
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for State {
    fn event(
        state: &mut Self,
        object: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.activation.token = Some(token);
            object.destroy();
        }
    }
}

delegate_noop!(State: XdgActivationV1);
