use super::*;

/// Like YMM4's TextDecoration, offsets count UTF-16 code units, not bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TextDecoration {
    pub start: usize,
    pub length: usize,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub scale: f64,
    pub font: Option<String>,
    pub foreground: Option<u32>,
    pub decoration_color: Option<u32>,
    pub character_spacing: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_type: Option<u8>,
    #[serde(skip_serializing_if = "zero")]
    pub offset_x: f64,
    #[serde(skip_serializing_if = "zero")]
    pub offset_y: f64,
    #[serde(skip_serializing_if = "is_false")]
    pub absolute_x: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub absolute_y: bool,
    #[serde(skip_serializing_if = "zero")]
    pub rotation_z: f64,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub rotation_group: usize,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub position_group: usize,
}

fn zero(value: &f64) -> bool {
    *value == 0.
}

impl TextDecoration {
    pub(crate) fn positioned(&self) -> bool {
        self.offset_x != 0. || self.offset_y != 0. || self.absolute_x || self.absolute_y
    }

    pub(crate) fn is_plain(&self) -> bool {
        !self.bold
            && !self.italic
            && !self.underline
            && !self.strikethrough
            && self.scale == 1.
            && self.font.is_none()
            && self.foreground.is_none()
            && self.decoration_color.is_none()
            && self.character_spacing.is_none()
            && self.style_type.is_none()
            && !self.positioned()
            && self.rotation_z == 0.
            && self.rotation_group == 0
            && self.position_group == 0
    }
}

impl Default for TextDecoration {
    fn default() -> Self {
        Self {
            start: 0,
            length: 0,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            scale: 1.,
            font: None,
            foreground: None,
            decoration_color: None,
            character_spacing: None,
            style_type: None,
            offset_x: 0.,
            offset_y: 0.,
            absolute_x: false,
            absolute_y: false,
            rotation_z: 0.,
            rotation_group: 0,
            position_group: 0,
        }
    }
}

pub(crate) fn valid_decorations(text: &str, ranges: &[TextDecoration]) -> bool {
    let mut chars = text.chars();
    let mut offset = 0;
    for r in ranges {
        if r.length == 0
            || r.start < offset
            || !(r.scale > 0. && r.scale <= 1000.)
            || r.style_type.is_some_and(|id| id > 6)
            || ![r.offset_x, r.offset_y, r.rotation_z].into_iter().all(f64::is_finite)
            || r.rotation_group.max(r.position_group) > i32::MAX as usize
            || r.font.as_ref().is_some_and(|font| !valid_font_family(font))
            || r.character_spacing.is_some_and(|n| !(-100_000.0..=100_000.0).contains(&n))
        {
            return false;
        }
        let Some(end) = r.start.checked_add(r.length) else { return false };
        for boundary in [r.start, end] {
            while offset < boundary {
                let Some(ch) = chars.next() else { return false };
                offset += ch.len_utf16();
            }
            if offset != boundary {
                return false;
            }
        }
    }
    true
}

pub(crate) fn remap_decorations(old: &str, new: &str, ranges: &[TextDecoration]) -> Vec<TextDecoration> {
    if ranges.is_empty() {
        return Vec::new();
    }
    if old == new {
        return ranges.to_vec();
    }
    // The multiline editor joins lines with LF. Normalize CRLF offsets before
    // locating the edit so a newline conversion cannot erase intervening runs.
    if old.contains("\r\n") && !new.contains("\r\n") {
        let mut chars = old.encode_utf16().peekable();
        let (mut offset, mut removed) = (0, 0);
        let mut map = |target| {
            while offset < target {
                if chars.next() == Some(13) && chars.peek() == Some(&10) {
                    removed += 1;
                }
                offset += 1;
            }
            target - removed
        };
        let mapped: Vec<_> = ranges
            .iter()
            .filter_map(|r| {
                let start = map(r.start);
                let length = map(r.start + r.length) - start;
                (length != 0).then(|| TextDecoration { start, length, ..r.clone() })
            })
            .collect();
        return remap_decorations(&old.replace("\r\n", "\n"), new, &mapped);
    }
    if new.contains("\r\n") && !old.contains("\r\n") {
        let mut mapped = remap_decorations(old, &new.replace("\r\n", "\n"), ranges);
        let mut chars = new.encode_utf16().peekable();
        let (mut offset, mut added) = (0, 0);
        let mut map = |target| {
            while offset < target {
                if chars.next() == Some(13) && chars.peek() == Some(&10) {
                    chars.next();
                    added += 1;
                }
                offset += 1;
            }
            target + added
        };
        for r in &mut mapped {
            let start = map(r.start);
            r.length = map(r.start + r.length) - start;
            r.start = start;
        }
        return mapped;
    }
    let prefix: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let left = old[..prefix].encode_utf16().count();
    let right = left + old[prefix..old.len() - suffix].encode_utf16().count();
    let after = left + new[prefix..new.len() - suffix].encode_utf16().count();
    ranges
        .iter()
        .filter_map(|r| {
            let end = r.start + r.length;
            let start = if r.start >= right {
                after + (r.start - right)
            } else if r.start <= left {
                r.start
            } else {
                after
            };
            let end = if end <= left {
                end
            } else if end >= right {
                after + (end - right)
            } else {
                left
            };
            (end > start).then(|| TextDecoration { start, length: end - start, ..r.clone() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_runs_around_crlf_and_surrogate_pairs() {
        let text = "A\r\n𠮷田\r\nB";
        let r = TextDecoration { start: 3, length: 3, bold: true, ..Default::default() };
        assert!(valid_decorations(text, std::slice::from_ref(&r)));
        assert!(!valid_decorations(text, &[TextDecoration { length: 1, ..r.clone() }]));
        let moved = remap_decorations(text, "新A\n𠮷田\nB", std::slice::from_ref(&r));
        assert_eq!(remap_decorations("新A\n𠮷田\nB", text, &moved), [r.clone()]);
        assert_eq!(moved, [r]);
        assert!(remap_decorations("新A\n𠮷田\nB", "新A\n\nB", &moved).is_empty());
    }
}
