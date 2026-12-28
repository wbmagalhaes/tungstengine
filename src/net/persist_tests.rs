use std::path::PathBuf;

use glam::Vec2;
use rusqlite::Connection;

use super::sync_tests::{Party, USUAL};
use super::{Multiplayer, NetConfig, Shared};
use crate::ecs::{Component, Entity, Resource, World};

#[derive(Component, Multiplayer, Debug, Default, PartialEq, Clone)]
struct Pack {
    #[net(save)]
    coins: u32,
    #[net(save)]
    items: Vec<String>,
    #[net(smooth, save)]
    at: Vec2,
    mood: u8,
}

#[derive(Component, Multiplayer, Debug, PartialEq)]
#[net(save)]
struct Chest {
    gold: u32,
    next: Option<Entity>,
}

#[derive(Resource, Multiplayer, Default)]
struct Town {
    #[net(save)]
    level: u32,
    crowd: u32,
}

#[derive(Resource, Default)]
struct Restores(u32);

struct Files(PathBuf);

impl Files {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tungsten-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Files(dir)
    }

    fn db(&self) -> PathBuf {
        self.0.join("world.db")
    }

    fn world(&self, key: &str) -> World {
        let path = self.0.join(key).to_str().unwrap().to_string();
        let mut w = World::new();
        w.insert_resource(NetConfig {
            player_key: Some(path.leak()),
            ..NetConfig::DEFAULT
        });
        w.insert_resource(Town::default());
        w.insert_resource(Restores::default());
        w.sync::<Pack>(|_, _| {});
        w.sync::<Chest>(|_, _| {});
        w.sync_resource::<Town>();
        w.on_restored(|world| world.resource_mut::<Restores>().unwrap().0 += 1);
        w
    }

    fn server(&self) -> World {
        let mut w = self.world("server.key");
        w.persist(self.db()).unwrap();
        w
    }

    fn server_with_chest(&self, gold: u32) -> World {
        let mut w = self.server();
        let e = w.spawn_shared();
        w.insert(e, Chest { gold, next: None });
        w
    }

    fn player(&self, key: &str) -> World {
        let mut w = self.world(key);
        let e = w.spawn_avatar();
        w.insert(e, Pack::default());
        w
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn open(server: World) -> Party {
    let mut party = Party::new(USUAL, 9, 0);
    party.add_server(server);
    party
}

fn mine(world: &World) -> Entity {
    let me = world.player_id();
    let mut packs = world.query::<(&Pack, &Shared)>();
    packs
        .find(|(_, _, s)| s.owner() == me)
        .map(|(e, ..)| e)
        .unwrap()
}

fn pack(world: &World) -> Pack {
    world.get::<Pack>(mine(world)).unwrap().clone()
}

fn set(world: &mut World, pack: Pack) {
    let e = mine(world);
    *world.get_mut::<Pack>(e).unwrap() = pack;
}

fn gold(world: &World) -> Vec<u32> {
    let mut gold: Vec<u32> = world.query::<(&Chest,)>().map(|(_, c)| c.gold).collect();
    gold.sort();
    gold
}

fn rich() -> Pack {
    Pack {
        coins: 30,
        items: vec!["sword".into(), "map".into()],
        at: Vec2::new(4.0, -2.0),
        mood: 7,
    }
}

fn save_rich(files: &Files) {
    let mut party = open(files.server());
    party.add(files.player("ana.key"));
    set(&mut party.worlds[1], rich());
    party.run(1.0);
    party.worlds[0].close_save();
}

fn saved_coins(files: &Files) -> Vec<u8> {
    let db = Connection::open(files.db()).unwrap();
    let sql = "SELECT data FROM saved WHERE slot = 'coins:u32'";
    db.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn a_player_gets_only_the_saved_fields_back() {
    let files = Files::new("player");
    save_rich(&files);
    let mut party = open(files.server());
    party.add(files.player("ana.key"));
    party.add(files.player("bia.key"));
    let ana = Pack { mood: 0, ..rich() };
    assert_eq!(pack(&party.worlds[1]), ana);
    assert_eq!(pack(&party.worlds[2]), Pack::default());
    assert_eq!(party.worlds[1].resource::<Restores>().unwrap().0, 1);
    let mut seen = party.worlds[0].query::<(&Pack,)>();
    assert!(seen.any(|(_, p)| *p == ana));
}

#[test]
fn leaving_and_returning_keeps_the_last_state() {
    let files = Files::new("leave");
    let mut party = open(files.server());
    party.add(files.player("ana.key"));
    let id = party.worlds[1].player_id();
    let account = party.worlds[1].account(id);
    assert!(account.is_some());
    assert_eq!(party.worlds[0].account(id), account);
    set(&mut party.worlds[1], rich());
    party.run(1.0);
    party.worlds.remove(1);
    party.run(1.0);
    assert_eq!(party.worlds[0].account(id), None);
    party.add(files.player("ana.key"));
    assert_eq!(pack(&party.worlds[1]).coins, 30);
}

#[test]
fn a_player_who_leaves_while_loading_loses_nothing() {
    let files = Files::new("early");
    save_rich(&files);
    let before = saved_coins(&files);
    for frames in (0..80).step_by(2) {
        let mut party = open(files.server());
        let mut world = files.player("ana.key");
        world.join(party.connect());
        party.worlds.push(world);
        for _ in 0..frames {
            party.frame();
        }
        party.worlds.remove(1);
        party.run(1.0);
        party.worlds[0].close_save();
        assert_eq!(saved_coins(&files), before, "left after {frames} frames");
    }
}

#[test]
fn the_world_survives_with_its_links_and_without_what_was_removed() {
    let files = Files::new("world");
    let mut server = files.server();
    *server.resource_mut::<Town>().unwrap() = Town { level: 3, crowd: 9 };
    let made: Vec<Entity> = (0..3).map(|_| server.spawn_shared()).collect();
    for (gold, &e) in made.iter().enumerate() {
        let next = (gold == 0).then_some(made[1]);
        let gold = gold as u32;
        server.insert(e, Chest { gold, next });
    }
    let mut party = open(server);
    party.worlds[0].save_world();
    party.worlds[0].despawn(made[2]);
    party.run(1.0);
    party.worlds[0].close_save();

    for _ in 0..2 {
        let mut party = open(files.server_with_chest(99));
        party.add(files.player("ana.key"));
        for world in &party.worlds {
            assert_eq!(gold(world), [0, 1]);
            let find = |gold| {
                let mut chests = world.query::<(&Chest,)>();
                let found = chests.find(|(_, c)| c.gold == gold);
                found.map(|(e, c)| (e, c.next)).unwrap()
            };
            assert_eq!(find(0).1, Some(find(1).0));
            let town = world.resource::<Town>().unwrap();
            assert_eq!((town.level, town.crowd), (3, 0));
        }
        party.worlds[0].close_save();
    }
}

#[test]
fn an_emptied_world_stays_empty() {
    let files = Files::new("empty");
    let mut party = open(files.server_with_chest(1));
    let chest = party.worlds[0].query::<(&Chest,)>().next().map(|(e, _)| e);
    party.worlds[0].despawn(chest.unwrap());
    party.run(0.2);
    party.worlds[0].close_save();
    let party = open(files.server_with_chest(1));
    assert!(gold(&party.worlds[0]).is_empty());
}

#[test]
fn a_changed_component_keeps_the_rest_and_copies_the_old_save() {
    let files = Files::new("changed");
    let mut party = open(files.server_with_chest(5));
    party.worlds[0].close_save();
    let db = Connection::open(files.db()).unwrap();
    let older = "UPDATE saved SET slot = 'silver:u32' WHERE slot = 'gold:u32'";
    assert_eq!(db.execute(older, []).unwrap(), 1);
    let gone = "INSERT INTO saved SELECT owner, 'Gone', slot, data FROM saved WHERE part = 'Chest'";
    db.execute(gone, []).unwrap();
    drop(db);
    let party = open(files.server());
    assert_eq!(gold(&party.worlds[0]), [0]);
    let copies = std::fs::read_dir(&files.0).unwrap().flatten();
    let copies = copies.filter(|f| f.path().extension().is_some_and(|e| e == "bak"));
    assert_eq!(copies.count(), 1);
}

#[test]
fn a_file_that_is_not_a_save_is_refused_and_left_alone() {
    let files = Files::new("broken");
    let text = "not a database, but somebody's file".repeat(40);
    std::fs::write(files.db(), &text).unwrap();
    assert!(files.world("server.key").persist(files.db()).is_err());
    assert_eq!(std::fs::read_to_string(files.db()).unwrap(), text);
}
