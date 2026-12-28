use std::fmt;

use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::session::{Net, scoped};
use super::wire::Slot;
use super::{Multiplayer, PlayerId};
use crate::ecs::{Entity, Resource, World};
use crate::storage;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Account([u8; 16]);

impl Account {
    fn of(secret: &[u8; 16]) -> Self {
        let digest = Sha256::digest(secret);
        Account(std::array::from_fn(|i| digest[i]))
    }
}

impl fmt::Display for Account {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

#[derive(Multiplayer)]
struct Introduction {
    secret: [u8; 16],
    restored: bool,
}

#[derive(Multiplayer)]
pub(super) struct Restore {
    pub kind: u16,
    pub slots: Vec<Slot>,
}

#[derive(Multiplayer)]
struct Restored(u16);

#[derive(Resource)]
struct Secret([u8; 16]);

#[derive(Resource, Default)]
struct OnRestored(Vec<fn(&mut World)>);

pub(super) fn install(world: &mut World) {
    world.on_message::<Introduction>(meet);
    world.on_message::<Restore>(|world, restore, from| {
        if let Ok(net) = world.resource_mut::<Net>()
            && from == net.server_id
        {
            net.pending.push(restore);
        }
    });
    world.on_message::<Restored>(|_world, Restored(_kind), _from| {
        #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
        if let Ok(net) = _world.resource_mut::<Net>()
            && let Some(waiting) = net.restoring.get_mut(&_from)
        {
            waiting.retain(|kind| *kind != _kind);
        }
    });
}

fn secret(world: &mut World) -> [u8; 16] {
    if let Ok(secret) = world.resource::<Secret>() {
        return secret.0;
    }
    let file = world.net_config().player_key;
    let kept = file.and_then(storage::read);
    let kept = kept.and_then(|text| Uuid::parse_str(text.trim()).ok());
    let id = kept.unwrap_or_else(|| {
        let id = Uuid::new_v4();
        if let Some(Err(e)) = file.map(|file| storage::write(file, &id.to_string())) {
            log::error!("could not keep the player key, progress will be lost: {e}");
        }
        id
    });
    world.insert_resource(Secret(id.into_bytes()));
    id.into_bytes()
}

pub(super) fn new_session() -> String {
    Uuid::new_v4().simple().to_string()
}

pub(super) fn visitor(world: &mut World, room: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(secret(world));
    digest.update(room);
    let digest = digest.finalize();
    let half = Account(std::array::from_fn(|i| digest[i]));
    half.to_string()
}

pub(super) fn greet(world: &mut World) {
    let Ok(net) = world.resource_mut::<Net>() else {
        return;
    };
    let server = net.server_id;
    if !net.online() || server == net.greeted {
        return;
    }
    let restored = net.restored && net.pending.is_empty();
    net.greeted = server;
    net.pending.clear();
    if server != 0 && server != net.me {
        net.restored = true;
        let secret = secret(world);
        world.send_to(server, Introduction { secret, restored });
    }
}

fn meet(world: &mut World, hello: Introduction, from: PlayerId) {
    if !world.is_server() {
        return;
    }
    let account = Account::of(&hello.secret);
    if let Ok(net) = world.resource_mut::<Net>() {
        let older = net
            .accounts
            .iter()
            .find(|(p, a)| **a == account && **p != from);
        if let Some(older) = older.map(|(p, _)| *p) {
            log::warn!("player {from} took over the account of player {older}");
            #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
            super::persist::save_player(world, older);
        }
    }
    if let Ok(net) = world.resource_mut::<Net>() {
        net.accounts.retain(|_, a| *a != account);
        net.accounts.insert(from, account);
    }
    #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
    if !hello.restored {
        super::persist::restore_player(world, from, account);
    }
}

pub(super) fn restore_pending(world: &mut World) {
    let Ok(net) = world.resource_mut::<Net>() else {
        return;
    };
    if net.pending.is_empty() {
        return;
    }
    let server = net.server_id;
    let me = net.me;
    let avatars: Vec<Entity> = net
        .shared()
        .filter(|(_, _, owner, avatar)| *avatar && *owner == me)
        .map(|(_, e, ..)| e)
        .collect();
    let mut done = Vec::new();
    scoped(world, |world, net| {
        let pending = std::mem::take(&mut net.pending);
        for entry in pending {
            let Some(kind) = net.kinds.get(entry.kind as usize) else {
                continue;
            };
            let restore = kind.restore;
            let found = avatars.iter().find(|e| restore(world, **e, &entry.slots));
            match found {
                Some(&e) => {
                    net.resend(e);
                    done.push(entry.kind);
                }
                None => net.pending.push(entry),
            }
        }
    });
    if done.is_empty() {
        return;
    }
    for kind in done {
        world.send_to(server, Restored(kind));
    }
    for run in world
        .resource::<OnRestored>()
        .map_or(Vec::new(), |r| r.0.clone())
    {
        run(world);
    }
}

impl World {
    pub fn account(&self, player: PlayerId) -> Option<Account> {
        let net = self.resource::<Net>().ok()?;
        if player == net.me
            && let Ok(secret) = self.resource::<Secret>()
        {
            return Some(Account::of(&secret.0));
        }
        net.accounts.get(&player).copied()
    }

    pub fn on_restored(&mut self, run: fn(&mut World)) {
        if self.resource::<OnRestored>().is_err() {
            self.insert_resource(OnRestored::default());
        }
        if let Ok(hooks) = self.resource_mut::<OnRestored>() {
            hooks.0.push(run);
        }
    }
}
