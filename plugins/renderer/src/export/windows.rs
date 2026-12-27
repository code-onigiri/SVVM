use super::*;
use std::io::{PipeReader, PipeWriter, Read};

pub(super) enum Pass {
    Direct,
    Pictures(PipeWriter),
    Encode(PipeReader),
}

// A disabled overlay still owns its scaler, thread pool and last RGBA picture.
// Partition by the number of distinct planes, not elapsed seconds. Never cut
// a simultaneous stack or restart a filter whose state depends on its history.
pub(super) fn plan(clips: &[(&crate::document::Track, &Clip)], span: FrameRange) -> Vec<FrameRange> {
    const PLANES: usize = 36;
    if clips.len() <= PLANES { return Vec::new(); }
    let mut starts = Vec::new();
    for &(_, c) in clips {
        if matches!(c.kind, ClipKind::Audio) { continue; }
        if c.transition.is_some() || c.layer_item.is_some() || c.clipping || c.matte.is_some() || !c.blend.is_normal()
            || c.timer.is_some() || animated_effects(c) || crate::speed::animated(c)
            || c.playback.percent != 100. || c.playback.looped {
            return Vec::new();
        }
        starts.push((c.start_frame.max(span.start), c.start_frame.saturating_add(c.duration_frames)));
    }
    if starts.len() <= PLANES { return Vec::new(); }
    starts.sort_unstable();
    let mut result = Vec::new();
    let mut start = span.start;
    let mut ends = Vec::new();
    for batch in starts.chunk_by(|a,b| a.0 == b.0) {
        let at = batch[0].0;
        if ends.len() + batch.len() > PLANES && at > start && ends.iter().any(|&end| end <= at) {
            result.push(FrameRange { start, end: at });
            ends.retain(|&end| end > at);
            start = at;
        }
        ends.extend(batch.iter().map(|&(_,end)| end));
    }
    if !result.is_empty() { result.push(FrameRange { start, end: span.end }); }
    result
}

// Overlay truncates (W-w)/2 + offset to a pixel. For integer raster sizes
// the center is integral or half-integral; include both sides of exact hits
// (truncation is toward zero). Only sample cheap, slow linear translations.
fn motion_changes(c: &Clip, span: FrameRange, events: &mut Vec<(u64, u64)>) -> bool {
    if span.len() > 16_384 || !c.effects.is_empty() || !c.scale_keyframes.is_empty()
        || !c.rotation_keyframes.is_empty() || !c.opacity_keyframes.is_empty()
        || !c.z_keyframes.is_empty() || export_projection(c) != Some(1.) { return false; }
    for keys in [&c.position_x_keyframes, &c.position_y_keyframes] {
        if keys.is_empty() { continue; }
        let [a, b] = keys.as_slice() else { return false; };
        if !matches!(a.interpolation, svvm_core::animation::InterpolationMode::Linear)
            || a.value.fract() != 0. || b.value.fract() != 0. || b.frame <= a.frame
            || (b.value - a.value).abs() * 4. >= (b.frame - a.frame) as f32 { return false; }
        let cell = |frame: u64| {
            let t = (frame - a.frame) as f64 / (b.frame - a.frame) as f64;
            let x = 2. * (f64::from(a.value) + (f64::from(b.value) - f64::from(a.value)) * t);
            (x.floor(), x.ceil())
        };
        let first = span.start.max(a.frame);
        let last = (span.end - 1).min(b.frame);
        let mut prev = cell(first);
        for frame in first + 1..=last {
            let next = cell(frame);
            if next != prev { events.push((frame, frame)); }
            prev = next;
        }
    }
    true
}

// Compose the bottom stack only when it changes. PTS stays on the absolute
// project clock; restore the missing frames before a continuous source or
// animated foreground. Keep both endpoints so fps has an exact EOF.
pub(super) fn sparse(
    clips: &[(&crate::document::Track, &Clip)], span: FrameRange,
    continuous: impl Fn(&Clip) -> bool,
    poses: Option<&std::collections::HashMap<u64, stills::Run>>,
) -> Option<(usize, String)> {
    if span.len() < 4 || clips.iter().any(|(_, c)| c.transition.is_some() || c.layer_item.is_some()
        || c.clipping || c.matte.is_some() || !c.blend.is_normal() || c.timer.is_some()) { return None; }
    let mut intervals = vec![(span.start, span.start), (span.end - 1, span.end - 1)];
    let mut stop = clips.len();
    let mut count = 0;
    for (i, &(_, c)) in clips.iter().enumerate() {
        if matches!(c.kind, ClipKind::Audio) || !span.intersects(c.start_frame, c.duration_frames) { continue; }
        let keys = [&c.scale_keyframes, &c.position_x_keyframes, &c.position_y_keyframes,
            &c.rotation_keyframes, &c.opacity_keyframes, &c.z_keyframes];
        let lo = keys.iter().filter_map(|k| k.first()).map(|k| k.frame).min().unwrap_or(span.end).max(span.start);
        let hi = keys.iter().filter_map(|k| k.last()).map(|k| k.frame).max().unwrap_or(0).min(span.end - 1);
        let run = poses.and_then(|p| p.get(&c.id));
        if c.fade != Default::default() || (run.is_none() && continuous(c))
            || animated_effects(c) || c.effects.iter().filter_map(ClipEffect::active).any(|e| !e.keys().is_empty())
            || shape_video_needed(c)
            || matches!(c.kind, ClipKind::Text) && (c.text_style.as_ref().is_some_and(TextStyle::typewriter)
                || crate::caption_tags::for_render(c).is_some()) {
            stop = i;
            break;
        }
        if hi.saturating_sub(lo) > span.len() / 2 {
            let keep = intervals.len();
            if poses.is_none() || !motion_changes(c, span, &mut intervals) {
                intervals.truncate(keep);
                stop = i;
                break;
            }
        } else if lo <= hi { intervals.push((lo, hi)); }
        if let Some(run) = run {
            for f in run.changes(span) {
                intervals.push((f, f));
                if intervals.len() > 1024 { return None; }
            }
        }
        for f in [c.start_frame, c.start_frame.saturating_add(c.duration_frames)] {
            if (span.start..span.end).contains(&f) { intervals.push((f, f)); }
        }
        count += 1;
    }
    if count < 2 { return None; }
    intervals.sort_unstable();
    let mut ranges: Vec<(u64,u64)> = Vec::new();
    for (lo,hi) in intervals {
        if let Some(last) = ranges.last_mut().filter(|last| last.1 + 1 >= lo) {
            last.1 = last.1.max(hi);
        } else { ranges.push((lo,hi)); }
    }
    if ranges.len() > 512 || ranges.iter().map(|(l,h)| h-l+1).sum::<u64>() > span.len()/2 { return None; }
    let expression = ranges.iter().map(|(l,h)| format!("between(n,{},{})", l-span.start, h-span.start))
        .collect::<Vec<_>>().join("+");
    Some((stop, expression))
}

// One continuous encoder and audio graph. The pipe transports raw pictures,
// not encoded segments: no intermediate files, GOP resets or AAC priming gaps.
pub(super) fn render(
    parts: &[FrameRange], range: Option<FrameRange>, output: &Path, assets: &Path, cancel: &AtomicBool,
    lookahead_bytes_per_frame: Option<u64>, mut progress: impl FnMut(u64),
    graph: impl Fn(Option<FrameRange>, Pass, &Path, &mut dyn FnMut(u64)) -> Result<(), String> + Sync,
) -> Result<(), String> {
    let movie = assets.join("encoded").with_extension(output.extension().unwrap_or_default());
    let (reader, writer) = std::io::pipe().map_err(|e| format!("Could not create video pipe: {e}"))?;
    thread::scope(|scope| {
        let graph = &graph;
        let movie = &movie;
        let encode = scope.spawn(move || graph(range, Pass::Encode(reader), movie, &mut |_| {}));
        let lookahead = lookahead_bytes_per_frame.is_some()
            && thread::available_parallelism().is_ok_and(|n| n.get() >= 4);
        let pictures = parts.chunks(if lookahead { 2 } else { 1 }).try_for_each(|group| {
            if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.to_owned()); }
            let part = group[0];
            let pipe = writer.try_clone().map_err(|e| format!("Could not open video pipe: {e}"))?;
            // The OS pipe blocks the next graph once full. Only its setup
            // overlaps the current graph; no movie-sized queue or disk staging.
            let next = if let Some(&next) = group.get(1) {
                let (read, write) = std::io::pipe().map_err(|e| format!("Could not create lookahead pipe: {e}"))?;
                let producer = scope.spawn(move || graph(Some(next), Pass::Pictures(write), movie, &mut |_| {}));
                Some((read, producer))
            } else { None };
            let current = graph(Some(part), Pass::Pictures(pipe), movie, &mut |n| {
                progress(part.start - parts[0].start + n.min(part.len()));
            });
            let Some((mut read, producer)) = next else { return current; };
            let stride = lookahead_bytes_per_frame.unwrap();
            let copied = current.and_then(|_| {
                let mut bytes = 0;
                loop {
                    if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.to_owned()); }
                    let n = std::io::copy(&mut read.by_ref().take(15 * stride), &mut &writer)
                        .map_err(|e| format!("Could not forward lookahead pictures: {e}"))?;
                    if n == 0 { break; }
                    bytes += n;
                    progress(part.end - parts[0].start + bytes / stride);
                }
                Ok(bytes)
            });
            drop(read);
            let generated = producer.join().map_err(|_| "Lookahead picture thread failed")?;
            let bytes = copied?;
            generated?;
            if bytes != stride * group[1].len() { return Err("Incomplete lookahead video window".into()); }
            Ok(())
        });
        drop(writer);
        let _wait = profile::Timer::start("encoder_join_wait");
        let encoded = encode.join().map_err(|_| "Video encoder thread failed")?;
        pictures?;
        encoded?;
        if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.into()); }
        fs::rename(&movie, output).map_err(|e| format!("Could not finalize output file: {e}"))
    })
}
