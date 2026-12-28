use std::any::{Any, TypeId};
use std::collections::VecDeque;

use glam::Vec3;

use super::foresight::{SEEN, pull, rates};
use super::wire::Slot;
use super::{
    BitReader, BitWriter, Channel, EntityIds, Foresight, Multiplayer, NetError, NetValue, PlayerId,
    Slots,
};
use crate::ecs::{
    Component, Entity, FastMap, Parent, RenderOffset, Resource, Transform, World, set_parent,
    unparent,
};
use crate::physics::d2::Body2D;
#[cfg(feature = "3d")]
use crate::physics::d3::Body3D;
use crate::physics::slide2d::{Slide, slide2d};

const MICROS: f64 = 1e6;
const MOTION_TRUST: f64 = 0.25;
const PREDICTION_TAIL: f64 = 1.2;
const OFFSET_DRIFT: f64 = 0.002;
const LATE_DECAY: f64 = 0.01;
const MAX_LATE: f64 = 0.25;
const MAX_DRIFT: f64 = 0.3;
const MAX_WARP: f64 = 0.1;
const NOTICED: f64 = 2.0;
const WARP_RATE: f64 = 4.0;

#[derive(Default)]
pub(super) struct Encoded {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

impl Encoded {
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.ends.clear();
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn get(&self, index: usize) -> &[u8] {
        let start = index.checked_sub(1).map_or(0, |before| self.ends[before]);
        &self.bytes[start..self.ends[index]]
    }

    pub fn slot(&self, index: usize) -> Slot {
        let data = self.get(index).to_vec();
        Slot { index, data }
    }

    fn push(&mut self, ids: &EntityIds, write: impl FnOnce(&mut BitWriter)) {
        let mut w = BitWriter::after(std::mem::take(&mut self.bytes), ids);
        write(&mut w);
        self.bytes = w.finish();
        self.ends.push(self.bytes.len());
    }

    fn fill<T: Multiplayer>(&mut self, value: &T, ids: &EntityIds) {
        self.push(ids, |w| value.smooth().write(w));
        for field in 0..T::FIELDS {
            self.push(ids, |w| value.write_field(field, w));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Scope {
    Entity,
    Room,
}

pub(super) struct Incoming<'a> {
    pub slots: &'a [Slot],
    pub from: PlayerId,
    pub time: f64,
    pub step: f64,
    pub settled: bool,
}

#[cfg_attr(
    any(not(feature = "persist"), target_arch = "wasm32"),
    allow(dead_code)
)]
#[derive(Clone, Copy)]
pub(super) struct Kind {
    pub type_id: TypeId,
    pub shape: &'static str,
    pub scope: Scope,
    pub encode: fn(&World, Entity, &EntityIds, &mut Encoded) -> Option<()>,
    pub apply: fn(&mut World, Entity, &EntityIds, &Incoming) -> Result<bool, NetError>,
    pub remove: fn(&mut World, Entity),
    pub advance: fn(&mut World, &Clocks),
    pub settle: fn(&mut World, Entity),
    pub arrive: fn(&mut World, Entity),
    pub restore: fn(&mut World, Entity, &[Slot]) -> bool,
    pub blank: fn(usize, &mut BitWriter) -> bool,
    pub slots: &'static [&'static str],
    pub saved: &'static [usize],
    pub always_saved: bool,
}

struct Playback {
    offset: f64,
    late: f64,
    at: f64,
    measured: bool,
    transit: f64,
    pull: f64,
    noticed: f64,
}

#[derive(Default)]
pub(super) struct Clocks {
    pub now: f64,
    pub buffer: f64,
    pub max_prediction: f64,
    dt: f64,
    players: FastMap<PlayerId, Playback>,
}

impl Clocks {
    pub fn restart(&self) -> Self {
        Clocks {
            now: self.now,
            buffer: self.buffer,
            max_prediction: self.max_prediction,
            ..Clocks::default()
        }
    }

    pub fn observe(&mut self, player: PlayerId, channel: Channel, time: f64, age: f64) {
        let seen = self.now - age - time;
        let measured = channel == Channel::Unreliable;
        let play = self.players.entry(player).or_insert(Playback {
            offset: seen,
            late: 0.0,
            at: time - self.buffer,
            measured,
            transit: 0.0,
            pull: 0.0,
            noticed: f64::NEG_INFINITY,
        });
        if play.measured && !measured {
            return;
        }
        if measured && !play.measured {
            play.offset = seen;
            play.measured = true;
        }
        play.offset = if seen < play.offset {
            seen
        } else {
            play.offset + (seen - play.offset) * OFFSET_DRIFT
        };
        let late = (seen - play.offset).min(MAX_LATE);
        play.late = late.max(play.late + (late - play.late) * LATE_DECAY);
    }

    pub fn advance(&mut self, dt: f64) {
        self.now += dt;
        self.dt = dt;
        for play in self.players.values_mut() {
            play.pull = pull(dt, play.transit);
            let wanted = self.now - play.offset - play.late - self.buffer;
            let behind = wanted - play.at - dt;
            play.at = if behind.abs() > MAX_DRIFT {
                wanted
            } else {
                let limit = dt * MAX_WARP;
                play.at + dt + (behind * dt * WARP_RATE).clamp(-limit, limit)
            };
        }
    }

    pub fn offset(&self, player: PlayerId) -> i64 {
        let offset = self.players.get(&player).map(|play| play.offset);
        offset.map_or(i64::MIN, |offset| (offset * MICROS) as i64)
    }

    pub fn heard(&mut self, player: PlayerId, offset: i64) {
        if let Some(play) = self.players.get_mut(&player)
            && offset != i64::MIN
        {
            let round_trip = play.offset + offset as f64 / MICROS;
            play.transit = (round_trip / 2.0).max(0.0);
        }
    }

    pub fn notice(&mut self, player: PlayerId) {
        if let Some(play) = self.players.get_mut(&player) {
            play.noticed = self.now;
        }
    }

    pub fn hears(&self, player: PlayerId) -> bool {
        let play = self.players.get(&player);
        play.is_some_and(|play| self.now - play.noticed < NOTICED)
    }

    #[cfg(test)]
    pub fn late(&self, player: PlayerId) -> f64 {
        self.players[&player].late
    }

    fn pull(&self, player: PlayerId) -> f64 {
        self.players.get(&player).map_or(1.0, |play| play.pull)
    }

    fn present(&self, player: PlayerId) -> f64 {
        let play = self.players.get(&player);
        play.map_or(self.now, |play| self.now - play.offset + play.transit)
    }

    fn playhead(&self, player: PlayerId) -> f64 {
        self.players.get(&player).map_or(self.now, |play| play.at)
    }
}

struct Track<T: Multiplayer> {
    samples: VecDeque<(f64, T::Smooth)>,
    seen: [(f64, T::Smooth); SEEN],
    rates: [f64; SEEN - 1],
    fresh: bool,
    from: PlayerId,
    settled: bool,
    began: f64,
}

impl<T: Multiplayer> Component for Track<T> {}

impl<T: Multiplayer> Track<T> {
    fn latest(&self) -> (f64, T::Smooth) {
        self.seen[SEEN - 1]
    }

    fn moving(&self) -> f64 {
        self.latest().0 - self.began
    }

    fn push(&mut self, time: f64, smooth: T::Smooth) {
        self.samples.push_back((time, smooth));
        if time > self.latest().0 {
            self.seen.rotate_left(1);
        }
        self.seen[SEEN - 1] = (time, smooth);
        self.rates = rates(&self.seen);
        self.fresh = true;
    }
}

impl Kind {
    pub fn component<T: Component + Multiplayer>(arrive: fn(&mut World, Entity)) -> Self {
        Kind {
            type_id: TypeId::of::<T>(),
            shape: T::SHAPE,
            scope: Scope::Entity,
            encode: |world, e, ids, out| {
                let value = world.get::<T>(e)?;
                match (value as &dyn Any).downcast_ref::<Transform>() {
                    Some(t) => out.fill(&drawn(world, e, t), ids),
                    None => out.fill(value, ids),
                }
                Some(())
            },
            apply: apply_component::<T>,
            remove: |world, e| {
                world.remove::<T>(e);
                world.remove::<Track<T>>(e);
            },
            advance: advance::<T>,
            settle: settle::<T>,
            arrive,
            restore: |world, e, slots| {
                let value = world.get_mut::<T>(e);
                value.map(|value| restore(value, slots)).is_some()
            },
            blank: T::blank,
            slots: T::SLOTS,
            saved: T::SAVED,
            always_saved: false,
        }
    }

    pub fn resource<T: Resource + Multiplayer>() -> Self {
        Kind {
            type_id: TypeId::of::<T>(),
            shape: T::SHAPE,
            scope: Scope::Room,
            encode: |world, _, ids, out| {
                out.fill(world.resource::<T>().ok()?, ids);
                Some(())
            },
            apply: |world, _, ids, set| {
                let Ok(value) = world.resource_mut::<T>() else {
                    world.insert_resource(build::<T>(set.slots, ids)?);
                    return Ok(true);
                };
                if let Some(smooth) = patch(value, set.slots, ids)? {
                    value.blend(&smooth, &smooth, 1.0);
                }
                Ok(false)
            },
            remove: |world, _| {
                world.remove_resource::<T>();
            },
            advance: |_, _| {},
            settle: |_, _| {},
            arrive: |_, _| {},
            restore: |world, _, slots| {
                let value = world.resource_mut::<T>().ok();
                value.map(|value| restore(value, slots)).is_some()
            },
            blank: T::blank,
            slots: T::SLOTS,
            saved: T::SAVED,
            always_saved: false,
        }
    }

    pub fn parent() -> Self {
        Kind {
            type_id: TypeId::of::<Parent>(),
            shape: "Parent",
            scope: Scope::Entity,
            encode: |world, e, ids, out| {
                let parent = world.get::<Parent>(e)?.0;
                ids.net(parent)?;
                out.push(ids, |_| {});
                out.push(ids, |w| parent.write(w));
                Some(())
            },
            apply: |world, e, ids, set| {
                for slot in set.slots.iter().filter(|s| s.index == 1) {
                    let parent = Entity::read(&mut BitReader::new(&slot.data, ids))?;
                    unparent(world, e);
                    if world.is_alive(parent) {
                        set_parent(world, e, parent);
                    }
                }
                Ok(false)
            },
            remove: unparent,
            advance: |_, _| {},
            settle: |_, _| {},
            arrive: |_, _| {},
            restore: |_, _, _| false,
            blank: |_, _| false,
            slots: &["", "entity"],
            saved: &[],
            always_saved: false,
        }
    }
}

fn restore<T: Multiplayer>(value: &mut T, slots: &[Slot]) {
    let ids = EntityIds::default();
    for slot in slots {
        let mut r = BitReader::new(&slot.data, &ids);
        let read = match slot.index {
            0 => T::Smooth::read(&mut r).map(|smooth| value.blend(&smooth, &smooth, 1.0)),
            index => value.read_field(index - 1, &mut r),
        };
        if let Err(e) = read {
            log::error!("could not restore a part of `{}`: {e}", T::SHAPE);
        }
    }
}

pub(super) fn bytes(value: &impl NetValue, ids: &EntityIds) -> Vec<u8> {
    let mut w = BitWriter::new(ids);
    value.write(&mut w);
    w.finish()
}

fn drawn(world: &World, e: Entity, t: &Transform) -> Transform {
    let moves = world.has::<Body2D>(e);
    #[cfg(feature = "3d")]
    let moves = moves || world.has::<Body3D>(e);
    let offset = world.get::<RenderOffset>(e).filter(|_| moves);
    Transform {
        position: t.position + offset.map_or(Vec3::ZERO, |o| o.0),
        ..*t
    }
}

fn build<T: Multiplayer>(slots: &[Slot], ids: &EntityIds) -> Result<T, NetError> {
    let whole = slots.iter().enumerate().all(|(i, slot)| slot.index == i);
    if !whole || slots.len() != T::FIELDS + 1 {
        return Err(NetError::InvalidData);
    }
    let smooth = NetValue::read(&mut BitReader::new(&slots[0].data, ids))?;
    let fields: Vec<&[u8]> = slots[1..].iter().map(|s| s.data.as_slice()).collect();
    T::build(&smooth, &Slots::new(&fields, ids))
}

fn patch<T: Multiplayer>(
    value: &mut T,
    slots: &[Slot],
    ids: &EntityIds,
) -> Result<Option<T::Smooth>, NetError> {
    let mut smooth = None;
    for slot in slots {
        let mut r = BitReader::new(&slot.data, ids);
        match slot.index {
            0 if slot.data.is_empty() => {}
            0 => smooth = Some(T::Smooth::read(&mut r)?),
            index => value.read_field(index - 1, &mut r)?,
        }
    }
    Ok(smooth)
}

fn apply_component<T: Component + Multiplayer>(
    world: &mut World,
    e: Entity,
    ids: &EntityIds,
    set: &Incoming,
) -> Result<bool, NetError> {
    let Some(value) = world.get_mut::<T>(e) else {
        world.insert(e, build::<T>(set.slots, ids)?);
        return Ok(true);
    };
    let Some(smooth) = patch(value, set.slots, ids)? else {
        return Ok(false);
    };
    let shown = value.smooth();
    if world
        .get::<Track<T>>(e)
        .is_none_or(|track| track.from != set.from)
    {
        let seen = std::array::from_fn(|i| (set.time - set.step * (SEEN - i) as f64, shown));
        let track = Track::<T> {
            samples: VecDeque::from([(set.time - set.step, shown)]),
            rates: rates(&seen),
            seen,
            fresh: true,
            from: set.from,
            settled: false,
            began: set.time - set.step,
        };
        world.insert(e, track);
    }
    if let Some(track) = world.get_mut::<Track<T>>(e) {
        if track.settled {
            track.began = set.time - set.step;
        }
        if let Some(&(time, held)) = track.samples.back()
            && track.settled
            && set.time - time > set.step * 1.5
        {
            track.push(set.time - set.step, held);
        }
        track.push(set.time, smooth);
        track.settled = set.settled;
    }
    Ok(false)
}

fn advance<T: Component + Multiplayer>(world: &mut World, clocks: &Clocks) {
    let mut finished = Vec::new();
    let mut guessed = Vec::new();
    let predicting = T::PREDICTS && clocks.max_prediction > 0.0;
    for (e, value, track) in world.query_mut::<(&mut T, &mut Track<T>)>() {
        let playhead = clocks.playhead(track.from);
        let ahead = clocks.present(track.from) - track.latest().0;
        let shown = value.smooth();
        while track.samples.len() > 1 && track.samples[1].0 <= playhead {
            track.samples.pop_front();
        }
        match (track.samples.front(), track.samples.get(1)) {
            (Some((start, from)), Some((end, to))) => {
                let t = (playhead - start) / (end - start).max(f64::EPSILON);
                value.blend(from, to, t.clamp(0.0, 1.0) as f32);
            }
            (Some((_, last)), None) => {
                value.blend(last, last, 1.0);
                if track.settled && (!predicting || ahead > PREDICTION_TAIL) {
                    finished.push(e);
                    continue;
                }
            }
            _ => finished.push(e),
        }
        if predicting {
            let foresight = Foresight {
                seen: track.seen,
                ahead: ahead.clamp(
                    0.0,
                    clocks.max_prediction.min(track.moving() * MOTION_TRUST),
                ),
                rates: track.rates,
                dt: clocks.dt,
                pull: clocks.pull(track.from),
                fresh: std::mem::take(&mut track.fresh),
                still: track.settled,
            };
            value.predict(&shown, &foresight);
            if !track.settled {
                guessed.push((e, track.latest().1));
            }
        }
    }
    for e in finished {
        world.remove::<Track<T>>(e);
    }
    if TypeId::of::<T>() == TypeId::of::<Transform>() {
        keep_out_of_walls::<T>(world, &guessed);
    }
}

fn keep_out_of_walls<T: Multiplayer>(world: &mut World, guessed: &[(Entity, T::Smooth)]) {
    let slides = guessed.iter().filter_map(|(entity, seen)| {
        let seen = (seen as &dyn Any).downcast_ref::<<Transform as Multiplayer>::Smooth>()?;
        let to = world.get::<Transform>(*entity)?.position;
        Some(Slide {
            entity: *entity,
            from: seen.0.truncate(),
            to: to.truncate(),
        })
    });
    let mut slides: Vec<Slide> = slides.collect();
    slide2d(world, &mut slides);
    for slide in slides {
        if let Some(t) = world.get_mut::<Transform>(slide.entity) {
            t.position = slide.to.extend(t.position.z);
        }
    }
}

fn settle<T: Component + Multiplayer>(world: &mut World, e: Entity) {
    let track = world.remove::<Track<T>>(e);
    if let Some((_, last)) = track.and_then(|t| t.samples.back().copied())
        && let Some(value) = world.get_mut::<T>(e)
    {
        value.blend(&last, &last, 1.0);
    }
}
