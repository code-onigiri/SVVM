use crate::document::{TextDecoration, TextStyle};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct Layout {
    pub spans: Vec<Span>,
    origin: Option<[f32; 2]>,
    absolute: [Option<(usize, f64, f32)>; 2],
}

pub(super) struct Span {
    pub start: usize,
    pub along: f32,
    pub rotation: f32,
    pivot: f32,
    group: usize,
    position: Option<usize>,
    shift: [f32; 2],
    end: f32,
}

impl Span {
    // Rotate the event centre as well as its glyphs, so colour and font changes
    // inside a rotation group do not introduce another pivot.
    pub fn place(&self, vertical: bool, along: f32, across: f32) -> (f32, f32) {
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let d = along - self.pivot;
        let (x, y) =
            if vertical { (across - d * sin, self.pivot + d * cos) } else { (self.pivot + d * cos, across + d * sin) };
        (x + self.shift[0], y + self.shift[1])
    }

    pub fn center(&self, vertical: bool, across: f32) -> (f32, f32) {
        self.place(vertical, (self.along + self.end) / 2., across)
    }
}

impl Layout {
    pub fn line(
        &mut self,
        text: &str,
        mut offset: usize,
        runs: &[TextDecoration],
        style: &TextStyle,
        scale: f32,
        center: f32,
        across: f32,
        align: i32,
    ) {
        self.spans.clear();
        let mut index = runs.partition_point(|r| r.start + r.length <= offset);
        let mut along = 0.;
        let mut previous = None;
        let em = (style.font_size as f32 * scale).round().max(1.);
        for glyph in text.graphemes(true) {
            while runs.get(index).is_some_and(|r| r.start + r.length <= offset) {
                index += 1;
            }
            let run = runs.get(index).filter(|r| r.start <= offset);
            let position = run.filter(|r| r.positioned());
            let rotation = run.filter(|r| r.rotation_z != 0.).map_or((0., 0), |r| (r.rotation_z, r.rotation_group));
            let key =
                (position.map(|r| (r.position_group, r.absolute_x, r.absolute_y, r.offset_x, r.offset_y)), rotation);
            if previous != Some(key) {
                previous = Some(key);
                self.spans.push(Span {
                    start: offset,
                    along,
                    end: along,
                    pivot: 0.,
                    shift: [0.; 2],
                    position: position.map(|_| index),
                    rotation: (rotation.0 % 360.) as f32,
                    group: rotation.1,
                });
            }
            let size = em * run.map_or(1., |r| r.scale as f32);
            let step = run.and_then(|r| r.character_spacing).unwrap_or(style.letter_spacing) as f32 * scale;
            let end = along + super::glyph_width(glyph, size);
            self.spans.last_mut().unwrap().end = end;
            along = end + step;
            offset += glyph.encode_utf16().count();
        }
        let width = self.spans.last().unwrap().end;
        let first = center
            - match align {
                4 => 0.,
                5 => width / 2.,
                _ => width,
            };
        let origin = *self.origin.get_or_insert(if style.vertical { [across, first] } else { [first, across] });
        for span in &mut self.spans {
            span.along += first;
            span.end += first;
            let Some(r) = span.position.map(|index| &runs[index]) else { continue };
            let natural = if style.vertical { [across, span.along] } else { [span.along, across] };
            for (axis, (absolute, value)) in
                [(r.absolute_x, r.offset_x), (r.absolute_y, -r.offset_y)].into_iter().enumerate()
            {
                let cache = &mut self.absolute[axis];
                if absolute && !cache.is_some_and(|(id, v, _)| id == r.position_group && value == v) {
                    *cache = Some((r.position_group, value, origin[axis] - natural[axis]));
                }
                span.shift[axis] = cache.map_or(0., |(_, _, delta)| delta) + value as f32 * scale;
            }
        }
        for group in self.spans.chunk_by_mut(|a, b| a.rotation == b.rotation && a.group == b.group) {
            let pivot = (group[0].along + group.last().unwrap().end) / 2.;
            for span in group {
                span.pivot = pivot;
            }
        }
    }
}

#[test]
fn repeated_absolute_tags_restart_the_pen_but_relative_tags_keep_the_last_origin() {
    let style = TextStyle { font_size: 32, ..Default::default() };
    let caption = crate::caption_tags::parse("甲<p80,20>乙<#ff0000>丙<p+8,+4>丁<p80,20>戊", Some(&style), &[]).unwrap();
    let mut layout = Layout::default();
    layout.line(&caption.text, 0, &caption.decorations, &style, 1., 100., 40., 4);
    let centers: Vec<_> = layout.spans.iter().map(|s| s.center(false, 40.)).collect();
    assert_eq!(centers, [(116., 40.), (212., 60.), (268., 64.), (196., 60.)]);
}
