use super::*;
use svvm_core::standard::legacy;
use serde_json::{Map, Value, json};

const PREFIX: &str = "YukkuriMovieMaker.Project.Effects.";
const COMMUNITY_PREFIX: &str = "YukkuriMovieMaker.Plugin.Community.Effect.Video.";
const ASSEMBLY: &str = ", YukkuriMovieMaker";
const COMMUNITY_ASSEMBLY: &str = ", YukkuriMovieMaker.Plugin.Community";

fn require_ymmp(spec: Spec) -> Result<(), String> {
    if matches!(spec.id, grading::ID | "MotionTrailEffect" | "ComicBalloonEffect" | "StripePatternEffect") {
        return Err(format!("{} is native to SVVM and cannot be represented in YMMP", spec.label));
    }
    Ok(())
}

fn community_namespace(name: &str) -> Option<&str> {
    match name {
        "GradientMapEffect" => Some("GradientMap.Effect"),
        "ColorCorrectionEffect" | "CameraShakeEffect" | "PageTurnEffect" | "ParticleOutputEffect" =>
            name.strip_suffix("Effect"),
        _ => None,
    }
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
    require_ymmp(entry.spec)?;
    let mut fields = fields.clone();
    let options = legacy::take_options(&mut fields)?;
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
                read_stops(&raw)?
            };
            data.color = Some(stops[0].1);
            data.color2 = Some(stops.last().unwrap().1);
            data.map_stops = stop_text(&stops);
        }
        if let Some(mode) = fields.get_mut("BlendMode") {
            *mode = json!(crate::blend::Blend::decode(Some(mode)).ok_or("Invalid gradient blend mode")? as i64);
        }
    }
    let channels = legacy::decode_parameters(&mut data, &mut fields, start, duration, fps, markers)?;
    for (color, target) in [(spec.color, &mut data.color), (spec.color2, &mut data.color2)] {
        let Some((key, _)) = color else { continue };
        let Some(value) = fields.remove(key) else { continue };
        *target = Some(if key.ends_with("Brush") {
            crate::ymmp_effects::effect_color(&json!({(key):value}), key, "Color")?
        } else {
            parse_argb(&value).ok_or_else(|| format!("{key}: invalid color"))?
        });
    }
    legacy::finish(data, fields, channels, options)
}

pub(crate) fn encode(
    data: &Effect,
    parameter: impl Fn(usize, f32, f32, &str) -> Result<Value, String>,
) -> Result<Value, String> {
    let spec = data.entry.spec;
    require_ymmp(spec)?;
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
        let stops = gradient_stops(data.stops(), data.color.unwrap(), data.color2.unwrap())?;
        fields.insert("CustomGradientStops".into(), stop_array(&stops));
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
