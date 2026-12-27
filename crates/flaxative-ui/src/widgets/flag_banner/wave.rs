//! The wind (flag banners, #1528): the wave's numbers, their mirror in Rust (for tests), and
//! the wgpu pipeline that draws a waving flag live (`flag_banner.wgsl`).
//!
//! Per frame and per waving flag (normally one: the hovered row, or the picker's preview) the
//! CPU writes one 32-byte uniform ([`uniform_bytes`]: the loop's time, the ramp, the opacity,
//! and the banner's [`Geometry`](super::compose::Geometry): its slanted edge and its stripes'
//! direction) and the GPU draws one quad. The texture is the still banner the row already has,
//! uploaded once when it starts to wave ([`FlagPipeline`] keeps at most [`MAX_GPU_TEXTURES`],
//! least recently drawn dropped first). No pixels are made per frame on the CPU, no file is
//! generated, and no frames are kept.
//!
//! The wave: each point of the flag's part (past its slanted edge; the tint does not move) is
//! moved along the flag's leaned stripes, by nothing at the edge and more towards the row's
//! end ([`GROWTH`]), the sum of two sines travelling towards the end ([`K1`], [`C1`]; [`K2`],
//! [`C2`], [`A2`]), at most [`AMPLITUDE`] of the height. Both complete whole cycles in
//! [`PERIOD`], so the loop is seamless. The light follows the slope ([`SHADE`]), and a sheen
//! ([`SHEEN`], [`sheen`]) travels across the part once per loop. The wave grows in over
//! [`RAMP`] from the still, so starting to wave shows no jump.

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced::advanced::image::Id;
use iced::widget::image::Handle;
use iced::widget::shader::{self, Viewport};
use iced::{Rectangle, mouse, wgpu};

/// The loop, in seconds: both components complete whole cycles in it.
pub const PERIOD: f32 = 4.0;
/// Waves across the area of the first component, and its cycles per [`PERIOD`].
pub const K1: f32 = 1.1;
pub const C1: f32 = 3.0;
/// The second component: shorter, faster, weaker, out of phase.
pub const K2: f32 = 2.3;
pub const C2: f32 = 5.0;
pub const A2: f32 = 0.4;
pub const PHI2: f32 = 1.3;
/// How the wave grows from the hoist to the fly (`u^GROWTH`).
pub const GROWTH: f32 = 1.3;
/// The largest displacement, as a fraction of the row's height.
pub const AMPLITUDE: f32 = 0.045;
/// The travelling sheen's strength and half-width (a part of the flag's width).
pub const SHEEN: f32 = 0.10;
pub const SHEEN_WIDTH: f32 = 0.18;
/// How strongly the light follows the slope (±), and the slope that gives the full effect.
pub const SHADE: f32 = 0.22;
pub const SLOPE_GAIN: f32 = 2.5;
/// How long the wave takes to grow in from the still, in seconds.
pub const RAMP: f32 = 0.6;
/// The most flag textures the pipeline keeps on the GPU.
pub const MAX_GPU_TEXTURES: usize = 4;

const TAU: f32 = std::f32::consts::TAU;

// The renderer this thread last drew a flag with, whether the wave's GPU objects failed, and
// how many flag textures it uploaded. iced draws and renders a window on one thread, so the
// layer (which draws) and the pipeline (which renders) share them; a test thread has its own.
thread_local! {
    static GPU_SEEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BROKEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static UPLOADS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The environment variable that turns the GPU wave off (`FLUXER_NO_FLAG_WAVE=1`): flags are
/// drawn still, and the animation clock never runs for them.
pub const NO_WAVE_ENV: &str = "FLUXER_NO_FLAG_WAVE";

fn wave_disabled_by_env() -> bool {
    static DISABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os(NO_WAVE_ENV).is_some_and(|value| !value.is_empty() && value != "0")
    });
    *DISABLED
}

/// Records which renderer drew a flag layer last (`true`: iced's wgpu renderer, which draws
/// primitives). The layer calls it on every draw, still or waving.
pub fn note_renderer(draws_primitives: bool) {
    GPU_SEEN.with(|seen| seen.set(draws_primitives));
}

/// Whether a flag can wave here: the last renderer to draw a flag draws primitives, the
/// wave's GPU objects have not failed, and [`NO_WAVE_ENV`] is not set. Otherwise every flag
/// is drawn still and the animation clock is not run for one (`media::flag_waving`).
#[must_use]
pub fn available() -> bool {
    GPU_SEEN.with(std::cell::Cell::get)
        && !BROKEN.with(std::cell::Cell::get)
        && !wave_disabled_by_env()
}

/// Whether the wave's GPU objects failed on this thread.
#[must_use]
pub fn broken() -> bool {
    BROKEN.with(std::cell::Cell::get)
}

/// Marks the wave failed (or not, for tests): every flag is drawn still from now on.
#[doc(hidden)]
pub fn set_broken(broken: bool) {
    BROKEN.with(|cell| cell.set(broken));
}

/// How many flag textures this thread uploaded to the GPU (tests: one per flag, none per
/// frame).
#[must_use]
pub fn uploads() -> u64 {
    UPLOADS.with(std::cell::Cell::get)
}

/// Polls `future` once: wgpu's native error scopes answer at once.
fn poll_now<F: std::future::Future>(future: F) -> Option<F::Output> {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut context) {
        std::task::Poll::Ready(output) => Some(output),
        std::task::Poll::Pending => None,
    }
}

/// Runs `make` under validation and out-of-memory error scopes: `Err` when wgpu reported an
/// error, which the default handler would otherwise turn into a panic.
pub(crate) fn scoped<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> (T, Option<String>) {
    device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let value = make();
    let validation = poll_now(device.pop_error_scope()).flatten();
    let memory = poll_now(device.pop_error_scope()).flatten();
    (value, validation.or(memory).map(|error| error.to_string()))
}

/// The sheen at `u` across the flag's part, `t` seconds into the loop (the shader's `sheen`):
/// a soft band whose middle travels from before the part to past it once per loop.
#[must_use]
pub fn sheen(u: f32, t: f32) -> f32 {
    let middle = t / PERIOD * (1.0 + 2.0 * SHEEN_WIDTH) - SHEEN_WIDTH;
    let d = (u - middle) / SHEEN_WIDTH;
    (-d * d).exp()
}

fn growth(u: f32) -> f32 {
    u.max(0.0).powf(GROWTH)
}

fn phases(u: f32, t: f32) -> (f32, f32) {
    (
        TAU * (K1 * u - C1 * t / PERIOD),
        TAU * (K2 * u - C2 * t / PERIOD) + PHI2,
    )
}

/// The displacement of column `u` at `t` seconds into the loop, at full amplitude, from -1
/// to 1 (the shader's `shape`).
#[must_use]
pub fn shape(u: f32, t: f32) -> f32 {
    let (p1, p2) = phases(u, t);
    growth(u) * (p1.sin() + A2 * p2.sin()) / (1.0 + A2)
}

/// `d shape / du` (the shader's `slope`).
#[must_use]
pub fn slope(u: f32, t: f32) -> f32 {
    let (p1, p2) = phases(u, t);
    let waves = (p1.sin() + A2 * p2.sin()) / (1.0 + A2);
    let turns = (TAU * K1 * p1.cos() + A2 * TAU * K2 * p2.cos()) / (1.0 + A2);
    GROWTH * u.max(1e-4).powf(GROWTH - 1.0) * waves + growth(u) * turns
}

/// How far the wave has grown `since` seconds after it began: 0 to 1, eased.
#[must_use]
pub fn ramp(since: f32) -> f32 {
    if !since.is_finite() {
        return 0.0;
    }
    let u = (since / RAMP).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// The uniform of one frame of a flag waving for `since` seconds at `opacity`, its banner's
/// `geometry`: the loop's time, the ramp, the opacity, the edge, the slant, the ramp's width
/// and the stripes' direction (the shader's `Wave`).
#[must_use]
pub fn uniform(since: f32, opacity: f32, geometry: super::compose::Geometry) -> [f32; 8] {
    let since = if since.is_finite() {
        since.max(0.0)
    } else {
        0.0
    };
    [
        since % PERIOD,
        ramp(since),
        opacity.clamp(0.0, 1.0),
        geometry.edge,
        geometry.slant,
        geometry.soft,
        geometry.stripe[0],
        geometry.stripe[1],
    ]
}

/// The bytes of a [`uniform`] as the GPU takes them.
#[must_use]
pub fn uniform_bytes(values: [f32; 8]) -> [u8; UNIFORM_BYTES as usize] {
    let mut bytes = [0u8; UNIFORM_BYTES as usize];
    for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *chunk = value.to_ne_bytes();
    }
    bytes
}

/// The uniform's size: eight `f32` (the 16 bytes of the first style plus the banner's
/// geometry).
pub const UNIFORM_BYTES: u64 = 32;

/// The shader's source with the wave's numbers filled in.
#[must_use]
pub fn shader_source() -> String {
    let number = |value: f32| format!("{value:?}");
    [
        ("{PERIOD}", PERIOD),
        ("{K1}", K1),
        ("{C1}", C1),
        ("{K2}", K2),
        ("{C2}", C2),
        ("{A2}", A2),
        ("{PHI2}", PHI2),
        ("{GROWTH}", GROWTH),
        ("{AMPLITUDE}", AMPLITUDE),
        ("{SHADE}", SHADE),
        ("{SLOPE_GAIN}", SLOPE_GAIN),
        ("{SHEEN}", SHEEN),
        ("{SHEEN_WIDTH}", SHEEN_WIDTH),
    ]
    .iter()
    .fold(
        include_str!("flag_banner.wgsl").to_owned(),
        |source, (name, value)| source.replace(name, &number(*value)),
    )
}

/// The shader program of one waving flag: its still texture and this frame's uniform.
pub(super) struct Program {
    pub handle: Handle,
    pub uniform: [f32; 8],
}

impl<M> shader::Program<M> for Program {
    type State = ();
    type Primitive = FlagPrimitive;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> FlagPrimitive {
        FlagPrimitive {
            handle: self.handle.clone(),
            uniform: self.uniform,
            slot: AtomicUsize::new(NO_SLOT),
        }
    }
}

const NO_SLOT: usize = usize::MAX;

/// One waving flag of one frame.
pub struct FlagPrimitive {
    handle: Handle,
    uniform: [f32; 8],
    /// The uniform slot `prepare` wrote, for `draw`.
    slot: AtomicUsize,
}

impl fmt::Debug for FlagPrimitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FlagPrimitive")
            .field("uniform", &self.uniform)
            .finish_non_exhaustive()
    }
}

/// A flag's texture on the GPU.
struct Texture {
    bind_group: wgpu::BindGroup,
    /// The frame it was last drawn in.
    used: u64,
    _texture: wgpu::Texture,
}

/// A uniform slot.
struct Slot {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// Shared by every flag primitive of a renderer: the pipeline, the textures by image id and
/// the per-draw uniforms.
pub struct FlagPipeline {
    pipeline: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    uniform_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: std::collections::HashMap<Id, Texture>,
    slots: Vec<Slot>,
    next_slot: usize,
    frame: u64,
    /// Textures uploaded since the pipeline was made.
    pub uploads: u64,
    /// Making the pipeline or a texture failed: nothing more is drawn with it (the layers draw
    /// the still from the next frame, [`available`]).
    broken: bool,
}

impl shader::Pipeline for FlagPipeline {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        // An invalid pipeline is kept but never used: drawing with it would raise the error
        // again, outside any scope.
        let (mut pipeline, error) = scoped(device, || Self::make(device, queue, format));
        if error.is_some() {
            set_broken(true);
            pipeline.broken = true;
        }
        pipeline
    }

    fn trim(&mut self) {
        self.trim_frame();
    }
}

impl FlagPipeline {
    fn make(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fluxer flag banner"),
            source: wgpu::ShaderSource::Wgsl(shader_source().into()),
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxer flag banner texture"),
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
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxer flag banner wave"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES),
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluxer flag banner"),
            bind_group_layouts: &[&texture_layout, &uniform_layout],
            push_constant_ranges: &[],
        });
        // Straight alpha over what is drawn, as iced's image pipeline blends.
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fluxer flag banner"),
            layout: Some(&layout),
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
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fluxer flag banner"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        FlagPipeline {
            pipeline,
            texture_layout,
            uniform_layout,
            sampler,
            textures: std::collections::HashMap::new(),
            slots: Vec::new(),
            next_slot: 0,
            frame: 0,
            uploads: 0,
            broken: false,
        }
    }

    fn trim_frame(&mut self) {
        // End of a frame: the slots are free again; textures beyond the bound go, the least
        // recently drawn first.
        self.next_slot = 0;
        self.frame += 1;
        while self.textures.len() > MAX_GPU_TEXTURES {
            let Some(oldest) = self
                .textures
                .iter()
                .min_by_key(|(_, texture)| texture.used)
                .map(|(id, _)| *id)
            else {
                break;
            };
            self.textures.remove(&oldest);
        }
    }
}

impl FlagPipeline {
    /// Uploads `handle`'s pixels once (`None` for a handle without pixels, or once broken).
    fn texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        handle: &Handle,
    ) -> Option<&mut Texture> {
        let Handle::Rgba {
            id,
            width,
            height,
            pixels,
        } = handle
        else {
            return None;
        };
        if self.broken {
            return None;
        }
        if !self.textures.contains_key(id) {
            let size = wgpu::Extent3d {
                width: *width,
                height: *height,
                depth_or_array_layers: 1,
            };
            let made = scoped(device, || {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("fluxer flag banner"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    pixels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(*height),
                    },
                    size,
                );
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("fluxer flag banner texture"),
                    layout: &self.texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                (texture, bind_group)
            });
            let ((texture, bind_group), error) = made;
            if error.is_some() {
                self.broken = true;
                set_broken(true);
                return None;
            }
            self.uploads += 1;
            UPLOADS.with(|uploads| uploads.set(uploads.get() + 1));
            self.textures.insert(
                *id,
                Texture {
                    bind_group,
                    used: self.frame,
                    _texture: texture,
                },
            );
        }
        self.textures.get_mut(id)
    }

    fn slot(&mut self, device: &wgpu::Device) -> usize {
        let index = self.next_slot;
        self.next_slot += 1;
        if index == self.slots.len() {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fluxer flag banner wave"),
                size: UNIFORM_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fluxer flag banner wave"),
                layout: &self.uniform_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            self.slots.push(Slot { buffer, bind_group });
        }
        index
    }
}

impl shader::Primitive for FlagPrimitive {
    type Pipeline = FlagPipeline;

    fn prepare(
        &self,
        pipeline: &mut FlagPipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _bounds: &Rectangle,
        _viewport: &Viewport,
    ) {
        let frame = pipeline.frame;
        let Some(texture) = pipeline.texture(device, queue, &self.handle) else {
            return;
        };
        texture.used = frame;
        let index = pipeline.slot(device);
        // The only bytes sent per frame: 16.
        queue.write_buffer(
            &pipeline.slots[index].buffer,
            0,
            &uniform_bytes(self.uniform),
        );
        self.slot.store(index, Ordering::Release);
    }

    fn draw(&self, pipeline: &FlagPipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        if pipeline.broken {
            return false;
        }
        let index = self.slot.load(Ordering::Acquire);
        let (Some(slot), Some(texture)) = (
            pipeline.slots.get(index),
            pipeline.textures.get(&self.handle.id()),
        ) else {
            return true;
        };
        render_pass.set_pipeline(&pipeline.pipeline);
        render_pass.set_bind_group(0, &texture.bind_group, &[]);
        render_pass.set_bind_group(1, &slot.bind_group, &[]);
        render_pass.draw(0..4, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader parses and validates (naga, no GPU): on every platform, Windows included.
    #[test]
    fn the_shader_validates_without_a_gpu() {
        use wgpu::naga;
        let source = shader_source();
        assert!(
            !source.contains("{K1}") && !source.contains("{AMPLITUDE}"),
            "filled in"
        );
        let module = naga::front::wgsl::parse_str(&source).expect("WGSL parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("WGSL validates");
        for entry in ["vs_main", "fs_main", "fs_main_srgb"] {
            assert!(
                module.entry_points.iter().any(|point| point.name == entry),
                "{entry}"
            );
        }
    }

    #[test]
    fn the_hoist_stays_and_the_fly_moves() {
        for step in 0..40 {
            let t = step as f32 * 0.1;
            assert!(shape(0.0, t).abs() < 1e-6, "{t}");
        }
        let swing = (0..40)
            .map(|step| shape(1.0, step as f32 * 0.1))
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            });
        assert!(swing.1 - swing.0 > 0.8, "{swing:?}");
    }

    #[test]
    fn the_wave_stays_within_its_amplitude() {
        for i in 0..=100 {
            for step in 0..80 {
                let (u, t) = (i as f32 / 100.0, step as f32 * 0.05);
                assert!(shape(u, t).abs() <= 1.0 + 1e-5, "{u} {t}");
            }
        }
    }

    /// Whole cycles in the period: the frame at the end of the loop is its first.
    #[test]
    fn the_loop_is_seamless() {
        assert_eq!(C1.fract(), 0.0);
        assert_eq!(C2.fract(), 0.0);
        for i in 0..=20 {
            let u = i as f32 / 20.0;
            assert!((shape(u, 0.0) - shape(u, PERIOD)).abs() < 1e-4, "{u}");
            assert!((slope(u, 0.0) - slope(u, PERIOD)).abs() < 1e-3, "{u}");
        }
        assert!((uniform(PERIOD + 0.25, 1.0, GEOMETRY)[0] - 0.25).abs() < 1e-5);
        // The sheen too: before the part at the loop's start, past it at its end.
        assert!(sheen(0.5, 0.0) < 0.01 && sheen(0.5, PERIOD) < 0.01);
        assert!(sheen(0.5, PERIOD / 2.0) > 0.99);
    }

    const GEOMETRY: super::super::compose::Geometry = super::super::compose::Geometry {
        edge: 0.64,
        slant: 0.1,
        soft: 0.05,
        stripe: [0.05, 1.0],
    };

    #[test]
    fn slope_is_the_derivative_of_shape() {
        for i in 1..20 {
            for step in 0..10 {
                let (u, t) = (i as f32 / 20.0, step as f32 * 0.37);
                let h = 1e-3;
                let numeric = (shape(u + h, t) - shape(u - h, t)) / (2.0 * h);
                assert!((numeric - slope(u, t)).abs() < 0.02, "{u} {t}");
            }
        }
    }

    #[test]
    fn the_ramp_starts_from_the_still() {
        assert_eq!(ramp(0.0), 0.0);
        assert_eq!(ramp(RAMP), 1.0);
        assert_eq!(ramp(f32::NAN), 0.0);
        assert_eq!(
            uniform(0.0, 0.3, GEOMETRY),
            [0.0, 0.0, 0.3, 0.64, 0.1, 0.05, 0.05, 1.0]
        );
        // The only bytes sent per frame: 32.
        assert_eq!(uniform_bytes(uniform(1.0, 1.0, GEOMETRY)).len(), 32);
    }
}
