//! Vulkan GPU presenter and offscreen render pipeline via `wgpu` (`Backends::VULKAN`,
//! strictly zero DirectX, zero `unsafe` code).

use std::sync::Arc;

use anyhow::{Context, Result};
use winit::window::Window;

use crate::renderer::FrameBuffer;

/// Selected presentation backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderBackend {
    /// Vulkan GPU pipeline via `wgpu` (`Backends::VULKAN` only, zero DirectX).
    #[default]
    Vulkan,
    /// Pure CPU `softbuffer` presenter fallback.
    Cpu,
}

const PRESENT_WGSL: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 2.0),
        vec2<f32>(2.0, 0.0),
        vec2<f32>(0.0, 0.0)
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
    out.uv = uvs[idx];
    return out;
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> uv_rect: vec4<f32>;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = uv_rect.xy + in.uv * uv_rect.zw;
    return textureSample(src_tex, src_sampler, uv);
}

// FSR 1.0 RCAS (Robust Contrast-Adaptive Sharpening) for Enhanced GPU map presentation.
// Samples subpixel-shifted map UVs and sharpens sprite micro-contrast without halos.
@fragment
fn fs_rcas(in: VsOut) -> @location(0) vec4<f32> {
    let uv = uv_rect.xy + in.uv * uv_rect.zw;
    let dims = vec2<f32>(textureDimensions(src_tex, 0));
    let texel = vec2<f32>(1.0 / max(dims.x, 1.0), 1.0 / max(dims.y, 1.0));

    let e = textureSample(src_tex, src_sampler, uv).rgb;
    let b = textureSample(src_tex, src_sampler, uv + vec2<f32>(0.0, -texel.y)).rgb;
    let d = textureSample(src_tex, src_sampler, uv + vec2<f32>(-texel.x, 0.0)).rgb;
    let f = textureSample(src_tex, src_sampler, uv + vec2<f32>(texel.x, 0.0)).rgb;
    let h = textureSample(src_tex, src_sampler, uv + vec2<f32>(0.0, texel.y)).rgb;

    let l_b = dot(b, vec3<f32>(0.299, 0.587, 0.114));
    let l_d = dot(d, vec3<f32>(0.299, 0.587, 0.114));
    let l_e = dot(e, vec3<f32>(0.299, 0.587, 0.114));
    let l_f = dot(f, vec3<f32>(0.299, 0.587, 0.114));
    let l_h = dot(h, vec3<f32>(0.299, 0.587, 0.114));

    let mn4 = min(min(l_b, l_d), min(l_f, l_h));
    let mx4 = max(max(l_b, l_d), max(l_f, l_h));
    let hit_min = min(mn4, l_e) / max(4.0 * mx4, 1e-4);
    let hit_max = (1.0 - max(mx4, l_e)) / max(4.0 * mn4 - 4.0, -1e-4);
    let lobe = max(-0.20, min(0.0, max(-hit_min, hit_max)));
    let w = lobe * 0.75;
    let num = (b + d + f + h) * w + e;
    let denom = 1.0 + 4.0 * w;
    return vec4<f32>(clamp(num / max(denom, 1e-4), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

fn uv_rect_bytes(r: [f32; 4]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, v) in r.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// GPU viewport destination and normalized subpixel UV crop for the 2-pass map + UI compositor.
#[derive(Debug, Clone, Copy)]
pub struct MapCompositeSpec {
    pub dst_x: f32,
    pub dst_y: f32,
    pub dst_w: f32,
    pub dst_h: f32,
    /// Normalized `[u0, v0, u_span, v_span]` inside `map_fb`.
    pub uv_rect: [f32; 4],
}

struct GpuCore {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    pipeline_rcas: wgpu::RenderPipeline,
    pipeline_ui_alpha: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler_nearest: wgpu::Sampler,
    sampler_linear: wgpu::Sampler,
    full_uv_buf: wgpu::Buffer,
    map_uv_buf: wgpu::Buffer,
    src_tex: Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>,
    bind_group_nearest: Option<wgpu::BindGroup>,
    bind_group_linear: Option<wgpu::BindGroup>,
    map_tex: Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>,
    map_bind_group: Option<wgpu::BindGroup>,
    adapter_name: String,
    format: wgpu::TextureFormat,
}

impl GpuCore {
    fn new(
        adapter: &wgpu::Adapter,
        format: wgpu::TextureFormat,
    ) -> Result<Self> {
        let info = adapter.get_info();
        let adapter_name = format!("{} ({:?})", info.name, info.backend);
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("tibia-vulkan-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .context("failed to request Vulkan device")?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tibia-present-wgsl"),
            source: wgpu::ShaderSource::Wgsl(PRESENT_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tibia-present-bgl"),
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
            ],
        });

        let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tibia-present-layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tibia-present-pipeline"),
            layout: Some(&pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let pipeline_rcas = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tibia-present-rcas-pipeline"),
            layout: Some(&pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_rcas"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let pipeline_ui_alpha = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tibia-present-ui-alpha-pipeline"),
            layout: Some(&pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tibia-sampler-nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tibia-sampler-linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let full_uv_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tibia-full-uv"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&full_uv_buf, 0, &uv_rect_bytes([0.0, 0.0, 1.0, 1.0]));

        let map_uv_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tibia-map-uv"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&map_uv_buf, 0, &uv_rect_bytes([0.0, 0.0, 1.0, 1.0]));

        Ok(Self {
            device,
            queue,
            pipeline,
            pipeline_rcas,
            pipeline_ui_alpha,
            bind_group_layout,
            sampler_nearest,
            sampler_linear,
            full_uv_buf,
            map_uv_buf,
            src_tex: None,
            bind_group_nearest: None,
            bind_group_linear: None,
            map_tex: None,
            map_bind_group: None,
            adapter_name,
            format,
        })
    }

    fn upload_frame(&mut self, fb: &FrameBuffer) {
        let needs_alloc = self
            .src_tex
            .as_ref()
            .is_none_or(|(w, h, _, _)| *w != fb.width || *h != fb.height);
        if needs_alloc {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("tibia-fb-src"),
                size: wgpu::Extent3d {
                    width: fb.width.max(1),
                    height: fb.height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.bind_group_nearest = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tibia-bg-nearest"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler_nearest),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.full_uv_buf.as_entire_binding(),
                    },
                ],
            }));
            self.bind_group_linear = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tibia-bg-linear"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.full_uv_buf.as_entire_binding(),
                    },
                ],
            }));
            self.src_tex = Some((fb.width, fb.height, tex, view));
        }
        let (_, _, tex, _) = self.src_tex.as_ref().expect("texture allocated");
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &fb.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(fb.width * 4),
                rows_per_image: Some(fb.height),
            },
            wgpu::Extent3d {
                width: fb.width,
                height: fb.height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn upload_map_frame(&mut self, map_fb: &FrameBuffer, uv_rect: [f32; 4]) {
        let needs_alloc = self
            .map_tex
            .as_ref()
            .is_none_or(|(w, h, _, _)| *w != map_fb.width || *h != map_fb.height);
        if needs_alloc {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("tibia-map-src"),
                size: wgpu::Extent3d {
                    width: map_fb.width.max(1),
                    height: map_fb.height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.map_bind_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tibia-map-bg"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.map_uv_buf.as_entire_binding(),
                    },
                ],
            }));
            self.map_tex = Some((map_fb.width, map_fb.height, tex, view));
        }
        self.queue
            .write_buffer(&self.map_uv_buf, 0, &uv_rect_bytes(uv_rect));
        let (_, _, tex, _) = self.map_tex.as_ref().expect("map texture allocated");
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &map_fb.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(map_fb.width * 4),
                rows_per_image: Some(map_fb.height),
            },
            wgpu::Extent3d {
                width: map_fb.width,
                height: map_fb.height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn encode_composed_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        spec: MapCompositeSpec,
        win_w: f32,
        win_h: f32,
    ) {
        let map_bg = self.map_bind_group.as_ref().expect("map bg");
        let ui_bg = self.bind_group_nearest.as_ref().expect("ui bg");
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tibia-composed-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.06,
                        g: 0.07,
                        b: 0.09,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        if spec.dst_w > 0.0 && spec.dst_h > 0.0 {
            rpass.set_viewport(spec.dst_x, spec.dst_y, spec.dst_w, spec.dst_h, 0.0, 1.0);
            rpass.set_pipeline(&self.pipeline_rcas);
            rpass.set_bind_group(0, map_bg, &[]);
            rpass.draw(0..3, 0..1);
        }
        rpass.set_viewport(0.0, 0.0, win_w.max(1.0), win_h.max(1.0), 0.0, 1.0);
        rpass.set_pipeline(&self.pipeline_ui_alpha);
        rpass.set_bind_group(0, ui_bg, &[]);
        rpass.draw(0..3, 0..1);
    }

    fn encode_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        smooth: bool,
    ) {
        let bg = if smooth {
            self.bind_group_linear.as_ref().expect("linear bg")
        } else {
            self.bind_group_nearest.as_ref().expect("nearest bg")
        };
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tibia-present-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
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
        rpass.set_pipeline(if smooth {
            &self.pipeline_rcas
        } else {
            &self.pipeline
        });
        rpass.set_bind_group(0, bg, &[]);
        rpass.draw(0..3, 0..1);
    }
}

/// Windowed Vulkan swapchain presenter (`wgpu::Backends::VULKAN`).
pub struct VulkanSurfacePresenter {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    core: GpuCore,
}

impl VulkanSurfacePresenter {
    pub fn new(window: Arc<Window>) -> Result<Self> {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let surface = instance
            .create_surface(window)
            .context("failed to create Vulkan surface")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .context("no compatible Vulkan adapter found")?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .unwrap_or(wgpu::TextureFormat::Bgra8Unorm);

        let core = GpuCore::new(&adapter, format)?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: core.format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: caps
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&core.device, &config);
        Ok(Self {
            surface,
            config,
            core,
        })
    }

    #[must_use]
    pub fn adapter_name(&self) -> &str {
        &self.core.adapter_name
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if self.config.width != width || self.config.height != height {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.core.device, &self.config);
        }
    }

    pub fn present(&mut self, fb: &FrameBuffer, smooth: bool) -> Result<()> {
        if fb.width == 0 || fb.height == 0 {
            return Ok(());
        }
        self.core.upload_frame(fb);
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.core.device, &self.config);
                self.surface
                    .get_current_texture()
                    .context("surface still unavailable after reconfigure")?
            }
            Err(e) => return Err(anyhow::anyhow!("Vulkan swapchain error: {e:?}")),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .core
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tibia-present-encoder"),
            });
        self.core.encode_pass(&mut encoder, &view, smooth);
        self.core.queue.submit(Some(encoder.finish()));
        frame.present();
        Ok(())
    }

    pub fn present_composed(
        &mut self,
        map_fb: &FrameBuffer,
        ui_fb: &FrameBuffer,
        spec: MapCompositeSpec,
    ) -> Result<()> {
        if map_fb.width == 0 || map_fb.height == 0 || ui_fb.width == 0 || ui_fb.height == 0 {
            return Ok(());
        }
        self.core.upload_map_frame(map_fb, spec.uv_rect);
        self.core.upload_frame(ui_fb);
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.core.device, &self.config);
                self.surface
                    .get_current_texture()
                    .context("surface still unavailable after reconfigure")?
            }
            Err(e) => return Err(anyhow::anyhow!("Vulkan swapchain error: {e:?}")),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .core
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tibia-composed-encoder"),
            });
        self.core.encode_composed_pass(
            &mut encoder,
            &view,
            spec,
            self.config.width as f32,
            self.config.height as f32,
        );
        self.core.queue.submit(Some(encoder.finish()));
        frame.present();
        Ok(())
    }
}

/// Offscreen Vulkan WGSL render pipeline (runs on Mesa Lavapipe without X11/Wayland).
pub struct VulkanHeadlessPipeline {
    core: GpuCore,
}

impl VulkanHeadlessPipeline {
    pub fn new() -> Result<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .context("no Vulkan adapter available (ensure Vulkan ICD / Lavapipe is installed)")?;
        let core = GpuCore::new(&adapter, wgpu::TextureFormat::Rgba8Unorm)?;
        Ok(Self { core })
    }

    #[must_use]
    pub fn adapter_name(&self) -> &str {
        &self.core.adapter_name
    }

    pub fn render_offscreen(&mut self, fb: &FrameBuffer, smooth: bool) -> Result<FrameBuffer> {
        self.core.upload_frame(fb);
        let w = fb.width.max(1);
        let h = fb.height.max(1);
        let out_tex = self.core.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tibia-offscreen-out"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let unpadded_row = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_row = unpadded_row.div_ceil(align) * align;
        let staging = self.core.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tibia-offscreen-readback"),
            size: (padded_row as u64) * (h as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .core
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tibia-offscreen-encoder"),
            });
        self.core.encode_pass(&mut encoder, &out_view, smooth);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.core.queue.submit(Some(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.core.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .context("Vulkan readback channel closed")?
            .context("Vulkan staging buffer map failed")?;

        let mapped = slice.get_mapped_range();
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for row in 0..h as usize {
            let src_start = row * padded_row as usize;
            let dst_start = row * unpadded_row as usize;
            rgba[dst_start..dst_start + unpadded_row as usize]
                .copy_from_slice(&mapped[src_start..src_start + unpadded_row as usize]);
        }
        drop(mapped);
        staging.unmap();

        Ok(FrameBuffer {
            width: w,
            height: h,
            rgba,
        })
    }

    pub fn render_composed_offscreen(
        &mut self,
        map_fb: &FrameBuffer,
        ui_fb: &FrameBuffer,
        spec: MapCompositeSpec,
    ) -> Result<FrameBuffer> {
        self.core.upload_map_frame(map_fb, spec.uv_rect);
        self.core.upload_frame(ui_fb);
        let w = ui_fb.width.max(1);
        let h = ui_fb.height.max(1);
        let out_tex = self.core.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tibia-offscreen-composed-out"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let unpadded_row = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_row = unpadded_row.div_ceil(align) * align;
        let staging = self.core.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tibia-offscreen-composed-readback"),
            size: (padded_row as u64) * (h as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .core
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tibia-offscreen-composed-encoder"),
            });
        self.core
            .encode_composed_pass(&mut encoder, &out_view, spec, w as f32, h as f32);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.core.queue.submit(Some(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.core.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .context("Vulkan readback channel closed")?
            .context("Vulkan staging buffer map failed")?;

        let mapped = slice.get_mapped_range();
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for row in 0..h as usize {
            let src_start = row * padded_row as usize;
            let dst_start = row * unpadded_row as usize;
            rgba[dst_start..dst_start + unpadded_row as usize]
                .copy_from_slice(&mapped[src_start..src_start + unpadded_row as usize]);
        }
        drop(mapped);
        staging.unmap();

        Ok(FrameBuffer {
            width: w,
            height: h,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vulkan_headless_pipeline_executes_wgsl_pass() {
        let mut pipe = VulkanHeadlessPipeline::new().expect("Vulkan/Lavapipe adapter required");
        assert!(pipe.adapter_name().contains("Vulkan"));
        let mut src = FrameBuffer::new(64, 64, [12, 34, 56, 255]);
        src.fill_rect(10, 10, 20, 20, [200, 100, 50, 255]);
        let out = pipe.render_offscreen(&src, false).expect("render offscreen");
        assert_eq!(out.width, 64);
        assert_eq!(out.height, 64);
        let bg = &out.rgba[0..4];
        let fg_idx = (15 * 64 + 15) * 4;
        let fg = &out.rgba[fg_idx..fg_idx + 4];
        assert!((bg[0] as i32 - 12).abs() <= 2 && (bg[2] as i32 - 56).abs() <= 2);
        assert!((fg[0] as i32 - 200).abs() <= 2 && (fg[1] as i32 - 100).abs() <= 2);
    }

    #[test]
    fn vulkan_composed_two_pass_blends_ui_over_subpixel_map() {
        let mut pipe = VulkanHeadlessPipeline::new().expect("Vulkan/Lavapipe adapter required");
        let map = FrameBuffer::new(64, 64, [40, 120, 60, 255]);
        let mut ui = FrameBuffer::new(128, 96, [0, 0, 0, 0]);
        ui.fill_rect(96, 0, 32, 96, [24, 28, 36, 255]);
        let spec = MapCompositeSpec {
            dst_x: 0.0,
            dst_y: 0.0,
            dst_w: 96.0,
            dst_h: 96.0,
            uv_rect: [0.1, 0.1, 0.8, 0.8],
        };
        let out = pipe
            .render_composed_offscreen(&map, &ui, spec)
            .expect("render composed");
        // Left side shows GPU-scaled map.
        let m_idx = (48 * 128 + 48) * 4;
        assert!((out.rgba[m_idx + 1] as i32 - 120).abs() <= 4);
        // Right sidebar shows opaque UI overlay.
        let s_idx = (48 * 128 + 110) * 4;
        assert!((out.rgba[s_idx] as i32 - 24).abs() <= 2);
        assert!((out.rgba[s_idx + 2] as i32 - 36).abs() <= 2);
    }
}
