use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use signal_hook::consts::TERM_SIGNALS;

use super::pacing::frame_period;
use crate::ecs::World;

const TICKS: u32 = 60;
const MOST_BEHIND: Duration = Duration::from_millis(250);

pub(super) fn run_ticks(
    world: &mut World,
    mut tick: impl FnMut(&mut World, f32) -> bool,
) -> io::Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    for signal in TERM_SIGNALS {
        signal_hook::flag::register(*signal, stop.clone())?;
    }
    log::info!("server running at {TICKS} ticks per second");
    let period = frame_period(TICKS);
    let mut due = Instant::now();
    while !stop.load(Ordering::Acquire) && tick(world, period.as_secs_f32()) {
        world.keep_serving();
        due += period;
        let now = Instant::now();
        if now > due + MOST_BEHIND {
            due = now;
        }
        std::thread::sleep(due.saturating_duration_since(now));
    }
    log::info!("closing the server");
    #[cfg(feature = "persist")]
    world.close_save();
    world.leave_room();
    Ok(())
}

pub(super) fn prepare() {
    crate::ui::font::never_draw();
    let usual = env_logger::Env::default().default_filter_or("info");
    env_logger::Builder::from_env(usual).try_init().ok();
}
