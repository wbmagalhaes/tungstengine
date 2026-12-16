use smallvec::SmallVec;

use crate::ecs::prelude::*;
use crate::ecs::{FastMap, Transform};

use super::d3::{Body3D, Collider3D, Placed, Shape3D};
use super::solver3d::{Grid, bounds, gap};

const POINT: Shape3D = Shape3D::Sphere(0.0);

#[derive(Component, Clone, Copy, Debug, Default)]
pub struct TriggerSource;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occupied(pub u32);

#[derive(Resource, Default, Debug, Clone)]
pub struct TriggerEvents {
    pub entered: Vec<(Entity, Entity)>,
    pub exited: Vec<(Entity, Entity)>,
}

struct Tracked {
    at: Placed,
    inside: SmallVec<[Entity; 4]>,
    stamp: u32,
}

#[derive(Resource, Default)]
#[resource(core)]
pub struct Triggers3D {
    grid: Grid,
    sensors: Vec<Entity>,
    colliders: usize,
    built: bool,
    dirty: bool,
    stamp: u32,
    sources: FastMap<Entity, Tracked>,
    moving: Vec<(Entity, Placed)>,
    near: Vec<u32>,
    inside: Vec<Entity>,
    gone: Vec<Entity>,
    pub checks: u32,
    pub rebuilds: u32,
}

impl Triggers3D {
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub fn sensors(&self) -> &[Entity] {
        &self.sensors
    }

    fn rebuild(&mut self, world: &World) {
        self.dirty = false;
        self.built = true;
        self.rebuilds += 1;
        self.sensors.clear();
        let mut items = std::mem::take(&mut self.grid.items);
        items.clear();
        for (e, c, t) in world.query::<(&Collider3D, &Transform)>() {
            if c.sensor {
                self.sensors.push(e);
                items.push(c.placed(t));
            }
        }
        self.grid = Grid::sensors(items);
    }

    fn gather(&mut self, world: &World, all: bool) {
        self.moving.clear();
        let stamp = self.stamp;
        let mut note = |e: Entity, at: Placed, sources: &mut FastMap<Entity, Tracked>| {
            if let Some(tracked) = sources.get_mut(&e) {
                tracked.stamp = stamp;
                if !all && tracked.at == at {
                    return;
                }
            }
            self.moving.push((e, at));
        };
        for (e, _, t) in world.query::<(&TriggerSource, &Transform)>() {
            let at = match world.get::<Collider3D>(e) {
                Some(c) if !c.sensor => c.placed(t),
                _ => (POINT, t.position),
            };
            note(e, at, &mut self.sources);
        }
        for (e, _, c, t) in world
            .query::<(&Body3D, &Collider3D, &Transform)>()
            .without::<TriggerSource>()
        {
            if !c.sensor {
                note(e, c.placed(t), &mut self.sources);
            }
        }
    }

    fn update(&mut self, world: &World, events: &mut TriggerEvents) {
        self.checks = 0;
        let colliders = world.count::<Collider3D>();
        let all = self.dirty || !self.built || colliders != self.colliders;
        if all {
            self.rebuild(world);
            self.colliders = colliders;
        }
        self.stamp = self.stamp.wrapping_add(1);
        let stamp = self.stamp;
        self.gather(world, all);
        for &(e, at) in &self.moving {
            self.grid.nearby(bounds(at), &mut self.near);
            self.inside.clear();
            for &k in &self.near {
                let sensor = self.sensors[k as usize];
                if sensor == e {
                    continue;
                }
                self.checks += 1;
                if !world.get::<Collider3D>(sensor).is_some_and(|c| c.sensor) {
                    self.dirty = true;
                    continue;
                }
                if gap(at, self.grid.items[k as usize]).1 <= 0.0 {
                    self.inside.push(sensor);
                }
            }
            let tracked = self.sources.entry(e).or_insert_with(|| Tracked {
                at,
                inside: SmallVec::new(),
                stamp,
            });
            tracked.at = at;
            tracked.stamp = stamp;
            for &s in &tracked.inside {
                if !self.inside.contains(&s) {
                    events.exited.push((s, e));
                }
            }
            for &s in &self.inside {
                if !tracked.inside.contains(&s) {
                    events.entered.push((s, e));
                }
            }
            tracked.inside.clear();
            tracked.inside.extend_from_slice(&self.inside);
        }
        for (&e, tracked) in &self.sources {
            if tracked.stamp != stamp {
                for &s in &tracked.inside {
                    events.exited.push((s, e));
                }
                self.gone.push(e);
            }
        }
        for e in self.gone.drain(..) {
            self.sources.remove(&e);
        }
    }
}

fn occupy(world: &mut World, events: &TriggerEvents) {
    for &(s, _) in &events.exited {
        if let Some(o) = world.get_mut::<Occupied>(s) {
            o.0 = o.0.saturating_sub(1);
            if o.0 == 0 {
                world.remove::<Occupied>(s);
            }
        }
    }
    for &(s, _) in &events.entered {
        if !world.is_alive(s) {
            continue;
        }
        match world.get_mut::<Occupied>(s) {
            Some(o) => o.0 += 1,
            None => world.insert(s, Occupied(1)),
        }
    }
}

pub fn invalidate_triggers3d(world: &mut World) {
    world.resource_core_mut::<Triggers3D>().invalidate();
}

pub fn triggers3d_step(world: &mut World) -> SysResult {
    if world.resource::<TriggerEvents>().is_err() {
        world.insert_resource(TriggerEvents::default());
    }
    let mut events = std::mem::take(world.resource_mut::<TriggerEvents>()?);
    events.entered.clear();
    events.exited.clear();
    let mut state = std::mem::take(world.resource_core_mut::<Triggers3D>());
    state.update(world, &mut events);
    *world.resource_core_mut::<Triggers3D>() = state;
    occupy(world, &events);
    *world.resource_mut::<TriggerEvents>()? = events;
    Ok(())
}

impl World {
    pub fn add_triggers3d(&mut self) {
        self.add_system_to(Stage::AfterPhysics, triggers3d_step);
    }

    pub fn add_triggers3d_if(&mut self, condition: impl Fn(&World) -> bool + 'static) {
        self.add_system_to_if(Stage::AfterPhysics, condition, triggers3d_step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn sensor(world: &mut World, at: Vec3) -> Entity {
        let e = world.spawn();
        world.insert(e, Transform::from_pos(at));
        world.insert(e, Collider3D::cylinder(1.0, 1.0).sensor());
        e
    }

    fn source(world: &mut World, at: Vec3) -> Entity {
        let e = world.spawn();
        world.insert(e, Transform::from_pos(at));
        world.insert(e, TriggerSource);
        e
    }

    fn step(world: &mut World) -> TriggerEvents {
        triggers3d_step(world).unwrap();
        world.resource::<TriggerEvents>().unwrap().clone()
    }

    fn put(world: &mut World, e: Entity, at: Vec3) {
        world.get_mut::<Transform>(e).unwrap().position = at;
    }

    #[test]
    fn enter_and_exit_fire_once_per_transition() {
        let mut world = World::new();
        let s = sensor(&mut world, Vec3::ZERO);
        let p = source(&mut world, Vec3::X * 5.0);
        assert!(step(&mut world).entered.is_empty());
        put(&mut world, p, Vec3::X * 0.5);
        let ev = step(&mut world);
        assert_eq!(ev.entered, [(s, p)]);
        assert!(ev.exited.is_empty());
        assert_eq!(world.get::<Occupied>(s), Some(&Occupied(1)));
        for i in 0..3 {
            put(&mut world, p, Vec3::new(0.1 * i as f32, 0.2, 0.0));
            let ev = step(&mut world);
            assert!(ev.entered.is_empty() && ev.exited.is_empty());
        }
        put(&mut world, p, Vec3::Y * 1.5);
        let ev = step(&mut world);
        assert_eq!(ev.exited, [(s, p)]);
        assert!(ev.entered.is_empty());
        assert!(world.get::<Occupied>(s).is_none());
        assert!(step(&mut world).exited.is_empty());
    }

    #[test]
    fn a_source_moves_between_two_sensors() {
        let mut world = World::new();
        let a = sensor(&mut world, Vec3::ZERO);
        let b = sensor(&mut world, Vec3::X * 10.0);
        let p = source(&mut world, Vec3::ZERO);
        let other = source(&mut world, Vec3::X * 10.0);
        let ev = step(&mut world);
        assert_eq!(ev.entered.len(), 2);
        assert!(ev.entered.contains(&(a, p)) && ev.entered.contains(&(b, other)));
        put(&mut world, p, Vec3::X * 9.5);
        let ev = step(&mut world);
        assert_eq!(ev.exited, [(a, p)]);
        assert_eq!(ev.entered, [(b, p)]);
        assert!(world.get::<Occupied>(a).is_none());
        assert_eq!(world.get::<Occupied>(b), Some(&Occupied(2)));
    }

    #[test]
    fn a_despawned_source_exits() {
        let mut world = World::new();
        let s = sensor(&mut world, Vec3::ZERO);
        let p = source(&mut world, Vec3::ZERO);
        step(&mut world);
        world.despawn(p);
        assert_eq!(step(&mut world).exited, [(s, p)]);
        assert!(world.get::<Occupied>(s).is_none());
    }

    #[test]
    fn bodies_count_as_sources() {
        let mut world = World::new();
        let s = sensor(&mut world, Vec3::ZERO);
        let b = world.spawn();
        world.insert(b, Transform::from_pos(Vec3::X * 1.4));
        world.insert(b, Collider3D::sphere(0.5));
        world.insert(b, Body3D::default());
        assert_eq!(step(&mut world).entered, [(s, b)]);
    }

    #[test]
    fn still_sources_do_not_scan_sensors() {
        let mut world = World::new();
        for x in 0..40 {
            for z in 0..40 {
                sensor(&mut world, Vec3::new(x as f32 * 3.0, 0.0, z as f32 * 3.0));
            }
        }
        let p = source(&mut world, Vec3::new(30.0, 0.0, 30.0));
        step(&mut world);
        let state = world.resource_core::<Triggers3D>();
        assert_eq!(state.sensors().len(), 1600);
        assert!(state.checks <= 8, "{}", state.checks);
        let rebuilds = state.rebuilds;
        for _ in 0..5 {
            step(&mut world);
            assert_eq!(world.resource_core::<Triggers3D>().checks, 0);
        }
        put(&mut world, p, Vec3::new(31.0, 0.0, 30.0));
        step(&mut world);
        let state = world.resource_core::<Triggers3D>();
        assert!(state.checks > 0 && state.checks <= 8, "{}", state.checks);
        assert_eq!(state.rebuilds, rebuilds);
    }

    #[test]
    fn a_moved_sensor_needs_an_invalidate() {
        let mut world = World::new();
        let s = sensor(&mut world, Vec3::ZERO);
        let p = source(&mut world, Vec3::X * 5.0);
        step(&mut world);
        put(&mut world, s, Vec3::X * 5.0);
        invalidate_triggers3d(&mut world);
        assert_eq!(step(&mut world).entered, [(s, p)]);
    }
}
