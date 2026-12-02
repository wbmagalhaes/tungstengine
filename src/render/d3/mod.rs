mod components;
pub mod model_override;
pub mod gfx;
mod post;
mod shader;
mod transition;
pub mod view;

pub use view::{PristineSlot, load_models, refresh_renderers, reload_model_overrides};

pub use components::{
    Blend, Camera, DepthLayer, Faces, Hidden, Hovered, MainCam, Material, Mesh, Outline, RenderSlot,
    Renderer, Shader,
};
pub use gfx::GfxConfig;
pub use post::{PostChain, PostPass, PostRegistry};
pub use shader::{MATERIAL_FLOATS, ParamSpec, ShaderRegistry};
pub use transition::{Transition, TransitionDef, TransitionMask, TransitionView};
pub use view::{
    CameraView, CursorRay, Lighting, MeshRegistry, OverlayHook, RenderItem, RenderStats, Scene,
    SceneOverride,
    Cell, SizeCull, Vertex, VisibleCells, propagate_transforms,
};

pub mod prelude {
    pub use super::{
        Blend, Camera, CursorRay, DepthLayer, Faces, Hidden, Hovered, Lighting, MainCam, Material, Mesh,
        MeshRegistry, Outline, RenderSlot, RenderStats, Renderer, Shader, propagate_transforms,
    };
}
