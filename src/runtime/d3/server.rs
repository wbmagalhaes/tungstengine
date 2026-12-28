use std::io;

use crate::audio::Audio;
use crate::ecs::prelude::*;
use crate::runtime::server::{prepare, run_ticks};

use super::app::{AppControl, SetupFn, install_core, tick};

const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 720.0;

pub fn run_server(setup: SetupFn) -> io::Result<()> {
    prepare();
    let mut world = World::new();
    setup(&mut world);
    install_core(&mut world);
    Audio::install_silent(&mut world);
    run_ticks(&mut world, |world, dt| {
        tick(world, None, WIDTH, HEIGHT, dt);
        world.resource::<AppControl>().is_ok_and(|c| !c.should_exit)
    })
}
