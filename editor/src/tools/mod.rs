pub mod model_viewer;
pub mod review;
pub mod sound_editor;

use tungstengine::ecs::prelude::*;
use tungstengine::render::d3::SceneOverride;
use tungstengine::ui::{Rect, UI};

use model_viewer::ModelViewer;

const TOP: f32 = crate::shell::SHELL_H;
pub const MODELS_ROOT: &str = "assets/models";

pub fn models_frame(world: &mut World, ui: &mut UI) {
    if world.resource::<ModelViewer>().is_err() {
        let mut v = ModelViewer::new(MODELS_ROOT);
        v.rescan();
        world.insert_resource(v);
    }
    if let Ok(v) = world.resource_mut::<ModelViewer>() {
        v.open = true;
    }
    let _ = model_viewer::update(world);
    model_viewer::draw(world, ui);
    let scene = model_viewer::scene(world);
    world.insert_resource(SceneOverride(scene));
}

pub fn sounds_frame(world: &mut World, ui: &mut UI) {
    let card = Rect::new(0.0, TOP, ui.width, ui.height - TOP).with_z(20.0);
    sound_editor::draw(world, ui, card);
}
