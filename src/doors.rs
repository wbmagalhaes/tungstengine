use crate::animation::Curve;
use crate::ecs::prelude::*;
use crate::math::{Quat, Vec3};
use crate::physics::d3::{Collider3D, Occupied, invalidate_triggers3d};

const FLOOR_SLACK: f32 = 0.5;

#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ProximityDoor {
    pub center: Vec3,
    pub reach: f32,
    pub height: f32,
    pub locked: bool,
    pub open: bool,
    pub progress: f32,
    pub shown: f32,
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
            shown: -1.0,
        }
    }

    pub fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    pub fn wants_open(&self, occupied: bool) -> bool {
        occupied && !self.locked
    }

    pub fn sensor_center(&self) -> Vec3 {
        self.center + Vec3::Y * (self.height - FLOOR_SLACK) / 2.0
    }

    pub fn sensor(&self, at: Vec3) -> Collider3D {
        Collider3D::cylinder(self.reach, (self.height + FLOOR_SLACK) / 2.0)
            .offset(self.sensor_center() - at)
            .sensor()
    }
}

#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct DoorLeaf {
    pub door: Entity,
    pub closed: Vec3,
    pub open: Vec3,
    pub closed_scale: Vec3,
    pub open_scale: Vec3,
    pub rotation: Quat,
    pub pivot: Vec3,
    pub axis: Vec3,
    pub angle: f32,
    pub phase: (f32, f32),
}

impl DoorLeaf {
    pub fn slide(door: Entity, closed: Vec3, travel: Vec3, scale: Vec3) -> Self {
        DoorLeaf {
            door,
            closed,
            open: closed + travel,
            closed_scale: scale,
            open_scale: scale,
            rotation: Quat::IDENTITY,
            pivot: closed,
            axis: Vec3::Y,
            angle: 0.0,
            phase: (0.0, 1.0),
        }
    }

    pub fn rotated(mut self, rotation: Quat) -> Self {
        self.rotation = rotation;
        self
    }

    pub fn swing(mut self, pivot: Vec3, axis: Vec3, angle: f32) -> Self {
        self.pivot = pivot;
        self.axis = axis.normalize_or(Vec3::Y);
        self.angle = angle;
        self
    }

    pub fn during(mut self, from: f32, to: f32) -> Self {
        self.phase = (from, to);
        self
    }

    pub fn local(&self, t: f32) -> f32 {
        let (a, b) = self.phase;
        ((t - a) / (b - a).max(1e-4)).clamp(0.0, 1.0)
    }

    pub fn shown(&self, t: f32) -> (Vec3, Vec3) {
        let (p, s, _) = self.pose(t);
        (p, s)
    }

    pub fn pose(&self, t: f32) -> (Vec3, Vec3, Quat) {
        let k = self.local(t);
        let turn = Quat::from_axis_angle(self.axis, self.angle * k);
        let slid = self.closed.lerp(self.open, k);
        let position = self.pivot + turn * (slid - self.pivot);
        (
            position,
            self.closed_scale.lerp(self.open_scale, k),
            turn * self.rotation,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorEvent {
    Opening(Entity),
    Closing(Entity),
}

pub fn sync_sensors(world: &mut World) {
    let mut bare: Vec<(Entity, Vec3)> = Vec::new();
    for (e, d) in world.query::<&ProximityDoor>().without::<Transform>() {
        bare.push((e, d.center));
    }
    for (e, at) in bare {
        world.insert(e, Transform::from_pos(at));
    }
    let mut stale: Vec<(Entity, Collider3D)> = Vec::new();
    for (e, d, t) in world.query::<(&ProximityDoor, &Transform)>() {
        let want = d.sensor(t.position);
        let same = world
            .get::<Collider3D>(e)
            .is_some_and(|c| c.sensor && c.shape == want.shape && c.offset == want.offset);
        if !same {
            stale.push((e, want));
        }
    }
    if stale.is_empty() {
        return;
    }
    for (e, sensor) in stale {
        world.insert(e, sensor);
    }
    invalidate_triggers3d(world);
}

fn advance(
    (e, d): (Entity, &mut ProximityDoor),
    occupied: bool,
    rate: f32,
    curve: &Curve,
    events: &mut Vec<DoorEvent>,
    live: &mut Vec<(Entity, f32)>,
) {
    let want = d.wants_open(occupied);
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
    let k = curve.eval(d.progress).clamp(0.0, 1.0);
    if k != d.shown || k > 0.0 {
        d.shown = k;
        live.push((e, k));
    }
}

pub fn drive(world: &mut World, dt: f32, seconds: f32, curve: &Curve) -> Vec<DoorEvent> {
    sync_sensors(world);
    let rate = dt / seconds.max(0.01);
    let mut events = Vec::new();
    let mut live: Vec<(Entity, f32)> = Vec::new();
    for (e, d) in world.query_mut::<&mut ProximityDoor>().with::<Occupied>() {
        advance((e, d), true, rate, curve, &mut events, &mut live);
    }
    for (e, d) in world
        .query_mut::<&mut ProximityDoor>()
        .without::<Occupied>()
    {
        advance((e, d), false, rate, curve, &mut events, &mut live);
    }
    if live.is_empty() {
        return events;
    }
    for (_, t, leaf) in world.query_mut::<(&mut Transform, &DoorLeaf)>() {
        if let Some(&(_, k)) = live.iter().find(|(d, _)| *d == leaf.door) {
            let (position, scale, rotation) = leaf.pose(k);
            t.position = position;
            t.scale = scale;
            t.rotation = rotation;
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::d3::{TriggerSource, triggers3d_step};

    const VIEWER: Entity = Entity {
        id: 0,
        generation: 0,
    };

    fn world_with_door(locked: bool) -> (World, Entity, Entity) {
        let mut world = World::new();
        let viewer = world.spawn();
        assert_eq!(viewer, VIEWER);
        world.insert(viewer, Transform::from_pos(Vec3::new(0.0, 0.0, 50.0)));
        world.insert(viewer, TriggerSource);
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
        world.get_mut::<Transform>(VIEWER).unwrap().position = viewer;
        (0..steps)
            .flat_map(|_| {
                triggers3d_step(world).unwrap();
                drive(world, 0.1, 0.5, &curve)
            })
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
    fn a_leaf_moves_only_inside_its_phase_and_swings_round_its_pivot() {
        let door = World::new().spawn();
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let leaf = DoorLeaf::slide(door, Vec3::new(-1.0, 0.0, 0.0), Vec3::ZERO, Vec3::ONE)
            .swing(Vec3::ZERO, Vec3::Y, std::f32::consts::FRAC_PI_2)
            .during(0.5, 1.0);
        assert_eq!(leaf.pose(0.4).0, Vec3::new(-1.0, 0.0, 0.0));
        let (p, _, r) = leaf.pose(1.0);
        assert!((p - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-5, "{p:?}");
        assert!(r.angle_between(turn) < 1e-3);
        let spin = leaf.swing(Vec3::ZERO, Vec3::Z, std::f32::consts::TAU);
        assert!(
            spin.pose(0.75)
                .2
                .angle_between(Quat::from_rotation_z(std::f32::consts::PI))
                < 1e-3
        );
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

    #[test]
    fn a_door_follows_its_sensor_occupancy() {
        let (mut world, door, _) = world_with_door(false);
        run(&mut world, Vec3::new(0.0, 0.0, 50.0), 2);
        assert!(world.get::<Collider3D>(door).unwrap().sensor);
        assert!(world.get::<Occupied>(door).is_none());
        run(&mut world, Vec3::new(1.9, 2.3, 0.0), 1);
        assert_eq!(world.get::<Occupied>(door), Some(&Occupied(1)));
        assert!(world.get::<ProximityDoor>(door).unwrap().open);
        run(&mut world, Vec3::new(2.1, 0.0, 0.0), 1);
        assert!(world.get::<Occupied>(door).is_none());
        assert!(!world.get::<ProximityDoor>(door).unwrap().open);
    }

    #[test]
    fn a_locked_door_ignores_occupancy_until_unlocked() {
        let (mut world, door, _) = world_with_door(true);
        run(&mut world, Vec3::ZERO, 5);
        assert_eq!(world.get::<Occupied>(door), Some(&Occupied(1)));
        assert!(!world.get::<ProximityDoor>(door).unwrap().open);
        world.get_mut::<ProximityDoor>(door).unwrap().locked = false;
        assert_eq!(
            run(&mut world, Vec3::ZERO, 1),
            vec![DoorEvent::Opening(door)]
        );
    }

    #[test]
    fn a_new_reach_resizes_the_sensor() {
        let (mut world, door, _) = world_with_door(false);
        run(&mut world, Vec3::new(3.0, 0.0, 0.0), 2);
        assert!(!world.get::<ProximityDoor>(door).unwrap().open);
        world.get_mut::<ProximityDoor>(door).unwrap().reach = 4.0;
        run(&mut world, Vec3::new(3.0, 0.0, 0.0), 2);
        assert!(world.get::<ProximityDoor>(door).unwrap().open);
    }
}
