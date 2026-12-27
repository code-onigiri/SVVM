//! Iyahon `PartVisibilityData` (`IPRT1:`) visibility, renaming and
//! non-destructive per-part local transforms.
//!
//! Upstream applies the transform in model-local space before model
//! normalization; our fitted mesh is `raw * Draw.extra.unit` around the model
//! origin, so translation is scaled by `extra.unit` while rotation and scale
//! happen around the part pivot in fitted mesh space.
//!
//! Upstream reference: `Model3D/ModelPartVisibilityStore.cs`.

use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
struct Transform {
    position: [f32; 3],
    rotation_deg: [f32; 3],
    scale: [f32; 3],
}

impl Transform {
    fn is_identity(self) -> bool {
        let position = self.position.iter().map(|v| v * v).sum::<f32>();
        let rotation = self.rotation_deg.iter().map(|v| v * v).sum::<f32>();
        position < 1e-10 && rotation < 1e-8 && self.scale.iter().all(|v| (v - 1.0).abs() < 1e-5)
    }
}

struct Store {
    hidden: HashSet<String>,
    renamed: HashMap<String, String>,
    transforms: HashMap<String, Transform>,
}

fn parse(data: &str) -> Result<Store, String> {
    let text = data.strip_prefix("IPRT1:").unwrap_or(data).trim();
    if text.is_empty() {
        return Err("PartVisibilityData is empty".into());
    }
    let value: Value =
        serde_json::from_str(text).map_err(|err| format!("PartVisibilityData JSON: {err}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "PartVisibilityData must be a JSON object".to_string())?;
    let mut store = Store {
        hidden: HashSet::new(),
        renamed: HashMap::new(),
        transforms: HashMap::new(),
    };
    if let Some(value) = object.get("h") {
        if !value.is_null() {
            let entries = value
                .as_array()
                .ok_or_else(|| "PartVisibilityData hidden parts must be a list".to_string())?;
            for entry in entries {
                let name = entry
                    .as_str()
                    .ok_or_else(|| "PartVisibilityData hidden part must be a string".to_string())?;
                let name = name.trim();
                if !name.is_empty() {
                    store.hidden.insert(name.to_string());
                }
            }
        }
    }
    if let Some(value) = object.get("r") {
        if !value.is_null() {
            let entries = value
                .as_object()
                .ok_or_else(|| "PartVisibilityData renames must be an object".to_string())?;
            for (key, value) in entries {
                let key = key.trim();
                let Some(name) = value.as_str() else {
                    return Err("PartVisibilityData rename must be a string".into());
                };
                if !key.is_empty() && !name.trim().is_empty() {
                    store.renamed.insert(key.to_string(), name.to_string());
                }
            }
        }
    }
    if let Some(value) = object.get("t") {
        if !value.is_null() {
            let entries = value
                .as_object()
                .ok_or_else(|| "PartVisibilityData transforms must be an object".to_string())?;
            for (key, value) in entries {
                let key = key.trim();
                let Some(values) = value.as_array().filter(|values| values.len() >= 9) else {
                    continue;
                };
                let mut numbers = [0.0f64; 9];
                let mut valid = true;
                for (slot, value) in numbers.iter_mut().zip(&values[..9]) {
                    let Some(number) = value.as_f64().filter(|number| number.is_finite()) else {
                        valid = false;
                        break;
                    };
                    *slot = number;
                }
                if !valid || key.is_empty() {
                    continue;
                }
                let scale = |v: f64| -> f32 {
                    let v = v as f32;
                    if !v.is_finite() {
                        1.0
                    } else if v.abs() < 1e-4 {
                        if v < 0.0 { -1e-4 } else { 1e-4 }
                    } else {
                        v
                    }
                };
                let transform = Transform {
                    position: [numbers[0] as f32, numbers[1] as f32, numbers[2] as f32],
                    rotation_deg: [numbers[3] as f32, numbers[4] as f32, numbers[5] as f32],
                    scale: [scale(numbers[6]), scale(numbers[7]), scale(numbers[8])],
                };
                if !transform.is_identity() {
                    store.transforms.insert(key.to_string(), transform);
                }
            }
        }
    }
    Ok(store)
}

fn rotate(v: [f32; 3], rx: f32, ry: f32, rz: f32) -> [f32; 3] {
    let (sx, cx) = rx.sin_cos();
    let y = v[1] * cx - v[2] * sx;
    let z = v[1] * sx + v[2] * cx;
    let (sy, cy) = ry.sin_cos();
    let x = v[0] * cy + z * sy;
    let z = -v[0] * sy + z * cy;
    let (sz, cz) = rz.sin_cos();
    [x * cz - y * sz, x * sz + y * cz, z]
}

fn apply_transform(draw: &mut Draw, transform: &Transform, pivot: [f32; 3]) {
    let unit = draw.extra.unit;
    let position = [
        transform.position[0] * unit,
        transform.position[1] * unit,
        transform.position[2] * unit,
    ];
    let [rx, ry, rz] = transform.rotation_deg.map(f32::to_radians);
    let scale = transform.scale;
    let inverse = [1.0 / scale[0], 1.0 / scale[1], 1.0 / scale[2]];
    for vertex in Arc::make_mut(&mut draw.mesh).iter_mut() {
        let relative = [
            vertex[0] - pivot[0],
            vertex[1] - pivot[1],
            vertex[2] - pivot[2],
        ];
        let scaled = [
            relative[0] * scale[0],
            relative[1] * scale[1],
            relative[2] * scale[2],
        ];
        let rotated = rotate(scaled, rx, ry, rz);
        vertex[0] = rotated[0] + pivot[0] + position[0];
        vertex[1] = rotated[1] + pivot[1] + position[1];
        vertex[2] = rotated[2] + pivot[2] + position[2];
        let normal = rotate(
            [
                vertex[3] * inverse[0],
                vertex[4] * inverse[1],
                vertex[5] * inverse[2],
            ],
            rx,
            ry,
            rz,
        );
        let len_sq = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
        if len_sq > 1e-20 {
            let inv_len = len_sq.sqrt().recip();
            vertex[3] = normal[0] * inv_len;
            vertex[4] = normal[1] * inv_len;
            vertex[5] = normal[2] * inv_len;
        } else {
            vertex[3] = 0.0;
            vertex[4] = 0.0;
            vertex[5] = 0.0;
        }
    }
}

pub(super) fn apply(draws: &mut Vec<Draw>, shape: &Value) -> Result<(), String> {
    let value = &shape["PartVisibilityData"];
    if value.is_null() {
        return Ok(());
    }
    let data = value
        .as_str()
        .ok_or_else(|| "PartVisibilityData must be a string".to_string())?;
    if data.trim().is_empty() {
        return Ok(());
    }
    let store = parse(data)?;
    if store.hidden.is_empty() && store.renamed.is_empty() && store.transforms.is_empty() {
        return Ok(());
    }
    let mut bounds: HashMap<String, ([f32; 3], [f32; 3])> = HashMap::new();
    for draw in draws.iter() {
        let key = draw.name.trim();
        if !store.transforms.contains_key(key) {
            continue;
        }
        let entry = bounds
            .entry(key.to_string())
            .or_insert(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]));
        for vertex in draw.mesh.iter() {
            for i in 0..3 {
                if vertex[i].is_finite() {
                    entry.0[i] = entry.0[i].min(vertex[i]);
                    entry.1[i] = entry.1[i].max(vertex[i]);
                }
            }
        }
    }
    let mut out = Vec::with_capacity(draws.len());
    for mut draw in draws.drain(..) {
        let key = draw.name.trim().to_string();
        if store.hidden.contains(&key) {
            continue;
        }
        if let Some(transform) = store.transforms.get(&key) {
            let pivot = bounds
                .get(&key)
                .filter(|(min, max)| min[0] <= max[0])
                .map(|(min, max)| {
                    [
                        (min[0] + max[0]) * 0.5,
                        (min[1] + max[1]) * 0.5,
                        (min[2] + max[2]) * 0.5,
                    ]
                })
                .unwrap_or([0.0; 3]);
            apply_transform(&mut draw, transform, pivot);
        }
        if let Some(name) = store.renamed.get(&key) {
            draw.name = Arc::from(name.as_str());
        }
        out.push(draw);
    }
    *draws = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn draw(name: &str, points: [[f32; 3]; 3], unit: f32) -> Draw {
        let mut mesh = Vec::new();
        for p in points {
            mesh.push([p[0], p[1], p[2], 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]);
        }
        Draw {
            extra: Extra {
                unit,
                ..Default::default()
            },
            mesh: Arc::new(mesh),
            uv: Arc::new(Vec::new()),
            texture: None,
            material: [0.0; 4],
            params: [[0.0; 4]; 5],
            name: Arc::from(name),
        }
    }

    #[test]
    fn hides_renames_and_scales_about_combined_bounds() {
        let mut draws = vec![
            draw(
                "Arm",
                [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
                1.0,
            ),
            draw(
                "Arm",
                [[2.0, 0.0, 0.0], [4.0, 0.0, 0.0], [2.0, 2.0, 0.0]],
                1.0,
            ),
            draw(
                "Body",
                [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                1.0,
            ),
        ];
        let data = json!({
            "h": ["Body"],
            "r": {"Arm": "LeftArm"},
            "t": {"Arm": [0, 0, 0, 0, 0, 0, 2, 2, 2]}
        })
        .to_string();
        let shape = json!({"PartVisibilityData": format!("IPRT1:{data}")});
        apply(&mut draws, &shape).unwrap();
        assert_eq!(draws.len(), 2);
        assert!(draws.iter().all(|d| d.name.to_string() == "LeftArm"));
        assert_eq!(draws[0].mesh[0][0], -2.0);
        assert_eq!(draws[0].mesh[0][1], -1.0);
        assert_eq!(draws[1].mesh[1][0], 6.0);
        assert_eq!(draws[1].mesh[1][1], -1.0);
        assert!(
            draws[0].mesh[0][3].abs() < 1e-5
                && draws[0].mesh[0][4].abs() < 1e-5
                && draws[0].mesh[0][5] > 0.999
        );
    }

    #[test]
    fn translates_in_model_units_and_rotates_normals() {
        let mut draws = vec![draw(
            "Arm",
            [[1.0, 1.0, 1.0], [2.0, 1.0, 1.0], [1.0, 2.0, 1.0]],
            2.0,
        )];
        let data = json!({"t": {"Arm": [1, 2, 3, 0, 0, 90, 1, 1, 1]}}).to_string();
        let shape = json!({"PartVisibilityData": format!("IPRT1:{data}")});
        apply(&mut draws, &shape).unwrap();
        let mesh = &draws[0].mesh;
        assert!((mesh[0][0] - 4.0).abs() < 1e-4, "{:?}", mesh[0]);
        assert!((mesh[0][1] - 5.0).abs() < 1e-4, "{:?}", mesh[0]);
        assert!((mesh[0][2] - 7.0).abs() < 1e-4, "{:?}", mesh[0]);
        assert!(mesh[0][3].abs() < 1e-5 && mesh[0][4].abs() < 1e-5 && mesh[0][5] > 0.999);
    }

    #[test]
    fn rejects_malformed_and_ignores_missing_part_visibility() {
        let mut draws = vec![draw(
            "Arm",
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            1.0,
        )];
        apply(&mut draws, &json!({})).unwrap();
        assert_eq!(draws.len(), 1);
        assert!(apply(&mut draws, &json!({"PartVisibilityData": "IPRT1:bad"})).is_err());
        assert!(apply(&mut draws, &json!({"PartVisibilityData": "IPRT1:{broken"})).is_err());
    }
}
