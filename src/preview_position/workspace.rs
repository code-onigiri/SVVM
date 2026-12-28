use super::*;
use dynamic_aero2_for_gpui::text_input::{TextInput, TextInputEvent};
use gpui::{ElementId, Entity, Focusable, Subscription};
use serde_json::Value;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Layout,
    Mesh,
    Rig,
    Stack,
    Material,
    Shape,
    Effects,
    Camera,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeTab {
    Planar,
    Geometry,
    Shading,
}

#[derive(Default)]
pub(crate) struct Workspace {
    pub(crate) tab: Tab,
    pub(super) graphs: graphs::State,
    pub(super) mesh: mesh::State,
    pub(crate) nav: nav::State,
    pub(super) props: properties::State,
    pub(super) transform: transform::State,
    pub(super) outliner: bool,
    hide_transform: bool,
    pub(crate) hide_settings: bool,
    pub(crate) hide_node_settings: bool,
    pub(super) node_tab: Option<NodeTab>,
    pub(crate) hide_nodes: bool,
    input: Option<Input>,
    pub(super) snap: Option<f32>,
    pub(super) angle: Option<f32>,
}

struct Input {
    id: ElementId,
    clip: Option<u64>,
    input: Entity<TextInput>,
    _subscription: Subscription,
    apply: Rc<dyn Fn(&mut Gallery, &str, &mut Context<Gallery>) -> Result<(), &'static str>>,
}

pub(super) fn model_data(clip: &Clip) -> Option<&Value> {
    Some(&clip.ymmp_opaque.as_ref()?.shape.as_ref()?.shape_parameter)
}
pub(super) fn model_data_mut(clip: &mut Clip) -> Result<&mut Value, &'static str> {
    let shape = clip
        .ymmp_opaque
        .as_mut()
        .and_then(|opaque| opaque.shape.as_mut())
        .ok_or("3Dアイテムを選択してください")?;
    if !shape.shape_parameter.is_object() {
        return Err("3D設定の形式が不正です");
    }
    Ok(&mut shape.shape_parameter)
}

pub(super) fn edit_model(
    view: &mut Gallery,
    id: u64,
    cx: &mut Context<Gallery>,
    change: impl FnOnce(&mut Clip) -> Result<(), &'static str>,
) -> bool {
    let Some(track) = view
        .project
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == id))
    else {
        return false;
    };
    let Some(original) = track.clips.iter().find(|c| c.id == id) else {
        return false;
    };
    let mut edited = original.clone();
    if let Err(message) = change(&mut edited) {
        view.status = message;
        cx.notify();
        return false;
    }
    if original.preview_locked && edited.preview_locked {
        view.status = "ロックを解除してください";
        cx.notify();
        return false;
    }
    let command = EditCommand::ReplaceClips {
        remove: vec![(track.id, id)],
        insert: vec![(track.id, edited)],
        moves: Default::default(),
    };
    if let Err(error) = view.history.execute(&mut view.project, command) {
        crate::report_project_error(view, "3Dの変更を適用できません", error);
        return false;
    }
    crate::schedule_autosave(view, cx);
    cx.notify();
    true
}

pub(super) fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    palette: Palette,
    cx: &Context<Gallery>,
    f: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static,
) -> Stateful<gpui::Div> {
    crate::file_button(
        label,
        id,
        palette,
        cx.listener(move |view, _, window, cx| {
            window.focus(&view.focus_handle);
            f(view, window, cx)
        }),
    )
    .h(px(22.))
    .px(px(5.))
    .text_size(px(11.))
    .flex_shrink_0()
}

fn finish_input(
    view: &mut Gallery,
    submit: bool,
    window: &mut Window,
    cx: &mut Context<Gallery>,
) -> bool {
    let Some(edit) = view.mesh_ui.input.take() else {
        return true;
    };
    if submit && edit.clip == view.selected_clip {
        let text = edit.input.read(cx).text().to_owned();
        if let Err(message) = (edit.apply)(view, &text, cx) {
            view.status = message;
            view.mesh_ui.input = Some(edit);
            cx.notify();
            return false;
        }
    }
    window.focus(&view.focus_handle);
    cx.notify();
    true
}

pub(super) fn field(
    view: &Gallery,
    id: impl Into<ElementId>,
    value: String,
    palette: Palette,
    cx: &Context<Gallery>,
    apply: impl Fn(&mut Gallery, &str, &mut Context<Gallery>) -> Result<(), &'static str> + 'static,
) -> gpui::AnyElement {
    let id = id.into();
    let width = if id == ElementId::from("graph-formula") {
        238.
    } else {
        90.
    };
    if let Some(edit) = &view.mesh_ui.input
        && edit.id == id
        && edit.clip == view.selected_clip
    {
        return div()
            .w(px(width))
            .flex_none()
            .child(edit.input.clone())
            .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                if view
                    .mesh_ui
                    .input
                    .as_ref()
                    .is_some_and(|e| e.input.read(cx).context_menu_open())
                {
                    return;
                }
                if let Some(e) = &view.mesh_ui.input {
                    e.input.update(cx, |input, cx| input.commit_composition(cx));
                }
                if !finish_input(view, true, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation()
                }
            }))
            .into_any_element();
    }
    let apply = Rc::new(apply);
    let label = if value.is_empty() {
        "…".to_owned()
    } else {
        value.clone()
    };
    action(id.clone(), label, palette, cx, move |view, window, cx| {
        let input = cx.new(|cx| {
            TextInput::new(value.clone(), view.theme, cx)
                .with_height(22.)
                .selected()
        });
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
            finish_input(view, matches!(event, TextInputEvent::Submit), window, cx);
        });
        window.focus(&input.read(cx).focus_handle(cx));
        view.mesh_ui.input = Some(Input {
            id: id.clone(),
            clip: view.selected_clip,
            input,
            _subscription: subscription,
            apply: apply.clone(),
        });
        cx.notify();
    })
    .w(px(width))
    .min_w_0()
    .overflow_hidden()
    .whitespace_nowrap()
    .into_any_element()
}

impl Workspace {
    pub(super) fn quantize(&self, drag: &mut Drag) {
        for index in [0, 1, 4, 3, 5, 6] {
            let step = if matches!(index, 0 | 1 | 4) {
                self.snap
            } else {
                self.angle
            };
            if let Some(step) = step
                && drag.original[index] != drag.target[index]
            {
                drag.target[index] =
                    ((drag.target[index] / step).round() * step).clamp(-100000., 100000.);
            }
        }
    }
    pub(crate) fn editing(&self) -> bool {
        self.input.is_some()
    }
    pub(crate) fn visible(view: &Gallery) -> bool {
        view.mesh_viewport && view.packages.enabled("composite")
    }
    pub(crate) fn selection_changed(&mut self) {
        self.graphs.clear_selection();
        self.input = None;
        self.transform = Default::default();
    }
    pub(crate) fn node_mode(view: &Gallery) -> bool {
        Self::visible(view) && view.mesh_ui.node_tab.is_some()
    }
    pub(crate) fn nodes_visible(view: &Gallery) -> bool {
        Self::node_mode(view) && !view.mesh_ui.hide_nodes
    }
    pub(crate) fn graph_open(view: &Gallery) -> bool {
        Self::nodes_visible(view)
            && crate::selected_clip_in_project(view)
                .is_some_and(|(_, c)| Self::editable_graph(view, c))
    }
    fn editable_graph(view: &Gallery, c: &Clip) -> bool {
        !c.preview_locked
            && (is_native_model(c)
                || (view.mesh_ui.node_tab == Some(NodeTab::Planar) && node_design::eligible(c)))
    }
    pub(crate) fn navigating(view: &Gallery) -> bool {
        Self::visible(view) && !view.is_playing && view.mesh_ui.nav.active()
    }
    pub(super) fn transforms(&self) -> bool {
        !self.hide_transform && self.tab == Tab::Layout
    }
    pub(super) fn toggle(view: &mut Gallery, cx: &mut Context<Gallery>) {
        let refresh = Self::navigating(view);
        view.mesh_viewport = !view.mesh_viewport;
        if !view.mesh_viewport {
            cancel(view, cx);
            view.mesh_ui = Self::default();
        }
        if refresh {
            schedule_preview(view, cx);
        }
        cx.notify();
    }
    pub(crate) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
        if !view.packages.enabled("composite") {
            return;
        }
        window.focus(&view.focus_handle);
        if !Self::visible(view) || (view.mesh_ui.hide_settings && view.mesh_ui.tab == Tab::Layout) {
            view.mesh_ui.tab = if supports_viewport(view) {
                Tab::Layout
            } else {
                Tab::Effects
            };
        }
        view.mesh_viewport = true;
        view.mesh_ui.hide_settings = false;
        cx.notify();
    }
    pub(crate) fn open_nodes(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
        if !view.packages.enabled("composite") {
            return;
        }
        window.focus(&view.focus_handle);
        if !Self::visible(view) {
            view.mesh_ui.hide_settings = true;
            view.mesh_viewport = true;
        }
        let tab = view.mesh_ui.node_tab.unwrap_or(NodeTab::Planar);
        Self::select_nodes(view, tab, cx);
    }
    pub(super) fn select_nodes(view: &mut Gallery, tab: NodeTab, cx: &mut Context<Gallery>) {
        if view.mesh_ui.node_tab != Some(tab) {
            view.mesh_ui.graphs.clear_selection();
            view.mesh_ui.node_tab = Some(tab);
        }
        view.mesh_ui.hide_nodes = false;
        view.mesh_ui.hide_node_settings = false;
        cx.notify();
    }
    pub(crate) fn input_key(
        view: &mut Gallery,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Gallery>,
    ) -> bool {
        let Some(edit) = &view.mesh_ui.input else {
            return false;
        };
        if !edit.input.read(cx).is_composing()
            && (event.keystroke.key == "tab"
                || event.keystroke.key == "s" && event.keystroke.modifiers.secondary())
        {
            return !finish_input(view, true, window, cx);
        }
        true
    }
    pub(crate) fn key(
        view: &mut Gallery,
        event: &gpui::KeyDownEvent,
        window: &Window,
        cx: &mut Context<Gallery>,
    ) -> bool {
        if !Self::visible(view) || view.is_playing || view.open_menu.is_some() {
            return false;
        }
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let in_panel =
            |pane: crate::EditorPane| view.detached[pane as usize] == Some(window.window_handle());
        let graph_window =
            in_panel(crate::EditorPane::Nodes) || in_panel(crate::EditorPane::NodeSettings);
        let studio_window = in_panel(crate::EditorPane::Studio);
        if !studio_window
            && Self::graph_open(view)
            && !mods.alt
            && graphs::key(view, key, mods.secondary(), cx)
        {
            return true;
        }
        if mods.secondary() {
            if key == "y" && !mods.alt && !mods.shift {
                crate::run_editor_command(view, crate::EditorCommand::Redo, window, cx);
                return true;
            }
            return false;
        }
        if graph_window || view.mesh_ui.hide_settings {
            if key == "escape" && !graph_window {
                Self::toggle(view, cx);
                return true;
            }
            return false;
        }
        if view.mesh_ui.tab == Tab::Mesh && !mods.alt && mesh::key(view, key, mods.shift, cx) {
            return true;
        }
        if !mods.alt && view.mesh_ui.tab == Tab::Layout && transform::key(view, key, cx) {
            return true;
        }
        if nav::key(view, key, mods.shift, mods.alt, cx) {
            return true;
        }
        if mods.alt {
            return false;
        }
        match key {
            "n" => {
                view.mesh_ui.tab = Tab::Layout;
                view.mesh_ui.hide_transform = !view.mesh_ui.hide_transform;
            }
            "escape" if view.mesh_ui.tab != Tab::Layout => view.mesh_ui.tab = Tab::Layout,
            "escape" => Self::toggle(view, cx),
            _ => return false,
        }
        cx.notify();
        true
    }
    pub(crate) fn toolbar(
        view: &Gallery,
        palette: Palette,
        cx: &mut Context<Gallery>,
    ) -> gpui::Div {
        let mut row = div().flex().items_center().flex_wrap().gap(px(2.));
        for (tab, name) in [
            (Tab::Layout, "レイアウト"),
            (Tab::Mesh, "メッシュ"),
            (Tab::Rig, "リグ・アニメ"),
            (Tab::Stack, "モディファイア"),
            (Tab::Material, "マテリアル"),
            (Tab::Shape, "図形・モデル"),
            (Tab::Effects, "エフェクト"),
            (Tab::Camera, "視点"),
            (Tab::Settings, "描画設定"),
        ] {
            row = row.child(
                action_button(
                    ("3d-tab", tab as usize),
                    name,
                    name,
                    palette,
                    true,
                    tab == view.mesh_ui.tab,
                    cx,
                    move |v, window, cx| {
                        if v.mesh_ui.tab != tab {
                            v.mesh_ui.transform = Default::default();
                            if tab == Tab::Layout && v.mesh_ui.nav.active() {
                                v.mesh_ui.nav = Default::default();
                                schedule_preview(v, cx);
                            }
                        }
                        v.mesh_ui.tab = tab;
                        window.focus(&v.focus_handle);
                        cx.notify();
                    },
                )
                .h(px(22.))
                .px(px(5.))
                .flex_none(),
            );
        }
        row.flex_none()
            .p(px(4.))
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border)
            .child(
                action_button(
                    "3d-outliner",
                    "アウトライナー",
                    "シーンの一覧・階層",
                    palette,
                    true,
                    view.mesh_ui.outliner,
                    cx,
                    |v, _, cx| {
                        v.mesh_ui.outliner = !v.mesh_ui.outliner;
                        cx.notify()
                    },
                )
                .h(px(22.)),
            )
            .child(action(
                "3d-nodes",
                "ノード設定",
                palette,
                cx,
                Self::open_nodes,
            ))
            .child(action(
                "3d-close",
                "3D設定を閉じる",
                palette,
                cx,
                |v, _, cx| {
                    if Self::node_mode(v) {
                        crate::EditorPane::Studio.set_visible(v, false, cx);
                    } else {
                        Self::toggle(v, cx);
                    }
                },
            ))
    }
    pub(crate) fn create(view: &Gallery, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .p(px(8.))
            .child("3Dアイテムを追加");
        for (i, name) in ["立方体", "光源", "環境", "モデル"].into_iter().enumerate() {
            panel = panel.child(action(("empty-3d", i), name, p, cx, move |v, _, cx| {
                properties::add(v, i, cx)
            }));
        }
        for c in view
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| c.ymmp_opaque.is_some())
        {
            let id = c.id;
            panel = panel.child(action(
                ("select-3d", id as usize),
                c.name.clone(),
                p,
                cx,
                move |v, _, cx| {
                    crate::select_only(v, Some(id));
                    v.reveal_selected_layer();
                    cx.notify()
                },
            ));
        }
        panel
    }
    pub(crate) fn sidebar(
        view: &Gallery,
        clip: &Clip,
        palette: Palette,
        cx: &mut Context<Gallery>,
    ) -> gpui::Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(3.))
            .text_size(px(11.));
        if view.mesh_ui.outliner || clip.preview_locked || !is_native_model(clip) {
            panel = panel.child(crate::inspector_section(
                view,
                "アウトライナー",
                palette,
                cx,
                |cx| properties::scene(view, clip, palette, cx),
            ));
        }
        let tab = view.mesh_ui.tab;
        if clip.preview_locked
            || (!is_native_model(clip)
                && !matches!(tab, Tab::Settings | Tab::Effects | Tab::Camera))
        {
            return panel;
        }
        let (label, body) = match tab {
            Tab::Layout => ("変形・スナップ", transform_panel(view, palette, cx)),
            Tab::Mesh => ("メッシュ編集", mesh::panel(view, clip, palette, cx)),
            Tab::Camera => ("視点・補助表示", nav::panel(view, clip, palette, cx)),
            _ => ("3D詳細設定", properties::panel(view, clip, palette, cx)),
        };
        panel.child(crate::inspector_section(view, label, palette, cx, |_| {
            div().flex().flex_col().p(px(5.)).child(body)
        }))
    }
    pub(crate) fn node_settings(view: &Gallery, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
        let mut tabs = div().flex().flex_wrap().gap(px(3.)).flex_none();
        for (tab, label) in [
            (NodeTab::Planar, "2Dノード"),
            (NodeTab::Geometry, "ジオメトリ"),
            (NodeTab::Shading, "シェーディング"),
        ] {
            tabs = tabs.child(
                action_button(
                    ("node-tab", tab as usize),
                    label,
                    label,
                    p,
                    true,
                    view.mesh_ui.node_tab == Some(tab),
                    cx,
                    move |v, window, cx| {
                        window.focus(&v.focus_handle);
                        Self::select_nodes(v, tab, cx);
                    },
                )
                .h(px(22.))
                .px(px(5.)),
            );
        }
        if view.mesh_ui.hide_settings {
            tabs = tabs.child(action("nodes-studio", "3D設定", p, cx, Self::open));
        }
        let mut body = div().flex().flex_col().gap(px(5.)).flex_none();
        if view.mesh_ui.node_tab == Some(NodeTab::Planar) {
            body = body.child(node_design::buttons(p, cx));
        }
        body = match crate::selected_clip_in_project(view) {
            Some((_, c)) if Self::editable_graph(view, c) => {
                body.child(graphs::panel(view, c, p, cx))
            }
            Some((_, c)) if c.preview_locked => {
                body.child("プレビュー操作のロックを解除してください")
            }
            _ if view.mesh_ui.node_tab == Some(NodeTab::Planar) => {
                body.child("映像・画像・テキストまたはモデルを選択してください")
            }
            _ => body.child("3Dモデルを選択してください"),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_size(px(11.))
            .p(px(4.))
            .gap(px(4.))
            .child(tabs)
            .child(
                div()
                    .id("node-settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
    }
    pub(crate) fn node_canvas(
        view: &mut Gallery,
        palette: Palette,
        cx: &mut Context<Gallery>,
    ) -> gpui::Div {
        let pane = div().relative().flex_1().min_h_0().overflow_hidden();
        if !Self::graph_open(view) {
            return pane
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.muted)
                .child("ノードを編集するアイテムを選択してください");
        }
        graphs::fit_initial(view, cx);
        let (_, clip) = crate::selected_clip_in_project(view).unwrap();
        pane.child(graphs::canvas(view, clip, palette, cx))
    }
    pub(crate) fn canvas(
        view: &Gallery,
        palette: Palette,
        cx: &mut Context<Gallery>,
    ) -> Option<gpui::Div> {
        if !Self::visible(view)
            || view.mesh_ui.hide_settings
            || view.is_playing
            || view.mesh_ui.tab != Tab::Mesh
        {
            return None;
        }
        let (_, clip) = crate::selected_clip_in_project(view)?;
        (!clip.preview_locked && is_native_model(clip))
            .then(|| mesh::canvas(view, clip, palette, cx))
    }
    pub(crate) fn overlay(
        view: &Gallery,
        palette: Palette,
        cx: &mut Context<Gallery>,
    ) -> Option<gpui::Div> {
        if !Self::visible(view)
            || view.is_playing
            || view.mesh_ui.hide_settings
            || view.mesh_ui.tab == Tab::Mesh
        {
            return None;
        }
        let (_, clip) = crate::selected_clip_in_project(view)?;
        Some(nav::overlay(view, clip, palette, cx).when_some(
            view.mesh_ui.transform.hint(),
            |layer, hint| {
                layer.child(
                    div()
                        .absolute()
                        .bottom(px(4.))
                        .left(px(6.))
                        .bg(palette.surface)
                        .text_color(palette.foreground)
                        .text_size(px(12.))
                        .p(px(4.))
                        .child(hint),
                )
            },
        ))
    }
}

fn transform_panel(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let mut panel = div().flex().flex_col().gap(px(4.)).child(
        div()
            .flex()
            .gap(px(3.))
            .child(action_button(
                "3d-transform",
                "変形 (N)",
                "変形パネルを切り替え",
                palette,
                true,
                view.mesh_ui.transforms(),
                cx,
                |v, _, cx| {
                    v.mesh_ui.hide_transform = !v.mesh_ui.hide_transform;
                    cx.notify()
                },
            ))
            .child(action_button(
                "3d-undo",
                "戻す",
                "Ctrl+Z",
                palette,
                view.history.can_undo(),
                false,
                cx,
                |v, w, cx| crate::run_editor_command(v, crate::EditorCommand::Undo, w, cx),
            ))
            .child(action_button(
                "3d-redo",
                "やり直す",
                "Ctrl+Y",
                palette,
                view.history.can_redo(),
                false,
                cx,
                |v, w, cx| crate::run_editor_command(v, crate::EditorCommand::Redo, w, cx),
            )),
    );
    panel = panel
        .child(
            div()
                .flex()
                .gap(px(4.))
                .child(action(
                    "mesh-local",
                    if view.mesh_ui.transform.local {
                        "ローカル (Q)"
                    } else {
                        "ワールド (Q)"
                    },
                    palette,
                    cx,
                    |v, _, cx| {
                        transform::key(v, "q", cx);
                    },
                ))
                .child(action(
                    "mesh-keys",
                    if view.mesh_ui.transform.nearest {
                        "最寄りのキー"
                    } else {
                        "全体編集"
                    },
                    palette,
                    cx,
                    |v, _, cx| {
                        v.mesh_ui.transform.nearest = !v.mesh_ui.transform.nearest;
                        cx.notify()
                    },
                )),
        )
        .child(
            div().flex().gap(px(4.)).children(
                [("g", "移動 G"), ("r", "回転 R"), ("s", "拡縮 S (%)")]
                    .into_iter()
                    .map(|(k, label)| {
                        action(k, label, palette, cx, move |v, w, cx| {
                            w.focus(&v.focus_handle);
                            transform::key(v, k, cx);
                        })
                    }),
            ),
        );
    for (index, label, value) in [
        (0, "移動間隔 (px)", view.mesh_ui.snap),
        (1, "角度間隔 (°)", view.mesh_ui.angle),
    ] {
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(div().w(px(98.)).child(label))
                .child(field(
                    view,
                    ("3d-snap", index as usize),
                    value.unwrap_or_default().to_string(),
                    palette,
                    cx,
                    move |v, text, _| {
                        let n = crate::input_number(text)
                            .filter(|v| (0.0..=100000.).contains(v))
                            .ok_or("0～100000 の値を入力してください")?;
                        let slot = if index == 0 {
                            &mut v.mesh_ui.snap
                        } else {
                            &mut v.mesh_ui.angle
                        };
                        *slot = (n > 0.).then_some(n);
                        Ok(())
                    },
                ))
                .child(div().text_color(palette.muted).child("0: 自動")),
        );
    }
    if let Some((_, clip)) = crate::selected_clip_in_project(view)
        && let Some(part) = parts::inspector(view, clip, palette, cx)
    {
        panel = panel.child(part);
    }
    panel
}
