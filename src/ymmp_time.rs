const TICKS_PER_SECOND: u64 = 10_000_000;

pub(crate) fn parse_offset(value: &str, fps: u32) -> Result<u64, String> {
    let ticks = parse_ticks(value).ok_or("ContentOffset must be a nonnegative TimeSpan")?;
    if fps == 0 {
        return Err("Frame rate must be positive".into());
    }
    let frames = (u128::from(ticks) * u128::from(fps) + u128::from(TICKS_PER_SECOND / 2))
        / u128::from(TICKS_PER_SECOND);
    let frames = u64::try_from(frames).map_err(|_| "ContentOffset exceeds the frame range")?;
    if frame_ticks(frames, fps)?.abs_diff(ticks) > 1 {
        return Err("ContentOffset is not aligned to a timeline frame".into());
    }
    Ok(frames)
}

pub(crate) fn format_offset(frames: u64, fps: u32) -> Result<String, String> {
    Ok(format_ticks(frame_ticks(frames, fps)?))
}

pub(crate) fn format_ticks(ticks: u64) -> String {
    let seconds = ticks / TICKS_PER_SECOND;
    let days = seconds / 86_400;
    let hours = seconds / 3_600 % 24;
    let minutes = seconds / 60 % 60;
    let seconds = seconds % 60;
    let fraction = ticks % TICKS_PER_SECOND;
    let mut text = if days == 0 { String::new() } else { format!("{days}.") };
    use std::fmt::Write;
    write!(text, "{hours:02}:{minutes:02}:{seconds:02}").unwrap();
    if fraction != 0 {
        write!(text, ".{fraction:07}").unwrap();
    }
    text
}

fn frame_ticks(frames: u64, fps: u32) -> Result<u64, String> {
    let frames = i32::try_from(frames).map_err(|_| "ContentOffset exceeds YMM4's frame range")? as u64;
    let fps = u64::from(fps);
    (frames * TICKS_PER_SECOND + fps / 2).checked_div(fps)
        .ok_or_else(|| "Frame rate must be positive".into())
}

pub(crate) fn parse_ticks(text: &str) -> Option<u64> {
    fn number(field: &str) -> Option<u64> {
        if field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit()) { return None; }
        field.parse().ok()
    }
    let (hours, rest) = text.split_once(':')?;
    let (minutes, seconds) = rest.split_once(':')?;
    let (days, hours) = match hours.split_once('.') {
        Some((days, hours)) => (number(days)?, number(hours)?),
        None => (0, number(hours)?),
    };
    let (seconds, fraction) = seconds.split_once('.').map_or((seconds, None), |(seconds, fraction)| (seconds, Some(fraction)));
    let (minutes, seconds) = (number(minutes)?, number(seconds)?);
    if hours > 23 || minutes > 59 || seconds > 59 { return None; }
    let fraction = match fraction {
        Some(fraction) if fraction.len() <= 7 => number(fraction)? * 10_u64.pow(7 - fraction.len() as u32),
        Some(_) => return None,
        None => 0,
    };
    days.checked_mul(86_400)?.checked_add(hours * 3_600 + minutes * 60 + seconds)?
        .checked_mul(TICKS_PER_SECOND)?.checked_add(fraction)
        .filter(|ticks| *ticks <= i64::MAX as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timespan_matches_ymm_rounding_and_refuses_subframes() {
        for (frames, fps, expected) in [(1, 30, "00:00:00.0333333"), (2, 30, "00:00:00.0666667"), (3_000_000, 30, "1.03:46:40")] {
            assert_eq!(format_offset(frames, fps).unwrap(), expected);
            assert_eq!(parse_offset(expected, fps).unwrap(), frames);
        }
        assert_eq!(parse_offset("00:00:00.0999999", 30).unwrap(), 3);
        for invalid in ["-00:00:01", "00:60:00", "00:00:00.02", "00:00:00.12345678"] {
            assert!(parse_offset(invalid, 30).is_err(), "{invalid}");
        }
    }
}
