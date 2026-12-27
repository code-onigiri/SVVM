use crate::document::{TextDecoration, TextStyle};

#[derive(Clone, Debug, Default)]
pub(super) struct State {
    foreground: Option<u32>,
    decoration_color: Option<u32>,
    font_size: Option<f64>,
    font_scale: Option<f64>,
    font: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
    strikethrough: Option<bool>,
    underline: Option<bool>,
    character_spacing: Option<f64>,
    style_type: Option<u8>,
    offset_x: f64,
    offset_y: f64,
    absolute_x: bool,
    absolute_y: bool,
    rotation_z: f64,
    rotation_group: usize,
    position_group: usize,
}

impl State {
    pub(super) fn apply(&mut self, tag: &str, style: &TextStyle) -> bool {
        if tag.len() < 3 || !tag.starts_with('<') || !tag.ends_with('>') {
            return false;
        }
        let mut next = self.clone();
        let body = &tag[1..tag.len() - 1];
        let ok = if body.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("rot")) {
            let content = body[3..].trim();
            let Some(value) = (if content.is_empty() { Some(0.0) } else { arithmetic(content, next.rotation_z) })
            else {
                return false;
            };
            next.rotation_z = value;
            next.rotation_group += 1;
            true
        } else if body.get(..1).is_some_and(|s| s.eq_ignore_ascii_case("p")) {
            let proportional = body.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("pp"));
            let content = body[if proportional { 2 } else { 1 }..].trim();
            let mut parts = content.split(',');
            let (Some(x), Some(y)) = (parts.next(), parts.next()) else { return false };
            let scale = if proportional { next.font_size.unwrap_or(style.font_size as f64) / 100. } else { 1. };
            let x = position(x, next.offset_x, scale);
            let y = position(y, next.offset_y, -scale);
            if x.is_none() && y.is_none() {
                return false;
            }
            let x = x.unwrap_or((next.offset_x, false));
            let y = y.unwrap_or((next.offset_y, false));
            next.offset_x = x.0;
            next.absolute_x = x.1;
            next.offset_y = y.0;
            next.absolute_y = y.1;
            next.position_group += 1;
            true
        } else if let Some(content) = body.strip_prefix('#') {
            let content = content.trim();
            if content.is_empty() {
                next.foreground = None;
                next.decoration_color = None;
                true
            } else {
                let mut parts = content.split(',');
                let mut any = false;
                if let Some(value) = parts.next().and_then(color) {
                    next.foreground = Some(value);
                    any = true;
                }
                if let Some(value) = parts.next().and_then(color) {
                    next.decoration_color = Some(value);
                    any = true;
                }
                any
            }
        } else if body.get(..1).is_some_and(|s| s.eq_ignore_ascii_case("s")) {
            let content = body[1..].trim();
            if content.is_empty() {
                next.clear_font();
                true
            } else {
                let parts: Vec<_> = content.split(',').collect();
                let mut any = false;
                if let Some(part) = parts.first().filter(|s| !s.trim().is_empty()) {
                    if let Some(size) = arithmetic(part, next.font_size.unwrap_or(style.font_size as f64)) {
                        if size > 0.0 {
                            next.font_size = Some(size);
                            next.font_scale = Some(size / style.font_size as f64);
                            any = true;
                        }
                    }
                }
                if let Some(part) = parts.get(1).filter(|s| !s.trim().is_empty()) {
                    let font = part.trim();
                    if !crate::document::valid_font_family(font) {
                        return false;
                    }
                    next.font = Some(font.to_owned());
                    any = true;
                }
                if let Some(part) = parts.get(2).filter(|s| !s.trim().is_empty()) {
                    if !next.set_style(part.trim()) {
                        return false;
                    }
                    any = true;
                }
                any
            }
        } else if body.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("ls")) {
            let content = body[2..].trim();
            if content.is_empty() {
                next.character_spacing = None;
                true
            } else if let Some(value) = arithmetic(content, next.character_spacing.unwrap_or(style.letter_spacing)) {
                next.character_spacing = Some(value);
                true
            } else {
                false
            }
        } else if let Some(content) = body.strip_prefix('@') {
            let content = content.trim();
            if content.is_empty() {
                next.clear_family();
                true
            } else {
                let parts: Vec<_> = content.split(',').collect();
                let mut any = false;
                let first = parts[0].trim();
                if first.starts_with('+') || first.starts_with('-') {
                    if !next.apply_style_delta(first) {
                        return false;
                    }
                    any = true;
                } else if !first.is_empty() {
                    if !crate::document::valid_font_family(first) {
                        return false;
                    }
                    next.font = Some(first.to_owned());
                    any = true;
                }
                if let Some(part) = parts.get(1).filter(|s| !s.trim().is_empty()) {
                    if !next.set_style(part.trim()) {
                        return false;
                    }
                    any = true;
                }
                any
            }
        } else {
            false
        };
        if ok {
            *self = next;
        }
        ok
    }

    pub(super) fn line_break(&mut self, vertical: bool) {
        if vertical {
            self.offset_y = 0.0;
        } else {
            self.offset_x = 0.0;
        }
    }

    pub(super) fn merge(&self, run: &mut TextDecoration) {
        if self.offset_x != 0.0 || self.offset_y != 0.0 || self.absolute_x || self.absolute_y {
            if self.absolute_x || self.offset_x != 0. {
                run.offset_x = self.offset_x;
            }
            if self.absolute_y || self.offset_y != 0. {
                run.offset_y = self.offset_y;
            }
            run.absolute_x |= self.absolute_x;
            run.absolute_y |= self.absolute_y;
            run.position_group = self.position_group;
        }
        if self.rotation_z != 0.0 {
            run.rotation_z = self.rotation_z;
            run.rotation_group = self.rotation_group;
        }
        if let Some(color) = self.foreground {
            run.foreground = Some(color);
        }
        if let Some(color) = self.decoration_color {
            run.decoration_color = Some(color);
        }
        if let Some(scale) = self.font_scale {
            run.scale = scale;
        }
        if let Some(font) = &self.font {
            run.font = Some(font.clone());
        }
        if let Some(value) = self.bold {
            run.bold = value;
        }
        if let Some(value) = self.italic {
            run.italic = value;
        }
        if let Some(value) = self.strikethrough {
            run.strikethrough = value;
        }
        if let Some(value) = self.underline {
            run.underline = value;
        }
        if let Some(spacing) = self.character_spacing {
            run.character_spacing = Some(spacing);
        }
        if self.style_type.is_some() {
            run.style_type = self.style_type;
        }
    }

    fn clear_font(&mut self) {
        self.font_size = None;
        self.font_scale = None;
        self.clear_family();
    }

    fn clear_family(&mut self) {
        self.font = None;
        self.bold = None;
        self.italic = None;
        self.strikethrough = None;
        self.underline = None;
        self.style_type = None;
    }

    fn set_style(&mut self, value: &str) -> bool {
        if value.contains('+') || value.contains('-') {
            return self.apply_style_delta(value);
        }
        let mut style_type = None;
        for c in value.chars() {
            if ('0'..='6').contains(&c) {
                if style_type.is_some() {
                    return false;
                }
                style_type = Some(c as u8 - b'0');
            } else if !c.is_ascii_alphabetic() {
                return false;
            }
        }
        self.bold = Some(value.contains('B') || value.contains('b'));
        self.italic = Some(value.contains('I') || value.contains('i'));
        self.strikethrough = Some(value.contains('S') || value.contains('s'));
        self.underline = Some(value.contains('U') || value.contains('u'));
        self.style_type = style_type;
        true
    }

    fn apply_style_delta(&mut self, value: &str) -> bool {
        let chars: Vec<char> = value.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let on = match chars[i] {
                '+' => true,
                '-' => false,
                _ => return false,
            };
            i += 1;
            if chars.get(i) == Some(&'=') {
                i += 1;
            }
            let start = i;
            while i < chars.len() && chars[i] != '+' && chars[i] != '-' {
                match chars[i].to_ascii_uppercase() {
                    'B' => self.bold = Some(on),
                    'I' => self.italic = Some(on),
                    'S' => self.strikethrough = Some(on),
                    'U' => self.underline = Some(on),
                    '0'..='6' if on => self.style_type = Some(chars[i] as u8 - b'0'),
                    '0'..='6' => self.style_type = None,
                    _ => return false,
                }
                i += 1;
            }
            if start == i {
                return false;
            }
        }
        true
    }
}

fn position(s: &str, current: f64, scale: f64) -> Option<(f64, bool)> {
    let s = s.trim();
    let (mut op, mut value) = operand(s)?;
    if !matches!(op, "*=" | "/=") {
        value *= scale;
    }
    if op == "=" && s.starts_with(['+', '-']) {
        op = "+=";
    }
    Some((apply(op, current, value)?, op == "="))
}

pub(super) fn arithmetic(s: &str, current: f64) -> Option<f64> {
    let (op, value) = operand(s.trim())?;
    apply(op, current, value)
}

fn operand(s: &str) -> Option<(&str, f64)> {
    let (op, number) = ["*=", "/=", "+=", "-=", "="]
        .into_iter()
        .find_map(|prefix| s.strip_prefix(prefix).map(|n| (prefix, n)))
        .unwrap_or(("=", s));
    Some((op, number.trim().parse::<f64>().ok().filter(|n| n.is_finite())?))
}

fn apply(op: &str, current: f64, value: f64) -> Option<f64> {
    let result = match op {
        "*=" => current * value,
        "/=" if value != 0.0 => current / value,
        "/=" => current,
        "+=" => current + value,
        "-=" => current - value,
        _ => value,
    };
    result.is_finite().then_some(result)
}

pub(super) fn color(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    let expanded;
    let hex = match s.len() {
        1 => {
            expanded = format!("{0}{0}{0}{0}{0}{0}", s);
            expanded.as_str()
        }
        2 => {
            expanded = format!("{0}{0}{0}", s);
            expanded.as_str()
        }
        3 => {
            expanded = s.chars().flat_map(|c| [c, c]).collect();
            expanded.as_str()
        }
        4 => {
            expanded = s.chars().flat_map(|c| [c, c]).collect();
            expanded.as_str()
        }
        6 | 8 => s,
        _ => return named_color(s),
    };
    let Some(rgb) = u32::from_str_radix(hex, 16).ok() else {
        return named_color(s);
    };
    Some(if hex.len() == 8 { (rgb as u8 as u32) << 24 | (rgb >> 8) } else { 0xff00_0000 | rgb })
}

fn named_color(s: &str) -> Option<u32> {
    let rgb = match s.to_ascii_lowercase().as_str() {
        "aliceblue" => 0xf0f8ff,
        "antiquewhite" => 0xfaebd7,
        "aqua" | "cyan" => 0x00ffff,
        "aquamarine" => 0x7fffd4,
        "azure" => 0xf0ffff,
        "beige" => 0xf5f5dc,
        "bisque" => 0xffe4c4,
        "black" => 0x000000,
        "blanchedalmond" => 0xffebcd,
        "blue" => 0x0000ff,
        "blueviolet" => 0x8a2be2,
        "brown" => 0xa52a2a,
        "burlywood" => 0xdeb887,
        "cadetblue" => 0x5f9ea0,
        "chartreuse" => 0x7fff00,
        "chocolate" => 0xd2691e,
        "coral" => 0xff7f50,
        "cornflowerblue" => 0x6495ed,
        "cornsilk" => 0xfff8dc,
        "crimson" => 0xdc143c,
        "darkblue" => 0x00008b,
        "darkcyan" => 0x008b8b,
        "darkgoldenrod" => 0xb8860b,
        "darkgray" | "darkgrey" => 0xa9a9a9,
        "darkgreen" => 0x006400,
        "darkkhaki" => 0xbdb76b,
        "darkmagenta" => 0x8b008b,
        "darkolivegreen" => 0x556b2f,
        "darkorange" => 0xff8c00,
        "darkorchid" => 0x9932cc,
        "darkred" => 0x8b0000,
        "darksalmon" => 0xe9967a,
        "darkseagreen" => 0x8fbc8f,
        "darkslateblue" => 0x483d8b,
        "darkslategray" | "darkslategrey" => 0x2f4f4f,
        "darkturquoise" => 0x00ced1,
        "darkviolet" => 0x9400d3,
        "deeppink" => 0xff1493,
        "deepskyblue" => 0x00bfff,
        "dimgray" | "dimgrey" => 0x696969,
        "dodgerblue" => 0x1e90ff,
        "firebrick" => 0xb22222,
        "floralwhite" => 0xfffaf0,
        "forestgreen" => 0x228b22,
        "fuchsia" | "magenta" => 0xff00ff,
        "gainsboro" => 0xdcdcdc,
        "ghostwhite" => 0xf8f8ff,
        "gold" => 0xffd700,
        "goldenrod" => 0xdaa520,
        "gray" | "grey" => 0x808080,
        "green" => 0x008000,
        "greenyellow" => 0xadff2f,
        "honeydew" => 0xf0fff0,
        "hotpink" => 0xff69b4,
        "indianred" => 0xcd5c5c,
        "indigo" => 0x4b0082,
        "ivory" => 0xfffff0,
        "khaki" => 0xf0e68c,
        "lavender" => 0xe6e6fa,
        "lavenderblush" => 0xfff0f5,
        "lawngreen" => 0x7cfc00,
        "lemonchiffon" => 0xfffacd,
        "lightblue" => 0xadd8e6,
        "lightcoral" => 0xf08080,
        "lightcyan" => 0xe0ffff,
        "lightgoldenrodyellow" => 0xfafad2,
        "lightgray" | "lightgrey" => 0xd3d3d3,
        "lightgreen" => 0x90ee90,
        "lightpink" => 0xffb6c1,
        "lightsalmon" => 0xffa07a,
        "lightseagreen" => 0x20b2aa,
        "lightskyblue" => 0x87cefa,
        "lightslategray" | "lightslategrey" => 0x778899,
        "lightsteelblue" => 0xb0c4de,
        "lightyellow" => 0xffffe0,
        "lime" => 0x00ff00,
        "limegreen" => 0x32cd32,
        "linen" => 0xfaf0e6,
        "maroon" => 0x800000,
        "mediumaquamarine" => 0x66cdaa,
        "mediumblue" => 0x0000cd,
        "mediumorchid" => 0xba55d3,
        "mediumpurple" => 0x9370db,
        "mediumseagreen" => 0x3cb371,
        "mediumslateblue" => 0x7b68ee,
        "mediumspringgreen" => 0x00fa9a,
        "mediumturquoise" => 0x48d1cc,
        "mediumvioletred" => 0xc71585,
        "midnightblue" => 0x191970,
        "mintcream" => 0xf5fffa,
        "mistyrose" => 0xffe4e1,
        "moccasin" => 0xffe4b5,
        "navajowhite" => 0xffdead,
        "navy" => 0x000080,
        "oldlace" => 0xfdf5e6,
        "olive" => 0x808000,
        "olivedrab" => 0x6b8e23,
        "orange" => 0xffa500,
        "orangered" => 0xff4500,
        "orchid" => 0xda70d6,
        "palegoldenrod" => 0xeee8aa,
        "palegreen" => 0x98fb98,
        "paleturquoise" => 0xafeeee,
        "palevioletred" => 0xdb7093,
        "papayawhip" => 0xffefd5,
        "peachpuff" => 0xffdab9,
        "peru" => 0xcd853f,
        "pink" => 0xffc0cb,
        "plum" => 0xdda0dd,
        "powderblue" => 0xb0e0e6,
        "purple" => 0x800080,
        "rebeccapurple" => 0x663399,
        "red" => 0xff0000,
        "rosybrown" => 0xbc8f8f,
        "royalblue" => 0x4169e1,
        "saddlebrown" => 0x8b4513,
        "salmon" => 0xfa8072,
        "sandybrown" => 0xf4a460,
        "seagreen" => 0x2e8b57,
        "seashell" => 0xfff5ee,
        "sienna" => 0xa0522d,
        "silver" => 0xc0c0c0,
        "skyblue" => 0x87ceeb,
        "slateblue" => 0x6a5acd,
        "slategray" | "slategrey" => 0x708090,
        "snow" => 0xfffafa,
        "springgreen" => 0x00ff7f,
        "steelblue" => 0x4682b4,
        "tan" => 0xd2b48c,
        "teal" => 0x008080,
        "thistle" => 0xd8bfd8,
        "tomato" => 0xff6347,
        "transparent" => return Some(0),
        "turquoise" => 0x40e0d0,
        "violet" => 0xee82ee,
        "wheat" => 0xf5deb3,
        "white" => 0xffffff,
        "whitesmoke" => 0xf5f5f5,
        "yellow" => 0xffff00,
        "yellowgreen" => 0x9acd32,
        _ => return None,
    };
    Some(0xff00_0000 | rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_color_and_arithmetic() {
        assert_eq!(color("#123"), Some(0xff11_2233));
        assert_eq!(color("#12345678"), Some(0x7812_3456));
        assert_eq!(color("rebeccapurple"), Some(0xff66_3399));
        assert_eq!(color("DarkRed"), Some(0xff8b_0000));
        assert_eq!(color("lightblue"), Some(0xffad_d8e6));
        assert_eq!(color("AliceBlue"), Some(0xfff0_f8ff));
        assert_eq!(color("darkslategrey"), Some(0xff2f_4f4f));
        assert_eq!(color("unknown"), None);
        assert_eq!(arithmetic("+=2", 3.0), Some(5.0));
        assert_eq!(arithmetic("/=0", 3.0), Some(3.0));
        assert_eq!(arithmetic("NaN", 3.0), None);
    }

    #[test]
    fn applies_styles_atomically_and_preserves_run_offsets() {
        let style = TextStyle { font_size: 40, letter_spacing: 1.0, ..Default::default() };
        let mut state = State::default();
        assert!(state.apply("<#red,#8000ff00>", &style));
        assert!(state.apply("<s+=8,Serif,BISU>", &style));
        assert!(state.apply("<ls*=2>", &style));
        assert!(!state.apply("<@Bad Font,B?", &style));
        let mut run = TextDecoration { start: 7, length: 2, ..Default::default() };
        state.merge(&mut run);
        assert_eq!((run.start, run.length), (7, 2));
        assert_eq!(run.foreground, Some(0xffff_0000));
        assert_eq!(run.decoration_color, Some(0x0080_00ff));
        assert_eq!(run.scale, 1.2);
        assert_eq!(run.font.as_deref(), Some("Serif"));
        assert!(run.bold && run.italic && run.strikethrough && run.underline);
        assert_eq!(run.character_spacing, Some(2.0));
        assert!(state.apply("<@,>", &style) == false);
        assert!(state.apply("<#>", &style));
        let mut reset = TextDecoration::default();
        state.merge(&mut reset);
        assert_eq!(reset.foreground, None);
    }

    #[test]
    fn exposes_style_type_instead_of_dropping_it() {
        let mut state = State::default();
        assert!(state.apply("<@Serif,3>", &TextStyle::default()));
        let mut run = TextDecoration::default();
        state.merge(&mut run);
        assert_eq!(run.style_type, Some(3));
    }
}
