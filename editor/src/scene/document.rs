use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use glam::Vec3;
use uuid::Uuid;

use tungstengine::ecs::prelude::*;
use tungstengine::scene::{self, GameObjDef, SceneHeader};

use super::format::{apply_pose, format_scene};
use super::node::{self, NodeRef};
use super::state::{DocKind, EditorState, PREFABS_DIR, Placed, default_grid, file_name, file_stem};
use super::viewport::{apply_transform, spawn_marker};

fn set_status(world: &mut World, msg: String) {
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.status = msg;
    }
}

fn clear(world: &mut World) {
    let Ok(s) = world.resource_mut::<EditorState>() else {
        return;
    };
    let ents: Vec<Entity> = s
        .placed
        .iter()
        .map(|p| p.entity)
        .chain(s.markers.values().copied())
        .collect();
    s.placed.clear();
    s.reserved.clear();
    s.markers.clear();
    s.selected = None;
    s.sel_path.clear();
    s.gizmo = None;
    s.expanded.clear();
    s.tree_scroll = 0.0;
    s.paint_mode = false;
    s.dialog_mode = false;
    for e in ents {
        world.despawn(e);
    }
}

fn def_xf(def: &GameObjDef) -> (Vec3, Vec3, Vec3) {
    let t = def.transform();
    (
        Vec3::from_array(t.position),
        t.rotation.map(Vec3::from_array).unwrap_or(Vec3::ZERO),
        t.scale.map(Vec3::from_array).unwrap_or(Vec3::ONE),
    )
}

pub fn spawn_placed(world: &mut World, def: &GameObjDef) -> Option<Placed> {
    let e = scene::spawn_object(world, def)?;
    let (pos, rot, scale) = def_xf(def);
    if !world.has::<Transform>(e) {
        world.insert(e, Transform::default());
        apply_transform(world, e, pos, rot, scale);
    }
    Some(Placed {
        entity: e,
        def: def.clone(),
        mesh: def.mesh(),
        pos,
        rot,
        scale,
    })
}

pub fn empty_placed(world: &mut World, def: GameObjDef) -> Placed {
    let e = world.spawn();
    world.insert(e, Transform::default());
    let (pos, rot, scale) = def_xf(&def);
    apply_transform(world, e, pos, rot, scale);
    Placed {
        entity: e,
        mesh: def.mesh(),
        def,
        pos,
        rot,
        scale,
    }
}

pub fn placed_def(p: &Placed) -> GameObjDef {
    let mut d = p.def.clone();
    if def_xf(&d) != (p.pos, p.rot, p.scale) {
        d.set_transform(p.pos, p.rot, p.scale);
    }
    d
}

fn saved_def(p: &Placed) -> GameObjDef {
    let mut d = placed_def(p);
    node::prune_overrides(&mut d);
    d
}

fn scene_def(p: &Placed) -> GameObjDef {
    let mut d = p.def.clone();
    if def_xf(&d) != (p.pos, p.rot, p.scale) {
        apply_pose(&mut d, p.pos, p.rot, p.scale);
    }
    node::prune_overrides(&mut d);
    d
}

pub fn scene_text(
    raw: &toml::Table,
    header: &scene::SceneHeader,
    order: &[uuid::Uuid],
    objects: Vec<GameObjDef>,
) -> String {
    let mut objects = objects;
    let rank = |d: &GameObjDef| {
        order
            .iter()
            .position(|id| *id == d.id)
            .unwrap_or(usize::MAX)
    };
    objects.sort_by_key(rank);
    let mut table = raw.clone();
    let lighting = header
        .lighting
        .as_ref()
        .and_then(|l| toml::Value::try_from(l).ok());
    let raw_lighting = raw
        .get("lighting")
        .cloned()
        .and_then(|v| {
            v.try_into::<tungstengine::scene::d3::def::LightingDef>()
                .ok()
        })
        .and_then(|l| toml::Value::try_from(l).ok());
    if lighting != raw_lighting {
        match lighting {
            Some(v) => table.insert("lighting".into(), v),
            None => table.remove("lighting"),
        };
    }
    match &header.post {
        Some(p) => table.insert("post".into(), toml::Value::String(p.clone())),
        None => table.remove("post"),
    };
    format_scene(&scene::SceneFile {
        header: table,
        objects,
    })
}

pub fn open_scene(world: &mut World, path: &Path) {
    let file = scene::read_scene_file(path);
    let order: Vec<Uuid> = file.objects.iter().map(|o| o.id).collect();
    let raw_header = file.header.clone();
    let grid_id = file
        .objects
        .iter()
        .find(|o| o.walk_grid().is_some())
        .map(|o| o.id);
    let objects = file.objects;
    let header = scene::read_scene_header(path);
    clear(world);

    let grid = objects
        .iter()
        .find_map(|o| o.walk_grid())
        .unwrap_or_else(default_grid);
    let mut markers = HashMap::new();
    for cz in 0..grid.rows {
        for cx in 0..grid.cols {
            if grid.is_blocked_cell(cx, cz) {
                markers.insert((cx, cz), spawn_marker(world, &grid, cx, cz));
            }
        }
    }

    let mut placed = Vec::new();
    let mut reserved = Vec::new();
    for o in objects {
        if o.walk_grid().is_some() {
            continue;
        }
        if o.is_camera() {
            reserved.push(o);
            continue;
        }
        match spawn_placed(world, &o) {
            Some(p) => placed.push(p),
            None => reserved.push(o),
        }
    }

    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.history.clear();
        s.status = format!("{}: {} object(s)", file_name(Some(path)), placed.len());
        s.doc = DocKind::Scene;
        s.path = Some(path.to_path_buf());
        s.header = header;
        s.raw_header = raw_header;
        s.order = order;
        s.grid_id = grid_id;
        s.grid = grid;
        s.markers = markers;
        s.placed = placed;
        s.reserved = reserved;
    }
}

pub fn new_scene(world: &mut World) {
    clear(world);
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.doc = DocKind::Scene;
        s.path = None;
        s.header = SceneHeader::default();
        s.raw_header = toml::Table::new();
        s.order.clear();
        s.grid_id = None;
        s.grid = default_grid();
        s.status = "new scene".into();
    }
}

pub fn save_scene(world: &mut World, path: PathBuf) {
    let Ok(s) = world.resource::<EditorState>() else {
        return;
    };
    let mut objects: Vec<GameObjDef> = s
        .placed
        .iter()
        .map(scene_def)
        .chain(s.reserved.iter().cloned())
        .collect();
    let blocked = (0..s.grid.rows).any(|z| (0..s.grid.cols).any(|x| s.grid.is_blocked_cell(x, z)));
    if s.grid_id.is_some() || blocked {
        let mut grid = scene::walk_grid(&s.grid);
        if let Some(id) = s.grid_id {
            grid.id = id;
        }
        objects.push(grid);
    }
    let count = objects.len();
    let text = scene_text(&s.raw_header, &s.header, &s.order, objects);
    let msg = match crate::write_atomic(&path, &text) {
        Ok(_) => format!("saved to {} ({count} obj)", file_name(Some(&path))),
        Err(e) => format!("error: {e}"),
    };
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.status = msg;
        s.path = Some(path);
    }
}

pub fn open_prefab(world: &mut World, path: &Path) {
    let def = fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| toml::from_str::<GameObjDef>(&t).map_err(|e| e.to_string()));
    let def = match def {
        Ok(d) => d,
        Err(e) => return set_status(world, format!("error: {e}")),
    };
    clear(world);
    let p = spawn_placed(world, &def).unwrap_or_else(|| empty_placed(world, def));
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.status = format!("prefab: {}", file_name(Some(path)));
        s.doc = DocKind::Prefab;
        s.path = Some(path.to_path_buf());
        s.placed = vec![p];
        s.selected = Some(0);
    }
}

pub fn new_prefab(world: &mut World) {
    clear(world);
    let p = empty_placed(world, GameObjDef::empty("New prefab"));
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.doc = DocKind::Prefab;
        s.path = None;
        s.placed = vec![p];
        s.selected = Some(0);
        s.status = "new prefab".into();
    }
}

pub fn save_prefab(world: &mut World, path: PathBuf, save_as: bool) {
    let Some(p) = world
        .resource::<EditorState>()
        .ok()
        .and_then(|s| s.placed.first().cloned())
    else {
        return set_status(world, "no object open".into());
    };
    let mut def = saved_def(&p);
    if save_as {
        def.id = Uuid::new_v4();
        def.key = file_stem(Some(&path));
    }
    let saved = toml::to_string_pretty(&def)
        .map_err(|e| e.to_string())
        .and_then(|text| crate::write_atomic(&path, &text));
    if let Err(e) = saved {
        return set_status(world, format!("error: {e}"));
    }
    let registry = scene::load_prefabs(Path::new(PREFABS_DIR));
    let gameobjs = registry.list();
    world.insert_resource(registry);
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.status = format!("saved to {}", file_name(Some(&path)));
        s.gameobjs = gameobjs;
        s.path = Some(path);
        if let Some(pp) = s.placed.first_mut() {
            pp.def = def;
        }
    }
}

pub fn add_object(world: &mut World, from: Option<Uuid>) {
    let def = match from {
        Some(id) => GameObjDef::instance(Some(id), None, Vec3::ZERO, Vec3::ZERO, Vec3::ONE),
        None => {
            let mut d = GameObjDef::empty("Empty");
            d.set_transform(Vec3::ZERO, Vec3::ZERO, Vec3::ONE);
            d
        }
    };
    let p = spawn_placed(world, &def).unwrap_or_else(|| empty_placed(world, def));
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.placed.push(p);
        let root = s.placed.len() - 1;
        node::select(s, Some(NodeRef::root(root)));
    }
}

pub fn delete_selected(world: &mut World) {
    let Some((doc, n)) = world
        .resource::<EditorState>()
        .ok()
        .and_then(|s| node::selected(s).map(|n| (s.doc, n)))
    else {
        return;
    };
    if let Some((last, parent_path)) = n.path.split_last() {
        let parent = NodeRef {
            root: n.root,
            path: parent_path.to_vec(),
        };
        if let Ok(s) = world.resource_mut::<EditorState>()
            && let Some(d) = node::def_mut(s, &parent)
            && *last < d.children.len()
        {
            let removed = d.children.remove(*last);
            if let Some(i) = removed.prefab_child
                && !d.removed_children.contains(&i)
            {
                d.removed_children.push(i);
                d.removed_children.sort_unstable();
            }
        }
        node::respawn(world, n.root);
        if let Ok(s) = world.resource_mut::<EditorState>() {
            node::select(s, Some(parent));
        }
        return;
    }
    if doc != DocKind::Scene {
        return;
    }
    let Some(e) = world
        .resource::<EditorState>()
        .ok()
        .and_then(|s| s.placed.get(n.root).map(|p| p.entity))
    else {
        return;
    };
    world.despawn(e);
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.placed.remove(n.root);
        node::select(s, None);
    }
}

const UNDO_MAX: usize = 100;
const SNAP: f32 = 0.25;

pub fn snapshot(world: &World) -> Option<Vec<GameObjDef>> {
    let s = world.resource::<EditorState>().ok()?;
    (s.doc == DocKind::Scene).then(|| s.placed.iter().map(placed_def).collect())
}

pub fn remember(world: &mut World, snap: Vec<GameObjDef>) {
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.history.push_back(snap);
        if s.history.len() > UNDO_MAX {
            s.history.pop_front();
        }
    }
}

pub fn undo(world: &mut World) {
    let Some((defs, ents)) = world.resource_mut::<EditorState>().ok().and_then(|s| {
        let defs = s.history.pop_back()?;
        let ents: Vec<Entity> = s.placed.iter().map(|p| p.entity).collect();
        Some((defs, ents))
    }) else {
        return set_status(world, "nothing to undo".into());
    };
    for e in ents {
        world.despawn(e);
    }
    let placed: Vec<Placed> = defs
        .into_iter()
        .map(|d| spawn_placed(world, &d).unwrap_or_else(|| empty_placed(world, d)))
        .collect();
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.placed = placed;
        node::select(s, None);
        s.status = "undo".into();
    }
}

pub fn duplicate(world: &mut World) {
    let Some(def) = world.resource::<EditorState>().ok().and_then(|s| {
        let n = node::selected(s)?;
        (s.doc == DocKind::Scene && n.path.is_empty())
            .then(|| s.placed.get(n.root).map(placed_def))
            .flatten()
    }) else {
        return;
    };
    let mut def = def;
    def.id = Uuid::new_v4();
    let p = spawn_placed(world, &def).unwrap_or_else(|| empty_placed(world, def));
    if let Ok(s) = world.resource_mut::<EditorState>() {
        s.placed.push(p);
        let root = s.placed.len() - 1;
        node::select(s, Some(NodeRef::root(root)));
    }
}

pub fn snapped(v: Vec3) -> Vec3 {
    Vec3::new(
        (v.x / SNAP).round() * SNAP,
        v.y,
        (v.z / SNAP).round() * SNAP,
    )
}

pub fn snap_selected(world: &mut World) {
    let Some((e, pos, rot, scale)) = world.resource_mut::<EditorState>().ok().and_then(|s| {
        let n = node::selected(s)?;
        if !s.snap || !n.path.is_empty() {
            return None;
        }
        let p = s.placed.get_mut(n.root)?;
        p.pos = snapped(p.pos);
        Some((p.entity, p.pos, p.rot, p.scale))
    }) else {
        return;
    };
    apply_transform(world, e, pos, rot, scale);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "[[object]]
id = \"34a75bc7-f0ef-50a6-8917-41586eb57284\"
from = \"25f3868d-b903-5273-b8a8-cea9e3cb2aad\"

[[object.component]]
type = \"transform\"
position = [0.0000, 0.0080, 19.8000]
rotation = [0.0, 0.0, 0.0]

[[object]]
id = \"a04d4649-5d6b-5073-98d5-7b6831e8718c\"
from = \"6654eb2e-635f-52e5-a3a3-9b04765d210b\"

[[object.component]]
type = \"transform\"
position = [-5.0000, 0.0000, 8.0100]
rotation = [0.0, 92.1, -90.0]
";

    #[test]
    fn saving_keeps_file_order_and_header() {
        let mut raw: toml::Table = toml::from_str(TEXT).unwrap();
        let objects: Vec<GameObjDef> = raw.remove("object").unwrap().try_into().unwrap();
        let order: Vec<Uuid> = objects.iter().map(|o| o.id).collect();
        let shuffled = vec![objects[1].clone(), objects[0].clone()];
        let text = scene_text(&raw, &scene::SceneHeader::default(), &order, shuffled);
        assert_eq!(text, TEXT);
    }

    #[test]
    fn snapping_rounds_horizontal_only() {
        let v = snapped(Vec3::new(0.13, 0.37, -0.4));
        assert_eq!(v, Vec3::new(0.25, 0.37, -0.5));
    }
}
