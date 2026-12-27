use super::*;
use crate::document::{ClipPlayback, Track};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) fn register(list: &mut Vec<Value>) {
    add(
        list,
        "svvm_set_clip_playback",
        "Set playback rate, pitch preservation, and looping.",
        &[
            "project",
            "output",
            "scene?",
            "clip_id",
            "value",
            "preserve_pitch",
            "looping",
        ],
    );
    add(
        list,
        "svvm_set_source_offset",
        "Set a media clip's source offset in frames.",
        &["project", "output", "scene?", "clip_id", "frame"],
    );
    add(list, "svvm_add_chapter", "Insert a hidden point label at a scene frame. Use svvm_export_timestamps to generate a video description.",
        &["project", "output", "scene?", "frame", "name"]);
    add(
        list,
        "svvm_add_track",
        "Add a mixed track.",
        &["project", "output", "scene?", "name"],
    );
    add(
        list,
        "svvm_set_track",
        "Rename or change track color and volume.",
        &["project", "output", "scene?", "track_id", "name", "color", "volume"],
    );
    add(list, "svvm_set_mixer",
        "Update track EQ, compressor, volume (%) or ducking. duck_voices=true follows all voices on other non-ducked tracks of this scene, false clears ducking. Alternatively pass duck_from as a source track ID. Omitted settings stay unchanged.",
        &["project", "output", "scene?", "track_id", "volume?", "bass_db?", "mid_db?", "treble_db?",
            "compressor_ratio?", "compressor_threshold_db?", "duck_amount_db?", "duck_voices?", "duck_from?"]);
    add(
        list,
        "svvm_set_track_flags",
        "Set track visibility and mute state.",
        &["project", "output", "scene?", "track_id", "visible", "muted"],
    );
    add(
        list,
        "svvm_remove_track",
        "Remove a track and its clips.",
        &["project", "output", "scene?", "track_id"],
    );
    add(
        list,
        "svvm_delete_clip",
        "Delete a clip.",
        &["project", "output", "scene?", "track_id", "clip_id"],
    );
    add(
        list,
        "svvm_trim_clip",
        "Set a clip's end by duration in frames.",
        &["project", "output", "scene?", "track_id", "clip_id", "duration"],
    );
    add(
        list,
        "svvm_trim_clip_start",
        "Trim a clip's start to an absolute frame.",
        &["project", "output", "scene?", "track_id", "clip_id", "frame"],
    );
    add(
        list,
        "svvm_duplicate_clip",
        "Duplicate a clip on the nearest free layer at the same time.",
        &["project", "output", "scene?", "track_id", "clip_id"],
    );
    add(
        list,
        "svvm_group_clips",
        "Group two or more clips by ID.",
        &["project", "output", "scene?", "ids"],
    );
    add(
        list,
        "svvm_ungroup_clips",
        "Ungroup clips by ID.",
        &["project", "output", "scene?", "ids"],
    );
    add(
        list,
        "svvm_move_clip_track",
        "Move a clip to another track.",
        &["project", "output", "scene?", "clip_id", "track_id"],
    );
    add(
        list,
        "svvm_set_clip_remark",
        "Set a clip remark.",
        &["project", "output", "scene?", "clip_id", "remark"],
    );
    add(
        list,
        "svvm_set_video",
        "Change scene dimensions, fps/fps_den and background (#RRGGBB or #AARRGGBB). Retimes existing clips.",
        &[
            "project",
            "output",
            "scene?",
            "width",
            "height",
            "fps",
            "fps_den?",
            "background",
        ],
    );
    add(
        list,
        "svvm_add_scene",
        "Add a blank scene after the given scene.",
        &["project", "output", "scene?", "title?"],
    );
    add(
        list,
        "svvm_rename_scene",
        "Rename a scene.",
        &["project", "output", "scene?", "title"],
    );
    add(
        list,
        "svvm_delete_scene",
        "Delete a scene.",
        &["project", "output", "scene?"],
    );
    add(list, "svvm_add_scene_clip",
        "Add a clip that references another scene.",
        &[
            "project",
            "output",
            "scene?",
            "track_id",
            "frame",
            "duration",
            "source_scene",
        ],
    );
    add(list, "svvm_list_2d_graph_presets", "List built-in 2D geometry graph preset names.", &[]);
    add(list, "svvm_get_2d_graph_catalog", "Read the 2D geometry graph node catalog and supported graph schema.", &[]);
    add(list, "svvm_add_2d_graph", "Create a 2D geometry graph clip from a validated custom graph.", &[
        "project", "output", "scene?", "track_id", "frame", "duration", "graph",
    ]);
    add(list, "svvm_add_2d_graph_preset", "Create a 2D geometry graph clip from a built-in preset: star, orbit, grid, spectrum, or path.", &[
        "project", "output", "scene?", "track_id", "frame", "duration", "preset",
    ]);
    add(list, "svvm_get_2d_graph", "Read the validated graph from a 2D geometry clip.", &[
        "project", "scene?", "clip_id",
    ]);
    add(list, "svvm_set_2d_graph", "Replace the validated graph on a 2D geometry clip.", &[
        "project", "output", "scene?", "clip_id", "graph",
    ]);
}

pub(super) fn call(name: &str, _root: &Path, args: &Value, project: &mut Project) -> Result<Value, String> {
    let index = args["scene"].as_u64().unwrap_or(0) as usize;
    if index > project.additional_scenes.len() {
        return Err("Scene not found".into());
    }
    if name == "svvm_list_2d_graph_presets" {
        return Ok(json!(["star", "orbit", "grid", "spectrum", "path"]));
    }
    if name == "svvm_get_2d_graph_catalog" {
        return Ok(crate::preview_position::node_design::catalog().clone());
    }
    if name == "svvm_get_2d_graph" {
        let clip_id = number(args, "clip_id");
        let clip = scene_mut(project, args)?.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.id == clip_id).ok_or("Clip not found")?;
        return crate::preview_position::node_design::get(clip).map(|graph| json!({"clip_id":clip_id,"graph":graph}));
    }
    if name == "svvm_set_2d_graph" {
        let clip_id = number(args, "clip_id");
        let graph = args["graph"].clone();
        let scene = scene_mut(project, args)?;
        let (track_id, mut clip) = scene.tracks.iter().find_map(|track| {
            track.clips.iter().find(|clip| clip.id == clip_id).map(|clip| (track.id, clip.clone()))
        }).ok_or("Clip not found")?;
        crate::preview_position::node_design::set(&mut clip, graph)?;
        scene.execute(EditCommand::ReplaceClips {
            remove: vec![(track_id, clip_id)],
            insert: vec![(track_id, clip)],
            moves: Default::default(),
        })?;
        return Ok(json!({"clip_id":clip_id,"updated":true}));
    }
    let command = match name {
        "svvm_add_2d_graph" | "svvm_add_2d_graph_preset" => {
            let graph = if name == "svvm_add_2d_graph" {
                args["graph"].clone()
            } else {
                crate::preview_position::node_design::preset(text(args, "preset"))?
            };
            let scene = scene_mut(project, args)?;
            let track_id = number(args, "track_id");
            if !scene.tracks.iter().any(|track| track.id == track_id) {
                return Err("Track not found".into());
            }
            let clip = crate::preview_position::node_design::create(
                next_clip_id(scene)?,
                number(args, "frame"),
                number(args, "duration"),
                graph,
            )?;
            EditCommand::AddClip { track_id, clip }
        }
        "svvm_set_clip_playback" => {
            let playback = ClipPlayback {
                percent: args["value"].as_f64().ok_or("Invalid playback rate")? as f32,
                preserve_pitch: args["preserve_pitch"].as_bool().unwrap(),
                looped: args["looping"].as_bool().unwrap(),
            };
            if !playback.validate() {
                return Err("Invalid playback rate".into());
            }
            EditCommand::SetClipPlayback { clip_id: number(args, "clip_id"), playback }
        }
        "svvm_set_source_offset" => {
            EditCommand::SetClipSourceStart {
                clip_id: number(args, "clip_id"),
                source_start_frame: number(args, "frame"),
            }
        }
        "svvm_add_chapter" => {
            crate::labels::add_chapter(scene_mut(project, args)?, number(args, "frame"), text(args, "name"))?;
            return Ok(json!({"frame":args["frame"]}));
        }
        "svvm_add_track" => {
            let mut track = Track::empty_layer(next_track_id(scene_mut(project, args)?)?);
            track.name = text(args, "name").into();
            EditCommand::AddTracks { tracks: vec![track] }
        }
        "svvm_set_track" => EditCommand::SetTrackSettings {
            track_id: super::number(args, "track_id"),
            name: super::text(args, "name").into(),
            color_argb: color(args, "color")?,
            volume: args["volume"].as_f64().ok_or("Invalid volume")?,
        },
        "svvm_set_mixer" => {
            let track_id = number(args, "track_id");
            let scene = scene_mut(project, args)?;
            let track = scene.tracks.iter().find(|t| t.id == track_id).ok_or("Track not found")?;
            let mut audio = track.audio;
            for (key, field) in [
                ("bass_db", &mut audio.bass_db), ("mid_db", &mut audio.mid_db),
                ("treble_db", &mut audio.treble_db), ("compressor_ratio", &mut audio.compressor_ratio),
                ("compressor_threshold_db", &mut audio.compressor_threshold_db), ("duck_amount_db", &mut audio.duck_amount_db),
            ] {
                if let Some(value) = args[key].as_f64() { *field = value as f32; }
            }
            if let Some(source) = args["duck_from"].as_u64() {
                if args.get("duck_voices").is_some() || source == track_id || !scene.tracks.iter().any(|t| t.id == source) {
                    return Err("Specify either another track for duck_from or duck_voices".into());
                }
                audio.duck_from = Some(source);
                audio.duck_voices = false;
            } else if let Some(enabled) = args["duck_voices"].as_bool() {
                audio.duck_from = None;
                audio.duck_voices = enabled;
            }
            EditCommand::SetTrackMixer { track_id, audio, volume: args["volume"].as_f64().unwrap_or(track.volume) }
        }
        "svvm_set_track_flags" => EditCommand::SetTrackFlags {
            track_id: super::number(args, "track_id"),
            visible: args["visible"].as_bool().unwrap(),
            muted: args["muted"].as_bool().unwrap(),
        },
        "svvm_remove_track" => EditCommand::RemoveTracks {
            track_ids: BTreeSet::from([super::number(args, "track_id")]),
        },
        "svvm_delete_clip" => EditCommand::RemoveClip {
            track_id: super::number(args, "track_id"),
            clip_id: super::number(args, "clip_id"),
        },
        "svvm_trim_clip" => EditCommand::TrimClip {
            track_id: super::number(args, "track_id"),
            clip_id: super::number(args, "clip_id"),
            duration_frames: super::number(args, "duration"),
        },
        "svvm_trim_clip_start" => EditCommand::TrimClipStart {
            track_id: super::number(args, "track_id"),
            clip_id: super::number(args, "clip_id"),
            start_frame: super::number(args, "frame"),
        },
        "svvm_duplicate_clip" => {
            let track_id = super::number(args, "track_id");
            let clip_id = super::number(args, "clip_id");
            let scene = super::scene_mut(project, args)?;
            if !scene
                .tracks
                .iter()
                .any(|t| t.id == track_id && t.clips.iter().any(|c| c.id == clip_id))
            {
                return Err("Clip not found".into());
            }
            let ids = crate::item_duplicate::edit(
                scene,
                &mut Default::default(),
                &BTreeSet::from([clip_id]),
                Some(clip_id),
            )?;
            return Ok(json!({"clip_id":ids[0]}));
        }
        "svvm_group_clips" | "svvm_ungroup_clips" => {
            let ids = args["ids"]
                .as_array()
                .ok_or("Expected clip ID array")?
                .iter()
                .map(|v| v.as_u64().ok_or("Invalid clip ID"))
                .collect::<Result<Vec<_>, _>>()?;
            if name == "svvm_group_clips" && ids.len() < 2 {
                return Err("Select at least two clips".into());
            }
            let group = if name == "svvm_group_clips" {
                Some(
                    super::scene_mut(project, args)?
                        .tracks
                        .iter()
                        .flat_map(|t| &t.clips)
                        .filter_map(|c| c.group_id)
                        .max()
                        .unwrap_or(0)
                        .checked_add(1)
                        .ok_or("No group IDs available")?,
                )
            } else {
                None
            };
            EditCommand::SetClipGroups {
                groups: ids.into_iter().map(|id| (id, group)).collect(),
            }
        }
        "svvm_move_clip_track" => EditCommand::MoveClipToTrack {
            clip_id: super::number(args, "clip_id"),
            track_id: super::number(args, "track_id"),
        },
        "svvm_set_clip_remark" => EditCommand::SetClipRemark {
            clip_id: super::number(args, "clip_id"),
            remark: super::text(args, "remark").into(),
        },
        "svvm_set_video" => {
            let scene = scene_mut(project, args)?;
            let (size, rate, background) = projects::video(args)?;
            if let Some(edit) = scene.timeline_video_edit(size, rate, background, scene.audio_sample_rate)? {
                scene.execute(edit)?;
            }
            return Ok(json!({"scene":index}));
        }
        "svvm_rename_scene" => {
            project.execute(EditCommand::RenameScene {
                index,
                title: super::text(args, "title").into(),
            })?;
            return Ok(serde_json::json!({"scene":index}));
        }
        "svvm_add_scene" => {
            project.selected_timeline_index = index;
            crate::restore_active_scene(project);
            let template = crate::empty_timeline(
                args["title"].as_str().unwrap_or("Scene").into(),
                [project.width, project.height],
                [project.frame_rate_num, project.frame_rate_den],
                project.background_argb,
                project.audio_sample_rate,
            );
            project.execute(EditCommand::InsertSceneTemplate {
                index: index + 1,
                scenes: vec![template],
            })?;
            crate::switch_project_scene(project, index + 1, 0);
            return Ok(json!({"scene":index+1}));
        }
        "svvm_delete_scene" => {
            let select = index.saturating_sub(1);
            crate::restore_active_scene(project);
            project.execute(EditCommand::DeleteScene { index, select })?;
            crate::switch_project_scene(project, select, 0);
            return Ok(json!({"scene":select}));
        }
        "svvm_add_scene_clip" => {
            let track_id = super::number(args, "track_id");
            let target = super::number(args, "source_scene") as usize;
            let title = project.scene(target).ok_or("Source scene not found")?.title.clone();
            let scene = scene_mut(project, args)?;
            let mut clip = document::clip(
                next_clip_id(scene)?,
                title,
                number(args, "frame"),
                number(args, "duration"),
                ClipKind::Video,
            );
            clip.scene_ref = Some(target);
            EditCommand::AddClip { track_id, clip }
        }
        _ => return Err("Unknown timeline tool".into()),
    };
    let result = match &command {
        EditCommand::SetClipPlayback { clip_id, .. } | EditCommand::SetClipSourceStart { clip_id, .. } => json!({"clip_id":clip_id,"updated":true}),
        EditCommand::AddTracks { tracks } => json!({"track_id":tracks[0].id}),
        EditCommand::AddClip { clip, .. } => json!({"clip_id":clip.id}),
        _ => json!({}),
    };
    scene_mut(project, args)?.execute(command)?;
    Ok(result)
}

fn color(args: &Value, key: &str) -> Result<u32, String> {
    ymmp::parse_argb_hex(text(args, key)).ok_or_else(|| format!("Expected #RRGGBB or #AARRGGBB for {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_track_id_handles_empty_tracks_and_overflow() {
        let mut project = crate::empty_timeline(
            "test".into(),
            [1920, 1080],
            [30, 1],
            0xff000000,
            crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
        );
        assert_eq!(next_track_id(&project).unwrap(), 2);
        project.tracks[0].id = u64::MAX;
        assert!(next_track_id(&project).is_err());
    }
}
