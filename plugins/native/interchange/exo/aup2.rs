use super::{Fields, Objects, alias, build_scene, check_scene, decode_sections, publish};
use crate::document::{ClipKind, Project};
use std::{collections::BTreeMap, fmt::Write, fs, path::Path};

pub(crate) fn import_aup2(input: &Path) -> Result<Project, String> {
    let text = fs::read_to_string(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let (project, issues) = decode_sections(input, &text, true, true)?;
    if !issues.is_empty() { return Err(issues.join("\n")); }
    Ok(project)
}

pub(super) fn scenes(input: &Path, header: Fields, headers: BTreeMap<u32, Fields>, objects: Objects) -> Result<(Project, Vec<String>), String> {
    if !headers.contains_key(&0) { return Err("missing [scene.0]".into()); }
    let active = header.get("display.scene").map_or(Ok(0), |s| s.parse::<u32>()).map_err(|_| "invalid display.scene")?;
    let selected = headers.keys().position(|&k| k == active).ok_or("unknown display.scene")?;
    let mut grouped = BTreeMap::<u32, Objects>::new();
    for (id, object) in objects {
        let scene = object.0.as_ref().and_then(|f| f.get("scene")).map_or(Ok(0), |v| v.parse::<u32>()).map_err(|_| "invalid object scene")?;
        if !headers.contains_key(&scene) { return Err(format!("unknown scene {scene} for object [{id}]")); }
        grouped.entry(scene).or_default().insert(id, object);
    }
    let mut issues = Vec::new();
    let mut scenes = headers.into_iter().map(|(index, mut fields)| {
        if fields.get("scene").is_some_and(|s| s.parse() != Ok(index)) { return Err(format!("scene index mismatch in [scene.{index}]")); }
        fields.insert("scene".into(), index.to_string());
        for (key, target) in [("video.width", "width"), ("video.height", "height"), ("video.rate", "rate"), ("video.scale", "scale"), ("audio.rate", "audio_rate")] {
            let value = fields.remove(key).ok_or_else(|| format!("missing {key} in [scene.{index}]"))?;
            fields.insert(target.into(), value);
        }
        let cursor = fields.get("cursor.frame").map_or(Ok(0), |s| s.parse::<u64>()).map_err(|_| "invalid cursor.frame")?;
        let (mut scene, mut diagnostics) = build_scene(input, fields, grouped.remove(&index).unwrap_or_default(), true)?;
        scene.current_frame = cursor;
        issues.append(&mut diagnostics);
        Ok(scene)
    });
    let mut root = scenes.next().unwrap()?;
    root.additional_scenes = scenes.collect::<Result<_, String>>()?;
    root.selected_timeline_index = selected;
    root.validate()?;
    Ok((root, issues))
}

// ExEdit2 can put the same movie source on two adjacent layers with distinct renderers.
pub(super) fn separate_audio(project: &mut Project) {
    for i in 1..project.tracks.len() {
        let (before, after) = project.tracks.split_at_mut(i);
        let audio = &after[0].clips;
        for video in before[i - 1].clips.iter_mut().filter(|c| matches!(c.kind, ClipKind::Video)) {
            let index = audio.partition_point(|c| c.start_frame < video.start_frame);
            if audio.get(index).is_some_and(|c| matches!(c.kind, ClipKind::Audio) && c.start_frame == video.start_frame
                && c.duration_frames == video.duration_frames && c.source == video.source && c.source_start_frame == video.source_start_frame) {
                video.sound.volume = 0.;
            }
        }
    }
}

pub(crate) fn export_aup2(project: &Project, output: &Path) -> Result<(), String> {
    project.validate()?;
    let path = std::path::absolute(output).map_err(|e| e.to_string())?;
    let path = path.to_str().ok_or("invalid AUP2 path")?;
    if path.contains(['\n', '\r']) { return Err("invalid AUP2 path".into()); }
    let mut data = format!("[project]\nfile={path}\ndisplay.scene={}\n", project.selected_timeline_index);
    let mut id = 0;
    for (index, scene) in std::iter::once(project).chain(&project.additional_scenes).enumerate() {
        check_scene(scene)?;
        if scene.title.contains(['\n', '\r', '\0']) { return Err("invalid scene name".into()); }
        writeln!(data, "[scene.{index}]\nscene={index}\nname={}\nvideo.width={}\nvideo.height={}\nvideo.rate={}\nvideo.scale={}\naudio.rate={}\ncursor.frame={}\ndisplay.order={index}",
            scene.title, scene.width, scene.height, scene.frame_rate_num, scene.frame_rate_den, scene.audio_sample_rate, scene.current_frame).unwrap();
        id = alias::write_objects(scene, &mut data, Some(index), id)?;
    }
    publish(output, data.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scene_rates_and_linked_sound() {
        let data = "[project]\ndisplay.scene=4\n[scene.0]\nname=Root\nvideo.width=1280\nvideo.height=720\nvideo.rate=30\nvideo.scale=1\naudio.rate=44100\n[scene.4]\nname=Scene B\nvideo.width=640\nvideo.height=480\nvideo.rate=60000\nvideo.scale=1001\naudio.rate=48000\n";
        let mut text = data.to_owned();
        for (i, effect) in ["標準描画", "音声再生"].iter().enumerate() {
            writeln!(text, "[{i}]\nscene=4\nlayer={i}\nframe=4,33\n[{i}.0]\neffect.name=動画ファイル\nファイル=source.mp4\n再生位置=1.001,1.485,再生範囲,0\n音声付き=1\n[{i}.1]\neffect.name={effect}").unwrap();
        }
        let (p, issues) = decode_sections(Path::new("a.aup2"), &text, true, true).unwrap();
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!((p.selected_timeline_index, p.audio_sample_rate), (1, 44100));
        let scene = &p.additional_scenes[0];
        assert_eq!(scene.title, "Scene B");
        assert_eq!(scene.tracks[0].clips[0].source_start_frame, 60);
        assert_eq!(scene.tracks[0].clips[0].sound.volume, 0.);
        assert!(matches!(scene.tracks[1].clips[0].kind, ClipKind::Audio));
        assert!(decode_sections(Path::new("a.aup2"), &text.replace("scene=4\nlayer", "scene=8\nlayer"), true, true).is_err());
    }
}
