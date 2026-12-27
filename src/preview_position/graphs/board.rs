use super::*;

const WIDTH: f32 = 190.;
const ROW: f32 = 19.;
const HEAD: f32 = 26.;

#[derive(Default)]
pub(super) struct Board {
    menu: Option<Point<Pixels>>,
    bounds: std::cell::Cell<gpui::Bounds<Pixels>>,
    pan_start: Option<(Point<Pixels>, [f32; 2])>,
    drag: Option<(Point<Pixels>, Vec<(u64, [f32; 2])>, [f32; 2])>,
}

impl Board {
    pub(super) fn active(&self) -> bool {
        self.menu.is_some() || self.drag.is_some() || self.pan_start.is_some()
    }
}
pub(super) fn size(def: &Value) -> [f32; 2] {
    let inputs = def[1].as_array().map_or(0, Vec::len);
    let outputs = def[2].as_array().map_or(0, Vec::len);
    [WIDTH, HEAD + (inputs.max(outputs) as f32 * ROW) + 10.]
}

pub(in crate::preview_position) fn canvas(
    v: &Gallery,
    c: &Clip,
    p: Palette,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let root = div().absolute().inset_0().overflow_hidden().occlude();
    let geo = geometry(v);
    let Ok(g) = current(v, c) else { return root };
    let owner = cx.weak_entity();
    let state = &v.mesh_ui.graphs;
    let board = &state.board;
    let zoom = state.zoom.unwrap_or(1.).clamp(0.05, 2.5);
    let mut positions = std::collections::HashMap::new();
    let nodes = g["Nodes"].as_array().unwrap();
    let bounds = board.bounds.get();
    let mut cards = div().absolute().inset_0();
    for (i, n) in nodes.iter().enumerate() {
        let Some(id) = n["Id"].as_u64() else { continue };
        let mut base = pos(n, i);
        if let Some((_, _, delta)) = &board.drag
            && (state.selected == Some(id) || state.others.contains(&id))
        {
            base[0] += delta[0];
            base[1] += delta[1];
        }
        let screen = [base[0] * zoom + state.pan[0], base[1] * zoom + state.pan[1]];
        let def = &schema(geo)[n["Type"].to_string()];
        let [w, h] = size(def);
        positions.insert(id, (screen, def));
        if screen[0] + w * zoom < 0.
            || screen[1] + h * zoom < 0.
            || (bounds.size.width > px(0.)
                && (px(screen[0]) > bounds.size.width || px(screen[1]) > bounds.size.height))
        {
            continue;
        }
        let selected = state.selected == Some(id) || state.others.contains(&id);
        let mut card = div()
            .id(("graph-node", i))
            .absolute()
            .left(px(screen[0]))
            .top(px(screen[1]))
            .w(px(w * zoom))
            .h(px(h * zoom))
            .overflow_hidden()
            .flex()
            .flex_col()
            .rounded(px(7.))
            .bg(if selected { p.hover } else { p.surface })
            .border_1()
            .border_color(if state.selected == Some(id) {
                p.foreground
            } else {
                p.border
            })
            .text_size(px(11. * zoom))
            .line_height(px(ROW * zoom))
            .cursor_pointer()
            .child(
                div()
                    .h(px(HEAD * zoom))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(8. * zoom))
                    .bg(p.hover)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(format!(
                        "{}  #{id}",
                        if geo && n["Type"] == 600 {
                            operation(n)
                        } else {
                            def[0].as_str().unwrap_or("Node")
                        }
                    )),
            );
        let inputs = def[1].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let outputs = def[2].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let mut rows = div().flex().flex_col().px(px(4. * zoom));
        for row_index in 0..inputs.len().max(outputs.len()) {
            let mut row = div()
                .h(px(ROW * zoom))
                .flex()
                .items_center()
                .justify_between();
            if let Some(s) = inputs.get(row_index) {
                let socket = s[1].as_str().unwrap_or("").to_owned();
                row = row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4. * zoom))
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(div().size(px(7. * zoom)).rounded_full().bg(p.muted))
                        .child(s[2].as_str().unwrap_or("Input"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |v, _, _, cx| {
                                if let Some((from, output)) = v.mesh_ui.graphs.from.take() {
                                    edit(v, cx, |g| link(g, geo, from, &output, id, &socket));
                                } else {
                                    edit(v, cx, |g| {
                                        g["Links"].as_array_mut().unwrap().retain(|l| {
                                            l["ToNodeId"] != id || l["ToSocket"] != socket
                                        });
                                        Ok(())
                                    });
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
            } else {
                row = row.child(div());
            }
            if let Some(s) = outputs.get(row_index) {
                let socket = s[1].as_str().unwrap_or("").to_owned();
                row = row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4. * zoom))
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(s[2].as_str().unwrap_or("Output"))
                        .child(
                            div().size(px(7. * zoom)).flex_none().rounded_full().bg(
                                if state
                                    .from
                                    .as_ref()
                                    .is_some_and(|(a, k)| *a == id && k == &socket)
                                {
                                    p.foreground
                                } else {
                                    p.muted
                                },
                            ),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |v, _, _, cx| {
                                v.mesh_ui.graphs.from = Some((id, socket.clone()));
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
            }
            rows = rows.child(row);
        }
        let graph = g.clone();
        card = card.child(rows).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                let s = &mut v.mesh_ui.graphs;
                if e.modifiers.shift {
                    if s.selected == Some(id) {
                        s.selected = s.others.iter().next().copied();
                        if let Some(next) = s.selected {
                            s.others.remove(&next);
                        }
                    } else if !s.others.remove(&id) {
                        if let Some(old) = s.selected.replace(id) {
                            s.others.insert(old);
                        }
                    }
                } else {
                    if s.selected != Some(id) && !s.others.contains(&id) {
                        s.selected = Some(id);
                        s.others.clear();
                    }
                    let selected = graph["Nodes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| {
                            let node_id = n["Id"].as_u64()?;
                            (s.selected == Some(node_id) || s.others.contains(&node_id))
                                .then(|| (node_id, pos(n, i)))
                        })
                        .collect();
                    s.board.drag = Some((e.position, selected, [0., 0.]));
                }
                cx.stop_propagation();
                cx.notify();
            }),
        );
        cards = cards.child(card);
    }
    let edges: Vec<_> = g["Links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| {
            let endpoint = |key: &str, socket: &str, side: usize| {
                let (xy, def) = positions.get(&l[key].as_u64()?)?;
                let index = def[side]
                    .as_array()?
                    .iter()
                    .position(|s| s[1] == l[socket])?;
                Some([xy[0], xy[1] + (HEAD + ROW * (index as f32 + 0.5)) * zoom])
            };
            Some((
                endpoint("FromNodeId", "FromSocket", 2)?,
                endpoint("ToNodeId", "ToSocket", 1)?,
            ))
        })
        .collect();
    let mut result = div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .top_0()
        .occlude()
        .overflow_hidden()
        .bg(p.surface)
        .border_l_1()
        .border_color(p.border)
        .child(
            gpui::canvas(
                move |b, _, cx| {
                    if let Some(entity) = owner.upgrade() {
                        entity.read(cx).mesh_ui.graphs.board.bounds.set(b)
                    }
                },
                move |b, _, w, _| {
                    let mut path = gpui::PathBuilder::stroke(px(2.));
                    for (a, z) in &edges {
                        let start = b.origin + point(px(a[0] + (WIDTH - 8.) * zoom), px(a[1]));
                        let end = b.origin + point(px(z[0] + 8. * zoom), px(z[1]));
                        let bend = (end.x - start.x).abs().max(px(36.));
                        path.move_to(start);
                        for step in 1..=12 {
                            let t = step as f32 / 12.;
                            let u = 1. - t;
                            let x = u * u * u * f32::from(start.x)
                                + 3. * u * u * t * f32::from(start.x + bend)
                                + 3. * u * t * t * f32::from(end.x - bend)
                                + t * t * t * f32::from(end.x);
                            let y = u * u * u * f32::from(start.y)
                                + 3. * u * u * t * f32::from(start.y)
                                + 3. * u * t * t * f32::from(end.y)
                                + t * t * t * f32::from(end.y);
                            path.line_to(point(px(x), px(y)));
                        }
                    }
                    if let Ok(path) = path.build() {
                        w.paint_path(path, p.muted);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(cards)
        .child(
            div()
                .absolute()
                .bottom(px(2.))
                .right(px(6.))
                .text_size(px(10.))
                .text_color(p.muted)
                .bg(p.surface)
                .child(if let Some((id, key)) = &state.from {
                    format!("#{id} {key} → 入力を選択　Esc で解除")
                } else {
                    format!(
                        "{:.0}%　右クリックで追加　中ドラッグで移動　Ctrl＋ホイールで拡縮",
                        zoom * 100.
                    )
                }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|v, _, _, cx| {
                let s = &mut v.mesh_ui.graphs;
                s.board.menu = None;
                s.selected = None;
                s.others.clear();
                s.from = None;
                cx.stop_propagation();
                cx.notify()
            }),
        );
    if let Some(at) = board.menu {
        let x = (f32::from(at.x) - state.pan[0]) / zoom;
        let y = (f32::from(at.y) - state.pan[1]) / zoom;
        let height = bounds.size.height.min(px(300.));
        let mut menu = div()
            .id("node-add-menu")
            .absolute()
            .left(at.x.min(bounds.size.width - px(218.)).max(px(0.)))
            .top(at.y.min(bounds.size.height - height).max(px(0.)))
            .w(px(216.))
            .max_h(height)
            .overflow_y_scroll()
            .occlude()
            .text_size(px(12.))
            .flex()
            .flex_col()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded(px(5.))
            .p(px(4.));
        for (key, def) in schema(geo).as_object().into_iter().flatten() {
            let Ok(kind) = key.parse::<usize>() else {
                continue;
            };
            let label = def[0].as_str().unwrap_or("Node").to_owned();
            menu = menu.child(
                div()
                    .id(("node-option-menu", kind))
                    .px(px(9.))
                    .py(px(4.))
                    .flex_none()
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, _, _, cx| {
                            v.mesh_ui.graphs.board.menu = None;
                            add(v, cx, json!({"Type":kind,"X":x,"Y":y}));
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        result = result.child(menu);
    }
    root.child(
        result
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|v, e: &MouseDownEvent, _, cx| {
                    let board = &mut v.mesh_ui.graphs.board;
                    board.menu = Some(e.position - board.bounds.get().origin);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|v, e: &MouseDownEvent, _, cx| {
                    v.mesh_ui.graphs.board.pan_start = Some((e.position, v.mesh_ui.graphs.pan));
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
                let s = &mut v.mesh_ui.graphs;
                if e.pressed_button != Some(MouseButton::Middle) {
                    s.board.pan_start = None;
                }
                if e.pressed_button != Some(MouseButton::Left) {
                    s.board.drag = None;
                }
                if let Some((origin, pan)) = s.board.pan_start {
                    let d = e.position - origin;
                    s.pan = [pan[0] + f32::from(d.x), pan[1] + f32::from(d.y)];
                    cx.notify();
                } else if let Some((origin, _, delta)) = &mut s.board.drag {
                    let d = e.position - *origin;
                    *delta = [f32::from(d.x) / zoom, f32::from(d.y) / zoom];
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    if let Some((_, selected, delta)) = v.mesh_ui.graphs.board.drag.take() {
                        if delta != [0., 0.] {
                            edit(v, cx, |g| {
                                for (id, [x, y]) in selected {
                                    if let Ok(n) = super::selected(g, id) {
                                        n["X"] = json!(x + delta[0]);
                                        n["Y"] = json!(y + delta[1]);
                                    }
                                }
                                Ok(())
                            });
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|v, _, _, cx| {
                    v.mesh_ui.graphs.board.pan_start = None;
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(move |v, e: &gpui::ScrollWheelEvent, _, cx| {
                let s = &mut v.mesh_ui.graphs;
                // At a scroll limit the popup can bubble the wheel to the board.
                if s.board.menu.is_some() {
                    cx.stop_propagation();
                    return;
                }
                let d = e.delta.pixel_delta(px(24.));
                if e.modifiers.control {
                    let factor = (1. - f32::from(d.y) * 0.002).clamp(0.7, 1.3);
                    let old = s.zoom.unwrap_or(1.).clamp(0.05, 2.5);
                    let new = (old * factor).clamp(0.05, 2.5);
                    let at = e.position - s.board.bounds.get().origin;
                    s.pan = [
                        f32::from(at.x) - (f32::from(at.x) - s.pan[0]) * new / old,
                        f32::from(at.y) - (f32::from(at.y) - s.pan[1]) * new / old,
                    ];
                    s.zoom = Some(new);
                } else {
                    if e.modifiers.shift {
                        s.pan[0] += f32::from(d.y)
                    } else {
                        s.pan[0] += f32::from(d.x);
                        s.pan[1] += f32::from(d.y)
                    }
                }
                cx.stop_propagation();
                cx.notify();
            })),
    )
}
