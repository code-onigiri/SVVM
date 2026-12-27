use dynamic_aero2_for_gpui::{Palette, controls};
use gpui::{App, Context, Focusable, IntoElement, Window, div, prelude::*, px, rgba};
use unicode_segmentation::UnicodeSegmentation;

use crate::{CaptionEdit, Gallery, document::TextDecoration};

#[derive(Clone, Debug)]
pub(crate) struct Draft {
    text: String,
    ranges: Vec<TextDecoration>,
    gradient_start: u32,
}

impl Draft {
    pub(crate) fn new(text: &str, ranges: &[TextDecoration]) -> Self {
        Self { text: text.to_owned(), ranges: ranges.to_vec(), gradient_start: 0xffff_ffff }
    }

    pub(crate) fn finish(&self, text: &str) -> Vec<TextDecoration> {
        if self.text == text {
            self.ranges.clone()
        } else {
            crate::document::remap_decorations(&self.text, text, &self.ranges)
        }
    }

    fn remap(&mut self, text: &str) {
        if self.text != text {
            self.ranges = crate::document::remap_decorations(&self.text, text, &self.ranges);
            self.text = text.to_owned();
        }
    }

    fn apply(&mut self, text: &str, start: usize, end: usize, update: impl Fn(&mut TextDecoration)) {
        self.remap(text);
        if start >= end {
            return;
        }
        self.rebuild(vec![start, end], start, end, |_, range| update(range));
    }

    fn gradient(&mut self, text: &str, start: usize, end: usize, to: u32) {
        self.remap(text);
        if start >= end {
            return;
        }
        let mut cuts = vec![start, end];
        let mut glyphs = Vec::new();
        let mut offset = 0;
        for grapheme in text.graphemes(true) {
            let next = offset + grapheme.encode_utf16().count();
            if next > start && !matches!(grapheme, "\n" | "\r\n" | "\r") {
                let span = offset.max(start)..next.min(end);
                cuts.extend([span.start, span.end]);
                glyphs.push(span);
            }
            offset = next;
            if offset >= end { break; }
        }
        let from = self.gradient_start;
        let mut i = 0;
        self.rebuild(cuts, start, end, |position, range| {
            while i < glyphs.len() && glyphs[i].end <= position { i += 1; }
            if i < glyphs.len() && glyphs[i].contains(&position) {
                range.foreground = Some(interpolate(from, to, i, glyphs.len()));
            }
        });
    }

    fn rebuild(&mut self, mut cuts: Vec<usize>, start: usize, end: usize, mut update: impl FnMut(usize, &mut TextDecoration)) {
        for range in &self.ranges {
            cuts.extend([range.start, range.start + range.length]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let old = std::mem::take(&mut self.ranges);
        let mut runs = old.iter().peekable();
        for pair in cuts.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if from == to { continue; }
            while runs.peek().is_some_and(|r| r.start + r.length <= from) { runs.next(); }
            let mut range = runs.peek().filter(|r| r.start <= from).copied().cloned().unwrap_or_default();
            range.start = from;
            range.length = to - from;
            if from >= start && to <= end { update(from, &mut range); }
            if range.is_plain() { continue; }
            if let Some(previous) = self.ranges.last_mut().filter(|r| r.start + r.length == from) {
                range.start = previous.start;
                range.length = previous.length;
                if *previous == range {
                    previous.length += to - from;
                    continue;
                }
                range.start = from;
                range.length = to - from;
            }
            self.ranges.push(range);
        }
    }
}

fn selection(edit: &CaptionEdit, window: &Window, cx: &App) -> (usize, usize) {
    let mut offset = 0;
    let mut fallback = None;
    for (line, _) in &edit.lines {
        let field = line.read(cx);
        let text = field.text();
        let selected = field.selection();
        let focused = field.focus_handle(cx).is_focused(window);
        if focused && selected.is_empty() {
            return (0, edit.text(cx).encode_utf16().count());
        }
        if !selected.is_empty() {
            let start = offset + text[..selected.start].encode_utf16().count();
            let end = offset + text[..selected.end].encode_utf16().count();
            if focused {
                return (start, end);
            }
            fallback = Some((start, end));
        }
        offset += text.encode_utf16().count() + 1;
    }
    fallback.unwrap_or((0, offset.saturating_sub(1)))
}

#[test]
fn range_updates_split_and_merge_without_losing_existing_colors() {
    let mut draft = Draft::new("𠮷野家", &[]);
    draft.apply("𠮷野家", 0, 4, |r| r.foreground = Some(0xffff0000));
    draft.apply("𠮷野家", 2, 3, |r| r.bold = true);
    let ranges = draft.finish("𠮷野家");
    assert_eq!(
        ranges.iter().map(|r| (r.start, r.length, r.bold)).collect::<Vec<_>>(),
        [(0, 2, false), (2, 1, true), (3, 1, false)]
    );
    draft.apply("𠮷野家", 2, 3, |r| r.bold = false);
    assert_eq!(
        draft.finish("𠮷野家"),
        [TextDecoration { start: 0, length: 4, foreground: Some(0xffff0000), ..Default::default() }]
    );
}
#[test]
fn arbitrary_font_and_color_preserve_other_range_styles() {
    let text = "𠮷野家";
    let mut draft = Draft::new(text, &[TextDecoration {
        start: 0, length: 4, bold: true, ..Default::default()
    }]);
    draft.apply(text, 1, 3, |range| {
        range.font = Some("DejaVu Serif".into());
        range.foreground = Some(0x80402010);
    });
    let ranges = draft.finish(text);
    assert_eq!(ranges.iter().map(|r| (r.start, r.length, r.bold, r.font.as_deref(), r.foreground))
        .collect::<Vec<_>>(), [
            (0, 1, true, None, None),
            (1, 2, true, Some("DejaVu Serif"), Some(0x80402010)),
            (3, 1, true, None, None),
        ]);
}

#[test]
fn font_size_adjustments_are_additive() {
    let mut draft = Draft::new("x", &[]);
    draft.apply("x", 0, 1, |range| range.scale += 0.1);
    draft.apply("x", 0, 1, |range| range.scale += 0.1);
    assert!((draft.finish("x")[0].scale - 1.2).abs() < 1e-12);
}

#[test]
fn gradient_uses_graphemes_and_preserves_overlapping_styles() {
    let text = "a\u{1f469}\u{200d}\u{1f467}\ne\u{301}z";
    let mut draft = Draft::new(text, &[TextDecoration {
        start: 0, length: text.encode_utf16().count(), bold: true, ..Default::default()
    }]);
    let selected_end = text.encode_utf16().count() - 1;
    draft.gradient(text, 0, selected_end, 0xff00_00ff);
    let ranges = draft.finish(text);
    assert!(ranges.iter().all(|range| range.bold));
    assert_eq!(ranges.iter().map(|range| range.length).sum::<usize>(), text.encode_utf16().count());
    assert_eq!(ranges.iter().map(|r| (r.start, r.length, r.foreground)).collect::<Vec<_>>(), [
        (0, 1, Some(0xffff_ffff)), (1, 5, Some(0xff80_80ff)), (6, 1, None),
        (7, 2, Some(0xff00_00ff)), (9, 1, None),
    ]);
}

fn interpolate(from: u32, to: u32, index: usize, count: usize) -> u32 {
    if count <= 1 { return to; }
    let step = index as f64 / (count - 1) as f64;
    (0..4).fold(0, |color, shift| {
        let shift = shift * 8;
        let channel = ((from >> shift) & 255) as f64;
        let target = ((to >> shift) & 255) as f64;
        color | (((channel + (target - channel) * step).round() as u32) << shift)
    })
}

pub(crate) fn toolbar(edit: &CaptionEdit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let button = |id: &'static str, label: &'static str, action: fn(&mut TextDecoration)| {
        let action = cx.listener(move |view, _, window, cx| {
            let Some(edit) = view.caption_edit.as_mut() else { return };
            if edit.is_composing(cx) {
                return;
            }
            let (start, end) = selection(edit, window, cx);
            let text = edit.text(cx);
            edit.ranges.apply(&text, start, end, action);
            cx.notify();
        });
        crate::file_button(label, id, palette, action).min_w(px(30.)).h(px(25.)).px(px(6.))
    };
    let color = |id: &'static str, color: u32| {
        let action = cx.listener(move |view, _, window, cx| {
            let Some(edit) = view.caption_edit.as_mut() else { return };
            if edit.is_composing(cx) {
                return;
            }
            let (start, end) = selection(edit, window, cx);
            let text = edit.text(cx);
            edit.ranges.apply(&text, start, end, |range| range.foreground = Some(color));
            cx.notify();
        });
        div()
            .id(id)
            .size(px(20.))
            .flex_shrink_0()
            .cursor_pointer()
            .rounded_sm()
            .bg(rgba(color.rotate_left(8)))
            .border_1()
            .border_color(palette.border)
            .on_click(action)
    };
    let font_input = edit.range_font.clone();
    let apply_font = cx.listener(move |view, _, window, cx| {
        let Some(edit) = view.caption_edit.as_mut() else { return };
        if edit.is_composing(cx) { return; }
        let font = font_input.read(cx).text();
        if !crate::document::valid_font_family(&font) {
            view.status = "フォント名は改行を含めず、256バイト以内で入力してください";
            cx.notify();
            return;
        }
        let (start, end) = selection(edit, window, cx);
        let text = edit.text(cx);
        edit.ranges.apply(&text, start, end, |range| range.font = (!font.is_empty()).then(|| font.to_owned()));
        cx.notify();
    });
    #[derive(Clone, Copy)]
    enum Paint { Fill, Edge, Start, Gradient }
    let paint = |id: &'static str, label: &'static str, action: Paint| {
        crate::file_button(label, id, palette, cx.listener(move |view, _, window, cx| {
            let Some(edit) = view.caption_edit.as_mut() else { return };
            if edit.is_composing(cx) { return; }
            let Some(color) = crate::ymmp::parse_argb_hex(edit.range_color.read(cx).text().trim()) else {
                edit.error = Some("色は #RRGGBB または #AARRGGBB で指定してください".into());
                cx.notify();
                return;
            };
            edit.error = None;
            if matches!(action, Paint::Start) {
                edit.ranges.gradient_start = color;
            } else {
                let (start, end) = selection(edit, window, cx);
                let text = edit.text(cx);
                match action {
                    Paint::Fill => edit.ranges.apply(&text, start, end, |r| r.foreground = Some(color)),
                    Paint::Edge => edit.ranges.apply(&text, start, end, |r| r.decoration_color = Some(color)),
                    Paint::Gradient => edit.ranges.gradient(&text, start, end, color),
                    Paint::Start => unreachable!(),
                }
            }
            cx.notify();
        })).h(px(25.))
    };
    let toggle_picker = cx.listener(|view, _, _, cx| {
        if let Some(edit) = &mut view.caption_edit {
            edit.range_color_picker_open = !edit.range_color_picker_open;
            cx.notify();
        }
    });
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .child(div().flex().items_center().gap(px(4.))
            .child(format!("部分装飾：{} 件", edit.ranges.ranges.len()))
        .child(button("caption-range-bold", "B", |range| range.bold = !range.bold))
        .child(button("caption-range-italic", "I", |range| range.italic = !range.italic))
        .child(button("caption-range-underline", "U", |range| range.underline = !range.underline))
        .child(button("caption-range-strike", "S", |range| range.strikethrough = !range.strikethrough))
        .child(color("caption-range-white", 0xffff_ffff))
        .child(color("caption-range-black", 0xff00_0000))
        .child(color("caption-range-red", 0xffff_4040))
        .child(color("caption-range-blue", 0xff40_80ff))
        .child(color("caption-range-yellow", 0xffff_e040))
        .child(button("caption-range-scale-up", "A+", |range| range.scale = (range.scale + 0.1).min(1000.)))
        .child(button("caption-range-scale-down", "A−", |range| range.scale = (range.scale - 0.1).max(0.001)))
        .child(button("caption-range-clear", "解除", |range| {
            *range = TextDecoration { start: range.start, length: range.length, ..Default::default() }
        }))
        )
        .child(div().flex().items_center().gap(px(4.))
            .child("フォント")
            .child(div().w(px(120.)).child(edit.range_font.clone()))
            .child(controls::button("caption-range-font-apply", "適用", theme).h(px(25.)).on_click(apply_font))
            .child(button("caption-range-fill-inherit", "文字色を戻す", |r| r.foreground = None))
            .child(button("caption-range-edge-inherit", "縁色を戻す", |r| r.decoration_color = None)))
        .child(div().flex().flex_wrap().items_center().gap(px(4.))
            .child("装飾")
            .child(button("caption-range-inherit", "継承", |r| r.style_type = None))
            .child(button("caption-range-plain", "なし", |r| r.style_type = Some(0)))
            .child(button("caption-range-outline", "縁取り", |r| r.style_type = Some(3)))
            .child(button("caption-range-thin", "細縁", |r| r.style_type = Some(4)))
            .child(button("caption-range-shadow", "影", |r| r.style_type = Some(1)))
            .child(button("caption-range-light", "薄い影", |r| r.style_type = Some(2))))
        .child(div().flex().flex_wrap().items_center().gap(px(4.))
            .child(div().w(px(96.)).child(edit.range_color.clone()))
            .child(crate::file_button("色…", "caption-range-color-picker", palette, toggle_picker).h(px(25.)))
            .child(paint("caption-range-color-apply", "文字色", Paint::Fill))
            .child(paint("caption-range-edge-color", "縁・影色", Paint::Edge))
            .child(paint("caption-range-start", "始点に設定", Paint::Start))
            .child(div().size(px(18.)).border_1().border_color(palette.border).bg(rgba(edit.ranges.gradient_start.rotate_left(8))))
            .child(paint("caption-range-gradient", "グラデーション", Paint::Gradient)))
        .when(edit.range_color_picker_open, |toolbar| toolbar.child(edit.range_color_picker.panel(true, palette, cx)))
}
