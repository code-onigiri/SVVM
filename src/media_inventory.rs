use crate::document::{ClipKind, Project};
use std::collections::HashSet;

pub(crate) fn render(project: &Project) -> String {
    let mut output = String::from("\u{feff}");
    let mut seen = HashSet::new();
    render_project(project, &mut seen, &mut output);
    output
}

fn render_project(project: &Project, seen: &mut HashSet<(u8, String)>, output: &mut String) {
    for clip in project.tracks.iter().flat_map(|track| &track.clips) {
        let Some(source) = clip.source.as_deref() else {
            continue;
        };
        let media_type = match clip.kind {
            ClipKind::Video => (0, "動画"),
            ClipKind::Image => (1, "画像"),
            ClipKind::Audio => (2, "音声"),
            ClipKind::Text => (3, "その他"),
        };
        if !seen.insert((media_type.0, source.to_owned())) {
            continue;
        }
        write_row(output, &[media_type.1, source, "", "", &clip.remark]);
    }
    for clip in project.tracks.iter().flat_map(|track| &track.clips) {
        let Some(source) = clip.transition_rule_file.as_deref() else { continue };
        if seen.insert((1, source.to_owned())) {
            write_row(output, &["画像", source, "", "", &clip.remark]);
        }
    }
    for scene in &project.additional_scenes {
        render_project(scene, seen, output);
    }
}

fn write_row(output: &mut String, fields: &[&str]) {
    for (index, field) in fields.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        if field.bytes().any(|byte| matches!(byte, b',' | b'"' | b'\r' | b'\n')) {
            output.push('"');
            for character in field.chars() {
                if character == '"' {
                    output.push('"');
                }
                output.push(character);
            }
            output.push('"');
        } else {
            output.push_str(field);
        }
    }
    output.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, Track, TrackKind};

    fn clip(source: &str, kind: ClipKind, remark: &str) -> Clip {
        Clip { portrait: None, source: Some(source.into()), hidden: true, remark: remark.into(),
        ..crate::document::clip(1, "", 0, 1, kind) }
    }

    fn project(clips: Vec<Clip>, additional_scenes: Vec<Project>) -> Project {
        Project {
            schema_version: 1, title: String::new(), width: 1, height: 1,
            camera: None,
            frame_rate_num: 30, frame_rate_den: 1, scale: 100.0, rotation: 0.0,
            audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
            position_x: 0.0, position_y: 0.0, opacity: 100.0,
            background_argb: 0xff00_0000, pronunciation: Default::default(),
            voice_characters: Default::default(), additional_scenes,
            current_frame: 0, grid: None,
            selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
            collapsed_groups: Vec::new(),
            tracks: vec![Track {
                audio: Default::default(),
                id: 1, name: String::new(), kind: TrackKind::Video,
                visible: false, muted: true, color_argb: crate::document::DEFAULT_TRACK_COLOR,
                volume: 100.0, clips,
            }],
        }
    }

    #[test]
    fn inventories_unique_paths_across_scenes_and_quotes_csv() {
        let source = "media/clip, \"one\".mp4";
        let project = project(
            vec![clip(source, ClipKind::Video, "note, \"quoted\""), clip(source, ClipKind::Video, "duplicate")],
            vec![project(
                vec![
                    clip(source, ClipKind::Video, "other scene duplicate"),
                    clip("./media/clip, \"one\".mp4", ClipKind::Video, ""),
                    clip(source, ClipKind::Audio, ""),
                ],
                Vec::new(),
            )],
        );
        assert_eq!(
            render(&project),
            "\u{feff}動画,\"media/clip, \"\"one\"\".mp4\",,,\"note, \"\"quoted\"\"\"\r\n動画,\"./media/clip, \"\"one\"\".mp4\",,,\r\n音声,\"media/clip, \"\"one\"\".mp4\",,,\r\n"
        );
    }

    #[test]
    fn inventories_rule_images_without_clip_media() {
        let mut timeline = project(vec![], vec![]);
        let mut rule = crate::document::clip(10, "transition", 0, 1, ClipKind::Image);
        rule.transition_rule_file = Some("rule.png".into());
        timeline.tracks[0].clips.push(rule);
        assert!(render(&timeline).contains("画像,rule.png,,,\r\n"));
    }
}
