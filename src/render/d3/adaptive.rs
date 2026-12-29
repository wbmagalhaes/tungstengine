use crate::ecs::prelude::*;

use super::{GfxConfig, RenderResolution};

const WINDOW: f32 = 1.0;
const PAUSE: f32 = 0.2;
const GOAL_FPS: f32 = 60.0;
const ENOUGH: f32 = 0.9;
const VERY_SLOW: f32 = 0.65;
const DOWN: f32 = 0.85;
const DOWN_FAST: f32 = 0.7;
const HELPED: f32 = 1.05;
const FIRST_WAIT: u32 = 10;
const LONGEST_WAIT: u32 = 160;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Trial {
    None,
    Lowered { from: f32, fps: f32 },
    Raised { from: f32 },
}

#[derive(Resource, Clone, Debug)]
pub struct AdaptiveResolution {
    pub on: bool,
    pub most: f32,
    pub least: f32,
    scale: f32,
    frames: u32,
    elapsed: f32,
    fresh: bool,
    calm: u32,
    wait: u32,
    hold: u32,
    trial: Trial,
}

impl AdaptiveResolution {
    pub fn new(least: f32, most: f32) -> Self {
        AdaptiveResolution {
            on: true,
            most,
            least: least.min(most),
            scale: most,
            frames: 0,
            elapsed: 0.0,
            fresh: true,
            calm: 0,
            wait: FIRST_WAIT,
            hold: 0,
            trial: Trial::None,
        }
    }

    pub fn fixed(scale: f32) -> Self {
        AdaptiveResolution {
            on: false,
            ..Self::new(scale, scale)
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn step(&mut self, dt: f32, limit: Option<u32>) {
        if !self.on {
            return;
        }
        if dt > PAUSE {
            (self.frames, self.elapsed) = (0, 0.0);
            return;
        }
        self.frames += 1;
        self.elapsed += dt;
        if self.elapsed < WINDOW {
            return;
        }
        let fps = self.frames as f32 / self.elapsed;
        (self.frames, self.elapsed) = (0, 0.0);
        if std::mem::take(&mut self.fresh) {
            return;
        }
        let goal = limit.map_or(GOAL_FPS, |limit| GOAL_FPS.min(limit as f32)) * ENOUGH;
        self.judge(fps, goal);
    }

    fn judge(&mut self, fps: f32, goal: f32) {
        self.hold = self.hold.saturating_sub(1);
        let trial = std::mem::replace(&mut self.trial, Trial::None);
        if fps >= goal {
            self.calm += 1;
            if self.calm >= self.wait && self.scale < self.most {
                let from = self.scale;
                self.change((from / DOWN).min(self.most));
                self.trial = Trial::Raised { from };
            }
            return;
        }
        match trial {
            Trial::Raised { from } => {
                self.wait = (self.wait * 2).min(LONGEST_WAIT);
                self.change(from);
            }
            Trial::Lowered { from, fps: before } if fps < before * HELPED => {
                self.hold = LONGEST_WAIT;
                self.change(from);
            }
            _ if self.hold == 0 && self.scale > self.least => {
                let from = self.scale;
                let by = if fps < goal * VERY_SLOW {
                    DOWN_FAST
                } else {
                    DOWN
                };
                self.change((from * by).max(self.least));
                self.trial = Trial::Lowered { from, fps };
            }
            _ => self.calm = 0,
        }
    }

    fn change(&mut self, scale: f32) {
        self.scale = scale;
        self.calm = 0;
        self.fresh = true;
    }
}

pub fn adapt_resolution(world: &mut World) -> SysResult {
    let dt = world.dt();
    let limit = world.resource::<GfxConfig>()?.fps_limit;
    let adaptive = world.resource_mut::<AdaptiveResolution>()?;
    adaptive.step(dt, limit);
    let scale = adaptive.scale();
    let config = world.resource_mut::<GfxConfig>()?;
    config.render_resolution = match scale >= 1.0 {
        true => RenderResolution::Native,
        false => RenderResolution::Scale(scale),
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(a: &mut AdaptiveResolution, seconds: f32, ms: impl Fn(f32) -> f32) -> u32 {
        let (mut time, mut changes) = (0.0, 0);
        while time < seconds {
            let before = a.scale();
            let dt = ms(before).max(1000.0 / 60.0) / 1000.0;
            a.step(dt, None);
            time += dt;
            changes += (a.scale() != before) as u32;
        }
        changes
    }

    #[test]
    fn a_slow_gpu_settles_on_a_scale_that_runs_well() {
        let mut a = AdaptiveResolution::new(0.4, 1.0);
        let cost = |scale: f32| 45.0 * scale * scale;
        play(&mut a, 15.0, cost);
        assert!(cost(a.scale()) < 18.6, "{}", a.scale());
        let changes = play(&mut a, 300.0, cost);
        assert!(changes <= 12, "{changes}");
    }

    #[test]
    fn a_fast_gpu_keeps_full_resolution() {
        let mut a = AdaptiveResolution::new(0.4, 1.0);
        assert_eq!(play(&mut a, 60.0, |_| 8.0), 0);
        assert_eq!(a.scale(), 1.0);
    }

    #[test]
    fn a_slow_cpu_does_not_cost_sharpness() {
        let mut a = AdaptiveResolution::new(0.4, 1.0);
        play(&mut a, 30.0, |_| 40.0);
        assert_eq!(a.scale(), 1.0);
    }

    #[test]
    fn it_never_leaves_its_limits_and_a_fixed_scale_stays() {
        let mut a = AdaptiveResolution::new(0.5, 0.8);
        play(&mut a, 60.0, |scale| 200.0 * scale);
        assert_eq!(a.scale(), 0.5);
        let mut fixed = AdaptiveResolution::fixed(0.7);
        play(&mut fixed, 10.0, |_| 100.0);
        assert_eq!(fixed.scale(), 0.7);
    }
}
