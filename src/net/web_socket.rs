use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BinaryType, CloseEvent, Event, MessageEvent, WebSocket};
use web_time::Instant;

use super::frame::Frame;
use super::{Arrival, Channel, Failure, PlayerId, Transport};

#[derive(Default)]
struct Shared {
    incoming: VecDeque<(Frame, Instant)>,
    waiting: Vec<Vec<u8>>,
    connected: bool,
    closed: bool,
    failure: Option<Failure>,
}

struct Listeners {
    _open: Closure<dyn FnMut(Event)>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
}

pub struct SocketTransport {
    socket: Option<WebSocket>,
    shared: Rc<RefCell<Shared>>,
    _listeners: Option<Listeners>,
}

impl SocketTransport {
    pub fn connect(url: &str) -> Self {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let Ok(socket) = WebSocket::new(url) else {
            log::error!("could not connect to {url}");
            shared.borrow_mut().closed = true;
            return SocketTransport {
                socket: None,
                shared,
                _listeners: None,
            };
        };
        socket.set_binary_type(BinaryType::Arraybuffer);
        let listeners = listen(&socket, &shared);
        SocketTransport {
            socket: Some(socket),
            shared,
            _listeners: Some(listeners),
        }
    }

    pub(super) fn send_except(&mut self, channel: Channel, bytes: Vec<u8>, skip: Vec<PlayerId>) {
        let mut frame = Frame::new(channel, bytes);
        frame.skip = skip;
        let data = frame.pack();
        let mut shared = self.shared.borrow_mut();
        if !shared.connected {
            shared.waiting.push(data);
        } else if let Some(socket) = &self.socket {
            socket.send_with_u8_array(&data).ok();
        }
    }
}

fn listen(socket: &WebSocket, shared: &Rc<RefCell<Shared>>) -> Listeners {
    let (state, opened) = (shared.clone(), socket.clone());
    let open = Closure::<dyn FnMut(Event)>::new(move |_| {
        let mut state = state.borrow_mut();
        state.connected = true;
        for data in std::mem::take(&mut state.waiting) {
            opened.send_with_u8_array(&data).ok();
        }
    });
    let state = shared.clone();
    let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let bytes = js_sys::Uint8Array::new(&event.data()).to_vec();
        if let Some(frame) = Frame::unpack(bytes) {
            let arrived = (frame, Instant::now());
            state.borrow_mut().incoming.push_back(arrived);
        }
    });
    let state = shared.clone();
    let close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
        if !event.reason().is_empty() {
            log::error!("the room refused the connection: {}", event.reason());
        }
        let mut state = state.borrow_mut();
        state.failure = Failure::from_code(event.code());
        state.closed = true;
    });
    socket.set_onopen(Some(open.as_ref().unchecked_ref()));
    socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
    socket.set_onclose(Some(close.as_ref().unchecked_ref()));
    Listeners {
        _open: open,
        _message: message,
        _close: close,
    }
}

impl Transport for SocketTransport {
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) {
        self.send_except(channel, bytes, Vec::new());
    }

    fn receive(&mut self) -> Option<Arrival> {
        let (frame, at) = self.shared.borrow_mut().incoming.pop_front()?;
        Some(Arrival {
            channel: frame.channel,
            bytes: frame.bytes,
            age: at.elapsed().as_secs_f64(),
            direct: None,
        })
    }

    fn is_open(&self) -> bool {
        let shared = self.shared.borrow();
        !shared.closed || !shared.incoming.is_empty()
    }

    fn is_connected(&self) -> bool {
        self.shared.borrow().connected
    }

    fn failure(&self) -> Option<Failure> {
        self.shared.borrow().failure
    }
}

impl Drop for SocketTransport {
    fn drop(&mut self) {
        if let Some(socket) = &self.socket {
            socket.set_onopen(None);
            socket.set_onmessage(None);
            socket.set_onclose(None);
            socket.close().ok();
        }
    }
}
