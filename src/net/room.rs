use std::collections::{BTreeMap, BTreeSet};

use super::area::{Cell, Spot};
use super::delta::Bases;
use super::wire::{Batch, Channel, Op, ROOM, Slot, To};
use super::{NetError, NetId, PlayerId};
use crate::ecs::FastMap;

pub struct Packet {
    pub to: PlayerId,
    pub channel: Channel,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Part {
    pub slots: Vec<Vec<u8>>,
    pub bases: Bases,
    smooth: (PlayerId, u32),
}

pub(super) struct Item {
    pub owner: PlayerId,
    pub avatar: bool,
    pub parts: BTreeMap<u16, Part>,
    pub spot: Spot,
    pub viewers: BTreeSet<PlayerId>,
}

impl Item {
    fn new(owner: PlayerId, avatar: bool) -> Self {
        Item {
            owner,
            avatar,
            parts: BTreeMap::new(),
            spot: Spot::Everywhere,
            viewers: BTreeSet::new(),
        }
    }
}

pub(super) fn dismissal(player: PlayerId) -> Vec<u8> {
    let batch = Batch {
        from: 0,
        tick: 0,
        ops: vec![Op::Kick(player)],
    };
    batch.encode()
}

#[derive(PartialEq)]
pub(super) enum Audience {
    Everyone,
    Viewers { who: BTreeSet<PlayerId>, me: bool },
    Others,
    Only(PlayerId),
}

pub struct Room {
    last_player: PlayerId,
    last_server: PlayerId,
    server: Option<PlayerId>,
    host: Option<PlayerId>,
    kicked: Vec<PlayerId>,
    pub(super) players: BTreeSet<PlayerId>,
    pub(super) items: BTreeMap<NetId, Item>,
    pub(super) outbox: Vec<Packet>,
    pub(super) views: BTreeMap<PlayerId, Cell>,
    pub(super) grid: FastMap<Cell, BTreeSet<NetId>>,
    pub(super) members: BTreeMap<NetId, BTreeSet<NetId>>,
    pub(super) linked: BTreeSet<PlayerId>,
    pub(super) restless: BTreeSet<PlayerId>,
    pub(super) told: BTreeMap<PlayerId, BTreeSet<PlayerId>>,
    most_items: usize,
}

impl Default for Room {
    fn default() -> Self {
        Room::with_room_for(usize::MAX)
    }
}

impl Room {
    pub fn with_room_for(most_items: usize) -> Self {
        Room {
            last_player: 0,
            last_server: 0,
            server: None,
            host: None,
            kicked: Vec::new(),
            players: BTreeSet::new(),
            items: BTreeMap::new(),
            outbox: Vec::new(),
            views: BTreeMap::new(),
            grid: FastMap::default(),
            members: BTreeMap::new(),
            linked: BTreeSet::new(),
            restless: BTreeSet::new(),
            told: BTreeMap::new(),
            most_items,
        }
    }

    pub fn players(&self) -> impl Iterator<Item = PlayerId> + '_ {
        let players = self.players.iter().copied();
        players.filter(|p| Some(*p) != self.server)
    }

    pub fn server(&self) -> Option<PlayerId> {
        self.server
    }

    pub fn host(&self) -> Option<PlayerId> {
        self.host
    }

    pub fn take_kicked(&mut self) -> Vec<PlayerId> {
        std::mem::take(&mut self.kicked)
    }

    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    pub fn leader(&self) -> Option<PlayerId> {
        self.items.get(&ROOM).map(|room| room.owner)
    }

    pub fn take_outbox(&mut self) -> Vec<Packet> {
        std::mem::take(&mut self.outbox)
    }

    pub fn join(&mut self) -> PlayerId {
        self.last_player += 1;
        self.enter(self.last_player);
        self.last_player
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn rejoin(&mut self, player: PlayerId) {
        self.leave(player);
        self.enter(player);
    }

    pub fn join_server(&mut self) -> PlayerId {
        self.last_server = self.last_server.wrapping_sub(1);
        self.server = Some(self.last_server);
        self.enter(self.last_server);
        self.last_server
    }

    fn enter(&mut self, player: PlayerId) {
        let first = self.players.is_empty();
        if first {
            self.items.clear();
            self.grid.clear();
            self.members.clear();
            self.items.insert(ROOM, Item::new(player, false));
        }
        self.players.insert(player);
        let hosts = self.host.is_none() && self.server != Some(player);
        if hosts {
            self.host = Some(player);
        }
        let old_leader = self.leader();
        let mut ops = self.snapshot(player, first);
        let mut news = vec![Op::PlayerJoined(player)];
        if self.server == Some(player) {
            let handed = self.hand_over(player);
            ops.extend(handed.iter().cloned());
            news = vec![Op::Server(player)];
            news.extend(handed);
        }
        if hosts {
            news.push(Op::Host(player));
        }
        let news = news.into_iter().map(|op| (Audience::Others, op)).collect();
        self.publish(player, 0, Channel::Reliable, news);
        let batch = Batch {
            from: 0,
            tick: 0,
            ops,
        };
        self.outbox.push(Packet {
            to: player,
            channel: Channel::Reliable,
            bytes: batch.encode(),
        });
        if let Some(old) = old_leader.filter(|_| self.server == Some(player)) {
            self.look_all(old);
        }
        self.restless.extend(self.told.keys());
        self.tell_watchers();
    }

    fn hand_over(&mut self, server: PlayerId) -> Vec<Op> {
        let leader = self.leader();
        let items = self.items.iter_mut();
        let led = items.filter(|(_, i)| Some(i.owner) == leader && !i.avatar);
        led.map(|(&id, item)| {
            item.owner = server;
            Op::Own { id, owner: server }
        })
        .collect()
    }

    pub fn leave(&mut self, player: PlayerId) {
        if !self.players.remove(&player) {
            return;
        }
        let Some(&heir) = self.players.first() else {
            self.items.clear();
            self.server = None;
            self.host = None;
            self.grid.clear();
            self.members.clear();
            self.views.clear();
            self.linked.clear();
            self.told.clear();
            return;
        };
        let leader = self.leader().filter(|l| *l != player).unwrap_or(heir);
        let gone = match self.server == Some(player) {
            true => Op::Server(0),
            false => Op::PlayerLeft(player),
        };
        let mut news = vec![(Audience::Others, gone)];
        self.views.remove(&player);
        self.linked.remove(&player);
        self.told.remove(&player);
        for item in self.items.values_mut() {
            item.viewers.remove(&player);
        }
        let left = self.items.iter().filter(|(_, item)| item.owner == player);
        let left: Vec<(NetId, bool)> = left.map(|(&id, item)| (id, item.avatar)).collect();
        let mut gone = Vec::new();
        for (id, avatar) in left {
            let audience = self.audience(id, false);
            if avatar {
                news.push((audience, Op::Despawn(id)));
                gone.extend(self.items.remove(&id).map(|item| (id, item)));
            } else if let Some(item) = self.items.get_mut(&id) {
                item.owner = leader;
                news.push((audience, Op::Own { id, owner: leader }));
            }
        }
        for (id, item) in gone {
            self.forget(id, &item);
        }
        self.server = self.server.filter(|s| *s != player);
        if self.host == Some(player) {
            let next = self.players().next();
            self.host = next;
            news.push((Audience::Others, Op::Host(self.host.unwrap_or(0))));
        }
        self.look_all(leader);
        self.publish(player, 0, Channel::Reliable, news);
        self.restless.extend(self.told.keys());
        self.tell_watchers();
    }

    fn manages(&self, player: PlayerId, target: PlayerId) -> bool {
        let trusted = self.host == Some(player) || self.server == Some(player);
        trusted && self.players().any(|p| p == target)
    }

    fn kick(&mut self, player: PlayerId) {
        self.outbox.push(Packet {
            to: player,
            channel: Channel::Reliable,
            bytes: dismissal(player),
        });
        self.leave(player);
        self.kicked.push(player);
    }

    pub fn receive(
        &mut self,
        player: PlayerId,
        channel: Channel,
        bytes: &[u8],
    ) -> Result<(), NetError> {
        self.receive_except(player, channel, bytes, &[])
    }

    pub fn receive_except(
        &mut self,
        player: PlayerId,
        channel: Channel,
        bytes: &[u8],
        skip: &[PlayerId],
    ) -> Result<(), NetError> {
        if !self.players.contains(&player) {
            return Ok(());
        }
        let batch = Batch::decode(bytes)?;
        let ops = batch.ops.into_iter();
        let news = ops
            .filter_map(|op| self.accept(player, batch.tick, channel, op))
            .collect();
        self.publish_except(player, batch.tick, channel, news, skip);
        self.tell_watchers();
        Ok(())
    }

    fn snapshot(&mut self, player: PlayerId, first: bool) -> Vec<Op> {
        let mut ops = vec![Op::Welcome {
            you: player,
            players: self.players().collect(),
            server: self.server.unwrap_or(0),
            first,
        }];
        ops.push(Op::Host(self.host.unwrap_or(0)));
        let sees_all = self.server == Some(player) || first;
        if sees_all {
            for item in self.items.values_mut() {
                item.viewers.insert(player);
            }
        }
        let items = self.items.iter().map(|(&id, item)| (id, item));
        let shown = items.filter(|(id, _)| self.is_everywhere(*id) || sees_all);
        ops.append(&mut Room::describe(shown));
        ops
    }

    fn accept(
        &mut self,
        player: PlayerId,
        tick: u32,
        channel: Channel,
        op: Op,
    ) -> Option<(Audience, Op)> {
        match op {
            Op::Spawn {
                id, avatar, spot, ..
            } => {
                let full = self.items.len() >= self.most_items;
                if full || id.player != player || self.items.contains_key(&id) {
                    return None;
                }
                self.items.insert(id, Item::new(player, avatar));
                if spot != Spot::Everywhere || self.members.contains_key(&id) {
                    self.spawn(id, spot);
                    return None;
                }
                let owner = player;
                Some((
                    Audience::Others,
                    Op::Spawn {
                        id,
                        owner,
                        avatar,
                        spot,
                    },
                ))
            }
            Op::Despawn(id) => {
                if id == ROOM {
                    return None;
                }
                let leads = self.leader() == Some(player);
                let item = self.items.get(&id)?;
                if item.avatar && item.owner != player && !leads {
                    return None;
                }
                let audience = self.audience(id, false);
                if let Some(item) = self.items.remove(&id) {
                    self.restless.insert(item.owner);
                    self.forget(id, &item);
                }
                Some((audience, op))
            }
            Op::Own { id, .. } => {
                if id == ROOM {
                    return None;
                }
                let item = self.items.get_mut(&id).filter(|i| !i.avatar)?;
                let before = std::mem::replace(&mut item.owner, player);
                self.reconsider(id);
                self.restless.extend([player, before]);
                Some((self.audience(id, true), Op::Own { id, owner: player }))
            }
            Op::Set { id, kind, slots } => {
                let slots = self.store((player, tick), channel, (id, kind), slots)?;
                Some((self.audience(id, false), Op::Set { id, kind, slots }))
            }
            Op::Move {
                id,
                kind,
                base,
                ref patch,
            } => {
                let item = self.items.get_mut(&id).filter(|i| i.owner == player)?;
                let part = item.parts.get_mut(&kind)?;
                if !newer((player, tick), part.smooth) {
                    return None;
                }
                part.slots[0] = part.bases.resolve(base, patch)?;
                part.smooth = (player, tick);
                Some((self.audience(id, false), op))
            }
            Op::Bases {
                id,
                kind,
                ref bases,
            } => {
                let item = self.items.get_mut(&id).filter(|i| i.owner == player)?;
                let part = item.parts.get_mut(&kind)?;
                for base in bases {
                    part.bases.push(0.0, base);
                }
                Some((self.audience(id, false), op))
            }
            Op::Place { id, spot } => {
                let item = self.items.get(&id)?;
                if id != ROOM && item.owner == player {
                    self.move_to(id, spot);
                }
                None
            }
            Op::View(cell) => {
                self.view(player, cell);
                None
            }
            Op::Remove { id, kind } => {
                let item = self.items.get_mut(&id).filter(|i| i.owner == player)?;
                item.parts.remove(&kind)?;
                self.restless.insert(player);
                Some((self.audience(id, false), op))
            }
            Op::Heard { of, offset, .. } => {
                let by = player;
                Some((Audience::Only(of), Op::Heard { by, of, offset }))
            }
            Op::Message { to, .. } => {
                let audience = match to {
                    To::Others => Audience::Others,
                    To::Leader => Audience::Only(self.leader()?),
                    To::Player(target) => Audience::Only(target),
                };
                Some((audience, op))
            }
            Op::Peer { id, .. } => {
                self.linked.insert(player);
                self.restless.insert(player);
                Some((Audience::Others, Op::Peer { by: player, id }))
            }
            Op::Host(next) => {
                if !self.manages(player, next) {
                    return None;
                }
                self.host = Some(next);
                Some((Audience::Everyone, op))
            }
            Op::Kick(target) => {
                if target != player && self.manages(player, target) {
                    self.kick(target);
                }
                None
            }
            Op::Lane(_)
            | Op::Watchers(_)
            | Op::Welcome { .. }
            | Op::PlayerJoined(_)
            | Op::PlayerLeft(_)
            | Op::Server(_) => None,
        }
    }

    fn store(
        &mut self,
        sender: (PlayerId, u32),
        channel: Channel,
        (id, kind): (NetId, u16),
        mut slots: Vec<Slot>,
    ) -> Option<Vec<Slot>> {
        let item = self.items.get_mut(&id).filter(|i| i.owner == sender.0)?;
        let Some(part) = item.parts.get_mut(&kind) else {
            let whole = slots.iter().enumerate().all(|(i, slot)| slot.index == i);
            if !whole || slots.is_empty() || channel == Channel::Unreliable {
                return None;
            }
            let mut bases = Bases::default();
            bases.push(0.0, &slots[0].data);
            let part = Part {
                slots: slots.iter().map(|s| s.data.clone()).collect(),
                bases,
                smooth: sender,
            };
            item.parts.insert(kind, part);
            self.restless.insert(sender.0);
            return Some(slots);
        };
        let (steady, fresh) = (channel == Channel::Reliable, newer(sender, part.smooth));
        slots.retain(|s| s.index < part.slots.len() && (s.index > 0 || steady || fresh));
        for slot in &slots {
            if slot.index == 0 {
                if steady {
                    part.bases.push(0.0, &slot.data);
                }
                if !fresh {
                    continue;
                }
                part.smooth = sender;
            }
            part.slots[slot.index].clone_from(&slot.data);
        }
        (!slots.is_empty()).then_some(slots)
    }

    fn publish(&mut self, from: PlayerId, tick: u32, channel: Channel, news: Vec<(Audience, Op)>) {
        self.publish_except(from, tick, channel, news, &[]);
    }

    fn publish_except(
        &mut self,
        from: PlayerId,
        tick: u32,
        channel: Channel,
        news: Vec<(Audience, Op)>,
        skip: &[PlayerId],
    ) {
        if news.is_empty() {
            return;
        }
        if news.iter().all(|(to, _)| matches!(to, Audience::Others)) {
            let ops = news.into_iter().map(|(_, op)| op).collect();
            let bytes = Batch { from, tick, ops }.encode();
            let others = |to: &&PlayerId| **to != from && !skip.contains(to);
            for &to in self.players.iter().filter(others) {
                let bytes = bytes.clone();
                self.outbox.push(Packet { to, channel, bytes });
            }
            return;
        }
        if let (Audience::Viewers { who, me: false }, _) = &news[0]
            && news.iter().all(|(audience, _)| *audience == news[0].0)
        {
            let who = who.clone();
            let ops = news.into_iter().map(|(_, op)| op).collect();
            let bytes = Batch { from, tick, ops }.encode();
            for to in who
                .into_iter()
                .filter(|to| *to != from && !skip.contains(to))
            {
                let bytes = bytes.clone();
                self.outbox.push(Packet { to, channel, bytes });
            }
            return;
        }
        for &to in self.players.iter().filter(|to| !skip.contains(to)) {
            let ops: Vec<Op> = news
                .iter()
                .filter(|(audience, _)| match audience {
                    Audience::Everyone => true,
                    Audience::Viewers { who, me } => who.contains(&to) && (*me || to != from),
                    Audience::Others => to != from,
                    Audience::Only(target) => *target == to,
                })
                .map(|(_, op)| op.clone())
                .collect();
            if ops.is_empty() {
                continue;
            }
            self.outbox.push(Packet {
                to,
                channel,
                bytes: Batch { from, tick, ops }.encode(),
            });
        }
    }
}

pub(super) fn newer(sender: (PlayerId, u32), last: (PlayerId, u32)) -> bool {
    sender.0 != last.0 || sender.1 > last.1
}
