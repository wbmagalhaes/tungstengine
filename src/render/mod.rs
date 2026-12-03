pub mod core;
pub mod ui;

pub use core::ClearColor;

#[derive(Default, Clone, Copy, Debug)]
pub struct RenderTiming {
    pub acquire: f32,
    pub encode: f32,
    pub submit: f32,
    pub present: f32,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct RenderCounts {
    pub draw_calls: u32,
    pub instances: u32,
    pub triangles: u32,
}

#[cfg(any(feature = "2d", feature = "3d"))]
pub(crate) fn elapsed_ms(since: web_time::Instant) -> f32 {
    since.elapsed().as_secs_f32() * 1000.0
}

#[cfg(feature = "2d")]
pub mod d2;
#[cfg(feature = "3d")]
pub mod d3;
