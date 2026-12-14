use dynamic_aero2_for_gpui::{Palette, controls};
use gpui::{App, Context, Focusable, IntoElement, Window, div, prelude::*, px, rgba};

use crate::{CaptionEdit, Gallery, document::TextDecoration};

#[derive(Clone, Debug)]
pub(crate) struct Draft {
    text: String,
    ranges: Vec<TextDecoration>,
}

impl Draft {
    pub(crate) fn new(text: &str, ranges: &[TextDecoration]) -> Self {
        Self { text: text.to_owned(), ranges: ranges.to_vec() }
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
        let mut cuts = vec![start, end];
        for range in &self.ranges {
            cuts.push(range.start);
            cuts.push(range.start + range.length);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let old = std::mem::take(&mut self.ranges);
        let mut runs = old.iter().peekable();
        for pair in cuts.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if from == to {
                continue;
            }
            while runs.peek().is_some_and(|r| r.start + r.length <= from) {
                runs.next();
            }
            let mut range = runs.peek().filter(|r| r.start <= from).copied().cloned().unwrap_or_default();
            range.start = from;
            range.length = to - from;
            if from >= start && to <= end {
                update(&mut range);
            }
            if range.is_plain() {
                continue;
            }
            if let Some(previous) = self.ranges.last_mut().filter(|r| r.start + r.length == from) {
                // Compare every style field, including position and rotation group IDs.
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
        controls::button(id, label, theme).min_w(px(30.)).h(px(25.)).px(px(6.)).on_click(action)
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
    let color_input = edit.range_color.clone();
    let apply_color = cx.listener(move |view, _, window, cx| {
        let Some(edit) = view.caption_edit.as_mut() else { return };
        if edit.is_composing(cx) { return; }
        let raw = color_input.read(cx).text();
        let Some(color) = crate::ymmp::parse_argb_hex(raw.trim()) else {
            view.status = "色は #RRGGBB または #AARRGGBB で指定してください";
            cx.notify();
            return;
        };
        let (start, end) = selection(edit, window, cx);
        let text = edit.text(cx);
        edit.ranges.apply(&text, start, end, |range| range.foreground = Some(color));
        cx.notify();
    });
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
            .child(div().w(px(82.)).child(edit.range_color.clone()))
            .child(controls::button("caption-range-color-picker", "色…", theme).h(px(25.)).on_click(toggle_picker))
            .child(controls::button("caption-range-color-apply", "色適用", theme).h(px(25.)).on_click(apply_color)))
        .when(edit.range_color_picker_open, |toolbar| toolbar.child(edit.range_color_picker.panel(true, palette, cx)))
}
