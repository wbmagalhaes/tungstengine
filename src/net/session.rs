use std::collections::BTreeMap;

use super::kind::{Clocks, Incoming, Kind, Scope};
use super::room::newer;
use super::transport::Line;
use super::wire::{Batch, Op, ROOM, Slot, numbered};
use super::{Channel, Conditions, EntityIds, NetConfig, NetError, NetId, PlayerId, Transport};
use crate::ecs::{Component, Entity, Puppet, RenderOffset, Resource, World};
use crate::rng::Rng;

const UNRELIABLE_BYTES: usize = 1000;
const OP_BYTES: usize = 12;
const HEARD_EVERY: f64 = 0.25;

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
    slots: Vec<Vec<u8>>,
    moving: bool,
    smooth: (PlayerId, u32),
}

struct Known {
    entity: Entity,
    owner: PlayerId,
    avatar: bool,
    announced: bool,
    taking: u32,
    resend: bool,
    parts: BTreeMap<u16, Sent>,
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
    pub ids: EntityIds,
    pub config: NetConfig,
    pub clocks: Clocks,
    pub local: Vec<Local>,
    pub outgoing: Vec<Op>,
    pub takes: Vec<Op>,
    pub simulated: Option<Simulated>,
    #[cfg(not(target_arch = "wasm32"))]
    pub server: Option<super::RoomServer>,
    entities: BTreeMap<NetId, Known>,
    arrivals: Vec<(u16, Entity)>,
    next_index: u32,
    since_send: f64,
    since_heard: f64,
    tick: u32,
}

impl Net {
    pub fn online(&self) -> bool {
        self.me != 0
    }

    pub fn message_shapes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.messages.iter().map(|(shape, _)| *shape)
    }

    pub fn leads(&self) -> bool {
        self.leader == self.me && (self.online() || self.transport.is_none())
    }

    fn know(&mut self, id: NetId, entity: Entity, owner: PlayerId, avatar: bool) {
        let known = Known {
            entity,
            owner,
            avatar,
            announced: owner != self.me || id == ROOM,
            taking: 0,
            resend: false,
            parts: BTreeMap::new(),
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
        if known.owner == self.me {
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
                first,
            } => self.welcome(world, you, players, first),
            Op::PlayerJoined(player) => self.players.push(player),
            Op::PlayerLeft(player) => self.players.retain(|p| *p != player),
            Op::Spawn { id, owner, avatar } => {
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
            }
            Op::Despawn(id) => {
                if let Some(known) = self.entities.remove(&id) {
                    self.ids.unlink(known.entity);
                    world.despawn(known.entity);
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
            Op::Remove { id, kind } => {
                let Some(known) = self.entities.get_mut(&id).filter(|k| k.taking == 0) else {
                    return Ok(());
                };
                known.parts.remove(&kind);
                if known.entity == Entity::NONE || world.is_alive(known.entity) {
                    let kind = self.kinds.get(kind as usize);
                    (kind.ok_or(NetError::InvalidData)?.remove)(world, known.entity);
                }
            }
            Op::Heard { by, offset, .. } => self.clocks.heard(by, offset),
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
        let has = known.parts.contains_key(&index);
        let ignored = known.taking > 0 && has
            || channel == Channel::Unreliable && (!has || known.owner != sender.0)
            || id != ROOM && !world.is_alive(e);
        if ignored {
            return Ok(());
        }
        let part = known.parts.entry(index).or_default();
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
        for (&id, known) in &mut self.entities {
            if id != ROOM && !world.is_alive(known.entity) {
                dead.push((id, known.entity, known.announced));
            } else if !known.announced {
                known.announced = true;
                steady.push(Op::Spawn {
                    id,
                    owner: self.me,
                    avatar: known.avatar,
                });
            }
        }
        steady.append(&mut self.takes);
        for (&id, known) in &mut self.entities {
            let gone = id != ROOM && !world.is_alive(known.entity);
            if known.owner != self.me || gone {
                continue;
            }
            for (index, kind) in self.kinds.iter().enumerate() {
                if (kind.scope == Scope::Room) != (id == ROOM) {
                    continue;
                }
                let current = (kind.encode)(world, known.entity, &self.ids);
                let kind = index as u16;
                let Some(current) = current else {
                    if known.parts.remove(&kind).is_some() {
                        steady.push(Op::Remove { id, kind });
                    }
                    continue;
                };
                let full = known.resend || !known.parts.contains_key(&kind);
                let sent = known.parts.entry(kind).or_default();
                let mut slots = numbered(current.clone());
                if full {
                    sent.moving = false;
                } else {
                    let moved = sent.slots[0] != current[0];
                    if moved {
                        let slots = vec![slots[0].clone()];
                        moving.push(Op::Set { id, kind, slots });
                    }
                    let stopped = sent.moving && !moved;
                    sent.moving = moved;
                    slots.retain(|s| match s.index {
                        0 => stopped,
                        index => sent.slots[index] != current[index],
                    });
                }
                sent.slots = current;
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

    pub fn send(&mut self, world: &World) {
        self.since_send += world.dt() as f64;
        let step = self.config.step();
        let steps = (self.since_send / step + 1e-3).floor();
        if steps < 1.0 {
            return;
        }
        self.since_send -= steps * step;
        self.tick = self.config.tick(self.clocks.now);
        if !self.online() {
            return;
        }
        let (steady, mut moving) = self.collect(world);
        self.since_heard += steps * step;
        if self.since_heard >= HEARD_EVERY {
            self.since_heard = 0.0;
            let players = self.players.iter().filter(|p| **p != self.me);
            moving.extend(players.map(|&of| Op::Heard {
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

fn next_packet(net: &mut Net) -> Option<(Channel, Vec<u8>)> {
    let transport = net.transport.as_mut()?;
    let Some(s) = &mut net.simulated else {
        return transport.receive();
    };
    let now = net.clocks.now;
    while let Some(flight) = s.up.pop(now) {
        transport.send(flight.channel, flight.bytes);
    }
    while let Some((channel, bytes)) = transport.receive() {
        s.down.push(now, s.conditions, &mut s.rng, channel, bytes);
    }
    s.down.pop(now).map(|f| (f.channel, f.bytes))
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

pub(super) fn receive(world: &mut World) -> crate::ecs::SysResult {
    let dt = world.dt() as f64;
    let max_prediction = world.net_config().max_prediction;
    let net = world.resource_mut::<Net>()?;
    net.clocks.max_prediction = max_prediction;
    net.clocks.advance(dt);
    for deliver in std::mem::take(&mut net.local) {
        deliver(world);
    }
    while let Some((channel, bytes)) = next_packet(world.resource_mut::<Net>()?) {
        let batch = match Batch::decode(&bytes) {
            Ok(batch) => batch,
            Err(e) => {
                log::warn!("dropped a network message: {e}");
                continue;
            }
        };
        let sender = (batch.from, batch.tick);
        if batch.tick > 0 {
            let net = world.resource_mut::<Net>()?;
            let time = net.config.time(batch.tick);
            net.clocks.observe(batch.from, channel, time);
        }
        let mut joined = false;
        for op in batch.ops {
            joined |= matches!(op, Op::Welcome { .. });
            if let Op::Message { kind, data, .. } = &op {
                run_arrivals(world)?;
                match world.resource::<Net>()?.messages.get(*kind as usize) {
                    Some((_, deliver)) => deliver(world, data, sender.0),
                    None => log::warn!("unknown network message {kind}"),
                }
                continue;
            }
            if let Err(e) = scoped(world, |world, net| net.apply(world, channel, sender, op)) {
                log::warn!("ignored a network change: {e}");
            }
        }
        run_arrivals(world)?;
        if joined {
            for hook in world.resource::<Net>()?.joined.clone() {
                hook(world);
            }
        }
    }
    scoped(world, |world, net| {
        if net.transport.as_ref().is_some_and(|t| !t.is_open()) {
            log::warn!("lost the connection to the room");
            net.close(world);
        }
        for kind in &net.kinds {
            (kind.advance)(world, &net.clocks);
        }
    });
    Ok(())
}

pub(super) fn send(world: &mut World) -> crate::ecs::SysResult {
    scoped(world, |world, net| net.send(world));
    Ok(())
}
