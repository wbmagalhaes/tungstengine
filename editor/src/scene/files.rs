use std::path::{Path, PathBuf};

use uuid::Uuid;

use tungstengine::color::Color;
use tungstengine::ui::prelude::*;
use tungstengine::ui::{DirTree, DirTreeState, dir_rows};

use super::menu::{flat_button, list_item};
use super::state::DocKind;

pub const INPUT_ID: u64 = 9101;
const Z: f32 = 20.0;
const W: f32 = 420.0;
const ROW_H: f32 = 28.0;
const MAX_ROWS: usize = 14;

enum ComponentRow {
    Header(String),
    Item(String),
}

fn component_rows(groups: &[(String, Vec<String>)]) -> Vec<ComponentRow> {
    groups
        .iter()
        .flat_map(|(name, tags)| {
            std::iter::once(ComponentRow::Header(name.clone()))
                .chain(tags.iter().map(|t| ComponentRow::Item(t.clone())))
        })
        .collect()
}

pub struct Browse {
    pub files: Vec<PathBuf>,
    pub tree: DirTreeState,
}

impl Browse {
    pub fn new(files: Vec<PathBuf>) -> Self {
        Browse {
            files,
            tree: DirTreeState::default(),
        }
    }
}

pub enum Modal {
    Open(DocKind, Browse),
    SaveAs(DocKind, String),
    AddObject(Browse, Vec<(PathBuf, Uuid)>),
    AddComponent {
        groups: Vec<(String, Vec<String>)>,
        scroll: f32,
    },
}

pub enum Outcome {
    Open(DocKind, PathBuf),
    SaveAs(DocKind, PathBuf),
    Add(Option<Uuid>),
    AddComponent(String),
    Cancel,
}

pub fn list(kind: DocKind) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = tungstengine::assets::read_dir_all(kind.dir())
        .map(|all| {
            all.into_iter()
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(kind.ext()))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn browse_len(kind: DocKind, b: &Browse, empty: bool) -> usize {
    dir_rows(Path::new(kind.dir()), &b.files, &b.tree, "").len() + usize::from(empty)
}

fn browse(
    ui: &mut UI,
    panel: Rect,
    body_y: f32,
    kind: DocKind,
    b: &mut Browse,
    empty: bool,
) -> Option<Option<PathBuf>> {
    let mut y = body_y;
    if empty {
        let r = Rect::new(panel.x + 8.0, y, W - 16.0, ROW_H - 2.0).with_z(Z);
        if ui
            .add(Button::new(r, "Empty").id("browse-empty").text_left())
            .clicked()
        {
            return Some(None);
        }
        y += ROW_H;
    }
    let rows = browse_len(kind, b, false).clamp(1, MAX_ROWS);
    let list = Rect::new(panel.x + 8.0, y, W - 16.0, rows as f32 * ROW_H).with_z(Z);
    let root = Path::new(kind.dir());
    ui.add(DirTree::new(
        list,
        ("browse", kind.title()),
        root,
        &b.files,
        &mut b.tree,
    ))
    .map(Some)
}

pub fn frame(
    ui: &mut UI,
    modal: &mut Modal,
    enter: bool,
    escape: bool,
    wheel: f32,
) -> Option<Outcome> {
    let screen = Rect::new(0.0, 0.0, ui.width, ui.height).with_z(Z);
    ui.block_pointer(screen);
    ui.fill(screen, Color::BLACK.with_alpha(0.5));
    if escape {
        return Some(Outcome::Cancel);
    }

    let (kind, title) = match modal {
        Modal::Open(k, _) => (*k, format!("Open {}", k.title().to_lowercase())),
        Modal::SaveAs(k, _) => (*k, format!("Save {} as", k.title().to_lowercase())),
        Modal::AddObject(..) => (DocKind::Prefab, "Add object".to_string()),
        Modal::AddComponent { .. } => (DocKind::Prefab, "Add component".to_string()),
    };
    let rows = match modal {
        Modal::Open(_, b) => browse_len(kind, b, false).clamp(1, MAX_ROWS) as f32,
        Modal::SaveAs(..) => 1.0,
        Modal::AddObject(b, _) => browse_len(DocKind::Prefab, b, true).clamp(1, MAX_ROWS) as f32,
        Modal::AddComponent { groups, .. } => {
            component_rows(groups).len().clamp(1, MAX_ROWS) as f32
        }
    };
    let h = 96.0 + rows * ROW_H;
    let panel = Rect::new((ui.width - W) * 0.5, (ui.height - h) * 0.4, W, h).with_z(Z);
    ui.fill(panel, Color::SLATE_800);
    ui.add(
        Text::new(panel.x + 16.0, panel.y + 14.0, &title)
            .font_size(16.0)
            .fg(Color::GRAY_100)
            .z(Z),
    );
    if matches!(modal, Modal::Open(..) | Modal::SaveAs(..)) {
        ui.add(
            Text::new(panel.x + 16.0, panel.y + 36.0, kind.dir())
                .font_size(13.0)
                .fg(Color::GRAY_400)
                .z(Z),
        );
    }

    let body_y = panel.y + 58.0;
    let footer = Rect::new(panel.x + W - 96.0, panel.y + h - 34.0, 84.0, 26.0).with_z(Z);
    let mut out = None;
    match modal {
        Modal::Open(_, b) => {
            if b.files.is_empty() {
                ui.add(
                    Text::new(panel.x + 16.0, body_y + 6.0, "no files")
                        .font_size(14.0)
                        .fg(Color::GRAY_400)
                        .z(Z),
                );
            }
            if let Some(p) = browse(ui, panel, body_y, kind, b, false) {
                out = p.map(|p| Outcome::Open(kind, p));
            }
        }
        Modal::AddObject(b, ids) => {
            if let Some(p) = browse(ui, panel, body_y, DocKind::Prefab, b, true) {
                let id = p.and_then(|p| ids.iter().find(|(q, _)| *q == p).map(|(_, id)| *id));
                out = Some(Outcome::Add(id));
            }
        }
        Modal::AddComponent { groups, scroll } => {
            let rows = component_rows(groups);
            let list =
                Rect::new(panel.x, body_y, W, MAX_ROWS.min(rows.len()) as f32 * ROW_H).with_z(Z);
            let max = (rows.len() as f32 * ROW_H - list.h).max(0.0);
            if list.contains(ui.cursor) {
                *scroll = (*scroll - wheel * ROW_H).clamp(0.0, max);
            }
            ui.push_clip(list);
            for (i, row) in rows.iter().enumerate() {
                let y = body_y + i as f32 * ROW_H - *scroll;
                if y + ROW_H < list.y || y > list.y + list.h {
                    continue;
                }
                match row {
                    ComponentRow::Header(name) => {
                        ui.add(
                            Text::new(panel.x + 16.0, y + 8.0, name)
                                .font_size(12.0)
                                .fg(Color::SKY_300)
                                .z(Z),
                        );
                    }
                    ComponentRow::Item(tag) => {
                        let r = Rect::new(panel.x + 20.0, y, W - 28.0, ROW_H - 2.0).with_z(Z);
                        if list_item(ui, r, ("add-component", i), tag, false) {
                            out = Some(Outcome::AddComponent(tag.clone()));
                        }
                    }
                }
            }
            ui.pop_clip();
        }
        Modal::SaveAs(_, name) => {
            ui.focus(INPUT_ID);
            ui.add(TextInput::new(
                Rect::new(panel.x + 16.0, body_y, W - 32.0, ROW_H).with_z(Z),
                INPUT_ID,
                name,
            ));
            let ok = Rect::new(footer.x - 92.0, footer.y, 84.0, 26.0).with_z(Z);
            if (flat_button(ui, ok, "modal-save", "Save", true) || enter) && !name.trim().is_empty()
            {
                out = Some(Outcome::SaveAs(kind, kind.path_for(name)));
            }
        }
    }
    if flat_button(ui, footer, "modal-cancel", "Cancel", false) {
        out = Some(Outcome::Cancel);
    }
    out
}
