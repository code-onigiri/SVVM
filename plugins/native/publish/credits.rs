use crate::document::{ClipKind, Project};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, io::Write, path::Path};

#[derive(Deserialize)]
struct Credit {
    author: String,
    url: String,
    credit: String,
    work_id: String,
    confirmed: bool,
}

pub(crate) fn export(project: &Project, metadata: &Path, output: &Path) -> Result<(), String> {
    let raw: BTreeMap<String, Credit> = serde_json::from_slice(
        &fs::read(metadata).map_err(|e| format!("Could not read credits metadata: {e}"))?,
    ).map_err(|e| format!("Invalid credits metadata: {e}"))?;
    let missing = Credit { author: "未登録".into(), credit: String::new(), url: String::new(), work_id: String::new(), confirmed: false };
    let mut used = BTreeMap::<&str, (&Credit, Vec<String>)>::new();
    let mut pending = vec![(project.selected_timeline_index, 0, u64::MAX)];
    while let Some((index, from, to)) = pending.pop() {
        let scene = project.scene(index).ok_or("missing scene")?;
        for track in scene.tracks.iter().filter(|t| t.visible) {
            for clip in &track.clips {
                let start = clip.start_frame.max(from);
                let end = (clip.start_frame + clip.duration_frames).min(to);
                if clip.hidden || start >= end || (track.muted && matches!(clip.kind, ClipKind::Audio)) { continue; }
                if let Some(target) = clip.scene_ref {
                    let offset = clip.source_start_frame;
                    pending.push((target, offset.saturating_add(start - clip.start_frame), offset.saturating_add(end - clip.start_frame)));
                    continue;
                }
                if !matches!(clip.kind, ClipKind::Video | ClipKind::Audio | ClipKind::Image) { continue; }
                let Some(source) = &clip.source else { continue };
                let seconds = (end - start) as f64 * scene.frame_rate_den as f64 / scene.frame_rate_num as f64;
                let entry = used.entry(source).or_insert_with(|| (raw.get(source).unwrap_or(&missing), Vec::new()));
                entry.1.push(format!("{}: {start}–{end} ({seconds:.3}s)", scene.title));
            }
        }
    }
    let mut description = Vec::new();
    let mut parents = Vec::new();
    let mut unconfirmed = Vec::new();
    for (source, (credit, uses)) in &used {
        let line = format!("{} — {} ({}) [{}] — {}", credit.author, credit.credit, credit.url, source, uses.join(", "));
        description.push(line.clone());
        if !credit.work_id.is_empty() { parents.push(format!("{} — {} ({})", credit.work_id, credit.author, credit.url)); }
        if !credit.confirmed { unconfirmed.push(line); }
    }
    parents.sort();
    parents.dedup();
    let report = format!("概要欄\n{}\n\n親作品\n{}\n\n未確認\n{}\n",
        description.join("\n"), parents.join("\n"), unconfirmed.join("\n"));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(output)
        .map_err(|e| format!("Could not create credits report: {e}"))?;
    file.write_all(report.as_bytes()).map_err(|e| format!("Could not write credits report: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, track, ClipKind, TrackKind};

    #[test]
    fn exports_media_usage_and_preserves_existing_output() {
        let dir = std::env::temp_dir().join(format!("svvm-credits-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let metadata = dir.join("credits.json");
        let output = dir.join("report.txt");
        fs::write(&metadata, r#"{"asset.png":{"author":"A","url":"https://example.test","credit":"CC BY","work_id":"work-1","confirmed":false}}"#).unwrap();
        let mut project = Project::sample();
        let mut media = clip(1, "asset", 30, 60, ClipKind::Image);
        media.source = Some("asset.png".into());
        let mut text = clip(2, "caption", 0, 30, ClipKind::Text);
        text.source = Some("asset.png".into());
        project.tracks.push(track(3, "video", TrackKind::Video, vec![media, text]));
        export(&project, &metadata, &output).unwrap();
        let report = fs::read_to_string(&output).unwrap();
        assert!(report.contains("A — CC BY"));
        assert!(report.contains("work-1"));
        assert!(report.contains("未確認"));
        assert!(report.contains("2.000s"));
        assert!(!report.contains("caption:"));
        assert!(export(&project, &metadata, &output).is_err());
        assert_eq!(fs::read_to_string(&output).unwrap(), report);
        fs::remove_dir_all(dir).unwrap();
    }
}
