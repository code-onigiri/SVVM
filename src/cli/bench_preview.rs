use crate::{
    document::{EditCommand, History, ItemReplacement, Project},
    export_range::scene_frames,
    preview_queue::Snapshot,
};
use std::{path::Path, time::Instant};

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_unstable_by(f64::total_cmp);
    (samples[(samples.len() - 1) / 2] + samples[samples.len() / 2]) / 2.
}

pub(super) fn run(path: &Path, samples: u64) -> Result<(), String> {
    if !(1..=120).contains(&samples) {
        return Err("Expected 1–120 preview samples".into());
    }
    let start = Instant::now();
    let mut project = Project::load(path)?;
    let load_ms = start.elapsed().as_secs_f64() * 1000.;
    let length = scene_frames(&project);
    let count = samples.min(length);
    let mut clips = project.tracks.iter().flat_map(|t| &t.clips);
    let clip_count = clips.clone().count();
    let id = clips
        .nth(clip_count / 2)
        .ok_or("No clips in the main scene")?
        .id;
    if count == 0 {
        return Err("Empty main scene".into());
    }
    // Warm up the renderer, not the measured frame cache.
    crate::plugins::preview::replace(&crate::plugins::registry::list()?);
    let snapshot = std::sync::Arc::new(project.clone());
    crate::preview_queue::render_frame(&snapshot, 0, 0, true, svvm_core::render::Backend::Auto)?;
    crate::preview_queue::invalidate_cache();
    let mut snapshot = Snapshot::benchmark(snapshot, count);
    let start = Instant::now();
    for frame in 0..count {
        snapshot.benchmark_frame(frame, true)?;
    }
    let fps = count as f64 / start.elapsed().as_secs_f64();
    // Do not charge speculative playback work to the first random seek.
    crate::preview_queue::finish_read_ahead();
    let mut seek = Vec::with_capacity(count as usize);
    let mut hits = Vec::with_capacity(count as usize);
    let mut edits = Vec::with_capacity(count as usize);
    let mut history = History::default();
    for i in 0..count {
        // Midpoint of each equal-length interval, including for a single sample.
        let frame = ((2 * i + 1) as u128 * length as u128 / (2 * count) as u128) as u64;
        project.current_frame = frame;
        for timings in [&mut seek, &mut hits] {
            let start = Instant::now();
            // As in the editor, only external providers see a serialized playhead.
            if crate::plugins::preview::active() {
                snapshot = Snapshot::benchmark(std::sync::Arc::new(project.clone()), length);
            }
            snapshot.benchmark_frame(frame, false)?;
            timings.push(start.elapsed().as_secs_f64() * 1000.);
        }
    }
    drop(snapshot);
    for _ in 0..count {
        let start = Instant::now();
        history.execute(
            &mut project,
            EditCommand::ReplaceItemFields {
                changes: vec![(id, ItemReplacement::Remark("SVVM benchmark".into()))],
            },
        )?;
        if !history.undo(&mut project)? {
            return Err("Benchmark could not undo edit".into());
        }
        edits.push(start.elapsed().as_secs_f64() * 1000.);
    }
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage initializes the whole output structure on success.
    let peak_kib = if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } == 0 {
        let rss = unsafe { usage.assume_init() }.ru_maxrss;
        Some(if cfg!(target_os = "macos") {
            rss / 1024
        } else {
            rss
        })
    } else {
        None
    };
    println!(
        "{}",
        serde_json::json!({
            "scene": 0, "clips": clip_count, "frames": length, "samples": count, "load_ms": load_ms,
            "playback_render_fps": fps, "seek_median_ms": median_ms(&mut seek),
            "repeat_seek_median_ms": median_ms(&mut hits), "edit_undo_median_ms": median_ms(&mut edits),
            "svvm_peak_rss_kib": peak_kib,
        })
    );
    Ok(())
}
