use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::{EulerRot, Mat4, Quat, Vec3};
use winit::event::MouseButton;

use tungstengine::animation::{Animator, Skeleton};
use tungstengine::color::Color;
use tungstengine::ecs::prelude::*;
use tungstengine::input::Input;
use tungstengine::render::d3::model_override::{
    BLENDS, FACES, ModelOverride, PartOverride, SHADERS, blend_name, faces_name, shader_name,
    sidecar_path,
};
use tungstengine::render::d3::{
    Blend, CameraView, DepthLayer, Faces, Lighting, Material, Mesh, MeshRegistry, RenderItem,
    RenderSlot, Scene, Shader, Vertex, refresh_renderers,
};
use tungstengine::ui::{
    Checkbox, ColorPicker, DirTree, DirTreeState, Rect, ScrollView, Slider, TextInput, UI, button,
    scan_dir as scan,
};

const PANEL_W: f32 = 320.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 26.0;
const SEARCH_H: f32 = 34.0;
const TEXT: f32 = 15.0;
const BAR_H: f32 = 44.0;
const TOP: f32 = crate::shell::SHELL_H;
const Z: f32 = 40.0;
const BACKDROP: Color = Color::rgb(24, 26, 32);
const NORMAL: Color = Color::rgb(90, 160, 255);
const BONE: Color = Color::rgb(190, 255, 110);
const JOINT_COLOR: Color = Color::rgb(255, 180, 110);
const ORBIT_SPEED: f32 = 0.008;
const ZOOM_STEP: f32 = 0.1;
const PITCH_LIMIT: f32 = 1.5;
const NORMAL_LEN: f32 = 0.05;
const NORMAL_WIDTH: f32 = 0.0015;
const BONE_LINE: f32 = 0.0018;
const BONE_GIRTH: f32 = 0.1;
const BONE_WAIST: f32 = 0.12;
const JOINT_RING: f32 = 0.022;
const JOINT_SIDES: usize = 16;
const FIT_DISTANCE: f32 = 2.6;
const GRID_HALF: f32 = 30.0;
const GRID_MINOR: f32 = 0.5;
const GRID_MAJOR: f32 = 1.0;
const GRID_FADE_FROM: f32 = 4.0;
const GRID_FADE_TO: f32 = 14.0;
const GRID_SHADER: &str = "tools/model_viewer/grid";
const GRID_MINOR_COLOR: Color = Color::rgb(40, 42, 48);
const GRID_MAJOR_COLOR: Color = Color::rgb(62, 64, 72);
const GRID_AXIS_COLOR: Color = Color::rgb(100, 104, 116);
const WIRE_SHADER: &str = "tools/model_viewer/wire";
const WIRE_GLSL: &str = "
vec4 clip(vec4 p) {
    return vec4(p.xy, p.z - 0.00005 * p.w, p.w);
}
vec4 frag(Surface s) {
    vec3 b = s.color.rgb;
    vec3 w = fwidth(b);
    vec3 d = b / max(w, vec3(1e-5));
    float edge = min(min(d.x, d.y), d.z);
    if (edge > 0.6) { discard; }
    return vec4(0.02, 0.022, 0.028, 1.0);
}
";
const WIRE_FLAT: f32 = 0.999;
const LIGHT_FROM: Vec3 = Vec3::new(0.45, 0.7, 1.0);
const COMPONENT_HUE_STEP: f32 = 0.618_034;
const COMPONENT_SAT: f32 = 0.45;
const COMPONENT_VALUE: f32 = 0.85;
const START_YAW: f32 = 0.6;
const START_PITCH: f32 = -0.25;
const RESET_W: f32 = 140.0;
const GIZMO_MARGIN: f32 = 60.0;
const GIZMO_LEN: f32 = 36.0;
const GIZMO_LINE: f32 = 3.0;
const GIZMO_DOT: f32 = 18.0;
const GIZMO_TEXT: f32 = 12.0;
const GIZMO_X: Color = Color::rgb(232, 84, 84);
const GIZMO_Y: Color = Color::rgb(130, 214, 90);
const GIZMO_Z: Color = Color::rgb(84, 144, 240);
const AMBIENT: Color = Color::rgb(70, 74, 86);
const EDIT_W: f32 = 300.0;
const FOOT_H: f32 = 76.0;
const FIELD_H: f32 = 22.0;
const PICKER_H: f32 = 140.0;
const SWATCH: f32 = 12.0;
const POS_RANGE: f32 = 2.0;
const SCALE_MIN: f32 = 0.05;
const SCALE_MAX: f32 = 4.0;
const EMISSIVE_MAX: f32 = 8.0;

#[derive(Default)]
struct Prepared {
    slots: Vec<RenderSlot>,
    names: Vec<String>,
    nodes: Vec<String>,
    tags: Vec<Vec<String>>,
    base: Vec<Material>,
    pivots: Vec<Vec3>,
    textured: Vec<Mesh>,
    plain: Vec<Mesh>,
    wire: Vec<Mesh>,
    normals: Vec<Mesh>,
    grid: Option<Mesh>,
    center: Vec3,
    radius: f32,
    skeleton: Option<Arc<Skeleton>>,
    triangles: usize,
}

#[derive(Resource)]
pub struct ModelViewer {
    pub open: bool,
    root: String,
    files: Vec<PathBuf>,
    search: String,
    tree: DirTreeState,
    selected: Option<String>,
    yaw: f32,
    pitch: f32,
    distance: f32,
    target: Vec3,
    pub colors: bool,
    pub textured: bool,
    pub wireframe: bool,
    pub normals: bool,
    pub bones: bool,
    pub animate: bool,
    clip: usize,
    animator: Option<Animator>,
    cache: HashMap<String, Prepared>,
    last_cursor: Option<(f32, f32)>,
    wire_shader: Shader,
    grid_shader: Shader,
    textures: Vec<String>,
    part: Option<usize>,
    draft: ModelOverride,
    saved: ModelOverride,
    hsv: (f32, f32, f32),
    glow_hsv: (f32, f32, f32),
    edit_scroll: (f32, f32),
    status: Option<String>,
    hidden_tags: Vec<String>,
}

impl ModelViewer {
    pub fn new(root: &str) -> Self {
        let mut viewer = ModelViewer {
            open: false,
            root: root.to_string(),
            files: Vec::new(),
            search: String::new(),
            tree: DirTreeState::default(),
            selected: None,
            yaw: START_YAW,
            pitch: START_PITCH,
            distance: 3.0,
            target: Vec3::ZERO,
            colors: true,
            textured: true,
            wireframe: false,
            normals: false,
            bones: false,
            animate: true,
            clip: 0,
            animator: None,
            cache: HashMap::new(),
            last_cursor: None,
            wire_shader: Shader::UNLIT,
            grid_shader: Shader::UNLIT,
            textures: Vec::new(),
            hidden_tags: Vec::new(),
            part: None,
            draft: ModelOverride::default(),
            saved: ModelOverride::default(),
            hsv: (0.0, 0.0, 1.0),
            glow_hsv: (0.0, 0.0, 1.0),
            edit_scroll: (0.0, 0.0),
            status: None,
        };
        viewer.rescan();
        viewer
    }

    fn frame(&mut self, center: Vec3, radius: f32) {
        self.yaw = START_YAW;
        self.pitch = START_PITCH;
        self.target = center;
        self.distance = radius * FIT_DISTANCE;
    }

    pub fn reset_camera(&mut self) {
        let fit = self
            .selected
            .as_ref()
            .and_then(|s| self.cache.get(s))
            .map(|p| (p.center, p.radius));
        if let Some((center, radius)) = fit {
            self.frame(center, radius);
        }
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    pub fn rescan(&mut self) {
        self.files = scan(Path::new(&self.root), Some("glb"));
        self.textures = Path::new(&self.root)
            .parent()
            .map(|dir| {
                scan(&dir.join("textures"), Some("png"))
                    .into_iter()
                    .filter_map(|p| p.to_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
    }
}

fn segment(verts: &mut Vec<Vertex>, indices: &mut Vec<u32>, a: Vec3, b: Vec3, r: f32) {
    let dir = (b - a).normalize_or_zero();
    if dir == Vec3::ZERO {
        return;
    }
    let side = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let u = dir.cross(side).normalize() * r;
    let v = dir.cross(u).normalize() * r;
    let ring = [u + v, u - v, -u - v, -u + v];
    let base = verts.len() as u32;
    for p in [a, b] {
        for o in ring {
            verts.push(Vertex {
                position: (p + o).to_array(),
                normal: o.normalize().to_array(),
                color: [1.0; 4],
                uv: [0.0, 0.0],
            });
        }
    }
    for k in 0..4u32 {
        let n = (k + 1) % 4;
        indices.extend_from_slice(&[
            base + k,
            base + n,
            base + 4 + n,
            base + k,
            base + 4 + n,
            base + 4 + k,
        ]);
    }
}

fn wire_mesh(reg: &mut MeshRegistry, mesh: Mesh) -> Option<Mesh> {
    let (src, idx) = reg.data().get(mesh.index())?.clone();
    let tris = idx.as_chunks::<3>().0;
    let pos = |i: u32| Vec3::from_array(src[i as usize].position);
    let key = |p: Vec3| {
        let q = (p * 1e4).round();
        (q.x as i64, q.y as i64, q.z as i64)
    };
    let normals: Vec<Vec3> = tris
        .iter()
        .map(|t| {
            let p = t.map(pos);
            (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero()
        })
        .collect();
    let mut edges: std::collections::HashMap<_, Vec<usize>> = std::collections::HashMap::new();
    for (n, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (key(pos(t[k])), key(pos(t[(k + 1) % 3])));
            let e = if a < b { (a, b) } else { (b, a) };
            edges.entry(e).or_default().push(n);
        }
    }
    let flat = |n: usize, a: u32, b: u32| {
        let (ka, kb) = (key(pos(a)), key(pos(b)));
        let e = if ka < kb { (ka, kb) } else { (kb, ka) };
        edges.get(&e).is_some_and(|faces| {
            faces.len() == 2
                && faces
                    .iter()
                    .filter(|&&f| f != n)
                    .all(|&f| normals[f].dot(normals[n]) > WIRE_FLAT)
        })
    };
    let mut verts = Vec::with_capacity(idx.len());
    for (n, tri) in tris.iter().enumerate() {
        let mut colors = [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        ];
        for k in 0..3 {
            let (a, b) = (tri[(k + 1) % 3], tri[(k + 2) % 3]);
            if flat(n, a, b) {
                for c in &mut colors {
                    c[k] = 1.0;
                }
            }
        }
        for (k, &i) in tri.iter().enumerate() {
            let mut v = src[i as usize];
            v.color = colors[k];
            verts.push(v);
        }
    }
    let indices = (0..verts.len() as u32).collect();
    (!verts.is_empty()).then(|| reg.add(verts, indices))
}

fn normal_mesh(reg: &mut MeshRegistry, mesh: Mesh, len: f32, width: f32) -> Option<Mesh> {
    let (src, idx) = reg.data().get(mesh.index())?.clone();
    let (mut verts, mut indices) = (Vec::new(), Vec::new());
    for tri in idx.as_chunks::<3>().0 {
        let p = [tri[0], tri[1], tri[2]].map(|i| Vec3::from_array(src[i as usize].position));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        let c = (p[0] + p[1] + p[2]) / 3.0;
        segment(&mut verts, &mut indices, c, c + n * len, width);
    }
    (!verts.is_empty()).then(|| reg.add(verts, indices))
}

fn grid_mesh(reg: &mut MeshRegistry) -> Option<Mesh> {
    let h = GRID_HALF;
    let corner = |x: f32, z: f32| Vertex {
        position: [x, 0.0, z],
        normal: [0.0, 1.0, 0.0],
        color: [1.0; 4],
        uv: [0.0, 0.0],
    };
    let verts = vec![corner(-h, -h), corner(h, -h), corner(h, h), corner(-h, h)];
    Some(reg.add(verts, vec![0, 2, 1, 0, 3, 2]))
}

fn vec3_glsl(c: Color) -> String {
    let [r, g, b, _] = c.to_array();
    format!("vec3({r:.5}, {g:.5}, {b:.5})")
}

fn grid_glsl() -> String {
    format!(
        "
float lines(vec2 p, float step) {{
    vec2 q = p / step;
    vec2 g = abs(fract(q - 0.5) - 0.5) / max(fwidth(q), vec2(1e-5));
    return min(g.x, g.y);
}}
vec4 frag(Surface s) {{
    vec2 p = s.world.xz;
    vec2 ga = abs(p) / max(fwidth(p), vec2(1e-5));
    float axis = min(ga.x, ga.y);
    float major = lines(p, {major:.4});
    float minor = lines(p, {minor:.4});
    vec3 c;
    float a;
    if (axis < 1.5) {{ c = {axis_c}; a = 1.0 - axis / 1.5; }}
    else if (major < 1.0) {{ c = {major_c}; a = 1.0 - major; }}
    else if (minor < 0.8) {{ c = {minor_c}; a = 1.0 - minor / 0.8; }}
    else {{ discard; }}
    a *= 1.0 - smoothstep({fade_from:.3}, {fade_to:.3}, length(p));
    if (a < 0.02) {{ discard; }}
    return vec4(mix({back}, c, a), 1.0);
}}
",
        major = GRID_MAJOR,
        minor = GRID_MINOR,
        axis_c = vec3_glsl(GRID_AXIS_COLOR),
        major_c = vec3_glsl(GRID_MAJOR_COLOR),
        minor_c = vec3_glsl(GRID_MINOR_COLOR),
        back = vec3_glsl(BACKDROP),
        fade_from = GRID_FADE_FROM,
        fade_to = GRID_FADE_TO,
    )
}

fn bounds(reg: &MeshRegistry, slots: &[RenderSlot]) -> (Vec3, f32) {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for s in slots {
        if let Some((verts, _)) = reg.data().get(s.mesh.index()) {
            for v in verts {
                let p = Vec3::from_array(v.position);
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    if lo.x > hi.x {
        return (Vec3::ZERO, 1.0);
    }
    ((lo + hi) * 0.5, ((hi - lo) * 0.5).length().max(0.01))
}

fn prepare(reg: &mut MeshRegistry, path: &str) -> Prepared {
    if reg.load(path).is_none() {
        return Prepared::default();
    }
    let slots = reg.resolve_parts(path);
    let pristine = reg.pristine(path).to_vec();
    let mut textured = Vec::new();
    for (s, p) in slots.iter().zip(&pristine) {
        let indices = reg.data().get(s.mesh.index()).map(|d| d.1.clone());
        let mesh = indices.map_or(s.mesh, |i| reg.add(p.verts.clone(), i));
        reg.assign_mesh_texture(mesh, p.image);
        reg.copy_skin(s.mesh, mesh);
        textured.push(mesh);
    }
    let shown: Vec<RenderSlot> = slots
        .iter()
        .zip(&textured)
        .map(|(s, m)| RenderSlot { mesh: *m, ..*s })
        .collect();
    let (center, radius) = bounds(reg, &shown);
    let mut plain = Vec::new();
    let mut wire = Vec::new();
    let mut normals = Vec::new();
    let triangles = shown
        .iter()
        .filter_map(|s| reg.data().get(s.mesh.index()))
        .map(|(_, i)| i.len() / 3)
        .sum();
    for s in &shown {
        let data = reg.data().get(s.mesh.index()).cloned();
        let copy = data.map_or(s.mesh, |(v, i)| reg.add(v, i));
        reg.copy_skin(s.mesh, copy);
        plain.push(copy);
        wire.push(wire_mesh(reg, s.mesh).unwrap_or(Mesh::CUBE));
        normals.push(
            normal_mesh(reg, s.mesh, radius * NORMAL_LEN, radius * NORMAL_WIDTH)
                .unwrap_or(Mesh::CUBE),
        );
    }
    let grid = grid_mesh(reg);
    let mut names = reg.part_names(path);
    names.resize(slots.len(), String::new());
    let mut nodes = reg.part_nodes(path);
    nodes.resize(slots.len(), String::new());
    let mut tags = reg.part_tags(path);
    tags.resize(slots.len(), Vec::new());
    Prepared {
        tags,
        base: pristine.iter().map(|p| p.material).collect(),
        pivots: pristine.iter().map(|p| p.pivot).collect(),
        names,
        nodes,
        textured,
        slots,
        plain,
        wire,
        normals,
        grid,
        center,
        radius,
        skeleton: reg.skeleton(path),
        triangles,
    }
}

pub fn select(world: &mut World, path: String) {
    let shaders = world
        .resource_mut::<tungstengine::render::d3::ShaderRegistry>()
        .ok()
        .map(|r| {
            (
                Shader(r.source(WIRE_SHADER, WIRE_GLSL)),
                Shader(r.source(GRID_SHADER, &grid_glsl())),
            )
        });
    if let (Some((wire, grid)), Ok(v)) = (shaders, world.resource_mut::<ModelViewer>()) {
        v.wire_shader = wire;
        v.grid_shader = grid;
    }
    let ready = world
        .resource::<ModelViewer>()
        .is_ok_and(|v| v.cache.contains_key(&path));
    let saved = world
        .resource_mut::<MeshRegistry>()
        .ok()
        .map(|reg| {
            reg.load(&path);
            reg.model_override(&path)
        })
        .unwrap_or_default();
    if !ready {
        let prepared = match world.resource_mut::<MeshRegistry>() {
            Ok(reg) => prepare(reg, &path),
            Err(_) => return,
        };
        if let Ok(v) = world.resource_mut::<ModelViewer>() {
            v.cache.insert(path.clone(), prepared);
        }
    }
    let Ok(v) = world.resource_mut::<ModelViewer>() else {
        return;
    };
    let (center, radius, skeleton) = v
        .cache
        .get(&path)
        .map(|p| (p.center, p.radius, p.skeleton.clone()))
        .unwrap_or((Vec3::ZERO, 1.0, None));
    v.frame(center, radius);
    v.clip = 0;
    v.animator = skeleton.map(Animator::new);
    v.selected = Some(path.clone());
    v.part = None;
    v.status = None;
    v.draft = saved.clone();
    v.saved = saved;
    sync_textures(world, &path);
}

fn sync_textures(world: &mut World, path: &str) {
    let Ok(v) = world.resource::<ModelViewer>() else {
        return;
    };
    let Some(p) = v.cache.get(path) else {
        return;
    };
    let wanted: Vec<(Mesh, Option<String>)> = p
        .textured
        .iter()
        .enumerate()
        .map(|(i, m)| (*m, v.draft.part(i).and_then(|o| o.texture.clone())))
        .collect();
    let Ok(reg) = world.resource_mut::<MeshRegistry>() else {
        return;
    };
    for (i, (mesh, texture)) in wanted.into_iter().enumerate() {
        let image = reg.part_texture(path, i, texture.as_deref());
        reg.assign_mesh_texture(mesh, image);
    }
}

impl ModelViewer {
    pub fn dirty(&self) -> bool {
        self.draft.pruned() != self.saved.pruned()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_sidecar(path: &str, ov: &ModelOverride) -> std::io::Result<()> {
    let file = sidecar_path(path);
    if ov.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    std::fs::write(file, ov.to_toml())
}

#[cfg(target_arch = "wasm32")]
fn write_sidecar(_path: &str, _ov: &ModelOverride) -> std::io::Result<()> {
    Err(std::io::Error::other("read-only"))
}

pub fn save(world: &mut World) {
    let Some((path, ov)) = world.resource::<ModelViewer>().ok().and_then(|v| {
        let path = v.selected.clone()?;
        let names = v.cache.get(&path)?.names.clone();
        Some((path, v.draft.pruned().named(&names)))
    }) else {
        return;
    };
    let result = write_sidecar(&path, &ov);
    if let Ok(reg) = world.resource_mut::<MeshRegistry>() {
        reg.apply_override(&path, ov.clone());
        reg.mark_override_saved(&path);
    }
    refresh_renderers(world, std::slice::from_ref(&path));
    if let Ok(v) = world.resource_mut::<ModelViewer>() {
        match result {
            Ok(()) => {
                v.status = Some(format!("saved to {}", sidecar_path(&path)));
                v.draft = ov.clone();
                v.saved = ov;
            }
            Err(e) => {
                log::error!("save {}: {e}", sidecar_path(&path));
                v.status = Some(format!("save failed: {e}"));
            }
        }
    }
}

pub fn revert(world: &mut World) {
    let Some(path) = world.resource_mut::<ModelViewer>().ok().and_then(|v| {
        v.draft = v.saved.clone();
        v.status = None;
        v.selected.clone()
    }) else {
        return;
    };
    sync_textures(world, &path);
}

fn material_item(mesh: Mesh, model: Mat4, m: Material) -> RenderItem {
    RenderItem {
        faces: m.faces,
        metallic: m.metallic,
        roughness: m.roughness,
        blend: m.blend,
        emissive: m.emissive,
        ..item(mesh, model, m.color, m.shader, DepthLayer::Normal)
    }
}

fn item(mesh: Mesh, model: Mat4, color: Color, shader: Shader, layer: DepthLayer) -> RenderItem {
    RenderItem {
        mesh,
        model,
        color,
        shader,
        faces: Faces::Both,
        metallic: 0.0,
        roughness: 1.0,
        uv_offset: [0.0, 0.0],
        uv_scale: [1.0, 1.0],
        params: [0.0; 16],
        layer,
        blend: Blend::Opaque,
        emissive: [0.0; 3],
        cast_shadows: false,
        outline_occlude: true,
        cell: 0,
        visible: true,
    }
}

fn component_color(i: usize) -> Color {
    let hue = (i as f32 * COMPONENT_HUE_STEP).fract() * 6.0;
    let k = |n: f32| {
        let x = (n + hue) % 6.0;
        1.0 - COMPONENT_SAT * (x.min(4.0 - x).clamp(0.0, 1.0))
    };
    let v = COMPONENT_VALUE * 255.0;
    Color::rgb((k(5.0) * v) as u8, (k(3.0) * v) as u8, (k(1.0) * v) as u8)
}

fn line_item(from: Vec3, to: Vec3, width: f32, color: Color) -> RenderItem {
    let len = from.distance(to).max(1e-6);
    let rot = Quat::from_rotation_arc(Vec3::Y, (to - from) / len);
    let model =
        Mat4::from_scale_rotation_translation(Vec3::new(width, len, width), rot, (from + to) * 0.5);
    item(Mesh::CUBE, model, color, Shader::UNLIT, DepthLayer::Overlay)
}

fn joint_worlds(skeleton: &Skeleton, animator: Option<&Animator>) -> Vec<Mat4> {
    skeleton
        .joints
        .iter()
        .enumerate()
        .map(|(i, j)| {
            let bind = j.inv_bind_world.inverse();
            animator.map_or(bind, |a| a.delta(Some(i)) * bind)
        })
        .collect()
}

pub fn scene(world: &World) -> Option<Scene> {
    let v = world.resource::<ModelViewer>().ok()?;
    if !v.open {
        return None;
    }
    let rot = Quat::from_euler(EulerRot::YXZ, v.yaw, v.pitch, 0.0);
    let eye = v.target + rot * Vec3::new(0.0, 0.0, v.distance);
    let camera = CameraView {
        world: Mat4::from_rotation_translation(rot, eye),
        fov: 0.8,
        near: v.distance * 0.01,
        far: v.distance * 100.0,
    };
    let mut items = Vec::new();
    let mut joints = Vec::new();
    let backdrop = Mat4::from_scale_rotation_translation(
        Vec3::splat(v.distance * 40.0),
        Quat::IDENTITY,
        v.target,
    );
    items.push(item(
        Mesh::CUBE,
        backdrop,
        BACKDROP,
        Shader::UNLIT,
        DepthLayer::Normal,
    ));
    if let Some(p) = v.selected.as_ref().and_then(|s| v.cache.get(s)) {
        if let Some(grid) = p.grid {
            items.push(item(
                grid,
                Mat4::IDENTITY,
                Color::WHITE,
                v.grid_shader,
                DepthLayer::Behind,
            ));
        }
        let animator = v.animator.as_ref().filter(|_| v.animate);
        let skin_tag = p
            .skeleton
            .as_ref()
            .and_then(|sk| {
                tungstengine::render::d3::push_joint_palette(
                    &mut joints,
                    (0..sk.joints.len())
                        .map(|j| animator.map_or(Mat4::IDENTITY, |a| a.delta(Some(j)))),
                )
            })
            .unwrap_or(0);
        let first_item = items.len();
        for (i, s) in p.slots.iter().enumerate() {
            if p.tags[i].iter().any(|t| v.hidden_tags.contains(t)) {
                continue;
            }
            let part = v.draft.part(i).cloned().unwrap_or_default();
            let offset = part.matrix(p.pivots[i]);
            let model = animator.map_or(Mat4::IDENTITY, |a| a.delta(s.bone)) * offset;
            let mut material = part.material(p.base[i]);
            let mesh = if v.textured {
                p.textured[i]
            } else {
                p.plain[i]
            };
            if !v.colors {
                material = Material::LIT.color(component_color(i)).faces(Faces::Both);
            }
            items.push(material_item(mesh, model, material));
            if v.wireframe || v.part == Some(i) {
                items.push(item(
                    p.wire[i],
                    model,
                    Color::WHITE,
                    v.wire_shader,
                    DepthLayer::Normal,
                ));
            }
            if v.normals {
                items.push(item(
                    p.normals[i],
                    model,
                    NORMAL,
                    Shader::UNLIT,
                    DepthLayer::Normal,
                ));
            }
        }
        for it in &mut items[first_item..] {
            it.cell |= skin_tag;
        }
        if v.bones
            && let Some(sk) = &p.skeleton
        {
            let worlds = joint_worlds(sk, animator);
            let line = p.radius * BONE_LINE;
            let ring = p.radius * JOINT_RING;
            let (right, up) = (rot * Vec3::X, rot * Vec3::Y);
            for (i, j) in sk.joints.iter().enumerate() {
                let at = worlds[i].transform_point3(Vec3::ZERO);
                for k in 0..JOINT_SIDES {
                    let a0 = k as f32 / JOINT_SIDES as f32 * std::f32::consts::TAU;
                    let a1 = (k + 1) as f32 / JOINT_SIDES as f32 * std::f32::consts::TAU;
                    let p0 = at + (right * a0.cos() + up * a0.sin()) * ring;
                    let p1 = at + (right * a1.cos() + up * a1.sin()) * ring;
                    items.push(line_item(p0, p1, line, JOINT_COLOR));
                }
                items.push(line_item(
                    at - right * ring,
                    at + right * ring,
                    line,
                    JOINT_COLOR,
                ));
                items.push(line_item(at - up * ring, at + up * ring, line, JOINT_COLOR));
                let Some(parent) = j.parent else {
                    continue;
                };
                let from = worlds[parent].transform_point3(Vec3::ZERO);
                let len = from.distance(at);
                if len < 1e-5 {
                    continue;
                }
                let dir = (at - from) / len;
                let side = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                let u = dir.cross(side).normalize() * len * BONE_GIRTH;
                let w = dir.cross(u).normalize() * len * BONE_GIRTH;
                let waist = from + dir * len * BONE_WAIST;
                let corners = [waist + u, waist + w, waist - u, waist - w];
                for c in 0..4 {
                    items.push(line_item(from, corners[c], line, BONE));
                    items.push(line_item(corners[c], at, line, BONE));
                    items.push(line_item(corners[c], corners[(c + 1) % 4], line, BONE));
                }
            }
        }
    }
    Some(Scene {
        camera,
        items,
        lighting: Lighting {
            sun_dir: rot * LIGHT_FROM,
            ambient: AMBIENT,
            specular: 0.0,
            fresnel: 0.0,
            background: BACKDROP,
            ..Default::default()
        },
        time: world.resource::<Time>().map_or(0.0, |t| t.elapsed),
        joints,
        ..Default::default()
    })
}

pub fn intro(world: &World) -> f32 {
    world
        .resource::<ModelViewer>()
        .map_or(0.0, |v| if v.open { 1.0 } else { 0.0 })
}

pub fn update(world: &mut World) -> SysResult {
    let dt = world.resource::<Time>()?.dt;
    let v = world.resource_mut::<ModelViewer>()?;
    if !v.open {
        return Ok(());
    }
    if v.animate
        && let Some(a) = v.animator.as_mut()
    {
        a.advance(dt);
    }
    Ok(())
}

fn orbit(world: &mut World, ui: &UI, view: Rect) {
    let (left, right, wheel) = match world.resource::<Input>() {
        Ok(i) => (
            i.mouse_held(MouseButton::Left),
            i.mouse_held(MouseButton::Right),
            i.scroll(),
        ),
        Err(_) => return,
    };
    let cursor = ui.cursor();
    let Ok(v) = world.resource_mut::<ModelViewer>() else {
        return;
    };
    let inside = view.contains(cursor);
    let last = v.last_cursor.replace(cursor);
    let dragging = (left || right) && last.is_some_and(|l| view.contains(l));
    if let Some((lx, ly)) = last.filter(|_| dragging) {
        let (dx, dy) = (cursor.0 - lx, cursor.1 - ly);
        if left {
            v.yaw -= dx * ORBIT_SPEED;
            v.pitch = (v.pitch - dy * ORBIT_SPEED).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        } else {
            let rot = Quat::from_euler(EulerRot::YXZ, v.yaw, v.pitch, 0.0);
            let k = v.distance * 0.0015;
            v.target += rot * Vec3::new(-dx * k, dy * k, 0.0);
        }
    }
    if inside && wheel != 0.0 {
        v.distance = (v.distance * (1.0 - wheel.signum() * ZOOM_STEP)).max(0.01);
    }
}

fn axis_gizmo(ui: &mut UI, view: Rect, rot: Quat) {
    let center = (view.x + GIZMO_MARGIN, view.y + view.h - GIZMO_MARGIN);
    let to_view = rot.inverse();
    let mut axes: Vec<(Vec3, Color, &str)> = vec![
        (to_view * Vec3::X, GIZMO_X, "X"),
        (to_view * Vec3::Y, GIZMO_Y, "Y"),
        (to_view * Vec3::Z, GIZMO_Z, "Z"),
    ];
    axes.sort_by(|a, b| a.0.z.total_cmp(&b.0.z));
    for (dir, color, label) in axes {
        let tip = (center.0 + dir.x * GIZMO_LEN, center.1 - dir.y * GIZMO_LEN);
        ui.line_z(center, tip, color, GIZMO_LINE, Z + 0.2);
        let dot = Rect::new(
            tip.0 - GIZMO_DOT * 0.5,
            tip.1 - GIZMO_DOT * 0.5,
            GIZMO_DOT,
            GIZMO_DOT,
        )
        .with_z(Z + 0.3);
        ui.fill_round(dot, color, GIZMO_DOT * 0.5);
        let w = ui.text_width(GIZMO_TEXT, label);
        ui.label(
            tip.0 - w * 0.5,
            tip.1 - GIZMO_TEXT * 0.55,
            label,
            ui.theme.panel_bg,
            GIZMO_TEXT,
            Z + 0.4,
        );
    }
}

pub fn draw(world: &mut World, ui: &mut UI) -> bool {
    let Ok(v) = world.resource::<ModelViewer>() else {
        return false;
    };
    if !v.open {
        return false;
    }
    let selected = v.selected.clone();
    let panel = Rect::new(0.0, TOP, PANEL_W, ui.height - TOP).with_z(Z);
    ui.block_pointer(panel);
    ui.fill(panel, ui.theme.panel_bg);

    let mut picked: Option<PathBuf> = None;
    if let Ok(v) = world.resource_mut::<ModelViewer>() {
        let search = Rect::new(PAD, TOP + PAD, PANEL_W - PAD * 2.0, SEARCH_H).with_z(Z + 0.1);
        ui.add(
            TextInput::new(search, "model-viewer-search", &mut v.search)
                .placeholder("search models"),
        );
        let body = Rect::new(
            PAD,
            TOP + PAD * 2.0 + SEARCH_H,
            PANEL_W - PAD * 2.0,
            ui.height - TOP - SEARCH_H - PAD * 3.0,
        )
        .with_z(Z + 0.1);
        let root = PathBuf::from(&v.root);
        let current = selected.as_ref().map(PathBuf::from);
        picked = ui.add(
            DirTree::new(body, "model-viewer-list", &root, &v.files, &mut v.tree)
                .selected(current.as_deref())
                .search(&v.search),
        );
    }

    let view = Rect::new(
        PANEL_W,
        TOP + BAR_H,
        ui.width - PANEL_W - EDIT_W,
        ui.height - TOP - BAR_H,
    );
    let mut action = editor(world, ui);
    let bar = Rect::new(PANEL_W, TOP, ui.width - PANEL_W, BAR_H).with_z(Z);
    ui.block_pointer(bar);
    ui.fill(bar, ui.theme.panel_bg.with_alpha(0.85));
    if let Ok(v) = world.resource_mut::<ModelViewer>() {
        let mut x = PANEL_W + PAD;
        let y = TOP + (BAR_H - 24.0) * 0.5;
        let has_bones = v.animator.is_some();
        for (value, label) in [
            (&mut v.colors, "colors"),
            (&mut v.textured, "texture"),
            (&mut v.wireframe, "wireframe"),
            (&mut v.normals, "normals"),
            (&mut v.bones, "bones"),
            (&mut v.animate, "animate"),
        ] {
            let r = ui.add(Checkbox::new(value, label).at(x, y).z(Z + 0.1));
            x += r.rect.w + PAD;
        }
        if has_bones && let Some(a) = v.animator.as_mut() {
            let clips: Vec<String> = a.clips().map(str::to_string).collect();
            if !clips.is_empty() {
                let name = &clips[v.clip % clips.len()];
                let w = ui.text_width(TEXT, name) + 28.0;
                let r = Rect::new(x, y - 2.0, w, 28.0).with_z(Z + 0.1);
                if button(ui, r, name, true, "model-viewer-clip") {
                    v.clip = (v.clip + 1) % clips.len();
                    a.play(&clips[v.clip]);
                }
                x += w + PAD;
            }
        }
        let reset = Rect::new(x, y - 2.0, RESET_W, 28.0).with_z(Z + 0.1);
        if button(ui, reset, "reset camera", true, "model-viewer-reset") {
            v.reset_camera();
        }
        x += RESET_W + PAD * 2.0;
        let mut tags: Vec<String> = v
            .selected
            .as_ref()
            .and_then(|s| v.cache.get(s))
            .map(|p| p.tags.iter().flatten().cloned().collect())
            .unwrap_or_default();
        tags.sort();
        tags.dedup();
        for tag in tags {
            let mut shown = !v.hidden_tags.contains(&tag);
            let r = ui.add(Checkbox::new(&mut shown, &tag).at(x, y).z(Z + 0.1));
            x += r.rect.w + PAD;
            let was = !v.hidden_tags.contains(&tag);
            if shown != was {
                if shown {
                    v.hidden_tags.retain(|t| *t != tag);
                } else {
                    v.hidden_tags.push(tag);
                }
            }
        }
        axis_gizmo(
            ui,
            view,
            Quat::from_euler(EulerRot::YXZ, v.yaw, v.pitch, 0.0),
        );
        let tris = v
            .selected
            .as_ref()
            .and_then(|p| v.cache.get(p))
            .map(|p| p.triangles);
        if let Some(t) = tris {
            let text = format!("{t} triangles");
            let w = ui.text_width(TEXT, &text);
            ui.label(
                view.x + view.w - w - PAD,
                view.y + view.h - TEXT - PAD,
                &text,
                ui.theme.disabled_fg,
                TEXT,
                Z,
            );
        }
        if v.selected.is_none() {
            let hint = "pick a model from the list";
            let w = ui.text_width(TEXT, hint);
            ui.label(
                view.x + (view.w - w) * 0.5,
                view.y + view.h * 0.5,
                hint,
                ui.theme.disabled_fg,
                TEXT,
                Z,
            );
        }
    }
    match picked {
        Some(path) => select(world, path.to_string_lossy().into_owned()),
        None => orbit(world, ui, view),
    }
    match action.take() {
        Some(EditAction::Save) => save(world),
        Some(EditAction::Revert) => revert(world),
        Some(EditAction::Texture) => {
            if let Some(path) = world
                .resource::<ModelViewer>()
                .ok()
                .and_then(|v| v.selected.clone())
            {
                sync_textures(world, &path);
            }
        }
        None => {}
    }
    true
}

enum EditAction {
    Save,
    Revert,
    Texture,
}

fn cycle(options: &[&str], current: &str) -> String {
    let at = options.iter().position(|o| *o == current).unwrap_or(0);
    options[(at + 1) % options.len()].to_string()
}

fn texture_label(texture: Option<&str>) -> String {
    texture
        .and_then(|t| Path::new(t).file_stem().and_then(|s| s.to_str()))
        .map_or("original".to_string(), str::to_string)
}

fn next_texture(textures: &[String], current: Option<&str>) -> Option<String> {
    let at = current.and_then(|c| textures.iter().position(|t| t == c));
    match at {
        None => textures.first().cloned(),
        Some(i) => textures.get(i + 1).cloned(),
    }
}

fn axis_sliders(
    ui: &mut UI,
    at: (f32, f32, f32),
    values: &mut [f32; 3],
    range: (f32, f32),
    id: &str,
) -> bool {
    let (x, mut y, w) = at;
    let mut changed = false;
    for (k, axis) in ["x", "y", "z"].iter().enumerate() {
        let readout = format!("{:.2}", values[k]);
        let r = Rect::new(x, y, w, FIELD_H).with_z(Z + 0.3);
        let resp = ui.add(
            Slider::new(&mut values[k], r, (id, k))
                .range(range.0, range.1)
                .label(axis)
                .readout(&readout),
        );
        changed |= resp.changed;
        y += FIELD_H + 4.0;
    }
    changed
}

fn heading(ui: &mut UI, x: f32, y: f32, text: &str) {
    ui.label(x, y, text, ui.theme.disabled_fg, TEXT - 2.0, Z + 0.3);
}

fn part_editor(
    ui: &mut UI,
    at: (f32, f32, f32),
    part: &mut PartOverride,
    base: Material,
    pickers: (&mut (f32, f32, f32), &mut (f32, f32, f32)),
    textures: &[String],
    radius: f32,
) -> (f32, bool) {
    let (x, mut y, w) = at;
    let (hsv, glow_hsv) = pickers;
    let mut texture_changed = false;
    let m = part.material(base);
    heading(ui, x, y, "color");
    y += TEXT + 4.0;
    let picker = Rect::new(x, y, w, PICKER_H).with_z(Z + 0.3);
    if ui.add(ColorPicker::new(hsv, picker, "model-part-color")) {
        let c = Color::hsv(hsv.0, hsv.1, hsv.2);
        part.color = Some([c.r, c.g, c.b, m.color.a]);
    }
    y += PICKER_H + 8.0;
    let mut alpha = m.color.a;
    let readout = format!("{alpha:.2}");
    let r = Rect::new(x, y, w, FIELD_H).with_z(Z + 0.3);
    if ui
        .add(
            Slider::new(&mut alpha, r, "model-part-alpha")
                .label("alpha")
                .readout(&readout),
        )
        .changed
    {
        part.color = Some([m.color.r, m.color.g, m.color.b, alpha]);
    }
    y += FIELD_H + 10.0;

    heading(ui, x, y, "emission");
    y += TEXT + 4.0;
    let picker = Rect::new(x, y, w, PICKER_H).with_z(Z + 0.3);
    if ui.add(ColorPicker::new(glow_hsv, picker, "model-part-emissive")) {
        let c = Color::hsv(glow_hsv.0, glow_hsv.1, glow_hsv.2);
        part.emissive = Some([c.r, c.g, c.b]);
        part.emissive_strength.get_or_insert(1.0);
    }
    y += PICKER_H + 8.0;
    let mut strength = part.emissive_strength.unwrap_or(0.0);
    let readout = format!("{strength:.2}");
    let r = Rect::new(x, y, w, FIELD_H).with_z(Z + 0.3);
    if ui
        .add(
            Slider::new(&mut strength, r, "model-part-emissive-strength")
                .range(0.0, EMISSIVE_MAX)
                .label("strength")
                .readout(&readout),
        )
        .changed
    {
        part.emissive_strength = Some(strength);
        part.emissive.get_or_insert([1.0; 3]);
    }
    y += FIELD_H + 10.0;

    heading(ui, x, y, "material");
    y += TEXT + 4.0;
    let third = (w - 8.0) / 3.0;
    let fields = [
        (shader_name(m.shader), &SHADERS[..], 0),
        (blend_name(m.blend), &BLENDS[..], 1),
        (faces_name(m.faces), &FACES[..], 2),
    ];
    for (k, (current, options, which)) in fields.into_iter().enumerate() {
        let r = Rect::new(x + k as f32 * (third + 4.0), y, third, 28.0).with_z(Z + 0.3);
        if button(ui, r, current, true, &format!("model-part-enum-{which}")) {
            let next = Some(cycle(options, current));
            match which {
                0 => part.shader = next,
                1 => part.blend = next,
                _ => part.faces = next,
            }
        }
    }
    y += 34.0;
    for (value, label, id) in [
        (&mut part.metallic, "metallic", "model-part-metallic"),
        (&mut part.roughness, "roughness", "model-part-roughness"),
    ] {
        let mut v = value.unwrap_or(if id.ends_with("metallic") {
            m.metallic
        } else {
            m.roughness
        });
        let readout = format!("{v:.2}");
        let r = Rect::new(x, y, w, FIELD_H).with_z(Z + 0.3);
        if ui
            .add(Slider::new(&mut v, r, id).label(label).readout(&readout))
            .changed
        {
            *value = Some(v);
        }
        y += FIELD_H + 4.0;
    }
    y += 6.0;
    let label = format!("texture: {}", texture_label(part.texture.as_deref()));
    let r = Rect::new(x, y, w, 28.0).with_z(Z + 0.3);
    if button(ui, r, &label, !textures.is_empty(), "model-part-texture") {
        part.texture = next_texture(textures, part.texture.as_deref());
        texture_changed = true;
    }
    y += 38.0;

    let reach = radius.max(0.1) * POS_RANGE;
    let mut pos = part.position.unwrap_or([0.0; 3]);
    heading(ui, x, y, "position");
    y += TEXT + 4.0;
    if axis_sliders(ui, (x, y, w), &mut pos, (-reach, reach), "model-part-pos") {
        part.position = Some(pos);
    }
    y += (FIELD_H + 4.0) * 3.0 + 6.0;
    let mut rot = part.rotation.unwrap_or([0.0; 3]);
    heading(ui, x, y, "rotation");
    y += TEXT + 4.0;
    if axis_sliders(ui, (x, y, w), &mut rot, (-180.0, 180.0), "model-part-rot") {
        part.rotation = Some(rot);
    }
    y += (FIELD_H + 4.0) * 3.0 + 6.0;
    let mut scale = part.scale.unwrap_or([1.0; 3]);
    heading(ui, x, y, "scale");
    y += TEXT + 4.0;
    if axis_sliders(
        ui,
        (x, y, w),
        &mut scale,
        (SCALE_MIN, SCALE_MAX),
        "model-part-scale",
    ) {
        part.scale = Some(scale);
    }
    y += (FIELD_H + 4.0) * 3.0 + 6.0;
    let r = Rect::new(x, y, w, 28.0).with_z(Z + 0.3);
    if button(ui, r, "clear part", !part.is_empty(), "model-part-clear") {
        let had_texture = part.texture.is_some();
        *part = PartOverride {
            slot: part.slot,
            name: part.name.clone(),
            ..Default::default()
        };
        texture_changed |= had_texture;
        *hsv = base.color.to_hsv();
        *glow_hsv = (0.0, 0.0, 1.0);
    }
    y += 38.0;
    (y, texture_changed)
}

fn editor(world: &mut World, ui: &mut UI) -> Option<EditAction> {
    let v = world.resource_mut::<ModelViewer>().ok()?;
    let path = v.selected.clone()?;
    let panel = Rect::new(
        ui.width - EDIT_W,
        TOP + BAR_H,
        EDIT_W,
        ui.height - TOP - BAR_H,
    )
    .with_z(Z);
    ui.block_pointer(panel);
    ui.fill(panel, ui.theme.panel_bg);
    let p = v.cache.get(&path)?;
    let names = p.names.clone();
    let nodes = p.nodes.clone();
    let base = p.base.clone();
    let radius = p.radius;
    let body = Rect::new(
        panel.x + PAD,
        panel.y + PAD,
        EDIT_W - PAD * 2.0,
        panel.h - FOOT_H - PAD,
    )
    .with_z(Z + 0.1);
    let mut action = None;
    let mut content = v.edit_scroll;
    let mut picked_part = None;
    {
        let ModelViewer {
            draft,
            part: current,
            hsv,
            glow_hsv,
            textures,
            ..
        } = &mut *v;
        ui.add(ScrollView::new(
            body,
            "model-editor",
            &mut content,
            |ui, (ox, oy)| {
                let mut y = oy;
                heading(ui, ox, y, "parts");
                y += TEXT + 6.0;
                for (i, name) in names.iter().enumerate() {
                    let r = Rect::new(ox, y, body.w, ROW_H).with_z(Z + 0.2);
                    let resp = ui.interact_id(r, ("model-part-row", i));
                    if *current == Some(i) {
                        ui.fill(r, ui.theme.selected.with_alpha(0.35));
                    } else if resp.hovered {
                        ui.fill(r, ui.theme.button_hover);
                    }
                    let m = draft.part(i).map_or(base[i], |o| o.material(base[i]));
                    let sw = Rect::new(ox + 6.0, y + (ROW_H - SWATCH) * 0.5, SWATCH, SWATCH)
                        .with_z(Z + 0.3);
                    ui.fill(sw, m.color.with_alpha(1.0));
                    let edited = draft.part(i).is_some_and(|o| !o.is_empty());
                    let node = nodes.get(i).filter(|n| !n.is_empty());
                    let title = match node {
                        Some(n) => n.clone(),
                        None if name.is_empty() => format!("part {i}"),
                        None => name.clone(),
                    };
                    let title = if edited { format!("{title} *") } else { title };
                    let tx = ox + SWATCH + 14.0;
                    let ty = y + (ROW_H - TEXT) * 0.5;
                    ui.label(tx, ty, &title, ui.theme.label, TEXT, Z + 0.3);
                    if node.is_some() && !name.is_empty() {
                        let mx = tx + ui.text_width(TEXT, &title);
                        let material = format!(" - {name}");
                        ui.label(mx, ty, &material, Color::GRAY_500, TEXT, Z + 0.3);
                    }
                    if resp.clicked() {
                        picked_part = Some(i);
                    }
                    y += ROW_H;
                }
                y += 10.0;
                if let Some(i) = current.filter(|i| *i < names.len()) {
                    let part = draft.part_mut(i, &names[i]);
                    let (end, texture) = part_editor(
                        ui,
                        (ox, y, body.w),
                        part,
                        base[i],
                        (hsv, glow_hsv),
                        textures,
                        radius,
                    );
                    if texture {
                        action = Some(EditAction::Texture);
                    }
                    y = end;
                }
                (ox + body.w, y)
            },
        ));
    }
    v.edit_scroll = content;
    if let Some(i) = picked_part {
        if v.part == Some(i) {
            v.part = None;
        } else {
            v.part = Some(i);
            let m = v.draft.part(i).map_or(base[i], |o| o.material(base[i]));
            v.hsv = m.color.to_hsv();
            let glow = v.draft.part(i).and_then(|o| o.emissive).unwrap_or([1.0; 3]);
            v.glow_hsv = Color::new(glow[0], glow[1], glow[2], 1.0).to_hsv();
        }
    }

    let foot = panel.y + panel.h - FOOT_H;
    let dirty = v.dirty();
    let (status, color) = match (&v.status, dirty) {
        (_, true) => ("unsaved changes".to_string(), ui.theme.value),
        (Some(s), false) => (s.clone(), ui.theme.label),
        (None, false) => (
            if v.saved.is_empty() {
                "no changes".to_string()
            } else {
                sidecar_path(&path)
            },
            ui.theme.disabled_fg,
        ),
    };
    ui.label(
        panel.x + PAD,
        foot + 6.0,
        &status,
        color,
        TEXT - 2.0,
        Z + 0.2,
    );
    let half = (EDIT_W - PAD * 3.0) * 0.5;
    let r = Rect::new(panel.x + PAD, foot + 32.0, half, 30.0).with_z(Z + 0.2);
    if button(ui, r, "save", dirty, "model-editor-save") {
        action = Some(EditAction::Save);
    }
    let r = Rect::new(panel.x + PAD * 2.0 + half, foot + 32.0, half, 30.0).with_z(Z + 0.2);
    if button(ui, r, "revert", dirty, "model-editor-revert") {
        action = Some(EditAction::Revert);
    }
    action
}

#[cfg(test)]
mod shader_tests {
    use super::*;
    use tungstengine::render::d3::ShaderRegistry;

    fn stage_compiles(name: &str, src: &str, stage: naga::ShaderStage, define: &str) {
        let mut opts = naga::front::glsl::Options::from(stage);
        opts.defines.insert(define.to_string(), "1".to_string());
        let module = naga::front::glsl::Frontend::default()
            .parse(&opts, src)
            .unwrap_or_else(|e| panic!("{name} {define}: {e:?}"));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name} {define}: {e:?}"));
    }

    fn fragment_compiles(name: &str, source: &str) {
        let mut reg = ShaderRegistry::new();
        let handle = reg.source(name, source) as usize;
        stage_compiles(
            name,
            reg.vertex_source(handle),
            naga::ShaderStage::Vertex,
            "VERTEX",
        );
        stage_compiles(
            name,
            reg.fragment_source(handle),
            naga::ShaderStage::Fragment,
            "FRAGMENT",
        );
    }

    #[test]
    fn viewer_shaders_compile() {
        fragment_compiles(WIRE_SHADER, WIRE_GLSL);
        fragment_compiles(GRID_SHADER, &grid_glsl());
    }

    #[test]
    fn flat_quads_hide_their_diagonal() {
        let mut reg = MeshRegistry::new();
        let wire = wire_mesh(&mut reg, Mesh::CUBE).unwrap();
        let (verts, _) = &reg.data()[wire.index()];
        let hidden = verts
            .chunks(3)
            .filter(|t| (0..3).any(|k| t.iter().all(|v| v.color[k] == 1.0)))
            .count();
        assert_eq!(hidden, verts.len() / 3);
    }
}
