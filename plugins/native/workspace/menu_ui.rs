use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Header { File, Edit, Layout, Tools, Help }

impl Header {
    pub(crate) const DEFAULT: [Self; 5] = [Self::File, Self::Edit, Self::Layout, Self::Tools, Self::Help];
    pub(super) fn entry(self) -> (EditorMenu, &'static str, f32) { EditorMenu::HEADERS[self as usize] }
}

impl EditorMenu {
    const HEADERS: [(Self, &'static str, f32); 5] = [
        (Self::File, "ファイル(F)", 74.),
        (Self::Edit, "編集(E)", 53.),
        (Self::Layout, "レイアウト(L)", 84.),
        (Self::Tools, "ツール(T)", 62.),
        (Self::Help, "ヘルプ(H)", 64.),
    ];

    pub(super) fn header_index(self) -> Option<usize> {
        Self::HEADERS.iter().position(|&(menu, _, _)| menu == self)
    }

    pub(super) fn adjacent_header(self, order: &[Header; 5], forward: bool) -> Option<Self> {
        let index = order.iter().position(|h| h.entry().0 == self)?;
        Some(order[(index + if forward { 1 } else { 4 }) % 5].entry().0)
    }

    fn left(self, view: &Gallery) -> f32 {
        2. + view.inspector_profile().menus.iter().map(|h| h.entry())
            .take_while(|(menu, _, _)| *menu != self).map(|(_, _, width)| width).sum::<f32>()
    }
}

#[test]
fn menu_navigation_wraps_without_leaving_context_menus() {
    let mut custom = Header::DEFAULT;
    custom.swap(1, 3);
    assert!(EditorMenu::File.adjacent_header(&custom, true) == Some(EditorMenu::Tools));
    assert!(EditorMenu::Help.adjacent_header(&Header::DEFAULT, true) == Some(EditorMenu::File));
    assert!(EditorMenu::File.adjacent_header(&Header::DEFAULT, false) == Some(EditorMenu::Help));
    assert!(EditorMenu::Layout.adjacent_header(&Header::DEFAULT, false) == Some(EditorMenu::Edit));
    assert!(EditorMenu::SceneSource { adding: true }.adjacent_header(&Header::DEFAULT, true).is_none());
}

impl Gallery {
    pub(super) fn editor_popup(&self, window_width: f32, window_height: f32, palette: Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let voice_tools = |cx: &Context<Gallery>| div().flex().flex_col().flex_shrink_0()
                    .child(file_menu_button(
                        "話者設定を読み込む…",
                        "load-voice-characters",
                        palette,
                        cx.listener(|this, _, _, cx| load_voice_characters(this, cx)),
                    ));
        let file_toolbar = |cx: &Context<Gallery>| {
            let scene_buttons = std::iter::once((0, self.project.title.clone()))
                .chain(
                    self.project
                        .additional_scenes
                        .iter()
                        .enumerate()
                        .map(|(index, scene)| (index + 1, scene.title.clone())),
                )
                .map(|(index, name)| {
                    let activate: Rc<ButtonAction> = Rc::new(cx.listener(move |this, _, _, cx| {
                            this.open_menu = None;
                            switch_active_scene(this, index, cx);
                            cx.notify();
                    }));
                    controls::menu_item(("scene", index), name, index == self.active_scene_index, palette.theme())
                        .on_click(button_click_handler(activate.clone()))
                        .on_key_down(button_key_handler(activate))
                });
            let recovery_buttons = self.recoveries.iter().enumerate().map(|(index, entry)| {
                let path = entry.path.clone();
                file_menu_button(
                    entry.label(),
                    ("recover", index),
                    palette,
                    cx.listener(move |this, _, window, cx| project_open::load_recovery(this, &path, window, cx)),
                )
            });
            let section = |section, title, content| file_menu::section(
                title,
                self.file_menu_section == Some(section),
                content,
                palette,
                cx.listener(move |view, _, _, cx| {
                    file_menu::toggle(view, section);
                    cx.notify();
                }),
            );
            controls::menu_popup(palette.theme())
                .id("file-popup").absolute().top_0().left(px(EditorMenu::File.left(self).min((window_width - 318.).max(2.)))).w(px(318.))
                .max_h(px((window_height - 66.).max(24.))).overflow_y_scroll()
                .child(editor_menu_command("新規プロジェクト…", Some("Ctrl+N"), false, true,
                    palette.theme(), cx, project_open::create)
                    .menu_icon(Icon::NewFile, palette.theme(), true)
                    .track_focus(&self.edit_pane_focus))
                .child(editor_menu_command("プロジェクトを開く…", self.open_shortcut().then_some("Ctrl+O"), false, true,
                    palette.theme(), cx, project_open::open)
                    .menu_icon(Icon::OpenFile, palette.theme(), true))
                .child(editor_menu_command("PSD・OBS・AviUtl・音声合成を変換…", None, false, file_menu::can_convert(self),
                    palette.theme(), cx, project_open::convert))
                .child(editor_menu_command("上書き保存", Some("Ctrl+S"), false, true, palette.theme(), cx,
                    |view, window, cx| save_project(view, window, cx, false))
                    .menu_icon(Icon::Save, palette.theme(), true))
                .child(editor_menu_command("名前を付けて保存…", Some("Ctrl+Shift+S"), false, true, palette.theme(), cx,
                    |view, window, cx| save_project(view, window, cx, true))
                    .menu_icon(Icon::SaveAs, palette.theme(), true))
                .child(controls::menu_separator(palette.theme()))
                .child(editor_menu_command("書き出し…", None, false, self.packages.enabled("publish"), palette.theme(), cx,
                    export_dialog::open)
                    .menu_icon(Icon::Export, palette.theme(), true))
                .child(editor_menu_command("動画設定…", None, false, true, palette.theme(), cx, project_open::edit_video_info)
                    .menu_icon(Icon::Settings, palette.theme(), true))
                .child(editor_menu_command("素材を読み込む…", None, false, self.packages.enabled("library"), palette.theme(), cx,
                    |view, _, cx| open_media_import(view, None, "素材を読み込む", cx))
                    .menu_icon(Icon::AddVideo, palette.theme(), true))
                .child(editor_menu_command("クリップボードの画像を追加", None, false, self.packages.enabled("library"),
                    palette.theme(), cx, media_import::paste_image))
                .child(media_direction_toggle(self, palette.theme(), cx))
                .child(editor_menu_command("欠落素材を再リンク…", None, false, self.packages.enabled("library"), palette.theme(), cx, relink_editor::open))
                .child(controls::menu_separator(palette.theme()))
                .child(editor_menu_command("YMM4互換コピーを保存…", None, false, self.packages.enabled("interchange"),
                    palette.theme(), cx, |view, _, cx| ymmp_actions::save_copy(view, false, cx))
                    .menu_icon(Icon::Copy, palette.theme(), true))
                .child(editor_menu_command("YMM4用に素材もコピー（合成音声を固定）…", None, false, self.packages.enabled("interchange"),
                    palette.theme(), cx, |view, _, cx| ymmp_actions::save_copy(view, true, cx))
                    .menu_icon(Icon::Copy, palette.theme(), true))
                .child(controls::menu_separator(palette.theme()))
                .when(self.packages.enabled("publish"), |menu| menu.child(section(file_menu::Section::FrameImages, "フレーム画像",
                    div().flex().flex_col().children(frame_image_commands(palette.theme(), cx)))))
                .child(section(file_menu::Section::Subtitles, "字幕",
                    div().flex().flex_col()
                        .child(editor_menu_command("字幕を読み込む（SRT・SUB・SBV・VTT・LRC・ASS）…", None, false, self.packages.enabled("text"), palette.theme(), cx, srt_actions::import)
                            .menu_icon(Icon::AddText, palette.theme(), true))
                        .child(editor_menu_command("字幕から音声を生成…", None, false, file_menu::can_import_voice(self, false), palette.theme(), cx,
                            |view, _, cx| srt_actions::import_voice(view, false, cx)))
                        .child(editor_menu_command("YMMPのセリフを時刻どおりに再合成…", None, false, file_menu::can_import_voice(self, true), palette.theme(), cx,
                            |view, _, cx| srt_actions::import_voice(view, true, cx)))
                        .child(editor_menu_command("字幕を書き出す（SRT・SUB・SBV・VTT・LRC・ASS）…", None, false, self.packages.enabled("text"), palette.theme(), cx, srt_actions::export)
                            .menu_icon(Icon::Export, palette.theme(), true))))
                .child(section(file_menu::Section::Templates, "テンプレート",
                    div().flex().flex_col()
                        .child(editor_menu_command("選択をテンプレートとして保存…", None, false,
                            self.packages.enabled("library") && self.selected_clip.is_some(), palette.theme(), cx, template_actions::save)
                            .menu_icon(Icon::Template, palette.theme(), self.selected_clip.is_some()))
                        .child(editor_menu_command("再生位置にテンプレートを挿入…", None, false,
                            self.packages.enabled("library"), palette.theme(), cx, template_actions::insert)
                            .menu_icon(Icon::Template, palette.theme(), true))
                        .child(editor_menu_command("テンプレートの効果だけを追加…", None, false,
                            self.packages.enabled("library") && self.selected_clip.is_some(), palette.theme(), cx, template_actions::add_effects)
                            .menu_icon(Icon::Template, palette.theme(), self.selected_clip.is_some()))
                        .child(editor_menu_command("シーンをテンプレートとして保存…", None, false, self.packages.enabled("library"), palette.theme(), cx,
                            |view, _, cx| template_actions::save_scene(view, view.active_scene_index, cx))
                            .menu_icon(Icon::Template, palette.theme(), true))
                        .child(editor_menu_command("シーンテンプレートを挿入…", None, false, self.packages.enabled("library"), palette.theme(), cx,
                            template_actions::insert_scene)
                            .menu_icon(Icon::Template, palette.theme(), true))))
                .child(section(file_menu::Section::Scenes, "シーン",
                    div().flex().flex_col()
                        .children(scene_buttons)
                        .child(file_menu_button(
                            "シーンを追加",
                            "new-scene",
                            palette,
                            cx.listener(|this, _, _, cx| create_scene(this, cx)),
                        ))
                        .child(editor_menu_command("再生位置にシーンを挿入…", None, false,
                            !self.project.additional_scenes.is_empty(), palette.theme(), cx,
                            |view, window, cx| view.toggle_menu(EditorMenu::SceneSource { adding: true }, window, cx))
                            .menu_icon(Icon::Scene, palette.theme(), !self.project.additional_scenes.is_empty()))))
                .when(!self.recoveries.is_empty(), |menu| menu.child(section(
                    file_menu::Section::Recoveries,
                    "復旧データ",
                    div().flex().flex_col().when(self.file_menu_section == Some(file_menu::Section::Recoveries),
                        |menu| menu.children(recovery_buttons)),
                )))
        };
        self.open_menu.map(|menu| match menu {
            EditorMenu::File => file_toolbar(cx).into_any_element(),
            EditorMenu::Timeline { position, track_id, cursor_split_frame } => {
                let parent = timeline_menu(self, track_id, cursor_split_frame, item_menu::Page::Main, palette, cx);
                div().absolute().inset_0().child(context_popup(position, window_height, parent))
                    .when_some(self.item_flyout.as_ref(), |root, flyout| {
                        let pane = timeline_menu(self, track_id, cursor_split_frame, flyout.page, palette, cx);
                        root.child(flyout.popup(pane, window_width, window_height))
                    }).into_any_element()
            }
            EditorMenu::Track { position, track_id } => context_popup(position, window_height,
                track_menu(self, track_id, palette, cx)).into_any_element(),
            EditorMenu::PreviewContext { position } => context_popup(position, window_height,
                preview_menu::menu(self, palette, cx)).into_any_element(),
            EditorMenu::PropertyContext { position, clip_id, property, endpoint } => context_popup(position, window_height,
                property_menu::menu(self, clip_id, property, endpoint, palette, cx)).into_any_element(),
            EditorMenu::Scene { position, index } => {
                let [move_left, move_right, delete, uses] = scene_tab_entries(self, index, palette.theme(), cx);
                gpui::anchored().position(position).snap_to_window()
                    .child(controls::menu_popup(palette.theme()).id("scene-tab-menu").w(px(252.))
                        .child(editor_menu_command("名前を変更", None, false, true, palette.theme(), cx,
                            move |view, window, cx| field_editor::open(view, index, window, cx))
                            .menu_icon(Icon::Settings, palette.theme(), true)
                            .track_focus(&self.edit_pane_focus))
                        .child(controls::menu_separator(palette.theme()))
                        .child(move_left)
                        .child(move_right)
                        .child(controls::menu_separator(palette.theme()))
                        .child(delete)
                        .child(controls::menu_separator(palette.theme()))
                        .child(uses)
                        .child(editor_menu_command("別ウィンドウでプレビュー", None, false, true, palette.theme(), cx,
                            move |view, _, cx| scene_preview::open(view, index, cx))
                            .menu_icon(Icon::Scene, palette.theme(), true))
                        .child(controls::menu_separator(palette.theme()))
                        .child(editor_menu_command("シーンをテンプレートとして保存…", None, false, self.packages.enabled("library"), palette.theme(), cx,
                            move |view, _, cx| template_actions::save_scene(view, index, cx))
                            .menu_icon(Icon::Template, palette.theme(), true))
                        .child(editor_menu_command("シーンテンプレートを挿入…", None, false, self.packages.enabled("library"), palette.theme(), cx,
                            template_actions::insert_scene)
                            .menu_icon(Icon::Template, palette.theme(), true)))
                    .into_any_element()
            },
            EditorMenu::SceneSource { adding } => scene_source_menu(self, adding, palette, cx).into_any_element(),
            EditorMenu::SceneUses(index) => scene_uses_menu(self, index, palette, cx).into_any_element(),
            EditorMenu::RecentMedia(bounds) => {
                let theme = palette.theme();
                let browse = editor_menu_command("素材を読み込む…", None, false, self.packages.enabled("library"), theme, cx,
                    |view, _, cx| open_media_import(view, None, "素材を読み込む", cx)).track_focus(&self.edit_pane_focus);
                let entries = self.recent_media.iter().enumerate().map(|(row, path)| {
                    let label = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let path = path.clone();
                    let hint = path.display().to_string();
                    editor_menu_command_element(("recent-media", row), label, None, false, true, theme, cx,
                        move |view, _, cx| import_paths(view, None, None, std::future::ready(Ok(vec![path.clone()])), cx))
                        .tooltip(move |_, app| app.new(|_| EditorTooltip { text: hint.clone().into(), theme }).into())
                });
                editor_combo_popup(bounds, window_height, 300., self.recent_media.len() + 2, theme,
                    [browse, media_direction_toggle(self, theme, cx)].into_iter().chain(entries)).into_any_element()
            }
            EditorMenu::PreviewZoom(bounds) => preview_zoom_menu(self, bounds, window_height, palette, cx).into_any_element(),
            EditorMenu::PreviewSpeed(bounds) => preview_speed_menu(self, bounds, window_height, palette, cx).into_any_element(),
            EditorMenu::ControlPoints(bounds) => {
                let guides = self.packages.enabled("workspace").then(|| self.preview_guides.choices(palette.theme(), cx));
                let points = workspace::ControlPointVisibility::OPTIONS.map(|(visibility, label)| {
                    let selected = self.control_points == visibility;
                    editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, _| {
                        view.control_points = visibility;
                        save_workspace(view);
                    }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                });
                editor_combo_popup(bounds, window_height, 198., points.len() + guides.as_ref().map_or(0, |rows| rows.len()),
                    palette.theme(), points.into_iter().chain(guides.into_iter().flatten())).into_any_element()
            }
            EditorMenu::FrameImage(bounds) => editor_combo_popup(bounds, window_height, 244., FRAME_IMAGE_ACTIONS.len(), palette.theme(),
                frame_image_commands(palette.theme(), cx).enumerate().map(|(index, row)| {
                    row.when(index == 0, |row| row.track_focus(&self.edit_pane_focus))
                })).into_any_element(),
            EditorMenu::Waveform(bounds) => editor_combo_popup(bounds, window_height, 168., 3, palette.theme(),
                [(WaveformVisibility::Always, "常に表示"), (WaveformVisibility::Hover, "マウスを重ねたときに表示"),
                    (WaveformVisibility::Hidden, "自動表示しない")].map(|(visibility, label)| {
                    let selected = self.waveform_visibility == visibility;
                    editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, _| {
                        view.waveform_visibility = visibility;
                        view.waveform_hover = None;
                        save_workspace(view);
                    }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                })).into_any_element(),
            EditorMenu::AddEffect { bounds, audio } =>
                effect_editor::add_menu(self, audio, bounds, window_height, palette, cx).into_any_element(),
            EditorMenu::PortraitCharacter(bounds) => {
                let current = selected_clip_in_project(self).and_then(|(_, clip)| clip.portrait.as_ref());
                let names: BTreeSet<_> = self.project.voice_characters.keys()
                    .chain(self.project.tracks.iter().flat_map(|track| &track.clips)
                        .filter_map(|clip| clip.voice.as_ref().map(|v| &v.character)
                            .or_else(|| clip.portrait.as_ref().map(|p| &p.character))))
                    .collect();
                let hide = current.is_some_and(|p| p.hide_when_no_speech);
                let role = current.map_or(document::PortraitRole::Base, |p| p.role);
                editor_combo_popup(bounds, window_height, 166., names.len() + 1, palette.theme(),
                    std::iter::once(None).chain(names.into_iter().map(Some)).enumerate().map(|(i, name)| {
                        let selected = current.map(|p| &p.character) == name;
                        let label = name.map_or_else(|| "指定なし（画像）".to_owned(), Clone::clone);
                        let name = name.cloned();
                        editor_menu_command_element(("portrait-character", i), label, None, selected, true,
                            palette.theme(), cx, move |view, _, cx| {
                                if !selected {
                                    set_portrait(view, name.clone().map(|character| document::PortraitClip {
                                        character, role, hide_when_no_speech: hide,
                                    }), cx);
                                }
                            }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::Blend(bounds) => {
                let current = selected_clip_in_project(self).map(|(_, clip)| clip.blend);
                let modes = blend::Blend::OPTIONS;
                editor_combo_popup(bounds, window_height, 166., modes.len(), palette.theme(),
                    modes.iter().map(|&(blend, label)| {
                        let selected = current == Some(blend);
                        editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            let Some(clip_id) = view.selected_clip else { return };
                            if selected { return; }
                            let edit = document::display_command(&view.project, EditCommand::SetClipBlend { clip_id, blend });
                            if view.history.execute(&mut view.project, edit).is_ok() {
                                schedule_autosave(view, cx);
                            }
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::TransitionType(bounds) => {
                let current = selected_clip_in_project(self).map(|(_, clip)| clip.transition_style);
                editor_combo_popup(bounds, window_height, 166., TRANSITION_TYPES.len(), palette.theme(),
                    TRANSITION_TYPES.into_iter().map(|style| {
                        let selected = current.is_some_and(|s| std::mem::discriminant(&s) == std::mem::discriminant(&style));
                        editor_menu_command(transition_label(style), None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            if selected { return; }
                            let easing = match style {
                                TransitionStyle::ColorFade { .. } | TransitionStyle::Switch | TransitionStyle::Overlay { .. } => InterpolationMode::Linear,
                                TransitionStyle::ShrinkRotate { .. } | TransitionStyle::Flip { .. }
                                | TransitionStyle::CubeRotation { .. } | TransitionStyle::Swap { .. } => InterpolationMode::SineInOut,
                                TransitionStyle::GetUp { .. } => InterpolationMode::Expo(svvm_core::animation::FadeMode::Out),
                                TransitionStyle::RandomLine { .. } | TransitionStyle::RuleImage { .. } => InterpolationMode::Linear,
                                _ => InterpolationMode::Expo(svvm_core::animation::FadeMode::InOut),
                            };
                            set_transition(view, style, easing, cx);
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::TimerFormat(bounds) => {
                let current = selected_clip_in_project(self).and_then(|(_, clip)| clip.timer);
                let formats = timer::TimerFormat::ALL;
                editor_combo_popup(bounds, window_height, 166., formats.len(), palette.theme(),
                    formats.into_iter().map(|format| {
                        let selected = current.is_some_and(|timer| timer.format == format);
                        editor_menu_command(format.label(), None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            if !selected { edit_timer(view, cx, |timer| timer.format = format); }
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::TransitionEasing(bounds) => {
                let current = selected_clip_in_project(self).and_then(|(_, clip)| clip.transition);
                let choices = transition_easing_choices();
                let count = choices.clone().count();
                editor_combo_popup(bounds, window_height, 188., count, palette.theme(),
                    choices.map(|(mode, label)| {
                        let selected = current == Some(mode);
                        editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            if !selected && let Some((_, clip)) = selected_clip_in_project(view) {
                                let style = clip.transition_style;
                                set_transition(view, style, mode, cx);
                            }
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::EffectAnimation { position, clip_id, index, parameter } => gpui::anchored()
                .position(position).snap_to_window()
                .child(effect_editor::animation_menu(self, clip_id, index, parameter, palette, cx)).into_any_element(),
            EditorMenu::Interpolation { position, clip_id, property, frame } => gpui::anchored()
                .position(position).snap_to_window()
                .child(interpolation_menu(self, clip_id, property, frame, palette, cx)).into_any_element(),
            EditorMenu::Edit => edit_menu_popup(self, window_width, window_height, palette, cx).into_any_element(),
            _ => editor_menu_popup(self, menu, window_width, window_height, voice_tools, palette, cx).into_any_element(),
        })
    }
}

fn editor_menu_popup(
    view: &Gallery,
    menu: EditorMenu,
    window_width: f32,
    window_height: f32,
    voice_tools: impl FnOnce(&Context<Gallery>) -> gpui::Div,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let theme = palette.theme();
    let width = 298.;
    let popup = controls::menu_popup(theme).id("editor-command-popup")
        .absolute().top_0().left(px(menu.left(view).min((window_width - width).max(2.))))
        .w(px(width)).max_h(px((window_height - 66.).max(24.))).overflow_y_scroll();
    match menu {
        EditorMenu::File | EditorMenu::Edit | EditorMenu::Timeline { .. } | EditorMenu::Track { .. }
        | EditorMenu::PreviewContext { .. } | EditorMenu::PropertyContext { .. }
        | EditorMenu::Scene { .. } | EditorMenu::SceneSource { .. } | EditorMenu::SceneUses(_) | EditorMenu::RecentMedia(_) | EditorMenu::PreviewZoom(_)
        | EditorMenu::PreviewSpeed(_) | EditorMenu::ControlPoints(_) | EditorMenu::FrameImage(_) | EditorMenu::Waveform(_)
        | EditorMenu::Blend(_) | EditorMenu::PortraitCharacter(_) | EditorMenu::TransitionType(_) | EditorMenu::TransitionEasing(_) | EditorMenu::TimerFormat(_)
        | EditorMenu::AddEffect { .. } | EditorMenu::EffectAnimation { .. }
        | EditorMenu::Interpolation { .. } => unreachable!("handled in the editor"),
        EditorMenu::Layout => popup.child(controls::menu_group_label("テーマ", theme))
            .child(editor_menu_command("システムに合わせる", None, view.follow_system_theme, true, theme, cx, toggle_system_theme))
            .children(ThemeKind::ALL.into_iter().map(|item| {
                let checked = !view.follow_system_theme && theme == item;
                editor_menu_command(item.name(), None, checked, true, theme, cx, move |view, _, cx| set_theme(view, item, cx)).when(theme == item, |row| row.track_focus(&view.edit_pane_focus))
            }))
            .child(controls::menu_separator(theme))
            .when(view.packages.enabled("workspace"), |menu| menu.child(profile_ui::menu(view, theme, cx)))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("ツールのタイトルを表示", None, view.tool_titles_visible, true, theme, cx,
                |view, _, _| {
                    view.tool_titles_visible = !view.tool_titles_visible;
                    save_workspace(view);
                }))
            .child(editor_menu_command("ステータスバーを表示", None, !view.status_bar_hidden, true, theme, cx,
                |view, _, cx| {
                    view.status_bar_hidden = !view.status_bar_hidden;
                    save_workspace(view);
                    cx.notify();
                }))
            .child(editor_menu_command("シーンタブを常に表示", None, view.always_show_scene_tabs, true, theme, cx,
                |view, _, _| {
                    view.always_show_scene_tabs = !view.always_show_scene_tabs;
                    save_workspace(view);
                }))
            .child(editor_menu_command("セリフを1行にまとめて表示", None, view.compact_dialogue, true, theme, cx,
                toggle_compact_dialogue))
            .child(editor_menu_command("アイテムパネルを左に配置", None,
                view.dock.inspector_side() == Some(workspace::InspectorDock::Left), true, theme, cx,
                |view, _, cx| set_inspector_dock(view, workspace::InspectorDock::Left, cx)))
            .child(editor_menu_command("アイテムパネルを右に配置", None,
                view.dock.inspector_side() == Some(workspace::InspectorDock::Right), true, theme, cx,
                |view, _, cx| set_inspector_dock(view, workspace::InspectorDock::Right, cx)))
            .child(controls::menu_separator(theme))
            .when(view.packages.enabled("workspace"), |menu| menu.child(dock::profiles(view, palette, cx)))
            .child(editor_menu_command("レイアウトを保存…", None, false, true, theme, cx, save_layout_preset))
            .child(editor_menu_command("レイアウトを開く…", None, false, true, theme, cx, open_layout_preset))
            .child(editor_menu_command("レイアウトを初期化", None, false, true, theme, cx, reset_layout)),
        EditorMenu::Tools => popup
            .when(view.packages.enabled("composite"), |menu|menu.child(editor_menu_command("3Dワークスペース", None,
                EditorPane::Studio.visible(view), true, theme, cx, preview_position::Workspace::open))
                .child(editor_menu_command("ノードエディター", None, EditorPane::Nodes.visible(view), true, theme, cx, preview_position::Workspace::open_nodes)))
            .children(dock::PANES.into_iter().filter(|pane| match pane {
                EditorPane::Nodes | EditorPane::NodeSettings => preview_position::Workspace::node_mode(view),
                EditorPane::Studio => preview_position::Workspace::visible(view),
                _ => true,
            }).map(|pane| {
                editor_menu_command(pane.title(), None, pane.visible(view), true, theme, cx,
                    move |view, _, cx| pane.set_visible(view, !pane.visible(view), cx))
                    .when(matches!(pane, EditorPane::Preview), |row| row.track_focus(&view.edit_pane_focus))
            }))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("プロキシを使ってプレビュー", None, preview_queue::proxy_enabled(view), true, theme, cx, preview_queue::toggle_proxy))
            .child(editor_menu_command("FFmpegのみでプレビュー", None, preview_queue::ffmpeg_only(view), true, theme, cx, preview_queue::toggle_backend))
            .children(NATIVE_EDITORS.iter().map(|&(package, label, run)|
                editor_menu_command(label, None, false, view.packages.enabled(package), theme, cx, run)))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("制作ツール・外部連携…", None, false, true, theme, cx, production_tools::open))
            .children(NATIVE_CONNECTIONS.iter().map(|&(package, label, run)|
                editor_menu_command(label, None, false, view.packages.enabled(package), theme, cx, run)))
            .child(editor_menu_command("プラグイン管理…", None, false, true, theme, cx, plugin_editor::open))
            .children(view.plugin_menu.iter().filter(|p| p.enabled).flat_map(|plugin| {
                plugin.manifest.commands.iter()
                    .filter(move |command| !(plugin.manifest.voice && command.id == "voice"))
                    .map(move |command| (plugin, command))
            }).enumerate().map(|(id, (plugin, command))| {
                let label = format!("{} / {}…", plugin.manifest.plugin.name, command.name);
                editor_menu_command_element(("plugin-command", id), label, None, false, !view.plugin_busy, theme, cx,
                    plugin_editor::menu_action(plugin, command))
            }))
            .child(controls::menu_separator(theme))
            .child(controls::menu_group_label("音声合成", theme))
            .child(editor_menu_command("キャラクター設定…", None, false, view.packages.enabled("speech"), theme, cx, character_editor::open)
                .menu_icon(Icon::AddPortrait, theme, true))
            .child(editor_menu_command("読み上げ辞書…", None, false, view.packages.enabled("speech"), theme, cx, character_editor::open_pronunciation)
                .menu_icon(Icon::AddVoice, theme, true))
            .child(voice_tools(cx))
            .child(controls::menu_separator(theme))
            .child(controls::menu_group_label("台本・セリフ", theme))
            .child(editor_menu_command("セリフ・字幕一覧…", None, false, view.packages.enabled("dialogue"), theme, cx, script_list::open))
            .child(editor_menu_command("台本を作成…", None, false, view.packages.enabled("dialogue"), theme, cx, |view, window, cx| {
                scenario_editor::open(view, Vec::new(), window, cx);
            }))
            .child(editor_menu_command("台本を開く…", None, false, view.packages.enabled("dialogue"), theme, cx, dialogue::open_scenario_draft)
                .menu_icon(Icon::OpenFile, theme, true))
            .child(editor_menu_command("セリフ入力へ移動", None, false, view.packages.enabled("dialogue"), theme, cx, |view, window, cx| {
                focus_dialogue(view, window, cx);
            }))
            .child(controls::menu_separator(theme))
            .child(controls::menu_group_label("素材・書き出し", theme))
            .child(editor_menu_command("欠落素材を再リンク…", None, false, view.packages.enabled("library"), theme, cx, relink_editor::open))
            .child(editor_menu_command("口パク立ち絵を作成…", None, false, view.packages.enabled("portrait") && can_create_mouth(view), theme, cx, mouth_editor::open))
            .child(editor_menu_command("書き出し…", None, false, view.packages.enabled("publish"), theme, cx, export_dialog::open)
                .menu_icon(Icon::Export, theme, true)),
        EditorMenu::Help => popup
            .child(editor_menu_command("セットアップの確認…", None, false, true, theme, cx, setup::open))
            .child(editor_menu_command("コマンド検索…", None, false, view.packages.enabled("workspace"), theme, cx, plugin_editor::search_commands))
            .child(editor_menu_command("基本操作…", None, false, true, theme, cx, |view, _, _| {
                view.help_page = Some(HelpPage::QuickStart);
            }).menu_icon(Icon::Help, theme, true).track_focus(&view.edit_pane_focus))
            .child(editor_menu_command("キーボードショートカット…", None, false, view.packages.enabled("workspace"), theme, cx, |view, _, _| {
                view.help_page = Some(HelpPage::Shortcuts);
            }).menu_icon(Icon::Keyboard, theme, true))
            .child(editor_menu_command("ショートカット設定を読み込む…", None, false, view.packages.enabled("workspace"), theme, cx, import_shortcuts))
            .child(editor_menu_command("既定のショートカットに戻す", None, false, view.packages.enabled("workspace"), theme, cx, reset_shortcuts))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("SVVM について…", None, false, true, theme, cx, |view, _, _| {
                view.help_page = Some(HelpPage::About);
            }).menu_icon(Icon::Info, theme, true)),
    }
}

fn edit_menu_popup(
    view: &Gallery, window_width: f32, window_height: f32,
    palette: Palette, cx: &mut Context<Gallery>,
) -> impl IntoElement {
    use EditorCommand::*;
    const WIDTH: f32 = 248.;
    const BRANCH_WIDTH: f32 = 354.;
    let theme = palette.theme();
    let left = EditorMenu::Edit.left(view).min((window_width - WIDTH).max(2.));
    let command = |(action, label, shortcut, enabled): (EditorCommand, &'static str, Option<&'static str>, bool)| {
        editor_command_menu_item(view, action, label, shortcut, enabled, theme, cx,
            move |view, window, cx| run_editor_command(view, action, window, cx))
    };
    let parent = controls::menu_popup(theme).id("edit-menu")
        .absolute().top_0().left(px(left)).w(px(WIDTH))
        .child(command((Undo, "元に戻す", Some("Ctrl+Z"), view.history.can_undo())))
        .child(command((Redo, "やり直す", Some("Ctrl+Shift+Z"), view.history.can_redo())))
        .child(controls::menu_separator(theme))
        .children(EditBranch::ROWS.map(|(branch, label)| {
            let open: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _: &gpui::ClickEvent, window, cx| {
                view.edit_branch = Some(branch);
                let focus = view.edit_pane_focus.clone();
                window.on_next_frame(move |window, _| window.focus(&focus));
                cx.notify();
            }));
            let keyboard = button_key_handler(open.clone());
            controls::menu_command(label, label, false, Some("▸"), true, theme)
                .menu_icon(match branch {
                    EditBranch::Preview => Icon::Play,
                    EditBranch::Items => Icon::Split,
                    EditBranch::Voice => Icon::AddVoice,
                    EditBranch::Timeline => Icon::Scene,
                }, theme, true)
                .track_focus(&view.edit_headers[branch as usize])
                .when(view.edit_branch == Some(branch), |row| row.bg(palette.hover))
                .on_mouse_move(cx.listener(move |view, _, window, cx| {
                    if view.edit_branch != Some(branch) {
                        view.edit_branch = Some(branch);
                        window.focus(&view.edit_headers[branch as usize]);
                        cx.notify();
                    }
                }))
                .on_click(button_click_handler(open.clone()))
                .on_key_down(move |event, window, cx| {
                    if event.keystroke.key == "right" {
                        window.prevent_default();
                        cx.stop_propagation();
                        open(&gpui::ClickEvent::default(), window, cx);
                    } else {
                        keyboard(event, window, cx);
                    }
                })
        }));
    div().absolute().inset_0().child(parent).when_some(view.edit_branch, |root, branch| {
        let top = 54. + branch as usize as f32 * 23.;
        let right = left + WIDTH - 1.;
        let branch_left = if right + BRANCH_WIDTH <= window_width { right } else { (left - BRANCH_WIDTH + 1.).max(0.) };
        let menu = controls::menu_popup(theme).id("edit-submenu")
            .absolute().top(px(top)).left(px(branch_left)).w(px(BRANCH_WIDTH))
            .max_h(px((window_height - top - 66.).max(24.))).overflow_y_scroll();
        root.child(match branch {
            EditBranch::Preview => menu
                .child(command((PlayPause, "再生 / 一時停止", Some("Space"), true)).track_focus(&view.edit_pane_focus))
                .child(editor_menu_command("別ウィンドウでプレビュー", None, false, true, theme, cx,
                    |view, _, cx| scene_preview::open(view, view.active_scene_index, cx)))
                .child(editor_menu_command("リピート再生", None, view.repeat_preview, true, theme, cx,
                    |view, window, cx| run_editor_command(view, ToggleRepeat, window, cx)))
                .when(view.packages.enabled("audio"), |menu| menu.child(editor_menu_command(
                    "オーディオスクラブ", None, view.scrub.enabled, true, theme, cx, |view, _, _| {
                        view.scrub.enabled = !view.scrub.enabled;
                        view.scrub.stop();
                    })))
                .child(editor_menu_command("プレビューで吸着", None, view.preview_snap, true, theme, cx,
                    |view, _, _| {
                        view.preview_snap = !view.preview_snap;
                        save_workspace(view);
                    }))
                .children([
                (StopPlayback, "停止して先頭に戻る", None, view.is_playing || view.project.current_frame != 0),
                (ReloadPlayer, "プレイヤーを再読み込み", Some("F5"), true),
                (SeekStart, "先頭に移動", Some("Home"), view.project.current_frame != 0),
                (SeekEnd, "末尾に移動", Some("End"), view.project.tracks.iter().any(|track| !track.clips.is_empty())),
                (SeekEditPoint { forward: false }, "前の編集点へ", Some("Ctrl+←"), view.project.current_frame != 0),
                (SeekEditPoint { forward: true }, "次の編集点へ", Some("Ctrl+→"), view.project.current_frame < export_range::scene_frames(&view.project)),
                (SeekDialogue { forward: false, review: false }, "前のセリフへ", Some("Ctrl+Shift+↑"), view.packages.enabled("dialogue")),
                (SeekDialogue { forward: true, review: false }, "次のセリフへ", Some("Ctrl+Shift+↓"), view.packages.enabled("dialogue")),
                (SeekDialogue { forward: false, review: true }, "前の校正待ち字幕へ", Some("Shift+PageUp"), view.packages.enabled("dialogue")),
                (SeekDialogue { forward: true, review: true }, "次の校正待ち字幕へ", Some("Shift+PageDown"), view.packages.enabled("dialogue")),
                (StepFrame { forward: false }, "前のフレームへ", Some("←"), view.project.current_frame != 0),
                (StepFrame { forward: true }, "次のフレームへ", Some("→"), true),
                (StepSecond { forward: false }, "1秒戻る", None, view.project.current_frame != 0),
                (StepSecond { forward: true }, "1秒進む", None, true),
            ].map(command)).child(controls::menu_separator(theme)).children([
                (PreviewSpeed { step: -1 }, "プレビューを遅くする", None, view.preview_speed > playback_clock::PREVIEW_SPEEDS[0].0),
                (PreviewSpeed { step: 1 }, "プレビューを速くする", None, view.preview_speed < playback_clock::PREVIEW_SPEEDS.last().unwrap().0),
                (PreviewSpeed { step: 0 }, "プレビューを等速に戻す", None, view.preview_speed != 100),
            ].map(command)).child(controls::menu_separator(theme)).children([
                (PreviewZoom { factor: Some(1.25) }, "プレビューを拡大", None, view.preview_zoom.is_none_or(|scale| scale < MAX_PREVIEW_ZOOM)),
                (PreviewZoom { factor: Some(0.8) }, "プレビューを縮小", None, view.preview_zoom.is_none_or(|scale| scale > 0.01)),
                (PreviewZoom { factor: None }, "プレビューをフィット", None, view.preview_zoom.is_some()),
            ].map(command))
            .when(view.packages.enabled("workspace"), |menu| menu.child(view.preview_guides.cycle(theme, cx))),
            EditBranch::Items => {
                let actions = item_commands(view);
                let first = actions.iter().position(|entry| entry.3);
                menu.children(actions.into_iter().enumerate().map(|(index, action)| {
                    command(action).when(first == Some(index), |row| row.track_focus(&view.edit_pane_focus))
                })).child(controls::menu_separator(theme))
                .child(editor_menu_command("アイテムのテキストを編集…", Some("Ctrl+Tab"), false,
                    caption_edit_label(view).is_some(),
                    theme, cx, focus_item_text_edit))
                .child(editor_menu_command("検索…", Some("Ctrl+F"), false, view.packages.enabled("library"), theme, cx,
                    |view, window, cx| search_editor::open(view, false, window, cx))
                    .menu_icon(Icon::Zoom, theme, true)
                    .when(first.is_none(), |row| row.track_focus(&view.edit_pane_focus)))
                .child(editor_menu_command("置換…", Some("Ctrl+H"), false, view.packages.enabled("library"), theme, cx,
                    |view, window, cx| search_editor::open(view, true, window, cx)))
            }
            EditBranch::Voice => menu
                .child(editor_menu_command("セリフ入力へ移動", None, false, view.packages.enabled("dialogue"), theme, cx, |view, window, cx| {
                    focus_dialogue(view, window, cx);
                }).track_focus(&view.edit_pane_focus))
                .child(editor_menu_command("キャラクター設定…", None, false, view.packages.enabled("speech"), theme, cx, character_editor::open)
                    .menu_icon(Icon::AddPortrait, theme, true))
                .child(editor_menu_command("音声をボイスとして追加…", None, false, view.packages.enabled("recording") && view.packages.enabled("dialogue") && !view.dialogue_busy, theme, cx, dialogue::import_recording))
                .child(editor_menu_command("キャラクターの既定値に反映…", None, false,
                    view.packages.enabled("speech") && selected_clip_in_project(view).is_some_and(|(_, clip)| clip.voice.is_some() || regenerate::editor_pair(&view.project, clip).is_some()),
                    theme, cx, character_editor::from_voice))
                .children(dialogue::RESTORE.map(|(label, part)| {
                    editor_menu_command(label, None, false, view.packages.enabled("dialogue") && view.selected_clip.is_some() && view.project.voice_characters.values()
                        .any(|profile| profile.defaults().is_some_and(|d| d.has(part))), theme, cx,
                        move |view, window, cx| dialogue::restore(view, part, window, cx))
                }))
                .child(editor_menu_command("字幕をテキストに分離", None, false, view.packages.enabled("dialogue") && dialogue::can_separate(view), theme, cx, dialogue::separate))
                .child(editor_menu_command("ボイスから表情アイテムを作成", None, false,
                    view.packages.enabled("portrait") && view.packages.enabled("dialogue") && selected_clip_in_project(view).is_some_and(|(_, clip)| clip.voice.is_some() || regenerate::editor_pair(&view.project, clip).is_some()),
                    theme, cx, dialogue::create_faces))
                .child(controls::menu_separator(theme))
                .children([("話者を順に切り替え", "Ctrl+D", false, true), ("前の話者へ", "Ctrl+↑", true, false),
                    ("次の話者へ", "Ctrl+↓", false, false)].map(|(label, shortcut, prev, wrap)| {
                    editor_menu_command(label, Some(shortcut), false, view.packages.enabled("dialogue") && view.project.voice_characters.len() > 1, theme, cx,
                        move |view, _, cx| dialogue::change_speaker(view, prev, wrap, cx))
                }))
                .child(editor_menu_command("追加してシーク", Some("Ctrl+M"), view.seek_after_voice, view.packages.enabled("dialogue"), theme, cx,
                    |view, _, cx| dialogue::toggle_seek(view, cx))),
            EditBranch::Timeline => menu
                .child(editor_menu_command("シーンを追加", None, false, true, theme, cx,
                    |view, _, cx| create_scene(view, cx)).menu_icon(Icon::Scene, theme, true)
                    .track_focus(&view.edit_pane_focus))
                .child(editor_menu_command("シーンの名前を変更", None, false, true, theme, cx,
                    |view, window, cx| field_editor::open(view, view.active_scene_index, window, cx)))
                .children(scene_tab_entries(view, view.active_scene_index, theme, cx))
                .children([
                (SwitchScene { forward: false }, "前のシーンを選択", Some("Ctrl+PageUp"),
                    adjacent_scene(view.active_scene_index, view.project.additional_scenes.len(), false).is_some()),
                (SwitchScene { forward: true }, "次のシーンを選択", Some("Ctrl+PageDown"),
                    adjacent_scene(view.active_scene_index, view.project.additional_scenes.len(), true).is_some()),
                (ResizeLayer { taller: true }, "レイヤーを高くする", None, view.layer_height < MAX_LAYER_HEIGHT),
                (ResizeLayer { taller: false }, "レイヤーを低くする", None, view.layer_height > 14.),
                (ScrollLayer { down: false }, "上のレイヤーへスクロール", Some("↑"), view.timeline_scroll_handle().offset().y < px(0.)),
                (ScrollLayer { down: true }, "下のレイヤーへスクロール", Some("↓"),
                    -view.timeline_scroll_handle().offset().y < view.timeline_scroll_handle().max_offset().height),
            ].map(command)).child(space_menu_entry(view, theme, cx))
                .children(gap_menu_entries(view, None, theme, cx))
                .child(controls::menu_separator(theme))
                .children(track_menu_entries(view, view.active_layer.or_else(|| selected_clip_in_project(view).map(|(id, _)| id)), theme, cx).into_iter().flatten())
                .children(global_track_entries(view, theme, cx)),
        })
    })
}

