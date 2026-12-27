use super::*;

impl Project {
    pub(super) fn apply_trim_clip(
        &mut self,
        track_id: u64,
        clip_id: u64,
        duration_frames: u64,
    ) -> Result<EditCommand, String> {
        if duration_frames == 0 {
            return Err("Clip duration must be positive".into());
        }
        let clip = self.clip_mut(track_id, clip_id)?;
        let old_duration = clip.duration_frames;
        if clip.start_frame.checked_add(duration_frames).is_none() {
            return Err("Clip end exceeds timeline range".into());
        }
        clip.duration_frames = duration_frames;
        Ok(EditCommand::TrimClip {
            track_id,
            clip_id,
            duration_frames: old_duration,
        })
    }

    pub(super) fn apply_split_clips(
        &mut self,
        parts: Vec<(u64, Clip, Clip)>,
        group_changes: Vec<(u64, Option<u64>, Option<u64>)>,
        undo: bool,
    ) -> Result<EditCommand, String> {
        if parts.is_empty() && group_changes.is_empty() {
            return Err("No clips to split".into());
        }
        let existing = self.tracks.iter().flat_map(|track| &track.clips)
            .map(|clip| clip.id).collect::<HashSet<_>>();
        let mut ids = HashSet::new();
        for (track_id, original, right) in &parts {
            if !ids.insert(original.id) || !ids.insert(right.id) {
                return Err("Split contains duplicate clip IDs".into());
            }
            let track = self.tracks.iter().find(|track| track.id == *track_id)
                .ok_or_else(|| format!("Track {track_id} not found"))?;
            let left_count = track.clips.iter().filter(|clip| clip.id == original.id).count();
            let right_count = track.clips.iter().filter(|clip| clip.id == right.id).count();
            if (!undo && (left_count != 1 || right_count != 0 || existing.contains(&right.id)))
                || (undo && (left_count != 1 || right_count != 1))
            {
                return Err(format!("Split clips are not present uniquely on track {track_id}"));
            }
            let end_frame = original.start_frame.checked_add(original.duration_frames)
                .ok_or_else(|| "Clip end exceeds timeline range".to_string())?;
            if right.start_frame <= original.start_frame
                || right.start_frame >= end_frame
                || right.start_frame.checked_add(right.duration_frames) != Some(end_frame)
            {
                return Err(format!("Invalid split range for clip {}", original.id));
            }
            if matches!(original.kind, ClipKind::Audio | ClipKind::Video) && !crate::speed::animated(original) {
                let offset = right.start_frame - original.start_frame;
                let expected = original.source_start_frame.checked_add(source_frame_offset(offset, original.playback)?)
                    .ok_or_else(|| "Clip source range exceeds frame range".to_string())?;
                if right.source_start_frame != expected {
                    return Err(format!("Invalid source offset for split clip {}", original.id));
                }
            }
            validate_clip(original)?;
            validate_clip(right)?;
        }
        let mut group_ids = HashSet::new();
        for (clip_id, old_group, new_group) in &group_changes {
            if !group_ids.insert(*clip_id) {
                return Err(format!("Clip {clip_id} appears more than once in group changes"));
            }
            let expected = if undo { new_group } else { old_group };
            let found = self.tracks.iter().flat_map(|track| &track.clips)
                .filter(|clip| clip.id == *clip_id).collect::<Vec<_>>();
            if found.len() != 1 || found[0].group_id != *expected {
                return Err(format!("Clip {clip_id} group assignment changed"));
            }
        }
        if undo {
            for (track_id, original, right) in &parts {
                let track = self.track_mut(*track_id)?;
                let left_index = track.clips.iter().position(|clip| clip.id == original.id).unwrap();
                let right_index = track.clips.iter().position(|clip| clip.id == right.id).unwrap();
                track.clips[left_index] = original.clone();
                track.clips.remove(right_index);
                track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
            }
        } else {
            for (track_id, original, right) in &parts {
                let track = self.track_mut(*track_id)?;
                let index = track.clips.iter().position(|clip| clip.id == original.id).unwrap();
                let mut left = split_clip_left(original, right.start_frame);
                left.duration_frames = right.start_frame - original.start_frame;
                track.clips[index] = left;
                track.clips.push(right.clone());
                track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
            }
        }
        for &(clip_id, old_group, new_group) in &group_changes {
            let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                .find(|clip| clip.id == clip_id).unwrap();
            clip.group_id = if undo { old_group } else { new_group };
        }
        Ok(EditCommand::SplitClips { parts, group_changes, undo: !undo })
    }

    pub(super) fn apply_split_clip(
        &mut self,
        track_id: u64,
        clip_id: u64,
        frame: u64,
        right_id: u64,
    ) -> Result<EditCommand, String> {
        if self.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == right_id) {
            return Err(format!("Clip {right_id} already exists"));
        }
        let target = self.track_mut(track_id)?;
        let index = target.clips.iter().position(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found on track {track_id}"))?;
        let original = target.clips[index].clone();
        let right = split_clip_right(&original, frame, right_id)?;
        let mut left = split_clip_left(&original, frame);
        left.duration_frames = frame - original.start_frame;
        target.clips[index] = left;
        target.clips.push(right);
        target.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
        Ok(EditCommand::RestoreSplit { track_id, clip: original, frame, right_id })
    }

    pub(super) fn apply_restore_split(
        &mut self,
        track_id: u64,
        clip: Clip,
        frame: u64,
        right_id: u64,
    ) -> Result<EditCommand, String> {
        validate_clip(&clip)?;
        let target = self.track_mut(track_id)?;
        let left_index = target.clips.iter().position(|item| item.id == clip.id)
            .ok_or_else(|| format!("Clip {} not found on track {track_id}", clip.id))?;
        let right_index = target.clips.iter().position(|item| item.id == right_id)
            .ok_or_else(|| format!("Clip {right_id} not found on track {track_id}"))?;
        target.clips[left_index] = clip.clone();
        target.clips.remove(right_index);
        target.clips.sort_by_key(|item| (item.start_frame, item.id));
        Ok(EditCommand::SplitClip { track_id, clip_id: clip.id, frame, right_id })
    }

    pub(super) fn apply_trim_clip_start(
        &mut self,
        track_id: u64,
        clip_id: u64,
        start_frame: u64,
    ) -> Result<EditCommand, String> {
        let clip = self.clip_mut(track_id, clip_id)?;
        let end_frame = clip.start_frame.checked_add(clip.duration_frames)
            .ok_or_else(|| "Clip end exceeds timeline range".to_string())?;
        if start_frame >= end_frame {
            return Err("Clip start must be before its end".into());
        }
        if crate::speed::animated(clip) && end_frame - start_frame > 4_000_000 {
            return Err("Animated speed clips cannot exceed 4,000,000 frames".into());
        }
        let old_start = clip.start_frame;
        let old_duration = clip.duration_frames;
        let old_source_start = clip.source_start_frame;
        let old_speed_offset = clip.speed_offset;
        let old_speed_reverse = clip.speed_reverse;
        if crate::speed::animated(clip) && clip.supports_speed() {
            let original = clip.clone();
            crate::speed::advance(&original, clip, (i128::from(start_frame) - i128::from(old_start)) as f64);
        } else if matches!(clip.kind, ClipKind::Audio | ClipKind::Video) {
            let offset = source_frame_offset(old_start.abs_diff(start_frame), clip.playback)?;
            clip.source_start_frame = if start_frame < old_start {
                old_source_start.checked_sub(offset)
                    .ok_or_else(|| "Clip source cannot extend before its source start".to_string())?
            } else {
                old_source_start.checked_add(offset)
                    .ok_or_else(|| "Clip source range exceeds frame range".to_string())?
            };
        }
        clip.start_frame = start_frame;
        clip.duration_frames = end_frame - start_frame;
        self.track_mut(track_id)?.clips.sort_by_key(|item| (item.start_frame, item.id));
        Ok(EditCommand::RestoreTrimClipStart {
            track_id, clip_id, start_frame: old_start, duration_frames: old_duration,
            source_start_frame: old_source_start, speed_offset: old_speed_offset, speed_reverse: old_speed_reverse,
        })
    }

    pub(super) fn apply_restore_trim_clip_start(
        &mut self,
        track_id: u64,
        clip_id: u64,
        start_frame: u64,
        duration_frames: u64,
        source_start_frame: u64,
        speed_offset: f64,
        speed_reverse: Option<bool>,
    ) -> Result<EditCommand, String> {
        if duration_frames == 0 || start_frame.checked_add(duration_frames).is_none() || !speed_offset.is_finite()
            || duration_frames > 4_000_000 && (
                speed_offset != 0.0 || speed_reverse.is_some()
                    || self.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == clip_id)
                        .is_some_and(crate::speed::animated)
            )
        {
            return Err("Invalid restored clip range or speed settings".into());
        }
        let clip = self.clip_mut(track_id, clip_id)?;
        let inverse = EditCommand::RestoreTrimClipStart {
            track_id, clip_id, start_frame: clip.start_frame, duration_frames: clip.duration_frames,
            source_start_frame: clip.source_start_frame, speed_offset: clip.speed_offset, speed_reverse: clip.speed_reverse,
        };
        clip.start_frame = start_frame;
        clip.duration_frames = duration_frames;
        clip.source_start_frame = source_start_frame;
        clip.speed_offset = speed_offset;
        clip.speed_reverse = speed_reverse;
        self.track_mut(track_id)?.clips.sort_by_key(|item| (item.start_frame, item.id));
        Ok(inverse)
    }
}
