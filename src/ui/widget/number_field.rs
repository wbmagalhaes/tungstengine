use crate::ui::focus::{NavOpts, Navigable};
use std::hash::Hash;

use crate::ui::immediate::{FieldLook, UI, key_hash};
use crate::ui::rect::Rect;
use crate::ui::widget::Widget;

const DRAG_SLOP: f32 = 3.0;

#[derive(Clone, Default, Debug)]
pub struct NumberEdit {
    pub text: String,
    drag: Option<(f32, f32, bool)>,
    focused: bool,
}

pub struct NumberField<'a> {
    rect: Rect,
    id: u64,
    value: &'a mut f32,
    state: &'a mut NumberEdit,
    range: (f32, f32),
    per_px: f32,
    decimals: usize,
    nav: NavOpts,
}

impl<'a> NumberField<'a> {
    pub fn new(rect: Rect, id: impl Hash, value: &'a mut f32, state: &'a mut NumberEdit) -> Self {
        NumberField {
            nav: NavOpts::default(),
            rect,
            id: key_hash(id),
            value,
            state,
            range: (f32::MIN, f32::MAX),
            per_px: 0.01,
            decimals: 2,
        }
    }

    pub fn range(mut self, min: f32, max: f32) -> Self {
        self.range = (min, max);
        self
    }

    pub fn per_px(mut self, per_px: f32) -> Self {
        self.per_px = per_px;
        self
    }

    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }
}


impl Navigable for NumberField<'_> {
    fn nav_opts(&mut self) -> &mut NavOpts {
        &mut self.nav
    }
}

impl Widget for NumberField<'_> {
    type Out = bool;

    fn render(self, ui: &mut UI) -> bool {
        let NumberField {
            rect,
            id,
            value,
            state,
            range,
            per_px,
            decimals,
            nav,
        } = self;
        let before = *value;
        let clamp = |v: f32| v.clamp(range.0, range.1);
        let focused = ui.focused_id() == Some(id);
        let over = rect.contains(ui.cursor());
        if ui.pointer_edge() && over && !focused {
            state.drag = Some((ui.cursor().0, *value, false));
        }
        let mut dragging = false;
        if let Some((x0, v0, moved)) = state.drag {
            let dx = ui.cursor().0 - x0;
            let moved = moved || dx.abs() > DRAG_SLOP;
            if ui.pointer_down() {
                if moved {
                    *value = clamp(v0 + dx * per_px);
                    dragging = true;
                }
                state.drag = Some((x0, v0, moved));
            } else {
                state.drag = None;
                if moved {
                    ui.set_focus(None);
                }
            }
        }
        let typing = focused && !dragging;
        if !typing {
            state.text = format!("{:.*}", decimals, *value);
        }
        let look = ui.theme.text();
        let field = FieldLook {
            px: look.font_size,
            radii: look.border_radius,
            placeholder: None,
            nav,
        };
        let entered = ui.field_line(id, rect, &mut state.text, field).entered;
        let now_focused = ui.focused_id() == Some(id);
        let left = state.focused && !now_focused;
        if (entered || left)
            && let Ok(v) = state.text.trim().replace(',', ".").parse::<f32>()
        {
            *value = clamp(v);
        }
        if dragging {
            ui.set_focus(None);
        }
        state.focused = ui.focused_id() == Some(id);
        *value != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Pointer;

    fn frame(
        ui: &mut UI,
        value: &mut f32,
        state: &mut NumberEdit,
        at: (f32, f32),
        pressed: bool,
        held: bool,
    ) -> bool {
        ui.begin(
            400.0,
            300.0,
            0.016,
            Pointer {
                pos: at,
                pressed,
                held,
                ..Default::default()
            },
        );
        let r = Rect::new(10.0, 10.0, 100.0, 24.0);
        ui.add(
            NumberField::new(r, "n", value, state)
                .range(0.0, 10.0)
                .per_px(0.1),
        )
    }

    #[test]
    fn dragging_changes_the_value_and_clamps() {
        let mut ui = UI::new();
        let mut v = 1.0;
        let mut st = NumberEdit::default();
        frame(&mut ui, &mut v, &mut st, (20.0, 20.0), true, true);
        assert!(frame(&mut ui, &mut v, &mut st, (40.0, 20.0), false, true));
        assert!((v - 3.0).abs() < 1e-4, "{v}");
        frame(&mut ui, &mut v, &mut st, (400.0, 20.0), false, true);
        assert_eq!(v, 10.0);
        frame(&mut ui, &mut v, &mut st, (400.0, 20.0), false, false);
        assert_eq!(st.text, "10.00");
    }
}
