#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RenderResolution {
    #[default]
    Native,
    Scale(f32),
    FixedHeight(u32),
    IntegerScaledHeight(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpscaleFilter {
    Nearest,
    #[default]
    Linear,
}

impl UpscaleFilter {
    pub fn filter_mode(self) -> wgpu::FilterMode {
        match self {
            UpscaleFilter::Nearest => wgpu::FilterMode::Nearest,
            UpscaleFilter::Linear => wgpu::FilterMode::Linear,
        }
    }
}

fn scaled(len: u32, num: f64, den: f64) -> u32 {
    ((len as f64 * num / den).round() as u32).max(1)
}

impl RenderResolution {
    pub fn target_size(self, width: u32, height: u32, max_dim: u32) -> (u32, u32) {
        let (w, h) = (width.max(1), height.max(1));
        let (w, h) = match self {
            RenderResolution::Native => (w, h),
            RenderResolution::Scale(s) if s.is_finite() && s > 0.0 => {
                (scaled(w, s as f64, 1.0), scaled(h, s as f64, 1.0))
            }
            RenderResolution::Scale(_) => (w, h),
            RenderResolution::FixedHeight(rows) if rows > 0 && rows < h => {
                (scaled(w, rows as f64, h as f64), rows)
            }
            RenderResolution::FixedHeight(_) => (w, h),
            RenderResolution::IntegerScaledHeight(rows) if rows > 0 => {
                let factor = ((h as f64 / rows as f64).round() as u32).max(1);
                (scaled(w, 1.0, factor as f64), scaled(h, 1.0, factor as f64))
            }
            RenderResolution::IntegerScaledHeight(_) => (w, h),
        };
        let max_dim = max_dim.max(1);
        (w.min(max_dim), h.min(max_dim))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u32 = 8192;

    #[test]
    fn native_keeps_the_window_size() {
        assert_eq!(
            RenderResolution::Native.target_size(1920, 1080, MAX),
            (1920, 1080)
        );
        assert_eq!(RenderResolution::Native.target_size(1, 1, MAX), (1, 1));
    }

    #[test]
    fn zero_sized_window_never_yields_zero_targets() {
        for mode in [
            RenderResolution::Native,
            RenderResolution::Scale(0.5),
            RenderResolution::FixedHeight(360),
            RenderResolution::IntegerScaledHeight(360),
        ] {
            let (w, h) = mode.target_size(0, 0, MAX);
            assert!(w >= 1 && h >= 1, "{mode:?}");
        }
    }

    #[test]
    fn scale_is_a_fraction_of_each_axis() {
        assert_eq!(
            RenderResolution::Scale(0.5).target_size(1920, 1080, MAX),
            (960, 540)
        );
        assert_eq!(
            RenderResolution::Scale(0.5).target_size(1279, 721, MAX),
            (640, 361)
        );
        assert_eq!(
            RenderResolution::Scale(1.0).target_size(1279, 721, MAX),
            (1279, 721)
        );
        assert_eq!(
            RenderResolution::Scale(0.01).target_size(10, 10, MAX),
            (1, 1)
        );
    }

    #[test]
    fn invalid_scale_falls_back_to_native() {
        for s in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                RenderResolution::Scale(s).target_size(800, 600, MAX),
                (800, 600)
            );
        }
    }

    #[test]
    fn fixed_height_follows_the_window_aspect() {
        let mode = RenderResolution::FixedHeight(360);
        assert_eq!(mode.target_size(1920, 1080, MAX), (640, 360));
        assert_eq!(mode.target_size(2560, 1080, MAX), (853, 360));
        assert_eq!(mode.target_size(1080, 1920, MAX), (203, 360));
        assert_eq!(mode.target_size(1001, 999, MAX), (361, 360));
    }

    #[test]
    fn fixed_height_never_exceeds_the_window() {
        let mode = RenderResolution::FixedHeight(360);
        assert_eq!(mode.target_size(320, 200, MAX), (320, 200));
        assert_eq!(mode.target_size(640, 360, MAX), (640, 360));
        assert_eq!(
            RenderResolution::FixedHeight(0).target_size(640, 480, MAX),
            (640, 480)
        );
    }

    #[test]
    fn fixed_height_on_a_sliver_keeps_one_pixel() {
        assert_eq!(
            RenderResolution::FixedHeight(360).target_size(1, 4000, MAX),
            (1, 360)
        );
        assert_eq!(
            RenderResolution::FixedHeight(2).target_size(4000, 1000, MAX),
            (8, 2)
        );
    }

    #[test]
    fn integer_scaled_height_uses_a_whole_factor() {
        let mode = RenderResolution::IntegerScaledHeight(360);
        assert_eq!(mode.target_size(1920, 1080, MAX), (640, 360));
        assert_eq!(mode.target_size(1280, 720, MAX), (640, 360));
        assert_eq!(mode.target_size(2560, 1440, MAX), (640, 360));
        assert_eq!(mode.target_size(1600, 900, MAX), (533, 300));
        assert_eq!(mode.target_size(1366, 768, MAX), (683, 384));
        assert_eq!(mode.target_size(1921, 1081, MAX), (640, 360));
    }

    #[test]
    fn integer_scaled_height_keeps_small_windows_native() {
        let mode = RenderResolution::IntegerScaledHeight(360);
        assert_eq!(mode.target_size(400, 300, MAX), (400, 300));
        assert_eq!(mode.target_size(3, 1, MAX), (3, 1));
        assert_eq!(
            RenderResolution::IntegerScaledHeight(0).target_size(64, 48, MAX),
            (64, 48)
        );
    }

    #[test]
    fn targets_are_clamped_to_the_device_limit() {
        assert_eq!(
            RenderResolution::Scale(4.0).target_size(4000, 2000, 8192),
            (8192, 8000)
        );
        assert_eq!(
            RenderResolution::Native.target_size(9000, 100, 2048),
            (2048, 100)
        );
    }

    #[test]
    fn filters_map_to_wgpu() {
        assert_eq!(
            UpscaleFilter::Nearest.filter_mode(),
            wgpu::FilterMode::Nearest
        );
        assert_eq!(
            UpscaleFilter::Linear.filter_mode(),
            wgpu::FilterMode::Linear
        );
    }
}
