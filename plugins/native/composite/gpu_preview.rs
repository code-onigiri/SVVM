use crate::document::{Clip, ClipKind, Project, TransformProperty};
use crate::scene_render::project_clip;
use svvm_core::camera::CameraView;
use bytemuck::{Pod, Zeroable};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock, Mutex, RwLock, Weak},
    time::SystemTime,
};
#[path = "mesh3d.rs"]
mod mesh3d;
pub(crate) use mesh3d::pmx::pmx_pose as pose_keys;
pub(crate) use mesh3d::camera_key;
pub(crate) use mesh3d::sample_node;
pub(crate) use mesh3d::bake_mesh;
pub(crate) use mesh3d::{editable_mesh, mesh_part_names, rig_controls, sample_f32 as mesh_parameter};

pub(crate) fn is_mesh(clip: &Clip) -> bool {
    mesh3d::matches(clip)
}
#[path = "target.rs"]
mod target;
#[path = "software.rs"]
mod software;

struct Pixels {
    width: u32,
    height: u32,
    data: Vec<u8>,
}
const TEXTURE_LIMIT: usize = 64 * 1024 * 1024;

static COMPOSITOR: RwLock<Option<LazyLock<Compositor>>> = RwLock::new(Some(LazyLock::new(Compositor::new)));

pub(crate) fn set_enabled(enabled: bool) {
    mesh3d::set_enabled(enabled);
    let mut slot = COMPOSITOR.write().unwrap_or_else(|err| err.into_inner());
    if enabled != slot.is_some() {
        *slot = if enabled { Some(LazyLock::new(Compositor::new)) } else { None };
    }
}

fn create_gpu() -> Option<Gpu> {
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
        // A software Vulkan device adds a shader compiler, staging buffers and
        // readback for pixels we can composite directly in system memory.
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu
            && !(cfg!(test) && std::env::var_os("SVVM_TEST_VULKAN").is_some())
        {
            return None;
        }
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Some(Gpu { device, sampler, queue, layout, pipeline })
    })
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

#[derive(Default)]
struct Compositor {
    gpu: Option<Gpu>,
    last: Mutex<Option<LastFrame>>,
    #[cfg(test)]
    draws: std::sync::atomic::AtomicUsize,
    textures: Mutex<TextureCache>,
}

impl Compositor {
    fn new() -> Self {
        Self { gpu: create_gpu(), ..Default::default() }
    }
}

enum Output {
    Hardware(target::Target),
    Software(Vec<u8>),
}

impl Output {
    fn pixels(&self) -> Vec<u8> {
        match self {
            Self::Hardware(target) => target.pixels(),
            Self::Software(data) => data.clone(),
        }
    }
}

enum LastFrame {
    Captions(Vec<u8>, svvm_core::render::Bgra),
    Composite(CompositeFrame),
}

struct CompositeFrame {
    size: (u32, u32),
    background: u32,
    vertices: Vec<[Vertex; 4]>,
    current: Draw,
    alternate: Option<Draw>,
}

struct Draw {
    target: Output,
    // Preserve texture identity without retaining evicted GPU allocations.
    textures: Vec<Weak<ResidentTexture>>,
}

enum Storage {
    Hardware(wgpu::BindGroup),
    Software(Pixels),
}

struct ResidentTexture {
    storage: Storage,
    origin: [u32; 2],
    width: u32,
    height: u32,
    bytes: usize,
}
#[derive(Clone, Hash, PartialEq, Eq)]
enum TextureKey {
    Image(PathBuf),
    Caption(Vec<u8>),
}

#[derive(Default)]
struct TextureCache {
    entries: HashMap<TextureKey, (Option<(SystemTime, u64)>, Arc<ResidentTexture>, u64)>,
    bytes: usize,
    clock: u64,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
    alpha: f32,
}

fn decode(path: &Path, max_dimension: u32) -> Option<Pixels> {
    // Mouth and blink poses are typically PNGs. Decode them without spawning
    // ffprobe and FFmpeg for each new pose. Animated files stay on the timeline renderer.
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
        use image::ImageDecoder;
        let file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
        let mut decoder = image::codecs::png::PngDecoder::new(file).ok()?;
        let (width, height) = decoder.dimensions();
        if width > max_dimension || height > max_dimension
            || u64::from(width) * u64::from(height) > (TEXTURE_LIMIT / 4) as u64
            || decoder.total_bytes() > TEXTURE_LIMIT as u64
            || decoder.is_apng().ok()? || decoder.orientation().ok()? != image::metadata::Orientation::NoTransforms
        {
            return None;
        }
        let data = image::DynamicImage::from_decoder(decoder).ok()?.into_rgba8().into_raw();
        return Some(Pixels { width, height, data });
    }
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
        data: output.stdout,
    })
}

// Preserve placement while dropping the transparent margins of a caption.
fn crop_ink(pixels: &mut Pixels) -> [u32; 2] {
    let stride = pixels.width as usize * 4;
    let mut left = stride;
    let mut right = 0;
    let mut top = pixels.height as usize;
    let mut bottom = 0;
    // Most rows in a subtitle plane are transparent black. Compare a whole
    // row before scanning individual alpha bytes, including faint edges.
    let empty = [0u8; 1280 * 4].get(..stride);
    for (y, row) in pixels.data.chunks_exact(stride).enumerate() {
        if Some(row) == empty { continue; }
        if let Some(x) = row.chunks_exact(4).position(|p| p[3] != 0) {
            left = left.min(x * 4);
            right = right.max(stride - row.chunks_exact(4).rev().take_while(|p| p[3] == 0).count() * 4);
            top = top.min(y);
            bottom = y + 1;
        }
    }
    if right == 0 {
        // A blank caption needs only a transparent texel.
        (left, right, top, bottom) = (0, 4, 0, 1);
    }
    let width = right - left;
    for y in top..bottom {
        pixels.data.copy_within(y * stride + left..y * stride + right, (y - top) * width);
    }
    pixels.width = (width / 4) as u32;
    pixels.height = (bottom - top) as u32;
    pixels.data.truncate((bottom - top) * width);
    [left as u32 / 4, top as u32]
}

fn resident_texture(
    compositor: &Compositor, key: TextureKey, stamp: Option<(SystemTime, u64)>, load: impl FnOnce() -> Option<Pixels>,
) -> Option<Arc<ResidentTexture>> {
    let lookup = |cache: &mut TextureCache| {
        let (_, texture, used) = cache.entries.get_mut(&key).filter(|(s, _, _)| *s == stamp)?;
        cache.clock += 1;
        *used = cache.clock;
        Some(texture.clone())
    };
    {
        let mut cache = compositor.textures.lock().ok()?;
        if let Some(texture) = lookup(&mut cache) {
            return Some(texture);
        }
    }
    // Decode unlocked, then reuse any upload that finished while FFmpeg ran.
    let mut pixels = load()?;
    let (origin, format, bytes) = match &key {
        TextureKey::Image(_) => ([0, 0], wgpu::TextureFormat::Rgba8Unorm, pixels.data.len()),
        TextureKey::Caption(key) => (crop_ink(&mut pixels), wgpu::TextureFormat::Bgra8Unorm, pixels.data.len() + key.len()),
    };
    if bytes > TEXTURE_LIMIT { return None; }
    let (width, height) = (pixels.width, pixels.height);
    let storage = if let Some(gpu) = &compositor.gpu {
        Storage::Hardware(upload(gpu, &pixels, format))
    } else {
        pixels.data.shrink_to_fit();
        for p in pixels.data.chunks_exact_mut(4) {
            if format == wgpu::TextureFormat::Rgba8Unorm { p.swap(0, 2); }
            let a = u16::from(p[3]);
            if a != 255 {
                for c in &mut p[..3] { *c = ((u16::from(*c) * a + 127) / 255) as u8; }
            }
        }
        Storage::Software(pixels)
    };
    let mut cache = compositor.textures.lock().ok()?;
    if let Some(texture) = lookup(&mut cache) {
        return Some(texture);
    }
    let resident = Arc::new(ResidentTexture { storage, origin, width, height, bytes });
    cache.clock += 1;
    let tick = cache.clock;
    if let Some((_, old, _)) = cache.entries.insert(key, (stamp, resident.clone(), tick)) {
        cache.bytes -= old.bytes;
    }
    cache.bytes += bytes;
    while cache.bytes > TEXTURE_LIMIT {
        let oldest = cache.entries.iter().min_by_key(|(_, entry)| entry.2)?.0.clone();
        cache.bytes -= cache.entries.remove(&oldest)?.1.bytes;
    }
    Some(resident)
}

fn upload(gpu: &Gpu, pixels: &Pixels, format: wgpu::TextureFormat) -> wgpu::BindGroup {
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
        format,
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
        &pixels.data,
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
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &gpu.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&gpu.sampler),
            },
        ],
    })
}

fn static_ink(clip: &Clip) -> bool {
    clip.is_caption() && !clip.has_text_animation()
        && clip.text_style.as_ref().is_none_or(|s| !s.typewriter() && !s.split_by_character)
        && crate::caption_tags::for_render(clip).is_none()
}

fn static_caption(clip: &Clip) -> bool {
    static_ink(clip)
        && clip.position_x_keyframes.is_empty() && clip.position_y_keyframes.is_empty()
        && clip.scale_keyframes.is_empty() && clip.rotation_keyframes.is_empty()
        && clip.opacity_keyframes.is_empty() && clip.z_keyframes.is_empty()
}

// Only static ink: IDs, timestamps and review notes do not change pixels.
fn caption_key(clip: &Clip) -> impl serde::Serialize + '_ {
    (
        (&clip.name, &clip.text_style, &clip.decorations),
        (clip.position_x, clip.position_y, clip.scale, clip.rotation, clip.opacity,
            clip.flip_horizontal, &clip.depth, clip.always_on_top),
    )
}

fn caption_texture(compositor: &Compositor, project: &Project, clip: &Clip, frame: u64, playing: bool) -> Option<Arc<ResidentTexture>> {
    let key = serde_json::to_vec(&(project.width, project.height, caption_key(clip))).ok()?;
    resident_texture(compositor, TextureKey::Caption(key), None, || {
        let (width, height, data) = crate::export::caption_bgra(project, clip, frame, playing).ok()?;
        (data.len() == width as usize * height as usize * 4).then_some(Pixels { width, height, data })
    })
}

/// Images, resolved portraits and static captions. Unsupported layers use the complete renderer.
pub(super) fn render_bgra(
    project: &Project,
    scene: usize,
    frame: u64,
    playing: bool,
) -> Option<(u32, u32, Vec<u8>)> {
    // Disable drains active frames before dropping the device and its textures.
    let slot = COMPOSITOR.read().ok()?;
    let preview = slot.as_ref()?;
    let project = project.scene(scene)?;
    if project.width == 0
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
    let resolved = svvm_core::portrait_timeline::preview(project, frame).ok()?;
    let project = resolved.as_ref();
    let view = project.camera.as_ref().map(|camera| CameraView::new(camera, frame, project.width));
    let mut active = Vec::new();
    for (layer, track) in project.tracks.iter().enumerate().filter(|(_, track)| track.visible) {
        for clip in track.clips.iter().filter(|clip| {
            !clip.hidden
                && clip.start_frame <= frame
                && frame < clip.start_frame.saturating_add(clip.duration_frames)
        }) {
            if matches!(clip.kind, ClipKind::Audio) {
                continue;
            }
            if clip.scene_ref.is_some()
                || clip.shape.is_some()
                || is_mesh(clip)
                || clip.transition.is_some()
                || !clip.effects.is_empty()
                || clip.layer_item.is_some()
                || clip.clipping
                || clip.matte.is_some()
                || !clip.blend.is_normal()
                || clip
                    .plugin_effect
                    .as_ref()
                    .is_some_and(|effect| effect.has_enabled())
                || clip.fade != Default::default()
            {
                return None;
            }
            match clip.kind {
                ClipKind::Image if clip.source.is_some() && !clip.is_expression() => {}
                ClipKind::Text if view.is_none() && static_caption(clip) => {}
                _ => return None,
            }
            let camera = view.as_ref().filter(|view| view.targets(layer, clip.is_caption()));
            let Some(projection) = project_clip(clip, frame, camera) else { continue };
            if projection.blur != 0. {
                return None;
            }
            active.push((clip, projection, clip.draw_z(frame)));
        }
    }
    let first = active.first()?.0;
    // Synchronized captions change together. Draw them in one FFmpeg pass,
    // retaining the result across play/pause like the usual texture path.
    if active.len() > 1 && active.iter().all(|(clip, _, _)| {
        clip.is_caption() && clip.start_frame == first.start_frame && clip.duration_frames == first.duration_frames
    }) {
        let mut key = serde_json::to_vec(&(project.width, project.height, project.background_argb)).ok()?;
        for (clip, _, _) in &active {
            serde_json::to_writer(&mut key, &caption_key(clip)).ok()?;
        }
        if let Some(LastFrame::Captions(old, pixels)) = preview.last.lock().ok()?.as_ref()
            && *old == key
        {
            return Some(pixels.clone());
        }
        let mut layer = crate::document::empty_timeline(
            "Captions".into(), [project.width, project.height], [project.frame_rate_num, project.frame_rate_den],
            project.background_argb, project.audio_sample_rate,
        );
        layer.tracks[0].clips = active.into_iter().map(|(clip, _, _)| clip.clone()).collect();
        let pixels = svvm_renderer::preview_bgra(&layer, 0, frame, playing).ok()?;
        *preview.last.lock().ok()? = Some(LastFrame::Captions(key, pixels.clone()));
        return Some(pixels);
    }
    let limit = preview.gpu.as_ref().map_or(8192, |gpu| gpu.device.limits().max_texture_dimension_2d);
    let preview_scale = (1280. / project.width as f64)
        .min(720. / project.height as f64)
        .min(1.);
    let output_width = ((project.width as f64 * preview_scale).round() as u32).max(2) & !1;
    let output_height = ((project.height as f64 * preview_scale).round() as u32).max(2) & !1;
    if project.width > limit || project.height > limit {
        return None;
    }
    if active.iter().any(|(clip, _, z)| clip.always_on_top || *z != 0.) {
        active.sort_by(|(a, _, za), (b, _, zb)| a.always_on_top.cmp(&b.always_on_top)
            .then_with(|| za.partial_cmp(zb).unwrap()));
    }
    let mut textures = Vec::<Arc<ResidentTexture>>::with_capacity(active.len());
    let mut vertices = Vec::<[Vertex; 4]>::with_capacity(active.len());
    let mut by_path = (active.len() > 1).then(HashMap::<&Path, usize>::new);
    let mut resident_bytes = 0usize;
    for (clip, projection, _) in active {
        if clip.is_caption() {
            let texture = caption_texture(preview, project, clip, frame, playing)?;
            resident_bytes = resident_bytes.checked_add(texture.bytes)?;
            if resident_bytes > TEXTURE_LIMIT { return None; }
            let [x, y] = texture.origin;
            vertices.push([[0., 0.], [1., 0.], [0., 1.], [1., 1.]].map(|[u, v]| Vertex {
                position: [
                    2. * (x as f32 + u * texture.width as f32) / output_width as f32 - 1.,
                    1. - 2. * (y as f32 + v * texture.height as f32) / output_height as f32,
                ],
                uv: [u, v], alpha: 1.,
            }));
            textures.push(texture);
            continue;
        }
        let path = Path::new(clip.source.as_deref()?);
        let index = by_path.as_mut().map_or(textures.len(), |paths| {
            *paths.entry(path).or_insert(textures.len())
        });
        let texture = if index < textures.len() {
            textures[index].clone()
        } else {
            let metadata = path.metadata().ok()?;
            let stamp = (metadata.modified().ok()?, metadata.len());
            let texture = resident_texture(preview, TextureKey::Image(path.to_owned()), Some(stamp), || decode(path, limit))?;
            resident_bytes = resident_bytes.checked_add(texture.bytes)?;
            if resident_bytes > TEXTURE_LIMIT {
                return None;
            }
            texture
        };
        let pixels = &texture;
        let zoom = projection.scale / 100.;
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
        textures.push(texture);
        w *= zoom;
        h *= zoom;
        let project_center = [project.width as f32 * 0.5, project.height as f32 * 0.5];
        let center = [
            project_center[0] + projection.x,
            project_center[1] + projection.y,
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
    let background = project.background_argb;
    // Compare the actual draw inputs, not frame numbers: held transforms and
    // stills can span frames, while source replacement creates a new texture.
    let mut last = preview.last.lock().ok()?;
    let size = (output_width, output_height);
    let mut alternate = None;
    if let Some(LastFrame::Composite(cached)) = last.as_mut()
        && cached.size == size
        && cached.background == background
        && cached.vertices == vertices
    {
        let matches = |draw: &Draw| draw.textures.iter().zip(&textures)
            .all(|(old, new)| old.as_ptr() == Arc::as_ptr(new));
        if matches(&cached.current) {
            return Some((output_width, output_height, cached.current.target.pixels()));
        }
        if let Some(other) = &mut cached.alternate && matches(other) {
            std::mem::swap(&mut cached.current, other);
            return Some((output_width, output_height, cached.current.target.pixels()));
        }
        // Keep one extra CPU result for alternating mouth poses, never a GPU target.
        if preview.gpu.is_none() && let Some(LastFrame::Composite(frame)) = last.take() {
            alternate = Some(frame.current);
        }
    }

    // Check out the target exclusively. A concurrent preview can draw without
    // waiting for our device poll, and a failed mapping is never reused.
    let previous = match last.take() {
        Some(LastFrame::Composite(frame)) if frame.size == size => Some(frame.current.target),
        _ => None,
    };
    drop(last);
    let target = if let Some(gpu) = &preview.gpu {
        let mut target = match previous {
            Some(Output::Hardware(target)) => target,
            _ => target::Target::new(gpu, output_width, output_height),
        };
        target.draw(gpu, background, &vertices, &textures)?;
        Output::Hardware(target)
    } else {
        drop(previous);
        Output::Software(software::draw(output_width, output_height, background, &vertices, &textures)?)
    };
    #[cfg(test)]
    preview.draws.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pixels = target.pixels();
    *preview.last.lock().ok()? = Some(LastFrame::Composite(CompositeFrame {
        size, background, vertices, alternate,
        current: Draw { target, textures: textures.iter().map(Arc::downgrade).collect() },
    }));
    Some((output_width, output_height, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_crop_keeps_faint_edges_and_blank_ink() {
        let mut pixels = Pixels { width: 5, height: 4, data: vec![0; 80] };
        pixels.data[7 * 4 + 3] = 1;
        pixels.data[14 * 4 + 3] = 255;
        assert_eq!(crop_ink(&mut pixels), [2, 1]);
        assert_eq!((pixels.width, pixels.height, pixels.data.len()), (3, 2, 24));
        assert_eq!((pixels.data[3], pixels.data[23]), (1, 255));
        pixels.data.fill(0);
        assert_eq!(crop_ink(&mut pixels), [0, 0]);
        assert_eq!(pixels.data, [0; 4]);
    }

    #[test]
    fn review_reuses_ink_but_text_style_and_position_refresh_it() {
        use crate::document::{Review, TextStyle, clip, empty_timeline};
        let compositor = Compositor::default();
        let project = empty_timeline("Test".into(), [320, 160], [30, 1], 0, 48000);
        let mut line = clip(1, "First", 0, 30, ClipKind::Text);
        let render = |c: &Clip| caption_texture(&compositor, &project, c, 0, false).unwrap();
        let first = render(&line);
        line.review = Some(Box::new(Review { memo: "読みを確認".into(), ..Default::default() }));
        assert!(Arc::ptr_eq(&first, &render(&line)));
        let mut repeat = clip(2, "First", 45, 15, ClipKind::Text);
        let last = caption_texture(&compositor, &project, &repeat, 59, true).unwrap();
        assert!(Arc::ptr_eq(&first, &last));
        repeat.text_style = Some(TextStyle { display_interval_ms: 40., ..Default::default() });
        assert!(!static_caption(&repeat));
        line.name = "Second".into();
        let second = render(&line);
        assert!(!Arc::ptr_eq(&first, &second));
        line.text_style = Some(TextStyle { font_size: 24, ..Default::default() });
        let small = render(&line);
        assert!(small.height < second.height);
        line.position_x = 20.;
        assert_eq!(render(&line).origin[0], small.origin[0] + 20);
    }

    #[test]
    fn simultaneous_captions_match_the_single_pass_renderer() {
        use crate::document::{clip, empty_timeline};
        let mut project = empty_timeline("Captions".into(), [320, 180], [30, 1], 0xff183040, 48000);
        let mut top = clip(1, "上", 3, 20, ClipKind::Text);
        top.position_y = -36.;
        let mut bottom = clip(2, "下", 3, 20, ClipKind::Text);
        bottom.position_y = 36.;
        project.tracks[0].clips = vec![top, bottom];
        let expected = svvm_renderer::preview_bgra(&project, 0, 5, false).unwrap();
        assert!(render_bgra(&project, 0, 5, false).unwrap() == expected);
        assert!(render_bgra(&project, 0, 6, true).unwrap() == expected);
        project.background_argb = 0xff804020;
        assert!(render_bgra(&project, 0, 6, true).unwrap() != expected);
    }

    #[test]
    fn mouth_changes_keep_the_base_transform_and_caption() {
        use crate::document::{PortraitClip, PortraitRole, TextStyle, TrackKind, clip, track};
        if !crate::plugins::registry::isolated() { return; }
        let dir = tempfile::tempdir().unwrap();
        let pose = |name: &str, color| {
            let path = dir.path().join(name);
            image::RgbaImage::from_pixel(4, 4, image::Rgba(color)).save(&path).unwrap();
            path.to_string_lossy().into_owned()
        };
        let mut base = clip(1, "portrait", 0, 8, ClipKind::Image);
        base.source = Some(pose("closed.png", [255, 0, 0, 255]));
        base.portrait = Some(PortraitClip { character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: false });
        base.position_x = -80.;
        base.scale = 25.;
        let mut mouth = clip(2, "Mouth open", 2, 2, ClipKind::Image);
        mouth.source = Some(pose("open.png", [0, 255, 0, 255]));
        mouth.group_id = Some(7);
        let mut voice = clip(3, "speech", 0, 6, ClipKind::Audio);
        voice.group_id = Some(7);
        voice.voice = Some(serde_json::from_value(serde_json::json!({
            "character":"A", "text":"test", "spoken_text":"test", "speaker":0
        })).unwrap());
        let mut caption = clip(4, "Test", 0, 8, ClipKind::Text);
        caption.text_style = Some(TextStyle { font_size: 28, ..Default::default() });
        caption.position_y = 48.;
        let mut project = crate::document::empty_timeline("test".into(), [320, 180], [30, 1], 0xff000000, 48000);
        project.tracks = vec![
            track(1, "portrait", TrackKind::Mixed, vec![base]),
            track(2, "mouth", TrackKind::Mixed, vec![mouth]),
            track(3, "speech", TrackKind::Mixed, vec![voice]),
            track(4, "caption", TrackKind::Mixed, vec![caption]),
        ];
        let render = |p: &Project, frame| render_bgra(p, 0, frame, true).unwrap().2;
        let closed = render(&project, 1);
        let open = render(&project, 2);
        let sample = (90 * 320 + 80) * 4;
        assert_eq!(&closed[sample..sample+4], &[0, 0, 255, 255]);
        assert_eq!(&open[sample..sample+4], &[0, 255, 0, 255]);
        let draws = || COMPOSITOR.read().unwrap().as_ref().unwrap().draws
            .load(std::sync::atomic::Ordering::Relaxed);
        let before = draws();
        assert_eq!(closed, render(&project, 4));
        assert_eq!(open, render(&project, 2));
        if COMPOSITOR.read().unwrap().as_ref().unwrap().gpu.is_none() {
            assert_eq!(draws(), before);
        }
        let bottom = 115 * 320 * 4;
        assert_eq!(&closed[bottom..], &open[bottom..]);
        assert!(open[bottom..].chunks_exact(4).any(|p| p[0] > 180));
        project.tracks[3].clips[0].name = "Updated".into();
        assert_ne!(&render(&project, 2)[bottom..], &open[bottom..]);
        project.tracks[3].clips[0].text_style.as_mut().unwrap().display_interval_ms = 100.;
        assert!(render_bgra(&project, 0, 2, true).is_none());
    }

    #[test]
    fn camera_image_matches_reference_with_depth_sorting_and_rejects_blur() {
        use crate::document::{TrackKind, clip, track};
        use svvm_core::camera::CameraSettings;
        let path = std::env::temp_dir().join(format!("svvm-camera-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).save(&path).unwrap();
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.background_argb = 0xff000000;
        let mut image = clip(1, "image", 0, 2, ClipKind::Image);
        image.source = Some(path.to_string_lossy().into_owned());
        image.scale = 25.;
        image.position_x = 5.;
        image.position_y = -3.;
        image.depth.z = 400.;
        let mut clipped = image.clone();
        clipped.id = 2;
        clipped.depth.z = 899.;
        clipped.position_x = 3.;
        clipped.position_y = -1.;
        project.tracks = vec![
            track(1, "image", TrackKind::Mixed, vec![image]),
            track(2, "clipped", TrackKind::Mixed, vec![clipped]),
        ];
        project.camera = Some(CameraSettings { position: [3., -1., -100.], ..Default::default() });
        let actual = render_bgra(&project, 0, 0, false).unwrap();
        let expected = crate::scene_render::composite_bgra(&project, 0, 0, false).unwrap();
        assert_eq!((actual.0, actual.1), (expected.0, expected.1));
        // Ignore color rounding in FFmpeg; compare the entire visible silhouette.
        let mask = |pixels: &[u8]| pixels.chunks_exact(4).map(|p| p[2] > 128).collect::<Vec<_>>();
        let visible = mask(&actual.2);
        assert_eq!(visible, mask(&expected.2));
        assert!(visible[12 * 32 + 20] && !visible[12 * 32 + 10]);

        project.camera.as_mut().unwrap().aperture = 10.;
        assert!(render_bgra(&project, 0, 0, false).is_none());
        project.camera.as_mut().unwrap().aperture = 0.;
        project.tracks[0].clips[0].depth.ordered = true;
        assert_eq!(render_bgra(&project, 0, 0, false).unwrap().2, actual.2);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reuse_tracks_draw_inputs_and_preserves_padded_rows() {
        if !crate::plugins::registry::isolated() { return; }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("still.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255])).save(&path).unwrap();
        let mut project = Project::sample();
        project.width = 66;
        project.height = 32;
        project.background_argb = 0xff000000;
        let mut image = crate::document::clip(1, "still", 0, 10, ClipKind::Image);
        image.source = Some(path.to_string_lossy().into_owned());
        image.scale = 50.;
        project.tracks = vec![crate::document::track(1, "still", crate::document::TrackKind::Mixed, vec![image])];
        let draws = || COMPOSITOR.read().unwrap().as_ref().unwrap().draws
            .load(std::sync::atomic::Ordering::Relaxed);
        let first = render_bgra(&project, 0, 0, false).unwrap();
        if std::env::var_os("SVVM_TEST_VULKAN").is_some() {
            assert!(COMPOSITOR.read().unwrap().as_ref().unwrap().gpu.is_some());
        }
        assert_eq!(first.2.len(), 66 * 32 * 4);
        assert_eq!(first, render_bgra(&project, 0, 1, true).unwrap());
        assert_eq!(draws(), 1);
        project.background_argb = 0xff0000ff;
        let second = render_bgra(&project, 0, 2, true).unwrap();
        assert_eq!(&second.2[..4], &[255, 0, 0, 255]);
        assert_eq!(&first.2[..4], &[0, 0, 0, 255]);
        project.tracks[0].clips[0].position_x = 18.;
        let moved = render_bgra(&project, 0, 3, true).unwrap();
        let center = (16 * 66 + 33) * 4;
        assert_eq!(&second.2[center..center+4], &[0, 0, 255, 255]);
        assert_eq!(&moved.2[center..center+4], &[255, 0, 0, 255]);
        let mut overlay = project.tracks[0].clips[0].clone();
        overlay.id = 2;
        overlay.position_x = 0.;
        overlay.opacity = 50.;
        project.tracks.push(crate::document::track(2, "copy", crate::document::TrackKind::Mixed, vec![overlay]));
        let blended = render_bgra(&project, 0, 4, true).unwrap();
        assert!((126..=129).contains(&blended.2[center+2]));
        assert_eq!(draws(), 4);
        project.width = 64;
        let aligned = render_bgra(&project, 0, 5, true).unwrap();
        assert_eq!(aligned.2.len(), 64 * 32 * 4);
        assert_eq!(aligned, render_bgra(&project, 0, 6, true).unwrap());
        assert_eq!(draws(), 5);
    }

    #[test]
    fn overlaps_alpha_layers_on_gpu() {
        if !crate::plugins::registry::isolated() { return; }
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
        let disabled: crate::packages::Packages = serde_json::from_str(r#"["composite"]"#).unwrap();
        disabled.apply_preview_providers();
        assert!(render_bgra(&project, 0, 1, true).is_none());
        crate::packages::Packages::default().apply_preview_providers();
        let (_, _, repeated_pixels) = render_bgra(&project, 0, 1, true).unwrap();
        assert_eq!(pixels, repeated_pixels);
        let front = &mut project.tracks[0].clips[0];
        front.depth_test = true;
        front.depth.z = 100.;
        let (_, _, sorted) = render_bgra(&project, 0, 1, true).unwrap();
        assert_eq!(&sorted[(8 * 16 + 8) * 4..][..4], &[0, 0, 255, 255]);
        project.tracks[0].clips[0].depth_test = false;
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
