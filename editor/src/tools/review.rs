use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::{EulerRot, Quat, Vec3};
use winit::event::MouseButton;

use tungstengine::ecs::prelude::*;
use tungstengine::input::Input;
use tungstengine::render::d3::prelude::*;
use tungstengine::render::d3::{CaptureRequest, Hidden, SceneOverride, Tags};
use tungstengine::ui::{Rect, ScrollView, TextInput, UI, button, button_outlined};

const TOP: f32 = crate::shell::SHELL_H;
const LIST_W: f32 = 300.0;
const SIDE_W: f32 = 360.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 24.0;
const BTN_H: f32 = 28.0;
const TEXT: f32 = 14.0;
const Z: f32 = 40.0;
const NOTE_H: f32 = 220.0;
const ORBIT_SPEED: f32 = 0.008;
const PAN_SPEED: f32 = 0.0015;
const ZOOM_STEP: f32 = 0.12;
const PITCH_LIMIT: f32 = 1.5;
const FIT: f32 = 2.4;
const MIN_DIST: f32 = 0.6;
const MAX_DIST: f32 = 4.0;
const START_YAW: f32 = 0.45;
const START_PITCH: f32 = -0.3;
const NOTES_FILE: &str = "props.toml";
const PRINTS_DIR: &str = "prints";

#[derive(Default, Clone)]
struct Note {
    rating: u8,
    comment: String,
    prints: Vec<String>,
}

#[derive(Clone)]
struct Item {
    key: String,
    room: String,
    entity: Entity,
    axes: Vec<Axis>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub name: String,
    pub options: Vec<(String, String)>,
    pub default: usize,
}

#[derive(Clone, Copy)]
pub struct ReviewConfig {
    pub dir: &'static str,
    pub axes: fn(&[Vec<String>]) -> Vec<Axis>,
    pub visible: fn(&[String], &[String]) -> bool,
}

#[derive(Resource)]
pub struct Review {
    dir: PathBuf,
    items: Vec<Item>,
    picked: Option<usize>,
    shown: Option<Entity>,
    roots: Vec<Entity>,
    settled: bool,
    config: ReviewConfig,
    chosen: Vec<String>,
    search: String,
    only_options: bool,
    scroll: (f32, f32),
    notes: BTreeMap<String, Note>,
    yaw: f32,
    pitch: f32,
    dist: f32,
    target: Vec3,
    last_cursor: (f32, f32),
    status: String,
}

fn tagged_kids(world: &World, root: Entity) -> Vec<(Entity, Vec<String>)> {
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
    world
        .query::<(&Tags,)>()
        .filter(|(e, _)| under(*e))
        .map(|(e, t)| (e, t.0.clone()))
        .collect()
}

fn apply(world: &mut World, root: Entity, config: &ReviewConfig, chosen: &[String]) {
    for (e, tags) in tagged_kids(world, root) {
        if (config.visible)(&tags, chosen) {
            world.remove::<Hidden>(e);
        } else {
            world.insert(e, Hidden);
        }
    }
}

fn restore(world: &mut World, root: Entity) {
    for (e, _) in tagged_kids(world, root) {
        world.remove::<Hidden>(e);
    }
}

fn load_notes(path: &Path) -> BTreeMap<String, Note> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(table) = text.parse::<toml::Table>() else {
        return BTreeMap::new();
    };
    table
        .iter()
        .filter_map(|(k, v)| {
            let t = v.as_table()?;
            Some((
                k.clone(),
                Note {
                    rating: t.get("rating").and_then(|r| r.as_integer()).unwrap_or(0) as u8,
                    comment: t
                        .get("comment")
                        .and_then(|c| c.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    prints: t
                        .get("prints")
                        .and_then(|p| p.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                },
            ))
        })
        .collect()
}

fn notes_text(notes: &BTreeMap<String, Note>) -> String {
    let mut table = toml::Table::new();
    for (k, n) in notes {
        if n.rating == 0 && n.comment.trim().is_empty() && n.prints.is_empty() {
            continue;
        }
        let mut t = toml::Table::new();
        t.insert("rating".into(), toml::Value::Integer(n.rating as i64));
        t.insert("comment".into(), toml::Value::String(n.comment.clone()));
        t.insert(
            "prints".into(),
            toml::Value::Array(n.prints.iter().cloned().map(toml::Value::String).collect()),
        );
        table.insert(k.clone(), toml::Value::Table(t));
    }
    toml::to_string(&table).unwrap_or_default()
}

impl Review {
    fn new(world: &World, config: ReviewConfig) -> Review {
        let dir = PathBuf::from(config.dir);
        let mut seen = std::collections::HashSet::new();
        let all = crate::scene::instances(world);
        let roots: Vec<Entity> = all.iter().map(|i| i.entity).collect();
        let mut items: Vec<Item> = all
            .into_iter()
            .filter(|i| seen.insert(i.key.clone()))
            .map(|i| {
                let tags: Vec<Vec<String>> = tagged_kids(world, i.entity)
                    .into_iter()
                    .map(|(_, t)| t)
                    .collect();
                let axes = (config.axes)(&tags);
                Item {
                    key: i.key,
                    room: i.room,
                    entity: i.entity,
                    axes,
                }
            })
            .collect();
        items.sort_by(|a, b| a.key.cmp(&b.key));
        Review {
            notes: load_notes(&dir.join(NOTES_FILE)),
            dir,
            items,
            picked: None,
            shown: None,
            roots,
            settled: false,
            config,
            chosen: Vec::new(),
            search: String::new(),
            only_options: true,
            scroll: (0.0, 0.0),
            yaw: START_YAW,
            pitch: START_PITCH,
            dist: 3.0,
            target: Vec3::ZERO,
            last_cursor: (0.0, 0.0),
            status: String::new(),
        }
    }

    fn save(&mut self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let path = self.dir.join(NOTES_FILE);
        if let Err(e) = crate::write_atomic(&path, &notes_text(&self.notes)) {
            self.status = format!("erro ao salvar: {e}");
        }
    }

    fn listed(&self) -> Vec<usize> {
        let q = self.search.to_lowercase();
        (0..self.items.len())
            .filter(|&i| {
                let it = &self.items[i];
                (!self.only_options || it.axes.iter().any(|a| a.options.len() > 1))
                    && (q.is_empty() || it.key.contains(&q) || it.room.to_lowercase().contains(&q))
            })
            .collect()
    }
}

fn pick(world: &mut World, i: usize) {
    let Ok(r) = world.resource::<Review>() else {
        return;
    };
    let previous = r.shown;
    let item = r.items[i].clone();
    let config = r.config;
    if let Some(p) = previous
        && p != item.entity
    {
        settle_one(world, p, &config);
    }
    let chosen: Vec<String> = item
        .axes
        .iter()
        .map(|a| {
            a.options
                .get(a.default)
                .map(|o| o.0.clone())
                .unwrap_or_default()
        })
        .collect();
    apply(world, item.entity, &config, &chosen);
    let sphere = frame_box(world, item.entity);
    let facing = world.get::<GlobalTransform>(item.entity).map_or(0.0, |g| {
        g.matrix()
            .to_scale_rotation_translation()
            .1
            .to_euler(EulerRot::YXZ)
            .0
    });
    let Ok(r) = world.resource_mut::<Review>() else {
        return;
    };
    r.picked = Some(i);
    r.shown = Some(item.entity);
    r.chosen = chosen;
    if let Some((center, size)) = sphere {
        let mut sides = size.to_array();
        sides.sort_by(f32::total_cmp);
        r.target = center;
        r.dist = (sides[1] * FIT).clamp(MIN_DIST, MAX_DIST);
    }
    r.yaw = facing + START_YAW;
    r.pitch = START_PITCH;
}

fn frame_box(world: &World, root: Entity) -> Option<(Vec3, Vec3)> {
    let meshes = world.resource::<MeshRegistry>().ok()?;
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        if world.has::<Hidden>(e) {
            continue;
        }
        if let Some(c) = world.get::<Children>(e) {
            stack.extend(c.0.iter().copied());
        }
        let (Some(r), Some(g)) = (world.get::<Renderer>(e), world.get::<GlobalTransform>(e)) else {
            continue;
        };
        let m = g.matrix();
        for slot in &r.slots {
            let Some((a, b)) = meshes.box_of(slot.mesh) else {
                continue;
            };
            for i in 0..8 {
                let c = Vec3::new(
                    if i & 1 == 0 { a.x } else { b.x },
                    if i & 2 == 0 { a.y } else { b.y },
                    if i & 4 == 0 { a.z } else { b.z },
                );
                let p = m.transform_point3(c);
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    (lo.x <= hi.x).then(|| ((lo + hi) * 0.5, hi - lo))
}

fn settle_one(world: &mut World, root: Entity, config: &ReviewConfig) {
    let tags: Vec<Vec<String>> = tagged_kids(world, root)
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    let first: Vec<String> = (config.axes)(&tags)
        .iter()
        .map(|a| a.options.first().map(|o| o.0.clone()).unwrap_or_default())
        .collect();
    apply(world, root, config, &first);
}

fn settle(world: &mut World) {
    let Ok(r) = world.resource::<Review>() else {
        return;
    };
    if r.settled {
        return;
    }
    let (roots, config) = (r.roots.clone(), r.config);
    for root in roots {
        settle_one(world, root, &config);
    }
    if let Ok(r) = world.resource_mut::<Review>() {
        r.settled = true;
    }
}

pub fn release(world: &mut World) {
    let Ok(r) = world.resource::<Review>() else {
        return;
    };
    if !r.settled {
        return;
    }
    for root in r.roots.clone() {
        restore(world, root);
    }
    if let Ok(r) = world.resource_mut::<Review>() {
        r.settled = false;
        r.shown = None;
    }
}

fn orbit(world: &mut World, view: Rect, typing: bool) {
    let Ok(i) = world.resource::<Input>() else {
        return;
    };
    let cursor = i.cursor;
    let inside = view.contains(cursor);
    let (lmb, mmb, rmb) = (
        i.mouse_held(MouseButton::Left),
        i.mouse_held(MouseButton::Middle),
        i.mouse_held(MouseButton::Right),
    );
    let scroll = i.scroll();
    let Ok(r) = world.resource_mut::<Review>() else {
        return;
    };
    let (dx, dy) = (cursor.0 - r.last_cursor.0, cursor.1 - r.last_cursor.1);
    r.last_cursor = cursor;
    let rot = Quat::from_euler(EulerRot::YXZ, r.yaw, r.pitch, 0.0);
    if inside && !typing {
        if lmb {
            r.yaw -= dx * ORBIT_SPEED;
            r.pitch = (r.pitch - dy * ORBIT_SPEED).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        } else if mmb || rmb {
            let k = r.dist * PAN_SPEED;
            r.target += (rot * Vec3::NEG_X * dx + rot * Vec3::Y * dy) * k;
        }
        if scroll != 0.0 {
            r.dist = (r.dist * (1.0 - scroll * ZOOM_STEP)).max(0.1);
        }
    }
    let rot = Quat::from_euler(EulerRot::YXZ, r.yaw, r.pitch, 0.0);
    let pos = r.target - rot * Vec3::NEG_Z * r.dist;
    if let Some(e) = world.main_cam()
        && let Some(t) = world.get_mut::<Transform>(e)
    {
        t.position = pos;
        t.rotation = rot;
    }
}

fn label(ui: &mut UI, x: f32, y: f32, text: &str, dim: bool) {
    let c = if dim {
        ui.theme.disabled_fg
    } else {
        ui.theme.label
    };
    ui.label(x, y, text, c, TEXT, Z + 0.3);
}

fn choices(
    ui: &mut UI,
    x: f32,
    y: &mut f32,
    w: f32,
    list: &[(String, String)],
    current: &str,
    id: &str,
) -> Option<String> {
    let mut picked = None;
    let mut cx = x;
    for (n, (value, text)) in list.iter().enumerate() {
        let bw = (text.chars().count() as f32 * 8.0 + 20.0).max(48.0);
        if cx + bw > x + w {
            cx = x;
            *y += BTN_H + 4.0;
        }
        let r = Rect::new(cx, *y, bw, BTN_H).with_z(Z + 0.2);
        let mark = (value == current).then_some(ui.theme.accent);
        if button_outlined(ui, r, text, true, &format!("{id}-{n}"), mark) {
            picked = Some(value.clone());
        }
        cx += bw + 4.0;
    }
    *y += BTN_H + PAD;
    picked
}

pub fn frame(world: &mut World, ui: &mut UI, config: ReviewConfig) {
    let dir = config.dir;
    world.insert_resource(SceneOverride(None));
    if world.resource::<Review>().is_err() {
        let r = Review::new(world, config);
        world.insert_resource(r);
    }
    settle(world);
    let list = Rect::new(0.0, TOP, LIST_W, ui.height - TOP).with_z(Z);
    let side = Rect::new(ui.width - SIDE_W, TOP, SIDE_W, ui.height - TOP).with_z(Z);
    let view = Rect::new(LIST_W, TOP, ui.width - LIST_W - SIDE_W, ui.height - TOP);
    ui.fill(list, ui.theme.panel_bg);
    ui.fill(side, ui.theme.panel_bg);
    ui.block_pointer(list);
    ui.block_pointer(side);

    let mut clicked = None;
    {
        let Ok(r) = world.resource_mut::<Review>() else {
            return;
        };
        let search = Rect::new(PAD, TOP + PAD, LIST_W - PAD * 2.0, 30.0).with_z(Z + 0.2);
        ui.add(TextInput::new(search, "review-search", &mut r.search).placeholder("buscar"));
        let toggle = Rect::new(PAD, TOP + PAD + 36.0, LIST_W - PAD * 2.0, BTN_H).with_z(Z + 0.2);
        let only = if r.only_options {
            "com estados"
        } else {
            "todos"
        };
        if button(ui, toggle, only, true, "review-only") {
            r.only_options = !r.only_options;
        }
        let body = Rect::new(
            PAD,
            TOP + PAD * 2.0 + 36.0 + BTN_H,
            LIST_W - PAD * 2.0,
            ui.height - TOP - PAD * 3.0 - 36.0 - BTN_H,
        )
        .with_z(Z + 0.1);
        let rows = r.listed();
        let picked = r.picked;
        let items = &r.items;
        let notes = &r.notes;
        let mut scroll = r.scroll;
        ui.add(ScrollView::new(
            body,
            "review-list",
            &mut scroll,
            |ui, (ox, oy)| {
                let mut y = oy;
                for &i in &rows {
                    let it = &items[i];
                    let row = Rect::new(ox, y, body.w, ROW_H).with_z(Z + 0.2);
                    let resp = ui.interact_id(row, ("review-row", i));
                    if picked == Some(i) {
                        ui.fill(row, ui.theme.selected.with_alpha(0.35));
                    } else if resp.hovered {
                        ui.fill(row, ui.theme.button_hover);
                    }
                    if resp.clicked {
                        clicked = Some(i);
                    }
                    let mark = match notes.get(&it.key).map_or(0, |n| n.rating) {
                        0 => "  ".to_string(),
                        n => format!("{n} "),
                    };
                    label(ui, ox + 4.0, y + 4.0, &format!("{mark}{}", it.key), false);
                    y += ROW_H;
                }
                (ox + body.w, y)
            },
        ));
        r.scroll = scroll;
    }
    if let Some(i) = clicked {
        pick(world, i);
    }

    let again = world
        .resource::<Review>()
        .ok()
        .and_then(|r| r.picked.filter(|_| r.shown.is_none()));
    if let Some(i) = again {
        pick(world, i);
    }

    let typing = ui.has_focus();
    orbit(world, view, typing);

    let x = side.x + PAD;
    let w = SIDE_W - PAD * 2.0;
    let mut y = TOP + PAD;
    let Ok(r) = world.resource::<Review>() else {
        return;
    };
    let Some(i) = r.picked else {
        label(ui, x, y, "escolha um prop na lista", true);
        return;
    };
    let item = r.items[i].clone();
    let chosen = r.chosen.clone();
    let rows = r.listed();
    let mut note = r.notes.get(&item.key).cloned().unwrap_or_default();
    let status = r.status.clone();

    label(ui, x, y, &item.key, false);
    y += TEXT + 4.0;
    label(ui, x, y, &item.room, true);
    y += TEXT + PAD;

    let at = rows.iter().position(|&n| n == i);
    let half = (w - 4.0) / 2.0;
    let prev = Rect::new(x, y, half, BTN_H).with_z(Z + 0.2);
    let next = Rect::new(x + half + 4.0, y, half, BTN_H).with_z(Z + 0.2);
    let mut go = None;
    if button(
        ui,
        prev,
        "anterior",
        at.is_some_and(|a| a > 0),
        "review-prev",
    ) {
        go = at.map(|a| rows[a - 1]);
    }
    if button(
        ui,
        next,
        "próximo",
        at.is_some_and(|a| a + 1 < rows.len()),
        "review-next",
    ) {
        go = at.map(|a| rows[a + 1]);
    }
    y += BTN_H + PAD;

    let mut new_choice = None;
    for (a, axis) in item.axes.iter().enumerate() {
        if axis.options.len() < 2 {
            continue;
        }
        label(ui, x, y, &axis.name, true);
        y += TEXT + 4.0;
        let current = chosen.get(a).map_or("", String::as_str);
        if let Some(v) = choices(
            ui,
            x,
            &mut y,
            w,
            &axis.options,
            current,
            &format!("review-axis-{a}"),
        ) {
            new_choice = Some((a, v));
        }
    }

    label(ui, x, y, "nota", true);
    y += TEXT + 4.0;
    let mut changed = false;
    let bw = (w - 16.0) / 5.0;
    for n in 1..=5u8 {
        let r = Rect::new(x + (n - 1) as f32 * (bw + 4.0), y, bw, BTN_H).with_z(Z + 0.2);
        let mark = (note.rating == n).then_some(ui.theme.accent);
        if button_outlined(
            ui,
            r,
            &n.to_string(),
            true,
            &format!("review-rate-{n}"),
            mark,
        ) {
            note.rating = if note.rating == n { 0 } else { n };
            changed = true;
        }
    }
    y += BTN_H + PAD;

    label(ui, x, y, "comentário", true);
    y += TEXT + 4.0;
    let area = Rect::new(x, y, w, NOTE_H).with_z(Z + 0.2);
    let field = ui.text_area(("review-note", item.key.as_str()), area, &mut note.comment);
    changed |= field.changed;
    y += NOTE_H + PAD;

    let shot = Rect::new(x, y, w, BTN_H).with_z(Z + 0.2);
    let mut capture = None;
    if button(ui, shot, "print da câmera", true, "review-print") {
        let mut parts = vec![item.key.clone()];
        parts.extend(chosen.iter().filter(|c| !c.is_empty()).cloned());
        let name = format!("{}-{}.png", parts.join("-"), note.prints.len() + 1);
        let rel = format!("{PRINTS_DIR}/{name}");
        capture = Some(CaptureRequest {
            path: PathBuf::from(dir).join(&rel),
            crop: [
                view.x / ui.width,
                view.y / ui.height,
                view.w / ui.width,
                view.h / ui.height,
            ],
        });
        note.prints.push(rel);
        changed = true;
    }
    y += BTN_H + 6.0;
    label(ui, x, y, &format!("{} prints", note.prints.len()), true);
    y += TEXT + 6.0;
    for p in note.prints.iter().rev().take(4) {
        label(ui, x, y, p, true);
        y += TEXT + 2.0;
    }
    if !status.is_empty() {
        label(ui, x, ui.height - PAD - TEXT, &status, true);
    }
    label(
        ui,
        view.x + PAD,
        view.y + PAD,
        "arrastar: girar   botão direito: mover   roda: zoom",
        true,
    );

    if let Some(c) = capture {
        world.insert_resource(c);
    }
    if let Ok(r) = world.resource_mut::<Review>() {
        if changed {
            r.notes.insert(item.key.clone(), note);
            r.status = format!("salvo em {}/{NOTES_FILE}", r.dir.display());
            r.save();
        }
        if let Some((a, v)) = &new_choice
            && let Some(slot) = r.chosen.get_mut(*a)
        {
            *slot = v.clone();
        }
    }
    if new_choice.is_some() {
        let (config, chosen) = world
            .resource::<Review>()
            .map(|r| (r.config, r.chosen.clone()))
            .expect("review");
        apply(world, item.entity, &config, &chosen);
    }
    if let Some(n) = go {
        pick(world, n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_round_trip() {
        let mut notes = BTreeMap::new();
        notes.insert(
            "mesa".to_string(),
            Note {
                rating: 3,
                comment: "perna \"torta\"\nsegunda linha".into(),
                prints: vec!["prints/mesa-1.png".into()],
            },
        );
        notes.insert("vazio".to_string(), Note::default());
        let dir = std::env::temp_dir().join(format!("tungsten-review-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(NOTES_FILE);
        std::fs::write(&path, notes_text(&notes)).unwrap();
        let back = load_notes(&path);
        assert_eq!(back.len(), 1);
        assert_eq!(back["mesa"].rating, 3);
        assert_eq!(back["mesa"].comment, notes["mesa"].comment);
        assert_eq!(back["mesa"].prints, notes["mesa"].prints);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
