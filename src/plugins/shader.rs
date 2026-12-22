use bytemuck::{Pod, Zeroable};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
};

const MAX_DIMENSION: u32 = 4096;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const PARAM_COUNT: usize = 64;
const CACHE_LIMIT: usize = 1;
static GPU_CACHE: OnceLock<Mutex<Option<Arc<GpuPipeline>>>> = OnceLock::new();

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
struct SourceKey(PathBuf, u64, u128, u32, u32, u64);

fn source_cache() -> &'static Mutex<HashMap<SourceKey, Arc<Vec<u8>>>> {
    static CACHE: OnceLock<Mutex<HashMap<SourceKey, Arc<Vec<u8>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    params: [[f32; 4]; PARAM_COUNT / 4],
    time: f32,
    _padding: [f32; 3],
}

pub(crate) fn render(
    entry: &Path,
    parameters: &Value,
    source: Option<&Path>,
    output: &Path,
    size: [u32; 2],
    fps: [u32; 2],
    frames: u64,
    source_offset: f64,
    video: bool,
) -> Result<(), String> {
    render_span(
        entry,
        parameters,
        source,
        output,
        size,
        fps,
        frames,
        source_offset,
        video,
        0,
        frames,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

pub(crate) fn render_span(
    entry: &Path,
    parameters: &Value,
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
    let source_pixels = match source {
        Some(path) if !video => Some(load_source(path, width, height, 0.0)?),
        _ => None,
    };
    let gpu = gpu_pipeline(&shader)?;
    let device = &gpu.device;
    let queue = &gpu.queue;
    let image = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shader source"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if let Some(bytes) = source_pixels {
        queue.write_texture(
            image.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }
    let image_view = image.create_view(&Default::default());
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
        .collect();
    parameter_values.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let parameters: Vec<_> = parameter_values
        .into_iter()
        .take(PARAM_COUNT)
        .map(|(_, value)| match value {
            Value::Number(number) => number.as_f64().map(|number| (number, number)),
            Value::Object(ramp) => ramp
                .get("from")
                .and_then(Value::as_f64)
                .zip(ramp.get("to").and_then(Value::as_f64)),
            _ => None,
        })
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
    let bind_layout = &gpu.bind_layout;
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("shader bindings"),
        layout: &bind_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&image_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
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
    let mut video_reader = if video {
        let path = source.ok_or("video input requires a source path")?;
        let mut decoder = RunningChild(Command::new("ffmpeg")
            .args(["-v", "error", "-ss"])
            .arg(source_offset.to_string())
            .arg("-i")
            .arg(path)
            .args(["-an", "-vf"])
            .arg(format!(
                "fps={}/{},tpad=stop_mode=clone:stop=-1,scale={width}:{height}:force_original_aspect_ratio=decrease,format=rgba,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black@0"
            , fps[0], fps[1]))
            .args(["-frames:v"])
            .arg(frames.to_string())
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("動画入力用ffmpegを起動できません: {e}"))?);
        Some((
            decoder.0.stdout.take().ok_or("video ffmpeg stdout unavailable")?,
            decoder,
        ))
    } else {
        None
    };
    let mut video_pixels = video.then(|| vec![0; width as usize * height as usize * 4]);
    let rate = fps[0] as f64 / fps[1] as f64;
    for frame in 0..frames {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("shader render cancelled".into());
        }
        uniforms.params = [[0.0; 4]; PARAM_COUNT / 4];
        let progress = ramp_progress(first + frame, total);
        for (index, ramp) in parameters.iter().enumerate() {
            if let Some((from, to)) = ramp {
                let number = *from + (*to - *from) * progress;
                if number.is_finite() {
                    uniforms.params[index / 4][index % 4] = number as f32;
                }
            }
        }
        uniforms.time = frame_time(first + frame, rate);
        queue.write_buffer(&uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
        if let Some((reader, _)) = video_reader.as_mut() {
            use std::io::Read;
            let pixels = video_pixels.as_mut().unwrap();
            reader
                .read_exact(pixels)
                .map_err(|e| format!("動画入力フレーム読み込み失敗: {e}"))?;
            queue.write_texture(
                image.as_image_copy(),
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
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
    if let Some((reader, mut decoder)) = video_reader.take() {
        drop(reader);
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
    Ok(())
}

fn frame_time(frame: u64, rate: f64) -> f32 {
    (frame as f64 / rate) as f32
}

fn ramp_progress(frame: u64, total: u64) -> f64 {
    frame as f64 / total.saturating_sub(1).max(1) as f64
}

fn gpu_pipeline(shader: &str) -> Result<Arc<GpuPipeline>, String> {
    let cache = GPU_CACHE.get_or_init(|| Mutex::new(None));
    let mut cache = cache.lock().map_err(|_| "shader GPU cache lock poisoned")?;
    if cache.as_ref().is_some_and(|gpu| gpu.shader == shader) {
        return Ok(cache.as_ref().unwrap().clone());
    }
    let (device, queue) = if let Some(gpu) = cache.as_ref() {
        (gpu.device.clone(), gpu.queue.clone())
    } else {
        let adapter = pollster::block_on(async {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN,
                ..Default::default()
            });
            instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: None,
                    force_fallback_adapter: false,
                })
                .await
                .map_err(|e| format!("Vulkan GPU adapter unavailable: {e}"))
        })?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("SVVM shader"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("Vulkan device unavailable: {e}"))?
    };
    let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shader bindings"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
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
    let gpu = Arc::new(GpuPipeline {
        device,
        queue,
        bind_layout,
        pipeline,
        shader: shader.to_owned(),
    });
    *cache = Some(gpu.clone());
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

fn load_source(path: &Path, width: u32, height: u32, offset: f64) -> Result<Arc<Vec<u8>>, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("入力メディアを読めません: {e}"))?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let key = SourceKey(
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
        metadata.len(),
        modified,
        width,
        height,
        offset.to_bits(),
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
        .args(["-v", "error", "-ss"])
        .arg(offset.to_string())
        .arg("-i")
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
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, frame.clone());
    Ok(frame)
}

const PRELUDE: &str = r#"
struct Uniforms { params: array<vec4<f32>, 16>, time: f32, _padding0: f32, _padding1: f32, _padding2: f32 };
@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var source_image: texture_2d<f32>;
@group(0) @binding(2) var source_sampler: sampler;
fn param(index: u32) -> f32 { return uniforms.params[index / 4u][index % 4u]; }
fn sample_image(uv: vec2<f32>) -> vec4<f32> { return textureSample(source_image, source_sampler, uv); }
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
    fn renders_gpu_alpha_media() {
        let dir = std::env::temp_dir().join(format!("svvm-shader-smoke-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let shader = dir.join("smoke.wgsl");
        fs::write(&shader, "fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> { return vec4<f32>(uv.x, uv.y, 0.5, 0.5); }").unwrap();
        let output = dir.join("smoke.mov");
        if let Err(error) = render(&shader, &Value::Null, None, &output, [8, 8], [24, 1], 1, 0.0, false) {
            if error.starts_with("Vulkan GPU adapter unavailable:") {
                let _ = fs::remove_dir_all(dir);
                return;
            }
            panic!("{error}");
        }
        let decoded = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&output)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output()
            .unwrap();
        assert!(decoded.status.success());
        assert_eq!(decoded.stdout.len(), 8 * 8 * 4);
        assert!((decoded.stdout[3] as i16 - 128).abs() <= 1);
        let _ = fs::remove_dir_all(dir);
    }
}
