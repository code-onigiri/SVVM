use super::*;

mod animation;
mod appearance;
mod cuts;
mod effects;
mod placement;
mod playback;
mod scenes;
mod tracks;

#[derive(Clone, Debug)]
pub enum ItemReplacement {
    PortraitCharacter(String),
    Text(String),
    RichText(String, Vec<TextDecoration>, bool),
    RestoreCaption(String, Vec<TextDecoration>, bool, Option<TextStyle>),
    Remark(String),
    PluginEffect(Option<crate::plugin::Effect>),
    Shape(Shape),
    Effect(usize, ClipEffect),
    Source(String),
    FaceSource(String),
    TransitionRuleFile(String),
    CaptionStyle(Option<TextStyle>),
    CaptionReview(Option<Box<Review>>),
    Timer(crate::timer::Timer),
    ImagePlacement { x: f32, y: f32, scale: f32 },
    ImageDisplay { hidden: bool, flip_horizontal: bool, clipping: bool, always_on_top: bool,
        fade: ClipFade, depth: ClipDepth, blend: crate::blend::Blend },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaTarget {
    Clip(u64),
    VoiceFace(u64),
    TransitionRule(u64),
    Effect(u64, usize),
}

#[derive(Clone, Debug)]
pub enum EditCommand {
    Batch(Vec<EditCommand>),
    DialoguePlacement {
        edit: Box<EditCommand>,
        durations: Vec<(u64, u64, u64)>,
    },
    SetTimelineVideo {
        size: [u32; 2],
        rate: [u32; 2],
        background: u32,
        audio_sample_rate: u32,
        retimed_tracks: Option<Vec<Track>>,
    },
    SetCamera(Option<CameraSettings>),
    SetPronunciation {
        pronunciation: BTreeMap<String, String>,
    },
    SetVoiceCharacters {
        characters: BTreeMap<String, VoiceProfile>,
    },
    SetClipGroups {
        groups: Vec<(u64, Option<u64>)>,
    },
    RippleDelete {
        clips: Vec<(u64, u64)>,
        moves: Vec<(u64, u64)>,
    },
    RestoreRippleDelete {
        clips: Vec<(u64, Clip)>,
        moves: Vec<(u64, u64)>,
    },
    MoveClips {
        moves: Vec<(u64, u64)>,
    },
    DragClips {
        moves: Vec<(u64, u64)>,
        layers: isize,
    },
    MoveClipGroup {
        clip_id: u64,
        start_frame: u64,
    },
    SetClipAudio {
        clip_id: u64,
        sound: ClipAudio,
    },
    SetClipEcho {
        clip_id: u64,
        echo: ClipEcho,
    },
    SetClipPlayback {
        clip_id: u64,
        playback: ClipPlayback,
    },
    SetAudioTrackIndex {
        clip_id: u64,
        index: usize,
    },
    ResizeSelection {
        layers: HashMap<u64, usize>,
        delta: i128,
        playback: Option<(u64, ClipPlayback, u64, ClipEcho)>,
    },
    SetClipSourceStart {
        clip_id: u64,
        source_start_frame: u64,
    },
    SetClipFade {
        clip_id: u64,
        fade: ClipFade,
    },
    SetClipTransition {
        clip_id: u64,
        transition: InterpolationMode,
        style: TransitionStyle,
    },
    SetTransitionKeyframes { clip_id: u64, property: TransformProperty, keys: Vec<Keyframe> },
    SetTransitionRuleFile { clip_id: u64, file: Option<String> },
    SetClipEffects {
        clip_id: u64,
        effects: Vec<ClipEffect>,
    },
    SetVoiceFace {
        clip_id: u64,
        face: Option<Box<VoiceFace>>,
    },
    SetTransitionEffects {
        clip_id: u64,
        side: TransitionSide,
        effects: Vec<ClipEffect>,
    },
    SetClipEffectsMany {
        side: TransitionSide,
        changes: Vec<(u64, Vec<ClipEffect>)>,
    },
    SetTextStyle {
        clip_id: u64,
        style: Option<TextStyle>,
    },
    RestoreAutoFill {
        edit: Box<EditCommand>,
        ids: Vec<u64>,
    },
    SetPropertyAnimation {
        clip_id: u64,
        property: TransformProperty,
        keys: Vec<Keyframe>,
        base: Option<f32>,
    },
    SetKeyframeInterpolation {
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
        interpolation: InterpolationMode,
        end_value: Option<f32>,
    },
    RestoreKeyframe {
        clip_id: u64,
        property: TransformProperty,
        keyframe: Keyframe,
    },
    SetClipItemColor {
        clip_id: u64,
        color: Option<u32>,
    },
    SetClipAlwaysOnTop {
        clip_id: u64,
        always_on_top: bool,
    },
    SetClipDepth {
        clip_id: u64,
        depth: ClipDepth,
    },
    SetClip3d {
        clip_id: u64,
        depth_test: bool,
        unlit: bool,
    },
    SetClipBlend {
        clip_id: u64,
        blend: crate::blend::Blend,
    },
    SetClipFlipHorizontal {
        clip_id: u64,
        flip_horizontal: bool,
    },
    SetClipClipping {
        clip_id: u64,
        clipping: bool,
    },
    SetClipShape {
        clip_id: u64,
        shape: Shape,
    },
    SetSpectrumSource { clip_id: u64, source: Option<String> },
    SetLinePath { clip_id: u64, path: Option<Box<LinePath>> },
    SetLayerItem { clip_id: u64, item: LayerItem },
    SetClipHidden {
        clip_id: u64,
        hidden: bool,
    },
    SetPortrait { clip_id: u64, portrait: Option<PortraitClip> },
    SetClipWaveform { clip_id: u64, enabled: bool },
    SetClipPreviewLocks { locks: Vec<(u64, bool)> },
    SetClipRemark {
        clip_id: u64,
        remark: String,
    },
    ReplaceItemFields {
        changes: Vec<(u64, ItemReplacement)>,
    },
    SetKeyframe {
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
        value: Option<f32>,
    },
    MoveMarker { clip_id: u64, from: u64, to: u64 },
    SetTransformFrame {
        clip_id: u64,
        frame: u64,
        shared: bool,
        values: [Option<(f32, InterpolationMode)>; TransformProperty::ALL.len()],
        effects: [Option<Vec<ClipEffect>>; 3],
    },
    MoveTracks {
        track_ids: BTreeSet<u64>,
        delta: isize,
    },
    RemoveTracks {
        track_ids: BTreeSet<u64>,
    },
    RestoreTracks {
        tracks: Vec<(usize, Track)>,
    },
    InsertTracks {
        index: usize,
        tracks: Vec<Track>,
    },
    PasteLayers {
        index: usize,
        layers: Vec<Vec<Clip>>,
    },
    UndoPasteLayers {
        index: usize,
        reused: usize,
        track_ids: Vec<u64>,
    },
    RestorePasteLayers {
        index: usize,
        reused: Vec<Vec<Clip>>,
        inserted: Vec<Track>,
    },
    SetTrackFlags {
        track_id: u64,
        visible: bool,
        muted: bool,
    },
    SetTrackFlagsMany(Vec<(u64, bool, bool)>),
    SetTrackStateMany(Vec<(u64, String, u32, f64, bool, bool)>),
    SetTrackSettings {
        track_id: u64,
        name: String,
        color_argb: u32,
        volume: f64,
    },
    RenameScene { index: usize, title: String },
    SetTrackMixer { track_id: u64, volume: f64, audio: TrackAudio },
    SwapScenes { left: usize },
    InsertSceneTemplate { index: usize, scenes: Vec<Project> },
    RemoveSceneTemplate { index: usize, count: usize },
    DeleteScene { index: usize, select: usize },
    RestoreScene { index: usize, active: usize, scene: Box<Project>, references: Vec<(usize, usize, usize, Clip)> },
    SetGrid(Option<crate::timeline_grid::Grid>),
    SetSceneReference { track_id: u64, clip_id: u64, owner: usize, target: usize },
    SetClipPosition {
        clip_id: u64,
        frame: u64,
        axes: [Option<PositionValue>; 2],
    },
    SetTransform {
        clip_id: Option<u64>,
        property: TransformProperty,
        value: f32,
    },
    SetTransformGroup {
        property: TransformProperty,
        frame: u64,
        edits: Vec<(u64, PositionValue)>,
    },
    AddTracks {
        tracks: Vec<Track>,
    },
    RemoveTracksAt {
        index: usize,
        track_ids: Vec<u64>,
    },
    AddClips {
        clips: Vec<(u64, Clip)>,
    },
    RemoveClips {
        clips: Vec<(u64, u64)>,
    },
    ReplaceClips {
        remove: Vec<(u64, u64)>,
        insert: Vec<(u64, Clip)>,
        moves: HashMap<u64, u64>,
    },
    AddClip {
        track_id: u64,
        clip: Clip,
    },
    RemoveClip {
        track_id: u64,
        clip_id: u64,
    },
    TrimClip {
        track_id: u64,
        clip_id: u64,
        duration_frames: u64,
    },
    SplitClip {
        track_id: u64,
        clip_id: u64,
        frame: u64,
        right_id: u64,
    },
    SplitClips {
        parts: Vec<(u64, Clip, Clip)>,
        group_changes: Vec<(u64, Option<u64>, Option<u64>)>,
        undo: bool,
    },
    TrimClipStart {
        track_id: u64,
        clip_id: u64,
        start_frame: u64,
    },
    RestoreTrimClipStart {
        track_id: u64,
        clip_id: u64,
        start_frame: u64,
        duration_frames: u64,
        source_start_frame: u64,
        speed_offset: f64,
        speed_reverse: Option<bool>,
    },
    RestoreSplit {
        track_id: u64,
        clip: Clip,
        frame: u64,
        right_id: u64,
    },
    MoveClipToTrack {
        clip_id: u64,
        track_id: u64,
    },
    ReplaceMediaSources {
        changes: Vec<(usize, MediaTarget, String)>,
    },
}

#[derive(Clone, Copy, Debug)]
pub enum PositionValue {
    Static(f32),
    Animated(Option<Keyframe>),
}

impl Project {
    // Only the outer batch needs a private working copy. Preserve nested inverse order.
    fn apply_batch(&mut self, commands: Vec<EditCommand>) -> Result<EditCommand, String> {
        let mut inverses = Vec::with_capacity(commands.len());
        for command in commands {
            inverses.push(match command {
                EditCommand::Batch(inner) => self.apply_batch(inner)?,
                edit => self.execute(edit)?,
            });
        }
        inverses.reverse();
        Ok(EditCommand::Batch(inverses))
    }

    pub fn execute(&mut self, command: EditCommand) -> Result<EditCommand, String> {
        match command {
            EditCommand::Batch(commands) => {
                if commands.is_empty() { return Ok(EditCommand::Batch(commands)); }
                if commands.iter().all(|edit| matches!(edit,
                    EditCommand::SetTextStyle { .. } | EditCommand::SetVoiceFace { .. }))
                {
                    let mut commands = commands;
                    self.swap_styles(&mut commands)?;
                    commands.reverse();
                    return Ok(EditCommand::Batch(commands));
                }
                let mut working = self.clone();
                let inverse = working.apply_batch(commands)?;
                *self = working;
                Ok(inverse)
            }

            EditCommand::SetTimelineVideo { size, rate, background, audio_sample_rate, retimed_tracks } =>
                self.apply_timeline_video(size, rate, background, audio_sample_rate, retimed_tracks),
            EditCommand::SetCamera(camera) => self.apply_camera(camera),
            EditCommand::SetPronunciation { pronunciation } => self.apply_pronunciation(pronunciation),
            EditCommand::SetVoiceCharacters { characters } => self.apply_voice_characters(characters),
            EditCommand::SetGrid(grid) => self.apply_grid(grid),
            EditCommand::InsertSceneTemplate { index, scenes } => self.apply_insert_scene_template(index, scenes),
            EditCommand::RemoveSceneTemplate { index, count } => self.apply_remove_scene_template(index, count),
            EditCommand::DeleteScene { index, select } => self.apply_delete_scene(index, select),
            EditCommand::RestoreScene { index, active, scene, references } =>
                self.apply_restore_scene(index, active, scene, references),
            EditCommand::SwapScenes { left } => self.apply_swap_scenes(left),
            EditCommand::RenameScene { index, title } => self.apply_rename_scene(index, title),
            EditCommand::SetSceneReference { track_id, clip_id, owner, target } =>
                self.apply_scene_reference(track_id, clip_id, owner, target),

            EditCommand::SetClipGroups { groups } => self.apply_clip_groups(groups),
            EditCommand::SetClipPreviewLocks { locks } => self.apply_clip_preview_locks(locks),
            EditCommand::MoveClips { moves } => {
                let moves = self.move_clips(&moves, 0)?;
                Ok(EditCommand::MoveClips { moves })
            }
            EditCommand::DragClips { moves, layers } => {
                let moves = self.move_clips(&moves, layers)?;
                Ok(EditCommand::DragClips { moves, layers: -layers })
            }
            EditCommand::RippleDelete { clips, moves } => self.apply_ripple_delete(clips, moves),
            EditCommand::RestoreRippleDelete { clips, moves } => self.apply_restore_ripple_delete(clips, moves),
            EditCommand::MoveClipGroup { clip_id, start_frame } => self.apply_move_clip_group(clip_id, start_frame),
            EditCommand::SetClipSourceStart { clip_id, source_start_frame } =>
                self.apply_clip_source_start(clip_id, source_start_frame),
            EditCommand::ResizeSelection { layers, delta, playback } =>
                self.apply_resize_selection(layers, delta, playback),
            EditCommand::DialoguePlacement { edit, durations } => self.apply_dialogue_placement(edit, durations),
            EditCommand::AddClips { clips } => self.apply_add_clips(clips),
            EditCommand::RemoveClips { clips } => self.apply_remove_clips(clips),
            EditCommand::ReplaceClips { remove, insert, moves } => self.apply_replace_clips(remove, insert, moves),
            EditCommand::AddClip { track_id, clip } => self.apply_add_clip(track_id, clip),
            EditCommand::RemoveClip { track_id, clip_id } => self.apply_remove_clip(track_id, clip_id),
            EditCommand::MoveClipToTrack { clip_id, track_id } => {
                let track_id = self.move_clip_to_track(clip_id, track_id)?;
                Ok(EditCommand::MoveClipToTrack { clip_id, track_id })
            }

            EditCommand::SetClipEcho { clip_id, echo } => self.apply_clip_echo(clip_id, echo),
            EditCommand::SetClipPlayback { clip_id, playback } => self.apply_clip_playback(clip_id, playback),
            EditCommand::SetAudioTrackIndex { clip_id, index } => self.apply_audio_track_index(clip_id, index),
            EditCommand::SetClipAudio { clip_id, sound } => self.apply_clip_audio(clip_id, sound),
            EditCommand::SetClipWaveform { clip_id, enabled } => self.apply_clip_waveform(clip_id, enabled),
            EditCommand::ReplaceMediaSources { changes } => playback::apply_media_source_changes(self, changes),

            EditCommand::SetClipEffects { clip_id, effects } => self.apply_clip_effects(clip_id, effects),
            mut edit @ (EditCommand::SetVoiceFace { .. } | EditCommand::SetTextStyle { .. }) => {
                self.swap_styles(std::slice::from_mut(&mut edit))?;
                Ok(edit)
            }
            EditCommand::SetTransitionEffects { clip_id, side, effects } =>
                self.apply_transition_effects(clip_id, side, effects),
            EditCommand::SetClipEffectsMany { side, changes } => self.apply_clip_effects_many(side, changes),
            EditCommand::SetClipFade { clip_id, fade } => self.apply_clip_fade(clip_id, fade),
            EditCommand::SetClipTransition { clip_id, transition, style } =>
                self.apply_clip_transition(clip_id, transition, style),
            EditCommand::SetTransitionRuleFile { clip_id, file } => self.apply_transition_rule_file(clip_id, file),
            EditCommand::SetTransitionKeyframes { clip_id, property, keys } =>
                self.apply_transition_keyframes(clip_id, property, keys),

            EditCommand::SetClipItemColor { clip_id, color } => self.apply_clip_item_color(clip_id, color),
            EditCommand::SetClipAlwaysOnTop { clip_id, always_on_top } =>
                self.apply_clip_always_on_top(clip_id, always_on_top),
            EditCommand::SetClipDepth { clip_id, depth } => self.apply_clip_depth(clip_id, depth),
            EditCommand::SetClip3d { clip_id, depth_test, unlit } => {
                let clip = self.drawable_mut(clip_id)?;
                if matches!(clip.kind, ClipKind::Audio) {
                    return Err("音声には3D描画を適用できません。".into());
                }
                Ok(EditCommand::SetClip3d {
                    clip_id,
                    depth_test: std::mem::replace(&mut clip.depth_test, depth_test),
                    unlit: std::mem::replace(&mut clip.unlit, unlit),
                })
            }
            EditCommand::SetClipBlend { clip_id, blend } => self.apply_clip_blend(clip_id, blend),
            EditCommand::SetClipFlipHorizontal { clip_id, flip_horizontal } =>
                self.apply_clip_flip_horizontal(clip_id, flip_horizontal),
            EditCommand::SetClipClipping { clip_id, clipping } => self.apply_clip_clipping(clip_id, clipping),
            EditCommand::SetSpectrumSource { clip_id, source } => self.apply_spectrum_source(clip_id, source),
            EditCommand::SetLinePath { clip_id, path } => self.apply_line_path(clip_id, path),
            EditCommand::SetClipShape { clip_id, shape } => self.apply_clip_shape(clip_id, shape),
            EditCommand::SetLayerItem { clip_id, item } => self.apply_layer_item(clip_id, item),
            EditCommand::SetClipHidden { clip_id, hidden } => self.apply_clip_hidden(clip_id, hidden),
            EditCommand::SetPortrait { clip_id, portrait } => self.apply_portrait(clip_id, portrait),
            EditCommand::SetClipRemark { clip_id, remark } => self.apply_clip_remark(clip_id, remark),
            EditCommand::ReplaceItemFields { changes } => self.apply_replace_item_fields(changes),

            EditCommand::RestoreAutoFill { edit, ids } => self.apply_restore_auto_fill(edit, ids),
            EditCommand::SetClipPosition { clip_id, frame, axes } => self.apply_clip_position(clip_id, frame, axes),
            EditCommand::SetKeyframe { clip_id, property, frame, value } =>
                self.apply_keyframe(clip_id, property, frame, value),
            EditCommand::MoveMarker { clip_id, from, to } => self.apply_move_marker(clip_id, from, to),
            EditCommand::SetTransformFrame { clip_id, frame, shared, values, effects } =>
                self.apply_transform_frame(clip_id, frame, shared, values, effects),
            EditCommand::RestoreKeyframe { clip_id, property, keyframe } =>
                self.apply_restore_keyframe(clip_id, property, keyframe),
            EditCommand::SetPropertyAnimation { clip_id, property, keys, base } =>
                self.apply_property_animation(clip_id, property, keys, base),
            EditCommand::SetKeyframeInterpolation { clip_id, property, frame, interpolation, end_value } =>
                self.apply_keyframe_interpolation(clip_id, property, frame, interpolation, end_value),
            EditCommand::SetTransform { clip_id, property, value } => self.apply_transform(clip_id, property, value),
            EditCommand::SetTransformGroup { property, frame, edits } =>
                self.apply_transform_group(property, frame, edits),

            EditCommand::SetTrackFlags { track_id, visible, muted } => self.apply_track_flags(track_id, visible, muted),
            EditCommand::SetTrackFlagsMany(flags) => self.apply_track_flags_many(flags),
            EditCommand::SetTrackSettings { track_id, name, color_argb, volume } =>
                self.apply_track_settings(track_id, name, color_argb, volume),
            EditCommand::SetTrackMixer { track_id, volume, audio } => self.apply_track_mixer(track_id, volume, audio),
            EditCommand::SetTrackStateMany(states) => self.apply_track_state_many(states),
            EditCommand::MoveTracks { track_ids, delta } => self.apply_move_tracks(track_ids, delta),
            EditCommand::RemoveTracks { track_ids } => self.apply_remove_tracks(track_ids),
            EditCommand::RestoreTracks { tracks } => self.apply_restore_tracks(tracks),
            EditCommand::AddTracks { tracks } => {
                // Generated dialogue, portraits and subtitles precede the editor's spare rows.
                self.execute(EditCommand::InsertTracks { index: self.used_layers(), tracks })
            }
            EditCommand::InsertTracks { index, tracks } => self.apply_insert_tracks(index, tracks),
            EditCommand::RemoveTracksAt { index, track_ids } => self.apply_remove_tracks_at(index, track_ids),
            EditCommand::PasteLayers { index, layers } => self.apply_paste_layers(index, layers),
            EditCommand::RestorePasteLayers { index, reused, inserted } =>
                self.apply_restore_paste_layers(index, reused, inserted),
            EditCommand::UndoPasteLayers { index, reused, track_ids } =>
                self.apply_undo_paste_layers(index, reused, track_ids),

            EditCommand::TrimClip { track_id, clip_id, duration_frames } =>
                self.apply_trim_clip(track_id, clip_id, duration_frames),
            EditCommand::SplitClips { parts, group_changes, undo } =>
                self.apply_split_clips(parts, group_changes, undo),
            EditCommand::SplitClip { track_id, clip_id, frame, right_id } =>
                self.apply_split_clip(track_id, clip_id, frame, right_id),
            EditCommand::RestoreSplit { track_id, clip, frame, right_id } =>
                self.apply_restore_split(track_id, clip, frame, right_id),
            EditCommand::TrimClipStart { track_id, clip_id, start_frame } =>
                self.apply_trim_clip_start(track_id, clip_id, start_frame),
            EditCommand::RestoreTrimClipStart {
                track_id, clip_id, start_frame, duration_frames, source_start_frame, speed_offset, speed_reverse,
            } =>
                self.apply_restore_trim_clip_start(
                    track_id, clip_id, start_frame, duration_frames, source_start_frame, speed_offset, speed_reverse,
                ),
        }
    }

    fn track_mut(&mut self, track_id: u64) -> Result<&mut Track, String> {
        self.tracks
            .iter_mut()
            .find(|track| track.id == track_id)
            .ok_or_else(|| format!("Track {track_id} not found"))
    }

    fn clip_mut(&mut self, track_id: u64, clip_id: u64) -> Result<&mut Clip, String> {
        self.track_mut(track_id)?
            .clips
            .iter_mut()
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found on track {track_id}"))
    }
}

impl crate::history::EditTarget for Project {
    type Command = EditCommand;

    fn scene(&self) -> usize { self.selected_timeline_index }

    fn select_scene(&mut self, scene: usize) -> bool {
        if !switch_project_scene(self, self.selected_timeline_index, scene) { return false; }
        self.selected_timeline_index = scene;
        true
    }

    fn apply(&mut self, command: EditCommand) -> Result<EditCommand, String> {
        self.execute(command)
    }

    fn prepare(&self, mut command: EditCommand) -> Result<EditCommand, String> {
        if let EditCommand::SetClipEffects { clip_id, effects } = &command
            && let Some(run) = portrait_run(self, *clip_id)
        {
            if effects.iter().any(|effect| effect.channels().iter().any(|keys| !keys.is_empty())) {
                return Err("立ち絵の各コマにキーフレームを設定するにはグループを解除してください".into());
            }
            command = EditCommand::SetClipEffectsMany {
                side: TransitionSide::Before,
                changes: run.iter().map(|pose| (pose.id, effects.clone())).collect(),
            };
        }
        Ok(command)
    }
}
