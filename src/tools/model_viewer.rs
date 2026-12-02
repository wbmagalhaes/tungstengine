use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use glam::{EulerRot, Mat4, Quat, Vec3};
use winit::event::MouseButton;

use crate::animation::{Animator, Skeleton};
use crate::color::Color;
use crate::ecs::prelude::*;
use crate::input::Input;
use crate::render::d3::{
    Blend, CameraView, DepthLayer, Faces, Lighting, Mesh, MeshRegistry, RenderItem, RenderSlot,
    Scene, Shader, Vertex,
};
use crate::ui::{Checkbox, Rect, ScrollView, TextInput, UI, button};

const PANEL_W: f32 = 320.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 26.0;
const INDENT: f32 = 16.0;
const SEARCH_H: f32 = 34.0;
const TEXT: f32 = 15.0;
const ICON: f32 = 10.0;
const BAR_H: f32 = 44.0;
const Z: f32 = 40.0;
const BACKDROP: Color = Color::rgb(24, 26, 32);
const PANEL: Color = Color::rgb(16, 18, 22);
const ROW_HOVER: Color = Color::rgb(36, 40, 50);
const ROW_PICKED: Color = Color::rgb(70, 60, 110);
const FOLDER: Color = Color::rgb(200, 170, 90);
const FILE: Color = Color::rgb(140, 170, 220);
const LABEL: Color = Color::rgb(220, 222, 228);
const MUTED: Color = Color::rgb(130, 134, 144);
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

#[derive(Default)]
struct Prepared {
    slots: Vec<RenderSlot>,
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
    files: Vec<String>,
    search: String,
    scroll: (f32, f32),
    closed: BTreeSet<String>,
    folded: bool,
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
}

impl ModelViewer {
    pub fn new(root: &str) -> Self {
        let mut viewer = ModelViewer {
            open: false,
            root: root.to_string(),
            files: Vec::new(),
            search: String::new(),
            scroll: (0.0, 0.0),
            closed: BTreeSet::new(),
            folded: false,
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

    pub fn rescan(&mut self) {
        let mut files = Vec::new();
        collect(Path::new(&self.root), &mut files);
        files.sort_by_key(|f| tree_key(f));
        self.files = files;
        if !self.folded {
            self.folded = true;
            let nested = self.nested_folders();
            self.closed.extend(nested);
        }
    }

    fn nested_folders(&self) -> Vec<String> {
        self.files
            .iter()
            .flat_map(|f| {
                let parts: Vec<&str> = self.relative(f).split('/').collect();
                (1..parts.len().saturating_sub(1))
                    .map(|d| parts[..=d].join("/"))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn relative<'a>(&self, path: &'a str) -> &'a str {
        path.strip_prefix(&self.root)
            .map(|p| p.trim_start_matches('/'))
            .unwrap_or(path)
    }
}

fn tree_key(path: &str) -> Vec<(bool, String)> {
    let parts: Vec<&str> = path.split('/').collect();
    let last = parts.len().saturating_sub(1);
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| (i == last, p.to_lowercase()))
        .collect()
}

fn collect(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = crate::assets::read_dir(dir) else {
        return;
    };
    for path in entries {
        if crate::assets::is_dir(&path) {
            collect(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("glb")
            && let Some(s) = path.to_str()
        {
            out.push(s.to_string());
        }
    }
}

enum Row {
    Folder {
        path: String,
        name: String,
        depth: usize,
        open: bool,
    },
    File {
        path: String,
        name: String,
        depth: usize,
    },
}

fn rows(viewer: &ModelViewer) -> Vec<Row> {
    let needle = viewer.search.trim().to_lowercase();
    if !needle.is_empty() {
        return viewer
            .files
            .iter()
            .filter(|f| viewer.relative(f).to_lowercase().contains(&needle))
            .map(|f| Row::File {
                path: f.clone(),
                name: viewer.relative(f).to_string(),
                depth: 0,
            })
            .collect();
    }
    let mut out = Vec::new();
    let mut shown: BTreeSet<String> = BTreeSet::new();
    for file in &viewer.files {
        let rel = viewer.relative(file);
        let parts: Vec<&str> = rel.split('/').collect();
        let mut hidden = false;
        for depth in 0..parts.len() - 1 {
            let folder = parts[..=depth].join("/");
            if hidden {
                break;
            }
            let open = !viewer.closed.contains(&folder);
            if shown.insert(folder.clone()) {
                out.push(Row::Folder {
                    path: folder.clone(),
                    name: parts[depth].to_string(),
                    depth,
                    open,
                });
            }
            hidden = !open;
        }
        if !hidden {
            out.push(Row::File {
                path: file.clone(),
                name: parts[parts.len() - 1].to_string(),
                depth: parts.len() - 1,
            });
        }
    }
    out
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
    let slots = reg.resolve(path);
    let (center, radius) = bounds(reg, &slots);
    let mut plain = Vec::new();
    let mut wire = Vec::new();
    let mut normals = Vec::new();
    let triangles = slots
        .iter()
        .filter_map(|s| reg.data().get(s.mesh.index()))
        .map(|(_, i)| i.len() / 3)
        .sum();
    for s in &slots {
        let data = reg.data().get(s.mesh.index()).cloned();
        plain.push(data.map_or(s.mesh, |(v, i)| reg.add(v, i)));
        wire.push(wire_mesh(reg, s.mesh).unwrap_or(Mesh::CUBE));
        normals.push(
            normal_mesh(reg, s.mesh, radius * NORMAL_LEN, radius * NORMAL_WIDTH)
                .unwrap_or(Mesh::CUBE),
        );
    }
    let grid = grid_mesh(reg);
    Prepared {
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
        .resource_mut::<crate::render::d3::ShaderRegistry>()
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
    v.selected = Some(path);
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
        cast_shadows: false,
        outline_occlude: true,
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
        for (i, s) in p.slots.iter().enumerate() {
            let model = animator.map_or(Mat4::IDENTITY, |a| a.delta(s.bone));
            let base = s.material.color;
            let mesh = if v.textured { s.mesh } else { p.plain[i] };
            let color = if v.colors { base } else { component_color(i) };
            items.push(item(mesh, model, color, Shader::LIT, DepthLayer::Normal));
            if v.wireframe {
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
            PANEL,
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
    let list = rows(v);
    let selected = v.selected.clone();
    let panel = Rect::new(0.0, 0.0, PANEL_W, ui.height).with_z(Z);
    ui.block_pointer(panel);
    ui.fill(panel, PANEL);

    let mut picked: Option<Row> = None;
    if let Ok(v) = world.resource_mut::<ModelViewer>() {
        let search = Rect::new(PAD, PAD, PANEL_W - PAD * 2.0, SEARCH_H).with_z(Z + 0.1);
        ui.add(
            TextInput::new(search, "model-viewer-search", &mut v.search)
                .placeholder("buscar modelo"),
        );
        let body = Rect::new(
            PAD,
            PAD * 2.0 + SEARCH_H,
            PANEL_W - PAD * 2.0,
            ui.height - SEARCH_H - PAD * 3.0,
        )
        .with_z(Z + 0.1);
        let mut content = v.scroll;
        ui.add(ScrollView::new(
            body,
            "model-viewer-list",
            &mut content,
            |ui, (ox, oy)| {
                let mut y = oy;
                for (i, row) in list.into_iter().enumerate() {
                    let r = Rect::new(ox, y, body.w, ROW_H).with_z(Z + 0.2);
                    let resp = ui.interact_id(r, ("model-row", i));
                    let (depth, name, is_file) = match &row {
                        Row::Folder { name, depth, .. } => (*depth, name.as_str(), false),
                        Row::File { name, depth, .. } => (*depth, name.as_str(), true),
                    };
                    let current =
                        matches!(&row, Row::File { path, .. } if Some(path) == selected.as_ref());
                    if current {
                        ui.fill(r, ROW_PICKED);
                    } else if resp.hovered {
                        ui.fill(r, ROW_HOVER);
                    }
                    let x = ox + 6.0 + depth as f32 * INDENT;
                    let icon = Rect::new(x, y + (ROW_H - ICON) * 0.5, ICON, ICON).with_z(Z + 0.3);
                    match &row {
                        Row::Folder { open, .. } => {
                            ui.fill(icon, FOLDER);
                            if !open {
                                ui.fill(icon.with_padding(-2.0).inner().with_z(Z + 0.31), PANEL);
                            }
                        }
                        Row::File { .. } => ui.fill(icon.with_padding(-2.0).inner(), FILE),
                    }
                    let color = if is_file { LABEL } else { FOLDER };
                    ui.label(
                        x + ICON + 8.0,
                        y + (ROW_H - TEXT) * 0.5,
                        name,
                        color,
                        TEXT,
                        Z + 0.3,
                    );
                    if resp.clicked() {
                        picked = Some(row);
                    }
                    y += ROW_H;
                }
                (ox + body.w, y)
            },
        ));
        v.scroll = content;
    }

    let view = Rect::new(PANEL_W, BAR_H, ui.width - PANEL_W, ui.height - BAR_H);
    let bar = Rect::new(PANEL_W, 0.0, ui.width - PANEL_W, BAR_H).with_z(Z);
    ui.block_pointer(bar);
    ui.fill(bar, PANEL.with_alpha(0.85));
    let mut close = false;
    if let Ok(v) = world.resource_mut::<ModelViewer>() {
        let mut x = PANEL_W + PAD;
        let y = (BAR_H - 24.0) * 0.5;
        let has_bones = v.animator.is_some();
        for (value, label) in [
            (&mut v.colors, "cores"),
            (&mut v.textured, "textura"),
            (&mut v.wireframe, "wireframe"),
            (&mut v.normals, "normais"),
            (&mut v.bones, "ossos"),
            (&mut v.animate, "animar"),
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
            }
        }
        let r = Rect::new(ui.width - PAD - 90.0, y - 2.0, 90.0, 28.0).with_z(Z + 0.1);
        close = button(ui, r, "fechar", true, "model-viewer-close");
        let reset = Rect::new(r.x - PAD - RESET_W, y - 2.0, RESET_W, 28.0).with_z(Z + 0.1);
        if button(ui, reset, "resetar câmera", true, "model-viewer-reset") {
            v.reset_camera();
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
            let text = format!("{t} triângulos");
            let w = ui.text_width(TEXT, &text);
            ui.label(
                view.x + view.w - w - PAD,
                view.y + view.h - TEXT - PAD,
                &text,
                MUTED,
                TEXT,
                Z,
            );
        }
        if v.selected.is_none() {
            let hint = "escolha um modelo na lista";
            let w = ui.text_width(TEXT, hint);
            ui.label(
                view.x + (view.w - w) * 0.5,
                view.y + view.h * 0.5,
                hint,
                MUTED,
                TEXT,
                Z,
            );
        }
    }
    if close {
        if let Ok(v) = world.resource_mut::<ModelViewer>() {
            v.open = false;
        }
        return true;
    }
    match picked {
        Some(Row::Folder { path, open, .. }) => {
            if let Ok(v) = world.resource_mut::<ModelViewer>() {
                if open {
                    v.closed.insert(path);
                } else {
                    v.closed.remove(&path);
                }
            }
        }
        Some(Row::File { path, .. }) => select(world, path),
        None => orbit(world, ui, view),
    }
    true
}

#[cfg(test)]
mod shader_tests {
    use super::*;
    use crate::render::d3::ShaderRegistry;
    use wgpu::naga;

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

#[cfg(test)]
mod fold_tests {
    use super::*;

    #[test]
    fn folders_list_before_files_and_only_the_first_level_starts_open() {
        let mut v = ModelViewer::new("assets");
        let mut files = vec![
            "assets/station/gate.glb".to_string(),
            "assets/station/props/b.glb".to_string(),
            "assets/items/a.glb".to_string(),
        ];
        files.sort_by_key(|f| tree_key(f));
        assert_eq!(files[1], "assets/station/props/b.glb");
        v.files = files;
        let nested = v.nested_folders();
        assert_eq!(nested, vec!["station/props".to_string()]);
    }
}
