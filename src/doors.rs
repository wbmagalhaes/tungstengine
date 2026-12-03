use crate::animation::Curve;
use crate::ecs::prelude::*;
use crate::math::Vec3;

#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ProximityDoor {
    pub center: Vec3,
    pub reach: f32,
    pub height: f32,
    pub locked: bool,
    pub open: bool,
    pub progress: f32,
}

impl ProximityDoor {
    pub fn new(center: Vec3, reach: f32, height: f32) -> Self {
        ProximityDoor {
            center,
            reach,
            height,
            locked: false,
            open: false,
            progress: 0.0,
        }
    }

    pub fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    pub fn wants_open(&self, viewer: Vec3) -> bool {
        if self.locked {
            return false;
        }
        let d = viewer - self.center;
        d.x.hypot(d.z) <= self.reach && d.y >= -0.5 && d.y <= self.height
    }
}

#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct DoorLeaf {
    pub door: Entity,
    pub closed: Vec3,
    pub open: Vec3,
    pub closed_scale: Vec3,
    pub open_scale: Vec3,
}

impl DoorLeaf {
    pub fn slide(door: Entity, closed: Vec3, travel: Vec3, scale: Vec3) -> Self {
        DoorLeaf {
            door,
            closed,
            open: closed + travel,
            closed_scale: scale,
            open_scale: scale,
        }
    }

    pub fn shown(&self, t: f32) -> (Vec3, Vec3) {
        (
            self.closed.lerp(self.open, t),
            self.closed_scale.lerp(self.open_scale, t),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorEvent {
    Opening(Entity),
    Closing(Entity),
}

pub fn drive(
    world: &mut World,
    viewer: Vec3,
    dt: f32,
    seconds: f32,
    curve: &Curve,
) -> Vec<DoorEvent> {
    let rate = dt / seconds.max(0.01);
    let mut events = Vec::new();
    let mut shown = std::collections::HashMap::new();
    for (e, d) in world.query_mut::<(&mut ProximityDoor,)>() {
        let want = d.wants_open(viewer);
        if want != d.open {
            d.open = want;
            events.push(if want {
                DoorEvent::Opening(e)
            } else {
                DoorEvent::Closing(e)
            });
        }
        let target = if d.open { 1.0 } else { 0.0 };
        d.progress = if d.progress < target {
            (d.progress + rate).min(target)
        } else {
            (d.progress - rate).max(target)
        };
        shown.insert(e, curve.eval(d.progress).clamp(0.0, 1.0));
    }
    for (_, t, leaf) in world.query_mut::<(&mut Transform, &DoorLeaf)>() {
        if let Some(&k) = shown.get(&leaf.door) {
            let (position, scale) = leaf.shown(k);
            t.position = position;
            t.scale = scale;
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world_with_door(locked: bool) -> (World, Entity, Entity) {
        let mut world = World::new();
        let door = world.spawn();
        world.insert(
            door,
            ProximityDoor::new(Vec3::ZERO, 2.0, 2.4).locked(locked),
        );
        let leaf = world.spawn();
        world.insert(leaf, Transform::default());
        world.insert(
            leaf,
            DoorLeaf::slide(door, Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::ONE),
        );
        (world, door, leaf)
    }

    fn run(world: &mut World, viewer: Vec3, steps: usize) -> Vec<DoorEvent> {
        let curve = Curve::default();
        (0..steps)
            .flat_map(|_| drive(world, viewer, 0.1, 0.5, &curve))
            .collect()
    }

    #[test]
    fn a_door_opens_near_the_viewer_and_closes_when_it_leaves() {
        let (mut world, door, leaf) = world_with_door(false);
        let near = run(&mut world, Vec3::new(0.0, 0.0, 1.5), 10);
        assert_eq!(near, vec![DoorEvent::Opening(door)]);
        assert_eq!(world.get::<ProximityDoor>(door).unwrap().progress, 1.0);
        assert!(world.get::<Transform>(leaf).unwrap().position.x > 0.99);
        let far = run(&mut world, Vec3::new(0.0, 0.0, 5.0), 10);
        assert_eq!(far, vec![DoorEvent::Closing(door)]);
        assert_eq!(world.get::<Transform>(leaf).unwrap().position.x, 0.0);
    }

    #[test]
    fn a_locked_door_stays_shut() {
        let (mut world, door, leaf) = world_with_door(true);
        assert!(run(&mut world, Vec3::ZERO, 10).is_empty());
        assert_eq!(world.get::<ProximityDoor>(door).unwrap().progress, 0.0);
        assert_eq!(world.get::<Transform>(leaf).unwrap().position.x, 0.0);
    }

    #[test]
    fn a_door_ignores_viewers_on_other_floors() {
        let (mut world, door, _) = world_with_door(false);
        run(&mut world, Vec3::new(0.0, 5.0, 0.0), 5);
        assert!(!world.get::<ProximityDoor>(door).unwrap().open);
    }
}
