use glam::{DVec2, DVec3, Vec2, Vec3};

const ACCELERATION_TRUST: f64 = 0.5;
const CORRECTION_RATE: f64 = 14.0;
pub(super) const SEEN: usize = 5;
const SUDDEN: f64 = 4.0;

pub trait Predict: Copy {
    fn since(self, before: Self) -> DVec3;

    fn moved(self, by: DVec3) -> Self;
}

impl Predict for f32 {
    fn since(self, before: f32) -> DVec3 {
        DVec3::X * (self as f64 - before as f64)
    }

    fn moved(self, by: DVec3) -> f32 {
        self + by.x as f32
    }
}

impl Predict for Vec2 {
    fn since(self, before: Vec2) -> DVec3 {
        (self - before).as_dvec2().extend(0.0)
    }

    fn moved(self, by: DVec3) -> Vec2 {
        self + by.truncate().as_vec2()
    }
}

impl Predict for Vec3 {
    fn since(self, before: Vec3) -> DVec3 {
        (self - before).as_dvec3()
    }

    fn moved(self, by: DVec3) -> Vec3 {
        self + by.as_vec3()
    }
}

impl Predict for DVec2 {
    fn since(self, before: DVec2) -> DVec3 {
        (self - before).extend(0.0)
    }

    fn moved(self, by: DVec3) -> DVec2 {
        self + by.truncate()
    }
}

pub struct Foresight<S> {
    pub(super) seen: [(f64, S); SEEN],
    pub(super) ahead: f64,
    pub(super) dt: f64,
    pub(super) fresh: bool,
    pub(super) still: bool,
}

fn steady(a: DVec3, b: DVec3) -> DVec3 {
    let pick = |a: f64, b: f64| match a * b > 0.0 {
        true if a.abs() < b.abs() => a,
        true => b,
        false => 0.0,
    };
    DVec3::new(pick(a.x, b.x), pick(a.y, b.y), pick(a.z, b.z))
}

impl<S> Foresight<S> {
    pub fn guess<T: Predict>(&self, shown: T, field: impl Fn(&S) -> T) -> T {
        let place = |i: usize| field(&self.seen[i].1);
        let gap = |i: usize| (self.seen[i + 1].0 - self.seen[i].0).max(f64::EPSILON);
        let speed = |i: usize| place(i + 1).since(place(i)) / gap(i);
        let change = |i: usize| (speed(i + 1) - speed(i)) * 2.0 / (gap(i) + gap(i + 1));
        let (last, latest) = (place(SEEN - 1), speed(SEEN - 2));
        let (velocity, acceleration) = if self.still {
            (DVec3::ZERO, DVec3::ZERO)
        } else {
            let acceleration = steady(change(2), steady(change(1), change(0)));
            (
                steady(latest, speed(SEEN - 3)),
                acceleration * ACCELERATION_TRUST,
            )
        };
        let target = last.moved((velocity + acceleration * (self.ahead / 2.0)) * self.ahead);
        let carried = shown.moved((velocity + acceleration * self.ahead) * self.dt);
        let error = target.since(carried);
        let sudden = latest.length() > velocity.length() * SUDDEN;
        if self.fresh && sudden && error.length() < latest.length() * gap(SEEN - 2) * 2.0 {
            return target;
        }
        carried.moved(error * (1.0 - (-CORRECTION_RATE * self.dt).exp()))
    }
}
