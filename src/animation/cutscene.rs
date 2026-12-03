use glam::{EulerRot, Quat, Vec3};

use crate::animation::{Bezier, Ease, Shot};
use crate::ecs::prelude::*;
use crate::render::d3::{Camera, MainCam};

#[derive(Clone, Copy, Debug)]
pub struct Move {
    pub entity: Entity,
    pub path: Bezier,
    pub ease: Ease,
    pub face: bool,
}

impl Move {
    pub fn new(entity: Entity, path: Bezier) -> Self {
        Move {
            entity,
            path,
            ease: Ease::InOutQuad,
            face: false,
        }
    }

    pub fn ease(mut self, ease: Ease) -> Self {
        self.ease = ease;
        self
    }

    pub fn facing(mut self) -> Self {
        self.face = true;
        self
    }

    fn pose(&self, t: f32) -> (Vec3, Option<Quat>) {
        let k = self.ease.apply(t.clamp(0.0, 1.0));
        let at = self.path.at(k);
        if !self.face {
            return (at, None);
        }
        let ahead = self.path.at((k + 0.01).min(1.0));
        let behind = self.path.at((k - 0.01).max(0.0));
        let dir = (ahead - behind).try_normalize();
        let rot = dir.map(|d| {
            let yaw = (-d.x).atan2(-d.z);
            let pitch = d.y.clamp(-1.0, 1.0).asin();
            Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0)
        });
        (at, rot)
    }
}

#[derive(Clone, Debug)]
pub struct Beat {
    pub shot: Option<Shot>,
    pub moves: Vec<Move>,
    pub duration: f32,
    pub cue: Option<String>,
    pub hold: bool,
}

impl Beat {
    pub fn new(duration: f32) -> Self {
        Beat {
            shot: None,
            moves: Vec::new(),
            duration,
            cue: None,
            hold: false,
        }
    }

    pub fn shot(mut self, shot: Shot) -> Self {
        self.shot = Some(shot);
        self
    }

    pub fn moving(mut self, m: Move) -> Self {
        self.moves.push(m);
        self
    }

    pub fn cue(mut self, name: &str) -> Self {
        self.cue = Some(name.to_string());
        self
    }

    pub fn hold(mut self) -> Self {
        self.hold = true;
        self
    }
}

#[derive(Resource, Clone, Debug)]
pub struct Cutscene {
    pub beats: Vec<Beat>,
    pub index: usize,
    pub time: f32,
    pub fade: f32,
    cued: bool,
    released: bool,
    cues: Vec<String>,
}

impl Cutscene {
    pub fn new(beats: Vec<Beat>) -> Self {
        Cutscene {
            beats,
            index: 0,
            time: 0.0,
            fade: 0.8,
            cued: false,
            released: false,
            cues: Vec::new(),
        }
    }

    pub fn fade(mut self, seconds: f32) -> Self {
        self.fade = seconds;
        self
    }

    pub fn current(&self) -> Option<&Beat> {
        self.beats.get(self.index)
    }

    pub fn finished(&self) -> bool {
        self.index >= self.beats.len()
    }

    pub fn release(&mut self) {
        self.released = true;
    }

    pub fn waiting(&self) -> bool {
        self.current()
            .is_some_and(|b| b.hold && !self.released && self.time >= b.duration)
    }

    pub fn skip(&mut self) {
        self.index = self.beats.len();
    }

    pub fn take_cues(&mut self) -> Vec<String> {
        std::mem::take(&mut self.cues)
    }

    pub fn advance(&mut self, dt: f32) {
        loop {
            let Some(beat) = self.beats.get(self.index) else {
                return;
            };
            if !self.cued {
                self.cued = true;
                if let Some(cue) = &beat.cue {
                    self.cues.push(cue.clone());
                }
            }
            let (duration, hold) = (beat.duration, beat.hold);
            if self.time < duration {
                self.time = (self.time + dt).min(duration);
                return;
            }
            if hold && !self.released {
                return;
            }
            self.index += 1;
            self.time = 0.0;
            self.cued = false;
            self.released = false;
        }
    }

    pub fn darkness(&self) -> f32 {
        if self.fade <= 0.0 || self.beats.is_empty() {
            return 0.0;
        }
        let total: f32 = self.beats.iter().map(|b| b.duration).sum();
        let before: f32 = self.beats[..self.index.min(self.beats.len())]
            .iter()
            .map(|b| b.duration)
            .sum();
        let at = before + self.time;
        let into = at / self.fade;
        let out = (total - at) / self.fade;
        (1.0 - into.min(out)).clamp(0.0, 1.0)
    }

    fn progress(&self) -> f32 {
        self.current()
            .map_or(1.0, |b| self.time / b.duration.max(1e-4))
    }
}

pub fn cutscene_update(world: &mut World) -> SysResult {
    let dt = world.resource::<Time>()?.dt;
    let Ok(scene) = world.resource_mut::<Cutscene>() else {
        return Ok(());
    };
    scene.advance(dt);
    let Some(beat) = scene.current().cloned() else {
        return Ok(());
    };
    let t = scene.progress();
    if let Some(shot) = &beat.shot {
        let (at, rot, fov) = shot.pose(t);
        if let Some((_, tr, cam)) = world
            .query_mut::<(&mut Transform, &mut Camera)>()
            .with::<MainCam>()
            .single()
        {
            tr.position = at;
            tr.rotation = rot;
            cam.fov = fov;
        }
    }
    for m in &beat.moves {
        let (at, rot) = m.pose(t);
        if let Some(tr) = world.get_mut::<Transform>(m.entity) {
            tr.position = at;
            if let Some(rot) = rot {
                tr.rotation = rot;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn still() -> Shot {
        Shot::new(Bezier::still(Vec3::ZERO), Bezier::still(Vec3::NEG_Z), 1.0)
    }

    #[test]
    fn beats_fire_cues_once_and_run_in_order() {
        let mut c = Cutscene::new(vec![
            Beat::new(1.0).shot(still()).cue("a"),
            Beat::new(1.0).cue("b"),
        ]);
        c.advance(0.5);
        assert_eq!(c.take_cues(), vec!["a".to_string()]);
        c.advance(0.2);
        assert!(c.take_cues().is_empty());
        c.advance(0.5);
        c.advance(0.0);
        assert_eq!(c.index, 1);
        assert_eq!(c.take_cues(), vec!["b".to_string()]);
        c.advance(2.0);
        c.advance(0.0);
        assert!(c.finished());
    }

    #[test]
    fn held_beat_waits_for_release() {
        let mut c = Cutscene::new(vec![Beat::new(1.0).hold(), Beat::new(1.0)]);
        c.advance(3.0);
        c.advance(3.0);
        assert_eq!(c.index, 0);
        assert!(c.waiting());
        c.release();
        c.advance(0.0);
        assert_eq!(c.index, 1);
    }

    #[test]
    fn moves_follow_the_path_and_face_forward() {
        let m = Move::new(
            World::new().spawn(),
            Bezier::line(Vec3::ZERO, Vec3::new(0.0, 0.0, -10.0)),
        )
        .ease(Ease::Linear)
        .facing();
        let (at, rot) = m.pose(0.5);
        assert!(at.distance(Vec3::new(0.0, 0.0, -5.0)) < 1e-4);
        assert!((rot.unwrap() * Vec3::NEG_Z).distance(Vec3::NEG_Z) < 1e-4);
    }
}
