use std::collections::HashSet;
use std::hash::Hash;
use std::path::{Path, PathBuf};

use crate::ui::immediate::{UI, key_hash};
use crate::ui::rect::Rect;
use crate::ui::style::Styled;
use crate::ui::widget::{Button, ScrollView, Widget};

const ROW: f32 = 26.0;
const INDENT: f32 = 14.0;
const SCROLLBAR: f32 = 10.0;
const LABEL_PAD: f32 = 20.0;

#[derive(Clone, Default, Debug)]
pub struct DirTreeState {
    open: HashSet<String>,
    closed: HashSet<String>,
    pub scroll: (f32, f32),
}

impl DirTreeState {
    pub fn is_open(&self, key: &str, depth: usize) -> bool {
        if self.closed.contains(key) {
            false
        } else {
            self.open.contains(key) || depth == 0
        }
    }

    pub fn toggle(&mut self, key: &str, depth: usize) {
        if self.is_open(key, depth) {
            self.open.remove(key);
            self.closed.insert(key.to_string());
        } else {
            self.closed.remove(key);
            self.open.insert(key.to_string());
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DirRow {
    Folder {
        key: String,
        name: String,
        depth: usize,
        open: bool,
    },
    File {
        path: PathBuf,
        name: String,
        depth: usize,
    },
}

impl DirRow {
    pub fn depth(&self) -> usize {
        match self {
            DirRow::Folder { depth, .. } | DirRow::File { depth, .. } => *depth,
        }
    }
}

fn parts_of(root: &Path, path: &Path) -> Vec<String> {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

fn sort_key(parts: &[String]) -> Vec<(bool, String)> {
    let last = parts.len().saturating_sub(1);
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| (i == last, p.to_lowercase()))
        .collect()
}

pub fn scan(root: &Path, ext: Option<&str>) -> Vec<PathBuf> {
    crate::assets::read_dir_all(root)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| ext.is_none_or(|e| p.extension().and_then(|x| x.to_str()) == Some(e)))
        .collect()
}

pub fn dir_rows(root: &Path, files: &[PathBuf], state: &DirTreeState, search: &str) -> Vec<DirRow> {
    let needle = search.trim().to_lowercase();
    let mut sorted: Vec<(Vec<String>, &PathBuf)> = files
        .iter()
        .map(|p| (parts_of(root, p), p))
        .filter(|(parts, _)| needle.is_empty() || parts.join("/").to_lowercase().contains(&needle))
        .collect();
    sorted.sort_by_key(|(parts, _)| sort_key(parts));
    let mut out = Vec::new();
    let mut shown: HashSet<String> = HashSet::new();
    for (parts, path) in sorted {
        let dirs = &parts[..parts.len().saturating_sub(1)];
        let mut hidden = false;
        for depth in 0..dirs.len() {
            let key = dirs[..=depth].join("/");
            let open = !needle.is_empty() || state.is_open(&key, depth);
            if !hidden && shown.insert(key.clone()) {
                out.push(DirRow::Folder {
                    key,
                    name: dirs[depth].clone(),
                    depth,
                    open,
                });
            }
            hidden |= !open;
        }
        if !hidden {
            out.push(DirRow::File {
                path: path.clone(),
                name: parts.last().cloned().unwrap_or_default(),
                depth: dirs.len(),
            });
        }
    }
    out
}

pub fn fit_label(ui: &UI, size: f32, text: &str, w: f32) -> String {
    if ui.text_width(size, text) <= w {
        return text.to_string();
    }
    let mut out = text.to_string();
    while !out.is_empty() && ui.text_width(size, &format!("{out}...")) > w {
        out.pop();
    }
    format!("{out}...")
}

pub type FileLabel<'a> = &'a dyn Fn(&Path) -> Option<String>;

pub struct DirTree<'a> {
    rect: Rect,
    id: u64,
    root: &'a Path,
    files: &'a [PathBuf],
    state: &'a mut DirTreeState,
    selected: Option<&'a Path>,
    search: &'a str,
    label: Option<FileLabel<'a>>,
}

impl<'a> DirTree<'a> {
    pub fn new(
        rect: Rect,
        id: impl Hash,
        root: &'a Path,
        files: &'a [PathBuf],
        state: &'a mut DirTreeState,
    ) -> Self {
        DirTree {
            rect,
            id: key_hash(id),
            root,
            files,
            state,
            selected: None,
            search: "",
            label: None,
        }
    }

    pub fn selected(mut self, path: Option<&'a Path>) -> Self {
        self.selected = path;
        self
    }

    pub fn search(mut self, search: &'a str) -> Self {
        self.search = search;
        self
    }

    pub fn label(mut self, label: FileLabel<'a>) -> Self {
        self.label = Some(label);
        self
    }
}

impl Widget for DirTree<'_> {
    type Out = Option<PathBuf>;

    fn render(self, ui: &mut UI) -> Option<PathBuf> {
        let rows = dir_rows(self.root, self.files, self.state, self.search);
        let font = ui.theme.font_size;
        let mut clicked: Option<DirRow> = None;
        let (rect, id, selected, label) = (self.rect, self.id, self.selected, self.label);
        let mut scroll = self.state.scroll;
        ui.add(ScrollView::new(rect, id, &mut scroll, |ui, origin| {
            let mut y = origin.1;
            let w = rect.w - SCROLLBAR;
            for (i, row) in rows.iter().enumerate() {
                let indent = row.depth() as f32 * INDENT;
                let r = Rect::new(origin.0 + indent, y, w - indent, ROW - 2.0).with_z(rect.z + 0.1);
                let (text, on) = match row {
                    DirRow::Folder { name, open, .. } => {
                        (format!("{} {name}/", if *open { "-" } else { "+" }), false)
                    }
                    DirRow::File { path, name, .. } => {
                        let text = label.and_then(|f| f(path)).unwrap_or_else(|| name.clone());
                        (text, selected == Some(path.as_path()))
                    }
                };
                let text = fit_label(ui, font, &text, r.w - LABEL_PAD);
                if ui
                    .add(
                        Button::new(r, &text)
                            .id((id, i))
                            .enabled(!on)
                            .text_left()
                            .z(r.z),
                    )
                    .clicked()
                {
                    clicked = Some(row.clone());
                }
                y += ROW;
            }
            (origin.0 + w, y)
        }));
        self.state.scroll = scroll;
        match clicked? {
            DirRow::Folder { key, depth, .. } => {
                self.state.toggle(&key, depth);
                None
            }
            DirRow::File { path, .. } => Some(path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter()
            .map(|p| PathBuf::from(format!("root/{p}")))
            .collect()
    }

    fn names(rows: &[DirRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                DirRow::Folder { name, open, .. } => {
                    format!("{}{name}/", if *open { "-" } else { "+" })
                }
                DirRow::File { name, .. } => name.clone(),
            })
            .collect()
    }

    #[test]
    fn first_level_starts_open_and_folders_list_first() {
        let files = paths(&["b.toml", "station/x.toml", "station/deep/y.toml", "A.toml"]);
        let mut state = DirTreeState::default();
        let rows = dir_rows(Path::new("root"), &files, &state, "");
        assert_eq!(
            names(&rows),
            vec!["-station/", "+deep/", "x.toml", "A.toml", "b.toml"]
        );
        state.toggle("station/deep", 1);
        let rows = dir_rows(Path::new("root"), &files, &state, "");
        assert_eq!(
            names(&rows)[1..3],
            ["-deep/".to_string(), "y.toml".to_string()]
        );
        state.toggle("station", 0);
        let rows = dir_rows(Path::new("root"), &files, &state, "");
        assert_eq!(names(&rows), vec!["+station/", "A.toml", "b.toml"]);
    }

    #[test]
    fn rows_render_above_the_tree_rect() {
        let files = paths(&["station/x.toml", "a.toml"]);
        let mut state = DirTreeState::default();
        let mut ui = UI::new();
        ui.record_texts = true;
        ui.begin(800.0, 600.0, 0.016, crate::input::Pointer::default());
        let rect = Rect::new(10.0, 10.0, 200.0, 300.0).with_z(20.0);
        ui.add(DirTree::new(
            rect,
            "tree",
            Path::new("root"),
            &files,
            &mut state,
        ));
        let shown: Vec<&str> = ui
            .texts
            .iter()
            .filter(|t| t.rect.z >= rect.z)
            .map(|t| t.text.as_str())
            .collect();
        assert!(shown.iter().any(|t| t.contains("station")), "{shown:?}");
        assert!(shown.contains(&"x.toml"), "{shown:?}");
        assert!(shown.contains(&"a.toml"), "{shown:?}");
    }

    #[test]
    fn search_opens_matching_folders() {
        let files = paths(&["station/deep/y.toml", "a.toml"]);
        let mut state = DirTreeState::default();
        state.toggle("station", 0);
        let rows = dir_rows(Path::new("root"), &files, &state, "Y.T");
        assert_eq!(names(&rows), vec!["-station/", "-deep/", "y.toml"]);
    }

    #[test]
    fn labels_fit_their_width() {
        let ui = UI::new();
        let out = fit_label(
            &ui,
            16.0,
            "a very long label that does not fit at all",
            100.0,
        );
        assert!(ui.text_width(16.0, &out) <= 100.0);
        assert!(out.ends_with("..."));
    }
}
