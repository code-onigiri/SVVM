use super::*;
use crate::{
    export::{self, ExportSettings},
    export_range::{self, FrameRange},
};
use serde_json::{Value, json};
use std::{path::Path, sync::atomic::AtomicBool};

pub(super) fn register(list: &mut Vec<Value>) {
    add(list, "svvm_export_timestamps", "Export OBS chapters and Audacity labels as chronological timestamps for video descriptions. Use a new .txt file.",
        &["project", "output", "scene?"]);
    add(
        list,
        "svvm_export_items",
        "Export selected items to .exo or .object relative to the first item, or a transparent PNG or opaque JPEG at frame (defaults to playhead).",
        &["project", "output", "scene?", "ids", "frame?"],
    );
    add(
        list,
        "svvm_preview_frame",
        "Render a scene frame as PNG.",
        &["project", "output", "frame", "scene?", "playing?"],
    );
    add(
        list,
        "svvm_video_scopes",
        "Analyze a full output frame. PNG top: BT.709 luma waveform, Cb/Cr vectorscope and logarithmic RGB histogram; bottom: RGB parade.",
        &["project", "output", "frame", "scene?"],
    );
    add(
        list,
        "svvm_snapshot",
        "Render a full-resolution scene still as PNG or JPEG.",
        &["project", "output", "frame", "scene?", "alpha?"],
    );
    add(
        list,
        "svvm_export_video",
        "Export MP4, optionally with an inclusive frame range and video/audio bitrates in kbps (defaults 8000/192).",
        &[
            "project",
            "output",
            "scene?",
            "start_frame?",
            "end_frame?",
            "video_kbps?",
            "audio_kbps?",
        ],
    );
    add(
        list,
        "svvm_export_audio",
        "Export a scene mix to WAV, optionally limited to an inclusive frame range.",
        &["project", "output", "scene?", "start_frame?", "end_frame?"],
    );
    add(
        list,
        "svvm_export_stems",
        "Export time-aligned per-layer WAV files and a JSON manifest into a new workspace folder.",
        &["project", "output", "scene?"],
    );
    add(
        list,
        "svvm_waveform",
        "Write a CSV waveform peak envelope for an audio stream in a recording.",
        &["media", "output", "buckets", "audio_track_index?"],
    );
    add(
        list,
        "svvm_thumbnail",
        "Extract a PNG thumbnail from media at a timestamp in seconds.",
        &["media", "output", "seconds"],
    );
    add(
        list,
        "svvm_materials",
        "Write the project's media inventory as CSV.",
        &["project", "output"],
    );
    add(
        list,
        "svvm_dialogue_list",
        "Write the project's dialogue voice list as CSV.",
        &["project", "output"],
    );
    add(
        list,
        "svvm_export_ymmp",
        "Export .ymmp. bundle=true copies source media into a new sibling .media folder and freezes voices.",
        &["project", "output", "bundle?"],
    );
}

fn frame_range(args: &Value, project: &Project, scene: usize) -> Result<Option<FrameRange>, String> {
    match (
        args.get("start_frame").and_then(Value::as_u64),
        args.get("end_frame").and_then(Value::as_u64),
    ) {
        (None, None) => Ok(None),
        (Some(start), Some(end)) => FrameRange::from_inclusive(start, end)
            .and_then(|range| {
                range.validate(export_range::scene_frames(
                    project.scene(scene).ok_or("Scene not found")?,
                ))
            })
            .map(Some),
        _ => Err("start_frame and end_frame must be supplied together".into()),
    }
}

fn extension(output: &Path, expected: &[&str]) -> Result<(), String> {
    let ext = output.extension().and_then(|value| value.to_str()).unwrap_or("");
    if expected.iter().any(|candidate| ext.eq_ignore_ascii_case(candidate)) {
        Ok(())
    } else {
        Err(format!("Expected a .{} output", expected.join(" or .")))
    }
}

pub(super) fn call(name: &str, root: &Path, args: &Value, project: &mut Project) -> Result<Value, String> {
    if matches!(name, "svvm_preview_frame" | "svvm_video_scopes" | "svvm_snapshot" | "svvm_export_video" | "svvm_export_items") {
        let mut checked = std::collections::HashSet::new();
        for effect in std::iter::once(&*project).chain(&project.additional_scenes)
            .flat_map(|scene| &scene.tracks).flat_map(|track| &track.clips)
            .filter_map(|clip| clip.plugin_effect.as_ref()) {
            for (plugin, command, enabled) in std::iter::once((&effect.plugin, &effect.command, effect.enabled))
                .chain(effect.stack.iter().map(|row| (&row.plugin, &row.command, row.enabled))) {
                if enabled && checked.insert((plugin, command)) {
                    if std::env::var("SVVM_MCP_PLUGINS").as_deref() != Ok("1") {
                        return Err("Plugin rendering requires SVVM_MCP_PLUGINS=1".into());
                    }
                    require_exposed(plugin, command)?;
                }
            }
        }
    }
    let scene = args["scene"].as_u64().unwrap_or(0) as usize;
    let frame = args["frame"].as_u64().unwrap_or(0);
    let output = root.join(text(args, "output"));
    match name {
        "svvm_preview_frame" => {
            extension(&output, &["png"])?;
            publish(&output, |temp| {
                crate::scene_render::preview(
                    project,
                    scene,
                    frame,
                    temp,
                    args["playing"].as_bool().unwrap_or(false),
                )
            })
        }
        "svvm_video_scopes" => {
            extension(&output, &["png"])?;
            let (png, stats) = crate::scopes::render(project, scene, frame)?;
            let mut data = publish(&output, |temp| fs::write(temp, png).map_err(|e| e.to_string()))?;
            data["summary"] = Value::String(stats);
            Ok(data)
        }
        "svvm_snapshot" => {
            extension(&output, &["png", "jpg", "jpeg"])?;
            publish(&output, |temp| {
                crate::scene_render::snapshot(
                    project,
                    scene,
                    frame,
                    temp,
                    args["alpha"].as_bool().unwrap_or(false),
                )
            })
        }
        "svvm_export_video" => {
            extension(&output, &["mp4"])?;
            let range = frame_range(args, project, scene)?;
            let rate = |key: &str, default| {
                u32::try_from(args[key].as_u64().unwrap_or(default)).map_err(|_| format!("Invalid {key}"))
            };
            let settings = ExportSettings {
                video_bitrate_kbps: rate("video_kbps", 8000)?,
                audio_bitrate_kbps: rate("audio_kbps", 192)?,
            };
            settings.validate()?;
            publish(&output, |temp| {
                crate::scene_render::export(project, scene, temp, settings, &AtomicBool::new(false), range, |_| {})
            })
        }
        "svvm_export_audio" => {
            extension(&output, &["wav"])?;
            let range = frame_range(args, project, scene)?;
            publish(&output, |temp| {
                export::export_scene_wav(project, scene, temp, &AtomicBool::new(false), range, |_| {})
            })
        }
        "svvm_waveform" => {
            extension(&output, &["csv"])?;
            let source = input(root, text(args, "media"))?;
            let buckets = number(args, "buckets");
            if !(1..=16_384).contains(&buckets) {
                return Err("buckets must be 1–16384".into());
            }
            let (_, info) = svvm_renderer::import_info(&source)?;
            let index = audio_track_index(args, info.audio_streams)?;
            if info.audio_streams == 0 { return Err("Media has no audio stream".into()); }
            let duration = info.duration.ok_or("Missing media duration")?;
            let (_, peaks) = crate::waveform::decode_track(&source, index.saturating_sub(1), duration, buckets as usize)?;
            publish(&output, |temp| {
                let mut data = String::from("bucket,peak\n");
                for (index, value) in peaks.iter().enumerate() {
                    data.push_str(&format!("{index},{value}\n"));
                }
                std::fs::write(temp, data).map_err(|error| error.to_string())
            })
        }
        "svvm_thumbnail" => {
            extension(&output, &["png"])?;
            let source = input(root, text(args, "media"))?;
            let seconds = args["seconds"].as_f64().ok_or("Invalid seconds")?;
            publish(&output, |temp| crate::thumbnail::write(&source, seconds, temp))
        }
        "svvm_export_items" => {
            let ids = args["ids"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
            let frame = args["frame"].as_u64().unwrap_or(project.scene(scene).ok_or("Unknown scene")?.current_frame);
            publish(&output, |temp| crate::item_export::save(project, scene, ids, temp, frame))
        }
        "svvm_export_stems" => {
            let summary = crate::stems::export(project, scene, &output)?;
            Ok(json!({"output":args["output"], "summary":summary}))
        }
        "svvm_export_timestamps" => {
            extension(&output, &["txt"])?;
            let text = crate::labels::timestamps(project.scene(scene).ok_or("Scene not found")?)?;
            let mut result = publish(&output, |temp| fs::write(temp, &text).map_err(|e| e.to_string()))?;
            result["timestamps"] = Value::String(text);
            Ok(result)
        }
        "svvm_materials" => {
            extension(&output, &["csv"])?;
            publish(&output, |temp| {
                std::fs::write(temp, crate::media_inventory::render(project)).map_err(|e| e.to_string())
            })
        }
        "svvm_dialogue_list" => {
            extension(&output, &["csv"])?;
            publish(&output, |temp| {
                std::fs::write(temp, crate::voice_list::render(project)).map_err(|e| e.to_string())
            })
        }
        "svvm_export_ymmp" => {
            extension(&output, &["ymmp"])?;
            if args["bundle"] == true {
                crate::ymmp_export::write_bundle(std::mem::replace(project, blank()), &output)?;
            } else {
                crate::ymmp_export::write(project, &output)?;
            }
            Ok(json!({"output":output.file_name().and_then(|name| name.to_str())}))
        }
        _ => Err("Unknown render tool".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inclusive_range_must_have_both_bounds_and_fit_scene() {
        let mut project = blank();
        project.tracks[0]
            .clips
            .push(document::clip(1, "title", 0, 10, ClipKind::Text));
        assert_eq!(
            frame_range(&json!({"start_frame":3,"end_frame":9}), &project, 0)
                .unwrap()
                .unwrap()
                .len(),
            7
        );
        for args in [
            json!({"start_frame":1}),
            json!({"end_frame":7}),
            json!({"start_frame":0,"end_frame":10}),
        ] {
            assert!(frame_range(&args, &project, 0).is_err());
        }
    }
}
