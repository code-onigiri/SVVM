use super::{Action, Preview};
use crate::{Palette, icons::{self, Icon}};
use gpui::{Context, IntoElement, div, prelude::*, px};
use dynamic_aero2_for_gpui::controls;

pub(super) fn context_menu(
    view: &Preview,
    position: gpui::Point<gpui::Pixels>,
    height: gpui::Pixels,
    palette: Palette,
    cx: &mut Context<Preview>,
) -> impl IntoElement {
    let theme = palette.theme();
    let actions = [
        (if view.playing { "一時停止" } else { "再生" }, Some("Space"), Action::Play, if view.playing { Icon::Pause } else { Icon::Play }),
        ("停止して先頭へ", None, Action::Stop, Icon::Stop),
        ("リピート再生", None, Action::Repeat, if view.repeat { Icon::Check } else { Icon::Repeat }),
        ("先頭フレームへ", Some("Home"), Action::Seek(0), Icon::SeekStart),
        ("前の編集点へ", Some("Ctrl+←"), Action::EditPoint(false), Icon::EditPointBackward),
        ("1フレーム戻る", Some("←"), Action::Step(false), Icon::StepBackward),
        ("1フレーム進む", Some("→"), Action::Step(true), Icon::StepForward),
        ("次の編集点へ", Some("Ctrl+→"), Action::EditPoint(true), Icon::EditPointForward),
        ("末尾フレームへ", Some("End"), Action::Seek(view.end), Icon::SeekEnd),
        ("プレビューを縮小", None, Action::Zoom(-1), Icon::ZoomOut),
        ("画面に合わせる", None, Action::Zoom(0), Icon::Fit),
        ("プレビューを拡大", None, Action::Zoom(1), Icon::ZoomIn),
        ("プレビューを遅くする", None, Action::Speed(-1), Icon::Slower),
        ("プレビューを速くする", None, Action::Speed(1), Icon::Faster),
        ("等速に戻す", None, Action::Speed(0), Icon::Recent),
        ("プレビューを再読み込み", Some("F5"), Action::Reload, Icon::Reload),
        ("現在のフレームをPNGで保存…", None, Action::SaveFrame, Icon::Save),
    ];
    use crate::MenuIcon;
    let mut menu = controls::menu_popup(theme).id("scene-preview-context-menu").w(px(260.))
        .max_h(height - px(12.)).overflow_y_scroll().track_focus(&view.menu_focus).tab_group();
    for (index, (label, shortcut, action, icon)) in actions.into_iter().enumerate() {
        if matches!(index, 3 | 9 | 15) { menu = menu.child(controls::menu_separator(theme)); }
        let run: std::rc::Rc<crate::ButtonAction> = std::rc::Rc::new(cx.listener(move |view, _, window, cx| {
            view.menu_position = None;
            window.focus(&view.focus);
            view.run(action, cx);
        }));
        menu = menu.child(controls::menu_command(label, label, false, shortcut, true, theme)
            .menu_icon(icon, theme, true)
            .when(index == 0, |row| row.track_focus(&view.first_action))
            .on_click(crate::button_click_handler(run.clone()))
            .on_key_down(crate::button_key_handler(run)));
    }
    let dismiss = |view: &mut Preview, _: &gpui::MouseDownEvent, window: &mut gpui::Window, cx: &mut Context<Preview>| {
        view.menu_position = None;
        window.focus(&view.focus);
        cx.stop_propagation();
        cx.notify();
    };
    div().absolute().inset_0()
        .child(div().absolute().inset_0().occlude()
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(dismiss))
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(dismiss)))
        .child(gpui::anchored().position(position).child(menu))
}

pub(super) fn bar(view: &Preview, palette: Palette, cx: &mut Context<Preview>) -> impl IntoElement {
    let theme = palette.theme();
    let playing = view.playing;
    let frame = view.frame;
    let end = view.end.max(1);
    let button = |id, icon, hint, action| {
        icons::button(icon, hint, id, palette, cx.listener(move |view, _, _, cx| view.run(action, cx)))
            .min_w(px(28.)).h(px(26.)).px(px(5.))
    };

    div().id("scene-preview-controls").flex().flex_shrink_0().min_w_0()
        .overflow_x_scroll().overflow_y_hidden()
        .child(div().flex().flex_shrink_0().items_center().gap(px(3.)).px(px(6.)).py(px(4.))
            .child(button("scene-preview-start", Icon::SeekStart, "先頭フレームへ", Action::Seek(0)))
            .child(button("scene-preview-edit-back", Icon::EditPointBackward, "前の編集点へ", Action::EditPoint(false)))
            .child(button("scene-preview-back", Icon::StepBackward, "1フレーム戻る", Action::Step(false)))
            .child(button("scene-preview-play", if playing { Icon::Pause } else { Icon::Play }, if playing { "一時停止" } else { "再生" }, Action::Play))
            .child(button("scene-preview-stop", Icon::Stop, "再生を停止", Action::Stop))
            .child(button("scene-preview-forward", Icon::StepForward, "1フレーム進む", Action::Step(true)))
            .child(button("scene-preview-edit-forward", Icon::EditPointForward, "次の編集点へ", Action::EditPoint(true)))
            .child(button("scene-preview-end", Icon::SeekEnd, "末尾フレームへ", Action::Seek(view.end)))
            .child(div().min_w(px(76.)).px(px(5.)).text_size(px(11.))
                .child(format!("{} / {}", frame, view.end)))
            .child(controls::seek_slider(
                "scene-preview-seek",
                (frame as f64 / end as f64).clamp(0.0, 1.0) as f32,
                1.0 / end as f32,
                theme,
                cx.listener(move |view, fraction: &f32, _, cx| {
                    view.run(Action::Seek((f64::from(*fraction) * end as f64).round() as u64), cx);
                }),
            ).on_scroll_wheel(cx.listener(move |view, event: &gpui::ScrollWheelEvent, window, cx| {
                let id = gpui::ElementId::Name("scene-preview-seek".into());
                let Some(steps) = view.steps.take(event, &id, window.window_handle().window_id()) else { return; };
                cx.stop_propagation();
                if steps != 0 {
                    view.run(Action::Seek(view.frame.saturating_add_signed(steps as i64).min(view.end)), cx);
                }
            })).w(px(120.)).flex_shrink_0())
            .child(button("scene-preview-zoom-out", Icon::ZoomOut, "プレビューを縮小", Action::Zoom(-1)))
            .child(div().min_w(px(42.)).text_size(px(11.)).child(format!("{:.0}%", view.zoom.unwrap_or(view.fit) * 100.))
                .on_scroll_wheel(cx.listener(|view, event: &gpui::ScrollWheelEvent, window, cx| {
                    let id = gpui::ElementId::Name("scene-preview-zoom".into());
                    let Some(steps) = view.steps.take(event, &id, window.window_handle().window_id()) else { return; };
                    cx.stop_propagation();
                    if steps != 0 { view.run(Action::Zoom(steps.clamp(-1, 1) as i8), cx); }
                })))
            .child(button("scene-preview-fit", Icon::Fit, "プレビューを画面に合わせる", Action::Zoom(0)))
            .child(button("scene-preview-zoom-in", Icon::ZoomIn, "プレビューを拡大", Action::Zoom(1)))
            .child(button("scene-preview-slower", Icon::Slower, "再生速度を下げる", Action::Speed(-1)))
            .child(div().min_w(px(42.)).text_size(px(11.)).child(format!("{}%", view.speed))
                .on_scroll_wheel(cx.listener(|view, event: &gpui::ScrollWheelEvent, window, cx| {
                    let id = gpui::ElementId::Name("scene-preview-speed".into());
                    let Some(steps) = view.steps.take(event, &id, window.window_handle().window_id()) else { return; };
                    cx.stop_propagation();
                    if steps != 0 { view.run(Action::Speed(steps.clamp(-1, 1) as i8), cx); }
                })))
            .child(button("scene-preview-faster", Icon::Faster, "再生速度を上げる", Action::Speed(1)))
            .child(button("scene-preview-reload", Icon::Reload, "プレビューを再読み込み (F5)", Action::Reload)))
}

pub(super) fn key(event: &gpui::KeyDownEvent) -> Option<Action> {
    let key = event.keystroke.key.as_str();
    let modifiers = event.keystroke.modifiers;
    Some(match key {
        "space" if !modifiers.control && !modifiers.alt => Action::Play,
        "f5" => Action::Reload,
        "left" if modifiers.control => Action::EditPoint(false),
        "right" if modifiers.control => Action::EditPoint(true),
        "left" => Action::Step(false),
        "right" => Action::Step(true),
        "home" => Action::Seek(0),
        "end" => Action::Seek(u64::MAX),
        _ => return None,
    })
}
