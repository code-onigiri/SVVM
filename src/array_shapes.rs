use crate::document::{self, ClipKind, Project, Shape, ShapeKind, TrackKind};
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default = "default_duration")]
    duration_seconds: f64,
    #[serde(default = "default_seed")]
    seed: u64,
    #[serde(default = "default_color")]
    color_argb: u32,
    #[serde(default = "default_size")]
    size: f32,
    #[serde(default)]
    audio_source: Option<String>,
    #[serde(default)]
    frequency_range: Option<f32>,
    shapes: Vec<ShapeSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShapeSpec {
    kind: String,
    #[serde(default = "one")]
    count: usize,
    #[serde(default)]
    radius: f32,
    #[serde(default)]
    x: f32,
    #[serde(default)]
    y: f32,
}

fn default_duration() -> f64 { 5. }
fn default_seed() -> u64 { 1 }
fn default_color() -> u32 { 0xffff_ffff }
fn default_size() -> f32 { 48. }
fn one() -> usize { 1 }

pub(crate) fn generate(project: &mut Project, config: &Path) -> Result<(), String> {
    let text = fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    generate_json(project, &text)
}

pub(super) fn generate_json(project: &mut Project, text: &str) -> Result<(), String> {
    let config: Config = serde_json::from_str(text).map_err(|e| format!("Invalid array-shapes JSON: {e}"))?;
    if !config.duration_seconds.is_finite() || config.duration_seconds <= 0.
        || !config.size.is_finite() || config.size <= 0.
        || config.shapes.iter().any(|s| !s.radius.is_finite() || !s.x.is_finite() || !s.y.is_finite() || s.count == 0)
    { return Err("duration_seconds, size, count and coordinates must be positive finite values".into()); }
    let duration = (config.duration_seconds * f64::from(project.frame_rate_num) / f64::from(project.frame_rate_den)).ceil() as u64;
    if duration == 0 { return Err("Duration is shorter than one frame".into()); }
    let count = config.shapes.iter().try_fold(0usize, |n, s| {
        n.checked_add(s.count.checked_mul(if s.kind == "cube" { 3 } else { 1 })?)
    }).ok_or("Shape count overflow")?;
    if !(1..=4096).contains(&count) { return Err("Expected 1–4096 shapes".into()); }
    let mut layer = project.tracks.iter().map(|t| t.id).max().unwrap_or(0);
    layer.checked_add(count as u64).ok_or("No layer IDs left")?;
    let mut id = crate::cli::next_clip_id(project)?;
    id.checked_add(count as u64).ok_or("No clip IDs left")?;
    let mut rng = config.seed.max(1);
    for spec in config.shapes {
        let kind = match spec.kind.as_str() {
            "repeat" | "circle" | "cube" | "particle" => spec.kind.as_str(),
            other => return Err(format!("Unknown generated shape kind: {other}")),
        };
        for index in 0..spec.count {
            let angle = std::f32::consts::TAU * index as f32 / spec.count as f32;
            let (x, y, shape_kind) = match kind {
                "circle" => (spec.x + spec.radius * angle.cos(), spec.y + spec.radius * angle.sin(), ShapeKind::Ellipse),
                "cube" => {
                    let size = config.size;
                    let center = spec.x + index as f32 * size;
                    let group = id;
                    for (face, dx, dy, height, slope_x, slope_y, shade) in [
                        ("左", -0.25, 0.125, 0.5, 0_f32, 0.5_f32, 0.8),
                        ("右", 0.25, 0.125, 0.5, 0., -0.5, 0.55),
                        ("上", 0., -0.25, 0.25, 2., -0.5, 1.),
                    ] {
                        let mut c = document::clip(id, format!("立方体 {} {face}", index + 1), 0, duration, ClipKind::Image);
                        c.group_id = Some(group);
                        let mut color = config.color_argb.to_be_bytes();
                        for channel in &mut color[1..] { *channel = (f32::from(*channel) * shade).round() as u8; }
                        c.shape = Some(Shape { kind: ShapeKind::Rectangle, width: size / 2., height: height * size,
                            color_argb: u32::from_be_bytes(color), ..Shape::default() });
                        c.position_x = center + dx * size;
                        c.position_y = spec.y + dy * size;
                        c.effects.push(document::ClipEffect::Skew {
                            angle_x: slope_x.atan().to_degrees(), angle_y: slope_y.atan().to_degrees(),
                            center: Default::default(), center_x: 0., center_y: 0.,
                        });
                        id += 1;
                        layer += 1;
                        project.tracks.push(document::track(layer, face, TrackKind::Video, vec![c]));
                    }
                    continue;
                }
                "particle" => { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17;
                    let u = (rng >> 40) as f32 / 16_777_215.;
                    rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17;
                    let v = (rng >> 40) as f32 / 16_777_215.;
                    (spec.x + (u - 0.5) * spec.radius * 2., spec.y + (v - 0.5) * spec.radius * 2., ShapeKind::Ellipse)
                }
                _ => (spec.x + index as f32 * config.size, spec.y, ShapeKind::Rectangle),
            };
            let mut clip = document::clip(id, format!("{} {}", kind, index + 1), 0, duration, ClipKind::Image);
            id += 1;
            let mut shape = Shape { kind: shape_kind, width: config.size, height: config.size, color_argb: config.color_argb, ..Shape::default() };
            if let (Some(source), Some(range)) = (&config.audio_source, config.frequency_range) {
                if !range.is_finite() || range <= 0. { return Err("frequency_range must be positive and finite".into()); }
                shape.kind = ShapeKind::AudioSpectrum;
                shape.audio_spectrum_frequency_range = range;
                clip.source = Some(source.clone());
            }
            clip.shape = Some(shape);
            clip.position_x = x;
            clip.position_y = y;
            if duration > 1 {
                let keys = |from, to| vec![document::Keyframe { frame: 0, value: from, interpolation: document::InterpolationMode::Linear },
                    document::Keyframe { frame: duration - 1, value: to, interpolation: document::InterpolationMode::Linear }];
                clip.scale_keyframes = keys(75., 100.);
                if kind == "particle" {
                    clip.position_x_keyframes = keys(spec.x, x);
                    clip.position_y_keyframes = keys(spec.y, y);
                }
            }
            layer += 1;
            project.tracks.push(document::track(layer, "Generated shapes", TrackKind::Video, vec![clip]));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn particles_are_seeded_and_duration_is_applied() {
        let path = std::env::temp_dir().join(format!("svvm-array-shapes-{}.json", std::process::id()));
        fs::write(&path, r#"{"duration_seconds":2,"seed":9,"shapes":[{"kind":"particle","count":4,"radius":100}]}"#).unwrap();
        let mut a = crate::empty_timeline("test".into(), [1280, 720], [30, 1], 0xff000000, 48_000);
        let mut b = a.clone();
        generate(&mut a, &path).unwrap(); generate(&mut b, &path).unwrap();
        let _ = fs::remove_file(path);
        a.validate().unwrap();
        let positions = |p: &Project| p.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.position_x,c.position_y,c.duration_frames)).collect::<Vec<_>>();
        let points = positions(&a);
        assert_eq!(points.len(), 4);
        assert_eq!(points, positions(&b));
        assert!(points.iter().all(|p| p.2 == 60));
    }
}
