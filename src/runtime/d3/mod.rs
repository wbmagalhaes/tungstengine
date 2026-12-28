mod app;
mod headless;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
mod server;

#[cfg(target_arch = "wasm32")]
pub use app::run_web;
pub use app::{
    App, AppControl, FrameCost, FrameUi, SetupFn, WindowConfig, gather_scene, install_core, run,
    tick, world_to_view,
};
pub use headless::Headless;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
pub use server::run_server;

pub mod prelude {
    pub use super::{App, AppControl};
}
