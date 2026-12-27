use crate::document::Clip;
use svvm_core::animation::{InterpolationMode, Keyframe};
use std::{collections::BTreeMap, fmt::Write as _};

pub(super) fn read(
    clip: &mut Clip,
    props: &BTreeMap<String, String>,
    section: &str,
    diagnostics: &mut Vec<String>,
) -> Result<(), String> {
    for (name, value, keys) in [
        ("X", &mut clip.position_x, &mut clip.position_x_keyframes),
        ("Y", &mut clip.position_y, &mut clip.position_y_keyframes),
        ("拡大率", &mut clip.scale, &mut clip.scale_keyframes),
        ("回転", &mut clip.rotation, &mut clip.rotation_keyframes),
        ("透明度", &mut clip.opacity, &mut clip.opacity_keyframes),
    ] {
        let Some(raw) = props.get(name) else { continue };
        let mut parts = raw.split(',');
        let first = parts.next().unwrap().parse::<f32>().map_err(|_| format!("invalid EXO {name} in [{section}]"))?;
        if !first.is_finite() { return Err(format!("invalid EXO {name} in [{section}]")); }
        *value = if name == "透明度" { 100. - first } else { first };
        let Some(last) = parts.next() else { continue };
        if parts.next() != Some("1") || parts.next().is_some() || clip.duration_frames < 2 {
            diagnostics.push(format!("unsupported EXO {name} animation in [{section}]"));
            continue;
        }
        let last = last.parse::<f32>().map_err(|_| format!("invalid EXO {name} target in [{section}]"))?;
        if !last.is_finite() { return Err(format!("invalid EXO {name} target in [{section}]")); }
        keys.extend([
            Keyframe { frame: clip.start_frame, value: *value, interpolation: InterpolationMode::Linear },
            Keyframe { frame: clip.start_frame + clip.duration_frames - 1, value: if name == "透明度" { 100. - last } else { last }, interpolation: InterpolationMode::Linear },
        ]);
    }
    Ok(())
}

pub(super) fn write(clip: &Clip, text: &mut String) -> Result<(), String> {
    for (name, value, keys) in [
        ("X", clip.position_x, &clip.position_x_keyframes),
        ("Y", clip.position_y, &clip.position_y_keyframes),
        ("拡大率", clip.scale, &clip.scale_keyframes),
        ("回転", clip.rotation, &clip.rotation_keyframes),
        ("透明度", clip.opacity, &clip.opacity_keyframes),
    ] {
        if !value.is_finite() { return Err(format!("invalid {name} in clip {}", clip.id)); }
        if keys.is_empty() {
            writeln!(text, "{name}={}", if name == "透明度" { 100. - value } else { value }).unwrap();
            continue;
        }
        if keys.len() != 2 || keys[0].frame != clip.start_frame
            || keys[1].frame != clip.start_frame + clip.duration_frames.saturating_sub(1)
            || keys.iter().any(|key| key.interpolation != InterpolationMode::Linear || !key.value.is_finite())
        {
            return Err(format!("clip {} has unsupported {name} animation", clip.id));
        }
        let convert = |v: f32| if name == "透明度" { 100. - v } else { v };
        writeln!(text, "{name}={},{},1", convert(keys[0].value), convert(keys[1].value)).unwrap();
    }
    Ok(())
}
