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

mod browser;
mod inputs;
use browser::{Browser, PAGE_SIZE, Row, Section, Status};

enum Page {
    Manager(Box<Browser>),
    Configure { plugin: Plugin, command: Command },
}
#[derive(Clone)]
enum Confirm {
    Enable(std::collections::BTreeMap<String, String>),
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
    source_parameters: Option<Value>,
    curve_frame: u64,
    inputs: Option<inputs::Bindings>,
    basic: bool,
    colors: Vec<(usize, Picker)>,
    busy: Option<&'static str>,
    pub(super) error: Option<String>,
    confirm: Option<(String, Confirm)>,
}

#[derive(Default)]
pub(crate) struct Panels {
    open: Vec<Panel>,
    pending: Option<String>,
    revision: u64,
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
    pub(super) fn compact(&self) -> bool {
        matches!(&self.page, Page::Configure { command, .. }
            if self.fields.is_empty() && self.inputs.is_none() && command.layout.is_empty()
                && !matches!(command.kind.as_str(), "shader" | "transition"))
    }

    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.search.read(cx).is_composing() || self.fields.iter().any(|(_, field, _)| field.read(cx).is_composing())
    }

    fn reindex(&mut self) {
        if let Page::Manager(browser) = &mut self.page {
            browser.reindex(&self.plugins, &self.preferences, &self.catalog);
        }
    }
}

fn archived_versions(installed: &[Plugin]) -> std::collections::HashMap<String, Vec<String>> {
    installed.iter().filter(|plugin| !plugin.dir.as_os_str().is_empty()).filter_map(|plugin| {
        let info = &plugin.manifest.plugin;
        let mut versions = plugins::registry::versions(&info.id).ok()?;
        versions.retain(|version| version != &info.version);
        versions.sort_by(|a, b| plugins::catalog::is_newer(b, a).cmp(&plugins::catalog::is_newer(a, b)));
        Some((info.id.clone(), versions))
    }).collect()
}

pub(super) fn search_commands(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    open_manager(view, Section::Commands, window, cx);
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    open_manager(view, Section::Installed, window, cx);
}

fn open_manager(view: &mut Gallery, section: Section, window: &mut Window, cx: &mut Context<Gallery>) {
    view.open_menu = None;
    let mut browser = Box::<Browser>::default();
    browser.section = section;
    browser.workspace = view.packages.enabled("workspace");
    let search = cx.new(|cx| TextInput::new(String::new(), view.theme, cx).with_placeholder("名前・ID・説明・種類で検索（スペースで絞り込み）"));
    let subscription = cx.observe(&search, |view, input, cx| {
        if let Some(Edit { page: Page::Manager(browser), .. }) = &mut view.plugin_edit {
            let text = input.read(cx).text();
            if text != browser.query {
                browser.query.clear();
                browser.query.push_str(text);
                browser.filter();
                cx.notify();
            }
        }
    });
    let focus = cx.focus_handle();
    if section == Section::Commands {
        window.focus(&search.read(cx).focus_handle(cx));
    } else {
        window.focus(&focus);
    }
    view.plugin_edit = Some(Edit {
        focus,
        page: Page::Manager(browser),
        versions: Default::default(),
        plugins: Vec::new(),
        preferences: Default::default(),
        catalog: Vec::new(),
        fields: Vec::new(),
        search,
        _search_subscription: Some(subscription),
        source_parameters: None,
        curve_frame: 0,
        inputs: None,
        basic: false,
        colors: Vec::new(),
        busy: None,
        error: None,
        confirm: None,
    });
    sync_plugins(view, plugins::registry::list_with_preferences(), false, cx);
}

fn refresh_catalog(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.plugin_edit else { return };
    if edit.busy.is_some() { return; }
    edit.busy = Some("カタログを確認しています…");
    edit.error = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async { plugins::catalog::load() }).await;
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.plugin_edit {
                edit.busy = None;
                match result {
                    Ok(catalog) => {
                        edit.catalog = catalog;
                        if let Page::Manager(browser) = &mut edit.page {
                            browser.loaded = true;
                            if browser.section != Section::Catalog {
                                browser.section = Section::Catalog;
                                browser.page(0);
                            }
                        }
                        edit.reindex();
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

fn install_async(view: &mut Gallery, run: impl FnOnce() -> Result<Plugin, String> + Send + 'static, cx: &mut Context<Gallery>) {
    refresh_async(view, "インストールしています…", move || run().map(|plugin| Some(plugin.manifest.plugin.id)), cx);
}

fn rescan(view: &mut Gallery, cx: &mut Context<Gallery>) {
    refresh_async(view, "プラグインを再読み込みしています…", || {
        plugins::worker::unload_all();
        Ok(None)
    }, cx);
}

fn replace_inspectors(view: &mut Gallery, profiles: crate::profiles::Catalog) {
    let selected = &view.inspector_profiles.profiles[view.inspector_profile_index];
    let index = profiles.index(&selected.id);
    let fallback = profiles.profiles[index].id != selected.id;
    let dock_changed = profiles.profiles[index].dock != selected.dock;
    if &profiles.profiles[index] != selected {
        // An in-progress numeric value may use the old profile's coordinate origin.
        view.editing = None;
    }
    view.inspector_profiles = profiles;
    view.inspector_profile_index = index;
    if dock_changed { view.apply_profile_dock(); }
    if fallback || dock_changed {
        crate::save_workspace(view);
    }
    #[cfg(target_os = "macos")]
    { view.native_menus.key = None; }
}

fn still_active(plugin: &Plugin, installed: &[Plugin]) -> bool {
    plugin.enabled && installed.iter().any(|p| p.enabled && p.dir == plugin.dir && p.manifest == plugin.manifest)
}

fn reconcile_plugins(view: &mut Gallery, installed: &[Plugin], profiles: Option<crate::profiles::Catalog>, cx: &mut Context<Gallery>) {
    // The registry has already resolved dependency chains, unlike the saved grants.
    let stale = |edit: &Edit| matches!(&edit.page, Page::Configure { plugin, .. } if !still_active(plugin, installed));
    let panels = &mut view.plugin_panels;
    panels.revision = panels.revision.wrapping_add(1);
    let count = panels.open.len();
    panels.open.retain(|panel| !stale(&panel.edit));
    if panels.pending.as_ref().is_some_and(|id| !panels.open.iter().any(|p| &p.id == id)) {
        panels.pending = None;
    }
    let close_dialog = view.plugin_edit.as_ref().is_some_and(stale);
    if close_dialog {
        view.plugin_edit = None;
    }
    let closed = close_dialog || count != panels.open.len();
    if closed && panels.open.is_empty() {
        view.plugin_effect_index = None;
    }
    let changed = installed.len() != view.plugin_menu.len() || installed.iter().zip(&view.plugin_menu)
        .any(|(a, b)| a.enabled != b.enabled || a.dir != b.dir || a.manifest != b.manifest);
    if changed || profiles.is_some() {
        if changed { installed.clone_into(&mut view.plugin_menu); }
        replace_inspectors(view, profiles.unwrap_or_else(|| crate::profiles::Catalog::from_plugins(installed)));
        crate::media_bin::refresh_templates(view, cx);
        if closed { view.plugin_preview = None; }
        if !crate::preview_queue::ffmpeg_only(view) && (plugins::preview::active()
            || installed.iter().any(|p| p.enabled && p.manifest.plugin.preview.is_some())) {
            plugins::preview::replace(installed);
            let backend = view.preview_queue.backend();
            crate::preview_queue::change_backend(view, backend, cx);
        } else {
            crate::preview_queue::invalidate_cache();
            crate::schedule_preview(view, cx);
        }
    } else if closed {
        crate::clear_plugin_preview(view, cx);
    }
}

pub(super) fn sync_plugins(
    view: &mut Gallery,
    snapshot: Result<(Vec<Plugin>, std::collections::HashMap<String, bool>), String>,
    reload: bool,
    cx: &mut Context<Gallery>,
) {
    let ((installed, preferences), error) = match snapshot {
        Ok(snapshot) => (snapshot, None),
        Err(error) => (Default::default(), Some(error)),
    };
    let profiles = (reload && plugins::preview::active()).then(|| crate::profiles::Catalog::from_plugins(&installed));
    reconcile_plugins(view, &installed, profiles, cx);
    if let Some(edit @ Edit { page: Page::Manager(_), .. }) = &mut view.plugin_edit {
        edit.versions = archived_versions(&installed);
        edit.plugins = installed;
        edit.preferences = preferences;
        edit.confirm = None;
        edit.error = error;
        edit.reindex();
    }
    cx.notify();
}

fn refresh_async(
    view: &mut Gallery,
    message: &'static str,
    run: impl FnOnce() -> Result<Option<String>, String> + Send + 'static,
    cx: &mut Context<Gallery>,
) {
    let Some(edit) = &mut view.plugin_edit else { return };
    if edit.busy.is_some() || !matches!(edit.page, Page::Manager(_)) {
        return;
    }
    edit.busy = Some(message);
    edit.confirm = None;
    edit.error = None;
    let revision = view.plugin_panels.revision;
    let focus = edit.focus.clone();
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                let installed = run();
                let snapshot = plugins::registry::list_with_preferences().map(|(plugins, preferences)| {
                    let versions = archived_versions(&plugins);
                    let profiles = crate::profiles::Catalog::from_plugins(&plugins);
                    (plugins, preferences, versions, profiles)
                });
                (installed, snapshot)
            })
            .await;
        let _ = this.update(cx, |view, cx| {
            let (installed, snapshot) = result;
            // A settings change may have overtaken the background scan.
            if revision != view.plugin_panels.revision {
                sync_plugins(view, plugins::registry::list_with_preferences(), false, cx);
            } else {
                match snapshot {
                    Ok((plugins, preferences, versions, profiles)) => {
                        reconcile_plugins(view, &plugins, Some(profiles), cx);
                        if let Some(edit @ Edit { page: Page::Manager(_), .. }) = &mut view.plugin_edit {
                            edit.preferences = preferences;
                            edit.versions = versions;
                            edit.plugins = plugins;
                            if edit.focus != focus { edit.reindex(); }
                        }
                    }
                    Err(error) => sync_plugins(view, Err(error), false, cx),
                }
            }
            if let Some(edit) = &mut view.plugin_edit
                && edit.focus == focus
                && let Page::Manager(browser) = &mut edit.page
            {
                edit.busy = None;
                match installed {
                    Ok(Some(id)) => {
                        browser.section = Section::Installed;
                        browser.status = Status::All;
                        browser.page(0);
                        browser.query.clone_from(&id);
                        edit.search.update(cx, |input, cx| input.set_text(id, cx));
                    }
                    Ok(None) => {}
                    Err(error) => edit.error = Some(error),
                }
                edit.reindex();
            }
            cx.notify();
        });
    })
    .detach();
}

fn menu_command<'a>(installed: &'a [Plugin], owner: &str, id: &str) -> Option<(&'a Plugin, &'a Command)> {
    let plugin = installed.iter().find(|p| p.enabled && p.manifest.plugin.id == owner)?;
    if plugin.manifest.voice && id == "voice" { return None; }
    let command = plugin.manifest.commands.iter().find(|c| c.id == id)?;
    Some((plugin, command))
}

// A refresh can reorder or remove entries between painting the menu and clicking it.
pub(super) fn menu_action(plugin: &Plugin, command: &Command)
    -> impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static + use<>
{
    let owner = plugin.manifest.plugin.id.clone();
    let id = command.id.clone();
    move |view, window, cx| {
        if view.plugin_busy { return; }
        let Some((plugin, command)) = menu_command(&view.plugin_menu, &owner, &id) else { return };
        view.plugin_effect_index = None;
        configure(view, plugin.clone(), command.clone(), window, cx);
    }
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
        source_parameters,
        curve_frame: frame,
        inputs,
        basic: false,
        colors,
        busy: None,
        error: None,
        confirm: None,
    });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.plugin_edit.as_ref().is_some_and(|e| e.busy.is_some()) {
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
    if preferences.get(id) == Some(&true) { Confirm::Disable } else { Confirm::Enable(Default::default()) }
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
        assert!(browser::command_text(&command).contains("typography"));
        assert_eq!(field_order(&command), [(2, Some("Typography")), (1, None), (0, None)]);
    }

    #[test]
    fn manager_can_revoke_a_saved_grant_without_an_active_plugin() {
        let preferences = std::collections::HashMap::from([("blocked".into(), true), ("off".into(), false)]);
        assert!(matches!(toggle_action(&preferences, "blocked"), Confirm::Disable));
        assert!(matches!(toggle_action(&preferences, "off"), Confirm::Enable(_)));
        assert!(matches!(toggle_action(&preferences, "new"), Confirm::Enable(_)));
    }

    #[test]
    fn menu_selection_survives_reordering_but_not_removal_or_disable() {
        let plugin = |id| Plugin {
            dir: Default::default(), enabled: true,
            manifest: serde_json::from_value(serde_json::json!({
                "plugin":{"id":id,"name":"Tools","api_version":2,"version":"1"},
                "commands":[{"id":"a","name":"A","kind":"lua","entry":"a.lua"},
                            {"id":"b","name":"B","kind":"lua","entry":"b.lua"}]
            })).unwrap(),
        };
        let mut list = [plugin("one"), plugin("two")];
        list.swap(0, 1);
        list[1].manifest.commands.reverse();
        let (owner, command) = menu_command(&list, "one", "a").unwrap();
        assert_eq!(owner.manifest.plugin.id, "one");
        assert_eq!(command.entry, "a.lua");
        list[1].enabled = false;
        assert!(menu_command(&list, "one", "a").is_none());
        list[1].enabled = true;
        list[1].manifest.commands.pop();
        assert!(menu_command(&list, "one", "a").is_none());
        assert!(menu_command(&list[..1], "one", "b").is_none());
    }

    #[test]
    fn panel_requires_the_same_active_installation_after_refresh() {
        let plugin = Plugin {
            dir: "org.example.panel".into(),
            enabled: true,
            manifest: serde_json::from_value(serde_json::json!({
                "plugin": {"id":"org.example.panel","name":"Panel","version":"2","api_version":3,
                           "dependencies":["org.example.provider"]}
            })).unwrap(),
        };
        let mut installed = [plugin.clone()];
        assert!(still_active(&plugin, &installed));
        installed[0].enabled = false;
        assert!(!still_active(&plugin, &installed));
        installed[0].enabled = true;
        installed[0].manifest.plugin.version = "1".into();
        assert!(!still_active(&plugin, &installed));
        assert!(!still_active(&plugin, &[]));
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

fn set_confirm(view: &mut Gallery, id: &str, mut action: Confirm, window: &mut Window, cx: &mut Context<Gallery>) {
    if let Some(edit) = &mut view.plugin_edit {
        window.focus(&edit.focus);
        edit.error = None;
        if let Confirm::Enable(entries) = &mut action {
            let Some(plugin) = edit.plugins.iter().find(|p| p.manifest.plugin.id == id) else { return };
            match plugins::registry::native_entries(plugin) {
                Ok(digests) => *entries = digests,
                Err(error) => {
                    edit.error = Some(error);
                    cx.notify();
                    return;
                }
            }
        }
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
        Confirm::Enable(entries) => edit.plugins.iter().find(|p| p.manifest.plugin.id == id)
            .ok_or_else(|| format!("プラグインが見つかりません: {id}"))
            .and_then(|plugin| plugins::registry::enable_confirmed(plugin, entries)),
        Confirm::Disable => plugins::registry::set_enabled(&id, false),
        Confirm::Remove => plugins::registry::uninstall(&id),
        Confirm::Rollback(version) => plugins::registry::rollback(&id, version).map(|_| ()),
    };
    match result {
        Ok(()) => sync_plugins(view, plugins::registry::list_with_preferences(), false, cx),
        Err(error) => {
            edit.error = Some(error);
            cx.notify();
        }
    }
}

pub(super) fn window_title(edit: &Edit) -> &'static str {
    match edit.page {
        Page::Manager(_) => "SVVM — プラグイン管理",
        Page::Configure { .. } => "SVVM — プラグインを設定",
    }
}

pub(super) fn dialog(edit: &Edit, packages: &crate::packages::Packages, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let body = match &edit.page {
        Page::Manager(browser) => manager_body(edit, browser, packages, palette, cx).into_any_element(),
        Page::Configure { plugin, command } => div()
            .id("plugin-editor-content")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .p(px(12.))
            .child(configure_body(edit, plugin, command, palette, cx))
            .into_any_element(),
    };
    div().absolute().inset_0().occlude()
                .id("plugin-editor")
                .track_focus(&edit.focus)
                .when(edit.compact(), |dialog| {
                    let focus = edit.focus.clone();
                    dialog.on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified()
                            && !event.is_held && focus.is_focused(window) {
                            window.prevent_default();
                            cx.stop_propagation();
                            submit(view, &focus, false, window, cx);
                        }
                    }))
                })
                .tab_index(-1)
                .tab_stop(false)
                .tab_group()
                .flex()
                .flex_col()
                .bg(palette.surface)
                .text_size(px(12.))
                .children(edit.error.iter().map(|error| {
                    div()
                        .p(px(10.))
                        .text_size(px(12.))
                        .text_color(palette.foreground)
                        .child(error.clone())
                }))
                .child(body)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(6.))
                        .p(px(10.))
                        .when(edit.busy.is_none(), |row| {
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

fn install_button(palette: Palette, cx: &Context<Gallery>) -> gpui::Stateful<gpui::Div> {
    file_button(
        ".svvmp を追加…",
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
    )
}

fn manager_body(edit: &Edit, browser: &Browser, packages: &crate::packages::Packages, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let mut panel = div().min_h_0().flex_1().flex().flex_col().gap(px(6.)).px(px(10.)).pt(px(8.));
    if let Some(message) = edit.busy {
        return panel.child(message);
    }
    if let Some((id, action)) = &edit.confirm {
        let Some(plugin) = edit.plugins.iter().find(|p| p.manifest.plugin.id == *id) else { return panel };
        let info = &plugin.manifest.plugin;
        let native = matches!(action, Confirm::Enable(entries) if !entries.is_empty() || info.permissions.iter().any(|p| p == "native"));
        let external = matches!(action, Confirm::Enable(_)) && plugin.manifest.commands.iter().any(|c| c.kind == "external");
        let rollback;
        let label = match action {
            Confirm::Enable(_) if native => "ネイティブコードの実行を許可しますか？",
            Confirm::Enable(_) => "このプラグインを有効にしますか？",
            Confirm::Disable => "このプラグインを無効にしますか？",
            Confirm::Remove => "現在のバージョンを削除しますか？保存済みの旧バージョンは残ります。",
            Confirm::Rollback(version) => {
                rollback = format!("v{version} に戻しますか？復元後は再度有効にしてください。");
                &rollback
            }
        };
        let mut details = div().id("plugin-confirm-details").min_h_0().overflow_y_scroll().overflow_x_scroll()
            .child(format!("{id} v{}: {label}", info.version.escape_debug()))
            .when(external, |d| d.child("外部コマンドはこのユーザーの権限で実行されます。"));
        if native && let Confirm::Enable(entries) = action {
            details = details.child(div().font_weight(gpui::FontWeight::SEMIBOLD)
                .child("共有ライブラリと外部 UI はサンドボックスなしで実行され、ファイルの読み書きや通信を自由に行えます。提供元を信頼し、以下の SHA-256 を照合した場合のみ許可してください。"));
            for (path, digest) in entries {
                details = details.child(div().mt(px(8.)).child(format!("ファイル: {path:?}")))
                    .child(div().child(format!("SHA-256: {digest}")));
            }
        }
        return panel.child(
            div()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(6.))
                .border_1()
                .border_color(palette.border)
                .p(px(8.))
                .child(details)
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(6.))
                        .child(file_button(
                            if native { "信頼して実行を許可" } else { "確認" },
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
    let tabs = [
        (Section::Installed, "インストール済み"),
        (Section::Commands, "コマンド"),
        (Section::Catalog, "カタログ"),
        (Section::Packages, "内蔵機能"),
    ];
    panel = panel.child(div().flex_none().flex().flex_wrap().gap(px(4.)).children(
        tabs.into_iter().enumerate().map(|(i, (section, label))| {
            bind_dialog_action(
                controls::button_with_state(("plugin-section", i), label, palette.theme(),
                    controls::ButtonState { selected: browser.section == section, ..Default::default() }),
                palette,
                cx.listener(move |view, _, window, cx| {
                    if let Some(Edit { page: Page::Manager(browser), search, .. }) = &mut view.plugin_edit {
                        browser.section = section;
                        browser.workspace = view.packages.enabled("workspace");
                        browser.filter();
                        if section != Section::Packages { window.focus(&search.read(cx).focus_handle(cx)); }
                        cx.notify();
                    }
                }),
            )
        })
    ));
    let mut results = div().id("plugin-results").flex_1().min_h_0().overflow_y_scroll().track_scroll(&browser.scroll);
    if browser.section == Section::Packages {
        return panel.child(results.child(packages.panel(palette, cx)));
    }
    panel = panel.child(div().flex_none().flex().items_center().gap(px(6.))
        .child(div().flex_1().min_w_0().child(edit.search.clone())
            .capture_action(cx.listener(|view, _: &dynamic_aero2_for_gpui::text_input::Submit, window, cx| {
                let Some(Edit { page: Page::Manager(browser), search, plugins, busy: None, confirm: None, .. }) =
                    &view.plugin_edit else { return };
                let input = search.read(cx);
                if input.is_composing() || input.context_menu_open() || input.text() != browser.query { return; }
                let Some((index, i)) = browser.single_command() else { return };
                let plugin = &plugins[index];
                let run = menu_action(plugin, &plugin.manifest.commands[i]);
                window.prevent_default();
                cx.stop_propagation();
                run(view, window, cx);
            })))
        .when(!browser.query.is_empty(), |row| row.child(file_button("クリア", "plugin-clear", palette,
            cx.listener(|view, _, window, cx| {
                if let Some(edit) = &view.plugin_edit {
                    edit.search.update(cx, |input, cx| input.set_text(String::new(), cx));
                    window.focus(&edit.search.read(cx).focus_handle(cx));
                }
            }))))
        .child(file_button("再読み込み", "rescan-plugins", palette,
            cx.listener(|view, _, _, cx| rescan(view, cx))))
        .when(browser.section != Section::Commands, |row| row.child(install_button(palette, cx))
            .child(file_button("更新を確認", "refresh-plugin-catalog", palette,
                cx.listener(|view, _, _, cx| refresh_catalog(view, cx))))));
    if browser.section == Section::Installed {
        let loaded = plugins::worker::loaded();
        panel = panel.child(div().id("loaded-native-plugins").flex_none().overflow_x_scroll().whitespace_nowrap()
            .text_color(palette.muted).child(if loaded.is_empty() {
                "実行中のネイティブプラグイン: なし".to_owned()
            } else {
                format!("実行中のネイティブプラグイン: {}", loaded.join(", "))
            }));
        let filters = [(Status::All, "すべて"), (Status::Enabled, "有効"), (Status::Disabled, "無効"), (Status::Blocked, "停止中")];
        panel = panel.child(div().flex_none().flex().flex_wrap().gap(px(4.)).children(
            filters.into_iter().enumerate().map(|(i, (status, label))| bind_dialog_action(
                controls::button_with_state(("plugin-status", i), label, palette.theme(),
                    controls::ButtonState { selected: browser.status == status, ..Default::default() }),
                palette,
                cx.listener(move |view, _, _, cx| {
                    if let Some(Edit { page: Page::Manager(browser), .. }) = &mut view.plugin_edit {
                        browser.status = status;
                        browser.filter();
                        cx.notify();
                    }
                }),
            ))
        ));
    }
    if browser.section == Section::Catalog {
        if !browser.loaded {
            return panel.child(results.child("「更新を確認」でカタログを読み込みます。"));
        }
        let mut filters = div().id("plugin-categories").flex_none().flex().items_center().gap(px(4.)).overflow_x_scroll()
            .child(dialog_checkbox("plugin-updates", format!("更新のみ ({})", browser.updates), browser.updates_only, palette,
                cx.listener(|view, _, _, cx| {
                    if let Some(Edit { page: Page::Manager(browser), .. }) = &mut view.plugin_edit {
                        browser.updates_only = !browser.updates_only;
                        browser.filter();
                        cx.notify();
                    }
                })));
        let categories = std::iter::once((None, "全カテゴリ")).chain(browser.categories.iter().enumerate()
            .skip(browser.category_start).take(browser::CATEGORY_PAGE).map(|(i, name)| (Some(i), name.as_str())));
        for (category, name) in categories {
            let i = category.map_or(0, |index| index + 1);
            filters = filters.child(bind_dialog_action(
                controls::button_with_state(("plugin-category", i), name.to_owned(), palette.theme(),
                    controls::ButtonState { selected: browser.category == category, ..Default::default() }),
                palette,
                cx.listener(move |view, _, _, cx| {
                    if let Some(Edit { page: Page::Manager(browser), .. }) = &mut view.plugin_edit {
                        browser.category = category;
                        browser.filter();
                        cx.notify();
                    }
                }),
            ));
        }
        if browser.categories.len() > browser::CATEGORY_PAGE {
            filters = filters.child(file_button("次のカテゴリ", "plugin-next-categories", palette,
                cx.listener(|view, _, _, cx| {
                    if let Some(Edit { page: Page::Manager(browser), .. }) = &mut view.plugin_edit {
                        browser.category_start += browser::CATEGORY_PAGE;
                        if browser.category_start >= browser.categories.len() { browser.category_start = 0; }
                        browser.category = None;
                        browser.filter();
                        cx.notify();
                    }
                })));
        }
        panel = panel.child(filters);
    }
    let start = browser.start;
    let count = browser.rows.len();
    let end = (start + PAGE_SIZE).min(count);
    if count == 0 {
        return panel.child(results.child(if browser.section == Section::Installed && edit.plugins.is_empty() {
            "プラグインはありません。「更新を確認」または「.svvmp を追加…」から追加できます。"
        } else if browser.section == Section::Catalog && browser.updates_only && browser.updates == 0 {
            "利用できる更新はありません。"
        } else {
            "該当する項目はありません。検索語や絞り込み条件を変更してください。"
        }));
    }
    let go = |offset| cx.listener(move |view, _, _, cx| {
        if let Some(Edit { page: Page::Manager(browser), .. }) = &mut view.plugin_edit {
            browser.page(offset);
            cx.notify();
        }
    });
    panel = panel.child(div().flex_none().flex().items_center().gap(px(6.))
        .child(div().flex_1().text_color(palette.muted).child(format!("{}–{end} / {count} 件", start + 1)))
        .when(browser.single_command().is_some(), |row| row.child(div().text_color(palette.muted).child("Enter で設定を開く")))
        .when(start > 0, |row| row.child(file_button("前へ", "plugin-prev", palette, go(start - PAGE_SIZE))))
        .when(end < count, |row| row.child(file_button("次へ", "plugin-next", palette, go(end)))));
    for &row in &browser.rows[start..end] {
        results = results.child(manager_row(edit, browser, row, palette, cx));
    }
    panel.child(results)
}

fn manager_row(edit: &Edit, browser: &Browser, row: Row, palette: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let card = div().mb(px(5.)).flex().flex_col().gap(px(4.)).border_1().border_color(palette.border).p(px(7.));
    match row {
        Row::Editor(i) => {
            let (action, id, label) = crate::shortcuts::Action::ALL[i];
            div().mb(px(4.)).flex().items_center().gap(px(6.))
                .child(file_button(label, id, palette, cx.listener(move |view, _, window, cx| {
                    cancel(view, window, cx);
                    crate::run_editor_command(view, crate::shortcut_command(action), window, cx);
                })))
                .child(div().text_color(palette.muted).child(format!("編集 · {id}")))
        }
        Row::Command(index, i) => {
            let plugin = &edit.plugins[index];
            let command = &plugin.manifest.commands[i];
            let run = menu_action(plugin, command);
            div().mb(px(6.)).pl(px(8.)).flex().items_center().gap(px(6.))
                .child(file_button(command.name.clone(), gpui::SharedString::from(format!("plugin-command-{index}-{i}")), palette,
                    cx.listener(move |view, _, window, cx| {
                        if matches!(&view.plugin_edit, Some(Edit { page: Page::Manager(_), busy: None, .. })) {
                            run(view, window, cx);
                        }
                    })))
                .child(div().flex_1().min_w_0().text_color(palette.muted)
                    .child(format!("{} · {} · {}  {}", plugin.manifest.plugin.name, command.kind, command.id, command.description)))
        }
        Row::Catalog(index, installed) => {
            let item = &edit.catalog[index];
            let version = match installed {
                Some(i) => format!("v{} → v{}", edit.plugins[i].manifest.plugin.version, item.version),
                None => format!("v{}", item.version),
            };
            card.child(div().flex().items_center().gap(px(6.))
                .child(div().flex_1().min_w_0().font_weight(gpui::FontWeight::SEMIBOLD).child(item.name.clone()))
                .child(catalog_button(index, installed.is_some(), palette, cx)))
                .child(div().text_color(palette.muted).child(format!("{} · {} · {version}", item.category, item.id)))
                .child(item.description.clone())
        }
        Row::Installed(index) => {
            let plugin = &edit.plugins[index];
            let info = &plugin.manifest.plugin;
            let bundled = plugin.dir.as_os_str().is_empty();
            let action = toggle_action(&edit.preferences, &info.id);
            let granted = matches!(action, Confirm::Disable);
            let state = if plugin.enabled { "有効" } else if !granted { "無効" }
                else if plugins::safe_mode() { "停止中（セーフモード）" } else { "停止中（依存先が利用不可）" };
            let id = info.id.clone();
            let mut actions = div().flex().flex_wrap().gap(px(4.))
                .child(file_button(if granted { "無効化" } else { "有効化" }, ("toggle-plugin", index), palette,
                    cx.listener(move |view, _, window, cx| set_confirm(view, &id, action.clone(), window, cx))));
            if plugin.enabled && browser.workspace && plugin.manifest.inspector.is_some() {
                actions = actions.child(file_button("この UI に切り替え", ("select-inspector", index), palette,
                    cx.listener(move |view, _, window, cx| {
                        let Some(edit) = &mut view.plugin_edit else { return };
                        let Some(profile) = edit.plugins.get(index).and_then(|p| p.manifest.inspector.as_ref()) else { return };
                        let Some(i) = view.inspector_profiles.profiles.iter().position(|p| p == profile) else {
                            edit.error = Some("プロパティ表示が見つかりません。ID の重複を確認し、再読み込みしてください。".into());
                            cx.notify();
                            return;
                        };
                        cancel(view, window, cx);
                        view.choose_inspector(i);
                        #[cfg(target_os = "macos")]
                        { view.native_menus.key = None; }
                    })));
            }
            if let Some(update) = browser.update(index) {
                actions = actions.child(catalog_button(update, true, palette, cx));
            }
            if !bundled {
                for version in edit.versions.get(&info.id).into_iter().flatten() {
                    let id = info.id.clone();
                    let version = version.clone();
                    actions = actions.child(file_button(format!("戻す v{version}"), gpui::SharedString::from(format!("rollback-plugin-{index}-{version}")),
                        palette, cx.listener(move |view, _, window, cx| set_confirm(view, &id, Confirm::Rollback(version.clone()), window, cx))));
                }
                let id = info.id.clone();
                actions = actions.child(file_button("削除", ("remove-plugin", index), palette,
                    cx.listener(move |view, _, window, cx| set_confirm(view, &id, Confirm::Remove, window, cx))));
            }
            card.child(div().flex().items_center().gap(px(6.))
                    .child(div().flex_1().min_w_0().font_weight(gpui::FontWeight::SEMIBOLD).child(info.name.clone()))
                    .when(bundled, |row| row.child("同梱"))
                    .child(state))
                .child(div().text_color(palette.muted).child(format!("{} · v{}  {}", info.id, info.version, info.author)))
                .when(!info.description.is_empty(), |card| card.child(info.description.clone()))
                .when_some(plugin.manifest.inspector.as_ref(), |card, profile| card.child(format!("UI: {}", profile.label)))
                .when(info.frontend.is_some(), |card| card.child(format!("外部 UI：svvm --ui {} PROJECT.json", info.id)))
                .when(info.preview.is_some(), |card| card.child("自動プレビュー時にプロジェクト全体を受け取ります"))
                .when(!info.capabilities.is_empty(), |card| card.child(format!("機能: {}", info.capabilities.join(", "))))
                .when(!info.permissions.is_empty(), |card| card.child(format!("権限: {}", info.permissions.join(", "))))
                .when(!info.dependencies.is_empty(), |card| card.child(format!("依存: {}", info.dependencies.join(", "))))
                .child(actions)
        }
    }
}

fn catalog_button(index: usize, update: bool, palette: Palette, cx: &Context<Gallery>) -> gpui::Stateful<gpui::Div> {
    file_button(if update { "更新" } else { "インストール" }, ("install-catalog", index), palette,
        cx.listener(move |view, _, _, cx| {
            let Some(item) = view.plugin_edit.as_ref().and_then(|edit| edit.catalog.get(index)).cloned() else { return };
            install_async(view, move || plugins::catalog::install(&item), cx);
        }))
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
        if !owner.upgrade().is_some_and(|editor| editor.read(cx).plugin_panels.open.iter().any(|panel| panel.id == id)) {
            return;
        }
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
        if view.plugin_panels.open.is_empty() && view.plugin_edit.is_none() {
            view.plugin_effect_index = None;
        }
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
    if let Err(error) = plugins::registry::ensure_active(plugin) {
        dismiss(view, focus, window, cx);
        crate::report_project_error(view, "プラグインを利用できません", error);
        sync_plugins(view, plugins::registry::list_with_preferences(), false, cx);
        return;
    }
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
