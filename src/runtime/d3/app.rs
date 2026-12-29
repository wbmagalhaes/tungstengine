use std::sync::Arc;
use web_time::Instant;

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::PhysicalKey;
use winit::window::{Window, WindowId};

use glam::{Mat4, Vec3};

use crate::animation::Animator;
use crate::ecs::prelude::*;
use crate::ui::UI;

use crate::input::{Input, PadBackend};
use crate::render::d3::gfx::{Gfx, GpuContext};
use crate::render::d3::mirror::Pane;
use crate::render::d3::{
    Camera, CameraView, CursorRay, Faces, Hovered, Lighting, MainCamExt, MeshRegistry, MirrorView,
    Outline, OverlayHook, PostChain, PostRegistry, RenderItem, RenderSlot, Renderer, Scene,
    ShaderRegistry, Transition, TransitionMask, propagate_transforms, update_sleeping,
};

#[derive(Default, Resource)]
pub struct AppControl {
    pub should_exit: bool,
    pub fullscreen: Option<bool>,
    pub cursor_lock: Option<bool>,
    pub lock_lost: bool,
}

#[derive(Resource)]
pub struct WindowConfig {
    pub title: String,
    pub fullscreen: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        WindowConfig {
            title: "game".to_string(),
            fullscreen: false,
        }
    }
}

pub type FrameUi = fn(&mut World, &mut UI);

pub struct App {
    world: World,
    frame_ui: FrameUi,
    ui: UI,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    last: Instant,
    pads: Option<PadBackend>,
    cursor_locked: bool,
    pointer_held: bool,
    held_since: Option<Instant>,
    last_click: Option<Instant>,
    motion: crate::input::MotionFilter,
    pacer: crate::runtime::pacing::FramePacer,
    #[cfg(target_arch = "wasm32")]
    pending: std::rc::Rc<std::cell::RefCell<Option<GpuContext>>>,
}

pub type SetupFn = fn(&mut World);

pub fn run(setup: SetupFn, frame_ui: FrameUi) -> Result<(), winit::error::EventLoopError> {
    let mut world = World::new();
    setup(&mut world);
    App::new(world, frame_ui).run()
}

#[cfg(target_arch = "wasm32")]
pub fn run_web(setup: SetupFn, frame_ui: FrameUi) {
    console_error_panic_hook::set_once();
    let _ = console_log::init_with_level(log::Level::Warn);
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(e) = crate::assets::load_preload().await {
            log::error!("{e}");
        }
        if let Err(e) = run(setup, frame_ui) {
            log::error!("event loop: {e}");
        }
    });
}

fn main_camera(world: &World) -> Option<(Mat4, f32, f32, f32)> {
    let cam = world.main_cam()?;
    let g = world.get::<GlobalTransform>(cam)?;
    let c = world.get::<Camera>(cam)?;
    Some((g.matrix(), c.fov, c.near, c.far))
}

pub fn world_to_view(world: &World, point: Vec3) -> Option<glam::Vec2> {
    let (cam, fov, near, far) = main_camera(world)?;
    let aspect = world
        .resource::<crate::render::d3::ViewAspect>()
        .map_or(16.0 / 9.0, |a| a.0);
    let proj = glam::camera::rh::proj::directx::perspective(fov, aspect, near, far);
    let clip = proj * cam.inverse() * point.extend(1.0);
    if clip.w <= near {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    Some(glam::Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5))
}

fn for_each_slot(
    world: &World,
    e: Entity,
    g: &GlobalTransform,
    r: &Renderer,
    mut visit: impl FnMut(Mat4, &RenderSlot),
) {
    let model = Mat4::from_translation(crate::ecs::render_offset(world, e)) * g.matrix();
    let animator = world.get::<Animator>(e);
    for slot in &r.slots {
        let model = match animator {
            Some(a) => model * a.delta(slot.bone),
            None => model,
        };
        visit(model, slot);
    }
}

#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct FrameCost {
    pub tick: f32,
    pub scene: f32,
    pub sync: f32,
    pub render: f32,
    pub acquire: f32,
    pub encode: f32,
    pub submit: f32,
    pub present: f32,
    pub work: f32,
}

fn set_aspect(world: &mut World, width: u32, height: u32) {
    if width > 0 && height > 0 {
        world.insert_resource(crate::render::d3::ViewAspect(width as f32 / height as f32));
    }
}

pub fn gather_scene(world: &World) -> Scene {
    let camera = main_camera(world)
        .map(|(world, fov, near, far)| CameraView {
            world,
            fov,
            near,
            far,
        })
        .unwrap_or_default();

    let frustum = crate::render::d3::view::Frustum::new(
        camera.world,
        camera.fov,
        camera.near,
        camera.far,
        world
            .resource::<crate::render::d3::ViewAspect>()
            .map_or(16.0 / 9.0, |a| a.0),
    );
    let lighting = world.resource::<Lighting>().copied().unwrap_or_default();
    let sun = crate::render::d3::gfx::ShadowVolume::new(&lighting, &camera);
    let meshes = world.resource::<MeshRegistry>().ok();
    let size_cull = world
        .resource::<crate::render::d3::SizeCull>()
        .ok()
        .copied();
    let eye = camera.world.w_axis.truncate();
    let cells = world
        .resource::<crate::render::d3::VisibleCells>()
        .ok()
        .copied()
        .unwrap_or_default();
    let tree = world.resource::<crate::render::d3::TransformTree>().ok();
    let shaders = world.resource::<crate::render::d3::ShaderRegistry>().ok();
    let settings = world
        .resource::<crate::render::d3::MirrorSettings>()
        .ok()
        .copied()
        .unwrap_or_default();
    let reflecting = settings.enabled && shaders.is_some_and(|sh| sh.any_mirror());
    let mut items = Vec::new();
    let mut reflectable: Vec<(RenderItem, Option<(Vec3, f32)>)> = Vec::new();
    let mut panes = Vec::new();
    let mut joints = Vec::new();
    let mut skin_tags = std::collections::HashMap::new();
    for (e, g, r) in world
        .query::<(&GlobalTransform, &Renderer)>()
        .without::<crate::render::d3::Hidden>()
    {
        let resolved = crate::render::d3::view::resolve_cell(world, tree, e);
        if !cells.shows_resolved(resolved) {
            continue;
        }
        let cell = crate::render::d3::view::param_row(world, e, resolved);
        let farthest = world.get::<crate::render::d3::DrawDistance>(e).map(|d| d.0);
        let far_mesh = world
            .get::<crate::render::d3::Lod>(e)
            .filter(|lod| eye.distance_squared(g.matrix().w_axis.truncate()) > lod.from.powi(2))
            .map(|lod| lod.mesh);
        let reflection_only = world.has::<crate::render::d3::ReflectionOnly>(e);
        let skinned = |s: &RenderSlot| meshes.is_some_and(|m| m.is_skinned(s.mesh));
        let skin_tag = world
            .get::<Animator>(e)
            .filter(|_| r.slots.iter().any(skinned))
            .and_then(|a| {
                let count = a.skeleton().joints.len();
                crate::render::d3::push_joint_palette(
                    &mut joints,
                    (0..count).map(|i| a.delta(Some(i))),
                )
            })
            .unwrap_or(0);
        if skin_tag != 0 {
            skin_tags.insert(e, skin_tag);
        }
        let size = g.matrix();
        if [size.x_axis, size.y_axis, size.z_axis] == [glam::Vec4::ZERO; 3] {
            continue;
        }
        for_each_slot(world, e, g, r, |model, s| {
            let cell = if skinned(s) { cell | skin_tag } else { cell };
            let mesh = far_mesh.unwrap_or(s.mesh);
            let mut visible = !reflection_only;
            let mut sphere = None;
            let mut casts = r.cast_shadows;
            if let Some((center, radius)) = meshes.and_then(|m| m.bounds(mesh)) {
                let scale = model
                    .x_axis
                    .truncate()
                    .length_squared()
                    .max(model.y_axis.truncate().length_squared())
                    .max(model.z_axis.truncate().length_squared())
                    .sqrt();
                let center = model.transform_point3(center);
                let radius = radius * scale;
                sphere = Some((center, radius));
                casts &= sun.holds(center, radius);
                let near = |most: f32| eye.distance_squared(center) <= (most + radius).powi(2);
                visible = !reflection_only
                    && farthest.is_none_or(near)
                    && frustum.sees(center, radius)
                    && size_cull.is_none_or(|c| c.keeps(eye, center, radius));
            }
            let item = RenderItem {
                mesh,
                model,
                color: s.material.color,
                shader: s.material.shader,
                faces: s.material.faces,
                metallic: s.material.metallic,
                roughness: s.material.roughness,
                uv_offset: s.material.uv_offset,
                uv_scale: s.material.uv_scale,
                params: s.material.params,
                layer: s.material.layer,
                blend: s.material.blend,
                emissive: s.material.emissive,
                cast_shadows: casts,
                outline_occlude: r.outline_occlude,
                cell,
                visible,
            };
            let glass = reflecting
                && shaders.is_some_and(|sh| sh.samples_mirror(s.material.shader.0 as usize));
            if glass {
                if visible
                    && let Some(pane) = meshes
                        .and_then(|m| m.data().get(s.mesh.index()))
                        .and_then(|(verts, _)| Pane::from_mesh(verts, model))
                {
                    panes.push(pane);
                }
            } else if reflecting {
                reflectable.push((item, sphere));
            }
            if visible || casts {
                items.push(item);
            }
        });
    }

    let aspect = world
        .resource::<crate::render::d3::ViewAspect>()
        .map_or(16.0 / 9.0, |a| a.0);
    let mirrors = crate::render::d3::mirror::group_planes(panes, eye, settings.range)
        .into_iter()
        .take(
            settings
                .max_passes
                .min(crate::render::d3::mirror::MAX_MIRRORS),
        )
        .map(|plane| {
            let world = crate::render::d3::mirror::reflected_camera(camera.world, plane);
            let reflected = crate::render::d3::view::Frustum::new(
                world,
                camera.fov,
                camera.near,
                camera.far,
                aspect,
            );
            let items = reflectable
                .iter()
                .filter(|(_, sphere)| {
                    sphere.is_none_or(|(c, r)| {
                        plane.truncate().dot(c) + plane.w > -r && reflected.sees(c, r)
                    })
                })
                .map(|(item, _)| RenderItem {
                    visible: true,
                    ..*item
                })
                .collect();
            MirrorView {
                camera: CameraView {
                    world,
                    fov: camera.fov,
                    near: camera.near,
                    far: camera.far,
                },
                plane,
                items,
            }
        })
        .collect();

    let mut outlines = Vec::new();
    let mut outline_ids = Vec::new();
    let mut outline_styles: Vec<crate::render::d3::view::OutlineStyle> = Vec::new();
    for (root, o) in world.query::<&Outline>() {
        let fade = world
            .get::<crate::render::d3::OutlineFade>(root)
            .map(|f| f.0);
        let alpha = match fade {
            Some(a) => a,
            None if world.has::<Hovered>(root) => 1.0,
            None => 0.0,
        };
        if alpha <= 0.0 {
            continue;
        }
        let mut color = o.color.to_array();
        color[3] *= (alpha * 16.0).round() / 16.0 * o.look.opacity;
        let style = crate::render::d3::view::OutlineStyle {
            color,
            width: o.width,
            look: o.look,
        };
        let id = match outline_styles.iter().position(|s| *s == style) {
            Some(i) => i + 1,
            None if outline_styles.len() < crate::render::d3::view::MAX_OUTLINE_STYLES => {
                outline_styles.push(style);
                outline_styles.len()
            }
            None => outline_styles.len(),
        } as u8;
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if world.has::<crate::render::d3::Hidden>(n) {
                continue;
            }
            if let Some(c) = world.get::<Children>(n) {
                stack.extend(c.0.iter().copied());
            }
            let (Some(g), Some(r)) = (world.get::<GlobalTransform>(n), world.get::<Renderer>(n))
            else {
                continue;
            };
            let cell = crate::render::d3::view::param_cell_of(world, n);
            let skin_tag = skin_tags.get(&n).copied().unwrap_or(0);
            for_each_slot(world, n, g, r, |model, s| {
                let cell = if meshes.is_some_and(|m| m.is_skinned(s.mesh)) {
                    cell | skin_tag
                } else {
                    cell
                };
                if !r.outline || s.material.blend != crate::render::d3::Blend::Opaque {
                    return;
                }
                outline_ids.push(id);
                outlines.push(RenderItem {
                    mesh: s.mesh,
                    model,
                    color: o.color,
                    shader: s.material.shader,
                    faces: Faces::Both,
                    metallic: 0.0,
                    roughness: 1.0,
                    uv_offset: [0.0, 0.0],
                    uv_scale: [1.0, 1.0],
                    params: s.material.params,
                    layer: s.material.layer,
                    blend: crate::render::d3::Blend::Opaque,
                    emissive: [0.0; 3],
                    cast_shadows: false,
                    outline_occlude: true,
                    cell,
                    visible: true,
                });
            });
        }
    }

    let time = world.resource::<Time>().map(|t| t.elapsed).unwrap_or(0.0);
    let post = world
        .resource::<PostChain>()
        .map(|c| c.passes.clone())
        .unwrap_or_default();

    Scene {
        camera,
        items,
        outlines,
        outline_ids,
        outline_styles,
        lighting,
        time,
        post,
        bloom: world.resource::<crate::render::d3::Bloom>().ok().copied(),
        joints,
        cell_params: world
            .resource::<crate::render::d3::CellParams>()
            .cloned()
            .unwrap_or_default(),
        mirrors,
    }
}

pub fn install_core(world: &mut World) {
    if world.resource::<AppControl>().is_err() {
        world.insert_resource(AppControl::default());
    }
    world.resource_core_mut::<Input>();
    world.insert_resource(CursorRay::default());
    world.insert_resource(Transition::default());
    if world.resource::<MeshRegistry>().is_err() {
        world.insert_resource(MeshRegistry::new());
    }
    if world.resource::<ShaderRegistry>().is_err() {
        world.insert_resource(ShaderRegistry::new());
    }
    if world.resource::<PostRegistry>().is_err() {
        world.insert_resource(PostRegistry::default());
    }
    if world.resource::<PostChain>().is_err() {
        world.insert_resource(PostChain::default());
    }
    if world.resource::<crate::sprites::Sprites>().is_err() {
        world.insert_resource(crate::sprites::Sprites::default());
    }
    #[cfg(feature = "perf-overlay")]
    crate::perf::install(world);
}

pub fn tick(world: &mut World, ui: Option<(&mut UI, FrameUi)>, w: f32, h: f32, dt: f32) {
    if let Ok(input) = world.resource_mut::<Input>() {
        input.tick(dt);
    }
    if let Ok(time) = world.resource_mut::<Time>() {
        time.advance(dt);
    }
    if let Ok(transition) = world.resource_mut::<Transition>() {
        transition.advance(dt);
    }
    let cursor = world
        .resource::<Input>()
        .map(|i| i.cursor)
        .unwrap_or((0.0, 0.0));
    update_cursor_ray(world, cursor, w, h);
    crate::audio::sync_volume(world);
    world.run();
    #[cfg(feature = "perf-overlay")]
    crate::perf::sample(world, dt);
    if let Some((ui, frame_ui)) = ui {
        crate::runtime::ui_pass(world, ui, frame_ui, (w, h, dt));
    }
    if let Ok(input) = world.resource_mut::<Input>() {
        input.end_frame();
    }
    propagate_transforms(world);
    update_sleeping(world);
}

const LOCK_CLICK_WINDOW: f32 = 1.0;
const LOCK_SETTLE: f32 = 0.3;

fn lock_cursor(window: &Window, on: bool) {
    use winit::window::CursorGrabMode;
    #[cfg(target_arch = "wasm32")]
    if on
        && !web_sys::window()
            .map(|w| w.navigator().user_activation().is_active())
            .unwrap_or(true)
    {
        return;
    }
    #[cfg(target_arch = "wasm32")]
    if on && lock_raw_pointer(window) {
        window.set_cursor_visible(false);
        return;
    }
    let result = if on {
        window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
    } else {
        window.set_cursor_grab(CursorGrabMode::None)
    };
    if let Err(e) = result {
        log::warn!("cursor grab: {e}");
    }
    window.set_cursor_visible(!on);
}

#[cfg(target_arch = "wasm32")]
fn lock_raw_pointer(window: &Window) -> bool {
    use wasm_bindgen::JsCast;
    use winit::platform::web::WindowExtWebSys;
    let Some(canvas) = window.canvas() else {
        return false;
    };
    let options = js_sys::Object::new();
    if js_sys::Reflect::set(&options, &"unadjustedMovement".into(), &true.into()).is_err() {
        return false;
    }
    let Ok(request) = js_sys::Reflect::get(&canvas, &"requestPointerLock".into()) else {
        return false;
    };
    let Ok(request) = request.dyn_into::<js_sys::Function>() else {
        return false;
    };
    let Ok(result) = request.call1(&canvas, &options) else {
        return false;
    };
    let Ok(promise) = result.dyn_into::<js_sys::Promise>() else {
        return true;
    };
    let fallback = canvas.clone();
    let rejected = wasm_bindgen::closure::Closure::<dyn FnMut(wasm_bindgen::JsValue)>::new(
        move |_: wasm_bindgen::JsValue| {
            fallback.request_pointer_lock();
        },
    );
    let _ = promise.catch(&rejected);
    rejected.forget();
    true
}

#[cfg(target_arch = "wasm32")]
fn pointer_locked() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.pointer_lock_element().is_some())
}

#[cfg(not(target_arch = "wasm32"))]
fn pointer_locked() -> bool {
    true
}

#[cfg(target_arch = "wasm32")]
fn browser_key(e: &web_sys::KeyboardEvent) -> bool {
    let key = e.key().to_ascii_lowercase();
    let command = e.ctrl_key() || e.meta_key();
    matches!(key.as_str(), "f5" | "f11" | "f12")
        || (command && key == "r")
        || (command && (e.shift_key() || e.alt_key()) && matches!(key.as_str(), "i" | "j" | "c"))
}

#[cfg(target_arch = "wasm32")]
fn pass_browser_keys() {
    use wasm_bindgen::JsCast;
    let Some(window) = web_sys::window() else {
        return;
    };
    let pass = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
        |e: web_sys::KeyboardEvent| {
            if browser_key(&e) {
                e.stop_immediate_propagation();
            }
        },
    );
    for kind in ["keydown", "keyup"] {
        let _ = window.add_event_listener_with_callback_and_bool(
            kind,
            pass.as_ref().unchecked_ref(),
            true,
        );
    }
    pass.forget();
}

fn update_cursor_ray(world: &mut World, cursor: (f32, f32), w: f32, h: f32) {
    let Some((cam_world, fov, near, far)) = main_camera(world) else {
        return;
    };

    let aspect = w / h.max(1.0);
    let inv = (glam::camera::rh::proj::directx::perspective(fov, aspect, near, far)
        * cam_world.inverse())
    .inverse();
    let ndc_x = cursor.0 / w * 2.0 - 1.0;
    let ndc_y = 1.0 - cursor.1 / h * 2.0;
    let near_p = inv.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
    let far_p = inv.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));

    if let Ok(ray) = world.resource_mut::<CursorRay>() {
        ray.origin = near_p;
        ray.dir = (far_p - near_p).normalize_or_zero();
    }
}

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn run(mut self) -> Result<(), winit::error::EventLoopError> {
        let event_loop = winit::event_loop::EventLoop::new()?;
        event_loop.run_app(&mut self)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn run(self) -> Result<(), winit::error::EventLoopError> {
        use winit::platform::web::EventLoopExtWebSys;
        let event_loop = winit::event_loop::EventLoop::new()?;
        event_loop.spawn_app(self);
        Ok(())
    }

    pub fn new(mut world: World, frame_ui: FrameUi) -> Self {
        install_core(&mut world);

        App {
            world,
            frame_ui,
            ui: UI::new(),
            window: None,
            gfx: None,
            last: Instant::now(),
            pads: PadBackend::new(),
            cursor_locked: false,
            pointer_held: false,
            held_since: None,
            last_click: None,
            motion: crate::input::MotionFilter::default(),
            pacer: Default::default(),
            #[cfg(target_arch = "wasm32")]
            pending: Default::default(),
        }
    }

    fn build_gfx(&self, gpu: GpuContext) -> Gfx {
        let registry = self
            .world
            .resource::<MeshRegistry>()
            .expect("MeshRegistry resource");
        let shaders = self
            .world
            .resource::<ShaderRegistry>()
            .expect("ShaderRegistry resource");
        let (shadow_size, samples) = self
            .world
            .resource::<crate::render::d3::GfxConfig>()
            .map(|c| (c.shadow_size, c.msaa))
            .unwrap_or((2048, 1));
        let sprites = self
            .world
            .resource::<crate::sprites::Sprites>()
            .expect("Sprites resource");
        let mask = self
            .world
            .resource::<TransitionMask>()
            .cloned()
            .unwrap_or_default();
        Gfx::with_context(gpu, registry, shaders, sprites, &mask, shadow_size, samples)
    }

    #[cfg(target_arch = "wasm32")]
    fn take_pending_gfx(&mut self) {
        if self.gfx.is_some() {
            return;
        }
        let Some(gpu) = self.pending.borrow_mut().take() else {
            return;
        };
        let mut gfx = self.build_gfx(gpu);
        if let Some(window) = self.window.as_ref() {
            let size = window.inner_size();
            gfx.resize(size.width, size.height);
            set_aspect(&mut self.world, size.width, size.height);
        }
        self.world.insert_resource(gfx.sample_counts());
        self.gfx = Some(gfx);
        self.last = Instant::now();
    }

    fn with_input(&mut self, f: impl FnOnce(&mut Input)) {
        if let Ok(input) = self.world.resource_mut::<Input>() {
            f(input);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let title = self
            .world
            .resource::<WindowConfig>()
            .map(|c| c.title.clone())
            .unwrap_or_else(|_| "game".to_string());
        let fullscreen = self
            .world
            .resource::<WindowConfig>()
            .is_ok_and(|c| c.fullscreen && !cfg!(target_arch = "wasm32"))
            .then_some(winit::window::Fullscreen::Borderless(None));
        let attributes = Window::default_attributes()
            .with_title(title)
            .with_fullscreen(fullscreen);
        #[cfg(target_arch = "wasm32")]
        let attributes = {
            use wasm_bindgen::JsCast;
            use winit::platform::web::WindowAttributesExtWebSys;
            let canvas = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.get_element_by_id("game"))
                .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok());
            attributes.with_canvas(canvas).with_prevent_default(true)
        };
        let window = Arc::new(event_loop.create_window(attributes).unwrap());
        #[cfg(target_arch = "wasm32")]
        pass_browser_keys();
        #[cfg(target_arch = "wasm32")]
        {
            let slot = self.pending.clone();
            let target = window.clone();
            self.window = Some(window);
            wasm_bindgen_futures::spawn_local(async move {
                match Gfx::context(target).await {
                    Ok(gpu) => *slot.borrow_mut() = Some(gpu),
                    Err(e) => log::error!("{e}"),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        match pollster::block_on(Gfx::context(window.clone())) {
            Ok(gpu) => {
                let gfx = self.build_gfx(gpu);
                self.world.insert_resource(gfx.sample_counts());
                self.gfx = Some(gfx);
                self.window = Some(window);
                self.last = Instant::now();
            }
            Err(e) => {
                log::error!("{e}");
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => {
                self.pacer.set_focused(false);
                self.with_input(Input::release_all);
            }
            WindowEvent::Focused(true) => {
                self.pacer.set_focused(true);
                if self.cursor_locked
                    && let Some(window) = self.window.as_ref()
                {
                    lock_cursor(window, true);
                }
            }
            WindowEvent::Occluded(occluded) => self.pacer.set_occluded(occluded),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = self.gfx.as_mut() {
                    gfx.resize(size.width, size.height);
                }
                set_aspect(&mut self.world, size.width, size.height);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.with_input(|input| input.cursor = (position.x as f32, position.y as f32));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state.is_pressed() {
                    self.last_click = Some(Instant::now());
                    if self.cursor_locked
                        && let Some(window) = self.window.as_ref()
                    {
                        lock_cursor(window, true);
                    }
                }
                self.with_input(|input| input.set_mouse(button, state.is_pressed()));
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => p.y as f32 / 60.0,
                };
                self.with_input(|input| input.add_scroll(d));
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.with_input(|input| input.set_key(code, event.state.is_pressed()));
                }
                if event.state.is_pressed()
                    && let Some(text) = event.text.as_ref().map(|t| t.to_string())
                {
                    self.with_input(|input| input.push_text(&text));
                }
            }
            WindowEvent::RedrawRequested => {
                #[cfg(target_arch = "wasm32")]
                self.take_pending_gfx();
                if self.gfx.is_none() {
                    return;
                }
                let now = Instant::now();
                let dt = (now - self.last).as_secs_f32().min(0.1);
                self.last = now;

                if let Some(pads) = self.pads.as_mut()
                    && let Ok(input) = self.world.resource_mut::<Input>()
                {
                    pads.poll(input);
                }
                let fullscreen = self
                    .world
                    .resource_mut::<AppControl>()
                    .ok()
                    .and_then(|c| c.fullscreen.take());
                if let (Some(on), Some(window)) = (fullscreen, self.window.as_ref()) {
                    window
                        .set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
                }
                let cursor_lock = self
                    .world
                    .resource_mut::<AppControl>()
                    .ok()
                    .and_then(|c| c.cursor_lock.take());
                if let Some(on) = cursor_lock {
                    self.cursor_locked = on;
                    let clicked = self
                        .last_click
                        .is_some_and(|t| t.elapsed().as_secs_f32() < LOCK_CLICK_WINDOW);
                    let now_ok = !on || !cfg!(target_arch = "wasm32") || clicked;
                    if now_ok && let Some(window) = self.window.as_ref() {
                        lock_cursor(window, on);
                    }
                }

                let held = pointer_locked();
                if cfg!(target_arch = "wasm32") {
                    if held && !self.pointer_held {
                        self.held_since = Some(Instant::now());
                    }
                    let settled = self
                        .held_since
                        .is_some_and(|t| t.elapsed().as_secs_f32() >= LOCK_SETTLE);
                    if self.pointer_held && !held && self.cursor_locked && settled {
                        if let Ok(c) = self.world.resource_mut::<AppControl>() {
                            c.lock_lost = true;
                        }
                        self.with_input(Input::release_all);
                    }
                    if !held {
                        self.held_since = None;
                    }
                    self.pointer_held = held;
                }
                let (w, h) = self.gfx.as_ref().map(Gfx::size).unwrap_or((0.0, 0.0));
                let started = Instant::now();
                let ui = Some((&mut self.ui, self.frame_ui));
                tick(&mut self.world, ui, w, h, dt);
                let ticked = Instant::now();

                let exit = self
                    .world
                    .resource::<AppControl>()
                    .map(|c| c.should_exit)
                    .unwrap_or(false);

                if exit {
                    event_loop.exit();
                }

                let staged = self
                    .world
                    .resource_mut::<crate::render::d3::SceneOverride>()
                    .ok()
                    .and_then(|s| s.0.take());
                let scene = match staged {
                    Some(scene) => scene,
                    None => {
                        let mut scene = gather_scene(&self.world);
                        if let Ok(clear) = self.world.resource::<crate::render::ClearColor>() {
                            scene.lighting.background = clear.0;
                        }
                        scene
                    }
                };
                let overlay = self.world.resource::<OverlayHook>().ok().copied();
                let examine = overlay.and_then(|o| (o.scene)(&self.world));
                let examine_intro = overlay.map_or(0.0, |o| (o.intro)(&self.world));
                let transition = self
                    .world
                    .resource::<Transition>()
                    .map(|t| t.view())
                    .unwrap_or_default();

                if cfg!(debug_assertions)
                    && let Some(changed) = self
                        .world
                        .resource_mut::<ShaderRegistry>()
                        .ok()
                        .map(|s| s.reload_changed())
                    && !changed.is_empty()
                    && let (Some(gfx), Ok(shaders)) =
                        (self.gfx.as_mut(), self.world.resource::<ShaderRegistry>())
                {
                    for handle in changed {
                        gfx.reload_program(handle, shaders);
                    }
                }

                if cfg!(debug_assertions)
                    && let Some(changed) = self
                        .world
                        .resource_mut::<PostRegistry>()
                        .ok()
                        .map(|p| p.reload_changed())
                    && !changed.is_empty()
                    && let (Some(gfx), Ok(post)) =
                        (self.gfx.as_mut(), self.world.resource::<PostRegistry>())
                {
                    for handle in changed {
                        gfx.reload_post_program(handle, post);
                    }
                }

                let gathered = Instant::now();
                let mut synced = gathered;
                let mut timing = crate::render::RenderTiming::default();
                if let Some(gfx) = self.gfx.as_mut() {
                    if let Ok(shaders) = self.world.resource::<ShaderRegistry>() {
                        gfx.ensure_programs(shaders);
                    }
                    if let Ok(post) = self.world.resource::<PostRegistry>() {
                        gfx.ensure_post_programs(post);
                    }
                    if let Ok(c) = self.world.resource::<crate::render::d3::GfxConfig>() {
                        gfx.set_render_resolution(c.render_resolution, c.upscale_filter);
                        gfx.set_vsync(c.vsync);
                        gfx.set_quality(c.msaa, c.shadow_size);
                    }
                    if let Ok(meshes) = self.world.resource_mut::<MeshRegistry>() {
                        gfx.sync_meshes(meshes);
                    }
                    if let Some(c) = self
                        .world
                        .remove_resource::<crate::render::d3::CaptureRequest>()
                    {
                        gfx.capture(c);
                    }
                    synced = Instant::now();
                    gfx.render(
                        &scene,
                        examine.as_ref(),
                        examine_intro,
                        &self.ui.draws,
                        &transition,
                    );
                    self.world.insert_resource(gfx.stats());
                    timing = gfx.timing();
                }
                let ms = |a: Instant, b: Instant| (b - a).as_secs_f32() * 1000.0;
                let done = Instant::now();
                let (limit, background) = self
                    .world
                    .resource::<crate::render::d3::GfxConfig>()
                    .map_or((None, None), |c| (c.fps_limit, c.background_fps));
                self.pacer.frame_done(done, limit, background);
                let cost = FrameCost {
                    tick: ms(started, ticked),
                    scene: ms(ticked, gathered),
                    sync: ms(gathered, synced),
                    render: ms(synced, done),
                    acquire: timing.acquire,
                    encode: timing.encode,
                    submit: timing.submit,
                    present: timing.present,
                    work: ms(now, done),
                };
                #[cfg(feature = "perf-overlay")]
                {
                    let mut sample = crate::perf::FrameSample::default()
                        .phase("tick", cost.tick)
                        .phase("scene", cost.scene)
                        .phase("sync", cost.sync)
                        .phase("acquire", cost.acquire)
                        .phase("encode", cost.encode)
                        .phase("submit", cost.submit)
                        .phase("present", cost.present);
                    sample.work = cost.work;
                    sample.counts = self
                        .world
                        .resource::<crate::render::d3::RenderStats>()
                        .ok()
                        .map(|s| crate::render::RenderCounts {
                            draw_calls: s.draw_calls,
                            instances: s.instances,
                            triangles: s.triangles,
                        });
                    self.world.insert_resource(sample);
                }
                self.world.insert_resource(cost);
            }
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let winit::event::DeviceEvent::MouseMotion { delta } = event {
            let (dx, dy) = (delta.0 as f32, delta.1 as f32);
            if cfg!(target_arch = "wasm32") && (!pointer_locked() || !self.motion.accept(dx, dy)) {
                return;
            }
            self.with_input(|input| input.add_mouse_motion(dx, dy));
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            self.pacer.wait(event_loop, window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::d3::{Material, Mesh, ReflectionOnly, Shader, ShaderRegistry};

    fn spawn_box(world: &mut World, at: Vec3, size: Vec3, material: Material) -> Entity {
        let e = world.spawn();
        world.insert(
            e,
            GlobalTransform(Mat4::from_scale_rotation_translation(
                size,
                glam::Quat::IDENTITY,
                at,
            )),
        );
        world.insert(e, Renderer::new(Mesh::CUBE, material));
        e
    }

    #[test]
    fn reflection_only_is_left_out_of_the_main_view_but_drawn_in_the_mirror() {
        let mut world = World::new();
        world.insert_resource(MeshRegistry::new());
        let mut shaders = ShaderRegistry::new();
        let glass = shaders.source(
            "glass",
            "vec4 frag(Surface s) { return mirror_active(s.world) ? sample_mirror() : s.color; }",
        );
        world.insert_resource(shaders);
        let cam = world.spawn();
        world.insert(cam, GlobalTransform(Mat4::IDENTITY));
        world.insert(cam, Camera::default());
        world.insert(cam, crate::render::d3::MainCam);
        let mut pane = Material::LIT;
        pane.shader = Shader(glass);
        spawn_box(
            &mut world,
            Vec3::new(0.0, 0.0, -3.0),
            Vec3::new(2.0, 2.0, 0.02),
            pane,
        );
        let body = spawn_box(
            &mut world,
            Vec3::new(0.0, 0.0, -0.5),
            Vec3::splat(0.3),
            Material::LIT,
        );
        world.insert(body, ReflectionOnly);
        let at = |m: &Mat4| m.w_axis.truncate().distance(Vec3::new(0.0, 0.0, -0.5)) < 1e-4;

        let scene = gather_scene(&world);
        let main: Vec<_> = scene.items.iter().filter(|i| at(&i.model)).collect();
        assert_eq!(main.len(), 1);
        assert!(!main[0].visible);
        assert!(main[0].cast_shadows);
        let mirror = scene.mirrors.first().expect("mirror");
        assert!(mirror.items.iter().any(|i| at(&i.model) && i.visible));

        world.remove::<ReflectionOnly>(body);
        let scene = gather_scene(&world);
        assert!(scene.items.iter().any(|i| at(&i.model) && i.visible));
    }
}
