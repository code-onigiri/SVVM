use super::*;
use item_menu::Page;

pub(super) fn timeline_menu(view: &Gallery, track_id: Option<u64>, cursor_split_frame: Option<u64>, page: item_menu::Page, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    use EditorCommand::*;
    let theme = palette.theme();
    let enabled = |id| view.packages.enabled(id);
    let mut menu = controls::menu_popup(theme).w(px(item_menu::WIDTH))
        .when(page == Page::Main, |menu| menu.on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, window, cx| {
            if let Some(flyout) = &view.item_flyout && !flyout.in_row(event.position.y) {
                if flyout.contains_focus(window, cx) { window.focus(&flyout.header); }
                view.item_flyout = None;
                cx.notify();
            }
        })));
    let frame = cursor_split_frame.unwrap_or(view.project.current_frame);
    let branch = |page, label, icon| item_menu::branch(view, page, label, icon, theme, cx);
    let command = |action, label, enabled| editor_command_menu_item(view, action, label, None, enabled, theme, cx,
        move |view, window, cx| run_editor_command(view, action, window, cx));
    if matches!(page, Page::Markers | Page::Align | Page::Move) {
        return item_menu::entries(menu, view, frame, page, theme, cx);
    }
    if page == Page::Length {
        let can_cut = cut_available(view);
        menu = menu.child(command(TrimHead, "再生位置まで先頭をトリム", can_cut))
            .child(command(TrimTail, "再生位置から末尾をトリム", can_cut))
            .child(command(ResetLength, "アイテムの長さをリセット", true));
        return item_menu::entries(menu, view, frame, page, theme, cx)
            .child(controls::menu_separator(theme))
            .child(command(RippleDelete { all_tracks: true }, "削除して左寄せ", true))
            .child(command(RippleDelete { all_tracks: false }, "削除してレイヤーを左寄せ", true))
            .child(command(DeleteIsolated, "孤立区間を削除", ripple::can_delete_isolated(&view.project, &clip_selection::selected(view))));
    }
    if page == Page::Display {
        menu = menu.child(editor_menu_command("プレビュー操作をロック", None,
            preview_lock_selection(view).all(|clip| clip.preview_locked), true, theme, cx,
            |view, _, cx| toggle_preview_lock(view, true, cx)));
        if let Some((_, clip)) = selected_clip_in_project(view) {
            if let Some(index) = clip.scene_ref {
                menu = menu.child(editor_menu_command("参照先のシーンを開く", None, false, true, theme, cx,
                    move |view, window, cx| open_scene_item(view, index, window, cx)))
                    .child(editor_menu_command("参照先を別窓でプレビュー", None, false, true, theme, cx,
                        move |view, _, cx| scene_preview::open(view, index, cx)));
            }
            menu = menu.child(editor_menu_command("非表示", None, clip.hidden, true, theme, cx,
                |view, _, cx| toggle_clip_hidden(view, cx)));
            if enabled("audio") && clip.has_waveform_source() {
                menu = menu.child(editor_menu_command("波形を表示", None, clip.waveform_enabled, true, theme, cx,
                    |view, _, cx| toggle_clip_waveform(view, cx)));
            }
            if enabled("composite") && !matches!(clip.kind, ClipKind::Audio) && clip.transition.is_none() {
                menu = menu.child(editor_menu_command("一つ上のアイテムでクリッピング", None, clip.clipping, true, theme, cx,
                    |view, _, cx| toggle_clip_clipping(view, cx)));
                menu = menu.child(editor_menu_command("手前に表示", None, clip.always_on_top, true, theme, cx,
                    |view, _, cx| toggle_clip_front(view, cx)));
            }
        }
        return menu;
    }
    if page == Page::Effects {
        let effects = enabled("effects");
        let library = enabled("library");
        menu = menu.child(editor_menu_command(
            "効果をコピー",
            None,
            false,
            effects && view.extra_clips.is_empty(),
            theme,
            cx,
            copy_effect_stack,
        ));
        menu = menu.child(editor_menu_command(
            "選択アイテムに効果を追加",
            None,
            false,
            effects && view.effect_clipboard.is_some(),
            theme,
            cx,
            |view, _, cx| paste_effect_stack(view, true, cx),
        ));
        menu = menu.child(editor_menu_command(
            "選択アイテムの効果を置き換え",
            None,
            false,
            effects && view.effect_clipboard.is_some(),
            theme,
            cx,
            |view, _, cx| paste_effect_stack(view, false, cx),
        ));
        return menu.child(controls::menu_separator(theme))
            .child(editor_menu_command("選択をテンプレートとして保存…", None, false, library, theme, cx, template_actions::save)
                .menu_icon(Icon::Template, theme, library))
            .child(editor_menu_command("テンプレートの効果だけを追加…", None, false, library && effects, theme, cx, template_actions::add_effects));
    }
    if page == Page::Main && let Some(frame) = cursor_split_frame {
        menu = menu.child(command(Cut, "切り取り", true).track_focus(&view.edit_pane_focus))
            .child(command(Copy, "コピー", true))
            .child(command(Paste, "再生位置に貼り付け", view.clipboard.is_some()));
        menu = item_menu::entries(menu, view, frame, page, theme, cx)
            .child(command(Delete, "削除", true))
            .child(controls::menu_separator(theme))
            .child(command(SplitAtCursor { frame }, "カーソル位置で分割", split_available_at(view, false, frame)))
            .child(command(Split { all_tracks: false }, "再生位置で分割", split_available(view, false)))
            .child(branch(Page::Markers, "中間点", Icon::ControlPoints))
            .child(branch(Page::Length, "長さ・トリム・隣接アイテム", Icon::TrimHead))
            .child(controls::menu_separator(theme))
            .child(command(Group, "グループ化", clip_selection::can_group(view)))
            .child(command(Ungroup, "グループを解除", clip_selection::can_ungroup(view)))
            .child(branch(Page::Align, "選択中のアイテムを整列", Icon::Align))
            .child(branch(Page::Move, "選択中のアイテムを移動", Icon::Move))
            .child(controls::menu_separator(theme));
        if let Some(label) = caption_edit_label(view) {
            menu = menu.child(editor_menu_command(label, None, false, true, theme, cx,
                |view, window, cx| begin_item_text_edit(view, ItemText::Caption, window, cx))
                .menu_icon(Icon::AddText, theme, true));
        }
        if enabled("generators") && selected_clip_in_project(view).is_some_and(|(_, clip)| clip.shape.is_some()) {
            menu = menu.child(editor_menu_command("図形を編集…", None, false, true, theme, cx,
                shape_editor::open).menu_icon(Icon::AddShape, theme, true));
        }
        if enabled("dialogue") && enabled("portrait")
            && selected_clip_in_project(view).is_some_and(|(_, clip)| clip.voice.is_some() || regenerate::editor_pair(&view.project, clip).is_some()) {
            menu = menu.child(editor_menu_command("ボイスから表情アイテムを作成", None, false, true, theme, cx, dialogue::create_faces));
        }
        if enabled("dialogue") && enabled("text") && dialogue::can_separate(view) {
            menu = menu.child(editor_menu_command("字幕をテキストに分離", None, false, true, theme, cx, dialogue::separate));
        }
        if enabled("portrait") && can_create_mouth(view) {
            menu = menu.child(editor_menu_command("口パク立ち絵を作成…", None, false, true, theme, cx, mouth_editor::open));
        }
        if enabled("library") && selected_clip_in_project(view).is_some_and(|(_, clip)| clip.source.is_some() && !matches!(clip.kind, ClipKind::Text)) {
            menu = menu.child(editor_menu_command("この素材を再リンク…", None, false, true, theme, cx, relink_editor::open_selected));
        }
        menu = menu.child(branch(Page::Display, "表示・ロック・参照先", Icon::Visible))
            .when(enabled("effects") || enabled("library"), |menu| menu.child(branch(Page::Effects, "エフェクト・テンプレート", Icon::AddFilter)))
            .child(controls::menu_separator(theme));
        return menu.child(branch(Page::Insert, "アイテムを追加", Icon::AddTab))
            .when(enabled("generators"), |menu| menu.child(branch(Page::Shapes, "図形を追加", Icon::AddShape)))
            .child(branch(Page::Timeline, "タイムライン・空白", Icon::Guides));
    }
    if page == Page::Timeline {
        return menu.child(editor_menu_command("縦ガイドを表示", None,
                view.project.grid.map_or(view.timeline_guides, |g| g.enabled), true, theme, cx,
                |view, _, cx| toggle_timeline_guides(view, cx)))
            .child(editor_menu_command("縦ガイドの設定…", None, false, true, theme, cx, field_editor::open_grid)
                .menu_icon(Icon::Settings, theme, true))
            .child(controls::menu_separator(theme))
            .child(command(Split { all_tracks: true }, "再生位置の全クリップを分割", split_available(view, true)))
            .child(space_menu_entry(view, theme, cx))
            .children(gap_menu_entries(view, None, theme, cx))
            .when_some(track_id, |menu, id| menu.children(gap_menu_entries(view, Some(id), theme, cx)))
            .when(cursor_split_frame.is_some(), |menu| menu.child(controls::menu_separator(theme))
                .child(command(Undo, "元に戻す", view.history.can_undo()))
                .child(command(Redo, "やり直す", view.history.can_redo())));
    }
    if page == Page::Shapes {
        if !enabled("generators") { return menu; }
        for (shape_kind, label) in [
            (document::ShapeKind::Rectangle, "四角形を追加"),
            (document::ShapeKind::Ellipse, "楕円を追加"),
            (document::ShapeKind::Triangle, "三角形を追加"),
            (document::ShapeKind::Pentagon, "五角形を追加"),
            (document::ShapeKind::Hexagon, "六角形を追加"),
            (document::ShapeKind::Star, "星形を追加"),
            (document::ShapeKind::Background, "背景図形を追加"),
            (document::ShapeKind::Arrow, "矢印を追加"),
            (document::ShapeKind::Wedge, "くさび形を追加"),
            (document::ShapeKind::Fan, "扇形を追加"),
            (document::ShapeKind::Superformula, "スーパー多角形を追加"),
            (document::ShapeKind::Line, "線を追加"),
            (document::ShapeKind::ConcentrationLine, "集中線を追加"),
            (document::ShapeKind::AudioSpectrum, "音声波形を追加"),
        ] {
            if matches!(shape_kind, document::ShapeKind::AudioSpectrum) && !enabled("audio") { continue; }
            menu = menu.child(editor_menu_command(label, None, false, true, theme, cx,
                move |view, window, cx| {
                    if add_shape_clip(view, shape_kind, track_id, cx) {
                        shape_editor::open(view, window, cx);
                    }
                }));
        }
        return menu;
    }
    let text = enabled("text");
    let voice = enabled("dialogue") && enabled("speech");
    let library = enabled("library");
    let generators = enabled("generators");
    let portrait = enabled("portrait");
    let effects = enabled("effects");
    menu = menu.child(editor_menu_command("テキストを追加", None, false, text, theme, cx,
            move |view, _, cx| add_text_clip(view, track_id, cx))
            .menu_icon(Icon::AddText, theme, text)
            .when(page == Page::Main, |row| row.track_focus(&view.edit_pane_focus)))
        .child(editor_menu_command("ボイスを追加", None, false, voice, theme, cx, add_voice).menu_icon(Icon::AddVoice, theme, voice))
        .child(editor_menu_command("素材を読み込む…", None, false, library, theme, cx,
            |view, _, cx| open_media_import(view, None, "素材を読み込む", cx)).menu_icon(Icon::OpenFile, theme, library))
        .when(page == Page::Main && generators, |menu| menu.child(branch(Page::Shapes, "図形を追加", Icon::AddShape)));
    for (label, role, icon) in [("立ち絵を追加", document::PortraitRole::Base, Icon::AddPortrait),
        ("表情を追加", document::PortraitRole::Expression, Icon::AddExpression)] {
        menu = menu.child(editor_menu_command(label, None, false, portrait, theme, cx,
            move |view, window, cx| add_character_item(view, role, track_id, window, cx)).menu_icon(icon, theme, portrait));
    }
    menu = menu.child(editor_menu_command("タイマーを追加", None, false, generators, theme, cx,
        move |view, _, cx| add_timer_clip(view, track_id, cx)).menu_icon(Icon::Timer, theme, generators))
        .child(controls::menu_separator(theme));
    for (icon, _, name, item) in control_items() {
        menu = menu.child(editor_menu_command(name, None, false, true, theme, cx,
            move |view, _, cx| { add_control_clip(view, track_id, Some(item.clone()), name, cx); }).menu_icon(icon, theme, true));
    }
    menu.child(editor_menu_command("再生位置にトランジションを追加", None, false, effects, theme, cx,
            move |view, _, cx| { add_transition_clip(view, track_id, cx); }).menu_icon(Icon::Transition, theme, effects))
        .child(editor_menu_command("再生位置にテンプレートを挿入…", None, false, library, theme, cx, template_actions::insert)
            .menu_icon(Icon::Template, theme, library))
        .when(page == Page::Main, |menu| menu.child(controls::menu_separator(theme))
            .child(command(Paste, "再生位置に貼り付け", view.clipboard.is_some()))
            .child(branch(Page::Timeline, "タイムライン・空白", Icon::Guides))
            .child(command(Undo, "元に戻す", view.history.can_undo()))
            .child(command(Redo, "やり直す", view.history.can_redo())))
}

fn copy_effect_stack(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    if !view.extra_clips.is_empty() { return; }
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    view.effect_clipboard = Some(clipboard::EffectStackCopy::new(clip, view.transition_effect_side));
    view.status = "効果をコピーしました";
    cx.notify();
}

fn paste_effect_stack(view: &mut Gallery, append: bool, cx: &mut Context<Gallery>) {
    let ids = clip_selection::explicit_selection(view);
    let Some(copy) = view.effect_clipboard.as_ref() else { return };
    match copy.paste(&mut view.project, &mut view.history, &ids, view.transition_effect_side, append) {
        Ok(()) => {
            view.status = if append { "効果を追加しました" } else { "効果を置き換えました" };
            schedule_autosave(view, cx);
            restart_playback_from_cursor(view, cx);
            cx.notify();
        }
        Err(error) => report_project_error(view, "効果を貼り付けられませんでした", error),
    }
}

pub(super) fn space_menu_entry(view: &Gallery, theme: ThemeKind, cx: &Context<Gallery>) -> gpui::Stateful<gpui::Div> {
    editor_menu_command("空白を追加…", None, false, ripple::can_add_space(&view.project, view.project.current_frame),
        theme, cx, space_editor::open)
}

pub(super) fn gap_menu_entries(view: &Gallery, track_id: Option<u64>, theme: ThemeKind, cx: &Context<Gallery>)
    -> [gpui::Stateful<gpui::Div>; 2]
{
    let (one, all) = if track_id.is_some() {
        ("レイヤーの隙間を削除", "レイヤーの隙間をすべて削除")
    } else {
        ("タイムラインの隙間を削除", "タイムラインの隙間をすべて削除")
    };
    [(one, false), (all, true)].map(|(label, all_gaps)| {
        let at = (!all_gaps).then_some(view.project.current_frame);
        let enabled = ripple::can_gap(&view.project, track_id, at);
        editor_menu_command(label, None, false, enabled, theme, cx,
            move |view, window, cx| run_editor_command(view, EditorCommand::CloseGap { track_id, all_gaps }, window, cx))
            .menu_icon(Icon::Delete, theme, enabled)
    })
}

pub(super) fn global_track_entries(view: &Gallery, theme: ThemeKind, cx: &Context<Gallery>) -> [gpui::Stateful<gpui::Div>; 3] {
    let has_hidden = view.project.tracks.iter().any(|track| !track.visible);
    [
        editor_menu_command("すべてのレイヤーを表示", None, false, has_hidden,
            theme, cx, |view, _, cx| track_editor::show_layers(view, None, cx))
            .menu_icon(Icon::Visible, theme, has_hidden),
        editor_menu_command("全レイヤーの設定を初期化…", None, false, !view.project.tracks.is_empty(),
            theme, cx, track_editor::reset_layers)
            .menu_icon(Icon::Settings, theme, !view.project.tracks.is_empty()),
        editor_menu_command("レイヤーを追加", None, false, true, theme, cx, |view, _, cx| track_editor::add(view, cx))
            .menu_icon(Icon::AddTab, theme, true),
    ]
}

pub(super) fn track_menu_entries(view: &Gallery, track_id: Option<u64>, theme: ThemeKind, cx: &Context<Gallery>)
    -> Option<[gpui::Stateful<gpui::Div>; 11]>
{
    let track_id = track_id?;
    view.project.tracks.iter().find(|track| track.id == track_id)?;
    let has_items = track_editor::item_ids(view, track_id).next().is_some();
    let up = track_editor::can_move(view, track_id, false);
    let down = track_editor::can_move(view, track_id, true);
    let action = |label, command, enabled| editor_menu_command(label, None, false, enabled, theme, cx,
        move |view, window, cx| run_editor_command(view, command, window, cx));
    let side = |label, right| editor_menu_command(label, None, false, has_items, theme, cx, move |view, _, _| {
        view.status = if clip_selection::select_layer_side(view, track_id, right) {
            "レイヤーのアイテムを選択しました"
        } else { "該当するアイテムはありません" };
    });
    Some([
        action("レイヤーを切り取り", EditorCommand::CopyLayers { track_id, cut: true }, has_items)
            .menu_icon(Icon::Cut, theme, has_items),
        action("レイヤーをコピー", EditorCommand::CopyLayers { track_id, cut: false }, has_items)
            .menu_icon(Icon::Copy, theme, has_items),
        action("レイヤーを貼り付け", EditorCommand::PasteLayers(track_id), view.clipboard.is_some())
            .menu_icon(Icon::Paste, theme, view.clipboard.is_some()),
        action("レイヤーのアイテムを選択", EditorCommand::SelectLayerItems(track_id), has_items)
            .menu_icon(Icon::SelectAll, theme, has_items),
        side("このレイヤーで再生位置より左を選択", false)
            .menu_icon(Icon::SelectLeft, theme, has_items),
        side("このレイヤーで再生位置以降を選択", true)
            .menu_icon(Icon::SelectRight, theme, has_items),
        editor_menu_command("このレイヤー以外を非表示", None, false, true, theme, cx,
            move |view, _, cx| track_editor::show_layers(view, Some(track_id), cx))
            .menu_icon(Icon::Hidden, theme, true),
        editor_menu_command("レイヤー設定…", None, false, true, theme, cx, move |view, window, cx| track_editor::rename(view, track_id, window, cx))
            .menu_icon(Icon::Settings, theme, true),
        editor_menu_command("レイヤーを上へ移動", None, false, up, theme, cx, move |view, _, cx| track_editor::move_by(view, track_id, -1, cx))
            .menu_icon(Icon::MoveUp, theme, up),
        editor_menu_command("レイヤーを下へ移動", None, false, down, theme, cx, move |view, _, cx| track_editor::move_by(view, track_id, 1, cx))
            .menu_icon(Icon::MoveDown, theme, down),
        editor_menu_command("レイヤーを削除…", None, false, true, theme, cx, move |view, window, cx| track_editor::remove(view, track_id, window, cx))
            .menu_icon(Icon::Delete, theme, true),
    ])
}

pub(super) fn track_menu(view: &Gallery, track_id: Option<u64>, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let theme = palette.theme();
    let track_items = track_menu_entries(view, track_id, theme, cx);
    let has_track_items = track_items.is_some();
    let first_track_item = if track_items.as_ref().is_some_and(|_| {
        track_id.is_some_and(|id| track_editor::item_ids(view, id).next().is_some())
    }) {
        0
    } else if track_items.is_some() && view.clipboard.is_some() {
        2
    } else {
        6
    };
    let global_items = global_track_entries(view, theme, cx);
    let first_global_item = if view.project.tracks.iter().any(|track| !track.visible) {
        0
    } else if !view.project.tracks.is_empty() {
        1
    } else {
        2
    };
    let mut menu = controls::menu_popup(theme).w(px(280.));
    if let Some(items) = track_items {
        for (index, item) in items.into_iter().enumerate() {
            if matches!(index, 4 | 6 | 10) {
                menu = menu.child(controls::menu_separator(theme));
            }
            menu = menu.child(if index == first_track_item {
                item.track_focus(&view.edit_pane_focus)
            } else { item });
        }
    }
    if let Some(id) = track_id {
        menu = menu.child(controls::menu_separator(theme))
            .children(gap_menu_entries(view, Some(id), theme, cx))
            .child(controls::menu_separator(theme));
    } else {
        menu = menu.child(controls::menu_separator(theme));
    }
    for (index, item) in global_items.into_iter().enumerate() {
        menu = menu.child(if !has_track_items && index == first_global_item {
            item.track_focus(&view.edit_pane_focus)
        } else { item });
    }
    menu
}
