use crate::Gallery;
use gpui::{
    App, Context, Div, IntoElement, MouseButton, Render, Stateful, WeakEntity,
    Window, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, div, prelude::*, px, size,
};

pub(super) fn movable(panel: Stateful<Div>) -> impl IntoElement {
    // Fill the host, including the padding left by the old inline overlay.
    panel.absolute().inset_0().size_full().min_w_0().min_h_0()
        .border(px(0.)).shadow(Vec::new()).overflow_scroll()
}

#[derive(Default)]
pub(super) struct Host {
    window: Option<WindowHandle<DialogWindow>>,
    opening: bool,
    pub inline: bool,
}

pub(super) fn sync(view: &mut Gallery, main: &mut Window, cx: &mut Context<Gallery>) -> bool {
    if !has_modal(view) {
        if let Some(handle) = view.dialog_host.window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            main.focus(&view.focus_handle);
        }
        view.dialog_host = Host::default();
        return false;
    }
    if view.dialog_host.inline { return false; }

    if view.dialog_host.window.is_none() && !view.dialog_host.opening {
        view.dialog_host.opening = true;
        let owner = cx.weak_entity();
        let initial_focus = main.focused(cx).unwrap_or_else(|| view.focus_handle.clone());
        main.focus(&view.focus_handle);
        cx.defer(move |cx| {
            let Some(owner_entity) = owner.upgrade() else { return };
            if !has_modal(owner_entity.read(cx)) {
                owner_entity.update(cx, |view, _| view.dialog_host.opening = false);
                return;
            }
            let view = owner_entity.read(cx);
            let height = if matches!(view.help_page, Some(crate::HelpPage::PluginResult)) {
                (128. + 20. * view.plugin_report.lines().count() as f32).clamp(220., 368.)
            } else if view.plugin_edit.as_ref().is_some_and(crate::plugin_editor::Edit::compact) {
                220.
            } else {
                600.
            };
            let options = WindowOptions {
                kind: gpui::WindowKind::Floating,
                window_decorations: Some(WindowDecorations::Client),
                titlebar: crate::native_titlebar(),
                window_bounds: Some(WindowBounds::centered(size(px(if view.curves.is_some() { 840. } else { 760. }), px(height)), cx)),
                window_min_size: Some(size(px(320.), px(220.))),
                ..Default::default()
            };
            let window_owner = owner.clone();
            let observer = owner_entity.clone();
            let handle = match cx.open_window(options, move |window, cx| {
                window.set_window_title(dialog_title(observer.read(cx)));
                window.focus(&initial_focus);
                let close = window_owner.clone();
                window.on_window_should_close(cx, move |window, cx| cancel(&close, window, cx));
                cx.new(move |cx: &mut Context<DialogWindow>| {
                    cx.observe(&observer, |_, _, cx| cx.notify()).detach();
                    cx.observe_release(&observer, |_, _, cx| cx.notify()).detach();
                    DialogWindow { owner: window_owner }
                })
            }) {
                Ok(handle) => handle,
                Err(error) => {
                    eprintln!("ダイアログウィンドウを開けません: {error}");
                    owner_entity.update(cx, |view, cx| {
                        view.dialog_host.inline = true;
                        view.dialog_host.opening = false;
                        cx.notify();
                    });
                    return;
                }
            };
            owner_entity.update(cx, |view, _| {
                view.dialog_host.window = Some(handle);
                view.dialog_host.opening = false;
            });
        });
    }
    true
}

pub(super) fn shield(cx: &Context<Gallery>) -> impl IntoElement {
    let activate = |view: &mut Gallery, _: &gpui::MouseDownEvent, _: &mut Window, cx: &mut Context<Gallery>| {
        if let Some(window) = view.dialog_host.window {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        cx.stop_propagation();
    };
    div().absolute().inset_0().occlude()
        .on_mouse_down(MouseButton::Left, cx.listener(activate))
        .on_mouse_down(MouseButton::Right, cx.listener(activate))
}

pub(super) fn has_modal(view: &Gallery) -> bool {
    view.curves.is_some() || view.mixer.is_some() || view.render_queue.is_some() || view.transcribe.is_some()
        || view.tracking.is_some() || view.camera.is_some() || view.export_dialog_open || view.help_page.is_some()
        || view.expression_edit.is_some() || view.caption_style.is_some() || view.effects_edit.is_some()
        || view.caption_edit.is_some() || view.character_edit.is_some() || view.plugin_edit.is_some()
        || view.video_info_edit.is_some() || view.scenario_edit.is_some() || view.mouth_edit.is_some()
        || view.relink_edit.is_some() || view.track_edit.is_some() || view.field_edit.is_some()
        || view.item_color_edit.is_some() || view.space_edit.is_some() || view.search_edit.is_some()
        || view.shape_edit.is_some() || view.script_list.is_some()
        || view.production.is_some() || view.obs_keys.is_some()
}

fn dialog_title(view: &Gallery) -> &'static str {
    if view.curves.is_some() {
        "SVVM — グラフエディター"
    } else if matches!(view.help_page, Some(crate::HelpPage::Setup)) {
        "SVVM — セットアップの確認"
    } else if matches!(view.help_page, Some(crate::HelpPage::PluginResult)) {
        "SVVM — プラグインの実行結果"
    } else if let Some(edit) = &view.video_info_edit {
        if edit.create { "SVVM — 新規プロジェクト" } else { "SVVM — 動画設定" }
    } else {
        view.plugin_edit.as_ref().map(crate::plugin_editor::window_title).unwrap_or("SVVM — 編集")
    }
}

struct DialogWindow {
    owner: WeakEntity<Gallery>,
}

fn cancel(owner: &WeakEntity<Gallery>, window: &mut Window, cx: &mut App) -> bool {
    let escape = gpui::KeyDownEvent {
        keystroke: gpui::Keystroke { key: "escape".into(), ..Default::default() },
        is_held: false,
    };
    owner.update(cx, |view, cx| {
        view.shortcut_recording = None;
        view.key_down(&escape, window, cx);
        cx.notify();
        // Defer removal to sync so the main window also releases the handle and restores focus.
        false
    }).unwrap_or(true)
}

impl Render for DialogWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            window.remove_window();
            return div();
        };
        // Only sync retires the host: a result may replace its configuration between renders.
        if !has_modal(owner.read(cx)) { return div(); }
        let title = dialog_title(owner.read(cx));
        if window.window_title() != title { window.set_window_title(title); }
        let palette = owner.read(cx).theme.palette();
        let close_owner = self.owner.clone();
        let close = move |_: &gpui::ClickEvent, window: &mut Window, app: &mut App| {
            if cancel(&close_owner, window, app) { window.remove_window(); }
        };
        div().relative().size_full().flex().flex_col().font_family(crate::JAPANESE_FONT)
            .bg(palette.window).text_color(palette.foreground)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let _ = view.owner.update(cx, |v, cx| v.key_down(event, window, cx));
            }))
            .child(dynamic_aero2_for_gpui::controls::toolbar(palette.theme())
                .h(px(28.)).pl(px(10.)).pr_0().text_size(px(12.)).border_b_1().border_color(palette.border)
                .child(div().flex_1().min_w_0().truncate().child(title)
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count >= 2 { window.zoom_window(); } else { window.start_window_move(); }
                    }))
                .child(crate::titlebar_button(crate::Icon::ClosePane, "閉じる", "dialog-close", 32., palette, close)))
            .child(div().relative().flex_1().min_h_0().min_w_0().overflow_hidden()
                .child(owner.update(cx, |view, cx| view.dialogs(palette, cx))))
            .child(resize_edges())
    }
}

pub(super) fn resize_edges() -> impl IntoElement {
    use gpui::ResizeEdge::*;
    let edge = |id, edge, cursor, width: f32, height: f32| {
        div().id(id).absolute().w(px(width)).h(px(height)).cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.start_window_resize(edge);
                cx.stop_propagation();
            })
    };
    if cfg!(target_os = "macos") { return div().absolute().size_0(); }
    div().absolute().inset_0().child(edge("resize-top", Top, gpui::CursorStyle::ResizeUpDown, 0., 5.).w_full().top_0().left_0())
        .child(edge("resize-bottom", Bottom, gpui::CursorStyle::ResizeUpDown, 0., 5.).w_full().bottom_0().left_0())
        .child(edge("resize-left", Left, gpui::CursorStyle::ResizeLeftRight, 5., 0.).h_full().top_0().left_0())
        .child(edge("resize-right", Right, gpui::CursorStyle::ResizeLeftRight, 5., 0.).h_full().top_0().right_0())
        .child(edge("resize-top-left", TopLeft, gpui::CursorStyle::ResizeUpLeftDownRight, 10., 10.).top_0().left_0())
        .child(edge("resize-top-right", TopRight, gpui::CursorStyle::ResizeUpRightDownLeft, 10., 10.).top_0().right_0())
        .child(edge("resize-bottom-left", BottomLeft, gpui::CursorStyle::ResizeUpRightDownLeft, 10., 10.).bottom_0().left_0())
        .child(edge("resize-bottom-right", BottomRight, gpui::CursorStyle::ResizeUpLeftDownRight, 10., 10.).bottom_0().right_0())
}
