use super::*;
use crate::gpu_preview::pose_keys::{pack, unpack};
use base64::{Engine as _, engine::general_purpose::STANDARD};
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Default)]
pub(super) struct State {
    bone: usize,
    name: String,
    delta: [f32; 3],
    weight: Option<f32>,
    ik_pole: [f32; 3],
}
fn humanoid(d: &Value) -> Value {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for i in 0..d["p"].as_array().unwrap().len() / 3 {
        for (a, x) in xyz(d, i).into_iter().enumerate() {
            lo[a] = lo[a].min(x);
            hi[a] = hi[a].max(x);
        }
    }
    let p = |x: f32, y: f32, z: f32| {
        [
            (lo[0] + hi[0] + x * (hi[0] - lo[0]).max(0.2)) * 0.5,
            lo[1] + y * (hi[1] - lo[1]).max(0.2),
            (lo[2] + hi[2] + z * (hi[2] - lo[2]).max(0.2)) * 0.5,
        ]
    };
    let mut bones = vec![];
    let mut chain = |parent: &str,
                     names: &[&str],
                     suffix: &str,
                     ids: &[u8],
                     points: &[[f32; 3]]| {
        let mut prev = (!parent.is_empty()).then(|| parent.to_owned());
        for (i, name) in names.iter().enumerate() {
            let name = format!("{name}{suffix}");
            bones.push(json!({"n":name,"p":prev,"h":points[i],"t":points[i+1],"hid":ids[i],"mv":prev.is_none(),"vis":true}));
            prev = Some(name);
        }
    };
    chain(
        "",
        &["Hips", "Spine", "Chest", "Neck", "Head"],
        "",
        &[2, 3, 4, 6, 7],
        &[0.52, 0.60, 0.72, 0.82, 0.87, 1.].map(|y| p(0., y, 0.)),
    );
    for (suffix, sign, base) in [("_L", 1., 10), ("_R", -1., 14)] {
        chain(
            "Chest",
            &["Shoulder", "UpperArm", "LowerArm", "Hand"],
            suffix,
            &[base, base + 1, base + 2, base + 3],
            &[0.08, 0.24, 0.56, 0.84, 0.98].map(|x| p(x * sign, 0.79, 0.)),
        );
        let x = sign * 0.16;
        chain(
            "Hips",
            &["UpperLeg", "LowerLeg", "Foot"],
            suffix,
            &[base + 8, base + 9, base + 10],
            &[
                p(x, 0.49, 0.),
                p(x, 0.27, 0.),
                p(x, 0.05, 0.),
                p(x, 0.02, 0.45),
            ],
        );
    }
    json!({"v":1,"cs":true,"b":bones})
}
fn weights(rig: &mut Value, d: &Value, manual: Option<(usize, &[usize], f32)>) -> Result<()> {
    let count = d["p"].as_array().unwrap().len() / 3;
    let bones = rig["b"]
        .as_array()
        .filter(|b| !b.is_empty() && b.len() <= 4096)
        .ok_or("ボーンがありません")?;
    let mut ids = vec![0u8; count * 8];
    let mut amounts = vec![0u8; count * 4];
    if let Some((index, selection, weight)) = manual {
        if selection.is_empty() || index >= bones.len() {
            return Err("頂点とボーンを選択してください");
        }
        if rig["cw"] == true {
            for (k, b) in [("wb", &mut ids), ("ww", &mut amounts)] {
                *b = STANDARD
                    .decode(rig[k].as_str().ok_or("ウェイトがありません")?)
                    .map_err(|_| "ウェイトが不正です")?;
            }
            if ids.len() != count * 8 || amounts.len() != count * 4 {
                return Err("頂点数が変わりました。再割当してください");
            }
        }
        for &i in selection {
            if i >= count {
                return Err("頂点を選択し直してください");
            }
            let mut influences = vec![];
            for j in i * 4..i * 4 + 4 {
                let bone = u16::from_le_bytes([ids[j * 2], ids[j * 2 + 1]]);
                if bone as usize != index && amounts[j] > 0 {
                    influences.push((bone, amounts[j]));
                }
            }
            influences.sort_by_key(|&(_, w)| std::cmp::Reverse(w));
            influences.truncate(3);
            let total = influences.iter().map(|x| x.1 as f32).sum::<f32>();
            let w = (weight * 2.55).round() as u8;
            amounts[i * 4..i * 4 + 4].fill(0);
            for (j, (bone, value)) in std::iter::once((index as u16, w))
                .chain(
                    influences
                        .into_iter()
                        .map(|(b, a)| (b, (a as f32 * (255 - w) as f32 / total).round() as u8)),
                )
                .enumerate()
            {
                let slot = i * 4 + j;
                ids[slot * 2..slot * 2 + 2].copy_from_slice(&bone.to_le_bytes());
                amounts[slot] = value;
            }
        }
    } else {
        if count * bones.len() > 4_000_000 {
            return Err("自動割当の計算量が上限を超えています");
        }
        let mut segments = vec![];
        for b in bones {
            let read = |key: &str| {
                serde_json::from_value::<[f32; 3]>(b[key].clone())
                    .map_err(|_| "ボーン座標が不正です")
            };
            segments.push((read("h")?, read("t")?));
        }
        for i in 0..count {
            let point = xyz(d, i);
            let mut closest = [(f32::INFINITY, 0u16); 4];
            for (bone, (h, t)) in segments.iter().enumerate() {
                let mut dot = 0.;
                let mut len = 0.;
                for a in 0..3 {
                    dot += (point[a] - h[a]) * (t[a] - h[a]);
                    len += (t[a] - h[a]).powi(2);
                }
                let u = (dot / len.max(1e-9)).clamp(0., 1.);
                let dist = (0..3)
                    .map(|a| (point[a] - h[a] - u * (t[a] - h[a])).powi(2))
                    .sum::<f32>();
                let mut item = (dist, bone as u16);
                for slot in &mut closest {
                    if item.0 < slot.0 {
                        std::mem::swap(slot, &mut item)
                    }
                }
            }
            let scores = closest.map(|(d, _)| 1. / d.max(1e-8));
            let sum = scores.iter().sum::<f32>();
            for j in 0..4 {
                let offset = i * 4 + j;
                ids[offset * 2..offset * 2 + 2].copy_from_slice(&closest[j].1.to_le_bytes());
                amounts[offset] = (scores[j] * 255. / sum).round() as u8;
            }
        }
    }
    rig["wc"] = json!(count);
    rig["cw"] = json!(true);
    rig["wb"] = json!(STANDARD.encode(ids));
    rig["ww"] = json!(STANDARD.encode(amounts));
    Ok(())
}
fn store(shape: &Value, key: &str, prefix: &str, default: Value) -> Result<Value> {
    match &shape[key] {
        Value::Null => Ok(default),
        Value::String(s) if s.is_empty() => Ok(default),
        Value::String(s) => unpack(s, prefix)
            .filter(|v| v.is_object())
            .ok_or("未対応の形式です"),
        _ => Err("設定形式が不正です"),
    }
}
fn morph(
    shape: &mut Value,
    name: &str,
    count: usize,
    selection: &[usize],
    delta: [f32; 3],
    delete: bool,
) -> Result<()> {
    if name.is_empty() {
        return Err("シェイプキー名を入力してください");
    }
    let mut data = store(shape, "CustomShapeKeysData", "ISK1:", json!({"v":1,"k":[]}))?;
    let keys = data["k"].as_array_mut().ok_or("シェイプキーが不正です")?;
    if delete {
        let i = keys
            .iter()
            .position(|k| k["n"] == name)
            .ok_or("キーがありません")?;
        keys.remove(i);
    } else {
        if selection.is_empty() || selection.iter().any(|&i| i >= count) {
            return Err("頂点を選択してください");
        }
        let index = keys.iter().position(|k| k["n"] == name).unwrap_or_else(|| {
            keys.push(json!({"n":name,"c":5,"vc":count,"i":"","p":""}));
            keys.len() - 1
        });
        let key = &mut keys[index];
        if key["vc"] != count {
            return Err("頂点数が一致しません");
        }
        let decode = |field: &str| {
            STANDARD
                .decode(key[field].as_str().unwrap_or(""))
                .map_err(|_| "差分が不正です")
        };
        let ids = decode("i")?;
        let values = decode("p")?;
        if ids.len() % 4 != 0 || values.len() != ids.len() * 3 {
            return Err("差分が不正です");
        }
        let mut map = std::collections::BTreeMap::new();
        for (i, xyz) in ids.chunks_exact(4).zip(values.chunks_exact(12)) {
            map.insert(
                u32::from_le_bytes(i.try_into().unwrap()),
                <[u8; 12]>::try_from(xyz).unwrap(),
            );
        }
        let bytes: [u8; 12] = bytemuck::cast(delta.map(f32::to_bits).map(u32::to_le));
        for &i in selection {
            if delta == [0.; 3] {
                map.remove(&(i as u32));
            } else {
                map.insert(i as u32, bytes);
            }
        }
        key["i"] =
            json!(STANDARD.encode(map.keys().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>()));
        key["p"] = json!(STANDARD.encode(map.values().flatten().copied().collect::<Vec<_>>()));
    }
    shape["CustomShapeKeysData"] = if keys.is_empty() {
        json!("")
    } else {
        json!(pack(&data, "ISK1:").ok_or("シェイプキーの容量上限です")?)
    };
    Ok(())
}
fn apply(v: &mut Gallery, id: u64, op: usize, cx: &mut Context<Gallery>) {
    let Some(d) = crate::selected_clip_in_project(v).and_then(|(_, c)| data(c)) else {
        return;
    };
    let state = &v.mesh_ui.mesh.rig;
    let name = state.name.trim().to_owned();
    let index = state.bone;
    let delta = state.delta;
    let pole = state.ik_pole;
    let weight = state.weight.unwrap_or(100.);
    let selected = selection(&v.mesh_ui.mesh, id).to_vec();
    let count = d["p"].as_array().unwrap().len() / 3;
    edit_model(v, id, cx, |c| {
        let shape = model_data_mut(c)?;
        if count == 0 {
            return Err("メッシュが空です");
        }
        if shape["EmbeddedMeshData"].as_str().is_none_or(str::is_empty) {
            embed(shape, &d);
        }
        if op == 6 {
            if shape["CustomRigData"].as_str().is_none_or(str::is_empty) {
                return Err("カスタムリグがありません");
            }
            shape["CustomRigData"] = json!("");
            return Ok(());
        }
        if (4..=5).contains(&op) {
            morph(shape, &name, count, &selected, delta, op == 5)?;
            return properties::edit_list(c, "ShapeKeys", None, |a| {
                if op == 5 {
                    a.retain(|k| k["KeyName"] != name)
                } else if !a.iter().any(|k| k["KeyName"] == name) {
                    a.push(json!({"KeyName":name,"Weight":100.0,"IsEnabled":true}));
                }
                Ok(())
            });
        }
        let mut rig = store(
            shape,
            "CustomRigData",
            "IRG1:",
            json!({"v":1,"b":[],"cs":true}),
        )?;
        if op == 0 {
            if rig["b"].as_array().is_some_and(|b| !b.is_empty()) {
                return Err("既存の骨格は上書きできません");
            }
            rig = humanoid(&d);
        }
        if op == 7 {
            let (root_name, mid_name, end_name) = {
                let bones = rig["b"].as_array().ok_or("骨格がありません")?;
                let tip = bones.get(index).ok_or("終端ボーンを選択してください")?;
                let mid_name = tip["p"].as_str().ok_or("終端ボーンに親がありません")?;
                let mid = bones
                    .iter()
                    .find(|b| b["n"] == mid_name)
                    .ok_or("親ボーンがありません")?;
                let root_name = mid["p"].as_str().ok_or("親ボーンに親がありません")?;
                if !bones.iter().any(|b| b["n"] == root_name) {
                    return Err("ルートボーンがありません");
                }
                (root_name.to_owned(), mid_name.to_owned(), tip["n"].clone())
            };
            let mut iks = rig["ik"].as_array().cloned().unwrap_or_default();
            iks.retain(|ik| ik["tip"] != end_name);
            iks.push(
                json!({"root":root_name,"mid":mid_name,"tip":end_name,"target":delta,"pole":pole}),
            );
            rig["ik"] = json!(iks);
        } else if op == 8 {
            let tip_name = rig["b"]
                .as_array()
                .and_then(|bones| bones.get(index))
                .map(|b| b["n"].clone());
            if let Some(iks) = rig["ik"].as_array_mut() {
                iks.retain(|ik| Some(ik["tip"].clone()) != tip_name);
            }
        } else if op == 3 {
            let bones = rig["b"].as_array_mut().ok_or("骨格がありません")?;
            if name.is_empty() || bones.iter().any(|b| b["n"] == name) {
                return Err("未使用のボーン名を入力してください");
            }
            let parent = bones.get(index);
            let head = parent.map_or(json!([0., 0., 0.]), |b| b["t"].clone());
            let mut tail: [f32; 3] =
                serde_json::from_value(head.clone()).map_err(|_| "始点が不正です")?;
            let offset = if delta == [0.; 3] {
                [0., 10., 0.]
            } else {
                delta
            };
            for a in 0..3 {
                tail[a] += offset[a];
            }
            bones.push(
                json!({"n":name,"p":parent.map(|b|&b["n"]),"h":head,"t":tail,"vis":true,"mv":true}),
            );
        } else {
            weights(
                &mut rig,
                &d,
                (op == 2).then_some((index, &selected[..], weight)),
            )?;
        }
        shape["CustomRigData"] = json!(pack(&rig, "IRG1:").ok_or("リグの容量上限です")?);
        Ok(())
    });
}
#[test]
fn skin_and_morph_indices_survive_updates() {
    let d = json!({"p":[-1.,1.,0.,1.,1.,0.,0.,0.,0.]});
    let mut r = humanoid(&d);
    weights(&mut r, &d, None).unwrap();
    weights(&mut r, &d, Some((4, &[2], 100.))).unwrap();
    let w = STANDARD.decode(r["ww"].as_str().unwrap()).unwrap();
    assert_eq!(&w[8..], &[255, 0, 0, 0]);
    let mut s = json!({});
    morph(&mut s, "a", 3, &[1], [1., 0., 0.], false).unwrap();
    morph(&mut s, "a", 3, &[0], [0., 2., 0.], false).unwrap();
    let key = &unpack(s["CustomShapeKeysData"].as_str().unwrap(), "ISK1:").unwrap()["k"][0];
    let xyz = STANDARD.decode(key["p"].as_str().unwrap()).unwrap();
    assert_eq!(&xyz[4..8], &2f32.to_le_bytes());
    assert_eq!(&xyz[12..16], &1f32.to_le_bytes());
}
pub(super) fn panel(v: &Gallery, c: &Clip, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let id = c.id;
    let state = &v.mesh_ui.mesh.rig;
    let mut panel = div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child("骨格・シェイプキー（静的メッシュ）");
    let button = |op: usize, label: &'static str| {
        action(("rig-action", op), label, p, cx, move |v, _, cx| {
            apply(v, id, op, cx)
        })
    };
    panel = panel.child(
        div()
            .flex()
            .gap(px(3.))
            .child(button(0, "人型リグ生成"))
            .child(button(1, "自動ウェイト"))
            .when(
                model_data(c)
                    .is_some_and(|s| s["CustomRigData"].as_str().is_some_and(|s| !s.is_empty())),
                |r| r.child(button(6, "リグ解除")),
            ),
    );
    if let Some(controls) = crate::gpu_preview::rig_controls(c) {
        let mut row = div().flex().flex_wrap().gap(px(2.));
        for (i, n) in controls[0].iter().enumerate().take(128) {
            row = row.child(action_button(
                ("rig-bone", i),
                n.clone(),
                "割当先・親ボーン",
                p,
                true,
                state.bone == i,
                cx,
                move |v, _, cx| {
                    v.mesh_ui.mesh.rig.bone = i;
                    cx.notify()
                },
            ));
        }
        panel = panel.child(row);
        let mut keys = div().flex().flex_wrap().gap(px(2.));
        for (i, n) in controls[1].iter().enumerate().take(128) {
            let name = n.clone();
            keys = keys.child(action(
                ("rig-key", i),
                name.clone(),
                p,
                cx,
                move |v, _, cx| {
                    v.mesh_ui.mesh.rig.name = name.clone();
                    cx.notify()
                },
            ));
        }
        panel = panel.child(keys);
    }
    panel = panel.child(
        div()
            .flex()
            .gap(px(3.))
            .child("ウェイト %")
            .child(field(
                v,
                "rig-weight",
                state.weight.unwrap_or(100.).to_string(),
                p,
                cx,
                |v, t, _| {
                    v.mesh_ui.mesh.rig.weight = Some(
                        crate::input_number(t)
                            .filter(|n| (0. ..=100.).contains(n))
                            .ok_or("0～100を指定してください")?,
                    );
                    Ok(())
                },
            ))
            .child(button(2, "選択頂点へ")),
    );
    panel = panel.child(
        div()
            .flex()
            .gap(px(3.))
            .child("名前")
            .child(field(
                v,
                "rig-new-name",
                state.name.clone(),
                p,
                cx,
                |v, t, _| {
                    v.mesh_ui.mesh.rig.name = t.to_owned();
                    Ok(())
                },
            ))
            .child(button(3, "子ボーン追加")),
    );
    let mut row = div().flex().gap(px(3.)).flex_wrap();
    for (i, label) in ["ΔX", "ΔY", "ΔZ"].into_iter().enumerate() {
        row = row.child(label).child(field(
            v,
            ("rig-delta", i),
            state.delta[i].to_string(),
            p,
            cx,
            move |v, t, _| {
                v.mesh_ui.mesh.rig.delta[i] = crate::input_number(t).ok_or("数値が必要です")?;
                Ok(())
            },
        ));
    }
    row = row.child("IK 保存時は ΔX・ΔY・ΔZ を目標座標として使用");
    let mut pole_row = div().flex().gap(px(3.)).flex_wrap();
    for (i, label) in ["Pole X", "Pole Y", "Pole Z"].into_iter().enumerate() {
        pole_row = pole_row.child(label).child(field(
            v,
            ("rig-pole", i),
            state.ik_pole[i].to_string(),
            p,
            cx,
            move |v, t, _| {
                v.mesh_ui.mesh.rig.ik_pole[i] = crate::input_number(t).ok_or("数値が必要です")?;
                Ok(())
            },
        ));
    }
    panel
        .child(row)
        .child(pole_row)
        .child(
            div()
                .flex()
                .gap(px(3.))
                .child(button(7, "選択ボーンをIK終端として保存"))
                .child(button(8, "選択ボーンのIK解除")),
        )
        .child(
            div()
                .flex()
                .gap(px(3.))
                .child(button(4, "選択頂点の差分を保存"))
                .child(button(5, "キー削除")),
        )
}
