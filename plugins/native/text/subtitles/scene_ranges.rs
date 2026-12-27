use crate::{
    document::{Clip, Project},
    export_range::FrameRange,
};

/// Emits parent-timeline spans whose referenced child frame is in `source`.
pub(super) fn ranges(
    parent: &Project,
    child: &Project,
    clip: &Clip,
    map: Option<&crate::speed::Map>,
    child_length: u64,
    source: FrameRange,
    visible: FrameRange,
    mut emit: impl FnMut(FrameRange) -> Result<(), String>,
) -> Result<(), String> {
    let start = visible.start.saturating_sub(clip.start_frame);
    let stop = visible.end.saturating_sub(clip.start_frame).min(clip.duration_frames);
    if start >= stop || child_length == 0 { return Ok(()); }
    if let Some(map) = map {
        let ratio = f64::from(parent.frame_rate_den) * f64::from(child.frame_rate_num)
            / (f64::from(parent.frame_rate_num) * f64::from(child.frame_rate_den));
        let reverse = crate::speed::reverse(clip);
        let mut run = None;
        for local in start..stop {
            let pos = map.position(clip, local as f64, child_length as f64 / ratio) * ratio;
            let frame = svvm_core::speed::sampled_frame(pos, reverse);
            if (source.start..source.end).contains(&frame) {
                run.get_or_insert(clip.start_frame + local);
            } else if let Some(start) = run.take() {
                emit(FrameRange { start, end: clip.start_frame + local })?;
            }
        }
        if let Some(start) = run { emit(FrameRange { start, end: clip.start_frame + stop })?; }
        return Ok(());
    }
    let raw = |local| crate::scene_render::unwrapped_frame(local, clip.source_start_frame, parent, child, clip.playback);
    let (from, to) = if clip.playback.percent < 0. {
        (child_length - source.end, child_length - source.start)
    } else {
        (source.start, source.end)
    };
    let absolute = |start, end| FrameRange { start: clip.start_frame + start, end: clip.start_frame + end };
    if !clip.playback.looped {
        let a = lower_bound(start, stop, |local| raw(local) >= from);
        let b = lower_bound(a, stop, |local| raw(local) >= to);
        if a < b { emit(absolute(a, b))?; }
        return Ok(());
    }
    if from == 0 && to == child_length { return emit(absolute(start, stop)); }

    // Seek directly to each run boundary. At high speed a single step can skip entire loops.
    let mut cursor = start;
    while cursor < stop {
        let frame = raw(cursor);
        let position = frame % child_length;
        let inside = from <= position && position < to;
        let cycle = frame - position;
        let next = if inside { cycle.checked_add(to) }
            else if position < from { cycle.checked_add(from) }
            else { cycle.checked_add(child_length).and_then(|n| n.checked_add(from)) };
        let end = next.map_or(stop, |boundary| {
            if cursor + 1 < stop && raw(cursor + 1) >= boundary { cursor + 1 }
            else { lower_bound(cursor + 1, stop, |local| raw(local) >= boundary) }
        });
        if inside { emit(absolute(cursor, end))?; }
        cursor = end;
    }
    Ok(())
}

fn lower_bound(mut lo: u64, mut hi: u64, mut predicate: impl FnMut(u64) -> bool) -> u64 {
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if predicate(mid) { hi = mid; } else { lo = mid + 1; }
    }
    lo
}

#[cfg(test)]
mod tests {
    use super::*;
    use svvm_core::{document::{clip, ClipKind, ClipPlayback}, scene::reference_frame};

    fn projects() -> (Project, Project) {
        let parent = Project { frame_rate_num: 24, frame_rate_den: 1, ..Project::sample() };
        let mut child = Project { frame_rate_num: 30, frame_rate_den: 1, ..Project::sample() };
        child.tracks.truncate(1);
        child.tracks[0].clips.truncate(1);
        child.tracks[0].clips[0].start_frame = 0;
        child.tracks[0].clips[0].duration_frames = 30;
        (parent, child)
    }

    #[test]
    fn maps_ranges_like_reference_across_rates_directions_and_loops() {
        let (parent, child) = projects();
        for (percent, looped, offset) in [(100., false, 0), (50., false, 2), (-150., false, 2), (100., true, 0),
            (-150., true, 2), (0., true, 5), (0., false, 0), (9800., true, 1), (-100., true, 30)] {
            let mut clip = clip(1, "scene", 7, 120, ClipKind::Video);
            clip.source_start_frame = offset;
            clip.playback = ClipPlayback { percent, looped, ..ClipPlayback::default() };
            let source = FrameRange { start: 4, end: 11 };
            let visible = FrameRange { start: 19, end: 103 };
            let mut actual = Vec::new();
            ranges(&parent, &child, &clip, None, 30, source, visible, |r| { actual.push(r); Ok(()) }).unwrap();
            let expected: Vec<_> = (visible.start..visible.end).filter(|&frame| {
                let got = reference_frame(frame - clip.start_frame, offset, &parent, &child, clip.playback);
                (source.start..source.end).contains(&got)
            }).collect();
            let expanded: Vec<_> = actual.into_iter().flat_map(|r| r.start..r.end).collect();
            assert_eq!(expanded, expected);
        }
    }

    #[test]
    fn reversing_through_a_subtitle_emits_both_visits() {
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let (parent, child) = projects();
        let mut clip = clip(1, "scene", 7, 10, ClipKind::Video);
        clip.speed_keyframes = [(7, 100.), (12, -100.)].into_iter()
            .map(|(frame, value)| Keyframe { frame, value, interpolation: InterpolationMode::Step }).collect();
        let map = crate::speed::Map::new(&clip).unwrap();
        let mut actual = Vec::new();
        ranges(&parent, &child, &clip, Some(&map), 30, FrameRange { start: 2, end: 4 },
            FrameRange { start: 7, end: 17 }, |r| { actual.push((r.start, r.end)); Ok(()) }).unwrap();
        assert_eq!(actual, [(9, 11), (14, 16)]);
    }

    #[test]
    fn skips_a_large_region_before_the_visible_clip() {
        let (parent, child) = projects();
        let mut clip = clip(1, "scene", 0, 1_000_000_020, ClipKind::Video);
        clip.playback.looped = true;
        let mut ranges_out = Vec::new();
        ranges(&parent, &child, &clip, None, 30, FrameRange { start: 0, end: 2 },
            FrameRange { start: 1_000_000_004, end: 1_000_000_012 }, |r| { ranges_out.push(r); Ok(()) }).unwrap();
        assert_eq!(ranges_out.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>(), [(1_000_000_008, 1_000_000_010)]);
    }
}
