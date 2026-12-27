use super::*;
use crate::document::{ClipEffect, VoiceFace};

// Reuse only the image: timings and animated effects belong to the target line.
pub(crate) fn assign_faces(project: &Project, example: u64, mut ids: HashSet<u64>) -> Result<Vec<EditCommand>, String> {
    let clips = || project.tracks.iter().flat_map(|t| &t.clips);
    let sample = clips().find(|c| c.id == example).ok_or("Unknown example clip")?;
    let speaker = &sample.voice.as_ref().ok_or("Expected a voice example")?.character;
    let source = sample.voice_face.as_ref().and_then(|f| f.source.as_ref()).ok_or("Example has no face image")?;
    let mut edits = Vec::new();
    for clip in clips() {
        if !ids.remove(&clip.id) { continue; }
        if clip.voice.as_ref().is_none_or(|v| &v.character != speaker) {
            return Err(format!("Clip {} must be a voice of {speaker}", clip.id));
        }
        if clip.preview_locked || clip.voice_face.as_ref().is_some_and(|face| face.source.is_some()) { continue; }
        let mut face = clip.voice_face.as_deref().cloned().unwrap_or_default();
        face.source = Some(source.clone());
        edits.push(face.edit(clip.id));
    }
    if !ids.is_empty() { return Err("Unknown voice ID".into()); }
    Ok(edits)
}

fn reaction(text: &str, height: u32) -> VoiceFace {
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let (seconds, x, y) = if has(&["怒", "許さ", "ふざけ", "こら", "怖", "こわ"]) {
        (0.16, 0.009, 0.) // shake
    } else if has(&["悲し", "残念", "つらい", "泣", "…", "・・・"]) {
        (1.6, 0., 0.012) // slump
    } else if has(&["笑", "ｗｗ", "ww", "やった", "嬉し", "うれし", "楽しい"]) {
        (0.32, 0., -0.018)
    } else if text.contains(['!', '！']) {
        (0.46, 0., -0.028)
    } else if text.contains(['?', '？']) {
        (0.9, 0.012, -0.004)
    } else {
        (1., 0., -0.006)
    };
    let mut movement = crate::standard::ENTRIES.iter().find(|e| e.spec.id == "RepeatMoveEffect").unwrap().create();
    for (param, value) in movement.entry.spec.params.iter().zip(&mut movement.values) {
        match param.key {
            "Span" => *value = seconds,
            "IsCentering" => *value = 0.,
            "X" => *value = x * height as f32,
            "Y" => *value = y * height as f32,
            _ => {}
        }
    }
    VoiceFace { source: None, effects: vec![ClipEffect::Standard(Box::new(movement))] }
}

pub(crate) fn edits(project: &Project, checked: &HashSet<u64>) -> (Vec<EditCommand>, usize, usize) {
    const COLORS: [u32; 8] = [0xff9696, 0xffe867, 0x84dbff, 0x97ffac, 0xd7abff, 0xffbc76, 0x89fff4, 0xffade7];
    let mut commands = Vec::new();
    let mut colors = HashMap::new();
    let mut acted = HashSet::new();
    let mut styled = 0;
    let protected: Vec<_> = project.tracks.iter().flat_map(|t| &t.clips)
        .filter(|c| c.is_expression() || c.preview_locked || c.manual_pose || !c.position_y_keyframes.is_empty() || !c.position_x_keyframes.is_empty())
        .filter_map(|c| Some((c.portrait.as_ref()?.character.as_str(), c))).collect();
    for (caption, audio) in captions_with_voice(project) {
        let Some(audio) = audio else { continue };
        let name = audio.voice.as_ref().unwrap().character.as_str();
        // Assign the same palette slots whether processing a subset or the entire scene.
        let next = COLORS[colors.len() % COLORS.len()];
        let fill = *colors.entry(name).or_insert_with(|| project.voice_characters.get(name)
            .and_then(|p| p.defaults()?.color).filter(|c| c >> 24 != 0).map_or(next, |c| c & 0xffffff));
        if caption.preview_locked || audio.preview_locked || (!checked.is_empty() && !checked.contains(&caption.id)) {
            continue;
        }
        if caption.decorations.is_empty() {
            let mut style = crate::caption_layout::dialogue_style(&caption.name, project.width, project.height);
            if caption.text_style.as_ref().is_none_or(|old| *old == style) {
                style.fill = fill;
                style.outline = if contrasting_clip_text(rgb(fill)).r == 0. { 0 } else { 0xffffff };
                if caption.text_style.as_ref() != Some(&style) {
                    commands.push(EditCommand::SetTextStyle { clip_id: caption.id, style: Some(style) });
                    styled += 1;
                }
            }
        }
        if audio.voice_face.is_none() && !protected.iter().any(|&(speaker, clip)| speaker == name
            && clip.start_frame < audio.start_frame + audio.duration_frames
            && audio.start_frame < clip.start_frame + clip.duration_frames) && acted.insert(audio.id) {
            commands.push(reaction(&caption.name, project.height).edit(audio.id));
        }
    }
    (commands, styled, acted.len())
}

pub(super) fn apply(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(list) = &mut view.script_list else { return };
    let (commands, styled, acted) = edits(&view.project, &list.checked);
    if commands.is_empty() {
        list.finish_message = Some("変更なし：音声と対の未設定行がありません。".into());
    } else if let Err(error) = view.history.execute(&mut view.project, EditCommand::Batch(commands)) {
        report_project_error(view, "実況仕上げに失敗しました", error);
    } else {
        list.finish_message = Some(format!("字幕 {styled}件・立ち絵の動き {acted}件を設定しました。"));
        schedule_autosave(view, cx);
    }
    cx.notify();
}

#[test]
fn finish_preserves_manual_work_and_undoes_the_selection_together() {
    use crate::document::{History, Track, VoiceLine, VoiceProfile, clip};
    let mut project = Project::sample();
    let mut defaults = crate::voice_defaults::Defaults::default();
    defaults.color = Some(0xff112233);
    project.voice_characters.insert("A".into(), VoiceProfile::Configured {
        style: 1, source: Default::default(), tuning: Default::default(), portrait: None,
        defaults: Some(Box::new(defaults)),
    });
    project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
    for (id, name, text) in [(1, "A", "やった！"), (3, "B", "どうして？"), (5, "A", "悲しい…")] {
        let mut audio = clip(id, text, id * 20, 30, ClipKind::Audio);
        audio.group_id = Some(id);
        audio.voice = Some(VoiceLine { source: Default::default(), character: name.into(), text: text.into(),
            spoken_text: text.into(), speaker: 1, custom_reading: false, custom_style: false,
            timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None });
        let mut caption = clip(id + 1, text, id * 20, 30, ClipKind::Text);
        caption.group_id = Some(id);
        crate::caption_layout::style_dialogue(&mut caption, project.width, project.height);
        if id == 5 {
            caption.text_style.as_mut().unwrap().italic = true;
            audio.voice_face = Some(Box::new(VoiceFace { source: Some("manual.png".into()), effects: vec![] }));
        }
        project.tracks[0].clips.push(audio);
        project.tracks[1].clips.push(caption);
    }
    let selected = HashSet::from([2, 6]);
    let (commands, _, _) = edits(&project, &selected);
    let mut history = History::default();
    history.execute(&mut project, EditCommand::Batch(commands)).unwrap();
    let style = project.tracks[1].clips[0].text_style.as_ref().unwrap();
    assert_eq!((style.fill, style.outline), (0x112233, 0xffffff));
    assert!(project.tracks[0].clips[0].voice_face.is_some());
    assert!(project.tracks[0].clips[1].voice_face.is_none());
    assert!(project.tracks[1].clips[2].text_style.as_ref().unwrap().italic);
    assert_eq!(project.tracks[0].clips[2].voice_face.as_ref().unwrap().source.as_deref(), Some("manual.png"));
    assert!(edits(&project, &selected).0.is_empty());
    assert!(assign_faces(&project, 5, HashSet::from([1, 3])).is_err());
    assert!(assign_faces(&project, 5, HashSet::from([1, 99])).is_err());
    assert!(assign_faces(&project, 1, HashSet::from([5])).is_err());
    project.tracks[0].clips[0].preview_locked = true;
    assert!(assign_faces(&project, 5, HashSet::from([1])).unwrap().is_empty());
    project.tracks[0].clips[0].preview_locked = false;
    let changes = assign_faces(&project, 5, HashSet::from([1, 5])).unwrap();
    history.execute(&mut project, EditCommand::Batch(changes)).unwrap();
    let assigned = project.tracks[0].clips[0].voice_face.as_ref().unwrap();
    assert_eq!(assigned.source.as_deref(), Some("manual.png"));
    assert!(!assigned.effects.is_empty());
    assert!(assign_faces(&project, 5, HashSet::from([1])).unwrap().is_empty());
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].voice_face.as_ref().unwrap().source.is_none());
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].voice_face.is_none());
    assert_eq!(project.tracks[1].clips[0].text_style.as_ref().unwrap().fill, 0xffffff);
    let (commands, _, _) = edits(&project, &HashSet::new());
    history.execute(&mut project, EditCommand::Batch(commands)).unwrap();
    assert_ne!(project.tracks[0].clips[0].voice_face, project.tracks[0].clips[1].voice_face);
    assert_ne!(project.tracks[1].clips[1].text_style.as_ref().unwrap().fill, 0xffffff);
}
