use crate::animation::{Curve, Key, MAX_KEYS};
use crate::ui::immediate::UI;
use crate::ui::rect::Rect;
use crate::ui::widget::Widget;

const POINT: f32 = 5.0;
const HIT: f32 = 9.0;
const HANDLE_PX: f32 = 42.0;
const SEGMENTS: usize = 96;
const RULER: f32 = 18.0;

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
    grab: Option<Grab>,
    frozen: Option<(f32, f32)>,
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
}

impl<'a> CurveEditor<'a> {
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
        }
    }
}

struct Canvas {
    rect: Rect,
    lo: f32,
    hi: f32,
}

impl Canvas {
    fn to_px(&self, t: f32, v: f32) -> (f32, f32) {
        let y = (v - self.lo) / (self.hi - self.lo).max(1e-4);
        (
            self.rect.x + t * self.rect.w,
            self.rect.y + self.rect.h * (1.0 - y),
        )
    }

    fn value_at(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let t = (x - self.rect.x) / self.rect.w;
        let k = 1.0 - (y - self.rect.y) / self.rect.h;
        (t, self.lo + k * (self.hi - self.lo))
    }

    fn handle(&self, key: Key, out: bool) -> (f32, f32) {
        let slope = if out { key.tout } else { key.tin };
        let sx = self.rect.w;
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

fn draw(
    ui: &mut UI,
    canvas: &Canvas,
    ruler: Rect,
    curve: &Curve,
    selected: Option<usize>,
    head: f32,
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
    let mut last = canvas.to_px(0.0, curve.eval(0.0));
    for i in 1..=SEGMENTS {
        let t = i as f32 / SEGMENTS as f32;
        let p = canvas.to_px(t, curve.eval(t));
        ui.line_z(last, p, th.value, 2.0, z + 0.04);
        last = p;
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
    let dot = canvas.to_px(head, curve.eval(head));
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
        } = self;
        let ruler = Rect::new(rect.x, rect.y + rect.h - RULER, rect.w, RULER).with_z(rect.z);
        let area = Rect::new(rect.x, rect.y, rect.w, (rect.h - RULER).max(1.0)).with_z(rect.z);
        let (lo, hi) = state.frozen.unwrap_or_else(|| range_of(curve));
        let canvas = Canvas { rect: area, lo, hi };
        let cursor = ui.cursor;
        let before = *curve;
        if ui.pointer_down() && ruler.contains(cursor) {
            state.grab = Some(Grab::Head);
        } else if ui.pointer_down() && area.contains(cursor) {
            if matches!(curve, Curve::Ease(_)) {
                *curve = curve.baked();
            }
            let mut keys = curve.key_list();
            state.grab = pick(&canvas, &keys, state.selected, cursor);
            if state.grab.is_none() && keys.len() < MAX_KEYS {
                let (t, v) = canvas.value_at(cursor);
                let t = t.clamp(0.01, 0.99);
                let slope =
                    (curve.eval((t + 1e-3).min(1.0)) - curve.eval((t - 1e-3).max(0.0))) / 2e-3;
                keys.push(Key::smooth(t, v, slope));
                *curve = Curve::keys(&keys);
                keys = curve.key_list();
                state.grab = keys
                    .iter()
                    .position(|k| (k.t - t).abs() < 1e-6)
                    .map(Grab::Key);
            }
            state.selected = match state.grab {
                Some(Grab::Key(i) | Grab::In(i) | Grab::Out(i)) => Some(i),
                _ => state.selected,
            };
            state.frozen = Some((lo, hi));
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
                    *curve = Curve::keys(&keys);
                }
            }
        }
        ui.block_pointer(rect);
        draw(ui, &canvas, ruler, curve, state.selected, *head);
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

    #[test]
    fn clicking_turns_a_preset_into_points_and_the_ruler_scrubs() {
        let mut curve = Curve::default();
        let mut state = CurveEdit::default();
        let mut head = 0.0;
        let mid = (200.0, 100.0);
        frame(
            &mut UI::new(),
            &mut curve,
            &mut state,
            &mut head,
            mid,
            false,
            false,
        );
        let mut ui = UI::new();
        frame(&mut ui, &mut curve, &mut state, &mut head, mid, true, true);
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
        assert!(matches!(curve, Curve::Keys { .. }));
        assert!(curve.eval(0.5) > 0.6, "{}", curve.eval(0.5));
        frame(
            &mut ui,
            &mut curve,
            &mut state,
            &mut head,
            (300.0, 210.0),
            true,
            true,
        );
        assert!(state.scrubbing());
        frame(
            &mut ui,
            &mut curve,
            &mut state,
            &mut head,
            (100.0, 210.0),
            false,
            true,
        );
        assert!((head - 0.25).abs() < 0.01, "{head}");
    }
}
