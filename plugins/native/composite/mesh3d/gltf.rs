use super::{Mesh, Part, decode, sidecar};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::RgbaImage;
use serde_json::Value;
use std::{cell::RefCell, path::PathBuf, sync::Arc};

const MAX_VERTICES: usize = 1_000_000;
const MAX_PARTS: usize = 256;
const MAX_DEPTH: usize = 64;
const MAX_ELEMENTS: usize = 4_000_000;
const MAX_BUFFERS: usize = 64;
const MAX_BUFFER_BYTES: usize = 256 * 1024 * 1024;
const MAX_NODES: usize = 100_000;
const MAX_IMAGES: usize = 1024;
const MAX_ANIMATIONS: usize = 256;
const MAX_CHANNELS: usize = 4096;
const MAX_ANIMATION_KEYS: usize = 1_000_000;
const MAX_ANIMATION_VALUES: usize = 8_000_000;
const MAX_SKINS: usize = 256;
const MAX_JOINTS: usize = 16_384;
const MAX_TOTAL_JOINTS: usize = 65_536;
const MAX_MORPH_TARGETS: usize = 256;
const MAX_MORPH_VALUES: usize = 8_000_000;

const DEFAULT_MATERIAL: [f32; 4] = [0.0, 0.65, 0.35, 0.0];

pub(super) fn load(
    bytes: &[u8],
    path: &std::path::Path,
    animation: usize,
) -> Result<(Vec<Part>, Option<Animation>), String> {
    let (json, bin) = parse(bytes)?;
    let mut loader = Loader {
        json,
        bin,
        path: path.to_path_buf(),
        buffers: Vec::new(),
        images: RefCell::new(Vec::new()),
        skins: Vec::new(),
    };
    loader.load_buffers()?;
    let image_count = loader
        .json
        .get("images")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if image_count > MAX_IMAGES {
        return Err(format!("gltf: exceeds {MAX_IMAGES} images"));
    }
    *loader.images.borrow_mut() = vec![None; image_count];
    let nodes_len = loader
        .json
        .get("nodes")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if nodes_len > MAX_NODES {
        return Err(format!("gltf: exceeds {MAX_NODES} nodes"));
    }
    let skins = loader.load_skins(nodes_len)?;
    loader.skins = skins;
    let selected = match loader.json.get("animations") {
        None => None,
        Some(Value::Array(arr)) => {
            if arr.len() > MAX_ANIMATIONS {
                return Err(format!("gltf: exceeds {MAX_ANIMATIONS} animations"));
            }
            arr.get(animation)
        }
        Some(_) => return Err("gltf: animations must be an array".into()),
    };
    let graph = loader.node_graph(selected.is_some())?;
    let mut worlds = vec![Mat::ID; graph.local.len()];
    for &i in &graph.order {
        let local = graph.local[i];
        worlds[i] = match graph.parents[i] {
            Some(parent) => worlds[parent].mul(local),
            None => local,
        };
    }
    let bind_skin_mats: Vec<Vec<Mat>> = loader
        .skins
        .iter()
        .map(|skin| {
            skin.joints
                .iter()
                .zip(&skin.inverse_binds)
                .map(|(&joint, &inverse)| worlds[joint].mul(inverse))
                .collect()
        })
        .collect();
    let mut capture = selected.map(|_| Capture { parts: Vec::new() });
    let mut out = Output {
        parts: Vec::new(),
        vertices: 0,
        source_vertices: 0,
        morph_values: 0,
    };
    loader.traverse(&graph, &worlds, &bind_skin_mats, &mut out, &mut capture)?;
    if out.parts.is_empty() {
        return Err("gltf: no triangle geometry".into());
    }
    let animation = match selected {
        Some(anim) => {
            let (tracks, duration) = loader.parse_animation(anim, nodes_len)?;
            let nodes = graph.nodes(&tracks);
            let parts = capture.map(|capture| capture.parts).unwrap_or_default();
            Some(Animation::new(
                nodes,
                graph.order,
                tracks,
                loader.skins.clone(),
                parts,
                duration,
            ))
        }
        None => None,
    };
    Ok((out.parts, animation))
}

fn parse(bytes: &[u8]) -> Result<(Value, Option<Vec<u8>>), String> {
    if !bytes.starts_with(b"glTF") {
        return Ok((parse_json(bytes)?, None));
    }
    if bytes.len() < 12 {
        return Err("gltf: truncated GLB header".into());
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != 2 {
        return Err(format!("gltf: unsupported GLB version {version}"));
    }
    let total = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if total < 12 || total > bytes.len() {
        return Err("gltf: invalid GLB length".into());
    }
    let mut offset = 12;
    let mut json = None;
    let mut bin = None;
    while offset < total {
        if total - offset < 8 {
            return Err("gltf: truncated GLB chunk header".into());
        }
        let len = u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let kind = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]);
        offset += 8;
        let end = offset.checked_add(len).ok_or("gltf: GLB chunk overflow")?;
        if end > total {
            return Err("gltf: GLB chunk exceeds file".into());
        }
        let chunk = &bytes[offset..end];
        match kind {
            0x4E4F534A => {
                if json.is_some() {
                    return Err("gltf: duplicate GLB JSON chunk".into());
                }
                json = Some(parse_json(chunk)?);
            }
            0x004E4942 => {
                if bin.is_some() {
                    return Err("gltf: duplicate GLB BIN chunk".into());
                }
                bin = Some(chunk.to_vec());
            }
            _ => {}
        }
        offset = end;
    }
    let json = json.ok_or("gltf: GLB missing JSON chunk")?;
    Ok((json, bin))
}

fn parse_json(bytes: &[u8]) -> Result<Value, String> {
    let bytes = if bytes.starts_with(&[0xEFu8, 0xBB, 0xBF]) {
        &bytes[3..]
    } else {
        bytes
    };
    let value: Value =
        serde_json::from_slice(bytes).map_err(|err| format!("gltf: invalid JSON: {err}"))?;
    if !value.is_object() {
        return Err("gltf: root must be a JSON object".into());
    }
    if let Some(version) = value
        .get("asset")
        .and_then(|asset| asset.get("version"))
        .and_then(Value::as_str)
    {
        if !version.starts_with('2') {
            return Err(format!("gltf: unsupported glTF version {version:?}"));
        }
    }
    Ok(value)
}

fn as_index(value: &Value, what: &str) -> Result<usize, String> {
    let n = value
        .as_u64()
        .ok_or_else(|| format!("gltf: {what} must be a non-negative integer"))?;
    usize::try_from(n).map_err(|_| format!("gltf: {what} is too large"))
}

fn opt_index(object: &Value, key: &str) -> Result<Option<usize>, String> {
    match object.get(key) {
        Some(value) => Ok(Some(as_index(value, key)?)),
        None => Ok(None),
    }
}

fn number(value: &Value, what: &str) -> Result<f32, String> {
    let n = value
        .as_f64()
        .ok_or_else(|| format!("gltf: {what} must be a number"))?;
    let f = n as f32;
    if !f.is_finite() {
        return Err(format!("gltf: {what} must be finite"));
    }
    Ok(f)
}

fn f32_array<const N: usize>(value: &Value, what: &str) -> Result<[f32; N], String> {
    let arr = value
        .as_array()
        .ok_or_else(|| format!("gltf: {what} must be an array"))?;
    if arr.len() != N {
        return Err(format!("gltf: {what} must have {N} values"));
    }
    let mut out = [0.0f32; N];
    for (i, item) in arr.iter().enumerate() {
        out[i] = number(item, what)?;
    }
    Ok(out)
}

fn obj_at<'a>(root: &'a Value, key: &str, idx: usize, what: &str) -> Result<&'a Value, String> {
    let arr = root
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("gltf: missing {key} array"))?;
    let value = arr
        .get(idx)
        .ok_or_else(|| format!("gltf: {what} index {idx} out of range"))?;
    if !value.is_object() {
        return Err(format!("gltf: {what} {idx} must be an object"));
    }
    Ok(value)
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(hi * 16 + lo);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-12 {
        Some([v[0] / len, v[1] / len, v[2] / len])
    } else {
        None
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[derive(Clone, Copy)]
struct Mat([f32; 16]);

impl Mat {
    const ID: Mat = Mat([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    fn mul(self, other: Mat) -> Mat {
        let mut out = [0.0f32; 16];
        for c in 0..4 {
            for r in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += self.0[k * 4 + r] * other.0[c * 4 + k];
                }
                out[c * 4 + r] = sum;
            }
        }
        Mat(out)
    }

    fn point(self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        [
            m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
            m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
            m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
        ]
    }

    fn normal(self, n: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        let a00 = m[0];
        let a01 = m[4];
        let a02 = m[8];
        let a10 = m[1];
        let a11 = m[5];
        let a12 = m[9];
        let a20 = m[2];
        let a21 = m[6];
        let a22 = m[10];
        let c00 = a11 * a22 - a12 * a21;
        let c01 = a12 * a20 - a10 * a22;
        let c02 = a10 * a21 - a11 * a20;
        let c10 = a02 * a21 - a01 * a22;
        let c11 = a00 * a22 - a02 * a20;
        let c12 = a01 * a20 - a00 * a21;
        let c20 = a01 * a12 - a02 * a11;
        let c21 = a02 * a10 - a00 * a12;
        let c22 = a00 * a11 - a01 * a10;
        let det = a00 * c00 + a01 * c01 + a02 * c02;
        if det.abs() > 1e-20 {
            let inv = 1.0 / det;
            [
                (c00 * n[0] + c01 * n[1] + c02 * n[2]) * inv,
                (c10 * n[0] + c11 * n[1] + c12 * n[2]) * inv,
                (c20 * n[0] + c21 * n[1] + c22 * n[2]) * inv,
            ]
        } else {
            [
                a00 * n[0] + a01 * n[1] + a02 * n[2],
                a10 * n[0] + a11 * n[1] + a12 * n[2],
                a20 * n[0] + a21 * n[1] + a22 * n[2],
            ]
        }
    }
}

fn norm_quat(q: [f32; 4]) -> [f32; 4] {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 1e-12 {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn normalize_slice(q: &mut [f32]) {
    if q.len() != 4 {
        return;
    }
    let normalized = norm_quat([q[0], q[1], q[2], q[3]]);
    q.copy_from_slice(&normalized);
}

fn slerp(q0: [f32; 4], q1: [f32; 4], t: f32, out: &mut [f32]) {
    let a = norm_quat(q0);
    let mut b = norm_quat(q1);
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        b = [-b[0], -b[1], -b[2], -b[3]];
        dot = -dot;
    }
    let (s0, s1) = if dot > 0.9995 {
        (1.0 - t, t)
    } else {
        let theta = dot.clamp(-1.0, 1.0).acos();
        let sin = theta.sin();
        (((1.0 - t) * theta).sin() / sin, (t * theta).sin() / sin)
    };
    let q = norm_quat([
        s0 * a[0] + s1 * b[0],
        s0 * a[1] + s1 * b[1],
        s0 * a[2] + s1 * b[2],
        s0 * a[3] + s1 * b[3],
    ]);
    out.copy_from_slice(&q);
}

#[derive(Clone, Copy)]
struct Trs {
    t: [f32; 3],
    r: [f32; 4],
    s: [f32; 3],
}

impl Trs {
    const ID: Trs = Trs {
        t: [0.0; 3],
        r: [0.0, 0.0, 0.0, 1.0],
        s: [1.0; 3],
    };

    fn matrix(self) -> Mat {
        let [x, y, z, w] = norm_quat(self.r);
        let s = self.s;
        let t = self.t;
        let xx = x * x;
        let yy = y * y;
        let zz = z * z;
        let xy = x * y;
        let xz = x * z;
        let yz = y * z;
        let xw = x * w;
        let yw = y * w;
        let zw = z * w;
        Mat([
            (1.0 - 2.0 * (yy + zz)) * s[0],
            (2.0 * (xy + zw)) * s[0],
            (2.0 * (xz - yw)) * s[0],
            0.0,
            (2.0 * (xy - zw)) * s[1],
            (1.0 - 2.0 * (xx + zz)) * s[1],
            (2.0 * (yz + xw)) * s[1],
            0.0,
            (2.0 * (xz + yw)) * s[2],
            (2.0 * (yz - xw)) * s[2],
            (1.0 - 2.0 * (xx + yy)) * s[2],
            0.0,
            t[0],
            t[1],
            t[2],
            1.0,
        ])
    }
}

fn decompose(m: Mat) -> Trs {
    let m = m.0;
    let t = [m[12], m[13], m[14]];
    let c0 = [m[0], m[1], m[2]];
    let c1 = [m[4], m[5], m[6]];
    let c2 = [m[8], m[9], m[10]];
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let mut sx = len(c0);
    let sy = len(c1);
    let sz = len(c2);
    let det = c0[0] * (c1[1] * c2[2] - c1[2] * c2[1]) - c0[1] * (c1[0] * c2[2] - c1[2] * c2[0])
        + c0[2] * (c1[0] * c2[1] - c1[1] * c2[0]);
    if det < 0.0 {
        sx = -sx;
    }
    let inv = |v: f32| if v.abs() > 1e-12 { 1.0 / v } else { 0.0 };
    let (isx, isy, isz) = (inv(sx), inv(sy), inv(sz));
    let r00 = c0[0] * isx;
    let r10 = c0[1] * isx;
    let r20 = c0[2] * isx;
    let r01 = c1[0] * isy;
    let r11 = c1[1] * isy;
    let r21 = c1[2] * isy;
    let r02 = c2[0] * isz;
    let r12 = c2[1] * isz;
    let r22 = c2[2] * isz;
    let trace = r00 + r11 + r22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(r21 - r12) / s, (r02 - r20) / s, (r10 - r01) / s, 0.25 * s]
    } else if r00 > r11 && r00 > r22 {
        let s = (1.0 + r00 - r11 - r22).sqrt() * 2.0;
        [0.25 * s, (r01 + r10) / s, (r02 + r20) / s, (r21 - r12) / s]
    } else if r11 > r22 {
        let s = (1.0 + r11 - r00 - r22).sqrt() * 2.0;
        [(r01 + r10) / s, 0.25 * s, (r12 + r21) / s, (r02 - r20) / s]
    } else {
        let s = (1.0 + r22 - r00 - r11).sqrt() * 2.0;
        [(r02 + r20) / s, (r12 + r21) / s, 0.25 * s, (r10 - r01) / s]
    };
    Trs {
        t,
        r: norm_quat(q),
        s: [sx, sy, sz],
    }
}

fn node_local(node: &Value, need_trs: bool) -> Result<(Mat, Trs), String> {
    if let Some(matrix) = node.get("matrix") {
        let arr = matrix
            .as_array()
            .ok_or("gltf: node matrix must be an array")?;
        if arr.len() != 16 {
            return Err("gltf: node matrix must have 16 values".into());
        }
        let mut out = [0.0f32; 16];
        for (i, value) in arr.iter().enumerate() {
            out[i] = number(value, "node matrix")?;
        }
        let m = Mat(out);
        return Ok((m, if need_trs { decompose(m) } else { Trs::ID }));
    }
    let t = match node.get("translation") {
        Some(v) => f32_array::<3>(v, "node translation")?,
        None => [0.0; 3],
    };
    let r = match node.get("rotation") {
        Some(v) => norm_quat(f32_array::<4>(v, "node rotation")?),
        None => [0.0, 0.0, 0.0, 1.0],
    };
    let s = match node.get("scale") {
        Some(v) => f32_array::<3>(v, "node scale")?,
        None => [1.0; 3],
    };
    let trs = Trs { t, r, s };
    Ok((trs.matrix(), if need_trs { trs } else { Trs::ID }))
}

#[derive(Clone, Copy)]
struct Acc {
    count: usize,
    comps: usize,
    comp: u32,
    normalized: bool,
    bytes: usize,
    stride: usize,
    offset: usize,
    buffer: usize,
}

struct Material {
    metallic: f32,
    roughness: f32,
    factor: [f32; 4],
    texture: Option<usize>,
}

struct Output {
    parts: Vec<Part>,
    vertices: usize,
    source_vertices: usize,
    morph_values: usize,
}

struct Skin {
    joints: Vec<usize>,
    inverse_binds: Vec<Mat>,
}

struct MorphTarget {
    positions: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
}

struct AnimPart {
    name: String,
    node: usize,
    positions: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
    colors: Option<Vec<[f32; 4]>>,
    base_color: [f32; 4],
    uvs: Option<Vec<[f32; 2]>>,
    indices: Vec<u32>,
    joints: Option<Vec<[u32; 4]>>,
    weights: Option<Vec<[f32; 4]>>,
    skin: Option<usize>,
    morphs: Vec<MorphTarget>,
    base_weights: Vec<f32>,
    material: [f32; 4],
    texture: Option<Arc<RgbaImage>>,
}

struct Capture {
    parts: Vec<AnimPart>,
}

struct NodeGraph {
    parents: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
    local: Vec<Mat>,
    trs: Vec<Trs>,
    order: Vec<usize>,
    roots: Vec<usize>,
}

impl NodeGraph {
    fn nodes(&self, tracks: &[Vec<Track>]) -> Vec<AnimNode> {
        self.parents
            .iter()
            .enumerate()
            .map(|(i, &parent)| AnimNode {
                parent,
                local: self.local[i],
                trs: self.trs.get(i).copied().unwrap_or(Trs::ID),
                has_trs_tracks: tracks.get(i).is_some_and(|node_tracks| {
                    node_tracks
                        .iter()
                        .any(|track| !matches!(track.path, TrackPath::Weights))
                }),
            })
            .collect()
    }
}

struct AnimNode {
    parent: Option<usize>,
    local: Mat,
    trs: Trs,
    has_trs_tracks: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrackPath {
    Translation,
    Rotation,
    Scale,
    Weights,
}

#[derive(Clone, Copy)]
enum Interp {
    Linear,
    Step,
    Cubic,
}

struct Sampler {
    times: Vec<f32>,
    outputs: Vec<f32>,
    interp: Interp,
    raw_comps: usize,
}

impl Sampler {
    fn key_offset(&self, key: usize, comps: usize, slot: usize) -> usize {
        if matches!(self.interp, Interp::Cubic) {
            (key * 3 + slot) * comps
        } else {
            key * comps
        }
    }

    fn sample(&self, time: f32, comps: usize, quat: bool, out: &mut [f32]) -> Result<(), String> {
        if out.len() != comps || self.times.is_empty() {
            return Err("gltf: invalid animation sampler".into());
        }
        let keys = self.times.len();
        let mult = if matches!(self.interp, Interp::Cubic) {
            3
        } else {
            1
        };
        if self.outputs.len() != keys * comps * mult {
            return Err("gltf: invalid animation sampler".into());
        }
        let value_offset = |key: usize| self.key_offset(key, comps, 1);
        if time <= self.times[0] || keys == 1 {
            let start = value_offset(0);
            out.copy_from_slice(&self.outputs[start..start + comps]);
            if quat {
                normalize_slice(out);
            }
            return Ok(());
        }
        if time >= self.times[keys - 1] {
            let start = value_offset(keys - 1);
            out.copy_from_slice(&self.outputs[start..start + comps]);
            if quat {
                normalize_slice(out);
            }
            return Ok(());
        }
        let idx = self.times.partition_point(|&t| t <= time);
        let k0 = idx - 1;
        let k1 = idx;
        let t0 = self.times[k0];
        let t1 = self.times[k1];
        match self.interp {
            Interp::Step => {
                let start = value_offset(k0);
                out.copy_from_slice(&self.outputs[start..start + comps]);
                if quat {
                    normalize_slice(out);
                }
            }
            Interp::Linear => {
                let u = if t1 > t0 {
                    (time - t0) / (t1 - t0)
                } else {
                    0.0
                };
                if quat {
                    let mut q0 = [0.0f32; 4];
                    let mut q1 = [0.0f32; 4];
                    let start0 = value_offset(k0);
                    let start1 = value_offset(k1);
                    q0.copy_from_slice(&self.outputs[start0..start0 + 4]);
                    q1.copy_from_slice(&self.outputs[start1..start1 + 4]);
                    slerp(q0, q1, u, out);
                } else {
                    let start0 = value_offset(k0);
                    let start1 = value_offset(k1);
                    for c in 0..comps {
                        out[c] =
                            self.outputs[start0 + c] * (1.0 - u) + self.outputs[start1 + c] * u;
                    }
                }
            }
            Interp::Cubic => {
                let dt = t1 - t0;
                if dt <= 0.0 {
                    let start = value_offset(k0);
                    out.copy_from_slice(&self.outputs[start..start + comps]);
                    if quat {
                        normalize_slice(out);
                    }
                } else {
                    let u = ((time - t0) / dt).clamp(0.0, 1.0);
                    let u2 = u * u;
                    let u3 = u2 * u;
                    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
                    let h10 = u3 - 2.0 * u2 + u;
                    let h01 = -2.0 * u3 + 3.0 * u2;
                    let h11 = u3 - u2;
                    let v0 = self.key_offset(k0, comps, 1);
                    let b0 = self.key_offset(k0, comps, 2);
                    let a1 = self.key_offset(k1, comps, 0);
                    let v1 = self.key_offset(k1, comps, 1);
                    for c in 0..comps {
                        out[c] = h00 * self.outputs[v0 + c]
                            + h10 * dt * self.outputs[b0 + c]
                            + h01 * self.outputs[v1 + c]
                            + h11 * dt * self.outputs[a1 + c];
                    }
                    if quat {
                        normalize_slice(out);
                    }
                }
            }
        }
        if !out.iter().all(|v| v.is_finite()) {
            return Err("gltf: non-finite animation value".into());
        }
        Ok(())
    }
}

struct Track {
    path: TrackPath,
    comps: usize,
    sampler: Arc<Sampler>,
}

impl Track {
    fn sample_into(&self, time: f32, out: &mut [f32]) -> Result<(), String> {
        self.sampler.sample(
            time,
            self.comps,
            matches!(self.path, TrackPath::Rotation),
            out,
        )
    }
}

pub(super) struct Animation {
    nodes: Vec<AnimNode>,
    order: Vec<usize>,
    tracks: Vec<Vec<Track>>,
    skins: Vec<Arc<Skin>>,
    parts: Vec<AnimPart>,
    duration: f32,
    bytes: usize,
}

impl Animation {
    fn new(
        nodes: Vec<AnimNode>,
        order: Vec<usize>,
        tracks: Vec<Vec<Track>>,
        skins: Vec<Arc<Skin>>,
        parts: Vec<AnimPart>,
        duration: f32,
    ) -> Self {
        let mut animation = Self {
            nodes,
            order,
            tracks,
            skins,
            parts,
            duration,
            bytes: 0,
        };
        animation.bytes = animation.estimate_bytes();
        animation
    }

    pub(super) fn pose(&self, seconds: f32, looped: bool) -> Result<Vec<Part>, String> {
        if !seconds.is_finite() {
            return Err("gltf: invalid animation time".into());
        }
        let time = if self.duration > 0.0 {
            if looped {
                seconds.rem_euclid(self.duration)
            } else {
                seconds.clamp(0.0, self.duration)
            }
        } else {
            0.0
        };
        let mut worlds = vec![Mat::ID; self.nodes.len()];
        for &i in &self.order {
            let node = &self.nodes[i];
            let mut local = node.local;
            if node.has_trs_tracks {
                let mut trs = node.trs;
                for track in &self.tracks[i] {
                    match track.path {
                        TrackPath::Translation => {
                            let mut v = [0.0f32; 3];
                            track.sample_into(time, &mut v)?;
                            trs.t = v;
                        }
                        TrackPath::Rotation => {
                            let mut v = [0.0f32; 4];
                            track.sample_into(time, &mut v)?;
                            trs.r = norm_quat(v);
                        }
                        TrackPath::Scale => {
                            let mut v = [0.0f32; 3];
                            track.sample_into(time, &mut v)?;
                            trs.s = v;
                        }
                        TrackPath::Weights => {}
                    }
                }
                local = trs.matrix();
            }
            worlds[i] = match node.parent {
                Some(parent) => worlds[parent].mul(local),
                None => local,
            };
        }
        let skin_mats: Vec<Vec<Mat>> = self
            .skins
            .iter()
            .map(|skin| {
                skin.joints
                    .iter()
                    .zip(&skin.inverse_binds)
                    .map(|(&joint, &inverse)| worlds[joint].mul(inverse))
                    .collect()
            })
            .collect();
        let mut parts = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let mut weights = part.base_weights.clone();
            if !part.morphs.is_empty() {
                for track in &self.tracks[part.node] {
                    if matches!(track.path, TrackPath::Weights) {
                        track.sample_into(time, &mut weights)?;
                    }
                }
            }
            let vertex_count = part.positions.len();
            let mut posed = part.positions.clone();
            let mut normals = part.normals.as_ref().map(|ns| ns.clone());
            for v in 0..vertex_count {
                let mut p = part.positions[v];
                let mut n = normals.as_ref().map(|ns| ns[v]);
                if !part.morphs.is_empty() {
                    for (target, &w) in part.morphs.iter().zip(&weights) {
                        if w == 0.0 {
                            continue;
                        }
                        let d = target.positions[v];
                        p = [p[0] + w * d[0], p[1] + w * d[1], p[2] + w * d[2]];
                        if let (Some(value), Some(deltas)) = (&mut n, &target.normals) {
                            let d = deltas[v];
                            *value = [
                                value[0] + w * d[0],
                                value[1] + w * d[1],
                                value[2] + w * d[2],
                            ];
                        }
                    }
                }
                if let Some(skin_idx) = part.skin {
                    let joints = part.joints.as_ref().ok_or("gltf: missing joints")?[v];
                    let skin_weights = part.weights.as_ref().ok_or("gltf: missing weights")?[v];
                    let matrix = blend_matrix(&skin_mats[skin_idx], &joints, &skin_weights);
                    posed[v] = matrix.point(p);
                    if let Some(ns) = &mut normals {
                        ns[v] = matrix.normal(n.unwrap());
                    }
                } else {
                    let world = worlds[part.node];
                    posed[v] = world.point(p);
                    if let Some(ns) = &mut normals {
                        ns[v] = world.normal(n.unwrap());
                    }
                }
            }
            let mut mesh: Mesh = Vec::with_capacity(part.indices.len());
            let mut uv = if part.texture.is_some() || part.uvs.is_some() {
                Vec::with_capacity(part.indices.len())
            } else {
                Vec::new()
            };
            for tri in part.indices.chunks_exact(3) {
                let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                let (p0, p1, p2) = (posed[a], posed[b], posed[c]);
                let face = unit(cross(sub(p1, p0), sub(p2, p0))).unwrap_or([0.0, 1.0, 0.0]);
                for &idx in tri {
                    let i = idx as usize;
                    let p = posed[i];
                    let normal = match &normals {
                        Some(ns) => unit(ns[i]).unwrap_or(face),
                        None => face,
                    };
                    let color = part
                        .colors
                        .as_ref()
                        .map_or(part.base_color, |colors| colors[i]);
                    mesh.push([
                        p[0], p[1], p[2], normal[0], normal[1], normal[2], color[0], color[1],
                        color[2], color[3],
                    ]);
                    if part.texture.is_some() || part.uvs.is_some() {
                        let uv_value = part.uvs.as_ref().map_or([0.0, 0.0], |uvs| uvs[i]);
                        uv.push(uv_value);
                    }
                }
            }
            parts.push(Part {
                name: part.name.clone(),
                mesh,
                uv,
                texture: part.texture.clone(),
                material: part.material,
            });
        }
        Ok(parts)
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    fn estimate_bytes(&self) -> usize {
        let mut total = std::mem::size_of::<Self>();
        total += self.nodes.len() * std::mem::size_of::<AnimNode>();
        total += self.order.len() * std::mem::size_of::<usize>();
        total += self.tracks.len() * std::mem::size_of::<Vec<Track>>();
        total += self.skins.len() * std::mem::size_of::<Arc<Skin>>();
        for tracks in &self.tracks {
            total += tracks.capacity() * std::mem::size_of::<Track>();
            for track in tracks {
                total += track.sampler.times.capacity() * 4;
                total += track.sampler.outputs.capacity() * 4;
            }
        }
        for skin in &self.skins {
            total += std::mem::size_of::<Skin>();
            total += skin.joints.capacity() * std::mem::size_of::<usize>();
            total += skin.inverse_binds.capacity() * std::mem::size_of::<Mat>();
        }
        for part in &self.parts {
            total += std::mem::size_of::<AnimPart>();
            total += part.positions.capacity() * 12;
            if let Some(normals) = &part.normals {
                total += normals.capacity() * 12;
            }
            if let Some(colors) = &part.colors {
                total += colors.capacity() * 16;
            }
            if let Some(uvs) = &part.uvs {
                total += uvs.capacity() * 8;
            }
            total += part.indices.capacity() * 4;
            if let Some(joints) = &part.joints {
                total += joints.capacity() * 16;
            }
            if let Some(weights) = &part.weights {
                total += weights.capacity() * 16;
            }
            total += part.base_weights.capacity() * 4;
            for target in &part.morphs {
                total += target.positions.capacity() * 12;
                if let Some(normals) = &target.normals {
                    total += normals.capacity() * 12;
                }
            }
        }
        total
    }
}

fn blend_matrix(mats: &[Mat], joints: &[u32; 4], weights: &[f32; 4]) -> Mat {
    let mut out = [0.0f32; 16];
    let mut any = false;
    for k in 0..4 {
        let w = weights[k];
        if w == 0.0 {
            continue;
        }
        let Some(matrix) = mats.get(joints[k] as usize) else {
            continue;
        };
        any = true;
        for i in 0..16 {
            out[i] += matrix.0[i] * w;
        }
    }
    if any { Mat(out) } else { Mat::ID }
}

fn parse_weights(
    value: Option<&Value>,
    target_count: usize,
    what: &str,
) -> Result<Option<Vec<f32>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let arr = value
        .as_array()
        .ok_or_else(|| format!("gltf: {what} must be an array"))?;
    if arr.len() != target_count {
        return Err(format!("gltf: {what} count does not match morph targets"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(number(item, what)?);
    }
    Ok(Some(out))
}

struct Loader {
    json: Value,
    bin: Option<Vec<u8>>,
    path: PathBuf,
    buffers: Vec<Vec<u8>>,
    images: RefCell<Vec<Option<Arc<RgbaImage>>>>,
    skins: Vec<Arc<Skin>>,
}

impl Loader {
    fn load_buffers(&mut self) -> Result<(), String> {
        let specs: Vec<(Option<String>, Option<usize>)> = match self.json.get("buffers") {
            Some(Value::Array(arr)) => {
                if arr.len() > MAX_BUFFERS {
                    return Err(format!("gltf: exceeds {MAX_BUFFERS} buffers"));
                }
                let mut specs = Vec::with_capacity(arr.len());
                for buffer in arr {
                    if !buffer.is_object() {
                        return Err("gltf: buffer must be an object".into());
                    }
                    let uri = match buffer.get("uri") {
                        Some(value) => Some(
                            value
                                .as_str()
                                .ok_or("gltf: buffer uri must be a string")?
                                .to_owned(),
                        ),
                        None => None,
                    };
                    let byte_length = opt_index(buffer, "byteLength")?;
                    if byte_length.is_some_and(|len| len > MAX_BUFFER_BYTES) {
                        return Err(format!("gltf: buffer exceeds {MAX_BUFFER_BYTES} bytes"));
                    }
                    specs.push((uri, byte_length));
                }
                specs
            }
            None => Vec::new(),
            Some(_) => return Err("gltf: buffers must be an array".into()),
        };
        let mut loaded = Vec::with_capacity(specs.len());
        for (i, (uri, byte_length)) in specs.into_iter().enumerate() {
            let data = match uri {
                Some(uri) => self.resolve_uri(&uri)?,
                None if i == 0 => self
                    .bin
                    .take()
                    .ok_or("gltf: buffer 0 missing uri and GLB BIN chunk")?,
                None => return Err(format!("gltf: buffer {i} missing uri")),
            };
            if data.len() > MAX_BUFFER_BYTES {
                return Err(format!("gltf: buffer exceeds {MAX_BUFFER_BYTES} bytes"));
            }
            if let Some(required) = byte_length {
                if data.len() < required {
                    return Err(format!(
                        "gltf: buffer {i} is {} bytes, expected {required}",
                        data.len()
                    ));
                }
            }
            loaded.push(data);
        }
        self.bin = None;
        self.buffers = loaded;
        Ok(())
    }

    fn resolve_uri(&self, uri: &str) -> Result<Vec<u8>, String> {
        if let Some(rest) = uri.strip_prefix("data:") {
            let (meta, data) = rest.split_once(',').ok_or("gltf: malformed data URI")?;
            if meta
                .split(';')
                .any(|part| part.eq_ignore_ascii_case("base64"))
            {
                STANDARD
                    .decode(data.trim())
                    .map_err(|err| format!("gltf: invalid base64 data URI: {err}"))
            } else {
                Ok(percent_decode(data))
            }
        } else {
            let decoded = percent_decode(uri);
            let relative = std::str::from_utf8(&decoded)
                .map_err(|_| "gltf: URI is not valid UTF-8".to_string())?;
            sidecar(&self.path, relative)
        }
    }

    fn buffer_view_bytes(&self, idx: usize) -> Result<&[u8], String> {
        let view = obj_at(&self.json, "bufferViews", idx, "bufferView")?;
        let buffer_idx = as_index(
            view.get("buffer")
                .ok_or("gltf: bufferView missing buffer")?,
            "bufferView buffer",
        )?;
        let buffer = self
            .buffers
            .get(buffer_idx)
            .ok_or_else(|| format!("gltf: buffer {buffer_idx} out of range"))?;
        let offset = opt_index(view, "byteOffset")?.unwrap_or(0);
        let len = as_index(
            view.get("byteLength")
                .ok_or("gltf: bufferView missing byteLength")?,
            "bufferView byteLength",
        )?;
        let end = offset.checked_add(len).ok_or("gltf: bufferView overflow")?;
        if end > buffer.len() {
            return Err("gltf: bufferView exceeds buffer".into());
        }
        Ok(&buffer[offset..end])
    }

    fn accessor(&self, idx: usize, types: &[&str]) -> Result<Acc, String> {
        let object = obj_at(&self.json, "accessors", idx, "accessor")?;
        if object.get("sparse").is_some_and(|v| !v.is_null()) {
            return Err("gltf: sparse accessors are unsupported".into());
        }
        let type_name = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or("gltf: accessor missing type")?;
        if !types.contains(&type_name) {
            return Err(format!(
                "gltf: accessor {idx} has unexpected type {type_name:?}"
            ));
        }
        let comps = match type_name {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            _ => return Err(format!("gltf: unsupported accessor type {type_name:?}")),
        };
        let comp = object
            .get("componentType")
            .and_then(Value::as_u64)
            .ok_or("gltf: accessor missing componentType")? as u32;
        let bytes = match comp {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(format!("gltf: unsupported componentType {comp}")),
        };
        let normalized = object
            .get("normalized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let count = as_index(
            object.get("count").ok_or("gltf: accessor missing count")?,
            "accessor count",
        )?;
        if count > MAX_ELEMENTS {
            return Err(format!("gltf: accessor exceeds {MAX_ELEMENTS} elements"));
        }
        let elem = comps * bytes;
        let Some(view_value) = object.get("bufferView") else {
            return Ok(Acc {
                count,
                comps,
                comp,
                normalized,
                bytes,
                stride: elem,
                offset: 0,
                buffer: usize::MAX,
            });
        };
        let view_idx = as_index(view_value, "accessor bufferView")?;
        let view = obj_at(&self.json, "bufferViews", view_idx, "bufferView")?;
        let buffer_idx = as_index(
            view.get("buffer")
                .ok_or("gltf: bufferView missing buffer")?,
            "bufferView buffer",
        )?;
        let buffer = self
            .buffers
            .get(buffer_idx)
            .ok_or_else(|| format!("gltf: buffer {buffer_idx} out of range"))?;
        let view_off = opt_index(view, "byteOffset")?.unwrap_or(0);
        let view_len = as_index(
            view.get("byteLength")
                .ok_or("gltf: bufferView missing byteLength")?,
            "bufferView byteLength",
        )?;
        let view_end = view_off
            .checked_add(view_len)
            .ok_or("gltf: bufferView overflow")?;
        if view_end > buffer.len() {
            return Err("gltf: bufferView exceeds buffer".into());
        }
        let stride = if types == &["SCALAR"][..] {
            elem
        } else {
            match view.get("byteStride") {
                Some(value) => {
                    let stride = as_index(value, "bufferView byteStride")?;
                    if stride < elem {
                        return Err("gltf: byteStride is smaller than element size".into());
                    }
                    stride
                }
                None => elem,
            }
        };
        let acc_off = opt_index(object, "byteOffset")?.unwrap_or(0);
        if acc_off > view_len {
            return Err("gltf: accessor byteOffset out of range".into());
        }
        if count > 0 {
            let need = (count - 1)
                .checked_mul(stride)
                .and_then(|v| v.checked_add(elem))
                .ok_or("gltf: accessor byte range overflow")?;
            if need > view_len - acc_off {
                return Err("gltf: accessor exceeds bufferView".into());
            }
        }
        let offset = view_off
            .checked_add(acc_off)
            .ok_or("gltf: accessor byte range overflow")?;
        Ok(Acc {
            count,
            comps,
            comp,
            normalized,
            bytes,
            stride,
            offset,
            buffer: buffer_idx,
        })
    }

    fn component(&self, acc: &Acc, base: usize, c: usize) -> f32 {
        let data = &self.buffers[acc.buffer];
        let p = base + c * acc.bytes;
        let value = match acc.comp {
            5120 => {
                let v = data[p] as i8 as f32;
                if acc.normalized {
                    (v / 127.0).max(-1.0)
                } else {
                    v
                }
            }
            5121 => {
                let v = data[p] as f32;
                if acc.normalized { v / 255.0 } else { v }
            }
            5122 => {
                let v = i16::from_le_bytes([data[p], data[p + 1]]) as f32;
                if acc.normalized {
                    (v / 32767.0).max(-1.0)
                } else {
                    v
                }
            }
            5123 => {
                let v = u16::from_le_bytes([data[p], data[p + 1]]) as f32;
                if acc.normalized { v / 65535.0 } else { v }
            }
            5125 => {
                let v = u32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as f32;
                if acc.normalized { v / 4294967295.0 } else { v }
            }
            _ => f32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]),
        };
        value
    }

    fn acc_f32(&self, acc: &Acc, i: usize) -> Result<[f32; 4], String> {
        let mut out = [0.0f32; 4];
        if acc.buffer == usize::MAX {
            return Ok(out);
        }
        let base = acc.offset + i * acc.stride;
        for c in 0..acc.comps {
            let v = self.component(acc, base, c);
            if !v.is_finite() {
                return Err("gltf: non-finite accessor value".into());
            }
            out[c] = v;
        }
        Ok(out)
    }

    fn acc_index(&self, acc: &Acc, i: usize) -> Result<usize, String> {
        if acc.buffer == usize::MAX {
            return Ok(0);
        }
        let data = &self.buffers[acc.buffer];
        let p = acc.offset + i * acc.stride;
        let value = match acc.comp {
            5121 => data[p] as u32,
            5123 => u16::from_le_bytes([data[p], data[p + 1]]) as u32,
            5125 => u32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]),
            _ => return Err("gltf: indices must be unsigned integers".into()),
        };
        usize::try_from(value).map_err(|_| "gltf: index is too large".to_string())
    }

    fn acc_joints(&self, acc: &Acc, i: usize) -> Result<[u32; 4], String> {
        if acc.buffer == usize::MAX {
            return Ok([0; 4]);
        }
        let data = &self.buffers[acc.buffer];
        let base = acc.offset + i * acc.stride;
        let mut out = [0u32; 4];
        for c in 0..4 {
            let p = base + c * acc.bytes;
            out[c] = match acc.comp {
                5121 => data[p] as u32,
                5123 => u16::from_le_bytes([data[p], data[p + 1]]) as u32,
                _ => return Err("gltf: JOINTS_0 must be unsigned integers".into()),
            };
        }
        Ok(out)
    }

    fn acc_mat4(&self, acc: &Acc, i: usize) -> Result<Mat, String> {
        if acc.buffer == usize::MAX {
            return Ok(Mat([0.0; 16]));
        }
        let data = &self.buffers[acc.buffer];
        let base = acc.offset + i * acc.stride;
        let mut out = [0.0f32; 16];
        for c in 0..16 {
            let p = base + c * acc.bytes;
            let value = f32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]);
            if !value.is_finite() {
                return Err("gltf: non-finite accessor value".into());
            }
            out[c] = value;
        }
        Ok(Mat(out))
    }

    fn read_vec3s(&self, acc: &Acc) -> Result<Vec<[f32; 3]>, String> {
        let mut out = Vec::with_capacity(acc.count);
        for i in 0..acc.count {
            let v = self.acc_f32(acc, i)?;
            out.push([v[0], v[1], v[2]]);
        }
        Ok(out)
    }

    fn read_vec2s(&self, acc: &Acc) -> Result<Vec<[f32; 2]>, String> {
        let mut out = Vec::with_capacity(acc.count);
        for i in 0..acc.count {
            let v = self.acc_f32(acc, i)?;
            out.push([v[0], v[1]]);
        }
        Ok(out)
    }

    fn material(&self, primitive: &Value) -> Result<Material, String> {
        let Some(material_value) = primitive.get("material") else {
            return Ok(Material {
                metallic: DEFAULT_MATERIAL[0],
                roughness: DEFAULT_MATERIAL[1],
                factor: [1.0; 4],
                texture: None,
            });
        };
        let mat_idx = as_index(material_value, "material index")?;
        let material = obj_at(&self.json, "materials", mat_idx, "material")?;
        let mut out = Material {
            metallic: 1.0,
            roughness: 1.0,
            factor: [1.0; 4],
            texture: None,
        };
        if let Some(pbr) = material.get("pbrMetallicRoughness") {
            if !pbr.is_object() {
                return Err("gltf: pbrMetallicRoughness must be an object".into());
            }
            if let Some(factor) = pbr.get("baseColorFactor") {
                out.factor = f32_array::<4>(factor, "baseColorFactor")?;
            }
            if let Some(value) = pbr.get("metallicFactor") {
                out.metallic = number(value, "metallicFactor")?;
            }
            if let Some(value) = pbr.get("roughnessFactor") {
                out.roughness = number(value, "roughnessFactor")?;
            }
            if let Some(texture) = pbr.get("baseColorTexture") {
                if !texture.is_object() {
                    return Err("gltf: baseColorTexture must be an object".into());
                }
                let tex_idx = as_index(
                    texture
                        .get("index")
                        .ok_or("gltf: baseColorTexture missing index")?,
                    "baseColorTexture index",
                )?;
                let tex = obj_at(&self.json, "textures", tex_idx, "texture")?;
                let source = as_index(
                    tex.get("source").ok_or("gltf: texture missing source")?,
                    "texture source",
                )?;
                out.texture = Some(source);
            }
        }
        out.metallic = out.metallic.clamp(0.0, 1.0);
        out.roughness = out.roughness.clamp(0.0, 1.0);
        for c in &mut out.factor {
            *c = c.clamp(0.0, 1.0);
        }
        Ok(out)
    }

    fn texture(&self, image_idx: usize) -> Result<Arc<RgbaImage>, String> {
        let cached = {
            let cache = self.images.borrow();
            cache.get(image_idx).and_then(|slot| slot.clone())
        };
        if let Some(image) = cached {
            return Ok(image);
        }
        let image_obj = obj_at(&self.json, "images", image_idx, "image")?;
        let bytes = if let Some(uri) = image_obj.get("uri") {
            let uri = uri.as_str().ok_or("gltf: image uri must be a string")?;
            self.resolve_uri(uri)?
        } else if let Some(view) = image_obj.get("bufferView") {
            let view_idx = as_index(view, "image bufferView")?;
            self.buffer_view_bytes(view_idx)?.to_vec()
        } else {
            return Err("gltf: image missing uri and bufferView".into());
        };
        let image = decode(&bytes)?;
        let mut cache = self.images.borrow_mut();
        if cache
            .iter()
            .flatten()
            .map(|image| image.len())
            .sum::<usize>()
            + image.len()
            > 128 << 20
        {
            return Err("glTF texture memory limit exceeded".into());
        }
        if let Some(slot) = cache.get_mut(image_idx) {
            *slot = Some(image.clone());
        }
        Ok(image)
    }

    fn roots(&self) -> Result<Vec<usize>, String> {
        let nodes_len = self
            .json
            .get("nodes")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if nodes_len > MAX_NODES {
            return Err(format!("gltf: exceeds {MAX_NODES} nodes"));
        }
        if nodes_len == 0 {
            return Ok(Vec::new());
        }
        if let Some(scenes) = self.json.get("scenes").and_then(Value::as_array) {
            if !scenes.is_empty() {
                let scene_idx = match self.json.get("scene") {
                    Some(value) => as_index(value, "scene index")?,
                    None => 0,
                };
                let scene = scenes
                    .get(scene_idx)
                    .ok_or("gltf: scene index out of range")?;
                let mut roots = Vec::new();
                if let Some(nodes) = scene.get("nodes") {
                    let nodes = nodes
                        .as_array()
                        .ok_or("gltf: scene nodes must be an array")?;
                    for node in nodes {
                        if roots.len() >= MAX_NODES {
                            return Err("gltf: scene has too many root nodes".into());
                        }
                        roots.push(as_index(node, "scene node index")?);
                    }
                }
                return Ok(roots);
            }
        }
        let mut is_child = vec![false; nodes_len];
        let nodes = self
            .json
            .get("nodes")
            .and_then(Value::as_array)
            .ok_or("gltf: missing nodes array")?;
        for node in nodes {
            if let Some(children) = node.get("children") {
                let children = children
                    .as_array()
                    .ok_or("gltf: node children must be an array")?;
                for child in children {
                    let idx = as_index(child, "child node index")?;
                    if idx >= nodes_len {
                        return Err("gltf: child node index out of range".into());
                    }
                    is_child[idx] = true;
                }
            }
        }
        Ok((0..nodes_len).filter(|&i| !is_child[i]).collect())
    }

    fn load_skins(&self, nodes_len: usize) -> Result<Vec<Arc<Skin>>, String> {
        let Some(value) = self.json.get("skins") else {
            return Ok(Vec::new());
        };
        let skins = value.as_array().ok_or("gltf: skins must be an array")?;
        if skins.len() > MAX_SKINS {
            return Err(format!("gltf: exceeds {MAX_SKINS} skins"));
        }
        let mut out = Vec::with_capacity(skins.len());
        let mut total_joints = 0usize;
        for (idx, skin) in skins.iter().enumerate() {
            if !skin.is_object() {
                return Err(format!("gltf: skin {idx} must be an object"));
            }
            let joints_arr = skin
                .get("joints")
                .and_then(Value::as_array)
                .ok_or("gltf: skin missing joints")?;
            if joints_arr.len() > MAX_JOINTS {
                return Err(format!("gltf: skin exceeds {MAX_JOINTS} joints"));
            }
            total_joints = total_joints
                .checked_add(joints_arr.len())
                .ok_or("gltf: too many joints")?;
            if total_joints > MAX_TOTAL_JOINTS {
                return Err(format!("gltf: exceeds {MAX_TOTAL_JOINTS} joints"));
            }
            let mut joints = Vec::with_capacity(joints_arr.len());
            for joint in joints_arr {
                let index = as_index(joint, "skin joint index")?;
                if index >= nodes_len {
                    return Err("gltf: skin joint index out of range".into());
                }
                joints.push(index);
            }
            let inverse_binds = match skin.get("inverseBindMatrices") {
                Some(value) => {
                    let acc_idx = as_index(value, "inverseBindMatrices accessor")?;
                    let acc = self.accessor(acc_idx, &["MAT4"])?;
                    if acc.comp != 5126 || acc.normalized {
                        return Err("gltf: inverseBindMatrices must be float matrices".into());
                    }
                    if acc.count != joints.len() {
                        return Err("gltf: inverseBindMatrices count does not match joints".into());
                    }
                    let mut mats = Vec::with_capacity(acc.count);
                    for i in 0..acc.count {
                        mats.push(self.acc_mat4(&acc, i)?);
                    }
                    mats
                }
                None => vec![Mat::ID; joints.len()],
            };
            out.push(Arc::new(Skin {
                joints,
                inverse_binds,
            }));
        }
        Ok(out)
    }

    fn node_graph(&self, want_trs: bool) -> Result<NodeGraph, String> {
        let nodes_len = self
            .json
            .get("nodes")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let roots = self.roots()?;
        if nodes_len == 0 {
            return Ok(NodeGraph {
                parents: Vec::new(),
                children: Vec::new(),
                local: Vec::new(),
                trs: Vec::new(),
                order: Vec::new(),
                roots,
            });
        }
        let nodes = self
            .json
            .get("nodes")
            .and_then(Value::as_array)
            .ok_or("gltf: missing nodes array")?;
        let mut parents = vec![None; nodes_len];
        let mut children: Vec<Vec<usize>> = (0..nodes_len).map(|_| Vec::new()).collect();
        let mut local = Vec::with_capacity(nodes_len);
        let mut trs = Vec::with_capacity(if want_trs { nodes_len } else { 0 });
        for (idx, node) in nodes.iter().enumerate() {
            if !node.is_object() {
                return Err(format!("gltf: node {idx} must be an object"));
            }
            let (matrix, node_trs) = node_local(node, want_trs)?;
            local.push(matrix);
            if want_trs {
                trs.push(node_trs);
            }
            if let Some(children_value) = node.get("children") {
                let list = children_value
                    .as_array()
                    .ok_or("gltf: node children must be an array")?;
                for child in list {
                    let child_idx = as_index(child, "child node index")?;
                    if child_idx >= nodes_len {
                        return Err("gltf: child node index out of range".into());
                    }
                    if parents[child_idx].is_some() {
                        return Err("gltf: node hierarchy cycle or duplicate".into());
                    }
                    parents[child_idx] = Some(idx);
                    children[idx].push(child_idx);
                }
            }
        }
        let mut queue: Vec<usize> = (0..nodes_len).filter(|&i| parents[i].is_none()).collect();
        let mut head = 0;
        let mut order = Vec::with_capacity(nodes_len);
        while head < queue.len() {
            let idx = queue[head];
            head += 1;
            order.push(idx);
            for &child in &children[idx] {
                queue.push(child);
            }
        }
        if order.len() != nodes_len {
            return Err("gltf: node hierarchy cycle or duplicate".into());
        }
        Ok(NodeGraph {
            parents,
            children,
            local,
            trs,
            order,
            roots,
        })
    }

    fn mesh_target_count(&self, mesh_idx: usize) -> Result<usize, String> {
        let mesh = obj_at(&self.json, "meshes", mesh_idx, "mesh")?;
        let primitives = mesh
            .get("primitives")
            .and_then(Value::as_array)
            .ok_or("gltf: mesh missing primitives")?;
        let mut count = None;
        for primitive in primitives {
            if !primitive.is_object() {
                return Err("gltf: primitive must be an object".into());
            }
            let targets = match primitive.get("targets") {
                Some(value) => value
                    .as_array()
                    .ok_or("gltf: primitive targets must be an array")?
                    .len(),
                None => 0,
            };
            if targets > MAX_MORPH_TARGETS {
                return Err(format!("gltf: exceeds {MAX_MORPH_TARGETS} morph targets"));
            }
            match count {
                None => count = Some(targets),
                Some(existing) if existing != targets => {
                    return Err("gltf: morph target count mismatch".into());
                }
                _ => {}
            }
        }
        Ok(count.unwrap_or(0))
    }

    fn node_mesh_target_count(&self, node_idx: usize) -> Result<usize, String> {
        let node = obj_at(&self.json, "nodes", node_idx, "node")?;
        let mesh_value = node
            .get("mesh")
            .ok_or("gltf: animation weights target has no mesh")?;
        let mesh_idx = as_index(mesh_value, "node mesh index")?;
        let count = self.mesh_target_count(mesh_idx)?;
        if count == 0 {
            return Err("gltf: animation weights target has no morph targets".into());
        }
        Ok(count)
    }

    fn parse_sampler(
        &self,
        object: &Value,
        expected_type: &str,
        keys_used: &mut usize,
        values_used: &mut usize,
    ) -> Result<Sampler, String> {
        let input_idx = as_index(
            object.get("input").ok_or("gltf: sampler missing input")?,
            "sampler input",
        )?;
        let input = self.accessor(input_idx, &["SCALAR"])?;
        if input.comp != 5126 || input.normalized {
            return Err("gltf: sampler input must be float".into());
        }
        if input.count == 0 {
            return Err("gltf: sampler input must not be empty".into());
        }
        if keys_used
            .checked_add(input.count)
            .map_or(true, |total| total > MAX_ANIMATION_KEYS)
        {
            return Err(format!("gltf: exceeds {MAX_ANIMATION_KEYS} animation keys"));
        }
        let mut times = Vec::with_capacity(input.count);
        let mut previous = None;
        for i in 0..input.count {
            let value = self.acc_f32(&input, i)?[0];
            if value < 0.0 {
                return Err("gltf: negative animation time".into());
            }
            if let Some(prev) = previous {
                if value < prev {
                    return Err("gltf: animation times must be non-decreasing".into());
                }
            }
            previous = Some(value);
            times.push(value);
        }
        let interp = match object
            .get("interpolation")
            .and_then(Value::as_str)
            .unwrap_or("LINEAR")
        {
            "LINEAR" => Interp::Linear,
            "STEP" => Interp::Step,
            "CUBICSPLINE" => Interp::Cubic,
            other => return Err(format!("gltf: unsupported interpolation {other:?}")),
        };
        let output_idx = as_index(
            object.get("output").ok_or("gltf: sampler missing output")?,
            "sampler output",
        )?;
        let output = self.accessor(output_idx, &[expected_type])?;
        if output.comp != 5126 || output.normalized {
            return Err("gltf: sampler output must be float".into());
        }
        if expected_type != "SCALAR" {
            let mult = if matches!(interp, Interp::Cubic) {
                3
            } else {
                1
            };
            let expected = input
                .count
                .checked_mul(mult)
                .ok_or("gltf: sampler overflow")?;
            if output.count != expected {
                return Err("gltf: sampler output count does not match input".into());
            }
        }
        let values = output
            .count
            .checked_mul(output.comps)
            .ok_or("gltf: sampler overflow")?;
        if values_used
            .checked_add(values)
            .map_or(true, |total| total > MAX_ANIMATION_VALUES)
        {
            return Err(format!(
                "gltf: exceeds {MAX_ANIMATION_VALUES} animation values"
            ));
        }
        let mut outputs = Vec::with_capacity(values);
        for i in 0..output.count {
            let value = self.acc_f32(&output, i)?;
            for c in 0..output.comps {
                outputs.push(value[c]);
            }
        }
        *keys_used += input.count;
        *values_used += values;
        Ok(Sampler {
            times,
            outputs,
            interp,
            raw_comps: output.comps,
        })
    }

    fn parse_animation(
        &self,
        animation: &Value,
        nodes_len: usize,
    ) -> Result<(Vec<Vec<Track>>, f32), String> {
        if !animation.is_object() {
            return Err("gltf: animation must be an object".into());
        }
        let channels = animation
            .get("channels")
            .and_then(Value::as_array)
            .ok_or("gltf: animation missing channels")?;
        if channels.len() > MAX_CHANNELS {
            return Err(format!("gltf: exceeds {MAX_CHANNELS} animation channels"));
        }
        let samplers = animation
            .get("samplers")
            .and_then(Value::as_array)
            .ok_or("gltf: animation missing samplers")?;
        if samplers.len() > MAX_CHANNELS {
            return Err(format!("gltf: exceeds {MAX_CHANNELS} animation samplers"));
        }
        let mut cache: Vec<Option<Arc<Sampler>>> = (0..samplers.len()).map(|_| None).collect();
        let mut tracks: Vec<Vec<Track>> = (0..nodes_len).map(|_| Vec::new()).collect();
        let mut duration = 0.0f32;
        let mut keys_used = 0usize;
        let mut values_used = 0usize;
        for channel in channels {
            if !channel.is_object() {
                return Err("gltf: animation channel must be an object".into());
            }
            let sampler_idx = as_index(
                channel
                    .get("sampler")
                    .ok_or("gltf: channel missing sampler")?,
                "animation sampler",
            )?;
            let sampler_object = samplers
                .get(sampler_idx)
                .ok_or("gltf: animation sampler index out of range")?;
            if !sampler_object.is_object() {
                return Err("gltf: animation sampler must be an object".into());
            }
            let target = channel
                .get("target")
                .filter(|value| value.is_object())
                .ok_or("gltf: channel missing target")?;
            let node_idx = as_index(
                target
                    .get("node")
                    .ok_or("gltf: channel target missing node")?,
                "animation target node",
            )?;
            if node_idx >= nodes_len {
                return Err("gltf: animation target node out of range".into());
            }
            let path = match target
                .get("path")
                .and_then(Value::as_str)
                .ok_or("gltf: channel target missing path")?
            {
                "translation" => TrackPath::Translation,
                "rotation" => TrackPath::Rotation,
                "scale" => TrackPath::Scale,
                "weights" => TrackPath::Weights,
                other => return Err(format!("gltf: unsupported animation path {other:?}")),
            };
            let (comps, expected_type, raw_comps) = match path {
                TrackPath::Translation | TrackPath::Scale => (3, "VEC3", 3),
                TrackPath::Rotation => (4, "VEC4", 4),
                TrackPath::Weights => (self.node_mesh_target_count(node_idx)?, "SCALAR", 1),
            };
            let sampler = match &cache[sampler_idx] {
                Some(sampler) => sampler.clone(),
                None => {
                    let sampler = Arc::new(self.parse_sampler(
                        sampler_object,
                        expected_type,
                        &mut keys_used,
                        &mut values_used,
                    )?);
                    cache[sampler_idx] = Some(sampler.clone());
                    sampler
                }
            };
            if sampler.raw_comps != raw_comps {
                return Err(
                    "gltf: animation sampler output type does not match channel path".into(),
                );
            }
            let keys = sampler.times.len();
            let mult = if matches!(sampler.interp, Interp::Cubic) {
                3
            } else {
                1
            };
            let expected = keys
                .checked_mul(comps)
                .and_then(|value| value.checked_mul(mult))
                .ok_or("gltf: animation sampler overflow")?;
            if sampler.outputs.len() != expected {
                return Err("gltf: animation sampler output count does not match input".into());
            }
            if let Some(&last) = sampler.times.last() {
                duration = duration.max(last);
            }
            tracks[node_idx].push(Track {
                path,
                comps,
                sampler,
            });
        }
        Ok((tracks, duration))
    }

    fn traverse(
        &self,
        graph: &NodeGraph,
        worlds: &[Mat],
        bind_skin_mats: &[Vec<Mat>],
        out: &mut Output,
        capture: &mut Option<Capture>,
    ) -> Result<(), String> {
        let nodes_len = graph.parents.len();
        let mut seen = vec![false; nodes_len];
        let mut stack: Vec<(usize, usize)> =
            graph.roots.iter().rev().map(|&idx| (idx, 0)).collect();
        while let Some((idx, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                return Err("gltf: node hierarchy too deep".into());
            }
            if idx >= nodes_len {
                return Err("gltf: node index out of range".into());
            }
            if seen[idx] {
                return Err("gltf: node hierarchy cycle or duplicate".into());
            }
            seen[idx] = true;
            let node = obj_at(&self.json, "nodes", idx, "node")?;
            if let Some(mesh_value) = node.get("mesh") {
                let mesh_idx = as_index(mesh_value, "node mesh index")?;
                let skin = match node.get("skin") {
                    Some(value) => {
                        let skin_idx = as_index(value, "node skin index")?;
                        if skin_idx >= self.skins.len() {
                            return Err(format!("gltf: skin {skin_idx} out of range"));
                        }
                        Some(skin_idx)
                    }
                    None => None,
                };
                let skin_mats = skin.and_then(|s| bind_skin_mats.get(s).map(Vec::as_slice));
                self.mesh(
                    mesh_idx,
                    idx,
                    worlds[idx],
                    skin,
                    skin_mats,
                    node.get("weights"),
                    out,
                    capture,
                )?;
            }
            let children = &graph.children[idx];
            if stack
                .len()
                .checked_add(children.len())
                .map_or(true, |len| len > MAX_NODES)
            {
                return Err("gltf: node hierarchy too large".into());
            }
            for &child in children.iter().rev() {
                stack.push((child, depth + 1));
            }
        }
        Ok(())
    }

    fn mesh(
        &self,
        mesh_idx: usize,
        node_idx: usize,
        world: Mat,
        skin: Option<usize>,
        skin_mats: Option<&[Mat]>,
        node_weights: Option<&Value>,
        out: &mut Output,
        capture: &mut Option<Capture>,
    ) -> Result<(), String> {
        let mesh = obj_at(&self.json, "meshes", mesh_idx, "mesh")?;
        let primitives = mesh
            .get("primitives")
            .and_then(Value::as_array)
            .ok_or("gltf: mesh missing primitives")?;
        let target_count = self.mesh_target_count(mesh_idx)?;
        let mesh_weights = parse_weights(mesh.get("weights"), target_count, "mesh weights")?;
        let node_weights = parse_weights(node_weights, target_count, "node weights")?;
        let morph_weights = node_weights
            .or(mesh_weights)
            .unwrap_or_else(|| vec![0.0; target_count]);
        for primitive in primitives {
            if !primitive.is_object() {
                return Err("gltf: primitive must be an object".into());
            }
            let mode = match primitive.get("mode") {
                Some(value) => as_index(value, "primitive mode")?,
                None => 4,
            };
            if mode > 6 {
                return Err(format!("gltf: unsupported primitive mode {mode}"));
            }
            if mode < 4 {
                continue;
            }
            self.primitive(
                primitive,
                mode,
                node_idx,
                world,
                skin,
                skin_mats,
                target_count,
                &morph_weights,
                out,
                capture,
            )?;
        }
        Ok(())
    }

    fn for_each_triangle(
        &self,
        indices: Option<&Acc>,
        pos_count: usize,
        mode: usize,
        f: &mut impl FnMut(usize, usize, usize) -> Result<(), String>,
    ) -> Result<(), String> {
        let count = indices.map_or(pos_count, |acc| acc.count);
        match mode {
            4 => {
                if count % 3 != 0 {
                    return Err("gltf: triangle index count is not divisible by 3".into());
                }
                let mut i = 0;
                while i < count {
                    let a = self.vertex_index(indices, i, pos_count)?;
                    let b = self.vertex_index(indices, i + 1, pos_count)?;
                    let c = self.vertex_index(indices, i + 2, pos_count)?;
                    f(a, b, c)?;
                    i += 3;
                }
            }
            5 => {
                for i in 0..count.saturating_sub(2) {
                    let a = self.vertex_index(indices, i, pos_count)?;
                    let b = self.vertex_index(indices, i + 1, pos_count)?;
                    let c = self.vertex_index(indices, i + 2, pos_count)?;
                    if i % 2 == 0 {
                        f(a, b, c)?;
                    } else {
                        f(b, a, c)?;
                    }
                }
            }
            6 => {
                if count >= 3 {
                    let a = self.vertex_index(indices, 0, pos_count)?;
                    for i in 1..count - 1 {
                        let b = self.vertex_index(indices, i, pos_count)?;
                        let c = self.vertex_index(indices, i + 1, pos_count)?;
                        f(a, b, c)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn primitive(
        &self,
        primitive: &Value,
        mode: usize,
        node_idx: usize,
        world: Mat,
        skin: Option<usize>,
        skin_mats: Option<&[Mat]>,
        target_count: usize,
        morph_weights: &[f32],
        out: &mut Output,
        capture: &mut Option<Capture>,
    ) -> Result<(), String> {
        let attributes = primitive
            .get("attributes")
            .and_then(Value::as_object)
            .ok_or("gltf: primitive missing attributes")?;
        let pos_idx = as_index(
            attributes
                .get("POSITION")
                .ok_or("gltf: primitive missing POSITION")?,
            "POSITION accessor",
        )?;
        let pos = self.accessor(pos_idx, &["VEC3"])?;
        if pos.count == 0 {
            return Ok(());
        }
        let normal = match attributes.get("NORMAL") {
            Some(value) => {
                let acc = self.accessor(as_index(value, "NORMAL accessor")?, &["VEC3"])?;
                if acc.count != pos.count {
                    return Err("gltf: NORMAL count does not match POSITION".into());
                }
                Some(acc)
            }
            None => None,
        };
        let color = match attributes.get("COLOR_0") {
            Some(value) => {
                let acc = self.accessor(as_index(value, "COLOR_0 accessor")?, &["VEC3", "VEC4"])?;
                if acc.count != pos.count {
                    return Err("gltf: COLOR_0 count does not match POSITION".into());
                }
                Some(acc)
            }
            None => None,
        };
        let material = self.material(primitive)?;
        let texture = match material.texture {
            Some(image_idx) => Some(self.texture(image_idx)?),
            None => None,
        };
        let name = self.json["nodes"]
            .get(node_idx)
            .and_then(|n| n["name"].as_str())
            .or_else(|| {
                primitive
                    .get("material")
                    .and_then(Value::as_u64)
                    .and_then(|i| self.json["materials"][i as usize]["name"].as_str())
            })
            .unwrap_or_default();
        if name.len() > 4096 {
            return Err("glTF part name too long".into());
        }
        let uv = match attributes.get("TEXCOORD_0") {
            Some(value) => {
                let acc = self.accessor(as_index(value, "TEXCOORD_0 accessor")?, &["VEC2"])?;
                if acc.count != pos.count {
                    return Err("gltf: TEXCOORD_0 count does not match POSITION".into());
                }
                Some(acc)
            }
            None => None,
        };
        let indices = match primitive.get("indices") {
            Some(value) => {
                let acc = self.accessor(as_index(value, "indices accessor")?, &["SCALAR"])?;
                if !matches!(acc.comp, 5121 | 5123 | 5125) || acc.normalized {
                    return Err("gltf: indices must be unsigned integers".into());
                }
                Some(acc)
            }
            None => None,
        };
        let targets = match primitive.get("targets") {
            Some(value) => {
                let arr = value
                    .as_array()
                    .ok_or("gltf: primitive targets must be an array")?;
                if arr.len() != target_count {
                    return Err("gltf: morph target count does not match mesh".into());
                }
                Some(arr)
            }
            None => {
                if target_count != 0 {
                    return Err("gltf: primitive missing morph targets".into());
                }
                None
            }
        };
        let parse_morphs =
            target_count > 0 && (capture.is_some() || morph_weights.iter().any(|&w| w != 0.0));
        let skin_data = match skin {
            Some(skin_idx) => {
                let skin_def = self
                    .skins
                    .get(skin_idx)
                    .ok_or("gltf: skin index out of range")?;
                let joints_value = attributes
                    .get("JOINTS_0")
                    .ok_or("gltf: skinned primitive missing JOINTS_0")?;
                let weights_value = attributes
                    .get("WEIGHTS_0")
                    .ok_or("gltf: skinned primitive missing WEIGHTS_0")?;
                let joints_acc =
                    self.accessor(as_index(joints_value, "JOINTS_0 accessor")?, &["VEC4"])?;
                if joints_acc.count != pos.count {
                    return Err("gltf: JOINTS_0 count does not match POSITION".into());
                }
                if !matches!(joints_acc.comp, 5121 | 5123) || joints_acc.normalized {
                    return Err("gltf: JOINTS_0 must be unsigned integers".into());
                }
                let weights_acc =
                    self.accessor(as_index(weights_value, "WEIGHTS_0 accessor")?, &["VEC4"])?;
                if weights_acc.count != pos.count {
                    return Err("gltf: WEIGHTS_0 count does not match POSITION".into());
                }
                if !matches!(weights_acc.comp, 5121 | 5123 | 5126)
                    || (weights_acc.comp != 5126 && !weights_acc.normalized)
                {
                    return Err("gltf: WEIGHTS_0 must be float or normalized".into());
                }
                Some((joints_acc, weights_acc, skin_idx, skin_def.joints.len()))
            }
            None => None,
        };
        let part_material = [
            material.metallic,
            material.roughness,
            DEFAULT_MATERIAL[2],
            DEFAULT_MATERIAL[3],
        ];
        if skin.is_none() && !parse_morphs && capture.is_none() {
            let base_vertices = out.vertices;
            let mut added = 0usize;
            let mut mesh: Mesh = Vec::new();
            let mut uv_out: Vec<[f32; 2]> = Vec::new();
            {
                let mut triangle = |a: usize, b: usize, c: usize| -> Result<(), String> {
                    if base_vertices + added + 3 > MAX_VERTICES {
                        return Err(format!("gltf: exceeds {MAX_VERTICES} vertices"));
                    }
                    let ids = [a, b, c];
                    let mut points = [[0.0f32; 3]; 3];
                    for (k, &idx) in ids.iter().enumerate() {
                        let p = self.acc_f32(&pos, idx)?;
                        points[k] = world.point([p[0], p[1], p[2]]);
                    }
                    let face = unit(cross(sub(points[1], points[0]), sub(points[2], points[0])))
                        .unwrap_or([0.0, 1.0, 0.0]);
                    for (k, &idx) in ids.iter().enumerate() {
                        let normal = match &normal {
                            Some(acc) => {
                                let n = self.acc_f32(acc, idx)?;
                                unit(world.normal([n[0], n[1], n[2]])).unwrap_or(face)
                            }
                            None => face,
                        };
                        let color = match &color {
                            Some(acc) => {
                                let c = self.acc_f32(acc, idx)?;
                                let alpha = if acc.comps == 4 { c[3] } else { 1.0 };
                                [
                                    (c[0] * material.factor[0]).clamp(0.0, 1.0),
                                    (c[1] * material.factor[1]).clamp(0.0, 1.0),
                                    (c[2] * material.factor[2]).clamp(0.0, 1.0),
                                    (alpha * material.factor[3]).clamp(0.0, 1.0),
                                ]
                            }
                            None => [
                                material.factor[0].clamp(0.0, 1.0),
                                material.factor[1].clamp(0.0, 1.0),
                                material.factor[2].clamp(0.0, 1.0),
                                material.factor[3].clamp(0.0, 1.0),
                            ],
                        };
                        let p = points[k];
                        mesh.push([
                            p[0], p[1], p[2], normal[0], normal[1], normal[2], color[0], color[1],
                            color[2], color[3],
                        ]);
                        if texture.is_some() || uv.is_some() {
                            let uv_value = match &uv {
                                Some(acc) => {
                                    let value = self.acc_f32(acc, idx)?;
                                    [value[0], value[1]]
                                }
                                None => [0.0, 0.0],
                            };
                            uv_out.push(uv_value);
                        }
                    }
                    added += 3;
                    Ok(())
                };
                self.for_each_triangle(indices.as_ref(), pos.count, mode, &mut triangle)?;
            }
            if mesh.is_empty() {
                return Ok(());
            }
            if out.parts.len() >= MAX_PARTS {
                return Err(format!("gltf: exceeds {MAX_PARTS} parts"));
            }
            out.vertices = base_vertices + added;
            out.parts.push(Part {
                name: name.into(),
                mesh,
                uv: uv_out,
                texture,
                material: part_material,
            });
            return Ok(());
        }
        if pos.count > MAX_VERTICES
            || out
                .source_vertices
                .checked_add(pos.count)
                .map_or(true, |total| total > MAX_VERTICES)
        {
            return Err(format!("gltf: exceeds {MAX_VERTICES} vertices"));
        }
        let positions = self.read_vec3s(&pos)?;
        let normals = match &normal {
            Some(acc) => Some(self.read_vec3s(acc)?),
            None => None,
        };
        let colors = match &color {
            Some(acc) => {
                let factor = material.factor;
                let mut out_colors = Vec::with_capacity(pos.count);
                for i in 0..pos.count {
                    let c = self.acc_f32(acc, i)?;
                    let alpha = if acc.comps == 4 { c[3] } else { 1.0 };
                    out_colors.push([
                        (c[0] * factor[0]).clamp(0.0, 1.0),
                        (c[1] * factor[1]).clamp(0.0, 1.0),
                        (c[2] * factor[2]).clamp(0.0, 1.0),
                        (alpha * factor[3]).clamp(0.0, 1.0),
                    ]);
                }
                Some(out_colors)
            }
            None => None,
        };
        let base_color = [
            material.factor[0].clamp(0.0, 1.0),
            material.factor[1].clamp(0.0, 1.0),
            material.factor[2].clamp(0.0, 1.0),
            material.factor[3].clamp(0.0, 1.0),
        ];
        let uvs = uv.as_ref().map(|acc| self.read_vec2s(acc)).transpose()?;
        let (joints_out, skin_weights_out) = match &skin_data {
            Some((joints_acc, weights_acc, _, joints_len)) => {
                let mut joints_out = Vec::with_capacity(pos.count);
                let mut skin_weights_out = Vec::with_capacity(pos.count);
                for i in 0..pos.count {
                    let joints = self.acc_joints(joints_acc, i)?;
                    let weights = self.acc_f32(weights_acc, i)?;
                    if weights.iter().any(|&w| w < 0.0) {
                        return Err("gltf: skin weights must be non-negative".into());
                    }
                    let sum = weights[0] + weights[1] + weights[2] + weights[3];
                    let normalized = if sum > 1e-8 {
                        [
                            weights[0] / sum,
                            weights[1] / sum,
                            weights[2] / sum,
                            weights[3] / sum,
                        ]
                    } else {
                        [0.0; 4]
                    };
                    for k in 0..4 {
                        if normalized[k] != 0.0 && joints[k] as usize >= *joints_len {
                            return Err("gltf: joint index out of range".into());
                        }
                    }
                    joints_out.push(joints);
                    skin_weights_out.push(normalized);
                }
                (Some(joints_out), Some(skin_weights_out))
            }
            None => (None, None),
        };
        let mut morphs = Vec::new();
        if parse_morphs {
            let count = target_count
                .checked_mul(pos.count)
                .ok_or("gltf: morph target overflow")?;
            if out
                .morph_values
                .checked_add(count)
                .map_or(true, |total| total > MAX_MORPH_VALUES)
            {
                return Err("gltf: exceeds morph target limit".into());
            }
            let targets = targets
                .as_ref()
                .ok_or("gltf: primitive missing morph targets")?;
            for target in targets.iter() {
                if !target.is_object() {
                    return Err("gltf: morph target must be an object".into());
                }
                let target_positions = match target.get("POSITION") {
                    Some(value) => {
                        let acc =
                            self.accessor(as_index(value, "morph POSITION accessor")?, &["VEC3"])?;
                        if acc.count != pos.count {
                            return Err("gltf: morph POSITION count does not match POSITION".into());
                        }
                        self.read_vec3s(&acc)?
                    }
                    None => vec![[0.0; 3]; pos.count],
                };
                let target_normals = match target.get("NORMAL") {
                    Some(value) => {
                        let acc =
                            self.accessor(as_index(value, "morph NORMAL accessor")?, &["VEC3"])?;
                        if acc.count != pos.count {
                            return Err("gltf: morph NORMAL count does not match POSITION".into());
                        }
                        Some(self.read_vec3s(&acc)?)
                    }
                    None => None,
                };
                morphs.push(MorphTarget {
                    positions: target_positions,
                    normals: target_normals,
                });
            }
            out.morph_values += count;
        }
        let base_vertices = out.vertices;
        let mut tri_indices: Vec<u32> = Vec::new();
        {
            let mut push_tri = |a: usize, b: usize, c: usize| -> Result<(), String> {
                if base_vertices + tri_indices.len() + 3 > MAX_VERTICES {
                    return Err(format!("gltf: exceeds {MAX_VERTICES} vertices"));
                }
                tri_indices.extend_from_slice(&[a as u32, b as u32, c as u32]);
                Ok(())
            };
            self.for_each_triangle(indices.as_ref(), pos.count, mode, &mut push_tri)?;
        }
        if tri_indices.is_empty() {
            return Ok(());
        }
        if out.parts.len() >= MAX_PARTS {
            return Err(format!("gltf: exceeds {MAX_PARTS} parts"));
        }
        out.source_vertices += pos.count;
        let mut bind_pos = Vec::with_capacity(pos.count);
        let mut bind_norm = normals.as_ref().map(|_| Vec::with_capacity(pos.count));
        for v in 0..pos.count {
            let mut p = positions[v];
            let mut n = normals.as_ref().map(|normals| normals[v]);
            if !morphs.is_empty() {
                for (target, &w) in morphs.iter().zip(morph_weights) {
                    if w == 0.0 {
                        continue;
                    }
                    let d = target.positions[v];
                    p = [p[0] + w * d[0], p[1] + w * d[1], p[2] + w * d[2]];
                    if let (Some(value), Some(deltas)) = (&mut n, &target.normals) {
                        let d = deltas[v];
                        *value = [
                            value[0] + w * d[0],
                            value[1] + w * d[1],
                            value[2] + w * d[2],
                        ];
                    }
                }
            }
            match (skin, skin_mats) {
                (Some(_), Some(skin_mats)) => {
                    let joints = joints_out.as_ref().ok_or("gltf: missing joints")?[v];
                    let weights = skin_weights_out.as_ref().ok_or("gltf: missing weights")?[v];
                    let matrix = blend_matrix(skin_mats, &joints, &weights);
                    bind_pos.push(matrix.point(p));
                    if let Some(out_normals) = &mut bind_norm {
                        out_normals.push(matrix.normal(n.unwrap()));
                    }
                }
                (Some(_), None) => return Err("gltf: missing skin matrices".into()),
                _ => {
                    bind_pos.push(world.point(p));
                    if let Some(out_normals) = &mut bind_norm {
                        out_normals.push(world.normal(n.unwrap()));
                    }
                }
            }
        }
        let mut mesh: Mesh = Vec::with_capacity(tri_indices.len());
        let mut uv_out: Vec<[f32; 2]> = if texture.is_some() || uvs.is_some() {
            Vec::with_capacity(tri_indices.len())
        } else {
            Vec::new()
        };
        for tri in tri_indices.chunks_exact(3) {
            let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            let (p0, p1, p2) = (bind_pos[a], bind_pos[b], bind_pos[c]);
            let face = unit(cross(sub(p1, p0), sub(p2, p0))).unwrap_or([0.0, 1.0, 0.0]);
            for &idx in tri {
                let i = idx as usize;
                let p = bind_pos[i];
                let normal = match &bind_norm {
                    Some(normals) => unit(normals[i]).unwrap_or(face),
                    None => face,
                };
                let color = colors.as_ref().map_or(base_color, |colors| colors[i]);
                mesh.push([
                    p[0], p[1], p[2], normal[0], normal[1], normal[2], color[0], color[1],
                    color[2], color[3],
                ]);
                if texture.is_some() || uvs.is_some() {
                    let uv_value = uvs.as_ref().map_or([0.0, 0.0], |uvs| uvs[i]);
                    uv_out.push(uv_value);
                }
            }
        }
        out.vertices = base_vertices + tri_indices.len();
        if let Some(capture) = capture.as_mut() {
            capture.parts.push(AnimPart {
                name: name.into(),
                node: node_idx,
                positions,
                normals,
                colors,
                base_color,
                uvs,
                indices: tri_indices,
                joints: joints_out,
                weights: skin_weights_out,
                skin,
                morphs,
                base_weights: morph_weights.to_vec(),
                material: part_material,
                texture: texture.clone(),
            });
        }
        out.parts.push(Part {
            name: name.into(),
            mesh,
            uv: uv_out,
            texture,
            material: part_material,
        });
        Ok(())
    }

    fn vertex_index(
        &self,
        indices: Option<&Acc>,
        k: usize,
        pos_count: usize,
    ) -> Result<usize, String> {
        let idx = match indices {
            Some(acc) => self.acc_index(acc, k)?,
            None => k,
        };
        if idx >= pos_count {
            return Err(format!("gltf: vertex index {idx} out of range"));
        }
        Ok(idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn push_f32s(data: &mut Vec<u8>, values: &[f32]) {
        for value in values {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }

    fn png_1x1() -> Vec<u8> {
        let image = RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn loads_indexed_json_with_hierarchy_material_texture_and_attributes() {
        let mut data = Vec::new();
        push_f32s(&mut data, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let norm_off = data.len();
        push_f32s(&mut data, &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
        let color_off = data.len();
        data.extend_from_slice(&[255, 255, 255, 255, 255, 0, 0, 255, 0, 255, 0, 255]);
        let uv_off = data.len();
        push_f32s(&mut data, &[0.25, 0.75, 0.5, 0.25, 0.0, 1.0]);
        let idx_off = data.len();
        for index in [0u16, 1, 2] {
            data.extend_from_slice(&index.to_le_bytes());
        }
        let png = png_1x1();
        let doc = json!({
            "asset": {"version": "2.0"},
            "buffers": [{
                "byteLength": data.len(),
                "uri": format!("data:application/octet-stream;base64,{}", STANDARD.encode(&data))
            }],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": norm_off, "byteLength": 36},
                {"buffer": 0, "byteOffset": color_off, "byteLength": 12},
                {"buffer": 0, "byteOffset": uv_off, "byteLength": 24},
                {"buffer": 0, "byteOffset": idx_off, "byteLength": 6}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5121, "normalized": true, "count": 3, "type": "VEC4"},
                {"bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC2"},
                {"bufferView": 4, "componentType": 5123, "count": 3, "type": "SCALAR"}
            ],
            "images": [{
                "uri": format!("data:image/png;base64,{}", STANDARD.encode(&png))
            }],
            "textures": [{"source": 0}],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorFactor": [0.5, 1.0, 0.25, 0.5],
                    "metallicFactor": 0.2,
                    "roughnessFactor": 0.8,
                    "baseColorTexture": {"index": 0}
                }
            }],
            "meshes": [{
                "primitives": [{
                    "attributes": {
                        "POSITION": 0, "NORMAL": 1, "COLOR_0": 2, "TEXCOORD_0": 3
                    },
                    "indices": 4,
                    "material": 0
                }]
            }],
            "nodes": [
                {"children": [1], "translation": [1.0, 0.0, 0.0]},
                {"mesh": 0, "scale": [2.0, 2.0, 2.0]}
            ],
            "scenes": [{"nodes": [0]}],
            "scene": 0
        });
        let bytes = serde_json::to_vec(&doc).unwrap();
        let (parts, _) = load(&bytes, std::path::Path::new("model.gltf"), 0).unwrap();
        assert_eq!(parts.len(), 1);
        let part = &parts[0];
        assert_eq!(part.mesh.len(), 3);
        assert_eq!(part.uv.len(), 3);
        assert_eq!(part.material, [0.2, 0.8, 0.35, 0.0]);
        let texture = part.texture.as_ref().unwrap();
        assert_eq!(texture.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(close(part.mesh[0][0], 1.0) && close(part.mesh[0][1], 0.0));
        assert!(close(part.mesh[1][0], 3.0) && close(part.mesh[1][1], 0.0));
        assert!(close(part.mesh[2][0], 1.0) && close(part.mesh[2][1], 2.0));
        assert!(close(part.mesh[0][5], 1.0));
        assert!(close(part.mesh[0][6], 0.5) && close(part.mesh[0][9], 0.5));
        assert!(close(part.mesh[1][6], 0.5) && close(part.mesh[1][7], 0.0));
        assert!(close(part.uv[0][0], 0.25) && close(part.uv[0][1], 0.75));
    }

    #[test]
    fn loads_glb_nonindexed_rotated_triangle_with_flat_normals() {
        let mut bin = Vec::new();
        push_f32s(&mut bin, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let doc = json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": bin.len()}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "nodes": [{"mesh": 0, "rotation": [0.70710678, 0.0, 0.0, 0.70710678]}],
            "scenes": [{"nodes": [0]}]
        });
        let mut json = serde_json::to_vec(&doc).unwrap();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::new();
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);
        let (parts, _) = load(&glb, std::path::Path::new("model.glb"), 0).unwrap();
        assert_eq!(parts.len(), 1);
        let part = &parts[0];
        assert_eq!(part.mesh.len(), 3);
        assert!(part.texture.is_none());
        assert!(part.uv.is_empty());
        assert_eq!(part.material, [0.0, 0.65, 0.35, 0.0]);
        assert!(close(part.mesh[1][0], 1.0) && close(part.mesh[1][2], 0.0));
        assert!(close(part.mesh[2][1], 0.0) && close(part.mesh[2][2], 1.0));
        assert!(close(part.mesh[0][4], -1.0) && close(part.mesh[0][5], 0.0));
        assert!(close(part.mesh[0][6], 1.0) && close(part.mesh[0][7], 1.0));
    }

    #[test]
    fn loads_external_bin_sidecar_and_rejects_bad_hierarchy() {
        let dir = std::env::temp_dir().join(format!(
            "svvm_gltf_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut bin = Vec::new();
        push_f32s(&mut bin, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        std::fs::write(dir.join("mesh.bin"), &bin).unwrap();
        let doc = json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len(), "uri": "mesh.bin"}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": bin.len()}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "nodes": [{"mesh": 0}],
            "scenes": [{"nodes": [0]}]
        });
        let bytes = serde_json::to_vec(&doc).unwrap();
        let path = dir.join("model.gltf");
        std::fs::write(&path, &bytes).unwrap();
        let (parts, _) = load(&bytes, &path, 0).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].mesh.len(), 3);
        std::fs::remove_dir_all(&dir).ok();

        let cycle = serde_json::to_vec(&json!({
            "asset": {"version": "2.0"},
            "nodes": [{"children": [0]}],
            "scenes": [{"nodes": [0]}]
        }))
        .unwrap();
        assert!(load(&cycle, std::path::Path::new("cycle.gltf"), 0).is_err());
        assert!(load(b"glTF", std::path::Path::new("bad.glb"), 0).is_err());
    }

    fn bytes_with_data(mut doc: Value, data: &[u8]) -> Vec<u8> {
        doc["buffers"] = json!([{
            "byteLength": data.len(),
            "uri": format!("data:application/octet-stream;base64,{}", STANDARD.encode(data))
        }]);
        serde_json::to_vec(&doc).unwrap()
    }

    fn push_identity_matrix(data: &mut Vec<u8>) {
        push_f32s(
            data,
            &[
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
        );
    }

    #[test]
    fn skins_and_poses_translation_animation() {
        let mut data = Vec::new();
        push_f32s(&mut data, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let joints_off = data.len();
        data.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
        let weights_off = data.len();
        push_f32s(
            &mut data,
            &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        );
        let inverse_off = data.len();
        push_identity_matrix(&mut data);
        push_identity_matrix(&mut data);
        let time_off = data.len();
        push_f32s(&mut data, &[0.0, 1.0]);
        let translate_off = data.len();
        push_f32s(&mut data, &[0.0, 0.0, 0.0, 10.0, 0.0, 0.0]);
        let doc = json!({
            "asset": {"version": "2.0"},
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": joints_off, "byteLength": 12},
                {"buffer": 0, "byteOffset": weights_off, "byteLength": 48},
                {"buffer": 0, "byteOffset": inverse_off, "byteLength": 128},
                {"buffer": 0, "byteOffset": time_off, "byteLength": 8},
                {"buffer": 0, "byteOffset": translate_off, "byteLength": 24}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5121, "count": 3, "type": "VEC4"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC4"},
                {"bufferView": 3, "componentType": 5126, "count": 2, "type": "MAT4"},
                {"bufferView": 4, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 5, "componentType": 5126, "count": 2, "type": "VEC3"}
            ],
            "meshes": [{
                "primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2}}]
            }],
            "skins": [{"joints": [0, 1], "inverseBindMatrices": 3}],
            "nodes": [
                {"children": [1]},
                {"translation": [0.0, 0.0, 0.0]},
                {"mesh": 0, "skin": 0, "translation": [100.0, 0.0, 0.0]}
            ],
            "scenes": [{"nodes": [0, 2]}],
            "animations": [{
                "channels": [{"sampler": 0, "target": {"node": 1, "path": "translation"}}],
                "samplers": [{"input": 4, "output": 5, "interpolation": "LINEAR"}]
            }]
        });
        let bytes = bytes_with_data(doc, &data);
        let (parts, animation) = load(&bytes, std::path::Path::new("skin.gltf"), 0).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].mesh.len(), 3);
        assert!(close(parts[0].mesh[1][0], 1.0));
        let animation = animation.unwrap();
        assert!(animation.bytes() > 0);
        let pose = animation.pose(0.5, false).unwrap();
        assert!(close(pose[0].mesh[0][0], 0.0));
        assert!(close(pose[0].mesh[1][0], 6.0));
        assert!(close(pose[0].mesh[2][0], 0.0));
        let end = animation.pose(2.0, false).unwrap();
        assert!(close(end[0].mesh[1][0], 11.0));
        let looped = animation.pose(1.5, true).unwrap();
        assert!(close(looped[0].mesh[1][0], 6.0));
        assert!(animation.pose(f32::NAN, false).is_err());
        assert!(
            load(&bytes, std::path::Path::new("skin.gltf"), 1)
                .unwrap()
                .1
                .is_none()
        );
    }

    #[test]
    fn animates_morph_weights_and_rejects_bad_joint_indices() {
        let mut data = Vec::new();
        push_f32s(&mut data, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let morph_off = data.len();
        push_f32s(&mut data, &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let time_off = data.len();
        push_f32s(&mut data, &[0.0, 1.0]);
        let weight_off = data.len();
        push_f32s(&mut data, &[0.0, 1.0]);
        let doc = json!({
            "asset": {"version": "2.0"},
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": morph_off, "byteLength": 36},
                {"buffer": 0, "byteOffset": time_off, "byteLength": 8},
                {"buffer": 0, "byteOffset": weight_off, "byteLength": 8}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 3, "componentType": 5126, "count": 2, "type": "SCALAR"}
            ],
            "meshes": [{
                "weights": [0.0],
                "primitives": [{
                    "attributes": {"POSITION": 0},
                    "targets": [{"POSITION": 1}]
                }]
            }],
            "nodes": [{"mesh": 0}],
            "scenes": [{"nodes": [0]}],
            "animations": [{
                "channels": [{"sampler": 0, "target": {"node": 0, "path": "weights"}}],
                "samplers": [{"input": 2, "output": 3, "interpolation": "LINEAR"}]
            }]
        });
        let bytes = bytes_with_data(doc, &data);
        let (parts, animation) = load(&bytes, std::path::Path::new("morph.gltf"), 0).unwrap();
        assert!(close(parts[0].mesh[0][0], 0.0));
        let animation = animation.unwrap();
        let pose = animation.pose(0.5, false).unwrap();
        assert!(close(pose[0].mesh[0][0], 0.5));
        assert!(close(pose[0].mesh[1][0], 1.0));
        let end = animation.pose(1.0, false).unwrap();
        assert!(close(end[0].mesh[0][0], 1.0));

        let mut bad = Vec::new();
        push_f32s(&mut bad, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        bad.extend_from_slice(&[9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        push_f32s(
            &mut bad,
            &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        );
        let bad_doc = json!({
            "asset": {"version": "2.0"},
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": 12},
                {"buffer": 0, "byteOffset": 48, "byteLength": 48}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5121, "count": 3, "type": "VEC4"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC4"}
            ],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2}}]}],
            "skins": [{"joints": [0]}],
            "nodes": [{"mesh": 0, "skin": 0}],
            "scenes": [{"nodes": [0]}]
        });
        let bad_bytes = bytes_with_data(bad_doc, &bad);
        assert!(load(&bad_bytes, std::path::Path::new("bad.gltf"), 0).is_err());
    }

    #[test]
    fn interpolates_rotation_linear_step_and_cubic_translation() {
        let mut data = Vec::new();
        push_f32s(&mut data, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        let time_off = data.len();
        push_f32s(&mut data, &[0.0, 1.0]);
        let rot_off = data.len();
        push_f32s(
            &mut data,
            &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 1.41421356, 1.41421356],
        );
        let cubic_time_off = data.len();
        push_f32s(&mut data, &[0.0, 1.0]);
        let cubic_off = data.len();
        push_f32s(
            &mut data,
            &[
                0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
                0.0, 0.0,
            ],
        );
        let doc = json!({
            "asset": {"version": "2.0"},
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": time_off, "byteLength": 8},
                {"buffer": 0, "byteOffset": rot_off, "byteLength": 32},
                {"buffer": 0, "byteOffset": cubic_time_off, "byteLength": 8},
                {"buffer": 0, "byteOffset": cubic_off, "byteLength": 72}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 2, "componentType": 5126, "count": 2, "type": "VEC4"},
                {"bufferView": 3, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 4, "componentType": 5126, "count": 6, "type": "VEC3"}
            ],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "nodes": [{"mesh": 0}],
            "scenes": [{"nodes": [0]}],
            "animations": [
                {
                    "channels": [{"sampler": 0, "target": {"node": 0, "path": "rotation"}}],
                    "samplers": [{"input": 1, "output": 2, "interpolation": "LINEAR"}]
                },
                {
                    "channels": [{"sampler": 0, "target": {"node": 0, "path": "rotation"}}],
                    "samplers": [{"input": 1, "output": 2, "interpolation": "STEP"}]
                },
                {
                    "channels": [{"sampler": 0, "target": {"node": 0, "path": "translation"}}],
                    "samplers": [{"input": 3, "output": 4, "interpolation": "CUBICSPLINE"}]
                }
            ]
        });
        let bytes = bytes_with_data(doc, &data);
        let (_, linear) = load(&bytes, std::path::Path::new("rot.gltf"), 0).unwrap();
        let linear = linear.unwrap();
        let pose = linear.pose(0.5, false).unwrap();
        assert!(close(pose[0].mesh[0][0], 0.70710677));
        assert!(close(pose[0].mesh[0][1], 0.70710677));
        let end = linear.pose(1.0, false).unwrap();
        assert!(close(end[0].mesh[0][0], 0.0));
        assert!(close(end[0].mesh[0][1], 1.0));

        let (_, step) = load(&bytes, std::path::Path::new("rot.gltf"), 1).unwrap();
        let step = step.unwrap();
        let pose = step.pose(0.5, false).unwrap();
        assert!(close(pose[0].mesh[0][0], 1.0));
        assert!(close(pose[0].mesh[0][1], 0.0));

        let (_, cubic) = load(&bytes, std::path::Path::new("rot.gltf"), 2).unwrap();
        let cubic = cubic.unwrap();
        let pose = cubic.pose(0.5, false).unwrap();
        assert!(close(pose[0].mesh[0][0], 1.75));
    }

    #[test]
    fn animation_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Animation>();
    }
}
