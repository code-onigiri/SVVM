use std::{path::Path, process::Command};

pub(crate) fn audio_stream_count(path: &Path) -> Result<usize, String> {
    let output = Command::new("ffprobe")
        .args([
            "-v", "error", "-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0", "-i",
        ])
        .arg(path)
        .output()
        .map_err(|error| format!("Could not start ffprobe: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not probe audio in {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout.split(|&byte| byte == b'\n').filter(|row| row.first().is_some_and(u8::is_ascii_digit)).count())
}

// Media Foundation uses the first audio stream for auto and unavailable track numbers.
pub(crate) fn stream_ordinal(count: usize, index: usize) -> Option<usize> {
    (count != 0).then_some(if index > count { 0 } else { index.saturating_sub(1) })
}

pub(crate) fn audio_stream(path: &Path, index: usize) -> Result<Option<usize>, String> {
    Ok(stream_ordinal(audio_stream_count(path)?, index))
}

pub(crate) fn duration(path: &Path) -> Result<f64, String> {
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

// Exclusive end in seconds: distance zero selects the last picture, not EOF.
// Round both arguments in FFmpeg's microsecond time base before wrapping.
pub(crate) fn reverse_cursor(duration: f64, consumed: f64, looped: bool) -> Option<f64> {
    let period = (duration * 1e6).round();
    let mut offset = (consumed * 1e6).round();
    if looped { offset = offset.rem_euclid(period); }
    (offset < period).then_some((period - offset) / 1e6)
}

pub(crate) fn loop_seek(path: &Path, logical_seconds: f64) -> Result<f64, String> {
    // Match FFmpeg's seek precision before wrapping so exact loop boundaries
    // cannot round up to the first instant outside the file.
    let period = (duration(path)? * 1_000_000.0).round();
    if period < 1.0 {
        return Err(format!("{} has no usable media duration", path.display()));
    }
    Ok((logical_seconds * 1_000_000.0).round().rem_euclid(period) / 1_000_000.0)
}
