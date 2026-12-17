mod camera;
mod dialog;
mod document;
mod files;
mod format;
pub mod gizmo;
mod grid;
mod inspector;
pub(crate) mod menu;
mod node;
mod pick;
mod state;
mod toolbar;
mod tree;
mod viewport;

use std::path::{Path, PathBuf};

use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use tungstengine::color::Color;
use tungstengine::ecs::prelude::*;
use tungstengine::input::Input;
use tungstengine::render::d3::prelude::*;
use tungstengine::scene;
use tungstengine::ui::prelude::*;

use files::{Modal, Outcome};
use gizmo::Tool;
use menu::{Cmd, FileOp};
use state::{DocKind, EditorState, FrameInput, file_name, file_stem};

pub use document::scene_text;
pub use format::{apply_pose, format_scene};
pub use inspector::{Form, InspectorFn, edit_value};

pub use state::PREFABS_DIR;

#[derive(Clone, Copy)]
pub struct SelectionRing {
    pub center: glam::Vec3,
    pub axis: glam::Vec3,
    pub radius: f32,
    pub color: Color,
    pub width: f32,
}

pub type SelectionRings = fn(&World, Entity) -> Vec<SelectionRing>;

pub struct EditorConfig {
    pub register: fn(&mut scene::SpawnRegistry),
    pub start_scene: &'static str,
    pub inspectors: &'static [(&'static str, InspectorFn)],
    pub linked_defaults: &'static [(&'static str, &'static str, &'static str)],
    pub selection_rings: Option<SelectionRings>,
    pub setup: Option<fn(&mut World)>,
    pub modules: &'static [crate::EditorModule],
    pub misplaced: Option<MisplacedFn>,
    pub backdrop: Option<fn(&mut World)>,
}

#[derive(Component, Clone, Copy)]
pub struct Backdrop;

pub fn spawn_backdrop(world: &mut World, build: fn(&mut World)) {
    let before: std::collections::HashSet<Entity> = world.entities().into_iter().collect();
    build(world);
    for e in world.entities() {
        if !before.contains(&e) {
            world.insert(e, Backdrop);
        }
    }
}

pub type MisplacedFn = fn(&tungstengine::scene::GameObjDef, glam::Vec3) -> bool;

#[derive(Resource, Clone, Copy)]
pub struct EditorHooks {
    pub selection_rings: Option<SelectionRings>,
    pub misplaced: Option<MisplacedFn>,
}

pub fn run(config: EditorConfig) -> Result<(), winit::error::EventLoopError> {
    let mut world = World::new();
    let modules = config.modules;
    setup(&mut world, config);
    let mut shell = crate::EditorShell::default();
    shell.add("Scene", frame_ui);
    shell.bar_owner = Some(0);
    for m in modules {
        shell.add(m.name, m.frame);
    }
    world.insert_resource(shell);
    world.insert_resource(tungstengine::render::d3::SceneOverride::default());
    tungstengine::runtime::d3::App::new(world, crate::shell::frame).run()
}

pub fn setup(world: &mut World, config: EditorConfig) {
    inspector::set_custom(config.inspectors, config.linked_defaults);
    world.insert_resource(EditorHooks {
        selection_rings: config.selection_rings,
        misplaced: config.misplaced,
    });
    let mut spawn_reg = scene::SpawnRegistry::default();
    scene::register_builtin(&mut spawn_reg);
    (config.register)(&mut spawn_reg);
    world.insert_resource(spawn_reg);
    world.insert_resource(scene::DeferredSpawns::default());

    grid::setup(world);

    let mut meshes = MeshRegistry::new();
    tungstengine::render::d3::load_models(&mut meshes, Path::new("assets/models"));
    world.insert_resource(meshes);
    world.insert_resource(tungstengine::texture::load_textures(Path::new(
        "assets/textures",
    )));
    world.insert_resource(scene::load_materials(Path::new("assets/materials")));
    if let Some(game) = config.setup {
        game(world);
    }

    let registry = scene::load_prefabs(Path::new(PREFABS_DIR));
    let gameobjs = registry.list();
    world.insert_resource(registry);
    scene::spawn_object(world, &scene::camera([0.0, 16.0, 11.0], [0.0, 0.0, 0.0]));
    world.insert_resource(EditorState::new(gameobjs));
    camera::setup(world);

    let start = Path::new(config.start_scene);
    if start.exists() {
        document::open_scene(world, start);
    } else {
        document::new_scene(world);
    }
    if let Some(build) = config.backdrop {
        spawn_backdrop(world, build);
    }
}

fn set_status(world: &mut World, msg: String) {
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.status = msg;
    }
}

fn set_modal(world: &mut World, modal: Modal) {
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.modal = Some(modal);
    }
}

fn show_dialog(world: &mut World, on: bool) {
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.dialog_mode = on;
    }
}

fn current_kind(world: &World) -> DocKind {
    match world.resource::<EditorState>() {
        Ok(s) if s.dialog_mode => DocKind::Dialog,
        Ok(s) => s.doc,
        Err(_) => DocKind::Scene,
    }
}

fn is_open(world: &World, kind: DocKind) -> bool {
    match kind {
        DocKind::Dialog => dialog::is_loaded(world),
        _ => world.resource::<EditorState>().is_ok_and(|s| s.doc == kind),
    }
}

fn current_path(world: &World, kind: DocKind) -> Option<PathBuf> {
    match kind {
        DocKind::Dialog => dialog::path(world),
        _ => world
            .resource::<EditorState>()
            .ok()
            .filter(|s| s.doc == kind)
            .and_then(|s| s.path.clone()),
    }
}

fn save(world: &mut World, kind: DocKind, path: PathBuf, save_as: bool) {
    match kind {
        DocKind::Scene => document::save_scene(world, path),
        DocKind::Prefab => document::save_prefab(world, path, save_as),
        DocKind::Dialog => dialog::save(world, path),
    }
}

fn file_op(world: &mut World, kind: DocKind, op: FileOp) {
    let open = is_open(world, kind);
    match op {
        FileOp::Open => set_modal(
            world,
            Modal::Open(kind, files::Browse::new(files::list(kind))),
        ),
        FileOp::New => match kind {
            DocKind::Scene => document::new_scene(world),
            DocKind::Prefab => document::new_prefab(world),
            DocKind::Dialog => {
                dialog::new_doc(world);
                show_dialog(world, true);
            }
        },
        FileOp::Save | FileOp::SaveAs if !open => {
            set_status(world, format!("no {} open", kind.title().to_lowercase()))
        }
        FileOp::Save => match current_path(world, kind) {
            Some(p) => save(world, kind, p, false),
            None => file_op(world, kind, FileOp::SaveAs),
        },
        FileOp::SaveAs => {
            let stem = file_stem(current_path(world, kind).as_deref());
            set_modal(world, Modal::SaveAs(kind, stem));
        }
    }
}

fn run_cmd(world: &mut World, cmd: Cmd) {
    match cmd {
        Cmd::Mode(i) => crate::shell::set_mode(world, i),
        Cmd::File(kind, op) => file_op(world, kind, op),
        Cmd::SaveCurrent => file_op(world, current_kind(world), FileOp::Save),
        Cmd::SaveCurrentAs => file_op(world, current_kind(world), FileOp::SaveAs),
        Cmd::AddObject => {
            let paths = files::list(DocKind::Prefab);
            let ids: Vec<(PathBuf, uuid::Uuid)> = world
                .resource::<scene::Prefabs>()
                .map(|r| {
                    paths
                        .iter()
                        .filter_map(|p| {
                            let key = p.file_stem()?.to_str()?;
                            r.id_of(key).map(|id| (p.clone(), id))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let shown = ids.iter().map(|(p, _)| p.clone()).collect();
            set_modal(world, Modal::AddObject(files::Browse::new(shown), ids));
        }
        Cmd::Delete => {
            if let Some(snap) = document::snapshot(world) {
                document::remember(world, snap);
            }
            document::delete_selected(world)
        }
        Cmd::Undo => document::undo(world),
        Cmd::Duplicate => {
            if let Some(snap) = document::snapshot(world) {
                document::remember(world, snap);
            }
            document::duplicate(world)
        }
        Cmd::ToggleBackdrop => {
            if let Ok(s) = world.resource_mut::<EditorState>() {
                s.backdrop_hidden = !s.backdrop_hidden;
            }
        }
        Cmd::ToggleSnap => {
            if let Ok(s) = world.resource_mut::<EditorState>() {
                s.snap = !s.snap;
                s.status = format!("snap {}", if s.snap { "on" } else { "off" });
            }
        }
        Cmd::ToggleColliders => {
            if let Ok(s) = world.resource_mut::<EditorState>() {
                s.colliders_hidden = !s.colliders_hidden;
                s.status = format!(
                    "colliders {}",
                    if s.colliders_hidden { "off" } else { "on" }
                );
            }
        }
        Cmd::Focus => {
            let n = world
                .resource::<EditorState>()
                .ok()
                .and_then(node::selected);
            let pos = n
                .as_ref()
                .and_then(|n| node::world_xf(world, n))
                .map(|xf| xf.position);
            let sphere = n
                .as_ref()
                .and_then(|n| node::entity(world, n))
                .and_then(|e| subtree_sphere(world, e));
            match (sphere, pos) {
                (Some((c, r)), _) => camera::focus(world, c, Some(r)),
                (None, Some(p)) => camera::focus(world, p, None),
                _ => {}
            }
        }
        Cmd::Tool(t) => {
            if let Ok(s) = world.resource_mut::<EditorState>()
                && s.gizmo.is_none()
            {
                s.tool = t;
                s.paint_mode = false;
                if let Some(op) = s.modal_op.as_mut() {
                    op.tool = t;
                }
            }
        }
        Cmd::Axis(i) => viewport::constrain(world, i),
        Cmd::TogglePaint => {
            if let Ok(s) = world.resource_mut::<EditorState>()
                && s.doc == DocKind::Scene
            {
                s.paint_mode = !s.paint_mode;
                s.gizmo = None;
            }
        }
    }
}

fn apply_outcome(world: &mut World, outcome: Outcome) {
    match outcome {
        Outcome::Open(DocKind::Scene, p) => document::open_scene(world, &p),
        Outcome::Open(DocKind::Prefab, p) => document::open_prefab(world, &p),
        Outcome::Open(DocKind::Dialog, p) => match dialog::open(world, &p) {
            Ok(_) => show_dialog(world, true),
            Err(e) => set_status(world, format!("error: {e}")),
        },
        Outcome::SaveAs(kind, p) => save(world, kind, p, true),
        Outcome::Add(id) => {
            if let Some(snap) = document::snapshot(world) {
                document::remember(world, snap);
            }
            document::add_object(world, id)
        }
        Outcome::AddComponent(tag) => inspector::add_component(world, &tag),
        Outcome::Cancel => {}
    }
}

fn shortcuts(world: &World, dialog_mode: bool) -> Option<Cmd> {
    let i = world.resource::<Input>().ok()?;
    let ctrl = i.key_held(KeyCode::ControlLeft) || i.key_held(KeyCode::ControlRight);
    let shift = i.key_held(KeyCode::ShiftLeft) || i.key_held(KeyCode::ShiftRight);
    if ctrl {
        return if i.key_pressed(KeyCode::KeyS) && shift {
            Some(Cmd::SaveCurrentAs)
        } else if i.key_pressed(KeyCode::KeyS) {
            Some(Cmd::SaveCurrent)
        } else if i.key_pressed(KeyCode::KeyO) {
            Some(Cmd::File(current_kind(world), FileOp::Open))
        } else if i.key_pressed(KeyCode::KeyZ) {
            Some(Cmd::Undo)
        } else if i.key_pressed(KeyCode::KeyD) {
            Some(Cmd::Duplicate)
        } else {
            None
        };
    }
    if dialog_mode || i.mouse_held(MouseButton::Right) {
        return None;
    }
    [
        (KeyCode::Delete, Cmd::Delete),
        (KeyCode::KeyF, Cmd::Focus),
        (KeyCode::KeyW, Cmd::Tool(Tool::Move)),
        (KeyCode::KeyE, Cmd::Tool(Tool::Scale)),
        (KeyCode::KeyR, Cmd::Tool(Tool::Rotate)),
        (KeyCode::KeyX, Cmd::Axis(0)),
        (KeyCode::KeyY, Cmd::Axis(1)),
        (KeyCode::KeyZ, Cmd::Axis(2)),
        (KeyCode::KeyP, Cmd::TogglePaint),
        (KeyCode::KeyG, Cmd::ToggleSnap),
        (KeyCode::KeyB, Cmd::ToggleColliders),
    ]
    .into_iter()
    .find(|(k, _)| i.key_pressed(*k))
    .map(|(_, c)| c)
}

fn doc_title(world: &World) -> String {
    let Ok(s) = world.resource::<EditorState>() else {
        return String::new();
    };
    if s.dialog_mode {
        let p = dialog::path(world);
        return format!("Dialog - {}", file_name(p.as_deref()));
    }
    format!("{} - {}", s.doc.title(), file_name(s.path.as_deref()))
}

pub fn frame_ui(world: &mut World, ui: &mut UI) {
    crate::tools::review::release(world);
    let Ok(s) = world.resource::<EditorState>() else {
        return;
    };
    let (menu_state, dialog_mode, modal_open) = (s.menu, s.dialog_mode, s.modal.is_some());
    let Ok(i) = world.resource::<Input>() else {
        return;
    };
    let cursor = i.cursor;
    let (enter, escape) = (
        i.key_pressed(KeyCode::Enter),
        i.key_pressed(KeyCode::Escape),
    );
    let wheel = i.scroll();
    let (modes, active_mode) = crate::shell::modes(world);
    let menu_list = menu::menus(&modes, active_mode, true);
    let inp = FrameInput {
        pressed: i.mouse_pressed(MouseButton::Left),
        held: i.mouse_held(MouseButton::Left),
        released: i.mouse_released(MouseButton::Left),
        cursor,
        scroll: i.scroll(),
        menu_covers: menu_state.open.is_some() || menu::covers(ui, &menu_list, &menu_state, cursor),
        modal: modal_open,
        enter,
        escape,
        rmb_pressed: i.mouse_pressed(MouseButton::Right),
    };

    let key_cmd = if modal_open {
        None
    } else {
        shortcuts(world, dialog_mode || inspector::has_focus(world))
    };
    if !modal_open {
        menu::block(ui, &menu_list, &menu_state);
    }

    let mut cmd = None;
    if dialog_mode {
        dialog::ensure(world);
        if dialog::frame(world, ui) {
            show_dialog(world, false);
        }
    } else {
        let busy = |w: &World| {
            w.resource::<EditorState>()
                .is_ok_and(|s| s.gizmo.is_some() || s.modal_op.is_some())
        };
        let before = busy(world);
        let snap = (!before && (inp.pressed || key_cmd.is_some_and(|c| matches!(c, Cmd::Axis(_)))))
            .then(|| document::snapshot(world))
            .flatten();
        cmd = viewport::frame(world, ui, &inp);
        let after = busy(world);
        if !before
            && after
            && let Some(snap) = snap
        {
            document::remember(world, snap);
        }
        if before && !after {
            document::snap_selected(world);
        }
    }

    let title = doc_title(world);
    let (tool, paint_mode, backdrop_shown) = world
        .resource::<EditorState>()
        .map(|s| (s.tool, s.paint_mode, !s.backdrop_hidden))
        .unwrap_or_default();
    let checked = |c: Cmd| match c {
        Cmd::Mode(i) => i == active_mode,
        Cmd::Tool(t) => !paint_mode && tool == t,
        Cmd::TogglePaint => paint_mode,
        Cmd::ToggleBackdrop => backdrop_shown,
        _ => false,
    };
    let mut menu_state = menu_state;
    let menu_cmd =
        menu::bar(ui, &menu_list, &mut menu_state, &title, checked).filter(|_| !modal_open);

    let mut modal = world
        .resource_mut::<EditorState>()
        .ok()
        .and_then(|s| s.modal.take());
    let outcome = modal
        .as_mut()
        .and_then(|m| files::frame(ui, m, enter, escape, wheel));
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.menu = menu_state;
        if outcome.is_none() {
            s.modal = modal;
        }
    }
    if let Some(o) = outcome {
        apply_outcome(world, o);
    }
    if let Some(c) = menu_cmd.or(cmd).or(key_cmd) {
        run_cmd(world, c);
    }
}

fn placed_label(world: &World, p: &state::Placed) -> String {
    if let Some(n) = &p.def.name {
        return n.clone();
    }
    let prefabs = world.resource::<scene::Prefabs>().ok();
    p.def
        .from
        .and_then(|id| prefabs.and_then(|r| r.get(&id)))
        .map(|d| d.key.clone())
        .unwrap_or_else(|| p.def.id.to_string())
}

pub fn scene_objects(world: &World) -> Vec<(uuid::Uuid, String)> {
    let Ok(s) = world.resource::<EditorState>() else {
        return Vec::new();
    };
    if s.doc != DocKind::Scene {
        return Vec::new();
    }
    s.placed
        .iter()
        .map(|p| (p.def.id, placed_label(world, p)))
        .collect()
}

pub struct Instance {
    pub entity: Entity,
    pub key: String,
    pub room: String,
}

pub fn instances(world: &World) -> Vec<Instance> {
    let Ok(s) = world.resource::<EditorState>() else {
        return Vec::new();
    };
    let Ok(prefabs) = world.resource::<scene::Prefabs>() else {
        return Vec::new();
    };
    let by_id: std::collections::HashMap<uuid::Uuid, Entity> = world
        .query::<(&scene::SceneId,)>()
        .map(|(e, id)| (id.0, e))
        .collect();
    let mut out = Vec::new();
    for p in &s.placed {
        let room = placed_label(world, p);
        let mut stack = vec![&p.def];
        while let Some(def) = stack.pop() {
            if let Some(from) = def.from
                && let Some(prefab) = prefabs.get(&from)
                && let Some(&entity) = by_id.get(&def.id)
            {
                out.push(Instance {
                    entity,
                    key: prefab.key.clone(),
                    room: room.clone(),
                });
            }
            stack.extend(def.children.iter());
        }
    }
    out
}

pub fn scene_object(world: &World, id: uuid::Uuid) -> Option<scene::GameObjDef> {
    let s = world.resource::<EditorState>().ok()?;
    s.placed
        .iter()
        .find(|p| p.def.id == id)
        .map(document::placed_def)
}

pub fn navigate(world: &mut World, ui: &UI, view: Rect) {
    let over_ui = !view.contains(ui.cursor);
    camera::frame(
        world,
        camera::CamInput {
            over_ui,
            enabled: true,
        },
    );
}

pub fn pick_object(world: &World) -> Option<uuid::Uuid> {
    let s = world.resource::<EditorState>().ok()?;
    let ray = world.resource::<CursorRay>().copied().ok()?;
    pick::pick(world, &s.placed, &ray).map(|(i, _)| s.placed[i].def.id)
}

pub fn subtree_sphere(world: &World, root: Entity) -> Option<(glam::Vec3, f32)> {
    let meshes = world.resource::<MeshRegistry>().ok()?;
    let under = |e: Entity| {
        let mut cur = Some(e);
        while let Some(c) = cur {
            if c == root {
                return true;
            }
            cur = world.get::<Parent>(c).map(|p| p.0);
        }
        false
    };
    use glam::Vec3;
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (e, r) in world.query::<(&Renderer,)>().filter(|(e, _)| under(*e)) {
        let m = world
            .get::<GlobalTransform>(e)
            .map_or(glam::Mat4::IDENTITY, |g| g.matrix());
        let scale = m.to_scale_rotation_translation().0.max_element();
        for slot in &r.slots {
            let Some((c, rad)) = meshes.bounds(slot.mesh) else {
                continue;
            };
            let wc = m.transform_point3(c);
            let wr = rad * scale;
            min = min.min(wc - Vec3::splat(wr));
            max = max.max(wc + Vec3::splat(wr));
        }
    }
    (min.x <= max.x).then(|| ((min + max) * 0.5, (max - min).length() * 0.5))
}
