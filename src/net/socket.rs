use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tungstenite::client::{ClientRequestBuilder, IntoClientRequest};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tungstenite::{Error, Message, WebSocket};

#[cfg(feature = "online")]
use super::direct::Mesh;
use super::frame::Frame;
use super::room::dismissal;
#[cfg(feature = "online")]
use super::wire::Op;
use super::wire::PROTOCOL;
use super::{Arrival, Channel, PlayerId, Room, Transport};

const IDLE: Duration = Duration::from_millis(1);
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(5);
const PING_EVERY: Duration = Duration::from_secs(2);
const SILENCE_LIMIT: Duration = Duration::from_secs(10);
const KEY_HEADER: &str = "Authorization";
const KEY_SCHEME: &str = "Bearer ";
const EMPTY: Duration = Duration::from_millis(20);
const BURST_SECONDS: f64 = 4.0;
const MOST_WAITING: usize = 8 << 20;
const MOST_GREETING: usize = 64;
const SERVER_FULL: &str = "the server has no space for another room";
const ROOM_FULL: &str = "the room is full";
const WRONG_PROTOCOL: &str = "the room server and the game have different network protocols";
const WRONG_KEY: &str = "the server key is wrong";
const KICKED: &str = "you were removed from the room";
#[cfg(feature = "online")]
const LANE_PATIENCE: Duration = Duration::from_secs(8);
#[cfg(feature = "online")]
const LANE_TRIES: u32 = 3;
const GOODBYE: Duration = Duration::from_secs(2);
const LONGEST_VISITOR: usize = 64;
const REPLACED: &str = "another dedicated server took over the room";
const WRONG_VERSION: &str = "the room runs another version of the game";

#[derive(Clone, Copy, Debug)]
pub struct RoomLimits {
    pub rooms: usize,
    pub players: usize,
    pub served_players: usize,
    pub entities: usize,
    pub message_bytes: usize,
    pub bytes_per_second: f64,
}

impl Default for RoomLimits {
    fn default() -> Self {
        RoomLimits {
            rooms: 64,
            players: 64,
            served_players: 256,
            entities: usize::MAX,
            message_bytes: 16 << 20,
            bytes_per_second: f64::INFINITY,
        }
    }
}

type Socket = WebSocket<TcpStream>;

struct Line<S> {
    socket: WebSocket<S>,
    heard: Instant,
    open: bool,
    allowance: f64,
}

fn settings(most_bytes: usize) -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(most_bytes))
        .max_frame_size(Some(most_bytes))
        .max_write_buffer_size(MOST_WAITING)
}

fn hurry(stream: &TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_nonblocking(true)
}

impl<S: Read + Write> Line<S> {
    fn new(socket: WebSocket<S>) -> Self {
        Line {
            socket,
            heard: Instant::now(),
            open: true,
            allowance: 0.0,
        }
    }

    fn within(&mut self, limits: &RoomLimits, seconds: f64) {
        let earned = limits.bytes_per_second * seconds;
        let most = limits.bytes_per_second * BURST_SECONDS;
        self.allowance = (self.allowance - earned).max(0.0);
        self.open &= self.allowance <= most;
    }

    fn settle(&mut self, result: Result<(), Error>) {
        match result {
            Ok(()) => {}
            Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
            Err(_) => self.open = false,
        }
    }

    fn write(&mut self, message: Message) {
        let result = self.socket.write(message);
        self.settle(result);
    }

    fn flush(&mut self) {
        let result = self.socket.flush();
        self.settle(result);
    }

    fn read(&mut self) -> Option<Frame> {
        while self.open {
            match self.socket.read() {
                Ok(message) => {
                    self.heard = Instant::now();
                    match message {
                        Message::Binary(bytes) => {
                            self.allowance += bytes.len() as f64;
                            if let Some(frame) = Frame::unpack(bytes.to_vec()) {
                                return Some(frame);
                            }
                        }
                        Message::Close(Some(close)) if !close.reason.is_empty() => {
                            log::error!("the room refused the connection: {}", close.reason);
                        }
                        _ => {}
                    }
                }
                Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                    self.open = self.heard.elapsed() < SILENCE_LIMIT;
                    return None;
                }
                Err(_) => self.open = false,
            }
        }
        None
    }
}

pub struct SocketTransport {
    outgoing: Sender<Frame>,
    incoming: Receiver<(Frame, Instant)>,
    open: Arc<AtomicBool>,
}

impl SocketTransport {
    pub fn connect(url: &str) -> Self {
        SocketTransport::open(url, None)
    }

    pub fn serve(url: &str, key: &str) -> Self {
        SocketTransport::open(url, Some(key.to_string()))
    }

    fn open(url: &str, key: Option<String>) -> Self {
        let (outgoing, to_send) = mpsc::channel();
        let (received, incoming) = mpsc::channel();
        let open = Arc::new(AtomicBool::new(true));
        let (url, alive) = (url.to_string(), open.clone());
        thread::spawn(move || {
            if let Err(e) = dial(&url, key.as_deref(), &to_send, &received) {
                log::error!("could not connect to {url}: {e}");
            }
            alive.store(false, Ordering::Release);
        });
        SocketTransport {
            outgoing,
            incoming,
            open,
        }
    }

    pub(super) fn send_except(&mut self, channel: Channel, bytes: Vec<u8>, skip: Vec<PlayerId>) {
        let mut frame = Frame::new(channel, bytes);
        frame.skip = skip;
        self.outgoing.send(frame).ok();
    }
}

impl Transport for SocketTransport {
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) {
        self.send_except(channel, bytes, Vec::new());
    }

    fn receive(&mut self) -> Option<Arrival> {
        let (Frame { channel, bytes, .. }, at) = self.incoming.try_recv().ok()?;
        let age = at.elapsed().as_secs_f64();
        Some(Arrival {
            channel,
            bytes,
            age,
            direct: None,
        })
    }

    fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }
}

fn reach(host: &str) -> io::Result<TcpStream> {
    let mut last = io::Error::from(ErrorKind::NotFound);
    for address in host.to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, HANDSHAKE_LIMIT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(HANDSHAKE_LIMIT))?;
                return Ok(stream);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn dial(
    url: &str,
    key: Option<&str>,
    outgoing: &Receiver<Frame>,
    incoming: &Sender<(Frame, Instant)>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (scheme, rest) = url.split_once("://").ok_or("the address has no scheme")?;
    let host = rest.split('/').next().unwrap_or(rest);
    let config = Some(settings(RoomLimits::default().message_bytes));
    let mut request = ClientRequestBuilder::new(url.parse()?);
    if let Some(key) = key {
        request = request.with_header(KEY_HEADER, format!("{KEY_SCHEME}{key}"));
    }
    let request = request.into_client_request()?;
    match scheme {
        "ws" => {
            let stream = reach(host)?;
            let (socket, _) = tungstenite::client::client_with_config(request, stream, config)
                .map_err(|e| e.to_string())?;
            hurry(socket.get_ref())?;
            carry(Line::new(socket), outgoing, incoming);
        }
        #[cfg(feature = "online")]
        "wss" => {
            let port = if host.contains(':') { "" } else { ":443" };
            let stream = reach(&format!("{host}{port}"))?;
            let handle = stream.try_clone()?;
            let (socket, _) = tungstenite::client_tls_with_config(request, stream, config, None)
                .map_err(|e| e.to_string())?;
            hurry(&handle)?;
            carry(Line::new(socket), outgoing, incoming);
        }
        _ => return Err(format!("{scheme}:// is not supported in this build").into()),
    }
    Ok(())
}

fn carry<S: Read + Write>(
    mut line: Line<S>,
    outgoing: &Receiver<Frame>,
    incoming: &Sender<(Frame, Instant)>,
) {
    while line.open {
        let mut busy = false;
        loop {
            match outgoing.try_recv() {
                Ok(frame) => {
                    line.write(Message::binary(frame.pack()));
                    busy = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    line.socket.close(None).ok();
                    line.flush();
                    return;
                }
            }
        }
        while let Some(frame) = line.read() {
            incoming.send((frame, Instant::now())).ok();
            busy = true;
        }
        line.flush();
        if !busy {
            thread::sleep(IDLE);
        }
    }
}

struct Guest {
    socket: Socket,
    room: String,
    version: String,
    visitor: String,
    key: Option<String>,
}

#[derive(Clone, Default)]
struct Rules {
    limits: RoomLimits,
    key: String,
    #[cfg(feature = "online")]
    lanes: Option<String>,
}

#[cfg(feature = "online")]
struct Lane {
    mesh: Option<Mesh>,
    waiting: Instant,
    tries: u32,
}

struct Table {
    #[cfg(feature = "online")]
    fast: BTreeMap<PlayerId, Lane>,
    version: String,
    room: Room,
    lines: BTreeMap<PlayerId, Line<TcpStream>>,
    leaving: Vec<(Line<TcpStream>, Instant)>,
    visitors: BTreeMap<PlayerId, String>,
    banned: BTreeSet<String>,
}

pub struct RoomServer {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl RoomServer {
    pub fn start(address: impl ToSocketAddrs) -> io::Result<Self> {
        RoomServer::with_limits(address, RoomLimits::default())
    }

    pub fn with_limits(address: impl ToSocketAddrs, limits: RoomLimits) -> io::Result<Self> {
        RoomServer::with_key(address, limits, "")
    }

    pub fn with_key(
        address: impl ToSocketAddrs,
        limits: RoomLimits,
        key: &str,
    ) -> io::Result<Self> {
        let key = key.to_string();
        let rules = Rules {
            limits,
            key,
            #[cfg(feature = "online")]
            lanes: None,
        };
        RoomServer::run(address, rules)
    }

    #[cfg(feature = "online")]
    pub fn with_udp(
        address: impl ToSocketAddrs,
        limits: RoomLimits,
        key: &str,
        introductions: &str,
    ) -> io::Result<Self> {
        let (key, lanes) = (key.to_string(), Some(introductions.to_string()));
        RoomServer::run(address, Rules { limits, key, lanes })
    }

    fn run(address: impl ToSocketAddrs, rules: Rules) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || serve(&listener, &stopped, &rules));
        Ok(RoomServer {
            address,
            stop,
            thread: Some(thread),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for RoomServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

fn greet(stream: TcpStream, most_bytes: usize) -> Option<Guest> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(HANDSHAKE_LIMIT)).ok()?;
    let (mut path, mut key) = (String::new(), None);
    #[allow(clippy::result_large_err)]
    let note_path = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        path = request.uri().path().to_string();
        key = request.headers().get(KEY_HEADER).map(|key| {
            let key = key.to_str().unwrap_or_default();
            key.strip_prefix(KEY_SCHEME).unwrap_or_default().to_string()
        });
        Ok(response)
    };
    let config = Some(settings(most_bytes));
    let socket = tungstenite::accept_hdr_with_config(stream, note_path, config).ok()?;
    let mut parts = path.split('/').skip(1);
    Some(Guest {
        socket,
        room: parts.next()?.to_string(),
        version: parts.next().unwrap_or_default().to_string(),
        visitor: parts.next().unwrap_or_default().to_string(),
        key,
    })
}

fn dismiss(socket: &mut Socket, reason: &'static str) {
    let close = CloseFrame {
        code: CloseCode::Policy,
        reason: reason.into(),
    };
    socket.close(Some(close)).ok();
    socket.flush().ok();
}

fn refuse(mut guest: Guest, reason: &'static str) {
    dismiss(&mut guest.socket, reason);
}

fn same(a: &str, b: &str) -> bool {
    let pairs = a.bytes().zip(b.bytes());
    a.len() == b.len() && pairs.fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

fn speaks(version: &str) -> bool {
    let protocol = version.split('-').next().unwrap_or_default();
    u64::from_str_radix(protocol, 16) == Ok(PROTOCOL)
}

fn seat(tables: &mut BTreeMap<String, Table>, rules: &Rules, mut guest: Guest) {
    let Rules { limits, key, .. } = rules;
    if !speaks(&guest.version) || guest.visitor.len() > LONGEST_VISITOR {
        refuse(guest, WRONG_PROTOCOL);
        return;
    }
    let serves = guest.key.is_some();
    if guest
        .key
        .as_ref()
        .is_some_and(|k| key.is_empty() || !same(k, key))
    {
        log::warn!("refused a dedicated server with a wrong key");
        refuse(guest, WRONG_KEY);
        return;
    }
    if !tables.contains_key(&guest.room) && tables.len() >= limits.rooms {
        refuse(guest, SERVER_FULL);
        return;
    }
    let table = tables.entry(guest.room.clone()).or_insert_with(|| Table {
        version: guest.version.clone(),
        room: Room::with_room_for(limits.entities),
        lines: BTreeMap::new(),
        #[cfg(feature = "online")]
        fast: BTreeMap::new(),
        leaving: Vec::new(),
        visitors: BTreeMap::new(),
        banned: BTreeSet::new(),
    });
    if table.version != guest.version {
        refuse(guest, WRONG_VERSION);
        return;
    }
    if !serves && table.banned.contains(&guest.visitor) {
        let frame = Frame::new(Channel::Reliable, dismissal(0));
        guest.socket.write(Message::binary(frame.pack())).ok();
        refuse(guest, KICKED);
        return;
    }
    if !serves && table.room.players().count() >= table.seats(limits) {
        refuse(guest, ROOM_FULL);
        return;
    }
    if hurry(guest.socket.get_ref()).is_ok() {
        let line = Line::new(guest.socket);
        let replaced = table.room.server().filter(|_| serves);
        let player = match serves {
            true => table.room.join_server(),
            false => table.room.join(),
        };
        table.lines.insert(player, line);
        table.visitors.insert(player, guest.visitor);
        if let Some(old) = replaced {
            table.room.leave(old);
            table.dismiss(old, REPLACED);
        }
    }
}

#[cfg(feature = "online")]
impl Table {
    fn run_lanes(&mut self, url: &str) -> bool {
        let server = self.room.server();
        self.fast
            .retain(|player, _| self.lines.contains_key(player));
        for &player in self.lines.keys().filter(|p| Some(**p) != server) {
            let lane = self.fast.entry(player).or_insert_with(|| Lane {
                mesh: None,
                waiting: Instant::now(),
                tries: 0,
            });
            if lane.mesh.as_ref().is_some_and(Mesh::is_open) {
                lane.waiting = Instant::now();
                lane.tries = 1;
            }
            let due = lane.tries == 0 || lane.waiting.elapsed() > LANE_PATIENCE;
            if due && lane.tries < LANE_TRIES {
                let name = uuid::Uuid::new_v4().simple().to_string();
                lane.mesh = Mesh::lane(&format!("{url}/{name}"));
                lane.waiting = Instant::now();
                lane.tries += 1;
                self.room.tell(player, vec![Op::Lane(name)]);
            }
        }
        let mut busy = false;
        for (&player, lane) in &mut self.fast {
            let Some(mesh) = &mut lane.mesh else {
                continue;
            };
            if !mesh.update(0) {
                lane.mesh = None;
                continue;
            }
            while let Some(arrival) = mesh.receive() {
                busy = true;
                if let Some(line) = self.lines.get_mut(&player) {
                    line.allowance += arrival.bytes.len() as f64;
                }
                let Some(frame) = Frame::unpack(arrival.bytes) else {
                    continue;
                };
                let (channel, room) = (Channel::Unreliable, &mut self.room);
                if let Err(e) = room.receive_except(player, channel, &frame.bytes, &frame.skip) {
                    log::warn!("player {player}: {e}");
                }
            }
        }
        busy
    }

    fn send_fast(&mut self, player: PlayerId, bytes: &[u8]) -> bool {
        let mesh = self.fast.get_mut(&player);
        let mesh = mesh.and_then(|lane| lane.mesh.as_mut());
        let mesh = mesh.filter(|mesh| mesh.is_open());
        mesh.map(|mesh| mesh.send(bytes, |_| true)).is_some()
    }
}

impl Table {
    fn seats(&self, limits: &RoomLimits) -> usize {
        match self.room.server() {
            Some(_) => limits.served_players,
            None => limits.players,
        }
    }

    fn dismiss(&mut self, player: PlayerId, reason: &'static str) {
        self.visitors.remove(&player);
        if let Some(mut line) = self.lines.remove(&player) {
            dismiss(&mut line.socket, reason);
            self.leaving.push((line, Instant::now()));
        }
    }

    fn see_off(&mut self) {
        for player in self.room.take_kicked() {
            let visitor = self.visitors.get(&player).cloned();
            self.banned.insert(visitor.unwrap_or_default());
            self.dismiss(player, KICKED);
        }
        self.leaving.retain_mut(|(line, since)| {
            while line.read().is_some() {}
            line.flush();
            line.open && since.elapsed() < GOODBYE
        });
    }

    fn turn(&mut self, limits: &RoomLimits, seconds: f64, ping: bool) -> bool {
        let mut busy = false;
        for (&player, line) in &mut self.lines {
            if self.room.server() != Some(player) {
                line.within(limits, seconds);
            }
            while let Some(frame) = line.read() {
                busy = true;
                let Frame {
                    channel,
                    bytes,
                    skip,
                } = frame;
                let room = &mut self.room;
                if let Err(e) = room.receive_except(player, channel, &bytes, &skip) {
                    log::warn!("player {player}: {e}");
                }
            }
            if ping {
                line.write(Message::Ping(Vec::new().into()));
            }
        }
        let room = &mut self.room;
        self.lines.retain(|&player, line| {
            if !line.open {
                room.leave(player);
                self.visitors.remove(&player);
            }
            line.open
        });
        for packet in self.room.take_outbox() {
            busy = true;
            #[cfg(feature = "online")]
            if packet.channel == Channel::Unreliable && self.send_fast(packet.to, &packet.bytes) {
                continue;
            }
            if let Some(line) = self.lines.get_mut(&packet.to) {
                let frame = Frame::new(packet.channel, packet.bytes);
                line.write(Message::binary(frame.pack()));
            }
        }
        for line in self.lines.values_mut() {
            line.flush();
        }
        self.see_off();
        busy
    }
}

fn serve(listener: &TcpListener, stop: &AtomicBool, rules: &Rules) {
    let limits = rules.limits;
    let greeting = Arc::new(AtomicUsize::new(0));
    let mut turned = Instant::now();
    let (greeted, guests) = mpsc::channel();
    let mut tables: BTreeMap<String, Table> = BTreeMap::new();
    let mut pinged = Instant::now();
    while !stop.load(Ordering::Acquire) {
        while let Ok((stream, _)) = listener.accept() {
            if greeting.load(Ordering::Acquire) >= MOST_GREETING {
                continue;
            }
            let (greeted, greeting) = (greeted.clone(), greeting.clone());
            greeting.fetch_add(1, Ordering::AcqRel);
            thread::spawn(move || {
                if let Some(guest) = greet(stream, limits.message_bytes) {
                    greeted.send(guest).ok();
                }
                greeting.fetch_sub(1, Ordering::AcqRel);
            });
        }
        while let Ok(guest) = guests.try_recv() {
            seat(&mut tables, rules, guest);
        }
        let ping = pinged.elapsed() >= PING_EVERY;
        if ping {
            pinged = Instant::now();
        }
        let mut busy = false;
        let seconds = turned.elapsed().as_secs_f64();
        turned = Instant::now();
        for table in tables.values_mut() {
            busy |= table.turn(&limits, seconds, ping);
            #[cfg(feature = "online")]
            if let Some(url) = &rules.lanes {
                busy |= table.run_lanes(url);
            }
        }
        tables.retain(|_, table| !table.lines.is_empty());
        if tables.is_empty() {
            thread::sleep(EMPTY);
        } else if !busy {
            thread::sleep(IDLE);
        }
    }
}
