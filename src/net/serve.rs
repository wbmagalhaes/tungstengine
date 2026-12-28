use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::time::{Duration, Instant};

use super::lan::LAN_ROOM;
use super::socket::{RoomLimits, RoomServer, SocketTransport};
use crate::ecs::{Resource, World};

const RETRY_EVERY: Duration = Duration::from_secs(3);

#[derive(Resource)]
struct Serving {
    url: String,
    key: String,
    hosted: Option<RoomServer>,
    tried: Instant,
}

fn random_key() -> String {
    let part = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

impl World {
    pub fn host_server(&mut self, port: u16) -> io::Result<()> {
        let key = random_key();
        let limits = RoomLimits::default();
        let server = RoomServer::with_key(("0.0.0.0", port), limits, &key)?;
        let port = server.address().port();
        let version = self.version_tag();
        let url = format!("ws://127.0.0.1:{port}/{LAN_ROOM}/{version}");
        self.serve(url, &key, Some(server));
        Ok(())
    }

    pub(super) fn hosted(&self) -> Option<&RoomServer> {
        self.resource::<Serving>().ok()?.hosted.as_ref()
    }

    pub(super) fn serve(&mut self, url: String, key: &str, hosted: Option<RoomServer>) {
        self.join(SocketTransport::serve(&url, key));
        self.insert_resource(Serving {
            url,
            key: key.to_string(),
            hosted,
            tried: Instant::now(),
        });
    }

    pub fn keep_serving(&mut self) {
        if self.is_online() || self.is_joining() {
            return;
        }
        let Ok(serving) = self.resource_mut::<Serving>() else {
            return;
        };
        if serving.tried.elapsed() < RETRY_EVERY {
            return;
        }
        serving.tried = Instant::now();
        let transport = SocketTransport::serve(&serving.url, &serving.key);
        self.join(transport);
    }
}
