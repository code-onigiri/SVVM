use super::*;
use serde::{Deserialize, Serialize};
use EditorPane::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum EditorPane { Preview, Timeline, Inspector, Dialogue, Media, Nodes, Studio, NodeSettings }

pub(super) const PANES: [EditorPane; 8] = [Preview, Timeline, Inspector, Dialogue, Media, Nodes, Studio, NodeSettings];
const GAP: f32 = 5.;
pub(super) const HEADER: f32 = 18.;
/// Title and menu rows above the docked panes; macOS shows both in the system chrome.
pub(super) const WINDOW_CHROME: f32 = if cfg!(target_os = "macos") { 0. } else { 43. };

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Dock {
    tree: Node,
    pub timeline_hidden: bool,
    pub dialogue_hidden: bool,
    pub media_visible: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Layout {
    tree: Node,
    #[serde(default = "shown")]
    pub(super) preview_visible: bool,
    #[serde(default = "shown")]
    pub(super) inspector_visible: bool,
    #[serde(default = "shown")]
    timeline_visible: bool,
    #[serde(default = "shown")]
    dialogue_visible: bool,
    #[serde(default)]
    media_visible: bool,
}

fn shown() -> bool { true }

impl Layout {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !(self.preview_visible || self.inspector_visible || self.timeline_visible) {
            return Err("dock must show preview, inspector or timeline even without optional plugins".into());
        }
        if !self.tree.valid_tree(true) {
            return Err("dock requires each pane exactly once and split ratios from 0.05 to 0.95".into());
        }
        Ok(())
    }

    pub(super) fn build(&self) -> Dock {
        Dock {
            tree: self.tree.clone(),
            timeline_hidden: !self.timeline_visible,
            dialogue_hidden: !self.dialogue_visible,
            media_visible: self.media_visible,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Node {
    Panel(EditorPane),
    Split { vertical: bool, size: Extent, children: Box<[Node; 2]> },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Extent { First(f32), Last(f32), Ratio(f32) }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

impl Rect {
    fn split(self, vertical: bool, first: f32, gap: f32) -> [Self; 3] {
        let after = first + gap;
        if vertical {
            [Self { h: first, ..self }, Self { y: self.y + first, h: gap, ..self },
             Self { y: self.y + after, h: self.h - after, ..self }]
        } else {
            [Self { w: first, ..self }, Self { x: self.x + first, w: gap, ..self },
             Self { x: self.x + after, w: self.w - after, ..self }]
        }
    }

    fn element(self) -> gpui::Div {
        div().absolute().left(px(self.x)).top(px(self.y)).w(px(self.w)).h(px(self.h))
    }

    pub fn preview_size(self, header: f32) -> (f32, f32) {
        (self.w.max(1.), (self.h - header - 23.).max(1.))
    }
}

#[derive(Clone, Copy)]
struct Divider { id: usize, vertical: bool, bounds: Rect, first: f32, available: f32 }

#[derive(Default)]
pub(super) struct Geometry {
    pub panels: [Rect; PANES.len()],
    dividers: Vec<Divider>,
}

impl Node {
    fn split(vertical: bool, size: Extent, a: Self, b: Self) -> Self {
        Self::Split { vertical, size, children: Box::new([a, b]) }
    }

    fn valid_tree(&self, profile: bool) -> bool {
        let mut seen = [false; PANES.len()];
        // Layouts saved before the studio panes were introduced have only the original panels.
        self.valid(&mut seen, PANES.len() - 1, profile) && seen[..Nodes as usize].iter().all(|v| *v)
    }

    fn valid(&self, seen: &mut [bool; PANES.len()], remaining: usize, profile: bool) -> bool {
        match self {
            Self::Panel(pane) => !std::mem::replace(&mut seen[*pane as usize], true),
            Self::Split { size, children, .. } => {
                let valid = match size {
                    Extent::First(n) | Extent::Last(n) => !profile && n.is_finite() && *n > 0.,
                    Extent::Ratio(n) if profile => (0.05..=0.95).contains(n),
                    Extent::Ratio(n) => *n > 0. && *n < 1.,
                };
                remaining > 0 && valid && children.iter().all(|n| n.valid(seen, remaining - 1, profile))
            }
        }
    }

    fn find(&mut self, target: EditorPane) -> Option<&mut Self> {
        match self {
            Self::Panel(p) if *p == target => Some(self),
            Self::Split { children, .. } => children.iter_mut().find_map(|n| n.find(target)),
            _ => None,
        }
    }

    fn remove(&mut self, pane: EditorPane) -> bool {
        let Self::Split { children, .. } = self else { return false };
        if let Some(i) = children.iter().position(|n| *n == Self::Panel(pane)) {
            *self = std::mem::replace(&mut children[1 - i], Self::Panel(pane));
            true
        } else {
            children.iter_mut().any(|n| n.remove(pane))
        }
    }

    fn resize(&mut self, id: usize, target: usize, ratio: f32) {
        let Self::Split { size, children, .. } = self else { return };
        if id == target { *size = Extent::Ratio(ratio); }
        else {
            children[0].resize(id * 2, target, ratio);
            children[1].resize(id * 2 + 1, target, ratio);
        }
    }

    fn minimum(&self, shown: &[bool; PANES.len()]) -> Option<[f32; 2]> {
        match self {
            Self::Panel(pane) => shown[*pane as usize].then_some(match pane {
                Preview => [160., 80.], Timeline => [180., 140.], Inspector => [245., 65.],
                Dialogue => [200., 46.], Media => [180., 100.],
                Nodes => [200., 120.], Studio | NodeSettings => [260., 145.],
            }),
            Self::Split { vertical, children, .. } => {
                let a = children[0].minimum(shown);
                let b = children[1].minimum(shown);
                match (a, b) {
                    (Some(a), Some(b)) => Some(std::array::from_fn(|i| if i == *vertical as usize {
                        a[i] + GAP + b[i]
                    } else { a[i].max(b[i]) })),
                    _ => a.or(b),
                }
            }
        }
    }

    fn place(&self, id: usize, bounds: Rect, shown: &[bool; PANES.len()], out: &mut Geometry) {
        match self {
            Self::Panel(pane) => if shown[*pane as usize] { out.panels[*pane as usize] = bounds; },
            Self::Split { vertical, size, children } => {
                let [a, b] = children.each_ref().map(|n| n.minimum(shown));
                let (Some(a), Some(b)) = (a, b) else {
                    let i = usize::from(a.is_none());
                    children[i].place(id * 2 + i, bounds, shown, out);
                    return;
                };
                let available = (if *vertical { bounds.h } else { bounds.w } - GAP).max(1.);
                let axis = *vertical as usize;
                let first = match size {
                    Extent::First(n) => *n, Extent::Last(n) => available - n, Extent::Ratio(n) => (available * n).round(),
                };
                let first = if available < a[axis] + b[axis] { (available * a[axis] / (a[axis] + b[axis])).round() }
                    else { first.clamp(a[axis], available - b[axis]) };
                let [left, bar, right] = bounds.split(*vertical, first, GAP);
                out.dividers.push(Divider { id, bounds: bar, vertical: *vertical, first, available });
                children[0].place(id * 2, left, shown, out);
                children[1].place(id * 2 + 1, right, shown, out);
            }
        }
    }
}

impl Dock {
    pub fn legacy(width: Option<f32>, height: f32, side: workspace::InspectorDock) -> Self {
        use Node::Panel;
        let stack = Node::split(true, Extent::Last(46.),
            Node::split(true, Extent::First(height + HEADER + 23.), Panel(Preview), Panel(Timeline)), Panel(Dialogue));
        let main = Node::split(false, Extent::Last(300.), stack, Panel(Media));
        let tree = match side {
            workspace::InspectorDock::Left => Node::split(false, width.map_or(Extent::First(396.), Extent::Last), Panel(Inspector), main),
            workspace::InspectorDock::Right => Node::split(false, width.map_or(Extent::Last(396.), Extent::First), main, Panel(Inspector)),
        };
        Self { tree, timeline_hidden: false, dialogue_hidden: false, media_visible: false }
    }

    pub fn valid(&self) -> bool {
        self.tree.valid_tree(false)
    }

    pub fn inspector_side(&self) -> Option<workspace::InspectorDock> {
        let Node::Split { vertical: false, children, .. } = &self.tree else { return None };
        fn settings(node: &Node) -> bool {
            match node {
                Node::Panel(p) => matches!(p, Studio | NodeSettings),
                Node::Split { children, .. } => children.iter().all(settings),
            }
        }
        fn inspector(node: &Node) -> bool {
            match node {
                Node::Panel(p) => *p == Inspector,
                Node::Split { children, .. } => (inspector(&children[0]) && settings(&children[1]))
                    || (settings(&children[0]) && inspector(&children[1])),
            }
        }
        if inspector(&children[0]) { Some(workspace::InspectorDock::Left) }
        else if inspector(&children[1]) { Some(workspace::InspectorDock::Right) }
        else { None }
    }

    fn insert(&mut self, source: EditorPane, target: Option<EditorPane>, vertical: bool, before: bool) {
        if Some(source) == target { return; }
        self.tree.remove(source);
        let slot = match target { Some(p) => self.tree.find(p).unwrap(), None => &mut self.tree };
        let item = Node::Panel(source);
        let old = std::mem::replace(slot, Node::Panel(source));
        let size = match (source, vertical) {
            (Dialogue, true) => Some(62.), (Inspector | Media, false) => Some(340.), _ => None,
        };
        *slot = if before { Node::split(vertical, size.map_or(Extent::Ratio(0.5), Extent::First), item, old) }
            else { Node::split(vertical, size.map_or(Extent::Ratio(0.5), Extent::Last), old, item) };
    }

    pub fn inspector(&mut self, side: workspace::InspectorDock) {
        self.insert(Inspector, None, false, side == workspace::InspectorDock::Left);
    }

    fn add_workspace_panes(&mut self) {
        for (pane, anchor, vertical, ratio) in [
            (Nodes, Preview, false, 0.38), (Studio, Inspector, true, 0.6), (NodeSettings, Studio, true, 0.55),
        ] {
            if self.tree.find(pane).is_some() { continue; }
            let Some(slot) = self.tree.find(anchor) else { continue };
            let pair = if vertical { [pane, anchor] } else { [anchor, pane] };
            *slot = Node::split(vertical, Extent::Ratio(ratio), Node::Panel(pair[0]), Node::Panel(pair[1]));
        }
    }

    fn arrange(&self, bounds: Rect, shown: [bool; PANES.len()]) -> Geometry {
        let mut out = Geometry::default();
        self.tree.place(1, bounds, &shown, &mut out);
        out
    }
}

impl Gallery {
    pub(super) fn preview_size(&self) -> (f32, f32) {
        let header = if self.tool_titles_visible && self.detached[Preview as usize].is_none() { HEADER } else { 0. };
        self.panel_bounds[Preview as usize].preview_size(header)
    }

    pub(super) fn geometry(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Geometry {
        if Media.visible(self) && self.media_bin.is_none() {
            media_bin::open(self, window, cx);
        } else if !Media.visible(self) {
            self.media_bin = None;
        }
        let size = window.viewport_size();
        let bounds = Rect {
            w: (f32::from(size.width) - 2.).max(1.),
            h: (f32::from(size.height) - WINDOW_CHROME - 2. - if self.status_bar_hidden { 0. } else { 26. }).max(1.),
            ..Default::default()
        };
        if preview_position::Workspace::visible(self) {
            self.dock.add_workspace_panes();
        }
        for pane in [Nodes, Studio, NodeSettings] {
            if !pane.visible(self) { self.detached[pane as usize] = None; }
        }
        let shown = PANES.map(|p| p.visible(self) && self.detached[p as usize].is_none());
        let geometry = self.dock.arrange(bounds, shown);
        for (i, rect) in geometry.panels.iter().enumerate() {
            if shown[i] { self.panel_bounds[i] = *rect; }
        }
        geometry
    }
}

impl EditorPane {
    pub fn title(self) -> &'static str {
        match self {
            Preview => "プレビュー", Timeline => "タイムライン", Inspector => "アイテムのプロパティ",
            Dialogue => "セリフ入力", Media => "素材管理",
            Nodes => "ノードキャンバス", Studio => "3D設定", NodeSettings => "ノード設定",
        }
    }

    pub fn visible(self, view: &Gallery) -> bool {
        match self {
            Preview => view.preview_visible, Inspector => view.inspector_visible,
            Timeline => !view.dock.timeline_hidden, Dialogue => view.packages.enabled("dialogue") && !view.dock.dialogue_hidden,
            Media => view.packages.enabled("library") && view.dock.media_visible,
            Nodes => preview_position::Workspace::nodes_visible(view),
            Studio => preview_position::Workspace::visible(view) && !view.mesh_ui.hide_settings,
            NodeSettings => preview_position::Workspace::node_mode(view) && !view.mesh_ui.hide_node_settings,
        }
    }

    pub fn set_visible(self, view: &mut Gallery, visible: bool, cx: &mut Context<Gallery>) {
        if !visible {
            view.detached[self as usize] = None;
            view.open_menu = None;
        }
        match self {
            Preview => {
                view.preview_visible = visible;
                if visible { schedule_preview(view, cx); } else { preview_position::cancel(view, cx); }
            }
            Inspector => view.inspector_visible = visible,
            Timeline => view.dock.timeline_hidden = !visible,
            Dialogue => {
                view.dock.dialogue_hidden = !visible;
                view.dialogue_menu_open = false;
            }
            Media => view.dock.media_visible = visible,
            Nodes => view.mesh_ui.hide_nodes = !visible,
            Studio => view.mesh_ui.hide_settings = !visible,
            NodeSettings => view.mesh_ui.hide_node_settings = !visible,
        }
        save_workspace(view);
        cx.notify();
    }

    fn header(self, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
        let theme = palette.theme();
        let button = move |id: &'static str, icon: Icon, text: &'static str, action: Rc<ButtonAction>| {
            controls::button((id, self as usize), "", theme)
                .child(icon.view(palette.foreground).size(px(12.)))
                .h(px(16.)).w(px(20.)).min_w_0().px_0()
                .border_color(gpui::transparent_black()).bg(gpui::transparent_black())
                .focusable().tab_stop(true)
                .tooltip(move |_, cx| cx.new(|_| EditorTooltip { text: text.into(), theme }).into())
                .on_click(button_click_handler(action.clone())).on_key_down(button_key_handler(action))
        };
        controls::pane_header("", theme).h(px(HEADER)).flex_none().px(px(3.)).text_size(px(10.5))
            .child(div().id(("dock-title", self as usize)).flex_1().min_w_0().truncate().h_full()
                .flex().items_center().cursor(gpui::CursorStyle::OpenHand).child(self.title())
                .tooltip(move |_, cx| cx.new(|_| EditorTooltip {
                    text: "移動先のパネルの上下左右にドラッグ".into(), theme,
                }).into())
                .on_drag(self, move |_, _, _, cx| cx.new(|_| Moving(self, palette))))
            .child(button("undock", Icon::DockPane, "別ウィンドウで開く", Rc::new(cx.listener(move |view, _, window, cx| {
                window.focus(&view.focus_handle);
                self.detach(view, cx);
            }))))
            .child(button("hide-panel", Icon::ClosePane, "非表示（ツールから再表示）", Rc::new(cx.listener(move |view, _, window, cx| {
                window.focus(&view.focus_handle);
                self.set_visible(view, false, cx);
            }))))
    }

    fn detach(self, view: &Gallery, cx: &mut Context<Gallery>) {
        let rect = view.panel_bounds[self as usize];
        let owner = cx.weak_entity();
        cx.defer(move |cx| {
            let Some(editor) = owner.upgrade() else { return };
            let options = WindowOptions {
                kind: gpui::WindowKind::Floating,
                window_decorations: Some(WindowDecorations::Client), titlebar: crate::native_titlebar(),
                window_bounds: Some(gpui::WindowBounds::centered(size(px(rect.w.max(360.)), px(rect.h.max(145.))), cx)),
                window_min_size: Some(size(px(260.), px(if self == Dialogue { 68. } else { 170. }))),
                ..Default::default()
            };
            let result = cx.open_window(options, |window, cx| {
                let handle = window.window_handle();
                window.set_window_title(&format!("SVVM — {}", self.title()));
                window.set_app_id("svvm");
                editor.update(cx, |v, cx| {
                    v.detached[self as usize] = Some(handle);
                    v.dialogue_menu_open = false;
                    window.focus(&v.focus_handle);
                    cx.notify();
                });
                let close = owner.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = close.update(cx, |v, cx| self.restore(v, cx));
                    true
                });
                cx.new(|cx: &mut Context<Detached>| {
                    cx.observe(&editor, |_, _, cx| cx.notify()).detach();
                    cx.observe_release(&editor, |_, _, cx| cx.notify()).detach();
                    Detached { pane: self, owner }
                })
            });
            if let Err(error) = result {
                editor.update(cx, |view, cx| {
                    self.restore(view, cx);
                    report_project_error(view, "ウィンドウを開けませんでした", error.to_string());
                });
            }
        });
    }

    fn restore(self, view: &mut Gallery, cx: &mut Context<Gallery>) {
        view.detached[self as usize] = None;
        view.dialogue_menu_open = false;
        view.open_menu = None;
        cx.notify();
    }
}

pub(super) fn profiles(_view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let slots = ["セリフ", "映像", "録画"];
    div().flex().flex_col().gap(px(2.)).p(px(4.)).text_color(palette.foreground).bg(palette.raised)
        .child(div().text_size(px(11.)).child("レイアウト"))
        .children(slots.into_iter().enumerate().map(|(index,name)| {
            let save_name = name.to_owned();
            let load_name = name.to_owned();
            div().flex().items_center().gap(px(4.)).child(
                div().flex_1().text_size(px(11.)).child(name)
            ).child(
                div().id(("save-profile", index)).px(px(6.)).py(px(3.)).text_size(px(10.)).cursor_pointer().child("保存")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let Some(path) = workspace::layout_profile_path(&save_name) else { return };
                        let preset = layout::Preset {
                            inspector_profile: view.inspector_profile().id.clone(),
                            dock: Some(view.dock.clone()),
                            preview_width: Some(view.panel_bounds[Preview as usize].w.max(1.)),
                            preview_height: view.preview_size().1,
                            preview_visible: view.preview_visible,
                            inspector_visible: view.inspector_visible,
                            inspector_dock: view.dock.inspector_side().unwrap_or_default(),
                            tool_titles_visible: view.tool_titles_visible,
                            status_bar_hidden: view.status_bar_hidden,
                            always_show_scene_tabs: view.always_show_scene_tabs,
                            compact_dialogue: view.compact_dialogue,
                            layer_height: view.layer_height,
                        };
                        view.status = if workspace::layout_profiles_path()
                            .and_then(|directory| std::fs::create_dir_all(directory).ok())
                            .is_some() && preset.save(&path).is_ok()
                        { "レイアウトを保存しました" } else { "レイアウトを保存できませんでした" };
                        cx.notify();
                    }))
            ).child(
                div().id(("load-profile", index)).px(px(6.)).py(px(3.)).text_size(px(10.)).cursor_pointer().child("切替")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let Some(path) = workspace::layout_profile_path(&load_name) else { return };
                        match layout::Preset::load(&path) {
                            Ok(preset) => {
                                view.begin_preset(&preset.inspector_profile);
                                view.dock = preset.dock.unwrap_or_else(|| Dock::legacy(
                                    preset.preview_width, preset.preview_height, preset.inspector_dock));
                                view.detached.fill(None);
                                view.preview_visible = preset.preview_visible;
                                view.inspector_visible = preset.inspector_visible;
                                view.tool_titles_visible = preset.tool_titles_visible;
                                view.status_bar_hidden = preset.status_bar_hidden;
                                view.always_show_scene_tabs = preset.always_show_scene_tabs;
                                view.compact_dialogue = preset.compact_dialogue;
                                set_layer_height(view, preset.layer_height);
                                view.status = "レイアウトを読み込みました";
                                save_workspace(view);
                            }
                            Err(_) => view.status = "保存済みレイアウトがありません",
                        }
                        cx.notify();
                    }))
            )
        }))
}

pub(super) fn focus_dialogue(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !view.packages.enabled("dialogue") { return; }
    if !Dialogue.visible(view) { Dialogue.set_visible(view, true, cx); }
    let focus = view.dialogue_input.read(cx).focus_handle(cx);
    if let Some(handle) = view.detached[Dialogue as usize].filter(|w| *w != window.window_handle()) {
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| {
                window.activate_window();
                window.focus(&focus);
            });
        });
    } else {
        window.focus(&focus);
    }
}

struct Moving(EditorPane, Palette);

impl Render for Moving {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().bg(self.1.raised).border_1().border_color(self.1.border).text_color(self.1.foreground)
            .p(px(5.)).text_size(px(12.)).child(self.0.title())
    }
}

// Pick the nearest edge in normalized coordinates, even for long, thin strips.
fn edge(rect: Rect, mouse: gpui::Point<gpui::Pixels>) -> (bool, bool) {
    let x = (f32::from(mouse.x) - 1. - rect.x) / rect.w - 0.5;
    let y = (f32::from(mouse.y) - WINDOW_CHROME - 1. - rect.y) / rect.h - 0.5;
    if y.abs() > x.abs() { (true, y < 0.) } else { (false, x < 0.) }
}

impl Geometry {
    pub fn panel(&self, pane: EditorPane, view: &Gallery, detached: bool, cx: &Context<Gallery>) -> Option<gpui::Stateful<gpui::Div>> {
        if !pane.visible(view) { return None; }
        let rect = self.panels[pane as usize];
        if rect.w <= 0. || rect.h <= 0. { return None; }
        let palette = view.theme.palette();
        Some(rect.element().id(("dock-pane", pane as usize)).flex().flex_col().overflow_hidden().bg(palette.surface)
            .when(!detached, |panel| panel
                .when(view.tool_titles_visible, |panel| panel.child(pane.header(palette, cx)))
                .drag_over::<EditorPane>(move |s, source, window, _| {
                    if *source == pane { return s; }
                    let s = s.border_color(palette.pressed);
                    match edge(rect, window.mouse_position()) {
                        (true, true) => s.border_t(px(4.)), (true, false) => s.border_b(px(4.)),
                        (false, true) => s.border_l(px(4.)), (false, false) => s.border_r(px(4.)),
                    }
                })
                .on_drop(cx.listener(move |view, source: &EditorPane, window, cx| {
                    if *source == pane { return; }
                    let (vertical, before) = edge(rect, window.mouse_position());
                    view.dock.insert(*source, Some(pane), vertical, before);
                    view.dialogue_menu_open = false;
                    save_workspace(view);
                    cx.notify();
                }))))
    }

    pub fn root(&self, palette: Palette, cx: &Context<Gallery>) -> gpui::Stateful<gpui::Div> {
        div().id("editor-panels").relative().w_full().min_h_0().flex_1().bg(palette.window)
            .when(self.panels.iter().all(|r| r.w == 0.), |root| root.flex().items_center().justify_center()
                .text_color(palette.muted).text_size(px(13.)).child("「ツール」からパネルを表示できます"))
            .children(self.dividers.iter().copied().map(|bar| {
                bar.bounds.element().id(("dock-divider", bar.id))
                    .bg(palette.window).flex().items_center().justify_center()
                    .child(div().bg(palette.theme().color_resource("ToolBarSeparatorFill").unwrap_or(palette.border))
                        .map(|line| if bar.vertical { line.w_full().h(px(1.)) } else { line.h_full().w(px(1.)) }))
                    .hover(|s| s.bg(palette.hover))
                    .active(|s| s.bg(palette.pressed))
                    .map(|d| if bar.vertical { d.cursor_row_resize() } else { d.cursor_col_resize() })
                    .on_drag(bar.id, |_, _, _, cx| cx.new(|_| DragPreview))
                    .on_drag_move(cx.listener(move |view, event: &gpui::DragMoveEvent<usize>, _, cx| {
                        if *event.drag(cx) != bar.id { return; }
                        let delta = event.event.position - event.bounds.center();
                        let change = f32::from(if bar.vertical { delta.y } else { delta.x });
                        let ratio = ((bar.first + change) / bar.available).clamp(0.001, 0.999);
                        view.dock.tree.resize(1, bar.id, ratio);
                        view.workspace_resized = true;
                        cx.notify();
                    }))
            }))
    }
}

struct Detached { pane: EditorPane, owner: gpui::WeakEntity<Gallery> }

impl Render for Detached {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane;
        let index = pane as usize;
        let Some(owner) = self.owner.upgrade().filter(|v| v.read(cx).detached[index] == Some(window.window_handle())) else {
            window.remove_window();
            return div().into_any_element();
        };
        owner.update(cx, |view, cx| {
            let palette = view.theme.palette();
            let mut geometry = Geometry::default();
            let size = window.viewport_size();
            geometry.panels[index] = Rect { w: f32::from(size.width) - 2., h: f32::from(size.height) - 27., ..Default::default() };
            view.panel_bounds[index] = geometry.panels[index];
            let restore = cx.listener(move |v, _, _, cx| pane.restore(v, cx));
            view.surface(palette, cx)
                .child(div().flex().items_center().h(px(25.)).flex_none().pl(px(7.)).text_size(px(12.))
                    .child(div().flex_1().min_w_0().truncate().child(pane.title())
                        .on_mouse_down(MouseButton::Left, |event, window, _| {
                            if event.click_count >= 2 { window.zoom_window(); } else { window.start_window_move(); }
                        }))
                    .child(titlebar_button(Icon::DockPane, "元の位置に戻す", "redock", 30., palette, restore))
                    .child(titlebar_button(Icon::Maximize, "最大化 / 元に戻す", "maximize-pane", 30., palette, |_, w, _| w.zoom_window()))
                    .child(titlebar_button(Icon::ClosePane, "閉じて非表示", "close-pane", 32., palette,
                        cx.listener(move |v, _, _, cx| pane.set_visible(v, false, cx)))))
                .child(view.editor(window, &geometry, true, palette, cx))
                .when(popup::has_modal(view), |root| root.child(popup::shield(cx)))
                .child(popup::resize_edges()).into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_dock_places_panes_and_collapses_hidden_branches() {
        let layout: Layout = toml::from_str(PROFILE_DOCK).unwrap();
        layout.validate().unwrap();
        let dock = layout.build();
        let bounds = Rect { w: 1205., h: 805., ..Default::default() };
        let shown = [layout.preview_visible, !dock.timeline_hidden, layout.inspector_visible,
            !dock.dialogue_hidden, dock.media_visible, false, false, false];
        let panels = dock.arrange(bounds, shown).panels;
        assert_eq!(panels[Inspector as usize].w, 300.);
        assert_eq!(panels[Preview as usize].h, 480.);
        assert_eq!(panels[Timeline as usize].y, 485.);
        assert_eq!(panels[Media as usize].x, 305.);
        assert_eq!(panels[Dialogue as usize], Rect::default());
    }

    // For a profile, put these flags under [dock] and use [dock.tree.split].
    const PROFILE_DOCK: &str = r#"
media_visible = true
dialogue_visible = false
[tree.split]
vertical = false
size = { ratio = 0.25 }
children = [
    { panel = "inspector" },
    { split = { vertical = true, size = { ratio = 0.6 }, children = [
        { split = { vertical = false, size = { ratio = 0.3 }, children = [{ panel = "media" }, { panel = "preview" }] } },
        { split = { vertical = true, size = { ratio = 0.8 }, children = [{ panel = "timeline" }, { panel = "dialogue" }] } },
    ] } },
]
"#;

    #[test]
    fn profile_dock_rejects_invalid_trees_ratios_and_plugin_only_visibility() {
        for invalid in [
            PROFILE_DOCK.replace("dialogue\"", "timeline\""),
            "tree = { panel = 'preview' }".into(),
            PROFILE_DOCK.replace("0.25", "nan"),
            PROFILE_DOCK.replace("0.25", "0.049"),
            PROFILE_DOCK.replace("0.6", "0.951"),
            PROFILE_DOCK.replace("ratio = 0.3", "first = 300.0"),
            format!("preview_visible = false\ninspector_visible = false\ntimeline_visible = false\n{PROFILE_DOCK}"),
        ] {
            assert!(toml::from_str::<Layout>(&invalid).unwrap().validate().is_err(), "{invalid}");
        }
    }

    #[test]
    fn moving_panels_and_collapsing_hidden_splits_preserves_the_saved_layout() {
        let mut dock = Dock::legacy(Some(720.), 310., workspace::InspectorDock::Left);
        let bounds = Rect { w: 1280., h: 840., ..Default::default() };
        let mut shown = [true, true, true, true, false, false, false, false];
        let g = dock.arrange(bounds, shown);
        assert_eq!(g.panels[Timeline as usize].x, 560.);
        assert_eq!(g.panels[Preview as usize].preview_size(HEADER), (720., 310.));
        dock.insert(Inspector, Some(Timeline), true, false);
        dock.insert(Dialogue, Some(Preview), false, true);
        let g = dock.arrange(bounds, shown);
        assert!(g.panels[Inspector as usize].y > g.panels[Timeline as usize].y);
        assert!(g.panels[Preview as usize].x > g.panels[Dialogue as usize].x);
        shown[Dialogue as usize] = false;
        assert_eq!(dock.arrange(bounds, shown).panels[Preview as usize].w, bounds.w);
        shown[Dialogue as usize] = true;
        assert_eq!(dock.arrange(bounds, shown).panels, g.panels);
        assert!(dock.valid());
        let divider = g.dividers.iter().find(|d| !d.vertical).unwrap();
        dock.tree.resize(1, divider.id, 0.25);
        assert_eq!(dock.arrange(bounds, shown).panels[Dialogue as usize].w, 319.);
        assert_eq!(dock.arrange(bounds, [false; PANES.len()]).panels, [Rect::default(); PANES.len()]);
    }

    #[test]
    fn studio_panes_collapse_and_preserve_custom_positions() {
        let mut dock = Dock::legacy(None, 310., workspace::InspectorDock::Right);
        let bounds = Rect { w: 1440., h: 900., ..Default::default() };
        let mut shown = [true, true, true, true, false, false, false, false];
        let original = dock.arrange(bounds, shown).panels;
        dock.add_workspace_panes();
        assert_eq!(dock.arrange(bounds, shown).panels, original);
        shown[Studio as usize] = true;
        shown[Nodes as usize] = true;
        let legacy = dock.arrange(bounds, shown).panels;
        dock.tree.remove(NodeSettings);
        assert!(dock.valid());
        dock.add_workspace_panes();
        assert_eq!(dock.arrange(bounds, shown).panels, legacy);
        assert_eq!(dock.inspector_side(), Some(workspace::InspectorDock::Right));
        shown[NodeSettings as usize] = true;
        let both = dock.arrange(bounds, shown).panels;
        assert!(both[Studio as usize].h < legacy[Studio as usize].h);
        assert!(both[NodeSettings as usize].h > 0.);
        shown[Studio as usize] = false;
        assert_eq!(dock.arrange(bounds, shown).panels[NodeSettings as usize], legacy[Studio as usize]);
        dock.insert(NodeSettings, Some(Studio), false, true);
        let split = dock.arrange(bounds, shown).panels;
        assert!(split[Preview as usize].w < original[Preview as usize].w);
        assert!(split[Inspector as usize].h < original[Inspector as usize].h);
        dock.insert(Nodes, Some(Timeline), true, false);
        let mut saved: Dock = serde_json::from_value(serde_json::to_value(&dock).unwrap()).unwrap();
        saved.add_workspace_panes();
        assert!(saved.valid());
        assert_eq!(saved, dock);
        assert_eq!(saved.arrange(bounds, shown).panels[Preview as usize].w, original[Preview as usize].w);
    }

    #[test]
    fn invalid_tree_cannot_duplicate_a_panel_or_lose_another() {
        let mut dock = Dock::legacy(None, 358., workspace::InspectorDock::Right);
        *dock.tree.find(Timeline).unwrap() = Node::Panel(Dialogue);
        assert!(!dock.valid());
    }
}
