use glam::{Vec2, Vec3};

use super::session::Net;
use super::{
    BitReader, BitWriter, Conditions, Connection, EntityIds, Failure, LocalNet, Multiplayer,
    NetConfig, Shared,
};
use crate::ecs::{Component, Entity, Parent, Puppet, Resource, Time, Transform, World, set_parent};
use crate::num::BigNumber;
use crate::physics::d2::{Body2D, Collider2D, Physics2D};

const FRAME: f32 = 1.0 / 60.0;

pub(super) const ROUGH: Conditions = Conditions {
    latency: 0.08,
    jitter: 0.06,
    loss: 0.25,
};

pub(super) const USUAL: Conditions = Conditions {
    latency: 0.08,
    jitter: 0.03,
    loss: 0.03,
};

#[derive(Component, Multiplayer, Debug, PartialEq, Clone)]
struct Ship {
    #[net(smooth)]
    pos: Vec2,
    hp: i32,
    target: Option<Entity>,
    #[net(skip)]
    blink: u32,
}

#[derive(Component, Multiplayer, Debug, PartialEq)]
struct Burning(u8);

#[derive(Component)]
struct Dressed;

#[derive(Resource, Multiplayer, Debug, PartialEq)]
struct Bank {
    gold: BigNumber,
}

#[derive(Multiplayer)]
struct Hit {
    target: Entity,
    damage: i32,
}

#[derive(Resource, Default)]
struct Heard(Vec<(Entity, i32, u16)>);

#[derive(Resource, Default)]
struct Joined(u32);

#[derive(Component, Multiplayer)]
pub(super) struct Extra(u8);

fn ship(x: f32) -> Ship {
    Ship {
        pos: Vec2::new(x, 0.0),
        hp: 10,
        target: None,
        blink: 0,
    }
}

pub(super) fn player() -> World {
    let mut w = World::new();
    w.insert_resource(NetConfig {
        player_key: None,
        ..NetConfig::DEFAULT
    });
    w.insert_resource(Heard::default());
    w.insert_resource(Joined::default());
    w.insert_resource(Bank {
        gold: BigNumber::ZERO,
    });
    w.sync::<Ship>(|world, e| {
        assert!(world.get::<Ship>(e).is_some());
        world.insert(e, Dressed);
    });
    w.sync::<Burning>(|_, _| {});
    w.sync::<Transform>(|_, _| {});
    w.sync_resource::<Bank>();
    w.on_message::<Hit>(|world, hit, from| {
        if let Ok(heard) = world.resource_mut::<Heard>() {
            heard.0.push((hit.target, hit.damage, from));
        }
    });
    w.on_joined(|world| {
        if let Ok(joined) = world.resource_mut::<Joined>() {
            joined.0 += 1;
        }
    });
    w
}

pub(super) struct Party {
    pub(super) net: LocalNet,
    pub(super) worlds: Vec<World>,
}

impl Party {
    pub(super) fn new(conditions: Conditions, seed: u32, count: usize) -> Self {
        let mut party = Party {
            net: LocalNet::new(conditions, seed),
            worlds: Vec::new(),
        };
        for _ in 0..count {
            party.add(player());
        }
        party
    }

    pub(super) fn connect(&self) -> super::LocalTransport {
        self.net.connect()
    }

    pub(super) fn add(&mut self, mut world: World) -> usize {
        world.join(self.net.connect());
        self.worlds.push(world);
        self.run(2.0);
        self.worlds.len() - 1
    }

    pub(super) fn add_server(&mut self, mut world: World) -> usize {
        world.join(self.net.connect_server());
        self.worlds.push(world);
        self.run(2.0);
        self.worlds.len() - 1
    }

    pub(super) fn frame(&mut self) {
        self.net.advance(FRAME as f64);
        for world in &mut self.worlds {
            world.resource_mut::<Time>().unwrap().advance(FRAME);
            world.run();
        }
    }

    pub(super) fn run(&mut self, secs: f32) {
        for _ in 0..(secs / FRAME).round() as u32 {
            self.frame();
        }
    }

    fn ships(&self, i: usize) -> Vec<(Entity, &Ship)> {
        self.worlds[i].query::<(&Ship,)>().collect()
    }

    fn ship(&self, i: usize) -> (Entity, Ship) {
        let ships = self.ships(i);
        assert_eq!(ships.len(), 1, "player {i}");
        (ships[0].0, ships[0].1.clone())
    }

    fn launch(&mut self, i: usize, ship: Ship) -> Entity {
        let e = self.worlds[i].spawn_shared();
        self.worlds[i].insert(e, ship);
        e
    }
}

fn gold(w: &World) -> f64 {
    w.resource::<Bank>().unwrap().gold.as_f64()
}

fn leaders(party: &Party) -> usize {
    party.worlds.iter().filter(|w| w.is_leader()).count()
}

#[test]
fn a_shared_entity_appears_dressed_for_everyone() {
    let mut party = Party::new(ROUGH, 3, 3);
    let mine = party.launch(0, ship(4.0));
    party.run(2.0);
    for i in 1..3 {
        let (e, seen) = party.ship(i);
        assert_eq!(seen, ship(4.0));
        let w = &party.worlds[i];
        assert!(w.has::<Dressed>(e) && w.has::<Puppet>(e) && !w.is_mine(e));
        assert_eq!(w.get::<Shared>(e).unwrap().owner(), 1);
    }
    assert!(party.worlds[0].is_mine(mine));
    assert!(!party.worlds[0].has::<Puppet>(mine));
}

#[test]
fn changes_arrive_in_spite_of_loss_and_delay() {
    for seed in 1..12 {
        let mut party = Party::new(ROUGH, seed, 3);
        let mine = party.launch(1, ship(0.0));
        for step in 0..90 {
            let ship = party.worlds[1].get_mut::<Ship>(mine).unwrap();
            ship.pos.x += 0.5;
            ship.hp = step;
            ship.blink += 1;
            party.frame();
        }
        party.run(3.0);
        for i in [0, 2] {
            let seen = party.ship(i).1;
            assert_eq!((seen.pos.x, seen.hp, seen.blink), (45.0, 89, 0), "{seed}");
        }
    }
}

#[test]
fn movement_is_smooth_and_never_goes_back() {
    let mut party = Party::new(USUAL, 5, 2);
    let mine = party.launch(0, ship(0.0));
    party.run(2.0);
    let mut last = 0.0;
    let mut longest = 0.0f32;
    for _ in 0..240 {
        party.worlds[0].get_mut::<Ship>(mine).unwrap().pos.x += 1.0;
        party.frame();
        let x = party.ship(1).1.pos.x;
        assert!(x >= last, "{x} after {last}");
        longest = longest.max(x - last);
        last = x;
    }
    assert!(last > 200.0, "{last}");
    assert!(longest < 12.0, "{longest}");
}

#[test]
fn starting_to_move_after_a_rest_does_not_jump() {
    let mut party = Party::new(Conditions::default(), 1, 2);
    let mine = party.launch(0, ship(0.0));
    party.run(3.0);
    let mut last = 0.0;
    for _ in 0..60 {
        party.worlds[0].get_mut::<Ship>(mine).unwrap().pos.x += 1.0;
        party.frame();
        let x = party.ship(1).1.pos.x;
        assert!((0.0..3.0).contains(&(x - last)), "{x} after {last}");
        last = x;
    }
    assert!(last > 40.0);
}

#[test]
fn late_players_get_the_whole_room() {
    let mut party = Party::new(ROUGH, 7, 2);
    let target = party.launch(0, ship(1.0));
    party.launch(
        0,
        Ship {
            target: Some(target),
            ..ship(2.0)
        },
    );
    party.worlds[0].resource_mut::<Bank>().unwrap().gold = BigNumber::from_f64(1e30);
    party.run(2.0);
    party.worlds[0].get_mut::<Ship>(target).unwrap().hp = 3;
    party.run(1.0);

    let late = party.add(player());
    party.run(1.0);
    let ships = party.ships(late);
    assert_eq!(ships.len(), 2);
    let (hunted, _) = *ships.iter().find(|(_, s)| s.hp == 3).unwrap();
    let (_, hunter) = ships.iter().find(|(_, s)| s.hp == 10).unwrap();
    assert_eq!(hunter.target, Some(hunted));
    let w = &party.worlds[late];
    assert_eq!(gold(w), 1e30);
    assert_eq!((w.player_id(), w.players().len()), (3, 3));
    assert_eq!(w.resource::<Joined>().unwrap().0, 1);
}

#[test]
fn components_and_entities_go_away_together() {
    let mut party = Party::new(ROUGH, 9, 3);
    let mine = party.launch(0, ship(1.0));
    party.worlds[0].insert(mine, Burning(2));
    party.run(2.0);
    let (seen, _) = party.ship(2);
    assert_eq!(party.worlds[2].get::<Burning>(seen), Some(&Burning(2)));

    party.worlds[0].remove::<Burning>(mine);
    party.run(2.0);
    assert!(!party.worlds[2].has::<Burning>(seen));

    party.worlds[2].despawn(seen);
    party.run(2.0);
    for i in 0..3 {
        assert!(party.ships(i).is_empty(), "player {i}");
    }
    assert!(!party.worlds[0].is_alive(mine));
}

#[test]
fn taking_moves_the_authority() {
    let mut party = Party::new(ROUGH, 11, 3);
    let first = party.launch(0, ship(1.0));
    party.run(2.0);
    let (second, _) = party.ship(1);
    party.worlds[1].take(second);
    party.worlds[1].get_mut::<Ship>(second).unwrap().hp = 77;
    party.run(2.0);
    assert!(party.worlds[1].is_mine(second) && !party.worlds[0].is_mine(first));
    assert!(party.worlds[0].has::<Puppet>(first));
    for i in 0..3 {
        assert_eq!(party.ship(i).1.hp, 77, "player {i}");
    }
    party.worlds[0].get_mut::<Ship>(first).unwrap().hp = 5;
    party.run(1.0);
    assert_eq!(party.ship(2).1.hp, 77);
}

#[test]
fn players_taking_at_once_agree_in_the_end() {
    for seed in 1..40 {
        let mut party = Party::new(ROUGH, seed, 3);
        let e = party.launch(0, ship(0.0));
        party.run(2.0);
        for round in 0..4 {
            for i in 0..3 {
                let (e, _) = party.ship(i);
                party.worlds[i].take(e);
                let ship = party.worlds[i].get_mut::<Ship>(e).unwrap();
                ship.hp = (round * 10 + i) as i32;
                ship.pos.x = ship.hp as f32;
                for _ in 0..seed % 5 {
                    party.frame();
                }
            }
        }
        party.run(4.0);
        assert!(party.worlds[0].is_alive(e));
        let owners = (0..3).filter(|&i| {
            let (e, _) = party.ship(i);
            party.worlds[i].is_mine(e)
        });
        assert_eq!(owners.count(), 1, "seed {seed}");
        let agreed = party.ship(0).1;
        for i in 1..3 {
            assert_eq!(party.ship(i).1, agreed, "seed {seed} player {i}");
        }
    }
}

#[test]
fn the_leader_leaving_loses_and_duplicates_nothing() {
    for seed in 1..10 {
        let mut party = Party::new(ROUGH, seed, 3);
        for x in 0..5 {
            party.launch(0, ship(x as f32));
        }
        let avatar = party.worlds[0].spawn_avatar();
        party.worlds[0].insert(avatar, ship(99.0));
        party.launch(2, ship(50.0));
        party.worlds[0].resource_mut::<Bank>().unwrap().gold = BigNumber::from_f64(70.0);
        party.run(2.0);
        assert_eq!(party.ships(1).len(), 7);

        party.worlds.remove(0);
        party.run(2.0);
        assert_eq!(leaders(&party), 1);
        assert!(party.worlds[0].is_leader());
        for i in 0..2 {
            let mut at: Vec<f32> = party.ships(i).iter().map(|(_, s)| s.pos.x).collect();
            at.sort_by(f32::total_cmp);
            assert_eq!(at, [0.0, 1.0, 2.0, 3.0, 4.0, 50.0]);
            assert_eq!(gold(&party.worlds[i]), 70.0);
            assert_eq!(party.worlds[i].players(), [2, 3]);
        }

        let ships = party.ships(0);
        let inherited = ships.iter().find(|(_, s)| s.pos.x == 0.0);
        let e = inherited.unwrap().0;
        assert!(party.worlds[0].is_mine(e));
        party.worlds[0].get_mut::<Ship>(e).unwrap().hp = -1;
        party.worlds[0].resource_mut::<Bank>().unwrap().gold = BigNumber::from_f64(71.0);
        party.run(2.0);
        assert_eq!(gold(&party.worlds[1]), 71.0);
        let hurt = party.ships(1).iter().filter(|(_, s)| s.hp == -1).count();
        assert_eq!(hurt, 1);
    }
}

#[test]
fn messages_reach_who_they_should() {
    let mut party = Party::new(ROUGH, 13, 3);
    let target = party.launch(0, ship(0.0));
    let hit = |target, damage| Hit { target, damage };
    party.worlds[0].send(hit(target, 1));
    party.worlds[0].send_to_leader(hit(target, 2));
    party.worlds[0].send_to(3, hit(target, 3));
    party.run(2.0);
    let there = party.ship(1).0;
    party.worlds[1].send_to_leader(hit(there, 4));
    party.worlds[1].despawn(there);
    party.run(2.0);
    let heard = |i: usize| party.worlds[i].resource::<Heard>().unwrap().0.clone();
    assert_eq!(heard(0), [(target, 1, 1), (target, 2, 1), (target, 4, 2)]);
    assert_eq!(heard(1), [(there, 1, 1)]);
    let damage: Vec<i32> = heard(2).iter().map(|h| h.1).collect();
    assert_eq!(damage, [1, 3]);
}

#[test]
fn the_same_code_works_alone() {
    let mut w = player();
    let e = w.spawn_shared();
    w.insert(e, ship(1.0));
    assert!(w.is_leader() && w.is_mine(e) && !w.is_online());
    w.take(e);
    w.send(Hit {
        target: e,
        damage: 6,
    });
    w.send_to_leader(Hit {
        target: e,
        damage: 7,
    });
    w.run();
    assert_eq!(w.resource::<Heard>().unwrap().0, [(e, 6, 0), (e, 7, 0)]);
}

#[test]
fn a_solo_game_opens_up_and_a_guest_brings_nothing() {
    let mut party = Party::new(Conditions::default(), 1, 0);
    for x in [1.0, 2.0] {
        let mut world = player();
        let e = world.spawn_shared();
        world.insert(e, ship(x));
        party.add(world);
    }
    party.run(1.0);
    for i in 0..2 {
        assert_eq!(party.ship(i).1.pos.x, 1.0);
    }
}

#[test]
fn leaving_keeps_only_what_is_mine() {
    let mut party = Party::new(Conditions::default(), 1, 2);
    party.launch(0, ship(1.0));
    let mine = party.launch(1, ship(2.0));
    party.run(1.0);
    party.net.disconnect(2);
    party.run(1.0);
    let w = &party.worlds[1];
    assert!(!w.is_online() && w.is_leader() && w.is_mine(mine));
    assert_eq!(party.ship(1).0, mine);
    assert_eq!(party.ships(0).len(), 2);

    let again = party.net.connect();
    party.worlds[1].join(again);
    party.run(1.0);
    assert_eq!(party.ships(1).len(), 2);
}

#[test]
fn parents_follow_across_players() {
    let mut party = Party::new(ROUGH, 17, 2);
    let (a, b) = (party.launch(0, ship(1.0)), party.launch(0, ship(2.0)));
    set_parent(&mut party.worlds[0], b, a);
    party.run(2.0);
    let find = |party: &Party, x: f32| {
        let ships = party.ships(1);
        ships.iter().find(|(_, s)| s.pos.x == x).unwrap().0
    };
    let (there_a, there_b) = (find(&party, 1.0), find(&party, 2.0));
    let parent = party.worlds[1].get::<Parent>(there_b).map(|p| p.0);
    assert_eq!(parent, Some(there_a));
    party.worlds[0].despawn(a);
    party.run(2.0);
    assert!(party.ships(1).is_empty());
}

#[test]
fn only_the_owner_simulates_a_body() {
    let mut party = Party::new(Conditions::default(), 1, 2);
    for world in &mut party.worlds {
        world.insert_resource(Physics2D::with_gravity(Vec2::Y * 10.0));
        world.add_physics2d();
    }
    let ball = |world: &mut World, e: Entity| {
        world.insert(e, Collider2D::rect(Vec2::ONE));
        world.insert(e, Body2D::default());
    };
    let mine = party.worlds[0].spawn_shared();
    party.worlds[0].insert(mine, Transform::from_pos(Vec3::ZERO));
    ball(&mut party.worlds[0], mine);
    party.run(0.5);
    let (there, _) = party.worlds[1].query::<(&Transform,)>().next().unwrap();
    ball(&mut party.worlds[1], there);
    party.run(1.0);
    let y = |w: &World, e: Entity| w.get::<Transform>(e).unwrap().position.y;
    let (here_y, there_y) = (y(&party.worlds[0], mine), y(&party.worlds[1], there));
    let speed = party.worlds[0].get::<Body2D>(mine).unwrap().velocity.y;
    let behind = here_y - there_y;
    assert!(behind > 0.0 && behind < speed * 0.25, "{here_y} {there_y}");
    let still = party.worlds[1].get::<Body2D>(there).unwrap().velocity;
    assert_eq!(still, Vec2::ZERO);

    party.worlds[1].take(there);
    party.run(0.5);
    assert!(party.worlds[1].get::<Body2D>(there).unwrap().velocity.y > 1.0);
}

pub(super) fn until(worlds: &mut [World], ready: impl Fn(&[World]) -> bool) -> bool {
    for _ in 0..600 {
        for world in worlds.iter_mut() {
            world.resource_mut::<Time>().unwrap().advance(FRAME);
            world.run();
        }
        if ready(worlds) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

fn ship_seen(world: &World) -> Option<f32> {
    let mut ships = world.query::<(&Ship,)>();
    ships.next().map(|(_, s)| s.pos.x)
}

#[test]
fn two_players_meet_over_a_real_socket() {
    let mut worlds = [player(), player()];
    worlds[0].host_lan(0).unwrap();
    let port = worlds[0].lan_port().unwrap();
    assert!(until(&mut worlds, |w| w[0].is_online()));
    worlds[1].simulate_network(USUAL);
    worlds[1].join_lan("127.0.0.1", port);
    assert_eq!(worlds[1].connection(), Connection::Connecting);
    let e = worlds[0].spawn_shared();
    worlds[0].insert(e, ship(3.0));
    assert!(until(&mut worlds, |w| ship_seen(&w[1]) == Some(3.0)));
    worlds[0].get_mut::<Ship>(e).unwrap().pos.x = 8.0;
    assert!(until(&mut worlds, |w| ship_seen(&w[1]) == Some(8.0)));
    assert_eq!((worlds[1].player_id(), worlds[1].is_leader()), (2, false));

    worlds[0].leave_room();
    let closed = Connection::Failed(Failure::Closed);
    assert!(until(&mut worlds, |w| w[1].connection() == closed));
    assert_eq!(ship_seen(&worlds[1]), None);
}

#[test]
fn a_late_server_leads_and_is_not_a_player() {
    let mut party = Party::new(USUAL, 6, 2);
    let e = party.launch(0, ship(3.0));
    party.run(1.0);
    let server = party.add_server(player());
    assert_eq!(leaders(&party), 1);
    assert!(party.worlds[server].is_leader() && party.worlds[server].is_server());
    for world in &party.worlds {
        assert_eq!(world.players(), [1, 2]);
        assert!(world.has_server());
    }
    assert!(!party.worlds[0].is_mine(e));
    let (held, _) = party.ship(server);
    party.worlds[server].get_mut::<Ship>(held).unwrap().hp = 4;
    party.worlds[server].resource_mut::<Bank>().unwrap().gold = BigNumber::from(9.0);
    party.run(1.0);
    for i in 0..3 {
        assert_eq!((party.ship(i).1.hp, gold(&party.worlds[i])), (4, 9.0));
    }
}

#[test]
fn a_restarted_server_gets_its_world_back() {
    let mut party = Party::new(USUAL, 7, 0);
    let mut first = player();
    let e = first.spawn_shared();
    first.insert(e, ship(1.0));
    let server = party.add_server(first);
    party.add(player());
    party.add(player());
    party.worlds[server].get_mut::<Ship>(e).unwrap().hp = 2;
    party.run(1.0);
    party.worlds.remove(server);
    party.run(1.0);
    assert_eq!(leaders(&party), 1);
    assert!(!party.worlds[0].has_server());
    let mut again = player();
    let e = again.spawn_shared();
    again.insert(e, ship(1.0));
    let server = party.add_server(again);
    assert!(party.worlds[server].is_leader());
    let (e, ship) = party.ship(server);
    assert_eq!((ship.hp, party.worlds[server].is_mine(e)), (2, true));
    party.worlds.remove(1);
    party.run(1.0);
    party.worlds.remove(0);
    party.run(1.0);
    assert!(party.worlds[0].players().is_empty());
    party.add(player());
    assert_eq!(party.ship(1).1.hp, 2);
}

#[test]
fn only_the_right_key_opens_a_server_seat() {
    let limits = super::RoomLimits {
        players: 1,
        ..Default::default()
    };
    let rooms = super::RoomServer::with_key("127.0.0.1:0", limits, "secret").unwrap();
    let mut worlds = [player(), player(), player()];
    let version = worlds[0].version_tag();
    let url = format!("ws://{}/lan/{version}", rooms.address());
    worlds[0].join_url(&format!("ws://{}/lan", rooms.address()));
    assert!(until(&mut worlds, |w| w[0].is_online()));
    worlds[1].join(super::SocketTransport::serve(&url, "guess"));
    assert!(until(&mut worlds, |w| !w[1].is_joining()));
    assert!(!worlds[1].is_online() && worlds[0].is_leader());
    worlds[1].join(super::SocketTransport::serve(&url, "secret"));
    assert!(until(&mut worlds, |w| w[1].is_server() && !w[0].is_leader()));
    worlds[2].join(super::SocketTransport::serve(&url, "secret"));
    assert!(until(&mut worlds, |w| w[2].is_leader() && !w[1].is_online()));
    assert!(worlds[0].has_server());
    let other = url.replace("/1-", "/2-");
    worlds[1].join(super::SocketTransport::connect(&other));
    assert!(until(&mut worlds, |w| !w[1].is_joining()));
    assert!(!worlds[1].is_online());
}

#[test]
fn a_different_build_is_refused() {
    let mut other = World::new();
    other.insert_resource(NetConfig {
        player_key: None,
        ..NetConfig::DEFAULT
    });
    other.sync::<Burning>(|_, _| {});
    let mut worlds = [player(), other];
    assert_ne!(worlds[0].net_version(), worlds[1].net_version());
    worlds[0].host_lan(0).unwrap();
    let port = worlds[0].lan_port().unwrap();
    assert!(until(&mut worlds, |w| w[0].is_online()));
    worlds[1].join_lan("127.0.0.1", port);
    assert!(until(&mut worlds, |w| !w[1].is_joining()));
    assert!(!worlds[1].is_online() && worlds[0].is_online());
}

#[derive(Debug)]
struct Quality {
    lag: f32,
    unevenness: f32,
    longest_stop: f32,
}

const UNPREDICTED: NetConfig = NetConfig {
    max_prediction: 0.0,
    ..NetConfig::DEFAULT
};

fn watch_a_runner(fps: f32, conditions: Conditions, config: NetConfig) -> Quality {
    const SPEED: f32 = 8.0;
    let mut worlds = [player(), player()];
    let net = LocalNet::new(conditions, 4);
    let frame = 1.0 / fps;
    for world in &mut worlds {
        world.insert_resource(Physics2D::with_gravity(Vec2::ZERO));
        world.add_physics2d();
        world.insert_resource(config);
        world.join(net.connect());
    }
    let step = |worlds: &mut [World; 2]| {
        net.advance(frame as f64);
        for world in worlds.iter_mut() {
            world.resource_mut::<Time>().unwrap().advance(frame);
            world.run();
        }
    };
    (0..fps as u32).for_each(|_| step(&mut worlds));
    let e = worlds[0].spawn_shared();
    worlds[0].insert(e, Transform::default());
    worlds[0].insert(e, Collider2D::circle(0.5));
    let mut body = Body2D::default();
    body.velocity.x = SPEED;
    worlds[0].insert(e, body);
    (0..(fps * 3.0) as u32).for_each(|_| step(&mut worlds));

    let seen = |w: &World| {
        let mut all = w.query::<(&Transform,)>();
        all.next().map_or(0.0, |(_, t)| t.position.x)
    };
    let mut last = seen(&worlds[1]);
    let (mut lag, mut uneven, mut stop, mut longest) = (0.0, 0.0, 0.0, 0.0f32);
    let frames = (fps * 20.0) as u32;
    for _ in 0..frames {
        step(&mut worlds);
        let (real, x) = (seen(&worlds[0]), seen(&worlds[1]));
        assert!(x >= last - 1e-3, "{x} after {last}");
        let speed = (x - last) / frame / SPEED;
        lag += (real - x) / SPEED;
        uneven += (speed - 1.0).abs();
        stop = if speed < 0.1 { stop + frame } else { 0.0 };
        longest = longest.max(stop);
        last = x;
    }
    Quality {
        lag: lag / frames as f32,
        unevenness: uneven / frames as f32,
        longest_stop: longest,
    }
}

#[test]
fn remote_movement_looks_good() {
    let usual = Conditions {
        latency: 0.05,
        jitter: 0.0125,
        loss: 0.025,
    };
    for fps in [60.0, 144.0] {
        for (conditions, most_lag) in [(Conditions::default(), 0.09), (usual, 0.21)] {
            let q = watch_a_runner(fps, conditions, NetConfig::default());
            assert!(q.lag.abs() < 0.03, "predicted {q:?}");
            assert!(q.unevenness < 0.05, "predicted {q:?}");
            let q = watch_a_runner(fps, conditions, UNPREDICTED);
            assert!(q.lag < most_lag, "{q:?}");
            assert!(q.unevenness < 0.05, "{q:?}");
            assert!(q.longest_stop < 0.04, "{q:?}");
        }
    }
}

#[test]
fn each_game_chooses_its_timing() {
    let lag = |sends_per_second, buffered_sends| {
        let config = NetConfig {
            sends_per_second,
            buffered_sends,
            ..UNPREDICTED
        };
        watch_a_runner(60.0, Conditions::default(), config).lag
    };
    let (quick, buffered, slow) = (lag(60.0, 1.0), lag(60.0, 6.0), lag(20.0, 2.0));
    assert!((buffered - quick - 5.0 / 60.0).abs() < 0.01);
    assert!(slow > quick + 0.05);
}

#[test]
fn different_timings_do_not_mix() {
    let version = |config: NetConfig| {
        let mut world = player();
        world.insert_resource(config);
        world.net_version()
    };
    let usual = NetConfig::default();
    let slower = NetConfig {
        sends_per_second: 20.0,
        ..usual
    };
    let coarser = NetConfig {
        clock_precision: 0.001,
        ..usual
    };
    let calmer = NetConfig {
        buffered_sends: 5.0,
        ..usual
    };
    assert_ne!(version(usual), version(slower));
    assert_ne!(version(usual), version(coarser));
    assert_eq!(version(usual), version(calmer));
}

struct Watched {
    worlds: [World; 2],
    net: LocalNet,
    frame: f32,
    body: Entity,
}

impl Watched {
    fn new(fps: f32, gravity: Vec2) -> Self {
        Watched::seeded(fps, gravity, 4)
    }

    fn seeded(fps: f32, gravity: Vec2, seed: u32) -> Self {
        let conditions = Conditions {
            latency: 0.05,
            jitter: 0.0125,
            loss: 0.025,
        };
        Watched::build(fps, gravity, conditions, seed)
    }

    fn with(fps: f32, gravity: Vec2, conditions: Conditions) -> Self {
        Watched::build(fps, gravity, conditions, 4)
    }

    fn build(fps: f32, gravity: Vec2, conditions: Conditions, seed: u32) -> Self {
        let net = LocalNet::new(conditions, seed);
        let mut worlds = [player(), player()];
        for world in &mut worlds {
            world.insert_resource(Physics2D::with_gravity(gravity));
            world.add_physics2d();
            let ground = world.spawn();
            world.insert(ground, Transform::from_pos(Vec3::Y * 1.0));
            world.insert(ground, Collider2D::rect(Vec2::new(400.0, 1.0)));
            world.join(net.connect());
        }
        let frame = 1.0 / fps;
        let body = Entity::NONE;
        let mut watched = Watched {
            worlds,
            net,
            frame,
            body,
        };
        watched.run(1.0, |_, _| {});
        let body = watched.worlds[0].spawn_shared();
        watched.worlds[0].insert(body, Transform::default());
        watched.worlds[0].insert(body, Collider2D::circle(0.5));
        watched.worlds[0].insert(body, Body2D::default());
        watched.body = body;
        watched.run(2.0, |_, _| {});
        let guest = watched.worlds[1].query::<(&Shared,)>().next().unwrap().0;
        watched.worlds[1].insert(guest, Collider2D::circle(0.5).sensor());
        watched
    }

    fn run(&mut self, seconds: f32, mut each: impl FnMut(Vec2, Vec2)) {
        for _ in 0..(seconds / self.frame) as u32 {
            self.net.advance(self.frame as f64);
            for world in &mut self.worlds {
                world.resource_mut::<Time>().unwrap().advance(self.frame);
                world.run();
            }
            each(self.at(0), self.at(1));
        }
    }

    fn at(&self, world: usize) -> Vec2 {
        let mut all = self.worlds[world].query::<(&Transform, &Shared)>();
        all.next()
            .map_or(Vec2::ZERO, |(_, t, _)| t.position.truncate())
    }

    fn push(&mut self, velocity: Vec2) {
        let body = self.worlds[0].get_mut::<Body2D>(self.body).unwrap();
        body.velocity = velocity;
    }
}

#[test]
fn a_predicted_jump_is_smooth_and_stays_above_the_ground() {
    for fps in [60.0, 144.0] {
        let mut tops = Vec::new();
        for seed in 1..6 {
            let mut game = Watched::seeded(fps, Vec2::Y * 40.0, seed);
            let rest = game.at(1);
            game.push(Vec2::new(8.0, -14.0));
            let (mut last, mut fastest, mut deepest) = (rest, 0.0f32, rest.y);
            game.run(0.65, |_, seen| {
                fastest = fastest.max(seen.distance(last) * fps);
                deepest = deepest.max(seen.y);
                last = seen;
            });
            tops.push(fastest);
            assert!(deepest < rest.y + 0.05, "{fps} fps: {deepest}");
            game.push(Vec2::ZERO);
            game.run(1.0, |_, _| {});
            assert!(game.at(0).distance(game.at(1)) < 0.01);
        }
        tops.sort_by(f32::total_cmp);
        assert!(tops[2] < 50.0, "{fps} fps: {tops:?}");
    }
}

#[test]
fn a_teleport_is_not_predicted() {
    let mut game = Watched::new(60.0, Vec2::ZERO);
    game.worlds[0]
        .get_mut::<Transform>(game.body)
        .unwrap()
        .position
        .x = 50.0;
    let mut between = 0;
    game.run(1.0, |_, seen| {
        between += (seen.x > 0.1 && seen.x < 49.9) as u32;
        assert!(seen.x < 50.1, "{seen}");
    });
    assert!(between <= 1, "{between} frames on the way");
    assert!((game.at(1).x - 50.0).abs() < 0.01);
}

#[test]
fn prediction_stops_at_a_wall() {
    let mut game = Watched::new(60.0, Vec2::ZERO);
    for world in &mut game.worlds {
        let wall = world.spawn();
        world.insert(wall, Transform::from_pos(Vec3::X * 6.0));
        world.insert(wall, Collider2D::rect(Vec2::new(0.5, 4.0)));
    }
    game.push(Vec2::X * 12.0);
    let mut farthest = 0.0f32;
    game.run(1.5, |_, seen| farthest = farthest.max(seen.x));
    assert!((5.2..5.35).contains(&farthest), "{farthest}");
}

#[test]
fn bytes_survive_at_any_bit_position() {
    let ids = EntityIds::default();
    let data: Vec<u8> = (0..41u8).map(|i| i.wrapping_mul(73)).collect();
    for shift in 0..9 {
        for len in 0..data.len() {
            let mut w = BitWriter::new(&ids);
            w.bits(0x155, shift);
            w.bytes(&data[..len]);
            w.bits(u64::MAX, 64);
            let packed = w.finish();
            assert_eq!(packed.len(), (shift as usize + len * 8 + 64).div_ceil(8));
            let mut r = BitReader::new(&packed, &ids);
            assert_eq!(r.bits(shift), Ok(0x155 & ((1 << shift) - 1)));
            assert_eq!(r.bytes(len).as_deref(), Ok(&data[..len]));
            assert_eq!(r.bits(64), Ok(u64::MAX));
            assert!(r.bytes(1).is_err());
        }
    }
}

#[test]
fn frames_add_no_jitter_to_arrivals() {
    let conditions = Conditions {
        latency: 0.052,
        ..Default::default()
    };
    let net = LocalNet::new(conditions, 1);
    let mut worlds = [player(), player()];
    let e = worlds[0].spawn_shared();
    worlds[0].insert(e, Transform::default());
    for world in &mut worlds {
        world.join(net.connect());
    }
    for tick in 1..1200 {
        net.advance(1.0 / 240.0);
        for (world, every) in worlds.iter_mut().zip([4, 5]) {
            if tick % every == 0 {
                let dt = every as f32 / 240.0;
                world.resource_mut::<Time>().unwrap().advance(dt);
                world.run();
            }
        }
        if let Some(t) = worlds[0].get_mut::<Transform>(e) {
            t.position.x += 0.01;
        }
    }
    let late = worlds[1].resource::<Net>().unwrap().clocks.late(1);
    assert!(late < 0.001, "{late}");
}

#[test]
fn a_sudden_turn_never_jolts() {
    for latency in [0.025, 0.05, 0.1] {
        let conditions = Conditions {
            latency,
            ..Default::default()
        };
        let mut game = Watched::with(60.0, Vec2::ZERO, conditions);
        game.push(Vec2::X * 8.0);
        game.run(1.0, |_, _| {});
        let mut last = game.at(1);
        game.push(Vec2::X * -8.0);
        let mut fastest = 0.0f32;
        game.run(1.0, |_, seen| {
            fastest = fastest.max((seen.x - last.x).abs() * 60.0);
            last = seen;
        });
        assert!(fastest < 28.0, "{latency}: {fastest}");
        game.run(0.7, |_, _| {});
        assert!(game.at(0).distance(game.at(1)) < 0.1);
    }
}

fn overshoot_of_a_tap(seconds: f32, latency: f64) -> f32 {
    let conditions = Conditions {
        latency,
        ..Default::default()
    };
    let mut game = Watched::with(60.0, Vec2::ZERO, conditions);
    let start = game.at(1).x;
    game.push(Vec2::X * 8.0);
    let mut furthest = start;
    game.run(seconds, |_, seen| furthest = furthest.max(seen.x));
    game.push(Vec2::ZERO);
    game.run(1.5, |_, seen| furthest = furthest.max(seen.x));
    let end = game.at(0).x;
    (furthest - end) / (end - start)
}

#[test]
fn a_quick_tap_does_not_jump_ahead() {
    for latency in [0.05, 0.1, 0.2] {
        for seconds in [0.05, 0.1, 0.2] {
            let over = overshoot_of_a_tap(seconds, latency);
            let most = if seconds > 0.1 { 0.2 } else { 0.1 };
            assert!(over < most, "tap {seconds} latency {latency}: {over}");
        }
    }
}

#[test]
fn a_stop_ends_at_the_exact_place() {
    let conditions = Conditions {
        latency: 0.1,
        ..Default::default()
    };
    let mut game = Watched::with(60.0, Vec2::ZERO, conditions);
    game.push(Vec2::X * 8.0);
    game.run(1.0, |_, _| {});
    game.push(Vec2::ZERO);
    game.run(2.0, |_, _| {});
    assert_eq!(game.at(0), game.at(1));
}

#[test]
#[ignore = "timing, run with --release --nocapture"]
fn frame_cost() {
    for (shared, moving, walls) in [
        (10, true, 0),
        (10, true, 1000),
        (100, true, 1000),
        (1000, true, 0),
        (1000, false, 0),
    ] {
        let net = LocalNet::default();
        let mut worlds = [player(), player()];
        for world in &mut worlds {
            for i in 0..walls {
                let wall = world.spawn();
                let at = Vec3::new(i as f32 * 2.0, 50.0, 0.0);
                world.insert(wall, Transform::from_pos(at));
                world.insert(wall, Collider2D::rect(Vec2::ONE));
            }
            world.join(net.connect());
        }
        let mut spent = [std::time::Duration::ZERO; 2];
        let step = |worlds: &mut [World; 2], spent: &mut [std::time::Duration; 2]| {
            net.advance(1.0 / 60.0);
            for (world, spent) in worlds.iter_mut().zip(spent) {
                world.resource_mut::<Time>().unwrap().advance(1.0 / 60.0);
                let start = std::time::Instant::now();
                world.run();
                *spent += start.elapsed();
            }
        };
        (0..30).for_each(|_| step(&mut worlds, &mut spent));
        for i in 0..shared {
            let e = worlds[0].spawn_shared();
            worlds[0].insert(e, Transform::from_pos(Vec3::Y * i as f32));
        }
        (0..30).for_each(|_| step(&mut worlds, &mut spent));
        let guests: Vec<Entity> = worlds[1].query::<(&Shared,)>().map(|(e, _)| e).collect();
        for e in guests {
            worlds[1].insert(e, Collider2D::circle(0.5).sensor());
        }
        spent = Default::default();
        for _ in 0..300 {
            if moving {
                for (_, t, _) in worlds[0].query_mut::<(&mut Transform, &Shared)>() {
                    t.position.x += 0.1;
                }
            }
            step(&mut worlds, &mut spent);
        }
        let [owner, viewer] = spent.map(|s| s.as_secs_f64() * 1e6 / 300.0);
        println!(
            "{shared} shared, moving {moving}, {walls} walls: owner {owner:.0} us, viewer {viewer:.0} us"
        );
    }
}
