use std::time::Duration;

/// Advance by whole frames at the given playback speed in percent.
pub fn frame_at(
    start_frame: u64,
    elapsed: Duration,
    fps_num: u32,
    fps_den: u32,
    end_frame: u64,
    speed: u16,
) -> u64 {
    let advanced = elapsed
        .as_nanos()
        .saturating_mul(u128::from(fps_num.max(1)))
        .saturating_mul(u128::from(speed))
        / (100_000_000_000 * u128::from(fps_den.max(1)));
    start_frame
        .saturating_add(advanced.min(u128::from(u64::MAX)) as u64)
        .min(end_frame)
}

/// Round down to the destination frame, rejecting invalid rates and overflow.
pub fn convert_timeline_frame(frame: u64, from: [u32; 2], to: [u32; 2]) -> Option<u64> {
    if from.contains(&0) || to.contains(&0) {
        return None;
    }
    let [old_num, old_den] = from.map(u128::from);
    let [new_num, new_den] = to.map(u128::from);
    u64::try_from(u128::from(frame) * old_den * new_num / (old_num * new_den)).ok()
}

pub fn edit_point(boundaries: impl Iterator<Item = u64>, frame: u64, forward: bool) -> u64 {
    if forward {
        boundaries.filter(|&point| point > frame).min().unwrap_or(frame)
    } else {
        boundaries.filter(|&point| point < frame).max().unwrap_or(0)
    }
}

pub fn seek_origin(origin: u64, visible_frames: u64, frame: u64) -> u64 {
    origin
        .min(frame)
        .max(frame.saturating_sub(visible_frames.saturating_sub(1)))
}

pub fn step_second(frame: u64, fps_num: u32, fps_den: u32, forward: bool) -> u64 {
    let frames = (u64::from(fps_num) + u64::from(fps_den) / 2) / u64::from(fps_den.max(1));
    if forward {
        frame.saturating_add(frames.max(1))
    } else {
        frame.saturating_sub(frames.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_rational_fps_and_clamps_overshoot() {
        assert_eq!(frame_at(10, Duration::from_secs(1), 30000, 1001, 100, 100), 39);
        assert_eq!(frame_at(98, Duration::from_secs(1), 30000, 1001, 100, 100), 100);
        assert_eq!(frame_at(10, Duration::from_secs(1), 30000, 1001, 100, 25), 17);
        assert_eq!(frame_at(10, Duration::from_millis(100), 30000, 1001, 100, 800), 33);
    }

    #[test]
    fn retiming_preserves_fractional_rates_and_rejects_invalid_frames() {
        assert_eq!(convert_timeline_frame(30, [30, 1], [30000, 1001]), Some(29));
        assert_eq!(convert_timeline_frame(30000, [30000, 1001], [30, 1]), Some(30030));
        assert_eq!(convert_timeline_frame(u64::MAX, [1, 1], [2, 1]), None);
        for invalid in [[0, 1], [1, 0]] {
            assert_eq!(convert_timeline_frame(1, invalid, [30, 1]), None);
            assert_eq!(convert_timeline_frame(1, [30, 1], invalid), None);
        }
    }

    #[test]
    fn navigation_skips_to_strict_boundaries_across_tracks() {
        let boundaries = [53, 13, 53, 75];
        assert_eq!(edit_point(boundaries.into_iter(), 13, true), 53);
        assert_eq!(edit_point(boundaries.into_iter(), 75, true), 75);
        assert_eq!(edit_point(boundaries.into_iter(), 53, false), 13);
        assert_eq!(edit_point(boundaries.into_iter(), 13, false), 0);
    }

    #[test]
    fn stepping_uses_rounded_timeline_fps_and_saturates() {
        assert_eq!(step_second(8, 10, 1, true), 18);
        assert_eq!(step_second(8, 30_000, 1001, false), 0);
        assert_eq!(step_second(1, 30_000, 1001, true), 31);
        assert_eq!(step_second(u64::MAX - 1, 30, 1, true), u64::MAX);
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
