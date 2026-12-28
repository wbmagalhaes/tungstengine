use std::io;

use super::session::{Net, scoped};
use super::socket::{RoomServer, SocketTransport};
use crate::ecs::World;

const LAN_ROOM: &str = "lan";

impl World {
    pub fn host_lan(&mut self, port: u16) -> io::Result<()> {
        let server = RoomServer::start(("0.0.0.0", port))?;
        let port = server.address().port();
        self.join_lan("127.0.0.1", port);
        scoped(self, |_, net| net.server = Some(server));
        Ok(())
    }

    pub fn lan_port(&self) -> Option<u16> {
        let net = self.resource::<Net>().ok()?;
        net.server.as_ref().map(|server| server.address().port())
    }

    pub fn join_lan(&mut self, host: &str, port: u16) {
        self.join_url(&format!("ws://{host}:{port}/{LAN_ROOM}"));
    }

    pub fn join_url(&mut self, room: &str) {
        let version = self.net_version();
        self.join(SocketTransport::connect(&format!("{room}/{version:016x}")));
    }
}
