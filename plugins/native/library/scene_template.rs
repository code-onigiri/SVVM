use crate::document::{Clip, ClipKind, Project};
use std::path::Path;

pub fn capture(project: &Project, active: usize, index: usize) -> Result<Project, String> {
    let count = project.additional_scenes.len() + 1;
    if active >= count || index >= count {
        return Err(format!("Scene index {index} or active scene {active} is out of range"));
    }

    // Titles stay in tab order; only timeline data moves when switching scenes.

    let mut order = vec![index];
    let mut remap = vec![None; count];
    remap[index] = Some(0);
    let mut next = 0;
    while next < order.len() {
        let scene = project.editor_timeline(order[next], active).ok_or("Invalid scene reference")?;
        for target in scene.tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| clip.scene_ref) {
            if target >= count { return Err("Invalid scene reference".into()); }
            if remap[target].is_none() {
                remap[target] = Some(order.len());
                order.push(target);
            }
        }
        next += 1;
    }

    let mut scenes = order.iter().map(|&scene_index| {
        let source = project.editor_timeline(scene_index, active).unwrap();
        let mut scene = crate::empty_timeline(project.scene(scene_index).unwrap().title.clone(),
            [source.width, source.height], [source.frame_rate_num, source.frame_rate_den],
            source.background_argb, source.audio_sample_rate);
        scene.position_x = source.position_x;
        scene.position_y = source.position_y;
        scene.rotation = source.rotation;
        scene.scale = source.scale;
        scene.opacity = source.opacity;
        scene.grid = source.grid;
        scene.tracks.clone_from(&source.tracks);
        for clip in scene.tracks.iter_mut().flat_map(|track| &mut track.clips) {
            clip.scene_ref = clip.scene_ref.map(|target| remap[target].expect("reachable scene"));
        }
        scene
    }).collect::<Vec<_>>();
    let mut template = scenes.remove(0);
    template.additional_scenes = scenes;
    template.validate()?;
    Ok(template)
}

pub fn save(mut template: Project, path: &Path) -> Result<(), String> {
    require_extension(path)?;
    let destination = path.canonicalize().ok();
    for clip in template.tracks.iter_mut().chain(template.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
        .flat_map(|track| &mut track.clips) {
        save_clip_media(clip, destination.as_deref(), path)?;
    }
    template.save(path).map_err(|error| format!("Could not save scene template: {error}"))
}

pub fn load(path: &Path) -> Result<Project, String> {
    require_extension(path)?;
    let mut template = Project::load(path).map_err(|error| format!("Could not load scene template: {error}"))?;
    if !template.voice_characters.is_empty() || !template.pronunciation.is_empty() || template.selected_timeline_index != 0 {
        return Err("Scene template contains project-wide settings".into());
    }
    for clip in template.tracks.iter_mut().chain(template.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
        .flat_map(|track| &mut track.clips) {
        load_clip_media(clip, path, false)?;
    }

    Ok(template)
}

pub(super) fn save_clip_media(clip: &mut Clip, destination: Option<&Path>, template: &Path) -> Result<(), String> {
    let root = template.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()
        .map_err(|error| format!("{}: {error}", template.display()))?;
    map_media(clip, false, |path| {
        let media = path.canonicalize().map_err(|error| format!("{}: {error}", path.display()))?;
        if !media.is_file() { return Err(format!("{} is not a file", media.display())); }
        if destination == Some(media.as_path()) { return Err(format!("Template path would overwrite referenced media '{}'", media.display())); }
        Ok(media.strip_prefix(&root).map_or_else(|_| media.clone(), Path::to_owned))
    })
}

pub(super) fn load_clip_media(clip: &mut Clip, template: &Path, effects_only: bool) -> Result<(), String> {
    let parent = template.parent().unwrap_or(Path::new("."));
    map_media(clip, effects_only, |source| {
        let media = if source.is_absolute() && source.is_file() { source.to_path_buf() }
            else if source.is_absolute() { parent.join(source.file_name().ok_or("Invalid template path")?) }
            else { parent.join(source) };
        if !media.is_file() { return Err(format!("{} is not an existing file", media.display())); }
        media.canonicalize().map_err(|error| format!("{}: {error}", media.display()))
    })
}

fn map_media(clip: &mut Clip, effects_only: bool, map: impl Fn(&Path) -> Result<std::path::PathBuf, String>) -> Result<(), String> {

    let resolve = |value: &mut String| -> Result<(), String> {
        *value = map(Path::new(value)).map_err(|error| format!("{value}: {error}"))?
            .into_os_string().into_string().map_err(|_| "media path is not UTF-8".to_string())?;
        Ok(())
    };
    if !effects_only {
        let source = (!matches!(clip.kind, ClipKind::Text)).then_some(&mut clip.source);
        for value in source.into_iter().chain([&mut clip.transition_rule_file])
            .chain(clip.voice_face.iter_mut().map(|face| &mut face.source)).flatten() {
            resolve(value)?;
        }
    }
    for effect in clip.all_effects_mut() {
        if let crate::document::ClipEffect::Standard(data) = effect.base_mut()
            && data.entry.spec.file && !data.text.is_empty() {
            resolve(&mut data.text)?;
        }
    }
    Ok(())
}

fn require_extension(path: &Path) -> Result<(), String> {
    if path.extension().is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("svvms")) {
        Ok(())
    } else {
        Err("Scene template files must use the .svvms extension".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn capture_keeps_only_reachable_graph_and_canonicalizes_non_root_active_timeline() {
        let mut project = Project::sample();
        project.additional_scenes = vec![Project::sample(), Project::sample()];
        project.additional_scenes[0].title = "Intro".into();
        project.additional_scenes[0].width = 1280;
        project.additional_scenes[0].frame_rate_num = 24;
        project.additional_scenes[0].current_frame = 91;
        project.additional_scenes[0].tracks[0].clips[0] = Clip {
            scene_ref: Some(2), ..crate::document::clip(900, "child", 0, 10, ClipKind::Video)
        };
        crate::switch_project_scene(&mut project, 0, 1);
        project.pronunciation.insert("private".into(), "metadata".into());

        let template = capture(&project, 1, 1).unwrap();
        assert_eq!(template.title, "Intro");
        assert_eq!(template.width, 1280);
        assert_eq!(template.frame_rate_num, 24);
        assert_eq!(template.current_frame, 0);
        assert!(template.pronunciation.is_empty());
        assert_eq!(template.additional_scenes.len(), 1);
        assert_eq!(template.tracks[0].clips[0].scene_ref, Some(1));
        assert!(template.additional_scenes[0].tracks[0].clips[0].scene_ref.is_none());
        assert_eq!(template.selected_timeline_index, 0);
        template.validate().unwrap();
    }

    #[test]
    fn load_rebases_stale_absolute_media_paths_after_directory_move() {
        use std::{fs, time::{SystemTime, UNIX_EPOCH}};

        let root = std::env::temp_dir().join(format!("svvm-template-{}", SystemTime::now()
            .duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        let original = root.join("original");
        fs::create_dir_all(&original).unwrap();
        let (root, original) = (root.canonicalize().unwrap(), original.canonicalize().unwrap());
        let media = original.join("image.png");
        let effect_media = original.join("effect.png");
        fs::write(&media, b"image").unwrap();
        fs::write(&effect_media, b"effect").unwrap();

        let mut project = Project::sample();
        let first_track = project.tracks[0].id;
        let clip = &mut project.tracks[0].clips[0];
        clip.source = Some(media.to_string_lossy().into_owned());
        let mut standard = crate::standard::ENTRIES.iter().find(|entry| entry.spec.file).unwrap().create();
        standard.text = effect_media.to_string_lossy().into_owned();
        clip.effects.push(crate::document::ClipEffect::Configured {
            effect: Box::new(crate::document::ClipEffect::Standard(Box::new(standard))),
            enabled: true,
            remark: String::new(),
        });
        for track in &mut project.tracks {
            track.clips.truncate(usize::from(track.id == first_track));
        }
        let template_path = original.join("scene.svvms");
        save(project, &template_path).unwrap();

        let relocated = root.join("relocated");
        fs::rename(&original, &relocated).unwrap();
        let loaded = load(&relocated.join("scene.svvms")).unwrap();
        let loaded_clip = &loaded.tracks[0].clips[0];
        assert_eq!(loaded_clip.source.as_deref(), Some(relocated.join("image.png").to_str().unwrap()));
        let expected_effect_path = relocated.join("effect.png");
        let expected_effect = expected_effect_path.to_str().unwrap();
        let crate::document::ClipEffect::Configured { effect, .. } = &loaded_clip.effects[0] else { panic!("expected wrapped effect") };
        let crate::document::ClipEffect::Standard(effect) = effect.as_ref() else { panic!("expected standard effect") };
        assert_eq!(effect.text, expected_effect);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn capture_preserves_timeline_and_layer_settings() {
        let mut project = Project::sample();
        project.grid = crate::timeline_grid::Grid::parse("120bpm 15 3").unwrap();
        project.tracks[0].color_argb = 0xff12_3456;
        project.tracks[0].volume = 42.0;
        project.tracks[0].clips[0].start_frame = 17;
        project.tracks[0].clips[0].duration_frames = 39;
        let template = capture(&project, 0, 0).unwrap();
        assert_eq!(template.grid, project.grid);
        assert_eq!((template.tracks[0].color_argb, template.tracks[0].volume), (0xff12_3456, 42.0));
        assert_eq!((template.tracks[0].clips[0].start_frame, template.tracks[0].clips[0].duration_frames), (17, 39));
    }
}
