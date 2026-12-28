use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::CloseFrame;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::{Error, Message, WebSocket};

use super::{Channel, PlayerId, Room, Transport};

const IDLE: Duration = Duration::from_millis(1);
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(5);
const PING_EVERY: Duration = Duration::from_secs(2);
const SILENCE_LIMIT: Duration = Duration::from_secs(10);
const WRONG_VERSION: &str = "the room runs another version of the game";

type Socket = WebSocket<TcpStream>;
type Frame = (Channel, Vec<u8>);

fn pack((channel, mut bytes): Frame) -> Message {
    bytes.push((channel == Channel::Unreliable) as u8);
    Message::binary(bytes)
}

fn unpack(mut bytes: Vec<u8>) -> Option<Frame> {
    let channel = match bytes.pop()? {
        0 => Channel::Reliable,
        1 => Channel::Unreliable,
        _ => return None,
    };
    Some((channel, bytes))
}

struct Line {
    socket: Socket,
    heard: Instant,
    open: bool,
}

impl Line {
    fn new(socket: Socket) -> io::Result<Self> {
        let stream = socket.get_ref();
        stream.set_nodelay(true)?;
        stream.set_nonblocking(true)?;
        Ok(Line {
            socket,
            heard: Instant::now(),
            open: true,
        })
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
                            if let Some(frame) = unpack(bytes.to_vec()) {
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
    incoming: Receiver<Frame>,
    open: Arc<AtomicBool>,
}

impl SocketTransport {
    pub fn connect(url: &str) -> Self {
        let (outgoing, to_send) = mpsc::channel();
        let (received, incoming) = mpsc::channel();
        let open = Arc::new(AtomicBool::new(true));
        let (url, alive) = (url.to_string(), open.clone());
        thread::spawn(move || {
            match dial(&url) {
                Ok(line) => carry(line, &to_send, &received),
                Err(e) => log::error!("could not connect to {url}: {e}"),
            }
            alive.store(false, Ordering::Release);
        });
        SocketTransport {
            outgoing,
            incoming,
            open,
        }
    }
}

impl Transport for SocketTransport {
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) {
        self.outgoing.send((channel, bytes)).ok();
    }

    fn receive(&mut self) -> Option<Frame> {
        self.incoming.try_recv().ok()
    }

    fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }
}

fn dial(url: &str) -> Result<Line, Box<dyn std::error::Error>> {
    let host = url
        .strip_prefix("ws://")
        .ok_or("only ws:// works for now")?;
    let host = host.split('/').next().unwrap_or(host);
    let mut last = io::Error::from(ErrorKind::NotFound);
    for address in host.to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, HANDSHAKE_LIMIT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(HANDSHAKE_LIMIT))?;
                let (socket, _) = tungstenite::client(url, stream).map_err(|e| e.to_string())?;
                return Ok(Line::new(socket)?);
            }
            Err(e) => last = e,
        }
    }
    Err(last.into())
}

fn carry(mut line: Line, outgoing: &Receiver<Frame>, incoming: &Sender<Frame>) {
    while line.open {
        let mut busy = false;
        loop {
            match outgoing.try_recv() {
                Ok(frame) => {
                    line.write(pack(frame));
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
            incoming.send(frame).ok();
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
}

struct Table {
    version: String,
    room: Room,
    lines: BTreeMap<PlayerId, Line>,
}

pub struct RoomServer {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl RoomServer {
    pub fn start(address: impl ToSocketAddrs) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || serve(&listener, &stopped));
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

fn greet(stream: TcpStream) -> Option<Guest> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(HANDSHAKE_LIMIT)).ok()?;
    let mut path = String::new();
    #[allow(clippy::result_large_err)]
    let note_path = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        path = request.uri().path().to_string();
        Ok(response)
    };
    let socket = tungstenite::accept_hdr(stream, note_path).ok()?;
    let mut parts = path.split('/').skip(1);
    Some(Guest {
        socket,
        room: parts.next()?.to_string(),
        version: parts.next().unwrap_or_default().to_string(),
    })
}

fn seat(tables: &mut BTreeMap<String, Table>, mut guest: Guest) {
    let table = tables.entry(guest.room).or_insert_with(|| Table {
        version: guest.version.clone(),
        room: Room::default(),
        lines: BTreeMap::new(),
    });
    if table.version != guest.version {
        let close = CloseFrame {
            code: CloseCode::Policy,
            reason: WRONG_VERSION.into(),
        };
        guest.socket.close(Some(close)).ok();
        guest.socket.flush().ok();
        return;
    }
    if let Ok(line) = Line::new(guest.socket) {
        let player = table.room.join();
        table.lines.insert(player, line);
    }
}

impl Table {
    fn turn(&mut self, ping: bool) -> bool {
        let mut busy = false;
        for (&player, line) in &mut self.lines {
            while let Some((channel, bytes)) = line.read() {
                busy = true;
                if let Err(e) = self.room.receive(player, channel, &bytes) {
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
            }
            line.open
        });
        for packet in self.room.take_outbox() {
            busy = true;
            if let Some(line) = self.lines.get_mut(&packet.to) {
                line.write(pack((packet.channel, packet.bytes)));
            }
        }
        for line in self.lines.values_mut() {
            line.flush();
        }
        busy
    }
}

fn serve(listener: &TcpListener, stop: &AtomicBool) {
    let (greeted, guests) = mpsc::channel();
    let mut tables: BTreeMap<String, Table> = BTreeMap::new();
    let mut pinged = Instant::now();
    while !stop.load(Ordering::Acquire) {
        while let Ok((stream, _)) = listener.accept() {
            let greeted = greeted.clone();
            thread::spawn(move || {
                if let Some(guest) = greet(stream) {
                    greeted.send(guest).ok();
                }
            });
        }
        while let Ok(guest) = guests.try_recv() {
            seat(&mut tables, guest);
        }
        let ping = pinged.elapsed() >= PING_EVERY;
        if ping {
            pinged = Instant::now();
        }
        let mut busy = false;
        for table in tables.values_mut() {
            busy |= table.turn(ping);
        }
        tables.retain(|_, table| !table.lines.is_empty());
        if !busy {
            thread::sleep(IDLE);
        }
    }
}
