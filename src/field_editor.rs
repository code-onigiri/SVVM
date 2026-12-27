use super::{Gallery, file_button, schedule_autosave};
mod presets;
use crate::document::{EditCommand, TransformProperty};
use svvm_core::animation::{InterpolationMode, Motion};
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, DispatchPhase, Entity, FocusHandle, Focusable, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Subscription, Window, div, prelude::*, px, rgba};

#[derive(Clone, Copy)]
enum Target {
    Scene(usize),
    Grid,
    Motion { clip_id: u64, property: TransformProperty, frame: u64, motion: Motion },
    EffectMotion { clip_id: u64, index: usize, parameter: usize, motion: Motion },
    Bezier { clip_id: u64, target: super::NumberTarget, frame: u64 },
}

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    target: Target,
    input: Entity<TextInput>,
    _subscription: Option<Subscription>,
    curve: Option<CurveEdit>,
    error: Option<String>,
}

pub(super) struct CurveEdit {
    pub(super) inputs: [Entity<TextInput>; 4],
    name: Entity<TextInput>,
    palette: Palette,
    presets: Vec<(String, [f32; 4])>,
    _subscriptions: Vec<Subscription>,
    pub(super) dragging: Option<(usize, f32, f32)>,
}

pub(super) fn current_curve_mut(view: &mut Gallery) -> Option<&mut CurveEdit> {
    view.field_edit.as_mut().and_then(|edit| edit.curve.as_mut())
        .or_else(|| view.curves.as_mut().map(|edit| &mut edit.curve))
}

pub(super) fn make_curve(points: [f32; 4], theme: dynamic_aero2_for_gpui::ThemeKind,
    window: &mut Window, cx: &mut Context<Gallery>) -> CurveEdit
{
    let inputs = points.map(|value| cx.new(|cx| TextInput::new(value.to_string(), theme, cx).with_height(24.)));
    let mut subscriptions:Vec<_> = inputs.iter().flat_map(|input| [
        cx.observe(input, |_, _, cx| cx.notify()),
        cx.subscribe_in(input, window, |view, _, event, window, cx| match event {
            TextInputEvent::Cancel if view.curves.is_some() => super::curves::cancel(view, window, cx),
            TextInputEvent::Submit if view.curves.is_some() => super::curves::apply(view, window, cx),
            TextInputEvent::Cancel => cancel(view, window, cx),
            TextInputEvent::Submit => apply(view, window, cx),
        }),
    ]).collect();
    let name = cx.new(|cx| TextInput::new(String::new(), theme, cx).with_height(24.));
    subscriptions.push(cx.observe(&name, |_, _, cx| cx.notify()));
    CurveEdit { inputs, name, palette: theme.palette(), presets: presets::all(), _subscriptions: subscriptions, dragging: None }
}

impl CurveEdit {
    pub(super) fn points(&self, cx: &App) -> Result<[f32; 4], String> {
        let mut points = [0.; 4];
        for (value, input) in points.iter_mut().zip(&self.inputs) {
            *value = crate::input_number(input.read(cx).text()).ok_or("制御点を数値で入力してください。")?;
        }
        if !InterpolationMode::Bezier(points).valid() { return Err("制御点の X は 0～1、Y は −10～10 で指定してください。".into()); }
        Ok(points)
    }
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
            || self.curve.as_ref().is_some_and(|curve| curve.name.read(cx).is_composing()
            || curve.inputs.iter().any(|input| input.read(cx).is_composing()))
    }
}

pub(super) fn open_grid(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let text = view.project.grid.map_or_else(|| "100bpm 0 4".to_owned(), |grid| grid.settings());
    begin(view, Target::Grid, text, window, cx);
}

pub(super) fn open(view: &mut Gallery, index: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(scene) = view.project.scene(index) else { return };
    begin(view, Target::Scene(index), scene.title.clone(), window, cx);
}

pub(super) fn open_motion(view: &mut Gallery, clip_id: u64, property: TransformProperty, frame: u64,
    motion: Motion, window: &mut Window, cx: &mut Context<Gallery>)
{
    let Some(pair) = view.project.animation_pair(clip_id, property, frame) else { return };
    let value = match motion {
        Motion::Velocity => (f64::from(pair[1].value) - f64::from(pair[0].value)) / (pair[1].frame - pair[0].frame) as f64,
        Motion::Repeat => match pair[0].interpolation {
            InterpolationMode::Repeat(period) => period * f64::from(view.project.frame_rate_den) / f64::from(view.project.frame_rate_num),
            _ => 1.0,
        },
        Motion::Random => match pair[0].interpolation {
            InterpolationMode::Random(period, _) => period * f64::from(view.project.frame_rate_den) / f64::from(view.project.frame_rate_num),
            _ => 0.0,
        },
    };
    begin(view, Target::Motion { clip_id, property, frame, motion }, value.to_string(), window, cx);
}

pub(super) fn open_effect_motion(view: &mut Gallery, clip_id: u64, index: usize, parameter: usize, motion: Motion,
    window: &mut Window, cx: &mut Context<Gallery>)
{
    let Some(value) = super::effect_editor::motion_value(view, clip_id, index, parameter, motion) else { return };
    begin(view, Target::EffectMotion { clip_id, index, parameter, motion }, value.to_string(), window, cx);
}

pub(super) fn open_bezier(view: &mut Gallery, clip_id: u64, target: super::NumberTarget, frame: u64,
    window: &mut Window, cx: &mut Context<Gallery>)
{
    let Some(points) = super::bezier_points(view, clip_id, target, frame) else { return };
    let curve = make_curve(points, view.theme, window, cx);
    let first = curve.inputs[0].clone();
    let focus = first.read(cx).focus_handle(cx);
    window.focus(&focus);
    view.field_edit = Some(Edit {
        focus: cx.focus_handle(), target: Target::Bezier { clip_id, target, frame }, input: first,
        _subscription: None, curve: Some(curve),
        error: None,
    });
    cx.notify();
}

fn begin(view: &mut Gallery, target: Target, text: String, window: &mut Window, cx: &mut Context<Gallery>) {
    let input = cx.new(|cx| TextInput::new(text, view.theme, cx));
    let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
        TextInputEvent::Cancel => cancel(view, window, cx),
        TextInputEvent::Submit => apply(view, window, cx),
    });
    window.focus(&input.read(cx).focus_handle(cx));
    view.field_edit = Some(Edit { focus: cx.focus_handle(), target, input, _subscription: Some(subscription), curve: None, error: None });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.field_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn apply(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.field_edit.as_ref() else { return };
    if edit.is_composing(cx) { return; }
    let text = edit.input.read(cx).text();
    let (command, status) = match edit.target {
        Target::Grid => (crate::timeline_grid::Grid::parse(text).map(EditCommand::SetGrid), "縦ガイドの設定を変更しました"),
        Target::Scene(index) => {
            if view.project.scene(index).is_some_and(|scene| scene.title == text) {
                return cancel(view, window, cx);
            }
            let command = if text.is_empty() { Err("シーンの名前を入力してください。".into()) }
                else { Ok(EditCommand::RenameScene { index, title: text.to_owned() }) };
            (command, "シーンの名前を変更しました")
        }
        Target::Motion { clip_id, property, frame, motion } =>
            (view.project.motion_edit(clip_id, property, frame, motion, text), "移動設定を変更しました"),
        Target::EffectMotion { clip_id, index, parameter, motion } =>
            (super::effect_editor::motion_command(view, clip_id, index, parameter, motion, text), "エフェクト移動設定を変更しました"),
        Target::Bezier { clip_id, target, frame } => {
            let command = edit.curve.as_ref().unwrap().points(cx)
                .and_then(|points| super::bezier_command(view, clip_id, target, frame, points));
            (command, "ベジェ補間を変更しました")
        },
    };
    if let Err(error) = command.and_then(|command| view.history.execute(&mut view.project, command)) {
        view.field_edit.as_mut().unwrap().error = Some(error);
        cx.notify();
        return;
    }
    view.status = status;
    schedule_autosave(view, cx);
    cancel(view, window, cx);
}

pub(super) fn curve_graph(curve: &CurveEdit, cx: &mut Context<Gallery>) -> impl IntoElement {
    const WIDTH: f32 = 280.;
    const HEIGHT: f32 = 180.;
    let points = curve.points(cx);
    let [x1, y1, x2, y2] = points.clone().unwrap_or([0., 0., 1., 1.]);
    let (min_y, max_y) = curve.dragging.map_or((0.0_f32.min(y1).min(y2), 1.0_f32.max(y1).max(y2)), |(_, a, b)| (a, b));
    let plot = move |x: f32, y: f32| (12. + x * 256., 156. - (y - min_y) * 144. / (max_y - min_y));
    let handles = [(x1, y1), (x2, y2)];
    let graph = cx.weak_entity();
    div().flex().flex_col().gap(px(6.))
        .child(curve_presets(curve, cx))
        .child(div().relative().w(px(WIDTH)).h(px(HEIGHT)).border_1().border_color(rgba(0xffffff50))
            .bg(rgba(0x11111180))
            .child(gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
                let position = |x, y| {
                    let (a, b) = plot(x, y);
                    bounds.origin + gpui::point(px(a), px(b))
                };
                let mut handles = gpui::PathBuilder::stroke(px(1.));
                handles.move_to(position(0., 0.));
                handles.line_to(position(x1, y1));
                handles.move_to(position(1., 1.));
                handles.line_to(position(x2, y2));
                if let Ok(path) = handles.build() { window.paint_path(path, rgba(0x86caffff)); }
                let mut line = gpui::PathBuilder::stroke(px(2.));
                line.move_to(position(0., 0.));
                for i in 1..=64 {
                    let t = i as f32 / 64.;
                    let u = 1. - t;
                    let coord = |a: f32, b: f32| t * (3. * u * (u * a + t * b) + t * t);
                    line.line_to(position(coord(x1, x2), coord(y1, y2)));
                }
                if let Ok(path) = line.build() { window.paint_path(path, rgba(0xffd166ff)); }
            }).absolute().inset_0())
            .children(handles.into_iter().map(|(x, y)| {
                let (left, top) = plot(x, y);
                div().absolute().left(px(left - 6.)).top(px(top - 6.)).size(px(12.))
                    .rounded_full().border_1().border_color(rgba(0xffffffff)).bg(rgba(0x55aaffff))
            }))
            .child(gpui::canvas(
                |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                move |bounds, hitbox, window, _| {
                    let editor = graph.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !hitbox.is_hovered(window) { return; }
                        let local = event.position - bounds.origin;
                        if points.is_err() { return; }
                        let nearest = [(x1, y1), (x2, y2)].into_iter().enumerate().map(|(i, (x, y))| {
                            let (left, top) = plot(x, y);
                            (i, (f32::from(local.x) - left).hypot(f32::from(local.y) - top))
                        }).min_by(|a, b| a.1.total_cmp(&b.1));
                        let Some((index, _)) = nearest.filter(|(_, distance)| *distance <= 16.) else { return };
                        editor.update(cx, |view, cx| {
                            if let Some(curve) = current_curve_mut(view) {
                                curve.dragging = Some((index, min_y, max_y));
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }).ok();
                    });
                    let editor = graph.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture { return; }
                        let Some(entity) = editor.upgrade() else { return };
                        let view = entity.read(cx);
                        let Some((index, min_y, max_y)) = view.field_edit.as_ref().and_then(|edit| edit.curve.as_ref())
                            .or_else(|| view.curves.as_ref().map(|edit| &edit.curve))
                            .and_then(|curve| curve.dragging) else { return };
                        if event.pressed_button != Some(MouseButton::Left) {
                            editor.update(cx, |view, cx| {
                                if let Some(curve) = current_curve_mut(view) { curve.dragging = None; }
                                cx.notify();
                            }).ok();
                            return;
                        }
                        let local = event.position - bounds.origin;
                        let x = ((f32::from(local.x) - 12.) / 256.).clamp(0., 1.);
                        let y = (min_y + (156. - f32::from(local.y)) * (max_y - min_y) / 144.).clamp(-10., 10.);
                        editor.update(cx, |view, cx| {
                            if let Some(curve) = current_curve_mut(view) {
                                curve.inputs[index * 2].update(cx, |input, cx| input.set_text(format!("{x:.4}"), cx));
                                curve.inputs[index * 2 + 1].update(cx, |input, cx| input.set_text(format!("{y:.4}"), cx));
                            }
                            cx.notify();
                        }).ok();
                        window.refresh();
                    });
                    let editor = graph.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            let _ = editor.update(cx, |view, cx| {
                                if let Some(curve) = current_curve_mut(view) {
                                    if curve.dragging.take().is_some() { cx.notify(); }
                                }
                            });
                        }
                    });
                },
            ).absolute().inset_0()))
        .child(div().flex().gap(px(6.)).children(curve.inputs.iter().enumerate().map(|(i, input)| {
            div().flex_1().flex().flex_col().gap(px(2.))
                .child(div().child(["X1", "Y1", "X2", "Y2"][i]))
                .child(div().on_scroll_wheel(crate::wheel::field(cx, input, if i % 2 == 0 { 0. } else { -10. }, if i % 2 == 0 { 1. } else { 10. }, 0.01)).child(input.clone()))
        })))
        .child(div().flex().gap(px(4.)).child(curve.name.clone())
            .child(file_button("保存", "save-curve-preset", curve.palette, cx.listener(|view, _, _, cx| {
                let result = current_curve_mut(view).map(|curve| {
                    let name = curve.name.read(cx).text().to_owned();
                    curve.points(cx).and_then(|points| presets::save(&name, points).map(|saved| curve.presets = saved))
                }).unwrap_or(Ok(()));
                if let Some(edit) = view.field_edit.as_mut() { edit.error = result.err(); }
                else if let Some(edit)=view.curves.as_mut(){edit.error=result.err();}
                cx.notify();
            }))))
}

fn curve_presets(curve: &CurveEdit, cx: &mut Context<Gallery>) -> impl IntoElement {
    div().id("curve-presets").flex().gap(px(4.)).overflow_x_scroll().whitespace_nowrap()
        .children(curve.presets.iter().enumerate().map(|(index, (name, points))| {
        let points=*points;
        file_button(name.clone(), ("curve-preset", index), curve.palette, cx.listener(move |view, _, _, cx| {
            if let Some(curve) = current_curve_mut(view) {
                for (input, value) in curve.inputs.iter().zip(points) {
                    input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
                }
            }
            cx.notify();
        }))
    }))
}
pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let title = match edit.target {
        Target::Grid => "縦ガイドの設定",
        Target::Scene(_) => "シーンの名前を変更",
        Target::Motion { motion: Motion::Velocity, .. } => "移動量指定（1フレームあたり）",
        Target::Motion { motion: Motion::Repeat, .. } => "反復移動の周期（秒、0で交互）",
        Target::Motion { motion: Motion::Random, .. } => "ランダム移動の周期（秒、0で毎フレーム）",
        Target::EffectMotion { motion: Motion::Velocity, .. } => "エフェクト移動量指定",
        Target::EffectMotion { motion: Motion::Repeat, .. } => "エフェクト反復周期（秒）",
        Target::EffectMotion { motion: Motion::Random, .. } => "エフェクトランダム周期（秒、0で毎フレーム）",
        Target::Bezier { .. } => "ベジェ補間制御点",
    };
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("field-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(320.)).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header(title, palette.theme()).cursor(gpui::CursorStyle::OpenHand))
            .child(div().flex().flex_col().gap(px(8.)).p(px(12.)).text_size(px(12.))
                .when_some(edit.curve.as_ref(), |content, curve| content.child(curve_graph(curve, cx)))
                .when(matches!(edit.target, Target::Grid), |content| content
                    .child("間隔　開始フレーム　グループ数")
                    .child("例：120bpm 0 4 ／ 15f 0 2 ／ 00:00:00.5 0 4")
                    .child("空欄で目盛りに合わせる"))
                .when(edit.curve.is_none(), |content| content.child(
                    div().when(matches!(edit.target, Target::Motion { motion: Motion::Velocity, .. } | Target::EffectMotion { motion: Motion::Velocity, .. }),
                        |input| input.on_scroll_wheel(crate::wheel::field(cx, &edit.input, -100000., 100000., 1.)))
                        .when(matches!(edit.target, Target::Motion { motion: Motion::Repeat | Motion::Random, .. } | Target::EffectMotion { motion: Motion::Repeat | Motion::Random, .. }),
                        |input| input.on_scroll_wheel(crate::wheel::field(cx, &edit.input, 0., 100000., 1.)))
                        .child(edit.input.clone())
                ))
                .children(edit.error.as_ref().map(|error| div().child(error.clone())))
                .child(div().flex().justify_end().gap(px(6.))
                    .child(file_button("キャンセル", "cancel-field", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                    .child(file_button("OK", "apply-field", palette, cx.listener(|view, _, window, cx| apply(view, window, cx))))))))
}
