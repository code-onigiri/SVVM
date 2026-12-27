pub const PREVIEW_SPEEDS: [(u16, &str); 16] = [
    (25, "×0.25"), (50, "×0.5"), (75, "×0.75"), (100, "×1.0"),
    (125, "×1.25"), (150, "×1.5"), (175, "×1.75"), (200, "×2.0"),
    (250, "×2.5"), (300, "×3.0"), (350, "×3.5"), (400, "×4.0"),
    (500, "×5.0"), (600, "×6.0"), (700, "×7.0"), (800, "×8.0"),
];

pub fn edit_point(project: &crate::document::Project, frame: u64, forward: bool) -> u64 {
    let boundaries = project.tracks.iter()
        .flat_map(|track| track.clips.chunk_by(crate::document::matching_poses))
        .flat_map(crate::timeline_snap::edges);
    crate::time::edit_point(boundaries, frame, forward)
}

#[cfg(test)]
mod tests {
    use super::edit_point;

    #[test]
    fn navigation_skips_to_strict_clip_boundaries() {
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
    }
}
