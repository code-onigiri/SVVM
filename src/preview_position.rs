use super::{Gallery, schedule_preview};
mod motion;
mod rotation;
use crate::document::{ClipKind, EditCommand, ItemReplacement, PositionValue, Project, TransformProperty};
use svvm_core::animation::Keyframe;
use gpui::{Context, DispatchPhase, HitboxBehavior, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, div, point, prelude::*, px, rgb, rgba};

const AXES: [TransformProperty; 2] = [TransformProperty::PositionX, TransformProperty::PositionY];
const HANDLES: [(Mode, f32, f32, &str, &str); 3] = [
    (Mode::Move, 0., 0., "✥", "移動"),
    (Mode::Scale, 36., 0., "↔", "拡大・縮小"),
    (Mode::Rotate, 0., -36., "↻", "回転"),
];

#[derive(Clone, Copy)]
enum Mode { Move, Scale, Rotate, Depth, RotateLocal(rotation::Axis) }

enum Gesture {
    Line { start: Point<Pixels>, node: usize, handle: usize, scale: f32, angle: f32, flip: f32, animate: bool },
    Mesh { start: Point<Pixels>, index: usize, node: usize, scale: f32, angle: f32, flip: f32 },
    Move { start: Point<Pixels>, zoom: f32, projection: f32, targets: [Vec<f32>; 2] },
    Scale { center: Point<Pixels>, radius: f32 },
    Rotate { center: Point<Pixels>, previous: Point<Pixels>, angle: f32 },
    Depth { start: Point<Pixels>, zoom: f32, projection: f32 },
    RotateLocal { center: Point<Pixels>, previous: Point<Pixels>, angle: f32, axis: rotation::Axis },
}

pub(super) struct Drag {
    clip_id: u64,
    frame: u64,
    gesture: Gesture,
    // x, y, scale, rotation Z, position Z, local rotation X, local rotation Y
    original: [f32; 7],
    target: [f32; 7],
    motion: Option<(motion::Recorder, std::time::Instant, u64)>,
}

impl Drag {
    pub(super) fn command(&self, project: &Project) -> Option<EditCommand> {
        if self.target == self.original { return None; }
        let clip = project.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == self.clip_id)?;
        if clip.preview_locked { return None; }
        if let Some(run) = crate::clip_selection::portrait_run(project, self.clip_id) {
            match self.gesture {
                Gesture::Move { .. } => return Some(EditCommand::ReplaceItemFields { changes: run.iter().map(|pose| {
                    (pose.id, ItemReplacement::ImagePlacement {
                        x: self.target[0], y: self.target[1], scale: pose.scale,
                    })
                }).collect() }),
                Gesture::Scale { .. } => return Some(EditCommand::ReplaceItemFields { changes: run.iter().map(|pose| {
                    (pose.id, ItemReplacement::ImagePlacement {
                        x: pose.position_x, y: pose.position_y, scale: self.target[2],
                    })
                }).collect() }),
                Gesture::Rotate { .. } => return Some(EditCommand::SetTransformGroup {
                    property: TransformProperty::Rotation,
                    frame: self.frame,
                    edits: run.iter().map(|pose| (pose.id, PositionValue::Static(self.target[3]))).collect(),
                }),
                Gesture::Mesh { .. } | Gesture::Line { .. } | Gesture::Depth { .. } | Gesture::RotateLocal { .. } => {}
            }
        }
        let scalar = match self.gesture {
            Gesture::Line { node, handle, animate, .. } => {
                let shape = clip.geometry()?;
                let mut path = clip.line_path.clone().unwrap_or_else(|| Box::new(crate::document::LinePath::straight(shape.width)));
                let point = path.points.get_mut(node)?;
                let sampled = point.at(self.frame);
                let [x, y, angle, ..] = sampled;
                let mut set = |i: usize, value: f32| {
                    if value == sampled[i] { return Some(()); }
                    if !animate {
                        let translate = |v: f32| (v + (value - sampled[i])).clamp(if i < 3 { -100000. } else { 0. }, 100000.);
                        point.values[i] = translate(point.values[i]);
                        for key in &mut point.channels[i] { key.value = translate(key.value); }
                        return Some(());
                    }
                    if point.channels[i].is_empty() {
                        point.channels[i] = [clip.start_frame, clip.start_frame + clip.duration_frames]
                            .map(|frame| Keyframe { frame, value: point.values[i], interpolation: Default::default() }).to_vec();
                    }
                    point.set(i, self.frame, value).ok()
                };
                if handle == 0 {
                    for i in 0..2 {
                        if self.target[i] != self.original[i] { set(i, self.target[i])?; }
                    }
                } else {
                    let sign = if handle == 1 { -1. } else { 1. };
                    let dx = (self.target[0] - x) * sign;
                    let dy = (self.target[1] - y) * sign;
                    let length = dx.hypot(dy);
                    if length > 0. {
                        let delta = (dy.atan2(dx).to_degrees() - angle + 180.).rem_euclid(360.) - 180.;
                        set(2, (angle + delta).clamp(-100000., 100000.))?;
                    }
                    set(2 + handle, length.min(100000.))?;
                }
                let [w, h] = crate::shape_raster::path::size(&path, self.frame, clip.geometry_at(self.frame)?.line_thickness);
                crate::shape_raster::validate_size(w, h).ok()?;
                return Some(EditCommand::SetLinePath { clip_id: self.clip_id, path: Some(path) });
            }
            Gesture::Mesh { index, node, .. } => {
                let mut effects = clip.effects.clone();
                let effect = effects.get_mut(index)?;
                for i in 0..2 {
                    if self.target[i] != self.original[i] {
                        super::effect_editor::set_parameter(effect, 1 + 2 * node + i, self.target[i], self.frame).ok()?;
                    }
                }
                return Some(EditCommand::SetClipEffects { clip_id: self.clip_id, effects });
            }
            Gesture::Move { .. } => None,
            Gesture::Scale { .. } => Some((2, TransformProperty::Scale, &clip.scale_keyframes)),
            Gesture::Rotate { .. } => Some((3, TransformProperty::Rotation, &clip.rotation_keyframes)),
            Gesture::Depth { .. } => Some((4, TransformProperty::PositionZ, &clip.z_keyframes)),
            Gesture::RotateLocal { axis, .. } => {
                let index = axis.index();
                let delta = self.target[index] - self.original[index];
                if delta == 0. { return None; }
                let track = project.tracks.iter()
                    .find(|track| track.clips.iter().any(|clip| clip.id == self.clip_id))?;
                let mut edited = clip.clone();
                if !rotation::offset(&mut edited, axis, delta) { return None; }
                return Some(EditCommand::ReplaceClips {
                    remove: vec![(track.id, self.clip_id)],
                    insert: vec![(track.id, edited)],
                    moves: Default::default(),
                });
            }
        };
        if let Some((i, property, keys)) = scalar {
            let value = self.target[i];
            return Some(if keys.is_empty() {
                EditCommand::SetTransform { clip_id: Some(self.clip_id), property, value }
            } else {
                EditCommand::SetKeyframe { clip_id: self.clip_id, property, frame: self.frame, value: Some(value) }
            });
        }
        let keyframes = [&clip.position_x_keyframes, &clip.position_y_keyframes];
        let axes = std::array::from_fn(|i| {
            let value = self.target[i];
            if value == self.original[i] { return None; }
            let keys = keyframes[i];
            Some(if keys.is_empty() {
                PositionValue::Static(value)
            } else {
                let interpolation = keys.iter().find(|key| key.frame == self.frame)
                    .or_else(|| keys.first().filter(|key| matches!(key.interpolation, svvm_core::animation::InterpolationMode::GlobalEasing(_))))
                    .map_or_else(Default::default, |key| key.interpolation);
                PositionValue::Animated(Some(Keyframe { frame: self.frame, value, interpolation }))
            })
        });
        Some(EditCommand::SetClipPosition { clip_id: self.clip_id, frame: self.frame, axes })
    }

    pub(super) fn motion_position(&self) -> [f32; 2] { [self.target[0], self.target[1]] }

    fn update_target(&mut self, mouse: Point<Pixels>, snap: bool) -> bool {
        let old = self.target;
        match &mut self.gesture {
            Gesture::Line { start, scale, angle, flip, .. } | Gesture::Mesh { start, scale, angle, flip, .. } => {
                let delta = mouse - *start;
                let (dx, dy) = (f32::from(delta.x) / *scale, f32::from(delta.y) / *scale);
                let (sin, cos) = angle.sin_cos();
                self.target[0] = (self.original[0] + *flip * (dx*cos + dy*sin)).clamp(-100000., 100000.);
                self.target[1] = (self.original[1] + dy*cos - dx*sin).clamp(-100000., 100000.);
            }
            Gesture::Move { start, zoom, projection, targets } => {
                let delta = mouse - *start;
                for (i, delta) in [delta.x, delta.y].into_iter().enumerate() {
                    let raw = self.original[i] + f32::from(delta) / (*zoom * *projection);
                    let value = if snap {
                        nearest(raw * *projection, targets[i].iter().copied(), 4. / *zoom) / *projection
                    } else { raw };
                    self.target[i] = AXES[i].clamp(value);
                }
            }
            Gesture::Scale { center, radius } => {
                let ratio = length(mouse - *center) / *radius;
                let original = self.original[2];
                let sensitivity = if original == 0. { 100. } else { original };
                self.target[2] = TransformProperty::Scale.clamp(original + sensitivity * (ratio - 1.));
            }
            Gesture::Rotate { center, previous, angle } => {
                if accumulate_angle(*center, previous, angle, mouse) {
                    let raw = self.original[3] + *angle;
                    let value = if snap && *angle != 0. { nearest(raw, [(raw / 15.).round() * 15.], 3.) } else { raw };
                    self.target[3] = TransformProperty::Rotation.clamp(value);
                }
            }
            Gesture::Depth { start, zoom, projection } => {
                let delta = mouse - *start;
                let raw = self.original[4] - f32::from(delta.y) / (*zoom * *projection);
                self.target[4] = TransformProperty::PositionZ.clamp(raw);
            }
            Gesture::RotateLocal { center, previous, angle, axis } => {
                if accumulate_angle(*center, previous, angle, mouse) {
                    let index = (*axis).index();
                    let raw = self.original[index] + *angle;
                    let value = if snap && *angle != 0. { nearest(raw, [(raw / 15.).round() * 15.], 3.) } else { raw };
                    self.target[index] = TransformProperty::Rotation.clamp(value);
                }
            }
        }
        self.target != old
    }
}

fn length(point: Point<Pixels>) -> f32 {
    f32::from(point.x).hypot(f32::from(point.y))
}

fn accumulate_angle(center: Point<Pixels>, previous: &mut Point<Pixels>, angle: &mut f32, mouse: Point<Pixels>) -> bool {
    let next = mouse - center;
    if length(next) < 2. { return false; }
    let (x, y) = (f32::from(previous.x), f32::from(previous.y));
    let (a, b) = (f32::from(next.x), f32::from(next.y));
    *angle += (x * b - y * a).atan2(x * a + y * b).to_degrees();
    *previous = next;
    true
}

fn nearest(value: f32, targets: impl IntoIterator<Item = f32>, threshold: f32) -> f32 {
    let mut best = value;
    let mut distance = threshold;
    for candidate in targets {
        let offset = (candidate - value).abs();
        if offset < distance {
            best = candidate;
            distance = offset;
        }
    }
    best
}

fn projection_at(project: &Project, clip: &crate::document::Clip, frame: u64) -> Option<(f32, [f32; 2])> {
    let depth = clip.depth_at(frame);
    let Some(camera) = &project.camera else { return Some((depth.projection()?, [0., 0.])); };
    if camera.exclude_fixed_captions && clip.is_caption() || (camera.target_layer_start.is_some() || camera.target_layer_end.is_some())
        && project.tracks.iter().enumerate().any(|(i, t)| (camera.target_layer_start.is_some_and(|n| i < n)
            || camera.target_layer_end.is_some_and(|n| i > n)) && t.clips.iter().any(|c| c.id == clip.id)) {
        return Some((depth.projection()?, [0., 0.]));
    }
    svvm_core::camera::CameraView::new(camera, frame, project.width).perspective(depth.z)
}

fn controls_allowed(composite_enabled: bool, mesh: bool, locked: bool) -> bool {
    !locked && (!mesh || composite_enabled)
}

fn has_preview_item(project: &Project, clip: &crate::document::Clip, frame: u64) -> bool {
    let mesh = crate::gpu_preview::is_mesh(clip);
    !clip.hidden && !matches!(clip.kind, ClipKind::Audio) && frame >= clip.start_frame
        && frame < clip.start_frame.saturating_add(clip.duration_frames)
        && projection_at(project, clip, frame).is_some() && !clip.is_expression()
        && crate::portrait_timeline::active_base(project, clip, frame).is_none()
        && clip.portrait.as_ref().is_none_or(|p| !p.hide_when_no_speech
            || project.tracks.iter().filter(|t| t.visible).flat_map(|t| &t.clips).any(|voice| {
                !voice.hidden && voice.start_frame <= frame && frame < voice.start_frame.saturating_add(voice.duration_frames)
                    && voice.voice.as_ref().is_some_and(|line| line.character == p.character)
            }))
        && (mesh || matches!(clip.kind, ClipKind::Text) || clip.source.is_some() || clip.shape.is_some() || clip.scene_ref.is_some() || clip.layer_item.is_some())
}

fn move_targets(project: &Project, clip_id: u64, frame: u64, canvas: [f32; 2], zoom: f32, projection: f32, origin: [f32; 2], values: [f32; 7]) -> [Vec<f32>; 2] {
    let mut targets = std::array::from_fn(|i| {
        let edge = canvas[i] / (2. * zoom);
        let center = origin[i] * projection;
        vec![center, center - edge, center + edge, values[i] * projection]
    });
    // ponytail: anchors only; add rendered bounds when preview hit-testing exposes them.
    for clip in project.tracks.iter().filter(|track| track.visible).flat_map(|track| &track.clips) {
        if clip.id != clip_id && has_preview_item(project, clip, frame)
            && let Some((other, _)) = projection_at(project, clip, frame) {
            for (i, list) in targets.iter_mut().enumerate() {
                list.push((clip.value_at(AXES[i], frame) - origin[i]) * other + origin[i] * projection);
            }
        }
    }
    targets
}

pub(super) fn handle(view: &Gallery, canvas: [f32; 2], zoom: f32, cx: &mut Context<Gallery>) -> Option<impl IntoElement> {
    if view.is_playing || view.preview_image.is_none() { return None; }
    if !view.control_points.shows(view.preview_hovered, view.preview_position_drag.is_some()) {
        return None;
    }
    let (track_id, clip) = super::selected_clip_in_project(view)?;
    let frame = view.project.current_frame;
    let mesh = crate::gpu_preview::is_mesh(clip);
    let run = crate::clip_selection::portrait_run(&view.project, clip.id);
    if !controls_allowed(view.packages.enabled("composite"), mesh, clip.preview_locked)
        || !(has_preview_item(&view.project, clip, frame) || run.is_some_and(|poses| poses.iter().any(|pose| has_preview_item(&view.project, pose, frame))))
        || !view.project.tracks.iter().any(|track| track.id == track_id && track.visible)
    {
        return None;
    }
    let clip_id = clip.id;
    let (projection, origin) = projection_at(&view.project, clip, frame)?;
    let drag = view.preview_position_drag.as_ref().filter(|drag| drag.clip_id == clip_id
        && !matches!(drag.gesture, Gesture::Mesh { .. } | Gesture::Line { .. }));
    let values = drag.map_or_else(|| [
        clip.value_at(AXES[0], frame),
        clip.value_at(AXES[1], frame),
        clip.value_at(TransformProperty::Scale, frame),
        clip.value_at(TransformProperty::Rotation, frame),
        clip.value_at(TransformProperty::PositionZ, frame),
        rotation::sample(clip, frame, rotation::Axis::X).unwrap_or(0.),
        rotation::sample(clip, frame, rotation::Axis::Y).unwrap_or(0.),
    ], |drag| drag.target);
    let [x, y] = [0, 1].map(|i| canvas[i] / 2. + (values[i] - origin[i]) * projection * zoom);
    let scale = zoom * projection * values[2] / 100.;
    let plane_size = || {
        let full = [view.project.width as f32, view.project.height as f32];
        if let Some(shape) = clip.geometry_at(frame) {
            let (w, h) = crate::export::shape_size(clip, shape, &view.project, frame);
            Some([w, h])
        } else if let Some(path) = &clip.source && matches!(clip.kind, ClipKind::Video | ClipKind::Image) {
            let (width, height) = view.media_info(path)?.dimensions?;
            let [w, h] = [width as f32, height as f32];
            let fit = if clip.native_image_size { 1. } else { (full[0]/w).min(full[1]/h) };
            Some([w*fit, h*fit])
        } else {
            Some(full)
        }
    };
    if scale > 0. && let Some((index, effect)) = clip.effects.iter().enumerate()
        .filter(|(_, effect)| !effect.is_audio()).nth(view.effect_rows[0])
        && effect.enabled()
        && let crate::document::ClipEffect::Standard(data) = effect.base()
        && let Some([nx, ny]) = data.mesh_size
    {
        let [w, h] = plane_size()?;
        let angle = values[3].to_radians();
        let (sin, cos) = angle.sin_cos();
        let flip = if clip.flip_horizontal { -1. } else { 1. };
        return Some(div().absolute().inset_0().children((0..nx*ny).map(|node| {
            let offset = |axis: usize| {
                let p = 1 + 2*node + axis;
                let keys = effect.channel(p);
                if keys.is_empty() { data.values[p] } else { svvm_core::animation::sample_keys(keys, frame) }
            };
            let original = [offset(0), offset(1), 0., 0., 0., 0., 0.];
            let target = view.preview_position_drag.as_ref().filter(|drag| matches!(drag.gesture,
                Gesture::Mesh { node: n, index: i, .. } if n == node && i == index)).map_or(original, |drag| drag.target);
            let dx = ((node%nx) as f32 / (nx-1) as f32 * w - w/2. + target[0]) * scale * flip;
            let dy = ((node/nx) as f32 / (ny-1) as f32 * h - h/2. + target[1]) * scale;
            div().id(("mesh-node", node)).absolute().size(px(11.)).border_1().border_color(rgb(0xffffff))
                .left(px(x + dx*cos - dy*sin - 5.5)).top(px(y + dx*sin + dy*cos - 5.5))
                .bg(rgb(if node == view.mesh_point.min(nx*ny-1) { 0xe66b00 } else { 0x146bac }))
                .cursor(gpui::CursorStyle::OpenHand)
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    window.focus(&view.focus_handle);
                    view.mesh_point = node;
                    let gesture = Gesture::Mesh { start: event.position, index, node, scale, angle, flip };
                    view.preview_position_drag = Some(Drag { clip_id, frame, gesture, original, target: original, motion: None });
                    cx.stop_propagation();
                    cx.notify();
                }))
        })));
    }
    let editor = cx.weak_entity();
    let theme = view.theme;
    let mut layer = div().absolute().inset_0();
    if scale > 0. && clip.supports_line() {
        let angle = values[3].to_radians();
        let (sin, cos) = angle.sin_cos();
        let flip = if clip.flip_horizontal { -1. } else { 1. };
        let path = clip.line_path.as_deref();
        let count = path.map_or(2, |p| p.points.len());
        for node in 0..count {
            let [px0, py0, tangent, incoming, outgoing] = match path {
                Some(p) => p.points[node].at(frame),
                None => [clip.geometry()?.width * (node as f32 - 0.5), 0., 0., 0., 0.],
            };
            let (s, c) = tangent.to_radians().sin_cos();
            for (handle, offset) in [0., -incoming, outgoing].into_iter().enumerate() {
                if handle != 0 && (offset == 0. || !path.is_some_and(|p|
                    p.kind == crate::document::LineKind::CubicBezier && (p.closed ||
                        if handle == 1 { node > 0 } else { node + 1 < count }))) { continue; }
                let original = [px0 + c * offset, py0 + s * offset, 0., 0., 0., 0., 0.];
                let target = view.preview_position_drag.as_ref().filter(|drag| matches!(drag.gesture,
                    Gesture::Line { node: n, handle: h, .. } if node == n && handle == h)).map_or(original, |drag| drag.target);
                let dx = target[0] * scale * flip;
                let dy = target[1] * scale;
                let left = x + dx*cos - dy*sin - 5.5;
                let top = y + dx*sin + dy*cos - 5.5;
                if left < -11. || top < -11. || left > canvas[0] || top > canvas[1] { continue; }
                layer = layer.child(div().id(("line-node", node * 3 + handle)).absolute()
                    .size(px(11.)).border_1().border_color(rgb(0xffffff)).left(px(left)).top(px(top))
                    .bg(rgb(if handle == 0 { 0x146bac } else { 0xe66b00 })).cursor(gpui::CursorStyle::OpenHand)
                    .tooltip(move |_, cx| cx.new(|_| super::EditorTooltip {
                        text: "ドラッグで移動・Ctrl＋ドラッグでキーを追加".into(), theme,
                    }).into())
                    .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                        window.focus(&view.focus_handle);
                        let gesture = Gesture::Line { start: event.position, node, handle, scale, angle, flip,
                            animate: event.modifiers.control };
                        view.preview_position_drag = Some(Drag { clip_id, frame, gesture, original, target: original, motion: None });
                        cx.stop_propagation();
                        cx.notify();
                    })));
            }
        }
    }
    let mut base_handles = HANDLES;
    let mut handles = Vec::new();
    if mesh {
        handles.push((Mode::Depth, 0., 36., "Z", "Z方向に移動"));
        for (axis, dx, dy, icon, label) in [
            (rotation::Axis::X, -36., 0., "↻X", "ローカルX軸で回転"),
            (rotation::Axis::Y, 25.46, 25.46, "↻Y", "ローカルY軸で回転"),
        ] {
            if rotation::sample(clip, frame, axis).is_some() {
                handles.push((Mode::RotateLocal(axis), dx, dy, icon, label));
            }
        }
    }
    if let Some(drag) = drag {
        let label = match drag.gesture {
            Gesture::Move { .. } => format!("X {:.1}   Y {:.1}", values[0], values[1]),
            Gesture::Rotate { .. } => {
                let (sin, cos) = (values[3] - drag.original[3]).to_radians().sin_cos();
                for (_, dx, dy, ..) in base_handles.iter_mut().chain(&mut handles) {
                    (*dx, *dy) = (*dx * cos - *dy * sin, *dx * sin + *dy * cos);
                }
                format!("{:.1}°", values[3])
            }
            Gesture::Depth { .. } => format!("Z {:.1}", values[4]),
            Gesture::RotateLocal { axis, .. } => format!("{} {:.1}°", axis.name(), values[axis.index()]),
            Gesture::Scale { .. } => format!("{:.1}%", values[2]),
            Gesture::Line { .. } | Gesture::Mesh { .. } => unreachable!(),
        };
        // Draw source bounds in the UI thread; compositing may trail the pointer.
        if !mesh && !matches!(clip.kind, ClipKind::Text) && scale > 0. && let Some([w, h]) = plane_size() {
            let (sin, cos) = values[3].to_radians().sin_cos();
            layer = layer.child(gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
                let corner = |u: f32, v: f32| bounds.origin + point(
                    px(x + (u * w * cos - v * h * sin) * scale),
                    px(y + (u * w * sin + v * h * cos) * scale),
                );
                for (width, color) in [(3., 0x14141490), (1., 0xffffffef)] {
                    let mut outline = gpui::PathBuilder::stroke(px(width));
                    outline.move_to(corner(-0.5, -0.5));
                    outline.line_to(corner(0.5, -0.5));
                    outline.line_to(corner(0.5, 0.5));
                    outline.line_to(corner(-0.5, 0.5));
                    outline.close();
                    if let Ok(path) = outline.build() { window.paint_path(path, rgba(color)); }
                }
            }).absolute().inset_0());
        }
        let gap = if mesh || matches!(drag.gesture, Gesture::Rotate { .. }) { 54. } else { 14. };
        layer = layer.child(div().absolute().left(px(x + gap)).top(px(y + 14.))
            .bg(rgba(0x141414d0)).text_color(rgb(0xffffff)).text_size(px(12.))
            .px(px(5.)).py(px(2.)).whitespace_nowrap().child(label));
    }
    Some(layer.children(base_handles.into_iter().chain(handles).map(|(mode, dx, dy, icon, label)| {
        let offset = point(px(dx), px(dy));
        let drag_editor = editor.clone();
        let width = if matches!(mode, Mode::RotateLocal(_)) { 26. } else { 18. };
        div().id(label).absolute().left(px(x + dx - width / 2.)).top(px(y + dy - 9.))
            .w(px(width)).h(px(18.)).flex().items_center().justify_center().border_1()
            .border_color(rgb(0xffffff)).bg(rgba(0x141414b0)).text_color(rgb(0xffffff))
            .text_size(px(14.)).cursor(gpui::CursorStyle::OpenHand).child(icon)
            .when(drag.is_none(), |handle| handle.tooltip(move |_, cx| {
                cx.new(|_| super::EditorTooltip { text: label.into(), theme }).into()
            }))
            .child(gpui::canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |_, hitbox, window, _| {
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left
                            || !hitbox.is_hovered(window) { return; }
                        let center = hitbox.bounds.center() - offset;
                        let previous = event.position - center;
                        let _ = drag_editor.update(cx, |view, cx| {
                            window.focus(&view.focus_handle);
                            let gesture = match mode {
                                Mode::Move => Gesture::Move { start: event.position, zoom, projection,
                                    targets: if view.preview_snap {
                                        move_targets(&view.project, clip_id, frame, canvas, zoom, projection, origin, values)
                                    } else { Default::default() } },
                                Mode::Scale => Gesture::Scale { center, radius: length(previous).max(1.) },
                                Mode::Rotate => Gesture::Rotate { center, previous, angle: 0. },
                                Mode::Depth => Gesture::Depth { start: event.position, zoom, projection },
                                Mode::RotateLocal(axis) => Gesture::RotateLocal { center, previous, angle: 0., axis },
                            };
                            let motion = (matches!(mode, Mode::Move) && event.modifiers.alt).then(|| (
                                motion::Recorder::default(), std::time::Instant::now(),
                                view.project.tracks.iter().flat_map(|track| &track.clips)
                                    .find(|clip| clip.id == clip_id)
                                    .map_or(frame, |clip| clip.start_frame.saturating_add(clip.duration_frames).saturating_sub(1))
                            ));
                            let mut motion = motion;
                            if let Some((recorder, _, _)) = &mut motion {
                                recorder.record(frame, [values[0], values[1]]);
                            }
                            view.preview_position_drag = Some(Drag { clip_id, frame, gesture,
                                original: values, target: values, motion });
                            cx.stop_propagation();
                            cx.notify();
                        });
                    });
                },
            ).absolute().inset_0())
    })))
}

pub(super) fn update(view: &mut Gallery, event: &MouseMoveEvent, cx: &mut Context<Gallery>) {
    let Some(drag) = &mut view.preview_position_drag else { return };
    if event.pressed_button != Some(MouseButton::Left) {
        cancel(view, cx);
        return;
    }
    let changed = drag.update_target(event.position, view.preview_snap && !event.modifiers.shift);
    if let Some((recorder, started, last_frame)) = &mut drag.motion {
        let frame = motion::frame_at(drag.frame, started.elapsed(), view.project.frame_rate_num, view.project.frame_rate_den, *last_frame);
        recorder.record(frame, [drag.target[0], drag.target[1]]);
    }
    if changed {
        // Let the in-flight draft reach the screen even when input outruns rendering.
        super::queue_preview(view, false, cx);
        cx.notify();
    }
}

pub(super) fn cancel(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if view.preview_position_drag.take().is_some() {
        schedule_preview(view, cx);
        cx.notify();
    }
}

pub(super) fn finish(view: &mut Gallery, event: &MouseUpEvent, cx: &mut Context<Gallery>) {
    let Some(mut drag) = view.preview_position_drag.take() else { return };
    drag.update_target(event.position, view.preview_snap && !event.modifiers.shift);
    let allowed = view.project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| clip.id == drag.clip_id)
        .is_none_or(|clip| controls_allowed(view.packages.enabled("composite"), crate::gpu_preview::is_mesh(clip), clip.preview_locked));
    if !allowed {
        schedule_preview(view, cx);
        cx.notify();
        return;
    }
    if let Some((mut recorder, started, last_frame)) = drag.motion.take() {
        let frame = motion::frame_at(drag.frame, started.elapsed(), view.project.frame_rate_num, view.project.frame_rate_den, last_frame);
        recorder.record(frame, drag.motion_position());
        let result = recorder.command(&view.project, drag.clip_id, 1.)
            .ok_or_else(|| "記録できる座標がありません".to_owned())
            .and_then(|(command, summary)| view.history.execute(&mut view.project, command).map(|()| summary));
        match result {
            Ok(summary) => {
                super::schedule_autosave(view, cx);
                view.status = "軌跡を記録しました";
                view.motion_report = format!("{}　{summary}", view.status).into();
            }
            Err(error) => {
                super::report_project_error(view, "軌跡を記録できませんでした", error);
                schedule_preview(view, cx);
            }
        }
        cx.notify();
        return;
    }
    if let Some(command) = drag.command(&view.project) {
        if view.history.execute(&mut view.project, command).is_ok() {
            view.status = match drag.gesture {
                Gesture::Mesh { .. } => "メッシュの操作点を移動しました",
                Gesture::Line { .. } => "線の操作点を移動しました",
                Gesture::Move { .. } => "プレビュー上で位置を変更しました",
                Gesture::Scale { .. } => "プレビュー上で拡大率を変更しました",
                Gesture::Rotate { .. } => "プレビュー上で回転角を変更しました",
                Gesture::Depth { .. } => "プレビュー上で奥行きを変更しました",
                Gesture::RotateLocal { .. } => "プレビュー上でローカル回転角を変更しました",
            };
            super::schedule_autosave(view, cx);
            cx.notify();
            return;
        }
    }
    // Returning to the origin creates no edit, but a draft may still be visible.
    schedule_preview(view, cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::History;
    use svvm_core::animation::InterpolationMode;

    #[test]
    fn handles_follow_visible_speech_and_never_target_expression_images() {
        use crate::document::{PortraitClip, PortraitRole, VoiceLine, clip};
        let mut project = Project::sample();
        let mut image = clip(1, "portrait", 0, 30, ClipKind::Image);
        image.source = Some("image.png".into());
        image.portrait = Some(PortraitClip {
            character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: true,
        });
        let mut voice = clip(2, "voice", 10, 5, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "a".into(), spoken_text: "a".into(),
        custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None });
        project.tracks[0].clips = vec![voice];
        assert!(!has_preview_item(&project, &image, 9));
        assert!(has_preview_item(&project, &image, 10));
        assert!(!has_preview_item(&project, &image, 15));
        project.tracks[0].visible = false;
        assert!(!has_preview_item(&project, &image, 10));
        project.tracks[0].visible = true;
        image.portrait.as_mut().unwrap().role = PortraitRole::Expression;
        image.portrait.as_mut().unwrap().hide_when_no_speech = false;
        assert!(!has_preview_item(&project, &image, 10));
    }

    #[test]
    fn line_drag_animates_one_endpoint_and_undo_restores_width_based_geometry() {
        use crate::document::{Shape, ShapeKind, clip};
        let mut project = Project::sample();
        let mut item = clip(903, "line", 3, 10, ClipKind::Image);
        item.shape = Some(Shape { kind: ShapeKind::Line, width: 100., ..Default::default() });
        project.tracks[0].clips = vec![item];
        let mut drag = Drag { clip_id: 903, frame: 8,
            gesture: Gesture::Line { start: Point::default(), node: 1, handle: 0, scale: 2.,
                angle: 0., flip: -1., animate: true },
            original: [50., 0., 0., 0., 0., 0., 0.], target: [50., 0., 0., 0., 0., 0., 0.], motion: None };
        drag.update_target(point(px(-40.), px(0.)), false);
        let mut history = History::default();
        let edit = drag.command(&project).unwrap();
        history.execute(&mut project, edit).unwrap();
        let path = project.tracks[0].clips[0].line_path.as_ref().unwrap();
        assert_eq!(path.points[0].at(8)[0], -50.);
        assert_eq!(path.points[1].at(8)[0], 70.);
        assert_eq!(path.points[1].at(13)[0], 50.);
        assert!(path.points[1].channels[1].is_empty());
        if let Gesture::Line { animate, .. } = &mut drag.gesture { *animate = false; }
        drag.original[0] = 70.;
        drag.target[0] = 60.;
        let edit = drag.command(&project).unwrap();
        history.execute(&mut project, edit).unwrap();
        let path = project.tracks[0].clips[0].line_path.as_ref().unwrap();
        assert_eq!([3, 8, 13].map(|f| path.points[1].at(f)[0]), [40., 60., 40.]);
        history.undo(&mut project).unwrap();
        history.undo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].line_path.is_none());
    }

    #[test]
    fn mesh_drag_inverts_rotation_scale_and_flip_and_undoes_both_coordinates() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let mut mesh = crate::standard::ENTRIES.iter().find(|e| e.name == "MeshDeformationEffect").unwrap().create();
        mesh.mesh_size = Some([3, 3]);
        mesh.values.resize(19, 0.);
        clip.effects = vec![crate::document::ClipEffect::Standard(Box::new(mesh))];
        let mut drag = Drag { clip_id: clip.id, frame: 0, original: [0.; 7], target: [0.; 7], motion: None,
            gesture: Gesture::Mesh { start: Point::default(), index: 0, node: 8, scale: 0.5,
                angle: std::f32::consts::FRAC_PI_2, flip: -1. } };
        let original = clip.effects.clone();
        drag.update_target(point(px(10.), px(20.)), false);
        let command = drag.command(&project).unwrap();
        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        let crate::document::ClipEffect::Standard(data) = &project.tracks[0].clips[0].effects[0] else { panic!() };
        assert!((data.values[17] + 40.).abs() < 0.001 && (data.values[18] + 20.).abs() < 0.001);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].effects, original);
    }

    #[test]
    fn preview_drag_moves_both_axes_in_one_undo_and_removes_inserted_keyframe() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let clip_id = clip.id;
        clip.position_x = 5.;
        clip.position_y_keyframes = vec![
            Keyframe { frame: 0, value: 10., interpolation: InterpolationMode::Step },
            Keyframe { frame: 10, value: 20., interpolation: InterpolationMode::Smoothstep },
        ];
        let original = serde_json::to_value(&project).unwrap();
        let drag = Drag { clip_id, frame: 5, gesture: Gesture::Move { start: Default::default(), zoom: 0.5, projection: 1.0, targets: Default::default() },
            original: [5., 10., 100., 0., 0., 0., 0.], target: [45., 30., 100., 0., 0., 0., 0.], motion: None };
        let mut history = History::default();
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(AXES.map(|axis| project.value_at(clip_id, axis, 5)), [Some(45.), Some(30.)]);
        assert_eq!(project.tracks[0].clips[0].position_y_keyframes[1].frame, 5);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(AXES.map(|axis| project.value_at(clip_id, axis, 5)), [Some(45.), Some(30.)]);
    }

    #[test]
    fn preview_handles_snap_to_the_camera_center_and_ignore_hidden_depths() {
        let mut project = Project::sample();
        project.camera = Some(svvm_core::camera::CameraSettings {
            position: [50., -20., 100.], focal_length: 500., ..Default::default()
        });
        let mut clip = crate::document::clip(12, "target", 0, 10, ClipKind::Image);
        clip.depth.z = 350.;
        let (projection, origin) = projection_at(&project, &clip, 0).unwrap();
        assert_eq!(projection, 2.);
        let targets = move_targets(&project, clip.id, 0, [640., 360.], 1., projection, origin, [0.; 7]);
        let mut drag = Drag { clip_id: clip.id, frame: 0, original: [0.; 7], target: [0.; 7], motion: None,
            gesture: Gesture::Move { start: Point::default(), zoom: 1., projection, targets } };
        drag.update_target(point(px(99.), px(-41.)), true);
        assert_eq!(&drag.target[..2], &[50., -20.]);
        clip.depth.z = 600.;
        assert!(projection_at(&project, &clip, 0).is_none());
    }

    #[test]
    fn projected_move_drag_uses_screen_distance_for_position_and_snap() {
        let mut drag = Drag { clip_id: 1, frame: 0, original: [0., 0., 100., 0., 0., 0., 0.], target: [0., 0., 100., 0., 0., 0., 0.], motion: None,
            gesture: Gesture::Move { start: Point::default(), zoom: 1.0, projection: 0.5, targets: [vec![10.], vec![]] } };
        assert!(drag.update_target(point(px(19.), px(0.)), true));
        assert_eq!(drag.target[0], 38.); // outside the 4 px screen-space threshold
        assert!(drag.update_target(point(px(13.), px(0.)), true));
        assert_eq!(drag.target[0], 20.); // projected to 10 px
    }

    #[test]
    fn preview_gestures_resize_radially_and_rotate_across_angle_branch() {
        let mut project = Project::sample();
        let clip_id = project.tracks[0].clips[0].id;
        let center = point(px(200.), px(200.));
        let values = [0., 0., 100., 0., 0., 0., 0.];
        let mut drag = Drag { clip_id, frame: 5, original: values, target: values, motion: None,
            gesture: Gesture::Scale { center, radius: 36. } };
        assert!(drag.update_target(center + point(px(54.), px(0.)), true));
        let mut history = History::default();
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.value_at(clip_id, TransformProperty::Scale, 5), Some(150.));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.value_at(clip_id, TransformProperty::Scale, 5), Some(100.));

        let mut drag = Drag { clip_id, frame: 5, original: values, target: values, motion: None,
            gesture: Gesture::Rotate { center, previous: point(px(-36.), px(1.)), angle: 0. } };
        assert!(!drag.update_target(center, true));
        assert!(drag.update_target(center + point(px(-36.), px(-1.)), true));
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let rotation = project.value_at(clip_id, TransformProperty::Rotation, 5).unwrap();
        assert!((3.0..3.3).contains(&rotation), "{rotation}");
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.value_at(clip_id, TransformProperty::Rotation, 5), Some(0.));
    }

    #[test]
    fn snap_uses_screen_distance_and_can_be_bypassed_at_the_same_pointer() {
        let mut drag = Drag { clip_id: 1, frame: 0, original: [30., 5., 100., 0., 0., 0., 0.], target: [30., 5., 100., 0., 0., 0., 0.], motion: None,
            gesture: Gesture::Move { start: Point::default(), zoom: 0.5, projection: 1.0, targets: [vec![0., 25.], vec![0., 5.]] } };
        let mouse = point(px(-13.), px(4.));
        assert!(drag.update_target(mouse, true));
        assert_eq!(drag.target[..2], [0., 13.]); // Y is exactly four screen pixels from the starting anchor.
        assert!(drag.update_target(mouse, false));
        assert_eq!(drag.target[..2], [4., 13.]);

        drag.gesture = Gesture::Rotate { center: Point::default(), previous: point(px(0.), px(-36.)), angle: 0. };
        let mouse = point(px(-8.), px(-36.));
        assert!(drag.update_target(mouse, true));
        assert_eq!(drag.target[3], -15.);
        assert!(drag.update_target(mouse, false));
        assert!((-13.0..-12.0).contains(&drag.target[3]));
    }

    #[test]
    fn portrait_run_drag_updates_only_poses_and_undoes_each_transform() {
        let mut project = Project::sample();
        project.tracks.truncate(1);
        let mut first = project.tracks[0].clips[0].clone();
        first.id = 10_001;
        first.name = "Mouth open".into();
        first.kind = ClipKind::Image;
        first.source = Some("/portraits/open.png".into());
        first.start_frame = 0;
        first.duration_frames = 5;
        first.group_id = Some(7);
        first.position_x = 3.;
        first.position_y = 4.;
        first.scale = 100.;
        first.rotation = 0.;
        let mut second = first.clone();
        second.id = 10_002;
        second.name = "Mouth closed".into();
        second.source = Some("/portraits/closed.png".into());
        second.start_frame = 5;
        project.tracks[0].clips = vec![first, second];
        let mut outside = project.tracks[0].clips[0].clone();
        outside.id = 10_003;
        outside.kind = ClipKind::Text;
        outside.source = None;
        outside.name = "字幕".into();
        let mut other_track = project.tracks[0].clone();
        other_track.id = 10_004;
        other_track.name = "other".into();
        other_track.clips = vec![outside];
        project.tracks.push(other_track);
        let mut history = History::default();

        let mut drag = Drag { clip_id: 10_001, frame: 7, original: [3., 4., 100., 0., 0., 0., 0.], target: [3., 4., 100., 0., 0., 0., 0.], motion: None,
            gesture: Gesture::Move { start: Point::default(), zoom: 1., projection: 1., targets: Default::default() } };
        drag.update_target(point(px(12.), px(8.)), false);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.tracks[0].clips.iter().map(|clip| (clip.position_x, clip.position_y)).collect::<Vec<_>>(), [(15., 12.), (15., 12.)]);
        assert_eq!((project.tracks[1].clips[0].position_x, project.tracks[1].clips[0].position_y), (3., 4.));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!((project.tracks[0].clips[0].position_x, project.tracks[0].clips[1].position_x), (3., 3.));

        drag.original = [3., 4., 100., 0., 0., 0., 0.];
        drag.target = [3., 4., 150., 0., 0., 0., 0.];
        drag.gesture = Gesture::Scale { center: Point::default(), radius: 36. };
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert!(project.tracks[0].clips.iter().all(|clip| clip.scale == 150.));
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips.iter().all(|clip| clip.scale == 100.));

        drag.target = [3., 4., 100., 30., 0., 0., 0.];
        drag.gesture = Gesture::Rotate { center: Point::default(), previous: Point::default(), angle: 30. };
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert!(project.tracks[0].clips.iter().all(|clip| clip.rotation == 30.));
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips.iter().all(|clip| clip.rotation == 0.));
    }

    #[test]
    fn depth_drag_updates_position_z_with_undo_and_preserves_existing_keys() {
        let mut project = Project::sample();
        let clip_id = project.tracks[0].clips[0].id;
        let mut history = History::default();

        // Static depth uses SetTransform and restores the original depth on undo.
        project.tracks[0].clips[0].depth.z = 10.;
        let original = serde_json::to_value(&project).unwrap();
        let mut drag = Drag { clip_id, frame: 5, original: [0., 0., 100., 0., 10., 0., 0.], target: [0., 0., 100., 0., 10., 0., 0.],
            gesture: Gesture::Depth { start: Point::default(), zoom: 0.5, projection: 1.0 }, motion: None };
        assert!(drag.update_target(point(px(0.), px(-15.)), true));
        assert_eq!(drag.target[4], 40.);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.tracks[0].clips[0].depth.z, 40.);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);

        // Existing z keyframes receive a key at the current frame and keep the rest.
        project.tracks[0].clips[0].z_keyframes = vec![
            Keyframe { frame: 0, value: 10., interpolation: InterpolationMode::Step },
            Keyframe { frame: 10, value: 30., interpolation: InterpolationMode::Smoothstep },
        ];
        let original = serde_json::to_value(&project).unwrap();
        let mut drag = Drag { clip_id, frame: 5, original: [0., 0., 100., 0., 20., 0., 0.], target: [0., 0., 100., 0., 20., 0., 0.],
            gesture: Gesture::Depth { start: Point::default(), zoom: 0.5, projection: 1.0 }, motion: None };
        assert!(drag.update_target(point(px(0.), px(-10.)), true));
        assert_eq!(drag.target[4], 40.);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let keys = &project.tracks[0].clips[0].z_keyframes;
        assert_eq!(keys.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(), [(0, 10.), (5, 40.), (10, 30.)]);
        assert_eq!(project.value_at(clip_id, TransformProperty::PositionZ, 5), Some(40.));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
    }

    #[test]
    fn local_rotation_drag_offsets_shape_parameters_and_undoes_through_replace_clips() {
        use crate::document::{YmmpOpaque, YmmpOpaqueShape};
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let clip_id = clip.id;
        clip.start_frame = 2;
        clip.duration_frames = 10;
        clip.ymmp_opaque = Some(Box::new(YmmpOpaque {
            shape: Some(Box::new(YmmpOpaqueShape { sources: Default::default(),
                shape_type2: "Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapePlugin, Iyahon_D3D11Renderer_Core".into(),
                shape_parameter: serde_json::json!({
                    "ShapeKind": 13,
                    "LocalRotX": 10.0,
                    "LocalRotY": {"AnimationType": "直線移動", "Values": [{"Value": 0.0}, {"Value": 20.0}], "Extra": {"keep": true}},
                    "Unknown": [1, "a"]
                }),
                shape_type: None,
            })),
            effects: Vec::new(),
        }));
        let original = serde_json::to_value(&project).unwrap();
        let mut history = History::default();

        let mut drag = Drag { clip_id, frame: 7, original: [0., 0., 100., 0., 0., 10., 10.], target: [0., 0., 100., 0., 0., 10., 10.],
            gesture: Gesture::RotateLocal { center: Point::default(), previous: Point::default(), angle: 0., axis: rotation::Axis::X },
            motion: None };
        drag.target[5] = 25.;
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let shape = &project.tracks[0].clips[0].ymmp_opaque.as_ref().unwrap().shape.as_ref().unwrap().shape_parameter;
        assert_eq!(shape["LocalRotX"], serde_json::json!(25.0));
        assert_eq!(shape["LocalRotY"]["Values"], serde_json::json!([{"Value": 0.0}, {"Value": 20.0}]));
        assert_eq!(shape["Unknown"], serde_json::json!([1, "a"]));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);

        let drag = Drag { clip_id, frame: 7, original: [0., 0., 100., 0., 0., 10., 10.], target: [0., 0., 100., 0., 0., 10., 25.],
            gesture: Gesture::RotateLocal { center: Point::default(), previous: Point::default(), angle: 0., axis: rotation::Axis::Y },
            motion: None };
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let shape = &project.tracks[0].clips[0].ymmp_opaque.as_ref().unwrap().shape.as_ref().unwrap().shape_parameter;
        assert_eq!(shape["LocalRotY"]["Values"], serde_json::json!([{"Value": 15.0}, {"Value": 35.0}]));
        assert_eq!(shape["LocalRotY"]["AnimationType"], "直線移動");
        assert_eq!(shape["LocalRotY"]["Extra"], serde_json::json!({"keep": true}));
        assert_eq!(rotation::sample(&project.tracks[0].clips[0], 7, rotation::Axis::Y), Some(25.));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
    }

    #[test]
    fn local_rotation_gesture_accumulates_angle_and_skips_unsupported_parameters() {
        use crate::document::{YmmpOpaque, YmmpOpaqueShape};
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let clip_id = clip.id;
        clip.ymmp_opaque = Some(Box::new(YmmpOpaque {
            shape: Some(Box::new(YmmpOpaqueShape { sources: Default::default(),
                shape_type2: "Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapePlugin, Iyahon_D3D11Renderer_Core".into(),
                shape_parameter: serde_json::json!({
                    "ShapeKind": 13,
                    "LocalRotX": 0.0,
                    "LocalRotY": {"AnimationType": "移動量指定", "Values": [{"Value": 0.0}, {"Value": 1.0}]}
                }),
                shape_type: None,
            })),
            effects: Vec::new(),
        }));
        assert_eq!(rotation::sample(clip, 0, rotation::Axis::X), Some(0.));
        assert_eq!(rotation::sample(clip, 0, rotation::Axis::Y), None);

        let center = point(px(200.), px(200.));
        let mut drag = Drag { clip_id, frame: 0, original: [0., 0., 100., 0., 0., 0., 0.], target: [0., 0., 100., 0., 0., 0., 0.],
            gesture: Gesture::RotateLocal { center, previous: point(px(-36.), px(1.)), angle: 0., axis: rotation::Axis::X }, motion: None };
        assert!(drag.update_target(center + point(px(-36.), px(-1.)), true));
        assert!((3.0..3.3).contains(&drag.target[5]), "{}", drag.target[5]);
        drag.target[5] = 20.;
        assert!(drag.command(&project).is_some());

        // Unsupported animated LocalRotY must not be overwritten.
        drag.original[6] = 5.;
        drag.target[6] = 15.;
        drag.gesture = Gesture::RotateLocal { center, previous: Point::default(), angle: 0., axis: rotation::Axis::Y };
        assert!(drag.command(&project).is_none());
    }

    #[test]
    fn mesh_controls_require_composite_and_unlocked_clips() {
        assert!(!controls_allowed(false, true, false));
        assert!(controls_allowed(true, true, false));
        assert!(!controls_allowed(true, true, true));
        assert!(!controls_allowed(false, false, true));
        assert!(controls_allowed(false, false, false));
    }

    #[test]
    fn native_3d_item_is_previewable_without_source_and_uses_depth_projection() {
        use crate::document::{YmmpOpaque, YmmpOpaqueShape, clip};
        let mut project = Project::sample();
        project.camera = Some(svvm_core::camera::CameraSettings {
            position: [50., -20., 100.], focal_length: 500., ..Default::default()
        });
        let mut item = clip(77, "cube", 0, 10, ClipKind::Image);
        item.ymmp_opaque = Some(Box::new(YmmpOpaque {
            shape: Some(Box::new(YmmpOpaqueShape { sources: Default::default(),
                shape_type2: "Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapePlugin, Iyahon_D3D11Renderer_Core".into(),
                shape_parameter: serde_json::json!({"ShapeKind": 13}),
                shape_type: None,
            })),
            effects: Vec::new(),
        }));
        project.tracks[0].clips = vec![item];
        let item = &project.tracks[0].clips[0];
        assert!(crate::gpu_preview::is_mesh(item));
        assert!(has_preview_item(&project, item, 0));
        let view = svvm_core::camera::CameraView::new(project.camera.as_ref().unwrap(),0,project.width);
        assert_eq!(projection_at(&project,item,0),view.perspective(0.));
    }
}
