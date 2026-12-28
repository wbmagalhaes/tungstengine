mod bits;
mod config;
mod foresight;
mod kind;
#[cfg(not(target_arch = "wasm32"))]
mod lan;
mod room;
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
mod wire;
mod world;

pub mod prelude {
    pub use super::{Multiplayer, NetConfig, PlayerId, Shared};
}

pub type PlayerId = u16;

pub use bits::{BitReader, BitWriter, EntityIds, NetError, NetId};
pub use config::NetConfig;
pub use ecs_macros::Multiplayer;
pub use foresight::{Foresight, Predict};
pub use room::{Packet, Room};
pub use session::Shared;
#[cfg(not(target_arch = "wasm32"))]
pub use socket::{RoomServer, SocketTransport};
pub use sync::{Multiplayer, Slots};
pub use transport::{Conditions, LocalNet, LocalTransport, Transport};
pub use value::NetValue;
pub use wire::Channel;
