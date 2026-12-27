use crate::document::{Clip, ClipAudio, ClipKind};
use std::{collections::BTreeMap, fmt::Write as _};

pub(super) fn read(clip: &mut Clip, props: &BTreeMap<String, String>, section: &str, diagnostics: &mut Vec<String>, fps: f64) -> Result<(), String> {
    let number = |key: &str| -> Result<Option<f64>, String> {
        props.get(key).map(|raw| raw.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("invalid EXO {key} in [{section}]"))).transpose()
    };
    if props.get("_name").is_some_and(|name| name == "標準再生") {
        if let Some(value) = number("音量")? { clip.sound.volume = value as f32; }
        if let Some(value) = number("左右")? { clip.sound.pan = value as f32; }
        if !clip.sound.validate() { return Err(format!("unsupported EXO audio settings in [{section}]")); }
        return Ok(());
    }
    let media = matches!(clip.kind, ClipKind::Audio | ClipKind::Video);
    if let Some(position) = number("再生位置")? {
        if !media || position < 0.0 || !fps.is_finite() || fps <= 0.0 {
            diagnostics.push(format!("unsupported EXO playback position in [{section}]"));
        } else {
            let frames = if matches!(clip.kind, ClipKind::Video) { position - 1.0 } else { position * fps };
            if frames < 0.0 || frames > u64::MAX as f64 { return Err(format!("invalid EXO playback position in [{section}]")); }
            clip.source_start_frame = frames.round() as u64;
        }
    }
    if let Some(speed) = number("再生速度")? {
        if media && speed > 0.0 { clip.playback.percent = speed as f32; }
        else { diagnostics.push(format!("unsupported EXO playback speed in [{section}]")); }
    }
    if let Some(looped) = props.get("ループ再生") {
        match looped.as_str() {
            "0" => clip.playback.looped = false,
            "1" if media => clip.playback.looped = true,
            _ => diagnostics.push(format!("unsupported EXO loop setting in [{section}]")),
        }
    }
    Ok(())
}

pub(super) fn write(clip: &Clip, text: &mut String, playback: bool, fps: f64) -> Result<(), String> {
    if playback {
        if clip.sound.volume != ClipAudio::default().volume { writeln!(text, "音量={}", clip.sound.volume).unwrap(); }
        if clip.sound.pan != 0.0 { writeln!(text, "左右={}", clip.sound.pan).unwrap(); }
        return Ok(());
    }
    let media = matches!(clip.kind, ClipKind::Audio | ClipKind::Video);
    if !media {
        if clip.source_start_frame != 0 || clip.playback.percent != 100.0 || clip.playback.looped || clip.playback.preserve_pitch {
            return Err("EXO cannot represent playback settings for this clip".into());
        }
        return Ok(());
    }
    if clip.playback.preserve_pitch { return Err("EXO cannot represent pitch preservation".into()); }
    if clip.source_start_frame != 0 {
        if !fps.is_finite() || fps <= 0.0 { return Err("invalid EXO frame rate".into()); }
        if matches!(clip.kind, ClipKind::Video) {
            writeln!(text, "再生位置={}", clip.source_start_frame.checked_add(1).ok_or("invalid video offset")?).unwrap();
        } else {
            writeln!(text, "再生位置={:.9}", clip.source_start_frame as f64 / fps).unwrap();
        }
    }
    if clip.playback.percent != 100.0 { writeln!(text, "再生速度={}", clip.playback.percent).unwrap(); }
    if clip.playback.looped { writeln!(text, "ループ再生=1").unwrap(); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document;

    #[test]
    fn audio_and_video_playback_roundtrip() {
        for (kind, source_pos, stored_frame) in [(ClipKind::Video, "2", 1), (ClipKind::Audio, "1.00", 60)] {
            let mut clip = document::clip(1, "", 0, 20, kind);
            let props = BTreeMap::from([
                ("再生位置".into(), source_pos.into()), ("再生速度".into(), "150".into()), ("ループ再生".into(), "1".into()),
            ]);
            read(&mut clip, &props, "0.0", &mut Vec::new(), 60.0).unwrap();
            assert_eq!(clip.source_start_frame, stored_frame);
            assert_eq!(clip.playback.percent, 150.0);
            assert!(clip.playback.looped);
            let mut media = String::new();
            write(&clip, &mut media, false, 60.0).unwrap();
            let encoded = media.lines().map(|line| line.split_once('=').unwrap())
                .map(|(key, value)| (key.to_owned(), value.to_owned())).collect();
            let mut restored = document::clip(2, "", 0, 20, kind);
            read(&mut restored, &encoded, "0.0", &mut Vec::new(), 60.).unwrap();
            assert_eq!(restored.source_start_frame, stored_frame);
            assert!(media.contains("ループ再生=1"));
        }
        let mut clip = document::clip(1, "", 0, 20, ClipKind::Audio);
        let props = BTreeMap::from([("音量".into(), "75".into()), ("左右".into(), "-20".into()), ("_name".into(), "標準再生".into())]);
        read(&mut clip, &props, "0.1", &mut Vec::new(), 60.0).unwrap();
        let mut output = String::new();
        write(&clip, &mut output, true, 60.0).unwrap();
        assert!(output.contains("音量=75"));
        assert!(output.contains("左右=-20"));
    }
}
