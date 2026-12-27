use crate::document::{Clip, ClipEffect, EditCommand, History, Project, TransitionSide};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug)]
pub struct ClipCopy {
    clips: Vec<(u64, usize, Clip)>,
    primary: usize,
}

#[derive(Clone, Debug)]
pub(super) struct EffectStackCopy {
    source_start: u64,
    effects: Vec<ClipEffect>,
}

impl EffectStackCopy {
    pub(super) fn new(clip: &Clip, side: TransitionSide) -> Self {
        Self { source_start: clip.start_frame, effects: clip.effect_stack(side).clone() }
    }

    pub(super) fn paste(
        &self,
        project: &mut Project,
        history: &mut History,
        ids: &BTreeSet<u64>,
        side: TransitionSide,
        append: bool,
    ) -> Result<(), String> {

        if ids.is_empty() {
            return Err("Select clips to paste effects".into());
        }
        // Effects target explicit items, not their linked voice, caption or other group members.
        let mut changes = Vec::with_capacity(ids.len());
        let mut found = 0;
        for run in project.tracks.iter().flat_map(|track| track.clips.chunk_by(crate::regenerate::matching_poses)) {
            let selected = run.iter().filter(|clip| ids.contains(&clip.id)).count();
            if selected == 0 { continue; }
            found += selected;
            if (run.len() > 1 || crate::clip_selection::linked_single_pose(project, &run[0]))
                && self.effects.iter().flat_map(ClipEffect::channels).any(|keys| !keys.is_empty())
            {
                return Err("アニメーション付きの効果を貼り付けるには立ち絵のグループを解除してください".into());
            }
            for clip in run {
                changes.push((clip.id, self.pasted_effects(clip, side, append)?));
            }
        }
        if found != ids.len() { return Err("貼り付け先が見つかりません".into()); }
        history.execute(project, EditCommand::SetClipEffectsMany { side, changes })
    }

    fn pasted_effects(&self, clip: &Clip, side: TransitionSide, append: bool) -> Result<Vec<ClipEffect>, String> {
        let id = clip.id;
        if clip.preview_locked {
            return Err(format!("Clip {id} is locked in the preview"));
        }
        if self.effects.iter().any(|effect| {
            effect.is_audio() && !clip.supports_audio_effects()
                || !effect.is_audio() && !effect.supports_visual_kind(clip.kind)
        }) {
            return Err(format!("Clip {id} is not compatible with the copied effects"));
        }
        let mut effects = if append { clip.effect_stack(side).clone() } else { Vec::new() };
        let first = effects.len();
        effects.extend_from_slice(&self.effects);
        let delta = i128::from(clip.start_frame) - i128::from(self.source_start);
        for key in effects[first..].iter_mut().flat_map(ClipEffect::channels_mut).flatten() {
            key.frame = u64::try_from(i128::from(key.frame) + delta)
                .map_err(|_| "Effect keyframe exceeds timeline range".to_owned())?;
        }
        Ok(effects)
    }
}

impl ClipCopy {
    pub fn new(project: &Project, ids: &BTreeSet<u64>) -> Result<Self, String> {
        let clips: Vec<_> = project.tracks.iter().enumerate().flat_map(|(index, track)| {
            track.clips.iter().filter(|clip| ids.contains(&clip.id)).map(move |clip| (index, track.id, clip))
        }).collect();
        if clips.is_empty() || clips.len() != ids.len() {
            return Err("Select valid clips to copy".into());
        }
        let first_layer = clips[0].0;
        // A layer-only copy must not turn an orphaned base into a continuous
        // portrait that takes over the original dialogue's mouth frames.
        let mut partial = std::collections::HashSet::new();
        if clips.iter().any(|(_, _, clip)| clip.single_dialogue) {
            for clip in project.tracks.iter().flat_map(|track| &track.clips) {
                if let Some(group) = clip.group_id && !ids.contains(&clip.id)
                    && (clip.voice.is_some() || clip.is_caption() || crate::regenerate::generated_pose(clip)) {
                    partial.insert(group);
                }
            }
        }
        Ok(Self {
            clips: clips.into_iter().map(|(index, track, clip)| {
                let mut clip = clip.clone();
                if clip.single_dialogue && clip.group_id.is_some_and(|group| partial.contains(&group)) {
                    clip.group_id = None;
                    clip.single_dialogue = false;
                    clip.follow_expressions = false;
                    clip.portrait = None;
                }
                (track, index - first_layer, clip)
            }).collect(),
            primary: 0,
        })
    }

    pub(super) fn remember_selection(&mut self, selected: Option<u64>) {
        self.primary = self.clips.iter().position(|(_, _, clip)| Some(clip.id) == selected).unwrap_or(0);
    }

    pub(super) fn pasted_focus(&self, ids: &BTreeSet<u64>) -> Option<u64> {
        ids.iter().nth(self.primary).copied()
    }

    pub(super) fn insert_scenes(&mut self, index: usize, count: usize) {
        for (_, _, clip) in &mut self.clips {
            if let Some(target) = &mut clip.scene_ref && *target >= index { *target += count; }
        }
    }

    pub(super) fn swap_scenes(&mut self, left: usize) {
        for (_, _, clip) in &mut self.clips {
            if let Some(index) = &mut clip.scene_ref {
                *index = crate::document::swapped_index(*index, left);
            }
        }
    }

    pub(super) fn references_scene(&self) -> bool {
        self.clips.iter().any(|(_, _, clip)| clip.scene_ref.is_some())
    }

    pub(super) fn remove_originals(&self, project: &mut Project, history: &mut History) -> Result<(), String> {
        let clips = self.clips.iter().map(|(track, _, clip)| (*track, clip.id)).collect();
        history.execute(project, EditCommand::RemoveClips { clips })
    }

    pub(super) fn paste_layers(&self, project: &mut Project, history: &mut History, track_id: u64) -> Result<BTreeSet<u64>, String> {
        let index = project.tracks.iter().position(|track| track.id == track_id)
            .ok_or_else(|| "貼り付け先のレイヤーが見つかりません".to_owned())?;
        let (remapped, ids) = self.remap_clips(project, |frame| Ok(frame))?;
        let mut layers = vec![Vec::new(); self.clips.iter().map(|(_, offset, _)| *offset).max().unwrap() + 1];
        for ((_, offset, _), clip) in self.clips.iter().zip(remapped) {
            layers[*offset].push(clip);
        }
        history.execute(project, EditCommand::PasteLayers { index, layers })?;
        Ok(ids)
    }


    fn remap_clips(
        &self,
        project: &Project,
        shift: impl Fn(u64) -> Result<u64, String>,
    ) -> Result<(Vec<Clip>, BTreeSet<u64>), String> {
        let active = project.selected_timeline_index;
        for target in self.clips.iter().filter_map(|(_, _, clip)| clip.scene_ref) {
            if project.editor_timeline(target, active).is_none() {
                return Err("参照先のシーンが見つかりません。".into());
            }
            if project.scene_reaches(target, active) {
                return Err("シーンが循環参照になるため貼り付けられません。".into());
            }
        }
        let mut last_id = 0;
        let mut last_group = 0;
        for clip in project.tracks.iter().flat_map(|track| &track.clips) {
            last_id = last_id.max(clip.id);
            last_group = last_group.max(clip.group_id.unwrap_or(0));
        }
        let mut group_counts = HashMap::new();
        for (_, _, clip) in &self.clips {
            if let Some(group) = clip.group_id {
                *group_counts.entry(group).or_insert(0usize) += 1;
            }
        }
        let mut groups = HashMap::new();
        let mut added = Vec::with_capacity(self.clips.len());
        let mut ids = BTreeSet::new();
        for (_, _, original) in &self.clips {
            let mut clip = original.clone();
            clip.start_frame = shift(clip.start_frame)?;
            for key in clip.animation_frames_mut() { *key = shift(*key)?; }
            if let Some(group) = clip.group_id && group_counts[&group] == 1 {
                clip.group_id = None;
            } else if let Some(group) = clip.group_id {
                let id = match groups.entry(group) {
                    std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        last_group = last_group.checked_add(1).ok_or("Group ID range exhausted")?;
                        *entry.insert(last_group)
                    }
                };
                clip.group_id = Some(id);
            }
            last_id = last_id.checked_add(1).ok_or("Clip ID range exhausted")?;
            clip.id = last_id;
            ids.insert(last_id);
            added.push(clip);
        }
        Ok((added, ids))
    }

    pub fn paste(&self, project: &mut Project, history: &mut History, at: u64, target: Option<u64>) -> Result<BTreeSet<u64>, String> {
        let first = self.clips.iter().map(|(_, _, clip)| clip.start_frame).min().unwrap();
        let delta = i128::from(at) - i128::from(first);
        let shift = |frame| u64::try_from(i128::from(frame) + delta)
            .map_err(|_| "Clip or keyframe exceeds timeline range".to_owned());
        let preferred = match target {
            Some(id) => project.tracks.iter().position(|track| track.id == id)
                .ok_or_else(|| "貼り付け先のレイヤーが見つかりません".to_owned())?,
            None => project.tracks.iter().position(|track| track.id == self.clips[0].0).unwrap_or(0),
        };
        let (remapped, ids) = self.remap_clips(project, shift)?;
        let clips = self.clips.iter().zip(remapped)
            .map(|((_, offset, _), clip)| (*offset, clip))
            .collect();
        crate::item_placement::add(project, history, preferred, clips)?;
        Ok(ids)
    }
}


#[cfg(test)]
mod tests {
    use crate::document::TrackKind;
    use svvm_core::animation::Keyframe;
    use super::*;


    #[test]
    fn layer_only_portrait_copy_does_not_borrow_original_dialogue() {
        use crate::document::{ClipKind, PortraitClip, PortraitRole, Track, VoiceLine, clip};
        let mut project = Project::sample();
        project.tracks = (1..=5).map(Track::empty_layer).collect();
        let mut voice = clip(1, "A", 0, 10, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), text: "hi".into(), spoken_text: "hi".into(), speaker: 3,
        custom_style: false, custom_reading: false, timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None });
        let caption = clip(2, "hi", 0, 10, ClipKind::Text);
        let mut pose = clip(3, "Mouth open", 0, 10, ClipKind::Image);
        pose.source = Some("A/open.png".into());
        let mut base = clip(4, "A", 0, 10, ClipKind::Image);
        base.source = Some("A/closed.png".into());
        base.portrait = Some(PortraitClip { character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: false });
        base.single_dialogue = true;
        base.follow_expressions = true;
        for (track, mut item) in project.tracks.iter_mut().zip([voice, caption, pose, base]) {
            item.group_id = Some(1);
            track.clips.push(item);
        }
        let mut history = History::default();
        let layer = ClipCopy::new(&project, &BTreeSet::from([4])).unwrap();
        layer.paste_layers(&mut project, &mut history, 5).unwrap();
        let rendered = crate::portrait_timeline::resolve(&project).unwrap();
        assert_eq!(rendered.tracks[3].clips[0].source.as_deref(), Some("A/open.png"));
        let copy = &rendered.tracks[4].clips[0];
        assert_eq!(copy.source.as_deref(), Some("A/closed.png"));
        assert!(copy.group_id.is_none() && copy.portrait.is_none() && !copy.single_dialogue);
        history.undo(&mut project).unwrap();
        let all = ClipCopy::new(&project, &BTreeSet::from([1, 2, 3, 4])).unwrap();
        all.paste(&mut project, &mut history, 20, None).unwrap();
        let pasted = &project.tracks[3].clips[1];
        assert_eq!(crate::regenerate::portrait_voice_id(&project, pasted), Some(project.tracks[0].clips[1].id));
        assert_ne!(pasted.group_id, Some(1));
    }
    #[test]
    fn paste_keeps_original_layer_even_when_legacy_kind_differs() {
        let mut project = Project::sample();
        project.tracks[5].kind = TrackKind::Video;
        project.tracks.push(crate::document::Track {
            audio: Default::default(),
            id: 10,
            name: "Mixed".into(),
            kind: TrackKind::Mixed,
            visible: true,
            muted: false,
            color_argb: crate::document::DEFAULT_TRACK_COLOR,
            volume: 100.0,
            clips: vec![],
        });
        assert!(project.validate().is_ok());

        let audio_copy = ClipCopy::new(&project, &BTreeSet::from([600])).unwrap();
        let mut history = History::default();
        let audio_id = audio_copy.paste(&mut project, &mut history, 800, None).unwrap().pop_first().unwrap();
        assert!(project.tracks[5].clips.iter().any(|clip| clip.id == audio_id));
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == audio_id));
        assert!(history.redo(&mut project).unwrap());

        let image_copy = ClipCopy::new(&project, &BTreeSet::from([100])).unwrap();
        let image_id = image_copy.paste(&mut project, &mut history, 400, Some(10)).unwrap().pop_first().unwrap();
        assert!(project.tracks[10].clips.iter().any(|clip| clip.id == image_id));
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == image_id));
    }

    #[test]
    fn paste_rejects_missing_target_without_falling_back_to_another_layer() {
        let mut project = Project::sample();
        let copy = ClipCopy::new(&project, &BTreeSet::from([100])).unwrap();
        let mut history = History::default();
        assert_eq!(
            copy.paste(&mut project, &mut history, 100, Some(u64::MAX)).unwrap_err(),
            "貼り付け先のレイヤーが見つかりません"
        );
        assert!(!history.can_undo());
    }

    #[test]
    fn paste_allows_missing_source_layer_with_explicit_multilayer_target() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].start_frame = 20;
        let copy = ClipCopy::new(&project, &BTreeSet::from([100, 600])).unwrap();
        let missing_track = project.tracks.iter().find(|track| track.clips.iter().any(|clip| clip.id == 100)).unwrap().id;
        project.tracks.retain(|track| track.id != missing_track);
        let target_index = project.tracks.iter().position(|track| track.id == 5).unwrap();
        let mut history = History::default();
        let ids = copy.paste(&mut project, &mut history, 100, Some(5)).unwrap();
        let locations: Vec<_> = project.tracks.iter().enumerate()
            .flat_map(|(index, track)| track.clips.iter().filter(|clip| ids.contains(&clip.id)).map(move |clip| (index, clip.start_frame)))
            .collect();
        assert_eq!(locations.len(), 2);
        assert!(locations[0].0 >= target_index);
        assert_eq!(locations[1].0 - locations[0].0, 5);
        assert_eq!((locations[0].1, locations[1].1), (100, 120));
        assert!(history.undo(&mut project).unwrap());
    }

    #[test]
    fn multilayer_paste_moves_as_a_batch_around_collisions() {
        use crate::document::{clip, ClipKind};
        let mut project = Project::sample();
        let copy = ClipCopy::new(&project, &BTreeSet::from([100, 600])).unwrap();
        for track in &mut project.tracks { track.clips.clear(); }
        project.tracks[0].clips.push(clip(900, "blocker", 100, 40, ClipKind::Image));
        project.tracks[1].clips.push(clip(901, "blocker", 100, 40, ClipKind::Image));
        let mut history = History::default();
        let target = project.tracks[0].id;
        let ids = copy.paste(&mut project, &mut history, 100, Some(target)).unwrap();
        let locations: Vec<_> = project.tracks.iter().enumerate()
            .flat_map(|(index, track)| track.clips.iter().filter(|clip| ids.contains(&clip.id)).map(move |_| index))
            .collect();
        assert_eq!(locations, [2, 7]);
    }

    #[test]
    fn paste_shifts_timeline_keyframes_and_is_one_undoable_edit() {
        let mut project = Project::sample();
        let audio_track = project.tracks.iter_mut().find(|track| track.id == 5).unwrap();
        let source = &mut audio_track.clips[0];
        source.start_frame = 20;
        source.source_start_frame = 40;
        source.item_color = Some(0xff22_7788);
        source.position_x_keyframes = vec![Keyframe { frame: 10, value: 1.0, interpolation: Default::default() }];
        source.shared_keyframes = vec![25];
        source.position_y_keyframes = vec![Keyframe { frame: 11, value: -2.0, interpolation: Default::default() }];
        source.rotation_keyframes = vec![Keyframe { frame: 12, value: 45.0, interpolation: Default::default() }];
        let copy = ClipCopy::new(&project, &BTreeSet::from([600])).unwrap();
        let mut history = History::default();
        let id = copy.paste(&mut project, &mut history, 30, None).unwrap().pop_first().unwrap();
        let pasted = project.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == id).unwrap();
        assert_eq!((pasted.start_frame, pasted.duration_frames, pasted.source_start_frame), (30, 732, 40));
        assert_eq!(pasted.position_x_keyframes[0].frame, 20);
        assert_eq!(pasted.shared_keyframes, [35]);
        assert_eq!(pasted.item_color, Some(0xff22_7788));
        assert_eq!(pasted.position_y_keyframes[0].frame, 21);
        assert_eq!(pasted.rotation_keyframes[0].frame, 22);
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == id));
        assert!(history.redo(&mut project).unwrap());
        assert!(project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == id));
    }

    #[test]
    fn paste_preserves_frames_across_frame_rates_and_rejects_keyframe_underflow() {
        let mut source = Project::sample();
        let audio = &mut source.tracks[5].clips[0];
        audio.start_frame = 100;
        audio.duration_frames = 30;
        audio.scale_keyframes = vec![Keyframe { frame: 115, value: 1.0, interpolation: Default::default() }];
        let copy = ClipCopy::new(&source, &BTreeSet::from([600])).unwrap();
        let mut other = source.clone();
        other.frame_rate_num = 60;
        let mut history = History::default();
        let id = copy.paste(&mut other, &mut history, 200, None).unwrap().pop_first().unwrap();
        let pasted = other.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == id).unwrap();
        assert_eq!((pasted.start_frame, pasted.duration_frames, pasted.scale_keyframes[0].frame), (200, 30, 215));
        assert!(other.validate().is_ok());

        let mut layers_project = source.clone();
        layers_project.frame_rate_num = 60;
        let ids = copy.paste_layers(&mut layers_project, &mut History::default(), 5).unwrap();
        let pasted = layers_project.tracks[5].clips.iter().find(|clip| ids.contains(&clip.id)).unwrap();
        assert_eq!((pasted.start_frame, pasted.duration_frames, pasted.scale_keyframes[0].frame), (100, 30, 115));
        assert!(layers_project.validate().is_ok());

        let mut project = source;
        project.tracks[5].clips[0].start_frame = 5;
        project.tracks[5].clips[0].scale_keyframes = vec![Keyframe { frame: 0, value: 1.0, interpolation: Default::default() }];
        let copy = ClipCopy::new(&project, &BTreeSet::from([600])).unwrap();
        let mut history = History::default();
        assert!(copy.paste(&mut project, &mut history, 0, None).is_err());
        assert!(project.tracks[5].clips.len() == 1);
        assert!(!history.undo(&mut project).unwrap());
    }

    #[test]
    fn paste_clears_singleton_groups_but_keeps_copied_pairs_linked() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].group_id = Some(3);
        let copy = ClipCopy::new(&project, &BTreeSet::from([600])).unwrap();
        let mut history = History::default();
        let id = copy.paste(&mut project, &mut history, 100, None).unwrap().pop_first().unwrap();
        let pasted = project.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == id).unwrap();
        assert!(pasted.group_id.is_none());
        assert!(project.validate().is_ok());
    }

    #[test]
    fn paste_preserves_offsets_tracks_and_groups_as_one_edit() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].start_frame = 10;
        project.tracks[0].clips[0].group_id = Some(3);
        project.tracks[5].clips[0].start_frame = 30;
        project.tracks[5].clips[0].group_id = Some(3);
        let copy = ClipCopy::new(&project, &BTreeSet::from([100, 600])).unwrap();
        let mut history = History::default();
        assert!(copy.paste(&mut project, &mut history, u64::MAX - 10, None).is_err());
        assert!(!history.can_undo());
        let target_index = project.tracks.iter().position(|track| track.id == 5).unwrap();
        let ids = copy.paste(&mut project, &mut history, 100, Some(5)).unwrap();
        let pasted: Vec<_> = project.tracks.iter().enumerate()
            .flat_map(|(index, track)| track.clips.iter().filter(|clip| ids.contains(&clip.id)).map(move |clip| (index, clip)))
            .collect();
        assert_eq!(pasted.len(), 2);
        assert!(pasted[0].0 >= target_index);
        assert_eq!(pasted[1].0 - pasted[0].0, 5);
        let (first, second) = (pasted[0].1, pasted[1].1);
        assert_eq!((first.start_frame, second.start_frame), (100, 120));
        assert_eq!((first.group_id, second.group_id), (Some(4), Some(4)));
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| ids.contains(&clip.id)));
        assert!(!history.can_undo());
    }

    #[test]
    fn paste_layers_preserves_copied_rows_after_sources_are_removed() {
        let mut project = Project::sample();
        let copy = ClipCopy::new(&project, &BTreeSet::from([100, 600])).unwrap();
        let target_track = project.tracks[1].id;
        let source_frames = [100, 600].map(|id| project.tracks.iter()
            .flat_map(|track| &track.clips)
            .find(|clip| clip.id == id).unwrap().start_frame);
        for track in &mut project.tracks {
            track.clips.retain(|clip| clip.id != 100 && clip.id != 600);
        }
        let mut history = History::default();

        let ids = copy.paste_layers(&mut project, &mut history, target_track).unwrap();
        let pasted: Vec<_> = project.tracks.iter().enumerate().flat_map(|(index, track)| {
            track.clips.iter().filter(|clip| ids.contains(&clip.id)).map(move |clip| (index, clip))
        }).collect();
        assert_eq!(pasted.len(), 2);
        assert_eq!(pasted[1].0 - pasted[0].0, 5);
        assert_eq!(pasted.iter().map(|(_, clip)| clip.start_frame).collect::<Vec<_>>(), source_frames);
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| ids.contains(&clip.id)));
        assert!(history.redo(&mut project).unwrap());
    }

    #[test]
    fn copy_from_before_pastes_to_after_and_regular_clips_in_one_undo() {
        use crate::document::{ClipKind, clip};
        use svvm_core::animation::InterpolationMode;
        let mut project = Project::sample();
        let mut fade = clip(1, "fade", 0, 10, ClipKind::Image);
        fade.transition = Some(InterpolationMode::Linear);
        fade.transition_before_effects.push(ClipEffect::Invert);
        fade.transition_after_effects.push(ClipEffect::Grayscale);
        let copy = EffectStackCopy::new(&fade, TransitionSide::Before);
        project.tracks.truncate(1);
        project.tracks[0].clips = vec![fade, clip(2, "image", 10, 10, ClipKind::Image)];
        let mut history = History::default();
        copy.paste(&mut project, &mut history, &BTreeSet::from([1,2]), TransitionSide::After, true).unwrap();
        let clips = &project.tracks[0].clips;
        assert_eq!(clips[0].transition_before_effects, [ClipEffect::Invert]);
        assert_eq!(clips[0].transition_after_effects, [ClipEffect::Grayscale, ClipEffect::Invert]);
        assert_eq!(clips[1].effects, [ClipEffect::Invert]);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_after_effects, [ClipEffect::Grayscale]);
        assert!(project.tracks[0].clips[1].effects.is_empty());
    }

    #[test]
    fn paste_targets_each_pose_once_without_changing_linked_caption() {
        use crate::document::{clip, ClipKind, Track};
        let mut project = Project::sample();
        let mut caption = clip(1, "字幕", 0, 10, ClipKind::Text);
        caption.group_id = Some(7);
        caption.effects.push(ClipEffect::Grayscale);
        let copy = EffectStackCopy::new(&caption, TransitionSide::Before);
        let mut poses = Track::empty_layer(2);
        for (id, name, file) in [(2, "Mouth closed", "closed.png"), (3, "Mouth open", "open.png")] {
            let mut pose = clip(id, name, (id - 2) * 5, 5, ClipKind::Image);
            pose.source = Some(file.into());
            pose.group_id = Some(7);
            pose.effects.push(ClipEffect::Invert);
            poses.clips.push(pose);
        }
        project.tracks = vec![Track::empty_layer(1), poses];
        project.tracks[0].clips.push(caption);
        let mut history = History::default();
        copy.paste(&mut project, &mut history, &BTreeSet::from([3]), TransitionSide::Before, false).unwrap();
        assert!(project.tracks[1].clips.iter().all(|p| p.effects == [ClipEffect::Grayscale]));
        history.undo(&mut project).unwrap();
        copy.paste(&mut project, &mut history, &BTreeSet::from([2, 3]), TransitionSide::Before, true).unwrap();
        assert!(project.tracks[1].clips.iter().all(|p| p.effects == [ClipEffect::Invert, ClipEffect::Grayscale]));
        assert_eq!(project.tracks[0].clips[0].effects, [ClipEffect::Grayscale]);
    }

    #[test]
    fn effect_stack_copy_shifts_disabled_animated_effects_atomically() {
        use crate::document::ClipEffect;
        use svvm_core::animation::InterpolationMode;

        let mut project = Project::sample();
        project.tracks[0].clips.truncate(1);
        let source = &mut project.tracks[0].clips[0];
        source.start_frame = 20;
        source.duration_frames = 10;
        source.effects = vec![ClipEffect::Configured {
            effect: Box::new(ClipEffect::Animated {
                effect: Box::new(ClipEffect::Mosaic { size: 3.0, shape: Default::default() }),
                channels: vec![vec![
                    Keyframe { frame: 10, value: 1.0, interpolation: InterpolationMode::Linear },
                    Keyframe { frame: 30, value: 2.0, interpolation: InterpolationMode::Linear },
                ]],
            }),
            enabled: false,
            remark: "kept".into(),
        }];
        let source = source.clone();
        let mut target = source.clone();
        target.id = 101;
        target.start_frame = 30;
        target.effects = vec![ClipEffect::Grayscale];
        let mut second_target = target.clone();
        second_target.id = 102;
        second_target.start_frame = 40;
        let track = &mut project.tracks[0];
        track.clips.extend([target, second_target]);
        let copy = EffectStackCopy::new(&source, TransitionSide::Before);
        let mut history = History::default();

        copy.paste(&mut project, &mut history, &BTreeSet::from([101, 102]), TransitionSide::Before, true).unwrap();
        let pasted = &project.tracks[0].clips[1].effects;
        assert_eq!(pasted.len(), 2);
        let ClipEffect::Configured { enabled: false, remark, effect } = &pasted[1] else { panic!("configuration lost") };
        assert_eq!(remark, "kept");
        let ClipEffect::Animated { channels, .. } = effect.as_ref() else { panic!("animation lost") };
        assert_eq!(channels[0].iter().map(|key| key.frame).collect::<Vec<_>>(), [20, 40]);
        let ClipEffect::Configured { effect, .. } = &project.tracks[0].clips[2].effects[1] else { panic!("configuration lost") };
        let ClipEffect::Animated { channels, .. } = effect.as_ref() else { panic!("animation lost") };
        assert_eq!(channels[0].iter().map(|key| key.frame).collect::<Vec<_>>(), [30, 50]);

        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[1..].iter().all(|clip| clip.effects == [ClipEffect::Grayscale]));
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[1].effects[1].channel(0)[0].frame, 20);
        assert_eq!(project.tracks[0].clips[2].effects[1].channel(0)[0].frame, 30);
        let appended = project.tracks[0].clips[1].effects.clone();
        copy.paste(&mut project, &mut history, &BTreeSet::from([101]), TransitionSide::Before, false).unwrap();
        assert_eq!(project.tracks[0].clips[1].effects, appended[1..]);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[1].effects, appended);
    }

    #[test]
    fn effect_stack_copy_rejects_locked_targets_and_keyframe_underflow_without_changes() {
        use crate::document::ClipEffect;
        use svvm_core::animation::InterpolationMode;

        let mut project = Project::sample();
        project.tracks[0].clips.truncate(1);
        let source = &mut project.tracks[0].clips[0];
        source.start_frame = 20;
        source.duration_frames = 10;
        source.effects = vec![ClipEffect::Animated {
            effect: Box::new(ClipEffect::Mosaic { size: 3.0, shape: Default::default() }),
            channels: vec![vec![
                Keyframe { frame: 10, value: 1.0, interpolation: InterpolationMode::Linear },
                Keyframe { frame: 30, value: 2.0, interpolation: InterpolationMode::Linear },
            ]],
        }];
        let copy = EffectStackCopy::new(source, TransitionSide::Before);
        let mut target = source.clone();
        target.id = 101;
        target.start_frame = 30;
        target.effects.clear();
        let mut underflow_target = target.clone();
        underflow_target.id = 102;
        underflow_target.start_frame = 0;
        project.tracks[0].clips.extend([target, underflow_target]);
        let mut history = History::default();

        assert!(copy.paste(&mut project, &mut history, &BTreeSet::from([101, 102]), TransitionSide::Before, false).is_err());
        assert!(project.tracks[0].clips[1..].iter().all(|clip| clip.effects.is_empty()));
        assert!(!history.can_undo());

        project.tracks[0].clips[2].start_frame = 30;
        project.tracks[0].clips[2].preview_locked = true;
        assert!(copy.paste(&mut project, &mut history, &BTreeSet::from([101, 102]), TransitionSide::Before, false).is_err());
        assert!(project.tracks[0].clips[1..].iter().all(|clip| clip.effects.is_empty()));
        assert!(!history.can_undo());
    }

    #[test]
    fn scene_paste_checks_the_destination_graph_before_changing_any_layer() {
        let mut project = Project::sample();
        project.additional_scenes = vec![Project::sample(), Project::sample()];
        let scene = &mut project.tracks[0].clips[0];
        scene.kind = crate::document::ClipKind::Video;
        scene.scene_ref = Some(1);
        let copy = ClipCopy::new(&project, &BTreeSet::from([100])).unwrap();
        let mut history = History::default();
        let layer = project.tracks[0].id;
        let pasted = copy.paste(&mut project, &mut history, 1000, Some(layer)).unwrap();
        let added = project.tracks[0].clips.iter().find(|clip| pasted.contains(&clip.id)).unwrap();
        assert_eq!((added.scene_ref, added.start_frame), (Some(1), 1000));
        assert!(history.undo(&mut project).unwrap());

        assert!(crate::switch_project_scene(&mut project, 0, 1));
        project.selected_timeline_index = 1;
        assert!(copy.paste(&mut project, &mut history, 1000, None).unwrap_err().contains("循環"));
        let child = &mut project.tracks[0].clips[0];
        child.kind = crate::document::ClipKind::Video;
        child.scene_ref = Some(2);
        assert!(crate::switch_project_scene(&mut project, 1, 2));
        project.selected_timeline_index = 2;
        let count = project.tracks.len();
        assert!(copy.paste_layers(&mut project, &mut history, layer).unwrap_err().contains("循環"));
        assert_eq!(project.tracks.len(), count);
        assert!(!history.can_undo());
        project.additional_scenes[0].tracks[0].clips[0].scene_ref = None;
        copy.paste_layers(&mut project, &mut history, layer).unwrap();
        assert_eq!(project.tracks[0].clips[0].scene_ref, Some(1));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks.len(), count);
    }

    #[test]
    fn cut_removes_all_originals_and_can_be_undone_once() {
        let mut project = Project::sample();
        let ids = BTreeSet::from([100, 600]);
        let copy = ClipCopy::new(&project, &ids).unwrap();
        let mut history = History::default();
        copy.remove_originals(&mut project, &mut history).unwrap();
        assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| ids.contains(&clip.id)));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| ids.contains(&clip.id)).count(), 2);
        assert!(!history.can_undo());
    }
}
