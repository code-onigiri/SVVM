use super::super::{Draw, primitive};
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Ik {
    root: usize,
    mid: usize,
    tip: usize,
    target: V,
    pole: V,
}
type V = [f32; 3];
#[derive(Default)]
pub(crate) struct Deform {
    pub points: Vec<V>,
    pub indices: Vec<Vec<usize>>,
    morphs: HashMap<String, Vec<(usize, V)>>,
    bones: HashMap<String, usize>,
    heads: Vec<V>,
    parents: Vec<Option<usize>>,
    order: Vec<usize>,
    weights: Vec<[(usize, f32); 4]>,
    timeline: Option<pmx_pose::Timeline>,
    ik: Vec<Ik>,
}
fn bytes(value: &Value) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(value.as_str().ok_or("Missing vertex data")?)
        .map_err(|e| e.to_string())
}
fn from_to(a: V, b: V) -> [[f32; 3]; 3] {
    let norm = |v: V| scale3(v, dot3(v, v).sqrt().max(1e-12).recip());
    let a = norm(a);
    let b = norm(b);
    let c = dot3(a, b).clamp(-1., 1.);
    let axis = cross3(a, b);
    let s = dot3(axis, axis).sqrt();
    if s < 1e-7 {
        if c > 0. {
            return [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        }
        let basis = if a[0].abs() < 0.9 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        };
        let axis = norm(cross3(a, basis));
        return std::array::from_fn(|i| {
            std::array::from_fn(|j| 2. * axis[i] * axis[j] - if i == j { 1. } else { 0. })
        });
    }
    quat_to_mat(quat_from_axis_angle(scale3(axis, 1. / s), s.atan2(c)))
}
fn rotate_subtree(
    root: usize,
    pivot: V,
    delta: [[f32; 3]; 3],
    parents: &[Option<usize>],
    order: &[usize],
    t: &mut [V],
    matrices: &mut [[[f32; 3]; 3]],
    affected: &mut [bool],
) {
    for &i in order {
        affected[i] = i == root || parents[i].is_some_and(|parent| affected[parent]);
        if affected[i] {
            t[i] = add3(pivot, rotate(delta, sub3(t[i], pivot)));
            matrices[i] = mul3(delta, matrices[i]);
        }
    }
}
fn solve_ik(
    ik: Ik,
    parents: &[Option<usize>],
    order: &[usize],
    t: &mut [V],
    matrices: &mut [[[f32; 3]; 3]],
    affected: &mut [bool],
) {
    let r = t[ik.root];
    let m = t[ik.mid];
    let tip = t[ik.tip];
    let l1 = dot3(sub3(m, r), sub3(m, r)).sqrt();
    let l2 = dot3(sub3(tip, m), sub3(tip, m)).sqrt();
    if l1 < 1e-8 || l2 < 1e-8 {
        return;
    }
    let to_target = sub3(ik.target, r);
    let raw_distance = dot3(to_target, to_target).sqrt();
    if raw_distance < 1e-8 {
        return;
    }
    let distance = raw_distance.clamp((l1 - l2).abs().max(1e-8), l1 + l2);
    let axis = scale3(to_target, 1. / raw_distance);
    let pole = sub3(ik.pole, r);
    let bend = sub3(pole, scale3(axis, dot3(pole, axis)));
    let bend_len = dot3(bend, bend).sqrt();
    let bend = if bend_len < 1e-8 {
        let basis = if axis[0].abs() < 0.9 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        };
        let fallback = cross3(axis, basis);
        scale3(fallback, dot3(fallback, fallback).sqrt().max(1e-12).recip())
    } else {
        scale3(bend, 1. / bend_len)
    };
    let along = (l1 * l1 + distance * distance - l2 * l2) / (2. * distance);
    let height = (l1 * l1 - along * along).max(0.).sqrt();
    let desired_mid = add3(add3(r, scale3(axis, along)), scale3(bend, height));
    rotate_subtree(
        ik.root,
        r,
        from_to(sub3(m, r), sub3(desired_mid, r)),
        parents,
        order,
        t,
        matrices,
        affected,
    );
    let mid = t[ik.mid];
    let tip = t[ik.tip];
    rotate_subtree(
        ik.mid,
        mid,
        from_to(sub3(tip, mid), sub3(add3(r, scale3(axis, distance)), mid)),
        parents,
        order,
        t,
        matrices,
        affected,
    );
}
impl Deform {
    pub fn bytes(&self) -> usize {
        self.points.len() * 12
            + self
                .indices
                .iter()
                .map(|a| a.capacity() * size_of::<usize>())
                .sum::<usize>()
            + self
                .morphs
                .values()
                .map(|a| a.capacity() * size_of::<(usize, V)>())
                .sum::<usize>()
            + self.weights.capacity() * size_of::<[(usize, f32); 4]>()
            + self.timeline.as_ref().map_or(0, pmx_pose::Timeline::bytes)
            + self.ik.capacity() * size_of::<Ik>()
    }
    pub fn load(&mut self, s: &Value) -> Result<[Vec<String>; 2], String> {
        let mut names = [vec![], vec![]];
        if let Some(raw) = s["CustomShapeKeysData"].as_str().filter(|s| !s.is_empty()) {
            let data = pmx_pose::unpack(raw, "ISK1:").ok_or("Invalid ISK1")?;
            for k in data["k"].as_array().ok_or("Missing shape keys")? {
                let name = k["n"].as_str().ok_or("Missing key name")?;
                if k["vc"] != self.points.len() {
                    continue;
                }
                let ids = bytes(&k["i"])?;
                let deltas = bytes(&k["p"])?;
                if ids.len() % 4 != 0 || deltas.len() != ids.len() * 3 {
                    return Err("Invalid morph data".into());
                }
                let mut values = vec![];
                for (i, d) in ids.chunks_exact(4).zip(deltas.chunks_exact(12)) {
                    let index = u32::from_le_bytes(i.try_into().unwrap()) as usize;
                    let v: V = std::array::from_fn(|a| {
                        f32::from_le_bytes(d[a * 4..a * 4 + 4].try_into().unwrap())
                    });
                    if index >= self.points.len() || !v.iter().all(|n| n.is_finite()) {
                        return Err("Invalid morph vertex".into());
                    }
                    values.push((index, v));
                }
                self.morphs.insert(name.to_owned(), values);
                names[1].push(name.to_owned());
            }
        }
        if let Some(raw) = s["CustomRigData"].as_str().filter(|s| !s.is_empty()) {
            let rig = pmx_pose::unpack(raw, "IRG1:").ok_or("Invalid IRG1")?;
            let Some(bones) = rig["b"].as_array() else {
                return Ok(names);
            };
            if bones.len() > 4096 {
                return Err("Too many bones".into());
            }
            for (i, b) in bones.iter().enumerate() {
                let n = b["n"].as_str().ok_or("Missing bone name")?.to_owned();
                if self.bones.insert(n.clone(), i).is_some() {
                    return Err("Duplicate bone".into());
                }
                names[0].push(n);
                self.heads
                    .push(serde_json::from_value(b["h"].clone()).map_err(|_| "Invalid bone head")?);
            }
            self.parents = bones
                .iter()
                .map(|b| b["p"].as_str().and_then(|p| self.bones.get(p).copied()))
                .collect();
            let mut seen = vec![0; bones.len()];
            for start in 0..bones.len() {
                let begin = self.order.len();
                let mut current = Some(start);
                while let Some(i) = current {
                    if seen[i] == 2 {
                        break;
                    }
                    if seen[i] == 1 {
                        return Err("Circular bone hierarchy".into());
                    }
                    seen[i] = 1;
                    self.order.push(i);
                    current = self.parents[i];
                }
                self.order[begin..].reverse();
                for &i in &self.order[begin..] {
                    seen[i] = 2;
                }
            }
            if let Some(iks) = rig["ik"].as_array() {
                if iks.len() > self.heads.len().min(128) {
                    return Err("Too many IK constraints".into());
                }
                for entry in iks {
                    let get = |key: &str| {
                        entry[key]
                            .as_str()
                            .and_then(|name| self.bones.get(name))
                            .copied()
                    };
                    let root = get("root").ok_or("Invalid IK root")?;
                    let mid = get("mid").ok_or("Invalid IK middle bone")?;
                    let tip = get("tip").ok_or("Invalid IK tip")?;
                    if self.parents[mid] != Some(root) || self.parents[tip] != Some(mid) {
                        return Err("IK bones must form a two-bone chain".into());
                    }
                    let target: V = serde_json::from_value(entry["target"].clone())
                        .map_err(|_| "Invalid IK target")?;
                    let pole: V = serde_json::from_value(entry["pole"].clone())
                        .map_err(|_| "Invalid IK pole")?;
                    if !target.iter().chain(&pole).all(|value| value.is_finite()) {
                        return Err("Non-finite IK control".into());
                    }
                    self.ik.push(Ik {
                        root,
                        mid,
                        tip,
                        target,
                        pole,
                    });
                }
            }
            if rig["cw"] == true && rig["wc"] == self.points.len() {
                let ids = bytes(&rig["wb"])?;
                let w = bytes(&rig["ww"])?;
                if ids.len() != self.points.len() * 8 || w.len() != self.points.len() * 4 {
                    return Err("Invalid rig weights".into());
                }
                for (indices, weights) in ids.chunks_exact(8).zip(w.chunks_exact(4)) {
                    let total = weights.iter().map(|&v| v as f32).sum::<f32>().max(1.);
                    self.weights.push(std::array::from_fn(|i| {
                        (
                            u16::from_le_bytes([indices[2 * i], indices[2 * i + 1]]) as usize,
                            weights[i] as f32 / total,
                        )
                    }));
                }
            }
            self.timeline = s["BonePoseTimelineData"]
                .as_str()
                .and_then(|raw| pmx_pose::parse_timeline(raw, |n| self.bones.get(n).copied()));
        }
        Ok(names)
    }
    pub fn pose(
        &self,
        base: &[Draw],
        s: &Value,
        frame: u64,
        duration: u64,
        origin: V,
        factor: f32,
    ) -> Result<Vec<Draw>, String> {
        let mut points = std::borrow::Cow::Borrowed(self.points.as_slice());
        pmx_pose::for_each_entry(s, "ShapeKeys", |entry| {
            if entry["IsEnabled"] == false {
                return;
            }
            let Some(ds) = entry["KeyName"].as_str().and_then(|n| self.morphs.get(n)) else {
                return;
            };
            let weight = primitive::value(entry, "Weight", 0., frame, duration) * 0.01;
            if weight != 0. {
                let p = points.to_mut();
                for &(i, d) in ds {
                    p[i] = add3(p[i], scale3(d, weight));
                }
            }
        });
        if !self.weights.is_empty()
            && (!self.ik.is_empty() || self.timeline.is_some() || pmx_pose::bone_tracks_present(s))
        {
            let n = self.bones.len();
            let mut t = vec![[0.; 3]; n];
            let mut q = vec![[0., 0., 0., 1.]; n];
            if let Some(timeline) = &self.timeline {
                timeline.evaluate(frame as f32, &mut t, &mut q)
            }
            pmx_pose::eval_bone_tracks(
                s,
                frame,
                duration,
                &mut |name| self.bones.get(name).copied(),
                &mut t,
                &mut q,
            );
            let mut matrices = vec![[[0.; 3]; 3]; n];
            for &i in &self.order {
                let r = quat_to_mat(q[i]);
                let h = self.heads[i];
                t[i] = sub3(add3(h, t[i]), rotate(r, h));
                if let Some(parent) = self.parents[i] {
                    t[i] = add3(t[parent], rotate(matrices[parent], t[i]));
                    matrices[i] = mul3(matrices[parent], r);
                } else {
                    matrices[i] = r;
                }
            }
            if !self.ik.is_empty() {
                // Skinning uses affine offsets; IK operates on posed joint positions.
                for i in 0..n {
                    t[i] = add3(t[i], rotate(matrices[i], self.heads[i]));
                }
                let mut affected = vec![false; n];
                for &ik in &self.ik {
                    solve_ik(
                        ik,
                        &self.parents,
                        &self.order,
                        &mut t,
                        &mut matrices,
                        &mut affected,
                    );
                }
                for i in 0..n {
                    t[i] = sub3(t[i], rotate(matrices[i], self.heads[i]));
                }
            }
            for (v, weights) in points.to_mut().iter_mut().zip(&self.weights) {
                let mut out = [0.; 3];
                let mut sum = 0.;
                for &(i, w) in weights {
                    if w > 0. && i < n {
                        out = add3(out, scale3(add3(rotate(matrices[i], *v), t[i]), w));
                        sum += w;
                    }
                }
                if sum > 0. {
                    *v = scale3(out, 1. / sum);
                }
            }
        }
        let mut draws = base.to_vec();
        if matches!(points, std::borrow::Cow::Owned(_)) {
            for (d, indices) in draws.iter_mut().zip(&self.indices) {
                let mesh = std::sync::Arc::make_mut(&mut d.mesh);
                for (vertex, &i) in mesh.iter_mut().zip(indices) {
                    let p = scale3(sub3(points[i], origin), factor);
                    if !p.iter().all(|n| n.is_finite()) {
                        return Err("Non-finite deformed vertex".into());
                    }
                    vertex[..3].copy_from_slice(&p);
                }
                for tri in mesh.chunks_exact_mut(3) {
                    let p = |i: usize| [tri[i][0], tri[i][1], tri[i][2]];
                    let n = cross3(sub3(p(1), p(0)), sub3(p(2), p(0)));
                    let len = dot3(n, n).sqrt();
                    if len > 1e-8 {
                        for v in tri {
                            v[3..6].copy_from_slice(&scale3(n, 1. / len));
                        }
                    }
                }
            }
        }
        Ok(draws)
    }
}

#[cfg(test)]
mod ik_tests {
    use super::*;

    #[test]
    fn two_bone_ik_reaches_target_through_transformed_parent() {
        let parent_rotation = [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]];
        let parents = [None, Some(0), Some(1), Some(2)];
        let order = [0, 1, 2, 3];
        let mut t = [[5., 2., 0.], [5., 2., 0.], [5., 3., 0.], [5., 4., 0.]];
        let mut matrices = [
            parent_rotation,
            parent_rotation,
            parent_rotation,
            parent_rotation,
        ];
        solve_ik(
            Ik {
                root: 1,
                mid: 2,
                tip: 3,
                target: [6., 3., 0.],
                pole: [5., 2., 1.],
            },
            &parents,
            &order,
            &mut t,
            &mut matrices,
            &mut [false; 4],
        );
        let err = dot3(sub3(t[3], [6., 3., 0.]), sub3(t[3], [6., 3., 0.])).sqrt();
        assert!(err < 1e-4, "tip missed target by {err}");
        assert!((dot3(sub3(t[2], t[1]), sub3(t[2], t[1])).sqrt() - 1.).abs() < 1e-4);
    }
}
