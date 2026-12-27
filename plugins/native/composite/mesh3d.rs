use super::{Arc, Clip, ClipKind, Mutex, Path, Project, SystemTime, TransformProperty as T};
use serde_json::Value;
use std::{collections::VecDeque, io::Read};

#[path = "mesh3d/assets.rs"]
mod assets;
use assets::{Asset, Part, decode, sidecar};
#[path = "mesh3d/gltf.rs"]
mod gltf;
#[path = "mesh3d/gpu.rs"]
mod gpu;
#[path = "mesh3d/model.rs"]
mod model;
#[path = "mesh3d/pmx.rs"]
mod pmx;
#[path = "mesh3d/primitive.rs"]
mod primitive;
#[path = "mesh3d/speech.rs"]
mod speech;
pub(crate) use primitive::sample_f32;

type Vertex = [f32; 10];
type Mesh = Vec<Vertex>;
#[derive(Clone)]
struct Draw {
    mesh: Arc<Mesh>,
    uv: Arc<Vec<[f32; 2]>>,
    texture: Option<Arc<image::RgbaImage>>,
    material: [f32; 4],
    params: [[f32; 4]; 5],
}

struct Entry {
    shape: Value,
    file: Option<(String, SystemTime, u64)>,
    asset: Asset,
    bytes: usize,
}

#[derive(Default)]
struct Renderer {
    gpu: Option<gpu::Gpu>,
    cache: VecDeque<Entry>,
    audio: speech::Audio,
    images: VecDeque<(String, SystemTime, Arc<image::RgbaImage>)>,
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

// Local rotations are uniforms. Dragging a handle must not reparse the file or
// re-upload static geometry, even on the first insertion of a rotation field.
fn same_asset(a: &Value, b: &Value) -> bool {
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return a == b;
    };
    let geometry = |key: &str| !matches!(key, "LocalRotX" | "LocalRotY" | "LocalRotZ");
    a.iter().all(|(k, v)| !geometry(k) || b.get(k) == Some(v))
        && b.keys().all(|k| !geometry(k) || a.contains_key(k))
}

fn lights(project: &Project, frame: u64) -> [f32; 2] {
    let mut values = [0.35, 0.];
    for clip in project
        .tracks
        .iter()
        .filter(|t| t.visible)
        .flat_map(|t| &t.clips)
    {
        if clip.hidden
            || frame < clip.start_frame
            || frame - clip.start_frame >= clip.duration_frames
        {
            continue;
        }
        let Some(shape) = clip.ymmp_opaque.as_ref().and_then(|m| m.shape.as_ref()) else {
            continue;
        };
        let p = &shape.shape_parameter;
        let sample = |key, base| {
            primitive::value(p, key, base, frame - clip.start_frame, clip.duration_frames)
        };
        match crate::ymmp::iyahon_type_name(&shape.shape_type2) {
            Some("Lighting.D3DEnvironmentShapePlugin") => {
                if p["OverrideIblAndAmbient"] == true {
                    values[0] = sample("IblIntensity", 0.65).clamp(0., 5.);
                }
                if p["WorkbenchEnableShadow"] == true {
                    values[1] = sample("WorkbenchShadowIntensity", 0.5).clamp(0., 1.);
                }
            }
            Some("Lighting.D3DLightShapePlugin") if p["CastShadow"] == true => values[1] = 1.,
            _ => {}
        }
    }
    values
}

impl Renderer {
    fn plane(
        &mut self,
        project: &Project,
        clip: &Clip,
        frame: u64,
        size: [u32; 2],
        fade: f32,
    ) -> Result<Draw, String> {
        use std::sync::LazyLock;
        static QUAD: LazyLock<Arc<Mesh>> = LazyLock::new(|| {
            Arc::new(
                [
                    [-0.5, 0.5],
                    [-0.5, -0.5],
                    [0.5, 0.5],
                    [0.5, 0.5],
                    [-0.5, -0.5],
                    [0.5, -0.5],
                ]
                .map(|[x, y]| [x, y, 0., 0., 0., 1., 1., 1., 1., 1.])
                .to_vec(),
            )
        });
        static UV: LazyLock<Arc<Vec<[f32; 2]>>> =
            LazyLock::new(|| Arc::new(QUAD.iter().map(|v| [v[0] + 0.5, 0.5 - v[1]]).collect()));
        let path = clip.source.as_deref().ok_or("Missing plane source")?;
        let mut texture = None;
        if matches!(clip.kind, ClipKind::Image) && Path::new(path).is_file() {
            let stamp = std::fs::metadata(path)
                .and_then(|m| m.modified())
                .map_err(|e| e.to_string())?;
            if let Some((_, _, img)) = self
                .images
                .iter()
                .find(|(p, t, _)| p == path && *t == stamp)
            {
                texture = Some(img.clone());
            } else if let Some(px) = super::decode(Path::new(path), 4096) {
                let img = Arc::new(
                    image::RgbaImage::from_raw(px.width, px.height, px.data)
                        .ok_or("Incomplete plane texture")?,
                );
                texture = Some(img.clone());
                self.images.push_front((path.to_owned(), stamp, img));
                let mut bytes = 0;
                self.images.truncate(24);
                self.images.retain(|(_, _, i)| {
                    bytes += i.len();
                    bytes <= 64 << 20
                });
            }
        }
        let (texture, w, h) = if let Some(img) = texture {
            let (w, h) = (img.width() as f32, img.height() as f32);
            let fit = if clip.native_image_size {
                1.
            } else {
                (project.width as f32 / w).min(project.height as f32 / h)
            };
            (img, w * fit, h * fit)
        } else {
            (
                Arc::new(svvm_renderer::export::plane_rgba(
                    project, clip, frame, size,
                )?),
                project.width as f32,
                project.height as f32,
            )
        };
        let at = |p| clip.value_at(p, frame);
        let scale = at(T::Scale) / 100.;
        Ok(Draw {
            mesh: QUAD.clone(),
            uv: UV.clone(),
            texture: Some(texture),
            material: [0.; 4],
            params: [
                [at(T::PositionX), -at(T::PositionY), at(T::PositionZ), 1000.],
                [
                    w * scale * if clip.flip_horizontal { -1. } else { 1. },
                    h * scale,
                    1.,
                    fade * at(T::Opacity) / 100.,
                ],
                [0., 0., -at(T::Rotation).to_radians(), 1.],
                [1.; 4],
                [project.width as f32, project.height as f32, 0., 0.],
            ],
        })
    }
    fn draw(
        &mut self,
        project: &Project,
        clip: &Clip,
        frame: u64,
        viewport: [f32; 4],
        fade: f32,
        light: [f32; 2],
    ) -> Result<Vec<Draw>, String> {
        let (shape, solid) = parameters(clip).ok_or("Unknown 3D item")?;
        let local = frame - clip.start_frame;
        let sample = |name, base| primitive::value(shape, name, base, local, clip.duration_frames);
        let embedded = shape["EmbeddedMeshData"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty());
        let model = embedded || !solid;
        let file = if !solid && !embedded {
            let path = clip
                .source
                .as_deref()
                .ok_or("モデルを再リンクするか3D Studioで変換してください")?;
            let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
            Some((
                path.to_owned(),
                m.modified().map_err(|e| e.to_string())?,
                m.len(),
            ))
        } else {
            None
        };
        let transient;
        let asset = if let Some(i) = self
            .cache
            .iter()
            .position(|e| e.file == file && same_asset(&e.shape, shape))
        {
            if i > 0 {
                let entry = self.cache.remove(i).unwrap();
                self.cache.push_front(entry);
            }
            &self.cache[0].asset
        } else {
            let asset = Asset::load(
                shape,
                clip.source.as_deref(),
                solid,
                local,
                clip.duration_frames,
            )?;
            let bytes = asset.bytes() + shape["EmbeddedMeshData"].as_str().map_or(0, str::len);
            if bytes > 192 << 20 || (!model && primitive::animated(shape)) {
                transient = asset;
                &transient
            } else {
                self.cache.push_front(Entry {
                    shape: shape.clone(),
                    file,
                    asset,
                    bytes,
                });
                self.cache.truncate(32);
                let mut total = 0;
                self.cache.retain(|entry| {
                    total += entry.bytes;
                    total <= 192 << 20
                });
                &self.cache[0].asset
            }
        };
        let tick = local as f32 * 30. * project.frame_rate_den as f32
            / project.frame_rate_num as f32
            * sample("VmdSpeed", 1.)
            + sample("VmdOffsetFrame", 0.);
        let vowels = self
            .audio
            .vowels(project, frame, shape, sample("LipSyncGain", 1.));
        let mut draws = asset.pose(tick, shape["VmdLoop"] == true, vowels)?;
        let at = |p| clip.value_at(p, frame);
        let units = if model && shape["NormalizeSize"] == false {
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
        for d in &mut draws {
            d.params = params;
            if solid || shape["OverrideMaterial"] == true {
                d.material[0] = sample("Metallic", 0.).clamp(0., 1.);
                d.material[1] = sample("Roughness", 0.5).clamp(0.04, 1.);
            }
            d.material[2] = sample("AmbientIntensity", light[0]).clamp(0., 5.);
            d.material[3] = sample("ShadowStrength", light[1]).clamp(0., 1.);
        }
        Ok(draws)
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
    let mut textures = std::collections::HashSet::new();
    let mut texture_bytes = 0;
    let lighting = lights(project, frame);
    for clip in clips {
        let opacity = fade(clip, frame, project);
        let start = draws.len();
        if matches(clip) {
            draws.extend(
                renderer
                    .draw(project, clip, frame, viewport, opacity, lighting)
                    .map_err(|e| format!("3D clip {}: {e}", clip.id))?,
            );
        } else {
            draws.push(renderer.plane(project, clip, frame, [w, h], opacity)?);
        }
        vertices += draws[start..].iter().map(|d| d.mesh.len()).sum::<usize>();
        for tex in draws[start..].iter().filter_map(|d| d.texture.as_ref()) {
            if textures.insert(Arc::as_ptr(tex)) {
                texture_bytes += tex.len();
            }
        }
        if vertices > 4_000_000 || draws.len() > 4096 || texture_bytes > 256 << 20 {
            return Err("3D scene exceeds the draw budget".into());
        }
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
