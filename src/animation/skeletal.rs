use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};

use crate::ecs::prelude::*;
use crate::render::d3::{Renderer, Sleeping};

pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    pub base: Mat4,
    pub bind_local: Mat4,
    pub inv_bind_world: Mat4,
}

#[derive(Default)]
pub struct JointAnim {
    pub trans: Vec<(f32, Vec3)>,
    pub rot: Vec<(f32, Quat)>,
    pub scale: Vec<(f32, Vec3)>,
}

pub struct Clip {
    pub name: String,
    pub duration: f32,
    pub joints: Vec<JointAnim>,
}

pub struct Skeleton {
    pub joints: Vec<Joint>,
    pub clips: Vec<Clip>,
}

impl Skeleton {
    pub fn joint_index(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    pub fn clip_index(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }
}

#[derive(Component, Clone)]
pub struct Animator {
    skeleton: Arc<Skeleton>,
    clip: usize,
    pub time: f32,
    pub speed: f32,
    pub looping: bool,
    pub playing: bool,
    pub fade_dur: f32,
    prev: Option<usize>,
    prev_time: f32,
    fade: f32,
    deltas: Vec<Mat4>,
    cursors: Vec<[usize; 3]>,
    prev_cursors: Vec<[usize; 3]>,
}

impl Animator {
    pub fn new(skeleton: Arc<Skeleton>) -> Self {
        let count = skeleton.joints.len();
        Animator {
            skeleton,
            clip: 0,
            time: 0.0,
            speed: 1.0,
            looping: true,
            playing: true,
            fade_dur: 0.15,
            prev: None,
            prev_time: 0.0,
            fade: 1.0,
            deltas: vec![Mat4::IDENTITY; count],
            cursors: vec![[0; 3]; count],
            prev_cursors: vec![[0; 3]; count],
        }
    }

    pub fn skeleton(&self) -> &Skeleton {
        &self.skeleton
    }

    pub fn joint(&self, name: &str) -> Option<usize> {
        self.skeleton.joint_index(name)
    }

    pub fn set_delta(&mut self, joint: usize, delta: Mat4) {
        if let Some(d) = self.deltas.get_mut(joint) {
            *d = delta;
        }
    }

    pub fn clips(&self) -> impl Iterator<Item = &str> {
        self.skeleton.clips.iter().map(|c| c.name.as_str())
    }

    pub fn current(&self) -> Option<&str> {
        self.skeleton.clips.get(self.clip).map(|c| c.name.as_str())
    }

    pub fn play(&mut self, name: &str) {
        if let Some(i) = self.skeleton.clip_index(name)
            && i != self.clip
        {
            self.prev = Some(self.clip);
            self.prev_time = self.time;
            std::mem::swap(&mut self.cursors, &mut self.prev_cursors);
            self.cursors.fill([0; 3]);
            self.fade = 0.0;
            self.clip = i;
            self.time = 0.0;
            self.playing = true;
        }
    }

    pub fn hold(&mut self, name: &str, at_end: bool) {
        let Some(i) = self.skeleton.clip_index(name) else {
            return;
        };
        self.clip = i;
        self.prev = None;
        self.fade = 1.0;
        self.cursors.fill([0; 3]);
        self.looping = false;
        self.playing = false;
        self.time = if at_end {
            self.skeleton.clips[i].duration
        } else {
            0.0
        };
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn resume(&mut self) {
        self.playing = true;
    }

    pub fn delta(&self, bone: Option<usize>) -> Mat4 {
        match bone {
            Some(i) => self.deltas.get(i).copied().unwrap_or(Mat4::IDENTITY),
            None => Mat4::IDENTITY,
        }
    }

    pub fn advance(&mut self, dt: f32) {
        if self.playing {
            self.time += dt * self.speed;
            if self.prev.is_some() {
                self.prev_time += dt * self.speed;
            }
        }
        if self.fade < 1.0 {
            self.fade += dt / self.fade_dur.max(1e-4);
            if self.fade >= 1.0 {
                self.prev = None;
            }
        }

        let clip = self.skeleton.clips.get(self.clip);
        let t = clip.map_or(0.0, |c| loop_time(self.time, c.duration, self.looping));
        let still = JointAnim::default();
        let prev = self.prev.and_then(|i| self.skeleton.clips.get(i));
        let prev_t = prev.map(|c| loop_time(self.prev_time, c.duration, self.looping));
        let fade = self.fade.clamp(0.0, 1.0);

        let joints = &self.skeleton.joints;
        self.deltas.clear();
        self.deltas.resize(joints.len(), Mat4::IDENTITY);
        for (i, joint) in joints.iter().enumerate() {
            let anim = clip.and_then(|c| c.joints.get(i)).unwrap_or(&still);
            let (mut tr, mut ro, mut sc) =
                sample_trs(anim, joint.bind_local, t, &mut self.cursors[i]);
            if let (Some(p), Some(pt)) = (prev, prev_t) {
                let (ptr, pro, psc) = sample_trs(
                    &p.joints[i],
                    joint.bind_local,
                    pt,
                    &mut self.prev_cursors[i],
                );
                tr = ptr.lerp(tr, fade);
                ro = pro.slerp(ro, fade);
                sc = psc.lerp(sc, fade);
            }
            let local = Mat4::from_scale_rotation_translation(sc, ro, tr);
            self.deltas[i] = match joint.parent {
                Some(p) => self.deltas[p] * local,
                None => joint.base * local,
            };
        }
        for (delta, joint) in self.deltas.iter_mut().zip(joints) {
            *delta *= joint.inv_bind_world;
        }
    }
}

fn loop_time(time: f32, duration: f32, looping: bool) -> f32 {
    if looping {
        if duration > 0.0 {
            time.rem_euclid(duration)
        } else {
            0.0
        }
    } else {
        time.clamp(0.0, duration)
    }
}

fn sample_trs(anim: &JointAnim, bind: Mat4, t: f32, cursor: &mut [usize; 3]) -> (Vec3, Quat, Vec3) {
    let trans = sample_vec(&anim.trans, t, &mut cursor[0]);
    let rot = sample_quat(&anim.rot, t, &mut cursor[1]);
    let scale = sample_vec(&anim.scale, t, &mut cursor[2]);
    if let (Some(tr), Some(ro), Some(sc)) = (trans, rot, scale) {
        return (tr, ro, sc);
    }
    let (bt, br, bs) = decompose(bind);
    (trans.unwrap_or(bt), rot.unwrap_or(br), scale.unwrap_or(bs))
}

fn decompose(m: Mat4) -> (Vec3, Quat, Vec3) {
    let (s, r, t) = m.to_scale_rotation_translation();
    (t, r, s)
}

fn frame(times: &[(f32, impl Copy)], t: f32, cursor: &mut usize) -> Option<(usize, usize, f32)> {
    if times.is_empty() {
        return None;
    }
    if t <= times[0].0 {
        *cursor = 0;
        return Some((0, 0, 0.0));
    }
    let last = times.len() - 1;
    if t >= times[last].0 {
        *cursor = last;
        return Some((last, last, 0.0));
    }
    let mut i = (*cursor).min(last - 1);
    if times[i].0 >= t {
        i = 0;
    }
    while i + 1 < times.len() && times[i + 1].0 < t {
        i += 1;
    }
    *cursor = i;
    let (t0, _) = times[i];
    let (t1, _) = times[i + 1];
    let span = (t1 - t0).max(1e-6);
    Some((i, i + 1, (t - t0) / span))
}

fn sample_vec(keys: &[(f32, Vec3)], t: f32, cursor: &mut usize) -> Option<Vec3> {
    let (a, b, f) = frame(keys, t, cursor)?;
    Some(keys[a].1.lerp(keys[b].1, f))
}

fn sample_quat(keys: &[(f32, Quat)], t: f32, cursor: &mut usize) -> Option<Quat> {
    let (a, b, f) = frame(keys, t, cursor)?;
    Some(keys[a].1.slerp(keys[b].1, f))
}

pub fn animator_update(world: &mut World) -> SysResult {
    let dt = world.resource::<Time>()?.dt;
    for (_, a) in world
        .query_mut::<&mut Animator>()
        .with::<Renderer>()
        .without::<Sleeping>()
    {
        a.advance(dt);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframe_cursor_matches_a_fresh_search() {
        let keys: Vec<(f32, Vec3)> = (0..12)
            .map(|i| (i as f32 * 0.25, Vec3::splat(i as f32)))
            .collect();
        let mut cursor = 0;
        for step in 0..200 {
            let t = (step as f32 * 0.173).rem_euclid(3.2) - 0.1;
            let mut fresh = 0;
            assert_eq!(
                frame(&keys, t, &mut cursor),
                frame(&keys, t, &mut fresh),
                "t={t}"
            );
        }
    }
}
