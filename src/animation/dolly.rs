use glam::{EulerRot, Quat, Vec3};

use crate::animation::{Curve, Ease};
use crate::ecs::prelude::*;
use crate::render::d3::Camera;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bezier {
    pub points: [Vec3; 4],
}

impl Bezier {
    pub fn new(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Self {
        Bezier {
            points: [a, b, c, d],
        }
    }

    pub fn still(at: Vec3) -> Self {
        Bezier::new(at, at, at, at)
    }

    pub fn line(from: Vec3, to: Vec3) -> Self {
        Bezier::new(from, from.lerp(to, 1.0 / 3.0), from.lerp(to, 2.0 / 3.0), to)
    }

    pub fn at(&self, t: f32) -> Vec3 {
        let [a, b, c, d] = self.points;
        let u = 1.0 - t;
        a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Shot {
    pub path: Bezier,
    pub look: Bezier,
    pub fov: (f32, f32),
    pub roll: (f32, f32),
    pub duration: f32,
    pub curve: Curve,
}

impl Shot {
    pub fn new(path: Bezier, look: Bezier, duration: f32) -> Self {
        Shot {
            path,
            look,
            fov: (std::f32::consts::FRAC_PI_4, std::f32::consts::FRAC_PI_4),
            roll: (0.0, 0.0),
            duration,
            curve: Curve::Ease(Ease::InOutQuad),
        }
    }

    pub fn fov(mut self, from: f32, to: f32) -> Self {
        self.fov = (from, to);
        self
    }

    pub fn roll(mut self, from: f32, to: f32) -> Self {
        self.roll = (from, to);
        self
    }

    pub fn ease(mut self, ease: Ease) -> Self {
        self.curve = Curve::Ease(ease);
        self
    }

    pub fn curve(mut self, curve: Curve) -> Self {
        self.curve = curve;
        self
    }

    pub fn pose(&self, t: f32) -> (Vec3, Quat, f32) {
        let k = self.curve.eval(t.clamp(0.0, 1.0));
        let at = self.path.at(k);
        let target = self.look.at(k);
        let dir = (target - at).try_normalize().unwrap_or(Vec3::NEG_Z);
        let yaw = (-dir.x).atan2(-dir.z);
        let pitch = dir.y.clamp(-1.0, 1.0).asin();
        let roll = self.roll.0 + (self.roll.1 - self.roll.0) * k;
        let rot = Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll);
        let fov = self.fov.0 + (self.fov.1 - self.fov.0) * k;
        (at, rot, fov)
    }
}

#[derive(Component, Clone, Debug)]
pub struct Dolly {
    pub shots: Vec<Shot>,
    pub index: usize,
    pub time: f32,
    pub fade: f32,
    pub looping: bool,
    pub paused: bool,
}

impl Dolly {
    pub fn new(shots: Vec<Shot>) -> Self {
        Dolly {
            shots,
            index: 0,
            time: 0.0,
            fade: 0.6,
            looping: true,
            paused: false,
        }
    }

    pub fn fade(mut self, seconds: f32) -> Self {
        self.fade = seconds;
        self
    }

    pub fn current(&self) -> Option<&Shot> {
        self.shots.get(self.index)
    }

    pub fn finished(&self) -> bool {
        !self.looping
            && self.index + 1 >= self.shots.len()
            && self.current().is_none_or(|s| self.time >= s.duration)
    }

    pub fn advance(&mut self, dt: f32) {
        if self.paused || self.shots.is_empty() {
            return;
        }
        self.time += dt;
        while let Some(shot) = self.current() {
            if self.time < shot.duration {
                break;
            }
            if self.index + 1 >= self.shots.len() {
                if !self.looping {
                    self.time = shot.duration;
                    break;
                }
                self.time -= shot.duration;
                self.index = 0;
            } else {
                self.time -= shot.duration;
                self.index += 1;
            }
        }
    }

    pub fn darkness(&self) -> f32 {
        self.cut_phase()
            .map_or(0.0, |p| (1.0 - (p - 0.5).abs() * 2.0).clamp(0.0, 1.0))
    }

    pub fn cut_phase(&self) -> Option<f32> {
        let shot = self.current()?;
        if self.fade <= 0.0 {
            return None;
        }
        let into = self.time / self.fade;
        let out = (shot.duration - self.time) / self.fade;
        if out < 1.0 && out <= into {
            Some(0.5 * (1.0 - out.max(0.0)))
        } else if into < 1.0 {
            Some(0.5 + 0.5 * into.max(0.0))
        } else {
            None
        }
    }

    pub fn cut(&mut self) {
        let fade = self.fade;
        if let Some(shot) = self.current() {
            self.time = (shot.duration - fade * 1.5).max(0.0);
        }
        self.paused = false;
    }

    pub fn pose(&self) -> Option<(Vec3, Quat, f32)> {
        let shot = self.current()?;
        Some(shot.pose(self.time / shot.duration.max(1e-4)))
    }
}

pub fn dolly_update(world: &mut World) -> SysResult {
    let dt = world.resource::<Time>()?.dt;
    for (_, t, cam, d) in world.query_mut::<(&mut Transform, &mut Camera, &mut Dolly)>() {
        d.advance(dt);
        if let Some((at, rot, fov)) = d.pose() {
            t.position = at;
            t.rotation = rot;
            cam.fov = fov;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_hits_its_ends() {
        let b = Bezier::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z);
        assert!(b.at(0.0).distance(Vec3::ZERO) < 1e-6);
        assert!(b.at(1.0).distance(Vec3::Z) < 1e-6);
        let l = Bezier::line(Vec3::ZERO, Vec3::new(3.0, 0.0, 0.0));
        assert!(l.at(0.5).distance(Vec3::new(1.5, 0.0, 0.0)) < 1e-5);
    }

    #[test]
    fn shot_looks_at_its_target() {
        let shot = Shot::new(
            Bezier::still(Vec3::ZERO),
            Bezier::still(Vec3::new(0.0, 0.0, -5.0)),
            2.0,
        )
        .fov(0.5, 1.0)
        .ease(Ease::Linear);
        let (_, rot, fov) = shot.pose(0.5);
        assert!((rot * Vec3::NEG_Z).distance(Vec3::NEG_Z) < 1e-5);
        assert!((fov - 0.75).abs() < 1e-5);
        let side = Shot::new(Bezier::still(Vec3::ZERO), Bezier::still(Vec3::X), 1.0);
        assert!((side.pose(0.0).1 * Vec3::NEG_Z).distance(Vec3::X) < 1e-5);
    }

    #[test]
    fn dolly_walks_shots_and_fades_at_cuts() {
        let s = Shot::new(Bezier::still(Vec3::ZERO), Bezier::still(Vec3::NEG_Z), 2.0);
        let mut d = Dolly::new(vec![s, s]).fade(0.5);
        assert!(d.darkness() > 0.99);
        d.advance(1.0);
        assert_eq!(d.index, 0);
        assert!(d.darkness() < 0.01);
        d.advance(1.5);
        assert_eq!(d.index, 1);
        d.advance(2.0);
        assert_eq!(d.index, 0);
        d.looping = false;
        d.index = 1;
        d.time = 0.0;
        d.advance(5.0);
        assert!(d.finished());
    }

    #[test]
    fn cut_phase_crosses_the_cut_at_half() {
        let s = Shot::new(Bezier::still(Vec3::ZERO), Bezier::still(Vec3::NEG_Z), 2.0);
        let mut d = Dolly::new(vec![s, s]).fade(0.5);
        d.advance(1.0);
        assert_eq!(d.cut_phase(), None);
        d.advance(0.75);
        assert!((d.cut_phase().unwrap() - 0.25).abs() < 1e-4);
        assert!((d.darkness() - 0.5).abs() < 1e-4);
        d.advance(0.5);
        assert!((d.cut_phase().unwrap() - 0.75).abs() < 1e-4);
        d.cut();
        assert!(d.cut_phase().is_none());
        d.advance(0.5);
        assert!(d.cut_phase().is_some());
    }
}
