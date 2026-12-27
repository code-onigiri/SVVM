use super::*;
#[derive(Default, PartialEq)]
pub(crate) struct State {
    angles: [f32; 2],
    pan: [f32; 2],
    zoom: f32,
    ortho: bool,
    wire: bool,
    xray: bool,
    grid: bool,
    frame: bool,
    lights: bool,
    drag: Option<Point<Pixels>>,
}
impl State {
    pub(crate) fn active(&self) -> bool {
        self.angles != [0.; 2]
            || self.pan != [0.; 2]
            || self.zoom != 0.
            || self.ortho
            || self.wire
            || self.xray
    }
    pub(crate) fn apply(&self, project: &mut Project) {
        let data = serde_json::json!([
            self.angles[0],
            self.angles[1],
            self.zoom.exp2(),
            self.pan[0],
            self.pan[1],
            self.ortho,
            self.wire,
            self.xray
        ]);
        for clip in project
            .tracks
            .iter_mut()
            .flat_map(|t| &mut t.clips)
            .filter(|c| is_native_model(c))
        {
            if let Ok(value) = model_data_mut(clip) {
                value["_svvm_view"] = data.clone()
            }
        }
    }
}
pub(super) fn key(
    view: &mut Gallery,
    key: &str,
    shift: bool,
    alt: bool,
    cx: &mut Context<Gallery>,
) -> bool {
    let n = &mut view.mesh_ui.nav;
    match key {
        "0" | "kp_0" => *n = State::default(),
        "1" | "kp_1" => n.angles = [if shift { 180. } else { 0. }, 0.],
        "3" | "kp_3" => n.angles = [if shift { -90. } else { 90. }, 0.],
        "7" | "kp_7" => n.angles = [0., if shift { -90. } else { 90. }],
        "5" | "kp_5" => n.ortho = !n.ortho,
        "z" if alt => n.xray = !n.xray,
        "z" => n.wire = !n.wire,
        "grid" => n.grid = !n.grid,
        "frame" => n.frame = !n.frame,
        "lights" => n.lights = !n.lights,
        "+" => n.zoom = (n.zoom + 0.25).min(5.),
        "-" => n.zoom = (n.zoom - 0.25).max(-5.),
        "f" => {
            let Some((_, c)) = crate::selected_clip_in_project(view) else {
                return false;
            };
            let t = view.project.current_frame;
            let pos = [-c.value_at(AXES[0], t), c.value_at(AXES[1], t)];
            view.mesh_ui.nav.angles = [0.; 2];
            view.mesh_ui.nav.zoom = 0.;
            view.mesh_ui.nav.pan = pos;
        }
        _ => return false,
    }
    schedule_preview(view, cx);
    cx.notify();
    true
}
pub(super) fn panel(view: &Gallery, _: &Clip, p: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let n = &view.mesh_ui.nav;
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child("中ドラッグで周回 ・ Shift＋中ドラッグで平行移動");
    for row in [
        vec![
            ("1", "正面", false),
            ("3", "側面", false),
            ("7", "上面", false),
            ("f", "注目", false),
            ("0", "同期・リセット", false),
        ],
        vec![
            ("5", "平行投影", n.ortho),
            ("z", "ワイヤー", n.wire),
            ("alt-z", "透過", n.xray),
            ("+", "拡大", false),
            ("-", "縮小", false),
        ],
        vec![
            ("grid", "グリッド", n.grid),
            ("frame", "カメラ枠", n.frame),
            ("lights", "光源", n.lights),
        ],
    ] {
        let mut line = div().flex().flex_wrap().gap(px(3.));
        for (k, name, selected) in row {
            line = line.child(action_button(
                k,
                name,
                name,
                p,
                true,
                selected,
                cx,
                move |v, _, cx| {
                    key(
                        v,
                        if k == "alt-z" { "z" } else { k },
                        false,
                        k == "alt-z",
                        cx,
                    );
                },
            ));
        }
        body = body.child(line);
    }
    for (i, (label, value)) in [
        ("水平角", n.angles[0]),
        ("垂直角", n.angles[1]),
        ("移動 X", n.pan[0]),
        ("移動 Y", n.pan[1]),
        ("倍率 %", 100. * n.zoom.exp2()),
    ]
    .into_iter()
    .enumerate()
    {
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(label)
                .child(field(
                    view,
                    ("view-param", i),
                    value.to_string(),
                    p,
                    cx,
                    move |v, t, cx| {
                        let value = crate::input_number(t)
                            .filter(|n| n.abs() <= 100000.)
                            .ok_or("範囲外です")?;
                        let n = &mut v.mesh_ui.nav;
                        match i {
                            0 | 1 => n.angles[i] = value,
                            2 | 3 => n.pan[i - 2] = value,
                            _ if (3.125..=3200.).contains(&value) => n.zoom = (value / 100.).log2(),
                            _ => return Err("3.125～3200%を指定してください"),
                        };
                        schedule_preview(v, cx);
                        Ok(())
                    },
                )),
        );
    }
    body
}
pub(super) fn overlay(view: &Gallery, _: &Clip, _: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let n = &view.mesh_ui.nav;
    let grid = n.grid;
    let frame = n.frame;
    let mut layer = div().absolute().inset_0();
    if grid || frame {
        layer = layer.child(
            gpui::canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    let mut path = gpui::PathBuilder::stroke(px(1.));
                    for i in 1..20 {
                        if grid || frame && matches!(i, 1 | 19) {
                            let x = b.size.width * (i as f32 / 20.);
                            let y = b.size.height * (i as f32 / 20.);
                            path.move_to(b.origin + point(x, px(0.)));
                            path.line_to(b.origin + point(x, b.size.height));
                            path.move_to(b.origin + point(px(0.), y));
                            path.line_to(b.origin + point(b.size.width, y));
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgba(0xe0f0ff55));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }
    if n.lights {
        for c in view
            .project
            .tracks
            .iter()
            .filter(|t| t.visible)
            .flat_map(|t| &t.clips)
            .filter(|c| {
                !c.hidden
                    && c.ymmp_opaque
                        .as_ref()
                        .and_then(|o| o.shape.as_ref())
                        .is_some_and(|s| s.shape_type2.contains("D3DLightShapePlugin"))
            })
        {
            let t = view.project.current_frame;
            if t >= c.start_frame && t < c.start_frame + c.duration_frames {
                layer = layer.child(
                    div()
                        .absolute()
                        .left(gpui::relative(
                            0.5 + c.value_at(AXES[0], t) / view.project.width as f32,
                        ))
                        .top(gpui::relative(
                            0.5 + c.value_at(AXES[1], t) / view.project.height as f32,
                        ))
                        .text_color(rgb(0xffcb46))
                        .child(format!("☀ {}", c.name)),
                )
            }
        }
    }
    layer
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|v, e: &MouseDownEvent, _, cx| {
                v.mesh_ui.nav.drag = Some(e.position);
                cx.stop_propagation()
            }),
        )
        .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
            let n = &mut v.mesh_ui.nav;
            if e.pressed_button != Some(MouseButton::Middle) {
                n.drag = None;
                return;
            }
            let Some(old) = n.drag else { return };
            n.drag = Some(e.position);
            let d = e.position - old;
            let dx = f32::from(d.x);
            let dy = f32::from(d.y);
            if e.modifiers.shift {
                n.pan[0] += dx;
                n.pan[1] -= dy
            } else {
                n.angles[0] += dx * 0.5;
                n.angles[1] += dy * 0.5;
            }
            crate::queue_preview(v, false, cx);
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(|v, _, _, _| v.mesh_ui.nav.drag = None),
        )
}
