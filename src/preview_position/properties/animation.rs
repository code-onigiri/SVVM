use super::*;
use crate::gpu_preview::pose_keys;
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Pose(RefCell<(String, Option<Value>)>);

fn timeline(raw: &str) -> Option<Value> {
    if raw.is_empty() {
        return Some(json!({"v":1,"b":[],"k":[]}));
    }
    let data = pose_keys::decode(raw)?;
    data["k"].as_array()?;
    Some(data)
}
fn update_pose(
    shape: &mut Value,
    name: &str,
    frame: u64,
    change: Option<(usize, f32)>,
) -> Result<()> {
    let raw = match &shape["BonePoseTimelineData"] {
        Value::Null => "",
        Value::String(s) => s.as_str(),
        _ => return Err("ポーズ形式が未対応です"),
    };
    let mut data = timeline(raw).ok_or("ポーズを読み込めません")?;
    let keys = data["k"].as_array_mut().unwrap();
    let index = keys
        .iter()
        .position(|k| k["f"].as_f64() == Some(frame as f64));
    if let Some((axis, value)) = change {
        let i = index.unwrap_or_else(|| {
            keys.push(json!({"f":frame,"b":[]}));
            keys.len() - 1
        });
        let bones = list(&mut keys[i], "b")?;
        let j = if let Some(j) = bones.iter().position(|b| b["n"] == name) {
            j
        } else {
            bones
                .push(pose_keys::sample_key(raw, name, frame).ok_or("補間ポーズを取得できません")?);
            bones.len() - 1
        };
        if axis < 6 {
            let mut values = pose_keys::components(&bones[j]).ok_or("ボーンを指定してください")?;
            values[axis] = value;
            pose_keys::set_components(&mut bones[j], values);
        }
    } else if let Some(i) = index {
        let bones = list(&mut keys[i], "b")?;
        bones.retain(|b| b["n"] != name);
        if bones.is_empty() {
            keys.remove(i);
        }
    } else {
        return Err("このフレームにキーはありません");
    }
    shape["BonePoseTimelineData"] =
        json!(pose_keys::encode(&data).ok_or("ポーズのデータ量が上限を超えています")?);
    Ok(())
}
fn jump(v: &mut Gallery, start: u64, frame: u64, w: &mut Window, cx: &mut Context<Gallery>) {
    crate::set_playhead(v, start.saturating_add(frame), cx);
    crate::reveal_playhead(v, w);
    cx.notify();
}
pub(super) fn bone(
    v: &Gallery,
    id: u64,
    name: &str,
    p: Palette,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let Some((_, c)) = crate::selected_clip_in_project(v) else {
        return column();
    };
    let raw = model_data(c)
        .and_then(|s| s["BonePoseTimelineData"].as_str())
        .unwrap_or("");
    let mut cache = v.mesh_ui.props.pose.0.borrow_mut();
    if cache.0 != raw || (raw.is_empty() && cache.1.is_none()) {
        *cache = (raw.to_owned(), timeline(raw));
    }
    let Some(data) = cache.1.as_ref() else {
        return column().child("ポーズの形式が未対応です");
    };
    let start = c.start_frame;
    let frame = v
        .project
        .current_frame
        .saturating_sub(start)
        .min(c.duration_frames.saturating_sub(1));
    let mut prev = None;
    let mut next = None;
    let mut current = None;
    for k in data["k"].as_array().unwrap() {
        let Some(f) = k["f"].as_u64() else { continue };
        let Some(b) = k["b"]
            .as_array()
            .and_then(|a| a.iter().find(|b| b["n"] == name))
        else {
            continue;
        };
        if f == frame {
            current = pose_keys::components(b)
        } else if f < frame {
            prev = prev.max(Some(f))
        } else if next.is_none_or(|n| f < n) {
            next = Some(f)
        }
    }
    let mut bar = line().child(format!("ポーズ {frame}F"));
    for (i, target) in [prev, next].into_iter().enumerate() {
        if let Some(f) = target {
            bar = bar.child(action(
                ("pose-jump", i),
                if i == 0 { "前へ" } else { "次へ" },
                p,
                cx,
                move |v, w, cx| jump(v, start, f, w, cx),
            ));
        }
    }
    let bone = name.to_owned();
    bar = bar.child(action(
        "pose-toggle",
        if current.is_some() {
            "キー削除"
        } else {
            "キー追加"
        },
        p,
        cx,
        move |v, _, cx| {
            edit_model(v, id, cx, |c| {
                update_pose(
                    model_data_mut(c)?,
                    &bone,
                    frame,
                    current.is_none().then_some((6, 0.)),
                )
            });
        },
    ));
    let mut panel = column().child(bar);
    if let Some(values) = current {
        for (i, label) in [
            "キー位置 X",
            "キー位置 Y",
            "キー位置 Z",
            "キー回転 X",
            "キー回転 Y",
            "キー回転 Z",
        ]
        .into_iter()
        .enumerate()
        {
            let bone = name.to_owned();
            panel = panel.child(line().child(label).child(field(
                v,
                ("pose-axis", i),
                format!("{:.4}", values[i]),
                p,
                cx,
                move |v, t, cx| {
                    let value = crate::input_number(t).ok_or("数値を入力してください")?;
                    edit_model(v, id, cx, |c| {
                        update_pose(model_data_mut(c)?, &bone, frame, Some((i, value)))
                    })
                    .then_some(())
                    .ok_or(v.status)
                },
            )));
        }
    }
    panel
}
fn curve([x, y, u, v]: [f32; 4]) -> Value {
    json!({"IsQuadratic":false,"Points":[{"Point":{"X":0,"Y":0},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":x,"Y":y}},{"Point":{"X":1,"Y":1},"ControlPoint1":{"X":u-1.,"Y":v-1.},"ControlPoint2":{"X":0,"Y":0}}]})
}
fn change_number(k: &mut Value, key: &str, op: impl Fn(f64) -> f64) -> Result<()> {
    let apply = |v: &mut Value| -> Result<()> {
        let n = op(v.as_f64().ok_or("カメラキーの数値が不正です")?);
        if !n.is_finite() {
            return Err("数値の上限を超えています");
        }
        *v = if key == "Frame" {
            json!(n.round().clamp(0., 1_000_000.) as u64)
        } else {
            json!(n)
        };
        Ok(())
    };
    if let Some(values) = k
        .get_mut(key)
        .and_then(|v| v.get_mut("Values"))
        .and_then(Value::as_array_mut)
    {
        for v in values {
            apply(v.get_mut("Value").ok_or("キーが不正です")?)?;
        }
    } else {
        if k[key].is_null() {
            k[key] = json!(0.)
        }
        apply(&mut k[key])?;
    }
    Ok(())
}
pub(super) fn duplicate_key(k: &mut Value) -> Result<()> {
    change_number(k, "Frame", |n| n + 30.)
}
fn reverse(keys: &mut Vec<Value>, round_trip: bool) -> Result<()> {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in keys.iter() {
        if !k.is_object() {
            return Err("キー形式が不正です");
        }
        let f = crate::gpu_preview::mesh_parameter(k, "Frame", 0., 0, 1)
            .map_err(|_| "フレームが不正です")? as f64;
        lo = lo.min(f);
        hi = hi.max(f);
    }
    let end = if round_trip { 2. * hi } else { hi + lo };
    let flip = |k: &mut Value| -> Result<()> {
        change_number(k, "Frame", |n| end - n)?;
        change_number(k, "TangentAngleH", |n| n + 180.)?;
        change_number(k, "TangentAngleV", |n| -n)?;
        let map = k.as_object_mut().ok_or("キー形式が不正です")?;
        let a = map.remove("TangentLengthIn");
        if let Some(b) = map.remove("TangentLengthOut") {
            map.insert("TangentLengthIn".into(), b);
        }
        if let Some(a) = a {
            map.insert("TangentLengthOut".into(), a);
        }
        Ok(())
    };
    if round_trip {
        for i in (0..keys.len().saturating_sub(1)).rev() {
            let mut k = keys[i].clone();
            flip(&mut k)?;
            keys.push(k);
        }
    } else {
        keys.reverse();
        for k in keys {
            flip(k)?;
        }
    }
    Ok(())
}
pub(super) fn camera(
    v: &Gallery,
    c: &Clip,
    i: usize,
    e: &Value,
    p: Palette,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let id = c.id;
    let start = c.start_frame;
    let keys = e["Keyframes"].as_array().map_or(&[][..], Vec::as_slice);
    let selected = v.mesh_ui.props.row[0].min(keys.len().saturating_sub(1));
    let mut panel = column();
    let mut bar = line().flex_wrap();
    for (j, k) in keys.iter().enumerate() {
        if let Ok(value) = crate::gpu_preview::mesh_parameter(
            k,
            "Frame",
            0.,
            v.project.current_frame.saturating_sub(start),
            c.duration_frames,
        ) {
            let frame = value.round() as u64;
            bar = bar.child(action_button(
                ("camera-key", j),
                format!("{frame}F"),
                "キーへ移動",
                p,
                true,
                j == selected,
                cx,
                move |v, w, cx| {
                    v.mesh_ui.props.row[0] = j;
                    jump(v, start, frame, w, cx)
                },
            ))
        }
    }
    if !keys.is_empty() {
        panel = panel.child(bar);
    }
    if keys.len() > 1 {
        let n = keys.len();
        panel = panel.child(line().children([false, true].into_iter().map(|looping| {
            action(
                ("camera-direction", looping as usize),
                if looping {
                    "往復を追加"
                } else {
                    "軌道を反転"
                },
                p,
                cx,
                move |v, _, cx| {
                    if edit_model(v, id, cx, |c| {
                        edit_list(c, "Keyframes", Some(i), |a| reverse(a, looping))
                    }) {
                        v.mesh_ui.props.row[0] = if looping { 2 * n - 2 } else { n - 1 - selected };
                    }
                },
            )
        })));
    }
    let (target, key, obj) = if e["TimeControl"] == 4 || e["TimeControl"] == "TimeBezier" {
        (Target::Effect(i), "TimeBezier", e)
    } else if (e["TimeControl"] == 8 || e["TimeControl"] == "SegmentBezier") && !keys.is_empty() {
        (
            Target::Entry("Keyframes", selected, Some(i)),
            "SegmentTimeBezier",
            &keys[selected],
        )
    } else {
        return panel;
    };
    let mut presets = line().flex_wrap().child(if key == "TimeBezier" {
        "全体"
    } else {
        "選択区間"
    });
    for (j, (label, points)) in [
        ("直線", [0., 0., 1., 1.]),
        ("加速", [0.42, 0., 1., 1.]),
        ("減速", [0., 0., 0.58, 1.]),
        ("緩急", [0.42, 0., 0.58, 1.]),
    ]
    .into_iter()
    .enumerate()
    {
        presets = presets.child(action(
            ("camera-curve", j),
            label,
            p,
            cx,
            move |v, _, cx| {
                edit_model(v, id, cx, |c| assign(c, target, key, curve(points), None));
            },
        ));
    }
    panel = panel.child(presets);
    for (j, point) in obj[key]["Points"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        for (h, handle) in ["Point", "ControlPoint1", "ControlPoint2"]
            .into_iter()
            .enumerate()
        {
            if !point[handle].is_object() {
                continue;
            }
            let mut row = line().child(format!("{} {}", j + 1, ["点", "入", "出"][h]));
            for (a, axis) in ["X", "Y"].into_iter().enumerate() {
                row = row.child(axis).child(field(
                    v,
                    ("camera-xy", j * 6 + h * 2 + a),
                    point[handle][axis].to_string(),
                    p,
                    cx,
                    move |v, t, cx| {
                        let value = crate::input_number(t).ok_or("数値を入力してください")?;
                        edit_model(v, id, cx, |c| {
                            target.edit(c, |o| {
                                let point =
                                    o[key]["Points"].get_mut(j).ok_or("制御点がありません")?;
                                point[handle][axis] = json!(value);
                                Ok(())
                            })
                        })
                        .then_some(())
                        .ok_or(v.status)
                    },
                ));
            }
            panel = panel.child(row);
        }
    }
    panel
}
pub(super) fn lattice(
    v: &Gallery,
    id: u64,
    i: usize,
    e: &Value,
    p: Palette,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let [x, y, z] = ["CountX", "CountY", "CountZ"].map(|k| {
        e[k].as_u64()
            .unwrap_or(2)
            .clamp(if k == "CountZ" { 1 } else { 2 }, 6) as usize
    });
    let mut panel = column();
    for layer in 0..z {
        let mut block = column().child(format!("格子 Z {}", layer + 1));
        for r in 0..y {
            let mut row = line();
            for col in 0..x {
                let index = (layer * y + r) * x + col;
                row = row.child(action_button(
                    ("lattice", index),
                    format!("{}", index + 1),
                    "格子点を選択",
                    p,
                    true,
                    v.mesh_ui.props.row[0] == index,
                    cx,
                    move |v, _, cx| {
                        let ready = crate::selected_clip_in_project(v)
                            .and_then(|(_, c)| c.ymmp_opaque.as_ref()?.effects.get(i))
                            .is_some_and(|fx| fx.value["Points"].get(index).is_some());
                        if ready
                            || edit_model(v, id, cx, |c| {
                                edit_list(c, "Points", Some(i), |a| {
                                    a.resize_with(x * y * z, || json!({"X":0.,"Y":0.,"Z":0.}));
                                    Ok(())
                                })
                            })
                        {
                            v.mesh_ui.props.row[0] = index;
                            cx.notify()
                        }
                    },
                ));
            }
            block = block.child(row);
        }
        panel = panel.child(block);
    }
    panel.child(action(
        "lattice-reset",
        "全格子点をリセット",
        p,
        cx,
        move |v, _, cx| {
            edit_model(v, id, cx, |c| {
                assign(
                    c,
                    Target::Effect(i),
                    "Points",
                    json!(vec![json!({"X":0.,"Y":0.,"Z":0.}); x * y * z]),
                    None,
                )
            });
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_return_preserves_key_metadata_and_swaps_handles() {
        let mut a = vec![
            json!({"Frame":{"Values":[{"Value":10}]},"TangentLengthOut":42,"Future":true}),
            json!({"Frame":40}),
        ];
        reverse(&mut a, true).unwrap();
        assert_eq!(a[2]["Frame"]["Values"][0]["Value"], 70);
        assert_eq!(a[2]["TangentLengthIn"], 42);
        assert_eq!(a[2]["Future"], true);
        assert_eq!(a[0]["TangentLengthOut"], 42);
        reverse(&mut a, false).unwrap();
        assert_eq!(a[0]["Frame"]["Values"][0]["Value"], 10);
    }
    #[test]
    fn pose_keys_are_independent_and_rotations_round_trip() {
        let mut s = json!({});
        update_pose(&mut s, "腕", 5, Some((4, 40.))).unwrap();
        update_pose(&mut s, "指", 5, Some((1, -3.))).unwrap();
        update_pose(&mut s, "指", 5, None).unwrap();
        let data = timeline(s["BonePoseTimelineData"].as_str().unwrap()).unwrap();
        let bones = data["k"][0]["b"].as_array().unwrap();
        assert_eq!(bones.len(), 1);
        assert_eq!(bones[0]["n"], "腕");
        assert!((pose_keys::components(&bones[0]).unwrap()[4] - 40.).abs() < 0.001);
        update_pose(&mut s, "腕", 15, Some((0, 12.))).unwrap();
        update_pose(&mut s, "腕", 10, Some((6, 0.))).unwrap();
        let mid =
            pose_keys::sample_key(s["BonePoseTimelineData"].as_str().unwrap(), "腕", 10).unwrap();
        assert_eq!(mid["p"][0], json!(6.0));
        let mut invalid = json!({"BonePoseTimelineData":"IPK2:future"});
        assert!(update_pose(&mut invalid, "腕", 0, None).is_err());
        assert_eq!(invalid["BonePoseTimelineData"], "IPK2:future");
    }
}
