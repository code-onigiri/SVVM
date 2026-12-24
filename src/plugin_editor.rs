use super::{Gallery, bind_dialog_action, dialog_checkbox, file_button, item_color_editor::Picker};
use crate::plugins::{self, Command, Plugin};
use dynamic_aero2_for_gpui::{
    Palette, controls,
    text_input::{TextInput, TextInputEvent},
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, PathPromptOptions, Subscription, WeakEntity, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use serde_json::{Map, Value};
use std::path::PathBuf;

mod inputs;

enum Page {
    Manager,
    Configure { plugin: Plugin, command: Command },
}
#[derive(Clone)]
enum Confirm {
    Enable,
    Disable,
    Remove,
    Rollback(String),
}

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    page: Page,
    plugins: Vec<Plugin>,
    preferences: std::collections::HashMap<String, bool>,
    versions: std::collections::HashMap<String, Vec<String>>,
    catalog: Vec<plugins::catalog::Entry>,
    fields: Vec<(String, Entity<TextInput>, Subscription)>,
    search: Entity<TextInput>,
    _search_subscription: Option<Subscription>,
    category: Option<String>,
    source_parameters: Option<Value>,
    curve_frame: u64,
    inputs: Option<inputs::Bindings>,
    basic: bool,
    colors: Vec<(usize, Picker)>,
    installing: bool,
    pub(super) error: Option<String>,
    confirm: Option<(String, Confirm)>,
}

#[derive(Default)]
pub(crate) struct Panels {
    open: Vec<Panel>,
    pending: Option<String>,
}

struct Panel {
    id: String,
    edit: Edit,
}

struct PanelWindow {
    owner: WeakEntity<Gallery>,
    id: String,
    owner_released: bool,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.fields.iter().any(|(_, field, _)| field.read(cx).is_composing())
    }
}

fn archived_versions(installed: &[Plugin]) -> std::collections::HashMap<String, Vec<String>> {
    installed.iter().filter_map(|plugin| {
        let info = &plugin.manifest.plugin;
        let mut versions = plugins::registry::versions(&info.id).ok()?;
        versions.retain(|version| version != &info.version);
        versions.sort_by(|a, b| plugins::catalog::is_newer(b, a).cmp(&plugins::catalog::is_newer(a, b)));
        Some((info.id.clone(), versions))
    }).collect()
}

pub(super) fn search_commands(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    open(view, window, cx);
    if let Some(edit) = &view.plugin_edit {
        window.focus(&edit.search.read(cx).focus_handle(cx));
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.open_menu = None;
    let ((installed, preferences), error) = match plugins::registry::list_with_preferences() {
        Ok(snapshot) => (snapshot, None),
        Err(error) => (Default::default(), Some(error)),
    };
    view.plugin_edit = Some(Edit {
        focus: cx.focus_handle(),
        page: Page::Manager,
        versions: archived_versions(&installed),
        plugins: installed,
        preferences,
        catalog: Vec::new(),
        fields: Vec::new(),
        search: cx.new(|cx| TextInput::new(String::new(), view.theme, cx).with_placeholder("編集コマンド・プラグイン名・説明・IDで検索")),
        _search_subscription: None,
        category: None,
        source_parameters: None,
        curve_frame: 0,
        inputs: None,
        basic: false,
        colors: Vec::new(),
        installing: false,
        error,
        confirm: None,
    });
    if let Some(edit) = &mut view.plugin_edit {
        let input = edit.search.clone();
        edit._search_subscription = Some(cx.observe(&input, |_, _, cx| cx.notify()));
    }
    window.focus(&view.plugin_edit.as_ref().unwrap().focus);
    cx.notify();
}

fn refresh_catalog(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.plugin_edit else { return };
    if edit.installing { return; }
    edit.installing = true;
    edit.error = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async { plugins::catalog::load() }).await;
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.plugin_edit {
                edit.installing = false;
                match result {
                    Ok(catalog) => {
                        edit.catalog = catalog;
                        edit.category = None;
                        edit.error = None;
                    }
                    Err(error) => edit.error = Some(error),
                }
                cx.notify();
            }
        });
    }).detach();
}

pub(super) fn install_file(view: &mut Gallery, path: PathBuf, window: &mut Window, cx: &mut Context<Gallery>) {
    open(view, window, cx);
    install(view, path, cx);
}

fn install(view: &mut Gallery, path: PathBuf, cx: &mut Context<Gallery>) {
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svvmp")) {
        if let Some(edit) = &mut view.plugin_edit {
            edit.error = Some(".svvmp ファイルを選択してください。".into());
        }
        cx.notify();
        return;
    }
    install_async(view, move || plugins::registry::install(&path), cx);
}

fn install_async(
    view: &mut Gallery,
    run: impl FnOnce() -> Result<Plugin, String> + Send + 'static,
    cx: &mut Context<Gallery>,
) {
    let Some(edit) = &mut view.plugin_edit else { return };
    if edit.installing || !matches!(edit.page, Page::Manager) {
        return;
    }
    edit.installing = true;
    edit.confirm = None;
    edit.error = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { run().and_then(|_| plugins::registry::list_with_preferences()) })
            .await;
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.plugin_edit {
                edit.installing = false;
                match result {
                    Ok((plugins, preferences)) => {
                        edit.preferences = preferences;
                        edit.versions = archived_versions(&plugins);
                        view.plugin_menu = plugins.clone();
                        edit.plugins = plugins;
                        crate::media_bin::refresh_templates(view, cx);
                        crate::preview_queue::invalidate_cache();
                        crate::schedule_preview(view, cx);
                    }
                    Err(error) => edit.error = Some(error),
                }
                cx.notify();
            }
        });
    })
    .detach();
}

pub(super) fn configure(
    view: &mut Gallery,
    plugin: Plugin,
    command: Command,
    window: &mut Window,
    cx: &mut Context<Gallery>,
) {
    let mut values = plugins::load_parameters(&plugin, &command);
    let mut source_parameters = None;
    if command.kind == "shader" && !command.generator {
        if let Some(effect) = plugins::live::selected_row(view)
            && effect.plugin == plugin.manifest.plugin.id
            && effect.command == command.id
        {
            source_parameters = Some(effect.parameters.clone());
            values = effect.parameters;
        }
    }
    if view.plugin_effect_index.is_none() {
        view.plugin_effect_index = super::selected_clip_in_project(view)
            .map(|(_, clip)| clip.plugin_effect.as_ref().map_or(0, |effect| effect.stack.len() + 1));
    }
    let frame = super::selected_clip_in_project(view)
        .map(|(_, clip)| view.project.current_frame.saturating_sub(clip.start_frame).min(clip.duration_frames.saturating_sub(1)))
        .unwrap_or(0);
    let focus = cx.focus_handle();
    let mut colors = Vec::new();
    let fields = command
        .parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| {
            let text = display_parameter(values.get(&parameter.id).unwrap_or(&parameter.default), frame, parameter.kind == "int");
            let field = cx.new(|cx| TextInput::new(text, view.theme, cx).with_height(28.));
            if parameter.kind == "color" {
                colors.push((index, Picker::new(&field, cx)));
            }
            let target = focus.clone();
            let subscription = cx.subscribe_in(&field, window, move |view, _, event, window, cx| match event {
                TextInputEvent::Submit => submit(view, &target, false, window, cx),
                TextInputEvent::Cancel => dismiss(view, &target, window, cx),
            });
            (parameter.id.clone(), field, subscription)
        })
        .collect::<Vec<_>>();
    view.open_menu = None;
    let first = command
        .parameters
        .iter()
        .zip(&fields)
        .find(|(p, _)| !matches!(p.kind.as_str(), "choice" | "bool"))
        .map(|(_, (_, field, _))| field.read(cx).focus_handle(cx));
    window.focus(first.as_ref().unwrap_or(&focus));
    let inputs = inputs::Bindings::new(view, &command, source_parameters.as_ref());
    let id = format!("{}:{}", plugin.manifest.plugin.id, command.id);
    view.plugin_panels.open.retain(|p| p.id != id);
    crate::clear_plugin_preview(view, cx);
    view.plugin_edit = Some(Edit {
        focus,
        page: Page::Configure { plugin, command },
        plugins: Vec::new(),
        preferences: Default::default(),
        versions: Default::default(),
        catalog: Vec::new(),
        fields,
        search: cx.new(|cx| TextInput::new(String::new(), view.theme, cx)),
        _search_subscription: None,
        category: None,
        source_parameters,
        curve_frame: frame,
        inputs,
        basic: false,
        colors,
        installing: false,
        error: None,
        confirm: None,
    });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.plugin_edit.as_ref().is_some_and(|e| e.installing) {
        return;
    }
    view.plugin_edit = None;
    view.plugin_effect_index = None;
    crate::clear_plugin_preview(view, cx);
    window.focus(&view.focus_handle);
    cx.notify();
}

fn display_value(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Object(object) if object.contains_key("from") && object.contains_key("to") => {
            format!("{} -> {}", display_value(&object["from"]), display_value(&object["to"]))
        }
        Value::Null => String::new(),
        _ => value.to_string(),
    }
}

fn display_parameter(value: &Value, frame: u64, integer: bool) -> String {
    if value.get("keyframes").is_some() && let Some(value) = plugins::live::parameter_at(value, frame) {
        return if integer { value.round().to_string() } else { value.to_string() };
    }
    display_value(value)
}

fn toggle_action(preferences: &std::collections::HashMap<String, bool>, id: &str) -> Confirm {
    if preferences.get(id) == Some(&true) { Confirm::Disable } else { Confirm::Enable }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_command_is_searchable_and_keeps_ungrouped_fields_editable() {
        let command: Command = serde_json::from_value(serde_json::json!({
            "id":"title", "name":"Title", "kind":"panel", "entry":"title.lua",
            "layout":[{"title":"Typography", "fields":["size","font"]}],
            "parameters":[
                {"id":"text","name":"Caption","type":"string","default":"hello"},
                {"id":"font","name":"Font","type":"string","default":"sans"},
                {"id":"size","name":"Size","type":"int","default":30}
            ]
        })).unwrap();
        assert!(matches_command(&command, "typography"));
        assert_eq!(field_order(&command), [(2, Some("Typography")), (1, None), (0, None)]);
    }

    #[test]
    fn manager_can_revoke_a_saved_grant_without_an_active_plugin() {
        let preferences = std::collections::HashMap::from([("blocked".into(), true), ("off".into(), false)]);
        assert!(matches!(toggle_action(&preferences, "blocked"), Confirm::Disable));
        assert!(matches!(toggle_action(&preferences, "off"), Confirm::Enable));
        assert!(matches!(toggle_action(&preferences, "new"), Confirm::Enable));
    }

    #[test]
    fn keyframe_display_uses_interpolated_current_value() {
        let value = serde_json::json!({"keyframes":[{"frame":4,"value":2.0},{"frame":8,"value":6.0}]});
        assert_eq!(display_parameter(&value, 6, false), "4");
        assert_eq!(display_parameter(&value, 0, false), "2");
        assert_eq!(display_parameter(&value, 8, true), "6");
    }
}

fn picker(focus: FocusHandle, id: String, cx: &mut Context<Gallery>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("プラグイン入力ファイルを選択".into()),
    });
    cx.spawn(async move |this, cx| {
        let result = receiver
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result.map_err(|error| error.to_string()));
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = target_edit(view, &focus) {
                match result {
                    Ok(Some(mut paths)) => {
                        if let (Some(path), Some((_, field, _))) =
                            (paths.pop(), edit.fields.iter().find(|(key, _, _)| key == &id))
                        {
                            field.update(cx, |input, cx| input.set_text(path.to_string_lossy().into_owned(), cx));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => edit.error = Some(error),
                }
                cx.notify();
            }
        });
    })
    .detach();
}

fn set_confirm(view: &mut Gallery, id: &str, action: Confirm, window: &mut Window, cx: &mut Context<Gallery>) {
    if let Some(edit) = &mut view.plugin_edit {
        window.focus(&edit.focus);
        edit.confirm = Some((id.to_owned(), action));
        cx.notify();
    }
}
fn perform_confirm(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.plugin_edit else { return };
    window.focus(&edit.focus);
    let Some((id, action)) = edit.confirm.take() else {
        return;
    };
    let result = match &action {
        Confirm::Enable => plugins::registry::set_enabled(&id, true),
        Confirm::Disable => plugins::registry::set_enabled(&id, false),
        Confirm::Remove => plugins::registry::uninstall(&id),
        Confirm::Rollback(version) => plugins::registry::rollback(&id, version).map(|_| ()),
    };
    if result.is_ok() {
        crate::preview_queue::invalidate_cache();
        crate::schedule_preview(view, cx);
    }
    let panels_changed = result.is_ok()
        && matches!(&action, Confirm::Disable | Confirm::Remove | Confirm::Rollback(_));
    if panels_changed {
        view.plugin_panels.open.retain(
            |panel| !matches!(&panel.edit.page, Page::Configure { plugin, .. } if plugin.manifest.plugin.id == id),
        );
        crate::clear_plugin_preview(view, cx);
    }
    let result = result.and_then(|()| plugins::registry::list_with_preferences());
    if let Some(edit) = &mut view.plugin_edit {
        match result {
            Ok((plugins, preferences)) => {
                edit.preferences = preferences;
                edit.versions = archived_versions(&plugins);
                view.plugin_menu = plugins.clone();
                edit.plugins = plugins;
                edit.error = None;
                crate::media_bin::refresh_templates(view, cx);
            }
            Err(error) => edit.error = Some(error),
        }
    }
    cx.notify();
}

pub(super) fn window_title(edit: &Edit) -> &'static str {
    match edit.page {
        Page::Manager => "SVVM — プラグイン管理",
        Page::Configure { .. } => "SVVM — プラグインを設定",
    }
}

pub(super) fn dialog(edit: &Edit, packages: &crate::packages::Packages, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let body = match &edit.page {
        Page::Manager => manager_body(edit, packages, palette, cx),
        Page::Configure { plugin, command } => configure_body(edit, plugin, command, palette, cx),
    };
    div().absolute().inset_0().occlude()
                .id("plugin-editor")
                .track_focus(&edit.focus)
                .tab_index(-1)
                .tab_stop(false)
                .tab_group()
                .flex()
                .flex_col()
                .bg(palette.surface)
                .when(edit.installing, |panel| panel.child(div().text_color(palette.muted).child("カタログを確認しています…")))
                .children(edit.error.iter().map(|error| {
                    div()
                        .p(px(10.))
                        .text_size(px(12.))
                        .text_color(palette.foreground)
                        .child(error.clone())
                }))
                .child(
                    div()
                        .id("plugin-editor-content")
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .p(px(12.))
                        .text_size(px(12.))
                        .child(body),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(6.))
                        .p(px(10.))
                        .when(!edit.installing, |row| {
                            row.child(file_button(
                                "閉じる",
                                "close-plugin-editor",
                                palette,
                                cx.listener(|view, _, window, cx| cancel(view, window, cx)),
                            ))
                        })
                        .when(matches!(edit.page, Page::Configure { .. }), |row| {
                            row.child(file_button("ピン留め", "pin-plugin-panel", palette, cx.listener(pin)))
                                .child(actions(edit, palette, cx))
                        }),
                )
}

fn manager_body(edit: &Edit, packages: &crate::packages::Packages, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let mut panel = div().flex().flex_col().gap(px(8.));
    if edit.installing {
        return panel.child("インストールしています…");
    }
    panel = panel.child(file_button(
        ".svvmp ファイルを選択してインストール…",
        "install-plugin-file",
        palette,
        cx.listener(|_, _, _, cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("SVVMプラグイン（.svvmp）をインストール".into()),
            });
            cx.spawn(async move |this, cx| {
                let result = receiver
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result.map_err(|error| error.to_string()));
                match result {
                    Ok(Some(mut paths)) => {
                        if let Some(path) = paths.pop() {
                            let _ = this.update(cx, |view, cx| install(view, path, cx));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = this.update(cx, |view, cx| {
                            if let Some(edit) = &mut view.plugin_edit {
                                edit.error = Some(error);
                                cx.notify();
                            }
                        });
                    }
                }
            })
            .detach();
        }),
    ));
    panel = panel
        .child(div().flex().items_center().gap(px(6.))
            .child(div().flex_1().child(edit.search.clone()))
            .child(file_button("更新を確認", "refresh-plugin-catalog", palette,
                cx.listener(|view, _, _, cx| refresh_catalog(view, cx)))));
    let query = edit.search.read(cx).text().trim().to_lowercase();
    if query.is_empty() {
        panel = panel.child(packages.panel(palette, cx));
    } else if packages.enabled("workspace") {
        for (action, id, label) in crate::shortcuts::Action::ALL {
            if label.contains(&query) || id.contains(&query) {
                panel = panel.child(file_button(label, id, palette, cx.listener(move |view, _, window, cx| {
                    cancel(view, window, cx);
                    crate::run_editor_command(view, crate::shortcut_command(action), window, cx);
                })));
            }
        }
    }
    panel = panel.child(controls::menu_group_label("インストール済み", palette.theme()));
    if edit.plugins.is_empty() {
        panel = panel.child(
            div()
                .text_color(palette.muted)
                .child("インストール済みプラグインはありません。"),
        );
    }
    for (index, plugin) in edit.plugins.iter().enumerate() {
        let info = &plugin.manifest.plugin;
        let matches_plugin = query.is_empty() || [&info.name, &info.id, &info.description]
            .iter().any(|s| s.to_lowercase().contains(&query));
        let visible = |command: &Command| {
            !(plugin.manifest.voice && command.id == "voice")
                && (matches_plugin || matches_command(command, &query))
        };
        if !matches_plugin && !plugin.manifest.commands.iter().any(visible) {
            continue;
        }
        let id = plugin.manifest.plugin.id.clone();
        let name = plugin.manifest.plugin.name.clone();
        let description = plugin.manifest.plugin.description.clone();
        let action = toggle_action(&edit.preferences, &id);
        let enabled = matches!(action, Confirm::Disable);
        let remove_id = id.clone();
        let rollback_id = id.clone();
        let older_versions = edit.versions.get(&id).map(Vec::as_slice).unwrap_or_default();
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .border_1()
                .border_color(palette.border)
                .p(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(name))
                        .child(
                            div()
                                .text_color(palette.muted)
                                .child(format!("{}  v{}", id, plugin.manifest.plugin.version)),
                        )
                        .when(enabled && !plugin.enabled, |row| {
                            row.child(if plugins::safe_mode() {
                                "有効（セーフモードのため停止中）"
                            } else {
                                "有効（依存プラグインが利用できないため停止中）"
                            })
                        })
                        .when(plugin.manifest.plugin.api_version == 2, |row| {
                            let info = &plugin.manifest.plugin;
                            row.child(format!("権限: {} / 依存: {}", info.permissions.join(", "), info.dependencies.join(", ")))
                        })
                        .when(edit.catalog.iter().any(|entry| entry.id == id && plugins::catalog::is_newer(&entry.version, &plugin.manifest.plugin.version)), |row| {
                            row.child(div().text_color(palette.foreground).child("更新あり"))
                        })
                        .when(!description.is_empty(), |row| {
                            row.child(div().text_color(palette.muted).child(description))
                        }),
                )
                .when(!older_versions.is_empty(), |row| {
                    row.child(div().flex().flex_wrap().gap(px(4.)).children(older_versions.iter().cloned().map(|version| {
                        let id = rollback_id.clone();
                        bind_dialog_action(
                            controls::button(gpui::SharedString::from(format!("rollback-plugin-{index}-{version}")), format!("戻す v{version}"), palette.theme()),
                            palette,
                            cx.listener(move |view, _, window, cx| {
                                set_confirm(view, &id, Confirm::Rollback(version.clone()), window, cx);
                            }),
                        )
                    })))
                })
                .child(bind_dialog_action(
                    controls::button(
                        ("toggle-plugin", index),
                        if enabled { "無効化" } else { "有効化" },
                        palette.theme(),
                    ),
                    palette,
                    cx.listener(move |view, _, window, cx| set_confirm(view, &id, action.clone(), window, cx)),
                ))
                .child(bind_dialog_action(
                    controls::button(("remove-plugin", index), "削除", palette.theme()),
                    palette,
                    cx.listener(move |view, _, window, cx| {
                        set_confirm(view, &remove_id, Confirm::Remove, window, cx)
                    }),
                )),
        );
        if plugin.manifest.plugin.capabilities.iter().any(|capability| capability == "presets") {
            panel = panel.child(div().text_color(palette.muted).child("プリセットを提供します"));
        } else if plugin.manifest.commands.is_empty() {
            panel = panel.child(div().text_color(palette.muted).child("コマンドはありません"));
        }
        if plugin.enabled {
            for (i, command) in plugin.manifest.commands.iter().enumerate().filter(|(_, c)| visible(c)) {
                panel = panel.child(div().flex().items_center().gap(px(6.))
                    .child(file_button(
                        command.name.clone(),
                        gpui::SharedString::from(format!("plugin-command-{index}-{i}")),
                        palette,
                        cx.listener(move |view, _, window, cx| {
                            let Some(plugin) = view.plugin_edit.as_ref().and_then(|e| e.plugins.get(index)) else { return };
                            let Some(command) = plugin.manifest.commands.get(i) else { return };
                            let (plugin, command) = (plugin.clone(), command.clone());
                            configure(view, plugin, command, window, cx);
                        }),
                    ))
                    .child(div().flex_1().text_color(palette.muted)
                        .child(format!("{} · {}  {}", command.kind, command.id, command.description))));
            }
        }
    }
    if let Some((id, action)) = &edit.confirm {
        let external = edit
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.plugin.id == *id)
            .is_some_and(|plugin| {
                plugin
                    .manifest
                    .commands
                    .iter()
                    .any(|command| command.kind == "external")
            });
        let rollback;
        let label = match action {
            Confirm::Enable if external => {
                "このプラグインを信頼して有効化しますか？外部コマンドはこのユーザーの権限で実行されます。"
            }
            Confirm::Enable => "このプラグインを有効にしますか？",
            Confirm::Disable => "このプラグインを無効にしますか？",
            Confirm::Remove => "現在のバージョンを削除しますか？保存済みの旧バージョンは残ります。",
            Confirm::Rollback(version) => {
                rollback = format!("v{version} に戻しますか？復元後は再度有効にしてください。");
                &rollback
            }
        };
        return div().child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .border_1()
                .border_color(palette.border)
                .p(px(8.))
                .child(format!("{id}: {label}"))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(file_button(
                            "確認",
                            "confirm-plugin-action",
                            palette,
                            cx.listener(|view, _, window, cx| perform_confirm(view, window, cx)),
                        ))
                        .child(file_button(
                            "キャンセル",
                            "cancel-plugin-action",
                            palette,
                            cx.listener(|view, _, window, cx| {
                                if let Some(edit) = &mut view.plugin_edit {
                                    window.focus(&edit.focus);
                                    edit.confirm = None;
                                    cx.notify();
                                }
                            }),
                        )),
                ),
        );
    }
    panel = panel.child(controls::menu_group_label("カタログ", palette.theme()));
    if edit.catalog.is_empty() {
        return panel.child(div().text_color(palette.muted).child("「更新を確認」でカタログを読み込みます。"));
    }
    panel = panel.child(file_button(
        "すべてのカテゴリ",
        "plugin-category-all",
        palette,
        cx.listener(|view, _, _, cx| {
            if let Some(edit) = &mut view.plugin_edit { edit.category = None; cx.notify(); }
        }),
    ));
    let mut categories: Vec<_> = edit.catalog.iter().map(|entry| entry.category.clone()).collect();
    categories.sort();
    categories.dedup();
    panel = panel.child(div().flex().flex_wrap().gap(px(4.)).children(categories.iter().enumerate().map(|(index, category)| {
        let selected = edit.category.as_ref() == Some(category);
        let value = category.clone();
        bind_dialog_action(
            controls::button_with_state(("plugin-category", index), category.clone(), palette.theme(),
                controls::ButtonState { selected, ..Default::default() }),
            palette,
            cx.listener(move |view, _, _, cx| {
                if let Some(edit) = &mut view.plugin_edit {
                    edit.category = if edit.category.as_ref() == Some(&value) { None } else { Some(value.clone()) };
                    cx.notify();
                }
            }),
        )
    })));
    for (index, entry) in edit.catalog.iter().enumerate() {
        if edit.category.as_ref().is_some_and(|category| category != &entry.category)
            || (!query.is_empty()
                && !format!("{} {} {} {}", entry.name, entry.id, entry.description, entry.category)
                    .to_lowercase().contains(&query))
        {
            continue;
        }
        let installed = edit.plugins.iter().find(|p| p.manifest.plugin.id == entry.id);
        let update_available = installed.is_some_and(|p| plugins::catalog::is_newer(&entry.version, &p.manifest.plugin.version));
        if installed.is_some() && !update_available {
            continue;
        }
        let item = entry.clone();
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .border_1()
                .border_color(palette.border)
                .p(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(item.name.clone()))
                        .child(div().text_color(palette.muted).child(format!("{} · v{} — {}", item.category, item.version, item.description))),
                )
                .child(bind_dialog_action(
                    controls::button(
                        ("install-catalog", index),
                        if update_available {
                            "更新"
                        } else {
                            "インストール"
                        },
                        palette.theme(),
                    ),
                    palette,
                    cx.listener(move |view, _, _, cx| {
                        let item = item.clone();
                        install_async(view, move || plugins::catalog::install(&item), cx);
                    }),
                )),
        );
    }
    panel
}

fn matches_command(command: &Command, query: &str) -> bool {
    [&command.name, &command.id, &command.description, &command.kind]
        .into_iter().chain(command.layout.iter().map(|group| &group.title))
        .any(|s| s.to_lowercase().contains(query))
}

fn field_order(command: &Command) -> Vec<(usize, Option<&str>)> {
    let mut rows = Vec::with_capacity(command.parameters.len());
    for group in &command.layout {
        for (i, id) in group.fields.iter().enumerate() {
            if let Some(index) = command.parameters.iter().position(|p| &p.id == id) {
                rows.push((index, (i == 0).then_some(group.title.as_str())));
            }
        }
    }
    for index in 0..command.parameters.len() {
        if !rows.iter().any(|&(i, _)| i == index) {
            rows.push((index, None));
        }
    }
    rows
}

fn configure_body(
    edit: &Edit,
    plugin: &Plugin,
    command: &Command,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> gpui::Div {
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(format!("{} / {}", plugin.manifest.plugin.name, command.name)),
        )
        .when(!command.description.is_empty(), |body| {
            body.child(div().text_color(palette.muted).child(command.description.clone()))
        })
        .when(command.kind == "shader", |body| {
            body.child(div().text_color(palette.muted).child(if command.generator {
                "3秒の映像を生成します。数値は「開始値 -> 終了値」でも指定できます。"
            } else {
                "選択素材に非破壊エフェクトとして適用できます。数値は「開始値 -> 終了値」でも指定できます。"
            }))
        })
        .when(command.kind == "panel", |body| {
            body.child(div().text_color(palette.muted).child("設定した値を検証して編集コマンドとして実行します。"))
        })
        .when(command.kind == "transition", |body| {
            body.child(div().text_color(palette.muted).child("各入力のボタンから切り替え前・切り替え後の素材を選択してください。"))
        })
        .when(command.kind == "analyzer", |body| {
            body.child(div().text_color(palette.muted).child("選択した素材を解析します。"))
        });
    if let Some(bindings) = &edit.inputs {
        body = body.child(bindings.panel(command, &edit.focus, palette, cx));
    }
    if command.kind == "external" {
        body = body.child("外部コマンドはこのユーザーの権限で実行されます。");
    }
    if command.kind == "shader" && !command.generator {
        let focus = edit.focus.clone();
        body = body.child(file_button("プレビュー", "preview-plugin-inputs", palette,
            cx.listener(move |view, _, _, cx| preview_attached(view, &focus, cx))));
    }
    let custom = !command.layout.is_empty() && !edit.basic;
    if !command.layout.is_empty() {
        let focus = edit.focus.clone();
        body = body.child(file_button(if custom { "標準表示" } else { "独自パネル" }, "toggle-plugin-layout", palette,
            cx.listener(move |view, _, _, cx| {
                if let Some(edit) = target_edit(view, &focus) {
                    edit.basic = !edit.basic;
                    cx.notify();
                }
            })));
    }
    let order = custom.then(|| field_order(command));
    for i in 0..command.parameters.len() {
        let (index, heading) = order.as_ref().map_or((i, None), |rows| rows[i]);
        if let Some(heading) = heading {
            body = body.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(heading.to_owned()));
        }
        let p = &command.parameters[index];
        let field = &edit.fields[index].1;
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().w(px(112.)).flex_shrink_0().child(p.name.clone()));
        let input = field.clone();
        let edit_focus = edit.focus.clone();
        let text = field.read(cx).text().to_owned();
        match p.kind.as_str() {
            "bool" => {
                let checked = text == "true";
                row = row.child(dialog_checkbox(
                    ("plugin-bool", index),
                    "有効",
                    checked,
                    palette,
                    cx.listener(move |_, _, _, cx| {
                        input.update(cx, |f, cx| f.set_text((!checked).to_string(), cx));
                        cx.notify();
                    }),
                ));
            }
            "choice" => {
                let mut choices = div().flex_1().flex().flex_wrap().gap(px(4.));
                for (i, choice) in p.choices.iter().enumerate() {
                    let value = choice.clone();
                    let input = field.clone();
                    let button = controls::button_with_state(
                        ("plugin-choice", index * 256 + i),
                        value.clone(),
                        palette.theme(),
                        controls::ButtonState {
                            selected: text == value,
                            ..Default::default()
                        },
                    );
                    choices = choices.child(bind_dialog_action(
                        button,
                        palette,
                        cx.listener(move |_, _, _, cx| {
                            input.update(cx, |f, cx| f.set_text(value.clone(), cx));
                            cx.notify();
                        }),
                    ));
                }
                row = row.child(choices);
            }
            _ => {
                if matches!(p.kind.as_str(), "int" | "float") {
                    let focus = edit_focus.clone();
                    let (min, max) = (p.min.unwrap_or(f64::MIN), p.max.unwrap_or(f64::MAX));
                    let step = if p.kind == "int" { 1. } else { ((max - min) / 100.).min(0.1) };
                    if max > min {
                        row = row.on_scroll_wheel(crate::wheel::field_changed(cx, field, min, max, step,
                            move |view, cx| preview_attached(view, &focus, cx)));
                    }
                }
                if let (Some(min), Some(max), Ok(n)) = (p.min, p.max, text.parse::<f64>())
                    && max > min
                {
                    let integer = p.kind == "int";
                    row = row.child(
                        controls::edit_slider(
                            ("plugin-value", index),
                            ((n - min) / (max - min)) as f32,
                            if integer { (1. / (max - min)) as f32 } else { 0.01 },
                            palette.theme(),
                            cx.listener(move |view, &(pos, _): &(f32, bool), _, cx| {
                                let n = min + f64::from(pos) * (max - min);
                                let text = if integer {
                                    n.round().to_string()
                                } else {
                                    format!("{n:.4}")
                                };
                                input.update(cx, |f, cx| f.set_text(text, cx));
                                preview_attached(view, &edit_focus, cx);
                                cx.notify();
                            }),
                        )
                        .flex_1()
                        .min_w_0(),
                    );
                }
                row = row.child(div().min_w_0().flex_1().child(field.clone()));
                if p.kind == "file" {
                    let id = p.id.clone();
                    let focus = edit.focus.clone();
                    row = row.child(bind_dialog_action(
                        controls::button(("plugin-file", index), "参照…", palette.theme()),
                        palette,
                        cx.listener(move |_, _, _, cx| picker(focus.clone(), id.clone(), cx)),
                    ));
                }
            }
        }
        body = body.child(row);
        if let Some((_, picker)) = edit.colors.iter().find(|(i, _)| *i == index) {
            body = body.child(picker.panel(false, palette, cx));
        }
    }
    body
}

fn pin(view: &mut Gallery, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.plugin_edit.take() else { return };
    let Page::Configure { plugin, command } = &edit.page else { return };
    let id = format!("{}:{}", plugin.manifest.plugin.id, command.id);
    view.plugin_panels.open.retain(|panel| panel.id != id);
    view.plugin_panels.open.push(Panel { id: id.clone(), edit });
    view.plugin_panels.pending = Some(id);
    window.focus(&view.focus_handle);
    cx.notify();
}

// GPUI uses the keyboard-focused window as the transient parent. Wait until
// the editor regains focus instead of attaching to the closing dialog.
pub(super) fn open_pending(view: &mut Gallery, main: &mut Window, cx: &mut Context<Gallery>) {
    if view.plugin_panels.pending.is_none() { return; }
    if !main.is_window_active() {
        main.activate_window();
        return;
    }
    let Some(id) = view.plugin_panels.pending.take() else { return };
    let owner = cx.weak_entity();
    cx.defer(move |cx| {
        let options = WindowOptions {
            kind: gpui::WindowKind::Floating,
            window_decorations: Some(gpui::WindowDecorations::Client),
            titlebar: crate::native_titlebar(),
            window_bounds: Some(WindowBounds::centered(size(px(420.), px(360.)), cx)),
            window_min_size: Some(size(px(320.), px(220.))),
            ..Default::default()
        };
        if let Err(error) = cx.open_window(options, |window, cx| {
            window.set_window_title("SVVM — プラグイン設定");
            let owner = owner.clone();
            let id = id.clone();
            let close = owner.clone();
            let panel_id = id.clone();
            window.on_window_should_close(cx, move |_, cx| {
                let _ = close.update(cx, |view, cx| close_panel(view, &panel_id, cx));
                true
            });
            if let Some(editor) = owner.upgrade() {
                editor.update(cx, |view, cx| bind_panel_window(view, &id, window, cx));
            }
            cx.new(|cx| {
                if let Some(editor) = owner.upgrade() {
                    cx.observe(&editor, |_, _, cx| cx.notify()).detach();
                    cx.observe_release(&editor, |this: &mut PanelWindow, _, cx| {
                        this.owner_released = true;
                        cx.notify();
                    }).detach();
                }
                PanelWindow { owner, id, owner_released: false }
            })
        }) {
            let _ = owner.update(cx, |view, cx| {
                if let Some(index) = view.plugin_panels.open.iter().position(|p| p.id == id) {
                    let mut edit = view.plugin_panels.open.remove(index).edit;
                    edit.error = Some(format!("ウィンドウを開けません: {error}"));
                    view.plugin_edit = Some(edit);
                    cx.notify();
                }
            });
        }
    });
}

fn bind_panel_window(view: &mut Gallery, id: &str, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.plugin_panels.open.iter_mut().find(|panel| panel.id == id).map(|panel| &mut panel.edit) else { return };
    for (_, field, subscription) in &mut edit.fields {
        let focus = edit.focus.clone();
        *subscription = cx.subscribe_in(field, window, move |view, _, event, window, cx| match event {
            TextInputEvent::Submit => submit(view, &focus, false, window, cx),
            TextInputEvent::Cancel => dismiss(view, &focus, window, cx),
        });
    }
    window.focus(&edit.focus);
}

fn close_panel(view: &mut Gallery, id: &str, cx: &mut Context<Gallery>) {
    if view.plugin_panels.open.iter().any(|panel| panel.id == id) {
        view.plugin_panels.open.retain(|panel| panel.id != id);
        if view.plugin_panels.open.is_empty() && view.plugin_edit.is_none() {
            view.plugin_effect_index = None;
        }
        crate::clear_plugin_preview(view, cx);
        cx.notify();
    }
}

impl Render for PanelWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.owner_released {
            window.remove_window();
            return div();
        }
        let id = self.id.clone();
        self.owner.update(cx, |view, cx| {
            let Some(panel) = view.plugin_panels.open.iter().find(|panel| panel.id == id) else {
                window.remove_window();
                return div();
            };
            let Page::Configure { plugin, command } = &panel.edit.page else {
                unreachable!()
            };
            let palette = view.theme.palette();
            let edit = &panel.edit;
            let dismiss_id = id.clone();
            div()
                .track_focus(&edit.focus)
                .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => close_panel(view, &dismiss_id, cx),
                        "tab" if event.keystroke.modifiers.shift => window.focus_prev(),
                        "tab" => window.focus_next(),
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .size_full()
                .flex()
                .flex_col()
                .bg(palette.surface)
                .text_color(palette.foreground)
                .font_family(crate::JAPANESE_FONT)
                .text_size(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .p(px(8.))
                        .border_b_1()
                        .border_color(palette.border)
                        .child(div().flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .cursor(gpui::CursorStyle::OpenHand)
                            .on_mouse_down(gpui::MouseButton::Left, |event: &gpui::MouseDownEvent, window, cx| {
                                if event.click_count >= 2 { window.zoom_window(); } else { window.start_window_move(); }
                                cx.stop_propagation();
                            })
                            .child(format!("{} / {}", plugin.manifest.plugin.name, command.name)))
                        .child(file_button(
                            "×",
                            "close-plugin-panel",
                            palette,
                            cx.listener(move |view, _, window, cx| {
                                close_panel(view, &id, cx);
                                window.remove_window();
                            }),
                        )),
                )
                .when_some(edit.error.as_ref(), |panel, error| panel.child(div().p(px(8.)).child(error.clone())))
                .child(div().id("panel-content").flex_1().min_h_0().overflow_y_scroll().p(px(10.))
                    .child(configure_body(edit, plugin, command, palette, cx)))
                .child(div().flex().justify_end().gap(px(6.)).p(px(8.))
                    .child(actions(edit, palette, cx)))
                .child(crate::popup::resize_edges())
        }).unwrap_or_else(|_| {
            window.remove_window();
            div()
        })
    }
}

fn actions(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let shader =
        matches!(&edit.page, Page::Configure {command, ..} if command.kind == "shader" && !command.generator);
    let run = match &edit.page {
        Page::Configure { command, .. } if command.kind == "analyzer" => "解析して結果を表示",
        Page::Configure { command, .. } if command.kind == "transition" => "切り替えを作成",
        Page::Configure { command, .. } if command.kind == "panel" => "適用",
        _ if shader => "素材として追加",
        _ => "実行",
    };
    let focus = edit.focus.clone();
    let apply = focus.clone();
    div()
        .flex()
        .gap(px(6.))
        .when(shader, |row| {
            row.child(file_button(
                "非破壊で適用",
                "apply-plugin-effect",
                palette,
                cx.listener(move |v, _, w, cx| submit(v, &apply, true, w, cx)),
            ))
        })
        .child(file_button(
            run,
            "run-plugin-command",
            palette,
            cx.listener(move |v, _, w, cx| submit(v, &focus, false, w, cx)),
        ))
}

fn target_edit<'a>(view: &'a mut Gallery, focus: &FocusHandle) -> Option<&'a mut Edit> {
    view.plugin_edit
        .iter_mut()
        .chain(view.plugin_panels.open.iter_mut().map(|p| &mut p.edit))
        .find(|edit| edit.focus == *focus)
}

fn dismiss(view: &mut Gallery, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Gallery>) {
    let panel = view.plugin_panels.open.iter().any(|p| p.edit.focus == *focus);
    view.plugin_panels.open.retain(|p| p.edit.focus != *focus);
    if panel {
        crate::clear_plugin_preview(view, cx);
        window.remove_window();
    } else {
        cancel(view, window, cx);
    }
}


fn values(edit: &Edit, command: &Command, cx: &App, preserve_curves: bool) -> Value {
    let mut map = Map::new();
    for (parameter, (_, field, _)) in command.parameters.iter().zip(&edit.fields) {
        let text = field.read(cx).text();
        let number = |s: &str| {
            serde_json::from_str::<serde_json::Number>(s.trim())
                .map(Value::Number)
                .unwrap_or(Value::Null)
        };
        let value = match parameter.kind.as_str() {
            "bool" => Value::Bool(text == "true"),
            "float" | "int" => match text.split_once("->") {
                Some((from, to)) if matches!(command.kind.as_str(), "shader" | "transition") => {
                    serde_json::json!({"from": number(from), "to": number(to)})
                }
                _ => number(&text),
            },
            _ => Value::String(text.to_owned()),
        };
        map.insert(parameter.id.clone(), value);
    }
    if preserve_curves && let Some(original) = &edit.source_parameters {
        for (parameter, (_, field, _)) in command.parameters.iter().zip(&edit.fields) {
            if let Some(curve) = original.get(&parameter.id).filter(|value| value.get("keyframes").is_some())
                && field.read(cx).text() == display_parameter(curve, edit.curve_frame, parameter.kind == "int")
            {
                map.insert(parameter.id.clone(), curve.clone());
            }
        }
    }
    Value::Object(map)
}

fn preview_attached(view: &mut Gallery, focus: &FocusHandle, cx: &mut Context<Gallery>) {
    let Some(edit) = target_edit(view, focus) else { return };
    let Page::Configure { plugin, command } = &edit.page else {
        return;
    };
    if command.kind != "shader" || command.generator {
        return;
    }
    let mut params = values(edit, command, cx, true);
    if let Some(bindings) = &edit.inputs {
        bindings.attach(command, &mut params);
    }
    let (plugin, command) = (plugin.clone(), command.clone());
    if !inputs::validate(view, focus, true, cx) { return; }
    crate::preview_plugin_effect(view, &plugin, &command, params, cx);
}

fn submit(view: &mut Gallery, focus: &FocusHandle, apply: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.plugin_busy {
        return;
    }
    let Some(edit) = target_edit(view, focus) else { return };
    if edit.is_composing(cx) {
        return;
    }
    if !inputs::validate(view, focus, apply, cx) { return; }
    let Some(edit) = target_edit(view, focus) else { return };
    let Page::Configure { plugin, command } = &edit.page else { return };
    let mut params = values(edit, command, cx, true);
    let selected = edit.inputs.as_ref().and_then(|bindings| {
        if apply {
            bindings.attach(command, &mut params);
            None
        } else {
            Some(bindings.selected())
        }
    });
    let settings = values(edit, command, cx, false);
    if let Err(error) = plugins::save_parameters(plugin, command, &settings) {
        edit.error = Some(error);
        cx.notify();
        return;
    }
    edit.error = None;
    let (plugin, command) = (plugin.clone(), command.clone());
    if apply {
        let index = view.plugin_effect_index.unwrap_or(0);
        crate::plugins::live::apply_row(
            view,
            &plugin,
            &command,
            params,
            index,
            window,
            cx,
        );
    } else {
        crate::clear_plugin_preview(view, cx);
        if let Some(ids) = selected {
            plugins::launch_with_inputs(view, plugin, command, params, ids, window, cx);
        } else {
            super::launch_plugin(view, plugin, command, params, window, cx);
        }
    }
}
