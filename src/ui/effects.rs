use crate::color::Color;
use crate::ui::{Rect, Sprite, UI};

const MAX_SCANLINES: usize = 512;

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

pub fn scanlines(ui: &mut UI, screen: Rect, radius: f32, gap: f32, color: Color, z: f32) {
    let gap = gap.round().max(2.0);
    if color.a <= 0.0 || screen.w <= 0.0 || screen.h <= 0.0 {
        return;
    }
    let rows = ((screen.h / gap).floor() as usize).min(MAX_SCANLINES);
    let top = screen.y.round();
    ui.push_clip_round(screen, radius);
    for i in 0..rows {
        let line = Rect::new(screen.x, top + i as f32 * gap, screen.w, 1.0);
        ui.fill(line.with_z(z), color);
    }
    ui.pop_clip();
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadarSweep {
    pub center: (f32, f32),
    pub radius: f32,
    pub angle: f32,
    pub trail: f32,
    pub segments: usize,
    pub color: Color,
    pub edge: Color,
    pub edge_px: f32,
    pub z: f32,
}

pub fn radar_sweep(ui: &mut UI, sweep: &RadarSweep, falloff: impl Fn(f32) -> f32) {
    if sweep.radius <= 0.0 {
        return;
    }
    let center = (sweep.center.0.round(), sweep.center.1.round());
    let tip = |a: f32| {
        (
            (center.0 + a.cos() * sweep.radius).round(),
            (center.1 + a.sin() * sweep.radius).round(),
        )
    };
    let n = sweep.segments.max(1);
    if sweep.trail > 0.0 && sweep.color.a > 0.0 {
        for i in 0..n {
            let (k0, k1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            let alpha = sweep.color.a * falloff((k0 + k1) * 0.5).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let (a, b) = (
                tip(sweep.angle - sweep.trail * k0),
                tip(sweep.angle - sweep.trail * k1),
            );
            ui.quad_z([center, a, b, b], sweep.color.with_alpha(alpha), sweep.z);
        }
    }
    if sweep.edge.a > 0.0 && sweep.edge_px > 0.0 {
        let px = sweep.edge_px.round().max(1.0);
        ui.line_z(center, tip(sweep.angle), sweep.edge, px, sweep.z + 0.001);
    }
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
    fn scanlines_are_bounded_one_pixel_rows_clipped_to_the_screen() {
        let mut ui = ui();
        let screen = Rect::new(10.0, 10.0, 100.0, 30.0);
        scanlines(&mut ui, screen, 4.0, 3.0, Color::BLACK.with_alpha(0.1), 1.0);
        assert_eq!(ui.draws.len(), 10);
        assert!(ui.draws.iter().all(|d| d.max[1] - d.min[1] == 1.0));
        assert!(ui.draws.iter().all(|d| d.clip == [10.0, 10.0, 100.0, 30.0]));
        let mut ui = self::tests::ui();
        scanlines(
            &mut ui,
            Rect::new(0.0, 0.0, 10.0, 1.0e6),
            0.0,
            2.0,
            Color::BLACK,
            1.0,
        );
        assert_eq!(ui.draws.len(), MAX_SCANLINES);
    }

    #[test]
    fn radar_trail_fades_along_the_falloff_behind_a_brighter_edge() {
        let mut ui = ui();
        let sweep = RadarSweep {
            center: (100.4, 100.6),
            radius: 50.0,
            angle: 0.0,
            trail: 1.0,
            segments: 4,
            color: Color::WHITE.with_alpha(0.2),
            edge: Color::WHITE.with_alpha(0.6),
            edge_px: 1.6,
            z: 1.0,
        };
        radar_sweep(&mut ui, &sweep, |k| 1.0 - k);
        let alphas: Vec<f32> = ui.draws.iter().map(|d| d.color[3]).collect();
        assert!(alphas.windows(2).take(3).all(|w| w[0] > w[1]), "{alphas:?}");
        let edge = ui.draws.last().unwrap();
        assert!((edge.color[3] - 0.6).abs() < 1e-4);
        assert!(edge.z > 1.0);
        assert!(alphas[..4].iter().all(|a| *a <= 0.2));
    }
}
