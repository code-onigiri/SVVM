use crate::document::{ClipKind, Project, TrackKind, TransformProperty};
use svvm_core::animation::{InterpolationMode, Keyframe};
use serde::Deserialize;
use std::{fs, path::Path};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default = "grapheme")]
    unit: String,
    #[serde(default = "typing")]
    preset: String,
    #[serde(default = "default_stagger")]
    stagger_frames: u64,
    #[serde(default = "default_duration")]
    duration_frames: u64,
    #[serde(default)]
    rotation_degrees: f32,
    #[serde(default = "default_scale")]
    scale_percent: f32,
    #[serde(default)]
    path: Vec<[f32; 2]>,
    #[serde(default)]
    orient_to_path: bool,
}

fn grapheme() -> String { "grapheme".into() }
fn typing() -> String { "typing".into() }
fn default_stagger() -> u64 { 2 }
fn default_duration() -> u64 { 8 }
fn default_scale() -> f32 { 100. }

/// Expand an editable text clip into independently editable animated text clips.
pub(crate) fn apply(project: &mut Project, clip_id: u64, config: &Path) -> Result<(), String> {
    apply_json(project, clip_id, &fs::read(config).map_err(|e| e.to_string())?)
}

pub(super) fn apply_json(project: &mut Project, clip_id: u64, data: &[u8]) -> Result<(), String> {
    let config: Config = serde_json::from_slice(data)
        .map_err(|e| format!("Invalid letter motion config: {e}"))?;
    expand(project, clip_id, config)
}

fn expand(project: &mut Project, clip_id: u64, config: Config) -> Result<(), String> {
    if !matches!(config.unit.as_str(), "grapheme" | "word" | "line")
        || !matches!(config.preset.as_str(), "typing" | "bounce")
        || config.duration_frames == 0 || !TransformProperty::Rotation.range().contains(&config.rotation_degrees)
        || !TransformProperty::Scale.range().contains(&config.scale_percent) || config.scale_percent <= 0.
        || config.path.len() == 1 || (config.orient_to_path && config.path.is_empty())
        || config.path.iter().any(|p| !TransformProperty::PositionX.range().contains(&p[0])
            || !TransformProperty::PositionY.range().contains(&p[1])) {
        return Err("Invalid letter motion settings".into());
    }
    let mut lengths = Vec::with_capacity(config.path.len());
    let mut total = 0_f64;
    for pair in config.path.windows(2) {
        let dx = f64::from(pair[1][0]) - f64::from(pair[0][0]);
        let dy = f64::from(pair[1][1]) - f64::from(pair[0][1]);
        let next = total + dx.hypot(dy);
        if next <= total { return Err("Path segments must have positive length".into()); }
        lengths.push((total, next));
        total = next;
    }
    let (track_index, source_index) = project.tracks.iter().enumerate().find_map(|(ti, track)|
        track.clips.iter().position(|clip| clip.id == clip_id).map(|ci| (ti, ci)))
        .ok_or_else(|| format!("Clip {clip_id} not found"))?;
    let source = &project.tracks[track_index].clips[source_index];
    if !matches!(source.kind, ClipKind::Text) { return Err("Letter motion requires a text clip".into()); }
    if source.preview_locked || source.hidden || !source.decorations.is_empty() || source.timer.is_some() {
        return Err("Select a visible, unlocked caption without range decorations".into());
    }
    if source.animation_frames().next().is_some() {
        return Err("Letter motion requires a caption without existing keyframes".into());
    }
    source.start_frame.checked_add(source.duration_frames).ok_or("Letter motion timing overflow")?;
    let chunks = split_units(&source.name, &config.unit)?;
    let count = chunks.iter().filter(|s| !s.trim().is_empty()).count();
    if count == 0 { return Err("Text clip has no visible text".into()); }
    let max_clip_id = project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0);
    let max_track_id = project.tracks.iter().map(|t| t.id).max().unwrap_or(0);
    if count > 4096 || config.stagger_frames.saturating_mul((count - 1) as u64) >= source.duration_frames {
        return Err("Too many units or stagger exceeds caption duration".into());
    }
    max_track_id.checked_add(count as u64).ok_or("Track ID range exhausted")?;
    let mut generated = Vec::with_capacity(count);
    let em = source.text_style.as_ref().map_or(48., |s| f32::from(s.font_size)) * source.scale / 100.;
    let width = |s: &str| {
        let parsed = crate::caption_tags::parse(s, None, &[]);
        parsed.as_ref().map_or(s, |p| p.text.as_str()).graphemes(true)
            .map(|g| if g.is_ascii() { 0.55 } else { 1. }).sum::<f32>() * em
    };
    let horizontal = lengths.is_empty() && config.unit != "line";
    let mut template = source.clone();
    template.name.clear();
    let mut lines = chunks.split(|s| *s == "\n");
    let rows = lines.clone().count();
    let mut row = 0;
    let mut line_start = || if horizontal {
        -lines.next().unwrap().iter().map(|s| width(s)).sum::<f32>() / 2.
    } else { 0. };
    let mut cursor = line_start();
    for &text in &chunks {
        if text == "\n" {
            row += 1;
            cursor = line_start();
            continue;
        }
        let advance = if horizontal { width(text) } else { 0. };
        cursor += advance;
        if text.trim().is_empty() { continue; }
        let i = generated.len();
        let id = max_clip_id.checked_add(i as u64 + 1).ok_or("Clip ID range exhausted")?;
        let offset = config.stagger_frames.checked_mul(i as u64).ok_or("Letter motion timing overflow")?;
        let start = source.start_frame.checked_add(offset).ok_or("Letter motion timing overflow")?;
        let remaining = source.duration_frames.saturating_sub(offset).max(1);
        let duration = config.duration_frames.min(remaining).max(1);
        let mut clip = template.clone();
        clip.id = id;
        clip.name = text.to_owned();
        clip.start_frame = start;
        clip.duration_frames = remaining;
        clip.group_id = None;
        let mut angle = 0.;
        if !lengths.is_empty() {
            let distance = total * (i as f64 / count.saturating_sub(1).max(1) as f64);
            // At a vertex use the outgoing tangent, except at the final endpoint.
            let segment = lengths.partition_point(|&(_, end)| end <= distance).min(lengths.len() - 1);
            let (from, to) = lengths[segment];
            let t = (distance - from) / (to - from);
            let [x, y] = config.path[segment].map(f64::from);
            let [u, v] = config.path[segment + 1].map(f64::from);
            clip.position_x = (x + (u - x) * t) as f32;
            clip.position_y = (y + (v - y) * t) as f32;
            if config.orient_to_path {
                angle = (v - y).atan2(u - x).to_degrees() as f32;
                clip.rotation += angle;
            }
        } else {
            clip.position_x += cursor - advance / 2.;
            clip.position_y += (row as f32 - (rows - 1) as f32 / 2.) * em;
        }
        let end = start + duration - 1;
        if duration > 1 && config.preset == "typing" {
            clip.opacity_keyframes = vec![key(start, 0.), key(end, source.opacity)];
        } else if duration > 1 {
            clip.scale_keyframes = vec![key(start, config.scale_percent)];
            if duration > 2 { clip.scale_keyframes.push(key(start + duration / 2, source.scale * 1.2)); }
            clip.scale_keyframes.push(key(end, source.scale));
            clip.rotation_keyframes = vec![key(start, config.rotation_degrees + angle), key(end, clip.rotation)];
        }
        if !TransformProperty::PositionX.range().contains(&clip.position_x)
            || !TransformProperty::PositionY.range().contains(&clip.position_y)
            || !TransformProperty::Rotation.range().contains(&clip.rotation)
            || clip.rotation_keyframes.iter().any(|k| !TransformProperty::Rotation.range().contains(&k.value))
            || clip.scale_keyframes.iter().any(|k| !TransformProperty::Scale.range().contains(&k.value)) {
            return Err("Generated letter motion exceeds transform limits".into());
        }
        generated.push(crate::document::track(max_track_id + i as u64 + 1, "Letter motion", TrackKind::Text, vec![clip]));
    }
    project.tracks[track_index].clips[source_index].hidden = true;
    project.tracks.extend(generated);
    if let Err(error) = project.validate() {
        project.tracks.truncate(project.tracks.len() - count);
        project.tracks[track_index].clips[source_index].hidden = false;
        return Err(error);
    }
    Ok(())
}

fn key(frame: u64, value: f32) -> Keyframe {
    Keyframe { frame, value, interpolation: InterpolationMode::Linear }
}

fn split_units<'a>(text: &'a str, unit: &str) -> Result<Vec<&'a str>, String> {
    let mut units = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if index > 0 { units.push("\n"); }
        let mut rest = line;
        let mut start = rest;
        let mut whitespace = None;
        while !rest.is_empty() {
            let token = if rest.starts_with('<') {
                let tag = rest.find('>').map(|end| &rest[..=end])
                    .filter(|tag| !line[..line.len() - rest.len()].ends_with('\\')
                        && !tag[1..].contains('<')
                        && crate::caption_tags::parse(tag, None, &[]).is_some_and(|p| p.ruby.len() == 1))
                    .ok_or("Letter motion supports only complete, unescaped ruby tags")?;
                tag
            } else {
                rest.graphemes(true).next().unwrap()
            };
            let space = token.trim().is_empty();
            if unit == "grapheme" {
                units.push(token);
            } else if unit == "word" && whitespace.is_some_and(|previous| previous != space) {
                units.push(&start[..start.len() - rest.len()]);
                start = rest;
            }
            whitespace = Some(space);
            rest = &rest[token.len()..];
        }
        if unit != "grapheme" { units.push(start); }
    }
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Project;
    use std::fs;

    #[test]
    fn follows_arc_length_with_tangent_on_both_bounce_keys() {
        for (unit, text) in [("word", "A <rbNew York,NY> C"), ("line", "A\n<rbNew York,NY>\nC")] {
            let mut project = Project::sample();
            let source = crate::document::clip(77, text, 10, 30, ClipKind::Text);
            project.tracks = vec![crate::document::track(1, "Text", TrackKind::Text, vec![source])];
            let config = serde_json::json!({"unit":unit,"preset":"bounce","rotation_degrees":-15,
                "path":[[0,0],[10,0],[10,30]],"orient_to_path":true});
            expand(&mut project, 77, serde_json::from_value(config).unwrap()).unwrap();
            let middle = &project.tracks[2].clips[0];
            assert_eq!(middle.name, "<rbNew York,NY>");
            assert_eq!((middle.start_frame, middle.position_x, middle.position_y), (12, 10., 10.));
            assert_eq!(middle.rotation_keyframes.iter().map(|k| k.value).collect::<Vec<_>>(), [75., 90.]);
            let last = &project.tracks[3].clips[0];
            assert_eq!((last.position_y, last.rotation), (30., 90.));
        }
    }

    #[test]
    fn rejects_broken_paths_and_markup_without_hiding_original() {
        let mut project = Project::sample();
        let source = crate::document::clip(77, "AB", 10, 30, ClipKind::Text);
        project.tracks = vec![crate::document::track(1, "Text", TrackKind::Text, vec![source])];
        for json in [r#"{"path":[[1,2]]}"#, r#"{"path":[[0,0],[0,0]]}"#,
            r#"{"path":[[0,0],[100001,0]]}"#, r#"{"orient_to_path":true}"#] {
            assert!(expand(&mut project, 77, serde_json::from_str(json).unwrap()).is_err());
        }
        project.tracks[0].clips[0].position_x = 100_000.;
        assert!(expand(&mut project, 77, serde_json::from_str("{}").unwrap()).is_err());
        assert!(!project.tracks[0].clips[0].hidden);
        project.tracks[0].clips[0].position_x = 0.;
        for text in ["<#ff0000>AB", "<rb未完", r"\<rb東京,とうきょう>"] {
            project.tracks[0].clips[0].name = text.into();
            assert!(expand(&mut project, 77, serde_json::from_str("{}").unwrap()).is_err());
            assert!(!project.tracks[0].clips[0].hidden);
            assert_eq!(project.tracks.len(), 1);
        }
    }

    #[test]
    fn expands_graphemes_with_stagger_and_editable_keys() {
        let mut project = Project::sample();
        let source = crate::document::clip(77, "か\u{3099}🙂", 10, 30, ClipKind::Text);
        project.tracks = vec![crate::document::track(1, "Text", TrackKind::Text, vec![source])];
        let path = std::env::temp_dir().join(format!("svvm-letter-motion-{}.json", std::process::id()));
        fs::write(&path, r#"{"unit":"grapheme","preset":"bounce","stagger_frames":3,"duration_frames":8}"#).unwrap();
        apply(&mut project, 77, &path).unwrap();
        let _ = fs::remove_file(path);
        assert!(project.tracks[0].clips[0].hidden);
        project.validate().unwrap();
        assert_eq!(project.tracks[1..].iter().map(|t| t.clips[0].name.as_str()).collect::<Vec<_>>(), ["か\u{3099}", "🙂"]);
        assert_eq!(project.tracks[2].clips[0].start_frame, 13);
        assert_eq!(split_units("<rb東京,とうきょう>へ", "grapheme").unwrap(), ["<rb東京,とうきょう>", "へ"]);
        assert_eq!(project.tracks[1].clips[0].scale_keyframes[0].frame, 10);
        assert_eq!(project.tracks[1].clips[0].rotation_keyframes.len(), 2);
    }
}
