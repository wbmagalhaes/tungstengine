use crate::ecs::prelude::*;
use crate::input::{Input, KeyCode};
use crate::math::{EulerRot, Quat, Vec3};
use crate::render::d3::MainCamExt;

pub const NEXT_KEY: KeyCode = KeyCode::F9;

#[derive(Clone)]
pub struct Take {
    pub name: String,
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

impl Take {
    pub fn looking_at(name: impl Into<String>, pos: Vec3, target: Vec3, pitch: f32) -> Self {
        let d = target - pos;
        Self {
            name: name.into(),
            pos,
            yaw: (-d.x).atan2(-d.z),
            pitch,
        }
    }
}

#[derive(Resource, Default)]
pub struct Shots {
    takes: Vec<Take>,
    next: usize,
    current: Option<usize>,
}

impl Shots {
    pub fn current(&self) -> Option<&Take> {
        self.current.and_then(|i| self.takes.get(i))
    }
}

pub fn active(world: &World) -> Option<Take> {
    world
        .resource::<Shots>()
        .ok()
        .and_then(|s| s.current().cloned())
}

pub fn install(world: &mut World, takes: Vec<Take>) {
    world.insert_resource(Shots {
        takes,
        next: 0,
        current: None,
    });
    world.add_system_to(Stage::PreUpdate, step);
    world.add_system_to(Stage::Late, hold_camera);
}

fn step(world: &mut World) -> SysResult {
    if !world.resource::<Input>()?.key_pressed(NEXT_KEY) {
        return Ok(());
    }
    let shots = world.resource_mut::<Shots>()?;
    if shots.next >= shots.takes.len() {
        shots.current = None;
        log::warn!("SHOT DONE");
        return Ok(());
    }
    shots.current = Some(shots.next);
    shots.next += 1;
    log::warn!("SHOT {}", shots.takes[shots.next - 1].name);
    Ok(())
}

fn hold_camera(world: &mut World) -> SysResult {
    let Some(take) = world.resource::<Shots>()?.current().cloned() else {
        return Ok(());
    };
    if let Some(cam) = world.main_cam()
        && let Some(t) = world.get_mut::<Transform>(cam)
    {
        t.position = take.pos;
        t.rotation = Quat::from_euler(EulerRot::YXZ, take.yaw, take.pitch, 0.0);
    }
    Ok(())
}
