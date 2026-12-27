use super::*;

impl Project {
    pub(super) fn apply_clip_echo(&mut self, clip_id: u64, echo: ClipEcho) -> Result<EditCommand, String> {
        if !echo.validate() {
            return Err("Invalid clip echo settings".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !clip.supports_echo() {
            return Err("Clip echo can only be set on video or audio clips".into());
        }
        Ok(EditCommand::SetClipEcho {
            clip_id,
            echo: std::mem::replace(&mut clip.echo, echo),
        })
    }

    pub(super) fn apply_clip_playback(&mut self, clip_id: u64, playback: ClipPlayback) -> Result<EditCommand, String> {
        if !playback.validate() {
            return Err("Clip playback speed must be zero or between 0.1 and 100000 percent in either direction".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        let direct_media = matches!(clip.kind, ClipKind::Video | ClipKind::Audio) && clip.source.is_some();
        let scene_playback = clip.scene_ref.is_some();
        if !direct_media && !scene_playback {
            return Err("Playback speed requires direct media or a scene reference".into());
        }
        Ok(EditCommand::SetClipPlayback {
            clip_id,
            playback: std::mem::replace(&mut clip.playback, playback),
        })
    }

    pub(super) fn apply_audio_track_index(&mut self, clip_id: u64, index: usize) -> Result<EditCommand, String> {
        if index > 100_000 {
            return Err("Audio track index must be between 0 and 100000".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
            || clip.source.is_none() || clip.voice.is_some() || clip.scene_ref.is_some()
        {
            return Err("Audio track index can only be set on directly sourced video or audio clips".into());
        }
        Ok(EditCommand::SetAudioTrackIndex {
            clip_id,
            index: std::mem::replace(&mut clip.audio_track_index, index),
        })
    }

    pub(super) fn apply_clip_audio(&mut self, clip_id: u64, sound: ClipAudio) -> Result<EditCommand, String> {
        if !sound.validate() {
            return Err("Invalid clip audio settings".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !matches!(clip.kind, ClipKind::Video | ClipKind::Audio) {
            return Err("Clip audio can only be set on video or audio clips".into());
        }
        if !clip.volume_keyframes.is_empty() || !clip.pan_keyframes.is_empty() {
            return Err("音量・左右バランスのアニメーションを解除してから固定値を設定してください。".into());
        }
        Ok(EditCommand::SetClipAudio {
            clip_id,
            sound: std::mem::replace(&mut clip.sound, sound),
        })
    }

    pub(super) fn apply_clip_waveform(&mut self, clip_id: u64, enabled: bool) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id && clip.has_waveform_source())
            .ok_or_else(|| format!("Clip {clip_id} has no waveform source"))?;
        Ok(EditCommand::SetClipWaveform {
            clip_id, enabled: std::mem::replace(&mut clip.waveform_enabled, enabled),
        })
    }
}

// Scene slots refer to the current in-memory track layout. A scene switch resets History.
pub(super) fn apply_media_source_changes(
    project: &mut Project,
    mut changes: Vec<(usize, MediaTarget, String)>,
) -> Result<EditCommand, String> {
    let mut positions = HashMap::with_capacity(changes.len());
    for (slot, clip_id, _) in &changes {
        if *slot > project.additional_scenes.len() {
            return Err(format!("Scene slot {slot} not found"));
        }
        if positions.insert((*slot, *clip_id), None).is_some() {
            return Err(format!("{clip_id:?} appears more than once in scene slot {slot}"));
        }
    }

    for (slot, scene) in std::iter::once(&project.tracks)
        .chain(project.additional_scenes.iter().map(|scene| &scene.tracks)).enumerate()
    {
        for (track_index, track) in scene.iter().enumerate() {
            for (clip_index, clip) in track.clips.iter().enumerate() {
                for (target, source) in [
                    (MediaTarget::Clip(clip.id), clip.source.as_ref().filter(|_| !matches!(clip.kind, ClipKind::Text))),
                    (MediaTarget::VoiceFace(clip.id), clip.voice_face.as_ref().and_then(|face| face.source.as_ref())),
                    (MediaTarget::TransitionRule(clip.id), clip.transition_rule_file.as_ref()),
                ].into_iter().chain(clip.all_effects().enumerate().filter_map(|(index, effect)| {
                    match effect.base() {
                        ClipEffect::Standard(data) if data.entry.spec.file && !data.text.is_empty() =>
                            Some((MediaTarget::Effect(clip.id, index), Some(&data.text))),
                        _ => None,
                    }
                })) {
                    if source.is_some() && let Some(position) = positions.get_mut(&(slot, target))
                        && position.replace((track_index, clip_index)).is_some()
                    {
                        return Err(format!("{target:?} is not unique in scene slot {slot}"));
                    }
                }
            }
        }
    }
    if let Some(((slot, clip_id), _)) = positions.iter().find(|(_, position)| position.is_none()) {
        return Err(format!("Media target {clip_id:?} not found in scene slot {slot}"));
    }

    for (slot, clip_id, source) in &mut changes {
        let (track_index, clip_index) = positions[&(*slot, *clip_id)].expect("validated clip");
        let tracks = if *slot == 0 { &mut project.tracks }
            else { &mut project.additional_scenes[*slot - 1].tracks };
        let clip = &mut tracks[track_index].clips[clip_index];
        let old_source = match clip_id {
            MediaTarget::Clip(_) => clip.source.as_mut(),
            MediaTarget::VoiceFace(_) => clip.voice_face.as_mut().and_then(|face| face.source.as_mut()),
            MediaTarget::TransitionRule(_) => clip.transition_rule_file.as_mut(),
            MediaTarget::Effect(_, i) => clip.all_effects_mut().nth(*i).and_then(|effect| match effect.base_mut() {
                ClipEffect::Standard(data) => Some(&mut data.text),
                _ => None,
            }),
        }.expect("validated source");
        std::mem::swap(old_source, source);
    }
    Ok(EditCommand::ReplaceMediaSources { changes })
}
