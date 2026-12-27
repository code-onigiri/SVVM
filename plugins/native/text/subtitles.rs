use std::{fs, io::Write, path::Path, sync::atomic::{AtomicU64, Ordering}};

use crate::document::{TextDecoration, TextStyle};

mod ass;
mod lrc;
mod scene_ranges;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cue {
    pub text: String,
    pub start_frame: u64,
    pub end_frame: u64,
    pub layer: Option<i32>,
    pub decorations: Vec<TextDecoration>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format { Srt, Sub, Sbv, WebVtt, Lrc, Ass }

impl Format {
    fn for_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?;
        if extension.eq_ignore_ascii_case("srt") { Some(Self::Srt) }
        else if extension.eq_ignore_ascii_case("sub") { Some(Self::Sub) }
        else if extension.eq_ignore_ascii_case("sbv") { Some(Self::Sbv) }
        else if extension.eq_ignore_ascii_case("vtt") { Some(Self::WebVtt) }
        else if extension.eq_ignore_ascii_case("lrc") { Some(Self::Lrc) }
        else if extension.eq_ignore_ascii_case("ass") { Some(Self::Ass) }
        else { None }
    }
}

pub(crate) fn supported(path: &Path) -> bool { Format::for_path(path).is_some() }

pub(crate) fn read_texts(path: &Path) -> Result<Vec<String>, String> {
    let content = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_texts(path, &content)
}

pub(crate) fn parse_texts(path: &Path, content: &str) -> Result<Vec<String>, String> {
    parse(path, content, |_, _, text, _, _| Some(text))
}

/// Reads UTF-8 subtitles and maps timestamp boundaries to project frames.
/// Boundaries are rounded to nearest frame (ties upward); cues occupy the
/// half-open interval between the independently rounded boundaries.
pub fn read(path: &Path, fps_num: u32, fps_den: u32) -> Result<Vec<Cue>, String> {
    if fps_num == 0 || fps_den == 0 {
        return Err("frame rate numerator and denominator must be nonzero".into());
    }
    let content = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(path, &content, |start, end, text, layer, decorations| {
        let start_frame = to_frame(start, fps_num, fps_den)?;
        let end_frame = to_frame(end, fps_num, fps_den)?;
        Some(Cue { text, start_frame, end_frame, layer, decorations })
    })
}

fn parse<T>(path: &Path, content: &str,
    cue: impl Fn(u64, u64, String, Option<i32>, Vec<TextDecoration>) -> Option<T>,
) -> Result<Vec<T>, String> {
    let format = Format::for_path(path).unwrap_or(Format::Srt);
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    if format == Format::Ass {
        return ass::parse(content, cue).map_err(|e| format!("{}: {e}", path.display()));
    }
    let cue = |start, end, text| cue(start, end, text, None, Vec::new());
    if format == Format::Lrc {
        return lrc::parse(content, cue).map_err(|e| format!("{}: {e}", path.display()));
    }
    let mut cues = Vec::new();
    let mut lines = content.lines().peekable();
    if format == Format::WebVtt {
        if !lines.next().is_some_and(|line| line.split([' ', '\t']).next() == Some("WEBVTT") && !line.contains("-->")) {
            return Err(format!("{}: expected WEBVTT header", path.display()));
        }
    }
    let mut cue_number = 0usize;
    while let Some(line) = lines.next() {
        if line.trim().is_empty() { continue; }
        if format == Format::WebVtt && line.split([' ', '\t']).next() == Some("NOTE") {
            for line in lines.by_ref() { if line.trim().is_empty() { break; } }
            continue;
        }
        cue_number += 1;
        let context = format!("{}: cue {cue_number}", path.display());
        let timestamp = if format == Format::WebVtt && !line.contains("-->") {
            let id = line;
            let timestamp = lines.next().ok_or_else(|| format!("{context}: cue ID {id:?} has no timestamp"))?;
            if timestamp.trim().is_empty() || !timestamp.contains("-->") {
                return Err(format!("{context}: expected timestamp after cue ID {id:?}"));
            }
            timestamp
        } else if format != Format::Srt || line.contains("-->") {
            line
        } else {
            if line.trim().parse::<u64>().is_err() {
                return Err(format!("{context}: expected cue number or timestamp, got {line:?}"));
            }
            lines.next().ok_or_else(|| format!("{context}: missing timestamp"))?
        };
        let separator = if matches!(format, Format::Srt | Format::WebVtt) { "-->" } else { "," };
        let (start, end) = timestamp.split_once(separator)
            .ok_or_else(|| format!("{context}: malformed timestamp line {timestamp:?}"))?;
        let start = start.trim();
        let end = if format == Format::WebVtt {
            let mut fields = end.trim().split(char::is_whitespace);
            let end = fields.next().unwrap_or_default();
            validate_webvtt_settings(fields).map_err(|error| format!("{context}: {error}"))?;
            end
        } else {
            end.trim()
        };
        if format == Format::WebVtt && start.contains(char::is_whitespace) {
            return Err(format!("{context}: WebVTT cue settings are unsupported"));
        }
        let start = parse_timestamp(start, format).ok_or_else(|| format!("{context}: invalid start timestamp"))?;
        let end = parse_timestamp(end, format).ok_or_else(|| format!("{context}: invalid end timestamp"))?;
        if end <= start { return Err(format!("{context}: end timestamp must follow start")); }
        let mut text = Vec::new();
        while let Some(next) = lines.peek() {
            if next.trim().is_empty() { lines.next(); break; }
            text.push(lines.next().unwrap());
        }
        if text.is_empty() { return Err(format!("{context}: cue has no text")); }
        let text = text.join("\n");
        let text = if format == Format::WebVtt { decode_webvtt_text(&text).map_err(|error| format!("{context}: {error}"))? } else { text };
        cues.push(cue(start, end, text).ok_or_else(|| format!("{context}: frame overflow"))?);
    }
    Ok(cues)
}

// YMM4 SubItem writes .NET TimeSpan values, in 100 ns units.
const TICKS: u64 = 10_000_000;

fn parse_timestamp(s: &str, format: Format) -> Option<u64> {
    fn number(s: &str) -> Option<u64> {
        s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok())?
    }
    let (clock, seconds) = s.rsplit_once(':')?;
    let (hours, minutes) = match clock.split_once(':') {
        Some(pair) => pair,
        None if matches!(format, Format::WebVtt | Format::Lrc) => ("00", clock),
        None => return None,
    };
    if format == Format::WebVtt && (hours.len() < 2 || minutes.len() != 2 || seconds.len() != 6) { return None; }
    if format == Format::Ass && (hours.contains('.') || minutes.len() != 2 || seconds.as_bytes().get(2) != Some(&b'.') || seconds.len() != 5) { return None; }
    let h = if let Some((days, hours)) = hours.split_once('.') {
        let hours = number(hours)?;
        if matches!(format, Format::Srt | Format::WebVtt) || hours >= 24 { return None; }
        number(days)?.checked_mul(24)?.checked_add(hours)?
    } else { number(hours)? };
    let m = number(minutes)?;
    if m >= 60 && (format != Format::Lrc || clock.contains(':')) { return None; }
    let (seconds, fraction) = if matches!(format, Format::Srt | Format::WebVtt) {
        let (seconds, millis) = seconds.split_once(if format == Format::Srt { ',' } else { '.' })?;
        if millis.len() != 3 { return None; }
        (seconds, number(millis)? * 10_000)
    } else if let Some((seconds, digits)) = seconds.split_once('.') {
        if digits.len() > 7 { return None; }
        (seconds, number(digits)? * 10u64.pow(7 - digits.len() as u32))
    } else { (seconds, 0) };
    let sec = number(seconds)?;
    if sec >= 60 { return None; }
    h.checked_mul(60)?.checked_add(m)?.checked_mul(60)?.checked_add(sec)?.checked_mul(TICKS)?.checked_add(fraction)
}

fn to_frame(ticks: u64, fps_num: u32, fps_den: u32) -> Option<u64> {
    let denominator = u128::from(TICKS) * u128::from(fps_den);
    u64::try_from((u128::from(ticks) * u128::from(fps_num) + denominator / 2) / denominator).ok()
}

fn frame_timestamp(frame: u64, fps_num: u32, fps_den: u32, format: Format) -> Option<String> {
    let ticks = u128::from(frame) * u128::from(fps_den) * u128::from(TICKS) / u128::from(fps_num);
    let ticks = u64::try_from(ticks).ok()?;
    let seconds = ticks / TICKS;
    let hours = seconds / 3600;
    let m = seconds / 60 % 60;
    let s = seconds % 60;
    let fraction = ticks % TICKS;
    Some(match format {
        Format::Ass => {
            let cs = ticks.checked_add(TICKS / 200)? / (TICKS / 100);
            format!("{}:{:02}:{:02}.{:02}", cs / 360_000, cs / 6000 % 60, cs / 100 % 60, cs % 100)
        }
        Format::Lrc => {
            let ms = ticks.checked_add(TICKS / 2000)? / (TICKS / 1000);
            format!("[{:02}:{:02}.{:03}]", ms / 60_000, ms / 1000 % 60, ms % 1000)
        }
        Format::Srt => format!("{hours:02}:{m:02}:{s:02},{:03}", fraction / 10_000),
        Format::Sbv => format!("{hours}:{m:02}:{s:02}.{:03}", fraction / 10_000),
        Format::WebVtt => format!("{hours:02}:{m:02}:{s:02}.{:03}", fraction / 10_000),
        Format::Sub => {
            if ticks > i64::MAX as u64 { return None; }
            crate::voice_list::timeline_time(frame, fps_num, fps_den)
        }
    })
}

/// Pack overlaps within each source layer, keeping higher ASS layers in front.
pub(crate) fn layers(mut cues: Vec<Cue>, mut clip_id: u64) -> Result<Vec<Vec<crate::document::Clip>>, String> {
    use crate::document::ClipKind;

    if cues.is_empty() { return Err("subtitle file contains no cues".into()); }
    for (index, cue) in cues.iter_mut().enumerate() {
        if cue.text.trim().is_empty() {
            return Err(format!("cue {} has blank text", index + 1));
        }
        if cue.text.contains('\r') {
            cue.text = cue.text.replace("\r\n", "\n").replace('\r', "\n");
        }
        if cue.layer.is_none() && cue.text.lines().any(|line| line.trim().is_empty() || line.trim() == "-->") {
            return Err(format!("cue {} contains an invalid SRT separator line", index + 1));
        }
        if cue.end_frame < cue.start_frame {
            return Err(format!("cue {} has an invalid time range", index + 1));
        }
    }

    cues.sort_by_key(|cue| (cue.layer, cue.start_frame));
    let mut track_ends = Vec::new();
    let mut clips = Vec::<Vec<crate::document::Clip>>::new();
    let mut layer = None;
    let mut offset = 0;
    for cue in cues {
        if layer != cue.layer {
            layer = cue.layer;
            offset = clips.len();
            track_ends.clear();
        }
        let track_index = track_ends.iter().position(|&end| end <= cue.start_frame)
            .unwrap_or_else(|| {
                track_ends.push(0);
                clips.push(Vec::new());
                track_ends.len() - 1
            });
        if offset + track_index >= 1000 { return Err("字幕が1000レイヤーを超えます。".into()); }
        let end_frame = cue.end_frame.max(cue.start_frame.checked_add(1).ok_or("Frame overflow")?);
        track_ends[track_index] = end_frame;
        clip_id = clip_id.checked_add(1).ok_or("No clip IDs left")?;
        let mut clip = crate::document::clip(
            clip_id, cue.text,
            cue.start_frame, end_frame - cue.start_frame, ClipKind::Text,
        );
        clip.decorations = cue.decorations;
        if cue.layer.is_some() { ass::escape_caption_tags(&mut clip); }
        clips[offset + track_index].push(clip);
    }

    Ok(clips)
}

pub fn import_tracks(project: &crate::document::Project, cues: Vec<Cue>, source: &Path) -> Result<Vec<crate::document::Track>, String> {
    use crate::document::{Track, TrackKind};
    let first_track_id = project.tracks.iter().map(|track| track.id).max().unwrap_or(0)
        .checked_add(1).ok_or("No track IDs left")?;
    let clip_id = project.tracks.iter().flat_map(|track| &track.clips)
        .map(|clip| clip.id).max().unwrap_or(0);
    let clips = layers(cues, clip_id)?;
    let name = source.file_stem().and_then(|stem| stem.to_str()).unwrap_or("Subtitles");
    clips.into_iter().enumerate().map(|(index, clips)| {
        let id = first_track_id.checked_add(u64::try_from(index).map_err(|_| "No track IDs left")?)
            .ok_or("No track IDs left")?;
        let name = if index == 0 { name.to_owned() } else { format!("{name} {}", index + 1) };
        Ok(Track { id, name, kind: TrackKind::Text, visible: true, muted: false,
            audio: Default::default(),
            color_argb: crate::document::DEFAULT_TRACK_COLOR, volume: 100.0, clips })
    }).collect()
}

struct ExportCue {
    id: u64,
    layer: usize,
    style: Option<Box<TextStyle>>,
    decorations: Vec<TextDecoration>,
    text: String,
    start_frame: u64,
    duration_frames: u64,
}

/// Snapshot of the visible text payload and timing currently in the project.
pub struct Export {
    frame_rate_num: u32,
    frame_rate_den: u32,
    width: u32,
    height: u32,
    cues: Vec<ExportCue>,
}

impl Export {
    pub fn new(project: &crate::document::Project) -> Self {
        let mut cues = Vec::new();
        for (layer, track) in project.tracks.iter().enumerate().filter(|(_, track)| track.visible) {
            for clip in track.clips.iter().filter(|clip| clip.is_caption() && !clip.hidden) {
                let (text, decorations, sections) = match crate::caption_tags::parse(&clip.name, clip.text_style.as_ref(), &clip.decorations) {
                    Some(parsed) => {
                        let sections = parsed.timing.sections(&parsed.text, clip.text_style.as_ref().map_or(0., |s| s.display_interval_ms));
                        (parsed.text, parsed.decorations, sections)
                    }
                    None => (clip.name.clone(), clip.decorations.clone(), Vec::new()),
                };
                let make = |text, decorations, start, duration_frames| ExportCue {
                    id: clip.id, layer, text, decorations, style: clip.text_style.clone().map(Box::new),
                    start_frame: clip.start_frame.saturating_add(start), duration_frames,
                };
                if sections.is_empty() {
                    cues.push(make(text, decorations, 0, clip.duration_frames));
                    continue;
                }
                let frame = |ms: f64| ((ms * project.frame_rate_num as f64 / (1000. * project.frame_rate_den as f64)).ceil() as u64)
                    .min(clip.duration_frames);
                let mut offset = 0;
                for section in sections {
                    let part = &text[section.bytes];
                    let limit = offset + part.encode_utf16().count();
                    let start = frame(section.slots_ms[0]);
                    let end = section.end_ms.map_or(clip.duration_frames, frame);
                    if start < end {
                        let first = decorations.partition_point(|r| r.start + r.length <= offset);
                        let runs = decorations[first..].iter().take_while(|r| r.start < limit).map(|r| {
                            let left = r.start.max(offset);
                            TextDecoration { start: left - offset, length: (r.start + r.length).min(limit) - left, ..r.clone() }
                        }).collect();
                        cues.push(make(part.to_owned(), runs, start, end - start));
                    }
                    offset = limit;
                }
            }
        }
        cues.sort_by_key(|cue| (cue.start_frame, cue.id));
        Self { frame_rate_num: project.frame_rate_num, frame_rate_den: project.frame_rate_den,
            width: project.width, height: project.height, cues }
    }

    fn render(&self, range: Option<crate::export_range::FrameRange>, format: Format) -> Result<String, String> {
        if self.frame_rate_num == 0 || self.frame_rate_den == 0 {
            return Err("frame rate numerator and denominator must be nonzero".into());
        }
        if range.is_some_and(|range| range.start >= range.end) {
            return Err("export range must be non-empty".into());
        }
        let mut content = match format {
            Format::WebVtt => String::from("WEBVTT\n\n"),
            Format::Ass => ass::header(self.width, self.height),
            _ => String::new(),
        };
        let mut index = 0;
        let mut lyric_span = None;
        for cue in &self.cues {
            if range.is_some_and(|range| !range.intersects(cue.start_frame, cue.duration_frames)) {
                continue;
            }
            let end_frame = cue.start_frame.checked_add(cue.duration_frames)
                .ok_or_else(|| format!("text clip {} end frame overflow", cue.id))?;
            if end_frame <= cue.start_frame {
                return Err(format!("text clip {} has an empty time range", cue.id));
            }
            let (start_frame, end_frame) = if let Some(range) = range {
                (cue.start_frame.max(range.start) - range.start, end_frame.min(range.end) - range.start)
            } else {
                (cue.start_frame, end_frame)
            };
            if cue.text.trim().is_empty() {
                return Err(format!("text clip {} has blank text", cue.id));
            }
            let start = frame_timestamp(start_frame, self.frame_rate_num, self.frame_rate_den, format)
                .ok_or_else(|| format!("text clip {} start timestamp overflow", cue.id))?;
            let end = frame_timestamp(end_frame, self.frame_rate_num, self.frame_rate_den, format)
                .ok_or_else(|| format!("text clip {} end timestamp overflow", cue.id))?;
            if end == start {
                let unit = if format == Format::Ass { "centisecond" } else { "millisecond" };
                return Err(format!("text clip {} has an empty {unit} time range", cue.id));
            }
            use std::fmt::Write;
            if format == Format::Ass {
                write!(content, "Dialogue: {},{start},{end},Default,,0,0,0,,", cue.layer).unwrap();
                ass::encode(cue, &mut content).map_err(|e| format!("text clip {}: {e}", cue.id))?;
                content.push('\n');
                continue;
            }
            let text = cue.text.replace("\r\n", "\n").replace('\r', "\n");
            if text.lines().any(|line| line.trim().is_empty() || line.trim() == "-->") {
                return Err(format!("text clip {} contains an invalid SRT separator line", cue.id));
            }
            index += 1;
            if format == Format::Lrc {
                if let Some((previous_start, previous_end, marker)) = lyric_span {
                    if start_frame > previous_end {
                        writeln!(content, "{marker}").unwrap();
                    } else if start_frame < previous_end && (start_frame, end_frame) != (previous_start, previous_end) {
                        return Err(format!("text clip {} overlaps another lyric; LRC requires a shared time range", cue.id));
                    }
                }
                for line in text.lines() {
                    // Separate bracketed lyrics from additional timestamp tags.
                    let space = if line.starts_with('[') { " " } else { "" };
                    writeln!(content, "{start}{space}{line}").unwrap();
                }
                lyric_span = Some((start_frame, end_frame, end));
            } else if format == Format::WebVtt {
                let text = escape_webvtt_text(&text);
                writeln!(content, "{start} --> {end}\n{text}\n").unwrap();
            } else if format == Format::Srt {
                writeln!(content, "{index}\n{start} --> {end}\n{text}\n").unwrap();
            } else {
                writeln!(content, "{start},{end}\n{text}\n").unwrap();
            }
        }
        if let Some((_, _, marker)) = lyric_span {
            content.push_str(&marker);
            content.push('\n');
        }
        Ok(content)
    }

    pub fn write(self, output: &Path) -> Result<(), String> {
        let fail = |message: &str| format!("{}: {message}", output.display());
        let content = self.render(None, Format::for_path(output).unwrap_or(Format::Srt)).map_err(|e| fail(&e))?;
        let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let temp = parent.join(format!(".svvm-srt-{}-{}.tmp", std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)
            .map_err(|e| fail(&e.to_string()))?;
        let result = file.write_all(content.as_bytes()).map_err(|e| fail(&e.to_string()))
            .and_then(|()| {
                drop(file);
                fs::rename(&temp, output).map_err(|e| fail(&e.to_string()))
            });
        if result.is_err() { let _ = fs::remove_file(&temp); }
        result
    }
}

fn validate_webvtt_settings<'a>(settings: impl Iterator<Item = &'a str>) -> Result<(), &'static str> {
    let mut seen = [false; 5];
    for setting in settings {
        let (name, value) = setting.split_once(':').ok_or("unsupported WebVTT cue settings")?;
        let index = match name {
            "line" => 0,
            "position" => 1,
            "size" => 2,
            "align" => 3,
            "vertical" => 4,
            _ => return Err("unsupported WebVTT cue settings"),
        };
        if std::mem::replace(&mut seen[index], true) {
            return Err("unsupported WebVTT cue settings");
        }
        let valid_percent = |value: &str| value.strip_suffix('%')
            .and_then(|value| value.parse::<u8>().ok()).is_some_and(|value| value <= 100);
        let valid_align = |value: &str| matches!(value, "start" | "center" | "end");
        let valid_position_align = |value: &str| matches!(value, "line-left" | "center" | "line-right");
        let valid = match name {
            "line" => {
                let (value, align) = value.split_once(',').map_or((value, None), |(value, align)| (value, Some(align)));
                (value == "auto" || value.parse::<i32>().is_ok() || valid_percent(value))
                    && align.is_none_or(valid_align)
            }
            "position" => {
                let (value, align) = value.split_once(',').map_or((value, None), |(value, align)| (value, Some(align)));
                valid_percent(value) && align.is_none_or(valid_position_align)
            }
            "size" => valid_percent(value),
            "align" => matches!(value, "start" | "center" | "middle" | "end" | "left" | "right"),
            "vertical" => matches!(value, "rl" | "lr"),
            _ => false,
        };
        if !valid { return Err("unsupported WebVTT cue settings"); }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WebVttTag { Bold, Italic, Underline, Class, Voice, Language }

fn escape_webvtt_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn decode_webvtt_text(text: &str) -> Result<String, &'static str> {
    let mut decoded = String::with_capacity(text.len());
    let mut stack = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        match text.as_bytes()[pos] {
            b'<' => {
                let end = text[pos + 1..].find('>').ok_or("unterminated WebVTT markup")?;
                let raw = &text[pos + 1..pos + 1 + end];
                let closing = raw.strip_prefix('/');
                let raw = closing.unwrap_or(raw).trim();
                let (name, attributes) = raw.find(char::is_whitespace).map_or((raw, ""), |index| (&raw[..index], raw[index..].trim()));
                let valid_classes = |classes: &str| !classes.is_empty() && classes.split('.')
                    .all(|class| !class.is_empty() && class.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')));
                let tag = match name {
                    "b" if attributes.is_empty() => WebVttTag::Bold,
                    "i" if attributes.is_empty() => WebVttTag::Italic,
                    "u" if attributes.is_empty() => WebVttTag::Underline,
                    "c" if attributes.is_empty() => WebVttTag::Class,
                    name if name.strip_prefix("c.").is_some_and(valid_classes) && attributes.is_empty() => WebVttTag::Class,
                    "v" if (closing.is_none() && !attributes.is_empty()) || (closing.is_some() && attributes.is_empty()) => WebVttTag::Voice,
                    "lang" if (closing.is_none() && !attributes.is_empty()) || (closing.is_some() && attributes.is_empty()) => WebVttTag::Language,
                    "br" if closing.is_none() && attributes.is_empty() => {
                        decoded.push('\n');
                        pos += end + 2;
                        continue;
                    }
                    _ => return Err("WebVTT markup is unsupported"),
                };
                if closing.is_some() {
                    if stack.pop() != Some(tag) { return Err("invalid WebVTT markup nesting"); }
                } else {
                    stack.push(tag);
                }
                pos += end + 2;
            }
            b'&' => {
                let end = text[pos + 1..].find(';').ok_or("unsupported WebVTT entity")?;
                let value = match &text[pos + 1..pos + 1 + end] {
                    "amp" => '&', "lt" => '<', "gt" => '>', "lrm" => '\u{200e}',
                    "rlm" => '\u{200f}', "nbsp" => '\u{00a0}',
                    _ => return Err("unsupported WebVTT entity"),
                };
                decoded.push(value);
                pos += end + 2;
            }
            _ => {
                let next = text[pos..].char_indices().nth(1).map_or(text.len(), |(index, _)| pos + index);
                decoded.push_str(&text[pos..next]);
                pos = next;
            }
        }
    }
    if stack.is_empty() { Ok(decoded) } else { Err("unclosed WebVTT markup") }
}

/// Renders visible text clips as SubRip, optionally clipped and rebased to a frame range.
pub(crate) fn render(
    project: &crate::document::Project,
    range: Option<crate::export_range::FrameRange>,
) -> Result<String, String> {
    Export::new(project).render(range, Format::Srt)
}

/// YMM4's video sidecar follows VoiceItem.Serif, not the optional text layer or pronunciation.
pub(crate) fn render_voices(
    project: &crate::document::Project, root: usize, range: Option<crate::export_range::FrameRange>,
    include_character: bool,
) -> Result<String, String> {
    use crate::{document::VoiceLine, export_range::{FrameRange, scene_frames}, voice_list::timeline_time};
    use std::fmt::Write;

    let selected = project.scene(root).ok_or("書き出すシーンが見つかりません。")?;
    let mut scenes = vec![Vec::<(FrameRange, &VoiceLine)>::new(); project.additional_scenes.len() + 1];
    // A short scene repeated inside another loop can expand far beyond the source project.
    let mut remaining = 1_000_000usize;
    for index in crate::scene_render::render_order(project, root, range) {
        let scene = project.scene(index).unwrap();
        let full = FrameRange { start: 0, end: scene_frames(scene) };
        let visible = if index == root { range.unwrap_or(full) } else { full };
        let mut cues = Vec::new();
        for clip in scene.tracks.iter().filter(|t| t.visible).flat_map(|t| &t.clips)
            .filter(|c| !c.hidden && visible.intersects(c.start_frame, c.duration_frames))
        {
            if let Some(voice) = &clip.voice {
                if voice.text.trim().is_empty() { continue; }
                cues.push((FrameRange {
                    start: clip.start_frame.max(visible.start),
                    end: (clip.start_frame + clip.duration_frames).min(visible.end),
                }, voice));
            } else if let Some(child) = clip.scene_ref {
                let target = project.scene(child).unwrap();
                let length = scene_frames(target);
                if scenes[child].is_empty() { continue; }
                let map = crate::speed::animated(clip).then(|| crate::speed::Map::new(clip)).transpose()?;
                for &(span, voice) in &scenes[child] {
                    scene_ranges::ranges(scene, target, clip, map.as_ref(), length, span, visible, |mapped| {
                        remaining = remaining.checked_sub(1).ok_or("シーンの繰り返しでボイス字幕が100万件を超えます。")?;
                        cues.push((mapped, voice));
                        Ok(())
                    })?;
                }
            }
        }
        scenes[index] = cues;
    }
    let cues = &mut scenes[root];
    cues.sort_by_key(|(span, _)| span.start);
    let origin = range.map_or(0, |r| r.start);
    let time = |frame| timeline_time(frame - origin, selected.frame_rate_num, selected.frame_rate_den);
    let mut output = String::new();
    for (span, voice) in cues {
        let mut text = String::new();
        if include_character { writeln!(text, ">> {}\n", voice.character).unwrap(); }
        text.push_str(&voice.text);
        let (text, _) = crate::caption_tags::replacement::configured(&text, &[]);
        if output.len().saturating_add(text.len()) > 128 * 1024 * 1024 {
            return Err("ボイス字幕が128 MiBを超えます。".into());
        }
        writeln!(output, "{},{}", time(span.start), time(span.end)).unwrap();

        for line in text.split(['\r', '\n']).filter(|line| !line.trim().is_empty()) {
            writeln!(output, "{line}").unwrap();
        }
        output.push('\n');
    }
    Ok(output)
}

/// Compatibility wrapper for callers that export directly from a project.
pub fn write(project: &crate::document::Project, output: &Path) -> Result<(), String> {
    Export::new(project).write(output)
}


#[cfg(test)]
mod export_tests {
    use super::*;
    use crate::document::{clip, ClipKind, Project, Track, TrackKind};
    fn project() -> Project {
        Project { schema_version: 1, title: String::new(), width: 1, height: 1,
            camera: None,
            additional_scenes: Vec::new(),
            current_frame: 0, grid: None,
            selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
            collapsed_groups: Vec::new(),
            background_argb: 0xff00_0000,
            voice_characters: Default::default(),
            pronunciation: Default::default(),
            frame_rate_num: 30_000, frame_rate_den: 1_001, scale: 100.0,
            audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
            position_x: 0.0, position_y: 0.0, opacity: 100.0,
            rotation: 0.0,
            tracks: vec![Track { id: 1, name: "text".into(), kind: TrackKind::Text,
                audio: Default::default(),
                visible: true, muted: false, color_argb: crate::document::DEFAULT_TRACK_COLOR,
                volume: 100.0, clips: vec![
                    clip(2, "二行目", 15, 15, ClipKind::Text),
                    clip(1, "こんにちは\n世界", 0, 15, ClipKind::Text),
                ] }],
        }
    }
    #[test]
    fn timer_is_not_a_subtitle() {
        let mut p = project();
        p.tracks[0].clips[0].timer = Some(crate::timer::Timer::default());
        assert_eq!(render(&p, None).unwrap(), "1\n00:00:00,000 --> 00:00:00,500\nこんにちは\n世界\n\n");
    }

    #[test]
    fn writes_visible_ruby_base_and_cleared_sections_as_separate_cues() {
        let mut p = project();
        p.frame_rate_num = 10;
        p.frame_rate_den = 1;
        p.tracks[0].clips = vec![clip(2, "<#ff0000><rb東京,とうきょう><c0.5>駅", 0, 10, ClipKind::Text)];
        assert_eq!(render(&p, None).unwrap(),
            "1\n00:00:00,000 --> 00:00:00,500\n東京\n\n2\n00:00:00,500 --> 00:00:01,000\n駅\n\n");
    }

    #[test]
    fn writes_sorted_japanese_multiline_cues_with_rational_frame_times() {
        let path = std::env::temp_dir().join(format!("svvm-export-subs-{}.srt", std::process::id()));
        write(&project(), &path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(),
            "1\n00:00:00,000 --> 00:00:00,500\nこんにちは\n世界\n\n2\n00:00:00,500 --> 00:00:01,001\n二行目\n\n");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn ass_roundtrips_styled_text_and_packs_overlaps_in_source_layer_order() {
        let path = std::env::temp_dir().join(format!("svvm-ass-{}.ASS", std::process::id()));
        let source = "\u{feff}[Script Info]\r\nScriptType: v4.00+\r\n\
            [V4+ Styles]\nFormat: Name, Bold, PrimaryColour\nStyle: Title,-1,&H80332211\n\
            [Events]\nFormat: Start, End, Layer, Style, Text\n\
            Comment: ignored\n\
            Dialogue: 0:00:01.10,0:00:03.00,0,Default,後\n\
            Dialogue: 0:00:00.15,0:00:02.00,9,Title,{\\i1\\u1}𠮷,日{\\r\\b0\\s1\\1c&H0000FF&\\1a&H00&}\\N\\N<#ff0000>\\h終\n\
            Dialogue: 0:00:01.00,0:00:01.50,0,Default,先\n";
        fs::write(&path, source).unwrap();
        let cues = read(&path, 100, 1).unwrap();
        let text = "𠮷,日\n\n<#ff0000>\u{a0}終";
        assert_eq!(read_texts(&path).unwrap(), [text, "先", "後"]);
        assert_eq!((cues[0].start_frame, cues[0].end_frame), (15, 200));
        let mut p = project();
        p.frame_rate_num = 100;
        p.frame_rate_den = 1;
        p.tracks.clear();
        p.tracks = import_tracks(&p, cues, &path).unwrap();
        assert_eq!(p.tracks.len(), 3);
        assert_eq!(p.tracks[0].clips[0].name, "先");
        assert_eq!(p.tracks[1].clips[0].name, "後");
        write(&p, &path).unwrap();
        let cues = read(&path, 100, 1).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(cues[0].text, text);
        assert_eq!(cues[0].layer, Some(2));
        assert_eq!((cues[0].start_frame, cues[0].end_frame), (15, 200));
        let first = &cues[0].decorations[0];
        assert!(first.bold && first.italic && first.underline);
        assert_eq!((first.length, first.foreground), (4, Some(0x7f112233)));
        let last = cues[0].decorations.last().unwrap();
        assert!(last.strikethrough && !last.bold && !last.italic && !last.underline);
        assert_eq!(last.foreground, Some(0xffff0000));
        assert_eq!(frame_timestamp(719999, 200, 1, Format::Ass).unwrap(), "1:00:00.00");
        assert_eq!(frame_timestamp(2, 30000, 1001, Format::Ass).unwrap(), "0:00:00.07");
    }

    #[test]
    fn ass_rejects_malformed_records_and_unsupported_overrides() {
        for record in [
            "0,0:00:01.00,0:00:01.00,text",
            "0,0:00:01.000,0:00:02.00,text",
            "0,0:00:00.00,0:00:60.00,text",
            "0,0:00:00.00,0:00:01.00",
            "bad,0:00:00.00,0:00:01.00,text",
            "0,0:00:00.00,0:00:01.00,{\\b1",
            "0,0:00:00.00,0:00:01.00,{\\b1\\pos(1,2)}text",
            "0,0:00:00.00,0:00:01.00,{\\k30}text",
        ] {
            let input = format!("[Events]\nFormat: Layer, Start, End, Text\nDialogue: {record}");
            let e = parse_texts(Path::new("bad.ass"), &input).unwrap_err();
            assert!(e.contains("bad.ass: line 3:"), "{e}");
        }
    }

    #[test]
    fn lrc_roundtrips_multiline_lyrics_gaps_and_final_duration() {
        let path = std::env::temp_dir().join(format!("svvm-lyrics-{}.LRC", std::process::id()));
        let mut p = project();
        p.tracks[0].clips[0].start_frame = 30;
        write(&p, &path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(),
            "[00:00.000]こんにちは\n[00:00.000]世界\n[00:00.501]\n[00:01.001]二行目\n[00:01.502]\n");
        assert_eq!(read(&path, 30000, 1001).unwrap(), [
            Cue { text: "こんにちは\n世界".into(), start_frame: 0, end_frame: 15, ..Default::default() },
            Cue { text: "二行目".into(), start_frame: 30, end_frame: 45, ..Default::default() },
        ]);
        p.tracks[0].clips[0].start_frame = 10;
        assert!(write(&p, &path).unwrap_err().contains("overlaps"));
        fs::remove_file(path).unwrap();
        assert_eq!(frame_timestamp(7199999, 2000, 1, Format::Lrc).unwrap(), "[60:00.000]");
    }

    #[test]
    fn lrc_sorts_repeated_tags_and_groups_translations_before_rounding() {
        let path = std::env::temp_dir().join(format!("svvm-lrc-import-{}.lrc", std::process::id()));
        fs::write(&path, "\u{feff}[ar:歌手]\r\n[ti:曲名]\r\n[01:02.1][00:00.15][00:00.15]歌詞\r\n\
            [00:00.150]lyrics\n[00:01]\n[OFFSET:+100]\n[length:1:05]").unwrap();
        assert_eq!(read(&path, 10, 1).unwrap(), [
            Cue { text: "歌詞\nlyrics".into(), start_frame: 1, end_frame: 9, ..Default::default() },
            Cue { text: "歌詞".into(), start_frame: 620, end_frame: 650, ..Default::default() },
        ]);
        fs::write(&path, "[offset:-150]\n[60:00.00]最後").unwrap();
        assert_eq!(read(&path, 10, 1).unwrap(), [
            Cue { text: "最後".into(), start_frame: 36002, end_frame: 36032, ..Default::default() },
        ]);
        fs::write(&path, "[offset:+1500]\n[00:00]before\n[00:01]途中\n[00:02]").unwrap();
        assert_eq!(read(&path, 30, 1).unwrap(), [
            Cue { text: "途中".into(), start_frame: 0, end_frame: 15, ..Default::default() },
        ]);
        for bad in ["[00:60]invalid", "[offset:NaN]", "[18446744073709551615:00]overflow", "[00:02"] {
            fs::write(&path, format!("[00:00]ok\n{bad}")).unwrap();
            assert!(read(&path, 30, 1).unwrap_err().contains("line 2"));
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn webvtt_roundtrips_text_and_rational_frame_timing() {
        let mut p = project();
        p.tracks[0].clips = vec![clip(2, "Fish & <chips>\n続き", 15, 15, ClipKind::Text)];
        let path = std::env::temp_dir().join(format!("svvm-vtt-{}.vtt", std::process::id()));
        Export::new(&p).write(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "WEBVTT\n\n00:00:00.500 --> 00:00:01.001\nFish &amp; &lt;chips&gt;\n続き\n\n");
        assert_eq!(read(&path, 30000, 1001).unwrap(), [Cue {
            text: "Fish & <chips>\n続き".into(), start_frame: 15, end_frame: 30,
            ..Default::default()
        }]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn webvtt_accepts_common_settings_and_inline_markup() {
        let path = std::env::temp_dir().join(format!("svvm-vtt-markup-{}.vtt", std::process::id()));
        fs::write(&path, "WEBVTT\n\n00:00.000 --> 00:01.000 align:start line:0 position:50% size:80%\n<b>bold</b><br><c.yellow>text</c>\n").unwrap();
        assert_eq!(read(&path, 30, 1).unwrap(), [Cue {
            text: "bold\ntext".into(), start_frame: 0, end_frame: 30,
            ..Default::default()
        }]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn webvtt_rejects_unsupported_settings_markup_and_entities() {
        let path = std::env::temp_dir().join(format!("svvm-vtt-invalid-{}.vtt", std::process::id()));
        for (body, expected) in [
            ("00:00.000 --> 00:01.000 foo:bar\ntext\n", "cue settings"),
            ("00:00.000 --> 00:01.000\n<ruby>text</ruby>\n", "markup"),
            ("00:00.000 --> 00:01.000\n&unknown;text\n", "entity"),
        ] {
            fs::write(&path, format!("WEBVTT\n\n{body}")).unwrap();
            assert!(read(&path, 30, 1).unwrap_err().contains(expected));
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn sub_and_sbv_roundtrip_rational_frames_multiline_text_and_day_boundaries() {
        for (ext, header) in [("SUB", "00:00:00,00:00:00.5005000"), ("sbv", "0:00:00.000,0:00:00.500")] {
            let path = std::env::temp_dir().join(format!("svvm-sub-{}.{ext}", std::process::id()));
            write(&project(), &path).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap().lines().next(), Some(header));
            let cues = read(&path, 30000, 1001).unwrap();
            assert_eq!(cues[0].text, "こんにちは\n世界");
            assert_eq!((cues[0].end_frame, cues[1].start_frame, cues[1].end_frame), (15, 15, 30));
            fs::write(&path, "\u{feff}1.00:00:00.0499999, 1.00:00:00.0500000\r\n日付\r\n").unwrap();
            let cue = read(&path, 10, 1).unwrap().remove(0);
            assert_eq!((cue.start_frame, cue.end_frame), (864000, 864001));
            fs::write(&path, "0:00:01,0:00:02\nA\n\n0:00:02.00000001,0:00:03\nB").unwrap();
            assert!(read(&path, 30, 1).unwrap_err().contains("cue 2"));
            fs::remove_file(path).unwrap();
        }
        assert_eq!(frame_timestamp(86400, 1, 1, Format::Sub).unwrap(), "1.00:00:00");
    }

    #[test]
    fn skips_hidden_clips_without_shifting_visible_timing() {
        let path = std::env::temp_dir().join(format!("svvm-hidden-export-subs-{}.srt", std::process::id()));
        let mut project = project();
        project.tracks[0].clips[1].hidden = true;
        write(&project, &path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(),
            "1\n00:00:00,500 --> 00:00:01,001\n二行目\n\n");
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn ranged_render_clips_cues_at_both_boundaries_and_rebases_timestamps() {
        let range = crate::export_range::FrameRange { start: 10, end: 20 };
        assert_eq!(render(&project(), Some(range)).unwrap(),
            "1\n00:00:00,000 --> 00:00:00,166\nこんにちは\n世界\n\n2\n00:00:00,166 --> 00:00:00,333\n二行目\n\n");
    }
    #[test]
    fn invalid_cue_leaves_existing_file_unchanged() {
        let path = std::env::temp_dir().join(format!("svvm-invalid-export-subs-{}.srt", std::process::id()));
        fs::write(&path, "keep").unwrap();
        let mut project = project();
        project.tracks[0].clips[0].name = "bad\n\nseparator".into();
        assert!(write(&project, &path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn rejects_bare_cr_separator_after_newline_normalization() {
        let path = std::env::temp_dir().join(format!("svvm-bare-cr-subs-{}.srt", std::process::id()));
        let mut project = project();
        project.tracks[0].clips[0].name = "first\r \rseparator".into();
        assert!(write(&project, &path).unwrap_err().contains("invalid SRT separator"));
        assert!(!path.exists());
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_japanese_multiline_and_rational_half_open_boundaries() {
        let path = std::env::temp_dir().join(format!("svvm-subs-{}.srt", std::process::id()));
        fs::write(&path, "\u{feff}1\r\n00:00:00,000 --> 00:00:00,500\r\nこんにちは\r\n世界\r\n\r\n2\r\n00:00:00,500 --> 00:00:01,000\r\n次\r\n").unwrap();
        let result = read(&path, 30000, 1001).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(result, vec![
            Cue { text: "こんにちは\n世界".into(), start_frame: 0, end_frame: 15, ..Default::default() },
            Cue { text: "次".into(), start_frame: 15, end_frame: 30, ..Default::default() },
        ]);
    }

    #[test]
    fn keeps_subframe_boundaries_equal_for_voice_timing() {
        let path = std::env::temp_dir().join(format!("svvm-subframe-subs-{}.srt", std::process::id()));
        fs::write(&path, "1\n00:00:00,001 --> 00:00:00,002\n>> A: Hi\n").unwrap();
        let cues = read(&path, 30, 1).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!((cues[0].start_frame, cues[0].end_frame), (0, 0));
        let layers = layers(cues, 0).unwrap();
        assert_eq!(layers[0][0].duration_frames, 1);
    }

    #[test]
    fn malformed_cue_returns_contextual_error_not_partial_results() {
        let path = std::env::temp_dir().join(format!("svvm-bad-subs-{}.srt", std::process::id()));
        fs::write(&path, "1\n00:00:00,000 --> 00:00:01,000\nok\n\n2\n00:00:61,000 --> 00:00:62,000\nbad\n").unwrap();
        let error = read(&path, 24, 1).unwrap_err();
        fs::remove_file(path).unwrap();
        assert!(error.contains("cue 2") && error.contains("invalid start timestamp"));
    }

    #[test]
    fn imports_overlaps_on_minimum_tracks_and_exports_them_again() {
        use crate::document::{clip, ClipKind, Project, Track, TrackKind};

        let mut existing_clip = clip(20, "hidden", 0, 1, ClipKind::Text);
        existing_clip.hidden = true;
        let project = Project {
            schema_version: 1,
            title: String::new(),
            camera: None,
            width: 1,
            height: 1,
            additional_scenes: Vec::new(),
            current_frame: 0, grid: None,
            selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
            collapsed_groups: Vec::new(),
            background_argb: 0xff00_0000,
            voice_characters: Default::default(),
            pronunciation: Default::default(),
            frame_rate_num: 30,
            frame_rate_den: 1,
            scale: 100.0,
            audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
            position_x: 0.0,
            position_y: 0.0,
            opacity: 100.0,
            rotation: 0.0,
            tracks: vec![Track {
                id: 10,
                audio: Default::default(),
                name: "existing".into(),
                kind: TrackKind::Text,
                visible: true,
                muted: false,
                color_argb: crate::document::DEFAULT_TRACK_COLOR,
                volume: 100.0,
                clips: vec![existing_clip],
            }],
        };
        let cues = vec![
            Cue { text: "first".into(), start_frame: 0, end_frame: 10, ..Default::default() },
            Cue { text: "overlap".into(), start_frame: 2, end_frame: 8, ..Default::default() },
            Cue { text: "reuse".into(), start_frame: 8, end_frame: 12, ..Default::default() },
            Cue { text: "last".into(), start_frame: 10, end_frame: 15, ..Default::default() },
        ];
        let tracks = import_tracks(&project, cues, Path::new("dialogue.srt")).unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].clips.iter().map(|clip| clip.name.as_str()).collect::<Vec<_>>(),
            ["first", "last"]);
        assert_eq!(tracks[1].clips.iter().map(|clip| clip.name.as_str()).collect::<Vec<_>>(),
            ["overlap", "reuse"]);
        assert_eq!(tracks.iter().map(|track| track.id).collect::<Vec<_>>(), [11, 12]);
        let mut imported = project;
        let mut history = crate::document::History::default();
        history.execute(&mut imported, crate::document::EditCommand::AddTracks { tracks }).unwrap();
        let rendered = render(&imported, None).unwrap();
        assert!(history.undo(&mut imported).unwrap());
        assert_eq!(imported.tracks.len(), 1);
        assert_eq!(imported.tracks[0].clips[0].id, 20);
        let path = std::env::temp_dir().join(format!("svvm-overlap-subs-{}.srt", std::process::id()));
        fs::write(&path, rendered).unwrap();
        let reimported = read(&path, 30, 1).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(reimported.iter().map(|cue| cue.text.as_str()).collect::<Vec<_>>(),
            ["first", "overlap", "reuse", "last"]);
        assert_eq!(reimported[0].start_frame, 0);
        assert!(reimported[1].start_frame < reimported[0].end_frame);
        assert!(reimported[2].start_frame < reimported[3].start_frame);
    }
}
