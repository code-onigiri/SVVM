use super::{Gallery, bind_dialog_action, dialog_checkbox, file_button, item_color_editor::Picker};
use crate::plugins::{self, Command, Plugin};
use dynamic_aero2_for_gpui::{
    Palette, controls,
    text_input::{TextInput, TextInputEvent},
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, PathPromptOptions, Point, Subscription, Window,
    div, prelude::*, px, rgba,
};
use serde_json::{Map, Value};
use std::path::PathBuf;

enum Page {
    Manager,
    Configure { plugin: Plugin, command: Command },
}
#[derive(Clone, Copy)]
enum Confirm {
    Enable,
    Disable,
    Remove,
}

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    page: Page,
    plugins: Vec<Plugin>,
    catalog: Vec<plugins::catalog::Entry>,
    fields: Vec<(String, Entity<TextInput>, Subscription)>,
    colors: Vec<(usize, Picker)>,
    installing: bool,
    error: Option<String>,
    confirm: Option<(String, Confirm)>,
}

pub(crate) struct Panels {
    open: Vec<Panel>,
    positions: std::collections::HashMap<String, (f32, f32)>,
    drag: Option<(String, Point<gpui::Pixels>)>,
}

struct Panel {
    id: String,
    edit: Edit,
}

impl Default for Panels {
    fn default() -> Self {
        let positions = panel_positions_path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            open: Vec::new(),
            positions,
            drag: None,
        }
    }
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.fields.iter().any(|(_, field, _)| field.read(cx).is_composing())
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.open_menu = None;
    let (installed, error) = match plugins::registry::list() {
        Ok(installed) => (installed, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    view.plugin_edit = Some(Edit {
        focus: cx.focus_handle(),
        page: Page::Manager,
        plugins: installed,
        catalog: Vec::new(),
        fields: Vec::new(),
        colors: Vec::new(),
        installing: false,
        error,
        confirm: None,
    });
    window.focus(&view.plugin_edit.as_ref().unwrap().focus);
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async { plugins::catalog::load() }).await;
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.plugin_edit {
                if matches!(edit.page, Page::Manager) {
                    match result {
                        Ok(entries) => edit.catalog = entries,
                        Err(error) => edit.error = Some(error),
                    }
                    cx.notify();
                }
            }
        });
    })
    .detach();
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
            .spawn(async move { run().and_then(|_| plugins::registry::list()) })
            .await;
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.plugin_edit {
                edit.installing = false;
                match result {
                    Ok(plugins) => edit.plugins = plugins,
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
    if command.kind == "shader" && !command.generator {
        if let Some(effect) =
            super::selected_clip_in_project(view).and_then(|(_, clip)| clip.plugin_effect.as_ref())
            && effect.plugin == plugin.manifest.plugin.id
            && effect.command == command.id
        {
            values = effect.parameters.clone();
        }
    }
    let focus = cx.focus_handle();
    let mut colors = Vec::new();
    let fields = command
        .parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| {
            let text = display_value(values.get(&parameter.id).unwrap_or(&parameter.default));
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
    let id = format!("{}:{}", plugin.manifest.plugin.id, command.id);
    view.plugin_panels.open.retain(|p| p.id != id);
    crate::clear_plugin_preview(view, cx);
    view.plugin_edit = Some(Edit {
        focus,
        page: Page::Configure { plugin, command },
        plugins: Vec::new(),
        catalog: Vec::new(),
        fields,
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
    let result = match action {
        Confirm::Enable => plugins::registry::set_enabled(&id, true),
        Confirm::Disable => plugins::registry::set_enabled(&id, false),
        Confirm::Remove => plugins::registry::uninstall(&id),
    };
    if result.is_ok() {
        crate::schedule_preview(view, cx);
    }
    let panels_changed = result.is_ok() && matches!(action, Confirm::Disable | Confirm::Remove);
    if panels_changed {
        view.plugin_panels.open.retain(
            |panel| !matches!(&panel.edit.page, Page::Configure { plugin, .. } if plugin.manifest.plugin.id == id),
        );
        crate::clear_plugin_preview(view, cx);
    }
    let result = result.and_then(|()| plugins::registry::list());
    if let Some(edit) = &mut view.plugin_edit {
        match result {
            Ok(plugins) => {
                edit.plugins = plugins;
                edit.error = None;
            }
            Err(error) => edit.error = Some(error),
        }
    }
    cx.notify();
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let title = match edit.page {
        Page::Manager => "プラグイン管理",
        Page::Configure { .. } => "プラグインを設定",
    };
    let body = match &edit.page {
        Page::Manager => manager_body(edit, palette, cx),
        Page::Configure { plugin, command } => configure_body(edit, plugin, command, palette, cx),
    };
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x00000050))
        .flex()
        .items_center()
        .justify_center()
        .p(px(12.))
        .child(crate::popup::movable(
            div()
                .id("plugin-editor")
                .track_focus(&edit.focus)
                .tab_index(-1)
                .tab_stop(false)
                .tab_group()
                .w(px(520.))
                .max_w_full()
                .max_h_full()
                .flex()
                .flex_col()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .shadow_sm()
                .child(controls::pane_header(title, theme).cursor(gpui::CursorStyle::OpenHand))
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
                        .max_h(px(480.))
                        .overflow_y_scroll()
                        .p(px(12.))
                        .text_size(px(12.))
                        .child(body),
                )
                .child(
                    div()
                        .flex()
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
                ),
        ))
}

fn manager_body(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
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
    panel = panel.child(controls::menu_group_label("インストール済み", palette.theme()));
    if edit.plugins.is_empty() {
        panel = panel.child(
            div()
                .text_color(palette.muted)
                .child("インストール済みプラグインはありません。"),
        );
    }
    for (index, plugin) in edit.plugins.iter().enumerate() {
        let id = plugin.manifest.plugin.id.clone();
        let name = plugin.manifest.plugin.name.clone();
        let description = plugin.manifest.plugin.description.clone();
        let enabled = plugin.enabled;
        let remove_id = id.clone();
        let action = if enabled { Confirm::Disable } else { Confirm::Enable };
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
                        .when(!description.is_empty(), |row| {
                            row.child(div().text_color(palette.muted).child(description))
                        }),
                )
                .child(bind_dialog_action(
                    controls::button(
                        ("toggle-plugin", index),
                        if enabled { "無効化" } else { "有効化" },
                        palette.theme(),
                    ),
                    palette,
                    cx.listener(move |view, _, window, cx| set_confirm(view, &id, action, window, cx)),
                ))
                .child(bind_dialog_action(
                    controls::button(("remove-plugin", index), "削除", palette.theme()),
                    palette,
                    cx.listener(move |view, _, window, cx| {
                        set_confirm(view, &remove_id, Confirm::Remove, window, cx)
                    }),
                )),
        );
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
        let label = match action {
            Confirm::Enable if external => {
                "このプラグインを信頼して有効化しますか？外部コマンドはこのユーザーの権限で実行されます。"
            }
            Confirm::Enable => "このプラグインを有効にしますか？",
            Confirm::Disable => "このプラグインを無効にしますか？",
            Confirm::Remove => "このプラグインを完全に削除しますか？",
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
    for (index, entry) in edit.catalog.iter().enumerate() {
        let installed = edit.plugins.iter().find(|p| p.manifest.plugin.id == entry.id);
        if installed.is_some_and(|p| p.manifest.plugin.version == entry.version) {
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
                        .child(
                            div()
                                .text_color(palette.muted)
                                .child(format!("v{} — {}", item.version, item.description)),
                        ),
                )
                .child(bind_dialog_action(
                    controls::button(
                        ("install-catalog", index),
                        if installed.is_some() {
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
        });
    for (index, (p, (_, field, _))) in command.parameters.iter().zip(&edit.fields).enumerate() {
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
    let Page::Configure { plugin, command } = &edit.page else {
        return;
    };
    let id = format!("{}:{}", plugin.manifest.plugin.id, command.id);
    let offset = 24. + view.plugin_panels.open.len() as f32 * 24.;
    view.plugin_panels
        .positions
        .entry(id.clone())
        .or_insert((offset, offset));
    view.plugin_panels.open.push(Panel { id, edit });
    window.focus(&view.focus_handle);
    cx.notify();
}

fn panel_positions_path() -> Option<PathBuf> {
    crate::workspace::config_path().map(|p| p.with_file_name("plugin-panels.json"))
}

fn finish_drag(view: &mut Gallery, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Gallery>) {
    if view.plugin_panels.drag.take().is_none() {
        return;
    }
    if let Some(path) = panel_positions_path()
        && let Ok(bytes) = serde_json::to_vec(&view.plugin_panels.positions)
        && let Err(e) = crate::workspace::Workspace::write_config(&path, &bytes)
    {
        crate::report_project_error(view, "パネル位置を保存できませんでした", e.to_string());
    }
    cx.notify();
}

pub(crate) fn panels(
    view: &Gallery,
    palette: Palette,
    width: f32,
    height: f32,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let max_x = (width - 420.).max(0.);
    let max_y = (height - 146.).max(0.);
    div()
        .absolute()
        .inset_0()
        .when(view.plugin_panels.drag.is_some(), |root| {
            root.occlude()
                .on_mouse_move(cx.listener(move |v, event: &gpui::MouseMoveEvent, _, cx| {
                    if let Some((id, grab)) = &v.plugin_panels.drag
                        && let Some(pos) = v.plugin_panels.positions.get_mut(id)
                    {
                        let p = event.position - *grab;
                        *pos = (f32::from(p.x).clamp(0., max_x), f32::from(p.y).clamp(0., max_y));
                        cx.notify();
                    }
                }))
                .on_mouse_up(gpui::MouseButton::Left, cx.listener(finish_drag))
                .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(finish_drag))
        })
        .children(view.plugin_panels.open.iter().map(|panel| {
            let edit = &panel.edit;
            let Page::Configure { plugin, command } = &edit.page else {
                unreachable!()
            };
            let id = panel.id.clone();
            let (x, y) = view.plugin_panels.positions[&id];
            let (x, y) = (x.clamp(0., max_x), y.clamp(0., max_y));
            let focus = edit.focus.clone();
            let unpin = focus.clone();
            div()
                .id(gpui::SharedString::from(id.clone()))
                .occlude()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(420.))
                .max_w_full()
                .max_h(px((height - 106. - y).clamp(120., 560.)))
                .flex()
                .flex_col()
                .border_1()
                .text_size(px(12.))
                .border_color(palette.border)
                .bg(palette.surface)
                .shadow_sm()
                .track_focus(&edit.focus)
                .tab_group()
                .child(
                    controls::pane_header("プラグイン", palette.theme())
                        .cursor(gpui::CursorStyle::OpenHand)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |v, event: &gpui::MouseDownEvent, _, cx| {
                                v.plugin_panels.drag =
                                    Some((id.clone(), event.position - gpui::point(px(x), px(y))));
                                if let Some(i) = v.plugin_panels.open.iter().position(|p| p.id == id) {
                                    v.plugin_panels.open[i..].rotate_left(1);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
                .children(edit.error.iter().map(|e| div().p(px(6.)).child(e.clone())))
                .child(
                    div()
                        .id("panel-content")
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(10.))
                        .child(configure_body(edit, plugin, command, palette, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .justify_end()
                        .gap(px(6.))
                        .p(px(8.))
                        .child(file_button(
                            "閉じる",
                            "panel-close",
                            palette,
                            cx.listener(move |v, _, w, cx| dismiss(v, &focus, w, cx)),
                        ))
                        .child(file_button(
                            "ピン留め解除",
                            "panel-unpin",
                            palette,
                            cx.listener(move |v, _, w, cx| {
                                if let Some(i) = v.plugin_panels.open.iter().position(|p| p.edit.focus == unpin) {
                                    v.plugin_edit = Some(v.plugin_panels.open.remove(i).edit);
                                    w.focus(&unpin);
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(actions(edit, palette, cx)),
                )
        }))
}

fn actions(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let shader =
        matches!(&edit.page, Page::Configure {command, ..} if command.kind == "shader" && !command.generator);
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
            if shader { "素材として追加" } else { "実行" },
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
    view.plugin_panels.open.retain(|p| p.edit.focus != *focus);
    cancel(view, window, cx);
}

pub(crate) fn panel_key(
    view: &mut Gallery,
    event: &gpui::KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<Gallery>,
) -> bool {
    let Some(panel) = view
        .plugin_panels
        .open
        .iter()
        .find(|p| p.edit.focus.contains_focused(window, cx))
    else {
        return false;
    };
    if event.keystroke.key == "escape" && !panel.edit.is_composing(cx) {
        let focus = panel.edit.focus.clone();
        dismiss(view, &focus, window, cx);
    }
    true
}

fn values(edit: &Edit, command: &Command, cx: &App) -> Value {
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
                Some((from, to)) if command.kind == "shader" => {
                    serde_json::json!({"from": number(from), "to": number(to)})
                }
                _ => number(&text),
            },
            _ => Value::String(text.to_owned()),
        };
        map.insert(parameter.id.clone(), value);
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
    let params = values(edit, command, cx);
    let (plugin, command) = (plugin.clone(), command.clone());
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
    let Page::Configure { plugin, command } = &edit.page else {
        return;
    };
    let params = values(edit, command, cx);
    if let Err(error) = plugins::save_parameters(plugin, command, &params) {
        edit.error = Some(error);
        cx.notify();
        return;
    }
    edit.error = None;
    let (plugin, command) = (plugin.clone(), command.clone());
    if apply {
        crate::apply_plugin_effect(view, &plugin, &command, params, window, cx);
    } else {
        crate::clear_plugin_preview(view, cx);
        super::launch_plugin(view, plugin, command, params, window, cx);
    }
}
