use super::{Gallery, schedule_preview};
mod graphs;
pub(crate) use graphs::validate_plugin as validate_node_pack;
pub(crate) mod node_design;
mod gizmo;
mod mesh;
mod motion;
mod nav;
mod parts;
mod properties;
mod transform;
mod workspace;
pub(crate) use workspace::Workspace;
use workspace::*;
pub(super) mod rotation;
use crate::document::{
    Clip, ClipKind, EditCommand, ItemReplacement, PositionValue, Project, TransformProperty,
};
use dynamic_aero2_for_gpui::{Palette, controls};
use gpui::{
    Context, DispatchPhase, HitboxBehavior, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Stateful, Window, div, point,
    prelude::*, px, rgb, rgba,
};
use std::rc::Rc;
use svvm_core::animation::Keyframe;

const AXES: [TransformProperty; 2] = [TransformProperty::PositionX, TransformProperty::PositionY];
const AXIS_INDICES: [usize; 3] = [0, 1, 4];
const HANDLES: [(Mode, f32, f32, &str, &str); 3] = [
    (Mode::Move, 0., 0., "✥", "移動"),
    (Mode::Scale, 36., 0., "↔", "拡大・縮小"),
    (Mode::Rotate, 0., -36., "↻", "回転"),
];

#[derive(Clone, Copy)]
enum Mode {
    Move,
    Scale,
    Rotate,
    Depth,
    RotateLocal(rotation::Axis),
}

enum Gesture {
    Line {
        start: Point<Pixels>,
        node: usize,
        handle: usize,
        scale: f32,
        angle: f32,
        flip: f32,
        animate: bool,
    },
    Mesh {
        start: Point<Pixels>,
        index: usize,
        node: usize,
        scale: f32,
        angle: f32,
        flip: f32,
    },
    Move {
        start: Point<Pixels>,
        zoom: f32,
        projection: f32,
        targets: [Vec<f32>; 2],
    },
    Axis {
        start: Point<Pixels>,
        zoom: f32,
        projection: f32,
        axis: usize,
        direction: [f32; 2],
        vector: [f32; 3],
        projected_length: f32,
        targets: [Vec<f32>; 2],
    },
    Scale {
        center: Point<Pixels>,
        radius: f32,
    },
    Rotate {
        center: Point<Pixels>,
        previous: Point<Pixels>,
        angle: f32,
    },
    Depth {
        start: Point<Pixels>,
        zoom: f32,
        projection: f32,
    },
    RotateLocal {
        center: Point<Pixels>,
        previous: Point<Pixels>,
        angle: f32,
        axis: rotation::Axis,
    },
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
        if self.target == self.original {
            return None;
        }
        let clip = project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .find(|clip| clip.id == self.clip_id)?;
        if clip.preview_locked {
            return None;
        }
        if let Some(run) = crate::clip_selection::portrait_run(project, self.clip_id) {
            match self.gesture {
                Gesture::Move { .. } => {
                    return Some(EditCommand::ReplaceItemFields {
                        changes: run
                            .iter()
                            .map(|pose| {
                                (
                                    pose.id,
                                    ItemReplacement::ImagePlacement {
                                        x: self.target[0],
                                        y: self.target[1],
                                        scale: pose.scale,
                                    },
                                )
                            })
                            .collect(),
                    });
                }
                Gesture::Scale { .. } => {
                    return Some(EditCommand::ReplaceItemFields {
                        changes: run
                            .iter()
                            .map(|pose| {
                                (
                                    pose.id,
                                    ItemReplacement::ImagePlacement {
                                        x: pose.position_x,
                                        y: pose.position_y,
                                        scale: self.target[2],
                                    },
                                )
                            })
                            .collect(),
                    });
                }
                Gesture::Rotate { .. } => {
                    return Some(EditCommand::SetTransformGroup {
                        property: TransformProperty::Rotation,
                        frame: self.frame,
                        edits: run
                            .iter()
                            .map(|pose| (pose.id, PositionValue::Static(self.target[3])))
                            .collect(),
                    });
                }
                Gesture::Mesh { .. }
                | Gesture::Line { .. }
                | Gesture::Depth { .. }
                | Gesture::RotateLocal { .. }
                | Gesture::Axis { .. } => {}
            }
        }
        let scalar = match self.gesture {
            Gesture::Line {
                node,
                handle,
                animate,
                ..
            } => {
                let shape = clip.geometry()?;
                let mut path = clip
                    .line_path
                    .clone()
                    .unwrap_or_else(|| Box::new(crate::document::LinePath::straight(shape.width)));
                let point = path.points.get_mut(node)?;
                let sampled = point.at(self.frame);
                let [x, y, angle, ..] = sampled;
                let mut set = |i: usize, value: f32| {
                    if value == sampled[i] {
                        return Some(());
                    }
                    if !animate {
                        let translate = |v: f32| {
                            (v + (value - sampled[i]))
                                .clamp(if i < 3 { -100000. } else { 0. }, 100000.)
                        };
                        point.values[i] = translate(point.values[i]);
                        for key in &mut point.channels[i] {
                            key.value = translate(key.value);
                        }
                        return Some(());
                    }
                    if point.channels[i].is_empty() {
                        point.channels[i] =
                            [clip.start_frame, clip.start_frame + clip.duration_frames]
                                .map(|frame| Keyframe {
                                    frame,
                                    value: point.values[i],
                                    interpolation: Default::default(),
                                })
                                .to_vec();
                    }
                    point.set(i, self.frame, value).ok()
                };
                if handle == 0 {
                    for i in 0..2 {
                        if self.target[i] != self.original[i] {
                            set(i, self.target[i])?;
                        }
                    }
                } else {
                    let sign = if handle == 1 { -1. } else { 1. };
                    let dx = (self.target[0] - x) * sign;
                    let dy = (self.target[1] - y) * sign;
                    let length = dx.hypot(dy);
                    if length > 0. {
                        let delta =
                            (dy.atan2(dx).to_degrees() - angle + 180.).rem_euclid(360.) - 180.;
                        set(2, (angle + delta).clamp(-100000., 100000.))?;
                    }
                    set(2 + handle, length.min(100000.))?;
                }
                let [w, h] = crate::shape_raster::path::size(
                    &path,
                    self.frame,
                    clip.geometry_at(self.frame)?.line_thickness,
                );
                crate::shape_raster::validate_size(w, h).ok()?;
                return Some(EditCommand::SetLinePath {
                    clip_id: self.clip_id,
                    path: Some(path),
                });
            }
            Gesture::Mesh { index, node, .. } => {
                let mut effects = clip.effects.clone();
                let effect = effects.get_mut(index)?;
                for i in 0..2 {
                    if self.target[i] != self.original[i] {
                        super::effect_editor::set_parameter(
                            effect,
                            1 + 2 * node + i,
                            self.target[i],
                            self.frame,
                        )
                        .ok()?;
                    }
                }
                return Some(EditCommand::SetClipEffects {
                    clip_id: self.clip_id,
                    effects,
                });
            }
            Gesture::Move { .. } => None,
            Gesture::Axis { .. } if self.target[4]!=self.original[4] && self.target[..2]==self.original[..2] => {
                Some((4, TransformProperty::PositionZ, &clip.z_keyframes))
            }
            Gesture::Axis { .. } => None,
            Gesture::Scale { .. } => Some((2, TransformProperty::Scale, &clip.scale_keyframes)),
            Gesture::Rotate { .. } => {
                Some((3, TransformProperty::Rotation, &clip.rotation_keyframes))
            }
            Gesture::Depth { .. } => Some((4, TransformProperty::PositionZ, &clip.z_keyframes)),
            Gesture::RotateLocal { axis, .. } => {
                let index = axis.index();
                let delta = self.target[index] - self.original[index];
                if delta == 0. {
                    return None;
                }
                let track = project
                    .tracks
                    .iter()
                    .find(|track| track.clips.iter().any(|clip| clip.id == self.clip_id))?;
                let mut edited = clip.clone();
                if !rotation::offset(&mut edited, axis, delta) {
                    return None;
                }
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
                EditCommand::SetTransform {
                    clip_id: Some(self.clip_id),
                    property,
                    value,
                }
            } else {
                EditCommand::SetKeyframe {
                    clip_id: self.clip_id,
                    property,
                    frame: self.frame,
                    value: Some(value),
                }
            });
        }
        let keyframes = [&clip.position_x_keyframes, &clip.position_y_keyframes];
        let axes = std::array::from_fn(|i| {
            let value = self.target[i];
            if value == self.original[i] {
                return None;
            }
            let keys = keyframes[i];
            Some(if keys.is_empty() {
                PositionValue::Static(value)
            } else {
                let interpolation = keys
                    .iter()
                    .find(|key| key.frame == self.frame)
                    .or_else(|| {
                        keys.first().filter(|key| {
                            matches!(
                                key.interpolation,
                                svvm_core::animation::InterpolationMode::GlobalEasing(_)
                            )
                        })
                    })
                    .map_or_else(Default::default, |key| key.interpolation);
                PositionValue::Animated(Some(Keyframe {
                    frame: self.frame,
                    value,
                    interpolation,
                }))
            })
        });
        let xy = EditCommand::SetClipPosition {clip_id:self.clip_id,frame:self.frame,axes};
        if self.target[4]==self.original[4] {return Some(xy)}
        let z=if clip.z_keyframes.is_empty(){
            EditCommand::SetTransform{clip_id:Some(self.clip_id),property:TransformProperty::PositionZ,value:self.target[4]}
        }else{
            EditCommand::SetKeyframe{clip_id:self.clip_id,property:TransformProperty::PositionZ,frame:self.frame,value:Some(self.target[4])}
        };
        Some(EditCommand::Batch(vec![xy,z]))
    }

    pub(super) fn motion_position(&self) -> [f32; 2] {
        [self.target[0], self.target[1]]
    }

    fn update_target(&mut self, mouse: Point<Pixels>, snap: bool) -> bool {
        let old = self.target;
        match &mut self.gesture {
            Gesture::Line {
                start,
                scale,
                angle,
                flip,
                ..
            }
            | Gesture::Mesh {
                start,
                scale,
                angle,
                flip,
                ..
            } => {
                let delta = mouse - *start;
                let (dx, dy) = (f32::from(delta.x) / *scale, f32::from(delta.y) / *scale);
                let (sin, cos) = angle.sin_cos();
                self.target[0] =
                    (self.original[0] + *flip * (dx * cos + dy * sin)).clamp(-100000., 100000.);
                self.target[1] = (self.original[1] + dy * cos - dx * sin).clamp(-100000., 100000.);
            }
            Gesture::Move {
                start,
                zoom,
                projection,
                targets,
            } => {
                let delta = mouse - *start;
                for (i, delta) in [delta.x, delta.y].into_iter().enumerate() {
                    let raw = self.original[i] + f32::from(delta) / (*zoom * *projection);
                    let value = if snap {
                        nearest(raw * *projection, targets[i].iter().copied(), 4. / *zoom)
                            / *projection
                    } else {
                        raw
                    };
                    self.target[i] = AXES[i].clamp(value);
                }
            }
            Gesture::Scale { center, radius } => {
                let ratio = length(mouse - *center) / *radius;
                let original = self.original[2];
                let sensitivity = if original == 0. { 100. } else { original };
                self.target[2] =
                    TransformProperty::Scale.clamp(original + sensitivity * (ratio - 1.));
            }
            Gesture::Rotate {
                center,
                previous,
                angle,
            } => {
                if accumulate_angle(*center, previous, angle, mouse) {
                    let raw = self.original[3] + *angle;
                    let value = if snap && *angle != 0. {
                        nearest(raw, [(raw / 15.).round() * 15.], 3.)
                    } else {
                        raw
                    };
                    self.target[3] = TransformProperty::Rotation.clamp(value);
                }
            }
            Gesture::Depth {
                start,
                zoom,
                projection,
            } => {
                let delta = mouse - *start;
                let raw = self.original[4] - f32::from(delta.y) / (*zoom * *projection);
                self.target[4] = TransformProperty::PositionZ.clamp(raw);
            }
            Gesture::Axis {
                start,
                zoom,
                projection,
                axis,
                direction,
                vector,
                projected_length,
                targets,
            } => {
                let delta = mouse - *start;
                let distance = f32::from(delta.x) * direction[0]
                    + f32::from(delta.y) * direction[1];
                let index = AXIS_INDICES[*axis];
                let raw = self.original[index] + distance / (*zoom * *projection * *projected_length);
                let value = if snap {
                    let component = usize::from(direction[1].abs() > direction[0].abs());
                    let component_direction = direction[component];
                    if *axis < 2 && component_direction.abs() > 1e-4 {
                        let coordinate = self.original[component] * *projection;
                        let offset = distance / *zoom * component_direction;
                        let snapped = nearest(coordinate + offset, targets[component].iter().copied(), 4. / *zoom);
                        self.original[index] + (snapped - coordinate)
                            / (component_direction * *projection * *projected_length)
                    } else {
                        nearest(raw, [(raw).round()], 4. / (*zoom * *projection * *projected_length))
                    }
                } else {
                    raw
                };
                for (i,property) in [TransformProperty::PositionX,TransformProperty::PositionY,TransformProperty::PositionZ].into_iter().enumerate(){
                    let j=AXIS_INDICES[i];
                    self.target[j]=property.clamp(self.original[j]+vector[i]*(value-self.original[index]));
                }
            }
            Gesture::RotateLocal {
                center,
                previous,
                angle,
                axis,
            } => {
                if accumulate_angle(*center, previous, angle, mouse) {
                    let index = (*axis).index();
                    let raw = self.original[index] + *angle;
                    let value = if snap && *angle != 0. {
                        nearest(raw, [(raw / 15.).round() * 15.], 3.)
                    } else {
                        raw
                    };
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

fn accumulate_angle(
    center: Point<Pixels>,
    previous: &mut Point<Pixels>,
    angle: &mut f32,
    mouse: Point<Pixels>,
) -> bool {
    let next = mouse - center;
    if length(next) < 2. {
        return false;
    }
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

fn projection_at(
    project: &Project,
    clip: &crate::document::Clip,
    frame: u64,
) -> Option<(f32, [f32; 2])> {
    let depth = clip.depth_at(frame);
    let Some(camera) = &project.camera else {
        return Some((depth.projection()?, [0., 0.]));
    };
    if camera.exclude_fixed_captions && clip.is_caption()
        || (camera.target_layer_start.is_some() || camera.target_layer_end.is_some())
            && project.tracks.iter().enumerate().any(|(i, t)| {
                (camera.target_layer_start.is_some_and(|n| i < n)
                    || camera.target_layer_end.is_some_and(|n| i > n))
                    && t.clips.iter().any(|c| c.id == clip.id)
            })
    {
        return Some((depth.projection()?, [0., 0.]));
    }
    svvm_core::camera::CameraView::new(camera, frame, project.width).perspective(depth.z)
}

fn controls_allowed(composite_enabled: bool, mesh: bool, locked: bool) -> bool {
    !locked && (!mesh || composite_enabled)
}

fn has_preview_item(project: &Project, clip: &crate::document::Clip, frame: u64) -> bool {
    let mesh = crate::gpu_preview::is_mesh(clip);
    !clip.hidden
        && !matches!(clip.kind, ClipKind::Audio)
        && frame >= clip.start_frame
        && frame < clip.start_frame.saturating_add(clip.duration_frames)
        && projection_at(project, clip, frame).is_some()
        && !clip.is_expression()
        && crate::portrait_timeline::active_base(project, clip, frame).is_none()
        && clip.portrait.as_ref().is_none_or(|p| {
            !p.hide_when_no_speech
                || project
                    .tracks
                    .iter()
                    .filter(|t| t.visible)
                    .flat_map(|t| &t.clips)
                    .any(|voice| {
                        !voice.hidden
                            && voice.start_frame <= frame
                            && frame < voice.start_frame.saturating_add(voice.duration_frames)
                            && voice
                                .voice
                                .as_ref()
                                .is_some_and(|line| line.character == p.character)
                    })
        })
        && (mesh
            || matches!(clip.kind, ClipKind::Text)
            || clip.source.is_some()
            || clip.shape.is_some()
            || clip.scene_ref.is_some()
            || clip.layer_item.is_some())
}

fn move_targets(
    project: &Project,
    clip_id: u64,
    frame: u64,
    canvas: [f32; 2],
    zoom: f32,
    projection: f32,
    origin: [f32; 2],
    values: [f32; 7],
) -> [Vec<f32>; 2] {
    let mut targets = std::array::from_fn(|i| {
        let edge = canvas[i] / (2. * zoom);
        let center = origin[i] * projection;
        vec![center, center - edge, center + edge, values[i] * projection]
    });
    // ponytail: anchors only; add rendered bounds when preview hit-testing exposes them.
    for clip in project
        .tracks
        .iter()
        .filter(|track| track.visible)
        .flat_map(|track| &track.clips)
    {
        if clip.id != clip_id
            && has_preview_item(project, clip, frame)
            && let Some((other, _)) = projection_at(project, clip, frame)
        {
            for (i, list) in targets.iter_mut().enumerate() {
                list.push(
                    (clip.value_at(AXES[i], frame) - origin[i]) * other + origin[i] * projection,
                );
            }
        }
    }
    targets
}

fn is_native_model(clip: &Clip) -> bool {
    crate::gpu_preview::is_mesh(clip)
        && clip
            .ymmp_opaque
            .as_ref()
            .and_then(|opaque| opaque.shape.as_ref())
            .is_some()
}

pub(super) fn supports_viewport(view: &Gallery) -> bool {
    view.packages.enabled("composite")
        && super::selected_clip_in_project(view)
            .is_some_and(|(_, clip)| is_native_model(clip) && !clip.preview_locked)
}

fn clip_values(clip: &Clip, frame: u64) -> [f32; 7] {
    [
        clip.value_at(AXES[0], frame),
        clip.value_at(AXES[1], frame),
        clip.value_at(TransformProperty::Scale, frame),
        clip.value_at(TransformProperty::Rotation, frame),
        clip.value_at(TransformProperty::PositionZ, frame),
        rotation::sample(clip, frame, rotation::Axis::X).unwrap_or(0.),
        rotation::sample(clip, frame, rotation::Axis::Y).unwrap_or(0.),
    ]
}

pub(super) fn handle(
    view: &Gallery,
    canvas: [f32; 2],
    zoom: f32,
    cx: &mut Context<Gallery>,
) -> Option<impl IntoElement> {
    if view.is_playing || view.preview_image.is_none() || Workspace::graph_open(view) {
        return None;
    }
    let (track_id, clip) = super::selected_clip_in_project(view)?;
    let viewport = view.mesh_viewport && is_native_model(clip);
    if viewport
        && (Workspace::navigating(view)
            || matches!(view.mesh_ui.tab, Tab::Mesh | Tab::Geometry | Tab::Shading))
    {
        return None;
    }
    if !viewport
        && !view
            .control_points
            .shows(view.preview_hovered, view.preview_position_drag.is_some())
    {
        return None;
    }
    let frame = view.project.current_frame;
    let mesh = crate::gpu_preview::is_mesh(clip);
    let run = crate::clip_selection::portrait_run(&view.project, clip.id);
    if !controls_allowed(
        view.packages.enabled("composite"),
        mesh,
        clip.preview_locked,
    ) || !(has_preview_item(&view.project, clip, frame)
        || run.is_some_and(|poses| {
            poses
                .iter()
                .any(|pose| has_preview_item(&view.project, pose, frame))
        }))
        || !view
            .project
            .tracks
            .iter()
            .any(|track| track.id == track_id && track.visible)
    {
        return None;
    }
    let clip_id = clip.id;
    let (projection, origin) = projection_at(&view.project, clip, frame)?;
    let drag = view.preview_position_drag.as_ref().filter(|drag| {
        drag.clip_id == clip_id
            && !matches!(drag.gesture, Gesture::Mesh { .. } | Gesture::Line { .. })
    });
    let values = drag.map_or_else(|| clip_values(clip, frame), |drag| drag.target);
    let [x, y] = [0, 1].map(|i| canvas[i] / 2. + (values[i] - origin[i]) * projection * zoom);
    let scale = zoom * projection * values[2] / 100.;
    let plane_size = || {
        let full = [view.project.width as f32, view.project.height as f32];
        if let Some(shape) = clip.geometry_at(frame) {
            let (w, h) = crate::export::shape_size(clip, shape, &view.project, frame);
            Some([w, h])
        } else if let Some(path) = &clip.source
            && matches!(clip.kind, ClipKind::Video | ClipKind::Image)
        {
            let (width, height) = view.media_info(path)?.dimensions?;
            let [w, h] = [width as f32, height as f32];
            let fit = if clip.native_image_size {
                1.
            } else {
                (full[0] / w).min(full[1] / h)
            };
            Some([w * fit, h * fit])
        } else {
            Some(full)
        }
    };
    if scale > 0.
        && let Some((index, effect)) = clip
            .effects
            .iter()
            .enumerate()
            .filter(|(_, effect)| !effect.is_audio())
            .nth(view.effect_rows[0])
        && effect.enabled()
        && let crate::document::ClipEffect::Standard(data) = effect.base()
        && let Some([nx, ny]) = data.mesh_size
    {
        let [w, h] = plane_size()?;
        let angle = values[3].to_radians();
        let (sin, cos) = angle.sin_cos();
        let flip = if clip.flip_horizontal { -1. } else { 1. };
        return Some(
            div()
                .absolute()
                .inset_0()
                .children((0..nx * ny).map(|node| {
                    let offset = |axis: usize| {
                        let p = 1 + 2 * node + axis;
                        let keys = effect.channel(p);
                        if keys.is_empty() {
                            data.values[p]
                        } else {
                            svvm_core::animation::sample_keys(keys, frame)
                        }
                    };
                    let original = [offset(0), offset(1), 0., 0., 0., 0., 0.];
                    let target = view
                        .preview_position_drag
                        .as_ref()
                        .filter(|drag| {
                            matches!(drag.gesture,
                Gesture::Mesh { node: n, index: i, .. } if n == node && i == index)
                        })
                        .map_or(original, |drag| drag.target);
                    let dx = ((node % nx) as f32 / (nx - 1) as f32 * w - w / 2. + target[0])
                        * scale
                        * flip;
                    let dy =
                        ((node / nx) as f32 / (ny - 1) as f32 * h - h / 2. + target[1]) * scale;
                    div()
                        .id(("mesh-node", node))
                        .absolute()
                        .size(px(11.))
                        .border_1()
                        .border_color(rgb(0xffffff))
                        .left(px(x + dx * cos - dy * sin - 5.5))
                        .top(px(y + dx * sin + dy * cos - 5.5))
                        .bg(rgb(if node == view.mesh_point.min(nx * ny - 1) {
                            0xe66b00
                        } else {
                            0x146bac
                        }))
                        .cursor(gpui::CursorStyle::OpenHand)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                                window.focus(&view.focus_handle);
                                view.mesh_point = node;
                                let gesture = Gesture::Mesh {
                                    start: event.position,
                                    index,
                                    node,
                                    scale,
                                    angle,
                                    flip,
                                };
                                view.preview_position_drag = Some(Drag {
                                    clip_id,
                                    frame,
                                    gesture,
                                    original,
                                    target: original,
                                    motion: None,
                                });
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                })),
        );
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
                if handle != 0
                    && (offset == 0.
                        || !path.is_some_and(|p| {
                            p.kind == crate::document::LineKind::CubicBezier
                                && (p.closed
                                    || if handle == 1 {
                                        node > 0
                                    } else {
                                        node + 1 < count
                                    })
                        }))
                {
                    continue;
                }
                let original = [px0 + c * offset, py0 + s * offset, 0., 0., 0., 0., 0.];
                let target = view
                    .preview_position_drag
                    .as_ref()
                    .filter(|drag| {
                        matches!(drag.gesture,
                    Gesture::Line { node: n, handle: h, .. } if node == n && handle == h)
                    })
                    .map_or(original, |drag| drag.target);
                let dx = target[0] * scale * flip;
                let dy = target[1] * scale;
                let left = x + dx * cos - dy * sin - 5.5;
                let top = y + dx * sin + dy * cos - 5.5;
                if left < -11. || top < -11. || left > canvas[0] || top > canvas[1] {
                    continue;
                }
                layer = layer.child(
                    div()
                        .id(("line-node", node * 3 + handle))
                        .absolute()
                        .size(px(11.))
                        .border_1()
                        .border_color(rgb(0xffffff))
                        .left(px(left))
                        .top(px(top))
                        .bg(rgb(if handle == 0 { 0x146bac } else { 0xe66b00 }))
                        .cursor(gpui::CursorStyle::OpenHand)
                        .tooltip(move |_, cx| {
                            cx.new(|_| super::EditorTooltip {
                                text: "ドラッグで移動・Ctrl＋ドラッグでキーを追加".into(),
                                theme,
                            })
                            .into()
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                                window.focus(&view.focus_handle);
                                let gesture = Gesture::Line {
                                    start: event.position,
                                    node,
                                    handle,
                                    scale,
                                    angle,
                                    flip,
                                    animate: event.modifiers.control,
                                };
                                view.preview_position_drag = Some(Drag {
                                    clip_id,
                                    frame,
                                    gesture,
                                    original,
                                    target: original,
                                    motion: None,
                                });
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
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
            Gesture::RotateLocal { axis, .. } => {
                format!("{} {:.1}°", axis.name(), values[axis.index()])
            }
            Gesture::Scale { .. } => format!("{:.1}%", values[2]),
            Gesture::Axis { axis, .. } => match axis {
                0 => format!("X {:.1}", values[0]),
                1 => format!("Y {:.1}", values[1]),
                _ => format!("Z {:.1}", values[4]),
            },
            Gesture::Line { .. } | Gesture::Mesh { .. } => unreachable!(),
        };
        // Draw source bounds in the UI thread; compositing may trail the pointer.
        if !mesh
            && !matches!(clip.kind, ClipKind::Text)
            && scale > 0.
            && let Some([w, h]) = plane_size()
        {
            let (sin, cos) = values[3].to_radians().sin_cos();
            layer = layer.child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let corner = |u: f32, v: f32| {
                            bounds.origin
                                + point(
                                    px(x + (u * w * cos - v * h * sin) * scale),
                                    px(y + (u * w * sin + v * h * cos) * scale),
                                )
                        };
                        for (width, color) in [(3., 0x14141490), (1., 0xffffffef)] {
                            let mut outline = gpui::PathBuilder::stroke(px(width));
                            outline.move_to(corner(-0.5, -0.5));
                            outline.line_to(corner(0.5, -0.5));
                            outline.line_to(corner(0.5, 0.5));
                            outline.line_to(corner(-0.5, 0.5));
                            outline.close();
                            if let Ok(path) = outline.build() {
                                window.paint_path(path, rgba(color));
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }
        let gap = if mesh || matches!(drag.gesture, Gesture::Rotate { .. }) {
            54.
        } else {
            14.
        };
        layer = layer.child(
            div()
                .absolute()
                .left(px(x + gap))
                .top(px(y + 14.))
                .bg(rgba(0x141414d0))
                .text_color(rgb(0xffffff))
                .text_size(px(12.))
                .px(px(5.))
                .py(px(2.))
                .whitespace_nowrap()
                .child(label),
        );
    }
    if viewport {
        return Some(layer);
    }
    Some(
        layer.children(base_handles.into_iter().chain(handles).map(
            |(mode, dx, dy, icon, label)| {
                let offset = point(px(dx), px(dy));
                let drag_editor = editor.clone();
                let width = if matches!(mode, Mode::RotateLocal(_)) {
                    26.
                } else {
                    18.
                };
                div()
                    .id(label)
                    .absolute()
                    .left(px(x + dx - width / 2.))
                    .top(px(y + dy - 9.))
                    .w(px(width))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(rgb(0xffffff))
                    .bg(rgba(0x141414b0))
                    .text_color(rgb(0xffffff))
                    .text_size(px(14.))
                    .cursor(gpui::CursorStyle::OpenHand)
                    .child(icon)
                    .when(drag.is_none(), |handle| {
                        handle.tooltip(move |_, cx| {
                            cx.new(|_| super::EditorTooltip {
                                text: label.into(),
                                theme,
                            })
                            .into()
                        })
                    })
                    .child(
                        gpui::canvas(
                            |bounds, window, _| {
                                window.insert_hitbox(bounds, HitboxBehavior::Normal)
                            },
                            move |_, hitbox, window, _| {
                                window.on_mouse_event(
                                    move |event: &MouseDownEvent, phase, window, cx| {
                                        if phase != DispatchPhase::Bubble
                                            || event.button != MouseButton::Left
                                            || !hitbox.is_hovered(window)
                                        {
                                            return;
                                        }
                                        let center = hitbox.bounds.center() - offset;
                                        let previous = event.position - center;
                                        let _ = drag_editor.update(cx, |view, cx| {
                                            window.focus(&view.focus_handle);
                                            let gesture = match mode {
                                                Mode::Move => Gesture::Move {
                                                    start: event.position,
                                                    zoom,
                                                    projection,
                                                    targets: if view.preview_snap {
                                                        move_targets(
                                                            &view.project,
                                                            clip_id,
                                                            frame,
                                                            canvas,
                                                            zoom,
                                                            projection,
                                                            origin,
                                                            values,
                                                        )
                                                    } else {
                                                        Default::default()
                                                    },
                                                },
                                                Mode::Scale => Gesture::Scale {
                                                    center,
                                                    radius: length(previous).max(1.),
                                                },
                                                Mode::Rotate => Gesture::Rotate {
                                                    center,
                                                    previous,
                                                    angle: 0.,
                                                },
                                                Mode::Depth => Gesture::Depth {
                                                    start: event.position,
                                                    zoom,
                                                    projection,
                                                },
                                                Mode::RotateLocal(axis) => Gesture::RotateLocal {
                                                    center,
                                                    previous,
                                                    angle: 0.,
                                                    axis,
                                                },
                                            };
                                            let motion = (matches!(mode, Mode::Move)
                                                && event.modifiers.alt)
                                                .then(|| {
                                                    (
                                                        motion::Recorder::default(),
                                                        std::time::Instant::now(),
                                                        view.project
                                                            .tracks
                                                            .iter()
                                                            .flat_map(|track| &track.clips)
                                                            .find(|clip| clip.id == clip_id)
                                                            .map_or(frame, |clip| {
                                                                clip.start_frame
                                                                    .saturating_add(
                                                                        clip.duration_frames,
                                                                    )
                                                                    .saturating_sub(1)
                                                            }),
                                                    )
                                                });
                                            let mut motion = motion;
                                            if let Some((recorder, _, _)) = &mut motion {
                                                recorder.record(frame, [values[0], values[1]]);
                                            }
                                            view.preview_position_drag = Some(Drag {
                                                clip_id,
                                                frame,
                                                gesture,
                                                original: values,
                                                target: values,
                                                motion,
                                            });
                                            cx.stop_propagation();
                                            cx.notify();
                                        });
                                    },
                                );
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
            },
        )),
    )
}

thread_local! {
    static SELECTED_PART: std::cell::RefCell<Option<(u64, String)>> = std::cell::RefCell::new(None);
}

fn selected_part(clip_id: u64) -> Option<String> {
    SELECTED_PART.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(id, _)| *id == clip_id)
            .map(|(_, key)| key.clone())
    })
}

fn select_part(clip_id: u64, key: String) {
    SELECTED_PART.with(|slot| *slot.borrow_mut() = Some((clip_id, key)));
}

fn replace_clip(project: &Project, clip_id: u64, edited: Clip) -> Option<EditCommand> {
    let track = project
        .tracks
        .iter()
        .find(|track| track.clips.iter().any(|clip| clip.id == clip_id))?;
    Some(EditCommand::ReplaceClips {
        remove: vec![(track.id, clip_id)],
        insert: vec![(track.id, edited)],
        moves: Default::default(),
    })
}

fn needs_reset(clip: &Clip, frame: u64) -> bool {
    let values = clip_values(clip, frame);
    values[..5]
        .iter()
        .zip([0f32, 0., 100., 0., 0.])
        .any(|(value, default)| *value != default)
        || rotation::sample(clip, frame, rotation::Axis::X).is_some_and(|value| value != 0.)
        || rotation::sample(clip, frame, rotation::Axis::Y).is_some_and(|value| value != 0.)
}

fn reset_command(project: &Project, clip_id: u64, frame: u64) -> Option<EditCommand> {
    let clip = project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .find(|clip| clip.id == clip_id)?;
    if clip.preview_locked {
        return None;
    }
    let original = clip_values(clip, frame);
    let mut working = project.clone();
    let mut changed = false;
    let run = |working: &mut Project, gesture: Gesture, target: [f32; 7]| -> Result<bool, ()> {
        let Some(command) = Drag {
            clip_id,
            frame,
            gesture,
            original,
            target,
            motion: None,
        }
        .command(working) else {
            return Ok(false);
        };
        working.execute(command).map_err(|_| ())?;
        Ok(true)
    };
    if original[0] != 0. || original[1] != 0. {
        let mut target = original;
        target[0] = 0.;
        target[1] = 0.;
        let applied = run(
            &mut working,
            Gesture::Move {
                start: Point::default(),
                zoom: 1.,
                projection: 1.,
                targets: Default::default(),
            },
            target,
        )
        .ok()?;
        changed |= applied;
    }
    for (index, default, gesture) in [
        (
            2,
            100.,
            Gesture::Scale {
                center: Point::default(),
                radius: 1.,
            },
        ),
        (
            3,
            0.,
            Gesture::Rotate {
                center: Point::default(),
                previous: Point::default(),
                angle: 0.,
            },
        ),
        (
            4,
            0.,
            Gesture::Depth {
                start: Point::default(),
                zoom: 1.,
                projection: 1.,
            },
        ),
    ] {
        if original[index] != default {
            let mut target = original;
            target[index] = default;
            let applied = run(&mut working, gesture, target).ok()?;
            changed |= applied;
        }
    }
    for axis in [rotation::Axis::X, rotation::Axis::Y] {
        let current = {
            let clip = working
                .tracks
                .iter()
                .flat_map(|track| &track.clips)
                .find(|clip| clip.id == clip_id)?;
            rotation::sample(clip, frame, axis)
        };
        let Some(current) = current else {
            continue;
        };
        if current == 0. {
            continue;
        }
        let clip = working
            .tracks
            .iter_mut()
            .flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)?;
        if !rotation::offset(clip, axis, -current) {
            return None;
        }
        changed = true;
    }
    if !changed {
        return None;
    }
    let edited = working
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .find(|clip| clip.id == clip_id)?
        .clone();
    replace_clip(project, clip_id, edited)
}

fn reset_view(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(clip_id) = super::selected_clip_in_project(view).map(|(_, clip)| clip.id) else {
        return;
    };
    let frame = view.project.current_frame;
    let Some(command) = reset_command(&view.project, clip_id, frame) else {
        view.status = "リセットする変形がありません";
        cx.notify();
        return;
    };
    match view.history.execute(&mut view.project, command) {
        Ok(()) => {
            super::schedule_autosave(view, cx);
            view.status = "3Dモデルの変形をリセットしました";
        }
        Err(error) => {
            super::report_project_error(view, "3Dモデルの変形をリセットできませんでした", error)
        }
    }
    cx.notify();
}

fn edit_parts(
    view: &mut Gallery,
    clip_id: u64,
    change: impl FnOnce(&Clip) -> Option<Clip>,
    cx: &mut Context<Gallery>,
) {
    let Some((_, clip)) = super::selected_clip_in_project(view) else {
        return;
    };
    if clip.id != clip_id || !supports_viewport(view) {
        return;
    }
    let Some(command) =
        change(clip).and_then(|edited| replace_clip(&view.project, clip_id, edited))
    else {
        view.status = "パーツ表示設定を更新できませんでした";
        cx.notify();
        return;
    };
    match view.history.execute(&mut view.project, command) {
        Ok(()) => {
            super::schedule_autosave(view, cx);
            schedule_preview(view, cx);
            view.status = "パーツ表示を変更しました";
        }
        Err(error) => super::report_project_error(view, "パーツ表示を変更できませんでした", error),
    }
    cx.notify();
}

fn action_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    palette: Palette,
    enabled: bool,
    selected: bool,
    cx: &Context<Gallery>,
    action: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static,
) -> Stateful<gpui::Div> {
    let callback: Rc<super::ButtonAction> =
        Rc::new(cx.listener(move |view, _, window, cx| action(view, window, cx)));
    let theme = palette.theme();
    let hint = hint.into();
    controls::button_with_state(
        id,
        label,
        theme,
        controls::ButtonState {
            enabled,
            selected,
            ..Default::default()
        },
    )
    .when(enabled, |button| {
        button
            .focusable()
            .tab_stop(true)
            .focus(move |style| style.border_dashed().border_color(palette.foreground))
            .tooltip(move |_, cx| {
                cx.new(|_| super::EditorTooltip {
                    text: hint.clone(),
                    theme,
                })
                .into()
            })
            .on_click(super::button_click_handler(callback.clone()))
            .on_key_down(super::button_key_handler(callback))
    })
}

fn bind_control(
    element: Stateful<gpui::Div>,
    palette: Palette,
    hint: impl Into<SharedString>,
    cx: &mut Context<Gallery>,
    action: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static,
) -> Stateful<gpui::Div> {
    let callback: Rc<super::ButtonAction> =
        Rc::new(cx.listener(move |view, _, window, cx| action(view, window, cx)));
    let theme = palette.theme();
    let hint = hint.into();
    element
        .focusable()
        .tab_stop(true)
        .focus(move |style| style.border_dashed().border_color(palette.foreground))
        .tooltip(move |_, cx| {
            cx.new(|_| super::EditorTooltip {
                text: hint.clone(),
                theme,
            })
            .into()
        })
        .on_click(super::button_click_handler(callback.clone()))
        .on_key_down(super::button_key_handler(callback))
}

pub(super) fn viewport_toggle(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> Option<impl IntoElement> {
    if view.mesh_viewport
        || !view.packages.enabled("composite")
        || !super::selected_clip_in_project(view).is_some_and(|(_, c)| {
            is_native_model(c)
                || c.ymmp_opaque
                    .as_ref()
                    .is_some_and(|o| !o.effects.is_empty())
        })
    {
        return None;
    }
    Some(
        div()
            .id("mesh-viewport-toggle-host")
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .child(action_button(
                "mesh-viewport-toggle",
                "3Dビューで編集",
                "3Dワークスペースを開く",
                palette,
                true,
                false,
                cx,
                |view, window, cx| {
                    Workspace::toggle(view, cx);
                    window.focus(&view.focus_handle);
                },
            )),
    )
}

#[derive(Clone, Copy)]
enum GizmoHandle {
    Move,
    Axis(usize),
    Scale,
    Rotate,
    LocalRot(rotation::Axis),
}

#[derive(Clone, Copy)]
struct GizmoContext {
    clip_id: u64,
    frame: u64,
    canvas: [f32; 2],
    zoom: f32,
    projection: f32,
    origin: [f32; 2],
    center: Point<Pixels>,
    values: [f32; 7],
    basis: gizmo::Basis,
}

fn nudge_gizmo(
    view: &mut Gallery,
    context: GizmoContext,
    handle: GizmoHandle,
    key: &str,
    shift: bool,
    cx: &mut Context<Gallery>,
) -> bool {
    let step = if shift { 10. } else { 1. };
    let mut target = context.values;
    match handle {
        GizmoHandle::Move => match key {
            "left" => target[0] -= step,
            "right" => target[0] += step,
            "up" => target[1] -= step,
            "down" => target[1] += step,
            _ => return false,
        },
        GizmoHandle::Axis(0) => match key {
            "left" => target[0] -= step,
            "right" => target[0] += step,
            _ => return false,
        },
        GizmoHandle::Axis(1) => match key {
            "up" => target[1] -= step,
            "down" => target[1] += step,
            _ => return false,
        },
        GizmoHandle::Axis(_) => match key {
            "up" => target[4] += step,
            "down" => target[4] -= step,
            _ => return false,
        },
        GizmoHandle::Scale => match key {
            "up" | "right" => target[2] += step,
            "down" | "left" => target[2] -= step,
            _ => return false,
        },
        GizmoHandle::Rotate => match key {
            "left" => target[3] -= step,
            "right" => target[3] += step,
            _ => return false,
        },
        GizmoHandle::LocalRot(axis) => {
            let index = axis.index();
            match key {
                "left" | "down" => target[index] -= step,
                "right" | "up" => target[index] += step,
                _ => return false,
            }
        }
    }
    if let GizmoHandle::Axis(axis)=handle {
        let delta=target[AXIS_INDICES[axis]]-context.values[AXIS_INDICES[axis]];
        for (i,j) in AXIS_INDICES.into_iter().enumerate(){
            target[j]=context.values[j]+context.basis.vectors[axis][i]*delta;
        }
    }
    for (index, property) in [
        (0, TransformProperty::PositionX),
        (1, TransformProperty::PositionY),
        (2, TransformProperty::Scale),
        (3, TransformProperty::Rotation),
        (4, TransformProperty::PositionZ),
        (5, TransformProperty::Rotation),
        (6, TransformProperty::Rotation),
    ] {
        target[index] = property.clamp(target[index]);
    }
    let gesture = match handle {
        GizmoHandle::Move => Gesture::Move {
            start: Point::default(),
            zoom: 1.,
            projection: 1.,
            targets: Default::default(),
        },
        GizmoHandle::Axis(axis) => Gesture::Axis {
            start: Point::default(),
            zoom: 1.,
            projection: 1.,
            axis,
            direction: context.basis.directions[axis],
            vector:context.basis.vectors[axis],
            projected_length: context.basis.scales[axis],
            targets: Default::default(),
        },
        GizmoHandle::Scale => Gesture::Scale {
            center: Point::default(),
            radius: 1.,
        },
        GizmoHandle::Rotate => Gesture::Rotate {
            center: Point::default(),
            previous: Point::default(),
            angle: 0.,
        },
        GizmoHandle::LocalRot(axis) => Gesture::RotateLocal {
            center: Point::default(),
            previous: Point::default(),
            angle: 0.,
            axis,
        },
    };
    let drag = Drag {
        clip_id: context.clip_id,
        frame: context.frame,
        gesture,
        original: context.values,
        target,
        motion: None,
    };
    let Some(command) = drag.command(&view.project) else {
        return true;
    };
    match view.history.execute(&mut view.project, command) {
        Ok(()) => {
            super::schedule_autosave(view, cx);
            view.status = "3Dモデルをキーボードで調整しました";
        }
        Err(error) => super::report_project_error(view, "3Dモデルを調整できませんでした", error),
    }
    cx.notify();
    true
}

#[allow(clippy::too_many_arguments)]
fn gizmo_handle(
    id: &'static str,
    label: &'static str,
    tip: &'static str,
    left: f32,
    top: f32,
    bg: u32,
    width: f32,
    palette: Palette,
    cx: &mut Context<Gallery>,
    context: GizmoContext,
    handle: GizmoHandle,
) -> impl IntoElement {
    let theme = palette.theme();
    div()
        .id(id)
        .absolute()
        .left(px(left - width / 2.))
        .top(px(top - 9.))
        .w(px(width))
        .h(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgb(0xffffff))
        .bg(rgba(bg))
        .text_color(rgb(0xffffff))
        .text_size(px(11.))
        .cursor(gpui::CursorStyle::OpenHand)
        .focusable()
        .tab_stop(true)
        .focus(move |style| style.border_dashed().border_color(palette.foreground))
        .on_key_down(
            cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if matches!(key, "left" | "right" | "up" | "down")
                    && nudge_gizmo(
                        view,
                        context,
                        handle,
                        key,
                        event.keystroke.modifiers.shift,
                        cx,
                    )
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }),
        )
        .tooltip(move |_, cx| {
            cx.new(|_| super::EditorTooltip {
                text: tip.into(),
                theme,
            })
            .into()
        })
        .child(label)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                window.focus(&view.focus_handle);
                let snap_targets = view.preview_snap.then(|| {
                    move_targets(
                        &view.project,
                        context.clip_id,
                        context.frame,
                        context.canvas,
                        context.zoom,
                        context.projection,
                        context.origin,
                        context.values,
                    )
                });
                let gesture = match handle {
                    GizmoHandle::Move => Gesture::Move {
                        start: event.position,
                        zoom: context.zoom,
                        projection: context.projection,
                        targets: snap_targets.clone().unwrap_or_default(),
                    },
                    GizmoHandle::Axis(axis) => Gesture::Axis {
                        start: event.position,
                        zoom: context.zoom,
                        projection: context.projection,
                        axis,
                        direction: context.basis.directions[axis],
                        vector:context.basis.vectors[axis],
                        projected_length: context.basis.scales[axis],
                        targets: if axis < 2 {
                            snap_targets.clone().unwrap_or_default()
                        } else {
                            Default::default()
                        },
                    },
                    GizmoHandle::Scale => {
                        let radius = length(event.position - context.center).max(1.);
                        Gesture::Scale {
                            center: context.center,
                            radius,
                        }
                    }
                    GizmoHandle::Rotate => Gesture::Rotate {
                        center: context.center,
                        previous: event.position - context.center,
                        angle: 0.,
                    },
                    GizmoHandle::LocalRot(axis) => Gesture::RotateLocal {
                        center: context.center,
                        previous: event.position - context.center,
                        angle: 0.,
                        axis,
                    },
                };
                let mut motion =
                    (matches!(handle, GizmoHandle::Move) && event.modifiers.alt).then(|| {
                        (
                            motion::Recorder::default(),
                            std::time::Instant::now(),
                            view.project
                                .tracks
                                .iter()
                                .flat_map(|track| &track.clips)
                                .find(|clip| clip.id == context.clip_id)
                                .map_or(context.frame, |clip| {
                                    clip.start_frame
                                        .saturating_add(clip.duration_frames)
                                        .saturating_sub(1)
                                }),
                        )
                    });
                if let Some((recorder, _, _)) = &mut motion {
                    recorder.record(context.frame, [context.values[0], context.values[1]]);
                }
                view.preview_position_drag = Some(Drag {
                    clip_id: context.clip_id,
                    frame: context.frame,
                    gesture,
                    original: context.values,
                    target: context.values,
                    motion,
                });
                cx.stop_propagation();
                cx.notify();
            }),
        )
}

pub(super) fn viewport(
    view: &Gallery,
    canvas: [f32; 2],
    zoom: f32,
    surface: [f32; 2],
    pan: Point<Pixels>,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> Option<impl IntoElement> {
    if !Workspace::visible(view)
        || view.is_playing
        || view.preview_image.is_none()
        || matches!(view.mesh_ui.tab, Tab::Mesh | Tab::Geometry | Tab::Shading | Tab::Nodes)
        || Workspace::navigating(view)
    {
        return None;
    }
    let (track_id, clip) = super::selected_clip_in_project(view)?;
    if !is_native_model(clip)
        || !view
            .project
            .tracks
            .iter()
            .any(|track| track.id == track_id && track.visible)
        || !controls_allowed(
            view.packages.enabled("composite"),
            true,
            clip.preview_locked,
        )
    {
        return None;
    }
    let frame = view.project.current_frame;
    if !has_preview_item(&view.project, clip, frame) {
        return None;
    }
    let (projection, origin) = projection_at(&view.project, clip, frame)?;
    let clip_id = clip.id;
    let drag = view.preview_position_drag.as_ref().filter(|drag| {
        drag.clip_id == clip_id
            && !matches!(drag.gesture, Gesture::Mesh { .. } | Gesture::Line { .. })
    });
    let values = drag.map_or_else(|| clip_values(clip, frame), |drag| drag.target);
    let local_x = rotation::sample(clip, frame, rotation::Axis::X);
    let local_y = rotation::sample(clip, frame, rotation::Axis::Y);
    let [x, y] = [0, 1].map(|i| canvas[i] / 2. + (values[i] - origin[i]) * projection * zoom);
    let center = point(px(x), px(y));
    let theme = palette.theme();
    let context = GizmoContext {
        clip_id,
        frame,
        canvas,
        zoom,
        projection,
        origin,
        center,
        values,
        basis: gizmo::basis(
            view.mesh_ui.transform.local,
            [
                rotation::sample(clip, frame, rotation::Axis::X).unwrap_or(0.),
                rotation::sample(clip, frame, rotation::Axis::Y).unwrap_or(0.),
                model_data(clip)
                    .and_then(|shape| {
                        crate::gpu_preview::mesh_parameter(
                            shape,
                            "LocalRotZ",
                            0.,
                            frame.saturating_sub(clip.start_frame),
                            clip.duration_frames,
                        )
                        .ok()
                    })
                    .unwrap_or(0.) + values[3],
            ],
        ),
    };
    let mut layer = div().absolute().inset_0();
    let lines_context = context;
    let lines = gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let context = lines_context;
            let origin = bounds.origin + point(px(x), px(y));
            for (axis, color) in [(0, 0xc0392bff), (1, 0x27ae60ff), (2, 0x2980b9ff)] {
                if !context.basis.visible[axis] {
                    continue;
                }
                let direction = context.basis.directions[axis];
                let end = origin + point(px(direction[0] * 44.), px(direction[1] * 44.));
                let mut path = gpui::PathBuilder::stroke(px(2.));
                path.move_to(origin);
                path.line_to(end);
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgba(color));
                }
            }
        },
    )
    .absolute()
    .inset_0();
    layer = layer.child(lines);
    let mut handles = vec![
        (
            GizmoHandle::Move,
            "mesh-gizmo-move",
            "✥",
            "ドラッグでX/Y移動（Shiftでスナップ解除・Altで軌跡記録）",
            0.,
            0.,
            0x34495eff,
            18.,
        ),
        (
            GizmoHandle::Axis(0),
            "mesh-gizmo-x",
            "X",
            "X軸ドラッグで水平移動",
            44.,
            0.,
            0xc0392bff,
            18.,
        ),
        (
            GizmoHandle::Axis(1),
            "mesh-gizmo-y",
            "Y",
            "Y軸ドラッグで垂直移動",
            0.,
            44.,
            0x27ae60ff,
            18.,
        ),
        (
            GizmoHandle::Axis(2),
            "mesh-gizmo-z",
            "Z",
            "Z軸ドラッグで奥行き移動",
            31.,
            -31.,
            0x2980b9ff,
            18.,
        ),
        (
            GizmoHandle::Scale,
            "mesh-gizmo-scale",
            "⤢",
            "ドラッグで拡大・縮小",
            -31.,
            31.,
            0x7f8c8dff,
            18.,
        ),
        (
            GizmoHandle::Rotate,
            "mesh-gizmo-rotate",
            "↻Z",
            "ドラッグで画面回転",
            -44.,
            0.,
            0x8e44adff,
            26.,
        ),
    ];
    if local_x.is_some() {
        handles.push((
            GizmoHandle::LocalRot(rotation::Axis::X),
            "mesh-gizmo-local-x",
            "↻X",
            "ローカルX軸で回転",
            -31.,
            -31.,
            0xd35400ff,
            26.,
        ));
    }
    if local_y.is_some() {
        handles.push((
            GizmoHandle::LocalRot(rotation::Axis::Y),
            "mesh-gizmo-local-y",
            "↻Y",
            "ローカルY軸で回転",
            0.,
            -44.,
            0xd35400ff,
            26.,
        ));
    }
    for (handle, id, label, tip, mut dx, mut dy, bg, width) in handles {
        if let GizmoHandle::Axis(axis) = handle {
            if !context.basis.visible[axis] {
                continue;
            }
            dx = context.basis.directions[axis][0] * 44.;
            dy = context.basis.directions[axis][1] * 44.;
        }
        layer = layer.child(gizmo_handle(
            id,
            label,
            tip,
            x + dx,
            y + dy,
            bg,
            width,
            palette,
            cx,
            context,
            handle,
        ));
    }
    if !view.mesh_ui.transforms() {
        return Some(layer);
    }
    let mut panel = div()
        .id("mesh-viewport-panel")
        .absolute()
        .left(px(8. + (canvas[0] - surface[0]) * 0.5) - pan.x)
        .top(px(8. + (canvas[1] - surface[1]) * 0.5) - pan.y)
        .w(px(214.))
        .max_h(px((surface[1] - 16.).max(1.)))
        .overflow_y_scroll()
        .occlude()
        .flex()
        .flex_col()
        .gap(px(5.))
        .p(px(8.))
        .border_1()
        .border_color(palette.border)
        .rounded(px(3.))
        .bg(palette.surface)
        .text_color(palette.foreground)
        .text_size(px(11.));
    panel = panel.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("3D編集ビューポート"),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(palette.muted)
                    .child(clip.name.clone()),
            ),
    );
    use super::{NumberTarget, Property};
    let mut rows = div().flex().flex_col().flex_shrink_0().gap(px(2.));
    for (index, label, unit, target) in [
        (
            0,
            "位置 X",
            "px",
            NumberTarget::Transform(Property::PositionX),
        ),
        (
            1,
            "位置 Y",
            "px",
            NumberTarget::Transform(Property::PositionY),
        ),
        (
            4,
            "奥行 Z",
            "px",
            NumberTarget::Transform(Property::PositionZ),
        ),
        (2, "拡大率", "%", NumberTarget::Transform(Property::Scale)),
        (5, "モデル回転 X", "°", NumberTarget::Mesh("LocalRotX")),
        (6, "モデル回転 Y", "°", NumberTarget::Mesh("LocalRotY")),
        (
            3,
            "描画回転 Z",
            "°",
            NumberTarget::Transform(Property::Rotation),
        ),
    ] {
        let editable = match target {
            NumberTarget::Transform(p) => {
                view.packages.enabled("motion") || clip.keyframes(p.model_property()).is_empty()
            }
            _ => {
                if index == 5 {
                    local_x.is_some()
                } else {
                    local_y.is_some()
                }
            }
        };
        let value = target.display_value(view, clip_id, values[index]);
        let displayed = value + target.origin(view);
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(22.))
            .child(label);
        rows = rows.child(if editable {
            row.child(super::number_input(
                view,
                clip_id,
                target,
                ("mesh-field", index),
                value,
                format!("{displayed:.2}{unit}"),
                2,
                palette,
                cx,
            ))
        } else if matches!(target, NumberTarget::Mesh(_)) {
            row.child("—")
        } else {
            row.child(format!("{displayed:.2}{unit}"))
        });
    }
    panel = panel.child(rows);
    let reset_enabled = !clip.preview_locked && needs_reset(clip, frame);
    let undo_enabled = view.history.can_undo();
    panel = panel.child(
        div()
            .flex()
            .gap(px(4.))
            .child(action_button(
                "mesh-viewport-reset",
                "リセット",
                "3Dモデルの位置・回転・拡大率を初期値に戻す",
                palette,
                reset_enabled,
                false,
                cx,
                |view, _, cx| reset_view(view, cx),
            ))
            .child(action_button(
                "mesh-viewport-undo",
                "元に戻す",
                "直前の編集を元に戻す (Ctrl+Z)",
                palette,
                undo_enabled,
                false,
                cx,
                |view, window, cx| {
                    super::run_editor_command(view, super::EditorCommand::Undo, window, cx);
                },
            )),
    );
    let part_list = parts::list(clip, crate::gpu_preview::mesh_part_names(clip));
    let selected = selected_part(clip_id);
    let any_hidden = part_list.iter().any(|part| part.hidden);
    panel = panel.child(
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .pt(px(3.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("パーツ")
                    .when(any_hidden, |row| {
                        row.child(action_button(
                            "mesh-viewport-show-all",
                            "すべて表示",
                            "非表示のパーツをすべて表示する",
                            palette,
                            true,
                            false,
                            cx,
                            move |view, _, cx| {
                                edit_parts(view, clip_id, parts::set_all_visible, cx)
                            },
                        ))
                    }),
            )
            .when_some(
                selected
                    .as_ref()
                    .and_then(|key| part_list.iter().find(|part| &part.key == key))
                    .map(|part| part.label.clone()),
                |section, name| {
                    section.child(
                        div()
                            .text_color(palette.muted)
                            .child(format!("選択中: {name}")),
                    )
                },
            )
            .when(part_list.is_empty(), |section| {
                section.child(div().text_color(palette.muted).child("名前付きパーツなし"))
            })
            .child(
                div()
                    .id("mesh-viewport-parts")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .max_h(px(140.))
                    .overflow_y_scroll()
                    .children(part_list.iter().enumerate().map(|(index, part)| {
                        let key = part.key.clone();
                        let label = part.label.clone();
                        let hidden = part.hidden;
                        let is_selected = selected.as_deref() == Some(part.key.as_str());
                        let select_key = key.clone();
                        let select_action =
                            move |_: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>| {
                                select_part(clip_id, select_key.clone());
                                cx.notify();
                            };
                        let toggle_key = key.clone();
                        let toggle_action =
                            move |view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>| {
                                select_part(clip_id, toggle_key.clone());
                                edit_parts(
                                    view,
                                    clip_id,
                                    |clip| parts::set_hidden(clip, &toggle_key, !hidden),
                                    cx,
                                );
                            };
                        let radio = bind_control(
                            controls::radio_button(
                                ("mesh-part-select", index),
                                label.clone(),
                                is_selected,
                                true,
                                theme,
                            ),
                            palette,
                            format!("パーツ「{label}」を選択"),
                            cx,
                            select_action,
                        );
                        let check = bind_control(
                            controls::check_box(
                                ("mesh-part-visible", index),
                                "表示",
                                !hidden,
                                theme,
                            ),
                            palette,
                            format!("パーツ「{label}」の表示を切り替え"),
                            cx,
                            toggle_action,
                        );
                        div()
                            .id(("mesh-part-row", index))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(is_selected, |row| row.bg(palette.hover))
                            .child(radio.flex_1().min_w_0())
                            .child(check.flex_none())
                    })),
            ),
    );
    layer = layer.child(panel);
    Some(layer)
}

pub(super) fn update(view: &mut Gallery, event: &MouseMoveEvent, cx: &mut Context<Gallery>) {
    let Some(drag) = &mut view.preview_position_drag else {
        return;
    };
    if event.pressed_button != Some(MouseButton::Left) {
        cancel(view, cx);
        return;
    }
    let old = drag.target;
    drag.update_target(event.position, view.preview_snap && !event.modifiers.shift);
    if view.mesh_viewport && !event.modifiers.shift {
        view.mesh_ui.quantize(drag);
    }
    let changed = old != drag.target;
    if let Some((recorder, started, last_frame)) = &mut drag.motion {
        let frame = motion::frame_at(
            drag.frame,
            started.elapsed(),
            view.project.frame_rate_num,
            view.project.frame_rate_den,
            *last_frame,
        );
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
    let Some(mut drag) = view.preview_position_drag.take() else {
        return;
    };
    drag.update_target(event.position, view.preview_snap && !event.modifiers.shift);
    if view.mesh_viewport && !event.modifiers.shift {
        view.mesh_ui.quantize(&mut drag);
    }
    let allowed = view
        .project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .find(|clip| clip.id == drag.clip_id)
        .is_none_or(|clip| {
            controls_allowed(
                view.packages.enabled("composite"),
                crate::gpu_preview::is_mesh(clip),
                clip.preview_locked,
            )
        });
    if !allowed {
        schedule_preview(view, cx);
        cx.notify();
        return;
    }
    if let Some((mut recorder, started, last_frame)) = drag.motion.take() {
        let frame = motion::frame_at(
            drag.frame,
            started.elapsed(),
            view.project.frame_rate_num,
            view.project.frame_rate_den,
            last_frame,
        );
        recorder.record(frame, drag.motion_position());
        let result = recorder
            .command(&view.project, drag.clip_id, 1.)
            .ok_or_else(|| "記録できる座標がありません".to_owned())
            .and_then(|(command, summary)| {
                view.history
                    .execute(&mut view.project, command)
                    .map(|()| summary)
            });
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
                Gesture::Axis { axis, .. } => match axis {
                    0 => "プレビュー上でX位置を変更しました",
                    1 => "プレビュー上でY位置を変更しました",
                    _ => "プレビュー上で奥行きを変更しました",
                },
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
            character: "A".into(),
            role: PortraitRole::Base,
            hide_when_no_speech: true,
        });
        let mut voice = clip(2, "voice", 10, 5, ClipKind::Audio);
        voice.voice = Some(VoiceLine {
            source: Default::default(),
            character: "A".into(),
            speaker: 3,
            text: "a".into(),
            spoken_text: "a".into(),
            custom_reading: false,
            custom_style: false,
            timed_duration: None,
            custom_tuning: Default::default(),
            tuning: None,
            pronounce: None,
        });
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
        item.shape = Some(Shape {
            kind: ShapeKind::Line,
            width: 100.,
            ..Default::default()
        });
        project.tracks[0].clips = vec![item];
        let mut drag = Drag {
            clip_id: 903,
            frame: 8,
            gesture: Gesture::Line {
                start: Point::default(),
                node: 1,
                handle: 0,
                scale: 2.,
                angle: 0.,
                flip: -1.,
                animate: true,
            },
            original: [50., 0., 0., 0., 0., 0., 0.],
            target: [50., 0., 0., 0., 0., 0., 0.],
            motion: None,
        };
        drag.update_target(point(px(-40.), px(0.)), false);
        let mut history = History::default();
        let edit = drag.command(&project).unwrap();
        history.execute(&mut project, edit).unwrap();
        let path = project.tracks[0].clips[0].line_path.as_ref().unwrap();
        assert_eq!(path.points[0].at(8)[0], -50.);
        assert_eq!(path.points[1].at(8)[0], 70.);
        assert_eq!(path.points[1].at(13)[0], 50.);
        assert!(path.points[1].channels[1].is_empty());
        if let Gesture::Line { animate, .. } = &mut drag.gesture {
            *animate = false;
        }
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
        let mut mesh = crate::standard::ENTRIES
            .iter()
            .find(|e| e.name == "MeshDeformationEffect")
            .unwrap()
            .create();
        mesh.mesh_size = Some([3, 3]);
        mesh.values.resize(19, 0.);
        clip.effects = vec![crate::document::ClipEffect::Standard(Box::new(mesh))];
        let mut drag = Drag {
            clip_id: clip.id,
            frame: 0,
            original: [0.; 7],
            target: [0.; 7],
            motion: None,
            gesture: Gesture::Mesh {
                start: Point::default(),
                index: 0,
                node: 8,
                scale: 0.5,
                angle: std::f32::consts::FRAC_PI_2,
                flip: -1.,
            },
        };
        let original = clip.effects.clone();
        drag.update_target(point(px(10.), px(20.)), false);
        let command = drag.command(&project).unwrap();
        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        let crate::document::ClipEffect::Standard(data) = &project.tracks[0].clips[0].effects[0]
        else {
            panic!()
        };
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
            Keyframe {
                frame: 0,
                value: 10.,
                interpolation: InterpolationMode::Step,
            },
            Keyframe {
                frame: 10,
                value: 20.,
                interpolation: InterpolationMode::Smoothstep,
            },
        ];
        let original = serde_json::to_value(&project).unwrap();
        let drag = Drag {
            clip_id,
            frame: 5,
            gesture: Gesture::Move {
                start: Default::default(),
                zoom: 0.5,
                projection: 1.0,
                targets: Default::default(),
            },
            original: [5., 10., 100., 0., 0., 0., 0.],
            target: [45., 30., 100., 0., 0., 0., 0.],
            motion: None,
        };
        let mut history = History::default();
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(
            AXES.map(|axis| project.value_at(clip_id, axis, 5)),
            [Some(45.), Some(30.)]
        );
        assert_eq!(project.tracks[0].clips[0].position_y_keyframes[1].frame, 5);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(
            AXES.map(|axis| project.value_at(clip_id, axis, 5)),
            [Some(45.), Some(30.)]
        );
    }

    #[test]
    fn preview_handles_snap_to_the_camera_center_and_ignore_hidden_depths() {
        let mut project = Project::sample();
        project.camera = Some(svvm_core::camera::CameraSettings {
            position: [50., -20., 100.],
            focal_length: 500.,
            ..Default::default()
        });
        let mut clip = crate::document::clip(12, "target", 0, 10, ClipKind::Image);
        clip.depth.z = 350.;
        let (projection, origin) = projection_at(&project, &clip, 0).unwrap();
        assert_eq!(projection, 2.);
        let targets = move_targets(
            &project,
            clip.id,
            0,
            [640., 360.],
            1.,
            projection,
            origin,
            [0.; 7],
        );
        let mut drag = Drag {
            clip_id: clip.id,
            frame: 0,
            original: [0.; 7],
            target: [0.; 7],
            motion: None,
            gesture: Gesture::Move {
                start: Point::default(),
                zoom: 1.,
                projection,
                targets,
            },
        };
        drag.update_target(point(px(99.), px(-41.)), true);
        assert_eq!(&drag.target[..2], &[50., -20.]);
        clip.depth.z = 600.;
        assert!(projection_at(&project, &clip, 0).is_none());
    }

    #[test]
    fn projected_move_drag_uses_screen_distance_for_position_and_snap() {
        let mut drag = Drag {
            clip_id: 1,
            frame: 0,
            original: [0., 0., 100., 0., 0., 0., 0.],
            target: [0., 0., 100., 0., 0., 0., 0.],
            motion: None,
            gesture: Gesture::Move {
                start: Point::default(),
                zoom: 1.0,
                projection: 0.5,
                targets: [vec![10.], vec![]],
            },
        };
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
        let mut drag = Drag {
            clip_id,
            frame: 5,
            original: values,
            target: values,
            motion: None,
            gesture: Gesture::Scale {
                center,
                radius: 36.,
            },
        };
        assert!(drag.update_target(center + point(px(54.), px(0.)), true));
        let mut history = History::default();
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(
            project.value_at(clip_id, TransformProperty::Scale, 5),
            Some(150.)
        );
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(
            project.value_at(clip_id, TransformProperty::Scale, 5),
            Some(100.)
        );

        let mut drag = Drag {
            clip_id,
            frame: 5,
            original: values,
            target: values,
            motion: None,
            gesture: Gesture::Rotate {
                center,
                previous: point(px(-36.), px(1.)),
                angle: 0.,
            },
        };
        assert!(!drag.update_target(center, true));
        assert!(drag.update_target(center + point(px(-36.), px(-1.)), true));
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let rotation = project
            .value_at(clip_id, TransformProperty::Rotation, 5)
            .unwrap();
        assert!((3.0..3.3).contains(&rotation), "{rotation}");
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(
            project.value_at(clip_id, TransformProperty::Rotation, 5),
            Some(0.)
        );
    }

    #[test]
    fn snap_uses_screen_distance_and_can_be_bypassed_at_the_same_pointer() {
        let mut drag = Drag {
            clip_id: 1,
            frame: 0,
            original: [30., 5., 100., 0., 0., 0., 0.],
            target: [30., 5., 100., 0., 0., 0., 0.],
            motion: None,
            gesture: Gesture::Move {
                start: Point::default(),
                zoom: 0.5,
                projection: 1.0,
                targets: [vec![0., 25.], vec![0., 5.]],
            },
        };
        let mouse = point(px(-13.), px(4.));
        assert!(drag.update_target(mouse, true));
        assert_eq!(drag.target[..2], [0., 13.]); // Y is exactly four screen pixels from the starting anchor.
        assert!(drag.update_target(mouse, false));
        assert_eq!(drag.target[..2], [4., 13.]);

        drag.gesture = Gesture::Rotate {
            center: Point::default(),
            previous: point(px(0.), px(-36.)),
            angle: 0.,
        };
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

        let mut drag = Drag {
            clip_id: 10_001,
            frame: 7,
            original: [3., 4., 100., 0., 0., 0., 0.],
            target: [3., 4., 100., 0., 0., 0., 0.],
            motion: None,
            gesture: Gesture::Move {
                start: Point::default(),
                zoom: 1.,
                projection: 1.,
                targets: Default::default(),
            },
        };
        drag.update_target(point(px(12.), px(8.)), false);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(
            project.tracks[0]
                .clips
                .iter()
                .map(|clip| (clip.position_x, clip.position_y))
                .collect::<Vec<_>>(),
            [(15., 12.), (15., 12.)]
        );
        assert_eq!(
            (
                project.tracks[1].clips[0].position_x,
                project.tracks[1].clips[0].position_y
            ),
            (3., 4.)
        );
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(
            (
                project.tracks[0].clips[0].position_x,
                project.tracks[0].clips[1].position_x
            ),
            (3., 3.)
        );

        drag.original = [3., 4., 100., 0., 0., 0., 0.];
        drag.target = [3., 4., 150., 0., 0., 0., 0.];
        drag.gesture = Gesture::Scale {
            center: Point::default(),
            radius: 36.,
        };
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert!(
            project.tracks[0]
                .clips
                .iter()
                .all(|clip| clip.scale == 150.)
        );
        assert!(history.undo(&mut project).unwrap());
        assert!(
            project.tracks[0]
                .clips
                .iter()
                .all(|clip| clip.scale == 100.)
        );

        drag.target = [3., 4., 100., 30., 0., 0., 0.];
        drag.gesture = Gesture::Rotate {
            center: Point::default(),
            previous: Point::default(),
            angle: 30.,
        };
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert!(
            project.tracks[0]
                .clips
                .iter()
                .all(|clip| clip.rotation == 30.)
        );
        assert!(history.undo(&mut project).unwrap());
        assert!(
            project.tracks[0]
                .clips
                .iter()
                .all(|clip| clip.rotation == 0.)
        );
    }

    #[test]
    fn depth_drag_updates_position_z_with_undo_and_preserves_existing_keys() {
        let mut project = Project::sample();
        let clip_id = project.tracks[0].clips[0].id;
        let mut history = History::default();

        // Static depth uses SetTransform and restores the original depth on undo.
        project.tracks[0].clips[0].depth.z = 10.;
        let original = serde_json::to_value(&project).unwrap();
        let mut drag = Drag {
            clip_id,
            frame: 5,
            original: [0., 0., 100., 0., 10., 0., 0.],
            target: [0., 0., 100., 0., 10., 0., 0.],
            gesture: Gesture::Depth {
                start: Point::default(),
                zoom: 0.5,
                projection: 1.0,
            },
            motion: None,
        };
        assert!(drag.update_target(point(px(0.), px(-15.)), true));
        assert_eq!(drag.target[4], 40.);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.tracks[0].clips[0].depth.z, 40.);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);

        // Existing z keyframes receive a key at the current frame and keep the rest.
        project.tracks[0].clips[0].z_keyframes = vec![
            Keyframe {
                frame: 0,
                value: 10.,
                interpolation: InterpolationMode::Step,
            },
            Keyframe {
                frame: 10,
                value: 30.,
                interpolation: InterpolationMode::Smoothstep,
            },
        ];
        let original = serde_json::to_value(&project).unwrap();
        let mut drag = Drag {
            clip_id,
            frame: 5,
            original: [0., 0., 100., 0., 20., 0., 0.],
            target: [0., 0., 100., 0., 20., 0., 0.],
            gesture: Gesture::Depth {
                start: Point::default(),
                zoom: 0.5,
                projection: 1.0,
            },
            motion: None,
        };
        assert!(drag.update_target(point(px(0.), px(-10.)), true));
        assert_eq!(drag.target[4], 40.);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let keys = &project.tracks[0].clips[0].z_keyframes;
        assert_eq!(
            keys.iter()
                .map(|key| (key.frame, key.value))
                .collect::<Vec<_>>(),
            [(0, 10.), (5, 40.), (10, 30.)]
        );
        assert_eq!(
            project.value_at(clip_id, TransformProperty::PositionZ, 5),
            Some(40.)
        );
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

        let mut drag = Drag {
            clip_id,
            frame: 7,
            original: [0., 0., 100., 0., 0., 10., 10.],
            target: [0., 0., 100., 0., 0., 10., 10.],
            gesture: Gesture::RotateLocal {
                center: Point::default(),
                previous: Point::default(),
                angle: 0.,
                axis: rotation::Axis::X,
            },
            motion: None,
        };
        drag.target[5] = 25.;
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let shape = &project.tracks[0].clips[0]
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter;
        assert_eq!(shape["LocalRotX"], serde_json::json!(25.0));
        assert_eq!(
            shape["LocalRotY"]["Values"],
            serde_json::json!([{"Value": 0.0}, {"Value": 20.0}])
        );
        assert_eq!(shape["Unknown"], serde_json::json!([1, "a"]));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);

        let drag = Drag {
            clip_id,
            frame: 7,
            original: [0., 0., 100., 0., 0., 10., 10.],
            target: [0., 0., 100., 0., 0., 10., 25.],
            gesture: Gesture::RotateLocal {
                center: Point::default(),
                previous: Point::default(),
                angle: 0.,
                axis: rotation::Axis::Y,
            },
            motion: None,
        };
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        let shape = &project.tracks[0].clips[0]
            .ymmp_opaque
            .as_ref()
            .unwrap()
            .shape
            .as_ref()
            .unwrap()
            .shape_parameter;
        assert_eq!(
            shape["LocalRotY"]["Values"],
            serde_json::json!([{"Value": 15.0}, {"Value": 35.0}])
        );
        assert_eq!(shape["LocalRotY"]["AnimationType"], "直線移動");
        assert_eq!(
            shape["LocalRotY"]["Extra"],
            serde_json::json!({"keep": true})
        );
        assert_eq!(
            rotation::sample(&project.tracks[0].clips[0], 7, rotation::Axis::Y),
            Some(25.)
        );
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
        let mut drag = Drag {
            clip_id,
            frame: 0,
            original: [0., 0., 100., 0., 0., 0., 0.],
            target: [0., 0., 100., 0., 0., 0., 0.],
            gesture: Gesture::RotateLocal {
                center,
                previous: point(px(-36.), px(1.)),
                angle: 0.,
                axis: rotation::Axis::X,
            },
            motion: None,
        };
        assert!(drag.update_target(center + point(px(-36.), px(-1.)), true));
        assert!((3.0..3.3).contains(&drag.target[5]), "{}", drag.target[5]);
        drag.target[5] = 20.;
        assert!(drag.command(&project).is_some());

        // Unsupported animated LocalRotY must not be overwritten.
        drag.original[6] = 5.;
        drag.target[6] = 15.;
        drag.gesture = Gesture::RotateLocal {
            center,
            previous: Point::default(),
            angle: 0.,
            axis: rotation::Axis::Y,
        };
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
            position: [50., -20., 100.],
            focal_length: 500.,
            ..Default::default()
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
        let view =
            svvm_core::camera::CameraView::new(project.camera.as_ref().unwrap(), 0, project.width);
        assert_eq!(projection_at(&project, item, 0), view.perspective(0.));
    }

    fn viewport_model_clip(parameter: serde_json::Value) -> Clip {
        use crate::document::{YmmpOpaque, YmmpOpaqueShape, clip};
        let mut item = clip(77, "model", 0, 20, ClipKind::Image);
        item.ymmp_opaque = Some(Box::new(YmmpOpaque {
            shape: Some(Box::new(YmmpOpaqueShape {
                sources: Default::default(),
                shape_type2: "Iyahon_D3D11Renderer_Core.Model3D.D3DModelShapePlugin, Iyahon_D3D11Renderer_Core".into(),
                shape_parameter: parameter,
                shape_type: None,
            })),
            effects: Vec::new(),
        }));
        item
    }

    #[test]
    fn viewport_only_targets_native_iyahon_models() {
        let mut project = Project::sample();
        let model = viewport_model_clip(serde_json::json!({"ShapeKind": 13}));
        assert!(is_native_model(&model));
        let plain = project.tracks[0].clips[0].clone();
        assert!(!is_native_model(&plain));
        project.tracks[0].clips = vec![model];
        let clip = &project.tracks[0].clips[0];
        assert!(is_native_model(clip));
        assert!(clip_values(clip, 0).len() == 7);
    }

    #[test]
    fn axis_gesture_moves_one_axis_snaps_and_undoes_through_position_and_depth_commands() {
        let mut project = Project::sample();
        let clip_id = project.tracks[0].clips[0].id;
        let mut history = History::default();
        let original = [0., 0., 100., 0., 0., 0., 0.];
        let mut drag = Drag {
            clip_id,
            frame: 5,
            original,
            target: original,
            motion: None,
            gesture: Gesture::Axis {
                start: Point::default(),
                zoom: 1.,
                projection: 0.5,
                axis: 0,
                direction: [1., 0.],
                vector:[1.,0.,0.],
                projected_length: 1.,
                targets: [vec![10.], vec![0.]],
            },
        };
        assert!(drag.update_target(point(px(10.), px(30.)), false));
        assert_eq!(drag.target, [20., 0., 100., 0., 0., 0., 0.]);
        // 8 px snaps to the same 10 px anchor: no new preview is needed.
        assert!(!drag.update_target(point(px(8.), px(0.)), true));
        assert_eq!(drag.target[0], 20.);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(
            project.value_at(clip_id, TransformProperty::PositionX, 5),
            Some(20.)
        );
        assert_eq!(
            project.value_at(clip_id, TransformProperty::PositionY, 5),
            Some(0.)
        );
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(
            project.value_at(clip_id, TransformProperty::PositionX, 5),
            Some(0.)
        );

        let mut drag = Drag {
            clip_id,
            frame: 5,
            original,
            target: original,
            motion: None,
            gesture: Gesture::Axis {
                start: Point::default(),
                zoom: 1.,
                projection: 0.5,
                axis: 2,
                direction: [std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2],
                vector:[0.,0.,1.],
                projected_length: 1.,
                targets: Default::default(),
            },
        };
        assert!(drag.update_target(point(px(7.071), px(-7.071)), false));
        assert!((drag.target[4] - 20.).abs() < 0.01, "{:?}", drag.target);
        let command = drag.command(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(
            project.value_at(clip_id, TransformProperty::PositionZ, 5),
            Some(drag.target[4])
        );
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(
            project.value_at(clip_id, TransformProperty::PositionZ, 5),
            Some(0.)
        );
    }

    #[test]
    fn local_axis_drag_uses_projected_length_and_screen_direction() {
        let mut drag = Drag {
            clip_id: 1,
            frame: 0,
            original: [0.; 7],
            target: [0.; 7],
            motion: None,
            gesture: Gesture::Axis {
                start: Point::default(),
                zoom: 1.,
                projection: 2.,
                axis: 0,
                direction: [0., 1.],
                vector:[0.,1.,0.],
                projected_length: 0.5,
                targets: [vec![], vec![5.]],
            },
        };
        assert!(drag.update_target(point(px(100.), px(10.)), false));
        assert_eq!(drag.target[0], 0.);
        assert_eq!(drag.target[1], 10.);
        assert!(drag.update_target(point(px(0.), px(3.)), true));
        assert_eq!(drag.target[1], 5.);
    }

    #[test]
    fn viewport_reset_restores_all_transforms_and_local_rotation_in_one_undo() {
        let mut project = Project::sample();
        let mut item = viewport_model_clip(serde_json::json!({
            "ShapeKind": 13,
            "LocalRotX": 10.0,
            "LocalRotY": {"AnimationType": "直線移動", "Values": [{"Value": 0.0}, {"Value": 20.0}]}
        }));
        item.position_x = 30.;
        item.position_y = -15.;
        item.scale = 150.;
        item.rotation = 45.;
        item.depth.z = 60.;
        project.tracks[0].clips = vec![item];
        let clip_id = project.tracks[0].clips[0].id;
        let original = serde_json::to_value(&project).unwrap();
        let command = reset_command(&project, clip_id, 5).unwrap();
        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        let clip = &project.tracks[0].clips[0];
        let values = clip_values(clip, 5);
        assert_eq!(&values[..5], &[0., 0., 100., 0., 0.]);
        assert!(
            values[5].abs() < 1e-4 && values[6].abs() < 1e-4,
            "{values:?}"
        );
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
        assert!(reset_command(&project, clip_id, 5).is_some());

        project.tracks[0].clips[0].preview_locked = true;
        assert!(reset_command(&project, clip_id, 5).is_none());
    }

    #[test]
    fn viewport_part_visibility_reuses_replace_clips_and_undoes() {
        let mut project = Project::sample();
        let item = viewport_model_clip(serde_json::json!({
            "ShapeKind": 13,
            "EmbeddedMeshData": r#"{"pt":["Body","Arm"],"p":[],"f":[]}"#
        }));
        project.tracks[0].clips = vec![item];
        let clip_id = project.tracks[0].clips[0].id;
        let original = serde_json::to_value(&project).unwrap();
        let clip = project.tracks[0].clips[0].clone();
        let edited = parts::set_hidden(&clip, "Arm", true).unwrap();
        let command = replace_clip(&project, clip_id, edited).unwrap();
        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        let listed = parts::list(
            &project.tracks[0].clips[0],
            vec!["Body".into(), "Arm".into()],
        );
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|part| part.key == "Arm" && part.hidden));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
    }
}
