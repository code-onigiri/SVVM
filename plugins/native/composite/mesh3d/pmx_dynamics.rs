use super::{rotate, Bone, Mat3};

const MAX_PHYS_BODIES: usize = 256;
const MAX_COLLIDERS: usize = 128;
const MAX_LOOKBACK: i64 = 45;
const DT: f32 = 1.0 / 30.0;
const DT2: f32 = DT * DT;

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

struct DynBody {
    bone: usize,
    lever: [f32; 3],
    mode: u8,
    group: u8,
    mask: u16,
    radius: f32,
    damp: f32,
    stiffness: f32,
    max_swing: f32,
    parent: i32,
}

struct Collider {
    bone: usize,
    offset: [f32; 3],
    radius: f32,
    group: u8,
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

fn body_radius(body: &RigidBody, min_radius: f32) -> f32 {
    let r = match body.shape {
        0 => body.size[0].abs(),
        1 => (body.size[0].abs() + body.size[1].abs() + body.size[2].abs()) / 6.0,
        2 => body.size[0].abs().max(body.size[1].abs() * 0.5),
        _ => 0.0,
    };
    r.max(min_radius)
}

fn max_abs(v: [f32; 3]) -> f32 {
    v[0].abs().max(v[1].abs()).max(v[2].abs())
}

pub(super) fn simulate(
    bones: &[Bone],
    bodies: &[RigidBody],
    joints: &[Joint],
    colliders_enabled: bool,
    frame: f32,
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
    let gravity = -9.8 * model_scale * 0.5;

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
        if body.mode == 0 {
            if colliders_enabled && colliders.len() < MAX_COLLIDERS {
                let offset = sub(body.pos, bones[bone].pos);
                let radius = body_radius(body, min_radius);
                colliders.push(Collider {
                    bone,
                    offset,
                    radius,
                    group: body.group,
                });
            }
            continue;
        }
        if dyns.len() >= MAX_PHYS_BODIES || seen_bones[bone] {
            continue;
        }
        seen_bones[bone] = true;
        let mut lever = sub(body.pos, bones[bone].pos);
        if len(lever) < 1e-5 {
            lever = bones[bone].tail;
        }
        let mut stiffness = 24.0f32;
        let mut max_swing = std::f32::consts::PI * 0.75;
        let mut parent = -1i32;
        for joint in joints {
            if joint.rb_b != bi as i32 {
                continue;
            }
            let spring = max_abs(joint.spring_rot);
            if spring > 1e-4 {
                stiffness = (spring * 2.0 + 4.0).clamp(1.0, 200.0);
            }
            let lim = max_abs(joint.rot_min).max(max_abs(joint.rot_max));
            if lim > 1e-3 {
                max_swing = lim.clamp(0.05, std::f32::consts::PI * 0.95);
            }
            if joint.rb_a >= 0 && (joint.rb_a as usize) < bodies.len() {
                parent = joint.rb_a;
            }
            break;
        }
        body_slot[bi] = dyns.len() as i32;
        dyns.push(DynBody {
            bone,
            lever,
            mode: body.mode,
            group: body.group,
            mask: body.mask,
            radius: body_radius(body, min_radius),
            damp: (1.0 - body.lin_damp.clamp(0.0, 1.0) * 0.15).clamp(0.7, 0.999),
            stiffness,
            max_swing,
            parent,
        });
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

    let mut last = pose_at(start as f32)?;
    for i in 0..count {
        let d = &dyns[i];
        let arm = rotate(last.1[d.bone], d.lever);
        let anchor = add(last.0[d.bone], arm);
        pos[i] = anchor;
        prev[i] = anchor;
    }
    for step in (start + 1)..=t {
        last = pose_at(step as f32)?;
        for i in 0..count {
            let d = &dyns[i];
            arms[i] = rotate(last.1[d.bone], d.lever);
            heads[i] = last.0[d.bone];
            anchors[i] = add(heads[i], arms[i]);
        }
        let mut collider_world: Vec<([f32; 3], f32, u8)> = Vec::with_capacity(colliders.len());
        for c in &colliders {
            let center = add(last.0[c.bone], rotate(last.1[c.bone], c.offset));
            collider_world.push((center, c.radius, c.group));
        }
        for i in 0..count {
            let d = &dyns[i];
            let old_p = pos[i];
            let anchor = anchors[i];
            let mut target = anchor;
            let ps = parent_slot[i];
            if ps >= 0 && (ps as usize) < count {
                let pj = ps as usize;
                target = add(anchor, sub(pos[pj], anchors[pj]));
            }
            let vel = scale(sub(old_p, prev[i]), d.damp);
            let spring = scale(sub(target, old_p), d.stiffness * DT2);
            let grav = [0.0, gravity * DT2, 0.0];
            let mut next = add(add(old_p, vel), add(spring, grav));
            // Joint angular limit relative to the animated arm.
            if len(arms[i]) > 1e-5 && len(sub(next, heads[i])) > 1e-5 {
                let cur = sub(next, heads[i]);
                let cl = len(cur);
                if let (Some(cur_dir), Some(rest_dir)) = (normalize(cur), normalize(arms[i])) {
                    let ang = dot(cur_dir, rest_dir).clamp(-1.0, 1.0).acos();
                    if ang > d.max_swing {
                        let desired = if let Some(axis) = normalize(cross(cur_dir, rest_dir)) {
                            rotate_axis(cur_dir, axis, ang - d.max_swing)
                        } else {
                            let refv = if rest_dir[0].abs() < 0.9 {
                                [1.0, 0.0, 0.0]
                            } else {
                                [0.0, 1.0, 0.0]
                            };
                            let axis = normalize(cross(rest_dir, refv)).unwrap_or([1.0, 0.0, 0.0]);
                            rotate_axis(rest_dir, axis, d.max_swing)
                        };
                        next = add(heads[i], scale(desired, cl));
                    }
                }
            }
            let mut new_prev = old_p;
            for &(center, radius, group) in &collider_world {
                if d.group == group || (d.mask & (1u16 << group)) == 0 {
                    continue;
                }
                let r = radius + d.radius;
                let diff = sub(next, center);
                let dist = len(diff);
                if dist < r {
                    let nrm = normalize(diff).unwrap_or([0.0, 1.0, 0.0]);
                    let pushed = add(center, scale(nrm, r));
                    let mut v = sub(next, old_p);
                    let vn = dot(v, nrm);
                    if vn < 0.0 {
                        v = sub(v, scale(nrm, vn));
                    }
                    next = pushed;
                    new_prev = sub(next, v);
                }
            }
            if next.iter().all(|x| x.is_finite()) {
                prev[i] = new_prev;
                pos[i] = next;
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
