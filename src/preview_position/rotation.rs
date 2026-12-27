//! Native Iyahon model parameters live in the preserved
//! `ShapeParameter` JSON. Editing offsets the numeric values while keeping
//! every other field (animation type, frames, unknown metadata) intact.

use crate::document::{Clip, TransformProperty};
use serde_json::{Map, Value};

const TOP_MARKERS: &[&str] = &[
    "FilePath",
    "EmbeddedMeshData",
    "ShapeKind",
    "ModelScale",
    "Segments",
    "BaseColor",
    "NormalizeSize",
];
const WRAPPERS: &[&str] = &[
    "parameters",
    "params",
    "parameter",
    "shape",
    "value",
    "data",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
}

impl Axis {
    pub(super) fn index(self) -> usize {
        match self {
            Self::X => 5,
            Self::Y => 6,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::X => "LocalRotX",
            Self::Y => "LocalRotY",
        }
    }
}

fn normalized(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .flat_map(char::to_lowercase)
        .collect()
}

fn key_name(obj: &Map<String, Value>, key: &str) -> Option<String> {
    if obj.contains_key(key) {
        return Some(key.to_owned());
    }
    let wanted = normalized(key);
    obj.keys().find(|name| normalized(name) == wanted).cloned()
}

fn unwrap_params(value: &Value) -> Option<&Map<String, Value>> {
    let obj = value.as_object()?;
    if TOP_MARKERS
        .iter()
        .any(|marker| key_name(obj, marker).is_some())
    {
        return Some(obj);
    }
    for wrapper in WRAPPERS {
        if let Some(name) = key_name(obj, wrapper)
            && let Some(inner) = obj.get(&name).and_then(Value::as_object)
        {
            return Some(inner);
        }
    }
    Some(obj)
}

fn unwrap_params_mut(value: &mut Value) -> Option<&mut Map<String, Value>> {
    let obj = value.as_object_mut()?;
    if TOP_MARKERS
        .iter()
        .any(|marker| key_name(obj, marker).is_some())
    {
        return Some(obj);
    }
    for wrapper in WRAPPERS {
        if let Some(name) = key_name(obj, wrapper)
            && obj.get(&name).is_some_and(Value::is_object)
        {
            return obj.get_mut(&name).and_then(Value::as_object_mut);
        }
    }
    Some(obj)
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| v.is_finite())
}

fn mode_is(mode: &Value, number: i64, text: &str) -> bool {
    match mode {
        Value::Number(value) => value
            .as_f64()
            .is_some_and(|v| (v - number as f64).abs() < 1e-9),
        Value::String(value) => value == text,
        _ => false,
    }
}

fn animation_mode(mode: &Value) -> bool {
    mode_is(mode, 1, "直線移動")
        || mode_is(mode, 3, "瞬間移動")
        || mode_is(mode, 103, "加減速移動")
        || mode_is(mode, 10403, "Sine_InOut")
        || mode_is(mode, 10401, "Sine_In")
        || mode_is(mode, 10402, "Sine_Out")
}

fn limits(key: &str) -> (f32, std::ops::RangeInclusive<f32>) {
    match key {
        "ModelScale" | "ScaleX" | "ScaleY" | "ScaleZ" => (100., TransformProperty::Scale.range()),
        "Roughness" => (0.5, 0.04..=1.),
        "Metallic" => (0., 0.0..=1.),
        _ => (0., TransformProperty::Rotation.range()),
    }
}

/// Only offer an edit if the parameter can be offset without changing its motion.
pub(super) fn sample(clip: &Clip, frame: u64, axis: Axis) -> Option<f32> {
    parameter(clip, frame, axis.key())
}

pub(crate) fn parameter(clip: &Clip, frame: u64, name: &str) -> Option<f32> {
    let shape = &clip.ymmp_opaque.as_ref()?.shape.as_ref()?.shape_parameter;
    let obj = unwrap_params(shape)?;
    let default = limits(name).0;
    let Some(key) = key_name(obj, name) else {
        return Some(default);
    };
    let raw = obj.get(&key)?;
    if let Some(values) = raw.get("Values") {
        let values = values.as_array()?;
        let mode = raw.get("AnimationType");
        if values.is_empty()
            || !values
                .iter()
                .all(|item| item.get("Value").and_then(number).is_some())
            || values.len() > 1
                && mode.is_some_and(|m| !mode_is(m, 0, "なし") && !animation_mode(m))
        {
            return None;
        }
    } else {
        number(raw)?;
    }
    crate::gpu_preview::mesh_parameter(
        shape,
        name,
        default,
        frame.saturating_sub(clip.start_frame),
        clip.duration_frames,
    )
    .ok()
}

fn offset_value(raw: &mut Value, delta: f64, range: std::ops::RangeInclusive<f32>) -> bool {
    let valid = |value: f64| range.contains(&(value as f32)).then_some(value);
    match raw {
        Value::Number(number) => {
            let Some(current) = number.as_f64().filter(|v| v.is_finite()) else {
                return false;
            };
            let Some(next) = valid(current + delta).and_then(serde_json::Number::from_f64) else {
                return false;
            };
            *raw = Value::Number(next);
            true
        }
        Value::Object(obj) => {
            let mode = obj.get("AnimationType").cloned().unwrap_or(Value::from(0));
            let Some(values) = obj.get_mut("Values").and_then(Value::as_array_mut) else {
                return false;
            };
            if values.is_empty() {
                return false;
            }
            if mode_is(&mode, 0, "なし") || values.len() == 1 {
                let Some(current) = values
                    .first()
                    .and_then(|entry| entry.get("Value"))
                    .and_then(number)
                else {
                    return false;
                };
                let Some(next) = valid(current + delta).and_then(serde_json::Number::from_f64)
                else {
                    return false;
                };
                let Some(entry) = values.first_mut() else {
                    return false;
                };
                entry["Value"] = Value::Number(next);
                return true;
            }
            if !animation_mode(&mode) {
                return false;
            }
            let Some(next) = values
                .iter()
                .map(|entry| {
                    entry
                        .get("Value")
                        .and_then(number)
                        .and_then(|value| valid(value + delta))
                })
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            for (entry, value) in values.iter_mut().zip(next) {
                let Some(number) = serde_json::Number::from_f64(value) else {
                    return false;
                };
                entry["Value"] = Value::Number(number);
            }
            true
        }
        _ => false,
    }
}

/// Offsets LocalRotX/Y by `delta`, preserving animation structure and every
/// other ShapeParameter field. Returns false for unsupported parameter shapes.
pub(super) fn offset(clip: &mut Clip, axis: Axis, delta: f32) -> bool {
    shift(clip, axis.key(), f64::from(delta))
}

fn shift(clip: &mut Clip, key: &str, delta: f64) -> bool {
    let (default, range) = limits(key);
    if !delta.is_finite() {
        return false;
    }
    let Some(shape) = clip
        .ymmp_opaque
        .as_deref_mut()
        .and_then(|opaque| opaque.shape.as_deref_mut())
    else {
        return false;
    };
    let Some(obj) = unwrap_params_mut(&mut shape.shape_parameter) else {
        return false;
    };
    let Some(name) = key_name(obj, key) else {
        let value = f64::from(default) + delta;
        if !range.contains(&(value as f32)) {
            return false;
        }
        obj.insert(key.to_owned(), Value::from(value));
        return true;
    };
    obj.get_mut(&name)
        .is_some_and(|raw| offset_value(raw, delta, range))
}

pub(crate) fn command(
    project: &super::Project,
    clip: &Clip,
    frame: u64,
    key: &str,
    value: f32,
) -> Result<super::EditCommand, &'static str> {
    if clip.preview_locked || !super::is_native_model(clip) {
        return Err("3Dモデルを編集できません");
    }
    let current = parameter(clip, frame, key).ok_or("この移動方法は編集できません")?;
    let mut edited = clip.clone();
    if !limits(key).1.contains(&value)
        || !shift(&mut edited, key, f64::from(value) - f64::from(current))
    {
        return Err("入力した値または移動後のキーが設定範囲外です");
    }
    super::replace_clip(project, clip.id, edited).ok_or("モデルが見つかりません")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ClipKind, YmmpOpaque, YmmpOpaqueShape, clip};

    fn mesh_clip(parameter: Value) -> Clip {
        let mut item = clip(1, "mesh", 0, 10, ClipKind::Image);
        item.ymmp_opaque = Some(Box::new(YmmpOpaque {
            shape: Some(Box::new(YmmpOpaqueShape { sources: Default::default(),
                shape_type2: "Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapePlugin, Iyahon_D3D11Renderer_Core".into(),
                shape_parameter: parameter,
                shape_type: None,
            })),
            effects: Vec::new(),
        }));
        item
    }

    #[test]
    fn offsets_static_and_animated_values_without_touching_metadata() {
        let mut item = mesh_clip(serde_json::json!({
            "ShapeKind": 13,
            "LocalRotX": 10.0,
            "LocalRotY": {"AnimationType": "直線移動", "Values": [{"Value": 0.0}, {"Value": 20.0}], "Extra": {"keep": true}},
            "Unknown": [1, "a"]
        }));
        assert_eq!(sample(&item, 5, Axis::X), Some(10.));
        assert_eq!(sample(&item, 5, Axis::Y), Some(10.));
        assert!(offset(&mut item, Axis::X, 15.));
        assert!(offset(&mut item, Axis::Y, 15.));
        let shape = &item
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter;
        assert_eq!(shape["LocalRotX"], serde_json::json!(25.0));
        assert_eq!(
            shape["LocalRotY"]["Values"],
            serde_json::json!([{"Value": 15.0}, {"Value": 35.0}])
        );
        assert_eq!(shape["LocalRotY"]["AnimationType"], "直線移動");
        assert_eq!(
            shape["LocalRotY"]["Extra"],
            serde_json::json!({"keep": true})
        );
        assert_eq!(shape["Unknown"], serde_json::json!([1, "a"]));
        assert_eq!(sample(&item, 5, Axis::Y), Some(25.));
    }

    #[test]
    fn inserts_missing_key_and_rejects_unsupported_shapes() {
        let mut item = mesh_clip(serde_json::json!({"ShapeKind": 13, "Keep": 7}));
        assert_eq!(sample(&item, 0, Axis::X), Some(0.));
        assert!(offset(&mut item, Axis::X, 12.));
        let shape = &item
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter;
        assert_eq!(shape["LocalRotX"], serde_json::json!(12.0));
        assert_eq!(shape["Keep"], serde_json::json!(7));

        let mut move_amount = mesh_clip(serde_json::json!({
            "LocalRotX": {"AnimationType": "移動量指定", "Values": [{"Value": 0.0}, {"Value": 1.0}]}
        }));
        assert_eq!(sample(&move_amount, 5, Axis::X), None);
        assert!(!offset(&mut move_amount, Axis::X, 10.));

        let mut bad_value = mesh_clip(serde_json::json!({
            "LocalRotY": {"AnimationType": "直線移動", "Values": [{"Value": 0.0}, {"Value": "bad"}]}
        }));
        assert_eq!(sample(&bad_value, 5, Axis::Y), None);
        assert!(!offset(&mut bad_value, Axis::Y, 10.));

        let mut out_of_range = mesh_clip(serde_json::json!({"LocalRotX": 99_990.0}));
        assert!(!offset(&mut out_of_range, Axis::X, 20.));
    }

    #[test]
    fn model_edits_respect_implicit_defaults_and_all_animated_keys() {
        let mut item = mesh_clip(serde_json::json!({
            "ScaleY": {"AnimationType": 1, "Values": [{"Value": 10.}, {"Value": 90.}]}
        }));
        assert!(shift(&mut item, "ScaleX", -25.25));
        assert_eq!(parameter(&item, 0, "ScaleX"), Some(74.75));
        assert!(!shift(&mut item, "ScaleY", -20.));
        assert_eq!(parameter(&item, 5, "ScaleY"), Some(50.));
        assert!(shift(&mut item, "Roughness", -0.46));
        assert_eq!(parameter(&item, 0, "Roughness"), Some(0.04));
        assert!(!shift(&mut item, "Metallic", 1.01));
    }

    #[test]
    fn finds_normalized_keys_and_wrapper_objects() {
        let mut item = mesh_clip(serde_json::json!({
            "parameters": {
                "model_scale": 100,
                "local-rot-x": 5.0,
                "local_rot_y": {"AnimationType": "直線移動", "Values": [{"Value": 2.0}, {"Value": 6.0}]}
            }
        }));
        assert_eq!(sample(&item, 5, Axis::X), Some(5.));
        assert_eq!(sample(&item, 5, Axis::Y), Some(4.));
        assert!(offset(&mut item, Axis::X, 3.));
        assert!(offset(&mut item, Axis::Y, 3.));
        let shape = &item
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter;
        assert_eq!(shape["parameters"]["local-rot-x"], serde_json::json!(8.0));
        assert_eq!(
            shape["parameters"]["local_rot_y"]["Values"],
            serde_json::json!([{"Value": 5.0}, {"Value": 9.0}])
        );
    }
}
