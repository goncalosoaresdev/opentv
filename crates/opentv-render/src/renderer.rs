use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glyphon::{
    Attrs, Buffer, Cache, Color as GlyphonColor, Family, FontSystem, Metrics, Resolution, Shaping,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Weight, Wrap,
};
use opentv_assets::{AssetBudget, AssetManager, AssetState, AssetStats};
use opentv_blade::{Color, FontWeight, TextAlign};
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, BindingType, BlendState,
    BufferAddress, BufferBindingType, BufferDescriptor, BufferUsages, Color as WgpuColor,
    ColorTargetState, ColorWrites, CommandEncoderDescriptor, CompositeAlphaMode, Device,
    DeviceDescriptor, Extent3d, FilterMode, FragmentState, Instance, InstanceDescriptor, LoadOp,
    MipmapFilterMode, MultisampleState, Operations, Origin3d, PipelineCompilationOptions,
    PipelineLayoutDescriptor, PresentMode, PrimitiveState, PrimitiveTopology, Queue,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor,
    RequestAdapterOptions, Sampler, SamplerBindingType, SamplerDescriptor, ShaderModuleDescriptor,
    ShaderSource, ShaderStages, Surface, SurfaceColorSpace, SurfaceConfiguration,
    TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureViewDescriptor,
    TextureViewDimension, VertexAttribute, VertexBufferLayout, VertexFormat, VertexState,
    VertexStepMode,
};
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::scene_collector::{FrameBatch, QuadInstance, TextItem};

/// Logical 1080p TV virtual canvas width & height.
pub const VIRTUAL_TV_WIDTH: f32 = 1920.0;
pub const VIRTUAL_TV_HEIGHT: f32 = 1080.0;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct BackdropUniforms {
    tint: [f32; 4],
    params: [f32; 4], // time, has_texture, img_aspect, view_aspect
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ImageUniforms {
    viewport: [f32; 4], // vw, vh, radius, opacity
    bounds: [f32; 4],   // x, y, w, h
    aspect: [f32; 4],   // img_aspect, box_aspect, 0, 0
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextCacheKey {
    text: String,
    font_size_q: u16,
    max_w_q: u16,
    weight: u8,
    align: u8,
    nowrap: bool,
}

struct CachedText {
    buffer: Buffer,
    last_used_frame: u64,
}

struct GpuImageEntry {
    _texture: Texture,
    uniform_buf: wgpu::Buffer,
    bind_group: BindGroup,
    aspect: f32,
    bytes: usize,
    last_used_frame: u64,
}

pub struct TvRenderer {
    instance: Instance,
    device: Device,
    queue: Queue,
    surface: Surface<'static>,
    surface_config: SurfaceConfiguration,

    // Off-thread anti-rot asset loader + strict GPU texture LRU cache
    assets: AssetManager,
    max_gpu_vram_bytes: usize,
    gpu_vram_used: usize,
    gpu_images: HashMap<String, GpuImageEntry>,
    image_pipeline: RenderPipeline,
    image_layout: BindGroupLayout,

    // Pass 0: Full-bleed ambient backdrop (live shader or loaded GPU wallpaper texture)
    backdrop_pipeline: RenderPipeline,
    backdrop_layout: BindGroupLayout,
    backdrop_uniform_buf: wgpu::Buffer,
    backdrop_sampler: Sampler,
    backdrop_bind_group: BindGroup,
    _backdrop_texture: Texture,
    loaded_backdrop_path: Option<String>,
    has_backdrop_texture: bool,
    backdrop_img_aspect: f32,
    smooth_tint: Color,
    start_time: Instant,

    // Pass 1: Instanced SDF Quads + Frosted Glass Pills + 4K Vector Icons + QR Modules
    quad_pipeline: RenderPipeline,
    uniform_buf: wgpu::Buffer,
    uniform_bind_group: BindGroup,
    instance_buf: wgpu::Buffer,
    instance_capacity: usize,

    // Pass 2 & 3: Cached 10-foot typography
    font_system: FontSystem,
    swash_cache: SwashCache,
    viewport: Viewport,
    atlas: TextAtlas,
    scene_text_renderer: TextRenderer,
    overlay_text_renderer: TextRenderer,
    text_cache: HashMap<TextCacheKey, CachedText>,
    frame_index: u64,

    // Keep Window last so Surface drops before Window
    window: Arc<Window>,
}

impl TvRenderer {
    pub fn new(window: Arc<Window>, event_loop: &ActiveEventLoop, budget: AssetBudget) -> Self {
        pollster::block_on(Self::new_async(window, event_loop, budget))
    }

    async fn new_async(
        window: Arc<Window>,
        event_loop: &ActiveEventLoop,
        budget: AssetBudget,
    ) -> Self {
        let max_gpu_vram_bytes = budget.max_vram_bytes;
        let assets = AssetManager::new(budget);

        let physical_size = window.inner_size();
        let width = physical_size.width.max(1);
        let height = physical_size.height.max(1);

        let instance = Instance::new(InstanceDescriptor::new_with_display_handle(Box::new(
            event_loop.owned_display_handle(),
        )));

        let surface = instance
            .create_surface(window.clone())
            .expect("Failed to create wgpu surface");

        let adapter = instance
            .request_adapter(&RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .expect("No suitable GPU adapter found");

        let (device, queue) = adapter
            .request_device(&DeviceDescriptor::default())
            .await
            .expect("Failed to request GPU device");

        let caps = surface.get_capabilities(&adapter);
        let swapchain_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(TextureFormat::Bgra8UnormSrgb);

        let surface_config = SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT,
            format: swapchain_format,
            width,
            height,
            present_mode: PresentMode::AutoVsync,
            alpha_mode: CompositeAlphaMode::Opaque,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &surface_config);

        // --- Backdrop Pipeline ---
        let backdrop_uniform_buf = device.create_buffer(&BufferDescriptor {
            label: Some("opentv-backdrop-uniforms"),
            size: std::mem::size_of::<BackdropUniforms>() as BufferAddress,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let backdrop_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("opentv-backdrop-sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let backdrop_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("opentv-backdrop-layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let dummy_tex = create_rgba_texture(&device, &queue, 1, 1, &[12, 12, 16, 255]);
        let backdrop_bind_group = make_tex_bind_group(
            &device,
            &backdrop_layout,
            &backdrop_uniform_buf,
            &dummy_tex,
            &backdrop_sampler,
        );

        let backdrop_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("opentv-backdrop-shader"),
            source: ShaderSource::Wgsl(include_str!("backdrop_shader.wgsl").into()),
        });

        let backdrop_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("opentv-backdrop-pipeline-layout"),
            bind_group_layouts: &[Some(&backdrop_layout)],
            immediate_size: 0,
        });

        let backdrop_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("opentv-backdrop-pipeline"),
            layout: Some(&backdrop_pipeline_layout),
            vertex: VertexState {
                module: &backdrop_shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(FragmentState {
                module: &backdrop_shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: swapchain_format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        // --- Rounded `<image>` Texture Pipeline ---
        let image_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("opentv-image-layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let image_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("opentv-image-shader"),
            source: ShaderSource::Wgsl(include_str!("image_shader.wgsl").into()),
        });

        let image_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("opentv-image-pipeline-layout"),
            bind_group_layouts: &[Some(&image_layout)],
            immediate_size: 0,
        });

        let image_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("opentv-image-pipeline"),
            layout: Some(&image_pipeline_layout),
            vertex: VertexState {
                module: &image_shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(FragmentState {
                module: &image_shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: swapchain_format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        // --- Quad / Glass / Vector Icon / QR Pipeline ---
        let uniforms = Uniforms {
            viewport: [VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT],
            _pad: [0.0, 0.0],
        };
        let uniform_buf = device.create_buffer(&BufferDescriptor {
            label: Some("opentv-uniforms"),
            size: std::mem::size_of::<Uniforms>() as BufferAddress,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("opentv-uniform-layout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("opentv-uniform-bg"),
            layout: &bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("opentv-sdf-shader"),
            source: ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("opentv-quad-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let instance_layout = VertexBufferLayout {
            array_stride: std::mem::size_of::<QuadInstance>() as BufferAddress,
            step_mode: VertexStepMode::Instance,
            attributes: &[
                VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: VertexFormat::Float32x4,
                },
                VertexAttribute {
                    offset: 16,
                    shader_location: 1,
                    format: VertexFormat::Float32x4,
                },
                VertexAttribute {
                    offset: 32,
                    shader_location: 2,
                    format: VertexFormat::Float32x4,
                },
                VertexAttribute {
                    offset: 48,
                    shader_location: 3,
                    format: VertexFormat::Float32x4,
                },
                VertexAttribute {
                    offset: 64,
                    shader_location: 4,
                    format: VertexFormat::Float32x4,
                },
                VertexAttribute {
                    offset: 80,
                    shader_location: 5,
                    format: VertexFormat::Float32x4,
                },
                VertexAttribute {
                    offset: 96,
                    shader_location: 6,
                    format: VertexFormat::Float32x4,
                },
            ],
        };

        let quad_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("opentv-sdf-quad-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[Some(instance_layout)],
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: swapchain_format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let initial_cap = 1024;
        let instance_buf = device.create_buffer(&BufferDescriptor {
            label: Some("opentv-quad-instances"),
            size: (initial_cap * std::mem::size_of::<QuadInstance>()) as BufferAddress,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(&device);
        let viewport = Viewport::new(&device, &cache);
        let mut atlas = TextAtlas::new(&device, &queue, &cache, swapchain_format);
        let scene_text_renderer =
            TextRenderer::new(&mut atlas, &device, MultisampleState::default(), None);
        let overlay_text_renderer =
            TextRenderer::new(&mut atlas, &device, MultisampleState::default(), None);

        Self {
            instance,
            device,
            queue,
            surface,
            surface_config,
            assets,
            max_gpu_vram_bytes,
            gpu_vram_used: 0,
            gpu_images: HashMap::new(),
            image_pipeline,
            image_layout,
            backdrop_pipeline,
            backdrop_layout,
            backdrop_uniform_buf,
            backdrop_sampler,
            backdrop_bind_group,
            _backdrop_texture: dummy_tex,
            loaded_backdrop_path: None,
            has_backdrop_texture: false,
            backdrop_img_aspect: 16.0 / 9.0,
            smooth_tint: Color::from_rgb_u8(185, 28, 28),
            start_time: Instant::now(),
            quad_pipeline,
            uniform_buf,
            uniform_bind_group,
            instance_buf,
            instance_capacity: initial_cap,
            font_system,
            swash_cache,
            viewport,
            atlas,
            scene_text_renderer,
            overlay_text_renderer,
            text_cache: HashMap::with_capacity(256),
            frame_index: 0,
            window,
        }
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn asset_stats(&self) -> AssetStats {
        let mut st = self.assets.stats();
        st.used_bytes = st.used_bytes.max(self.gpu_vram_used);
        st.cached_count = st.cached_count.max(self.gpu_images.len());
        st
    }

    pub fn invalidate_asset(&mut self, src: &str) {
        self.assets.invalidate(src);
        if let Some(removed) = self.gpu_images.remove(src) {
            self.gpu_vram_used = self.gpu_vram_used.saturating_sub(removed.bytes);
        }
        if self.loaded_backdrop_path.as_deref() == Some(src) {
            self.loaded_backdrop_path = None;
            self.has_backdrop_texture = false;
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.surface.configure(&self.device, &self.surface_config);
        self.text_cache.clear();
    }

    fn sync_backdrop_texture(&mut self, requested: Option<&str>) {
        let Some(src) = requested.filter(|s| !s.is_empty()) else {
            self.loaded_backdrop_path = None;
            self.has_backdrop_texture = false;
            return;
        };

        if self.loaded_backdrop_path.as_deref() == Some(src) && self.has_backdrop_texture {
            return;
        }

        // Non-blocking off-thread load via AssetManager (supports both local files & URLs!)
        if let AssetState::Ready(img) = self.assets.request(src, 1920, 1080) {
            let tex =
                create_rgba_texture(&self.device, &self.queue, img.width, img.height, &img.rgba);
            self.backdrop_bind_group = make_tex_bind_group(
                &self.device,
                &self.backdrop_layout,
                &self.backdrop_uniform_buf,
                &tex,
                &self.backdrop_sampler,
            );
            self._backdrop_texture = tex;
            self.backdrop_img_aspect = img.width as f32 / img.height.max(1) as f32;
            self.loaded_backdrop_path = Some(src.to_string());
            self.has_backdrop_texture = true;
        }
    }

    fn prepare_images(&mut self, batch: &FrameBatch) -> Vec<String> {
        let mut ready_keys = Vec::new();
        for item in &batch.images {
            if let Some(entry) = self.gpu_images.get_mut(&item.src) {
                entry.last_used_frame = self.frame_index;
                let iu = ImageUniforms {
                    viewport: [
                        VIRTUAL_TV_WIDTH,
                        VIRTUAL_TV_HEIGHT,
                        item.radius,
                        item.opacity,
                    ],
                    bounds: [item.x, item.y, item.w, item.h],
                    aspect: [entry.aspect, item.w / item.h.max(1.0), 0.0, 0.0],
                };
                self.queue
                    .write_buffer(&entry.uniform_buf, 0, bytemuck::bytes_of(&iu));
                ready_keys.push(item.src.clone());
                continue;
            }

            if let AssetState::Ready(img) =
                self.assets
                    .request(&item.src, item.w.ceil() as u32, item.h.ceil() as u32)
            {
                let tex = create_rgba_texture(
                    &self.device,
                    &self.queue,
                    img.width,
                    img.height,
                    &img.rgba,
                );
                let uniform_buf = self.device.create_buffer(&BufferDescriptor {
                    label: Some("opentv-img-uniform"),
                    size: std::mem::size_of::<ImageUniforms>() as BufferAddress,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let aspect = img.width as f32 / img.height.max(1) as f32;
                let iu = ImageUniforms {
                    viewport: [
                        VIRTUAL_TV_WIDTH,
                        VIRTUAL_TV_HEIGHT,
                        item.radius,
                        item.opacity,
                    ],
                    bounds: [item.x, item.y, item.w, item.h],
                    aspect: [aspect, item.w / item.h.max(1.0), 0.0, 0.0],
                };
                self.queue
                    .write_buffer(&uniform_buf, 0, bytemuck::bytes_of(&iu));
                let bind_group = make_tex_bind_group(
                    &self.device,
                    &self.image_layout,
                    &uniform_buf,
                    &tex,
                    &self.backdrop_sampler,
                );
                let bytes = img.byte_len();
                self.gpu_vram_used += bytes;
                self.gpu_images.insert(
                    item.src.clone(),
                    GpuImageEntry {
                        _texture: tex,
                        uniform_buf,
                        bind_group,
                        aspect,
                        bytes,
                        last_used_frame: self.frame_index,
                    },
                );
                self.evict_gpu_vram();
                ready_keys.push(item.src.clone());
            }
        }
        ready_keys
    }

    fn evict_gpu_vram(&mut self) {
        while self.gpu_vram_used > self.max_gpu_vram_bytes && self.gpu_images.len() > 1 {
            let oldest = self
                .gpu_images
                .iter()
                .min_by_key(|(_, e)| e.last_used_frame)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                if let Some(removed) = self.gpu_images.remove(&k) {
                    self.gpu_vram_used = self.gpu_vram_used.saturating_sub(removed.bytes);
                }
            } else {
                break;
            }
        }
    }

    fn ensure_text_cached(
        &mut self,
        items: &[TextItem],
        scale_x: f32,
        scale_y: f32,
    ) -> Vec<TextCacheKey> {
        let frame_idx = self.frame_index;
        let mut keys = Vec::with_capacity(items.len());
        for item in items {
            let scaled_font = (item.font_size * scale_y).clamp(8.0, 140.0);
            let font_size_q = (scaled_font * 2.0).round() as u16;
            let max_w_px = (item.max_w * scale_x).max(16.0);
            let max_w_q = max_w_px.ceil() as u16;
            let weight_u8 = match item.weight {
                FontWeight::Normal => 0,
                FontWeight::Medium => 1,
                FontWeight::SemiBold => 2,
                FontWeight::Bold => 3,
            };
            let align_u8 = match item.align {
                TextAlign::Left => 0,
                TextAlign::Center => 1,
                TextAlign::Right => 2,
            };
            let key = TextCacheKey {
                text: item.text.clone(),
                font_size_q,
                max_w_q,
                weight: weight_u8,
                align: align_u8,
                nowrap: item.nowrap,
            };

            if let Some(entry) = self.text_cache.get_mut(&key) {
                entry.last_used_frame = frame_idx;
            } else {
                let q_font = (font_size_q as f32) * 0.5;
                let metrics = Metrics::new(q_font, q_font * 1.26);
                let mut buf = Buffer::new(&mut self.font_system, metrics);
                buf.set_wrap(if item.nowrap {
                    Wrap::None
                } else {
                    Wrap::WordOrGlyph
                });
                buf.set_size(
                    Some(max_w_q as f32),
                    Some((item.max_h * scale_y).max(q_font * 2.0)),
                );
                let weight = match item.weight {
                    FontWeight::Normal => Weight::NORMAL,
                    FontWeight::Medium => Weight::MEDIUM,
                    FontWeight::SemiBold => Weight::SEMIBOLD,
                    FontWeight::Bold => Weight::BOLD,
                };
                let shaping = if item.text.is_ascii() {
                    Shaping::Basic
                } else {
                    Shaping::Advanced
                };
                let align = match item.align {
                    TextAlign::Left => Some(glyphon::cosmic_text::Align::Left),
                    TextAlign::Center => Some(glyphon::cosmic_text::Align::Center),
                    TextAlign::Right => Some(glyphon::cosmic_text::Align::Right),
                };
                buf.set_text(
                    &item.text,
                    &Attrs::new().family(Family::SansSerif).weight(weight),
                    shaping,
                    align,
                );
                buf.shape_until_scroll(&mut self.font_system, false);
                self.text_cache.insert(
                    key.clone(),
                    CachedText {
                        buffer: buf,
                        last_used_frame: frame_idx,
                    },
                );
            }
            keys.push(key);
        }
        keys
    }

    pub fn render(&mut self, batch: &FrameBatch) {
        self.frame_index += 1;

        let phys_w = self.surface_config.width.max(1) as f32;
        let phys_h = self.surface_config.height.max(1) as f32;
        let scale_x = phys_w / VIRTUAL_TV_WIDTH;
        let scale_y = phys_h / VIRTUAL_TV_HEIGHT;

        self.sync_backdrop_texture(batch.backdrop_path.as_deref());
        self.smooth_tint = self.smooth_tint.lerp(batch.backdrop_tint, 0.08);
        let bu = BackdropUniforms {
            tint: self.smooth_tint.to_array(),
            params: [
                self.start_time.elapsed().as_secs_f32(),
                if self.has_backdrop_texture { 1.0 } else { 0.0 },
                self.backdrop_img_aspect,
                phys_w / phys_h,
            ],
        };
        self.queue
            .write_buffer(&self.backdrop_uniform_buf, 0, bytemuck::bytes_of(&bu));

        let ready_images = self.prepare_images(batch);

        let total_quads = batch.quads.len() + batch.overlay_quads.len();
        if total_quads > self.instance_capacity {
            self.instance_capacity = total_quads.next_power_of_two();
            self.instance_buf = self.device.create_buffer(&BufferDescriptor {
                label: Some("opentv-quad-instances"),
                size: (self.instance_capacity * std::mem::size_of::<QuadInstance>())
                    as BufferAddress,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }

        let scene_quad_count = batch.quads.len() as u32;
        let overlay_quad_count = batch.overlay_quads.len() as u32;
        if !batch.quads.is_empty() {
            self.queue
                .write_buffer(&self.instance_buf, 0, bytemuck::cast_slice(&batch.quads));
        }
        if !batch.overlay_quads.is_empty() {
            let byte_offset =
                (batch.quads.len() * std::mem::size_of::<QuadInstance>()) as BufferAddress;
            self.queue.write_buffer(
                &self.instance_buf,
                byte_offset,
                bytemuck::cast_slice(&batch.overlay_quads),
            );
        }

        self.viewport.update(
            &self.queue,
            Resolution {
                width: self.surface_config.width,
                height: self.surface_config.height,
            },
        );

        let scene_keys = self.ensure_text_cached(&batch.texts, scale_x, scale_y);
        let overlay_keys = self.ensure_text_cached(&batch.overlay_texts, scale_x, scale_y);

        let surf_w = self.surface_config.width as i32;
        let surf_h = self.surface_config.height as i32;

        {
            let scene_areas = build_text_areas(
                &batch.texts,
                &scene_keys,
                &self.text_cache,
                scale_x,
                scale_y,
                surf_w,
                surf_h,
            );
            let _ = self.scene_text_renderer.prepare(
                &self.device,
                &self.queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                scene_areas,
                &mut self.swash_cache,
            );
        }

        if !batch.overlay_texts.is_empty() {
            let overlay_areas = build_text_areas(
                &batch.overlay_texts,
                &overlay_keys,
                &self.text_cache,
                scale_x,
                scale_y,
                surf_w,
                surf_h,
            );
            let _ = self.overlay_text_renderer.prepare(
                &self.device,
                &self.queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                overlay_areas,
                &mut self.swash_cache,
            );
        }

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                self.window.request_redraw();
                return;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Suboptimal(_) => {
                self.surface.configure(&self.device, &self.surface_config);
                self.window.request_redraw();
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .expect("Recreate surface");
                self.surface.configure(&self.device, &self.surface_config);
                self.window.request_redraw();
                return;
            }
            wgpu::CurrentSurfaceTexture::Validation => return,
        };

        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("opentv-frame-encoder"),
            });

        let c = batch.clear_color;
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("opentv-main-pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(WgpuColor {
                            r: c.r as f64,
                            g: c.g as f64,
                            b: c.b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // Layer 0: Full-bleed Ambient Backdrop (Wallpaper Texture or Live Cinema Glow)
            pass.set_pipeline(&self.backdrop_pipeline);
            pass.set_bind_group(0, &self.backdrop_bind_group, &[]);
            pass.draw(0..4, 0..1);

            // Layer 1A: Scene Quads + Frosted Glass Pills + Vector Icons + QR Modules
            if scene_quad_count > 0 {
                pass.set_pipeline(&self.quad_pipeline);
                pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                pass.set_vertex_buffer(0, self.instance_buf.slice(..));
                pass.draw(0..4, 0..scene_quad_count);
            }

            // Layer 1B: Rounded `<image>` textures (VRAM-capped GPU LRU)
            if !ready_images.is_empty() {
                pass.set_pipeline(&self.image_pipeline);
                for key in &ready_images {
                    if let Some(entry) = self.gpu_images.get(key) {
                        pass.set_bind_group(0, &entry.bind_group, &[]);
                        pass.draw(0..4, 0..1);
                    }
                }
            }

            // Layer 1C: Main Scene 10-Foot Typography
            if !batch.texts.is_empty() {
                let _ = self
                    .scene_text_renderer
                    .render(&self.atlas, &self.viewport, &mut pass);
            }

            // Layer 2: Overlay / Inspector HUD
            if overlay_quad_count > 0 {
                pass.set_pipeline(&self.quad_pipeline);
                pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                pass.set_vertex_buffer(0, self.instance_buf.slice(..));
                pass.draw(
                    0..4,
                    scene_quad_count..(scene_quad_count + overlay_quad_count),
                );
            }
            if !batch.overlay_texts.is_empty() {
                let _ = self
                    .overlay_text_renderer
                    .render(&self.atlas, &self.viewport, &mut pass);
            }
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);

        if self.frame_index.is_multiple_of(180) {
            let cutoff = self.frame_index.saturating_sub(180);
            self.text_cache.retain(|_, v| v.last_used_frame >= cutoff);
            self.atlas.trim();
        }
        let _ = &self.uniform_buf;
    }
}

fn create_rgba_texture(
    device: &Device,
    queue: &Queue,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Texture {
    let size = Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let tex = device.create_texture(&TextureDescriptor {
        label: Some("opentv-rgba-tex"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8UnormSrgb,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        pixels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        size,
    );
    tex
}

fn make_tex_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    texture: &Texture,
    sampler: &Sampler,
) -> BindGroup {
    let view = texture.create_view(&TextureViewDescriptor::default());
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("opentv-tex-bg"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&view),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn build_text_areas<'a>(
    items: &[TextItem],
    keys: &[TextCacheKey],
    cache: &'a HashMap<TextCacheKey, CachedText>,
    scale_x: f32,
    scale_y: f32,
    surf_w: i32,
    surf_h: i32,
) -> Vec<TextArea<'a>> {
    items
        .iter()
        .zip(keys.iter())
        .filter_map(|(item, key)| {
            let entry = cache.get(key)?;
            let left = item.x * scale_x;
            let top = item.y * scale_y;
            let right = ((item.x + item.max_w + 16.0) * scale_x).ceil() as i32;
            let bottom = ((item.y + item.max_h + 16.0) * scale_y).ceil() as i32;
            let bounds = TextBounds {
                left: (left.floor() as i32).max(0),
                top: (top.floor() as i32).max(0),
                right: right.min(surf_w),
                bottom: bottom.min(surf_h),
            };
            if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
                return None;
            }
            Some(TextArea {
                buffer: &entry.buffer,
                left,
                top,
                scale: 1.0,
                bounds,
                default_color: GlyphonColor::rgba(
                    (item.color.r * 255.0) as u8,
                    (item.color.g * 255.0) as u8,
                    (item.color.b * 255.0) as u8,
                    (item.color.a * 255.0) as u8,
                ),
                custom_glyphs: &[],
            })
        })
        .collect()
}
