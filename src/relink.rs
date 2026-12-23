use crate::document::{Clip, ClipKind, EditCommand, MediaTarget, Project};
use std::{
    collections::HashMap,
    path::Path,
    process::Command,
};

/// One distinct source used by media clips across the project and its scenes.
#[derive(Clone)]
pub struct Asset {
    pub path: String,
    refs: Vec<(usize, MediaTarget, ClipKind, String)>,
}

impl Asset {
    pub(crate) fn for_active_clip(clip: &Clip) -> Option<Self> {
        Some(Self {
            path: clip.source.clone()?,
            refs: vec![(0, MediaTarget::Clip(clip.id), clip.kind, clip.name.clone())],
        })
    }

    pub(crate) fn for_transition_rule(clip: &Clip) -> Option<Self> {
        Some(Self {
            path: clip.transition_rule_file.clone()?,
            refs: vec![(0, MediaTarget::TransitionRule(clip.id), ClipKind::Image, clip.name.clone())],
        })
    }

    // Reference IDs survive renames and relinking. A shared file may have several IDs.
    fn references(&self) -> impl Iterator<Item = (usize, u64, &'static str)> + '_ {
        self.refs.iter().map(|&(scene, target, _, _)| {
            let (clip, role) = match target {
                MediaTarget::Clip(id) => (id, "source"),
                MediaTarget::VoiceFace(id) => (id, "face"),
                MediaTarget::TransitionRule(id) => (id, "transition"),
            };
            (scene, clip, role)
        })
    }

    fn id(&self) -> String {
        let (scene, clip, role) = self.references().min().expect("asset has at least one reference");
        format!("{scene}:{clip}:{role}")
    }

    pub fn count(&self) -> usize {
        self.refs.len()
    }
    pub fn slots(&self) -> impl Iterator<Item = usize> + '_ {
        self.refs.iter().map(|(slot, _, _, _)| *slot)
    }

    pub fn prepare(&self, new: &Path) -> Result<Vec<(usize, MediaTarget, String)>, String> {
        if self.refs.iter().any(|(_, target, _, _)| matches!(target, MediaTarget::VoiceFace(_) | MediaTarget::TransitionRule(_))) {
            let allow_animation = !self.refs.iter().any(|(_, target, _, _)| matches!(target, MediaTarget::TransitionRule(_)));
            let path = crate::portrait::read_image(new, allow_animation)?;
            if self.refs.iter().all(|(_, _, kind, _)| matches!(kind, ClipKind::Image)) {
                return Ok(self.refs.iter().map(|(slot, target, _, _)| (*slot, *target, path.clone())).collect());
            }
        }
        let new = new
            .canonicalize()
            .map_err(|error| format!("Could not access replacement asset '{}': {error}", new.display()))?;
        if !new.is_file() {
            return Err(format!("Replacement asset '{}' is not a file", new.display()));
        }
        let replacement = new
            .to_str()
            .ok_or_else(|| "Replacement asset path is not valid UTF-8".to_owned())?;
        let output = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_type:stream_disposition=attached_pic:format=format_name", "-of", "json"])
            .arg(&new)
            .output()
            .map_err(|error| format!("Could not start ffprobe: {error}"))?;
        if !output.status.success() {
            return Err(format!("Could not probe replacement asset: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        let probe: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("Could not read replacement asset probe: {error}"))?;
        let streams = probe["streams"].as_array().ok_or_else(|| "Could not read replacement asset streams".to_owned())?;
        let has_video = streams.iter().any(|stream| {
            stream["codec_type"] == "video" && stream["disposition"]["attached_pic"].as_u64() != Some(1)
        });
        let has_audio = streams.iter().any(|stream| stream["codec_type"] == "audio");
        let formats = probe["format"]["format_name"].as_str().unwrap_or("");
        let is_still = formats.split(',').any(|name| {
            matches!(name, "image2" | "image2pipe" | "gif" | "apng" | "ico") || name.ends_with("_pipe")
        });
        if let Some((_, _, kind, name)) = self.refs.iter().find(|(_, _, kind, _)| match kind {
            ClipKind::Image => !has_video || !is_still,
            ClipKind::Video => !has_video || is_still,
            ClipKind::Audio => !has_audio,
            ClipKind::Text => true,
        }) {
            return Err(format!("Replacement asset is incompatible with {:?} clip '{}'", kind, name));
        }
        Ok(self.refs.iter().map(|(slot, id, _, _)| (*slot, *id, replacement.to_owned())).collect())
    }
}

pub fn assets(project: &Project) -> Vec<Asset> {
    let mut indexes = HashMap::new();
    let mut assets: Vec<Asset> = Vec::new();
    for (slot, scene) in std::iter::once(&project.tracks)
        .chain(project.additional_scenes.iter().map(|scene| &scene.tracks))
        .enumerate()
    {
        for clip in scene.iter().flat_map(|track| &track.clips) {
            for (source, target, kind) in [
                (clip.source.as_ref(), MediaTarget::Clip(clip.id), clip.kind),
                (clip.voice_face.as_ref().and_then(|face| face.source.as_ref()), MediaTarget::VoiceFace(clip.id), ClipKind::Image),
                (clip.transition_rule_file.as_ref(), MediaTarget::TransitionRule(clip.id), ClipKind::Image),
            ] {
                let Some(path) = source.filter(|_| !matches!(kind, ClipKind::Text)) else { continue };
                let index = *indexes.entry(path.as_str()).or_insert_with(|| {
                    assets.push(Asset { path: path.clone(), refs: Vec::new() });
                    assets.len() - 1
                });
                assets[index].refs.push((slot, target, kind, clip.name.clone()));
            }
        }
    }
    assets
}

pub(crate) fn usage(project: &Project) -> Vec<serde_json::Value> {
    assets(project).into_iter().map(|asset| {
        let references: Vec<_> = asset.references().map(|(scene, clip, role)| {
            serde_json::json!({"scene":scene, "clip":clip, "role":role})
        }).collect();
        serde_json::json!({"id":asset.id(), "path":asset.path, "references":references})
    }).collect()
}

pub(crate) fn replace_id(project: &mut Project, id: &str, new: &Path) -> Result<usize, String> {
    let asset = assets(project).into_iter().find(|asset| asset.id() == id)
        .ok_or_else(|| format!("No asset with ID {id}"))?;
    let changes = asset.prepare(new)?;
    project.execute(EditCommand::ReplaceMediaSources { changes })?;
    Ok(asset.count())
}

/// Rebind every non-text clip whose stored source exactly matches `old`.
pub fn replace(project: &mut Project, old: &Path, new: &Path) -> Result<usize, String> {
    let old = old
        .to_str()
        .ok_or_else(|| "Original source path is not valid UTF-8".to_owned())?;
    let asset = assets(project)
        .into_iter()
        .find(|asset| asset.path == old)
        .ok_or_else(|| format!("No media clips reference source '{old}'"))?;
    let count = asset.count();
    let changes = asset.prepare(new)?;
    project.execute(EditCommand::ReplaceMediaSources { changes })?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, Track, TrackKind};

    fn clip(id: u64, source: &str) -> Clip {
        Clip { portrait: None, source: Some(source.into()),
        ..crate::document::clip(id, id.to_string(), 0, 1, ClipKind::Video) }
    }

    fn project() -> Project {
        let track = |id, source| Track {
            audio: Default::default(),
            id, name: String::new(), kind: TrackKind::Video, visible: true, muted: false,
            color_argb: crate::document::DEFAULT_TRACK_COLOR, volume: 100.0,
            clips: vec![clip(id, source)],
        };
        Project {
            schema_version: 1, title: String::new(), width: 1, height: 1, camera: None,
            frame_rate_num: 30, frame_rate_den: 1, scale: 100.0, position_x: 0.0, position_y: 0.0,
            audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
            rotation: 0.0,
            opacity: 100.0, background_argb: 0xff000000, pronunciation: Default::default(),
            voice_characters: Default::default(), tracks: vec![track(1, "same")],
            current_frame: 0, grid: None,
            selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
            collapsed_groups: Vec::new(),
            additional_scenes: vec![Project {
                schema_version: 1, title: String::new(), width: 1, height: 1, camera: None,
                frame_rate_num: 30, frame_rate_den: 1, scale: 100.0, position_x: 0.0, position_y: 0.0,
                audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
                rotation: 0.0,
                opacity: 100.0, background_argb: 0xff000000, pronunciation: Default::default(),
                voice_characters: Default::default(), tracks: vec![track(2, "same"), track(3, "other")],
                current_frame: 0, grid: None,
                selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
                collapsed_groups: Vec::new(),
                additional_scenes: vec![],
            }],
        }
    }

    #[test]
    fn counts_exact_source_references_across_scenes() {
        let assets = assets(&project());
        assert_eq!(assets.len(), 2);
        assert_eq!(assets[0].path, "same");
        assert_eq!(assets[0].count(), 2);
        assert_eq!(assets[1].path, "other");
        assert_eq!(assets[1].count(), 1);
        assert_eq!(assets[0].slots().collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn reference_identity_survives_renaming_and_groups_scene_uses() {
        let mut project = project();
        let before = usage(&project);
        assert_eq!(before[0]["references"][1]["clip"], 2);
        project.tracks[0].clips[0].source = Some("renamed".into());
        project.additional_scenes[0].tracks[0].clips[0].source = Some("renamed".into());
        let after = usage(&project);
        assert_eq!(before[0]["id"], after[0]["id"]);
        assert_ne!(after[0]["id"], after[1]["id"]);
        assert!(replace_id(&mut project, "missing", Path::new("no-file")).is_err());
    }

    #[test]
    fn missing_transition_rule_is_listed_and_can_be_relinked() {
        use std::{fs, time::{SystemTime, UNIX_EPOCH}};
        let mut project = project();
        project.tracks[0].clips[0].transition = Some(crate::document::InterpolationMode::Linear);
        project.tracks[0].clips[0].transition_style = crate::document::TransitionStyle::RuleImage {
            angle: 0.0, tolerance: 3.0, keep_aspect: true, fixed_scale: false, reversed: false,
        };
        project.tracks[0].clips[0].transition_rule_file = Some("missing-rule.png".into());
        let asset = assets(&project).into_iter().find(|asset| asset.path == "missing-rule.png").unwrap();
        assert!(!Path::new(&asset.path).is_file());

        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("svvm-rule-relink-{id}"));
        fs::create_dir_all(&directory).unwrap();
        let image = directory.join("replacement.png");
        fs::write(&image, [
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d,
            b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f,
            0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0b, b'I', b'D', b'A', b'T', 8, 0xd7,
            0x63, 0x60, 0, 2, 0, 0, 5, 0, 1, 0xa5, 0xf6, 0x45, 0x40, 0x00, 0x00,
            0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
        ]).unwrap();
        let changes = asset.prepare(&image).unwrap();
        assert_eq!(changes[0].1, MediaTarget::TransitionRule(project.tracks[0].clips[0].id));
        project.execute(EditCommand::ReplaceMediaSources { changes }).unwrap();
        assert_eq!(
            project.tracks[0].clips[0].transition_rule_file.as_deref(),
            Some(fs::canonicalize(&image).unwrap().to_str().unwrap()),
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
