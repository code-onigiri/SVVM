use super::*;

impl Project {
    pub(super) fn apply_clip_groups(&mut self, groups: Vec<(u64, Option<u64>)>) -> Result<EditCommand, String> {
        let count = groups.len();
        let updates: std::collections::HashMap<_, _> = groups.into_iter().collect();
        if count != updates.len() || updates.values().any(|&group_id| group_id == Some(0)) {
            return Err("Invalid clip group assignment".into());
        }
        if self.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| updates.contains_key(&clip.id)).count() != count
        {
            return Err("Cannot group a clip that does not exist".into());
        }
        let groups = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .filter_map(|clip| updates.get(&clip.id).map(|&group| {
                (clip.id, std::mem::replace(&mut clip.group_id, group))
            })).collect();
        Ok(EditCommand::SetClipGroups { groups })
    }

    pub(super) fn apply_clip_preview_locks(&mut self, locks: Vec<(u64, bool)>) -> Result<EditCommand, String> {
        let count = locks.len();
        let updates: HashMap<_, _> = locks.into_iter().collect();
        if updates.len() != count || self.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| updates.contains_key(&clip.id)).count() != count
        {
            return Err("Invalid preview lock selection".into());
        }
        let locks = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .filter_map(|clip| updates.get(&clip.id).map(|&locked| {
                (clip.id, std::mem::replace(&mut clip.preview_locked, locked))
            })).collect();
        Ok(EditCommand::SetClipPreviewLocks { locks })
    }

    pub(super) fn apply_ripple_delete(
        &mut self,
        clips: Vec<(u64, u64)>,
        moves: Vec<(u64, u64)>,
    ) -> Result<EditCommand, String> {
        let remove_ids = self.validate_remove_clips(&clips)?;
        if let Some((clip_id, _)) = moves.iter().find(|(id, _)| remove_ids.contains_key(id)) {
            return Err(format!("Clip {clip_id} cannot be both removed and moved"));
        }
        let inverse_moves = if moves.is_empty() { Vec::new() } else { self.move_clips(&moves, 0)? };
        let removed = self.remove_validated_clips(remove_ids);
        Ok(EditCommand::RestoreRippleDelete { clips: removed, moves: inverse_moves })
    }

    pub(super) fn apply_restore_ripple_delete(
        &mut self,
        clips: Vec<(u64, Clip)>,
        moves: Vec<(u64, u64)>,
    ) -> Result<EditCommand, String> {
        let remove_ids: HashSet<_> = clips.iter().map(|(_, clip)| clip.id).collect();
        if remove_ids.len() != clips.len() {
            return Err("A clip appears more than once".into());
        }
        if let Some((clip_id, _)) = moves.iter().find(|(id, _)| remove_ids.contains(id)) {
            return Err(format!("Clip {clip_id} cannot be both restored and moved"));
        }
        self.validate_add_clips(&clips)?;
        let inverse_moves = if moves.is_empty() { Vec::new() } else { self.move_clips(&moves, 0)? };
        let removed = clips.iter().map(|(track, clip)| (*track, clip.id)).collect();
        self.insert_validated_clips(clips);
        Ok(EditCommand::RippleDelete { clips: removed, moves: inverse_moves })
    }

    pub(super) fn apply_move_clip_group(&mut self, clip_id: u64, start_frame: u64) -> Result<EditCommand, String> {
        let anchor = self.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        let group = anchor.group_id;
        let previous = anchor.start_frame;
        let delta = i128::from(start_frame) - i128::from(previous);
        let moves = self.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| clip.id == clip_id || group.is_some() && clip.group_id == group)
            .map(|clip| {
                u64::try_from(i128::from(clip.start_frame) + delta)
                    .map(|target| (clip.id, target))
                    .map_err(|_| format!("Clip {} or its keyframes would exceed the timeline range", clip.id))
            }).collect::<Result<Vec<_>, _>>()?;
        self.execute(EditCommand::MoveClips { moves })?;
        Ok(EditCommand::MoveClipGroup { clip_id, start_frame: previous })
    }

    pub(super) fn apply_clip_source_start(
        &mut self,
        clip_id: u64,
        source_start_frame: u64,
    ) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !clip.supports_source_start() {
            return Err("Source start can only be set on sourced video or audio clips and scene references".into());
        }
        Ok(EditCommand::SetClipSourceStart {
            clip_id,
            source_start_frame: std::mem::replace(&mut clip.source_start_frame, source_start_frame),
        })
    }

    pub(super) fn apply_resize_selection(
        &mut self,
        mut layers: HashMap<u64, usize>,
        delta: i128,
        mut playback: Option<(u64, ClipPlayback, u64, ClipEcho)>,
    ) -> Result<EditCommand, String> {
        if layers.is_empty() || layers.values().any(|&to| to >= self.tracks.len()) {
            return Err("移動先のレイヤーがありません。".into());
        }
        if let Some((id, rate, _, echo)) = playback && (!layers.contains_key(&id) || !rate.validate() || !echo.validate()) {
            return Err("再生速度を変更できません。".into());
        }
        let mut found = 0;
        let mut moving = 0;
        for (layer, track) in self.tracks.iter().enumerate() {
            for clip in &track.clips {
                let Some(&to) = layers.get(&clip.id) else { continue };
                let duration = i128::from(clip.duration_frames).checked_add(delta)
                    .and_then(|n| u64::try_from(n).ok()).filter(|&n| n > 0)
                    .ok_or("アイテムの長さが範囲外です。")?;
                clip.start_frame.checked_add(duration).ok_or("終了位置が範囲外です。")?;
                if let Some((id, rate, offset, _)) = playback && id == clip.id
                    && (!clip.supports_echo()
                        || (!clip.supports_source_start() && (rate != clip.playback || offset != clip.source_start_frame))) {
                    return Err("動画・音声ファイルまたは逆再生でないシーンを選択してください。".into());
                }
                found += 1;
                moving += usize::from(to != layer);
            }
        }
        if found != layers.len() { return Err("アイテムが見つかりません。".into()); }
        let mut moved = Vec::with_capacity(moving);
        for (layer, track) in self.tracks.iter_mut().enumerate() {
            moved.extend(track.clips.extract_if(.., |clip| {
                let Some(&to) = layers.get(&clip.id) else { return false };
                clip.duration_frames = (i128::from(clip.duration_frames) + delta) as u64;
                if let Some((id, rate, offset, echo)) = &mut playback && *id == clip.id {
                    std::mem::swap(rate, &mut clip.playback);
                    std::mem::swap(offset, &mut clip.source_start_frame);
                    std::mem::swap(echo, &mut clip.echo);
                }
                to != layer
            }).map(|clip| (layer as u64, clip)));
        }
        for (from, clip) in &mut moved {
            let to = std::mem::replace(layers.get_mut(&clip.id).unwrap(), *from as usize);
            *from = self.tracks[to].id;
        }
        if !moved.is_empty() { self.insert_validated_clips(moved); }
        Ok(EditCommand::ResizeSelection { layers, delta: -delta, playback })
    }

    pub(super) fn apply_dialogue_placement(
        &mut self,
        edit: Box<EditCommand>,
        mut durations: Vec<(u64, u64, u64)>,
    ) -> Result<EditCommand, String> {
        // The wrapped edit only adds/removes new dialogue, never the existing bases.
        for &(track, id, duration) in &durations {
            let base = self.clip_mut(track, id)?;
            if duration == 0 || base.start_frame.checked_add(duration).is_none() {
                return Err("立ち絵の長さがタイムラインの範囲外です。".into());
            }
        }
        let inverse = self.execute(*edit)?;
        for (track, id, duration) in &mut durations {
            std::mem::swap(&mut self.clip_mut(*track, *id)?.duration_frames, duration);
        }
        Ok(EditCommand::DialoguePlacement { edit: Box::new(inverse), durations })
    }

    pub(super) fn apply_add_clips(&mut self, clips: Vec<(u64, Clip)>) -> Result<EditCommand, String> {
        self.validate_add_clips(&clips)?;
        let inverse = clips.iter().map(|(track_id, clip)| (*track_id, clip.id)).collect();
        self.insert_validated_clips(clips);
        Ok(EditCommand::RemoveClips { clips: inverse })
    }

    pub(super) fn apply_remove_clips(&mut self, clips: Vec<(u64, u64)>) -> Result<EditCommand, String> {
        let ids = self.validate_remove_clips(&clips)?;
        Ok(EditCommand::AddClips { clips: self.remove_validated_clips(ids) })
    }

    pub(super) fn apply_replace_clips(
        &mut self,
        remove: Vec<(u64, u64)>,
        insert: Vec<(u64, Clip)>,
        mut moves: HashMap<u64, u64>,
    ) -> Result<EditCommand, String> {
        if remove.is_empty() || insert.is_empty() {
            return Err("置換には削除対象と追加対象の両方が必要です。".into());
        }

        let remove_ids: HashMap<_, _> = remove.iter().map(|&(track, id)| (id, track)).collect();
        if remove_ids.len() != remove.len() {
            return Err("削除するアイテムが重複しています。".into());
        }
        let mut incoming = HashMap::with_capacity(insert.len());
        let mut ranges = HashMap::<u64, Vec<_>>::new();
        for (track_id, clip) in &insert {
            validate_clip(clip)?;
            if incoming.insert(clip.id, *track_id).is_some() {
                return Err(format!("クリップ {} の追加指定が重複しています。", clip.id));
            }
            ranges.entry(*track_id).or_default().push((clip.start_frame, clip.start_frame + clip.duration_frames));
        }
        let mut found = HashSet::with_capacity(remove.len() + moves.len());
        for track in &self.tracks {
            let mut old = Vec::new();
            let mut new = ranges.remove(&track.id).unwrap_or_default();
            for clip in &track.clips {
                if incoming.contains_key(&clip.id) && !remove_ids.contains_key(&clip.id) {
                    return Err(format!("クリップ {} は既に存在します。", clip.id));
                }
                if let Some(&start) = moves.get(&clip.id) {
                    clip.validate_move(start)?;
                    new.push((start, start + clip.duration_frames));
                } else if let Some(&id) = remove_ids.get(&clip.id) {
                    if track.id != id { return Err("置換対象のレイヤーが一致しません。".into()); }
                } else { continue; }
                if !found.insert(clip.id) { return Err("アイテムのIDが重複しています。".into()); }
                old.push((clip.start_frame, clip.start_frame.saturating_add(clip.duration_frames)));
            }
            // Both directions must be valid: a shorter take must not make Undo impossible.
            for mut spans in [old, new] {
                if spans.is_empty() { continue; }
                spans.sort_unstable();
                if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                    return Err("置換対象のアイテム同士が重なります。".into());
                }
                for clip in &track.clips {
                    if found.contains(&clip.id) { continue; }
                    let i = spans.partition_point(|&(_, end)| end <= clip.start_frame);
                    if spans.get(i).is_some_and(|&(start, _)| start < clip.start_frame.saturating_add(clip.duration_frames)) {
                        return Err("別のアイテムと重なります。先に空きを作ってください。".into());
                    }
                }
            }
        }
        if found.len() != remove.len() + moves.len() || !ranges.is_empty() {
            return Err("置換対象のアイテムまたはレイヤーが見つかりません。".into());
        }
        let inverse = insert.iter().map(|(track, clip)| (*track, clip.id)).collect();
        let mut removed = Vec::with_capacity(remove.len());
        for track in &mut self.tracks {
            removed.extend(track.clips.extract_if(.., |clip| remove_ids.contains_key(&clip.id))
                .map(|clip| (track.id, clip)));
            for clip in &mut track.clips {
                if let Some(start) = moves.get_mut(&clip.id) {
                    *start = clip.move_to(*start);
                }
            }
        }
        self.insert_validated_clips(insert);
        Ok(EditCommand::ReplaceClips { remove: inverse, insert: removed, moves })
    }

    pub(super) fn apply_add_clip(&mut self, track_id: u64, clip: Clip) -> Result<EditCommand, String> {
        validate_clip(&clip)?;
        let clip_id = clip.id;
        if self.tracks.iter().flat_map(|track| &track.clips).any(|existing| existing.id == clip_id) {
            return Err(format!("Clip {clip_id} already exists"));
        }
        let target = self.track_mut(track_id)?;
        target.clips.push(clip);
        target.clips.sort_by_key(|item| (item.start_frame, item.id));
        Ok(EditCommand::RemoveClip {
            track_id,
            clip_id,
        })
    }

    pub(super) fn apply_remove_clip(&mut self, track_id: u64, clip_id: u64) -> Result<EditCommand, String> {
        let target = self.track_mut(track_id)?;
        let index = target
            .clips
            .iter()
            .position(|item| item.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        let clip = target.clips.remove(index);
        Ok(EditCommand::AddClip { track_id, clip })
    }

    pub fn move_clip_to_track(
        &mut self,
        clip_id: u64,
        target_track_id: u64,
    ) -> Result<u64, String> {
        let (source, anchor) = self.tracks.iter().enumerate().find_map(|(index, track)|
            track.clips.iter().find(|clip| clip.id == clip_id).map(|clip| (index, clip)))
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        let target = self.tracks.iter().position(|track| track.id == target_track_id)
            .ok_or_else(|| format!("Track {target_track_id} not found"))?;
        if source != target {
            let moves: Vec<_> = self.tracks.iter().flat_map(|track| &track.clips)
                .filter(|clip| clip.id == clip_id || anchor.group_id.is_some() && clip.group_id == anchor.group_id)
                .map(|clip| (clip.id, clip.start_frame)).collect();
            self.move_clips(&moves, target as isize - source as isize)?;
        }
        Ok(self.tracks[source].id)
    }

    pub(super) fn move_clips(&mut self, moves: &[(u64, u64)], layers: isize) -> Result<Vec<(u64, u64)>, String> {
        if moves.is_empty() {
            return Err("No clips to move".into());
        }
        let mut targets = HashMap::with_capacity(moves.len());
        for &(id, start) in moves {
            if targets.insert(id, (start, None)).is_some() {
                return Err(format!("Clip {id} appears more than once"));
            }
        }
        // Validate the whole selection before mutating any track. Keep the old
        // frames in the same index so Undo follows request order, not layer order.
        let count = self.tracks.len();
        for (index, track) in self.tracks.iter().enumerate() {
            for clip in &track.clips {
                let Some((start, old)) = targets.get_mut(&clip.id) else { continue };
                if old.replace(clip.start_frame).is_some() {
                    return Err(format!("Clip {} not found uniquely", clip.id));
                }
                clip.validate_move(*start)?;
                if index.checked_add_signed(layers).is_none_or(|to| to >= count) {
                    return Err("移動先のレイヤーがありません。".into());
                }
            }
        }
        let mut inverse = Vec::with_capacity(moves.len());
        for &(id, _) in moves {
            let old = targets[&id].1.ok_or_else(|| format!("Clip {id} not found"))?;
            inverse.push((id, old));
        }
        // Visit destinations first so a clip can never move twice in one drag.
        for step in 0..count {
            let index = if layers > 0 { count - 1 - step } else { step };
            let track = &mut self.tracks[index];
            let mut touched = false;
            for clip in &mut track.clips {
                let Some(&(start, _)) = targets.get(&clip.id) else { continue };
                clip.move_to(start);
                touched = true;
            }
            if !touched { continue; }
            if layers == 0 {
                track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
            } else {
                let [src, dst] = self.tracks.get_disjoint_mut([index, index.wrapping_add_signed(layers)]).unwrap();
                dst.clips.extend(src.clips.extract_if(.., |clip| targets.contains_key(&clip.id)));
                dst.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
            }
        }
        Ok(inverse)
    }

    fn validate_remove_clips(&self, clips: &[(u64, u64)]) -> Result<HashMap<u64, usize>, String> {
        if clips.is_empty() {
            return Err("No clips to remove".into());
        }
        let mut ids = HashMap::with_capacity(clips.len());
        for (i, &(_, id)) in clips.iter().enumerate() {
            if ids.insert(id, i).is_some() {
                return Err(format!("Clip {id} appears more than once"));
            }
        }
        let mut found = vec![false; clips.len()];
        for track in &self.tracks {
            for clip in &track.clips {
                let Some(&i) = ids.get(&clip.id) else { continue };
                let (track_id, clip_id) = clips[i];
                if found[i] || track.id != track_id {
                    return Err(format!("Clip {clip_id} not found uniquely on track {track_id}"));
                }
                found[i] = true;
            }
        }
        if let Some(i) = found.iter().position(|seen| !seen) {
            let (track_id, clip_id) = clips[i];
            if !self.tracks.iter().any(|t| t.id == track_id) {
                return Err(format!("Track {track_id} not found"));
            }
            return Err(format!("Clip {clip_id} not found uniquely on track {track_id}"));
        }
        Ok(ids)
    }

    fn remove_validated_clips(&mut self, ids: HashMap<u64, usize>) -> Vec<(u64, Clip)> {
        let mut removed = Vec::with_capacity(ids.len());
        for track in &mut self.tracks {
            removed.extend(track.clips.extract_if(.., |clip| ids.contains_key(&clip.id))
                .map(|clip| (track.id, clip)));
            if removed.len() == ids.len() { break; }
        }
        // Compact each track once, then restore the caller's order in the inverse.
        removed.sort_unstable_by_key(|(_, clip)| ids[&clip.id]);
        removed
    }

    fn insert_validated_clips(&mut self, clips: Vec<(u64, Clip)>) {
        let mut touched = HashSet::new();
        for (track_id, clip) in clips {
            self.track_mut(track_id).expect("validated destination").clips.push(clip);
            touched.insert(track_id);
        }
        for track in self.tracks.iter_mut().filter(|track| touched.contains(&track.id)) {
            track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
        }
    }

    fn validate_add_clips(&self, clips: &[(u64, Clip)]) -> Result<(), String> {
        if clips.is_empty() {
            return Err("No clips to add".into());
        }
        let mut clip_ids: HashSet<_> = self.tracks.iter().flat_map(|track| &track.clips)
            .map(|clip| clip.id).collect();
        for (track_id, clip) in clips {
            if !self.tracks.iter().any(|track| track.id == *track_id) {
                return Err(format!("Track {track_id} not found"));
            }
            validate_clip(clip)?;
            if !clip_ids.insert(clip.id) {
                return Err(format!("Clip {} already exists", clip.id));
            }
        }
        Ok(())
    }
}
