use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use matchbox_signaling::SignalingServer;
use matchbox_signaling::SignalingServerBuilder;
use matchbox_signaling::topologies::full_mesh::{FullMesh, FullMeshCallbacks, FullMeshState};
use tungstengine::net::RoomLimits;

const LONGEST_ROOM: usize = 32;

pub const PUBLIC: RoomLimits = RoomLimits {
    rooms: 200,
    players: 16,
    served_players: 128,
    entities: 5000,
    message_bytes: 1 << 20,
    bytes_per_second: 256.0 * 1024.0,
};

type Introductions = SignalingServerBuilder<FullMesh, FullMeshCallbacks, FullMeshState>;

fn builder(address: SocketAddr) -> Introductions {
    SignalingServer::full_mesh_builder(address)
}

pub fn introductions(address: SocketAddr, limits: RoomLimits) -> SignalingServer {
    let most = limits.rooms * limits.players * 2;
    let present = Arc::new(AtomicUsize::new(0));
    let (counted, came, left) = (present.clone(), present.clone(), present);
    builder(address)
        .on_connection_request(move |request| {
            let named = request.path.is_some_and(|room| room.len() <= LONGEST_ROOM);
            Ok(named && counted.load(Ordering::Relaxed) < most)
        })
        .on_peer_connected(move |_| {
            came.fetch_add(1, Ordering::Relaxed);
        })
        .on_peer_disconnected(move |_| {
            left.fetch_sub(1, Ordering::Relaxed);
        })
        .build()
}
