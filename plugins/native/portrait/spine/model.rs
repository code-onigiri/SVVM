use super::*;
use tiny_skia::{Transform, Point, PixmapPaint, FilterQuality};
use serde_json::Map;

type Object = Map<String, Value>;
fn object(v: &Value) -> Result<&Object, String> { v.as_object().ok_or_else(|| "expected a Spine object".into()) }
fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("missing string: {key}"))
}
fn number(v: &Value, key: &str, default: f32) -> Result<f32, String> {
    match v.get(key) {
        None => Ok(default),
        Some(n) => n.as_f64().filter(|x| x.abs() <= 1e7).map(|n| n as f32).ok_or_else(|| format!("invalid {key}")),
    }
}

pub(super) fn skins(raw: &Value) -> Result<HashMap<&str, &Object>, String> {
    let mut result = HashMap::new();
    if let Some(list) = raw["skins"].as_array() {
        for skin in list {
            let name = text(skin, "name")?;
            if result.insert(name, object(&skin["attachments"])?).is_some() { return Err(format!("duplicate skin: {name}")); }
        }
    } else {
        for (name, data) in object(&raw["skins"])? { result.insert(name.as_str(), object(data)?); }
    }
    if result.is_empty() { return Err("no Spine skins".into()); }
    Ok(result)
}

#[derive(Clone, Copy)]
struct Pose { x: f32, y: f32, rotation: f32, sx: f32, sy: f32, shear_x: f32, shear_y: f32 }
impl Pose {
    fn parse(v: &Value) -> Result<Self, String> {
        Ok(Self { x: number(v,"x",0.)?, y: number(v,"y",0.)?, rotation: number(v,"rotation",0.)?,
            sx: number(v,"scaleX",1.)?, sy: number(v,"scaleY",1.)?, shear_x: number(v,"shearX",0.)?, shear_y: number(v,"shearY",0.)? })
    }
    fn matrix(self) -> Transform {
        let (s,c) = (self.rotation+self.shear_x).to_radians().sin_cos();
        let (u,v) = (self.rotation+self.shear_y).to_radians().sin_cos();
        Transform::from_row(c*self.sx, s*self.sx, -u*self.sy, v*self.sy, self.x, self.y)
    }
}

struct Key { time: f32, values: [f32; 2], curve: Curve }
enum Curve { Linear, Hold, Cubic(Vec<f32>) }
struct Channel { kind: String, keys: Vec<Key>, modern: bool }
impl Channel {
    fn parse(kind: &str, data: &Value, modern: bool) -> Result<Self, String> {
        let axes = match kind {
            "translate" | "scale" | "shear" => 2,
            "rotate" | "translatex" | "translatey" | "scalex" | "scaley" | "shearx" | "sheary" => 1,
            _ => return Err(format!("unsupported bone timeline: {kind}")),
        };
        let mut keys = Vec::<Key>::new();
        for k in data.as_array().ok_or("invalid bone keys")? {
            object(k)?;
            let time = number(k,"time",0.)?;
            if time < 0. || keys.last().is_some_and(|p| p.time >= time) { return Err(format!("unordered {kind} keys")); }
            let base = if kind.starts_with("scale") { 1. } else { 0. };
            let first = if axes == 2 { "x" } else if kind == "rotate" && k.get("angle").is_some() { "angle" } else { "value" };
            let values = [number(k,first,base)?, number(k,"y",base)?];
            let curve = match k.get("curve") {
                None => Curve::Linear,
                Some(v) if v == "stepped" => Curve::Hold,
                Some(v) if v == "linear" => Curve::Linear,
                Some(v) if v.is_array() => {
                    let controls: Vec<f32> = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                    if controls.len() != (if modern { axes*4 } else { 4 }) || controls.iter().any(|x| !x.is_finite()) { return Err(format!("invalid {kind} curve")); }
                    Curve::Cubic(controls)
                }
                Some(v) if !modern && v.is_number() => Curve::Cubic(vec![number(k,"curve",0.)?,number(k,"c2",0.)?,number(k,"c3",1.)?,number(k,"c4",1.)?]),
                _ => return Err(format!("unsupported {kind} curve")),
            };
            keys.push(Key { time, values, curve });
        }
        Ok(Self { kind: kind.into(), keys, modern })
    }
    fn apply(&self, time: f32, p: &mut Pose) {
        let i = self.keys.partition_point(|k| k.time <= time);
        if i == 0 { return; }
        let a = &self.keys[i-1];
        let value = |axis: usize| {
            let start = a.values[axis];
            let Some(b) = self.keys.get(i) else { return start };
            let end = b.values[axis];
            let fraction = (time-a.time)/(b.time-a.time);
            match &a.curve {
                Curve::Hold => start,
                Curve::Linear => start+(end-start)*fraction,
                Curve::Cubic(c) => {
                    let cubic = |t: f32, a: f32, b: f32, c: f32, d: f32| {
                        let s = 1.-t;
                        s*s*s*a + 3.*s*s*t*b + 3.*s*t*t*c + t*t*t*d
                    };
                    let j = if self.modern { axis*4 } else { 0 };
                    let (x0,x3,x) = if self.modern { (a.time,b.time,time) } else { (0.,1.,fraction) };
                    let (mut l,mut r) = (0.,1.);
                    for _ in 0..18 {
                        let mid = (l+r)*0.5;
                        if cubic(mid,x0,c[j],c[j+2],x3) < x { l = mid; } else { r = mid; }
                    }
                    if self.modern { cubic(l,start,c[j+1],c[j+3],end) }
                    else { start+(end-start)*cubic(l,0.,c[1],c[3],1.) }
                }
            }
        };
        let x = value(0);
        match self.kind.as_str() {
            "rotate" => p.rotation += x,
            "translate" => { p.x += x; p.y += value(1); }
            "translatex" => p.x += x, "translatey" => p.y += x,
            "scale" => { p.sx *= x; p.sy *= value(1); }
            "scalex" => p.sx *= x, "scaley" => p.sy *= x,
            "shear" => { p.shear_x += x; p.shear_y += value(1); }
            "shearx" => p.shear_x += x, "sheary" => p.shear_y += x,
            _ => unreachable!(),
        }
    }
}
struct Bone { parent: Option<usize>, pose: Pose, channels: Vec<Channel> }
struct Attachment<'a> { matrix: Transform, texture: &'a Pixmap, opacity: f32 }
struct Slot<'a> { bone: usize, keys: Vec<(f32, Option<Attachment<'a>>)> }
pub(super) struct Model<'a> { bones: Vec<Bone>, slots: Vec<Slot<'a>>, pub frames: u32 }

fn alpha(v: &Value) -> Result<f32, String> {
    let Some(color) = v.get("color") else { return Ok(1.) };
    let s = color.as_str().ok_or("invalid color")?;
    if !s.is_ascii() || s.len() != 8 || !s[..6].eq_ignore_ascii_case("ffffff") { return Err(format!("unsupported Spine tint: {s}")); }
    Ok(u8::from_str_radix(&s[6..],16).map_err(|_| "invalid alpha")? as f32 / 255.)
}
impl<'a> Model<'a> {
    pub fn load(raw: &Value, atlas: &'a HashMap<String, atlas::Region>, animation: &str, skin: &str) -> Result<Self, String> {
        for k in ["ik","transform","path","physics"] {
            if raw.get(k).is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty)) { return Err(format!("unsupported constraint: {k}")); }
        }
        let modern = raw["skeleton"]["spine"].as_str().is_some_and(|s| s.starts_with("4."));
        let anim = raw["animations"].get(animation).ok_or_else(|| format!("missing animation: {animation}"))?;
        for (k, v) in object(anim)? {
            if !matches!(k.as_str(), "bones" | "slots") { return Err(format!("unsupported animation feature: {k}")); }
            object(v)?;
        }
        let mut duration = 0f32;
        let mut indices = HashMap::new();
        let mut bones = Vec::new();
        for b in raw["bones"].as_array().ok_or("missing bones")? {
            let name = text(b,"name")?;
            for field in ["inherit", "transform"] {
                if b.get(field).is_some_and(|v| v != "normal") { return Err(format!("unsupported {field} on {name}")); }
            }
            if b["skin"] == true { return Err(format!("unsupported skin-dependent bone: {name}")); }
            let parent = if b.get("parent").is_some() {
                Some(*indices.get(text(b,"parent")?).ok_or_else(|| format!("parent missing or out of order: {name}"))?)
            } else { None };
            if indices.insert(name,bones.len()).is_some() { return Err(format!("duplicate bone: {name}")); }
            let mut channels = Vec::new();
            if let Some(tracks) = anim["bones"].get(name) {
                for (kind, data) in object(tracks)? {
                    let channel = Channel::parse(kind, data, modern)?;
                    if let Some(k) = channel.keys.last() { duration = duration.max(k.time); }
                    channels.push(channel);
                }
            }
            bones.push(Bone { parent, pose: Pose::parse(b)?, channels });
        }
        let skins = skins(raw)?;
        let selected = skins.get(skin).ok_or_else(|| format!("unknown skin: {skin}"))?;
        let mut slots = Vec::new();
        let mut names = std::collections::HashSet::new();
        for s in raw["slots"].as_array().ok_or("missing slots")? {
            let name = text(s,"name")?;
            if !names.insert(name) { return Err(format!("duplicate slot: {name}")); }
            let bone = *indices.get(text(s,"bone")?).ok_or_else(|| format!("missing bone for {name}"))?;
            if s.get("blend").is_some_and(|v| v != "normal") || s.get("dark").is_some() { return Err(format!("unsupported slot blending: {name}")); }
            let resolve = |v: &Value| -> Result<Option<Attachment<'a>>, String> {
                if v.is_null() { return Ok(None); }
                let key = v.as_str().ok_or("invalid attachment name")?;
                let a = selected.get(name).and_then(|m| m.get(key)).or_else(|| skins.get("default")?.get(name)?.get(key))
                    .ok_or_else(|| format!("missing attachment {name}/{key} in {skin}"))?;
                object(a)?;
                if a.get("type").is_some_and(|t| t != "region") || a.get("sequence").is_some() {
                    return Err(format!("unsupported attachment {name}/{key}: {} (region only, no sequence)", a["type"]));
                }
                let path = a.get("path").or_else(|| a.get("name")).map_or(Ok(key), |p| p.as_str().ok_or("invalid region path"))?;
                let region = atlas.get(path).ok_or_else(|| format!("missing region: {path}"))?;
                let [ow,oh] = region.original.map(|n| n as f32);
                let [left,bottom] = region.offset.map(|n| n as f32);
                let w = number(a,"width",ow)?;
                let h = number(a,"height",oh)?;
                if w <= 0. || h <= 0. { return Err(format!("invalid region size: {path}")); }
                let texture = &region.texture;
                let local = Transform::from_row(w/ow,0.,0.,-h/oh,(left/ow-0.5)*w,((bottom+texture.height() as f32)/oh-0.5)*h);
                Ok(Some(Attachment { matrix: Pose::parse(a)?.matrix().pre_concat(local), texture, opacity: alpha(a)?*alpha(s)? }))
            };
            let mut keys = vec![(0., resolve(&s["attachment"])?)];
            if let Some(tracks) = anim["slots"].get(name) {
                for (kind, data) in object(tracks)? {
                    if kind != "attachment" { return Err(format!("unsupported slot timeline {name}/{kind}")); }
                    for k in data.as_array().ok_or("invalid attachment keys")? {
                        object(k)?;
                        let t = number(k,"time",0.)?;
                        if t < keys.last().unwrap().0 { return Err("unordered attachment keys".into()); }
                        duration = duration.max(t);
                        keys.push((t, resolve(&k["name"])?));
                    }
                }
            }
            slots.push(Slot { bone, keys });
        }
        for (kind, tracks) in object(anim)? {
            for name in object(tracks)?.keys() {
                if !(if kind == "bones" { indices.contains_key(name.as_str()) } else { names.contains(name.as_str()) }) { return Err(format!("unknown {kind} target: {name}")); }
            }
        }
        if duration > 600. { return Err("animation longer than 600 seconds".into()); }
        let frames = if duration == 0. { FPS } else { (duration*FPS as f32).ceil() as u32 };
        Ok(Self { bones, slots, frames })
    }

    fn visit(&self, frame: u32, world: &mut Vec<Transform>, mut emit: impl FnMut(&Attachment, Transform)) {
        world.clear();
        let t = frame as f32/FPS as f32;
        for b in &self.bones {
            let mut pose = b.pose;
            for c in &b.channels { c.apply(t,&mut pose); }
            let local = pose.matrix();
            world.push(b.parent.map_or(local, |i| world[i].pre_concat(local)));
        }
        for s in &self.slots {
            let i = s.keys.partition_point(|(time,_)| *time <= t);
            if let Some(a) = &s.keys[i-1].1 { emit(a,world[s.bone].pre_concat(a.matrix)); }
        }
    }
    pub fn canvas(&self) -> Result<Canvas, String> {
        let mut world = Vec::new();
        let (mut left, mut bottom, mut right, mut top) = (f32::INFINITY,f32::INFINITY,f32::NEG_INFINITY,f32::NEG_INFINITY);
        let mut valid = true;
        for f in 0..self.frames {
            self.visit(f,&mut world,|a,m| {
                for x in [0.,a.texture.width() as f32] {
                    for y in [0.,a.texture.height() as f32] {
                        let mut p = Point::from_xy(x,y);
                        m.map_point(&mut p);
                        valid &= p.x.is_finite() && p.y.is_finite();
                        left = left.min(p.x); right = right.max(p.x); bottom = bottom.min(p.y); top = top.max(p.y);
                    }
                }
            });
        }
        let w = right.ceil()-left.floor()+4.;
        let h = top.ceil()-bottom.floor()+4.;
        if !valid || !(4. ..=8192.).contains(&w) || !(4. ..=8192.).contains(&h) || w*h > 16_777_216. { return Err("empty or oversized animation bounds".into()); }
        Ok(Canvas { image: Pixmap::new(w as u32,h as u32).ok_or("invalid canvas")?, world,
            screen: Transform::from_row(1.,0.,0.,-1.,2.-left.floor(),2.+top.ceil()) })
    }
}
pub(super) struct Canvas { pub image: Pixmap, world: Vec<Transform>, screen: Transform }
impl Canvas {
    pub fn draw(&mut self, model: &Model, frame: u32) {
        self.image.data_mut().fill(0);
        model.visit(frame,&mut self.world,|a,m| {
            let paint = PixmapPaint { opacity: a.opacity, quality: FilterQuality::Bilinear, ..Default::default() };
            self.image.draw_pixmap(0,0,a.texture.as_ref(),&paint,self.screen.pre_concat(m),None);
        });
    }
}
