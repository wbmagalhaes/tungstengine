use crate::animation::{Animation, Animator};
use crate::color::Color;
use crate::ecs::prelude::*;
use crate::nav::WalkGrid;
use crate::physics::Collider;
use crate::render::d3::{
    Camera, MainCam, Material, MeshRegistry, Outline, RenderSlot, Renderer, ShaderRegistry, Tags,
};
use crate::scene::spawn::{SpawnRegistry, defaults_of, f32_value, vec3_value, with_fields};

use super::def::{AnimationDef, CameraDef, ColliderDef, OutlineDef, RendererDef, WalkGridDef};
use super::file::Materials;

fn camera_defaults() -> toml::Table {
    let c = Camera::default();
    with_fields(
        defaults_of::<CameraDef>(),
        &[
            ("fov", f32_value(c.fov)),
            ("near", f32_value(c.near)),
            ("far", f32_value(c.far)),
            ("offset", vec3_value(c.offset)),
            ("smooth", f32_value(c.smooth)),
        ],
    )
}

fn collider_defaults() -> toml::Table {
    let c = Collider::default();
    with_fields(
        defaults_of::<ColliderDef>(),
        &[
            ("size", vec3_value(c.size)),
            ("offset", vec3_value(c.offset)),
            ("rotation", vec3_value(c.rotation)),
        ],
    )
}

fn outline_defaults() -> toml::Table {
    let o = Outline::default();
    let byte = |x: f32| toml::Value::Integer((x.clamp(0.0, 1.0) * 255.0).round() as i64);
    with_fields(
        defaults_of::<OutlineDef>(),
        &[
            (
                "color",
                toml::Value::Array(vec![byte(o.color.r), byte(o.color.g), byte(o.color.b)]),
            ),
            ("width", f32_value(o.width)),
        ],
    )
}

fn walk_grid_defaults() -> toml::Table {
    with_fields(
        defaults_of::<WalkGridDef>(),
        &[("blocked", toml::Value::Array(Vec::new()))],
    )
}

pub fn register(reg: &mut SpawnRegistry) {
    reg.categorize(
        "Rendering",
        &["renderer", "outline", "animation", "camera", "main_cam"],
    );
    reg.categorize("Physics", &["collider"]);
    reg.categorize("Scene", &["walk_grid"]);
    reg.add_with_defaults("renderer", spawn_renderer, defaults_of::<RendererDef>);
    reg.add_with_defaults(
        "camera",
        |w, v, e| {
            if let Ok(d) = v.clone().try_into::<CameraDef>() {
                w.insert(e, Camera::from(d));
            }
        },
        camera_defaults,
    );
    reg.add_with_defaults("main_cam", |w, _, e| w.insert(e, MainCam), toml::Table::new);
    reg.add("pose", |w, v, e| {
        let Some(clip) = v.get("clip").and_then(|c| c.as_str()) else {
            return;
        };
        let at_end = v.get("at").and_then(|a| a.as_str()) == Some("end");
        if let Some(a) = w.get_mut::<Animator>(e) {
            a.hold(clip, at_end);
        }
    });
    reg.add_with_defaults(
        "walk_grid",
        |w, v, e| {
            if let Ok(d) = v.clone().try_into::<WalkGridDef>() {
                w.insert(e, WalkGrid::from(d));
            }
        },
        walk_grid_defaults,
    );
    reg.add_with_defaults(
        "collider",
        |w, v, e| {
            if let Ok(d) = v.clone().try_into::<ColliderDef>() {
                w.insert(e, Collider::from(d));
            }
        },
        collider_defaults,
    );
    reg.add_with_defaults(
        "outline",
        |w, v, e| {
            if let Ok(d) = v.clone().try_into::<OutlineDef>() {
                w.insert(e, Outline::from(d));
            }
        },
        outline_defaults,
    );
    reg.add_with_defaults(
        "animation",
        |w, v, e| {
            if let Ok(d) = v.clone().try_into::<AnimationDef>() {
                w.insert(e, Animation::from(d));
            }
        },
        defaults_of::<AnimationDef>,
    );
}

fn spawn_renderer(world: &mut World, v: &toml::Value, e: Entity) {
    let Ok(r) = v.clone().try_into::<RendererDef>() else {
        return;
    };
    let (mut slots, names, tags) = world
        .resource::<MeshRegistry>()
        .map(|reg| match r.materials.is_empty() {
            true => (
                reg.resolve(&r.mesh),
                reg.slot_names(&r.mesh),
                reg.slot_tags(&r.mesh),
            ),
            false => (
                reg.resolve_parts(&r.mesh),
                reg.part_names(&r.mesh),
                reg.part_tags(&r.mesh),
            ),
        })
        .unwrap_or_default();
    if world.resource::<ShaderRegistry>().is_err() {
        world.insert_resource(ShaderRegistry::new());
    }
    let materials = world.resource::<Materials>().cloned().unwrap_or_default();
    if let Ok(shaders) = world.resource_mut::<ShaderRegistry>() {
        r.apply_to(&mut slots, &names, shaders, &materials);
    }
    if let Ok(meshes) = world.resource_mut::<MeshRegistry>() {
        r.apply_textures(&slots, &names, meshes, &materials);
    }
    let renderer = |slots| Renderer {
        slots,
        cast_shadows: r.cast_shadows.unwrap_or(true),
        outline_occlude: r.outline_occlude.unwrap_or(true),
        outline: r.outline.unwrap_or(true),
    };
    let mut groups: Vec<(Vec<String>, Vec<RenderSlot>)> = Vec::new();
    let mut plain = Vec::new();
    for (i, slot) in slots.into_iter().enumerate() {
        match tags.get(i).filter(|t| !t.is_empty()) {
            None => plain.push(slot),
            Some(t) => match groups.iter_mut().find(|(g, _)| g == t) {
                Some((_, list)) => list.push(slot),
                None => groups.push((t.clone(), vec![slot])),
            },
        }
    }
    world.insert(e, renderer(plain));
    for (t, list) in groups {
        let child = world.spawn();
        world.insert(child, Transform::default());
        world.insert(child, renderer(list));
        world.insert(child, Tags(t));
        crate::ecs::set_parent(world, child, e);
    }
    if let Some(skeleton) = world
        .resource::<MeshRegistry>()
        .ok()
        .and_then(|reg| reg.skeleton(&r.mesh))
    {
        world.insert(e, Animator::new(skeleton));
    }
}

pub fn set_mesh(world: &mut World, e: Entity, name: &str) {
    let mut slots = world
        .resource::<MeshRegistry>()
        .map(|reg| reg.resolve(name))
        .unwrap_or_default();
    let prev = world
        .get::<Renderer>(e)
        .and_then(|r| r.slots.first().map(|s| s.material));
    let cast_shadows = world
        .get::<Renderer>(e)
        .map(|r| r.cast_shadows)
        .unwrap_or(true);
    let outline_occlude = world
        .get::<Renderer>(e)
        .map(|r| r.outline_occlude)
        .unwrap_or(true);
    let outline = world.get::<Renderer>(e).map(|r| r.outline).unwrap_or(true);
    if let Some(slot) = slots.first_mut() {
        slot.material = prev.unwrap_or(Material::LIT.color(Color::GRAY_400));
    }
    world.insert(
        e,
        Renderer {
            slots,
            cast_shadows,
            outline_occlude,
            outline,
        },
    );
}
