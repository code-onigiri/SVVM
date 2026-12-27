//! macOS keeps the editor menus in the system menu bar instead of the window.
use super::*;
use gpui::{Menu, MenuItem, SystemMenuType};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Index into the commands of the last menu bar handed to AppKit.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = svvm, no_json)]
pub(crate) struct NativeCommand(usize);

/// Gives an item its key equivalent. The binding's context never matches, so GPUI only uses it to
/// label the menu; the keystroke itself reaches the editor's key handler as before.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = svvm, no_json)]
pub(crate) struct NativeShortcut { label: SharedString, keys: SharedString }

const SHORTCUT_CONTEXT: &str = "svvm_menu_label";

/// Nothing listens for this, so AppKit greys the item out.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = svvm, no_json)]
struct DisabledCommand;

/// A greyed-out item that still shows its key equivalent.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = svvm, no_json)]
struct DisabledShortcut { label: SharedString, keys: SharedString }

type Run = Rc<dyn Fn(&mut Gallery, &mut Window, &mut Context<Gallery>)>;

#[derive(Default)]
pub(crate) struct NativeMenus {
    pub(crate) key: Option<u64>,
    commands: Vec<Run>,
    /// Command index, and whether the editor already handles the keystroke itself.
    shortcuts: HashMap<SharedString, (usize, bool)>,
    bound: HashSet<(bool, SharedString, SharedString)>,
}

/// A key equivalent in GPUI keystroke syntax, and whether the editor handles it.
#[derive(Clone, Hash)]
struct Keys(SharedString, bool);

enum Entry {
    Item { label: SharedString, enabled: bool, keys: Option<Keys>, run: Run },
    Separator,
    Services,
    Submenu(SharedString, Vec<Entry>),
}

#[derive(Default)]
struct Builder(Vec<Entry>);

impl Builder {
    fn item(mut self, label: impl Into<SharedString>, enabled: bool,
        run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static) -> Self {
        self.0.push(Entry::Item { label: label.into(), enabled, keys: None, run: Rc::new(run) });
        self
    }

    /// An item whose shortcut (in the editor's "Ctrl+Shift+S" notation) the editor already handles.
    fn keyed(self, label: impl Into<SharedString>, shortcut: Option<&str>, enabled: bool,
        run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static) -> Self {
        self.with_keys(label, shortcut.and_then(keystroke).map(|keys| Keys(keys, true)), enabled, run)
    }

    /// An item whose shortcut (in GPUI notation) only the menu handles.
    fn menu_keyed(self, label: impl Into<SharedString>, keys: &'static str, enabled: bool,
        run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static) -> Self {
        self.with_keys(label, Some(Keys(keys.into(), false)), enabled, run)
    }

    fn with_keys(mut self, label: impl Into<SharedString>, keys: Option<Keys>, enabled: bool,
        run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static) -> Self {
        self.0.push(Entry::Item { label: label.into(), enabled, keys, run: Rc::new(run) });
        self
    }

    // GPUI has no checked menu items, so the state goes into the title.
    fn check(self, label: &str, checked: bool, enabled: bool,
        run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static) -> Self {
        self.item(format!("{}{label}", if checked { "✓ " } else { "　 " }), enabled, run)
    }

    fn command(self, view: &Gallery,
        (command, label, shortcut, enabled): (EditorCommand, &'static str, Option<&'static str>, bool)) -> Self {
        let configured = configured_command_action(command).map(|action| view.shortcuts.label(action));
        self.keyed(label, configured.as_deref().or(shortcut), enabled,
            move |view, window, cx| run_editor_command(view, command, window, cx))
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
            Entry::Item { label, enabled, keys, .. } => (0, label, enabled, keys).hash(state),
            Entry::Separator => 1.hash(state),
            Entry::Services => 3.hash(state),
            Entry::Submenu(label, items) => {
                (2, label, items.len()).hash(state);
                hash(items, state);
            }
        }
    }
}

/// Converts the editor's "Ctrl+Shift+←" notation into a GPUI keystroke, if it uses Command.
fn keystroke(shortcut: &str) -> Option<SharedString> {
    let mut parts: Vec<&str> = shortcut.split('+').collect();
    let key = parts.pop()?;
    // Plain keys and Command+Tab never reach the window as menu key equivalents.
    if !parts.contains(&"Ctrl") || key.is_empty() || key.contains(['-', ' ']) || key.eq_ignore_ascii_case("tab") {
        return None;
    }
    let mut keys = String::new();
    for modifier in parts {
        keys.push_str(match modifier { "Ctrl" => "cmd-", "Shift" => "shift-", "Alt" => "alt-", _ => return None });
    }
    keys.push_str(&match key { "←" => "left".into(), "→" => "right".into(), "↑" => "up".into(), "↓" => "down".into(),
        key => key.to_ascii_lowercase() });
    // Shortcuts come from the user's settings, and GPUI panics on a binding it cannot parse.
    gpui::Keystroke::parse(&keys).ok()?;
    Some(keys.into())
}

fn items(entries: Vec<Entry>, menus: &mut NativeMenus) -> Vec<MenuItem> {
    entries.into_iter().map(|entry| match entry {
        Entry::Item { label, enabled: true, keys, run } => {
            menus.commands.push(run);
            let index = menus.commands.len() - 1;
            match keys {
                Some(Keys(keys, editor)) => {
                    menus.shortcuts.insert(label.clone(), (index, editor));
                    MenuItem::action(label.clone(), NativeShortcut { label, keys })
                }
                None => MenuItem::action(label, NativeCommand(index)),
            }
        }
        Entry::Item { label, keys: Some(Keys(keys, _)), .. } =>
            MenuItem::action(label.clone(), DisabledShortcut { label, keys }),
        Entry::Item { label, .. } => MenuItem::action(label, DisabledCommand),
        Entry::Separator => MenuItem::separator(),
        Entry::Services => MenuItem::os_submenu("サービス", SystemMenuType::Services),
        Entry::Submenu(name, entries) => MenuItem::submenu(Menu { name, items: items(entries, menus) }),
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
    let native = &mut view.native_menus;
    native.key = Some(key);
    native.commands.clear();
    native.shortcuts.clear();
    let menus: Vec<Menu> = menus.into_iter()
        .map(|(name, menu)| Menu { name: name.into(), items: items(menu.0, native) })
        .collect();
    let mut bindings = Vec::new();
    for item in &menus {
        collect_shortcuts(item, &mut bindings);
    }
    bindings.retain(|(enabled, label, keys, _)| native.bound.insert((*enabled, label.clone(), keys.clone())));
    cx.bind_keys(bindings.into_iter().map(|(.., binding)| binding));
    cx.set_menus(menus);
    register_window_menu();
}

fn collect_shortcuts(menu: &Menu, found: &mut Vec<(bool, SharedString, SharedString, gpui::KeyBinding)>) {
    for item in &menu.items {
        match item {
            MenuItem::Action { action, .. } => {
                let any = action.as_any();
                if let Some(shortcut) = any.downcast_ref::<NativeShortcut>() {
                    found.push((true, shortcut.label.clone(), shortcut.keys.clone(),
                        gpui::KeyBinding::new(&shortcut.keys, shortcut.clone(), Some(SHORTCUT_CONTEXT))));
                } else if let Some(shortcut) = any.downcast_ref::<DisabledShortcut>() {
                    found.push((false, shortcut.label.clone(), shortcut.keys.clone(),
                        gpui::KeyBinding::new(&shortcut.keys, shortcut.clone(), Some(SHORTCUT_CONTEXT))));
                }
            }
            MenuItem::Submenu(menu) => collect_shortcuts(menu, found),
            _ => {}
        }
    }
}

pub(crate) fn run_shortcut(view: &mut Gallery, action: &NativeShortcut, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(&(index, editor)) = view.native_menus.shortcuts.get(&action.label) else { return };
    // The editor's key handler has already seen this keystroke; running it again would repeat it.
    if editor && keyboard_event() { return; }
    run(view, &NativeCommand(index), window, cx);
}

fn keyboard_event() -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSApplication, NSEventType};
        objc2::MainThreadMarker::new()
            .and_then(|main_thread| NSApplication::sharedApplication(main_thread).currentEvent())
            .is_some_and(|event| event.r#type() == NSEventType::KeyDown)
    }
    #[cfg(not(target_os = "macos"))]
    false
}

pub(crate) fn run(view: &mut Gallery, &NativeCommand(index): &NativeCommand, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(run) = view.native_menus.commands.get(index).cloned() else { return };
    view.open_menu = None;
    run(view, window, cx);
    // Playback skips menu sync unless a command invalidates the cached checkmarks.
    if view.is_playing {
        view.native_menus.key = None;
    }
    cx.notify();
}

fn menus(view: &Gallery) -> Vec<(&'static str, Builder)> {
    use menu_ui::Header::*;
    let mut menus = vec![("SVVM", app_menu())];
    for header in view.inspector_profile().menus {
        if header == Help { menus.push((WINDOW_MENU, window_menu())); }
        menus.push(match header {
            File => ("ファイル", file_menu(view)),
            Edit => ("編集", edit_menu(view)),
            Layout => ("レイアウト", layout_menu(view)),
            Tools => ("ツール", tools_menu(view)),
            Help => ("ヘルプ", help_menu(view)),
        });
    }
    menus
}

fn app_menu() -> Builder {
    let mut menu = Builder::default()
        .item("SVVM について", true, |view, _, _| view.help_page = Some(HelpPage::About))
        .separator();
    menu.0.push(Entry::Services);
    menu.separator()
        .item("SVVM を隠す", true, |_, _, cx| cx.hide())
        .menu_keyed("ほかを隠す", "alt-cmd-h", true, |_, _, cx| cx.hide_other_apps())
        .item("すべてを表示", true, |_, _, cx| cx.unhide_other_apps())
        .separator()
        .menu_keyed("SVVM を終了", "cmd-q", true, |view, _, cx| view.request_quit(cx))
}

fn file_menu(view: &Gallery) -> Builder {
    let enabled = |package| view.packages.enabled(package);
    let selected = enabled("library") && view.selected_clip.is_some();
    let scenes = std::iter::once(view.project.title.clone())
        .chain(view.project.additional_scenes.iter().map(|scene| scene.title.clone()))
        .enumerate();
    Builder::default()
        .keyed("新規プロジェクト…", Some("Ctrl+N"), true, project_open::create)
        .keyed("プロジェクトを開く…", view.open_shortcut().then_some("Ctrl+O"), true, project_open::open)
        .item("PSD・OBS・AviUtl・音声合成を変換…", file_menu::can_convert(view), project_open::convert)
        .keyed("上書き保存", Some("Ctrl+S"), true, |view, window, cx| save_project(view, window, cx, false))
        .keyed("名前を付けて保存…", Some("Ctrl+Shift+S"), true, |view, window, cx| save_project(view, window, cx, true))
        .separator()
        .item("書き出し…", enabled("publish"), export_dialog::open)
        .item("動画設定…", true, project_open::edit_video_info)
        .item("素材を読み込む…", enabled("library"), |view, _, cx| open_media_import(view, None, "素材を読み込む", cx))
        .item("クリップボードの画像を追加", view.packages.enabled("library"), crate::media_import::paste_image)
        .check("複数素材を横に並べる", view.horizontal_media, enabled("library"), |view, _, _| {
            view.horizontal_media = !view.horizontal_media;
            save_workspace(view);
        })
        .item("欠落素材を再リンク…", enabled("library"), relink_editor::open)
        .separator()
        .item("YMM4互換コピーを保存…", enabled("interchange"), |view, _, cx| ymmp_actions::save_copy(view, false, cx))
        .item("YMM4用に素材もコピー（合成音声を固定）…", enabled("interchange"), |view, _, cx| ymmp_actions::save_copy(view, true, cx))
        .separator()
        .submenu("フレーム画像", Builder::default().fold(FRAME_IMAGE_ACTIONS, |menu, (label, extension, alpha)| {
            menu.item(label, enabled("publish"), move |view, _, cx| capture_current_frame(view, extension, alpha, cx))
        }))
        .submenu("字幕", Builder::default()
            .item("字幕を読み込む（SRT・SUB・SBV・VTT・LRC・ASS）…", enabled("text"), srt_actions::import)
            .item("字幕から音声を生成…", file_menu::can_import_voice(view, false), |view, _, cx| srt_actions::import_voice(view, false, cx))
            .item("YMMPのセリフを時刻どおりに再合成…", file_menu::can_import_voice(view, true), |view, _, cx| srt_actions::import_voice(view, true, cx))
            .item("字幕を書き出す（SRT・SUB・SBV・VTT・LRC・ASS）…", enabled("text"), srt_actions::export))
        .submenu("テンプレート", Builder::default()
            .item("選択をテンプレートとして保存…", selected, template_actions::save)
            .item("再生位置にテンプレートを挿入…", enabled("library"), template_actions::insert)
            .item("テンプレートの効果だけを追加…", selected && enabled("effects"), template_actions::add_effects)
            .item("シーンをテンプレートとして保存…", enabled("library"), |view, _, cx| template_actions::save_scene(view, view.active_scene_index, cx))
            .item("シーンテンプレートを挿入…", enabled("library"), template_actions::insert_scene))
        .submenu("シーン", Builder::default()
            .fold(scenes, |menu, (index, name)| menu.check(&name, index == view.active_scene_index, true, move |view, _, cx| {
                switch_active_scene(view, index, cx);
            }))
            .separator()
            .item("シーンを追加", true, |view, _, cx| create_scene(view, cx)))
        .fold((!view.recoveries.is_empty()).then(|| {
            Builder::default().fold(view.recoveries.iter(), |menu, entry| {
                let path = entry.path.clone();
                menu.item(entry.label(), true,
                    move |view, window, cx| project_open::load_recovery(view, &path, window, cx))
            })
        }), |menu, recoveries| menu.submenu("復旧データ", recoveries))
}

fn edit_menu(view: &Gallery) -> Builder {
    let enabled = |package| view.packages.enabled(package);
    use EditorCommand::*;
    let has_clip = view.selected_clip.is_some();
    let voice_clip = selected_clip_in_project(view)
        .is_some_and(|(_, clip)| clip.voice.is_some() || regenerate::editor_pair(&view.project, clip).is_some());
    let speakers = view.project.voice_characters.len() > 1;
    let scenes = view.project.additional_scenes.len();
    let command = |menu: Builder, entry| menu.command(view, entry);
    let preview = Builder::default()
        .command(view, (PlayPause, "再生 / 一時停止", None, true))
        .item("別ウィンドウでプレビュー", true, |view, _, cx| scene_preview::open(view, view.active_scene_index, cx))
        .check("リピート再生", view.repeat_preview, true, |view, window, cx| run_editor_command(view, ToggleRepeat, window, cx))
        .check("プレビューで吸着", view.preview_snap, true, |view, _, _| {
            view.preview_snap = !view.preview_snap;
            save_workspace(view);
        })
        .fold([
            (StopPlayback, "停止して先頭に戻る", None, true),
            (ReloadPlayer, "プレイヤーを再読み込み", Some("F5"), true),
            (SeekStart, "先頭に移動", None, true),
            (SeekEnd, "末尾に移動", None, true),
            (SeekEditPoint { forward: false }, "前の編集点へ", Some("Ctrl+←"), true),
            (SeekEditPoint { forward: true }, "次の編集点へ", Some("Ctrl+→"), true),
            (SeekDialogue { forward: false, review: false }, "前のセリフへ", Some("Ctrl+Shift+↑"), enabled("dialogue")),
            (SeekDialogue { forward: true, review: false }, "次のセリフへ", Some("Ctrl+Shift+↓"), enabled("dialogue")),
            (SeekDialogue { forward: false, review: true }, "前の校正待ち字幕へ", Some("Shift+PageUp"), enabled("dialogue")),
            (SeekDialogue { forward: true, review: true }, "次の校正待ち字幕へ", Some("Shift+PageDown"), enabled("dialogue")),
            (StepFrame { forward: false }, "前のフレームへ", None, true),
            (StepFrame { forward: true }, "次のフレームへ", None, true),
            (StepSecond { forward: false }, "1秒戻る", None, true),
            (StepSecond { forward: true }, "1秒進む", None, true),
        ], command)
        .separator()
        .fold([
            (PreviewSpeed { step: -1 }, "プレビューを遅くする", None, view.preview_speed > playback_clock::PREVIEW_SPEEDS[0].0),
            (PreviewSpeed { step: 1 }, "プレビューを速くする", None, view.preview_speed < playback_clock::PREVIEW_SPEEDS.last().unwrap().0),
            (PreviewSpeed { step: 0 }, "プレビューを等速に戻す", None, view.preview_speed != 100),
        ], command)
        .separator()
        .fold([
            (PreviewZoom { factor: Some(1.25) }, "プレビューを拡大", None, view.preview_zoom.is_none_or(|scale| scale < MAX_PREVIEW_ZOOM)),
            (PreviewZoom { factor: Some(0.8) }, "プレビューを縮小", None, view.preview_zoom.is_none_or(|scale| scale > 0.01)),
            (PreviewZoom { factor: None }, "プレビューをフィット", None, view.preview_zoom.is_some()),
        ], command);
    let items = Builder::default()
        .fold(item_commands(view), command)
        .separator()
        .item("アイテムのテキストを編集…", enabled("text") && (!view.inspector_visible || caption_edit_label(view).is_some()), focus_item_text_edit)
        .keyed("検索…", Some("Ctrl+F"), enabled("library"), |view, window, cx| search_editor::open(view, false, window, cx))
        .keyed("置換…", Some("Ctrl+H"), enabled("library"), |view, window, cx| search_editor::open(view, true, window, cx));
    let voice = Builder::default()
        .item("セリフ入力へ移動", enabled("dialogue"), |view, window, cx| focus_dialogue(view, window, cx))
        .item("キャラクター設定…", enabled("speech"), character_editor::open)
        .item("音声をボイスとして追加…", enabled("dialogue") && enabled("recording") && !view.dialogue_busy, dialogue::import_recording)
        .item("キャラクターの既定値に反映…", enabled("speech") && voice_clip, character_editor::from_voice)
        .fold(dialogue::RESTORE, |menu, (label, part)| {
            menu.item(label, enabled("dialogue") && has_clip && view.project.voice_characters.values()
                .any(|profile| profile.defaults().is_some_and(|d| d.has(part))),
                move |view, window, cx| dialogue::restore(view, part, window, cx))
        })
        .item("字幕をテキストに分離", enabled("dialogue") && enabled("text") && dialogue::can_separate(view), dialogue::separate)
        .item("ボイスから表情アイテムを作成", enabled("dialogue") && enabled("portrait") && voice_clip, dialogue::create_faces)
        .separator()
        .fold([("話者を順に切り替え", false, true), ("前の話者へ", true, false), ("次の話者へ", false, false)],
            |menu, (label, prev, wrap)| menu.item(label, enabled("dialogue") && speakers, move |view, _, cx| dialogue::change_speaker(view, prev, wrap, cx)))
        .with_keys(format!("{}追加してシーク", if view.seek_after_voice { "✓ " } else { "　 " }),
            keystroke("Ctrl+M").map(|keys| Keys(keys, true)), enabled("dialogue"), |view, _, cx| dialogue::toggle_seek(view, cx));
    let timeline = Builder::default()
        .item("シーンを追加", true, |view, _, cx| create_scene(view, cx))
        .item("シーンの名前を変更", true, |view, window, cx| field_editor::open(view, view.active_scene_index, window, cx))
        .fold([
            (SwitchScene { forward: false }, "前のシーンを選択", Some("Ctrl+PageUp"), adjacent_scene(view.active_scene_index, scenes, false).is_some()),
            (SwitchScene { forward: true }, "次のシーンを選択", Some("Ctrl+PageDown"), adjacent_scene(view.active_scene_index, scenes, true).is_some()),
            (ResizeLayer { taller: true }, "レイヤーを高くする", None, view.layer_height < MAX_LAYER_HEIGHT),
            (ResizeLayer { taller: false }, "レイヤーを低くする", None, view.layer_height > 14.),
        ], command);
    Builder::default()
        .command(view, (Undo, "元に戻す", None, view.history.can_undo()))
        .command(view, (Redo, "やり直す", None, view.history.can_redo()))
        .separator()
        .submenu("プレビュー操作", preview)
        .submenu("アイテム操作", items)
        .submenu("ボイス操作", voice)
        .submenu("タイムライン", timeline)
}

fn layout_menu(view: &Gallery) -> Builder {
    let side = view.dock.inspector_side();
    Builder::default()
        .submenu("テーマ", Builder::default()
            .check("システムに合わせる", view.follow_system_theme, true, toggle_system_theme)
            .separator()
            .fold(ThemeKind::ALL, |menu, item| {
                let checked = !view.follow_system_theme && view.theme == item;
                menu.check(item.name(), checked, true, move |view, _, cx| set_theme(view, item, cx))
            }))
        .separator()
        .submenu("UI・プロパティの表示", Builder::default()
            .fold(view.inspector_profiles.profiles.iter().enumerate(), |menu, (i, profile)| {
                menu.check(&profile.label, view.inspector_profile_index == i, true, move |view, _, _| view.choose_inspector(i))
            }))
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
        .check("セリフを1行にまとめて表示", view.compact_dialogue, view.packages.enabled("dialogue"), toggle_compact_dialogue)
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
        .item("3Dワークスペース", enabled("composite"), crate::preview_position::Workspace::open)
        .item("ノードエディター", enabled("composite"), crate::preview_position::Workspace::open_nodes)
        .fold(dock::PANES, |menu, pane| {
            let available = match pane {
                EditorPane::Dialogue => enabled("dialogue"),
                EditorPane::Media => enabled("library"),
                EditorPane::Nodes | EditorPane::NodeSettings => crate::preview_position::Workspace::node_mode(view),
                EditorPane::Studio => crate::preview_position::Workspace::visible(view),
                _ => true,
            };
            menu.check(pane.title(), pane.visible(view), available, move |view, _, cx| pane.set_visible(view, !pane.visible(view), cx))
        })
        .separator()
        .check("プロキシを使ってプレビュー", preview_queue::proxy_enabled(view), true, preview_queue::toggle_proxy)
        .check("FFmpegのみでプレビュー", preview_queue::ffmpeg_only(view), true, preview_queue::toggle_backend)
        .fold(NATIVE_EDITORS, |menu, &(id, label, run)| menu.item(label, enabled(id), run))
        .separator()
        .item("制作ツール・外部連携…", true, production_tools::open)
        .fold(NATIVE_CONNECTIONS, |menu, &(id, label, run)| menu.item(label, enabled(id), run))
        .item("プラグイン管理…", true, plugin_editor::open)
        .fold(plugins, |menu, (plugin, command)| {
            let label = format!("{} / {}…", plugin.manifest.plugin.name, command.name);
            menu.item(label, !view.plugin_busy, plugin_editor::menu_action(plugin, command))
        })
        .separator()
        .item("キャラクター設定…", enabled("speech"), character_editor::open)
        .item("読み上げ辞書…", enabled("speech"), character_editor::open_pronunciation)
        .item("話者設定を読み込む…", enabled("speech"), |view, _, cx| load_voice_characters(view, cx))
        .separator()
        .item("セリフ・字幕一覧…", enabled("dialogue"), script_list::open)
        .item("台本を作成…", enabled("dialogue"), |view, window, cx| scenario_editor::open(view, Vec::new(), window, cx))
        .item("台本を開く…", enabled("dialogue"), dialogue::open_scenario_draft)
        .item("セリフ入力へ移動", enabled("dialogue"), |view, window, cx| focus_dialogue(view, window, cx))
        .separator()
        .item("欠落素材を再リンク…", enabled("library"), relink_editor::open)
        .item("口パク立ち絵を作成…", enabled("portrait") && can_create_mouth(view), mouth_editor::open)
        .item("書き出し…", enabled("publish"), export_dialog::open)
}

const WINDOW_MENU: &str = "ウィンドウ";

#[derive(Clone, Copy)]
enum WindowOp { Close, Minimize, Zoom, FullScreen, BringAllToFront }

/// AppKit adds tiling and the list of open windows around these items.
fn window_menu() -> Builder {
    let op = |op| move |_: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>| {
        // Closing the editor runs its close handler, which needs the editor that is running this item.
        cx.defer(move |_| apply(op));
    };
    Builder::default()
        .menu_keyed("閉じる", "cmd-w", true, op(WindowOp::Close))
        .item("しまう", true, op(WindowOp::Minimize))
        .item("拡大／縮小", true, op(WindowOp::Zoom))
        .menu_keyed("フルスクリーンにする／解除", "ctrl-cmd-f", true, op(WindowOp::FullScreen))
        .separator()
        .item("すべてを手前に移動", true, op(WindowOp::BringAllToFront))
}

#[cfg(target_os = "macos")]
fn apply(op: WindowOp) {
    use objc2_app_kit::NSApplication;
    let Some(main_thread) = objc2::MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main_thread);
    if let WindowOp::BringAllToFront = op {
        app.arrangeInFront(None);
        return;
    }
    let Some(window) = app.keyWindow() else { return };
    match op {
        WindowOp::Close => window.performClose(None),
        WindowOp::Minimize => window.miniaturize(None),
        WindowOp::Zoom => window.zoom(None),
        WindowOp::FullScreen => window.toggleFullScreen(None),
        WindowOp::BringAllToFront => {}
    }
}

#[cfg(not(target_os = "macos"))]
fn apply(_: WindowOp) {}

/// Lets AppKit add the window list and its own window commands to the menu.
#[cfg(target_os = "macos")]
fn register_window_menu() {
    use objc2_app_kit::NSApplication;
    let Some(main_thread) = objc2::MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main_thread);
    let menu = app.mainMenu()
        .and_then(|menu| menu.itemWithTitle(&objc2_foundation::NSString::from_str(WINDOW_MENU)))
        .and_then(|item| item.submenu());
    let Some(menu) = menu else { return };
    app.setWindowsMenu(Some(&menu));
    // AppKit only adds its own full screen item to the first menu it sees, and the menus are rebuilt,
    // so the menu keeps SVVM's item instead.
    for item in menu.itemArray().iter() {
        if item.action() == Some(objc2::sel!(toggleFullScreen:)) { menu.removeItem(&item); }
    }
}

#[cfg(not(target_os = "macos"))]
fn register_window_menu() {}

fn help_menu(view: &Gallery) -> Builder {
    Builder::default()
        .item("セットアップの確認…", true, setup::open)
        .item("コマンド検索…", view.packages.enabled("workspace"), plugin_editor::search_commands)
        .item("基本操作…", true, |view, _, _| view.help_page = Some(HelpPage::QuickStart))
        .item("キーボードショートカット…", true, |view, _, _| view.help_page = Some(HelpPage::Shortcuts))
        .item("ショートカット設定を読み込む…", view.packages.enabled("workspace"), import_shortcuts)
        .item("既定のショートカットに戻す", view.packages.enabled("workspace"), reset_shortcuts)
}

#[cfg(test)]
mod tests {
    use super::keystroke;

    #[test]
    fn menu_keystrokes_need_command() {
        assert_eq!(keystroke("Ctrl+Shift+S").as_ref().map(|keys| keys.as_ref()), Some("cmd-shift-s"));
        assert_eq!(keystroke("Ctrl+Alt+Shift+←").as_ref().map(|keys| keys.as_ref()), Some("cmd-alt-shift-left"));
        assert_eq!(keystroke("Ctrl+PageDown").as_ref().map(|keys| keys.as_ref()), Some("cmd-pagedown"));
        assert_eq!(keystroke("Ctrl+Z").as_ref().map(|keys| keys.as_ref()), Some("cmd-z"));
        assert_eq!(keystroke("Space"), None);
        assert_eq!(keystroke("Shift+Delete"), None);
        assert_eq!(keystroke("Ctrl+Tab"), None);
        assert_eq!(keystroke("Ctrl+Page-Down"), None);
        assert_eq!(keystroke("Ctrl+Page Down"), None);
    }
}
