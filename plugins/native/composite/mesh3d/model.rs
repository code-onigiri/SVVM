use super::Mesh;
use serde_json::Value;

const MAX_OUTPUT_VERTICES: usize = 1_000_000;
const MAX_SOURCE_VERTICES: usize = 2_000_000;
const MAX_FACES: usize = 2_000_000;
const MAX_CORNERS: usize = 8_000_000;
const MAX_MATERIALS: usize = 4096;
const MAX_PARTS: usize = 4096;
const MAX_EMBEDDED_SOURCE: usize = 32 * 1024 * 1024;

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

fn emit_triangle(
    out: &mut Mesh,
    points: [[f32; 3]; 3],
    normals: [Option<[f32; 3]>; 3],
    colors: [[f32; 4]; 3],
) -> Result<(), String> {
    if out.len() + 3 > MAX_OUTPUT_VERTICES {
        return Err(format!(
            "mesh output exceeds {MAX_OUTPUT_VERTICES} vertices"
        ));
    }
    let face = if normals[0].is_none() || normals[1].is_none() || normals[2].is_none() {
        Some(face_normal(points[0], points[1], points[2]))
    } else {
        None
    };
    for ((point, normal), color) in points.into_iter().zip(normals).zip(colors) {
        let normal = normal.or(face).unwrap_or([0.0, 1.0, 0.0]);
        out.push([
            point[0], point[1], point[2], normal[0], normal[1], normal[2], color[0], color[1],
            color[2], color[3],
        ]);
    }
    Ok(())
}

struct ObjLoader {
    positions: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    normals: Vec<Option<[f32; 3]>>,
    texcoords: usize,
    mesh: Mesh,
    saw_geometry: bool,
}

impl ObjLoader {
    fn new() -> Self {
        Self {
            positions: Vec::new(),
            colors: Vec::new(),
            normals: Vec::new(),
            texcoords: 0,
            mesh: Vec::new(),
            saw_geometry: false,
        }
    }

    fn line(&mut self, line: &str, line_no: usize) -> Result<(), String> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }
        let mut tokens = line.split_whitespace();
        let Some(keyword) = tokens.next() else {
            return Ok(());
        };
        match keyword {
            "v" => self.vertex(tokens, line_no),
            "vn" => self.normal(tokens, line_no),
            "vt" => self.texcoord(tokens, line_no),
            "f" => self.face(tokens, line_no),
            "o" | "g" | "s" | "mtllib" | "usemtl" | "maplib" | "usemap" | "l" | "p" | "vp"
            | "cstype" | "deg" | "bmat" | "step" | "curv" | "curv2" | "surf" | "parm" | "trim"
            | "hole" | "scrv" | "sp" | "end" | "con" | "mg" | "bevel" | "c_interp" | "d_interp"
            | "lod" | "shadow_obj" | "trace_obj" | "ctech" | "stech" => Ok(()),
            _ => Err(format!("OBJ line {line_no}: unknown statement {keyword:?}")),
        }
    }

    fn vertex(
        &mut self,
        tokens: std::str::SplitWhitespace<'_>,
        line_no: usize,
    ) -> Result<(), String> {
        let mut values = [0.0f32; 9];
        let mut count = 0usize;
        for token in tokens {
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

    fn normal(
        &mut self,
        tokens: std::str::SplitWhitespace<'_>,
        line_no: usize,
    ) -> Result<(), String> {
        let mut values = [0.0f32; 3];
        let mut count = 0usize;
        for token in tokens {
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

    fn texcoord(
        &mut self,
        tokens: std::str::SplitWhitespace<'_>,
        line_no: usize,
    ) -> Result<(), String> {
        let mut count = 0usize;
        for token in tokens {
            if count == 3 {
                return Err(format!("OBJ line {line_no}: texcoord has too many values"));
            }
            parse_f32(token).map_err(|err| format!("OBJ line {line_no}: texcoord {err}"))?;
            count += 1;
        }
        if count == 0 {
            return Err(format!("OBJ line {line_no}: texcoord needs a value"));
        }
        self.texcoords += 1;
        Ok(())
    }

    fn face(
        &mut self,
        tokens: std::str::SplitWhitespace<'_>,
        line_no: usize,
    ) -> Result<(), String> {
        self.saw_geometry = true;
        let mut corners = Vec::new();
        for token in tokens {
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
        let triangles = corners.len() - 2;
        let add = triangles
            .checked_mul(3)
            .ok_or_else(|| format!("OBJ line {line_no}: face is too large"))?;
        if add > MAX_OUTPUT_VERTICES.saturating_sub(self.mesh.len()) {
            return Err(format!("OBJ output exceeds {MAX_OUTPUT_VERTICES} vertices"));
        }
        let first = corners[0];
        let p0 = self.positions[first.0];
        let c0 = self.colors[first.0];
        let n0 = first
            .1
            .and_then(|index| self.normals.get(index).copied().flatten());
        for i in 1..corners.len() - 1 {
            let second = corners[i];
            let third = corners[i + 1];
            let p1 = self.positions[second.0];
            let p2 = self.positions[third.0];
            let n1 = second
                .1
                .and_then(|index| self.normals.get(index).copied().flatten());
            let n2 = third
                .1
                .and_then(|index| self.normals.get(index).copied().flatten());
            let colors = [c0, self.colors[second.0], self.colors[third.0]];
            emit_triangle(&mut self.mesh, [p0, p1, p2], [n0, n1, n2], colors)?;
        }
        Ok(())
    }

    fn corner(&self, token: &str, line_no: usize) -> Result<(usize, Option<usize>), String> {
        let mut parts = token.split('/');
        let vertex = parts.next().unwrap_or("");
        let texcoord = parts.next();
        let normal = parts.next();
        if parts.next().is_some() || vertex.is_empty() {
            return Err(format!("OBJ line {line_no}: invalid face corner {token:?}"));
        }
        let vertex = resolve_index(vertex, self.positions.len(), "vertex", line_no)?;
        if let Some(value) = texcoord {
            if value.is_empty() {
                if normal.is_none() || normal == Some("") {
                    return Err(format!("OBJ line {line_no}: invalid face corner {token:?}"));
                }
            } else {
                resolve_index(value, self.texcoords, "texcoord", line_no)?;
            }
        }
        let normal = match normal {
            None => None,
            Some("") => {
                return Err(format!("OBJ line {line_no}: invalid face corner {token:?}"));
            }
            Some(value) => Some(resolve_index(value, self.normals.len(), "normal", line_no)?),
        };
        Ok((vertex, normal))
    }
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

pub(super) fn obj(bytes: &[u8]) -> Result<Mesh, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "OBJ is not valid UTF-8".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut loader = ObjLoader::new();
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
    Ok(loader.mesh)
}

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

fn validate_float_list(value: Option<&Value>, what: &str, limit: usize) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.is_null() {
        return Ok(());
    }
    let entries = value
        .as_array()
        .ok_or_else(|| format!("EmbeddedMeshData {what} must be a list"))?;
    if entries.len() > limit {
        return Err(format!("EmbeddedMeshData {what} exceeds size limit"));
    }
    for entry in entries {
        if json_finite(entry).is_none() {
            return Err(format!(
                "EmbeddedMeshData {what} contains a non-finite number"
            ));
        }
    }
    Ok(())
}

fn parse_materials(value: Option<&Value>) -> Result<Vec<[f32; 4]>, String> {
    let default = [1.0, 1.0, 1.0, 1.0];
    let Some(value) = value else {
        return Ok(vec![default]);
    };
    if value.is_null() {
        return Ok(vec![default]);
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData materials must be a list".to_string())?;
    if entries.is_empty() {
        return Ok(vec![default]);
    }
    if entries.len() > MAX_MATERIALS {
        return Err("EmbeddedMeshData materials exceed size limit".to_string());
    }
    let mut materials = Vec::with_capacity(entries.len());
    for entry in entries {
        let material = entry
            .as_object()
            .ok_or_else(|| "EmbeddedMeshData material must be an object".to_string())?;
        let mut color = default;
        if let Some(base) = material
            .get("bc")
            .and_then(Value::as_array)
            .filter(|base| base.len() == 4)
        {
            for (slot, value) in color.iter_mut().zip(base) {
                *slot = json_finite(value).unwrap_or(1.0).clamp(0.0, 1.0) as f32;
            }
        }
        materials.push(color);
    }
    Ok(materials)
}

fn validate_parts(value: Option<&Value>) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.is_null() {
        return Ok(());
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData parts must be a list".to_string())?;
    if entries.len() > MAX_PARTS {
        return Err("EmbeddedMeshData parts exceed size limit".to_string());
    }
    for entry in entries {
        if !entry.is_string() {
            return Err("EmbeddedMeshData part name must be a string".to_string());
        }
    }
    Ok(())
}

fn validate_face_uvs(value: Option<&Value>, corners: usize) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.is_null() {
        return Ok(());
    }
    let entries = value
        .as_array()
        .ok_or_else(|| "EmbeddedMeshData face UVs must be a list".to_string())?;
    let limit = corners.saturating_mul(2).saturating_add(1024);
    if entries.len() > limit {
        return Err("EmbeddedMeshData face UVs exceeds size limit".to_string());
    }
    for entry in entries {
        if json_finite(entry).is_none() {
            return Err("EmbeddedMeshData face UVs contains a non-finite number".to_string());
        }
    }
    Ok(())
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

pub(super) fn embedded(data: &str) -> Result<Mesh, String> {
    if data.len() > MAX_EMBEDDED_SOURCE {
        return Err("EmbeddedMeshData exceeds source size limit".to_string());
    }
    let text = data.strip_prefix('\u{feff}').unwrap_or(data).trim();
    let text = text.strip_prefix("IMSH1:").map(str::trim).unwrap_or(text);
    if text.is_empty() {
        return Err("EmbeddedMeshData is empty".to_string());
    }
    let value: Value =
        serde_json::from_str(text).map_err(|err| format!("EmbeddedMeshData JSON: {err}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "EmbeddedMeshData must be a JSON object".to_string())?;

    let positions = parse_positions(object.get("p"))?;
    validate_float_list(object.get("u"), "uvs", MAX_SOURCE_VERTICES * 2)?;
    let materials = parse_materials(object.get("m"))?;
    validate_parts(object.get("pt"))?;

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

    let mut mesh = Vec::new();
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
        validate_face_uvs(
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
        let color = materials[material_index];
        let triangles = indices.len() - 2;
        let add = triangles
            .checked_mul(3)
            .ok_or_else(|| "EmbeddedMeshData face is too large".to_string())?;
        if add > MAX_OUTPUT_VERTICES.saturating_sub(mesh.len()) {
            return Err(format!(
                "EmbeddedMeshData output exceeds {MAX_OUTPUT_VERTICES} vertices"
            ));
        }
        let first = indices[0];
        let p0 = positions[first];
        let n0 = normals.as_ref().map(|normals| normals[0]);
        for i in 1..indices.len() - 1 {
            let second = indices[i];
            let third = indices[i + 1];
            let p1 = positions[second];
            let p2 = positions[third];
            let n1 = normals.as_ref().map(|normals| normals[i]);
            let n2 = normals.as_ref().map(|normals| normals[i + 1]);
            emit_triangle(&mut mesh, [p0, p1, p2], [n0, n1, n2], [color; 3])?;
        }
    }
    Ok(mesh)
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
    fn embedded_decodes_imsh1_materials_normals_and_polygons() {
        let data = serde_json::json!({
            "p": [0, 0, 0, 2, 0, 0, 2, 2, 0, 0, 2, 0],
            "m": [
                {"bc": [0.25, 0.5, 0.75, 0.5]},
                {"bc": [2.0, -1.0, 0.0, 1.0]}
            ],
            "f": [[0, 1, 2, 3], [0, 1, 99], [0, 1], [0, 1, 2]],
            "fm": [1, 0, 0, 0],
            "fn": [
                [0, 0, 5, 0, 0, 5, 0, 0, 5, 0, 0, 5],
                null,
                null,
                [0, 0, 0, 0, 0, 0, 0, 0, 0]
            ]
        });
        let mesh = embedded(&format!("IMSH1:{data}")).unwrap();
        assert_eq!(mesh.len(), 9);
        assert_eq!(pos(&mesh[0]), [0.0, 0.0, 0.0]);
        assert_eq!(pos(&mesh[2]), [2.0, 2.0, 0.0]);
        assert_eq!(color(&mesh[0]), [1.0, 0.0, 0.0, 1.0]);
        assert!(close(normal(&mesh[0])[2], 1.0));
        assert_eq!(color(&mesh[6]), [0.25, 0.5, 0.75, 0.5]);
        assert_eq!(normal(&mesh[6]), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn embedded_accepts_raw_json_and_default_material() {
        let mesh = embedded(r#"{"p":[0,0,0,1,0,0,0,1,0],"f":[[0,1,2]]}"#).unwrap();
        assert_eq!(mesh.len(), 3);
        assert_eq!(color(&mesh[0]), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(normal(&mesh[0]), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn embedded_rejects_invalid_and_bounds_output() {
        assert!(embedded("").is_err());
        assert!(embedded("IMSH1: {broken").is_err());
        assert!(embedded("[]").is_err());
        assert!(embedded(r#"{"p":[0,0],"f":[]}"#).is_err());
        assert!(embedded(r#"{"p":[0,0,true],"f":[]}"#).is_err());
        assert!(embedded(r#"{"p":[0,0,0],"f":"bad"}"#).is_err());
        assert!(embedded(r#"{"p":[0,0,0,1,0,0,0,1,0],"f":[[0,1,2]],"fu":[["x"]]}"#).is_err());

        let corners = MAX_OUTPUT_VERTICES / 3 + 3;
        let mut json = String::from(r#"{"p":[0,0,0,1,0,0,0,1,0],"f":[[1"#);
        for _ in 1..corners {
            json.push_str(",1");
        }
        json.push_str("]]}");
        assert!(embedded(&json).is_err());
    }
}
