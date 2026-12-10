use std::time::Duration;
use web_time::Instant;

use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

pub const SPIN_MARGIN: Duration = Duration::from_millis(1);

pub fn frame_period(limit: u32) -> Duration {
    Duration::from_nanos(1_000_000_000 / u64::from(limit.max(1)))
}

pub fn next_deadline(previous: Instant, now: Instant, limit: u32) -> Instant {
    let period = frame_period(limit);
    let next = previous + period;
    if now.saturating_duration_since(next) > period {
        return now;
    }
    next.min(now + period)
}

pub fn effective_limit(limit: Option<u32>, background: Option<u32>, active: bool) -> Option<u32> {
    if active {
        return limit;
    }
    match (limit, background) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[derive(Default, Debug)]
pub struct FramePacer {
    deadline: Option<Instant>,
    unfocused: bool,
    occluded: bool,
}

impl FramePacer {
    pub fn set_focused(&mut self, focused: bool) {
        self.unfocused = !focused;
        crate::audio::set_focused(focused);
        if focused {
            self.deadline = None;
        }
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        if !occluded {
            self.deadline = None;
        }
    }

    pub fn active(&self) -> bool {
        !self.unfocused && !self.occluded
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn frame_done(&mut self, now: Instant, limit: Option<u32>, background: Option<u32>) {
        self.deadline = effective_limit(limit, background, self.active())
            .map(|fps| next_deadline(self.deadline.unwrap_or(now), now, fps));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, event_loop: &ActiveEventLoop, window: &Window) {
        use winit::event_loop::ControlFlow;
        if let Some(deadline) = self.deadline {
            if Instant::now() + SPIN_MARGIN < deadline {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline - SPIN_MARGIN));
                return;
            }
            while Instant::now() < deadline {
                std::thread::yield_now();
            }
        }
        event_loop.set_control_flow(ControlFlow::Wait);
        window.request_redraw();
    }

    #[cfg(target_arch = "wasm32")]
    pub fn wait(&self, _event_loop: &ActiveEventLoop, window: &Window) {
        window.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_accumulate_without_drift() {
        let start = Instant::now();
        let mut deadline = start;
        for frame in 1..=1000u32 {
            let now = deadline + Duration::from_millis(3);
            deadline = next_deadline(deadline, now, 144);
            assert_eq!(deadline, start + frame_period(144) * frame);
        }
    }

    #[test]
    fn a_late_frame_keeps_the_cadence() {
        let start = Instant::now();
        let period = frame_period(60);
        let late = start + period + Duration::from_millis(5);
        assert_eq!(next_deadline(start, late, 60), start + period);
    }

    #[test]
    fn falling_behind_more_than_a_frame_resets_to_now() {
        let start = Instant::now();
        let period = frame_period(60);
        let stalled = start + period * 3;
        assert_eq!(next_deadline(start, stalled, 60), stalled);
        assert_eq!(
            next_deadline(stalled, stalled + Duration::from_millis(2), 60),
            stalled + period
        );
    }

    #[test]
    fn deadline_never_waits_more_than_one_period() {
        let start = Instant::now();
        let far = start + Duration::from_secs(1);
        assert_eq!(next_deadline(far, start, 120), start + frame_period(120));
    }

    #[test]
    fn frame_period_matches_the_limit() {
        assert_eq!(frame_period(60), Duration::from_nanos(16_666_666));
        assert_eq!(frame_period(1000), Duration::from_millis(1));
        assert_eq!(frame_period(0), Duration::from_secs(1));
    }

    #[test]
    fn background_rate_caps_only_when_inactive() {
        assert_eq!(effective_limit(None, Some(15), true), None);
        assert_eq!(effective_limit(Some(144), Some(15), true), Some(144));
        assert_eq!(effective_limit(None, Some(15), false), Some(15));
        assert_eq!(effective_limit(Some(10), Some(15), false), Some(10));
        assert_eq!(effective_limit(Some(60), None, false), Some(60));
        assert_eq!(effective_limit(None, None, false), None);
    }

    #[test]
    fn pacer_slows_in_background_and_restarts_on_focus() {
        let mut pacer = FramePacer::default();
        let now = Instant::now();
        pacer.frame_done(now, None, Some(15));
        assert_eq!(pacer.deadline(), None);
        pacer.set_focused(false);
        pacer.frame_done(now, None, Some(15));
        assert_eq!(pacer.deadline(), Some(now + frame_period(15)));
        pacer.set_focused(true);
        assert_eq!(pacer.deadline(), None);
        pacer.set_occluded(true);
        pacer.frame_done(now, Some(240), Some(15));
        assert_eq!(pacer.deadline(), Some(now + frame_period(15)));
        pacer.set_occluded(false);
        pacer.frame_done(now, Some(240), Some(15));
        assert_eq!(pacer.deadline(), Some(now + frame_period(240)));
    }
}
