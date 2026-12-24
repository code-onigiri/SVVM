use crate::document::{ClipKind, Project, TransformProperty};
use bytemuck::{Pod, Zeroable};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};
use wgpu::util::DeviceExt;

struct Pixels {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}
const TEXTURE_LIMIT: usize = 64 * 1024 * 1024;

static GPU: LazyLock<Option<Gpu>> = LazyLock::new(|| {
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
            .ok()?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("SVVM preview compositor"),
                ..Default::default()
            })
            .await
            .ok()?;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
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
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(r#"
struct In { @location(0) position: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) alpha: f32 };
struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) alpha: f32 };
@vertex fn vs(v: In) -> Out { var o: Out; o.position = vec4<f32>(v.position,0.0,1.0); o.uv=v.uv; o.alpha=v.alpha; return o; }
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var image_sampler: sampler;
@fragment fn fs(v: Out) -> @location(0) vec4<f32> { let c=textureSample(image,image_sampler,v.uv); let a=c.a*v.alpha; return vec4<f32>(c.rgb*a,a); }
"#.into()) });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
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
                    attributes: &wgpu::vertex_attr_array![0=>Float32x2,1=>Float32x2,2=>Float32],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Bgra8Unorm,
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
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        Some(Gpu {
            device,
            queue,
            layout,
            pipeline,
            textures: Mutex::new(TextureCache {
                entries: HashMap::new(),
                bytes: 0,
                clock: 0,
            }),
        })
    })
});

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    textures: Mutex<TextureCache>,
}
struct ResidentTexture {
    texture: wgpu::Texture,
    bind: wgpu::BindGroup,
    bytes: usize,
}
struct TextureCache {
    entries: HashMap<PathBuf, ((SystemTime, u64), Arc<ResidentTexture>, u64)>,
    bytes: usize,
    clock: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
    alpha: f32,
}

fn gpu() -> Option<&'static Gpu> {
    GPU.as_ref()
}

fn decode(path: &Path, max_dimension: u32) -> Option<Pixels> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
        || crate::portrait::animation_control(path).is_some()
    {
        return None;
    }
    let dimensions = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height:stream_side_data=rotation",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !dimensions.status.success() {
        return None;
    }
    let info: serde_json::Value = serde_json::from_slice(&dimensions.stdout).ok()?;
    let stream = info.get("streams")?.as_array()?.first()?;
    let rotated = stream
        .get("side_data_list")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|data| {
            data.iter().any(|entry| {
                entry
                    .get("rotation")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|angle| angle != 0.)
            })
        })
        || stream
            .get("tags")
            .and_then(|tags| tags.get("rotate"))
            .and_then(serde_json::Value::as_str)
            .and_then(|angle| angle.parse::<f64>().ok())
            .is_some_and(|angle| angle != 0.);
    if rotated {
        return None;
    }
    let width = u32::try_from(stream.get("width")?.as_u64()?).ok()?;
    let height = u32::try_from(stream.get("height")?.as_u64()?).ok()?;
    let bytes = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0
        || height == 0
        || width > max_dimension
        || height > max_dimension
        || bytes > TEXTURE_LIMIT
    {
        return None;
    }

    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.len() != bytes {
        return None;
    }
    Some(Pixels {
        width,
        height,
        rgba: output.stdout,
    })
}

fn resident_texture(gpu: &Gpu, path: &Path, limit: u32) -> Option<Arc<ResidentTexture>> {
    let metadata = path.metadata().ok()?;
    let stamp = (metadata.modified().ok()?, metadata.len());
    {
        let mut cache = gpu.textures.lock().ok()?;
        cache.clock += 1;
        let tick = cache.clock;
        if let Some((_, texture, used)) =
            cache.entries.get_mut(path).filter(|(s, _, _)| *s == stamp)
        {
            *used = tick;
            return Some(texture.clone());
        }
    }
    // Decode only on a miss, without blocking other previews on FFmpeg.
    let pixels = decode(path, limit)?;
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: pixels.width,
            height: pixels.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(pixels.width * 4),
            rows_per_image: Some(pixels.height),
        },
        wgpu::Extent3d {
            width: pixels.width,
            height: pixels.height,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&Default::default());
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &gpu.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });
    let bytes = pixels.rgba.len();
    let resident = Arc::new(ResidentTexture {
        texture,
        bind,
        bytes,
    });
    let mut cache = gpu.textures.lock().ok()?;
    cache.clock += 1;
    let tick = cache.clock;
    if let Some((_, old, _)) = cache
        .entries
        .insert(path.to_owned(), (stamp, resident.clone(), tick))
    {
        cache.bytes -= old.bytes;
    }
    cache.bytes += bytes;
    while cache.bytes > TEXTURE_LIMIT {
        let oldest = cache
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.2)?
            .0
            .clone();
        cache.bytes -= cache.entries.remove(&oldest)?.1.bytes;
    }
    Some(resident)
}

/// Fast path for plain image layers; anything whose effects need a different renderer falls back.
pub(super) fn render_bgra(
    project: &Project,
    scene: usize,
    frame: u64,
    _playing: bool,
) -> Option<(u32, u32, Vec<u8>)> {
    let project = project.scene(scene)?;
    if project.camera.is_some()
        || project.width == 0
        || project.height == 0
        || project.width > 4096
        || project.height > 4096
        || project.scale != 100.
        || project.rotation != 0.
        || project.position_x != 0.
        || project.position_y != 0.
        || project.opacity != 100.
    {
        return None;
    }
    let timeline = project;
    let mut active = Vec::new();
    for track in timeline.tracks.iter().filter(|track| track.visible) {
        for clip in track.clips.iter().filter(|clip| {
            !clip.hidden
                && clip.start_frame <= frame
                && frame < clip.start_frame.saturating_add(clip.duration_frames)
        }) {
            if matches!(clip.kind, ClipKind::Audio) {
                continue;
            }
            if !matches!(clip.kind, ClipKind::Image)
                || clip.source.is_none()
                || clip.portrait.is_some()
                || clip.scene_ref.is_some()
                || clip.shape.is_some()
                || clip.transition.is_some()
                || !clip.effects.is_empty()
                || clip.layer_item.is_some()
                || clip.clipping
                || clip.matte.is_some()
                || clip.always_on_top
                || !clip.blend.is_normal()
                || clip
                    .plugin_effect
                    .as_ref()
                    .is_some_and(|effect| effect.has_enabled())
                || !clip.z_keyframes.is_empty()
                || clip.depth != Default::default()
                || clip.fade != Default::default()
            {
                return None;
            }
            active.push(clip);
        }
    }
    if active.is_empty() {
        return None;
    }
    let gpu = gpu()?;
    let limit = gpu.device.limits().max_texture_dimension_2d;
    if project.width > limit || project.height > limit {
        return None;
    }
    let mut textures = Vec::with_capacity(active.len());
    let mut vertices = Vec::<[Vertex; 4]>::with_capacity(active.len());
    let mut resident_bytes = 0usize;
    for clip in active {
        let path = Path::new(clip.source.as_deref()?);
        let texture = resident_texture(gpu, path, limit)?;
        if !textures.iter().any(|t| Arc::ptr_eq(t, &texture)) {
            resident_bytes = resident_bytes.checked_add(texture.bytes)?;
            if resident_bytes > TEXTURE_LIMIT {
                return None;
            }
        }
        let pixels = texture.texture.size();
        textures.push(texture);
        let zoom = clip.value_at(TransformProperty::Scale, frame) / 100.;
        if !zoom.is_finite() || zoom < 0. {
            return None;
        }
        let (mut w, mut h) = if clip.native_image_size {
            (pixels.width as f32, pixels.height as f32)
        } else {
            let fit = (project.width as f32 / pixels.width as f32)
                .min(project.height as f32 / pixels.height as f32);
            (pixels.width as f32 * fit, pixels.height as f32 * fit)
        };
        w *= zoom;
        h *= zoom;
        let project_center = [project.width as f32 * 0.5, project.height as f32 * 0.5];
        let center = [
            project_center[0] + clip.value_at(TransformProperty::PositionX, frame),
            project_center[1] + clip.value_at(TransformProperty::PositionY, frame),
        ];
        let angle = clip
            .value_at(TransformProperty::Rotation, frame)
            .to_radians();
        let (sin, cos) = angle.sin_cos();
        let corners = [
            [-w * 0.5, -h * 0.5],
            [w * 0.5, -h * 0.5],
            [-w * 0.5, h * 0.5],
            [w * 0.5, h * 0.5],
        ];
        let uv = [[0., 0.], [1., 0.], [0., 1.], [1., 1.]];
        let opacity = (clip.value_at(TransformProperty::Opacity, frame) * project.opacity / 10000.)
            .clamp(0., 1.);
        vertices.push(std::array::from_fn(|i| {
            let (cx, cy) = (corners[i][0], corners[i][1]);
            let (px, py) = (
                center[0] + cos * cx - sin * cy,
                center[1] + sin * cx + cos * cy,
            );
            Vertex {
                position: [
                    px / project.width as f32 * 2. - 1.,
                    1. - py / project.height as f32 * 2.,
                ],
                uv: [
                    if clip.flip_horizontal {
                        1. - uv[i][0]
                    } else {
                        uv[i][0]
                    },
                    uv[i][1],
                ],
                alpha: opacity,
            }
        }));
    }
    let preview_scale = (1280. / project.width as f64)
        .min(720. / project.height as f64)
        .min(1.);
    let output_width = ((project.width as f64 * preview_scale).round() as u32).max(2) & !1;
    let output_height = ((project.height as f64 * preview_scale).round() as u32).max(2) & !1;
    let size = wgpu::Extent3d {
        width: output_width,
        height: output_height,
        depth_or_array_layers: 1,
    };
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let vertex = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let padded = (output_width * 4).div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: padded as u64 * output_height as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    {
        let view = target.create_view(&Default::default());
        let background = project.background_argb;
        let background_alpha = (background >> 24 & 255) as u8;
        let premultiply = |channel| {
            f64::from(((channel as u32 & 255) * u32::from(background_alpha) + 127) / 255) / 255.
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: premultiply(background >> 16),
                        g: premultiply(background >> 8),
                        b: premultiply(background),
                        // The CPU preview flattens the background onto black (preserve_alpha: false).
                        a: 1.,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&gpu.pipeline);
        pass.set_vertex_buffer(0, vertex.slice(..));
        for (i, texture) in textures.iter().enumerate() {
            pass.set_bind_group(0, &texture.bind, &[]);
            let start = i as u32 * 4;
            pass.draw(start..start + 4, 0..1);
        }
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(output_height),
            },
        },
        size,
    );
    gpu.queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    gpu.device.poll(wgpu::PollType::Wait).ok()?;
    rx.recv().ok()?.ok()?;
    let mapped = slice.get_mapped_range();
    let mut rgba = Vec::with_capacity(output_width as usize * output_height as usize * 4);
    for row in mapped
        .chunks_exact(padded as usize)
        .take(output_height as usize)
    {
        rgba.extend_from_slice(&row[..output_width as usize * 4]);
    }
    drop(mapped);
    buffer.unmap();
    Some((output_width, output_height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlaps_alpha_layers_on_gpu() {
        let mut project = Project::sample();
        project.width = 16;
        project.height = 16;
        project.background_argb = 0xff000000;
        let dir = std::env::temp_dir().join(format!("svvm-gpu-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let write = |name: &str, color: [u8; 4]| {
            let path = dir.join(name);
            let mut data = b"P6\n2 2\n255\n".to_vec();
            for _ in 0..4 {
                data.extend_from_slice(&color[..3]);
            }
            std::fs::write(&path, data).unwrap();
            path
        };
        let red = write("red.ppm", [255, 0, 0, 255]);
        let blue = write("blue.ppm", [0, 0, 255, 128]);
        let mut a = crate::document::clip(1, "red", 0, 2, ClipKind::Image);
        a.source = Some(red.to_string_lossy().into_owned());
        a.scale = 50.;
        let mut b = crate::document::clip(2, "blue", 0, 2, ClipKind::Image);
        b.source = Some(blue.to_string_lossy().into_owned());
        b.scale = 50.;
        b.opacity = 50.;
        project.tracks = vec![
            crate::document::track(1, "a", crate::document::TrackKind::Mixed, vec![a]),
            crate::document::track(2, "b", crate::document::TrackKind::Mixed, vec![b]),
        ];
        let (_, _, pixels) =
            render_bgra(&project, 0, 0, false).expect("Vulkan or Metal and ffmpeg");
        let p = &pixels[(8 * 16 + 8) * 4..][..4];
        assert!(p[0] > 100 && p[2] > 100 && p[1] < 10 && p[3] > 245, "{p:?}");
        let (_, _, repeated_pixels) = render_bgra(&project, 0, 1, true).unwrap();
        assert_eq!(pixels, repeated_pixels);
        let modified = blue.metadata().unwrap().modified().unwrap();
        write("blue.ppm", [0, 255, 0, 255]);
        std::fs::File::open(&blue)
            .unwrap()
            .set_modified(modified + std::time::Duration::from_secs(2))
            .unwrap();
        let (_, _, changed_pixels) = render_bgra(&project, 0, 0, false).unwrap();
        let p = &changed_pixels[(8 * 16 + 8) * 4..][..4];
        assert!(
            p[0] < 10 && p[1] > 100 && p[2] > 100,
            "expected BGRA yellow, got {p:?}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
