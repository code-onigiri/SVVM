use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

const MAX_VERTS: usize = 1_000_000;
const MAX_INDICES: usize = 1_000_000;
const MAX_PARTS: usize = 256;
const MAX_BONES: usize = 65_536;
const MAX_MORPHS: usize = 65_536;
const MAX_TEX: usize = 4_096;
const MAX_TEXT: usize = 1 << 20;
const MAX_OFFSETS: usize = 4_000_000;
const MAX_BONE_DEPTH: usize = 512;
const MAX_GROUP_DEPTH: usize = 8;
const MAX_KEYS: usize = 1_000_000;

type Mat3 = [[f32; 3]; 3];

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }

    fn remaining(&self) -> usize {
        self.b.len() - self.p
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.p.checked_add(n).ok_or("PMX truncated")?;
        if end > self.b.len() {
            return Err("PMX truncated".into());
        }
        let out = &self.b[self.p..end];
        self.p = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }

    fn f32(&mut self) -> Result<f32, String> {
        let b = self.take(4)?;
        let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if !v.is_finite() {
            return Err("PMX non-finite number".into());
        }
        Ok(v)
    }

    fn vec2(&mut self) -> Result<[f32; 2], String> {
        Ok([self.f32()?, self.f32()?])
    }

    fn vec3(&mut self) -> Result<[f32; 3], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn vec4(&mut self) -> Result<[f32; 4], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }

    fn index(&mut self, size: u8) -> Result<i32, String> {
        Ok(match size {
            1 => self.u8()? as i8 as i32,
            2 => self.u16()? as i16 as i32,
            4 => self.i32()?,
            _ => return Err("Invalid PMX index size".into()),
        })
    }

    fn uindex(&mut self, size: u8) -> Result<u32, String> {
        Ok(match size {
            1 => self.u8()? as u32,
            2 => self.u16()? as u32,
            4 => self.u32()?,
            _ => return Err("Invalid PMX index size".into()),
        })
    }

    fn text(&mut self, encoding: u8) -> Result<String, String> {
        let len = self.i32()?;
        if len < 0 || len as usize > MAX_TEXT || len as usize > self.remaining() {
            return Err("Invalid PMX text".into());
        }
        let bytes = self.take(len as usize)?;
        if encoding == 0 {
            if bytes.len() % 2 != 0 {
                return Err("Invalid PMX UTF-16 text".into());
            }
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            Ok(String::from_utf16_lossy(&units))
        } else {
            Ok(String::from_utf8_lossy(bytes).into_owned())
        }
    }
}

fn shift_jis(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
    let s = &bytes[..end];
    let mut end = s.len();
    while end > 0 && s[end - 1] == b' ' {
        end -= 1;
    }
    encoding_rs::SHIFT_JIS
        .decode(&s[..end])
        .0
        .trim()
        .to_string()
}

#[derive(Default, Clone, Copy)]
struct Weights {
    b: [i32; 4],
    w: [f32; 4],
}

struct Material {
    start: usize,
    count: usize,
    diffuse: [f32; 4],
    texture_index: i32,
    texture: Option<Arc<image::RgbaImage>>,
}

enum MorphKind {
    Vertex(Vec<(u32, [f32; 3])>),
    Group(Vec<(u32, f32)>),
    None,
}

struct Morph {
    name: String,
    name_en: String,
    kind: MorphKind,
}

struct Bone {
    name: String,
    name_en: String,
    pos: [f32; 3],
    parent: i32,
}

struct BoneTrack {
    keys: Vec<(u32, [f32; 3], [f32; 4])>,
}

struct MorphTrack {
    keys: Vec<(u32, f32)>,
}

pub(super) struct Rig {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    weights: Vec<Weights>,
    indices: Vec<u32>,
    materials: Vec<Material>,
    bones: Vec<Bone>,
    morphs: Vec<Morph>,
    vowels: [Option<usize>; 5],
    bone_tracks: Vec<Option<BoneTrack>>,
    morph_tracks: Vec<Option<MorphTrack>>,
    apply_morphs: bool,
    max_frame: f32,
    bytes: usize,
}

fn vowel_slot(name: &str) -> Option<usize> {
    match name.trim() {
        "あ" | "ア" | "a" | "A" => Some(0),
        "い" | "イ" | "i" | "I" => Some(1),
        "う" | "ウ" | "u" | "U" => Some(2),
        "え" | "エ" | "e" | "E" => Some(3),
        "お" | "オ" | "o" | "O" => Some(4),
        _ => None,
    }
}

fn load_texture(base: &Path, relative: &str) -> Option<Arc<image::RgbaImage>> {
    let relative = relative.trim();
    if relative.is_empty() || relative.as_bytes().contains(&0) {
        return None;
    }
    let normalized = relative.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.split('/').any(|p| p == "..")
        || normalized.as_bytes().get(1) == Some(&b':')
    {
        return None;
    }
    let bytes = super::sidecar(base, &normalized).ok()?;
    super::decode(&bytes).ok()
}

fn dedup_last<T>(keys: &mut Vec<T>, tick: impl Fn(&T) -> u32) {
    keys.sort_by_key(&tick);
    keys.dedup_by(|next, prev| {
        if tick(next) != tick(prev) {
            return false;
        }
        std::mem::swap(prev, next);
        true
    });
}

fn parse_vmd(
    bytes: &[u8],
    bones: &HashMap<String, usize>,
    morphs: &HashMap<String, usize>,
    bone_count: usize,
    morph_count: usize,
) -> Result<(Vec<Option<BoneTrack>>, Vec<Option<MorphTrack>>, f32), String> {
    if bytes.len() < 50 || !bytes.starts_with(b"Vocaloid Motion Data") {
        return Err("Invalid VMD header".into());
    }
    let mut rd = Rd::new(&bytes[30..]);
    rd.take(20)?; // model name
    let mut bone_tracks: Vec<Option<BoneTrack>> = (0..bone_count).map(|_| None).collect();
    let mut morph_tracks: Vec<Option<MorphTrack>> = (0..morph_count).map(|_| None).collect();
    let mut max_frame = 0f32;
    let mut total_keys = 0usize;

    let bone_frames = rd.u32()? as usize;
    if bone_frames > rd.remaining() / 111 || bone_frames > MAX_KEYS {
        return Err("VMD bone track too large".into());
    }
    total_keys += bone_frames;
    for _ in 0..bone_frames {
        let name = shift_jis(rd.take(15)?);
        let frame = rd.u32()?;
        let pos = rd.vec3()?;
        let rot = rd.vec4()?;
        rd.take(64)?; // interpolation curves
        max_frame = max_frame.max(frame as f32);
        if let Some(&index) = bones.get(&name) {
            let trans = [pos[0], pos[1], -pos[2]];
            let quat = normalize_quat([-rot[0], -rot[1], rot[2], rot[3]]);
            bone_tracks[index]
                .get_or_insert_with(|| BoneTrack { keys: Vec::new() })
                .keys
                .push((frame, trans, quat));
        }
    }

    let morph_frames = rd.u32()? as usize;
    if morph_frames > rd.remaining() / 23 || total_keys + morph_frames > MAX_KEYS {
        return Err("VMD morph track too large".into());
    }
    for _ in 0..morph_frames {
        let name = shift_jis(rd.take(15)?);
        let frame = rd.u32()?;
        let weight = rd.f32()?;
        max_frame = max_frame.max(frame as f32);
        if let Some(&index) = morphs.get(&name) {
            morph_tracks[index]
                .get_or_insert_with(|| MorphTrack { keys: Vec::new() })
                .keys
                .push((frame, weight));
        }
    }

    for track in bone_tracks.iter_mut().flatten() {
        dedup_last(&mut track.keys, |key| key.0);
    }
    for track in morph_tracks.iter_mut().flatten() {
        dedup_last(&mut track.keys, |key| key.0);
    }
    Ok((bone_tracks, morph_tracks, max_frame))
}

impl Rig {
    pub(super) fn load(bytes: &[u8], path: &Path, motion: Option<&[u8]>) -> Result<Self, String> {
        let mut rd = Rd::new(bytes);
        if rd.take(4)? != b"PMX " {
            return Err("Invalid PMX header".into());
        }
        let version = rd.f32()?;
        if !(2.0..=2.1).contains(&version) {
            return Err(format!("Unsupported PMX version {version}"));
        }
        let global_count = rd.u8()? as usize;
        if !(8..=16).contains(&global_count) {
            return Err("Invalid PMX global count".into());
        }
        let mut globals = [0u8; 8];
        for i in 0..global_count {
            let v = rd.u8()?;
            if i < 8 {
                globals[i] = v;
            }
        }
        let encoding = globals[0];
        if encoding > 1 {
            return Err("Unsupported PMX encoding".into());
        }
        let add_uv = globals[1] as usize;
        if add_uv > 4 {
            return Err("Unsupported PMX additional UV count".into());
        }
        let vertex_size = globals[2];
        let texture_size = globals[3];
        let material_size = globals[4];
        let bone_size = globals[5];
        let morph_size = globals[6];
        let rigid_size = globals[7];
        for (name, size) in [
            ("vertex", vertex_size),
            ("texture", texture_size),
            ("material", material_size),
            ("bone", bone_size),
            ("morph", morph_size),
            ("rigid body", rigid_size),
        ] {
            if !matches!(size, 1 | 2 | 4) {
                return Err(format!("Invalid PMX {name} index size"));
            }
        }
        for _ in 0..4 {
            rd.text(encoding)?;
        }

        let vertex_count = rd.i32()?;
        if vertex_count < 0 || vertex_count as usize > MAX_VERTS {
            return Err("PMX vertex count out of range".into());
        }
        let vertex_count = vertex_count as usize;
        let vcap = vertex_count.min(rd.remaining() / 38);
        let mut positions = Vec::with_capacity(vcap);
        let mut normals = Vec::with_capacity(vcap);
        let mut uvs = Vec::with_capacity(vcap);
        let mut weights = Vec::with_capacity(vcap);
        for _ in 0..vertex_count {
            let p = rd.vec3()?;
            let n = rd.vec3()?;
            positions.push([p[0], p[1], -p[2]]);
            normals.push([n[0], n[1], -n[2]]);
            uvs.push(rd.vec2()?);
            for _ in 0..add_uv {
                rd.vec4()?;
            }
            let mut w = Weights::default();
            match rd.u8()? {
                0 => {
                    w.b[0] = rd.index(bone_size)?;
                    w.w[0] = 1.0;
                }
                1 => {
                    w.b[0] = rd.index(bone_size)?;
                    w.b[1] = rd.index(bone_size)?;
                    let x = rd.f32()?.clamp(0.0, 1.0);
                    w.w[0] = x;
                    w.w[1] = 1.0 - x;
                }
                2 | 4 => {
                    for k in 0..4 {
                        w.b[k] = rd.index(bone_size)?;
                    }
                    for k in 0..4 {
                        w.w[k] = rd.f32()?.clamp(0.0, 1.0);
                    }
                }
                3 => {
                    w.b[0] = rd.index(bone_size)?;
                    w.b[1] = rd.index(bone_size)?;
                    let x = rd.f32()?.clamp(0.0, 1.0);
                    w.w[0] = x;
                    w.w[1] = 1.0 - x;
                    for _ in 0..9 {
                        rd.f32()?;
                    }
                }
                _ => return Err("Invalid PMX weight type".into()),
            }
            rd.f32()?; // edge scale
            weights.push(w);
        }

        let index_count = rd.i32()?;
        if index_count < 0 || index_count as usize > MAX_INDICES || index_count % 3 != 0 {
            return Err("PMX face count out of range".into());
        }
        let index_count = index_count as usize;
        let icap = index_count.min(rd.remaining() / vertex_size as usize);
        let mut indices = Vec::with_capacity(icap);
        for _ in 0..index_count {
            let index = rd.uindex(vertex_size)?;
            if index as usize >= vertex_count {
                return Err("PMX face vertex index out of range".into());
            }
            indices.push(index);
        }

        let texture_count = rd.i32()?;
        if texture_count < 0 || texture_count as usize > MAX_TEX {
            return Err("PMX texture count out of range".into());
        }
        let mut texture_paths = Vec::with_capacity(texture_count as usize);
        for _ in 0..texture_count {
            texture_paths.push(rd.text(encoding)?);
        }

        let material_count = rd.i32()?;
        if material_count < 0 || material_count as usize > MAX_PARTS {
            return Err("PMX material count out of range".into());
        }
        let mut surface = 0usize;
        let mut materials = Vec::with_capacity(material_count as usize);
        for _ in 0..material_count {
            rd.text(encoding)?; // name
            rd.text(encoding)?; // name_en
            let diffuse = rd.vec4()?.map(|x| x.clamp(0.0, 1.0));
            for _ in 0..3 {
                rd.f32()?;
            }
            rd.f32()?;
            for _ in 0..3 {
                rd.f32()?;
            }
            rd.u8()?; // flags
            for _ in 0..4 {
                rd.f32()?;
            }
            rd.f32()?;
            let texture_index = rd.index(texture_size)?;
            rd.index(texture_size)?; // environment texture
            rd.u8()?; // environment blend
            let toon_ref = rd.u8()?;
            if toon_ref == 0 {
                rd.index(texture_size)?;
            } else {
                rd.u8()?;
            }
            rd.text(encoding)?; // memo
            let count = rd.i32()?;
            if count < 0 || count % 3 != 0 {
                return Err("Invalid PMX material surface count".into());
            }
            let count = count as usize;
            if surface + count > indices.len() {
                return Err("PMX material surfaces out of range".into());
            }
            materials.push(Material {
                start: surface,
                count,
                diffuse,
                texture_index,
                texture: None,
            });
            surface += count;
        }

        let bone_count = rd.i32()?;
        if bone_count < 0 || bone_count as usize > MAX_BONES {
            return Err("PMX bone count out of range".into());
        }
        let bcap = (bone_count as usize).min(rd.remaining() / 28);
        let mut bones = Vec::with_capacity(bcap);
        for _ in 0..bone_count {
            let name = rd.text(encoding)?.trim().to_string();
            let name_en = rd.text(encoding)?.trim().to_string();
            let p = rd.vec3()?;
            let parent = rd.index(bone_size)?;
            rd.i32()?; // layer
            let flags = rd.u16()?;
            if flags & 0x0001 != 0 {
                rd.index(bone_size)?;
            } else {
                rd.vec3()?;
            }
            if flags & 0x0300 != 0 {
                rd.index(bone_size)?;
                rd.f32()?;
            }
            if flags & 0x0400 != 0 {
                rd.vec3()?;
            }
            if flags & 0x0800 != 0 {
                rd.vec3()?;
                rd.vec3()?;
            }
            if flags & 0x2000 != 0 {
                rd.i32()?;
            }
            if flags & 0x0020 != 0 {
                rd.index(bone_size)?; // target
                rd.i32()?; // loop count
                rd.f32()?; // limit angle
                let links = rd.i32()?;
                if links < 0 || links as usize > MAX_BONES {
                    return Err("Invalid PMX IK link count".into());
                }
                for _ in 0..links {
                    rd.index(bone_size)?;
                    if rd.u8()? != 0 {
                        rd.vec3()?;
                        rd.vec3()?;
                    }
                }
            }
            bones.push(Bone {
                name,
                name_en,
                pos: [p[0], p[1], -p[2]],
                parent,
            });
        }
        for bone in &bones {
            if bone.parent < -1 || bone.parent >= bones.len() as i32 {
                return Err("Invalid PMX bone parent".into());
            }
        }
        for w in &weights {
            for &b in &w.b {
                if b >= bones.len() as i32 {
                    return Err("PMX vertex bone index out of range".into());
                }
            }
        }

        let morph_count = rd.i32()?;
        if morph_count < 0 || morph_count as usize > MAX_MORPHS {
            return Err("PMX morph count out of range".into());
        }
        let mcap = (morph_count as usize).min(rd.remaining() / 14);
        let mut morphs: Vec<Morph> = Vec::with_capacity(mcap);
        let mut vowels = [None; 5];
        for _ in 0..morph_count {
            let name = rd.text(encoding)?.trim().to_string();
            let name_en = rd.text(encoding)?.trim().to_string();
            rd.u8()?; // panel
            let kind_code = rd.u8()?;
            let offset_count = rd.i32()?;
            if offset_count < 0 || offset_count as usize > MAX_OFFSETS {
                return Err("PMX morph offset count out of range".into());
            }
            let mut kind = match kind_code {
                0 => MorphKind::Group(Vec::new()),
                1 => MorphKind::Vertex(Vec::new()),
                _ => MorphKind::None,
            };
            for _ in 0..offset_count {
                match kind_code {
                    0 => {
                        let index = rd.index(morph_size)?;
                        let rate = rd.f32()?;
                        if let MorphKind::Group(group) = &mut kind {
                            if index >= 0 && (index as usize) < morph_count as usize {
                                group.push((index as u32, rate));
                            }
                        }
                    }
                    1 => {
                        let index = rd.uindex(vertex_size)?;
                        let o = rd.vec3()?;
                        if index as usize >= vertex_count {
                            return Err("PMX morph vertex index out of range".into());
                        }
                        if let MorphKind::Vertex(offsets) = &mut kind {
                            offsets.push((index, [o[0], o[1], -o[2]]));
                        }
                    }
                    2 => {
                        rd.index(bone_size)?;
                        rd.vec3()?;
                        rd.vec4()?;
                    }
                    3..=7 => {
                        rd.uindex(vertex_size)?;
                        rd.vec4()?;
                    }
                    8 => {
                        rd.index(material_size)?;
                        rd.u8()?;
                        rd.vec4()?;
                        rd.vec3()?;
                        rd.f32()?;
                        rd.vec3()?;
                        rd.vec4()?;
                        rd.f32()?;
                        rd.vec4()?;
                        rd.vec4()?;
                        rd.vec4()?;
                    }
                    9 => {
                        rd.index(morph_size)?;
                        rd.f32()?;
                    }
                    10 => {
                        rd.index(rigid_size)?;
                        rd.u8()?;
                        rd.vec3()?;
                        rd.vec3()?;
                    }
                    _ => return Err("Unsupported PMX morph type".into()),
                }
            }
            if matches!(&kind, MorphKind::Vertex(_) | MorphKind::Group(_)) {
                if let Some(slot) = vowel_slot(&name) {
                    if vowels[slot].is_none() {
                        vowels[slot] = Some(morphs.len());
                    }
                }
            }
            morphs.push(Morph {
                name,
                name_en,
                kind,
            });
        }

        let mut loaded: HashMap<i32, Option<Arc<image::RgbaImage>>> = HashMap::new();
        let mut texture_bytes = 0usize;
        for material in &mut materials {
            let index = material.texture_index;
            if index < 0 || index as usize >= texture_paths.len() {
                continue;
            }
            let texture = loaded.entry(index).or_insert_with(|| {
                let image = load_texture(path, &texture_paths[index as usize])?;
                texture_bytes += image.len();
                Some(image)
            });
            if texture_bytes > 128 << 20 {
                return Err("PMX texture memory limit exceeded".into());
            }
            material.texture = (*texture).clone();
        }

        let mut bone_names = HashMap::new();
        for (i, bone) in bones.iter().enumerate() {
            if !bone.name.is_empty() {
                bone_names.entry(bone.name.clone()).or_insert(i);
            }
            if !bone.name_en.is_empty() {
                bone_names.entry(bone.name_en.clone()).or_insert(i);
            }
        }
        let mut morph_names = HashMap::new();
        for (i, morph) in morphs.iter().enumerate() {
            if !morph.name.is_empty() {
                morph_names.entry(morph.name.clone()).or_insert(i);
            }
            if !morph.name_en.is_empty() {
                morph_names.entry(morph.name_en.clone()).or_insert(i);
            }
        }
        let (bone_tracks, morph_tracks, max_frame) = match motion {
            Some(m) if !m.is_empty() => {
                parse_vmd(m, &bone_names, &morph_names, bones.len(), morphs.len())?
            }
            _ => (
                (0..bones.len()).map(|_| None).collect(),
                (0..morphs.len()).map(|_| None).collect(),
                0.0,
            ),
        };

        let mut rig = Self {
            positions,
            normals,
            uvs,
            weights,
            indices,
            materials,
            bones,
            morphs,
            vowels,
            bone_tracks,
            morph_tracks,
            apply_morphs: true,
            max_frame,
            bytes: 0,
        };
        rig.bytes = rig.estimate_bytes();
        Ok(rig)
    }

    pub(super) fn pose(&self, frame: f32, vowels: [f32; 5]) -> Result<Vec<super::Part>, String> {
        if !frame.is_finite() {
            return Err("Invalid animation frame".into());
        }
        let use_vmd = frame >= 0.0;
        let (bpos, brot) = self.bone_transforms(if use_vmd { frame } else { -1.0 })?;
        let offsets = self.morph_offsets(if use_vmd { frame } else { -1.0 }, vowels)?;

        let mut parts = Vec::new();
        for material in &self.materials {
            if material.count == 0 {
                continue;
            }
            if parts.len() >= MAX_PARTS {
                return Err("Too many PMX material groups".into());
            }
            let textured = material.texture.is_some();
            let mut mesh: super::Mesh = Vec::with_capacity(material.count);
            let mut uv: Vec<[f32; 2]> = if textured {
                Vec::with_capacity(material.count)
            } else {
                Vec::new()
            };
            let [r, g, b, a] = material.diffuse;
            let range = &self.indices[material.start..material.start + material.count];
            for tri in range.chunks_exact(3) {
                for &vi in &[tri[0], tri[2], tri[1]] {
                    let v = vi as usize;
                    let offset = offsets.get(v).copied().unwrap_or([0.0; 3]);
                    let (p, n) = self.skin(v, offset, &bpos, &brot);
                    mesh.push([p[0], p[1], p[2], n[0], n[1], n[2], r, g, b, a]);
                    if textured {
                        uv.push(self.uvs[v]);
                    }
                }
            }
            if mesh.is_empty() {
                continue;
            }
            parts.push(super::Part {
                mesh,
                uv,
                texture: material.texture.clone(),
                ..Default::default()
            });
        }
        if parts.is_empty() {
            return Err("PMX has no geometry".into());
        }
        Ok(parts)
    }

    pub(super) fn max_frame(&self) -> f32 {
        self.max_frame
    }

    pub(super) fn disable_morph_tracks(&mut self) {
        self.apply_morphs = false;
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    fn estimate_bytes(&self) -> usize {
        let mut total = std::mem::size_of::<Self>();
        total += self.positions.len() * 12
            + self.normals.len() * 12
            + self.uvs.len() * 8
            + self.weights.len() * std::mem::size_of::<Weights>()
            + self.indices.len() * 4
            + self.materials.len() * std::mem::size_of::<Material>();
        for bone in &self.bones {
            total += bone.name.len() + bone.name_en.len() + std::mem::size_of::<Bone>();
        }
        for morph in &self.morphs {
            total += morph.name.len() + morph.name_en.len() + std::mem::size_of::<Morph>();
            match &morph.kind {
                MorphKind::Vertex(v) => {
                    total += v.capacity() * std::mem::size_of::<(u32, [f32; 3])>();
                }
                MorphKind::Group(g) => {
                    total += g.capacity() * std::mem::size_of::<(u32, f32)>();
                }
                MorphKind::None => {}
            }
        }
        for track in self.bone_tracks.iter().flatten() {
            total += track.keys.capacity() * std::mem::size_of::<(u32, [f32; 3], [f32; 4])>();
        }
        for track in self.morph_tracks.iter().flatten() {
            total += track.keys.capacity() * std::mem::size_of::<(u32, f32)>();
        }
        let mut seen = HashSet::new();
        for material in &self.materials {
            if let Some(texture) = &material.texture {
                if seen.insert(Arc::as_ptr(texture) as usize) {
                    total += texture.width() as usize * texture.height() as usize * 4;
                }
            }
        }
        total
    }

    fn bone_transforms(&self, frame: f32) -> Result<(Vec<[f32; 3]>, Vec<Mat3>), String> {
        let count = self.bones.len();
        let mut pos = vec![[0.0; 3]; count];
        let mut rot = vec![identity(); count];
        let mut state = vec![0u8; count];
        let mut stack = Vec::new();
        for i in 0..count {
            if state[i] == 2 {
                continue;
            }
            stack.clear();
            let mut current = i as i32;
            let mut depth = 0usize;
            while current >= 0 {
                let c = current as usize;
                if c >= count {
                    return Err("Invalid PMX bone parent".into());
                }
                if state[c] == 2 {
                    break;
                }
                if state[c] == 1 {
                    return Err("PMX bone hierarchy cycle".into());
                }
                state[c] = 1;
                stack.push(c);
                depth += 1;
                if depth > MAX_BONE_DEPTH {
                    return Err("PMX bone hierarchy too deep".into());
                }
                current = self.bones[c].parent;
            }
            while let Some(c) = stack.pop() {
                let (trans, quat) = if frame >= 0.0 {
                    self.bone_tracks[c]
                        .as_ref()
                        .map(|track| sample_bone(track, frame))
                        .unwrap_or(([0.0; 3], [0.0, 0.0, 0.0, 1.0]))
                } else {
                    ([0.0; 3], [0.0, 0.0, 0.0, 1.0])
                };
                let parent = self.bones[c].parent;
                let rest = if parent >= 0 {
                    let pp = self.bones[parent as usize].pos;
                    let p = self.bones[c].pos;
                    [p[0] - pp[0], p[1] - pp[1], p[2] - pp[2]]
                } else {
                    self.bones[c].pos
                };
                let local_t = [rest[0] + trans[0], rest[1] + trans[1], rest[2] + trans[2]];
                let local_m = quat_to_mat(quat);
                if parent >= 0 {
                    let p = parent as usize;
                    rot[c] = mul3(rot[p], local_m);
                    let d = rotate(rot[p], local_t);
                    pos[c] = [pos[p][0] + d[0], pos[p][1] + d[1], pos[p][2] + d[2]];
                } else {
                    rot[c] = local_m;
                    pos[c] = local_t;
                }
                state[c] = 2;
            }
        }
        Ok((pos, rot))
    }

    fn morph_offsets(&self, frame: f32, vowels: [f32; 5]) -> Result<Vec<[f32; 3]>, String> {
        let count = self.morphs.len();
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut direct = vec![0.0f32; count];
        let mut any = false;
        if frame >= 0.0 && self.apply_morphs {
            for (i, track) in self.morph_tracks.iter().enumerate() {
                if let Some(track) = track {
                    let weight = sample_morph(track, frame);
                    if weight != 0.0 {
                        direct[i] += weight;
                        any = true;
                    }
                }
            }
        }
        for (k, &slot) in self.vowels.iter().enumerate() {
            let weight = vowels[k];
            if weight.is_finite() && weight > 0.0 {
                let weight = weight.clamp(0.0, 1.0);
                if let Some(index) = slot {
                    direct[index] += weight;
                    any = true;
                }
            }
        }
        if !any {
            return Ok(Vec::new());
        }
        // Acyclic morph groups can still expand exponentially via shared children.
        let mut budget = 1_000_000;
        let mut effective = vec![0.0f32; count];
        let mut visiting = vec![false; count];
        for i in 0..count {
            if direct[i] != 0.0 {
                resolve_morph(
                    i,
                    direct[i],
                    0,
                    &self.morphs,
                    &mut effective,
                    &mut visiting,
                    &mut budget,
                )?;
            }
        }
        let mut any_vertex = false;
        for i in 0..count {
            if effective[i] > 0.0 {
                if let MorphKind::Vertex(offsets) = &self.morphs[i].kind {
                    if !offsets.is_empty() {
                        any_vertex = true;
                        break;
                    }
                }
            }
        }
        if !any_vertex {
            return Ok(Vec::new());
        }
        let mut offsets = vec![[0.0f32; 3]; self.positions.len()];
        for i in 0..count {
            let weight = effective[i];
            if !weight.is_finite() || weight <= 0.0 {
                continue;
            }
            let weight = weight.clamp(0.0, 1.0);
            if let MorphKind::Vertex(vertex_offsets) = &self.morphs[i].kind {
                for &(vi, offset) in vertex_offsets {
                    let p = &mut offsets[vi as usize];
                    p[0] += offset[0] * weight;
                    p[1] += offset[1] * weight;
                    p[2] += offset[2] * weight;
                }
            }
        }
        Ok(offsets)
    }

    fn skin(
        &self,
        vertex: usize,
        offset: [f32; 3],
        bpos: &[[f32; 3]],
        brot: &[Mat3],
    ) -> ([f32; 3], [f32; 3]) {
        let base_pos = self.positions[vertex];
        let base = [
            base_pos[0] + offset[0],
            base_pos[1] + offset[1],
            base_pos[2] + offset[2],
        ];
        let base_normal = self.normals[vertex];
        let weights = self.weights[vertex];
        let mut out_pos = [0.0f32; 3];
        let mut out_normal = [0.0f32; 3];
        let mut total = 0.0f32;
        for k in 0..4 {
            let bone = weights.b[k];
            let weight = weights.w[k];
            if bone < 0 || weight == 0.0 {
                continue;
            }
            let bone = bone as usize;
            if bone >= self.bones.len() {
                continue;
            }
            let rest = self.bones[bone].pos;
            let d = [base[0] - rest[0], base[1] - rest[1], base[2] - rest[2]];
            let rp = rotate(brot[bone], d);
            let wp = [
                bpos[bone][0] + rp[0],
                bpos[bone][1] + rp[1],
                bpos[bone][2] + rp[2],
            ];
            let rn = rotate(brot[bone], base_normal);
            for j in 0..3 {
                out_pos[j] += weight * wp[j];
                out_normal[j] += weight * rn[j];
            }
            total += weight;
        }
        if total > 1e-8 {
            let inv = 1.0 / total;
            for j in 0..3 {
                out_pos[j] *= inv;
                out_normal[j] *= inv;
            }
            let len = (out_normal[0] * out_normal[0]
                + out_normal[1] * out_normal[1]
                + out_normal[2] * out_normal[2])
                .sqrt();
            if len > 1e-8 && len.is_finite() {
                out_normal = [
                    out_normal[0] / len,
                    out_normal[1] / len,
                    out_normal[2] / len,
                ];
            } else {
                out_normal = base_normal;
            }
        } else {
            out_pos = base;
            out_normal = base_normal;
        }
        (out_pos, out_normal)
    }
}

fn resolve_morph(
    index: usize,
    weight: f32,
    depth: usize,
    morphs: &[Morph],
    effective: &mut [f32],
    visiting: &mut [bool],
    budget: &mut usize,
) -> Result<(), String> {
    *budget = budget
        .checked_sub(1)
        .ok_or("PMX morph expansion limit exceeded")?;
    if depth > MAX_GROUP_DEPTH || !weight.is_finite() || weight == 0.0 || index >= morphs.len() {
        return Ok(());
    }
    match &morphs[index].kind {
        MorphKind::Vertex(_) => effective[index] += weight,
        MorphKind::Group(children) => {
            if visiting[index] {
                return Err("Cycle in PMX morph groups".into());
            }
            visiting[index] = true;
            for &(child, rate) in children {
                let next = weight * rate;
                if next.is_finite() {
                    resolve_morph(
                        child as usize,
                        next,
                        depth + 1,
                        morphs,
                        effective,
                        visiting,
                        budget,
                    )?;
                }
            }
            visiting[index] = false;
        }
        MorphKind::None => {}
    }
    Ok(())
}

fn sample_bone(track: &BoneTrack, frame: f32) -> ([f32; 3], [f32; 4]) {
    let keys = &track.keys;
    let first = match keys.first() {
        Some(first) => first,
        None => return ([0.0; 3], [0.0, 0.0, 0.0, 1.0]),
    };
    if frame <= first.0 as f32 {
        return (first.1, first.2);
    }
    let last = keys.last().unwrap();
    if frame >= last.0 as f32 {
        return (last.1, last.2);
    }
    let next = keys.partition_point(|k| k.0 as f32 <= frame);
    let a = &keys[next - 1];
    let b = &keys[next];
    let span = b.0 as f32 - a.0 as f32;
    let t = if span > 0.0 {
        ((frame - a.0 as f32) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let trans = [
        a.1[0] + (b.1[0] - a.1[0]) * t,
        a.1[1] + (b.1[1] - a.1[1]) * t,
        a.1[2] + (b.1[2] - a.1[2]) * t,
    ];
    (trans, slerp(a.2, b.2, t))
}

fn sample_morph(track: &MorphTrack, frame: f32) -> f32 {
    let keys = &track.keys;
    let first = match keys.first() {
        Some(first) => first,
        None => return 0.0,
    };
    if frame <= first.0 as f32 {
        return first.1;
    }
    let last = keys.last().unwrap();
    if frame >= last.0 as f32 {
        return last.1;
    }
    let next = keys.partition_point(|k| k.0 as f32 <= frame);
    let a = &keys[next - 1];
    let b = &keys[next];
    let span = b.0 as f32 - a.0 as f32;
    let t = if span > 0.0 {
        ((frame - a.0 as f32) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    a.1 + (b.1 - a.1) * t
}

fn identity() -> Mat3 {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}

fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n > 1e-8 && n.is_finite() {
        [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn slerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let mut b = b;
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        dot = -dot;
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    if dot > 0.9995 {
        return normalize_quat([
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ]);
    }
    let theta = dot.clamp(-1.0, 1.0).acos();
    let sin = theta.sin();
    let wa = ((1.0 - t) * theta).sin() / sin;
    let wb = (t * theta).sin() / sin;
    normalize_quat([
        a[0] * wa + b[0] * wb,
        a[1] * wa + b[1] * wb,
        a[2] * wa + b[2] * wb,
        a[3] * wa + b[3] * wb,
    ])
}

fn quat_to_mat(q: [f32; 4]) -> Mat3 {
    let [x, y, z, w] = q;
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    [
        [1.0 - 2.0 * (yy + zz), 2.0 * (xy - wz), 2.0 * (xz + wy)],
        [2.0 * (xy + wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz - wx)],
        [2.0 * (xz - wy), 2.0 * (yz + wx), 1.0 - 2.0 * (xx + yy)],
    ]
}

fn mul3(a: Mat3, b: Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn rotate(m: Mat3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u8v(out: &mut Vec<u8>, v: u8) {
        out.push(v);
    }
    fn u16v(out: &mut Vec<u8>, v: u16) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn i32v(out: &mut Vec<u8>, v: i32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn f32v(out: &mut Vec<u8>, v: f32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn text(out: &mut Vec<u8>, s: &str) {
        i32v(out, s.len() as i32);
        out.extend_from_slice(s.as_bytes());
    }
    fn vec3(out: &mut Vec<u8>, v: [f32; 3]) {
        for x in v {
            f32v(out, x);
        }
    }
    fn vec4(out: &mut Vec<u8>, v: [f32; 4]) {
        for x in v {
            f32v(out, x);
        }
    }

    fn minimal_pmx() -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"PMX ");
        f32v(&mut out, 2.0);
        u8v(&mut out, 8);
        // UTF-8, 0 add UV, 1-byte vertex/texture/material/bone/morph/rigid indices.
        out.extend_from_slice(&[1, 0, 1, 1, 1, 1, 1, 1]);
        for _ in 0..4 {
            text(&mut out, "");
        }
        i32v(&mut out, 3);
        for (p, uv) in [
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([1.0, 0.0, 0.0], [1.0, 0.0]),
            ([0.0, 1.0, 0.0], [0.0, 1.0]),
        ] {
            vec3(&mut out, p);
            vec3(&mut out, [0.0, 0.0, -1.0]);
            f32v(&mut out, uv[0]);
            f32v(&mut out, uv[1]);
            u8v(&mut out, 0); // BDEF1
            u8v(&mut out, 0); // bone 0
            f32v(&mut out, 0.0); // edge
        }
        i32v(&mut out, 3);
        out.extend_from_slice(&[0, 1, 2]);
        i32v(&mut out, 0); // textures
        i32v(&mut out, 1); // materials
        text(&mut out, "");
        text(&mut out, "");
        vec4(&mut out, [1.0, 0.0, 0.0, 1.0]);
        vec3(&mut out, [0.0; 3]);
        f32v(&mut out, 0.0);
        vec3(&mut out, [0.0; 3]);
        u8v(&mut out, 0);
        vec4(&mut out, [0.0; 4]);
        f32v(&mut out, 0.0);
        u8v(&mut out, 0xFF); // texture -1
        u8v(&mut out, 0xFF); // env -1
        u8v(&mut out, 0);
        u8v(&mut out, 1); // shared toon
        u8v(&mut out, 0);
        text(&mut out, "");
        i32v(&mut out, 3);
        i32v(&mut out, 1); // bones
        text(&mut out, "root");
        text(&mut out, "");
        vec3(&mut out, [0.0; 3]);
        u8v(&mut out, 0xFF); // parent -1
        i32v(&mut out, 0);
        u16v(&mut out, 0);
        vec3(&mut out, [0.0; 3]);
        i32v(&mut out, 1); // morphs
        text(&mut out, "あ");
        text(&mut out, "");
        u8v(&mut out, 1);
        u8v(&mut out, 1); // vertex morph
        i32v(&mut out, 1);
        u8v(&mut out, 0); // vertex 0
        vec3(&mut out, [0.0, 1.0, 0.0]);
        out
    }

    fn minimal_vmd() -> Vec<u8> {
        let mut out = vec![0u8; 30];
        out[..25].copy_from_slice(b"Vocaloid Motion Data 0002");
        out.extend_from_slice(&[0u8; 20]);
        out.extend_from_slice(&1u32.to_le_bytes());
        let mut name = [0u8; 15];
        name[..4].copy_from_slice(b"root");
        out.extend_from_slice(&name);
        out.extend_from_slice(&0u32.to_le_bytes());
        vec3(&mut out, [1.0, 2.0, 3.0]);
        vec4(&mut out, [0.0, 0.0, 0.0, 1.0]);
        out.extend_from_slice(&[0u8; 64]);
        out.extend_from_slice(&1u32.to_le_bytes());
        let mut morph = [0u8; 15];
        morph[..2].copy_from_slice(&[0x82, 0xA0]); // Shift-JIS あ
        out.extend_from_slice(&morph);
        out.extend_from_slice(&0u32.to_le_bytes());
        f32v(&mut out, 0.5);
        out
    }

    #[test]
    fn loads_pmx_vmd_and_vowel_morph() {
        let pmx = minimal_pmx();
        let vmd = minimal_vmd();
        let path = std::path::Path::new("/tmp/model.pmx");
        let mut rig = Rig::load(&pmx, path, Some(&vmd)).unwrap();
        assert_eq!(rig.max_frame(), 0.0);
        assert!(rig.bytes() > 0);

        let parts = rig.pose(0.0, [1.0, 0.0, 0.0, 0.0, 0.0]).unwrap();
        assert_eq!(parts.len(), 1);
        assert!(parts[0].uv.is_empty());
        assert_eq!(parts[0].material, [0.0, 0.65, 0.35, 0.0]);
        let mesh = &parts[0].mesh;
        assert_eq!(mesh.len(), 3);
        // Index order flips for right-handed output: 0, 2, 1.
        assert_eq!(&mesh[0][..3], &[1.0, 3.0, -3.0]);
        assert_eq!(&mesh[1][..3], &[1.0, 3.0, -3.0]);
        assert_eq!(&mesh[2][..3], &[2.0, 2.0, -3.0]);
        assert_eq!(&mesh[0][3..6], &[0.0, 0.0, 1.0]);
        assert_eq!(&mesh[0][6..10], &[1.0, 0.0, 0.0, 1.0]);

        rig.disable_morph_tracks();
        let parts = rig.pose(0.0, [0.0; 5]).unwrap();
        assert_eq!(&parts[0].mesh[0][..3], &[1.0, 2.0, -3.0]);

        let bind = rig.pose(-1.0, [0.0; 5]).unwrap();
        assert_eq!(&bind[0].mesh[0][..3], &[0.0, 0.0, 0.0]);
    }
}
