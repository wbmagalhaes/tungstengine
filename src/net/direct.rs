use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use futures_channel::mpsc::UnboundedSender;
use futures_util::{Stream, StreamExt};
use matchbox_socket::{Packet, PeerId, PeerState, WebRtcSocket};
use web_time::Instant;

use super::repeat::{Catcher, Repeater};
use super::wire::PeerKey;
use super::{Arrival, Channel, PlayerId};
use crate::ecs::FastMap;

const HELLO: u8 = 0;
const DATA: u8 = 1;
const HELLO_EVERY: Duration = Duration::from_millis(200);
const UNSTEADY: Duration = Duration::from_millis(500);
const SILENCE_LIMIT: Duration = Duration::from_millis(1500);
const MOST_PEERS: usize = 16;
const LOSS_SCALE: f32 = 255.0;

type Incoming = (PeerId, Packet, Instant);

#[derive(Default)]
struct Link {
    claims: Option<(PlayerId, Instant)>,
    confirmed: bool,
    confirms_me: bool,
    outgoing: Repeater,
    incoming: Catcher,
}

impl Link {
    fn sender(&self) -> Option<PlayerId> {
        let (player, heard) = self.claims?;
        (self.confirmed && heard.elapsed() < SILENCE_LIMIT).then_some(player)
    }

    fn player(&self) -> Option<PlayerId> {
        self.sender().filter(|_| self.confirms_me)
    }

    fn confirm(&mut self, peer: PeerId, known: &FastMap<PlayerId, PeerKey>) -> bool {
        let known = self.claims.and_then(|(player, _)| known.get(&player));
        let confirmed = known == Some(&peer.0.into_bytes());
        std::mem::replace(&mut self.confirmed, confirmed) != confirmed
    }
}

pub(super) struct Mesh {
    socket: WebRtcSocket,
    outgoing: UnboundedSender<(PeerId, Packet)>,
    incoming: Receiver<Incoming>,
    links: FastMap<PeerId, Link>,
    known: FastMap<PlayerId, PeerKey>,
    ready: VecDeque<Arrival>,
    private: bool,
    greeted: Option<Instant>,
}

impl Mesh {
    pub fn join(url: &str) -> Option<Self> {
        let (mut socket, messages) = WebRtcSocket::new_unreliable(url);
        let (outgoing, packets) = socket.take_channel(0).ok()?.split();
        let (arrived, incoming) = mpsc::channel();
        start(run(messages));
        start(note_arrivals(packets, arrived));
        Some(Mesh {
            socket,
            outgoing,
            incoming,
            links: FastMap::default(),
            known: FastMap::default(),
            ready: VecDeque::new(),
            private: false,
            greeted: None,
        })
    }

    pub fn key(&mut self) -> Option<PeerKey> {
        self.socket.id().map(|id| id.0.into_bytes())
    }

    pub fn know(&mut self, known: &FastMap<PlayerId, PeerKey>) {
        self.known.clone_from(known);
        for (&peer, link) in &mut self.links {
            if link.confirm(peer, &self.known) {
                self.greeted = None;
            }
        }
    }

    pub fn lane(url: &str) -> Option<Self> {
        let mut mesh = Mesh::join(url)?;
        mesh.private = true;
        Some(mesh)
    }

    pub fn is_open(&self) -> bool {
        self.links.values().any(|link| link.player().is_some())
    }

    pub fn is_unsteady(&self) -> bool {
        let quiet = |link: &Link| {
            let heard = link.claims.map(|(_, heard)| heard.elapsed());
            link.player().is_some() && heard.is_some_and(|heard| heard > UNSTEADY)
        };
        self.links.values().any(quiet)
    }

    pub fn is_linked(&self) -> bool {
        !self.links.is_empty()
    }

    pub fn players(&self) -> Vec<PlayerId> {
        self.links.values().filter_map(Link::player).collect()
    }

    pub fn update(&mut self, me: PlayerId) -> bool {
        let Ok(changes) = self.socket.try_update_peers() else {
            return false;
        };
        for (peer, state) in changes {
            match state {
                PeerState::Connected if self.links.len() < MOST_PEERS => {
                    self.links.insert(peer, Link::default());
                    self.greeted = None;
                }
                PeerState::Connected => {}
                PeerState::Disconnected => {
                    self.links.remove(&peer);
                }
            }
        }
        while let Ok((peer, data, at)) = self.incoming.try_recv() {
            self.take_in(peer, &data, at);
        }
        if self.greeted.is_none_or(|at| at.elapsed() >= HELLO_EVERY) {
            self.greeted = Some(Instant::now());
            for (&peer, link) in &self.links {
                let [low, high] = me.to_le_bytes();
                let loss = (link.incoming.loss * LOSS_SCALE).ceil() as u8;
                let hello =
                    Packet::copy_from_slice(&[HELLO, low, high, loss, link.confirmed as u8]);
                self.outgoing.unbounded_send((peer, hello)).ok();
            }
        }
        true
    }

    fn take_in(&mut self, peer: PeerId, data: &[u8], at: Instant) {
        let Some(link) = self.links.get_mut(&peer) else {
            return;
        };
        match data {
            [HELLO, low, high, loss, confirms_me] => {
                link.claims = Some((PlayerId::from_le_bytes([*low, *high]), at));
                link.confirms_me = *confirms_me != 0;
                if self.private && !link.confirmed {
                    link.confirmed = true;
                    self.greeted = None;
                } else if !self.private && link.confirm(peer, &self.known) {
                    self.greeted = None;
                }
                link.outgoing.loss = *loss as f32 / LOSS_SCALE;
            }
            [DATA, data @ ..] => {
                let direct = link.sender();
                if direct.is_none() {
                    return;
                }
                link.claims = link.claims.map(|(player, heard)| (player, heard.max(at)));
                let direct = direct.filter(|_| !self.private);
                let age = at.elapsed().as_secs_f64();
                let packets = link.incoming.open(data).into_iter();
                self.ready.extend(packets.map(|bytes| Arrival {
                    channel: Channel::Unreliable,
                    bytes,
                    age,
                    direct,
                }));
            }
            _ => {}
        }
    }

    pub fn send(&mut self, bytes: &[u8], wanted: impl Fn(PlayerId) -> bool) {
        for (&peer, link) in &mut self.links {
            if !link.player().is_some_and(&wanted) {
                continue;
            }
            let mut data = vec![DATA];
            link.outgoing.pack(&mut data, bytes);
            self.outgoing.unbounded_send((peer, data.into())).ok();
        }
    }

    pub fn receive(&mut self) -> Option<Arrival> {
        self.ready.pop_front()
    }
}

impl Drop for Mesh {
    fn drop(&mut self) {
        self.outgoing.close_channel();
    }
}

async fn note_arrivals(
    mut packets: impl Stream<Item = (PeerId, Packet)> + Unpin,
    incoming: Sender<Incoming>,
) {
    while let Some((peer, packet)) = packets.next().await {
        if incoming.send((peer, packet, Instant::now())).is_err() {
            return;
        }
    }
}

async fn run(future: matchbox_socket::MessageLoopFuture) {
    if let Err(e) = future.await {
        log::warn!("no direct connection to the other players: {e}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start(future: impl Future<Output = ()> + Send + 'static) {
    std::thread::spawn(move || pollster::block_on(future));
}

#[cfg(target_arch = "wasm32")]
fn start(future: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(future);
}
