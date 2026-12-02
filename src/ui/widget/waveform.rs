use crate::ui::immediate::UI;
use crate::ui::rect::Rect;
use crate::ui::widget::Widget;

const AXIS_H: f32 = 18.0;
const TICK_H: f32 = 5.0;
const AXIS_FONT: f32 = 11.0;
const MIN_TICK_PX: f32 = 70.0;
const TICK_STEPS: [f32; 9] = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0];
const SILENCE: f32 = 1e-5;

pub struct Waveform<'a> {
    rect: Rect,
    samples: &'a [f32],
    head: Option<f32>,
    scale: f32,
    normalize: bool,
    seconds: Option<f32>,
}

impl<'a> Waveform<'a> {
    pub fn new(rect: Rect, samples: &'a [f32]) -> Self {
        Waveform {
            rect,
            samples,
            head: None,
            scale: 1.0,
            normalize: false,
            seconds: None,
        }
    }

    pub fn head(mut self, head: Option<f32>) -> Self {
        self.head = head;
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn normalize(mut self, normalize: bool) -> Self {
        self.normalize = normalize;
        self
    }

    pub fn seconds(mut self, seconds: f32) -> Self {
        self.seconds = Some(seconds);
        self
    }
}

pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

pub fn peak_db(samples: &[f32]) -> f32 {
    20.0 * peak(samples).max(SILENCE).log10()
}

pub fn tick_step(seconds: f32, width: f32) -> f32 {
    let fits = (width / MIN_TICK_PX).max(1.0);
    TICK_STEPS
        .into_iter()
        .find(|s| seconds / s <= fits)
        .unwrap_or(TICK_STEPS[TICK_STEPS.len() - 1])
}

impl Widget for Waveform<'_> {
    type Out = ();

    fn render(self, ui: &mut UI) {
        let th = ui.theme;
        let full = self.rect;
        let axis = self.seconds.is_some();
        let r = if axis {
            Rect::new(full.x, full.y, full.w, (full.h - AXIS_H).max(1.0)).with_z(full.z)
        } else {
            full
        };
        ui.fill(r, th.field_bg);
        let mid = r.y + r.h * 0.5;
        let z = r.z + 0.001;
        ui.line_z((r.x, mid), (r.x + r.w, mid), th.track_hover, 1.0, z);
        let scale = if self.normalize {
            let p = peak(self.samples);
            if p > SILENCE { 0.95 / p } else { 1.0 }
        } else {
            self.scale
        };
        let columns = (r.w / 2.0).max(1.0) as usize;
        if !self.samples.is_empty() {
            let per = self.samples.len().div_ceil(columns).max(1);
            let columns_used = self.samples.len().div_ceil(per);
            for (c, chunk) in self.samples.chunks(per).enumerate() {
                let lo = chunk.iter().copied().fold(0.0f32, f32::min);
                let hi = chunk.iter().copied().fold(0.0f32, f32::max);
                let x = r.x + (c as f32 + 0.5) * r.w / columns_used as f32;
                let half = r.h * 0.5;
                let top = mid - (hi * scale).clamp(-1.0, 1.0) * half;
                let bottom = mid - (lo * scale).clamp(-1.0, 1.0) * half;
                ui.line_z(
                    (x, top),
                    (x, bottom.max(top + 1.0)),
                    th.value,
                    1.5,
                    z + 0.001,
                );
            }
        }
        if let Some(seconds) = self.seconds.filter(|s| *s > 0.0) {
            let step = tick_step(seconds, r.w);
            let base = r.y + r.h;
            let count = (seconds / step).floor() as usize;
            for i in 0..=count {
                let t = i as f32 * step;
                let x = r.x + t / seconds * r.w;
                ui.line_z((x, base), (x, base + TICK_H), th.label, 1.0, z);
                let text = if step < 0.1 {
                    format!("{t:.2}")
                } else {
                    format!("{t:.1}")
                };
                let w = ui.text_width(AXIS_FONT, &text);
                let tx = (x - w * 0.5).clamp(full.x, full.x + full.w - w);
                ui.label(tx, base + TICK_H, &text, th.disabled_fg, AXIS_FONT, z);
            }
        }
        if let Some(t) = self.head {
            let x = r.x + t.clamp(0.0, 1.0) * r.w;
            ui.line_z((x, r.y), (x, r.y + r.h), th.danger, 2.0, z + 0.002);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_reads_quiet_sounds() {
        let s = [0.0, 0.01, -0.02, 0.005];
        assert!((peak(&s) - 0.02).abs() < 1e-6);
        assert!((peak_db(&s) - (-33.98)).abs() < 0.01);
    }

    #[test]
    fn ticks_fit_the_width() {
        assert_eq!(tick_step(1.0, 700.0), 0.1);
        assert_eq!(tick_step(0.3, 700.0), 0.05);
        assert_eq!(tick_step(30.0, 700.0), 5.0);
    }
}
