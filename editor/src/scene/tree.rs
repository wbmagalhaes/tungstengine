use std::collections::HashSet;
use std::path::Path;

use uuid::Uuid;

use tungstengine::color::Color;
use tungstengine::ecs::prelude::*;
use tungstengine::raycast::subtree;
use tungstengine::render::d3::Hidden;
use tungstengine::scene::GameObjDef;
use tungstengine::ui::DragEvent;
use tungstengine::ui::prelude::*;

use super::menu::{Cmd, flat_button};
use super::node::{self, NodeRef};
use super::state::{DocKind, EditorState, Placed};

const ROW_H: f32 = 24.0;
const INDENT: f32 = 14.0;
const HEADER_H: f32 = 32.0 + ROW_H + 8.0;
const SEARCH_ID: &str = "scene-tree-search";
const SEARCH_DEBOUNCE: f32 = 0.25;
const TREE_SCROLL: &str = "scene-tree";
pub const PREFAB_COLOR: Color = Color::SKY_300;

pub fn placed_label(p: &Placed, gameobjs: &[(Uuid, String)]) -> String {
    p.def
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .or_else(|| {
            p.def
                .from
                .and_then(|id| gameobjs.iter().find(|(g, _)| *g == id))
                .map(|(_, n)| n.clone())
        })
        .or_else(|| {
            p.mesh.as_ref().map(|m| {
                Path::new(m)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| m.clone())
            })
        })
        .unwrap_or_else(|| "Empty".into())
}

pub fn def_label(d: &GameObjDef, gameobjs: &[(Uuid, String)]) -> String {
    d.name
        .clone()
        .filter(|n| !n.is_empty())
        .or_else(|| {
            d.from
                .and_then(|id| gameobjs.iter().find(|(g, _)| *g == id))
                .map(|(_, n)| n.clone())
        })
        .or_else(|| {
            d.mesh().map(|m| {
                Path::new(&m)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or(m)
            })
        })
        .unwrap_or_else(|| "Node".into())
}

struct Row {
    node: NodeRef,
    depth: usize,
    label: String,
    has_children: bool,
    editable: bool,
    prefab: bool,
    inherited: Option<(NodeRef, usize, bool)>,
    key: String,
    own_key: String,
}

fn push_def(
    world: &World,
    out: &mut Vec<Row>,
    n: NodeRef,
    d: &GameObjDef,
    label: String,
    expanded: Option<&HashSet<Vec<usize>>>,
) {
    let gameobjs = world
        .resource::<EditorState>()
        .map(|s| s.gameobjs.clone())
        .unwrap_or_default();
    let base = node::base(world, &n);
    let inherited = base
        .as_ref()
        .map(|b| b.children.clone())
        .unwrap_or_default();
    let has_own = d.children.iter().any(|c| c.prefab_child.is_none());
    let depth = n.path.len();
    out.push(Row {
        node: n.clone(),
        depth,
        label,
        has_children: !inherited.is_empty() || has_own,
        editable: true,
        prefab: base.is_some(),
        inherited: None,
        key: def_key(world, d),
        own_key: d.key.clone(),
    });
    if expanded.is_some_and(|e| !e.contains(&n.key())) {
        return;
    }
    for (i, c) in inherited.iter().enumerate() {
        let removed = d.removed_children.contains(&i);
        let ov = d.children.iter().position(|o| o.prefab_child == Some(i));
        match ov.filter(|_| !removed) {
            Some(j) => {
                let mut path = n.path.clone();
                path.push(j);
                let child = NodeRef { root: n.root, path };
                let name = d.children[j]
                    .name
                    .clone()
                    .unwrap_or_else(|| def_label(c, &gameobjs));
                let at = out.len();
                push_def(world, out, child, &d.children[j], name, expanded);
                out[at].inherited = Some((n.clone(), i, false));
            }
            None => out.push(Row {
                node: n.clone(),
                depth: depth + 1,
                label: def_label(c, &gameobjs),
                has_children: false,
                editable: false,
                prefab: true,
                inherited: Some((n.clone(), i, removed)),
                key: def_key(world, c),
                own_key: String::new(),
            }),
        }
    }
    for (j, c) in d.children.iter().enumerate() {
        if c.prefab_child.is_some() {
            continue;
        }
        let mut path = n.path.clone();
        path.push(j);
        let child = NodeRef { root: n.root, path };
        push_def(world, out, child, c, def_label(c, &gameobjs), expanded);
    }
}

fn def_key(world: &World, d: &GameObjDef) -> String {
    if !d.key.is_empty() {
        return d.key.clone();
    }
    d.from
        .and_then(|id| {
            world
                .resource::<tungstengine::scene::Prefabs>()
                .ok()?
                .get(&id)
                .map(|t| t.key.clone())
        })
        .unwrap_or_default()
}

pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

fn applied_query(s: &EditorState, search: &str, now: f32) -> String {
    if search.is_empty() || now - s.tree_typed_at >= SEARCH_DEBOUNCE {
        search.to_string()
    } else {
        s.tree_query.clone()
    }
}

fn rows(world: &World, s: &EditorState, search: &str) -> Vec<Row> {
    let query = fold(search.trim());
    let expanded = query.is_empty().then_some(&s.expanded);
    let mut out = Vec::new();
    for (root, p) in s.placed.iter().enumerate() {
        let label = placed_label(p, &s.gameobjs);
        push_def(
            world,
            &mut out,
            NodeRef::root(root),
            &p.def,
            label,
            expanded,
        );
    }
    if query.is_empty() {
        return out;
    }
    let hits: Vec<bool> = out
        .iter()
        .map(|r| fold(&r.label).contains(&query) || fold(&r.key).contains(&query))
        .collect();
    let mut keep = hits.clone();
    for i in 0..out.len() {
        if !hits[i] {
            continue;
        }
        let mut depth = out[i].depth;
        for j in (0..i).rev() {
            if depth == 0 {
                break;
            }
            if out[j].depth < depth {
                keep[j] = true;
                depth = out[j].depth;
            }
        }
    }
    out.into_iter()
        .zip(keep)
        .filter_map(|(r, k)| k.then_some(r))
        .collect()
}

fn caret(ui: &mut UI, cx: f32, cy: f32, open: bool) {
    let color = Color::GRAY_400;
    if open {
        ui.triangle(
            (cx - 4.0, cy - 2.0),
            (cx + 4.0, cy - 2.0),
            (cx, cy + 3.0),
            color,
        );
    } else {
        ui.triangle(
            (cx - 2.0, cy - 4.0),
            (cx + 3.0, cy),
            (cx - 2.0, cy + 4.0),
            color,
        );
    }
}

fn eye(ui: &mut UI, cx: f32, cy: f32, open: bool, color: Color) {
    if open {
        ui.triangle((cx - 7.0, cy), (cx, cy - 4.5), (cx + 7.0, cy), color);
        ui.triangle((cx - 7.0, cy), (cx + 7.0, cy), (cx, cy + 4.5), color);
        ui.fill_round(
            Rect::new(cx - 2.5, cy - 2.5, 5.0, 5.0),
            Color::SLATE_900,
            2.5,
        );
    } else {
        ui.line((cx - 7.0, cy - 1.0), (cx, cy + 2.5), color, 1.5);
        ui.line((cx, cy + 2.5), (cx + 7.0, cy - 1.0), color, 1.5);
        for dx in [-4.0, 0.0, 4.0] {
            ui.line((cx + dx, cy + 1.5), (cx + dx * 1.3, cy + 5.0), color, 1.2);
        }
    }
}

fn warning(ui: &mut UI, cx: f32, cy: f32) {
    ui.triangle(
        (cx, cy - 6.0),
        (cx + 7.0, cy + 6.0),
        (cx - 7.0, cy + 6.0),
        Color::AMBER_400,
    );
    ui.fill(Rect::new(cx - 0.75, cy - 2.5, 1.5, 4.5), Color::SLATE_900);
    ui.fill(Rect::new(cx - 0.75, cy + 3.0, 1.5, 1.5), Color::SLATE_900);
}

type HiddenKey = (Uuid, Vec<usize>);

fn hidden_key(s: &EditorState, n: &NodeRef) -> Option<HiddenKey> {
    s.placed.get(n.root).map(|p| (p.def.id, n.path.clone()))
}

fn hidden_state(s: &EditorState, n: &NodeRef) -> (bool, bool) {
    let Some((id, path)) = hidden_key(s, n) else {
        return (false, false);
    };
    let own = s.hidden.contains(&(id, path.clone()));
    let inherited = (0..path.len()).any(|k| s.hidden.contains(&(id, path[..k].to_vec())));
    (own, inherited)
}

pub fn sync_hidden(world: &mut World) {
    let shown: Vec<Entity> = world.query::<(&Hidden,)>().map(|(e, _)| e).collect();
    for e in shown {
        world.remove::<Hidden>(e);
    }
    let Ok(s) = world.resource::<EditorState>() else {
        return;
    };
    let nodes: Vec<NodeRef> = s
        .hidden
        .iter()
        .filter_map(|(id, path)| {
            let root = s.placed.iter().position(|p| p.def.id == *id)?;
            Some(NodeRef {
                root,
                path: path.clone(),
            })
        })
        .collect();
    let mut hide: Vec<Entity> = if s.backdrop_hidden {
        world
            .query::<(&super::Backdrop,)>()
            .map(|(e, _)| e)
            .collect()
    } else {
        Vec::new()
    };
    for n in &nodes {
        if let Some(e) = node::entity(world, n) {
            hide.extend(subtree(world, e));
        }
    }
    for e in hide {
        world.insert(e, Hidden);
    }
}

fn follow_selection(world: &mut World) -> Option<Vec<usize>> {
    let s = world.resource_mut::<EditorState>().ok()?;
    let key = node::selected(s).map(|n| n.key());
    if key == s.tree_follow {
        return None;
    }
    s.tree_follow = key.clone();
    let key = key?;
    for k in 1..key.len() {
        s.expanded.insert(key[..k].to_vec());
    }
    Some(key)
}

fn reparent(world: &mut World, from: usize, child: usize, to: usize) {
    let src = NodeRef {
        root: from,
        path: vec![child],
    };
    let xf = node::world_xf(world, &src);
    let Some(at) = world.resource_mut::<EditorState>().ok().and_then(|s| {
        if from == to || to >= s.placed.len() || child >= s.placed.get(from)?.def.children.len() {
            return None;
        }
        let def = s.placed[from].def.children.remove(child);
        s.placed[to].def.children.push(def);
        s.expanded.insert(vec![to]);
        Some(s.placed[to].def.children.len() - 1)
    }) else {
        return;
    };
    node::respawn(world, from);
    node::respawn(world, to);

    let dst = NodeRef {
        root: to,
        path: vec![at],
    };

    if let Some(xf) = xf
        && node::world_xf(world, &dst).is_some_and(|now| !now.approx_eq(&xf, 1e-4))
    {
        node::set_world(world, &dst, xf, None);
    }

    if let Ok(s) = world.resource_mut::<EditorState>() {
        node::select(s, Some(dst));
    }
}

const DOUBLE_CLICK: f32 = 0.35;

pub fn frame(world: &mut World, ui: &mut UI, panel: Rect, escape: bool) -> Option<Cmd> {
    let follow = follow_selection(world);
    let misplaced = world
        .resource::<super::EditorHooks>()
        .ok()
        .and_then(|h| h.misplaced);
    let Ok(s) = world.resource::<EditorState>() else {
        return None;
    };
    let mut search = s.tree_search.clone();
    if escape && ui.has_focus() {
        search.clear();
    }
    let query = applied_query(s, &search, ui.elapsed());
    let searching = !query.trim().is_empty();
    let rows = rows(world, s, &query);
    let expanded = s.expanded.clone();
    let selected = node::selected(s);
    let can_add = s.doc == DocKind::Scene;
    let looks: Vec<(bool, bool, bool)> = rows
        .iter()
        .map(|row| {
            let (own, inherited) = hidden_state(s, &row.node);
            let wrong = row.editable
                && row.node.path.len() == 1
                && misplaced.is_some_and(|f| {
                    let parent = &s.placed[row.node.root].def;
                    node::world_xf(world, &row.node).is_some_and(|xf| f(parent, xf.position))
                });
            (own, inherited, wrong)
        })
        .collect();
    let dragging = s
        .tree_drag
        .dragging()
        .then(|| s.tree_drag.payload())
        .flatten();

    ui.fill(panel, Color::SLATE_900.with_alpha(0.94));
    ui.block_pointer(panel);
    ui.add(
        Text::new(panel.x + 10.0, panel.y + 8.0, "Hierarchy")
            .font_size(15.0)
            .fg(Color::GRAY_200),
    );
    let mut cmd = None;
    if can_add
        && flat_button(
            ui,
            Rect::new(panel.x + panel.w - 32.0, panel.y + 4.0, 26.0, 24.0),
            "tree-add",
            "+",
            false,
        )
    {
        cmd = Some(Cmd::AddObject);
    }

    let search_rect = Rect::new(panel.x + 8.0, panel.y + 32.0, panel.w - 16.0, ROW_H + 2.0);
    ui.add(
        TextInput::new(search_rect, SEARCH_ID, &mut search)
            .placeholder("search")
            .clearable(),
    );
    let list = Rect::new(panel.x, panel.y + HEADER_H, panel.w, panel.h - HEADER_H);
    let content_h = rows.len() as f32 * ROW_H;
    if let Some(key) = follow
        && let Some(i) = rows.iter().position(|r| r.editable && r.node.key() == key)
    {
        let top = i as f32 * ROW_H;
        let now = ui.scroll_offset(TREE_SCROLL).1;
        let want = if top < now {
            top
        } else if top + ROW_H > now + list.h {
            top + ROW_H - list.h
        } else {
            now
        };
        ui.set_scroll_offset(TREE_SCROLL, (0.0, want.max(0.0)));
    }
    let offset = ui.scroll_y(TREE_SCROLL, list, content_h);

    let eye_x = list.x + list.w - 22.0;
    let warn_x = eye_x - 22.0;
    let button_x = warn_x - 12.0;
    let mut select = None;
    let mut double = false;
    let mut toggle = None;
    let mut toggle_child = None;
    let mut toggle_hidden = None;
    let mut create = None;
    let mut grab = None;
    let mut drop_on = None;
    ui.push_clip(list);
    for (i, row) in rows.iter().enumerate() {
        let y = list.y + i as f32 * ROW_H - offset;
        if y + ROW_H < list.y || y > list.y + list.h {
            continue;
        }
        let (own_hidden, inherited_hidden, wrong) = looks[i];
        let r = Rect::new(list.x, y, list.w, ROW_H);
        let x = list.x + 8.0 + row.depth as f32 * INDENT;
        let hit = ui.interact_id(r, ("tree", i, row.node.key()));
        let is_selected = row.editable && selected.as_ref() == Some(&row.node);
        let target = dragging.is_some() && row.editable && row.node.path.is_empty();
        if is_selected {
            ui.fill(r, ui.theme.selected.with_alpha(0.15));
        } else if target && hit.hovered() {
            ui.fill(r, Color::BLUE_900);
        } else if hit.hovered() {
            ui.fill(r, Color::SLATE_800);
        }
        if target && hit.hovered() {
            drop_on = Some(row.node.root);
        }
        if row.has_children {
            caret(
                ui,
                x + 5.0,
                y + ROW_H * 0.5,
                searching || expanded.contains(&row.node.key()),
            );
        }
        let dim = own_hidden || inherited_hidden;
        let fg = match (row.editable, row.prefab, row.depth) {
            (false, _, _) => Color::GRAY_500,
            (_, true, _) => PREFAB_COLOR,
            (_, _, 0) => Color::GRAY_100,
            _ => Color::GRAY_300,
        };
        let fg = if is_selected { ui.theme.selected } else { fg };
        let fg = if dim { fg.with_alpha(0.45) } else { fg };
        ui.add(
            Text::new(x + 14.0, y + 4.0, &row.label)
                .font_size(14.0)
                .fg(fg)
                .truncate((button_x - x - 18.0).max(0.0)),
        );
        if !row.own_key.is_empty() {
            let kx = x + 14.0 + ui.text_width(14.0, &row.label) + 10.0;
            let own = row.own_key.clone();
            if kx < button_x - 30.0 {
                ui.add(
                    Text::new(kx, y + 6.0, &own)
                        .font_size(12.0)
                        .fg(Color::GRAY_500)
                        .truncate(button_x - kx - 8.0),
                );
            }
        }
        if wrong {
            warning(ui, warn_x, y + ROW_H * 0.5);
        }
        let eye_rect = Rect::new(eye_x - 10.0, y + 2.0, 20.0, ROW_H - 4.0);
        if row.editable {
            let over = eye_rect.contains(ui.cursor);
            let color = match (own_hidden, inherited_hidden, over) {
                (_, _, true) => Color::GRAY_100,
                (true, _, _) => Color::GRAY_300,
                (false, true, _) => Color::GRAY_500.with_alpha(0.5),
                _ => Color::GRAY_500,
            };
            eye(
                ui,
                eye_x,
                y + ROW_H * 0.5,
                !(own_hidden || inherited_hidden),
                color,
            );
        }
        let on_button = ui.cursor.0 > button_x - 14.0 && (row.inherited.is_some() || row.editable);
        if let Some((parent, ci, removed)) = &row.inherited {
            let (ci, removed) = (*ci, *removed);
            if removed {
                let lw = ui.text_width(14.0, &row.label);
                ui.fill(
                    Rect::new(x + 14.0, y + ROW_H * 0.5, lw.min(button_x - x - 18.0), 1.0),
                    Color::GRAY_500,
                );
            }
            if hit.hovered() || removed {
                let b = Rect::new(button_x - 26.0, y + 2.0, 20.0, ROW_H - 4.0);
                if flat_button(
                    ui,
                    b,
                    ("tree-inherited", i),
                    if removed { "↺" } else { "×" },
                    false,
                ) {
                    toggle_child = Some((parent.clone(), ci));
                }
            }
        }
        if hit.clicked() && row.editable && eye_rect.contains(ui.cursor) {
            toggle_hidden = Some(row.node.clone());
        } else if hit.clicked() && !on_button {
            if row.has_children && ui.cursor.0 < x + 14.0 {
                toggle = Some(row.node.key());
            } else if row.editable {
                select = Some(row.node.clone());
            } else if let Some((parent, ci, false)) = &row.inherited {
                create = Some((parent.clone(), *ci));
            }
        }
        if hit.pressed() && row.editable && row.node.path.len() == 1 && !on_button {
            grab = Some(((row.node.root, row.node.path[0]), (r.x, r.y)));
        }
    }
    ui.pop_clip();
    if let Some(payload) = dragging {
        let (cx, cy) = ui.cursor;
        let label = rows
            .iter()
            .find(|r| r.editable && r.node.root == payload.0 && r.node.path == [payload.1])
            .map(|r| r.label.clone())
            .unwrap_or_default();
        ui.add(
            Text::new(cx + 12.0, cy + 4.0, &label)
                .font_size(14.0)
                .fg(Color::GRAY_100),
        );
    }

    let now = ui.elapsed();
    let cursor = ui.cursor;
    let down = ui.pointer_down();
    let mut dropped = None;
    if let Ok(s) = world.resource_mut::<EditorState>() {
        if search != s.tree_search {
            s.tree_typed_at = now;
        }
        s.tree_query = if search.is_empty() {
            String::new()
        } else {
            query
        };
        s.tree_search = search;
        if let Some((payload, anchor)) = grab
            && s.tree_drag.payload().is_none()
        {
            s.tree_drag.pick(payload, cursor, anchor);
        }
        if let DragEvent::Dropped { payload, .. } = s.tree_drag.update(cursor, false, !down, false)
            && let Some(to) = drop_on
        {
            dropped = Some((payload, to));
        }
        if let Some(k) = toggle
            && !s.expanded.remove(&k)
        {
            s.expanded.insert(k);
        }
        if let Some(n) = select {
            let now = std::time::Instant::now();
            let key = n.key();
            double = s.tree_click.as_ref().is_some_and(|(k, t)| {
                *k == key && now.duration_since(*t).as_secs_f32() < DOUBLE_CLICK
            });
            s.tree_click = (!double).then_some((key, now));
            node::select(s, Some(n));
        }
        if let Some(n) = toggle_hidden
            && let Some(k) = hidden_key(s, &n)
            && !s.hidden.remove(&k)
        {
            s.hidden.insert(k);
        }
    }
    if let Some(((from, child), to)) = dropped {
        reparent(world, from, child, to);
    }
    if let Some((parent, ci)) = create
        && let Some(n) = node::override_child(world, &parent, ci)
        && let Ok(s) = world.resource_mut::<EditorState>()
    {
        s.expanded.insert(parent.key());
        node::select(s, Some(n));
    }
    if let Some((n, ci)) = toggle_child {
        if let Ok(s) = world.resource_mut::<EditorState>()
            && let Some(d) = node::def_mut(s, &n)
        {
            if d.removed_children.contains(&ci) {
                d.removed_children.retain(|c| *c != ci);
            } else {
                d.removed_children.push(ci);
                d.removed_children.sort_unstable();
            }
        }
        node::respawn(world, n.root);
    }
    if double {
        return Some(Cmd::Focus);
    }
    cmd
}
