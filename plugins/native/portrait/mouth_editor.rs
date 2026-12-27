use super::{Gallery, file_button, schedule_autosave, selected_clip_in_project};
use crate::{document::{ClipKind, EditCommand}, lipsync};
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, PathPromptOptions, Subscription, Window, div, prelude::*, px, rgba};
use std::path::PathBuf;

pub(super) struct Edit {
    audio_clip_id: u64,
    closed: Option<PathBuf>,
    open: Option<PathBuf>,
    blink_closed: Option<PathBuf>,
    blink_open: Option<PathBuf>,
    x: (Entity<TextInput>, Subscription),
    threshold: (Entity<TextInput>, Subscription),
    blink_interval: (Entity<TextInput>, Subscription),
    blink_duration: (Entity<TextInput>, Subscription),
    pub(super) focus: FocusHandle,
    pub(super) busy: bool,
    error: Option<String>,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.x.0.read(cx).is_composing() || self.threshold.0.read(cx).is_composing()
            || self.blink_interval.0.read(cx).is_composing() || self.blink_duration.0.read(cx).is_composing()
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let theme = view.theme;
    let focus = cx.focus_handle();
    let Some((_, clip)) = selected_clip_in_project(view)
        .filter(|(_, clip)| matches!(clip.kind, ClipKind::Audio)) else { return };
    let audio_clip_id = clip.id;
    let make_input = |value: &str, index: usize, window: &mut Window, cx: &mut Context<Gallery>| {
        let input = cx.new(|cx| TextInput::new(value.to_owned(), theme, cx));
        let subscription = cx.subscribe_in(&input, window, move |view, _, event, window, cx| match event {
            TextInputEvent::Cancel => cancel(view, window, cx),
            TextInputEvent::Submit => {
                if let Some(edit) = &view.mouth_edit {
                    let fields = [&edit.x.0, &edit.threshold.0, &edit.blink_interval.0, &edit.blink_duration.0];
                    window.focus(&fields[(index + 1) % fields.len()].read(cx).focus_handle(cx));
                }
            }
        });
        (input, subscription)
    };
    let x = make_input("0", 0, window, cx);
    let threshold = make_input("0.1", 1, window, cx);
    let blink_interval = make_input("3", 2, window, cx);
    let blink_duration = make_input("0.15", 3, window, cx);
    window.focus(&x.0.read(cx).focus_handle(cx));
    view.mouth_edit = Some(Edit {
        audio_clip_id, closed: None, open: None, blink_closed: None, blink_open: None,
        x, threshold, blink_interval, blink_duration, focus,
        busy: false, error: None,
    });
    view.editing = None;
    view.dialogue_menu_open = false;
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.mouth_edit.as_ref().is_some_and(|edit| edit.busy) { return; }
    view.mouth_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn choose_image(view: &mut Gallery, kind: u8, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.mouth_edit.as_mut().filter(|edit| !edit.busy) else { return };
    let focus = edit.focus.clone();
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    edit.busy = true;
    edit.error = None;
    window.focus(&focus);
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: false,
        prompt: Some(match kind {
            0 => "閉じた口の画像を選択",
            1 => "開いた口の画像を選択",
            2 => "目を閉じた画像（口閉じ）を選択",
            _ => "目を閉じた画像（口開き）を選択",
        }.into()),
    });
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => Some(paths.pop().map(Ok).unwrap_or_else(|| Err("画像ファイルを選択してください。".into()))),
            Ok(Ok(None)) => None,
            Ok(Err(error)) => Some(Err(format!("{error}"))),
            Err(error) => Some(Err(format!("{error}"))),
        };
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.mouth_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.busy = false;
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                edit.error = Some("プロジェクトまたはシーンが変更されました。画像を選び直してください。".into());
            } else if let Some(result) = result {
                match result {
                    Ok(path) => match kind {
                        0 => edit.closed = Some(path),
                        1 => edit.open = Some(path),
                        2 => edit.blink_closed = Some(path),
                        _ => edit.blink_open = Some(path),
                    },
                    Err(error) => edit.error = Some(format!("画像を選択できませんでした: {error}")),
                }
            }
            window.focus(&focus);
            cx.notify();
        });
    }).detach();
}

fn run(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.mouth_edit.as_mut().filter(|edit| !edit.busy) else { return };
    if edit.is_composing(cx) { return; }
    let Some(closed) = edit.closed.clone() else {
        edit.error = Some("閉じた口の画像を選択してください。".into()); cx.notify(); return;
    };
    let Some(open) = edit.open.clone() else {
        edit.error = Some("開いた口の画像を選択してください。".into()); cx.notify(); return;
    };
    let Some(x) = crate::input_number(edit.x.0.read(cx).text()) else {
        edit.error = Some("X位置は数値で入力してください。".into()); cx.notify(); return;
    };
    if !crate::document::TransformProperty::PositionX.range().contains(&x) {
        edit.error = Some("X位置は -100000 から 100000 の範囲で入力してください。".into()); cx.notify(); return;
    }
    let Some(threshold) = crate::input_number(edit.threshold.0.read(cx).text()) else {
        edit.error = Some("振幅しきい値は 0 から 1 の数値で入力してください。".into()); cx.notify(); return;
    };
    if !(0.0..=1.0).contains(&threshold) {
        edit.error = Some("振幅しきい値は 0 から 1 の範囲で入力してください。".into()); cx.notify(); return;
    }
    let blink = if edit.blink_closed.is_some() || edit.blink_open.is_some() {
        let (Some(blink_closed), Some(blink_open)) = (edit.blink_closed.clone(), edit.blink_open.clone()) else {
            edit.error = Some("まばたき画像は口閉じ・口開きの両方を選択してください。".into()); cx.notify(); return;
        };
        let parse_seconds = |input: &Entity<TextInput>| crate::normalize_number(input.read(cx).text()).parse::<f64>().ok().filter(|v| v.is_finite());
        let (Some(interval_seconds), Some(duration_seconds)) =
            (parse_seconds(&edit.blink_interval.0), parse_seconds(&edit.blink_duration.0)) else {
                edit.error = Some("まばたき間隔と時間は正の秒数で入力してください。".into()); cx.notify(); return;
            };
        Some(lipsync::Blink { closed_mouth: blink_closed, open_mouth: blink_open, interval_seconds, duration_seconds })
    } else {
        None
    };
    let placement = match lipsync::Placement::new(&view.project, edit.audio_clip_id) {
        Ok(placement) => placement,
        Err(error) => { edit.error = Some(error); cx.notify(); return; }
    };
    let focus = edit.focus.clone();
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    edit.busy = true;
    edit.error = None;
    window.focus(&focus);
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = cx.background_executor().spawn(async move {
            lipsync::prepare(placement, &closed, &open, x, threshold, blink)
        }).await;
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.mouth_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.busy = false;
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                edit.error = Some("プロジェクトまたはシーンが変更されました。もう一度生成してください。".into());
                cx.notify();
                return;
            }
            match result.and_then(|track| {
                view.history.execute(&mut view.project, EditCommand::AddTracks { tracks: vec![track] })
            }) {
                Ok(()) => {
                    view.mouth_edit = None;
                    window.focus(&view.focus_handle);
                    schedule_autosave(view, cx);
                    view.status = "口パクを配置しました";
                }
                Err(error) => edit.error = Some(format!("口パクを配置できませんでした: {error}")),
            }
            cx.notify();
        });
    }).detach();
}

fn selected_path(path: Option<&PathBuf>) -> String {
    path.map(|path| path.to_string_lossy().into_owned()).unwrap_or_else(|| "未選択".into())
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let field = |input: &Entity<TextInput>, min, max, step| {
        div().w(px(140.)).child(input.clone()).when(!edit.busy, |cell| {
            cell.on_scroll_wheel(crate::wheel::field(cx, input, min, max, step))
        })
    };
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("mouth-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(560.)).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header("口パク生成", theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().flex().flex_col().gap(px(8.)).p(px(12.)).text_size(px(12.))
                .child(div().flex().items_center().gap(px(8.)).child(file_button("閉じた口の画像…", "mouth-closed-image", palette,
                    cx.listener(|view, _, window, cx| choose_image(view, 0, window, cx))))
                    .child(div().flex_1().min_w_0().truncate().child(selected_path(edit.closed.as_ref()))))
                .child(div().flex().items_center().gap(px(8.)).child(file_button("開いた口の画像…", "mouth-open-image", palette,
                    cx.listener(|view, _, window, cx| choose_image(view, 1, window, cx))))
                    .child(div().flex_1().min_w_0().truncate().child(selected_path(edit.open.as_ref()))))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(150.)).child("X位置"))
                    .child(field(&edit.x.0, -100000., 100000., 1.)).child("-100000 〜 100000"))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(150.)).child("振幅しきい値"))
                    .child(field(&edit.threshold.0, 0., 1., 0.01)).child("0 〜 1"))
                .child(div().flex().items_center().gap(px(8.)).child(file_button("目閉じ・口閉じ画像…", "blink-closed-image", palette,
                    cx.listener(|view, _, window, cx| choose_image(view, 2, window, cx))))
                    .child(div().flex_1().min_w_0().truncate().child(selected_path(edit.blink_closed.as_ref()))))
                .child(div().flex().items_center().gap(px(8.)).child(file_button("目閉じ・口開き画像…", "blink-open-image", palette,
                    cx.listener(|view, _, window, cx| choose_image(view, 3, window, cx))))
                    .child(div().flex_1().min_w_0().truncate().child(selected_path(edit.blink_open.as_ref()))))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(150.)).child("まばたき間隔（秒）"))
                    .child(field(&edit.blink_interval.0, 0.001, f64::MAX, 0.1)).child("正数"))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(150.)).child("まばたき時間（秒）"))
                    .child(field(&edit.blink_duration.0, 0.001, f64::MAX, 0.01)).child("間隔未満"))
                .when(edit.blink_closed.is_some() || edit.blink_open.is_some(), |body| body.child(
                    file_button("まばたき画像を解除", "clear-blink", palette, cx.listener(|view, _, _, cx| {
                        if let Some(edit) = view.mouth_edit.as_mut().filter(|edit| !edit.busy) {
                            edit.blink_closed = None;
                            edit.blink_open = None;
                            edit.error = None;
                            cx.notify();
                        }
                    }))))
                .child(div().text_color(palette.muted).child("数値欄でEnter: 次の項目へ。生成は「生成して追加」を押してください。"))
                .children(edit.error.as_ref().map(|error| div().text_color(palette.foreground).child(error.clone())))
                .when(edit.busy, |body| body.child(div().text_color(palette.muted).child("処理中…"))))
            .child(div().flex().justify_end().gap(px(6.)).px(px(12.)).pb(px(12.))
                .child(file_button("キャンセル", "cancel-mouth", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                .child(file_button("生成して追加", "run-mouth", palette, cx.listener(|view, _, window, cx| run(view, window, cx)))))))
        .when(edit.busy, |overlay| overlay.child(div().absolute().inset_0().occlude()))
}
