use std::collections::BTreeMap;

use super::account::{Account, Restore, greet, restore_pending};
use super::area::{Cell, Spot, cell_at, gaze, spot_of};
use super::connection::{Address, Outcome, Retry};
use super::delta::Bases;
use super::kind::{Clocks, Encoded, Incoming, Kind, Scope};
use super::room::newer;
use super::transport::Line;
use super::wire::{Batch, Op, PeerKey, ROOM, Slot};
use super::{
    Arrival, Channel, Conditions, EntityIds, Failure, NetConfig, NetError, NetId, PlayerId,
    Transport,
};
use crate::ecs::{Children, Component, Entity, Puppet, RenderOffset, Resource, Transform, World};
use crate::rng::Rng;

const UNRELIABLE_BYTES: usize = 1000;
const OP_BYTES: usize = 12;
const STOP_SENDS: u8 = 3;
const HEARD_EVERY: f64 = 0.25;
const REBASE_EVERY: f64 = 1.0;
const GROWTH: usize = 4;

#[derive(Component, Clone, Copy, Debug)]
pub struct Shared {
    pub(super) owner: PlayerId,
    pub(super) avatar: bool,
}

impl Shared {
    pub fn owner(&self) -> PlayerId {
        self.owner
    }
}

#[derive(Default)]
struct Sent {
    bases: Bases,
    used: Option<(u16, usize)>,
    slots: Encoded,
    unsettled: u8,
    smooth: (PlayerId, u32),
}

struct Known {
    entity: Entity,
    owner: PlayerId,
    avatar: bool,
    announced: bool,
    taking: u32,
    spot: Option<Spot>,
    resend: bool,
    parts: Vec<Option<Sent>>,
}

impl Known {
    fn sent(&mut self, kind: u16) -> &mut Option<Sent> {
        let kind = kind as usize;
        if self.parts.len() <= kind {
            self.parts.resize_with(kind + 1, || None);
        }
        &mut self.parts[kind]
    }

    fn forget(&mut self, kind: u16) -> bool {
        self.sent(kind).take().is_some()
    }
}

pub(super) type Local = Box<dyn FnOnce(&mut World)>;
pub(super) type Deliver = fn(&mut World, &[u8], PlayerId);

#[derive(Default)]
pub(super) struct Simulated {
    pub conditions: Conditions,
    up: Line,
    down: Line,
    rng: Rng,
}

#[derive(Resource, Default)]
pub(super) struct Net {
    pub kinds: Vec<Kind>,
    pub messages: Vec<(&'static str, Deliver)>,
    pub joined: Vec<fn(&mut World)>,
    pub transport: Option<Box<dyn Transport>>,
    pub me: PlayerId,
    pub leader: PlayerId,
    pub players: Vec<PlayerId>,
    pub server_id: PlayerId,
    pub host: PlayerId,
    pub ids: EntityIds,
    pub config: NetConfig,
    pub clocks: Clocks,
    pub local: Vec<Local>,
    pub outgoing: Vec<Op>,
    pub takes: Vec<Op>,
    pub simulated: Option<Simulated>,
    pub code: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    pub server: Option<super::RoomServer>,
    pub address: Option<Address>,
    pub retry: Option<Retry>,
    pub failure: Option<Failure>,
    early: Option<Arrival>,
    peer_key: Option<PeerKey>,
    view: Option<Cell>,
    pub greeted: PlayerId,
    pub restored: bool,
    pub pending: Vec<Restore>,
    pub accounts: BTreeMap<PlayerId, Account>,
    #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
    pub restoring: BTreeMap<PlayerId, Vec<u16>>,
    entities: BTreeMap<NetId, Known>,
    arrivals: Vec<(u16, Entity)>,
    next_index: u32,
    since_send: f64,
    since_heard: f64,
    tick: u32,
    scratch: Encoded,
}

impl Net {
    pub fn lost(&self) -> bool {
        self.transport.as_ref().is_some_and(|t| !t.is_open())
    }

    pub fn online(&self) -> bool {
        self.me != 0
    }

    pub fn message_shapes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.messages.iter().map(|(shape, _)| *shape)
    }

    pub fn leads(&self) -> bool {
        self.leader == self.me && (self.online() || self.transport.is_none())
    }

    pub fn shared(&self) -> impl Iterator<Item = (NetId, Entity, PlayerId, bool)> + '_ {
        let entities = self.entities.iter().filter(|(id, _)| **id != ROOM);
        entities.map(|(&id, known)| (id, known.entity, known.owner, known.avatar))
    }

    pub fn resend(&mut self, e: Entity) {
        let id = self.ids.net(e);
        if let Some(known) = id.and_then(|id| self.entities.get_mut(&id)) {
            known.resend = true;
        }
    }

    fn forget_dead(&mut self, world: &World) {
        let me = self.me;
        let ids = &mut self.ids;
        self.entities.retain(|id, known| {
            let gone = *id != ROOM && known.owner != me && !world.is_alive(known.entity);
            if gone {
                ids.unlink(known.entity);
            }
            !gone
        });
    }

    fn know(&mut self, id: NetId, entity: Entity, owner: PlayerId, avatar: bool) {
        let known = Known {
            entity,
            owner,
            avatar,
            announced: owner != self.me || id == ROOM,
            taking: 0,
            spot: None,
            resend: false,
            parts: Vec::new(),
        };
        self.entities.insert(id, known);
        if id != ROOM {
            self.ids.link(entity, id);
        }
    }

    pub fn publish(&mut self, e: Entity, avatar: bool) {
        if !self.online() || self.ids.net(e).is_some() {
            return;
        }
        self.next_index += 1;
        let id = NetId {
            player: self.me,
            index: self.next_index,
        };
        self.know(id, e, self.me, avatar);
    }

    pub fn take(&mut self, world: &mut World, e: Entity) {
        let Some(id) = self.ids.net(e) else {
            return;
        };
        let Some(known) = self.entities.get_mut(&id) else {
            return;
        };
        if known.owner == self.me || known.avatar {
            return;
        }
        known.taking += 1;
        self.takes.push(Op::Own { id, owner: self.me });
        self.set_owner(world, id, self.me);
    }

    fn set_owner(&mut self, world: &mut World, id: NetId, owner: PlayerId) {
        if id == ROOM {
            self.leader = owner;
        }
        let Some(known) = self.entities.get_mut(&id) else {
            return;
        };
        known.owner = owner;
        known.resend = owner == self.me;
        known.spot = None;
        let e = known.entity;
        if !world.is_alive(e) {
            return;
        }
        if let Some(shared) = world.get_mut::<Shared>(e) {
            shared.owner = owner;
        }
        if owner == self.me {
            world.remove::<Puppet>(e);
            for kind in self.kinds.iter().filter(|k| k.scope == Scope::Entity) {
                (kind.settle)(world, e);
            }
        } else {
            make_puppet(world, e);
        }
    }

    fn welcome(&mut self, world: &mut World, me: PlayerId, players: Vec<PlayerId>, first: bool) {
        self.me = me;
        self.players = players;
        let shared: Vec<_> = world
            .query::<(&Shared,)>()
            .map(|(e, shared)| (e, shared.avatar))
            .collect();
        for (e, avatar) in shared {
            if !first && !avatar {
                world.despawn(e);
                continue;
            }
            if let Some(shared) = world.get_mut::<Shared>(e) {
                shared.owner = me;
            }
            self.publish(e, avatar);
        }
    }

    pub fn close(&mut self, world: &mut World) {
        let me = self.me;
        for known in std::mem::take(&mut self.entities).into_values() {
            if known.owner != me {
                world.despawn(known.entity);
            } else if let Some(shared) = world.get_mut::<Shared>(known.entity) {
                shared.owner = 0;
            }
        }
        *self = Net {
            kinds: std::mem::take(&mut self.kinds),
            messages: std::mem::take(&mut self.messages),
            joined: std::mem::take(&mut self.joined),
            local: std::mem::take(&mut self.local),
            simulated: self.simulated.as_ref().map(|s| Simulated {
                conditions: s.conditions,
                ..Simulated::default()
            }),
            ..Net::default()
        };
    }

    fn resume(&mut self, world: &mut World, transport: Box<dyn Transport>, first: Arrival) {
        let me = self.me;
        let others = self
            .shared()
            .filter(|(.., owner, avatar)| *owner != me && !avatar);
        let others: Vec<NetId> = others.map(|(id, ..)| id).collect();
        for id in others {
            self.set_owner(world, id, me);
        }
        let restored = self.restored && self.pending.is_empty();
        let (next_index, config) = (self.next_index, self.config);
        let clocks = self.clocks.restart();
        let (address, code) = (self.address.take(), self.code.take());
        #[cfg(not(target_arch = "wasm32"))]
        let server = self.server.take();
        self.close(world);
        self.restored = restored;
        self.next_index = next_index;
        self.config = config;
        self.clocks = clocks;
        self.address = address;
        self.code = code;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.server = server;
        }
        self.transport = Some(transport);
        self.early = Some(first);
    }

    fn apply(
        &mut self,
        world: &mut World,
        channel: Channel,
        (from, tick): (PlayerId, u32),
        op: Op,
    ) -> Result<(), NetError> {
        match op {
            Op::Welcome {
                you,
                players,
                server,
                first,
            } => {
                self.server_id = server;
                if server == you {
                    log::info!("serving the room, {} players", players.len());
                }
                self.welcome(world, you, players, first);
            }
            Op::Server(server) => self.server_id = server,
            Op::Host(host) => self.host = host,
            Op::Kick(_) => {}
            Op::PlayerJoined(player) => {
                self.players.push(player);
                self.peer_key = None;
            }
            Op::PlayerLeft(player) => {
                self.players.retain(|p| *p != player);
                if let Some(transport) = &mut self.transport {
                    transport.forget(player);
                }
            }
            Op::Peer { by, id } => {
                if let Some(transport) = &mut self.transport {
                    transport.introduce(by, id);
                }
            }
            Op::Spawn {
                id, owner, avatar, ..
            } => {
                if self.entities.contains_key(&id) {
                    return Ok(());
                }
                if id == ROOM {
                    self.know(id, Entity::NONE, owner, false);
                    self.set_owner(world, id, owner);
                    return Ok(());
                }
                let e = world.spawn();
                world.insert(e, Shared { owner, avatar });
                make_puppet(world, e);
                self.know(id, e, owner, avatar);
                if owner == self.me {
                    self.set_owner(world, id, owner);
                }
            }
            Op::Despawn(id) => {
                if let Some(known) = self.entities.remove(&id) {
                    self.ids.unlink(known.entity);
                    let has_children = world.has::<Children>(known.entity);
                    world.despawn(known.entity);
                    if has_children {
                        self.forget_dead(world);
                    }
                }
            }
            Op::Own { id, owner } => {
                let Some(known) = self.entities.get_mut(&id) else {
                    return Ok(());
                };
                if known.taking == 0 {
                    self.set_owner(world, id, owner);
                } else if owner == self.me {
                    known.taking -= 1;
                }
            }
            Op::Set { id, kind, slots } => {
                return self.set(world, channel, (from, tick), (id, kind), slots);
            }
            Op::Move {
                id,
                kind,
                base,
                patch,
            } => {
                let known = self.entities.get_mut(&id);
                let part = known.and_then(|known| known.sent(kind).as_ref());
                if let Some(data) = part.and_then(|part| part.bases.resolve(base, &patch)) {
                    let slots = vec![Slot { index: 0, data }];
                    return self.set(world, channel, (from, tick), (id, kind), slots);
                }
            }
            Op::Bases { id, kind, bases } => {
                let known = self.entities.get_mut(&id);
                if let Some(part) = known.and_then(|known| known.sent(kind).as_mut()) {
                    for base in &bases {
                        part.bases.push(0.0, base);
                    }
                }
            }
            Op::Watchers(players) => {
                if let Some(transport) = &mut self.transport {
                    transport.watched_by(players);
                }
            }
            Op::Lane(name) => {
                if let Some(transport) = &mut self.transport {
                    transport.open_lane(&name);
                }
            }
            Op::Place { .. } | Op::View(_) => {}
            Op::Remove { id, kind } => {
                let Some(known) = self.entities.get_mut(&id).filter(|k| k.taking == 0) else {
                    return Ok(());
                };
                known.forget(kind);
                if known.entity == Entity::NONE || world.is_alive(known.entity) {
                    let kind = self.kinds.get(kind as usize);
                    (kind.ok_or(NetError::InvalidData)?.remove)(world, known.entity);
                }
            }
            Op::Heard { by, of, offset } if of == self.me => self.clocks.heard(by, offset),
            Op::Heard { .. } => {}
            Op::Message { .. } => {}
        }
        Ok(())
    }

    fn set(
        &mut self,
        world: &mut World,
        channel: Channel,
        sender: (PlayerId, u32),
        (id, index): (NetId, u16),
        mut slots: Vec<Slot>,
    ) -> Result<(), NetError> {
        let kind = *self
            .kinds
            .get(index as usize)
            .filter(|k| (k.scope == Scope::Room) == (id == ROOM))
            .ok_or(NetError::InvalidData)?;
        let Some(known) = self.entities.get_mut(&id) else {
            return Ok(());
        };
        let e = known.entity;
        let has = known.sent(index).is_some();
        let ignored = (known.taking > 0 || known.owner == self.me) && has
            || channel == Channel::Unreliable && (!has || known.owner != sender.0)
            || id != ROOM && !world.is_alive(e);
        if ignored {
            return Ok(());
        }
        let part = known.sent(index).get_or_insert_default();
        let base = slots.iter().find(|s| s.index == 0);
        if let Some(base) = base.filter(|_| channel == Channel::Reliable) {
            part.bases.push(0.0, &base.data);
        }
        if has && !newer(sender, part.smooth) {
            slots.retain(|s| s.index > 0);
        }
        if slots.iter().any(|s| s.index == 0) {
            part.smooth = sender;
        }
        let incoming = Incoming {
            slots: &slots,
            from: sender.0,
            time: self.config.time(sender.1),
            step: self.config.step(),
            settled: channel == Channel::Reliable,
        };
        if (kind.apply)(world, e, &self.ids, &incoming)? {
            self.arrivals.push((index, e));
        }
        Ok(())
    }

    fn collect(&mut self, world: &World) -> (Vec<Op>, Vec<Op>) {
        let (mut steady, mut moving) = (Vec::new(), Vec::new());
        let mut dead = Vec::new();
        let now = self.clocks.now;
        for (&id, known) in &mut self.entities {
            if id != ROOM && !world.is_alive(known.entity) {
                dead.push((id, known.entity, known.announced));
            } else if !known.announced {
                known.announced = true;
                let spot = spot_of(world, known.entity, &self.ids, &self.config);
                known.spot = Some(spot);
                steady.push(Op::Spawn {
                    id,
                    owner: self.me,
                    avatar: known.avatar,
                    spot,
                });
            }
        }
        steady.append(&mut self.takes);
        for (&id, known) in &mut self.entities {
            let gone = id != ROOM && !world.is_alive(known.entity);
            if known.owner != self.me || gone {
                continue;
            }
            if self.config.sight.is_some() && id != ROOM {
                let spot = spot_of(world, known.entity, &self.ids, &self.config);
                if known.spot != Some(spot) {
                    known.spot = Some(spot);
                    steady.push(Op::Place { id, spot });
                }
            }
            for (index, kind) in self.kinds.iter().enumerate() {
                if (kind.scope == Scope::Room) != (id == ROOM) {
                    continue;
                }
                let current = &mut self.scratch;
                current.clear();
                let present = (kind.encode)(world, known.entity, &self.ids, current).is_some();
                let kind = index as u16;
                if !present {
                    if known.forget(kind) {
                        steady.push(Op::Remove { id, kind });
                    }
                    continue;
                };
                let resend = known.resend;
                let sent = known.sent(kind);
                let full = resend || sent.is_none();
                let sent = sent.get_or_insert_default();
                let slots: Vec<Slot> = if full {
                    sent.unsettled = 0;
                    (0..current.len()).map(|i| current.slot(i)).collect()
                } else {
                    let stopped = sent.unsettled == 1;
                    let moved = sent.slots.get(0) != current.get(0);
                    sent.unsettled = match moved {
                        true => STOP_SENDS,
                        false => sent.unsettled.saturating_sub(1),
                    };
                    if sent.unsettled > 0 {
                        let smooth = current.get(0);
                        moving.push(match sent.bases.patch(now, smooth) {
                            Some((base, patch)) => {
                                let least = sent.used.filter(|(used, _)| *used == base);
                                let least = least.map_or(patch.len(), |(_, least)| least);
                                sent.used = Some((base, least.min(patch.len())));
                                let grown = patch.len() >= least + GROWTH;
                                if grown && sent.bases.age(now) >= REBASE_EVERY {
                                    sent.bases.push(now, smooth);
                                    let bases = vec![smooth.to_vec()];
                                    steady.push(Op::Bases { id, kind, bases });
                                }
                                Op::Move {
                                    id,
                                    kind,
                                    base,
                                    patch,
                                }
                            }
                            None => {
                                if sent.bases.age(now) >= REBASE_EVERY {
                                    sent.bases.push(now, smooth);
                                    let bases = vec![smooth.to_vec()];
                                    steady.push(Op::Bases { id, kind, bases });
                                }
                                let slots = vec![current.slot(0)];
                                Op::Set { id, kind, slots }
                            }
                        });
                    }
                    let changed = |i: &usize| match i {
                        0 => stopped && !moved,
                        i => sent.slots.get(*i) != current.get(*i),
                    };
                    let changed = (0..current.len()).filter(changed);
                    changed.map(|i| current.slot(i)).collect()
                };
                if let Some(first) = slots.first().filter(|s| s.index == 0) {
                    sent.bases.push(now, &first.data);
                }
                std::mem::swap(&mut sent.slots, current);
                if !slots.is_empty() {
                    steady.push(Op::Set { id, kind, slots });
                }
            }
            known.resend = false;
        }
        steady.append(&mut self.outgoing);
        for (id, e, announced) in dead {
            self.entities.remove(&id);
            self.ids.unlink(e);
            if announced {
                steady.push(Op::Despawn(id));
            }
        }
        (steady, moving)
    }

    fn look_around(&mut self, world: &World, steady: &mut Vec<Op>) {
        let Some(sight) = self.config.sight else {
            return;
        };
        let mut mine = self
            .shared()
            .filter(|(_, _, o, avatar)| *avatar && *o == self.me);
        let avatar = || mine.find_map(|(_, e, ..)| Some(world.get::<Transform>(e)?.position));
        let view = gaze(world).or_else(avatar).map(|at| cell_at(at, sight));
        drop(mine);
        if view != self.view {
            self.view = view;
            steady.extend(view.map(Op::View));
        }
    }

    pub fn send(&mut self, world: &World) {
        self.since_send += world.dt() as f64;
        let step = self.config.step();
        let steps = (self.since_send / step + 1e-3).floor();
        if steps < 1.0 {
            return;
        }
        self.since_send -= steps * step;
        self.tick = self.config.tick(self.clocks.now);
        if !self.online() || self.retry.is_some() {
            return;
        }
        if let Some(transport) = &mut self.transport {
            let others = self.players.iter().filter(|p| **p != self.me).count();
            transport.meet(self.me, others, self.server_id != 0);
            let key = transport.peer_key();
            if key != self.peer_key {
                self.peer_key = key;
                let by = self.me;
                self.outgoing.extend(key.map(|id| Op::Peer { by, id }));
            }
        }
        let (mut steady, mut moving) = self.collect(world);
        self.look_around(world, &mut steady);
        self.since_heard += steps * step;
        if self.since_heard >= HEARD_EVERY {
            self.since_heard = 0.0;
            let server = Some(self.server_id).filter(|s| *s != 0);
            let all = self.players.iter().copied().chain(server);
            let nearby = self.config.sight.is_some();
            let clocks = &self.clocks;
            let others = all.filter(|p| *p != self.me && (!nearby || clocks.hears(*p)));
            moving.extend(others.map(|of| Op::Heard {
                by: self.me,
                of,
                offset: self.clocks.offset(of),
            }));
        }
        self.transmit(Channel::Reliable, steady);
        let mut packet = Vec::new();
        let mut size = 0;
        for op in moving {
            let bytes = OP_BYTES + op_bytes(&op);
            if size + bytes > UNRELIABLE_BYTES {
                self.transmit(Channel::Unreliable, std::mem::take(&mut packet));
                size = 0;
            }
            size += bytes;
            packet.push(op);
        }
        self.transmit(Channel::Unreliable, packet);
    }

    fn transmit(&mut self, channel: Channel, ops: Vec<Op>) {
        if ops.is_empty() {
            return;
        }
        let batch = Batch {
            from: self.me,
            tick: self.tick,
            ops,
        };
        let bytes = batch.encode();
        let now = self.clocks.now;
        match (&mut self.simulated, &mut self.transport) {
            (Some(s), _) => s.up.push(now, s.conditions, &mut s.rng, channel, bytes),
            (None, Some(transport)) => transport.send(channel, bytes),
            (None, None) => {}
        }
    }
}

fn op_bytes(op: &Op) -> usize {
    match op {
        Op::Move { patch, .. } => patch.len() * 9 / 8 + 4,
        Op::Set { slots, .. } => slots.iter().map(|s| s.data.len() * 9 / 8 + 2).sum(),
        _ => 0,
    }
}

fn make_puppet(world: &mut World, e: Entity) {
    world.insert(e, Puppet);
    world.remove::<RenderOffset>(e);
}

pub(super) fn scoped<R>(world: &mut World, f: impl FnOnce(&mut World, &mut Net) -> R) -> R {
    let mut net = world.remove_resource::<Net>().unwrap_or_default();
    let result = f(world, &mut net);
    world.insert_resource(net);
    result
}

fn genuine(
    entities: &BTreeMap<NetId, Known>,
    direct: Option<PlayerId>,
    mut batch: Batch,
) -> Option<Batch> {
    let Some(player) = direct else {
        return Some(batch);
    };
    batch.ops.retain(|op| match op {
        Op::Set { id, slots, .. } => {
            let known = entities.get(id);
            known.is_some_and(|k| k.owner == player) && slots.iter().all(|s| s.index == 0)
        }
        Op::Move { id, .. } => entities.get(id).is_some_and(|k| k.owner == player),
        Op::Heard { by, .. } => *by == player,
        _ => false,
    });
    (batch.from == player).then_some(batch)
}

fn next_packet(net: &mut Net) -> Option<Arrival> {
    if let Some(first) = net.early.take() {
        return Some(first);
    }
    let transport = net.transport.as_mut()?;
    let Some(s) = &mut net.simulated else {
        return transport.receive();
    };
    let now = net.clocks.now;
    while let Some(flight) = s.up.pop(now) {
        transport.send(flight.channel, flight.bytes);
    }
    while let Some(a) = transport.receive() {
        let batch = Batch::decode(&a.bytes).ok();
        let checked = batch.and_then(|batch| genuine(&net.entities, a.direct, batch));
        let Some(bytes) = checked.map(|batch| batch.encode()) else {
            continue;
        };
        let at = now - a.age;
        s.down.push(at, s.conditions, &mut s.rng, a.channel, bytes);
    }
    s.down.pop(now).map(|f| Arrival {
        direct: None,
        channel: f.channel,
        bytes: f.bytes,
        age: now - f.due,
    })
}

fn run_arrivals(world: &mut World) -> crate::ecs::SysResult {
    let net = world.resource_mut::<Net>()?;
    let arrivals: Vec<_> = std::mem::take(&mut net.arrivals)
        .into_iter()
        .map(|(kind, e)| (net.kinds[kind as usize].arrive, e))
        .collect();
    for (arrive, e) in arrivals {
        if world.is_alive(e) {
            arrive(world, e);
        }
    }
    Ok(())
}

fn mend(world: &mut World, dt: f64) -> bool {
    let limit = world.net_config().reconnect_for;
    let Ok(net) = world.resource_mut::<Net>() else {
        return false;
    };
    let (Some(retry), Some(address)) = (&mut net.retry, &net.address) else {
        return false;
    };
    match retry.step(dt, limit, address) {
        Outcome::Waiting => return false,
        Outcome::GaveUp(failure) => {
            world.fail(failure);
            return false;
        }
        Outcome::Back(transport, first) => {
            log::info!("back in the room");
            scoped(world, |world, net| net.resume(world, transport, first));
        }
    }
    true
}

fn lose(world: &mut World) {
    let patient = world.net_config().reconnect_for > 0.0;
    let Ok(net) = world.resource_mut::<Net>() else {
        return;
    };
    let refused = net.transport.as_ref().and_then(|t| t.failure());
    if patient && refused.is_none() && net.online() && net.address.is_some() {
        log::warn!("lost the connection to the room, trying again");
        net.transport = None;
        net.retry = Some(Retry::default());
        return;
    }
    let usual = match net.online() {
        true => Failure::Lost,
        false => Failure::Unreachable,
    };
    world.fail(refused.unwrap_or(usual));
}

pub(super) fn receive(world: &mut World) -> crate::ecs::SysResult {
    #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
    super::persist::load_once(world);
    let dt = world.dt() as f64;
    let max_prediction = world.net_config().max_prediction;
    let net = world.resource_mut::<Net>()?;
    let lost = net.lost();
    net.clocks.max_prediction = max_prediction;
    net.clocks.advance(dt);
    for deliver in std::mem::take(&mut net.local) {
        deliver(world);
    }
    let resumed = world.is_reconnecting();
    if resumed && !mend(world, dt) {
        return Ok(());
    }
    while let Some(Arrival {
        channel,
        bytes,
        age,
        direct,
    }) = next_packet(world.resource_mut::<Net>()?)
    {
        let batch = match Batch::decode(&bytes) {
            Ok(batch) => batch,
            Err(e) => {
                log::warn!("dropped a network message: {e}");
                continue;
            }
        };
        let entities = &world.resource::<Net>()?.entities;
        let Some(batch) = genuine(entities, direct, batch) else {
            continue;
        };
        let sender = (batch.from, batch.tick);
        if batch.tick > 0 {
            let net = world.resource_mut::<Net>()?;
            let time = net.config.time(batch.tick);
            net.clocks.observe(batch.from, channel, time, age);
            let moves = |op: &Op| matches!(op, Op::Set { .. } | Op::Move { .. });
            if batch.ops.iter().any(moves) {
                net.clocks.notice(batch.from);
            }
        }
        let mut joined = false;
        for op in batch.ops {
            if let Op::Kick(_) = op {
                world.fail(Failure::Kicked);
                return Ok(());
            }
            joined |= matches!(op, Op::Welcome { .. });
            if let Op::Message { kind, data, .. } = &op {
                run_arrivals(world)?;
                match world.resource::<Net>()?.messages.get(*kind as usize) {
                    Some((_, deliver)) => deliver(world, data, sender.0),
                    None => log::warn!("unknown network message {kind}"),
                }
                continue;
            }
            if let Op::PlayerLeft(player) = op {
                #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
                super::persist::save_player(world, player);
                world.resource_mut::<Net>()?.accounts.remove(&player);
            }
            if let Err(e) = scoped(world, |world, net| net.apply(world, channel, sender, op)) {
                log::warn!("ignored a network change: {e}");
            }
        }
        run_arrivals(world)?;
        if joined && !resumed {
            for hook in world.resource::<Net>()?.joined.clone() {
                hook(world);
            }
        }
    }
    #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
    if lost {
        world.save_world();
    }
    if lost {
        lose(world);
        return Ok(());
    }
    scoped(world, |world, net| {
        for kind in &net.kinds {
            (kind.advance)(world, &net.clocks);
        }
    });
    greet(world);
    restore_pending(world);
    #[cfg(all(feature = "persist", not(target_arch = "wasm32")))]
    super::persist::save_sometimes(world, dt);
    Ok(())
}

pub(super) fn send(world: &mut World) -> crate::ecs::SysResult {
    scoped(world, |world, net| net.send(world));
    Ok(())
}
