mod layers;

use std::collections::BTreeSet;
use crate::document::{Clip, ClipEcho, ClipPlayback, History, Project};
use std::rc::Rc;

use super::{ButtonAction, Gallery, INSPECTOR_LABEL_WIDTH, button_click_handler,
    button_key_handler, format_time, inspector_row, restart_playback_from_cursor, schedule_autosave, selected_clip_in_project};
use crate::document::{ClipKind, EditCommand};
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, Focusable, IntoElement, Subscription, Window, div, prelude::*, px};

pub(super) struct Edit {
    clip_id: u64,
    mode: Mode,
    field: Entity<TextInput>,
    _subscription: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode { SourceStart, TimelineStart, Duration, Layer }

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.field.read(cx).is_composing()
    }
}

fn direct_media(clip: &crate::document::Clip) -> bool {
    matches!(clip.kind, ClipKind::Audio | ClipKind::Video)
        && clip.source.is_some()
        && clip.scene_ref.is_none()
}

fn loopable(clip: &crate::document::Clip) -> bool {
    direct_media(clip) || clip.scene_ref.is_some()
}

fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.playback_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

pub(super) fn open(view: &mut Gallery, mode: Mode, window: &mut Window, cx: &mut Context<Gallery>) {
    let eligible = selected_clip_in_project(view).filter(|(_, clip)| match mode {
        Mode::SourceStart => clip.supports_source_start(),
        Mode::TimelineStart | Mode::Duration | Mode::Layer => true,
    });
    let Some((track_id, clip)) = eligible else { return };
    let clip_id = clip.id;
    let text = match mode {
        Mode::SourceStart => clip.source_start_frame.to_string(),
        Mode::TimelineStart => clip.start_frame.to_string(),
        Mode::Duration => clip.duration_frames.to_string(),
        Mode::Layer => view.project.tracks.iter().position(|track| track.id == track_id).unwrap().to_string(),
    };
    let input = cx.new(|cx| TextInput::new(text, view.theme, cx).right_aligned().with_height(22.).selected());
    let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
        TextInputEvent::Submit => commit(view, window, cx),
        TextInputEvent::Cancel => cancel(view, window, cx),
    });
    window.focus(&input.read(cx).focus_handle(cx));
    view.playback_edit = Some(Edit { clip_id, mode, field: input, _subscription: subscription });
    view.status = match mode {
        Mode::SourceStart | Mode::TimelineStart => "位置をフレーム数、秒（2.5s）、時刻（00:00:02.5）で入力",
        Mode::Duration => "選択中の長さをフレーム数、秒（2.5s）、時刻（00:00:02.5）で入力",
        Mode::Layer => "レイヤー番号を入力（0～999）",
    };
    view.editing = None;
    view.dialogue_menu_open = false;
    cx.notify();
}

pub(super) fn parse_frames(text: &str, rate_num: u32, rate_den: u32) -> Option<u64> {
    let text = if let Some(seconds) = text.strip_suffix(['s', 'S', '秒']) {
        if seconds.contains(':') { return None; }
        seconds.trim_end()
    } else if !text.contains([':', '.']) {
        return text.strip_suffix(['f', 'F']).unwrap_or(text).trim_end().parse().ok();
    } else { text };
    let (whole, fractional_ticks) = if let Some((whole, fraction)) = text.split_once('.') {
        if fraction.len() > 7 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let fraction_ticks = fraction.parse::<u32>().ok()? * 10_u32.pow(7 - fraction.len() as u32);
        (whole, fraction_ticks)
    } else {
        (text, 0)
    };
    let mut parts = whole.rsplit(':');
    let seconds = parts.next()?.parse::<u64>().ok()?;
    let minutes = parts.next().map(str::parse::<u64>).transpose().ok()?;
    let hours = parts.next().map(str::parse::<u64>).transpose().ok()?.unwrap_or_default();
    if parts.next().is_some() || minutes.is_some_and(|minutes| minutes >= 60 || seconds >= 60) {
        return None;
    }
    let ticks_per_sec = 10_000_000_u128;
    let ticks = (u128::from(hours) * 3600 + u128::from(minutes.unwrap_or_default()) * 60 + u128::from(seconds))
        * ticks_per_sec + u128::from(fractional_ticks);
    let divisor = ticks_per_sec * u128::from(rate_den);
    let rounded = ticks.checked_mul(u128::from(rate_num))?.checked_add(divisor / 2)? / divisor;
    u64::try_from(rounded).ok()
}

// ItemEditorViewModel adjusts the visible length only on an inspector edit.
// Loading a project or setting a raw playback parameter must not retime it.
fn speed_timing(clip: &Clip, speed: ClipPlayback, source_frames: Option<f64>) -> Result<(u64, u64), &'static str> {
    let old = clip.playback.percent.abs() as f64;
    let length = if speed.percent == 0. {
        clip.duration_frames
    } else {
        let original = if old == 0. { clip.duration_frames as f64 } else { clip.duration_frames as f64 * old / 100. };
        let frames = original / f64::from(speed.percent.abs()) * 100.;
        if frames >= u64::MAX as f64 { return Err("アイテムの長さが範囲外です。"); }
        if frames < 1. { 300 } else { frames as u64 }
    };
    let mut offset = clip.source_start_frame;
    if (clip.playback.percent < 0.) != (speed.percent < 0.) {
        let total = source_frames.ok_or("素材の長さを取得できません。読み込み後にもう一度お試しください。")?;
        // ItemEditorViewModel.EndEdit uses the resized length and previous speed.
        // A paused item has no consumed span; resume from its normal-speed extent
        // rather than mirroring offset zero to the exclusive end of the source.
        let source_span = if old == 0. { clip.duration_frames as f64 } else { length as f64 * old / 100. };
        offset = (total - offset as f64 - source_span).round().max(0.) as u64;
    }
    Ok((length, offset))
}

fn scene_speed_length(offset: u64, length: u64, source_frames: f64, speed: ClipPlayback) -> u64 {
    if !speed.looped && speed.percent != 0. {
        let available = (source_frames - offset as f64).max(0.);
        length.min((available / speed.rate()).ceil() as u64).max(1)
    } else { length }
}

fn separator_length(clip: &Clip, seconds: f64, fps: f64, speed: ClipPlayback, echo: ClipEcho) -> Option<u64> {
    if clip.playback.looped || clip.playback.rate() == 0. || speed.rate() == 0. || seconds <= 0. { return None; }
    let source = seconds * fps - clip.source_start_frame as f64;
    let dry = source / clip.playback.rate();
    let at_boundary = |frame: f64| clip.duration_frames.abs_diff(frame.round() as u64) <= 1;
    if !at_boundary(dry) && !(clip.playback.percent > 0. && at_boundary(dry + clip.echo.tail() * fps)) {
        return None;
    }
    // GetEchoLength uses the signed rate, while ResetLength divides by its magnitude.
    let frames = source / speed.rate() + echo.tail() * fps * f64::from(speed.percent.signum());
    let last_key = clip.shared_keyframes.last().copied().unwrap_or(clip.start_frame);
    Some((frames.round() as u64).max(last_key.saturating_sub(clip.start_frame).saturating_add(1)))
}

fn selected_runs<'a>(project: &'a Project, selected: &BTreeSet<u64>) -> Result<Vec<(usize, &'a [Clip])>, &'static str> {
    let runs: Vec<_> = project.tracks.iter().enumerate().flat_map(|(layer, track)| {
        track.clips.chunk_by(crate::regenerate::matching_poses)
            .filter(|run| selected.contains(&run[0].id))
            .map(move |run| (layer, run))
    }).collect();
    if runs.is_empty() || runs.iter().map(|(_, run)| run.len()).sum::<usize>() != selected.len()
        || runs.iter().any(|(_, run)| run.iter().any(|pose| !selected.contains(&pose.id))) {
        return Err("変更するアイテムを選択してください。");
    }
    Ok(runs)
}

fn run_duration(run: &[Clip]) -> u64 {
    let last = run.last().unwrap();
    last.start_frame - run[0].start_frame + last.duration_frames
}
fn key_length_floor(run: &[Clip]) -> u64 {
    let start = run[0].start_frame;
    run.iter().flat_map(|clip| clip.animation_frames()).max()
        .map_or(1, |frame| frame.saturating_sub(start).saturating_add(1))
}

fn resize(project: &mut Project, history: &History, selected: &BTreeSet<u64>, delta: i128,
    playback: Option<(u64, ClipPlayback, u64, ClipEcho)>) -> Result<EditCommand, &'static str> {
    let runs = selected_runs(project, selected)?;
    let shortest = runs.iter().map(|(_, run)| run_duration(run)).min().unwrap();
    let delta = delta.max(1 - i128::from(shortest));
    let targets = layers::destinations(project, selected, delta, &runs)?;
    let replacement = if runs.len() != selected.len() {
        let speed = playback.and_then(|(id, rate, ..)| runs.iter().find(|(_, run)| run[0].id == id)
            .map(|(_, run)| (&run[0], rate)));
        let mut remove = Vec::with_capacity(selected.len());
        let mut insert = Vec::with_capacity(selected.len());
        for ((layer, run), &(_, to)) in runs.iter().zip(&targets) {
            let start = run[0].start_frame;
            let old = run_duration(run);
            let length = (i128::from(old) + delta) as u64;
            let linked = speed.filter(|(audio, rate)| run.len() > 1 && audio.group_id == run[0].group_id
                && audio.playback.percent != rate.percent);
            let reverse = linked.is_some_and(|(audio, rate)| (audio.playback.percent < 0.) != (rate.percent < 0.));
            let mut previous = 0;
            for pose in *run {
                remove.push((project.tracks[*layer].id, pose.id));
                let boundary = pose.start_frame - start + pose.duration_frames;
                let end = if boundary == old { length } else if linked.is_some() {
                    // Round shared boundaries once; collapsed intervals disappear when speeding up.
                    ((u128::from(boundary) * u128::from(length) + u128::from(old / 2)) / u128::from(old)) as u64
                } else { boundary.min(length) };
                if previous == end { continue; }
                let mut clip = pose.clone();
                clip.start_frame = start + if reverse { length - end } else { previous };
                clip.duration_frames = end - previous;
                previous = end;
                if let Some((id, rate, offset, echo)) = playback && id == pose.id {
                    clip.playback = rate;
                    clip.source_start_frame = offset;
                    clip.echo = echo;
                }
                insert.push((to, clip));
            }
        }
        Some((remove, insert))
    } else { None };
    if let Some(last) = targets.iter().map(|&(_, layer)| layer).max() && last >= project.tracks.len() {
        project.ensure_layer_space(last - project.used_layers(), history);
    }
    if let Some((remove, insert)) = replacement {
        let insert = insert.into_iter().map(|(layer, clip)| {
            project.tracks.get(layer).map(|track| (track.id, clip)).ok_or("移動先のレイヤーがありません。")
        }).collect::<Result<_, _>>()?;
        return Ok(EditCommand::ReplaceClips { remove, insert, moves: Default::default() });
    }
    Ok(EditCommand::ResizeSelection { layers: targets.into_iter().collect(), delta, playback })
}

pub(super) fn inspector_command(view: &mut Gallery, command: EditCommand) -> Result<EditCommand, &'static str> {
    let id = match command {
        EditCommand::SetClipFade { .. } | EditCommand::SetClipDepth { .. } => return Ok(crate::document::display_command(&view.project, command)),
        EditCommand::SetClipPlayback { clip_id, .. } | EditCommand::TrimClip { clip_id, .. }
        | EditCommand::SetClipEcho { clip_id, .. } => clip_id,
        _ => return Ok(command),
    };
    let (_, clip) = selected_clip_in_project(view).filter(|(_, c)| c.id == id).ok_or("アイテムを選択してください。")?;
    let (length, playback) = match command {
        EditCommand::SetClipPlayback { playback, .. } => {
            let fps = f64::from(view.project.frame_rate_num) / f64::from(view.project.frame_rate_den);
            let scene_seconds = clip.scene_ref.and_then(|index| view.project.editor_timeline(index, view.active_scene_index))
                .map(|scene| crate::export_range::scene_frames(scene) as f64
                    * f64::from(scene.frame_rate_den) / f64::from(scene.frame_rate_num));
            let seconds = view.selected_media_duration(clip).or(scene_seconds);
            let (length, offset) = if clip.echo.tail() > 0. && playback.percent != clip.playback.percent
                && let Some(length) = seconds.and_then(|s| separator_length(clip, s, fps, playback, clip.echo))
            {
                (length, clip.source_start_frame)
            } else {
                let frames = seconds.map(|s| (s + clip.echo.tail() * f64::from(playback.percent) / 100.) * fps);
                let (length, offset) = speed_timing(clip, playback, frames)?;
                let length = frames.filter(|_| clip.scene_ref.is_some())
                    .map_or(length, |source_frames| scene_speed_length(offset, length, source_frames, playback));
                (length, offset)
            };
            (length, Some((id, playback, offset, clip.echo)))
        }
        EditCommand::SetClipEcho { echo, .. } => {
            let duration = if let Some(index) = clip.scene_ref {
                view.project.editor_timeline(index, view.active_scene_index).map(|scene|
                    crate::export_range::scene_frames(scene) as f64 * f64::from(scene.frame_rate_den) / f64::from(scene.frame_rate_num))
            } else { view.selected_media_duration(clip) };
            let fps = f64::from(view.project.frame_rate_num) / f64::from(view.project.frame_rate_den);
            if echo.tail() == clip.echo.tail() { return Ok(command); }
            let Some(length) = duration.and_then(|s| separator_length(clip, s, fps, clip.playback, echo)) else { return Ok(command); };
            (length, Some((id, clip.playback, clip.source_start_frame, echo)))
        }
        EditCommand::TrimClip { duration_frames, .. } => (duration_frames, None),
        _ => unreachable!(),
    };
    let delta = i128::from(length) - i128::from(clip.duration_frames);
    let selected = super::clip_selection::selected(view);
    resize(&mut view.project, &view.history, &selected, delta, playback)
}

fn apply(view: &mut Gallery, command: EditCommand, status: &'static str, cx: &mut Context<Gallery>) -> Result<(), String> {
    view.history.execute(&mut view.project, command)?;
    view.status = status;
    schedule_autosave(view, cx);
    restart_playback_from_cursor(view, cx);
    Ok(())
}
fn reset_duration(clip: &Clip, fps: f64, source_seconds: Option<f64>) -> Option<u64> {
    if fps <= 0. || !fps.is_finite() { return None; }
    let needs_source = direct_media(clip) || clip.scene_ref.is_some();
    let source_frames = match source_seconds {
        Some(seconds) => seconds * fps,
        None if needs_source => return None,
        None => 0.,
    };
    if !source_frames.is_finite() || source_frames < 0. { return None; }
    if source_frames == 0. || !crate::speed::animated(clip) && clip.playback.rate() == 0. { return Some(300); }
    let tail = clip.voice.as_ref().map_or(0., |v| f64::from(v.custom_tuning.additional_time
        .or_else(|| v.tuning?.additional_time).unwrap_or(0.3)));
    let frames = if crate::speed::animated(clip) {
        let Some(end) = crate::speed::exhausted(clip, source_frames) else {
            return Some(clip.speed_keyframes.last().map_or(300, |key|
                key.frame.saturating_sub(clip.start_frame).saturating_add(1)));
        };
        end + (tail + clip.echo.tail()) * fps
    } else {
        (source_frames - clip.source_start_frame as f64) / clip.playback.rate()
            + (tail + clip.echo.tail() * f64::from(clip.playback.percent.signum())) * fps
    };
    if !frames.is_finite() || frames >= u64::MAX as f64 { return None; }
    Some((frames.round() as u64).max(1))
}

pub(super) fn reset_length(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let selected = super::clip_selection::selected(view);
    let fps = f64::from(view.project.frame_rate_num) / f64::from(view.project.frame_rate_den);
    let result = reset_edit(&view.project, &selected, |clip| {
        let seconds = if let Some(index) = clip.scene_ref {
            view.project.editor_timeline(index, view.active_scene_index).map(|scene|
                crate::export_range::scene_frames(scene) as f64 * f64::from(scene.frame_rate_den) / f64::from(scene.frame_rate_num))
        } else if direct_media(clip) { view.selected_media_duration(clip) } else { None };
        reset_duration(clip, fps, seconds).ok_or("素材の長さを取得できません。")
    });
    match result {
        Ok(Some(plan)) => {
            if let Err(error) = apply_lengths(view, plan, "アイテムの長さをリセットしました", cx) {
                super::report_project_error(view, "長さをリセットできませんでした", error);
            }
        }
        Ok(None) => view.status = "すでに元の長さです",
        Err(error) => view.status = error,
    }
    cx.notify();
}

type ResetPlan = (Vec<(u64, u64)>, Vec<(usize, Clip)>);

fn apply_lengths(view: &mut Gallery, (remove, insert): ResetPlan, status: &'static str, cx: &mut Context<Gallery>) -> Result<(), String> {
    if let Some(last) = insert.iter().map(|(i, _)| *i).max() && last >= view.project.tracks.len() {
        view.project.ensure_layer_space(last - view.project.used_layers(), &view.history);
    }
    let insert = insert.into_iter().map(|(layer, clip)| view.project.tracks.get(layer)
        .map(|t| (t.id, clip)).ok_or("レイヤーが不足しています。")).collect::<Result<_, _>>()?;
    apply(view, EditCommand::ReplaceClips { remove, insert, moves: Default::default() }, status, cx)
}

fn reset_edit(project: &Project, selected: &BTreeSet<u64>, duration: impl Fn(&Clip) -> Result<u64, &'static str>)
    -> Result<Option<ResetPlan>, &'static str> {
    let runs = selected_runs(project, selected)?;
    let mut lengths = Vec::with_capacity(runs.len());
    let mut voices = std::collections::HashMap::new();
    for (_, run) in &runs {
        let first = &run[0];
        let length = duration(first)?.max(key_length_floor(run));
        if first.voice.is_some() && let Some(group) = first.group_id {
            voices.insert((group, first.start_frame, run_duration(run)), length);
        }
        lengths.push(length);
    }
    // A YMM VoiceItem has one duration for the audio, internal caption and generated poses.
    for ((_, run), length) in runs.iter().zip(&mut lengths) {
        let first = &run[0];
        if (first.is_caption() || first.single_dialogue || crate::regenerate::generated_pose(first))
            && let Some(id) = first.group_id
            && let Some(voice_length) = voices.get_mut(&(id, first.start_frame, run_duration(run))) {
            *voice_length = (*voice_length).max(key_length_floor(run));
            *length = *voice_length;
        }
    }
    for ((_, run), length) in runs.iter().zip(&mut lengths) {
        let first = &run[0];
        if let Some(id) = first.group_id && (first.voice.is_some() || first.is_caption() || first.single_dialogue || crate::regenerate::generated_pose(first))
            && let Some(&linked) = voices.get(&(id, first.start_frame, run_duration(run))) { *length = linked; }
    }
    let targets = layers::with_lengths(project, selected, &runs, lengths.iter().copied().map(Ok))?;
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    for (((layer, run), length), (_, to)) in runs.into_iter().zip(lengths).zip(targets) {
        if length == run_duration(run) && layer == to { continue; }
        let end = run[0].start_frame + length;
        for (i, clip) in run.iter().enumerate() {
            remove.push((project.tracks[layer].id, clip.id));
            if clip.start_frame >= end { continue; }
            let until = run.get(i + 1).map_or(end, |next| next.start_frame.min(end));
            insert.push((to, Clip { duration_frames: until - clip.start_frame, ..clip.clone() }));
        }
    }
    Ok((!remove.is_empty()).then_some((remove, insert)))
}

#[test]
fn reset_length_uses_remaining_source_at_playback_speed() {
    let mut clip = crate::document::clip(1, "video", 10, 90, ClipKind::Video);
    clip.source_start_frame = 30;
    let fps = 30.;
    assert_eq!(reset_duration(&clip, fps, Some(4.)), Some(90));
    clip.playback.percent = 50.;
    assert_eq!(reset_duration(&clip, fps, Some(4.)), Some(180));
    clip.playback.percent = -200.;
    assert_eq!(reset_duration(&clip, fps, Some(4.)), Some(45));
    clip.source_start_frame = 120;
    assert_eq!(reset_duration(&clip, fps, Some(4.)), Some(1));
    clip.source_start_frame = 0;
    clip.speed_keyframes = [(10, 100.), (40, 200.)].into_iter().map(|(frame, value)| {
        svvm_core::animation::Keyframe { frame, value, interpolation: svvm_core::animation::InterpolationMode::Step }
    }).collect();
    assert_eq!(reset_duration(&clip, fps, Some(4.)), Some(75));
}

#[test]
fn reset_length_uses_default_for_stills_and_requires_real_media_metadata() {
    let mut still = crate::document::clip(1, "still", 0, 90, ClipKind::Image);
    still.source = Some("still.png".into());
    assert_eq!(reset_duration(&still, 30., None), Some(300));

    let text = crate::document::clip(3, "text", 0, 90, ClipKind::Text);
    assert_eq!(reset_duration(&text, 30., None), Some(300));

    let mut voice = crate::document::clip(2, "voice", 0, 90, ClipKind::Audio);
    voice.source = Some("voice.wav".into());
    voice.voice = Some(crate::document::VoiceLine { source: Default::default(),
        pronounce: None,
        character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
        custom_style: false, custom_reading: false, timed_duration: None,
        custom_tuning: Default::default(), tuning: None,
    });
    assert_eq!(reset_duration(&voice, 30., None), None);
    assert_eq!(reset_duration(&voice, 30., Some(2.)), Some(69));
    voice.playback.percent = 0.;
    assert_eq!(reset_duration(&voice, 30., Some(2.)), Some(300));
}

#[test]
fn reset_length_does_not_shrink_past_animation_keys() {
    let mut clip = crate::document::clip(1, "keyed", 10, 100, ClipKind::Video);
    clip.shared_keyframes = vec![89];
    let content_length = reset_duration(&clip, 30., Some(1.)).unwrap();
    assert_eq!(content_length, 30);
    assert_eq!(content_length.max(key_length_floor(&[clip])), 80);
}
#[test]
fn reset_length_uses_last_speed_key_when_ramp_stops_source_exhaustion() {
    let mut clip = crate::document::clip(1, "ramp", 0, 300, ClipKind::Video);
    clip.speed_keyframes = [(0, 100.), (20, 0.)].into_iter().map(|(frame, value)| {
        svvm_core::animation::Keyframe { frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear }
    }).collect();
    assert_eq!(reset_duration(&clip, 30., Some(10.)), Some(21));
}

#[test]
fn reset_length_moves_a_colliding_item_to_a_free_layer() {
    let mut project = Project::sample();
    project.tracks.truncate(1);
    project.tracks[0].clips = vec![
        crate::document::clip(1, "item", 0, 10, ClipKind::Text),
        crate::document::clip(2, "next", 15, 10, ClipKind::Text),
    ];
    let (_, insert) = reset_edit(&project, &BTreeSet::from([1]), |_| Ok(300)).unwrap().unwrap();
    assert_eq!((insert[0].0, insert[0].1.duration_frames), (1, 300));
}

#[test]
fn reset_length_uses_scene_duration_and_echo_tail() {
    let mut scene = crate::document::clip(1, "scene", 0, 90, ClipKind::Video);
    scene.scene_ref = Some(1);
    scene.source_start_frame = 15;
    scene.playback.percent = 50.;
    scene.echo = ClipEcho { enabled: true, interval: 0.1, attenuation: 50. };
    assert_eq!(reset_duration(&scene, 30., Some(4.)), Some(231));
}

#[test]
fn echo_changes_only_a_source_aligned_end_and_respects_shared_keys() {
    let mut clip = crate::document::clip(1, "echo", 20, 30, ClipKind::Audio);
    let echo = ClipEcho { enabled: true, interval: 0.1, attenuation: 50. };
    assert_eq!(separator_length(&clip, 1., 30., clip.playback, echo), Some(51));
    clip.duration_frames = 25;
    assert_eq!(separator_length(&clip, 1., 30., clip.playback, echo), None);
    clip.duration_frames = 51;
    clip.echo = echo;
    clip.shared_keyframes = vec![54];
    assert_eq!(separator_length(&clip, 1., 30., ClipPlayback { percent: 200., ..Default::default() }, echo), Some(36));
    assert_eq!(separator_length(&clip, 1., 30., clip.playback, ClipEcho::default()), Some(35));
}

#[test]
fn speed_uses_previous_rate_and_zero_pauses_without_shortening() {
    let mut clip = crate::document::clip(1, "movie", 15, 90, ClipKind::Video);
    clip.source_start_frame = 10;
    let rate = |percent| ClipPlayback { percent, ..Default::default() };
    for (percent, length) in [(50.,180), (200.,45), (125.,72), (137.5,65), (0.,90), (100_000.,300)] {
        assert_eq!(speed_timing(&clip, rate(percent), None).unwrap(), (length,10));
    }
    assert!(speed_timing(&clip, rate(-100.), None).is_err());
    assert_eq!(speed_timing(&clip, rate(-100.), Some(200.)).unwrap(), (90,100));
    clip.playback.percent = 150.;
    assert_eq!(speed_timing(&clip, rate(50.), None).unwrap(), (270,10));
    assert_eq!(speed_timing(&clip, rate(-200.), Some(200.)).unwrap(), (67,90));
    clip.playback.percent = 0.;
    assert_eq!(speed_timing(&clip, rate(200.), None).unwrap(), (45,10));
}

#[test]
fn scene_speed_respects_remaining_source_and_looping() {
    let mut clip = crate::document::clip(1, "scene", 0, 90, ClipKind::Video);
    clip.scene_ref = Some(1);
    clip.source_start_frame = 30;
    let speed = ClipPlayback { percent: 50., preserve_pitch: true, looped: false };
    let (length, offset) = speed_timing(&clip, speed, Some(120.)).unwrap();
    assert_eq!(scene_speed_length(offset, length, 120., speed), 180);
    assert_eq!(offset, 30);
    assert_eq!(scene_speed_length(110, length, 120., speed), 20);
    let reverse = ClipPlayback { percent: -50., ..speed };
    assert_eq!(scene_speed_length(110, length, 120., reverse), 20);
    assert_eq!(scene_speed_length(0, length, 120., reverse), 180);
    assert_eq!(scene_speed_length(110, length, 120., ClipPlayback { looped: true, ..reverse }), length);
}

#[test]
fn reverse_scene_speed_uses_resized_length_and_round_trips_history() {
    let mut clip = crate::document::clip(1, "scene", 0, 60, ClipKind::Video);
    clip.scene_ref = Some(1);
    clip.source_start_frame = 30;
    clip.playback.percent = 50.;
    let reverse = ClipPlayback { percent: -200., ..clip.playback };
    let (length, offset) = speed_timing(&clip, reverse, Some(240.)).unwrap();
    assert_eq!((length, offset), (15, 203));
    assert_eq!(scene_speed_length(offset, length, 240., reverse), 15);

    clip.duration_frames = length;
    clip.source_start_frame = offset;
    clip.playback = reverse;
    let forward = ClipPlayback { percent: 50., ..reverse };
    let (length, offset) = speed_timing(&clip, forward, Some(240.)).unwrap();
    assert_eq!((length, offset), (60, 0));
    assert_eq!(scene_speed_length(offset, length, 240., forward), 60);

    let mut project = Project::sample();
    let mut child = project.clone();
    child.additional_scenes.clear();
    project.additional_scenes.push(child);
    let scene = &mut project.tracks[1].clips[0];
    scene.source = None;
    scene.scene_ref = Some(1);
    scene.duration_frames = 60;
    scene.source_start_frame = 30;
    scene.playback.percent = 50.;
    let id = scene.id;
    let (length, offset) = speed_timing(scene, reverse, Some(240.)).unwrap();
    let original = serde_json::to_value(&project).unwrap();
    let mut history = History::default();
    let edit = resize(&mut project, &history, &BTreeSet::from([id]),
        i128::from(length) - 60, Some((id, reverse, offset, ClipEcho::default()))).unwrap();
    history.execute(&mut project, edit).unwrap();
    let changed = serde_json::to_value(&project).unwrap();
    assert_eq!((project.tracks[1].clips[0].duration_frames, project.tracks[1].clips[0].source_start_frame,
        project.tracks[1].clips[0].playback.percent), (15, 203, -200.));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(serde_json::to_value(&project).unwrap(), original);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(serde_json::to_value(&project).unwrap(), changed);
}

#[test]
fn paused_scene_playback_resumes_reverse_inside_source() {
    let mut clip = crate::document::clip(1, "scene", 0, 60, ClipKind::Video);
    clip.scene_ref = Some(1);
    clip.source_start_frame = 15;
    clip.playback.percent = -100.;
    let paused = ClipPlayback { percent: 0., ..clip.playback };
    let (length, offset) = speed_timing(&clip, paused, Some(120.)).unwrap();
    assert_eq!((length, offset), (60, 45));
    clip.playback = paused;
    clip.source_start_frame = offset;
    let reverse = ClipPlayback { percent: -200., ..paused };
    let (length, offset) = speed_timing(&clip, reverse, Some(120.)).unwrap();
    assert_eq!((length, offset), (30, 15));
    assert_eq!(scene_speed_length(offset, length, 120., reverse), 30);
}
#[test]
fn scene_speed_retime_is_undoable() {
    let mut project = Project::sample();
    let mut child = project.clone();
    child.additional_scenes.clear();
    project.additional_scenes.push(child);
    let clip = &mut project.tracks[1].clips[0];
    clip.source = None;
    clip.scene_ref = Some(1);
    clip.duration_frames = 60;
    let id = clip.id;
    let original = serde_json::to_value(&project).unwrap();
    let mut history = History::default();
    let playback = ClipPlayback { percent: 50., preserve_pitch: true, looped: true };
    let edit = resize(&mut project, &history, &BTreeSet::from([id]), 60,
        Some((id, playback, 12, ClipEcho::default()))).unwrap();
    history.execute(&mut project, edit).unwrap();
    let clip = &project.tracks[1].clips[0];
    assert_eq!((clip.duration_frames, clip.source_start_frame, clip.playback.percent), (120, 12, 50.));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(serde_json::to_value(&project).unwrap(), original);
}

#[test]
fn grouped_timing_moves_only_colliding_selection_and_undo_restores_every_field() {
    use crate::document::{clip, track, TrackKind};
    let mut project = Project::sample();
    let mut video = clip(1, "video", 10, 20, ClipKind::Video);
    video.source = Some("movie.mkv".into());
    video.source_start_frame = 3;
    let mut caption = clip(2, "caption", 10, 10, ClipKind::Text);
    video.group_id = Some(1);
    caption.group_id = Some(1);
    project.tracks = vec![
        track(1, "video", TrackKind::Mixed, vec![video, clip(3, "next", 30, 20, ClipKind::Text)]),
        track(2, "caption", TrackKind::Mixed, vec![caption]),
    ];
    let mut history = History::default();
    let selected = BTreeSet::from([1,2]);
    let speed = ClipPlayback { percent: -50., ..Default::default() };
    let change = resize(&mut project, &history, &selected, 20, Some((1, speed, 17, ClipEcho::default()))).unwrap();
    history.execute(&mut project, change).unwrap();
    let state = |p: &Project| p.tracks.iter().enumerate().flat_map(|(layer,t)| t.clips.iter()
        .map(move |c| (layer,c.id,c.duration_frames,c.playback.percent,c.source_start_frame))).collect::<Vec<_>>();
    let after = state(&project);
    assert_eq!(after, [(0,3,20,100.,0),(1,1,40,-50.,17),(2,2,30,100.,0)]);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(state(&project), [(0,1,20,100.,3),(0,3,20,100.,0),(1,2,10,100.,0)]);
    assert!(history.redo(&mut project).unwrap());
    assert_eq!(state(&project), after);
    let change = resize(&mut project, &history, &selected, -39, None).unwrap();
    history.execute(&mut project, change).unwrap();
    assert_eq!(state(&project), [(0,3,20,100.,0),(1,1,11,-50.,17),(2,2,1,100.,0)]);
}

#[test]
fn dialogue_speed_scales_pose_boundaries_and_undo_restores_collapsed_frames() {
    use crate::document::{clip, Track, VoiceLine};
    let mut project = Project::sample();
    project.tracks = (1..=3).map(Track::empty_layer).collect();
    let mut audio = clip(1, "voice", 10, 10, ClipKind::Audio);
    audio.source = Some("line.wav".into());
    audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
    custom_style: false, custom_reading: false, timed_duration: None,
    custom_tuning: Default::default(), tuning: None, pronounce: None });
    project.tracks[0].clips.push(audio);
    project.tracks[1].clips.push(clip(2, "声", 10, 10, ClipKind::Text));
    for (id, start, duration, file) in [(3,10,2,"closed.png"), (4,12,7,"open.png"), (5,19,1,"closed.png")] {
        let mut pose = clip(id, crate::document::pose_name(file.as_ref()).unwrap(), start, duration, ClipKind::Image);
        pose.source = Some(file.into());
        project.tracks[2].clips.push(pose);
    }
    for item in project.tracks.iter_mut().flat_map(|t| &mut t.clips) { item.group_id = Some(1); }
    project.tracks[0].clips.push(clip(6, "next", 20, 10, ClipKind::Text));
    let mut history = History::default();
    let original = serde_json::to_value(&project).unwrap();
    let trim = crate::regenerate::trim_head(&project, 1, 14).unwrap();
    history.execute(&mut project, trim).unwrap();
    let (voice, _) = crate::regenerate::retake_sources(&project, 1).unwrap();
    assert_eq!((voice.start_frame, voice.duration_frames, voice.source_start_frame), (14, 6, 4));
    assert_eq!(project.tracks[2].clips.iter().map(|p| (p.id, p.start_frame, p.duration_frames)).collect::<Vec<_>>(),
        [(4, 14, 5), (5, 19, 1)]);
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(serde_json::to_value(&project).unwrap(), original);
    for (percent, delta, expected) in [
        (50., 10, vec![(3,10,4), (4,14,14), (5,28,2)]),
        (200., -5, vec![(3,10,1), (4,11,4)]),
        (-100., 0, vec![(5,10,1), (4,11,7), (3,18,2)]),
        (100., -7, vec![(3,10,2), (4,12,1)]),
    ] {
        let speed = ClipPlayback { percent, ..Default::default() };
        let edit = resize(&mut project, &history, &BTreeSet::from([1,2,3,4,5]), delta,
            Some((1, speed, 0, ClipEcho::default()))).unwrap();
        history.execute(&mut project, edit).unwrap();
        let (voice, _) = crate::regenerate::retake_sources(&project, 1).unwrap();
        assert_eq!(voice.duration_frames, (10 + delta) as u64);
        assert_eq!(voice.playback.percent, percent);
        let poses = project.tracks.iter().flat_map(|t| &t.clips).filter(|c| matches!(c.kind, ClipKind::Image))
            .map(|c| (c.id, c.start_frame, c.duration_frames)).collect::<Vec<_>>();
        assert_eq!(poses, expected);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
    }
}

#[test]
fn source_offset_accepts_frames_or_clock_text_without_rounding_drift() {
    for (text, result) in [
        ("90", Some(90)), ("90f", Some(90)), ("2s", Some(60)), ("2.5秒", Some(75)),
        ("2.500", Some(75)), ("00:02.500", Some(75)), ("00:02s", None), ("1.2f", None),
        ("01:00:00.0000000", Some(107_892)), ("0.0166833", Some(0)),
        ("0.0166834", Some(1)), ("00:00:60", None), ("1:60:00", None),
        ("00:00:00.", None), ("00:00:00.00000001", None), ("-1", None),
        ("18446744073709551615:00:00", None),
    ] {
        assert_eq!(parse_frames(text, 30_000, 1001), result, "{text}");
    }
}

pub(super) fn commit(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &view.playback_edit else { return };
    if edit.is_composing(cx) { return; }
    let clip_id = edit.clip_id;
    let mode = edit.mode;
    let text = super::normalize_number(edit.field.read(cx).text());
    let layer = if mode == Mode::Layer {
        text.parse::<usize>().ok().filter(|&index| index < 1000).and_then(|index| {
            let (track_id, anchor) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id)?;
            let tracks = &view.project.tracks;
            let mut bottom = index;
            if let Some(group) = anchor.group_id {
                let source = tracks.iter().position(|track| track.id == track_id)?;
                let last = tracks.iter().rposition(|track| track.clips.iter().any(|clip| clip.group_id == Some(group)))?;
                bottom += last - source;
                if bottom >= 1000 { return None; }
            }
            if bottom >= tracks.len() {
                view.project.ensure_layer_space(bottom - view.project.used_layers(), &view.history);
            }
            view.project.tracks.get(index).map(|track| track.id)
        })
    } else { None };
    let clip = view.project.tracks.iter().find_map(|track| track.clips.iter()
        .find(|clip| clip.id == clip_id && match mode {
            Mode::SourceStart => clip.supports_source_start(),
            Mode::TimelineStart | Mode::Duration | Mode::Layer => true,
        }).map(|clip| (track.id, clip)));
    let frames = || parse_frames(&text, view.project.frame_rate_num, view.project.frame_rate_den);
    if mode == Mode::Duration && clip.is_some() {
        let Some(length) = frames().filter(|&f| f > 0) else {
            view.status = "長さは1フレーム以上で入力してください（例：30、1.5s、00:02）。";
            cx.notify();
            return;
        };
        let selected = super::clip_selection::selected(view);
        // A typed length is absolute for every selected item. Dragging still applies a delta.
        match reset_edit(&view.project, &selected, |_| Ok(length)) {
            Ok(Some(plan)) => {
                if let Err(error) = apply_lengths(view, plan, "アイテムの長さを変更しました", cx) {
                    super::report_project_error(view, "長さを変更できませんでした", error);
                    return;
                }
                view.reveal_selected_layer();
            }
            Ok(None) => view.status = "すでに指定の長さです",
            Err(error) => { view.status = error; cx.notify(); return; }
        }
        cancel(view, window, cx);
        return;
    }
    let changed = match (mode, clip) {
        (Mode::Layer, Some((current, _))) => layer.map(|track_id|
            (current != track_id).then_some(EditCommand::MoveClipToTrack { clip_id, track_id })),
        (Mode::SourceStart, Some((_, clip))) => frames().map(|source_start_frame| {
            (source_start_frame != clip.source_start_frame)
                .then_some(EditCommand::SetClipSourceStart { clip_id, source_start_frame })
        }),
        (Mode::TimelineStart, Some((_, clip))) => frames().map(|start_frame| {
            (start_frame != clip.start_frame).then_some(EditCommand::MoveClipGroup { clip_id, start_frame })
        }),
        _ => None,
    };
    let Some(command) = changed else {
        view.status = match mode {
            Mode::SourceStart | Mode::TimelineStart => "0 以上のフレーム数、秒（2s）、時刻（00:02）で入力してください。",
            Mode::Duration => "変更するアイテムを選択してください。",
            Mode::Layer => "レイヤー番号は 0～999 の整数で入力してください。",
        };
        cx.notify();
        return;
    };
    if let Some(command) = command {
        let status = match mode {
            Mode::SourceStart => "素材開始位置を変更しました",
            Mode::TimelineStart => "開始フレームを変更しました",
            Mode::Duration => unreachable!(),
            Mode::Layer => "レイヤーを変更しました",
        };
        let command = match inspector_command(view, command) {
            Ok(command) => command,
            Err(error) => { view.status = error; cx.notify(); return; }
        };
        if apply(view, command, status, cx).is_err() {
            view.status = match mode {
                Mode::SourceStart => "素材開始位置を適用できませんでした。",
                Mode::TimelineStart => "アイテムまたはグループがタイムラインの範囲外になります。",
                Mode::Duration => unreachable!(),
                Mode::Layer => "グループ全体を移動できるレイヤーを指定してください。",
            };
            cx.notify();
            return;
        }
        if mode == Mode::Layer { view.reveal_selected_layer(); }
    }
    cancel(view, window, cx);
}

fn toggle_pitch(view: &mut Gallery, clip_id: u64, cx: &mut Context<Gallery>) {
    let Some(clip) = view.project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| clip.id == clip_id && loopable(clip)) else { return };
    let mut playback = clip.playback;
    playback.preserve_pitch = !playback.preserve_pitch;
    if view.history.execute(&mut view.project, EditCommand::SetClipPlayback { clip_id, playback }).is_ok() {
        view.status = "Clip pitch preservation changed";
        schedule_autosave(view, cx);
        restart_playback_from_cursor(view, cx);
    }
    cx.notify();
}

fn toggle_looped(view: &mut Gallery, clip_id: u64, cx: &mut Context<Gallery>) {
    let Some(clip) = view.project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| clip.id == clip_id && loopable(clip)) else { return };
    let mut playback = clip.playback;
    playback.looped = !playback.looped;
    if view.history.execute(&mut view.project, EditCommand::SetClipPlayback { clip_id, playback }).is_ok() {
        view.status = "Clip looping changed";
        schedule_autosave(view, cx);
        restart_playback_from_cursor(view, cx);
    }
    cx.notify();
}

fn field(view: &Gallery, mode: Mode, width: f32, cx: &mut Context<Gallery>) -> Option<gpui::Div> {
    let edit = view.playback_edit.as_ref().filter(|edit| edit.mode == mode && Some(edit.clip_id) == view.selected_clip)?;
    let (min, max, step) = match mode {
        Mode::Layer => (0., 999., 1.),
        Mode::Duration => (1., u64::MAX as f64, 1.),
        Mode::SourceStart | Mode::TimelineStart => (0., u64::MAX as f64, 1.),
    };
    Some(div().w(px(width)).flex_shrink_0().child(edit.field.clone())
        .on_scroll_wheel(crate::wheel::field(cx, &edit.field, min, max, step))
        .on_mouse_down_out(cx.listener(|view, _, window, cx| {
            if view.playback_edit.as_ref().is_some_and(|edit| edit.field.read(cx).context_menu_open()) { return; }
            if let Some(edit) = &view.playback_edit { edit.field.update(cx, |field, cx| field.commit_composition(cx)); }
            commit(view, window, cx);
            if view.playback_edit.is_some() { window.prevent_default(); cx.stop_propagation(); }
        })))
}

pub(super) fn timing_value(view: &Gallery, mode: Mode, value: u64, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    if let Some(input) = field(view, mode, 67., cx) { return input.into_any_element(); }
    let id = match mode {
        Mode::Duration => "edit-clip-duration",
        Mode::Layer => "edit-clip-layer",
        Mode::TimelineStart => "edit-clip-frame",
        Mode::SourceStart => unreachable!(),
    };
    let action: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| open(view, mode, window, cx)));
    controls::button(id, value.to_string(), palette.theme())
        .w(px(67.)).min_w_0().h(px(22.)).px(px(2.)).text_size(px(11.)).focusable().tab_stop(true)
        .on_click(button_click_handler(action.clone())).on_key_down(button_key_handler(action)).into_any_element()
}

fn shift_source_start(view: &mut Gallery, clip_id: u64, delta: i64, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
    let source_start_frame = clip.source_start_frame.saturating_add_signed(delta);
    if source_start_frame != clip.source_start_frame {
        if let Err(error) = apply(view, EditCommand::SetClipSourceStart { clip_id, source_start_frame }, "素材開始位置を変更しました", cx) {
            super::report_project_error(view, "素材開始位置を変更できませんでした", error);
        }
        cx.notify();
    }
}

pub(super) fn property(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let selected = selected_clip_in_project(view);
    let source_start = selected.filter(|(_, clip)| clip.supports_source_start())
        .map(|(_, clip)| (clip.id, clip.source_start_frame));
    let mut rows = div().flex().flex_col().gap(px(3.));
    if let Some((_, clip)) = selected.filter(|(_, c)| view.packages.enabled("audio") && direct_media(c) && c.voice.is_none()) {
        rows = rows.child(super::NumberField::AudioTrack.row(view, clip, palette, cx));
    }
    if let Some((clip_id, source_start_frame)) = source_start {
        let clock = format_time(source_start_frame, view.project.frame_rate_num, view.project.frame_rate_den);
        let open_editor: Rc<ButtonAction> = Rc::new(cx.listener(|view, _, window, cx| open(view, Mode::SourceStart, window, cx)));
        rows = rows.child(inspector_row()
            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("素材開始位置"))
            .child(div().w(px(12.)))
            .child(if let Some(input) = field(view, Mode::SourceStart, 104., cx) {
                input.into_any_element()
            } else { controls::button("edit-clip-source-start", clock, palette.theme())
                .focusable().tab_stop(true)
                .focus(|style| style.border_dashed().border_color(palette.foreground))
                .on_click(button_click_handler(open_editor))
                .on_scroll_wheel(crate::wheel::control(cx, "source-start", move |view, steps, _, cx| {
                    shift_source_start(view, clip_id, i64::from(steps), cx);
                }))
                .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    let delta = match event.keystroke.key.as_str() {
                        "up" => 1,
                        "down" => -1,
                        "enter" | "space" => 0,
                        _ => return,
                    };
                    window.prevent_default();
                    cx.stop_propagation();
                    if delta == 0 {
                        open(view, Mode::SourceStart, window, cx);
                        return;
                    }
                    shift_source_start(view, clip_id, delta, cx);
                })).into_any_element() })
            .child(div().flex_1().pl(px(8.)).child(format!("{source_start_frame} フレーム"))));
    }
    let Some((_, clip)) = selected.filter(|(_, clip)| loopable(clip)) else { return rows };
    let (clip_id, playback) = (clip.id, clip.playback);
    let loop_toggle = Rc::new(cx.listener(move |view, _, _, cx| toggle_looped(view, clip_id, cx)));
    if loopable(clip) {
        let property = crate::document::TransformProperty::Speed;
        let keys = clip.keyframes(property);
        if view.inspector_key_controls() && !keys.is_empty() && matches!(clip.kind, ClipKind::Audio) {
            rows = rows.child(inspector_row().gap(px(6.))
                .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("キー移動"))
                .child(super::key_navigation(clip, clip.animation_frames(),
                    view.project.current_frame, "clip-speed", palette, cx)));
        }
        if keys.is_empty() && view.inspector_key_edit() {
            let add_key = cx.listener(move |view, _, _, cx| {
                if view.selected_clip != Some(clip_id) { return; }
                let frame = view.project.current_frame;
                if view.history.execute(&mut view.project, EditCommand::SetKeyframe {
                    clip_id, property, frame, value: Some(playback.percent),
                }).is_ok() {
                    schedule_autosave(view, cx);
                    restart_playback_from_cursor(view, cx);
                }
                cx.notify();
            });
            rows = rows.child(super::NumberField::Speed.row(view, clip, palette, cx)
                .child(div().w(px(6.)))
                .child(super::property_keyframe_button("+", "keyframe-speed".into(), palette, add_key)));
        } else {
            rows = rows.child(super::property_row(view, clip.id, "再生速度", super::Property::Speed,
                super::Property::Speed.value(view), -400., 400., "%", palette, keys, cx));
        }
        let pitch_toggle = Rc::new(cx.listener(move |view, _, _, cx| toggle_pitch(view, clip_id, cx)));
        rows = rows.child(inspector_row()
                .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("ピッチを維持"))
                .child(div().flex_1())
                .child(div().id("clip-playback-preserve-pitch").focusable().tab_stop(true)
                    .focus(|style| style.border_1().border_dashed().border_color(palette.foreground))
                    .on_click(super::button_click_handler(pitch_toggle.clone()))
                    .on_key_down(super::button_key_handler(pitch_toggle))
                    .child(controls::toggle("", playback.preserve_pitch, palette.theme()))));
    }
    rows.child(inspector_row()
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("ループ再生"))
        .child(div().flex_1())
        .child(div().id("clip-playback-looped").focusable().tab_stop(true)
            .focus(|style| style.border_1().border_dashed().border_color(palette.foreground))
            .on_click(super::button_click_handler(loop_toggle.clone()))
            .on_key_down(super::button_key_handler(loop_toggle))
            .child(controls::toggle("", playback.looped, palette.theme()))))
}

