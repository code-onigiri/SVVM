use bytemuck::{Pod, Zeroable};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicU64, Ordering}},
};

const MAX_DIMENSION: u32 = 4096;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const PARAM_COUNT: usize = 64;
const CACHE_LIMIT: usize = 1;
// Keep adjacent passes warm when seeking through a shader stack.
static GPU_CACHE: Mutex<Vec<Arc<GpuPipeline>>> = Mutex::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);

// Capture before checking approval and recheck under each cache's publication lock.
#[derive(Clone, Copy)]
pub(super) struct Generation(u64);

impl Generation {
    pub(super) fn current() -> Self {
        Self(GENERATION.load(Ordering::Acquire))
    }

    pub(super) fn check(self) -> Result<(), String> {
        if self.0 != Self::current().0 {
            return Err("shader render cancelled".into());
        }
        Ok(())
    }
}

pub(super) fn invalidate() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    source_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    GPU_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

struct GpuPipeline {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bind_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    shader: String,
}

struct RunningChild(Child);

impl Drop for RunningChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct SourceKey(PathBuf, Stamp, u32, u32);

#[derive(Clone, Eq, Hash, PartialEq)]
pub(super) struct Stamp {
    size: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

pub(super) fn stamp(path: &Path) -> std::io::Result<Stamp> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let meta = path.metadata()?;
    Ok(Stamp {
        size: meta.len(),
        modified: meta.modified()?,
        #[cfg(unix)]
        identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
    })
}

fn source_cache() -> &'static Mutex<HashMap<SourceKey, Arc<Vec<u8>>>> {
    static CACHE: OnceLock<Mutex<HashMap<SourceKey, Arc<Vec<u8>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    params: [[f32; 4]; PARAM_COUNT / 4],
    time: f32,
    progress: f32,
    _padding: [f32; 2],
}

pub(super) struct Source {
    pub path: PathBuf,
    pub offset: f64,
    pub video: bool,
}

pub(super) fn render_sources(
    plugin: Option<&super::Plugin>,
    entry: &Path,
    parameters: &Value,
    sources: &[Source],
    output: &Path,
    size: [u32; 2],
    fps: [u32; 2],
    frames: u64,
) -> Result<(), String> {
    let generation = Generation::current();
    if let Some(plugin) = plugin {
        super::registry::ensure_active(plugin)?;
    }
    let primary = sources.first();
    render_single(
        generation,
        entry, parameters, primary.map(|s| s.path.as_path()), sources.get(1..).unwrap_or_default(),
        output, size, fps, frames, primary.map_or(0., |s| s.offset),
        primary.is_some_and(|s| s.video), 0, frames, &std::sync::atomic::AtomicBool::new(false),
    )
}

pub(super) fn render_stack_span(
    generation: Generation,
    passes: &[(PathBuf, Value, Vec<Source>)],
    source: Option<&Path>,
    output: &Path,
    size: [u32; 2],
    fps: [u32; 2],
    frames: u64,
    source_offset: f64,
    video: bool,
    first: u64,
    total: u64,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    if passes.is_empty() || passes.len() > PARAM_COUNT {
        return Err("shader effect stack is empty or too large".into());
    }
    let mut input = source.map(Path::to_owned);
    let mut input_video = video;
    let mut temporary = Vec::new();
    for (index, (entry, parameters, extras)) in passes.iter().enumerate() {
        let destination = if index + 1 == passes.len() {
            output.to_owned()
        } else {
            let path = output.with_extension(format!("pass-{index}.mov"));
            temporary.push(path.clone());
            path
        };
        let result = render_single(
            generation,
            entry, parameters, input.as_deref(), extras, &destination, size, fps, frames,
            if index == 0 { source_offset } else { 0. }, input_video, first, total, cancel,
        );
        if result.is_err() {
            for path in temporary { let _ = fs::remove_file(path); }
            return result;
        }
        input = Some(destination);
        input_video = true;
    }
    for path in temporary { let _ = fs::remove_file(path); }
    Ok(())
}

fn render_single(
    generation: Generation,
    entry: &Path,
    parameters: &Value,
    source: Option<&Path>,
    extras: &[Source],
    output: &Path,
    size: [u32; 2],
    fps: [u32; 2],
    frames: u64,
    source_offset: f64,
    video: bool,
    first: u64,
    total: u64,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    generation.check()?;
    let [width, height] = size;
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err("shader出力サイズが上限を超えています".into());
    }
    if fps[0] == 0
        || fps[1] == 0
        || frames == 0
        || frames > 1_000_000
        || total == 0
        || first.checked_add(frames).is_none_or(|end| end > total)
    {
        return Err("shaderのフレームレートまたはフレーム数が不正です".into());
    }
    if !source_offset.is_finite() || source_offset < 0.0 {
        return Err("shaderのsource_offsetが不正です".into());
    }
    if output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pam")) && frames != 1 {
        return Err("PAM output supports one frame only".into());
    }
    if video && source.is_none() {
        return Err("video input requires a source path".into());
    }
    let shader = fs::read_to_string(entry).map_err(|e| format!("WGSLを読み込めません: {e}"))?;
    if extras.len() > 7 || extras.iter().any(|s| !s.offset.is_finite() || s.offset < 0.) {
        return Err("WGSLの追加素材は7件まで、開始位置は0以上で指定してください。".into());
    }
    let gpu = gpu_pipeline(&shader, generation)?;
    let device = &gpu.device;
    let queue = &gpu.queue;
    let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let upload = |image: &wgpu::Texture, pixels: &[u8]| {
        queue.write_texture(
            image.as_image_copy(), pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height),
            }, extent,
        );
    };
    let mut views = Vec::with_capacity(8);
    let mut decoders = Vec::new();
    let inputs = std::iter::once((source, source_offset, video))
        .chain(extras.iter().map(|s| (Some(s.path.as_path()), s.offset, s.video)));
    for (slot, (path, offset, is_video)) in inputs.enumerate() {
        generation.check()?;
        let image = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shader source"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        views.push(image.create_view(&Default::default()));
        if let Some(path) = path {
            if is_video {
                let decoder = video_decoder(path, offset, size, fps, frames, if slot == 0 { 0 } else { first })?;
                decoders.push((slot, image, decoder));
            } else {
                upload(&image, load_source(path, width, height, generation)?.as_slice());
            }
        }
    }
    // Unbound slots share a single zero-initialized texel, never another material.
    if views.len() < 8 {
        let empty = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("empty shader slot"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        views.resize(8, empty.create_view(&Default::default()));
    }
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let mut uniforms = Uniforms::zeroed();
    let mut parameter_values: Vec<_> = parameters
        .as_object()
        .into_iter()
        .flat_map(|values| values.iter())
        .filter(|(key, _)| extras.is_empty() || key.as_str() != "inputs")
        .collect();
    parameter_values.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let parameters: Vec<_> = parameter_values
        .into_iter()
        .take(PARAM_COUNT)
        .map(|(_, value)| value)
        .collect();
    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shader parameters"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shader output"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&Default::default());
    let entries = std::array::from_fn::<_, 10, _>(|binding| wgpu::BindGroupEntry {
        binding: binding as u32,
        resource: match binding {
            0 => uniform_buffer.as_entire_binding(),
            9 => wgpu::BindingResource::Sampler(&sampler),
            i => wgpu::BindingResource::TextureView(&views[i - 1]),
        },
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("shader bindings"),
        layout: &gpu.bind_layout,
        entries: &entries,
    });
    let pipeline = &gpu.pipeline;
    let row_bytes = width * 4;
    let padded_bytes = row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shader readback"),
        size: u64::from(padded_bytes) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut packed_frame = (padded_bytes != row_bytes).then(|| vec![0; row_bytes as usize * height as usize]);
    let pam = output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pam"));
    let mut child = if pam {
        None
    } else {
        Some(RunningChild(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-y",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "rgba",
                    "-video_size",
                ])
                .arg(format!("{width}x{height}"))
                .arg("-framerate")
                .arg(format!("{}/{}", fps[0], fps[1]))
                .args(["-i", "pipe:0", "-an", "-c:v", "qtrle", "-pix_fmt", "argb", "-f", "mov"])
                .arg(output)
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("ffmpegを起動できません: {e}"))?,
        ))
    };
    let mut stdin = child.as_mut().and_then(|child| child.0.stdin.take());
    let mut video_pixels = vec![0; if decoders.is_empty() { 0 } else { width as usize * height as usize * 4 }];
    let rate = fps[0] as f64 / fps[1] as f64;
    for frame in 0..frames {
        generation.check()?;
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("shader render cancelled".into());
        }
        uniforms.params = [[0.0; 4]; PARAM_COUNT / 4];
        let progress = ramp_progress(first + frame, total);
        for (index, value) in parameters.iter().enumerate() {
            if let Some(number) = parameter_at(value, first + frame, progress)
                && number.is_finite()
            {
                uniforms.params[index / 4][index % 4] = number as f32;
            }
        }
        uniforms.time = frame_time(first + frame, rate);
        uniforms.progress = progress as f32;
        queue.write_buffer(&uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
        for (slot, image, decoder) in &mut decoders {
            use std::io::Read;
            decoder.0.stdout.as_mut().ok_or("video ffmpeg stdout unavailable")?
                .read_exact(&mut video_pixels)
                .map_err(|e| format!("動画入力 {slot} フレーム読み込み失敗: {e}"))?;
            upload(image, &video_pixels);
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("shader frame"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shader frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        generation.check()?;
        queue.submit(Some(encoder.finish()));
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        device
            .poll(wgpu::PollType::Wait)
            .map_err(|e| format!("GPU poll failed: {e}"))?;
        rx.recv()
            .map_err(|e| format!("GPU readback failed: {e}"))?
            .map_err(|e| format!("GPU map failed: {e}"))?;
        {
            generation.check()?;
            let mapped = slice.get_mapped_range();
            if let Some(packed) = packed_frame.as_mut() {
                for (dst, src) in packed
                    .chunks_exact_mut(row_bytes as usize)
                    .zip(mapped.chunks_exact(padded_bytes as usize))
                {
                    dst.copy_from_slice(&src[..row_bytes as usize]);
                }
                if let Some(stdin) = stdin.as_mut() {
                    stdin
                        .write_all(packed)
                        .map_err(|e| format!("ffmpegへのフレーム書き込み失敗: {e}"))?;
                } else {
                    write_pam(output, width, height, packed)?;
                }
            } else {
                if let Some(stdin) = stdin.as_mut() {
                    stdin
                        .write_all(&mapped[..row_bytes as usize * height as usize])
                        .map_err(|e| format!("ffmpegへのフレーム書き込み失敗: {e}"))?;
                } else {
                    write_pam(output, width, height, &mapped)?;
                }
            }
        }
        readback.unmap();
    }
    drop(stdin);
    for (_, _, mut decoder) in decoders {
        drop(decoder.0.stdout.take());
        let status = decoder.0.wait().map_err(|e| format!("動画入力ffmpeg待機失敗: {e}"))?;
        if !status.success() {
            return Err("動画入力ffmpegが失敗しました".into());
        }
    }
    if let Some(mut child) = child {
        let status = child.0.wait().map_err(|e| format!("ffmpeg待機失敗: {e}"))?;
        if !status.success() {
            return Err("ffmpeg出力失敗".into());
        }
    }
    generation.check()
}

fn video_decoder(
    path: &Path, offset: f64, [width, height]: [u32; 2], fps: [u32; 2], frames: u64, skip: u64,
) -> Result<RunningChild, String> {
    // Trim after fps conversion and padding, so a seek past a short input holds its last frame.
    Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file", "-threads", "1", "-ss"])
        .arg(offset.to_string()).arg("-i").arg(path)
        .args(["-an", "-filter_threads", "1", "-vf"])
        .arg(format!(
            "fps={}/{},tpad=stop_mode=clone:stop=-1,trim=start_frame={skip},setpts=PTS-STARTPTS,scale={width}:{height}:force_original_aspect_ratio=decrease,format=rgba,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black@0",
            fps[0], fps[1]))
        .arg("-frames:v").arg(frames.to_string())
        .args(["-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map(RunningChild)
        .map_err(|e| format!("動画入力用ffmpegを起動できません: {e}"))
}

fn frame_time(frame: u64, rate: f64) -> f32 {
    (frame as f64 / rate) as f32
}
pub(super) fn parameter_at(value: &Value, frame: u64, progress: f64) -> Option<f64> {
    if let Some(number) = value.as_f64() {
        return Some(number);
    }
    if let Some(frames) = value.get("keyframes").and_then(Value::as_array) {
        let first = frames.first()?;
        let last = frames.last()?;
        let first_frame = first.get("frame")?.as_u64()?;
        let last_frame = last.get("frame")?.as_u64()?;
        let first_value = first.get("value")?.as_f64()?;
        let last_value = last.get("value")?.as_f64()?;
        if frame <= first_frame { return Some(first_value); }
        if frame >= last_frame { return Some(last_value); }
        let next = frames.partition_point(|p| p["frame"].as_u64().is_some_and(|f| f <= frame));
        let left = frames.get(next.checked_sub(1)?)?;
        let right = frames.get(next)?;
        let a = left.get("frame")?.as_u64()?;
        let b = right.get("frame")?.as_u64()?;
        let from = left.get("value")?.as_f64()?;
        let to = right.get("value")?.as_f64()?;
        return Some(from + (to - from) * (frame - a) as f64 / (b - a) as f64);
    }
    value.get("from").and_then(Value::as_f64)
        .zip(value.get("to").and_then(Value::as_f64))
        .map(|(from, to)| from + (to - from) * progress)
}


fn ramp_progress(frame: u64, total: u64) -> f64 {
    frame as f64 / total.saturating_sub(1).max(1) as f64
}

fn gpu_pipeline(shader: &str, generation: Generation) -> Result<Arc<GpuPipeline>, String> {
    let mut cache = GPU_CACHE.lock().map_err(|_| "shader GPU cache lock poisoned")?;
    generation.check()?;
    if let Some(index) = cache.iter().rposition(|gpu| gpu.shader == shader) {
        cache[index..].rotate_left(1);
        return Ok(cache.last().unwrap().clone());
    }
    let (device, queue) = if let Some(gpu) = cache.last() {
        (gpu.device.clone(), gpu.queue.clone())
    } else {
        let adapter = pollster::block_on(async {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN | wgpu::Backends::METAL,
                ..Default::default()
            });
            instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: None,
                    force_fallback_adapter: false,
                })
                .await
                .map_err(|e| format!("GPU adapter unavailable: {e}"))
        })?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("SVVM shader"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("GPU device unavailable: {e}"))?
    };
    let entries = std::array::from_fn::<_, 10, _>(|binding| wgpu::BindGroupLayoutEntry {
        binding: binding as u32,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: match binding {
            0 => wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            9 => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            _ => wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        },
        count: None,
    });
    let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shader bindings"),
        entries: &entries,
    });
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("user WGSL"),
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{shader}", PRELUDE).into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("shader pipeline"),
        bind_group_layouts: &[&bind_layout],
        push_constant_ranges: &[],
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shader pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    });
    if let Some(error) = pollster::block_on(device.pop_error_scope()) {
        return Err(format!("invalid WGSL shader: {error}"));
    }
    generation.check()?;
    let gpu = Arc::new(GpuPipeline {
        device,
        queue,
        bind_layout,
        pipeline,
        shader: shader.to_owned(),
    });
    if cache.len() == 8 {
        cache.remove(0);
    }
    cache.push(gpu.clone());
    Ok(gpu)
}

fn write_pam(path: &Path, width: u32, height: u32, pixels: &[u8]) -> Result<(), String> {
    let mut file = fs::File::create(path).map_err(|e| format!("preview output create failed: {e}"))?;
    write!(
        file,
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    )
    .and_then(|_| file.write_all(pixels))
    .map_err(|e| format!("preview output write failed: {e}"))
}

fn load_source(path: &Path, width: u32, height: u32, generation: Generation) -> Result<Arc<Vec<u8>>, String> {
    let key = SourceKey(
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
        stamp(path).map_err(|e| format!("入力メディアを読めません: {e}"))?,
        width,
        height,
    );
    if let Some(frame) = source_cache()
        .lock()
        .map_err(|_| "source cache lock poisoned")?
        .get(&key)
        .cloned()
    {
        return Ok(frame);
    }
    let expected = width as usize * height as usize * 4;
    let result = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf"])
        .arg(format!(
            "scale={width}:{height}:force_original_aspect_ratio=decrease,format=rgba,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black@0"
        ))
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .output()
        .map_err(|e| format!("入力用ffmpegを起動できません: {e}"))?;
    if !result.status.success() || result.stdout.len() != expected {
        return Err(format!(
            "入力メディアの先頭フレームを読めません: {}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    let frame = Arc::new(result.stdout);
    let mut cache = source_cache().lock().map_err(|_| "source cache lock poisoned")?;
    generation.check()?;
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, frame.clone());
    Ok(frame)
}

const PRELUDE: &str = r#"
struct Uniforms { params: array<vec4<f32>, 16>, time: f32, progress: f32, _padding1: f32, _padding2: f32 };
@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var source_image: texture_2d<f32>;
@group(0) @binding(2) var input_image_1: texture_2d<f32>;
@group(0) @binding(3) var input_image_2: texture_2d<f32>;
@group(0) @binding(4) var input_image_3: texture_2d<f32>;
@group(0) @binding(5) var input_image_4: texture_2d<f32>;
@group(0) @binding(6) var input_image_5: texture_2d<f32>;
@group(0) @binding(7) var input_image_6: texture_2d<f32>;
@group(0) @binding(8) var input_image_7: texture_2d<f32>;
@group(0) @binding(9) var source_sampler: sampler;
fn param(index: u32) -> f32 { return uniforms.params[index / 4u][index % 4u]; }
fn sample_image(uv: vec2<f32>) -> vec4<f32> { return sample_input(0u, uv); }
/// Samples an explicitly declared texture slot (0 is the primary clip).
fn sample_input(slot: u32, uv: vec2<f32>) -> vec4<f32> {
    switch slot {
        case 0u: { return textureSampleLevel(source_image, source_sampler, uv, 0.0); }
        case 1u: { return textureSampleLevel(input_image_1, source_sampler, uv, 0.0); }
        case 2u: { return textureSampleLevel(input_image_2, source_sampler, uv, 0.0); }
        case 3u: { return textureSampleLevel(input_image_3, source_sampler, uv, 0.0); }
        case 4u: { return textureSampleLevel(input_image_4, source_sampler, uv, 0.0); }
        case 5u: { return textureSampleLevel(input_image_5, source_sampler, uv, 0.0); }
        case 6u: { return textureSampleLevel(input_image_6, source_sampler, uv, 0.0); }
        case 7u: { return textureSampleLevel(input_image_7, source_sampler, uv, 0.0); }
        default: { return vec4<f32>(0.0); }
    }
}
struct VertexOut { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    var out: VertexOut;
    out.position = vec4<f32>(positions[index], 0.0, 1.0);
    out.uv = vec2<f32>((positions[index].x + 1.0) * 0.5, (1.0 - positions[index].y) * 0.5);
    return out;
}
@fragment fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    return effect(input.uv, sample_image(input.uv), uniforms.time);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_time_and_ramps_match_full_clip_frames() {
        let rate = 30000.0 / 1001.0;
        let (first, local) = (17, 3);
        let absolute = first + local;
        assert_eq!(frame_time(absolute, rate), (20.0 / rate) as f32);
        assert_eq!(ramp_progress(absolute, 300), 20.0 / 299.0);
        assert_eq!(ramp_progress(0, 1), 0.0);
    }

    #[test]
    fn numeric_keyframes_interpolate_and_hold_endpoints() {
        let curve = serde_json::json!({"keyframes":[
            {"frame":2,"value":4.0}, {"frame":6,"value":12.0}
        ]});
        assert_eq!(parameter_at(&curve, 0, 0.0), Some(4.0));
        assert_eq!(parameter_at(&curve, 4, 0.0), Some(8.0));
        assert_eq!(parameter_at(&curve, 9, 0.0), Some(12.0));
    }

    #[test]
    fn standard_visual_packages_compile() {
        for id in ["org.svvm.stylize", "org.svvm.backdrops", "org.svvm.optics", "org.svvm.wipes",
            "org.svvm.atmosphere", "org.svvm.glass", "org.svvm.print"] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/examples").join(id);
            let pack = super::super::parse_manifest(&fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap();
            for cmd in pack.commands {
                let source = fs::read_to_string(dir.join(cmd.entry)).unwrap();
                gpu_pipeline(&source, Generation::current()).unwrap();
            }
        }
    }

    #[test]
    fn mixes_still_and_video_slots_across_ordered_passes_and_seeks() {
        let dir = std::env::temp_dir().join(format!("svvm-shader-slots-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let red = dir.join("red.pam");
        let green = dir.join("green.pam");
        write_pam(&red, 4, 4, &[255, 0, 0, 255].repeat(16)).unwrap();
        write_pam(&green, 4, 4, &[0, 255, 0, 255].repeat(16)).unwrap();
        let shader = |name: &str, expression: &str| {
            let path = dir.join(name);
            fs::write(&path, format!(
                "fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {{ return {expression}; }}"
            )).unwrap();
            path
        };
        let blue = dir.join("blue.mov");
        let ramp = shader("ramp.wgsl", "vec4<f32>(0., 0., uniforms.progress, 1.)");
        render_sources(None, &ramp, &Value::Null, &[], &blue, [4, 4], [24, 1], 2).unwrap();
        let blend = shader("blend.wgsl",
            "color * 0.5 + sample_input(1u, uv) * 0.25 + sample_input(2u, uv) * 0.25");
        let swap = shader("swap.wgsl", "color.bgra");
        let passes = [
            (blend, Value::Null, vec![
                Source { path: green, offset: 0., video: false },
                Source { path: blue, offset: 0., video: true },
            ]),
            (swap, Value::Null, vec![]),
        ];
        let render = |path: &Path, first, frames| {
            render_stack_span(Generation::current(), &passes, Some(&red), path, [4, 4], [24, 1], frames, 0., false,
                first, 2, &std::sync::atomic::AtomicBool::new(false)).unwrap();
        };
        let movie = dir.join("combined.mov");
        render(&movie, 0, 2);
        let pixels = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&movie)
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).output().unwrap();
        assert!(pixels.status.success());
        assert_eq!(&pixels.stdout[..64], &[0, 64, 128, 255].repeat(16));
        assert_eq!(&pixels.stdout[64..], &[64, 64, 128, 255].repeat(16));
        let preview = dir.join("seek.pam");
        render(&preview, 1, 1);
        assert!(fs::read(preview).unwrap().ends_with(&pixels.stdout[64..]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn renders_gpu_alpha_media() {
        let dir = std::env::temp_dir().join(format!("svvm-shader-smoke-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let shader = dir.join("smoke.wgsl");
        fs::write(&shader, "fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> { return vec4<f32>(uv.x, uv.y, 0.5, 0.5); }").unwrap();
        let output = dir.join("smoke.mov");
        render_sources(None, &shader, &Value::Null, &[], &output, [8, 8], [24, 1], 1).unwrap();
        let decoded = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&output)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output()
            .unwrap();
        assert!(decoded.status.success());
        assert_eq!(decoded.stdout.len(), 8 * 8 * 4);
        for (index, pixel) in decoded.stdout.chunks_exact(4).enumerate() {
            let expected = [16 + (index % 8) * 32, 16 + (index / 8) * 32, 128, 128];
            for (&channel, value) in pixel.iter().zip(expected) {
                assert!(value.abs_diff(channel as usize) <= 2, "pixel {index}: {pixel:?}, expected {expected:?}");
            }
        }
        let _ = fs::remove_dir_all(dir);
    }
}
