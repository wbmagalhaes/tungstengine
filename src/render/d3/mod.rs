mod components;
pub mod gfx;
pub mod model_override;
mod post;
mod resolution;
mod shader;
mod transition;
pub mod view;

pub use view::{PristineSlot, load_models, refresh_renderers, reload_model_overrides};

pub use components::{
    Blend, Camera, DepthLayer, Faces, Hidden, Hovered, MainCam, Material, Mesh, Outline,
    RenderSlot, Renderer, Shader, main_cam, main_cam_position,
};
pub use gfx::GfxConfig;
pub use post::{PostChain, PostPass, PostRegistry, PostResolution};
pub use resolution::{RenderResolution, UpscaleFilter};
pub use shader::{MATERIAL_FLOATS, ParamSpec, SKY_DEPTH, ShaderRegistry};
pub use transition::{Transition, TransitionDef, TransitionMask, TransitionView};
pub use view::{
    Awake, CELL_VEC4S, CameraView, Cell, CellParams, CellSet, CursorRay, Lighting, MeshRegistry, OverlayHook, RenderItem, RenderStats,
    MAX_CELLS, ParamCell, Scene, SceneOverride, SizeCull, Sleeping, Vertex, TransformTree, ViewAspect, VisibleCells, is_awake,
    propagate_transforms, update_sleeping,
};

pub mod prelude {
    pub use super::{
        Blend, Camera, CursorRay, DepthLayer, Faces, Hidden, Hovered, Lighting, MainCam, Material,
        Mesh, MeshRegistry, Outline, RenderSlot, RenderStats, Renderer, Shader, main_cam,
        main_cam_position, propagate_transforms,
    };
}
