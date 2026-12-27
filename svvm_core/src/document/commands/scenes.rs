use super::*;

impl Project {
    pub(super) fn apply_timeline_video(
        &mut self,
        [width, height]: [u32; 2],
        [num, den]: [u32; 2],
        background: u32,
        audio_sample_rate: u32,
        retimed_tracks: Option<Vec<Track>>,
    ) -> Result<EditCommand, String> {
        validate_video_edit([width, height], [num, den], audio_sample_rate)?;
        Ok(EditCommand::SetTimelineVideo {
            size: [std::mem::replace(&mut self.width, width), std::mem::replace(&mut self.height, height)],
            rate: [std::mem::replace(&mut self.frame_rate_num, num), std::mem::replace(&mut self.frame_rate_den, den)],
            background: std::mem::replace(&mut self.background_argb, background),
            audio_sample_rate: std::mem::replace(&mut self.audio_sample_rate, audio_sample_rate),
            retimed_tracks: retimed_tracks.map(|tracks| std::mem::replace(&mut self.tracks, tracks)),
        })
    }

    pub(super) fn apply_camera(&mut self, camera: Option<CameraSettings>) -> Result<EditCommand, String> {
        if camera.as_ref().is_some_and(|settings| !settings.validate()) {
            return Err("カメラ設定が範囲外です。".into());
        }
        Ok(EditCommand::SetCamera(std::mem::replace(&mut self.camera, camera)))
    }

    pub(super) fn apply_pronunciation(
        &mut self,
        pronunciation: BTreeMap<String, String>,
    ) -> Result<EditCommand, String> {
        if !valid_pronunciation(&pronunciation) {
            return Err("Pronunciation terms and readings must not be blank or contain control or line-separator characters".into());
        }
        let previous = std::mem::replace(&mut self.pronunciation, pronunciation);
        Ok(EditCommand::SetPronunciation {
            pronunciation: previous,
        })
    }

    pub(super) fn apply_voice_characters(
        &mut self,
        characters: BTreeMap<String, VoiceProfile>,
    ) -> Result<EditCommand, String> {
        validate_characters(&characters)?;
        let previous = std::mem::replace(&mut self.voice_characters, characters);
        Ok(EditCommand::SetVoiceCharacters {
            characters: previous,
        })
    }

    pub(super) fn apply_grid(&mut self, grid: Option<crate::timeline_grid::Grid>) -> Result<EditCommand, String> {
        if let Some(grid) = grid { grid.validate()?; }
        Ok(EditCommand::SetGrid(std::mem::replace(&mut self.grid, grid)))
    }

    pub(super) fn apply_insert_scene_template(
        &mut self,
        index: usize,
        scenes: Vec<Project>,
    ) -> Result<EditCommand, String> {
        let count = scenes.len();
        let active = self.selected_timeline_index;
        if count == 0 || index != active + 1 || active > self.additional_scenes.len() {
            return Err("シーンの挿入先が範囲外です。".into());
        }
        switch_project_scene(self, active, 0);
        for target in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
            .flat_map(|track| &mut track.clips).filter_map(|clip| clip.scene_ref.as_mut()) {
            if *target >= index { *target += count; }
        }
        self.additional_scenes.splice(index - 1..index - 1, scenes);
        self.selected_timeline_index = index;
        switch_project_scene(self, 0, index);
        Ok(EditCommand::RemoveSceneTemplate { index, count })
    }

    pub(super) fn apply_remove_scene_template(&mut self, index: usize, count: usize) -> Result<EditCommand, String> {
        if index == 0 || index != self.selected_timeline_index || count == 0
            || index - 1 + count > self.additional_scenes.len() {
            return Err("シーンの挿入を取り消せません。".into());
        }
        switch_project_scene(self, index, 0);
        let scenes = self.additional_scenes.drain(index - 1..index - 1 + count).collect();
        for target in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
            .flat_map(|track| &mut track.clips).filter_map(|clip| clip.scene_ref.as_mut()) {
            if *target >= index + count { *target -= count; }
        }
        self.selected_timeline_index = index - 1;
        switch_project_scene(self, 0, index - 1);
        Ok(EditCommand::InsertSceneTemplate { index, scenes })
    }

    pub(super) fn apply_delete_scene(&mut self, index: usize, select: usize) -> Result<EditCommand, String> {
        let active = self.selected_timeline_index;
        let last = self.additional_scenes.len();
        if index > last || active > last || select >= last {
            return Err("削除できるシーンがありません。".into());
        }
        switch_project_scene(self, active, 0);
        // Keep project-wide dictionaries and settings on the root.
        if index == 0 { self.exchange_root(); }
        let scene = self.additional_scenes.remove(index.saturating_sub(1));
        let mut references = Vec::new();
        for (s, timeline) in std::iter::once(&mut self.tracks).chain(self.additional_scenes.iter_mut().map(|s| &mut s.tracks)).enumerate() {
            for (t, track) in timeline.iter_mut().enumerate() {
                for i in (0..track.clips.len()).rev() {
                    if let Some(target) = &mut track.clips[i].scene_ref {
                        if *target == index {
                            references.push((s, t, i, track.clips.remove(i)));
                        } else if *target > index { *target -= 1; }
                    }
                }
            }
        }
        self.selected_timeline_index = select;
        switch_project_scene(self, 0, self.selected_timeline_index);
        Ok(EditCommand::RestoreScene { index, active, scene: Box::new(scene), references })
    }

    pub(super) fn apply_restore_scene(
        &mut self,
        index: usize,
        active: usize,
        scene: Box<Project>,
        references: Vec<(usize, usize, usize, Clip)>,
    ) -> Result<EditCommand, String> {
        let count = self.additional_scenes.len() + 1;
        if index > count || active > count || self.selected_timeline_index >= count {
            return Err("シーンを復元できません。".into());
        }
        let select = self.selected_timeline_index;
        switch_project_scene(self, select, 0);
        for clip in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
            .flat_map(|track| &mut track.clips) {
            if let Some(target) = &mut clip.scene_ref && *target >= index { *target += 1; }
        }
        for (s, t, i, clip) in references.into_iter().rev() {
            let tracks = if s == 0 { &mut self.tracks } else { &mut self.additional_scenes[s - 1].tracks };
            tracks[t].clips.insert(i, clip);
        }
        self.additional_scenes.insert(index.saturating_sub(1), *scene);
        if index == 0 { self.exchange_root(); }
        self.selected_timeline_index = active;
        switch_project_scene(self, 0, active);
        Ok(EditCommand::DeleteScene { index, select })
    }

    pub(super) fn apply_swap_scenes(&mut self, left: usize) -> Result<EditCommand, String> {
        let active = self.selected_timeline_index;
        if left >= self.additional_scenes.len() || active > self.additional_scenes.len() {
            return Err("シーンの移動先が範囲外です。".into());
        }
        // Timeline contents live in the root while editing; titles stay in tab order.
        switch_project_scene(self, active, 0);
        if left == 0 {
            self.exchange_root();
        } else {
            self.additional_scenes.swap(left - 1, left);
        }
        self.selected_timeline_index = swapped_index(active, left);
        switch_project_scene(self, 0, self.selected_timeline_index);
        for clip in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
            .flat_map(|track| &mut track.clips) {
            if let Some(index) = &mut clip.scene_ref { *index = swapped_index(*index, left); }
        }
        Ok(EditCommand::SwapScenes { left })
    }

    pub(super) fn apply_rename_scene(&mut self, index: usize, title: String) -> Result<EditCommand, String> {
        let scene = if index == 0 { self } else {
            self.additional_scenes.get_mut(index - 1)
                .ok_or_else(|| format!("Scene index {index} is out of range"))?
        };
        let title = std::mem::replace(&mut scene.title, title);
        Ok(EditCommand::RenameScene { index, title })
    }

    pub(super) fn apply_scene_reference(
        &mut self,
        track_id: u64,
        clip_id: u64,
        owner: usize,
        target: usize,
    ) -> Result<EditCommand, String> {
        if owner > self.additional_scenes.len() || target > self.additional_scenes.len() {
            return Err("Scene index is out of range".into());
        }
        if self.scene_reaches(target, owner) {
            return Err("Scene reference would create a cycle".into());
        }
        let clip = self.clip_mut(track_id, clip_id)?;
        let current = clip.scene_ref.as_mut().ok_or("Clip does not reference a scene")?;
        let target = std::mem::replace(current, target);
        Ok(EditCommand::SetSceneReference { track_id, clip_id, owner, target })
    }
}
