use std::f32::consts::{PI, TAU};

use glam::{Affine2, Vec2};

use crate::color::Color;
use crate::ecs::prelude::*;

use super::components::View2D;

pub const TINTS: usize = 3;
const ROUND_STEP: f32 = 0.42;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct VectorVertex {
    pub pos: [f32; 2],
    pub edge: [f32; 2],
    pub color: [f32; 4],
    pub sway: [f32; 3],
    pub tint: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct VectorInstance {
    pub pos: [f32; 2],
    pub scale: [f32; 2],
    pub angle: f32,
    pub phase: f32,
    pub sway: f32,
    pub bend: f32,
    pub tints: [[u8; 4]; TINTS],
    pub alpha: f32,
}

impl Default for VectorInstance {
    fn default() -> Self {
        VectorInstance {
            pos: [0.0; 2],
            scale: [1.0; 2],
            angle: 0.0,
            phase: 0.0,
            sway: 0.0,
            bend: 0.0,
            tints: [[255; 4]; TINTS],
            alpha: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Ink {
    Solid(Color),
    Tint(usize, Color),
    Gradient {
        from: Vec2,
        to: Vec2,
        start: Color,
        end: Color,
    },
}

impl From<Color> for Ink {
    fn from(color: Color) -> Self {
        Ink::Solid(color)
    }
}

impl Ink {
    fn at(&self, p: Vec2) -> ([f32; 4], f32) {
        match *self {
            Ink::Solid(color) => (color.to_array(), 0.0),
            Ink::Tint(slot, color) => (color.to_array(), slot as f32 + 1.0),
            Ink::Gradient {
                from,
                to,
                start,
                end,
            } => {
                let along = to - from;
                let t = (p - from).dot(along) / along.length_squared().max(1e-9);
                (start.lerp(end, t.clamp(0.0, 1.0)).to_array(), 0.0)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct VectorMesh {
    pub vertices: Vec<VectorVertex>,
    pub indices: Vec<u32>,
    pub sway: [f32; 3],
    transform: Affine2,
    outline: Vec<Vec2>,
    triangles: Vec<[u32; 3]>,
}

impl Default for VectorMesh {
    fn default() -> Self {
        VectorMesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            sway: [0.0; 3],
            transform: Affine2::IDENTITY,
            outline: Vec::new(),
            triangles: Vec::new(),
        }
    }
}

impl VectorMesh {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.transform = Affine2::IDENTITY;
        self.sway = [0.0; 3];
    }

    pub fn with<R>(&mut self, transform: Affine2, body: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.transform;
        self.transform = saved * transform;
        let out = body(self);
        self.transform = saved;
        out
    }

    pub fn swaying<R>(&mut self, sway: [f32; 3], body: impl FnOnce(&mut Self) -> R) -> R {
        let saved = std::mem::replace(&mut self.sway, sway);
        let out = body(self);
        self.sway = saved;
        out
    }

    pub fn blob(&mut self, points: &[Vec2], ink: impl Into<Ink>) {
        if points.len() < 3 {
            return;
        }
        let center = points.iter().sum::<Vec2>() / points.len() as f32;
        self.outline.clear();
        self.outline.extend_from_slice(points);
        self.triangles.clear();
        let n = points.len() as u32;
        self.triangles
            .extend((0..n).map(|i| [u32::MAX, i, (i + 1) % n]));
        self.emit(ink.into(), Some(center));
    }

    pub fn ellipse(&mut self, center: Vec2, radii: Vec2, angle: f32, ink: impl Into<Ink>) {
        self.ellipse_with(center, radii, angle, 22, ink);
    }

    pub fn ellipse_with(
        &mut self,
        center: Vec2,
        radii: Vec2,
        angle: f32,
        sides: usize,
        ink: impl Into<Ink>,
    ) {
        let turn = Vec2::from_angle(angle);
        let points: smallvec::SmallVec<[Vec2; 32]> = (0..sides)
            .map(|i| {
                let round = Vec2::from_angle(i as f32 / sides as f32 * TAU);
                center + turn.rotate(round * radii)
            })
            .collect();
        self.blob(&points, ink);
    }

    pub fn circle(&mut self, center: Vec2, radius: f32, ink: impl Into<Ink>) {
        self.ellipse(center, Vec2::splat(radius), 0.0, ink);
    }

    pub fn ribbon(&mut self, spine: &[Vec2], width: impl Fn(f32) -> f32, ink: impl Into<Ink>) {
        let count = spine.len();
        if count < 2 {
            return;
        }
        let direction = |i: usize| {
            let (a, b) = (spine[i.saturating_sub(1)], spine[(i + 1).min(count - 1)]);
            (b - a).normalize_or(Vec2::X)
        };
        let half = |i: usize| width(i as f32 / (count - 1) as f32) * 0.5;
        self.outline.clear();
        self.triangles.clear();
        for (i, p) in spine.iter().enumerate() {
            self.outline.push(*p + direction(i).perp() * half(i));
        }
        self.round_cap(spine[count - 1], direction(count - 1), half(count - 1));
        let far = self.outline.len();
        for i in (0..count).rev() {
            self.outline.push(spine[i] - direction(i).perp() * half(i));
        }
        let end = self.outline.len();
        self.round_cap(spine[0], -direction(0), half(0));
        let mirror = |i: usize| (end - 1 - i) as u32;
        for i in 0..count - 1 {
            let (a, b) = (i as u32, i as u32 + 1);
            self.triangles.push([a, b, mirror(i)]);
            self.triangles.push([b, mirror(i + 1), mirror(i)]);
        }
        for i in count - 1..far {
            let next = i as u32 + 1;
            self.triangles.push([count as u32 - 1, i as u32, next]);
        }
        let total = self.outline.len();
        for i in end - 1..total {
            let next = ((i + 1) % total) as u32;
            self.triangles.push([end as u32 - 1, i as u32, next]);
        }
        self.emit(ink.into(), None);
    }

    pub fn strip(&mut self, top: &[Vec2], bottom: &[Vec2], ink: impl Into<Ink>) {
        let count = top.len().min(bottom.len());
        if count < 2 {
            return;
        }
        self.outline.clear();
        self.triangles.clear();
        self.outline.extend_from_slice(&top[..count]);
        self.outline.extend(bottom[..count].iter().rev());
        let mirror = |i: usize| (2 * count - 1 - i) as u32;
        for i in 0..count - 1 {
            let (a, b) = (i as u32, i as u32 + 1);
            self.triangles.push([a, b, mirror(i)]);
            self.triangles.push([b, mirror(i + 1), mirror(i)]);
        }
        self.emit(ink.into(), None);
    }

    fn round_cap(&mut self, center: Vec2, forward: Vec2, radius: f32) {
        let steps = (PI / ROUND_STEP) as usize;
        for i in 1..steps {
            let turn = i as f32 / steps as f32 * PI;
            let side = forward.perp() * turn.cos() + forward * turn.sin();
            self.outline.push(center + side * radius);
        }
    }

    pub fn line(&mut self, a: Vec2, b: Vec2, width: f32, ink: impl Into<Ink>) {
        self.ribbon(&[a, b], |_| width, ink);
    }

    pub fn glow(&mut self, center: Vec2, radius: f32, color: Color) {
        const SIDES: u32 = 28;
        let base = self.vertices.len() as u32;
        let full = color.to_array();
        self.push(center, Vec2::ZERO, full, 0.0);
        for (ring, alpha) in [(0.45, 0.42), (1.0, 0.0)] {
            for i in 0..SIDES {
                let at = Vec2::from_angle(i as f32 / SIDES as f32 * TAU) * radius * ring;
                let faded = [full[0], full[1], full[2], full[3] * alpha];
                self.push(center + at, Vec2::ZERO, faded, 0.0);
            }
        }
        for i in 0..SIDES {
            let next = (i + 1) % SIDES;
            let (a, b) = (base + 1 + i, base + 1 + next);
            let (c, d) = (a + SIDES, b + SIDES);
            self.indices
                .extend_from_slice(&[base, a, b, a, c, d, a, d, b]);
        }
    }

    fn push(&mut self, pos: Vec2, edge: Vec2, color: [f32; 4], tint: f32) {
        self.vertices.push(VectorVertex {
            pos: self.transform.transform_point2(pos).to_array(),
            edge: edge.to_array(),
            color,
            sway: self.sway,
            tint,
        });
    }

    fn emit(&mut self, ink: Ink, center: Option<Vec2>) {
        let outline = std::mem::take(&mut self.outline);
        let triangles = std::mem::take(&mut self.triangles);
        let n = outline.len();
        let base = self.vertices.len() as u32;
        let around = |i: usize| (outline[(i + n - 1) % n], outline[(i + 1) % n]);
        let area: f32 = (0..n)
            .map(|i| outline[i].perp_dot(outline[(i + 1) % n]))
            .sum();
        let turn = if area >= 0.0 { -1.0 } else { 1.0 };
        let turn = turn * self.transform.matrix2.determinant().signum();
        let flat = (!matches!(ink, Ink::Gradient { .. })).then(|| ink.at(Vec2::ZERO));
        self.vertices.reserve(n * 2 + 1);
        self.indices.reserve(triangles.len() * 3 + n * 6);
        for (i, &p) in outline.iter().enumerate() {
            let (before, after) = around(i);
            let tangent = self.transform.transform_vector2(after - before);
            let out = tangent.perp().normalize_or_zero() * turn;
            let (color, tint) = flat.unwrap_or_else(|| ink.at(p));
            let clear = [color[0], color[1], color[2], 0.0];
            self.push(p, -out, color, tint);
            self.push(p, out, clear, tint);
        }
        let hub = self.vertices.len() as u32;
        if let Some(center) = center {
            let (color, tint) = ink.at(center);
            self.push(center, Vec2::ZERO, color, tint);
        }
        let inner = |i: u32| if i == u32::MAX { hub } else { base + i * 2 };
        for t in &triangles {
            self.indices.extend(t.map(inner));
        }
        for i in 0..n as u32 {
            let (a, b) = (base + i * 2, base + (i + 1) % n as u32 * 2);
            self.indices
                .extend_from_slice(&[a, a + 1, b + 1, a, b + 1, b]);
        }
        self.outline = outline;
        self.triangles = triangles;
    }
}

pub fn smooth_closed(points: &[Vec2], steps: usize) -> Vec<Vec2> {
    let n = points.len();
    let mut out = Vec::with_capacity(n * steps);
    for i in 0..n {
        let around = [n - 1, 0, 1, 2].map(|o| points[(i + o) % n]);
        out.extend((0..steps).map(|s| curve(around, s as f32 / steps as f32)));
    }
    out
}

pub fn smooth_open(points: &[Vec2], steps: usize) -> Vec<Vec2> {
    let last = points.len() - 1;
    let mut out = Vec::with_capacity(last * steps + 1);
    for i in 0..last {
        let around = [
            points[i.saturating_sub(1)],
            points[i],
            points[i + 1],
            points[(i + 2).min(last)],
        ];
        out.extend((0..steps).map(|s| curve(around, s as f32 / steps as f32)));
    }
    out.push(points[last]);
    out
}

fn curve([a, b, c, d]: [Vec2; 4], t: f32) -> Vec2 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * (2.0 * b
        + (c - a) * t
        + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
        + (3.0 * b - a - 3.0 * c + d) * t3)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshId(pub(super) usize);

#[derive(Clone, Copy, Debug)]
pub(super) enum VectorSource {
    Canvas { start: u32, count: u32 },
    Batch { mesh: usize, start: u32, count: u32 },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct VectorOp {
    pub layer: i32,
    pub source: VectorSource,
    pub clip: Option<[f32; 4]>,
}

pub struct VectorLayer {
    pub zoom: f32,
    pub layer: i32,
    pub clip: Option<[f32; 4]>,
    pub(super) canvas: VectorMesh,
    pub(super) instances: Vec<VectorInstance>,
    pub(super) ops: Vec<VectorOp>,
}

impl Default for VectorLayer {
    fn default() -> Self {
        VectorLayer {
            zoom: 1.0,
            layer: 0,
            clip: None,
            canvas: VectorMesh::new(),
            instances: Vec::new(),
            ops: Vec::new(),
        }
    }
}

impl VectorLayer {
    pub fn clear(&mut self) {
        self.canvas.clear();
        self.instances.clear();
        self.ops.clear();
        self.layer = 0;
        self.clip = None;
    }

    pub fn paint<R>(&mut self, body: impl FnOnce(&mut VectorMesh) -> R) -> R {
        let start = self.canvas.indices.len() as u32;
        let out = body(&mut self.canvas);
        let count = self.canvas.indices.len() as u32 - start;
        if count > 0 {
            self.ops.push(VectorOp {
                layer: self.layer,
                source: VectorSource::Canvas { start, count },
                clip: self.clip,
            });
        }
        out
    }

    pub fn batch(&mut self, mesh: MeshId, instances: impl IntoIterator<Item = VectorInstance>) {
        let start = self.instances.len() as u32;
        self.instances.extend(instances);
        let count = self.instances.len() as u32 - start;
        if count > 0 {
            self.ops.push(VectorOp {
                layer: self.layer,
                source: VectorSource::Batch {
                    mesh: mesh.0,
                    start,
                    count,
                },
                clip: self.clip,
            });
        }
    }

    pub fn mark(&self) -> usize {
        self.ops.len()
    }

    pub fn repeat(&mut self, from: usize, clips: impl IntoIterator<Item = [f32; 4]>) {
        let end = self.ops.len();
        for clip in clips {
            for i in from..end {
                let op = VectorOp {
                    clip: Some(clip),
                    ..self.ops[i]
                };
                self.ops.push(op);
            }
        }
    }

    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }

    pub fn vertex_count(&self) -> usize {
        self.canvas.vertices.len()
    }
}

#[derive(Component, Clone, Copy, Debug)]
pub struct VectorSprite {
    pub mesh: MeshId,
    pub layer: i32,
    pub visible: bool,
    pub look: VectorInstance,
}

impl VectorSprite {
    pub fn new(mesh: MeshId) -> Self {
        VectorSprite {
            mesh,
            layer: 0,
            visible: true,
            look: VectorInstance::default(),
        }
    }

    pub fn layer(mut self, layer: i32) -> Self {
        self.layer = layer;
        self
    }

    pub fn tint(mut self, slot: usize, color: Color) -> Self {
        self.look.tints[slot] =
            [color.r, color.g, color.b, color.a].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        self
    }
}

pub fn gather_vectors(world: &mut World) {
    if world.count::<VectorSprite>() == 0 {
        return;
    }
    let Ok(view) = world.resource::<View2D>().copied() else {
        return;
    };
    let Some(mut scene) = world.remove_resource::<VectorScene>() else {
        return;
    };
    let mut found: Vec<(i32, f32, u32, MeshId, VectorInstance)> = Vec::new();
    let reach = view.visible_half() + Vec2::splat(4.0);
    let zoom = view.zoom / scene.world.zoom;
    for (e, g, s) in world.query::<(&GlobalTransform, &VectorSprite)>() {
        let m = g.matrix();
        let at = m.w_axis.truncate().truncate() - view.center;
        let (right, down) = (
            m.x_axis.truncate().truncate(),
            m.y_axis.truncate().truncate(),
        );
        let scale = Vec2::new(right.length(), down.length());
        if !s.visible || at.abs().cmpgt(reach + scale).any() {
            continue;
        }
        let mut look = s.look;
        look.pos = (at * zoom).to_array();
        look.scale = (Vec2::from(look.scale) * scale * zoom).to_array();
        look.angle += right.to_angle();
        found.push((s.layer, at.y, e.id, s.mesh, look));
    }
    found.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    let saved = scene.world.layer;
    for run in found.chunk_by(|a, b| (a.0, a.3) == (b.0, b.3)) {
        scene.world.layer = run[0].0;
        scene.world.batch(run[0].3, run.iter().map(|f| f.4));
    }
    scene.world.layer = saved;
    world.insert_resource(scene);
}

#[derive(Resource, Default)]
pub struct VectorScene {
    pub world: VectorLayer,
    pub overlay: VectorLayer,
    pub(super) meshes: Vec<VectorMesh>,
}

impl VectorScene {
    pub fn add_mesh(&mut self, mesh: VectorMesh) -> MeshId {
        self.meshes.push(mesh);
        MeshId(self.meshes.len() - 1)
    }

    pub fn clear(&mut self) {
        self.world.clear();
        self.overlay.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outer_edges_point_away(mesh: &VectorMesh, center: Vec2) {
        for v in mesh.vertices.iter().filter(|v| v.color[3] == 0.0) {
            let away = Vec2::from(v.pos) - center;
            assert!(away.dot(Vec2::from(v.edge)) > 0.0, "{v:?}");
        }
    }

    #[test]
    fn feather_points_out_for_any_winding_and_mirror() {
        let mut points: Vec<Vec2> = (0..8)
            .map(|i| Vec2::from_angle(i as f32 / 8.0 * TAU))
            .collect();
        for mirror in [1.0, -1.0] {
            for _ in 0..2 {
                points.reverse();
                let mut mesh = VectorMesh::new();
                let flip = Affine2::from_scale(Vec2::new(mirror, 1.0));
                mesh.with(flip, |m| m.blob(&points, Color::WHITE));
                outer_edges_point_away(&mesh, Vec2::ZERO);
            }
        }
    }

    #[test]
    fn ribbon_covers_its_area() {
        let mut mesh = VectorMesh::new();
        let spine = [Vec2::ZERO, Vec2::new(5.0, 0.0), Vec2::new(10.0, 0.0)];
        mesh.ribbon(&spine, |_| 2.0, Color::WHITE);
        outer_edges_point_away(&mesh, Vec2::new(5.0, 0.0));
        let at = |i: u32| Vec2::from(mesh.vertices[i as usize].pos);
        let area: f32 = mesh
            .indices
            .chunks(3)
            .map(|t| ((at(t[1]) - at(t[0])).perp_dot(at(t[2]) - at(t[0])) / 2.0).abs())
            .sum();
        assert!((area - (20.0 + PI)).abs() < 0.2, "{area}");
    }

    #[test]
    fn vector_sprites_follow_layer_then_height() {
        let mut world = World::new();
        world.insert_resource(View2D {
            zoom: 10.0,
            ..Default::default()
        });
        let mut scene = VectorScene::default();
        let mesh = scene.add_mesh(VectorMesh::new());
        world.insert_resource(scene);
        for (layer, y) in [(3, 0.0), (0, 5.0), (0, -5.0), (0, 9000.0)] {
            let e = world.spawn();
            let m = glam::Mat4::from_translation(glam::Vec3::new(0.0, y, 0.0));
            world.insert(e, GlobalTransform(m));
            world.insert(e, VectorSprite::new(mesh).layer(layer));
        }
        gather_vectors(&mut world);
        let scene = world.resource::<VectorScene>().unwrap();
        let heights: Vec<f32> = scene.world.instances.iter().map(|i| i.pos[1]).collect();
        assert_eq!(heights, [-50.0, 50.0, 0.0]);
        let layers: Vec<i32> = scene.world.ops.iter().map(|o| o.layer).collect();
        assert_eq!(layers, [0, 3]);
    }

    #[test]
    fn layers_keep_paint_and_batches_in_order() {
        let mut scene = VectorScene::default();
        let mesh = scene.add_mesh(VectorMesh::new());
        scene
            .world
            .paint(|m| m.circle(Vec2::ZERO, 1.0, Color::WHITE));
        scene.world.batch(mesh, [VectorInstance::default(); 3]);
        scene.world.batch(mesh, []);
        scene.world.paint(|_| {});
        assert_eq!(scene.world.ops.len(), 2);
        scene.clear();
        assert_eq!(scene.world.instance_count(), 0);
        assert_eq!(scene.meshes.len(), 1);
    }
}
