use crate::ecs::Resource;

const FINEST_CLOCK: f64 = 0.000_01;

#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct NetConfig {
    pub sends_per_second: f64,
    pub buffered_sends: f64,
    pub clock_precision: f64,
    pub max_prediction: f64,
}

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig {
            sends_per_second: 60.0,
            buffered_sends: 2.0,
            clock_precision: 0.000_1,
            max_prediction: 0.25,
        }
    }
}

impl NetConfig {
    pub(super) fn valid(self) -> Self {
        NetConfig {
            sends_per_second: self.sends_per_second.clamp(1.0, 240.0),
            buffered_sends: self.buffered_sends.max(0.0),
            clock_precision: self.clock_precision.clamp(FINEST_CLOCK, 0.1),
            max_prediction: self.max_prediction.clamp(0.0, 1.0),
        }
    }

    pub(super) fn step(&self) -> f64 {
        1.0 / self.sends_per_second
    }

    pub(super) fn buffer(&self) -> f64 {
        self.buffered_sends * self.step()
    }

    pub(super) fn tick(&self, time: f64) -> u32 {
        (time / self.clock_precision) as u32
    }

    pub(super) fn time(&self, tick: u32) -> f64 {
        tick as f64 * self.clock_precision
    }
}
