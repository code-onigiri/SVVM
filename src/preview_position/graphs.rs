use super::*;
use properties::CATALOG;
mod board;
mod library;
pub(super) use board::canvas;
pub(crate) use library::validate_plugin;
use serde_json::{Value, json};
type Result<T, E = &'static str> = std::result::Result<T, E>;
#[derive(Default)]
pub(super) struct State {
    selected: Option<u64>,
    others: std::collections::HashSet<u64>,
    clipboard: Option<(bool, Value)>,
    from: Option<(u64, String)>,
    search: String,
    adding: bool,
    sample_index: i32,
    board: board::Board,
    scrub: Option<Scrub>,
    library: library::Library,
    cache: std::cell::RefCell<Option<(bool, Value, Rc<Value>)>>,
    pan: [f32; 2],
    zoom: Option<f32>,
}
struct Scrub {
    id: u64,
    key: String,
    kind: &'static str,
    origin: Pixels,
    base: f64,
    value: f64,
}
fn scrub_capture(cx: &Context<Gallery>) -> impl IntoElement + use<> {
    let owner = cx.weak_entity();
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let editor = owner.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = editor.update(cx, |v, cx| {
                    let state = &mut v.mesh_ui.graphs;
                    let Some(s) = &mut state.scrub else { return };
                    if e.pressed_button != Some(MouseButton::Left) {
                        state.scrub = None;
                    } else {
                        let dx = f64::from(f32::from(e.position.x - s.origin));
                        s.value = if s.kind == "IntParams" {
                            (s.base + (dx / 5.).round()).clamp(i32::MIN as f64, i32::MAX as f64)
                        } else {
                            (s.base + dx * if e.modifiers.shift { 0.001 } else { 0.01 }) as f32
                                as f64
                        };
                    }
                    cx.stop_propagation();
                    cx.notify();
                });
            });
            let editor = owner.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                    return;
                }
                let _ = editor.update(cx, |v, cx| {
                    let Some(s) = v.mesh_ui.graphs.scrub.take() else {
                        return;
                    };
                    if s.value != s.base && s.value.is_finite() {
                        edit(v, cx, |g| {
                            let n = selected(g, s.id)?;
                            if !n[s.kind].is_null() && !n[s.kind].is_object() {
                                return Err("パラメータ形式が不正です");
                            }
                            n[s.kind][s.key] = if s.kind == "IntParams" {
                                json!(s.value as i32)
                            } else {
                                json!(s.value as f32)
                            };
                            Ok(())
                        });
                    }
                    cx.stop_propagation();
                    cx.notify();
                });
            });
        },
    )
    .absolute()
    .inset_0()
}
impl State {
    pub(super) fn clear_selection(&mut self) {
        *self = Self {
            clipboard: self.clipboard.take(),
            library: std::mem::take(&mut self.library),
            ..Default::default()
        };
    }
}
fn copy_group(g: &Value, state: &State) -> Value {
    let contains = |id: &Value| {
        id.as_u64()
            .is_some_and(|id| state.selected == Some(id) || state.others.contains(&id))
    };
    let nodes: Vec<_> = g["Nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| contains(&n["Id"]))
        .collect();
    let links: Vec<_> = g["Links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| contains(&l["FromNodeId"]) && contains(&l["ToNodeId"]))
        .collect();
    json!({"Nodes":nodes,"Links":links})
}
fn paste(g: &mut Value, group: &Value) -> Result<Vec<u64>> {
    let nodes = g["Nodes"].as_array_mut().unwrap();
    let source = group["Nodes"].as_array().ok_or("ノードがありません")?;
    if nodes.len() + source.len() > 4096 {
        return Err("ノード数の上限です");
    }
    let mut next = nodes
        .iter()
        .filter_map(|n| n["Id"].as_u64())
        .max()
        .unwrap_or(0);
    let mut remap = std::collections::HashMap::new();
    let mut ids = vec![];
    for (i, n) in source.iter().enumerate() {
        next = next
            .checked_add(1)
            .filter(|id| *id <= i32::MAX as u64)
            .ok_or("ID上限です")?;
        remap.insert(n["Id"].as_u64().ok_or("ノードIDが不正です")?, next);
        let [x, y] = pos(n, i);
        let mut node = n.clone();
        node["Id"] = json!(next);
        node["X"] = json!(x + 36.);
        node["Y"] = json!(y + 60.);
        nodes.push(node);
        ids.push(next);
    }
    for link in group["Links"].as_array().into_iter().flatten() {
        let mut l = link.clone();
        for k in ["FromNodeId", "ToNodeId"] {
            l[k] = json!(
                l[k].as_u64()
                    .and_then(|id| remap.get(&id))
                    .ok_or("接続先がありません")?
            );
        }
        g["Links"].as_array_mut().unwrap().push(l);
    }
    Ok(ids)
}
fn schema(geo: bool) -> &'static Value {
    &CATALOG[if geo { "GeoNodeType" } else { "ShaderNodeType" }]
}
fn geometry(v: &Gallery) -> bool {
    v.mesh_ui.node_tab != Some(NodeTab::Shading)
}
fn current(v: &Gallery, c: &Clip) -> Result<Rc<Value>> {
    let geo = geometry(v);
    let raw = if geo {
        node_design::source(c)
    } else {
        &model_data(c).ok_or("モデルを選択してください")?["NodeGraph"]
    };
    let mut cache = v.mesh_ui.graphs.cache.borrow_mut();
    if let Some((kind, last, g)) = &*cache
        && *kind == geo
        && last == raw
    {
        return Ok(g.clone());
    }
    let g = Rc::new(if geo {
        node_design::read_graph(c)?
    } else {
        graph(model_data(c).unwrap(), false)?
    });
    *cache = Some((geo, raw.clone(), g.clone()));
    Ok(g)
}
pub(super) fn graph(shape: &Value, geo: bool) -> Result<Value> {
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
pub(super) fn store(shape: &mut Value, geo: bool, g: Value) -> Result<()> {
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
    let geo = geometry(v);
    edit_model(v, id, cx, |c| {
        let mut g = if geo {
            node_design::read_graph(c)?
        } else {
            graph(model_data_mut(c)?, false)?
        };
        change(&mut g)?;
        if geo {
            if g["Nodes"].as_array().unwrap().len() > 512
                || g["Links"].as_array().unwrap().len() > 4096
            {
                return Err("グラフの上限を超えています");
            }
            node_design::store(c, g)
        } else {
            store(model_data_mut(c)?, false, g)
        }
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
fn link(g: &mut Value, geo: bool, a: u64, out: &str, b: u64, input: &str) -> Result<()> {
    let socket = |id, side: usize, key: &str| {
        let n = g["Nodes"].as_array()?.iter().find(|n| n["Id"] == id)?;
        let kind = n["Type"].as_u64()?.to_string();
        let ports = &schema(geo)[kind][side];
        ports
            .as_array()?
            .iter()
            .find(|s| s[1] == key)
            .map(|s| s[0] == "G")
    };
    let x = socket(a, 2, out).ok_or("出力ソケットがありません")?;
    let y = socket(b, 1, input).ok_or("入力ソケットがありません")?;
    if x != y {
        return Err("形状と数値は直接接続できません");
    }
    let links = g["Links"].as_array_mut().unwrap();
    let mut adjacency = std::collections::HashMap::<u64, Vec<u64>>::new();
    for l in links.iter() {
        if let (Some(x), Some(y)) = (l["FromNodeId"].as_u64(), l["ToNodeId"].as_u64()) {
            adjacency.entry(x).or_default().push(y)
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut pending = vec![b];
    while let Some(x) = pending.pop() {
        if x == a {
            return Err("循環する接続はできません");
        }
        if seen.insert(x)
            && let Some(next) = adjacency.get(&x)
        {
            pending.extend(next)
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
        let [x, y] = pos(&node, nodes.len());
        node["Id"] = json!(next);
        node["X"] = json!(x);
        node["Y"] = json!(y);
        nodes.push(node);
        id = Some(next);
        Ok(())
    });
    v.mesh_ui.graphs.others.clear();
    v.mesh_ui.graphs.selected = id;
}
fn math_label(op: &str) -> &'static str {
    match op {
        "Subtract" => "A − B",
        "Multiply" => "A × B",
        "Divide" => "A ÷ B",
        "Power" => "A ^ B",
        "Sine" => "sin(A)",
        "Cosine" => "cos(A)",
        "Abs" => "絶対値(A)",
        "Min" => "最小(A, B)",
        "Max" => "最大(A, B)",
        "Modulo" => "余り(A, B)",
        "Floor" => "切り下げ(A)",
        "Round" => "四捨五入(A)",
        "Sqrt" => "平方根(A)",
        "PingPong" => "往復(A, B)",
        "SmoothMin" => "滑らかな最小(A, B)",
        _ => "A ＋ B",
    }
}

fn operation(n: &Value) -> &str {
    if let Some(expr) = n["StringParams"]["Formula"].as_str() {
        return expr;
    }
    math_label(n["StringParams"]["Op"].as_str().unwrap_or("Add"))
}

// Expand two upstream operations at most, including for cyclic imported graphs.
fn expression(g: &Value, n: &Value, depth: u8) -> String {
    let input = |i: usize| {
        let s = &schema(true)[n["Type"].to_string()][1][i];
        let key = s[1].as_str().unwrap();
        let Some(link) = g["Links"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["ToNodeId"] == n["Id"] && l["ToSocket"] == key)
        else {
            return n["FloatParams"].get(key).unwrap_or(&s[3]).to_string();
        };
        let id = &link["FromNodeId"];
        if let Some(src) = g["Nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["Id"] == *id)
        {
            match src["Type"].as_u64() {
                Some(105) => return "番号".to_owned(),
                Some(102) => {
                    return match link["FromSocket"].as_str() {
                        Some("Frame") => "フレーム",
                        Some("Progress") => "進行度",
                        _ => "秒",
                    }
                    .to_owned();
                }
                Some(600) if depth < 2 => return format!("({})", expression(g, src, depth + 1)),
                _ => {}
            }
        }
        format!("#{id}.{}", link["FromSocket"].as_str().unwrap_or("?"))
    };
    if n["Type"] == 601 {
        return format!(
            "{}：{}～{} → {}～{}",
            input(0),
            input(1),
            input(2),
            input(3),
            input(4)
        );
    }
    if let Some(expr) = n["StringParams"]["Formula"].as_str() {
        return expr.to_owned();
    }
    let op = operation(n);
    let mut out = String::new();
    for ch in op.chars() {
        match ch {
            'A' => out.push_str(&input(0)),
            'B' => out.push_str(&input(1)),
            _ => out.push(ch),
        }
    }
    out
}
pub(super) fn panel(v: &Gallery, c: &Clip, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let mut panel = div().flex().flex_col().gap(px(4.));
    let geo = geometry(v);
    let state = &v.mesh_ui.graphs;
    let Ok(g) = current(v, c) else {
        return panel.child("グラフを解析できません");
    };
    let defs = schema(geo);
    if !g["Nodes"].as_array().unwrap().is_empty() || state.clipboard.is_some() {
        let mut bar = div().flex().flex_wrap().gap(px(3.));
        bar = bar
            .child(action("graph-all", "全選択", p, cx, |v, _, cx| {
                key(v, "a", true, cx);
            }))
            .child(action("graph-arrange", "整列", p, cx, move |v, _, cx| {
                edit(v, cx, |g| {
                    let (mut y, mut height) = (12., 0f32);
                    for (i, n) in g["Nodes"].as_array_mut().unwrap().iter_mut().enumerate() {
                        if !n.is_object() {
                            return Err("ノードが不正です");
                        }
                        if i > 0 && i % 4 == 0 {
                            y += height + 24.;
                            height = 0.
                        }
                        height = height.max(board::size(&schema(geo)[n["Type"].to_string()])[1]);
                        n["X"] = json!(12 + i % 4 * 222);
                        n["Y"] = json!(y);
                    }
                    Ok(())
                });
                fit(v, cx)
            }));
        if state.selected.is_some() {
            bar = bar.child(action("graph-clipboard", "コピー", p, cx, |v, _, cx| {
                key(v, "c", true, cx);
            }));
        }
        if state
            .clipboard
            .as_ref()
            .is_some_and(|(kind, _)| *kind == geo)
        {
            bar = bar.child(action("graph-paste", "貼り付け", p, cx, |v, _, cx| {
                key(v, "v", true, cx);
            }));
        }
        bar = bar
            .child(action("graph-fit", "全体表示", p, cx, |v, _, cx| {
                fit(v, cx)
            }))
            .child(action("graph-100", "100%", p, cx, |v, _, cx| {
                v.mesh_ui.graphs.zoom = Some(1.);
                v.mesh_ui.graphs.pan = [0.; 2];
                cx.notify()
            }));
        panel = panel.child(bar);
        if geo && is_native_model(c) {
            panel = panel.child(action(
                "geometry-bake",
                "現在の形状を別メッシュにベイク",
                p,
                cx,
                |v, _, cx| properties::bake(v, cx),
            ));
        }
    }
    panel = panel.child(library::panel(v, p, cx));
    if v.mesh_ui.node_tab == Some(NodeTab::Planar)
        && !is_native_model(c)
        && g["Nodes"].as_array().unwrap().is_empty()
    {
        if matches!(c.kind, ClipKind::Text) {
            panel = panel.child(action(
                "node-letters",
                "1文字ずつ出現（中央揃え・全角1行）",
                p,
                cx,
                |v, _, cx| {
                    edit(v, cx, |g| {
                        *g = node_design::letter_reveal();
                        Ok(())
                    });
                    v.mesh_ui.graphs.selected = Some(2);
                    fit(v, cx);
                },
            ));
        }
        panel=panel.child(action("node-effect","選択素材に移動・回転ノードを追加",p,cx,|v,_,cx|{
            edit(v,cx,|g|{
                *g=json!({"Nodes":[{"Id":1,"Type":0,"X":12,"Y":12},{"Id":2,"Type":704,"X":236,"Y":12,"FloatParams":{"X":0,"Y":0,"Angle":0,"Scale":1}},{"Id":3,"Type":1,"X":460,"Y":12}],"Links":[]});
                link(g,true,1,"Geometry",2,"Geometry")?;link(g,true,2,"Geometry",3,"Geometry")
            });v.mesh_ui.graphs.selected=Some(2);fit(v,cx);
        }));
    }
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
                            geo,
                            a,
                            if geo { "Geometry" } else { "BSDF" },
                            a + 1,
                            if geo { "Geometry" } else { "Surface" },
                        )
                    })
                },
            ))
            .child(action(
                "graph-add-toggle",
                if state.adding {
                    "閉じる"
                } else {
                    "＋ ノード追加"
                },
                p,
                cx,
                |v, _, cx| {
                    let state = &mut v.mesh_ui.graphs;
                    state.adding = !state.adding;
                    cx.notify();
                },
            )),
    );
    if state.adding {
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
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
        let mut list = div()
            .id("graph-add-list")
            .max_h(px(156.))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap(px(3.));
        for (k, d) in defs.as_object().unwrap() {
            let name = d[0].as_str().unwrap();
            if !state.search.is_empty() && !name.to_lowercase().contains(&state.search) {
                continue;
            }
            let code = k.parse::<usize>().unwrap();
            list = list.child(
                action(("node-add", code), name, p, cx, move |v, _, cx| {
                    add(v, cx, json!({"Type":code}));
                    v.mesh_ui.graphs.adding = false;
                })
                .flex_none(),
            );
        }
        panel = panel.child(list);
    }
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
                    let mut node = duplicate.clone();
                    let [x, y] = pos(&node, 0);
                    node["X"] = json!(x + 35.);
                    node["Y"] = json!(y + 50.);
                    add(v, cx, node);
                }))
                .child(action("graph-del", "削除", p, cx, |v, _, cx| {
                    key(v, "delete", false, cx);
                })),
        );
        if geo {
            if matches!(n["Type"].as_u64(), Some(600 | 601)) {
                let raw = if model_data(c).is_some() {
                    g.as_ref()
                } else {
                    node_design::source(c)
                };
                let result = crate::gpu_preview::sample_node(
                    raw,
                    id as i32,
                    &v.project,
                    c,
                    state.sample_index,
                );
                let local = v
                    .project
                    .current_frame
                    .checked_sub(c.start_frame)
                    .filter(|f| *f < c.duration_frames);
                let label = match (local, result) {
                    (Some(f), Some(value)) => format!("{f} F　結果 = {value}"),
                    (None, _) => "クリップ範囲外".into(),
                    _ => "結果を取得できません".into(),
                };
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .bg(p.hover)
                        .child("番号")
                        .child(field(
                            v,
                            "graph-index",
                            state.sample_index.to_string(),
                            p,
                            cx,
                            |v, text, cx| {
                                v.mesh_ui.graphs.sample_index = text
                                    .trim()
                                    .parse()
                                    .ok()
                                    .filter(|i| *i >= 0)
                                    .ok_or("0以上の整数を入力してください")?;
                                cx.notify();
                                Ok(())
                            },
                        ))
                        .child(label),
                );
                if n["Type"] == 600 {
                    let formula = n["StringParams"]["Formula"].as_str().unwrap_or_else(|| {
                        match n["StringParams"]["Op"].as_str().unwrap_or("Add") {
                            "Add" => "A + B",
                            "Subtract" => "A - B",
                            "Multiply" => "A * B",
                            "Divide" => "A / B",
                            "Sine" => "sin(A)",
                            "Cosine" => "cos(A)",
                            _ => "",
                        }
                    });
                    panel =
                        panel
                            .child(div().flex().items_center().gap(px(4.)).child("式").child(
                                field(
                                    v,
                                    "graph-formula",
                                    formula.to_owned(),
                                    p,
                                    cx,
                                    move |v, text, cx| {
                                        let expr = text.trim();
                                        if !expr.is_empty() {
                                            crate::numeric_motion::node_formula(
                                                expr,
                                                [0., 1.],
                                                0.,
                                                0,
                                                0.,
                                            )
                                            .map_err(|_| "式が不正です。例：frame - index * 4")?;
                                        }
                                        edit(v, cx, |g| {
                                            let params = &mut selected(g, id)?["StringParams"];
                                            if !params.is_null() && !params.is_object() {
                                                return Err("設定形式が不正です");
                                            }
                                            if expr.is_empty() {
                                                if let Some(obj) = params.as_object_mut() {
                                                    obj.remove("Formula");
                                                }
                                            } else {
                                                params["Formula"] = json!(expr);
                                            }
                                            Ok(())
                                        });
                                        Ok(())
                                    },
                                ),
                            ))
                            .child("A・B：入力　frame：フレーム　index：番号　t：秒");
                }
                if n["StringParams"]["Formula"].is_null() {
                    panel = panel.child(format!("計算：{}", expression(&g, n, 0)));
                }
            } else if n["Type"] == 105 {
                panel = panel.child("番号は 0 から始まります。文字分割では左から 0、1、2…");
            }
            panel = panel.child(options(n, id, p, cx));
        }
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
                                edit(v, cx, |g| link(g, geo, a, &out, id, &key))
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
                        panel = panel.child(row);
                        continue;
                    }
                    let kind = match s[0].as_str() {
                        Some("F") => "FloatParams",
                        Some("V") => "VectorParams",
                        Some("C") => "ColorParams",
                        Some("I") => "IntParams",
                        Some("B") => "BoolParams",
                        Some("T") => "StringParams",
                        _ => "",
                    };
                    if !kind.is_empty() {
                        let t = n[kind].get(&k).unwrap_or(&s[3]);
                        if let Some(base) = t.as_f64().filter(|v| (*v as f32).is_finite())
                            && matches!(kind, "IntParams" | "FloatParams")
                        {
                            let key = k.clone();
                            row = row.child(
                                div()
                                    .cursor_col_resize()
                                    .px(px(5.))
                                    .bg(p.surface)
                                    .hover(|d| d.bg(p.hover))
                                    .child("↔")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                                            v.mesh_ui.graphs.scrub = Some(Scrub {
                                                id,
                                                key: key.clone(),
                                                kind,
                                                origin: e.position.x,
                                                base,
                                                value: base,
                                            });
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    ),
                            );
                        }
                        row = row.child(field(
                            v,
                            ("socket", i),
                            if let Some(scrub) =
                                state.scrub.as_ref().filter(|d| d.id == id && d.key == k)
                            {
                                (scrub.value as f32).to_string()
                            } else if t.is_null() {
                                String::new()
                            } else if let Some(text) = t.as_str() {
                                text.to_owned()
                            } else {
                                t.to_string()
                            },
                            p,
                            cx,
                            move |v, t, cx| {
                                let val: Value = if kind == "StringParams" {
                                    json!(t)
                                } else {
                                    serde_json::from_str(t).map_err(
                                        |_| "数値、true/false または配列を入力してください",
                                    )?
                                };
                                let ok = match kind {
                                    "BoolParams" => val.is_boolean(),
                                    "StringParams" => node_design::valid_path(t),
                                    "IntParams" => {
                                        val.as_i64().is_some_and(|x| i32::try_from(x).is_ok())
                                    }
                                    "FloatParams" => {
                                        val.as_f64().is_some_and(|x| (x as f32).is_finite())
                                    }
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
    if state.scrub.is_some() {
        panel = panel.child(scrub_capture(cx));
    }
    panel
}
pub(super) fn fit_initial(v: &mut Gallery, cx: &mut Context<Gallery>) {
    if v.mesh_ui.graphs.zoom.is_none() {
        v.mesh_ui.graphs.zoom = Some(1.);
        fit(v, cx);
    }
}
pub(super) fn fit(v: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = crate::selected_clip_in_project(v) else {
        return;
    };
    let Ok(g) = current(v, clip) else { return };
    let nodes = g["Nodes"].as_array().unwrap();
    if nodes.is_empty() {
        return;
    }
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for (i, n) in nodes.iter().enumerate() {
        let xy = pos(n, i);
        let size = board::size(&schema(geometry(v))[n["Type"].to_string()]);
        for a in 0..2 {
            lo[a] = lo[a].min(xy[a]);
            hi[a] = hi[a].max(xy[a] + size[a]);
        }
    }
    let pane = v.panel_bounds[crate::EditorPane::Nodes as usize];
    let zoom = ((pane.w - 24.) / (hi[0] - lo[0]))
        .min((pane.h - crate::dock::HEADER - 36.) / (hi[1] - lo[1]))
        .clamp(0.05, 1.);
    v.mesh_ui.graphs.zoom = Some(zoom);
    v.mesh_ui.graphs.pan = lo.map(|x| 12. - x * zoom);
    cx.notify()
}

pub(super) fn key(v: &mut Gallery, k: &str, ctrl: bool, cx: &mut Context<Gallery>) -> bool {
    let Some((_, clip)) = crate::selected_clip_in_project(v) else {
        return false;
    };
    if clip.preview_locked {
        return false;
    }
    let Ok(g) = current(v, clip) else {
        return false;
    };
    let geo = geometry(v);
    let state = &mut v.mesh_ui.graphs;
    match (ctrl, k) {
        (true, "a") => {
            let mut ids = g["Nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|n| n["Id"].as_u64());
            state.selected = ids.next();
            state.others = ids.collect();
        }
        (true, "c") if state.selected.is_some() => {
            state.clipboard = Some((geo, copy_group(&g, state)));
        }
        (true, "v")
            if state
                .clipboard
                .as_ref()
                .is_some_and(|(kind, _)| *kind == geo) =>
        {
            let (_, group) = state.clipboard.take().unwrap();
            insert_group(v, &group, cx);
            v.mesh_ui.graphs.clipboard = Some((geo, group));
        }
        (false, "delete" | "backspace") => {
            let Some(id) = state.selected.take() else {
                return true;
            };
            let mut ids = std::mem::take(&mut state.others);
            ids.insert(id);
            state.from = None;
            let keep = |n: &Value| !n.as_u64().is_some_and(|x| ids.contains(&x));
            edit(v, cx, |g| {
                g["Nodes"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|n| keep(&n["Id"]));
                g["Links"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|l| keep(&l["FromNodeId"]) && keep(&l["ToNodeId"]));
                Ok(())
            });
        }
        (false, "escape") if state.scrub.is_some() => state.scrub = None,
        (false, "escape")
            if state.from.is_some() || state.selected.is_some() || state.board.active() =>
        {
            state.selected = None;
            state.others.clear();
            state.from = None;
            state.board = Default::default();
        }
        (false, "f") => fit(v, cx),
        _ => return false,
    }
    cx.notify();
    true
}
fn insert_group(v: &mut Gallery, group: &Value, cx: &mut Context<Gallery>) {
    let mut ids = vec![];
    edit(v, cx, |g| {
        ids = paste(g, group)?;
        Ok(())
    });
    let state = &mut v.mesh_ui.graphs;
    state.selected = ids.pop();
    state.others = ids.into_iter().collect();
    fit(v, cx)
}
fn options(n: &Value, id: u64, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let mut row = div().flex().flex_wrap().gap(px(3.));
    let (key, choices): (&str, &[&str]) = match n["Type"].as_u64() {
        Some(700) => ("Shape", &["Ellipse", "Polygon", "Star"]),
        Some(600) => (
            "Op",
            &[
                "Add",
                "Subtract",
                "Multiply",
                "Divide",
                "Power",
                "Sine",
                "Cosine",
                "Abs",
                "Min",
                "Max",
                "Modulo",
                "Floor",
                "Round",
                "Sqrt",
                "PingPong",
                "SmoothMin",
            ],
        ),
        Some(605) => ("Op", &["Greater", "Less", "Equal", "NotEqual"]),
        Some(609) => ("Op", &["And", "Or", "Not"]),
        Some(610) => ("DataType", &["Geometry", "Float", "Vector"]),
        Some(310) => ("DeformMode", &["Twist", "Bend", "Taper", "Stretch"]),
        Some(311) => ("BoolOp", &["Difference", "Union", "Intersect"]),
        Some(707) => {
            for (i, (name, points)) in [
                ("直線", [0., 0., 1., 1.]),
                ("加速", [0.42, 0., 1., 1.]),
                ("減速", [0., 0., 0.58, 1.]),
                ("緩急", [0.42, 0., 0.58, 1.]),
                ("反動", [0.34, 1.56, 0.64, 1.]),
            ]
            .into_iter()
            .enumerate()
            {
                row = row.child(action(("node-ease", i), name, p, cx, move |v, _, cx| {
                    edit(v, cx, |g| {
                        let n = selected(g, id)?;
                        if !n["FloatParams"].is_null() && !n["FloatParams"].is_object() {
                            return Err("数値設定が不正です");
                        }
                        for (k, x) in ["X1", "Y1", "X2", "Y2"].into_iter().zip(points) {
                            n["FloatParams"][k] = json!(x)
                        }
                        Ok(())
                    })
                }));
            }
            return row;
        }
        _ => return row,
    };
    for (i, &choice) in choices.iter().enumerate() {
        row = row.child(action_button(
            ("node-option", i),
            if n["Type"] == 600 {
                math_label(choice)
            } else {
                choice
            },
            choice,
            p,
            true,
            n["StringParams"]["Formula"].is_null()
                && n["StringParams"][key].as_str().unwrap_or(choices[0]) == choice,
            cx,
            move |v, _, cx| {
                edit(v, cx, |g| {
                    let n = selected(g, id)?;
                    if !n["StringParams"].is_null() && !n["StringParams"].is_object() {
                        return Err("設定形式が不正です");
                    }
                    if n["Type"] == 600
                        && let Some(params) = n["StringParams"].as_object_mut()
                    {
                        params.remove("Formula");
                    }
                    n["StringParams"][key] = json!(choice);
                    Ok(())
                })
            },
        ));
    }
    row
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reveal_explains_delay_in_frame_order() {
        let g = node_design::letter_reveal();
        assert_eq!(
            expression(&g, &g["Nodes"][4], 0),
            "(フレーム − (番号 × 4))：0～6 → 0～1"
        );
    }
    #[test]
    fn copy_only_internal_links_and_remap_ids() {
        let mut g = json!({"Nodes":[{"Id":1},{"Id":2},{"Id":9}],"Links":[{"FromNodeId":1,"ToNodeId":2,"Future":true},{"FromNodeId":2,"ToNodeId":9}]});
        let group = copy_group(
            &g,
            &State {
                selected: Some(2),
                others: [1].into(),
                ..Default::default()
            },
        );
        assert_eq!(paste(&mut g, &group).unwrap(), [10, 11]);
        assert_eq!(
            g["Links"][2],
            json!({"FromNodeId":10,"ToNodeId":11,"Future":true})
        );
        assert_eq!(g["Links"].as_array().unwrap().len(), 3);
    }
    #[test]
    fn graph_links_reject_cycles_preserve_other_modifiers() {
        let mut s = json!({"ModifierStackData":"IMOD1:{\"Items\":[{\"Type\":10}]}"});
        let mut g = graph(&s, true).unwrap();
        g["Nodes"] = json!([{"Id":1,"Type":704},{"Id":2,"Type":704}]);
        link(&mut g, true, 1, "Geometry", 2, "Geometry").unwrap();
        assert!(link(&mut g, true, 2, "Geometry", 1, "Geometry").is_err());
        assert!(link(&mut g, true, 1, "Geometry", 2, "Scale").is_err());
        assert!(link(&mut g, true, 3, "Geometry", 2, "Geometry").is_err());
        assert_eq!(g["Links"].as_array().unwrap().len(), 1);
        store(&mut s, true, g.clone()).unwrap();
        assert_eq!(graph(&s, true).unwrap(), g);
        assert_eq!(properties::stack(&s).unwrap()["Items"][0]["Type"], 10);
    }
}
