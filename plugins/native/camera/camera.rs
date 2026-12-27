use super::*;
use svvm_core::camera::{CameraKeyframe, CameraSettings};

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.camera = Some(Edit {
        focus: cx.focus_handle(),
    });
    view.open_menu = None;
    window.focus(&view.camera.as_ref().unwrap().focus);
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.camera = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn update(view: &mut Gallery, cx: &mut Context<Gallery>, edit: impl FnOnce(&mut CameraSettings)) {
    let mut settings = view.project.camera.clone().unwrap_or_default();
    edit(&mut settings);
    if !settings.validate() {
        return;
    }
    if view
        .history
        .execute(&mut view.project, EditCommand::SetCamera(Some(settings)))
        .is_ok()
    {
        schedule_autosave(view, cx);
    }
    cx.notify();
}

fn move_axis(view: &mut Gallery, axis: usize, amount: f32, cx: &mut Context<Gallery>) {
    let frame = view.project.current_frame;
    update(view, cx, |camera| {
        let mut position = camera.position_at(frame);
        position[axis] = (position[axis] + amount).clamp(-100_000., 100_000.);
        match camera
            .keyframes
            .binary_search_by_key(&frame, |key| key.frame)
        {
            Ok(index) => camera.keyframes[index].position = position,
            Err(_) if camera.keyframes.is_empty() => camera.position = position,
            Err(index) => camera
                .keyframes
                .insert(index, CameraKeyframe { frame, position }),
        }
    });
}

fn change_aperture(view: &mut Gallery, amount: f32, cx: &mut Context<Gallery>) {
    update(view, cx, |camera| {
        camera.aperture = (camera.aperture + amount).clamp(0., 100.)
    });
}

pub(super) fn dialog(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let default = CameraSettings::default();
    let camera = view.project.camera.as_ref().unwrap_or(&default);
    let position = camera.position_at(view.project.current_frame);
    let edit = view.camera.as_ref().expect("camera dialog is open");
    let row = |label: &'static str, value: f32, axis: usize, ids: [&'static str; 2]| {
        div()
            .flex()
            .items_center()
            .gap(px(7.))
            .on_scroll_wheel(crate::wheel::control(cx, ("camera-axis-wheel", axis), move |view, steps, _, cx| {
                move_axis(view, axis, steps as f32 * 10., cx);
            }))
            .child(div().w(px(104.)).flex_shrink_0().child(label))
            .child(div().flex_1().child(format!("{value:.1}")))
            .child(file_button(
                "−",
                ids[0],
                palette,
                cx.listener(move |view, _, _, cx| move_axis(view, axis, -10., cx)),
            ))
            .child(file_button(
                "+",
                ids[1],
                palette,
                cx.listener(move |view, _, _, cx| move_axis(view, axis, 10., cx)),
            ))
    };
    let focus = camera.focal_distance;
    let focal = camera.focal_length;
    let aperture = camera.aperture;
    let fov = camera.fov.unwrap_or_else(|| (view.project.width as f32 / (2. * focal)).atan().to_degrees() * 2.);
    let shake = camera.shake;
    let exclude_captions = camera.exclude_fixed_captions;
    let layer_start = camera.target_layer_start;
    let layer_end = camera.target_layer_end;
    let focus_lower = cx.listener(|view, _, _, cx| {
        update(view, cx, |camera| {
            camera.focal_distance = (camera.focal_distance - 10.).max(-100_000.)
        })
    });
    let focus_raise = cx.listener(|view, _, _, cx| {
        update(view, cx, |camera| {
            camera.focal_distance = (camera.focal_distance + 10.).min(100_000.)
        })
    });
    let focal_lower = cx.listener(|view, _, _, cx| {
        update(view, cx, |camera| {
            camera.fov = None;
            camera.focal_length = (camera.focal_length - 50.).max(10.)
        })
    });
    let focal_raise = cx.listener(|view, _, _, cx| {
        update(view, cx, |camera| {
            camera.fov = None;
            camera.focal_length = (camera.focal_length + 50.).min(100_000.)
        })
    });
    let close = cx.listener(|view, _, window, cx| cancel(view, window, cx));
    let snapshot = cx.listener(|view, _, _, cx| {
        let frame = view.project.current_frame;
        update(view, cx, |camera| {
            let position = camera.position_at(frame);
            match camera
                .keyframes
                .binary_search_by_key(&frame, |key| key.frame)
            {
                Ok(index) => camera.keyframes[index].position = position,
                Err(index) => camera
                    .keyframes
                    .insert(index, CameraKeyframe { frame, position }),
            }
        });
    });
    let remove_key = cx.listener(|view, _, _, cx| {
        let frame = view.project.current_frame;
        update(view, cx, |camera| {
            if let Ok(index) = camera
                .keyframes
                .binary_search_by_key(&frame, |key| key.frame)
            {
                camera.keyframes.remove(index);
            }
        });
    });
    let reset = cx.listener(|view, _, _, cx| {
        if view
            .history
            .execute(&mut view.project, EditCommand::SetCamera(None))
            .is_ok()
        {
            schedule_autosave(view, cx);
        }
        cx.notify();
    });
    let perspective = cx.listener(|view, _, _, cx| {
        update(view, cx, |camera| {
            camera.position = [0., 0., 0.];
            camera.keyframes.clear();
            camera.focal_length = 1_000.;
            camera.focal_distance = 0.;
            camera.aperture = 0.;
        })
    });
    let portrait = cx.listener(|view, _, _, cx| {
        update(view, cx, |camera| {
            camera.position = [0., 0., -180.];
            camera.keyframes.clear();
            camera.focal_length = 850.;
            camera.focal_distance = 0.;
            camera.aperture = 12.;
        })
    });
    let fov_lower = cx.listener(move |view, _, _, cx| update(view, cx, |camera| {
        camera.fov = Some((fov - 5.).clamp(1., 179.))
    }));
    let fov_raise = cx.listener(move |view, _, _, cx| update(view, cx, |camera| {
        camera.fov = Some((fov + 5.).clamp(1., 179.))
    }));
    let shake_lower = cx.listener(|view, _, _, cx| update(view, cx, |camera| camera.shake = (camera.shake - 1.).max(0.)));
    let shake_raise = cx.listener(|view, _, _, cx| update(view, cx, |camera| camera.shake = (camera.shake + 1.).min(100.)));
    let captions = cx.listener(|view, _, _, cx| update(view, cx, |camera| camera.exclude_fixed_captions = !camera.exclude_fixed_captions));
    let last = view.project.tracks.len().saturating_sub(1);
    let start = layer_start.unwrap_or(0).min(last);
    let end = layer_end.unwrap_or(last).min(last);
    let layer_start_lower = cx.listener(move |view, _, _, cx| update(view, cx, |camera| camera.target_layer_start = start.checked_sub(1)));
    let layer_start_raise = cx.listener(move |view, _, _, cx| update(view, cx, |camera| camera.target_layer_start = Some((start + 1).min(end))));
    let layer_end_lower = cx.listener(move |view, _, _, cx| update(view, cx, |camera| camera.target_layer_end = Some(end.saturating_sub(1).max(start))));
    let layer_end_raise = cx.listener(move |view, _, _, cx| update(view, cx, |camera| camera.target_layer_end = (end + 1 < last).then_some(end + 1)));
    let layer_range = format!("{}–{}", start + 1, end + 1);
    let close_button = file_button("閉じる", "camera-close", palette, close);
    crate::studio_dialog("3Dカメラ", 390., palette,
        div().track_focus(&edit.focus).flex().flex_col().gap(px(8.))
            .child("XYZ位置はフレームごとにキーフレーム化できます。Zは奥行き、焦点面から離れた面は絞り値に応じてぼけます。")
            .child(row("X位置", position[0], 0, ["camera-x-minus", "camera-x-plus"]))
            .child(row("Y位置", position[1], 1, ["camera-y-minus", "camera-y-plus"]))
            .child(row("Z位置", position[2], 2, ["camera-z-minus", "camera-z-plus"]))
            .child(div().flex().items_center().gap(px(7.)).on_scroll_wheel(crate::wheel::control(cx, "camera-focal-wheel", |view, steps, _, cx| update(view, cx, |camera| { camera.fov = None; camera.focal_length = (camera.focal_length + steps as f32 * 50.).clamp(10., 100_000.); }))).child(div().w(px(104.)).child("焦点距離")).child(div().flex_1().child(format!("{focal:.1}")))
                .child(file_button("−", "camera-focal-minus", palette, focal_lower))
                .child(file_button("+", "camera-focal-plus", palette, focal_raise)))
            .child(div().flex().items_center().gap(px(7.)).on_scroll_wheel(crate::wheel::control(cx, "camera-focus-wheel", |view, steps, _, cx| update(view, cx, |camera| camera.focal_distance = (camera.focal_distance + steps as f32 * 10.).clamp(-100_000., 100_000.)))).child(div().w(px(104.)).child("焦点面 Z")).child(div().flex_1().child(format!("{focus:.1}")))
                .child(file_button("−", "camera-focus-minus", palette, focus_lower))
                .child(file_button("+", "camera-focus-plus", palette, focus_raise)))
            .child(div().flex().items_center().gap(px(7.)).on_scroll_wheel(crate::wheel::control(cx, "camera-aperture-wheel", |view, steps, _, cx| change_aperture(view, steps as f32, cx))).child(div().w(px(104.)).flex_shrink_0().child("絞り"))
                .child(div().flex_1().child(format!("{aperture:.1}")))
                .child(file_button("−", "camera-aperture-minus", palette, cx.listener(|view, _, _, cx| change_aperture(view, -1., cx))))
                .child(file_button("+", "camera-aperture-plus", palette, cx.listener(|view, _, _, cx| change_aperture(view, 1., cx)))))
            .child(div().flex().items_center().gap(px(7.)).on_scroll_wheel(crate::wheel::control(cx, "camera-fov-wheel", move |view, steps, _, cx| update(view, cx, |camera| camera.fov = Some((fov + steps as f32 * 5.).clamp(1., 179.))))).child(div().w(px(104.)).child("視野角")).child(div().flex_1().child(format!("{fov:.0}°")))
                .child(file_button("−", "camera-fov-minus", palette, fov_lower))
                .child(file_button("+", "camera-fov-plus", palette, fov_raise)))
            .child(div().flex().items_center().gap(px(7.)).on_scroll_wheel(crate::wheel::control(cx, "camera-shake-wheel", |view, steps, _, cx| update(view, cx, |camera| camera.shake = (camera.shake + steps as f32).clamp(0., 100.)))).child(div().w(px(104.)).child("手ぶれ")).child(div().flex_1().child(format!("{shake:.1}")))
                .child(file_button("−", "camera-shake-minus", palette, shake_lower))
                .child(file_button("+", "camera-shake-plus", palette, shake_raise)))
            .child(file_button(if exclude_captions { "固定字幕をカメラ対象外: ON" } else { "固定字幕をカメラ対象外: OFF" }, "camera-fixed-captions", palette, captions))
            .child(div().flex().items_center().gap(px(7.)).child(div().w(px(104.)).child("対象レイヤー")).child(div().flex_1().child(layer_range))
                .child(file_button("開始−", "camera-layer-start-minus", palette, layer_start_lower))
                .child(file_button("開始+", "camera-layer-start-plus", palette, layer_start_raise))
                .child(file_button("終端−", "camera-layer-end-minus", palette, layer_end_lower))
                .child(file_button("終端+", "camera-layer-end-plus", palette, layer_end_raise)))
            .child(div().flex().flex_wrap().gap(px(6.))
                .child(file_button("現在位置をキー追加", "camera-keyframe", palette, snapshot))
                .child(file_button("現在キーを削除", "camera-key-remove", palette, remove_key)))
            .child(div().flex().flex_wrap().gap(px(6.))
                .child(file_button("カメラをリセット", "camera-reset", palette, reset))
                .child(file_button("標準", "camera-preset-default", palette, perspective))
                .child(file_button("ポートレート", "camera-preset-portrait", palette, portrait)))
            .child(div().flex().justify_end().child(close_button)))
}
