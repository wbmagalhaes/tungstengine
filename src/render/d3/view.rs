use crate::render::d3::DepthLayer;
use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};

use crate::animation::{Clip, Joint, JointAnim, Skeleton};
use crate::color::Color;
use crate::ecs::Baked;
use crate::ecs::prelude::*;

use crate::texture::Texture2D;

use super::components::{Camera, Faces, Material, Mesh, RenderSlot, Shader};
use super::model_override::{ModelOverride, pivot_of, sidecar_path, transform_vertices};

const MAX_HIERARCHY_DEPTH: usize = 1024;
const CELL_REACH: u8 = 8;
const NO_PARENT: u32 = u32::MAX;

fn local_matrix(world: &World, e: Entity) -> Mat4 {
    world
        .get::<Transform>(e)
        .map(|t| t.matrix())
        .unwrap_or(Mat4::IDENTITY)
}

fn mix(e: Entity, extra: u64) -> u64 {
    let mut x =
        (((e.generation as u64) << 32) | e.id as u64) ^ extra.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Stamp([[u64; 2]; 5]);

impl Stamp {
    fn add(&mut self, column: usize, e: Entity, value: u64) {
        let [n, s] = &mut self.0[column];
        *n += 1;
        *s = s.wrapping_add(mix(e, value));
    }
}

#[derive(Default)]
struct Marks {
    seen: Vec<u32>,
    epoch: u32,
}

impl Marks {
    fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.seen.fill(0);
            self.epoch = 1;
        }
    }

    fn set(&mut self, id: u32) {
        let i = id as usize;
        if i >= self.seen.len() {
            self.seen.resize(i + 1, 0);
        }
        self.seen[i] = self.epoch;
    }

    fn has(&self, id: u32) -> bool {
        self.seen.get(id as usize) == Some(&self.epoch)
    }
}

#[derive(Default)]
struct Survey {
    tree: Stamp,
    leaves: Stamp,
    linked: Marks,
    leaf: Marks,
}

impl Survey {
    fn read(&mut self, world: &World) {
        self.tree = Stamp::default();
        self.leaves = Stamp::default();
        self.linked.begin();
        self.leaf.begin();
        for (e, p) in world.query::<(&Parent,)>() {
            self.linked.set(e.id);
            self.linked.set(p.0.id);
            self.tree.add(1, e, mix(p.0, 1));
        }
        for (e, _) in world.query::<(&Transform,)>() {
            if self.linked.has(e.id) {
                self.tree.add(0, e, 0);
            } else {
                self.leaf.set(e.id);
                self.leaves.add(0, e, 0);
            }
        }
        self.column::<Static>(world, 2, |_| 0);
        self.column::<Baked>(world, 3, |_| 0);
        self.column::<Cell>(world, 4, |c| c.0 as u64 + 1);
    }

    fn column<T: Component>(&mut self, world: &World, column: usize, value: impl Fn(&T) -> u64) {
        for (e, v) in world.query::<(&T,)>() {
            let stamp = if self.leaf.has(e.id) {
                &mut self.leaves
            } else {
                &mut self.tree
            };
            stamp.add(column, e, value(v));
        }
    }
}

#[derive(Clone, Copy)]
struct Node {
    e: Entity,
    parent: u32,
    frozen: bool,
    bake: bool,
}

#[derive(Resource, Default)]
pub struct TransformTree {
    stamp: Option<Stamp>,
    leaf_stamp: Option<Stamp>,
    survey: Survey,
    nodes: Vec<Node>,
    leaves: Vec<Entity>,
    loose: Vec<Node>,
    globals: Vec<Mat4>,
    cells: Vec<Option<(u32, u32)>>,
    generation: u64,
}

impl TransformTree {
    pub fn resolved(&self, e: Entity) -> Option<Option<u32>> {
        match self.cells.get(e.id as usize).copied().flatten() {
            Some((generation, cell)) if generation == e.generation => {
                Some((cell != u32::MAX).then_some(cell))
            }
            _ => None,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn invalidate(&mut self) {
        self.stamp = None;
        self.leaf_stamp = None;
    }

    fn placed_cells(&self) -> impl Iterator<Item = (Entity, u32)> + '_ {
        self.cells
            .iter()
            .enumerate()
            .filter_map(|(id, slot)| match *slot {
                Some((generation, cell)) if cell != u32::MAX => Some((
                    Entity {
                        id: id as u32,
                        generation,
                    },
                    cell,
                )),
                _ => None,
            })
    }

    fn set_cell(&mut self, e: Entity, cell: u32) {
        let i = e.id as usize;
        if i >= self.cells.len() {
            self.cells.resize(i + 1, None);
        }
        self.cells[i] = Some((e.generation, cell));
    }

    fn sync(&mut self, world: &World) {
        self.survey.read(world);
        let rebuilt = self.stamp != Some(self.survey.tree);
        if rebuilt {
            self.rebuild(world);
        }
        if rebuilt || self.leaf_stamp != Some(self.survey.leaves) {
            self.refresh_leaves(world, rebuilt);
        }
    }

    fn rebuild(&mut self, world: &World) {
        let mut kids: crate::ecs::FastMap<Entity, Vec<Entity>> = crate::ecs::FastMap::default();
        let mut roots = Vec::new();
        let mut top = 0;
        for (e, _) in world.query::<(&Transform,)>() {
            if self.survey.leaf.has(e.id) {
                continue;
            }
            top = top.max(e.id as usize + 1);
            match world.get::<Parent>(e).map(|p| p.0) {
                Some(p) if world.has::<Transform>(p) => kids.entry(p).or_default().push(e),
                _ => roots.push(e),
            }
        }
        let mut order: Vec<(Node, usize, Option<CellHop>)> = Vec::new();
        let mut stack: Vec<(Entity, u32, usize)> =
            roots.iter().rev().map(|&e| (e, NO_PARENT, 0)).collect();
        while let Some((e, parent, depth)) = stack.pop() {
            let cell = match world.get::<Cell>(e) {
                Some(c) => Some((c.0, 0)),
                None if parent == NO_PARENT => walk_cell(world, e),
                None => order[parent as usize]
                    .2
                    .filter(|&(_, d)| d + 1 < CELL_REACH)
                    .map(|(c, d)| (c, d + 1)),
            };
            let is_static = world.has::<Static>(e);
            let frozen = is_static && world.has::<Baked>(e) && world.has::<GlobalTransform>(e);
            let index = order.len() as u32;
            order.push((
                Node {
                    e,
                    parent,
                    frozen,
                    bake: is_static && !frozen,
                },
                depth,
                cell,
            ));
            if depth >= MAX_HIERARCHY_DEPTH {
                continue;
            }
            if let Some(list) = kids.get(&e) {
                stack.extend(list.iter().rev().map(|&c| (c, index, depth + 1)));
            }
        }
        self.cells.clear();
        self.cells.resize(top, None);
        let mut needed: Vec<bool> = order.iter().map(|(n, ..)| !n.frozen).collect();
        for i in (0..order.len()).rev() {
            let (node, _, cell) = order[i];
            self.cells[node.e.id as usize] =
                Some((node.e.generation, cell.map_or(u32::MAX, |(c, _)| c)));
            if needed[i] && node.parent != NO_PARENT {
                needed[node.parent as usize] = true;
            }
        }
        let mut remap = vec![NO_PARENT; order.len()];
        self.nodes.clear();
        for (i, (node, ..)) in order.into_iter().enumerate() {
            if !needed[i] {
                continue;
            }
            remap[i] = self.nodes.len() as u32;
            let parent = match node.parent {
                NO_PARENT => NO_PARENT,
                p => remap[p as usize],
            };
            self.nodes.push(Node { parent, ..node });
        }
        self.stamp = Some(self.survey.tree);
        self.generation += 1;
    }

    fn refresh_leaves(&mut self, world: &World, cleared: bool) {
        if !cleared {
            for i in 0..self.leaves.len() {
                let e = self.leaves[i];
                if self.resolved(e).is_some() {
                    self.cells[e.id as usize] = None;
                }
            }
        }
        self.leaves.clear();
        self.loose.clear();
        for (e, _) in world.query::<(&Transform,)>() {
            if !self.survey.leaf.has(e.id) {
                continue;
            }
            self.leaves.push(e);
            let cell = world.get::<Cell>(e).map_or(u32::MAX, |c| c.0);
            self.set_cell(e, cell);
            let is_static = world.has::<Static>(e);
            if !(is_static && world.has::<Baked>(e) && world.has::<GlobalTransform>(e)) {
                self.loose.push(Node {
                    e,
                    parent: NO_PARENT,
                    frozen: false,
                    bake: is_static,
                });
            }
        }
        self.leaf_stamp = Some(self.survey.leaves);
        self.generation += 1;
    }

    fn place(&mut self, world: &mut World) -> bool {
        let mut baked = false;
        self.globals.clear();
        for node in &self.nodes {
            let parent = match node.parent {
                NO_PARENT => Mat4::IDENTITY,
                p => self.globals[p as usize],
            };
            let stored = if node.frozen {
                world.get::<GlobalTransform>(node.e).map(|g| g.0)
            } else {
                None
            };
            let m = match stored {
                Some(m) => m,
                None => {
                    let m = parent * local_matrix(world, node.e);
                    write_global(world, node, m);
                    baked |= node.bake;
                    m
                }
            };
            self.globals.push(m);
        }
        for node in &self.loose {
            write_global(world, node, local_matrix(world, node.e));
        }
        baked
    }
}

fn write_global(world: &mut World, node: &Node, m: Mat4) {
    match world.get_mut::<GlobalTransform>(node.e) {
        Some(g) => g.0 = m,
        None => world.insert(node.e, GlobalTransform(m)),
    }
    if node.bake {
        world.insert(node.e, Baked);
    }
}

pub fn propagate_transforms(world: &mut World) {
    let mut tree = world.remove_resource::<TransformTree>().unwrap_or_default();
    tree.sync(world);
    if tree.place(world) {
        tree.stamp = None;
    }
    world.insert_resource(tree);
}

#[derive(Resource, Default)]
struct SleepWatch(Option<(u64, Option<CellSet>)>);

pub fn update_sleeping(world: &mut World) {
    let visible = world.resource::<VisibleCells>().ok().and_then(|v| v.0);
    let Ok(tree) = world.resource::<TransformTree>() else {
        return;
    };
    let seen = Some((tree.generation, visible));
    if world.resource::<SleepWatch>().is_ok_and(|w| w.0 == seen) {
        return;
    }
    let asleep = |e: Entity| {
        visible.is_some_and(|set| tree.resolved(e).flatten().is_some_and(|c| !set.contains(c)))
    };
    let wake: Vec<Entity> = world
        .query::<(&Sleeping,)>()
        .map(|(e, _)| e)
        .filter(|&e| !asleep(e))
        .collect();
    let sleep: Vec<Entity> = match visible {
        Some(set) => tree
            .placed_cells()
            .filter(|&(e, cell)| !set.contains(cell) && !world.has::<Sleeping>(e))
            .map(|(e, _)| e)
            .filter(|&e| world.is_alive(e))
            .collect(),
        None => Vec::new(),
    };
    for e in wake {
        world.remove::<Sleeping>(e);
    }
    for e in sleep {
        world.insert(e, Sleeping);
    }
    world.insert_resource(SleepWatch(seen));
}

#[derive(Resource, Default, Clone, Copy)]
pub struct CursorRay {
    pub origin: Vec3,
    pub dir: Vec3,
}

#[derive(Resource, Clone, Copy)]
pub struct Lighting {
    pub sun_dir: Vec3,
    pub sun_color: Color,
    pub sun_intensity: f32,
    pub ambient: Color,
    pub sky: Color,
    pub shininess: f32,
    pub specular: f32,
    pub fresnel: f32,
    pub background: Color,
    pub shadow_focus: Option<Vec3>,
}

impl Default for Lighting {
    fn default() -> Self {
        Lighting {
            sun_dir: Vec3::new(0.35, 1.0, 0.45),
            sun_color: Color::rgb(255, 244, 224),
            sun_intensity: 0.9,
            ambient: Color::rgb(34, 38, 52),
            sky: Color::rgb(128, 140, 168),
            shininess: 28.0,
            specular: 0.7,
            fresnel: 0.18,
            background: Color::rgb(33, 36, 46),
            shadow_focus: None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct RenderItem {
    pub mesh: Mesh,
    pub model: Mat4,
    pub color: Color,
    pub shader: Shader,
    pub faces: Faces,
    pub metallic: f32,
    pub roughness: f32,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub params: [f32; 16],
    pub layer: DepthLayer,
    pub blend: crate::render::d3::Blend,
    pub emissive: [f32; 3],
    pub cast_shadows: bool,
    pub outline_occlude: bool,
    pub cell: u32,
    pub visible: bool,
}

pub struct CameraView {
    pub world: Mat4,
    pub fov: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for CameraView {
    fn default() -> Self {
        let c = Camera::default();
        CameraView {
            world: Mat4::IDENTITY,
            fov: c.fov,
            near: c.near,
            far: c.far,
        }
    }
}

#[derive(Resource, Default, Clone, Copy)]
pub struct RenderStats {
    pub draw_calls: u32,
    pub instances: u32,
    pub triangles: u32,
    pub vram_bytes: u64,
}

pub const MAX_OUTLINE_STYLES: usize = 8;

#[derive(Clone, Copy, PartialEq)]
pub struct OutlineStyle {
    pub color: [f32; 4],
    pub width: f32,
    pub look: super::OutlineLook,
}

#[derive(Default)]
pub struct Scene {
    pub camera: CameraView,
    pub items: Vec<RenderItem>,
    pub outlines: Vec<RenderItem>,
    pub outline_ids: Vec<u8>,
    pub outline_styles: Vec<OutlineStyle>,
    pub lighting: Lighting,
    pub time: f32,
    pub post: std::sync::Arc<[super::post::PostPass]>,
    pub bloom: Option<super::Bloom>,
    pub cell_params: CellParams,
    pub mirrors: Vec<super::mirror::MirrorView>,
    pub joints: Vec<[f32; 4]>,
}

pub const JOINT_ROWS: usize = 1024;

type RawSkin = (Vec<[u16; 4]>, Vec<[f32; 4]>);

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkinVertex {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

pub fn push_joint_palette(
    rows: &mut Vec<[f32; 4]>,
    joints: impl ExactSizeIterator<Item = Mat4>,
) -> Option<u32> {
    let base = rows.len() / 3;
    if rows.len() + joints.len() * 3 > JOINT_ROWS || base >= u16::MAX as usize {
        return None;
    }
    for m in joints {
        let t = m.transpose();
        rows.extend([
            t.x_axis.to_array(),
            t.y_axis.to_array(),
            t.z_axis.to_array(),
        ]);
    }
    Some(((base + 1) as u32) << 16)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub uv: [f32; 2],
}

impl Vertex {
    fn new(position: [f32; 3], normal: [f32; 3]) -> Self {
        Vertex {
            position,
            normal,
            color: [1.0, 1.0, 1.0, 1.0],
            uv: [0.0, 0.0],
        }
    }
}

fn quad(v: &mut Vec<Vertex>, i: &mut Vec<u32>, corners: [[f32; 3]; 4], normal: [f32; 3]) {
    let base = v.len() as u32;
    for &position in &corners {
        v.push(Vertex::new(position, normal));
    }
    i.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn tri(v: &mut Vec<Vertex>, i: &mut Vec<u32>, a: Vec3, b: Vec3, c: Vec3) {
    let normal = (b - a).cross(c - a).normalize().to_array();
    let base = v.len() as u32;
    for p in [a, b, c] {
        v.push(Vertex::new(p.to_array(), normal));
    }
    i.extend_from_slice(&[base, base + 1, base + 2]);
}

fn cube() -> (Vec<Vertex>, Vec<u32>) {
    let mut v = Vec::new();
    let mut i = Vec::new();
    let s = 0.5;
    quad(
        &mut v,
        &mut i,
        [[s, -s, -s], [s, s, -s], [s, s, s], [s, -s, s]],
        [1.0, 0.0, 0.0],
    );
    quad(
        &mut v,
        &mut i,
        [[-s, -s, s], [-s, s, s], [-s, s, -s], [-s, -s, -s]],
        [-1.0, 0.0, 0.0],
    );
    quad(
        &mut v,
        &mut i,
        [[-s, s, -s], [-s, s, s], [s, s, s], [s, s, -s]],
        [0.0, 1.0, 0.0],
    );
    quad(
        &mut v,
        &mut i,
        [[-s, -s, s], [-s, -s, -s], [s, -s, -s], [s, -s, s]],
        [0.0, -1.0, 0.0],
    );
    quad(
        &mut v,
        &mut i,
        [[s, -s, s], [s, s, s], [-s, s, s], [-s, -s, s]],
        [0.0, 0.0, 1.0],
    );
    quad(
        &mut v,
        &mut i,
        [[-s, -s, -s], [-s, s, -s], [s, s, -s], [s, -s, -s]],
        [0.0, 0.0, -1.0],
    );
    (v, i)
}

pub fn tiled_box(half: Vec3, tile: Vec3, anchor: Vec3) -> (Vec<Vertex>, Vec<u32>) {
    let (faces, _) = cube();
    let size = half * 2.0;
    let tile = tile.max(Vec3::splat(f32::EPSILON));
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    for face in faces.chunks(4) {
        let corner = |k: usize| Vec3::from_array(face[k].position) * size;
        let origin = corner(0);
        let across = corner(3) - origin;
        let up = corner(1) - origin;
        let cells = |edge: Vec3| {
            (edge.abs().dot(Vec3::ONE) / edge.abs().normalize_or_zero().dot(tile))
                .ceil()
                .max(1.0) as usize
        };
        let (na, nb) = (cells(across), cells(up));
        let at = |a: usize, b: usize| {
            origin + across * (a as f32 / na as f32) + up * (b as f32 / nb as f32)
        };
        let normal = face[0].normal;
        for a in 0..na {
            for b in 0..nb {
                let corners = [at(a, b), at(a, b + 1), at(a + 1, b + 1), at(a + 1, b)];
                let base = verts.len();
                quad(
                    &mut verts,
                    &mut indices,
                    corners.map(|c| c.to_array()),
                    normal,
                );
                for vert in &mut verts[base..] {
                    let uv = (Vec3::from_array(vert.position) + anchor) / tile;
                    vert.uv = if normal[0].abs() > 0.5 {
                        [uv.z, -uv.y]
                    } else if normal[1].abs() > 0.5 {
                        [uv.x, uv.z]
                    } else {
                        [uv.x, -uv.y]
                    };
                }
            }
        }
    }
    (verts, indices)
}

fn pyramid() -> (Vec<Vertex>, Vec<u32>) {
    let mut v = Vec::new();
    let mut i = Vec::new();
    let s = 0.5;
    let apex = Vec3::new(0.0, 0.5, 0.0);
    let b0 = Vec3::new(-s, -0.5, -s);
    let b1 = Vec3::new(s, -0.5, -s);
    let b2 = Vec3::new(s, -0.5, s);
    let b3 = Vec3::new(-s, -0.5, s);
    quad(
        &mut v,
        &mut i,
        [b0.to_array(), b1.to_array(), b2.to_array(), b3.to_array()],
        [0.0, -1.0, 0.0],
    );
    tri(&mut v, &mut i, b0, apex, b1);
    tri(&mut v, &mut i, b1, apex, b2);
    tri(&mut v, &mut i, b2, apex, b3);
    tri(&mut v, &mut i, b3, apex, b0);
    (v, i)
}

fn midpoint(a: u32, b: u32, pos: &mut Vec<Vec3>, cache: &mut HashMap<(u32, u32), u32>) -> u32 {
    let key = if a < b { (a, b) } else { (b, a) };
    if let Some(&m) = cache.get(&key) {
        return m;
    }
    let m = ((pos[a as usize] + pos[b as usize]) * 0.5).normalize();
    let idx = pos.len() as u32;
    pos.push(m);
    cache.insert(key, idx);
    idx
}

fn sphere() -> (Vec<Vertex>, Vec<u32>) {
    let t = (1.0 + 5.0f32.sqrt()) / 2.0;
    let mut pos: Vec<Vec3> = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
    .iter()
    .map(|c| Vec3::from_array(*c).normalize())
    .collect();
    let mut faces: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];

    for _ in 0..2 {
        let mut cache = HashMap::new();
        let mut next = Vec::with_capacity(faces.len() * 4);
        for f in &faces {
            let a = midpoint(f[0], f[1], &mut pos, &mut cache);
            let b = midpoint(f[1], f[2], &mut pos, &mut cache);
            let c = midpoint(f[2], f[0], &mut pos, &mut cache);
            next.push([f[0], a, c]);
            next.push([f[1], b, a]);
            next.push([f[2], c, b]);
            next.push([a, b, c]);
        }
        faces = next;
    }

    let v: Vec<Vertex> = pos
        .iter()
        .map(|p| Vertex::new((*p * 0.5).to_array(), p.to_array()))
        .collect();
    let i: Vec<u32> = faces.iter().flatten().copied().collect();
    (v, i)
}

fn disk() -> (Vec<Vertex>, Vec<u32>) {
    let segments = 32u32;
    let r = 0.5;
    let normal = [0.0, 1.0, 0.0];
    let mut v = vec![Vertex::new([0.0, 0.0, 0.0], normal)];
    for k in 0..=segments {
        let a = k as f32 / segments as f32 * std::f32::consts::TAU;
        v.push(Vertex::new([r * a.cos(), 0.0, r * a.sin()], normal));
    }
    let mut i = Vec::new();
    for k in 1..=segments {
        i.extend_from_slice(&[0, k + 1, k]);
    }
    (v, i)
}

fn cylinder() -> (Vec<Vertex>, Vec<u32>) {
    let segments = 32u32;
    let r = 0.5;
    let h = 0.5;
    let mut v = Vec::new();
    let mut i = Vec::new();

    // top cap (+Y)
    let top_c = v.len() as u32;
    v.push(Vertex::new([0.0, h, 0.0], [0.0, 1.0, 0.0]));
    let top_rim = v.len() as u32;
    for k in 0..=segments {
        let a = k as f32 / segments as f32 * std::f32::consts::TAU;
        v.push(Vertex::new([r * a.cos(), h, r * a.sin()], [0.0, 1.0, 0.0]));
    }
    for k in 0..segments {
        i.extend_from_slice(&[top_c, top_rim + k + 1, top_rim + k]);
    }

    // bottom cap (-Y)
    let bot_c = v.len() as u32;
    v.push(Vertex::new([0.0, -h, 0.0], [0.0, -1.0, 0.0]));
    let bot_rim = v.len() as u32;
    for k in 0..=segments {
        let a = k as f32 / segments as f32 * std::f32::consts::TAU;
        v.push(Vertex::new(
            [r * a.cos(), -h, r * a.sin()],
            [0.0, -1.0, 0.0],
        ));
    }
    for k in 0..segments {
        i.extend_from_slice(&[bot_c, bot_rim + k, bot_rim + k + 1]);
    }

    // side (radial normals)
    let side = v.len() as u32;
    for k in 0..=segments {
        let a = k as f32 / segments as f32 * std::f32::consts::TAU;
        let n = [a.cos(), 0.0, a.sin()];
        v.push(Vertex::new([r * a.cos(), h, r * a.sin()], n));
        v.push(Vertex::new([r * a.cos(), -h, r * a.sin()], n));
    }
    for k in 0..segments {
        let t0 = side + k * 2;
        let b0 = side + k * 2 + 1;
        let t1 = side + (k + 1) * 2;
        let b1 = side + (k + 1) * 2 + 1;
        i.extend_from_slice(&[t0, t1, b0, t1, b1, b0]);
    }
    (v, i)
}

fn capsule() -> (Vec<Vertex>, Vec<u32>) {
    let sectors = 24u32;
    let stacks = 8u32;
    let r = 0.5f32;
    let hc = 0.5f32;

    // rings, top pole -> bottom pole: (y, radius, hemisphere center y)
    let mut rings: Vec<(f32, f32, f32)> = Vec::new();
    for i in 0..=stacks {
        let phi = i as f32 / stacks as f32 * std::f32::consts::FRAC_PI_2;
        rings.push((hc + r * phi.cos(), r * phi.sin(), hc));
    }
    for i in 0..=stacks {
        let phi =
            std::f32::consts::FRAC_PI_2 + i as f32 / stacks as f32 * std::f32::consts::FRAC_PI_2;
        rings.push((-hc + r * phi.cos(), r * phi.sin(), -hc));
    }

    let mut v = Vec::new();
    for &(y, radius, cy) in &rings {
        for j in 0..=sectors {
            let th = j as f32 / sectors as f32 * std::f32::consts::TAU;
            let pos = [radius * th.cos(), y, radius * th.sin()];
            let normal = Vec3::new(pos[0], y - cy, pos[2]).normalize().to_array();
            v.push(Vertex::new(pos, normal));
        }
    }

    let mut i = Vec::new();
    let row_len = sectors + 1;
    for row in 0..(rings.len() as u32 - 1) {
        for j in 0..sectors {
            let a = row * row_len + j;
            let b = a + row_len;
            i.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    (v, i)
}

fn plane() -> (Vec<Vertex>, Vec<u32>) {
    let mut v = Vec::new();
    let mut i = Vec::new();
    let s = 0.5;
    quad(
        &mut v,
        &mut i,
        [[-s, 0.0, -s], [-s, 0.0, s], [s, 0.0, s], [s, 0.0, -s]],
        [0.0, 1.0, 0.0],
    );
    (v, i)
}

pub fn builtin_meshes() -> [(Vec<Vertex>, Vec<u32>); 7] {
    [
        cube(),
        sphere(),
        pyramid(),
        disk(),
        cylinder(),
        capsule(),
        plane(),
    ]
}

pub const BUILTIN_MESH_NAMES: [&str; 7] = [
    "cube", "sphere", "pyramid", "disk", "cylinder", "capsule", "plane",
];

#[derive(Resource, Default)]
pub struct MeshRegistry {
    data: Vec<(Vec<Vertex>, Vec<u32>)>,
    mesh_tex: Vec<Option<usize>>,
    mesh_detail: Vec<Option<usize>>,
    images: Vec<Texture2D>,
    models: HashMap<String, Vec<RenderSlot>>,
    names: HashMap<String, Vec<String>>,
    nodes: HashMap<String, Vec<String>>,
    tags: HashMap<String, Vec<Vec<String>>>,
    skeletons: HashMap<String, Arc<Skeleton>>,
    tex_paths: HashMap<String, usize>,
    dirty: Vec<usize>,
    bounds: Vec<(Vec3, f32)>,
    pristine: HashMap<String, Vec<PristineSlot>>,
    overrides: HashMap<String, (ModelOverride, Option<std::time::SystemTime>)>,
    override_clock: f32,
    merged: HashMap<String, Vec<MergedSlot>>,
    retired: HashMap<String, Vec<Mesh>>,
    keep_apart: Vec<String>,
    skins: HashMap<usize, Vec<SkinVertex>>,
    stamps: HashMap<String, std::time::SystemTime>,
    free: Vec<usize>,
    reused: Vec<usize>,
    added: Option<Vec<Mesh>>,
}

#[derive(Clone)]
struct MergedSlot {
    slot: RenderSlot,
    parts: Vec<usize>,
}

const OPAQUE_ALPHA: f32 = 0.999;

fn merge_key(slot: &RenderSlot, image: Option<usize>) -> Vec<u32> {
    let m = &slot.material;
    let mut key = vec![
        m.shader.0,
        m.faces.index() as u32,
        m.layer.index() as u32,
        m.blend.index() as u32,
        m.metallic.to_bits(),
        m.roughness.to_bits(),
        image.map_or(u32::MAX, |i| i as u32),
        slot.bone.map_or(u32::MAX, |b| b as u32),
    ];
    key.extend(
        m.uv_offset
            .iter()
            .chain(&m.uv_scale)
            .chain(&m.params)
            .chain(&m.emissive)
            .map(|f| f.to_bits()),
    );
    key
}

#[derive(Clone)]
pub struct PristineSlot {
    pub material: Material,
    pub verts: Vec<Vertex>,
    pub image: Option<usize>,
    pub pivot: Vec3,
}

const OVERRIDE_POLL: f32 = 0.5;

fn sphere_of(verts: &[Vertex]) -> (Vec3, f32) {
    if verts.is_empty() {
        return (Vec3::ZERO, 0.0);
    }

    let (lo, hi) = verts.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), v| {
            let p = Vec3::from_array(v.position);
            (lo.min(p), hi.max(p))
        },
    );

    ((lo + hi) * 0.5, (hi - lo).length() * 0.5)
}

#[derive(Resource, Clone, Copy)]
pub struct SizeCull(pub f32);

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell(pub u32);

pub const CELL_VEC4S: usize = 4;
pub const MAX_CELLS: usize = 255;
pub const CELL_ROWS: usize = MAX_CELLS + 1;

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub struct ParamCell(pub u32);

impl ParamCell {
    pub const NONE: ParamCell = ParamCell(u32::MAX);
}

static CELL_VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Resource, Clone)]
pub struct CellParams {
    rows: Arc<Vec<[f32; 4]>>,
    version: u64,
}

impl Default for CellParams {
    fn default() -> Self {
        CellParams {
            rows: Arc::new(Vec::new()),
            version: 0,
        }
    }
}

impl CellParams {
    pub fn row(cell: Option<u32>) -> u32 {
        match cell {
            Some(c) if (c as usize) < MAX_CELLS => c + 1,
            _ => 0,
        }
    }

    pub fn get(&self, cell: u32, i: usize) -> [f32; 4] {
        let row = Self::row(Some(cell)) as usize;
        if row == 0 || i >= CELL_VEC4S {
            return [0.0; 4];
        }
        self.rows
            .get(row * CELL_VEC4S + i)
            .copied()
            .unwrap_or([0.0; 4])
    }

    pub fn set(&mut self, cell: u32, i: usize, value: [f32; 4]) {
        let row = Self::row(Some(cell)) as usize;
        if row == 0 || i >= CELL_VEC4S {
            return;
        }
        let at = row * CELL_VEC4S + i;
        if self.rows.get(at).copied().unwrap_or([0.0; 4]) == value {
            return;
        }
        let rows = Arc::make_mut(&mut self.rows);
        rows.resize(CELL_ROWS * CELL_VEC4S, [0.0; 4]);
        rows[at] = value;
        self.version = CELL_VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn data(&self) -> &[[f32; 4]] {
        &self.rows
    }
}

pub fn param_cell_of(world: &World, e: Entity) -> u32 {
    let cell = world
        .get::<ParamCell>(e)
        .map(|c| c.0)
        .or_else(|| cell_of(world, e).map(|c| c.0));
    CellParams::row(cell)
}

pub fn param_row(world: &World, e: Entity, resolved: Option<u32>) -> u32 {
    CellParams::row(world.get::<ParamCell>(e).map(|c| c.0).or(resolved))
}

#[derive(Resource, Clone, Copy)]
pub struct ViewAspect(pub f32);

impl Default for ViewAspect {
    fn default() -> Self {
        ViewAspect(16.0 / 9.0)
    }
}

const CELL_WORDS: usize = CELL_ROWS.div_ceil(64);

#[derive(Component, Clone, Copy, Default)]
pub struct Sleeping;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CellSet([u64; CELL_WORDS]);

impl CellSet {
    pub const EMPTY: CellSet = CellSet([0; CELL_WORDS]);

    pub fn insert(&mut self, cell: u32) -> bool {
        let Some(word) = self.0.get_mut(cell as usize / 64) else {
            return false;
        };
        let bit = 1u64 << (cell % 64);
        let fresh = *word & bit == 0;
        *word |= bit;
        fresh
    }

    pub fn remove(&mut self, cell: u32) -> bool {
        let Some(word) = self.0.get_mut(cell as usize / 64) else {
            return false;
        };
        let bit = 1u64 << (cell % 64);
        let had = *word & bit != 0;
        *word &= !bit;
        had
    }

    pub fn contains(&self, cell: u32) -> bool {
        self.0
            .get(cell as usize / 64)
            .is_some_and(|w| w & (1u64 << (cell % 64)) != 0)
    }

    pub fn len(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|&w| w == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().enumerate().flat_map(|(i, &w)| {
            (0..64u32)
                .filter(move |b| w & (1u64 << b) != 0)
                .map(move |b| i as u32 * 64 + b)
        })
    }
}

impl std::fmt::Debug for CellSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl FromIterator<u32> for CellSet {
    fn from_iter<I: IntoIterator<Item = u32>>(iter: I) -> Self {
        let mut set = CellSet::EMPTY;
        set.extend(iter);
        set
    }
}

impl Extend<u32> for CellSet {
    fn extend<I: IntoIterator<Item = u32>>(&mut self, iter: I) {
        for cell in iter {
            self.insert(cell);
        }
    }
}

#[derive(Resource, Default, Clone, Copy)]
pub struct VisibleCells(pub Option<CellSet>);

impl VisibleCells {
    pub fn shows(&self, cell: Option<&Cell>) -> bool {
        self.shows_resolved(cell.map(|c| c.0))
    }

    pub fn shows_cell(&self, cell: u32) -> bool {
        self.0.is_none_or(|set| set.contains(cell))
    }

    pub fn shows_resolved(&self, cell: Option<u32>) -> bool {
        cell.is_none_or(|c| self.shows_cell(c))
    }
}

type CellHop = (u32, u8);

fn walk_cell(world: &World, mut e: Entity) -> Option<CellHop> {
    for hops in 0..CELL_REACH {
        if let Some(c) = world.get::<Cell>(e) {
            return Some((c.0, hops));
        }
        e = world.get::<crate::ecs::Parent>(e)?.0;
    }
    None
}

pub fn resolve_cell(world: &World, tree: Option<&TransformTree>, e: Entity) -> Option<u32> {
    match tree.and_then(|t| t.resolved(e)) {
        Some(cell) => cell,
        None => walk_cell(world, e).map(|(c, _)| c),
    }
}

pub fn cell_of(world: &World, e: Entity) -> Option<Cell> {
    resolve_cell(world, world.resource::<TransformTree>().ok(), e).map(Cell)
}

#[derive(Clone, Copy)]
pub struct Awake<'w> {
    world: &'w World,
    visible: Option<CellSet>,
    tree: Option<&'w TransformTree>,
}

impl<'w> Awake<'w> {
    pub fn read(world: &'w World) -> Self {
        Awake {
            world,
            visible: world.resource::<VisibleCells>().ok().and_then(|v| v.0),
            tree: world.resource::<TransformTree>().ok(),
        }
    }

    pub fn everything(&self) -> bool {
        self.visible.is_none()
    }

    pub fn visible(&self) -> Option<CellSet> {
        self.visible
    }

    pub fn cell(&self, cell: u32) -> bool {
        self.visible.is_none_or(|set| set.contains(cell))
    }

    pub fn entity(&self, e: Entity) -> bool {
        let Some(set) = self.visible else {
            return true;
        };
        resolve_cell(self.world, self.tree, e).is_none_or(|c| set.contains(c))
    }
}

pub fn is_awake(world: &World, e: Entity) -> bool {
    Awake::read(world).entity(e)
}

impl SizeCull {
    pub fn keeps(&self, eye: Vec3, center: Vec3, radius: f32) -> bool {
        if self.0 <= 0.0 {
            return radius >= self.0 * eye.distance(center);
        }
        radius >= 0.0 && radius * radius >= self.0 * self.0 * eye.distance_squared(center)
    }
}

pub struct Frustum {
    view: Mat4,
    near: f32,
    far: f32,
    sides: [Vec3; 4],
}

impl Frustum {
    pub fn new(camera: Mat4, fov: f32, near: f32, far: f32, aspect: f32) -> Self {
        let b = fov * 0.5;
        let a = (b.tan() * aspect).atan();
        Frustum {
            view: camera.inverse(),
            near,
            far,
            sides: [
                Vec3::new(a.cos(), 0.0, a.sin()),
                Vec3::new(-a.cos(), 0.0, a.sin()),
                Vec3::new(0.0, b.cos(), b.sin()),
                Vec3::new(0.0, -b.cos(), b.sin()),
            ],
        }
    }

    pub fn sees(&self, center: Vec3, radius: f32) -> bool {
        let p = self.view.transform_point3(center);
        if p.z > -self.near + radius || p.z < -self.far - radius {
            return false;
        }
        self.sides.iter().all(|n| n.dot(p) <= radius)
    }
}

type MergeGroup<'a> = (Option<Vec<u32>>, &'a Vec<String>, Vec<usize>);

impl MeshRegistry {
    pub fn new() -> Self {
        let mut reg = MeshRegistry::default();
        let material = Material::LIT.color(Color::GRAY);
        for (name, (verts, indices)) in BUILTIN_MESH_NAMES.iter().zip(builtin_meshes()) {
            let mesh = reg.push_mesh(verts, indices);
            reg.models.insert(
                name.to_string(),
                vec![RenderSlot {
                    mesh,
                    material,
                    bone: None,
                }],
            );
        }
        reg
    }

    fn push_mesh(&mut self, verts: Vec<Vertex>, indices: Vec<u32>) -> Mesh {
        let bounds = sphere_of(&verts);
        let mesh = match self.free.pop() {
            Some(i) => {
                (self.bounds[i], self.data[i]) = (bounds, (verts, indices));
                self.reused.push(i);
                self.dirty.push(i);
                Mesh(i as u32)
            }
            None => {
                self.bounds.push(bounds);
                self.data.push((verts, indices));
                self.mesh_tex.push(None);
                self.mesh_detail.push(None);
                Mesh(self.data.len() as u32 - 1)
            }
        };
        if let Some(added) = &mut self.added {
            added.push(mesh);
        }
        mesh
    }

    pub fn track_added(&mut self) {
        self.added = Some(Vec::new());
    }

    pub fn take_added(&mut self) -> Vec<Mesh> {
        self.added.take().unwrap_or_default()
    }

    pub fn recycle(&mut self, meshes: &[Mesh]) {
        for i in meshes.iter().map(|mesh| mesh.index()) {
            if i >= self.data.len() || self.free.contains(&i) {
                continue;
            }
            self.data[i] = Default::default();
            self.bounds[i] = (Vec3::ZERO, 0.0);
            (self.mesh_tex[i], self.mesh_detail[i]) = (None, None);
            self.skins.remove(&i);
            self.dirty.push(i);
            self.free.push(i);
        }
    }

    pub fn take_reused(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.reused)
    }

    pub fn keep_apart(mut self, prefix: &str) -> Self {
        self.keep_apart.push(prefix.to_string());
        self
    }

    fn mergeable(&self, name: &str, slot: &RenderSlot) -> bool {
        !self.skins.contains_key(&slot.mesh.index())
            && slot.material.color.a >= OPAQUE_ALPHA
            && !self.keep_apart.iter().any(|p| name.starts_with(p.as_str()))
    }

    fn merge(&mut self, path: &str) {
        let parts = self.models.get(path).cloned().unwrap_or_default();
        let names = self.names.get(path).cloned().unwrap_or_default();
        let tags = self.tags.get(path).cloned().unwrap_or_default();
        let no_tags = Vec::new();
        let mut groups: Vec<MergeGroup> = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let name = names.get(i).map_or("", String::as_str);
            let tag = tags.get(i).unwrap_or(&no_tags);
            let image = self.mesh_tex.get(part.mesh.index()).copied().flatten();
            let key = self.mergeable(name, part).then(|| merge_key(part, image));
            match groups
                .iter_mut()
                .find(|(k, t, _)| key.is_some() && *k == key && *t == tag)
            {
                Some((_, _, members)) => members.push(i),
                None => groups.push((key, tag, vec![i])),
            }
        }
        let previous = self.merged.remove(path).unwrap_or_default();
        let mut merged = Vec::with_capacity(groups.len());
        for (_, _, members) in groups {
            if let [only] = members[..] {
                merged.push(MergedSlot {
                    slot: parts[only],
                    parts: members,
                });
                continue;
            }
            let mut verts = Vec::new();
            let mut indices = Vec::new();
            for &i in &members {
                let tint = parts[i].material.color.to_array();
                let (pv, pi) = &self.data[parts[i].mesh.index()];
                let base = verts.len() as u32;
                verts.extend(pv.iter().map(|v| Vertex {
                    color: std::array::from_fn(|c| v.color[c] * tint[c]),
                    ..*v
                }));
                indices.extend(pi.iter().map(|ix| ix + base));
            }
            let first = parts[members[0]];
            let image = self.mesh_tex[first.mesh.index()];
            let reuse = previous
                .iter()
                .find(|m| m.parts == members && m.parts.len() > 1)
                .map(|m| m.slot.mesh);
            let mesh = match reuse {
                Some(mesh) => {
                    self.replace_mesh(mesh, verts, indices);
                    mesh
                }
                None => self.add(verts, indices),
            };
            self.assign_mesh_texture(mesh, image);
            merged.push(MergedSlot {
                slot: RenderSlot {
                    mesh,
                    material: first.material.color(Color::WHITE),
                    bone: first.bone,
                },
                parts: members,
            });
        }
        let old: Vec<Mesh> = previous.iter().map(|m| m.slot.mesh).collect();
        let new: Vec<Mesh> = merged.iter().map(|m| m.slot.mesh).collect();
        if !previous.is_empty() && old != new {
            self.retired.insert(path.to_string(), old);
        }
        self.merged.insert(path.to_string(), merged);
    }

    fn replace_mesh(&mut self, mesh: Mesh, verts: Vec<Vertex>, indices: Vec<u32>) {
        if let Some(entry) = self.data.get_mut(mesh.index()) {
            self.bounds[mesh.index()] = sphere_of(&verts);
            *entry = (verts, indices);
            self.dirty.push(mesh.index());
        }
    }

    pub fn box_of(&self, mesh: Mesh) -> Option<(Vec3, Vec3)> {
        let (verts, _) = self.data.get(mesh.index())?;
        (!verts.is_empty()).then(|| {
            verts.iter().fold(
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(lo, hi), v| {
                    let p = Vec3::from_array(v.position);
                    (lo.min(p), hi.max(p))
                },
            )
        })
    }

    pub fn bounds(&self, mesh: Mesh) -> Option<(Vec3, f32)> {
        self.bounds.get(mesh.index()).copied()
    }

    pub fn load(&mut self, path: &str) -> Option<()> {
        if self.models.contains_key(path) {
            return Some(());
        }
        let stamp = crate::assets::modified(path);
        let model = load_glb(path)?;
        self.install(path, model, stamp);
        Some(())
    }

    pub fn reload(&mut self, path: &str) -> bool {
        let stamp = crate::assets::modified(path);
        let Some(model) = load_glb(path) else {
            return false;
        };
        self.merged.remove(path);
        self.retired.remove(path);
        self.skeletons.remove(path);
        self.install(path, model, stamp);
        true
    }

    pub fn stamp(&self, path: &str) -> Option<std::time::SystemTime> {
        self.stamps.get(path).copied()
    }

    fn install(&mut self, path: &str, model: LoadedModel, stamp: Option<std::time::SystemTime>) {
        if let Some(stamp) = stamp {
            self.stamps.insert(path.to_string(), stamp);
        }
        let image_base = self.images.len();
        log::debug!(
            "model {path}: {} primitives, {} image(s)",
            model.prims.len(),
            model.images.len()
        );
        for (i, img) in model.images.iter().enumerate() {
            log::debug!(
                "  image {i}: {}x{} ({} KiB)",
                img.width,
                img.height,
                img.rgba.len() / 1024
            );
        }
        self.images.extend(model.images);
        let mut slots = Vec::with_capacity(model.prims.len());
        let mut names = Vec::with_capacity(model.prims.len());
        let mut nodes = Vec::with_capacity(model.prims.len());
        let mut tags = Vec::with_capacity(model.prims.len());
        for prim in model.prims {
            log::debug!(
                "  prim node='{}' material='{}' verts={} tex={:?}",
                prim.node,
                prim.name,
                prim.verts.len(),
                prim.image.map(|i| image_base + i)
            );
            let mesh = self.push_mesh(prim.verts, prim.indices);
            self.dirty.push(mesh.index());
            self.mesh_tex[mesh.index()] = prim.image.map(|i| image_base + i);
            if let Some(skin) = prim.skin {
                self.skins.insert(mesh.index(), skin);
            }
            slots.push(RenderSlot {
                mesh,
                material: prim.material,
                bone: prim.bone,
            });
            names.push(prim.name);
            nodes.push(prim.node);
            tags.push(prim.tags);
        }
        let pristine = slots
            .iter()
            .map(|s| {
                let verts = self.data[s.mesh.index()].0.clone();
                PristineSlot {
                    material: s.material,
                    pivot: pivot_of(&verts),
                    verts,
                    image: self.mesh_tex[s.mesh.index()],
                }
            })
            .collect();
        self.pristine.insert(path.to_string(), pristine);
        self.models.insert(path.to_string(), slots);
        self.names.insert(path.to_string(), names);
        self.nodes.insert(path.to_string(), nodes);
        self.tags.insert(path.to_string(), tags);
        let ov = ModelOverride::load(path).unwrap_or_default();
        let mtime = crate::assets::modified(sidecar_path(path));
        self.apply_override(path, ov);
        if let Some(entry) = self.overrides.get_mut(path) {
            entry.1 = mtime;
        }
        if let Some(skeleton) = model.skeleton {
            log::debug!(
                "  skeleton: {} joints, clips: {}",
                skeleton.joints.len(),
                skeleton
                    .clips
                    .iter()
                    .map(|c| format!("{}({:.2}s)", c.name, c.duration))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            self.skeletons.insert(path.to_string(), Arc::new(skeleton));
        }
    }

    pub fn pristine(&self, path: &str) -> &[PristineSlot] {
        self.pristine.get(path).map_or(&[], Vec::as_slice)
    }

    pub fn model_override(&self, path: &str) -> ModelOverride {
        self.overrides
            .get(path)
            .map(|(ov, _)| ov.clone())
            .unwrap_or_default()
    }

    pub fn assign_mesh_texture(&mut self, mesh: Mesh, image: Option<usize>) {
        if let Some(slot) = self.mesh_tex.get_mut(mesh.index()) {
            *slot = image;
        }
    }

    pub fn part_texture(
        &mut self,
        path: &str,
        slot: usize,
        texture: Option<&str>,
    ) -> Option<usize> {
        match texture {
            Some(t) => self.load_texture(t),
            None => self.pristine(path).get(slot).and_then(|p| p.image),
        }
    }

    pub fn apply_override(&mut self, path: &str, ov: ModelOverride) {
        let Some(pristine) = self.pristine.get(path).cloned() else {
            return;
        };
        let meshes: Vec<Mesh> = self
            .models
            .get(path)
            .map(|slots| slots.iter().map(|s| s.mesh).collect())
            .unwrap_or_default();
        let names = self.names.get(path).cloned().unwrap_or_default();
        let ov = ov.resolve(path, &names);
        for (i, (mesh, base)) in meshes.iter().zip(&pristine).enumerate() {
            let part = ov.part(i).cloned().unwrap_or_default();
            let material = part.material(base.material);
            if let Some(slot) = self.models.get_mut(path).and_then(|s| s.get_mut(i)) {
                slot.material = material;
            }
            let verts = if part.has_transform() {
                transform_vertices(&base.verts, part.matrix(base.pivot))
            } else {
                base.verts.clone()
            };
            self.update_vertices(*mesh, verts);
            let image = self.part_texture(path, i, part.texture.as_deref());
            self.assign_mesh_texture(*mesh, image);
        }
        let mtime = self.overrides.get(path).and_then(|(_, m)| *m);
        self.overrides.insert(path.to_string(), (ov, mtime));
        self.merge(path);
    }

    pub fn poll_overrides(&mut self, dt: f32) -> Vec<String> {
        self.override_clock += dt;
        if self.override_clock < OVERRIDE_POLL {
            return Vec::new();
        }
        self.override_clock = 0.0;
        let changed: Vec<(String, Option<std::time::SystemTime>)> = self
            .overrides
            .iter()
            .filter_map(|(path, (_, last))| {
                let now = crate::assets::modified(sidecar_path(path));
                (now != *last).then(|| (path.clone(), now))
            })
            .collect();
        for (path, mtime) in &changed {
            log::debug!("hot-reload model override {path}");
            let ov = ModelOverride::load(path).unwrap_or_default();
            self.apply_override(path, ov);
            if let Some(entry) = self.overrides.get_mut(path) {
                entry.1 = *mtime;
            }
        }
        changed.into_iter().map(|(p, _)| p).collect()
    }

    pub fn mark_override_saved(&mut self, path: &str) {
        let mtime = crate::assets::modified(sidecar_path(path));
        if let Some(entry) = self.overrides.get_mut(path) {
            entry.1 = mtime;
        }
    }

    pub fn skin_data(&self, mesh: usize) -> Option<&[SkinVertex]> {
        self.skins.get(&mesh).map(Vec::as_slice)
    }

    pub fn copy_skin(&mut self, from: Mesh, to: Mesh) {
        let Some(skin) = self.skins.get(&from.index()).cloned() else {
            return;
        };
        if self
            .data
            .get(to.index())
            .is_some_and(|d| d.0.len() == skin.len())
        {
            self.skins.insert(to.index(), skin);
            self.dirty.push(to.index());
        }
    }

    pub fn is_skinned(&self, mesh: Mesh) -> bool {
        self.skins.contains_key(&mesh.index())
    }

    pub fn skeleton(&self, path: &str) -> Option<Arc<Skeleton>> {
        self.skeletons.get(path).cloned()
    }

    pub fn images(&self) -> &[Texture2D] {
        &self.images
    }

    pub fn mesh_textures(&self) -> &[Option<usize>] {
        &self.mesh_tex
    }

    pub fn mesh_details(&self) -> &[Option<usize>] {
        &self.mesh_detail
    }

    pub fn set_mesh_detail(&mut self, mesh: Mesh, image: Option<usize>) {
        if let Some(slot) = self.mesh_detail.get_mut(mesh.index()) {
            *slot = image;
            self.dirty.push(mesh.index());
        }
    }

    pub fn load_texture(&mut self, path: &str) -> Option<usize> {
        if let Some(&i) = self.tex_paths.get(path) {
            return Some(i);
        }
        let bytes = crate::assets::read(path).ok()?;
        let tex = Texture2D::from_png(&bytes)?;
        let i = self.images.len();
        self.images.push(tex);
        self.tex_paths.insert(path.to_string(), i);
        Some(i)
    }

    pub fn add_texture(&mut self, texture: Texture2D) -> usize {
        self.images.push(texture);
        self.images.len() - 1
    }

    pub fn texture_path(&self, image: usize) -> Option<&str> {
        self.tex_paths
            .iter()
            .find(|(_, i)| **i == image)
            .map(|(p, _)| p.as_str())
    }

    pub fn set_mesh_texture(&mut self, mesh: Mesh, image: usize) {
        if let Some(slot) = self.mesh_tex.get_mut(mesh.index()) {
            *slot = Some(image);
        }
    }

    pub fn resolve(&self, name: &str) -> Vec<RenderSlot> {
        match self.merged.get(name) {
            Some(merged) => merged.iter().map(|m| m.slot).collect(),
            None => self.resolve_parts(name),
        }
    }

    pub fn resolve_parts(&self, name: &str) -> Vec<RenderSlot> {
        self.models.get(name).cloned().unwrap_or_else(|| {
            vec![RenderSlot {
                mesh: Mesh::CUBE,
                material: Material::LIT,
                bone: None,
            }]
        })
    }

    pub fn slot_names(&self, name: &str) -> Vec<String> {
        self.merged_labels(name, self.names.get(name))
    }

    pub fn slot_nodes(&self, name: &str) -> Vec<String> {
        self.merged_labels(name, self.nodes.get(name))
    }

    pub fn part_names(&self, name: &str) -> Vec<String> {
        self.names.get(name).cloned().unwrap_or_default()
    }

    pub fn slot_tags(&self, name: &str) -> Vec<Vec<String>> {
        let tags = self.tags.get(name).cloned().unwrap_or_default();
        match self.merged.get(name) {
            Some(merged) => merged
                .iter()
                .map(|m| tags.get(m.parts[0]).cloned().unwrap_or_default())
                .collect(),
            None => tags,
        }
    }

    pub fn part_tags(&self, name: &str) -> Vec<Vec<String>> {
        self.tags.get(name).cloned().unwrap_or_default()
    }

    pub fn part_nodes(&self, name: &str) -> Vec<String> {
        self.nodes.get(name).cloned().unwrap_or_default()
    }

    fn merged_labels(&self, name: &str, labels: Option<&Vec<String>>) -> Vec<String> {
        let labels = labels.cloned().unwrap_or_default();
        match self.merged.get(name) {
            Some(merged) => merged
                .iter()
                .map(|m| labels.get(m.parts[0]).cloned().unwrap_or_default())
                .collect(),
            None => labels,
        }
    }

    pub fn take_retired(&mut self, path: &str) -> Option<Vec<Mesh>> {
        self.retired.remove(path)
    }

    pub fn data(&self) -> &[(Vec<Vertex>, Vec<u32>)] {
        &self.data
    }

    pub fn add(&mut self, verts: Vec<Vertex>, indices: Vec<u32>) -> Mesh {
        let mesh = self.push_mesh(verts, indices);
        self.dirty.push(mesh.index());
        mesh
    }

    pub fn add_tiled_box(&mut self, half: Vec3, tile: Vec3, anchor: Vec3, image: usize) -> Mesh {
        let (verts, indices) = tiled_box(half, tile, anchor);
        let mesh = self.add(verts, indices);
        self.set_mesh_texture(mesh, image);
        mesh
    }

    pub fn update_vertices(&mut self, mesh: Mesh, verts: Vec<Vertex>) {
        if let Some(entry) = self.data.get_mut(mesh.index()) {
            if let Some(b) = self.bounds.get_mut(mesh.index()) {
                *b = sphere_of(&verts);
            }
            entry.0 = verts;
            self.dirty.push(mesh.index());
        }
    }

    pub fn release(&mut self, range: std::ops::Range<usize>, min_verts: usize) {
        let kept: std::collections::HashSet<usize> = self
            .models
            .values()
            .flatten()
            .chain(self.merged.values().flatten().map(|m| &m.slot))
            .map(|s| s.mesh.index())
            .collect();
        for i in range {
            if !kept.contains(&i) && self.data.get(i).is_some_and(|d| d.0.len() >= min_verts) {
                self.data[i] = Default::default();
                self.bounds[i] = (Vec3::ZERO, 0.0);
                self.skins.remove(&i);
                self.dirty.push(i);
            }
        }
    }

    pub fn take_dirty(&mut self) -> Vec<usize> {
        let mut out = std::mem::take(&mut self.dirty);
        out.sort_unstable();
        out.dedup();
        out
    }
}

pub struct LoadedPrimitive {
    pub verts: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub material: Material,
    pub name: String,
    pub node: String,
    pub tags: Vec<String>,
    pub image: Option<usize>,
    pub bone: Option<usize>,
    pub skin: Option<Vec<SkinVertex>>,
}

fn tags_of(extras: &gltf::json::Extras) -> Vec<String> {
    let Some(raw) = extras else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw.get()) else {
        return Vec::new();
    };
    match value.get("tags") {
        Some(serde_json::Value::Array(list)) => list
            .iter()
            .filter_map(|t| t.as_str().map(str::to_string))
            .collect(),
        Some(serde_json::Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}

pub struct LoadedModel {
    pub prims: Vec<LoadedPrimitive>,
    pub images: Vec<Texture2D>,
    pub skeleton: Option<Skeleton>,
}

pub fn load_glb(path: &str) -> Option<LoadedModel> {
    let bytes = crate::assets::read(path).ok()?;
    let gltf = gltf::Gltf::from_slice(&bytes).ok()?;
    let blob = gltf.blob.as_deref();
    let buffers: Vec<&[u8]> = gltf
        .buffers()
        .map(|b| match b.source() {
            gltf::buffer::Source::Bin => blob.unwrap_or(&[]),
            gltf::buffer::Source::Uri(_) => &[],
        })
        .collect();

    // node hierarchy: local transforms + parent links + world transforms
    let node_count = gltf.nodes().count();
    let mut local = vec![Mat4::IDENTITY; node_count];
    let mut parent = vec![None; node_count];
    for node in gltf.nodes() {
        local[node.index()] = Mat4::from_cols_array_2d(&node.transform().matrix());
        for child in node.children() {
            parent[child.index()] = Some(node.index());
        }
    }
    let mut world = vec![Mat4::IDENTITY; node_count];
    for (i, slot) in world.iter_mut().enumerate() {
        let mut chain = Vec::new();
        let mut cur = Some(i);
        while let Some(c) = cur {
            chain.push(c);
            cur = parent[c];
        }
        let mut m = Mat4::IDENTITY;
        for &c in chain.iter().rev() {
            m *= local[c];
        }
        *slot = m;
    }

    // animated node set -> compact joint list
    let mut is_animated = vec![false; node_count];
    for skin in gltf.skins() {
        for joint in skin.joints() {
            is_animated[joint.index()] = true;
        }
    }
    for anim in gltf.animations() {
        for ch in anim.channels() {
            is_animated[ch.target().node().index()] = true;
        }
    }
    let mut animated: Vec<usize> = (0..node_count).filter(|&n| is_animated[n]).collect();

    // order joints parent-before-child: sort by count of animated ancestors
    let depth = |start: usize| -> usize {
        let mut d = 0;
        let mut cur = parent[start];
        while let Some(p) = cur {
            if is_animated[p] {
                d += 1;
            }
            cur = parent[p];
        }
        d
    };
    animated.sort_by_key(|&n| depth(n));

    let mut node_joint = vec![None; node_count];
    for (j, &n) in animated.iter().enumerate() {
        node_joint[n] = Some(j);
    }
    let nearest_joint = |start: usize| -> Option<usize> {
        let mut cur = Some(start);
        while let Some(c) = cur {
            if let Some(j) = node_joint[c] {
                return Some(j);
            }
            cur = parent[c];
        }
        None
    };

    let skeleton = (!animated.is_empty()).then(|| {
        let joints = animated
            .iter()
            .map(|&n| Joint {
                name: gltf
                    .nodes()
                    .nth(n)
                    .and_then(|node| node.name().map(str::to_string))
                    .unwrap_or_default(),
                parent: parent[n].and_then(nearest_joint),
                base: parent[n].map(|p| world[p]).unwrap_or(Mat4::IDENTITY),
                bind_local: local[n],
                inv_bind_world: world[n].inverse(),
            })
            .collect();
        let clips = gltf
            .animations()
            .map(|anim| {
                let mut joints: Vec<JointAnim> =
                    (0..animated.len()).map(|_| JointAnim::default()).collect();
                let mut duration = 0.0f32;
                for ch in anim.channels() {
                    let Some(j) = node_joint[ch.target().node().index()] else {
                        continue;
                    };
                    let reader = ch.reader(|b| buffers.get(b.index()).copied());
                    let Some(times) = reader.read_inputs() else {
                        continue;
                    };
                    let times: Vec<f32> = times.collect();
                    if let Some(&last) = times.last() {
                        duration = duration.max(last);
                    }
                    match reader.read_outputs() {
                        Some(gltf::animation::util::ReadOutputs::Translations(it)) => {
                            joints[j].trans = times
                                .iter()
                                .copied()
                                .zip(it.map(Vec3::from_array))
                                .collect();
                        }
                        Some(gltf::animation::util::ReadOutputs::Rotations(it)) => {
                            joints[j].rot = times
                                .iter()
                                .copied()
                                .zip(it.into_f32().map(Quat::from_array))
                                .collect();
                        }
                        Some(gltf::animation::util::ReadOutputs::Scales(it)) => {
                            joints[j].scale = times
                                .iter()
                                .copied()
                                .zip(it.map(Vec3::from_array))
                                .collect();
                        }
                        _ => {}
                    }
                }
                Clip {
                    name: anim.name().unwrap_or("clip").to_string(),
                    duration,
                    joints,
                }
            })
            .collect();
        Skeleton { joints, clips }
    });

    let mut images: Vec<Texture2D> = Vec::new();
    let mut image_index: HashMap<String, usize> = HashMap::new();
    let mut prims = Vec::new();
    for node in gltf.nodes() {
        let Some(mesh) = node.mesh() else {
            continue;
        };
        let nidx = node.index();
        let wm = world[nidx];
        let bone = nearest_joint(nidx);
        let node_name = node.name().unwrap_or_default().to_string();
        let node_tags = tags_of(node.extras());
        let skin_joints: Option<Vec<(usize, Mat4)>> = node.skin().map(|skin| {
            let reader = skin.reader(|b| buffers.get(b.index()).copied());
            let ibms: Vec<Mat4> = reader
                .read_inverse_bind_matrices()
                .map(|it| it.map(|m| Mat4::from_cols_array_2d(&m)).collect())
                .unwrap_or_default();
            skin.joints()
                .enumerate()
                .map(|(k, j)| {
                    let ibm = ibms.get(k).copied().unwrap_or(Mat4::IDENTITY);
                    (node_joint[j.index()].unwrap_or(0), world[j.index()] * ibm)
                })
                .collect()
        });
        for prim in mesh.primitives() {
            let reader = prim.reader(|b| buffers.get(b.index()).copied());
            let positions: Vec<[f32; 3]> = match reader.read_positions() {
                Some(p) => p.collect(),
                None => continue,
            };
            let normals: Vec<[f32; 3]> = reader
                .read_normals()
                .map(|n| n.collect())
                .unwrap_or_else(|| vec![[0.0, 1.0, 0.0]; positions.len()]);
            let mat = prim.material();
            let base = mat.pbr_metallic_roughness().base_color_texture();
            let tex_coord = base.as_ref().map(|b| b.tex_coord()).unwrap_or(0);
            let (uv_offset, uv_scale) = base
                .as_ref()
                .and_then(|b| b.texture_transform())
                .map(|t| (t.offset(), t.scale()))
                .unwrap_or(([0.0, 0.0], [1.0, 1.0]));
            let uvs: Vec<[f32; 2]> = reader
                .read_tex_coords(tex_coord)
                .map(|t| t.into_f32().collect())
                .unwrap_or_default();
            let raw_skin: Option<RawSkin> = skin_joints.as_ref().and_then(|_| {
                Some((
                    reader.read_joints(0)?.into_u16().collect(),
                    reader.read_weights(0)?.into_f32().collect(),
                ))
            });
            let bind = |idx: usize| -> Mat4 {
                let (Some(sj), Some((joints, weights))) = (&skin_joints, &raw_skin) else {
                    return wm;
                };
                let (Some(j), Some(w)) = (joints.get(idx), weights.get(idx)) else {
                    return wm;
                };
                let mut m = Mat4::ZERO;
                for (k, weight) in j.iter().zip(w) {
                    if let Some((_, b)) = sj.get(*k as usize)
                        && *weight > 0.0
                    {
                        m += *b * *weight;
                    }
                }
                if m == Mat4::ZERO { wm } else { m }
            };
            let skin: Option<Vec<SkinVertex>> =
                skin_joints
                    .as_ref()
                    .zip(raw_skin.as_ref())
                    .map(|(sj, (joints, weights))| {
                        joints
                            .iter()
                            .zip(weights)
                            .map(|(j, w)| SkinVertex {
                                joints: j.map(|k| sj.get(k as usize).map_or(0, |s| s.0 as u16)),
                                weights: *w,
                            })
                            .collect()
                    });
            let mut verts = Vec::with_capacity(positions.len());
            for (idx, position) in positions.iter().enumerate() {
                let m = bind(idx);
                let p = m.transform_point3(Vec3::from_array(*position)).to_array();
                let n = normals.get(idx).copied().unwrap_or([0.0, 1.0, 0.0]);
                let n = (glam::Mat3::from_mat4(m).inverse().transpose() * Vec3::from_array(n))
                    .normalize_or_zero()
                    .to_array();
                let mut vert = Vertex::new(p, n);
                vert.uv = uvs.get(idx).copied().unwrap_or([0.0, 0.0]);
                verts.push(vert);
            }
            let indices: Vec<u32> = match reader.read_indices() {
                Some(idx) => idx.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            let image = base.and_then(|b| {
                load_image(
                    path,
                    b.texture().source().source(),
                    &buffers,
                    &mut images,
                    &mut image_index,
                )
            });
            let pbr = mat.pbr_metallic_roughness();
            let material = Material {
                color: Color::from_linear(pbr.base_color_factor()),
                shader: Shader::LIT,
                faces: if mat.double_sided() {
                    Faces::Both
                } else {
                    Faces::Front
                },
                metallic: pbr.metallic_factor(),
                roughness: pbr.roughness_factor(),
                uv_offset,
                uv_scale,
                params: [0.0; 16],
                layer: DepthLayer::Normal,
                blend: crate::render::d3::Blend::Opaque,
                emissive: [0.0; 3],
            };
            let name = mat.name().unwrap_or_default().to_string();
            prims.push(LoadedPrimitive {
                verts,
                indices,
                material,
                name,
                node: node_name.clone(),
                tags: node_tags.clone(),
                image,
                bone: if skin.is_some() { None } else { bone },
                skin,
            });
        }
    }
    Some(LoadedModel {
        prims,
        images,
        skeleton,
    })
}

fn load_image(
    model: &str,
    source: gltf::image::Source,
    buffers: &[&[u8]],
    images: &mut Vec<Texture2D>,
    image_index: &mut HashMap<String, usize>,
) -> Option<usize> {
    let (key, png) = match source {
        gltf::image::Source::View { view, mime_type } => {
            if mime_type != "image/png" {
                return None;
            }
            let key = format!("view:{}", view.index());
            if let Some(&i) = image_index.get(&key) {
                return Some(i);
            }
            let buffer = buffers.get(view.buffer().index()).copied()?;
            let start = view.offset();
            (key, buffer.get(start..start + view.length())?.to_vec())
        }
        gltf::image::Source::Uri { uri, .. } => {
            let path = sibling_path(model, uri);
            if let Some(&i) = image_index.get(&path) {
                return Some(i);
            }
            let png = crate::assets::read(&path).ok()?;
            (path, png)
        }
    };
    let tex = Texture2D::from_png(&png)?;
    let i = images.len();
    images.push(tex);
    image_index.insert(key, i);
    Some(i)
}

fn sibling_path(model: &str, uri: &str) -> String {
    match model.rfind('/') {
        Some(i) => format!("{}/{uri}", &model[..i]),
        None => uri.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_texture_resolves_next_to_the_model() {
        assert_eq!(
            sibling_path("assets/models/janitor/janitor.glb", "janitor.png"),
            "assets/models/janitor/janitor.png"
        );
        assert_eq!(sibling_path("a.glb", "a.png"), "a.png");
    }

    #[test]
    fn child_world_composes_with_parent() {
        let mut world = World::new();

        let parent = world.spawn();
        world.insert(parent, Transform::from_pos(Vec3::new(10.0, 0.0, 0.0)));

        let child = world.spawn();
        world.insert(child, Transform::from_pos(Vec3::new(5.0, 0.0, 0.0)));
        world.insert(child, Parent(parent));

        propagate_transforms(&mut world);

        let g = world.get::<GlobalTransform>(child).unwrap();
        assert_eq!(g.position(), Vec3::new(15.0, 0.0, 0.0));
    }

    #[test]
    fn static_entities_bake_once() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0)));
        world.insert(e, Static);
        propagate_transforms(&mut world);
        world.get_mut::<Transform>(e).unwrap().position.x = 9.0;
        propagate_transforms(&mut world);
        assert_eq!(world.get::<GlobalTransform>(e).unwrap().position().x, 1.0);
    }

    #[test]
    fn nested_world_composes_through_chain() {
        let mut world = World::new();

        let a = world.spawn();
        world.insert(a, Transform::from_pos(Vec3::new(10.0, 0.0, 0.0)));

        let b = world.spawn();
        world.insert(b, Transform::from_pos(Vec3::new(5.0, 0.0, 0.0)));
        world.insert(b, Parent(a));

        let c = world.spawn();
        world.insert(c, Transform::from_pos(Vec3::new(2.0, 0.0, 0.0)));
        world.insert(c, Parent(b));

        propagate_transforms(&mut world);

        let g = world.get::<GlobalTransform>(c).unwrap();
        assert_eq!(g.position(), Vec3::new(17.0, 0.0, 0.0));
    }

    #[test]
    fn reparenting_after_cache_moves_the_child() {
        let mut world = World::new();
        let a = world.spawn();
        world.insert(a, Transform::from_pos(Vec3::new(10.0, 0.0, 0.0)));
        let b = world.spawn();
        world.insert(b, Transform::from_pos(Vec3::new(-10.0, 0.0, 0.0)));
        let c = world.spawn();
        world.insert(c, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0)));
        world.insert(c, Parent(a));
        propagate_transforms(&mut world);
        assert_eq!(world.get::<GlobalTransform>(c).unwrap().position().x, 11.0);
        world.insert(c, Parent(b));
        propagate_transforms(&mut world);
        assert_eq!(world.get::<GlobalTransform>(c).unwrap().position().x, -9.0);
        world.get_mut::<Transform>(b).unwrap().position.x = 4.0;
        propagate_transforms(&mut world);
        assert_eq!(world.get::<GlobalTransform>(c).unwrap().position().x, 5.0);
    }

    #[test]
    fn dynamic_child_follows_its_baked_parent() {
        let mut world = World::new();
        let root = world.spawn();
        world.insert(root, Transform::from_pos(Vec3::new(3.0, 0.0, 0.0)));
        world.insert(root, Static);
        let child = world.spawn();
        world.insert(child, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0)));
        world.insert(child, Parent(root));
        propagate_transforms(&mut world);
        propagate_transforms(&mut world);
        world.get_mut::<Transform>(child).unwrap().position.x = 2.0;
        world.get_mut::<GlobalTransform>(root).unwrap().0 =
            Mat4::from_translation(Vec3::new(7.0, 0.0, 0.0));
        propagate_transforms(&mut world);
        assert_eq!(
            world.get::<GlobalTransform>(child).unwrap().position().x,
            9.0
        );
        world.remove::<Baked>(root);
        world.get_mut::<Transform>(root).unwrap().position.x = 0.0;
        propagate_transforms(&mut world);
        assert_eq!(
            world.get::<GlobalTransform>(root).unwrap().position().x,
            0.0
        );
        assert!(world.has::<Baked>(root));
    }

    #[test]
    fn spawned_entities_join_the_cached_tree() {
        let mut world = World::new();
        let root = world.spawn();
        world.insert(root, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0)));
        propagate_transforms(&mut world);
        let late = world.spawn();
        world.insert(late, Transform::from_pos(Vec3::new(2.0, 0.0, 0.0)));
        crate::ecs::set_parent(&mut world, late, root);
        propagate_transforms(&mut world);
        assert_eq!(
            world.get::<GlobalTransform>(late).unwrap().position().x,
            3.0
        );
        world.despawn(root);
        let other = world.spawn();
        world.insert(other, Transform::from_pos(Vec3::new(5.0, 0.0, 0.0)));
        propagate_transforms(&mut world);
        assert_eq!(
            world.get::<GlobalTransform>(other).unwrap().position().x,
            5.0
        );
    }

    #[test]
    fn cells_resolve_through_parents_within_reach() {
        let mut world = World::new();
        let mut chain = Vec::new();
        for i in 0..10 {
            let e = world.spawn();
            world.insert(e, Transform::default());
            if let Some(&p) = chain.last() {
                world.insert(e, Parent(p));
            }
            if i == 0 {
                world.insert(e, Cell(4));
            }
            chain.push(e);
        }
        let walked: Vec<Option<Cell>> = chain.iter().map(|&e| cell_of(&world, e)).collect();
        propagate_transforms(&mut world);
        let tree = world.resource::<TransformTree>().unwrap();
        for (i, &e) in chain.iter().enumerate() {
            assert_eq!(tree.resolved(e), Some(walked[i].map(|c| c.0)), "{i}");
            assert_eq!(cell_of(&world, e), walked[i]);
        }
        assert_eq!(walked[7], Some(Cell(4)));
        assert_eq!(walked[8], None);
        world.insert(chain[2], Cell(9));
        propagate_transforms(&mut world);
        assert_eq!(cell_of(&world, chain[5]), Some(Cell(9)));
        assert_eq!(cell_of(&world, chain[1]), Some(Cell(4)));
    }

    #[test]
    fn awake_follows_visible_cells() {
        let mut world = World::new();
        let room = world.spawn();
        world.insert(room, Transform::default());
        world.insert(room, Cell(3));
        let prop = world.spawn();
        world.insert(prop, Transform::default());
        world.insert(prop, Parent(room));
        let loose = world.spawn();
        world.insert(loose, Transform::default());
        propagate_transforms(&mut world);
        assert!(is_awake(&world, prop));
        world.insert_resource(VisibleCells(Some(CellSet::from_iter([1, 200]))));
        assert!(!is_awake(&world, prop));
        assert!(is_awake(&world, loose));
        let awake = Awake::read(&world);
        assert!(awake.cell(200) && !awake.cell(3));
        let visible = world.resource::<VisibleCells>().unwrap();
        assert!(visible.shows_cell(1) && !visible.shows(Some(&Cell(3))) && visible.shows(None));
    }

    #[test]
    fn leaf_roots_come_and_go_without_a_rebuild() {
        let mut world = World::new();
        let room = world.spawn();
        world.insert(room, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0)));
        world.insert(room, Cell(2));
        let prop = world.spawn();
        world.insert(prop, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0)));
        crate::ecs::set_parent(&mut world, prop, room);
        propagate_transforms(&mut world);
        let stamp = world.resource::<TransformTree>().unwrap().stamp;
        let puff = world.spawn();
        world.insert(puff, Transform::from_pos(Vec3::new(4.0, 0.0, 0.0)));
        world.insert(puff, Cell(7));
        let rock = world.spawn();
        world.insert(rock, Transform::from_pos(Vec3::new(6.0, 0.0, 0.0)));
        world.insert(rock, Static);
        propagate_transforms(&mut world);
        let tree = world.resource::<TransformTree>().unwrap();
        assert!(tree.stamp == stamp);
        assert_eq!(tree.resolved(puff), Some(Some(7)));
        assert_eq!(tree.resolved(rock), Some(None));
        assert_eq!(tree.resolved(prop), Some(Some(2)));
        assert_eq!(
            world.get::<GlobalTransform>(puff).unwrap().position().x,
            4.0
        );
        assert_eq!(
            world.get::<GlobalTransform>(prop).unwrap().position().x,
            2.0
        );
        assert!(world.has::<Baked>(rock));
        world.get_mut::<Transform>(rock).unwrap().position.x = 9.0;
        world.get_mut::<Transform>(puff).unwrap().position.x = 5.0;
        propagate_transforms(&mut world);
        assert_eq!(
            world.get::<GlobalTransform>(rock).unwrap().position().x,
            6.0
        );
        assert_eq!(
            world.get::<GlobalTransform>(puff).unwrap().position().x,
            5.0
        );
        world.despawn(puff);
        propagate_transforms(&mut world);
        let tree = world.resource::<TransformTree>().unwrap();
        assert!(tree.stamp == stamp);
        assert_eq!(tree.resolved(puff), None);
        let late = world.spawn();
        world.insert(late, Transform::from_pos(Vec3::new(3.0, 0.0, 0.0)));
        crate::ecs::set_parent(&mut world, late, rock);
        propagate_transforms(&mut world);
        assert!(world.resource::<TransformTree>().unwrap().stamp != stamp);
        assert_eq!(
            world.get::<GlobalTransform>(late).unwrap().position().x,
            9.0
        );
        assert_eq!(
            world.get::<GlobalTransform>(rock).unwrap().position().x,
            6.0
        );
    }

    fn sleeping_world() -> (World, Entity, Entity, Entity) {
        let mut world = World::new();
        let room = world.spawn();
        world.insert(room, Transform::default());
        world.insert(room, Cell(3));
        let prop = world.spawn();
        world.insert(prop, Transform::default());
        crate::ecs::set_parent(&mut world, prop, room);
        let loose = world.spawn();
        world.insert(loose, Transform::default());
        (world, room, prop, loose)
    }

    fn settle(world: &mut World) {
        propagate_transforms(world);
        update_sleeping(world);
    }

    #[test]
    fn hidden_cells_sleep_and_wake_with_visibility() {
        let (mut world, room, prop, loose) = sleeping_world();
        settle(&mut world);
        assert!(!world.has::<Sleeping>(room) && !world.has::<Sleeping>(prop));
        world.insert_resource(VisibleCells(Some(CellSet::from_iter([1]))));
        settle(&mut world);
        assert!(world.has::<Sleeping>(room) && world.has::<Sleeping>(prop));
        assert!(!world.has::<Sleeping>(loose));
        let hits: Vec<Entity> = world
            .query::<()>()
            .with::<Transform>()
            .without::<Sleeping>()
            .collect();
        assert_eq!(hits, vec![loose]);
        world.insert_resource(VisibleCells(Some(CellSet::from_iter([1, 3]))));
        settle(&mut world);
        assert!(!world.has::<Sleeping>(room) && !world.has::<Sleeping>(prop));
        world.insert_resource(VisibleCells(Some(CellSet::from_iter([1]))));
        settle(&mut world);
        assert!(world.has::<Sleeping>(prop));
        world.insert_resource(VisibleCells(None));
        settle(&mut world);
        assert!(!world.has::<Sleeping>(room) && !world.has::<Sleeping>(prop));
    }

    #[test]
    fn sleeping_follows_cell_changes() {
        let (mut world, room, prop, loose) = sleeping_world();
        world.insert_resource(VisibleCells(Some(CellSet::from_iter([3]))));
        settle(&mut world);
        assert!(!world.has::<Sleeping>(prop));
        world.insert(room, Cell(5));
        settle(&mut world);
        assert!(world.has::<Sleeping>(room) && world.has::<Sleeping>(prop));
        world.insert(loose, Cell(6));
        settle(&mut world);
        assert!(world.has::<Sleeping>(loose));
        world.remove::<Cell>(loose);
        settle(&mut world);
        assert!(!world.has::<Sleeping>(loose));
        let puff = world.spawn();
        world.insert(puff, Transform::default());
        world.insert(puff, Cell(9));
        settle(&mut world);
        assert!(world.has::<Sleeping>(puff));
    }

    #[test]
    fn sleeping_does_nothing_when_nothing_changed() {
        let (mut world, _, prop, loose) = sleeping_world();
        world.insert_resource(VisibleCells(Some(CellSet::from_iter([1]))));
        settle(&mut world);
        let generation = world.resource::<TransformTree>().unwrap().generation();
        world.remove::<Sleeping>(prop);
        world.insert(loose, Sleeping);
        world.get_mut::<Transform>(prop).unwrap().position.x = 2.0;
        settle(&mut world);
        assert_eq!(
            world.resource::<TransformTree>().unwrap().generation(),
            generation
        );
        assert!(!world.has::<Sleeping>(prop) && world.has::<Sleeping>(loose));
        world.insert_resource(VisibleCells(Some(CellSet::from_iter([2]))));
        settle(&mut world);
        assert!(world.has::<Sleeping>(prop) && !world.has::<Sleeping>(loose));
    }

    #[test]
    fn cell_set_behaves_like_a_set() {
        let mut set = CellSet::default();
        assert!(set.is_empty());
        assert!(set.insert(0) && set.insert(63) && set.insert(64) && set.insert(255));
        assert!(!set.insert(64));
        assert!(!set.insert(CELL_ROWS as u32));
        assert_eq!(set.len(), 4);
        assert_eq!(set.iter().collect::<Vec<_>>(), vec![0, 63, 64, 255]);
        assert!(set.remove(63) && !set.contains(63) && set.contains(255));
        assert!(!set.contains(1000));
    }
}

#[derive(Resource, Default)]
pub struct SceneOverride(pub Option<Scene>);

#[derive(Resource, Clone, Copy)]
pub struct OverlayHook {
    pub scene: fn(&World) -> Option<Scene>,
    pub intro: fn(&World) -> f32,
}

pub fn refresh_renderers(world: &mut World, models: &[String]) {
    let Ok(reg) = world.resource_mut::<MeshRegistry>() else {
        return;
    };
    let retired: Vec<(Vec<Mesh>, Vec<RenderSlot>)> = models
        .iter()
        .filter_map(|m| Some((reg.take_retired(m)?, reg.resolve(m))))
        .collect();
    let materials: HashMap<u32, Material> = models
        .iter()
        .flat_map(|m| {
            reg.models
                .get(m)
                .into_iter()
                .flatten()
                .chain(reg.merged.get(m).into_iter().flatten().map(|ms| &ms.slot))
        })
        .map(|s| (s.mesh.0, s.material))
        .collect();
    if materials.is_empty() {
        return;
    }
    for (_, r) in world.query_mut::<(&mut super::components::Renderer,)>() {
        let held: Vec<Mesh> = r.slots.iter().map(|s| s.mesh).collect();
        if let Some((_, fresh)) = retired.iter().find(|(old, _)| *old == held) {
            r.slots = fresh.clone();
            continue;
        }
        for slot in &mut r.slots {
            if let Some(m) = materials.get(&slot.mesh.0) {
                slot.material = *m;
            }
        }
    }
}

pub fn reload_model_overrides(world: &mut World) -> SysResult {
    let dt = world.resource::<Time>()?.dt;
    let changed = world.resource_mut::<MeshRegistry>()?.poll_overrides(dt);
    if !changed.is_empty() {
        refresh_renderers(world, &changed);
    }
    Ok(())
}

pub fn load_models(reg: &mut MeshRegistry, dir: &std::path::Path) {
    let Ok(entries) = crate::assets::read_dir(dir) else {
        return;
    };
    for path in entries {
        if crate::assets::is_dir(&path) {
            load_models(reg, &path);
        } else if path.extension().and_then(|e| e.to_str()) == Some("glb")
            && let Some(s) = path.to_str()
            && reg.load(s).is_none()
        {
            log::error!("failed to load model {}", path.display());
        }
    }
}

#[cfg(test)]
mod frustum_tests {
    use super::*;

    fn part(reg: &mut MeshRegistry, color: Color) -> RenderSlot {
        let (verts, indices) = cube();
        RenderSlot {
            mesh: reg.add(verts, indices),
            material: Material::LIT.color(color),
            bone: None,
        }
    }

    fn model(reg: &mut MeshRegistry, parts: &[(&str, RenderSlot)]) {
        reg.models
            .insert("m.glb".into(), parts.iter().map(|(_, s)| *s).collect());
        reg.names.insert(
            "m.glb".into(),
            parts.iter().map(|(n, _)| n.to_string()).collect(),
        );
        reg.merge("m.glb");
    }

    #[test]
    fn colour_only_parts_merge_into_one_slot_with_baked_vertex_colours() {
        let mut reg = MeshRegistry::new();
        let red = part(&mut reg, Color::rgb(200, 0, 0));
        let blue = part(&mut reg, Color::rgb(0, 0, 200));
        model(&mut reg, &[("c_red", red), ("c_blue", blue)]);
        let slots = reg.resolve("m.glb");
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].material.color, Color::WHITE);
        let (verts, indices) = &reg.data()[slots[0].mesh.index()];
        let (red_verts, red_indices) = &reg.data()[red.mesh.index()];
        assert_eq!(verts.len(), red_verts.len() * 2);
        assert_eq!(indices.len(), red_indices.len() * 2);
        assert_eq!(verts[0].color, Color::rgb(200, 0, 0).to_array());
        assert_eq!(
            verts[red_verts.len()].color,
            Color::rgb(0, 0, 200).to_array()
        );
        assert_eq!(reg.slot_names("m.glb"), vec!["c_red".to_string()]);
        assert_eq!(reg.resolve_parts("m.glb").len(), 2);
    }

    #[test]
    fn kept_apart_and_differing_parts_stay_their_own_slots() {
        let mut reg = MeshRegistry::new().keep_apart("glass_");
        let body = part(&mut reg, Color::GRAY);
        let trim = part(&mut reg, Color::WHITE);
        let glass = part(&mut reg, Color::rgb(90, 150, 200));
        let mut glow = part(&mut reg, Color::rgb(255, 200, 0));
        glow.material.emissive = [1.0, 0.8, 0.0];
        model(
            &mut reg,
            &[
                ("c_body", body),
                ("glass_5a96c8", glass),
                ("c_glow", glow),
                ("c_trim", trim),
            ],
        );
        let slots = reg.resolve("m.glb");
        assert_eq!(slots.len(), 3);
        assert!(slots[1].mesh == glass.mesh);
        assert_eq!(slots[1].material.color, glass.material.color);
        assert!(slots[2].mesh == glow.mesh);
        assert_eq!(
            reg.slot_names("m.glb"),
            vec!["c_body".to_string(), "glass_5a96c8".into(), "c_glow".into()]
        );
    }

    #[test]
    fn recycled_meshes_give_their_slots_to_the_next_ones() {
        let mut registry = MeshRegistry::new();
        let flat = || tiled_box(Vec3::ONE, Vec3::ONE, Vec3::ZERO);
        registry.track_added();
        let (first, second) = (flat(), flat());
        let first = registry.add(first.0, first.1);
        let second = registry.add(second.0, second.1);
        assert!(registry.take_added() == [first, second]);
        registry.set_mesh_texture(first, 0);
        let many = registry.data().len();
        registry.recycle(&[first, first]);
        assert!(registry.data()[first.index()].0.is_empty());
        let (verts, indices) = flat();
        let third = registry.add(verts, indices);
        assert!(third == first && registry.data().len() == many);
        assert_eq!(registry.mesh_textures()[third.index()], None);
        assert_eq!(registry.take_reused(), [first.index()]);
        let (verts, indices) = flat();
        assert!(registry.add(verts, indices).index() == many);
        assert!(!registry.data()[second.index()].0.is_empty());
    }

    #[test]
    fn size_cull_drops_small_things_far_away_and_keeps_big_ones() {
        let cull = SizeCull(0.01);
        let eye = Vec3::ZERO;
        assert!(cull.keeps(eye, Vec3::new(0.0, 0.0, -5.0), 0.1));
        assert!(!cull.keeps(eye, Vec3::new(0.0, 0.0, -20.0), 0.1));
        assert!(cull.keeps(eye, Vec3::new(0.0, 0.0, -50.0), 1.0));
    }

    #[test]
    fn frustum_keeps_what_is_ahead_and_drops_the_rest() {
        let f = Frustum::new(Mat4::IDENTITY, 70f32.to_radians(), 0.1, 60.0, 16.0 / 9.0);
        assert!(f.sees(Vec3::new(0.0, 0.0, -10.0), 0.5));
        assert!(!f.sees(Vec3::new(0.0, 0.0, 10.0), 0.5));
        assert!(!f.sees(Vec3::new(0.0, 0.0, -80.0), 0.5));
        assert!(!f.sees(Vec3::new(40.0, 0.0, -10.0), 0.5));
        assert!(!f.sees(Vec3::new(0.0, 30.0, -10.0), 0.5));
        assert!(f.sees(Vec3::new(9.0, 0.0, -10.0), 3.0));
        let turned = Mat4::from_rotation_y(std::f32::consts::PI);
        let g = Frustum::new(turned, 70f32.to_radians(), 0.1, 60.0, 16.0 / 9.0);
        assert!(g.sees(Vec3::new(0.0, 0.0, 10.0), 0.5));
    }
}
