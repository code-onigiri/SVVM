//! macOS keeps the editor menus in the system menu bar instead of the window.
use super::*;
use gpui::{Menu, MenuItem, SystemMenuType};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Index into the commands of the last menu bar handed to AppKit.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = svvm, no_json)]
pub(crate) struct NativeCommand(usize);

/// Nothing listens for this, so AppKit greys the item out.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = svvm, no_json)]
struct DisabledCommand;

type Run = Rc<dyn Fn(&mut Gallery, &mut Window, &mut Context<Gallery>)>;

#[derive(Default)]
pub(crate) struct NativeMenus {
    key: Option<u64>,
    commands: Vec<Run>,
}

enum Entry {
    Item { label: SharedString, enabled: bool, run: Run },
    Separator,
    Services,
    Submenu(SharedString, Vec<Entry>),
}

#[derive(Default)]
struct Builder(Vec<Entry>);

impl Builder {
    fn item(mut self, label: impl Into<SharedString>, enabled: bool,
        run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static) -> Self {
        self.0.push(Entry::Item { label: label.into(), enabled, run: Rc::new(run) });
        self
    }

    // GPUI has no checked menu items, so the state goes into the title.
    fn check(self, label: &str, checked: bool, enabled: bool,
        run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static) -> Self {
        self.item(format!("{}{label}", if checked { "✓ " } else { "　 " }), enabled, run)
    }

    fn command(self, (command, label, _, enabled): (EditorCommand, &'static str, Option<&'static str>, bool)) -> Self {
        self.item(label, enabled, move |view, window, cx| run_editor_command(view, command, window, cx))
    }

    fn separator(mut self) -> Self {
        self.0.push(Entry::Separator);
        self
    }

    fn submenu(mut self, label: impl Into<SharedString>, menu: Builder) -> Self {
        self.0.push(Entry::Submenu(label.into(), menu.0));
        self
    }

    fn fold<T>(self, items: impl IntoIterator<Item = T>, add: impl Fn(Self, T) -> Self) -> Self {
        items.into_iter().fold(self, add)
    }
}

fn hash(entries: &[Entry], state: &mut DefaultHasher) {
    for entry in entries {
        match entry {
            Entry::Item { label, enabled, .. } => (0, label, enabled).hash(state),
            Entry::Separator => 1.hash(state),
            Entry::Services => 3.hash(state),
            Entry::Submenu(label, items) => {
                (2, label, items.len()).hash(state);
                hash(items, state);
            }
        }
    }
}

fn items(entries: Vec<Entry>, commands: &mut Vec<Run>) -> Vec<MenuItem> {
    entries.into_iter().map(|entry| match entry {
        Entry::Item { label, enabled: true, run } => {
            commands.push(run);
            MenuItem::action(label, NativeCommand(commands.len() - 1))
        }
        Entry::Item { label, .. } => MenuItem::action(label, DisabledCommand),
        Entry::Separator => MenuItem::separator(),
        Entry::Services => MenuItem::os_submenu("サービス", SystemMenuType::Services),
        Entry::Submenu(name, entries) => MenuItem::submenu(Menu { name, items: items(entries, commands) }),
    }).collect()
}

/// Rebuilds the menu bar when an item's title or availability changed.
pub(crate) fn sync(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if view.is_playing && view.native_menus.key.is_some() {
        return;
    }
    let menus = menus(view);
    let mut state = DefaultHasher::new();
    for (name, menu) in &menus {
        name.hash(&mut state);
        hash(&menu.0, &mut state);
    }
    let key = state.finish();
    if view.native_menus.key == Some(key) {
        return;
    }
    let mut commands = Vec::new();
    let menus = menus.into_iter()
        .map(|(name, menu)| Menu { name: name.into(), items: items(menu.0, &mut commands) })
        .collect();
    view.native_menus = NativeMenus { key: Some(key), commands };
    cx.set_menus(menus);
}

pub(crate) fn run(view: &mut Gallery, &NativeCommand(index): &NativeCommand, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(run) = view.native_menus.commands.get(index).cloned() else { return };
    view.open_menu = None;
    run(view, window, cx);
    cx.notify();
}

fn menus(view: &Gallery) -> Vec<(&'static str, Builder)> {
    vec![
        ("SVVM", app_menu()),
        ("ファイル", file_menu(view)),
        ("編集", edit_menu(view)),
        ("レイアウト", layout_menu(view)),
        ("ツール", tools_menu(view)),
        ("ヘルプ", help_menu(view)),
    ]
}

fn app_menu() -> Builder {
    let mut menu = Builder::default()
        .item("SVVM について", true, |view, _, _| view.help_page = Some(HelpPage::About))
        .separator();
    menu.0.push(Entry::Services);
    menu.separator()
        .item("SVVM を隠す", true, |_, _, cx| cx.hide())
        .item("ほかを隠す", true, |_, _, cx| cx.hide_other_apps())
        .item("すべてを表示", true, |_, _, cx| cx.unhide_other_apps())
        .separator()
        .item("SVVM を終了", true, |view, _, cx| view.request_quit(cx))
}

fn file_menu(view: &Gallery) -> Builder {
    let selected = view.selected_clip.is_some();
    let scenes = std::iter::once(view.project.title.clone())
        .chain(view.project.additional_scenes.iter().map(|scene| scene.title.clone()))
        .enumerate();
    Builder::default()
        .item("新規プロジェクト…", true, project_open::create)
        .item("プロジェクトを開く…", true, project_open::open)
        .item("PSD・OBS・EXO・VOICEVOX・AivisSpeech を変換…", true, project_open::convert)
        .item("上書き保存", true, |view, window, cx| save_project(view, window, cx, false))
        .item("名前を付けて保存…", true, |view, window, cx| save_project(view, window, cx, true))
        .separator()
        .item("書き出し…", true, export_dialog::open)
        .item("動画設定…", true, project_open::edit_video_info)
        .item("素材を読み込む…", true, |view, _, cx| open_media_import(view, None, "素材を読み込む", cx))
        .check("複数素材を横に並べる", view.horizontal_media, true, |view, _, _| {
            view.horizontal_media = !view.horizontal_media;
            save_workspace(view);
        })
        .item("欠落素材を再リンク…", true, relink_editor::open)
        .separator()
        .item("YMM4互換コピーを保存…", true, |view, _, cx| ymmp_actions::save_copy(view, false, cx))
        .item("YMM4用に素材もコピー（合成音声を固定）…", true, |view, _, cx| ymmp_actions::save_copy(view, true, cx))
        .separator()
        .submenu("フレーム画像", Builder::default().fold(FRAME_IMAGE_ACTIONS, |menu, (label, extension, alpha)| {
            menu.item(label, true, move |view, _, cx| capture_current_frame(view, extension, alpha, cx))
        }))
        .submenu("字幕", Builder::default()
            .item("字幕を読み込む（SRT・SUB・SBV・VTT）…", true, srt_actions::import)
            .item("字幕から音声を生成…", !view.dialogue_busy, |view, _, cx| srt_actions::import_voice(view, false, cx))
            .item("YMMPのセリフを時刻どおりに再合成…", !view.dialogue_busy, |view, _, cx| srt_actions::import_voice(view, true, cx))
            .item("字幕を書き出す（SRT・SUB・SBV・VTT）…", true, srt_actions::export))
        .submenu("テンプレート", Builder::default()
            .item("選択をテンプレートとして保存…", selected, template_actions::save)
            .item("再生位置にテンプレートを挿入…", true, template_actions::insert)
            .item("テンプレートの効果だけを追加…", selected, template_actions::add_effects)
            .item("シーンをテンプレートとして保存…", true, |view, _, cx| template_actions::save_scene(view, view.active_scene_index, cx))
            .item("シーンテンプレートを挿入…", true, template_actions::insert_scene))
        .submenu("シーン", Builder::default()
            .fold(scenes, |menu, (index, name)| menu.check(&name, index == view.active_scene_index, true, move |view, _, cx| {
                switch_active_scene(view, index, cx);
            }))
            .separator()
            .item("シーンを追加", true, |view, _, cx| create_scene(view, cx)))
        .fold((!view.recoveries.is_empty()).then(|| {
            Builder::default().fold(view.recoveries.iter(), |menu, entry| {
                let path = entry.path.clone();
                menu.item(format!("復旧データを読み込む（{}）", entry.label), true,
                    move |view, window, cx| load_recovery(view, path.clone(), window, cx))
            })
        }), |menu, recoveries| menu.submenu("復旧データ", recoveries))
}

fn edit_menu(view: &Gallery) -> Builder {
    use EditorCommand::*;
    let has_clip = view.selected_clip.is_some();
    let voice_clip = selected_clip_in_project(view)
        .is_some_and(|(_, clip)| clip.voice.is_some() || regenerate::editor_pair(&view.project, clip).is_some());
    let speakers = view.project.voice_characters.len() > 1;
    let scenes = view.project.additional_scenes.len();
    let preview = Builder::default()
        .command((PlayPause, "再生 / 一時停止", None, true))
        .item("別ウィンドウでプレビュー", true, |view, _, cx| scene_preview::open(view, view.active_scene_index, cx))
        .check("リピート再生", view.repeat_preview, true, |view, window, cx| run_editor_command(view, ToggleRepeat, window, cx))
        .check("プレビューで吸着", view.preview_snap, true, |view, _, _| {
            view.preview_snap = !view.preview_snap;
            save_workspace(view);
        })
        .fold([
            (StopPlayback, "停止して先頭に戻る", None, true),
            (ReloadPlayer, "プレイヤーを再読み込み", None, true),
            (SeekStart, "先頭に移動", None, true),
            (SeekEnd, "末尾に移動", None, true),
            (SeekEditPoint { forward: false }, "前の編集点へ", None, true),
            (SeekEditPoint { forward: true }, "次の編集点へ", None, true),
            (StepFrame { forward: false }, "前のフレームへ", None, true),
            (StepFrame { forward: true }, "次のフレームへ", None, true),
            (StepSecond { forward: false }, "1秒戻る", None, true),
            (StepSecond { forward: true }, "1秒進む", None, true),
        ], Builder::command)
        .separator()
        .fold([
            (PreviewSpeed { step: -1 }, "プレビューを遅くする", None, view.preview_speed > playback_clock::PREVIEW_SPEEDS[0].0),
            (PreviewSpeed { step: 1 }, "プレビューを速くする", None, view.preview_speed < playback_clock::PREVIEW_SPEEDS.last().unwrap().0),
            (PreviewSpeed { step: 0 }, "プレビューを等速に戻す", None, view.preview_speed != 100),
        ], Builder::command)
        .separator()
        .fold([
            (PreviewZoom { factor: Some(1.25) }, "プレビューを拡大", None, view.preview_zoom.is_none_or(|scale| scale < MAX_PREVIEW_ZOOM)),
            (PreviewZoom { factor: Some(0.8) }, "プレビューを縮小", None, view.preview_zoom.is_none_or(|scale| scale > 0.01)),
            (PreviewZoom { factor: None }, "プレビューをフィット", None, view.preview_zoom.is_some()),
        ], Builder::command);
    let items = Builder::default()
        .fold(item_commands(view), Builder::command)
        .separator()
        .item("アイテムのテキストを編集…", !view.inspector_visible || caption_edit_label(view).is_some(), focus_item_text_edit)
        .item("検索…", true, |view, window, cx| search_editor::open(view, false, window, cx))
        .item("置換…", true, |view, window, cx| search_editor::open(view, true, window, cx));
    let voice = Builder::default()
        .item("セリフ入力へ移動", true, |view, window, cx| focus_dialogue(view, window, cx))
        .item("キャラクター設定…", true, character_editor::open)
        .item("音声をボイスとして追加…", !view.dialogue_busy, dialogue::import_recording)
        .item("キャラクターの既定値に反映…", voice_clip, character_editor::from_voice)
        .fold(dialogue::RESTORE, |menu, (label, part)| {
            menu.item(label, has_clip && view.project.voice_characters.values()
                .any(|profile| profile.defaults().is_some_and(|d| d.has(part))),
                move |view, window, cx| dialogue::restore(view, part, window, cx))
        })
        .item("字幕をテキストに分離", dialogue::can_separate(view), dialogue::separate)
        .item("ボイスから表情アイテムを作成", voice_clip, dialogue::create_faces)
        .separator()
        .fold([("話者を順に切り替え", false, true), ("前の話者へ", true, false), ("次の話者へ", false, false)],
            |menu, (label, prev, wrap)| menu.item(label, speakers, move |view, _, cx| dialogue::change_speaker(view, prev, wrap, cx)))
        .check("追加してシーク", view.seek_after_voice, true, |view, _, cx| dialogue::toggle_seek(view, cx));
    let timeline = Builder::default()
        .item("シーンを追加", true, |view, _, cx| create_scene(view, cx))
        .item("シーンの名前を変更", true, |view, window, cx| field_editor::open(view, view.active_scene_index, window, cx))
        .fold([
            (SwitchScene { forward: false }, "前のシーンを選択", None, adjacent_scene(view.active_scene_index, scenes, false).is_some()),
            (SwitchScene { forward: true }, "次のシーンを選択", None, adjacent_scene(view.active_scene_index, scenes, true).is_some()),
            (ResizeLayer { taller: true }, "レイヤーを高くする", None, view.layer_height < MAX_LAYER_HEIGHT),
            (ResizeLayer { taller: false }, "レイヤーを低くする", None, view.layer_height > 14.),
        ], Builder::command);
    Builder::default()
        .command((Undo, "元に戻す", None, view.history.can_undo()))
        .command((Redo, "やり直す", None, view.history.can_redo()))
        .separator()
        .submenu("プレビュー操作", preview)
        .submenu("アイテム操作", items)
        .submenu("ボイス操作", voice)
        .submenu("タイムライン", timeline)
}

fn layout_menu(view: &Gallery) -> Builder {
    let side = view.dock.inspector_side();
    Builder::default()
        .submenu("テーマ", Builder::default().fold(ThemeKind::ALL, |menu, item| {
            menu.check(item.name(), view.theme == item, true, move |view, _, cx| set_theme(view, item, cx))
        }))
        .separator()
        .check("ツールのタイトルを表示", view.tool_titles_visible, true, |view, _, _| {
            view.tool_titles_visible = !view.tool_titles_visible;
            save_workspace(view);
        })
        .check("ステータスバーを表示", !view.status_bar_hidden, true, |view, _, _| {
            view.status_bar_hidden = !view.status_bar_hidden;
            save_workspace(view);
        })
        .check("シーンタブを常に表示", view.always_show_scene_tabs, true, |view, _, _| {
            view.always_show_scene_tabs = !view.always_show_scene_tabs;
            save_workspace(view);
        })
        .check("セリフを1行にまとめて表示", view.compact_dialogue, true, toggle_compact_dialogue)
        .check("アイテムパネルを左に配置", side == Some(workspace::InspectorDock::Left), true,
            |view, _, cx| set_inspector_dock(view, workspace::InspectorDock::Left, cx))
        .check("アイテムパネルを右に配置", side == Some(workspace::InspectorDock::Right), true,
            |view, _, cx| set_inspector_dock(view, workspace::InspectorDock::Right, cx))
        .separator()
        .item("レイアウトを保存…", true, save_layout_preset)
        .item("レイアウトを開く…", true, open_layout_preset)
        .item("レイアウトを初期化", true, reset_layout)
}

fn tools_menu(view: &Gallery) -> Builder {
    let enabled = |package| view.packages.enabled(package);
    let plugins = view.plugin_menu.iter().filter(|plugin| plugin.enabled).flat_map(|plugin| {
        plugin.manifest.commands.iter()
            .filter(move |command| !(plugin.manifest.voice && command.id == "voice"))
            .map(move |command| (plugin, command))
    });
    Builder::default()
        .fold(dock::PANES, |menu, pane| {
            menu.check(pane.title(), pane.visible(view), true, move |view, _, cx| pane.set_visible(view, !pane.visible(view), cx))
        })
        .separator()
        .check("プロキシを使ってプレビュー", preview_queue::proxy_enabled(view), true, preview_queue::toggle_proxy)
        .item("グラフエディター…", enabled("motion"), curves::open)
        .item("3Dカメラ…", enabled("camera"), camera::open)
        .item("モーショントラッキング…", enabled("acting"), tracking::open)
        .item("音声ミキサー…", enabled("audio"), mixer::open)
        .item("文字起こし（Whisper）…", enabled("transcription"), transcribe::open)
        .item("書き出しキュー…", enabled("publish"), render_queue::open)
        .separator()
        .item("制作ツール・外部連携…", true, production_tools::open)
        .item("Spine 立ち絵…", enabled("portrait"), spine::open)
        .item("OBS ホットキー…", enabled("recording"), obs_keys::open)
        .item("台本のクラウド同期…", enabled("dialogue"), cloud_sync::open)
        .item("プラグイン管理…", !view.plugin_busy, plugin_editor::open)
        .fold(plugins, |menu, (plugin, command)| {
            let label = format!("{} / {}…", plugin.manifest.plugin.name, command.name);
            let (id, command) = (plugin.manifest.plugin.id.clone(), command.id.clone());
            // Look the plugin up when chosen: an update can keep the title but change the manifest.
            menu.item(label, !view.plugin_busy, move |view, window, cx| {
                let Some(plugin) = view.plugin_menu.iter().find(|p| p.enabled && p.manifest.plugin.id == id).cloned() else { return };
                let Some(command) = plugin.manifest.commands.iter().find(|c| c.id == command).cloned() else { return };
                view.plugin_effect_index = None;
                plugin_editor::configure(view, plugin, command, window, cx);
            })
        })
        .separator()
        .item("キャラクター設定…", true, character_editor::open)
        .item("読み上げ辞書…", enabled("speech"), character_editor::open_pronunciation)
        .item("話者設定を読み込む…", true, |view, _, cx| load_voice_characters(view, cx))
        .separator()
        .item("セリフ・字幕一覧…", enabled("dialogue"), script_list::open)
        .item("台本を作成…", true, |view, window, cx| scenario_editor::open(view, Vec::new(), window, cx))
        .item("台本を開く…", true, dialogue::open_scenario_draft)
        .item("セリフ入力へ移動", true, |view, window, cx| focus_dialogue(view, window, cx))
        .separator()
        .item("欠落素材を再リンク…", enabled("library"), relink_editor::open)
        .item("口パク立ち絵を作成…", enabled("portrait") && can_create_mouth(view), mouth_editor::open)
        .item("書き出し…", true, export_dialog::open)
}

fn help_menu(view: &Gallery) -> Builder {
    Builder::default()
        .item("コマンド検索…", view.packages.enabled("workspace"), plugin_editor::search_commands)
        .item("基本操作…", true, |view, _, _| view.help_page = Some(HelpPage::QuickStart))
        .item("キーボードショートカット…", true, |view, _, _| view.help_page = Some(HelpPage::Shortcuts))
        .item("ショートカット設定を読み込む…", true, import_shortcuts)
        .item("既定のショートカットに戻す", true, reset_shortcuts)
}
