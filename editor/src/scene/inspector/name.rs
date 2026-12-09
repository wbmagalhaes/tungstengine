use crate::scene::menu::flat_button;
use tungstengine::color::Color;
use tungstengine::ui::prelude::*;

use super::form::{EDIT_H, Form};

const SLOT: u64 = 0;

const DELETE_W: f32 = 64.0;

pub fn draw(f: &mut Form, name: &mut Option<String>, fallback: &str) -> bool {
    let h = EDIT_H + 4.0;
    let mut delete = false;
    if f.visible(h) {
        let shown = name.clone().unwrap_or_else(|| fallback.to_string());
        let r = Rect::new(f.x, f.y + 2.0, f.w - DELETE_W - 4.0, EDIT_H);
        let del = Rect::new(f.x + f.w - DELETE_W, f.y + 2.0, DELETE_W, EDIT_H);
        f.ui.fill(del, Color::rgb(110, 32, 40));
        delete = flat_button(f.ui, del, "inspector-delete", "Delete", false);
        if let Some(t) = f.input(SLOT, r, shown) {
            let t = t.trim();
            *name = (!t.is_empty()).then(|| t.to_string());
        }
    }
    f.y += h;
    delete
}
