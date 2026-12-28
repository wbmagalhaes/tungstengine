use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::{Channel, Failure, PlayerId, Room};
use crate::rng::Rng;

pub trait Transport {
    fn send(&mut self, channel: Channel, bytes: Vec<u8>);

    fn receive(&mut self) -> Option<Arrival>;

    fn is_open(&self) -> bool;

    fn is_connected(&self) -> bool {
        true
    }

    fn failure(&self) -> Option<Failure> {
        None
    }

    fn meet(&mut self, _me: PlayerId, _others: usize, _server: bool) {}

    fn peer_key(&mut self) -> Option<[u8; 16]> {
        None
    }

    fn introduce(&mut self, _player: PlayerId, _key: [u8; 16]) {}

    fn forget(&mut self, _player: PlayerId) {}

    fn open_lane(&mut self, _name: &str) {}

    fn is_unsteady(&self) -> bool {
        false
    }

    fn uses_udp(&self) -> bool {
        false
    }

    fn watched_by(&mut self, _players: Vec<PlayerId>) {}

    fn direct_players(&self) -> Vec<PlayerId> {
        Vec::new()
    }
}

pub struct Arrival {
    pub channel: Channel,
    pub bytes: Vec<u8>,
    pub age: f64,
    pub direct: Option<PlayerId>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Conditions {
    pub latency: f64,
    pub jitter: f64,
    pub loss: f32,
}

pub(super) struct Flight {
    pub due: f64,
    pub channel: Channel,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Line {
    flights: Vec<Flight>,
    last_reliable: f64,
}

impl Line {
    pub fn push(
        &mut self,
        now: f64,
        with: Conditions,
        rng: &mut Rng,
        channel: Channel,
        bytes: Vec<u8>,
    ) {
        let mut due = now + with.latency + with.jitter * rng.unit() as f64;
        let lost = rng.chance(with.loss);
        match channel {
            Channel::Unreliable if lost => return,
            Channel::Unreliable => {}
            Channel::Reliable => {
                if lost {
                    due += with.latency * 2.0 + with.jitter;
                }
                due = due.max(self.last_reliable);
                self.last_reliable = due;
            }
        }
        self.flights.push(Flight {
            due,
            channel,
            bytes,
        });
        self.flights.sort_by(|a, b| a.due.total_cmp(&b.due));
    }

    pub fn pop(&mut self, now: f64) -> Option<Flight> {
        let ready = self.flights.first().is_some_and(|f| f.due <= now);
        ready.then(|| self.flights.remove(0))
    }
}

#[derive(Default)]
struct Link {
    up: Line,
    down: Line,
}

struct Hub {
    room: Room,
    now: f64,
    conditions: Conditions,
    rng: Rng,
    links: BTreeMap<PlayerId, Link>,
    sent: usize,
}

impl Hub {
    fn deliver(&mut self) {
        for (&player, link) in &mut self.links {
            while let Some(flight) = link.up.pop(self.now) {
                if let Err(e) = self.room.receive(player, flight.channel, &flight.bytes) {
                    log::warn!("player {player}: {e}");
                }
            }
        }
        self.dispatch();
    }

    fn dispatch(&mut self) {
        for packet in self.room.take_outbox() {
            self.sent += packet.bytes.len();
            if let Some(link) = self.links.get_mut(&packet.to) {
                let (now, with) = (self.now, self.conditions);
                link.down
                    .push(now, with, &mut self.rng, packet.channel, packet.bytes);
            }
        }
    }
}

#[derive(Clone)]
pub struct LocalNet(Rc<RefCell<Hub>>);

impl Default for LocalNet {
    fn default() -> Self {
        LocalNet::new(Conditions::default(), 1)
    }
}

impl LocalNet {
    pub fn new(conditions: Conditions, seed: u32) -> Self {
        LocalNet(Rc::new(RefCell::new(Hub {
            room: Room::default(),
            now: 0.0,
            conditions,
            rng: Rng::seeded(seed),
            links: BTreeMap::new(),
            sent: 0,
        })))
    }

    pub fn bytes_delivered(&self) -> usize {
        self.0.borrow().sent
    }

    pub fn connect(&self) -> LocalTransport {
        self.enter(Room::join)
    }

    pub fn connect_server(&self) -> LocalTransport {
        self.enter(Room::join_server)
    }

    fn enter(&self, join: fn(&mut Room) -> PlayerId) -> LocalTransport {
        let mut hub = self.0.borrow_mut();
        let player = join(&mut hub.room);
        hub.links.insert(player, Link::default());
        hub.dispatch();
        LocalTransport {
            net: self.clone(),
            player,
        }
    }

    pub fn advance(&self, dt: f64) {
        let mut hub = self.0.borrow_mut();
        hub.now += dt;
        hub.deliver();
    }

    pub fn disconnect(&self, player: PlayerId) {
        let mut hub = self.0.borrow_mut();
        if hub.links.remove(&player).is_some() {
            hub.room.leave(player);
            hub.dispatch();
        }
    }
}

pub struct LocalTransport {
    net: LocalNet,
    player: PlayerId,
}

impl LocalTransport {
    #[cfg(test)]
    pub(super) fn now(&self) -> f64 {
        self.net.0.borrow().now
    }
}

impl Transport for LocalTransport {
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) {
        let mut hub = self.net.0.borrow_mut();
        let hub = &mut *hub;
        if let Some(link) = hub.links.get_mut(&self.player) {
            link.up
                .push(hub.now, hub.conditions, &mut hub.rng, channel, bytes);
        }
    }

    fn receive(&mut self) -> Option<Arrival> {
        let mut hub = self.net.0.borrow_mut();
        let now = hub.now;
        let flight = hub.links.get_mut(&self.player)?.down.pop(now)?;
        Some(Arrival {
            channel: flight.channel,
            bytes: flight.bytes,
            age: now - flight.due,
            direct: None,
        })
    }

    fn is_open(&self) -> bool {
        self.net.0.borrow().links.contains_key(&self.player)
    }
}

impl Drop for LocalTransport {
    fn drop(&mut self) {
        self.net.disconnect(self.player);
    }
}
