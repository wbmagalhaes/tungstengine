use std::fmt;

use super::session::Net;
use super::{SocketTransport, Transport, lobby};
use crate::ecs::World;

const FIRST_CODE: u16 = 4000;
const LONGEST_WAIT: f64 = 4.0;
const FIRST_WAIT: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NoServer,
    Unreachable,
    Lost,
    RoomFull,
    ServerFull,
    WrongVersion,
    WrongKey,
    Kicked,
    Replaced,
    Closed,
}

const REFUSALS: [Failure; 7] = [
    Failure::RoomFull,
    Failure::ServerFull,
    Failure::WrongVersion,
    Failure::WrongKey,
    Failure::Kicked,
    Failure::Replaced,
    Failure::Closed,
];

impl Failure {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn code(self) -> u16 {
        let at = REFUSALS.iter().position(|refusal| *refusal == self);
        FIRST_CODE + at.unwrap_or(REFUSALS.len()) as u16
    }

    pub(super) fn from_code(code: u16) -> Option<Self> {
        let at = code.checked_sub(FIRST_CODE)?;
        REFUSALS.get(at as usize).copied()
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Failure::NoServer => "NetConfig::server has no room server address",
            Failure::Unreachable => "could not reach the room",
            Failure::Lost => "lost the connection to the room",
            Failure::RoomFull => "the room is full",
            Failure::ServerFull => "the server has no space for another room",
            Failure::WrongVersion => "the room or its server runs another version",
            Failure::WrongKey => "the server key is wrong",
            Failure::Kicked => "removed from the room",
            Failure::Closed => "the host closed the room",
            Failure::Replaced => "another connection took this place",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Offline,
    Connecting,
    Entering,
    Lobby,
    Loading,
    Playing { unsteady: bool },
    Reconnecting { attempt: u32 },
    Failed(Failure),
}

#[derive(Clone)]
pub(super) enum Address {
    Url(String),
    #[cfg(feature = "online")]
    Online {
        relay: String,
        direct: Option<String>,
        lanes: String,
    },
}

impl Address {
    pub fn open(&self) -> Box<dyn Transport> {
        match self {
            Address::Url(url) => Box::new(SocketTransport::connect(url)),
            #[cfg(feature = "online")]
            Address::Online {
                relay,
                direct,
                lanes,
            } => {
                let transport = super::OnlineTransport::connect(relay, direct.as_deref());
                Box::new(transport.with_lanes(lanes))
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Retry {
    since: f64,
    wait: f64,
    attempt: u32,
    transport: Option<Box<dyn Transport>>,
}

pub(super) enum Outcome {
    Waiting,
    Back(Box<dyn Transport>, super::Arrival),
    GaveUp(Failure),
}

impl Retry {
    pub fn step(&mut self, dt: f64, limit: f64, address: &Address) -> Outcome {
        self.since += dt;
        self.wait -= dt;
        if let Some(mut transport) = self.transport.take() {
            let open = transport.is_open();
            if let Some(first) = transport.receive() {
                return Outcome::Back(transport, first);
            }
            if open {
                self.transport = Some(transport);
            } else if let Some(failure) = transport.failure() {
                return Outcome::GaveUp(failure);
            } else {
                let wait = FIRST_WAIT * f64::from(1 << self.attempt.min(8));
                self.wait = wait.min(LONGEST_WAIT);
            }
        } else if self.wait <= 0.0 {
            self.attempt += 1;
            self.transport = Some(address.open());
        }
        match self.since < limit {
            true => Outcome::Waiting,
            false => Outcome::GaveUp(Failure::Lost),
        }
    }
}

impl World {
    pub fn connection(&self) -> Connection {
        let Ok(net) = self.resource::<Net>() else {
            return Connection::Offline;
        };
        if let Some(retry) = &net.retry {
            let attempt = retry.attempt.max(1);
            return Connection::Reconnecting { attempt };
        }
        let Some(transport) = &net.transport else {
            return net.failure.map_or(Connection::Offline, Connection::Failed);
        };
        if !net.online() {
            return match transport.is_connected() {
                true => Connection::Entering,
                false => Connection::Connecting,
            };
        }
        lobby::stage(self).unwrap_or(Connection::Playing {
            unsteady: transport.is_unsteady(),
        })
    }

    pub(super) fn is_reconnecting(&self) -> bool {
        self.resource::<Net>().is_ok_and(|net| net.retry.is_some())
    }

    pub(super) fn fail(&mut self, failure: Failure) {
        log::warn!("{failure}");
        self.leave_room();
        if let Ok(net) = self.resource_mut::<Net>() {
            net.failure = Some(failure);
        }
    }

    pub(super) fn enter(&mut self, address: Address) {
        let transport = address.open();
        self.join_boxed(transport);
        if let Ok(net) = self.resource_mut::<Net>() {
            net.address = Some(address);
        }
    }
}
