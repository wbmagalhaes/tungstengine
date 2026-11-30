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
const CLAY: Color = Color::rgb(190, 190, 196);
const WIRE: Color = Color::rgb(12, 12, 16);
const NORMAL: Color = Color::rgb(90, 160, 255);
const BONE: Color = Color::rgb(255, 170, 60);
const ORBIT_SPEED: f32 = 0.008;
const ZOOM_STEP: f32 = 0.1;
const PITCH_LIMIT: f32 = 1.5;
const WIRE_WIDTH: f32 = 0.0025;
const NORMAL_LEN: f32 = 0.05;
const NORMAL_WIDTH: f32 = 0.0015;
const BONE_WIDTH: f32 = 0.006;
const JOINT_SIZE: f32 = 0.02;
const FIT_DISTANCE: f32 = 2.6;
const GRID_CELLS: i32 = 20;
const GRID_LINE: f32 = 0.004;
const GRID: Color = Color::rgb(58, 60, 68);
const GRID_AXIS: Color = Color::rgb(96, 100, 112);
const WIRE_LIFT: f32 = 1.5;
const LIGHT_FROM: Vec3 = Vec3::new(0.45, 0.7, 1.0);
const AMBIENT: Color = Color::rgb(70, 74, 86);

#[derive(Default)]
struct Prepared {
    slots: Vec<RenderSlot>,
    plain: Vec<Mesh>,
    wire: Vec<Mesh>,
    normals: Vec<Mesh>,
    grid: Option<(Mesh, Mesh)>,
    center: Vec3,
    radius: f32,
    skeleton: Option<Arc<Skeleton>>,
}

#[derive(Resource)]
pub struct ModelViewer {
    pub open: bool,
    root: String,
    files: Vec<String>,
    search: String,
    scroll: (f32, f32),
    closed: BTreeSet<String>,
    selected: Option<String>,
    yaw: f32,
    pitch: f32,
    distance: f32,
    target: Vec3,
    pub textured: bool,
    pub wireframe: bool,
    pub normals: bool,
    pub bones: bool,
    pub animate: bool,
    clip: usize,
    animator: Option<Animator>,
    cache: HashMap<String, Prepared>,
    last_cursor: Option<(f32, f32)>,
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
            selected: None,
            yaw: 0.6,
            pitch: -0.25,
            distance: 3.0,
            target: Vec3::ZERO,
            textured: true,
            wireframe: false,
            normals: false,
            bones: false,
            animate: true,
            clip: 0,
            animator: None,
            cache: HashMap::new(),
            last_cursor: None,
        };
        viewer.rescan();
        viewer
    }

    pub fn rescan(&mut self) {
        let mut files = Vec::new();
        collect(Path::new(&self.root), &mut files);
        files.sort();
        self.files = files;
    }

    fn relative<'a>(&self, path: &'a str) -> &'a str {
        path.strip_prefix(&self.root)
            .map(|p| p.trim_start_matches('/'))
            .unwrap_or(path)
    }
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

fn wire_mesh(reg: &mut MeshRegistry, mesh: Mesh, width: f32) -> Option<Mesh> {
    let (src, idx) = reg.data().get(mesh.index())?.clone();
    let mut edges: BTreeSet<(u32, u32)> = BTreeSet::new();
    let key = |p: [f32; 3]| p.map(|v| (v * 1e4).round() as i64);
    let mut weld: HashMap<[i64; 3], u32> = HashMap::new();
    let id: Vec<u32> = src
        .iter()
        .enumerate()
        .map(|(i, v)| *weld.entry(key(v.position)).or_insert(i as u32))
        .collect();
    let mut normals = vec![Vec3::ZERO; src.len()];
    for tri in idx.chunks_exact(3) {
        let p = [tri[0], tri[1], tri[2]].map(|i| Vec3::from_array(src[i as usize].position));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            let (a, b) = (id[a as usize], id[b as usize]);
            normals[a as usize] += n;
            edges.insert((a.min(b), a.max(b)));
        }
    }
    let lift = |i: u32| {
        Vec3::from_array(src[i as usize].position) + normals[i as usize].normalize_or_zero() * width * WIRE_LIFT
    };
    let (mut verts, mut indices) = (Vec::new(), Vec::new());
    for (a, b) in edges {
        segment(&mut verts, &mut indices, lift(a), lift(b), width);
    }
    (!verts.is_empty()).then(|| reg.add(verts, indices))
}

fn normal_mesh(reg: &mut MeshRegistry, mesh: Mesh, len: f32, width: f32) -> Option<Mesh> {
    let (src, idx) = reg.data().get(mesh.index())?.clone();
    let (mut verts, mut indices) = (Vec::new(), Vec::new());
    for tri in idx.chunks_exact(3) {
        let p = [tri[0], tri[1], tri[2]].map(|i| Vec3::from_array(src[i as usize].position));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        let c = (p[0] + p[1] + p[2]) / 3.0;
        segment(&mut verts, &mut indices, c, c + n * len, width);
    }
    (!verts.is_empty()).then(|| reg.add(verts, indices))
}

fn grid_meshes(reg: &mut MeshRegistry, radius: f32) -> Option<(Mesh, Mesh)> {
    let cell = 10f32.powf((radius * 0.5).log10().floor());
    let half = cell * GRID_CELLS as f32;
    let width = radius * GRID_LINE;
    let (mut lines, mut lines_idx) = (Vec::new(), Vec::new());
    let (mut axes, mut axes_idx) = (Vec::new(), Vec::new());
    for k in -GRID_CELLS..=GRID_CELLS {
        let at = k as f32 * cell;
        let (verts, idx) = if k == 0 { (&mut axes, &mut axes_idx) } else { (&mut lines, &mut lines_idx) };
        segment(verts, idx, Vec3::new(at, 0.0, -half), Vec3::new(at, 0.0, half), width);
        segment(verts, idx, Vec3::new(-half, 0.0, at), Vec3::new(half, 0.0, at), width);
    }
    Some((reg.add(lines, lines_idx), reg.add(axes, axes_idx)))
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
    for s in &slots {
        let data = reg.data().get(s.mesh.index()).cloned();
        plain.push(data.map_or(s.mesh, |(v, i)| reg.add(v, i)));
        wire.push(wire_mesh(reg, s.mesh, radius * WIRE_WIDTH).unwrap_or(Mesh::CUBE));
        normals.push(
            normal_mesh(reg, s.mesh, radius * NORMAL_LEN, radius * NORMAL_WIDTH)
                .unwrap_or(Mesh::CUBE),
        );
    }
    let grid = grid_meshes(reg, radius);
    Prepared {
        slots,
        plain,
        wire,
        normals,
        grid,
        center,
        radius,
        skeleton: reg.skeleton(path),
    }
}

pub fn select(world: &mut World, path: String) {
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
    v.target = center;
    v.distance = radius * FIT_DISTANCE;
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
        if let Some((lines, axes)) = p.grid {
            items.push(item(lines, Mat4::IDENTITY, GRID, Shader::UNLIT, DepthLayer::Normal));
            items.push(item(axes, Mat4::IDENTITY, GRID_AXIS, Shader::UNLIT, DepthLayer::Normal));
        }
        let animator = v.animator.as_ref().filter(|_| v.animate);
        for (i, s) in p.slots.iter().enumerate() {
            let model = animator.map_or(Mat4::IDENTITY, |a| a.delta(s.bone));
            let base = s.material.color;
            let (mesh, color) = if v.textured {
                (s.mesh, Color::WHITE)
            } else if base == Color::WHITE {
                (p.plain[i], CLAY)
            } else {
                (p.plain[i], base)
            };
            items.push(item(mesh, model, color, Shader::LIT, DepthLayer::Normal));
            if v.wireframe {
                items.push(item(
                    p.wire[i],
                    model,
                    WIRE,
                    Shader::UNLIT,
                    DepthLayer::Front,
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
            for (i, j) in sk.joints.iter().enumerate() {
                let at = worlds[i].transform_point3(Vec3::ZERO);
                let joint = Mat4::from_scale_rotation_translation(
                    Vec3::splat(p.radius * JOINT_SIZE),
                    Quat::IDENTITY,
                    at,
                );
                items.push(item(
                    Mesh::CUBE,
                    joint,
                    BONE,
                    Shader::UNLIT,
                    DepthLayer::Overlay,
                ));
                if let Some(parent) = j.parent {
                    let from = worlds[parent].transform_point3(Vec3::ZERO);
                    let len = from.distance(at);
                    if len > 1e-5 {
                        let mid = (from + at) * 0.5;
                        let rot = Quat::from_rotation_arc(Vec3::Y, (at - from) / len);
                        let w = p.radius * BONE_WIDTH;
                        let bone =
                            Mat4::from_scale_rotation_translation(Vec3::new(w, len, w), rot, mid);
                        items.push(item(
                            Mesh::CUBE,
                            bone,
                            BONE,
                            Shader::UNLIT,
                            DepthLayer::Overlay,
                        ));
                    }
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
