use super::{Gallery, file_button, schedule_autosave, selected_clip_in_project};
use crate::document::{EditCommand, TransformProperty};
use svvm_core::animation::InterpolationMode;
use dynamic_aero2_for_gpui::Palette;
use gpui::{Context, FocusHandle, IntoElement, Window, div, prelude::*, px};

const PROPERTIES: [(TransformProperty, &str); 6] = [
    (TransformProperty::PositionX, "位置 X"),
    (TransformProperty::PositionY, "位置 Y"),
    (TransformProperty::Scale, "倍率"),
    (TransformProperty::Opacity, "不透明度"),
    (TransformProperty::Rotation, "回転"),
    (TransformProperty::PositionZ, "奥行き"),
];

pub(super) struct Edit {
    clip_id: u64,
    property: TransformProperty,
    frame: u64,
    pub(super) curve: super::field_editor::CurveEdit,
    channels: Vec<(TransformProperty, &'static str)>,
    intervals: Vec<(TransformProperty, u64, u64)>,
    copied_points: Option<[f32; 4]>,
    error: Option<String>,
    pub(super) focus: FocusHandle,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else {
        view.status = "キーフレームのあるアイテムを選択してください";
        cx.notify();
        return;
    };
    let property = PROPERTIES
        .iter()
        .find(|(property, _)| clip.keyframes(*property).len() >= 2)
        .map_or(TransformProperty::PositionX, |(property, _)| *property);
    let channels = PROPERTIES
        .iter()
        .filter(|(property, _)| clip.keyframes(*property).len() >= 2)
        .copied()
        .collect();
    let intervals = PROPERTIES
        .iter()
        .flat_map(|(property, _)| {
            clip.keyframes(*property)
                .windows(2)
                .map(move |pair| (*property, pair[0].frame, pair[1].frame))
        })
        .collect();
    let key = clip.keyframes(property).first();
    let frame = key.map_or(clip.start_frame, |key| key.frame);
    let points = match key.map(|key| key.interpolation) {
        Some(InterpolationMode::Bezier(points)) => points,
        _ => [0.25, 0.25, 0.75, 0.75],
    };
    let curve = super::field_editor::make_curve(points, view.theme, window, cx);
    let focus = cx.focus_handle();
    view.curves = Some(Edit {
        clip_id: clip.id,
        property,
        frame,
        curve,
        channels,
        intervals,
        copied_points: None,
        error: None,
        focus,
    });
    view.open_menu = None;
    view.editing = None;
    window.focus(&view.curves.as_ref().unwrap().focus);
    cx.notify();
}

fn midpoint_keys(view: &mut Gallery, action: u8, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    if !view.curves.as_ref().is_some_and(|edit| edit.clip_id == clip.id) { return; }
    let clip_id = clip.id;
    let frame = view.project.current_frame;
    let properties = PROPERTIES.map(|(property, _)| property);
    if matches!(action, 1 | 2) {
        let keys = properties.into_iter().flat_map(|property| clip.keyframes(property).iter().map(|key| key.frame));
        let target = if action == 1 { keys.filter(|key| *key < frame).max() } else { keys.filter(|key| *key > frame).min() };
        let Some(target) = target else { return };
        view.project.current_frame = target;
    } else {
        let commands: Vec<_> = properties.into_iter().filter(|&property| {
            clip.supports_property(property) && clip.keyframes(property).iter().any(|key| key.frame == frame) == (action == 3)
        }).map(|property| EditCommand::SetKeyframe {
            clip_id, property, frame, value: (action == 0).then(|| clip.value_at(property, frame))
        }).collect();
        if commands.is_empty() { return; }
        if let Err(error) = view.history.execute(&mut view.project, EditCommand::Batch(commands)) {
            if let Some(edit) = view.curves.as_mut() { edit.error = Some(error); }
            cx.notify();
            return;
        }
        schedule_autosave(view, cx);
        open(view, window, cx);
    }
    crate::preview_queue::schedule_preview(view, cx);
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.curves.take().is_some() {
        window.focus(&view.focus_handle);
        cx.notify();
    }
}

pub(super) fn apply(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.curves.as_ref() else {
        return;
    };
    let values = match edit.curve.points(cx) {
        Ok(values) => values,
        Err(error) => {
            view.curves.as_mut().unwrap().error = Some(error);
            cx.notify();
            return;
        }
    };
    let (clip_id, property, frame) = (edit.clip_id, edit.property, edit.frame);
    let command = EditCommand::SetKeyframeInterpolation {
        clip_id,
        property,
        frame,
        interpolation: InterpolationMode::Bezier(values),
        end_value: None,
    };
    if let Err(error) = view.history.execute(&mut view.project, command) {
        view.curves.as_mut().unwrap().error = Some(error);
        cx.notify();
        return;
    }
    view.status = "補間カーブを適用しました";
    schedule_autosave(view, cx);
    view.curves = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

pub(super) fn dialog(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let edit = view
        .curves
        .as_ref()
        .expect("dialog rendered only while curve editing");
    let title = PROPERTIES
        .iter()
        .find(|(property, _)| *property == edit.property)
        .map_or("カーブ", |(_, title)| *title);
    let channels = edit
        .channels
        .iter()
        .enumerate()
        .map(|(index, (property, label))| {
            let property = *property;
            div().id(("curve-channel", index)).child(file_button(
                *label,
                "curve-channel-button",
                palette,
                cx.listener(move |view, _, _, cx| {
                    let Some((_, clip)) = selected_clip_in_project(view) else {
                        return;
                    };
                    let Some(key) = clip.keyframes(property).first().copied() else {
                        return;
                    };
                    let points = match key.interpolation {
                        InterpolationMode::Bezier(points) => points,
                        _ => [0.25, 0.25, 0.75, 0.75],
                    };
                    if let Some(edit) = view.curves.as_mut() {
                        edit.property = property;
                        edit.frame = key.frame;
                        edit.error = None;
                    }
                    if let Some(curve) = super::field_editor::current_curve_mut(view) {
                        for (input, value) in curve.inputs.iter().zip(points) {
                            input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
                        }
                    }
                    cx.notify();
                }),
            ))
        })
        .collect::<Vec<_>>();
    let intervals = edit
        .intervals
        .iter()
        .filter(|(property, _, _)| *property == edit.property)
        .enumerate()
        .map(|(index, (_, frame, end))| {
            let (frame, end) = (*frame, *end);
            div().id(("curve-interval", index)).child(file_button(
                format!("{frame}–{end}f"),
                "curve-interval-button",
                palette,
                cx.listener(move |view, _, _, cx| {
                    let property = view
                        .curves
                        .as_ref()
                        .map_or(TransformProperty::PositionX, |edit| edit.property);
                    let Some((_, clip)) = selected_clip_in_project(view) else {
                        return;
                    };
                    let Some(key) = clip
                        .keyframes(property)
                        .iter()
                        .find(|key| key.frame == frame)
                        .copied()
                    else {
                        return;
                    };
                    let points = match key.interpolation {
                        InterpolationMode::Bezier(points) => points,
                        _ => [0.25, 0.25, 0.75, 0.75],
                    };
                    if let Some(edit) = view.curves.as_mut() {
                        edit.frame = frame;
                        edit.error = None;
                    }
                    if let Some(curve) = super::field_editor::current_curve_mut(view) {
                        for (input, value) in curve.inputs.iter().zip(points) {
                            input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
                        }
                    }
                    cx.notify();
                }),
            ))
        })
        .collect::<Vec<_>>();
    crate::studio_dialog(
        "補間カーブ",
        380.,
        palette,
        div()
            .track_focus(&edit.focus)
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(12.))
            .child(title.to_owned())
            .child(div().flex().flex_wrap().gap(px(4.)).children([
                ("変換キーを追加", 0u8, "capture-midpoint-keys"),
                ("前のキー", 1u8, "previous-midpoint-key"),
                ("次のキー", 2u8, "next-midpoint-key"),
                ("この時刻のキーを削除", 3u8, "remove-midpoint-keys"),
            ].into_iter().map(|(label, action, id)| file_button(
                label, id, palette,
                cx.listener(move |view, _, window, cx| midpoint_keys(view, action, window, cx)),
            ))))
            .when(edit.channels.is_empty(), |body| {
                body.child("グラフ編集できるキーフレームがありません。")
            })
            .when(!edit.channels.is_empty(), |body| {
                body.child(div().flex().flex_wrap().gap(px(4.)).children(channels))
                    .child(div().flex().flex_wrap().gap(px(4.)).children(intervals))
                    .child(super::field_editor::curve_graph(&edit.curve, cx))
                    .child(div().flex().gap(px(4.)).children([
                        file_button(
                            "反転",
                            "reverse-curve",
                            palette,
                            cx.listener(|view, _, _, cx| {
                                if let Some(curve) = super::field_editor::current_curve_mut(view) {
                                    let values = curve.points(cx);
                                    if let Ok([x1, y1, x2, y2]) = values {
                                        for (input, value) in curve.inputs.iter().zip([
                                            1. - x2, 1. - y2, 1. - x1, 1. - y1,
                                        ]) {
                                            input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
                                        }
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                        file_button(
                            "コピー",
                            "copy-curve",
                            palette,
                            cx.listener(|view, _, _, cx| {
                                let points = view.curves.as_ref().and_then(|edit| edit.curve.points(cx).ok());
                                if let (Some(edit), Some(points)) = (view.curves.as_mut(), points) {
                                    edit.copied_points = Some(points);
                                }
                                cx.notify();
                            }),
                        ),
                        file_button(
                            "貼り付け",
                            "paste-curve",
                            palette,
                            cx.listener(|view, _, _, cx| {
                                let Some(points) = view.curves.as_ref().and_then(|edit| edit.copied_points) else {
                                    return;
                                };
                                if let Some(curve) = super::field_editor::current_curve_mut(view) {
                                    for (input, value) in curve.inputs.iter().zip(points) {
                                        input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                    ]))
            })
            .when_some(edit.error.as_ref(), |body, error| body.child(error.clone()))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(file_button(
                        "キャンセル",
                        "cancel-curves",
                        palette,
                        cx.listener(|view, _, window, cx| cancel(view, window, cx)),
                    ))
                    .when(!edit.channels.is_empty(), |buttons| {
                        buttons.child(file_button(
                            "適用",
                            "apply-curves",
                            palette,
                            cx.listener(|view, _, window, cx| apply(view, window, cx)),
                        ))
                    }),
            ),
    )
}
