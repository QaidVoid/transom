//! Lets programs ask for the focus. They prove with a token that this is what
//! the user wants.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use smithay::{
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::xdg_activation::{
        XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
    },
};

use crate::{compositor::State, presses::Purpose};

/// How long after a key or a button a client can make a valid token of it.
const RECENT: Duration = Duration::from_secs(5);

/// How long a token is valid. A program may take a while to start.
const VALID: Duration = Duration::from_secs(30);

/// How long a token is known.
const KNOWN: Duration = Duration::from_secs(300);

/// How many tokens of one client are known at the same time.
const TOKENS: usize = 32;

/// What is known about a token.
#[derive(Debug)]
struct Origin {
    made: Duration,
    /// The moment of the key or button that it comes from. Without one, it was
    /// never valid.
    press: Option<u64>,
    /// What the program was started for that got it from the compositor.
    purpose: Option<Purpose>,
    is_used: AtomicBool,
}

impl Origin {
    fn new(made: Duration, press: Option<u64>) -> Self {
        Self {
            made,
            press,
            purpose: None,
            is_used: AtomicBool::new(false),
        }
    }

    fn is_known(&self, now: Duration) -> bool {
        now <= self.made + KNOWN
    }

    /// Uses the token up. Returns the moment of its press when it was valid.
    fn redeem(&self, now: Duration) -> Option<u64> {
        let was_used = self.is_used.swap(true, Ordering::Relaxed);
        self.press.filter(|_| !was_used && now <= self.made + VALID)
    }
}

fn origin(data: &XdgActivationTokenData) -> Option<&Origin> {
    data.user_data.get()
}

impl State {
    /// Makes a token for a program that is about to start.
    pub(crate) fn make_token(&mut self, purpose: Option<Purpose>) -> String {
        let now = self.windows.now();
        self.forget_tokens(now);
        let origin = Origin {
            purpose,
            ..Origin::new(now, Some(self.presses.tick()))
        };
        let data = XdgActivationTokenData::default();
        data.user_data.insert_if_missing_threadsafe(|| origin);
        let (token, _) = self.activation.create_external_token(data);
        token.to_string()
    }

    fn forget_tokens(&mut self, now: Duration) {
        self.activation
            .retain_tokens(|_, data| origin(data).is_some_and(|origin| origin.is_known(now)));
    }
}

impl XdgActivationHandler for State {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation
    }

    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        let now = self.windows.now();
        let client = data.client_id.as_ref();
        let press = data.serial.as_ref().zip(client);
        let press = press.and_then(|((serial, _), client)| {
            let since = now.saturating_sub(RECENT);
            self.presses.find(*serial, client, since)
        });
        self.forget_tokens(now);
        let own = self.activation.tokens();
        let own = own.filter(|(_, data)| data.client_id.as_ref() == client);
        let own: Vec<_> = own.collect();
        if own.len() >= TOKENS {
            let own = own.into_iter();
            let oldest = own.min_by_key(|(_, data)| origin(data).map(|origin| origin.made));
            if let Some(oldest) = oldest.map(|(token, _)| token.clone()) {
                self.activation.remove_token(&oldest);
            }
        }
        data.user_data
            .insert_if_missing_threadsafe(|| Origin::new(now, press))
    }

    fn request_activation(
        &mut self,
        _: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        let now = self.windows.now();
        if let Some(origin) = origin(&data) {
            let press = origin.redeem(now);
            let start = match origin.purpose.filter(|_| press.is_some()) {
                Some(Purpose::Scratchpad(number)) => Some(number),
                _ => None,
            };
            self.windows.activate(&surface, press, start);
        }
    }
}
