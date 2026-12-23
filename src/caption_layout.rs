use crate::document::{Clip, TextStyle, TextVerticalAlign};
use std::borrow::Cow;
use unicode_linebreak::{linebreaks, BreakOpportunity};
use unicode_segmentation::UnicodeSegmentation;

/// Layout only: keep the original speech, editable caption and SRT text intact.
pub(crate) fn wrapped<'a>(text: &'a str, style: Option<&TextStyle>) -> Cow<'a, str> {
    let Some(style) = style else { return Cow::Borrowed(text) };
    if style.trim_end_space && let Cow::Owned(trimmed) = trim_lines(text) {
        return match wrap(&trimmed, style) {
            Cow::Borrowed(_) => Cow::Owned(trimmed),
            Cow::Owned(wrapped) => Cow::Owned(wrapped),
        };
    }
    wrap(text, style)
}

pub(crate) fn trim_lines(text: &str) -> Cow<'_, str> {
    let mut output = String::new();
    let mut start = 0;
    let mut end = 0;
    for line in text.split(['\r', '\n']) {
        let kept = line.trim_end().len();
        if kept != line.len() {
            output.push_str(&text[start..end + kept]);
            start = end + line.len();
        }
        end += line.len() + 1;
    }
    if start == 0 { return Cow::Borrowed(text); }
    output.push_str(&text[start..]);
    Cow::Owned(output)
}

pub(crate) fn wrap<'a>(text: &'a str, style: &TextStyle) -> Cow<'a, str> {
    if style.wrap_width == 0 { return Cow::Borrowed(text); }
    if style.whole_word { return wrapped_words(text, style); }
    let mut output = String::new();
    let mut start = 0;
    let mut used = 0u32;
    let mut previous = 0;
    let mut previous_width = 0;
    let mut opening = false;
    // ponytail: approximate Noto CJK advances in tenths of an em; use shaped advances if fonts become selectable.
    let budget = style.wrap_width * 10;
    for (i, cluster) in text.grapheme_indices(true) {
        if matches!(cluster, "\n" | "\r" | "\r\n") {
            used = 0;
            continue;
        }
        let (width, advance) = cluster_advance(cluster, style);
        if used > 0 && used.saturating_add(width) > budget {
            let carry = used > previous_width && (opening || "、。，．！？：；）」』】〕〉》…ーっゃゅょッャュョ".contains(cluster));
            let end = if carry { previous } else { i };
            output.push_str(&text[start..end]);
            output.push('\n');
            start = end;
            used = if carry { previous_width } else { 0 };
        }
        opening = "（「『【〔〈《".contains(cluster);
        previous = i;
        previous_width = advance;
        used = used.saturating_add(advance);
    }
    if start == 0 { return Cow::Borrowed(text); }
    output.push_str(&text[start..]);
    Cow::Owned(output)
}

fn cluster_advance(cluster: &str, style: &TextStyle) -> (u32, u32) {
    let width = u32::from(style.font_size) * match cluster.as_bytes() {
        [b' ' | b'!' | b'.' | b',' | b':' | b';'] => 4,
        [b'0'..=b'9'] => 6,
        [b'a'..=b'l' | b'n'..=b'v' | b'x'..=b'z'] => 7,
        [b'\t'] => 40,
        _ => 10,
    };
    (width, (width as f64 + style.letter_spacing * 10.).round().max(0.) as u32)
}

fn wrapped_words<'a>(text: &'a str, style: &TextStyle) -> Cow<'a, str> {
    let mut output = String::new();
    let mut used = 0u32;
    let mut start = 0;
    let mut line_start = 0;
    let budget = style.wrap_width * 10;

    for (boundary, opportunity) in linebreaks(text) {
        let token = &text[start..boundary];
        let mut width = 0;
        let mut advance = 0u32;
        for cluster in token.trim_end_matches(['\r','\n']).graphemes(true) {
            let (ink, step) = cluster_advance(cluster, style);
            width = advance.saturating_add(ink);
            advance = advance.saturating_add(step);
        }
        if width > 0 && used > 0 && used.saturating_add(width) > budget {
            output.push_str(&text[line_start..start]);
            output.push('\n');
            line_start = start;
            used = 0;
        }
        used = if opportunity == BreakOpportunity::Mandatory { 0 } else { used.saturating_add(advance) };
        start = boundary;
    }
    if line_start == 0 { return Cow::Borrowed(text); }
    output.push_str(&text[line_start..]);
    Cow::Owned(output)
}

// YMM4 centers a stroke of 1/7 or 1/14 em on the glyph edge.
// drawtext takes the visible outer half in whole pixels.
pub(crate) fn border_widths(font_size: u16) -> [u16; 2] {
    [14, 28].map(|divisor| (font_size / divisor).max(1))
}

pub(crate) fn dialogue_style(text: &str, width: u32, height: u32) -> TextStyle {
    let mut style = TextStyle {
        font_size: (height / 20).clamp(8, 96) as u16,
        wrap_width: (width * 9 / 10).clamp(1, 100_000),
        vertical_alignment: TextVerticalAlign::Bottom,
        bold: true,
        ..Default::default()
    };
    // Keep a long line of speech in the lower third where possible.
    while style.font_size > 8 {
        let rows = wrapped(text, Some(&style)).lines().count();
        if rows * usize::from(style.font_size) * 4 <= height as usize { break; }
        style.font_size = (style.font_size * 9 / 10).max(8);
    }
    style.outline_width = border_widths(style.font_size)[0];
    style
}

pub(crate) fn refit_dialogue(caption: &mut Clip, text: &str, width: u32, height: u32) -> Option<TextStyle> {
    let style = caption.text_style.as_ref()?;
    if caption.name == text || style.wrap_width != (width * 9 / 10).clamp(1, 100_000)
        || *style != dialogue_style(&caption.name, width, height) { return None; }
    caption.text_style.replace(dialogue_style(text, width, height))
}

pub(crate) fn style_dialogue(caption: &mut Clip, width: u32, height: u32) {
    caption.text_style = Some(dialogue_style(&caption.name, width, height));
    caption.position_y = (height as f32 * 0.43).min(1920.);
    caption.always_on_top = true;
}
pub(crate) fn auto_fit(style: &mut TextStyle, text: &str, width: u32, height: u32, margin_percent: u8, min_size: u16) -> bool {
    let measured = text.split('<').scan(false, |inside, part| {
        if *inside {
            *inside = !part.contains('>');
            Some(if *inside { "" } else { part.split_once('>').map_or("", |(_, tail)| tail) })
        } else if let Some((_, tail)) = part.split_once('>') {
            *inside = true;
            Some(tail)
        } else {
            Some(part)
        }
    }).collect::<String>();
    let text = measured.as_str();
    let margin = u32::from(margin_percent.min(40));
    style.wrap_width = (width.saturating_mul(100 - margin * 2) / 100).max(1);
    while style.font_size > min_size.max(1) {
        let rows = wrapped(text, Some(style)).lines().count();
        if rows.saturating_mul(usize::from(style.font_size)) <= height.saturating_mul(100 - margin * 2) as usize / 100 {
            return true;
        }
        style.font_size -= 1;
    }
    let fits = wrapped(text, Some(style)).lines().count().saturating_mul(usize::from(style.font_size)) <= height.saturating_mul(100 - margin * 2) as usize / 100;
    if !fits { style.font_size = min_size.max(1); }
    fits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_fit_ignores_markup_for_measurement() {
        let mut style = TextStyle { font_size: 20, ..Default::default() };
        assert!(auto_fit(&mut style, "<very-long-style-tag>短</very-long-style-tag>", 100, 8, 0, 8));
    }

    #[test]
    fn auto_fit_wraps_then_shrinks_and_reports_minimum_overflow() {
        let mut style = TextStyle { font_size: 40, ..Default::default() };
        assert!(auto_fit(&mut style, "これは長い字幕です", 240, 100, 10, 8));
        assert_eq!(style.wrap_width, 192);
        let mut style = TextStyle { font_size: 40, ..Default::default() };
        assert!(!auto_fit(&mut style, &"長".repeat(100), 80, 20, 10, 8));
        assert_eq!(style.font_size, 8);
    }

    #[test]
    fn trims_only_at_explicit_line_ends_before_wrapping() {
        let mut style = TextStyle { trim_end_space: true, ..Default::default() };
        let source = " 日 本　\r\n\t\r文字  \n  ";
        assert_eq!(wrapped(source, Some(&style)), " 日 本\r\n\r文字\n");
        style.wrap_width = 48;
        assert_eq!(wrapped("月  \n火　", Some(&style)), "月\n火");
        style.trim_end_space = false;
        style.wrap_width = 0;
        assert_eq!(wrapped(source, Some(&style)), source);
    }

    #[test]
    fn wraps_graphemes_without_rewriting_line_breaks_or_orphaning_punctuation() {
        let style = TextStyle { font_size: 20, wrap_width: 60, ..Default::default() };
        assert_eq!(wrapped("こんにちは。", Some(&style)), "こんに\nちは。");
        assert_eq!(wrapped("テスト。\r\nか\u{3099}くせい", Some(&style)), "テス\nト。\r\nか\u{3099}くせ\nい");
        assert_eq!(wrapped("あ「いうえ」", Some(&style)), "あ「い\nうえ」");
        assert!(matches!(wrapped("一二三", Some(&style)), Cow::Borrowed(_)));
        assert!(matches!(wrapped("一二三四", None), Cow::Borrowed(_)));
    }

    #[test]
    fn wraps_whole_words_and_uses_unicode_line_break_rules() {
        let style = TextStyle { font_size: 20, wrap_width: 60, whole_word: true, ..Default::default() };
        assert_eq!(wrapped("hello world", Some(&style)), "hello \nworld");
        assert_eq!(wrapped("日本語、文章", Some(&style)), "日本\n語、文\n章");
        assert_eq!(wrapped("supercalifragilistic", Some(&style)), "supercalifragilistic");
        assert_eq!(wrapped("ab\ncd", Some(&style)), "ab\ncd");
        assert_eq!(wrapped("ab\r\ncd", Some(&style)), "ab\r\ncd");
        let spaced = TextStyle { letter_spacing: 2., wrap_width: 42, ..style };
        assert_eq!(wrapped("青空に\r\n雪が", Some(&spaced)), "青空\nに\r\n雪が");
    }

    #[test]
    fn vertical_whole_word_wrapping_uses_wrap_width_as_the_progression_limit() {
        let style = TextStyle { font_size: 20, wrap_width: 60, whole_word: true, vertical: true, ..Default::default() };
        assert_eq!(wrapped("日本語、文章", Some(&style)), "日本\n語、文\n章");
    }
}
