use crate::ecs::prelude::*;

const SOURCE: &str = include_str!("bloom.wgsl");
const MOST_LEVELS: u32 = 6;
const SMALLEST: u32 = 8;

#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Bloom {
    pub threshold: f32,
    pub strength: f32,
}

impl Default for Bloom {
    fn default() -> Self {
        Bloom {
            threshold: 1.0,
            strength: 1.0,
        }
    }
}

fn level_sizes((width, height): (u32, u32)) -> Vec<(u32, u32)> {
    (1..=MOST_LEVELS)
        .map(|level| (width >> level, height >> level))
        .enumerate()
        .take_while(|(i, size)| *i == 0 || size.0.min(size.1) >= SMALLEST)
        .map(|(_, (w, h))| (w.max(1), h.max(1)))
        .collect()
}

struct Level {
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

pub(super) struct BloomChain {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    settings: wgpu::Buffer,
    pick: wgpu::RenderPipeline,
    shrink: wgpu::RenderPipeline,
    grow: wgpu::RenderPipeline,
    lay: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    scene: Option<wgpu::BindGroup>,
    levels: Vec<Level>,
}

impl BloomChain {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bloom"),
            source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bloom"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let added = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = |entry: &str, adds: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("corner"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: adds.then_some(wgpu::BlendState {
                            color: added,
                            alpha: added,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        BloomChain {
            pick: pipeline("pick", false),
            shrink: pipeline("shrink", false),
            grow: pipeline("grow", true),
            lay: pipeline("lay", true),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("bloom"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            settings: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bloom"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            format,
            scene: None,
            levels: Vec::new(),
        }
    }

    pub(super) fn forget_targets(&mut self) {
        self.scene = None;
        self.levels.clear();
    }

    fn group(&self, device: &wgpu::Device, source: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bloom"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.settings.as_entire_binding(),
                },
            ],
        })
    }

    fn fit(&mut self, device: &wgpu::Device, scene: &wgpu::TextureView, size: (u32, u32)) {
        if self.scene.is_some() {
            return;
        }
        self.scene = Some(self.group(device, scene));
        self.levels = level_sizes(size)
            .into_iter()
            .map(|size| {
                let (_, view) = super::gfx::make_offscreen(device, size, self.format);
                let group = self.group(device, &view);
                Level { view, group }
            })
            .collect();
    }

    pub(super) fn run(
        &mut self,
        gpu: (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        size: (u32, u32),
        bloom: Bloom,
    ) {
        let (device, queue) = gpu;
        self.fit(device, scene, size);
        let Some(whole) = &self.scene else {
            return;
        };
        let values = [
            bloom.threshold,
            bloom.strength,
            self.levels.len() as f32,
            0.0,
        ];
        queue.write_buffer(&self.settings, 0, bytemuck::cast_slice(&values));
        let mut pass = |pipeline: &wgpu::RenderPipeline,
                        source: &wgpu::BindGroup,
                        target: &wgpu::TextureView,
                        load: wgpu::LoadOp<wgpu::Color>| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load,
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
            pass.draw(0..3, 0..1);
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        pass(&self.pick, whole, &self.levels[0].view, clear);
        for pair in self.levels.windows(2) {
            pass(&self.shrink, &pair[0].group, &pair[1].view, clear);
        }
        for pair in self.levels.windows(2).rev() {
            pass(
                &self.grow,
                &pair[1].group,
                &pair[0].view,
                wgpu::LoadOp::Load,
            );
        }
        pass(&self.lay, &self.levels[0].group, scene, wgpu::LoadOp::Load);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_is_valid() {
        let module = wgpu::naga::front::wgsl::parse_str(SOURCE).expect("parse");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }

    #[test]
    fn levels_halve_and_stop_before_they_vanish() {
        assert_eq!(level_sizes((1920, 1080)).len(), MOST_LEVELS as usize);
        assert_eq!(level_sizes((1920, 1080))[1], (480, 270));
        assert_eq!(level_sizes((64, 32)), [(32, 16), (16, 8)]);
        assert_eq!(level_sizes((1, 1)), [(1, 1)]);
    }
}
