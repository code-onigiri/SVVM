use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Group {
    Playback,
    Speed,
    Repeat,
    ControlPoints,
    Backward,
    Zoom,
    Seek,
    Forward,
    Volume,
    Meter,
    Actions,
}

const DEFAULT: &[Group] = &[
    Group::Playback, Group::Speed, Group::Repeat, Group::ControlPoints, Group::Backward,
    Group::Zoom, Group::Seek, Group::Forward, Group::Volume, Group::Meter,
];

pub(super) fn playback_bar(
    view: &Gallery,
    canvas_zoom: f32,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let mut bar = controls::toolbar(palette.theme()).min_h(px(23.)).h(px(23.)).gap_0().px(px(1.))
        .min_w(px(600.));
    for group in view.inspector_profile().preview.as_deref().unwrap_or(DEFAULT) {
        bar = match group {
            Group::Playback => bar
                .child(icons::button(
                    if view.is_playing { Icon::Pause } else { Icon::Play },
                    if view.is_playing { "一時停止" } else { "再生" },
                    "preview-play", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::PlayPause, window, cx)),
                ))
                .child(icons::button(
                    Icon::Stop, "再生を停止", "preview-stop", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::StopPlayback, window, cx)),
                )),
            Group::Speed => {
                let speed = view.preview_speed;
                let open = matches!(view.open_menu, Some(EditorMenu::PreviewSpeed(_)));
                bar.child(editor_combo_trigger("preview-speed", speed_label(speed), palette.theme(), open, EditorMenu::PreviewSpeed, cx)
                    .on_scroll_wheel(wheel::control(cx, "preview-speed-wheel", |view, delta, _, cx| {
                        let rates = playback_clock::PREVIEW_SPEEDS;
                        let index = rates.iter().position(|&(rate, _)| rate == view.preview_speed).unwrap_or(0);
                        let next = rates[index.saturating_add_signed(delta as isize).min(rates.len() - 1)].0;
                        set_preview_speed(view, next, cx);
                    }))
                    .w(px(52.)).min_w(px(0.)).h(px(20.)).text_size(px(10.))
                    .when(speed != 100, |button| button.text_color(gpui::rgb(if palette.is_dark { 0xff7777 } else { 0xb71c1c })).font_weight(gpui::FontWeight::BOLD)))
            }
            Group::Repeat => {
                let repeat: Rc<ButtonAction> = Rc::new(cx.listener(|view, _, window, cx| {
                    run_editor_command(view, EditorCommand::ToggleRepeat, window, cx);
                }));
                bar.child(controls::button_with_state("preview-repeat", "", palette.theme(),
                    controls::ButtonState { selected: view.repeat_preview, ..Default::default() })
                    .child(Icon::Repeat.view(palette.foreground))
                    .w(px(21.)).min_w(px(0.)).h(px(20.)).px(px(0.)).text_size(px(10.))
                    .focusable().tab_stop(true)
                    .focus(|style| style.border_dashed().border_color(palette.foreground))
                    .on_click(button_click_handler(repeat.clone()))
                    .on_key_down(button_key_handler(repeat))
                    .tooltip(move |_, app| app.new(|_| EditorTooltip {
                        text: "リピート再生：停止時に再生開始位置へ戻る".into(), theme: palette.theme(),
                    }).into()))
            }
            Group::ControlPoints => bar.child(icon_combo_trigger("preview-control-points", Icon::ControlPoints, palette,
                matches!(view.open_menu, Some(EditorMenu::ControlPoints(_))), EditorMenu::ControlPoints, cx)
                .w(px(32.)).min_w(px(0.)).h(px(20.)).text_size(px(11.))
                .tooltip({
                    let hint = if view.packages.enabled("workspace") { "制御点・構図ガイドの表示" } else { "制御点の表示" };
                    move |_, cx| cx.new(|_| EditorTooltip { text: hint.into(), theme: palette.theme() }).into()
                })),
            Group::Backward => bar
                .child(icons::button(
                    Icon::SeekStart, "先頭フレームへ", "preview-first-frame", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::SeekStart, window, cx)),
                ))
                .child(icons::button(
                    Icon::EditPointBackward, "前の編集点へ", "preview-rewind", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::SeekEditPoint { forward: false }, window, cx)),
                ))
                .child(icons::button(
                    Icon::StepBackward, "1フレーム戻る", "preview-previous-frame", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::StepFrame { forward: false }, window, cx)),
                )),
            Group::Zoom => bar
                .child(icons::button(Icon::ZoomOut, "プレビューを縮小", "preview-zoom-out", palette, cx.listener(|view, _, window, cx| {
                    run_editor_command(view, EditorCommand::PreviewZoom { factor: Some(0.8) }, window, cx);
                })))
                .child(preview_zoom_control(view, canvas_zoom, palette, cx))
                .child(icons::button(Icon::ZoomIn, "プレビューを拡大", "preview-zoom-in", palette, cx.listener(|view, _, window, cx| {
                    run_editor_command(view, EditorCommand::PreviewZoom { factor: Some(1.25) }, window, cx);
                })))
                .child(icons::button(Icon::Fit, "プレビューを画面に合わせる", "preview-zoom-fit", palette,
                    cx.listener(|view, _, window, cx| {
                        run_editor_command(view, EditorCommand::PreviewZoom { factor: None }, window, cx);
                    }))),
            Group::Seek => {
                let frame = view.project.current_frame;
                let end_frame = export_range::scene_frames(&view.project);
                bar.child(div().w(px(6.)))
                    .child(controls::seek_slider(
                        "preview-seek-track",
                        (frame as f64 / end_frame.max(1) as f64).clamp(0.0, 1.0) as f32,
                        1.0 / end_frame.max(1) as f32,
                        palette.theme(),
                        cx.listener(move |view, fraction: &f32, _, cx| {
                            // Pause on scrub so a drag doesn't restart FFplay for every pointer event.
                            if view.is_playing { toggle_playback(view, cx); }
                            set_playhead(view, (f64::from(*fraction) * end_frame as f64).round() as u64, cx);
                        }),
                    ).max_w(px(285.)).on_scroll_wheel(wheel::control(cx, "preview-seek-wheel", move |view, delta, window, cx| {
                        if view.is_playing { toggle_playback(view, cx); }
                        let frame = view.project.current_frame.saturating_add_signed(i64::from(delta)).min(end_frame);
                        set_playhead(view, frame, cx);
                        reveal_playhead(view, window);
                    })))
                    .child(div().w(px(5.)))
            }
            Group::Forward => bar
                .child(icons::button(
                    Icon::StepForward, "1フレーム進む", "preview-forward", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::StepFrame { forward: true }, window, cx)),
                ))
                .child(icons::button(
                    Icon::EditPointForward, "次の編集点へ", "preview-next-frame", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::SeekEditPoint { forward: true }, window, cx)),
                ))
                .child(icons::button(
                    Icon::SeekEnd, "末尾フレームへ", "preview-last-frame", palette,
                    cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::SeekEnd, window, cx)),
                )),
            Group::Volume => {
                let (volume, muted) = (view.preview_volume, view.preview_muted);
                bar.child(icons::button(
                    if muted || volume == 0 { Icon::Muted } else { Icon::Volume },
                    if volume == 0 { "音量が0です。スライダーで音量を上げてください" } else if muted { "ミュートを解除" } else { "音声をミュート" },
                    "preview-audio", palette,
                    cx.listener(|view, _, _, cx| {
                        if view.preview_volume != 0 {
                            view.preview_muted = !view.preview_muted;
                            view.preview_volume_update = None;
                            apply_preview_volume(view, cx);
                        }
                    }),
                ))
                .child(div().flex().flex_none().items_center()
                    .on_scroll_wheel(wheel::control(cx, "preview-volume-wheel", |view, delta, _, cx| {
                        let volume = i32::from(view.preview_volume).saturating_add(delta).clamp(0, 100);
                        set_preview_volume(view, volume as u8, cx);
                    }))
                    .child(div().w(px(55.)).pl(px(6.)).text_size(px(9.))
                        .text_color(if muted { palette.muted } else { palette.foreground })
                        .child(format!("{volume}.0 %")))
                    .child(controls::seek_slider("preview-volume", f32::from(volume) / 100., 0.01, palette.theme(),
                        cx.listener(|view, fraction: &f32, _, cx| {
                            set_preview_volume(view, (*fraction * 100.).round() as u8, cx);
                        }),
                    ).flex_basis(px(62.)).flex_none()))
            }
            Group::Meter => bar.child(meter_ui::render(view.audio_child.as_ref().map(|p| p.meter.levels).unwrap_or_default(), palette)),
            Group::Actions => bar.children(profile_ui::action_buttons(view, "preview", palette, cx)),
        };
    }
    div().id("preview-toolbar").flex().flex_shrink_0().min_w_0()
        .overflow_x_scroll().overflow_y_hidden().child(bar.flex_1())
}
