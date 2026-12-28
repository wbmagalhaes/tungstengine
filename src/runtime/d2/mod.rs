mod app;
mod game;
mod headless;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
mod server;

pub use app::{App, AppControl, FrameUi, WindowConfig};
pub use game::{boot, pause_menu, run};
pub use headless::{Headless, ScriptExt, key_code};
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
pub use server::run_server;

pub mod prelude {
    pub use super::{App, AppControl, Headless, WindowConfig};
}
