use crate::animation::{Curve, Key, MAX_KEYS, Wrap};
use crate::ui::immediate::UI;
use crate::ui::rect::Rect;
use crate::ui::widget::{ContextMenu, ContextState, MenuItem, NumberEdit, NumberField, Widget};

const POINT: f32 = 5.0;
const HIT: f32 = 8.0;
const CLICK_SLOP: f32 = 4.0;
const MENU: [&str; 5] = ["Delete", "Smooth", "Linear", "Flat", "Edit..."];
const FIELDS: f32 = 26.0;
const FIELD_W: f32 = 90.0;
const DOUBLE_CLICK: f32 = 0.35;
const POP_W: f32 = 220.0;
const POP_ROW: f32 = 26.0;
const HANDLE_PX: f32 = 42.0;
const SEGMENTS: usize = 96;
const RULER: f32 = 18.0;
const RULER_FONT: f32 = 11.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    Key(usize),
    In(usize),
    Out(usize),
    Head,
}

#[derive(Clone, Default, Debug)]
pub struct CurveEdit {
    pub selected: Option<usize>,
    pub spans: Vec<(f32, f32)>,
    grab: Option<Grab>,
    frozen: Option<(f32, f32)>,
    press: Option<(f32, f32)>,
    menu: ContextState,
    menu_key: Option<usize>,
    last_press: Option<(usize, f32)>,
    popover: Option<(usize, Key)>,
    pop_fields: [NumberEdit; 4],
    row_fields: [NumberEdit; 2],
}

pub fn set_key_exact(curve: &mut Curve, i: usize, t: f32, v: f32, tin: f32, tout: f32) -> bool {
    let mut keys = curve.key_list();
    let n = keys.len();
    if i >= n {
        return false;
    }
    let t = if i == 0 {
        keys[0].t
    } else if i + 1 == n {
        keys[n - 1].t
    } else {
        t.clamp(keys[i - 1].t + 1e-3, keys[i + 1].t - 1e-3)
    };
    keys[i] = Key::new(t, v, tin, tout);
    *curve = curve.with_keys(&keys);
    true
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PointOp {
    Delete,
    Smooth,
    Linear,
    Flat,
}

pub fn edit_point(curve: &mut Curve, i: usize, op: PointOp) -> bool {
    let mut keys = curve.key_list();
    let n = keys.len();
    if i >= n {
        return false;
    }
    let prev = (i > 0).then(|| keys[i - 1]);
    let next = (i + 1 < n).then(|| keys[i + 1]);
    let k = keys[i];
    let toward = |a: Key, b: Key| (b.v - a.v) / (b.t - a.t).max(1e-4);
    match op {
        PointOp::Delete => {
            if prev.is_none() || next.is_none() {
                return false;
            }
            keys.remove(i);
        }
        PointOp::Smooth => {
            let slope = match (prev, next) {
                (Some(p), Some(q)) => toward(p, q),
                (None, Some(q)) => toward(k, q),
                (Some(p), None) => toward(p, k),
                (None, None) => 0.0,
            };
            keys[i].tin = slope;
            keys[i].tout = slope;
        }
        PointOp::Linear => {
            keys[i].tin = prev.map_or(0.0, |p| toward(p, k));
            keys[i].tout = next.map_or(0.0, |q| toward(k, q));
        }
        PointOp::Flat => {
            keys[i].tin = 0.0;
            keys[i].tout = 0.0;
        }
    }
    *curve = curve.with_keys(&keys);
    true
}

impl CurveEdit {
    pub fn scrubbing(&self) -> bool {
        self.grab == Some(Grab::Head)
    }

    pub fn reset(&mut self) {
        *self = CurveEdit::default();
    }
}

pub struct CurveEditor<'a> {
    rect: Rect,
    curve: &'a mut Curve,
    state: &'a mut CurveEdit,
    head: &'a mut f32,
    seconds: Option<f32>,
}

impl<'a> CurveEditor<'a> {
    pub fn seconds(mut self, seconds: f32) -> Self {
        self.seconds = Some(seconds);
        self
    }

    pub fn new(
        rect: Rect,
        curve: &'a mut Curve,
        state: &'a mut CurveEdit,
        head: &'a mut f32,
    ) -> Self {
        CurveEditor {
            rect,
            curve,
            state,
            head,
            seconds: None,
        }
    }
}

struct Canvas {
    rect: Rect,
    lo: f32,
    hi: f32,
    span: f32,
}

impl Canvas {
    fn to_px(&self, t: f32, v: f32) -> (f32, f32) {
        let y = (v - self.lo) / (self.hi - self.lo).max(1e-4);
        (
            self.rect.x + t * self.span * self.rect.w,
            self.rect.y + self.rect.h * (1.0 - y),
        )
    }

    fn value_at(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let t = (x - self.rect.x) / (self.rect.w * self.span);
        let k = 1.0 - (y - self.rect.y) / self.rect.h;
        (t, self.lo + k * (self.hi - self.lo))
    }

    fn handle(&self, key: Key, out: bool) -> (f32, f32) {
        let slope = if out { key.tout } else { key.tin };
        let sx = self.rect.w * self.span;
        let sy = self.rect.h / (self.hi - self.lo).max(1e-4);
        let (dx, dy) = (sx, -slope * sy);
        let len = (dx * dx + dy * dy).sqrt().max(1e-4);
        let sign = if out { 1.0 } else { -1.0 };
        let at = self.to_px(key.t, key.v);
        (
            at.0 + sign * dx / len * HANDLE_PX,
            at.1 + sign * dy / len * HANDLE_PX,
        )
    }
}

fn range_of(curve: &Curve) -> (f32, f32) {
    let mut lo: f32 = 0.0;
    let mut hi: f32 = 1.0;
    for i in 0..=SEGMENTS {
        let v = curve.eval(i as f32 / SEGMENTS as f32);
        lo = lo.min(v);
        hi = hi.max(v);
    }
    for k in curve.key_list() {
        lo = lo.min(k.v);
        hi = hi.max(k.v);
    }
    let pad = (hi - lo) * 0.12;
    (lo - pad, hi + pad)
}

fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) <= HIT
}

fn pick(canvas: &Canvas, keys: &[Key], selected: Option<usize>, at: (f32, f32)) -> Option<Grab> {
    if let Some(i) = selected
        && let Some(k) = keys.get(i)
    {
        if i + 1 < keys.len() && near(canvas.handle(*k, true), at) {
            return Some(Grab::Out(i));
        }
        if i > 0 && near(canvas.handle(*k, false), at) {
            return Some(Grab::In(i));
        }
    }
    keys.iter()
        .position(|k| near(canvas.to_px(k.t, k.v), at))
        .map(Grab::Key)
}

fn op_of(p: usize) -> PointOp {
    [
        PointOp::Delete,
        PointOp::Smooth,
        PointOp::Linear,
        PointOp::Flat,
    ][p.min(3)]
}

fn span_at(canvas: &Canvas, curve: &Curve, at: (f32, f32)) -> Option<(f32, f32)> {
    let (t, _) = canvas.value_at(at);
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    let on = canvas.to_px(t, curve.shape(t));
    if (on.1 - at.1).abs() > HIT {
        return None;
    }
    let keys = curve.baked().key_list();
    keys.windows(2)
        .find(|w| t >= w[0].t && t <= w[1].t)
        .map(|w| (w[0].t, w[1].t))
}

fn drag(canvas: &Canvas, keys: &mut [Key], grab: Grab, at: (f32, f32)) {
    let (t, v) = canvas.value_at(at);
    let n = keys.len();
    match grab {
        Grab::Key(i) => {
            let lo = if i == 0 { 0.0 } else { keys[i - 1].t + 0.01 };
            let hi = if i + 1 == n {
                1.0
            } else {
                keys[i + 1].t - 0.01
            };
            keys[i].t = if i == 0 {
                0.0
            } else if i + 1 == n {
                1.0
            } else {
                t.clamp(lo, hi)
            };
            keys[i].v = v;
        }
        Grab::Out(i) => {
            let dt = (t - keys[i].t).max(1e-3);
            keys[i].tout = (v - keys[i].v) / dt;
        }
        Grab::In(i) => {
            let dt = (keys[i].t - t).max(1e-3);
            keys[i].tin = (keys[i].v - v) / dt;
        }
        Grab::Head => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    ui: &mut UI,
    canvas: &Canvas,
    ruler: Rect,
    curve: &Curve,
    selected: Option<usize>,
    spans: &[(f32, f32)],
    head: f32,
    seconds: Option<f32>,
) {
    let th = ui.theme;
    let r = canvas.rect;
    let z = r.z;
    ui.fill(r.with_z(z + 0.01), th.field_bg);
    ui.fill(ruler.with_z(z + 0.01), th.track_off);
    for i in 0..=10 {
        let x = r.x + r.w * i as f32 / 10.0;
        let color = if i % 5 == 0 {
            th.track_hover
        } else {
            th.button_bg
        };
        ui.line_z((x, r.y), (x, r.y + r.h), color, 1.0, z + 0.02);
        ui.line_z(
            (x, ruler.y),
            (x, ruler.y + ruler.h * 0.5),
            th.accent,
            1.0,
            z + 0.02,
        );
        if let Some(total) = seconds
            && i % 2 == 0
        {
            let text = format!("{:.2}s", total * i as f32 / 10.0);
            let w = ui.text_width(RULER_FONT, &text);
            let tx = (x + 3.0).min(r.x + r.w - w - 2.0);
            ui.label(
                tx,
                ruler.y + 2.0,
                &text,
                th.disabled_fg,
                RULER_FONT,
                z + 0.03,
            );
        }
    }
    let step = if canvas.hi - canvas.lo > 3.0 {
        1.0
    } else {
        0.25
    };
    let mut v = (canvas.lo / step).ceil() * step;
    while v <= canvas.hi {
        let y = canvas.to_px(0.0, v).1;
        let major = v.abs() < 1e-4 || (v - 1.0).abs() < 1e-4;
        let color = if major { th.track_hover } else { th.button_bg };
        ui.line_z((r.x, y), (r.x + r.w, y), color, 1.0, z + 0.02);
        if major {
            ui.label(
                r.x + 4.0,
                y - 16.0,
                &format!("{v:.0}"),
                th.disabled_fg,
                12.0,
                z + 0.03,
            );
        }
        v += step;
    }
    let mut last = canvas.to_px(0.0, curve.shape(0.0));
    for i in 1..=SEGMENTS {
        let t = i as f32 / SEGMENTS as f32;
        let p = canvas.to_px(t, curve.shape(t));
        let t0 = (i - 1) as f32 / SEGMENTS as f32;
        let on = spans.iter().any(|(a, b)| t0 >= *a - 1e-5 && t <= *b + 1e-5);
        let (color, width) = if on {
            (th.accent, 4.0)
        } else {
            (th.value, 2.0)
        };
        ui.line_z(last, p, color, width, z + 0.04);
        last = p;
    }
    if curve.wrap() == Wrap::PingPong {
        let mirror = |t: f32| {
            let (x, y) = canvas.to_px(t, curve.shape(t));
            (r.x + r.w - (x - r.x), y)
        };
        let mut last = mirror(1.0);
        for i in (0..SEGMENTS).rev() {
            let p = mirror(i as f32 / SEGMENTS as f32);
            ui.line_z(last, p, th.value.with_alpha(0.35), 2.0, z + 0.04);
            last = p;
        }
    }
    let keys = curve.key_list();
    for (i, k) in keys.iter().enumerate() {
        let at = canvas.to_px(k.t, k.v);
        if selected == Some(i) {
            for (out, show) in [(false, i > 0), (true, i + 1 < keys.len())] {
                if show {
                    let h = canvas.handle(*k, out);
                    ui.line_z(at, h, th.label, 1.0, z + 0.05);
                    let hr = Rect::new(
                        h.0 - POINT * 0.8,
                        h.1 - POINT * 0.8,
                        POINT * 1.6,
                        POINT * 1.6,
                    );
                    ui.fill(hr.with_z(z + 0.06), th.label);
                }
            }
        }
        if selected == Some(i) {
            let ring = POINT * 1.8;
            let rr = Rect::new(at.0 - ring, at.1 - ring, ring * 2.0, ring * 2.0);
            ui.fill_bordered(
                rr.with_z(z + 0.055),
                th.selected.with_alpha(0.25),
                ring,
                1.5,
                th.selected,
            );
        }
        let color = if selected == Some(i) {
            th.selected
        } else {
            th.mark
        };
        let pr = Rect::new(at.0 - POINT, at.1 - POINT, POINT * 2.0, POINT * 2.0);
        ui.fill(pr.with_z(z + 0.06), color);
    }
    let x = r.x + r.w * head;
    ui.line_z((x, r.y), (x, ruler.y + ruler.h), th.danger, 1.0, z + 0.05);
    let knob = Rect::new(x - 5.0, ruler.y + 2.0, 10.0, ruler.h - 4.0);
    ui.fill(knob.with_z(z + 0.06), th.danger);
    let dot = (x, canvas.to_px(0.0, curve.eval(head)).1);
    let dr = Rect::new(dot.0 - 4.0, dot.1 - 4.0, 8.0, 8.0);
    ui.fill(dr.with_z(z + 0.07), th.danger);
}

impl Widget for CurveEditor<'_> {
    type Out = bool;

    fn render(self, ui: &mut UI) -> bool {
        let CurveEditor {
            rect,
            curve,
            state,
            head,
            seconds,
        } = self;
        let fields_row = Rect::new(rect.x, rect.y + rect.h - FIELDS, rect.w, FIELDS).with_z(rect.z);
        let ruler =
            Rect::new(rect.x, rect.y + rect.h - FIELDS - RULER, rect.w, RULER).with_z(rect.z);
        let area =
            Rect::new(rect.x, rect.y, rect.w, (rect.h - RULER - FIELDS).max(1.0)).with_z(rect.z);
        let (lo, hi) = state.frozen.unwrap_or_else(|| range_of(curve));
        let canvas = Canvas {
            rect: area,
            lo,
            hi,
            span: curve.wrap().span(),
        };
        let cursor = ui.cursor;
        let before = *curve;
        let menu_was_open = state.menu.open;
        if menu_was_open {
            let items = MENU.map(MenuItem::new);
            let picked = ui.add(ContextMenu::new(
                &mut state.menu,
                &items,
                ("curve-menu", rect.x as i32, rect.y as i32),
            ));
            if let (Some(p), Some(i)) = (picked, state.menu_key) {
                if p == 4 {
                    if let Some(k) = curve.key_list().get(i) {
                        state.popover = Some((i, *k));
                    }
                } else if edit_point(curve, i, op_of(p)) && op_of(p) == PointOp::Delete {
                    state.selected = None;
                }
            }
            if !state.menu.open {
                state.menu_key = None;
            }
        }
        let busy = menu_was_open;
        if !busy && ui.pointer_edge() && ruler.contains(cursor) {
            state.grab = Some(Grab::Head);
        } else if !busy && ui.pointer_edge() && area.contains(cursor) {
            let keys = curve.key_list();
            state.grab = pick(&canvas, &keys, state.selected, cursor);
            match state.grab {
                Some(Grab::Key(i) | Grab::In(i) | Grab::Out(i)) => {
                    if matches!(curve, Curve::Ease(_)) {
                        *curve = curve.baked();
                    }
                    state.selected = Some(i);
                    state.spans.clear();
                    state.frozen = Some((lo, hi));
                    let now = ui.time();
                    if matches!(state.grab, Some(Grab::Key(_)))
                        && state
                            .last_press
                            .is_some_and(|(j, at)| j == i && now - at < DOUBLE_CLICK)
                        && let Some(k) = curve.key_list().get(i)
                    {
                        state.popover = Some((i, *k));
                        state.grab = None;
                        state.frozen = None;
                    }
                    state.last_press = Some((i, now));
                }
                _ => match span_at(&canvas, curve, cursor) {
                    Some(span) => {
                        let shift = ui.edit_input().shift;
                        if !shift {
                            state.spans.clear();
                        }
                        match state.spans.iter().position(|s| *s == span) {
                            Some(i) if shift => {
                                state.spans.remove(i);
                            }
                            Some(_) => {}
                            None => state.spans.push(span),
                        }
                        state.selected = None;
                    }
                    None => {
                        state.spans.clear();
                        state.press = Some(cursor);
                    }
                },
            }
        }
        if !busy && ui.pointer_right() && area.contains(cursor) {
            let keys = curve.key_list();
            if let Some(Grab::Key(i)) = pick(&canvas, &keys, None, cursor) {
                if matches!(curve, Curve::Ease(_)) {
                    *curve = curve.baked();
                }
                state.selected = Some(i);
                state.menu_key = Some(i);
                state.menu.open_at(cursor);
            }
        }
        if let Some(g) = state.grab {
            if !ui.pressed {
                state.grab = None;
                state.frozen = None;
            } else if g == Grab::Head {
                *head = ((cursor.0 - area.x) / area.w).clamp(0.0, 1.0);
            } else {
                let mut keys = curve.key_list();
                if let Grab::Key(i) | Grab::In(i) | Grab::Out(i) = g
                    && i < keys.len()
                {
                    drag(&canvas, &mut keys, g, cursor);
                    *curve = curve.with_keys(&keys);
                }
            }
        }
        if let Some(p) = state.press {
            let moved = (cursor.0 - p.0).hypot(cursor.1 - p.1) > CLICK_SLOP;
            if moved {
                state.press = None;
            } else if ui.clicked {
                state.press = None;
                if matches!(curve, Curve::Ease(_)) {
                    *curve = curve.baked();
                }
                let mut keys = curve.key_list();
                if keys.len() < MAX_KEYS {
                    let (t, v) = canvas.value_at(p);
                    let t = t.clamp(0.01, 0.99);
                    let slope =
                        (curve.eval((t + 1e-3).min(1.0)) - curve.eval((t - 1e-3).max(0.0))) / 2e-3;
                    keys.push(Key::smooth(t, v, slope));
                    *curve = curve.with_keys(&keys);
                    state.selected = curve.key_list().iter().position(|k| (k.t - t).abs() < 1e-6);
                }
            } else if !ui.pressed {
                state.press = None;
            }
        }
        let typing = ui.has_focus();
        let edit = ui.edit_input();
        let edit = &edit;
        if !typing
            && state.grab.is_none()
            && (edit.delete || edit.backspace)
            && let Some(i) = state.selected
            && edit_point(curve, i, PointOp::Delete)
        {
            state.selected = None;
        }
        let unit = seconds.unwrap_or(1.0) * curve.wrap().span();
        let unit = unit.max(1e-4);
        let pop_open = state.popover.is_some();
        if let Some(i) = state.selected.filter(|_| !pop_open)
            && let Some(k) = curve.key_list().get(i).copied()
        {
            let th = ui.theme;
            let font = th.font_size;
            let ty = fields_row.y + (FIELDS - font) / 2.0;
            let mut x = fields_row.x;
            let mut time = k.t * unit;
            let mut value = k.v;
            let [tf, vf] = &mut state.row_fields;
            ui.label(x, ty, "time", th.label, font, rect.z + 0.1);
            x += ui.text_width(font, "time") + 6.0;
            let tr = Rect::new(x, fields_row.y + 1.0, FIELD_W, FIELDS - 2.0).with_z(rect.z + 0.1);
            let t_changed = ui.add(
                NumberField::new(
                    tr,
                    ("curve-time", rect.x as i32, rect.y as i32),
                    &mut time,
                    tf,
                )
                .decimals(3)
                .per_px(0.002 * unit),
            );
            x += FIELD_W + 14.0;
            ui.label(x, ty, "value", th.label, font, rect.z + 0.1);
            x += ui.text_width(font, "value") + 6.0;
            let vr = Rect::new(x, fields_row.y + 1.0, FIELD_W, FIELDS - 2.0).with_z(rect.z + 0.1);
            let v_changed = ui.add(
                NumberField::new(
                    vr,
                    ("curve-value", rect.x as i32, rect.y as i32),
                    &mut value,
                    vf,
                )
                .decimals(3)
                .per_px(0.005),
            );
            if t_changed || v_changed {
                set_key_exact(curve, i, time / unit, value, k.tin, k.tout);
            }
        }
        if let Some((i, mut draft)) = state.popover {
            let th = ui.theme;
            let at = canvas.to_px(draft.t, draft.v);
            let h = POP_ROW * 5.0 + 12.0;
            let px = (at.0 + 14.0).min(rect.x + rect.w - POP_W).max(rect.x);
            let py = (at.1 - h * 0.5).clamp(rect.y, (rect.y + rect.h - h).max(rect.y));
            let pop = Rect::new(px, py, POP_W, h).with_z(rect.z + 5.0);
            ui.fill_bordered(pop, th.field_bg, th.border_radius, 1.0, th.panel_border);
            ui.block_pointer(pop);
            let mut vals = [draft.t * unit, draft.v, draft.tin, draft.tout];
            let names = ["time (s)", "value", "in", "out"];
            let font = th.font_size;
            for (k, ((name, val), field)) in names
                .iter()
                .zip(vals.iter_mut())
                .zip(state.pop_fields.iter_mut())
                .enumerate()
            {
                let y = pop.y + 6.0 + k as f32 * POP_ROW;
                ui.label(
                    pop.x + 8.0,
                    y + (POP_ROW - font) / 2.0,
                    name,
                    th.label,
                    font,
                    pop.z + 0.1,
                );
                let r = Rect::new(pop.x + 90.0, y + 1.0, POP_W - 98.0, POP_ROW - 2.0)
                    .with_z(pop.z + 0.1);
                ui.add(
                    NumberField::new(
                        r,
                        ("curve-pop", k, rect.x as i32, rect.y as i32),
                        val,
                        field,
                    )
                    .decimals(3),
                );
            }
            draft = Key::new(vals[0] / unit, vals[1], vals[2], vals[3]);
            let hint_y = pop.y + 6.0 + 4.0 * POP_ROW;
            ui.label(
                pop.x + 8.0,
                hint_y + (POP_ROW - font) / 2.0,
                "Enter applies, Esc cancels",
                th.disabled_fg,
                font * 0.85,
                pop.z + 0.1,
            );
            let edit = ui.edit_input();
            let clicked_out = ui.clicked && !pop.contains(cursor);
            if edit.enter {
                set_key_exact(curve, i, draft.t, draft.v, draft.tin, draft.tout);
                state.popover = None;
                state.selected = Some(i);
            } else if edit.escape || clicked_out {
                state.popover = None;
            } else {
                state.popover = Some((i, draft));
            }
        }
        ui.block_pointer(rect);
        draw(
            ui,
            &canvas,
            ruler,
            curve,
            state.selected,
            &state.spans,
            *head,
            seconds,
        );
        *curve != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_a_handle_sets_the_slope() {
        let canvas = Canvas {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            lo: 0.0,
            hi: 1.0,
            span: 1.0,
        };
        let mut keys = vec![Key::smooth(0.0, 0.0, 1.0), Key::smooth(1.0, 1.0, 1.0)];
        drag(&canvas, &mut keys, Grab::Out(0), canvas.to_px(0.5, 1.0));
        assert!((keys[0].tout - 2.0).abs() < 1e-4);
        drag(&canvas, &mut keys, Grab::Key(1), canvas.to_px(0.3, 0.5));
        assert_eq!(keys[1].t, 1.0);
        assert!((keys[1].v - 0.5).abs() < 1e-4);
        let picked = pick(&canvas, &keys, None, canvas.to_px(0.0, 0.0));
        assert_eq!(picked, Some(Grab::Key(0)));
    }

    fn frame(
        ui: &mut UI,
        curve: &mut Curve,
        state: &mut CurveEdit,
        head: &mut f32,
        at: (f32, f32),
        pressed: bool,
        held: bool,
    ) {
        let pointer = crate::input::Pointer {
            pos: at,
            pressed,
            held,
            ..Default::default()
        };
        ui.begin(800.0, 600.0, 0.016, pointer);
        ui.add(CurveEditor::new(
            Rect::new(0.0, 0.0, 400.0, 218.0),
            curve,
            state,
            head,
        ));
        ui.finish();
    }

    fn three_keys() -> Curve {
        Curve::keys(&[
            Key::smooth(0.0, 0.0, 1.0),
            Key::smooth(0.5, 0.5, 1.0),
            Key::smooth(1.0, 1.0, 1.0),
        ])
    }

    fn pixel_of(curve: &Curve, state: &CurveEdit, i: usize) -> (f32, f32) {
        let (lo, hi) = state.frozen.unwrap_or_else(|| range_of(curve));
        let canvas = Canvas {
            rect: Rect::new(0.0, 0.0, 400.0, 218.0 - RULER - FIELDS),
            lo,
            hi,
            span: curve.wrap().span(),
        };
        let k = curve.key_list()[i];
        canvas.to_px(k.t, k.v)
    }

    #[test]
    fn dragging_a_point_follows_the_cursor_exactly() {
        let mut curve = three_keys();
        let mut state = CurveEdit::default();
        let mut head = 0.0;
        let mut ui = UI::new();
        let start = pixel_of(&curve, &state, 1);
        frame(
            &mut ui, &mut curve, &mut state, &mut head, start, true, true,
        );
        let goal = (300.0, 30.0);
        for step in 1..=8 {
            let k = step as f32 / 8.0;
            let at = (
                start.0 + (goal.0 - start.0) * k,
                start.1 + (goal.1 - start.1) * k,
            );
            frame(&mut ui, &mut curve, &mut state, &mut head, at, false, true);
            let p = pixel_of(&curve, &state, 1);
            assert!(
                (p.0 - at.0).abs() < 0.01 && (p.1 - at.1).abs() < 0.01,
                "{p:?} {at:?}"
            );
        }
        let pointer = crate::input::Pointer {
            pos: goal,
            released: true,
            ..Default::default()
        };
        ui.begin(800.0, 600.0, 0.016, pointer);
        ui.add(CurveEditor::new(
            Rect::new(0.0, 0.0, 400.0, 218.0),
            &mut curve,
            &mut state,
            &mut head,
        ));
        assert_eq!(curve.key_list().len(), 3);
    }

    fn click(
        ui: &mut UI,
        curve: &mut Curve,
        state: &mut CurveEdit,
        head: &mut f32,
        at: (f32, f32),
    ) {
        frame(ui, curve, state, head, at, true, true);
        let pointer = crate::input::Pointer {
            pos: at,
            released: true,
            ..Default::default()
        };
        ui.begin(800.0, 600.0, 0.016, pointer);
        ui.add(CurveEditor::new(
            Rect::new(0.0, 0.0, 400.0, 218.0),
            curve,
            state,
            head,
        ));
        ui.finish();
    }

    #[test]
    fn clicking_empty_canvas_adds_exactly_one_point_and_delete_removes_it() {
        let mut curve = three_keys();
        let mut state = CurveEdit::default();
        let mut head = 0.0;
        let mut ui = UI::new();
        click(&mut ui, &mut curve, &mut state, &mut head, (100.0, 20.0));
        assert_eq!(curve.key_list().len(), 4);
        let added = state.selected.expect("new point selected");
        assert!(added > 0 && added < 3);
        ui.begin(800.0, 600.0, 0.016, crate::input::Pointer::default());
        ui.set_edit(crate::ui::EditInput {
            delete: true,
            ..Default::default()
        });
        ui.add(CurveEditor::new(
            Rect::new(0.0, 0.0, 400.0, 218.0),
            &mut curve,
            &mut state,
            &mut head,
        ));
        assert_eq!(curve.key_list().len(), 3);
        assert!(!edit_point(&mut curve, 0, PointOp::Delete));
        assert_eq!(curve.key_list().len(), 3);
    }

    #[test]
    fn typing_exact_values_sets_the_key() {
        let mut curve = three_keys();
        let mut state = CurveEdit {
            selected: Some(1),
            ..Default::default()
        };
        let mut head = 0.0;
        let mut ui = UI::new();
        let rect = Rect::new(0.0, 0.0, 400.0, 218.0);
        for (id, text) in [("curve-time", "0.375"), ("curve-value", "0.8125")] {
            ui.begin(800.0, 600.0, 0.016, crate::input::Pointer::default());
            ui.set_focus(Some(crate::ui::immediate::key_hash((id, 0, 0))));
            ui.set_edit(crate::ui::EditInput {
                select_all: true,
                ..Default::default()
            });
            ui.add(CurveEditor::new(rect, &mut curve, &mut state, &mut head));
            ui.begin(800.0, 600.0, 0.016, crate::input::Pointer::default());
            ui.set_edit(crate::ui::EditInput {
                typed: text.into(),
                enter: true,
                ..Default::default()
            });
            ui.add(CurveEditor::new(rect, &mut curve, &mut state, &mut head));
        }
        let k = curve.key_list()[1];
        assert_eq!((k.t, k.v), (0.375, 0.8125));
        assert!(set_key_exact(&mut curve, 1, 2.0, 0.0, 0.0, 0.0));
        assert!(curve.key_list()[1].t < 1.0);
    }

    #[test]
    fn dragging_on_empty_canvas_adds_nothing_and_the_ruler_scrubs() {
        let mut curve = Curve::default();
        let mut state = CurveEdit::default();
        let mut head = 0.0;
        let mut ui = UI::new();
        frame(
            &mut ui,
            &mut curve,
            &mut state,
            &mut head,
            (200.0, 100.0),
            true,
            true,
        );
        frame(
            &mut ui,
            &mut curve,
            &mut state,
            &mut head,
            (200.0, 40.0),
            false,
            true,
        );
        frame(
            &mut ui,
            &mut curve,
            &mut state,
            &mut head,
            (200.0, 40.0),
            false,
            false,
        );
        assert!(matches!(curve, Curve::Ease(_)));
        frame(
            &mut ui,
            &mut curve,
            &mut state,
            &mut head,
            (300.0, 218.0 - FIELDS - RULER * 0.5),
            true,
            true,
        );
        assert!(state.scrubbing());
        frame(
            &mut ui,
            &mut curve,
            &mut state,
            &mut head,
            (100.0, 218.0 - FIELDS - RULER * 0.5),
            false,
            true,
        );
        assert!((head - 0.25).abs() < 0.01, "{head}");
    }
}
