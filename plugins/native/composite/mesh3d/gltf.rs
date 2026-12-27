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

const DEFAULT_MATERIAL: [f32; 4] = [0.0, 0.65, 0.35, 0.0];

pub(super) fn load(bytes: &[u8], path: &std::path::Path) -> Result<Vec<Part>, String> {
    let (json, bin) = parse(bytes)?;
    let mut loader = Loader {
        json,
        bin,
        path: path.to_path_buf(),
        buffers: Vec::new(),
        images: RefCell::new(Vec::new()),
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
    loader.parts()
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

fn local_matrix(node: &Value) -> Result<Mat, String> {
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
        return Ok(Mat(out));
    }
    let t = match node.get("translation") {
        Some(v) => f32_array::<3>(v, "node translation")?,
        None => [0.0; 3],
    };
    let r = match node.get("rotation") {
        Some(v) => f32_array::<4>(v, "node rotation")?,
        None => [0.0, 0.0, 0.0, 1.0],
    };
    let s = match node.get("scale") {
        Some(v) => f32_array::<3>(v, "node scale")?,
        None => [1.0; 3],
    };
    let (mut x, mut y, mut z, mut w) = (r[0], r[1], r[2], r[3]);
    let len = (x * x + y * y + z * z + w * w).sqrt();
    if len > 0.0 {
        x /= len;
        y /= len;
        z /= len;
        w /= len;
    } else {
        x = 0.0;
        y = 0.0;
        z = 0.0;
        w = 1.0;
    }
    let xx = x * x;
    let yy = y * y;
    let zz = z * z;
    let xy = x * y;
    let xz = x * z;
    let yz = y * z;
    let xw = x * w;
    let yw = y * w;
    let zw = z * w;
    Ok(Mat([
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
    ]))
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
}

struct Loader {
    json: Value,
    bin: Option<Vec<u8>>,
    path: PathBuf,
    buffers: Vec<Vec<u8>>,
    images: RefCell<Vec<Option<Arc<RgbaImage>>>>,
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

    fn parts(&self) -> Result<Vec<Part>, String> {
        let mut out = Output {
            parts: Vec::new(),
            vertices: 0,
        };
        let roots = self.roots()?;
        let nodes_len = self
            .json
            .get("nodes")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let mut seen = vec![false; nodes_len];
        let mut stack: Vec<(usize, Mat, usize)> = roots
            .into_iter()
            .rev()
            .map(|idx| (idx, Mat::ID, 0))
            .collect();
        while let Some((idx, parent, depth)) = stack.pop() {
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
            let world = parent.mul(local_matrix(node)?);
            if let Some(mesh_value) = node.get("mesh") {
                let mesh_idx = as_index(mesh_value, "node mesh index")?;
                self.mesh(mesh_idx, world, &mut out)?;
            }
            if let Some(children) = node.get("children") {
                let children = children
                    .as_array()
                    .ok_or("gltf: node children must be an array")?;
                if stack
                    .len()
                    .checked_add(children.len())
                    .map_or(true, |len| len > MAX_NODES)
                {
                    return Err("gltf: node hierarchy too large".into());
                }
                for child in children.iter().rev() {
                    let child_idx = as_index(child, "child node index")?;
                    stack.push((child_idx, world, depth + 1));
                }
            }
        }
        if out.parts.is_empty() {
            return Err("gltf: no triangle geometry".into());
        }
        Ok(out.parts)
    }

    fn mesh(&self, mesh_idx: usize, world: Mat, out: &mut Output) -> Result<(), String> {
        let mesh = obj_at(&self.json, "meshes", mesh_idx, "mesh")?;
        let primitives = mesh
            .get("primitives")
            .and_then(Value::as_array)
            .ok_or("gltf: mesh missing primitives")?;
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
            self.primitive(primitive, world, mode, out)?;
        }
        Ok(())
    }

    fn primitive(
        &self,
        primitive: &Value,
        world: Mat,
        mode: usize,
        out: &mut Output,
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
        let uv = if texture.is_some() {
            match attributes.get("TEXCOORD_0") {
                Some(value) => {
                    let acc = self.accessor(as_index(value, "TEXCOORD_0 accessor")?, &["VEC2"])?;
                    if acc.count != pos.count {
                        return Err("gltf: TEXCOORD_0 count does not match POSITION".into());
                    }
                    Some(acc)
                }
                None => None,
            }
        } else {
            None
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
                    if texture.is_some() {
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
            let count = indices.as_ref().map_or(pos.count, |acc| acc.count);
            match mode {
                4 => {
                    if count % 3 != 0 {
                        return Err("gltf: triangle index count is not divisible by 3".into());
                    }
                    let mut i = 0;
                    while i < count {
                        let a = self.vertex_index(indices.as_ref(), i, pos.count)?;
                        let b = self.vertex_index(indices.as_ref(), i + 1, pos.count)?;
                        let c = self.vertex_index(indices.as_ref(), i + 2, pos.count)?;
                        triangle(a, b, c)?;
                        i += 3;
                    }
                }
                5 => {
                    for i in 0..count.saturating_sub(2) {
                        let a = self.vertex_index(indices.as_ref(), i, pos.count)?;
                        let b = self.vertex_index(indices.as_ref(), i + 1, pos.count)?;
                        let c = self.vertex_index(indices.as_ref(), i + 2, pos.count)?;
                        if i % 2 == 0 {
                            triangle(a, b, c)?;
                        } else {
                            triangle(b, a, c)?;
                        }
                    }
                }
                6 => {
                    if count >= 3 {
                        let a = self.vertex_index(indices.as_ref(), 0, pos.count)?;
                        for i in 1..count - 1 {
                            let b = self.vertex_index(indices.as_ref(), i, pos.count)?;
                            let c = self.vertex_index(indices.as_ref(), i + 1, pos.count)?;
                            triangle(a, b, c)?;
                        }
                    }
                }
                _ => {}
            }
        }
        if mesh.is_empty() {
            return Ok(());
        }
        if out.parts.len() >= MAX_PARTS {
            return Err(format!("gltf: exceeds {MAX_PARTS} parts"));
        }
        out.vertices = base_vertices + added;
        out.parts.push(Part {
            mesh,
            uv: uv_out,
            texture,
            material: [
                material.metallic,
                material.roughness,
                DEFAULT_MATERIAL[2],
                DEFAULT_MATERIAL[3],
            ],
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
        let parts = load(&bytes, std::path::Path::new("model.gltf")).unwrap();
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
        let parts = load(&glb, std::path::Path::new("model.glb")).unwrap();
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
        let parts = load(&bytes, &path).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].mesh.len(), 3);
        std::fs::remove_dir_all(&dir).ok();

        let cycle = serde_json::to_vec(&json!({
            "asset": {"version": "2.0"},
            "nodes": [{"children": [0]}],
            "scenes": [{"nodes": [0]}]
        }))
        .unwrap();
        assert!(load(&cycle, std::path::Path::new("cycle.gltf")).is_err());
        assert!(load(b"glTF", std::path::Path::new("bad.glb")).is_err());
    }
}
