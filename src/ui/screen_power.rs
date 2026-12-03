use super::animation::{AnimFrame, apply_anim};
use super::{Rect, UI};
use crate::color::Color;

const NO_CLIP: [f32; 4] = [0.0, 0.0, f32::INFINITY, f32::INFINITY];
const AWAY: (f32, f32) = (-1.0e6, -1.0e6);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenPower {
    level: f32,
    back: f32,
    on: bool,
}

impl ScreenPower {
    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn backdrop(&self) -> f32 {
        self.back
    }

    pub fn tick_backdrop(&mut self, dt: f32, in_secs: f32, out_secs: f32) {
        let step = |secs: f32| if secs > 0.0 { dt / secs } else { 1.0 };
        self.back = if self.on {
            (self.back + step(in_secs)).min(1.0)
        } else {
            (self.back - step(out_secs)).max(0.0)
        };
    }

    pub fn switch(&mut self, on: bool) -> bool {
        let changed = self.on != on;
        self.on = on;
        changed
    }

    pub fn tick(&mut self, dt: f32, on_secs: f32, off_secs: f32) {
        let step = |secs: f32| if secs > 0.0 { dt / secs } else { 1.0 };
        self.level = if self.on {
            (self.level + step(on_secs)).min(1.0)
        } else {
            (self.level - step(off_secs)).max(0.0)
        };
    }

    pub fn visible(&self) -> bool {
        self.lit() || self.back > 0.0
    }

    pub fn lit(&self) -> bool {
        self.on || self.level > 0.0
    }

    pub fn closing(&self) -> bool {
        !self.on && self.level > 0.0
    }

    pub fn phase(&self) -> f32 {
        if self.on {
            self.level
        } else {
            1.0 - self.level
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PowerLook {
    pub bezel: f32,
    pub open: f32,
    pub width: f32,
    pub glow: f32,
    pub reveal: f32,
    pub signal: f32,
}

impl PowerLook {
    pub const ON: PowerLook = PowerLook {
        bezel: 1.0,
        open: 1.0,
        width: 1.0,
        glow: 0.0,
        reveal: 1.0,
        signal: 1.0,
    };

    pub fn band(&self, screen: Rect, line: f32) -> Rect {
        let line = line.round().max(1.0);
        let w = (screen.w * self.width.clamp(0.0, 1.0)).max(line.min(screen.w));
        let h = (screen.h * self.open.clamp(0.0, 1.0)).max(line.min(screen.h));
        snap(Rect::new(
            screen.x + (screen.w - w) * 0.5,
            screen.y + (screen.h - h) * 0.5,
            w,
            h,
        ))
    }

    pub fn shown(&self, screen: Rect, line: f32) -> Rect {
        let reveal = Rect::new(
            screen.x,
            screen.y,
            screen.w,
            screen.h * self.reveal.clamp(0.0, 1.0),
        );
        self.band(screen, line).intersect(snap(reveal))
    }

    pub fn settled(&self) -> bool {
        self.bezel >= 1.0
            && self.open >= 1.0
            && self.width >= 1.0
            && self.glow <= 0.0
            && self.reveal >= 1.0
            && self.signal >= 1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PowerStyle {
    pub line: Color,
    pub glow: Color,
    pub flash: f32,
    pub line_px: f32,
    pub scan: f32,
    pub scale_from: f32,
    pub z: f32,
}

fn snap(r: Rect) -> Rect {
    let (x0, y0) = (r.x.round(), r.y.round());
    let (x1, y1) = ((r.x + r.w).round(), (r.y + r.h).round());
    Rect {
        z: r.z,
        ..Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

pub fn inert<R>(ui: &mut UI, body: impl FnOnce(&mut UI) -> R) -> R {
    let saved = (ui.cursor, ui.clicked, ui.pressed);
    let nav = ui.take_nav();
    ui.cursor = AWAY;
    ui.clicked = false;
    ui.pressed = false;
    let out = body(ui);
    (ui.cursor, ui.clicked, ui.pressed) = saved;
    ui.restore_nav(nav);
    out
}

pub fn draw_bounds(ui: &UI, from: usize) -> Option<Rect> {
    let draws = ui.draws.get(from..)?;
    if draws.is_empty() {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for d in draws {
        x0 = x0.min(d.min[0]);
        y0 = y0.min(d.min[1]);
        x1 = x1.max(d.max[0]);
        y1 = y1.max(d.max[1]);
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

pub fn slide_draws(ui: &mut UI, from: usize, offset: (f32, f32)) {
    if offset == (0.0, 0.0) || from >= ui.draws.len() {
        return;
    }
    apply_anim(
        &mut ui.draws[from..],
        AnimFrame::new([offset.0, offset.1], 1.0, 1.0),
        [0.0, 0.0],
        NO_CLIP,
    );
}

pub fn power_screen(
    ui: &mut UI,
    from: usize,
    content: usize,
    screen: Rect,
    radius: f32,
    look: PowerLook,
    style: PowerStyle,
) {
    if look.settled() {
        return;
    }
    let from = from.min(ui.draws.len());
    let content = content.clamp(from, ui.draws.len());
    let shown = look.shown(screen, style.line_px);
    let signal = look.signal.clamp(0.0, 1.0);
    if signal <= 0.0 || shown.w <= 0.0 || shown.h <= 0.0 {
        ui.draws.truncate(content);
    } else {
        for d in &mut ui.draws[content..] {
            let r = Rect::new(d.clip[0], d.clip[1], d.clip[2], d.clip[3]).intersect(shown);
            d.clip = [r.x, r.y, r.w, r.h];
        }
        if signal < 1.0 {
            apply_anim(
                &mut ui.draws[content..],
                AnimFrame::new([0.0, 0.0], 1.0, signal),
                [0.0, 0.0],
                NO_CLIP,
            );
        }
    }
    let glow = look.glow.clamp(0.0, 1.0);
    let open = look.open.clamp(0.0, 1.0);
    let band = look.band(screen, style.line_px);
    ui.push_clip_round(screen, radius);
    if glow > 0.0 {
        let flash = glow * style.flash;
        if flash > 0.0 {
            ui.fill(band.with_z(style.z), style.glow.with_alpha(flash));
        }
        let core = glow * (1.0 - open);
        if core > 0.0 {
            let h = style.line_px.round().max(1.0).min(band.h);
            let line = snap(Rect::new(band.x, band.y + (band.h - h) * 0.5, band.w, h));
            ui.fill(line.with_z(style.z + 0.001), style.line.with_alpha(core));
        }
    }
    let reveal = look.reveal.clamp(0.0, 1.0);
    if reveal > 0.0 && reveal < 1.0 && signal > 0.0 && style.scan > 0.0 {
        let y = (screen.y + screen.h * reveal).round();
        if y >= band.y && y <= band.y + band.h {
            let h = style.line_px.round().max(1.0);
            let scan = Rect::new(band.x, y - h, band.w, h);
            ui.fill(
                scan.with_z(style.z + 0.002),
                style.line.with_alpha(style.scan * signal),
            );
        }
    }
    ui.pop_clip();
    let bezel = look.bezel.clamp(0.0, 1.0);
    if bezel < 1.0 {
        let scale = style.scale_from + (1.0 - style.scale_from) * bezel;
        let scale = if (1.0 - scale).abs() < 1e-4 {
            1.0
        } else {
            scale
        };
        let center = if scale == 1.0 {
            [0.0, 0.0]
        } else {
            [screen.x + screen.w * 0.5, screen.y + screen.h * 0.5]
        };
        apply_anim(
            &mut ui.draws[from..],
            AnimFrame::new([0.0, 0.0], scale, bezel),
            center,
            NO_CLIP,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Pointer;

    const STYLE: PowerStyle = PowerStyle {
        line: Color::rgb(220, 255, 230),
        glow: Color::rgb(90, 230, 130),
        flash: 0.5,
        line_px: 2.0,
        scan: 0.4,
        scale_from: 0.9,
        z: 5.0,
    };

    fn ui() -> UI {
        let mut ui = UI::new();
        ui.begin(800.0, 600.0, 0.016, Pointer::default());
        ui
    }

    fn screen() -> Rect {
        Rect::new(100.0, 100.0, 400.0, 200.0)
    }

    fn drawn(ui: &mut UI) -> (usize, usize) {
        let from = ui.draws.len();
        ui.fill(Rect::new(0.0, 0.0, 800.0, 600.0), Color::BLACK);
        let content = ui.draws.len();
        ui.fill(Rect::new(110.0, 110.0, 380.0, 180.0), Color::WHITE);
        (from, content)
    }

    #[test]
    fn power_rises_over_on_seconds_and_falls_over_off_seconds() {
        let mut p = ScreenPower::default();
        assert!(!p.visible());
        assert!(p.switch(true));
        assert!(!p.switch(true));
        p.tick(0.1, 0.4, 0.2);
        assert!((p.level() - 0.25).abs() < 1e-5);
        assert!((p.phase() - 0.25).abs() < 1e-5);
        p.tick(1.0, 0.4, 0.2);
        assert_eq!(p.level(), 1.0);
        p.switch(false);
        assert!(p.closing() && p.visible());
        p.tick(0.05, 0.4, 0.2);
        assert!((p.phase() - 0.25).abs() < 1e-5);
        p.switch(true);
        assert!(!p.closing());
        assert!((p.level() - 0.75).abs() < 1e-5);
        p.switch(false);
        p.tick(1.0, 0.4, 0.2);
        assert!(!p.lit() && !p.visible());
    }

    #[test]
    fn the_backdrop_fades_on_its_own_timing() {
        let mut p = ScreenPower::default();
        p.switch(true);
        p.tick_backdrop(0.05, 0.1, 0.2);
        assert!((p.backdrop() - 0.5).abs() < 1e-5);
        p.tick_backdrop(1.0, 0.1, 0.2);
        p.tick(1.0, 0.4, 0.2);
        p.switch(false);
        p.tick(1.0, 0.4, 0.2);
        p.tick_backdrop(0.1, 0.1, 0.2);
        assert!(!p.lit() && p.visible());
        assert!((p.backdrop() - 0.5).abs() < 1e-5);
        p.tick_backdrop(0.1, 0.1, 0.2);
        assert!(!p.visible());
    }

    #[test]
    fn a_settled_screen_is_left_alone() {
        let mut ui = ui();
        let (from, content) = drawn(&mut ui);
        let before: Vec<_> = ui.draws.iter().map(|d| (d.clip, d.color, d.min)).collect();
        power_screen(&mut ui, from, content, screen(), 8.0, PowerLook::ON, STYLE);
        let after: Vec<_> = ui.draws.iter().map(|d| (d.clip, d.color, d.min)).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn content_is_clipped_to_the_lit_band_and_the_line_glows() {
        let mut ui = ui();
        let (from, content) = drawn(&mut ui);
        let look = PowerLook {
            open: 0.0,
            glow: 1.0,
            ..PowerLook::ON
        };
        power_screen(&mut ui, from, content, screen(), 8.0, look, STYLE);
        let clip = ui.draws[content].clip;
        assert!((clip[1] - 199.0).abs() < 1e-4 && (clip[3] - 2.0).abs() < 1e-4);
        assert!(ui.draws[content + 1..].iter().any(|d| d.z > STYLE.z));
    }

    #[test]
    fn content_is_dropped_while_the_signal_is_off_and_the_bezel_fades() {
        let mut ui = ui();
        let (from, content) = drawn(&mut ui);
        let look = PowerLook {
            bezel: 0.5,
            signal: 0.0,
            ..PowerLook::ON
        };
        power_screen(&mut ui, from, content, screen(), 8.0, look, STYLE);
        assert_eq!(ui.draws.len(), content);
        assert!((ui.draws[from].color[3] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn an_unscaled_bezel_fade_keeps_every_position() {
        let mut ui = ui();
        let from = ui.draws.len();
        ui.fill(Rect::new(0.0, 0.0, 800.0, 600.0), Color::BLACK);
        let content = ui.draws.len();
        ui.fill(Rect::new(110.3, 151.0, 380.0, 1.0), Color::WHITE);
        let before: Vec<_> = ui.draws.iter().map(|d| (d.min, d.max, d.z)).collect();
        let look = PowerLook {
            bezel: 0.4,
            ..PowerLook::ON
        };
        let style = PowerStyle {
            scale_from: 1.0,
            ..STYLE
        };
        power_screen(&mut ui, from, content, screen(), 8.0, look, style);
        let after: Vec<_> = ui.draws.iter().map(|d| (d.min, d.max, d.z)).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn scan_in_hides_the_unrevealed_bottom() {
        let mut ui = ui();
        let (from, content) = drawn(&mut ui);
        let look = PowerLook {
            reveal: 0.5,
            ..PowerLook::ON
        };
        power_screen(&mut ui, from, content, screen(), 8.0, look, STYLE);
        let clip = ui.draws[content].clip;
        assert!((clip[1] - 100.0).abs() < 1e-4 && (clip[3] - 100.0).abs() < 1e-4);
    }

    #[test]
    fn the_mask_lands_on_whole_pixels() {
        let screen = Rect::new(100.3, 100.6, 400.2, 201.1);
        for k in 0..20 {
            let look = PowerLook {
                open: k as f32 / 19.0,
                width: 1.0 - k as f32 / 23.0,
                reveal: k as f32 / 17.0,
                ..PowerLook::ON
            };
            for r in [look.band(screen, 2.4), look.shown(screen, 2.4)] {
                for v in [r.x, r.y, r.w, r.h] {
                    assert_eq!(v.fract(), 0.0, "{r:?}");
                }
            }
        }
    }

    #[test]
    fn sliding_moves_draws_and_their_clips() {
        let mut ui = ui();
        let from = ui.draws.len();
        ui.push_clip(Rect::new(0.0, 0.0, 50.0, 50.0));
        ui.fill(Rect::new(10.0, 10.0, 20.0, 20.0), Color::WHITE);
        ui.pop_clip();
        assert_eq!(
            draw_bounds(&ui, from),
            Some(Rect::new(10.0, 10.0, 20.0, 20.0))
        );
        slide_draws(&mut ui, from, (0.0, 100.0));
        assert_eq!(ui.draws[from].min, [10.0, 110.0]);
        assert_eq!(ui.draws[from].clip, [0.0, 100.0, 50.0, 50.0]);
        assert_eq!(draw_bounds(&ui, ui.draws.len()), None);
    }

    #[test]
    fn inert_hides_the_pointer_and_restores_it() {
        let mut ui = ui();
        ui.cursor = (150.0, 150.0);
        ui.clicked = true;
        let r = Rect::new(100.0, 100.0, 100.0, 100.0);
        ui.set_nav(crate::ui::NavInput {
            confirm: true,
            ..Default::default()
        });
        let (over, clicked, confirm) = inert(&mut ui, |ui| {
            (ui.pointer_over(r), ui.clicked, ui.nav().confirm)
        });
        assert!(!over && !clicked && !confirm);
        assert!(ui.nav().confirm);
        assert_eq!(ui.cursor, (150.0, 150.0));
        assert!(ui.clicked);
    }
}
