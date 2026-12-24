use super::{Gallery, file_button};
use crate::export_range::FrameRange;
use dynamic_aero2_for_gpui::{Palette, ThemeKind, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px};

pub(super) struct Edit {
    fields: [(Entity<TextInput>, Subscription, Subscription); 2],
    pub(super) focus: FocusHandle,
}

impl Edit {
    pub(super) fn new(theme: ThemeKind, window: &Window, cx: &mut Context<Gallery>) -> Self {
        let fields = std::array::from_fn(|index| {
            let input = cx.new(|cx| TextInput::new("", theme, cx).with_placeholder("自動"));
            let events = cx.subscribe_in(&input, window, move |view, _, event, window, cx| match event {
                TextInputEvent::Cancel => {
                    view.export_dialog_open = false;
                    window.focus(&view.focus_handle);
                    cx.notify();
                }
                TextInputEvent::Submit => {
                    if let Some(edit) = &view.export_range_editor {
                        let length = crate::export_range::scene_frames(&view.project);
                        view.export_error = edit.range(length, cx).err();
                        if view.export_error.is_none() {
                            if index == 0 { window.focus(&edit.fields[1].0.read(cx).focus_handle(cx)); }
                            else { window.focus(&edit.focus); }
                        }
                        cx.notify();
                    }
                }
            });
            let observer = cx.observe(&input, |_, _, cx| cx.notify());
            (input, events, observer)
        });
        Self { fields, focus: cx.focus_handle() }
    }

    pub(super) fn range(&self, length: u64, cx: &App) -> Result<Option<FrameRange>, String> {
        let start = self.fields[0].0.read(cx).text().trim();
        let last = self.fields[1].0.read(cx).text().trim();
        if start.is_empty() && last.is_empty() {
            return Ok(None);
        }
        let start = if start.is_empty() { 0 } else { parse_frame(start, "開始")? };
        let last = if last.is_empty() {
            length.checked_sub(1).ok_or("フレームがありません。")?
        } else {
            parse_frame(last, "終了")?
        };
        FrameRange::from_inclusive(start, last)?.validate(length).map(Some)
    }

    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.fields.iter().any(|(field, _, _)| field.read(cx).is_composing())
    }
}

fn parse_frame(value: &str, name: &str) -> Result<u64, String> {
    crate::normalize_number(value).parse().map_err(|_| format!("{name}フレームは0以上の整数で入力してください。"))
}

pub(super) fn controls(edit: &Edit, view: &Gallery, length: u64, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let max_frame = length.checked_sub(1).map(|frame| frame.to_string()).unwrap_or_else(|| "—".into());
    let duration = match edit.range(length, cx) {
        Ok(range) => {
            let frames = range.map_or(length, FrameRange::len);
            format!("{frames} フレーム（{}）", super::format_time(frames, view.project.frame_rate_num, view.project.frame_rate_den))
        }
        Err(_) => "—".into(),
    };
    div().flex().flex_col().gap(px(8.)).text_size(px(12.))
        .child(div().text_color(palette.muted).child(format!("0–{max_frame}（両端を含む） · 再生位置: {}", view.project.current_frame)))
        .child(div().text_color(palette.muted).child("開始欄でEnter: 終了欄へ。書き出しは「書き出し」を押してください。"))
        .child(div().flex().items_center().gap(px(8.))
            .child(div().w(px(104.)).flex_shrink_0().child("開始フレーム"))
            .child(div().flex_1().child(edit.fields[0].0.clone())
                .on_scroll_wheel(crate::wheel::field(cx, &edit.fields[0].0, 0., length.saturating_sub(1) as f64, 1.)))
            .child(file_button("再生位置", "export-range-start-at-cursor", palette,
                cx.listener(|view, _, _, cx| set_cursor(view, 0, cx)))))
        .child(div().flex().items_center().gap(px(8.))
            .child(div().w(px(104.)).flex_shrink_0().child("終了フレーム"))
            .child(div().flex_1().child(edit.fields[1].0.clone())
                .on_scroll_wheel(crate::wheel::field(cx, &edit.fields[1].0, 0., length.saturating_sub(1) as f64, 1.)))
            .child(file_button("再生位置", "export-range-end-at-cursor", palette,
                cx.listener(|view, _, _, cx| set_cursor(view, 1, cx)))))
        .child(div().flex().justify_end().gap(px(6.))
            .items_center()
            .child(div().flex_1().child(duration))
            .child(file_button("範囲をリセット", "reset-export-range", palette,
                cx.listener(|view, _, _, cx| {
                    if let Some(edit) = &view.export_range_editor {
                        for (field, _, _) in &edit.fields {
                            field.update(cx, |field, cx| field.set_text("", cx));
                        }
                    }
                    cx.notify();
                }))))
}

fn set_cursor(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    let frame = view.project.current_frame.to_string();
    if let Some(edit) = &view.export_range_editor {
        edit.fields[index].0.update(cx, |field, cx| field.set_text(frame, cx));
    }
    cx.notify();
}
