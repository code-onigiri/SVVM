use super::{ExportCue, Format, TextDecoration, TextStyle, parse_timestamp};
use std::{collections::HashMap, fmt::Write, sync::LazyLock};

pub(super) fn header(width: u32, height: u32) -> String {
    format!("[Script Info]
ScriptType: v4.00+
WrapStyle: 0
PlayResX: {width}
PlayResY: {height}

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
")
}

pub(super) fn parse<T>(content: &str,
    cue: impl Fn(u64, u64, String, Option<i32>, Vec<TextDecoration>) -> Option<T>,
) -> Result<Vec<T>, String> {
    let mut section = "";
    let mut events = false;
    let mut styles = HashMap::new();
    let mut fields = Vec::new();
    let mut soft_break = ' ';
    let mut cues = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with(';') { continue; }
        if let Some(name) = line.trim_end().strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = name;
            events |= section.eq_ignore_ascii_case("Events");
            fields.clear();
            continue;
        }
        let error = |msg: &str| format!("line {}: {msg}", index + 1);
        let (key, value) = line.split_once(':').unwrap_or((line, ""));
        let key = key.trim_end();
        if section.eq_ignore_ascii_case("Script Info") {
            if key.eq_ignore_ascii_case("ScriptType") && !value.trim().eq_ignore_ascii_case("v4.00+") {
                return Err(error("expected ASS ScriptType v4.00+"));
            }
            if key.eq_ignore_ascii_case("WrapStyle") && value.trim() == "2" { soft_break = '\n'; }
            continue;
        }
        let style = section.eq_ignore_ascii_case("V4+ Styles");
        if !style && !section.eq_ignore_ascii_case("Events") { continue; }
        if key.eq_ignore_ascii_case("Comment") { continue; }
        if key.eq_ignore_ascii_case("Format") {
            fields = value.split(',').map(str::trim).collect();
            if !style && (!fields.last().is_some_and(|s| s.eq_ignore_ascii_case("Text")) ||
                ["Layer", "Start", "End", "Text"].iter().any(|name| fields.iter().filter(|f| f.eq_ignore_ascii_case(name)).count() != 1)) {
                return Err(error("ASS Events Format requires Layer, Start, End and a final Text field"));
            }
            continue;
        }
        if fields.is_empty() { return Err(error("missing ASS Format declaration")); }
        let values: Vec<_> = value.splitn(fields.len(), ',').collect();
        if values.len() != fields.len() { return Err(error("missing ASS fields")); }
        let field = |name: &str| fields.iter().position(|f| f.eq_ignore_ascii_case(name)).map(|i| values[i].trim());
        if style && key.eq_ignore_ascii_case("Style") {
            let name = field("Name").filter(|s| !s.is_empty()).ok_or_else(|| error("missing ASS style name"))?;
            let mut run = TextDecoration::default();
            for (column, flag) in [("Bold", &mut run.bold), ("Italic", &mut run.italic),
                ("Underline", &mut run.underline), ("StrikeOut", &mut run.strikethrough)] {
                *flag = match field(column) {
                    Some("-1" | "1") => true,
                    Some("0") | None => false,
                    _ => return Err(error("invalid ASS style switch")),
                };
            }
            if let Some(name) = field("Fontname") { run.font = font(name).map_err(error)?; }
            if let Some(size) = field("Fontsize") { run.scale = scale(size).map_err(error)?; }
            if let Some(value) = field("Spacing") { run.character_spacing = spacing(value).map_err(error)?; }
            if let Some(value) = field("PrimaryColour") {
                let abgr = hex(value, 8).or_else(|| value.parse::<i32>().ok().map(|n| n as u32))
                    .ok_or_else(|| error("invalid ASS primary colour"))?;
                let argb = swap_rgb(abgr) ^ 0xff00_0000;
                run.foreground = (argb != 0xffff_ffff).then_some(argb);
            }
            styles.insert(name, run);
            continue;
        }
        if style || !key.eq_ignore_ascii_case("Dialogue") { return Err(error("unsupported ASS record")); }
        if field("Effect").is_some_and(|v| !v.is_empty()) { return Err(error("unsupported ASS dialogue effect")); }
        let layer = field("Layer").unwrap().parse::<i32>().map_err(|_| error("invalid ASS layer"))?;
        let timestamp = |name| parse_timestamp(field(name).unwrap(), Format::Ass)
            .ok_or_else(|| error("invalid ASS timestamp; expected H:MM:SS.cc"));
        let start = timestamp("Start")?;
        let end = timestamp("End")?;
        if end <= start { return Err(error("end timestamp must follow start")); }
        let base = styles.get(field("Style").unwrap_or("Default")).cloned().unwrap_or_default();
        let (text, runs) = decode(values.last().unwrap(), &base, soft_break).map_err(|e| error(&e))?;
        if text.trim().is_empty() { return Err(error("ASS dialogue has blank text")); }
        let item = cue(start, end, text, Some(layer), runs).ok_or_else(|| error("frame overflow"))?;
        cues.push((start, layer, index, item));
    }
    if !events { return Err("missing ASS [Events] section".into()); }
    cues.sort_unstable_by_key(|&(time, layer, index, _)| (time, layer, index));
    Ok(cues.into_iter().map(|(_, _, _, item)| item).collect())
}

fn hex(value: &str, width: usize) -> Option<u32> {
    let value = value.strip_prefix("&H").or_else(|| value.strip_prefix("&h"))?;
    let digits = value.strip_suffix('&').unwrap_or(value);
    if digits.len() > width || !digits.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
    u32::from_str_radix(digits, 16).ok()
}

// ASS stores transparency and BGR; TextDecoration stores opacity and RGB.
fn swap_rgb(n: u32) -> u32 {
    (n & 0xff00_ff00) | ((n & 255) << 16) | ((n >> 16) & 255)
}

fn font(name: &str) -> Result<Option<String>, &'static str> {
    if !crate::document::valid_font_family(name) || name.contains(['\\', '{', '}']) { return Err("invalid ASS font name"); }
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

fn scale(size: &str) -> Result<f64, &'static str> {
    let size = size.parse::<f64>().map_err(|_| "invalid ASS font size")?;
    let scale = size / f64::from(TextStyle::default().font_size);
    if !(scale > 0. && scale <= 1000.) { return Err("invalid ASS font size"); }
    Ok(scale)
}

fn spacing(value: &str) -> Result<Option<f64>, &'static str> {
    let n = value.parse::<f64>().ok().filter(|n| (-100_000.0..=100_000.0).contains(n)).ok_or("invalid ASS spacing")?;
    Ok((n != 0.).then_some(n))
}

fn apply(tag: &str, run: &mut TextDecoration, base: &TextDecoration) -> Result<(), String> {
    match tag {
        "r" => run.clone_from(base),
        "b0" | "b1" | "b-1" => run.bold = tag != "b0",
        "i0" | "i1" | "i-1" => run.italic = tag != "i0",
        "u0" | "u1" | "u-1" => run.underline = tag != "u0",
        "s0" | "s1" | "s-1" => run.strikethrough = tag != "s0",
        "fn" => run.font.clone_from(&base.font),
        "fs" => run.scale = base.scale,
        "c" | "1c" | "1a" => {
            let mask = if tag == "1a" { 0xff00_0000 } else { 0x00ff_ffff };
            let value = (run.foreground.unwrap_or(u32::MAX) & !mask) | (base.foreground.unwrap_or(u32::MAX) & mask);
            run.foreground = Some(value);
        }
        _ if tag.starts_with("fn") => run.font = font(tag[2..].trim())?,
        _ if tag.starts_with("fsp") => run.character_spacing = spacing(&tag[3..])?,
        _ if tag.starts_with("fs") && tag.as_bytes().get(2).is_some_and(u8::is_ascii_digit) => run.scale = scale(&tag[2..])?,
        _ if tag.starts_with("1a&") => {
            let alpha = 255 - hex(&tag[2..], 2).ok_or("invalid ASS alpha")?;
            run.foreground = Some((alpha << 24) | (run.foreground.unwrap_or(u32::MAX) & 0xffffff));
        }
        _ if tag.starts_with("c&") || tag.starts_with("1c&") => {
            let bgr = hex(tag.trim_start_matches('1').strip_prefix('c').unwrap(), 6).ok_or("invalid ASS colour")?;
            run.foreground = Some((run.foreground.unwrap_or(u32::MAX) & 0xff00_0000) | swap_rgb(bgr));
        }
        _ => return Err(format!("unsupported ASS override tag \\{tag}")),
    }
    Ok(())
}

fn decode(mut rest: &str, base: &TextDecoration, soft_break: char) -> Result<(String, Vec<TextDecoration>), String> {
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut run = base.clone();
    let mut units = 0;
    let mut start = 0;
    loop {
        let i = rest.find(['{', '\\']).unwrap_or(rest.len());
        let literal = &rest[..i];
        text.push_str(literal);
        units += literal.encode_utf16().count();
        rest = &rest[i..];
        if let Some(tail) = rest.strip_prefix('\\') {
            let (ch, used) = match tail.as_bytes().first() {
                Some(b'N') => ('\n', 1), Some(b'n') => (soft_break, 1), Some(b'h') => ('\u{a0}', 1),
                Some(b'{') => ('{', 1), Some(b'}') => ('}', 1), _ => ('\\', 0),
            };
            text.push(ch);
            units += 1;
            rest = &tail[used..];
            continue;
        }
        if start < units && !run.is_plain() {
            runs.push(TextDecoration { start, length: units - start, ..run.clone() });
        }
        start = units;
        if rest.is_empty() { break; }
        let (block, tail) = rest[1..].split_once('}').ok_or("unterminated ASS override block")?;
        if block.contains('{') { return Err("nested ASS override block".into()); }
        // Text before the first override is an ASS comment.
        for tag in block.split('\\').skip(1) { apply(tag.trim(), &mut run, base)?; }
        rest = tail;
    }
    Ok((text, runs))
}

// ASS dialogue is literal, including text that happens to look like editor markup.
pub(super) fn escape_caption_tags(clip: &mut crate::document::Clip) {
    if !clip.name.contains('<') { return; }
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"<(?i-u:[#sprwcl@])[^<>]*>").unwrap());
    let mut positions = Vec::new();
    let mut units = 0;
    let mut prev = 0;
    for tag in TAG.find_iter(&clip.name) {
        units += clip.name[prev..tag.start()].encode_utf16().count();
        positions.push(units);
        prev = tag.start();
    }
    if positions.is_empty() { return; }
    for run in &mut clip.decorations {
        let before = positions.partition_point(|&i| i < run.start);
        run.length += positions.partition_point(|&i| i < run.start + run.length) - before;
        run.start += before;
    }
    clip.name = TAG.replace_all(&clip.name, r"\$0").into_owned();
}

fn set_style(out: &mut String, style: &TextStyle, run: &TextDecoration, reset: bool) -> Result<(), &'static str> {
    let pos = out.len();
    out.push('{');
    if reset { out.push_str(r"\r"); }
    if style.bold || run.bold { out.push_str(r"\b1"); }
    if style.italic || run.italic { out.push_str(r"\i1"); }
    if style.underline || run.underline { out.push_str(r"\u1"); }
    if style.strikethrough || run.strikethrough { out.push_str(r"\s1"); }
    let family = run.font.as_deref().unwrap_or(&style.font_family);
    if !family.is_empty() {
        if family.contains(['{', '}', '\\']) { return Err("unrepresentable ASS font name"); }
        write!(out, "\\fn{family}").unwrap();
    }
    let size = f64::from(style.font_size) * run.scale;
    if size != 48. { write!(out, "\\fs{size}").unwrap(); }
    let spacing = run.character_spacing.unwrap_or(style.letter_spacing);
    if spacing != 0. { write!(out, "\\fsp{spacing}").unwrap(); }
    let argb = run.foreground.unwrap_or((u32::from(style.fill_alpha) << 24) | style.fill);
    if argb & 0xffffff != 0xffffff { write!(out, "\\1c&H{:06X}&", swap_rgb(argb) & 0xffffff).unwrap(); }
    if argb >> 24 != 255 { write!(out, "\\1a&H{:02X}&", 255 - (argb >> 24)).unwrap(); }
    if out.len() == pos + 1 { out.pop(); } else { out.push('}'); }
    Ok(())
}

pub(super) fn encode(cue: &ExportCue, out: &mut String) -> Result<(), &'static str> {
    let default = TextStyle::default();
    let style = cue.style.as_deref().unwrap_or(&default);
    let plain = TextDecoration::default();
    let mut runs = cue.decorations.iter().peekable();
    let mut units = 0;
    let mut boundary = 0;
    let mut chars = cue.text.chars().peekable();
    while let Some(ch) = chars.next() {
        if units >= boundary {
            while runs.peek().is_some_and(|r| r.start + r.length <= units) { runs.next(); }
            let run = match runs.peek() {
                Some(r) if r.start <= units => { boundary = r.start + r.length; *r }
                next => { boundary = next.map_or(usize::MAX, |r| r.start); &plain }
            };
            if units != 0 && out.ends_with('\\') { return Err("literal backslash before ASS style change"); }
            set_style(out, style, run, units != 0)?;
        }
        units += ch.len_utf16();
        match ch {
            '\r' => { if chars.next_if_eq(&'\n').is_some() { units += 1; } out.push_str(r"\N"); }
            '\n' => out.push_str(r"\N"),
            '\u{a0}' => out.push_str(r"\h"),
            '{' | '}' => { out.push('\\'); out.push(ch); }
            '\\' if matches!(chars.peek(), Some('N' | 'n' | 'h')) => return Err("literal ASS escape cannot be represented"),
            '\0' => return Err("NUL in ASS dialogue"),
            _ => out.push(ch),
        }
    }
    Ok(())
}
