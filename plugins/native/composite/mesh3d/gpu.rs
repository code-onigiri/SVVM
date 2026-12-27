use super::Vertex;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Weak, mpsc};
use wgpu::util::DeviceExt;

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
// One draw's uniforms occupy 144 bytes; dynamic offsets must be aligned.
const UNIFORM_BYTES: usize = 256;
const UNIFORM_BINDING: u64 = 256;

const ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4];

const SHADER: &str = r#"
struct Uniforms {
    model: mat4x4<f32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    tint: vec4<f32>,
    // focal px, unlit, logical width, logical height
    view: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct In {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
};
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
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
    return o;
}

@fragment fn fs(v: Out) -> @location(0) vec4<f32> {
    let len = length(v.normal);
    let n = select(vec3<f32>(0.0, 0.0, 1.0), v.normal / len, len > 1e-6);
    let light = normalize(vec3<f32>(-0.4, 0.6, 0.7));
    // Half-Lambert keeps back faces softly lit instead of black.
    let lit = 0.35 + 0.65 * (dot(n, light) * 0.5 + 0.5);
    let shade = mix(lit, 1.0, clamp(u.view.y, 0.0, 1.0));
    let tint = u.tint;
    let a = clamp(v.color.a * tint.a, 0.0, 1.0);
    if a == 0.0 { discard; }
    let rgb = v.color.rgb * tint.rgb * shade;
    // Premultiplied output; converted to straight RGBA after readback.
    return vec4<f32>(rgb * a, a);
}
"#;

pub(super) struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    meshes: HashMap<usize, MeshEntry>,
    target: Option<Target>,
}

struct MeshEntry {
    mesh: Weak<Vec<Vertex>>,
    buffer: wgpu::Buffer,
    count: u32,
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
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mesh3d"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: None,
                        bind_group_layouts: &[&layout],
                        push_constant_ranges: &[],
                    }),
                ),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &ATTRS,
                    }],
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
            Ok(Self {
                device,
                queue,
                pipeline,
                layout,
                uniform: None,
                meshes: HashMap::new(),
                target: None,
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

        // Drop buffers for meshes the caller no longer holds.
        self.meshes.retain(|_, entry| entry.mesh.strong_count() > 0);

        let Self {
            device,
            queue,
            pipeline,
            layout,
            uniform,
            meshes,
            target,
        } = self;

        let mut keys = Vec::with_capacity(draws.len());
        for draw in draws {
            if draw.mesh.is_empty() {
                keys.push(None);
            } else {
                keys.push(Some(mesh_buffer(meshes, device, &draw.mesh)));
            }
        }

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
            let packed = pack_uniform(draw, logical_w, logical_h);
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
            for (i, key) in keys.iter().enumerate() {
                let Some(key) = key else { continue };
                let entry = &meshes[key];
                pass.set_vertex_buffer(0, entry.buffer.slice(..));
                pass.set_bind_group(0, bind_group, &[(i * stride) as u32]);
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

fn mesh_buffer(
    meshes: &mut HashMap<usize, MeshEntry>,
    device: &wgpu::Device,
    mesh: &Arc<Vec<Vertex>>,
) -> usize {
    let ptr = Arc::as_ptr(mesh) as usize;
    // Weak entries pin allocation identities; a live Arc's immutable data never needs re-upload.
    meshes.entry(ptr).or_insert_with(|| MeshEntry {
        mesh: Arc::downgrade(mesh),
        buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh3d vertices"),
            contents: bytemuck::cast_slice(mesh.as_slice()),
            usage: wgpu::BufferUsages::VERTEX,
        }),
        count: mesh.len() as u32,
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

fn pack_uniform(draw: &super::Draw, logical_w: f32, logical_h: f32) -> [f32; 64] {
    let p = &draw.params;
    let [wx, wy, wz, focal] = p[0];
    let [sx, sy, sz, opacity] = p[1];
    let [rx, ry, rz, unlit] = p[2];
    let tint = p[3];
    let r = rotation(rx, ry, rz);
    let col = |j: usize| [r[0][j], r[1][j], r[2][j]];
    let (c0, c1, c2) = (col(0), col(1), col(2));
    let inv = |s: f32| if s.abs() > 1e-6 { 1.0 / s } else { 0.0 };

    let mut u = [0f32; 64];
    u[0..4].copy_from_slice(&[c0[0] * sx, c0[1] * sx, c0[2] * sx, 0.]);
    u[4..8].copy_from_slice(&[c1[0] * sy, c1[1] * sy, c1[2] * sy, 0.]);
    u[8..12].copy_from_slice(&[c2[0] * sz, c2[1] * sz, c2[2] * sz, 0.]);
    u[12..16].copy_from_slice(&[wx, wy, wz, 1.]);
    let i0 = inv(sx);
    let i1 = inv(sy);
    let i2 = inv(sz);
    u[16..20].copy_from_slice(&[c0[0] * i0, c0[1] * i0, c0[2] * i0, 0.]);
    u[20..24].copy_from_slice(&[c1[0] * i1, c1[1] * i1, c1[2] * i1, 0.]);
    u[24..28].copy_from_slice(&[c2[0] * i2, c2[1] * i2, c2[2] * i2, 0.]);
    u[28..32].copy_from_slice(&[tint[0], tint[1], tint[2], tint[3] * opacity]);
    u[32..36].copy_from_slice(&[focal, unlit, logical_w, logical_h]);
    u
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
    fn uniform_packs_translation_scale_and_tint() {
        let mesh = Arc::new(Vec::new());
        let draw = super::super::Draw {
            mesh,
            params: [
                [10., 20., 30., 500.],
                [2., 4., 8., 0.5],
                [0., 0., 0., 0.],
                [1., 0.5, 0.25, 0.8],
                [640., 480., 0., 0.],
            ],
        };
        let u = pack_uniform(&draw, 640., 480.);
        assert_eq!(&u[0..4], &[2., 0., 0., 0.]);
        assert_eq!(&u[4..8], &[0., 4., 0., 0.]);
        assert_eq!(&u[8..12], &[0., 0., 8., 0.]);
        assert_eq!(&u[12..16], &[10., 20., 30., 1.]);
        close(u[16], 0.5);
        close(u[21], 0.25);
        close(u[26], 0.125);
        assert_eq!(&u[28..32], &[1., 0.5, 0.25, 0.4]);
        assert_eq!(&u[32..36], &[500., 0., 640., 480.]);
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
