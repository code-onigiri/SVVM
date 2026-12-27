use super::*;
use std::path::{Component, PathBuf};

pub(super) fn read(path: &Path) -> Result<Vec<u8>, String> {
    const LIMIT: u64 = 64 << 20;
    let m = path
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !m.is_file() || m.len() > LIMIT {
        return Err("3D assets require regular files up to 64 MiB".into());
    }
    let mut bytes = Vec::with_capacity(m.len() as usize);
    std::fs::File::open(path)
        .and_then(|f| f.take(m.len() + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() != m.len() as usize {
        return Err("Asset changed while reading".into());
    }
    Ok(bytes)
}

fn resolve(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let relative = relative.replace('\\', "/");
    let name = Path::new(&relative);
    if relative.contains(':')
        || !name
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err("3D asset must be relative to the model directory".into());
    }
    let root = base
        .parent()
        .ok_or("Missing model folder")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let file = root
        .join(name)
        .canonicalize()
        .map_err(|e| format!("{relative}: {e}"))?;
    if !file.starts_with(&root) {
        return Err("3D asset outside model folder".into());
    }
    Ok(file)
}

pub(super) fn sidecar(base: &Path, relative: &str) -> Result<Vec<u8>, String> {
    read(&resolve(base, relative)?)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Arc<image::RgbaImage>, String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err("Expected a PNG or JPEG texture".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    Ok(Arc::new(
        reader.decode().map_err(|e| e.to_string())?.into_rgba8(),
    ))
}

pub(super) struct Part {
    pub name: String,
    pub mesh: Mesh,
    pub uv: Vec<[f32; 2]>,
    pub texture: Option<Arc<image::RgbaImage>>,
    pub material: [f32; 4],
}
impl Default for Part {
    fn default() -> Self {
        Self {
            name: String::new(),
            mesh: vec![],
            uv: vec![],
            texture: None,
            material: [0., 0.65, 0.35, 0.],
        }
    }
}

#[derive(Clone, Copy)]
struct Fit {
    origin: [f32; 3],
    factor: f32,
}
impl Fit {
    fn new(parts: &[Part], normalize: bool, ground: bool) -> Result<Self, String> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut count = 0;
        for p in parts {
            count += p.mesh.len();
            if count > 1_000_000 || (!p.uv.is_empty() && p.uv.len() != p.mesh.len()) {
                return Err("Invalid or oversized mesh".into());
            }
            for v in &p.mesh {
                for i in 0..3 {
                    min[i] = min[i].min(v[i]);
                    max[i] = max[i].max(v[i]);
                }
            }
        }
        if count == 0 {
            return Err("Empty 3D model".into());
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
                return Err("Degenerate model".into());
            }
            factor = 300. / span;
        }
        if ground {
            origin[1] = min[1]
        }
        Ok(Self { origin, factor })
    }
    fn apply(self, parts: Vec<Part>) -> Result<Vec<Draw>, String> {
        parts
            .into_iter()
            .enumerate()
            .map(|(index, mut part)| {
                for v in &mut part.mesh {
                    for i in 0..3 {
                        v[i] = (v[i] - self.origin[i]) * self.factor;
                    }
                    if !v.iter().all(|x| x.is_finite()) {
                        return Err("Non-finite mesh".into());
                    }
                }
                Ok(Draw {
                    extra: Extra {
                        unit: self.factor,
                        ..Default::default()
                    },
                    name: if part.name.trim().is_empty() {
                        format!("Part_{index}").into()
                    } else {
                        part.name.into()
                    },
                    mesh: Arc::new(part.mesh),
                    uv: Arc::new(part.uv),
                    texture: part.texture,
                    material: part.material,
                    params: [[0.; 4]; 5],
                })
            })
            .collect()
    }
}

pub(super) struct Asset {
    pub names: Vec<String>,
    pub controls: Arc<[Vec<String>; 2]>,
    pub surfaces: Vec<Draw>,
    rig: Option<pmx::Rig>,
    custom: Option<Box<pmx::custom::Deform>>,
    pub(super) animation: Option<gltf::Animation>,
    fit: Fit,
}
impl Asset {
    pub fn load(
        shape: &Value,
        source: Option<&str>,
        solid: bool,
        local: u64,
        duration: u64,
    ) -> Result<Self, String> {
        let mut rig = None;
        let mut controls = Default::default();
        let mut animation = None;
        let single = |mesh| {
            vec![Part {
                mesh,
                ..Default::default()
            }]
        };
        let embedded = shape["EmbeddedMeshData"]
            .as_str()
            .filter(|s| !s.trim().is_empty());
        let mut custom = None;
        let parts = if let Some(data) = embedded {
            if ["CustomShapeKeysData", "CustomRigData"]
                .iter()
                .any(|k| shape[*k].as_str().is_some_and(|s| !s.is_empty()))
            {
                let mut deform = Box::<pmx::custom::Deform>::default();
                let parts = model::embedded_indexed(data, Some(&mut deform))?;
                controls = deform.load(shape)?;
                custom = Some(deform);
                parts
            } else {
                model::embedded_parts(data)?
            }
        } else if solid {
            single(primitive::build(shape, local, duration)?)
        } else {
            let path =
                Path::new(source.ok_or("モデルを再リンクするか3D Studioで変換してください")?);
            if !crate::ymmp::is_mesh_path(path) {
                return Err("Unsupported 3D file type".into());
            }
            let bytes = read(path)?;
            match path
                .extension()
                .unwrap()
                .to_str()
                .unwrap()
                .to_ascii_lowercase()
                .as_str()
            {
                "obj" => model::obj_parts(&bytes, path)?,
                "pmx" => {
                    let motion = shape["VmdFilePath"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| {
                            if !Path::new(s)
                                .extension()
                                .is_some_and(|e| e.eq_ignore_ascii_case("vmd"))
                            {
                                return Err("Expected VMD motion".into());
                            }
                            sidecar(path, s)
                        })
                        .transpose()?;
                    let mut r = pmx::Rig::load(&bytes, path, motion.as_deref())?;
                    controls = r.controls();
                    r.configure(
                        shape["EnableIK"] != false,
                        shape["EnableSpringBone"] == true,
                        shape["SpringEnableColliders"] != false,
                    );
                    if shape["VmdApplyMorphs"] == false {
                        r.disable_morph_tracks()
                    }
                    r.settings(shape)?;
                    let parts = r.pose(-1., [0.; 5])?;
                    if motion.is_some() || speech::mode(shape) != 0 || r.dynamic() {
                        rig = Some(r)
                    }
                    parts
                }
                _ => {
                    let index = shape["AnimationIndex"].as_u64().unwrap_or(0);
                    let (parts, clip) = gltf::load(
                        &bytes,
                        path,
                        index
                            .try_into()
                            .map_err(|_| "Invalid glTF animation index")?,
                    )?;
                    if shape["EnableAnimation"] != false {
                        animation = clip
                    }
                    parts
                }
            }
        };
        let fit = Fit::new(
            &parts,
            (!solid || embedded.is_some()) && shape["NormalizeSize"] != false,
            shape["GroundToOrigin"] == true,
        )?;
        let mut seen = std::collections::HashSet::new();
        let names = parts
            .iter()
            .map(|p| p.name.trim())
            .filter(|name| !name.is_empty() && seen.insert(*name))
            .map(str::to_owned)
            .collect();
        let surfaces = if rig.is_some() || animation.is_some() {
            vec![]
        } else {
            fit.apply(parts)?
        };
        Ok(Self {
            names,
            controls: Arc::new(controls),
            custom,
            surfaces,
            rig,
            animation,
            fit,
        })
    }
    pub fn pose(
        &self,
        frame: f32,
        looped: bool,
        vowels: [f32; 5],
        shape: &Value,
        local: u64,
        duration: u64,
        fps: f32,
    ) -> Result<Vec<Draw>, String> {
        if let Some(clip) = &self.animation {
            return self.fit.apply(clip.pose(frame, looped)?);
        }
        if let Some(custom) = &self.custom {
            return custom.pose(
                &self.surfaces,
                shape,
                local,
                duration,
                self.fit.origin,
                self.fit.factor,
            );
        }
        let Some(rig) = &self.rig else {
            return Ok(self.surfaces.clone());
        };
        let end = rig.max_frame();
        let tick = if looped && end > 0. {
            frame.rem_euclid(end)
        } else {
            frame.max(0.)
        };
        self.fit
            .apply(rig.sample(tick, vowels, shape, local, duration, fps)?)
    }
    pub fn bytes(&self) -> usize {
        self.names
            .iter()
            .map(|s| size_of::<String>() + s.capacity())
            .sum::<usize>()
            + self.custom.as_ref().map_or(0, |d| d.bytes())
            + self.rig.as_ref().map_or(0, pmx::Rig::bytes)
            + self.animation.as_ref().map_or(0, gltf::Animation::bytes)
            + self
                .surfaces
                .iter()
                .map(|d| {
                    d.mesh.capacity() * size_of::<Vertex>()
                        + d.uv.capacity() * 8
                        + d.texture.as_ref().map_or(0, |t| t.len())
                })
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_sidecar_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let secret = dir.path().join("root.bin");
        std::fs::write(&secret, b"outside").unwrap();
        let base = sub.join("a.gltf");
        assert!(sidecar(&base, "..\\root.bin").is_err());
        assert!(sidecar(&base, secret.to_str().unwrap()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, sub.join("link.bin")).unwrap();
            assert!(sidecar(&base, "link.bin").is_err());
        }
    }
}
