#[cfg(not(target_arch = "wasm32"))]
use std::io;

use super::account::{new_session, visitor};
use super::connection::Address;
#[cfg(not(target_arch = "wasm32"))]
use super::session::{Net, scoped};
#[cfg(not(target_arch = "wasm32"))]
use super::socket::RoomServer;
use crate::ecs::World;

pub(super) const LAN_ROOM: &str = "lan";

impl World {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn host_lan(&mut self, port: u16) -> io::Result<()> {
        let server = RoomServer::start(("0.0.0.0", port))?;
        server.close_on_stop();
        let port = server.address().port();
        self.join_lan("127.0.0.1", port);
        scoped(self, |_, net| net.server = Some(server));
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn lan_port(&self) -> Option<u16> {
        let net = self.resource::<Net>().ok();
        let server = net.and_then(|net| net.server.as_ref());
        let server = server.or_else(|| self.hosted())?;
        Some(server.address().port())
    }

    pub fn join_lan(&mut self, host: &str, port: u16) {
        self.join_url(&format!("ws://{host}:{port}/{LAN_ROOM}"));
    }

    pub fn join_url(&mut self, room: &str) {
        let version = self.version_tag();
        let visitor = visitor(self, room);
        let session = new_session();
        let url = format!("{room}/{version}/{visitor}/{session}");
        self.enter(Address::Url(url));
    }
}
