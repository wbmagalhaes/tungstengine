use wgpu::util::DeviceExt;

use super::vector::{
    VectorInstance, VectorLayer, VectorOp, VectorScene, VectorSource, VectorVertex,
};

const VECTOR_WGSL: &str = r#"
struct Globals { screen: vec2<f32>, zoom: f32, pad: f32 };
@group(0) @binding(0) var<uniform> globals: Globals;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) edge: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) sway: vec3<f32>,
    @location(4) tint: f32,
    @location(5) at: vec2<f32>,
    @location(6) scale: vec2<f32>,
    @location(7) motion: vec4<f32>,
    @location(8) tint_a: vec4<f32>,
    @location(9) tint_b: vec4<f32>,
    @location(10) tint_c: vec4<f32>,
    @location(11) alpha: f32,
};
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

fn linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

@vertex
fn vs(in: VsIn) -> VsOut {
    let wave = sin(in.motion.y + in.sway.z) * in.motion.z;
    var local = in.pos + in.sway.xy * wave;
    let back = min(local.x, 0.0);
    local.y += in.motion.w * back * back;
    let c = cos(in.motion.x);
    let s = sin(in.motion.x);
    let turn = mat2x2<f32>(vec2<f32>(c, s), vec2<f32>(-s, c));
    let placed = (turn * (local * in.scale) + in.at) * globals.zoom;
    let edge = turn * (in.edge * sign(in.scale)) * 0.5;
    let px = placed + edge + globals.screen * 0.5;
    var tint = vec4<f32>(1.0);
    if (in.tint > 2.5) {
        tint = in.tint_c;
    } else if (in.tint > 1.5) {
        tint = in.tint_b;
    } else if (in.tint > 0.5) {
        tint = in.tint_a;
    }
    var out: VsOut;
    out.clip = vec4<f32>(
        px.x / globals.screen.x * 2.0 - 1.0,
        1.0 - px.y / globals.screen.y * 2.0,
        0.0,
        1.0,
    );
    out.color = vec4<f32>(in.color.rgb * linear(tint.rgb), in.color.a * tint.a * in.alpha);
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
"#;

const VERTEX_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x3, 4 => Float32
];
const INSTANCE_ATTRS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    5 => Float32x2, 6 => Float32x2, 7 => Float32x4,
    8 => Unorm8x4, 9 => Unorm8x4, 10 => Unorm8x4, 11 => Float32
];
const INSTANCE_SIZE: u64 = std::mem::size_of::<VectorInstance>() as u64;

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

struct GrowBuffer {
    buffer: wgpu::Buffer,
    cap: u64,
    usage: wgpu::BufferUsages,
}

impl GrowBuffer {
    fn new(device: &wgpu::Device, cap: u64, usage: wgpu::BufferUsages) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        GrowBuffer {
            buffer: Self::allocate(device, cap, usage),
            cap,
            usage,
        }
    }

    fn allocate(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vector-buffer"),
            size,
            usage,
            mapped_at_creation: false,
        })
    }

    fn reserve(&mut self, device: &wgpu::Device, size: u64) {
        if size > self.cap {
            self.cap = size.next_power_of_two();
            self.buffer = Self::allocate(device, self.cap, self.usage);
        }
    }

    fn write(&self, queue: &wgpu::Queue, at: u64, bytes: &[u8]) {
        if !bytes.is_empty() {
            queue.write_buffer(&self.buffer, at, bytes);
        }
    }
}

struct LayerBuffers {
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    vertices: GrowBuffer,
    indices: GrowBuffer,
    instances: GrowBuffer,
}

pub(super) struct VectorRenderer {
    pipeline: wgpu::RenderPipeline,
    meshes: Vec<GpuMesh>,
    world: LayerBuffers,
    overlay: LayerBuffers,
}

impl VectorRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vector-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vector-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vector-shader"),
            source: wgpu::ShaderSource::Wgsl(VECTOR_WGSL.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vector-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<VectorVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &VERTEX_ATTRS,
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: INSTANCE_SIZE,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &INSTANCE_ATTRS,
                    },
                ],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let layer = || {
            let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vector-uniform"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vector-bg"),
                layout: &layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                }],
            });
            LayerBuffers {
                uniform,
                group,
                vertices: GrowBuffer::new(device, 1 << 16, wgpu::BufferUsages::VERTEX),
                indices: GrowBuffer::new(device, 1 << 16, wgpu::BufferUsages::INDEX),
                instances: GrowBuffer::new(device, 1 << 14, wgpu::BufferUsages::VERTEX),
            }
        };
        VectorRenderer {
            pipeline,
            meshes: Vec::new(),
            world: layer(),
            overlay: layer(),
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &VectorScene,
        screen: (f32, f32),
    ) {
        for mesh in &scene.meshes[self.meshes.len().min(scene.meshes.len())..] {
            let buffer = |bytes: &[u8], usage| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("vector-mesh"),
                    contents: bytes,
                    usage,
                })
            };
            self.meshes.push(GpuMesh {
                vertices: buffer(
                    bytemuck::cast_slice(&mesh.vertices),
                    wgpu::BufferUsages::VERTEX,
                ),
                indices: buffer(
                    bytemuck::cast_slice(&mesh.indices),
                    wgpu::BufferUsages::INDEX,
                ),
                count: mesh.indices.len() as u32,
            });
        }
        for (buffers, layer) in [
            (&mut self.world, &scene.world),
            (&mut self.overlay, &scene.overlay),
        ] {
            let globals = [screen.0, screen.1, layer.zoom, 0.0];
            queue.write_buffer(&buffers.uniform, 0, bytemuck::cast_slice(&globals));
            let vertices: &[u8] = bytemuck::cast_slice(&layer.canvas.vertices);
            let indices: &[u8] = bytemuck::cast_slice(&layer.canvas.indices);
            let instances: &[u8] = bytemuck::cast_slice(&layer.instances);
            buffers.vertices.reserve(device, vertices.len() as u64);
            buffers.indices.reserve(device, indices.len() as u64);
            buffers
                .instances
                .reserve(device, instances.len() as u64 + INSTANCE_SIZE);
            buffers.vertices.write(queue, 0, vertices);
            buffers.indices.write(queue, 0, indices);
            let still = VectorInstance::default();
            buffers
                .instances
                .write(queue, 0, bytemuck::bytes_of(&still));
            buffers.instances.write(queue, INSTANCE_SIZE, instances);
        }
    }

    pub fn draw_world(
        &self,
        pass: &mut wgpu::RenderPass,
        scene: &VectorScene,
        size: (u32, u32),
        layer: i32,
    ) {
        self.draw(pass, &self.world, &scene.world, size, Some(layer));
    }

    pub fn draw_overlay(&self, pass: &mut wgpu::RenderPass, scene: &VectorScene, size: (u32, u32)) {
        self.draw(pass, &self.overlay, &scene.overlay, size, None);
    }

    fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        buffers: &LayerBuffers,
        layer: &VectorLayer,
        (width, height): (u32, u32),
        only: Option<i32>,
    ) {
        let wanted = |op: &&VectorOp| only.is_none_or(|l| l == op.layer);
        if !layer.ops.iter().any(|op| wanted(&op)) {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &buffers.group, &[]);
        for op in layer.ops.iter().filter(wanted) {
            let [x, y, w, h] = op.clip.unwrap_or([0.0, 0.0, width as f32, height as f32]);
            let (x0, y0) = (x.clamp(0.0, width as f32), y.clamp(0.0, height as f32));
            let x1 = (x + w).clamp(x0, width as f32);
            let y1 = (y + h).clamp(y0, height as f32);
            let (cut_w, cut_h) = ((x1 - x0) as u32, (y1 - y0) as u32);
            if cut_w == 0 || cut_h == 0 {
                continue;
            }
            pass.set_scissor_rect(x0 as u32, y0 as u32, cut_w, cut_h);
            match op.source {
                VectorSource::Canvas { start, count } => {
                    pass.set_vertex_buffer(0, buffers.vertices.buffer.slice(..));
                    pass.set_vertex_buffer(1, buffers.instances.buffer.slice(..));
                    let indices = buffers.indices.buffer.slice(..);
                    pass.set_index_buffer(indices, wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(start..start + count, 0, 0..1);
                }
                VectorSource::Batch { mesh, start, count } => {
                    let Some(mesh) = self.meshes.get(mesh).filter(|m| m.count > 0) else {
                        continue;
                    };
                    let offset = (u64::from(start) + 1) * INSTANCE_SIZE;
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_vertex_buffer(1, buffers.instances.buffer.slice(offset..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.count, 0, 0..count);
                }
            }
        }
        pass.set_scissor_rect(0, 0, width, height);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn vector_shader_is_valid() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(super::VECTOR_WGSL).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .unwrap();
    }
}
