use std::path::Path;

use crate::document::{Clip, ClipKind, PortraitRole, Project, VoiceProfile};

pub(super) fn create(
    project: &Project,
    character: &str,
    profile: &VoiceProfile,
    role: PortraitRole,
) -> Result<Clip, String> {
    let duration = 300;
    project.current_frame.checked_add(duration).ok_or("タイムラインの範囲を超えます。")?;
    let id = project.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id)
        .max().unwrap_or(0).checked_add(1).ok_or("アイテムIDが不足しています。")?;
    let mut item = crate::document::clip(id, character, project.current_frame, duration, ClipKind::Image);
    if role == PortraitRole::Expression {
        item.name.push_str(" 表情");
        if let Some(defaults) = profile.defaults() {
            defaults.apply_face(&mut item)?;
            if let Some(face) = item.voice_face.take() {
                item.source = face.source;
                item.effects = face.effects;
            }
        }
    }
    if item.source.is_none() {
        let dir = profile.portrait().ok_or_else(|| format!("{character} のキャラクター設定で立ち絵フォルダーを指定してください。"))?;
        item.source = Some(crate::lipsync::pose_path(Path::new(dir), "closed.png").to_string_lossy().into_owned());
    }
    if let Some(path) = &item.source && !Path::new(path).is_file() {
        return Err(format!("立ち絵画像が見つかりません: {path}"));
    }
    item.follow_expressions = role == PortraitRole::Base;
    item.portrait = Some(crate::document::PortraitClip {
        character: character.to_owned(), role, hide_when_no_speech: false,
    });

    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::VoiceFace;

    fn directory() -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "svvm-character-item-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn creates_expression_from_retimed_profile_face_and_base_from_closed_image() {
        let dir = directory();
        let closed = dir.join("closed.png");
        let face = dir.join("face.png");
        std::fs::write(&closed, []).unwrap();
        std::fs::write(&face, []).unwrap();

        let mut defaults = crate::voice_defaults::Defaults::default();
        let mut sample = crate::document::clip(900, "", 10, 20, ClipKind::Audio);
        sample.voice = Some(crate::document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "A".into(), speaker: 1, text: "声".into(), spoken_text: "声".into(),
            custom_style: false, custom_reading: false, custom_tuning: Default::default(),
            tuning: None, timed_duration: None,
        });
        sample.voice_face = Some(Box::new(VoiceFace { source: Some(face.to_string_lossy().into_owned()), effects: Vec::new() }));
        sample.shared_keyframes.push(15);
        defaults.capture(crate::voice_defaults::Part::Face, &sample).unwrap();
        let profile = VoiceProfile::Configured { source: Default::default(),
            style: 1, tuning: Default::default(), portrait: Some(dir.to_string_lossy().into_owned()), defaults: Some(Box::new(defaults)),
        };
        let mut project = Project::sample();
        project.current_frame = 42;
        let base = create(&project, "A", &profile, PortraitRole::Base).unwrap();
        assert_eq!((base.start_frame, base.duration_frames, base.source.as_deref()), (42, 300, Some(closed.to_str().unwrap())));
        assert!(base.follow_expressions);

        let expression = create(&project, "A", &profile, PortraitRole::Expression).unwrap();
        assert_eq!(expression.source.as_deref(), Some(face.to_str().unwrap()));
        assert_eq!(expression.portrait.as_ref().unwrap().role, PortraitRole::Expression);
        assert_eq!(expression.shared_keyframes, vec![117]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_portrait_image_is_an_error() {
        let dir = directory();
        let profile = VoiceProfile::Configured { source: Default::default(),
            style: 1, tuning: Default::default(), portrait: Some(dir.to_string_lossy().into_owned()), defaults: None,
        };
        assert!(create(&Project::sample(), "A", &profile, PortraitRole::Base).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
