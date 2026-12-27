mod placement;
use super::*;
use crate::document::{TextVerticalAlign, TypewriterDirection};
use svvm_core::animation::random_seed;

fn meiryo(family: &str) -> bool {
    family == "メイリオ" || family.eq_ignore_ascii_case("Meiryo")
}

static HAS_MEIRYO: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
    std::process::Command::new("fc-match").args(["-f", "%{family}", "Meiryo"]).output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).split(',').any(meiryo))
});

// ADVANCE below was measured against Noto Sans CJK JP; macOS defaults to Hiragino.
static MEIRYO_FALLBACK: std::sync::LazyLock<&str> = std::sync::LazyLock::new(|| {
    const NOTO: &str = "Noto Sans CJK JP";
    let installed = std::process::Command::new("fc-match").args(["-f", "%{family}", NOTO]).output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).split(',').any(|family| family == NOTO));
    if installed { NOTO } else { crate::JAPANESE_FONT }
});

pub(super) fn style(clip: &Clip, tagged: bool) -> Option<std::borrow::Cow<'_, TextStyle>> {
    use std::borrow::Cow;
    match clip.text_style.as_ref() {
        Some(s) if tagged || s.vertical || s.typewriter() || s.split_by_character || s.letter_spacing != 0.
            || meiryo(&s.font_family)
            || s.underline || s.strikethrough || !clip.decorations.is_empty() => {
            Some(Cow::Borrowed(s))
        }
        None if tagged || !clip.decorations.is_empty() => Some(Cow::Owned(TextStyle::default())),
        _ => None,
    }
}

fn order(direction: TypewriterDirection, count: usize, seed: u32) -> impl Fn(usize) -> usize {
    let mut ranks = Vec::new();
    if direction == TypewriterDirection::Random {
        // Stable across preview seeks and independent export processes.
        ranks.extend(0..count);
        let mut state = seed;
        for i in (1..count).rev() {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            ranks.swap(i, state as usize % (i + 1));
        }
    }
    move |i| match direction {
        TypewriterDirection::FromFirst => i,
        TypewriterDirection::FromLast => count - 1 - i,
        TypewriterDirection::Random => ranks[i],
    }
}

// YMM4 rounds frame times to the nearest 100 ns, but truncates the
// interval product. Find the first frame whose rounded time reaches a tick.
fn first_frame(ticks: u128, num: u128, ticks_per_second: u128) -> u64 {
    ((ticks * 2).saturating_sub(1) * num).div_ceil(2 * ticks_per_second).min(u64::MAX as u128) as u64
}

#[test]
fn typewriter_uses_rounded_frame_times_at_thirty_fps() {
    assert_eq!(first_frame(666_667, 30, 10_000_000), 2);
    assert_eq!(first_frame(666_668, 30, 10_000_000), 3);
    assert_eq!(first_frame(0, 30, 10_000_000), 0);
}

// ponytail: approximate the same Japanese advances used for line wrapping;
// a shaped font run is needed for exact mixed-script ruby placement.
fn glyph_width(c: &str, size: f32) -> f32 {
    size * if c.is_ascii() { 0.6 } else { 1. }
}

fn line_width(line: &str, size: f32, step: f32) -> f32 {
    line.graphemes(true).map(|c| step + glyph_width(c, size)).sum::<f32>() - step
}


fn glyph(ass: &mut String, text: &str, tags: &str, start: u64, end: u64) {
    ass.push_str(if start == 0 && end > 0 { tags } else { r"\alpha&HFF&" });
    if start < end {
        for (at, alpha) in [(start, tags), (end, r"\alpha&HFF&")] {
            if at == 0 {
                continue;
            }
            let ms = at.saturating_mul(10);
            write!(ass, r"\t({},{},{alpha})", ms - 2, ms - 1).unwrap();
        }
    }
    ass.push('}');
    // Keep user text literal even when it looks like an ASS override.
    for ch in text.chars() {
        if matches!(ch, '{' | '}') {
            ass.push('\\');
        }
        ass.push(ch);
        if ch == '\\' {
            ass.push('\u{200b}');
        }
    }
}

fn ruby_event(
    out: &mut String,
    ruby: &crate::caption_tags::Ruby,
    reading: &str,
    style: &TextStyle,
    run: Option<&crate::document::TextDecoration>,
    scale: f32,
    x: f32,
    y: f32,
    parent_count: usize,
    span: Option<&placement::Span>,
    bounds: impl Fn(usize) -> (u64, u64),
    origin: (f32, f32),
) {
    let parent = f32::from(style.font_size) * scale * run.map_or(1., |r| r.scale as f32);
    let size = (parent * ruby.size as f32 / 100.).clamp(1., 16384.);
    let distance = (parent + size) * 0.5;
    let across = if style.vertical { y + distance } else { y - distance };
    let (x, y) = if let Some(span) = span {
        span.place(style.vertical, x, across)
    } else if style.vertical {
        (across, x)
    } else {
        (x, across)
    };
    let x = x + ruby.x as f32 * scale - origin.0;
    let y = y + ruby.y as f32 * scale - origin.1;
    let fill = ruby
        .fill
        .or_else(|| run.and_then(|r| r.foreground))
        .unwrap_or((u32::from(style.fill_alpha) << 24) | style.fill);
    let border = ruby.border.or_else(|| run.and_then(|r| r.decoration_color)).unwrap_or(0xff000000 | style.outline);
    let bold = ruby.bold.unwrap_or(style.bold || run.is_some_and(|r| r.bold));
    let italic = ruby.italic.unwrap_or(style.italic || run.is_some_and(|r| r.italic));
    let font = ruby.font.as_deref().or_else(|| run.and_then(|r| r.font.as_deref()));
    write!(out, "\nDialogue: 1,0:00:00.00,99:59:59.99,Default,,0,0,0,,{{\\an5\\pos({x},{y})\\fs{}\\b{}\\i{}\\u0\\s0\\1c&H{:06X}&\\3c&H{:06X}&",
        size * 1.448, bold as u8, italic as u8, fill.swap_bytes() >> 8, border.swap_bytes() >> 8).unwrap();
    if let Some(span) = span {
        write!(out, r"\frz{}", if style.vertical { 270. } else { 0. } - span.rotation).unwrap();
    }
    if let Some(font) = font.filter(|f| !f.contains(['{', '}', '\\'])) {
        let prefix = if style.vertical { "@" } else { "" };
        write!(out, r"\fn{prefix}{font}").unwrap();
    }
    out.push('}');
    let alpha = format!(r"\1a&H{:02X}&\3a&H{:02X}&", 255 - (fill >> 24), 255 - (border >> 24));
    let count = reading.graphemes(true).count();
    for (i, c) in reading.graphemes(true).enumerate() {
        let (start, end) = bounds(i * parent_count / count);
        out.push('{');
        glyph(out, c, &alpha, start, end);
    }
}

// Preserve the advances of hidden glyphs. One ASS event per line keeps layout
// independent of the playhead and avoids a drawtext filter per character.
pub(super) fn filter(
    clip: &Clip,
    style: &TextStyle,
    parsed: Option<&crate::caption_tags::Parsed>,
    project: &Project,
    path: &Path,
    width: u32,
    height: u32,
    scale: f32,
    preview: Option<u64>,
    isolated: bool,
    mut divided: Option<&mut Vec<divided::Glyph>>,
) -> Result<String, String> {
    if scale == 0. {
        return Ok("null".into());
    }
    let clean = parsed.map_or(clip.name.as_str(), |p| p.text.as_str());
    let sections = parsed.map(|p| p.timing.sections(clean, style.display_interval_ms)).unwrap_or_default();
    let size = (f32::from(style.font_size) * scale).round().max(1.);
    let native_layout = meiryo(&style.font_family) && !style.vertical;
    let fallback = native_layout && !*HAS_MEIRYO;
    let family = if fallback {
        *MEIRYO_FALLBACK
    } else if style.font_family.is_empty() || style.font_family.contains(',') {
        crate::JAPANESE_FONT
    } else {
        &style.font_family
    };
    // libass sizes by ascender minus descender, drawtext by em square.
    // ponytail: use the bundled fonts' metrics; query the face for custom families.
    let ass_size = size * if native_layout && !fallback { 1.5 } else if family.starts_with("DejaVu") { 1.164 } else { 1.448 };
    // Meiryo's line box is 1.5 em with the baseline at 1.06 em. libass positions
    // the centre of Noto CJK's line, whose baseline is 0.436 em below it.
    let line_height = if native_layout { size * 1.5 } else { size };
    let baseline_shift = if fallback { (1.06 - 0.436 - 0.75) * size } else { 0. };
    let rich = parsed.is_some() || !clip.decorations.is_empty();
    let sharp = !rich && sharp_outline(style);
    let encoded = !rich && (sharp || style.shadow.is_some() || style.fill_alpha != 255);
    let (fill, border) = if sharp {
        (0xffff00, 0)
    } else if encoded {
        (0x00ff00, 0xff0000)
    } else {
        (style.fill, style.outline)
    };
    let bgr = |rgb: u32| rgb.swap_bytes() >> 8;
    let outline = if sharp { 0. } else { f32::from(style.outline_width) * scale };
    // libass's @ face uses vertical glyph advances and rotates CJK glyphs
    // back upright. Rotate the baseline clockwise, not the composed image.
    let (prefix, angle, along, across, align) = if style.vertical {
        (
            "@",
            270,
            height,
            width,
            match style.vertical_alignment {
                TextVerticalAlign::Top => 4,
                TextVerticalAlign::Center => 5,
                TextVerticalAlign::Bottom => 6,
            },
        )
    } else {
        (
            "",
            0,
            width,
            height,
            match style.alignment {
                TextAlign::Left => 4,
                TextAlign::Center => 5,
                TextAlign::Right => 6,
            },
        )
    };
    let mut ass = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nWrapStyle: 2\nScaledBorderAndShadow: yes\n\
        [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,{prefix}{family},{ass_size},&H00{:06X},&H00{:06X},&H00{:06X},&H00000000,{},0,{},{},100,100,0,{angle},1,{outline},0,{align},0,0,0,1\n\
        [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        bgr(fill),
        bgr(fill),
        bgr(border),
        -(style.bold as i32),
        -(style.underline as i32),
        -(style.strikethrough as i32)
    );
    let runs = parsed.map_or(&clip.decorations, |p| &p.decorations);
    let header = ass.len();
    let transformed = divided.is_some() || runs.iter().any(|r| r.positioned() || r.rotation_z != 0.);
    let mut ranges = runs.iter().peekable();
    let mut offset = 0;
    let mut tags = String::new();
    let num = u128::from(project.frame_rate_num);
    let ticks = 10_000_000 * u128::from(project.frame_rate_den);
    let duration = (u128::from(clip.duration_frames) * ticks + num / 2) / num;
    let delay = |interval: f64, rank: usize| (interval * rank as f64 * 10_000.) as u128;
    let mut ruby_events = String::new();
    for section_index in 0..sections.len().max(1) {
        let section = sections.get(section_index);
        let source = section.map_or(clean, |s| &clean[s.bytes.clone()]);
        let trimmed = if parsed.is_none() && style.trim_end_space { crate::caption_layout::trim_lines(source) } else { std::borrow::Cow::Borrowed(source) };
        let count: usize = trimmed.graphemes(true).map(|c| if c == "\r\n" { 2 } else { 1 }).sum();
        let display = order(style.display_direction, count, random_seed(clip.id, section_index * 2));
        let hide = order(style.hide_direction, count, random_seed(clip.id, section_index * 2 + 1));
        let section_end = section.and_then(|s| s.end_ms).map_or(duration, |end| delay(end, 1).min(duration));
        let text = crate::caption_layout::wrap(&trimmed, style);
        let newline = |s: &str| matches!(s, "\r" | "\n" | "\r\n");
        let spacing = f32::from(style.line_spacing) * scale;
        let block = line_height + (line_height + spacing) * text.graphemes(true).filter(|s| newline(s)).count() as f32;
        let mut y = across as f32 / 2.
            + if style.vertical {
                match style.alignment {
                    TextAlign::Right => -size / 2.,
                    TextAlign::Center => (block - size) / 2.,
                    TextAlign::Left => block - size / 2.,
                }
            } else {
                baseline_shift + line_height / 2. - match style.vertical_alignment {
                    TextVerticalAlign::Top => 0.,
                    TextVerticalAlign::Center => block / 2.,
                    TextVerticalAlign::Bottom => block,
                }
            };
        let mut layout = placement::Layout::default();
        let mut span_index = 0;
        let mut original = trimmed.graphemes(true).peekable();
        let mut index = 0;
        let mut new_line = true;
        let mut byte = section.map_or(0, |s| s.bytes.start);
        let mut x = 0.;
        let mut ruby_parts = Vec::new();
        let bounds = |i| {
            let rank = display(i);
            let ms = section.and_then(|s| s.slots_ms.get(rank)).copied();
            let show = ms.map_or_else(|| delay(style.display_interval_ms, rank), |v| delay(v, 1));
            let hide = section_end.saturating_sub(delay(style.hide_interval_ms, count - 1 - hide(i)));
            (first_frame(show.min(duration), num, ticks), first_frame(hide, num, ticks))
        };
        for (line_pos, c) in text.grapheme_indices(true) {
            if newline(c) {
                if original.next_if_eq(&c).is_some() {
                    index += c.len();
                    offset += c.len();
                    byte += c.len();
                }
                new_line = true;
                y += if style.vertical { -size - spacing } else { line_height + spacing };
                continue;
            }
            original.next();
            if new_line {
                let center = along as f32 / 2.;
                if transformed {
                    let line = text[line_pos..].split(['\r', '\n']).next().unwrap();
                    layout.line(line, offset, runs, style, scale, center, y, align);
                    span_index = 0;
                } else {
                    let (px, py) = if style.vertical { (y, center) } else { (center, y) };
                    write!(ass, "\nDialogue: 0,0:00:00.00,99:59:59.99,Default,,0,0,0,,{{\\pos({px},{py})}}").unwrap();
                }
                new_line = false;
                if !transformed && parsed.is_some_and(|p| !p.ruby.is_empty()) {
                    let line = text[line_pos..].split(['\r', '\n']).next().unwrap();
                    let advance = line_width(line, size, style.letter_spacing as f32 * scale);
                    x = center
                        - match align {
                            4 => 0.,
                            5 => advance / 2.,
                            _ => advance,
                        };
                }
            }
            if layout.spans.get(span_index + 1).is_some_and(|s| s.start == offset) {
                span_index += 1;
            }
            let span = layout.spans.get(span_index);
            if let Some(s) = span.filter(|s| s.start == offset) {
                x = s.along;
                if divided.is_none() {
                    let (px, py) = s.center(style.vertical, y);
                    write!(ass, "\nDialogue: 0,0:00:00.00,99:59:59.99,Default,,0,0,0,,{{\\an5\\pos({px},{py})}}").unwrap();
                }
            }
            let (start, end) = bounds(index);
            while ranges.peek().is_some_and(|r| r.start + r.length <= offset) {
                ranges.next();
            }
            let run = ranges.peek().filter(|r| r.start <= offset).copied();
            let step = run.and_then(|r| r.character_spacing).unwrap_or(style.letter_spacing) as f32 * scale;
            let em = size * run.map_or(1., |r| r.scale as f32);
            let advance = glyph_width(c, em);
            let origin = if divided.is_some() {
                let (px, py) = span.unwrap().place(style.vertical, x + advance / 2., y);
                let (cx, cy) = (width as f32 / 2., height as f32 / 2.);
                ass.truncate(header);
                write!(ass, "\nDialogue: 0,0:00:00.00,99:59:59.99,Default,,0,0,0,,{{\\an5\\pos({cx},{cy})}}").unwrap();
                (px - cx, py - cy)
            } else { (0., 0.) };
            if let Some(p) = parsed.filter(|p| !p.ruby.is_empty()) {
                if let Ok(i) = p.ruby.binary_search_by_key(&byte, |r| r.base.start) {
                    let ruby = &p.ruby[i];
                    let base = &clean[ruby.base.clone()];
                    let parents = base.graphemes(true).count().min(count - index);
                    if divided.is_some() {
                        // Assign each reading cluster to the same parent as its reveal time.
                        // Reverse the slices so the next visible glyph can take its own part.
                        let n = ruby.reading.graphemes(true).count();
                        let ruby_size = (em * ruby.size as f32 / 100.).clamp(1., 16384.);
                        let mut center = (line_width(base, em, step) - line_width(&ruby.reading, ruby_size, 0.)) / 2.;
                        let mut clusters = ruby.reading.grapheme_indices(true).peekable();
                        for (parent, base_glyph) in base.graphemes(true).take(parents).enumerate() {
                            let first = clusters.peek().map_or(ruby.reading.len(), |c| c.0);
                            let from = (parent * n).div_ceil(parents);
                            let to = ((parent + 1) * n).div_ceil(parents);
                            for _ in from..to { clusters.next(); }
                            let last = clusters.peek().map_or(ruby.reading.len(), |c| c.0);
                            let reading = &ruby.reading[first..last];
                            let width = line_width(reading, ruby_size, 0.);
                            ruby_parts.push((ruby, reading, center + width / 2.));
                            center += width - glyph_width(base_glyph, em) - step;
                        }
                        ruby_parts.reverse();
                    } else {
                        ruby_event(&mut ruby_events, ruby, &ruby.reading, style, run, scale,
                            x + line_width(base, em, step) / 2., y, parents, span, |i| bounds(index + i), origin);
                    }
                }
                if let Some((ruby, reading, center)) = ruby_parts.pop().filter(|(_, reading, _)| !reading.is_empty()) {
                    ruby_event(&mut ruby_events, ruby, reading, style, run, scale,
                        x + center, y, 1, span, |_| (start, end), origin);
                }
            }
            x += advance + step;
            index += 1;
            offset += c.encode_utf16().count();
            byte += c.len();
            ass.push_str(r"{\r");
            if fallback && let [ch @ b' '..=b'~'] = c.as_bytes()
                && run.and_then(|r| r.font.as_deref()).is_none_or(str::is_empty)
            {
                // Measured advance ratios (%) for printable ASCII, Meiryo vs the Nix
                // Noto CJK variable face's default instance. CJK stays at one em.
                const ADVANCE: [u8; 95] = [
                    154,138,120,154,119,117,117,112,147,147,145,154,151,136,151,113,
                    119,119,119,119,119,119,119,119,119,119,186,186,154,154,154,122,
                    115,118,106,109,113,110,110,110,106,157,88,109,110,108,106,107,
                    100,107,116,112,111,105,128,119,129,131,110,147,157,147,154,113,
                    106,108,103,103,102,110,120,115,108,104,134,110,100,108,107,101,
                    102,102,122,113,113,107,121,112,128,121,115,201,181,201,154,
                ];
                write!(ass, r"\fscx{}", ADVANCE[usize::from(*ch - b' ')]).unwrap();
            }
            if let Some(s) = span.filter(|s| s.rotation != 0.) {
                write!(ass, r"\frz{}", angle as f32 - s.rotation).unwrap();
            }
            let tracking = run.and_then(|r| r.character_spacing).unwrap_or(style.letter_spacing) * f64::from(scale);
            if divided.is_none() && tracking != 0. {
                write!(ass, r"\fsp{tracking}").unwrap();
            }
            tags.clear();
            if rich {
                if let Some(r) = run {
                    if let Some(font) = r.font.as_deref().filter(|f| !f.is_empty() && !f.contains(['\\', '{', '}'])) {
                        write!(ass, r"\fn{prefix}{font}").unwrap();
                    }
                    if r.bold {
                        ass.push_str(r"\b1");
                    }
                    if r.underline {
                        ass.push_str(r"\u1");
                    }
                    if r.strikethrough {
                        ass.push_str(r"\s1");
                    }
                    if r.scale != 1. {
                        write!(ass, r"\fs{}", (f64::from(ass_size) * r.scale).clamp(1., 16384.)).unwrap();
                    }
                    if let Some(mode) = r.style_type {
                        let divisor = match mode {
                            3 | 5 => 14.,
                            4 | 6 => 28.,
                            _ => 0.,
                        };
                        let thickness = if divisor == 0. { 0. } else { (size * r.scale as f32 / divisor).max(1.) };
                        write!(ass, r"\bord{thickness}").unwrap();
                    }
                }
                if style.italic || run.is_some_and(|r| r.italic) {
                    ass.push_str(r"\i1");
                }
                let fg = run.and_then(|r| r.foreground).unwrap_or((u32::from(style.fill_alpha) << 24) | style.fill);
                let edge = run.and_then(|r| r.decoration_color).unwrap_or(0xff000000 | style.outline);
                write!(ass, r"\1c&H{:06X}&\3c&H{:06X}&\4c&H{:06X}&", bgr(fg), bgr(edge), bgr(edge)).unwrap();
                let mut shadow = edge >> 24;
                let shadow_style = match run.and_then(|r| r.style_type) {
                    None => style.shadow,
                    Some(1) => Some(crate::document::TextShadow::Normal),
                    Some(2) => Some(crate::document::TextShadow::Light),
                    _ => None,
                };
                if let Some(mode) = shadow_style {
                    write!(ass, r"\shad{}", (size / 24.).max(1.)).unwrap();
                    if mode == crate::document::TextShadow::Light {
                        shadow /= 2;
                    }
                }
                write!(
                    tags,
                    r"\1a&H{:02X}&\3a&H{:02X}&\4a&H{:02X}&",
                    255 - (fg >> 24),
                    255 - (edge >> 24),
                    255 - shadow
                )
                .unwrap();
            } else {
                tags.push_str(r"\alpha&H00&");
            }
            glyph(&mut ass, c, &tags, start, end);
            if let Some(outputs) = divided.as_deref_mut() {
                let frame = preview.unwrap().saturating_sub(clip.start_frame);
                if (start..end).contains(&frame) {
                    ass.push_str(&ruby_events);
                    let path = path.with_extension(format!("{offset}.ass"));
                    outputs.push(divided::Glyph {
                        id: offset, x: origin.0, y: origin.1, start, end,
                        filter: ass_filter(&path, &ass, clip, project, preview, isolated, encoded)?,
                    });
                }
                ruby_events.clear();
            }
        }
    }
    if divided.is_some() { return Ok(String::new()); }
    ass.push_str(&ruby_events);
    ass_filter(path, &ass, clip, project, preview, isolated, encoded)
}

fn ass_filter(path: &Path, ass: &str, clip: &Clip, project: &Project, preview: Option<u64>, isolated: bool, encoded: bool) -> Result<String, String> {
    fs::write(path, ass).map_err(|error| format!("Could not prepare animated caption: {error}"))?;
    // One centisecond per local frame, independent of fractional source FPS.
    // Restore the original timeline before effects, masks or other overlays.
    let (pts, restore) = match preview {
        Some(frame) => (frame.saturating_sub(clip.start_frame).to_string(), "settb=1,setpts=0".into()),
        None => {
            let start = clip.start_frame;
            let (local, global) =
                if isolated { (format!("N-{start}"), "N".into()) } else { ("N".into(), format!("N+{start}")) };
            (local, format!("settb={}/{},setpts={global}", project.frame_rate_den, project.frame_rate_num))
        }
    };
    let straight = if encoded { "" } else { ",format=gbrap,unpremultiply=inplace=1,format=rgba" };
    Ok(format!("settb=1/100,setpts={pts},ass=filename='{}':alpha=1,{restore}{straight}", escape_filter_path(path)))
}
