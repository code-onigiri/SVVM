#[path = "kernel_api.rs"]
mod kernel_api;

use crate::document::{self, ClipKind, Project, Shape, ShapeKind, TrackKind};
use kernel_api::{Batch, Geometry, Kind};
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
    let mut batches = Vec::with_capacity(config.shapes.len());
    for spec in &config.shapes {
        let kind = match spec.kind.as_str() {
            "repeat" => Kind::Repeat,
            "circle" => Kind::Circle,
            "cube" => Kind::Cube,
            "particle" => Kind::Particle,
            other => return Err(format!("Unknown generated shape kind: {other}")),
        };
        batches.push(Batch { kind, count: spec.count, radius: spec.radius, x: spec.x, y: spec.y });
    }
    let audio = config.audio_source.as_ref().zip(config.frequency_range);
    if audio.is_some_and(|(_, range)| !range.is_finite() || range <= 0.)
        && batches.iter().any(|batch| batch.kind != Kind::Cube)
    {
        return Err("frequency_range must be positive and finite".into());
    }

    let mut geometry = Vec::<Geometry>::with_capacity(count);
    {
        let image = crate::plugins::native::kernel("generators")?;
        type Compute = unsafe extern "C" fn(*const Batch, usize, f32, u32, u64, *mut Geometry);
        // The checked count includes all three faces of every cube.
        unsafe {
            let compute = image.symbol::<Compute>()?;
            compute(batches.as_ptr(), batches.len(), config.size, config.color_argb, config.seed, geometry.as_mut_ptr());
            geometry.set_len(count);
        }
    }
    let mut geometry = geometry.into_iter();
    for (spec, batch) in config.shapes.iter().zip(batches) {
        for index in 0..spec.count {
            let group = id;
            let faces: &[&str] = if batch.kind == Kind::Cube { &["左", "右", "上"] } else { &["Generated shapes"] };
            for &face in faces {
                let g = geometry.next().unwrap();
                let name = if batch.kind == Kind::Cube {
                    format!("立方体 {} {face}", index + 1)
                } else {
                    format!("{} {}", spec.kind, index + 1)
                };
                let mut clip = document::clip(id, name, 0, duration, ClipKind::Image);
                let mut shape = Shape {
                    kind: match batch.kind {
                        Kind::Circle | Kind::Particle => ShapeKind::Ellipse,
                        Kind::Repeat | Kind::Cube => ShapeKind::Rectangle,
                    },
                    width: g.width,
                    height: g.height,
                    color_argb: g.color_argb,
                    ..Shape::default()
                };
                clip.position_x = g.x;
                clip.position_y = g.y;
                if batch.kind == Kind::Cube {
                    clip.group_id = Some(group);
                    clip.effects.push(document::ClipEffect::Skew {
                        angle_x: g.angle_x, angle_y: g.angle_y,
                        center: Default::default(), center_x: 0., center_y: 0.,
                    });
                } else {
                    if let Some((source, range)) = audio {
                        shape.kind = ShapeKind::AudioSpectrum;
                        shape.audio_spectrum_frequency_range = range;
                        clip.source = Some(source.clone());
                    }
                    if duration > 1 {
                        let keys = |from, to| vec![svvm_core::animation::Keyframe { frame: 0, value: from, interpolation: svvm_core::animation::InterpolationMode::Linear },
                            svvm_core::animation::Keyframe { frame: duration - 1, value: to, interpolation: svvm_core::animation::InterpolationMode::Linear }];
                        clip.scale_keyframes = keys(75., 100.);
                        if batch.kind == Kind::Particle {
                            clip.position_x_keyframes = keys(spec.x, g.x);
                            clip.position_y_keyframes = keys(spec.y, g.y);
                        }
                    }
                }
                clip.shape = Some(shape);
                id += 1;
                layer += 1;
                project.tracks.push(document::track(layer, face, TrackKind::Video, vec![clip]));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cube_faces_stay_grouped_and_shaded_between_batches() {
        let mut project = crate::empty_timeline("test".into(), [1280, 720], [30, 1], 0xff000000, 48_000);
        generate_json(&mut project, r#"{"size":40,"color_argb":2154062948,"shapes":[
            {"kind":"repeat"},{"kind":"cube","count":2,"x":5},{"kind":"circle","radius":9}
        ]}"#).unwrap();
        let clips: Vec<_> = project.tracks.iter().flat_map(|t| &t.clips).collect();
        for (face, (x, y, color)) in clips[4..7].iter().zip([
            (35., 5., 0x80505050), (55., 5., 0x80373737), (45., -10., 0x80646464),
        ]) {
            assert_eq!(face.group_id, Some(clips[4].id));
            assert_eq!((face.position_x, face.position_y), (x, y));
            assert_eq!(face.shape.as_ref().unwrap().color_argb, color);
        }
        assert_ne!(clips[1].group_id, clips[4].group_id);
        assert_eq!(clips[7].position_x, 9.);
    }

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
