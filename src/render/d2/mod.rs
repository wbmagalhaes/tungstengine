mod components;
pub mod gfx;
mod scene;
mod vector;
mod vector_gfx;

pub use components::{
    Camera2D, CursorWorld, GfxConfig, LayerShader, LayerShaders, MainCam, PIXELS_PER_UNIT,
    SpriteRenderer, View2D,
};
pub use gfx::Gfx;
pub use scene::{WorldDraws, gather_world, propagate_transforms, update_view};
pub use vector::{
    Ink, MeshId, VectorInstance, VectorLayer, VectorMesh, VectorScene, VectorSprite, VectorVertex,
    gather_vectors, smooth_closed, smooth_open,
};

pub mod prelude {
    pub use super::{
        Camera2D, CursorWorld, Ink, LayerShader, LayerShaders, MainCam, MeshId, PIXELS_PER_UNIT,
        SpriteRenderer, VectorInstance, VectorLayer, VectorMesh, VectorScene, VectorSprite, View2D,
        propagate_transforms, smooth_closed, smooth_open,
    };
}
