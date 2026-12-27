pub(crate) use svvm_core::voice_defaults::{Defaults, Part, resize_caption};

pub(crate) fn restore(
    project: &crate::document::Project, selected: &std::collections::BTreeSet<u64>, part: Part,
) -> Result<crate::document::EditCommand, String> {
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    for track in &project.tracks {
        for source in track.clips.iter().filter(|clip| selected.contains(&clip.id)) {
            let voice = match part {
                Part::Caption if source.is_caption() => {
                    let Some((audio, _)) = crate::regenerate::editor_pair(project, source) else { continue };
                    audio
                }
                Part::Caption => continue,
                _ => source,
            };
            let Some(line) = &voice.voice else { continue };
            let Some(data) = project.voice_characters.get(&line.character)
                .and_then(|profile| profile.defaults()).filter(|d| d.has(part)) else { continue };
            if source.preview_locked { return Err("選択したボイスがロックされています。".into()); }
            let mut target = source.clone();
            data.apply_part(part, &mut target)?;
            if part == Part::Audio && source.voice_face.is_some() {
                target.shared_keyframes.extend_from_slice(&source.shared_keyframes);
                target.shared_keyframes.sort_unstable();
                target.shared_keyframes.dedup();
            }
            remove.push((track.id, source.id));
            insert.push((track.id, target));
        }
    }
    if remove.is_empty() {
        return Err("変更対象がありません。選択したボイスと登録済みの既定値を確認してください。".into());
    }
    Ok(crate::document::EditCommand::ReplaceClips { remove, insert, moves: Default::default() })
}

#[test]
fn restore_selected_voices_uses_each_profile_and_keeps_recordings_and_captions() {
    use crate::document::{clip, ClipKind, History, Project, Track, VoiceLine, VoiceProfile};
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
    for (id, name, volume) in [(1, "A", 35.), (3, "B", 80.)] {
        let mut voice = clip(id, name, id * 20, 20, ClipKind::Audio);
        voice.source = Some(format!("{name}.wav"));
        voice.group_id = Some(id);
        voice.voice = Some(VoiceLine { source: Default::default(), character: name.into(), text: "声".into(), spoken_text: "声".into(), speaker: 3,
        timed_duration: None, custom_style: false, custom_reading: false, custom_tuning: Default::default(), tuning: None, pronounce: None });
        project.tracks[0].clips.push(voice.clone());
        let mut text = clip(id + 1, "字幕", id * 20, 20, ClipKind::Text);
        text.group_id = Some(id);
        project.tracks[1].clips.push(text.clone());
        let mut data = Defaults::default();
        voice.sound.volume = volume;
        text.position_x = volume;
        data.capture(Part::Audio, &voice).unwrap();
        data.capture(Part::Caption, &text).unwrap();
        project.voice_characters.insert(name.into(), VoiceProfile::Configured { source: Default::default(),
            style: 3, tuning: Default::default(), portrait: None, defaults: Some(Box::new(data)),
        });
    }
    let mut history = History::default();
    let selected = [1,2,3,4].into_iter().collect();
    let command = restore(&project, &selected, Part::Audio).unwrap();
    history.execute(&mut project, command).unwrap();
    assert_eq!(project.tracks[0].clips[0].sound.volume, 35.);
    assert_eq!(project.tracks[0].clips[1].sound.volume, 80.);
    assert_eq!(project.tracks[0].clips[1].source.as_deref(), Some("B.wav"));
    assert_eq!(project.tracks[1].clips[0].position_x, 0.);
    let command = restore(&project, &selected, Part::Caption).unwrap();
    history.execute(&mut project, command).unwrap();
    assert_eq!(project.tracks[1].clips[1].position_x, 80.);
    assert_eq!(project.tracks[1].clips[1].name, "字幕");
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[1].position_x, 0.);
    assert_eq!(project.tracks[0].clips[1].sound.volume, 80.);
    project.tracks[0].clips[1].preview_locked = true;
    assert!(restore(&project, &selected, Part::Audio).is_err());
}
