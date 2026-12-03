use std::hash::Hash;

use crate::animation::Ease;
use crate::ui::immediate::{UI, key_hash};
use crate::ui::rect::Rect;
use crate::ui::style::Transition;
use crate::ui::widget::Widget;

const BORDER: f32 = 1.0;
const DIVIDER: f32 = 1.0;
const PRESS_TINT: f32 = 0.6;
const SELECTED_HOVER_TINT: f32 = 0.15;
const HOVER: Transition = Transition::new(0.08, Ease::OutCubic).exit(0.18, Ease::InOutQuad);
const SELECT: Transition = Transition::new(0.16, Ease::OutCubic).exit(0.2, Ease::InOutQuad);
const PRESS: Transition = Transition::new(0.06, Ease::OutQuad).exit(0.2, Ease::OutCubic);

pub struct ButtonGroup<'a> {
    rect: Rect,
    options: &'a [&'a str],
    selected: &'a mut usize,
    id: u64,
}

impl<'a> ButtonGroup<'a> {
    pub fn new(rect: Rect, options: &'a [&'a str], selected: &'a mut usize, id: impl Hash) -> Self {
        ButtonGroup {
            rect,
            options,
            selected,
            id: key_hash(id),
        }
    }

    fn segment_widths(&self, ui: &UI) -> Vec<f32> {
        let count = self.options.len() as f32;
        let inner = self.rect.w - 2.0 * BORDER - DIVIDER * (count - 1.0);
        let size = ui.theme.font_size;
        let texts: Vec<f32> = self
            .options
            .iter()
            .map(|label| ui.text_width(size, label))
            .collect();
        let extra = (inner - texts.iter().sum::<f32>()) / count;
        if extra <= 0.0 {
            return vec![inner / count; self.options.len()];
        }
        texts.into_iter().map(|w| w + extra).collect()
    }
}

impl Widget for ButtonGroup<'_> {
    type Out = bool;

    fn render(self, ui: &mut UI) -> bool {
        let Some(last) = self.options.len().checked_sub(1) else {
            return false;
        };
        let t = ui.theme;
        let r = self.rect;
        let current = (*self.selected).min(last);
        let mut next = current;
        let mut acted = false;

        if ui.is_focused(self.id) {
            let edit = ui.edit_input();
            if edit.left || edit.right {
                next = if edit.left {
                    next.saturating_sub(1)
                } else {
                    (next + 1).min(last)
                };
                acted = true;
                ui.mark_keyboard();
            }
            if edit.escape || (ui.clicked && !r.contains(ui.cursor)) {
                ui.set_focus(None);
            }
        }

        let widths = self.segment_widths(ui);
        let mut x = r.x + BORDER;
        let mut cells = Vec::with_capacity(widths.len());
        for (k, w) in widths.iter().enumerate() {
            let cell = Rect::new(x, r.y + BORDER, *w, r.h - 2.0 * BORDER).with_z(r.z + 0.001);
            x += w + DIVIDER;
            let resp = ui.interact_curved(cell, (self.id, k), HOVER);
            if resp.clicked {
                next = k;
                acted = true;
                ui.focus(self.id);
            }
            cells.push((cell, resp));
        }

        ui.field_box(r, ui.is_focused(self.id));
        let radius = (t.border_radius - BORDER).max(0.0);
        let size = t.font_size;
        for (k, (cell, resp)) in cells.into_iter().enumerate() {
            let target = f32::from(u8::from(k == next));
            let chosen = ui.transition((self.id, "selected", k), target, SELECT);
            let held = f32::from(u8::from(resp.pressed));
            let press = ui.transition((self.id, "press", k), held, PRESS);
            let idle = t
                .button_bg
                .lerp(t.button_hover, resp.hover())
                .lerp(t.button_active, press * PRESS_TINT);
            let lit = t
                .accent
                .lerp(t.button_fg, resp.hover() * SELECTED_HOVER_TINT)
                .lerp(t.button_active, press * PRESS_TINT);
            let left = if k == 0 { radius } else { 0.0 };
            let right = if k == last { radius } else { 0.0 };
            ui.fill_corners(
                cell,
                idle.lerp(lit, chosen),
                [left, right, right, left],
                0.0,
                t.panel_border,
            );
            let label = self.options[k];
            let tx = cell.x + (cell.w - ui.text_width(size, label)) / 2.0;
            let ty = cell.y + (cell.h - size) / 2.0;
            ui.label(tx, ty, label, t.button_fg, size, r.z + 0.002);
        }

        if acted && next != *self.selected {
            *self.selected = next;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Pointer;
    use crate::ui::input::EditInput;

    const OPTIONS: [&str; 3] = ["a", "b", "c"];

    fn frame(ui: &mut UI, at: (f32, f32), released: bool, edit: EditInput) {
        ui.begin(
            800.0,
            600.0,
            0.016,
            Pointer {
                pos: at,
                released,
                ..Default::default()
            },
        );
        ui.set_edit(edit);
    }

    fn render(ui: &mut UI, selected: &mut usize) -> bool {
        let row = Rect::new(0.0, 0.0, 302.0, 40.0);
        ui.add(ButtonGroup::new(row, &OPTIONS, selected, "group"))
    }

    fn keys(left: bool, right: bool) -> EditInput {
        EditInput {
            left,
            right,
            ..Default::default()
        }
    }

    #[test]
    fn click_picks_the_segment_under_the_pointer() {
        let mut ui = UI::new();
        let mut selected = 0;
        frame(&mut ui, (250.0, 20.0), true, EditInput::default());
        assert!(render(&mut ui, &mut selected));
        assert_eq!(selected, 2);
        frame(&mut ui, (250.0, 20.0), true, EditInput::default());
        assert!(!render(&mut ui, &mut selected));
    }

    #[test]
    fn hover_alone_keeps_the_selection() {
        let mut ui = UI::new();
        let mut selected = 0;
        frame(&mut ui, (150.0, 20.0), false, EditInput::default());
        assert!(!render(&mut ui, &mut selected));
        assert_eq!(selected, 0);
    }

    #[test]
    fn arrows_move_the_selection_only_while_focused() {
        let mut ui = UI::new();
        let mut selected = 1;
        frame(&mut ui, (500.0, 500.0), false, keys(false, true));
        assert!(!render(&mut ui, &mut selected));
        assert_eq!(selected, 1);
        frame(&mut ui, (150.0, 20.0), true, EditInput::default());
        assert!(!render(&mut ui, &mut selected));
        frame(&mut ui, (150.0, 20.0), false, keys(false, true));
        assert!(render(&mut ui, &mut selected));
        assert_eq!(selected, 2);
        frame(&mut ui, (150.0, 20.0), false, keys(false, true));
        assert!(!render(&mut ui, &mut selected));
        assert_eq!(selected, 2);
        frame(&mut ui, (150.0, 20.0), false, keys(true, false));
        assert!(render(&mut ui, &mut selected));
        assert_eq!(selected, 1);
    }

    #[test]
    fn clicking_elsewhere_drops_the_focus() {
        let mut ui = UI::new();
        let mut selected = 0;
        frame(&mut ui, (50.0, 20.0), true, EditInput::default());
        render(&mut ui, &mut selected);
        frame(&mut ui, (500.0, 500.0), true, EditInput::default());
        render(&mut ui, &mut selected);
        frame(&mut ui, (500.0, 500.0), false, keys(false, true));
        assert!(!render(&mut ui, &mut selected));
        assert_eq!(selected, 0);
    }

    #[test]
    fn out_of_range_selection_clamps_to_the_last_option() {
        let mut ui = UI::new();
        let mut selected = 9;
        frame(&mut ui, (500.0, 500.0), false, EditInput::default());
        assert!(!render(&mut ui, &mut selected));
        assert_eq!(selected, 9);
        frame(&mut ui, (250.0, 20.0), true, EditInput::default());
        assert!(render(&mut ui, &mut selected));
        assert_eq!(selected, 2);
        selected = 9;
        frame(&mut ui, (150.0, 20.0), true, EditInput::default());
        assert!(render(&mut ui, &mut selected));
        frame(&mut ui, (150.0, 20.0), false, keys(true, false));
        assert!(render(&mut ui, &mut selected));
        assert_eq!(selected, 0);
    }

    #[test]
    fn empty_options_render_nothing() {
        let mut ui = UI::new();
        let mut selected = 0;
        frame(&mut ui, (10.0, 10.0), true, EditInput::default());
        let row = Rect::new(0.0, 0.0, 100.0, 40.0);
        assert!(!ui.add(ButtonGroup::new(row, &[], &mut selected, "empty")));
        assert!(ui.draws.is_empty());
    }
}
