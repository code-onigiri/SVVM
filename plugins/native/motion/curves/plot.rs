use super::*;
use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, point, rgba};
const W: f32 = 450.;
const H: f32 = 202.;
const PAD: f32 = 12.;
pub(super) fn color(i: usize) -> gpui::Rgba {
    rgba(
        [
            0x348bd5ff, 0xcf692eff, 0x399a65ff, 0xc64476ff, 0x9966cdff, 0x159cafff,
        ][i % 6],
    )
}
#[derive(Clone, Copy)]
struct Axis {
    left: f64,
    span: f64,
    low: f32,
    range: f32,
}
impl Axis {
    fn xy(self, f: u64, v: f32) -> Point<Pixels> {
        point(
            px(PAD + ((f as f64 - self.left) / self.span) as f32 * (W - 2. * PAD)),
            px(H - PAD - (v - self.low) / self.range * (H - 2. * PAD)),
        )
    }
    fn frame(self, x: Pixels) -> u64 {
        (self.left + self.span * f64::from((f32::from(x) - PAD) / (W - 2. * PAD)))
            .round()
            .max(0.) as u64
    }
    fn value(self, y: Pixels) -> f32 {
        self.low + self.range * (H - PAD - f32::from(y)) / (H - 2. * PAD)
    }
}
#[derive(Clone, Copy)]
enum Drag {
    Pan(Point<Pixels>, [f32; 2]),
    Keys(Point<Pixels>, i64, f32),
}
pub(super) struct Plot {
    zoom: [f32; 2],
    pan: [f32; 2],
    speed: bool,
    solo: bool,
    drag: Option<Drag>,
    origin: std::cell::Cell<Point<Pixels>>,
}
impl Default for Plot {
    fn default() -> Self {
        Self {
            zoom: [1.; 2],
            pan: [0.; 2],
            speed: false,
            solo: false,
            drag: None,
            origin: Default::default(),
        }
    }
}
impl Plot {
    pub(super) fn reset_vertical(&mut self) {
        self.pan[1] = 0.;
        self.zoom[1] = 1.;
        self.drag = None
    }
}
fn shift(
    keys: &[Keyframe],
    selection: &[u64],
    dt: i64,
    dv: f32,
    start: u64,
    end: u64,
) -> Result<Vec<Keyframe>, String> {
    let mut out = keys.to_vec();
    for k in &mut out {
        if selection.binary_search(&k.frame).is_ok() {
            k.frame = k
                .frame
                .checked_add_signed(dt)
                .filter(|f| (start..=end).contains(f))
                .ok_or("アイテムの範囲外です")?;
            k.value += dv;
        }
    }
    if out.windows(2).any(|p| p[0].frame >= p[1].frame) {
        return Err("他のキーを越えて移動できません".into());
    }
    Ok(out)
}
fn sample(c: &Clip, p: Property, f: u64, speed: bool, fps: f32) -> f32 {
    if !speed {
        return c.value_at(p, f);
    }
    let prev = f.saturating_sub(1).max(c.start_frame);
    let next = f.saturating_add(1).min(c.start_frame + c.duration_frames);
    (c.value_at(p, next) - c.value_at(p, prev)) * fps / next.saturating_sub(prev).max(1) as f32
}
fn finish(v: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(e) = &mut v.curves else { return };
    let drag = e.plot.drag.take();
    let Some(Drag::Keys(_, dt, dv)) = drag else {
        return;
    };
    if dt == 0 && dv == 0. {
        return;
    }
    let Some((_, c)) = selected_clip_in_project(v) else {
        return;
    };
    let e = v.curves.as_ref().unwrap();
    let p = e.property;
    let start = c.start_frame;
    let end = start + c.duration_frames;
    let edit = shift(c.keyframes(p), &e.selection, dt, dv, start, end).map(|keys| {
        EditCommand::SetPropertyAnimation {
            clip_id: c.id,
            property: p,
            keys,
            base: None,
        }
    });
    if commit(v, edit, cx) {
        let e = v.curves.as_mut().unwrap();
        for f in &mut e.selection {
            *f = f.saturating_add_signed(dt)
        }
        let frame = e.selection.first().copied().unwrap_or(start);
        select(v, p, frame, cx)
    }
}
pub(super) fn panel(
    v: &Gallery,
    c: &Clip,
    e: &Edit,
    p: Palette,
    cx: &mut Context<Gallery>,
) -> gpui::Div {
    let start = c.start_frame;
    let end = start + c.duration_frames;
    let duration = c.duration_frames.max(1) as f64;
    let plot = &e.plot;
    let speed = plot.speed;
    let prop = e.property;
    let span = duration / f64::from(plot.zoom[0]);
    let left = start as f64 + duration * f64::from(plot.pan[0]);
    let fps = v.project.frame_rate_num as f32 / v.project.frame_rate_den as f32;
    let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut curves = vec![];
    let mut dots = vec![];
    for (i, &(property, _)) in PROPERTIES.iter().enumerate() {
        if property != prop
            && (plot.solo || !c.supports_property(property) || c.keyframes(property).is_empty())
        {
            continue;
        }
        let steps = span.ceil().clamp(1., W as f64) as usize;
        let mut line = Vec::with_capacity(steps + 1);
        for k in 0..=steps {
            let f = (left + span * k as f64 / steps as f64)
                .round()
                .clamp(start as f64, end as f64) as u64;
            let value = sample(c, property, f, speed, fps);
            min = min.min(value);
            max = max.max(value);
            line.push((f, value));
        }
        curves.push((i, property == prop, line));
        let keys = c.keyframes(property);
        let first = keys.partition_point(|key| key.frame < left.floor() as u64);
        for k in keys[first..]
            .iter()
            .take_while(|k| k.frame <= (left + span).ceil() as u64)
        {
            let value = if speed {
                sample(c, property, k.frame, true, fps)
            } else {
                k.value
            };
            min = min.min(value);
            max = max.max(value);
            let selected = property == prop && e.selection.binary_search(&k.frame).is_ok();
            dots.push((i, property, k.frame, value, selected));
        }
    }
    let full = (max - min).max(1.) * 1.18;
    let range = full / plot.zoom[1];
    let axis = Axis {
        left,
        span,
        low: (min + max) * 0.5 - range * 0.5 + plot.pan[1] * full,
        range,
    };
    let play = v.project.current_frame;
    let drag = plot.drag;
    let owner = cx.weak_entity();
    let hits = std::rc::Rc::new(dots);
    let painted = hits.clone();
    let graph = div()
        .id("channel-graph")
        .relative()
        .w(px(W))
        .h(px(H))
        .overflow_hidden()
        .border_1()
        .border_color(p.border)
        .bg(p.input)
        .child(
            gpui::canvas(
                move |b, _, cx| {
                    if let Some(v) = owner.upgrade()
                        && let Some(e) = &v.read(cx).curves
                    {
                        e.plot.origin.set(b.origin)
                    }
                },
                move |b, _, w, _| {
                    let mut grid = gpui::PathBuilder::stroke(px(1.));
                    for i in 0..=4 {
                        let x = px(PAD + (W - 2. * PAD) * i as f32 / 4.);
                        let y = px(PAD + (H - 2. * PAD) * i as f32 / 4.);
                        grid.move_to(b.origin + point(x, px(PAD)));
                        grid.line_to(b.origin + point(x, px(H - PAD)));
                        grid.move_to(b.origin + point(px(PAD), y));
                        grid.line_to(b.origin + point(px(W - PAD), y));
                    }
                    if let Ok(path) = grid.build() {
                        w.paint_path(path, p.border)
                    }
                    for (i, active, line) in &curves {
                        let mut path = gpui::PathBuilder::stroke(px(if *active { 2. } else { 1. }));
                        for (index, &(f, val)) in line.iter().enumerate() {
                            let pos = b.origin + axis.xy(f, val);
                            if index == 0 {
                                path.move_to(pos)
                            } else {
                                path.line_to(pos)
                            }
                        }
                        if let Ok(path) = path.build() {
                            w.paint_path(path, color(*i))
                        }
                    }
                    let x = axis.xy(play, 0.).x;
                    if x >= px(PAD) && x <= px(W - PAD) {
                        w.paint_quad(gpui::fill(
                            gpui::Bounds::new(
                                b.origin + point(x, px(0.)),
                                gpui::size(px(1.), px(H)),
                            ),
                            p.foreground,
                        ))
                    }
                    for &(i, _, frame, value, selected) in painted.iter() {
                        let (f, val) = if selected && let Some(Drag::Keys(_, dt, dv)) = drag {
                            (frame.saturating_add_signed(dt), value + dv)
                        } else {
                            (frame, value)
                        };
                        let pos = b.origin + axis.xy(f, val);
                        let r = px(if selected { 5. } else { 3. });
                        w.paint_quad(gpui::fill(
                            gpui::Bounds::new(pos - point(r, r), gpui::size(r * 2., r * 2.)),
                            if selected { p.foreground } else { color(i) },
                        ));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|v, event: &MouseDownEvent, _, cx| {
                if let Some(e) = &mut v.curves {
                    e.plot.drag = Some(Drag::Pan(event.position, e.plot.pan));
                    cx.stop_propagation()
                }
            }),
        )
        .on_mouse_move(cx.listener(move |v, event: &MouseMoveEvent, _, cx| {
            let Some(e) = &mut v.curves else { return };
            let plot = &mut e.plot;
            match (plot.drag, event.pressed_button) {
                (Some(Drag::Pan(origin, pan)), Some(MouseButton::Middle)) => {
                    let d = event.position - origin;
                    plot.pan[0] = (pan[0] - f32::from(d.x) / (W - 2. * PAD) / plot.zoom[0])
                        .clamp(0., 1. - 1. / plot.zoom[0]);
                    plot.pan[1] = pan[1] + f32::from(d.y) / (H - 2. * PAD) / plot.zoom[1]
                }
                (Some(Drag::Keys(origin, _, _)), Some(MouseButton::Left)) => {
                    let d = event.position - origin;
                    let dt =
                        (f64::from(f32::from(d.x)) * span / f64::from(W - 2. * PAD)).round() as i64;
                    let dv = if speed {
                        0.
                    } else {
                        -f32::from(d.y) * axis.range / (H - 2. * PAD)
                    };
                    plot.drag = Some(Drag::Keys(origin, dt, dv));
                }
                _ => {
                    plot.drag = None;
                    return;
                }
            }
            cx.notify()
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, cx| finish(v, cx)))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|v, _, _, cx| finish(v, cx)))
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(|v, _, _, _| {
                if let Some(e) = &mut v.curves {
                    e.plot.drag = None
                }
            }),
        )
        .on_scroll_wheel(cx.listener(|v, event: &gpui::ScrollWheelEvent, _, cx| {
            let Some(e) = &mut v.curves else { return };
            let plot = &mut e.plot;
            let i = usize::from(event.modifiers.control);
            let d = event.delta.pixel_delta(px(20.));
            let old = plot.zoom[i];
            let new = (old * (f32::from(d.y + d.x) * 0.005).exp()).clamp(1., 64.);
            let mouse = event.position - plot.origin.get();
            let anchor = if i == 0 {
                (f32::from(mouse.x) - PAD) / (W - 2. * PAD)
            } else {
                0.5 - (f32::from(mouse.y) - PAD) / (H - 2. * PAD)
            };
            plot.pan[i] += anchor * (1. / old - 1. / new);
            plot.zoom[i] = new;
            plot.pan[0] = plot.pan[0].clamp(0., 1. - 1. / plot.zoom[0]);
            cx.stop_propagation();
            cx.notify()
        }));
    let mut graph = graph;
    for button in [MouseButton::Left, MouseButton::Right] {
        let hits = hits.clone();
        graph = graph.on_mouse_down(
            button,
            cx.listener(move |v, event: &MouseDownEvent, _, cx| {
                let Some(e) = &v.curves else { return };
                let local = event.position - e.plot.origin.get();
                let hit = hits
                    .iter()
                    .filter_map(|&(_, property, f, value, _)| {
                        let delta = axis.xy(f, value) - local;
                        let distance = f32::from(delta.x).hypot(f32::from(delta.y));
                        (distance <= 9.).then_some((property, f, distance))
                    })
                    .min_by(|a, b| {
                        a.2.total_cmp(&b.2)
                            .then_with(|| (a.0 != prop).cmp(&(b.0 != prop)))
                    });
                if let Some((property, f, _)) = hit {
                    select(v, property, f, cx);
                    let e = v.curves.as_mut().unwrap();
                    if event.modifiers.shift {
                        match e.selection.binary_search(&f) {
                            Ok(i) => {
                                e.selection.remove(i);
                            }
                            Err(i) => e.selection.insert(i, f),
                        }
                    } else if !e.selection.contains(&f) {
                        e.selection = vec![f]
                    }
                    if button == MouseButton::Right {
                        interpolate(v, Mode::Bezier(LINEAR), cx)
                    } else if e.selection.contains(&f) {
                        e.plot.drag = Some(Drag::Keys(event.position, 0, 0.))
                    }
                } else if button == MouseButton::Left {
                    let frame = axis.frame(local.x).clamp(start, end);
                    if event.click_count >= 2 {
                        let value = if speed {
                            v.project
                                .value_at(e.clip_id, prop, frame)
                                .unwrap_or_default()
                        } else {
                            axis.value(local.y)
                        };
                        let command = EditCommand::SetKeyframe {
                            clip_id: e.clip_id,
                            property: prop,
                            frame,
                            value: Some(value),
                        };
                        if commit(v, Ok(command), cx) {
                            select(v, prop, frame, cx);
                            v.curves.as_mut().unwrap().selection = vec![frame]
                        }
                    } else {
                        v.curves.as_mut().unwrap().selection.clear();
                        crate::set_playhead(v, frame, cx);
                        select(v, prop, frame, cx)
                    }
                }
                cx.stop_propagation();
                cx.notify()
            }),
        );
    }
    let mut header = div().flex().gap(px(4.)).items_center();
    for (i, label) in ["値", "速度 / 秒", "単独表示", "全体表示", "選択キーを削除"]
        .into_iter()
        .enumerate()
    {
        header = header.child(
            file_button(
                label,
                ("plot-action", i),
                p,
                cx.listener(move |v, _, _, cx| {
                    let Some(e) = &mut v.curves else { return };
                    match i {
                        0 | 1 => {
                            e.plot.speed = i == 1;
                            e.plot.reset_vertical()
                        }
                        2 => {
                            e.plot.solo = !e.plot.solo;
                            e.plot.reset_vertical()
                        }
                        3 => {
                            e.plot.zoom = [1.; 2];
                            e.plot.pan = [0.; 2]
                        }
                        _ => delete(v, cx),
                    }
                    cx.notify()
                }),
            )
            .when(i == usize::from(speed) || i == 2 && plot.solo, |b| {
                b.bg(p.selected)
            }),
        )
    }
    let summary = if let Some(&frame) = e.selection.first() {
        let (dt, dv) = if let Some(Drag::Keys(_, dt, dv)) = drag {
            (dt, dv)
        } else {
            (0, 0.)
        };
        format!(
            "{} 点選択　{}f　{:.3}",
            e.selection.len(),
            frame.saturating_add_signed(dt),
            sample(c, prop, frame, speed, fps) + dv
        )
    } else {
        format!(
            "{}f　{:.3}",
            play,
            sample(c, prop, play.clamp(start, end), speed, fps)
        )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(header)
        .child(graph)
        .child(
            div()
                .flex()
                .justify_between()
                .child(format!(
                    "{:.0}–{:.0}f　{:.2}〜{:.2}",
                    left,
                    left + span,
                    axis.low,
                    axis.low + range
                ))
                .child(summary),
        )
        .child(
            div().text_color(p.muted).child(
                "ダブルクリックで追加・右クリックでベジェ・Shiftで複数選択・中ドラッグで移動",
            ),
        )
        .child(
            div()
                .text_color(p.muted)
                .child("ホイールで時間軸、Ctrl＋ホイールで縦軸を拡縮"),
        )
}
#[test]
fn drag_keeps_interpolation_and_never_overwrites_adjacent_keys() {
    let keys = [1, 3, 7].map(|frame| Keyframe {
        frame,
        value: 3.,
        interpolation: Mode::Elastic(FadeMode::Out),
    });
    let moved = shift(&keys, &[1, 3], 2, 1., 0, 10).unwrap();
    assert_eq!(
        (moved[1].frame, moved[1].value, moved[1].interpolation),
        (5, 4., keys[1].interpolation)
    );
    assert_eq!(moved[2], keys[2]);
    assert!(shift(&keys, &[1, 3], 4, 0., 0, 10).is_err());
    assert!(shift(&keys, &[1], -2, 0., 0, 10).is_err());
}
