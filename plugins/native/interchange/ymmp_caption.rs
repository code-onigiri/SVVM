use crate::document::{Clip, TextAlign, TextBorderJoin, TextShadow, TextStyle, TextVerticalAlign};
use serde_json::Value;

pub(crate) fn custom(item: &Value) -> bool {
    let value = &item["JimakuVisibility"];
    value == 3 || value == "Custom"
        || ((value == 2 || value == "Hidden") && item["SVVMCaptionLayer"].is_u64())
}

/// Resolve the initial style before applying the item's or character's marker grid.
pub(crate) fn apply(
    item: &Value,
    character: Option<&Value>,
    caption: &mut Clip,
) -> Result<(), String> {
    caption.decorations = crate::ymmp::parse_decorations(item, &caption.name, "voice caption")?;
    let visibility = enum_name(item.get("JimakuVisibility"));
    let visibility_index = enum_index(item.get("JimakuVisibility"));
    if visibility.is_some_and(|value| !matches!(value, "UseCharacterSetting" | "Visible" | "Hidden" | "Custom"))
        || visibility_index.is_some_and(|index| index > 3)
    {
        return Err("unsupported JimakuVisibility".into());
    }
    let custom = custom(item);
    let inherited = if custom { None } else { character };
    let use_character = visibility == Some("UseCharacterSetting") || visibility_index == Some(0)
        || (visibility.is_none() && visibility_index.is_none());
    caption.hidden |= visibility == Some("Hidden") || visibility_index == Some(2)
        || (use_character && inherited.is_some_and(|value| value["IsJimakuVisible"] == false));

    let mut style = caption.text_style.clone().unwrap_or_else(|| TextStyle {
        font_family: "メイリオ".into(),
        font_size: 34,
        alignment: TextAlign::Left,
        vertical_alignment: TextVerticalAlign::Top,
        ..TextStyle::default()
    });
    let source = inherited.unwrap_or(item);
    let (display_interval_ms, hide_interval_ms, display_direction, hide_direction) =
        crate::ymmp::parse_typewriter(source, "voice caption")?;
    style.display_interval_ms = display_interval_ms;
    style.hide_interval_ms = hide_interval_ms;
    style.display_direction = display_direction;
    style.hide_direction = hide_direction;
    style.letter_spacing = crate::ymmp::animation_base(source,
        if source.get("LetterSpacing2").is_some_and(|value| !value.is_null()) { "LetterSpacing2" } else { "LetterSpacing" },
        0.0, "voice caption")?;
    if !(-100_000.0..=100_000.0).contains(&style.letter_spacing) {
        return Err("voice caption letter spacing is out of range".into());
    }
    if let Some(value) = source.get("Font").filter(|value| !value.is_null()) {
        let font = value.as_str().filter(|font| crate::document::valid_font_family(font))
            .ok_or("invalid caption Font")?;
        style.font_family = font.to_owned();
    }
    if source.get("FontSize").is_some_and(|v| !v.is_null()) {
        let size = crate::ymmp::animation_base(source, "FontSize", 34., "voice caption")?;
        if !(1.0..=f64::from(TextStyle::MAX_FONT_SIZE)).contains(&size) || size.fract() != 0. { return Err("invalid caption FontSize".into()); }
        style.font_size = size as u16;
    }
    if let Some(value) = source.get("FontColor").filter(|value| !value.is_null()) {
        let color = crate::ymmp::parse_argb(value).ok_or("invalid caption FontColor")?;
        style.fill = color & 0x00ff_ffff;
        style.fill_alpha = (color >> 24) as u8;
    }
    if let Some(color) = source.get("StyleColor") {
        let color = crate::ymmp::parse_argb(color)
            .ok_or("invalid caption StyleColor")?;
        if color >> 24 != 255 {
            return Err("caption StyleColor must be opaque".into());
        }
        style.outline = color & 0x00ff_ffff;
    }
    let height_key = if source.get("LineHeight2").is_some_and(|v| !v.is_null()) {
        "LineHeight2"
    } else {
        "LineHeight"
    };
    if source.get(height_key).is_some_and(|v| !v.is_null()) {
        let height = crate::ymmp::animation_base(source, height_key, 100., "voice caption")?;
        let spacing = (height - 100.0) * f64::from(style.font_size) / 100.0;
        if !(0.0..=f64::from(u16::MAX)).contains(&spacing.round())
            || (spacing - spacing.round()).abs() > 1e-9
        {
            return Err(format!("caption {height_key} must correspond to 0–65535 whole pixels of extra line spacing"));
        }
        style.line_spacing = spacing.round() as u16;
    }
    if let Some(value) = source.get("Bold").and_then(Value::as_bool) { style.bold = value; }
    if let Some(value) = source.get("Italic").and_then(Value::as_bool) { style.italic = value; }
    if let Some(value) = source.get("Underline").and_then(Value::as_bool) { style.underline = value; }
    if let Some(value) = source.get("Strikethrough").and_then(Value::as_bool) { style.strikethrough = value; }
    style.trim_end_space = crate::ymmp::optional_bool(source, "IsTrimEndSpace", "voice caption")?;
    style.split_by_character = crate::ymmp::optional_bool(source, "IsDevidedPerCharacter", "voice caption")?;
    let (alignment, vertical_alignment, vertical, wrap_width, whole_word) =
        crate::ymmp::parse_text_layout(source, "voice caption")?;
    style.alignment = alignment;
    style.vertical_alignment = vertical_alignment;
    style.vertical = vertical;
    style.wrap_width = wrap_width;
    style.whole_word = whole_word;
    let raw_style = source.get("Style");
    let style_name = enum_name(raw_style).or_else(|| enum_index(raw_style).and_then(style_name));
    if raw_style.is_some_and(|value| !value.is_null()) && style_name.is_none() {
        return Err("invalid caption Style".into());
    }
    match style_name {
        Some("Normal") => { style.outline_width = 0; style.border_join = TextBorderJoin::Round; style.shadow = None; }
        Some("Shadow") => { style.outline_width = 0; style.border_join = TextBorderJoin::Round; style.shadow = Some(TextShadow::Normal); }
        Some("ShadowLight") => { style.outline_width = 0; style.border_join = TextBorderJoin::Round; style.shadow = Some(TextShadow::Light); }
        Some("Border") => { style.shadow = None; style.border_join = TextBorderJoin::Round; style.outline_width = crate::caption_layout::border_widths(style.font_size)[0]; }
        Some("BorderLight") => { style.shadow = None; style.border_join = TextBorderJoin::Round; style.outline_width = crate::caption_layout::border_widths(style.font_size)[1]; }
        Some("SharpBorder") => { style.shadow = None; style.border_join = TextBorderJoin::MiterOrBevel; style.outline_width = crate::caption_layout::border_widths(style.font_size)[0]; }
        Some("SharpBorderLight") => { style.shadow = None; style.border_join = TextBorderJoin::MiterOrBevel; style.outline_width = crate::caption_layout::border_widths(style.font_size)[1]; }
        Some(other) => return Err(format!("unsupported caption Style {other}")),
        None => {}
    }
    let (x_key, y_key) = if custom { ("JimakuX", "JimakuY") } else { ("X", "Y") };
    let x = source.get(x_key).or_else(|| custom.then(|| source.get("X")).flatten());
    let y = source.get(y_key).or_else(|| custom.then(|| source.get("Y")).flatten());
    let z = source.get(if custom { "JimakuZ" } else { "Z" })
        .or_else(|| custom.then(|| source.get("Z")).flatten());
    if let Some(x) = static_number(x).filter(|value| value.is_finite() && (-100_000.0..=100_000.0).contains(value)) {
        caption.position_x = x as f32;
    }
    if let Some(y) = static_number(y).filter(|value| value.is_finite() && (-100_000.0..=100_000.0).contains(value)) {
        caption.position_y = y as f32;
    }
    if let Some(z) = static_number(z).filter(|value| value.is_finite() && (-100_000.0..=100_000.0).contains(value)) {
        caption.depth.z = z as f32;
    }
    caption.text_style = Some(style);
    Ok(())
}

fn enum_name(value: Option<&Value>) -> Option<&str> {
    value?.as_str()
}

fn enum_index(value: Option<&Value>) -> Option<usize> {
    value?.as_u64().and_then(|index| usize::try_from(index).ok())
}

fn style_name(index: usize) -> Option<&'static str> {
    ["Normal", "Shadow", "ShadowLight", "Border", "BorderLight", "SharpBorder", "SharpBorderLight"].get(index).copied()
}

fn static_number(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    let value = if let Some(values) = value.get("Values").and_then(Value::as_array) {
        if values.len() != 1 { return None; }
        values[0].get("Value")?
    } else { value };
    value.as_f64()
}



#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, ClipKind};
    use serde_json::json;

    fn make_caption() -> Clip { clip(1, "caption", 0, 1, ClipKind::Text) }


    #[test]
    fn maps_voice_ranges_against_the_caption_not_the_audio_label() {
        let mut caption = make_caption();
        let item = json!({"Decorations":[{"Start":1,"Length":3,"IsBold":true,
            "OffsetX":-12.5,"OffsetY":23.0,"IsAbsoluteX":true,"RotationZ":45.0,
            "RotationGroupId":7,"PositionGroupId":9}]});
        apply(&item, Some(&json!({"LetterSpacing2":-0.25})), &mut caption).unwrap();
        assert!(caption.decorations[0].bold);
        assert_eq!((caption.decorations[0].offset_x, caption.decorations[0].offset_y), (-12.5, 23.0));
        assert!(caption.decorations[0].absolute_x);
        assert_eq!((caption.decorations[0].rotation_z, caption.decorations[0].rotation_group,
            caption.decorations[0].position_group), (45.0, 7, 9));
        assert_eq!(caption.text_style.unwrap().letter_spacing, -0.25);
    }

    #[test]
    fn maps_custom_voice_style_and_placement() {
        let item = json!({"JimakuVisibility":"Custom","Font":"Noto Sans","FontSize":{"Values":[{"Value":42}]},
            "FontColor":"#80123456","Bold":true,"BasePoint":"VBottomLeft","WordWrap":"WholeWord",
            "MaxWidth":{"Values":[{"Value":321}]},"Style":"Border",
            "JimakuX":{"Values":[{"Value":-25}]},"JimakuY":{"Values":[{"Value":120}]},
            "JimakuZ":{"Values":[{"Value":-42}]}});
        let mut caption = make_caption();
        apply(&item, None, &mut caption).unwrap();
        assert_eq!((caption.position_x, caption.position_y, caption.depth.z), (-25.0, 120.0, -42.0));
        let style = caption.text_style.unwrap();
        assert_eq!((style.font_family.as_str(), style.font_size, style.fill, style.fill_alpha, style.bold),
            ("Noto Sans", 42, 0x123456, 0x80, true));
        assert_eq!((style.alignment, style.vertical_alignment, style.vertical), (TextAlign::Left, TextVerticalAlign::Bottom, true));
        assert_eq!((style.wrap_width, style.whole_word), (321, true));
        assert_eq!(style.outline_width, crate::caption_layout::border_widths(42)[0]);
    }

    #[test]
    fn inherits_character_style_and_respects_hidden_visibility() {
        let item = json!({"JimakuVisibility":"UseCharacterSetting"});
        let character = json!({"IsJimakuVisible":true,"Font":"Meiryo","FontSize":50,"Bold":true,"IsTrimEndSpace":true});
        let mut caption = make_caption();
        apply(&item, Some(&character), &mut caption).unwrap();
        let style = caption.text_style.unwrap();
        assert_eq!((style.font_family.as_str(), style.font_size, style.bold), ("Meiryo", 50, true));
        assert!(style.trim_end_space);

        let mut hidden = make_caption();
        apply(&item, Some(&json!({"IsJimakuVisible":false})), &mut hidden).unwrap();
        assert!(hidden.hidden);
        let mut visible = make_caption();
        apply(&json!({"JimakuVisibility":1}), Some(&json!({"IsJimakuVisible":false})), &mut visible).unwrap();
        assert!(!visible.hidden);
    }

    #[test]
    fn maps_custom_and_inherited_typewriter_settings() {
        let item = json!({"JimakuVisibility":"Custom","DisplayInterval":15.5,
            "HideInterval":{"Values":[{"Frame":0,"Value":25}]},
            "DisplayDirection":1,"HideDirection":"Random"});
        let mut custom = make_caption();
        apply(&item, None, &mut custom).unwrap();
        let style = custom.text_style.unwrap();
        assert_eq!((style.display_interval_ms, style.hide_interval_ms), (15.5, 25.0));
        assert_eq!(style.display_direction, crate::document::TypewriterDirection::FromLast);
        assert_eq!(style.hide_direction, crate::document::TypewriterDirection::Random);

        let mut inherited = make_caption();
        apply(&json!({"JimakuVisibility":"UseCharacterSetting"}),
            Some(&json!({"DisplayInterval":40,"DisplayDirection":"FromLast"})), &mut inherited).unwrap();
        let style = inherited.text_style.unwrap();
        assert_eq!(style.display_interval_ms, 40.0);
        assert_eq!(style.display_direction, crate::document::TypewriterDirection::FromLast);
    }

    #[test]
    fn maps_caption_spacing_and_style_color() {
        let item = json!({"JimakuVisibility":"Custom","FontSize":40,"LineHeight2":125,
            "StyleColor":"#FF123456","Style":"BorderLight"});
        let mut caption = make_caption();
        apply(&item, None, &mut caption).unwrap();
        let style = caption.text_style.unwrap();
        assert_eq!((style.line_spacing, style.outline, style.outline_width), (10, 0x123456,
            crate::caption_layout::border_widths(40)[1]));
    }

    #[test]
    fn preserves_sharp_caption_border_variants() {
        let mut normal = make_caption();
        apply(&json!({"JimakuVisibility":"Custom","FontSize":42,"Style":"SharpBorder"}), None, &mut normal).unwrap();
        let normal = normal.text_style.unwrap();
        assert_eq!(normal.border_join, TextBorderJoin::MiterOrBevel);
        assert_eq!(normal.outline_width, crate::caption_layout::border_widths(42)[0]);

        let mut light = make_caption();
        apply(&json!({"JimakuVisibility":"Custom","FontSize":42,"Style":"SharpBorderLight"}), None, &mut light).unwrap();
        let light = light.text_style.unwrap();
        assert_eq!(light.border_join, TextBorderJoin::MiterOrBevel);
        assert_eq!(light.outline_width, crate::caption_layout::border_widths(42)[1]);
        assert_ne!(normal.outline_width, light.outline_width);
    }

    #[test]
    fn rejects_caption_formats_that_cannot_be_preserved() {
        for item in [
            json!({"JimakuVisibility":"Custom","LineHeight2":{"Values":[{"Value":100},{"Value":125}]}}),
            json!({"JimakuVisibility":"Custom","FontSize":0}),
            json!({"JimakuVisibility":"Custom","FontColor":"bad"}),
            json!({"JimakuVisibility":"Custom","StyleColor":"#80123456"}),
            json!({"JimakuVisibility":"Custom","Decorations":[{"Text":"x"}]}),
        ] {
            assert!(apply(&item, None, &mut make_caption()).is_err());
        }
    }

    #[test]
    fn missing_style_values_keep_voice_defaults() {
        let item = json!({"JimakuVisibility":"Custom"});
        let mut caption = make_caption();
        caption.position_x = 7.0;
        apply(&item, None, &mut caption).unwrap();
        assert_eq!(caption.position_x, 7.0);
        let style = caption.text_style.unwrap();
        assert_eq!(style.font_size, 34);
        assert_eq!(style.fill, 0x00ff_ffff);
        assert_eq!((style.alignment, style.vertical_alignment), (TextAlign::Left, TextVerticalAlign::Top));
    }
}
