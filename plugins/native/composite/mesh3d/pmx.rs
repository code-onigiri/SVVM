use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

#[path = "pmx_dynamics.rs"]
mod pmx_dynamics;
#[path = "custom.rs"]
pub(super) mod custom;
#[path = "pmx_pose.rs"]
pub(crate) mod pmx_pose;

use pmx_dynamics::{Ik, IkLink, Joint, RigidBody};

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
const MAX_FRAMES: usize = 65_536;
const MAX_RIGID: usize = 4_096;
const MAX_JOINTS: usize = 4_096;
const MAX_IK_LINKS: usize = 64;

pub(super) type Mat3 = [[f32; 3]; 3];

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
    name: String,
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

pub(super) struct Bone {
    name: String,
    name_en: String,
    pos: [f32; 3],
    parent: i32,
    layer: i32,
    tail: [f32; 3],
    ik: Option<Ik>,
    append_parent: i32,
    append_ratio: f32,
    append_rot: bool,
    append_trans: bool,
}

struct BoneTrack {
    keys: Vec<(u32, [f32; 3], [f32; 4], [u8; 16])>,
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
    bone_names: HashMap<String, usize>,
    bone_names_lower: HashMap<String, usize>,
    morphs: Vec<Morph>,
    morph_names: HashMap<String, usize>,
    morph_names_lower: HashMap<String, usize>,
    vowels: [Option<usize>; 5],
    bone_tracks: Vec<Option<BoneTrack>>,
    morph_tracks: Vec<Option<MorphTrack>>,
    timeline: Option<pmx_pose::Timeline>,
    timeline_raw: String,
    has_custom_pose: bool,
    auto_blink: bool,
    shape_keys_present: bool,
    apply_morphs: bool,
    max_frame: f32,
    bytes: usize,
    rigid_bodies: Vec<RigidBody>,
    joints: Vec<Joint>,
    ik_enabled: bool,
    physics_enabled: bool,
    colliders_enabled: bool,
}

const MORPH_ALIASES: &[(&str, &[&str])] = &[
    ("あ", &["vrc.v_aa", "aa", "a", "Fcl_MTH_A", "MTH_A"]),
    ("い", &["vrc.v_ih", "ih", "i", "Fcl_MTH_I", "MTH_I"]),
    ("う", &["vrc.v_ou", "ou", "u", "Fcl_MTH_U", "MTH_U"]),
    ("え", &["vrc.v_e", "ee", "e", "Fcl_MTH_E", "MTH_E"]),
    ("お", &["vrc.v_oh", "oh", "o", "Fcl_MTH_O", "MTH_O"]),
    (
        "まばたき",
        &["blink", "Fcl_EYE_Close", "EYE_Close", "Blink"],
    ),
    (
        "ウィンク",
        &["blinkLeft", "Fcl_EYE_Close_L", "wink_l", "Wink"],
    ),
    ("ウィンク右", &["blinkRight", "Fcl_EYE_Close_R", "wink_r"]),
    (
        "笑い",
        &["happy", "joy", "smile", "Fcl_ALL_Joy", "Fcl_EYE_Joy"],
    ),
    (
        "怒り",
        &["angry", "anger", "Fcl_ALL_Angry", "Fcl_BRW_Angry"],
    ),
    (
        "困る",
        &["sad", "sorrow", "Fcl_ALL_Sorrow", "Fcl_BRW_Sorrow"],
    ),
    ("びっくり", &["surprised", "surprise", "Fcl_ALL_Surprised"]),
];

const VOWEL_KEYS: [&[&str]; 5] = [
    &["あ", "vrc.v_aa", "aa", "A", "Fcl_MTH_A", "MTH_A", "あ２"],
    &["い", "vrc.v_ih", "ih", "I", "Fcl_MTH_I", "MTH_I"],
    &["う", "vrc.v_ou", "ou", "u", "U", "Fcl_MTH_U", "MTH_U"],
    &["え", "vrc.v_e", "ee", "e", "E", "Fcl_MTH_E", "MTH_E"],
    &["お", "vrc.v_oh", "oh", "o", "O", "Fcl_MTH_O", "MTH_O"],
];
const BLINK_KEYS: &[&str] = &[
    "まばたき",
    "blink",
    "Blink",
    "Fcl_EYE_Close",
    "EYE_Close",
    "eyes_close",
];
const BLINK_L_KEYS: &[&str] = &[
    "ウィンク",
    "ウィンク左",
    "blinkLeft",
    "Fcl_EYE_Close_L",
    "wink_l",
    "Wink",
];
const BLINK_R_KEYS: &[&str] = &["ウィンク右", "blinkRight", "Fcl_EYE_Close_R", "wink_r"];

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
    bones_lower: &HashMap<String, usize>,
    morphs: &HashMap<String, usize>,
    morphs_lower: &HashMap<String, usize>,
    bone_count: usize,
    morph_count: usize,
) -> Result<(Vec<Option<BoneTrack>>, Vec<Option<MorphTrack>>, f32), String> {
    if bytes.len() < 30 || !bytes.starts_with(b"Vocaloid Motion Data") {
        return Err("Invalid VMD header".into());
    }
    let model_name_len = if bytes.starts_with(b"Vocaloid Motion Data 0002") {
        20
    } else if bytes.starts_with(b"Vocaloid Motion Data file") {
        10
    } else {
        return Err("Invalid VMD header".into());
    };
    let mut rd = Rd::new(&bytes[30..]);
    rd.take(model_name_len)?; // model name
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
        let raw_interp = rd.take(64)?; // interpolation curves
        let mut interp = [0u8; 16];
        interp.copy_from_slice(&raw_interp[..16]);
        if !name.is_empty() {
            max_frame = max_frame.max(frame as f32);
        }
        let index = bones
            .get(&name)
            .or_else(|| bones_lower.get(&name.to_lowercase()))
            .copied();
        if let Some(index) = index {
            let trans = [pos[0], pos[1], -pos[2]];
            let quat = normalize_quat([-rot[0], -rot[1], rot[2], rot[3]]);
            bone_tracks[index]
                .get_or_insert_with(|| BoneTrack { keys: Vec::new() })
                .keys
                .push((frame, trans, quat, interp));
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
        if !name.is_empty() {
            max_frame = max_frame.max(frame as f32);
        }
        let index = morphs
            .get(&name)
            .or_else(|| morphs_lower.get(&name.to_lowercase()))
            .copied();
        if let Some(index) = index {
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

fn parse_physics(
    rd: &mut Rd<'_>,
    encoding: u8,
    bone_size: u8,
    morph_size: u8,
    rigid_size: u8,
) -> Result<(Vec<RigidBody>, Vec<Joint>), String> {
    if rd.remaining() < 4 {
        return Ok((Vec::new(), Vec::new()));
    }
    let frame_count = rd.i32()?;
    if frame_count < 0 || frame_count as usize > MAX_FRAMES {
        return Err("PMX display frame count out of range".into());
    }
    for _ in 0..frame_count {
        rd.text(encoding)?;
        rd.text(encoding)?;
        rd.u8()?; // special flag
        let elements = rd.i32()?;
        if elements < 0 || elements as usize > MAX_BONES + MAX_MORPHS {
            return Err("PMX display frame element count out of range".into());
        }
        for _ in 0..elements {
            match rd.u8()? {
                0 => {
                    rd.index(bone_size)?;
                }
                1 => {
                    rd.index(morph_size)?;
                }
                _ => return Err("Invalid PMX display frame element type".into()),
            }
        }
    }
    if rd.remaining() < 4 {
        return Ok((Vec::new(), Vec::new()));
    }
    let body_count = rd.i32()?;
    if body_count < 0 || body_count as usize > MAX_RIGID {
        return Err("PMX rigid body count out of range".into());
    }
    let mut rigid_bodies = Vec::with_capacity(body_count as usize);
    for _ in 0..body_count {
        rd.text(encoding)?; // name
        rd.text(encoding)?; // name_en
        let bone = rd.index(bone_size)?;
        let group = rd.u8()?;
        let mask = rd.u16()?;
        let shape = rd.u8()?;
        let size = rd.vec3()?;
        let pos = rd.vec3()?;
        let rot = rd.vec3()?;
        rd.f32()?; // mass
        let lin_damp = rd.f32()?;
        rd.f32()?; // angular damping
        rd.f32()?; // restitution
        rd.f32()?; // friction
        let mode = rd.u8()?;
        rigid_bodies.push(RigidBody {
            bone,
            group,
            mask,
            shape,
            size,
            pos: [pos[0], pos[1], -pos[2]],
            rot,
            lin_damp,
            mode,
        });
    }
    if rd.remaining() < 4 {
        return Ok((rigid_bodies, Vec::new()));
    }
    let joint_count = rd.i32()?;
    if joint_count < 0 || joint_count as usize > MAX_JOINTS {
        return Err("PMX joint count out of range".into());
    }
    let mut joints = Vec::with_capacity(joint_count as usize);
    for _ in 0..joint_count {
        rd.text(encoding)?; // name
        rd.text(encoding)?; // name_en
        rd.u8()?; // joint type
        let rb_a = rd.index(rigid_size)?;
        let rb_b = rd.index(rigid_size)?;
        rd.vec3()?; // position
        rd.vec3()?; // rotation
        rd.vec3()?; // translation min
        rd.vec3()?; // translation max
        let rot_min = rd.vec3()?;
        let rot_max = rd.vec3()?;
        rd.vec3()?; // spring translation
        let spring_rot = rd.vec3()?;
        joints.push(Joint {
            rb_a,
            rb_b,
            rot_min,
            rot_max,
            spring_rot,
        });
    }
    Ok((rigid_bodies, joints))
}

impl Rig {
    pub(super) fn controls(&self) -> [Vec<String>; 2] {
        [
            self.bones.iter().map(|b| b.name.clone()).collect(),
            self.morphs.iter().map(|m| m.name.clone()).collect(),
        ]
    }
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
            let name = rd.text(encoding)?;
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
                name,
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
        let mut tail_refs: Vec<(i32, [f32; 3])> = Vec::with_capacity(bcap);
        for _ in 0..bone_count {
            let name = rd.text(encoding)?.trim().to_string();
            let name_en = rd.text(encoding)?.trim().to_string();
            let p = rd.vec3()?;
            let parent = rd.index(bone_size)?;
            let layer = rd.i32()?;
            let flags = rd.u16()?;
            let (tail_bone, tail_offset) = if flags & 0x0001 != 0 {
                (rd.index(bone_size)?, [0.0; 3])
            } else {
                let t = rd.vec3()?;
                (-1, [t[0], t[1], -t[2]])
            };
            let (append_parent, append_ratio, append_rot, append_trans) = if flags & 0x0300 != 0 {
                let p = rd.index(bone_size)?;
                let r = rd.f32()?;
                (p, r, flags & 0x0100 != 0, flags & 0x0200 != 0)
            } else {
                (-1, 0.0, false, false)
            };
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
            let ik = if flags & 0x0020 != 0 {
                let target = rd.index(bone_size)?;
                let loops = rd.i32()?;
                let limit_angle = rd.f32()?;
                let link_count = rd.i32()?;
                if link_count < 0 || link_count as usize > MAX_BONES {
                    return Err("Invalid PMX IK link count".into());
                }
                let mut links = Vec::with_capacity((link_count as usize).min(MAX_IK_LINKS));
                for _ in 0..link_count {
                    let bone = rd.index(bone_size)?;
                    let has_limit = rd.u8()?;
                    let limits = if has_limit != 0 {
                        let raw_min = rd.vec3()?;
                        let raw_max = rd.vec3()?;
                        // Mirror Z to match the model-space handedness flip.
                        let min = [-raw_max[0], -raw_max[1], raw_min[2]];
                        let max = [-raw_min[0], -raw_min[1], raw_max[2]];
                        Some((
                            [min[0].min(max[0]), min[1].min(max[1]), min[2].min(max[2])],
                            [min[0].max(max[0]), min[1].max(max[1]), min[2].max(max[2])],
                        ))
                    } else {
                        None
                    };
                    if links.len() < MAX_IK_LINKS {
                        links.push(IkLink { bone, limits });
                    }
                }
                Some(Ik {
                    target,
                    loops,
                    limit_angle,
                    links,
                })
            } else {
                None
            };
            tail_refs.push((tail_bone, tail_offset));
            bones.push(Bone {
                name,
                name_en,
                pos: [p[0], p[1], -p[2]],
                parent,
                layer,
                tail: [0.0; 3],
                ik,
                append_parent,
                append_ratio,
                append_rot,
                append_trans,
            });
        }
        for bone in &bones {
            if bone.parent < -1 || bone.parent >= bones.len() as i32 {
                return Err("Invalid PMX bone parent".into());
            }
        }
        for (i, &(tail_bone, tail_offset)) in tail_refs.iter().enumerate() {
            let tail = if tail_bone >= 0 && (tail_bone as usize) < bones.len() {
                let b = &bones[i].pos;
                let t = &bones[tail_bone as usize].pos;
                [t[0] - b[0], t[1] - b[1], t[2] - b[2]]
            } else {
                tail_offset
            };
            bones[i].tail = tail;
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

        let (rigid_bodies, joints) =
            parse_physics(&mut rd, encoding, bone_size, morph_size, rigid_size)?;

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
        let mut bone_names_lower = HashMap::new();
        for (i, bone) in bones.iter().enumerate() {
            for name in [&bone.name, &bone.name_en] {
                if !name.is_empty() {
                    bone_names.entry(name.clone()).or_insert(i);
                    bone_names_lower.entry(name.to_lowercase()).or_insert(i);
                }
            }
        }
        let mut morph_names = HashMap::new();
        let mut morph_names_lower = HashMap::new();
        for (i, morph) in morphs.iter().enumerate() {
            for name in [&morph.name, &morph.name_en] {
                if !name.is_empty() {
                    morph_names.entry(name.clone()).or_insert(i);
                    morph_names_lower.entry(name.to_lowercase()).or_insert(i);
                }
            }
        }
        for (mmd, candidates) in MORPH_ALIASES {
            let mut found = morph_names
                .get(*mmd)
                .or_else(|| morph_names_lower.get(&mmd.to_lowercase()))
                .copied();
            if found.is_none() {
                for candidate in candidates.iter() {
                    if let Some(&index) = morph_names
                        .get(*candidate)
                        .or_else(|| morph_names_lower.get(&candidate.to_lowercase()))
                    {
                        found = Some(index);
                        break;
                    }
                }
            }
            if let Some(index) = found {
                morph_names.entry((*mmd).to_string()).or_insert(index);
                morph_names_lower.entry(mmd.to_lowercase()).or_insert(index);
            }
        }
        let (bone_tracks, morph_tracks, max_frame) = match motion {
            Some(m) if !m.is_empty() => parse_vmd(
                m,
                &bone_names,
                &bone_names_lower,
                &morph_names,
                &morph_names_lower,
                bones.len(),
                morphs.len(),
            )?,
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
            bone_names,
            bone_names_lower,
            morphs,
            morph_names,
            morph_names_lower,
            vowels,
            bone_tracks,
            morph_tracks,
            timeline: None,
            timeline_raw: String::new(),
            has_custom_pose: false,
            auto_blink: false,
            shape_keys_present: false,
            apply_morphs: true,
            max_frame,
            bytes: 0,
            rigid_bodies,
            joints,
            ik_enabled: true,
            physics_enabled: true,
            colliders_enabled: true,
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
        self.build_parts(&bpos, &brot, &offsets)
    }

    pub(super) fn settings(&mut self, shape: &serde_json::Value) -> Result<(), String> {
        self.ik_enabled = pmx_pose::flag(shape, "EnableIK", true);
        self.physics_enabled = pmx_pose::flag(shape, "EnableSpringBone", false);
        self.colliders_enabled = pmx_pose::flag(shape, "SpringEnableColliders", true);
        self.apply_morphs = pmx_pose::flag(shape, "VmdApplyMorphs", true);
        self.auto_blink = pmx_pose::flag(shape, "EnableAutoBlink", false);
        let timeline_raw = shape
            .get("BonePoseTimelineData")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let timeline = if timeline_raw.trim().is_empty() {
            None
        } else {
            pmx_pose::parse_timeline(&timeline_raw, |name| {
                self.bone_names
                    .get(name)
                    .or_else(|| self.bone_names_lower.get(&name.to_lowercase()))
                    .copied()
            })
        };
        self.has_custom_pose = timeline.as_ref().is_some_and(|t| t.has_any_pose())
            || pmx_pose::bone_tracks_present(shape);
        self.shape_keys_present = pmx_pose::shape_keys_present(shape);
        self.timeline = timeline;
        self.timeline_raw = timeline_raw;
        Ok(())
    }

    pub(super) fn sample(
        &self,
        frame: f32,
        vowels: [f32; 5],
        shape: &serde_json::Value,
        local: u64,
        duration: u64,
        fps: f32,
    ) -> Result<Vec<super::Part>, String> {
        if !frame.is_finite() {
            return Err("Invalid animation frame".into());
        }
        let fps = if fps.is_finite() && fps > 0.0 {
            fps
        } else {
            30.0
        };
        let duration = duration.max(1);
        let offsets = self.morph_offsets_sample(frame, vowels, shape, local, duration, fps)?;
        let (bpos, brot) = self.bone_transforms_sample(frame, shape, local, duration, fps)?;
        self.build_parts(&bpos, &brot, &offsets)
    }

    fn build_parts(
        &self,
        bpos: &[[f32; 3]],
        brot: &[Mat3],
        offsets: &[[f32; 3]],
    ) -> Result<Vec<super::Part>, String> {
        let mut parts = Vec::new();
        for material in &self.materials {
            if material.count == 0 {
                continue;
            }
            if parts.len() >= MAX_PARTS {
                return Err("Too many PMX material groups".into());
            }
            let mut mesh: super::Mesh = Vec::with_capacity(material.count);
            let mut uv = Vec::with_capacity(material.count);
            let [r, g, b, a] = material.diffuse;
            let range = &self.indices[material.start..material.start + material.count];
            for tri in range.chunks_exact(3) {
                for &vi in &[tri[0], tri[2], tri[1]] {
                    let v = vi as usize;
                    let offset = offsets.get(v).copied().unwrap_or([0.0; 3]);
                    let (p, n) = self.skin(v, offset, bpos, brot);
                    mesh.push([p[0], p[1], p[2], n[0], n[1], n[2], r, g, b, a]);
                    uv.push(self.uvs[v]);
                }
            }
            if mesh.is_empty() {
                continue;
            }
            parts.push(super::Part {
                name: material.name.clone(),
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

    pub(super) fn configure(&mut self, ik: bool, physics: bool, colliders: bool) {
        self.ik_enabled = ik;
        self.physics_enabled = physics;
        self.colliders_enabled = colliders;
    }

    pub(super) fn dynamic(&self) -> bool {
        let ik = self.ik_enabled
            && self.bones.iter().any(|b| {
                b.ik.as_ref()
                    .is_some_and(|ik| ik.target >= 0 && !ik.links.is_empty())
            });
        let physics = self.physics_enabled
            && self
                .rigid_bodies
                .iter()
                .any(|rb| rb.mode != 0 && rb.bone >= 0 && (rb.bone as usize) < self.bones.len());
        ik || physics || self.auto_blink || self.has_custom_pose || self.shape_keys_present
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
            if let Some(ik) = &bone.ik {
                total += ik.links.capacity() * std::mem::size_of::<IkLink>();
            }
        }
        total += self.rigid_bodies.capacity() * std::mem::size_of::<RigidBody>()
            + self.joints.capacity() * std::mem::size_of::<Joint>();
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
            total +=
                track.keys.capacity() * std::mem::size_of::<(u32, [f32; 3], [f32; 4], [u8; 16])>();
        }
        total += (self.bone_names.len() + self.bone_names_lower.len()) * 48
            + (self.morph_names.len() + self.morph_names_lower.len()) * 48;
        if let Some(timeline) = &self.timeline {
            total += timeline.bytes();
        }
        total += self.timeline_raw.len();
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

    fn bone_order(&self) -> Result<Vec<usize>, String> {
        let count = self.bones.len();
        let mut state = vec![0u8; count];
        let mut order = Vec::with_capacity(count);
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
                state[c] = 2;
                order.push(c);
            }
        }
        Ok(order)
    }

    fn rest_local(&self, bone: usize) -> [f32; 3] {
        let parent = self.bones[bone].parent;
        if parent >= 0 {
            let pp = self.bones[parent as usize].pos;
            let p = self.bones[bone].pos;
            [p[0] - pp[0], p[1] - pp[1], p[2] - pp[2]]
        } else {
            self.bones[bone].pos
        }
    }

    fn sample_local(&self, frame: f32) -> (Vec<[f32; 3]>, Vec<[f32; 4]>) {
        let count = self.bones.len();
        let mut local_t = vec![[0.0; 3]; count];
        let mut local_q = vec![[0.0, 0.0, 0.0, 1.0]; count];
        let clamped = if frame >= 0.0 {
            frame.min(self.max_frame.max(0.0))
        } else {
            -1.0
        };
        for c in 0..count {
            let rest = self.rest_local(c);
            let (trans, quat) = if clamped >= 0.0 {
                self.bone_tracks[c]
                    .as_ref()
                    .map(|track| sample_bone(track, clamped))
                    .unwrap_or(([0.0; 3], [0.0, 0.0, 0.0, 1.0]))
            } else {
                ([0.0; 3], [0.0, 0.0, 0.0, 1.0])
            };
            local_t[c] = [rest[0] + trans[0], rest[1] + trans[1], rest[2] + trans[2]];
            local_q[c] = quat;
        }
        (local_t, local_q)
    }

    fn fk_into(
        &self,
        local_t: &[[f32; 3]],
        local_q: &[[f32; 4]],
        order: &[usize],
        pos: &mut [[f32; 3]],
        rot: &mut [Mat3],
    ) {
        for &c in order {
            let parent = self.bones[c].parent;
            let local_m = quat_to_mat(local_q[c]);
            if parent >= 0 {
                let p = parent as usize;
                rot[c] = mul3(rot[p], local_m);
                let d = rotate(rot[p], local_t[c]);
                pos[c] = [pos[p][0] + d[0], pos[p][1] + d[1], pos[p][2] + d[2]];
            } else {
                rot[c] = local_m;
                pos[c] = local_t[c];
            }
        }
    }

    fn animated_pose_with(
        &self,
        frame: f32,
        order: &[usize],
    ) -> Result<(Vec<[f32; 3]>, Vec<Mat3>, Vec<[f32; 3]>, Vec<[f32; 4]>), String> {
        let count = self.bones.len();
        let (mut local_t, mut local_q) = self.sample_local(frame);
        let mut pos = vec![[0.0; 3]; count];
        let mut rot = vec![identity(); count];
        self.fk_into(&local_t, &local_q, order, &mut pos, &mut rot);
        if frame >= 0.0 && self.ik_enabled {
            self.solve_ik(&local_t, &mut local_q, &mut pos, &mut rot, order)?;
        }
        if frame >= 0.0 && self.has_append() {
            self.apply_append(&mut local_t, &mut local_q, &mut pos, &mut rot, order);
        }
        Ok((pos, rot, local_t, local_q))
    }

    fn has_append(&self) -> bool {
        self.bones
            .iter()
            .any(|bone| bone.append_rot || bone.append_trans)
    }

    fn apply_append(
        &self,
        local_t: &mut [[f32; 3]],
        local_q: &mut [[f32; 4]],
        pos: &mut [[f32; 3]],
        rot: &mut [Mat3],
        order: &[usize],
    ) {
        let count = self.bones.len();
        let mut indices: Vec<usize> = (0..count)
            .filter(|&i| self.bones[i].append_rot || self.bones[i].append_trans)
            .collect();
        indices.sort_by_key(|&i| (self.bones[i].layer, i));
        let mut changed = false;
        for i in indices {
            let bone = &self.bones[i];
            let src = bone.append_parent;
            if src < 0 || src as usize >= count || src as usize == i {
                continue;
            }
            let src = src as usize;
            let ratio = if bone.append_ratio.is_finite() {
                bone.append_ratio
            } else {
                0.0
            };
            if bone.append_rot {
                let src_q = local_q[src];
                let blended = append_rotation_blend(src_q, ratio);
                local_q[i] = normalize_quat(quat_mul(local_q[i], blended));
                changed = true;
            }
            if bone.append_trans {
                let rest_src = self.rest_local(src);
                let delta_src = sub3(local_t[src], rest_src);
                local_t[i] = add3(local_t[i], scale3(delta_src, ratio));
                changed = true;
            }
        }
        if changed {
            self.fk_into(local_t, local_q, order, pos, rot);
        }
    }

    fn animated_pose(&self, frame: f32) -> Result<(Vec<[f32; 3]>, Vec<Mat3>), String> {
        let order = self.bone_order()?;
        let (pos, rot, _, _) = self.animated_pose_with(frame, &order)?;
        Ok((pos, rot))
    }

    fn resolve_bone(&self, name: &str) -> Option<usize> {
        if let Some(&index) = self.bone_names.get(name) {
            return Some(index);
        }
        if let Some(stripped) = name.strip_prefix("[IK] ") {
            if let Some(&index) = self
                .bone_names
                .get(stripped)
                .or_else(|| self.bone_names_lower.get(&stripped.to_lowercase()))
            {
                return Some(index);
            }
        }
        self.bone_names_lower.get(&name.to_lowercase()).copied()
    }

    fn animated_pose_with_sample(
        &self,
        frame: f32,
        shape: &serde_json::Value,
        local: u64,
        duration: u64,
        order: &[usize],
    ) -> Result<(Vec<[f32; 3]>, Vec<Mat3>, Vec<[f32; 3]>, Vec<[f32; 4]>), String> {
        let count = self.bones.len();
        let mut delta_t = vec![[0.0; 3]; count];
        let mut delta_q = vec![[0.0, 0.0, 0.0, 1.0]; count];
        let weight =
            super::primitive::value(shape, "RigPoseWeight", 100.0, local, duration) / 100.0;
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if weight > 1e-4 {
            if frame >= 0.0 {
                let clamped = frame.min(self.max_frame.max(0.0));
                for c in 0..count {
                    if let Some(track) = &self.bone_tracks[c] {
                        let (trans, quat) = sample_bone(track, clamped);
                        delta_t[c] = trans;
                        delta_q[c] = quat;
                    }
                }
            }
            let raw = shape
                .get("BonePoseTimelineData")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let fallback = if raw != self.timeline_raw && !raw.trim().is_empty() {
                pmx_pose::parse_timeline(raw, |name| self.resolve_bone(name))
            } else {
                None
            };
            let timeline = if raw == self.timeline_raw {
                self.timeline.as_ref().or(fallback.as_ref())
            } else {
                fallback.as_ref()
            };
            if let Some(timeline) = timeline {
                timeline.evaluate(local as f32, &mut delta_t, &mut delta_q);
            }
            let mut resolve = |name: &str| self.resolve_bone(name);
            pmx_pose::eval_bone_tracks(
                shape,
                local,
                duration,
                &mut resolve,
                &mut delta_t,
                &mut delta_q,
            );
            if weight < 1.0 - 1e-6 {
                for c in 0..count {
                    delta_t[c] = scale3(delta_t[c], weight);
                    delta_q[c] = slerp([0.0, 0.0, 0.0, 1.0], delta_q[c], weight);
                }
            }
        }
        let mut local_t = vec![[0.0; 3]; count];
        let mut local_q = vec![[0.0, 0.0, 0.0, 1.0]; count];
        for c in 0..count {
            let rest = self.rest_local(c);
            local_t[c] = add3(rest, delta_t[c]);
            local_q[c] = delta_q[c];
        }
        let mut pos = vec![[0.0; 3]; count];
        let mut rot = vec![identity(); count];
        self.fk_into(&local_t, &local_q, order, &mut pos, &mut rot);
        if frame >= 0.0 && pmx_pose::flag(shape, "EnableIK", self.ik_enabled) {
            self.solve_ik(&local_t, &mut local_q, &mut pos, &mut rot, order)?;
        }
        if frame >= 0.0 && self.has_append() {
            self.apply_append(&mut local_t, &mut local_q, &mut pos, &mut rot, order);
        }
        Ok((pos, rot, local_t, local_q))
    }

    fn solve_ik(
        &self,
        local_t: &[[f32; 3]],
        local_q: &mut [[f32; 4]],
        pos: &mut [[f32; 3]],
        rot: &mut [Mat3],
        order: &[usize],
    ) -> Result<(), String> {
        let count = self.bones.len();
        let mut budget = 2_000_000usize;
        let mut ik_indices: Vec<usize> = (0..count)
            .filter(|&i| self.bones[i].ik.as_ref().is_some_and(|ik| ik.target >= 0))
            .collect();
        ik_indices.sort_by_key(|&i| (self.bones[i].layer, i));
        for ik_idx in ik_indices {
            let Some(ik) = &self.bones[ik_idx].ik else {
                continue;
            };
            if ik.target < 0 || ik.target as usize >= count {
                continue;
            }
            let target = ik.target as usize;
            let goal = pos[ik_idx];
            let rest_goal = self.bones[ik_idx].pos;
            if dist2(goal, rest_goal) < 1e-6 {
                continue;
            }
            let loops = ik.loops.clamp(1, 40) as usize;
            let max_step = if ik.limit_angle > 1e-5 {
                ik.limit_angle
            } else {
                std::f32::consts::PI
            };
            for iter in 0..loops {
                if dist2(pos[target], goal) < 1e-5 {
                    break;
                }
                for link in &ik.links {
                    if link.bone < 0 || link.bone as usize >= count {
                        continue;
                    }
                    let li = link.bone as usize;
                    let link_pos = pos[li];
                    let to_target = sub3(pos[target], link_pos);
                    let to_goal = sub3(goal, link_pos);
                    let lt = len3(to_target);
                    let lg = len3(to_goal);
                    if lt < 1e-5 || lg < 1e-5 {
                        continue;
                    }
                    let from = scale3(to_target, 1.0 / lt);
                    let to = scale3(to_goal, 1.0 / lg);
                    let mut angle = dot3(from, to).clamp(-1.0, 1.0).acos();
                    if angle < 1e-4 {
                        continue;
                    }
                    angle = angle.min(max_step);
                    let Some(axis) = normalize3(cross3(from, to)) else {
                        continue;
                    };
                    let parent = self.bones[li].parent;
                    let local_axis = if parent >= 0 {
                        transpose_rotate(rot[parent as usize], axis)
                    } else {
                        axis
                    };
                    let Some(local_axis) = normalize3(local_axis) else {
                        continue;
                    };
                    let delta = quat_from_axis_angle(local_axis, angle);
                    let mut new_q = normalize_quat(quat_mul(delta, local_q[li]));
                    if let Some((min, max)) = link.limits {
                        let mut e = quat_to_euler(new_q);
                        // First-pass knee stability when only X is constrained.
                        if iter == 0
                            && (max[1] - min[1]).abs() < 1e-3
                            && (max[2] - min[2]).abs() < 1e-3
                        {
                            if e[0] < min[0] || e[0] > max[0] {
                                e[0] = e[0].clamp(min[0], max[0]);
                            }
                        }
                        for k in 0..3 {
                            e[k] = e[k].clamp(min[k], max[k]);
                        }
                        new_q = euler_to_quat(e);
                    }
                    local_q[li] = new_q;
                    budget = budget
                        .checked_sub(order.len())
                        .ok_or("PMX IK work limit exceeded")?;
                    self.fk_into(local_t, local_q, order, pos, rot);
                }
            }
        }
        Ok(())
    }

    fn bone_transforms(&self, frame: f32) -> Result<(Vec<[f32; 3]>, Vec<Mat3>), String> {
        let order = self.bone_order()?;
        let (mut pos, mut rot, mut local_t, mut local_q) =
            self.animated_pose_with(frame, &order)?;
        if frame >= 0.0 && self.physics_enabled && !self.rigid_bodies.is_empty() {
            let motions = pmx_dynamics::simulate(
                &self.bones,
                &self.rigid_bodies,
                &self.joints,
                self.colliders_enabled,
                frame,
                |f| self.animated_pose(f),
            )?;
            self.apply_motions(
                &motions,
                &order,
                &mut local_t,
                &mut local_q,
                &mut pos,
                &mut rot,
            );
        }
        Ok((pos, rot))
    }

    fn bone_transforms_sample(
        &self,
        frame: f32,
        shape: &serde_json::Value,
        local: u64,
        duration: u64,
        fps: f32,
    ) -> Result<(Vec<[f32; 3]>, Vec<Mat3>), String> {
        let duration = duration.max(1);
        let physics_enabled = pmx_pose::flag(shape, "EnableSpringBone", self.physics_enabled);
        let colliders_enabled =
            pmx_pose::flag(shape, "SpringEnableColliders", self.colliders_enabled);
        let order = self.bone_order()?;
        let (mut pos, mut rot, mut local_t, mut local_q) =
            self.animated_pose_with_sample(frame, shape, local, duration, &order)?;
        if frame >= 0.0 && physics_enabled && !self.rigid_bodies.is_empty() {
            let target = frame.floor();
            let local_at = |f: f32| -> u64 {
                if (f - target).abs() < 1e-4 {
                    local
                } else {
                    let delta = (target - f).max(0.0);
                    let value = local as f32 - delta * fps / 30.0;
                    if value <= 0.0 {
                        0
                    } else {
                        value.round() as u64
                    }
                }
            };
            let settings_at = |f: f32| {
                let local_frame = local_at(f);
                pmx_dynamics::Settings {
                    stiffness: super::primitive::value(
                        shape,
                        "SpringStiffness",
                        1.0,
                        local_frame,
                        duration,
                    ),
                    drag: super::primitive::value(shape, "SpringDrag", 1.0, local_frame, duration),
                    gravity: super::primitive::value(
                        shape,
                        "SpringGravity",
                        1.0,
                        local_frame,
                        duration,
                    ),
                    wind_strength: super::primitive::value(
                        shape,
                        "SpringWindStrength",
                        0.0,
                        local_frame,
                        duration,
                    ),
                    wind_dir_deg: super::primitive::value(
                        shape,
                        "SpringWindDirection",
                        0.0,
                        local_frame,
                        duration,
                    ),
                }
            };
            let motions = pmx_dynamics::simulate_with(
                &self.bones,
                &self.rigid_bodies,
                &self.joints,
                colliders_enabled,
                frame,
                settings_at,
                |f| {
                    let local_frame = local_at(f);
                    let (pos, rot, _, _) =
                        self.animated_pose_with_sample(f, shape, local_frame, duration, &order)?;
                    Ok((pos, rot))
                },
            )?;
            self.apply_motions(
                &motions,
                &order,
                &mut local_t,
                &mut local_q,
                &mut pos,
                &mut rot,
            );
        }
        Ok((pos, rot))
    }

    fn apply_motions(
        &self,
        motions: &[pmx_dynamics::BodyMotion],
        order: &[usize],
        local_t: &mut [[f32; 3]],
        local_q: &mut [[f32; 4]],
        pos: &mut [[f32; 3]],
        rot: &mut [Mat3],
    ) {
        let count = self.bones.len();
        let mut motion_order: Vec<usize> = (0..motions.len()).collect();
        motion_order.sort_by_key(|&i| {
            let mut b = motions[i].bone;
            let mut depth = 0usize;
            while b < count && depth < 64 {
                let p = self.bones[b].parent;
                if p < 0 || p as usize >= count || p as usize == b {
                    break;
                }
                b = p as usize;
                depth += 1;
            }
            depth
        });
        for mi in motion_order {
            let motion = &motions[mi];
            let b = motion.bone;
            if b >= count {
                continue;
            }
            let tip = add3(motion.arm, motion.disp);
            if let (Some(from), Some(to)) = (normalize3(motion.arm), normalize3(tip)) {
                let angle = dot3(from, to).clamp(-1.0, 1.0).acos();
                if angle > 1e-5 {
                    if let Some(axis) = normalize3(cross3(from, to)) {
                        let parent = self.bones[b].parent;
                        let local_axis = if parent >= 0 {
                            transpose_rotate(rot[parent as usize], axis)
                        } else {
                            axis
                        };
                        if let Some(local_axis) = normalize3(local_axis) {
                            let delta = quat_from_axis_angle(local_axis, angle);
                            local_q[b] = normalize_quat(quat_mul(delta, local_q[b]));
                        }
                    }
                }
            }
            if motion.mode >= 2 && len3(motion.disp) > 1e-8 {
                let parent = self.bones[b].parent;
                let d_local = if parent >= 0 {
                    transpose_rotate(rot[parent as usize], motion.disp)
                } else {
                    motion.disp
                };
                local_t[b] = add3(local_t[b], d_local);
            }
            let parent = self.bones[b].parent;
            let local_m = quat_to_mat(local_q[b]);
            if parent >= 0 && (parent as usize) < count {
                let p = parent as usize;
                rot[b] = mul3(rot[p], local_m);
                let d = rotate(rot[p], local_t[b]);
                pos[b] = [pos[p][0] + d[0], pos[p][1] + d[1], pos[p][2] + d[2]];
            } else {
                rot[b] = local_m;
                pos[b] = local_t[b];
            }
        }
        self.fk_into(local_t, local_q, order, pos, rot);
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
        self.morph_offsets_from(&direct, true)
    }

    fn resolve_morph_key(&self, name: &str) -> Option<usize> {
        self.morph_names
            .get(name)
            .or_else(|| self.morph_names_lower.get(&name.to_lowercase()))
            .copied()
    }

    fn resolve_morph_candidates(&self, candidates: &[&str]) -> Option<usize> {
        for candidate in candidates {
            if let Some(&index) = self.morph_names.get(*candidate) {
                return Some(index);
            }
            if let Some(&index) = self.morph_names_lower.get(&candidate.to_lowercase()) {
                return Some(index);
            }
        }
        None
    }

    fn morph_offsets_sample(
        &self,
        frame: f32,
        vowels: [f32; 5],
        shape: &serde_json::Value,
        local: u64,
        duration: u64,
        fps: f32,
    ) -> Result<Vec<[f32; 3]>, String> {
        let count = self.morphs.len();
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut direct = vec![0.0f32; count];
        let mut any = false;
        let mut manual_indices = HashSet::new();
        let mut manual_lower = HashSet::new();
        let mut used_lower = HashSet::new();
        pmx_pose::for_each_entry(shape, "ShapeKeys", |entry| {
            if !pmx_pose::flag(entry, "IsEnabled", true) {
                return;
            }
            let Some(name) = entry.get("KeyName").and_then(serde_json::Value::as_str) else {
                return;
            };
            if name.is_empty() {
                return;
            }
            let weight = super::primitive::value(entry, "Weight", 0.0, local, duration) / 100.0;
            manual_lower.insert(name.to_lowercase());
            if weight.is_finite() && weight.abs() > 1e-4 {
                if let Some(index) = self.resolve_morph_key(name) {
                    direct[index] += weight;
                    any = true;
                    manual_indices.insert(index);
                    let morph = &self.morphs[index];
                    used_lower.insert(morph.name.to_lowercase());
                    used_lower.insert(morph.name_en.to_lowercase());
                }
            }
        });
        let apply_vmd = self.apply_morphs && pmx_pose::flag(shape, "VmdApplyMorphs", true);
        if frame >= 0.0 && apply_vmd {
            for (i, track) in self.morph_tracks.iter().enumerate() {
                let Some(track) = track else {
                    continue;
                };
                let weight = sample_morph(track, frame);
                if !weight.is_finite() || weight.abs() <= 1e-4 {
                    continue;
                }
                let morph = &self.morphs[i];
                let name_lower = morph.name.to_lowercase();
                let en_lower = morph.name_en.to_lowercase();
                if manual_indices.contains(&i)
                    || manual_lower.contains(&name_lower)
                    || manual_lower.contains(&en_lower)
                {
                    continue;
                }
                direct[i] += weight;
                any = true;
                used_lower.insert(name_lower);
                used_lower.insert(en_lower);
            }
        }
        for (k, weight) in vowels.iter().copied().enumerate() {
            if !weight.is_finite() || weight <= 1e-3 {
                continue;
            }
            let weight = weight.clamp(0.0, 1.0);
            let Some(index) = self.resolve_morph_candidates(VOWEL_KEYS[k]) else {
                continue;
            };
            let morph = &self.morphs[index];
            let name_lower = morph.name.to_lowercase();
            let en_lower = morph.name_en.to_lowercase();
            if used_lower.contains(&name_lower) || used_lower.contains(&en_lower) {
                continue;
            }
            direct[index] += weight;
            any = true;
            used_lower.insert(name_lower);
            used_lower.insert(en_lower);
        }
        if pmx_pose::flag(shape, "EnableAutoBlink", false) {
            let interval =
                super::primitive::value(shape, "AutoBlinkInterval", 3.5, local, duration);
            let blink = pmx_pose::auto_blink(local, fps, interval, 0).clamp(0.0, 1.0);
            if blink > 1e-3 {
                if let Some(index) = self.resolve_morph_candidates(BLINK_KEYS) {
                    let morph = &self.morphs[index];
                    let name_lower = morph.name.to_lowercase();
                    let en_lower = morph.name_en.to_lowercase();
                    if !used_lower.contains(&name_lower) && !used_lower.contains(&en_lower) {
                        direct[index] += blink;
                        any = true;
                        used_lower.insert(name_lower);
                        used_lower.insert(en_lower);
                    }
                } else {
                    for candidates in [BLINK_L_KEYS, BLINK_R_KEYS] {
                        let Some(index) = self.resolve_morph_candidates(candidates) else {
                            continue;
                        };
                        let morph = &self.morphs[index];
                        let name_lower = morph.name.to_lowercase();
                        let en_lower = morph.name_en.to_lowercase();
                        if used_lower.contains(&name_lower) || used_lower.contains(&en_lower) {
                            continue;
                        }
                        direct[index] += blink;
                        any = true;
                        used_lower.insert(name_lower);
                        used_lower.insert(en_lower);
                    }
                }
            }
        }
        if !any {
            return Ok(Vec::new());
        }
        self.morph_offsets_from(&direct, false)
    }

    fn morph_offsets_from(&self, direct: &[f32], clamp: bool) -> Result<Vec<[f32; 3]>, String> {
        let count = self.morphs.len();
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
        let active = |weight: f32| {
            if clamp {
                weight > 0.0
            } else {
                weight != 0.0 && weight.is_finite()
            }
        };
        let mut any_vertex = false;
        for i in 0..count {
            if active(effective[i]) {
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
            let mut weight = effective[i];
            if !weight.is_finite() || !active(weight) {
                continue;
            }
            if clamp {
                weight = weight.clamp(0.0, 1.0);
            }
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
    let span = (b.0 as f32 - a.0 as f32).max(1e-5);
    let t = ((frame - a.0 as f32) / span).clamp(0.0, 1.0);
    let curve = b.3;
    let tx = solve_bezier_y(
        t,
        curve[0] as f32 / 127.0,
        curve[4] as f32 / 127.0,
        curve[8] as f32 / 127.0,
        curve[12] as f32 / 127.0,
    );
    let ty = solve_bezier_y(
        t,
        curve[1] as f32 / 127.0,
        curve[5] as f32 / 127.0,
        curve[9] as f32 / 127.0,
        curve[13] as f32 / 127.0,
    );
    let tz = solve_bezier_y(
        t,
        curve[2] as f32 / 127.0,
        curve[6] as f32 / 127.0,
        curve[10] as f32 / 127.0,
        curve[14] as f32 / 127.0,
    );
    let tr = solve_bezier_y(
        t,
        curve[3] as f32 / 127.0,
        curve[7] as f32 / 127.0,
        curve[11] as f32 / 127.0,
        curve[15] as f32 / 127.0,
    );
    let trans = [
        a.1[0] + (b.1[0] - a.1[0]) * tx,
        a.1[1] + (b.1[1] - a.1[1]) * ty,
        a.1[2] + (b.1[2] - a.1[2]) * tz,
    ];
    (trans, slerp(a.2, b.2, tr))
}

fn solve_bezier_y(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if (x1 - y1).abs() < 1e-4 && (x2 - y2).abs() < 1e-4 {
        return t;
    }
    let x = t;
    let mut low = 0.0f32;
    let mut high = 1.0f32;
    let mut s = t;
    for _ in 0..8 {
        let bx = eval_bezier(s, x1, x2) - x;
        if bx.abs() < 1e-4 {
            break;
        }
        if bx < 0.0 {
            low = s;
        } else {
            high = s;
        }
        s = (low + high) * 0.5;
    }
    eval_bezier(s, y1, y2)
}

fn eval_bezier(s: f32, p1: f32, p2: f32) -> f32 {
    let u = 1.0 - s;
    3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s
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

fn transpose_rotate(m: Mat3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
    ]
}

fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale3(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn len3(a: [f32; 3]) -> f32 {
    dot3(a, a).sqrt()
}

fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = sub3(a, b);
    dot3(d, d)
}

fn normalize3(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = len3(a);
    if l > 1e-6 && l.is_finite() {
        Some(scale3(a, 1.0 / l))
    } else {
        None
    }
}

fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn quat_from_axis_angle(axis: [f32; 3], angle: f32) -> [f32; 4] {
    let half = angle * 0.5;
    let s = half.sin();
    [axis[0] * s, axis[1] * s, axis[2] * s, half.cos()]
}

fn quat_to_euler(q: [f32; 4]) -> [f32; 3] {
    let q = normalize_quat(q);
    let [x, y, z, w] = q;
    let sinr = 2.0 * (w * x + y * z);
    let cosr = 1.0 - 2.0 * (x * x + y * y);
    let rx = sinr.atan2(cosr);
    let sinp = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0);
    let ry = sinp.asin();
    let siny = 2.0 * (w * z + x * y);
    let cosy = 1.0 - 2.0 * (y * y + z * z);
    let rz = siny.atan2(cosy);
    [rx, ry, rz]
}

fn euler_to_quat(e: [f32; 3]) -> [f32; 4] {
    let qx = quat_from_axis_angle([1.0, 0.0, 0.0], e[0]);
    let qy = quat_from_axis_angle([0.0, 1.0, 0.0], e[1]);
    let qz = quat_from_axis_angle([0.0, 0.0, 1.0], e[2]);
    normalize_quat(quat_mul(quat_mul(qz, qy), qx))
}

fn scale_quat_angle(q: [f32; 4], scale: f32) -> [f32; 4] {
    let mut q = normalize_quat(q);
    if q[3] < 0.0 {
        q = [-q[0], -q[1], -q[2], -q[3]];
    }
    let w = q[3].clamp(-1.0, 1.0);
    let angle = 2.0 * w.acos();
    let sin_half = (1.0 - w * w).max(0.0).sqrt();
    if sin_half < 1e-5 || angle < 1e-5 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let axis = [q[0] / sin_half, q[1] / sin_half, q[2] / sin_half];
    quat_from_axis_angle(axis, angle * scale)
}

fn append_rotation_blend(q: [f32; 4], ratio: f32) -> [f32; 4] {
    let q = normalize_quat(q);
    if ratio >= 0.0 {
        if ratio > 1.0 {
            scale_quat_angle(q, ratio)
        } else {
            slerp([0.0, 0.0, 0.0, 1.0], q, ratio.clamp(0.0, 1.0))
        }
    } else {
        slerp(
            [0.0, 0.0, 0.0, 1.0],
            [-q[0], -q[1], -q[2], q[3]],
            (-ratio).clamp(0.0, 1.0),
        )
    }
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
        pmx_with_morph("あ")
    }

    fn pmx_with_morph(morph_name: &str) -> Vec<u8> {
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
        text(&mut out, morph_name);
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
        assert_eq!(parts[0].uv.len(), parts[0].mesh.len());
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

    struct TBone {
        name: &'static str,
        pos: [f32; 3],
        parent: i32,
        tail: [f32; 3],
        ik: Option<(i32, i32, f32, Vec<(i32, Option<([f32; 3], [f32; 3])>)>)>,
    }

    struct TBody {
        bone: i32,
        group: u8,
        mask: u16,
        shape: u8,
        size: [f32; 3],
        pos: [f32; 3],
        rot: [f32; 3],
        lin_damp: f32,
        mode: u8,
    }

    struct TJoint {
        rb_a: i32,
        rb_b: i32,
        rot_min: [f32; 3],
        rot_max: [f32; 3],
        spring_rot: [f32; 3],
    }

    fn pmx_model(bones: &[TBone], bodies: &[TBody], joints: &[TJoint]) -> Vec<u8> {
        pmx_model_with_append(bones, bodies, joints, &[])
    }

    fn pmx_model_with_append(
        bones: &[TBone],
        bodies: &[TBody],
        joints: &[TJoint],
        append: &[(usize, i32, bool, bool, f32)],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"PMX ");
        f32v(&mut out, 2.0);
        u8v(&mut out, 8);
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
            u8v(&mut out, 0);
            u8v(&mut out, 0);
            f32v(&mut out, 0.0);
        }
        i32v(&mut out, 3);
        out.extend_from_slice(&[0, 1, 2]);
        i32v(&mut out, 0);
        i32v(&mut out, 1);
        text(&mut out, "");
        text(&mut out, "");
        vec4(&mut out, [1.0, 1.0, 1.0, 1.0]);
        vec3(&mut out, [0.0; 3]);
        f32v(&mut out, 0.0);
        vec3(&mut out, [0.0; 3]);
        u8v(&mut out, 0);
        vec4(&mut out, [0.0; 4]);
        f32v(&mut out, 0.0);
        u8v(&mut out, 0xFF);
        u8v(&mut out, 0xFF);
        u8v(&mut out, 0);
        u8v(&mut out, 1);
        u8v(&mut out, 0);
        text(&mut out, "");
        i32v(&mut out, 3);

        i32v(&mut out, bones.len() as i32);
        for (bi, b) in bones.iter().enumerate() {
            text(&mut out, b.name);
            text(&mut out, "");
            vec3(&mut out, b.pos);
            out.push(b.parent as i8 as u8);
            i32v(&mut out, 0);
            let append_entry = append.iter().find(|entry| entry.0 == bi);
            let mut flags = if b.ik.is_some() { 0x0020 } else { 0 };
            if let Some(&(_, _, rot, trans, _)) = append_entry {
                if rot {
                    flags |= 0x0100;
                }
                if trans {
                    flags |= 0x0200;
                }
            }
            u16v(&mut out, flags);
            vec3(&mut out, b.tail);
            if let Some(&(_, parent, _, _, ratio)) = append_entry {
                out.push(parent as i8 as u8);
                f32v(&mut out, ratio);
            }
            if let Some((target, loops, limit, links)) = &b.ik {
                out.push(*target as i8 as u8);
                i32v(&mut out, *loops);
                f32v(&mut out, *limit);
                i32v(&mut out, links.len() as i32);
                for (bone, limits) in links {
                    out.push(*bone as i8 as u8);
                    match limits {
                        Some((min, max)) => {
                            u8v(&mut out, 1);
                            vec3(&mut out, *min);
                            vec3(&mut out, *max);
                        }
                        None => u8v(&mut out, 0),
                    }
                }
            }
        }
        i32v(&mut out, 0); // morphs
        i32v(&mut out, 0); // display frames

        i32v(&mut out, bodies.len() as i32);
        for b in bodies {
            text(&mut out, "");
            text(&mut out, "");
            out.push(b.bone as i8 as u8);
            u8v(&mut out, b.group);
            u16v(&mut out, b.mask);
            u8v(&mut out, b.shape);
            vec3(&mut out, b.size);
            vec3(&mut out, b.pos);
            vec3(&mut out, b.rot);
            f32v(&mut out, 1.0);
            f32v(&mut out, b.lin_damp);
            f32v(&mut out, 0.5);
            f32v(&mut out, 0.0);
            f32v(&mut out, 0.0);
            u8v(&mut out, b.mode);
        }
        i32v(&mut out, joints.len() as i32);
        for j in joints {
            text(&mut out, "");
            text(&mut out, "");
            u8v(&mut out, 0);
            out.push(j.rb_a as i8 as u8);
            out.push(j.rb_b as i8 as u8);
            vec3(&mut out, [0.0; 3]);
            vec3(&mut out, [0.0; 3]);
            vec3(&mut out, [0.0; 3]);
            vec3(&mut out, [0.0; 3]);
            vec3(&mut out, j.rot_min);
            vec3(&mut out, j.rot_max);
            vec3(&mut out, [0.0; 3]);
            vec3(&mut out, j.spring_rot);
        }
        out
    }

    fn vmd_bone_keys(keys: &[(&str, u32, [f32; 3])]) -> Vec<u8> {
        let keys: Vec<_> = keys
            .iter()
            .map(|&(name, frame, pos)| (name, frame, pos, [0u8; 16]))
            .collect();
        vmd_bone_keys_interp(&keys)
    }

    fn vmd_bone_keys_interp(keys: &[(&str, u32, [f32; 3], [u8; 16])]) -> Vec<u8> {
        let mut out = vec![0u8; 30];
        out[..25].copy_from_slice(b"Vocaloid Motion Data 0002");
        out.extend_from_slice(&[0u8; 20]);
        out.extend_from_slice(&(keys.len() as u32).to_le_bytes());
        for &(name, frame, pos, interp) in keys {
            let mut n = [0u8; 15];
            let b = name.as_bytes();
            let l = b.len().min(15);
            n[..l].copy_from_slice(&b[..l]);
            out.extend_from_slice(&n);
            out.extend_from_slice(&frame.to_le_bytes());
            vec3(&mut out, pos);
            vec4(&mut out, [0.0, 0.0, 0.0, 1.0]);
            out.extend_from_slice(&interp);
            out.extend_from_slice(&[0u8; 48]);
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn vmd_bone_pose_keys(keys: &[(&str, u32, [f32; 3], [f32; 4])]) -> Vec<u8> {
        let mut out = vec![0u8; 30];
        out[..25].copy_from_slice(b"Vocaloid Motion Data 0002");
        out.extend_from_slice(&[0u8; 20]);
        out.extend_from_slice(&(keys.len() as u32).to_le_bytes());
        for &(name, frame, pos, rot) in keys {
            let mut n = [0u8; 15];
            let b = name.as_bytes();
            let l = b.len().min(15);
            n[..l].copy_from_slice(&b[..l]);
            out.extend_from_slice(&n);
            out.extend_from_slice(&frame.to_le_bytes());
            vec3(&mut out, pos);
            vec4(&mut out, rot);
            out.extend_from_slice(&[0u8; 64]);
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn vmd_legacy_root() -> Vec<u8> {
        let mut out = vec![0u8; 30];
        out[..25].copy_from_slice(b"Vocaloid Motion Data file");
        out.extend_from_slice(&[0u8; 10]);
        out.extend_from_slice(&1u32.to_le_bytes());
        let mut name = [0u8; 15];
        name[..4].copy_from_slice(b"root");
        out.extend_from_slice(&name);
        out.extend_from_slice(&3u32.to_le_bytes());
        vec3(&mut out, [1.0, 2.0, 3.0]);
        vec4(&mut out, [0.0, 0.0, 0.0, 1.0]);
        out.extend_from_slice(&[0u8; 64]);
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
        len3(sub3(a, b))
    }

    fn ik_bones(limit: Option<([f32; 3], [f32; 3])>) -> Vec<TBone> {
        vec![
            TBone {
                name: "root",
                pos: [0.0, 0.0, 0.0],
                parent: -1,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "upper",
                pos: [0.0, 1.0, 0.0],
                parent: 0,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "lower",
                pos: [0.0, 2.0, 0.0],
                parent: 1,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "foot",
                pos: [0.0, 3.0, 0.0],
                parent: 2,
                tail: [0.0, 0.2, 0.0],
                ik: None,
            },
            TBone {
                name: "ik_goal",
                pos: [0.0, 3.0, 0.0],
                parent: 0,
                tail: [0.0, 0.2, 0.0],
                ik: Some((3, 30, 0.8, vec![(2, limit), (1, None)])),
            },
        ]
    }

    #[test]
    fn ik_reaches_goal_and_respects_configure() {
        let pmx = pmx_model(&ik_bones(None), &[], &[]);
        let vmd = vmd_bone_keys(&[("ik_goal", 0, [0.8, -0.4, 0.0])]);
        let path = std::path::Path::new("/tmp/model.pmx");
        let mut rig = Rig::load(&pmx, path, Some(&vmd)).unwrap();

        let (pos, _) = rig.bone_transforms(0.0).unwrap();
        assert!(dist3(pos[3], pos[4]) < 0.05, "IK target should reach goal");

        assert!(rig.dynamic());
        rig.configure(false, false, true);
        assert!(!rig.dynamic());
        let (pos, _) = rig.bone_transforms(0.0).unwrap();
        assert!(
            dist3(pos[3], pos[4]) > 0.3,
            "IK should be disabled by configure"
        );

        rig.configure(true, false, true);
        let (pos, _) = rig.bone_transforms(0.0).unwrap();
        assert!(dist3(pos[3], pos[4]) < 0.05);
    }

    #[test]
    fn ik_knee_limits_clamp_link_rotation() {
        let limit = Some(([-0.3, 0.0, 0.0], [0.3, 0.0, 0.0]));
        let pmx = pmx_model(&ik_bones(limit), &[], &[]);
        let vmd = vmd_bone_keys(&[("ik_goal", 0, [1.2, -1.0, 0.0])]);
        let path = std::path::Path::new("/tmp/model.pmx");
        let rig = Rig::load(&pmx, path, Some(&vmd)).unwrap();

        let order = rig.bone_order().unwrap();
        let (local_t, mut local_q) = rig.sample_local(0.0);
        let mut pos = vec![[0.0; 3]; 5];
        let mut rot = vec![identity(); 5];
        rig.fk_into(&local_t, &local_q, &order, &mut pos, &mut rot);
        rig.solve_ik(&local_t, &mut local_q, &mut pos, &mut rot, &order)
            .unwrap();
        let e = quat_to_euler(local_q[2]);
        for k in 0..3 {
            let (min, max) = (limit.unwrap().0[k], limit.unwrap().1[k]);
            assert!(e[k] >= min - 1e-4 && e[k] <= max + 1e-4, "euler {e:?}");
        }
        assert!(
            dist3(pos[3], pos[4]) > 0.1,
            "limited knee should not reach far goal"
        );
    }

    fn physics_model(collider: Option<[f32; 3]>, radius: f32) -> Vec<u8> {
        let bones = vec![
            TBone {
                name: "root",
                pos: [0.0, 0.0, 0.0],
                parent: -1,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "hair",
                pos: [0.0, 2.0, 0.0],
                parent: 0,
                tail: [1.0, 0.0, 0.0],
                ik: None,
            },
        ];
        let mut bodies = Vec::new();
        if let Some(pos) = collider {
            bodies.push(TBody {
                bone: 0,
                group: 0,
                mask: 0xFFFF,
                shape: 0,
                size: [radius, 0.0, 0.0],
                pos,
                rot: [0.0; 3],
                lin_damp: 0.0,
                mode: 0,
            });
        }
        let dynamic = bodies.len() as i32;
        bodies.push(TBody {
            bone: 1,
            group: 1,
            mask: 0xFFFF,
            shape: 0,
            size: [0.1, 0.0, 0.0],
            pos: [0.5, 2.0, 0.0],
            rot: [0.0; 3],
            lin_damp: 0.5,
            mode: 2,
        });
        let joints = vec![TJoint {
            rb_a: 0,
            rb_b: dynamic,
            rot_min: [-0.8, -0.8, -0.8],
            rot_max: [0.8, 0.8, 0.8],
            spring_rot: [20.0, 20.0, 20.0],
        }];
        pmx_model(&bones, &bodies, &joints)
    }

    #[test]
    fn physics_swings_deterministically_and_beyond_motion_end() {
        let pmx = physics_model(None, 0.0);
        let path = std::path::Path::new("/tmp/model.pmx");
        let mut rig = Rig::load(&pmx, path, None).unwrap();
        assert_eq!(rig.max_frame(), 0.0);

        let (_, rot0) = rig.bone_transforms(0.0).unwrap();
        assert_eq!(rot0[1], identity());
        let (_, rot30) = rig.bone_transforms(30.0).unwrap();
        assert!(
            rot30[1][0][0] < 0.999,
            "hair should swing under gravity beyond motion end: {:?}",
            rot30[1]
        );
        let (_, rot30_again) = rig.bone_transforms(30.0).unwrap();
        assert_eq!(rot30, rot30_again);
        let _ = rig.bone_transforms(90.0).unwrap();
        let (_, rot30_seek) = rig.bone_transforms(30.0).unwrap();
        assert_eq!(rot30, rot30_seek, "seeking must be deterministic");

        assert!(rig.dynamic());
        rig.configure(true, false, true);
        let (_, rot_off) = rig.bone_transforms(30.0).unwrap();
        assert_eq!(rot_off[1], identity());
        rig.configure(true, true, true);
        assert!(rig.dynamic());
    }

    #[test]
    fn physics_collision_push_out() {
        let center = [0.5, 1.85, 0.0];
        let radius = 0.3;
        let pmx = physics_model(Some(center), radius);
        let path = std::path::Path::new("/tmp/model.pmx");
        let rig = Rig::load(&pmx, path, None).unwrap();
        let motions = pmx_dynamics::simulate(
            &rig.bones,
            &rig.rigid_bodies,
            &rig.joints,
            true,
            60.0,
            |f| rig.animated_pose(f),
        )
        .unwrap();
        let motion = motions.iter().find(|m| m.bone == 1).unwrap();
        let (pos, _) = rig.animated_pose(60.0).unwrap();
        let particle = add3(add3(pos[1], motion.arm), motion.disp);
        let d = dist3(particle, center);
        assert!(
            d >= radius + 0.1 - 1e-3,
            "particle {particle:?} penetrated collider, distance {d}"
        );

        let motions = pmx_dynamics::simulate(
            &rig.bones,
            &rig.rigid_bodies,
            &rig.joints,
            false,
            60.0,
            |f| rig.animated_pose(f),
        )
        .unwrap();
        let motion = motions.iter().find(|m| m.bone == 1).unwrap();
        let particle = add3(add3(pos[1], motion.arm), motion.disp);
        assert!(
            dist3(particle, center) < radius + 0.1 - 1e-3,
            "disabling colliders should allow penetration"
        );
    }

    const TIMELINE_KEYS: &str = "IPK1:H4sIAAAAAAAC/6tWKlOyMtRRSlKyio7VUcoGUtVKaUpWBhChaqU8JSulovz8EiUdpQKggIEOEAIVFsHYOoaxtbG1OmBNhrh0GWHXFVsLAIPqRXd/AAAA";
    const TIMELINE_BASE: &str = "IPK1:H4sIAAAAAAAC/6tWKlOyMtRRSlKyiq5WylOyUirKzy9R0lEqAAoY6hjoGMTqKBUB2QYgto5hbG1sLQBbXjkRNAAAAA==";
    const TIMELINE_DYNAMIC: &str = "IPK1:H4sIAAAAAAAC/32UzU7DMBCE38Vns9p/23kV1AsHLkgUVYgL6rtjpy0XmChKpFjZL+Mdz36Xr7JJLS9le/4u72Url/P5s9TyMReENOoTU1SmFqdaLnOR67rkdJ3vb3vVa9kYEJjmx7f7T/m17qUBS1Oa9irU1/8jEEAYyzePrEZtAswgICCgh3Rfu18PEURQJEHJc4hWpRiTkAkJSIMR9/Tq5EuCOwIYQ0Bjy9VH75OgCglIgpMpj9VHsyMnnSFgWNel39qhlY4kxCyKWH1UPfQykIak/TQ5cTu0MgIC2mBefRQ5tDKRhEbOzXJuYjbzyMtEGjqxevo9UtjKxhCQLkMfoYJWNqRgzJEw62+RwkZ2hvW95X4Q90hhIzsM5ezcsJaPTGErBxwMy0Ph31RhL0dgxDxOpo9YYTOFoQyl+3zac/WfnafrDwVTvcqhBQAA";

    #[test]
    fn sample_applies_timeline_bone_tracks_and_rig_weight() {
        let bones = vec![TBone {
            name: "root",
            pos: [0.0; 3],
            parent: -1,
            tail: [0.0; 3],
            ik: None,
        }];
        let pmx = pmx_model(&bones, &[], &[]);
        let path = std::path::Path::new("/tmp/model.pmx");
        let mut rig = Rig::load(&pmx, path, None).unwrap();
        assert!(!rig.dynamic());

        let shape = serde_json::json!({ "BonePoseTimelineData": TIMELINE_KEYS });
        rig.settings(&shape).unwrap();
        assert!(rig.dynamic());
        let parts = rig.sample(0.0, [0.0; 5], &shape, 5, 100, 30.0).unwrap();
        assert!(
            (parts[0].mesh[0][0] - 1.0).abs() < 1e-4,
            "timeline keyframes should interpolate root position: {:?}",
            parts[0].mesh[0]
        );
        let dynamic = serde_json::json!({ "BonePoseTimelineData": TIMELINE_DYNAMIC });
        let parts = rig.sample(0.0, [0.0; 5], &dynamic, 10, 100, 30.0).unwrap();
        assert!(
            (parts[0].mesh[0][0] - 1.23456).abs() < 1e-3,
            "dynamic-deflate timeline payload: {:?}",
            parts[0].mesh[0]
        );

        let half = serde_json::json!({
            "BonePoseTimelineData": TIMELINE_KEYS,
            "RigPoseWeight": 50.0
        });
        let parts = rig.sample(0.0, [0.0; 5], &half, 5, 100, 30.0).unwrap();
        assert!((parts[0].mesh[0][0] - 0.5).abs() < 1e-4);

        let base = serde_json::json!({ "BonePoseTimelineData": TIMELINE_BASE });
        let parts = rig.sample(0.0, [0.0; 5], &base, 0, 100, 30.0).unwrap();
        assert!((parts[0].mesh[0][0] - 1.0).abs() < 1e-4);

        let animated_weight = serde_json::json!({
            "BonePoseTimelineData": TIMELINE_BASE,
            "RigPoseWeight": {
                "AnimationType": 1,
                "Values": [
                    { "Frame": 0, "Value": 0.0 },
                    { "Frame": 10, "Value": 100.0 }
                ]
            }
        });
        let start = rig
            .sample(0.0, [0.0; 5], &animated_weight, 0, 100, 30.0)
            .unwrap();
        let end = rig
            .sample(0.0, [0.0; 5], &animated_weight, 10, 100, 30.0)
            .unwrap();
        assert!(start[0].mesh[0][0].abs() < 1e-4);
        assert!((end[0].mesh[0][0] - 1.0).abs() < 1e-4);

        let tracks = serde_json::json!({
            "BoneTracks": [
                { "BoneName": "root", "IsEnabled": true, "PosX": 2.0 }
            ]
        });
        rig.settings(&tracks).unwrap();
        assert!(rig.dynamic());
        let parts = rig.sample(0.0, [0.0; 5], &tracks, 0, 100, 30.0).unwrap();
        assert!((parts[0].mesh[0][0] - 2.0).abs() < 1e-4);

        let bad = serde_json::json!({ "BonePoseTimelineData": "IPK1:not-valid" });
        rig.settings(&bad).unwrap();
        assert!(!rig.dynamic(), "invalid timeline should be ignored");
    }

    #[test]
    fn sample_auto_blink_and_manual_shape_keys() {
        let pmx = pmx_with_morph("まばたき");
        let path = std::path::Path::new("/tmp/model.pmx");
        let mut rig = Rig::load(&pmx, path, None).unwrap();
        let shape = serde_json::json!({
            "EnableAutoBlink": true,
            "AutoBlinkInterval": 3.5
        });
        rig.settings(&shape).unwrap();
        assert!(rig.dynamic());
        let bind = rig.sample(0.0, [0.0; 5], &shape, 0, 100, 30.0).unwrap();
        assert_eq!(&bind[0].mesh[0][..3], &[0.0, 0.0, 0.0]);

        let mut blinked = false;
        for local in 0..400u64 {
            let parts = rig.sample(0.0, [0.0; 5], &shape, local, 100, 30.0).unwrap();
            if parts[0].mesh[0][1] > 0.01 {
                let again = rig.sample(0.0, [0.0; 5], &shape, local, 100, 30.0).unwrap();
                assert_eq!(parts[0].mesh[0][1], again[0].mesh[0][1]);
                blinked = true;
                break;
            }
        }
        assert!(blinked, "auto blink should fire within 400 frames");

        let manual = serde_json::json!({
            "ShapeKeys": [
                { "KeyName": "まばたき", "IsEnabled": true, "Weight": 50.0 }
            ]
        });
        rig.settings(&manual).unwrap();
        let parts = rig.sample(0.0, [0.0; 5], &manual, 0, 100, 30.0).unwrap();
        assert!((parts[0].mesh[0][1] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn vmd_bezier_interpolation_matches_curve() {
        let bones = vec![TBone {
            name: "root",
            pos: [0.0; 3],
            parent: -1,
            tail: [0.0; 3],
            ik: None,
        }];
        let pmx = pmx_model(&bones, &[], &[]);
        let path = std::path::Path::new("/tmp/model.pmx");
        let mut curve = [0u8; 16];
        curve[0] = 64;
        curve[4] = 0;
        curve[8] = 64;
        curve[12] = 127;
        let vmd = vmd_bone_keys_interp(&[
            ("root", 0, [0.0, 0.0, 0.0], [0u8; 16]),
            ("root", 10, [10.0, 0.0, 0.0], curve),
        ]);
        let rig = Rig::load(&pmx, path, Some(&vmd)).unwrap();
        let bez = rig.pose(2.5, [0.0; 5]).unwrap()[0].mesh[0][0];

        let linear_vmd =
            vmd_bone_keys(&[("root", 0, [0.0, 0.0, 0.0]), ("root", 10, [10.0, 0.0, 0.0])]);
        let linear_rig = Rig::load(&pmx, path, Some(&linear_vmd)).unwrap();
        let linear = linear_rig.pose(2.5, [0.0; 5]).unwrap()[0].mesh[0][0];
        assert!((linear - 2.5).abs() < 1e-4);
        assert!(
            bez > 0.2 && bez < linear * 0.8,
            "ease curve should bend interpolation, got {bez}"
        );
    }

    #[test]
    fn sample_spring_settings_and_animation() {
        let pmx = physics_model(None, 0.0);
        let path = std::path::Path::new("/tmp/model.pmx");
        let rig = Rig::load(&pmx, path, None).unwrap();
        let gravity0 = serde_json::json!({
            "EnableSpringBone": true,
            "SpringGravity": 0.0
        });
        let (_, rot0) = rig
            .bone_transforms_sample(30.0, &gravity0, 30, 100, 30.0)
            .unwrap();
        assert_eq!(rot0[1], identity(), "zero gravity should stay at rest");

        let gravity1 = serde_json::json!({
            "EnableSpringBone": true,
            "SpringGravity": 1.0
        });
        let (_, rot1) = rig
            .bone_transforms_sample(30.0, &gravity1, 30, 100, 30.0)
            .unwrap();
        assert!(rot1[1][0][0] < 0.999);

        let animated = serde_json::json!({
            "EnableSpringBone": true,
            "SpringGravity": {
                "AnimationType": 1,
                "Values": [
                    { "Frame": 0, "Value": 0.0 },
                    { "Frame": 30, "Value": 1.0 }
                ]
            }
        });
        let (_, anim0) = rig
            .bone_transforms_sample(30.0, &animated, 0, 100, 30.0)
            .unwrap();
        assert_eq!(anim0[1], identity());
        let (_, anim30) = rig
            .bone_transforms_sample(30.0, &animated, 30, 100, 30.0)
            .unwrap();
        assert!(anim30[1][0][0] < 0.999);

        let stiffness_anim = serde_json::json!({
            "EnableSpringBone": true,
            "SpringGravity": 1.0,
            "SpringStiffness": {
                "AnimationType": 1,
                "Values": [
                    { "Frame": 0, "Value": 0.0 },
                    { "Frame": 30, "Value": 10.0 }
                ]
            }
        });
        let (_, stiff0) = rig
            .bone_transforms_sample(30.0, &stiffness_anim, 0, 100, 30.0)
            .unwrap();
        let (_, stiff30) = rig
            .bone_transforms_sample(30.0, &stiffness_anim, 30, 100, 30.0)
            .unwrap();
        assert_ne!(stiff0[1], stiff30[1], "animated stiffness must affect sway");

        let wind_a = serde_json::json!({
            "EnableSpringBone": true,
            "SpringGravity": 0.0,
            "SpringWindStrength": 3.0,
            "SpringWindDirection": 0.0
        });
        let wind_b = serde_json::json!({
            "EnableSpringBone": true,
            "SpringGravity": 0.0,
            "SpringWindStrength": 3.0,
            "SpringWindDirection": 180.0
        });
        let (_, wa) = rig
            .bone_transforms_sample(30.0, &wind_a, 30, 100, 30.0)
            .unwrap();
        let (_, wb) = rig
            .bone_transforms_sample(30.0, &wind_b, 30, 100, 30.0)
            .unwrap();
        assert_ne!(wa[1], identity());
        assert_ne!(wb[1], identity());
        assert_ne!(wa[1], wb[1], "wind direction must change sway");
    }

    #[test]
    fn dynamic_bodies_collide_with_each_other() {
        let bones = vec![
            TBone {
                name: "root",
                pos: [0.0; 3],
                parent: -1,
                tail: [0.0; 3],
                ik: None,
            },
            TBone {
                name: "a",
                pos: [0.0, 2.0, 0.0],
                parent: 0,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "b",
                pos: [0.1, 2.0, 0.0],
                parent: 0,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
        ];
        let bodies = vec![
            TBody {
                bone: 1,
                group: 1,
                mask: 0xFFFF,
                shape: 0,
                size: [0.2, 0.0, 0.0],
                pos: [0.5, 2.0, 0.0],
                rot: [0.0; 3],
                lin_damp: 0.5,
                mode: 2,
            },
            TBody {
                bone: 2,
                group: 2,
                mask: 0xFFFF,
                shape: 0,
                size: [0.2, 0.0, 0.0],
                pos: [0.6, 2.0, 0.0],
                rot: [0.0; 3],
                lin_damp: 0.5,
                mode: 2,
            },
        ];
        let pmx = pmx_model(&bones, &bodies, &[]);
        let path = std::path::Path::new("/tmp/model.pmx");
        let rig = Rig::load(&pmx, path, None).unwrap();
        let distance = |enabled: bool| -> f32 {
            let motions = pmx_dynamics::simulate(
                &rig.bones,
                &rig.rigid_bodies,
                &rig.joints,
                enabled,
                30.0,
                |f| rig.animated_pose(f),
            )
            .unwrap();
            let (pos, _) = rig.animated_pose(30.0).unwrap();
            let mut centers = Vec::new();
            for bone in [1usize, 2] {
                let motion = motions.iter().find(|m| m.bone == bone).unwrap();
                centers.push(add3(add3(pos[bone], motion.arm), motion.disp));
            }
            dist3(centers[0], centers[1])
        };
        let collided = distance(true);
        assert!(
            collided >= 0.4 - 0.02,
            "dynamic bodies should stay separated, distance {collided}"
        );
        let free = distance(false);
        assert!(
            free < 0.35,
            "without colliders dynamic bodies overlap, distance {free}"
        );
    }

    #[test]
    fn append_bone_pose_follows_source_rotation_and_translation() {
        let bones = vec![
            TBone {
                name: "root",
                pos: [0.0, 0.0, 0.0],
                parent: -1,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "src",
                pos: [0.0, 1.0, 0.0],
                parent: 0,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "child",
                pos: [0.0, 2.0, 0.0],
                parent: 1,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
        ];
        let pmx = pmx_model_with_append(&bones, &[], &[], &[(2, 1, true, true, 0.5)]);
        let half = std::f32::consts::FRAC_PI_4;
        let vmd = vmd_bone_pose_keys(&[(
            "src",
            0,
            [0.4, 0.0, 0.0],
            [0.0, 0.0, half.sin(), half.cos()],
        )]);
        let path = std::path::Path::new("/tmp/model.pmx");
        let rig = Rig::load(&pmx, path, Some(&vmd)).unwrap();
        let order = rig.bone_order().unwrap();
        let (_, _, local_t, local_q) = rig.animated_pose_with(0.0, &order).unwrap();
        assert!(
            (local_t[2][0] - 0.2).abs() < 1e-4,
            "local_t {:?}",
            local_t[2]
        );
        assert!(
            (local_t[2][1] - 1.0).abs() < 1e-4,
            "local_t {:?}",
            local_t[2]
        );
        let q = local_q[2];
        assert!(
            q[2].abs() > 0.3 && q[3].abs() > 0.9,
            "append rotation should blend source rotation: {q:?}"
        );
    }

    #[test]
    fn capsule_collider_uses_its_axis_and_rotation() {
        let bones = vec![
            TBone {
                name: "root",
                pos: [0.0, 0.0, 0.0],
                parent: -1,
                tail: [0.0, 1.0, 0.0],
                ik: None,
            },
            TBone {
                name: "hair",
                pos: [0.0, 2.0, 0.0],
                parent: 0,
                tail: [1.0, 0.0, 0.0],
                ik: None,
            },
        ];
        let make = |rot: [f32; 3]| {
            let bodies = vec![
                TBody {
                    bone: 0,
                    group: 0,
                    mask: 0xFFFF,
                    shape: 2,
                    size: [0.05, 1.0, 0.0],
                    pos: [0.4, 1.3, 0.0],
                    rot,
                    lin_damp: 0.0,
                    mode: 0,
                },
                TBody {
                    bone: 1,
                    group: 1,
                    mask: 0xFFFF,
                    shape: 0,
                    size: [0.1, 0.0, 0.0],
                    pos: [0.5, 2.0, 0.0],
                    rot: [0.0; 3],
                    lin_damp: 0.5,
                    mode: 2,
                },
            ];
            let joints = vec![TJoint {
                rb_a: 0,
                rb_b: 1,
                rot_min: [-0.8, -0.8, -0.8],
                rot_max: [0.8, 0.8, 0.8],
                spring_rot: [20.0, 20.0, 20.0],
            }];
            pmx_model(&bones, &bodies, &joints)
        };
        let path = std::path::Path::new("/tmp/model.pmx");
        let particle_at = |pmx: &[u8]| {
            let rig = Rig::load(pmx, path, None).unwrap();
            let motions = pmx_dynamics::simulate(
                &rig.bones,
                &rig.rigid_bodies,
                &rig.joints,
                true,
                60.0,
                |f| rig.animated_pose(f),
            )
            .unwrap();
            let motion = motions.iter().find(|m| m.bone == 1).unwrap();
            let (pos, _) = rig.animated_pose(60.0).unwrap();
            add3(add3(pos[1], motion.arm), motion.disp)
        };
        let dist_to_vertical = |p: [f32; 3]| {
            let y = p[1].clamp(0.8, 1.8);
            dist3(p, [0.4, y, 0.0])
        };
        let vertical = particle_at(&make([0.0; 3]));
        assert!(
            dist_to_vertical(vertical) >= 0.15 - 0.01,
            "vertical capsule should keep hair out: {vertical:?} dist {}",
            dist_to_vertical(vertical)
        );
        let rotated = particle_at(&make([std::f32::consts::FRAC_PI_2, 0.0, 0.0]));
        assert!(
            dist_to_vertical(rotated) < 0.12,
            "rotated capsule should not act as the vertical segment: {rotated:?}"
        );
    }

    #[test]
    fn sample_shape_controls_spring_and_colliders_without_settings() {
        let pmx = physics_model(None, 0.0);
        let path = std::path::Path::new("/tmp/model.pmx");
        let rig = Rig::load(&pmx, path, None).unwrap();
        let off = serde_json::json!({
            "EnableSpringBone": false,
            "SpringGravity": 1.0
        });
        let (_, rot) = rig
            .bone_transforms_sample(30.0, &off, 30, 100, 30.0)
            .unwrap();
        assert_eq!(rot[1], identity());
        let on = serde_json::json!({
            "EnableSpringBone": true,
            "SpringGravity": 1.0
        });
        let (_, rot) = rig
            .bone_transforms_sample(30.0, &on, 30, 100, 30.0)
            .unwrap();
        assert!(rot[1][0][0] < 0.999);
    }

    #[test]
    fn legacy_vmd_header_and_wrapped_timeline_base64() {
        let bones = vec![TBone {
            name: "root",
            pos: [0.0; 3],
            parent: -1,
            tail: [0.0; 3],
            ik: None,
        }];
        let pmx = pmx_model(&bones, &[], &[]);
        let path = std::path::Path::new("/tmp/model.pmx");
        let rig = Rig::load(&pmx, path, Some(&vmd_legacy_root())).unwrap();
        assert_eq!(rig.max_frame(), 3.0);
        let parts = rig.pose(3.0, [0.0; 5]).unwrap();
        assert!((parts[0].mesh[0][0] - 1.0).abs() < 1e-4);

        let mut rig = Rig::load(&pmx, path, None).unwrap();
        let encoded = TIMELINE_BASE.strip_prefix("IPK1:").unwrap();
        let wrapped: String = encoded
            .as_bytes()
            .chunks(24)
            .map(|chunk| std::str::from_utf8(chunk).unwrap())
            .collect::<Vec<_>>()
            .join("\n  ");
        let shape = serde_json::json!({ "BonePoseTimelineData": format!("IPK1:{wrapped}") });
        rig.settings(&shape).unwrap();
        let parts = rig.sample(0.0, [0.0; 5], &shape, 0, 100, 30.0).unwrap();
        assert!((parts[0].mesh[0][0] - 1.0).abs() < 1e-4);
    }
}
