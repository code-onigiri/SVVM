use super::*;
use crate::document::{YmmpOpaque, YmmpOpaqueEffect, YmmpOpaqueShape};
use serde_json::{Value, json};
use std::sync::LazyLock;
mod animation;

// Property names, enum values and node socket IDs are part of the Iyahon serialization format.
pub(super) static CATALOG: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("catalog.json")).unwrap());
type Result<T, E = &'static str> = std::result::Result<T, E>;
#[derive(Default)]
pub(super) struct State {
    effect: usize,
    modifier: usize,
    row: [usize; 3],
    pose: animation::Pose,
    rig_filter: String,
    search: String,
    category: usize,
    all_frames: bool,
    hierarchy: bool,
}
const OBJECTS: [(&str, &str); 4] = [
    ("立方体", "Model3D.D3DPrimitive"),
    ("光源", "Lighting.D3DLight"),
    ("環境", "Lighting.D3DEnvironment"),
    ("モデル", "Model3D.D3DModel"),
];
fn ty(name: &str) -> String {
    format!("Iyahon_D3D11Renderer_Core.{name}, Iyahon_D3D11Renderer_Core")
}
pub(super) fn new_id(v: &Gallery) -> Option<u64> {
    v.project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .map(|c| c.id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
}
pub(super) fn add(view: &mut Gallery, kind: usize, cx: &mut Context<Gallery>) {
    let Some(id) = new_id(view) else { return };
    let (name, prefix) = OBJECTS[kind];
    let p = &view.project;
    let mut clip = crate::document::clip(
        id,
        name,
        p.current_frame,
        (p.frame_rate_num as u64 * 5 / p.frame_rate_den as u64).max(1),
        ClipKind::Image,
    );
    let mut data = json!({"$type":ty(&format!("{prefix}ShapeParameter"))});
    if kind == 0 {
        data["ShapeKind"] = json!(10);
        data["BaseColor"] = json!("#FFC8DCF7");
        data["GroundToOrigin"] = json!(false);
    }
    clip.ymmp_opaque = Some(Box::new(YmmpOpaque {
        effects: vec![],
        shape: Some(Box::new(YmmpOpaqueShape {
            shape_type: None,
            shape_type2: ty(&format!("{prefix}ShapePlugin")),
            sources: Default::default(),
            shape_parameter: data,
        })),
    }));
    if crate::insert_visual_clip(view, None, clip, cx) {
        view.mesh_ui.tab = if matches!(kind, 0 | 3) {
            Tab::Shape
        } else {
            Tab::Settings
        };
    }
}
fn line() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .gap(px(4.))
        .min_h(px(23.))
}
fn column() -> gpui::Div {
    div().flex().flex_col().gap(px(3.)).flex_none()
}
pub(super) fn bake(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if view.plugin_busy || view.is_playing {
        return;
    }
    let Some(id) = view.selected_clip else { return };
    let key = view.project_key.clone();
    let generation = view.autosave_generation;
    let scene = view.active_scene_index;
    let project = view.project.clone();
    view.plugin_busy = true;
    view.status = "現在の形状をベイクしています…";
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                let clip = project
                    .tracks
                    .iter()
                    .flat_map(|t| &t.clips)
                    .find(|c| c.id == id)
                    .ok_or("対象がありません")?;
                crate::gpu_preview::bake_mesh(&project, clip)
            })
            .await;
        let _ = this.update(cx, |v, cx| {
            v.plugin_busy = false;
            cx.notify();
            if key != v.project_key
                || v.active_scene_index != scene
                || generation != v.autosave_generation
                || v.selected_clip != Some(id)
                || v.is_playing
                || !v.packages.enabled("composite")
            {
                v.status = "編集状態が変わったためベイクを中止しました";
                return;
            }
            let mesh = match result {
                Ok(m) => m,
                Err(e) => {
                    crate::report_project_error(v, "ベイクできません", e);
                    return;
                }
            };
            let Some((_, source)) = crate::selected_clip_in_project(v) else {
                return;
            };
            let mut copy = source.clone();
            let Some(next) = new_id(v) else { return };
            copy.id = next;
            copy.name.push_str(" (ベイク)");
            let Ok(shape) = model_data_mut(&mut copy) else {
                return;
            };
            for key in [
                "ModifierStackData",
                "PartVisibilityData",
                "CustomRigData",
                "CustomShapeKeysData",
                "BonePoseTimelineData",
                "BoneTracks",
                "ShapeKeys",
            ] {
                shape.as_object_mut().unwrap().remove(key);
            }
            if shape["NormalizeSize"] != false {
                shape["UnitScale"] = json!(1.)
            }
            shape["NormalizeSize"] = json!(false);
            shape["GroundToOrigin"] = json!(false);
            shape["EmbeddedMeshData"] = json!(format!("IMSH1:{mesh}"));
            if crate::insert_visual_clip(v, None, copy, cx) {
                v.mesh_ui.tab = Tab::Mesh;
                v.status = "ベイクしたメッシュを別アイテムに追加しました";
            }
        });
    })
    .detach();
}

fn duplicate(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, c)) = crate::selected_clip_in_project(view) else {
        return;
    };
    let Some(id) = new_id(view) else { return };
    let mut copy = c.clone();
    copy.id = id;
    copy.name.push_str(" (複製)");
    crate::insert_visual_clip(view, None, copy, cx);
}
pub(super) fn scene(
    view: &Gallery,
    clip: &Clip,
    p: Palette,
    cx: &mut Context<Gallery>,
) -> gpui::Div {
    let id = clip.id;
    let mut panel = column()
        .p(px(4.))
        .child(
            line()
                .flex_wrap()
                .children(OBJECTS.iter().enumerate().map(|(i, (name, _))| {
                    action(
                        ("new-model", i),
                        format!("＋{name}"),
                        p,
                        cx,
                        move |v, _, cx| add(v, i, cx),
                    )
                }))
                .child(action("model-copy", "複製", p, cx, |v, _, cx| {
                    duplicate(v, cx)
                }))
                .child(action("model-del", "削除", p, cx, |v, w, cx| {
                    crate::run_editor_command(v, crate::EditorCommand::Delete, w, cx)
                })),
        )
        .child(line().child("名前").child(field(
            view,
            "model-name",
            clip.name.clone(),
            p,
            cx,
            move |v, text, cx| {
                if text.trim().is_empty() {
                    return Err("名前を入力してください");
                };
                edit_model(v, id, cx, |c| {
                    c.name = text.to_owned();
                    Ok(())
                });
                Ok(())
            },
        )));
    let state = &view.mesh_ui.props;
    panel =
        panel
            .child(
                line()
                    .flex_wrap()
                    .child("検索")
                    .child(field(
                        view,
                        "outline-query",
                        state.search.clone(),
                        p,
                        cx,
                        |v, s, _| {
                            v.mesh_ui.props.search = s.to_lowercase();
                            Ok(())
                        },
                    ))
                    .child(action("outline-clear", "クリア", p, cx, |v, _, cx| {
                        v.mesh_ui.props.search.clear();
                        cx.notify()
                    }))
                    .child(action(
                        "outline-time",
                        if state.all_frames { "全F" } else { "現在F" },
                        p,
                        cx,
                        |v, _, cx| {
                            v.mesh_ui.props.all_frames ^= true;
                            cx.notify()
                        },
                    ))
                    .child(action_button(
                        "outline-layers",
                        "階層",
                        "レイヤー別に表示",
                        p,
                        true,
                        state.hierarchy,
                        cx,
                        |v, _, cx| {
                            v.mesh_ui.props.hierarchy ^= true;
                            cx.notify()
                        },
                    )),
            )
            .child(
                line()
                    .flex_wrap()
                    .children(
                        ["すべて", "3D", "光源", "環境", "2D"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, name)| {
                                action_button(
                                    ("outline-type", i),
                                    name,
                                    name,
                                    p,
                                    true,
                                    state.category == i,
                                    cx,
                                    move |v, _, cx| {
                                        v.mesh_ui.props.category = i;
                                        cx.notify()
                                    },
                                )
                            }),
                    )
                    .child(action("outline-show", "全表示", p, cx, |v, _, cx| {
                        let mut remove = vec![];
                        let mut insert = vec![];
                        for track in &v.project.tracks {
                            for c in track.clips.iter().filter(|c| {
                                c.hidden && !c.preview_locked && c.ymmp_opaque.is_some()
                            }) {
                                let mut item = c.clone();
                                item.hidden = false;
                                remove.push((track.id, c.id));
                                insert.push((track.id, item));
                            }
                        }
                        if remove.is_empty() {
                            return;
                        }
                        if let Err(e) = v.history.execute(
                            &mut v.project,
                            EditCommand::ReplaceClips {
                                remove,
                                insert,
                                moves: Default::default(),
                            },
                        ) {
                            crate::report_project_error(v, "表示を変更できません", e);
                            return;
                        }
                        crate::schedule_autosave(v, cx);
                        cx.notify()
                    })),
            );
    let now = view.project.current_frame;
    for (layer, t) in view.project.tracks.iter().enumerate() {
        let mut header = state.hierarchy;
        for c in t.clips.iter().filter(|c| c.ymmp_opaque.is_some()) {
            if !state.all_frames
                && !(c.start_frame..c.start_frame.saturating_add(c.duration_frames)).contains(&now)
            {
                continue;
            }
            if !state.search.is_empty() && !c.name.to_lowercase().contains(&state.search) {
                continue;
            }
            let category = match model_data(c).and_then(|s| s["$type"].as_str()) {
                Some(t) if t.contains("D3DLight") => 2,
                Some(t) if t.contains("D3DEnvironment") => 3,
                _ if is_native_model(c) => 1,
                _ => 4,
            };
            if state.category != 0 && state.category != category {
                continue;
            }
            if header {
                panel = panel.child(line().text_color(p.muted).child(format!(
                    "{}  {}",
                    layer + 1,
                    t.name
                )));
                header = false;
            }
            let cid = c.id;
            let frame = c.start_frame;
            panel = panel.child(
                line()
                    .child(div().w(px(28.)).child(format!("{}", layer + 1)))
                    .child(
                        action_button(
                            ("outline", cid as usize),
                            c.name.clone(),
                            "選択して先頭へ",
                            p,
                            true,
                            id == cid,
                            cx,
                            move |v, _, cx| {
                                crate::select_only(v, Some(cid));
                                v.project.current_frame = frame;
                                v.reveal_selected_layer();
                                schedule_preview(v, cx);
                                cx.notify();
                            },
                        )
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden(),
                    )
                    .child(action(
                        ("vis", cid as usize),
                        if c.hidden { "非表示" } else { "表示" },
                        p,
                        cx,
                        move |v, _, cx| {
                            edit_model(v, cid, cx, |c| {
                                c.hidden = !c.hidden;
                                Ok(())
                            });
                        },
                    ))
                    .child(action(
                        ("lock", cid as usize),
                        if c.preview_locked {
                            "解除"
                        } else {
                            "ロック"
                        },
                        p,
                        cx,
                        move |v, _, cx| {
                            edit_model(v, cid, cx, |c| {
                                c.preview_locked = !c.preview_locked;
                                Ok(())
                            });
                        },
                    )),
            );
        }
    }
    panel
}

pub(super) fn decode(raw: &Value, prefix: &str, default: Value) -> Result<Value> {
    match raw {
        Value::Null => Ok(default),
        Value::String(s) if s.is_empty() => Ok(default),
        Value::String(s) => serde_json::from_str(s.strip_prefix(prefix).unwrap_or(s))
            .map_err(|_| "データを解析できません"),
        Value::Object(_) | Value::Array(_) => Ok(raw.clone()),
        _ => Err("設定形式が不正です"),
    }
}
pub(super) fn stack(shape: &Value) -> Result<Value> {
    let s = decode(&shape["ModifierStackData"], "IMOD1:", json!({"Items":[]}))?;
    if !s["Items"].is_array() {
        return Err("モディファイアの形式が不正です");
    }
    Ok(s)
}
fn list<'a>(data: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    if !data.is_object() {
        return Err("項目形式が不正です");
    }
    if data[key].is_null() {
        data[key] = json!([])
    }
    data[key].as_array_mut().ok_or("項目の形式が不正です")
}
#[derive(Clone, Copy)]
enum Target {
    Shape,
    Effect(usize),
    Modifier(usize),
    Entry(&'static str, usize, Option<usize>),
}
fn effect_mut(clip: &mut Clip, index: usize) -> Result<&mut Value> {
    Ok(&mut clip
        .ymmp_opaque
        .as_mut()
        .and_then(|o| o.effects.get_mut(index))
        .ok_or("効果が見つかりません")?
        .value)
}
impl Target {
    fn edit(self, c: &mut Clip, f: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
        match self {
            Self::Shape => f(model_data_mut(c)?),
            Self::Effect(i) => f(effect_mut(c, i)?),
            Self::Modifier(i) => {
                let shape = model_data_mut(c)?;
                let mut s = stack(shape)?;
                f(s["Items"]
                    .get_mut(i)
                    .ok_or("モディファイアが見つかりません")?)?;
                shape["ModifierStackData"] = json!(format!("IMOD1:{s}"));
                Ok(())
            }
            Self::Entry(k, i, fx) => edit_list(c, k, fx, |items| {
                f(items.get_mut(i).ok_or("項目が見つかりません")?)
            }),
        }
    }
}
pub(super) fn edit_list(
    c: &mut Clip,
    key: &'static str,
    fx: Option<usize>,
    change: impl FnOnce(&mut Vec<Value>) -> Result<()>,
) -> Result<()> {
    let o = match fx {
        Some(index) => effect_mut(c, index)?,
        None => model_data_mut(c)?,
    };
    if matches!(key, "Items" | "BezierCurveData") {
        let modifier = key == "Items";
        let mut data = if modifier {
            stack(o)?
        } else {
            decode(&o[key], "", json!({"Points":[]}))?
        };
        change(list(&mut data, if modifier { "Items" } else { "Points" })?)?;
        if modifier {
            o["ModifierStackData"] = json!(format!("IMOD1:{data}"))
        } else {
            o[key] = json!(data.to_string())
        }
        Ok(())
    } else if o[key].is_string() {
        let mut data = decode(&o[key], "", json!([]))?;
        change(data.as_array_mut().ok_or("リストを解析できません")?)?;
        o[key] = json!(data.to_string());
        Ok(())
    } else {
        change(list(o, key)?)
    }
}
fn rearrange<T: Clone>(items: &mut Vec<T>, i: usize, op: usize) -> Result<()> {
    if i >= items.len() {
        return Err("対象がありません");
    }
    match op {
        0 if i > 0 => items.swap(i, i - 1),
        1 if i + 1 < items.len() => items.swap(i, i + 1),
        2 => items.insert(i + 1, items[i].clone()),
        3 => {
            items.remove(i);
        }
        _ => return Err("これ以上移動できません"),
    };
    Ok(())
}
fn sequence(
    view: &Gallery,
    id: u64,
    key: &'static str,
    fx: Option<usize>,
    items: &[Value],
    new: Value,
    p: Palette,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let slot = match key {
        "BoneTracks" => 1,
        "ShapeKeys" => 2,
        _ => 0,
    };
    let index = view.mesh_ui.props.row[slot].min(items.len().saturating_sub(1));
    let n = items.len();
    let label = match key {
        "Keyframes" => "カメラキー",
        "Points" => "格子点",
        "BoneTracks" => "ボーン",
        "ShapeKeys" => "シェイプキー",
        "BezierCurveData" => "制御点",
        "Modifiers" => "モディファイア",
        _ => key,
    };
    let mut panel = column().child(line().child(label).child(action(
        (key, 0usize),
        "追加",
        p,
        cx,
        move |v, _, cx| {
            if edit_model(v, id, cx, |c| {
                edit_list(c, key, fx, |list| {
                    list.push(new.clone());
                    Ok(())
                })
            }) {
                v.mesh_ui.props.row[slot] = n
            }
        },
    )));
    if let Some(item) = items.get(index) {
        panel =
            panel.child(
                line()
                    .child(action((key, 1usize), "◀", p, cx, move |v, _, cx| {
                        v.mesh_ui.props.row[slot] = index.saturating_sub(1);
                        cx.notify()
                    }))
                    .child(format!("{} / {n}", index + 1))
                    .child(action((key, 2usize), "▶", p, cx, move |v, _, cx| {
                        v.mesh_ui.props.row[slot] = (index + 1).min(n - 1);
                        cx.notify()
                    }))
                    .children(["↑", "↓", "複製", "削除"].into_iter().enumerate().map(
                        |(op, name)| {
                            action((key, op + 3), name, p, cx, move |v, _, cx| {
                                if edit_model(v, id, cx, |c| {
                                    edit_list(c, key, fx, |a| {
                                        rearrange(a, index, op)?;
                                        if key == "Keyframes" && op == 2 {
                                            animation::duplicate_key(&mut a[index + 1])?;
                                        }
                                        Ok(())
                                    })
                                }) {
                                    v.mesh_ui.props.row[slot] = match op {
                                        0 => index - 1,
                                        1 | 2 => index + 1,
                                        _ => index.min(n.saturating_sub(2)),
                                    };
                                }
                            })
                        },
                    )),
            );
        if key == "BoneTracks"
            && let Some(name) = item["BoneName"].as_str().filter(|s| !s.is_empty())
        {
            panel = panel.child(animation::bone(view, id, name, p, cx));
        }
        panel = panel.child(fields(
            view,
            id,
            Target::Entry(key, index, fx),
            item,
            "",
            p,
            cx,
        ));
    }
    panel
}
fn parse(text: &str, old: &Value, desc: &Value) -> Result<Value> {
    if old.is_string() {
        if desc[1] == "Color"
            && !text.strip_prefix('#').is_some_and(|s| {
                matches!(s.len(), 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            return Err("#RRGGBB または #AARRGGBB を指定してください");
        }
        return Ok(json!(text));
    }
    let n = crate::input_number(text).ok_or("数値を入力してください")?;
    if desc[4].as_f64().is_some_and(|lo| n < (lo as f32))
        || desc[5].as_f64().is_some_and(|hi| n > (hi as f32))
    {
        return Err("設定範囲外です");
    }
    if desc[1] == "int" || desc.is_null() && old.is_i64() {
        if n.fract() != 0. {
            return Err("整数を指定してください");
        }
        Ok(json!(n as i64))
    } else {
        Ok(json!(n))
    }
}
fn assign(
    c: &mut Clip,
    target: Target,
    k: &str,
    mut val: Value,
    endpoint: Option<usize>,
) -> Result<()> {
    if matches!(
        k,
        "FilePath" | "EnvironmentMapPath" | "VmdFilePath" | "NormalMapPath" | "RoughnessMapPath"
    ) {
        let path = val.as_str().filter(|x| !x.is_empty()).map(str::to_owned);
        if path
            .as_ref()
            .is_some_and(|s| !std::path::Path::new(s).is_file())
        {
            return Err("ファイルが見つかりません");
        }
        if let Target::Effect(i) = target {
            let fx = c
                .ymmp_opaque
                .as_mut()
                .and_then(|o| o.effects.get_mut(i))
                .ok_or("効果がありません")?;
            if let Some(s) = path {
                fx.sources.insert(s.clone(), s);
            }
        } else if k == "VmdFilePath" {
            if let Some(path) = path {
                let root =
                    std::path::Path::new(c.source.as_deref().ok_or("モデルを指定してください")?)
                        .parent()
                        .ok_or("モデルの場所が不明です")?;
                let relative = std::path::Path::new(&path)
                    .strip_prefix(root)
                    .map_err(|_| "モデルと同じフォルダー内のVMDを指定してください")?;
                val = json!(relative);
            }
        } else {
            c.source = path;
        }
    }
    target.edit(c, |o| {
        if !o.is_object() {
            return Err("項目形式が不正です");
        }
        if let Some(i) = endpoint {
            let entry = o[k]["Values"]
                .get_mut(i)
                .filter(|x| x.is_object())
                .ok_or("キーがありません")?;
            entry["Value"] = val;
        } else {
            if k == "ShapeKind" {
                if ["CustomRigData", "CustomShapeKeysData"]
                    .iter()
                    .any(|key| o[*key].as_str().is_some_and(|s| !s.is_empty()))
                {
                    return Err("リグ付き形状は別の図形に変更できません");
                }
                o.as_object_mut().unwrap().remove("EmbeddedMeshData");
            }
            o[k] = val;
        }
        Ok(())
    })
}
fn fields(
    view: &Gallery,
    id: u64,
    target: Target,
    obj: &Value,
    schema: &str,
    p: Palette,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let mut panel = column();
    let defs = &CATALOG[schema];
    let tab = view.mesh_ui.tab;
    let Some(map) = defs.as_object().or_else(|| obj.as_object()) else {
        return panel;
    };
    let mut keys: Vec<_> = map
        .keys()
        .filter(|k| {
            let group = defs[*k][3].as_str().unwrap_or("");
            if matches!(k.as_str(), "EasingType" | "EasingMode")
                && !(obj["TimeControl"] == 2 || obj["TimeControl"] == "Easing")
            {
                return false;
            }
            if matches!(k.as_str(), "SegmentTimeBezier" | "TimeBezier") {
                return false;
            }
            match tab {
                Tab::Material => group.contains("マテリアル"),
                Tab::Rig if !schema.is_empty() => {
                    group.contains("リグ") || group.contains("リップ")
                }
                Tab::Shape if !schema.is_empty() => {
                    !group.contains("マテリアル")
                        && !group.contains("リグ")
                        && !group.contains("リップ")
                        && group != "ローカル調整"
                        && *k != "BezierCurveData"
                        && (!group.contains("ノイズ") || obj["ShapeKind"] == 18)
                        && (!group.contains("ベジェ") || obj["ShapeKind"] == 17)
                }
                Tab::Stack => {
                    let n = obj["Type"].as_u64().unwrap_or(0);
                    let prefix = mod_name(n);
                    k.starts_with(if n == 70 || n == 80 { "Subdiv" } else { prefix })
                        || matches!(n, 30 | 60) && k.starts_with("Target")
                }
                _ => true,
            }
        })
        .collect();
    keys.sort_by_key(|k| (defs[*k][3].as_str().unwrap_or(""), *k != "ShapeKind"));
    let mut prev = "";
    for (idx, k) in keys.into_iter().enumerate() {
        let d = &defs[k];
        let group = d[3].as_str().unwrap_or("");
        if group != prev {
            panel = panel.child(line().text_color(p.muted).child(group.to_owned()));
            prev = group;
        }
        let val = if obj[k].is_null() { &d[2] } else { &obj[k] };
        let name = match k.as_str() {
            "KeyName" => "名前",
            "BoneName" => "ボーン名",
            "IsEnabled" => "有効",
            "Weight" => "ウェイト (%)",
            "PosX" => "位置 X",
            "PosY" => "位置 Y",
            "PosZ" => "位置 Z",
            "RotX" => "回転 X",
            "RotY" => "回転 Y",
            "RotZ" => "回転 Z",
            "Frame" => "フレーム",
            "Fov" => "視野角",
            _ => d[0].as_str().unwrap_or(k),
        }
        .to_owned();
        let typ = d[1].as_str().unwrap_or("");
        let mut row = line().child(
            div()
                .w(px(134.))
                .flex_none()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(name),
        );
        let key = k.clone();
        let wid = match target {
            Target::Entry(name, ..) => name,
            _ => "model-val",
        };
        if val.is_boolean() {
            let b = val == true;
            row = row.child(action_button(
                (wid, idx + 65_500_000),
                if b { "オン" } else { "オフ" },
                key.clone(),
                p,
                true,
                b,
                cx,
                move |v, _, cx| {
                    edit_model(v, id, cx, |c| assign(c, target, &key, json!(!b), None));
                },
            ));
        } else if let Some(options) = CATALOG["enums"][typ].as_object().filter(|m| !m.is_empty()) {
            let mut opts = options.iter().collect::<Vec<_>>();
            opts.sort_by_key(|(_, v)| v.as_i64());
            let i = opts
                .iter()
                .position(|(n, x)| *x == val || val.as_str() == Some(n.as_str()))
                .unwrap_or(0);
            for (j, step) in [(0, opts.len() - 1), (1, 1)] {
                let next = opts[(i + step) % opts.len()].1.clone();
                let key = key.clone();
                row = row.child(action(
                    ("model-enum", idx * 2 + j),
                    if j == 0 {
                        "◀".to_owned()
                    } else {
                        format!("{} ▶", opts[i].0)
                    },
                    p,
                    cx,
                    move |v, _, cx| {
                        edit_model(v, id, cx, |c| assign(c, target, &key, next.clone(), None));
                    },
                ));
            }
        } else {
            let values = val["Values"].as_array();
            let count = values.map_or(1, Vec::len);
            for i in 0..count {
                let old = values.map_or(val, |a| &a[i]["Value"]);
                if !old.is_number() && !old.is_string() {
                    continue;
                }
                if i >= 2 && i % 2 == 0 {
                    panel = panel.child(row);
                    row = line().child(format!("キー {}", i + 1));
                }
                let text = old
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| old.to_string());
                let old = old.clone();
                let key = key.clone();
                let desc = d.clone();
                let endpoint = values.map(|_| i);
                row = row.child(field(
                    view,
                    (wid, (idx + 1) * 65536 + i),
                    text,
                    p,
                    cx,
                    move |v, t, cx| {
                        let next = parse(t, &old, &desc)?;
                        if !edit_model(v, id, cx, |c| assign(c, target, &key, next, endpoint)) {
                            return Err(v.status);
                        }
                        Ok(())
                    },
                ));
            }
            if let Some(keys) = values
                && let Some(first) = keys.first().and_then(|x| x.get("Value")).cloned()
            {
                let key = key.clone();
                row = row.child(action(
                    (wid, idx + 20_000_000),
                    "固定",
                    p,
                    cx,
                    move |v, _, cx| {
                        edit_model(v, id, cx, |c| assign(c, target, &key, first.clone(), None));
                    },
                ));
            }
            if (typ == "Animation"
                || matches!(
                    k.as_str(),
                    "PosX" | "PosY" | "PosZ" | "RotX" | "RotY" | "RotZ" | "Weight"
                ))
                && val.is_number()
            {
                let val = val.clone();
                row = row.child(action(
                    (wid, idx + 10_000_000),
                    "直線移動",
                    p,
                    cx,
                    move |v, _, cx| {
                        edit_model(v, id, cx, |c| {
                            assign(
                                c,
                                target,
                                &key,
                                json!({"AnimationType":1,"Values":[{"Value":val},{"Value":val}]}),
                                None,
                            )
                        });
                    },
                ));
            }
        }
        panel = panel.child(row);
    }
    panel
}
fn mod_name(id: u64) -> &'static str {
    CATALOG["enums"]["MeshModifierType"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, v)| v.as_u64() == Some(id))
        .map_or("?", |(k, _)| k.as_str())
}
const FX: [(&str, &str); 13] = [
    ("立方体", "CubeD3DVideoEffect"),
    ("球", "SphereD3DVideoEffect"),
    ("押し出し", "ExtrusionD3DVideoEffect"),
    ("ランダム配置", "D3DRandomPlacementVideoEffect"),
    ("粒子", "ParticleD3DVideoEffect"),
    ("マテリアル", "D3DMaterialVideoEffect"),
    ("中心位置", "D3DCenterPointVideoEffect"),
    ("カメラパス", "D3DCameraPathVideoEffect"),
    ("縁取り", "D3DOutlineVideoEffect"),
    ("被写界深度", "D3DDepthOfFieldVideoEffect"),
    ("大気・フォグ", "D3DAtmosphereVideoEffect"),
    ("格子変形", "D3DMeshDeformVideoEffect"),
    ("モディファイア", "D3DModifierVideoEffect"),
];
fn effects(view: &Gallery, c: &Clip, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let id = c.id;
    let mut panel = column().child(line().flex_wrap().children(FX.iter().enumerate().map(
        |(i, &(name, kind))| {
            action(
                ("new-fx", i),
                format!("＋{name}"),
                p,
                cx,
                move |v, _, cx| {
                    let ns = if i == 7 {
                        "CameraPath"
                    } else {
                        "D3DEffect.Effects"
                    };
                    let mut value = json!({"$type":ty(&format!("{ns}.{kind}")),"IsEnabled":true});
                    if i == 7 {
                        value["Keyframes"] = json!([])
                    }
                    if i == 12 {
                        value["Modifiers"] = json!([])
                    }
                    let mut index = 0;
                    if edit_model(v, id, cx, |c| {
                        let items = &mut c.ymmp_opaque.get_or_insert_with(Default::default).effects;
                        index = items.len();
                        items.push(YmmpOpaqueEffect {
                            field: "VideoEffects".into(),
                            normal_before: c.effects.len(),
                            sources: Default::default(),
                            value,
                        });
                        Ok(())
                    }) {
                        v.mesh_ui.props.effect = index;
                        v.mesh_ui.props.row[0] = 0;
                    }
                },
            )
        },
    )));
    let Some(o) = &c.ymmp_opaque else {
        return panel;
    };
    let selected = view
        .mesh_ui
        .props
        .effect
        .min(o.effects.len().saturating_sub(1));
    for (i, e) in o.effects.iter().enumerate() {
        let Some(t) = e.value["$type"]
            .as_str()
            .and_then(crate::ymmp::iyahon_type_name)
        else {
            continue;
        };
        let Some((name, kind)) = FX.iter().copied().find(|(_, k)| t.ends_with(k)) else {
            continue;
        };
        let on = e.value["IsEnabled"] != false;
        panel =
            panel.child(
                line()
                    .child(action_button(
                        ("pick-fx", i),
                        name,
                        name,
                        p,
                        selected != i,
                        selected == i,
                        cx,
                        move |v, _, cx| {
                            v.mesh_ui.props.effect = i;
                            v.mesh_ui.props.row[0] = 0;
                            cx.notify()
                        },
                    ))
                    .child(action(
                        ("fx-enabled", i),
                        if on { "有効" } else { "無効" },
                        p,
                        cx,
                        move |v, _, cx| {
                            edit_model(v, id, cx, |c| {
                                assign(c, Target::Effect(i), "IsEnabled", json!(!on), None)
                            });
                        },
                    ))
                    .children(["↑", "↓", "複製", "削除"].into_iter().enumerate().map(
                        |(op, name)| {
                            action(("fx-op", i * 4 + op), name, p, cx, move |v, _, cx| {
                                edit_model(v, id, cx, |c| {
                                    rearrange(
                                        &mut c
                                            .ymmp_opaque
                                            .as_mut()
                                            .ok_or("効果がありません")?
                                            .effects,
                                        i,
                                        op,
                                    )
                                });
                            })
                        },
                    )),
            );
        if selected == i {
            match kind {
                "D3DCameraPathVideoEffect" => {
                    panel = panel.child(animation::camera(view, c, i, &e.value, p, cx))
                }
                "D3DMeshDeformVideoEffect" => {
                    panel = panel.child(animation::lattice(view, id, i, &e.value, p, cx))
                }
                _ => {}
            }
            panel = panel.child(fields(view, id, Target::Effect(i), &e.value, kind, p, cx));
            let (key, new) = match kind {
                "D3DCameraPathVideoEffect" => (
                    "Keyframes",
                    crate::gpu_preview::camera_key(
                        &e.value,
                        view.project
                            .current_frame
                            .saturating_sub(c.start_frame)
                            .min(c.duration_frames.saturating_sub(1)),
                        c.duration_frames,
                    ),
                ),
                "D3DMeshDeformVideoEffect" => ("Points", json!({"X":0.0,"Y":0.0,"Z":0.0})),
                "D3DModifierVideoEffect" => (
                    "Modifiers",
                    json!({"Type":10,"MirrorX":true,"Enabled":true}),
                ),
                _ => continue,
            };
            panel = panel.child(sequence(
                view,
                id,
                key,
                Some(i),
                e.value[key].as_array().map_or(&[][..], Vec::as_slice),
                new,
                p,
                cx,
            ));
        }
    }
    panel
}
pub(super) fn panel(view: &Gallery, c: &Clip, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let id = c.id;
    let tab = view.mesh_ui.tab;
    if tab == Tab::Effects {
        return effects(view, c, p, cx);
    }
    let Some(shape) = model_data(c) else {
        return column().child("3Dアイテムを選択してください");
    };
    if tab == Tab::Stack {
        let Ok(data) = stack(shape) else {
            return column().child("モディファイアを読み込めません");
        };
        let items = data["Items"].as_array().unwrap();
        let selected = view
            .mesh_ui
            .props
            .modifier
            .min(items.len().saturating_sub(1));
        let n = items.len();
        let mut panel = column().child(
            line().flex_wrap().children(
                [10, 20, 30, 40, 45, 50, 60, 70, 80, 85, 90, 95, 100]
                    .into_iter()
                    .map(|ty| {
                        action(
                            ("add-mod", ty as usize),
                            format!("＋{}", mod_name(ty)),
                            p,
                            cx,
                            move |v, _, cx| {
                                if edit_model(v, id, cx, |c| {
                                    edit_list(c, "Items", None, |a| {
                                        let next = a
                                            .iter()
                                            .filter_map(|x| x["Id"].as_u64())
                                            .max()
                                            .unwrap_or(0)
                                            .saturating_add(1);
                                        a.push(json!({"Id":next,"Type":ty,"Enabled":true}));
                                        Ok(())
                                    })
                                }) {
                                    v.mesh_ui.props.modifier = n;
                                }
                            },
                        )
                    }),
            ),
        );
        if !items.is_empty() {
            panel = panel.child(action(
                "stack-bake",
                "現在の形状を別メッシュにベイク",
                p,
                cx,
                |v, _, cx| bake(v, cx),
            ));
        }
        for (i, item) in items.iter().enumerate() {
            let enabled = item["Enabled"] != false;
            panel = panel.child(
                line()
                    .child(action(
                        ("pick-mod", i),
                        mod_name(item["Type"].as_u64().unwrap_or(0)),
                        p,
                        cx,
                        move |v, _, cx| {
                            v.mesh_ui.props.modifier = i;
                            cx.notify()
                        },
                    ))
                    .child(action(
                        ("mod-on", i),
                        if enabled { "有効" } else { "無効" },
                        p,
                        cx,
                        move |v, _, cx| {
                            edit_model(v, id, cx, |c| {
                                assign(c, Target::Modifier(i), "Enabled", json!(!enabled), None)
                            });
                        },
                    ))
                    .children(["↑", "↓", "複製", "削除"].into_iter().enumerate().map(
                        |(op, label)| {
                            action(("mod-op", i * 4 + op), label, p, cx, move |v, _, cx| {
                                edit_model(v, id, cx, |c| {
                                    edit_list(c, "Items", None, |a| rearrange(a, i, op))
                                });
                            })
                        },
                    )),
            );
            if selected == i {
                panel = panel.child(fields(
                    view,
                    id,
                    Target::Modifier(i),
                    item,
                    "Modifier",
                    p,
                    cx,
                ))
            }
        }
        return panel;
    }
    let Some(t) = c
        .ymmp_opaque
        .as_ref()
        .and_then(|o| o.shape.as_ref())
        .and_then(|s| crate::ymmp::iyahon_type_name(&s.shape_type2))
    else {
        return column();
    };
    let schema = if t.contains("Environment") {
        "D3DEnvironmentShapeParameter"
    } else if t.contains("Light") {
        "D3DLightShapeParameter"
    } else if t.contains("Primitive") {
        "D3DPrimitiveShapeParameter"
    } else {
        "D3DModelShapeParameter"
    };
    if tab == Tab::Settings && !t.starts_with("Lighting.") {
        return column().child("シーンに追加して調整").child(
            line()
                .child(action(
                    "add-env",
                    "環境設定を追加",
                    p,
                    cx,
                    |v, _, cx| add(v, 2, cx),
                ))
                .child(action("add-light", "光源を追加", p, cx, |v, _, cx| {
                    add(v, 1, cx)
                })),
        );
    }
    let mut panel = column();
    if tab == Tab::Settings && t.contains("Environment") {
        panel =
            panel.child(div().text_color(p.muted).child(
                "内蔵GPU描画はWorkbenchの一部に対応。Cyclesは3D StudioとBlenderが必要です。",
            ));
        if let Some(plugin) = view
            .plugin_menu
            .iter()
            .find(|p| p.enabled && p.manifest.plugin.id == "org.svvm.studio3d")
            && let Some(command) = plugin
                .manifest
                .commands
                .iter()
                .find(|cmd| cmd.id == "iyahon")
        {
            panel = panel.child(action(
                "studio-render",
                "3D Studioで合成…",
                p,
                cx,
                crate::plugin_editor::menu_action(plugin, command),
            ));
        }
    }
    if tab == Tab::Rig {
        let controls = crate::gpu_preview::rig_controls(c);
        if controls
            .as_ref()
            .is_some_and(|names| names.iter().any(|a| !a.is_empty()))
        {
            panel = panel.child(line().child("ボーン・表情の検索").child(field(
                view,
                "rig-filter",
                view.mesh_ui.props.rig_filter.clone(),
                p,
                cx,
                |v, s, _| {
                    v.mesh_ui.props.rig_filter = s.to_lowercase();
                    Ok(())
                },
            )));
        }
        for (key, new) in [
            (
                "BoneTracks",
                json!({"BoneName":"センター","IsEnabled":true,"PosX":0.0,"PosY":0.0,"PosZ":0.0,"RotX":0.0,"RotY":0.0,"RotZ":0.0}),
            ),
            (
                "ShapeKeys",
                json!({"KeyName":"笑い","IsEnabled":true,"Weight":100.0}),
            ),
        ] {
            if let Some(names) = &controls {
                let morph = key == "ShapeKeys";
                let mut list = line().flex_wrap();
                for (i, name) in names[morph as usize]
                    .iter()
                    .enumerate()
                    .filter(|(_, name)| {
                        name.to_lowercase().contains(&view.mesh_ui.props.rig_filter)
                    })
                    .take(16)
                {
                    let mut item = new.clone();
                    item[if morph { "KeyName" } else { "BoneName" }] = json!(name);
                    list = list.child(action(
                        (if morph { "morph-name" } else { "bone-name" }, i),
                        format!("＋{name}"),
                        p,
                        cx,
                        move |v, _, cx| {
                            let mut target = 0;
                            if edit_model(v, id, cx, |c| {
                                edit_list(c, key, None, |a| {
                                    target = a.len();
                                    a.push(item.clone());
                                    Ok(())
                                })
                            }) {
                                v.mesh_ui.props.row[1 + morph as usize] = target;
                            }
                        },
                    ));
                }
                panel = panel.child(list);
            }
            panel = panel.child(sequence(
                view,
                id,
                key,
                None,
                decode(&shape[key], "", json!([]))
                    .unwrap_or_default()
                    .as_array()
                    .map_or(&[][..], Vec::as_slice),
                new,
                p,
                cx,
            ))
        }
    }
    if tab == Tab::Shape
        && shape["ShapeKind"] == 17
        && let Ok(data) = decode(&shape["BezierCurveData"], "", json!({"Points":[]}))
    {
        panel=panel.child(sequence(view,id,"BezierCurveData",None,data["Points"].as_array().map_or(&[][..],Vec::as_slice),json!({"X":0.0,"Y":0.0,"Z":0.0,"Size":18.0,"TiltDeg":0.0,"HandleInX":0.0,"HandleInY":0.0,"HandleInZ":0.0,"HandleOutX":0.0,"HandleOutY":0.0,"HandleOutZ":0.0}),p,cx))
    }
    panel.child(fields(view, id, Target::Shape, shape, schema, p, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_keys_and_material_animations_preserve_unrelated_data() {
        let mut c = crate::document::clip(1, "test", 0, 100, ClipKind::Image);
        c.ymmp_opaque = Some(Box::new(YmmpOpaque {
            shape: None,
            effects: vec![YmmpOpaqueEffect {
                field: "VideoEffects".into(),
                normal_before: 0,
                sources: Default::default(),
                value: json!({"Keyframes":[{"Frame":0,"X":2,"Future":true}],"Intensity":{"Values":[{"Value":1},{"Value":2}]}}),
            }],
        }));
        assign(
            &mut c,
            Target::Entry("Keyframes", 0, Some(0)),
            "X",
            json!(33.5),
            None,
        )
        .unwrap();
        assign(&mut c, Target::Effect(0), "Intensity", json!(0.25), Some(1)).unwrap();
        let data = effect_mut(&mut c, 0).unwrap();
        assert_eq!(
            data["Keyframes"][0],
            json!({"Frame":0,"X":33.5,"Future":true})
        );
        assert_eq!(
            data["Intensity"]["Values"],
            json!([{"Value":1},{"Value":0.25}])
        );
    }
    #[test]
    fn rejects_invalid_material_input() {
        let def = &CATALOG["D3DMaterialVideoEffect"]["Roughness"];
        assert!(parse("-1", &json!(0.35), def).is_err());
        assert_eq!(parse("0.75", &json!(0.35), def).unwrap(), json!(0.75));
    }
}
