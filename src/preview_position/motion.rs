use crate::document::{EditCommand, Project, TransformProperty};
use svvm_core::animation::{InterpolationMode, Keyframe};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sample {
    pub frame: u64,
    pub position: [f32; 2],
}

#[derive(Clone, Default)]
pub(super) struct Recorder {
    samples: Vec<Sample>,
}

impl Recorder {
    pub(super) fn record(&mut self, frame: u64, position: [f32; 2]) {
        if let Some(last) = self.samples.last_mut().filter(|last| last.frame == frame) {
            last.position = position;
        } else if self.samples.last().is_none_or(|last| frame > last.frame) {
            self.samples.push(Sample { frame, position });
        }
    }

    pub(super) fn command(
        &self,
        project: &Project,
        clip_id: u64,
        tolerance: f32,
    ) -> Option<(EditCommand, String)> {
        let first = self.samples.first()?.frame;
        let last = self.samples.last()?.frame;
        let clip = project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .find(|clip| clip.id == clip_id)?;
        if clip.preview_locked
            || !tolerance.is_finite()
            || self.samples.iter().any(|s| {
                !TransformProperty::PositionX
                    .range()
                    .contains(&s.position[0])
                    || !TransformProperty::PositionY
                        .range()
                        .contains(&s.position[1])
            })
        {
            return None;
        }
        let (samples, smoothing, error) = reduce(&self.samples, tolerance);
        let summary = format!(
            "{} → {} 点 ｜ 平滑化最大 {smoothing:.2} px ｜ 削減後最大誤差 {error:.2} px",
            self.samples.len(),
            samples.len()
        );
        // Old keys within the take would invalidate the measured error.
        let command = EditCommand::Batch(
            [TransformProperty::PositionX, TransformProperty::PositionY]
                .into_iter()
                .enumerate()
                .map(|(axis, property)| {
                    let old = clip.keyframes(property);
                    let before = old.partition_point(|k| k.frame < first);
                    let after = old.partition_point(|k| k.frame <= last);
                    let mut keys = Vec::with_capacity(before + samples.len() + old.len() - after);
                    keys.extend_from_slice(&old[..before]);
                    keys.extend(samples.iter().map(|s| Keyframe {
                        frame: s.frame,
                        value: s.position[axis],
                        interpolation: InterpolationMode::Linear,
                    }));
                    keys.extend_from_slice(&old[after..]);
                    EditCommand::SetPropertyAnimation {
                        clip_id,
                        property,
                        keys,
                        base: None,
                    }
                })
                .collect(),
        );
        Some((command, summary))
    }
}

pub(super) fn frame_at(
    start_frame: u64,
    elapsed: std::time::Duration,
    fps_num: u32,
    fps_den: u32,
    last_frame: u64,
) -> u64 {
    start_frame
        .saturating_add(
            (elapsed.as_secs_f64() * f64::from(fps_num) / f64::from(fps_den)).round() as u64,
        )
        .min(last_frame)
}

fn interpolate(a: Sample, b: Sample, frame: u64) -> [f32; 2] {
    let t = (frame - a.frame) as f32 / (b.frame - a.frame) as f32;
    std::array::from_fn(|axis| a.position[axis] + (b.position[axis] - a.position[axis]) * t)
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn reduce(samples: &[Sample], tolerance: f32) -> (Vec<Sample>, f32, f32) {
    let mut keys = samples.to_vec();
    if samples.len() <= 2 {
        return (keys, 0., 0.);
    }
    let tolerance = tolerance.max(0.);
    let mut smoothing = 0_f32;
    // Smooth small excursions only. Compare every candidate span with the raw take.
    for (key, triple) in keys[1..].iter_mut().zip(samples.windows(3)) {
        let predicted = interpolate(triple[0], triple[2], key.frame);
        let midpoint = std::array::from_fn(|axis| (key.position[axis] + predicted[axis]) * 0.5);
        let shift = distance(key.position, midpoint);
        if shift <= tolerance * 0.5 {
            key.position = midpoint;
            smoothing = smoothing.max(shift);
        }
    }
    let mut max_error = 0_f32;
    let mut keep = vec![false; samples.len()];
    keep[0] = true;
    keep[samples.len() - 1] = true;
    let mut pending = vec![(0, samples.len() - 1)];
    while let Some((first, last)) = pending.pop() {
        let a = keys[first];
        let b = keys[last];
        max_error = max_error.max(distance(a.position, samples[first].position));
        let mut furthest = (0., 0);
        for (index, sample) in samples.iter().enumerate().take(last).skip(first + 1) {
            let error = distance(sample.position, interpolate(a, b, sample.frame));
            if error > furthest.0 {
                furthest = (error, index);
            }
        }
        if furthest.0 > tolerance {
            keep[furthest.1] = true;
            pending.push((first, furthest.1));
            pending.push((furthest.1, last));
        } else {
            max_error = max_error.max(furthest.0);
        }
    }
    let mut keep = keep.into_iter();
    keys.retain(|_| keep.next().unwrap());
    (keys, smoothing, max_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_recording_stays_inside_clip_and_advances_without_playhead_motion() {
        assert_eq!(
            frame_at(20, std::time::Duration::from_millis(500), 30, 1, 35),
            35
        );
        assert_eq!(
            frame_at(20, std::time::Duration::from_millis(100), 30, 1, 50),
            23
        );
    }

    #[test]
    fn measures_against_raw_frames_and_replaces_only_the_take() {
        let mut recorder = Recorder::default();
        recorder.record(2, [0., 0.]);
        recorder.record(3, [1., 0.5]);
        recorder.record(6, [4., 0.]);
        let (keys, smoothing, error) = reduce(&recorder.samples, 0.5);
        assert_eq!((keys.len(), smoothing, error), (2, 0.25, 0.5));
        assert_eq!(reduce(&recorder.samples, 0.49).0.len(), 3);
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let id = clip.id;
        let old = [1, 3, 7].map(|frame| Keyframe {
            frame,
            value: 42.,
            interpolation: InterpolationMode::Linear,
        });
        clip.position_y_keyframes = old.to_vec();
        let (command, summary) = recorder.command(&project, id, 0.5).unwrap();
        assert!(summary.contains("0.50 px"));
        let mut history = crate::document::History::default();
        history.execute(&mut project, command).unwrap();
        let keys = &project.tracks[0].clips[0].position_y_keyframes;
        assert_eq!(
            keys.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(),
            [(1, 42.), (2, 0.), (6, 0.), (7, 42.)]
        );
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].position_y_keyframes, old);
    }

    #[test]
    fn reduction_preserves_turns_and_recording_emits_editable_keys() {
        let samples = [
            Sample {
                frame: 0,
                position: [0., 0.],
            },
            Sample {
                frame: 1,
                position: [1., 0.],
            },
            Sample {
                frame: 2,
                position: [2., 0.],
            },
            Sample {
                frame: 3,
                position: [2., 2.],
            },
            Sample {
                frame: 4,
                position: [2., 4.],
            },
        ];
        assert_eq!(reduce(&samples, 0.1).0.len(), 3);
        let mut recorder = Recorder::default();
        for sample in samples {
            recorder.record(sample.frame, sample.position);
        }
        let mut project = Project::sample();
        let id = project.tracks[0].clips[0].id;
        let (command, _) = recorder.command(&project, id, 0.1).unwrap();
        let mut history = crate::document::History::default();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.tracks[0].clips[0].position_x_keyframes.len(), 3);
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].position_x_keyframes.is_empty());
    }
}
