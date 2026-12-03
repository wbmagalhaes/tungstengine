use crate::ui::focus::{NavOpts, Navigable};
use std::f32::consts::FRAC_PI_2;
use std::hash::Hash;

use crate::animation::Ease;
use crate::ui::immediate::{UI, key_hash};
use crate::ui::rect::Rect;
use crate::ui::style::{ComputedStyle, LinearGradient, Transition};
use crate::ui::widget::Widget;

const INSET: f32 = 3.0;
const FILL_START_ALPHA: f32 = 0.4;
const FILL_END_ALPHA: f32 = 0.9;
const HOVER_TINT: f32 = 0.08;
const PRESS_TINT: f32 = 0.06;
const SLIDE: Transition = Transition::new(0.2, Ease::OutCubic);
const HOVER: Transition = Transition::new(0.08, Ease::OutCubic).exit(0.18, Ease::InOutQuad);
const PRESS: Transition = Transition::new(0.06, Ease::OutQuad).exit(0.2, Ease::OutCubic);

pub struct ButtonGroup<'a> {
    rect: Rect,
    options: &'a [&'a str],
    selected: &'a mut usize,
    id: u64,
    nav: NavOpts,
}

impl<'a> ButtonGroup<'a> {
    pub fn new(rect: Rect, options: &'a [&'a str], selected: &'a mut usize, id: impl Hash) -> Self {
        ButtonGroup {
            nav: NavOpts::default(),
            rect,
            options,
            selected,
            id: key_hash(id),
        }
    }

    fn segment_widths(&self, ui: &UI) -> Vec<f32> {
        let count = self.options.len() as f32;
        let inner = self.rect.w - INSET * (count + 1.0);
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

impl Navigable for ButtonGroup<'_> {
    fn nav_opts(&mut self) -> &mut NavOpts {
        &mut self.nav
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

        let focused = ui.focusable(self.id, r, self.nav);
        let step = if focused { ui.take_nav_x() } else { 0 };
        if step != 0 {
            next = (next as i32 + step).clamp(0, last as i32) as usize;
            acted = true;
        }

        let widths = self.segment_widths(ui);
        let inner_h = r.h - INSET * 2.0;
        let mut x = r.x + INSET;
        let mut cells = Vec::with_capacity(widths.len());
        for (k, w) in widths.iter().enumerate() {
            let cell = Rect::new(x, r.y + INSET, *w, inner_h).with_z(r.z);
            x += w + INSET;
            let resp = ui.interact_curved(cell, (self.id, k), HOVER);
            if resp.clicked {
                next = k;
                acted = true;
            }
            cells.push((cell, resp));
        }

        ui.field_box(r, focused && ui.nav_mode());
        let radius = (t.border_radius - INSET).max(0.0);
        let spot = ui.transition((self.id, "slide"), next as f32, SLIDE);
        let below = (spot.floor().max(0.0) as usize).min(last);
        let above = (below + 1).min(last);
        let blend = (spot - below as f32).clamp(0.0, 1.0);
        let (a, b) = (cells[below].0, cells[above].0);
        let pill = Rect::new(
            a.x + (b.x - a.x) * blend,
            a.y,
            a.w + (b.w - a.w) * blend,
            a.h,
        )
        .with_z(r.z + 0.001);
        let look = ComputedStyle {
            border_radius: [radius; 4],
            gradient: Some(LinearGradient {
                angle: FRAC_PI_2,
                from: t.accent.with_alpha(FILL_START_ALPHA),
                via: None,
                to: t.accent.with_alpha(FILL_END_ALPHA),
            }),
            ..ComputedStyle::BASE
        };
        ui.fill_styled(pill, t.accent, &look);

        let size = t.font_size;
        for (k, (cell, resp)) in cells.into_iter().enumerate() {
            let chosen = k == next;
            let held = f32::from(u8::from(resp.pressed));
            let press = ui.transition((self.id, "press", k), held, PRESS);
            let glow = if chosen {
                0.0
            } else {
                HOVER_TINT * resp.hover()
            };
            let tint = glow + PRESS_TINT * press;
            if tint > 0.0 {
                ui.fill_round(
                    cell.with_z(r.z + 0.001),
                    t.button_fg.with_alpha(tint),
                    radius,
                );
            }
            let ink = if chosen { t.button_fg } else { t.label };
            let label = self.options[k];
            let tx = cell.x + (cell.w - ui.text_width(size, label)) / 2.0;
            let ty = cell.y + (cell.h - size) / 2.0;
            ui.label(tx, ty, label, ink, size, r.z + 0.002);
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
    use crate::ui::focus::NavInput;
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
        ui.set_nav(NavInput {
            left: edit.left,
            right: edit.right,
            ..Default::default()
        });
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
