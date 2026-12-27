use std::{path::Path, process::Command};
pub use crate::probe::audio_info;
use crate::probe::{local_video, video_info};

/// Leave the cursor at sample zero and pass all header bytes to the media-bin hash.
pub(crate) fn read_pcm16(file: &mut std::fs::File, mut observe: impl FnMut(&[u8])) -> Option<(u64, u32, usize)> {
    use std::io::Read;
    let mut header = [0; 44];
    file.read_exact(&mut header).ok()?;
    let field = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let channels = u16::from_le_bytes([header[22], header[23]]);
    let rate = field(24);
    let align = u32::from(channels) * 2;
    if &header[..4] != b"RIFF" || &header[8..22] != b"WAVEfmt \x10\0\0\0\x01\0"
        || !matches!(channels, 1 | 2) || &header[34..36] != b"\x10\0"
        || u32::from(u16::from_le_bytes([header[32], header[33]])) != align
        || rate == 0 || field(28) != rate.checked_mul(align)?
        || file.metadata().ok()?.len() != 8 + u64::from(field(4))
    {
        return None;
    }
    observe(&header);
    let (offset, bytes) = match &header[36..40] {
        b"data" => (36, field(40)),
        b"LIST" => {
            // FFmpeg writes LIST/INFO before data. Defer large or other layouts to the demuxer.
            let size = field(40);
            if !(4..=65536).contains(&size) { return None; }
            let padded = size + (size & 1);
            let mut block = [0; 4096];
            let mut remaining = padded as usize;
            while remaining > 0 {
                let n = remaining.min(block.len());
                file.read_exact(&mut block[..n]).ok()?;
                if remaining == padded as usize && &block[..4] != b"INFO" { return None; }
                observe(&block[..n]);
                remaining -= n;
            }
            let mut data = [0; 8];
            file.read_exact(&mut data).ok()?;
            if &data[..4] != b"data" { return None; }
            observe(&data);
            (44 + padded, u32::from_le_bytes(data[4..].try_into().unwrap()))
        }
        _ => return None,
    };
    if bytes == 0 || bytes % align != 0 || field(4) != bytes.checked_add(offset)? { return None; }
    Some((u64::from(bytes / align), rate, align as usize))
}

pub(crate) fn pcm_duration(path: &Path) -> Option<f64> {
    if !path.extension()?.eq_ignore_ascii_case("wav") || !path.is_file() { return None; }
    let mut file = std::fs::File::open(path).ok()?;
    let (samples, rate, _) = read_pcm16(&mut file, |_| {})?;
    // Match ffprobe's microsecond precision before callers round up to frames.
    let micros = (samples * 1_000_000 + u64::from(rate / 2)) / u64::from(rate);
    (micros > 0).then_some(micros as f64 / 1_000_000.)
}

pub fn audio_stream_count(path: &Path) -> Result<usize, String> {
    Ok(audio_info(path)?.audio_streams)
}

/// Zero-based audio stream for a clip. Auto and unavailable numbers use the first stream.
pub fn stream_ordinal(count: usize, index: usize) -> Option<usize> {
    (count != 0).then_some(if index > count { 0 } else { index.saturating_sub(1) })
}

pub fn audio_stream(path: &Path, index: usize) -> Result<Option<usize>, String> {
    Ok(stream_ordinal(audio_stream_count(path)?, index))
}

pub fn duration(path: &Path) -> Result<f64, String> {
    if let Some(seconds) = pcm_duration(path) { return Ok(seconds); }
    if local_video(path) {
        return video_info(path)?.duration.ok_or_else(|| format!("{} has no usable media duration", path.display()));
    }
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", "-i"])
        .arg(path)
        .output()
        .map_err(|error| format!("Could not start ffprobe: {error}"))?;
    if !output.status.success() {
        return Err(format!("Could not probe duration of {}: {}", path.display(),
            String::from_utf8_lossy(&output.stderr).trim()));
    }
    String::from_utf8_lossy(&output.stdout).trim().parse::<f64>().ok()
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .ok_or_else(|| format!("{} has no usable media duration", path.display()))
}

#[test]
fn pcm_timing_counts_stereo_frames_and_defers_incomplete_data() {
    let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("pcm.wav")).unwrap();
    let path = assets.0.join("stereo.WAV");
    let mut wav = *b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x44\xac\0\0\x10\xb1\x02\0\x04\0\x10\0data\x04\0\0\0\0\0\0\0";
    std::fs::write(&path, wav).unwrap();
    assert_eq!(pcm_duration(&path), Some(0.000023));
    assert_eq!(audio_stream_count(&path).unwrap(), 1);
    wav[32] = 2;
    std::fs::write(&path, wav).unwrap();
    assert_eq!(pcm_duration(&path), None);
    wav[32] = 4;
    std::fs::write(&path, &wav[..47]).unwrap();
    assert_eq!(pcm_duration(&path), None);
}

#[cfg(all(test, unix))]
#[test]
fn equal_size_replacement_with_preserved_mtime_refreshes_both_fields() {
    let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("replace.mkv")).unwrap();
    let file = assets.0.join("source.mkv");
    let replacement = assets.0.join("replacement.mkv");
    for (path, input, codec) in [
        (&file, "nullsrc=s=16x16:d=1", "ffv1"),
        (&replacement, "anullsrc=r=8000:cl=mono:d=2", "pcm_s16le"),
    ] {
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", input, "-c", codec])
            .arg(path).status().unwrap().success());
    }
    let new = replacement.metadata().unwrap();
    let old = std::fs::File::options().write(true).open(&file).unwrap();
    old.set_len(new.len()).unwrap();
    old.set_modified(new.modified().unwrap()).unwrap();
    assert_eq!(duration(&file).unwrap(), 1.);
    assert_eq!(audio_stream_count(&file).unwrap(), 0);
    assert_eq!(crate::probe_import_media(&file).unwrap().2, Some((16, 16)));
    std::fs::rename(replacement, &file).unwrap();
    assert!(matches!(crate::probe_import_media(&file).unwrap(), (crate::document::ClipKind::Audio, Some(2.), None)));
    assert_eq!(audio_stream_count(&file).unwrap(), 1);
    assert_eq!(duration(&file).unwrap(), 2.);
}

#[test]
fn duration_follows_replaced_and_removed_media() {
    let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("duration.mkv")).unwrap();
    let file = assets.0.join("video.mkv");
    for seconds in [1, 2] {
        assert!(Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i",
            &format!("nullsrc=s=16x16:r=4:d={seconds}"), "-c:v", "ffv1"])
            .arg(&file).status().unwrap().success());
        assert_eq!(duration(&file).unwrap(), f64::from(seconds));
        assert_eq!(loop_seek(&file, 1.5).unwrap(), if seconds == 1 { 0.5 } else { 1.5 });
    }
    std::fs::remove_file(&file).unwrap();
    assert!(duration(&file).is_err());
}

// Exclusive end in seconds: distance zero selects the last picture, not EOF.
// Round both arguments in FFmpeg's microsecond time base before wrapping.
pub fn reverse_cursor(duration: f64, consumed: f64, looped: bool) -> Option<f64> {
    let period = (duration * 1e6).round();
    let mut offset = (consumed * 1e6).round();
    if looped { offset = offset.rem_euclid(period); }
    (offset < period).then_some((period - offset) / 1e6)
}

pub fn loop_seek(path: &Path, logical_seconds: f64) -> Result<f64, String> {
    // Match FFmpeg's seek precision before wrapping so exact loop boundaries
    // cannot round up to the first instant outside the file.
    let period = (duration(path)? * 1_000_000.0).round();
    if period < 1.0 {
        return Err(format!("{} has no usable media duration", path.display()));
    }
    Ok((logical_seconds * 1_000_000.0).round().rem_euclid(period) / 1_000_000.0)
}
