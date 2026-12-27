mod protocol;

use super::{Gallery, Palette, controls, file_button, report_project_error};
use gpui::{Context, FocusHandle, KeyDownEvent, Window, div, prelude::*, px};

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    rows: Vec<Row>,
    capture: Option<usize>,
    message: String,
    busy: bool,
}

struct Row {
    name: String,
    binding: Option<String>,
    online: bool,
}

fn rows(shortcuts: &crate::shortcuts::Shortcuts, names: Vec<String>) -> Vec<Row> {
    let assigned = shortcuts.obs_bindings();
    let mut result: Vec<_> = assigned.iter().map(|(name, key)| Row {
        online: names.binary_search(name).is_ok(), name: name.clone(), binding: Some(key.label()),
    }).collect();
    result.extend(names.into_iter().filter(|name| !assigned.contains_key(name))
        .map(|name| Row { name, binding: None, online: true }));
    result
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !view.packages.enabled("recording") { return; }
    let focus = cx.focus_handle();
    window.focus(&focus);
    view.obs_keys = Some(Edit {
        focus, rows: rows(&view.shortcuts, vec![]), capture: None, busy: false,
        message: "「一覧を取得」で接続します。実行すると OBS の操作が即時に反映されます。".into(),
    });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.obs_keys = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn request(view: &mut Gallery, name: Option<String>, cx: &mut Context<Gallery>) {
    if !view.packages.enabled("recording") { return; }
    let focus = if let Some(edit) = &mut view.obs_keys {
        if edit.busy { return; }
        edit.capture = None;
        edit.busy = true;
        edit.message = "OBS に接続しています…".into();
        Some(edit.focus.clone())
    } else { None };
    let listing = name.is_none();
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async move { protocol::run(name.as_deref()) }).await;
        let _ = this.update(cx, |view, cx| {
            if let Some(focus) = focus {
                let Some(edit) = view.obs_keys.as_mut().filter(|e| e.focus == focus) else { return };
                edit.busy = false;
                edit.message = match result {
                    Ok(names) if listing => {
                        let count = names.len();
                        edit.rows = rows(&view.shortcuts, names);
                        format!("OBS から {count} 件取得しました")
                    }
                    Ok(_) => "OBS が実行を受け付けました".into(),
                    Err(e) => e,
                };
            } else if let Err(error) = result {
                report_project_error(view, "OBS ホットキーを実行できませんでした", error);
            } else {
                view.status = "OBS が実行を受け付けました";
            }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

pub(super) fn keydown(view: &mut Gallery, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Gallery>) -> bool {
    if view.open_menu.is_some() || !view.packages.enabled("recording") { return false; }
    let Some(name) = view.shortcuts.obs_for(&event.keystroke.key, event.keystroke.modifiers) else { return false };
    if !event.is_held { request(view, Some(name.to_owned()), cx); }
    window.prevent_default();
    cx.stop_propagation();
    true
}

fn assign(view: &mut Gallery, index: usize, event: Option<&KeyDownEvent>, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.obs_keys else { return };
    let Some(row) = edit.rows.get_mut(index) else { return };
    if edit.busy || !view.packages.enabled("recording") { return; }
    let mut next = view.shortcuts.clone();
    let result = if let Some(event) = event {
        let key = &event.keystroke.key;
        let mods = event.keystroke.modifiers;
        if let Some(name) = next.speaker_for(&view.project, key, mods) {
            Err(format!("話者「{name}」に割り当て済みです"))
        } else {
            next.bind_obs(&row.name, key, mods)
        }
    } else {
        next.set_obs(&row.name, None)
    };
    match result.and_then(|_| next.save().map_err(|e| format!("保存できませんでした: {e}"))) {
        Ok(()) => {
            row.binding = next.obs_bindings().get(&row.name).map(|key| key.label());
            view.shortcuts = next;
            edit.capture = None;
            edit.message = "ショートカットを保存しました".into();
        }
        Err(e) => edit.message = e,
    }
    cx.notify();
}

fn capture(view: &mut Gallery, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.obs_keys else { return };
    let Some(index) = edit.capture else { return };
    window.prevent_default();
    cx.stop_propagation();
    if event.is_held { return; }
    match event.keystroke.key.as_str() {
        "escape" => {
            edit.capture = None;
            edit.message = "変更を中止しました".into();
            cx.notify();
        }
        "control" | "ctrl" | "shift" | "alt" | "meta" | "cmd" => (),
        _ => assign(view, index, Some(event), cx),
    }
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let endpoint = protocol::port().map(|port| format!("127.0.0.1:{port}（SVVM_OBS_PORT）")).unwrap_or_else(|e| e);
    div().id("obs-keys").size_full().flex().flex_col().bg(palette.surface)
        .p(px(10.)).gap(px(8.)).text_size(px(12.)).track_focus(&edit.focus).tab_group()
        .on_key_down(cx.listener(capture))
        .child(controls::pane_header("OBS Studio ホットキー", palette.theme()))
        .child(format!("OBS のツールで WebSocket サーバー v5 を有効化：{endpoint}"))
        .child("認証時は起動前に SVVM_OBS_PASSWORD_FILE にパスワードファイル（chmod 600）のパスを設定。")
        .child(div().flex().items_center().gap(px(6.))
            .when(!edit.busy, |bar| bar.child(file_button("一覧を取得", "obs-fetch", palette,
                cx.listener(|view, _, _, cx| request(view, None, cx)))))
            .child(file_button("閉じる", "obs-close", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
            .child(div().flex_1().child(edit.message.clone())))
        .child(div().id("obs-list").flex_1().min_h_0().overflow_y_scroll()
            .children(edit.rows.iter().enumerate().map(|(i, row)| {
                div().id(("obs-row", i)).flex().items_center().gap(px(6.)).py(px(3.))
                    .border_b_1().border_color(palette.border)
                    .child(div().flex_1().min_w_0().child(row.name.clone()))
                    .when_some(row.binding.clone(), |line, label| line.child(label))
                    .when(!edit.busy && row.online, |line| line
                        .child(file_button("実行", ("obs-run", i), palette, cx.listener(move |view, _, _, cx| {
                            if let Some(row) = view.obs_keys.as_ref().and_then(|e| e.rows.get(i)).filter(|r| r.online) {
                                request(view, Some(row.name.clone()), cx);
                            }
                        })))
                        .child(file_button(if edit.capture == Some(i) { "入力中…" } else { "割当" }, ("obs-bind", i), palette,
                            cx.listener(move |view, _, window, cx| {
                                if let Some(edit) = &mut view.obs_keys {
                                    edit.capture = Some(i);
                                    edit.message = "Ctrl または Alt ＋英数字、または F1〜F24 を入力（Esc で中止）".into();
                                    window.focus(&edit.focus);
                                    cx.notify();
                                }
                            }))))
                    .when(!edit.busy && row.binding.is_some(), |line| line.child(file_button("解除", ("obs-unbind", i), palette,
                        cx.listener(move |view, _, _, cx| assign(view, i, None, cx)))))
            })))
}
