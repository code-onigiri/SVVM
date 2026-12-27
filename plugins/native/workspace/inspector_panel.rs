use super::*;

impl Gallery {
    pub(super) fn inspector_panel(&mut self, panel: gpui::Stateful<gpui::Div>, palette: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let inspector = self.panel_bounds[EditorPane::Inspector as usize];
        let right_panel_width = inspector.w;
        let selected = self.selected_clip;
        let selected_metrics = selected.and_then(|clip_id| {
            self.project
                .tracks
                .iter()
                .enumerate()
                .find_map(|(index, track)| {
                    track
                        .clips
                        .iter()
                        .find(|clip| clip.id == clip_id)
                        .map(|clip| (track.id, index, clip))
                })
        });
        let (selected_track_id, selected_layer_index) =
            selected_metrics.map_or((0, 0), |(track, index, _)| (track, index));
        let selected_item = selected_metrics.map(|(_, _, clip)| clip);
        let displayed_layer = selected_layer_index as u64;
        let displayed_length = if let Some(InspectorDragSession::Length { clip_id, current_duration, .. }) = self.inspector_drag
            && selected == Some(clip_id) {
            current_duration
        } else {
            selected_item.map_or(0, |clip| clip.duration_frames)
        };
        panel
                    .when(selected_item.is_none(), |panel| panel.child(
                        div().flex_1().flex().items_center().justify_center().px(px(8.))
                            .text_size(px(12.)).text_color(palette.muted)
                            .child("アイテムが選択されていません"),
                    ))
                    .when_some(selected_item, |panel, clip| {
                        let audio = self.packages.enabled("audio");
                        let composite = self.packages.enabled("composite");
                        let dialogue = self.packages.enabled("dialogue");
                        let effects = self.packages.enabled("effects");
                        let generators = self.packages.enabled("generators");
                        let motion = self.packages.enabled("motion");
                        let portraits = self.packages.enabled("portrait");
                        let speech = self.packages.enabled("speech");
                        let text = self.packages.enabled("text");
                        let edit_dialogue = dialogue && speech && text;
                        let linked_portrait = clip.single_dialogue && clip.portrait.is_some() && self.project.in_dialogue(clip);
                        if let Some(run) = clip_selection::portrait_run(&self.project, clip.id) {
                            let first = &run[0];
                            let last = &run[run.len() - 1];
                            let length = last.start_frame + last.duration_frames - first.start_frame;
                            return panel.child(div().id("portrait-properties").flex_1().min_h(px(0.))
                                .flex().flex_col().overflow_y_scroll()
                                .when(portraits, |panel| panel.child(inspector_section(self, "立ち絵", palette, cx, |cx| {
                                    let folder = first.source.as_deref().and_then(|p| Path::new(p).parent())
                                        .and_then(Path::file_name).unwrap_or_default().to_string_lossy();
                                    let visible = !first.hidden && self.project.tracks.iter().any(|track| track.visible
                                        && track.clips.iter().any(|c| c.id == first.id));
                                    let base = portrait_timeline::linked_base(&self.project, run);
                                    div().flex().flex_col()
                                        .child(inspector_row().child(timeline_item_label(&self.project, first)))
                                        .child(inspector_row().child(format!("素材フォルダー：{folder}")))
                                        .child(inspector_row().child(format!("開始：{}　長さ：{} フレーム", first.start_frame, length)))
                                        .when_some(base.filter(|_| visible),
                                            |rows, (layer, id)| rows.child(file_button("連動中の立ち絵を選択", "select-active-portrait", palette,
                                                cx.listener(move |view, _, window, cx| {
                                                    select_only(view, Some(id));
                                                    view.reveal_layer(layer);
                                                    window.focus(&view.focus_handle);
                                                    cx.notify();
                                                }))))
                                        .when(dialogue && regenerate::editor_pair(&self.project, clip).is_some(), |rows| rows
                                            .when(visible && base.is_none() && !first.manual_pose, |rows| rows
                                                .child(file_button("セリフをまたぐ立ち絵を作成", "create-continuous-portrait", palette,
                                                    cx.listener(|view, _, window, cx| create_portrait(view, false, window, cx))))
                                                .child(file_button("このセリフだけの立ち絵を作成", "create-line-portrait", palette,
                                                    cx.listener(|view, _, window, cx| create_portrait(view, true, window, cx)))))
                                            .when(edit_dialogue, |rows| rows.child(file_button("セリフを編集…", "edit-linked-dialogue", palette,
                                                cx.listener(|view, _, window, cx| focus_item_text_edit(view, window, cx)))))
                                            .child(file_button("このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                                cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))))
                                        .child(file_button("グループを解除して各コマを編集", "ungroup-portrait", palette,
                                            cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::Ungroup, window, cx))))
                                })))
                                .when(!clip.preview_locked, |panel| panel.child(inspector_section(self, "描画", palette, cx, |cx| {
                                    let mut rows = div().flex().flex_col();
                                    for (name, property, min, max, unit) in self.inspector_transforms() {
                                        let value = property.value(self);
                                        rows = rows.child(transform_controls(self, clip.id, name, property, value, min, max, unit, palette, cx));
                                    }
                                    rows.when(audio, |rows| rows.child(NumberField::FadeIn.row(self, clip, palette, cx))
                                        .child(NumberField::FadeOut.row(self, clip, palette, cx)))
                                        .when(composite, |rows| rows.child(blend_row(self, clip, palette, cx))
                                            .child(inspector_row().child(depth_order_cell(clip, palette, cx))))
                                        .child(inspector_row()
                                        .when(composite, |row| row.child(inspector_toggle_cell("clip-flip-horizontal", "左右反転", clip.flip_horizontal, 68.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_flip_horizontal(view, cx))))))
                                        .child(inspector_toggle_cell("clip-hidden", "非表示", clip.hidden, 64.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_hidden(view, cx))))))
                                    .when(composite, |rows| rows.child(inspector_row()
                                        .child(inspector_toggle_cell("clip-clipping", "クリッピング", clip.clipping, 68.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_clipping(view, cx)))))
                                        .child(inspector_toggle_cell("clip-front", "手前に表示", clip.always_on_top, 68.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_front(view, cx))))))
                                    .child(file_button("同じレイヤー・フォルダーの画像に位置と拡大率を反映", "layer-image-placement", palette,
                                        cx.listener(|view, _, _, cx| apply_appearance(view, false, cx)))))
                                }))
                                .when(effects, |panel| panel.child(inspector_section(self, "映像エフェクト", palette, cx,
                                    |cx| effect_editor::property(self, clip, false, palette, cx)))))
                                .when(clip.preview_locked, |panel| panel.child(file_button(
                                    "プレビュー操作のロックを解除", "unlock-portrait", palette,
                                    cx.listener(|view, _, _, cx| set_preview_lock(view, true, Some(false), cx))))));
                        }
                        let drawing = clip.transition.is_none() && !matches!(clip.kind, ClipKind::Audio) && !clip.is_expression();
                        let sound = audio && (clip.supports_echo() || (clip.transition.is_none() && matches!(clip.kind, ClipKind::Audio | ClipKind::Video)));
                        let media = if matches!(clip.kind, ClipKind::Text) { "文字" } else { "素材" };
                        let tabs = [
                            ("基本", true), ("描画", drawing), ("3D", composite && preview_position::supports_viewport(self)),
                            (media, clip.transition.is_none() && (if clip.layer_item.is_some() { composite }
                                else if matches!(clip.kind, ClipKind::Text) { text } else { generators || clip.shape.is_none() })),
                            ("音声", sound), ("効果", effects && (!matches!(clip.kind, ClipKind::Audio) || clip.supports_audio_effects())),
                            ("すべて", true),
                        ];
                        let tab = tabs.iter().position(|&(label, show)| show && self.inspector_tab == label).unwrap_or(0);
                        let active = tabs[tab].0;
                        let show = |label: &str| active == "すべて" || active == label;
                        let mut bar = div().flex().flex_wrap().flex_none().gap(px(2.)).p(px(3.));
                        for (i, (label, available)) in tabs.into_iter().enumerate() {
                            if !available { continue; }
                            bar = bar.child(file_button(label, ("property-tab", i), palette,
                                cx.listener(move |view, _, _, cx| {
                                    view.inspector_tab = label;
                                    cx.notify();
                                })).when(label == active, |b| b.bg(palette.pressed)).px(px(6.)).h(px(22.)));
                        }
                        let general = show("基本").then(|| inspector_section(self, "全般", palette, cx, |cx| {
                            div().flex().flex_col()
                                .child(inspector_frame_row(self, clip, right_panel_width, inspector.x, palette, cx))
                                .child(inspector_layer_row(self, displayed_layer, right_panel_width, inspector.x, palette, cx))
                                .child(inspector_length_row(self, displayed_length, selected_track_id, selected,
                                    right_panel_width, inspector.x, palette, cx))
                                .when(dialogue, |rows| rows.child(anchors::row(clip, palette, cx)))
                                .child(item_color_property(self, clip, palette, cx))
                                .child(item_text_property(self, ItemText::Remark, palette, cx))
                                        .child(inspector_row()
                                            .child(inspector_toggle_cell("preview-item-lock", "ロック", clip.preview_locked, 64.,
                                        palette, Rc::new(cx.listener(|view, _, _, cx| toggle_preview_lock(view, false, cx)))))
                                    .child(inspector_toggle_cell("clip-hidden", "非表示", clip.hidden, 64.,
                                        palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_hidden(view, cx))))))
                                .when(audio && clip.has_waveform_source(), |group| group.child(inspector_clip_toggle(
                                    "clip-waveform", "波形を表示", clip.waveform_enabled, palette,
                                    Rc::new(cx.listener(|view, _, _, cx| toggle_clip_waveform(view, cx))),
                                )))
                        }));
                        panel.child(bar).child(div().id(("inspector-properties", tab)).flex_1().min_h(px(0.))
                            .flex().flex_col().overflow_y_scroll().pb(px(8.))
                            .children(general)
                            .when(show("3D") && composite && preview_position::supports_viewport(self), |items| {
                                items.child(inspector_section(self, "3Dモデル", palette, cx, |cx| {
                                    let mut rows = div().flex().flex_col();
                                    let shape = clip.ymmp_opaque.as_ref().and_then(|data| data.shape.as_ref());
                                    let material = shape.is_some_and(|s| s.shape_type2.contains("D3DPrimitive")
                                        || s.shape_parameter["OverrideMaterial"] == true);
                                    for (key, label, min, max, unit) in [
                                        ("LocalRotX", "回転 X", -180., 180., "°"),
                                        ("LocalRotY", "回転 Y", -180., 180., "°"),
                                        ("LocalRotZ", "回転 Z", -180., 180., "°"),
                                        ("ModelScale", "モデル倍率", 0., 300., "%"),
                                        ("ScaleX", "倍率 X", 0., 200., "%"),
                                        ("ScaleY", "倍率 Y", 0., 200., "%"),
                                        ("ScaleZ", "倍率 Z", 0., 200., "%"),
                                        ("Metallic", "金属度", 0., 1., ""),
                                        ("Roughness", "粗さ", 0.04, 1., ""),
                                    ] {
                                        if !material && matches!(key, "Metallic" | "Roughness") { continue; }
                                        let target = NumberTarget::Mesh(key);
                                        let row = inspector_row()
                                            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child(label))
                                            .child(div().w(px(12.)));
                                        let Some(saved) = target.current_value(self, clip, self.project.current_frame) else {
                                            rows = rows.child(row.child("移動方法が未対応"));
                                            continue;
                                        };
                                        let value = target.display_value(self, clip.id, saved);
                                        rows = rows.child(row
                                            .child(number_input(self, clip.id, target, key, value, format!("{value:.2}{unit}"), 2, palette, cx))
                                            .child(div().w(px(6.)))
                                            .child(target.slider(self, clip.id, (key, clip.id as usize), saved, min, max, 2, palette, cx)));
                                    }
                                    rows
                                }))
                            })
                            .when(show(media) && portraits && matches!(clip.kind, ClipKind::Image) && clip.source.is_some()
                                && !regenerate::generated_pose(clip), |items| {
                                items.child(inspector_section(self, "立ち絵", palette, cx, |cx| {
                                    let portrait = clip.portrait.as_ref();
                                    if linked_portrait {
                                        return div().flex().flex_col()
                                            .child(inspector_row().child(format!("{}（セリフに連動）", clip.name)))
                                            .when(dialogue && regenerate::editor_pair(&self.project, clip).is_some(), |rows| rows
                                                .when(edit_dialogue, |rows| rows.child(file_button("セリフを編集…", "edit-linked-dialogue", palette,
                                                    cx.listener(|view, _, window, cx| focus_item_text_edit(view, window, cx)))))
                                                .child(file_button("このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                                    cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))));
                                    }
                                    div().flex().flex_col()
                                        .child(inspector_row()
                                            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("キャラクター"))
                                            .child(div().w(px(12.)))
                                            .child(editor_combo_trigger("portrait-character-select",
                                                portrait.map_or("指定なし（画像）", |p| p.character.as_str()).to_owned(),
                                                palette.theme(), matches!(self.open_menu, Some(EditorMenu::PortraitCharacter(_))),
                                                EditorMenu::PortraitCharacter, cx).flex_1().min_w_0().h(px(22.)).text_size(px(11.))))
                                        .when_some(portrait, |rows, _| rows.child(inspector_row().child(inspector_toggle_cell(
                                            "portrait-expression", "表情アイテムとして使用", clip.is_expression(), 144.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| {
                                                let Some(mut p) = selected_clip_in_project(view).and_then(|(_, c)| c.portrait.clone()) else { return };
                                                p.role = match p.role {
                                                    document::PortraitRole::Base => document::PortraitRole::Expression,
                                                    document::PortraitRole::Expression => document::PortraitRole::Base,
                                                };
                                                p.hide_when_no_speech = false;
                                                set_portrait(view, Some(p), cx);
                                            })),
                                        ))))
                                        .when(motion && portrait.is_some() && !clip.is_expression() && !clip.preview_locked && !clip.manual_pose, |rows| {
                                            rows.when(dialogue && clip.position_y_keyframes.is_empty(), |rows| rows.child(file_button("発話バウンスを追加", "speech-bounce", palette,
                                                cx.listener(|view, _, _, cx| script_list::bounce(view, cx)))))
                                                .when(clip.scale_keyframes.is_empty(), |rows| rows.child(file_button("呼吸モーションを追加", "idle-breath", palette,
                                                    cx.listener(|view, _, _, cx| add_acting(view, portrait_timeline::breathing, cx)))))
                                                .when(clip.position_x_keyframes.is_empty(), |rows| rows.child(file_button("話者へ身を寄せる", "listener-gaze", palette,
                                                    cx.listener(|view, _, _, cx| add_acting(view, portrait_timeline::gaze, cx)))))
                                        })
                                        .when_some(portrait.filter(|_| !clip.is_expression()), |rows, p| rows.child(inspector_row().child(inspector_toggle_cell(
                                            "portrait-speaking-only", "話している時のみ表示", p.hide_when_no_speech, 144.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| {
                                                let Some(mut p) = selected_clip_in_project(view).and_then(|(_, c)| c.portrait.clone()) else { return };
                                                p.hide_when_no_speech = !p.hide_when_no_speech;
                                                set_portrait(view, Some(p), cx);
                                            })),
                                        ))))
                                }))
                            })
                            .when_some(clip.layer_item.as_ref().filter(|item| show(media) && composite && (effects || !matches!(item, LayerItem::Effect { .. }))), |items, item| {
                                items.child(layer_settings(self, clip, item, palette, cx))
                            })
                            .when(show("効果") && effects && clip.transition.is_some(), |items| {
                                items.child(transition_settings(self, clip, palette, cx))
                                    .child(effect_editor::transition_property(self, clip, palette, cx))
                            })
                            .when(show("描画") && drawing, |items| {
                                items.child(inspector_section(self, "描画", palette, cx, |cx| {
                                    let clip_id = clip.id;
                                    let mut rows = profile_ui::action_rows(self, palette, cx);
                                    if motion && self.inspector_key_controls() && clip.animation_frames().next().is_some() {
                                        rows = rows.child(inspector_row().gap(px(6.))
                                            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("キー移動"))
                                            .child(key_navigation(clip, clip.animation_frames(),
                                                self.project.current_frame, "clip", palette, cx)));
                                    }
                                    for (label, property, min, max, unit) in self.inspector_transforms() {
                                        let value = property.value(self);
                                        let model = property.model_property();
                                        rows = rows.child(property_row(self, clip_id, label, property, value, min, max, unit,
                                            palette, clip.keyframes(model), cx));
                                    }
                                    if generators && clip.supports_stroke() {
                                        let property = Property::StrokeThickness;
                                        rows = rows.child(property_row(self, clip_id, "輪郭線の太さ", property,
                                            property.value(self), 0., 100., "px", palette, &clip.stroke_keyframes, cx));
                                    }
                                    if generators && clip.supports_line() {
                                        for (label, property, min, max, unit, keys) in [
                                            ("線の長さ", Property::LineLengthRate, 0., 100., "%", &clip.line_length_rate_keyframes),
                                            ("オフセット", Property::LineDashOffset, -100., 100., "%", &clip.line_dash_offset_keyframes),
                                            ("線の太さ", Property::LineThickness, 0., 100., "px", &clip.line_thickness_keyframes),
                                        ] {
                                            rows = rows.child(property_row(self, clip_id, label, property,
                                                property.value(self), min, max, unit, palette, keys, cx));
                                        }
                                    }
                                    if generators && clip.supports_dimensions() {
                                        for (name, property) in [
                                            ("幅", Property::ShapeWidth),
                                            ("高さ", Property::ShapeHeight),
                                        ] {
                                            let keys = clip.keyframes(property.model_property());
                                            rows = rows.child(property_row(self, clip_id, name, property,
                                                property.value(self), 0., 500., "px", palette, keys, cx));
                                        }
                                    }
                                    if generators && clip.supports_round() {
                                        let property = Property::ShapeRound;
                                        rows = rows.child(property_row(self, clip_id, "角丸半径", property,
                                            property.value(self), 0., 50., "px", palette, &clip.round_keyframes, cx));
                                    }
                                    if generators && clip.supports_dent() {
                                        let property = Property::Dent;
                                        let maximum = *clip.property_range(TransformProperty::Dent).end();
                                        rows = rows.child(property_row(self, clip_id, "へこみ", property,
                                            property.value(self), 0., maximum, "%", palette, &clip.dent_keyframes, cx));
                                    }
                                    if generators && clip.supports_superformula() {
                                        for (name, property) in [("頂点数", Property::SuperformulaM), ("丸み", Property::SuperformulaN)] {
                                            rows = rows.child(property_row(self, clip_id, name, property,
                                                property.value(self), 0., 5., "", palette,
                                                clip.keyframes(property.model_property()), cx));
                                        }
                                    }
                                    if generators && clip.supports_fan() {
                                        for (name, property, min, max, unit) in [
                                            ("中心角", Property::CenterAngle, 0., 360., "°"),
                                            ("中心角基準", Property::CenterAngleBase, -100., 100., "%"),
                                        ] {
                                            rows = rows.child(property_row(self, clip_id, name, property,
                                                property.value(self), min, max, unit, palette,
                                                clip.keyframes(property.model_property()), cx));
                                        }
                                    }
                                    rows.when(audio, |rows| rows.child(NumberField::FadeIn.row(self, clip, palette, cx))
                                        .child(NumberField::FadeOut.row(self, clip, palette, cx)))
                                        .when(composite, |rows| rows.child(blend_row(self, clip, palette, cx))
                                        .child(inspector_row()
                                            .child(inspector_toggle_cell("clip-flip-horizontal", "左右反転", clip.flip_horizontal, 68.,
                                                palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_flip_horizontal(view, cx)))))
                                            .child(inspector_toggle_cell("clip-clipping", "クリッピング", clip.clipping, 68.,
                                                palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_clipping(view, cx))))))
                                        .child(inspector_row()
                                            .child(depth_order_cell(clip, palette, cx))
                                            .child(inspector_toggle_cell("clip-front", "手前に表示", clip.always_on_top, 68.,
                                                palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_front(view, cx)))))))
                                }))
                            })
                            .when(show("音声") && audio && clip.transition.is_none() && matches!(clip.kind, ClipKind::Audio | ClipKind::Video), |items| {
                                items.child(inspector_section(self, "音声", palette, cx, |cx| {
                                    let volume = Property::Volume;
                                    let pan = Property::Pan;
                                    let frames = clip.keyframes(TransformProperty::Volume).iter()
                                        .chain(clip.keyframes(TransformProperty::Pan))
                                        .map(|key| key.frame);
                                    let mut rows = div().flex().flex_col();
                                    if motion && self.inspector_key_controls() && frames.clone().next().is_some() {
                                        rows = rows.child(inspector_row().gap(px(6.))
                                            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("キー移動"))
                                            .child(key_navigation(clip, frames, self.project.current_frame, "audio-clip", palette, cx)));
                                    }
                                    rows.child(property_row(self, clip.id, "音量", volume, volume.value(self),
                                        0., 10000., "%", palette, clip.keyframes(TransformProperty::Volume), cx))
                                        .child(property_row(self, clip.id, "左右バランス", pan, pan.value(self),
                                            -100., 100., "", palette, clip.keyframes(TransformProperty::Pan), cx))
                                        .when(matches!(clip.kind, ClipKind::Audio), |rows| rows
                                            .child(NumberField::FadeIn.row(self, clip, palette, cx))
                                            .child(NumberField::FadeOut.row(self, clip, palette, cx)))
                                }))
                            })
                            .when(show("音声") && audio && clip.supports_echo(), |items| {
                                items.child(inspector_section(self, "エコー", palette, cx, |cx| {
                                    div().flex().flex_col()
                                        .child(inspector_row()
                                            .child(inspector_toggle_cell("clip-echo-enabled", "有効",
                                                clip.echo.enabled, 64., palette,
                                                Rc::new(cx.listener(|view, _, _, cx| toggle_clip_echo(view, cx))))))
                                        .child(NumberField::EchoInterval.row(self, clip, palette, cx))
                                        .child(NumberField::EchoAttenuation.row(self, clip, palette, cx))
                                }))
                            })
                            .when(show(media) && clip.transition.is_none() && clip.layer_item.is_none() && !matches!(clip.kind, ClipKind::Text)
                                && (generators || clip.shape.is_none()), |items| {
                                let title = match clip.kind {
                                    ClipKind::Image if clip.shape.is_some() => "図形",
                                    ClipKind::Image => "画像",
                                    ClipKind::Video if clip.scene_ref.is_some() => "シーン",
                                    ClipKind::Video => "動画",
                                    ClipKind::Audio => "音声ファイル",
                                    ClipKind::Text => unreachable!(),
                                };
                                items.child(inspector_section(self, title, palette, cx, |cx| div().flex().flex_col()
                                    .when_some(clip.scene_ref, |rows, index| rows.child(inspector_referenced_scene(&self.project, index, palette, cx)))
                                    .when(dialogue && clip.voice.is_some() && clip.group_id.is_none(), |rows| rows.child(file_button(
                                        "同じ範囲の字幕・立ち絵とまとめる", "link-dialogue", palette,
                                        cx.listener(|view, _, _, cx| link_selected_dialogue(view, cx)))))
                                    .when(edit_dialogue && (clip.voice.is_some() || regenerate::generated_pose(clip))
                                        && regenerate::editor_pair(&self.project, clip).is_some(), |rows| rows
                                        .when(clip.voice.is_some(), |rows| rows.child(item_text_property(self, ItemText::Caption, palette, cx)))
                                        .child(file_button("セリフを編集…", "edit-linked-dialogue", palette,
                                            cx.listener(|view, _, window, cx| focus_item_text_edit(view, window, cx)))))
                                    .when(dialogue && clip.voice.is_some(), |rows| {
                                        let Some((_, caption)) = regenerate::editor_pair(&self.project, clip) else { return rows };
                                        let (id, visible) = (caption.id, !caption.hidden);
                                        let rows = rows.when(edit_dialogue, |rows| rows.child(file_button("字幕と辞書から音声を再生成", "regenerate-from-caption", palette,
                                            cx.listener(|view, _, window, cx| {
                                                begin_item_text_edit(view, ItemText::Caption, window, cx);
                                                if reset_dialogue_reading(view, window, cx) {
                                                    dialogue::regenerate_caption(view, window, cx);
                                                }
                                            }))))
                                            .child(inspector_row().child(inspector_toggle_cell(
                                            "voice-caption-visible", "字幕を表示", visible, INSPECTOR_LABEL_WIDTH, palette,
                                            Rc::new(cx.listener(move |view, _, _, cx| set_item_hidden(view, id, visible, false, cx))))))
                                            .when(text && visible, |rows| rows.child(file_button("字幕をテキストに分離", "separate-voice-caption", palette,
                                                cx.listener(|view, _, window, cx| dialogue::separate(view, window, cx)))));
                                        if !self.compact_dialogue && !self.auto_portrait { return rows; }
                                        let pose = self.project.tracks.iter().flat_map(|track| &track.clips)
                                            .find(|p| p.group_id == clip.group_id && regenerate::generated_pose(p));
                                        rows.children([("字幕を選択", self.compact_dialogue.then_some(caption)), ("口パクを選択", pose)].into_iter()
                                            .filter_map(|(label, target)| {
                                                let id = target?.id;
                                                Some(file_button(label, label, palette, cx.listener(move |view, _, window, cx| {
                                                    select_only(view, Some(id));
                                                    view.reveal_selected_layer();
                                                    window.focus(&view.focus_handle);
                                                    cx.notify();
                                                })))
                                            }))
                                    })
                                    .when(dialogue && portraits && clip.voice.is_some(), |rows| {
                                        let id = clip.id;
                                        let path = clip.voice_face.as_ref().and_then(|f| f.source.as_deref());
                                        let label = path.and_then(|p| Path::new(p).file_name()).map_or_else(|| "標準".into(), |s| s.to_string_lossy().into_owned());
                                        rows.child(inspector_row().gap(px(4.))
                                            .child("表情")
                                            .child(controls::text_box(label, palette.theme()).flex_1().min_w_0().overflow_hidden())
                                            .when(!clip.preview_locked, |row| row
                                                .child(file_button("参照…", "voice-face-source", palette, cx.listener(move |view, _, window, cx| dialogue::choose_face(view, id, window, cx))))
                                                .when(path.is_some(), |row| row.child(file_button("解除", "voice-clear-face", palette,
                                                    cx.listener(move |view, _, window, cx| dialogue::set_face(view, id, None, window, cx)))))))
                                            .when(effects && !clip.preview_locked, |rows| rows.child(file_button(
                                                format!("表情エフェクト（{}）…", clip.voice_face.as_ref().map_or(0, |f| f.effects.len())),
                                                "voice-face-effects", palette, cx.listener(|view, _, window, cx|
                                                    effect_editor::open(view, effect_editor::Target::VoiceFace, window, cx)))))
                                            .child(file_button("表情アイテムを作成", "voice-create-face", palette,
                                                cx.listener(|view, _, window, cx| dialogue::create_faces(view, window, cx))))
                                    })
                                    .when(dialogue && speech && clip.voice.is_some(), |rows| {
                                        rows.child(file_button("キャラクターの既定値に反映…", "voice-to-character", palette,
                                                cx.listener(|view, _, window, cx| character_editor::from_voice(view, window, cx))))
                                            .when_some(clip.voice.as_ref().and_then(|line| self.project.voice_characters.get(&line.character))
                                                .and_then(|profile| profile.defaults()).filter(|_| !clip.preview_locked), |rows, defaults| {
                                                rows.children(dialogue::RESTORE.into_iter().filter(|(_, part)| defaults.has(*part) && match part {
                                                    crate::voice_defaults::Part::Audio => audio && effects,
                                                    crate::voice_defaults::Part::Caption => text,
                                                    crate::voice_defaults::Part::Face => portraits && effects,
                                                })
                                                    .map(|(label, part)| file_button(label, label, palette, cx.listener(move |view, _, window, cx|
                                                        dialogue::restore(view, part, window, cx)))))
                                            })
                                    })
                                    .when(self.packages.enabled("library") && clip.shape.is_none() && clip.scene_ref.is_none() && !linked_portrait,
                                        |rows| rows.child(inspector_source(self, clip, palette, cx)))
                                    .when(composite && matches!(clip.kind, ClipKind::Image) && clip.source.is_some() && !clip.is_expression()
                                        && !linked_portrait, |rows| rows
                                        .when(dialogue && portraits && self.project.in_dialogue(clip), |rows| rows
                                            .child(file_button("このセリフの立ち絵に位置と拡大率を反映", "dialogue-image-placement", palette,
                                                cx.listener(|view, _, _, cx| apply_appearance(view, true, cx))))
                                            .when(regenerate::portrait_voice_id(&self.project, clip).is_some(), |rows| rows.child(file_button(
                                                "このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                                cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx))))))
                                        .child(file_button("同じレイヤー・フォルダーの画像に位置と拡大率を反映", "layer-image-placement", palette,
                                            cx.listener(|view, _, _, cx| apply_appearance(view, false, cx)))))
                                    .when(dialogue && portraits && matches!(clip.kind, ClipKind::Audio) && regenerate::portrait_voice_id(&self.project, clip).is_some(), |rows| rows
                                        .child(file_button("このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                            cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))))
                                    .when(generators, |rows| rows.child(shape_editor::property(self, palette, cx)))
                                    .child(playback_editor::property(self, palette, cx))))
                            })
                            .when(show(media) && text && clip.transition.is_none() && matches!(clip.kind, ClipKind::Text), |items| {
                                if let Some(timer) = clip.timer {
                                    return items.child(inspector_section(self, "タイマー", palette, cx, |cx| {
                                        let frame = self.project.current_frame.saturating_sub(clip.start_frame).min(clip.duration_frames - 1);
                                        let fps = self.project.frame_rate_num as f64 / self.project.frame_rate_den as f64;
                                        div().flex().flex_col()
                                            .child(inspector_row()
                                                .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("表示形式"))
                                                .child(div().w(px(12.)))
                                                .child(editor_combo_trigger("timer-format", timer.format.label(), palette.theme(),
                                                    matches!(self.open_menu, Some(EditorMenu::TimerFormat(_))), EditorMenu::TimerFormat, cx)
                                                    .flex_1().min_w_0().h(px(22.)).text_size(px(11.))))
                                            .child(inspector_row().child(inspector_toggle_cell("timer-direction", "カウントダウン",
                                                timer.count_down, INSPECTOR_LABEL_WIDTH, palette, Rc::new(cx.listener(|view, _, _, cx| {
                                                    edit_timer(view, cx, |timer| timer.count_down = !timer.count_down);
                                                })))))
                                            .child(NumberField::TimerOffset.row(self, clip, palette, cx))
                                            .child(NumberField::TimerRate.row(self, clip, palette, cx))
                                            .child(inspector_row().justify_center().child(timer.text(frame, clip.duration_frames, fps)))
                                            .child(caption_style::property(self, palette, cx))
                                    }));
                                }
                                items.child(inspector_section(self, "テキスト", palette, cx, |cx| div().flex().flex_col()
                                    .when(edit_dialogue || !self.project.in_dialogue(clip), |rows| rows.child(item_text_property(self, ItemText::Caption, palette, cx)))
                                    .child(caption_style::property(self, palette, cx))
                                    .when(dialogue && !clip.preview_locked && regenerate::editor_pair(&self.project, clip).is_some(),
                                        |rows| rows.child(script_list::anchor_row(clip, palette, cx)))
                                    .when(dialogue && portraits && regenerate::portrait_voice_id(&self.project, clip).is_some(), |rows| rows.child(file_button(
                                        "このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                        cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))))
                                    .when(dialogue && self.project.in_dialogue(clip), |rows| rows.child(file_button(
                                        "同じ話者の字幕に書式を反映", "speaker-text-style", palette,
                                        cx.listener(|view, _, _, cx| apply_appearance(view, true, cx)))))
                                    .when(composite, |rows| rows.child(file_button("同じレイヤーの字幕に書式を反映", "layer-text-style", palette,
                                        cx.listener(|view, _, _, cx| apply_appearance(view, false, cx)))))))
                            })
                            .when(show("効果") && effects && clip.transition.is_none() && !matches!(clip.kind, ClipKind::Audio), |items| {
                                items.child(inspector_section(self, "映像エフェクト", palette, cx,
                                    |cx| effect_editor::property(self, clip, false, palette, cx)))
                            })
                            .when(show("効果") && effects && (clip.plugin_effect.is_some() || (matches!(clip.kind, ClipKind::Image | ClipKind::Video)
                                && clip.source.is_some() && clip.scene_ref.is_none() && clip.shape.is_none()
                                && clip.portrait.is_none() && clip.playback.percent == 100.
                                && !clip.playback.looped && !speed::animated(clip))), |items| {
                                items.child(inspector_section(self, "プラグイン映像エフェクト", palette, cx,
                                    |cx| plugins::live::inspector(self, palette, cx)))
                            })
                            .when(show("効果") && effects && clip.transition.is_none() && clip.supports_audio_effects(), |items| {
                                items.child(inspector_section(self, "音声エフェクト", palette, cx,
                                    |cx| effect_editor::property(self, clip, true, palette, cx)))
                            }))
                    })
            
    }
}
