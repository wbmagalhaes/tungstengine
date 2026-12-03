const SPIKE_FLOOR: f32 = 400.0;
const SPIKE_RATIO: f32 = 10.0;
const EASE: f32 = 0.1;

#[derive(Clone, Copy, Debug, Default)]
pub struct MotionFilter {
    typical: f32,
    pub dropped: u32,
}

impl MotionFilter {
    pub fn accept(&mut self, dx: f32, dy: f32) -> bool {
        let size = dx.abs().max(dy.abs());
        if !(dx.is_finite() && dy.is_finite()) || size > SPIKE_FLOOR.max(self.typical * SPIKE_RATIO)
        {
            self.dropped += 1;
            return false;
        }
        self.typical += (size - self.typical) * EASE;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_motion_passes() {
        let mut f = MotionFilter::default();
        for _ in 0..100 {
            assert!(f.accept(12.0, -5.0));
        }
        assert_eq!(f.dropped, 0);
    }

    #[test]
    fn a_lone_spike_is_dropped() {
        let mut f = MotionFilter::default();
        for _ in 0..30 {
            f.accept(8.0, 2.0);
        }
        assert!(!f.accept(1800.0, -40.0));
        assert!(f.accept(9.0, 1.0));
        assert_eq!(f.dropped, 1);
    }

    #[test]
    fn a_fast_flick_from_rest_passes() {
        let mut f = MotionFilter::default();
        assert!(f.accept(300.0, 20.0));
        assert!(f.accept(350.0, 10.0));
    }

    #[test]
    fn nan_is_dropped() {
        let mut f = MotionFilter::default();
        assert!(!f.accept(f32::NAN, 0.0));
    }
}
