mod app;
mod headless;

#[cfg(target_arch = "wasm32")]
pub use app::run_web;
pub use app::{
    App, AppControl, FrameCost, FrameUi, SetupFn, WindowConfig, gather_scene, install_core, run,
    tick, world_to_view,
};
pub use headless::Headless;

pub mod prelude {
    pub use super::{App, AppControl};
}
