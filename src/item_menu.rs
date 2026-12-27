use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Main,
    Align,
    Move,
    Markers,
    Length,
    Display,
    Effects,
    Timeline,
    Insert,
    Shapes,
}

pub(super) struct Flyout {
    pub page: Page,
    pub header: FocusHandle,
    bounds: gpui::Bounds<gpui::Pixels>,
    pane: FocusHandle,
}

pub(super) const WIDTH: f32 = 286.;

fn flyout_left(left: f32, right: f32, screen: f32) -> f32 {
    if right + WIDTH <= screen || screen - right >= left {
        (right - 1.).min(screen - WIDTH).max(0.)
    } else {
        (left + 1. - WIDTH).max(0.)
    }
}

impl Flyout {
    pub fn in_row(&self, y: gpui::Pixels) -> bool {
        (self.bounds.top()..self.bounds.bottom()).contains(&y)
    }

    pub fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.pane.contains_focused(window, cx)
    }

    pub fn focus_first_row(&self, window: &Window) {
        if self.pane.is_focused(window) {
            // The tab order includes these rows only after the popup's first paint.
            let pane = self.pane.clone();
            let header = self.header.clone();
            window.on_next_frame(move |window, cx| {
                if pane.is_focused(window) {
                    window.focus_next();
                    if !pane.contains_focused(window, cx) { window.focus(&header); }
                }
            });
        }
    }

    pub fn popup(&self, pane: gpui::Div, width: f32, height: f32) -> impl IntoElement {
        let left = flyout_left(self.bounds.left().into(), self.bounds.right().into(), width);
        gpui::anchored().position(gpui::point(px(left), self.bounds.top() - px(3.))).snap_to_window()
            .child(pane.id(("item-pane", self.page as usize)).track_focus(&self.pane)
                .max_h(px((height - 52.).max(24.))).overflow_y_scroll())
    }
}

pub(super) fn branch(
    view: &Gallery, page: Page, label: &'static str, icon: Icon, theme: ThemeKind, cx: &Context<Gallery>,
) -> gpui::Stateful<gpui::Div> {
    let row = gpui::ScrollHandle::new();
    let header = &view.item_headers[page as usize - 1];
    let show = {
        let row = row.clone();
        let header = header.clone();
        move |view: &mut Gallery, enter: bool, window: &mut Window, cx: &mut Context<Gallery>| {
            if view.item_flyout.as_ref().is_none_or(|f| f.page != page) {
                view.item_flyout = Some(Flyout { page, header: header.clone(), bounds: row.bounds(), pane: cx.focus_handle() });
                window.focus(&header);
                cx.notify();
            }
            if enter && let Some(flyout) = &view.item_flyout {
                window.focus(&flyout.pane);
            }
        }
    };
    let hover = show.clone();
    let click = show.clone();
    controls::menu_command(label, label, false, Some("▸"), true, theme)
        .track_focus(header).track_scroll(&row).menu_icon(icon, theme, true)
        .when(view.item_flyout.as_ref().is_some_and(|f| f.page == page), |item| item.bg(theme.palette().hover))
        .on_mouse_move(cx.listener(move |view, _, window, cx| {
            cx.stop_propagation();
            hover(view, false, window, cx);
        }))
        .on_click(cx.listener(move |view, _, window, cx| click(view, true, window, cx)))
        .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "right" | "space" | "enter") {
                window.prevent_default();
                cx.stop_propagation();
                show(view, true, window, cx);
            }
        }))
}

#[test]
fn flyout_stays_beside_parent_and_inside_small_windows() {
    assert_eq!(flyout_left(100., 380., 900.), 379.);
    assert_eq!(flyout_left(505., 785., 800.), 220.);
    assert_eq!(flyout_left(100., 380., 500.), 214.);
    assert_eq!(flyout_left(0., 180., 180.), 0.);
}

#[derive(Clone, Copy)]
enum Action {
    Marker(item_markers::Action),
    Split(Option<u64>),
    Arrange(item_arrange::Action),
    Duplicate,
}

fn apply(
    view: &mut Gallery,
    action: Action,
    frame: u64,
    cx: &mut Context<Gallery>,
) -> Result<(), String> {
    let project = &view.project;
    let selected = match action {
        Action::Marker(_) | Action::Split(_) => clip_selection::explicit_selection(view),
        _ => clip_selection::selected(view),
    };
    match action {
        Action::Duplicate => {
            let index = project.tracks.iter().flat_map(|track| &track.clips).filter(|clip| selected.contains(&clip.id))
                .position(|clip| Some(clip.id) == view.selected_clip);
            let added = item_duplicate::edit(&mut view.project, &mut view.history, &selected, view.selected_clip)?;
            if added.is_empty() { return Ok(()); }
            let focus = index.map(|i| added[i]);
            clip_selection::select_added(view, added.into_iter().collect(), focus);
        }
        Action::Split(nearest) => {
            let Some((edit, ids)) = project.split_at_markers(&selected, nearest)? else { return Ok(()) };
            view.history.execute(&mut view.project, edit)?;
            if nearest.is_none() { view.extra_clips.extend(ids); }
        }
        Action::Marker(op) => {
            let Some(edit) = item_markers::edit(project, &selected, op, frame)? else { return Ok(()) };
            view.history.execute(&mut view.project, edit)?;
        }
        Action::Arrange(op) => {
            let Some(edit) = item_arrange::edit(project, &selected, op, frame)? else { return Ok(()) };
            view.history.execute(&mut view.project, edit)?;
        }
    }
    view.reveal_selected_layer();
    view.status = match action {
        Action::Marker(_) => "中間点を変更しました",
        Action::Split(_) => "中間点で分割しました",
        Action::Arrange(_) => "選択したアイテムを配置しました",
        Action::Duplicate => "アイテムを複製しました",
    };
    restart_playback_from_cursor(view, cx);
    schedule_autosave(view, cx);
    Ok(())
}

pub(super) fn entries(
    mut menu: gpui::Div,
    view: &Gallery,
    frame: u64,
    page: Page,
    theme: ThemeKind,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let command = |label, action, enabled| {
        editor_menu_command(
            label,
            None,
            false,
            enabled,
            theme,
            cx,
            move |view, _, cx| {
                if let Err(error) = apply(view, action, frame, cx) {
                    report_project_error(view, "アイテムを編集できませんでした", error);
                }
            },
        )
    };
    let grouped = clip_selection::selected(view);
    if matches!(page, Page::Align | Page::Move) {
        let rows = if page == Page::Align {
            item_arrange::ALIGN
        } else {
            item_arrange::MOVE
        };
        return menu.children(rows.iter().map(|&(op, label)| {
                command(
                    label,
                    Action::Arrange(op),
                    item_arrange::available(&view.project, &grouped, op, frame),
                )
            }));
    }
    if page == Page::Main {
        let enabled = item_duplicate::available(&view.project, &grouped);
        return menu.child(command("複製", Action::Duplicate, enabled).menu_icon(Icon::Copy, theme, enabled));
    }
    if page == Page::Markers {
    let ids = clip_selection::explicit_selection(view);
    use item_markers::Action::*;
    for (op, label) in [
        (Add, "中間点を追加"),
        (Symmetric, "対称位置に中間点を追加"),
        (Remove, "中間点を削除"),
        (Clear, "全ての中間点を解除"),
        (Distribute, "中間点を等間隔配置"),
    ] {
        menu = menu.child(command(
            label,
            Action::Marker(op),
            item_markers::available(&view.project, &ids, op, frame),
        ));
    }
    let has_marker = item_markers::available(&view.project, &ids, Clear, frame);
    return menu.child(controls::menu_separator(theme))
        .child(command(
            "中間点で分割",
            Action::Split(Some(frame)),
            has_marker,
        ))
        .child(command(
            "全ての中間点で分割",
            Action::Split(None),
            has_marker,
        ));
    }
    menu = menu.child(editor_menu_command(
            "アイテムの長さを変更",
            None,
            false,
            true,
            theme,
            cx,
            |view, window, cx| {
                view.inspector_visible = true;
                view.inspector_tab = "基本";
                view.collapsed_inspector_sections.remove("全般");
                playback_editor::open(view, playback_editor::Mode::Duration, window, cx);
            },
        )).child(controls::menu_separator(theme));
    for (right, label) in [
        (false, "選択中のアイテムの左のアイテムを選択"),
        (true, "選択中のアイテムの右のアイテムを選択"),
    ] {
        menu = menu.child(editor_menu_command(
            label,
            None,
            false,
            clip_selection::can_select_selected_side(view, right),
            theme,
            cx,
            move |view, _, _| {
                if clip_selection::select_selected_side(view, right) {
                    view.status = "隣接アイテムを追加選択しました";
                }
            },
        ));
    }
    menu
}
