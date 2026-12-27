use crate::document::ClipEffect;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

mod camera;
mod dots;
mod dynamics;
mod entrance;
pub mod grading;
mod layers;
mod modulation;
pub mod noise;
mod optics;
mod oscillate;
mod page_turn;
mod particles;
mod pattern;
pub mod shader;
pub mod sound;
mod transform;
mod warp;
mod gradient;
pub mod legacy;

pub use gradient::{gradient_stops, parse_argb, parse_argb_hex, read_stops, stop_array, stop_text};
pub use legacy::upgrade_mesh;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Animated,
    Fixed,
    Scalar,
    Flag,
    Choice(&'static [&'static str]),
}
#[derive(Debug, Clone, Copy)]
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub default: f32,
    pub min: f32,
    pub max: f32,
    pub slider: (f32, f32),
}
impl Param {
    const fn slider(mut self, min: f32, max: f32) -> Self {
        self.slider = (min, max);
        self
    }
    pub fn valid(&self, value: f32) -> bool {
        (self.min..=self.max).contains(&value)
            && (!matches!(self.kind, Kind::Flag | Kind::Choice(_)) || value.fract() == 0.)
    }
}
const fn scalar(key: &'static str, label: &'static str, default: f32, min: f32, max: f32) -> Param {
    Param { key, label, kind: Kind::Scalar, default, min, max, slider: (min, max) }
}
const fn anim(key: &'static str, label: &'static str, default: f32, min: f32, max: f32) -> Param {
    Param { kind: Kind::Animated, ..scalar(key, label, default, min, max) }
}
const fn fixed(key: &'static str, label: &'static str, default: f32, min: f32, max: f32) -> Param {
    Param { kind: Kind::Fixed, ..scalar(key, label, default, min, max) }
}
const fn flag(key: &'static str, label: &'static str, default: bool) -> Param {
    Param { kind: Kind::Flag, ..scalar(key, label, default as u8 as f32, 0., 1.) }
}
const fn choice(key: &'static str, label: &'static str, default: usize, names: &'static [&'static str]) -> Param {
    Param { kind: Kind::Choice(names), ..scalar(key, label, default as f32, 0., (names.len() - 1) as f32) }
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub params: &'static [Param],
    pub color: Option<(&'static str, u32)>,
    pub color2: Option<(&'static str, u32)>,
    pub text: Option<&'static str>,
    pub file: bool,
}
const fn spec(id: &'static str, label: &'static str, group: &'static str, params: &'static [Param]) -> Spec {
    Spec { id, label, group, params, color: None, color2: None, text: None, file: false }
}
impl Spec {
    const fn color(mut self, key: &'static str, value: u32) -> Self {
        self.color = Some((key, value));
        self
    }
    const fn color2(mut self, key: &'static str, value: u32) -> Self {
        self.color2 = Some((key, value));
        self
    }
    const fn text(mut self, key: &'static str) -> Self {
        self.text = Some(key);
        self
    }
    const fn file(mut self, key: &'static str) -> Self {
        self.file = true;
        self.text(key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Dynamics,
    Modulation,
    Sound,
    Transform,
    Oscillate,
    Entrance,
    Optics,
    Dots,
    Noise,
    Pattern,
    Grading,
    Warp,
    Particles,
    Camera,
    Layers,
    PageTurn,
    Shader,
}
impl Category {
    fn audio(self) -> bool {
        matches!(self, Self::Dynamics | Self::Modulation | Self::Sound)
    }
}
#[derive(Debug)]
pub struct Entry {
    pub spec: Spec,
    pub fields: Vec<(&'static str, &'static str)>,
    pub name: String,
    pub category: Category,
}
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Entry {
    pub fn audio(&self) -> bool {
        self.category.audio()
    }
    pub fn create(&'static self) -> Effect {
        let s = self.spec;
        Effect {
            entry: self,
            map_stops: String::new(),
            mesh_size: (s.id == "MeshDeformationEffect").then_some([2, 2]),
            values: s.params.iter().map(|p| p.default).collect(),
            color: s.color.map(|x| x.1),
            color2: s.color2.map(|x| x.1),
            text: if s.id == "HlslPixelShaderCodeEffect" { shader::DEFAULT.into() } else { String::new() },
        }
    }
}
pub static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    let mut result = Vec::new();
    for (specs, category) in [
        (dynamics::SPECS, Category::Dynamics),
        (modulation::SPECS, Category::Modulation),
        (sound::SPECS, Category::Sound),
        (transform::SPECS, Category::Transform),
        (oscillate::SPECS, Category::Oscillate),
        (entrance::SPECS, Category::Entrance),
        (optics::SPECS, Category::Optics),
        (dots::SPECS, Category::Dots),
        (noise::SPECS, Category::Noise),
        (pattern::SPECS, Category::Pattern),
        (grading::SPECS, Category::Grading),
        (warp::SPECS, Category::Warp),
        (particles::SPECS, Category::Particles),
        (camera::SPECS, Category::Camera),
        (layers::SPECS, Category::Layers),
        (page_turn::SPECS, Category::PageTurn),
        (shader::SPECS, Category::Shader),
    ] {
        for &spec in specs {
            let mut fields = Vec::new();
            if spec.color.is_some() {
                fields.push(("色", "#AARRGGBB"));
            }
            fields.extend(spec.params.iter().map(|p| {
                (
                    p.label,
                    match p.kind {
                        Kind::Flag => "0/1",
                        Kind::Choice(_) => "番号",
                        _ => p.key,
                    },
                )
            }));
            if spec.color2.is_some() {
                fields.push(("終了色", "#AARRGGBB"));
            }
            if let Some(key) = spec.text {
                fields.push((if spec.file { "ファイル" } else { "データ" }, key));
            }
            let prefix = if category.audio() { "Audio." } else { "" };
            result.push(Entry { spec, fields, name: format!("{prefix}{}", spec.id), category });
        }
    }
    result
});
fn entry<'de, D: serde::Deserializer<'de>>(d: D) -> Result<&'static Entry, D::Error> {
    let name = String::deserialize(d)?;
    ENTRIES.iter().find(|e| e.name == name).ok_or_else(|| serde::de::Error::custom(format!("Unknown effect {name}")))
}
fn entry_name<S: serde::Serializer>(entry: &Entry, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&entry.name)
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Effect {
    #[serde(rename = "type", serialize_with = "entry_name")]
    pub entry: &'static Entry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh_size: Option<[usize; 2]>,
    pub values: Vec<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color2: Option<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub map_stops: String,
}
impl<'de> Deserialize<'de> for Effect {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Saved {
            #[serde(rename = "type", deserialize_with = "entry")]
            entry: &'static Entry,
            mesh_size: Option<[usize; 2]>,
            values: Vec<f32>,
            color: Option<u32>,
            color2: Option<u32>,
            #[serde(default)]
            text: String,
            #[serde(default)]
            map_stops: String,
        }
        let Saved { entry, mut values, color, color2, text, mesh_size, map_stops } = Saved::deserialize(d)?;
        let mesh_size = mesh_size.or_else(|| (entry.spec.id == "MeshDeformationEffect").then_some([2, 2]));
        if !entry.audio() && noise::legacy(entry.spec.id, values.len()) {
            let index = if entry.spec.id == "NoiseEffect" { 0 } else { 4 };
            values[index] = noise::IDS.iter().position(|&id| id as f32 == values[index])
                .ok_or_else(|| serde::de::Error::custom("Invalid legacy noise type"))? as f32;
            values.extend(entry.spec.params[values.len()..].iter().map(|p| p.default));
        }
        // These revisions only appended fields, so old keyframe indices are stable.
        if matches!(
            (entry.spec.id, values.len()),
            ("DisplacementMapEffect", 6)
                | ("InOutTransitionEffect", 9)
                | ("InOutRandomLineEffect", 6)
        ) {
            values.extend(entry.spec.params[values.len()..].iter().map(|p| p.default));
        }
        let result = Self { entry, values, color, color2, text, mesh_size, map_stops };
        if !result.valid() {
            return Err(serde::de::Error::custom(format!("Invalid {} parameters", entry.name)));
        }
        Ok(result)
    }
}
pub fn catalog(audio: bool) -> &'static [(&'static str, ClipEffect)] {
    static LISTS: LazyLock<[Vec<(&str, ClipEffect)>; 2]> = LazyLock::new(|| {
        let mut lists = [Vec::new(), Vec::new()];
        for e in ENTRIES.iter() {
            lists[e.audio() as usize].push((e.spec.label, ClipEffect::Standard(Box::new(e.create()))));
        }
        lists
    });
    &LISTS[audio as usize]
}
impl Effect {
    pub fn stops_mut(&mut self) -> &mut String {
        if self.entry.spec.id == "GradientMapEffect" { &mut self.map_stops } else { &mut self.text }
    }
    pub fn stops(&self) -> &str {
        if self.entry.spec.id == "GradientMapEffect" { &self.map_stops } else { &self.text }
    }
    pub fn param(&self, i: usize) -> Option<Param> {
        if i >= self.values.len() {
            return None;
        }
        let index = if self.mesh_size.is_some() && i > 0 { 1 + (i - 1) % 2 } else { i };
        self.entry.spec.params.get(index).copied()
    }
    pub fn valid(&self) -> bool {
        let s = self.entry.spec;
        let count = match self.mesh_size {
            Some([nx @ 2..=32, ny @ 2..=32]) if s.id == "MeshDeformationEffect" => 1 + 2 * nx * ny,
            None if s.id != "MeshDeformationEffect" => s.params.len(),
            _ => return false,
        };
        self.values.len() == count
            && self.values.iter().enumerate().all(|(i, &n)| self.param(i).is_some_and(|p| p.valid(n)))
            && self.color.is_some() == s.color.is_some()
            && self.color2.is_some() == s.color2.is_some()
            && (s.text.is_some() || self.text.is_empty())
            && !self.text.contains('\0')
            && (self.map_stops.is_empty() || s.id == "GradientMapEffect"
                && gradient_stops(&self.map_stops, 0, 0).is_ok())
    }
}
