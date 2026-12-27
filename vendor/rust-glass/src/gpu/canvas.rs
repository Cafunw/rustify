//! Pictures that a shader of the application paints anew, see
//! [`Context::paint_image`](crate::Context::paint_image).

use std::collections::HashMap;

use super::{Growable, Renderer};
use crate::context::Shader;

/// What the source of every shader starts with.
const HEAD: &str = r"
/// What the application handed over for this picture.
@group(0) @binding(0) var<storage, read> data: array<vec4f>;
/// The picture before this one.
@group(0) @binding(1) var last: texture_2d<f32>;
@group(0) @binding(2) var smoothly: sampler;

struct Spot {
    @builtin(position) pos: vec4f,
    /// From 0 in the upper left corner to 1 in the lower right one.
    @location(0) uv: vec2f,
};

@vertex
fn whole_picture(@builtin(vertex_index) i: u32) -> Spot {
    let c = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Spot;
    o.pos = vec4f(c * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2f(c.x, 1.0 - c.y);
    return o;
}
";
pub(super) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// One picture. It is painted by turns into two textures, so that the shader can look at the last one.
struct Canvas {
    sides: [(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup); 2],
    turn: usize,
    data: Growable,
}

/// The pictures and the shaders they were painted with. Nothing is kept once the last picture is gone.
#[derive(Default)]
pub(super) struct Canvases {
    all: HashMap<u32, Canvas>,
    pipes: HashMap<(usize, &'static str), wgpu::RenderPipeline>,
    layout: Option<wgpu::BindGroupLayout>,
}
impl Canvases {
    pub(super) fn forget(&mut self, id: u32) {
        if self.all.remove(&id).is_some() && self.all.is_empty() {
            *self = Self::default()
        }
    }
}

fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("canvas"),
        entries: &[
            entry(
                0,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                1,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
        ],
    })
}

fn pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, shader: Shader) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(shader.entry),
        source: wgpu::ShaderSource::Wgsl(format!("{HEAD}\n{}", shader.source).into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("canvas"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(shader.entry),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("whole_picture"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(shader.entry),
            compilation_options: Default::default(),
            targets: &[Some(FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Renderer {
    /// Paints the picture `id` of `w` by `h` pixels. One of another size sees the last one as well.
    pub(super) fn paint_canvas(&mut self, id: u32, (w, h): (u32, u32), shader: Shader, data: &[[f32; 4]]) {
        let device = self.device.clone();
        let c = &mut self.canvases;
        let layout = c.layout.get_or_insert_with(|| layout(&device)).clone();
        let pipe = c
            .pipes
            .entry((shader.source.as_ptr() as usize, shader.entry))
            .or_insert_with(|| pipeline(&device, &layout, shader))
            .clone();
        let mut resized = None;
        if !c.all.get(&id).is_some_and(|c| c.sides[0].0.width() == w && c.sides[0].0.height() == h) {
            resized = c.all.remove(&id).map(|c| c.sides[c.turn].1.clone());
            let side = || {
                let t = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("canvas"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                });
                let view = t.create_view(&Default::default());
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("canvas"),
                    layout: &self.layouts.image,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
                });
                (t, view, group)
            };
            let data = Growable::new(&device, "canvas data", (data.len().max(1) * 16) as u64);
            c.all.insert(id, Canvas { sides: [side(), side()], turn: 0, data });
        }
        let Some(canvas) = c.all.get_mut(&id) else { return };
        canvas.data.write(&device, &self.queue, data);
        canvas.turn ^= 1;
        let (new, old) = (&canvas.sides[canvas.turn], &canvas.sides[canvas.turn ^ 1]);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("canvas"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: canvas.data.buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(resized.as_ref().unwrap_or(&old.1)) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("canvas"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &new.1,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        self.images.insert(id, (new.0.clone(), new.2.clone()));
        // The same number shows something else now, including behind glass.
        self.damage.valid = false;
        self.video_turn += 1;
    }
}
