use crate::document::{Clip, ClipEffect, ClipKind, Project, sample_keys};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, fmt::Write, sync::LazyLock};

mod camera;
mod codec;
mod dots;
mod dynamics;
mod entrance;
mod layers;
mod modulation;
pub(crate) mod noise;
mod optics;
mod oscillate;
mod page_turn;
mod particles;
mod pattern;
pub(crate) use pattern::{gradient_stops, stop_text};
mod shader;
mod sound;
#[cfg(test)]
mod tests;
mod transform;
mod warp;
pub(crate) use codec::{decode, encode, upgrade_mesh};
pub(crate) use transform::Draw;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Animated,
    Fixed,
    Scalar,
    Flag,
    Choice(&'static [&'static str]),
}
#[derive(Debug, Clone, Copy)]
pub(crate) struct Param {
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
pub(crate) struct Spec {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub params: &'static [Param],
    color: Option<(&'static str, u32)>,
    color2: Option<(&'static str, u32)>,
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

#[derive(Debug, Clone, Copy)]
enum Processor {
    Video(fn(&mut String, &Video) -> bool),
    Audio(fn(&mut String, &Audio)),
}
#[derive(Debug)]
pub(crate) struct Entry {
    pub spec: Spec,
    pub fields: Vec<(&'static str, &'static str)>,
    pub name: String,
    processor: Processor,
}
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Entry {
    pub fn audio(&self) -> bool {
        matches!(self.processor, Processor::Audio(_))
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
pub(crate) static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    use Processor::*;
    let mut result = Vec::new();
    for (specs, processor) in [
        (dynamics::SPECS, Audio(dynamics::render)),
        (modulation::SPECS, Audio(modulation::render)),
        (sound::SPECS, Audio(sound::render)),
        (transform::SPECS, Video(transform::render)),
        (oscillate::SPECS, Video(oscillate::render)),
        (entrance::SPECS, Video(entrance::render)),
        (optics::SPECS, Video(optics::render)),
        (dots::SPECS, Video(dots::render)),
        (noise::SPECS, Video(noise::render)),
        (pattern::SPECS, Video(pattern::render)),
        (warp::SPECS, Video(warp::render)),
        (particles::SPECS, Video(particles::render)),
        (camera::SPECS, Video(camera::render)),
        (layers::SPECS, Video(layers::render)),
        (page_turn::SPECS, Video(page_turn::render)),
        (shader::SPECS, Video(shader::render)),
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
            let prefix = if matches!(processor, Audio(_)) { "Audio." } else { "" };
            result.push(Entry { spec, fields, name: format!("{prefix}{}", spec.id), processor });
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
pub(crate) struct Effect {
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
pub(crate) fn catalog(audio: bool) -> &'static [(&'static str, ClipEffect)] {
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
    pub(crate) fn param(&self, i: usize) -> Option<Param> {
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

struct Video<'a> {
    assets: &'a std::path::Path,
    effect: &'a Effect,
    source: &'a ClipEffect,
    project: &'a Project,
    clip: &'a Clip,
    preview: Option<u64>,
    scale: f32,
    fps: f64,
    duration: f64,
    width: u32,
    height: u32,
    seed: u64,
    is_text: bool,
    error: RefCell<Option<String>>,
}
impl Video<'_> {
    fn id(&self) -> &'static str {
        self.effect.entry.spec.id
    }
    fn color(&self) -> u32 {
        self.effect.color.unwrap()
    }
    fn color2(&self) -> u32 {
        self.effect.color2.unwrap()
    }
    fn text(&self) -> &str {
        &self.effect.text
    }
    fn animated(&self, i: usize) -> bool {
        self.preview.is_none() && !self.source.channel(i).is_empty()
    }
    fn n(&self, i: usize) -> f32 {
        let keys = self.source.channel(i);
        if !keys.is_empty()
            && let Some(frame) = self.preview
        {
            let p = self.effect.param(i).unwrap();
            sample_keys(keys, frame).clamp(p.min, p.max)
        } else {
            self.effect.values[i]
        }
    }
    fn on(&self, i: usize) -> bool {
        self.n(i) != 0.
    }
    fn p(&self, i: usize) -> String {
        if !self.animated(i) {
            return self.n(i).to_string();
        }
        let p = self.effect.param(i).unwrap();
        let value = crate::export::keyframes_expression(self.source.channel(i), "T", self.project);
        format!("clip({value},{},{})", p.min, p.max)
    }
    fn px(&self, i: usize) -> String {
        if !self.animated(i) {
            return (self.n(i) * self.scale).to_string();
        }
        format!("({}*{})", self.p(i), self.scale)
    }
    fn extent(&self, i: usize) -> f32 {
        let keys = self.source.channel(i);
        if keys.is_empty() {
            return self.n(i).abs() * self.scale;
        }
        let p = self.effect.param(i).unwrap();
        crate::export::channel_extent(keys, p.min.abs().max(p.max.abs())) * self.scale
    }
    fn frame(&self) -> String {
        let start = self.clip.start_frame;
        self.preview.map_or_else(
            || format!("(round(T*{}/{})-{start})", self.project.frame_rate_num, self.project.frame_rate_den),
            |f| f.saturating_sub(start).to_string(),
        )
    }
    fn seconds(&self) -> String {
        self.preview.map_or_else(
            || format!("({}/{})", self.frame(), self.fps),
            |f| (f.saturating_sub(self.clip.start_frame) as f64 / self.fps).to_string(),
        )
    }
    fn time(&self, expr: &str, name: &str) -> String {
        static T: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\bT\b").unwrap());
        T.replace_all(expr, name).into_owned()
    }
    fn fail(&self, message: impl Into<String>) {
        self.error.replace(Some(message.into()));
    }
    fn media(&self) -> Result<(String, u64, u64), String> {
        let path = std::path::Path::new(self.text()).canonicalize().map_err(|e| format!("{}: {e}", self.text()))?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" | "mov" | "mp4" | "mkv" | "webm" | "avi" | "gif" | "m4v") {
            return Err(format!("Unsupported effect media: {ext}"));
        }
        let (_, duration, size) = crate::probe_import_media(&path)?;
        let (width, height) = size.ok_or("Effect media has no video stream")?;
        let name = crate::export::escape_filter_path(&path);
        let mut source = format!("movie=filename='{name}':dec_threads=1,settb=AVTB");
        let offset = if self.preview.is_some() { 0. } else { self.clip.start_frame as f64 / self.fps };
        if let Some(duration) = duration {
            let local = self.preview.map_or(0., |f| f.saturating_sub(self.clip.start_frame) as f64 / self.fps);
            let rate = if self.id() == "InOutTransitionEffect" { 1. } else { f64::from(self.n(4)) / 100. };
            let start = if matches!(self.id(), "TextureEffect" | "DisplacementMapEffect") { f64::from(self.n(5)) } else { 0. };
            // Wrap before applying the native 100-tick frame boundary bias.
            let cursor = ((start + rate * local) * 1e7).round().rem_euclid((duration * 1e7).round()) / 1e7;
            let cursor = if cursor + 0.00001 < duration { cursor + 0.00001 } else { cursor };
            write!(source, ",setpts=PTS-STARTPTS-round({cursor:.9}/TB),tpad=stop_mode=clone:stop=-1,fps={}:start_time=0:round=up,trim=end_frame=1", self.fps).unwrap();
        }
        write!(source, ",setpts=PTS-STARTPTS+{offset}/TB").unwrap();
        if self.preview.is_none() {
            write!(source, ",tpad=stop_mode=clone:stop_duration={}", self.duration).unwrap();
        }
        Ok((source, width, height))
    }
}

pub(crate) fn moving_media(data: &Effect) -> bool {
    matches!(data.entry.spec.id, "TextureEffect" | "BackgroundImageEffect" | "DisplacementMapEffect" | "InOutTransitionEffect")
        && std::path::Path::new(&data.text).extension().and_then(|ext| ext.to_str()).is_some_and(|ext|
            ["mov", "mp4", "mkv", "webm", "avi", "gif", "m4v", "webp"].iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}
pub(crate) fn video(
    out: &mut String,
    draw: &mut Draw,
    source: &ClipEffect,
    effect: &Effect,
    project: &Project,
    clip: &Clip,
    preview: Option<u64>,
    scale: f32,
    index: usize,
    assets: &std::path::Path,
) -> Result<bool, String> {
    let Processor::Video(render) = effect.entry.processor else { return Ok(false) };
    let fps = project.frame_rate_num as f64 / project.frame_rate_den as f64;
    let context = Video {
        assets,
        effect,
        source,
        project,
        clip,
        preview,
        scale,
        fps,
        duration: clip.duration_frames as f64 / fps,
        width: project.width,
        height: project.height,
        seed: clip.id.wrapping_mul(65537).wrapping_add(index as u64),
        is_text: matches!(clip.kind, ClipKind::Text),
        error: RefCell::new(None),
    };
    let resized = match context.id() {
        "DrawLazyEffectEffect" => {
            let mut resized = false;
            if context.on(3) {
                resized |= draw.rotate(out);
            }
            resized |= bake_draw(out, &context);
            if context.on(0) {
                resized |= draw.bake_position(out, &context);
            }
            resized
        }
        "CenterPointEffect" => draw.center(out, &context)?,
        "DrawPositionEffect" => {
            draw.translate([context.p(0), context.p(1)], [context.extent(0), context.extent(1)]);
            render(out, &context)
        }
        "InOutMoveFromOutsideFrameEffect" => {
            draw.enter(&context);
            false
        }
        "RotateEffect" | "RandomRotateEffect" | "RepeatRotateEffect" | "InOutRotateEffect" => {
            draw.rotation(out, &context)
        }
        _ => render(out, &context),
    };
    match context.error.into_inner() {
        None => Ok(resized),
        Some(e) => Err(format!("{}: {e}", effect.entry.spec.label)),
    }
}
// DrawLazy bakes selected channels into the plane at this point in the effect stack.
fn lazy(effect: &ClipEffect) -> Option<&[f32]> {
    match effect.base() {
        ClipEffect::Standard(e) if e.entry.spec.id == "DrawLazyEffectEffect" => Some(&e.values),
        _ => None,
    }
}

pub(crate) fn remaining_draw(clip: &Clip) -> std::borrow::Cow<'_, Clip> {
    let mut remaining = std::borrow::Cow::Borrowed(clip);
    for flags in clip.effects.iter().filter_map(ClipEffect::active).filter_map(lazy) {
        if flags[..5].iter().all(|&f| f == 0.) {
            continue;
        }
        let c = remaining.to_mut();
        if flags[0] != 0. {
            c.position_x = 0.;
            c.position_y = 0.;
            c.depth.z = 0.;
            c.position_x_keyframes.clear();
            c.position_y_keyframes.clear();
        }
        if flags[1] != 0. {
            c.opacity = 100.;
            c.opacity_keyframes.clear();
        }
        if flags[2] != 0. {
            c.scale = 100.;
            c.scale_keyframes.clear();
        }
        if flags[3] != 0. {
            c.rotation = 0.;
            c.rotation_keyframes.clear();
        }
        if flags[4] != 0. {
            c.flip_horizontal = false;
        }
    }
    remaining
}

fn bake_draw(out: &mut String, v: &Video) -> bool {
    use crate::document::TransformProperty::*;
    let clip = v.clip;
    let enabled = |i: usize| {
        v.on(i)
            && !clip
                .effects
                .iter()
                .filter_map(ClipEffect::active)
                .take_while(|s| !std::ptr::eq(*s, v.source))
                .filter_map(lazy)
                .any(|flags| flags[i] != 0.)
    };
    let value = |property| match v.preview {
        Some(f) => clip.value_at(property, f).to_string(),
        None => crate::export::value_expression(clip, property, v.project, "T"),
    };
    let mut resized = false;
    let projection = if enabled(0) { clip.depth.projection().unwrap_or(0.) } else { 1. };
    if enabled(2) || projection != 1. {
        let scale = if enabled(2) { format!("({})/100*{projection}", value(Scale)) } else { projection.to_string() };
        resized |= oscillate::append_scale(out, &scale, &scale, v);
    }
    if enabled(4) && clip.flip_horizontal {
        out.push_str("hflip,");
    }
    if enabled(3) {
        resized |= oscillate::append_rotate(out, &value(Rotation), v);
    }
    if enabled(0) {
        let s = projection * v.scale;
        let extent =
            |keys: &[crate::document::Keyframe], n: f32| s * n.abs().max(crate::export::channel_extent(keys, 100000.));
        resized |= oscillate::append_move(
            out,
            &format!("({})*{s}", value(PositionX)),
            &format!("({})*{s}", value(PositionY)),
            extent(&clip.position_x_keyframes, clip.position_x),
            extent(&clip.position_y_keyframes, clip.position_y),
            v,
        );
    }
    if enabled(1) {
        write!(
            out,
            "format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*clip(({})/100,0,1)':i=nearest,",
            value(Opacity)
        )
        .unwrap();
    }
    resized
}
struct Audio<'a> {
    source: &'a ClipEffect,
    effect: &'a Effect,
    seed: u64,
    duration: f64,
    elapsed: f64,
    stereo: bool,
    rate: u32,
    scene: &'a Project,
    start: u64,
    error: RefCell<Option<String>>,
}
impl Audio<'_> {
    fn id(&self) -> &'static str {
        self.effect.entry.spec.id
    }
    fn n(&self, i: usize) -> f32 {
        self.effect.values[i]
    }
    fn on(&self, i: usize) -> bool {
        self.n(i) != 0.
    }
    fn animated(&self, i: usize) -> bool {
        !self.source.channel(i).is_empty()
    }
    fn p(&self, i: usize) -> String {
        if !self.animated(i) {
            return self.n(i).to_string();
        }
        let p = self.effect.param(i).unwrap();
        let frame = format!(
            "({}+(n+({:.0}))*{}/{}/{})",
            self.start,
            self.elapsed * self.rate as f64,
            self.scene.frame_rate_num,
            self.scene.frame_rate_den,
            self.rate
        );
        let value = crate::export::keyframes_expression_at_frame(self.source.channel(i), &frame);
        format!("clip({value},{},{})", p.min, p.max)
    }
    fn fail(&self, message: impl Into<String>) {
        self.error.replace(Some(message.into()));
    }
}
pub(crate) fn audio(
    out: &mut String,
    source: &ClipEffect,
    effect: &Effect,
    scene: &Project,
    start: u64,
    duration: f64,
    elapsed: f64,
    stereo: bool,
    index: usize,
) -> Result<(), String> {
    let Processor::Audio(render) = effect.entry.processor else { return Ok(()) };
    let context = Audio {
        source,
        effect,
        seed: start.wrapping_mul(65537).wrapping_add(index as u64),
        duration,
        elapsed,
        stereo,
        rate: crate::audio::MIX_RATE,
        scene,
        start,
        error: RefCell::new(None),
    };
    render(out, &context);
    match context.error.into_inner() {
        None => Ok(()),
        Some(e) => Err(format!("{}: {e}", effect.entry.spec.label)),
    }
}
