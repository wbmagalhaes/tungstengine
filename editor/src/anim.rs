use glam::{EulerRot, Mat4, Quat, Vec3};
use uuid::Uuid;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tungstengine::animation::{Bezier, Curve, Ease, Shot, Tunable, Tunables, Wrap};
use tungstengine::color::Color;
use tungstengine::ecs::Children;
use tungstengine::ecs::prelude::*;
use tungstengine::input::{Input, KeyCode};
use tungstengine::render::d3::prelude::*;
use tungstengine::render::d3::{
    CameraView, Lighting, PostPass, RenderItem, Scene, SceneOverride, propagate_transforms,
};
use tungstengine::scene::{self, GameObjDef};
use tungstengine::ui::prelude::*;
use tungstengine::ui::{Icon, IconButton, LineIcon, NumberEdit, NumberField};

use tungstengine::ui::{
    CurveEdit, CurveEditor, DirTree, DirTreeState, ScrollView, Slider, Tabs, TextInput, fit_label,
    scan_dir,
};

const TOP: f32 = crate::shell::SHELL_H;
const PAD: f32 = 10.0;
const LIST_W: f32 = 250.0;
const SIDE_W: f32 = 400.0;
const ROW: f32 = 28.0;
const GAP: f32 = 6.0;
const SLIDER: f32 = 34.0;
const CANVAS_H: f32 = 230.0;
const PRESET_COLS: usize = 3;
const PICKER_H: f32 = 170.0;
const SEARCH_ID: u64 = 7301;
const Z: f32 = 20.0;
const FRAME_STEP: f32 = 1.0 / 60.0;
const COARSE_STEP: f32 = 0.1;
const SPEED_MIN: f32 = 0.1;
const SPEED_MAX: f32 = 2.0;
const SPEED_STEP: f32 = 0.05;
const ICON_W: f32 = 36.0;
const SPEED_W: f32 = 220.0;
const DURATION_W: f32 = 80.0;
const WRAP_W: f32 = 180.0;
const STAGE: Vec3 = Vec3::new(0.0, -1000.0, 0.0);
const ORBIT_SENS: f32 = 0.008;
const START_YAW: f32 = 0.6;
const START_PITCH: f32 = -0.3;
const FIT: f32 = 2.4;
const INSET: f32 = 150.0;
const PATH_STEPS: usize = 32;
const CARD_W: f32 = 220.0;
const CARD_H: f32 = 60.0;

pub const CAMERA_TARGET: &str = "camera";
pub const PREFAB_PREFIX: &str = "prefab:";
pub const SCENE_PREFIX: &str = "scene:";
pub const OBJECT_PREFIX: &str = "object:";
pub const UI_PREFIX: &str = "ui:";

pub type UiTargetFn = fn(&mut World, &mut UI, Rect, &UiPose);
pub type ObjectTargetFn = fn(&mut World) -> Option<Entity>;
pub type PostChannelFn = fn(&mut World, &Tunable, f32) -> Option<PostPass>;

#[derive(Resource, Default, Clone)]
pub struct PreviewTargets {
    ui: Vec<(&'static str, UiTargetFn)>,
    objects: Vec<(&'static str, ObjectTargetFn)>,
    posts: Vec<(&'static str, PostChannelFn)>,
}

impl PreviewTargets {
    pub fn ui(&mut self, name: &'static str, draw: UiTargetFn) -> &mut Self {
        self.ui.push((name, draw));
        self
    }

    pub fn object(&mut self, name: &'static str, spawn: ObjectTargetFn) -> &mut Self {
        self.objects.push((name, spawn));
        self
    }

    pub fn post(&mut self, name: &'static str, pass: PostChannelFn) -> &mut Self {
        self.posts.push((name, pass));
        self
    }
}

pub struct UiPose<'a> {
    pub tunable: &'a Tunable,
    pub t: f32,
}

impl UiPose<'_> {
    pub fn at(&self, channel: &str, t: f32) -> Option<f32> {
        channel_sum(self.tunable, channel, t)
    }

    pub fn offset(&self, t: f32) -> (f32, f32) {
        (
            self.at("ui.offset.x", t).unwrap_or(0.0),
            self.at("ui.offset.y", t).unwrap_or(0.0),
        )
    }

    pub fn opacity(&self, t: f32) -> f32 {
        self.at("ui.opacity", t).unwrap_or(1.0).clamp(0.0, 1.0)
    }

    pub fn width(&self, t: f32) -> Option<f32> {
        self.at("ui.width", t)
    }

    pub fn scale(&self, t: f32) -> f32 {
        self.at("ui.scale", t).unwrap_or(1.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    Object,
    Camera,
    Ui,
    View,
}

impl Need {
    fn label(self) -> &'static str {
        match self {
            Need::Object => "an object",
            Need::Camera => "the camera",
            Need::Ui => "a UI target",
            Need::View => "a 3D view (object or camera)",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Object,
    Camera,
    Ui,
}

pub fn target_kind(target: &str) -> Option<Kind> {
    if target == CAMERA_TARGET {
        Some(Kind::Camera)
    } else if target.starts_with(UI_PREFIX) {
        Some(Kind::Ui)
    } else if [PREFAB_PREFIX, SCENE_PREFIX, OBJECT_PREFIX]
        .iter()
        .any(|p| target.starts_with(p))
    {
        Some(Kind::Object)
    } else {
        None
    }
}

const TRANSFORM_CHANNELS: [&str; 10] = [
    "transform.position.x",
    "transform.position.y",
    "transform.position.z",
    "transform.rotation.x",
    "transform.rotation.y",
    "transform.rotation.z",
    "transform.scale",
    "transform.scale.x",
    "transform.scale.y",
    "transform.scale.z",
];
const UI_CHANNELS: [&str; 5] = [
    "ui.offset.x",
    "ui.offset.y",
    "ui.opacity",
    "ui.width",
    "ui.scale",
];

pub fn channel_need(targets: &PreviewTargets, channel: &str) -> Option<Need> {
    if TRANSFORM_CHANNELS.contains(&channel) {
        return Some(Need::Object);
    }
    if UI_CHANNELS.contains(&channel) {
        return Some(Need::Ui);
    }
    if channel == "camera.path" {
        return Some(Need::Camera);
    }
    if channel == "view.fade" {
        return Some(Need::View);
    }
    let post = channel.strip_prefix("post.")?;
    let name = post.split('.').next()?;
    targets
        .posts
        .iter()
        .any(|(n, _)| *n == name)
        .then_some(Need::View)
}

pub fn fits(need: Need, kind: Kind) -> bool {
    match need {
        Need::Object => kind == Kind::Object,
        Need::Camera => kind == Kind::Camera,
        Need::Ui => kind == Kind::Ui,
        Need::View => kind != Kind::Ui,
    }
}

pub fn problems(targets: &PreviewTargets, tunable: &Tunable, target: &str) -> Vec<String> {
    let Some(kind) = target_kind(target) else {
        return vec![format!("unknown target `{target}`")];
    };
    tunable
        .bindings
        .iter()
        .filter_map(|b| match channel_need(targets, &b.channel) {
            None => Some(format!("{}: unknown channel", b.channel)),
            Some(n) if !fits(n, kind) => Some(format!("{}: needs {}", b.channel, n.label())),
            Some(_) => None,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl Default for Pose {
    fn default() -> Self {
        Pose {
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
        }
    }
}

pub fn object_pose(tunable: &Tunable, t: f32) -> Pose {
    let mut p = Pose::default();
    let mut uniform = 1.0;
    for b in &tunable.bindings {
        let v = tunable.sample(b, t);
        match b.channel.as_str() {
            "transform.position.x" => p.position.x += v,
            "transform.position.y" => p.position.y += v,
            "transform.position.z" => p.position.z += v,
            "transform.rotation.x" => p.rotation.x += v,
            "transform.rotation.y" => p.rotation.y += v,
            "transform.rotation.z" => p.rotation.z += v,
            "transform.scale" => uniform *= v,
            "transform.scale.x" => p.scale.x *= v,
            "transform.scale.y" => p.scale.y *= v,
            "transform.scale.z" => p.scale.z *= v,
            _ => {}
        }
    }
    p.scale *= uniform;
    p
}

fn bezier(value: Option<&toml::Value>) -> Option<Bezier> {
    let points: [[f32; 3]; 4] = value?.clone().try_into().ok()?;
    let [a, b, c, d] = points.map(Vec3::from_array);
    Some(Bezier::new(a, b, c, d))
}

pub fn camera_shot(tunable: &Tunable) -> Option<Shot> {
    let path = bezier(tunable.data.get("path"))?;
    let look = bezier(tunable.data.get("look"))?;
    let get = |k: &str, d: f32| tunable.get(k).unwrap_or(d);
    let fov = std::f32::consts::FRAC_PI_4;
    Some(
        Shot::new(path, look, 1.0)
            .fov(get("fov_from", fov), get("fov_to", fov))
            .roll(get("roll_from", 0.0), get("roll_to", 0.0))
            .curve(Curve::Ease(Ease::Linear)),
    )
}

fn channel_sum(tunable: &Tunable, channel: &str, t: f32) -> Option<f32> {
    tunable
        .bindings
        .iter()
        .filter(|b| b.channel == channel)
        .map(|b| tunable.sample(b, t))
        .reduce(|a, b| a + b)
}

#[derive(Clone, Copy)]
struct Stage {
    root: Entity,
    center: Vec3,
    radius: f32,
}

#[derive(Resource)]
pub struct AnimEditor {
    picked: Option<String>,
    curve: usize,
    edit: CurveEdit,
    time: f32,
    playing: bool,
    once: bool,
    looping: bool,
    speed: f32,
    status: Option<String>,
    search: String,
    picking: bool,
    list: DirTreeState,
    picker: DirTreeState,
    side_scroll: (f32, f32),
    duration_edit: NumberEdit,
    stage: Option<(String, Option<Stage>)>,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    drag: Option<(f32, f32)>,
}

impl Default for AnimEditor {
    fn default() -> Self {
        AnimEditor {
            picked: None,
            curve: 0,
            edit: CurveEdit::default(),
            time: 0.0,
            playing: true,
            once: false,
            looping: true,
            speed: 1.0,
            status: None,
            search: String::new(),
            picking: false,
            list: DirTreeState::default(),
            picker: DirTreeState::default(),
            side_scroll: (0.0, 0.0),
            duration_edit: NumberEdit::default(),
            stage: None,
            yaw: START_YAW,
            pitch: START_PITCH,
            zoom: 1.0,
            drag: None,
        }
    }
}

fn subtree(world: &World, root: Entity) -> Vec<Entity> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        if let Some(c) = world.get::<Children>(e) {
            stack.extend(c.0.iter().copied());
        }
        out.push(e);
    }
    out
}

fn despawn_tree(world: &mut World, root: Entity) {
    for e in subtree(world, root) {
        world.despawn(e);
    }
}

fn items_of(world: &World, root: Entity) -> Vec<RenderItem> {
    let mut items = Vec::new();
    for e in subtree(world, root) {
        let (Some(g), Some(r)) = (world.get::<GlobalTransform>(e), world.get::<Renderer>(e)) else {
            continue;
        };
        let model = g.matrix();
        for s in &r.slots {
            let m = s.material;
            items.push(RenderItem {
                mesh: s.mesh,
                model,
                color: m.color,
                shader: m.shader,
                faces: m.faces,
                metallic: m.metallic,
                roughness: m.roughness,
                uv_offset: m.uv_offset,
                uv_scale: m.uv_scale,
                params: m.params,
                layer: m.layer,
                blend: m.blend,
                emissive: m.emissive,
                cast_shadows: r.cast_shadows,
                outline_occlude: r.outline_occlude,
                cell: 0,
                visible: true,
            });
        }
    }
    items
}

fn bounds(world: &World, items: &[RenderItem]) -> (Vec3, f32) {
    let Ok(meshes) = world.resource::<MeshRegistry>() else {
        return (STAGE, 1.0);
    };
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for it in items {
        if let Some((c, r)) = meshes.bounds(it.mesh) {
            let scale = it
                .model
                .x_axis
                .truncate()
                .length()
                .max(it.model.y_axis.truncate().length());
            let c = it.model.transform_point3(c);
            lo = lo.min(c - Vec3::splat(r * scale));
            hi = hi.max(c + Vec3::splat(r * scale));
        }
    }
    if lo.x > hi.x {
        return (STAGE, 1.0);
    }
    ((lo + hi) * 0.5, ((hi - lo).length() * 0.5).max(0.05))
}

fn spawn_target(world: &mut World, target: &str) -> Option<Entity> {
    if let Some(key) = target.strip_prefix(PREFAB_PREFIX) {
        let id = world.resource::<scene::Prefabs>().ok()?.id_of(key)?;
        let def = GameObjDef::instance(Some(id), None, Vec3::ZERO, Vec3::ZERO, Vec3::ONE);
        return scene::spawn_object(world, &def);
    }
    if let Some(id) = target.strip_prefix(SCENE_PREFIX) {
        let id = Uuid::parse_str(id).ok()?;
        let mut def = crate::scene::scene_object(world, id)?;
        def.set_transform(Vec3::ZERO, Vec3::ZERO, Vec3::ONE);
        return scene::spawn_object(world, &def);
    }
    let name = target.strip_prefix(OBJECT_PREFIX)?;
    let spawn = world
        .resource::<PreviewTargets>()
        .ok()?
        .objects
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, f)| *f)?;
    spawn(world)
}

fn place(world: &mut World, root: Entity, pose: Pose) {
    let rot = Quat::from_euler(
        EulerRot::YXZ,
        pose.rotation.y,
        pose.rotation.x,
        pose.rotation.z,
    );
    if world.get::<Transform>(root).is_none() {
        world.insert(root, Transform::default());
    }
    if let Some(t) = world.get_mut::<Transform>(root) {
        t.position = STAGE + pose.position;
        t.rotation = rot;
        t.scale = pose.scale;
    }
    propagate_transforms(world);
}

fn ensure_stage(world: &mut World, target: &str) -> Option<Stage> {
    let current = world.resource::<AnimEditor>().ok()?.stage.clone();
    if let Some((t, s)) = &current
        && t == target
    {
        return *s;
    }
    if let Some((_, Some(old))) = current {
        despawn_tree(world, old.root);
    }
    let stage = spawn_target(world, target).map(|root| {
        place(world, root, Pose::default());
        let (center, radius) = bounds(world, &items_of(world, root));
        Stage {
            root,
            center,
            radius,
        }
    });
    if let Ok(ed) = world.resource_mut::<AnimEditor>() {
        ed.stage = Some((target.to_string(), stage));
    }
    stage
}

pub fn framed_camera(screen: (f32, f32), rect: Rect, rot: Quat, eye: Vec3, fov: f32) -> CameraView {
    let (w, h) = (screen.0.max(1.0), screen.1.max(1.0));
    let half = (fov * 0.5).tan();
    let wide = 2.0 * (half * h / rect.h.max(1.0)).atan();
    let half_wide = (wide * 0.5).tan();
    let nx = (rect.x + rect.w * 0.5) / w * 2.0 - 1.0;
    let ny = 1.0 - (rect.y + rect.h * 0.5) / h * 2.0;
    let yaw = (nx * half_wide * w / h).atan();
    let pitch = (ny * half_wide).atan();
    let turn = rot * Quat::from_euler(EulerRot::YXZ, yaw, -pitch, 0.0);
    CameraView {
        world: Mat4::from_rotation_translation(turn, eye),
        fov: wide,
        near: 0.05,
        far: 400.0,
    }
}

fn post_passes(world: &mut World, tunable: &Tunable, t: f32) -> Vec<PostPass> {
    let posts = world
        .resource::<PreviewTargets>()
        .map(|p| p.posts.clone())
        .unwrap_or_default();
    let mut out = Vec::new();
    for b in &tunable.bindings {
        let Some(rest) = b.channel.strip_prefix("post.") else {
            continue;
        };
        let name = rest.split('.').next().unwrap_or_default();
        if let Some((_, f)) = posts.iter().find(|(n, _)| *n == name)
            && let Some(pass) = f(world, tunable, tunable.sample(b, t))
        {
            out.push(pass);
        }
    }
    out
}

fn orbit(world: &mut World, ui: &UI, view: Rect) {
    let wheel = world.resource::<Input>().map_or(0.0, |i| i.scroll());
    let Ok(ed) = world.resource_mut::<AnimEditor>() else {
        return;
    };
    let inside = view.contains(ui.cursor);
    if inside && wheel != 0.0 {
        ed.zoom = (ed.zoom * (1.0 - wheel * 0.1)).clamp(0.2, 8.0);
    }
    if inside && ui.pointer_pressed() {
        ed.drag = Some(ui.cursor);
    }
    if !ui.pressed {
        ed.drag = None;
    }
    if let Some(last) = ed.drag {
        ed.yaw -= (ui.cursor.0 - last.0) * ORBIT_SENS;
        ed.pitch = (ed.pitch - (ui.cursor.1 - last.1) * ORBIT_SENS).clamp(-1.5, 1.5);
        ed.drag = Some(ui.cursor);
    }
}

fn fade(ui: &mut UI, view: Rect, tunable: &Tunable, t: f32) {
    if let Some(v) = channel_sum(tunable, "view.fade", t) {
        ui.fill(
            view.with_z(Z - 1.0),
            Color::BLACK.with_alpha(v.clamp(0.0, 1.0)),
        );
    }
}

fn object_preview(
    world: &mut World,
    ui: &mut UI,
    view: Rect,
    tunable: &Tunable,
    t: f32,
    stage: Stage,
) {
    orbit(world, ui, view);
    place(world, stage.root, object_pose(tunable, t));
    let (yaw, pitch, zoom) = world
        .resource::<AnimEditor>()
        .map_or((START_YAW, START_PITCH, 1.0), |e| (e.yaw, e.pitch, e.zoom));
    let rot = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
    let fov = 0.8;
    let dist = stage.radius * FIT * zoom / (fov * 0.5f32).tan();
    let eye = stage.center + rot * Vec3::new(0.0, 0.0, dist);
    let lighting = world.resource::<Lighting>().copied().unwrap_or_default();
    let items = items_of(world, stage.root);
    let mut camera = framed_camera((ui.width, ui.height), view, rot, eye, fov);
    camera.near = dist * 0.01;
    camera.far = dist * 100.0;
    let post = post_passes(world, tunable, t);
    let scene = Scene {
        camera,
        items,
        lighting: Lighting {
            sun_dir: rot * Vec3::new(0.45, 0.7, 1.0),
            ..lighting
        },
        time: world.resource::<Time>().map_or(0.0, |t| t.elapsed),
        post: post.into(),
        ..Default::default()
    };
    world.insert_resource(SceneOverride(Some(scene)));
    fade(ui, view, tunable, t);
}

fn path_inset(ui: &mut UI, r: Rect, shot: &Shot, k: f32, axes: (usize, usize), title: &str) {
    let th = ui.theme;
    ui.fill(r.with_z(Z - 0.5), th.panel_bg.with_alpha(0.85));
    ui.label(r.x + 4.0, r.y + 2.0, title, th.label, 12.0, Z - 0.4);
    let pts = |b: &Bezier| -> Vec<Vec3> {
        (0..=PATH_STEPS)
            .map(|i| b.at(i as f32 / PATH_STEPS as f32))
            .collect()
    };
    let path = pts(&shot.path);
    let look = pts(&shot.look);
    let get = |v: Vec3, a: usize| v.to_array()[a];
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for v in path.iter().chain(look.iter()) {
        lo = (lo.0.min(get(*v, axes.0)), lo.1.min(get(*v, axes.1)));
        hi = (hi.0.max(get(*v, axes.0)), hi.1.max(get(*v, axes.1)));
    }
    let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(0.1);
    let inner = Rect::new(r.x + 8.0, r.y + 18.0, r.w - 16.0, r.h - 26.0);
    let to = |v: Vec3| {
        let a = (get(v, axes.0) - lo.0) / span;
        let b = (get(v, axes.1) - lo.1) / span;
        (inner.x + a * inner.w, inner.y + inner.h - b * inner.h)
    };
    for (line, color) in [(&path, th.value), (&look, th.accent)] {
        for w in line.windows(2) {
            ui.line_z(to(w[0]), to(w[1]), color, 1.5, Z - 0.3);
        }
    }
    let (at, aim) = (to(shot.path.at(k)), to(shot.look.at(k)));
    ui.line_z(at, aim, th.danger, 1.0, Z - 0.3);
    ui.fill(
        Rect::new(at.0 - 3.0, at.1 - 3.0, 6.0, 6.0).with_z(Z - 0.2),
        th.danger,
    );
}

fn camera_preview(world: &mut World, ui: &mut UI, view: Rect, tunable: &Tunable, t: f32) {
    let mut scene = tungstengine::runtime::d3::gather_scene(world);
    let shot = camera_shot(tunable);
    let k = channel_sum(tunable, "camera.path", t);
    let (rot, eye, fov) = match (&shot, k) {
        (Some(s), Some(k)) => {
            let (at, rot, fov) = s.pose(k);
            (rot, at, fov)
        }
        _ => {
            let (_, rot, eye) = scene.camera.world.to_scale_rotation_translation();
            (rot, eye, scene.camera.fov)
        }
    };
    scene.camera = framed_camera((ui.width, ui.height), view, rot, eye, fov);
    scene.post = post_passes(world, tunable, t).into();
    world.insert_resource(SceneOverride(Some(scene)));
    fade(ui, view, tunable, t);
    if let (Some(s), Some(k)) = (shot, k) {
        let size = INSET.min(view.w * 0.3);
        let top = Rect::new(view.x + 8.0, view.y + view.h - size - 8.0, size, size);
        let side = Rect::new(top.x + size + 8.0, top.y, size, size);
        path_inset(ui, top, &s, k, (0, 2), "top");
        path_inset(ui, side, &s, k, (2, 1), "side");
    }
}

fn ui_preview(world: &mut World, ui: &mut UI, view: Rect, tunable: &Tunable, t: f32, target: &str) {
    ui.fill(view.with_z(Z - 2.0), ui.theme.field_bg);
    let name = target.strip_prefix(UI_PREFIX).unwrap_or_default();
    let draw = world
        .resource::<PreviewTargets>()
        .ok()
        .and_then(|p| p.ui.iter().find(|(n, _)| *n == name).map(|(_, f)| *f));
    let pose = UiPose { tunable, t };
    ui.push_clip(view);
    match draw {
        Some(f) => f(world, ui, view, &pose),
        None => sample_card(ui, view, &pose),
    }
    ui.pop_clip();
}

fn sample_card(ui: &mut UI, view: Rect, pose: &UiPose) {
    let (dx, dy) = pose.offset(pose.t);
    let s = pose.scale(pose.t);
    let w = pose.width(pose.t).map_or(CARD_W, |k| CARD_W * k) * s;
    let r = Rect::new(
        view.x + (view.w - CARD_W) * 0.5 + dx,
        view.y + (view.h - CARD_H) * 0.5 + dy,
        w,
        CARD_H * s,
    );
    let color = ui.theme.button_bg.with_alpha(pose.opacity(pose.t));
    ui.fill(r.with_z(Z - 1.0), color);
}

fn all_targets(world: &World) -> Vec<(PathBuf, String)> {
    let mut out = vec![(PathBuf::from("camera"), CAMERA_TARGET.to_string())];
    if let Ok(p) = world.resource::<PreviewTargets>() {
        out.extend(
            p.ui.iter()
                .map(|(n, _)| (Path::new("ui").join(n), format!("{UI_PREFIX}{n}"))),
        );
        out.extend(
            p.objects
                .iter()
                .map(|(n, _)| (Path::new("object").join(n), format!("{OBJECT_PREFIX}{n}"))),
        );
    }
    out.extend(
        crate::scene::scene_objects(world)
            .into_iter()
            .map(|(id, name)| {
                (
                    Path::new("scene").join(format!("{name} {id}")),
                    format!("{SCENE_PREFIX}{id}"),
                )
            }),
    );
    let root = Path::new(crate::scene::PREFABS_DIR);
    for p in scan_dir(root, Some("toml")) {
        let rel = p.strip_prefix(root).unwrap_or(&p).to_path_buf();
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            out.push((
                Path::new("prefab").join(rel),
                format!("{PREFAB_PREFIX}{stem}"),
            ));
        }
    }
    out
}

struct Areas {
    list: Rect,
    view: Rect,
    transport: Rect,
    curve_tabs: Rect,
    canvas: Rect,
    picker: Rect,
    side: Rect,
}

fn areas(ui: &UI) -> Areas {
    let (w, h) = (ui.width, ui.height);
    let mid_x = LIST_W + PAD * 2.0;
    let mid_w = (w - mid_x - SIDE_W - PAD * 2.0).max(120.0);
    let side_x = mid_x + mid_w + PAD;
    let canvas_y = h - CANVAS_H - PAD;
    let curve_tabs = Rect::new(mid_x, canvas_y - ROW - GAP, mid_w, ROW).with_z(Z);
    let transport = Rect::new(mid_x, curve_tabs.y - ROW - GAP, mid_w, ROW).with_z(Z);
    let top = TOP + PAD;
    let picker_h = PICKER_H + ROW * 3.0 + GAP * 3.0;
    let side_y = top + picker_h + GAP;
    Areas {
        list: Rect::new(PAD, top, LIST_W, h - top - PAD).with_z(Z),
        view: Rect::new(mid_x, top, mid_w, (transport.y - GAP - top).max(60.0)),
        transport,
        curve_tabs,
        canvas: Rect::new(mid_x, canvas_y, mid_w, CANVAS_H).with_z(Z),
        picker: Rect::new(side_x, top, SIDE_W, picker_h).with_z(Z),
        side: Rect::new(side_x, side_y, SIDE_W, h - side_y - PAD).with_z(Z),
    }
}

fn backdrop(ui: &mut UI, a: &Areas) {
    let bg = ui.theme.panel_bg;
    let (w, h) = (ui.width, ui.height);
    let v = a.view;
    for r in [
        Rect::new(0.0, 0.0, w, v.y),
        Rect::new(0.0, v.y + v.h, w, h - v.y - v.h),
        Rect::new(0.0, v.y, v.x, v.h),
        Rect::new(v.x + v.w, v.y, w - v.x - v.w, v.h),
    ] {
        ui.fill(r.with_z(Z - 0.5), bg);
    }
}

#[derive(Clone)]
enum Edit {
    Pick(String),
    Target(String),
    CurveTab(usize),
    Ease(Ease),
    RemovePoint,
    SmoothPoint,
    Bake,
    Play,
    Stop,
    Step(f32),
    Loop,
    PlayOnce,
    Wrap(Wrap),
    WholeCurve,
    Speed(f32),
    Duration(f32),
    Save,
    Revert,
    Default,
    Picking,
}

struct Transport {
    playing: bool,
    looping: bool,
    time: f32,
    seconds: f32,
    range: (f32, f32),
    editable: bool,
    frame_step: f32,
}

fn transport(
    ui: &mut UI,
    a: &Areas,
    t: Transport,
    speed: &mut f32,
    duration_edit: &mut NumberEdit,
    edits: &mut Vec<Edit>,
) {
    let Transport {
        playing,
        looping,
        time,
        seconds,
        range,
        editable,
        frame_step,
    } = t;
    let r = a.transport;
    let play = if playing {
        LineIcon::Pause
    } else {
        LineIcon::Play
    };
    let buttons = [
        (LineIcon::Stop, "anim-stop", Edit::Stop),
        (
            LineIcon::StepBack,
            "anim-step-back",
            Edit::Step(-frame_step),
        ),
        (play, "anim-play", Edit::Play),
        (LineIcon::PlayOnce, "anim-play-once", Edit::PlayOnce),
        (
            LineIcon::StepForward,
            "anim-step-fwd",
            Edit::Step(frame_step),
        ),
    ];
    let mut x = r.x;
    for (icon, id, op) in buttons {
        let b = Rect::new(x, r.y, ICON_W, r.h).with_z(Z + 0.1);
        if ui.add(IconButton::new(b, Icon::Line(icon), id)).clicked() {
            edits.push(op);
        }
        x += ICON_W + GAP;
    }
    let font = ui.theme.font_size;
    let label = ui.theme.label;
    let ty = r.y + (r.h - font) / 2.0;
    let now = format!("{:.2} s /", time * seconds);
    ui.label(x + GAP, ty, &now, label, font, Z + 0.1);
    let fx = x + GAP * 2.0 + ui.text_width(font, &now);
    if editable {
        let field = Rect::new(fx, r.y, DURATION_W, r.h).with_z(Z + 0.1);
        let mut value = seconds;
        if ui.add(
            NumberField::new(field, "anim-duration", &mut value, duration_edit)
                .range(range.0, range.1)
                .per_px(0.01),
        ) {
            edits.push(Edit::Duration(value));
        }
        ui.label(fx + DURATION_W + GAP, ty, "s", label, font, Z + 0.1);
    } else {
        let text = format!("{seconds:.2} s");
        ui.label(fx, ty, &text, label, font, Z + 0.1);
    }
    let mut right = r.x + r.w - SPEED_W;
    let speed_rect = Rect::new(right, r.y, SPEED_W, r.h).with_z(Z + 0.1);
    let mut value = *speed;
    let shown = format!("{value:.2}x");
    Slider::new(&mut value, speed_rect, "anim-speed")
        .range(SPEED_MIN, SPEED_MAX)
        .label("speed")
        .readout(&shown)
        .render(ui);
    let snapped = (value / SPEED_STEP).round() * SPEED_STEP;
    if (snapped - *speed).abs() > f32::EPSILON {
        edits.push(Edit::Speed(snapped));
        *speed = snapped;
    }
    right -= ICON_W + GAP;
    let loop_rect = Rect::new(right, r.y, ICON_W, r.h).with_z(Z + 0.1);
    if looping {
        ui.fill_round(
            loop_rect.with_z(Z + 0.05),
            ui.theme.accent.with_alpha(0.35),
            ui.theme.border_radius,
        );
    }
    if ui
        .add(IconButton::new(
            loop_rect,
            Icon::Line(LineIcon::Loop),
            "anim-loop",
        ))
        .clicked()
    {
        edits.push(Edit::Loop);
    }
}

fn apply_point_edit(curve: &mut Curve, edit: &mut CurveEdit, op: &Edit) {
    let mut keys = curve.key_list();
    match (op, edit.selected) {
        (Edit::RemovePoint, Some(i)) if i > 0 && i + 1 < keys.len() => {
            keys.remove(i);
            *curve = curve.with_keys(&keys);
            edit.reset();
        }
        (Edit::SmoothPoint, Some(i)) => {
            if let Some(k) = keys.get_mut(i) {
                let s = (k.tin + k.tout) * 0.5;
                k.tin = s;
                k.tout = s;
            }
            *curve = curve.with_keys(&keys);
        }
        (Edit::Bake, _) => *curve = curve.baked(),
        _ => {}
    }
}

fn no_animations(ui: &mut UI, a: &Areas) {
    let color = ui.theme.label;
    ui.label(
        a.view.x,
        a.view.y,
        "no animations registered",
        color,
        16.0,
        Z,
    );
}

pub fn frame(world: &mut World, ui: &mut UI) {
    crate::tools::review::release(world);
    if world.resource::<AnimEditor>().is_err() {
        world.insert_resource(AnimEditor::default());
    }
    let a = areas(ui);
    backdrop(ui, &a);
    let Ok(tunables) = world.resource::<Tunables>() else {
        return no_animations(ui, &a);
    };
    if tunables.entries().is_empty() {
        return no_animations(ui, &a);
    }
    let Ok(ed) = world.resource::<AnimEditor>() else {
        return;
    };
    let anim_root = PathBuf::from(tunables.dir());
    let listed: Vec<(String, PathBuf, String)> = tunables
        .entries()
        .iter()
        .map(|t| {
            let mark = if tunables.is_saved(&t.name) { "" } else { " *" };
            (
                t.name.clone(),
                tunables.path_for(&t.name),
                format!("{}{mark}", t.label),
            )
        })
        .collect();
    let Some(name) = ed
        .picked
        .clone()
        .filter(|p| listed.iter().any(|(n, _, _)| n == p))
        .or_else(|| listed.first().map(|(n, _, _)| n.clone()))
    else {
        return;
    };
    let Some(original) = tunables.find(&name).cloned() else {
        return;
    };
    let linked_seconds = tunables.seconds(&name);
    let linked_range = tunables.duration_range(&name);
    let is_saved = tunables.is_saved(&name);
    let is_default = tunables.is_default(&name);
    let mut entry = original.clone();
    let mut curve_ix = ed.curve.min(entry.curves.len().saturating_sub(1));
    let mut edit = ed.edit.clone();
    let mut time = ed.time;
    let mut playing = ed.playing;
    let mut once = ed.once;
    let mut picking = ed.picking;
    let mut search = ed.search.clone();
    let mut status = ed.status.clone();
    let mut list = ed.list.clone();
    let mut picker = ed.picker.clone();
    let mut side_scroll = ed.side_scroll;
    let mut duration_edit = ed.duration_edit.clone();
    let targets_list = all_targets(world);
    let target = entry
        .preview_target()
        .unwrap_or_else(|| CAMERA_TARGET.to_string());
    let mut edits: Vec<Edit> = Vec::new();

    let font = ui.theme.font_size;
    let files: Vec<PathBuf> = listed.iter().map(|(_, p, _)| p.clone()).collect();
    let labels: HashMap<PathBuf, String> = listed
        .iter()
        .map(|(_, p, l)| (p.clone(), l.clone()))
        .collect();
    let current_file = listed
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, p, _)| p.clone());
    let label_of = |p: &Path| labels.get(p).cloned();
    if let Some(path) = ui.add(
        DirTree::new(a.list, "anim-list", &anim_root, &files, &mut list)
            .selected(current_file.as_deref())
            .label(&label_of),
    ) && let Some((n, _, _)) = listed.iter().find(|(_, p, _)| *p == path)
    {
        edits.push(Edit::Pick(n.clone()));
    }

    let linked = entry.duration.as_ref().is_some_and(|d| d.tunable.is_some());
    let (seconds, seconds_range) = if linked {
        (
            linked_seconds.unwrap_or(1.0),
            linked_range.unwrap_or((0.05, 60.0)),
        )
    } else {
        let range = entry
            .duration
            .as_ref()
            .and_then(|d| {
                let p = entry.params.iter().find(|(k, _)| *k == d.key)?.1;
                let (a, b) = (d.seconds(p.min), d.seconds(p.max));
                Some((a.min(b), a.max(b)))
            })
            .unwrap_or((0.05, 60.0));
        (entry.preview_seconds(), range)
    };
    let mut looping = ed.looping;
    let mut speed = ed.speed;
    if playing && !edit.scrubbing() {
        time += ui.dt() * speed / seconds;
        if time >= 1.0 {
            if looping && !once {
                time %= 1.0;
            } else {
                time = 1.0;
                playing = false;
                once = false;
            }
        }
    }
    let frame_step = FRAME_STEP / seconds;
    if !ui.has_focus()
        && let Ok(input) = world.resource::<Input>()
    {
        let coarse = input.key_held(KeyCode::ShiftLeft) || input.key_held(KeyCode::ShiftRight);
        let step = if coarse { COARSE_STEP } else { frame_step };
        if input.key_pressed(KeyCode::Enter) || input.key_pressed(KeyCode::NumpadEnter) {
            edits.push(Edit::PlayOnce);
        }
        if input.key_pressed(KeyCode::Space) {
            edits.push(Edit::Play);
        }
        if input.key_pressed(KeyCode::ArrowLeft) {
            edits.push(Edit::Step(-step));
        }
        if input.key_pressed(KeyCode::ArrowRight) {
            edits.push(Edit::Step(step));
        }
        if input.key_pressed(KeyCode::Home) {
            edits.push(Edit::Stop);
        }
    }
    transport(
        ui,
        &a,
        Transport {
            playing,
            looping,
            time,
            seconds,
            range: seconds_range,
            editable: entry.duration.is_some(),
            frame_step,
        },
        &mut speed,
        &mut duration_edit,
        &mut edits,
    );

    if !entry.curves.is_empty() {
        let keys: Vec<&str> = entry.curves.iter().map(|(k, _)| k.as_str()).collect();
        let tabs_rect = Rect::new(
            a.curve_tabs.x,
            a.curve_tabs.y,
            a.curve_tabs.w - WRAP_W - GAP,
            a.curve_tabs.h,
        )
        .with_z(a.curve_tabs.z);
        let w = (tabs_rect.w / keys.len() as f32).min(160.0);
        let wraps: Vec<&str> = Wrap::ALL.iter().map(|w| w.name()).collect();
        let wrap_now = entry.curves[curve_ix].1.wrap();
        let wrap_rect = Rect::new(
            a.curve_tabs.x + a.curve_tabs.w - WRAP_W,
            a.curve_tabs.y,
            WRAP_W,
            a.curve_tabs.h,
        )
        .with_z(a.curve_tabs.z);
        if let Some(i) = ui.add(
            Tabs::new(wrap_rect, &wraps)
                .selected(Wrap::ALL.iter().position(|w| *w == wrap_now).unwrap_or(0))
                .width(WRAP_W / wraps.len() as f32)
                .id(("anim-wrap", &name)),
        ) && Wrap::ALL[i] != wrap_now
        {
            edits.push(Edit::Wrap(Wrap::ALL[i]));
        }
        if let Some(i) = ui.add(
            Tabs::new(tabs_rect, &keys)
                .selected(curve_ix)
                .width(w)
                .id(("anim-curves", &name)),
        ) && i != curve_ix
        {
            edits.push(Edit::CurveTab(i));
        }
        let mut curve = entry.curves[curve_ix].1;
        ui.add(CurveEditor::new(a.canvas, &mut curve, &mut edit, &mut time).seconds(seconds));
        entry.curves[curve_ix].1 = curve;
    }

    let missing = {
        let fallback = PreviewTargets::default();
        let targets = world.resource::<PreviewTargets>().unwrap_or(&fallback);
        problems(targets, &entry, &target)
    };

    let target_files: Vec<PathBuf> = targets_list.iter().map(|(p, _)| p.clone()).collect();
    let current_target = targets_list
        .iter()
        .find(|(_, id)| *id == target)
        .map(|(p, _)| p.clone());
    let heading = fit_label(ui, font, &format!("Preview: {target}"), a.picker.w);
    ui.column(a.picker, GAP, |n| {
        n.text(&heading);
        let r = n.next(ROW).with_z(Z + 0.1);
        n.ui()
            .add(TextInput::new(r, SEARCH_ID, &mut search).placeholder("search targets"));
        let r = n.next(ROW).with_z(Z + 0.1);
        let label = if picking {
            "Click an object in the view"
        } else {
            "Pick in scene"
        };
        if n.ui()
            .add(Button::new(r, label).id("anim-pick-scene"))
            .clicked()
        {
            edits.push(Edit::Picking);
        }
        let r = n.next(PICKER_H).with_z(Z + 0.1);
        let picked = n.ui().add(
            DirTree::new(r, "anim-targets", Path::new(""), &target_files, &mut picker)
                .selected(current_target.as_deref())
                .search(&search),
        );
        if let Some(p) = picked
            && let Some((_, id)) = targets_list.iter().find(|(q, _)| *q == p)
        {
            edits.push(Edit::Target(id.clone()));
        }
    });

    let current = entry.curves.get(curve_ix).map(|(_, c)| *c);
    let side_w = a.side.w - 12.0;
    let note = entry.note.clone();
    let title = entry.label.clone();
    let key = entry.name.clone();
    let selected = edit.selected;
    let spans = edit.spans.clone();
    let status_text = status.clone();
    ui.add(ScrollView::new(
        a.side,
        ("anim-side", &name),
        &mut side_scroll,
        |ui, origin| {
            let body = Rect::new(origin.0, origin.1, side_w, 10_000.0).with_z(Z + 0.1);
            ui.column(body, GAP, |n| {
                n.text(&title);
                n.text(&key);
                if let Some(note) = &note {
                    n.text(note);
                }
                for p in &missing {
                    n.text(&format!("missing: {p}"));
                }
                if let Some(curve) = current {
                    let target = if spans.is_empty() {
                        "Presets: whole curve".to_string()
                    } else {
                        format!("Presets: {} selected span(s)", spans.len())
                    };
                    let [label_rect, whole_rect] = n.next(ROW).split_h::<2>(GAP);
                    let font = n.ui().theme.font_size;
                    let fg = n.ui().theme.label;
                    n.ui().label(label_rect.x, label_rect.y + (ROW - font) / 2.0, &target, fg, font, Z + 0.2);
                    if n
                        .ui()
                        .add(
                            Button::new(whole_rect.with_z(Z + 0.2), "Whole curve")
                                .id("anim-whole")
                                .enabled(!spans.is_empty()),
                        )
                        .clicked()
                    {
                        edits.push(Edit::WholeCurve);
                    }
                    for chunk in Ease::ALL.chunks(PRESET_COLS) {
                        let r = n.next(ROW);
                        let w = (r.w - GAP * (PRESET_COLS - 1) as f32) / PRESET_COLS as f32;
                        for (i, ease) in chunk.iter().enumerate() {
                            let rr = Rect::new(r.x + i as f32 * (w + GAP), r.y, w, r.h)
                                .with_z(Z + 0.2);
                            let on = spans.is_empty() && curve == Curve::Ease(*ease);
                            if n.ui()
                                .add(
                                    Button::new(rr, ease.name())
                                        .id(("anim-ease", ease.name()))
                                        .enabled(!on),
                                )
                                .clicked()
                            {
                                edits.push(Edit::Ease(*ease));
                            }
                        }
                    }
                    let keys = curve.key_list();
                    let removable = selected.is_some_and(|i| i > 0 && i + 1 < keys.len());
                    let [b1, b2, b3] = n.next(ROW).split_h::<3>(GAP);
                    for (r, label, id, on, op) in [
                        (b1, "Remove point", "anim-remove", removable, Edit::RemovePoint),
                        (b2, "Smooth point", "anim-smooth", selected.is_some(), Edit::SmoothPoint),
                        (b3, "Edit points", "anim-bake", matches!(curve, Curve::Ease(_)), Edit::Bake),
                    ] {
                        if n.ui()
                            .add(Button::new(r.with_z(Z + 0.2), label).id(id).enabled(on))
                            .clicked()
                        {
                            edits.push(op);
                        }
                    }
                    n.text("Click the graph to add a point. Drag points and handles. Drag the ruler under the graph to scrub.");
                }
                let duration_key = entry.duration_key().map(str::to_string);
                for (k, p) in entry.params.iter_mut() {
                    if duration_key.as_deref() == Some(k.as_str()) {
                        continue;
                    }
                    let r = n.next(SLIDER).with_z(Z + 0.2);
                    let shown = format!("{:.3}", p.value);
                    let (min, max) = (p.min, p.max);
                    Slider::new(&mut p.value, r, ("anim-param", &key, k.as_str()))
                        .range(min, max)
                        .label(k)
                        .readout(&shown)
                        .render(n.ui());
                }
                let [b2, b3, b4] = n.next(ROW).split_h::<3>(GAP);
                for (r, label, id, on, op) in [
                    (b2, "Save", "anim-save", !is_saved, Edit::Save),
                    (b3, "Revert", "anim-revert", !is_saved, Edit::Revert),
                    (b4, "Default", "anim-default", !is_default, Edit::Default),
                ] {
                    if n.ui()
                        .add(Button::new(r.with_z(Z + 0.2), label).id(id).enabled(on))
                        .clicked()
                    {
                        edits.push(op);
                    }
                }
                n.text(if is_saved { "saved" } else { "not saved" });
                if let Some(s) = &status_text {
                    n.text(s);
                }
                let end = n.next(0.0);
                (origin.0 + side_w, end.y)
            })
        },
    ));

    let mut picked = Some(name.clone());
    let (mut save, mut revert, mut reset) = (false, false, false);
    let mut set_linked = None;
    for e in edits {
        match e {
            Edit::Pick(n) => {
                picked = Some(n);
                curve_ix = 0;
                edit.reset();
                time = 0.0;
            }
            Edit::CurveTab(i) => {
                curve_ix = i;
                edit.reset();
            }
            Edit::Target(t) => {
                entry.set_preview_target(&t);
                picking = false;
            }
            Edit::Picking => picking = !picking,
            Edit::Ease(ease) => {
                if let Some(c) = entry.curves.get_mut(curve_ix) {
                    if edit.spans.is_empty() {
                        c.1 = c.1.with_ease(ease);
                        edit.reset();
                    } else {
                        for (from, to) in edit.spans.clone() {
                            c.1 = c.1.with_ease_span(from, to, ease);
                        }
                        edit.selected = None;
                    }
                }
            }
            Edit::Wrap(w) => {
                if let Some(c) = entry.curves.get_mut(curve_ix) {
                    c.1 = c.1.with_wrap(w);
                }
                edit.reset();
            }
            Edit::WholeCurve => {
                edit.spans.clear();
                edit.selected = None;
            }
            Edit::RemovePoint | Edit::SmoothPoint | Edit::Bake => {
                if let Some(c) = entry.curves.get_mut(curve_ix) {
                    apply_point_edit(&mut c.1, &mut edit, &e);
                }
            }
            Edit::Play => {
                if !playing && time >= 1.0 {
                    time = 0.0;
                }
                playing = !playing;
                once = false;
            }
            Edit::PlayOnce => {
                time = 0.0;
                playing = true;
                once = true;
            }
            Edit::Stop => {
                playing = false;
                once = false;
                time = 0.0;
            }
            Edit::Step(dt) => {
                playing = false;
                time = (time + dt).clamp(0.0, 1.0);
            }
            Edit::Loop => looping = !looping,
            Edit::Speed(v) => speed = v,
            Edit::Duration(v) => match entry.duration.clone() {
                Some(d) if d.tunable.is_none() => {
                    if let Some((_, p)) = entry.params.iter_mut().find(|(k, _)| *k == d.key) {
                        p.value = d.value_for(v).clamp(p.min, p.max);
                    }
                }
                Some(_) => set_linked = Some(v),
                None => {}
            },
            Edit::Save => save = true,
            Edit::Revert => revert = true,
            Edit::Default => reset = true,
        }
    }

    let view = a.view;
    if picking {
        crate::scene::navigate(world, ui, view);
        if ui.pointer_pressed()
            && view.contains(ui.cursor)
            && let Some(id) = crate::scene::pick_object(world)
        {
            entry.set_preview_target(&format!("{SCENE_PREFIX}{id}"));
            picking = false;
        }
    } else {
        let target = entry
            .preview_target()
            .unwrap_or_else(|| CAMERA_TARGET.to_string());
        match target_kind(&target) {
            Some(Kind::Object) => match ensure_stage(world, &target) {
                Some(stage) => object_preview(world, ui, view, &entry, time, stage),
                None => {
                    ui.fill(view.with_z(Z - 2.0), ui.theme.field_bg);
                    let color = ui.theme.danger;
                    let text = format!("cannot spawn {target}");
                    ui.label(view.x + 12.0, view.y + 12.0, &text, color, 14.0, Z - 1.0);
                }
            },
            Some(Kind::Camera) => camera_preview(world, ui, view, &entry, time),
            Some(Kind::Ui) => ui_preview(world, ui, view, &entry, time, &target),
            None => ui.fill(view.with_z(Z - 2.0), ui.theme.field_bg),
        }
    }

    if let Ok(tunables) = world.resource_mut::<Tunables>() {
        if entry != original
            && let Some(slot) = tunables.find_mut(&name)
        {
            *slot = entry;
        }
        if revert {
            tunables.revert(&name);
            edit.reset();
        }
        if reset {
            tunables.reset(&name);
            edit.reset();
        }
        if let Some(v) = set_linked {
            tunables.set_seconds(&name, v);
        }
        if save {
            status = Some(match tunables.save(&name) {
                Ok(path) => format!("saved to {}", path.display()),
                Err(e) => e,
            });
        }
    }
    if let Ok(ed) = world.resource_mut::<AnimEditor>() {
        ed.picked = picked;
        ed.curve = curve_ix;
        ed.edit = edit;
        ed.time = time;
        ed.playing = playing;
        ed.once = once;
        ed.looping = looping;
        ed.speed = speed;
        ed.picking = picking;
        ed.search = search;
        ed.status = status;
        ed.list = list;
        ed.picker = picker;
        ed.side_scroll = side_scroll;
        ed.duration_edit = duration_edit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tungstengine::animation::Binding;

    fn swing() -> Tunable {
        Tunable::new("swing", "Model", "Swing")
            .curve("wave")
            .duration("period", 0.5, 20.0)
            .param("angle", 0.0, 0.6)
            .bind(Binding::new("wave", "transform.rotation.z").times("angle"))
            .preview("object:hanging")
    }

    fn pass(_: &mut World, _: &Tunable, _: f32) -> Option<PostPass> {
        None
    }

    #[test]
    fn channels_report_what_the_target_lacks() {
        let targets = PreviewTargets::default();
        let t = swing();
        assert!(problems(&targets, &t, "object:hanging").is_empty());
        assert_eq!(
            problems(&targets, &t, CAMERA_TARGET),
            vec!["transform.rotation.z: needs an object".to_string()]
        );
        let glitch = Tunable::new("g", "Shader", "G")
            .curve("c")
            .bind(Binding::new("c", "post.glitch.amount"));
        assert_eq!(
            problems(&targets, &glitch, CAMERA_TARGET),
            vec!["post.glitch.amount: unknown channel".to_string()]
        );
        let mut targets = PreviewTargets::default();
        targets.post("glitch", pass);
        assert!(problems(&targets, &glitch, CAMERA_TARGET).is_empty());
        assert!(!problems(&targets, &glitch, "ui:menu").is_empty());
    }

    #[test]
    fn object_pose_follows_the_curve_and_params() {
        let mut t = swing();
        t.params[1].1.value = 0.5;
        let p = object_pose(&t, 0.25);
        let c = t.get_curve("wave").unwrap().eval(0.25);
        assert!((p.rotation.z - 0.5 * c).abs() < 1e-5);
        assert_eq!(p.scale, Vec3::ONE);
    }

    #[test]
    fn preview_target_comes_from_data_first() {
        let mut t = swing();
        assert_eq!(t.preview_target().as_deref(), Some("object:hanging"));
        t.set_preview_target("prefab:lamp");
        assert_eq!(t.preview_target().as_deref(), Some("prefab:lamp"));
        assert_eq!(target_kind("prefab:lamp"), Some(Kind::Object));
        assert_eq!(target_kind("ui:menu"), Some(Kind::Ui));
        assert_eq!(target_kind("nope"), None);
    }

    #[test]
    fn ui_pose_offsets_inverted_curves() {
        let mut t = Tunable::new("m", "UI", "M")
            .curve("in")
            .param("offset", 0.0, 240.0)
            .bind(
                Binding::new("in", "ui.offset.x")
                    .inverted()
                    .scale(-1.0)
                    .times("offset"),
            )
            .bind(Binding::new("in", "ui.opacity"));
        t.params[0].1.value = 100.0;
        let pose = UiPose {
            tunable: &t,
            t: 0.0,
        };
        let c = t.get_curve("in").unwrap();
        assert!((pose.offset(0.0).0 + 100.0 * (1.0 - c.eval(0.0))).abs() < 1e-4);
        assert!((pose.opacity(1.0) - c.eval(1.0).clamp(0.0, 1.0)).abs() < 1e-4);
        assert!(pose.width(0.5).is_none());
    }

    #[test]
    fn camera_shot_reads_path_and_look() {
        let mut t = Tunable::new("s", "Camera", "S")
            .curve("m")
            .bind(Binding::new("m", "camera.path"));
        assert!(camera_shot(&t).is_none());
        let pts = |y: f64| {
            toml::Value::try_from(vec![
                [0.0, y, 0.0],
                [1.0, y, 0.0],
                [2.0, y, 0.0],
                [3.0, y, 0.0],
            ])
            .unwrap()
        };
        t.data.insert("path".into(), pts(1.0));
        t.data.insert("look".into(), pts(0.0));
        let (at, _, _) = camera_shot(&t).unwrap().pose(1.0);
        assert!((at - Vec3::new(3.0, 1.0, 0.0)).length() < 1e-4);
    }

    #[test]
    fn framing_centers_the_view_rect() {
        let rect = Rect::new(0.0, 0.0, 400.0, 300.0);
        let cam = framed_camera((800.0, 600.0), rect, Quat::IDENTITY, Vec3::ZERO, 0.8);
        let fwd = cam.world.transform_vector3(Vec3::NEG_Z);
        assert!(fwd.x > 0.0 && fwd.y < 0.0, "{fwd}");
        assert!(cam.fov > 0.8);
    }
}
