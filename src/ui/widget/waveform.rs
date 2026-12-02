use crate::ui::immediate::UI;
use crate::ui::rect::Rect;
use crate::ui::widget::Widget;

pub struct Waveform<'a> {
    rect: Rect,
    samples: &'a [f32],
    head: Option<f32>,
    scale: f32,
}

impl<'a> Waveform<'a> {
    pub fn new(rect: Rect, samples: &'a [f32]) -> Self {
        Waveform {
            rect,
            samples,
            head: None,
            scale: 1.0,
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
}

impl Widget for Waveform<'_> {
    type Out = ();

    fn render(self, ui: &mut UI) {
        let th = ui.theme;
        let r = self.rect;
        ui.fill(r, th.field_bg);
        let mid = r.y + r.h * 0.5;
        let z = r.z + 0.001;
        ui.line_z((r.x, mid), (r.x + r.w, mid), th.track_hover, 1.0, z);
        let columns = (r.w / 2.0).max(1.0) as usize;
        if !self.samples.is_empty() {
            let per = self.samples.len().div_ceil(columns).max(1);
            for (c, chunk) in self.samples.chunks(per).enumerate() {
                let lo = chunk.iter().copied().fold(0.0f32, f32::min);
                let hi = chunk.iter().copied().fold(0.0f32, f32::max);
                let x = r.x + (c as f32 + 0.5) * r.w / columns as f32;
                let half = r.h * 0.5;
                let top = mid - (hi * self.scale).clamp(-1.0, 1.0) * half;
                let bottom = mid - (lo * self.scale).clamp(-1.0, 1.0) * half;
                ui.line_z((x, top), (x, bottom.max(top + 1.0)), th.value, 1.5, z + 0.001);
            }
        }
        if let Some(t) = self.head {
            let x = r.x + t.clamp(0.0, 1.0) * r.w;
            ui.line_z((x, r.y), (x, r.y + r.h), th.danger, 2.0, z + 0.002);
        }
    }
}
