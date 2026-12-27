use super::*;
use serde_json::{Value, json};
#[derive(Default)]
pub(super) struct State {
    pub(super) local: bool,
    pub(super) nearest: bool,
    mode: Option<char>,
    axis: Option<usize>,
    text: String,
}
impl State {
    pub(super) fn hint(&self) -> Option<String> {
        let mode = match self.mode? {
            'g' => "移動",
            'r' => "回転",
            _ => "倍率",
        };
        Some(format!(
            "{mode} {}  {}　X/Y/Z 軸指定 ・ 数値 ・ Enter 確定 ・ Esc 取消",
            self.axis.map_or("", |i| ["X", "Y", "Z"][i]),
            self.text
        ))
    }
}
fn change_model(
    c: &mut Clip,
    key: &str,
    frame: u64,
    amount: f32,
    nearest: bool,
) -> Result<(), &'static str> {
    let is_scale = key.starts_with("Scale");
    let base = if is_scale { 100. } else { 0. };
    let local = frame.saturating_sub(c.start_frame);
    let duration = c.duration_frames;
    let shape = model_data_mut(c)?;
    let adjust = |value: f32| {
        if is_scale {
            value * amount / 100.
        } else {
            value + amount
        }
    };
    let check = |value: f32| {
        if value.abs() <= 100000. && (!is_scale || value >= 0.) {
            Ok(json!(value))
        } else {
            Err("変形範囲外です")
        }
    };
    if let Some(a) = shape[key].get_mut("Values").and_then(Value::as_array_mut) {
        let n = a.len();
        let selected = (local as f64 / duration.saturating_sub(1).max(1) as f64
            * n.saturating_sub(1) as f64)
            .round() as usize;
        for (i, v) in a.iter_mut().enumerate() {
            if !nearest || i == selected.min(n - 1) {
                let old = v["Value"].as_f64().ok_or("キーの形式が不正です")?;
                v["Value"] = check(adjust(old as f32))?;
            }
        }
    } else {
        let old = match &shape[key] {
            Value::Null => base,
            other => other.as_f64().ok_or("値を編集できません")? as f32,
        };
        shape[key] = check(adjust(old))?
    }
    Ok(())
}
fn change(
    c: &mut Clip,
    frame: u64,
    mode: char,
    axis: Option<usize>,
    n: f32,
    local: bool,
    nearest: bool,
) -> Result<(), &'static str> {
    let axis = axis.unwrap_or(if mode == 'g' { 0 } else { 2 });
    if mode == 'r' {
        return change_model(
            c,
            ["LocalRotX", "LocalRotY", "LocalRotZ"][axis],
            frame,
            n,
            nearest,
        );
    }
    if mode == 's' && n < 0. {
        return Err("倍率は0以上で指定してください");
    }
    if mode == 's' && axis < 3 {
        return change_model(c, ["ScaleX", "ScaleY", "ScaleZ"][axis], frame, n, nearest);
    }
    let mut offset = [0.; 3];
    if mode == 'g' {
        offset[axis] = n;
        if local {
            let s = model_data(c).ok_or("モデルがありません")?;
            for (i, key) in ["LocalRotX", "LocalRotY", "LocalRotZ"]
                .into_iter()
                .enumerate()
            {
                let angle = crate::gpu_preview::mesh_parameter(
                    s,
                    key,
                    0.,
                    frame.saturating_sub(c.start_frame),
                    c.duration_frames,
                )
                .map_err(|_| "回転角を取得できません")?;
                let (sin, cos) = angle.to_radians().sin_cos();
                let a = (i + 1) % 3;
                let b = (i + 2) % 3;
                (offset[a], offset[b]) = (
                    offset[a] * cos - offset[b] * sin,
                    offset[a] * sin + offset[b] * cos,
                );
            }
        }
    }
    for (i, property) in [
        AXES[0],
        AXES[1],
        TransformProperty::PositionZ,
        TransformProperty::Scale,
    ]
    .into_iter()
    .enumerate()
    {
        if i == 3 && mode != 's' || i < 3 && offset[i].abs() < 1e-6 {
            continue;
        }
        let apply = |x: &mut f32| {
            let value = if i == 3 {
                *x * n / 100.
            } else {
                *x + offset[i]
            };
            if !property.range().contains(&value) {
                return Err("変形範囲外です");
            }
            *x = value;
            Ok(())
        };
        if c.keyframes(property).is_empty() {
            apply(match i {
                0 => &mut c.position_x,
                1 => &mut c.position_y,
                2 => &mut c.depth.z,
                _ => &mut c.scale,
            })?;
        } else if nearest {
            let key = c
                .keyframes_mut(property)
                .iter_mut()
                .min_by_key(|k| k.frame.abs_diff(frame))
                .unwrap();
            apply(&mut key.value)?;
        } else {
            for k in c.keyframes_mut(property) {
                apply(&mut k.value)?;
            }
        }
    }
    Ok(())
}
pub(super) fn key(v: &mut Gallery, k: &str, cx: &mut Context<Gallery>) -> bool {
    if k == "escape" && v.preview_position_drag.is_some() {
        super::cancel(v, cx);
        return true;
    }
    if !supports_viewport(v) {
        return false;
    }
    let t = &mut v.mesh_ui.transform;
    if let Some(mode) = t.mode {
        match k {
            "escape" => t.mode = None,
            "x" | "y" | "z" => {
                t.axis = Some(match k {
                    "x" => 0,
                    "y" => 1,
                    _ => 2,
                })
            }
            "backspace" => {
                t.text.pop();
            }
            "enter" => {
                let Some(n) = crate::input_number(&t.text) else {
                    v.status = "数値を入力してください";
                    cx.notify();
                    return true;
                };
                let frame = v.project.current_frame;
                let axis = if mode == 's' {
                    Some(t.axis.unwrap_or(3))
                } else {
                    t.axis
                };
                let (local, nearest) = (t.local, t.nearest);
                if edit_model(v, v.selected_clip.unwrap(), cx, |c| {
                    change(c, frame, mode, axis, n, local, nearest)
                }) {
                    v.mesh_ui.transform.mode = None;
                }
            }
            _ if k.len() == 1 && "0123456789.-".contains(k) => t.text.push_str(k),
            _ => return true,
        }
    } else {
        match k {
            "q" => t.local = !t.local,
            "g" | "r" | "s" => {
                t.mode = k.chars().next();
                t.text.clear();
                t.axis = None;
            }
            _ => return false,
        }
    }
    cx.notify();
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_move_and_nearest_edit_are_distinct() {
        let mut c = crate::document::clip(4, "m", 0, 12, ClipKind::Image);
        c.position_x_keyframes = [0, 10]
            .map(|frame| Keyframe {
                frame,
                value: 5.,
                interpolation: Default::default(),
            })
            .to_vec();
        change(&mut c, 8, 'g', Some(0), 2., false, true).unwrap();
        assert_eq!(c.position_x_keyframes[0].value, 5.);
        assert_eq!(c.position_x_keyframes[1].value, 7.);
        change(&mut c, 8, 'g', Some(0), 3., false, false).unwrap();
        assert_eq!(c.position_x_keyframes[0].value, 8.);
        assert_eq!(c.position_x_keyframes[1].value, 10.);
    }
}
