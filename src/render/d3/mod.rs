mod adaptive;
mod bloom;
mod components;
pub mod gfx;
pub mod mirror;
pub mod model_override;
mod post;
mod resolution;
mod shader;
mod simplify;
mod transition;
pub mod view;

pub use view::{PristineSlot, load_models, refresh_renderers, reload_model_overrides};

pub use adaptive::{AdaptiveResolution, adapt_resolution};
pub use bloom::Bloom;
pub use components::{
    Blend, Camera, DepthLayer, DrawDistance, Faces, Hidden, Hovered, Lod, MainCam, MainCamExt,
    Material, Mesh, Outline, OutlineFade, OutlineLook, ReflectionOnly, RenderSlot, Renderer,
    Shader, Tags, outline_fade,
};
pub use gfx::{CaptureRequest, GfxConfig, SampleCounts};
pub use mirror::{MirrorSettings, MirrorView};
pub use post::{FXAA, PostChain, PostPass, PostRegistry, PostResolution};
pub use resolution::{RenderResolution, UpscaleFilter};
pub use shader::{MATERIAL_FLOATS, ParamSpec, SKY_DEPTH, ShaderRegistry};
pub use simplify::simplify;
pub use transition::{Transition, TransitionDef, TransitionMask, TransitionView};
pub use view::{
    Awake, CELL_VEC4S, CameraView, Cell, CellParams, CellSet, CursorRay, JOINT_ROWS, Lighting,
    MAX_CELLS, MeshRegistry, OverlayHook, ParamCell, RenderItem, RenderStats, Scene, SceneOverride,
    SizeCull, SkinVertex, Sleeping, TransformTree, Vertex, ViewAspect, VisibleCells, is_awake,
    propagate_transforms, push_joint_palette, update_sleeping,
};

pub mod prelude {
    pub use super::{
        Blend, Camera, CursorRay, DepthLayer, Faces, Hidden, Hovered, Lighting, MainCam,
        MainCamExt, Material, Mesh, MeshRegistry, Outline, RenderSlot, RenderStats, Renderer,
        Shader, Tags, propagate_transforms,
    };
}
