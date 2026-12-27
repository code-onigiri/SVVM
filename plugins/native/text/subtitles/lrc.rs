use super::{Format, TICKS, parse_timestamp};

pub(super) fn parse<T>(content: &str, cue: impl Fn(u64, u64, String) -> Option<T>) -> Result<Vec<T>, String> {
    let mut entries = Vec::new();
    let mut offset = 0i128;
    let mut length = None;
    let mut times = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let number = index + 1;
        let mut rest = line.trim();
        if rest.is_empty() { continue; }
        while let Some(tagged) = rest.strip_prefix('[') {
            if !times.is_empty() && !tagged.as_bytes().first().is_some_and(u8::is_ascii_digit) { break; }
            let (tag, tail) = tagged.split_once(']').ok_or_else(|| format!("line {number}: unclosed LRC tag"))?;
            if let Some((key, value)) = tag.split_once(':').filter(|(k, _)| k.starts_with(|c: char| c.is_ascii_alphabetic())) {
                if key.eq_ignore_ascii_case("offset") {
                    let ms = value.trim().parse::<i64>().map_err(|_| format!("line {number}: invalid LRC offset"))?;
                    offset = i128::from(ms) * i128::from(TICKS / 1000);
                } else if key.eq_ignore_ascii_case("length") {
                    length = Some(parse_timestamp(value.trim(), Format::Lrc)
                        .ok_or_else(|| format!("line {number}: invalid LRC length"))?);
                }
                // Other ID tags (artist, title, album, etc.) are not lyrics.
            } else {
                times.push(parse_timestamp(tag, Format::Lrc)
                    .ok_or_else(|| format!("line {number}: invalid LRC timestamp"))?);
            }
            rest = tail;
        }
        let text = rest.trim();
        if times.is_empty() && !text.is_empty() {
            return Err(format!("line {number}: expected LRC timestamp"));
        }
        entries.extend(times.drain(..).map(|time| (time, number, text)));
    }

    // The offset applies to the whole file, even when declared after the lyrics.
    // Positive values advance the lyrics; track length is absolute audio time.
    let shifted = |time| i128::from(time) - offset;
    entries.sort_unstable_by_key(|&(time, line, _)| (time, line));
    entries.dedup_by_key(|&mut (time, line, _)| (time, line));
    let mut groups = entries.chunk_by(|a, b| a.0 == b.0).peekable();
    let mut cues = Vec::new();
    let mut remaining = 128 * 1024 * 1024usize;
    while let Some(group) = groups.next() {
        let (time, number, _) = group[0];
        let start = shifted(time);
        let end = match groups.peek() {
            Some(next) => shifted(next[0].0),
            None => length.map(i128::from).filter(|&end| end > start).unwrap_or(start + 3 * i128::from(TICKS)),
        };
        if end <= 0 { continue; }
        let mut lyric = String::new();
        for &(_, _, text) in group {
            if text.is_empty() { continue; }
            // One long chorus can be referenced by many short tags.
            remaining = remaining.checked_sub(text.len() + 1).ok_or("expanded LRC lyrics exceed 128 MiB")?;
            if !lyric.is_empty() { lyric.push('\n'); }
            lyric.push_str(text);
        }
        if lyric.is_empty() { continue; } // A bare timestamp clears the previous lyric.
        let end = u64::try_from(end).map_err(|_| format!("line {number}: LRC timestamp overflow"))?;
        cues.push(cue(start.max(0) as u64, end, lyric).ok_or_else(|| format!("line {number}: frame overflow"))?);
    }
    Ok(cues)
}
