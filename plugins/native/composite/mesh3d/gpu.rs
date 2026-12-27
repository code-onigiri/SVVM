use super::Vertex;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Weak, mpsc};
use wgpu::util::DeviceExt;

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
// One draw's uniforms occupy 240 bytes; dynamic offsets must be aligned.
const UNIFORM_BYTES: usize = 256;
const UNIFORM_BINDING: u64 = 256;
const SHADOW_SIZE: u32 = 1024;
const MAX_TEXTURES: usize = 256;
const MAX_UVS: usize = 256;

const ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4];
const UV_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![3 => Float32x2];

const SHADER: &str = r#"
struct Uniforms {
    model: mat4x4<f32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    tint: vec4<f32>,
    // focal px, unlit, logical width, logical height
    view: vec4<f32>,
    light_vp: mat4x4<f32>,
    // metallic, roughness, ambient intensity, shadow strength
    material: vec4<f32>,
    // textured, shadow map valid, unused, unused
    flags: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var color_samp: sampler;
@group(2) @binding(0) var shadow_tex: texture_depth_2d;
@group(2) @binding(1) var shadow_samp: sampler_comparison;

struct In {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv: vec2<f32>,
};
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) world: vec3<f32>,
};

@vertex fn vs(v: In) -> Out {
    let world = (u.model * vec4<f32>(v.pos, 1.0)).xyz;
    // Camera sits at (0, 0, focal) looking down -Z; Z points toward the viewer.
    let focal = max(u.view.x, 1.0);
    let w = focal - world.z;
    // Homogeneous near-plane clipping, infinite far plane. World origin is canvas centre.
    var o: Out;
    o.pos = vec4<f32>(world.xy * (2.0 * focal) / u.view.zw, w - 1.0, w);
    o.normal = u.n0.xyz * v.normal.x + u.n1.xyz * v.normal.y + u.n2.xyz * v.normal.z;
    o.color = v.color;
    o.uv = v.uv;
    o.world = world;
    return o;
}

@vertex fn shadow_vs(v: In) -> @builtin(position) vec4<f32> {
    return u.light_vp * (u.model * vec4<f32>(v.pos, 1.0));
}

@fragment fn fs(v: Out) -> @location(0) vec4<f32> {
    var base = v.color.rgb * u.tint.rgb;
    var alpha = v.color.a * u.tint.a;
    if u.flags.x > 0.5 {
        let t = textureSampleLevel(color_tex, color_samp, v.uv, 0.0);
        base = base * t.rgb;
        alpha = alpha * t.a;
    }
    let a = clamp(alpha, 0.0, 1.0);
    if a == 0.0 { discard; }

    // Unlit must match the original tinted output exactly.
    var rgb = base;
    let unlit = clamp(u.view.y, 0.0, 1.0);
    if unlit < 1.0 {
        let nlen = length(v.normal);
        let n = select(vec3<f32>(0.0, 0.0, 1.0), v.normal / nlen, nlen > 1e-6);
        let light_dir = normalize(vec3<f32>(-0.4, 0.6, 0.7));
        let view_dir = normalize(vec3<f32>(0.0, 0.0, max(u.view.x, 1.0)) - v.world);
        let metallic = clamp(u.material.x, 0.0, 1.0);
        let roughness = clamp(u.material.y, 0.04, 1.0);
        let ndotl = max(dot(n, light_dir), 0.0);
        let ndotv = max(dot(n, view_dir), 0.001);
        let h = normalize(light_dir + view_dir);
        let ndoth = max(dot(n, h), 0.0);
        let vdoth = max(dot(view_dir, h), 0.0);

        // Cook-Torrance GGX.
        let a2 = roughness * roughness * roughness * roughness;
        let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
        let d = a2 / (3.14159265 * denom * denom + 1e-6);
        let k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
        let g = (ndotl / (ndotl * (1.0 - k) + k + 1e-6))
            * (ndotv / (ndotv * (1.0 - k) + k + 1e-6));
        let f0 = mix(vec3<f32>(0.04), base, metallic);
        let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vdoth, 5.0);
        let spec = (d * g) * fresnel / (4.0 * ndotl * ndotv + 1e-4);
        let diffuse = base * (1.0 - metallic) / 3.14159265;
        let radiance = 3.14159265;

        var shadow = 1.0;
        if u.flags.y > 0.5 && u.material.w > 0.0 {
            let lp = u.light_vp * vec4<f32>(v.world, 1.0);
            let uv = lp.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
            if uv.x > 0.0 && uv.x < 1.0 && uv.y > 0.0 && uv.y < 1.0 {
                let lit = textureSampleCompareLevel(shadow_tex, shadow_samp, uv, lp.z - 0.0015);
                shadow = mix(1.0, lit, clamp(u.material.w, 0.0, 1.0));
            }
        }

        let direct = (diffuse + spec) * radiance * ndotl * shadow;
        let ambient = base * clamp(u.material.z, 0.0, 1.0);
        let lit_rgb = direct + ambient;
        rgb = mix(lit_rgb, base, unlit);
    }
    // Premultiplied output; converted to straight RGBA after readback.
    return vec4<f32>(rgb * a, a);
}
"#;

pub(super) struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    meshes: HashMap<usize, MeshEntry>,
    uvs: HashMap<usize, UvEntry>,
    textures: HashMap<usize, TextureEntry>,
    white_bind: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    shadow_bind: wgpu::BindGroup,
    fallback_uv: wgpu::Buffer,
    fallback_uv_count: u32,
    target: Option<Target>,
    frame: u64,
}

struct MeshEntry {
    mesh: Weak<Vec<Vertex>>,
    buffer: wgpu::Buffer,
    count: u32,
    min: [f32; 3],
    max: [f32; 3],
}

struct UvEntry {
    uv: Weak<Vec<[f32; 2]>>,
    buffer: wgpu::Buffer,
}

struct TextureEntry {
    image: Weak<image::RgbaImage>,
    bind_group: wgpu::BindGroup,
    last_used: u64,
}

struct Target {
    width: u32,
    height: u32,
    stride: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    readback: wgpu::Buffer,
}

impl Target {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mesh3d color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mesh3d depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth.create_view(&Default::default());
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh3d readback"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            width,
            height,
            stride,
            texture,
            view,
            depth_view,
            readback,
        }
    }
}

impl Gpu {
    pub(super) fn new() -> Result<Self, String> {
        pollster::block_on(async {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN | wgpu::Backends::METAL,
                ..Default::default()
            });
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    force_fallback_adapter: false,
                    compatible_surface: None,
                })
                .await
                .map_err(|err| format!("mesh3d: no GPU adapter: {err}"))?;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("SVVM mesh3d renderer"),
                    ..Default::default()
                })
                .await
                .map_err(|err| format!("mesh3d: no GPU device: {err}"))?;
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
            let texture_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("mesh3d texture layout"),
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
            let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("mesh3d shadow layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                        count: None,
                    },
                ],
            });
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("mesh3d sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Nearest,
                ..Default::default()
            });
            let white_bind = upload_texture_bind_group(
                &device,
                &queue,
                &texture_layout,
                &sampler,
                1,
                1,
                &[255, 255, 255, 255],
                1,
            )
            .ok_or_else(|| "mesh3d: failed to create fallback texture".to_string())?;
            let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("mesh3d shadow"),
                size: wgpu::Extent3d {
                    width: SHADOW_SIZE,
                    height: SHADOW_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let shadow_view = shadow_texture.create_view(&Default::default());
            let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("mesh3d shadow sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                mipmap_filter: wgpu::FilterMode::Nearest,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            });
            let shadow_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mesh3d shadow bind"),
                layout: &shadow_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&shadow_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                    },
                ],
            });
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
            let vertex_buffers = [
                wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRS,
                },
                wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 2]>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &UV_ATTRS,
                },
            ];
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mesh3d"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: None,
                        bind_group_layouts: &[&layout, &texture_layout, &shadow_layout],
                        push_constant_ranges: &[],
                    }),
                ),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &vertex_buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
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
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            });
            let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mesh3d shadow"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: None,
                        bind_group_layouts: &[&layout],
                        push_constant_ranges: &[],
                    }),
                ),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("shadow_vs"),
                    compilation_options: Default::default(),
                    buffers: &vertex_buffers,
                },
                fragment: None,
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            });
            let fallback_uv = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh3d fallback uv"),
                contents: &[0u8; 8],
                usage: wgpu::BufferUsages::VERTEX,
            });
            Ok(Self {
                device,
                queue,
                pipeline,
                shadow_pipeline,
                layout,
                texture_layout,
                sampler,
                uniform: None,
                meshes: HashMap::new(),
                uvs: HashMap::new(),
                textures: HashMap::new(),
                white_bind,
                shadow_view,
                shadow_bind,
                fallback_uv,
                fallback_uv_count: 1,
                target: None,
                frame: 0,
            })
        })
    }

    pub(super) fn render(
        &mut self,
        width: u32,
        height: u32,
        draws: &[super::Draw],
    ) -> Result<Vec<u8>, String> {
        if width == 0 || height == 0 {
            return Ok(Vec::new());
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "mesh3d: target {width}x{height} exceeds GPU texture limit {limit}"
            ));
        }
        if draws.is_empty() {
            return Ok(vec![0; width as usize * height as usize * 4]);
        }

        // Drop buffers/textures for resources the caller no longer holds.
        self.meshes.retain(|_, entry| entry.mesh.strong_count() > 0);
        self.uvs.retain(|_, entry| entry.uv.strong_count() > 0);
        self.textures
            .retain(|_, entry| entry.image.strong_count() > 0);
        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;

        let Self {
            device,
            queue,
            pipeline,
            shadow_pipeline,
            layout,
            texture_layout,
            sampler,
            uniform,
            meshes,
            uvs,
            textures,
            white_bind,
            shadow_view,
            shadow_bind,
            fallback_uv,
            fallback_uv_count,
            target,
            frame: _,
        } = self;

        let mut mesh_keys = Vec::with_capacity(draws.len());
        for draw in draws {
            if draw.mesh.is_empty() {
                mesh_keys.push(None);
            } else {
                mesh_keys.push(Some(mesh_buffer(meshes, device, &draw.mesh)));
            }
        }

        let mut uv_keys = Vec::with_capacity(draws.len());
        let mut fallback_vertices = 0u32;
        for (i, draw) in draws.iter().enumerate() {
            if mesh_keys[i].is_none() {
                uv_keys.push(None);
                continue;
            }
            if draw.texture.is_some() && draw.uv.len() == draw.mesh.len() && !draw.uv.is_empty() {
                uv_keys.push(Some(uv_buffer(uvs, device, &draw.uv, &uv_keys)));
            } else {
                fallback_vertices = fallback_vertices.max(draw.mesh.len() as u32);
                uv_keys.push(None);
            }
        }
        if fallback_vertices > *fallback_uv_count {
            *fallback_uv = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh3d fallback uv"),
                size: u64::from(fallback_vertices) * 8,
                usage: wgpu::BufferUsages::VERTEX,
                mapped_at_creation: false,
            });
            *fallback_uv_count = fallback_vertices;
        }

        let max_dim = device.limits().max_texture_dimension_2d;
        let mut texture_keys = Vec::with_capacity(draws.len());
        for (i, draw) in draws.iter().enumerate() {
            let key = if mesh_keys[i].is_some() {
                draw.texture.as_ref().and_then(|image| {
                    texture_key(
                        textures,
                        device,
                        queue,
                        texture_layout,
                        sampler,
                        image,
                        frame,
                        max_dim,
                    )
                })
            } else {
                None
            };
            if key.is_none() && draw.texture.is_some() && mesh_keys[i].is_some() {
                return Err("3D texture size or count exceeds GPU limits".into());
            }
            texture_keys.push(key);
        }

        let mut shadow_casters = vec![false; draws.len()];
        let mut any_caster = false;
        for (i, draw) in draws.iter().enumerate() {
            if mesh_keys[i].is_some() && casts_shadow(draw) {
                shadow_casters[i] = true;
                any_caster = true;
            }
        }
        let light_vp = if any_caster {
            shadow_view_proj(meshes, &mesh_keys, draws, &shadow_casters)
        } else {
            None
        };
        let shadows = light_vp.is_some();
        let light_vp = light_vp.unwrap_or([0.; 16]);

        let logical = draws.first().map(|draw| draw.params[4]).unwrap_or([
            width as f32,
            height as f32,
            0.,
            0.,
        ]);
        let logical_w = if logical[0] > 0. {
            logical[0]
        } else {
            width as f32
        };
        let logical_h = if logical[1] > 0. {
            logical[1]
        } else {
            height as f32
        };

        let align = device.limits().min_uniform_buffer_offset_alignment.max(1) as usize;
        let stride = UNIFORM_BYTES.next_multiple_of(align);
        let total = stride * draws.len();
        let mut data = vec![0u8; total];
        for (i, draw) in draws.iter().enumerate() {
            let packed = pack_uniform(
                draw,
                logical_w,
                logical_h,
                light_vp,
                shadows,
                texture_keys[i].is_some(),
            );
            data[i * stride..i * stride + UNIFORM_BYTES]
                .copy_from_slice(bytemuck::cast_slice(&packed));
        }

        let bind_group = match uniform {
            Some((buffer, bind_group)) if buffer.size() >= total as u64 => {
                queue.write_buffer(buffer, 0, &data);
                &*bind_group
            }
            slot => {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh3d uniforms"),
                    contents: &data,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &buffer,
                            offset: 0,
                            size: NonZeroU64::new(UNIFORM_BINDING),
                        }),
                    }],
                });
                &slot.insert((buffer, bind_group)).1
            }
        };

        let target = match target {
            Some(target) if target.width == width && target.height == height => target,
            slot => slot.insert(Target::new(device, width, height)),
        };

        let mut encoder = device.create_command_encoder(&Default::default());
        if shadows {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mesh3d shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(shadow_pipeline);
            for (i, key) in mesh_keys.iter().enumerate() {
                if !shadow_casters[i] {
                    continue;
                }
                let Some(key) = key else { continue };
                let entry = &meshes[key];
                pass.set_vertex_buffer(0, entry.buffer.slice(..));
                let uv_slice = match uv_keys[i] {
                    Some(k) => uvs[&k].buffer.slice(..),
                    None => fallback_uv.slice(..),
                };
                pass.set_vertex_buffer(1, uv_slice);
                pass.set_bind_group(0, bind_group, &[(i * stride) as u32]);
                pass.draw(0..entry.count, 0..1);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(2, &*shadow_bind, &[]);
            for (i, key) in mesh_keys.iter().enumerate() {
                let Some(key) = key else { continue };
                let entry = &meshes[key];
                let tex_bind = match texture_keys[i] {
                    Some(k) => &textures[&k].bind_group,
                    None => &*white_bind,
                };
                pass.set_vertex_buffer(0, entry.buffer.slice(..));
                let uv_slice = match uv_keys[i] {
                    Some(k) => uvs[&k].buffer.slice(..),
                    None => fallback_uv.slice(..),
                };
                pass.set_vertex_buffer(1, uv_slice);
                pass.set_bind_group(0, bind_group, &[(i * stride) as u32]);
                pass.set_bind_group(1, tex_bind, &[]);
                pass.draw(0..entry.count, 0..1);
            }
        }
        encoder.copy_texture_to_buffer(
            target.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &target.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(target.stride),
                    rows_per_image: Some(height),
                },
            },
            target.texture.size(),
        );
        let submission = queue.submit([encoder.finish()]);

        let (tx, rx) = mpsc::channel();
        target
            .readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        if let Err(err) = device.poll(wgpu::PollType::WaitForSubmissionIndex(submission)) {
            target.readback.unmap();
            return Err(format!("mesh3d: GPU poll failed: {err:?}"));
        }
        match rx.recv() {
            Ok(Ok(())) => {}
            other => {
                target.readback.unmap();
                return Err(format!("mesh3d: readback map failed: {other:?}"));
            }
        }
        let pixels = {
            let mapped = target.readback.slice(..).get_mapped_range();
            straight_rgba(
                &mapped,
                target.stride as usize,
                width as usize,
                height as usize,
            )
        };
        target.readback.unmap();
        Ok(pixels)
    }
}

fn upload_texture_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
    data: &[u8],
    max_dim: u32,
) -> Option<wgpu::BindGroup> {
    if width == 0
        || height == 0
        || width > max_dim
        || height > max_dim
        || data.len()
            < (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4)
    {
        return None;
    }
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("mesh3d texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        data,
    );
    let view = texture.create_view(&Default::default());
    Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("mesh3d texture bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    }))
}

fn texture_key(
    textures: &mut HashMap<usize, TextureEntry>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    image: &Arc<image::RgbaImage>,
    frame: u64,
    max_dim: u32,
) -> Option<usize> {
    let ptr = Arc::as_ptr(image) as usize;
    if let Some(entry) = textures.get_mut(&ptr) {
        if entry.image.upgrade().is_some() {
            entry.last_used = frame;
            return Some(ptr);
        }
    }
    textures.remove(&ptr);
    if textures.len() >= MAX_TEXTURES {
        let victim = textures
            .iter()
            .filter(|(_, entry)| entry.last_used != frame)
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(&ptr, _)| ptr);
        match victim {
            Some(victim) => {
                textures.remove(&victim);
            }
            None => return None,
        }
    }
    let bind_group = upload_texture_bind_group(
        device,
        queue,
        layout,
        sampler,
        image.width(),
        image.height(),
        &image.as_raw()[..],
        max_dim,
    )?;
    textures.insert(
        ptr,
        TextureEntry {
            image: Arc::downgrade(image),
            bind_group,
            last_used: frame,
        },
    );
    Some(ptr)
}

fn mesh_buffer(
    meshes: &mut HashMap<usize, MeshEntry>,
    device: &wgpu::Device,
    mesh: &Arc<Vec<Vertex>>,
) -> usize {
    let ptr = Arc::as_ptr(mesh) as usize;
    // Weak entries pin allocation identities; a live Arc's immutable data never needs re-upload.
    meshes.entry(ptr).or_insert_with(|| {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for v in mesh.iter() {
            for i in 0..3 {
                min[i] = min[i].min(v[i]);
                max[i] = max[i].max(v[i]);
            }
        }
        MeshEntry {
            mesh: Arc::downgrade(mesh),
            buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh3d vertices"),
                contents: bytemuck::cast_slice(mesh.as_slice()),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            count: mesh.len() as u32,
            min,
            max,
        }
    });
    ptr
}

fn uv_buffer(
    uvs: &mut HashMap<usize, UvEntry>,
    device: &wgpu::Device,
    uv: &Arc<Vec<[f32; 2]>>,
    active: &[Option<usize>],
) -> usize {
    let ptr = Arc::as_ptr(uv) as usize;
    if !uvs.contains_key(&ptr) && uvs.len() >= MAX_UVS {
        let victim = uvs
            .keys()
            .copied()
            .find(|key| !active.contains(&Some(*key)));
        if let Some(victim) = victim {
            uvs.remove(&victim);
        }
    }
    uvs.entry(ptr).or_insert_with(|| UvEntry {
        uv: Arc::downgrade(uv),
        buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh3d uvs"),
            contents: bytemuck::cast_slice(uv.as_slice()),
            usage: wgpu::BufferUsages::VERTEX,
        }),
    });
    ptr
}

/// Rows of `Rz * Ry * Rx` (X, then Y, then Z).
fn rotation(x: f32, y: f32, z: f32) -> [[f32; 3]; 3] {
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

fn model_matrix(draw: &super::Draw) -> [f32; 16] {
    let p = &draw.params;
    let [wx, wy, wz, _] = p[0];
    let [sx, sy, sz, _] = p[1];
    let [rx, ry, rz, _] = p[2];
    let r = rotation(rx, ry, rz);
    let col = |j: usize| [r[0][j], r[1][j], r[2][j]];
    let (c0, c1, c2) = (col(0), col(1), col(2));
    let mut m = [0f32; 16];
    m[0..4].copy_from_slice(&[c0[0] * sx, c0[1] * sx, c0[2] * sx, 0.]);
    m[4..8].copy_from_slice(&[c1[0] * sy, c1[1] * sy, c1[2] * sy, 0.]);
    m[8..12].copy_from_slice(&[c2[0] * sz, c2[1] * sz, c2[2] * sz, 0.]);
    m[12..16].copy_from_slice(&[wx, wy, wz, 1.]);
    m
}

fn pack_uniform(
    draw: &super::Draw,
    logical_w: f32,
    logical_h: f32,
    light_vp: [f32; 16],
    shadows: bool,
    textured: bool,
) -> [f32; 64] {
    let p = &draw.params;
    let focal = p[0][3];
    let [sx, sy, sz, opacity] = p[1];
    let [rx, ry, rz, unlit] = p[2];
    let tint = p[3];
    let r = rotation(rx, ry, rz);
    let col = |j: usize| [r[0][j], r[1][j], r[2][j]];
    let (c0, c1, c2) = (col(0), col(1), col(2));
    let inv = |s: f32| if s.abs() > 1e-6 { 1.0 / s } else { 0.0 };

    let mut u = [0f32; 64];
    u[0..16].copy_from_slice(&model_matrix(draw));
    let i0 = inv(sx);
    let i1 = inv(sy);
    let i2 = inv(sz);
    u[16..20].copy_from_slice(&[c0[0] * i0, c0[1] * i0, c0[2] * i0, 0.]);
    u[20..24].copy_from_slice(&[c1[0] * i1, c1[1] * i1, c1[2] * i1, 0.]);
    u[24..28].copy_from_slice(&[c2[0] * i2, c2[1] * i2, c2[2] * i2, 0.]);
    u[28..32].copy_from_slice(&[tint[0], tint[1], tint[2], tint[3] * opacity]);
    u[32..36].copy_from_slice(&[focal, unlit, logical_w, logical_h]);
    u[36..52].copy_from_slice(&light_vp);
    u[52..56].copy_from_slice(&draw.material);
    u[56] = if textured { 1. } else { 0. };
    u[57] = if shadows { 1. } else { 0. };
    u
}

fn casts_shadow(draw: &super::Draw) -> bool {
    draw.material[3] > 0.0 && draw.params[2][3] < 1.0
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-12 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0., 0., 1.]
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// World-space orthographic light projection mapping the AABB into clip x/y [-1,1], z [0,1].
fn light_view_proj(min: [f32; 3], max: [f32; 3]) -> Option<[f32; 16]> {
    if !min.iter().chain(max.iter()).all(|v| v.is_finite()) {
        return None;
    }
    // Keep in sync with `light_dir` in the fragment shader.
    let light = normalize([-0.4, 0.6, 0.7]);
    let f = [-light[0], -light[1], -light[2]];
    let up = if f[1].abs() > 0.99 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let r = normalize(cross(up, f));
    let u = cross(f, r);
    let mut lmin = [f32::INFINITY; 3];
    let mut lmax = [f32::NEG_INFINITY; 3];
    for c in 0..8 {
        let p = [
            if c & 1 == 0 { min[0] } else { max[0] },
            if c & 2 == 0 { min[1] } else { max[1] },
            if c & 4 == 0 { min[2] } else { max[2] },
        ];
        let l = [dot(p, r), dot(p, u), dot(p, f)];
        for j in 0..3 {
            lmin[j] = lmin[j].min(l[j]);
            lmax[j] = lmax[j].max(l[j]);
        }
    }
    let extent = (0..3).map(|j| lmax[j] - lmin[j]).fold(0f32, f32::max);
    let pad = extent.max(1e-3) * 0.05 + 1e-3;
    let cx = (lmin[0] + lmax[0]) * 0.5;
    let cy = (lmin[1] + lmax[1]) * 0.5;
    let hx = ((lmax[0] - lmin[0]) * 0.5 + pad).max(1e-3);
    let hy = ((lmax[1] - lmin[1]) * 0.5 + pad).max(1e-3);
    let near = lmin[2] - pad;
    let far = lmax[2] + pad;
    let dz = (far - near).max(1e-4);
    let mut m = [0f32; 16];
    m[0] = r[0] / hx;
    m[4] = r[1] / hx;
    m[8] = r[2] / hx;
    m[12] = -cx / hx;
    m[1] = u[0] / hy;
    m[5] = u[1] / hy;
    m[9] = u[2] / hy;
    m[13] = -cy / hy;
    m[2] = f[0] / dz;
    m[6] = f[1] / dz;
    m[10] = f[2] / dz;
    m[14] = -near / dz;
    m[3] = 0.;
    m[7] = 0.;
    m[11] = 0.;
    m[15] = 1.;
    Some(m)
}

fn shadow_view_proj(
    meshes: &HashMap<usize, MeshEntry>,
    keys: &[Option<usize>],
    draws: &[super::Draw],
    casters: &[bool],
) -> Option<[f32; 16]> {
    let mut wmin = [f32::INFINITY; 3];
    let mut wmax = [f32::NEG_INFINITY; 3];
    let mut any = false;
    for (i, draw) in draws.iter().enumerate() {
        if !casters[i] {
            continue;
        }
        let Some(key) = keys[i] else { continue };
        let entry = &meshes[&key];
        let m = model_matrix(draw);
        for c in 0..8 {
            let x = if c & 1 == 0 {
                entry.min[0]
            } else {
                entry.max[0]
            };
            let y = if c & 2 == 0 {
                entry.min[1]
            } else {
                entry.max[1]
            };
            let z = if c & 4 == 0 {
                entry.min[2]
            } else {
                entry.max[2]
            };
            let p = [
                m[0] * x + m[4] * y + m[8] * z + m[12],
                m[1] * x + m[5] * y + m[9] * z + m[13],
                m[2] * x + m[6] * y + m[10] * z + m[14],
            ];
            if !p.iter().all(|v| v.is_finite()) {
                continue;
            }
            for j in 0..3 {
                wmin[j] = wmin[j].min(p[j]);
                wmax[j] = wmax[j].max(p[j]);
            }
            any = true;
        }
    }
    if !any {
        return None;
    }
    light_view_proj(wmin, wmax)
}

/// Strip row padding and unpremultiply the render target into straight RGBA8.
fn straight_rgba(mapped: &[u8], stride: usize, width: usize, height: usize) -> Vec<u8> {
    let row_bytes = width * 4;
    let mut out = Vec::with_capacity(row_bytes * height);
    for row in mapped.chunks_exact(stride).take(height) {
        for px in row[..row_bytes].chunks_exact(4) {
            let a = px[3];
            if a == 0 || a == 255 {
                out.extend_from_slice(px);
            } else {
                let inv =
                    |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
                out.extend_from_slice(&[inv(px[0]), inv(px[1]), inv(px[2]), a]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "{a} != {b}");
    }

    fn draw(material: [f32; 4], unlit: f32) -> super::super::Draw {
        super::super::Draw {
            mesh: Arc::new(Vec::new()),
            uv: Arc::new(Vec::new()),
            texture: None,
            material,
            params: [
                [10., 20., 30., 500.],
                [2., 4., 8., 0.5],
                [0., 0., 0., unlit],
                [1., 0.5, 0.25, 0.8],
                [640., 480., 0., 0.],
            ],
        }
    }

    #[test]
    fn rotation_xyz_is_intrinsic_x_then_y_then_z() {
        let r = rotation(0., 0., std::f32::consts::FRAC_PI_2);
        // +X rotates onto +Y.
        close(r[0][0], 0.);
        close(r[1][0], 1.);
        close(r[2][0], 0.);
        let r = rotation(std::f32::consts::FRAC_PI_2, 0., 0.);
        // +Y rotates onto +Z (toward viewer).
        close(r[0][1], 0.);
        close(r[1][1], 0.);
        close(r[2][1], 1.);
        let r = rotation(0., std::f32::consts::FRAC_PI_2, 0.);
        // +Z rotates onto +X.
        close(r[0][2], 1.);
        close(r[1][2], 0.);
        close(r[2][2], 0.);
    }

    #[test]
    fn uniform_packs_translation_scale_tint_and_material() {
        let draw = draw([0.2, 0.7, 0.3, 0.5], 0.);
        let light_vp: [f32; 16] = std::array::from_fn(|i| i as f32);
        let u = pack_uniform(&draw, 640., 480., light_vp, true, true);
        assert_eq!(&u[0..4], &[2., 0., 0., 0.]);
        assert_eq!(&u[4..8], &[0., 4., 0., 0.]);
        assert_eq!(&u[8..12], &[0., 0., 8., 0.]);
        assert_eq!(&u[12..16], &[10., 20., 30., 1.]);
        close(u[16], 0.5);
        close(u[21], 0.25);
        close(u[26], 0.125);
        assert_eq!(&u[28..32], &[1., 0.5, 0.25, 0.4]);
        assert_eq!(&u[32..36], &[500., 0., 640., 480.]);
        assert_eq!(&u[36..52], &light_vp);
        assert_eq!(&u[52..56], &[0.2, 0.7, 0.3, 0.5]);
        assert_eq!(&u[56..58], &[1., 1.]);
    }

    #[test]
    fn untextured_and_unshadowed_flags_are_zero() {
        let draw = draw([0., 0.65, 0.35, 0.], 1.);
        let u = pack_uniform(&draw, 640., 480., [0.; 16], false, false);
        assert_eq!(&u[56..58], &[0., 0.]);
    }

    #[test]
    fn shadow_only_requested_when_strength_and_lit() {
        assert!(casts_shadow(&draw([0., 0.65, 0.35, 1.], 0.)));
        assert!(!casts_shadow(&draw([0., 0.65, 0.35, 0.], 0.)));
        assert!(!casts_shadow(&draw([0., 0.65, 0.35, 1.], 1.)));
    }

    #[test]
    fn light_matrix_maps_bounds_into_unit_cube() {
        let min = [-100., -50., 0.];
        let max = [120., 80., 60.];
        let m = light_view_proj(min, max).unwrap();
        let xform = |p: [f32; 3]| {
            [
                m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
                m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
                m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
            ]
        };
        let mut near = f32::INFINITY;
        let mut far = f32::NEG_INFINITY;
        for c in 0..8 {
            let p = [
                if c & 1 == 0 { min[0] } else { max[0] },
                if c & 2 == 0 { min[1] } else { max[1] },
                if c & 4 == 0 { min[2] } else { max[2] },
            ];
            let q = xform(p);
            assert!(q[0] >= -1.0 - 1e-4 && q[0] <= 1.0 + 1e-4, "{q:?}");
            assert!(q[1] >= -1.0 - 1e-4 && q[1] <= 1.0 + 1e-4, "{q:?}");
            assert!(q[2] >= -1e-4 && q[2] <= 1.0 + 1e-4, "{q:?}");
            near = near.min(q[2]);
            far = far.max(q[2]);
        }
        assert!(near < far);
        // A point toward the light maps nearer than one away from it.
        let light = normalize([-0.4, 0.6, 0.7]);
        let toward = xform([light[0] * 100., light[1] * 100., light[2] * 100.]);
        let away = xform([-light[0] * 100., -light[1] * 100., -light[2] * 100.]);
        assert!(toward[2] < away[2]);
        assert!(light_view_proj([f32::NAN; 3], [1.; 3]).is_none());
    }

    #[test]
    fn straight_rgba_strips_padding_and_unpremultiplies() {
        // 1x2 image with 256-byte row stride; row 0 has a premultiplied half-alpha pixel.
        let mut mapped = vec![0u8; 512];
        mapped[0..4].copy_from_slice(&[128, 64, 0, 128]);
        mapped[256..260].copy_from_slice(&[10, 20, 30, 0]);
        let out = straight_rgba(&mapped, 256, 1, 2);
        assert_eq!(out, vec![255, 128, 0, 128, 10, 20, 30, 0]);
    }
}
