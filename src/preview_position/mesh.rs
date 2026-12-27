use super::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;
mod rig;
#[derive(Default)]
pub(super) struct State {
    mode: usize,
    selection: Vec<usize>,
    owner: Option<u64>,
    depth: f32,
    angle: f32,
    material: usize,
    rig: rig::State,
    cache: RefCell<Option<(u64, String, Rc<Value>)>>,
}
fn data(c: &Clip) -> Option<Value> {
    let d = crate::gpu_preview::editable_mesh(c).ok()?;
    let p = d["p"].as_array()?;
    let f = d["f"].as_array()?;
    if p.len() % 3 != 0
        || p.len() > 150000
        || !p.iter().all(Value::is_number)
        || f.len() > 50000
        || f.iter().any(|a| {
            a.as_array().is_none_or(|f| {
                f.len() < 3
                    || f.iter()
                        .any(|x| x.as_u64().is_none_or(|i| i >= p.len() as u64 / 3))
            })
        })
    {
        return None;
    }
    Some(d)
}
fn cached_data(c: &Clip, state: &State) -> Option<Rc<Value>> {
    let shape = model_data(c)?;
    let Some(key) = shape["EmbeddedMeshData"].as_str().filter(|s| !s.is_empty()) else {
        return data(c).map(Rc::new);
    };
    if let Some((id, old_key, value)) = state.cache.borrow().as_ref() {
        if *id == c.id && *old_key == key {
            return Some(value.clone());
        }
    }
    let value = Rc::new(data(c)?);
    *state.cache.borrow_mut() = Some((c.id, key.to_owned(), value.clone()));
    Some(value)
}
fn face(d: &Value, i: usize) -> Vec<usize> {
    d["f"][i]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_u64().map(|i| i as usize))
        .collect()
}
fn selected_faces(d: &Value, s: &[usize]) -> Vec<usize> {
    let s: std::collections::HashSet<_> = s.iter().copied().collect();
    (0..d["f"].as_array().unwrap().len())
        .filter(|&i| face(d, i).iter().all(|j| s.contains(j)))
        .collect()
}
fn xyz(d: &Value, i: usize) -> [f32; 3] {
    std::array::from_fn(|j| d["p"][i * 3 + j].as_f64().unwrap_or_default() as f32)
}
fn set_axis(d: &mut Value, ids: &[usize], axis: usize, value: f32, base: f32) {
    let count = d["p"].as_array().map_or(0, |p| p.len() / 3);
    for &i in ids {
        if i < count {
            let coordinate = if i == ids[0] {
                value
            } else {
                xyz(d, i)[axis] + (value - base)
            };
            d["p"][i * 3 + axis] = json!(coordinate);
        }
    }
}
fn point_add(d: &mut Value, p: [f32; 3]) -> usize {
    let a = d["p"].as_array_mut().unwrap();
    let id = a.len() / 3;
    a.extend(p.map(Value::from));
    id
}
fn attribute(d: &mut Value, key: &str, i: usize, val: Value) {
    if !d[key].is_array() {
        d[key] = json!([])
    }
    let a = d[key].as_array_mut().unwrap();
    if a.len() <= i {
        a.resize(
            i + 1,
            if matches!(key, "fu" | "fn") {
                Value::Null
            } else {
                json!(0)
            },
        )
    }
    a[i] = val;
}
fn modify(
    d: &mut Value,
    s: &mut Vec<usize>,
    op: &str,
    depth: f32,
    material: usize,
) -> Result<(), &'static str> {
    s.retain(|&i| i < d["p"].as_array().unwrap().len() / 3);
    if s.is_empty() && op != "add" {
        return Err("頂点・辺・面を選択してください");
    }
    s.sort_unstable();
    s.dedup();
    let vertex_count = d["p"].as_array().unwrap().len() / 3;
    let face_count = d["f"].as_array().unwrap().len();
    let faces = selected_faces(d, s);
    match op {
        "add" if vertex_count < 50_000 => *s = vec![point_add(d, [0., 0., 0.])],
        "add" => return Err("頂点数の上限です"),
        "f" if s.len() >= 3 && face_count < 50_000 => d["f"].as_array_mut().unwrap().push(json!(s)),
        "f" if face_count >= 50_000 => return Err("面数の上限です"),
        "f" => return Err("面には3つ以上の異なる頂点が必要です"),
        "e" if vertex_count.saturating_add(s.len()) > 50_000
            || face_count.saturating_add(s.len() + usize::from(s.len() >= 3)) > 50_000 =>
        {
            return Err("押出後のメッシュが上限を超えます");
        }
        "e" => {
            let mut new = vec![];
            for &i in s.iter() {
                let mut p = xyz(d, i);
                p[2] += if depth == 0. { 10. } else { depth };
                new.push(point_add(d, p));
            }
            let f = d["f"].as_array_mut().unwrap();
            if s.len() >= 3 {
                f.push(json!(new))
            }
            if s.len() >= 2 {
                for i in 0..if s.len() == 2 { 1 } else { s.len() } {
                    let j = (i + 1) % s.len();
                    f.push(json!([s[i], s[j], new[j], new[i]]));
                }
            }
            *s = new;
        }
        "x" | "delete" => {
            let mut remove = faces;
            let vertices = remove.is_empty();
            let ids: std::collections::HashSet<_> = s.iter().copied().collect();
            if vertices {
                remove = (0..d["f"].as_array().unwrap().len())
                    .filter(|&i| face(d, i).iter().any(|j| ids.contains(j)))
                    .collect()
            }
            if remove.len() == d["f"].as_array().unwrap().len() {
                return Err("最後の面は削除できません");
            }
            for key in ["f", "fm", "fp", "fu", "fn"] {
                if let Some(a) = d[key].as_array_mut() {
                    for &i in remove.iter().rev() {
                        if i < a.len() {
                            a.remove(i);
                        }
                    }
                }
            }
            if vertices {
                let mut next = 0;
                let remap: Vec<_> = (0..d["p"].as_array().unwrap().len() / 3)
                    .map(|i| {
                        let j = next;
                        if !ids.contains(&i) {
                            next += 1;
                        }
                        j
                    })
                    .collect();
                for (k, stride) in [("p", 3), ("u", 2)] {
                    if let Some(values) = d[k].as_array_mut() {
                        let mut i = 0;
                        values.retain(|_| {
                            let keep = !ids.contains(&(i / stride));
                            i += 1;
                            keep
                        });
                    }
                }
                for f in d["f"].as_array_mut().unwrap() {
                    for v in f.as_array_mut().unwrap() {
                        *v = json!(remap[v.as_u64().unwrap() as usize])
                    }
                }
            }
            s.clear();
        }
        "flip" if !faces.is_empty() => {
            for i in faces {
                d["f"][i].as_array_mut().unwrap().reverse();
                if let Some(uv) = d["fu"].get_mut(i).and_then(Value::as_array_mut) {
                    uv.reverse();
                    for pair in uv.chunks_exact_mut(2) {
                        pair.swap(0, 1)
                    }
                }
                if let Some(n) = d["fn"].get_mut(i) {
                    *n = Value::Null
                }
            }
        }
        "part" if !faces.is_empty() => {
            if !d["pt"].is_array() {
                d["pt"] = json!(["Body"])
            }
            let pt = d["pt"].as_array_mut().unwrap();
            let index = pt.len();
            pt.push(json!(format!("Part {}", index + 1)));
            for i in faces {
                attribute(d, "fp", i, json!(index))
            }
        }
        "assign" if !faces.is_empty() => {
            for i in faces {
                attribute(d, "fm", i, json!(material))
            }
        }
        "flat" | "smooth" => {
            let mut normals = vec![[0f32; 3]; d["p"].as_array().unwrap().len() / 3];
            let count = d["f"].as_array().unwrap().len();
            for i in 0..count {
                let f = face(d, i);
                let [a, b, c] = [0, 1, 2].map(|j| xyz(d, f[j]));
                for id in f {
                    for j in 0..3 {
                        let u = (j + 1) % 3;
                        let v = (j + 2) % 3;
                        normals[id][j] +=
                            (b[u] - a[u]) * (c[v] - a[v]) - (b[v] - a[v]) * (c[u] - a[u]);
                    }
                }
            }
            for i in faces {
                let val = if op == "flat" {
                    Value::Null
                } else {
                    json!(
                        face(d, i)
                            .iter()
                            .flat_map(|&id| normals[id])
                            .collect::<Vec<_>>()
                    )
                };
                attribute(d, "fn", i, val)
            }
        }
        _ => return Err("面に必要な頂点を選択してください"),
    }
    Ok(())
}
fn embed(shape: &mut Value, d: &Value) {
    if shape["EmbeddedMeshData"].as_str().is_none_or(str::is_empty) {
        shape["NormalizeSize"] = json!(false);
        shape["UnitScale"] = json!(1.0);
        shape["GroundToOrigin"] = json!(false);
    }
    shape["EmbeddedMeshData"] = json!(format!("IMSH1:{d}"));
}
fn save(v: &mut Gallery, id: u64, d: &Value, cx: &mut Context<Gallery>) -> bool {
    edit_model(v, id, cx, |c| {
        embed(model_data_mut(c)?, d);
        Ok(())
    })
}
pub(super) fn key(v: &mut Gallery, key: &str, shift: bool, cx: &mut Context<Gallery>) -> bool {
    let Some((_, c)) = crate::selected_clip_in_project(v) else {
        return false;
    };
    let id = c.id;
    if matches!(key, "1" | "2" | "3") {
        v.mesh_ui.mesh.mode = key.parse::<usize>().unwrap() - 1;
        cx.notify();
        return true;
    }
    if !matches!(
        key,
        "e" | "f"
            | "x"
            | "delete"
            | "part"
            | "flip"
            | "assign"
            | "flat"
            | "smooth"
            | "add"
            | "a"
            | "escape"
    ) {
        return false;
    }
    if (matches!(key, "e" | "x" | "delete" | "add") || key == "a" && shift)
        && model_data(c).is_some_and(|shape| {
            ["CustomRigData", "CustomShapeKeysData"]
                .iter()
                .any(|k| shape[*k].as_str().is_some_and(|s| !s.is_empty()))
        })
    {
        v.status = "リグ・シェイプキー付きメッシュの頂点数は変更できません";
        cx.notify();
        return true;
    }
    let Some(d) = cached_data(c, &v.mesh_ui.mesh) else {
        return true;
    };
    let state = &mut v.mesh_ui.mesh;
    if state.owner != Some(id) {
        state.owner = Some(id);
        state.selection.clear()
    }
    if key == "escape" {
        if state.selection.is_empty() {
            return false;
        }
        state.selection.clear();
        cx.notify();
        return true;
    }
    if key == "a" && !shift {
        state.selection = (0..d["p"].as_array().unwrap().len() / 3).collect();
        cx.notify();
        return true;
    }
    let mut s = state.selection.clone();
    if matches!(key, "e" | "f") && s.len() > 256 {
        v.status = "同時に編集できる頂点は256個までです";
        cx.notify();
        return true;
    }
    let mut d = Rc::unwrap_or_clone(d);
    match modify(
        &mut d,
        &mut s,
        if key == "a" { "add" } else { key },
        state.depth,
        state.material,
    ) {
        Ok(()) => {
            if save(v, id, &d, cx) {
                v.mesh_ui.mesh.selection = s;
            }
        }
        Err(e) => v.status = e,
    }
    cx.notify();
    true
}
fn obj(d: &Value) -> String {
    let mut s = String::new();
    for i in 0..d["p"].as_array().unwrap().len() / 3 {
        let [x, y, z] = xyz(d, i);
        let _ = writeln!(s, "v {x} {y} {z}");
    }
    for i in 0..d["f"].as_array().unwrap().len() {
        s.push('f');
        for j in face(d, i) {
            let _ = write!(s, " {}", j + 1);
        }
        s.push('\n')
    }
    s
}
fn export(v: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(d) = crate::selected_clip_in_project(v).and_then(|(_, c)| data(c)) else {
        return;
    };
    let rx = cx.prompt_for_new_path(std::path::Path::new("."), Some("model.obj"));
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(path))) = rx.await else { return };
        let result = cx
            .background_executor()
            .spawn(async move { std::fs::write(path, obj(&d)) })
            .await;
        let _ = this.update(cx, |v, cx| {
            v.status = if result.is_ok() {
                "OBJを保存しました"
            } else {
                "OBJを保存できません"
            };
            cx.notify()
        });
    })
    .detach();
}
fn selection(state: &State, id: u64) -> &[usize] {
    if state.owner == Some(id) {
        &state.selection
    } else {
        &[]
    }
}
pub(super) fn panel(v: &Gallery, c: &Clip, p: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let mut root = div().flex().flex_col().gap(px(4.));
    let state = &v.mesh_ui.mesh;
    let Some(d) = cached_data(c, state) else {
        return root.child("プレビューに表示中のメッシュを選択してください（5万面まで）");
    };
    let id = c.id;
    let s = selection(state, id);
    root = root
        .child(format!(
            "頂点 {}　面 {}　選択 {}",
            d["p"].as_array().unwrap().len() / 3,
            d["f"].as_array().unwrap().len(),
            s.len()
        ))
        .child("編集すると静的メッシュに変換します。Shiftで複数選択");
    let mut row = div().flex().flex_wrap().gap(px(3.));
    for (i, (k, name)) in [
        ("1", "頂点 1"),
        ("2", "辺 2"),
        ("3", "面 3"),
        ("a", "全選択"),
        ("add", "頂点追加"),
        ("e", "押出 E"),
        ("f", "面張 F"),
        ("x", "削除 X"),
        ("flip", "法線反転"),
        ("smooth", "滑らか"),
        ("flat", "平坦"),
        ("part", "パーツ化"),
        ("assign", "材質割当"),
    ]
    .into_iter()
    .enumerate()
    {
        row = row.child(action_button(
            ("mesh-op", i),
            name,
            name,
            p,
            true,
            i == state.mode,
            cx,
            move |v, _, cx| {
                key(v, k, false, cx);
            },
        ));
    }
    root = root
        .child(row.child(action("obj-save", "OBJ保存", p, cx, |v, _, cx| {
            export(v, cx)
        })))
        .child(
            div()
                .flex()
                .gap(px(3.))
                .child("押出 Z")
                .child(field(
                    v,
                    "extrude-z",
                    if state.depth == 0. {
                        "10".into()
                    } else {
                        state.depth.to_string()
                    },
                    p,
                    cx,
                    |v, t, _| {
                        v.mesh_ui.mesh.depth = crate::input_number(t).ok_or("数値が必要です")?;
                        Ok(())
                    },
                ))
                .child("表示角")
                .child(field(
                    v,
                    "mesh-angle",
                    state.angle.to_string(),
                    p,
                    cx,
                    |v, t, _| {
                        v.mesh_ui.mesh.angle =
                            crate::input_number(t).ok_or("角度を指定してください")?;
                        Ok(())
                    },
                )),
        );
    if let Some(&index) = s
        .first()
        .filter(|&&i| i < d["p"].as_array().unwrap().len() / 3)
    {
        for (axis, label) in ["X", "Y", "Z"].into_iter().enumerate() {
            let base = xyz(&d, index)[axis];
            root = root.child(div().flex().gap(px(6.)).child(label).child(field(
                v,
                ("mesh-xyz", axis),
                base.to_string(),
                p,
                cx,
                move |v, t, cx| {
                    let value = crate::input_number(t).ok_or("数値を指定してください")?;
                    let mut d = crate::selected_clip_in_project(v)
                        .and_then(|(_, c)| data(c))
                        .ok_or("メッシュがありません")?;
                    if !value.is_finite() {
                        return Err("有限の数値を指定してください");
                    }
                    let selected = selection(&v.mesh_ui.mesh, id).to_vec();
                    set_axis(&mut d, &selected, axis, value, base);
                    save(v, id, &d, cx);
                    Ok(())
                },
            )));
        }
    }
    let mut slots = div().flex().flex_wrap().gap(px(3.));
    for (i, m) in d["m"].as_array().into_iter().flatten().enumerate() {
        slots = slots.child(action_button(
            ("mesh-slot", i),
            m["n"].as_str().unwrap_or("Material").to_owned(),
            "アクティブ材質",
            p,
            true,
            state.material == i,
            cx,
            move |v, _, cx| {
                v.mesh_ui.mesh.material = i;
                cx.notify()
            },
        ));
    }
    root.child(slots.child(action(
        "mesh-slot-add",
        "＋材質",
        p,
        cx,
        move |v, _, cx| {
            if let Some(mut d) = crate::selected_clip_in_project(v).and_then(|(_, c)| data(c)) {
                if !d["m"].is_array() {
                    d["m"] = json!([{"n":"Base"}])
                }
                let a = d["m"].as_array_mut().unwrap();
                let i = a.len();
                a.push(json!({"n":format!("Material {i}"),"bc":[0.2,0.6,0.9,1.0]}));
                if save(v, id, &d, cx) {
                    v.mesh_ui.mesh.material = i
                }
            }
        },
    )))
    .child(rig::panel(v, c, p, cx))
}
pub(super) fn canvas(v: &Gallery, c: &Clip, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let mut board = div().absolute().inset_0().occlude().bg(p.surface);
    let state = &v.mesh_ui.mesh;
    let Some(d) = cached_data(c, state) else {
        return board;
    };
    let id = c.id;
    let mode = state.mode;
    let (sin, cos) = state.angle.to_radians().sin_cos();
    let points: Vec<_> = (0..d["p"].as_array().unwrap().len() / 3)
        .map(|i| {
            let [x, y, z] = xyz(&d, i);
            [x * cos + z * sin, -y * 0.94 + (z * cos - x * sin) * 0.34]
        })
        .collect();
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for [x, y] in &points {
        bounds[0] = bounds[0].min(*x);
        bounds[1] = bounds[1].min(*y);
        bounds[2] = bounds[2].max(*x);
        bounds[3] = bounds[3].max(*y)
    }
    let (w, h) = v.preview_size();
    let h = (h - 28.).max(1.);
    let scale =
        0.75 * (w / (bounds[2] - bounds[0]).max(0.001)).min(h / (bounds[3] - bounds[1]).max(0.001));
    let points: Vec<_> = points
        .into_iter()
        .map(|[x, y]| {
            point(
                px(w * 0.5 + (x - (bounds[0] + bounds[2]) * 0.5) * scale),
                px(h * 0.5 + (y - (bounds[1] + bounds[3]) * 0.5) * scale),
            )
        })
        .collect();
    let mut edges = std::collections::BTreeSet::new();
    let mut handles = vec![];
    for i in 0..d["f"].as_array().unwrap().len() {
        let f = face(&d, i);
        for j in 0..f.len() {
            let (a, b) = (f[j], f[(j + 1) % f.len()]);
            edges.insert([a.min(b), a.max(b)]);
        }
        if mode == 2 {
            handles.push(f)
        }
    }
    if mode == 0 {
        handles.extend((0..points.len()).map(|i| vec![i]))
    }
    if mode == 1 {
        handles.extend(edges.iter().map(|e| e.to_vec()))
    }
    let points = Rc::new(points);
    let draw = points.clone();
    board = board.child(
        gpui::canvas(
            |_, _, _| (),
            move |b, _, w, _| {
                let mut path = gpui::PathBuilder::stroke(px(1.));
                for [a, z] in edges {
                    path.move_to(b.origin + draw[a]);
                    path.line_to(b.origin + draw[z]);
                }
                if let Ok(path) = path.build() {
                    w.paint_path(path, p.muted)
                }
            },
        )
        .absolute()
        .inset_0(),
    );
    let selected: std::collections::HashSet<_> = selection(state, id).iter().copied().collect();
    let stride = handles.len().div_ceil(2500).max(1);
    for (i, ids) in handles.into_iter().enumerate().step_by(stride) {
        let center =
            ids.iter().fold(Point::default(), |s, &j| s + points[j]) * (1. / ids.len() as f32);
        let active = ids.iter().all(|i| selected.contains(i));
        board = board.child(
            div()
                .id(("mesh-pick", i))
                .absolute()
                .left(center.x - px(5.))
                .top(center.y - px(5.))
                .size(px(10.))
                .rounded(px(5.))
                .bg(if active { rgb(0xed8722) } else { rgb(0x367cba) })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                        let state = &mut v.mesh_ui.mesh;
                        if state.owner != Some(id) || !e.modifiers.shift {
                            state.selection.clear();
                            state.owner = Some(id)
                        }
                        for &i in &ids {
                            if e.modifiers.shift {
                                if let Some(at) = state.selection.iter().position(|&old| old == i) {
                                    state.selection.remove(at);
                                } else {
                                    state.selection.push(i);
                                }
                            } else if !state.selection.contains(&i) {
                                state.selection.push(i)
                            }
                        }
                        cx.notify();
                        cx.stop_propagation()
                    }),
                ),
        )
    }
    board
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vertex_deletion_reindexes_faces_and_uvs() {
        let mut d = json!({"p":[0,0,0,1,0,0,1,1,0,0,1,0],"u":[0,0,1,0,1,1,0,1],"f":[[0,1,2],[1,2,3]],"fp":[0,1]});
        modify(&mut d, &mut vec![0], "delete", 0., 0).unwrap();
        assert_eq!(d["f"], json!([[0, 1, 2]]));
        assert_eq!(d["u"], json!([1, 0, 1, 1, 0, 1]));
        assert_eq!(d["fp"], json!([1]));
    }
    #[test]
    fn xyz_edit_sets_the_active_vertex_exactly() {
        let mut d = json!({"p":[1.0000001,2,3,4,5,6]});
        set_axis(&mut d, &[0, 1], 0, 0.12345679, 1.0000001);
        assert_eq!(xyz(&d, 0)[0], 0.12345679);
        assert!((xyz(&d, 1)[0] - 3.1234567).abs() < 0.000001);
    }
    #[test]
    fn invalid_topology_is_rejected_without_mutation() {
        let mut d = json!({"p":[0,0,0,1,0,0,0,1,0],"f":[[0,1,2]]});
        let before = d.clone();
        assert!(modify(&mut d, &mut vec![0, 0, 1], "f", 0., 0).is_err());
        assert_eq!(d, before);

        let mut d = json!({"p": vec![0; 150_000], "f":[]});
        assert_eq!(
            modify(&mut d, &mut vec![], "add", 0., 0),
            Err("頂点数の上限です")
        );
        assert_eq!(d["p"].as_array().unwrap().len(), 150_000);

        assert_eq!(
            modify(&mut d, &mut vec![0, 1, 2], "e", 0., 0),
            Err("押出後のメッシュが上限を超えます")
        );
        assert_eq!(d["p"].as_array().unwrap().len(), 150_000);
    }
    #[test]
    fn extrusion_and_obj_indices() {
        let mut d = json!({"p":[0,0,0,1,0,0,0,1,0],"f":[[0,1,2]]});
        let mut s = vec![0, 1, 2];
        modify(&mut d, &mut s, "e", 3., 0).unwrap();
        assert_eq!(s, [3, 4, 5]);
        assert_eq!(xyz(&d, 3), [0., 0., 3.]);
        assert!(obj(&d).contains("f 4 5 6\n"));
        modify(&mut d, &mut s, "flip", 0., 0).unwrap();
        assert!(obj(&d).contains("f 6 5 4\n"));
    }
}
