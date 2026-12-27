use crate::document::{ClipEffect, ClipKind, EditCommand, Project};
use svvm_core::animation::{InterpolationMode, Keyframe};

pub(crate) fn edit(project: &Project, clip_id: u64, ranges: &[(u64, u64)], hz: f32, amplitude: f32) -> Result<EditCommand, String> {
    let clip = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == clip_id)
        .filter(|c| matches!(c.kind, ClipKind::Audio | ClipKind::Video) && !c.preview_locked)
        .ok_or("ロックされていない音声または動画を選択してください。")?;
    if !(20.0..=20000.0).contains(&hz) || !(0.0..=100.0).contains(&amplitude) || ranges.is_empty() {
        return Err("周波数は20～20000 Hz、振幅は0～100%で、対象区間を指定してください。".into());
    }
    let end = clip.start_frame.checked_add(clip.duration_frames).ok_or("終了位置が範囲外です。")?;
    let key = |frame, value| Keyframe { frame, value, interpolation: InterpolationMode::Step };
    let mut keys = vec![key(clip.start_frame, 0.)];
    for &(from, to) in ranges {
        let last = keys.last_mut().unwrap();
        if from < last.frame || from >= to || to > end {
            return Err("クリップ内で重ならない範囲を開始位置順に指定してください。".into());
        }
        if from == last.frame {
            last.value = 100.;
        } else {
            keys.push(key(from, 100.));
        }
        keys.push(key(to, 0.));
    }
    let mut wave = crate::standard::ENTRIES.iter().find(|e| e.name == "Audio.AcousticWaveEffect").unwrap().create();
    wave.values[0] = amplitude;
    wave.values[1] = keys[0].value;
    wave.values[3] = 0.; // Custom frequency
    wave.values[4] = hz;
    let mut effect = ClipEffect::Standard(Box::new(wave));
    effect.set_channel(1, keys);
    let mut effects = clip.effects.clone();
    effects.push(effect.with_options(true, "規制音".into()));
    Ok(EditCommand::SetClipEffects { clip_id, effects })
}

#[test]
fn touches_only_selected_frames_and_undo_restores_effect_stack() {
    use crate::document::{clip, track, TrackKind, History};
    let mut project = Project::sample();
    let mut audio = clip(1, "実況", 30, 40, ClipKind::Audio);
    audio.source = Some("voice.wav".into());
    audio.effects.push(ClipEffect::Gain { db: -3. });
    project.tracks = vec![track(1, "声", TrackKind::Audio, vec![audio])];
    let before = project.tracks[0].clips[0].effects.clone();
    let mut history = History::default();
    let cmd = edit(&project, 1, &[(30, 34), (34, 36), (50, 70)], 440., 0.).unwrap();
    history.execute(&mut project, cmd).unwrap();
    let mask = project.tracks[0].clips[0].effects[1].active().unwrap();
    assert_eq!(mask.channel(1).iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(),
        [(30,100.),(34,100.),(36,0.),(50,100.),(70,0.)]);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips[0].effects, before);
    for ranges in [&[][..], &[(29,33)], &[(40,71)], &[(40,40)], &[(30,45),(44,49)]] {
        assert!(edit(&project, 1, ranges, 440., 20.).is_err());
    }
    project.tracks[0].clips[0].preview_locked = true;
    assert!(edit(&project, 1, &[(30,34)], 440., 20.).is_err());
}
