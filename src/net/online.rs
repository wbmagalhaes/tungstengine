use std::time::Duration;

use web_time::Instant;

use super::account::{new_session, visitor};
use super::code::{new_code, read_code};
use super::connection::Address;
use super::direct::Mesh;
use super::frame::Frame;
use super::session::{Net, scoped};
use super::{Arrival, Channel, Failure, PlayerId, Route, SocketTransport, Transport};
use crate::ecs::{FastMap, World};

const FIRST_RETRY: Duration = Duration::from_secs(6);
const MOST_RETRIES: u32 = 3;

pub struct OnlineTransport {
    relay: SocketTransport,
    mesh: Option<Mesh>,
    introductions: Option<String>,
    known: FastMap<PlayerId, [u8; 16]>,
    lanes: Option<String>,
    lane: Option<Mesh>,
    others: usize,
    server: bool,
    watchers: Option<Vec<PlayerId>>,
    unlinked: Option<Instant>,
    retries: u32,
}

impl OnlineTransport {
    pub fn connect(relay: &str, direct: Option<&str>) -> Self {
        OnlineTransport {
            relay: SocketTransport::connect(relay),
            mesh: direct.and_then(Mesh::join),
            introductions: direct.map(str::to_string),
            known: FastMap::default(),
            lanes: None,
            lane: None,
            others: 0,
            server: false,
            watchers: None,
            unlinked: None,
            retries: 0,
        }
    }

    pub fn with_lanes(mut self, url: &str) -> Self {
        self.lanes = Some(url.to_string());
        self
    }

    fn retry(&mut self) {
        let Some(url) = &self.introductions else {
            return;
        };
        if self.mesh.as_ref().is_some_and(Mesh::is_linked) {
            self.unlinked = None;
            self.retries = 0;
            return;
        }
        if self.others == 0 {
            self.unlinked = None;
            return;
        }
        let since = *self.unlinked.get_or_insert_with(Instant::now);
        let wait = FIRST_RETRY * (1 << self.retries);
        if self.retries < MOST_RETRIES && since.elapsed() >= wait {
            self.mesh = Mesh::join(url);
            if let Some(mesh) = &mut self.mesh {
                mesh.know(&self.known);
            }
            self.unlinked = None;
            self.retries += 1;
        }
    }
}

impl Transport for OnlineTransport {
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) {
        let direct = match (&mut self.mesh, channel) {
            (Some(mesh), Channel::Unreliable) => {
                let watchers = self.watchers.as_deref();
                let watched = |player| watchers.is_none_or(|w| w.contains(&player));
                mesh.send(&bytes, watched);
                let mut players = mesh.players();
                players.retain(|player| watched(*player));
                players
            }
            _ => Vec::new(),
        };
        let others = self.watchers.as_ref().map_or(self.others, Vec::len);
        if self.server || channel == Channel::Reliable || direct.len() < others {
            let lane = self.lane.as_mut();
            let lane = lane.filter(|l| channel == Channel::Unreliable && l.is_open());
            match lane {
                Some(lane) => {
                    let mut frame = Frame::new(channel, bytes);
                    frame.skip = direct;
                    lane.send(&frame.pack(), |_| true);
                }
                None => self.relay.send_except(channel, bytes, direct),
            }
        }
    }

    fn receive(&mut self) -> Option<Arrival> {
        let direct = self.mesh.as_mut().and_then(Mesh::receive);
        let direct = direct.or_else(|| self.lane.as_mut()?.receive());
        direct.or_else(|| self.relay.receive())
    }

    fn is_open(&self) -> bool {
        self.relay.is_open()
    }

    fn is_connected(&self) -> bool {
        self.relay.is_connected()
    }

    fn failure(&self) -> Option<Failure> {
        self.relay.failure()
    }

    fn meet(&mut self, me: PlayerId, others: usize, server: bool) {
        self.others = others;
        self.server = server;
        if me != 0 && self.mesh.as_mut().is_some_and(|mesh| !mesh.update(me)) {
            self.mesh = None;
        }
        if self.lane.as_mut().is_some_and(|lane| !lane.update(me)) {
            self.lane = None;
        }
        self.retry();
    }

    fn is_unsteady(&self) -> bool {
        let mut meshes = self.mesh.iter().chain(&self.lane);
        meshes.any(Mesh::is_unsteady)
    }

    fn uses_udp(&self) -> bool {
        self.lane.as_ref().is_some_and(Mesh::is_open) || !self.direct_players().is_empty()
    }

    fn open_lane(&mut self, name: &str) {
        let url = self.lanes.as_ref().map(|url| format!("{url}/{name}"));
        self.lane = url.and_then(|url| Mesh::lane(&url));
    }

    fn watched_by(&mut self, players: Vec<PlayerId>) {
        self.watchers = Some(players);
    }

    fn peer_key(&mut self) -> Option<[u8; 16]> {
        self.mesh.as_mut()?.key()
    }

    fn introduce(&mut self, player: PlayerId, key: [u8; 16]) {
        self.known.insert(player, key);
        if let Some(mesh) = &mut self.mesh {
            mesh.know(&self.known);
        }
    }

    fn forget(&mut self, player: PlayerId) {
        self.known.remove(&player);
        if let Some(mesh) = &mut self.mesh {
            mesh.know(&self.known);
        }
    }

    fn direct_players(&self) -> Vec<PlayerId> {
        self.mesh.as_ref().map_or_else(Vec::new, Mesh::players)
    }
}

#[cfg(target_arch = "wasm32")]
pub fn room_in_link() -> Option<String> {
    let query = web_sys::window()?.location().search().ok()?;
    let mut pairs = query.trim_start_matches('?').split('&');
    read_code(pairs.find_map(|pair| pair.strip_prefix("room="))?)
}

impl World {
    pub fn open_room(&mut self) -> String {
        let code = new_code();
        self.enter_room(&code);
        code
    }

    pub fn join_room(&mut self, code: &str) -> bool {
        let code = read_code(code);
        if let Some(code) = &code {
            self.enter_room(code);
        }
        code.is_some()
    }

    fn enter_room(&mut self, code: &str) {
        let config = self.net_config();
        let Some(server) = config.server else {
            self.fail(Failure::NoServer);
            return;
        };
        let version = self.version_tag();
        let (visitor, session) = (visitor(self, code), new_session());
        let relay = format!("{server}/play/{code}/{version}/{visitor}/{session}");
        let direct = format!("{server}/direct/{code}-{version}");
        let direct = (config.route == Route::Direct).then_some(direct);
        let lanes = format!("{server}/direct");
        self.enter(Address::Online {
            relay,
            direct,
            lanes,
        });
        scoped(self, |_, net| net.code = Some(code.to_string()));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn serve_room(&mut self, code: &str, key: &str) -> bool {
        let server = self.net_config().server;
        let (Some(server), Some(code)) = (server, read_code(code)) else {
            log::error!("serve_room needs NetConfig::server and a valid room code");
            return false;
        };
        let version = self.version_tag();
        self.serve(format!("{server}/play/{code}/{version}"), key, None);
        true
    }

    pub fn room_code(&self) -> Option<&str> {
        self.resource::<Net>().ok()?.code.as_deref()
    }

    pub fn direct_players(&self) -> Vec<PlayerId> {
        let transport = self.resource::<Net>().ok();
        let transport = transport.and_then(|net| net.transport.as_ref());
        transport.map_or_else(Vec::new, |t| t.direct_players())
    }
}
