use std::collections::BTreeSet;

use crate::document::{Clip, EditCommand, Keyframe, Project, TransformProperty, sample_keys};

#[derive(Clone, Copy)]
pub(super) enum Action {
    Add,
    Symmetric,
    Remove,
    Clear,
    Distribute,
}

pub(super) fn edit(
    project: &Project,
    selected: &BTreeSet<u64>,
    action: Action,
    frame: u64,
) -> Result<Option<EditCommand>, String> {
    if !available(project, selected, action, frame) {
        return Ok(None);
    }

    let nearest = (matches!(action, Action::Remove)).then(|| {
        project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .filter(|clip| selected.contains(&clip.id) && action_applies(clip, action, frame))
            .flat_map(markers)
            .min_by_key(|key| key.abs_diff(frame))
            .unwrap()
    });
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    for track in &project.tracks {
        for clip in &track.clips {
            if !selected.contains(&clip.id)
                || !action_applies(clip, action, frame)
                || nearest.is_some_and(|key| !markers(clip).contains(&key))
            {
                continue;
            }
            let mut changed = clip.clone();
            apply(&mut changed, action, nearest.unwrap_or(frame));
            remove.push((track.id, clip.id));
            insert.push((track.id, changed));
        }
    }
    Ok(Some(EditCommand::ReplaceClips {
        remove,
        insert,
        moves: Default::default(),
    }))
}

pub(super) fn available(
    project: &Project,
    selected: &BTreeSet<u64>,
    action: Action,
    frame: u64,
) -> bool {
    project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .any(|clip| selected.contains(&clip.id) && action_applies(clip, action, frame))
}

fn action_applies(clip: &Clip, action: Action, frame: u64) -> bool {
    if !matches!(action, Action::Distribute) && clip.has_interpolation_bezier() {
        return false;
    }
    let markers = markers(clip);
    match action {
        Action::Add => {
            frame > clip.start_frame
                && frame - clip.start_frame < clip.duration_frames
                && !markers.contains(&frame)
        }
        Action::Symmetric => markers
            .iter()
            .any(|&key| !markers.contains(&mirror(clip, key))),
        Action::Remove => {
            frame > clip.start_frame
                && frame - clip.start_frame < clip.duration_frames
                && !markers.is_empty()
        }
        Action::Clear => !markers.is_empty(),
        Action::Distribute => markers.iter().enumerate().any(|(i, &key)| {
            key != distributed(clip.start_frame, clip.duration_frames, markers.len(), i)
        }),
    }
}

fn markers(clip: &Clip) -> BTreeSet<u64> {
    clip.animation_frames()
        .filter(|&frame| {
            frame > clip.start_frame && frame - clip.start_frame < clip.duration_frames
        })
        .collect()
}

fn mirror(clip: &Clip, key: u64) -> u64 {
    clip.start_frame + (clip.duration_frames - (key - clip.start_frame))
}

fn distributed(start: u64, length: u64, count: usize, index: usize) -> u64 {
    start + (length as u128 * (index as u128 + 1) / (count as u128 + 1)) as u64
}

fn apply(clip: &mut Clip, action: Action, frame: u64) {
    match action {
        Action::Add => add_frame(clip, frame),
        Action::Symmetric => {
            let source = markers(clip);
            for &key in &source {
                let target = mirror(clip, key);
                if !source.contains(&target) {
                    add_frame(clip, target);
                }
            }
        }
        Action::Remove => remove_frame(clip, frame),
        Action::Clear => clear_frames(clip),
        Action::Distribute => distribute(clip),
    }
}

fn add_frame(clip: &mut Clip, frame: u64) {
    if clip.shared_keyframes.binary_search(&frame).is_err() {
        let index = clip.shared_keyframes.partition_point(|key| *key < frame);
        clip.shared_keyframes.insert(index, frame);
    }
    for keys in clip.animation_channels_mut().1 { insert_sampled(keys, frame); }
}

pub(crate) fn insert_sampled(keys: &mut Vec<Keyframe>, frame: u64) {
    let index = keys.partition_point(|key| key.frame < frame);
    if keys.get(index).is_some_and(|key| key.frame == frame)
        || index == 0
        || index == keys.len()
        || keys[index - 1].interpolation.ignores_markers()
    {
        return;
    }
    let left = keys[index - 1];
    let value = sample_keys(keys, frame);
    keys.insert(
        index,
        Keyframe {
            frame,
            value,
            interpolation: left.interpolation,
        },
    );
}

fn remove_frame(clip: &mut Clip, frame: u64) {
    if let Ok(index) = clip.shared_keyframes.binary_search(&frame) {
        clip.shared_keyframes.remove(index);
    }
    for property in TransformProperty::ALL {
        clip.keyframes_mut(property)
            .retain(|key| key.frame != frame);
    }
    if let Some(path) = clip.line_path.as_mut() {
        for keys in path.channels_mut() { keys.retain(|key| key.frame != frame); }
    }
    for effect in clip.all_effects_mut() {
        let count = effect.channels().len();
        for parameter in 0..count {
            if parameter >= effect.channels().len() {
                break;
            }
            if let Some(index) = effect.channels()[parameter]
                .iter()
                .position(|key| key.frame == frame)
            {
                effect.remove_channel_key(parameter, index);
            }
        }
    }
}

fn clear_frames(clip: &mut Clip) {
    let start = clip.start_frame;
    let duration = clip.duration_frames;
    let keep = |frame: u64| frame <= start || frame - start >= duration;
    clip.shared_keyframes.retain(|frame| keep(*frame));
    for property in TransformProperty::ALL {
        clip.keyframes_mut(property).retain(|key| keep(key.frame));
    }
    if let Some(path) = clip.line_path.as_mut() {
        for keys in path.channels_mut() { keys.retain(|key| keep(key.frame)); }
    }
    for effect in clip.all_effects_mut() {
        for parameter in (0..effect.channels().len()).rev() {
            let Some(keys) = effect
                .channels()
                .get(parameter)
                .filter(|keys| !keys.is_empty())
            else {
                continue;
            };
            let mut kept = keys.iter().filter(|key| keep(key.frame));
            let first = kept.next().unwrap_or(&keys[0]).value;
            if kept.next().is_none() {
                effect.freeze_channel(parameter, first);
            } else {
                effect.channels_mut()[parameter].retain(|key| keep(key.frame));
            }
        }
    }
}

fn distribute(clip: &mut Clip) {
    let frames = crate::ymmp_animation::markers(clip);
    let (start, duration) = (clip.start_frame, clip.duration_frames);
    for key in clip.animation_frames_mut() {
        if *key > start
            && let Ok(i) = frames.binary_search(&(*key - start))
        {
            *key = distributed(start, duration, frames.len(), i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{History, InterpolationMode};

    #[test]
    fn transition_markers_sample_both_sides_and_undo_together() {
        use crate::document::{ClipEffect, ClipKind, clip};
        let mut project = Project::sample();
        let mut fade = clip(1, "fade", 5, 20, ClipKind::Image);
        fade.transition = Some(InterpolationMode::Linear);
        fade.transition_style = crate::document::TransitionStyle::Push { angle: 0. };
        fade.transition_angle_keyframes = [(5, 0.), (25, 180.)].map(|(frame, value)| Keyframe {
            frame, value, interpolation: InterpolationMode::Linear,
        }).into();
        let blur = |a, b| {
            let mut effect = ClipEffect::Blur { sigma: a };
            effect.set_channel(0, [(5, a), (25, b)].map(|(frame, value)| Keyframe {
                frame, value, interpolation: InterpolationMode::Linear,
            }).into());
            effect
        };
        fade.transition_before_effects.push(blur(0., 20.));
        fade.transition_after_effects.push(blur(20., 0.));
        project.tracks.truncate(1);
        project.tracks[0].clips = vec![fade];
        let selected = BTreeSet::from([1]);
        let mut history = History::default();
        for action in [Action::Add, Action::Symmetric, Action::Distribute, Action::Remove, Action::Clear] {
            let command = edit(&project, &selected, action, 10).unwrap().unwrap();
            history.execute(&mut project, command).unwrap();
            let fade = &project.tracks[0].clips[0];
            let before = fade.transition_before_effects[0].channel(0);
            let after = fade.transition_after_effects[0].channel(0);
            assert!(before.iter().map(|k| k.frame).eq(after.iter().map(|k| k.frame)));
            assert!(before.iter().map(|k| k.frame).eq(fade.transition_angle_keyframes.iter().map(|k| k.frame)));
            match action {
                Action::Add => assert_eq!((before[1].value, after[1].value), (5., 15.)),
                Action::Symmetric => assert_eq!((before[2].value, after[2].value), (15., 5.)),
                Action::Distribute => assert_eq!((before[1].frame, after[2].frame), (11, 18)),
                Action::Remove => assert_eq!(before[1].frame, 18),
                Action::Clear => assert_eq!((before.len(), after.len()), (2, 2)),
            }
        }
        history.undo(&mut project).unwrap();
        let fade = &project.tracks[0].clips[0];
        assert_eq!(fade.shared_keyframes, [18]);
        assert_eq!(fade.transition_angle_keyframes[1].value, 135.);
        assert_eq!(fade.transition_after_effects[0].channel(0)[1].value, 5.);
    }

    #[test]
    fn add_and_clear_markers_edit_every_transform_channel_and_undo() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        clip.duration_frames = 20;
        clip.scale_keyframes = vec![
            Keyframe {
                frame: 0,
                value: 0.,
                interpolation: InterpolationMode::Linear,
            },
            Keyframe {
                frame: 20,
                value: 20.,
                interpolation: InterpolationMode::Linear,
            },
        ];
        clip.position_x_keyframes = clip.scale_keyframes.clone();
        let id = clip.id;
        let selected = BTreeSet::from([id]);

        let mut history = History::default();
        let command = edit(&project, &selected, Action::Add, 10).unwrap().unwrap();
        history.execute(&mut project, command).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.shared_keyframes, [10]);
        assert_eq!(clip.scale_keyframes[1].value, 10.);
        assert_eq!(clip.position_x_keyframes[1].value, 10.);

        let command = edit(&project, &selected, Action::Clear, 10)
            .unwrap()
            .unwrap();
        history.execute(&mut project, command).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert!(clip.shared_keyframes.is_empty());
        assert_eq!(
            clip.scale_keyframes
                .iter()
                .map(|key| key.frame)
                .collect::<Vec<_>>(),
            [0, 20]
        );
        assert_eq!(
            clip.position_x_keyframes
                .iter()
                .map(|key| key.frame)
                .collect::<Vec<_>>(),
            [0, 20]
        );

        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].shared_keyframes, [10]);
    }
}
