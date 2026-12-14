use super::{Keyframe, global_timing, sample_keys, valid_channel_modes};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind { #[default] Straight, QuadraticBezier, CubicBezier }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineJoin { Miter, Bevel, #[default] Round, MiterOrBevel }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinePoint {
    // X, Y, tangent angle (degrees), incoming length, outgoing length.
    pub values: [f32; 5],
    #[serde(skip_serializing_if = "static_point")]
    pub channels: [Vec<Keyframe>; 5],
}

fn static_point(keys: &[Vec<Keyframe>; 5]) -> bool { keys.iter().all(Vec::is_empty) }

impl Default for LinePoint {
    fn default() -> Self {
        Self { values: [0., 0., 0., 25., 25.], channels: Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinePath {
    pub kind: LineKind,
    pub closed: bool,
    pub join: LineJoin,
    pub miter: f32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub miter_keys: Vec<Keyframe>,
    pub fill_argb: u32,
    pub points: Vec<LinePoint>,
}

impl Default for LinePath {
    fn default() -> Self { Self::straight(200.) }
}

fn valid(value: f32, keys: &[Keyframe], min: f32) -> bool {
    let range = min..=100_000.;
    range.contains(&value) && valid_channel_modes(keys)
        && keys.windows(2).all(|pair| pair[0].frame < pair[1].frame)
        && keys.iter().all(|key| key.interpolation.valid() && range.contains(&key.value))
}

fn set(base: &mut f32, keys: &mut Vec<Keyframe>, frame: u64, value: f32) -> Result<(), String> {
    if keys.is_empty() { *base = value; }
    else if let Ok(at) = keys.binary_search_by_key(&frame, |k| k.frame) { keys[at].value = value; }
    else if global_timing(keys) || keys[0].interpolation.ignores_markers() {
        return Err("この移動方式では既存のキーを選んでください。".into());
    } else {
        let at = keys.partition_point(|k| k.frame < frame);
        let interpolation = keys[at.saturating_sub(1)].interpolation;
        keys.insert(at, Keyframe { frame, value, interpolation });
    }
    Ok(())
}

impl LinePoint {
    pub(crate) fn at(&self, frame: u64) -> [f32; 5] {
        std::array::from_fn(|i| {
            let keys = &self.channels[i];
            if keys.is_empty() { self.values[i] }
            else { sample_keys(keys, frame).clamp(if i < 3 { -100_000. } else { 0. }, 100_000.) }
        })
    }

    pub(crate) fn set(&mut self, i: usize, frame: u64, value: f32) -> Result<(), String> {
        set(&mut self.values[i], &mut self.channels[i], frame, value)
    }
}

impl LinePath {
    pub(crate) fn straight(width: f32) -> Self {
        let points = [-width / 2., width / 2.].into_iter().map(|x| {
            let mut point = LinePoint::default();
            point.values[0] = x;
            point
        }).collect();
        Self { kind: LineKind::Straight, closed: false, join: LineJoin::Round, miter: 100.,
            miter_keys: Vec::new(), fill_argb: 0, points }
    }

    pub(crate) fn validate(&self) -> bool {
        self.points.len() >= 2 && valid(self.miter, &self.miter_keys, 0.)
            && self.points.iter().all(|point| point.values.iter().enumerate().all(|(i, &v)| {
                valid(v, &point.channels[i], if i < 3 { -100_000. } else { 0. })
            }))
    }

    pub(crate) fn miter_at(&self, frame: u64) -> f32 {
        if self.miter_keys.is_empty() { self.miter } else { sample_keys(&self.miter_keys, frame).clamp(0., 100_000.) }
    }

    pub(crate) fn set_miter(&mut self, frame: u64, value: f32) -> Result<(), String> {
        set(&mut self.miter, &mut self.miter_keys, frame, value)
    }

    pub(crate) fn channels(&self) -> impl Iterator<Item = &Vec<Keyframe>> {
        std::iter::once(&self.miter_keys).chain(self.points.iter().flat_map(|p| &p.channels))
    }

    pub(crate) fn channels_mut(&mut self) -> impl Iterator<Item = &mut Vec<Keyframe>> {
        std::iter::once(&mut self.miter_keys).chain(self.points.iter_mut().flat_map(|p| &mut p.channels))
    }

    pub(crate) fn animated(&self) -> bool { self.channels().any(|keys| keys.len() > 1) }
}
