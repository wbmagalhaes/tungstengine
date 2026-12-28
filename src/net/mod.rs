mod account;
mod area;
#[cfg(test)]
mod area_tests;
mod bits;
#[cfg(feature = "online")]
mod code;
mod config;
mod connection;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod connection_tests;
mod delta;
#[cfg(feature = "online")]
mod direct;
mod foresight;
mod frame;
mod kind;
mod lan;
mod lobby;
#[cfg(test)]
mod lobby_tests;
#[cfg(feature = "online")]
mod online;
#[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
mod persist;
#[cfg(all(test, feature = "persist", not(target_arch = "wasm32")))]
mod persist_tests;
#[cfg(feature = "online")]
mod repeat;
mod room;
#[cfg(not(target_arch = "wasm32"))]
mod serve;
mod session;
#[cfg(not(target_arch = "wasm32"))]
mod socket;
mod sync;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
mod transport;
mod value;
#[cfg(target_arch = "wasm32")]
mod web_socket;
mod wire;
mod world;

pub mod prelude {
    pub use super::{Multiplayer, NetConfig, PlayerId, Route, Shared};
}

pub type PlayerId = u16;

pub use account::Account;
pub use area::Everywhere;
pub use bits::{BitReader, BitWriter, EntityIds, NetError, NetId};
pub use config::{NetConfig, Route};
pub use connection::{Connection, Failure};
pub use ecs_macros::Multiplayer;
pub use foresight::{Foresight, Predict};
pub use lobby::{ChatLine, Lobby, LobbyPhase, LobbyPlayer, LobbyRules};
#[cfg(feature = "online")]
pub use online::OnlineTransport;
#[cfg(all(feature = "online", target_arch = "wasm32"))]
pub use online::room_in_link;
pub use room::{Packet, Room};
pub use session::Shared;
#[cfg(not(target_arch = "wasm32"))]
pub use socket::{RoomLimits, RoomServer, SocketTransport};
pub use sync::{Multiplayer, Slots};
pub use transport::{Arrival, Conditions, LocalNet, LocalTransport, Transport};
pub use value::NetValue;
#[cfg(target_arch = "wasm32")]
pub use web_socket::SocketTransport;
pub use wire::Channel;
