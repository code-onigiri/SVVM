//! Old SVVM meshes store a YMM point array; share field decoding with the native importer.
use super::{ClipEffect, Effect, Kind};
use crate::animation::Keyframe;
use serde_json::{Map, Value, json};

pub fn upgrade_mesh(effect: &mut ClipEffect, start: u64, duration: u64, fps: u32) -> Result<(), String> {
    let ClipEffect::Standard(data) = effect.base() else { return Ok(()) };
    if data.mesh_size.is_none() || data.text.is_empty() {
        return Ok(());
    }
    let mut fields: Map<String, Value> = serde_json::from_str(&data.text).map_err(|e| format!("MeshData: {e}"))?;
    fields.insert("Smoothness".into(), json!(data.values[0]));
    let options = take_options(&mut fields)?;
    let mut mesh = data.entry.create();
    let channels = decode_parameters(&mut mesh, &mut fields, start, duration, fps, &[])?;
    let mut new = finish(mesh, fields, channels, options)?;
    if !effect.channel(0).is_empty() {
        new.set_channel(0, effect.channel(0).to_vec());
    }
    *effect.configured_mut() = new;
    Ok(())
}

pub fn take_options(fields: &mut Map<String, Value>) -> Result<(bool, String), String> {
    fields.remove("$type");
    let enabled = match fields.remove("IsEnabled") {
        Some(v) => v.as_bool().ok_or("IsEnabled: expected a boolean")?,
        None => true,
    };
    let remark = match fields.remove("Remark") {
        Some(Value::String(s)) => s,
        None | Some(Value::Null) => String::new(),
        _ => return Err("Remark: expected text".into()),
    };
    Ok((enabled, remark))
}

pub fn decode_parameters(
    data: &mut Effect,
    fields: &mut Map<String, Value>,
    start: u64,
    duration: u64,
    fps: u32,
    markers: &[u64],
) -> Result<Vec<(usize, Vec<Keyframe>)>, String> {
    let spec = data.entry.spec;
    let mut channels = Vec::new();
    if data.mesh_size.is_some() {
        let [nx, ny] = ["HorizontalCount", "VerticalCount"]
            .map(|key| fields.remove(key).map_or(2, |n| n.as_u64().unwrap_or(0) as usize));
        if !(2..=32).contains(&nx) || !(2..=32).contains(&ny) {
            return Err("Invalid mesh dimensions".into());
        }
        data.mesh_size = Some([nx, ny]);
        data.values.resize(1 + nx * ny * 2, 0.);
        if let Some(raw) = fields.remove("Points") {
            let points = raw.as_array().filter(|points| points.len() == nx * ny).ok_or("Invalid mesh point count")?;
            for (i, point) in points.iter().enumerate() {
                for (axis, key) in ["X", "Y"].into_iter().enumerate() {
                    let p = 1 + 2 * i + axis;
                    let value = point.get(key).ok_or("Missing mesh coordinate")?;
                    let (base, keys) = crate::ymmp_animation::decode(Some(value), markers, start, duration, fps, 0.)?;
                    data.values[p] = base;
                    if !keys.is_empty() {
                        channels.push((p, keys));
                    }
                }
            }
        }
    }
    for (i, p) in spec.params.iter().enumerate() {
        let Some(value) = fields.remove(p.key) else { continue };
        let animated = value.as_object().is_some_and(|fields| {
            ["AnimationType", "Values", "Span", "Bezier"].iter().any(|key| fields.contains_key(*key))
        });
        data.values[i] = match p.kind {
            Kind::Animated | Kind::Fixed => {
                let (value, keys) =
                    crate::ymmp_animation::decode(Some(&value), markers, start, duration, fps, p.default)
                        .map_err(|e| format!("{}: {e}", p.key))?;
                if !keys.is_empty() {
                    if p.kind == Kind::Fixed {
                        return Err(format!("{}: animation unsupported", p.key));
                    }
                    channels.push((i, keys));
                }
                Some(value)
            }
            Kind::Flag | Kind::Scalar | Kind::Choice(_) if animated => {
                return Err(format!("{}: animation unsupported", p.key));
            }
            Kind::Flag => value.as_bool().map(|v| v as u8 as f32),
            Kind::Choice(names) if value.is_string() => {
                names.iter().position(|&n| Some(n) == value.as_str()).map(|n| n as f32)
            }
            Kind::Choice(_) if matches!(p.key, "EasingType" | "EasingMode") => value.as_f64().map(|n| n as f32 - 1.),
            _ => value.as_f64().map(|n| n as f32),
        }
        .ok_or_else(|| format!("{}: invalid value {value}", p.key))?;
        if !p.valid(data.values[i]) {
            return Err(format!("{}: outside range {}–{}", p.key, p.min, p.max));
        }
    }
    Ok(channels)
}

pub fn finish(
    mut data: Effect,
    mut fields: Map<String, Value>,
    channels: Vec<(usize, Vec<Keyframe>)>,
    (enabled, remark): (bool, String),
) -> Result<ClipEffect, String> {
    let entry = data.entry;
    if let Some(key) = entry.spec.text
        && let Some(value) = fields.remove(key)
    {
        data.text = match value {
            Value::String(s) => s,
            Value::Null if entry.spec.file => String::new(),
            _ => return Err(format!("{key}: expected text")),
        };
    }
    if let Some(key) = fields.keys().next() {
        return Err(format!("{}: unsupported field {key}", entry.name));
    }
    let mut effect = ClipEffect::Standard(Box::new(data));
    for (i, keys) in channels {
        effect.set_channel(i, keys);
    }
    if !effect.validate() {
        return Err(format!("{}: invalid parameters or animation", entry.name));
    }
    Ok(effect.with_options(enabled, remark))
}
