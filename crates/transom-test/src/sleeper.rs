//! A client that wants to know when the user is idle, or prevents that.

use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::{
    ext::idle_notify::v1::client::{
        ext_idle_notification_v1::{self, ExtIdleNotificationV1},
        ext_idle_notifier_v1::ExtIdleNotifierV1,
    },
    wp::idle_inhibit::zv1::client::{
        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
    },
};

use crate::{Client, Window, client::State};

/// A wish to know when the user does nothing for some time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice(usize);

/// A wish that the user never counts as idle while a window is visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inhibitor(usize);

#[derive(Debug, Default)]
pub(crate) struct Sleeper {
    /// Everything that the client was told, for each wish. `true` stands for a
    /// user who became idle.
    told: Vec<(ExtIdleNotificationV1, Vec<bool>)>,
    inhibitors: Vec<ZwpIdleInhibitorV1>,
}

impl Client {
    /// Asks to be told when the user does nothing for as many milliseconds.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn wait_for_idle(&mut self, milliseconds: u32) -> Notice {
        self.add_notice(|manager, client, notice| {
            manager.get_idle_notification(milliseconds, client.seat(), &client.handle(), notice)
        })
    }

    /// Like [`wait_for_idle`](Self::wait_for_idle), but no window can prevent it.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn wait_for_no_input(&mut self, milliseconds: u32) -> Notice {
        self.add_notice(|manager, client, notice| {
            let (seat, handle) = (client.seat(), client.handle());
            manager.get_input_idle_notification(milliseconds, seat, &handle, notice)
        })
    }

    fn add_notice(
        &mut self,
        create: impl FnOnce(&ExtIdleNotifierV1, &Self, Notice) -> ExtIdleNotificationV1,
    ) -> Notice {
        let manager: ExtIdleNotifierV1 = self.bind_offer(2);
        let notice = Notice(self.state().sleeper.told.len());
        let object = create(&manager, self, notice);
        self.state_mut().sleeper.told.push((object, Vec::new()));
        notice
    }

    /// Everything that the client was told since the last call. `true` stands
    /// for a user who became idle, and `false` for one who came back.
    pub fn idle_events(&mut self, notice: Notice) -> Vec<bool> {
        std::mem::take(&mut self.state_mut().sleeper.told[notice.0].1)
    }

    /// Does not want to know about it any more.
    pub fn forget_idle(&mut self, notice: Notice) {
        self.state().sleeper.told[notice.0].0.destroy();
    }

    /// Keeps the session awake while a window is visible.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn keep_awake(&mut self, window: Window) -> Inhibitor {
        let manager: ZwpIdleInhibitManagerV1 = self.bind_offer(1);
        let inhibitor = manager.create_inhibitor(self.surface(window), &self.handle(), ());
        let inhibitors = &mut self.state_mut().sleeper.inhibitors;
        inhibitors.push(inhibitor);
        Inhibitor(inhibitors.len() - 1)
    }

    /// Lets the session become idle again.
    pub fn allow_sleep(&mut self, inhibitor: Inhibitor) {
        self.state().sleeper.inhibitors[inhibitor.0].destroy();
    }
}

delegate_noop!(State: ExtIdleNotifierV1);
delegate_noop!(State: ZwpIdleInhibitManagerV1);
delegate_noop!(State: ZwpIdleInhibitorV1);

impl Dispatch<ExtIdleNotificationV1, Notice> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        notice: &Notice,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let is_idle = matches!(event, ext_idle_notification_v1::Event::Idled);
        state.sleeper.told[notice.0].1.push(is_idle);
    }
}
