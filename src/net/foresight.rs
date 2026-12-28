use glam::{DVec2, DVec3, Vec2, Vec3};

const ACCELERATION_TRUST: f64 = 0.5;
const QUICKEST_CORRECTION: f64 = 0.03;
const SLOWEST_CORRECTION: f64 = 0.2;
pub(super) const SEEN: usize = 5;
const SUDDEN: f64 = 4.0 * 4.0;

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
    pub(super) rates: [f64; SEEN - 1],
    pub(super) ahead: f64,
    pub(super) dt: f64,
    pub(super) pull: f64,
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

pub(super) fn pull(dt: f64, transit: f64) -> f64 {
    let time = transit.clamp(QUICKEST_CORRECTION, SLOWEST_CORRECTION);
    1.0 - (-dt / time).exp()
}

pub(super) fn rates<S>(seen: &[(f64, S); SEEN]) -> [f64; SEEN - 1] {
    std::array::from_fn(|i| 1.0 / (seen[i + 1].0 - seen[i].0).max(f64::EPSILON))
}

impl<S> Foresight<S> {
    fn motion<T: Predict>(&self, field: impl Fn(&S) -> T) -> (DVec3, DVec3, DVec3) {
        let places: [T; SEEN] = std::array::from_fn(|i| field(&self.seen[i].1));
        let speeds: [DVec3; SEEN - 1] =
            std::array::from_fn(|i| places[i + 1].since(places[i]) * self.rates[i]);
        let changes: [DVec3; SEEN - 2] =
            std::array::from_fn(|i| (speeds[i + 1] - speeds[i]) * self.rates[i + 1]);
        let latest = speeds[SEEN - 2];
        let velocity = steady(latest, speeds[SEEN - 3]);
        let acceleration = steady(changes[2], steady(changes[1], changes[0]));
        (latest, velocity, acceleration * ACCELERATION_TRUST)
    }

    pub fn guess<T: Predict>(&self, shown: T, field: impl Fn(&S) -> T) -> T {
        let last = field(&self.seen[SEEN - 1].1);
        if self.still {
            return shown.moved(last.since(shown) * self.pull);
        }
        let (latest, velocity, acceleration) = self.motion(&field);
        let target = last.moved((velocity + acceleration * (self.ahead * 0.5)) * self.ahead);
        let carried = shown.moved((velocity + acceleration * self.ahead) * self.dt);
        let error = target.since(carried);
        if self.fresh && latest.length_squared() > velocity.length_squared() * SUDDEN {
            let hop = last.since(field(&self.seen[SEEN - 2].1));
            if error.length_squared() < hop.length_squared() * 4.0 {
                return target;
            }
        }
        carried.moved(error * self.pull)
    }
}
