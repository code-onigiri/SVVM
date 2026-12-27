use super::{Gallery, file_button, shortcuts::Action};
use gpui::{Context, IntoElement, div, prelude::*, px, rgb};

pub(super) fn rows(view: &Gallery, cx: &Context<Gallery>) -> impl IntoElement {
    let palette = view.theme.palette();
    div().flex().flex_col().gap(px(4.))
        .children(Action::ALL.into_iter().map(|(action, id, label)| {
            let recording = view.shortcut_recording == Some(action);
            div().flex().flex_col().flex_none()
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().child(label))
                    .child(if recording { "キーを入力（Esc で中止）".to_owned() } else { view.shortcuts.label(action) })
                    .child(file_button("変更", id, palette, cx.listener(move |view, _, window, cx| {
                        view.shortcut_recording = Some(action);
                        view.shortcut_error = None;
                        window.focus(&view.focus_handle);
                        cx.notify();
                    }))))
                .when(recording, |row| row.when_some(view.shortcut_error.clone(), |row, error| {
                    row.child(div().text_color(rgb(0xd84b44)).child(error))
                }))
        }))
        .child(file_button("すべて既定値に戻す", "shortcut-reset-all", palette, cx.listener(|view, _, _, cx| {
            let bindings = super::shortcuts::Shortcuts::default();
            view.shortcut_recording = None;
            match bindings.save() {
                Ok(()) => {
                    view.shortcuts = bindings;
                    view.shortcut_error = None;
                    view.status = "既定のショートカットに戻しました";
                }
                Err(error) => view.shortcut_error = Some(format!("保存できませんでした: {error}")),
            }
            cx.notify();
        })))
        .when(view.shortcut_recording.is_none(), |row| row.children(view.shortcut_error.clone()))
}
