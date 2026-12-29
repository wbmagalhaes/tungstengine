use crate::color::Color;
use crate::ui::{Rect, Sprite, UI};

const MAX_SCANLINES: usize = 512;
const SOFT_BANDS: usize = 40;

pub fn vignette(ui: &mut UI, color: Color, strength: f32, band: f32, z: f32) {
    let (w, h) = (ui.width, ui.height);
    let edge = 18;
    for i in 0..edge {
        let f = 1.0 - i as f32 / edge as f32;
        let c = color.with_alpha(strength * f);
        let d = i as f32 * band;
        ui.fill(Rect::new(d, 0.0, band, h).with_z(z), c);
        ui.fill(Rect::new(w - d - band, 0.0, band, h).with_z(z), c);
        ui.fill(Rect::new(0.0, d, w, band).with_z(z), c);
        ui.fill(Rect::new(0.0, h - d - band, w, band).with_z(z), c);
    }
}

pub fn soft_vignette(ui: &mut UI, color: Color, strength: f32, deep: f32) {
    if strength <= 0.0 {
        return;
    }
    let (w, h) = (ui.width, ui.height);
    let band = deep / SOFT_BANDS as f32;
    for i in 0..SOFT_BANDS {
        let near = 1.0 - (i as f32 + 0.5) / SOFT_BANDS as f32;
        let color = color.with_alpha(strength * near * near);
        let from = i as f32 * band;
        ui.fill(Rect::new(from, 0.0, band, h), color);
        ui.fill(Rect::new(w - from - band, 0.0, band, h), color);
        ui.fill(Rect::new(0.0, from, w, band), color);
        ui.fill(Rect::new(0.0, h - from - band, w, band), color);
    }
}

pub fn motes(ui: &mut UI, t: f32, glow: Color, z: f32) {
    let dot = Sprite::CIRCLE.draw();
    for i in 0..40 {
        let k = i as f32;
        let seed = (k * 12.9898).sin() * 43758.547;
        let fx = seed - seed.floor();
        let speed = 12.0 + 18.0 * ((k * 3.7).sin() * 0.5 + 0.5);
        let y = ui.height - ((t * speed + k * 97.0) % (ui.height + 40.0));
        let x = fx * ui.width + (t * 0.6 + k).sin() * 24.0;
        let size = 2.0 + 4.0 * ((k * 1.3).cos() * 0.5 + 0.5);
        let a = 0.15 + 0.35 * ((t * 1.5 + k).sin() * 0.5 + 0.5);
        ui.sprite(
            Rect::new(x, y, size, size).with_z(z),
            dot,
            glow.with_alpha(a),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scanlines {
    pub gap: f32,
    pub thickness: f32,
    pub dark: Color,
    pub light: Color,
    pub z: f32,
}

pub fn scanlines(ui: &mut UI, screen: Rect, radius: f32, look: &Scanlines) {
    let thick = look.thickness.round().max(1.0);
    let gap = look.gap.round().max(thick * 2.0);
    let dark = look.dark.a > 0.0;
    let light = look.light.a > 0.0 && gap >= thick * 3.0;
    if !(dark || light) || screen.w <= 0.0 || screen.h <= 0.0 {
        return;
    }
    let rows = ((screen.h / gap).ceil() as usize).min(MAX_SCANLINES);
    let (top, x, w) = (screen.y.round(), screen.x.round(), screen.w.round());
    ui.push_clip_round(screen, radius);
    for i in 0..rows {
        let y = top + i as f32 * gap;
        if dark {
            ui.fill(Rect::new(x, y, w, thick).with_z(look.z), look.dark);
        }
        if light {
            ui.fill(Rect::new(x, y + thick, w, thick).with_z(look.z), look.light);
        }
    }
    ui.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Pointer;

    fn ui() -> UI {
        let mut ui = UI::new();
        ui.begin(400.0, 300.0, 0.016, Pointer::default());
        ui
    }

    #[test]
    fn a_soft_vignette_fades_inwards_and_costs_nothing_when_off() {
        let mut ui = ui();
        soft_vignette(&mut ui, Color::WHITE, 0.0, 80.0);
        assert!(ui.draws.is_empty());
        soft_vignette(&mut ui, Color::WHITE, 0.3, 80.0);
        let left: Vec<f32> = ui.draws.iter().step_by(4).map(|d| d.color[3]).collect();
        assert!(left[0] <= 0.3 && left.is_sorted_by(|a, b| a > b));
        assert!(ui.draws.iter().step_by(4).all(|d| d.max[0] <= 80.01));
    }

    #[test]
    fn scanlines_are_bounded_whole_pixel_rows_clipped_to_the_screen() {
        let look = Scanlines {
            gap: 6.0,
            thickness: 2.0,
            dark: Color::BLACK.with_alpha(0.2),
            light: Color::WHITE.with_alpha(0.05),
            z: 1.0,
        };
        let mut ui = ui();
        let screen = Rect::new(10.0, 10.4, 100.0, 30.0);
        scanlines(&mut ui, screen, 4.0, &look);
        assert_eq!(ui.draws.len(), 10);
        assert!(ui.draws.iter().all(|d| d.max[1] - d.min[1] == 2.0));
        assert!(ui.draws.iter().all(|d| d.min[1].fract() == 0.0));
        assert!(ui.draws.iter().all(|d| d.clip == [10.0, 10.4, 100.0, 30.0]));
        let mut ui = self::tests::ui();
        let one = Scanlines {
            gap: 2.0,
            thickness: 1.0,
            light: Color::WHITE.with_alpha(0.0),
            ..look
        };
        scanlines(&mut ui, Rect::new(0.0, 0.0, 10.0, 1.0e6), 0.0, &one);
        assert_eq!(ui.draws.len(), MAX_SCANLINES);
    }
}
