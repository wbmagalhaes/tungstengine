use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use glam::Vec3;
use tungstengine::ecs::Transform;
use tungstengine::ecs::prelude::*;
use tungstengine::net::{
    Connection, OnlineTransport, RoomLimits, RoomServer, Shared, SocketTransport,
};
use tungstengine_room_server::{PUBLIC, introductions};

const KEY: &str = "secret";

struct Servers {
    play: RoomServer,
    relay: SocketAddr,
    direct: SocketAddr,
    _runtime: tokio::runtime::Runtime,
}

fn keyless() -> World {
    let mut world = World::new();
    world.insert_resource(tungstengine::net::NetConfig {
        player_key: None,
        ..Default::default()
    });
    world
}

impl Servers {
    fn start(limits: RoomLimits) -> Self {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut signaling = introductions(([127, 0, 0, 1], 0).into(), limits);
        let direct = signaling.bind().unwrap();
        runtime.spawn(signaling.serve());
        let play = RoomServer::with_key("127.0.0.1:0", limits, KEY).unwrap();
        Servers {
            relay: play.address(),
            play,
            direct,
            _runtime: runtime,
        }
    }

    fn join(&self, direct: bool) -> World {
        let mut world = keyless();
        world.sync::<Transform>(|_, _| {});
        let relay = format!("ws://{}/ABCDEF/1", self.relay);
        let mesh = format!("ws://{}/ABCDEF-1", self.direct);
        world.join(OnlineTransport::connect(
            &relay,
            direct.then_some(mesh.as_str()),
        ));
        world
    }
}

fn until(worlds: &mut [World], seconds: u64, ready: impl Fn(&[World]) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        for world in worlds.iter_mut() {
            world.resource_mut::<Time>().unwrap().advance(1.0 / 60.0);
            world.run();
        }
        if ready(worlds) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    false
}

fn guest(world: &World) -> Option<Vec3> {
    let mut all = world.query::<(&Shared, &Transform)>();
    all.find(|(_, s, _)| s.owner() != world.player_id())
        .map(|(_, _, t)| t.position)
}

fn avatar(world: &mut World, x: f32) -> Entity {
    let e = world.spawn_avatar();
    world.insert(e, Transform::from_pos(Vec3::X * x));
    e
}

#[test]
fn movement_goes_straight_between_players() {
    let servers = Servers::start(PUBLIC);
    let mut worlds = [servers.join(true), servers.join(true)];
    let mover = avatar(&mut worlds[0], 1.0);
    avatar(&mut worlds[1], 2.0);
    assert!(until(&mut worlds, 10, |w| w
        .iter()
        .all(|w| guest(w).is_some())));
    assert!(until(&mut worlds, 15, |w| w
        .iter()
        .all(|w| w.direct_players().len() == 1)));
    let mut x = 1.0;
    for _ in 0..60 {
        x += 0.1;
        worlds[0].get_mut::<Transform>(mover).unwrap().position.x = x;
        until(&mut worlds, 1, |_| true);
    }
    assert!(until(&mut worlds, 5, |w| guest(&w[1]).is_some_and(|p| (p
        .x
        - x)
        .abs()
        < 0.01)));
}

#[test]
fn a_player_without_direct_plays_with_the_others() {
    let servers = Servers::start(PUBLIC);
    let mut worlds = [servers.join(true), servers.join(true), servers.join(false)];
    let mover = avatar(&mut worlds[0], 1.0);
    assert!(until(&mut worlds, 15, |w| {
        w[0].direct_players().len() == 1 && w[2].players().len() == 3
    }));
    assert!(worlds[2].direct_players().is_empty());
    assert!(until(&mut worlds, 5, |w| w[1..]
        .iter()
        .all(|w| guest(w).is_some())));
    for i in 0..30 {
        worlds[0].get_mut::<Transform>(mover).unwrap().position.x = 1.0 + i as f32;
        until(&mut worlds, 1, |_| true);
        std::thread::sleep(Duration::from_millis(5));
    }
    let moving = guest(&worlds[2]).unwrap().x;
    assert!(moving > 10.0, "{moving}");
    assert!(until(&mut worlds, 5, |w| w[1..]
        .iter()
        .all(|w| guest(w).unwrap().x == 30.0)));
}

#[test]
fn movement_goes_by_udp_through_the_server_and_falls_back() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut signaling = introductions(([127, 0, 0, 1], 0).into(), PUBLIC);
    let lanes = format!("ws://{}", signaling.bind().unwrap());
    runtime.spawn(signaling.serve());
    let play = RoomServer::with_udp("127.0.0.1:0", PUBLIC, KEY, &lanes).unwrap();
    let relay = slow_road(Duration::from_millis(400), play.address());
    let mut worlds = [Some(lanes.as_str()), Some(&lanes), None].map(|lanes| {
        let mut world = keyless();
        world.sync::<Transform>(|_, _| {});
        let transport = OnlineTransport::connect(&format!("ws://{relay}/ABCDEF/1"), None);
        world.join(match lanes {
            Some(lanes) => transport.with_lanes(lanes),
            None => transport,
        });
        world
    });
    let mover = avatar(&mut worlds[0], 1.0);
    assert!(until(&mut worlds, 15, |w| {
        w[0].uses_udp() && w[1].uses_udp() && w[1..].iter().all(|w| guest(w).is_some())
    }));
    assert!(!worlds[2].uses_udp());
    assert!(worlds.iter().all(|w| w.direct_players().is_empty()));
    worlds[0].get_mut::<Transform>(mover).unwrap().position.x = 9.0;
    let start = Instant::now();
    let there = |w: &World| (guest(w).unwrap().x - 9.0).abs() < 0.01;
    assert!(until(&mut worlds, 3, |w| there(&w[1])));
    let fast = start.elapsed();
    assert!(until(&mut worlds, 5, |w| there(&w[2])));
    let slow = start.elapsed();
    assert!(fast < Duration::from_millis(300), "{fast:?}");
    assert!(slow > Duration::from_millis(400), "{slow:?}");
}

fn unsteady(world: &World) -> bool {
    world.connection() == Connection::Playing { unsteady: true }
}

#[test]
fn a_silent_link_is_unsteady_until_it_is_given_up() {
    let servers = Servers::start(PUBLIC);
    let mut worlds = [servers.join(true), servers.join(true)];
    let linked = |w: &[World]| w.iter().all(|w| w.direct_players().len() == 1);
    assert!(until(&mut worlds, 15, linked));
    assert!(!until(&mut worlds, 1, |w| unsteady(&w[0])));
    let [here, _] = &mut worlds;
    let here = std::slice::from_mut(here);
    assert!(until(here, 1, |w| unsteady(&w[0]) && w[0].uses_udp()));
    assert!(until(here, 3, |w| !unsteady(&w[0]) && !w[0].uses_udp()));
    assert!(until(&mut worlds, 5, |w| linked(w) && !unsteady(&w[0])));
}

fn stall_first(count: usize, onward: SocketAddr) -> SocketAddr {
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = door.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut stalled = Vec::new();
        for guest in door.incoming().flatten() {
            if stalled.len() < count {
                stalled.push(guest);
                continue;
            }
            let server = TcpStream::connect(onward).unwrap();
            for (mut from, mut to) in [
                (guest.try_clone().unwrap(), server.try_clone().unwrap()),
                (server, guest),
            ] {
                std::thread::spawn(move || std::io::copy(&mut from, &mut to));
            }
        }
    });
    address
}

#[test]
fn a_stuck_introduction_is_tried_again() {
    let mut servers = Servers::start(PUBLIC);
    servers.direct = stall_first(2, servers.direct);
    let mut worlds = [servers.join(true), servers.join(true)];
    assert!(!until(&mut worlds, 4, |w| !w[0]
        .direct_players()
        .is_empty()));
    assert_eq!(worlds[0].players().len(), 2);
    assert!(until(&mut worlds, 20, |w| w
        .iter()
        .all(|w| w.direct_players().len() == 1)));
}

#[test]
fn a_dedicated_server_sees_players_that_are_linked() {
    let servers = Servers::start(PUBLIC);
    let mut server = keyless();
    server.sync::<Transform>(|_, _| {});
    let url = format!("ws://{}/ABCDEF/1", servers.play.address());
    server.join(SocketTransport::serve(&url, KEY));
    let mut worlds = [servers.join(true), servers.join(true), server];
    let mover = avatar(&mut worlds[0], 1.0);
    assert!(until(&mut worlds, 15, |w| w[0].direct_players().len() == 1
        && w[2].is_leader()
        && guest(&w[2]).is_some()));
    for i in 0..30 {
        worlds[0].get_mut::<Transform>(mover).unwrap().position.x = 1.0 + i as f32;
        until(&mut worlds, 1, |_| true);
        std::thread::sleep(Duration::from_millis(5));
    }
    let moving = guest(&worlds[2]).unwrap().x;
    assert!(moving > 10.0, "{moving}");
}

fn slow_road(delay: Duration, onward: SocketAddr) -> SocketAddr {
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = door.local_addr().unwrap();
    std::thread::spawn(move || {
        for guest in door.incoming().flatten() {
            let server = TcpStream::connect(onward).unwrap();
            for (mut from, mut to) in [
                (guest.try_clone().unwrap(), server.try_clone().unwrap()),
                (server, guest),
            ] {
                let (late, due) = std::sync::mpsc::channel::<(Instant, Vec<u8>)>();
                std::thread::spawn(move || {
                    for (at, bytes) in due {
                        std::thread::sleep((at + delay).saturating_duration_since(Instant::now()));
                        if to.write_all(&bytes).is_err() {
                            return;
                        }
                    }
                });
                std::thread::spawn(move || {
                    let mut bytes = [0; 4096];
                    while let Ok(count @ 1..) = from.read(&mut bytes) {
                        if late
                            .send((Instant::now(), bytes[..count].to_vec()))
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        }
    });
    address
}

#[test]
fn a_stop_does_not_wait_for_the_room_server() {
    let mut servers = Servers::start(PUBLIC);
    servers.relay = slow_road(Duration::from_millis(100), servers.relay);
    let mut worlds = [servers.join(true), servers.join(true)];
    let mover = avatar(&mut worlds[0], 1.0);
    assert!(until(&mut worlds, 15, |w| guest(&w[1]).is_some()
        && w.iter().all(|w| w.direct_players().len() == 1)));
    let (mut x, mut furthest) = (1.0, 0.0f32);
    for i in 0..100 {
        if i < 50 {
            x += 8.0 / 60.0;
        }
        worlds[0].get_mut::<Transform>(mover).unwrap().position.x = x;
        until(&mut worlds, 1, |_| true);
        std::thread::sleep(Duration::from_millis(16));
        furthest = furthest.max(guest(&worlds[1]).unwrap().x);
    }
    assert!(furthest - x < 0.5, "{} past the end", furthest - x);
    assert!((guest(&worlds[1]).unwrap().x - x).abs() < 0.001);
}

#[test]
fn a_full_room_refuses_the_next_player() {
    let limits = RoomLimits {
        players: 1,
        ..PUBLIC
    };
    let servers = Servers::start(limits);
    let mut worlds = [servers.join(false), servers.join(false)];
    assert!(until(&mut worlds, 5, |w| w[0].is_online() != w[1].is_online()));
    assert!(!until(&mut worlds, 1, |w| w.iter().all(World::is_online)));
}

#[test]
fn flooding_the_room_closes_the_connection() {
    use tungstengine::net::{Channel, Transport};
    let servers = Servers::start(PUBLIC);
    let url = format!("ws://{}/ABCDEF/1", servers.play.address());
    let mut flood = SocketTransport::connect(&url);
    let start = Instant::now();
    while flood.is_open() && start.elapsed() < Duration::from_secs(10) {
        flood.send(Channel::Reliable, vec![7; 200_000]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!flood.is_open());
}
