use crate::document::{Clip, TextAlign, TextStyle, TextVerticalAlign};
use std::{collections::BTreeMap, fmt::Write as _};

pub(super) fn read(
    clip: &mut Clip,
    props: &BTreeMap<String, String>,
    section: &str,
    diagnostics: &mut Vec<String>,
) -> Result<(), String> {
    let known = ["_name", "text", "サイズ", "表示速度", "color", "color2", "font", "align", "spacing_x", "spacing_y", "B", "I", "type", "autoadjust", "移動座標上に表示する"];
    for key in props.keys().filter(|key| !known.contains(&key.as_str())) {
        diagnostics.push(format!("unsupported EXO text property {key} in [{section}]"));
    }
    if props.get("表示速度").is_some_and(|v| v.parse::<f64>().ok() != Some(0.)) {
        diagnostics.push(format!("unsupported EXO text display speed in [{section}]"));
    }
    if props.get("color2").is_some_and(|v| !matches!(v.as_str(), "0" | "000000" | "00000000")) {
        diagnostics.push(format!("unsupported EXO text secondary color in [{section}]"));
    }
    if props.get("type").is_some_and(|v| v != "0") || props.get("autoadjust").is_some_and(|v| v != "0")
        || props.get("移動座標上に表示する").is_some_and(|v| v != "0") {
        diagnostics.push(format!("unsupported EXO text option in [{section}]"));
    }
    let Some(style) = props.iter().any(|(key, _)| matches!(key.as_str(), "サイズ" | "font" | "color" | "B" | "I" | "align" | "spacing_x" | "spacing_y"))
        .then(|| clip.text_style.get_or_insert_with(TextStyle::default)) else { return Ok(()) };
    for (key, value) in props {
        match key.as_str() {
            "サイズ" => style.font_size = value.parse().map_err(|_| format!("invalid EXO text size in [{section}]"))?,
            "font" => style.font_family.clone_from(value),
            "color" => style.fill = u32::from_str_radix(value.trim_start_matches("0x").trim_start_matches('#'), 16)
                .map_err(|_| format!("invalid EXO text color in [{section}]"))? & 0x00ff_ffff,
            "B" => style.bold = value.parse::<u8>().map_err(|_| format!("invalid EXO text bold in [{section}]"))? != 0,
            "I" => style.italic = value.parse::<u8>().map_err(|_| format!("invalid EXO text italic in [{section}]"))? != 0,
            "align" => {
                (style.alignment, style.vertical_alignment) = alignment(value.parse().map_err(|_| format!("invalid EXO text alignment in [{section}]"))?)
                    .ok_or_else(|| format!("invalid EXO text alignment in [{section}]"))?;
            }
            "spacing_x" => style.letter_spacing = value.parse().map_err(|_| format!("invalid EXO text spacing in [{section}]"))?,
            "spacing_y" => style.line_spacing = value.parse().map_err(|_| format!("invalid EXO line spacing in [{section}]"))?,
            _ => {}
        }
    }
    Ok(())
}

fn alignment(value: u8) -> Option<(TextAlign, TextVerticalAlign)> {
    let (horizontal, vertical) = match value {
        0 => (TextAlign::Left, TextVerticalAlign::Top),
        1 => (TextAlign::Center, TextVerticalAlign::Top),
        2 => (TextAlign::Right, TextVerticalAlign::Top),
        3 => (TextAlign::Left, TextVerticalAlign::Center),
        4 => (TextAlign::Center, TextVerticalAlign::Center),
        5 => (TextAlign::Right, TextVerticalAlign::Center),
        6 => (TextAlign::Left, TextVerticalAlign::Bottom),
        7 => (TextAlign::Center, TextVerticalAlign::Bottom),
        8 => (TextAlign::Right, TextVerticalAlign::Bottom),
        _ => return None,
    };
    Some((horizontal, vertical))
}

fn exo_alignment(horizontal: TextAlign, vertical: TextVerticalAlign) -> u8 {
    let row = match vertical { TextVerticalAlign::Top => 0, TextVerticalAlign::Center => 3, TextVerticalAlign::Bottom => 6 };
    row + match horizontal { TextAlign::Left => 0, TextAlign::Center => 1, TextAlign::Right => 2 }
}

pub(super) fn write(clip: &Clip, text: &mut String) -> Result<(), String> {
    let Some(style) = &clip.text_style else { return Ok(()) };
    if style.fill_alpha != u8::MAX || style.outline != 0 || style.outline_width != 0 || style.vertical
        || style.whole_word || style.trim_end_space || style.split_by_character || style.underline
        || style.strikethrough || style.has_paint_layers()
        || style.wrap_width != 0 || style.shadow.is_some() || style.display_interval_ms != 0.
        || style.hide_interval_ms != 0. || style.display_direction != crate::document::TypewriterDirection::FromFirst
        || style.hide_direction != crate::document::TypewriterDirection::FromFirst {
        return Err(format!("clip {} has unsupported EXO text style", clip.id));
    }
    writeln!(text, "サイズ={}\nfont={}\ncolor={:06x}\ncolor2=0\nB={}\nI={}\nalign={}\nspacing_x={}\nspacing_y={}\n表示速度=0.0\ntype=0\nautoadjust=0\n移動座標上に表示する=0",
        style.font_size, style.font_family, style.fill & 0x00ff_ffff, u8::from(style.bold), u8::from(style.italic),
        exo_alignment(style.alignment, style.vertical_alignment), style.letter_spacing, style.line_spacing).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{self, ClipKind};

    #[test]
    fn text_style_roundtrips_exo_fields_and_reports_active_unknowns() {
        let mut clip = document::clip(1, "caption", 0, 10, ClipKind::Text);
        let props = BTreeMap::from([
            ("_name".into(), "テキスト".into()), ("text".into(), "0000".into()),
            ("サイズ".into(), "64".into()), ("color".into(), "ff0000".into()),
            ("font".into(), "Sans".into()), ("align".into(), "4".into()),
            ("B".into(), "1".into()), ("I".into(), "0".into()),
            ("未知".into(), "1".into()),
        ]);
        let mut diagnostics = Vec::new();
        read(&mut clip, &props, "0.0", &mut diagnostics).unwrap();
        assert_eq!(diagnostics, ["unsupported EXO text property 未知 in [0.0]"]);
        let mut output = String::new();
        write(&clip, &mut output).unwrap();
        assert!(output.contains("サイズ=64"));
        assert!(output.contains("align=4"));
        assert!(output.contains("color=ff0000"));
    }
}
