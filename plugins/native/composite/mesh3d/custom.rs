use super::super::{Draw, primitive};
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::collections::HashMap;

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
}
fn bytes(value: &Value) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(value.as_str().ok_or("Missing vertex data")?)
        .map_err(|e| e.to_string())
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
        if !self.weights.is_empty() && (self.timeline.is_some() || pmx_pose::bone_tracks_present(s))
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
