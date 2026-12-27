use super::{Arc, Clip, ClipKind, Mutex, Path, Project, SystemTime, TransformProperty as T};
use serde_json::Value;
use std::{collections::VecDeque, io::Read};

#[path = "mesh3d/gpu.rs"]
mod gpu;
#[path = "mesh3d/model.rs"]
mod model;
#[path = "mesh3d/primitive.rs"]
mod primitive;

type Vertex = [f32; 10];
type Mesh = Vec<Vertex>;
struct Draw {
    mesh: Arc<Mesh>,
    params: [[f32; 4]; 5],
}

struct Entry {
    shape: Value,
    file: Option<(String, SystemTime, u64)>,
    mesh: Arc<Mesh>,
}

#[derive(Default)]
struct Renderer {
    gpu: Option<gpu::Gpu>,
    cache: VecDeque<Entry>,
}

static STATE: Mutex<Option<Renderer>> = Mutex::new(None);

pub(super) fn set_enabled(enabled: bool) {
    svvm_renderer::set_mesh_renderer(matches, render);
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if enabled != state.is_some() {
        *state = enabled.then(Renderer::default);
    }
}

fn parameters(clip: &Clip) -> Option<(&Value, bool)> {
    let shape = clip.ymmp_opaque.as_ref()?.shape.as_ref()?;
    let primitive = match crate::ymmp::iyahon_type_name(&shape.shape_type2)? {
        "Model3D.D3DPrimitiveShapePlugin" => true,
        "Model3D.D3DModelShapePlugin" => false,
        _ => return None,
    };
    Some((&shape.shape_parameter, primitive))
}

pub(super) fn matches(clip: &Clip) -> bool {
    matches!(clip.kind, ClipKind::Image) && parameters(clip).is_some()
}

fn tint(value: &Value) -> [f32; 4] {
    let Some(hex) = value.as_str().and_then(|s| s.strip_prefix('#')) else {
        return [1.; 4];
    };
    let Ok(color) = u32::from_str_radix(hex, 16) else {
        return [1.; 4];
    };
    let [a, r, g, b] = color.to_be_bytes();
    [r, g, b, if hex.len() == 6 { 255 } else { a }].map(|c| c as f32 / 255.)
}

fn align(mesh: &mut Mesh, normalize: bool, ground: bool) -> Result<(), String> {
    if mesh.is_empty() || mesh.len() > 1_000_000 || mesh.iter().flatten().any(|x| !x.is_finite()) {
        return Err("Invalid or oversized 3D geometry".into());
    }
    if !normalize && !ground {
        return Ok(());
    }
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for v in &*mesh {
        for i in 0..3 {
            min[i] = min[i].min(v[i]);
            max[i] = max[i].max(v[i]);
        }
    }
    let mut origin = [0.; 3];
    let mut factor = 1.;
    if normalize {
        let mut span = 0f32;
        for i in 0..3 {
            span = span.max(max[i] - min[i]);
            origin[i] = min[i] + (max[i] - min[i]) * 0.5;
        }
        if !span.is_finite() || span < 1e-12 {
            return Err("Degenerate 3D model".into());
        }
        factor = 300. / span;
    }
    if ground {
        origin[1] = min[1]
    }
    for v in mesh {
        for i in 0..3 {
            v[i] = (v[i] - origin[i]) * factor;
        }
    }
    Ok(())
}

impl Renderer {
    fn draw(
        &mut self,
        clip: &Clip,
        frame: u64,
        viewport: [f32; 4],
        fade: f32,
    ) -> Result<Draw, String> {
        let (shape, solid) = parameters(clip).ok_or("Unknown 3D item")?;
        let local = frame - clip.start_frame;
        let sample = |name, base| primitive::value(shape, name, base, local, clip.duration_frames);
        let embedded = shape["EmbeddedMeshData"]
            .as_str()
            .filter(|s| !s.trim().is_empty());
        let file = if !solid && embedded.is_none() {
            // Use only the media path verified at import, never follow opaque JSON references.
            let path = clip
                .source
                .as_deref()
                .ok_or("OBJを再リンクするか、3D Studioでモデルを変換してください")?;
            if !Path::new(path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("obj"))
            {
                return Err("Expected an OBJ model".into());
            }
            let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
            if !m.is_file() || m.len() > 32 * 1024 * 1024 {
                return Err("OBJ requires a regular file up to 32 MiB".into());
            }
            Some((
                path.to_owned(),
                m.modified().map_err(|e| e.to_string())?,
                m.len(),
            ))
        } else {
            None
        };
        let model = embedded.is_some() || file.is_some();
        let normalize = model && shape["NormalizeSize"].as_bool().unwrap_or(true);
        let animated = !model && primitive::animated(shape);
        let hit = self
            .cache
            .iter()
            .position(|e| e.file == file && e.shape == *shape);
        let mesh = if let Some(i) = hit {
            let entry = self.cache.remove(i).unwrap();
            let mesh = entry.mesh.clone();
            self.cache.push_front(entry);
            mesh
        } else {
            let mut mesh = if let Some(data) = embedded {
                model::embedded(data)?
            } else if let Some((path, _, len)) = &file {
                let mut buf = Vec::with_capacity(*len as usize);
                std::fs::File::open(path)
                    .and_then(|f| f.take(len + 1).read_to_end(&mut buf))
                    .map_err(|e| e.to_string())?;
                if buf.len() as u64 != *len {
                    return Err("OBJ changed while reading".into());
                }
                model::obj(&buf)?
            } else {
                primitive::build(shape, local, clip.duration_frames)?
            };
            align(
                &mut mesh,
                normalize,
                shape["GroundToOrigin"].as_bool().unwrap_or(false),
            )?;
            let mesh = Arc::new(mesh);
            if !animated {
                self.cache.push_front(Entry {
                    shape: shape.clone(),
                    file,
                    mesh: mesh.clone(),
                });
                let mut bytes = 0;
                self.cache.truncate(32);
                self.cache.retain(|e| {
                    bytes += e.mesh.capacity() * size_of::<Vertex>()
                        + e.shape["EmbeddedMeshData"].as_str().map_or(0, str::len);
                    bytes <= 96 * 1024 * 1024
                });
            }
            mesh
        };
        let at = |p| clip.value_at(p, frame);
        let units = if model && !normalize {
            sample("UnitScale", 100.)
        } else {
            1.
        };
        let scale = units * at(T::Scale) * sample("ModelScale", 100.) / 1_000_000.;
        let params = [
            [at(T::PositionX), -at(T::PositionY), at(T::PositionZ), 1000.],
            [
                scale * sample("ScaleX", 100.) * if clip.flip_horizontal { -1. } else { 1. },
                scale * sample("ScaleY", 100.),
                scale * sample("ScaleZ", 100.),
                fade * at(T::Opacity) / 100.,
            ],
            [
                -sample("LocalRotX", 0.).to_radians(),
                sample("LocalRotY", 0.).to_radians(),
                -(sample("LocalRotZ", 0.) + at(T::Rotation)).to_radians(),
                u8::from(clip.unlit) as f32,
            ],
            tint(&shape[if solid { "BaseColor" } else { "TintColor" }]),
            viewport,
        ];
        if params.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Invalid 3D transform".into());
        }
        Ok(Draw { mesh, params })
    }
}

fn render(
    project: &Project,
    clips: &[&Clip],
    frame: u64,
    [w, h]: [u32; 2],
    fade: fn(&Clip, u64, &Project) -> f32,
) -> Result<Vec<u8>, String> {
    let mut state = STATE.lock().map_err(|_| "3D renderer unavailable")?;
    let renderer = state
        .as_mut()
        .ok_or("3D描画には「合成・参照マット」を有効にしてください")?;
    let viewport = [project.width as f32, project.height as f32, 0., 0.];
    let mut draws = Vec::new();
    let mut vertices = 0;
    for clip in clips {
        let draw = renderer
            .draw(clip, frame, viewport, fade(clip, frame, project))
            .map_err(|e| format!("3D clip {}: {e}", clip.id))?;
        vertices += draw.mesh.len();
        if vertices > 4_000_000 || draws.len() >= 4096 {
            return Err("3D scene exceeds the draw budget".into());
        }
        draws.push(draw);
    }
    draws.sort_by(|a, b| a.params[0][2].total_cmp(&b.params[0][2]));
    if renderer.gpu.is_none() {
        renderer.gpu = Some(gpu::Gpu::new()?);
    }
    renderer.gpu.as_mut().unwrap().render(w, h, &draws)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{TrackKind, YmmpOpaque, YmmpOpaqueShape, clip, track};

    #[test]
    fn crossing_disks_use_per_pixel_depth_and_follow_timeline() {
        if !crate::plugins::registry::isolated() {
            return;
        }
        let mut p =
            crate::document::empty_timeline("Depth".into(), [128, 96], [30, 1], 0xff000000, 48000);
        let disk = |id, color: &str, angle: f32| {
            let mut c = clip(id, "disk", 0, 3, ClipKind::Image);
            c.unlit = true;
            c.ymmp_opaque = Some(Box::new(YmmpOpaque {
                shape: Some(Box::new(YmmpOpaqueShape {
                    shape_type2: "Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapePlugin, Iyahon_D3D11Renderer_Core".into(),
                    shape_parameter: serde_json::json!({"ShapeKind":13, "BaseColor":color, "LocalRotY":angle, "ModelScale":30}),
                    shape_type: None,
                })),
                effects: Vec::new(),
            }));
            track(id, "3D", TrackKind::Video, vec![c])
        };
        p.tracks = vec![disk(1, "#FFFF0000", 45.), disk(2, "#FF0000FF", -45.)];
        set_enabled(true);
        let preview = |project: &Project| svvm_renderer::preview_bgra(project, 0, 0, true);
        let pixel = |pixels: &[u8], x: usize| {
            let i = 4 * (48 * 128 + x);
            <[u8; 4]>::try_from(&pixels[i..i + 4]).unwrap()
        };
        let (_, _, first) = preview(&p).unwrap();
        assert_eq!(pixel(&first, 48), [0, 0, 255, 255]);
        assert_eq!(pixel(&first, 80), [255, 0, 0, 255]);
        p.tracks.reverse();
        let (_, _, second) = preview(&p).unwrap();
        for x in [48, 80] {
            assert_eq!(pixel(&second, x), pixel(&first, x));
        }
        p.tracks[1].clips[0].position_x = 120.;
        let (_, _, third) = preview(&p).unwrap();
        assert_eq!(pixel(&third, 48), [255, 0, 0, 255]);
        set_enabled(false);
        assert!(preview(&p).is_err());
        set_enabled(true);
        assert_eq!(preview(&p).unwrap().2, third);
    }
}
