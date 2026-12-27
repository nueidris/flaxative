//! A picture blended over what the window already shows, as `mix-blend-mode: overlay` does: the
//! texture a CSS theme lays over the client (`texture.wgsl`).
//!
//! A pipeline cannot read what is under it, so the GPU's fixed blending does the work: twice the
//! backdrop times the picture. That is CSS's formula where the backdrop is at most half bright.
//! Elsewhere the result is off by the layer's opacity at most.

use std::fmt;

use iced::advanced::image::Id;
use iced::advanced::renderer;
use iced::widget::image::Handle;
use iced::widget::shader::{self, Viewport};
use iced::{Rectangle, mouse, wgpu};

use super::flag_banner::wave::scoped;
use super::video::draw_primitive;
use crate::theme::Theme;

/// Blends the picture of `handle` over `dest`. `uv` is the part of it shown there, in shares of
/// its sides; past them the picture repeats. It needs a GPU, and a handle that has its pixels.
pub(crate) fn blend_over(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    handle: &Handle,
    (dest, uv): (Rectangle, Rectangle),
    opacity: f32,
) {
    if matches!(renderer, iced::Renderer::Secondary(_)) || dest.width < 1.0 || dest.height < 1.0 {
        return;
    }
    let texture = Texture {
        handle: handle.clone(),
        uv,
        opacity,
    };
    draw_primitive(renderer, theme, style, texture, dest, &dest);
}

#[derive(Clone)]
struct Texture {
    handle: Handle,
    uv: Rectangle,
    opacity: f32,
}

impl fmt::Debug for Texture {
    // Not the pixels.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Texture")
            .field("uv", &self.uv)
            .field("opacity", &self.opacity)
            .finish_non_exhaustive()
    }
}

impl<M> shader::Program<M> for Texture {
    type State = ();
    type Primitive = Self;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> Self {
        self.clone()
    }
}

/// The shader's `View`: eight `f32`.
const VIEW_BYTES: u64 = 32;

/// A window shows one texture, and its frame is submitted before the next window's is prepared,
/// so one uniform buffer and one picture are enough.
struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    view: wgpu::Buffer,
    picture: Option<Picture>,
    /// Something could not be made on this GPU: nothing is drawn.
    broken: bool,
}

struct Picture {
    id: Id,
    bind_group: wgpu::BindGroup,
    /// How often the pipeline was trimmed since it was drawn.
    idle: u32,
}

/// A popup over blurred glass trims the pipelines in the middle of a frame, before the texture is
/// drawn, so one that was not drawn since the last time may still be wanted.
const MAX_IDLE: u32 = 60;

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let (mut pipeline, error) = scoped(device, || Self::make(device, format));
        pipeline.broken = error.is_some();
        pipeline
    }

    fn trim(&mut self) {
        self.picture.take_if(|picture| {
            picture.idle += 1;
            picture.idle > MAX_IDLE
        });
    }
}

impl Pipeline {
    fn make(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let label = Some("fluxer texture");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(include_str!("texture.wgsl").into()),
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    2,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(VIEW_BYTES),
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let twice_the_product = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Dst,
            dst_factor: wgpu::BlendFactor::Src,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if format.is_srgb() {
                    "fs_main_srgb"
                } else {
                    "fs_main"
                }),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: twice_the_product,
                        alpha: wgpu::BlendComponent::OVER,
                    }),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let view = device.create_buffer(&wgpu::BufferDescriptor {
            label,
            size: VIEW_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            sampler,
            view,
            picture: None,
            broken: false,
        }
    }

    /// The bind group of a picture just sent to the GPU.
    fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (width, height): (u32, u32),
        pixels: &[u8],
    ) -> wgpu::BindGroup {
        let label = Some("fluxer texture");
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.view.as_entire_binding(),
                },
            ],
        })
    }
}

impl shader::Primitive for Texture {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _bounds: &Rectangle,
        _viewport: &Viewport,
    ) {
        let Handle::Rgba {
            id,
            width,
            height,
            pixels,
        } = &self.handle
        else {
            return;
        };
        if pipeline.broken {
            return;
        }
        match &mut pipeline.picture {
            Some(picture) if picture.id == *id => picture.idle = 0,
            _ => {
                let size = (*width, *height);
                let (bind_group, error) =
                    scoped(device, || pipeline.upload(device, queue, size, pixels));
                pipeline.broken = error.is_some();
                pipeline.picture = error.is_none().then_some(Picture {
                    id: *id,
                    bind_group,
                    idle: 0,
                });
            }
        }
        let uv = self.uv;
        let values = [
            uv.x,
            uv.y,
            uv.x + uv.width,
            uv.y + uv.height,
            self.opacity,
            0.0,
            0.0,
            0.0,
        ];
        let mut bytes = [0; VIEW_BYTES as usize];
        for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *chunk = value.to_ne_bytes();
        }
        queue.write_buffer(&pipeline.view, 0, &bytes);
    }

    fn draw(&self, pipeline: &Pipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        if let Some(picture) = &pipeline.picture {
            render_pass.set_pipeline(&pipeline.pipeline);
            render_pass.set_bind_group(0, &picture.bind_group, &[]);
            render_pass.draw(0..4, 0..1);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_validates_without_a_gpu() {
        use wgpu::naga;
        let module =
            naga::front::wgsl::parse_str(include_str!("texture.wgsl")).expect("WGSL parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("WGSL validates");
        for entry in ["vs_main", "fs_main", "fs_main_srgb"] {
            assert!(module.entry_points.iter().any(|point| point.name == entry));
        }
    }
}
