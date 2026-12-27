use crate::document::{Clip, ClipKind, Project, Track, TransitionSide};
use std::{collections::{BTreeMap, BTreeSet, btree_map::Entry}, path::Path};

/// A validated project fragment. Its representation is intentionally private.
pub struct Template(Project);

impl Template {
    pub(super) fn project(&self) -> &Project { &self.0 }

    pub fn capture(project: &Project, selection: &BTreeSet<u64>) -> Result<Self, String> {
        if selection.is_empty() {
            return Err("Select at least one clip".into());
        }
        let last_track = project.tracks.iter().rposition(|track|
            track.clips.iter().any(|clip| selection.contains(&clip.id)));
        let mut found = 0;
        let mut tracks = Vec::new();
        for track in project.tracks.iter().take(last_track.map_or(0, |index| index + 1)) {
            let mut clips = Vec::new();
            for clip in track.clips.iter().filter(|clip| selection.contains(&clip.id)) {
                if clip.scene_ref.is_some() {
                    return Err(format!("Clip '{}': scene references are not supported in templates", clip.name));
                }
                clips.push(clip.clone());
            }
            found += clips.len();
            tracks.push(Track { id: track.id, name: track.name.clone(), kind: track.kind,
                audio: track.audio.clone(),
                visible: track.visible, muted: track.muted, color_argb: track.color_argb, volume: track.volume, clips });
        }
        if found != selection.len() {
            return Err("Selection contains a clip that does not exist".into());
        }
        let first = tracks.iter().position(|track| !track.clips.is_empty()).unwrap_or(0);
        tracks.drain(..first);
        let fragment = Project {
            schema_version: project.schema_version,
            camera: None,
            title: "Clip template".into(),
            width: project.width,
            height: project.height,
            frame_rate_num: project.frame_rate_num,
            frame_rate_den: project.frame_rate_den,
            audio_sample_rate: project.audio_sample_rate,
            scale: 100.0,
            position_x: 0.0,
            position_y: 0.0,
            rotation: 0.0,
            opacity: 100.0,
            background_argb: 0xff00_0000,
            pronunciation: Default::default(),
            voice_characters: Default::default(),
            tracks,
            additional_scenes: Vec::new(),
            current_frame: 0, grid: None,
            selected_timeline_index: 0,
            layout_xml: None,
            tool_states: None,
            characters: None,
            collapsed_groups: Vec::new(),
        };

        fragment.validate()?;
        Ok(Self(fragment))
    }

    pub fn save(self, path: &Path) -> Result<(), String> {
        require_extension(path)?;
        let mut project = self.0;
        let destination = path.canonicalize().ok();
        for clip in project.tracks.iter_mut().flat_map(|track| &mut track.clips) {
            require_media(clip)?;
            crate::scene_template::save_clip_media(clip, destination.as_deref(), path)?;
        }
        project.save(path).map_err(|error| format!("Could not save clip template: {error}"))
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        Self::read_media(path, false)
    }

    pub(super) fn read(path: &Path) -> Result<Self, String> {
        Self::read_media(path, true)
    }

    fn read_media(path: &Path, effects_only: bool) -> Result<Self, String> {
        require_extension(path)?;
        let mut project = Project::load(path).map_err(|error| format!("Could not load clip template: {error}"))?;
        if !project.additional_scenes.is_empty() {
            return Err("Clip template must not contain additional scenes".into());
        }
        if project.tracks.iter().all(|track| track.clips.is_empty()) {
            return Err("Clip template contains no clips".into());
        }
        for clip in project.tracks.iter_mut().flat_map(|track| &mut track.clips) {
            if clip.scene_ref.is_some() {
                return Err(format!("Clip '{}': scene references are not supported in templates", clip.name));
            }
            if !effects_only { require_media(clip)?; }
            crate::scene_template::load_clip_media(clip, path, effects_only)?;
        }
        Ok(Self(project))
    }

    fn check_rate(&self, project: &Project) -> Result<(), String> {
        if u64::from(project.frame_rate_num) * u64::from(self.0.frame_rate_den)
            != u64::from(self.0.frame_rate_num) * u64::from(project.frame_rate_den)
        {
            return Err("Template and project frame rates do not match".into());
        }
        Ok(())
    }

    pub(super) fn effects(&self, project: &Project, side: TransitionSide) -> Result<crate::clipboard::EffectStackCopy, String> {
        let mut sources = self.0.tracks.iter()
            .flat_map(|track| track.clips.chunk_by(crate::regenerate::matching_poses))
            .map(|run| &run[0])
            .filter(|clip| !clip.effect_stack(side).is_empty());
        let clip = sources.next().ok_or("テンプレートに効果の付いたアイテムがありません")?;
        if sources.next().is_some() {
            return Err("効果の付いたアイテムが複数あるため、追加する効果を特定できません".into());
        }
        let effects = clip.effect_stack(side);
        if effects.iter().any(|effect| !effect.channels().is_empty()) {
            self.check_rate(project)?;
        }
        Ok(crate::clipboard::EffectStackCopy::new(clip, side))
    }

    pub(super) fn place_items(self, project: &Project, at: u64) -> Result<Vec<(usize, Clip)>, String> {
        Ok(self.place(project, at)?.into_iter().enumerate()
            .flat_map(|(row, track)| track.clips.into_iter().map(move |clip| (row, clip)))
            .collect())
    }

    pub fn place(self, project: &Project, at: u64) -> Result<Vec<Track>, String> {
        self.check_rate(project)?;
        let mut tracks = self.0.tracks;
        let earliest = tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.start_frame).min()
            .ok_or_else(|| "Clip template contains no clips".to_string())?;
        let shift_forward = at >= earliest;
        let delta = at.abs_diff(earliest);

        let mut next_track = project.tracks.iter().map(|track| track.id).max().unwrap_or(0);
        let mut next_clip = project.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max().unwrap_or(0);
        let mut next_group = project.tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| clip.group_id).max().unwrap_or(0);
        let mut groups = BTreeMap::new();
        for track in &mut tracks {
            next_track = next_track.checked_add(1).ok_or_else(|| "No track IDs left".to_string())?;
            track.id = next_track;
            for clip in &mut track.clips {
                next_clip = next_clip.checked_add(1).ok_or_else(|| "No clip IDs left".to_string())?;
                clip.id = next_clip;
                if let Some(old_group) = clip.group_id {
                    clip.group_id = Some(*match groups.entry(old_group) {
                        Entry::Occupied(entry) => entry.into_mut(),
                        Entry::Vacant(entry) => {
                            next_group = next_group.checked_add(1).ok_or("No clip group IDs left")?;
                            entry.insert(next_group)
                        }
                    });
                }
                shift_clip(clip, shift_forward, delta)?;
            }
        }
        Ok(tracks)
    }
}



fn require_media(clip: &Clip) -> Result<(), String> {
    if clip.source.is_none() && !matches!(clip.kind, ClipKind::Text) && clip.shape.is_none()
        && clip.transition.is_none() && clip.layer_item.is_none() && clip.voice.is_none() {
        return Err(format!("Clip '{}': no media source", clip.name));
    }
    Ok(())
}

fn shift_clip(clip: &mut Clip, forward: bool, delta: u64) -> Result<(), String> {
    let shift = |frame: u64| if forward { frame.checked_add(delta) } else { frame.checked_sub(delta) };
    let shift_error = |name: &str| format!("Clip '{name}' timeline shift exceeds frame range");
    clip.start_frame = shift(clip.start_frame).ok_or_else(|| shift_error(&clip.name))?;
    clip.start_frame.checked_add(clip.duration_frames)
        .ok_or_else(|| format!("Clip '{}' end exceeds frame range", clip.name))?;
    let result = clip.animation_frames_mut().try_for_each(|frame| {
        *frame = shift(*frame).ok_or(())?;
        Ok(())
    });
    result.map_err(|()| shift_error(&clip.name))
}

pub(crate) fn validate_pack_template(path: &Path) -> Result<(), String> {
    require_extension(path)?;
    let project = Project::load(path).map_err(|error| format!("Could not load clip template: {error}"))?;
    for clip in project.tracks.iter().flat_map(|track| &track.clips) {
        if clip.scene_ref.is_some() {
            return Err(format!("Clip '{}': scene references are not supported in templates", clip.name));
        }
        if clip.plugin_effect.is_some() || clip.portrait.is_some() || clip.voice.is_some() {
            return Err("Plugin templates must be self-contained".into());
        }
        if !matches!(clip.kind, ClipKind::Text) && clip.source.is_some() {
            return Err(format!("Clip '{}': plugin templates cannot reference media files", clip.name));
        }
        if clip.transition_rule_file.is_some() || clip.voice_face.as_ref().is_some_and(|face| face.source.is_some()) {
            return Err(format!("Clip '{}': plugin templates cannot reference media files", clip.name));
        }
        if clip.all_effects().any(|effect| matches!(effect.base(),
            crate::document::ClipEffect::Standard(data) if data.entry.spec.file && !data.text.is_empty())) {
            return Err(format!("Clip '{}': plugin templates cannot reference effect files", clip.name));
        }
    }
    Template::load(path).map(|_| ())
}
 
fn require_extension(path: &Path) -> Result<(), String> {
    if path.extension().is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("svvmt")) {
        Ok(())
    } else {
        Err("Clip template files must use the .svvmt extension".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{EditCommand, History};
    use svvm_core::animation::Keyframe;

    #[test]
    fn plugin_templates_reject_external_media_and_allow_self_contained_clips() {
        use std::{fs, time::{SystemTime, UNIX_EPOCH}};
        let root = std::env::temp_dir().join(format!("svvm-pack-template-{}", SystemTime::now()
            .duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("template.svvmt");
        let mut project = Project::sample();
        project.tracks.truncate(1);
        project.tracks[0].clips.truncate(1);
        let clip = &mut project.tracks[0].clips[0];
        clip.source = None;
        clip.shape = Some(Default::default());
        project.save(&path).unwrap();
        assert!(validate_pack_template(&path).is_ok());
        project.tracks[0].clips[0].shape = None;
        project.tracks[0].clips[0].source = Some("outside.png".into());
        project.save(&path).unwrap();
        assert!(validate_pack_template(&path).unwrap_err().contains("media files"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plugin_template_extension_must_be_svvmt() {
        assert!(validate_pack_template(Path::new("template.svvms")).unwrap_err().contains(".svvmt"));
    }

    #[test]
    fn load_rebases_stale_media_after_directory_move() {
        use std::{fs, time::{SystemTime, UNIX_EPOCH}};

        let root = std::env::temp_dir().join(format!("svvm-clip-template-{}", SystemTime::now()
            .duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        let original = root.join("original");
        fs::create_dir_all(&original).unwrap();
        let (root, original) = (root.canonicalize().unwrap(), original.canonicalize().unwrap());
        let media = original.join("image.png");
        fs::write(&media, b"image").unwrap();

        let mut project = Project::sample();
        let id = project.tracks[0].clips[0].id;
        project.tracks[0].clips[0].source = Some(media.to_string_lossy().into_owned());
        let template_path = original.join("clip.svvmt");
        Template::capture(&project, &BTreeSet::from([id])).unwrap().save(&template_path).unwrap();

        let relocated = root.join("relocated");
        fs::rename(&original, &relocated).unwrap();
        let loaded = Template::load(&relocated.join("clip.svvmt")).unwrap();
        assert_eq!(loaded.0.tracks[0].clips[0].source.as_deref(),
            Some(relocated.join("image.png").to_str().unwrap()));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn effect_template_retimes_keys_without_importing_source_or_changing_targets() {
        use crate::document::ClipEffect;
        let mut project = Project::sample();
        let source = &mut project.tracks[0].clips[0];
        source.effects = vec![ClipEffect::Invert];
        let source_id = source.id;
        let capture = |p: &Project| Template::capture(p, &BTreeSet::from([source_id])).unwrap();
        let mut template = capture(&project);
        let mut other = Project::sample();
        other.frame_rate_num *= 2;
        assert!(template.effects(&other, TransitionSide::Before).is_ok());
        let clip = &mut template.0.tracks[0].clips[0];
        let mut blur = ClipEffect::Blur { sigma: 0. };
        blur.set_channel(0, [0, 10].map(|i| Keyframe {
            frame: clip.start_frame + i, value: i as f32, interpolation: Default::default(),
        }).into());
        clip.effects.push(blur);
        assert!(template.effects(&other, TransitionSide::Before).is_err());
        let stack = template.effects(&project, TransitionSide::Before).unwrap();
        let target = project.tracks.iter().flat_map(|t| &t.clips)
            .find(|c| c.id != source_id && matches!(c.kind, ClipKind::Image | ClipKind::Text)).unwrap().clone();
        let mut history = History::default();
        stack.paste(&mut project, &mut history, &BTreeSet::from([target.id]), TransitionSide::Before, true).unwrap();
        let changed = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == target.id).unwrap();
        assert_eq!(changed.source, target.source);
        assert_eq!(changed.effects.last().unwrap().channel(0)[1].frame, target.start_frame + 10);
        assert!(history.undo(&mut project).unwrap());
        let restored = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == target.id).unwrap();
        assert_eq!(restored.effects, target.effects);
    }

    #[test]
    fn load_keeps_effect_template_usable_when_clip_source_is_gone() {
        use std::{fs, time::{SystemTime, UNIX_EPOCH}};
        use crate::document::ClipEffect;

        let root = std::env::temp_dir().join(format!("svvm-effect-template-{}", SystemTime::now()
            .duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let media = root.join("image.png");
        fs::write(&media, b"image").unwrap();

        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        clip.source = Some(media.to_string_lossy().into_owned());
        let texture = root.join("texture.png");
        fs::write(&texture, b"texture").unwrap();
        let mut effect = crate::standard::ENTRIES.iter().find(|e| e.name == "TextureEffect").unwrap().create();
        effect.text = texture.to_str().unwrap().into();
        clip.effects = vec![ClipEffect::Standard(Box::new(effect))];
        let id = clip.id;
        let template_path = root.join("effects.svvmt");
        Template::capture(&project, &BTreeSet::from([id])).unwrap().save(&template_path).unwrap();
        fs::remove_file(media).unwrap();

        assert!(Template::load(&template_path).is_err());
        let loaded = Template::read(&template_path).unwrap();
        assert_eq!(loaded.0.tracks[0].clips[0].effects, project.tracks[0].clips[0].effects);
        fs::remove_file(texture).unwrap();
        assert!(Template::read(&template_path).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dialogue_template_uses_one_portrait_stack_and_rejects_ambiguous_sources() {
        use crate::document::{clip, ClipEffect};
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
        project.tracks[0].clips.push(clip(1, "字幕", 0, 10, ClipKind::Text));
        for (id, name, file) in [(2, "Mouth closed", "closed.png"), (3, "Mouth open", "open.png")] {
            let mut pose = clip(id, name, (id - 2) * 5, 5, ClipKind::Image);
            pose.source = Some(file.into());
            pose.group_id = Some(1);
            pose.effects.push(ClipEffect::Invert);
            project.tracks[1].clips.push(pose);
        }
        let template = Template::capture(&project, &BTreeSet::from([1, 2, 3])).unwrap();
        let side = TransitionSide::Before;
        let stack = template.effects(&project, side).unwrap();
        stack.paste(&mut project, &mut History::default(), &BTreeSet::from([1]), side, true).unwrap();
        assert_eq!(project.tracks[0].clips[0].effects, [ClipEffect::Invert]);
        let ambiguous = Template::capture(&project, &BTreeSet::from([1, 2, 3])).unwrap();
        assert!(ambiguous.effects(&project, side).is_err());
    }

    #[test]
    fn template_trims_leading_empty_rows_but_preserves_internal_gaps() {
        let mut project = Project::sample();
        for id in 90..95 { project.tracks.insert(0, Track::empty_layer(id)); }
        let first_id = project.tracks[5].clips[0].id;
        project.tracks.insert(6, Track::empty_layer(100));
        let last_id = project.tracks[7].clips[0].id;
        let template = Template::capture(&project, &BTreeSet::from([first_id, last_id])).unwrap();
        let rows = template.place_items(&project, 0).unwrap()
            .into_iter().map(|(row, _)| row).collect::<BTreeSet<_>>();
        assert_eq!(rows, BTreeSet::from([0, 2]));
    }

    #[test]
    fn template_preserves_timing_and_remaps_groups_across_scenes() {
        let mut project = Project::sample();
        project.tracks[0].color_argb = 0xff12_3456;
        project.tracks[0].volume = 37.5;
        project.additional_scenes.push(Project::sample());
        let mut clips = project.tracks.iter_mut().flat_map(|track| &mut track.clips);
        let first = clips.next().unwrap();
        first.start_frame = 10;
        first.group_id = Some(u64::MAX - 1);
        first.opacity_keyframes = vec![Keyframe { frame: 9, value: 75.0, interpolation: Default::default() }];
        first.position_x_keyframes = vec![Keyframe { frame: 8, value: -30.0, interpolation: Default::default() }];
        first.position_y_keyframes = vec![Keyframe { frame: 8, value: 40.0, interpolation: Default::default() }];
        first.rotation_keyframes = vec![Keyframe { frame: 7, value: 12.0, interpolation: Default::default() }];
        first.shared_keyframes = vec![12];
        let first_id = first.id;
        let second = clips.next().unwrap();
        second.start_frame = 13;
        second.group_id = Some(u64::MAX - 1);
        let selection = BTreeSet::from([first_id, second.id]);
        let track_count = project.tracks.len();
        assert!(Template::capture(&project, &selection).unwrap().place(&project, 0).is_err());

        let tracks = Template::capture(&project, &selection).unwrap().place(&project, 20).unwrap();
        assert_eq!((tracks[0].color_argb, tracks[0].volume), (0xff12_3456, 37.5));
        let mut history = History::default();
        history.execute(&mut project, EditCommand::AddTracks { tracks }).unwrap();
        let mut inserted = project.tracks[track_count..].iter().flat_map(|track| &track.clips);
        let first = inserted.next().unwrap();
        assert_eq!((first.start_frame, first.opacity_keyframes[0].frame, first.position_x_keyframes[0].frame, first.position_y_keyframes[0].frame, first.rotation_keyframes[0].frame, first.group_id), (20, 19, 18, 18, 17, Some(u64::MAX)));
        assert_eq!(first.shared_keyframes, [22]);
        assert_ne!(first.id, first_id);
        assert_eq!(inserted.next().map(|clip| (clip.start_frame, clip.group_id)), Some((23, Some(u64::MAX))));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks.len(), track_count);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.tracks[track_count..].iter().map(|track| track.clips.len()).sum::<usize>(), 2);
    }
}
