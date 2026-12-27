//! Draws the 3D view on the graphics card.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use iced::Rectangle;
use iced::wgpu;
use iced::widget::shader::{self, Viewport};
use trove_rig::matrix::Matrix4;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

/// Without a normal, the color stays as it is.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub place: [f32; 3],
    pub normal: [f32; 3],
    pub color: [u8; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Picture {
    pub camera: Matrix4,
    pub light: [f32; 3],
    pub ground: [u8; 3],
    pub radius: f32,
    /// Changes when the mesh does.
    pub version: u64,
    pub mesh: Arc<Vec<Vertex>>,
    pub indices: Arc<Vec<u32>>,
    pub lines: Arc<Vec<Vertex>>,
    /// In front of everything else.
    pub bones: Arc<Vec<Vertex>>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    camera: Matrix4,
    light: [f32; 4],
    size: [f32; 2],
    radius: f32,
    linear: f32,
}

pub struct Pipeline {
    solid: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    picture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    linear: bool,
    canvas: Option<Canvas>,
    version: Option<u64>,
    mesh: Store,
    indices: Store,
    line_store: Store,
    bones: Store,
    place: Rectangle,
}

/// What is drawn to before it goes to the window.
struct Canvas {
    size: [u32; 2],
    many: wgpu::TextureView,
    one: wgpu::TextureView,
    depth: wgpu::TextureView,
    group: wgpu::BindGroup,
}

/// A buffer that grows.
struct Store {
    usage: wgpu::BufferUsages,
    buffer: Option<wgpu::Buffer>,
    count: u32,
}

impl Store {
    fn new(usage: wgpu::BufferUsages) -> Self {
        Self {
            usage: usage | wgpu::BufferUsages::COPY_DST,
            buffer: None,
            count: 0,
        }
    }

    fn put<T: Pod>(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[T]) {
        self.count = data.len() as u32;
        let bytes: &[u8] = bytemuck::cast_slice(data);
        if bytes.is_empty() {
            return;
        }
        let size = bytes.len() as u64;
        if self.buffer.as_ref().is_none_or(|own| own.size() < size) {
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size.next_power_of_two(),
                usage: self.usage,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.buffer {
            queue.write_buffer(buffer, 0, bytes);
        }
    }

    fn get(&self) -> Option<&wgpu::Buffer> {
        self.buffer.as_ref().filter(|_| self.count > 0)
    }
}

impl shader::Primitive for Picture {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let scale = viewport.scale_factor();
        pipeline.place = *bounds * scale;
        let size = [bounds.width, bounds.height].map(|side| ((side * scale) as u32).max(1));
        if pipeline
            .canvas
            .as_ref()
            .is_none_or(|canvas| canvas.size != size)
        {
            pipeline.canvas = Some(pipeline.canvas(device, size));
        }
        let [x, y, z] = self.light;
        let globals = Globals {
            camera: self.camera,
            light: [x, y, z, 0.0],
            size: size.map(|side| side as f32),
            radius: self.radius * scale,
            linear: f32::from(pipeline.linear),
        };
        queue.write_buffer(&pipeline.globals, 0, bytemuck::bytes_of(&globals));
        if pipeline.version != Some(self.version) {
            pipeline.version = Some(self.version);
            pipeline.mesh.put(device, queue, &self.mesh);
            pipeline.indices.put(device, queue, &self.indices);
        }
        pipeline.line_store.put(device, queue, &self.lines);
        pipeline.bones.put(device, queue, &self.bones);
    }

    fn render(
        &self,
        pipeline: &Pipeline,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clip: &Rectangle<u32>,
    ) {
        let Some(canvas) = &pipeline.canvas else {
            return;
        };
        let [r, g, b] = self.ground.map(|part| f64::from(part) / 255.0);
        for front in [false, true] {
            let load = match front {
                true => wgpu::LoadOp::Load,
                false => wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rig"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &canvas.many,
                    depth_slice: None,
                    resolve_target: front.then_some(&canvas.one),
                    ops: wgpu::Operations {
                        load,
                        store: match front {
                            true => wgpu::StoreOp::Discard,
                            false => wgpu::StoreOp::Store,
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &canvas.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &pipeline.globals_group, &[]);
            if front {
                if let Some(bones) = pipeline.bones.get() {
                    pass.set_pipeline(&pipeline.solid);
                    pass.set_vertex_buffer(0, bones.slice(..));
                    pass.draw(0..pipeline.bones.count, 0..1);
                }
                continue;
            }
            if let (Some(mesh), Some(indices)) = (pipeline.mesh.get(), pipeline.indices.get()) {
                pass.set_pipeline(&pipeline.solid);
                pass.set_vertex_buffer(0, mesh.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..pipeline.indices.count, 0, 0..1);
            }
            if let Some(lines) = pipeline.line_store.get() {
                pass.set_pipeline(&pipeline.lines);
                pass.set_vertex_buffer(0, lines.slice(..));
                pass.draw(0..pipeline.line_store.count, 0..1);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("show rig"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        let place = pipeline.place;
        pass.set_viewport(place.x, place.y, place.width, place.height, 0.0, 1.0);
        pass.set_scissor_rect(clip.x, clip.y, clip.width, clip.height);
        pass.set_pipeline(&pipeline.show);
        pass.set_bind_group(0, &pipeline.globals_group, &[]);
        pass.set_bind_group(1, &canvas.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rig"),
            source: wgpu::ShaderSource::Wgsl(include_str!("scene.wgsl").into()),
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rig"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rig"),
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
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rig"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let picture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rig picture"),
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
            ],
        });
        let make = |layouts: &[&wgpu::BindGroupLayout],
                    [vertex, fragment]: [&str; 2],
                    topology: wgpu::PrimitiveTopology,
                    format: wgpu::TextureFormat,
                    scene: bool| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("rig"),
                bind_group_layouts: layouts,
                push_constant_ranges: &[],
            });
            let attributes =
                wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4];
            let buffers = [wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            }];
            let solid = topology == wgpu::PrimitiveTopology::TriangleList;
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rig"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: if scene { &buffers } else { &[] },
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    ..Default::default()
                },
                depth_stencil: scene.then(|| wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: solid,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: if scene { SAMPLES } else { 1 },
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let scene = [&globals_layout];
        let triangles = wgpu::PrimitiveTopology::TriangleList;
        let lines = wgpu::PrimitiveTopology::LineList;
        let whole = [&globals_layout, &picture_layout];
        Self {
            solid: make(&scene, ["solid", "paint"], triangles, COLOR, true),
            lines: make(&scene, ["solid", "paint"], lines, COLOR, true),
            show: make(&whole, ["whole", "show"], triangles, format, false),
            globals,
            globals_group,
            picture_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor::default()),
            linear: format.is_srgb(),
            canvas: None,
            version: None,
            mesh: Store::new(wgpu::BufferUsages::VERTEX),
            indices: Store::new(wgpu::BufferUsages::INDEX),
            line_store: Store::new(wgpu::BufferUsages::VERTEX),
            bones: Store::new(wgpu::BufferUsages::VERTEX),
            place: Rectangle::default(),
        }
    }
}

impl Pipeline {
    fn canvas(&self, device: &wgpu::Device, size: [u32; 2]) -> Canvas {
        let texture = |format, samples, usage| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rig"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            texture.create_view(&wgpu::TextureViewDescriptor::default())
        };
        let nothing = wgpu::TextureUsages::empty();
        let one = texture(COLOR, 1, wgpu::TextureUsages::TEXTURE_BINDING);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rig picture"),
            layout: &self.picture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&one),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Canvas {
            size,
            many: texture(COLOR, SAMPLES, nothing),
            depth: texture(DEPTH, SAMPLES, nothing),
            one,
            group,
        }
    }
}
