use super::*;
use super::{storage::SAVE_SEQUENCE, validation::validate_effects};
use std::{fs, sync::atomic::Ordering};

#[test]
fn preview_lock_is_undoable_and_does_not_lock_timeline_movement() {
    let mut project = Project::sample();
    let a = project.tracks[0].clips[0].id;
    let b = project.tracks[1].clips[0].id;
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipPreviewLocks { locks: vec![(a, true), (b, true)] }).unwrap();
    assert!(project.tracks[0].clips[0].preview_locked && project.tracks[1].clips[0].preview_locked);
    assert!(project.execute(EditCommand::SetClipPosition { clip_id: a, frame: 0,
        axes: [Some(PositionValue::Static(20.)), None] }).is_err());
    assert_eq!(project.tracks[0].clips[0].position_x, 0.);
    let move_clip = EditCommand::MoveClips { moves: vec![(a, 1)] };
    history.execute(&mut project, move_clip).unwrap();
    assert_eq!(project.tracks[0].clips[0].start_frame, 1);
    history.undo(&mut project).unwrap();
    history.undo(&mut project).unwrap();
    assert!(!project.tracks[0].clips[0].preview_locked && !project.tracks[1].clips[0].preview_locked);
}

#[test]
fn clip_waveform_edit_is_undoable_without_changing_audio() {
    let mut project = Project::sample();
    let audio = &mut project.tracks[5].clips[0];
    audio.source = Some("tone.wav".into());
    let (id, sound) = (audio.id, audio.sound);
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipWaveform { clip_id: id, enabled: true }).unwrap();
    assert!(project.tracks[5].clips[0].waveform_enabled);
    assert_eq!(project.tracks[5].clips[0].sound, sound);
    assert!(history.undo(&mut project).unwrap());
    assert!(!project.tracks[5].clips[0].waveform_enabled);
    assert!(history.redo(&mut project).unwrap());
    assert!(project.tracks[5].clips[0].waveform_enabled);
}

#[test]
fn invalid_video_edits_never_replace_tracks_or_change_history() {
    let mut project = Project::sample();
    let before = serde_json::to_value(&project).unwrap();
    let mut history = History::default();
    for (size, rate, audio_sample_rate) in [
        ([0, 360], [30, 1], 48000), ([640, 0], [30, 1], 48000),
        ([640, 360], [0, 1], 48000), ([640, 360], [30, 0], 48000),
        ([640, 360], [30, 1], 7999), ([640, 360], [30, 1], 192001),
    ] {
        assert!(project.timeline_video_edit(size, rate, 0, audio_sample_rate).is_err());
        assert!(history.execute(&mut project, EditCommand::SetTimelineVideo {
            size, rate, background: 0, audio_sample_rate, retimed_tracks: Some(vec![]),
        }).is_err());
        assert!(!history.can_undo());
        assert_eq!(serde_json::to_value(&project).unwrap(), before);
    }
}

#[test]
fn timeline_video_edit_retimes_only_active_timeline_and_undo_restores_exact_frames() {
    let mut project = Project::sample();
    project.frame_rate_num = 60;
    project.frame_rate_den = 1;
    let mut child = Project::sample();
    child.frame_rate_num = 24;
    project.additional_scenes.push(child);
    let clip = &mut project.tracks[1].clips[0];
    clip.start_frame = 121;
    clip.duration_frames = 179;
    clip.source_start_frame = 31;
    clip.scale_keyframes = [(128, 20.0), (129, 80.0)].map(|(frame, value)| Keyframe {
        frame, value, interpolation: InterpolationMode::Step,
    }).into();
    clip.shared_keyframes = vec![128, 129, 137];
    clip.effects.push(ClipEffect::AnimatedOpacity { keys: clip.scale_keyframes.clone(), absolute: false });
    let original = serde_json::to_value(&project).unwrap();
    let mut history = History::default();
    let edit = project.timeline_video_edit([640, 360], [30, 1], 0xff20_4060, 44_100).unwrap().unwrap();
    history.execute(&mut project, edit).unwrap();
    project.validate().unwrap();
    let clip = &project.tracks[1].clips[0];
    assert_eq!((clip.start_frame, clip.duration_frames, clip.source_start_frame), (60, 90, 15));
    assert_eq!(clip.scale_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(), [(64, 20.0), (65, 80.0)]);
    assert_eq!(clip.shared_keyframes, [64, 68]);
    assert_eq!(clip.effects[0].keys(), clip.scale_keyframes);
    assert_eq!([project.width, project.height, project.frame_rate_num, project.background_argb], [640, 360, 30, 0xff20_4060]);
    assert_eq!(project.audio_sample_rate, 44_100);
    let changed = serde_json::to_value(&project).unwrap();
    assert_eq!(changed["additional_scenes"], original["additional_scenes"]);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(serde_json::to_value(&project).unwrap(), original);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(serde_json::to_value(&project).unwrap(), changed);
}
#[test]
fn playback_split_uses_rate_and_rejects_fractional_source_offsets_atomically() {
    let mut project = Project::sample();
    project.tracks[5].clips[0].source = Some("audio.wav".into());
    project.tracks[5].clips[0].playback = ClipPlayback { percent: -150.0, preserve_pitch: false, looped: false };
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SplitClip {
        track_id: 5, clip_id: 600, frame: 100, right_id: 601,
    }).unwrap();
    assert_eq!(project.tracks[5].clips[0].duration_frames, 100);
    assert_eq!(project.tracks[5].clips[1].start_frame, 100);
    assert_eq!(project.tracks[5].clips[1].source_start_frame, 150);
    let mut project = Project::sample();

    project.tracks[5].clips[0].source = Some("audio.wav".into());
    project.tracks[5].clips[0].playback = ClipPlayback { percent: 150.0, preserve_pitch: false, looped: false };
    let before = project.tracks[5].clips[0].clone();
    assert!(project.execute(EditCommand::SplitClip {
        track_id: 5, clip_id: 600, frame: 1, right_id: 601,
    }).is_err());
    assert_eq!(serde_json::to_value(&project.tracks[5].clips).unwrap(), serde_json::json!([before]));
}

#[test]
fn source_start_edit_is_undoable_without_changing_clip_timing_or_rate() {
    let mut project = Project::sample();
    let video = &mut project.tracks[1].clips[0];
    video.source = Some("video.mp4".into());
    video.start_frame = 37;
    video.duration_frames = 120;
    video.source_start_frame = 18;
    video.playback = ClipPlayback { percent: 150.0, preserve_pitch: false, looped: true };
    video.scale_keyframes = vec![Keyframe {
        frame: 42, value: 80.0, interpolation: InterpolationMode::Smoothstep,
    }];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipSourceStart {
        clip_id: 200, source_start_frame: 900,
    }).unwrap();
    let video = &project.tracks[1].clips[0];
    assert_eq!((video.source_start_frame, video.start_frame, video.duration_frames), (900, 37, 120));
    assert_eq!(video.playback.percent, 150.0);
    assert_eq!(video.scale_keyframes[0].frame, 42);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].source_start_frame, 18);

    let mut image = project.tracks[0].clips[0].clone();
    image.source = Some("image.png".into());
    image.source_start_frame = 0;
    project.tracks[0].clips[0] = image;
    let before = project.tracks[0].clips[0].clone();
    assert!(history.execute(&mut project, EditCommand::SetClipSourceStart {
        clip_id: 100, source_start_frame: 12,
    }).is_err());
    assert_eq!(project.tracks[0].clips[0].source_start_frame, before.source_start_frame);
    assert!(history.can_redo());

    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].source_start_frame, 900);

    let scene_ref = &mut project.tracks[1].clips[0];
    scene_ref.source = None;
    scene_ref.scene_ref = Some(0);
    assert!(project.tracks[1].clips[0].supports_source_start());
    history.execute(&mut project, EditCommand::SetClipSourceStart {
        clip_id: 200, source_start_frame: 1_000,
    }).unwrap();
    assert_eq!(project.tracks[1].clips[0].source_start_frame, 1_000);
}

#[test]
fn playback_rate_is_absolute_and_reverse_percentages_validate() {
    for (percent, valid, rate) in [
        (-100_000.0, true, 1000.0), (-0.1, true, 0.001), (-0.09, false, 0.0),
        (0.0, true, 0.0), (0.09, false, 0.0), (100_000.0, true, 1000.0),
        (100_001.0, false, 0.0), (f32::INFINITY, false, 0.0),
    ] {
        let playback = ClipPlayback { percent, ..Default::default() };
        assert_eq!(playback.validate(), valid);
        if valid { assert!((playback.rate() - rate).abs() < 1e-9); }
    }
}

#[test]
fn changing_playback_direction_keeps_explicit_timing_and_source_offset() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[1].clips[0];
    clip.source = Some("video.mp4".into());
    clip.start_frame = 37;
    clip.duration_frames = 120;
    clip.source_start_frame = 18;
    let clip_id = clip.id;
    let playback = ClipPlayback { percent: -125.0, ..clip.playback };
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipPlayback { clip_id, playback }).unwrap();
    let clip = &project.tracks[1].clips[0];
    assert_eq!((clip.start_frame, clip.duration_frames, clip.source_start_frame), (37, 120, 18));
    assert_eq!(clip.playback.percent, -125.0);

    let mut child = project.clone();
    child.additional_scenes.clear();
    project.additional_scenes.push(child);
    let scene = &mut project.tracks[1].clips[0];
    scene.source = None;
    scene.scene_ref = Some(1);
    scene.playback = ClipPlayback::default();
    let reverse = ClipPlayback { percent: -125.0, ..scene.playback };
    history.execute(&mut project, EditCommand::SetClipPlayback { clip_id, playback: reverse }).unwrap();
    assert_eq!(project.tracks[1].clips[0].playback.percent, -125.0);
    project.validate().unwrap();
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[1].clips[0].playback, ClipPlayback::default());
    assert!(history.redo(&mut project).unwrap());
    project.validate().unwrap();
}

#[test]
fn playback_loop_defaults_and_serializes_only_when_enabled() {
    let default = ClipPlayback::default();
    let json = serde_json::to_value(default).unwrap();
    assert_eq!(json, serde_json::json!({"percent": 100.0, "preserve_pitch": false}));
    assert_eq!(serde_json::from_value::<ClipPlayback>(json).unwrap(), default);

    let looped = ClipPlayback { looped: true, ..default };
    assert_eq!(serde_json::to_value(looped).unwrap()["looped"], true);
}

#[test]
fn clip_echo_defaults_validate_calculate_tail_and_round_trip_history() {
    let default = ClipEcho::default();
    assert_eq!((default.enabled, default.interval, default.attenuation), (false, 0.1, 40.0));
    assert!(default.validate());
    assert_eq!((default.repeats(), default.tail()), (0, 0.0));
    assert_eq!(ClipEcho { enabled: true, interval: 0.0, ..default }.repeats(), 0);
    assert_eq!(ClipEcho { enabled: true, attenuation: 0.0, ..default }.repeats(), 0);
    let echo = ClipEcho { enabled: true, interval: 0.25, attenuation: 50.0 };
    assert_eq!(echo.repeats(), 7);
    assert_eq!(echo.tail(), 1.75);
    assert_eq!(ClipEcho { attenuation: 90.0, ..echo }.repeats(), 44);
    for invalid in [
        ClipEcho { interval: -0.1, ..default },
        ClipEcho { interval: f32::INFINITY, ..default },
        ClipEcho { attenuation: -0.1, ..default },
        ClipEcho { attenuation: f32::NAN, ..default },
        ClipEcho { attenuation: 90.1, ..default },
        ClipEcho { interval: 2.01, ..default },
    ] {
        assert!(!invalid.validate());
    }

    let mut project = Project::sample();
    let mut serialized = serde_json::to_value(&project).unwrap();
    assert!(!serialized["tracks"][5]["clips"][0].as_object().unwrap().contains_key("echo"));
    serialized["tracks"][5]["clips"][0].as_object_mut().unwrap().remove("echo");
    project = serde_json::from_value(serialized).unwrap();
    assert_eq!(project.tracks[5].clips[0].echo, default);

    let mut history = History::default();
    let clip_id = project.tracks[5].clips[0].id;
    history.execute(&mut project, EditCommand::SetClipEcho { clip_id, echo }).unwrap();
    assert_eq!(project.tracks[5].clips[0].echo, echo);
    assert_eq!(serde_json::to_value(&project).unwrap()["tracks"][5]["clips"][0]["echo"],
        serde_json::json!({"enabled": true, "interval": 0.25, "attenuation": 50.0}));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[5].clips[0].echo, default);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(project.tracks[5].clips[0].echo, echo);
    let before = project.tracks[5].clips[0].echo;
    assert!(history.execute(&mut project, EditCommand::SetClipEcho {
        clip_id,
        echo: ClipEcho { attenuation: f32::NAN, ..echo },
    }).is_err());
    assert_eq!(project.tracks[5].clips[0].echo, before);
}
#[test]
fn native_validation_accepts_forward_frozen_and_reverse_scene_playback() {
    let mut project = Project::sample();
    let mut child = project.clone();
    child.additional_scenes.clear();
    child.voice_characters.clear();
    child.pronunciation.clear();
    project.additional_scenes.push(child);
    let clip = &mut project.tracks[1].clips[0];
    clip.source = None;
    clip.scene_ref = Some(1);
    clip.playback = ClipPlayback { percent: 125., preserve_pitch: true, looped: true };
    let clip_id = clip.id;
    assert!(project.validate().is_ok());

    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipPlayback {
        clip_id,
        playback: ClipPlayback { percent: 75., preserve_pitch: true, looped: false },
    }).unwrap();
    assert_eq!(project.tracks[1].clips[0].playback.percent, 75.);
    history.undo(&mut project).unwrap();

    history.execute(&mut project, EditCommand::SetClipPlayback {
        clip_id, playback: ClipPlayback { percent: 0., ..Default::default() },
    }).unwrap();
    project.validate().unwrap();
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].playback.percent, 125.);
    let playback = ClipPlayback { percent: -125., ..Default::default() };
    project.execute(EditCommand::SetClipPlayback { clip_id, playback }).unwrap();
    project.validate().unwrap();
    assert_eq!(project.tracks[1].clips[0].playback, playback);
    let mut direct = Project::sample();
    direct.tracks[1].clips[0].source = Some("video.mp4".into());
    let id = direct.tracks[1].clips[0].id;
    assert!(direct.execute(EditCommand::SetClipPlayback {
        clip_id: id, playback: ClipPlayback { percent: 100., preserve_pitch: true, looped: false },
    }).is_ok());
}

#[test]
fn legacy_outline_keeps_thickness_keys_when_adding_position_channels() {
    let mut project = Project::sample();
    let keys = [0, 30].map(|frame| Keyframe {
        frame, value: 2. + frame as f32, interpolation: InterpolationMode::Linear,
    }).to_vec();
    project.tracks[0].clips[0].effects.push(ClipEffect::Animated {
        effect: Box::new(ClipEffect::Outline {
            color_argb: u32::MAX, thickness: 2., opacity: 100., x: 0., y: 0., outline_only: false,
        }),
        channels: vec![keys.clone(), vec![]],
    });
    let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("legacy-{}-{sequence}.json", std::process::id()));
    fs::write(&file, serde_json::to_vec(&project).unwrap()).unwrap();
    let mut loaded = Project::load(&file).unwrap();
    fs::remove_file(file).unwrap();
    let outline = &mut loaded.tracks[0].clips[0].effects[0];
    outline.set_channel(3, keys.clone());
    assert_eq!(outline.channel(0), keys);
    assert_eq!(outline.channel(3), keys);
    loaded.validate().unwrap();
}

#[test]
fn project_save_does_not_overwrite_a_sibling_with_tmp_extension() {
    let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir()
        .join(format!("svvm-document-test-{}-{sequence}", std::process::id()));
    fs::create_dir(&directory).unwrap();
    let path = directory.join("project.svvm");
    let sibling = directory.join("project.tmp");
    fs::write(&sibling, "keep me").unwrap();
    let project = Project::sample();
    project.save(&path).unwrap();
    let title = Project::load(&path).unwrap().title;
    let sibling_contents = fs::read_to_string(sibling);
    let original = directory.join("source.YMMP");
    fs::write(&original, "original").unwrap();
    assert!(project.save(&original).is_err());
    assert_eq!(fs::read_to_string(original).unwrap(), "original");
    fs::remove_dir_all(directory).unwrap();
    assert_eq!(title, project.title);
    assert_eq!(sibling_contents.unwrap(), "keep me");
}

#[test]
fn scene_references_validate_indices_cycles_and_legacy_defaults() {
    let mut project = Project::sample();
    project.additional_scenes = vec![Project::sample(), Project::sample()];
    project.tracks[0].clips[0].kind = ClipKind::Video;
    project.additional_scenes[0].tracks[0].clips[0].kind = ClipKind::Video;
    project.additional_scenes[1].tracks[0].clips[0].kind = ClipKind::Video;
    project.tracks[0].clips[0].scene_ref = Some(2);
    project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(2);
    assert!(project.validate().is_ok());
    assert!(std::ptr::eq(project.scene(0).unwrap(), &project));
    project.additional_scenes[0].tracks[0].clips[0].kind = ClipKind::Image;
    assert!(project.validate().is_err());
    project.additional_scenes[0].tracks[0].clips[0].kind = ClipKind::Video;
    project.additional_scenes[0].tracks[0].clips[0].source = Some("media.mp4".into());
    assert!(project.validate().is_err());
    project.additional_scenes[0].tracks[0].clips[0].source = None;
    project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(3);
    assert!(project.validate().is_err());
    project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(2);
    project.additional_scenes[1].tracks[0].clips[0].scene_ref = Some(1);
    assert!(project.validate().unwrap_err().contains("cycle"));
    project.additional_scenes[1].tracks[0].clips[0].scene_ref = None;
    project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(1);
    assert!(project.validate().unwrap_err().contains("cycle"));
    let mut old = serde_json::to_value(Project::sample()).unwrap();
    old["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("scene_ref");
    let legacy: Project = serde_json::from_value(old).unwrap();
    assert_eq!(legacy.tracks[0].clips[0].scene_ref, None);
}

#[test]
fn always_on_top_defaults_serializes_omitted_and_is_undoable() {
    let mut project = Project::sample();
    project.tracks[0].clips[0].kind = ClipKind::Video;
    let mut legacy = serde_json::to_value(&project).unwrap();
    legacy["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("always_on_top");
    let legacy: Project = serde_json::from_value(legacy).unwrap();
    assert!(!legacy.tracks[0].clips[0].always_on_top);
    assert!(!serde_json::to_value(&legacy).unwrap()["tracks"][0]["clips"][0]
        .as_object().unwrap().contains_key("always_on_top"));

    let clip_id = project.tracks[0].clips[0].id;
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipAlwaysOnTop {
        clip_id, always_on_top: true,
    }).unwrap();
    let encoded = serde_json::to_value(&project).unwrap();
    let decoded: Project = serde_json::from_value(encoded).unwrap();
    assert!(decoded.tracks[0].clips[0].always_on_top);
    assert!(project.tracks[0].clips[0].always_on_top);
    history.undo(&mut project).unwrap();
    assert!(!project.tracks[0].clips[0].always_on_top);
    history.redo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].always_on_top);
}

#[test]
fn clip_depth_defaults_validates_projection_and_is_undoable() {
    let mut project = Project::sample();
    let clip_id = project.tracks[0].clips[0].id;
    let mut legacy = serde_json::to_value(&project).unwrap();
    legacy["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("depth");
    let legacy: Project = serde_json::from_value(legacy).unwrap();
    assert_eq!(legacy.tracks[0].clips[0].depth, ClipDepth::default());

    let depth = ClipDepth { z: 500.0, ordered: true };
    assert_eq!(depth.projection(), Some(2.0));
    assert_eq!(ClipDepth { z: 1_000.0, ordered: false }.projection(), None);
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipDepth { clip_id, depth }).unwrap();
    assert_eq!(project.tracks[0].clips[0].depth, depth);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips[0].depth, ClipDepth::default());
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips[0].depth, depth);
    history.execute(&mut project, EditCommand::SetClip3d { clip_id, depth_test: true, unlit: true }).unwrap();
    assert!(project.tracks[0].clips[0].unlit && project.tracks[0].clips[0].depth_test);
    assert!(history.undo(&mut project).unwrap());
    assert!(!project.tracks[0].clips[0].unlit && !project.tracks[0].clips[0].depth_test);
    assert_eq!(project.tracks[0].clips[0].depth, depth);
}

#[test]
fn clip_depth_rejects_invalid_values_and_accepts_audio_settings() {
    let mut project = Project::sample();
    let clip_id = project.tracks[0].clips[0].id;
    for z in [f32::NAN, f32::INFINITY, 100_001.0, -100_001.0] {
        assert!(project.execute(EditCommand::SetClipDepth {
            clip_id, depth: ClipDepth { z, ordered: false },
        }).is_err());
    }
    let audio_id = project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| matches!(clip.kind, ClipKind::Audio)).unwrap().id;
    assert!(project.execute(EditCommand::SetClipDepth {
        clip_id: audio_id, depth: ClipDepth { z: 1.0, ordered: false },
    }).is_ok());
    let mut audio = clip(99, "Audio", 0, 1, ClipKind::Audio);
    audio.depth.ordered = true;
    assert!(validate_clip(&audio).is_ok());
}

#[test]
fn clipping_defaults_and_accepts_audio_clips() {
    let mut project = Project::sample();
    let mut legacy = serde_json::to_value(&project).unwrap();
    legacy["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("clipping");
    let legacy: Project = serde_json::from_value(legacy).unwrap();
    assert!(!legacy.tracks[0].clips[0].clipping);
    assert!(!serde_json::to_value(&legacy).unwrap()["tracks"][0]["clips"][0]
        .as_object().unwrap().contains_key("clipping"));

    let mut video = clip(10, "Video", 0, 1, ClipKind::Video);
    video.clipping = true;
    assert!(validate_clip(&video).is_ok());
    let mut audio = clip(11, "Audio", 0, 1, ClipKind::Audio);
    audio.clipping = true;
    assert!(validate_clip(&audio).is_ok());
    let clip_id = project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| matches!(clip.kind, ClipKind::Audio)).unwrap().id;
    assert!(project.execute(EditCommand::SetClipClipping { clip_id, clipping: true }).is_ok());
}
#[test]
fn audio_cannot_be_always_on_top() {
    let mut audio = clip(9, "Audio", 0, 1, ClipKind::Audio);
    audio.always_on_top = true;
    assert!(validate_clip(&audio).is_err());
    let mut project = Project::sample();
    let clip_id = project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| matches!(clip.kind, ClipKind::Audio)).unwrap().id;
    assert!(project.execute(EditCommand::SetClipAlwaysOnTop {
        clip_id, always_on_top: true,
    }).is_err());
}

#[test]
fn adding_a_scene_track_can_be_undone_and_redone_as_one_edit() {
    let mut project = Project::sample();
    project.additional_scenes.push(Project::sample());
    let mut track = project.tracks.remove(0);
    project.tracks.clear();
    track.clips.truncate(1);
    track.kind = TrackKind::Video;
    track.clips[0].kind = ClipKind::Video;
    track.clips[0].scene_ref = Some(1);
    let mut history = History::default();
    history.execute(&mut project, EditCommand::AddTracks { tracks: vec![track] }).unwrap();
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks.is_empty());
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips[0].scene_ref, Some(1));
    project.validate().unwrap();
}

#[test]
fn voice_character_replacement_rejects_whitespace_and_undoes_redoes() {
    let mut project = Project::sample();
    project.voice_characters.insert("original".into(), VoiceProfile::Style(1));
    let original = project.voice_characters.clone();
    let mut history = History::default();

    assert!(history
        .execute(
            &mut project,
            EditCommand::SetVoiceCharacters {
                characters: [(" \t\n".into(), VoiceProfile::Style(2))].into(),
            },
        )
        .is_err());
    assert_eq!(project.voice_characters, original);
    assert!(!history.can_undo());

    let replacement = BTreeMap::from([("replacement".to_owned(), VoiceProfile::Configured { source: Default::default(),
        style: 3, tuning: crate::voice::VoiceTuning { pitch: Some(-0.12), ..Default::default() },
        portrait: Some("/tmp/portrait".into()),
        defaults: None,
    })]);
    history
        .execute(
            &mut project,
            EditCommand::SetVoiceCharacters {
                characters: replacement.clone(),
            },
        )
        .unwrap();
    assert_eq!(project.voice_characters, replacement);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.voice_characters, original);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(project.voice_characters, replacement);
}
#[test]
fn voice_metadata_round_trips_and_survives_split_history() {
    let mut project = Project::sample();
    project.tracks.truncate(1);
    project.tracks[0].kind = TrackKind::Audio;
    project.tracks[0].clips.truncate(1);
    let clip = &mut project.tracks[0].clips[0];
    clip.kind = ClipKind::Audio;
    clip.source = Some("voice.wav".into());
    clip.duration_frames = 20;
    clip.voice = Some(VoiceLine { source: Default::default(), character: "ずんだもん".into(),
    text: "こんにちは".into(),
    spoken_text: "コンニチハ".into(),
    custom_reading: true, custom_style: true, timed_duration: None,
    custom_tuning: crate::voice::VoiceTuning { volume: Some(0.), ..Default::default() },
    speaker: 3,
    tuning: None, pronounce: None });
    project.validate().unwrap();
    let mut missing_audio = project.clone();
    missing_audio.tracks[0].clips[0].source = None;
    missing_audio.validate().unwrap();
    let mut invalid = project.clone();
    invalid.tracks[0].clips[0].voice.as_mut().unwrap().character = " \t".into();
    assert!(invalid.validate().is_err());

    let encoded = serde_json::to_value(&project).unwrap();
    let mut project: Project = serde_json::from_value(encoded).unwrap();
    assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().spoken_text, "コンニチハ");
    assert!(project.tracks[0].clips[0].voice.as_ref().unwrap().custom_reading);
    assert!(project.tracks[0].clips[0].voice.as_ref().unwrap().custom_style);
    assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().custom_tuning.volume, Some(0.));
    let track_id = project.tracks[0].id;
    let clip_id = project.tracks[0].clips[0].id;
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SplitClip {
        track_id, clip_id, frame: 10, right_id: 999,
    }).unwrap();
    assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().speaker, 3);
    assert_eq!(project.tracks[0].clips[1].voice.as_ref().unwrap().text, "こんにちは");
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips.len(), 1);
    assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().character, "ずんだもん");
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[1].voice.as_ref().unwrap().spoken_text, "コンニチハ");
}
#[test]
fn pronunciation_is_global_persisted_and_reversible() {
    let mut legacy = serde_json::to_value(Project::sample()).unwrap();
    legacy.as_object_mut().unwrap().remove("pronunciation");
    let mut project: Project = serde_json::from_value(legacy).unwrap();
    assert!(project.pronunciation.is_empty());
    project.pronunciation.insert("漢字".into(), "かんじ".into());
    project.additional_scenes.push(Project::sample());
    assert!(project.validate().is_ok());
    assert!(!serde_json::to_string(&Project::sample()).unwrap().contains("pronunciation"));

    let mut history = History::default();
    for invalid in [
        [(" \t".into(), "よみ".into())].into(),
        [("語".into(), "よ\u{2028}み".into())].into(),
        [("語".into(), "よ\nみ".into())].into(),
    ] {
        assert!(history.execute(&mut project, EditCommand::SetPronunciation { pronunciation: invalid }).is_err());
    }
    assert_eq!(project.pronunciation, [("漢字".into(), "かんじ".into())].into());
    assert!(!history.can_undo());

    let replacement = BTreeMap::from([("東京 タワー".to_owned(), "とうきょう タワー".to_owned())]);
    history.execute(&mut project, EditCommand::SetPronunciation { pronunciation: replacement.clone() }).unwrap();
    assert_eq!(project.pronunciation, replacement);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.pronunciation, [("漢字".into(), "かんじ".into())].into());
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(project.pronunciation, replacement);

    let persisted = serde_json::to_value(&project).unwrap();
    assert_eq!(persisted["pronunciation"]["東京 タワー"], "とうきょう タワー");
    assert!(persisted["additional_scenes"][0].get("pronunciation").is_none());
    let extracted = project.take_scene(1).unwrap();
    assert_eq!(extracted.pronunciation, replacement);
}



#[test]
fn layer_space_is_not_saved_but_explicit_layers_gaps_and_customizations_are() {
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1)];
    project.ensure_layer_space(6, &History::default());
    let saved = serde_json::to_vec(&project).unwrap();
    project.ensure_layer_space(30, &History::default());
    assert_eq!(serde_json::to_vec(&project).unwrap(), saved);
    let mut scene = project.clone();
    scene.tracks[4].visible = false;
    project.additional_scenes.push(scene);
    project.tracks[3].clips.push(clip(1, "text", 0, 5, ClipKind::Text));
    let restored: Project = serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
    assert_eq!(restored.tracks.len(), 4);
    assert_eq!(restored.tracks[3].clips[0].name, "text");
    assert_eq!(restored.additional_scenes[0].tracks.len(), 5);
    assert!(!restored.additional_scenes[0].tracks[4].visible);
    assert_eq!(serde_json::from_slice::<Project>(&saved).unwrap().tracks.len(), 1);
}

#[test]
fn layer_space_keeps_old_clips_and_places_new_dialogue_before_spare_rows() {
    let mut project = Project::sample();
    project.tracks = vec![
        track(1, "Video", TrackKind::Video, vec![]),
        track(2, "Audio", TrackKind::Audio, vec![]),
        track(3, "Text", TrackKind::Text, vec![clip(20, "hello", 0, 30, ClipKind::Text)]),
    ];
    project.prepare_editor_layers();
    project.ensure_layer_space(5, &History::default());
    assert_eq!(project.tracks.len(), 9);
    assert!(project.tracks.iter().all(|t| t.name.is_empty() && t.kind.accepts(ClipKind::Audio) && t.kind.accepts(ClipKind::Text)));
    assert_eq!(project.tracks[2].clips[0].id, 20);
    let mut history = History::default();
    let tracks = vec![track(10, "voice", TrackKind::Audio, vec![])];
    history.execute(&mut project, EditCommand::AddTracks { tracks }).unwrap();
    assert_eq!(project.tracks[3].name, "voice");
    project.ensure_layer_space(8, &history);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[3].id, 4);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[3].id, 10);
    project.validate().unwrap();
}

#[test]
fn adding_multiple_tracks_is_atomic_and_undoes_as_one_edit() {
    let mut project = Project::sample();
    let first = track(20, "first", TrackKind::Text, vec![]);
    let invalid = track(21, "invalid", TrackKind::Text, vec![clip(901, "bad", 0, 0, ClipKind::Text)]);
    assert!(project.execute(EditCommand::AddTracks { tracks: vec![first, invalid] }).is_err());
    assert_eq!(project.tracks.len(), 10);

    let original_len = project.tracks.len();
    let tracks = vec![
        track(20, "first", TrackKind::Text, vec![]),
        track(21, "second", TrackKind::Text, vec![]),
    ];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::AddTracks { tracks }).unwrap();
    assert_eq!(project.tracks[original_len].id, 20);
    assert_eq!(project.tracks[original_len + 1].id, 21);
    assert!(project.execute(EditCommand::RemoveTracksAt { index: original_len + 1, track_ids: vec![20] }).is_err());
    assert_eq!(project.tracks.len(), original_len + 2);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks.len(), original_len);
    assert!(!history.undo(&mut project).unwrap());
}
#[test]
fn deleting_a_reordered_track_undoes_with_its_clips_and_flags() {
    let mut project = Project::sample();
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetTrackFlags {
        track_id: 1,
        visible: false,
        muted: true,
    }).unwrap();
    history.execute(&mut project, EditCommand::MoveTracks {
        track_ids: BTreeSet::from([1]), delta: 4,
    }).unwrap();
    let before = project.tracks.clone();
    history.execute(&mut project, EditCommand::RemoveTracks { track_ids: BTreeSet::from([3]) }).unwrap();
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(
        serde_json::to_value(&project.tracks).unwrap(),
        serde_json::to_value(&before).unwrap(),
    );
}

#[test]
fn deleted_layers_can_be_restored_after_growing_the_viewport() {
    let mut project = Project::sample();
    project.tracks = (1..=3).map(Track::empty_layer).collect();
    let mut history = History::default();
    history.execute(&mut project, EditCommand::RemoveTracks { track_ids: BTreeSet::from([2, 3]) }).unwrap();
    project.ensure_layer_space(6, &history);
    history.undo(&mut project).unwrap();
    assert_eq!(persisted_tracks(&project.tracks).iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(project.tracks.iter().map(|t| t.id).collect::<HashSet<_>>().len(), project.tracks.len());
}

#[test]
fn selected_layers_move_and_delete_together_with_atomic_boundaries() {
    let mut project = Project::sample();
    project.tracks = (1..=6).map(Track::empty_layer).collect();
    let ids = |p: &Project| p.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
    let track_ids = BTreeSet::from([1, 2, 4]);
    let shift = |delta| EditCommand::MoveTracks { track_ids: track_ids.clone(), delta };
    let mut history = History::default();
    assert!(history.execute(&mut project, shift(-1)).is_err());
    assert!(history.execute(&mut project, shift(3)).is_err());
    assert_eq!(ids(&project), [1, 2, 3, 4, 5, 6]);
    history.execute(&mut project, shift(1)).unwrap();
    assert_eq!(ids(&project), [3, 1, 2, 5, 4, 6]);
    history.execute(&mut project, EditCommand::RemoveTracks { track_ids }).unwrap();
    assert_eq!(ids(&project), [3, 5, 6]);
    history.undo(&mut project).unwrap();
    assert_eq!(ids(&project), [3, 1, 2, 5, 4, 6]);
    history.undo(&mut project).unwrap();
    assert_eq!(ids(&project), [1, 2, 3, 4, 5, 6]);
    history.redo(&mut project).unwrap();
    history.redo(&mut project).unwrap();
    assert_eq!(ids(&project), [3, 5, 6]);
}

#[test]
fn paste_layers_redoes_inside_existing_empty_rows_without_insertion() {
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(7)];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::PasteLayers {
        index: 0, layers: vec![vec![clip(901, "first", 10, 5, ClipKind::Text)]],
    }).unwrap();
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips.is_empty());
    history.redo(&mut project).unwrap();
    assert_eq!((project.tracks.len(), project.tracks[0].id, project.tracks[0].clips[0].start_frame), (1, 7, 10));
}

#[test]
fn paste_layers_reuses_empty_rows_inserts_before_occupied_and_round_trips() {
    let mut project = Project::sample();
    let mut reusable = track(10, "custom", TrackKind::Mixed, vec![]);
    reusable.visible = false;
    reusable.volume = 42.0;
    project.tracks = vec![
        reusable,
        track(20, "occupied", TrackKind::Mixed, vec![clip(100, "keep", 0, 10, ClipKind::Text)]),
        Track::empty_layer(30),
    ];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::PasteLayers {
        index: 0,
        layers: vec![
            vec![clip(901, "first", 10, 5, ClipKind::Text)],
            vec![],
            vec![clip(902, "last", 20, 5, ClipKind::Text)],
        ],
    }).unwrap();

    assert_eq!(project.tracks.iter().map(|track| track.id).collect::<Vec<_>>(), [10, 31, 32, 20, 30]);
    assert_eq!((project.tracks[0].name.as_str(), project.tracks[0].visible, project.tracks[0].volume), ("custom", false, 42.0));
    assert_eq!(project.tracks[0].clips[0].id, 901);
    assert!(project.tracks[1].clips.is_empty());
    assert_eq!(project.tracks[2].clips[0].id, 902);
    assert_eq!(project.tracks[3].clips[0].id, 100);
    project.ensure_layer_space(8, &history);

    assert!(history.undo(&mut project).unwrap());
    assert_eq!(persisted_tracks(&project.tracks).iter().map(|track| track.id).collect::<Vec<_>>(), [10, 20, 30]);
    assert!(project.tracks[0].clips.is_empty());
    assert_eq!(project.tracks[0].name, "custom");
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(persisted_tracks(&project.tracks).iter().map(|track| track.id).collect::<Vec<_>>(), [10, 31, 32, 20, 30]);
    assert_eq!(project.tracks[2].clips[0].id, 902);
}

#[test]
fn paste_layers_validates_atomically_before_inserting_or_recording_history() {
    let mut project = Project::sample();
    project.tracks = vec![
        track(10, "occupied", TrackKind::Mixed, vec![clip(100, "keep", 0, 10, ClipKind::Text)]),
        Track::empty_layer(11),
    ];
    let before = serde_json::to_value(&project.tracks).unwrap();
    let mut history = History::default();
    assert!(history.execute(&mut project, EditCommand::PasteLayers {
        index: 0,
        layers: vec![
            vec![clip(901, "valid", 10, 5, ClipKind::Text)],
            vec![clip(902, "invalid", 20, 0, ClipKind::Text)],
        ],
    }).is_err());
    assert_eq!(serde_json::to_value(&project.tracks).unwrap(), before);
    assert!(!history.can_undo());
}

#[test]
fn adding_clips_is_atomic_and_undoes_redoes_as_one_edit() {
    let mut project = Project::sample();
    let before = project.clone();
    let invalid = vec![
        (3, clip(901, "first", 0, 10, ClipKind::Text)),
        (99, clip(902, "invalid", 0, 10, ClipKind::Text)),
    ];
    assert!(project.execute(EditCommand::AddClips { clips: invalid }).is_err());
    assert_eq!(project.tracks[3].clips.len(), before.tracks[3].clips.len());

    let mut history = History::default();
    let clips = vec![
        (3, clip(901, "first", 20, 10, ClipKind::Text)),
        (4, clip(902, "second", 10, 10, ClipKind::Text)),
    ];
    history.execute(&mut project, EditCommand::AddClips { clips }).unwrap();
    assert!(project.tracks[3].clips.iter().any(|clip| clip.id == 901));
    assert!(project.tracks[4].clips.iter().any(|clip| clip.id == 902));
    assert!(history.undo(&mut project).unwrap());
    assert!(!project.tracks.iter().flat_map(|track| &track.clips)
        .any(|clip| clip.id == 901 || clip.id == 902));
    assert!(!history.undo(&mut project).unwrap());
    assert!(history.redo(&mut project).unwrap());
    assert!(project.tracks[3].clips.iter().any(|clip| clip.id == 901));
    assert!(project.tracks[4].clips.iter().any(|clip| clip.id == 902));
}

#[test]
fn bulk_remove_validates_layers_and_restores_request_order() {
    let mut project = Project::sample();
    project.tracks = (1..=2).map(Track::empty_layer).collect();
    for id in 1..=6 {
        project.tracks[(id % 2) as usize].clips.push(clip(id, "字幕", id * 10, 5, ClipKind::Text));
    }
    let ids = |p: &Project| p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect::<Vec<_>>();
    let before = ids(&project);
    for bad in [(1, 3), (1, 2), (2, 77), (3, 3)] {
        assert!(project.execute(EditCommand::RemoveClips { clips: vec![(1, 2), bad] }).is_err());
        assert_eq!(ids(&project), before);
    }
    let order = vec![(2, 5), (1, 6), (1, 2)];
    let undo = project.execute(EditCommand::RemoveClips { clips: order.clone() }).unwrap();
    assert_eq!(ids(&project), [4, 1, 3]);
    let EditCommand::RemoveClips { clips } = project.execute(undo).unwrap() else { panic!() };
    assert_eq!(clips, order);
    assert_eq!(ids(&project), before);
}

#[test]
fn replacing_clips_is_atomic_and_round_trips_through_history() {
    let mut project = Project::sample();
    project.tracks = vec![track(1, "voice", TrackKind::Audio, vec![
        clip(10, "old", 0, 10, ClipKind::Audio),
    ])];
    let original = serde_json::to_value(&project.tracks[0].clips).unwrap();
    let mut history = History::default();
    let replacement = vec![
        (1, clip(10, "same id", 0, 5, ClipKind::Audio)),
        (1, clip(11, "new id", 5, 5, ClipKind::Audio)),
    ];

    history.execute(&mut project, EditCommand::ReplaceClips {
        moves: HashMap::new(),
        remove: vec![(1, 10)],
        insert: replacement.clone(),
    }).unwrap();
    assert_eq!(project.tracks[0].clips.iter().map(|clip| clip.id).collect::<Vec<_>>(), [10, 11]);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips.iter().map(|clip| clip.id).collect::<Vec<_>>(), [10]);
    assert_eq!(serde_json::to_value(&project.tracks[0].clips).unwrap(), original);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips.iter().map(|clip| clip.id).collect::<Vec<_>>(), [10, 11]);

    let before = serde_json::to_value(&project.tracks[0].clips).unwrap();
    assert!(history.execute(&mut project, EditCommand::ReplaceClips {
        moves: HashMap::new(),
        remove: vec![(1, 10), (1, 11)],
        insert: vec![
            (1, clip(12, "overlap", 0, 6, ClipKind::Audio)),
            (1, clip(13, "overlap", 5, 5, ClipKind::Audio)),
        ],
    }).is_err());
    assert_eq!(serde_json::to_value(&project.tracks[0].clips).unwrap(), before);
}

#[test]
fn media_source_replacement_is_slot_scoped_atomic_and_reversible() {
    use MediaTarget::Clip as Source;
    let mut project = Project::sample();
    let mut base = clip(901, "base", 0, 10, ClipKind::Video);
    base.source = Some("replacement.mp4".into());
    let mut scene_clip = clip(901, "scene", 0, 10, ClipKind::Image);
    scene_clip.source = Some("old.png".into());
    let mut empty_source = clip(902, "empty", 0, 10, ClipKind::Video);
    empty_source.source = Some(String::new());
    project.tracks = vec![track(1, "base", TrackKind::Video, vec![base.clone()])];
    project.additional_scenes = vec![Project {
        tracks: vec![track(2, "scene", TrackKind::Video, vec![scene_clip.clone(), empty_source.clone()])],
        ..Project::sample()
    }];

    assert!(project.execute(EditCommand::ReplaceMediaSources {
        changes: vec![(1, Source(901), "new.png".into()), (1, Source(999), "missing.png".into())],
    }).is_err());
    assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source, scene_clip.source);
    assert_eq!(project.tracks[0].clips[0].source, base.source);

    let mut history = History::default();
    history.execute(&mut project, EditCommand::ReplaceMediaSources {
        changes: vec![(1, Source(901), "new.png".into()), (1, Source(902), "new.mp4".into())],
    }).unwrap();
    assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source.as_deref(), Some("new.png"));
    assert_eq!(project.additional_scenes[0].tracks[0].clips[1].source.as_deref(), Some("new.mp4"));
    assert_eq!(project.tracks[0].clips[0].source.as_deref(), Some("replacement.mp4"));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source, scene_clip.source);
    assert_eq!(project.additional_scenes[0].tracks[0].clips[1].source, empty_source.source);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source.as_deref(), Some("new.png"));
    assert_eq!(project.additional_scenes[0].tracks[0].clips[1].source.as_deref(), Some("new.mp4"));
}

#[test]
fn voice_characters_are_root_global_and_scene_extraction_inherits_them() {
    let mut project = Project::sample();
    project.voice_characters.insert("reimu".into(), VoiceProfile::Style(1));
    project.additional_scenes.push(Project::sample());
    assert!(project.validate().is_ok());
    let selected = project.take_scene(1).unwrap();
    assert_eq!(selected.voice_characters.get("reimu"), Some(&VoiceProfile::Style(1)));

    let mut project = Project::sample();
    project.voice_characters.insert("   ".into(), VoiceProfile::Style(1));
    assert!(project.validate().is_err());
    let mut project = Project::sample();
    let mut scene = Project::sample();
    scene.voice_characters.insert("marisa".into(), VoiceProfile::Style(2));
    project.additional_scenes.push(scene);
    assert!(project.validate().is_err());
}

#[test]
fn voice_characters_default_and_skip_serializing_when_empty() {
    let mut old = serde_json::to_value(Project::sample()).unwrap();
    old.as_object_mut().unwrap().remove("voice_characters");
    let legacy: Project = serde_json::from_value(old).unwrap();
    assert!(legacy.voice_characters.is_empty());
    let encoded = serde_json::to_value(Project::sample()).unwrap();
    assert!(!encoded.as_object().unwrap().contains_key("voice_characters"));
}

#[test]
fn extracting_a_scene_with_references_is_rejected() {
    let mut project = Project::sample();
    project.additional_scenes.push(Project::sample());
    project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(0);
    assert!(project.clone().take_scene(1).is_err());
    project.tracks[0].clips[0].scene_ref = Some(1);
    assert!(project.take_scene(0).is_err());
}
#[test]
fn legacy_project_defaults_optional_fields_and_scene_selection_is_flat() {
    let mut project = Project::sample();
    project.additional_scenes = vec![Project::sample(), Project::sample()];
    project.additional_scenes[0].tracks[0].clips[0].id = 100;
    project.validate().unwrap();
    let selected = project.clone().take_scene(1).unwrap();
    assert!(selected.additional_scenes.is_empty());
    assert_eq!(selected.tracks[0].clips[0].id, 100);
    let root = project.clone().take_scene(0).unwrap();
    assert!(root.additional_scenes.is_empty());
    assert!(project.take_scene(3).is_err());
    let mut old = serde_json::to_value(Project::sample()).unwrap();
    old.as_object_mut().unwrap().remove("additional_scenes");
    for track in old["tracks"].as_array_mut().unwrap() {
        for clip in track["clips"].as_array_mut().unwrap() {
            clip.as_object_mut().unwrap().remove("effects");
        }
    }
    let legacy: Project = serde_json::from_value(old).unwrap();
    assert!(legacy.additional_scenes.is_empty());
    assert!(legacy.tracks[0].clips[0].effects.is_empty());
    assert_eq!(legacy.schema_version, 1);
}

#[test]
fn background_argb_defaults_and_round_trips() {
    let mut old = serde_json::to_value(Project::sample()).unwrap();
    old.as_object_mut().unwrap().remove("background_argb");
    let legacy: Project = serde_json::from_value(old).unwrap();
    assert_eq!(legacy.background_argb, 0xff00_0000);

    let mut project = Project::sample();
    for background_argb in [0x0000_0000, 0x8040_2010] {
        project.background_argb = background_argb;
        let path = std::env::temp_dir().join(format!(
            "svvm-background-test-{}-{}.svvm",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        project.save(&path).unwrap();
        let loaded = Project::load(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(loaded.background_argb, background_argb);
    }
    let encoded = serde_json::to_value(Project::sample()).unwrap();
    assert!(!encoded.as_object().unwrap().contains_key("background_argb"));
}

#[test]
fn nested_scenes_and_invalid_effects_are_rejected() {
    let mut project = Project::sample();
    let mut child = Project::sample();
    child.tracks[0].clips[0].effects = vec![ClipEffect::Blur { sigma: f32::NAN }];
    project.additional_scenes.push(child);
    assert!(project.validate().is_err());

    let mut project = Project::sample();
    project.additional_scenes.push(Project::sample());
    project.additional_scenes[0].additional_scenes.push(Project::sample());
    assert!(project.validate().is_err());

    let mut clip = clip(1, "test", 0, 10, ClipKind::Video);
    clip.source = Some("test.mp4".into());
    clip.effects = vec![ClipEffect::Gain { db: 61.0 }];
    assert!(validate_clip(&clip).is_err());
}

#[test]
fn shadow_validates_reference_ranges() {
    assert!(ClipEffect::Shadow {
        color_argb: 0xffff_ffff, x: 100_000., y: -100_000., opacity: 100., blur: 250.,
    }.validate());
    for effect in [
        ClipEffect::Shadow { color_argb: 0, x: f32::NAN, y: 0., opacity: 50., blur: 3. },
        ClipEffect::Shadow { color_argb: 0, x: 0., y: 100_001., opacity: 50., blur: 3. },
        ClipEffect::Shadow { color_argb: 0, x: 0., y: 0., opacity: -0.1, blur: 3. },
        ClipEffect::Shadow { color_argb: 0, x: 0., y: 0., opacity: 50., blur: 250.1 },
    ] {
        assert!(!effect.validate());
    }
}

#[test]
fn crop_effect_validates_bounds_and_visual_clip_kind() {
    let maximum = ClipEffect::Crop {
        left: 100_000., right: 100_000., top: 100_000., bottom: 100_000., center: true,
    };
    assert!(maximum.validate());
    let mut video = clip(1, "video", 0, 10, ClipKind::Video);
    video.source = Some("video.mp4".into());
    assert!(validate_effects(&video, std::slice::from_ref(&maximum)).is_ok());
    assert!(validate_effects(&clip(2, "image", 0, 10, ClipKind::Image), std::slice::from_ref(&maximum)).is_ok());
    assert!(!ClipEffect::Crop {
        left: 100_001., right: 0., top: 0., bottom: 0., center: true,
    }.validate());
    assert!(validate_effects(&clip(3, "audio", 0, 10, ClipKind::Audio), std::slice::from_ref(&maximum)).is_err());
}

#[test]
fn replacing_clip_effects_is_atomic_and_round_trips_through_history() {
    let mut project = Project::sample();
    let original = vec![ClipEffect::Gain { db: 2.0 }, ClipEffect::Gain { db: -3.0 }];
    project.tracks[5].clips[0].effects = original.clone();
    assert!(ClipEffect::Brightness { amount: -1.0 }.validate());
    assert!(ClipEffect::Brightness { amount: 1.0 }.validate());
    assert!(!ClipEffect::Brightness { amount: 1.01 }.validate());
    assert!(ClipEffect::FadeIn { seconds: 24.4 }.validate());
    assert!(ClipEffect::FlipHorizontal.validate());
    assert!(ClipEffect::Gamma { gamma: 0.01, red: 10.0, green: 1.0, blue: 1.0 }.validate());
    assert!(!ClipEffect::Gamma { gamma: 1.0, red: f32::NAN, green: 1.0, blue: 1.0 }.validate());
    assert!(ClipEffect::Sharpen { sharpness: 10.0, threshold: 100.0 }.validate());
    assert!(!ClipEffect::Sharpen { sharpness: 1.0, threshold: 100.01 }.validate());
    for effects in [
        vec![ClipEffect::Grayscale],
        vec![ClipEffect::Gain { db: f32::NAN }],
        vec![ClipEffect::Brightness { amount: f32::NAN }],
        vec![ClipEffect::Brightness { amount: 1.01 }],
        vec![ClipEffect::FlipHorizontal],
        vec![ClipEffect::Gamma { gamma: 1.0, red: 1.0, green: 1.0, blue: 1.0 }],
        vec![ClipEffect::Sharpen { sharpness: 1.0, threshold: 0.0 }],
        vec![ClipEffect::FadeIn { seconds: 0.0 }],
        vec![ClipEffect::FadeOut { seconds: 60.1 }],
    ] {
        assert!(project.execute(EditCommand::SetClipEffects { clip_id: 600, effects }).is_err());
        assert_eq!(project.tracks[5].clips[0].effects, original);
    }

    let replacement = vec![ClipEffect::Gain { db: 5.0 }, ClipEffect::FadeOut { seconds: 60.0 }];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipEffects {
        clip_id: 600,
        effects: replacement.clone(),
    }).unwrap();
    assert_eq!(project.tracks[5].clips[0].effects, replacement);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].effects, original);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].effects, replacement);
}

#[test]
fn video_effects_allow_mixed_audio_and_visual_on_files_and_scene_references() {
    let mut video = clip(1, "video", 0, 10, ClipKind::Video);
    video.source = Some("video.mp4".into());
    let mixed = vec![ClipEffect::Invert, ClipEffect::Volume { percent: 100.0 }];
    assert!(validate_effects(&video, &mixed).is_ok());
    assert!(ClipEffect::Volume { percent: 0.0 }.validate());
    assert!(ClipEffect::Volume { percent: 10_000.0 }.validate());
    assert!(!ClipEffect::Volume { percent: f32::NAN }.validate());
    assert!(!ClipEffect::Volume { percent: 10_000.1 }.validate());

    let mut scene = clip(2, "scene", 0, 10, ClipKind::Video);
    scene.scene_ref = Some(1);
    assert!(validate_effects(&scene, &mixed).is_ok());
    assert!(validate_effects(&clip(3, "generated", 0, 10, ClipKind::Video), &[ClipEffect::Volume { percent: 100.0 }]).is_err());

    let mut project = Project::sample();
    project.tracks[1].clips[0].source = Some("video.mp4".into());
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipEffects { clip_id: 200, effects: mixed.clone() }).unwrap();
    assert_eq!(project.tracks[1].clips[0].effects, mixed);
    history.undo(&mut project).unwrap();
    assert!(project.tracks[1].clips[0].effects.is_empty());
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].effects, mixed);

    let mut project = Project::sample();
    project.additional_scenes.push(Project::sample());
    project.tracks[1].clips[0].scene_ref = Some(1);
    project.execute(EditCommand::SetClipEffects { clip_id: 200, effects: mixed.clone() }).unwrap();
    project.validate().unwrap();
    assert_eq!(project.tracks[1].clips[0].effects, mixed);
}

#[test]
fn audio_track_index_is_sparse_bounded_and_undoable() {
    let mut project = Project::sample();
    let mut history = History::default();
    let default_json = serde_json::to_value(&project).unwrap();
    assert!(!default_json["tracks"][1]["clips"][0].as_object().unwrap().contains_key("audio_track_index"));
    let video_id = 200;
    assert!(history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id: video_id, index: 1 }).is_err());
    project.tracks[1].clips[0].source = Some("multi.mkv".into());
    for index in [100_001, usize::MAX] {
        assert!(history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id: video_id, index }).is_err());
        assert_eq!(project.tracks[1].clips[0].audio_track_index, 0);
    }
    for clip_id in [100, 300] {
        assert!(history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id, index: 1 }).is_err());
    }

    history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id: video_id, index: 2 }).unwrap();
    assert_eq!(project.tracks[1].clips[0].audio_track_index, 2);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].audio_track_index, 0);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].audio_track_index, 2);

    let json = serde_json::to_value(&project).unwrap();
    assert_eq!(json["tracks"][1]["clips"][0]["audio_track_index"], 2);
    let mut legacy = json;
    legacy["tracks"][1]["clips"][0].as_object_mut().unwrap().remove("audio_track_index");
    assert_eq!(serde_json::from_value::<Project>(legacy).unwrap().tracks[1].clips[0].audio_track_index, 0);
}

#[test]
fn clip_audio_rejects_invalid_values_and_kinds_atomically_and_undoes() {
    let mut project = Project::sample();
    let mut history = History::default();
    let original = project.tracks[5].clips[0].sound;
    for sound in [
        ClipAudio { volume: -1.0, pan: 0.0 },
        ClipAudio { volume: 10_001.0, pan: 0.0 },
        ClipAudio { volume: f32::NAN, pan: 0.0 },
        ClipAudio { volume: 100.0, pan: 101.0 },
    ] {
        assert!(history.execute(&mut project, EditCommand::SetClipAudio { clip_id: 600, sound }).is_err());
        assert_eq!(project.tracks[5].clips[0].sound, original);
    }
    assert!(history.execute(&mut project, EditCommand::SetClipAudio {
        clip_id: 300,
        sound: ClipAudio { volume: 125.0, pan: -20.0 },
    }).is_err());
    assert_eq!(project.tracks[2].clips[0].sound, ClipAudio::default());

    assert!(project.execute(EditCommand::SetClipAudio {
        clip_id: 100,
        sound: ClipAudio { volume: 100.0, pan: 0.0 },
    }).is_err());
    assert_eq!(project.tracks[0].clips[0].sound, original);

    let mut invalid = clip(1, "invalid", 0, 1, ClipKind::Text);
    invalid.sound.volume = 101.0;
    assert!(validate_clip(&invalid).is_err());
    let encoded = serde_json::to_value(Project::sample()).unwrap();
    let sample_clip = &encoded["tracks"][0]["clips"][0];
    assert!(!sample_clip.as_object().unwrap().contains_key("sound"));
    assert_eq!(serde_json::from_value::<ClipAudio>(serde_json::json!({})).unwrap(), ClipAudio::default());

    let sound = ClipAudio { volume: 250.0, pan: 35.0 };
    history.execute(&mut project, EditCommand::SetClipAudio { clip_id: 200, sound }).unwrap();
    assert_eq!(project.tracks[1].clips[0].sound, sound);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].sound, ClipAudio::default());
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[1].clips[0].sound, sound);
}

#[test]
fn clip_fade_validates_defaults_legacy_json_and_history_for_audio_and_video() {
    let mut project = Project::sample();
    let sample_clip = &mut project.tracks[0].clips[0];
    assert_eq!(sample_clip.fade, ClipFade::default());
    assert!(!serde_json::to_value(&project).unwrap()["tracks"][0]["clips"][0]
        .as_object().unwrap().contains_key("fade"));

    let fade = ClipFade { in_seconds: 1.25, out_seconds: 2.5 };
    assert!(fade.validate());
    assert!(ClipFade { in_seconds: 100_000.0, out_seconds: 100_000.0 }.validate());
    for invalid in [
        ClipFade { in_seconds: f32::NAN, out_seconds: 0.0 },
        ClipFade { in_seconds: f32::INFINITY, out_seconds: 0.0 },
        ClipFade { in_seconds: -0.1, out_seconds: 0.0 },
        ClipFade { in_seconds: 100_000.1, out_seconds: 0.0 },
        ClipFade { in_seconds: 0.0, out_seconds: f32::NEG_INFINITY },
    ] {
        assert!(!invalid.validate());
        assert!(project.execute(EditCommand::SetClipFade { clip_id: 100, fade: invalid }).is_err());
    }
    project.execute(EditCommand::SetClipFade { clip_id: 100, fade }).unwrap();
    assert_eq!(project.tracks[0].clips[0].fade, fade);
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipFade { clip_id: 100, fade: ClipFade::default() }).unwrap();
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].fade, fade);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].fade, ClipFade::default());

    let legacy: Clip = serde_json::from_str(
        r#"{"id":1,"name":"old","start_frame":0,"duration_frames":10,"source":null,"kind":"video"}"#,
    ).unwrap();
    assert_eq!(legacy.fade, ClipFade::default());

    history.execute(&mut project, EditCommand::SetClipFade { clip_id: 600, fade }).unwrap();
    assert_eq!(project.tracks[5].clips[0].fade, fade);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].fade, ClipFade::default());
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].fade, fade);
}

#[test]
fn old_clip_json_defaults_source_frame_and_keyframe_mode() {
    let clip: Clip = serde_json::from_str(
        r#"{"id":1,"name":"media","start_frame":0,"duration_frames":10,"source":null,"kind":"audio","scale_keyframes":[{"frame":0,"value":10.0}]}"#,
    )
    .unwrap();
    assert_eq!(clip.source_start_frame, 0);
    assert_eq!(clip.rotation, 0.0);
    assert!(clip.rotation_keyframes.is_empty());
    assert_eq!(clip.scale_keyframes[0].interpolation, InterpolationMode::Linear);
}

#[test]
fn rotation_defaults_serializes_compactly_and_validates_bounds() {
    let project = Project::sample();
    let encoded = serde_json::to_value(&project).unwrap();
    assert!(!encoded.as_object().unwrap().contains_key("rotation"));
    assert!(!encoded["tracks"][0]["clips"][0].as_object().unwrap().contains_key("rotation"));
    assert!(!encoded["tracks"][0]["clips"][0].as_object().unwrap().contains_key("rotation_keyframes"));

    let mut project = project;
    project.rotation = 100_000.0;
    project.tracks[0].clips[0].rotation = -100_000.0;
    project.tracks[0].clips[0].rotation_keyframes = vec![Keyframe {
        frame: 0, value: 100_000.0, interpolation: InterpolationMode::Linear,
    }];
    assert!(project.validate().is_ok());
    project.tracks[0].clips[0].rotation_keyframes[0].value = 100_001.0;
    assert!(project.validate().is_err());
}


#[test]
fn portrait_assignment_and_speech_visibility_are_undoable() {
    let mut project = Project::sample();
    let mut image = clip(100, "base", 0, 20, ClipKind::Image);
    image.source = Some("base.png".into());
    project.tracks[0].clips = vec![image];
    let mut history = History::default();
    let command = |name: &str, hide| EditCommand::SetPortrait {
        clip_id: 100,
        portrait: Some(PortraitClip { character: name.into(), role: PortraitRole::Base, hide_when_no_speech: hide }),
    };
    assert!(history.execute(&mut project, command(" ", true)).is_err());
    history.execute(&mut project, command("A", false)).unwrap();
    history.execute(&mut project, command("A", true)).unwrap();
    let saved: Project = serde_json::from_value(serde_json::to_value(&project).unwrap()).unwrap();
    assert!(crate::portrait_timeline::resolve(&saved).unwrap().tracks[0].clips[0].hidden);
    history.undo(&mut project).unwrap();
    assert!(!crate::portrait_timeline::resolve(&project).unwrap().tracks[0].clips[0].hidden);
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].portrait.is_none());
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "A");
    let expression = |hide| EditCommand::SetPortrait {
        clip_id: 100,
        portrait: Some(PortraitClip { character: "B".into(), role: PortraitRole::Expression, hide_when_no_speech: hide }),
    };
    assert!(history.execute(&mut project, expression(true)).is_err());
    history.execute(&mut project, expression(false)).unwrap();
    assert!(project.tracks[0].clips[0].is_expression());
    history.undo(&mut project).unwrap();
    assert!(!project.tracks[0].clips[0].is_expression());
    assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "A");
}

#[test]
fn clip_hidden_and_remark_default_legacy_and_history() {
    let legacy: Clip = serde_json::from_str(
        r#"{"id":1,"name":"old","start_frame":0,"duration_frames":10,"source":null,"kind":"video"}"#,
    )
    .unwrap();
    assert!(!legacy.hidden);
    assert!(legacy.remark.is_empty());
    let encoded = serde_json::to_value(&legacy).unwrap();
    assert!(!encoded.as_object().unwrap().contains_key("hidden"));
    assert!(!encoded.as_object().unwrap().contains_key("remark"));

    let mut project = Project::sample();
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipHidden {
        clip_id: 100, hidden: true,
    }).unwrap();
    history.execute(&mut project, EditCommand::SetClipRemark {
        clip_id: 100, remark: "note".into(),
    }).unwrap();
    assert!(project.tracks[0].clips[0].hidden);
    assert_eq!(project.tracks[0].clips[0].remark, "note");
    history.undo(&mut project).unwrap();
    history.undo(&mut project).unwrap();
    assert!(!project.tracks[0].clips[0].hidden);
    assert!(project.tracks[0].clips[0].remark.is_empty());
    history.redo(&mut project).unwrap();
    history.redo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].hidden);
    assert_eq!(project.tracks[0].clips[0].remark, "note");
}

#[test]
fn caption_only_edits_refit_automatic_text_and_undo_preserves_manual_sizes() {
    let mut project = Project::sample();
    let (w, h) = (project.width, project.height);
    let caption = &mut project.tracks[0].clips[0];
    caption.kind = ClipKind::Text;
    caption.name = "短い".into();
    crate::caption_layout::style_dialogue(caption, w, h);
    let id = caption.id;
    let initial = caption.text_style.clone();
    let long = "長い字幕です。".repeat(100);
    let edit = |change| EditCommand::ReplaceItemFields { changes: vec![(id, change)] };
    let mut history = History::default();
    history.execute(&mut project, edit(ItemReplacement::Text(long.clone()))).unwrap();
    let small = project.tracks[0].clips[0].text_style.clone();
    assert!(small.as_ref().unwrap().font_size < initial.as_ref().unwrap().font_size);
    history.execute(&mut project, edit(ItemReplacement::RichText("短い".into(), vec![], true))).unwrap();
    assert_eq!(project.tracks[0].clips[0].text_style, initial);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].text_style, small);
    // A manually chosen size can coincide with the automatic size of the replacement.
    project.tracks[0].clips[0].text_style = initial.clone();
    history.execute(&mut project, edit(ItemReplacement::Text("短い".into()))).unwrap();
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].name, long);
    assert_eq!(project.tracks[0].clips[0].text_style, initial);
}

#[test]
fn batch_commands_are_atomic_and_undo_as_one_history_action() {
    let mut project = Project::sample();
    let id = project.tracks[0].clips[0].id;
    let mut history = History::default();

    history.execute(&mut project, EditCommand::Batch(vec![
        EditCommand::SetClipHidden { clip_id: id, hidden: true },
        EditCommand::Batch(vec![
            EditCommand::ReplaceItemFields { changes: vec![(id, ItemReplacement::Remark("first".into()))] },
            EditCommand::ReplaceItemFields { changes: vec![(id, ItemReplacement::Remark("batched".into()))] },
        ]),
    ])).unwrap();
    assert!(project.tracks[0].clips[0].hidden);
    assert_eq!(project.tracks[0].clips[0].remark, "batched");
    assert!(history.undo(&mut project).unwrap());
    assert!(!project.tracks[0].clips[0].hidden);
    assert!(project.tracks[0].clips[0].remark.is_empty());
    assert!(history.redo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].hidden);
    assert_eq!(project.tracks[0].clips[0].remark, "batched");

    let before = serde_json::to_value(&project).unwrap();
    assert!(history.execute(&mut project, EditCommand::Batch(vec![
        EditCommand::SetClipHidden { clip_id: id, hidden: false },
        EditCommand::Batch(vec![
            EditCommand::ReplaceItemFields { changes: vec![(id, ItemReplacement::Remark("temporary".into()))] },
            EditCommand::ReplaceItemFields { changes: vec![(u64::MAX, ItemReplacement::Remark("failure".into()))] },
        ]),
    ])).is_err());
    assert_eq!(serde_json::to_value(&project).unwrap(), before);
    assert!(history.can_undo());
}

#[test]
fn style_batches_validate_before_swapping_and_reverse_repeated_writes() {
    let mut p = Project::sample();
    p.tracks = vec![Track::empty_layer(1)];
    p.tracks[0].clips.push(clip(1, "字幕", 0, 30, ClipKind::Text));
    let style = |fill| EditCommand::SetTextStyle {
        clip_id: 1, style: Some(TextStyle { fill, ..Default::default() }),
    };
    let mut history = History::default();
    for invalid in [
        EditCommand::SetVoiceFace { clip_id: 1, face: None },
        EditCommand::SetTextStyle { clip_id: 2, style: None },
    ] {
        assert!(history.execute(&mut p, EditCommand::Batch(vec![style(12), invalid])).is_err());
        assert!(p.tracks[0].clips[0].text_style.is_none());
        assert!(!history.can_undo());
    }
    history.execute(&mut p, EditCommand::Batch(vec![style(12), style(34)])).unwrap();
    assert_eq!(p.tracks[0].clips[0].text_style.as_ref().unwrap().fill, 34);
    history.undo(&mut p).unwrap();
    assert!(p.tracks[0].clips[0].text_style.is_none());
    history.redo(&mut p).unwrap();
    assert_eq!(p.tracks[0].clips[0].text_style.as_ref().unwrap().fill, 34);
}

#[test]
fn portrait_character_replacement_is_undoable_and_validated() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[0].clips[0];
    clip.kind = ClipKind::Image;
    clip.source = Some("image.png".into());
    clip.portrait = Some(PortraitClip {
        character: "old".into(),
        role: PortraitRole::Expression,
        hide_when_no_speech: false,
    });
    let id = clip.id;
    let mut history = History::default();
    let edit = |character: &str| EditCommand::ReplaceItemFields {
        changes: vec![(id, ItemReplacement::PortraitCharacter(character.into()))],
    };

    history.execute(&mut project, edit("new")).unwrap();
    assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "new");
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "old");

    assert!(history.execute(&mut project, edit(" ")).is_err());
    project.tracks[0].clips[0].preview_locked = true;
    assert!(history.execute(&mut project, edit("locked")).is_err());
    assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "old");
}

#[test]
fn caption_review_is_independent_of_overlaps_and_undoable() {
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1)];
    project.tracks[0].clips = vec![
        clip(1, "字幕", 10, 30, ClipKind::Text),
        clip(2, "音声", 20, 20, ClipKind::Audio),
    ];
    let review = Review { stage: Stage::要確認, memo: "固有名詞".into(), source: "資料A".into() };
    let change = |id| (id, ItemReplacement::CaptionReview(Some(Box::new(review.clone()))));
    let mut history = History::default();
    assert!(history.execute(&mut project, EditCommand::ReplaceItemFields {
        changes: vec![change(1), change(2)],
    }).is_err());
    assert!(project.tracks[0].clips[0].review.is_none());
    history.execute(&mut project, EditCommand::ReplaceItemFields { changes: vec![change(1)] }).unwrap();
    assert_eq!(project.tracks[0].clips[0].review.as_deref(), Some(&review));
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].review.is_none());
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].review.as_deref(), Some(&review));
}

#[test]
fn interleaved_replacements_validate_before_writing_and_replay_in_order() {
    let mut project = Project::sample();
    project.tracks = vec![
        track(1, "A", TrackKind::Text, vec![clip(8, "first", 0, 10, ClipKind::Text)]),
        track(2, "B", TrackKind::Text, vec![clip(3, "second", 0, 10, ClipKind::Text)]),
    ];
    let mut history = History::default();
    let edit = |last| EditCommand::ReplaceItemFields { changes: vec![
        (3, ItemReplacement::Text("intermediate".into())),
        (8, ItemReplacement::Remark("note".into())),
        (3, last),
    ] };
    assert!(history.execute(&mut project, edit(ItemReplacement::Source("invalid".into()))).is_err());
    let values = |p: &Project| (p.tracks[0].clips[0].remark.clone(), p.tracks[1].clips[0].name.clone());
    let before = (String::new(), "second".to_string());
    assert_eq!(values(&project), before);
    history.execute(&mut project, edit(ItemReplacement::Text("final".into()))).unwrap();
    let after = ("note".to_string(), "final".to_string());
    assert_eq!(values(&project), after);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(values(&project), before);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(values(&project), after);
}

#[test]
fn item_text_replacement_is_atomic_and_undoable() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[0].clips[0];
    clip.kind = ClipKind::Text;
    clip.name = "before".into();
    clip.remark = "old note".into();
    let id = clip.id;
    let mut history = History::default();
    let command = |other_id| EditCommand::ReplaceItemFields {
        changes: vec![
            (id, ItemReplacement::RichText("after".into(), vec![], true)),
            (other_id, ItemReplacement::Remark("new note".into())),
        ],
    };
    let value = |project: &Project| {
        let clip = &project.tracks[0].clips[0];
        format!("{}/{}", clip.name, clip.remark)
    };
    assert!(history.execute(&mut project, command(u64::MAX)).is_err());
    assert_eq!(value(&project), "before/old note");
    assert!(!history.can_undo());
    history.execute(&mut project, command(id)).unwrap();
    assert_eq!(value(&project), "after/new note");
    assert!(project.tracks[0].clips[0].hidden);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(value(&project), "before/old note");
    assert!(!project.tracks[0].clips[0].hidden);
    assert!(!history.can_undo());
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(value(&project), "after/new note");
}

#[test]
fn animated_text_style_samples_and_round_trips_in_native_json() {
    let mut caption = clip(1, "caption", 0, 10, ClipKind::Text);
    caption.text_style = Some(TextStyle::default());
    caption.text_font_size_keyframes = vec![
        Keyframe { frame: 0, value: 20., interpolation: InterpolationMode::Linear },
        Keyframe { frame: 9, value: 40., interpolation: InterpolationMode::Linear },
    ];
    assert_eq!(caption.text_style_at(0).unwrap().font_size, 20);
    assert_eq!(caption.text_style_at(9).unwrap().font_size, 40);
    let encoded = serde_json::to_vec(&caption).unwrap();
    let decoded: Clip = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded.text_style_at(5).unwrap().font_size, 31);
    caption.text_font_size_keyframes[1].value = 640.;
    caption.text_line_height_keyframes = vec![Keyframe { frame: 0, value: 150., interpolation: InterpolationMode::Linear }];
    let style = caption.text_style_at(9).unwrap();
    assert_eq!((style.font_size, style.line_spacing), (640, 320));
}

#[test]
fn text_style_defaults_validates_and_round_trips_through_history() {
    let legacy: Clip = serde_json::from_str(
        r#"{"id":1,"name":"old","start_frame":0,"duration_frames":10,"source":null,"kind":"text"}"#,
    )
    .unwrap();
    assert_eq!(legacy.text_style, None);
    assert!(!serde_json::to_value(&legacy).unwrap().as_object().unwrap().contains_key("text_style"));
    let style = TextStyle { font_family: "源ノ角ゴシック JP".into(), font_size: 512,
        outline_width: 300, line_spacing: 400,
        outer_outline: Some(TextOuterOutline { width: 500, color_argb: 0x80ab_cdef }),
        drop_shadow: Some(TextDropShadow { x: -4096, y: 4096, blur: 250, color_argb: 0x9900_0000 }),
        ..Default::default() };
    assert_eq!(serde_json::from_value::<TextStyle>(serde_json::to_value(&style).unwrap()).unwrap(), style);
    let old: TextStyle = serde_json::from_str(r#"{"fill":65280}"#).unwrap();
    assert!(old.font_family.is_empty());
    assert!(serde_json::to_value(&old).unwrap().get("font_family").is_none());
    assert_eq!(old.fill, 0x00ff00);
    assert_eq!(old.fill_alpha, u8::MAX);
    assert!(!old.has_paint_layers());
    for field in ["outer_outline", "drop_shadow"] {
        assert!(serde_json::to_value(&old).unwrap().get(field).is_none());
    }
    assert!(serde_json::to_value(&old).unwrap().get("fill_alpha").is_none());
    assert!(!old.underline && !old.strikethrough);
    let styled = TextStyle { underline: true, strikethrough: true, ..Default::default() };
    let encoded = serde_json::to_value(&styled).unwrap();
    assert_eq!(encoded["underline"], true);
    assert_eq!(encoded["strikethrough"], true);
    let mut project = Project::sample();
    project.tracks[0].clips.push(clip(700, "caption", 0, 10, ClipKind::Text));
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetTextStyle {
        clip_id: 700, style: Some(style.clone()),
    }).unwrap();
    assert_eq!(project.tracks[0].clips.last().unwrap().text_style.as_ref(), Some(&style));
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips.last().unwrap().text_style, None);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips.last().unwrap().text_style.as_ref(), Some(&style));
    for style in [
        TextStyle { font_family: "x\nbook".into(), ..Default::default() },
        TextStyle { font_family: "a".repeat(257), ..Default::default() },
        TextStyle { font_size: 0, ..Default::default() },
        TextStyle { font_size: TextStyle::MAX_FONT_SIZE + 1, ..Default::default() },
        TextStyle { fill: 0x0100_0000, ..Default::default() },
        TextStyle { outline: 0x0100_0000, ..Default::default() },
        TextStyle { outline_width: TextStyle::MAX_OUTLINE + 1, ..Default::default() },
        TextStyle { outline_width: 1, shadow: Some(TextShadow::Normal), ..Default::default() },
        TextStyle { outer_outline: Some(TextOuterOutline { width: 0, ..Default::default() }), ..Default::default() },
        TextStyle { outer_outline: Some(TextOuterOutline { width: 501, ..Default::default() }), ..Default::default() },
        TextStyle { drop_shadow: Some(TextDropShadow { x: i16::MIN, ..Default::default() }), ..Default::default() },
        TextStyle { drop_shadow: Some(TextDropShadow { y: 4097, ..Default::default() }), ..Default::default() },
        TextStyle { drop_shadow: Some(TextDropShadow { blur: 251, ..Default::default() }), ..Default::default() },
        TextStyle { wrap_width: 100_001, ..Default::default() },
    ] {
        assert!(validate_clip(&Clip {
            text_style: Some(style),
            ..project.tracks[0].clips.last().unwrap().clone()
        }).is_err());
    }
    let mut non_text = clip(701, "media", 0, 10, ClipKind::Video);
    non_text.text_style = Some(style.clone());
    assert!(validate_clip(&non_text).is_err());
    assert!(project.execute(EditCommand::SetTextStyle { clip_id: 1, style: Some(style) }).is_err());
}

#[test]
fn animation_menu_creates_endpoints_and_freezes_value_in_one_undo_step() {
    let mut project = Project::sample();
    let mut history = History::default();
    let clip = &mut project.tracks[0].clips[0];
    clip.start_frame = 15;
    clip.duration_frames = 60;
    clip.rotation = 5.;
    let id = clip.id;
    let p = TransformProperty::Rotation;
    let edit = project.motion_edit(id, p, 15, Motion::Velocity, "2").unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.keyframe_value(id, p, 75), Some(125.));
    history.execute(&mut project, EditCommand::SetPropertyAnimation { clip_id: id, property: p, keys: vec![], base: Some(65.) }).unwrap();
    assert_eq!(project.value_at(id, p, 15), Some(65.));
    history.undo(&mut project).unwrap();
    assert_eq!(project.value_at(id, p, 45), Some(65.));
    history.undo(&mut project).unwrap();
    assert!(!project.clip_has_animation(id, p));
    assert_eq!(project.value_at(id, p, 45), Some(5.));
}

#[test]
fn bezier_and_random_keyframe_sampling_is_stable_across_save_and_seek() {
    let curve = InterpolationMode::Bezier([0., 0., 1., 0.]);
    assert_eq!(curve.value_at(0.5), 0.125);
    assert!(!InterpolationMode::Bezier([-0.1, 0., 1., 1.]).valid());
    let mut clip = clip(7, "text", 20, 40, ClipKind::Text);
    clip.position_x_keyframes = vec![
        Keyframe { frame: 20, value: 0., interpolation: InterpolationMode::Random(5., 123) },
        Keyframe { frame: 60, value: 100., interpolation: curve },
    ];
    let saved: Clip = serde_json::from_str(&serde_json::to_string(&clip).unwrap()).unwrap();
    assert_ne!(saved.value_at(TransformProperty::PositionX, 25), saved.value_at(TransformProperty::PositionX, 30));
    assert_eq!(saved.value_at(TransformProperty::PositionX, 22), clip.value_at(TransformProperty::PositionX, 22));
    assert!(!InterpolationMode::Random(-1., 123).valid());
}

#[test]
fn motion_edit_tracks_phase_and_restores_endpoint_on_undo() {
    let mut project = Project::sample();
    project.frame_rate_num = 30;
    project.frame_rate_den = 1;
    let property = TransformProperty::PositionX;
    let clip = &mut project.tracks[5].clips[0];
    let id = clip.id;
    let start = clip.start_frame;
    clip.position_x_keyframes = vec![
        Keyframe { frame: start, value: 10., interpolation: InterpolationMode::Linear },
        Keyframe { frame: start + 60, value: 50., interpolation: InterpolationMode::Linear },
    ];
    let mut history = History::default();
    let edit = project.motion_edit(id, property, start, Motion::Velocity, "-1.5").unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.value_at(id, property, start + 20), Some(-20.));
    assert_eq!(project.keyframe_value(id, property, start + 60), Some(-80.));
    history.undo(&mut project).unwrap();
    assert_eq!(project.keyframe_value(id, property, start + 60), Some(50.));
    assert_eq!(project.keyframe_segment(id, property, start), Some(InterpolationMode::Linear));
    let edit = project.motion_edit(id, property, start, Motion::Repeat, "0.4").unwrap();
    project.execute(edit).unwrap();
    let marker = project.tracks[5].clips[0].toggle_transform_frame(start + 3).unwrap();
    project.execute(marker).unwrap();
    for (offset, value) in [(0, 10.), (3, 30.), (6, 50.), (12, 10.), (18, 50.), (60, 50.)] {
        assert_eq!(project.value_at(id, property, start + offset), Some(value));
    }
    let edit = project.motion_edit(id, property, start, Motion::Repeat, "0").unwrap();
    project.execute(edit).unwrap();
    for (offset, value) in [(0, 50.), (1, 10.), (2, 50.)] {
        assert_eq!(project.value_at(id, property, start + offset), Some(value));
    }
    for (motion, text) in [(Motion::Repeat, "-1"), (Motion::Velocity, "2000"), (Motion::Repeat, "NaN")] {
        assert!(project.motion_edit(id, property, start, motion, text).and_then(|edit| project.execute(edit)).is_err());
        assert_eq!(project.keyframe_segment(id, property, start), Some(InterpolationMode::Repeat(0.)));
    }
}

#[test]
fn keyframe_interpolation_modes_use_exact_switch_frame() {
    let mut project = Project::sample();
    project.tracks[5].clips[0].scale_keyframes = vec![
        Keyframe { frame: 0, value: 0.0, interpolation: InterpolationMode::Step },
        Keyframe { frame: 10, value: 100.0, interpolation: InterpolationMode::Smoothstep },
        Keyframe { frame: 20, value: 0.0, interpolation: InterpolationMode::Linear },
    ];
    project.tracks[5].clips[0].rotation_keyframes = vec![
        Keyframe { frame: 0, value: 350.0, interpolation: InterpolationMode::Linear },
        Keyframe { frame: 10, value: 370.0, interpolation: InterpolationMode::Linear },
    ];
    assert_eq!(project.value_at(600, TransformProperty::Rotation, 5), Some(360.0));
    assert_eq!(project.value_at(600, TransformProperty::Rotation, 10), Some(370.0));
    let inverse = project.execute(EditCommand::SetKeyframe {
        clip_id: 600,
        property: TransformProperty::Rotation,
        frame: 10,
        value: Some(380.0),
    }).unwrap();
    assert_eq!(project.value_at(600, TransformProperty::Rotation, 5), Some(365.0));
    project.execute(inverse).unwrap();
    assert_eq!(project.value_at(600, TransformProperty::Rotation, 5), Some(360.0));
    assert_eq!(project.value_at(600, TransformProperty::Scale, 5), Some(0.0));
    assert_eq!(project.value_at(600, TransformProperty::Scale, 9), Some(0.0));
    assert_eq!(project.value_at(600, TransformProperty::Scale, 10), Some(100.0));
    assert_eq!(project.value_at(600, TransformProperty::Scale, 12), Some(89.6));
    assert_eq!(project.value_at(600, TransformProperty::Scale, 15), Some(50.0));
    let inverse = project.execute(EditCommand::SetKeyframeInterpolation {
        clip_id: 600,
        property: TransformProperty::Scale,
        frame: 0,
        interpolation: InterpolationMode::Linear,
        end_value: None,
    }).unwrap();
    assert_eq!(project.tracks[5].clips[0].scale_keyframes[0].interpolation, InterpolationMode::Linear);
    project.execute(inverse).unwrap();
    assert_eq!(project.tracks[5].clips[0].scale_keyframes[0].interpolation, InterpolationMode::Step);
    assert!(project.execute(EditCommand::SetKeyframeInterpolation {
        clip_id: 600,
        property: TransformProperty::Scale,
        frame: 1,
        interpolation: InterpolationMode::Step,
        end_value: None,
    }).is_err());
    assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 20), None);
    assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 9), None);
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetKeyframe {
        clip_id: 600, property: TransformProperty::Scale, frame: 0, value: None,
    }).unwrap();
    history.undo(&mut project).unwrap();
    assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 0), Some(InterpolationMode::Step));
    assert_eq!(project.value_at(600, TransformProperty::Scale, 9), Some(0.0));
    history.redo(&mut project).unwrap();
    assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 0), None);
}

#[test]
fn grouped_transform_preserves_each_targets_animation_and_undoes_atomically() {
    let mut project = Project::sample();
    project.tracks[5].clips[0].scale_keyframes = vec![
        Keyframe { frame: 0, value: 100., interpolation: InterpolationMode::Step },
    ];
    let mut static_clip = clip(601, "static", 0, 10, ClipKind::Image);
    static_clip.scale = 80.;
    project.tracks[5].clips.push(static_clip);
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetTransformGroup {
        property: TransformProperty::Scale,
        frame: 5,
        edits: vec![
            (600, PositionValue::Animated(Some(Keyframe {
                frame: 5, value: 125., interpolation: InterpolationMode::Step,
            }))),
            (601, PositionValue::Static(125.)),
        ],
    }).unwrap();
    assert_eq!(project.tracks[5].clips[0].scale_keyframes[1].value, 125.);
    assert_eq!(project.tracks[5].clips[1].scale, 125.);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].scale_keyframes, vec![
        Keyframe { frame: 0, value: 100., interpolation: InterpolationMode::Step },
    ]);
    assert_eq!(project.tracks[5].clips[1].scale, 80.);

    project.tracks[5].clips[1].transition = Some(InterpolationMode::Linear);
    assert!(project.execute(EditCommand::SetTransformGroup {
        property: TransformProperty::Scale,
        frame: 5,
        edits: vec![(600, PositionValue::Static(50.)), (601, PositionValue::Static(50.))],
    }).is_err());
    assert_eq!(project.tracks[5].clips[0].scale, 100.);
    assert_eq!(project.tracks[5].clips[1].scale, 80.);
    project.tracks[5].clips[1].transition = None;

    project.tracks[5].clips[1].preview_locked = true;
    assert!(project.execute(EditCommand::SetTransformGroup {
        property: TransformProperty::Scale,
        frame: 5,
        edits: vec![(600, PositionValue::Static(50.)), (601, PositionValue::Static(50.))],
    }).is_err());
    assert_eq!(project.tracks[5].clips[0].scale, 100.);
}

#[test]
fn changing_clip_length_keeps_its_start_and_rejects_invalid_ends() {
    let mut project = Project::sample();
    project.tracks[5].clips[0].start_frame = 5;
    let original = project.tracks[5].clips[0].duration_frames;
    let mut history = History::default();
    let trim = |duration_frames| EditCommand::TrimClip { track_id: 5, clip_id: 600, duration_frames };
    for invalid in [0, u64::MAX] {
        assert!(history.execute(&mut project, trim(invalid)).is_err());
        assert_eq!(project.tracks[5].clips[0].duration_frames, original);
        assert!(!history.can_undo());
    }
    history.execute(&mut project, trim(1)).unwrap();
    assert_eq!(project.tracks[5].clips[0].duration_frames, 1);
    assert_eq!(project.tracks[5].clips[0].start_frame, 5);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[5].clips[0].duration_frames, original);
}
#[test]
fn split_and_trim_validate_bounds_without_mutating() {
    let mut project = Project::sample();
    let before = project.tracks[5].clips[0].clone();
    assert!(project.execute(EditCommand::SplitClip {
        track_id: 5, clip_id: 600, frame: 0, right_id: 601,
    }).is_err());
    assert!(project.execute(EditCommand::SplitClip {
        track_id: 5, clip_id: 600, frame: 1, right_id: 600,
    }).is_err());
    assert!(project.execute(EditCommand::TrimClipStart {
        track_id: 5, clip_id: 600, start_frame: 733,
    }).is_err());
    assert_eq!(project.tracks[5].clips.len(), 1);
    assert_eq!(project.tracks[5].clips[0].start_frame, before.start_frame);
    assert_eq!(project.tracks[5].clips[0].duration_frames, before.duration_frames);

    let media = &mut project.tracks[5].clips[0];
    media.start_frame = 5;
    assert!(project.execute(EditCommand::TrimClipStart {
        track_id: 5, clip_id: 600, start_frame: 0,
    }).is_err());
    assert_eq!(project.tracks[5].clips[0].start_frame, 5);
}

#[test]
fn split_and_head_trim_preserve_source_offsets_through_history() {
    let mut project = Project::sample();
    project.tracks[5].clips[0].source_start_frame = 20;
    let effects = vec![ClipEffect::Gain { db: 2.0 }, ClipEffect::Gain { db: -3.0 }];
    project.tracks[5].clips[0].effects = effects.clone();
    project.tracks[5].clips[0].scale_keyframes = vec![Keyframe {
        frame: 100,
        value: 90.0,
        interpolation: InterpolationMode::Linear,
    }];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SplitClip {
        track_id: 5, clip_id: 600, frame: 100, right_id: 601,
    }).unwrap();
    assert_eq!(project.tracks[5].clips[1].source_start_frame, 120);
    assert_eq!(project.tracks[5].clips[1].scale_keyframes[0].frame, 100);
    assert_eq!(project.tracks[5].clips[1].effects, effects);
    assert_eq!(project.tracks[5].clips[1].effects.len(), 2);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips.len(), 1);
    assert_eq!(project.tracks[5].clips[0].source_start_frame, 20);
    assert_eq!(project.tracks[5].clips[0].effects.len(), 2);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[1].source_start_frame, 120);
    assert_eq!(project.tracks[5].clips[1].effects.len(), 2);
    history.execute(&mut project, EditCommand::TrimClipStart {
        track_id: 5, clip_id: 600, start_frame: 10,
    }).unwrap();
    assert_eq!(project.tracks[5].clips[0].duration_frames, 90);
    assert_eq!(project.tracks[5].clips[0].source_start_frame, 30);
    assert_eq!(project.tracks[5].clips[1].start_frame, 100);
    assert_eq!(project.tracks[5].clips[1].source_start_frame, 120);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].source_start_frame, 20);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].source_start_frame, 30);
}

#[test]
fn animated_speed_split_and_head_trim_are_fractional_and_undoable() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[5].clips[0];
    clip.source = Some("voice.wav".into());
    clip.source_start_frame = 20;
    clip.speed_keyframes = vec![
        Keyframe { frame: 0, value: 100., interpolation: InterpolationMode::Linear },
        Keyframe { frame: 100, value: 200., interpolation: InterpolationMode::Linear },
    ];
    let original = clip.clone();
    let expected_offset = 62.5;
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SplitClip {
        track_id: 5, clip_id: 600, frame: 50, right_id: 601,
    }).unwrap();
    let right = &project.tracks[5].clips[1];
    assert_eq!(right.source_start_frame, original.source_start_frame);
    assert!((right.speed_offset - expected_offset).abs() < 1e-5);
    assert!((crate::speed::position(right, 10., 200.) - 98.).abs() < 1e-5);
    assert_eq!(right.speed_reverse, Some(crate::speed::reverse(&original)));
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].speed_offset, original.speed_offset);
    assert_eq!(project.tracks[5].clips[0].speed_reverse, original.speed_reverse);
    history.redo(&mut project).unwrap();
    let before_trim = project.tracks[5].clips[0].clone();
    history.execute(&mut project, EditCommand::TrimClipStart {
        track_id: 5, clip_id: 600, start_frame: 10,
    }).unwrap();
    assert_eq!(project.tracks[5].clips[0].source_start_frame, before_trim.source_start_frame);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].start_frame, before_trim.start_frame);
    assert_eq!(project.tracks[5].clips[0].speed_offset, before_trim.speed_offset);
    assert_eq!(project.tracks[5].clips[0].speed_reverse, before_trim.speed_reverse);
}

#[test]
fn layer_appearance_is_undoable_without_touching_other_characters_or_locked_poses() {
    let mut project = Project::sample();
    let mut poses: Vec<_> = ["a/open", "a/closed", "a/blink", "b/open", "a/locked", "a/keyed"]
        .into_iter().enumerate().map(|(i, path)| Clip { portrait: None, source: Some(path.to_owned()),
        ..clip(i as u64 + 1, path, i as u64, 1, ClipKind::Image) }).collect();
    poses[0].position_x = -220.;
    poses[0].position_y = 10.;
    poses[0].scale = 75.;
    poses[4].preview_locked = true;
    poses[5].scale_keyframes.push(Keyframe { frame: 0, value: 110., interpolation: InterpolationMode::Linear });
    project.tracks = vec![track(1, "poses", TrackKind::Video, poses)];
    let mut history = History::default();
    let command = project.appearance(1, false).unwrap();
    history.execute(&mut project, command).unwrap();
    for pose in &project.tracks[0].clips[1..3] {
        assert_eq!((pose.position_x, pose.position_y, pose.scale), (-220., 10., 75.));
    }
    assert!(project.tracks[0].clips[3..].iter().all(|pose| pose.scale == 100.));
    assert!(project.appearance(6, false).is_err());
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips[1..].iter().all(|pose| pose.scale == 100.));
}

#[test]
fn dialogue_appearance_limits_portraits_to_one_line_and_captions_to_one_speaker() {
    let mut project = Project::sample();
    project.tracks.clear();
    for (i, speaker) in ["A", "B", "A", "A"].into_iter().enumerate() {
        let id = i as u64 * 10 + 1;
        let make = |n, kind| Clip { portrait: None, group_id: Some(id), ..clip(id + n, speaker, id, 8, kind) };
        let voice = Clip { portrait: None, voice: Some(VoiceLine { source: Default::default(), character: speaker.into(), text: speaker.into(), spoken_text: speaker.into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(),
            tuning: None, speaker: 3, pronounce: None }),
        ..make(0, ClipKind::Audio) };
        let mut caption = make(1, ClipKind::Text);
        if i == 0 { caption.text_style = Some(TextStyle { font_size: 80, ..Default::default() }); }
        if i == 3 { caption.preview_locked = true; }
        let mut pose = make(2, ClipKind::Image);
        pose.duration_frames = 4;
        pose.source = Some("char/open.png".into());
        let mut blink = pose.clone();
        blink.id += 1;
        blink.start_frame += 4;
        if i == 0 { pose.position_x = 125.; }
        project.tracks.push(track(id, "audio", TrackKind::Audio, vec![voice]));
        project.tracks.push(track(id + 1, "text", TrackKind::Text, vec![caption]));
        project.tracks.push(track(id + 2, "face", TrackKind::Video, vec![pose, blink]));
    }
    let mut history = History::default();
    for source in [2, 3] {
        let change = project.appearance(source, true).unwrap();
        history.execute(&mut project, change).unwrap();
    }
    assert_eq!(project.tracks[7].clips[0].text_style.as_ref().unwrap().font_size, 80);
    assert!(project.tracks[4].clips[0].text_style.is_none());
    assert!(project.tracks[10].clips[0].text_style.is_none());
    assert_eq!(project.tracks[2].clips[1].position_x, 125.);
    assert_eq!(project.tracks[8].clips[1].position_x, 0.);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[2].clips[1].position_x, 0.);
    history.undo(&mut project).unwrap();
    assert!(project.tracks[7].clips[0].text_style.is_none());
    project.tracks[3].clips[0].group_id = Some(1);
    assert!(project.appearance(2, true).is_err());
}

#[test]
fn grouped_layer_change_is_atomic_and_undoable() {
    let mut project = Project::sample();
    project.tracks[0].clips[0].group_id = Some(7);
    project.tracks[5].clips[0].group_id = Some(7);
    let mut history = History::default();
    let top = project.tracks[0].id;
    let next = project.tracks[1].id;
    let positions = |p: &Project| [100, 600].map(|id|
        p.tracks.iter().position(|track| track.clips.iter().any(|clip| clip.id == id)).unwrap());
    assert!(history.execute(&mut project, EditCommand::MoveClipToTrack { clip_id: 600, track_id: top }).is_err());
    assert_eq!(positions(&project), [0, 5]);
    history.execute(&mut project, EditCommand::MoveClipToTrack { clip_id: 100, track_id: next }).unwrap();
    assert_eq!(positions(&project), [1, 6]);
    history.undo(&mut project).unwrap();
    assert_eq!(positions(&project), [0, 5]);
    history.redo(&mut project).unwrap();
    assert_eq!(positions(&project), [1, 6]);
}

#[test]
fn grouped_motion_keeps_relative_timing_and_undoes_across_tracks() {
    let mut project = Project::sample();
    project.tracks[0].clips[0].start_frame = 10;
    project.tracks[5].clips[0].start_frame = 2;
    project.tracks[5].clips[0].source_start_frame = 6;
    project.tracks[5].clips[0].rotation_keyframes = vec![Keyframe {
        frame: 5, value: 725.0, interpolation: InterpolationMode::Linear,
    }];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipGroups {
        groups: vec![(100, Some(1)), (600, Some(1))],
    }).unwrap();
    assert!(history.execute(&mut project, EditCommand::MoveClipGroup { clip_id: 100, start_frame: 0 }).is_err());
    assert_eq!(project.tracks[5].clips[0].start_frame, 2);
    history.execute(&mut project, EditCommand::MoveClipGroup { clip_id: 100, start_frame: 20 }).unwrap();
    assert_eq!(project.tracks[5].clips[0].start_frame, 12);
    assert_eq!(project.tracks[5].clips[0].source_start_frame, 6);
    assert_eq!(project.tracks[5].clips[0].rotation_keyframes[0].frame, 15);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].start_frame, 2);
    assert_eq!(project.tracks[5].clips[0].rotation_keyframes[0].frame, 5);
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips[0].start_frame, 12);
    assert_eq!(project.tracks[5].clips[0].rotation_keyframes[0].frame, 15);
}
#[test]
fn moving_clips_supports_independent_offsets_across_groups_and_history() {
    let mut project = Project::sample();
    project.tracks[0].clips[0].start_frame = 10;
    project.tracks[5].clips[0].start_frame = 20;
    project.tracks.push(track(99, "extra", TrackKind::Text, vec![clip(701, "extra", 30, 10, ClipKind::Text)]));
    project.tracks[0].clips[0].group_id = Some(1);
    project.tracks[5].clips[0].group_id = Some(2);
    project.tracks.last_mut().unwrap().clips[0].scale_keyframes = vec![Keyframe {
        frame: 35,
        value: 80.0,
        interpolation: InterpolationMode::Linear,
    }];
    project.tracks.last_mut().unwrap().clips[0].position_y_keyframes = vec![
        Keyframe { frame: 35, value: -10.0, interpolation: InterpolationMode::Linear },
        Keyframe { frame: 45, value: 10.0, interpolation: InterpolationMode::Smoothstep },
    ];
    assert_eq!(project.value_at(701, TransformProperty::PositionY, 40), Some(0.0));
    let mut history = History::default();
    history.execute(&mut project, EditCommand::MoveClips {
        moves: vec![(100, 50), (600, 5), (701, 100)],
    }).unwrap();
    assert_eq!(project.tracks[0].clips[0].start_frame, 50);
    assert_eq!(project.tracks[5].clips[0].start_frame, 5);
    assert_eq!(project.tracks.last().unwrap().clips[0].start_frame, 100);
    assert_eq!(project.tracks.last().unwrap().clips[0].scale_keyframes[0].frame, 105);
    assert_eq!(project.tracks.last().unwrap().clips[0].position_y_keyframes[0].frame, 105);
    assert_eq!(project.value_at(701, TransformProperty::PositionY, 110), Some(0.0));
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].start_frame, 10);
    assert_eq!(project.tracks[5].clips[0].start_frame, 20);
    assert_eq!(project.tracks.last().unwrap().clips[0].scale_keyframes[0].frame, 35);
    assert_eq!(project.tracks.last().unwrap().clips[0].position_y_keyframes[0].frame, 35);
    assert_eq!(project.value_at(701, TransformProperty::PositionY, 40), Some(0.0));
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks.last().unwrap().clips[0].scale_keyframes[0].frame, 105);
    assert_eq!(project.tracks.last().unwrap().clips[0].position_y_keyframes[0].frame, 105);
    assert_eq!(project.value_at(701, TransformProperty::PositionY, 110), Some(0.0));
}

#[test]
fn drag_clips_moves_adjacent_layers_and_keyframes_as_one_edit() {
    let mut project = Project::sample();
    let mut a = clip(1, "a", 10, 5, ClipKind::Text);
    a.position_x_keyframes.push(Keyframe { frame: 12, value: 4., interpolation: Default::default() });
    a.effects.push(ClipEffect::AnimatedOpacity { keys: [(10, 0.), (15, 100.)]
        .map(|(frame, value)| Keyframe { frame, value, interpolation: InterpolationMode::Linear }).into(), absolute: true });
    project.tracks = vec![
        track(11, "first", TrackKind::Mixed, vec![a]),
        track(12, "second", TrackKind::Mixed, vec![clip(2, "b", 30, 5, ClipKind::Text)]),
        Track::empty_layer(13),
    ];
    let drag = |layers| EditCommand::DragClips { moves: vec![(1, 15), (2, 35)], layers };
    let mut history = History::default();
    assert!(history.execute(&mut project, drag(-1)).is_err());
    assert!(history.execute(&mut project, drag(2)).is_err());
    assert_eq!(project.tracks[0].clips[0].start_frame, 10);
    history.execute(&mut project, drag(1)).unwrap();
    assert!(project.tracks[0].clips.is_empty());
    assert_eq!(project.tracks[1].clips[0].position_x_keyframes[0].frame, 17);
    let right = split_clip_right(&project.tracks[1].clips[0], 17, 3).unwrap();
    assert_eq!(sample_keys(right.effects[0].keys(), right.start_frame), 40.);
    assert_eq!(project.tracks[2].clips[0].id, 2);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 12);
    assert_eq!(project.tracks[0].clips[0].effects[0].keys()[0].frame, 10);
    assert_eq!(project.tracks[1].clips[0].start_frame, 30);
    assert!(project.tracks[2].clips.is_empty());
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[2].clips[0].start_frame, 35);
}

#[test]
fn move_preserves_request_order_and_rejects_ambiguous_ids_before_mutation() {
    let mut project = Project::sample();
    let first = project.tracks[0].clips[0].start_frame;
    let last = project.tracks[5].clips[0].start_frame;
    let moves = || EditCommand::MoveClips { moves: vec![(600, 40), (100, 60)] };
    let duplicate = project.tracks[5].clips[0].clone();
    project.tracks[0].clips.push(duplicate);
    assert!(project.execute(moves()).is_err());
    assert_eq!(project.tracks[0].clips[0].start_frame, first);
    assert_eq!(project.tracks[5].clips[0].start_frame, last);
    project.tracks[0].clips.pop();
    let EditCommand::MoveClips { moves } = project.execute(moves()).unwrap() else { panic!() };
    assert_eq!(moves, [(600, last), (100, first)]);
}

#[test]
fn moving_clips_rejects_invalid_targets_atomically() {
    let mut project = Project::sample();
    project.tracks[0].clips[0].start_frame = 10;
    project.tracks[5].clips[0].start_frame = 20;
    project.tracks[5].clips[0].scale_keyframes = vec![Keyframe {
        frame: u64::MAX,
        value: 80.0,
        interpolation: InterpolationMode::Linear,
    }];
    let before = project.clone();
    assert!(project.execute(EditCommand::MoveClips {
        moves: vec![(100, 50), (600, 21)],
    }).is_err());
    assert_eq!(project.tracks[0].clips[0].start_frame, before.tracks[0].clips[0].start_frame);
    assert_eq!(project.tracks[5].clips[0].start_frame, before.tracks[5].clips[0].start_frame);
    let frames = |clip: &Clip| clip.scale_keyframes.iter().map(|key| (key.frame, key.value, key.interpolation)).collect::<Vec<_>>();
    assert_eq!(frames(&project.tracks[5].clips[0]), frames(&before.tracks[5].clips[0]));
    assert!(project.execute(EditCommand::MoveClips {
        moves: vec![(100, 50), (100, 60)],
    }).is_err());
    assert!(project.execute(EditCommand::MoveClips {
        moves: vec![(100, 50), (999, 60)],
    }).is_err());
    assert_eq!(project.tracks[0].clips[0].start_frame, before.tracks[0].clips[0].start_frame);
}
#[test]
fn ripple_delete_moves_survivors_and_restores_all_clip_data_through_history() {
    let mut project = Project::sample();
    let survivor = &mut project.tracks[0].clips[0];
    survivor.start_frame = 20;
    survivor.group_id = Some(7);
    survivor.position_x_keyframes = vec![Keyframe {
        frame: 25,
        value: 42.0,
        interpolation: InterpolationMode::Smoothstep,
    }];
    let removed = &mut project.tracks[5].clips[0];
    removed.group_id = Some(7);
    removed.source_start_frame = 12;
    removed.remark = "preserve this metadata".into();
    removed.hidden = true;
    removed.scale_keyframes = vec![Keyframe {
        frame: 8,
        value: 75.0,
        interpolation: InterpolationMode::Step,
    }];

    assert!(project.execute(EditCommand::RippleDelete {
        clips: vec![(5, 600)],
        moves: vec![(600, 1), (100, 250)],
    }).is_err());
    assert_eq!(project.tracks[0].clips[0].start_frame, 20);
    assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 25);
    assert_eq!(project.tracks[5].clips[0].id, 600);

    assert!(project.execute(EditCommand::RippleDelete {
        clips: vec![(5, 600)],
        moves: vec![(100, 250), (101, u64::MAX)],
    }).is_err());
    assert_eq!(project.tracks[0].clips[0].start_frame, 20);
    assert_eq!(project.tracks[0].clips[1].start_frame, 181);
    assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 25);
    assert_eq!(project.tracks[5].clips[0].id, 600);

    let original_removed = project.tracks[5].clips[0].clone();
    let mut history = History::default();
    history.execute(&mut project, EditCommand::RippleDelete {
        clips: vec![(5, 600)],
        moves: vec![(100, 250)],
    }).unwrap();
    assert!(project.tracks[5].clips.is_empty());
    assert_eq!(project.tracks[0].clips[0].id, 101);
    assert_eq!(project.tracks[0].clips[1].id, 100);
    assert_eq!(project.tracks[0].clips[1].start_frame, 250);
    assert_eq!(project.tracks[0].clips[1].group_id, Some(7));
    assert_eq!(project.tracks[0].clips[1].position_x_keyframes[0].frame, 255);

    assert!(history.undo(&mut project).unwrap());
    let restored = &project.tracks[5].clips[0];
    assert_eq!(restored.id, original_removed.id);
    assert_eq!(restored.start_frame, original_removed.start_frame);
    assert_eq!(restored.source_start_frame, 12);
    assert_eq!(restored.remark, "preserve this metadata");
    assert!(restored.hidden);
    assert_eq!(restored.group_id, Some(7));
    assert_eq!(restored.scale_keyframes[0].frame, 8);
    assert_eq!(restored.scale_keyframes[0].value, 75.0);
    assert_eq!(restored.scale_keyframes[0].interpolation, InterpolationMode::Step);
    assert_eq!(project.tracks[0].clips[0].id, 100);
    assert_eq!(project.tracks[0].clips[0].start_frame, 20);
    assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 25);

    assert!(history.redo(&mut project).unwrap());
    assert!(project.tracks[5].clips.is_empty());
    assert_eq!(project.tracks[0].clips[1].start_frame, 250);
    assert_eq!(project.tracks[0].clips[1].position_x_keyframes[0].frame, 255);
}

#[test]
fn split_clips_grouped_parts_atomically_and_round_trip_history() {
    let mut project = Project::sample();
    project.tracks.truncate(6);
    project.tracks[0].clips[0].start_frame = 10;
    project.tracks[0].clips[0].duration_frames = 30;
    project.tracks[0].clips[0].group_id = Some(7);
    project.tracks[0].clips[1].start_frame = 25;
    project.tracks[0].clips[1].group_id = Some(7);
    project.tracks[5].clips[0].start_frame = 5;
    project.tracks[5].clips[0].duration_frames = 35;
    project.tracks[5].clips[0].kind = ClipKind::Audio;
    project.tracks[5].clips[0].source_start_frame = 12;
    project.tracks[5].clips[0].group_id = Some(7);
    project.tracks[5].clips[0].effects = vec![ClipEffect::Gain { db: 2.0 }];
    project.tracks[5].clips[0].scale_keyframes = vec![Keyframe {
        frame: 24,
        value: 90.0,
        interpolation: InterpolationMode::Smoothstep,
    }];
    let original_left = project.tracks[0].clips[0].clone();
    let original_audio = project.tracks[5].clips[0].clone();
    let selected = [100, 600].into_iter().collect();
    let (command, right_ids) = project.split_clips(20, Some(&selected)).unwrap().unwrap();
    assert_eq!(right_ids, vec![601, 602]);
    let mut invalid = command.clone();
    if let EditCommand::SplitClips { parts, .. } = &mut invalid {
        parts[1].2.duration_frames = 0;
    }
    let before_left = project.tracks[0].clips[0].duration_frames;
    let before_audio = project.tracks[5].clips[0].duration_frames;
    assert!(project.execute(invalid).is_err());
    assert_eq!(project.tracks[0].clips[0].duration_frames, before_left);
    assert_eq!(project.tracks[5].clips[0].duration_frames, before_audio);

    let mut history = History::default();
    history.execute(&mut project, command).unwrap();
    let right_audio = project.tracks[5].clips.iter().find(|clip| clip.id == 602).unwrap();
    assert_eq!(right_audio.source_start_frame, 27);
    assert_eq!(right_audio.effects, original_audio.effects);
    assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().scale_keyframes[0].frame, 24);
    assert_eq!(right_audio.scale_keyframes[0].frame, original_audio.scale_keyframes[0].frame);
    assert_eq!(right_audio.scale_keyframes[0].value, original_audio.scale_keyframes[0].value);
    assert_eq!(right_audio.scale_keyframes[0].interpolation, original_audio.scale_keyframes[0].interpolation);
    assert_eq!(right_audio.group_id, Some(8));
    assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 100).unwrap().group_id, Some(7));
    assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 101).unwrap().group_id, Some(8));
    assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().group_id, Some(7));
    assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 602).unwrap().start_frame, 20);

    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 100).unwrap().duration_frames, original_left.duration_frames);
    assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().source_start_frame, original_audio.source_start_frame);
    assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().scale_keyframes, original_audio.scale_keyframes);
    assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 101).unwrap().group_id, Some(7));
    assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == 601 || clip.id == 602));
    history.redo(&mut project).unwrap();
    assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 602).unwrap().group_id, Some(8));
}

#[test]
fn split_at_markers_uses_nearest_per_item_and_undoes_all_cuts_together() {
    let mut project = Project::sample();
    let mut item = clip(1, "test", 10, 30, ClipKind::Audio);
    item.source = Some("voice.wav".into());
    item.source_start_frame = 5;
    item.shared_keyframes = vec![15, 25];
    let mut second = item.clone();
    second.id = 2;
    second.shared_keyframes = vec![11, 23];
    project.tracks = vec![track(1, "A", TrackKind::Audio, vec![item]), track(2, "B", TrackKind::Audio, vec![second])];
    let mut history = History::default();
    let selected = BTreeSet::from([1, 2]);
    let (edit, _) = project.split_at_markers(&selected, Some(20)).unwrap().unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.tracks[0].clips[1].start_frame, 15);
    assert_eq!(project.tracks[1].clips[1].start_frame, 23);
    history.undo(&mut project).unwrap();
    let (edit, ids) = project.split_at_markers(&selected, None).unwrap().unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(ids.len(), 4);
    assert_eq!(project.tracks[0].clips.iter().map(|c| (c.start_frame, c.duration_frames, c.source_start_frame))
        .collect::<Vec<_>>(), [(10, 5, 5), (15, 10, 10), (25, 15, 20)]);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].shared_keyframes, [15, 25]);
    assert_eq!(project.tracks[1].clips.len(), 1);
}

#[test]
fn global_easing_uses_whole_item_time_and_preserves_raw_knots_on_edit_split_and_undo() {
    let mut project = Project::sample();
    let mut item = clip(1, "motion", 10, 40, ClipKind::Text);
    let property = TransformProperty::PositionX;
    let keys = [(10, 0.), (12, 80.), (50, 0.)].map(|(frame, value)| Keyframe {
        frame, value, interpolation: InterpolationMode::Linear,
    });
    item.position_x_keyframes = keys.to_vec();
    project.tracks[0].clips = vec![item];
    let mode = InterpolationMode::GlobalEasing(10005);
    let edit = project.animation_edit(1, property, 12, mode, None).unwrap();
    let undo = project.execute(edit).unwrap();
    // At t=.5, Quad_In gives .25, halfway between knots zero and one.
    assert_eq!(project.value_at(1, property, 30), Some(45.));
    assert!(project.value_at(1, property, 12).unwrap() < 1.);
    let clip = &project.tracks[0].clips[0];
    let right = split_clip_right(clip, 24, 2).unwrap();
    assert_eq!(right.value_at(property, 30), 45.);
    let add = clip.toggle_transform_frame(20).unwrap();
    let remove = project.execute(add).unwrap();
    assert_eq!(project.clip_keyframes(1, property).unwrap()[2].interpolation, mode);
    project.execute(remove).unwrap();
    project.execute(undo).unwrap();
    assert_eq!(project.clip_keyframes(1, property).unwrap(), keys);
}

#[test]
fn interpolation_bezier_keeps_timing_on_split_and_rejects_destructive_key_edits() {
    let mut project = Project::sample();
    let mut item = clip(1, "motion", 10, 30, ClipKind::Text);
    let mode = InterpolationMode::InterpolationBezier { x: 1., y: 1., controls: [0.2, 0.1, -0.2, -0.4] };
    let keys = vec![
        Keyframe { frame: 10, value: 10., interpolation: mode },
        Keyframe { frame: 12, value: 80., interpolation: InterpolationMode::Linear },
        Keyframe { frame: 40, value: 20., interpolation: InterpolationMode::Linear },
    ];
    item.position_x_keyframes = keys.clone();
    assert!(item.toggle_transform_frame(12).is_none());
    let right = split_clip_right(&item, 20, 2).unwrap();
    assert_eq!(right.value_at(TransformProperty::PositionX, 32), sample_keys(&keys, 32));
    project.tracks[0].clips = vec![item];
    let property = TransformProperty::PositionX;
    assert!(project.set_keyframe_value(1, property, 12, None).is_err());
    assert!(project.set_keyframe_value(1, property, 30, Some(2.)).is_err());
    let edit = project.animation_edit(1, property, 10, InterpolationMode::Step, None).unwrap();
    assert!(project.execute(edit).is_err());
    assert_eq!(project.tracks[0].clips[0].position_x_keyframes, keys);
    assert_eq!(project.set_keyframe_value(1, property, 12, Some(70.)).unwrap(), Some(80.));
}

#[test]
fn split_preserves_motion_with_off_range_anchors_and_partitions_markers() {
    let mut original = clip(1, "motion", 10, 30, ClipKind::Text);
    let keys = vec![
        Keyframe { frame: 10, value: 0., interpolation: InterpolationMode::Elastic(FadeMode::OutIn) },
        Keyframe { frame: 18, value: 80., interpolation: InterpolationMode::Smoothstep },
        Keyframe { frame: 20, value: 50., interpolation: InterpolationMode::Linear },
        Keyframe { frame: 25, value: 20., interpolation: InterpolationMode::Bezier([0.2, 0.8, 0.8, 0.1]) },
        Keyframe { frame: 39, value: 100., interpolation: InterpolationMode::Linear },
    ];
    original.position_x_keyframes = keys.clone();
    original.shared_keyframes = vec![12, 17, 20, 39];
    original.effects.push(ClipEffect::AnimatedOpacity { keys: keys.iter()
        .map(|key| Keyframe { value: key.value.min(100.), ..*key }).collect(), absolute: false }
        .with_options(true, "animated".into()));
    let left = split_clip_left(&original, 20);
    let right = split_clip_right(&original, 20, 2).unwrap();

    assert_eq!(left.position_x_keyframes.last().unwrap().frame, 20);
    assert_eq!(right.position_x_keyframes.first().unwrap().frame, 18);
    assert_eq!(left.shared_keyframes, vec![12, 17]);
    assert_eq!(right.shared_keyframes, vec![39]);
    assert_eq!(left.effects[0].keys().last().unwrap().frame, 20);
    assert_eq!(right.effects[0].keys().first().unwrap().frame, 18);
    for frame in 10..40 {
        let expected = sample_keys(&keys, frame);
        let actual = if frame < 20 { sample_keys(&left.position_x_keyframes, frame) }
            else { sample_keys(&right.position_x_keyframes, frame) };
        let actual_effect = if frame < 20 {
            sample_keys(left.effects[0].keys(), frame)
        } else {
            sample_keys(right.effects[0].keys(), frame)
        };
        assert!((actual - expected).abs() < 0.001, "frame {frame}: {actual} != {expected}");
        assert!((actual_effect - expected).abs() < 0.001, "effect at {frame}: {actual_effect} != {expected}");
    }
}

#[test]
fn split_clips_at_standalone_mouth_boundary_only_regroups_existing_frames() {
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1)];
    for (id, start, name, file) in [(1, 0, "Mouth closed", "closed.png"),
        (2, 5, "Mouth open", "open.png"), (3, 10, "Mouth closed", "closed.png")] {
        let mut pose = clip(id, name, start, 5, ClipKind::Image);
        pose.source = Some(file.into());
        pose.group_id = Some(7);
        project.tracks[0].clips.push(pose);
    }
    for frame in [0, 15] {
        assert!(project.split_clips(frame, None).unwrap().is_none());
    }
    assert!(project.split_clips(5, Some(&BTreeSet::new())).unwrap().is_none());
    let (edit, right) = project.split_clips(5, Some(&BTreeSet::from([1, 2, 3]))).unwrap().unwrap();
    assert_eq!(right, [2]);
    let groups = |p: &Project| p.tracks[0].clips.iter().map(|c| (c.id, c.group_id.unwrap())).collect::<Vec<_>>();
    let mut history = History::default();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(groups(&project), [(1, 7), (2, 8), (3, 8)]);
    assert!(project.split_clips(5, None).unwrap().is_none());
    history.undo(&mut project).unwrap();
    assert_eq!(groups(&project), [(1, 7), (2, 7), (3, 7)]);
    history.redo(&mut project).unwrap();
    assert_eq!(groups(&project), [(1, 7), (2, 8), (3, 8)]);
}

#[test]
fn split_clips_skips_items_touching_the_playhead() {
    let mut project = Project::sample();
    project.tracks[0].clips[0].start_frame = 0;
    project.tracks[0].clips[0].duration_frames = 20;
    project.tracks[0].clips[1].start_frame = 20;
    project.tracks[0].clips[1].duration_frames = 10;
    let selected = [100, 101].into_iter().collect();
    assert!(project.split_clips(20, Some(&selected)).unwrap().is_none());
}

#[test]
fn transition_style_round_trip_validation_and_undo_preserve_both_stacks() {
    let mut project = Project::sample();
    let mut item = clip(99, "fade", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_before_effects.push(ClipEffect::Invert);
    item.transition_after_effects.push(ClipEffect::Grayscale);
    let legacy = serde_json::to_value(&item).unwrap();
    assert!(legacy.get("transition_style").is_none());
    project.tracks[0].clips = vec![serde_json::from_value(legacy).unwrap()];
    let mut history = History::default();
    let change = |style| EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Expo(FadeMode::InOut), style,
    };
    for style in [
        TransitionStyle::ColorFade { color_argb: 0x80123456, hold: 100. },
        TransitionStyle::Push { angle: -100000. },
        TransitionStyle::Slide { angle: 75.5, target: TransitionSide::After },
        TransitionStyle::DoubleOpenDoor { angle: 100000., target: TransitionSide::After },
        TransitionStyle::DoubleSlideDoor { angle: -42.5, target: TransitionSide::Before },
        TransitionStyle::Slice { angle: 0., slices: 6., shift: 0., target: TransitionSide::Before,
            start: SliceStart::Left, direction: SliceDirection::Alternating },
        TransitionStyle::Flip { direction: TurnDirection::Down, fov: 56.738094, fit: 100., shadow: 50. },
        TransitionStyle::CubeRotation { direction: TurnDirection::Right, fov: 30., fit: 100., shadow: 50. },
        TransitionStyle::Swap { orbit: SwapOrbit::FullCircle, direction: TurnDirection::Right, radius: 100., fov: 56.738094 },
        TransitionStyle::RandomLine { vertical: false, lines: 4000., randomness: 100. },
        TransitionStyle::RuleImage { angle: 0., tolerance: 3., keep_aspect: true, fixed_scale: false, reversed: false },
        TransitionStyle::Switch,
        TransitionStyle::Overlay { target: TransitionSide::Before },
        TransitionStyle::GetUp { base: TurnDirection::Up, target: TransitionSide::After },
    ] {
        history.execute(&mut project, change(style)).unwrap();
        let item = &project.tracks[0].clips[0];
        let restored: Clip = serde_json::from_value(serde_json::to_value(item).unwrap()).unwrap();
        validate_clip(&restored).unwrap();
        assert_eq!(restored.transition_style, style);
        assert_eq!(restored.transition, Some(InterpolationMode::Expo(FadeMode::InOut)));
        assert_eq!(restored.transition_before_effects, [ClipEffect::Invert]);
        assert_eq!(restored.transition_after_effects, [ClipEffect::Grayscale]);
        history.undo(&mut project).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_style, TransitionStyle::Fade);
        assert_eq!(item.transition, Some(InterpolationMode::Linear));
    }
    for style in [
        TransitionStyle::ColorFade { color_argb: 0, hold: 100.01 },
        TransitionStyle::Push { angle: f32::NAN },
        TransitionStyle::Slide { angle: -100001., target: TransitionSide::Before },
        TransitionStyle::DoubleOpenDoor { angle: f32::INFINITY, target: TransitionSide::After },
        TransitionStyle::DoubleSlideDoor { angle: 100001., target: TransitionSide::Before },
        TransitionStyle::Slice { angle: 0., slices: 0., shift: 0., target: TransitionSide::Before,
            start: SliceStart::Left, direction: SliceDirection::Alternating },
        TransitionStyle::Slice { angle: 0., slices: 100.1, shift: 0., target: TransitionSide::Before,
            start: SliceStart::Left, direction: SliceDirection::Alternating },
        TransitionStyle::Slice { angle: 0., slices: 6., shift: -0.1, target: TransitionSide::Before,
            start: SliceStart::Left, direction: SliceDirection::Alternating },
        TransitionStyle::Flip { direction: TurnDirection::Left, fov: 179.91, fit: 100., shadow: 50. },
        TransitionStyle::CubeRotation { direction: TurnDirection::Right, fov: 30., fit: -0.1, shadow: 50. },
        TransitionStyle::Swap { orbit: SwapOrbit::HalfCircle, direction: TurnDirection::Down, radius: 100_000.1, fov: 56.738094 },
        TransitionStyle::Swap { orbit: SwapOrbit::FullCircle, direction: TurnDirection::Up, radius: 100., fov: 179.91 },
        TransitionStyle::RandomLine { vertical: true, lines: 0., randomness: 50. },
        TransitionStyle::RuleImage { angle: 0., tolerance: 450.1, keep_aspect: true, fixed_scale: false, reversed: false },
    ] {
        assert!(project.execute(change(style)).is_err());
    }
    let mut plain = clip(100, "image", 0, 30, ClipKind::Image);
    plain.transition_style = TransitionStyle::Push { angle: 0. };
    assert!(validate_clip(&plain).is_err());
}

#[test]
fn transition_angle_markers_move_and_survive_fade_undo() {
    let mut project = Project::sample();
    let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_style = TransitionStyle::Push { angle: 12. };
    project.tracks[0].clips = vec![item];
    let mut history = History::default();
    let keys = [40, 70].map(|frame| Keyframe {
        frame, value: frame as f32, interpolation: InterpolationMode::Linear,
    });
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: 99, property: TransformProperty::TransitionAngle, keys: keys.into(), base: None,
    }).unwrap();
    assert_eq!(project.tracks[0].clips[0].value_at(TransformProperty::TransitionAngle, 40), 40.);
    assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [40, 70]);

    history.execute(&mut project, EditCommand::MoveMarker { clip_id: 99, from: 40, to: 50 }).unwrap();
    assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [50, 70]);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [40, 70]);

    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
    }).unwrap();
    assert!(project.tracks[0].clips[0].transition_angle_keyframes.is_empty());
    assert!(project.tracks[0].clips[0].animation_frames().next().is_none());
    history.undo(&mut project).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_style, TransitionStyle::Push { angle: 12. });
    assert_eq!(item.animation_frames().collect::<Vec<_>>(), [40, 70]);
}
#[test]
fn flip_and_cube_transition_channels_round_trip_retime_split_and_style_undo() {
    let mut project = Project::sample();
    let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::SineInOut);
    item.transition_style = TransitionStyle::Flip {
        direction: TurnDirection::Right, fov: 56.738094, fit: 100., shadow: 50.,
    };
    let keys = [40, 70].map(|frame| Keyframe {
        frame, value: frame as f32, interpolation: InterpolationMode::Linear,
    });
    item.transition_fov_keyframes = keys.map(|k| Keyframe { value: 70., ..k }).into();
    item.transition_fit_keyframes = keys.map(|k| Keyframe { value: 80., ..k }).into();
    item.transition_shadow_keyframes = keys.map(|k| Keyframe { value: 30., ..k }).into();
    project.tracks[0].clips = vec![serde_json::from_slice(&serde_json::to_vec(&item).unwrap()).unwrap()];
    let mut history = History::default();
    let cube = TransitionStyle::CubeRotation {
        direction: TurnDirection::Up, fov: 30., fit: 100., shadow: 50.,
    };
    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::SineInOut, style: cube,
    }).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_fov_keyframes, item.transition_fov_keyframes);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_style, item.transition_style);

    let edit = project.timeline_video_edit([640, 360], [60, 1], 0xff00_0000, 48_000).unwrap().unwrap();
    project.execute(edit).unwrap();
    let clip = &project.tracks[0].clips[0];
    assert_eq!(clip.transition_fov_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [80, 140]);
    let right = split_clip_right(clip, 100, 1000).unwrap();
    assert_eq!(right.transition_fit_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [80, 140]);
    validate_clip(&right).unwrap();
    assert_eq!(right.transition_shadow_keyframes, clip.transition_shadow_keyframes);
}

#[test]
fn rule_image_transition_file_is_cleared_and_restored_by_style_undo() {
    let mut project = Project::sample();
    let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_style = TransitionStyle::RuleImage {
        angle: 0., tolerance: 3., keep_aspect: true, fixed_scale: false, reversed: false,
    };
    item.transition_rule_file = Some("rule.png".into());
    project.tracks[0].clips = vec![serde_json::from_slice(&serde_json::to_vec(&item).unwrap()).unwrap()];
    let mut history = History::default();

    let changed_flags = TransitionStyle::RuleImage {
        angle: 0., tolerance: 3., keep_aspect: false, fixed_scale: true, reversed: true,
    };
    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Linear, style: changed_flags,
    }).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_rule_file.as_deref(), Some("rule.png"));
    history.undo(&mut project).unwrap();

    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
    }).unwrap();
    assert!(project.tracks[0].clips[0].transition_rule_file.is_none());

    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_style, item.transition_style);
    assert_eq!(project.tracks[0].clips[0].transition_rule_file, item.transition_rule_file);
    history.redo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].transition_rule_file.is_none());
}

#[test]
fn swap_transition_radius_keys_retime_markers_and_style_undo() {
    let mut project = Project::sample();
    let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_style = TransitionStyle::CubeRotation {
        direction: TurnDirection::Right, fov: 56.738094, fit: 100., shadow: 50.,
    };
    let keys = |value| [40, 70].map(|frame| Keyframe {
        frame, value, interpolation: InterpolationMode::Linear,
    }).into();
    item.transition_fov_keyframes = keys(70.);
    item.transition_fit_keyframes = keys(80.);
    item.transition_shadow_keyframes = keys(30.);
    project.tracks[0].clips = vec![item];
    let mut history = History::default();

    let swap = TransitionStyle::Swap {
        orbit: SwapOrbit::HalfCircle, direction: TurnDirection::Left, radius: 100., fov: 56.738094,
    };
    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Linear, style: swap,
    }).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_fov_keyframes, keys(70.));
    assert!(item.transition_fit_keyframes.is_empty());
    assert!(item.transition_shadow_keyframes.is_empty());
    assert!(item.supports_property(TransformProperty::TransitionRadius));
    assert!(!item.supports_property(TransformProperty::TransitionFit));

    let radius_keys = [40, 70].map(|frame| Keyframe {
        frame, value: 500. + frame as f32, interpolation: InterpolationMode::Linear,
    });
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: 99, property: TransformProperty::TransitionRadius, keys: radius_keys.into(), base: None,
    }).unwrap();
    history.execute(&mut project, EditCommand::MoveMarker { clip_id: 99, from: 40, to: 50 }).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_radius_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [50, 70]);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_radius_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);

    let edit = project.timeline_video_edit([640, 360], [60, 1], 0xff00_0000, 48_000).unwrap().unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_radius_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [80, 140]);
    for value in [-0.1, 100_000.1, f32::NAN, f32::INFINITY] {
        assert!(project.execute(EditCommand::SetPropertyAnimation {
            clip_id: 99, property: TransformProperty::TransitionRadius,
            keys: vec![Keyframe { frame: 80, value, interpolation: InterpolationMode::Linear }],
            base: None,
        }).is_err());
    }

    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
    }).unwrap();
    assert!(project.tracks[0].clips[0].transition_radius_keyframes.is_empty());
    history.undo(&mut project).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_radius_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [80, 140]);
    assert!(item.transition_fit_keyframes.is_empty());
    assert!(item.transition_shadow_keyframes.is_empty());
    assert_eq!(item.transition_fov_keyframes.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), [(80, 70.), (140, 70.)]);
    validate_clip(item).unwrap();

    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_fov_keyframes, keys(70.));
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].transition_radius_keyframes.is_empty());
    history.undo(&mut project).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_style, TransitionStyle::CubeRotation {
        direction: TurnDirection::Right, fov: 56.738094, fit: 100., shadow: 50.,
    });
    assert!(item.transition_radius_keyframes.is_empty());
    assert_eq!(item.transition_fov_keyframes, keys(70.));
    assert_eq!(item.transition_fit_keyframes, keys(80.));
    assert_eq!(item.transition_shadow_keyframes, keys(30.));
    validate_clip(item).unwrap();
}

#[test]
fn transition_marker_move_undo_restores_all_shared_transition_channels() {
    let mut project = Project::sample();
    let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_style = TransitionStyle::Flip {
        direction: TurnDirection::Left, fov: 56.738094, fit: 100., shadow: 50.,
    };
    let keys = |value| [40, 70].map(|frame| Keyframe {
        frame, value, interpolation: InterpolationMode::Linear,
    }).into();
    item.transition_fov_keyframes = keys(30.);
    item.transition_fit_keyframes = keys(60.);
    item.transition_shadow_keyframes = keys(90.);
    project.tracks[0].clips = vec![item];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::MoveMarker { clip_id: 99, from: 40, to: 50 }).unwrap();
    assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [50, 70, 50, 70, 50, 70]);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].transition_fov_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);
    assert_eq!(project.tracks[0].clips[0].transition_fit_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);
    assert_eq!(project.tracks[0].clips[0].transition_shadow_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);
}

#[test]
fn shrink_rotate_fade_markers_are_restored_when_undoing_style_switch() {
    let mut project = Project::sample();
    let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_style = TransitionStyle::ShrinkRotate {
        angle: 360., fade_start: 50., target: TransitionSide::Before,
    };
    item.transition_fade_start_keyframes = vec![Keyframe {
        frame: 45, value: 25., interpolation: InterpolationMode::Linear,
    }];
    validate_clip(&item).unwrap();
    project.tracks[0].clips = vec![item];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
    }).unwrap();
    assert!(project.tracks[0].clips[0].transition_fade_start_keyframes.is_empty());
    history.undo(&mut project).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_style, TransitionStyle::ShrinkRotate {
        angle: 360., fade_start: 50., target: TransitionSide::Before,
    });
    assert_eq!(item.transition_fade_start_keyframes, [Keyframe {
        frame: 45, value: 25., interpolation: InterpolationMode::Linear,
    }]);
    assert_eq!(item.animation_frames().collect::<Vec<_>>(), [45]);
    validate_clip(item).unwrap();
}

#[test]
fn slice_transition_channels_restore_on_style_undo() {
    let mut project = Project::sample();
    let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_style = TransitionStyle::Slice {
        angle: 0., slices: 6., shift: 0., target: TransitionSide::Before,
        start: SliceStart::Center, direction: SliceDirection::Down,
    };
    project.tracks[0].clips = vec![item];
    let keys = |value| vec![Keyframe { frame: 45, value, interpolation: InterpolationMode::Linear }];
    let mut history = History::default();
    for (property, value) in [(TransformProperty::TransitionSlices, 12.), (TransformProperty::TransitionShift, 500.)] {
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: 99, property, keys: keys(value), base: None,
        }).unwrap();
    }
    history.execute(&mut project, EditCommand::SetClipTransition {
        clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
    }).unwrap();
    let item = &project.tracks[0].clips[0];
    assert!(item.transition_slices_keyframes.is_empty());
    assert!(item.transition_shift_keyframes.is_empty());
    history.undo(&mut project).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_slices_keyframes, keys(12.));
    assert_eq!(item.transition_shift_keyframes, keys(500.));
    assert_eq!(item.value_at(TransformProperty::TransitionSlices, 45), 12.);
    assert_eq!(item.value_at(TransformProperty::TransitionShift, 45), 500.);
    validate_clip(item).unwrap();
}

#[test]
fn transition_side_keys_survive_native_round_trip_retime_and_split() {
    let mut project = Project::sample();
    let mut item = clip(99, "fade", 30, 60, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    item.transition_style = TransitionStyle::Slice {
        angle: 30., slices: 6., shift: 0., target: TransitionSide::Before,
        start: SliceStart::Outside, direction: SliceDirection::Up,
    };
    let keys = [30, 45, 60, 75, 90].map(|frame| Keyframe {
        frame, value: frame as f32, interpolation: InterpolationMode::Linear,
    });
    item.transition_slices_keyframes = keys.map(|key| Keyframe { value: 6., ..key }).into();
    item.transition_shift_keyframes = keys.map(|key| Keyframe { value: 500., ..key }).into();
    item.transition_before_effects = vec![ClipEffect::AnimatedOpacity { keys: keys.into(), absolute: false }];
    item.transition_after_effects = vec![ClipEffect::AnimatedGaussianBlur { keys: keys.into(), hard_border: true }
        .with_options(false, "mask".into())];
    project.tracks[0].clips = vec![serde_json::from_slice(&serde_json::to_vec(&item).unwrap()).unwrap()];
    let edit = project.timeline_video_edit([640, 360], [60, 1], 0xff00_0000, 48_000).unwrap().unwrap();
    project.execute(edit).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_slices_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [60, 90, 120, 150, 180]);
    assert_eq!(item.transition_shift_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [60, 90, 120, 150, 180]);
    let right = split_clip_right(item, 130, 1000).unwrap();
    assert_eq!(right.transition_slices_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [120, 150, 180]);
    assert_eq!(right.transition_shift_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [120, 150, 180]);
    assert_eq!(right.transition_after_effects[0].remark(), "mask");
    assert!(!right.transition_after_effects[0].enabled());
    for stack in [&right.transition_before_effects, &right.transition_after_effects] {
        assert_eq!(stack[0].keys().iter().map(|k| k.frame).collect::<Vec<_>>(), [120, 150, 180]);
    }
}

#[test]
fn transition_effects_follow_shared_markers_moves_and_undo() {
    let mut project = Project::sample();
    let mut item = clip(99, "fade", 10, 20, ClipKind::Image);
    item.transition = Some(InterpolationMode::Linear);
    project.tracks[0].clips = vec![item];
    let mut history = History::default();
    for (side, end) in [(TransitionSide::Before, 80.), (TransitionSide::After, 40.)] {
        let keys = [(10, 0.), (30, end)].map(|(frame, value)| Keyframe {
            frame, value, interpolation: InterpolationMode::Linear,
        }).into();
        let effects = vec![ClipEffect::AnimatedOpacity { keys, absolute: false }];
        history.execute(&mut project, EditCommand::SetTransitionEffects { clip_id: 99, side, effects }).unwrap();
    }
    let marker = project.tracks[0].clips[0].toggle_transform_frame(20).unwrap();
    history.execute(&mut project, marker).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.transition_before_effects[0].keys()[1].value, 40.);
    assert_eq!(item.transition_after_effects[0].keys()[1].value, 20.);
    assert!(item.scale_keyframes.is_empty());
    validate_clip(item).unwrap();
    history.undo(&mut project).unwrap();
    let item = &mut project.tracks[0].clips[0];
    item.move_to(50);
    assert_eq!(item.animation_frames().collect::<Vec<_>>(), [50, 70, 50, 70]);
    history.undo(&mut project).unwrap();
    assert!(project.tracks[0].clips[0].transition_after_effects.is_empty());
    let invalid = EditCommand::SetTransitionEffects {
        clip_id: 99, side: TransitionSide::Before, effects: vec![ClipEffect::Gain { db: 1. }],
    };
    assert!(history.execute(&mut project, invalid).is_err());
    let item = &mut project.tracks[0].clips[0];
    assert_eq!(item.transition_before_effects[0].keys()[1].value, 80.);
    item.transition = None;
    assert!(validate_clip(item).is_err());
}

#[test]
fn blur_keys_keep_their_range_and_border_when_editing_shared_frames() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[0].clips[0];
    let start = clip.start_frame;
    clip.effects = vec![ClipEffect::AnimatedGaussianBlur {
        keys: vec![
            Keyframe { frame: start, value: 100., interpolation: InterpolationMode::Linear },
            Keyframe { frame: start + 10, value: 250., interpolation: InterpolationMode::Linear },
        ], hard_border: true,
    }.with_options(false, "note".into())];
    let edit = clip.toggle_transform_frame(start + 5).unwrap();
    let mut history = History::default();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.tracks[0].clips[0].effects[0].keys()[1].value, 175.);
    history.undo(&mut project).unwrap();
    let effect = &mut project.tracks[0].clips[0].effects[0];
    effect.remove_channel_key(0, 0);
    assert_eq!(effect, &ClipEffect::GaussianBlur { blur: 250., hard_border: true }.with_options(false, "note".into()));
}

#[test]
fn undo_restores_automatic_fill_not_a_fixed_width() {
    let mut project = Project::sample();
    let item = &mut project.tracks[0].clips[0];
    item.shape = Some(Shape::default());
    let id = item.id;
    let property = TransformProperty::StrokeThickness;
    for edit in [
        EditCommand::SetTransform { clip_id: Some(id), property, value: 5. },
        EditCommand::SetTransformGroup { property, frame: 0, edits: vec![(id, PositionValue::Static(5.))] },
        EditCommand::SetPropertyAnimation { clip_id: id, property, keys: vec![], base: Some(5.) },
    ] {
        let mut history = History::default();
        history.execute(&mut project, edit).unwrap();
        for _ in 0..2 {
            assert_eq!(project.tracks[0].clips[0].shape.unwrap().stroke_thickness, Some(5.));
            history.undo(&mut project).unwrap();
            assert_eq!(project.tracks[0].clips[0].shape.unwrap().stroke_thickness, None);
            history.redo(&mut project).unwrap();
        }
        history.undo(&mut project).unwrap();
    }
}

#[test]
fn audio_markers_sample_only_animated_sound_and_keep_writes_atomic() {
    let mut project = Project::sample();
    project.tracks[5].clips = vec![clip(600, "music", 10, 20, ClipKind::Audio)];
    let mut history = History::default();
    let edit = project.animation_edit(600, TransformProperty::Pan, 10, InterpolationMode::Linear, Some(-100.)).unwrap();
    history.execute(&mut project, edit).unwrap();
    let item = &mut project.tracks[5].clips[0];
    item.move_to(20);
    let marker = item.toggle_transform_frame(30).unwrap();
    history.execute(&mut project, marker).unwrap();
    assert_eq!(project.keyframe_value(600, TransformProperty::Pan, 30), Some(-50.));
    assert!(project.tracks[5].clips[0].volume_keyframes.is_empty());
    assert!(project.tracks[5].clips[0].scale_keyframes.is_empty());
    assert!(project.set_keyframe_value(600, TransformProperty::Pan, 30, Some(-101.)).is_err());
    assert!(project.set_keyframe_value(300, TransformProperty::Volume, 30, Some(50.)).is_err());
    history.undo(&mut project).unwrap();
    assert_eq!(project.keyframe_value(600, TransformProperty::Pan, 30), None);
    assert_eq!(project.value_at(600, TransformProperty::Pan, 40), Some(-100.));
}

#[test]
fn stroke_keys_follow_moves_and_marker_undo() {
    let mut project = Project::sample();
    let mut item = clip(99, "shape", 2, 10, ClipKind::Image);
    let prop = TransformProperty::StrokeThickness;
    assert!(item.check_property(prop).is_err());
    item.shape = Some(Shape { stroke_thickness: Some(0.), ..Default::default() });
    project.tracks[0].clips = vec![item];
    let mut history = History::default();
    let edit = project.animation_edit(99, prop, 2, InterpolationMode::Linear, Some(20.)).unwrap();
    history.execute(&mut project, edit).unwrap();
    let item = &mut project.tracks[0].clips[0];
    item.move_to(7);
    assert_eq!(item.value_at(prop, 12), 10.);
    let marker = item.toggle_transform_frame(12).unwrap();
    history.execute(&mut project, marker).unwrap();
    assert_eq!(project.keyframe_value(99, prop, 12), Some(10.));
    history.undo(&mut project).unwrap();
    assert_eq!(project.keyframe_value(99, prop, 12), None);
    assert_eq!(project.value_at(99, prop, 17), Some(20.));
}

#[test]
fn timeline_marker_moves_all_channels_without_crossing_neighbors() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[1].clips[0];
    clip.start_frame = 10;
    clip.duration_frames = 90;
    clip.shared_keyframes = vec![30, 60];
    let key = Keyframe { frame: 30, value: 4., interpolation: InterpolationMode::Linear };
    clip.position_x_keyframes = vec![key.clone()];
    let mut blur = ClipEffect::Blur { sigma: 4. };
    blur.set_channel(0, vec![Keyframe { frame: 20, ..key.clone() }, key]);
    clip.effects = vec![blur];
    let clip_id = clip.id;
    let mut history = History::default();
    let before = serde_json::to_value(&project).unwrap();
    for to in [10, 19, 20, 60, 65, 100] {
        assert!(history.execute(&mut project, EditCommand::MoveMarker { clip_id, from: 30, to }).is_err());
    }
    history.execute(&mut project, EditCommand::MoveMarker { clip_id, from: 30, to: 59 }).unwrap();
    let clip = &project.tracks[1].clips[0];
    assert_eq!(clip.shared_keyframes, [59, 60]);
    assert_eq!(clip.position_x_keyframes[0].frame, 59);
    assert_eq!(clip.effects[0].channel(0)[1].frame, 59);
    history.undo(&mut project).unwrap();
    assert_eq!(serde_json::to_value(&project).unwrap(), before);
}

#[test]
fn timeline_transform_frame_samples_values_and_restores_interpolation_in_one_undo() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[0].clips[0];
    clip.start_frame = 0;
    clip.duration_frames = 24;
    clip.position_x_keyframes = vec![
        Keyframe { frame: 0, value: 10.0, interpolation: InterpolationMode::Step },
        Keyframe { frame: 20, value: 60.0, interpolation: InterpolationMode::Linear },
    ];
    clip.effects.push(ClipEffect::AnimatedOpacity { keys: clip.position_x_keyframes.clone(), absolute: false }
        .with_options(false, "disabled".into()));
    assert!(clip.toggle_transform_frame(0).is_none());
    assert!(clip.toggle_transform_frame(24).is_none());
    let id = clip.id;
    let add = clip.toggle_transform_frame(8).unwrap();
    let mut history = History::default();
    history.execute(&mut project, add).unwrap();
    assert_eq!(project.keyframe_value(id, TransformProperty::PositionX, 8), Some(10.0));
    assert_eq!(project.value_at(id, TransformProperty::PositionX, 19), Some(10.0));
    assert_eq!(project.tracks[0].clips[0].shared_keyframes, [8]);
    assert_eq!(project.tracks[0].clips[0].effects[0].keys()[1].value, 10.);
    for property in [TransformProperty::Scale, TransformProperty::Rotation, TransformProperty::Opacity,
        TransformProperty::PositionY, TransformProperty::PositionZ] {
        assert_eq!(project.keyframe_value(id, property, 8), project.value_at(id, property, 8));
    }
    assert_eq!(project.keyframe_value(id, TransformProperty::TransitionAngle, 8), None);
    let remove = project.tracks[0].clips[0].toggle_transform_frame(8).unwrap();
    history.execute(&mut project, remove).unwrap();
    assert!(!project.tracks[0].clips[0].animation_frames().any(|frame| frame == 8));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.keyframe_segment(id, TransformProperty::PositionX, 8), Some(InterpolationMode::Step));
    assert!(history.undo(&mut project).unwrap());
    assert!(!project.tracks[0].clips[0].animation_frames().any(|frame| frame == 8));
}

#[test]
fn track_settings_default_legacy_validation_and_atomic_history() {
    let mut legacy = serde_json::to_value(Project::sample()).unwrap();
    legacy["tracks"][0].as_object_mut().unwrap().remove("color_argb");
    legacy["tracks"][0].as_object_mut().unwrap().remove("volume");
    let mut project: Project = serde_json::from_value(legacy).unwrap();
    assert_eq!(project.tracks[0].color_argb, DEFAULT_TRACK_COLOR);
    assert_eq!(project.tracks[0].volume, 100.0);
    assert_eq!(project.tracks[0].audio, TrackAudio::default());
    let encoded = serde_json::to_value(&project).unwrap();
    assert!(!encoded["tracks"][0].as_object().unwrap().contains_key("color_argb"));
    assert!(!encoded["tracks"][0].as_object().unwrap().contains_key("volume"));
    assert!(!encoded["tracks"][0].as_object().unwrap().contains_key("audio"));

    let mut scene = Project::sample();
    scene.tracks[0].volume = 10_000.0;
    project.additional_scenes.push(scene);
    assert!(project.validate().is_ok());
    project.additional_scenes[0].tracks[0].volume = f64::NAN;
    assert!(project.validate().is_err());
    project.additional_scenes.clear();

    let original = (project.tracks[0].name.clone(), project.tracks[0].color_argb, project.tracks[0].volume);
    let track_id = project.tracks[0].id;
    let mut history = History::default();
    for volume in [-0.1, 10_000.1, f64::INFINITY, f64::NAN] {
        assert!(history.execute(&mut project, EditCommand::SetTrackSettings {
            track_id,
            name: "invalid".into(),
            color_argb: 42,
            volume,
        }).is_err());
        assert_eq!((project.tracks[0].name.clone(), project.tracks[0].color_argb, project.tracks[0].volume), original);
        assert!(!history.can_undo());
    }
    history.execute(&mut project, EditCommand::SetTrackSettings {
        track_id,
        name: "renamed".into(),
        color_argb: 0xff12_3456,
        volume: 0.0,
    }).unwrap();
    assert_eq!(project.tracks[0].volume, 0.0);
    assert!(history.undo(&mut project).unwrap());
    let audio = TrackAudio { bass_db: 8., compressor_ratio: 4., duck_from: Some(2), ..Default::default() };
    history.execute(&mut project, EditCommand::SetTrackMixer { track_id, volume: 25., audio }).unwrap();
    assert_eq!(project.tracks[0].audio, audio);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].audio, TrackAudio::default());
    assert!(history.redo(&mut project).unwrap());
    assert_eq!((project.tracks[0].volume, project.tracks[0].audio), (25., audio));
    assert_eq!(project.tracks[0].name, original.0);
}

#[test]
fn bulk_track_layer_commands_are_atomic_and_undo_as_one() {
    let mut project = Project::sample();
    project.tracks[0].visible = false;
    project.tracks[0].muted = true;
    project.tracks[0].name = "custom".into();
    project.tracks[0].color_argb = 0xff12_3456;
    project.tracks[0].volume = 42.0;
    project.tracks[1].visible = true;
    let original_flags: Vec<_> = project.tracks.iter().map(|track| (track.id, track.visible, track.muted)).collect();
    let flags = project.tracks.iter().map(|track| (track.id, true, track.muted)).collect();
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetTrackFlagsMany(flags)).unwrap();
    assert!(project.tracks.iter().all(|track| track.visible));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks.iter().map(|track| (track.id, track.visible, track.muted)).collect::<Vec<_>>(), original_flags);

    let only = project.tracks.iter().map(|track| (track.id, track.id == 1, track.muted)).collect();
    history.execute(&mut project, EditCommand::SetTrackFlagsMany(only)).unwrap();
    assert!(project.tracks.iter().all(|track| track.visible == (track.id == 1)));
    assert!(project.tracks[0].muted);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks.iter().map(|track| (track.id, track.visible, track.muted)).collect::<Vec<_>>(), original_flags);

    let states = project.tracks.iter().map(|track| (
        track.id, String::new(), DEFAULT_TRACK_COLOR, 100.0, true, false,
    )).collect();
    history.execute(&mut project, EditCommand::SetTrackStateMany(states)).unwrap();
    assert!(project.tracks.iter().all(|track| track.name.is_empty()
        && track.color_argb == DEFAULT_TRACK_COLOR && track.volume == 100.0
        && track.visible && !track.muted));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].name, "custom");
    assert_eq!(project.tracks[0].color_argb, 0xff12_3456);
    assert_eq!(project.tracks[0].volume, 42.0);
    assert!(!project.tracks[0].visible);
    assert!(project.tracks[0].muted);
    assert!(project.tracks[1].visible);

    let before = project.tracks[0].name.clone();
    let id = project.tracks[0].id;
    assert!(history.execute(&mut project, EditCommand::SetTrackStateMany(vec![
        (id, "changed".into(), DEFAULT_TRACK_COLOR, 100.0, true, false),
        (u64::MAX, "invalid".into(), DEFAULT_TRACK_COLOR, 100.0, true, false),
    ])).is_err());
    assert_eq!(project.tracks[0].name, before);
    assert!(!history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].name, "custom");
}

#[test]
fn shape_dimensions_animate_and_cannot_become_special_shapes() {
    let mut project = Project::sample();
    let shape_clip = &mut project.tracks[0].clips[0];
    let id = shape_clip.id;
    shape_clip.shape = Some(Shape { width: 100., height: 80., ..Shape::default() });
    assert!(shape_clip.supports_dimensions());
    assert_eq!(shape_clip.geometry(), shape_clip.shape.as_ref());
    let keys = |a, b| vec![
        Keyframe { frame: 0, value: a, interpolation: InterpolationMode::Linear },
        Keyframe { frame: 10, value: b, interpolation: InterpolationMode::Linear },
    ];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: id,
        property: TransformProperty::ShapeWidth,
        keys: keys(100., 300.),
        base: None,
    }).unwrap();
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: id,
        property: TransformProperty::ShapeHeight,
        keys: keys(80., 180.),
        base: None,
    }).unwrap();
    let geometry = project.tracks[0].clips[0].geometry_at(5).unwrap();
    assert_eq!((geometry.width, geometry.height), (200., 130.));
    assert!(project.execute(EditCommand::SetClipShape {
        clip_id: id,
        shape: Shape { kind: ShapeKind::Background, ..Shape::default() },
    }).is_err());
    assert!(project.execute(EditCommand::SetClipShape {
        clip_id: id,
        shape: Shape { kind: ShapeKind::Line, ..Shape::default() },
    }).is_err());
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].height_keyframes.is_empty());
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].width_keyframes.is_empty());

    let mut mask_clip = clip(901, "mask", 0, 20, ClipKind::Image);
    mask_clip.layer_item = Some(LayerItem::Effect { mask: Shape::default(), invert: false, blur: 0. });
    assert!(mask_clip.supports_dimensions());
    assert_eq!(mask_clip.geometry(), match mask_clip.layer_item.as_ref().unwrap() {
        LayerItem::Effect { mask, .. } => Some(mask),
        _ => None,
    });

    let media = clip(900, "media", 0, 20, ClipKind::Video);
    let marker = media.toggle_transform_frame(5).unwrap();
    project.tracks[0].clips.push(media);
    project.execute(marker).unwrap();
    let media = project.tracks[0].clips.last().unwrap();
    assert!(media.width_keyframes.is_empty() && media.height_keyframes.is_empty());
    assert_eq!(TransformProperty::ShapeWidth.range(), 0.0..=8192.0);
    assert!(!TransformProperty::ShapeWidth.range().contains(&8192.1));
}

#[test]
fn fan_angle_animation_round_trips_through_transform_history_and_markers() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[0].clips[0];
    let id = clip.id;
    clip.shape = Some(Shape { kind: ShapeKind::Fan, ..Shape::default() });
    let keys = |a, b| vec![
        Keyframe { frame: 2, value: a, interpolation: InterpolationMode::Linear },
        Keyframe { frame: 12, value: b, interpolation: InterpolationMode::Linear },
    ];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: id, property: TransformProperty::CenterAngle, keys: keys(270., 90.), base: None,
    }).unwrap();
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: id, property: TransformProperty::CenterAngleBase, keys: keys(-100., 100.), base: None,
    }).unwrap();
    let fan = project.tracks[0].clips[0].geometry_at(7).unwrap();
    assert_eq!((fan.center_angle, fan.center_angle_base), (180., 0.));
    assert!(project.validate().is_ok());

    let clip = &project.tracks[0].clips[0];
    assert_eq!(clip.animation_frames().filter(|&frame| frame == 7).count(), 0);
    let marker = clip.toggle_transform_frame(7).unwrap();
    project.execute(marker).unwrap();
    assert_eq!(project.tracks[0].clips[0].center_angle_keyframes[1].frame, 7);
    assert_eq!(project.tracks[0].clips[0].center_angle_base_keyframes[1].frame, 7);

    let moved = project.tracks[0].clips[0].clone();
    let start = moved.start_frame + 1;
    assert!(moved.validate_move(start).is_ok());
    let mut moved = moved;
    moved.move_to(start);
    assert!(moved.center_angle_keyframes.iter().all(|key| key.frame >= start));
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].center_angle_base_keyframes.is_empty());
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].center_angle_keyframes.is_empty());

    let mut ordinary = super::clip(902, "ordinary", 0, 20, ClipKind::Image);
    ordinary.shape = Some(Shape::default());
    let marker = ordinary.toggle_transform_frame(5).unwrap();
    project.tracks[0].clips.push(ordinary);
    project.execute(marker).unwrap();
    let ordinary = project.tracks[0].clips.last().unwrap();
    assert!(ordinary.center_angle_keyframes.is_empty() && ordinary.center_angle_base_keyframes.is_empty());
}

#[test]
fn fan_angles_default_serialize_validate_and_block_shape_switches() {
    let default = Shape { kind: ShapeKind::Fan, ..Shape::default() };
    assert_eq!((default.center_angle, default.center_angle_base), (270., 0.));
    assert!(default.validate());
    let mut legacy = serde_json::to_value(default).unwrap();
    legacy.as_object_mut().unwrap().remove("center_angle");
    legacy.as_object_mut().unwrap().remove("center_angle_base");
    let legacy: Shape = serde_json::from_value(legacy).unwrap();
    assert_eq!((legacy.center_angle, legacy.center_angle_base), (270., 0.));

    let mut project = Project::sample();
    let clip = &mut project.tracks[0].clips[0];
    let id = clip.id;
    clip.shape = Some(default);
    clip.center_angle_keyframes = vec![
        Keyframe { frame: 1, value: 270., interpolation: InterpolationMode::Linear },
    ];
    assert!(project.validate().is_ok());
    assert!(project.execute(EditCommand::SetClipShape {
        clip_id: id, shape: Shape::default(),
    }).is_err());
    assert_eq!(project.tracks[0].clips[0].shape.unwrap().kind, ShapeKind::Fan);

    project.tracks[0].clips[0].center_angle_keyframes[0].value = 360.1;
    assert!(project.validate().is_err());
    assert_eq!(TransformProperty::CenterAngle.range(), 0.0..=360.0);
    assert_eq!(TransformProperty::CenterAngleBase.range(), -100.0..=100.0);
}

#[test]
fn line_animation_survives_split_move_and_undo() {
    use TransformProperty::{LineDashOffset, LineLengthRate, LineThickness};
    let mut project = Project::sample();
    let track = &mut project.tracks[0];
    let track_id = track.id;
    let mut line = clip(903, "line", 0, 20, ClipKind::Image);
    line.shape = Some(Shape { kind: ShapeKind::Line, ..Default::default() });
    let mut path = LinePath::default();
    path.points[1].channels[1] = [0, 10].map(|frame| Keyframe {
        frame, value: frame as f32 * 4., interpolation: InterpolationMode::Linear,
    }).to_vec();
    line.line_path = Some(Box::new(path));
    track.clips = vec![line];
    let mut history = History::default();
    for (property, start, end) in [
        (LineLengthRate, 0., 100.), (LineDashOffset, -50., 0.), (LineThickness, 2., 10.),
    ] {
        let keys = [(0, start), (10, end)].map(|(frame, value)| Keyframe {
            frame, value, interpolation: InterpolationMode::Linear,
        }).to_vec();
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: 903, property, keys, base: None,
        }).unwrap();
    }
    assert!(project.execute(EditCommand::SetClipShape { clip_id: 903, shape: Shape::default() }).is_err());
    let marker = project.tracks[0].clips[0].toggle_transform_frame(5).unwrap();
    history.execute(&mut project, marker).unwrap();
    history.execute(&mut project, EditCommand::SplitClip { track_id, clip_id: 903, frame: 5, right_id: 904 }).unwrap();
    history.execute(&mut project, EditCommand::MoveClips { moves: vec![(904, 20)] }).unwrap();
    let right = &project.tracks[0].clips[1];
    for property in [LineLengthRate, LineDashOffset, LineThickness] {
        assert!(right.keyframes(property).iter().any(|key| key.frame == 20));
    }
    let shape = right.geometry_at(20).unwrap();
    let point = &right.line_path.as_ref().unwrap().points[1];
    assert!(point.channels[1].iter().any(|k| k.frame == 20 && k.value == 20.));
    assert!((point.at(22)[1] - 28.).abs() < 1e-4);
    assert_eq!((shape.line_style.length_rate, shape.line_style.dash_offset, shape.line_thickness), (50., -25., 6.));
    project.validate().unwrap();
    for _ in 0..4 { assert!(history.undo(&mut project).unwrap()); }
    let line = &mut project.tracks[0].clips[0];
    assert!(line.line_thickness_keyframes.is_empty());
    line.line_length_rate_keyframes[0].value = -1.;
    assert!(project.validate().is_err());
}

#[test]
fn superformula_animation_round_trips_through_history_and_masks() {
    let mut project = Project::sample();
    let clip = &mut project.tracks[0].clips[0];
    let id = clip.id;
    clip.shape = Some(Shape { kind: ShapeKind::Superformula, ..Shape::default() });
    let mut history = History::default();
    let keys = |a, b| vec![
        Keyframe { frame: 2, value: a, interpolation: InterpolationMode::Linear },
        Keyframe { frame: 12, value: b, interpolation: InterpolationMode::Linear },
    ];
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: id, property: TransformProperty::SuperformulaM, keys: keys(2., 8.), base: None,
    }).unwrap();
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: id, property: TransformProperty::SuperformulaN, keys: keys(1., 4.), base: None,
    }).unwrap();
    let shape = project.tracks[0].clips[0].geometry_at(7).unwrap();
    assert_eq!((shape.superformula_m, shape.superformula_n), (5., 2.5));
    assert!(project.validate().is_ok());

    let marker = project.tracks[0].clips[0].toggle_transform_frame(7).unwrap();
    project.execute(marker).unwrap();
    let clip = &project.tracks[0].clips[0];
    assert_eq!(clip.superformula_m_keyframes[1].frame, 7);
    assert_eq!(clip.superformula_n_keyframes[1].frame, 7);
    assert!(project.execute(EditCommand::SetClipShape {
        clip_id: id, shape: Shape::default(),
    }).is_err());
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].superformula_n_keyframes.is_empty());
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].superformula_m_keyframes.is_empty());

    let mut mask = super::clip(903, "mask", 0, 20, ClipKind::Image);
    mask.layer_item = Some(LayerItem::Effect {
        mask: Shape { kind: ShapeKind::Superformula, ..Shape::default() }, invert: false, blur: 0.,
    });
    assert!(mask.supports_superformula());
    assert!(mask.supports_property(TransformProperty::SuperformulaM));

    let default = Shape { kind: ShapeKind::Superformula, ..Shape::default() };
    assert_eq!((default.superformula_m, default.superformula_n), (4., 2.5));
    assert!(default.validate());
    let mut legacy = serde_json::to_value(default).unwrap();
    legacy.as_object_mut().unwrap().remove("superformula_m");
    legacy.as_object_mut().unwrap().remove("superformula_n");
    let legacy: Shape = serde_json::from_value(legacy).unwrap();
    assert_eq!((legacy.superformula_m, legacy.superformula_n), (4., 2.5));

    project.execute(EditCommand::SetClipShape { clip_id: id, shape: Shape::default() }).unwrap();
    assert!(!Shape { superformula_m: 100.1, ..default }.validate());
    assert_eq!(TransformProperty::SuperformulaM.range(), 0.0..=100.0);
}

#[test]
fn z_animation_samples_splits_and_undoes_without_applying_to_audio() {
    let mut project = Project::sample();
    let track = &mut project.tracks[0];
    let track_id = track.id;
    let mut item = clip(990, "depth", 0, 20, ClipKind::Image);
    item.depth = ClipDepth { z: 7., ordered: true };
    track.clips = vec![item];
    let mut history = History::default();
    history.execute(&mut project, EditCommand::SetPropertyAnimation {
        clip_id: 990,
        property: TransformProperty::PositionZ,
        keys: vec![
            Keyframe { frame: 0, value: -100_000., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 10, value: 100_000., interpolation: InterpolationMode::Linear },
        ],
        base: None,
    }).unwrap();
    let item = &project.tracks[0].clips[0];
    assert_eq!(item.depth_at(5), ClipDepth { z: 0., ordered: true });
    assert_eq!(item.depth_at(20), ClipDepth { z: 100_000., ordered: true });
    assert!(project.execute(EditCommand::SetKeyframe {
        clip_id: 990, property: TransformProperty::PositionZ, frame: 11, value: Some(100_001.),
    }).is_err());

    history.execute(&mut project, EditCommand::SplitClip {
        track_id, clip_id: 990, frame: 5, right_id: 991,
    }).unwrap();
    assert_eq!(project.tracks[0].clips[1].value_at(TransformProperty::PositionZ, 5), 0.);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks[0].clips[0].z_keyframes.len(), 2);
    assert!(history.undo(&mut project).unwrap());
    assert!(project.tracks[0].clips[0].z_keyframes.is_empty());

    let mut audio = clip(992, "audio", 0, 20, ClipKind::Audio);
    audio.z_keyframes.push(Keyframe {
        frame: 1, value: 1., interpolation: InterpolationMode::Linear,
    });
    assert!(validate_clip(&audio).is_ok());
    assert!(audio.check_property(TransformProperty::PositionZ).is_ok());
}

#[test]
fn limiter_and_vibrato_validation_reject_unsupported_values() {
    let mut project = Project::sample();
    project.tracks[5].clips[0].kind = ClipKind::Audio;
    project.tracks[5].clips[0].effects = vec![
        ClipEffect::Limiter {
            ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 1.,
            min_amplitude_db: -120.,
        },
        ClipEffect::Vibrato { strength: 100., hz: 1., width_ms: 1000. },
    ];
    assert!(project.validate().is_ok());
    project.tracks[5].clips[0].effects[0] = ClipEffect::Limiter {
        ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 0.1,
        min_amplitude_db: -120.,
    };
    assert!(project.validate().is_err());
    project.tracks[5].clips[0].effects[0] = ClipEffect::Limiter {
        ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 1.,
        min_amplitude_db: -120.,
    };
    project.tracks[5].clips[0].effects[1] = ClipEffect::Vibrato {
        strength: 100., hz: 1., width_ms: 1000.1,
    };
    assert!(project.validate().is_err());
}
