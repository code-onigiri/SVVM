pub(crate) const PREVIEW_SPEEDS: [(u16, &str); 16] = [
    (25, "×0.25"), (50, "×0.5"), (75, "×0.75"), (100, "×1.0"),
    (125, "×1.25"), (150, "×1.5"), (175, "×1.75"), (200, "×2.0"),
    (250, "×2.5"), (300, "×3.0"), (350, "×3.5"), (400, "×4.0"),
    (500, "×5.0"), (600, "×6.0"), (700, "×7.0"), (800, "×8.0"),
];

pub fn frame_at(
    start_frame: u64,
    elapsed: std::time::Duration,
    fps_num: u32,
    fps_den: u32,
    end_frame: u64,
    speed: u16,
) -> u64 {
    let elapsed_nanos = elapsed.as_nanos();
    let advanced = elapsed_nanos
        .saturating_mul(fps_num.max(1) as u128)
        .saturating_mul(u128::from(speed))
        / (100_000_000_000u128 * fps_den.max(1) as u128);
    start_frame
        .saturating_add(advanced.min(u64::MAX as u128) as u64)
        .min(end_frame)
}

pub(crate) fn edit_point(project: &crate::document::Project, frame: u64, forward: bool) -> u64 {
    let boundaries = project.tracks.iter()
        .flat_map(|track| track.clips.chunk_by(crate::regenerate::matching_poses))
        .flat_map(crate::timeline_snap::edges);
    if forward {
        boundaries.filter(|&point| point > frame).min().unwrap_or(frame)
    } else {
        boundaries.filter(|&point| point < frame).max().unwrap_or(0)
    }
}

pub(crate) fn seek_origin(origin: u64, visible_frames: u64, frame: u64) -> u64 {
    origin.min(frame).max(frame.saturating_sub(visible_frames.saturating_sub(1)))
}

pub(crate) fn step_second(frame: u64, fps_num: u32, fps_den: u32, forward: bool) -> u64 {
    let seconds = (u64::from(fps_num) + u64::from(fps_den) / 2) / u64::from(fps_den.max(1));
    let frames = seconds.max(1);
    if forward { frame.saturating_add(frames) } else { frame.saturating_sub(frames) }
}

#[cfg(test)]
mod tests {
    use super::{edit_point, frame_at, step_second};
    use super::seek_origin;
    use std::time::Duration;

    #[test]
    fn resolves_rational_fps_and_clamps_overshoot() {
        assert_eq!(frame_at(10, Duration::from_secs(1), 30000, 1001, 100, 100), 39);
        assert_eq!(frame_at(98, Duration::from_secs(1), 30000, 1001, 100, 100), 100);
        assert_eq!(frame_at(10, Duration::from_secs(1), 30000, 1001, 100, 25), 17);
        assert_eq!(frame_at(10, Duration::from_millis(100), 30000, 1001, 100, 800), 33);
    }

    #[test]
    fn navigation_skips_to_strict_clip_boundaries_and_uses_timeline_fps() {
        let mut project = crate::document::Project::sample();
        project.tracks.truncate(1);
        project.tracks[0].clips.truncate(1);
        let clip = &mut project.tracks[0].clips[0];
        clip.start_frame = 13;
        clip.duration_frames = 40;
        assert_eq!(edit_point(&project, 0, true), 13);
        assert_eq!(edit_point(&project, 13, true), 53);
        assert_eq!(edit_point(&project, 53, true), 53);
        assert_eq!(edit_point(&project, 53, false), 13);
        assert_eq!(edit_point(&project, 13, false), 0);
        assert_eq!(step_second(8, 10, 1, true), 18);
        assert_eq!(step_second(8, 30_000, 1001, false), 0);
        assert_eq!(step_second(1, 30_000, 1001, true), 31);
    }

    #[test]
    fn timeline_scrolls_only_when_the_seek_target_leaves_the_viewport() {
        assert_eq!(seek_origin(100, 20, 100), 100);
        assert_eq!(seek_origin(100, 20, 119), 100);
        assert_eq!(seek_origin(100, 20, 120), 101);
        assert_eq!(seek_origin(100, 20, 20), 20);
        assert_eq!(seek_origin(100, 20, 0), 0);
        assert_eq!(seek_origin(0, 1, u64::MAX), u64::MAX);
    }
}
