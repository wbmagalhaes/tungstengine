use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::sync_tests::{player, until};
use super::{Connection, Failure, LobbyRules, NetConfig, RoomLimits, RoomServer, Shared};
use crate::ecs::{Entity, Resource, Transform, World};

#[derive(Resource, Default)]
struct Starts(u32);

struct Road {
    address: SocketAddr,
    blocked: Arc<AtomicBool>,
    streams: Arc<Mutex<Vec<TcpStream>>>,
}

impl Road {
    fn to(onward: SocketAddr) -> Self {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = door.local_addr().unwrap();
        let blocked = Arc::new(AtomicBool::new(false));
        let streams = Arc::new(Mutex::new(Vec::new()));
        let (closed, kept) = (blocked.clone(), streams.clone());
        std::thread::spawn(move || {
            for guest in door.incoming().flatten() {
                if closed.load(Ordering::Acquire) {
                    continue;
                }
                let server = TcpStream::connect(onward).unwrap();
                kept.lock().unwrap().push(guest.try_clone().unwrap());
                pour(guest.try_clone().unwrap(), server.try_clone().unwrap());
                pour(server, guest);
            }
        });
        Road {
            address,
            blocked,
            streams,
        }
    }

    fn block(&self, blocked: bool) {
        self.blocked.store(blocked, Ordering::Release);
        for stream in self.streams.lock().unwrap().drain(..) {
            stream.shutdown(Shutdown::Both).ok();
        }
    }
}

fn pour(mut from: TcpStream, mut to: TcpStream) {
    std::thread::spawn(move || {
        let mut bytes = [0; 4096];
        while let Ok(count @ 1..) = from.read(&mut bytes) {
            if to.write_all(&bytes[..count]).is_err() {
                return;
            }
        }
    });
}

fn guest(reconnect_for: f64) -> World {
    let mut w = player();
    w.insert_resource(NetConfig {
        player_key: None,
        reconnect_for,
        ..NetConfig::DEFAULT
    });
    w.insert_resource(Starts::default());
    w.add_lobby(LobbyRules::default());
    w.on_match_started(|w| w.resource_mut::<Starts>().unwrap().0 += 1);
    let e = w.spawn_avatar();
    w.insert(e, Transform::default());
    w
}

fn avatars(world: &World) -> Vec<(u16, Entity, f32)> {
    let all = world.query::<(&Shared, &Transform)>();
    let mut all: Vec<_> = all.map(|(e, s, t)| (s.owner(), e, t.position.x)).collect();
    all.sort_by_key(|(owner, ..)| *owner);
    all
}

fn go(world: &mut World, x: f32) {
    let me = world.player_id();
    let mine = avatars(world).into_iter().find(|(owner, ..)| *owner == me);
    world
        .get_mut::<Transform>(mine.unwrap().1)
        .unwrap()
        .position
        .x = x;
}

const PLAYING: Connection = Connection::Playing { unsteady: false };

fn is_reconnecting(world: &World) -> bool {
    matches!(world.connection(), Connection::Reconnecting { .. })
}

#[test]
fn a_lost_player_comes_back_as_the_same_one() {
    let rooms = RoomServer::start("127.0.0.1:0").unwrap();
    let road = Road::to(rooms.address());
    let mut worlds = [guest(20.0), guest(20.0)];
    assert_eq!(worlds[0].connection(), Connection::Offline);
    worlds[0].join_url(&format!("ws://{}/lan", rooms.address()));
    assert_eq!(worlds[0].connection(), Connection::Connecting);
    assert!(until(&mut worlds, |w| w[0].connection() == Connection::Lobby));
    worlds[1].join_url(&format!("ws://{}/lan", road.address));
    assert!(until(&mut worlds, |w| avatars(&w[0]).len() == 2
        && avatars(&w[1]).len() == 2));
    worlds.iter_mut().for_each(|w| w.set_ready(true));
    assert!(until(&mut worlds, |w| w
        .iter()
        .all(|w| w.connection() == PLAYING)));
    let me = worlds[1].player_id();

    for round in 1..3 {
        let x = round as f32 * 10.0;
        road.block(true);
        assert!(until(&mut worlds, |w| is_reconnecting(&w[1])));
        assert_eq!(avatars(&worlds[1]).len(), 2);
        assert!(until(&mut worlds, |w| avatars(&w[0]).len() == 1));
        go(&mut worlds[0], x);
        go(&mut worlds[1], x + 1.0);
        road.block(false);
        assert!(until(&mut worlds, |w| w[1].connection() == PLAYING));
        assert_eq!(worlds[1].player_id(), me);
        let there = |w: &World| {
            let seen: Vec<_> = avatars(w).into_iter().map(|(o, _, x)| (o, x)).collect();
            seen == [(1, x), (2, x + 1.0)]
        };
        assert!(until(&mut worlds, |w| w.iter().all(there)));
        go(&mut worlds[1], x + 1.5);
        let moved = |w: &World| avatars(w)[1].2 == x + 1.5;
        assert!(until(&mut worlds, |w| w.iter().all(moved)));
    }
    assert!(
        worlds
            .iter()
            .all(|w| w.resource::<Starts>().unwrap().0 == 1)
    );
}

#[test]
fn a_connection_that_is_only_quiet_is_replaced_without_a_ghost() {
    let rooms = RoomServer::start("127.0.0.1:0").unwrap();
    let road = Road::to(rooms.address());
    let mut worlds = [guest(20.0), guest(20.0)];
    worlds[0].join_url(&format!("ws://{}/lan", rooms.address()));
    assert!(until(&mut worlds, |w| w[0].is_online()));
    worlds[1].join_url(&format!("ws://{}/lan", road.address));
    assert!(until(&mut worlds, |w| avatars(&w[0]).len() == 2));
    let guests = std::mem::take(&mut *road.streams.lock().unwrap());
    for stream in &guests {
        stream.shutdown(Shutdown::Write).ok();
    }
    assert!(until(&mut worlds, |w| is_reconnecting(&w[1])));
    assert!(until(&mut worlds, |w| w[1].connection() == Connection::Lobby));
    assert!(until(&mut worlds, |w| {
        w.iter()
            .all(|w| avatars(w).len() == 2 && w.players().len() == 2)
    }));
}

#[test]
fn a_room_server_that_restarts_loses_nothing() {
    let rooms = RoomServer::start("127.0.0.1:0").unwrap();
    let address = rooms.address();
    let road = Road::to(address);
    let mut worlds = [guest(20.0), guest(20.0)];
    let crates = |w: &World| {
        let all = w.query::<(&Shared, &Transform)>();
        let mut all: Vec<_> = all
            .filter(|(_, s, _)| !s.avatar)
            .map(|(.., t)| t.position.x)
            .collect();
        all.sort_by(f32::total_cmp);
        all
    };
    worlds[0].join_url(&format!("ws://{}/lan", road.address));
    assert!(until(&mut worlds, |w| w[0].is_online()));
    worlds[1].join_url(&format!("ws://{address}/lan"));
    assert!(until(&mut worlds, |w| w[1].is_online()));
    for (world, x) in worlds.iter_mut().zip([100.0, 200.0]) {
        let e = world.spawn_shared();
        world.insert(e, Transform::from_pos(glam::Vec3::X * x));
    }
    let whole = [100.0, 200.0];
    assert!(until(&mut worlds, |w| w.iter().all(|w| crates(w) == whole)));
    road.block(true);
    drop(rooms);
    assert!(until(&mut worlds, |w| w.iter().all(is_reconnecting)));
    let _rooms = RoomServer::start(address).unwrap();
    assert!(until(&mut worlds, |w| w[1].connection() == Connection::Lobby));
    assert_eq!(crates(&worlds[1]), whole);
    road.block(false);
    assert!(until(&mut worlds, |w| w[0].connection() == Connection::Lobby));
    let settled = |w: &World| crates(w) == whole && avatars(w).len() == 4;
    assert!(until(&mut worlds, |w| w.iter().all(settled)));
}

#[test]
fn giving_up_and_refusals_say_why() {
    let limits = RoomLimits {
        players: 1,
        rooms: 1,
        ..Default::default()
    };
    let rooms = RoomServer::with_limits("127.0.0.1:0", limits).unwrap();
    let road = Road::to(rooms.address());
    let mut worlds = [guest(0.5), guest(0.5)];
    worlds[0].join_url(&format!("ws://{}/lan", road.address));
    assert!(until(&mut worlds, |w| w[0].is_online()));
    let failed = |w: &World| match w.connection() {
        Connection::Failed(failure) => Some(failure),
        _ => None,
    };
    for (room, why) in [("lan", Failure::RoomFull), ("other", Failure::ServerFull)] {
        worlds[1].join_url(&format!("ws://{}/{room}", rooms.address()));
        assert!(until(&mut worlds, |w| failed(&w[1]) == Some(why)), "{why}");
    }
    worlds[1].sync::<super::sync_tests::Extra>(|_, _| {});
    worlds[1].join_url(&format!("ws://{}/lan", rooms.address()));
    assert!(until(&mut worlds, |w| failed(&w[1])
        == Some(Failure::WrongVersion)));
    let nobody = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    worlds[1].join_url(&format!("ws://{nobody}/lan"));
    assert!(until(&mut worlds, |w| failed(&w[1]) == Some(Failure::Unreachable)));
    road.block(true);
    assert!(until(&mut worlds, |w| failed(&w[0]) == Some(Failure::Lost)));
    assert!(!worlds[0].is_online());
    worlds[0].leave_room();
    assert_eq!(worlds[0].connection(), Connection::Offline);
}
