use crate::document::{ClipEffect, EditCommand, Project};

const LABEL: &str = "SVVM 32バンドEQ";

pub(crate) fn edit(project: &Project, clip_id: u64, settings: &str) -> Result<EditCommand, String> {
    let clip = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == clip_id)
        .filter(|c| !c.preview_locked && c.transition.is_none() && c.supports_audio_effects())
        .ok_or("音声エフェクトに対応したロックされていないアイテムを選択してください。")?;
    let mut bands = Vec::new();
    for (index, band) in settings.split(',').enumerate() {
        if index >= 32 {
            return Err("EQ は最大32バンドです。".into());
        }
        let invalid = || format!("バンド{}: Hz:dB または Hz:dB:Q で指定してください（0 < Hz < 24000、-60～60 dB、Q 0.001～1000）。", index + 1);
        let (hz, rest) = band.split_once(':').ok_or_else(invalid)?;
        let (db, q) = rest.split_once(':').unwrap_or((rest, "1"));
        let number = |s: &str| s.trim().parse::<f32>().map_err(|_| invalid());
        let peak = ClipEffect::Peak { hz: number(hz)?, db: number(db)?, q: number(q)? };
        if !peak.validate() {
            return Err(invalid());
        }
        bands.push(peak.with_options(true, LABEL.into()));
    }

    // Replace managed slots in place so intervening effects keep their processing order.
    let mut bands = bands.into_iter();
    let mut effects = Vec::with_capacity(clip.effects.len().max(bands.len()));
    for effect in &clip.effects {
        if effect.remark() == LABEL && matches!(effect.configured(), ClipEffect::Peak { .. }) {
            if let Some(band) = bands.next() {
                effects.push(band);
            }
        } else {
            effects.push(effect.clone());
        }
    }
    effects.extend(bands);
    Ok(EditCommand::SetClipEffects { clip_id, effects })
}

#[test]
fn eq_bands_reapply_replace_and_undo_only_managed_peaks() {
    use crate::document::{clip, track, ClipKind, History, TrackKind};
    let mut project = Project::sample();
    let mut audio = clip(1, "実況", 0, 40, ClipKind::Audio);
    audio.source = Some("voice.wav".into());
    let before = vec![
        ClipEffect::Peak { hz: 100., db: 2., q: 1. }.with_options(false, format!("{LABEL} custom")),
        ClipEffect::Gain { db: -3. }.with_options(true, LABEL.into()),
    ];
    audio.effects = before.clone();
    project.tracks = vec![track(1, "声", TrackKind::Audio, vec![audio])];
    let mut history = History::default();
    let settings = (1..=32).map(|n| format!("{}:2:0.5", n * 100)).collect::<Vec<_>>().join(",");
    assert!(edit(&project, 1, &format!("{settings},3300:2")).is_err());
    let cmd = edit(&project, 1, &settings).unwrap();
    history.execute(&mut project, cmd).unwrap();
    let full = &project.tracks[0].clips[0].effects;
    assert_eq!(&full[..2], before);
    assert_eq!(full.len(), 34);
    assert_eq!(full[33].active(), Some(&ClipEffect::Peak { hz: 3200., db: 2., q: 0.5 }));
    let EditCommand::SetClipEffects { effects, .. } = edit(&project, 1, &settings).unwrap() else { panic!() };
    assert_eq!(&effects, full);
    let cmd = edit(&project, 1, " 125 : -3 ").unwrap();
    history.execute(&mut project, cmd).unwrap();
    let reduced = &project.tracks[0].clips[0].effects;
    assert_eq!(&reduced[..2], before);
    assert_eq!(reduced.len(), 3);
    assert_eq!(reduced[2].active(), Some(&ClipEffect::Peak { hz: 125., db: -3., q: 1. }));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips[0].effects, effects);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips[0].effects, before);

    assert!(edit(&project, 1, "100:-60:0.001,23000:60:1000").is_ok());
    for invalid in ["", "100", "100:3:", "100:3:1:2", "100:3,", "0:1", "24000:1", "100:-61", "100:61", "100:NaN", "100:3:0", "100:3:inf"] {
        assert!(edit(&project, 1, invalid).is_err(), "{invalid}");
    }
    project.tracks[0].clips[0].preview_locked = true;
    assert!(edit(&project, 1, "100:1").is_err());
    project.tracks[0].clips[0] = clip(1, "字幕", 0, 40, ClipKind::Text);
    assert!(edit(&project, 1, "100:1").is_err());
}
