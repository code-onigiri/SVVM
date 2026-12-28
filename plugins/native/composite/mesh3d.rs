use super::{Arc, Clip, ClipKind, Mutex, Path, Project, SystemTime, TransformProperty as T};
use serde_json::Value;
use std::{collections::VecDeque, io::Read};

#[path = "mesh3d/camera.rs"]
mod camera;
pub(crate) use camera::camera_key;
#[path = "mesh3d/deform.rs"]
mod deform;
#[path = "mesh3d/instances.rs"]
mod instances;
#[path = "mesh3d/material.rs"]
mod material;
#[path = "mesh3d/nodes.rs"]
mod nodes;
pub(crate) use nodes::sample_node;
#[path = "mesh3d/parts.rs"]
mod parts;
#[path = "mesh3d/post.rs"]
mod post;
#[path = "mesh3d/projection.rs"]
mod projection;
#[path = "mesh3d/reactive.rs"]
mod reactive;
#[path = "mesh3d/shading.rs"]
mod shading;
use material::Extra;
#[path = "mesh3d/assets.rs"]
mod assets;
use assets::{Asset, Part, decode, sidecar};
#[path = "mesh3d/gltf.rs"]
mod gltf;
#[path = "mesh3d/gpu.rs"]
mod gpu;
#[path = "mesh3d/lighting.rs"]
mod lighting;
use lighting::Lighting;
#[path = "mesh3d/model.rs"]
mod model;
#[path = "mesh3d/pmx.rs"]
pub(crate) mod pmx;
#[path = "mesh3d/primitive.rs"]
mod primitive;
#[path = "mesh3d/speech.rs"]
mod speech;
#[path = "mesh3d/video.rs"]
mod video;
pub(crate) use primitive::sample_f32;

type Vertex = [f32; 10];
type Mesh = Vec<Vertex>;
#[derive(Clone, Default)]
struct Draw {
    name: Arc<str>,
    extra: Extra,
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

enum ImageSource {
    File(String, SystemTime),
    Caption(Vec<u8>),
}

#[derive(Default)]
struct Renderer {
    gpu: Option<gpu::Gpu>,
    cache: VecDeque<Entry>,
    audio: speech::Audio,
    mix: reactive::Window,
    environment: lighting::Environment,
    videos: video::Streams,
    images: VecDeque<(ImageSource, Arc<image::RgbaImage>)>,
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

fn effects(clip: &Clip) -> impl Iterator<Item = (&str, &crate::document::YmmpOpaqueEffect)> {
    clip.ymmp_opaque
        .iter()
        .flat_map(|m| &m.effects)
        .filter_map(|entry| {
            let e = &entry.value;
            if !matches!(entry.field.as_str(), "VideoEffects" | "TachieFaceEffects")
                || e["IsEnabled"] == false
            {
                return None;
            }
            let name = crate::ymmp::iyahon_type_name(e["$type"].as_str()?)?;
            let kind = name
                .strip_prefix("D3DEffect.Effects.")
                .or_else(|| name.strip_prefix("CameraPath."))?;
            matches!(
                kind,
                "CubeD3DVideoEffect"
                    | "SphereD3DVideoEffect"
                    | "ExtrusionD3DVideoEffect"
                    | "D3DModifierVideoEffect"
                    | "D3DMeshDeformVideoEffect"
                    | "D3DRandomPlacementVideoEffect"
                    | "ParticleD3DVideoEffect"
                    | "D3DMaterialVideoEffect"
                    | "D3DCenterPointVideoEffect"
                    | "D3DCameraPathVideoEffect"
                    | "D3DOutlineVideoEffect"
                    | "D3DDepthOfFieldVideoEffect"
                    | "D3DAtmosphereVideoEffect"
            )
            .then_some((kind, entry))
        })
}

pub(super) fn matches(clip: &Clip) -> bool {
    if clip.ymmp_opaque.is_none() {
        return false;
    }
    if clip.ymmp_opaque.as_ref().is_some_and(|m| m.shape.is_some()) {
        return matches!(clip.kind, ClipKind::Image) && parameters(clip).is_some();
    }
    !matches!(clip.kind, ClipKind::Audio)
        && clip.layer_item.is_none()
        && clip.transition.is_none()
        && effects(clip).next().is_some()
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
    let geometry = |key: &str| {
        !matches!(
            key,
            "LocalRotX" | "LocalRotY" | "LocalRotZ" | "PartVisibilityData" | "_svvm_view"
                | "ModifierStackData" | "NodeGraph"
        )
    };
    a.iter().all(|(k, v)| !geometry(k) || b.get(k) == Some(v))
        && b.keys().all(|k| !geometry(k) || a.contains_key(k))
}

// The UI never decodes models or waits for a GPU frame to finish.
pub(crate) fn mesh_part_names(clip: &Clip) -> Vec<String> {
    let Some((shape, _)) = parameters(clip) else {
        return Vec::new();
    };
    let Ok(state) = STATE.try_lock() else {
        return Vec::new();
    };
    state
        .as_ref()
        .and_then(|renderer| {
            renderer.cache.iter().find(|entry| {
                entry.file.as_ref().map(|(name, _, _)| name.as_str()) == clip.source.as_deref()
                    && same_asset(&entry.shape, shape)
            })
        })
        .map(|entry| entry.asset.names.clone())
        .unwrap_or_default()
}

pub(crate) fn rig_controls(clip: &Clip) -> Option<Arc<[Vec<String>; 2]>> {
    let (shape, _) = parameters(clip)?;
    let path = if shape["EmbeddedMeshData"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        None
    } else {
        clip.source.as_deref()
    };
    let state = STATE.try_lock().ok()?;
    let entry =
        state.as_ref()?.cache.iter().find(|e| {
            e.file.as_ref().map(|f| f.0.as_str()) == path && same_asset(&e.shape, shape)
        })?;
    Some(entry.asset.controls.clone())
}

pub(crate) fn editable_mesh(clip: &Clip) -> Result<Value, String> {
    let (shape, _) = parameters(clip).ok_or("モデルがありません")?;
    if let Some(text) = shape["EmbeddedMeshData"].as_str().filter(|s| !s.is_empty()) {
        return serde_json::from_str(&model::embedded_text(text)?).map_err(|e| e.to_string());
    }
    let surfaces: Vec<_> = {
        let state = STATE.try_lock().map_err(|_| "描画中です")?;
        let entry = state
            .as_ref()
            .and_then(|r| {
                r.cache.iter().find(|e| {
                    e.file.as_ref().map(|f| f.0.as_str()) == clip.source.as_deref()
                        && same_asset(&e.shape, shape)
                })
            })
            .ok_or("モデルをプレビューしてください")?;
        entry
            .asset
            .surfaces
            .iter()
            .map(|d| (d.name.clone(), d.mesh.clone()))
            .collect()
    };
    mesh_data(surfaces)
}

fn mesh_data(surfaces: Vec<(Arc<str>, Arc<Mesh>)>) -> Result<Value, String> {
    if surfaces.is_empty() {
        return Err("アニメーション中のモデルは静的メッシュに変換できません".into());
    }
    let mut points = vec![];
    let mut faces = vec![];
    let mut indices = std::collections::HashMap::new();
    let mut parts = vec![];
    let mut fp = vec![];
    for (name, mesh) in surfaces {
        if faces.len() + mesh.len() / 3 > 50000 {
            return Err("編集は5万面までです".into());
        }
        for tri in mesh.chunks_exact(3) {
            let face: [usize; 3] = std::array::from_fn(|i| {
                let pos = [tri[i][0], tri[i][1], tri[i][2]];
                *indices.entry(pos.map(f32::to_bits)).or_insert_with(|| {
                    let id = points.len() / 3;
                    points.extend(pos);
                    id
                })
            });
            faces.push(face);
            fp.push(parts.len());
        }
        parts.push(name.to_string());
    }
    Ok(serde_json::json!({"p":points,"f":faces,"pt":parts,"fp":fp}))
}

impl Renderer {
    fn image(&mut self, path: &str, map: bool) -> Result<Option<Arc<image::RgbaImage>>, String> {
        let file = Path::new(path);
        let stamp = file
            .metadata()
            .and_then(|m| m.modified())
            .map_err(|e| e.to_string())?;
        if let Some((_, image)) = self.images.iter().find(|(key, _)|
            matches!(key, ImageSource::File(p, t) if p == path && *t == stamp))
        {
            return Ok(Some(image.clone()));
        }
        let image = if map {
            decode(&assets::read(file)?)?
        } else if let Some(px) = super::decode(file, 4096) {
            Arc::new(
                image::RgbaImage::from_raw(px.width, px.height, px.data)
                    .ok_or("Incomplete plane texture")?,
            )
        } else {
            return Ok(None);
        };
        self.remember_image(ImageSource::File(path.to_owned(), stamp), &image);
        Ok(Some(image))
    }

    fn remember_image(&mut self, key: ImageSource, image: &Arc<image::RgbaImage>) {
        self.images.push_front((key, image.clone()));
        let mut bytes = 0;
        self.images.truncate(24);
        self.images.retain(|(_, i)| {
            bytes += i.len();
            bytes <= 64 << 20
        });
    }

    fn plane_pixels(&mut self, project: &Project, clip: &Clip, frame: u64, size: [u32; 2])
        -> Result<Arc<image::RgbaImage>, String>
    {
        // plane_rgba strips transforms and effects; the mesh applies them after sampling.
        let key = if super::static_ink(clip) && clip.transition.is_none() && clip.layer_item.is_none() {
            Some(serde_json::to_vec(&(project.width, project.height, size, &clip.name,
                &clip.text_style, &clip.decorations)).map_err(|e| e.to_string())?)
        } else {
            None
        };
        if let Some(key) = &key && let Some((_, image)) = self.images.iter().find(|(source, _)|
            matches!(source, ImageSource::Caption(k) if k == key))
        {
            return Ok(image.clone());
        }
        let image = Arc::new(svvm_renderer::export::plane_rgba(project, clip, frame, size)?);
        if let Some(key) = key {
            self.remember_image(ImageSource::Caption(key), &image);
        }
        Ok(image)
    }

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
        let texture = match (&clip.kind, clip.source.as_deref()) {
            (ClipKind::Image, Some(path)) if Path::new(path).is_file() && clip.shape.is_none() => {
                self.image(path, false)?
            }
            (ClipKind::Video, _) => self.videos.next(project, clip, frame, size),
            _ => None,
        };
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
                self.plane_pixels(project, clip, frame, size)?,
                project.width as f32,
                project.height as f32,
            )
        };
        let at = |p| clip.value_at(p, frame);
        let scale = at(T::Scale) / 100.;
        Ok(Draw {
            name: "Part_0".into(),
            extra: Extra {
                unit: 1.,
                plane_aspect: w / h,
                text_cells: matches!(clip.kind, ClipKind::Text).then(|| {
                    use unicode_segmentation::UnicodeSegmentation;
                    let count = clip.name.graphemes(true).count();
                    let step = at(T::TextSize) + at(T::TextSpacing);
                    (count, step / w)
                }),
                fps: project.frame_rate_num as f32 / project.frame_rate_den as f32,
                ..Default::default()
            },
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
        let seconds = local as f32 * project.frame_rate_den as f32 / project.frame_rate_num as f32;
        let (tick, looped) = if asset.animation.is_some() {
            (
                seconds * sample("AnimationSpeed", 1.) + sample("AnimationOffsetSeconds", 0.),
                shape["AnimationLoop"] == true,
            )
        } else {
            (
                seconds * 30. * sample("VmdSpeed", 1.) + sample("VmdOffsetFrame", 0.),
                shape["VmdLoop"] == true,
            )
        };
        let vowels = self
            .audio
            .vowels(project, frame, shape, sample("LipSyncGain", 1.));
        let mut draws = asset.pose(
            tick,
            looped,
            vowels,
            shape,
            local,
            clip.duration_frames,
            project.frame_rate_num as f32 / project.frame_rate_den as f32,
        )?;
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
            if solid && !embedded {
                d.extra.unit = 150.;
                d.extra.noise = primitive::noise(shape, local, clip.duration_frames);
                if d.extra.noise.is_some() {
                    d.extra.no_shadow = true;
                }
            }
            d.extra.fps = project.frame_rate_num as f32 / project.frame_rate_den as f32;
            d.extra.cull = shape["CullBackface"] == true;
            if solid || shape["OverrideMaterial"] == true {
                d.material[0] = sample("Metallic", 0.).clamp(0., 1.);
                d.material[1] = sample("Roughness", 0.5).clamp(0.04, 1.);
                d.extra.coat[1] = sample("Transmission", 0.).clamp(0., 1.);
                d.extra.coat[2] = sample("Ior", 1.45).clamp(1., 2.5);
                d.extra.emission = material::linear(&shape["EmissiveColor"]);
                d.extra.emission[3] = sample("EmissiveIntensity", 0.).max(0.);
            }
            d.material[2] = sample("AmbientIntensity", light[0]).clamp(0., 5.);
            d.material[3] = sample("ShadowStrength", light[1]).clamp(0., 1.);
        }
        parts::apply(&mut draws, shape)?;
        Ok(draws)
    }
}

// Resolve layer references against the unmodified pose. A references B and B
// references A therefore never cause a recursive render.
#[derive(Default)]
struct Scene {
    objects: Vec<(u64, Vec<Draw>)>,
    layers: std::collections::BTreeMap<u64, Arc<image::RgbaImage>>,
    audio: Option<reactive::Metrics>,
    camera: Option<camera::CameraView>,
    follow: std::cell::Cell<Option<camera::CameraView>>,
    self_layer: Option<u64>,
}

#[derive(Default)]
struct Needs {
    objects: std::collections::BTreeSet<u64>,
    layers: std::collections::BTreeSet<u64>,
    audio: bool,
}

fn target_layers(value: &Value, needed: &mut Needs) -> Result<(), String> {
    if let Some(list) = value
        .get("Modifiers")
        .or_else(|| value.get("Items"))
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
    {
        for m in list {
            if m["Enabled"] == false || m["IsEnabled"] == false {
                continue;
            }
            if m["TargetSource"] == 0 || m["TargetSource"] == "SceneLayer" {
                needed
                    .objects
                    .insert(m["TargetLayer"].as_u64().unwrap_or(0));
            }
            if let Some(graph) = m.get("GeometryNodesJson") {
                nodes::dependencies(graph, needed)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn bake_mesh(project: &Project, clip: &Clip) -> Result<Value, String> {
    let frame = project.current_frame;
    if frame < clip.start_frame || frame - clip.start_frame >= clip.duration_frames {
        return Err("対象のフレームに移動してください".into());
    }
    let mut baked = None;
    render_scene(
        project,
        &[clip],
        frame,
        [project.width, project.height],
        |_, _, _| 1.,
        Some(&mut baked),
    )?;
    baked.ok_or_else(|| "ベイク対象がありません".into())
}

fn render(
    project: &Project,
    clips: &[&Clip],
    frame: u64,
    size: [u32; 2],
    fade: fn(&Clip, u64, &Project) -> f32,
) -> Result<Vec<u8>, String> {
    render_scene(project, clips, frame, size, fade, None)
}

fn render_scene(
    project: &Project,
    clips: &[&Clip],
    frame: u64,
    [w, h]: [u32; 2],
    fade: fn(&Clip, u64, &Project) -> f32,
    bake: Option<&mut Option<Value>>,
) -> Result<Vec<u8>, String> {
    let mut state = STATE.lock().map_err(|_| "3D renderer unavailable")?;
    let renderer = state
        .as_mut()
        .ok_or("3D描画には「合成・参照マット」を有効にしてください")?;
    let viewport = [project.width as f32, project.height as f32, 0., 0.];
    let mut draws = Vec::with_capacity(clips.len());
    let mut vertices = 0;
    let mut textures = std::collections::HashSet::new();
    let mut texture_bytes = 0;
    let mut lighting = lighting::sample(project, frame, &mut renderer.environment)?;
    let fps = project.frame_rate_num as f32 / project.frame_rate_den as f32;
    let mut needed = Needs::default();
    let mut scene = Scene::default();
    scene.camera = project
        .tracks
        .iter()
        .filter(|t| t.visible)
        .flat_map(|t| &t.clips)
        .filter(|c| {
            !c.hidden && c.start_frame <= frame && frame - c.start_frame < c.duration_frames
        })
        .find_map(|c| {
            effects(c)
                .find(|(k, _)| *k == "D3DCameraPathVideoEffect")
                .map(|(_, e)| {
                    camera::camera_view(
                        &e.value,
                        viewport[1],
                        frame - c.start_frame,
                        c.duration_frames,
                    )
                })
        });
    for clip in clips {
        if let Some((shape, _)) = parameters(clip) {
            shading::layers(shape, &mut needed.layers)?;
            let stack = &shape["ModifierStackData"];
            if let Some(raw) = stack.as_str() {
                if (raw.contains("TargetLayer") || raw.contains("GeometryNodesJson"))
                    && let Ok(data) =
                        serde_json::from_str(raw.strip_prefix("IMOD1:").unwrap_or(raw))
                {
                    target_layers(&data, &mut needed)?
                }
            } else {
                target_layers(stack, &mut needed)?
            }
        }
        for (kind, entry) in effects(clip) {
            if kind == "D3DMaterialVideoEffect" {
                shading::layers(&entry.value, &mut needed.layers)?;
            }
            target_layers(&entry.value, &mut needed)?
        }
    }
    if needed.audio {
        scene.audio = renderer.mix.sample(project, frame)?
    }
    let mut object_ids = std::collections::HashMap::new();
    if !needed.objects.is_empty() || !needed.layers.is_empty() {
        for track in project.tracks.iter().filter(|t| t.visible) {
            let layer = track.id.saturating_sub(1);
            if !needed.objects.contains(&layer) && !needed.layers.contains(&layer) {
                continue;
            }
            let Some(c) = track.clips.iter().find(|c| {
                !c.hidden
                    && frame >= c.start_frame
                    && frame - c.start_frame < c.duration_frames
                    && !matches!(c.kind, ClipKind::Audio)
                    && c.layer_item.is_none()
            }) else {
                continue;
            };
            let pose = if parameters(c).is_some() {
                renderer.draw(
                    project,
                    c,
                    frame,
                    viewport,
                    fade(c, frame, project),
                    lighting.defaults,
                )?
            } else if c.ymmp_opaque.as_ref().is_none_or(|m| m.shape.is_none()) {
                vec![renderer.plane(project, c, frame, [w, h], fade(c, frame, project))?]
            } else {
                continue;
            };
            if needed.layers.contains(&layer)
                && let Some(tex) = pose.iter().find_map(|d| d.texture.as_ref())
            {
                if textures.insert(Arc::as_ptr(tex)) {
                    texture_bytes += tex.len();
                }
                scene.layers.insert(layer, tex.clone());
            }
            if needed.objects.contains(&layer) {
                vertices += pose.iter().map(|d| d.mesh.len()).sum::<usize>();
                object_ids.insert(c.id, layer);
                scene.objects.push((layer, pose));
            }
            if vertices > 4_000_000 || texture_bytes > 256 << 20 {
                return Err("Modifier targets exceed scene limit".into());
            }
        }
    }
    for clip in clips {
        scene.self_layer = object_ids.get(&clip.id).copied();
        let opacity = fade(clip, frame, project);
        let local = frame - clip.start_frame;
        let duration = clip.duration_frames;
        let mut item = if parameters(clip).is_some() {
            renderer
                .draw(project, clip, frame, viewport, opacity, lighting.defaults)
                .map_err(|e| format!("3D clip {}: {e}", clip.id))?
        } else {
            let mut plane = renderer.plane(project, clip, frame, [w, h], opacity)?;
            if effects(clip).any(|(kind, _)| {
                matches!(
                    kind,
                    "CubeD3DVideoEffect"
                        | "SphereD3DVideoEffect"
                        | "ExtrusionD3DVideoEffect"
                        | "D3DMaterialVideoEffect"
                        | "D3DMeshDeformVideoEffect"
                        | "D3DModifierVideoEffect"
                )
            }) {
                plane.params[2][3] = u8::from(clip.unlit) as f32;
                plane.material = [0., 0.5, lighting.defaults[0], lighting.defaults[1]];
            }
            vec![plane]
        };
        if let Some(shape) = clip.ymmp_opaque.as_ref().and_then(|m| m.shape.as_ref()) {
            let p = &shape.shape_parameter;
            if !p["ModifierStackData"].is_null() && p["ModifierStackData"] != "" {
                deform::apply_with(&mut item, p, local, duration, &scene, &shape.sources)?;
            }
            if let Some(out) = bake {
                *out = Some(mesh_data(
                    item.into_iter().map(|d| (d.name, d.mesh)).collect(),
                )?);
                return Ok(Vec::new());
            }
            shading::apply(
                &mut item,
                p,
                local,
                duration,
                &shape.sources,
                fps,
                &scene.layers,
            )?;
        }
        for (kind, entry) in effects(clip) {
            let e = &entry.value;
            match kind {
                "CubeD3DVideoEffect" | "SphereD3DVideoEffect" | "ExtrusionD3DVideoEffect" => {
                    projection::apply(&mut item, kind, e, local, duration)
                }
                "D3DModifierVideoEffect" | "D3DMeshDeformVideoEffect" => {
                    deform::apply_with(&mut item, e, local, duration, &scene, &entry.sources)
                }
                "D3DRandomPlacementVideoEffect" | "ParticleD3DVideoEffect" => {
                    instances::apply(&mut item, kind, e, local, duration, fps)
                }
                "D3DMaterialVideoEffect" => {
                    material::apply(renderer, &mut item, entry, local, duration).and_then(|_| {
                        shading::apply(
                            &mut item,
                            e,
                            local,
                            duration,
                            &entry.sources,
                            fps,
                            &scene.layers,
                        )
                    })
                }
                "D3DCenterPointVideoEffect" => {
                    camera::apply(&mut item, kind, e, local, duration, fps)
                }
                "D3DCameraPathVideoEffect" => continue,
                _ => lighting.post.apply(kind, e, local, duration),
            }
            .map_err(|e| format!("3D clip {} {kind}: {e}", clip.id))?;
        }
        for d in &item {
            vertices += d.mesh.len();
            for tex in d
                .texture
                .iter()
                .chain(d.extra.maps.iter().flatten())
                .chain(&d.extra.glow)
            {
                if textures.insert(Arc::as_ptr(tex)) {
                    texture_bytes += tex.len();
                }
            }
        }
        draws.append(&mut item);
        if vertices > 4_000_000 || draws.len() > 4096 || texture_bytes > 256 << 20 {
            return Err("3D scene exceeds the draw budget".into());
        }
    }
    if let Some(view) = scene.follow.get().or(scene.camera) {
        camera::apply_scene(&mut draws, &mut lighting, &view)?;
    }
    if let Some(view) = clips
        .iter()
        .find_map(|clip| parameters(clip)?.0.get("_svvm_view")?.as_array())
        && view.len() == 8
    {
        let n = |i: usize| view[i].as_f64().unwrap_or_default() as f32;
        let (sy, cy) = n(0).to_radians().sin_cos();
        let (sx, cx) = n(1).to_radians().sin_cos();
        for d in &mut draws {
            let [x, y, z, _] = d.params[0];
            let z = z * cy - x * sy;
            d.params[0] = [
                (x * cy + d.params[0][2] * sy) * n(2) + n(3),
                (y * cx - z * sx) * n(2) + n(4),
                y * sx + z * cx,
                if view[5] == true { 1e7 } else { 1000. },
            ];
            for s in &mut d.params[1][..3] {
                *s *= n(2)
            }
            d.params[2][0] += n(1).to_radians();
            d.params[2][1] += n(0).to_radians();
            if view[6] == true {
                d.extra.wire_width = 1.5;
                d.extra.wire_color = [0., 0.8, 1., 1.];
            }
            if view[7] == true {
                d.params[1][3] *= 0.35;
            }
        }
    }
    if lighting.workbench[0] > 0. {
        for (i, d) in draws.iter_mut().enumerate() {
            d.material[3] = lighting.defaults[1];
            d.extra.emission = [0.; 4];
            d.extra.coat = [0.; 4];
            if lighting.workbench[1] == 1. {
                d.params[3] = lighting.solid_color;
            } else if lighting.workbench[1] == 2. {
                let hash = d
                    .name
                    .bytes()
                    .fold(i as u32 + 1, |h, b| h.wrapping_mul(16777619) ^ b as u32);
                for (a, n) in d.params[3][..3].iter_mut().enumerate() {
                    *n = 0.25 + 0.75 * ((hash >> (a * 8)) & 255) as f32 / 255.;
                }
            }
        }
    }
    lighting.post.light = lighting
        .lights
        .iter()
        .find(|l| l[0][3] == 0. && l[2][3] > 0.)
        .map(|l| [-l[1][0], -l[1][1], -l[1][2]]);
    draws.sort_by(|a, b| a.params[0][2].total_cmp(&b.params[0][2]));
    if renderer.gpu.is_none() {
        let gpu = gpu::Gpu::new()?;
        if std::env::var_os("SVVM_EXPORT_PROFILE").is_some_and(|v| v == "1") {
            let info = gpu.adapter_info();
            eprintln!(
                "SVVM_PROFILE {}",
                serde_json::json!({"stage":"mesh_adapter","name":info.name,"device":format!("{:?}",info.device_type),"backend":format!("{:?}",info.backend)})
            );
        }
        renderer.gpu = Some(gpu);
    }
    renderer
        .gpu
        .as_mut()
        .unwrap()
        .render(w, h, &draws, &lighting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{TrackKind, YmmpOpaque, YmmpOpaqueShape, clip, track};

    #[test]
    fn moving_caption_reuses_ink_until_text_changes() {
        let p = crate::document::empty_timeline("Ink".into(), [192, 108], [30, 1], 0xff000000, 48000);
        let mut renderer = Renderer::default();
        let mut c = clip(1, "A", 0, 3, ClipKind::Text);
        let first = renderer.plane_pixels(&p, &c, 0, [192, 108]).unwrap();
        c.position_x = 36.;
        c.opacity = 55.;
        let moved = renderer.plane_pixels(&p, &c, 1, [192, 108]).unwrap();
        assert!(Arc::ptr_eq(&first, &moved));
        c.name = "WW".into();
        let changed = renderer.plane_pixels(&p, &c, 2, [192, 108]).unwrap();
        assert!(first.as_raw() != changed.as_raw());
        c.text_style.get_or_insert_with(Default::default).font_size = 16;
        let restyled = renderer.plane_pixels(&p, &c, 2, [192, 108]).unwrap();
        assert!(changed.as_raw() != restyled.as_raw());
    }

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
                    sources:Default::default(),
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

        // An ordinary caption forces the intermediate RGBA layer through FFmpeg.
        let mut caption = clip(3, "A", 0, 3, ClipKind::Text);
        caption.position_x = 48.;
        p.tracks.push(track(3, "Caption", TrackKind::Text, vec![caption]));
        let (_, _, mixed) = preview(&p).unwrap();
        let [b, g, r, a] = pixel(&mixed, 48);
        assert!(b > 220 && g < 30 && r < 30 && a == 255, "{b} {g} {r} {a}");
    }
}
