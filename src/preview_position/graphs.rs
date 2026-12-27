use super::*;
use properties::CATALOG;
use serde_json::{Value, json};
type Result<T, E = &'static str> = std::result::Result<T, E>;
#[derive(Default)]
pub(super) struct State {
    selected: Option<u64>,
    from: Option<(u64, String)>,
    search: String,
    drag: Option<(u64, Point<Pixels>, [f32; 2])>,
    moved: bool,
    pan: [f32; 2],
}
fn schema(geo: bool) -> &'static Value {
    &CATALOG[if geo { "GeoNodeType" } else { "ShaderNodeType" }]
}
fn graph(shape: &Value, geo: bool) -> Result<Value> {
    let blank = json!({"Nodes":[],"Links":[],"BakeResolution":128});
    let g = if geo {
        let stack = properties::stack(shape)?;
        let Some(m) = stack["Items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["Type"] == 100)
        else {
            return Ok(blank);
        };
        properties::decode(&m["GeometryNodesJson"], "IGN1:", blank)?
    } else {
        properties::decode(&shape["NodeGraph"], "", blank)?
    };
    if !g["Nodes"].is_array() || !g["Links"].is_array() {
        return Err("グラフ形式が未対応です");
    };
    Ok(g)
}
fn store(shape: &mut Value, geo: bool, g: Value) -> Result<()> {
    if !geo {
        shape["NodeGraph"] = g;
        return Ok(());
    }
    let mut stack = properties::stack(shape)?;
    let items = stack["Items"].as_array_mut().unwrap();
    let index = items
        .iter()
        .position(|o| o["Type"] == 100)
        .unwrap_or_else(|| {
            let n = items.len();
            items.push(json!({"Type":100,"Enabled":true,"Id":n+1}));
            n
        });
    items[index]["GeometryNodesJson"] = json!(format!("IGN1:{g}"));
    shape["ModifierStackData"] = json!(format!("IMOD1:{stack}"));
    Ok(())
}
fn edit(v: &mut Gallery, cx: &mut Context<Gallery>, change: impl FnOnce(&mut Value) -> Result<()>) {
    let Some(id) = v.selected_clip else { return };
    let geo = v.mesh_ui.tab == Tab::Geometry;
    edit_model(v, id, cx, |c| {
        let s = model_data_mut(c)?;
        let mut g = graph(s, geo)?;
        change(&mut g)?;
        store(s, geo, g)
    });
}
fn selected(g: &mut Value, id: u64) -> Result<&mut Value> {
    g["Nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["Id"] == id)
        .ok_or("ノードを選択してください")
}
fn link(g: &mut Value, a: u64, out: &str, b: u64, input: &str) -> Result<()> {
    let links = g["Links"].as_array_mut().unwrap();
    let mut seen = std::collections::HashSet::from([b]);
    loop {
        if seen.contains(&a) {
            return Err("循環する接続はできません");
        }
        let n = seen.len();
        for l in links.iter() {
            if let (Some(x), Some(y)) = (l["FromNodeId"].as_u64(), l["ToNodeId"].as_u64())
                && seen.contains(&x)
            {
                seen.insert(y);
            }
        }
        if n == seen.len() {
            break;
        }
    }
    links.retain(|l| l["ToNodeId"] != b || l["ToSocket"] != input);
    links.push(json!({"FromNodeId":a,"FromSocket":out,"ToNodeId":b,"ToSocket":input}));
    Ok(())
}
fn pos(n: &Value, i: usize) -> [f32; 2] {
    [
        n["X"]
            .as_f64()
            .map_or(15. + (i % 4) as f32 * 195., |x| x as f32),
        n["Y"]
            .as_f64()
            .map_or(14. + (i / 4) as f32 * 105., |y| y as f32),
    ]
}
fn add(v: &mut Gallery, cx: &mut Context<Gallery>, mut node: Value) {
    let mut id = None;
    edit(v, cx, |g| {
        let nodes = g["Nodes"].as_array_mut().unwrap();
        let next = nodes
            .iter()
            .filter_map(|n| n["Id"].as_u64())
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("ID上限です")?;
        let [x, y] = pos(&Value::Null, nodes.len());
        node["Id"] = json!(next);
        node["X"] = json!(x);
        node["Y"] = json!(y);
        nodes.push(node);
        id = Some(next);
        Ok(())
    });
    v.mesh_ui.graphs.selected = id;
}
pub(super) fn panel(v: &Gallery, c: &Clip, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let mut panel = div().flex().flex_col().gap(px(4.));
    let geo = v.mesh_ui.tab == Tab::Geometry;
    let state = &v.mesh_ui.graphs;
    let Ok(g) = graph(model_data(c).unwrap(), geo) else {
        return panel.child("グラフを解析できません");
    };
    let defs = schema(geo);
    panel = panel.child(
        div()
            .flex()
            .gap(px(4.))
            .child(action(
                "graph-preset",
                "基本構成を追加",
                p,
                cx,
                move |v, _, cx| {
                    edit(v, cx, |g| {
                        let nodes = g["Nodes"].as_array_mut().unwrap();
                        let a = nodes
                            .iter()
                            .filter_map(|n| n["Id"].as_u64())
                            .max()
                            .unwrap_or(0)
                            .checked_add(1)
                            .filter(|i| *i < i32::MAX as u64)
                            .ok_or("ID上限です")?;
                        nodes.push(json!({"Id":a,"Type":if geo{0}else{1},"X":30,"Y":50}));
                        nodes.push(json!({"Id":a+1,"Type":if geo{1}else{0},"X":310,"Y":50}));
                        link(
                            g,
                            a,
                            if geo { "Geometry" } else { "BSDF" },
                            a + 1,
                            if geo { "Geometry" } else { "Surface" },
                        )
                    })
                },
            ))
            .child("検索")
            .child(field(
                v,
                "graph-search",
                state.search.clone(),
                p,
                cx,
                |v, text, _| {
                    v.mesh_ui.graphs.search = text.to_lowercase();
                    Ok(())
                },
            )),
    );
    if let Some(id) = state.selected
        && let Some(n) = g["Nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["Id"] == id)
    {
        let def = &defs[n["Type"].to_string()];
        let duplicate = n.clone();
        panel = panel.child(
            div()
                .flex()
                .gap(px(4.))
                .child(format!("#{} {}", id, def[0].as_str().unwrap_or("?")))
                .child(action("graph-copy", "複製", p, cx, move |v, _, cx| {
                    add(v, cx, duplicate.clone())
                }))
                .child(action("graph-del", "削除", p, cx, move |v, _, cx| {
                    edit(v, cx, |g| {
                        g["Nodes"].as_array_mut().unwrap().retain(|n| n["Id"] != id);
                        g["Links"]
                            .as_array_mut()
                            .unwrap()
                            .retain(|l| l["FromNodeId"] != id && l["ToNodeId"] != id);
                        Ok(())
                    });
                    v.mesh_ui.graphs.selected = None;
                    v.mesh_ui.graphs.from = None;
                })),
        );
        for side in [2usize, 1] {
            for (i, s) in def[side].as_array().into_iter().flatten().enumerate() {
                let k = s[1].as_str().unwrap().to_owned();
                let mut row = div().flex().items_center().gap(px(3.));
                let name = s[2].as_str().unwrap();
                let key = k.clone();
                if side == 2 {
                    row = row.child(action(
                        ("wire-out", i),
                        format!("出力 › {name}"),
                        p,
                        cx,
                        move |v, _, cx| {
                            v.mesh_ui.graphs.from = Some((id, key.clone()));
                            cx.notify()
                        },
                    ));
                } else {
                    row = row.child(action(
                        ("wire-in", i),
                        format!("› {name}"),
                        p,
                        cx,
                        move |v, _, cx| {
                            if let Some((a, out)) = v.mesh_ui.graphs.from.take() {
                                edit(v, cx, |g| link(g, a, &out, id, &key))
                            } else {
                                edit(v, cx, |g| {
                                    g["Links"]
                                        .as_array_mut()
                                        .unwrap()
                                        .retain(|l| l["ToNodeId"] != id || l["ToSocket"] != key);
                                    Ok(())
                                })
                            }
                        },
                    ));
                    if let Some(l) = g["Links"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|l| l["ToNodeId"] == id && l["ToSocket"] == k)
                    {
                        row = row.child(format!(
                            "← #{} {}",
                            l["FromNodeId"],
                            l["FromSocket"].as_str().unwrap_or("")
                        ));
                    }
                    let kind = match s[0].as_str() {
                        Some("F") => "FloatParams",
                        Some("V") => "VectorParams",
                        Some("C") => "ColorParams",
                        Some("I") => "IntParams",
                        Some("B") => "BoolParams",
                        _ => "",
                    };
                    if !kind.is_empty() {
                        let t = &n[kind][&k];
                        row = row.child(field(
                            v,
                            ("socket", i),
                            if t.is_null() {
                                String::new()
                            } else {
                                t.to_string()
                            },
                            p,
                            cx,
                            move |v, t, cx| {
                                let val: Value = serde_json::from_str(t)
                                    .map_err(|_| "数値、true/false または配列を入力してください")?;
                                let ok = match kind {
                                    "BoolParams" => val.is_boolean(),
                                    "IntParams" => val.is_i64(),
                                    "FloatParams" => val.is_number(),
                                    _ => val.as_array().is_some_and(|a| {
                                        (3..=4).contains(&a.len()) && a.iter().all(Value::is_number)
                                    }),
                                };
                                if !ok {
                                    return Err("ソケットに合う値を入力してください");
                                };
                                edit(v, cx, |g| {
                                    let n = selected(g, id)?;
                                    if !n[kind].is_null() && !n[kind].is_object() {
                                        return Err("パラメータ形式が不正です");
                                    }
                                    n[kind][&k] = val;
                                    Ok(())
                                });
                                Ok(())
                            },
                        ));
                    }
                }
                panel = panel.child(row);
            }
        }
    }
    panel = panel.child("ノード追加");
    for (k, d) in defs.as_object().unwrap() {
        let name = d[0].as_str().unwrap();
        if !name.to_lowercase().contains(&state.search) {
            continue;
        }
        let code = k.parse::<usize>().unwrap();
        panel = panel.child(action(
            ("node-add", code),
            format!("＋ {name}"),
            p,
            cx,
            move |v, _, cx| add(v, cx, json!({"Type":code})),
        ));
    }
    panel
}
pub(super) fn canvas(v: &Gallery, c: &Clip, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let geo = v.mesh_ui.tab == Tab::Geometry;
    let root = div().absolute().inset_0().overflow_hidden().occlude();
    let Ok(g) = graph(model_data(c).unwrap(), geo) else {
        return root;
    };
    let state = &v.mesh_ui.graphs;
    let mut board = div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(gpui::relative(0.56))
        .overflow_hidden()
        .bg(p.surface)
        .border_t_1()
        .border_color(p.border)
        .occlude();
    let mut points = std::collections::HashMap::new();
    let mut boxes = div().absolute().inset_0();
    for (i, n) in g["Nodes"].as_array().unwrap().iter().enumerate() {
        let Some(id) = n["Id"].as_u64() else { continue };
        let [x, y] = state
            .drag
            .filter(|d| d.0 == id)
            .map_or_else(|| pos(n, i), |d| d.2);
        let (x, y) = (x + state.pan[0], y + state.pan[1]);
        points.insert(id, [x, y]);
        let def = &schema(geo)[n["Type"].to_string()];
        boxes = boxes.child(
            div()
                .id(("graph-box", i))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(170.))
                .flex()
                .flex_col()
                .p(px(5.))
                .rounded(px(4.))
                .bg(if state.selected == Some(id) {
                    p.hover
                } else {
                    p.surface
                })
                .border_1()
                .border_color(if state.selected == Some(id) {
                    p.foreground
                } else {
                    p.border
                })
                .text_size(px(11.))
                .cursor_pointer()
                .child(format!("#{id} {}", def[0].as_str().unwrap_or("?")))
                .child(div().text_color(p.muted).child(format!(
                    "入力 {}   ›   出力 {}",
                    def[1].as_array().map_or(0, Vec::len),
                    def[2].as_array().map_or(0, Vec::len)
                )))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                        let state = &mut v.mesh_ui.graphs;
                        state.selected = Some(id);
                        state.moved = false;
                        state.drag = Some((id, e.position, [x - state.pan[0], y - state.pan[1]]));
                        cx.stop_propagation();
                        cx.notify()
                    }),
                ),
        );
    }
    let edges: Vec<_> = g["Links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| {
            Some((
                *points.get(&l["FromNodeId"].as_u64()?)?,
                *points.get(&l["ToNodeId"].as_u64()?)?,
            ))
        })
        .collect();
    board = board
        .child(
            gpui::canvas(
                |_, _, _| (),
                move |b, _, w, _| {
                    let mut path = gpui::PathBuilder::stroke(px(2.));
                    for (a, z) in &edges {
                        path.move_to(b.origin + point(px(a[0] + 170.), px(a[1] + 20.)));
                        path.line_to(b.origin + point(px(z[0]), px(z[1] + 20.)));
                    }
                    if let Ok(path) = path.build() {
                        w.paint_path(path, p.muted)
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(boxes);
    if let Some((id, k)) = &state.from {
        board = board.child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .bg(p.hover)
                .child(format!("#{id} {k} → 接続先を選択")),
        )
    }
    root.child(
        board.on_scroll_wheel(cx.listener(|v, e: &gpui::ScrollWheelEvent, _, cx| {
            let d = e.delta.pixel_delta(px(24.));
            let s = &mut v.mesh_ui.graphs;
            s.pan[0] += if e.modifiers.shift {
                f32::from(d.y)
            } else {
                f32::from(d.x)
            };
            if !e.modifiers.shift {
                s.pan[1] += f32::from(d.y)
            }
            cx.stop_propagation();
            cx.notify()
        })),
    )
    .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
        if e.pressed_button != Some(MouseButton::Left) {
            v.mesh_ui.graphs.drag = None;
            return;
        }
        if let Some((_, last, pos)) = &mut v.mesh_ui.graphs.drag {
            let d = e.position - *last;
            *last = e.position;
            pos[0] += f32::from(d.x);
            pos[1] += f32::from(d.y);
            v.mesh_ui.graphs.moved |= d != Point::default();
            cx.notify()
        }
    }))
    .on_mouse_up(
        MouseButton::Left,
        cx.listener(|v, _, _, cx| {
            if let Some((id, _, [x, y])) = v.mesh_ui.graphs.drag.take()
                && v.mesh_ui.graphs.moved
            {
                edit(v, cx, |g| {
                    let n = selected(g, id)?;
                    n["X"] = json!(x);
                    n["Y"] = json!(y);
                    Ok(())
                });
                cx.notify()
            }
        }),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_links_reject_cycles_preserve_other_modifiers() {
        let mut s = json!({"ModifierStackData":"IMOD1:{\"Items\":[{\"Type\":10}]}"});
        let mut g = graph(&s, true).unwrap();
        link(&mut g, 1, "Mesh", 2, "Geometry").unwrap();
        assert!(link(&mut g, 2, "Geometry", 1, "Mesh").is_err());
        store(&mut s, true, g.clone()).unwrap();
        assert_eq!(graph(&s, true).unwrap(), g);
        assert_eq!(properties::stack(&s).unwrap()["Items"][0]["Type"], 10);
    }
}
