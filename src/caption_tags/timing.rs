use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(crate) struct Timing {
    tags: Vec<Tag>,
}

#[derive(Clone, Copy)]
enum TagKind {
    Speed { op: Arithmetic, value: f64 },
    Wait(f64),
    Clear(f64),
}

#[derive(Clone, Copy)]
struct Tag {
    offset: usize,
    kind: TagKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arithmetic {
    Set,
    Add,
    Subtract,
    Multiply,
    Divide,
}

pub(crate) struct Section {
    pub bytes: Range<usize>,
    pub slots_ms: Vec<f64>,
    pub end_ms: Option<f64>,
}

impl Timing {
    pub(super) fn apply(&mut self, tag: &str, offset: usize) -> bool {
        let Some(body) = tag.strip_prefix('<').and_then(|s| s.strip_suffix('>')) else {
            return false;
        };
        let Some((kind, content)) = body.split_at_checked(1) else {
            return false;
        };
        let parsed = match kind.as_bytes()[0].to_ascii_lowercase() {
            b'r' if !body[1..].get(..2).is_some_and(|s| s.eq_ignore_ascii_case("ot")) => {
                let content = content.trim();
                let (op, value) = if content.is_empty() {
                    (Arithmetic::Set, -1.0)
                } else if let Some((op, value)) = arithmetic(content) {
                    if op == Arithmetic::Set && !(value >= 0.0) {
                        return false;
                    }
                    (op, value)
                } else {
                    return false;
                };
                TagKind::Speed { op, value }
            }
            b'w' => {
                let content = content.trim();
                let seconds = if let Some(multiplier) = content.strip_prefix('*') {
                    let Ok(multiplier) = multiplier.parse::<f64>() else {
                        return false;
                    };
                    if !multiplier.is_finite() || !(multiplier >= 0.0) {
                        return false;
                    }
                    let last = self
                        .tags
                        .iter()
                        .rev()
                        .find(|t| matches!(t.kind, TagKind::Wait(_) | TagKind::Clear(_)))
                        .map_or(0, |t| t.offset);
                    (offset as f64 - last as f64) * multiplier
                } else {
                    let Ok(seconds) = content.parse::<f64>() else {
                        return false;
                    };
                    seconds
                };
                if !seconds.is_finite() || !(seconds >= 0.0) {
                    return false;
                }
                TagKind::Wait(seconds)
            }
            b'c' => {
                let content = content.trim();
                let seconds = if content.is_empty() {
                    0.0
                } else {
                    let Ok(seconds) = content.parse::<f64>() else {
                        return false;
                    };
                    seconds
                };
                if !seconds.is_finite() || !(seconds >= 0.0) {
                    return false;
                }
                TagKind::Clear(seconds)
            }
            _ => return false,
        };
        self.tags.push(Tag { offset, kind: parsed });
        true
    }

    pub(crate) fn sections(&self, text: &str, interval_ms: f64) -> Vec<Section> {
        if self.tags.is_empty() {
            return Vec::new();
        }

        let mut slots = Vec::new();
        let mut utf16 = 0;
        for (byte, grapheme) in text.grapheme_indices(true) {
            let byte_end = byte + grapheme.len();
            if grapheme == "\r\n" {
                slots.push(Slot { bytes: byte..byte + 1, start: utf16, end: utf16 + 1 });
                utf16 += 1;
                slots.push(Slot { bytes: byte + 1..byte_end, start: utf16, end: utf16 + 1 });
                utf16 += 1;
            } else {
                let end = utf16 + utf16_len(grapheme);
                slots.push(Slot { bytes: byte..byte_end, start: utf16, end });
                utf16 = end;
            }
        }

        let mut sections = Vec::new();
        let mut section_slots = Vec::new();
        let mut section_byte_start = 0;
        let mut tag_index = 0;
        let mut current_interval = interval_ms;
        let mut current_time = 0.0;

        for slot in &slots {
            while tag_index < self.tags.len() && self.tags[tag_index].offset < slot.end {
                let tag = self.tags[tag_index];
                match tag.kind {
                    TagKind::Speed { op, value } => {
                        if op == Arithmetic::Set {
                            current_interval = if value < 0.0 {
                                interval_ms
                            } else if value == 0.0 {
                                0.0
                            } else {
                                1000.0 / value
                            };
                        } else {
                            let cps = if current_interval > 0.0 { 1000.0 / current_interval } else { 0.0 };
                            let next = match op {
                                Arithmetic::Add => cps + value,
                                Arithmetic::Subtract => cps - value,
                                Arithmetic::Multiply => cps * value,
                                Arithmetic::Divide if value != 0.0 => cps / value,
                                Arithmetic::Divide => cps,
                                Arithmetic::Set => unreachable!(),
                            };
                            current_interval = if next > 0.0 { 1000.0 / next } else { 0.0 };
                        }
                    }
                    TagKind::Wait(seconds) => current_time += seconds * 1000.0,
                    TagKind::Clear(seconds) => {
                        current_time += seconds * 1000.0;
                        let boundary_byte = byte_at_utf16(text, slot, tag.offset);
                        if !section_slots.is_empty() {
                            sections.push(Section {
                                bytes: section_byte_start..boundary_byte,
                                slots_ms: std::mem::take(&mut section_slots),
                                end_ms: Some(current_time),
                            });
                        }
                        section_byte_start = boundary_byte;
                    }
                }
                tag_index += 1;
            }
            section_slots.push(current_time);
            current_time += current_interval;
        }
        if !section_slots.is_empty() {
            sections.push(Section { bytes: section_byte_start..text.len(), slots_ms: section_slots, end_ms: None });
        }
        sections
    }
}

struct Slot {
    bytes: Range<usize>,
    start: usize,
    end: usize,
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn byte_at_utf16(text: &str, slot: &Slot, offset: usize) -> usize {
    if offset <= slot.start {
        return slot.bytes.start;
    }
    let mut units = slot.start;
    for (byte, ch) in text[slot.bytes.clone()].char_indices() {
        units += ch.len_utf16();
        if units >= offset {
            return slot.bytes.start + if units == offset { byte + ch.len_utf8() } else { byte };
        }
    }
    slot.bytes.end
}

fn arithmetic(text: &str) -> Option<(Arithmetic, f64)> {
    let (op, number) = if let Some(n) = text.strip_prefix("*=") {
        (Arithmetic::Multiply, n)
    } else if let Some(n) = text.strip_prefix("/=") {
        (Arithmetic::Divide, n)
    } else if let Some(n) = text.strip_prefix("+=") {
        (Arithmetic::Add, n)
    } else if let Some(n) = text.strip_prefix("-=") {
        (Arithmetic::Subtract, n)
    } else if let Some(n) = text.strip_prefix('=') {
        (Arithmetic::Set, n)
    } else {
        (Arithmetic::Set, text)
    };
    number.parse::<f64>().ok().filter(|value| value.is_finite()).map(|value| (op, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_speed_wait_and_clear_timing() {
        let mut timing = Timing::default();
        assert!(timing.apply("<r2>", 0));
        assert!(timing.apply("<w0.25>", 1));
        assert!(timing.apply("<c0.5>", 2));
        let sections = timing.sections("abc", 100.0);
        assert_eq!(sections.len(), 2);
        // The wait precedes 'b'; the clear adds another 500 ms after its slot.
        assert_eq!(sections[0].slots_ms, [0.0, 750.0]);
        assert_eq!(sections[0].end_ms, Some(1750.0));
        assert_eq!(sections[1].slots_ms, [1750.0]);
        assert_eq!(sections[1].end_ms, None);
    }

    #[test]
    fn slots_are_graphemes_but_crlf_is_two() {
        let mut timing = Timing::default();
        assert!(timing.apply("<r2>", 0));
        let sections = timing.sections("e\u{301}\r\nx", 100.0);
        assert_eq!(sections[0].slots_ms, [0.0, 500.0, 1000.0, 1500.0]);
    }

    #[test]
    fn invalid_tag_does_not_change_state() {
        let mut timing = Timing::default();
        assert!(!timing.apply("<r-2>", 0));
        assert!(timing.apply("<r2>", 0));
        assert_eq!(timing.sections("ab", 100.0)[0].slots_ms, [0.0, 500.0]);
    }
}
