use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Group {
    Zoom,
    Add,
    Display,
    Library,
    History,
    Edit,
    Navigate,
    Selection,
    Snap,
    FrameImage,
    Actions,
}

const DEFAULT: &[Group] = &[
    Group::Zoom, Group::Add, Group::Display, Group::Library, Group::History,
    Group::Edit, Group::Navigate, Group::Selection, Group::Snap, Group::FrameImage,
];

pub(super) fn timeline_toolbar(
    view: &Gallery,
    palette: Palette,
    width: f32,
    end: u64,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let mut bar = controls::toolbar(palette.theme()).id("timeline-toolbar")
        .h(px(26.)).gap(px(1.)).px(px(2.)).min_w_0().overflow_x_scroll().overflow_y_hidden().border_b_1()
        .border_color(palette.border);
    for group in view.inspector_profile().timeline.as_deref().unwrap_or(DEFAULT) {
        bar = match group {
            Group::Zoom => {
                let timeline_zoom = view.timeline_zoom;
                let zoom_changed = cx.listener(move |this, position: &f32, _, cx| {
                    zoom_timeline(this, timeline_zoom_from_position(*position), None, width, end);
                    cx.notify();
                });
                let zoom_slider_position = timeline_zoom_position(timeline_zoom);
                bar
                    .child(
                        div()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .flex_none()
                            .on_scroll_wheel(wheel::number(cx, "timeline-zoom", move |view, steps, _, cx| {
                                zoom_timeline(view, view.timeline_zoom * 1.125_f32.powf(steps), None, width, end);
                                cx.notify();
                            }))
                            .child(Icon::Zoom.view(palette.foreground))
                            .child(file_button(format!("{}%", zoom_label(timeline_zoom * 100.)), "timeline-zoom-reset", palette,
                                cx.listener(move |view, _, _, cx| {
                                    zoom_timeline(view, 1., None, width, end);
                                    cx.notify();
                                })).w(px(58.)).text_size(px(10.)))
                            .child(
                                controls::seek_slider("timeline-zoom-track", zoom_slider_position, 0.0064, palette.theme(), zoom_changed)
                                    .flex_basis(px(60.)).flex_none(),
                            )
                            .children([("全体", false), ("選択", true)].map(|(label, selection)| {
                                file_button(label, ("timeline-fit", selection as usize), palette,
                                    cx.listener(move |view, _, _, cx| {
                                        fit_timeline(view, selection, width, end);
                                        cx.notify();
                                    })).min_w_0().w(px(32.)).px_0().text_size(px(11.))
                            })),
                    )
                    .child(div().w(px(6.)))
            }
            Group::Add => {
                let add = cx.listener(|view, _, _, cx| add_text_clip(view, None, cx));
                bar
                    .child(tool_button(Icon::AddVoice, "ボイスを追加", "add-voice", palette, view.packages.enabled("dialogue") && view.packages.enabled("speech"),
                        cx.listener(|view, _, window, cx| add_voice(view, window, cx))))
                    .child(tool_button(Icon::AddText, "テキストを追加", "add-text-clip", palette, view.packages.enabled("text"), add))
                    .children([
                        (Icon::AddVideo, "add-video", "動画を追加", ClipKind::Video),
                        (Icon::AddAudio, "add-audio", "音声を追加", ClipKind::Audio),
                        (Icon::AddImage, "add-image", "画像を追加", ClipKind::Image),
                    ].map(|(glyph, id, title, kind)| {
                        tool_button(glyph, title, id, palette, view.packages.enabled("library"), cx.listener(move |view, _, _, cx| open_media_import(view, Some(kind), title, cx)))
                    }))
                    .child(tool_button(Icon::AddShape, "図形を追加", "add-shape-item", palette, view.packages.enabled("generators"), cx.listener(|view, _, _, cx| {
                        add_shape_clip(view, document::Shape::default().kind, None, cx);
                    })))
                    .children([
                        (Icon::AddPortrait, "add-portrait", "立ち絵を追加", document::PortraitRole::Base),
                        (Icon::AddExpression, "add-expression", "表情を追加", document::PortraitRole::Expression),
                    ].map(|(glyph, id, title, role)| {
                        tool_button(glyph, title, id, palette, view.packages.enabled("portrait"), cx.listener(move |view, _, window, cx| add_character_item(view, role, None, window, cx)))
                    }))
                    .children(control_items().map(|(glyph, id, name, item)| {
                        tool_button(glyph, name, id, palette, true, cx.listener(move |view, _, _, cx| {
                            add_control_clip(view, None, Some(item.clone()), name, cx);
                        }))
                    }))
                    .child(tool_button(Icon::Transition, "トランジションを追加", "add-transition-item", palette, view.packages.enabled("effects"), cx.listener(|view, _, _, cx| {
                        add_transition_clip(view, None, cx);
                    })))
                    .child(tool_button(Icon::Scene, "シーンを追加", "add-scene-item", palette, true, cx.listener(|view, _, window, cx| {
                        view.toggle_menu(EditorMenu::SceneSource { adding: true }, window, cx);
                    })))
            }
            Group::Display => {
                let guides: Rc<ButtonAction> = Rc::new(cx.listener(|view, _, _, cx| toggle_timeline_guides(view, cx)));
                bar
                    .child(editor_combo_trigger("timeline-waveform", "波形", palette.theme(),
                        matches!(view.open_menu, Some(EditorMenu::Waveform(_))), EditorMenu::Waveform, cx)
                        .h(px(22.)).w(px(40.)).min_w(px(40.)).text_size(px(10.)))
                    .child(controls::button_with_state("timeline-guides", "", palette.theme(), controls::ButtonState {
                            selected: view.project.grid.map_or(view.timeline_guides, |g| g.enabled), ..Default::default()
                        }).size(px(20.)).min_w(px(0.)).px_0().flex_shrink_0()
                        .child(Icon::Guides.view(palette.foreground))
                        .focusable().tab_stop(true)
                        .on_click(button_click_handler(guides.clone()))
                        .on_key_down(button_key_handler(guides))
                        .tooltip(move |_, app| app.new(|_| EditorTooltip {
                            text: "タイムラインの縦ガイドを切り替え".into(), theme: palette.theme(),
                        }).into()))
            }
            Group::Library => bar
                .child(tool_button(Icon::Template, "テンプレートを挿入", "insert-template", palette, view.packages.enabled("library"), cx.listener(|view, _, window, cx| template_actions::insert(view, window, cx))))
                .child(icon_combo_trigger("recent-media", Icon::Recent, palette,
                    matches!(view.open_menu, Some(EditorMenu::RecentMedia(_))), EditorMenu::RecentMedia, cx)
                    .h(px(22.)).w(px(38.)).min_w(px(38.)).text_size(px(12.))
                    .tooltip(move |_, app| app.new(|_| EditorTooltip { text: "最近使った素材".into(), theme: palette.theme() }).into())),
            Group::History => {
                let undo = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Undo, window, cx));
                let redo = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Redo, window, cx));
                bar
                    .child(tool_button(Icon::Undo, "元に戻す", "undo-edit", palette, view.history.can_undo(), undo))
                    .child(tool_button(Icon::Redo, "やり直す", "redo-edit", palette, view.history.can_redo(), redo))
            }
            Group::Edit => {
                let remove = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Delete, window, cx));
                let move_left = cx.listener(|this, _, _, cx| {
                    if move_selected(this, -1) { schedule_autosave(this, cx); }
                    cx.notify();
                });
                let move_right = cx.listener(|this, _, _, cx| {
                    if move_selected(this, 1) { schedule_autosave(this, cx); }
                    cx.notify();
                });
                let split_at_playhead = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Split { all_tracks: false }, window, cx));
                let trim_head = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::TrimHead, window, cx));
                let trim_shorter = cx.listener(|this, _, _, cx| trim_selected(this, -1, cx));
                let trim_longer = cx.listener(|this, _, _, cx| trim_selected(this, 1, cx));
                bar
                    .child(tool_button(Icon::Delete, "選択アイテムを削除", "delete-clip", palette, true, remove))
                    .child(tool_button(Icon::MoveLeft, "選択アイテムを左へ移動", "move-clip-left", palette, true, move_left))
                    .child(tool_button(Icon::MoveRight, "選択アイテムを右へ移動", "move-clip-right", palette, true, move_right))
                    .child(tool_button(Icon::Split, "再生位置で分割", "split-at-playhead", palette, true, split_at_playhead))
                    .child(tool_button(Icon::TrimHead, "先頭を再生位置までトリミング", "trim-head-to-playhead", palette, true, trim_head))
                    .child(tool_button(Icon::TrimShorter, "選択アイテムを短くする", "trim-clip-shorter", palette, true, trim_shorter))
                    .child(tool_button(Icon::TrimLonger, "選択アイテムを長くする", "trim-clip-longer", palette, true, trim_longer))
            }
            Group::Navigate => {
                let next_frame = cx.listener(|this, _, _, cx| {
                    set_playhead(this, this.project.current_frame.saturating_add(1), cx);
                });
                let pan = |direction: f64| cx.listener(move |view, _, _, cx| {
                    let shift = direction * 0.8 * f64::from(width) / f64::from(view.timeline_zoom);
                    view.set_timeline_start(timeline_offset(view.timeline_start(), shift, width, end, view.timeline_zoom));
                    cx.notify();
                });
                let pan_left = pan(-1.);
                let pan_right = pan(1.);
                bar
                    .child(tool_button(Icon::PanLeft, "タイムラインを左へ移動", "timeline-pan-left", palette, true, pan_left))
                    .child(tool_button(Icon::PanRight, "タイムラインを右へ移動", "timeline-pan-right", palette, true, pan_right))
                    .child(tool_button(Icon::StepForward, "次のフレームへ", "next-frame", palette, true, next_frame))
            }
            Group::Selection => bar
                .child(controls::toolbar_separator(palette.theme()))
                .children([
                    (Icon::SelectLeft, "select-left-items", "再生位置より左を選択 (Ctrl+Shift+←)", EditorCommand::SelectSide { right: false }),
                    (Icon::SelectRight, "select-right-items", "再生位置以降を選択 (Ctrl+Shift+→)", EditorCommand::SelectSide { right: true }),
                    (Icon::SelectAll, "select-all-items", "すべてのアイテムを選択 (Ctrl+A)", EditorCommand::SelectAll),
                ].map(|(glyph, id, text, command)| {
                    tool_button(glyph, text, id, palette, true, cx.listener(move |view, _, window, cx| {
                        run_editor_command(view, command, window, cx);
                    }))
                })),
            Group::Snap => {
                let timeline_snap = view.timeline_snap;
                bar
                    .child(file_button(if timeline_snap { "吸着 ON" } else { "吸着 OFF" }, "timeline-snap", palette,
                        cx.listener(|view, _, _, cx| {
                            view.timeline_snap = !view.timeline_snap;
                            save_workspace(view);
                            cx.notify();
                        })).min_w_0().px(px(3.)))
                    .child(file_button(format!("距離 {:.0}px", view.snap_distance), "timeline-snap-distance", palette,
                        cx.listener(|view, event: &gpui::ClickEvent, _, cx| {
                            view.snap_distance = adjust_snap_distance(view.snap_distance, event.modifiers().shift);
                            save_workspace(view);
                            cx.notify();
                        })).min_w_0().px(px(3.)).on_scroll_wheel(wheel::control(cx, "snap-distance", |view, steps, _, cx| {
                            view.snap_distance = (view.snap_distance + steps as f32).clamp(1., 4096.);
                            save_workspace(view);
                            cx.notify();
                        })))
                    .child(file_button(format!("範囲 {}L", view.layer_distance), "timeline-snap-layers", palette,
                        cx.listener(|view, event: &gpui::ClickEvent, _, cx| {
                            view.layer_distance = if event.modifiers().shift {
                                view.layer_distance.saturating_sub(1)
                            } else {
                                view.layer_distance.saturating_add(1)
                            };
                            save_workspace(view);
                            cx.notify();
                        })).min_w_0().px(px(3.)).on_scroll_wheel(wheel::control(cx, "snap-layers", |view, steps, _, cx| {
                            view.layer_distance = view.layer_distance.saturating_add_signed(steps);
                            save_workspace(view);
                            cx.notify();
                        })))
            }
            Group::FrameImage => {
                let frame_image_menu_open = matches!(view.open_menu, Some(EditorMenu::FrameImage(_)));
                bar
                    .when(view.packages.enabled("publish"), |row| row.child(editor_combo_trigger("timeline-frame-image", "画像", palette.theme(), frame_image_menu_open, EditorMenu::FrameImage, cx)
                        .h(px(22.)).w(px(49.)).min_w(px(49.)).text_size(px(11.))))
            }
            Group::Actions => bar.children(profile_ui::action_buttons(view, "timeline", palette, cx)),
        };
    }
    bar
}
