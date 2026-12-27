//! What is behind a popup, blurred, as a CSS theme's `backdrop-filter` asks (`glass.wgsl`).
//!
//! A widget cannot read what the window shows under it. So when a popup is about to be drawn, the
//! window's renderer first draws what it holds up to there into a texture ([`beneath`]), which is
//! blurred and drawn under the popup. The window is then drawn once more for each such popup and
//! frame. It needs the window's GPU device, which a primitive only learns while a frame is
//! prepared: [`get_ready`] asks for it ahead of the first popup.
//!
//! Without a GPU, or before the device is known, the popup gets the denser background of
//! [`Skin::surface`](crate::theme::Skin::surface) instead.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use flaxative_core::theme_css::{Filter, Part, States};
use iced::advanced::renderer::Renderer as _;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::theme::Base as _;
use iced::widget::Container;
use iced::widget::shader::{self, Viewport};
use iced::{Color, Event, Length, Rectangle, Size, Vector, border, mouse, wgpu, window};

use super::flag_banner::wave::scoped;
use super::video::draw_primitive;
use crate::Element;
use crate::theme::Theme;
use crate::theme::skin::{border_of, over_glass};

const LABEL: Option<&str> = Some("fluxer glass");

/// A wider blur than this many pixels is made of fewer, larger ones.
const DEVIATION: f32 = 4.0;
const MOST_REDUCED: f32 = 16.0;

/// The box of a popup, over what is behind it as the theme blurs it.
pub trait OnGlass<'a, Message> {
    /// The box is the popup `part`, whose corners are `native` where the theme does not say.
    fn on_glass(self, part: Part, native: impl Into<border::Radius>) -> Element<'a, Message>;
}

impl<'a, Message: 'a> OnGlass<'a, Message> for Container<'a, Message, Theme> {
    fn on_glass(self, part: Part, native: impl Into<border::Radius>) -> Element<'a, Message> {
        Element::new(Glass {
            part,
            native: native.into(),
            content: self.into(),
        })
    }
}

/// Learns the window's GPU device in this frame, for popups of the next ones.
pub(crate) fn get_ready(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    viewport: &Rectangle,
) {
    let corner = Rectangle::new(viewport.position(), Size::new(1.0, 1.0));
    mark(renderer, theme, style, corner, viewport);
}

/// Has the next frame that is prepared say where in the window `bounds` are.
fn mark(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    bounds: Rectangle,
    viewport: &Rectangle,
) {
    if matches!(renderer, iced::Renderer::Primary(_)) {
        renderer.with_layer(*viewport, |renderer| {
            draw_primitive(renderer, theme, style, Drawn::Mark, bounds, viewport);
        });
    }
}

/// Forgets the device: another renderer draws on this thread from now on, or none does.
pub(crate) fn forget_device() {
    // While the thread ends, there may be nothing left to forget.
    let _ = GPU.try_with(|gpu| gpu.take());
}

struct Glass<'a, Message> {
    part: Part,
    native: border::Radius,
    content: Element<'a, Message>,
}

#[derive(Default)]
struct State {
    pane: RefCell<Option<Pane>>,
    /// The next frame may have been drawn for the window as it was before.
    unsettled: bool,
}

impl<Message> Glass<'_, Message> {
    fn filter(&self, theme: &Theme) -> Option<Filter> {
        theme
            .skin()?
            .style(self.part, States::NONE)
            .backdrop_filter
            .filter(|filter| *filter != Filter::NONE)
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Glass<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            unsettled: true,
            ..State::default()
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Window(event) = event {
            let state = tree.state.downcast_mut::<State>();
            match event {
                window::Event::Resized(_) | window::Event::Rescaled(_) => state.unsettled = true,
                window::Event::RedrawRequested(_) if std::mem::take(&mut state.unsettled) => {
                    let blurs = self.filter(&crate::theme::view_theme()).is_some();
                    if blurs && matches!(renderer, iced::Renderer::Primary(_)) {
                        shell.request_redraw();
                    }
                }
                _ => {}
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let content = |renderer: &mut iced::Renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        };
        let bounds = layout.bounds();
        let Some(filter) = self.filter(theme) else {
            state.pane.take();
            return content(renderer);
        };
        // One more pixel around: the shader finds the edge itself.
        let Some(dest) = bounds.expand(1.0).intersection(viewport) else {
            return content(renderer);
        };
        // Iced tooltips draw with Size::INFINITE. Never pass that sentinel
        // to the GPU scissor for either the blur or its foreground text.
        let viewport = if viewport.width.is_finite() && viewport.height.is_finite() {
            viewport
        } else {
            &dest
        };
        mark(renderer, theme, style, bounds, viewport);
        let look = Look {
            corners: border_of(theme, self.part, border::rounded(self.native)).radius,
            filter,
        };
        let canvas = theme.base().background_color;
        let Some(shown) = show(renderer, &mut state.pane.borrow_mut(), look, canvas) else {
            return content(renderer);
        };
        renderer.with_layer(*viewport, |renderer| {
            draw_primitive(renderer, theme, style, shown, dest, viewport);
        });
        renderer.with_layer(*viewport, |renderer| {
            over_glass(self.part, || content(renderer));
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

thread_local! {
    /// The device of the window this thread draws.
    static GPU: RefCell<Option<Gpu>> = const { RefCell::new(None) };
}

/// The device, as the last frame left it. Cloning one of wgpu's handles copies nothing.
#[derive(Clone)]
struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    viewport: Viewport,
    /// Where the last [`mark`] of the frame is. A popup may float off its layout, which only the
    /// prepared frame tells.
    marked: Option<Rectangle>,
    /// `None` where something could not be made on this GPU: nothing is blurred.
    tools: Option<Tools>,
    beneath: Weak<Beneath>,
}

#[derive(Clone)]
struct Tools {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    shrink: wgpu::RenderPipeline,
    across: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
}

/// The window up to a popup. The popups drawn in a frame share it, one after the other.
struct Beneath {
    size: Size<u32>,
    target: wgpu::TextureView,
    /// Its colours as they are stored.
    source: wgpu::TextureView,
}

/// What one popup keeps between frames.
struct Pane {
    beneath: Rc<Beneath>,
    size: Size<u32>,
    values: wgpu::Buffer,
    /// What each pass draws into, with what it reads.
    passes: [(wgpu::TextureView, wgpu::BindGroup); 3],
    shown: wgpu::BindGroup,
}

#[derive(Clone, Copy)]
struct Look {
    corners: border::Radius,
    filter: Filter,
}

/// Blurs what `renderer` has drawn so far under the popup just [`mark`]ed, and gives what draws it
/// there.
fn show(
    renderer: &mut iced::Renderer,
    pane: &mut Option<Pane>,
    look: Look,
    canvas: Color,
) -> Option<Drawn> {
    let iced::Renderer::Primary(renderer) = renderer else {
        return None;
    };
    // The frame prepared below learns the device again, so it is not borrowed meanwhile.
    let gpu = GPU.with_borrow(Clone::clone)?;
    let tools = gpu.tools.as_ref()?;
    let beneath = beneath(&gpu)?;
    renderer.present(Some(canvas), gpu.format, &beneath.target, &gpu.viewport);
    let bounds = GPU.with_borrow_mut(|gpu| gpu.as_mut()?.marked.take())?;
    let values = Values::of(look, bounds, gpu.viewport.scale_factor(), beneath.size)?;
    if pane
        .as_ref()
        .is_none_or(|pane| pane.size != values.size || !Rc::ptr_eq(&pane.beneath, &beneath))
    {
        let (made, error) = scoped(&gpu.device, || {
            Pane::new(&gpu.device, tools, beneath, values.size)
        });
        if error.is_some() {
            GPU.with_borrow_mut(|gpu| gpu.as_mut().map(|gpu| gpu.tools.take()));
            return None;
        }
        *pane = Some(made);
    }
    let pane = pane.as_ref()?;
    gpu.queue.write_buffer(&pane.values, 0, &values.bytes());
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: LABEL });
    let pipelines = [&tools.shrink, &tools.across, &tools.down];
    for (pipeline, (target, source)) in pipelines.into_iter().zip(&pane.passes) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: LABEL,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..4, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
    Some(Drawn::Pane {
        pipeline: tools.show.clone(),
        source: pane.shown.clone(),
    })
}

/// The texture for the window up to a popup, as large as the window.
fn beneath(gpu: &Gpu) -> Option<Rc<Beneath>> {
    let size = gpu.viewport.physical_size();
    if let Some(beneath) = gpu.beneath.upgrade().filter(|beneath| beneath.size == size) {
        return Some(beneath);
    }
    let stored = gpu.format.remove_srgb_suffix();
    let (texture, error) = scoped(&gpu.device, || {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: LABEL,
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: gpu.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[stored],
        })
    });
    let made = Rc::new(Beneath {
        size,
        target: texture.create_view(&wgpu::TextureViewDescriptor::default()),
        source: texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(stored),
            ..wgpu::TextureViewDescriptor::default()
        }),
    });
    let broken = error.is_some();
    GPU.with_borrow_mut(|gpu| {
        if let Some(gpu) = gpu {
            gpu.beneath = Rc::downgrade(&made);
            gpu.tools.take_if(|_| broken);
        }
    });
    (!broken).then_some(made)
}

const fn extent(size: Size<u32>) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size.width,
        height: size.height,
        depth_or_array_layers: 1,
    }
}

/// The shader's `Pane`: twelve `f32`.
const VALUES_BYTES: u64 = 48;

#[derive(Debug, PartialEq)]
struct Values {
    /// Left, top, right and bottom in the window's pixels.
    area: [f32; 4],
    corners: [f32; 4],
    reduced: f32,
    deviation: f32,
    brightness: f32,
    /// Of the picture that is blurred.
    size: Size<u32>,
}

impl Values {
    /// `None` where nothing of the popup is in the window.
    fn of(look: Look, bounds: Rectangle, scale: f32, window: Size<u32>) -> Option<Self> {
        let Rectangle {
            x,
            y,
            width,
            height,
        } = bounds * scale;
        let area = [x, y, x + width, y + height];
        let radius = look.corners * scale;
        let wanted = look.filter.blur * scale;
        let reduced = (wanted / DEVIATION).floor().clamp(1.0, MOST_REDUCED);
        // Averaging pixels and drawing them larger again blurs a little by itself.
        let own = if reduced > 1.0 {
            (reduced * reduced - 1.0) / 12.0 + reduced * reduced / 6.0
        } else {
            0.0
        };
        let deviation = (wanted * wanted - own).sqrt() / reduced;
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a window's sides are far below 2^24, and the share of one is positive"
        )]
        let side = |start: f32, end: f32, window: u32| {
            let covered = end.ceil().min(window as f32) - start.floor().max(0.0);
            (covered >= 1.0).then(|| (covered / reduced).ceil() as u32)
        };
        Some(Self {
            size: Size::new(
                side(area[0], area[2], window.width)?,
                side(area[1], area[3], window.height)?,
            ),
            area,
            corners: [
                radius.top_left,
                radius.top_right,
                radius.bottom_right,
                radius.bottom_left,
            ],
            reduced,
            // Far wider, and each pixel would take too many samples.
            deviation: deviation.clamp(0.1, 32.0),
            brightness: look.filter.brightness,
        })
    }

    fn bytes(&self) -> [u8; VALUES_BYTES as usize] {
        let rest = [self.reduced, self.deviation, self.brightness, 0.0];
        let values = self.area.into_iter().chain(self.corners).chain(rest);
        let mut bytes = [0; VALUES_BYTES as usize];
        for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *chunk = value.to_ne_bytes();
        }
        bytes
    }
}

/// What is blurred is kept as it is stored in the window, whose format may order the channels
/// otherwise.
const BLURRED: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Pane {
    fn new(device: &wgpu::Device, tools: &Tools, beneath: Rc<Beneath>, size: Size<u32>) -> Self {
        let values = device.create_buffer(&wgpu::BufferDescriptor {
            label: LABEL,
            size: VALUES_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let texture = || {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: LABEL,
                    size: extent(size),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: BLURRED,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let reading = |source: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: LABEL,
                layout: &tools.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&tools.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: values.as_entire_binding(),
                    },
                ],
            })
        };
        let (one, other) = (texture(), texture());
        Self {
            passes: [
                (one.clone(), reading(&beneath.source)),
                (other.clone(), reading(&one)),
                (one.clone(), reading(&other)),
            ],
            shown: reading(&one),
            size,
            values,
            beneath,
        }
    }
}

impl Tools {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: LABEL,
            source: wgpu::ShaderSource::Wgsl(include_str!("glass.wgsl").into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: LABEL,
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
                        min_binding_size: wgpu::BufferSize::new(VALUES_BYTES),
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: LABEL,
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = |entry, format, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: LABEL,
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
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let show = if format.is_srgb() {
            "fs_show_srgb"
        } else {
            "fs_show"
        };
        Self {
            shrink: pipeline("fs_shrink", BLURRED, None),
            across: pipeline("fs_across", BLURRED, None),
            down: pipeline("fs_down", BLURRED, None),
            show: pipeline(show, format, Some(wgpu::BlendState::ALPHA_BLENDING)),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: LABEL,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..wgpu::SamplerDescriptor::default()
            }),
            layout,
        }
    }
}

#[derive(Debug, Clone)]
enum Drawn {
    /// Nothing is seen of it: it learns the device, and where it is in the window.
    Mark,
    Pane {
        pipeline: wgpu::RenderPipeline,
        source: wgpu::BindGroup,
    },
}

impl<M> shader::Program<M> for Drawn {
    type State = ();
    type Primitive = Self;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> Self {
        self.clone()
    }
}

struct Window(wgpu::TextureFormat);

impl shader::Pipeline for Window {
    fn new(_device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        Self(format)
    }
}

impl shader::Primitive for Drawn {
    type Pipeline = Window;

    fn prepare(
        &self,
        window: &mut Window,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        if matches!(self, Self::Pane { .. }) {
            return;
        }
        GPU.with_borrow_mut(|gpu| {
            if gpu.as_ref().is_none_or(|gpu| gpu.device != *device) {
                let (tools, error) = scoped(device, || Tools::new(device, window.0));
                *gpu = Some(Gpu {
                    device: device.clone(),
                    queue: queue.clone(),
                    format: window.0,
                    viewport: viewport.clone(),
                    marked: None,
                    tools: error.is_none().then_some(tools),
                    beneath: Weak::new(),
                });
            }
            if let Some(gpu) = gpu {
                gpu.viewport = viewport.clone();
                gpu.marked = Some(*bounds);
            }
        });
    }

    fn draw(&self, _window: &Window, pass: &mut wgpu::RenderPass<'_>) -> bool {
        if let Self::Pane { pipeline, source } = self {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, source, &[]);
            pass.draw(0..4, 0..1);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use iced::Point;

    use super::*;

    #[test]
    fn the_shader_validates_without_a_gpu() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("glass.wgsl")).expect("WGSL parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("WGSL validates");
        for entry in [
            "vs_main",
            "fs_shrink",
            "fs_across",
            "fs_down",
            "fs_show",
            "fs_show_srgb",
        ] {
            assert!(module.entry_points.iter().any(|point| point.name == entry));
        }
    }

    #[test]
    fn a_wide_blur_is_made_of_fewer_pixels() {
        let window = Size::new(1000, 500);
        let values = |bounds, blur, scale| {
            let look = Look {
                corners: 4.0.into(),
                filter: Filter {
                    blur,
                    ..Filter::NONE
                },
            };
            Values::of(look, bounds, scale, window)
        };
        let bounds = Rectangle::new(Point::new(100.5, 40.0), Size::new(200.0, 100.0));
        let small = values(bounds, 2.0, 1.0).unwrap();
        assert_eq!((small.reduced, small.size), (1.0, Size::new(201, 100)));
        assert!((small.deviation - 2.0).abs() < 1e-4);
        let wide = values(bounds, 8.0, 2.0).unwrap();
        assert_eq!((wide.reduced, wide.size), (4.0, Size::new(100, 50)));
        assert_eq!(wide.corners, [8.0; 4]);
        assert!((3.8..4.0).contains(&wide.deviation), "{}", wide.deviation);
        // Only what the window shows of it.
        let past = Rectangle::new(Point::new(-50.0, 450.0), Size::new(200.0, 100.0));
        assert_eq!(values(past, 2.0, 1.0).unwrap().size, Size::new(150, 50));
        assert_eq!(values(past, 2.0, 2.0), None);
    }
}
