use std::collections::BTreeSet;

use glam::Vec3;

use super::room::{Audience, Item, Packet, Room};
use super::wire::{Batch, Channel, Op, numbered};
use super::{EntityIds, Multiplayer, NetConfig, NetId, PlayerId};
use crate::ecs::{Component, Entity, Parent, Resource, Transform, World};

pub(super) type Cell = [i32; 3];

#[derive(Multiplayer, Clone, Copy, Debug, PartialEq)]
pub(super) enum Spot {
    Everywhere,
    At(Cell),
    With(NetId),
}

const REACH: u32 = 2;
const EDGE: i32 = REACH as i32 + 2;

#[derive(Component, Clone, Copy, Debug)]
pub struct Everywhere;

#[derive(Resource)]
struct Gaze(Vec3);

impl World {
    pub fn look_from(&mut self, position: Vec3) {
        self.insert_resource(Gaze(position));
    }
}

pub(super) fn cell_at(position: Vec3, sight: f32) -> Cell {
    let cell = (position * (REACH as f32 / sight)).floor();
    cell.to_array().map(|axis| axis as i32)
}

pub(super) fn spot_of(world: &World, e: Entity, ids: &EntityIds, config: &NetConfig) -> Spot {
    let Some(sight) = config.sight else {
        return Spot::Everywhere;
    };
    let mut root = e;
    while let Some(parent) = world.get::<Parent>(root).filter(|p| world.is_alive(p.0)) {
        root = parent.0;
    }
    if root != e
        && let Some(id) = ids.net(root)
    {
        return Spot::With(id);
    }
    let place = world.get::<Transform>(root);
    let place = place.filter(|_| !world.has::<Everywhere>(root));
    place.map_or(Spot::Everywhere, |t| Spot::At(cell_at(t.position, sight)))
}

pub(super) fn gaze(world: &World) -> Option<Vec3> {
    world.resource::<Gaze>().ok().map(|gaze| gaze.0)
}

fn near(a: Cell, b: Cell, reach: u32) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= reach)
}

static NOBODY: BTreeSet<PlayerId> = BTreeSet::new();

impl Room {
    fn anchor(&self, id: NetId) -> NetId {
        match self.items.get(&id).map(|item| item.spot) {
            Some(Spot::With(root)) => root,
            _ => id,
        }
    }

    fn viewers(&self, id: NetId) -> Option<&BTreeSet<PlayerId>> {
        let Some(root) = self.items.get(&self.anchor(id)) else {
            return Some(&NOBODY);
        };
        (root.spot != Spot::Everywhere).then_some(&root.viewers)
    }

    fn group(&self, root: NetId) -> impl Iterator<Item = (NetId, &Item)> {
        let members = self.members.get(&root).into_iter().flatten().copied();
        let ids = std::iter::once(root).chain(members);
        ids.filter_map(|id| Some((id, self.items.get(&id)?)))
    }

    fn wants(&self, player: PlayerId, root: NetId, cell: Cell, sees: bool) -> bool {
        if self.leader() == Some(player) || self.server() == Some(player) {
            return true;
        }
        let view = self.views.get(&player);
        view.is_some_and(|view| near(*view, cell, REACH + sees as u32))
            || self.group(root).any(|(_, item)| item.owner == player)
    }

    pub(super) fn audience(&self, id: NetId, me: bool) -> Audience {
        match self.viewers(id).cloned() {
            Some(who) => Audience::Viewers { who, me },
            None if me => Audience::Everyone,
            None => Audience::Others,
        }
    }

    pub(super) fn describe<'a>(items: impl Iterator<Item = (NetId, &'a Item)>) -> Vec<Op> {
        let (mut ops, mut parts) = (Vec::new(), Vec::new());
        for (id, item) in items {
            ops.push(Op::Spawn {
                id,
                owner: item.owner,
                avatar: item.avatar,
                spot: item.spot,
            });
            for (&kind, part) in &item.parts {
                let slots = numbered(part.slots.clone());
                parts.push(Op::Set { id, kind, slots });
                let bases = part.bases.list();
                if bases.iter().any(|base| *base != part.slots[0]) {
                    parts.push(Op::Bases { id, kind, bases });
                }
            }
        }
        ops.append(&mut parts);
        ops
    }

    pub(super) fn tell(&mut self, to: PlayerId, ops: Vec<Op>) {
        if ops.is_empty() {
            return;
        }
        let (from, tick) = (0, 0);
        self.outbox.push(Packet {
            to,
            channel: Channel::Reliable,
            bytes: Batch { from, tick, ops }.encode(),
        });
    }

    pub(super) fn look(&mut self, roots: impl IntoIterator<Item = NetId>, player: PlayerId) {
        let (mut shown, mut hidden) = (Vec::new(), Vec::new());
        for root in roots {
            let Some(item) = self.items.get(&root) else {
                continue;
            };
            let Spot::At(cell) = item.spot else {
                continue;
            };
            let sees = item.viewers.contains(&player);
            let wants = self.wants(player, root, cell, sees);
            if wants == sees {
                continue;
            }
            let owners: Vec<PlayerId> = self.group(root).map(|(_, item)| item.owner).collect();
            self.restless.extend(owners);
            let ids = self.group(root).map(|(id, _)| id);
            match wants {
                true => shown.extend(ids),
                false => hidden.extend(ids.map(Op::Despawn)),
            }
            if let Some(item) = self.items.get_mut(&root) {
                match wants {
                    true => item.viewers.insert(player),
                    false => item.viewers.remove(&player),
                };
            }
        }
        self.tell(player, hidden);
        let shown = shown.iter().map(|id| (*id, &self.items[id]));
        let shown = Room::describe(shown);
        self.tell(player, shown);
    }

    pub(super) fn look_all(&mut self, player: PlayerId) {
        let placed: Vec<NetId> = self.grid.values().flatten().copied().collect();
        self.look(placed, player);
    }

    pub(super) fn reconsider(&mut self, id: NetId) {
        let root = self.anchor(id);
        for player in Vec::from_iter(self.players.iter().copied()) {
            self.look([root], player);
        }
    }

    fn detach(&mut self, id: NetId, spot: Spot) {
        let emptied = |ids: &mut BTreeSet<NetId>| ids.remove(&id) && ids.is_empty();
        match spot {
            Spot::At(cell) if self.grid.get_mut(&cell).is_some_and(emptied) => {
                self.grid.remove(&cell);
            }
            Spot::With(root) if self.members.get_mut(&root).is_some_and(emptied) => {
                self.members.remove(&root);
            }
            _ => {}
        }
    }

    fn settle(&mut self, id: NetId, spot: Spot, viewers: BTreeSet<PlayerId>) {
        let Some(item) = self.items.get_mut(&id) else {
            return;
        };
        item.viewers = viewers;
        let before = std::mem::replace(&mut item.spot, spot);
        self.detach(id, before);
        match spot {
            Spot::At(cell) => {
                self.grid.entry(cell).or_default().insert(id);
            }
            Spot::With(root) => {
                self.members.entry(root).or_default().insert(id);
            }
            Spot::Everywhere => {}
        }
    }

    pub(super) fn is_everywhere(&self, id: NetId) -> bool {
        self.viewers(id).is_none()
    }

    fn known_by(&self, id: NetId) -> BTreeSet<PlayerId> {
        self.viewers(id).unwrap_or(&self.players).clone()
    }

    pub(super) fn spawn(&mut self, id: NetId, spot: Spot) {
        let owner = self.items.get(&id).map(|item| item.owner);
        self.place(id, spot, owner.into_iter().collect());
    }

    pub(super) fn move_to(&mut self, id: NetId, spot: Spot) {
        let before = self.items.get(&id).map(|item| item.spot);
        match (before, spot) {
            (Some(before), _) if before == spot => {}
            (Some(Spot::At(_)), Spot::At(_)) => {
                let viewers = self.known_by(id);
                self.settle(id, spot, viewers);
                self.reconsider(id);
            }
            _ => self.place(id, spot, self.known_by(id)),
        }
    }

    fn place(&mut self, id: NetId, spot: Spot, knew: BTreeSet<PlayerId>) {
        let mut moved = vec![id];
        let mut before = BTreeSet::new();
        match spot {
            Spot::With(root) if root == id => return,
            Spot::With(root) => {
                before = self.known_by(root);
                moved.extend(self.members.remove(&id).into_iter().flatten());
                for &id in &moved {
                    self.settle(id, spot, BTreeSet::new());
                }
            }
            Spot::At(_) => {
                before.clone_from(&knew);
                self.settle(id, spot, knew.clone());
            }
            Spot::Everywhere => {
                self.settle(id, spot, BTreeSet::new());
                moved.extend(self.members.get(&id).into_iter().flatten());
            }
        }
        if !self.items.contains_key(&self.anchor(id)) {
            return;
        }
        self.reconsider(id);
        let after = self.known_by(id);
        let owners = moved
            .iter()
            .filter_map(|id| Some(self.items.get(id)?.owner));
        let owners: Vec<PlayerId> = owners.collect();
        self.restless.extend(owners);
        for player in Vec::from_iter(self.players.iter().copied()) {
            let [knew, was, sees] = [&knew, &before, &after].map(|who| who.contains(&player));
            let shown_now = sees && !was && spot != Spot::Everywhere;
            if sees && !knew && !shown_now {
                let items = moved.iter();
                let items = items.filter_map(|id| Some((*id, self.items.get(id)?)));
                let ops = Room::describe(items);
                self.tell(player, ops);
            } else if knew && !sees && !was {
                self.tell(player, moved.iter().copied().map(Op::Despawn).collect());
            }
        }
    }

    pub(super) fn forget(&mut self, id: NetId, item: &Item) {
        self.detach(id, item.spot);
        for orphan in self.members.remove(&id).into_iter().flatten() {
            let viewers = item.viewers.clone();
            if let Some(orphan) = self.items.get_mut(&orphan) {
                orphan.spot = Spot::Everywhere;
            }
            self.settle(orphan, item.spot, viewers);
        }
    }

    pub(super) fn view(&mut self, player: PlayerId, cell: Cell) {
        let before = self.views.insert(player, cell);
        let mut ids = BTreeSet::new();
        for center in before.into_iter().chain([cell]) {
            self.around(center, &mut ids);
        }
        self.look(ids, player);
    }

    fn around(&self, center: Cell, ids: &mut BTreeSet<NetId>) {
        let side = (EDGE * 2 + 1) as usize;
        if self.grid.len() <= side.pow(3) {
            let close = self.grid.iter();
            let close = close.filter(|(cell, _)| near(**cell, center, EDGE as u32));
            ids.extend(close.flat_map(|(_, ids)| ids));
            return;
        }
        let axis = |at: i32| at.saturating_sub(EDGE)..=at.saturating_add(EDGE);
        for x in axis(center[0]) {
            for y in axis(center[1]) {
                for z in axis(center[2]) {
                    ids.extend(self.grid.get(&[x, y, z]).into_iter().flatten());
                }
            }
        }
    }

    pub(super) fn tell_watchers(&mut self) {
        for owner in std::mem::take(&mut self.restless) {
            let unlimited = self.grid.is_empty() && !self.told.contains_key(&owner);
            if unlimited || !self.linked.contains(&owner) {
                continue;
            }
            let mut watchers = BTreeSet::new();
            for (&id, item) in self.items.iter().filter(|(_, item)| item.owner == owner) {
                if item.parts.values().any(|p| !p.slots[0].is_empty()) {
                    watchers.extend(self.viewers(id).unwrap_or(&self.players));
                }
            }
            watchers.remove(&owner);
            if self.told.get(&owner) != Some(&watchers) {
                self.tell(
                    owner,
                    vec![Op::Watchers(watchers.iter().copied().collect())],
                );
                self.told.insert(owner, watchers);
            }
        }
    }
}
