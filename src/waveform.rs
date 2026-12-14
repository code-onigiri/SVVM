use std::{
    io::{self, BufReader, Read},
    path::Path,
    process::{Command, Stdio},
};

const SAMPLE_RATE: usize = 8_000;
const MAX_BUCKETS: usize = 16_384;
const SAMPLES_PER_READ: usize = 16 * 1024;

/// Returns fixed peak amplitudes (0..=1) for equal-duration media buckets.
///
/// FFmpeg resamples to mono f32 PCM at 8 kHz. Samples are consumed in bounded
/// chunks, so memory use is proportional to the capped output size, not duration.
pub fn peaks(path: &Path, buckets: usize) -> Result<Vec<f32>, String> {
    if buckets == 0 {
        return Ok(Vec::new());
    }
    peaks_with_duration(path, buckets).map(|(_, peaks)| peaks)
}

pub(crate) type Peaks = (f64, Vec<f32>);

pub fn peaks_with_duration(path: &Path, buckets: usize) -> Result<Peaks, String> {
    peaks_with_duration_track(path, buckets, 0)?.ok_or_else(|| "Media has no audio stream".into())
}

pub(crate) fn peaks_with_duration_track(path: &Path, buckets: usize, index: usize) -> Result<Option<Peaks>, String> {
    let Some(stream) = crate::media_audio::audio_stream(path, index)? else { return Ok(None) };
    let duration = probe_duration(path)?;
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"]).arg(path)
        .args(["-map", &format!("0:a:{stream}")]);
    decode(command, duration, buckets).map(Some)
}

pub(crate) fn scene_peaks(project: &crate::document::Project, scene: usize, buckets: usize) -> Result<Option<Peaks>, String> {
    let timeline = project.scene(scene).ok_or_else(|| format!("Scene index {scene} is out of range"))?;
    let Some(command) = crate::audio::mix_command(project, scene, 0)? else { return Ok(None) };
    let (command, _guard) = command.into_parts();
    let duration = crate::export_range::scene_frames(timeline) as f64
        * f64::from(timeline.frame_rate_den) / f64::from(timeline.frame_rate_num);
    decode(command, duration, buckets).map(Some)
}

fn decode(mut command: Command, duration: f64, buckets: usize) -> Result<Peaks, String> {
    let buckets = buckets.clamp(1, MAX_BUCKETS);
    if !duration.is_finite() || duration <= 0.0 {
        return Err("Media has no positive finite duration".into());
    }
    let mut child = command
        .args(["-vn", "-sn", "-dn", "-ac", "1", "-ar", &SAMPLE_RATE.to_string(), "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start FFmpeg: {error}"))?;

    let mut stdout = BufReader::with_capacity(SAMPLES_PER_READ * 4, child.stdout.take().expect("piped stdout"));
    let mut stderr = child.stderr.take().expect("piped stderr");
    let stderr_reader = std::thread::spawn(move || {
        let mut message = String::new();
        let _ = stderr.read_to_string(&mut message);
        message
    });

    let sample_count = (duration * SAMPLE_RATE as f64).ceil() as u64;
    let mut output = vec![0.0f32; buckets];
    let mut sample = [0u8; 4];
    let mut index = 0u64;
    let read_result = loop {
        match stdout.read_exact(&mut sample) {
            Ok(()) => {
                accumulate(&mut output, index, sample_count, f32::from_le_bytes(sample));
                index += 1;
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break Ok(()),
            Err(error) => break Err(format!("Could not read FFmpeg audio: {error}")),
        }
    };
    drop(stdout);
    let status = child.wait().map_err(|error| format!("Could not wait for FFmpeg: {error}"))?;
    let message = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        return Err(format!("FFmpeg failed: {}", message.trim()));
    }
    read_result?;
    if index == 0 {
        return Err("FFmpeg produced no audio samples".into());
    }
    Ok((duration, output))
}

fn probe_duration(path: &Path) -> Result<f64, String> {
    let result = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(path)
        .output()
        .map_err(|error| format!("Could not start ffprobe: {error}"))?;
    if !result.status.success() {
        return Err(format!("ffprobe failed: {}", String::from_utf8_lossy(&result.stderr).trim()));
    }
    String::from_utf8_lossy(&result.stdout)
        .trim()
        .parse()
        .map_err(|error| format!("Could not parse ffprobe duration: {error}"))
}

fn accumulate(output: &mut [f32], index: u64, sample_count: u64, sample: f32) {
    if index >= sample_count {
        return;
    }
    let bucket = ((index as u128 * output.len() as u128) / sample_count as u128) as usize;
    if sample.is_finite() {
        output[bucket] = output[bucket].max(sample.abs().min(1.0));
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_audio_stream_by_track_index() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("waveform.wav")).unwrap();
        let path = dir.0.join("two-tracks.mkv");
        assert!(Command::new("ffmpeg").args([
            "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=1",
            "-f", "lavfi", "-i", "sine=frequency=880:duration=1,volume=0.1",
            "-map", "0:a", "-map", "1:a", "-c:a", "pcm_s16le",
        ]).arg(&path).status().unwrap().success());

        let (_, first) = peaks_with_duration_track(&path, 16, 1).unwrap().unwrap();
        let (_, second) = peaks_with_duration_track(&path, 16, 2).unwrap().unwrap();
        assert_eq!(first, peaks_with_duration_track(&path, 16, 0).unwrap().unwrap().1);
        assert_ne!(first, second);
        assert!(peaks_with_duration_track(&path, 16, 3).unwrap().is_some());
    }
}
