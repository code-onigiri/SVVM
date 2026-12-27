use crate::document::{Clip, ClipEffect, ClipKind, Project};
use svvm_core::animation::sample_keys;
use svvm_core::standard::{Category, Effect, gradient_stops};
#[cfg(test)]
pub(crate) use svvm_core::standard::{ENTRIES, Kind};
#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixtures;
use std::{cell::RefCell, fmt::Write, sync::LazyLock};

mod camera;
mod dots;
mod dynamics;
mod entrance;
mod grading;
pub use grading::cube_path;
mod layers;
mod modulation;
pub mod noise;
mod optics;
mod oscillate;
mod page_turn;
mod particles;
mod pattern;
mod shader;
mod sound;
#[cfg(test)]
mod tests;
mod transform;
mod warp;
pub(crate) use transform::Draw;

pub fn hsv_color(hue: f32, saturation: f32, value: f32) -> u32 {
    let h = hue.rem_euclid(1.) * 6.;
    let c = value * saturation;
    let x = c * (1. - (h.rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match h as u8 {
        0 => (c, x, 0.), 1 => (x, c, 0.), 2 => (0., c, x),
        3 => (0., x, c), 4 => (x, 0., c), _ => (c, 0., x),
    };
    let m = value - c;
    ((((r + m) * 255.).round() as u32) << 16)
        | ((((g + m) * 255.).round() as u32) << 8)
        | ((b + m) * 255.).round() as u32
}

#[derive(Debug, Clone, Copy)]
enum Processor {
    Video(fn(&mut String, &Video) -> bool),
    Audio(fn(&mut String, &Audio)),
}
fn processor(category: Category) -> Processor {
    match category {
        Category::Dynamics => Processor::Audio(dynamics::render),
        Category::Modulation => Processor::Audio(modulation::render),
        Category::Sound => Processor::Audio(sound::render),
        Category::Transform => Processor::Video(transform::render),
        Category::Oscillate => Processor::Video(oscillate::render),
        Category::Entrance => Processor::Video(entrance::render),
        Category::Optics => Processor::Video(optics::render),
        Category::Dots => Processor::Video(dots::render),
        Category::Noise => Processor::Video(noise::render),
        Category::Pattern => Processor::Video(pattern::render),
        Category::Grading => Processor::Video(grading::render),
        Category::Warp => Processor::Video(warp::render),
        Category::Particles => Processor::Video(particles::render),
        Category::Camera => Processor::Video(camera::render),
        Category::Layers => Processor::Video(layers::render),
        Category::PageTurn => Processor::Video(page_turn::render),
        Category::Shader => Processor::Video(shader::render),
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
    let Processor::Video(render) = processor(effect.entry.category) else { return Ok(false) };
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
            |keys: &[svvm_core::animation::Keyframe], n: f32| s * n.abs().max(crate::export::channel_extent(keys, 100000.));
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
    let Processor::Audio(render) = processor(effect.entry.category) else { return Ok(()) };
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
