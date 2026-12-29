use glam::Vec3;

use crate::color::Color;
use crate::ecs::{Component, Entity, Transform, World};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mesh(pub u32);

impl Mesh {
    pub const CUBE: Mesh = Mesh(0);
    pub const SPHERE: Mesh = Mesh(1);
    pub const PYRAMID: Mesh = Mesh(2);
    pub const DISK: Mesh = Mesh(3);
    pub const CYLINDER: Mesh = Mesh(4);
    pub const CAPSULE: Mesh = Mesh(5);
    pub const PLANE: Mesh = Mesh(6);

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Shader(pub u32);

impl Shader {
    pub const UNLIT: Shader = Shader(0);
    pub const LIT: Shader = Shader(1);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Faces {
    Front,
    Back,
    Both,
}

impl Faces {
    pub const COUNT: usize = 3;

    pub fn index(self) -> usize {
        match self {
            Faces::Front => 0,
            Faces::Back => 1,
            Faces::Both => 2,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Blend {
    #[default]
    Opaque,
    Additive,
    Alpha,
}

impl Blend {
    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DepthLayer {
    Behind,
    #[default]
    Normal,
    Front,
    Top,
    Overlay,
}

impl DepthLayer {
    pub const ALL: [DepthLayer; 5] = [
        DepthLayer::Behind,
        DepthLayer::Normal,
        DepthLayer::Front,
        DepthLayer::Top,
        DepthLayer::Overlay,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            DepthLayer::Behind => "behind",
            DepthLayer::Normal => "normal",
            DepthLayer::Front => "front",
            DepthLayer::Top => "top",
            DepthLayer::Overlay => "overlay",
        }
    }

    pub fn from_name(name: &str) -> Option<DepthLayer> {
        DepthLayer::ALL.into_iter().find(|l| l.name() == name)
    }
}

#[derive(Clone, Copy)]
pub struct Material {
    pub color: Color,
    pub shader: Shader,
    pub faces: Faces,
    pub metallic: f32,
    pub roughness: f32,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub params: [f32; 16],
    pub layer: DepthLayer,
    pub blend: Blend,
    pub emissive: [f32; 3],
}

impl Material {
    pub const LIT: Material = Material {
        color: Color::WHITE,
        shader: Shader::LIT,
        faces: Faces::Front,
        metallic: 0.0,
        roughness: 1.0,
        uv_offset: [0.0, 0.0],
        uv_scale: [1.0, 1.0],
        params: [0.0; 16],
        layer: DepthLayer::Normal,
        blend: Blend::Opaque,
        emissive: [0.0; 3],
    };
    pub const UNLIT: Material = Material {
        color: Color::WHITE,
        shader: Shader::UNLIT,
        faces: Faces::Front,
        metallic: 0.0,
        roughness: 1.0,
        uv_offset: [0.0, 0.0],
        uv_scale: [1.0, 1.0],
        params: [0.0; 16],
        layer: DepthLayer::Normal,
        blend: Blend::Opaque,
        emissive: [0.0; 3],
    };

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn layer(mut self, layer: DepthLayer) -> Self {
        self.layer = layer;
        self
    }

    pub fn faces(mut self, faces: Faces) -> Self {
        self.faces = faces;
        self
    }
}

#[derive(Component, Clone, Copy)]
pub struct Camera {
    pub fov: f32,
    pub near: f32,
    pub far: f32,
    pub offset: Vec3,
    pub smooth: f32,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            fov: std::f32::consts::FRAC_PI_4,
            near: 0.1,
            far: 100.0,
            offset: Vec3::new(0.0, 4.5, 7.0),
            smooth: 6.0,
            zoom: 1.0,
        }
    }
}

#[derive(Component)]
pub struct MainCam;

pub trait MainCamExt {
    fn main_cam(&self) -> Option<Entity>;
    fn main_cam_position(&self) -> Option<Vec3>;
}

impl MainCamExt for World {
    fn main_cam(&self) -> Option<Entity> {
        use std::sync::Once;
        static NO_CAM: Once = Once::new();
        static MULTI_CAM: Once = Once::new();

        let mut iter = self.query::<()>().with::<MainCam>();
        let Some(cam) = iter.next() else {
            NO_CAM.call_once(|| log::warn!("no MainCam tagged"));
            return None;
        };
        if iter.next().is_some() {
            MULTI_CAM.call_once(|| log::warn!("multiple MainCam entities; using the first"));
        }
        Some(cam)
    }

    fn main_cam_position(&self) -> Option<Vec3> {
        self.main_cam()
            .and_then(|cam| self.get::<Transform>(cam))
            .map(|t| t.position)
    }
}

#[derive(Component, Clone, Copy)]
pub struct Hidden;

#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub struct DrawDistance(pub f32);

#[derive(Component, Clone, Copy)]
pub struct Lod {
    pub mesh: Mesh,
    pub from: f32,
}

#[derive(Component, Clone, Default)]
pub struct Tags(pub Vec<String>);

impl Tags {
    pub fn has(&self, tag: &str) -> bool {
        self.0.iter().any(|t| t == tag)
    }
}

#[derive(Component, Clone, Copy)]
pub struct ReflectionOnly;

#[derive(Clone, Copy)]
pub struct RenderSlot {
    pub mesh: Mesh,
    pub material: Material,
    pub bone: Option<usize>,
}

#[derive(Component, Clone)]
pub struct Renderer {
    pub slots: Vec<RenderSlot>,
    pub cast_shadows: bool,
    pub outline_occlude: bool,
    pub outline: bool,
}

impl Renderer {
    pub fn new(mesh: Mesh, material: Material) -> Self {
        Renderer {
            slots: vec![RenderSlot {
                mesh,
                material,
                bone: None,
            }],
            cast_shadows: true,
            outline_occlude: true,
            outline: true,
        }
    }

    pub fn no_outline(mut self) -> Self {
        self.outline = false;
        self
    }

    pub fn no_outline_occlude(mut self) -> Self {
        self.outline_occlude = false;
        self
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct OutlineLook {
    pub pulse: f32,
    pub pulse_speed: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub ether: f32,
    pub gap: f32,
    pub hard: bool,
    pub tear: f32,
    pub tear_band: f32,
    pub opacity: f32,
}

impl Default for OutlineLook {
    fn default() -> Self {
        OutlineLook::PLAIN
    }
}

impl OutlineLook {
    pub const PLAIN: OutlineLook = OutlineLook {
        pulse: 0.0,
        pulse_speed: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        ether: 0.0,
        gap: 0.0,
        hard: false,
        tear: 0.0,
        tear_band: 0.0,
        opacity: 1.0,
    };
}

#[derive(Component, Clone, Copy)]
pub struct Outline {
    pub color: Color,
    pub width: f32,
    pub look: OutlineLook,
}

impl Outline {
    pub const fn new(color: Color, width: f32) -> Self {
        Outline {
            color,
            width,
            look: OutlineLook::PLAIN,
        }
    }

    pub const fn pulse(mut self, size: f32, speed: f32) -> Self {
        self.look.pulse = size;
        self.look.pulse_speed = speed;
        self
    }

    pub const fn fade(mut self, fade_in: f32, fade_out: f32) -> Self {
        self.look.fade_in = fade_in;
        self.look.fade_out = fade_out;
        self
    }

    pub const fn ether(mut self, amount: f32) -> Self {
        self.look.ether = amount;
        self
    }

    pub const fn double(mut self, gap: f32) -> Self {
        self.look.gap = gap;
        self
    }

    pub const fn hard(mut self) -> Self {
        self.look.hard = true;
        self
    }

    pub const fn tear(mut self, strength: f32, band: f32) -> Self {
        self.look.tear = strength;
        self.look.tear_band = band;
        self
    }

    pub const fn opacity(mut self, opacity: f32) -> Self {
        self.look.opacity = opacity;
        self
    }
}

impl Default for Outline {
    fn default() -> Self {
        Outline {
            color: Color::rgb(255, 240, 180),
            width: 3.0,
            look: OutlineLook::PLAIN,
        }
    }
}

#[derive(Component, Clone, Copy)]
pub struct OutlineFade(pub f32);

pub fn outline_fade(world: &mut World) -> crate::ecs::SysResult {
    let dt = world
        .resource::<crate::ecs::Time>()
        .map(|t| t.dt)
        .unwrap_or(0.0);
    let marked: Vec<(Entity, OutlineLook, bool, f32)> = world
        .query::<&Outline>()
        .map(|(e, o)| {
            (
                e,
                o.look,
                world.has::<Hovered>(e),
                world.get::<OutlineFade>(e).map_or(0.0, |f| f.0),
            )
        })
        .collect();
    for (e, look, hovered, alpha) in marked {
        let next = if hovered {
            if look.fade_in > 0.0 {
                (alpha + dt / look.fade_in).min(1.0)
            } else {
                1.0
            }
        } else if look.fade_out > 0.0 {
            alpha - dt / look.fade_out
        } else {
            0.0
        };
        if next <= 0.0 && !hovered {
            world.remove::<Outline>(e);
            world.remove::<OutlineFade>(e);
        } else {
            world.insert(e, OutlineFade(next.max(0.0)));
        }
    }
    Ok(())
}

#[derive(Component)]
pub struct Hovered;
