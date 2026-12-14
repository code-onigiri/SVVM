pub(crate) mod replacement;
mod style;
mod timing;

use crate::document::{TextDecoration, TextStyle};
use regex::Regex;
use std::{borrow::Cow, ops::Range, sync::LazyLock};

pub(crate) struct Ruby {
    pub base: Range<usize>,
    pub reading: String,
    pub size: f64,
    pub x: f64,
    pub y: f64,
    pub font: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub fill: Option<u32>,
    pub border: Option<u32>,
}

pub(crate) struct Parsed {
    pub text: String,
    pub decorations: Vec<TextDecoration>,
    pub timing: timing::Timing,
    pub ruby: Vec<Ruby>,
}

fn ruby(tag: &str, start: usize) -> Option<(String, Ruby)> {
    if !tag.get(1..3)?.eq_ignore_ascii_case("rb") {
        return None;
    }
    let mut parts = vec![String::new()];
    let mut chars = tag[3..tag.len() - 1].chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ',' => parts.push(String::new()),
            '\\' if chars.next_if_eq(&',').is_some() => parts.last_mut()?.push(','),
            _ => parts.last_mut()?.push(c),
        }
    }
    let part = |i: usize| parts.get(i).map(|v| v.trim()).filter(|s| !s.is_empty());
    let base = part(0)?;
    let reading = part(1)?;
    if reading.contains(['\r', '\n']) {
        return None;
    }
    let size = part(2).map_or(Some(50.), |s| style::arithmetic(s, 50.))?;
    let number = |i| part(i).unwrap_or("0").parse::<f64>().ok().filter(|v| v.is_finite());
    let color = |i| part(i).map_or(Some(None), |s| style::color(s).map(Some));
    let font = part(5);
    if font.is_some_and(|name| !crate::document::valid_font_family(name)) {
        return None;
    }
    Some((
        base.into(),
        Ruby {
            base: start..start + base.len(),
            reading: reading.into(),
            size,
            x: number(3)?,
            y: number(4)?,
            font: font.map(Into::into),
            bold: part(6).map(|s| s.contains(['b', 'B'])),
            italic: part(6).map(|s| s.contains(['i', 'I'])),
            fill: color(7)?,
            border: color(8)?,
        },
    ))
}

// Map raw UTF-16 positions to visible text while keeping editor decorations lossless.
pub(crate) fn parse(raw: &str, style: Option<&TextStyle>, ranges: &[TextDecoration]) -> Option<Parsed> {
    parse_inner(raw, style, ranges, false)
}

pub(crate) fn for_render(clip: &crate::document::Clip) -> Option<Parsed> {
    let style = clip.text_style.as_ref();
    let rules = replacement::configured_rules();
    if rules.is_empty() {
        let trim = style.is_some_and(|s| s.trim_end_space && (!clip.decorations.is_empty() || clip.name.contains('<')));
        return parse_inner(&clip.name, style, &clip.decorations, trim);
    }
    let (text, decorations, replaced) = replacement::apply(&clip.name, &clip.decorations, rules);
    let trim = style.is_some_and(|s| s.trim_end_space &&
        (!decorations.is_empty() || text.contains('<')));
    parse_inner(&text, style, &decorations, trim)
        .or_else(|| replaced.then(|| Parsed {
            text, decorations, timing: timing::Timing::default(), ruby: Vec::new(),
        }))
}

fn parse_inner(raw: &str, style: Option<&TextStyle>, ranges: &[TextDecoration], trim: bool) -> Option<Parsed> {
    if !trim && !raw.contains('<') {
        return None;
    }
    const TAG: &str = r"\\?<(?i-u:[#sprwcl@])[^<>]*>";
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(TAG).unwrap());
    // Consume line-end spaces like invisible tags so timing, ruby, and UTF-16
    // decoration offsets are translated in the same pass, before layout.
    static WITH_SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"{TAG}|(?mR:[\s&&[^\r\n]]+$)")).unwrap());
    let mut tags = if trim { &WITH_SPACES } else { &TAGS }.find_iter(raw).peekable();
    tags.peek()?;
    let default = TextStyle::default();
    let style = style.unwrap_or(&default);
    let mut state = style::State::default();
    let mut timing = timing::Timing::default();
    let mut rubies = Vec::new();
    let mut text = String::with_capacity(raw.len());
    let mut decorations = Vec::new();
    let mut ranges = ranges.iter().peekable();
    let mut pos = 0;
    let mut raw_units = 0;
    let mut clean_units = 0;
    let mut changed = false;
    let mut fragment = |s: &str, source: usize, start: usize, state: &style::State, text: &mut String| {
        text.push_str(s);
        let mut i = source;
        let end = i + s.encode_utf16().count();
        while i < end {
            while ranges.peek().is_some_and(|r| r.start + r.length <= i) {
                ranges.next();
            }
            let (mut run, next) = match ranges.peek() {
                Some(r) if r.start <= i => ((*r).clone(), (r.start + r.length).min(end)),
                Some(r) => (TextDecoration::default(), r.start.min(end)),
                None => (TextDecoration::default(), end),
            };
            state.merge(&mut run);
            run.start = start + (i - source);
            run.length = next - i;
            if !run.is_plain() {
                decorations.push(run);
            }
            i = next;
        }
        end - source
    };
    let mut append = |s: &str, source: usize, start: usize, state: &mut style::State, text: &mut String| {
        let mut n = 0;
        for part in s.split_inclusive('\n') {
            n += fragment(part, source + n, start + n, state, text);
            if part.ends_with('\n') {
                state.line_break(style.vertical);
            }
        }
        n
    };
    for m in tags {
        let n = append(&raw[pos..m.start()], raw_units, clean_units, &mut state, &mut text);
        raw_units += n;
        clean_units += n;
        let tag = m.as_str();
        if let Some(literal) = tag.strip_prefix('\\') {
            clean_units += append(literal, raw_units + 1, clean_units, &mut state, &mut text);
        } else if let Some((base, ruby)) = ruby(tag, text.len()) {
            clean_units += append(&base, raw_units + 3, clean_units, &mut state, &mut text);
            rubies.push(ruby);
        } else if tag.starts_with('<') && !timing.apply(tag, clean_units) && !state.apply(tag, style) {
            clean_units += append(tag, raw_units, clean_units, &mut state, &mut text);
            raw_units += tag.encode_utf16().count();
            pos = m.end();
            continue;
        }
        changed = true;
        raw_units += tag.encode_utf16().count();
        pos = m.end();
    }
    if !changed {
        return None;
    }
    append(&raw[pos..], raw_units, clean_units, &mut state, &mut text);
    Some(Parsed { text, decorations, timing, ruby: rubies })
}

pub(crate) fn spoken(raw: &str) -> Cow<'_, str> {
    let Some(parsed) = parse(raw, None, &[]) else { return Cow::Borrowed(raw) };
    if parsed.ruby.is_empty() {
        return Cow::Owned(parsed.text);
    }
    let mut result = String::with_capacity(parsed.text.len());
    let mut pos = 0;
    for ruby in parsed.ruby {
        result.push_str(&parsed.text[pos..ruby.base.start]);
        result.push_str(&ruby.reading);
        pos = ruby.base.end;
    }
    result.push_str(&parsed.text[pos..]);
    Cow::Owned(result)
}

#[test]
fn caption_tags_preserve_literals_and_translate_utf16_ranges() {
    let raw = "𠮷<#ff0000>野<#>家";
    let parsed =
        parse(raw, None, &[TextDecoration { start: 2, length: 13, bold: true, ..Default::default() }]).unwrap();
    assert_eq!(parsed.text, "𠮷野家");
    let red = &parsed.decorations[0];
    assert_eq!((red.start, red.length, red.foreground, red.bold), (2, 1, Some(0xffff0000), true));
    assert_eq!(spoken(r"\<#123456>と<rb東京,とうきょう>へ<w0.5>。"), "<#123456>ととうきょうへ。");
    let named = parse("<#DarkRed>赤", None, &[]).unwrap();
    assert_eq!(named.text, "赤");
    assert_eq!(named.decorations[0].foreground, Some(0xff8b_0000));
    assert!(matches!(spoken("abc<w?> <r-1> <rb>"), Cow::Borrowed(_)));
}

#[test]
fn trimmed_spaces_do_not_consume_timing_slots_or_shift_decorations() {
    use crate::document::{clip, ClipKind};
    let mut caption = clip(1, "𠮷　 \r\n<w0.5>夜  ", 0, 60, ClipKind::Text);
    caption.text_style = Some(TextStyle { trim_end_space: true, ..Default::default() });
    caption.decorations.push(TextDecoration { start: 12, length: 1, bold: true, ..Default::default() });
    let parsed = for_render(&caption).unwrap();
    assert_eq!(parsed.text, "𠮷\r\n夜");
    assert_eq!((parsed.decorations[0].start, parsed.decorations[0].length), (4, 1));
    assert_eq!(parsed.timing.sections(&parsed.text, 100.)[0].slots_ms, [0., 100., 200., 800.]);
}

#[test]
fn caption_position_and_rotation_tags_preserve_native_arithmetic_and_groups() {
    let parsed = parse("<p10,-20>a<pp+10,-10>b<rot30>c<rot+=15>d<rot>e", None, &[]).unwrap();
    assert_eq!(parsed.text, "abcde");
    assert_eq!(parsed.decorations.len(), 5);
    let a = &parsed.decorations[0];
    assert_eq!((a.offset_x, a.offset_y, a.absolute_x, a.absolute_y, a.position_group), (10.0, 20.0, true, false, 1));
    let b = &parsed.decorations[1];
    assert_eq!((b.offset_x, b.offset_y, b.absolute_x, b.absolute_y, b.position_group), (14.8, 24.8, false, false, 2));
    assert_eq!((parsed.decorations[2].rotation_z, parsed.decorations[2].rotation_group), (30.0, 1));
    assert_eq!((parsed.decorations[3].rotation_z, parsed.decorations[3].rotation_group), (45.0, 2));
    assert_eq!((parsed.decorations[4].rotation_z, parsed.decorations[4].rotation_group), (0.0, 0));
}

#[test]
fn malformed_position_tag_stays_literal() {
    assert_eq!(spoken("<pnope,nope>x"), "<pnope,nope>x");
    let parsed = parse("<p=-5,8>日<p*=2,/=2>月<p,+2>星", None, &[]).unwrap();
    let runs = parsed.decorations;
    assert_eq!((runs[0].offset_x, runs[0].absolute_x, runs[0].offset_y), (-5., true, -8.));
    assert_eq!((runs[1].offset_x, runs[1].offset_y), (-10., -4.));
    assert_eq!((runs[2].offset_x, runs[2].offset_y), (-10., -6.));
}

#[test]
fn position_resets_at_native_line_break_axis() {
    let parsed = parse("<p10,20>a\nb", None, &[]).unwrap();
    assert_eq!(parsed.decorations[0].offset_x, 10.0);
    assert_eq!(parsed.decorations[1].offset_x, 0.0);
    assert_eq!(parsed.decorations[1].offset_y, -20.0);
}
