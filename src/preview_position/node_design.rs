use super::*;
use crate::document::{YmmpOpaque, YmmpOpaqueEffect, YmmpOpaqueShape};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const EFFECT: &str =
    "Iyahon_D3D11Renderer_Core.D3DEffect.Effects.D3DModifierVideoEffect, Iyahon_D3D11Renderer_Core";
const PRESETS: [(&str, &str); 5] = [
    ("star", "星"),
    ("orbit", "軌道"),
    ("grid", "タイル"),
    ("spectrum", "音声リング"),
    ("path", "パス"),
];

pub(crate) fn catalog() -> &'static Value {
    &properties::CATALOG["GeoNodeType"]
}

pub(super) fn eligible(c: &Clip) -> bool {
    if model_data(c).is_some() {
        return is_native_model(c);
    }
    !matches!(c.kind, ClipKind::Audio) && c.layer_item.is_none() && c.transition.is_none()
}
fn modifier(e: &YmmpOpaqueEffect) -> Option<usize> {
    if e.field != "VideoEffects"
        || e.value["$type"]
            .as_str()
            .and_then(crate::ymmp::iyahon_type_name)
            != Some("D3DEffect.Effects.D3DModifierVideoEffect")
    {
        return None;
    }
    e.value["Modifiers"]
        .as_array()?
        .iter()
        .position(|m| m["Type"] == 100)
}
pub(super) fn source(c: &Clip) -> &Value {
    if let Some(s) = model_data(c) {
        return &s["ModifierStackData"];
    }
    c.ymmp_opaque
        .iter()
        .flat_map(|o| &o.effects)
        .find_map(|e| modifier(e).map(|i| &e.value["Modifiers"][i]["GeometryNodesJson"]))
        .unwrap_or(&Value::Null)
}
pub(super) fn read_graph(c: &Clip) -> Result<Value, &'static str> {
    if !eligible(c) {
        return Err("ノードを設定できないアイテムです");
    }
    if let Some(s) = model_data(c) {
        return graphs::graph(s, true);
    }
    let g = properties::decode(source(c), "IGN1:", json!({"Nodes":[],"Links":[]}))?;
    if !g["Nodes"].is_array() || !g["Links"].is_array() {
        return Err("グラフ形式が未対応です");
    }
    Ok(g)
}
pub(crate) fn get(c: &Clip) -> Result<Value, String> {
    read_graph(c).map_err(str::to_owned)
}

pub(super) fn store(c: &mut Clip, g: Value) -> Result<(), &'static str> {
    if !eligible(c) {
        return Err("ノードを設定できないアイテムです");
    }
    if model_data(c).is_some() {
        return graphs::store(model_data_mut(c)?, true, g);
    }
    let effects = &mut c.ymmp_opaque.get_or_insert_with(Default::default).effects;
    let text = format!("IGN1:{g}");
    if let Some((e, i)) = effects.iter_mut().find_map(|e| modifier(e).map(|i| (e, i))) {
        e.value["Modifiers"][i]["GeometryNodesJson"] = json!(text);
    } else {
        effects.push(YmmpOpaqueEffect{field:"VideoEffects".into(),normal_before:c.effects.len(),sources:Default::default(),value:json!({"$type":EFFECT,"IsEnabled":true,"Modifiers":[{"Type":100,"Enabled":true,"GeometryNodesJson":text}]})});
    }
    Ok(())
}

// Validate imported / MCP graphs before they become editable project state.
pub(super) fn validate_group(g: &Value, definitions: &Value) -> Result<(), &'static str> {
    let nodes = g["Nodes"].as_array().ok_or("Nodes が必要です")?;
    let links = g["Links"].as_array().ok_or("Links が必要です")?;
    if nodes.len() > 512 || links.len() > 4096 || g.to_string().len() + 5 > 4 << 20 {
        return Err("グラフが上限を超えています");
    }
    let mut defs = HashMap::new();
    for n in nodes {
        let id = n["Id"]
            .as_u64()
            .filter(|i| *i <= i32::MAX as u64)
            .ok_or("ノードIDが不正です")?;
        let kind = n["Type"].as_u64().ok_or("ノード種別が不正です")?;
        let def = definitions
            .get(kind.to_string())
            .ok_or("未対応のノードです")?;
        if defs.insert(id, def).is_some() {
            return Err("ノードIDが重複しています");
        }
        for k in ["X", "Y"] {
            if n.get(k)
                .is_some_and(|v| !v.as_f64().is_some_and(|v| v.abs() <= 1e7))
            {
                return Err("ノードの座標が不正です");
            }
        }
        for key in [
            "FloatParams",
            "IntParams",
            "StringParams",
            "BoolParams",
            "VectorParams",
        ] {
            let Some(params) = n.get(key) else { continue };
            for (k, val) in params.as_object().ok_or("パラメータの形式が不正です")? {
                let valid = match key {
                    "FloatParams" => val.as_f64().is_some_and(|x| (x as f32).is_finite()),
                    "IntParams" => val.as_i64().is_some_and(|x| i32::try_from(x).is_ok()),
                    "BoolParams" => val.is_boolean(),
                    "StringParams" if kind == 600 && k == "Formula" => {
                        val.as_str().is_some_and(|expr| {
                            crate::numeric_motion::node_formula(expr, [0., 1.], 0., 0, 0.).is_ok()
                        })
                    }
                    "StringParams" if kind == 705 && k == "Points" => {
                        val.as_str().is_some_and(valid_path)
                    }
                    "StringParams" => val.is_string(),
                    _ => val
                        .as_array()
                        .is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_number)),
                };
                if !valid {
                    return Err("ノードの入力値が不正です");
                }
            }
        }
    }
    let mut inputs = HashSet::new();
    let mut edges: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut indegree: HashMap<_, usize> = defs.keys().map(|&id| (id, 0)).collect();
    for l in links {
        let socket = |id: &str, key: &str, side: usize| {
            let id = l[id].as_u64()?;
            let port = defs.get(&id)?[side]
                .as_array()?
                .iter()
                .find(|p| p[1] == l[key])?;
            Some((id, port[0] == "G"))
        };
        let (a, geo) = socket("FromNodeId", "FromSocket", 2).ok_or("出力ソケットがありません")?;
        let (b, target) = socket("ToNodeId", "ToSocket", 1).ok_or("入力ソケットがありません")?;
        if geo != target {
            return Err("形状と数値は直接接続できません");
        }
        if !inputs.insert((b, l["ToSocket"].as_str())) {
            return Err("入力が重複しています");
        }
        edges.entry(a).or_default().push(b);
        *indegree.get_mut(&b).unwrap() += 1;
    }
    let mut roots: Vec<_> = indegree
        .iter()
        .filter_map(|(&id, &n)| (n == 0).then_some(id))
        .collect();
    while let Some(id) = roots.pop() {
        for b in edges.get(&id).into_iter().flatten() {
            let n = indegree.get_mut(b).unwrap();
            *n -= 1;
            if *n == 0 {
                roots.push(*b)
            }
        }
    }
    if indegree.values().any(|&n| n != 0) {
        return Err("循環する接続はできません");
    }
    Ok(())
}
pub(super) fn valid_path(s: &str) -> bool {
    serde_json::from_str::<Vec<[f32; 2]>>(s)
        .is_ok_and(|v| (2..=4000).contains(&v.len()) && v.iter().flatten().all(|n| n.is_finite()))
}
pub(crate) fn set(c: &mut Clip, g: Value) -> Result<(), String> {
    if c.preview_locked {
        return Err("ロックを解除してください".into());
    }
    validate_group(&g, catalog())?;
    store(c, g).map_err(str::to_owned)
}
pub(crate) fn create(id: u64, start: u64, duration: u64, graph: Value) -> Result<Clip, String> {
    if duration == 0 || start.checked_add(duration).is_none() {
        return Err("長さが不正です".into());
    }
    let mut c = crate::document::clip(id, "ノード図形", start, duration, ClipKind::Image);
    c.unlit = true;
    c.ymmp_opaque=Some(Box::new(YmmpOpaque{effects:vec![],shape:Some(Box::new(YmmpOpaqueShape{
        shape_type:None,shape_type2:"Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapePlugin, Iyahon_D3D11Renderer_Core".into(),sources:Default::default(),
        shape_parameter:json!({"$type":"Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapeParameter, Iyahon_D3D11Renderer_Core","ShapeKind":10,"GroundToOrigin":false,"BaseColor":"#FF61D8CE","ModelScale":80})
    }))}));
    set(&mut c, graph)?;
    Ok(c)
}
pub(super) fn letter_reveal() -> Value {
    json!({"Nodes":[
        {"Id":1,"Type":105,"X":0,"Y":0},
        {"Id":2,"Type":600,"X":220,"Y":0,"StringParams":{"Op":"Multiply"},"FloatParams":{"B":4}},
        {"Id":3,"Type":102,"X":220,"Y":120},
        {"Id":4,"Type":600,"X":440,"Y":90,"StringParams":{"Op":"Subtract"}},
        {"Id":5,"Type":601,"X":660,"Y":90,"FloatParams":{"FromMin":0,"FromMax":6,"ToMin":0,"ToMax":1},"BoolParams":{"Clamp":true}},
        {"Id":6,"Type":708,"X":880,"Y":90},
        {"Id":7,"Type":1,"X":1100,"Y":90}
    ],"Links":[
        {"FromNodeId":1,"FromSocket":"Index","ToNodeId":2,"ToSocket":"A"},
        {"FromNodeId":2,"FromSocket":"Value","ToNodeId":4,"ToSocket":"B"},
        {"FromNodeId":3,"FromSocket":"Frame","ToNodeId":4,"ToSocket":"A"},
        {"FromNodeId":4,"FromSocket":"Value","ToNodeId":5,"ToSocket":"Value"},
        {"FromNodeId":5,"FromSocket":"Result","ToNodeId":6,"ToSocket":"Opacity"},
        {"FromNodeId":6,"FromSocket":"Geometry","ToNodeId":7,"ToSocket":"Geometry"}
    ]})
}
pub(crate) fn preset(name: &str) -> Result<Value, String> {
    let mut nodes = vec![];
    let mut edges = vec![];
    let mut push = |id: u64, kind: u64, x: i32, y: i32, mut params: Value| {
        params["Id"] = json!(id);
        params["Type"] = json!(kind);
        params["X"] = json!(x);
        params["Y"] = json!(y);
        nodes.push(params);
    };
    let mut wire = |a: u64, out: &str, b: u64, input: &str| {
        edges.push(json!({"FromNodeId":a,"FromSocket":out,"ToNodeId":b,"ToSocket":input}))
    };
    match name {
        "star" => {
            push(
                1,
                700,
                12,
                12,
                json!({"StringParams":{"Shape":"Star"},"FloatParams":{"Width":1.8,"Height":1.8,"Inner":0.45},"IntParams":{"Sides":5}}),
            );
            push(
                2,
                704,
                238,
                12,
                json!({"FloatParams":{"Angle":18,"Scale":1}}),
            );
        }
        "orbit" => {
            push(
                1,
                701,
                12,
                12,
                json!({"FloatParams":{"Width":0.29,"Height":0.075,"Corner":0.035}}),
            );
            push(
                2,
                702,
                238,
                12,
                json!({"IntParams":{"Count":24},"FloatParams":{"Radius":0.85,"Scale":1}}),
            );
            push(4, 707, 12, 146, json!({"FloatParams":{"From":0,"To":360}}));
            wire(4, "Value", 2, "Angle");
        }
        "grid" => {
            push(
                1,
                700,
                12,
                12,
                json!({"FloatParams":{"Width":0.13,"Height":0.13,"Inner":1},"IntParams":{"Sides":32}}),
            );
            push(
                2,
                703,
                238,
                12,
                json!({"IntParams":{"Rows":6,"Columns":9},"FloatParams":{"StepX":0.26,"StepY":0.26}}),
            );
            push(
                4,
                706,
                12,
                164,
                json!({"FloatParams":{"Period":2,"Amplitude":0.42,"Offset":0.95}}),
            );
            wire(4, "Value", 2, "Scale");
        }
        "spectrum" => {
            push(
                1,
                701,
                232,
                12,
                json!({"FloatParams":{"Width":0.3,"Height":0.065,"Corner":0.03}}),
            );
            push(
                2,
                702,
                455,
                12,
                json!({"IntParams":{"Count":40},"FloatParams":{"Radius":0.82}}),
            );
            push(4, 105, 12, 12, json!({}));
            push(
                5,
                600,
                12,
                104,
                json!({"StringParams":{"Op":"Divide"},"FloatParams":{"B":39}}),
            );
            push(6, 112, 12, 230, json!({"FloatParams":{"Gain":3}}));
            push(
                7,
                601,
                232,
                160,
                json!({"FloatParams":{"FromMin":0,"FromMax":1,"ToMin":0.4,"ToMax":1.7},"BoolParams":{"Clamp":true}}),
            );
            wire(4, "Index", 5, "A");
            wire(5, "Value", 6, "Band");
            wire(6, "BandValue", 7, "Value");
            wire(7, "Result", 2, "Scale");
        }
        "path" => {
            push(
                1,
                705,
                12,
                12,
                json!({"StringParams":{"Points":"[[-1,0],[-0.5,0],[0,0.65],[0.25,-0.5],[0.5,0],[1,0]]"},"FloatParams":{"Thickness":0.055},"BoolParams":{"Closed":false}}),
            );
            push(2, 704, 238, 12, json!({"FloatParams":{"Scale":1}}));
        }
        _ => return Err("不明なノードプリセットです".into()),
    }
    push(
        3,
        1,
        if name == "spectrum" { 678 } else { 464 },
        12,
        json!({}),
    );
    wire(1, "Geometry", 2, "Geometry");
    wire(2, "Geometry", 3, "Geometry");
    Ok(json!({"Nodes":nodes,"Links":edges}))
}
pub(super) fn buttons(p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(3.))
        .children(PRESETS.iter().enumerate().map(|(i, &(key, label))| {
            action(
                ("node-create", i),
                format!("＋{label}"),
                p,
                cx,
                move |v, _, cx| {
                    let Some(id) = properties::new_id(v) else {
                        return;
                    };
                    let pr = &v.project;
                    let length = (pr.frame_rate_num as u64 * 5 / pr.frame_rate_den as u64).max(1);
                    match preset(key).and_then(|g| create(id, pr.current_frame, length, g)) {
                        Ok(mut c) => {
                            c.name = format!("ノード：{label}");
                            if crate::insert_visual_clip(v, None, c, cx) {
                                Workspace::select_nodes(v, NodeTab::Planar, cx);
                            }
                        }
                        Err(e) => crate::report_project_error(v, "ノードを作成できません", e),
                    }
                },
            )
        }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_roundtrip_and_media_effects_keep_other_clips_intact() {
        let mut text = crate::document::clip(2, "初陣", 5, 30, ClipKind::Text);
        set(&mut text, letter_reveal()).unwrap();
        assert_eq!(get(&text).unwrap(), letter_reveal());
        for (k, _) in PRESETS {
            let graph = preset(k).unwrap();
            let c = create(1, 7, 30, graph.clone()).unwrap();
            assert_eq!(get(&c).unwrap(), graph);
        }
        let mut video = crate::document::clip(3, "video", 0, 10, ClipKind::Video);
        let mut g = preset("orbit").unwrap();
        set(&mut video, g.clone()).unwrap();
        g["Nodes"][0]["FloatParams"]["Width"] = json!(0.7);
        set(&mut video, g.clone()).unwrap();
        assert_eq!(get(&video).unwrap(), g);
        assert_eq!(video.ymmp_opaque.as_ref().unwrap().effects.len(), 1);
        let mut bad = g.clone();
        bad["Links"][0]["FromNodeId"] = json!(2);
        assert!(set(&mut video, bad).is_err());
        assert_eq!(get(&video).unwrap(), g);
    }
}
