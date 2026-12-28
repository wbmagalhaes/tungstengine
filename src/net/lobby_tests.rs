use super::sync_tests::{Party, USUAL, player, until};
use super::wire::{Batch, Op, Slot, To};
use super::{
    Arrival, Channel, Connection, Failure, LobbyRules, LocalTransport, NetId, PlayerId, Room,
    RoomServer, Transport,
};
use crate::ecs::{Resource, World};

#[derive(Resource, Default, Debug, PartialEq)]
struct Calls {
    started: u32,
    ended: u32,
}

fn guest(name: &str) -> World {
    let mut w = player();
    w.insert_resource(Calls::default());
    w.add_lobby(LobbyRules {
        min_players: 2,
        ..Default::default()
    });
    w.on_match_started(|w| w.resource_mut::<Calls>().unwrap().started += 1);
    w.on_match_ended(|w| w.resource_mut::<Calls>().unwrap().ended += 1);
    w.set_player_name(name);
    w
}

fn party(names: &[&str]) -> Party {
    let mut party = Party::new(USUAL, 4, 0);
    for name in names {
        party.add(guest(name));
    }
    party
}

fn calls(world: &World) -> (u32, u32) {
    let calls = world.resource::<Calls>().unwrap();
    (calls.started, calls.ended)
}

fn hosts(party: &Party) -> Vec<PlayerId> {
    party.worlds.iter().map(World::room_host).collect()
}

fn ready_all(party: &mut Party) {
    for world in &mut party.worlds {
        world.set_ready(true);
    }
    party.run(1.0);
}

#[test]
fn the_match_starts_once_everyone_is_ready_and_can_be_played_again() {
    let mut party = party(&["Ana", "Bia", "Caio"]);
    for world in &party.worlds {
        let names: Vec<_> = world.lobby().players.into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Ana", "Bia", "Caio"]);
    }
    party.worlds[0].set_ready(true);
    party.worlds[1].set_ready(true);
    party.run(1.0);
    assert!(party.worlds.iter().all(|w| !w.lobby().is_started()));
    let ready: Vec<bool> = party.worlds[2]
        .lobby()
        .players
        .iter()
        .map(|p| p.ready)
        .collect();
    assert_eq!(ready, [true, true, false]);
    party.worlds[2].set_ready(true);
    party.run(1.0);
    assert!(
        party
            .worlds
            .iter()
            .all(|w| w.lobby().is_started() && calls(w) == (1, 0))
    );

    let late = party.add(guest("Duda"));
    assert_eq!(calls(&party.worlds[late]), (1, 0));

    party.worlds[1].end_match();
    party.run(1.0);
    assert!(
        party.worlds[0].lobby().is_started(),
        "only the host ends a match"
    );
    party.worlds[0].end_match();
    party.run(1.0);
    for world in &party.worlds {
        let lobby = world.lobby();
        assert!(!lobby.is_started() && lobby.players.iter().all(|p| !p.ready));
        assert_eq!(calls(world), (1, 1));
    }
    ready_all(&mut party);
    assert!(party.worlds.iter().all(|w| calls(w) == (2, 1)));
}

#[test]
fn one_ready_player_waits_for_company_unless_the_host_starts() {
    let mut party = party(&["Ana"]);
    ready_all(&mut party);
    assert!(!party.worlds[0].lobby().is_started());
    party.add(guest("Bia"));
    party.worlds[1].start_match();
    party.run(1.0);
    assert!(!party.worlds[1].lobby().is_started());
    party.worlds[0].start_match();
    party.run(1.0);
    assert!(party.worlds.iter().all(|w| w.lobby().is_started()));
}

#[test]
fn the_host_is_a_player_and_can_hand_the_room_over() {
    let mut party = Party::new(USUAL, 4, 0);
    let server = party.add_server(guest(""));
    for name in ["Ana", "Bia", "Caio"] {
        party.add(guest(name));
    }
    assert_eq!(hosts(&party), [1; 4]);
    assert!(party.worlds[server].is_leader());
    assert_eq!(party.worlds[server].lobby().players.len(), 3);
    party.worlds[2].give_room(2);
    party.run(1.0);
    assert_eq!(hosts(&party), [1; 4]);
    party.worlds[1].give_room(3);
    party.run(1.0);
    assert_eq!(hosts(&party), [3; 4]);
    party.worlds.remove(3);
    party.run(1.0);
    assert_eq!(hosts(&party), [1; 3]);
    ready_all(&mut party);
    assert!(party.worlds.iter().all(|w| w.lobby().is_started()));
}

#[test]
fn whoever_gave_the_room_away_no_longer_starts_the_match() {
    let mut party = party(&["Ana", "Bia"]);
    party.worlds[0].give_room(2);
    party.run(1.0);
    assert!(party.worlds[0].is_leader() && party.worlds[1].is_room_host());
    party.worlds[0].start_match();
    party.run(1.0);
    assert!(!party.worlds[0].lobby().is_started());
    party.worlds[1].start_match();
    party.run(1.0);
    assert!(party.worlds.iter().all(|w| w.lobby().is_started()));
}

#[test]
fn only_the_host_kicks() {
    let mut party = party(&["Ana", "Bia", "Caio"]);
    party.worlds[1].kick(3);
    party.worlds[1].kick(1);
    party.worlds[0].kick(1);
    party.run(1.0);
    assert!(party.worlds.iter().all(|w| w.players().len() == 3));
    party.worlds[0].kick(2);
    party.run(1.0);
    assert!(
        party.worlds[1].connection() == Connection::Failed(Failure::Kicked)
            && !party.worlds[1].is_online()
    );
    assert!(party.worlds[1].lobby().players.is_empty());
    for i in [0, 2] {
        assert_eq!(party.worlds[i].lobby().players.len(), 2);
    }
}

#[test]
fn chat_reaches_everyone_clean_and_ends_with_the_room() {
    let mut party = party(&["Ana", "Bia"]);
    party.worlds[1].say("  oi\n\u{7}gente  ");
    party.worlds[1].say(" ");
    party.worlds[1].say(&"x".repeat(5000));
    party.run(1.0);
    for world in &party.worlds {
        let [first, long] = world.chat_lines() else {
            panic!("{:?}", world.chat_lines());
        };
        assert_eq!(
            (first.from, &*first.name, &*first.text),
            (2, "Bia", "oi gente")
        );
        assert_eq!(long.text.len(), 200);
    }
    party.worlds[1].leave_room();
    assert!(party.worlds[1].chat_lines().is_empty());
}

#[test]
fn a_kicked_player_cannot_come_back_but_others_can() {
    let rooms = RoomServer::start("127.0.0.1:0").unwrap();
    let url = format!("ws://{}/lan", rooms.address());
    let mut worlds = [guest("Ana"), guest("Bia"), guest("Caio")];
    worlds[0].join_url(&url);
    assert!(until(&mut worlds, |w| w[0].is_room_host()));
    worlds[1].join_url(&url);
    assert!(until(&mut worlds, |w| w[0].players().len() == 2));
    let bia = worlds[1].player_id();
    worlds[0].kick(bia);
    assert!(until(&mut worlds, |w| w[1].connection()
        == Connection::Failed(Failure::Kicked)
        && w[0].players().len() == 1));
    worlds[1].join_url(&url);
    assert!(worlds[1].connection() != Connection::Failed(Failure::Kicked));
    assert!(until(&mut worlds, |w| w[1].connection()
        == Connection::Failed(Failure::Kicked)));
    worlds[2].join_url(&url);
    assert!(until(&mut worlds, |w| w[2].is_online()
        && w[0].players().len() == 2));
    worlds[1].join_url(&url.replace("lan", "other"));
    assert!(until(&mut worlds, |w| w[1].is_room_host()));
}

fn forged(from: PlayerId, ops: Vec<Op>) -> Vec<u8> {
    let tick = 0;
    Batch { from, tick, ops }.encode()
}

fn heard(room: &mut Room, by: PlayerId) -> Vec<(PlayerId, Op)> {
    let packets = room.take_outbox().into_iter().filter(|p| p.to == by);
    let batches = packets.map(|p| Batch::decode(&p.bytes).unwrap());
    batches
        .flat_map(|b| b.ops.into_iter().map(move |op| (b.from, op)))
        .collect()
}

#[test]
fn the_room_signs_every_message_and_refuses_what_is_not_yours() {
    let mut room = Room::default();
    let [ana, bia, caio] = [room.join(), room.join(), room.join()];
    let id = NetId {
        player: ana,
        index: 1,
    };
    let avatar = Op::Spawn {
        id,
        owner: ana,
        avatar: true,
        spot: super::area::Spot::Everywhere,
    };
    room.receive(ana, Channel::Reliable, &forged(ana, vec![avatar]))
        .unwrap();
    room.take_outbox();

    let chat = Op::Message {
        to: To::Others,
        kind: 0,
        data: vec![1],
    };
    let peer = Op::Peer {
        by: ana,
        id: [7; 16],
    };
    let tricks = vec![
        chat.clone(),
        peer,
        Op::Kick(ana),
        Op::Kick(caio),
        Op::Host(bia),
        Op::Own { id, owner: bia },
        Op::Despawn(id),
        Op::PlayerLeft(ana),
        Op::Server(bia),
        Op::Set {
            id,
            kind: 0,
            slots: vec![Slot {
                index: 0,
                data: vec![1],
            }],
        },
    ];
    room.receive(bia, Channel::Reliable, &forged(ana, tricks))
        .unwrap();
    let own_key = Op::Peer {
        by: bia,
        id: [7; 16],
    };
    assert_eq!(heard(&mut room, caio), [(bia, chat), (bia, own_key)]);
    assert_eq!((room.host(), room.players().count()), (Some(ana), 3));
}

struct Liar {
    honest: LocalTransport,
    lies: Vec<Vec<u8>>,
}

impl Transport for Liar {
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) {
        self.honest.send(channel, bytes);
    }

    fn receive(&mut self) -> Option<Arrival> {
        let honest = self.honest.receive();
        if honest.is_some() || self.honest.now() < 2.0 {
            return honest;
        }
        Some(Arrival {
            channel: Channel::Unreliable,
            bytes: self.lies.pop()?,
            age: 0.0,
            direct: Some(2),
        })
    }

    fn is_open(&self) -> bool {
        self.honest.is_open()
    }
}

#[test]
fn a_direct_packet_cannot_speak_for_others_or_give_orders() {
    let mut party = Party::new(USUAL, 4, 0);
    let mut world = guest("Ana");
    let chat = (0..8).map(|kind| Op::Message {
        to: To::Others,
        kind,
        data: vec![2, b'o', b'i'],
    });
    let mut lies: Vec<Vec<u8>> = [1, 2, 3]
        .map(|from| forged(from, chat.clone().collect()))
        .into();
    for op in [Op::Kick(1), Op::Host(2), Op::PlayerLeft(3), Op::Server(2)] {
        lies.push(forged(2, vec![op.clone()]));
        lies.push(forged(0, vec![op]));
    }
    world.join(Liar {
        honest: party.connect(),
        lies,
    });
    party.worlds.push(world);
    party.run(1.0);
    party.add(guest("Bia"));
    party.add(guest("Caio"));
    party.run(1.0);
    let ana = &party.worlds[0];
    assert!(ana.is_online() && ana.connection() == Connection::Lobby && !ana.has_server());
    assert!(ana.is_room_host() && !ana.lobby().is_started());
    assert_eq!((ana.players(), ana.chat_lines()), (&[1, 2, 3][..], &[][..]));
}

#[test]
fn the_match_waits_until_everyone_has_loaded() {
    let mut party = Party::new(USUAL, 4, 0);
    let ready = || {
        let mut w = guest("");
        w.add_lobby(LobbyRules {
            min_players: 2,
            wait_for_loading: true,
            loading_limit: 5.0,
            ..Default::default()
        });
        w
    };
    let server = party.add_server(ready());
    party.add(ready());
    party.add(ready());
    for world in &party.worlds {
        assert_eq!(world.connection(), Connection::Lobby);
    }
    ready_all(&mut party);
    let playing = Connection::Playing { unsteady: false };
    for world in &party.worlds {
        assert_eq!(
            (world.connection(), calls(world)),
            (Connection::Loading, (0, 0))
        );
    }
    party.worlds[server].set_loaded();
    party.worlds[1].set_loaded();
    party.run(1.0);
    assert_eq!(party.worlds[1].connection(), Connection::Loading);
    let loaded: Vec<bool> = party.worlds[2]
        .lobby()
        .players
        .iter()
        .map(|p| p.loaded)
        .collect();
    assert_eq!(loaded, [true, false]);
    party.worlds[2].set_loaded();
    party.run(1.0);
    for world in &party.worlds {
        assert_eq!((world.connection(), calls(world)), (playing, (1, 0)));
    }
    let late = party.add(ready());
    assert_eq!(party.worlds[late].connection(), Connection::Loading);
    party.worlds[late].set_loaded();
    party.run(0.5);
    assert_eq!(
        (party.worlds[late].connection(), calls(&party.worlds[late])),
        (playing, (1, 0))
    );

    party.worlds[1].end_match();
    party.run(1.0);
    assert!(
        party
            .worlds
            .iter()
            .all(|w| w.connection() == Connection::Lobby)
    );
    ready_all(&mut party);
    party.worlds[1].set_loaded();
    party.run(3.0);
    assert_eq!(party.worlds[1].connection(), Connection::Loading);
    party.run(3.0);
    assert_eq!(party.worlds[1].connection(), playing);
    assert_eq!(party.worlds[2].connection(), Connection::Loading);
}
