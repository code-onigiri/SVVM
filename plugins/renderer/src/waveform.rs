use std::{
    io::{self, Read},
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

pub type Peaks = (f64, Vec<f32>);

/// Full-rate display peaks for mono/stereo PCM16 WAV. Pass each block to the
/// media bin for hashing without reading the file twice.
pub fn pcm_peaks(path: &Path, buckets: usize, mut observe: impl FnMut(&[u8])) -> Option<Peaks> {
    if buckets == 0 || !path.extension()?.eq_ignore_ascii_case("wav") || !path.is_file() {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let (samples, rate, stride) = crate::media_audio::read_pcm16(&mut file, &mut observe)?;
    let buckets = buckets.min(MAX_BUCKETS) as u64;
    let mut peaks = vec![0f32; buckets as usize];
    let mut buffer = [0; SAMPLES_PER_READ * 2];
    let mut position = 0;
    while position < samples {
        let count = (samples - position).min((buffer.len() / stride) as u64) as usize;
        let block = &mut buffer[..count * stride];
        file.read_exact(block).ok()?;
        observe(block);
        let mut bytes = &block[..];
        let block_end = position + count as u64;
        while position < block_end {
            let bucket = position * buckets / samples;
            let end = (samples * (bucket + 1)).div_ceil(buckets).min(block_end);
            let (frames, remaining) = bytes.split_at((end - position) as usize * stride);
            let peak = if stride == 2 {
                let mut peak = 0;
                for &pair in frames.as_chunks::<2>().0 {
                    peak = peak.max(i16::from_le_bytes(pair).unsigned_abs());
                }
                f32::from(peak) / 32768.
            } else {
                // Match FFmpeg's float mono mix: combine signed channels before measuring.
                let mut peak = 0;
                for &[a, b, c, d] in frames.as_chunks::<4>().0 {
                    let sum = i32::from(i16::from_le_bytes([a, b])) + i32::from(i16::from_le_bytes([c, d]));
                    peak = peak.max(sum.unsigned_abs());
                }
                (peak as f32 * (std::f32::consts::FRAC_1_SQRT_2 / 32768.)).min(1.)
            };
            let value = &mut peaks[bucket as usize];
            *value = value.max(peak);
            bytes = remaining;
            position = end;
        }
    }
    Some((samples as f64 / f64::from(rate), peaks))
}

pub fn peaks_with_duration(path: &Path, buckets: usize) -> Result<Peaks, String> {
    peaks_with_duration_track(path, buckets, 0)?.ok_or_else(|| "Media has no audio stream".into())
}

pub fn peaks_with_duration_track(path: &Path, buckets: usize, index: usize) -> Result<Option<Peaks>, String> {
    let info = crate::probe::audio_info(path)?;
    let Some(stream) = crate::media_audio::stream_ordinal(info.audio_streams, index) else { return Ok(None) };
    let duration = info.duration.ok_or("Missing media duration")?;
    decode_track(path, stream, duration, buckets).map(Some)
}

/// Decode a previously probed file using its zero-based audio stream ordinal
/// and container duration in seconds.
pub fn decode_track(path: &Path, stream: usize, duration: f64, buckets: usize) -> Result<Peaks, String> {
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-protocol_whitelist", "file", "-i"]).arg(path)
        .args(["-map", &format!("0:a:{stream}")]);
    decode(command, duration, buckets)
}

pub fn scene_peaks(project: &crate::document::Project, scene: usize, buckets: usize) -> Result<Option<Peaks>, String> {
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

    let stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let stderr_reader = std::thread::spawn(move || {
        let mut message = String::new();
        let _ = stderr.read_to_string(&mut message);
        message
    });

    let sample_count = (duration * SAMPLE_RATE as f64).ceil() as u64;
    let mut output = vec![0.0f32; buckets];
    let read_result = read_peaks(stdout, sample_count, &mut output);
    let status = child.wait().map_err(|error| format!("Could not wait for FFmpeg: {error}"))?;
    let message = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        return Err(format!("FFmpeg failed: {}", message.trim()));
    }
    if read_result.map_err(|error| format!("Could not read FFmpeg audio: {error}"))? == 0 {
        return Err("FFmpeg produced no audio samples".into());
    }
    Ok((duration, output))
}

fn read_peaks(mut input: impl Read, sample_count: u64, output: &mut [f32]) -> io::Result<u64> {
    let mut buffer = vec![0u8; SAMPLES_PER_READ * 4];
    let mut carry = 0;
    let mut index = 0u64;
    let buckets = output.len() as u128;
    loop {
        let size = match input.read(&mut buffer[carry..]) {
            Ok(0) => return Ok(index),
            Ok(n) => carry + n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        // Drain FFmpeg even when the stream outlasts its reported duration.
        let (mut samples, tail) = buffer[..size].as_chunks::<4>();
        while !samples.is_empty() && index < sample_count {
            // floor(index * buckets / sample_count) changes at the next ceiling.
            let bucket = index as u128 * buckets / sample_count as u128;
            let end = ((bucket + 1) * sample_count as u128).div_ceil(buckets) as u64;
            let count = (end - index).min(samples.len() as u64) as usize;
            let mut peak = output[bucket as usize];
            for &bytes in &samples[..count] {
                let sample = f32::from_le_bytes(bytes);
                if sample.is_finite() {
                    peak = peak.max(sample.abs());
                }
            }
            output[bucket as usize] = peak.min(1.0);
            samples = &samples[count..];
            index += count as u64;
        }
        carry = tail.len();
        buffer.copy_within(size - carry..size, 0);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_preserve_bucket_boundaries_across_split_samples() {
        let bytes: Vec<_> = [-0.5f32, 0.1, f32::INFINITY, -1.5, 0.25, 1.0]
            .into_iter().flat_map(f32::to_le_bytes).collect();
        let mut peaks = [0.0; 3];
        let split = bytes[..5].chain(&bytes[5..]);
        assert_eq!(read_peaks(split, 5, &mut peaks).unwrap(), 5);
        assert_eq!(peaks, [0.5, 1.0, 0.25]);

        let mut sparse = [0.0; 5];
        read_peaks(&bytes[..], 3, &mut sparse).unwrap();
        assert_eq!(sparse, [0.5, 0.1, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn stereo_display_peaks_match_float_downmix_without_resampling() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("stereo.wav")).unwrap();
        let path = dir.0.join("stereo.wav");
        let mut wav = b"RIFF\x34\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x40\x1f\0\0\0\x7d\0\0\x04\0\x10\0data\x10\0\0\0".to_vec();
        for sample in [16384i16, 0, 16384, 16384, 16384, -16384, i16::MIN, i16::MIN] {
            wav.extend(sample.to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();
        let (duration, peaks) = pcm_peaks(&path, 4, |_| {}).unwrap();
        assert_eq!(peaks, decode_track(&path, 0, duration, 4).unwrap().1);
        assert_eq!(&peaks[2..], &[0., 1.]);
    }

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
        let (_, duration, _) = crate::probe_import_media(&path).unwrap();
        let duration = duration.unwrap();
        assert_eq!(first, decode_track(&path, 0, duration, 16).unwrap().1);
        assert_eq!(second, decode_track(&path, 1, duration, 16).unwrap().1);
        assert!(decode_track(&path, 0, 0., 16).is_err());
        assert!(peaks_with_duration_track(&path, 16, 3).unwrap().is_some());
        let silent = dir.0.join("silent.mkv");
        assert!(Command::new("ffmpeg").args([
            "-v", "error", "-f", "lavfi", "-i", "color=s=16x16:d=0.1", "-c:v", "ffv1",
        ]).arg(&silent).status().unwrap().success());
        assert!(peaks_with_duration_track(&silent, 16, 0).unwrap().is_none());
    }
}
