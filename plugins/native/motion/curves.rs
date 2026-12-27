use super::{Gallery, file_button, schedule_autosave, selected_clip_in_project};
use crate::document::{Clip, EditCommand, TransformProperty as Property};
use dynamic_aero2_for_gpui::{Palette, text_input::TextInput};
use gpui::{Context, FocusHandle, IntoElement, Window, div, prelude::*, px};
use svvm_core::animation::{FadeMode, InterpolationMode as Mode, Keyframe};
mod plot;

const PROPERTIES: &[(Property, &str)] = &[
    (Property::PositionX, "位置 X"),
    (Property::PositionY, "位置 Y"),
    (Property::Scale, "倍率"),
    (Property::Opacity, "不透明度"),
    (Property::Rotation, "回転"),
    (Property::PositionZ, "奥行き"),
    (Property::Speed, "再生速度"),
    (Property::Volume, "音量"),
    (Property::Pan, "パン"),
    (Property::TextSize, "文字サイズ"),
    (Property::TextHeight, "行間"),
    (Property::TextSpacing, "字間"),
    (Property::TextWidth, "文字幅"),
    (Property::ShapeWidth, "幅"),
    (Property::ShapeHeight, "高さ"),
    (Property::ShapeRound, "角丸"),
    (Property::StrokeThickness, "線幅"),
    (Property::LineLengthRate, "線の長さ"),
    (Property::LineThickness, "太さ"),
    (Property::LineDashOffset, "破線位置"),
    (Property::CenterAngle, "中心角"),
    (Property::CenterAngleBase, "開始角"),
    (Property::MaskBlur, "マスクぼかし"),
    (Property::Dent, "へこみ"),
    (Property::SuperformulaM, "M"),
    (Property::SuperformulaN, "N"),
    (Property::TransitionAngle, "角度"),
    (Property::TransitionFadeStart, "フェード開始"),
    (Property::TransitionSlices, "分割"),
    (Property::TransitionShift, "ずれ"),
    (Property::TransitionFov, "視野角"),
    (Property::TransitionRadius, "半径"),
    (Property::TransitionFit, "フィット"),
    (Property::TransitionShadow, "影"),
    (Property::TransitionLines, "線数"),
    (Property::TransitionRandomness, "ランダム"),
    (Property::TransitionTolerance, "許容差"),
];
const LINEAR: [f32; 4] = [0.25, 0.25, 0.75, 0.75];

pub(super) struct Edit {
    clip_id: u64,
    property: Property,
    frame: u64,
    pub(super) curve: super::field_editor::CurveEdit,
    copied_points: Option<[f32; 4]>,
    pub(super) error: Option<String>,
    selection: Vec<u64>,
    coordinates: [gpui::Entity<TextInput>; 2],
    plot: plot::Plot,
    pub(super) focus: FocusHandle,
}
fn segment(keys: &[Keyframe], frame: u64) -> Option<Keyframe> {
    let i = keys
        .partition_point(|k| k.frame <= frame)
        .saturating_sub(1)
        .min(keys.len().saturating_sub(2));
    keys.get(i).copied()
}
fn controls(key: Option<Keyframe>) -> [f32; 4] {
    match key.map(|k| k.interpolation) {
        Some(Mode::Bezier(p)) => p,
        _ => LINEAR,
    }
}
fn set_points(edit: &Edit, points: [f32; 4], cx: &mut Context<Gallery>) {
    for (input, value) in edit.curve.inputs.iter().zip(points) {
        input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
    }
}
fn select(view: &mut Gallery, property: Property, frame: u64, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else {
        return;
    };
    let key = segment(clip.keyframes(property), frame);
    let start = clip.start_frame;
    let value = clip.value_at(property, frame);
    let Some(edit) = &mut view.curves else { return };
    for (input, text) in edit
        .coordinates
        .iter()
        .zip([frame.to_string(), value.to_string()])
    {
        input.update(cx, |input, cx| input.set_text(text, cx));
    }
    if property != edit.property {
        edit.selection.clear();
        edit.plot.reset_vertical()
    }
    edit.property = property;
    edit.frame = key.map_or(start, |k| k.frame);
    edit.error = None;
    set_points(edit, controls(key), cx);
    cx.notify();
}
pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else {
        view.status = "アイテムを選択してください";
        cx.notify();
        return;
    };
    if clip.preview_locked {
        view.status = "ロックを解除してください";
        cx.notify();
        return;
    }
    let Some(property) = PROPERTIES
        .iter()
        .map(|p| p.0)
        .filter(|&p| clip.supports_property(p))
        .min_by_key(|&p| clip.keyframes(p).len() < 2)
    else {
        view.status = "アニメーションを設定できません";
        cx.notify();
        return;
    };
    let key = segment(clip.keyframes(property), view.project.current_frame);
    let frame = view
        .project
        .current_frame
        .clamp(clip.start_frame, clip.start_frame + clip.duration_frames);
    let coordinates = [
        frame.to_string(),
        clip.value_at(property, frame).to_string(),
    ]
    .map(|text| cx.new(|cx| TextInput::new(text, view.theme, cx).with_height(22.)));
    let focus = cx.focus_handle();
    window.focus(&focus);
    view.curves = Some(Edit {
        clip_id: clip.id,
        property,
        frame: key.map_or(clip.start_frame, |k| k.frame),
        curve: super::field_editor::make_curve(controls(key), view.theme, window, cx),
        copied_points: None,
        error: None,
        selection: vec![],
        coordinates,
        plot: Default::default(),
        focus,
    });
    view.open_menu = None;
    view.editing = None;
    cx.notify();
}
pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.curves.take().is_some() {
        window.focus(&view.focus_handle);
        cx.notify();
    }
}
fn commit(
    view: &mut Gallery,
    command: Result<EditCommand, String>,
    cx: &mut Context<Gallery>,
) -> bool {
    match command.and_then(|cmd| view.history.execute(&mut view.project, cmd)) {
        Ok(_) => {
            schedule_autosave(view, cx);
            crate::preview_queue::schedule_preview(view, cx);
            if let Some(edit) = &mut view.curves {
                edit.error = None
            }
            cx.notify();
            true
        }
        Err(e) => {
            if let Some(edit) = &mut view.curves {
                edit.error = Some(e)
            }
            cx.notify();
            false
        }
    }
}
fn interpolate(view: &mut Gallery, mode: Mode, cx: &mut Context<Gallery>) {
    let Some(edit) = &view.curves else { return };
    let (p, f) = (edit.property, edit.frame);
    let cmd = view.project.animation_edit(edit.clip_id, p, f, mode, None);
    if commit(view, cmd, cx) {
        let points = if let Mode::Bezier(points) = mode {
            points
        } else {
            LINEAR
        };
        set_points(view.curves.as_ref().unwrap(), points, cx);
    }
}
pub(super) fn apply(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.curves else { return };
    match edit.curve.points(cx) {
        Ok(points) => interpolate(view, Mode::Bezier(points), cx),
        Err(e) => {
            edit.error = Some(e);
            cx.notify()
        }
    }
}
fn midpoint_keys(view: &mut Gallery, action: u8, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else {
        return;
    };
    let Some(edit) = &view.curves else { return };
    let id = clip.id;
    let property = edit.property;
    let frame = view.project.current_frame;
    let transforms = PROPERTIES[..6]
        .iter()
        .map(|p| p.0)
        .filter(|&p| clip.supports_property(p));
    if matches!(action, 1 | 2) {
        let keys = transforms
            .chain([property])
            .flat_map(|p| clip.keyframes(p).iter().map(|k| k.frame));
        let target = if action == 1 {
            keys.filter(|&f| f < frame).max()
        } else {
            keys.filter(|&f| f > frame).min()
        };
        if let Some(t) = target {
            crate::set_playhead(view, t, cx);
            select(view, property, t, cx)
        }
        return;
    }
    if frame < clip.start_frame || frame > clip.start_frame + clip.duration_frames {
        return;
    }
    let commands: Vec<_> = transforms
        .filter(|&p| clip.keyframes(p).iter().any(|k| k.frame == frame) == (action == 3))
        .map(|p| EditCommand::SetKeyframe {
            clip_id: id,
            property: p,
            frame,
            value: (action == 0).then(|| clip.value_at(p, frame)),
        })
        .collect();
    if !commands.is_empty() && commit(view, Ok(EditCommand::Batch(commands)), cx) {
        view.curves.as_mut().unwrap().selection.clear();
        select(view, property, frame, cx)
    }
}
fn delete(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(edit) = &view.curves else { return };
    if edit.selection.is_empty() {
        return;
    }
    let (p, f) = (edit.property, edit.frame);
    let cmds = edit
        .selection
        .iter()
        .map(|&frame| EditCommand::SetKeyframe {
            clip_id: edit.clip_id,
            property: p,
            frame,
            value: None,
        })
        .collect();
    if commit(view, Ok(EditCommand::Batch(cmds)), cx) {
        view.curves.as_mut().unwrap().selection.clear();
        select(view, p, f, cx)
    }
}
pub(super) fn dialog(view: &Gallery, p: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let edit = view.curves.as_ref().unwrap();
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, c)| c.id == edit.clip_id)
    else {
        return div().into_any_element();
    };
    let prop = edit.property;
    let keys = clip.keyframes(prop);
    let row = || div().flex().items_center().flex_wrap().gap(px(4.));
    let mut channels = row();
    for (i, &(property, label)) in PROPERTIES
        .iter()
        .enumerate()
        .filter(|(_, entry)| clip.supports_property(entry.0))
    {
        channels = channels.child(
            file_button(
                label,
                ("curve-channel", i),
                p,
                cx.listener(move |v, _, _, cx| select(v, property, v.project.current_frame, cx)),
            )
            .when(property == prop, |b| b.bg(p.selected))
            .border_b_2()
            .border_color(if clip.keyframes(property).is_empty() {
                p.border
            } else {
                plot::color(i)
            }),
        );
    }
    let mut segments = div()
        .id("curve-intervals")
        .flex()
        .gap(px(3.))
        .overflow_x_scroll()
        .min_h(px(25.));
    let first = keys
        .partition_point(|k| k.frame < edit.frame)
        .saturating_sub(3);
    for (i, pair) in keys[first..].windows(2).take(8).enumerate() {
        let (a, b) = (pair[0].frame, pair[1].frame);
        segments = segments.child(
            file_button(
                format!("{a}–{b}f"),
                ("curve-interval", i),
                p,
                cx.listener(move |v, _, _, cx| select(v, prop, a, cx)),
            )
            .flex_none()
            .when(a == edit.frame, |b| b.bg(p.selected)),
        );
    }
    let mut modes = row();
    for (i, (label, mode)) in [
        ("直線", Mode::Linear),
        ("瞬間", Mode::Step),
        ("滑らか", Mode::Smoothstep),
        ("反動", Mode::Back(FadeMode::Out)),
        ("弾性", Mode::Elastic(FadeMode::Out)),
        ("バウンド", Mode::Bounce(FadeMode::Out)),
    ]
    .into_iter()
    .enumerate()
    {
        modes = modes.child(
            file_button(
                label,
                ("curve-mode", i),
                p,
                cx.listener(move |v, _, _, cx| interpolate(v, mode, cx)),
            )
            .when(
                keys.iter()
                    .any(|k| k.frame == edit.frame && k.interpolation == mode),
                |b| b.bg(p.selected),
            ),
        )
    }
    let left = div()
        .w(px(454.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(channels)
        .child(segments)
        .child(
            row().children(
                [
                    ("変換キーを追加", 0u8),
                    ("前のキー", 1),
                    ("次のキー", 2),
                    ("変換キーを削除", 3),
                ]
                .into_iter()
                .map(|(label, action)| {
                    file_button(
                        label,
                        ("midpoint", action as usize),
                        p,
                        cx.listener(move |v, _, _, cx| midpoint_keys(v, action, cx)),
                    )
                }),
            ),
        )
        .child(plot::panel(view, clip, edit, p, cx))
        .child(
            row()
                .child("フレーム")
                .child(div().w(px(85.)).child(edit.coordinates[0].clone()))
                .child("値")
                .child(div().w(px(110.)).child(edit.coordinates[1].clone()))
                .child(file_button(
                    "キーを設定",
                    "curve-key-set",
                    p,
                    cx.listener(|v, _, _, cx| {
                        let Some(e) = v.curves.as_mut() else { return };
                        let (Ok(frame), Some(value)) = (
                            e.coordinates[0].read(cx).text().trim().parse::<u64>(),
                            crate::input_number(e.coordinates[1].read(cx).text().trim()),
                        ) else {
                            e.error = Some("フレームは整数、値は数値で入力してください".into());
                            cx.notify();
                            return;
                        };
                        let property = e.property;
                        let cmd = EditCommand::SetKeyframe {
                            clip_id: e.clip_id,
                            property,
                            frame,
                            value: Some(value),
                        };
                        if commit(v, Ok(cmd), cx) {
                            select(v, property, frame, cx);
                            v.curves.as_mut().unwrap().selection = vec![frame];
                        }
                    }),
                )),
        )
        .child(modes);
    let right = div()
        .w(px(292.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(format!("{}f からのベジェ補間", edit.frame))
        .child(super::field_editor::curve_graph(&edit.curve, cx))
        .child(
            row()
                .child(file_button(
                    "反転",
                    "reverse-curve",
                    p,
                    cx.listener(|v, _, _, cx| {
                        if let Some(e) = &v.curves
                            && let Ok([a, b, c, d]) = e.curve.points(cx)
                        {
                            set_points(e, [1. - c, 1. - d, 1. - a, 1. - b], cx)
                        }
                    }),
                ))
                .child(file_button(
                    "コピー",
                    "copy-curve",
                    p,
                    cx.listener(|v, _, _, cx| {
                        if let Some(e) = &mut v.curves {
                            e.copied_points = e.curve.points(cx).ok();
                            cx.notify()
                        }
                    }),
                ))
                .child(file_button(
                    "貼り付け",
                    "paste-curve",
                    p,
                    cx.listener(|v, _, _, cx| {
                        if let Some(e) = &v.curves
                            && let Some(pts) = e.copied_points
                        {
                            set_points(e, pts, cx)
                        }
                    }),
                ))
                .child(file_button(
                    "適用",
                    "apply-curves",
                    p,
                    cx.listener(|v, _, w, cx| apply(v, w, cx)),
                )),
        );
    crate::studio_dialog(
        "グラフエディター",
        790.,
        p,
        div()
            .track_focus(&edit.focus)
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(left)
                    .child(right),
            )
            .child(
                row()
                    .justify_between()
                    .child(edit.error.clone().unwrap_or_else(|| {
                        "キー操作はすぐに反映されます。ベジェの変更は「適用」で確定します。".into()
                    }))
                    .child(file_button(
                        "閉じる",
                        "cancel-curves",
                        p,
                        cx.listener(|v, _, w, cx| cancel(v, w, cx)),
                    )),
            ),
    )
    .into_any_element()
}
