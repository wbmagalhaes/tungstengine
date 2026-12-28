use glam::{Quat, Vec3};

use super::area::Spot;
use super::sync_tests::{Party, ROUGH, USUAL};
use super::wire::{Batch, Op, Slot};
use super::{
    Channel, Conditions, Everywhere, Multiplayer, NetConfig, NetId, PlayerId, Room, Shared,
};
use crate::ecs::{Component, Entity, Parent, Transform, World, set_parent, unparent};
use crate::rng::Rng;

const SIGHT: f32 = 20.0;

#[derive(Component, Multiplayer, Debug, Clone, Copy, PartialEq)]
struct Tag(u32);

fn walker(sight: Option<f32>, at: Vec3) -> World {
    let mut w = World::new();
    w.insert_resource(NetConfig {
        sight,
        player_key: None,
        ..NetConfig::DEFAULT
    });
    w.sync::<Tag>(|_, _| {});
    w.sync::<Transform>(|_, _| {});
    let e = w.spawn_avatar();
    w.insert(e, Transform::from_pos(at));
    w
}

fn drop_tag(world: &mut World, tag: u32, x: f32) -> Entity {
    let e = world.spawn_shared();
    world.insert(e, Tag(tag));
    world.insert(e, Transform::from_pos(Vec3::X * x));
    e
}

fn party(conditions: Conditions, places: &[f32]) -> Party {
    let mut party = Party::new(conditions, 8, 0);
    for x in places {
        party.add(walker(Some(SIGHT), Vec3::X * *x));
    }
    party
}

fn tags(world: &World) -> Vec<u32> {
    let mut tags: Vec<u32> = world.query::<(&Tag,)>().map(|(_, t)| t.0).collect();
    tags.sort();
    tags
}

fn avatar(world: &World) -> Entity {
    let me = world.player_id();
    let mut mine = world.query::<(&Shared,)>();
    let found = mine.find(|(e, s)| s.owner() == me && !world.has::<Tag>(*e));
    found.map(|(e, _)| e).unwrap()
}

fn go(world: &mut World, x: f32) {
    let e = avatar(world);
    world.get_mut::<Transform>(e).unwrap().position.x = x;
}

fn others(world: &World) -> Vec<f32> {
    let me = world.player_id();
    let all = world.query::<(&Shared, &Transform)>();
    let mut seen: Vec<f32> = all
        .filter(|(e, s, _)| s.owner() != me && !world.has::<Tag>(*e))
        .map(|(.., t)| t.position.x)
        .collect();
    seen.sort_by(f32::total_cmp);
    seen
}

#[test]
fn only_what_is_near_exists_here_and_the_leader_has_everything() {
    let mut party = party(USUAL, &[0.0, 500.0, 510.0]);
    for (tag, x) in [(1, 0.0), (2, 505.0), (3, 2000.0)] {
        drop_tag(&mut party.worlds[0], tag, x);
    }
    let e = drop_tag(&mut party.worlds[0], 4, 0.0);
    party.worlds[0].insert(e, Everywhere);
    party.run(1.0);
    assert_eq!(tags(&party.worlds[0]), [1, 2, 3, 4]);
    assert_eq!(others(&party.worlds[0]), [500.0, 510.0]);
    assert_eq!(
        (tags(&party.worlds[1]), others(&party.worlds[1])),
        (vec![2, 4], vec![510.0])
    );

    go(&mut party.worlds[1], 1.0);
    party.run(1.0);
    assert_eq!(
        (tags(&party.worlds[1]), others(&party.worlds[1])),
        (vec![1, 4], vec![0.0])
    );
    assert!(others(&party.worlds[2]).is_empty());

    party.worlds[1].look_from(Vec3::X * 2000.0);
    party.run(1.0);
    assert_eq!(tags(&party.worlds[1]), [3, 4]);

    let late = party.add(walker(Some(SIGHT), Vec3::X * 505.0));
    assert_eq!(
        (tags(&party.worlds[late]), others(&party.worlds[late])),
        (vec![2, 4], vec![510.0])
    );
}

#[test]
fn nothing_is_lost_when_the_leader_or_an_owner_far_away_leaves() {
    let mut party = party(USUAL, &[0.0, 500.0, 900.0]);
    drop_tag(&mut party.worlds[0], 1, 0.0);
    drop_tag(&mut party.worlds[2], 2, 905.0);
    party.run(1.0);
    party.worlds.remove(0);
    party.run(1.0);
    assert_eq!(tags(&party.worlds[0]), [1, 2]);
    assert_eq!(others(&party.worlds[0]), [900.0]);
    party.worlds.remove(1);
    party.run(1.0);
    assert_eq!(
        (tags(&party.worlds[0]), others(&party.worlds[0])),
        (vec![1, 2], vec![])
    );
    let all: Vec<Entity> = party.worlds[0].query::<(&Tag,)>().map(|(e, _)| e).collect();
    assert!(all.iter().all(|&e| party.worlds[0].is_mine(e)));
}

#[test]
fn a_taken_thing_follows_its_new_owner() {
    let mut party = party(USUAL, &[0.0, 500.0, 505.0, 900.0]);
    drop_tag(&mut party.worlds[2], 7, 503.0);
    party.run(1.0);
    let e = party.worlds[1]
        .query::<(&Tag,)>()
        .next()
        .map(|(e, _)| e)
        .unwrap();
    party.worlds[1].take(e);
    party.worlds[1].get_mut::<Transform>(e).unwrap().position.x = 902.0;
    party.run(1.0);
    assert_eq!(tags(&party.worlds[1]), [7]);
    assert!(tags(&party.worlds[2]).is_empty());
    assert_eq!(tags(&party.worlds[3]), [7]);
    party.worlds[1].despawn(e);
    party.run(1.0);
    assert!(party.worlds.iter().all(|w| tags(w).is_empty()));
}

fn tag(world: &World, tag: u32) -> Option<Entity> {
    let mut all = world.query::<(&Tag,)>();
    all.find(|(_, t)| t.0 == tag).map(|(e, _)| e)
}

fn above(world: &World, child: u32) -> Option<u32> {
    let parent = world.get::<Parent>(tag(world, child)?)?.0;
    world.get::<Tag>(parent).map(|t| t.0)
}

#[test]
fn a_family_comes_and_goes_together() {
    let mut party = party(USUAL, &[0.0, 500.0, 900.0]);
    let world = &mut party.worlds[2];
    let hand = drop_tag(world, 3, 0.5);
    let arm = drop_tag(world, 2, 60.0);
    let body = drop_tag(world, 1, 902.0);
    set_parent(world, hand, arm);
    set_parent(world, arm, body);
    party.run(1.0);
    assert!(tags(&party.worlds[1]).is_empty());
    for round in 0..3 {
        party.worlds[2]
            .get_mut::<Transform>(body)
            .unwrap()
            .position
            .x = 502.0;
        party.run(1.0);
        let near = &party.worlds[1];
        assert_eq!(tags(near), [1, 2, 3], "{round}");
        assert_eq!((above(near, 3), above(near, 2)), (Some(2), Some(1)));
        party.worlds[2]
            .get_mut::<Transform>(body)
            .unwrap()
            .position
            .x = 902.0;
        party.run(1.0);
        assert!(tags(&party.worlds[1]).is_empty());
        for i in [0, 2] {
            assert_eq!(tags(&party.worlds[i]), [1, 2, 3], "{round}");
        }
    }
    go(&mut party.worlds[1], 900.0);
    party.run(1.0);
    go(&mut party.worlds[1], 500.0);
    party.run(1.0);
    assert!(tags(&party.worlds[1]).is_empty());
    assert_eq!(tags(&party.worlds[2]), [1, 2, 3]);
}

#[test]
fn joining_and_leaving_a_family_far_away_keeps_every_link() {
    let mut party = party(USUAL, &[0.0, 500.0, 900.0]);
    let child = drop_tag(&mut party.worlds[2], 1, 903.0);
    let there = drop_tag(&mut party.worlds[0], 2, 503.0);
    party.worlds[0].insert(there, Everywhere);
    party.run(1.0);
    assert_eq!(tags(&party.worlds[1]), [2]);
    let there = tag(&party.worlds[2], 2).unwrap();
    set_parent(&mut party.worlds[2], child, there);
    party.run(1.0);
    assert_eq!(
        (tags(&party.worlds[1]), above(&party.worlds[1], 1)),
        (vec![1, 2], Some(2))
    );
    unparent(&mut party.worlds[2], child);
    party.run(1.0);
    assert_eq!(tags(&party.worlds[1]), [2]);
    assert_eq!(tags(&party.worlds[2]), [1, 2]);

    set_parent(&mut party.worlds[2], child, there);
    party.run(1.0);
    let everywhere = tag(&party.worlds[0], 2).unwrap();
    party.worlds[0].despawn(everywhere);
    party.run(1.0);
    assert!(party.worlds.iter().all(|w| tags(w).is_empty()));
}

#[test]
fn a_ride_brings_its_passenger_to_whoever_carries_it() {
    let mut party = party(USUAL, &[0.0, 500.0, 900.0]);
    let car = drop_tag(&mut party.worlds[1], 1, 502.0);
    let bag = drop_tag(&mut party.worlds[2], 2, 902.0);
    party.run(1.0);
    party.worlds[2].look_from(Vec3::X * 500.0);
    party.run(1.0);
    let seen = tag(&party.worlds[2], 1).unwrap();
    set_parent(&mut party.worlds[2], bag, seen);
    party.run(1.0);
    party.worlds[2].look_from(Vec3::X * 900.0);
    party.run(1.0);
    for world in &party.worlds {
        assert_eq!((tags(world), above(world, 2)), (vec![1, 2], Some(1)));
    }
    party.worlds[1]
        .get_mut::<Transform>(car)
        .unwrap()
        .position
        .x = 3000.0;
    party.run(1.0);
    for world in &party.worlds {
        assert_eq!((tags(world), above(world, 2)), (vec![1, 2], Some(1)));
    }
    party.worlds.remove(1);
    party.run(1.0);
    for world in &party.worlds {
        assert_eq!((tags(world), above(world, 2)), (vec![1, 2], Some(1)));
    }
}

#[test]
fn standing_on_a_border_does_not_flicker() {
    let mut party = party(USUAL, &[0.0, 0.5, 39.0]);
    party.run(1.0);
    let seen = others(&party.worlds[1]).len();
    for i in 0..120 {
        go(&mut party.worlds[2], if i % 2 == 0 { 39.9 } else { 40.1 });
        party.frame();
        assert_eq!(others(&party.worlds[1]).len(), seen);
    }
}

#[test]
fn patched_movement_is_exact_in_spite_of_loss() {
    for seed in 1..8 {
        let mut party = Party::new(ROUGH, seed, 0);
        for i in 0..3 {
            party.add(walker(Some(SIGHT), Vec3::X * i as f32));
        }
        let mut rng = Rng::seeded(seed);
        let e = avatar(&party.worlds[1]);
        for frame in 0..600 {
            let t = party.worlds[1].get_mut::<Transform>(e).unwrap();
            if frame % 150 < 120 {
                t.position += Vec3::new(rng.unit() - 0.5, rng.unit() - 0.5, 0.0) * 0.2;
                t.rotation = Quat::from_rotation_z(frame as f32 * 0.1);
            }
            let real = t.position;
            party.frame();
            if frame == 300 {
                let late = walker(Some(SIGHT), Vec3::ZERO);
                party.add(late);
            }
            for i in [0, 2] {
                let world = &party.worlds[i];
                let all = world.query::<(&Shared, &Transform)>();
                let mut seen = all.filter(|(_, s, _)| s.owner() == 2);
                let (.., shown) = seen.next().unwrap();
                assert!(shown.position.distance(real) < 1.5, "{seed} {frame}");
            }
        }
        party.run(3.0);
        let real = *party.worlds[1].get::<Transform>(e).unwrap();
        for i in [0, 2, 3] {
            let all = party.worlds[i].query::<(&Shared, &Transform)>();
            let mut seen = all.filter(|(_, s, _)| s.owner() == 2);
            let shown = seen.next().unwrap().2;
            assert_eq!(
                (shown.position, shown.rotation),
                (real.position, real.rotation)
            );
        }
    }
}

#[test]
#[ignore = "traffic, run with --release --nocapture"]
fn traffic_of_a_hundred_players() {
    let mut first = 0.0;
    for (sight, whole) in [
        (None, true),
        (None, false),
        (Some(SIGHT), true),
        (Some(SIGHT), false),
    ] {
        super::delta::WHOLE.set(whole);
        let mut party = Party::new(Conditions::default(), 1, 0);
        let mut rng = Rng::seeded(5);
        party.worlds.push(walker(sight, Vec3::ZERO));
        party.worlds[0].join(party.net.connect_server());
        for _ in 0..100 {
            let at = Vec3::new(rng.unit(), rng.unit(), 0.0) * 200.0;
            let mut world = walker(sight, at);
            world.join(party.net.connect());
            party.worlds.push(world);
        }
        let mut heading: Vec<f32> = (0..100).map(|_| rng.unit() * 6.0).collect();
        let mut before = 0;
        for frame in 0..240 {
            if frame == 120 {
                before = party.net.bytes_delivered();
            }
            for (world, heading) in party.worlds[1..].iter_mut().zip(&mut heading) {
                *heading += (rng.unit() - 0.5) * 0.3;
                let e = avatar(world);
                let t = world.get_mut::<Transform>(e).unwrap();
                t.position += Vec3::new(heading.cos(), heading.sin(), 0.0) * 0.1;
                t.rotation = Quat::from_rotation_z(*heading);
            }
            party.frame();
        }
        let sent = (party.net.bytes_delivered() - before) as f64 / 2.0 / 1024.0;
        if first == 0.0 {
            first = sent;
        }
        println!(
            "sight {sight:?}, whole {whole}: {sent:.0} KiB/s in all, {:.1} per player, {:.1}%",
            sent / 101.0,
            sent / first * 100.0
        );
    }
    super::delta::WHOLE.set(false);
}

fn family(world: &World) -> Vec<(u32, Option<u32>, i32)> {
    let mut all: Vec<_> = tags(world)
        .into_iter()
        .map(|t| {
            let e = tag(world, t).unwrap();
            let x = world.get::<Transform>(e).unwrap().position.x;
            (t, above(world, t), x.round() as i32)
        })
        .collect();
    all.sort();
    all
}

#[test]
fn random_families_look_the_same_to_everyone_who_sees_them() {
    for seed in 1..5 {
        let mut rng = Rng::seeded(seed);
        let mut party = Party::new(ROUGH, seed, 0);
        for i in 0..4 {
            party.add(walker(Some(SIGHT), Vec3::X * (i * 30) as f32));
        }
        let mut next = 0;
        for _ in 0..25 {
            for _ in 0..3 {
                let who = rng.below(party.worlds.len());
                let world = &mut party.worlds[who];
                let known = tags(world);
                let pick = |rng: &mut Rng| {
                    let at = rng.below(known.len().max(1));
                    known.get(at).and_then(|t| tag(world, *t))
                };
                let (a, b, x) = (pick(&mut rng), pick(&mut rng), rng.unit() * 120.0);
                match (rng.below(8), a, b) {
                    (0 | 1, ..) | (_, None, _) => {
                        next += 1;
                        drop_tag(world, next, x.round());
                    }
                    (2 | 3, Some(a), _) if world.is_mine(a) => {
                        world.get_mut::<Transform>(a).unwrap().position.x = x.round();
                    }
                    (4 | 5, Some(a), Some(b)) if world.is_mine(a) => {
                        let mut up = Some(b);
                        while let Some(e) = up.filter(|e| *e != a) {
                            up = world.get::<Parent>(e).map(|p| p.0);
                        }
                        unparent(world, a);
                        if up.is_none() {
                            set_parent(world, a, b);
                        }
                    }
                    (6, Some(a), _) => world.take(a),
                    (7, Some(a), _) if rng.unit() < 0.4 => {
                        world.despawn(a);
                    }
                    _ => go(world, x.round()),
                }
                party.run(0.5);
            }
            party.run(2.0);
            let truth = family(&party.worlds[0]);
            for (i, world) in party.worlds.iter().enumerate() {
                let seen = family(world);
                for one in &seen {
                    assert!(truth.contains(one), "{seed} {i}: {one:?} in {truth:?}");
                }
                let at = world.get::<Transform>(avatar(world)).unwrap().position.x;
                for (t, up, x) in &truth {
                    let near = up.is_none() && (*x as f32 - at).abs() <= SIGHT;
                    let shown = seen.iter().any(|one| one.0 == *t);
                    assert!(shown || !near, "{seed} {i}: {t} at {x} from {at}");
                    if let Some(up) = up {
                        let parent = seen.iter().any(|one| one.0 == *up);
                        assert_eq!(shown, parent, "{seed} {i}: {t} and its parent {up}");
                    }
                }
            }
        }
    }
}

fn tell(room: &mut Room, from: PlayerId, ops: Vec<Op>) {
    let tick = 1;
    let bytes = Batch { from, tick, ops }.encode();
    room.receive(from, Channel::Reliable, &bytes).unwrap();
}

fn watchers(room: &mut Room, of: PlayerId) -> Option<Vec<PlayerId>> {
    let packets = room.take_outbox().into_iter().filter(|p| p.to == of);
    let ops = packets.flat_map(|p| Batch::decode(&p.bytes).unwrap().ops);
    let mut lists = ops.filter_map(|op| match op {
        Op::Watchers(list) => Some(list),
        _ => None,
    });
    lists.next_back()
}

#[test]
fn a_linked_player_knows_who_needs_its_movement() {
    let mut room = Room::default();
    let [_, ana, bia, caio] = [room.join(), room.join(), room.join(), room.join()];
    let peer = |by| Op::Peer {
        by,
        id: [by as u8; 16],
    };
    tell(&mut room, ana, vec![peer(ana)]);
    assert_eq!(watchers(&mut room, ana), None);
    for (i, player) in [ana, bia, caio].into_iter().enumerate() {
        let id = NetId { player, index: 1 };
        let at = [if i == 2 { 90 } else { 0 }, 0, 0];
        let spawn = Op::Spawn {
            id,
            owner: player,
            avatar: true,
            spot: Spot::At(at),
        };
        let slots = vec![Slot {
            index: 0,
            data: vec![1, 2, 3],
        }];
        let set = Op::Set { id, kind: 0, slots };
        tell(&mut room, player, vec![spawn, set, Op::View(at)]);
    }
    assert_eq!(watchers(&mut room, ana), Some(vec![1, bia]));
    tell(&mut room, caio, vec![Op::View([1, 0, 0])]);
    assert_eq!(watchers(&mut room, ana), Some(vec![1, bia, caio]));
    room.leave(bia);
    assert_eq!(watchers(&mut room, ana), Some(vec![1, caio]));
}
