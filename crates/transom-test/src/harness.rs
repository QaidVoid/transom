use std::{
    ops::{Index, IndexMut},
    os::unix::net::UnixStream,
    time::Duration,
};

use transom::{
    gl::Device,
    headless::{Headless, Picture, VirtualOutput},
};

use crate::Client;

/// Identifies a client of a [`Harness`]. Index the harness with it to reach
/// the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientId(usize);

/// A compositor with its clients and a virtual clock.
///
/// Every method panics when the compositor fails or when a client is
/// disconnected, because the test cannot continue in a useful way.
#[derive(Debug)]
pub struct Harness {
    compositor: Headless,
    clients: Vec<Client>,
    frame_time: Duration,
    now: Duration,
    next_frame: Duration,
}

impl Harness {
    /// Starts a compositor with one output.
    ///
    /// # Panics
    ///
    /// Panics when software GL is not installed.
    pub fn new(output: VirtualOutput) -> Self {
        let device = Device::software().unwrap_or_else(|error| panic!("{error}"));
        Self::on_device(output, &device)
    }

    /// Starts a compositor with one output that draws with a device of the
    /// test's choice.
    ///
    /// # Panics
    ///
    /// Panics when the device cannot be used.
    pub fn on_device(output: VirtualOutput, device: &Device) -> Self {
        let frame_time = Duration::from_secs(1000) / output.refresh;
        Self {
            compositor: Headless::new(output, device)
                .unwrap_or_else(|error| panic!("the compositor did not start: {error}")),
            clients: Vec::new(),
            frame_time,
            now: Duration::ZERO,
            next_frame: frame_time,
        }
    }

    /// Connects a new client.
    ///
    /// # Panics
    ///
    /// Panics when the client cannot connect.
    pub fn connect(&mut self) -> ClientId {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair can be created");
        self.compositor
            .connect(theirs)
            .expect("the compositor accepts a client");
        self.clients.push(Client::new(ours));
        self.settle();
        ClientId(self.clients.len() - 1)
    }

    /// Lets the compositor and the clients talk until nobody has anything left
    /// to say. The clock does not move.
    ///
    /// # Panics
    ///
    /// Panics when a client is disconnected.
    pub fn settle(&mut self) {
        loop {
            for client in &mut self.clients {
                client.exchange();
            }
            let requests = self
                .compositor
                .dispatch()
                .expect("the compositor handles requests");
            let events: usize = self.clients.iter_mut().map(Client::exchange).sum();
            if requests == 0 && events == 0 {
                return;
            }
        }
    }

    /// Moves the clock forward. The output shows a frame each time its refresh
    /// interval passes.
    ///
    /// # Panics
    ///
    /// Panics when a client is disconnected.
    pub fn advance(&mut self, duration: Duration) {
        self.settle();
        let end = self.now + duration;
        while self.next_frame <= end {
            self.now = self.next_frame;
            self.next_frame += self.frame_time;
            self.compositor
                .refresh(self.now)
                .expect("the compositor announces a frame");
            self.settle();
        }
        self.now = end;
    }

    /// Returns what the output shows once everybody has settled.
    ///
    /// # Panics
    ///
    /// Panics when the output cannot be drawn.
    pub fn picture(&mut self) -> Picture {
        self.settle();
        self.compositor.picture().expect("the output can be drawn")
    }
}

impl Index<ClientId> for Harness {
    type Output = Client;

    fn index(&self, id: ClientId) -> &Client {
        &self.clients[id.0]
    }
}

impl IndexMut<ClientId> for Harness {
    fn index_mut(&mut self, id: ClientId) -> &mut Client {
        &mut self.clients[id.0]
    }
}
