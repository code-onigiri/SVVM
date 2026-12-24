use super::{Gallery, file_button, schedule_autosave, toggle_playback};
use crate::ripple;
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px, rgba};

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    input: Entity<TextInput>,
    _subscription: Subscription,
    at: u64,
    was_playing: bool,
    error: Option<String>,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let at = view.project.current_frame;
    let was_playing = view.is_playing;
    if was_playing { toggle_playback(view, cx); }
    let frames = (u64::from(view.project.frame_rate_num) + u64::from(view.project.frame_rate_den) / 2)
        / u64::from(view.project.frame_rate_den.max(1));
    let frames = frames.max(1);
    let input = cx.new(|cx| TextInput::new(frames.to_string(), view.theme, cx).selected());
    let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
        TextInputEvent::Cancel => cancel(view, window, cx),
        TextInputEvent::Submit => apply(view, window, cx),
    });
    let focus = cx.focus_handle();
    window.focus(&input.read(cx).focus_handle(cx));
    view.space_edit = Some(Edit { focus, input, _subscription: subscription, at, was_playing, error: None });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let was_playing = view.space_edit.take().is_some_and(|edit| edit.was_playing);
    if was_playing { toggle_playback(view, cx); }
    window.focus(&view.focus_handle);
    cx.notify();
}

fn apply(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.space_edit.as_mut() else { return };
    if edit.is_composing(cx) { return; }
    let text = crate::normalize_number(edit.input.read(cx).text());
    let Some(frames) = crate::playback_editor::parse_frames(&text, view.project.frame_rate_num, view.project.frame_rate_den)
        .filter(|frames| *frames > 0) else {
        edit.error = Some("長さは1フレーム以上で入力してください。".into());
        cx.notify();
        return;
    };
    let at = edit.at;
    let was_playing = edit.was_playing;
    let command = match ripple::add_space(&view.project, at, frames) {
        Ok(Some(command)) => command,
        Ok(None) => {
            edit.error = Some("空白を追加できるクリップがありません。".into());
            cx.notify();
            return;
        }
        Err(error) => {
            edit.error = Some(error);
            cx.notify();
            return;
        }
    };
    if view.history.execute(&mut view.project, command).is_err() {
        edit.error = Some("空白を追加できませんでした。".into());
        cx.notify();
        return;
    }
    view.status = "空白を追加しました";
    schedule_autosave(view, cx);
    view.space_edit = None;
    if was_playing { toggle_playback(view, cx); }
    window.focus(&view.focus_handle);
    cx.notify();
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("space-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(420.)).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header("空白を追加", palette.theme()).cursor(gpui::CursorStyle::OpenHand))
            .child(div().flex().flex_col().gap(px(10.)).p(px(12.)).text_size(px(12.))
                .child(div().text_color(palette.muted).child(format!("再生位置（{}フレーム）から開始し、その位置以降に開始するクリップだけを移動します。", edit.at)))
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().flex_shrink_0().child("長さ"))
                    .child(div().flex_1().on_scroll_wheel(crate::wheel::field(cx, &edit.input, 1., 1000000000., 1.)).child(edit.input.clone())))
                .child(div().text_color(palette.muted).child("例：30（フレーム）、1.5s（秒）、00:00:02.5（時刻）"))
                .children(edit.error.as_ref().map(|error| div().text_color(palette.foreground).child(error.clone())))
                .child(div().flex().justify_end().gap(px(6.))
                    .child(file_button("キャンセル", "cancel-space-edit", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                    .child(file_button("追加", "apply-space-edit", palette, cx.listener(|view, _, window, cx| apply(view, window, cx))))))))
}
