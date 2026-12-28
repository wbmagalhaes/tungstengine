use std::collections::{BTreeMap, BTreeSet};

use super::wire::{Batch, Channel, Op, ROOM, Slot, To};
use super::{NetError, NetId, PlayerId};

pub struct Packet {
    pub to: PlayerId,
    pub channel: Channel,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
struct Part {
    slots: Vec<Vec<u8>>,
    smooth: (PlayerId, u32),
}

struct Item {
    owner: PlayerId,
    avatar: bool,
    parts: BTreeMap<u16, Part>,
}

impl Item {
    fn new(owner: PlayerId, avatar: bool) -> Self {
        Item {
            owner,
            avatar,
            parts: BTreeMap::new(),
        }
    }
}

enum Audience {
    Everyone,
    Others,
    Only(PlayerId),
}

#[derive(Default)]
pub struct Room {
    last_player: PlayerId,
    players: BTreeSet<PlayerId>,
    items: BTreeMap<NetId, Item>,
    outbox: Vec<Packet>,
}

impl Room {
    pub fn players(&self) -> impl Iterator<Item = PlayerId> + '_ {
        self.players.iter().copied()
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
        let player = self.last_player;
        let first = self.players.is_empty();
        if first {
            self.items.clear();
            self.items.insert(ROOM, Item::new(player, false));
        }
        self.players.insert(player);
        let news = vec![(Audience::Others, Op::PlayerJoined(player))];
        self.publish(player, 0, Channel::Reliable, news);
        let batch = Batch {
            from: 0,
            tick: 0,
            ops: self.snapshot(player, first),
        };
        self.outbox.push(Packet {
            to: player,
            channel: Channel::Reliable,
            bytes: batch.encode(),
        });
        player
    }

    pub fn leave(&mut self, player: PlayerId) {
        if !self.players.remove(&player) {
            return;
        }
        let Some(&heir) = self.players.first() else {
            self.items.clear();
            return;
        };
        let leader = self.leader().filter(|l| *l != player).unwrap_or(heir);
        let mut news = vec![(Audience::Others, Op::PlayerLeft(player))];
        self.items.retain(|&id, item| {
            if item.owner != player {
                return true;
            }
            if item.avatar {
                news.push((Audience::Others, Op::Despawn(id)));
                return false;
            }
            item.owner = leader;
            news.push((Audience::Others, Op::Own { id, owner: leader }));
            true
        });
        self.publish(player, 0, Channel::Reliable, news);
    }

    pub fn receive(
        &mut self,
        player: PlayerId,
        channel: Channel,
        bytes: &[u8],
    ) -> Result<(), NetError> {
        if !self.players.contains(&player) {
            return Ok(());
        }
        let batch = Batch::decode(bytes)?;
        let ops = batch.ops.into_iter();
        let news = ops
            .filter_map(|op| self.accept(player, batch.tick, channel, op))
            .collect();
        self.publish(player, batch.tick, channel, news);
        Ok(())
    }

    fn snapshot(&self, player: PlayerId, first: bool) -> Vec<Op> {
        let mut ops = vec![Op::Welcome {
            you: player,
            players: self.players().collect(),
            first,
        }];
        ops.extend(self.items.iter().map(|(&id, item)| Op::Spawn {
            id,
            owner: item.owner,
            avatar: item.avatar,
        }));
        for (&id, item) in &self.items {
            ops.extend(item.parts.iter().map(|(&kind, part)| Op::Set {
                id,
                kind,
                slots: super::wire::numbered(part.slots.clone()),
            }));
        }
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
            Op::Spawn { id, avatar, .. } => {
                if id.player != player || self.items.contains_key(&id) {
                    return None;
                }
                self.items.insert(id, Item::new(player, avatar));
                let owner = player;
                Some((Audience::Others, Op::Spawn { id, owner, avatar }))
            }
            Op::Despawn(id) => {
                if id == ROOM {
                    return None;
                }
                self.items.remove(&id)?;
                Some((Audience::Others, op))
            }
            Op::Own { id, .. } => {
                self.items.get_mut(&id)?.owner = player;
                Some((Audience::Everyone, Op::Own { id, owner: player }))
            }
            Op::Set { id, kind, slots } => {
                let slots = self.store((player, tick), channel, (id, kind), slots)?;
                Some((Audience::Others, Op::Set { id, kind, slots }))
            }
            Op::Remove { id, kind } => {
                let item = self.items.get_mut(&id).filter(|i| i.owner == player)?;
                item.parts.remove(&kind)?;
                Some((Audience::Others, op))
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
            Op::Welcome { .. } | Op::PlayerJoined(_) | Op::PlayerLeft(_) => None,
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
            let part = Part {
                slots: slots.iter().map(|s| s.data.clone()).collect(),
                smooth: sender,
            };
            item.parts.insert(kind, part);
            return Some(slots);
        };
        slots.retain(|s| s.index < part.slots.len() && (s.index > 0 || newer(sender, part.smooth)));
        for slot in &slots {
            if slot.index == 0 {
                part.smooth = sender;
            }
            part.slots[slot.index].clone_from(&slot.data);
        }
        (!slots.is_empty()).then_some(slots)
    }

    fn publish(&mut self, from: PlayerId, tick: u32, channel: Channel, news: Vec<(Audience, Op)>) {
        for &to in &self.players {
            let ops: Vec<Op> = news
                .iter()
                .filter(|(audience, _)| match audience {
                    Audience::Everyone => true,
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
