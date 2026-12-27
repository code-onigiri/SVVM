use super::{Bone, Mat3, euler_to_quat, quat_from_axis_angle, quat_to_euler, quat_to_mat, rotate};

const MAX_PHYS_BODIES: usize = 256;
const MAX_COLLIDERS: usize = 128;
const MAX_LOOKBACK: i64 = 45;
const DT: f32 = 1.0 / 30.0;
const DT2: f32 = DT * DT;
const SUBSTEPS: usize = 2;
const COLLISION_PASSES: usize = 5;
const DEFAULT_MAX_SWING: f32 = 55.0 * std::f32::consts::PI / 180.0;
const MIN_SWING: f32 = 3.0 * std::f32::consts::PI / 180.0;
const MAX_SWING: f32 = 65.0 * std::f32::consts::PI / 180.0;

pub(super) struct IkLink {
    pub bone: i32,
    pub limits: Option<([f32; 3], [f32; 3])>,
}

pub(super) struct Ik {
    pub target: i32,
    pub loops: i32,
    pub limit_angle: f32,
    pub links: Vec<IkLink>,
}

pub(super) struct RigidBody {
    pub bone: i32,
    pub group: u8,
    pub mask: u16,
    pub shape: u8,
    pub size: [f32; 3],
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub lin_damp: f32,
    pub mode: u8,
}

pub(super) struct Joint {
    pub rb_a: i32,
    pub rb_b: i32,
    pub rot_min: [f32; 3],
    pub rot_max: [f32; 3],
    pub spring_rot: [f32; 3],
}

pub(super) struct BodyMotion {
    pub bone: usize,
    pub mode: u8,
    pub arm: [f32; 3],
    pub disp: [f32; 3],
}

#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub stiffness: f32,
    pub drag: f32,
    pub gravity: f32,
    pub wind_strength: f32,
    pub wind_dir_deg: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            stiffness: 1.0,
            drag: 1.0,
            gravity: 1.0,
            wind_strength: 0.0,
            wind_dir_deg: 0.0,
        }
    }
}

struct DynBody {
    bone: usize,
    lever: [f32; 3],
    lever_len: f32,
    mode: u8,
    group: u8,
    mask: u16,
    radius: f32,
    drag_base: f32,
    stiffness: f32,
    max_swing: f32,
    limits: Option<([f32; 3], [f32; 3])>,
    parent: i32,
}

struct Collider {
    bone: usize,
    offset: [f32; 3],
    half: Option<[f32; 3]>,
    radius: f32,
    group: u8,
    mask: u16,
    slot: i32,
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

fn dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = sub(a, b);
    dot(d, d)
}

fn normalize(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = len(a);
    if l > 1e-6 && l.is_finite() {
        Some(scale(a, 1.0 / l))
    } else {
        None
    }
}

fn rotate_axis(v: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let c = angle.cos();
    let s = angle.sin();
    let d = dot(axis, v) * (1.0 - c);
    let x = cross(axis, v);
    [
        v[0] * c + x[0] * s + axis[0] * d,
        v[1] * c + x[1] * s + axis[1] * d,
        v[2] * c + x[2] * s + axis[2] * d,
    ]
}

fn from_to_quat(from: [f32; 3], to: [f32; 3]) -> [f32; 4] {
    let d = dot(from, to).clamp(-1.0, 1.0);
    if d > 0.99999 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let axis = cross(from, to);
    if let Some(axis) = normalize(axis) {
        quat_from_axis_angle(axis, d.acos())
    } else {
        let ortho = if from[1].abs() < 0.9 {
            cross(from, [0.0, 1.0, 0.0])
        } else {
            cross(from, [1.0, 0.0, 0.0])
        };
        quat_from_axis_angle(
            normalize(ortho).unwrap_or([1.0, 0.0, 0.0]),
            std::f32::consts::PI,
        )
    }
}

fn body_axis(rot: [f32; 3]) -> [f32; 3] {
    let v = rotate_axis([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], rot[2]);
    let v = rotate_axis(v, [1.0, 0.0, 0.0], rot[0]);
    rotate_axis(v, [0.0, 1.0, 0.0], rot[1])
}

fn capsule_half(body: &RigidBody) -> Option<[f32; 3]> {
    if body.shape != 2 || body.size[1] <= 1e-6 {
        return None;
    }
    let up = body_axis(body.rot);
    let half = body.size[1].abs() * 0.5;
    Some([up[0] * half, up[1] * half, -up[2] * half])
}

fn body_radius(body: &RigidBody, min_radius: f32) -> f32 {
    let r = match body.shape {
        0 => body.size[0].abs(),
        1 => (body.size[0].abs() + body.size[1].abs() + body.size[2].abs()) / 3.0,
        2 => body.size[0].abs(),
        _ => 0.0,
    };
    r.max(min_radius)
}

fn max_abs(v: [f32; 3]) -> f32 {
    v[0].abs().max(v[1].abs()).max(v[2].abs())
}

fn nearest_on_segment(a: [f32; 3], b: [f32; 3], p: [f32; 3]) -> [f32; 3] {
    let ab = sub(b, a);
    let len_sq = dot(ab, ab);
    if len_sq < 1e-12 {
        return a;
    }
    let t = (dot(sub(p, a), ab) / len_sq).clamp(0.0, 1.0);
    add(a, scale(ab, t))
}

fn is_ancestor_bone(bones: &[Bone], anc_bone: i32, desc_bone: i32) -> bool {
    if anc_bone < 0
        || desc_bone < 0
        || anc_bone as usize >= bones.len()
        || desc_bone as usize >= bones.len()
    {
        return false;
    }
    let mut cur = bones[desc_bone as usize].parent;
    let mut guard = 0;
    while cur >= 0 && (cur as usize) < bones.len() && guard < 64 {
        if cur == anc_bone {
            return true;
        }
        cur = bones[cur as usize].parent;
        guard += 1;
    }
    false
}

fn limit_direction(
    head: [f32; 3],
    tail: [f32; 3],
    rest_dir: [f32; 3],
    arm_len: f32,
    body: &DynBody,
) -> [f32; 3] {
    let cur = sub(tail, head);
    let cur_len = len(cur);
    if cur_len < 1e-5 {
        return tail;
    }
    let mut dir = scale(cur, 1.0 / cur_len);
    let mut clamped = false;
    let angle = dot(dir, rest_dir).clamp(-1.0, 1.0).acos();
    if angle > body.max_swing {
        if let Some(axis) = normalize(cross(dir, rest_dir)) {
            dir = rotate_axis(dir, axis, angle - body.max_swing);
            if let Some(next) = normalize(dir) {
                dir = next;
            }
            clamped = true;
        }
    }
    if let Some((min, max)) = body.limits {
        let q = from_to_quat(rest_dir, dir);
        let mut e = quat_to_euler(q);
        let mut changed = false;
        for k in 0..3 {
            let c = e[k].clamp(min[k], max[k]);
            if (c - e[k]).abs() > 1e-7 {
                e[k] = c;
                changed = true;
            }
        }
        if changed {
            let qc = euler_to_quat(e);
            dir = rotate(quat_to_mat(qc), rest_dir);
            if let Some(next) = normalize(dir) {
                dir = next;
            }
            clamped = true;
        }
    }
    if clamped {
        add(head, scale(dir, arm_len))
    } else {
        tail
    }
}

pub(super) fn simulate(
    bones: &[Bone],
    bodies: &[RigidBody],
    joints: &[Joint],
    colliders_enabled: bool,
    frame: f32,
    pose_at: impl FnMut(f32) -> Result<(Vec<[f32; 3]>, Vec<Mat3>), String>,
) -> Result<Vec<BodyMotion>, String> {
    simulate_with(
        bones,
        bodies,
        joints,
        colliders_enabled,
        frame,
        |_| Settings::default(),
        pose_at,
    )
}

pub(super) fn simulate_with(
    bones: &[Bone],
    bodies: &[RigidBody],
    joints: &[Joint],
    colliders_enabled: bool,
    frame: f32,
    settings_at: impl Fn(f32) -> Settings,
    mut pose_at: impl FnMut(f32) -> Result<(Vec<[f32; 3]>, Vec<Mat3>), String>,
) -> Result<Vec<BodyMotion>, String> {
    let bone_count = bones.len();
    if bone_count == 0 || bodies.is_empty() {
        return Ok(Vec::new());
    }
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for bone in bones {
        for k in 0..3 {
            min[k] = min[k].min(bone.pos[k]);
            max[k] = max[k].max(bone.pos[k]);
        }
    }
    let extent = (max[0] - min[0]).max(max[1] - min[1]).max(max[2] - min[2]);
    let model_scale = if extent.is_finite() {
        (extent / 1.5).clamp(0.05, 100.0)
    } else {
        1.0
    };
    let min_radius = 0.01 * model_scale;

    // Map rigid body index -> dynamic slot.
    let mut body_slot = vec![-1i32; bodies.len()];
    let mut dyns: Vec<DynBody> = Vec::new();
    let mut seen_bones = vec![false; bone_count];
    let mut colliders: Vec<Collider> = Vec::new();
    for (bi, body) in bodies.iter().enumerate() {
        if body.bone < 0 || body.bone as usize >= bone_count {
            continue;
        }
        let bone = body.bone as usize;
        let offset = sub(body.pos, bones[bone].pos);
        if body.mode == 0 {
            if colliders_enabled && colliders.len() < MAX_COLLIDERS {
                let radius = body_radius(body, min_radius);
                colliders.push(Collider {
                    bone,
                    offset,
                    half: capsule_half(body),
                    radius,
                    group: body.group,
                    mask: body.mask,
                    slot: -1,
                });
            }
            continue;
        }
        if dyns.len() >= MAX_PHYS_BODIES || seen_bones[bone] {
            continue;
        }
        seen_bones[bone] = true;
        let mut lever = offset;
        if len(lever) < 1e-5 {
            lever = bones[bone].tail;
        }
        let lever_len = len(lever);
        let mut stiffness = 24.0f32;
        let mut max_swing = DEFAULT_MAX_SWING;
        let mut limits = None;
        let mut parent = -1i32;
        let mut chosen: Option<&Joint> = None;
        for joint in joints {
            if joint.rb_b != bi as i32 {
                continue;
            }
            let new_anc = joint.rb_a >= 0
                && (joint.rb_a as usize) < bodies.len()
                && is_ancestor_bone(bones, bodies[joint.rb_a as usize].bone, body.bone);
            let replace = match chosen {
                None => true,
                Some(old) => {
                    let old_anc = old.rb_a >= 0
                        && (old.rb_a as usize) < bodies.len()
                        && is_ancestor_bone(bones, bodies[old.rb_a as usize].bone, body.bone);
                    !old_anc && new_anc
                }
            };
            if replace {
                chosen = Some(joint);
            }
        }
        if let Some(joint) = chosen {
            let spring = max_abs(joint.spring_rot);
            if spring > 1e-4 {
                stiffness = (spring * 2.0 + 4.0).clamp(1.0, 200.0);
            }
            let valid_limits = joint
                .rot_min
                .iter()
                .zip(joint.rot_max.iter())
                .all(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi);
            if valid_limits {
                let lim = max_abs(joint.rot_min).max(max_abs(joint.rot_max));
                if lim > 1e-3 {
                    max_swing = lim.clamp(MIN_SWING, MAX_SWING);
                    limits = Some((
                        [joint.rot_min[0], joint.rot_min[1], -joint.rot_max[2]],
                        [joint.rot_max[0], joint.rot_max[1], -joint.rot_min[2]],
                    ));
                }
            }
            if joint.rb_a >= 0 && (joint.rb_a as usize) < bodies.len() {
                parent = joint.rb_a;
            }
        }
        let radius = body_radius(body, min_radius);
        let damp = (1.0 - body.lin_damp.clamp(0.0, 1.0) * 0.15).clamp(0.7, 0.999);
        let drag_base = (1.0 - damp.sqrt()).clamp(0.02, 0.98);
        let slot = dyns.len() as i32;
        body_slot[bi] = slot;
        dyns.push(DynBody {
            bone,
            lever,
            lever_len,
            mode: body.mode,
            group: body.group,
            mask: body.mask,
            radius,
            drag_base,
            stiffness,
            max_swing,
            limits,
            parent,
        });
        // Dynamic bodies also collide with other bodies (PMX dynamic colliders).
        if colliders_enabled && colliders.len() < MAX_COLLIDERS {
            colliders.push(Collider {
                bone,
                offset,
                half: capsule_half(body),
                radius,
                group: body.group,
                mask: body.mask,
                slot,
            });
        }
    }
    if dyns.is_empty() {
        return Ok(Vec::new());
    }
    // Resolve joint parent body index -> dynamic slot.
    let mut parent_slot = vec![-1i32; dyns.len()];
    for (i, d) in dyns.iter().enumerate() {
        if d.parent >= 0 && (d.parent as usize) < body_slot.len() {
            let slot = body_slot[d.parent as usize];
            if slot >= 0 && slot != i as i32 {
                parent_slot[i] = slot;
            }
        }
    }

    let t = frame.floor() as i64;
    let start = t.saturating_sub(MAX_LOOKBACK).max(0);
    let count = dyns.len();
    let mut pos = vec![[0.0f32; 3]; count];
    let mut prev = vec![[0.0f32; 3]; count];
    let mut anchors = vec![[0.0f32; 3]; count];
    let mut heads = vec![[0.0f32; 3]; count];
    let mut arms = vec![[0.0f32; 3]; count];
    let mut col_static = vec![([0.0f32; 3], [0.0f32; 3]); colliders.len()];

    let mut last = pose_at(start as f32)?;
    for i in 0..count {
        let d = &dyns[i];
        let arm = rotate(last.1[d.bone], d.lever);
        let anchor = add(last.0[d.bone], arm);
        pos[i] = anchor;
        prev[i] = anchor;
    }
    let step_force = DT2 / SUBSTEPS as f32;
    let keep_power = 2.0 / SUBSTEPS as f32;
    for step in (start + 1)..=t {
        let settings = settings_at(step as f32);
        let stiffness_scale = if settings.stiffness.is_finite() {
            settings.stiffness
        } else {
            1.0
        };
        let drag_scale = if settings.drag.is_finite() {
            settings.drag
        } else {
            1.0
        };
        let gravity_scale = if settings.gravity.is_finite() {
            settings.gravity
        } else {
            1.0
        };
        let wind_mag = if settings.wind_strength.is_finite() {
            settings.wind_strength.clamp(0.0, 10.0)
        } else {
            0.0
        };
        let wind_rad = if settings.wind_dir_deg.is_finite() {
            settings.wind_dir_deg.to_radians()
        } else {
            0.0
        };
        let wind_dir = [wind_rad.sin(), 0.0, wind_rad.cos()];
        let time_sec = step as f32 / 30.0;
        let gravity_mag = 9.8 * model_scale * 0.5;

        last = pose_at(step as f32)?;
        for i in 0..count {
            let d = &dyns[i];
            arms[i] = rotate(last.1[d.bone], d.lever);
            heads[i] = last.0[d.bone];
            anchors[i] = add(heads[i], arms[i]);
        }
        for (ci, c) in colliders.iter().enumerate() {
            if c.slot < 0 {
                let rotm = last.1[c.bone];
                let center = add(last.0[c.bone], rotate(rotm, c.offset));
                let end = match c.half {
                    Some(h) => add(center, rotate(rotm, h)),
                    None => center,
                };
                col_static[ci] = (center, end);
            }
        }
        for _sub in 0..SUBSTEPS {
            for i in 0..count {
                let d = &dyns[i];
                let old_p = pos[i];
                let head = heads[i];
                let anchor = anchors[i];
                let rest_dir = normalize(arms[i]);
                let mut target = anchor;
                let ps = parent_slot[i];
                if ps >= 0 && (ps as usize) < count {
                    let pj = ps as usize;
                    target = add(anchor, sub(pos[pj], anchors[pj]));
                }
                let eff_drag = (d.drag_base * drag_scale).clamp(0.02, 0.98);
                let keep = (1.0 - eff_drag).powf(keep_power);
                let eff_stiff = (d.stiffness * stiffness_scale).clamp(0.0, 200.0);
                let mut vel = sub(old_p, prev[i]);
                if d.lever_len > 1e-5 {
                    let max_in = d.lever_len * 0.18;
                    let vl = len(vel);
                    if vl > max_in && vl.is_finite() {
                        vel = scale(vel, max_in / vl);
                    }
                }
                vel = scale(vel, keep);
                let spring = scale(sub(target, old_p), eff_stiff * step_force);
                let mut ext = [0.0, -gravity_mag * gravity_scale, 0.0];
                if wind_mag > 1e-4 {
                    let gust = 0.5
                        + 0.5
                            * (0.65 * (time_sec * 2.3 + i as f32 * 1.17).sin()
                                + 0.35 * (time_sec * 5.1 + i as f32 * 0.73).sin());
                    let accel = wind_mag * (0.55 + 0.90 * gust) * 0.85 * gravity_mag / 0.25;
                    ext[0] += wind_dir[0] * accel;
                    ext[1] += wind_dir[1] * accel;
                    ext[2] += wind_dir[2] * accel;
                }
                let grav = scale(ext, step_force);
                let mut next = add(add(old_p, vel), add(spring, grav));
                if let Some(rest_dir) = rest_dir {
                    if d.lever_len > 1e-5 {
                        next = limit_direction(head, next, rest_dir, d.lever_len, d);
                    }
                }
                let pre_col = next;
                let prev_tail = old_p;
                if !colliders.is_empty() {
                    for _pass in 0..COLLISION_PASSES {
                        let mut pushed_any = false;
                        for ci in 0..colliders.len() {
                            let c = &colliders[ci];
                            if c.radius <= 0.0 {
                                continue;
                            }
                            if d.group >= 16 || c.group >= 16 || d.group == c.group {
                                continue;
                            }
                            if c.slot == i as i32 || c.bone == d.bone {
                                continue;
                            }
                            if (d.mask & (1u16 << c.group)) == 0
                                || (c.mask & (1u16 << d.group)) == 0
                            {
                                continue;
                            }
                            let (center, cap_end) = if c.slot >= 0 {
                                let slot = c.slot as usize;
                                if slot >= count {
                                    continue;
                                }
                                let center = pos[slot];
                                let end = match c.half {
                                    Some(h) => add(center, rotate(last.1[c.bone], h)),
                                    None => center,
                                };
                                (center, end)
                            } else {
                                col_static[ci]
                            };
                            let keep_dist = c.radius + d.radius;
                            if keep_dist <= 1e-6 {
                                continue;
                            }
                            let check_mid = d.lever_len > keep_dist * 0.45;
                            let start_s = if check_mid { 0 } else { 1 };
                            for s in start_s..2 {
                                let frac = if s == 0 { 0.70 } else { 1.0 };
                                let sample = if s == 1 {
                                    next
                                } else {
                                    add(head, scale(sub(next, head), frac))
                                };
                                let near = if c.half.is_some() {
                                    nearest_on_segment(center, cap_end, sample)
                                } else {
                                    center
                                };
                                let apart = sub(sample, near);
                                let dist_sq = dot(apart, apart);
                                if dist_sq >= keep_dist * keep_dist {
                                    continue;
                                }
                                let dist = if dist_sq > 1e-10 { dist_sq.sqrt() } else { 0.0 };
                                let prev_sample = if s == 1 {
                                    prev_tail
                                } else {
                                    add(head, scale(sub(prev_tail, head), frac))
                                };
                                let prev_near = if c.half.is_some() {
                                    nearest_on_segment(center, cap_end, prev_sample)
                                } else {
                                    center
                                };
                                let prev_apart = sub(prev_sample, prev_near);
                                let prev_sq = dot(prev_apart, prev_apart);
                                let push_dir = if prev_sq > (keep_dist * 0.5) * (keep_dist * 0.5)
                                    && dot(apart, prev_apart) < 0.0
                                {
                                    normalize(prev_apart).unwrap_or([0.0, 1.0, 0.0])
                                } else if dist > 1e-5 {
                                    scale(apart, 1.0 / dist)
                                } else {
                                    normalize(add(sub(sample, head), [0.0, 1e-5, 0.0]))
                                        .unwrap_or([0.0, 1.0, 0.0])
                                };
                                if s == 0 {
                                    let nudged = add(next, scale(push_dir, keep_dist - dist));
                                    if let Some(dir) = normalize(sub(nudged, head)) {
                                        next = add(head, scale(dir, d.lever_len));
                                    } else {
                                        next = nudged;
                                    }
                                } else {
                                    let pushed = add(near, scale(push_dir, keep_dist));
                                    if let Some(dir) = normalize(sub(pushed, head)) {
                                        next = add(head, scale(dir, d.lever_len));
                                    } else {
                                        next = pushed;
                                    }
                                }
                                pushed_any = true;
                            }
                        }
                        if !pushed_any {
                            break;
                        }
                    }
                }
                if d.lever_len > 1e-5 {
                    let cur = sub(next, head);
                    let cur_len = len(cur);
                    if (cur_len - d.lever_len).abs() > 1e-5 {
                        if let Some(dir) = normalize(cur) {
                            next = add(head, scale(dir, d.lever_len));
                        } else {
                            next = anchor;
                        }
                    }
                }
                let hit = dist_sq(next, pre_col) > 1e-10;
                let mut actual_disp = sub(next, old_p);
                if hit {
                    actual_disp = scale(actual_disp, 0.25);
                }
                if d.lever_len > 1e-5 {
                    let max_out = d.lever_len * 0.14;
                    let dl = len(actual_disp);
                    if dl > max_out && dl.is_finite() {
                        actual_disp = scale(actual_disp, max_out / dl);
                    }
                }
                let new_prev = sub(next, actual_disp);
                if next.iter().all(|x| x.is_finite()) && new_prev.iter().all(|x| x.is_finite()) {
                    prev[i] = new_prev;
                    pos[i] = next;
                } else {
                    prev[i] = anchor;
                    pos[i] = anchor;
                }
            }
        }
    }

    let mut motions = Vec::with_capacity(count);
    for i in 0..count {
        let d = &dyns[i];
        let arm = rotate(last.1[d.bone], d.lever);
        let anchor = add(last.0[d.bone], arm);
        let disp = sub(pos[i], anchor);
        if disp.iter().all(|x| x.is_finite()) && arm.iter().all(|x| x.is_finite()) {
            motions.push(BodyMotion {
                bone: d.bone,
                mode: d.mode,
                arm,
                disp,
            });
        }
    }
    Ok(motions)
}
