use crate::document::{Clip, Project};

pub(super) fn edges(run: &[Clip]) -> [u64; 2] {
    let last = run.last().unwrap();
    [run[0].start_frame, last.start_frame.saturating_add(last.duration_frames)]
}

pub(super) fn moving_edges<'a>(project: &'a Project, ids: &'a std::collections::BTreeSet<u64>) -> impl Iterator<Item = u64> + 'a {
    project.tracks.iter().flat_map(|track| track.clips.chunk_by(crate::regenerate::matching_poses))
        .filter(|run| ids.contains(&run[0].id)).flat_map(edges)
}
pub(super) fn legal_layer_delta(project: &Project, ids: &std::collections::BTreeSet<u64>, requested: isize, shift: i128) -> isize {
    let clips: Vec<_> = project.tracks.iter().enumerate().flat_map(|(index, track)| {
        track.clips.iter().filter(|clip| ids.contains(&clip.id)).map(move |clip| {
            let start = i128::from(clip.start_frame).saturating_add(shift)
                .clamp(0, i128::from(u64::MAX)) as u64;
            (index, start, start.saturating_add(clip.duration_frames))
        })
    }).collect();

    let mut delta = requested;
    while delta != 0 {
        let legal = clips.iter().all(|&(source, start, end)| {
            let Some(destination) = source.checked_add_signed(delta).and_then(|index| project.tracks.get(index)) else {
                return false;
            };
            !destination.clips.iter().any(|clip| {
                !ids.contains(&clip.id)
                    && start < clip.start_frame.saturating_add(clip.duration_frames)
                    && clip.start_frame < end
            })
        });
        if legal { break; }
        delta -= delta.signum();
    }
    delta
}

pub(super) fn trim_limits(clip: &Clip, head: bool, minimum: u64, maximum: u64) -> (u64, u64) {
    let end = clip.start_frame.saturating_add(clip.duration_frames);
    let markers = clip.animation_frames().filter(|&frame| frame > clip.start_frame && frame < end);
    if head {
        (minimum, markers.min().map_or(maximum, |frame| maximum.min(frame.saturating_sub(1))))
    } else {
        (markers.max().map_or(minimum, |frame| minimum.max(frame.saturating_add(1))), maximum)
    }
}

pub(super) struct ContentBoundaries {
    crossings: Option<Vec<u64>>,
    first: f64,
    period: Option<f64>,
    echo: f64,
}

impl ContentBoundaries {
    pub(super) fn new(clip: &Clip, duration_seconds: f64, seconds_per_frame: f64) -> Option<Self> {
        let rate = clip.playback.rate();
        if !duration_seconds.is_finite() || duration_seconds <= 0. { return None; }
        let duration = duration_seconds / seconds_per_frame;
        let offset = clip.source_start_frame as f64;
        let looped = clip.playback.looped;
        if crate::speed::animated(clip) {
            let mut crossings = Vec::new();
            let sign = if crate::speed::reverse(clip) { -1. } else { 1. };
            let mut pos = offset + clip.speed_offset;
            if looped {
                for local in 0..clip.duration_frames {
                    let next = pos + sign * crate::speed::rate(clip, local as f64 + 0.5);
                    let boundary = if next > pos { (pos / duration).floor() + 1. } else { (pos / duration).ceil() - 1. };
                    let fraction = (boundary * duration - pos) / (next - pos);
                    if (0.0..=1.).contains(&fraction) {
                        let frame = local + fraction.round() as u64;
                        if crossings.last() != Some(&frame) { crossings.push(frame); }
                        if (next - boundary * duration).abs() >= duration && frame == local {
                            crossings.push(local + 1);
                        }
                    }
                    pos = next;
                }
            } else if let Some(end) = crate::speed::exhausted(clip, duration) {
                crossings.push(end.round() as u64);
            }
            if clip.echo.tail() > 0. {
                let last = crossings.last().copied().unwrap_or(0);
                crossings.push(last.saturating_add((clip.echo.tail() / seconds_per_frame).round() as u64));
            }
            return Some(Self { crossings: Some(crossings), first: 0., period: None, echo: 0. });
        }
        if rate == 0. { return None; }
        let first = (duration - if looped { offset.rem_euclid(duration) } else { offset }) / rate;
        Some(Self {
            crossings: None, first,
            period: looped.then_some(duration / rate),
            echo: clip.echo.tail() / seconds_per_frame,
        })
    }

    // Jump straight to the cycle at the viewport or drag cursor.
    fn from(&self, frame: u64) -> impl Iterator<Item = u64> + Clone {
        let crossings = self.crossings.as_deref().unwrap_or_default();
        let index = crossings.partition_point(|&n| n <= frame).saturating_sub(1);
        let cycle = self.period.map_or(0., |period| ((frame as f64 - self.first) / period).floor().max(0.));
        let fixed = (0..).map(move |i: u64| {
            let delta = self.period.map_or(i as f64 * self.echo, |period| (cycle + i as f64) * period);
            (self.first + delta).round() as u64
        }).take(if self.crossings.is_some() { 0 } else if self.period.is_some() { usize::MAX } else { 1 + usize::from(self.echo > 0.) });
        fixed.chain(crossings[index..].iter().copied())
    }

    pub(super) fn near(&self, local_frame: u64) -> impl Iterator<Item = u64> {
        self.from(local_frame).take(2).filter(|&n| n > 0)
    }

    pub(super) fn visible(&self, start: u64, end: u64, scale: f32) -> impl Iterator<Item = u64> {
        let lines = self.from(start).take(1000).take_while(move |&n| n < end)
            .filter(move |&n| n > 0 && n >= start);
        let mut previous = 0;
        let dense = lines.clone().any(|n| {
            let gap = n - previous;
            previous = n;
            gap as f32 * scale < 2.
        });
        lines.take(if dense { 0 } else { 1000 })
    }
}

pub(super) struct Targets {
    boundaries: Vec<u64>,
    offsets: Vec<i128>,
    grid: Option<crate::timeline_grid::Spacing>,
}

impl Targets {
    pub(super) fn new(
        project: &Project,
        moving_edges: impl Iterator<Item = u64>,
        exclude: impl Fn(u64) -> bool,
        playhead: u64,
        anchor: u64,
        layer: usize,
        layer_distance: usize,
        include_excluded_keyframes: bool,
    ) -> Self {
        let mut boundaries = vec![0, playhead];
        for track in project.tracks.iter().enumerate()
            .filter_map(|(index, track)| (track.visible && index.abs_diff(layer) <= layer_distance).then_some(track))
        {
            for run in track.clips.chunk_by(crate::regenerate::matching_poses) {
                let clip = &run[0];
                if clip.hidden { continue; }
                let excluded = exclude(clip.id);
                if !excluded {
                    boundaries.extend(edges(run));
                }
                if !excluded || include_excluded_keyframes {
                    boundaries.extend(clip.animation_frames());
                }
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();

        let mut offsets: Vec<_> = moving_edges
            .map(|edge| i128::from(edge) - i128::from(anchor))
            .collect();
        offsets.sort_unstable();
        offsets.dedup();
        let grid = project.grid.filter(|grid| grid.enabled).map(|grid| grid.spacing(project));
        Self { boundaries, offsets, grid }
    }

    pub(super) fn closest(
        &self,
        proposed: u64,
        minimum: u64,
        maximum: u64,
        pixels_per_frame: f32,
        snap_distance: f32,
    ) -> Option<(u64, u64)> {
        if minimum > maximum || !pixels_per_frame.is_finite() || pixels_per_frame <= 0.0
            || !snap_distance.is_finite() || snap_distance < 0.0
        {
            return None;
        }

        let proposed = i128::from(proposed);
        let mut best = None;
        for &offset in &self.offsets {
            let edge = (proposed + offset).clamp(0, i128::from(u64::MAX)) as u64;
            let guides = self.grid.into_iter().flat_map(|grid| grid.neighbors(edge, pixels_per_frame));
            for boundary in self.boundaries.iter().copied().chain(guides) {
                let anchor = i128::from(boundary) - offset;
                if anchor < i128::from(minimum) || anchor > i128::from(maximum) {
                    continue;
                }
                let distance = (anchor - proposed).abs();
                if (distance as f64) * f64::from(pixels_per_frame) > f64::from(snap_distance) {
                    continue;
                }
                let candidate = (distance, boundary, anchor as u64);
                if best.map_or(true, |current| candidate < current) {
                    best = Some(candidate);
                }
            }
        }
        best.map(|(_, boundary, anchor)| (anchor, boundary))
    }
}

#[cfg(test)]
mod tests {
    use super::Targets;

    #[test]
    fn negative_frame_shift_saturates_before_u64_conversion() {
        use crate::document::{clip, ClipKind, Project, Track};
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
        project.tracks[0].clips.push(clip(1, "moving", 5, 2, ClipKind::Video));
        project.tracks[1].clips.push(clip(2, "blocking", 0, 2, ClipKind::Video));
        assert_eq!(super::legal_layer_delta(&project, &[1].into(), 1, -10), 0);
        assert_eq!(super::legal_layer_delta(&project, &[1].into(), 1, i128::MIN), 0);
    }

    #[test]
    fn blocked_group_move_stays_at_original_layers() {
        use crate::document::{clip, ClipKind, Project, Track};
        let mut project = Project::sample();
        project.tracks = vec![
            Track::empty_layer(1),
            Track::empty_layer(2),
            Track::empty_layer(3),
        ];
        project.tracks[0].clips.push(clip(1, "first", 10, 10, ClipKind::Video));
        project.tracks[1].clips.push(clip(2, "second", 30, 10, ClipKind::Video));
        project.tracks[2].clips.push(clip(3, "blocking", 35, 10, ClipKind::Video));
        let ids = [1, 2].into();
        assert_eq!(super::legal_layer_delta(&project, &ids, 1, 15), 1);
        assert_eq!(super::legal_layer_delta(&project, &ids, 1, 0), 0);
        assert_eq!(project.tracks[0].clips[0].start_frame, 10);
        assert_eq!(project.tracks[1].clips[0].start_frame, 30);
    }

    #[test]
    fn trim_stops_beyond_interior_keyframes() {
        use crate::document::{clip, ClipKind};
        let mut item = clip(1, "trim", 10, 50, ClipKind::Video);
        item.shared_keyframes.push(40);
        assert_eq!(super::trim_limits(&item, false, 11, u64::MAX), (41, u64::MAX));
        assert_eq!(super::trim_limits(&item, true, 0, 60), (0, 39));
    }

    #[test]
    fn content_boundaries_follow_rate_offset_and_viewport_without_accumulating_drift() {
        use crate::document::{clip, ClipKind};
        let mut item = clip(1, "scene", 10, 60, ClipKind::Video);
        item.playback.percent = -200.;
        item.source_start_frame = 10;
        let bounds = |item: &super::Clip| super::ContentBoundaries::new(item, 2., 1. / 30.).unwrap();
        assert_eq!(bounds(&item).visible(0, 60, 1.).collect::<Vec<_>>(), [25]);
        assert_eq!(bounds(&item).visible(0, 25, 1.).next(), None);
        item.playback.looped = true;
        item.source_start_frame = 130;
        assert_eq!(bounds(&item).visible(0, 60, 1.).collect::<Vec<_>>(), [25, 55]);
        assert_eq!(bounds(&item).visible(300_000, 300_060, 1.).collect::<Vec<_>>(), [300_025, 300_055]);
        assert_eq!(bounds(&item).near(300_053).collect::<Vec<_>>(), [300_025, 300_055]);
        assert_eq!(bounds(&item).visible(0, 60, 0.05).next(), None);
        item.playback.percent = 0.;
        assert!(super::ContentBoundaries::new(&item, 2., 1. / 30.).is_none());
    }

    #[test]
    fn speed_reversal_crosses_the_same_source_boundary_twice() {
        use crate::document::{clip, ClipKind, InterpolationMode, Keyframe};
        let mut item = clip(1, "loop", 10, 12, ClipKind::Video);
        item.playback.looped = true;
        item.speed_keyframes = [(10, 200.), (15, -100.)].into_iter()
            .map(|(frame, value)| Keyframe { frame, value, interpolation: InterpolationMode::Step }).collect();
        let bounds = super::ContentBoundaries::new(&item, 8., 1.).unwrap();
        assert_eq!(bounds.visible(0, 12, 2.).collect::<Vec<_>>(), [4, 7]);
        assert_eq!(bounds.near(6).collect::<Vec<_>>(), [4, 7]);
    }

    #[test]
    fn grouped_mouth_changes_are_not_visible_snap_edges() {
        use crate::document::{clip, ClipKind, Project, Track};
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1)];
        for (id, start, name, source) in [(1, 10, "Mouth closed", "closed.png"), (2, 30, "Mouth open", "open.png")] {
            let mut pose = clip(id, name, start, 20, ClipKind::Image);
            pose.group_id = Some(1);
            pose.source = Some(source.into());
            project.tracks[0].clips.push(pose);
        }
        let ids = [1, 2].into();
        assert_eq!(super::moving_edges(&project, &ids).collect::<Vec<_>>(), [10, 50]);
        assert_eq!(crate::playback_clock::edit_point(&project, 10, true), 50);
        assert_eq!(crate::playback_clock::edit_point(&project, 50, false), 10);
        let stationary = Targets::new(&project, [0].into_iter(), |_| false, 0, 0, 0, 0, false);
        assert_eq!(stationary.closest(29, 0, 100, 1., 4.), None);
        assert_eq!(stationary.closest(48, 0, 100, 1., 4.), Some((50, 50)));
        let moving = Targets::new(&project, super::moving_edges(&project, &ids), |_| true, 100, 10, 0, 0, false);
        assert_eq!(moving.closest(79, 0, 100, 1., 4.), None);
        assert_eq!(moving.closest(61, 0, 65, 1., 4.), Some((60, 100)));
        project.tracks[0].clips[1].group_id = None;
        assert_eq!(crate::playback_clock::edit_point(&project, 10, true), 30);
        assert_eq!(crate::playback_clock::edit_point(&project, 50, false), 30);
        let separate = Targets::new(&project, [0].into_iter(), |_| false, 0, 0, 0, 0, false);
        assert_eq!(separate.closest(29, 0, 100, 1., 4.), Some((30, 30)));
    }

    #[test]
    fn snap_grid_follows_visible_beats_and_undo() {
        use crate::document::{History, EditCommand, Project};
        let mut project = Project::sample();
        project.tracks.clear();
        let mut history = History::default();
        let grid = crate::timeline_grid::Grid::parse("120bpm 5 4").unwrap();
        history.execute(&mut project, EditCommand::SetGrid(grid)).unwrap();
        let snap = |p: &Project, zoom| Targets::new(p, [10, 20].into_iter(), |_| false, 0, 10, 0, 0, false)
            .closest(26, 0, 100, zoom, 2.);
        assert_eq!(snap(&project, 1.), Some((25, 35)));
        assert_eq!(snap(&project, 0.2), None);
        history.undo(&mut project).unwrap();
        assert_eq!(snap(&project, 1.), None);
    }

    #[test]
    fn snaps_either_group_edge_with_zoom_and_range_limits() {
        let targets = Targets {
            grid: None,
            boundaries: vec![100],
            offsets: vec![-10, 10],
        };

        assert_eq!(targets.closest(90, 0, 200, 1.0, 8.0), Some((90, 100)));
        assert_eq!(targets.closest(110, 0, 200, 1.0, 8.0), Some((110, 100)));
        let tied = Targets {
            grid: None,
            boundaries: vec![99, 101],
            offsets: vec![0],
        };
        assert_eq!(tied.closest(100, 0, 200, 1.0, 8.0), Some((99, 99)));
        assert_eq!(targets.closest(80, 0, 200, 1.0, 8.0), None);
        assert_eq!(targets.closest(92, 0, 200, 1.0, 8.0), Some((90, 100)));
        assert_eq!(targets.closest(92, 0, 200, 1.0, 1.0), None);
        assert_eq!(targets.closest(92, 0, 200, 5.0, 8.0), None);
        assert_eq!(targets.closest(90, 91, 200, 1.0, 8.0), None);
        assert_eq!(targets.closest(90, 0, 89, 1.0, 8.0), None);
    }
}
