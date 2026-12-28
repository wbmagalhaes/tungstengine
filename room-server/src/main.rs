use std::error::Error;
use std::net::SocketAddr;

use tungstengine::net::RoomServer;
use tungstengine_room_server::{PUBLIC, introductions};

fn address(name: &str) -> Result<SocketAddr, Box<dyn Error>> {
    let address = std::env::var(name).map_err(|_| format!("{name} is not set"))?;
    Ok(address.parse()?)
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn Error>> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,room_server=info"),
    )
    .init();
    let play = address("ROOMS_PLAY")?;
    let key = std::env::var("ROOMS_KEY").unwrap_or_default();
    let direct = address("ROOMS_DIRECT")?;
    let udp = std::env::var("ROOMS_UDP").is_ok_and(|on| on == "1");
    let rooms = match udp {
        true => RoomServer::with_udp(play, PUBLIC, &key, &format!("ws://{direct}"))?,
        false => RoomServer::with_key(play, PUBLIC, &key)?,
    };
    log::info!("rooms on {play}, introductions on {direct}, udp {udp}");
    introductions(direct, PUBLIC).serve().await?;
    drop(rooms);
    Ok(())
}
