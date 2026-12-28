use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};

use super::account::{Account, Restore};
use super::kind::{Encoded, Incoming, Kind, Scope};
use super::session::{Net, Shared, scoped};
use super::wire::Slot;
use super::{BitWriter, EntityIds, NetId, PlayerId};
use crate::ecs::{Entity, Resource, World};

const FORMAT: i64 = 1;
const SAVE_EVERY: f64 = 30.0;
const BUSY_LIMIT: Duration = Duration::from_secs(2);
const WORLD: &str = "world";
const TABLES: &str = "
CREATE TABLE IF NOT EXISTS saved (
    owner TEXT NOT NULL,
    part TEXT NOT NULL,
    slot TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (owner, part, slot)
) WITHOUT ROWID;
";

type Parts = BTreeMap<(String, String), Vec<u8>>;

enum Change {
    Put(String, (String, String), Vec<u8>),
    Drop(String),
}

#[derive(Resource)]
struct Persist {
    known: BTreeMap<String, Parts>,
    reader: Connection,
    writer: Option<Sender<Vec<Change>>>,
    thread: Option<JoinHandle<()>>,
    since: f64,
    loaded: bool,
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(BUSY_LIMIT)?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(db)
}

fn store(db: &mut Connection, changes: &[Change]) -> rusqlite::Result<()> {
    let step = db.transaction()?;
    for change in changes {
        match change {
            Change::Put(owner, (part, slot), data) => {
                let sql = "INSERT OR REPLACE INTO saved VALUES (?1, ?2, ?3, ?4)";
                let row = params![owner, part, slot, data];
                step.prepare_cached(sql)?.execute(row)?;
            }
            Change::Drop(owner) => {
                let sql = "DELETE FROM saved WHERE owner = ?1";
                step.prepare_cached(sql)?.execute([owner])?;
            }
        }
    }
    step.pragma_update(None, "user_version", FORMAT)?;
    step.commit()
}

fn write_all(mut db: Connection, batches: &Receiver<Vec<Change>>) {
    let mut waiting = Vec::new();
    while let Ok(batch) = batches.recv() {
        waiting.extend(batch);
        match store(&mut db, &waiting) {
            Ok(()) => waiting.clear(),
            Err(e) => log::error!("could not save the world: {e}"),
        }
    }
    if !waiting.is_empty()
        && let Err(e) = store(&mut db, &waiting)
    {
        log::error!("the last changes were not saved: {e}");
    }
}

impl Persist {
    fn open(path: &Path) -> rusqlite::Result<Self> {
        let writer = connect(path)?;
        writer.execute_batch(TABLES)?;
        let reader = connect(path)?;
        let (sender, batches) = mpsc::channel();
        let thread = thread::spawn(move || write_all(writer, &batches));
        Ok(Persist {
            known: BTreeMap::new(),
            reader,
            writer: Some(sender),
            thread: Some(thread),
            since: 0.0,
            loaded: false,
        })
    }

    fn saved_before(&self) -> rusqlite::Result<bool> {
        let version = |row: &rusqlite::Row| row.get::<_, i64>(0);
        let format = self.reader.query_row("PRAGMA user_version", [], version)?;
        Ok(format > 0)
    }

    fn read(&mut self, owner: &str) -> rusqlite::Result<&Parts> {
        if !self.known.contains_key(owner) {
            let sql = "SELECT part, slot, data FROM saved WHERE owner = ?1";
            let mut query = self.reader.prepare_cached(sql)?;
            let rows =
                query.query_map([owner], |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?)))?;
            let parts = rows.collect::<rusqlite::Result<Parts>>()?;
            self.known.insert(owner.to_string(), parts);
        }
        Ok(&self.known[owner])
    }

    fn entities(&mut self) -> rusqlite::Result<Vec<String>> {
        let sql = "SELECT DISTINCT owner FROM saved WHERE owner LIKE 'entity %'";
        let mut query = self.reader.prepare(sql)?;
        query.query_map([], |row| row.get(0))?.collect()
    }

    fn keep(&mut self, owner: String, parts: Parts, whole: bool) -> Vec<Change> {
        let mut changes = Vec::new();
        let known = self.known.entry(owner.clone()).or_default();
        if whole && known.keys().any(|key| !parts.contains_key(key)) {
            known.clear();
            changes.push(Change::Drop(owner.clone()));
        }
        for (key, data) in parts {
            if known.get(&key) != Some(&data) {
                known.insert(key.clone(), data.clone());
                changes.push(Change::Put(owner.clone(), key, data));
            }
        }
        changes
    }

    fn write(&self, changes: Vec<Change>) {
        if !changes.is_empty()
            && let Some(writer) = &self.writer
        {
            writer.send(changes).ok();
        }
    }

    fn back_up(&self) -> rusqlite::Result<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let path = self.reader.path().unwrap_or(WORLD);
        let copy = format!("{path}.{}.bak", now.unwrap_or_default().as_secs());
        self.reader.execute("VACUUM INTO ?1", [&copy])?;
        Ok(copy)
    }
}

impl Drop for Persist {
    fn drop(&mut self) {
        self.writer = None;
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

fn part(kind: &Kind) -> &'static str {
    kind.shape.split_whitespace().next().unwrap_or(kind.shape)
}

fn keeps(kind: &Kind, slot: usize) -> bool {
    kind.always_saved || kind.saved.contains(&slot)
}

fn is_saved(kind: &Kind) -> bool {
    kind.always_saved || !kind.saved.is_empty()
}

fn collect(
    world: &World,
    net: &Net,
    e: Entity,
    scope: Scope,
    wants: impl Fn(u16, &Kind, usize) -> bool,
) -> Parts {
    let mut parts = Parts::new();
    let mut data = Encoded::default();
    for (index, kind) in net.kinds.iter().enumerate() {
        data.clear();
        if kind.scope != scope || (kind.encode)(world, e, &net.ids, &mut data).is_none() {
            continue;
        }
        for (slot, label) in kind.slots.iter().enumerate() {
            if wants(index as u16, kind, slot) {
                let key = (part(kind).to_string(), label.to_string());
                parts.insert(key, data.get(slot).to_vec());
            }
        }
    }
    parts
}

fn found(kind: &Kind, parts: &Parts) -> Vec<Slot> {
    let labels = kind.slots.iter().enumerate();
    let slots = labels.filter_map(|(index, label)| {
        let data = parts.get(&(part(kind).to_string(), label.to_string()))?;
        let data = data.clone();
        Some(Slot { index, data })
    });
    slots.collect()
}

fn complete(kind: &Kind, mut slots: Vec<Slot>) -> Option<Vec<Slot>> {
    let ids = EntityIds::default();
    for index in 0..kind.slots.len() {
        if slots.get(index).is_none_or(|slot| slot.index != index) {
            let mut w = BitWriter::new(&ids);
            if !(kind.blank)(index, &mut w) {
                return None;
            }
            let data = w.finish();
            slots.insert(index, Slot { index, data });
        }
    }
    Some(slots)
}

fn entity_id(owner: &str) -> Option<NetId> {
    let mut parts = owner.split(' ').skip(1);
    Some(NetId {
        player: parts.next()?.parse().ok()?,
        index: parts.next()?.parse().ok()?,
    })
}

pub(super) fn load_once(world: &mut World) {
    let Ok(persist) = world.resource_mut::<Persist>() else {
        return;
    };
    if persist.loaded {
        return;
    }
    persist.loaded = true;
    if let Err(e) = load(world) {
        log::error!("could not read the saved world: {e}");
        world.remove_resource::<Persist>();
    }
}

fn load(world: &mut World) -> rusqlite::Result<()> {
    let Ok(persist) = world.resource_mut::<Persist>() else {
        return Ok(());
    };
    if !persist.saved_before()? {
        return Ok(());
    }
    let shared = persist.read(WORLD)?.clone();
    let mut entities = Vec::new();
    for owner in persist.entities()? {
        if let Some(id) = entity_id(&owner) {
            entities.push((id, persist.read(&owner)?.clone()));
        }
    }
    let kinds = world
        .resource::<Net>()
        .map_or(Vec::new(), |n| n.kinds.clone());
    for kind in kinds
        .iter()
        .filter(|k| k.scope == Scope::Room && is_saved(k))
    {
        (kind.restore)(world, Entity::NONE, &found(kind, &shared));
    }
    let intact = scoped(world, |world, net| {
        forget_starting(world, net);
        revive(world, &kinds, &entities)
    });
    log::info!("restored the world with {} entities", entities.len());
    if !intact && let Ok(persist) = world.resource::<Persist>() {
        let copy = persist.back_up()?;
        log::error!("some saved data does not fit this build, the old save is in {copy}");
    }
    Ok(())
}

fn forget_starting(world: &mut World, net: &Net) {
    let mut data = Encoded::default();
    let shared = world.query::<(&Shared,)>().filter(|(_, s)| !s.avatar);
    let starting: Vec<Entity> = shared
        .map(|(e, _)| e)
        .filter(|&e| {
            let mut kinds = net.kinds.iter().filter(|k| k.scope == Scope::Entity);
            kinds.any(|kind| {
                data.clear();
                is_saved(kind) && (kind.encode)(world, e, &net.ids, &mut data).is_some()
            })
        })
        .collect();
    for e in starting {
        world.despawn(e);
    }
}

fn revive(world: &mut World, kinds: &[Kind], saved: &[(NetId, Parts)]) -> bool {
    let mut ids = EntityIds::default();
    let mut revived = Vec::new();
    for (id, parts) in saved {
        let e = world.spawn();
        let (owner, avatar) = (0, false);
        world.insert(e, Shared { owner, avatar });
        ids.link(e, *id);
        revived.push((e, parts));
    }
    let mut intact = true;
    let mut arrivals = Vec::new();
    for (e, parts) in revived {
        for kind in kinds.iter().filter(|k| k.scope == Scope::Entity) {
            let slots = found(kind, parts);
            if slots.is_empty() {
                continue;
            }
            let applied = complete(kind, slots).map(|slots| {
                let set = Incoming {
                    slots: &slots,
                    from: 0,
                    time: 0.0,
                    step: SAVE_EVERY,
                    settled: true,
                };
                (kind.apply)(world, e, &ids, &set)
            });
            match applied {
                Some(Ok(true)) => arrivals.push((kind.arrive, e)),
                Some(Ok(false)) => {}
                _ => intact = false,
            }
        }
        let known: BTreeSet<_> = kinds.iter().map(part).collect();
        intact &= parts.keys().all(|(part, _)| known.contains(part.as_str()));
    }
    for (arrive, e) in arrivals {
        if world.is_alive(e) {
            arrive(world, e);
        }
    }
    intact
}

pub(super) fn save_sometimes(world: &mut World, dt: f64) {
    let Ok(persist) = world.resource_mut::<Persist>() else {
        return;
    };
    persist.since += dt;
    if persist.since >= SAVE_EVERY {
        world.save_world();
    }
}

fn player_parts(world: &World, player: PlayerId) -> Option<(String, Parts)> {
    let net = world.resource::<Net>().ok()?;
    let account = net.accounts.get(&player)?;
    let waiting = net.restoring.get(&player);
    let mut parts = Parts::new();
    let avatars = net
        .shared()
        .filter(|(.., o, avatar)| *avatar && *o == player);
    for (_, e, ..) in avatars {
        let own = collect(world, net, e, Scope::Entity, |index, kind, slot| {
            keeps(kind, slot) && waiting.is_none_or(|w| !w.contains(&index))
        });
        for (key, data) in own {
            parts.entry(key).or_insert(data);
        }
    }
    Some((format!("player {account}"), parts))
}

pub(super) fn save_player(world: &mut World, player: PlayerId) {
    let parts = player_parts(world, player);
    if let Some((owner, parts)) = parts
        && let Ok(persist) = world.resource_mut::<Persist>()
    {
        let changes = persist.keep(owner, parts, false);
        persist.write(changes);
    }
}

pub(super) fn restore_player(world: &mut World, player: PlayerId, account: Account) {
    let Ok(persist) = world.resource_mut::<Persist>() else {
        return;
    };
    let parts = match persist.read(&format!("player {account}")) {
        Ok(parts) => parts.clone(),
        Err(e) => {
            log::error!("could not read player {account}, not saving them: {e}");
            if let Ok(net) = world.resource_mut::<Net>() {
                net.accounts.remove(&player);
            }
            return;
        }
    };
    let Ok(net) = world.resource_mut::<Net>() else {
        return;
    };
    let kinds = net.kinds.iter().enumerate();
    let kinds = kinds.filter(|(_, k)| k.scope == Scope::Entity && is_saved(k));
    let parts: Vec<Restore> = kinds
        .map(|(index, kind)| Restore {
            kind: index as u16,
            slots: found(kind, &parts),
        })
        .filter(|restore| !restore.slots.is_empty())
        .collect();
    let waiting = parts.iter().map(|p| p.kind).collect();
    net.restoring.insert(player, waiting);
    for restore in parts {
        world.send_to(player, restore);
    }
}

fn world_parts(world: &World) -> Option<Vec<(String, Parts, bool)>> {
    let net = world.resource::<Net>().ok()?;
    let room = collect(world, net, Entity::NONE, Scope::Room, |_, kind, slot| {
        keeps(kind, slot)
    });
    let mut all = vec![(WORLD.to_string(), room, false)];
    for (id, e, _, avatar) in net.shared() {
        if avatar || !world.is_alive(e) {
            continue;
        }
        let saved = net.kinds.iter().filter(|k| is_saved(k)).map(part);
        let saved: BTreeSet<_> = saved.collect();
        let parts = collect(world, net, e, Scope::Entity, |_, _, _| true);
        if parts.keys().any(|(part, _)| saved.contains(part.as_str())) {
            all.push((format!("entity {} {}", id.player, id.index), parts, true));
        }
    }
    let players = net.accounts.keys().filter_map(|&p| player_parts(world, p));
    all.extend(players.map(|(owner, parts)| (owner, parts, false)));
    Some(all)
}

impl World {
    pub fn persist(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let persist = Persist::open(path.as_ref()).map_err(|e| e.to_string())?;
        self.insert_resource(persist);
        Ok(())
    }

    pub fn save_world(&mut self) {
        if !self.is_server() {
            return;
        }
        let Some(all) = world_parts(self) else {
            return;
        };
        let Ok(persist) = self.resource_mut::<Persist>() else {
            return;
        };
        persist.since = 0.0;
        let current: BTreeSet<&String> = all.iter().map(|(owner, ..)| owner).collect();
        let gone = persist.known.keys().filter(|k| k.starts_with("entity "));
        let gone: Vec<String> = gone.filter(|k| !current.contains(k)).cloned().collect();
        let mut changes = Vec::new();
        for owner in gone {
            persist.known.remove(&owner);
            changes.push(Change::Drop(owner));
        }
        for (owner, parts, whole) in all {
            changes.extend(persist.keep(owner, parts, whole));
        }
        persist.write(changes);
    }

    pub fn close_save(&mut self) {
        self.save_world();
        self.remove_resource::<Persist>();
    }
}
