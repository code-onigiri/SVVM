use super::*;
use serde_json::{Map, Value, json};

const PREFIX: &str = "YukkuriMovieMaker.Project.Effects.";
const COMMUNITY_PREFIX: &str = "YukkuriMovieMaker.Plugin.Community.Effect.Video.";
const ASSEMBLY: &str = ", YukkuriMovieMaker";
const COMMUNITY_ASSEMBLY: &str = ", YukkuriMovieMaker.Plugin.Community";

fn community_namespace(name: &str) -> Option<&str> {
    match name {
        "GradientMapEffect" => Some("GradientMap.Effect"),
        "ColorCorrectionEffect" | "CameraShakeEffect" | "PageTurnEffect" | "ParticleOutputEffect" =>
            name.strip_suffix("Effect"),
        _ => None,
    }
}

// Older projects kept larger grids as the original YMM point array in a text field.
pub(crate) fn upgrade_mesh(effect: &mut ClipEffect, start: u64, duration: u64, fps: u32) -> Result<(), String> {
    let ClipEffect::Standard(data) = effect.base() else { return Ok(()) };
    if data.mesh_size.is_none() || data.text.is_empty() {
        return Ok(());
    }
    let mut fields: Map<String, Value> = serde_json::from_str(&data.text).map_err(|e| format!("MeshData: {e}"))?;
    fields.insert("Smoothness".into(), json!(data.values[0]));
    let mut new = decode(&format!("{PREFIX}MeshDeformationEffect{ASSEMBLY}"), &fields, start, duration, fps, &[])?;
    if !effect.channel(0).is_empty() {
        new.set_channel(0, effect.channel(0).to_vec());
    }
    *effect.configured_mut() = new;
    Ok(())
}

pub(crate) fn decode(
    raw: &str,
    fields: &Map<String, Value>,
    start: u64,
    duration: u64,
    fps: u32,
    markers: &[u64],
) -> Result<ClipEffect, String> {
    let entry = raw
        .strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix(ASSEMBLY))
        .or_else(|| {
            let (namespace, name) = raw.strip_prefix(COMMUNITY_PREFIX)?.strip_suffix(COMMUNITY_ASSEMBLY)?.rsplit_once('.')?;
            (community_namespace(name) == Some(namespace)).then_some(name)
        })
        .and_then(|name| ENTRIES.iter().find(|entry| entry.name == name))
        .ok_or_else(|| format!("unsupported effect type {raw}"))?;
    let mut fields = fields.clone();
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
    let spec = entry.spec;
    if entry.audio() {
        sound::decode(spec.id, &mut fields)?;
    } else {
        camera::decode(spec.id, &mut fields)?;
        warp::decode(spec.id, &mut fields)?;
        layers::decode(spec.id, &mut fields)?;
        pattern::decode(spec.id, &mut fields)?;
    }
    let mut data = entry.create();
    if spec.id == "GradientMapEffect" {
        if let Some(raw) = fields.remove("CustomGradientStops").filter(|v| !v.is_null()) {
            let stops = if raw.as_array().is_some_and(|stops| stops.len() < 2) {
                vec![(0., 0xff000000), (1., 0xffffffff)]
            } else {
                pattern::read_stops(&raw)?
            };
            data.color = Some(stops[0].1);
            data.color2 = Some(stops.last().unwrap().1);
            data.map_stops = pattern::stop_text(&stops);
        }
        if let Some(mode) = fields.get_mut("BlendMode") {
            *mode = json!(crate::blend::Blend::decode(Some(mode)).ok_or("Invalid gradient blend mode")? as i64);
        }
    }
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
    for (color, target) in [(spec.color, &mut data.color), (spec.color2, &mut data.color2)] {
        let Some((key, _)) = color else { continue };
        let Some(value) = fields.remove(key) else { continue };
        *target = Some(if key.ends_with("Brush") {
            crate::ymmp_effects::effect_color(&json!({(key):value}), key, "Color")?
        } else {
            crate::ymmp::parse_argb(&value).ok_or_else(|| format!("{key}: invalid color"))?
        });
    }
    if let Some(key) = spec.text
        && let Some(value) = fields.remove(key)
    {
        data.text = match value {
            Value::String(s) => s,
            Value::Null if spec.file => String::new(),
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

pub(crate) fn encode(
    data: &Effect,
    parameter: impl Fn(usize, f32, f32, &str) -> Result<Value, String>,
) -> Result<Value, String> {
    let spec = data.entry.spec;
    let mut fields = Map::new();
    let name = &data.entry.name;
    let class = match community_namespace(name) {
        Some(namespace) => format!("{COMMUNITY_PREFIX}{namespace}.{name}{COMMUNITY_ASSEMBLY}"),
        None => format!("{PREFIX}{name}{ASSEMBLY}"),
    };
    fields.insert("$type".into(), Value::String(class));
    for (i, (p, &n)) in spec.params.iter().zip(&data.values).enumerate() {
        if data.mesh_size.is_some() && i > 0 {
            break;
        }
        fields.insert(
            p.key.into(),
            match p.kind {
                Kind::Animated | Kind::Fixed => parameter(i, n, p.default, p.key)?,
                Kind::Flag => json!(n != 0.),
                Kind::Choice(names) => json!(names[n as usize]),
                Kind::Scalar if n.fract() == 0. => json!(n as i64),
                Kind::Scalar => json!(n),
            },
        );
    }
    if let Some([nx, ny]) = data.mesh_size {
        let mut points = Vec::with_capacity(nx * ny);
        for i in 0..nx * ny {
            let index = 1 + i * 2;
            let x = parameter(index, data.values[index], 0., "Points.X")?;
            let y = parameter(index + 1, data.values[index + 1], 0., "Points.Y")?;
            points.push(json!({"X":x,"Y":y}));
        }
        fields.insert("Points".into(), Value::Array(points));
        fields.insert("HorizontalCount".into(), json!(nx));
        fields.insert("VerticalCount".into(), json!(ny));
    }
    for (color, value) in [(spec.color, data.color), (spec.color2, data.color2)] {
        if let (Some((key, _)), Some(argb)) = (color, value) {
            fields.insert(
                key.into(),
                if key.ends_with("Brush") {
                    crate::ymmp_export::solid_brush(argb)
                } else {
                    json!(format!("#{argb:08X}"))
                },
            );
        }
    }
    if let Some(key) = spec.text
        && data.mesh_size.is_none()
    {
        fields.insert(key.into(), json!(data.text));
    }
    if spec.id == "GradientMapEffect" {
        fields.remove("ColorFrom");
        fields.remove("ColorTo");
        let stops = pattern::gradient_stops(data.stops(), data.color.unwrap(), data.color2.unwrap())?;
        fields.insert("CustomGradientStops".into(), pattern::stop_array(&stops));
    }
    if data.entry.audio() {
        sound::encode(spec.id, &mut fields)?;
    } else {
        camera::encode(spec.id, &mut fields)?;
        warp::encode(spec.id, &mut fields)?;
        layers::encode(spec.id, &mut fields)?;
        pattern::encode(spec.id, &mut fields)?;
    }
    Ok(Value::Object(fields))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_animation_for_non_animated_parameters() {
        let fields = serde_json::json!({
            "PlaybackRate": {
                "AnimationType": 1,
                "Values": [{"Value": 100.}, {"Value": 80.}]
            }
        })
        .as_object()
        .unwrap()
        .clone();

        let error = decode(
            &format!("{PREFIX}TextureEffect{ASSEMBLY}"),
            &fields,
            0,
            3,
            25,
            &[],
        )
        .unwrap_err();
        assert_eq!(error, "PlaybackRate: animation unsupported");
    }
}
