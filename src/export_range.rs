use crate::document::Project;

#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameRange {
    pub(crate) start: u64,
    pub(crate) end: u64,
}

impl FrameRange {
    pub(crate) fn from_inclusive(start: u64, last: u64) -> Result<Self, String> {
        if start > last {
            return Err("開始フレームは終了フレーム以下にしてください。".into());
        }
        let end = last.checked_add(1).ok_or("終了フレームが大きすぎます。")?;
        Ok(Self { start, end })
    }

    pub(crate) fn validate(self, length: u64) -> Result<Self, String> {
        if self.start >= self.end || self.end > length {
            return Err("書き出し範囲はタイムライン内で指定してください。".into());
        }
        Ok(self)
    }

    pub(crate) fn len(self) -> u64 {
        self.end - self.start
    }

    pub(crate) fn intersects(self, start: u64, duration: u64) -> bool {
        start < self.end && start.saturating_add(duration) > self.start
    }

    pub(crate) fn samples(self, scene: &Project, rate: u32) -> Result<std::ops::Range<u64>, String> {
        let rate = u128::from(rate) * u128::from(scene.frame_rate_den);
        let fps = u128::from(scene.frame_rate_num);
        let boundary = |frame| u64::try_from((u128::from(frame) * rate + fps / 2) / fps)
            .map_err(|_| "音声の書き出し範囲が大きすぎます。".to_owned());
        Ok(boundary(self.start)?..boundary(self.end)?)
    }
}

pub(crate) fn scene_frames(scene: &Project) -> u64 {
    scene.tracks.iter().flat_map(|track| &track.clips)
        .map(|clip| clip.start_frame.saturating_add(clip.duration_frames))
        .max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_range_includes_the_last_frame_without_crossing_the_scene_end() {
        let range = FrameRange::from_inclusive(2, 2).unwrap().validate(3).unwrap();
        assert_eq!(range.len(), 1);
        assert!(range.intersects(2, 1));
        assert!(!range.intersects(1, 1));
        assert!(!range.intersects(3, 1));
        assert!(range.validate(2).is_err());
        assert!(FrameRange::from_inclusive(3, 2).is_err());
        assert!(FrameRange::from_inclusive(2, u64::MAX).is_err());
    }
}
