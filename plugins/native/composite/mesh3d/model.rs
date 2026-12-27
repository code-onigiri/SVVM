use super::{Mesh, Part};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const MAX_OUTPUT_VERTICES: usize = 1_000_000;
const MAX_SOURCE_VERTICES: usize = 2_000_000;
const MAX_FACES: usize = 2_000_000;
const MAX_CORNERS: usize = 8_000_000;
const MAX_MATERIALS: usize = 4096;
const MAX_PARTS: usize = 4096;
const MAX_EMBEDDED_SOURCE: usize = 32 * 1024 * 1024;
const MAX_EMBEDDED_DECODED: usize = 64 * 1024 * 1024;
const MAX_TEXTURE_BYTES: usize = 128 << 20;
const DEFAULT_MATERIAL: [f32; 4] = [0.0, 0.65, 0.35, 0.0];

fn parse_f32(token: &str) -> Result<f32, String> {
    let value = token
        .parse::<f32>()
        .map_err(|_| format!("invalid number {token:?}"))?;
    if !value.is_finite() {
        return Err(format!("non-finite number {token:?}"));
    }
    Ok(value)
}

fn unit_f32(v: [f32; 3]) -> Option<[f32; 3]> {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len_sq > 1e-20 {
        let inv = len_sq.sqrt().recip();
        Some([v[0] * inv, v[1] * inv, v[2] * inv])
    } else {
        None
    }
}

fn face_normal(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3]) -> [f32; 3] {
    let ax = p1[0] - p0[0];
    let ay = p1[1] - p0[1];
    let az = p1[2] - p0[2];
    let bx = p2[0] - p0[0];
    let by = p2[1] - p0[1];
    let bz = p2[2] - p0[2];
    unit_f32([ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]).unwrap_or([0.0, 1.0, 0.0])
}

#[derive(Clone, Copy)]
struct Corner {
    point: [f32; 3],
    normal: Option<[f32; 3]>,
    uv: Option<[f32; 2]>,
    color: [f32; 4],
}

struct PartBuf {
    name: String,
    mat: String,
    mesh: Mesh,
    uv: Vec<[f32; 2]>,
    has_uv: bool,
    texture: Option<Arc<image::RgbaImage>>,
    material: [f32; 4],
    color: [f32; 4],
}

impl PartBuf {
    fn new(name: String) -> Self {
        Self {
            name,
            mat: String::new(),
            mesh: Vec::new(),
            uv: Vec::new(),
            has_uv: false,
            texture: None,
            material: DEFAULT_MATERIAL,
            color: [1.0; 4],
        }
    }
}

fn emit_face(part: &mut PartBuf, corners: &[Corner], vertices: &mut usize) -> Result<(), String> {
    if corners.len() < 3 {
        return Ok(());
    }
    let add = (corners.len() - 2)
        .checked_mul(3)
        .ok_or("mesh face is too large")?;
    if add > MAX_OUTPUT_VERTICES.saturating_sub(*vertices) {
        return Err(format!(
            "mesh output exceeds {MAX_OUTPUT_VERTICES} vertices"
        ));
    }
    *vertices += add;
    let first = corners[0];
    for i in 1..corners.len() - 1 {
        let tri = [first, corners[i], corners[i + 1]];
        let face = tri
            .iter()
            .any(|c| c.normal.is_none())
            .then(|| face_normal(tri[0].point, tri[1].point, tri[2].point));
        for c in tri {
            let normal = c.normal.or(face).unwrap_or([0.0, 1.0, 0.0]);
            part.mesh.push([
                c.point[0], c.point[1], c.point[2], normal[0], normal[1], normal[2], c.color[0],
                c.color[1], c.color[2], c.color[3],
            ]);
            part.uv.push(c.uv.unwrap_or([0.0, 0.0]));
            part.has_uv |= c.uv.is_some();
        }
    }
    Ok(())
}

fn finish_part(mut part: PartBuf) -> Part {
    for v in &mut part.mesh {
        for i in 0..4 {
            v[6 + i] = (v[6 + i] * part.color[i]).clamp(0.0, 1.0);
        }
    }
    let uv = if part.has_uv { part.uv } else { Vec::new() };
    Part {
        name: part.name,
        mesh: part.mesh,
        uv,
        texture: part.texture,
        material: part.material,
    }
}

// ── OBJ + MTL ───────────────────────────────────────────────────────────────

struct Mtl {
    color: [f32; 4],
    metallic: f32,
    roughness: Option<f32>,
    has_pr: bool,
    has_ks: bool,
    ks: [f32; 3],
    texture: Option<String>,
}

impl Mtl {
    fn new() -> Self {
        Self {
            color: [1.0; 4],
            metallic: 0.0,
            roughness: None,
            has_pr: false,
            has_ks: false,
            ks: [0.0; 3],
            texture: None,
        }
    }

    fn roughness(&self) -> f32 {
        let mut roughness = self.roughness.unwrap_or(DEFAULT_MATERIAL[1]);
        if !self.has_pr && self.has_ks && self.ks.into_iter().fold(0.0, f32::max) < 0.02 {
            roughness = if self.roughness.is_some() {
                roughness.max(0.90)
            } else {
                0.90
            };
        }
        roughness
    }
}

fn join_relative(dir: &str, file: &str) -> String {
    let file = file.replace('\\', "/");
    if file.starts_with('/') || file.contains(':') {
        return file;
    }
    let mut segments: Vec<&str> = Vec::new();
    for segment in dir.split('/').chain(file.split('/')) {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|s| *s != "..") {
                    segments.pop();
                } else {
                    segments.push("..");
                }
            }
            value => segments.push(value),
        }
    }
    segments.join("/")
}

fn strip_mtl_options(rest: &str) -> String {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() && tokens[i].starts_with('-') {
        let opt = tokens[i].to_ascii_lowercase();
        i += 1;
        let mut skip = match opt.as_str() {
            "-s" | "-o" | "-t" => 3,
            "-mm" => 2,
            "-bm" | "-clamp" | "-blendu" | "-blendv" | "-boost" | "-imfchan" | "-texres" => 1,
            _ => 0,
        };
        while skip > 0 && i < tokens.len() && tokens[i].parse::<f32>().is_ok() {
            i += 1;
            skip -= 1;
        }
        if skip > 0
            && i < tokens.len()
            && (tokens[i].eq_ignore_ascii_case("on") || tokens[i].eq_ignore_ascii_case("off"))
        {
            i += 1;
        }
    }
    if i >= tokens.len() {
        String::new()
    } else {
        tokens[i..].join(" ")
    }
}

struct ObjLoader<'a> {
    path: &'a Path,
    positions: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    normals: Vec<Option<[f32; 3]>>,
    texcoords: Vec<[f32; 2]>,
    materials: HashMap<String, Mtl>,
    loaded_mtls: HashSet<String>,
    saw_library: bool,
    tried_sibling: bool,
    parts: Vec<PartBuf>,
    buckets: HashMap<(String, String), usize>,
    group: String,
    mat: String,
    vertices: usize,
    faces: usize,
    corners: usize,
    saw_geometry: bool,
}

impl<'a> ObjLoader<'a> {
    fn new(path: &'a Path) -> Self {
        Self {
            path,
            positions: Vec::new(),
            colors: Vec::new(),
            normals: Vec::new(),
            texcoords: Vec::new(),
            materials: HashMap::new(),
            loaded_mtls: HashSet::new(),
            saw_library: false,
            tried_sibling: false,
            parts: Vec::new(),
            buckets: HashMap::new(),
            group: String::new(),
            mat: String::new(),
            vertices: 0,
            faces: 0,
            corners: 0,
            saw_geometry: false,
        }
    }

    fn line(&mut self, line: &str, line_no: usize) -> Result<(), String> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }
        let mut split = line.splitn(2, char::is_whitespace);
        let keyword = split.next().unwrap_or("");
        let rest = split.next().unwrap_or("").trim();
        match keyword {
            "v" => self.vertex(rest, line_no),
            "vn" => self.normal(rest, line_no),
            "vt" => self.texcoord(rest, line_no),
            "f" => self.face(rest, line_no),
            "o" | "g" => {
                self.group = rest.to_string();
                Ok(())
            }
            "usemtl" => {
                if !self.saw_library && !self.tried_sibling {
                    self.tried_sibling = true;
                    self.try_sibling()?;
                }
                self.mat = rest.to_string();
                Ok(())
            }
            "mtllib" => {
                if rest.is_empty() {
                    Ok(())
                } else {
                    self.saw_library = true;
                    self.load_mtl_library(rest)
                }
            }
            "s" | "maplib" | "usemap" | "l" | "p" | "vp" | "cstype" | "deg" | "bmat" | "step"
            | "curv" | "curv2" | "surf" | "parm" | "trim" | "hole" | "scrv" | "sp" | "end"
            | "con" | "mg" | "bevel" | "c_interp" | "d_interp" | "lod" | "shadow_obj"
            | "trace_obj" | "ctech" | "stech" => Ok(()),
            _ => Err(format!("OBJ line {line_no}: unknown statement {keyword:?}")),
        }
    }

    fn vertex(&mut self, rest: &str, line_no: usize) -> Result<(), String> {
        if self.positions.len() >= MAX_SOURCE_VERTICES {
            return Err("OBJ exceeds source vertex limit".into());
        }
        let mut values = [0.0f32; 9];
        let mut count = 0usize;
        for token in rest.split_whitespace() {
            if count == values.len() {
                return Err(format!("OBJ line {line_no}: vertex has too many values"));
            }
            values[count] =
                parse_f32(token).map_err(|err| format!("OBJ line {line_no}: vertex {err}"))?;
            count += 1;
        }
        if count < 3 {
            return Err(format!(
                "OBJ line {line_no}: vertex needs at least 3 values"
            ));
        }
        let color = match count {
            3 | 4 => [1.0, 1.0, 1.0, 1.0],
            6 => [
                values[3].clamp(0.0, 1.0),
                values[4].clamp(0.0, 1.0),
                values[5].clamp(0.0, 1.0),
                1.0,
            ],
            7 => [
                values[3].clamp(0.0, 1.0),
                values[4].clamp(0.0, 1.0),
                values[5].clamp(0.0, 1.0),
                values[6].clamp(0.0, 1.0),
            ],
            8 => [
                values[4].clamp(0.0, 1.0),
                values[5].clamp(0.0, 1.0),
                values[6].clamp(0.0, 1.0),
                values[7].clamp(0.0, 1.0),
            ],
            _ => {
                return Err(format!(
                    "OBJ line {line_no}: vertex has invalid value count {count}"
                ));
            }
        };
        self.positions.push([values[0], values[1], values[2]]);
        self.colors.push(color);
        self.saw_geometry = true;
        Ok(())
    }

    fn normal(&mut self, rest: &str, line_no: usize) -> Result<(), String> {
        if self.normals.len() >= MAX_SOURCE_VERTICES {
            return Err("OBJ exceeds source normal limit".into());
        }
        let mut values = [0.0f32; 3];
        let mut count = 0usize;
        for token in rest.split_whitespace() {
            if count == 3 {
                return Err(format!("OBJ line {line_no}: normal needs 3 values"));
            }
            values[count] =
                parse_f32(token).map_err(|err| format!("OBJ line {line_no}: normal {err}"))?;
            count += 1;
        }
        if count != 3 {
            return Err(format!("OBJ line {line_no}: normal needs 3 values"));
        }
        self.normals.push(unit_f32(values));
        Ok(())
    }

    fn texcoord(&mut self, rest: &str, line_no: usize) -> Result<(), String> {
        if self.texcoords.len() >= MAX_SOURCE_VERTICES {
            return Err("OBJ exceeds source texcoord limit".into());
        }
        let mut values = [0.0f32; 3];
        let mut count = 0usize;
        for token in rest.split_whitespace() {
            if count == 3 {
                return Err(format!("OBJ line {line_no}: texcoord has too many values"));
            }
            values[count] =
                parse_f32(token).map_err(|err| format!("OBJ line {line_no}: texcoord {err}"))?;
            count += 1;
        }
        if count == 0 {
            return Err(format!("OBJ line {line_no}: texcoord needs a value"));
        }
        let uv = if count >= 2 {
            [values[0], 1.0 - values[1]]
        } else {
            [0.0, 0.0]
        };
        self.texcoords.push(uv);
        Ok(())
    }

    fn face(&mut self, rest: &str, line_no: usize) -> Result<(), String> {
        self.saw_geometry = true;
        if self.faces >= MAX_FACES {
            return Err(format!("OBJ exceeds {MAX_FACES} faces"));
        }
        self.faces += 1;
        let mut corners = Vec::new();
        for token in rest.split_whitespace() {
            if corners.len() >= MAX_OUTPUT_VERTICES / 3 + 2 {
                return Err(format!("OBJ line {line_no}: face is too large"));
            }
            corners.push(self.corner(token, line_no)?);
        }
        if corners.len() < 3 {
            return Err(format!(
                "OBJ line {line_no}: face needs at least 3 vertices"
            ));
        }
        self.corners = self.corners.saturating_add(corners.len());
        if self.corners > MAX_CORNERS {
            return Err(format!("OBJ exceeds {MAX_CORNERS} face corners"));
        }
        let key = (self.group.clone(), self.mat.clone());
        let existing = self.buckets.get(&key).copied();
        let part_index = match existing {
            Some(index) => index,
            None => {
                if self.parts.len() >= MAX_PARTS {
                    return Err(format!("OBJ exceeds {MAX_PARTS} parts"));
                }
                let name = if !self.group.trim().is_empty() {
                    self.group.trim().to_string()
                } else if !self.mat.trim().is_empty() {
                    self.mat.trim().to_string()
                } else {
                    format!("Part_{}", self.parts.len())
                };
                let mut part = PartBuf::new(name);
                part.mat = self.mat.clone();
                self.parts.push(part);
                let index = self.parts.len() - 1;
                self.buckets.insert(key, index);
                index
            }
        };
        let mut corners_out = Vec::with_capacity(corners.len());
        for (vertex, texcoord, normal) in corners {
            let uv = texcoord.map(|index| self.texcoords[index]);
            let normal = normal.and_then(|index| self.normals.get(index).copied().flatten());
            corners_out.push(Corner {
                point: self.positions[vertex],
                normal,
                uv,
                color: self.colors[vertex],
            });
        }
        emit_face(
            &mut self.parts[part_index],
            &corners_out,
            &mut self.vertices,
        )
    }

    fn corner(
        &self,
        token: &str,
        line_no: usize,
    ) -> Result<(usize, Option<usize>, Option<usize>), String> {
        let mut parts = token.split('/');
        let vertex = parts.next().unwrap_or("");
        let texcoord = parts.next();
        let normal = parts.next();
        if parts.next().is_some() || vertex.is_empty() {
            return Err(format!("OBJ line {line_no}: invalid face corner {token:?}"));
        }
        let vertex = resolve_index(vertex, self.positions.len(), "vertex", line_no)?;
        let texcoord = match texcoord {
            None => None,
            Some("") => {
                if normal.is_none() || normal == Some("") {
                    return Err(format!("OBJ line {line_no}: invalid face corner {token:?}"));
                }
                None
            }
            Some(value) => Some(resolve_index(
                value,
                self.texcoords.len(),
                "texcoord",
                line_no,
            )?),
        };
        let normal = match normal {
            None => None,
            Some("") => {
                return Err(format!("OBJ line {line_no}: invalid face corner {token:?}"));
            }
            Some(value) => Some(resolve_index(value, self.normals.len(), "normal", line_no)?),
        };
        Ok((vertex, texcoord, normal))
    }

    fn try_sibling(&mut self) -> Result<(), String> {
        let Some(name) = self.path.file_name().and_then(|n| n.to_str()) else {
            return Ok(());
        };
        let sibling = Path::new(name).with_extension("mtl");
        let Some(sibling) = sibling.to_str() else {
            return Ok(());
        };
        let Ok(bytes) = super::sidecar(self.path, sibling) else {
            return Ok(());
        };
        self.parse_mtl(&bytes, sibling)
    }

    fn load_mtl_library(&mut self, rest: &str) -> Result<(), String> {
        match super::sidecar(self.path, rest) {
            Ok(bytes) => return self.parse_mtl(&bytes, rest),
            Err(err) if rest.split_whitespace().count() <= 1 => return Err(err),
            Err(_) => {}
        }
        for token in rest.split_whitespace() {
            let bytes = super::sidecar(self.path, token)?;
            self.parse_mtl(&bytes, token)?;
        }
        Ok(())
    }

    fn parse_mtl(&mut self, bytes: &[u8], relative: &str) -> Result<(), String> {
        if !self.loaded_mtls.insert(relative.to_string()) {
            return Ok(());
        }
        let text =
            std::str::from_utf8(bytes).map_err(|_| format!("MTL {relative}: not valid UTF-8"))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let normalized = relative.replace('\\', "/");
        let dir = Path::new(&normalized)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("");
        let mut current: Option<String> = None;
        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut split = line.splitn(2, char::is_whitespace);
            let keyword = split.next().unwrap_or("").to_ascii_lowercase();
            let rest = split.next().unwrap_or("").trim();
            if keyword == "newmtl" {
                if !rest.is_empty() {
                    if !self.materials.contains_key(rest) {
                        if self.materials.len() >= MAX_MATERIALS {
                            return Err(format!("MTL {relative}: exceeds material limit"));
                        }
                        self.materials.insert(rest.to_string(), Mtl::new());
                    }
                    current = Some(rest.to_string());
                }
                continue;
            }
            let Some(name) = current.as_deref() else {
                continue;
            };
            let Some(mat) = self.materials.get_mut(name) else {
                continue;
            };
            match keyword.as_str() {
                "kd" => {
                    let values = mtl_floats(rest, 3, "Kd", relative, line_no)?;
                    for i in 0..3 {
                        mat.color[i] = values[i];
                    }
                }
                "d" => {
                    let value = mtl_floats(rest, 1, "d", relative, line_no)?[0];
                    mat.color[3] = value.clamp(0.0, 1.0);
                }
                "tr" => {
                    let value = mtl_floats(rest, 1, "Tr", relative, line_no)?[0];
                    mat.color[3] = (1.0 - value).clamp(0.0, 1.0);
                }
                "ks" => {
                    let values = mtl_floats(rest, 3, "Ks", relative, line_no)?;
                    mat.ks = [values[0], values[1], values[2]];
                    mat.has_ks = true;
                }
                "pm" => {
                    let value = mtl_floats(rest, 1, "Pm", relative, line_no)?[0];
                    mat.metallic = value.clamp(0.0, 1.0);
                }
                "pr" => {
                    let value = mtl_floats(rest, 1, "Pr", relative, line_no)?[0];
                    mat.roughness = Some(value.clamp(0.04, 1.0));
                    mat.has_pr = true;
                }
                "ns" => {
                    if !mat.has_pr {
                        let value = mtl_floats(rest, 1, "Ns", relative, line_no)?[0];
                        mat.roughness =
                            Some((2.0 / (value.max(0.0) + 2.0)).powf(0.25).clamp(0.06, 1.0));
                    }
                }
                "map_kd" => {
                    let path = strip_mtl_options(rest);
                    let path = path.trim().trim_matches('"');
                    if !path.is_empty() {
                        mat.texture = Some(join_relative(dir, path));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn mtl_floats(
    rest: &str,
    count: usize,
    what: &str,
    file: &str,
    line_no: usize,
) -> Result<Vec<f32>, String> {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.len() < count {
        return Err(format!(
            "MTL {file} line {line_no}: {what} needs {count} values"
        ));
    }
    let mut values = Vec::with_capacity(count);
    for token in &tokens[..count] {
        values.push(
            parse_f32(token).map_err(|err| format!("MTL {file} line {line_no}: {what} {err}"))?,
        );
    }
    Ok(values)
}

fn resolve_index(token: &str, count: usize, what: &str, line_no: usize) -> Result<usize, String> {
    let raw: i64 = token
        .parse()
        .map_err(|_| format!("OBJ line {line_no}: invalid {what} index {token:?}"))?;
    if raw == 0 {
        return Err(format!("OBJ line {line_no}: {what} index must not be 0"));
    }
    let index = if raw > 0 {
        usize::try_from(raw - 1)
            .map_err(|_| format!("OBJ line {line_no}: {what} index {raw} out of range"))?
    } else {
        let resolved = count as i128 + raw as i128;
        if resolved < 0 {
            return Err(format!(
                "OBJ line {line_no}: {what} index {raw} out of range"
            ));
        }
        resolved as usize
    };
    if index >= count {
        return Err(format!(
            "OBJ line {line_no}: {what} index {raw} out of range"
        ));
    }
    Ok(index)
}

pub(super) fn obj_parts(bytes: &[u8], path: &Path) -> Result<Vec<Part>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "OBJ is not valid UTF-8".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut loader = ObjLoader::new(path);
    let mut pending: Option<String> = None;
    let mut last_line = 0usize;
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        last_line = line_no;
        let trimmed = raw.split('#').next().unwrap_or("").trim();
        let continued = trimmed.ends_with('\\');
        let body = if continued {
            &trimmed[..trimmed.len() - 1]
        } else {
            trimmed
        };
        if let Some(mut buffer) = pending.take() {
            buffer.push(' ');
            buffer.push_str(body.trim_end());
            if continued {
                pending = Some(buffer);
            } else {
                loader.line(&buffer, line_no)?;
            }
        } else if continued {
            pending = Some(body.trim_end().to_string());
        } else {
            loader.line(body, line_no)?;
        }
    }
    if let Some(logical) = pending {
        loader.line(&logical, last_line)?;
    }
    if !loader.saw_geometry {
        return Err("OBJ contains no geometry".to_string());
    }
    let ObjLoader {
        parts,
        materials,
        path,
        ..
    } = loader;
    let mut cache: HashMap<String, Arc<image::RgbaImage>> = HashMap::new();
    let mut cache_bytes = 0usize;
    let mut out = Vec::with_capacity(parts.len());
    for mut part in parts {
        if part.mesh.is_empty() {
            continue;
        }
        if let Some(material) = materials.get(&part.mat) {
            part.color = material.color;
            part.material = [
                material.metallic,
                material.roughness(),
                DEFAULT_MATERIAL[2],
                DEFAULT_MATERIAL[3],
            ];
            if let Some(texture) = &material.texture {
                let image = if let Some(image) = cache.get(texture).cloned() {
                    image
                } else {
                    let bytes = super::sidecar(path, texture)?;
                    let image = super::decode(&bytes)?;
                    cache_bytes += image.len();
                    if cache_bytes > MAX_TEXTURE_BYTES {
                        return Err("OBJ texture memory limit exceeded".into());
                    }
                    cache.insert(texture.clone(), image.clone());
                    image
                };
                part.texture = Some(image);
            }
        }
        out.push(finish_part(part));
    }
    Ok(out)
}

// ── Embedded IMSH1 ──────────────────────────────────────────────────────────

fn json_finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn json_int(value: &Value) -> Option<i64> {
    let number = value.as_number()?;
    if let Some(value) = number.as_i64() {
        return Some(value);
    }
    if let Some(value) = number.as_u64() {
        return Some(i64::try_from(value).unwrap_or(i64::MAX));
    }
    let value = number.as_f64()?;
    if !value.is_finite() || value.fract() != 0.0 {
        return None;
    }
    if value > i64::MAX as f64 {
        Some(i64::MAX)
    } else if value < i64::MIN as f64 {
        Some(i64::MIN)
    } else {
        Some(value as i64)
    }
}

fn json_f32(value: &Value, what: &str) -> Result<f32, String> {
    let number = json_finite(value)
        .ok_or_else(|| format!("EmbeddedMeshData {what} contains a non-finite number"))?;
    let value = number as f32;
    if !value.is_finite() {
        return Err(format!(
            "EmbeddedMeshData {what} contains an out-of-range number"
        ));
    }
    Ok(value)
}

fn normalize_f64(x: f64, y: f64, z: f64) -> [f32; 3] {
    let len_sq = x * x + y * y + z * z;
    if len_sq > 1e-10 {
        let inv = len_sq.sqrt().recip();
        [(x * inv) as f32, (y * inv) as f32, (z * inv) as f32]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn parse_positions(value: Option<&Value>) -> Result<Vec<[f32; 3]>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData positions must be a list".to_string())?;
    if entries.len() > MAX_SOURCE_VERTICES * 3 {
        return Err("EmbeddedMeshData positions exceeds size limit".to_string());
    }
    if entries.len() % 3 != 0 {
        return Err("EmbeddedMeshData positions are not a multiple of 3".to_string());
    }
    let mut positions = Vec::with_capacity(entries.len() / 3);
    for chunk in entries.chunks_exact(3) {
        positions.push([
            json_f32(&chunk[0], "positions")?,
            json_f32(&chunk[1], "positions")?,
            json_f32(&chunk[2], "positions")?,
        ]);
    }
    Ok(positions)
}

fn parse_vertex_uvs(
    value: Option<&Value>,
    vertex_count: usize,
) -> Result<Option<Vec<[f32; 2]>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData uvs must be a list".to_string())?;
    if entries.len() > MAX_SOURCE_VERTICES * 2 {
        return Err("EmbeddedMeshData uvs exceeds size limit".to_string());
    }
    if entries.is_empty() {
        return Ok(None);
    }
    let mut values = Vec::with_capacity(entries.len());
    for entry in entries {
        values.push(json_f32(entry, "uvs")?);
    }
    let mut uvs = Vec::with_capacity(vertex_count);
    for i in 0..vertex_count {
        uvs.push([
            values.get(i * 2).copied().unwrap_or(0.0),
            values.get(i * 2 + 1).copied().unwrap_or(0.0),
        ]);
    }
    Ok(Some(uvs))
}

struct EmbMaterial {
    name: String,
    color: [f32; 4],
    metallic: f32,
    roughness: f32,
}

fn parse_materials(value: Option<&Value>) -> Result<Vec<EmbMaterial>, String> {
    let default = || EmbMaterial {
        name: "Material".to_string(),
        color: [1.0; 4],
        metallic: 0.0,
        roughness: 0.5,
    };
    let Some(value) = value else {
        return Ok(vec![default()]);
    };
    if value.is_null() {
        return Ok(vec![default()]);
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData materials must be a list".to_string())?;
    if entries.is_empty() {
        return Ok(vec![default()]);
    }
    if entries.len() > MAX_MATERIALS {
        return Err("EmbeddedMeshData materials exceed size limit".to_string());
    }
    let mut materials = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let material = entry
            .as_object()
            .ok_or_else(|| "EmbeddedMeshData material must be an object".to_string())?;
        let name = material
            .get("n")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Material.{index:03}"));
        let mut color = [1.0f32; 4];
        if let Some(base) = material
            .get("bc")
            .and_then(Value::as_array)
            .filter(|base| base.len() == 4)
        {
            for (slot, value) in color.iter_mut().zip(base) {
                *slot = json_finite(value).unwrap_or(1.0).clamp(0.0, 1.0) as f32;
            }
        }
        let metallic = material
            .get("mt")
            .and_then(json_finite)
            .unwrap_or(0.0)
            .clamp(0.0, 1.0) as f32;
        let roughness = material
            .get("rg")
            .and_then(json_finite)
            .unwrap_or(0.5)
            .clamp(0.04, 1.0) as f32;
        materials.push(EmbMaterial {
            name,
            color,
            metallic,
            roughness,
        });
    }
    Ok(materials)
}

fn parse_part_names(value: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData parts must be a list".to_string())?;
    if entries.len() > MAX_PARTS {
        return Err("EmbeddedMeshData parts exceed size limit".to_string());
    }
    let mut names = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry
            .as_str()
            .ok_or_else(|| "EmbeddedMeshData part name must be a string".to_string())?;
        names.push(name.to_string());
    }
    Ok(names)
}

fn parse_face_uvs(value: Option<&Value>, corners: usize) -> Result<Option<Vec<[f32; 2]>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData face UVs must be a list".to_string())?;
    let limit = corners.saturating_mul(2).saturating_add(1024);
    if entries.len() > limit {
        return Err("EmbeddedMeshData face UVs exceeds size limit".to_string());
    }
    let mut values = Vec::with_capacity(entries.len());
    for entry in entries {
        values.push(json_f32(entry, "face UVs")?);
    }
    let mut uvs = Vec::with_capacity(values.len() / 2);
    for chunk in values.chunks_exact(2) {
        uvs.push([chunk[0], chunk[1]]);
    }
    Ok(Some(uvs))
}

fn parse_face_normals(
    value: Option<&Value>,
    corners: usize,
) -> Result<Option<Vec<[f32; 3]>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData face normals must be a list".to_string())?;
    if entries.len() != corners.saturating_mul(3) {
        return Ok(None);
    }
    let mut normals = Vec::with_capacity(corners);
    for chunk in entries.chunks_exact(3) {
        let x = json_finite(&chunk[0]).ok_or_else(|| {
            "EmbeddedMeshData face normals contains a non-finite number".to_string()
        })?;
        let y = json_finite(&chunk[1]).ok_or_else(|| {
            "EmbeddedMeshData face normals contains a non-finite number".to_string()
        })?;
        let z = json_finite(&chunk[2]).ok_or_else(|| {
            "EmbeddedMeshData face normals contains a non-finite number".to_string()
        })?;
        normals.push(normalize_f64(x, y, z));
    }
    Ok(Some(normals))
}

fn get_array<'a>(object: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a Vec<Value>> {
    object.get(key).and_then(Value::as_array)
}

fn inflate_gzip(raw: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if raw.len() > MAX_EMBEDDED_SOURCE {
        return Err("EmbeddedMeshData exceeds source size limit".into());
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(raw)
        .take(MAX_EMBEDDED_DECODED as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|err| format!("EmbeddedMeshData gzip: {err}"))?;
    if out.len() > MAX_EMBEDDED_DECODED {
        return Err("EmbeddedMeshData exceeds decompressed size limit".into());
    }
    Ok(out)
}

fn inflate_zlib(raw: &[u8]) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    if raw.len() > MAX_EMBEDDED_SOURCE {
        return Err("EmbeddedMeshData exceeds source size limit".into());
    }
    let mut out = Vec::new();
    if flate2::read::ZlibDecoder::new(raw)
        .take(MAX_EMBEDDED_DECODED as u64 + 1)
        .read_to_end(&mut out)
        .is_err()
    {
        return Ok(None);
    }
    if out.len() > MAX_EMBEDDED_DECODED {
        return Err("EmbeddedMeshData exceeds decompressed size limit".into());
    }
    Ok(Some(out))
}

pub(super) fn embedded_text(data: &str) -> Result<String, String> {
    if data.len() > MAX_EMBEDDED_SOURCE {
        return Err("EmbeddedMeshData exceeds source size limit".to_string());
    }
    let text = data.strip_prefix('\u{feff}').unwrap_or(data).trim();
    let text = text.strip_prefix("IMSH1:").map(str::trim).unwrap_or(text);
    if text.is_empty() {
        return Err("EmbeddedMeshData is empty".to_string());
    }
    if !(text.starts_with('{') || text.starts_with('[')) {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if !compact.is_empty() && compact.len() % 4 == 0 {
            if let Ok(raw) = STANDARD.decode(compact.as_bytes()) {
                let raw = if raw.starts_with(&[0x1f, 0x8b]) {
                    inflate_gzip(&raw)?
                } else {
                    inflate_zlib(&raw)?.unwrap_or(raw)
                };
                if raw.len() > MAX_EMBEDDED_DECODED {
                    return Err("EmbeddedMeshData exceeds decoded size limit".to_string());
                }
                if let Ok(candidate) = std::str::from_utf8(&raw) {
                    let candidate = candidate
                        .strip_prefix('\u{feff}')
                        .unwrap_or(candidate)
                        .trim();
                    let candidate = candidate
                        .strip_prefix("IMSH1:")
                        .map(str::trim)
                        .unwrap_or(candidate);
                    if candidate.starts_with('{') || candidate.starts_with('[') {
                        if candidate.len() > MAX_EMBEDDED_DECODED {
                            return Err("EmbeddedMeshData exceeds decoded size limit".to_string());
                        }
                        return Ok(candidate.to_string());
                    }
                }
            }
        }
    }
    if text.len() > MAX_EMBEDDED_DECODED {
        return Err("EmbeddedMeshData exceeds decoded size limit".to_string());
    }
    Ok(text.to_string())
}

pub(super) fn embedded_parts(data: &str) -> Result<Vec<Part>, String> {
    embedded_indexed(data, None)
}

pub(super) fn embedded_indexed(
    data: &str,
    mut output: Option<&mut super::pmx::custom::Deform>,
) -> Result<Vec<Part>, String> {
    let mut mapping = BTreeMap::new();
    let text = embedded_text(data)?;
    let value: Value =
        serde_json::from_str(&text).map_err(|err| format!("EmbeddedMeshData JSON: {err}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "EmbeddedMeshData must be a JSON object".to_string())?;

    let positions = parse_positions(object.get("p"))?;
    let vertex_uvs = parse_vertex_uvs(object.get("u"), positions.len())?;
    let materials = parse_materials(object.get("m"))?;
    let part_names = parse_part_names(object.get("pt"))?;

    let empty: &[Value] = &[];
    let raw_faces: &[Value] = match object.get("f") {
        None => empty,
        Some(value) if value.is_null() => empty,
        Some(value) => value
            .as_array()
            .ok_or_else(|| "EmbeddedMeshData faces must be a list".to_string())?
            .as_slice(),
    };
    if raw_faces.len() > MAX_FACES {
        return Err("EmbeddedMeshData faces exceed size limit".to_string());
    }
    let face_materials = get_array(object, "fm");
    let face_parts = get_array(object, "fp");
    let face_uvs = get_array(object, "fu");
    let face_normals = get_array(object, "fn");

    if let Some(value) = object.get("le") {
        if !value.is_null() {
            let entries = value
                .as_array()
                .ok_or_else(|| "EmbeddedMeshData loose edges must be a list".to_string())?;
            if entries.len() > MAX_CORNERS * 2 {
                return Err("EmbeddedMeshData loose edges exceed size limit".to_string());
            }
        }
    }

    let mut parts: BTreeMap<(usize, usize), PartBuf> = BTreeMap::new();
    let mut vertices = 0usize;
    let mut corner_count = 0usize;
    for (face_index, entry) in raw_faces.iter().enumerate() {
        let Some(corners) = entry.as_array() else {
            continue;
        };
        if corners.len() < 3 {
            continue;
        }
        let mut indices = Vec::with_capacity(corners.len());
        let mut valid = true;
        for value in corners {
            let Some(index) = json_int(value).and_then(|index| usize::try_from(index).ok()) else {
                valid = false;
                break;
            };
            if index >= positions.len() {
                valid = false;
                break;
            }
            indices.push(index);
        }
        if !valid {
            continue;
        }
        corner_count = corner_count.saturating_add(indices.len());
        if corner_count > MAX_CORNERS {
            return Err("EmbeddedMeshData face corners exceed size limit".to_string());
        }
        let fuvs = parse_face_uvs(
            face_uvs.and_then(|array| array.get(face_index)),
            indices.len(),
        )?;
        let normals = parse_face_normals(
            face_normals.and_then(|array| array.get(face_index)),
            indices.len(),
        )?;
        let material_index = face_materials
            .and_then(|array| array.get(face_index))
            .and_then(json_int)
            .unwrap_or(0)
            .clamp(0, materials.len() as i64 - 1) as usize;
        let part_index = if part_names.is_empty() {
            0
        } else {
            face_parts
                .and_then(|array| array.get(face_index))
                .and_then(json_int)
                .unwrap_or(0)
                .clamp(0, part_names.len() as i64 - 1) as usize
        };
        let key = (part_index, material_index);
        if !parts.contains_key(&key) {
            if parts.len() >= MAX_PARTS {
                return Err("EmbeddedMeshData parts exceed size limit".to_string());
            }
            let material = &materials[material_index];
            let name = match part_names.get(part_index) {
                Some(name) if !name.trim().is_empty() => name.clone(),
                Some(_) => format!("Part_{part_index}"),
                None => material.name.clone(),
            };
            let mut part = PartBuf::new(name);
            part.color = material.color;
            part.material = [
                material.metallic,
                material.roughness,
                DEFAULT_MATERIAL[2],
                DEFAULT_MATERIAL[3],
            ];
            parts.insert(key, part);
        }
        let corners: Vec<Corner> = indices
            .iter()
            .enumerate()
            .map(|(k, &vi)| Corner {
                point: positions[vi],
                normal: normals.as_ref().map(|normals| normals[k]),
                uv: fuvs
                    .as_ref()
                    .and_then(|uvs| uvs.get(k).copied())
                    .or_else(|| vertex_uvs.as_ref().map(|uvs| uvs[vi])),
                color: [1.0; 4],
            })
            .collect();
        let part = parts.get_mut(&key).unwrap();
        emit_face(part, &corners, &mut vertices)?;
        if output.is_some() {
            let ids = mapping.entry(key).or_insert_with(Vec::new);
            for pair in indices[1..].windows(2) {
                ids.extend([indices[0], pair[0], pair[1]]);
            }
        }
    }
    if let Some(out) = output.take() {
        out.points = positions;
        out.indices = mapping.into_values().collect();
    }
    Ok(parts
        .into_values()
        .filter(|part| !part.mesh.is_empty())
        .map(finish_part)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::Vertex;
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    fn pos(vertex: &Vertex) -> [f32; 3] {
        [vertex[0], vertex[1], vertex[2]]
    }

    fn normal(vertex: &Vertex) -> [f32; 3] {
        [vertex[3], vertex[4], vertex[5]]
    }

    fn color(vertex: &Vertex) -> [f32; 4] {
        [vertex[6], vertex[7], vertex[8], vertex[9]]
    }

    fn obj(bytes: &[u8]) -> Result<Mesh, String> {
        let mut parts = obj_parts(bytes, Path::new("model.obj"))?;
        Ok(parts.remove(0).mesh)
    }

    fn png_1x1() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn obj_loads_quads_colors_and_normals() {
        let source = b"\
# quad with per-vertex colors
v 0 0 0 1 0 0 1
v 1 0 0 0 1 0 0.5
v 1 1 0 0 0 1 1
v 0 1 0 0.25 0.5 0.75 1
vn 0 0 2
f 1//1 2//1 3//1 4//1
";
        let mesh = obj(source).unwrap();
        assert_eq!(mesh.len(), 6);
        assert_eq!(pos(&mesh[0]), [0.0, 0.0, 0.0]);
        assert_eq!(pos(&mesh[1]), [1.0, 0.0, 0.0]);
        assert_eq!(pos(&mesh[2]), [1.0, 1.0, 0.0]);
        assert_eq!(color(&mesh[0]), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(color(&mesh[1]), [0.0, 1.0, 0.0, 0.5]);
        assert_eq!(color(&mesh[2]), [0.0, 0.0, 1.0, 1.0]);
        assert!(close(normal(&mesh[0])[2], 1.0));
        assert!(close(normal(&mesh[0])[0], 0.0));
        assert_eq!(pos(&mesh[3]), [0.0, 0.0, 0.0]);
        assert_eq!(pos(&mesh[4]), [1.0, 1.0, 0.0]);
        assert_eq!(pos(&mesh[5]), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn obj_triangulates_negative_indices_and_computes_normals() {
        let source = b"v 0 0 0\nv 2 0 0\nv 2 3 0\nv 0 3 0\nf -4 -3 -2 -1\n";
        let mesh = obj(source).unwrap();
        assert_eq!(mesh.len(), 6);
        assert_eq!(pos(&mesh[0]), [0.0, 0.0, 0.0]);
        assert_eq!(pos(&mesh[2]), [2.0, 3.0, 0.0]);
        assert_eq!(pos(&mesh[4]), [2.0, 3.0, 0.0]);
        assert_eq!(pos(&mesh[5]), [0.0, 3.0, 0.0]);
        assert_eq!(color(&mesh[0]), [1.0, 1.0, 1.0, 1.0]);
        assert!(close(normal(&mesh[0])[2], 1.0));
    }

    #[test]
    fn obj_rejects_invalid_and_bounds_output() {
        assert!(obj(b"").is_err());
        assert!(obj(b"not an obj\n").is_err());
        assert!(obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 4\n").is_err());
        assert!(obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 0\n").is_err());
        assert!(obj(b"v NaN 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").is_err());
        assert!(obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3 4 5 6 7 8 9\n").is_err());
        assert!(obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1/ 2 3\n").is_err());

        let corners = MAX_OUTPUT_VERTICES / 3 + 3;
        let mut big = String::from("v 0 0 0\nv 1 0 0\nv 0 1 0\nf");
        for _ in 0..corners {
            big.push_str(" 1");
        }
        assert!(obj(big.as_bytes()).is_err());
    }

    #[test]
    fn obj_groups_mtl_texture_and_uvs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let obj_path = root.join("model.obj");
        std::fs::write(root.join("tex.png"), png_1x1()).unwrap();
        std::fs::write(
            root.join("model.mtl"),
            "newmtl BodyMat\nKd 0.8 0.2 0.1\nd 0.5\nPm 0.3\nPr 0.4\nmap_Kd tex.png\n\
             newmtl ArmMat\nKd 0.1 0.2 0.8\nKs 0 0 0\n",
        )
        .unwrap();
        let source = "\
mtllib model.mtl
v 0 0 0
v 1 0 0
v 0 1 0
vt 0.25 0.75
vt 0.5 0.25
vt 0.75 0.5
g Body
usemtl BodyMat
f 1/1 2/2 3/3
g Arm
usemtl ArmMat
f 1/1 2/2 3/3
";
        let parts = obj_parts(source.as_bytes(), &obj_path).unwrap();
        assert_eq!(parts.len(), 2);
        let body = &parts[0];
        assert_eq!(body.name, "Body");
        assert_eq!(body.mesh.len(), 3);
        assert_eq!(body.uv, vec![[0.25, 0.25], [0.5, 0.75], [0.75, 0.5]]);
        assert!(body.texture.is_some());
        assert!(close(body.material[0], 0.3) && close(body.material[1], 0.4));
        assert!(close(color(&body.mesh[0])[0], 0.8));
        assert!(close(color(&body.mesh[0])[1], 0.2));
        assert!(close(color(&body.mesh[0])[2], 0.1));
        assert!(close(color(&body.mesh[0])[3], 0.5));
        let arm = &parts[1];
        assert_eq!(arm.name, "Arm");
        assert!(arm.texture.is_none());
        assert!(close(arm.material[1], 0.9));
        assert!(close(color(&arm.mesh[0])[2], 0.8));
    }

    #[test]
    fn obj_rejects_sidecar_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let obj_path = root.join("model.obj");
        let source = "mtllib ../secret.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        assert!(obj_parts(source.as_bytes(), &obj_path).is_err());
        std::fs::write(root.join("model.mtl"), "newmtl M\nmap_Kd ../secret.png\n").unwrap();
        let source = "mtllib model.mtl\nusemtl M\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        assert!(obj_parts(source.as_bytes(), &obj_path).is_err());
    }

    #[test]
    fn embedded_decodes_groups_materials_uvs_and_normals() {
        let data = serde_json::json!({
            "p": [0, 0, 0, 2, 0, 0, 2, 2, 0, 0, 2, 0],
            "u": [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8],
            "pt": ["Body", "Arm"],
            "m": [
                {"n": "BodyMat", "bc": [0.25, 0.5, 0.75, 0.5], "mt": 0.2, "rg": 0.3, "ng": {"nodes": []}},
                {"n": "ArmMat", "bc": [2.0, -1.0, 0.0, 1.0], "mt": 0.1, "rg": 0.7}
            ],
            "f": [[0, 1, 2, 3], [0, 1, 99], [0, 1], [0, 1, 2]],
            "fm": [1, 0, 0, 0],
            "fp": [1, 0, 0, 0],
            "fu": [[0, 0, 1, 0, 0, 1, 1, 1], null, null, [0.5, 0.5, 0.25, 0.25, 0.125, 0.125]],
            "fn": [
                [0, 0, 5, 0, 0, 5, 0, 0, 5, 0, 0, 5],
                null,
                null,
                [0, 0, 0, 0, 0, 0, 0, 0, 0]
            ]
        });
        let parts = embedded_parts(&format!("IMSH1:{data}")).unwrap();
        assert_eq!(parts.len(), 2);
        let body = &parts[0];
        assert_eq!(body.name, "Body");
        assert_eq!(body.mesh.len(), 3);
        assert_eq!(body.uv, vec![[0.5, 0.5], [0.25, 0.25], [0.125, 0.125]]);
        assert!(close(body.material[0], 0.2) && close(body.material[1], 0.3));
        assert_eq!(color(&body.mesh[0]), [0.25, 0.5, 0.75, 0.5]);
        assert_eq!(normal(&body.mesh[0]), [0.0, 1.0, 0.0]);
        let arm = &parts[1];
        assert_eq!(arm.name, "Arm");
        assert_eq!(arm.mesh.len(), 6);
        assert_eq!(arm.uv.len(), 6);
        assert_eq!(arm.uv[0], [0.0, 0.0]);
        assert_eq!(arm.uv[1], [1.0, 0.0]);
        assert!(close(arm.material[0], 0.1) && close(arm.material[1], 0.7));
        assert_eq!(color(&arm.mesh[0]), [1.0, 0.0, 0.0, 1.0]);
        assert!(close(normal(&arm.mesh[0])[2], 1.0));
    }

    #[test]
    fn embedded_accepts_raw_json_and_compressed_base64() {
        let data = r#"{"p":[0,0,0,1,0,0,0,1,0],"f":[[0,1,2]]}"#;
        let parts = embedded_parts(data).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name, "Material");
        assert_eq!(parts[0].mesh.len(), 3);
        assert_eq!(color(&parts[0].mesh[0]), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(normal(&parts[0].mesh[0]), [0.0, 0.0, 1.0]);

        use flate2::{Compression, write::GzEncoder, write::ZlibEncoder};
        use std::io::Write;
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(data.as_bytes()).unwrap();
        let gz = gz.finish().unwrap();
        let encoded = STANDARD.encode(&gz);
        assert_eq!(
            embedded_parts(&format!("IMSH1:{encoded}")).unwrap()[0]
                .mesh
                .len(),
            3
        );
        let mut zl = ZlibEncoder::new(Vec::new(), Compression::default());
        zl.write_all(data.as_bytes()).unwrap();
        let zl = zl.finish().unwrap();
        assert_eq!(
            embedded_parts(&STANDARD.encode(&zl)).unwrap()[0].mesh.len(),
            3
        );
    }

    #[test]
    fn embedded_rejects_invalid_geometry_and_bounds_output() {
        assert!(embedded_parts("").is_err());
        assert!(embedded_parts("IMSH1: {broken").is_err());
        assert!(embedded_parts("[]").is_err());
        assert!(embedded_parts(r#"{"p":[0,0],"f":[]}"#).is_err());
        assert!(embedded_parts(r#"{"p":[0,0,true],"f":[]}"#).is_err());
        assert!(embedded_parts(r#"{"p":[0,0,0],"f":"bad"}"#).is_err());
        assert!(embedded_parts(r#"{"p":[0,0,0,1,0,0,0,1,0],"f":[[0,1,2]],"fu":[["x"]]}"#).is_err());

        let corners = MAX_OUTPUT_VERTICES / 3 + 3;
        let mut json = String::from(r#"{"p":[0,0,0,1,0,0,0,1,0],"f":[[1"#);
        for _ in 1..corners {
            json.push_str(",1");
        }
        json.push_str("]]}");
        assert!(embedded_parts(&json).is_err());
    }
}
