//! Named part visibility/selection for native Iyahon models.
//!
//! Visibility lives in `PartVisibilityData` (`IPRT1:` JSON), matching
//! `plugins/native/composite/mesh3d/parts.rs`. Use the renderer's part names
//! so the UI never opens a model on the event thread.

use crate::document::Clip;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Part {
    pub key: String,
    pub label: String,
    pub hidden: bool,
}

fn shape_parameter(clip: &Clip) -> Option<&Value> {
    Some(&clip.ymmp_opaque.as_ref()?.shape.as_ref()?.shape_parameter)
}

fn parse_store(raw: &str) -> Option<Map<String, Value>> {
    let text = raw.trim();
    let text = text.strip_prefix("IPRT1:").map(str::trim).unwrap_or(text);
    if text.is_empty() {
        return Some(Map::new());
    }
    let value: Value = serde_json::from_str(text).ok()?;
    value.as_object().cloned()
}

fn read_store(clip: &Clip) -> Option<Map<String, Value>> {
    match shape_parameter(clip)?.get("PartVisibilityData") {
        None | Some(Value::Null) => Some(Map::new()),
        Some(Value::String(raw)) => parse_store(raw),
        Some(_) => None,
    }
}

fn hidden_keys(store: &Map<String, Value>) -> HashSet<String> {
    store
        .get("h")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn rename_map(store: &Map<String, Value>) -> HashMap<String, String> {
    store
        .get("r")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let key = key.trim();
            let value = value.as_str()?.trim();
            (!key.is_empty() && !value.is_empty()).then(|| (key.to_owned(), value.to_owned()))
        })
        .collect()
}

pub(super) fn list(clip: &Clip, mut keys: Vec<String>) -> Vec<Part> {
    let store = read_store(clip).unwrap_or_default();
    let hidden = hidden_keys(&store);
    let renamed = rename_map(&store);
    let mut seen: HashSet<String> = keys.iter().cloned().collect();
    let mut extras = Vec::new();
    for key in hidden.iter().chain(renamed.keys()) {
        if seen.insert(key.clone()) {
            extras.push(key.clone());
        }
    }
    if let Some(map) = store.get("t").and_then(Value::as_object) {
        for key in map.keys() {
            let key = key.trim();
            if !key.is_empty() && seen.insert(key.to_owned()) {
                extras.push(key.to_owned());
            }
        }
    }
    extras.sort();
    keys.extend(extras);
    keys.into_iter()
        .map(|key| {
            let label = renamed.get(&key).cloned().unwrap_or_else(|| key.clone());
            let hidden = hidden.contains(&key);
            Part { key, label, hidden }
        })
        .collect()
}

fn write_store(shape: &mut Value, store: Map<String, Value>) -> Option<()> {
    let json = serde_json::to_string(&Value::Object(store)).ok()?;
    shape["PartVisibilityData"] = Value::String(format!("IPRT1:{json}"));
    Some(())
}

fn update(
    clip: &mut Clip,
    key: &str,
    property: &str,
    value: Option<Value>,
) -> Result<(), &'static str> {
    let mut store = read_store(clip).ok_or("パーツ情報を読み込めません")?;
    let entries = store
        .entry(property)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or("パーツ情報の形式が不正です")?;
    if let Some(value) = value {
        entries.insert(key.to_owned(), value);
    } else {
        entries.remove(key);
    }
    write_store(super::model_data_mut(clip)?, store).ok_or("パーツを保存できません")
}

pub(super) fn inspector(
    view: &super::Gallery,
    clip: &Clip,
    p: super::Palette,
    cx: &super::Context<super::Gallery>,
) -> Option<gpui::Div> {
    use super::{action, div, edit_model, field, px, selected_part};
    use gpui::prelude::*;
    let id = clip.id;
    let key = selected_part(id)?;
    if !crate::gpu_preview::mesh_part_names(clip).contains(&key) {
        return None;
    }
    let store = read_store(clip)?;
    let name = store
        .get("r")
        .and_then(|r| r[&key].as_str())
        .unwrap_or(&key);
    let rename = key.clone();
    let mut panel = div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child("選択パーツ")
        .child(div().flex().gap(px(4.)).child("名前").child(field(
            view,
            "part-name",
            name.to_owned(),
            p,
            cx,
            move |v, s, cx| {
                let name = s.trim();
                edit_model(v, id, cx, |c| {
                    update(
                        c,
                        &rename,
                        "r",
                        (!name.is_empty() && name != rename).then(|| Value::from(name)),
                    )
                })
                .then_some(())
                .ok_or(v.status)
            },
        )));
    let values = store.get("t").and_then(|t| t.get(&key));
    for (row, label) in ["位置", "角度", "倍率"].into_iter().enumerate() {
        let mut line = div().flex().gap(px(3.)).child(label);
        for axis in 0..3 {
            let i = row * 3 + axis;
            let part = key.clone();
            let displayed =
                values
                    .and_then(|v| v[i].as_f64())
                    .unwrap_or(if row == 2 { 1. } else { 0. });
            line = line.child(["X", "Y", "Z"][axis]).child(field(
                view,
                ("part-value", i),
                displayed.to_string(),
                p,
                cx,
                move |v, s, cx| {
                    let n = crate::input_number(s)
                        .filter(|x| row != 2 || x.abs() >= 0.0001)
                        .ok_or("有効な数値を入力してください")?;
                    edit_model(v, id, cx, |c| {
                        let mut value = read_store(c)
                            .and_then(|s| s.get("t")?.get(&part).cloned())
                            .unwrap_or_else(|| {
                                serde_json::json!([0., 0., 0., 0., 0., 0., 1., 1., 1.])
                            });
                        *value.get_mut(i).ok_or("パーツの変形情報が不正です")? = Value::from(n);
                        update(c, &part, "t", Some(value))
                    })
                    .then_some(())
                    .ok_or(v.status)
                },
            ));
        }
        panel = panel.child(line);
    }
    Some(panel.child(action(
        "part-reset",
        "パーツの変形をリセット",
        p,
        cx,
        move |v, _, cx| {
            edit_model(v, id, cx, |c| update(c, &key, "t", None));
        },
    )))
}

pub(super) fn set_hidden(clip: &Clip, key: &str, hidden: bool) -> Option<Clip> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let mut edited = clip.clone();
    let shape = &mut edited.ymmp_opaque.as_mut()?.shape.as_mut()?.shape_parameter;
    let mut store = match shape.get("PartVisibilityData") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::String(raw)) => parse_store(raw)?,
        Some(_) => return None,
    };
    let mut names: Vec<String> = store
        .get("h")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    names.retain(|name| name != key);
    if hidden {
        names.push(key.to_owned());
    }
    let mut seen = HashSet::new();
    names.retain(|name| seen.insert(name.clone()));
    if names.is_empty() {
        store.remove("h");
    } else {
        store.insert(
            "h".to_owned(),
            Value::Array(names.into_iter().map(Value::String).collect()),
        );
    }
    write_store(shape, store)?;
    Some(edited)
}

pub(super) fn set_all_visible(clip: &Clip) -> Option<Clip> {
    let mut edited = clip.clone();
    let shape = &mut edited.ymmp_opaque.as_mut()?.shape.as_mut()?.shape_parameter;
    let mut store = match shape.get("PartVisibilityData") {
        None | Some(Value::Null) => return None,
        Some(Value::String(raw)) => parse_store(raw)?,
        Some(_) => return None,
    };
    store.remove("h")?;
    write_store(shape, store)?;
    Some(edited)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ClipKind, YmmpOpaque, YmmpOpaqueShape, clip};

    fn model_clip(parameter: Value) -> Clip {
        let mut item = clip(1, "model", 0, 10, ClipKind::Image);
        item.ymmp_opaque = Some(Box::new(YmmpOpaque {
            shape: Some(Box::new(YmmpOpaqueShape {
                sources: Default::default(),
                shape_type2: "Iyahon_D3D11Renderer_Core.Model3D.D3DModelShapePlugin, Iyahon_D3D11Renderer_Core".into(),
                shape_parameter: parameter,
                shape_type: None,
            })),
            effects: Vec::new(),
        }));
        item
    }

    #[test]
    fn merges_model_names_and_stored_visibility_with_renames() {
        let item = model_clip(serde_json::json!({
            "ShapeKind": 13,
            "EmbeddedMeshData": r#"{"pt":["Body","Arm"],"p":[],"f":[]}"#,
            "PartVisibilityData": r#"IPRT1:{"h":["Arm"],"r":{"Body":"Torso"},"t":{"Leg":[0,0,0,0,0,0,1,1,1]},"x":1}"#
        }));
        assert_eq!(
            list(&item, vec!["Body".into(), "Arm".into()]),
            vec![
                Part {
                    key: "Body".into(),
                    label: "Torso".into(),
                    hidden: false
                },
                Part {
                    key: "Arm".into(),
                    label: "Arm".into(),
                    hidden: true
                },
                Part {
                    key: "Leg".into(),
                    label: "Leg".into(),
                    hidden: false
                },
            ]
        );
    }

    #[test]
    fn toggles_hidden_while_preserving_renames_transforms_and_unknown_fields() {
        let item = model_clip(serde_json::json!({
            "ShapeKind": 13,
            "PartVisibilityData": r#"IPRT1:{"h":["Arm"],"r":{"Body":"Torso"},"t":{"Leg":[1,2,3,0,0,0,1,1,1]},"x":1}"#
        }));
        let hidden = set_hidden(&item, "Body", true).unwrap();
        let raw = hidden
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter["PartVisibilityData"]
            .clone();
        let text = raw.as_str().unwrap();
        assert!(text.starts_with("IPRT1:"));
        let value: Value = serde_json::from_str(text.strip_prefix("IPRT1:").unwrap()).unwrap();
        assert_eq!(value["h"], serde_json::json!(["Arm", "Body"]));
        assert_eq!(value["r"], serde_json::json!({"Body": "Torso"}));
        assert_eq!(
            value["t"],
            serde_json::json!({"Leg": [1, 2, 3, 0, 0, 0, 1, 1, 1]})
        );
        assert_eq!(value["x"], 1);

        let shown = set_hidden(&hidden, "Arm", false).unwrap();
        let raw = shown
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter["PartVisibilityData"]
            .clone();
        let value: Value =
            serde_json::from_str(raw.as_str().unwrap().strip_prefix("IPRT1:").unwrap()).unwrap();
        assert_eq!(value["h"], serde_json::json!(["Body"]));

        let cleared = set_all_visible(&shown).unwrap();
        let raw = cleared
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter["PartVisibilityData"]
            .clone();
        let value: Value =
            serde_json::from_str(raw.as_str().unwrap().strip_prefix("IPRT1:").unwrap()).unwrap();
        assert!(value.get("h").is_none());
        assert_eq!(value["r"], serde_json::json!({"Body": "Torso"}));
    }

    #[test]
    fn rejects_malformed_part_visibility_without_overwriting_it() {
        let item = model_clip(serde_json::json!({
            "ShapeKind": 13,
            "PartVisibilityData": "IPRT1:{broken"
        }));
        assert!(list(&item, vec![]).is_empty());
        assert!(set_hidden(&item, "Arm", true).is_none());
        assert!(set_all_visible(&item).is_none());
        assert_eq!(
            item.ymmp_opaque
                .as_ref()
                .unwrap()
                .shape
                .as_ref()
                .unwrap()
                .shape_parameter["PartVisibilityData"],
            serde_json::json!("IPRT1:{broken")
        );
    }
}
