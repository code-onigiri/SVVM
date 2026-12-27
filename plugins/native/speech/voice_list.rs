use crate::document::Project;
use std::fmt::Write;

pub(crate) fn render(project: &Project) -> String {
    let mut output = String::from("\u{feff}");
    row(&mut output, &["フレーム", "時間", "レイヤー", "キャラクター", "セリフ", "発音", "ファイル", "シーン名", "シーンID"]);
    render_scene(project, 0, &mut output);
    for (index, scene) in project.additional_scenes.iter().enumerate() {
        render_scene(scene, index + 1, &mut output);
    }
    output
}

fn render_scene(project: &Project, scene_index: usize, output: &mut String) {
    for (track_index, track) in project.tracks.iter().enumerate() {
        for clip in &track.clips {
            let Some(voice) = &clip.voice else { continue };
            let frame = clip.start_frame.to_string();
            let time = timeline_time(clip.start_frame, project.frame_rate_num, project.frame_rate_den);
            let layer = track_index.to_string();
            let scene_id = scene_index.to_string();
            row(output, &[
                &frame, &time, &layer, &voice.character, &voice.text, &voice.spoken_text,
                clip.source.as_deref().unwrap_or(""), &project.title, &scene_id,
            ]);
        }
    }
}

pub(crate) fn timeline_time(frame: u64, fps_num: u32, fps_den: u32) -> String {
    let ticks_per_second = 10_000_000u128;
    let numerator = u128::from(frame) * u128::from(fps_den) * ticks_per_second;
    let denominator = u128::from(fps_num);
    let ticks = (numerator + denominator / 2) / denominator;
    let whole_seconds = ticks / ticks_per_second;
    let days = whole_seconds / 86_400;
    let hours = whole_seconds / 3_600 % 24;
    let minutes = whole_seconds / 60 % 60;
    let seconds = whole_seconds % 60;
    let fraction = ticks % ticks_per_second;
    let mut time = String::new();
    if days != 0 {
        write!(time, "{days}.").unwrap();
    }
    write!(time, "{hours:02}:{minutes:02}:{seconds:02}").unwrap();
    if fraction != 0 {
        write!(time, ".{fraction:07}").unwrap();
    }
    time
}

fn row(output: &mut String, fields: &[&str]) {
    for (index, field) in fields.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push('"');
        for character in field.chars() {
            if character == '"' {
                output.push('"');
            }
            output.push(character);
        }
        output.push('"');
    }
    output.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::VoiceLine;

    #[test]
    fn writes_all_scenes_with_quoted_fields_and_rational_time() {
        let mut project = Project::sample();
        project.frame_rate_num = 24;
        project.tracks[0].muted = true;
        let clip = &mut project.tracks[0].clips[0];
        clip.start_frame = 1;
        clip.source = Some("voice\"one.wav".into());
        clip.hidden = true;
        clip.voice = Some(VoiceLine { source: Default::default(), character: "キャラ\"A".into(),
        text: "セリフ\n二行目".into(),
        spoken_text: "はつおん".into(),
        custom_reading: true, custom_style: false, timed_duration: None,
        custom_tuning: Default::default(),
        speaker: 3,
        tuning: None, pronounce: None });

        let mut other = Project::sample();
        other.title = "別シーン".into();
        other.tracks[0].clips[0].voice = Some(VoiceLine { source: Default::default(), character: "B".into(), text: "text".into(), spoken_text: "text".into(), speaker: 4,
        custom_reading: false, custom_style: false, timed_duration: None,
        custom_tuning: Default::default(),
        tuning: None, pronounce: None });
        project.additional_scenes.push(other);

        let csv = render(&project);
        assert!(csv.starts_with("\u{feff}\"フレーム\",\"時間\",\"レイヤー\",\"キャラクター\",\"セリフ\",\"発音\",\"ファイル\",\"シーン名\",\"シーンID\"\r\n"));
        assert!(csv.contains("\"1\",\"00:00:00.0416667\",\"0\",\"キャラ\"\"A\",\"セリフ\n二行目\",\"はつおん\",\"voice\"\"one.wav\",\"編集プロジェクト\",\"0\"\r\n"));
        assert!(csv.contains("\"0\",\"00:00:00\",\"0\",\"B\",\"text\",\"text\",\"\",\"別シーン\",\"1\"\r\n"));
    }

    #[test]
    fn timeline_time_formats_days_and_omits_zero_fraction() {
        assert_eq!(timeline_time(86_400, 1, 1), "1.00:00:00");
        assert_eq!(timeline_time(24, 24, 1), "00:00:01");
    }
}
