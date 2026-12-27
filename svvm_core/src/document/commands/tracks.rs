use super::*;

impl Project {
    pub(super) fn apply_track_flags(
        &mut self,
        track_id: u64,
        visible: bool,
        muted: bool,
    ) -> Result<EditCommand, String> {
        let track = self.track_mut(track_id)?;
        let old_visible = track.visible;
        let old_muted = track.muted;
        track.visible = visible;
        track.muted = muted;
        Ok(EditCommand::SetTrackFlags {
            track_id,
            visible: old_visible,
            muted: old_muted,
        })
    }

    pub(super) fn apply_track_flags_many(&mut self, flags: Vec<(u64, bool, bool)>) -> Result<EditCommand, String> {
        if flags.iter().any(|(id, _, _)| !self.tracks.iter().any(|track| track.id == *id)) {
            return Err("選択したレイヤーが見つかりません".into());
        }
        let inverse = flags.into_iter().map(|(track_id, visible, muted)| {
            let track = self.tracks.iter_mut().find(|track| track.id == track_id).unwrap();
            let old = (track.id, track.visible, track.muted);
            track.visible = visible;
            track.muted = muted;
            old
        }).collect();
        Ok(EditCommand::SetTrackFlagsMany(inverse))
    }

    pub(super) fn apply_track_settings(
        &mut self,
        track_id: u64,
        name: String,
        color_argb: u32,
        volume: f64,
    ) -> Result<EditCommand, String> {
        if !volume.is_finite() || !(0.0..=10_000.0).contains(&volume) {
            return Err("Track volume must be finite and between 0 and 10000".into());
        }
        let track = self.track_mut(track_id)?;
        let old_name = std::mem::replace(&mut track.name, name);
        let old_color_argb = std::mem::replace(&mut track.color_argb, color_argb);
        let old_volume = std::mem::replace(&mut track.volume, volume);
        Ok(EditCommand::SetTrackSettings {
            track_id,
            name: old_name,
            color_argb: old_color_argb,
            volume: old_volume,
        })
    }

    pub(super) fn apply_track_mixer(
        &mut self,
        track_id: u64,
        volume: f64,
        audio: TrackAudio,
    ) -> Result<EditCommand, String> {
        if !volume.is_finite() || !(0.0..=10_000.0).contains(&volume) || !audio.validate() {
            return Err("Track mixer settings are invalid".into());
        }
        let track = self.track_mut(track_id)?;
        let old_volume = std::mem::replace(&mut track.volume, volume);
        let old_audio = std::mem::replace(&mut track.audio, audio);
        Ok(EditCommand::SetTrackMixer { track_id, volume: old_volume, audio: old_audio })
    }

    pub(super) fn apply_track_state_many(
        &mut self,
        states: Vec<(u64, String, u32, f64, bool, bool)>,
    ) -> Result<EditCommand, String> {
        if states.iter().any(|(id, _, _, volume, _, _)| {
            !volume.is_finite() || !(0.0..=10_000.0).contains(volume)
                || !self.tracks.iter().any(|track| track.id == *id)
        }) {
            return Err("レイヤー設定が無効です".into());
        }
        let inverse = states.into_iter().map(|(track_id, name, color_argb, volume, visible, muted)| {
            let track = self.tracks.iter_mut().find(|track| track.id == track_id).unwrap();
            let old = (track.id, std::mem::replace(&mut track.name, name),
                std::mem::replace(&mut track.color_argb, color_argb),
                std::mem::replace(&mut track.volume, volume),
                std::mem::replace(&mut track.visible, visible),
                std::mem::replace(&mut track.muted, muted));
            old
        }).collect();
        Ok(EditCommand::SetTrackStateMany(inverse))
    }

    pub(super) fn apply_move_tracks(&mut self, track_ids: BTreeSet<u64>, delta: isize) -> Result<EditCommand, String> {
        let mut indices = self.track_indices(&track_ids)?;
        if indices.iter().any(|i| i.checked_add_signed(delta).is_none_or(|to| to >= self.tracks.len())) {
            return Err("移動先のレイヤーがありません".into());
        }
        if delta > 0 { indices.reverse(); }
        for from in indices {
            let to = from.wrapping_add_signed(delta);
            if from < to {
                self.tracks[from..=to].rotate_left(1);
            } else {
                self.tracks[to..=from].rotate_right(1);
            }
        }
        Ok(EditCommand::MoveTracks { track_ids, delta: -delta })
    }

    pub(super) fn apply_remove_tracks(&mut self, track_ids: BTreeSet<u64>) -> Result<EditCommand, String> {
        let indices = self.track_indices(&track_ids)?;
        let tracks = indices.into_iter().rev().map(|i| (i, self.tracks.remove(i))).collect();
        Ok(EditCommand::RestoreTracks { tracks })
    }

    pub(super) fn apply_restore_tracks(&mut self, tracks: Vec<(usize, Track)>) -> Result<EditCommand, String> {
        let track_ids = tracks.iter().map(|(_, track)| track.id).collect::<BTreeSet<_>>();
        if track_ids.len() != tracks.len() || self.tracks.iter().any(|track| track_ids.contains(&track.id))
            || tracks.iter().rev().enumerate().any(|(n, (i, _))| *i > self.tracks.len() + n)
        {
            return Err("削除したレイヤーを復元できません".into());
        }
        for (index, track) in tracks.into_iter().rev() { self.tracks.insert(index, track); }
        Ok(EditCommand::RemoveTracks { track_ids })
    }

    pub(super) fn apply_insert_tracks(&mut self, index: usize, mut tracks: Vec<Track>) -> Result<EditCommand, String> {
        if index > self.tracks.len() {
            return Err(format!("Track index {index} is out of range"));
        }
        if tracks.is_empty() {
            return Err("No tracks to add".into());
        }
        let mut track_ids = self.tracks.iter().map(|existing| existing.id).collect::<HashSet<_>>();
        let mut clip_ids = self.tracks.iter().flat_map(|existing| &existing.clips)
            .map(|clip| clip.id).collect::<HashSet<_>>();
        for track in &mut tracks {
            if !track_ids.insert(track.id) {
                return Err(format!("Track {} already exists", track.id));
            }
            for clip in &track.clips {
                validate_clip(clip)?;
                if !clip_ids.insert(clip.id) {
                    return Err(format!("Clip {} already exists", clip.id));
                }
            }
            track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
        }
        let track_ids = tracks.iter().map(|track| track.id).collect();
        self.tracks.splice(index..index, tracks);
        Ok(EditCommand::RemoveTracksAt { index, track_ids })
    }

    pub(super) fn apply_remove_tracks_at(&mut self, index: usize, track_ids: Vec<u64>) -> Result<EditCommand, String> {
        let range = index..index.saturating_add(track_ids.len());
        if self.tracks.get(range.clone()).is_none_or(|tracks|
            !tracks.iter().map(|track| track.id).eq(track_ids.iter().copied()))
        {
            return Err("Layer order changed".into());
        }
        let tracks = self.tracks.drain(range).collect();
        Ok(EditCommand::InsertTracks { index, tracks })
    }

    pub(super) fn apply_paste_layers(&mut self, index: usize, layers: Vec<Vec<Clip>>) -> Result<EditCommand, String> {
        if layers.is_empty() || layers.iter().all(Vec::is_empty) {
            return Err("No clips to paste".into());
        }
        if index > self.tracks.len() {
            return Err(format!("Track index {index} is out of range"));
        }

        let reused = self.tracks[index..].iter().take(layers.len()).take_while(|t| t.clips.is_empty()).count();
        let insert_count = layers.len() - reused;
        if index + layers.len() > 1000 || self.used_layers() + insert_count > 1000 {
            return Err("Project cannot contain more than 1000 user layers".into());
        }
        let last = self.tracks.iter().map(|t| t.id).max().unwrap_or(0);
        last.checked_add(insert_count as u64).ok_or("Track ID range is exhausted")?;
        let mut ids: HashSet<_> = self.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
        for clip in layers.iter().flatten() {
            validate_clip(clip)?;
            if !ids.insert(clip.id) { return Err(format!("Clip {} already exists", clip.id)); }
        }
        let mut layers = layers;
        for clips in &mut layers { clips.sort_by_key(|clip| (clip.start_frame, clip.id)); }
        let inserted = layers.drain(reused..).enumerate().map(|(i, clips)| Track {
            clips, ..Track::empty_layer(last + i as u64 + 1)
        }).collect();
        self.execute(EditCommand::RestorePasteLayers { index, reused: layers, inserted })
    }

    pub(super) fn apply_restore_paste_layers(
        &mut self,
        index: usize,
        reused: Vec<Vec<Clip>>,
        inserted: Vec<Track>,
    ) -> Result<EditCommand, String> {
        let at = index + reused.len();
        let end = at + inserted.len();
        let Some(rows) = self.tracks.get_mut(index..at) else { return Err("Layer order changed".into()) };
        if rows.iter().any(|t| !t.clips.is_empty()) { return Err("Layer is occupied".into()); }
        for (track, clips) in rows.iter_mut().zip(reused) { track.clips = clips; }
        self.tracks.splice(at..at, inserted);
        let track_ids = self.tracks[index..end].iter().map(|t| t.id).collect();
        Ok(EditCommand::UndoPasteLayers { index, reused: at - index, track_ids })
    }

    pub(super) fn apply_undo_paste_layers(
        &mut self,
        index: usize,
        reused: usize,
        track_ids: Vec<u64>,
    ) -> Result<EditCommand, String> {
        let end = index + track_ids.len();
        let Some(rows) = self.tracks.get_mut(index..end) else { return Err("Layer order changed".into()) };
        if !rows.iter().map(|t| t.id).eq(track_ids) { return Err("Layer order changed".into()); }
        // Later edits may refer to inserted IDs even after viewport growth.
        let inserted = self.tracks.drain(index + reused..end).collect();
        let reused = self.tracks[index..index + reused].iter_mut().map(|t| std::mem::take(&mut t.clips)).collect();
        Ok(EditCommand::RestorePasteLayers { index, reused, inserted })
    }

    fn track_indices(&self, ids: &BTreeSet<u64>) -> Result<Vec<usize>, String> {
        let indices: Vec<_> = self.tracks.iter().enumerate()
            .filter_map(|(i, t)| ids.contains(&t.id).then_some(i)).collect();
        if indices.is_empty() || indices.len() != ids.len() {
            return Err("選択したレイヤーが見つかりません".into());
        }
        Ok(indices)
    }
}
