use std::sync::Arc;
use web_time::Instant;

use crate::render::{RenderTiming, elapsed_ms};

use glam::Vec3;
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::ecs::FastMap;
use crate::ecs::prelude::*;
use crate::render::ui::UiRenderer;
use crate::ui::DrawRect;

use super::components::Blend;
use super::post::{
    FULLSCREEN_VERTEX, PASSTHROUGH_FRAGMENT, PostRegistry, PostResolution, output_split,
};
pub use super::resolution::{RenderResolution, UpscaleFilter};
use super::shader::{MATERIAL_FLOATS, SKY_DEPTH, ShaderRegistry};
use super::transition::TransitionView;
use super::view::{self, CameraView, Scene};
use crate::texture::Texture2D;

#[derive(Resource, Clone, Copy, Debug)]
pub struct GfxConfig {
    pub shadow_size: u32,
    pub msaa: u32,
    pub render_resolution: RenderResolution,
    pub upscale_filter: UpscaleFilter,
    pub vsync: bool,
    pub fps_limit: Option<u32>,
    pub background_fps: Option<u32>,
}

#[derive(Resource, Clone, Debug, PartialEq, Eq)]
pub struct SampleCounts(pub Vec<u32>);

impl Default for SampleCounts {
    fn default() -> Self {
        SampleCounts(vec![1, 4])
    }
}

impl SampleCounts {
    pub fn fit(&self, wanted: u32) -> u32 {
        let fits = self.0.iter().filter(|n| **n <= wanted);
        fits.max().copied().unwrap_or(1)
    }
}

impl Default for GfxConfig {
    fn default() -> Self {
        GfxConfig {
            shadow_size: 2048,
            msaa: 1,
            render_resolution: RenderResolution::Native,
            upscale_filter: UpscaleFilter::default(),
            vsync: true,
            fps_limit: None,
            background_fps: Some(15),
        }
    }
}

const SHADOW_WGSL: &str = r#"
struct Light { light_vp: mat4x4<f32> };
@group(0) @binding(0) var<uniform> light: Light;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(2) m0: vec4<f32>,
    @location(3) m1: vec4<f32>,
    @location(4) m2: vec4<f32>,
    @location(5) m3: vec4<f32>,
};

@vertex
fn vs(in: VsIn) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    return light.light_vp * model * vec4<f32>(in.position, 1.0);
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(p.z, 0.0, 0.0, 1.0);
}
"#;

const SHADOW_SKINNED_WGSL: &str = r#"
struct Light { light_vp: mat4x4<f32> };
@group(0) @binding(0) var<uniform> light: Light;
struct Joints { rows: array<vec4<f32>, 1024> };
@group(0) @binding(1) var<uniform> joints: Joints;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(2) m0: vec4<f32>,
    @location(3) m1: vec4<f32>,
    @location(4) m2: vec4<f32>,
    @location(5) m3: vec4<f32>,
    @location(7) cell: u32,
    @location(14) bones: vec4<u32>,
    @location(15) weights: vec4<f32>,
};

fn joint_matrix(j: u32) -> mat4x4<f32> {
    let r0 = joints.rows[j * 3u];
    let r1 = joints.rows[j * 3u + 1u];
    let r2 = joints.rows[j * 3u + 2u];
    return mat4x4<f32>(
        vec4<f32>(r0.x, r1.x, r2.x, 0.0),
        vec4<f32>(r0.y, r1.y, r2.y, 0.0),
        vec4<f32>(r0.z, r1.z, r2.z, 0.0),
        vec4<f32>(r0.w, r1.w, r2.w, 1.0),
    );
}

@vertex
fn vs(in: VsIn) -> @builtin(position) vec4<f32> {
    var model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    let tag = in.cell >> 16u;
    if (tag != 0u) {
        var skin = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
        var total = 0.0;
        for (var i = 0; i < 4; i++) {
            if (in.weights[i] > 0.0) {
                skin += joint_matrix(tag - 1u + in.bones[i]) * in.weights[i];
                total += in.weights[i];
            }
        }
        if (total > 0.0) {
            model = model * skin;
        }
    }
    return light.light_vp * model * vec4<f32>(in.position, 1.0);
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(p.z, 0.0, 0.0, 1.0);
}
"#;
const SKIN_COMPUTE_WGSL: &str = r#"
struct Joints { rows: array<vec4<f32>, 1024> };
struct Params { base: u32, count: u32, pad0: u32, pad1: u32 };
@group(0) @binding(0) var<storage, read> src: array<f32>;
@group(0) @binding(1) var<storage, read> skin: array<u32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;
@group(0) @binding(3) var<uniform> joints: Joints;
@group(0) @binding(4) var<uniform> params: Params;

fn joint_matrix(j: u32) -> mat4x4<f32> {
    let r0 = joints.rows[j * 3u];
    let r1 = joints.rows[j * 3u + 1u];
    let r2 = joints.rows[j * 3u + 2u];
    return mat4x4<f32>(
        vec4<f32>(r0.x, r1.x, r2.x, 0.0),
        vec4<f32>(r0.y, r1.y, r2.y, 0.0),
        vec4<f32>(r0.z, r1.z, r2.z, 0.0),
        vec4<f32>(r0.w, r1.w, r2.w, 1.0),
    );
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let v = id.x;
    if (v >= params.count) {
        return;
    }
    let s = v * 6u;
    let o = v * 12u;
    let bones = vec4<u32>(skin[s] & 0xFFFFu, skin[s] >> 16u, skin[s + 1u] & 0xFFFFu, skin[s + 1u] >> 16u);
    let weights = vec4<f32>(
        bitcast<f32>(skin[s + 2u]),
        bitcast<f32>(skin[s + 3u]),
        bitcast<f32>(skin[s + 4u]),
        bitcast<f32>(skin[s + 5u]),
    );
    var m = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    var total = 0.0;
    for (var i = 0; i < 4; i++) {
        if (weights[i] > 0.0) {
            m += joint_matrix(params.base + bones[i]) * weights[i];
            total += weights[i];
        }
    }
    let p = vec3<f32>(src[o], src[o + 1u], src[o + 2u]);
    let n = vec3<f32>(src[o + 3u], src[o + 4u], src[o + 5u]);
    var sp = p;
    var sn = n;
    if (total > 0.0) {
        sp = (m * vec4<f32>(p, 1.0)).xyz;
        sn = normalize((m * vec4<f32>(n, 0.0)).xyz);
    }
    dst[o] = sp.x;
    dst[o + 1u] = sp.y;
    dst[o + 2u] = sp.z;
    dst[o + 3u] = sn.x;
    dst[o + 4u] = sn.y;
    dst[o + 5u] = sn.z;
    for (var k = 6u; k < 12u; k++) {
        dst[o + k] = src[o + k];
    }
}
"#;

const SHADOW_RANGE: f32 = 22.0;
const SHADOW_SLACK: f32 = 0.5;
const SHADOW_EYE: f32 = 40.0;
const SHADOW_NEAR: f32 = 1.0;
const SHADOW_FAR: f32 = 90.0;
const SHADOW_FOCUS_MAX: f32 = 40.0;
const SHADOW_FOCUS_DEFAULT: f32 = 15.0;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

const OUTLINE_UNIFORM_FLOATS: usize = 4 + view::MAX_OUTLINE_STYLES * 12;

type CoverKey = (usize, usize, usize, [u32; MATERIAL_FLOATS]);
type OutlineKey = (usize, usize, usize, [u32; MATERIAL_FLOATS], u8);
type CoverDraw = (usize, usize, usize, wgpu::BindGroup, u64, u32);
type OutlineDraw = (usize, usize, usize, wgpu::BindGroup, u64, u32, u8);

const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Unorm;

const OUTLINE_WGSL: &str = r#"
struct O { params: vec4<f32>, colors: array<vec4<f32>, 8>, widths: array<vec4<f32>, 8>, looks: array<vec4<f32>, 8> };
@group(0) @binding(0) var<uniform> o: O;
@group(0) @binding(1) var mask: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let xy = corners[i];
    var out: VsOut;
    out.clip = vec4<f32>(xy, 0.0, 1.0);
    out.uv = xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    return out;
}

fn id_at(px: vec2<i32>, size: vec2<i32>) -> i32 {
    let p = clamp(px, vec2<i32>(0, 0), size - vec2<i32>(1, 1));
    return i32(round(textureLoad(mask, p, 0).r * 255.0));
}

fn nearest(px: vec2<i32>, size: vec2<i32>, reach: f32, hard: bool, torn: bool) -> vec2<f32> {
    let steps = i32(clamp(ceil(reach), 1.0, 16.0));
    for (var s = 1; s <= steps; s = s + 1) {
        let d = reach * f32(s) / f32(steps);
        for (var k = 0; k < 16; k = k + 1) {
            let ang = f32(k) / 16.0 * 6.2831853;
            var dir = vec2<f32>(cos(ang), sin(ang));
            if (hard) {
                dir = dir / max(abs(dir.x), abs(dir.y));
            }
            let id = id_at(px + vec2<i32>(round(dir * d)), size);
            if (id >= 1 && id <= 8 && (o.looks[id - 1].y > 0.5) == hard
                && (o.looks[id - 1].z > 0.0) == torn) {
                return vec2<f32>(f32(id), d);
            }
        }
    }
    return vec2<f32>(0.0, 0.0);
}

fn hash(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(round(1.0 / o.params.xy));
    let px = vec2<i32>(in.uv * vec2<f32>(size));
    let here = textureLoad(mask, px, 0);
    if (here.g > 0.5 || i32(round(here.r * 255.0)) != 0) {
        return vec4<f32>(0.0);
    }
    let reach = o.params.w;
    let time = o.params.z;
    var any_hard = false;
    var any_round = false;
    for (var i = 0; i < 8; i = i + 1) {
        if (o.widths[i].x > 0.0) {
            if (o.looks[i].y > 0.5) {
                any_hard = true;
            } else {
                any_round = true;
            }
        }
    }
    var tear = 0.0;
    var band_px = 1.0;
    for (var i = 0; i < 8; i = i + 1) {
        tear = max(tear, o.looks[i].z);
        band_px = max(band_px, o.looks[i].w);
    }
    let band = floor(f32(px.y) / band_px);
    let tick = floor(time * 14.0);
    let roll = hash(vec2<f32>(band, tick));
    let burst = hash(vec2<f32>(0.0, floor(time * 5.0)));
    var shift = 0.0;
    if (burst > 0.35 && roll > 0.55) {
        shift = (hash(vec2<f32>(band + 17.0, tick)) * 2.0 - 1.0) * tear;
    }
    let torn_px = px + vec2<i32>(i32(round(shift)), 0);
    var found = 0;
    var dist = 0.0;
    for (var pass_i = 0; pass_i < 4; pass_i = pass_i + 1) {
        let hard = pass_i % 2 == 1;
        let torn = pass_i >= 2;
        if ((hard && !any_hard) || (!hard && !any_round) || (torn && tear <= 0.0)) {
            continue;
        }
        var at = px;
        if (torn) {
            at = torn_px;
        }
        let r = nearest(at, size, reach, hard, torn);
        if (i32(r.x) != 0 && (found == 0 || r.y < dist)) {
            found = i32(r.x);
            dist = r.y;
        }
    }
    if (found == 0) {
        return vec4<f32>(0.0);
    }
    let w = o.widths[found - 1];
    let look = o.looks[found - 1];
    let c = o.colors[found - 1];
    let width = w.x + w.y * (0.5 + 0.5 * sin(time * w.z));
    let ether = look.x;
    let gap = w.w;
    let soft = width * (1.0 + ether);
    var a = 0.0;
    if (dist <= soft + 0.5) {
        a = 1.0;
    }
    if (gap > 0.0) {
        let outer = width + 0.5 + gap;
        let ring = max(1.0, width * 0.5);
        if (dist > outer && dist <= outer + ring) {
            a = 0.8;
        }
    }
    if (ether > 0.0 && a > 0.0) {
        let fall = clamp(1.0 - dist / (soft + 1.0), 0.0, 1.0);
        let n = hash(floor(vec2<f32>(px) / 2.0) + floor(time * 12.0));
        a = a * mix(1.0, fall * (0.55 + 0.45 * n), ether);
    }
    return vec4<f32>(c.rgb, c.a * a);
}
"#;

const TRANSITION_WGSL: &str = r#"
struct T {
    color: vec4<f32>,
    cutoff: f32,
    soft: f32,
    aspect: f32,
    flip: f32,
};
@group(0) @binding(0) var<uniform> t: T;
@group(0) @binding(1) var mask: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let xy = corners[i];
    var out: VsOut;
    out.clip = vec4<f32>(xy, 0.0, 1.0);
    out.uv = xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    var p = in.uv - vec2<f32>(0.5, 0.5);
    if (t.aspect >= 1.0) {
        p.y = p.y / t.aspect;
    } else {
        p.x = p.x * t.aspect;
    }
    let uv = p + vec2<f32>(0.5, 0.5);
    let sampled = textureSample(mask, samp, uv).r;
    let m = mix(sampled, 1.0 - sampled, t.flip);
    let edge = 1.0 - t.cutoff;
    let coverage = smoothstep(edge - t.soft, edge, m);
    return vec4<f32>(t.color.rgb, t.color.a * coverage);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    model: [[f32; 4]; 4],
    color: [f32; 4],
    shader: u32,
    mr: [f32; 2],
    uvt: [f32; 4],
    emissive: [f32; 3],
    cell: u32,
}

const CELL_BUFFER_BYTES: u64 = (view::CELL_ROWS * view::CELL_VEC4S * 16) as u64;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LightUniform {
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    ambient: [f32; 4],
    sky: [f32; 4],
    cam_pos: [f32; 4],
    screen: [f32; 4],
    mirrors: [[f32; 4]; super::mirror::MAX_MIRRORS],
}

type DrawKey = (usize, usize, usize, usize, usize, usize, usize, usize, bool);

type TextureKey = (usize, usize);

const NO_TEXTURE: TextureKey = (usize::MAX, usize::MAX);

const INSTANCE_STRIDE: u64 = std::mem::size_of::<Instance>() as u64;

struct SceneDraw {
    blend: usize,
    prog: usize,
    mesh: usize,
    face: usize,
    layer: usize,
    pid: usize,
    cast: usize,
    occlude: usize,
    shown: bool,
    tex: TextureKey,
    buffer: wgpu::Buffer,
    offset: u64,
    count: u32,
}

fn instance_slice(buffer: &wgpu::Buffer, offset: u64, count: u32) -> wgpu::BufferSlice<'_> {
    buffer.slice(offset..offset + count as u64 * INSTANCE_STRIDE)
}

type DrawOrder = (
    usize,
    std::cmp::Reverse<usize>,
    usize,
    usize,
    usize,
    TextureKey,
    usize,
    usize,
    usize,
    bool,
);

fn draw_order(key: &DrawKey, tex: TextureKey) -> DrawOrder {
    let &(blend, prog, mesh, face, layer, pid, cast, occlude, shown) = key;
    (
        blend,
        std::cmp::Reverse(occlude),
        prog,
        layer,
        face,
        tex,
        pid,
        mesh,
        cast,
        shown,
    )
}

fn order_groups(
    groups: FastMap<DrawKey, Vec<Instance>>,
    tex_of: impl Fn(usize) -> TextureKey,
) -> Vec<(DrawKey, Vec<Instance>)> {
    let mut ordered: Vec<(DrawKey, Vec<Instance>)> = groups.into_iter().collect();
    ordered.sort_by_key(|(key, _)| draw_order(key, tex_of(key.2)));
    ordered
}

fn pack_instances<'a>(
    groups: impl IntoIterator<Item = &'a [Instance]>,
) -> (Vec<Instance>, Vec<(u64, u32)>) {
    let mut packed: Vec<Instance> = Vec::new();
    let mut ranges: Vec<(u64, u32)> = Vec::new();
    for insts in groups {
        ranges.push((packed.len() as u64 * INSTANCE_STRIDE, insts.len() as u32));
        packed.extend_from_slice(insts);
    }
    (packed, ranges)
}

fn arena_capacity(current: u64, needed: u64) -> u64 {
    needed
        .max(current.saturating_mul(2))
        .next_power_of_two()
        .max(256)
}

fn texture_key(base: Option<usize>, detail: Option<usize>, views: usize) -> TextureKey {
    let slot = |img: Option<usize>| img.map(|n| n + 1).filter(|&v| v < views).unwrap_or(0);
    (slot(base), slot(detail))
}

struct Bound<T>(Option<T>);

impl<T: PartialEq> Bound<T> {
    fn new() -> Self {
        Bound(None)
    }

    fn change(&mut self, value: T) -> bool {
        if self.0.as_ref() == Some(&value) {
            return false;
        }
        self.0 = Some(value);
        true
    }
}

fn make_post_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    globals: &wgpu::Buffer,
    src: &wgpu::TextureView,
    depth: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("post-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(depth),
            },
        ],
    })
}

fn make_upscale_sampler(device: &wgpu::Device, filter: UpscaleFilter) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("upscale-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: filter.filter_mode(),
        min_filter: filter.filter_mode(),
        ..Default::default()
    })
}

fn copy_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::RenderPipeline {
    let vs = glsl_module(
        device,
        "glsl",
        FULLSCREEN_VERTEX,
        wgpu::naga::ShaderStage::Vertex,
    );
    let fs = glsl_module(
        device,
        "glsl",
        PASSTHROUGH_FRAGMENT,
        wgpu::naga::ShaderStage::Fragment,
    );
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &vs,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

struct OutputTargets {
    _textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    bgs: [wgpu::BindGroup; 2],
}

struct ProgramStages {
    vs: wgpu::ShaderModule,
    vs_skinned: Option<wgpu::ShaderModule>,
    fs: wgpu::ShaderModule,
    mask_fs: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
}

struct ShaderProgram {
    stages: ProgramStages,
    pipelines: Vec<wgpu::RenderPipeline>,
    blended: Vec<wgpu::RenderPipeline>,
    mask: Vec<wgpu::RenderPipeline>,
    cover: Vec<wgpu::RenderPipeline>,
    skinned: Option<SkinnedPipelines>,
    has_params: bool,
}

struct SkinnedPipelines {
    pipelines: Vec<wgpu::RenderPipeline>,
    blended: Vec<wgpu::RenderPipeline>,
    mask: Vec<wgpu::RenderPipeline>,
    cover: Vec<wgpu::RenderPipeline>,
}

const MASK_FRAGMENT_WGSL: &str = r#"
@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 1.0, 0.0, 1.0);
}
"#;

const FACE_MODES: usize = 3;
const DEPTH_LAYERS: usize = 5;
const OVERLAY_LAYER: usize = 4;
const DEPTH_BIAS_CONSTANT: i32 = 64;
pub const DEPTH_BIAS_SLOPE: f32 = 8.0;
pub const DEPTH_BIAS_REFERENCE_HEIGHT: f32 = 1440.0;

pub fn depth_bias_slope(rows: u32) -> f32 {
    DEPTH_BIAS_SLOPE * rows.max(1) as f32 / DEPTH_BIAS_REFERENCE_HEIGHT
}

impl ShaderProgram {
    fn pipeline(
        &self,
        layer: usize,
        face: usize,
        depth_write: bool,
        blend: usize,
        skinned: bool,
    ) -> &wgpu::RenderPipeline {
        let (pipelines, blended) = match (&self.skinned, skinned) {
            (Some(s), true) => (&s.pipelines, &s.blended),
            _ => (&self.pipelines, &self.blended),
        };
        if let Some(mode) = blend.checked_sub(1) {
            return &blended[(mode * DEPTH_LAYERS + layer) * FACE_MODES + face];
        }
        let write = depth_write as usize;
        &pipelines[(write * DEPTH_LAYERS + layer) * FACE_MODES + face]
    }

    fn mask(&self, layer: usize, skinned: bool) -> &wgpu::RenderPipeline {
        match (&self.skinned, skinned) {
            (Some(s), true) => &s.mask[layer],
            _ => &self.mask[layer],
        }
    }

    fn cover(&self, layer: usize, skinned: bool) -> &wgpu::RenderPipeline {
        match (&self.skinned, skinned) {
            (Some(s), true) => &s.cover[layer],
            _ => &self.cover[layer],
        }
    }
}

fn depth_bias(layer: usize, rows: u32) -> wgpu::DepthBiasState {
    if layer == OVERLAY_LAYER {
        return wgpu::DepthBiasState::default();
    }
    let sign = layer as i32 - 1;
    wgpu::DepthBiasState {
        constant: -sign * DEPTH_BIAS_CONSTANT,
        slope_scale: -(sign as f32) * depth_bias_slope(rows),
        clamp: 0.0,
    }
}

fn mask_depth_bias(layer: usize, rows: u32) -> wgpu::DepthBiasState {
    let own = depth_bias(layer, rows);
    wgpu::DepthBiasState {
        constant: own.constant - DEPTH_BIAS_CONSTANT / 2,
        slope_scale: own.slope_scale - depth_bias_slope(rows) / 2.0,
        clamp: 0.0,
    }
}

struct PostProgram {
    pipeline: wgpu::RenderPipeline,
    has_params: bool,
}

const SKIN_ATTRS: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![14 => Uint16x4, 15 => Float32x4];

const JOINT_BUFFER_BYTES: u64 = (view::JOINT_ROWS * 16) as u64;

const VIRTUAL_MESH: usize = 1 << 30;
const SKIN_PARAM_STRIDE: u64 = 256;
const MAX_SKIN_JOBS: usize = 64;

struct MeshBuf {
    vertices: wgpu::Buffer,
    skin: Option<wgpu::Buffer>,
    indices: wgpu::Buffer,
    count: u32,
    verts: usize,
}

fn mesh_buf(
    device: &wgpu::Device,
    verts: &[view::Vertex],
    indices: &[u32],
    skin: Option<&[view::SkinVertex]>,
    compute: bool,
) -> MeshBuf {
    let skin = skin.filter(|s| s.len() == verts.len() && !s.is_empty());
    let storage = if skin.is_some() && compute {
        wgpu::BufferUsages::STORAGE
    } else {
        wgpu::BufferUsages::empty()
    };
    MeshBuf {
        skin: skin.map(|s| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh-skin"),
                contents: bytemuck::cast_slice(s),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | storage,
            })
        }),
        vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh-verts"),
            contents: bytemuck::cast_slice(verts),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | storage,
        }),
        indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh-indices"),
            contents: bytemuck::cast_slice(indices),
            usage: wgpu::BufferUsages::INDEX,
        }),
        count: indices.len() as u32,
        verts: verts.len(),
    }
}

struct SkinOut {
    source: usize,
    verts: usize,
    buffer: wgpu::Buffer,
}

struct SkinCompute {
    pipeline: wgpu::ComputePipeline,
    bgl: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    outs: Vec<SkinOut>,
}

fn skin_compute(device: &wgpu::Device) -> Option<SkinCompute> {
    let limits = device.limits();
    if limits.max_storage_buffers_per_shader_stage < 3
        || limits.max_compute_invocations_per_workgroup < 64
    {
        return None;
    }
    let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let uniform = |binding: u32, dynamic: bool| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    };
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("skin-compute-bgl"),
        entries: &[
            storage(0, true),
            storage(1, true),
            storage(2, false),
            uniform(3, false),
            uniform(4, true),
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("skin-compute-layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("skin-compute"),
        source: wgpu::ShaderSource::Wgsl(SKIN_COMPUTE_WGSL.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("skin-compute"),
        layout: Some(&layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let params = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("skin-params"),
        size: SKIN_PARAM_STRIDE * MAX_SKIN_JOBS as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    Some(SkinCompute {
        pipeline,
        bgl,
        params,
        outs: Vec::new(),
    })
}

struct SkinJob {
    out: usize,
}

fn make_depth(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth"),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn pad_uniform_blocks(module: &mut wgpu::naga::Module) {
    use wgpu::naga::{AddressSpace, Type, TypeInner};
    let uniforms: Vec<_> = module
        .global_variables
        .iter()
        .filter(|(_, var)| var.space == AddressSpace::Uniform)
        .map(|(handle, var)| (handle, var.ty))
        .collect();
    for (handle, ty) in uniforms {
        let original = module.types[ty].clone();
        let TypeInner::Struct { members, span } = original.inner else {
            continue;
        };
        if span % 16 == 0 {
            continue;
        }
        let padded = module.types.insert(
            Type {
                name: original.name,
                inner: TypeInner::Struct {
                    members,
                    span: span.next_multiple_of(16),
                },
            },
            module.types.get_span(ty),
        );
        module.global_variables[handle].ty = padded;
    }
}

fn glsl_module(
    device: &wgpu::Device,
    label: &str,
    src: &str,
    stage: wgpu::naga::ShaderStage,
) -> wgpu::ShaderModule {
    let define = match stage {
        wgpu::naga::ShaderStage::Vertex => "VERTEX",
        _ => "FRAGMENT",
    };
    let mut options = wgpu::naga::front::glsl::Options::from(stage);
    options.defines.insert(define.to_string(), "1".to_string());
    let source = match wgpu::naga::front::glsl::Frontend::default().parse(&options, src) {
        Ok(mut module) => {
            pad_uniform_blocks(&mut module);
            wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module))
        }
        Err(_) => wgpu::ShaderSource::Glsl {
            shader: src.into(),
            stage,
            defines: &[(define, "1")],
        },
    };
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source,
    })
}

const DEPTH_TARGET: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const EXAMINE_FRAGMENT: &str = r#"
#version 450
layout(set = 0, binding = 0) uniform texture2D scene_tex;
layout(set = 0, binding = 1) uniform sampler scene_samp;
layout(set = 0, binding = 2) uniform Globals { vec4 p0; vec4 p1; } g;
layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 frag_out;
void main() {
    vec4 c = texture(sampler2D(scene_tex, scene_samp), v_uv);
    float intro = g.p0.x;
    float dim = 0.62;
    frag_out = vec4(c.rgb * c.a, max(c.a, dim)) * intro;
}
"#;

const MULTISAMPLED: [wgpu::TextureFormat; 4] = [
    HDR_FORMAT,
    DEPTH_TARGET,
    MASK_FORMAT,
    wgpu::TextureFormat::Depth32Float,
];

#[derive(Default)]
struct MsTargets {
    color: Option<wgpu::TextureView>,
    depth_target: Option<wgpu::TextureView>,
    depth: Option<wgpu::TextureView>,
    mask: Option<wgpu::TextureView>,
    textures: Vec<wgpu::Texture>,
}

fn make_msaa(device: &wgpu::Device, size: (u32, u32), samples: u32) -> MsTargets {
    if samples <= 1 {
        return MsTargets::default();
    }
    let mut textures = Vec::new();
    let mut mk = |format: wgpu::TextureFormat| {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("msaa"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        textures.push(tex);
        view
    };
    let color = Some(mk(HDR_FORMAT));
    let depth_target = Some(mk(DEPTH_TARGET));
    let depth = Some(mk(wgpu::TextureFormat::Depth32Float));
    let mask = Some(mk(MASK_FORMAT));
    MsTargets {
        color,
        depth_target,
        depth,
        mask,
        textures,
    }
}

pub(super) fn make_offscreen(
    device: &wgpu::Device,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen"),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn make_layered(
    device: &wgpu::Device,
    size: (u32, u32),
    count: u32,
) -> (wgpu::Texture, wgpu::TextureView, Vec<wgpu::TextureView>) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mirror-layers"),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: count.max(1),
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let all = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let layers = (0..count.max(1))
        .map(|i| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (tex, all, layers)
}

fn make_mask(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("outline-mask"),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: MASK_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn texture_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
    detail: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("texture-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(detail),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn make_outline_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    mask_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("outline-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(mask_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

struct ShadowMap {
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    _textures: [wgpu::Texture; 2],
}

fn shadow_side(device: &wgpu::Device, wanted: u32) -> u32 {
    wanted.clamp(1, device.limits().max_texture_dimension_2d)
}

fn make_shadow_map(device: &wgpu::Device, side: u32) -> ShadowMap {
    let make = |label, format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
            view_formats: &[],
        })
    };
    let color = make(
        "shadow-color",
        SHADOW_FORMAT,
        wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let depth = make(
        "shadow-depth",
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::empty(),
    );
    ShadowMap {
        color_view: color.create_view(&wgpu::TextureViewDescriptor::default()),
        depth_view: depth.create_view(&wgpu::TextureViewDescriptor::default()),
        _textures: [color, depth],
    }
}

struct MirrorTargets {
    size: (u32, u32),
    _color: wgpu::Texture,
    color: wgpu::TextureView,
    layers: Vec<wgpu::TextureView>,
    _depth_target: wgpu::Texture,
    depth_target: wgpu::TextureView,
    depth: wgpu::TextureView,
    ms: MsTargets,
}

fn make_mirror_targets(device: &wgpu::Device, scene: (u32, u32), samples: u32) -> MirrorTargets {
    let size = ((scene.0 / 2).max(1), (scene.1 / 2).max(1));
    let (color_tex, color, layers) = make_layered(device, size, super::mirror::MAX_MIRRORS as u32);
    let (depth_tex, depth_target) = make_offscreen(device, size, DEPTH_TARGET);
    MirrorTargets {
        size,
        _color: color_tex,
        color,
        layers,
        _depth_target: depth_tex,
        depth_target,
        depth: make_depth(device, size),
        ms: make_msaa(device, size, samples),
    }
}

struct CameraBindings<'a> {
    camera: &'a wgpu::Buffer,
    light: &'a wgpu::Buffer,
    shadow: &'a wgpu::Buffer,
    shadow_view: &'a wgpu::TextureView,
    shadow_sampler: &'a wgpu::Sampler,
    cells: &'a wgpu::Buffer,
    joints: &'a wgpu::Buffer,
    mirror: &'a wgpu::TextureView,
    mirror_sampler: &'a wgpu::Sampler,
}

fn make_camera_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    b: &CameraBindings,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("camera-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: b.camera.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: b.light.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: b.shadow.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(b.shadow_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(b.shadow_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: b.cells.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(b.mirror),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::Sampler(b.mirror_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: b.joints.as_entire_binding(),
            },
        ],
    })
}

pub struct Gfx {
    capture: Option<CaptureRequest>,
    shadow_size: u32,
    instance_arena: Option<wgpu::Buffer>,
    instance_cursor: u64,
    param_pool: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    param_cursor: usize,
    gpu: GpuContext,

    _sprite_textures: Vec<wgpu::Texture>,
    ui_renderer: UiRenderer,
    _atlas: wgpu::Texture,
    _atlas_view: wgpu::TextureView,
    _sampler: wgpu::Sampler,

    programs: Vec<ShaderProgram>,
    camera_bgl: wgpu::BindGroupLayout,
    material_bgl: wgpu::BindGroupLayout,
    default_material_bg: wgpu::BindGroup,
    texture_bgl: wgpu::BindGroupLayout,
    mesh_textures: Vec<wgpu::BindGroup>,
    mesh_texture_keys: Vec<TextureKey>,
    plain_texture: wgpu::BindGroup,
    model_views: Vec<wgpu::TextureView>,
    model_sampler: wgpu::Sampler,
    _model_textures: Vec<wgpu::Texture>,
    camera_buffer: wgpu::Buffer,
    light_buffer: wgpu::Buffer,
    cell_buffer: wgpu::Buffer,
    joint_buffer: wgpu::Buffer,
    cell_version: u64,
    camera_bind_group: wgpu::BindGroup,
    shadow_sampler: wgpu::Sampler,
    mirror_camera_buffers: Vec<wgpu::Buffer>,
    mirror_light_buffers: Vec<wgpu::Buffer>,
    mirror_sampler: wgpu::Sampler,
    _mirror_blank: wgpu::Texture,
    mirror_blank_view: wgpu::TextureView,
    mirror_targets: MirrorTargets,
    mirror_bind_groups: Vec<wgpu::BindGroup>,

    shadow_enabled: bool,
    shadow_buffer: wgpu::Buffer,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow_skinned: Option<wgpu::RenderPipeline>,
    skin: Option<SkinCompute>,
    skin_jobs: Vec<SkinJob>,
    skin_map: FastMap<(usize, u32), usize>,
    joint_shadow: Vec<[f32; 4]>,
    shadow_pass_bg: wgpu::BindGroup,
    shadow_map: ShadowMap,

    sample_counts: SampleCounts,
    samples: u32,
    built_for: (u32, u32),
    ms_color: Option<wgpu::TextureView>,
    ms_depth_target: Option<wgpu::TextureView>,
    ms_depth: Option<wgpu::TextureView>,
    ms_mask: Option<wgpu::TextureView>,
    _ms_textures: Vec<wgpu::Texture>,

    offscreen: [wgpu::Texture; 2],
    offscreen_views: [wgpu::TextureView; 2],
    offscreen_depth: wgpu::Texture,
    offscreen_depth_view: wgpu::TextureView,
    post_bgl: wgpu::BindGroupLayout,
    post_sampler: wgpu::Sampler,
    post_globals: wgpu::Buffer,
    post_bgs: [wgpu::BindGroup; 2],
    post_programs: Vec<PostProgram>,
    post_resolution: Vec<PostResolution>,
    bloom: Option<super::bloom::BloomChain>,
    render_resolution: RenderResolution,
    upscale_filter: UpscaleFilter,
    scene_size: (u32, u32),
    upscale_sampler: wgpu::Sampler,
    upscale_bgs: [wgpu::BindGroup; 2],
    upscale_pipeline: wgpu::RenderPipeline,
    out_globals: wgpu::Buffer,
    output: Option<OutputTargets>,
    passthrough_pipeline: wgpu::RenderPipeline,
    examine_pipeline: wgpu::RenderPipeline,

    meshes: Vec<MeshBuf>,
    depth_view: wgpu::TextureView,

    outline_mask_view: wgpu::TextureView,
    outline_pipeline: wgpu::RenderPipeline,
    outline_uniform: wgpu::Buffer,
    outline_sampler: wgpu::Sampler,
    outline_bgl: wgpu::BindGroupLayout,
    outline_bind_group: wgpu::BindGroup,

    transition_pipeline: wgpu::RenderPipeline,
    transition_uniform: wgpu::Buffer,
    transition_bind_group: wgpu::BindGroup,
    _mask: wgpu::Texture,
    _mask_view: wgpu::TextureView,
    _mask_sampler: wgpu::Sampler,

    last_stats: view::RenderStats,
    last_timing: RenderTiming,
    vram_bytes: u64,
}

pub use crate::render::core::GfxError;
pub use crate::render::core::GpuContext;
use crate::render::core::GpuLimits;

type ParamSets = Vec<[f32; MATERIAL_FLOATS]>;

fn group_items(
    items: &[view::RenderItem],
    meshes: usize,
    has_params: &[bool],
) -> (ParamSets, FastMap<DrawKey, Vec<Instance>>) {
    let nprog = has_params.len();
    let mut param_sets: ParamSets = Vec::new();
    let mut param_lookup: FastMap<[u32; MATERIAL_FLOATS], usize> = FastMap::default();
    let mut groups: FastMap<DrawKey, Vec<Instance>> = FastMap::default();
    for item in items {
        let mesh = item.mesh.index();
        if mesh >= meshes && mesh < VIRTUAL_MESH {
            continue;
        }
        let prog = (item.shader.0 as usize).min(nprog.saturating_sub(1));
        let param_id = if has_params.get(prog).copied().unwrap_or(false) {
            let key: [u32; MATERIAL_FLOATS] = std::array::from_fn(|i| item.params[i].to_bits());
            *param_lookup.entry(key).or_insert_with(|| {
                param_sets.push(item.params);
                param_sets.len()
            })
        } else {
            0
        };
        groups
            .entry((
                item.blend.index(),
                prog,
                mesh,
                item.faces.index(),
                item.layer.index(),
                param_id,
                item.cast_shadows as usize,
                item.outline_occlude as usize,
                item.visible,
            ))
            .or_default()
            .push(Instance {
                model: item.model.to_cols_array_2d(),
                color: item.color.to_array(),
                shader: item.shader.0,
                mr: [item.metallic, item.roughness],
                uvt: [
                    item.uv_scale[0],
                    item.uv_scale[1],
                    item.uv_offset[0],
                    item.uv_offset[1],
                ],
                emissive: item.emissive,
                cell: item.cell,
            });
    }
    (param_sets, groups)
}

pub struct ShadowVolume {
    view: glam::Mat4,
    center: Vec3,
}

impl ShadowVolume {
    pub fn new(lighting: &view::Lighting, cam: &CameraView) -> Self {
        let dir = lighting.sun_dir.normalize_or_zero();
        let center = lighting.shadow_focus.unwrap_or_else(|| looked_at(cam));
        let view = glam::camera::rh::view::look_at_mat4(dir * SHADOW_EYE, Vec3::ZERO, sun_up(dir));
        ShadowVolume { view, center }
    }

    pub fn holds(&self, center: Vec3, radius: f32) -> bool {
        let p = self.view.transform_point3(center - self.center);
        let reach = SHADOW_RANGE + SHADOW_SLACK + radius;
        p.x.abs() <= reach
            && p.y.abs() <= reach
            && -p.z >= SHADOW_NEAR - radius
            && -p.z <= SHADOW_FAR + radius
    }
}

fn sun_up(dir: Vec3) -> Vec3 {
    if dir.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y }
}

fn looked_at(cam: &CameraView) -> Vec3 {
    let eye = cam.world.w_axis.truncate();
    let forward = -cam.world.z_axis.truncate().normalize_or_zero();
    let along = if forward.y < -0.01 {
        (-eye.y / forward.y).clamp(0.0, SHADOW_FOCUS_MAX)
    } else {
        SHADOW_FOCUS_DEFAULT
    };
    eye + forward * along
}

impl Gfx {
    pub async fn new(
        window: Arc<Window>,
        registry: &view::MeshRegistry,
        shaders: &ShaderRegistry,
        sprites: &crate::sprites::Sprites,
        mask: &super::TransitionMask,
        shadow_size: u32,
        samples: u32,
    ) -> Result<Gfx, GfxError> {
        let gpu = Self::context(window).await?;
        Ok(Self::with_context(
            gpu,
            registry,
            shaders,
            sprites,
            mask,
            shadow_size,
            samples,
        ))
    }

    pub async fn context(window: Arc<Window>) -> Result<GpuContext, GfxError> {
        let limits = if cfg!(target_arch = "wasm32") {
            GpuLimits::WebGl2
        } else {
            GpuLimits::Default
        };
        GpuContext::new(window, limits).await
    }

    pub fn with_context(
        gpu: GpuContext,
        registry: &view::MeshRegistry,
        shaders: &ShaderRegistry,
        sprites: &crate::sprites::Sprites,
        transition_mask: &super::TransitionMask,
        shadow_size: u32,
        samples: u32,
    ) -> Gfx {
        let sample_counts = SampleCounts(gpu.sample_counts(&MULTISAMPLED));
        let samples = sample_counts.fit(samples);
        let shadow_enabled = shadow_size > 0;
        let shadow_size = shadow_side(&gpu.device, shadow_size);
        let (device, queue, config) = (&gpu.device, &gpu.queue, &gpu.config);

        let atlas = gpu.create_ui_atlas();
        let atlas_view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let mut ui_renderer = UiRenderer::new(device, config.format, &atlas_view, &sampler);
        let mut sprite_textures = Vec::new();
        for img in sprites.images() {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sprite-texture"),
                size: wgpu::Extent3d {
                    width: img.width,
                    height: img.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &img.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(img.width * 4),
                    rows_per_image: Some(img.height),
                },
                wgpu::Extent3d {
                    width: img.width,
                    height: img.height,
                    depth_or_array_layers: 1,
                },
            );
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            ui_renderer.add_sprite(device, &view);
            sprite_textures.push(tex);
        }

        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let light_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light"),
            size: std::mem::size_of::<LightUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let joint_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("joint-palette"),
            size: JOINT_BUFFER_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cell_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cell-params"),
            size: CELL_BUFFER_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow-vp"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_map = make_shadow_map(device, shadow_size);
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let mirror_camera_buffers: Vec<_> = (0..super::mirror::MAX_MIRRORS)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("mirror-camera"),
                    size: 64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let mirror_light_buffers: Vec<_> = (0..super::mirror::MAX_MIRRORS)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("mirror-light"),
                    size: std::mem::size_of::<LightUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let mirror_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mirror-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let (mirror_blank, mirror_blank_view, _) = make_layered(device, (1, 1), 1);
        let mirror_targets =
            make_mirror_targets(device, (config.width.max(1), config.height.max(1)), samples);
        let camera_bind_group = make_camera_bind_group(
            device,
            &camera_bgl,
            &CameraBindings {
                camera: &camera_buffer,
                light: &light_buffer,
                shadow: &shadow_buffer,
                shadow_view: &shadow_map.color_view,
                shadow_sampler: &shadow_sampler,
                cells: &cell_buffer,
                joints: &joint_buffer,
                mirror: &mirror_targets.color,
                mirror_sampler: &mirror_sampler,
            },
        );
        let mirror_bind_groups = mirror_camera_buffers
            .iter()
            .zip(&mirror_light_buffers)
            .map(|(camera, light)| {
                make_camera_bind_group(
                    device,
                    &camera_bgl,
                    &CameraBindings {
                        camera,
                        light,
                        shadow: &shadow_buffer,
                        shadow_view: &shadow_map.color_view,
                        shadow_sampler: &shadow_sampler,
                        cells: &cell_buffer,
                        joints: &joint_buffer,
                        mirror: &mirror_blank_view,
                        mirror_sampler: &mirror_sampler,
                    },
                )
            })
            .collect();
        let shadow_pass_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow-pass-bgl"),
            entries: &[0, 1].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }),
        });
        let shadow_pass_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow-pass-bg"),
            layout: &shadow_pass_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: shadow_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: joint_buffer.as_entire_binding(),
                },
            ],
        });

        let material_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let default_material_buffer =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("default-material"),
                contents: bytemuck::cast_slice(&[0.0f32; MATERIAL_FLOATS]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let default_material_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("default-material-bg"),
            layout: &material_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: default_material_buffer.as_entire_binding(),
            }],
        });

        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let model_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("model-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let upload_texture = |img: &Texture2D| upload_model_texture(device, queue, img);
        let white = Texture2D {
            width: 1,
            height: 1,
            rgba: vec![255, 255, 255, 255],
        };
        let mut model_textures: Vec<wgpu::Texture> = Vec::new();
        let mut model_views: Vec<wgpu::TextureView> = Vec::new();
        model_textures.push(upload_texture(&white));
        for img in registry.images() {
            model_textures.push(upload_texture(img));
        }
        for tex in &model_textures {
            model_views.push(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        }
        let make_texture_bg = |view: &wgpu::TextureView, detail: &wgpu::TextureView| {
            texture_bind_group(device, &texture_bgl, &model_sampler, view, detail)
        };
        let plain_texture = make_texture_bg(&model_views[0], &model_views[0]);
        let pick = |slot: Option<&Option<usize>>| match slot.copied().flatten() {
            Some(i) => &model_views[i + 1],
            None => &model_views[0],
        };
        let mesh_textures: Vec<wgpu::BindGroup> = (0..registry.mesh_textures().len())
            .map(|i| {
                make_texture_bg(
                    pick(registry.mesh_textures().get(i)),
                    pick(registry.mesh_details().get(i)),
                )
            })
            .collect();
        let mesh_texture_keys: Vec<TextureKey> = (0..registry.mesh_textures().len())
            .map(|i| {
                texture_key(
                    registry.mesh_textures().get(i).copied().flatten(),
                    registry.mesh_details().get(i).copied().flatten(),
                    model_views.len(),
                )
            })
            .collect();

        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let post_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let post_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post-globals"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_size = (config.width.max(1), config.height.max(1));
        let (offscreen_a, offscreen_a_view) = make_offscreen(device, scene_size, HDR_FORMAT);
        let (offscreen_b, offscreen_b_view) = make_offscreen(device, scene_size, HDR_FORMAT);
        let (offscreen_depth, offscreen_depth_view) =
            make_offscreen(device, scene_size, DEPTH_TARGET);
        let ms = make_msaa(device, scene_size, samples);
        let post_bgs = [&offscreen_a_view, &offscreen_b_view].map(|src| {
            make_post_bind_group(
                device,
                &post_bgl,
                &post_sampler,
                &post_globals,
                src,
                &offscreen_depth_view,
            )
        });

        let passthrough_pipeline = copy_pipeline(device, &post_bgl, config.format, "passthrough");
        let upscale_pipeline = copy_pipeline(device, &post_bgl, HDR_FORMAT, "upscale");
        let upscale_filter = UpscaleFilter::default();
        let upscale_sampler = make_upscale_sampler(device, upscale_filter);
        let upscale_bgs = [&offscreen_a_view, &offscreen_b_view].map(|src| {
            make_post_bind_group(
                device,
                &post_bgl,
                &upscale_sampler,
                &post_globals,
                src,
                &offscreen_depth_view,
            )
        });
        let out_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post-out-globals"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let post_programs: Vec<PostProgram> = Vec::new();

        let examine_pipeline = {
            let vs = glsl_module(
                device,
                "glsl",
                FULLSCREEN_VERTEX,
                wgpu::naga::ShaderStage::Vertex,
            );
            let fs = glsl_module(
                device,
                "glsl",
                EXAMINE_FRAGMENT,
                wgpu::naga::ShaderStage::Fragment,
            );
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("examine-layout"),
                bind_group_layouts: &[Some(&post_bgl)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("examine-pipeline"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &vs,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &fs,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: config.format,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let mesh_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 8 => Float32x4, 9 => Float32x2];
        let inst_attrs = wgpu::vertex_attr_array![
            2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Uint32
        ];
        let programs: Vec<ShaderProgram> = Vec::new();

        let skin = skin_compute(device);
        let make_shadow = |source: &str, skinned: bool| {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("shadow-shader"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shadow-layout"),
                bind_group_layouts: &[Some(&shadow_pass_bgl)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadow-pipeline"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[
                        wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<view::Vertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &mesh_attrs,
                        },
                        wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<Instance>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &inst_attrs,
                        },
                        wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<view::SkinVertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &SKIN_ATTRS,
                        },
                    ][..if skinned { 3 } else { 2 }],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SHADOW_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let shadow_pipeline = make_shadow(SHADOW_WGSL, false);
        let shadow_skinned = skin
            .is_none()
            .then(|| make_shadow(SHADOW_SKINNED_WGSL, true));

        let compute = skin.is_some();
        let meshes: Vec<MeshBuf> = registry
            .data()
            .iter()
            .enumerate()
            .map(|(i, (verts, indices))| {
                mesh_buf(device, verts, indices, registry.skin_data(i), compute)
            })
            .collect();

        let vram_bytes: u64 = registry
            .data()
            .iter()
            .map(|(v, i)| (v.len() * std::mem::size_of::<view::Vertex>() + i.len() * 4) as u64)
            .sum::<u64>()
            + registry
                .images()
                .iter()
                .map(|t| t.rgba.len() as u64)
                .sum::<u64>();

        let depth_view = make_depth(device, scene_size);

        let outline_mask_view = make_mask(device, scene_size);
        let outline_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("outline-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let outline_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("outline-uniform"),
            size: OUTLINE_UNIFORM_FLOATS as u64 * 4,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let outline_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("outline-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let outline_bind_group = make_outline_bind_group(
            device,
            &outline_bgl,
            &outline_uniform,
            &outline_mask_view,
            &outline_sampler,
        );
        let outline_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("outline-shader"),
            source: wgpu::ShaderSource::Wgsl(OUTLINE_WGSL.into()),
        });
        let outline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("outline-layout"),
            bind_group_layouts: &[Some(&outline_bgl)],
            immediate_size: 0,
        });
        let outline_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("outline-pipeline"),
            layout: Some(&outline_layout),
            vertex: wgpu::VertexState {
                module: &outline_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &outline_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let mask = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transition-mask"),
            size: wgpu::Extent3d {
                width: transition_mask.texture.width,
                height: transition_mask.texture.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &mask,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &transition_mask.texture.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(transition_mask.texture.width * 4),
                rows_per_image: Some(transition_mask.texture.height),
            },
            wgpu::Extent3d {
                width: transition_mask.texture.width,
                height: transition_mask.texture.height,
                depth_or_array_layers: 1,
            },
        );
        let mask_view = mask.create_view(&wgpu::TextureViewDescriptor::default());
        let mask_filter = if transition_mask.nearest {
            wgpu::FilterMode::Nearest
        } else {
            wgpu::FilterMode::Linear
        };
        let mask_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("transition-sampler"),
            mag_filter: mask_filter,
            min_filter: mask_filter,
            ..Default::default()
        });

        let transition_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("transition-uniform"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let transition_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transition-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let transition_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("transition-bg"),
            layout: &transition_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: transition_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&mask_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&mask_sampler),
                },
            ],
        });

        let transition_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("transition-shader"),
            source: wgpu::ShaderSource::Wgsl(TRANSITION_WGSL.into()),
        });
        let transition_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("transition-layout"),
            bind_group_layouts: &[Some(&transition_bgl)],
            immediate_size: 0,
        });
        let transition_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("transition-pipeline"),
            layout: Some(&transition_layout),
            vertex: wgpu::VertexState {
                module: &transition_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &transition_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let mut gfx = Gfx {
            capture: None,
            gpu,
            _sprite_textures: sprite_textures,
            ui_renderer,
            _atlas: atlas,
            _atlas_view: atlas_view,
            _sampler: sampler,
            programs,
            camera_bgl,
            material_bgl,
            default_material_bg,
            texture_bgl,
            mesh_textures,
            mesh_texture_keys,
            plain_texture,
            _model_textures: model_textures,
            model_views,
            model_sampler,
            camera_buffer,
            light_buffer,
            cell_buffer,
            joint_buffer,
            cell_version: 0,
            camera_bind_group,
            shadow_sampler,
            mirror_camera_buffers,
            mirror_light_buffers,
            mirror_sampler,
            _mirror_blank: mirror_blank,
            mirror_blank_view,
            mirror_targets,
            mirror_bind_groups,
            shadow_enabled,
            shadow_buffer,
            shadow_pipeline,
            shadow_skinned,
            skin,
            skin_jobs: Vec::new(),
            skin_map: FastMap::default(),
            joint_shadow: Vec::new(),
            shadow_pass_bg,
            shadow_map,
            samples,
            built_for: (scene_size.1, samples),
            ms_color: ms.color,
            ms_depth_target: ms.depth_target,
            ms_depth: ms.depth,
            ms_mask: ms.mask,
            _ms_textures: ms.textures,
            offscreen: [offscreen_a, offscreen_b],
            offscreen_views: [offscreen_a_view, offscreen_b_view],
            offscreen_depth,
            offscreen_depth_view,
            post_bgl,
            post_sampler,
            post_globals,
            post_bgs,
            post_programs,
            post_resolution: Vec::new(),
            bloom: None,
            render_resolution: RenderResolution::Native,
            upscale_filter,
            scene_size,
            upscale_sampler,
            upscale_bgs,
            upscale_pipeline,
            out_globals,
            output: None,
            passthrough_pipeline,
            examine_pipeline,
            meshes,
            depth_view,
            outline_mask_view,
            outline_pipeline,
            outline_uniform,
            outline_sampler,
            outline_bgl,
            outline_bind_group,
            transition_pipeline,
            transition_uniform,
            transition_bind_group,
            _mask: mask,
            _mask_view: mask_view,
            _mask_sampler: mask_sampler,
            sample_counts,
            shadow_size,
            instance_arena: None,
            instance_cursor: 0,
            param_pool: Vec::new(),
            param_cursor: 0,
            last_stats: view::RenderStats::default(),
            last_timing: RenderTiming::default(),
            vram_bytes,
        };
        gfx.ensure_programs(shaders);
        gfx
    }

    fn build_program(
        &self,
        vertex_src: &str,
        fragment_src: &str,
        has_params: bool,
    ) -> ShaderProgram {
        let glsl = |src: &str, stage: wgpu::naga::ShaderStage| {
            glsl_module(&self.gpu.device, "scene-shader", src, stage)
        };
        let vs = glsl(vertex_src, wgpu::naga::ShaderStage::Vertex);
        let vs_skinned = self.skin.is_none().then(|| {
            glsl(
                &vertex_src.replacen("#version 450\n", "#version 450\n#define SKINNED 1\n", 1),
                wgpu::naga::ShaderStage::Vertex,
            )
        });
        let fs = glsl(fragment_src, wgpu::naga::ShaderStage::Fragment);

        let layouts: Vec<&wgpu::BindGroupLayout> =
            vec![&self.camera_bgl, &self.material_bgl, &self.texture_bgl];
        let layout_refs: Vec<Option<&wgpu::BindGroupLayout>> =
            layouts.iter().map(|l| Some(*l)).collect();
        let layout = self
            .gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("scene-program-layout"),
                bind_group_layouts: &layout_refs,
                immediate_size: 0,
            });
        let mask_fs = self
            .gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("scene-mask-fs"),
                source: wgpu::ShaderSource::Wgsl(MASK_FRAGMENT_WGSL.into()),
            });
        let stages = ProgramStages {
            vs,
            vs_skinned,
            fs,
            mask_fs,
            layout,
        };
        self.build_pipelines(stages, has_params)
    }

    fn build_pipelines(&self, stages: ProgramStages, has_params: bool) -> ShaderProgram {
        let base = self.pipeline_set(&stages, &stages.vs, false);
        let skinned = stages
            .vs_skinned
            .as_ref()
            .map(|vs| self.pipeline_set(&stages, vs, true));
        ShaderProgram {
            pipelines: base.pipelines,
            blended: base.blended,
            mask: base.mask,
            cover: base.cover,
            skinned,
            stages,
            has_params,
        }
    }

    fn pipeline_set(
        &self,
        stages: &ProgramStages,
        vs: &wgpu::ShaderModule,
        skinned: bool,
    ) -> SkinnedPipelines {
        let ProgramStages {
            fs,
            mask_fs,
            layout,
            ..
        } = stages;
        let rows = self.bias_rows();
        let mesh_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 8 => Float32x4, 9 => Float32x2];
        let inst_attrs = wgpu::vertex_attr_array![
            2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Uint32, 10 => Float32x2, 11 => Float32x4, 12 => Float32x3, 13 => Uint32
        ];
        let mut buffers = vec![
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<view::Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &mesh_attrs,
            },
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &inst_attrs,
            },
        ];
        if skinned {
            buffers.push(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<view::SkinVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &SKIN_ATTRS,
            });
        }
        let make = |cull: Option<wgpu::Face>, depth_write: bool, layer: usize, blend: Blend| {
            let add = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: match blend {
                    Blend::Alpha => wgpu::BlendFactor::OneMinusSrcAlpha,
                    _ => wgpu::BlendFactor::One,
                },
                operation: wgpu::BlendOperation::Add,
            };
            let keep = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            let sheer = blend != Blend::Opaque;
            let color_blend = if sheer {
                Some(wgpu::BlendState {
                    color: add,
                    alpha: keep,
                })
            } else {
                None
            };
            let overlay = layer == OVERLAY_LAYER;
            self.gpu
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("scene-pipeline"),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: vs,
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        buffers: &buffers,
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode: cull,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(depth_write && !sheer && !overlay),
                        depth_compare: Some(if overlay {
                            wgpu::CompareFunction::Always
                        } else {
                            wgpu::CompareFunction::Less
                        }),
                        stencil: wgpu::StencilState::default(),
                        bias: depth_bias(layer, rows),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: self.samples,
                        ..Default::default()
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: fs,
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        targets: &[
                            Some(wgpu::ColorTargetState {
                                format: HDR_FORMAT,
                                blend: color_blend,
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                            Some(wgpu::ColorTargetState {
                                format: DEPTH_TARGET,
                                blend: color_blend,
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                        ],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        };

        let culls = [Some(wgpu::Face::Back), Some(wgpu::Face::Front), None];
        let mut pipelines = Vec::with_capacity(2 * DEPTH_LAYERS * FACE_MODES);
        for depth_write in [false, true] {
            for layer in 0..DEPTH_LAYERS {
                for cull in culls {
                    pipelines.push(make(cull, depth_write, layer, Blend::Opaque));
                }
            }
        }
        let mut blended = Vec::with_capacity(2 * DEPTH_LAYERS * FACE_MODES);
        for blend in [Blend::Additive, Blend::Alpha] {
            for layer in 0..DEPTH_LAYERS {
                for cull in culls {
                    blended.push(make(cull, false, layer, blend));
                }
            }
        }
        let mask_set = |write: wgpu::ColorWrites,
                        blend: Option<wgpu::BlendState>|
         -> Vec<wgpu::RenderPipeline> {
            (0..DEPTH_LAYERS)
                .map(|layer| {
                    self.gpu
                        .device
                        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                            label: Some("scene-mask-pipeline"),
                            layout: Some(layout),
                            vertex: wgpu::VertexState {
                                module: vs,
                                entry_point: Some("main"),
                                compilation_options: Default::default(),
                                buffers: &buffers,
                            },
                            primitive: wgpu::PrimitiveState::default(),
                            depth_stencil: Some(wgpu::DepthStencilState {
                                format: wgpu::TextureFormat::Depth32Float,
                                depth_write_enabled: Some(false),
                                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                                stencil: wgpu::StencilState::default(),
                                bias: mask_depth_bias(layer, rows),
                            }),
                            multisample: wgpu::MultisampleState {
                                count: self.samples,
                                ..Default::default()
                            },
                            fragment: Some(wgpu::FragmentState {
                                module: mask_fs,
                                entry_point: Some("fs"),
                                compilation_options: Default::default(),
                                targets: &[Some(wgpu::ColorTargetState {
                                    format: MASK_FORMAT,
                                    blend,
                                    write_mask: write,
                                })],
                            }),
                            multiview_mask: None,
                            cache: None,
                        })
                })
                .collect()
        };
        let constant = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        };
        let mask = mask_set(
            wgpu::ColorWrites::RED,
            Some(wgpu::BlendState {
                color: constant,
                alpha: constant,
            }),
        );
        let cover = mask_set(wgpu::ColorWrites::GREEN, None);
        SkinnedPipelines {
            pipelines,
            blended,
            mask,
            cover,
        }
    }

    fn texture_group(
        &self,
        view: &wgpu::TextureView,
        detail: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        texture_bind_group(
            &self.gpu.device,
            &self.texture_bgl,
            &self.model_sampler,
            view,
            detail,
        )
    }

    fn sync_textures(&mut self, registry: &view::MeshRegistry) {
        let images = registry.images();
        while self.model_views.len() < images.len() + 1 {
            let img = &images[self.model_views.len() - 1];
            let tex = upload_model_texture(&self.gpu.device, &self.gpu.queue, img);
            self.model_views
                .push(tex.create_view(&wgpu::TextureViewDescriptor::default()));
            self._model_textures.push(tex);
        }
    }

    pub fn sync_meshes(&mut self, registry: &mut view::MeshRegistry) {
        self.sync_textures(registry);
        let compute = self.skin.is_some();
        for i in registry.take_dirty() {
            let Some((verts, indices)) = registry.data().get(i) else {
                continue;
            };
            let device = &self.gpu.device;
            if i >= self.meshes.len() {
                while self.meshes.len() < i {
                    self.meshes.push(mesh_buf(device, &[], &[], None, false));
                }
                self.meshes.push(mesh_buf(
                    device,
                    verts,
                    indices,
                    registry.skin_data(i),
                    compute,
                ));
            } else if self.meshes[i].verts == verts.len() {
                self.gpu.queue.write_buffer(
                    &self.meshes[i].vertices,
                    0,
                    bytemuck::cast_slice(verts),
                );
                if let (Some(buf), Some(skin)) = (&self.meshes[i].skin, registry.skin_data(i))
                    && skin.len() == verts.len()
                {
                    self.gpu
                        .queue
                        .write_buffer(buf, 0, bytemuck::cast_slice(skin));
                }
            } else {
                self.meshes[i] = mesh_buf(device, verts, indices, registry.skin_data(i), compute);
            }
            while self.mesh_textures.len() < self.meshes.len() {
                self.mesh_textures.push(self.plain_texture.clone());
            }
            while self.mesh_texture_keys.len() < self.mesh_textures.len() {
                self.mesh_texture_keys.push((0, 0));
            }
            let base = registry.mesh_textures().get(i).copied().flatten();
            let detail = registry.mesh_details().get(i).copied().flatten();
            if base.is_some() || detail.is_some() {
                let view_of = |img: Option<usize>| {
                    img.and_then(|n| self.model_views.get(n + 1))
                        .unwrap_or(&self.model_views[0])
                };
                self.mesh_textures[i] = self.texture_group(view_of(base), view_of(detail));
                self.mesh_texture_keys[i] = texture_key(base, detail, self.model_views.len());
            }
        }
    }

    pub fn ensure_programs(&mut self, shaders: &ShaderRegistry) {
        while self.programs.len() < shaders.len() {
            let i = self.programs.len();
            let program = self.build_program(
                shaders.vertex_source(i),
                shaders.fragment_source(i),
                shaders.has_params(i),
            );
            self.programs.push(program);
        }
    }

    fn rebuild_pipelines(&mut self) {
        let programs = std::mem::take(&mut self.programs);
        self.programs = programs
            .into_iter()
            .map(|p| self.build_pipelines(p.stages, p.has_params))
            .collect();
    }

    pub fn reload_program(&mut self, i: usize, shaders: &ShaderRegistry) {
        if i < self.programs.len() {
            self.programs[i] = self.build_program(
                shaders.vertex_source(i),
                shaders.fragment_source(i),
                shaders.has_params(i),
            );
        }
    }

    fn build_post_program(&self, fragment_src: &str, has_params: bool) -> PostProgram {
        let vs = glsl_module(
            &self.gpu.device,
            "glsl",
            FULLSCREEN_VERTEX,
            wgpu::naga::ShaderStage::Vertex,
        );
        let fs = glsl_module(
            &self.gpu.device,
            "glsl",
            fragment_src,
            wgpu::naga::ShaderStage::Fragment,
        );
        let mut layouts: Vec<&wgpu::BindGroupLayout> = vec![&self.post_bgl];
        if has_params {
            layouts.push(&self.material_bgl);
        }
        let layout_refs: Vec<Option<&wgpu::BindGroupLayout>> =
            layouts.iter().map(|l| Some(*l)).collect();
        let layout = self
            .gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("post-layout"),
                bind_group_layouts: &layout_refs,
                immediate_size: 0,
            });
        let pipeline = self
            .gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("post-pipeline"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &vs,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &fs,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        PostProgram {
            pipeline,
            has_params,
        }
    }

    pub fn ensure_post_programs(&mut self, post: &PostRegistry) {
        while self.post_programs.len() < post.len() {
            let i = self.post_programs.len();
            let program = self.build_post_program(post.fragment_source(i), post.has_params(i));
            self.post_programs.push(program);
        }
        self.post_resolution.clear();
        self.post_resolution
            .extend((0..post.len()).map(|i| post.resolution(i as u32)));
    }

    pub fn reload_post_program(&mut self, i: usize, post: &PostRegistry) {
        if i < self.post_programs.len() {
            self.post_programs[i] =
                self.build_post_program(post.fragment_source(i), post.has_params(i));
        }
    }

    fn write_cell_params(&mut self, cells: &view::CellParams) {
        if cells.version() == self.cell_version {
            return;
        }
        self.cell_version = cells.version();
        let data = cells.data();
        if data.is_empty() {
            let zeros = vec![0u8; CELL_BUFFER_BYTES as usize];
            self.gpu.queue.write_buffer(&self.cell_buffer, 0, &zeros);
        } else {
            self.gpu
                .queue
                .write_buffer(&self.cell_buffer, 0, bytemuck::cast_slice(data));
        }
    }

    fn geometry(&self, mesh: usize) -> (&wgpu::Buffer, &MeshBuf) {
        match self.skin.as_ref().filter(|_| mesh >= VIRTUAL_MESH) {
            Some(skin) => {
                let out = &skin.outs[mesh - VIRTUAL_MESH];
                (&out.buffer, &self.meshes[out.source])
            }
            None => {
                let m = &self.meshes[mesh];
                (&m.vertices, m)
            }
        }
    }

    fn source_mesh(&self, mesh: usize) -> usize {
        match self.skin.as_ref().filter(|_| mesh >= VIRTUAL_MESH) {
            Some(skin) => skin.outs[mesh - VIRTUAL_MESH].source,
            None => mesh,
        }
    }

    fn vertex_skin(&self, mesh: usize) -> Option<&wgpu::Buffer> {
        if self.skin.is_some() || mesh >= VIRTUAL_MESH {
            return None;
        }
        self.meshes.get(mesh).and_then(|m| m.skin.as_ref())
    }

    fn remap_skinned<'a>(
        &self,
        items: &'a [view::RenderItem],
    ) -> std::borrow::Cow<'a, [view::RenderItem]> {
        if self.skin_map.is_empty() {
            return std::borrow::Cow::Borrowed(items);
        }
        std::borrow::Cow::Owned(
            items
                .iter()
                .map(|item| {
                    let key = (item.mesh.index(), item.cell >> 16);
                    match self.skin_map.get(&key) {
                        Some(&k) => view::RenderItem {
                            mesh: crate::render::d3::Mesh((VIRTUAL_MESH + k) as u32),
                            cell: item.cell & 0xFFFF,
                            ..*item
                        },
                        None => *item,
                    }
                })
                .collect(),
        )
    }

    fn upload_joints(&mut self, rows: &[[f32; 4]]) {
        let rows = &rows[..rows.len().min(view::JOINT_ROWS)];
        let shadow = &mut self.joint_shadow;
        if shadow.len() < rows.len() {
            shadow.resize(rows.len(), [f32::NAN; 4]);
        }
        let mut start = None;
        for i in 0..=rows.len() {
            let changed = i < rows.len() && rows[i] != shadow[i];
            match (changed, start) {
                (true, None) => start = Some(i),
                (false, Some(from)) => {
                    self.gpu.queue.write_buffer(
                        &self.joint_buffer,
                        (from * 16) as u64,
                        bytemuck::cast_slice(&rows[from..i]),
                    );
                    start = None;
                }
                _ => {}
            }
        }
        shadow[..rows.len()].copy_from_slice(rows);
    }

    fn plan_skinning(&mut self, scene: &Scene) {
        self.skin_map.clear();
        self.skin_jobs.clear();
        let Some(skin) = self.skin.as_mut() else {
            return;
        };
        let device = &self.gpu.device;
        let lists = std::iter::once(&scene.items)
            .chain(std::iter::once(&scene.outlines))
            .chain(scene.mirrors.iter().map(|m| &m.items));
        let mut params = Vec::new();
        for item in lists.flatten() {
            let tag = item.cell >> 16;
            let mesh = item.mesh.index();
            if tag == 0 || self.skin_map.contains_key(&(mesh, tag)) {
                continue;
            }
            let Some(source) = self.meshes.get(mesh).filter(|m| m.skin.is_some()) else {
                continue;
            };
            let k = self.skin_jobs.len();
            if k >= MAX_SKIN_JOBS {
                break;
            }
            let bytes = (source.verts * std::mem::size_of::<view::Vertex>()) as u64;
            let stale = skin
                .outs
                .get(k)
                .is_none_or(|o| o.source != mesh || o.verts != source.verts);
            if stale {
                let out = SkinOut {
                    source: mesh,
                    verts: source.verts,
                    buffer: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("skinned-verts"),
                        size: bytes.max(48),
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
                        mapped_at_creation: false,
                    }),
                };
                if k < skin.outs.len() {
                    skin.outs[k] = out;
                } else {
                    skin.outs.push(out);
                }
            }
            self.skin_map.insert((mesh, tag), k);
            self.skin_jobs.push(SkinJob { out: k });
            params.resize((k + 1) * SKIN_PARAM_STRIDE as usize / 4, 0u32);
            params[k * SKIN_PARAM_STRIDE as usize / 4] = tag - 1;
            params[k * SKIN_PARAM_STRIDE as usize / 4 + 1] = source.verts as u32;
        }
        if !params.is_empty() {
            self.gpu
                .queue
                .write_buffer(&skin.params, 0, bytemuck::cast_slice(&params));
        }
    }

    fn dispatch_skinning(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(skin) = self.skin.as_ref().filter(|_| !self.skin_jobs.is_empty()) else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("skinning"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&skin.pipeline);
        for job in &self.skin_jobs {
            let out = &skin.outs[job.out];
            let source = &self.meshes[out.source];
            let Some(weights) = &source.skin else {
                continue;
            };
            let bg = self
                .gpu
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("skinning-bg"),
                    layout: &skin.bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: source.vertices.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: weights.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: out.buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.joint_buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &skin.params,
                                offset: 0,
                                size: std::num::NonZeroU64::new(16),
                            }),
                        },
                    ],
                });
            pass.set_bind_group(0, &bg, &[job.out as u32 * SKIN_PARAM_STRIDE as u32]);
            pass.dispatch_workgroups((out.verts as u32).div_ceil(64), 1, 1);
        }
    }

    fn prepare_draws(
        &mut self,
        items: &[view::RenderItem],
    ) -> (Vec<wgpu::BindGroup>, Vec<SceneDraw>) {
        let has_params: Vec<bool> = self.programs.iter().map(|p| p.has_params).collect();
        let (param_sets, groups) = group_items(items, self.meshes.len(), &has_params);
        let param_bgs: Vec<wgpu::BindGroup> = param_sets
            .iter()
            .map(|set| self.pooled_params(bytemuck::cast_slice(set)))
            .collect();

        let keys = &self.mesh_texture_keys;
        let ordered = order_groups(groups, |mesh| {
            keys.get(self.source_mesh(mesh))
                .copied()
                .unwrap_or(NO_TEXTURE)
        });
        let (packed, ranges) = pack_instances(ordered.iter().map(|(_, insts)| insts.as_slice()));
        let (buffer, base) = self.upload_instances(&packed);
        let scene_draws: Vec<SceneDraw> = ordered
            .iter()
            .zip(ranges)
            .map(
                |(
                    &((blend, prog, mesh, face, layer, pid, cast, occlude, shown), _),
                    (offset, count),
                )| {
                    SceneDraw {
                        blend,
                        prog,
                        mesh,
                        face,
                        layer,
                        pid,
                        cast,
                        occlude,
                        shown,
                        tex: self
                            .mesh_texture_keys
                            .get(self.source_mesh(mesh))
                            .copied()
                            .unwrap_or(NO_TEXTURE),
                        buffer: buffer.clone(),
                        offset: base + offset,
                        count,
                    }
                },
            )
            .collect();
        (param_bgs, scene_draws)
    }

    fn write_camera_light(&self, scene: &Scene) {
        let aspect = self.gpu.config.width as f32 / self.gpu.config.height.max(1) as f32;
        let cam = &scene.camera;
        let proj = glam::camera::rh::proj::directx::perspective(cam.fov, aspect, cam.near, cam.far);
        let view = cam.world.inverse();
        let view_proj = (proj * view).to_cols_array();
        self.gpu
            .queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::cast_slice(&view_proj));

        let lt = &scene.lighting;
        let cam_pos = cam.world.w_axis.truncate();
        let sun = lt.sun_color.to_array();
        let amb = lt.ambient.to_array();
        let sky = lt.sky.to_array();
        let light = LightUniform {
            sun_dir: [lt.sun_dir.x, lt.sun_dir.y, lt.sun_dir.z, lt.shininess],
            sun_color: [sun[0], sun[1], sun[2], lt.sun_intensity],
            ambient: [amb[0], amb[1], amb[2], lt.specular],
            sky: [sky[0], sky[1], sky[2], lt.fresnel],
            cam_pos: [cam_pos.x, cam_pos.y, cam_pos.z, scene.time],
            screen: [self.scene_size.0 as f32, self.scene_size.1 as f32, 0.0, 0.0],
            mirrors: [[0.0; 4]; super::mirror::MAX_MIRRORS],
        };
        self.gpu
            .queue
            .write_buffer(&self.light_buffer, 0, bytemuck::bytes_of(&light));
    }

    fn render_examine(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene_draws: &[SceneDraw],
        param_bgs: &[wgpu::BindGroup],
    ) {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("examine-shadow-clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.shadow_map.color_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 1.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_map.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        let (color_view, color_resolve) = match &self.ms_color {
            Some(ms) => (ms, Some(&self.offscreen_views[0])),
            None => (&self.offscreen_views[0], None),
        };
        let (dtgt_view, dtgt_resolve) = match &self.ms_depth_target {
            Some(ms) => (ms, Some(&self.offscreen_depth_view)),
            None => (&self.offscreen_depth_view, None),
        };
        let scene_depth = self.ms_depth.as_ref().unwrap_or(&self.depth_view);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("examine-scene-pass"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    resolve_target: color_resolve,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                }),
                Some(wgpu::RenderPassColorAttachment {
                    view: dtgt_view,
                    resolve_target: dtgt_resolve,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: SKY_DEPTH as f64,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                }),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: scene_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.camera_bind_group, &[]);
        self.draw_scene(&mut pass, scene_draws, param_bgs);
    }

    fn draw_scene(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        scene_draws: &[SceneDraw],
        param_bgs: &[wgpu::BindGroup],
    ) {
        let mut pipeline = Bound::new();
        let mut material = Bound::new();
        let mut texture = Bound::new();
        let mut geometry = Bound::new();
        for draw in scene_draws {
            if !draw.shown {
                continue;
            }
            let program = &self.programs[draw.prog];
            let (vertices, mesh) = self.geometry(draw.mesh);
            let skin = self.vertex_skin(draw.mesh);
            let pipe = program.pipeline(
                draw.layer,
                draw.face,
                draw.occlude != 0,
                draw.blend,
                skin.is_some(),
            );
            if pipeline.change(pipe) {
                pass.set_pipeline(pipe);
            }
            let params = if program.has_params && draw.pid >= 1 {
                &param_bgs[draw.pid - 1]
            } else {
                &self.default_material_bg
            };
            if material.change(params) {
                pass.set_bind_group(1, params, &[]);
            }
            if let Some(tex_bg) = self.mesh_textures.get(self.source_mesh(draw.mesh))
                && texture.change(draw.tex)
            {
                pass.set_bind_group(2, tex_bg, &[]);
            }
            if geometry.change(draw.mesh) {
                pass.set_vertex_buffer(0, vertices.slice(..));
                if let Some(skin) = skin {
                    pass.set_vertex_buffer(2, skin.slice(..));
                }
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            }
            pass.set_vertex_buffer(1, instance_slice(&draw.buffer, draw.offset, draw.count));
            pass.draw_indexed(0..mesh.count, 0, 0..draw.count);
        }
    }

    fn shadow_center(&self, focus: Vec3, dir: Vec3, up: Vec3) -> Vec3 {
        let basis = glam::camera::rh::view::look_at_mat4(dir * SHADOW_EYE, Vec3::ZERO, up);
        let texel = 2.0 * SHADOW_RANGE / self.shadow_size.max(1) as f32;
        let mut local = basis.transform_point3(focus);
        local.x = (local.x / texel).round() * texel;
        local.y = (local.y / texel).round() * texel;
        basis.inverse().transform_point3(local)
    }

    fn upload_instances(&mut self, data: &[Instance]) -> (wgpu::Buffer, u64) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let needed = bytes.len() as u64;
        let fits = self
            .instance_arena
            .as_ref()
            .filter(|b| self.instance_cursor + needed <= b.size())
            .cloned();
        let buffer = match fits {
            Some(buffer) => buffer,
            None => {
                let current = self.instance_arena.as_ref().map_or(0, |b| b.size());
                let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("instances"),
                    size: arena_capacity(current, self.instance_cursor + needed),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.instance_arena = Some(buffer.clone());
                self.instance_cursor = 0;
                buffer
            }
        };
        let offset = self.instance_cursor;
        if needed > 0 {
            self.gpu.queue.write_buffer(&buffer, offset, bytes);
        }
        self.instance_cursor += needed;
        (buffer, offset)
    }

    fn pooled_params(&mut self, bytes: &[u8]) -> wgpu::BindGroup {
        let slot = self.param_cursor;
        self.param_cursor += 1;
        if slot == self.param_pool.len() {
            let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("material-params"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = self
                .gpu
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("material-bg"),
                    layout: &self.material_bgl,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    }],
                });
            self.param_pool.push((buffer, group));
        }
        let (buffer, group) = &self.param_pool[slot];
        self.gpu.queue.write_buffer(buffer, 0, bytes);
        group.clone()
    }

    pub fn size(&self) -> (f32, f32) {
        self.gpu.size()
    }

    pub fn scene_size(&self) -> (u32, u32) {
        self.scene_size
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        self.gpu.set_vsync(vsync);
    }

    pub fn set_render_resolution(&mut self, resolution: RenderResolution, filter: UpscaleFilter) {
        if resolution == self.render_resolution && filter == self.upscale_filter {
            return;
        }
        self.render_resolution = resolution;
        if filter != self.upscale_filter {
            self.upscale_filter = filter;
            self.upscale_sampler = make_upscale_sampler(&self.gpu.device, filter);
        }
        self.rebuild_targets();
    }

    pub fn sample_counts(&self) -> SampleCounts {
        self.sample_counts.clone()
    }

    pub fn set_quality(&mut self, samples: u32, shadow_size: u32) {
        let samples = self.sample_counts().fit(samples);
        let shadows = shadow_side(&self.gpu.device, shadow_size);
        self.shadow_enabled = shadow_size > 0;
        if (samples, shadows) == (self.samples, self.shadow_size) {
            return;
        }
        self.samples = samples;
        if shadows != self.shadow_size {
            self.shadow_size = shadows;
            self.shadow_map = make_shadow_map(&self.gpu.device, shadows);
            self.rebind_mirrors();
        }
        self.rebuild_targets();
    }

    fn rebind_mirrors(&mut self) {
        let buffers = self.mirror_camera_buffers.iter();
        let buffers = buffers.zip(&self.mirror_light_buffers);
        let groups = buffers.map(|(camera, light)| {
            make_camera_bind_group(
                &self.gpu.device,
                &self.camera_bgl,
                &CameraBindings {
                    camera,
                    light,
                    shadow: &self.shadow_buffer,
                    shadow_view: &self.shadow_map.color_view,
                    shadow_sampler: &self.shadow_sampler,
                    cells: &self.cell_buffer,
                    joints: &self.joint_buffer,
                    mirror: &self.mirror_blank_view,
                    mirror_sampler: &self.mirror_sampler,
                },
            )
        });
        self.mirror_bind_groups = groups.collect();
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if self.gpu.resize(width, height) {
            self.rebuild_targets();
        }
    }

    fn rebuild_targets(&mut self) {
        let device = &self.gpu.device;
        let size = self.render_resolution.target_size(
            self.gpu.config.width,
            self.gpu.config.height,
            device.limits().max_texture_dimension_2d,
        );
        self.scene_size = size;
        self.depth_view = make_depth(device, size);
        self.outline_mask_view = make_mask(device, size);
        self.outline_bind_group = make_outline_bind_group(
            device,
            &self.outline_bgl,
            &self.outline_uniform,
            &self.outline_mask_view,
            &self.outline_sampler,
        );
        let (a, av) = make_offscreen(device, size, HDR_FORMAT);
        let (b, bv) = make_offscreen(device, size, HDR_FORMAT);
        let (d, dv) = make_offscreen(device, size, DEPTH_TARGET);
        self.offscreen = [a, b];
        self.offscreen_views = [av, bv];
        self.offscreen_depth = d;
        self.offscreen_depth_view = dv;
        let views = [&self.offscreen_views[0], &self.offscreen_views[1]];
        self.post_bgs = views.map(|src| {
            make_post_bind_group(
                device,
                &self.post_bgl,
                &self.post_sampler,
                &self.post_globals,
                src,
                &self.offscreen_depth_view,
            )
        });
        self.upscale_bgs = views.map(|src| {
            make_post_bind_group(
                device,
                &self.post_bgl,
                &self.upscale_sampler,
                &self.post_globals,
                src,
                &self.offscreen_depth_view,
            )
        });
        self.output = None;
        if let Some(chain) = &mut self.bloom {
            chain.forget_targets();
        }
        let ms = make_msaa(device, size, self.samples);
        self.ms_color = ms.color;
        self.ms_depth_target = ms.depth_target;
        self.ms_depth = ms.depth;
        self.ms_mask = ms.mask;
        self._ms_textures = ms.textures;
        self.mirror_targets = make_mirror_targets(device, size, self.samples);
        self.camera_bind_group = make_camera_bind_group(
            device,
            &self.camera_bgl,
            &CameraBindings {
                camera: &self.camera_buffer,
                light: &self.light_buffer,
                shadow: &self.shadow_buffer,
                shadow_view: &self.shadow_map.color_view,
                shadow_sampler: &self.shadow_sampler,
                cells: &self.cell_buffer,
                joints: &self.joint_buffer,
                mirror: &self.mirror_targets.color,
                mirror_sampler: &self.mirror_sampler,
            },
        );
        let bias = (self.bias_rows(), self.samples);
        if bias != self.built_for {
            self.built_for = bias;
            self.rebuild_pipelines();
        }
    }

    fn bias_rows(&self) -> u32 {
        match self.render_resolution {
            RenderResolution::Native | RenderResolution::Scale(_) => self.window_size().1,
            _ => self.scene_size.1,
        }
    }

    fn window_size(&self) -> (u32, u32) {
        (self.gpu.config.width.max(1), self.gpu.config.height.max(1))
    }

    fn upscaled(&self) -> bool {
        self.scene_size != self.window_size()
    }

    fn ensure_output_targets(&mut self) {
        if self.output.is_some() {
            return;
        }
        let device = &self.gpu.device;
        let size = self.window_size();
        let (a, av) = make_offscreen(device, size, HDR_FORMAT);
        let (b, bv) = make_offscreen(device, size, HDR_FORMAT);
        let bgs = [&av, &bv].map(|src| {
            make_post_bind_group(
                device,
                &self.post_bgl,
                &self.post_sampler,
                &self.out_globals,
                src,
                &self.offscreen_depth_view,
            )
        });
        self.output = Some(OutputTargets {
            _textures: [a, b],
            views: [av, bv],
            bgs,
        });
    }

    pub fn stats(&self) -> view::RenderStats {
        self.last_stats
    }

    pub fn capture(&mut self, request: CaptureRequest) {
        self.capture = Some(request);
    }

    pub fn timing(&self) -> RenderTiming {
        self.last_timing
    }

    pub fn render(
        &mut self,
        scene: &Scene,
        examine: Option<&Scene>,
        examine_intro: f32,
        quads: &[DrawRect],
        transition: &TransitionView,
    ) {
        let started = Instant::now();
        let mut timing = RenderTiming::default();
        self.draw_frame(
            scene,
            examine,
            examine_intro,
            quads,
            transition,
            &mut timing,
        );
        timing.encode =
            (elapsed_ms(started) - timing.acquire - timing.submit - timing.present).max(0.0);
        self.last_timing = timing;
    }

    fn submit(&self, encoder: wgpu::CommandEncoder, timing: &mut RenderTiming) {
        let started = Instant::now();
        self.gpu.queue.submit([encoder.finish()]);
        timing.submit += elapsed_ms(started);
    }

    fn draw_frame(
        &mut self,
        scene: &Scene,
        examine: Option<&Scene>,
        examine_intro: f32,
        quads: &[DrawRect],
        transition: &TransitionView,
        timing: &mut RenderTiming,
    ) {
        self.instance_cursor = 0;
        self.param_cursor = 0;
        self.upload_joints(&scene.joints);
        self.plan_skinning(scene);
        // camera (from the MainCam entity)
        let aspect = self.gpu.config.width as f32 / self.gpu.config.height.max(1) as f32;
        let cam = &scene.camera;
        let proj = glam::camera::rh::proj::directx::perspective(cam.fov, aspect, cam.near, cam.far);
        let view = cam.world.inverse();
        let view_proj = (proj * view).to_cols_array();
        self.gpu
            .queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::cast_slice(&view_proj));

        let lt = &scene.lighting;
        let bg = lt.background.to_array();
        let cam_pos = cam.world.w_axis.truncate();
        let sun = lt.sun_color.to_array();
        let amb = lt.ambient.to_array();
        let sky = lt.sky.to_array();
        let mirror_count = scene.mirrors.len().min(super::mirror::MAX_MIRRORS);
        let light = LightUniform {
            sun_dir: [lt.sun_dir.x, lt.sun_dir.y, lt.sun_dir.z, lt.shininess],
            sun_color: [sun[0], sun[1], sun[2], lt.sun_intensity],
            ambient: [amb[0], amb[1], amb[2], lt.specular],
            sky: [sky[0], sky[1], sky[2], lt.fresnel],
            cam_pos: [cam_pos.x, cam_pos.y, cam_pos.z, scene.time],
            screen: [
                self.scene_size.0 as f32,
                self.scene_size.1 as f32,
                mirror_count as f32,
                0.0,
            ],
            mirrors: std::array::from_fn(|i| {
                scene
                    .mirrors
                    .get(i)
                    .map_or([0.0; 4], |m| m.plane.to_array())
            }),
        };
        self.gpu
            .queue
            .write_buffer(&self.light_buffer, 0, bytemuck::bytes_of(&light));
        let mirror_draws: Vec<_> = scene.mirrors[..mirror_count]
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let size = self.mirror_targets.size;
                let proj = glam::camera::rh::proj::directx::perspective(
                    m.camera.fov,
                    aspect,
                    m.camera.near,
                    m.camera.far,
                );
                let proj = super::mirror::oblique_projection(proj, m.camera.world, m.plane);
                let view_proj = (proj * m.camera.world.inverse()).to_cols_array();
                self.gpu.queue.write_buffer(
                    &self.mirror_camera_buffers[i],
                    0,
                    bytemuck::cast_slice(&view_proj),
                );
                let eye = m.camera.world.w_axis.truncate();
                let mirrored = LightUniform {
                    cam_pos: [eye.x, eye.y, eye.z, scene.time],
                    screen: [size.0 as f32, size.1 as f32, 0.0, 0.0],
                    mirrors: [[0.0; 4]; super::mirror::MAX_MIRRORS],
                    ..light
                };
                self.gpu.queue.write_buffer(
                    &self.mirror_light_buffers[i],
                    0,
                    bytemuck::bytes_of(&mirrored),
                );
                let items = self.remap_skinned(&m.items).into_owned();
                self.prepare_draws(&items)
            })
            .collect();

        // sun shadow: orthographic frustum looking down the sun direction at the scene center
        let light_dir = lt.sun_dir.normalize_or_zero();
        let up = sun_up(light_dir);
        let focus = lt.shadow_focus.unwrap_or_else(|| looked_at(cam));
        let center = self.shadow_center(focus, light_dir, up);
        let eye = center + light_dir * SHADOW_EYE;
        let light_view = glam::camera::rh::view::look_at_mat4(eye, center, up);
        let light_proj = glam::camera::rh::proj::directx::orthographic(
            -SHADOW_RANGE,
            SHADOW_RANGE,
            -SHADOW_RANGE,
            SHADOW_RANGE,
            SHADOW_NEAR,
            SHADOW_FAR,
        );
        let light_vp = (light_proj * light_view).to_cols_array();
        self.gpu
            .queue
            .write_buffer(&self.shadow_buffer, 0, bytemuck::cast_slice(&light_vp));

        self.write_cell_params(&scene.cell_params);
        let items = self.remap_skinned(&scene.items).into_owned();
        let (param_bgs, scene_draws) = self.prepare_draws(&items);

        self.last_stats = view::RenderStats {
            draw_calls: scene_draws.iter().filter(|d| d.shown).count() as u32,
            instances: scene_draws
                .iter()
                .filter(|d| d.shown)
                .map(|d| d.count)
                .sum(),
            triangles: scene_draws
                .iter()
                .filter(|d| d.shown)
                .map(|d| self.geometry(d.mesh).1.count / 3 * d.count)
                .sum(),
            vram_bytes: self.vram_bytes,
        };

        let nprog = self.programs.len();
        let mut outline_groups: FastMap<OutlineKey, Vec<Instance>> = FastMap::default();
        let outlines = self.remap_skinned(&scene.outlines).into_owned();
        for (n, item) in outlines.iter().enumerate() {
            let style = scene.outline_ids.get(n).copied().unwrap_or(1);
            let idx = item.mesh.index();
            if (idx >= self.meshes.len() && idx < VIRTUAL_MESH) || nprog == 0 {
                continue;
            }
            let prog = (item.shader.0 as usize).min(nprog - 1);
            outline_groups
                .entry((
                    prog,
                    idx,
                    item.layer.index(),
                    std::array::from_fn(|i| item.params[i].to_bits()),
                    style,
                ))
                .or_default()
                .push(Instance {
                    model: item.model.to_cols_array_2d(),
                    color: item.color.to_array(),
                    shader: item.shader.0,
                    mr: [item.metallic, item.roughness],
                    uvt: [
                        item.uv_scale[0],
                        item.uv_scale[1],
                        item.uv_offset[0],
                        item.uv_offset[1],
                    ],
                    emissive: item.emissive,
                    cell: item.cell,
                });
        }
        let (outline_packed, outline_ranges) =
            pack_instances(outline_groups.values().map(|insts| insts.as_slice()));
        let (outline_buffer, outline_base) = self.upload_instances(&outline_packed);
        let outline_draws: Vec<OutlineDraw> = outline_groups
            .keys()
            .zip(outline_ranges)
            .map(|(&(prog, mesh, layer, bits, style), (offset, count))| {
                let params: [f32; MATERIAL_FLOATS] = bits.map(f32::from_bits);
                (
                    prog,
                    mesh,
                    layer,
                    self.pooled_params(bytemuck::cast_slice(&params)),
                    outline_base + offset,
                    count,
                    style,
                )
            })
            .collect();
        let mut cover_groups: FastMap<CoverKey, Vec<Instance>> = FastMap::default();
        for item in items.iter().filter(|i| {
            !i.outline_occlude
                && i.visible
                && i.color.a > 0.01
                && i.blend == crate::render::d3::Blend::Opaque
        }) {
            let idx = item.mesh.index();
            if (idx >= self.meshes.len() && idx < VIRTUAL_MESH) || nprog == 0 {
                continue;
            }
            let prog = (item.shader.0 as usize).min(nprog - 1);
            cover_groups
                .entry((
                    prog,
                    idx,
                    item.layer.index(),
                    std::array::from_fn(|i| item.params[i].to_bits()),
                ))
                .or_default()
                .push(Instance {
                    model: item.model.to_cols_array_2d(),
                    color: item.color.to_array(),
                    shader: item.shader.0,
                    mr: [item.metallic, item.roughness],
                    uvt: [
                        item.uv_scale[0],
                        item.uv_scale[1],
                        item.uv_offset[0],
                        item.uv_offset[1],
                    ],
                    emissive: item.emissive,
                    cell: item.cell,
                });
        }
        let (cover_packed, cover_ranges) =
            pack_instances(cover_groups.values().map(|insts| insts.as_slice()));
        let (cover_buffer, cover_base) = self.upload_instances(&cover_packed);
        let cover_draws: Vec<CoverDraw> = cover_groups
            .keys()
            .zip(cover_ranges)
            .map(|(&(prog, mesh, layer, bits), (offset, count))| {
                let params: [f32; MATERIAL_FLOATS] = bits.map(f32::from_bits);
                (
                    prog,
                    mesh,
                    layer,
                    self.pooled_params(bytemuck::cast_slice(&params)),
                    cover_base + offset,
                    count,
                )
            })
            .collect();
        let draw_outline =
            scene.outline_styles.iter().any(|s| s.width > 0.0) && !outline_draws.is_empty();
        if draw_outline {
            let scale = self.scene_size.1 as f32 / self.window_size().1 as f32;
            let mut u = [0.0f32; OUTLINE_UNIFORM_FLOATS];
            u[0] = 1.0 / self.scene_size.0 as f32;
            u[1] = 1.0 / self.scene_size.1 as f32;
            let colors = 4;
            let widths = 4 + view::MAX_OUTLINE_STYLES * 4;
            let mut reach = 0.0f32;
            let looks = 4 + view::MAX_OUTLINE_STYLES * 8;
            for (i, st) in scene.outline_styles.iter().enumerate() {
                let l = st.look;
                let width = st.width * scale;
                let pulse = if l.pulse > 0.0 {
                    (l.pulse * scale).max(1.0)
                } else {
                    0.0
                };
                let gap = if l.gap > 0.0 {
                    (l.gap * scale).max(1.5)
                } else {
                    0.0
                };
                u[colors + i * 4..colors + i * 4 + 4].copy_from_slice(&st.color);
                u[widths + i * 4..widths + i * 4 + 4].copy_from_slice(&[
                    width,
                    pulse,
                    l.pulse_speed,
                    gap,
                ]);
                u[looks + i * 4] = l.ether;
                u[looks + i * 4 + 1] = if l.hard { 1.0 } else { 0.0 };
                u[looks + i * 4 + 2] = l.tear * scale;
                u[looks + i * 4 + 3] = l.tear_band * scale;
                let full = width + pulse;
                let ring = if gap > 0.0 {
                    full + 0.5 + gap + (full * 0.5).max(1.0)
                } else {
                    0.0
                };
                reach = reach.max(full * (1.0 + l.ether)).max(ring);
            }
            u[2] = scene.time;
            u[3] = reach + 1.0;
            self.gpu
                .queue
                .write_buffer(&self.outline_uniform, 0, bytemuck::cast_slice(&u));
        }

        // UI geometry
        let size = (self.gpu.config.width as f32, self.gpu.config.height as f32);
        let device = &self.gpu.device;
        self.ui_renderer
            .prepare(device, &self.gpu.queue, quads, size);

        let acquiring = Instant::now();
        let surface = self.gpu.surface.get_current_texture();
        timing.acquire = elapsed_ms(acquiring);
        let frame = match surface {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            _ => {
                self.gpu
                    .surface
                    .configure(&self.gpu.device, &self.gpu.config);
                return;
            }
        };
        let view_tex = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());

        self.dispatch_skinning(&mut encoder);

        // shadow pass: render scene depth from the sun's point of view
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.shadow_map.color_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 1.0,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_map.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if self.shadow_enabled {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.shadow_pass_bg, &[]);
                let mut casters: Vec<&SceneDraw> =
                    scene_draws.iter().filter(|d| d.cast != 0).collect();
                casters.sort_by_key(|d| d.mesh);
                let mut geometry = Bound::new();
                let mut shadow_pipe = Bound::new();
                for draw in casters {
                    let (vertices, mesh) = self.geometry(draw.mesh);
                    let skin = self.vertex_skin(draw.mesh);
                    let pipe = match (skin, &self.shadow_skinned) {
                        (Some(_), Some(p)) => p,
                        _ => &self.shadow_pipeline,
                    };
                    if shadow_pipe.change(pipe) {
                        pass.set_pipeline(pipe);
                    }
                    if geometry.change(draw.mesh) {
                        pass.set_vertex_buffer(0, vertices.slice(..));
                        if let Some(skin) = skin {
                            pass.set_vertex_buffer(2, skin.slice(..));
                        }
                        pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    }
                    pass.set_vertex_buffer(
                        1,
                        instance_slice(&draw.buffer, draw.offset, draw.count),
                    );
                    pass.draw_indexed(0..mesh.count, 0, 0..draw.count);
                }
            }
        }

        for (i, (mirror_params, mirror_scene)) in mirror_draws.iter().enumerate() {
            let t = &self.mirror_targets;
            let (color_view, color_resolve) = match &t.ms.color {
                Some(ms) => (ms, Some(&t.layers[i])),
                None => (&t.layers[i], None),
            };
            let (dtgt_view, dtgt_resolve) = match &t.ms.depth_target {
                Some(ms) => (ms, Some(&t.depth_target)),
                None => (&t.depth_target, None),
            };
            let depth = t.ms.depth.as_ref().unwrap_or(&t.depth);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mirror-pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        resolve_target: color_resolve,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: bg[0] as f64,
                                g: bg[1] as f64,
                                b: bg[2] as f64,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: dtgt_view,
                        resolve_target: dtgt_resolve,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: SKY_DEPTH as f64,
                                g: 0.0,
                                b: 0.0,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.mirror_bind_groups[i], &[]);
            self.draw_scene(&mut pass, mirror_scene, mirror_params);
        }

        // 3D pass (clears color + depth)
        {
            let (color_view, color_resolve) = match &self.ms_color {
                Some(ms) => (ms, Some(&self.offscreen_views[0])),
                None => (&self.offscreen_views[0], None),
            };
            let (dtgt_view, dtgt_resolve) = match &self.ms_depth_target {
                Some(ms) => (ms, Some(&self.offscreen_depth_view)),
                None => (&self.offscreen_depth_view, None),
            };
            let scene_depth = self.ms_depth.as_ref().unwrap_or(&self.depth_view);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene-pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        resolve_target: color_resolve,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: bg[0] as f64,
                                g: bg[1] as f64,
                                b: bg[2] as f64,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: dtgt_view,
                        resolve_target: dtgt_resolve,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: SKY_DEPTH as f64,
                                g: 0.0,
                                b: 0.0,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: scene_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            self.draw_scene(&mut pass, &scene_draws, &param_bgs);
        }

        // outline: render hovered silhouettes into a mask, then composite a rim over the scene
        if draw_outline {
            {
                let (mask_view, mask_resolve) = match &self.ms_mask {
                    Some(ms) => (ms, Some(&self.outline_mask_view)),
                    None => (&self.outline_mask_view, None),
                };
                let scene_depth = self.ms_depth.as_ref().unwrap_or(&self.depth_view);
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("outline-mask-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: mask_view,
                        resolve_target: mask_resolve,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: scene_depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                for (prog, mesh_idx, layer, params, offset, count, style) in &outline_draws {
                    let v = *style as f64 / 255.0;
                    pass.set_blend_constant(wgpu::Color {
                        r: v,
                        g: v,
                        b: v,
                        a: v,
                    });
                    let (vertices, mesh) = self.geometry(*mesh_idx);
                    let skin = self.vertex_skin(*mesh_idx);
                    pass.set_pipeline(self.programs[*prog].mask(*layer, skin.is_some()));
                    if self.programs[*prog].has_params {
                        pass.set_bind_group(1, params, &[]);
                    } else {
                        pass.set_bind_group(1, &self.default_material_bg, &[]);
                    }
                    pass.set_bind_group(
                        2,
                        self.mesh_textures
                            .get(self.source_mesh(*mesh_idx))
                            .unwrap_or(&self.plain_texture),
                        &[],
                    );
                    pass.set_vertex_buffer(0, vertices.slice(..));
                    pass.set_vertex_buffer(1, instance_slice(&outline_buffer, *offset, *count));
                    if let Some(skin) = skin {
                        pass.set_vertex_buffer(2, skin.slice(..));
                    }
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.count, 0, 0..*count);
                }
                for (prog, mesh_idx, layer, params, offset, count) in &cover_draws {
                    let (vertices, mesh) = self.geometry(*mesh_idx);
                    let skin = self.vertex_skin(*mesh_idx);
                    pass.set_pipeline(self.programs[*prog].cover(*layer, skin.is_some()));
                    if self.programs[*prog].has_params {
                        pass.set_bind_group(1, params, &[]);
                    } else {
                        pass.set_bind_group(1, &self.default_material_bg, &[]);
                    }
                    pass.set_bind_group(
                        2,
                        self.mesh_textures
                            .get(self.source_mesh(*mesh_idx))
                            .unwrap_or(&self.plain_texture),
                        &[],
                    );
                    pass.set_vertex_buffer(0, vertices.slice(..));
                    pass.set_vertex_buffer(1, instance_slice(&cover_buffer, *offset, *count));
                    if let Some(skin) = skin {
                        pass.set_vertex_buffer(2, skin.slice(..));
                    }
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.count, 0, 0..*count);
                }
            }
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("outline-composite-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.offscreen_views[0],
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.outline_pipeline);
                pass.set_bind_group(0, &self.outline_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        if let Some(bloom) = scene.bloom.filter(|bloom| bloom.strength > 0.0) {
            let chain = self
                .bloom
                .get_or_insert_with(|| super::bloom::BloomChain::new(&self.gpu.device, HDR_FORMAT));
            chain.run(
                (&self.gpu.device, &self.gpu.queue),
                &mut encoder,
                &self.offscreen_views[0],
                self.scene_size,
                bloom,
            );
        }

        // post-process chain: scene sits in HDR offscreen[0]; passes ping-pong, then the present
        // pass resolves the final HDR offscreen to the swapchain.
        {
            let globals = [
                self.scene_size.0 as f32,
                self.scene_size.1 as f32,
                scene.time,
                0.0,
                cam.near,
                cam.far,
                0.0,
                0.0,
            ];
            self.gpu
                .queue
                .write_buffer(&self.post_globals, 0, bytemuck::cast_slice(&globals));

            let active: Vec<_> = scene
                .post
                .iter()
                .filter(|p| (p.shader as usize) < self.post_programs.len())
                .collect();

            let param_bgs: Vec<Option<wgpu::BindGroup>> = active
                .iter()
                .map(|p| {
                    self.post_programs[p.shader as usize]
                        .has_params
                        .then(|| self.pooled_params(bytemuck::cast_slice(&p.params)))
                })
                .collect();

            let upscaled = self.upscaled();
            let split = if upscaled {
                output_split(active.iter().map(|p| {
                    self.post_resolution
                        .get(p.shader as usize)
                        .copied()
                        .unwrap_or_default()
                }))
            } else {
                active.len()
            };
            if split < active.len() {
                self.ensure_output_targets();
                let (w, h) = self.window_size();
                let out_globals = [
                    w as f32, h as f32, scene.time, 0.0, cam.near, cam.far, 0.0, 0.0,
                ];
                self.gpu.queue.write_buffer(
                    &self.out_globals,
                    0,
                    bytemuck::cast_slice(&out_globals),
                );
            }

            let post_pass = |encoder: &mut wgpu::CommandEncoder,
                             pipeline: &wgpu::RenderPipeline,
                             target: &wgpu::TextureView,
                             source: &wgpu::BindGroup,
                             params: Option<&wgpu::BindGroup>,
                             label: &str| {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, source, &[]);
                if let Some(pb) = params {
                    pass.set_bind_group(1, pb, &[]);
                }
                pass.draw(0..3, 0..1);
            };

            let mut src = 0usize;
            for (p, param_bg) in active[..split].iter().zip(&param_bgs) {
                post_pass(
                    &mut encoder,
                    &self.post_programs[p.shader as usize].pipeline,
                    &self.offscreen_views[1 - src],
                    &self.post_bgs[src],
                    param_bg.as_ref(),
                    "post-pass",
                );
                src = 1 - src;
            }

            let present_source = match &self.output {
                Some(out) if split < active.len() => {
                    post_pass(
                        &mut encoder,
                        &self.upscale_pipeline,
                        &out.views[0],
                        &self.upscale_bgs[src],
                        None,
                        "upscale",
                    );
                    let mut out_src = 0usize;
                    for (p, param_bg) in active[split..].iter().zip(&param_bgs[split..]) {
                        post_pass(
                            &mut encoder,
                            &self.post_programs[p.shader as usize].pipeline,
                            &out.views[1 - out_src],
                            &out.bgs[out_src],
                            param_bg.as_ref(),
                            "post-pass-output",
                        );
                        out_src = 1 - out_src;
                    }
                    &out.bgs[out_src]
                }
                _ if upscaled => &self.upscale_bgs[src],
                _ => &self.post_bgs[src],
            };

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view_tex,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.passthrough_pipeline);
            pass.set_bind_group(0, present_source, &[]);
            pass.draw(0..3, 0..1);
        }

        self.submit(encoder, timing);

        if let Some(ex) = examine {
            self.write_camera_light(ex);
            let ex_items = self.remap_skinned(&ex.items).into_owned();
            let (ex_param_bgs, ex_draws) = self.prepare_draws(&ex_items);
            let mut enc = self
                .gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            self.render_examine(&mut enc, &ex_draws, &ex_param_bgs);
            self.submit(enc, timing);

            let g = [examine_intro, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            self.gpu
                .queue
                .write_buffer(&self.post_globals, 0, bytemuck::cast_slice(&g));
            let mut enc = self
                .gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("examine-composite-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view_tex,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.examine_pipeline);
                let source = if self.upscaled() {
                    &self.upscale_bgs[0]
                } else {
                    &self.post_bgs[0]
                };
                pass.set_bind_group(0, source, &[]);
                pass.draw(0..3, 0..1);
            }
            self.submit(enc, timing);
        }

        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());

        // UI pass (loads, drawn on top, no depth)
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view_tex,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.ui_renderer.draw(&mut pass, false);
        }

        // transition overlay (alpha mask over everything)
        if transition.cutoff > 0.0 {
            let aspect = self.gpu.config.width as f32 / self.gpu.config.height.max(1) as f32;
            let u = [
                transition.color[0],
                transition.color[1],
                transition.color[2],
                transition.color[3],
                transition.cutoff,
                transition.soft,
                aspect,
                transition.flip,
            ];
            self.gpu
                .queue
                .write_buffer(&self.transition_uniform, 0, bytemuck::cast_slice(&u));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("transition-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view_tex,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.transition_pipeline);
            pass.set_bind_group(0, &self.transition_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        let capture = self.capture.take().and_then(|c| {
            let readback = Readback::encode(&self.gpu.device, &mut encoder, &frame.texture)?;
            Some((c, readback))
        });
        self.submit(encoder, timing);
        if let Some((c, readback)) = capture {
            readback.save(&self.gpu.device, &c);
        }
        let presenting = Instant::now();
        frame.present();
        timing.present = elapsed_ms(presenting);
    }
}

fn upload_model_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    img: &Texture2D,
) -> wgpu::Texture {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("model-texture"),
        size: wgpu::Extent3d {
            width: img.width,
            height: img.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &img.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(img.width * 4),
            rows_per_image: Some(img.height),
        },
        wgpu::Extent3d {
            width: img.width,
            height: img.height,
            depth_or_array_layers: 1,
        },
    );
    tex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsupported_sample_count_falls_to_the_next_one() {
        let counts = SampleCounts::default();
        assert_eq!([0, 1, 2, 4, 8].map(|n| counts.fit(n)), [1, 1, 1, 4, 4]);
        assert_eq!(SampleCounts(vec![1, 2, 4, 8]).fit(2), 2);
    }

    #[test]
    fn only_things_near_the_focus_cast_shadows() {
        let lighting = view::Lighting {
            shadow_focus: Some(Vec3::new(100.0, 5.0, -40.0)),
            ..Default::default()
        };
        let volume = ShadowVolume::new(&lighting, &CameraView::default());
        let sun = lighting.sun_dir.normalize();
        let focus = Vec3::new(100.0, 5.0, -40.0);
        assert!(volume.holds(focus, 0.1));
        assert!(volume.holds(focus + sun * 30.0, 0.1));
        assert!(!volume.holds(focus + Vec3::X * 60.0, 1.0));
        assert!(volume.holds(focus + Vec3::X * 60.0, 45.0));
        assert!(!volume.holds(focus + sun * 60.0, 1.0));
    }
    use crate::render::d3::{Blend, DepthLayer, Faces, Mesh, Shader};

    fn world_offset(slope_scale: f32, rows: u32) -> f32 {
        slope_scale / rows as f32
    }

    #[test]
    fn skinning_wgsl_shaders_validate() {
        for src in [SHADOW_WGSL, SHADOW_SKINNED_WGSL, SKIN_COMPUTE_WGSL] {
            let module = wgpu::naga::front::wgsl::parse_str(src).expect("parse");
            wgpu::naga::valid::Validator::new(
                wgpu::naga::valid::ValidationFlags::all(),
                wgpu::naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .expect("validate");
        }
    }

    #[test]
    fn depth_bias_slope_matches_the_reference_height() {
        assert_eq!(depth_bias_slope(1440), DEPTH_BIAS_SLOPE);
        assert_eq!(depth_bias_slope(720), DEPTH_BIAS_SLOPE / 2.0);
        assert_eq!(depth_bias_slope(360), DEPTH_BIAS_SLOPE / 4.0);
        assert_eq!(depth_bias_slope(0), depth_bias_slope(1));
    }

    #[test]
    fn layer_bias_world_offset_does_not_depend_on_internal_height() {
        for layer in DepthLayer::ALL.map(DepthLayer::index) {
            let native = depth_bias(layer, 1440);
            let pixelated = depth_bias(layer, 720);
            assert_eq!(native.constant, pixelated.constant, "layer {layer}");
            assert!(
                (world_offset(native.slope_scale, 1440) - world_offset(pixelated.slope_scale, 720))
                    .abs()
                    < 1e-9,
                "layer {layer}"
            );
            let mask_native = mask_depth_bias(layer, 1440);
            let mask_pixelated = mask_depth_bias(layer, 720);
            assert_eq!(mask_native.constant, mask_pixelated.constant);
            assert!(
                (world_offset(mask_native.slope_scale, 1440)
                    - world_offset(mask_pixelated.slope_scale, 720))
                .abs()
                    < 1e-9,
                "mask layer {layer}"
            );
        }
    }

    #[test]
    fn front_layer_bias_at_two_internal_heights() {
        let front = DepthLayer::Front.index();
        assert_eq!(depth_bias(front, 1440).slope_scale, -8.0);
        assert_eq!(depth_bias(front, 720).slope_scale, -4.0);
        assert_eq!(depth_bias(front, 720).constant, -DEPTH_BIAS_CONSTANT);
        assert_eq!(mask_depth_bias(front, 720).slope_scale, -6.0);
        assert_eq!(depth_bias(DepthLayer::Behind.index(), 720).slope_scale, 4.0);
        assert_eq!(
            depth_bias(DepthLayer::Overlay.index(), 720).slope_scale,
            0.0
        );
    }

    fn item(mesh: u32, cell: u32) -> view::RenderItem {
        view::RenderItem {
            mesh: Mesh(mesh),
            model: glam::Mat4::IDENTITY,
            color: crate::color::Color::WHITE,
            shader: Shader(0),
            faces: Faces::Front,
            metallic: 0.0,
            roughness: 1.0,
            uv_offset: [0.0; 2],
            uv_scale: [1.0; 2],
            params: [0.0; MATERIAL_FLOATS],
            layer: DepthLayer::Normal,
            blend: Blend::Opaque,
            emissive: [0.0; 3],
            cast_shadows: true,
            outline_occlude: false,
            cell,
            visible: true,
        }
    }

    #[test]
    fn same_mesh_in_different_cells_shares_one_draw() {
        let items = [item(0, 1), item(0, 2), item(0, 0), item(1, 2)];
        let (sets, groups) = group_items(&items, 2, &[true]);
        assert_eq!(sets.len(), 1);
        assert_eq!(groups.len(), 2);
        let mut cells: Vec<u32> = groups
            .values()
            .find(|g| g.len() == 3)
            .unwrap()
            .iter()
            .map(|i| i.cell)
            .collect();
        cells.sort();
        assert_eq!(cells, vec![0, 1, 2]);
    }

    #[test]
    fn cell_params_fill_the_uniform_rows() {
        let mut cells = view::CellParams::default();
        assert_eq!(cells.data().len(), 0);
        let before = cells.version();
        cells.set(3, 1, [1.0, 2.0, 3.0, 4.0]);
        let after = cells.version();
        assert_ne!(before, after);
        cells.set(3, 1, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(cells.version(), after);
        let bytes: &[u8] = bytemuck::cast_slice(cells.data());
        assert_eq!(bytes.len() as u64, CELL_BUFFER_BYTES);
        let row = view::CellParams::row(Some(3)) as usize;
        assert_eq!(
            cells.data()[row * view::CELL_VEC4S + 1],
            [1.0, 2.0, 3.0, 4.0]
        );
        assert_eq!(cells.get(3, 1), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(view::CellParams::row(None), 0);
        assert_eq!(view::CellParams::row(Some(view::MAX_CELLS as u32)), 0);
    }

    fn mixed_items() -> Vec<view::RenderItem> {
        let mut items = Vec::new();
        for mesh in 0..4 {
            for shader in 0..2 {
                for blend in [Blend::Alpha, Blend::Additive, Blend::Opaque] {
                    for occlude in [false, true] {
                        let mut it = item(mesh, 0);
                        it.shader = Shader(shader);
                        it.blend = blend;
                        it.outline_occlude = occlude;
                        it.params[0] = (mesh % 2) as f32;
                        items.push(it);
                    }
                }
            }
        }
        items
    }

    fn runs<T: PartialEq + Clone>(values: impl IntoIterator<Item = T>) -> usize {
        let mut bound = Bound::new();
        values
            .into_iter()
            .filter(|v| bound.change(v.clone()))
            .count()
    }

    #[test]
    fn draw_order_keeps_blend_and_occluders_first() {
        let (_, groups) = group_items(&mixed_items(), 4, &[true, true]);
        let ordered = order_groups(groups, |mesh| (mesh % 2, 0));
        let blends: Vec<usize> = ordered.iter().map(|(k, _)| k.0).collect();
        assert!(blends.is_sorted());
        for blend in [Blend::Opaque, Blend::Additive, Blend::Alpha].map(Blend::index) {
            let occluders: Vec<usize> = ordered
                .iter()
                .filter(|(k, _)| k.0 == blend)
                .map(|(k, _)| k.7)
                .collect();
            assert!(occluders.is_sorted_by(|a, b| a >= b));
        }
    }

    #[test]
    fn draw_order_groups_state_so_skips_hit() {
        let (_, groups) = group_items(&mixed_items(), 4, &[true, true]);
        let tex_of = |mesh: usize| (mesh % 2, 0);
        let ordered = order_groups(groups, tex_of);
        let pipelines: Vec<_> = ordered
            .iter()
            .map(|(k, _)| (k.0, k.7, k.1, k.4, k.3))
            .collect();
        let distinct: std::collections::HashSet<_> = pipelines.iter().collect();
        assert_eq!(runs(pipelines.iter()), distinct.len());
        let textures: Vec<_> = ordered
            .iter()
            .map(|(k, _)| (k.0, k.7, k.1, k.4, k.3, tex_of(k.2)))
            .collect();
        let distinct: std::collections::HashSet<_> = textures.iter().collect();
        assert_eq!(runs(textures.iter()), distinct.len());
    }

    #[test]
    fn bound_skips_repeated_state() {
        let mut bound = Bound::new();
        assert!(bound.change(3));
        assert!(!bound.change(3));
        assert!(bound.change(4));
        assert!(bound.change(3));
        assert_eq!(runs([1, 1, 2, 2, 2, 1]), 3);
    }

    #[test]
    fn packed_instances_are_contiguous_per_group() {
        let a = vec![<Instance as bytemuck::Zeroable>::zeroed(); 3];
        let b: Vec<Instance> = Vec::new();
        let c = vec![<Instance as bytemuck::Zeroable>::zeroed(); 2];
        let (packed, ranges) = pack_instances([a.as_slice(), b.as_slice(), c.as_slice()]);
        assert_eq!(packed.len(), 5);
        assert_eq!(
            ranges,
            vec![(0, 3), (3 * INSTANCE_STRIDE, 0), (3 * INSTANCE_STRIDE, 2)]
        );
        assert_eq!(INSTANCE_STRIDE % 4, 0);
    }

    #[test]
    fn arena_grows_geometrically() {
        assert_eq!(arena_capacity(0, 0), 256);
        assert_eq!(arena_capacity(0, 300), 512);
        assert_eq!(arena_capacity(512, 600), 1024);
        assert_eq!(arena_capacity(1024, 5000), 8192);
    }

    #[test]
    fn texture_key_matches_the_bound_views() {
        assert_eq!(texture_key(None, None, 4), (0, 0));
        assert_eq!(texture_key(Some(1), None, 4), (2, 0));
        assert_eq!(texture_key(Some(0), Some(2), 4), (1, 3));
        assert_eq!(texture_key(Some(3), None, 4), (0, 0));
    }
}

#[derive(Resource, Clone, Debug)]
pub struct CaptureRequest {
    pub path: std::path::PathBuf,
    pub crop: [f32; 4],
}

struct Readback {
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    row: u32,
    bgra: bool,
}

impl Readback {
    fn encode(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> Option<Readback> {
        if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            log::error!("capture: surface has no COPY_SRC");
            return None;
        }
        let (width, height) = (texture.width(), texture.height());
        let bgra = matches!(
            texture.format(),
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture"),
            size: (row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Some(Readback {
            buffer,
            width,
            height,
            row,
            bgra,
        })
    }

    fn save(self, device: &wgpu::Device, c: &CaptureRequest) {
        let slice = self.buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        if let Err(e) = device.poll(wgpu::PollType::wait_indefinitely()) {
            log::error!("capture: {e}");
            return;
        }
        let data = slice.get_mapped_range();
        let [fx, fy, fw, fh] = c.crop;
        let x0 = ((fx.clamp(0.0, 1.0)) * self.width as f32) as u32;
        let y0 = ((fy.clamp(0.0, 1.0)) * self.height as f32) as u32;
        let w = ((fw * self.width as f32) as u32).clamp(1, self.width - x0);
        let h = ((fh * self.height as f32) as u32).clamp(1, self.height - y0);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..y0 + h {
            let start = (y * self.row + x0 * 4) as usize;
            for px in data[start..start + (w * 4) as usize].as_chunks::<4>().0 {
                if self.bgra {
                    out.extend_from_slice(&[px[2], px[1], px[0], 255]);
                } else {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        }
        drop(data);
        self.buffer.unmap();
        if let Some(dir) = c.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = image::save_buffer(&c.path, &out, w, h, image::ExtendedColorType::Rgba8) {
            log::error!("capture {}: {e}", c.path.display());
        }
    }
}
