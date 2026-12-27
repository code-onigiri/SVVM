//! Upstream `MaterialNodeGraph` native shading.
//!
//! Graphs are read from a whole shape (`EmbeddedMeshData` JSON `m[i].ng`) or a
//! whole effect/direct object (`NodeGraph` / `MaterialNodeGraph` /
//! `MaterialNodeGraphJson` / `ShaderGraph` / `MaterialGraph`). Image nodes are
//! resolved only through the adapter-supplied `maps` table (raw `FilePath` ->
//! resolved file); a referenced texture with no map entry is an error.

use super::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

const MAX_NODES: usize = 512;
const MAX_LINKS: usize = 2048;
const MAX_PARAMS: usize = 128;
const MAX_RAMPS: usize = 64;
const MAX_PATH: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Float,
    Color,
    Vector,
    Shader,
}

#[derive(Default)]
struct Node {
    id: i32,
    kind: u8,
    floats: HashMap<String, f32>,
    colors: HashMap<String, [f32; 4]>,
    strings: HashMap<String, String>,
    bools: HashMap<String, bool>,
    ramp: Vec<(f32, [f32; 4])>,
}
impl Node {
    fn f(&self, key: &str, default: f32) -> f32 {
        *self.floats.get(key).unwrap_or(&default)
    }
    fn c(&self, key: &str, default: [f32; 4]) -> [f32; 4] {
        *self.colors.get(key).unwrap_or(&default)
    }
    fn s(&self, key: &str, default: &str) -> String {
        self.strings
            .get(key)
            .cloned()
            .unwrap_or_else(|| default.to_owned())
    }
    fn b(&self, key: &str, default: bool) -> bool {
        *self.bools.get(key).unwrap_or(&default)
    }
}

struct Link {
    from: i32,
    from_sock: String,
    to_sock: String,
}

struct Graph {
    res: u32,
    nodes: Vec<Node>,
    by_id: HashMap<i32, usize>,
    inputs: HashMap<i32, Vec<Link>>,
    out: i32,
}
impl Graph {
    fn link(&self, to: i32, sock: &str) -> Option<&Link> {
        self.inputs
            .get(&to)
            .and_then(|links| links.iter().find(|l| l.to_sock == sock))
    }
    fn node(&self, id: i32) -> Option<&Node> {
        self.by_id.get(&id).map(|&i| &self.nodes[i])
    }
}

fn field<'a>(value: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let object = value.as_object()?;
    for name in names {
        if let Some(v) = object.get(*name) {
            return Some(v);
        }
    }
    for name in names {
        let wanted = name.to_ascii_lowercase();
        for (k, v) in object {
            if k.to_ascii_lowercase() == wanted {
                return Some(v);
            }
        }
    }
    None
}

fn num(v: &Value) -> Option<f32> {
    let n = v.as_f64()?;
    (n.is_finite() && (n as f32).is_finite()).then_some(n as f32)
}

fn int_val(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                let f = n.as_f64()?;
                (f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64)
                    .then_some(f as i64)
            }
        }
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn bool_val(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map(|x| x != 0.0),
        _ => None,
    }
}

fn color_val(v: &Value) -> Option<[f32; 4]> {
    let arr = v.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    let mut out = [1.0; 4];
    for (i, item) in arr.iter().take(4).enumerate() {
        out[i] = num(item)?;
    }
    Some(out)
}

fn norm_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn type_id(v: &Value) -> Option<u8> {
    if let Some(i) = int_val(v) {
        return u8::try_from(i).ok();
    }
    let s = v.as_str()?;
    const NAMES: &[(&str, u8)] = &[
        ("materialoutput", 0),
        ("principledbsdf", 1),
        ("emission", 2),
        ("mixshader", 3),
        ("diffusebsdf", 4),
        ("shadertorgb", 5),
        ("texcoord", 10),
        ("value", 11),
        ("rgbcolor", 12),
        ("timeinfo", 13),
        ("layerweight", 14),
        ("fresnel", 15),
        ("ambientocclusion", 16),
        ("wireframe", 17),
        ("imagetexture", 20),
        ("noisetexture", 21),
        ("voronoitexture", 22),
        ("checkertexture", 23),
        ("wavetexture", 24),
        ("gradienttexture", 25),
        ("bricktexture", 26),
        ("layertexture", 27),
        ("mixcolor", 30),
        ("colorramp", 31),
        ("huesaturation", 32),
        ("invertcolor", 33),
        ("brightcontrast", 34),
        ("mapping", 40),
        ("bump", 41),
        ("normalmap", 42),
        ("math", 50),
        ("maprange", 51),
        ("separatecolor", 52),
        ("combinecolor", 53),
        ("rgbtobw", 54),
        ("vectormath", 55),
        ("separatexyz", 56),
        ("combinexyz", 57),
        ("mixvalue", 58),
    ];
    let key = norm_name(s);
    NAMES
        .iter()
        .find(|(n, _)| *n == key.as_str())
        .map(|(_, id)| *id)
}

fn type_name(t: u8) -> &'static str {
    match t {
        0 => "MaterialOutput",
        1 => "PrincipledBsdf",
        2 => "Emission",
        3 => "MixShader",
        4 => "DiffuseBsdf",
        5 => "ShaderToRgb",
        10 => "TexCoord",
        11 => "Value",
        12 => "RgbColor",
        13 => "TimeInfo",
        14 => "LayerWeight",
        15 => "Fresnel",
        16 => "AmbientOcclusion",
        17 => "Wireframe",
        20 => "ImageTexture",
        21 => "NoiseTexture",
        22 => "VoronoiTexture",
        23 => "CheckerTexture",
        24 => "WaveTexture",
        25 => "GradientTexture",
        26 => "BrickTexture",
        27 => "LayerTexture",
        30 => "MixColor",
        31 => "ColorRamp",
        32 => "HueSaturation",
        33 => "InvertColor",
        34 => "BrightContrast",
        40 => "Mapping",
        41 => "Bump",
        42 => "NormalMap",
        50 => "Math",
        51 => "MapRange",
        52 => "SeparateColor",
        53 => "CombineColor",
        54 => "RgbToBw",
        55 => "VectorMath",
        56 => "SeparateXyz",
        57 => "CombineXyz",
        58 => "MixValue",
        _ => "Unknown",
    }
}

fn parse_graph(value: &Value) -> Result<Option<Graph>, String> {
    if value.is_null() {
        return Ok(None);
    }
    if let Some(s) = value.as_str() {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        let parsed: Value =
            serde_json::from_str(s).map_err(|e| format!("material graph JSON: {e}"))?;
        return parse_graph(&parsed);
    }
    if let Some(arr) = value.as_array() {
        return if arr.is_empty() {
            Ok(None)
        } else {
            Err("material graph must be an object".into())
        };
    }
    if value.as_object().is_none() {
        return Err("material graph must be an object".into());
    }
    let Some(nodes_raw) = field(value, &["Nodes", "nodes"]) else {
        return Ok(None);
    };
    if nodes_raw.is_null() {
        return Ok(None);
    }
    let nodes_arr = nodes_raw
        .as_array()
        .ok_or("material graph: Nodes must be an array")?;
    if nodes_arr.is_empty() {
        return Ok(None);
    }
    if nodes_arr.len() > MAX_NODES {
        return Err(format!("material graph: Nodes exceeds {MAX_NODES} nodes"));
    }
    let res = field(value, &["BakeResolution", "bakeResolution"])
        .and_then(int_val)
        .unwrap_or(512)
        .clamp(64, 1024) as u32;
    let mut nodes = Vec::with_capacity(nodes_arr.len());
    let mut by_id = HashMap::with_capacity(nodes_arr.len());
    for raw in nodes_arr {
        if !raw.is_object() {
            return Err("material graph: node must be an object".into());
        }
        let id = field(raw, &["Id", "id"])
            .and_then(int_val)
            .ok_or("material graph: node missing Id")?;
        let id = i32::try_from(id).map_err(|_| "material graph: node Id out of range")?;
        if by_id.contains_key(&id) {
            return Err(format!("material graph: duplicate node Id {id}"));
        }
        let kind_raw = field(raw, &["Type", "type"])
            .ok_or_else(|| format!("material graph: node {id} missing Type"))?;
        let kind = type_id(kind_raw).ok_or_else(|| {
            format!("material graph: unsupported node type {kind_raw} at node {id}")
        })?;
        if !matches!(kind, 0..=5 | 10..=17 | 20..=27 | 30..=34 | 40..=42 | 50..=58) {
            return Err(format!(
                "material graph: unsupported node type {} ({kind}) at node {id}",
                type_name(kind)
            ));
        }
        let mut node = Node {
            id,
            kind,
            ..Default::default()
        };
        for (names, slot) in [
            (&["FloatParams", "floatParams", "float_params"][..], 0u8),
            (&["ColorParams", "colorParams", "color_params"][..], 1),
            (&["StringParams", "stringParams", "string_params"][..], 2),
            (&["BoolParams", "boolParams", "bool_params"][..], 3),
        ] {
            let Some(raw_params) = field(raw, names) else {
                continue;
            };
            if raw_params.is_null() {
                continue;
            }
            let map = raw_params.as_object().ok_or_else(|| {
                format!("material graph: node {id} {} must be an object", names[0])
            })?;
            if map.len() > MAX_PARAMS {
                return Err(format!(
                    "material graph: node {id} {} exceeds {MAX_PARAMS}",
                    names[0]
                ));
            }
            for (k, v) in map {
                match slot {
                    0 => {
                        if let Some(n) = num(v) {
                            node.floats.insert(k.clone(), n);
                        }
                    }
                    1 => {
                        if let Some(c) = color_val(v) {
                            node.colors.insert(k.clone(), c);
                        }
                    }
                    2 => {
                        if let Some(s) = v.as_str() {
                            if k == "FilePath" && s.len() > MAX_PATH {
                                return Err(format!(
                                    "material graph: node {id} FilePath exceeds {MAX_PATH} bytes"
                                ));
                            }
                            node.strings.insert(k.clone(), s.to_owned());
                        }
                    }
                    _ => {
                        if let Some(b) = bool_val(v) {
                            node.bools.insert(k.clone(), b);
                        }
                    }
                }
            }
        }
        if let Some(raw_ramps) = field(raw, &["RampStops", "rampStops", "ramp_stops"]) {
            if !raw_ramps.is_null() {
                let arr = raw_ramps.as_array().ok_or_else(|| {
                    format!("material graph: node {id} RampStops must be an array")
                })?;
                if arr.len() > MAX_RAMPS {
                    return Err(format!(
                        "material graph: node {id} RampStops exceeds {MAX_RAMPS}"
                    ));
                }
                for stop in arr {
                    if let Some(pos) = field(stop, &["Position", "position"]).and_then(num)
                        && let Some(col) = field(stop, &["Color", "color"]).and_then(color_val)
                    {
                        node.ramp.push((pos, col));
                    }
                }
                node.ramp.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
        }
        by_id.insert(id, nodes.len());
        nodes.push(node);
    }
    let mut inputs: HashMap<i32, Vec<Link>> = HashMap::new();
    if let Some(raw_links) = field(value, &["Links", "links"]) {
        if !raw_links.is_null() {
            let links = raw_links
                .as_array()
                .ok_or("material graph: Links must be an array")?;
            if links.len() > MAX_LINKS {
                return Err(format!("material graph: Links exceeds {MAX_LINKS} links"));
            }
            for raw in links {
                if !raw.is_object() {
                    return Err("material graph: link must be an object".into());
                }
                let from = field(raw, &["FromNodeId", "fromNodeId", "from_node_id"])
                    .and_then(int_val)
                    .and_then(|i| i32::try_from(i).ok())
                    .ok_or("material graph: link missing FromNodeId")?;
                let to = field(raw, &["ToNodeId", "toNodeId", "to_node_id"])
                    .and_then(int_val)
                    .and_then(|i| i32::try_from(i).ok())
                    .ok_or("material graph: link missing ToNodeId")?;
                let from_sock = field(raw, &["FromSocket", "fromSocket", "from_socket"])
                    .and_then(Value::as_str)
                    .ok_or("material graph: link missing FromSocket")?;
                let to_sock = field(raw, &["ToSocket", "toSocket", "to_socket"])
                    .and_then(Value::as_str)
                    .ok_or("material graph: link missing ToSocket")?;
                if !by_id.contains_key(&from) {
                    return Err(format!(
                        "material graph: link references missing node {from}"
                    ));
                }
                if !by_id.contains_key(&to) {
                    return Err(format!("material graph: link references missing node {to}"));
                }
                if from == to {
                    return Err(format!("material graph: node {from} links to itself"));
                }
                let list = inputs.entry(to).or_default();
                list.retain(|l| l.to_sock != to_sock);
                list.push(Link {
                    from,
                    from_sock: from_sock.to_owned(),
                    to_sock: to_sock.to_owned(),
                });
            }
        }
    }
    let n = nodes.len();
    let mut adjacency = vec![Vec::new(); n];
    let mut indegree = vec![0usize; n];
    for (&to, links) in &inputs {
        for l in links {
            let a = by_id[&l.from];
            let b = by_id[&to];
            adjacency[a].push(b);
            indegree[b] += 1;
        }
    }
    let mut queue: VecDeque<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    let mut seen = 0usize;
    while let Some(i) = queue.pop_front() {
        seen += 1;
        for &j in &adjacency[i] {
            indegree[j] -= 1;
            if indegree[j] == 0 {
                queue.push_back(j);
            }
        }
    }
    if seen != n {
        return Err("material graph: link cycle is not supported".into());
    }
    let out = nodes
        .iter()
        .find(|node| node.kind == 0)
        .map(|node| node.id)
        .ok_or("material graph: missing MaterialOutput node")?;
    if inputs
        .get(&out)
        .and_then(|l| l.iter().find(|l| l.to_sock == "Surface"))
        .is_none()
    {
        return Err("material graph: MaterialOutput.Surface is not linked".into());
    }
    Ok(Some(Graph {
        res,
        nodes,
        by_id,
        inputs,
        out,
    }))
}

fn out_kind(kind: u8, sock: &str) -> Kind {
    match kind {
        0..=4 => Kind::Shader,
        5 | 20 => {
            if sock == "Alpha" {
                Kind::Float
            } else {
                Kind::Color
            }
        }
        10 | 40..=42 => Kind::Vector,
        11 | 13..=15 | 17 | 50..=52 | 54 | 56 => Kind::Float,
        12 | 30 | 32..=34 | 53 | 57 => Kind::Color,
        16 => {
            if sock == "AO" {
                Kind::Float
            } else {
                Kind::Color
            }
        }
        27 => {
            if sock == "Alpha" {
                Kind::Float
            } else {
                Kind::Color
            }
        }
        21..=26 => {
            if sock == "Color" {
                Kind::Color
            } else {
                Kind::Float
            }
        }
        31 => {
            if sock == "Alpha" {
                Kind::Float
            } else {
                Kind::Color
            }
        }
        55 => {
            if sock == "Value" {
                Kind::Float
            } else {
                Kind::Vector
            }
        }
        58 => {
            if sock == "Vector" {
                Kind::Vector
            } else {
                Kind::Float
            }
        }
        _ => Kind::Float,
    }
}

fn luma(v: [f32; 4]) -> f32 {
    v[0] * 0.2126 + v[1] * 0.7152 + v[2] * 0.0722
}
fn safe_norm(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len > 1e-10 {
        let inv = len.sqrt().recip();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        fallback
    }
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ]
}
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}
fn srgb_to_linear(c: f32) -> f32 {
    let c = c.max(0.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
fn linear3(c: [f32; 3]) -> [f32; 3] {
    [
        srgb_to_linear(c[0]),
        srgb_to_linear(c[1]),
        srgb_to_linear(c[2]),
    ]
}
const MAX_LAYER: u64 = 200;
fn layer_index(node: &Node) -> u64 {
    let raw = node.f("Layer", 0.0);
    if !raw.is_finite() {
        return 0;
    }
    raw.round().clamp(0.0, MAX_LAYER as f32) as u64
}
fn sample_rgba(img: &image::RgbaImage, u: f32, v: f32) -> [f32; 4] {
    let w = img.width() as f32;
    let h = img.height() as f32;
    if w <= 0.0 || h <= 0.0 {
        return [1.0, 1.0, 1.0, 1.0];
    }
    let px = (u - u.floor()) * (w - 1.0);
    let py = (v - v.floor()) * (h - 1.0);
    let x0 = px.floor() as i32;
    let y0 = py.floor() as i32;
    let x1 = (x0 + 1).min(w as i32 - 1);
    let y1 = (y0 + 1).min(h as i32 - 1);
    let tx = px - x0 as f32;
    let ty = py - y0 as f32;
    let read = |ix: i32, iy: i32| {
        let p = img.get_pixel(ix.max(0) as u32, iy.max(0) as u32).0;
        [
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
            p[3] as f32 / 255.0,
        ]
    };
    lerp4(
        lerp4(read(x0, y0), read(x1, y0), tx),
        lerp4(read(x0, y1), read(x1, y1), tx),
        ty,
    )
}
fn sample_layer(
    layers: &BTreeMap<u64, Arc<image::RgbaImage>>,
    layer: u64,
    u: f32,
    v: f32,
) -> [f32; 4] {
    match layers.get(&layer) {
        Some(img) => sample_rgba(img, u, v),
        None => [1.0, 1.0, 1.0, 1.0],
    }
}

#[derive(Clone)]
struct Surface {
    base: [f32; 4],
    metallic: f32,
    roughness: f32,
    ior: f32,
    alpha: f32,
    normal: [f32; 3],
    has_normal: bool,
    transmission: f32,
    emission: [f32; 3],
    emission_linear: [f32; 3],
    coat_w: f32,
    anisotropic: f32,
    aniso_rot: f32,
    sss_w: f32,
    sss_col: [f32; 3],
    sheen_w: f32,
}
impl Default for Surface {
    fn default() -> Self {
        Self {
            base: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            ior: 1.5,
            alpha: 1.0,
            normal: [0.0, 0.0, 1.0],
            has_normal: false,
            transmission: 0.0,
            emission: [0.0; 3],
            emission_linear: [0.0; 3],
            coat_w: 0.0,
            anisotropic: 0.0,
            aniso_rot: 0.0,
            sss_w: 0.0,
            sss_col: [1.0, 0.35, 0.25],
            sheen_w: 0.0,
        }
    }
}
impl Surface {
    fn mix(a: &Surface, b: &Surface, t: f32) -> Self {
        let has_normal = a.has_normal || b.has_normal;
        Self {
            base: lerp4(a.base, b.base, t),
            metallic: lerp(a.metallic, b.metallic, t),
            roughness: lerp(a.roughness, b.roughness, t),
            ior: lerp(a.ior, b.ior, t),
            alpha: lerp(a.alpha, b.alpha, t),
            normal: if has_normal {
                safe_norm(lerp3(a.normal, b.normal, t), [0.0, 0.0, 1.0])
            } else {
                [0.0, 0.0, 1.0]
            },
            has_normal,
            transmission: lerp(a.transmission, b.transmission, t),
            emission: lerp3(a.emission, b.emission, t),
            emission_linear: lerp3(a.emission_linear, b.emission_linear, t),
            coat_w: lerp(a.coat_w, b.coat_w, t),
            anisotropic: lerp(a.anisotropic, b.anisotropic, t),
            aniso_rot: lerp(a.aniso_rot, b.aniso_rot, t),
            sss_w: lerp(a.sss_w, b.sss_w, t),
            sss_col: lerp3(a.sss_col, b.sss_col, t),
            sheen_w: lerp(a.sheen_w, b.sheen_w, t),
        }
    }
}

#[derive(Clone, Copy)]
struct EvalTime {
    frame: f32,
    seconds: f32,
    progress: f32,
}

struct Eval<'a> {
    g: &'a Graph,
    images: &'a HashMap<String, Option<Arc<image::RgbaImage>>>,
    layers: &'a BTreeMap<u64, Arc<image::RgbaImage>>,
    time: EvalTime,
    res: u32,
    wire: f32,
    cache: HashMap<(i32, String, u32, u32, u32), [f32; 4]>,
    stack: Vec<i32>,
}

impl<'a> Eval<'a> {
    fn output(&mut self, id: i32, sock: &str, u: f32, v: f32) -> ([f32; 4], Kind) {
        let g = self.g;
        let Some(node) = g.node(id) else {
            return ([0.0; 4], Kind::Float);
        };
        let kind = out_kind(node.kind, sock);
        let key = (
            id,
            sock.to_owned(),
            u.to_bits(),
            v.to_bits(),
            self.wire.to_bits(),
        );
        if let Some(v) = self.cache.get(&key) {
            return (*v, kind);
        }
        if self.stack.contains(&id) {
            return ([0.0; 4], kind);
        }
        self.stack.push(id);
        let result = self.core(id, sock, u, v);
        self.stack.pop();
        self.cache.insert(key, result);
        (result, kind)
    }
    fn float_in(&mut self, node: &Node, sock: &str, default: f32, u: f32, v: f32) -> f32 {
        let g = self.g;
        if let Some(l) = g.link(node.id, sock) {
            let (from, fs) = (l.from, l.from_sock.clone());
            let (val, kind) = self.output(from, &fs, u, v);
            if kind == Kind::Color {
                luma(val)
            } else {
                val[0]
            }
        } else {
            node.f(sock, default)
        }
    }
    fn color_in(&mut self, node: &Node, sock: &str, default: [f32; 4], u: f32, v: f32) -> [f32; 4] {
        let g = self.g;
        if let Some(l) = g.link(node.id, sock) {
            let (from, fs) = (l.from, l.from_sock.clone());
            let (val, kind) = self.output(from, &fs, u, v);
            if kind == Kind::Float {
                [val[0], val[0], val[0], 1.0]
            } else {
                val
            }
        } else {
            node.c(sock, default)
        }
    }
    fn vector_in(
        &mut self,
        node: &Node,
        sock: &str,
        default: [f32; 3],
        u: f32,
        v: f32,
    ) -> [f32; 3] {
        let g = self.g;
        if let Some(l) = g.link(node.id, sock) {
            let (from, fs) = (l.from, l.from_sock.clone());
            let (val, _) = self.output(from, &fs, u, v);
            [val[0], val[1], val[2]]
        } else {
            default
        }
    }
    fn normal_in(&mut self, node: &Node, sock: &str, u: f32, v: f32) -> [f32; 3] {
        let g = self.g;
        let Some(l) = g.link(node.id, sock) else {
            return [0.0, 0.0, 1.0];
        };
        let (from, fs) = (l.from, l.from_sock.clone());
        let (val, kind) = self.output(from, &fs, u, v);
        if kind == Kind::Float {
            return [0.0, 0.0, 1.0];
        }
        safe_norm([val[0], val[1], val[2].max(0.001)], [0.0, 0.0, 1.0])
    }
    fn surface(&mut self, to: i32, sock: &str, u: f32, v: f32) -> Surface {
        let g = self.g;
        let Some(l) = g.link(to, sock) else {
            return Surface::default();
        };
        let (from, from_sock) = (l.from, l.from_sock.clone());
        let Some(src) = g.node(from) else {
            return Surface::default();
        };
        match src.kind {
            1 => {
                let base = self.color_in(src, "BaseColor", [0.8, 0.8, 0.8, 1.0], u, v);
                let metallic = self.float_in(src, "Metallic", 0.0, u, v).clamp(0.0, 1.0);
                let roughness = self.float_in(src, "Roughness", 0.5, u, v).clamp(0.04, 1.0);
                let ior = self.float_in(src, "Ior", 1.5, u, v).clamp(1.0, 2.5);
                let alpha = self.float_in(src, "Alpha", 1.0, u, v).clamp(0.0, 1.0);
                let transmission = self
                    .float_in(src, "Transmission", 0.0, u, v)
                    .clamp(0.0, 1.0);
                let sss_w = self
                    .float_in(src, "SubsurfaceWeight", 0.0, u, v)
                    .clamp(0.0, 1.0);
                let sss_c = self.color_in(src, "SubsurfaceColor", [1.0, 0.35, 0.25, 1.0], u, v);
                let anisotropic = self.float_in(src, "Anisotropic", 0.0, u, v).clamp(0.0, 1.0);
                let aniso_rot = self.float_in(src, "AnisotropicRotation", 0.0, u, v);
                let coat_w = self.float_in(src, "CoatWeight", 0.0, u, v).clamp(0.0, 1.0);
                let sheen_w = self.float_in(src, "SheenWeight", 0.0, u, v).clamp(0.0, 1.0);
                let em_col = self.color_in(src, "EmissionColor", [1.0; 4], u, v);
                let em_str = self.float_in(src, "EmissionStrength", 0.0, u, v).max(0.0);
                let has_normal = g.link(src.id, "Normal").is_some();
                let normal = if has_normal {
                    self.normal_in(src, "Normal", u, v)
                } else {
                    [0.0, 0.0, 1.0]
                };
                Surface {
                    base,
                    metallic,
                    roughness,
                    ior,
                    alpha,
                    normal,
                    has_normal,
                    transmission,
                    emission: [em_col[0] * em_str, em_col[1] * em_str, em_col[2] * em_str],
                    emission_linear: {
                        let l = linear3([em_col[0], em_col[1], em_col[2]]);
                        [l[0] * em_str, l[1] * em_str, l[2] * em_str]
                    },
                    coat_w,
                    anisotropic,
                    aniso_rot,
                    sss_w,
                    sss_col: [sss_c[0], sss_c[1], sss_c[2]],
                    sheen_w,
                }
            }
            2 => {
                let c = self.color_in(src, "Color", [1.0; 4], u, v);
                let str_ = self.float_in(src, "Strength", 1.0, u, v).max(0.0);
                let l = linear3([c[0], c[1], c[2]]);
                Surface {
                    base: [0.0, 0.0, 0.0, 1.0],
                    roughness: 1.0,
                    emission: [c[0] * str_, c[1] * str_, c[2] * str_],
                    emission_linear: [l[0] * str_, l[1] * str_, l[2] * str_],
                    ..Default::default()
                }
            }
            3 => {
                let fac = self.float_in(src, "Fac", 0.5, u, v).clamp(0.0, 1.0);
                let s1 = self.surface(src.id, "Shader1", u, v);
                let s2 = self.surface(src.id, "Shader2", u, v);
                Surface::mix(&s1, &s2, fac)
            }
            4 => {
                let base = self.color_in(src, "Color", [0.8, 0.8, 0.8, 1.0], u, v);
                let r = self.float_in(src, "Roughness", 0.0, u, v).clamp(0.0, 1.0);
                let has_normal = g.link(src.id, "Normal").is_some();
                let normal = if has_normal {
                    self.normal_in(src, "Normal", u, v)
                } else {
                    [0.0, 0.0, 1.0]
                };
                Surface {
                    base,
                    roughness: (0.85 + 0.15 * r).clamp(0.85, 1.0),
                    normal,
                    has_normal,
                    ..Default::default()
                }
            }
            _ => {
                let (val, _) = self.output(from, &from_sock, u, v);
                let e = [val[0].max(0.0), val[1].max(0.0), val[2].max(0.0)];
                Surface {
                    base: [0.0, 0.0, 0.0, 1.0],
                    roughness: 1.0,
                    emission: e,
                    emission_linear: linear3(e),
                    ..Default::default()
                }
            }
        }
    }
    fn core(&mut self, id: i32, sock: &str, u: f32, v: f32) -> [f32; 4] {
        let g = self.g;
        let Some(node) = g.node(id) else {
            return [0.0; 4];
        };
        match node.kind {
            0..=4 => [0.0; 4],
            5 => {
                let s = self.surface(node.id, "Shader", u, v);
                if sock == "Alpha" {
                    [s.alpha, 0.0, 0.0, 1.0]
                } else {
                    [
                        s.base[0] * 0.75,
                        s.base[1] * 0.75,
                        s.base[2] * 0.75,
                        s.base[3],
                    ]
                }
            }
            10 => match sock {
                "Object" => [u * 2.0 - 1.0, v * 2.0 - 1.0, 0.0, 0.0],
                "Generated" => [u, v, 0.5, 0.0],
                _ => [u, v, 0.0, 0.0],
            },
            11 => [node.f("Value", 0.5), 0.0, 0.0, 1.0],
            12 => node.c("Color", [1.0; 4]),
            13 => {
                let speed = self.float_in(node, "Speed", 1.0, u, v);
                let offset = self.float_in(node, "Offset", 0.0, u, v);
                let value = match sock {
                    "Frame" => self.time.frame * speed + offset,
                    "Progress" => self.time.progress * speed + offset,
                    _ => self.time.seconds * speed + offset,
                };
                [value, 0.0, 0.0, 1.0]
            }
            14 => {
                let blend = self.float_in(node, "Blend", 0.5, u, v).clamp(0.0, 0.9999);
                let ndv = 0.7f32;
                let value = if sock == "Facing" {
                    let power = if blend < 0.5 {
                        2.0 * blend
                    } else if blend < 0.9999 {
                        0.5 / (1.0 - blend)
                    } else {
                        100.0
                    };
                    (1.0 - ndv.powf(power.max(1e-4))).clamp(0.0, 1.0)
                } else {
                    dielectric_fresnel(ndv, 1.0 / (1.0 - blend).max(1e-4)).clamp(0.0, 1.0)
                };
                [value, 0.0, 0.0, 1.0]
            }
            15 => {
                let ior = self.float_in(node, "Ior", 1.45, u, v).clamp(1.0001, 4.0);
                [dielectric_fresnel(0.7, ior).clamp(0.0, 1.0), 0.0, 0.0, 1.0]
            }
            16 => {
                if sock == "AO" {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    self.color_in(node, "Color", [1.0; 4], u, v)
                }
            }
            17 => [self.wire, 0.0, 0.0, 1.0],
            27 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let layer = layer_index(node);
                let vv = if node.b("FlipV", false) {
                    1.0 - coord[1]
                } else {
                    coord[1]
                };
                let px = sample_layer(self.layers, layer, coord[0], vv);
                if sock == "Alpha" {
                    [px[3], 0.0, 0.0, 1.0]
                } else {
                    px
                }
            }
            20 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let path = node.s("FilePath", "");
                let vv = if node.b("FlipV", false) {
                    1.0 - coord[1]
                } else {
                    coord[1]
                };
                let px = sample_image(self.images, &path, coord[0], vv);
                if sock == "Alpha" {
                    [px[3], 0.0, 0.0, 1.0]
                } else {
                    px
                }
            }
            21 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let scale = self.float_in(node, "Scale", 5.0, u, v).max(0.01);
                let detail = self.float_in(node, "Detail", 4.0, u, v).clamp(0.0, 12.0);
                let rough = self.float_in(node, "Roughness", 0.55, u, v).clamp(0.0, 1.0);
                let lac = self.float_in(node, "Lacunarity", 2.0, u, v).max(1.0);
                let distort = self.float_in(node, "Distortion", 0.0, u, v);
                let is_2d = node.s("Dimension", "3D").eq_ignore_ascii_case("2D");
                let ntype = node.s("NoiseType", "fBM");
                let normalize = node.b("Normalize", true);
                let mut p = [
                    coord[0] * scale,
                    coord[1] * scale,
                    if is_2d {
                        0.37
                    } else {
                        (coord[2] + 0.37) * scale
                    },
                ];
                if distort.abs() > 1e-4 {
                    let dx = perlin_noise3d([p[0] + 13.1, p[1] + 7.7, p[2] + 3.3]) * 2.0 - 1.0;
                    let dy = perlin_noise3d([p[0] + 29.3, p[1] + 5.1, p[2] + 19.7]) * 2.0 - 1.0;
                    let dz = perlin_noise3d([p[0] + 41.9, p[1] + 11.3, p[2] + 23.9]) * 2.0 - 1.0;
                    p[0] += dx * distort;
                    p[1] += dy * distort;
                    p[2] += dz * distort;
                }
                let fac = fractal_noise(p, detail, rough, lac, &ntype, normalize);
                if sock == "Color" {
                    let gg = fractal_noise(
                        [p[0] + 31.7, p[1] + 17.3, p[2] + 47.1],
                        detail,
                        rough,
                        lac,
                        &ntype,
                        normalize,
                    );
                    let bb = fractal_noise(
                        [p[0] + 73.1, p[1] + 11.9, p[2] + 29.3],
                        detail,
                        rough,
                        lac,
                        &ntype,
                        normalize,
                    );
                    [fac, gg, bb, 1.0]
                } else {
                    [fac, 0.0, 0.0, 1.0]
                }
            }
            22 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let scale = self.float_in(node, "Scale", 8.0, u, v).max(0.01);
                let smooth = self.float_in(node, "Smoothness", 0.5, u, v).clamp(0.0, 1.0);
                let rand = self.float_in(node, "Randomness", 1.0, u, v).clamp(0.0, 1.0);
                let (dist, col) = voronoi2d(
                    coord[0] * scale,
                    coord[1] * scale,
                    rand,
                    smooth,
                    &node.s("Feature", "F1"),
                );
                if sock == "Color" {
                    [col[0], col[1], col[2], 1.0]
                } else {
                    [dist, 0.0, 0.0, 1.0]
                }
            }
            23 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let scale = self.float_in(node, "Scale", 8.0, u, v).max(0.01);
                let even =
                    (((coord[0] * scale).floor() as i64) + ((coord[1] * scale).floor() as i64)) & 1
                        == 0;
                if sock == "Fac" {
                    [if even { 0.0 } else { 1.0 }, 0.0, 0.0, 1.0]
                } else if even {
                    self.color_in(node, "Color1", [0.8, 0.8, 0.8, 1.0], u, v)
                } else {
                    self.color_in(node, "Color2", [0.18, 0.18, 0.18, 1.0], u, v)
                }
            }
            24 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let scale = self.float_in(node, "Scale", 6.0, u, v).max(0.01);
                let distort = self.float_in(node, "Distortion", 2.0, u, v);
                let detail = self.float_in(node, "Detail", 2.0, u, v).clamp(0.0, 8.0);
                let rings = node.s("WaveType", "Bands").eq_ignore_ascii_case("Rings");
                let profile = node.s("Profile", "Sine").to_ascii_lowercase();
                let mut val = if rings {
                    ((coord[0] - 0.5).powi(2) + (coord[1] - 0.5).powi(2)).sqrt() * scale * 2.0
                } else {
                    (coord[0] + coord[1]) * scale
                };
                if distort.abs() > 1e-4 {
                    val += distort
                        * fractal_noise(
                            [coord[0] * scale * 0.5, coord[1] * scale * 0.5, 0.5],
                            detail,
                            0.5,
                            2.0,
                            "fBM",
                            true,
                        );
                }
                let phase = val - val.floor();
                let fac = match profile.as_str() {
                    "saw" => phase,
                    "triangle" => 1.0 - (2.0 * phase - 1.0).abs(),
                    _ => 0.5 + 0.5 * (val * core::f32::consts::PI * 2.0).sin(),
                };
                [fac, fac, fac, 1.0]
            }
            25 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let fac = match node
                    .s("GradientType", "Linear")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "spherical" => (1.0
                        - ((coord[0] - 0.5).powi(2) + (coord[1] - 0.5).powi(2)).sqrt() * 2.0)
                        .clamp(0.0, 1.0),
                    "radial" => {
                        ((coord[1] - 0.5).atan2(coord[0] - 0.5) + core::f32::consts::PI)
                            / (2.0 * core::f32::consts::PI)
                    }
                    _ => coord[0].clamp(0.0, 1.0),
                };
                [fac, fac, fac, 1.0]
            }
            26 => {
                let coord = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let scale = self.float_in(node, "Scale", 6.0, u, v).max(0.01);
                let mortar = self
                    .float_in(node, "MortarSize", 0.025, u, v)
                    .clamp(0.0, 0.45);
                let bw = self.float_in(node, "BrickWidth", 0.5, u, v).max(0.05);
                let rh = self.float_in(node, "RowHeight", 0.25, u, v).max(0.05);
                let mut sx = coord[0] * scale / bw;
                let sy = coord[1] * scale / rh;
                let row = sy.floor() as i64;
                if row & 1 != 0 {
                    sx += 0.5;
                }
                let col = sx.floor() as i64;
                let fx = sx - col as f32;
                let fy = sy - row as f32;
                let mx = mortar / bw;
                let my = mortar / rh;
                let is_mortar =
                    fx < mx * 0.5 || fx > 1.0 - mx * 0.5 || fy < my * 0.5 || fy > 1.0 - my * 0.5;
                if is_mortar {
                    if sock == "Fac" {
                        [0.0, 0.0, 0.0, 1.0]
                    } else {
                        self.color_in(node, "Mortar", [0.14, 0.14, 0.14, 1.0], u, v)
                    }
                } else if sock == "Fac" {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    let tint = hash21(col as i32, row as i32);
                    let c1 = self.color_in(node, "Color1", [0.72, 0.28, 0.18, 1.0], u, v);
                    let c2 = self.color_in(node, "Color2", [0.52, 0.18, 0.12, 1.0], u, v);
                    lerp4(c1, c2, tint)
                }
            }
            30 => {
                let fac = self.float_in(node, "Fac", 0.5, u, v).clamp(0.0, 1.0);
                let a = self.color_in(node, "A", [0.5, 0.5, 0.5, 1.0], u, v);
                let b = self.color_in(node, "B", [0.8, 0.8, 0.8, 1.0], u, v);
                let blend = match node.s("BlendType", "Mix").to_ascii_lowercase().as_str() {
                    "multiply" => [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3]],
                    "add" => [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3]],
                    "subtract" => [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3]],
                    "screen" => [
                        1.0 - (1.0 - a[0]) * (1.0 - b[0]),
                        1.0 - (1.0 - a[1]) * (1.0 - b[1]),
                        1.0 - (1.0 - a[2]) * (1.0 - b[2]),
                        a[3],
                    ],
                    "overlay" => [
                        overlay_ch(a[0], b[0]),
                        overlay_ch(a[1], b[1]),
                        overlay_ch(a[2], b[2]),
                        a[3],
                    ],
                    _ => b,
                };
                let mut res = lerp4(a, blend, fac);
                if node.b("Clamp", true) {
                    res = res.map(|x| x.clamp(0.0, 1.0));
                }
                res
            }
            31 => {
                let raw = self.float_in(node, "Fac", 0.5, u, v);
                let col = color_ramp(
                    node,
                    if raw.is_finite() {
                        raw.clamp(0.0, 1.0)
                    } else {
                        0.0
                    },
                );
                if sock == "Alpha" {
                    [col[3], 0.0, 0.0, 1.0]
                } else {
                    col
                }
            }
            32 => {
                let h_shift = self.float_in(node, "Hue", 0.5, u, v) - 0.5;
                let s_mult = self.float_in(node, "Saturation", 1.0, u, v).max(0.0);
                let v_mult = self.float_in(node, "Value", 1.0, u, v).max(0.0);
                let fac = self.float_in(node, "Fac", 1.0, u, v).clamp(0.0, 1.0);
                let c = self.color_in(node, "Color", [1.0; 4], u, v);
                let (mut h, s, val) = rgb_to_hsv(c[0], c[1], c[2]);
                h = (h + h_shift + 10.0) % 1.0;
                let (rr, gg, bb) =
                    hsv_to_rgb(h, (s * s_mult).clamp(0.0, 1.0), (val * v_mult).max(0.0));
                lerp4(c, [rr, gg, bb, c[3]], fac)
            }
            33 => {
                let fac = self.float_in(node, "Fac", 1.0, u, v).clamp(0.0, 1.0);
                let c = self.color_in(node, "Color", [1.0; 4], u, v);
                lerp4(c, [1.0 - c[0], 1.0 - c[1], 1.0 - c[2], c[3]], fac)
            }
            34 => {
                let c = self.color_in(node, "Color", [1.0; 4], u, v);
                let br = self.float_in(node, "Bright", 0.0, u, v);
                let k = 1.0 + self.float_in(node, "Contrast", 0.0, u, v);
                [
                    ((c[0] - 0.5) * k + 0.5 + br).clamp(0.0, 1.0),
                    ((c[1] - 0.5) * k + 0.5 + br).clamp(0.0, 1.0),
                    ((c[2] - 0.5) * k + 0.5 + br).clamp(0.0, 1.0),
                    c[3],
                ]
            }
            40 => {
                let vec = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                let lx = self.float_in(node, "LocX", 0.0, u, v);
                let ly = self.float_in(node, "LocY", 0.0, u, v);
                let (s, c) = self
                    .float_in(node, "RotZ", 0.0, u, v)
                    .to_radians()
                    .sin_cos();
                let px = vec[0] * self.float_in(node, "ScaleX", 1.0, u, v);
                let py = vec[1] * self.float_in(node, "ScaleY", 1.0, u, v);
                [px * c - py * s + lx, px * s + py * c + ly, vec[2], 0.0]
            }
            41 => {
                let strength = self.float_in(node, "Strength", 1.0, u, v).clamp(0.0, 1.0);
                let distance = self.float_in(node, "Distance", 0.25, u, v).max(0.0);
                let base_n = self.normal_in(node, "Normal", u, v);
                let Some(h) = g.link(node.id, "Height") else {
                    return [base_n[0], base_n[1], base_n[2], 0.0];
                };
                if strength <= 1e-4 || distance <= 1e-5 {
                    return [base_n[0], base_n[1], base_n[2], 0.0];
                }
                let (from, fs) = (h.from, h.from_sock.clone());
                let eps = 1.0 / self.res as f32;
                let eval_h = |this: &mut Eval<'a>, su: f32, sv: f32| {
                    let (hv, kind) = this.output(from, &fs, su, sv);
                    if kind == Kind::Color { luma(hv) } else { hv[0] }
                };
                let hl = eval_h(self, u - eps, v);
                let hr = eval_h(self, u + eps, v);
                let hd = eval_h(self, u, v - eps);
                let hu = eval_h(self, u, v + eps);
                let factor =
                    0.14 * strength * distance * if node.b("Invert", false) { -1.0 } else { 1.0 };
                let dx = (-((hr - hl) / (2.0 * eps)) * factor).clamp(-2.5, 2.5);
                let dy = (-((hu - hd) / (2.0 * eps)) * factor).clamp(-2.5, 2.5);
                let n = safe_norm([base_n[0] + dx, base_n[1] + dy, base_n[2]], [0.0, 0.0, 1.0]);
                [n[0], n[1], n[2], 0.0]
            }
            42 => {
                let strength = self.float_in(node, "Strength", 1.0, u, v).max(0.0);
                let col = self.color_in(node, "Color", [0.5, 0.5, 1.0, 1.0], u, v);
                let ny = (col[1] * 2.0 - 1.0)
                    * strength
                    * if node.b("FlipY", false) { -1.0 } else { 1.0 };
                let n = safe_norm(
                    [
                        (col[0] * 2.0 - 1.0) * strength,
                        ny,
                        (col[2] * 2.0 - 1.0).max(0.001),
                    ],
                    [0.0, 0.0, 1.0],
                );
                [n[0], n[1], n[2], 0.0]
            }
            50 => {
                let a = self.float_in(node, "Value1", 0.5, u, v);
                let b = self.float_in(node, "Value2", 0.5, u, v);
                let mut val = match node.s("Operation", "Add").to_ascii_lowercase().as_str() {
                    "subtract" => a - b,
                    "multiply" => a * b,
                    "divide" => {
                        if b.abs() > 1e-6 {
                            a / b
                        } else {
                            0.0
                        }
                    }
                    "power" => a.max(0.0).powf(b),
                    "sine" => a.sin(),
                    "cosine" => a.cos(),
                    "abs" => a.abs(),
                    "min" => a.min(b),
                    "max" => a.max(b),
                    "greaterthan" => {
                        if a > b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    "lessthan" => {
                        if a < b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    "modulo" => {
                        if b.abs() > 1e-6 {
                            a % b
                        } else {
                            0.0
                        }
                    }
                    "pingpong" => {
                        if b.abs() > 1e-6 {
                            b - ((a % (2.0 * b)).abs() - b).abs()
                        } else {
                            0.0
                        }
                    }
                    "smoothmin" => smooth_min(a, b, 0.25),
                    _ => a + b,
                };
                if node.b("Clamp", false) {
                    val = val.clamp(0.0, 1.0);
                }
                [val, 0.0, 0.0, 1.0]
            }
            51 => {
                let val = self.float_in(node, "Value", 0.5, u, v);
                let fmin = self.float_in(node, "FromMin", 0.0, u, v);
                let fmax = self.float_in(node, "FromMax", 1.0, u, v);
                let tmin = self.float_in(node, "ToMin", 0.0, u, v);
                let tmax = self.float_in(node, "ToMax", 1.0, u, v);
                let mut t = if (fmax - fmin).abs() > 1e-6 {
                    (val - fmin) / (fmax - fmin)
                } else {
                    0.0
                };
                if node.b("Clamp", true) {
                    t = t.clamp(0.0, 1.0);
                }
                [lerp(tmin, tmax, t), 0.0, 0.0, 1.0]
            }
            52 => {
                let c = self.color_in(node, "Color", [0.5, 0.5, 0.5, 1.0], u, v);
                [
                    match sock {
                        "Green" => c[1],
                        "Blue" => c[2],
                        _ => c[0],
                    },
                    0.0,
                    0.0,
                    1.0,
                ]
            }
            53 => [
                self.float_in(node, "Red", 0.0, u, v),
                self.float_in(node, "Green", 0.0, u, v),
                self.float_in(node, "Blue", 0.0, u, v),
                1.0,
            ],
            54 => [
                luma(self.color_in(node, "Color", [0.5, 0.5, 0.5, 1.0], u, v)),
                0.0,
                0.0,
                1.0,
            ],
            55 => {
                let a = self.vector_in(node, "Vector1", [u, v, 0.0], u, v);
                let b = self.vector_in(node, "Vector2", [0.0; 3], u, v);
                let scale = self.float_in(node, "Scale", 1.0, u, v);
                let op = node.s("Operation", "Add").to_ascii_lowercase();
                let mut vec_out = [0.0; 3];
                let mut val_out = 0.0;
                match op.as_str() {
                    "subtract" => vec_out = [a[0] - b[0], a[1] - b[1], a[2] - b[2]],
                    "multiply" => vec_out = [a[0] * b[0], a[1] * b[1], a[2] * b[2]],
                    "divide" => vec_out = [div0(a[0], b[0]), div0(a[1], b[1]), div0(a[2], b[2])],
                    "cross" => {
                        vec_out = [
                            a[1] * b[2] - a[2] * b[1],
                            a[2] * b[0] - a[0] * b[2],
                            a[0] * b[1] - a[1] * b[0],
                        ]
                    }
                    "dot" => val_out = a[0] * b[0] + a[1] * b[1] + a[2] * b[2],
                    "normalize" => vec_out = safe_norm(a, [0.0; 3]),
                    "length" => val_out = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt(),
                    "distance" => {
                        let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
                        val_out = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    }
                    "scale" => vec_out = [a[0] * scale, a[1] * scale, a[2] * scale],
                    "reflect" => {
                        let n = safe_norm(b, [0.0, 0.0, 1.0]);
                        let d = a[0] * n[0] + a[1] * n[1] + a[2] * n[2];
                        vec_out = [
                            a[0] - 2.0 * d * n[0],
                            a[1] - 2.0 * d * n[1],
                            a[2] - 2.0 * d * n[2],
                        ];
                    }
                    "project" => {
                        let bb = b[0] * b[0] + b[1] * b[1] + b[2] * b[2];
                        if bb > 1e-8 {
                            let t = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / bb;
                            vec_out = [b[0] * t, b[1] * t, b[2] * t];
                        }
                    }
                    "snap" => vec_out = [snap0(a[0], b[0]), snap0(a[1], b[1]), snap0(a[2], b[2])],
                    "modulo" => vec_out = [rem0(a[0], b[0]), rem0(a[1], b[1]), rem0(a[2], b[2])],
                    "absolute" => vec_out = [a[0].abs(), a[1].abs(), a[2].abs()],
                    "minimum" => vec_out = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])],
                    "maximum" => vec_out = [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])],
                    "sine" => vec_out = [a[0].sin(), a[1].sin(), a[2].sin()],
                    "cosine" => vec_out = [a[0].cos(), a[1].cos(), a[2].cos()],
                    "floor" => vec_out = [a[0].floor(), a[1].floor(), a[2].floor()],
                    "fraction" => {
                        vec_out = [
                            a[0] - a[0].floor(),
                            a[1] - a[1].floor(),
                            a[2] - a[2].floor(),
                        ]
                    }
                    _ => vec_out = [a[0] + b[0], a[1] + b[1], a[2] + b[2]],
                }
                if sock == "Value" {
                    if !matches!(op.as_str(), "dot" | "length" | "distance") {
                        val_out = (vec_out[0] * vec_out[0]
                            + vec_out[1] * vec_out[1]
                            + vec_out[2] * vec_out[2])
                            .sqrt();
                    }
                    [val_out, 0.0, 0.0, 1.0]
                } else {
                    [vec_out[0], vec_out[1], vec_out[2], 0.0]
                }
            }
            56 => {
                let vec = self.vector_in(node, "Vector", [u, v, 0.0], u, v);
                [
                    match sock {
                        "Y" => vec[1],
                        "Z" => vec[2],
                        _ => vec[0],
                    },
                    0.0,
                    0.0,
                    1.0,
                ]
            }
            57 => [
                self.float_in(node, "X", 0.0, u, v),
                self.float_in(node, "Y", 0.0, u, v),
                self.float_in(node, "Z", 0.0, u, v),
                0.0,
            ],
            58 => {
                let mut fac = self.float_in(node, "Fac", 0.5, u, v);
                if node.b("ClampFactor", true) {
                    fac = fac.clamp(0.0, 1.0);
                }
                if node.s("DataType", "Float").eq_ignore_ascii_case("Vector") || sock == "Vector" {
                    let v = lerp3(
                        self.vector_in(node, "VecA", [0.0; 3], u, v),
                        self.vector_in(node, "VecB", [1.0; 3], u, v),
                        fac,
                    );
                    [v[0], v[1], v[2], 0.0]
                } else {
                    [
                        lerp(
                            self.float_in(node, "A", 0.0, u, v),
                            self.float_in(node, "B", 1.0, u, v),
                            fac,
                        ),
                        0.0,
                        0.0,
                        1.0,
                    ]
                }
            }
            _ => [0.0; 4],
        }
    }
}

fn div0(a: f32, b: f32) -> f32 {
    if b.abs() > 1e-6 { a / b } else { 0.0 }
}
fn rem0(a: f32, b: f32) -> f32 {
    if b.abs() > 1e-6 { a % b } else { 0.0 }
}
fn snap0(a: f32, b: f32) -> f32 {
    if b.abs() > 1e-6 {
        (a / b).floor() * b
    } else {
        0.0
    }
}

fn sample_image(
    images: &HashMap<String, Option<Arc<image::RgbaImage>>>,
    raw: &str,
    u: f32,
    v: f32,
) -> [f32; 4] {
    let Some(Some(img)) = images.get(raw) else {
        return [1.0, 0.0, 1.0, 1.0];
    };
    sample_rgba(img, u, v)
}

fn overlay_ch(a: f32, b: f32) -> f32 {
    if a < 0.5 {
        2.0 * a * b
    } else {
        1.0 - 2.0 * (1.0 - a) * (1.0 - b)
    }
}
fn smooth_min(a: f32, b: f32, k: f32) -> f32 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    lerp(b, a, h) - k * h * (1.0 - h)
}
fn dielectric_fresnel(ndv: f32, eta: f32) -> f32 {
    let c = ndv.clamp(0.0, 1.0);
    let g2 = eta * eta - 1.0 + c * c;
    if g2 <= 0.0 {
        return 1.0;
    }
    let g = g2.sqrt();
    let a = (g - c) / (g + c);
    let b = (c * (g + c) - 1.0) / (c * (g - c) + 1.0);
    0.5 * a * a * (1.0 + b * b)
}
fn color_ramp(node: &Node, fac: f32) -> [f32; 4] {
    let stops = &node.ramp;
    if stops.is_empty() {
        return [fac, fac, fac, 1.0];
    }
    if fac <= stops[0].0 {
        return stops[0].1;
    }
    if fac >= stops[stops.len() - 1].0 {
        return stops[stops.len() - 1].1;
    }
    let constant = node
        .s("Interpolation", "Linear")
        .eq_ignore_ascii_case("Constant");
    for pair in stops.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if fac >= a.0 && fac <= b.0 {
            if constant || (b.0 - a.0).abs() < 1e-6 {
                return a.1;
            }
            return lerp4(a.1, b.1, (fac - a.0) / (b.0 - a.0));
        }
    }
    stops[stops.len() - 1].1
}
fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max > 1e-6 { d / max } else { 0.0 };
    if d <= 1e-6 {
        return (0.0, s, max);
    }
    let mut h = if max == r {
        ((g - b) / d) % 6.0
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    if h < 0.0 {
        h += 1.0;
    }
    (h, s, max)
}
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let c = v * s;
    let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let h6 = h * 6.0;
    let (rf, gf, bf) = if h6 < 1.0 {
        (c, x, 0.0)
    } else if h6 < 2.0 {
        (x, c, 0.0)
    } else if h6 < 3.0 {
        (0.0, c, x)
    } else if h6 < 4.0 {
        (0.0, x, c)
    } else if h6 < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (rf + m, gf + m, bf + m)
}
fn hash21(x: i32, y: i32) -> f32 {
    let n = x
        .wrapping_mul(374761393)
        .wrapping_add(y.wrapping_mul(668265263)) as u32;
    let n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}
fn voronoi2d(x: f32, y: f32, randomness: f32, smoothness: f32, feature: &str) -> (f32, [f32; 3]) {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let fx = x - xi as f32;
    let fy = y - yi as f32;
    let (mut d1, mut d2, mut smooth_acc) = (8.0f32, 8.0f32, 0.0f32);
    let mut best = [0.0; 3];
    let k = (1.0 - smoothness).mul_add(16.0, 1.0).max(1.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let cx = xi + dx;
            let cy = yi + dy;
            let ddx = dx as f32 + randomness * hash21(cx, cy) - fx;
            let ddy = dy as f32 + randomness * hash21(cx + 17, cy + 53) - fy;
            let d = (ddx * ddx + ddy * ddy).sqrt();
            if d < d1 {
                d2 = d1;
                d1 = d;
                best = [
                    hash21(cx + 31, cy + 7),
                    hash21(cx + 97, cy + 19),
                    hash21(cx + 13, cy + 103),
                ];
            } else if d < d2 {
                d2 = d;
            }
            if feature.eq_ignore_ascii_case("SmoothF1") {
                smooth_acc += (-k * d).exp();
            }
        }
    }
    let dist = if feature.eq_ignore_ascii_case("F2") {
        d2.clamp(0.0, 1.0)
    } else if feature.eq_ignore_ascii_case("SmoothF1") {
        (-smooth_acc.max(1e-6).ln() / k).clamp(0.0, 1.0)
    } else {
        d1.clamp(0.0, 1.0)
    };
    (dist, best)
}

const PERM: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69,
    142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148, 247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219,
    203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230,
    220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54, 65, 25, 63, 161, 1, 216, 80, 73, 209, 76,
    132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173,
    186, 3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206,
    59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213, 119, 248, 152, 2, 44, 154, 163,
    70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232,
    178, 185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162,
    241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157, 184, 84, 204,
    176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141,
    128, 195, 78, 66, 215, 61, 156, 180,
];
fn perm(i: i32) -> i32 {
    PERM[(i as usize) & 255] as i32
}
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}
fn grad(hash: i32, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}
fn perlin_noise3d(p: [f32; 3]) -> f32 {
    let mut ix = p[0] as i32;
    if p[0] < ix as f32 {
        ix -= 1;
    }
    let mut iy = p[1] as i32;
    if p[1] < iy as f32 {
        iy -= 1;
    }
    let mut iz = p[2] as i32;
    if p[2] < iz as f32 {
        iz -= 1;
    }
    let (fx, fy, fz) = (p[0] - ix as f32, p[1] - iy as f32, p[2] - iz as f32);
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let (x, y, z) = (ix & 255, iy & 255, iz & 255);
    let a = perm(x) + y;
    let b = perm(x + 1) + y;
    let (aa, ab, ba, bb) = (perm(a) + z, perm(a + 1) + z, perm(b) + z, perm(b + 1) + z);
    let res = lerp(
        lerp(
            lerp(
                grad(perm(aa), fx, fy, fz),
                grad(perm(ba), fx - 1.0, fy, fz),
                u,
            ),
            lerp(
                grad(perm(ab), fx, fy - 1.0, fz),
                grad(perm(bb), fx - 1.0, fy - 1.0, fz),
                u,
            ),
            v,
        ),
        lerp(
            lerp(
                grad(perm(aa + 1), fx, fy, fz - 1.0),
                grad(perm(ba + 1), fx - 1.0, fy, fz - 1.0),
                u,
            ),
            lerp(
                grad(perm(ab + 1), fx, fy - 1.0, fz - 1.0),
                grad(perm(bb + 1), fx - 1.0, fy - 1.0, fz - 1.0),
                u,
            ),
            v,
        ),
        w,
    );
    (res * 0.5 + 0.5).clamp(0.0, 1.0)
}
fn fractal_noise(
    p: [f32; 3],
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    noise_type: &str,
    normalize: bool,
) -> f32 {
    let octaves = detail.clamp(0.0, 12.0) + 1.0;
    let full = octaves.floor() as i32;
    let frac = octaves - full as f32;
    let ntype = noise_type.to_ascii_lowercase();
    let ridged = ntype == "ridged" || ntype == "ridgedmultifractal";
    let multi = ntype == "multifractal";
    let (mut amp, mut freq, mut sum, mut max_amp, mut mult_acc) = (1.0, 1.0, 0.0, 0.0, 1.0);
    let sample = |freq: f32| perlin_noise3d([p[0] * freq, p[1] * freq, p[2] * freq]);
    for _ in 0..full {
        let n = sample(freq);
        if ridged {
            let r = 1.0 - (n * 2.0 - 1.0).abs();
            sum += r * r * amp;
        } else if multi {
            mult_acc *= n * 2.0 * amp + (1.0 - amp);
            sum = mult_acc;
        } else {
            sum += n * amp;
        }
        max_amp += amp;
        freq *= lacunarity;
        amp *= roughness;
    }
    if frac > 1e-4 {
        let n = sample(freq);
        let partial_amp = amp * frac;
        if ridged {
            let r = 1.0 - (n * 2.0 - 1.0).abs();
            sum += r * r * partial_amp;
        } else if multi {
            sum = lerp(sum, sum * (n * 2.0), frac);
        } else {
            sum += n * partial_amp;
        }
        max_amp += partial_amp;
    }
    if multi {
        return (sum * 0.5).clamp(0.0, 1.0);
    }
    let val = if normalize && max_amp > 1e-6 {
        sum / max_amp
    } else {
        sum
    };
    val.clamp(0.0, 1.0)
}

struct Spatial {
    color: bool,
    alpha: bool,
    rough: bool,
    metal: bool,
    normal: bool,
    emission: bool,
    trans: bool,
}
fn is_spatial(g: &Graph, id: i32, memo: &mut HashMap<i32, bool>) -> bool {
    if let Some(&v) = memo.get(&id) {
        return v;
    }
    memo.insert(id, false);
    let Some(node) = g.node(id) else { return false };
    let mut spatial = matches!(node.kind, 10 | 21..=27)
        || (node.kind == 20 && !node.s("FilePath", "").trim().is_empty());
    if !spatial && let Some(links) = g.inputs.get(&id) {
        for l in links {
            if is_spatial(g, l.from, memo) {
                spatial = true;
                break;
            }
        }
    }
    memo.insert(id, spatial);
    spatial
}
fn socket_spatial(g: &Graph, id: i32, sock: &str, memo: &mut HashMap<i32, bool>) -> bool {
    g.link(id, sock)
        .is_some_and(|l| is_spatial(g, l.from, memo))
}
fn uses_transmission(
    g: &Graph,
    node_id: i32,
    sock: &str,
    memo: &mut HashMap<i32, bool>,
    seen: &mut HashSet<i32>,
) -> bool {
    let Some(l) = g.link(node_id, sock) else {
        return false;
    };
    let Some(src) = g.node(l.from) else {
        return false;
    };
    if !seen.insert(src.id) {
        return false;
    }
    if src.kind == 1 {
        return socket_spatial(g, src.id, "Transmission", memo)
            || src.f("Transmission", 0.0) > 1e-4;
    }
    if src.kind == 3 {
        return uses_transmission(g, src.id, "Shader1", memo, seen)
            || uses_transmission(g, src.id, "Shader2", memo, seen);
    }
    false
}
fn walk_shader(
    g: &Graph,
    node_id: i32,
    sock: &str,
    out: &mut Spatial,
    memo: &mut HashMap<i32, bool>,
    visited: &mut HashSet<i32>,
) {
    let Some(l) = g.link(node_id, sock) else {
        return;
    };
    let Some(src) = g.node(l.from) else { return };
    if !visited.insert(src.id) {
        return;
    }
    match src.kind {
        1 => {
            if socket_spatial(g, src.id, "BaseColor", memo) {
                out.color = true;
            }
            if socket_spatial(g, src.id, "Alpha", memo) {
                out.alpha = true;
            }
            if socket_spatial(g, src.id, "Roughness", memo) {
                out.rough = true;
            }
            if socket_spatial(g, src.id, "Metallic", memo) {
                out.metal = true;
            }
            if socket_spatial(g, src.id, "Normal", memo) {
                out.normal = true;
            }
            if socket_spatial(g, src.id, "Transmission", memo) {
                out.trans = true;
            }
            if socket_spatial(g, src.id, "EmissionColor", memo)
                || socket_spatial(g, src.id, "EmissionStrength", memo)
            {
                out.emission = true;
            }
        }
        4 => {
            if socket_spatial(g, src.id, "Color", memo) {
                out.color = true;
            }
            if socket_spatial(g, src.id, "Normal", memo) {
                out.normal = true;
            }
        }
        2 => {
            if socket_spatial(g, src.id, "Color", memo)
                || socket_spatial(g, src.id, "Strength", memo)
            {
                out.emission = true;
            }
        }
        3 => {
            if socket_spatial(g, src.id, "Fac", memo) {
                out.color = true;
                out.rough = true;
                out.metal = true;
                out.emission = true;
                let mut seen = HashSet::new();
                if uses_transmission(g, src.id, "Shader1", memo, &mut seen)
                    || uses_transmission(g, src.id, "Shader2", memo, &mut seen)
                {
                    out.trans = true;
                }
            }
            walk_shader(g, src.id, "Shader1", out, memo, visited);
            walk_shader(g, src.id, "Shader2", out, memo, visited);
        }
        5 => walk_shader(g, src.id, "Shader", out, memo, visited),
        _ => {
            if is_spatial(g, src.id, memo) {
                out.emission = true;
            }
        }
    }
}
fn analyze_spatial(g: &Graph) -> Spatial {
    let mut out = Spatial {
        color: false,
        alpha: false,
        rough: false,
        metal: false,
        normal: false,
        emission: false,
        trans: false,
    };
    let mut memo = HashMap::new();
    let mut visited = HashSet::new();
    walk_shader(g, g.out, "Surface", &mut out, &mut memo, &mut visited);
    out
}

fn hash_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}
fn hash_u64(mut h: u64, v: u64) -> u64 {
    for i in 0..8 {
        h ^= ((v >> (i * 8)) & 0xff) as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}
fn graph_hash(g: &Graph) -> u64 {
    let mut h = hash_u64(14695981039346656037u64, g.res as u64);
    let mut ids: Vec<i32> = g.nodes.iter().map(|n| n.id).collect();
    ids.sort_unstable();
    for id in ids {
        let n = g.node(id).unwrap();
        h = hash_u64(h, id as u64);
        h = hash_u64(h, n.kind as u64);
        let mut floats: Vec<_> = n.floats.iter().collect();
        floats.sort_by(|a, b| a.0.cmp(b.0));
        for (k, v) in floats {
            h = hash_bytes(h, k.as_bytes());
            h = hash_u64(h, v.to_bits() as u64);
        }
        let mut colors: Vec<_> = n.colors.iter().collect();
        colors.sort_by(|a, b| a.0.cmp(b.0));
        for (k, c) in colors {
            h = hash_bytes(h, k.as_bytes());
            for x in c {
                h = hash_u64(h, x.to_bits() as u64);
            }
        }
        let mut strings: Vec<_> = n.strings.iter().collect();
        strings.sort_by(|a, b| a.0.cmp(b.0));
        for (k, s) in strings {
            h = hash_bytes(h, k.as_bytes());
            h = hash_bytes(h, s.as_bytes());
        }
        let mut bools: Vec<_> = n.bools.iter().collect();
        bools.sort_by(|a, b| a.0.cmp(b.0));
        for (k, b) in bools {
            h = hash_bytes(h, k.as_bytes());
            h = hash_u64(h, u64::from(*b));
        }
        for (pos, c) in &n.ramp {
            h = hash_u64(h, pos.to_bits() as u64);
            for x in c {
                h = hash_u64(h, x.to_bits() as u64);
            }
        }
    }
    let mut links: Vec<(i32, &str, i32, &str)> = Vec::new();
    for (&to, list) in &g.inputs {
        for l in list {
            links.push((to, l.to_sock.as_str(), l.from, l.from_sock.as_str()));
        }
    }
    links.sort();
    for (to, ts, from, fs) in links {
        h = hash_u64(h, to as u64);
        h = hash_bytes(h, ts.as_bytes());
        h = hash_u64(h, from as u64);
        h = hash_bytes(h, fs.as_bytes());
    }
    h
}

fn reachable(g: &Graph) -> HashSet<i32> {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    if let Some(l) = g.link(g.out, "Surface") {
        queue.push_back(l.from);
    }
    while let Some(id) = queue.pop_front() {
        if !visited.insert(id) {
            continue;
        }
        if let Some(links) = g.inputs.get(&id) {
            for l in links {
                queue.push_back(l.from);
            }
        }
    }
    visited
}

struct Baked {
    surface: Surface,
    base: Option<Arc<image::RgbaImage>>,
    normal: Option<Arc<image::RgbaImage>>,
    rough: Option<Arc<image::RgbaImage>>,
    glow: Option<Arc<image::RgbaImage>>,
    glow_flags: [bool; 2],
    emission: [f32; 4],
    transmission: f32,
    wire_color: [f32; 4],
    wire_emission: [f32; 4],
    wire_width: f32,
    bytes: usize,
}
struct Cache {
    baked: Vec<(u64, Arc<Baked>)>,
    images: Vec<(String, Arc<image::RgbaImage>)>,
    bytes: usize,
    image_bytes: usize,
}
static CACHE: Mutex<Cache> = Mutex::new(Cache {
    baked: Vec::new(),
    images: Vec::new(),
    bytes: 0,
    image_bytes: 0,
});
static LAYER_HASHES: Mutex<Vec<(usize, std::sync::Weak<image::RgbaImage>, u64)>> =
    Mutex::new(Vec::new());
fn layer_hash(img: &Arc<image::RgbaImage>) -> u64 {
    let ptr = Arc::as_ptr(img) as usize;
    {
        let mut cache = LAYER_HASHES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = cache.iter().position(|(p, _, _)| *p == ptr) {
            if let Some(alive) = cache[i].1.upgrade()
                && Arc::ptr_eq(&alive, img)
            {
                return cache[i].2;
            }
            cache.remove(i);
        }
    }
    let mut h = hash_u64(14695981039346656037, img.width() as u64);
    h = hash_u64(h, img.height() as u64);
    h = hash_bytes(h, img.as_raw());
    let mut cache = LAYER_HASHES.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(p, w, _)| *p != ptr && w.strong_count() > 0);
    cache.push((ptr, Arc::downgrade(img), h));
    while cache.len() > 16 {
        cache.remove(0);
    }
    h
}

fn load_image(
    raw: &str,
    maps: &BTreeMap<String, String>,
) -> Result<Option<Arc<image::RgbaImage>>, String> {
    let key = raw.trim();
    if key.is_empty() {
        return Ok(None);
    }
    let resolved = maps
        .get(raw)
        .or_else(|| maps.get(key))
        .ok_or_else(|| format!("material graph image '{raw}': texture must be relinked"))?;
    let path = Path::new(resolved);
    let meta = path
        .metadata()
        .map_err(|e| format!("material graph image '{raw}': {e}"))?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64);
    let ck = format!("{resolved}\0{}\0{stamp}", meta.len());
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, img)) = cache.images.iter().find(|(k, _)| *k == ck) {
            return Ok(Some(img.clone()));
        }
    }
    let bytes =
        super::assets::read(path).map_err(|e| format!("material graph image '{raw}': {e}"))?;
    let img = super::decode(&bytes).map_err(|e| format!("material graph image '{raw}': {e}"))?;
    {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.images.retain(|(k, _)| *k != ck);
        cache.image_bytes += img.len();
        cache.images.push((ck, img.clone()));
        while cache.images.len() > 16 || (cache.image_bytes > (64 << 20) && cache.images.len() > 1)
        {
            let (_, old) = cache.images.remove(0);
            cache.image_bytes = cache.image_bytes.saturating_sub(old.len());
        }
    }
    Ok(Some(img))
}

fn image_token(raw: &str, maps: &BTreeMap<String, String>) -> String {
    let key = raw.trim();
    let Some(resolved) = maps.get(raw).or_else(|| maps.get(key)) else {
        return format!("{raw}:missing");
    };
    match Path::new(resolved).metadata() {
        Ok(m) => {
            let stamp = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64);
            format!("{raw}:{resolved}:{}:{stamp}", m.len())
        }
        Err(_) => format!("{raw}:{resolved}:missing"),
    }
}

fn bake(
    g: &Graph,
    local: u64,
    duration: u64,
    maps: &BTreeMap<String, String>,
    fps: f32,
    layers: &BTreeMap<u64, Arc<image::RgbaImage>>,
) -> Result<Arc<Baked>, String> {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        30.0
    };
    let reach = reachable(g);
    let mut time_node: Option<i32> = None;
    let mut wire_node: Option<i32> = None;
    let mut raw_paths = Vec::new();
    let mut layer_indices = Vec::new();
    for &id in &reach {
        if let Some(n) = g.node(id) {
            if n.kind == 13 && time_node.map_or(true, |t| id < t) {
                time_node = Some(id);
            }
            if n.kind == 17 && wire_node.map_or(true, |t| id < t) {
                wire_node = Some(id);
            }
            if n.kind == 20 {
                let p = n.s("FilePath", "");
                if !p.trim().is_empty() {
                    raw_paths.push(p);
                }
            }
            if n.kind == 27 {
                layer_indices.push(layer_index(n));
            }
        }
    }
    raw_paths.sort();
    raw_paths.dedup();
    layer_indices.sort_unstable();
    layer_indices.dedup();
    let mut images = HashMap::with_capacity(raw_paths.len());
    for raw in &raw_paths {
        images.insert(raw.clone(), load_image(raw, maps)?);
    }
    let mut source_token = String::new();
    for raw in &raw_paths {
        source_token.push_str(&image_token(raw, maps));
        source_token.push('\n');
    }
    for &idx in &layer_indices {
        match layers.get(&idx) {
            Some(img) => source_token.push_str(&format!("layer:{idx}:{:x}\n", layer_hash(img))),
            None => source_token.push_str(&format!("layer:{idx}:missing\n")),
        }
    }
    let (frame, res, time_key) = if let Some(tid) = time_node {
        let t = g.node(tid).unwrap();
        let target = match t
            .s("UpdateFps", "15 fps")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "30 fps" => 30.0,
            "15 fps" => 15.0,
            "12 fps" => 12.0,
            "8 fps" => 8.0,
            _ => fps,
        };
        let step = if target < fps {
            ((fps / target).round() as u64).max(1)
        } else {
            1
        };
        let q = (local / step) * step;
        let res = if t.b("AnimDraftRes", true) {
            g.res.min(256)
        } else {
            g.res
        };
        let key = hash_u64(
            hash_u64(q << 20, (duration & 0x3ff) << 10),
            fps.to_bits() as u64,
        ) ^ step;
        (q, res, key)
    } else {
        (local, g.res, 0)
    };
    let mut cache_key = hash_u64(graph_hash(g), res as u64);
    cache_key = hash_u64(cache_key, time_key);
    cache_key = hash_bytes(cache_key, source_token.as_bytes());
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, b)) = cache.baked.iter().find(|(k, _)| *k == cache_key) {
            return Ok(b.clone());
        }
    }
    let time = EvalTime {
        frame: frame as f32,
        seconds: frame as f32 / fps,
        progress: if duration > 1 {
            (frame as f32 / (duration - 1) as f32).clamp(0.0, 1.0)
        } else {
            0.0
        },
    };
    let mut ctx = Eval {
        g,
        images: &images,
        layers,
        time,
        res,
        wire: 0.0,
        cache: HashMap::new(),
        stack: Vec::new(),
    };
    let center = ctx.surface(g.out, "Surface", 0.5, 0.5);
    let spatial = analyze_spatial(g);
    let mut wire_color = [1.0, 1.0, 1.0, 1.0];
    let mut wire_emission = [0.0; 4];
    let mut wire_width = 0.0;
    if let Some(wid) = wire_node {
        let wn = g.node(wid).unwrap();
        let size = wn.f("Size", 1.5);
        let size = if size.is_finite() {
            size.clamp(0.01, 20.0)
        } else {
            1.5
        };
        wire_width = if wn.b("PixelSize", true) { size } else { -size };
        ctx.wire = 1.0;
        ctx.cache.clear();
        let sw = ctx.surface(g.out, "Surface", 0.5, 0.5);
        ctx.wire = 0.0;
        ctx.cache.clear();
        let b = linear3([sw.base[0], sw.base[1], sw.base[2]]);
        wire_color = [b[0], b[1], b[2], 1.0];
        let e = sw.emission_linear;
        let mx = e[0].max(e[1]).max(e[2]).max(0.0);
        if mx > 1e-5 {
            wire_emission = [e[0] / mx, e[1] / mx, e[2] / mx, mx];
        }
    }
    let need_base = spatial.color || spatial.alpha;
    let need_orm = spatial.rough || spatial.metal;
    let need_glow = spatial.emission || spatial.trans;
    let need_bake = need_base || need_orm || spatial.normal || need_glow;
    let mut base_buf = need_base.then(|| vec![0u8; (res * res * 4) as usize]);
    let mut norm_buf = spatial.normal.then(|| vec![0u8; (res * res * 4) as usize]);
    let mut rough_buf = need_orm.then(|| vec![0u8; (res * res * 4) as usize]);
    let mut glow_buf = need_glow.then(|| vec![0u8; (res * res * 4) as usize]);
    let mut em_lin: Vec<[f32; 3]> = if spatial.emission {
        vec![[0.0; 3]; (res * res) as usize]
    } else {
        Vec::new()
    };
    let mut em_max = 0.0f32;
    if need_bake {
        let r = res as usize;
        for y in 0..r {
            let v = (y as f32 + 0.5) / res as f32;
            for x in 0..r {
                let u = (x as f32 + 0.5) / res as f32;
                ctx.cache.clear();
                let s = ctx.surface(g.out, "Surface", u, v);
                let pidx = y * r + x;
                let idx = pidx * 4;
                if let Some(buf) = &mut base_buf {
                    buf[idx] = to_byte(s.base[0]);
                    buf[idx + 1] = to_byte(s.base[1]);
                    buf[idx + 2] = to_byte(s.base[2]);
                    buf[idx + 3] = to_byte(s.alpha);
                }
                if let Some(buf) = &mut norm_buf {
                    let n = if s.has_normal {
                        safe_norm(s.normal, [0.0, 0.0, 1.0])
                    } else {
                        [0.0, 0.0, 1.0]
                    };
                    buf[idx] = to_byte(n[0] * 0.5 + 0.5);
                    buf[idx + 1] = to_byte(n[1] * 0.5 + 0.5);
                    buf[idx + 2] = to_byte(n[2] * 0.5 + 0.5);
                    buf[idx + 3] = 255;
                }
                if let Some(buf) = &mut rough_buf {
                    buf[idx] = to_byte(s.roughness.clamp(0.04, 1.0));
                    buf[idx + 1] = to_byte(s.metallic.clamp(0.0, 1.0));
                    buf[idx + 2] = 255;
                    buf[idx + 3] = 255;
                }
                if spatial.emission {
                    let e = [
                        s.emission_linear[0].max(0.0),
                        s.emission_linear[1].max(0.0),
                        s.emission_linear[2].max(0.0),
                    ];
                    em_lin[pidx] = e;
                    em_max = em_max.max(e[0]).max(e[1]).max(e[2]);
                }
                if let Some(buf) = &mut glow_buf {
                    buf[idx + 3] = if spatial.trans {
                        to_byte(s.transmission.clamp(0.0, 1.0))
                    } else {
                        255
                    };
                }
            }
        }
    }
    if let Some(buf) = &mut glow_buf
        && spatial.emission
        && em_max > 1e-5
    {
        let inv = 1.0 / em_max;
        for (pidx, e) in em_lin.iter().enumerate() {
            let idx = pidx * 4;
            buf[idx] = to_byte(e[0] * inv);
            buf[idx + 1] = to_byte(e[1] * inv);
            buf[idx + 2] = to_byte(e[2] * inv);
        }
    }
    let glow = glow_buf.and_then(|b| image::RgbaImage::from_raw(res, res, b).map(Arc::new));
    let base = base_buf.and_then(|b| image::RgbaImage::from_raw(res, res, b).map(Arc::new));
    let normal = if let Some(b) = norm_buf {
        image::RgbaImage::from_raw(res, res, b).map(Arc::new)
    } else if center.has_normal {
        let n = safe_norm(center.normal, [0.0, 0.0, 1.0]);
        let px = [
            to_byte(n[0] * 0.5 + 0.5),
            to_byte(n[1] * 0.5 + 0.5),
            to_byte(n[2] * 0.5 + 0.5),
            255,
        ];
        Some(Arc::new(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba(px),
        )))
    } else {
        None
    };
    let rough = rough_buf.and_then(|b| image::RgbaImage::from_raw(res, res, b).map(Arc::new));
    let mut surface = center;
    if base.is_some() {
        surface.base = [1.0; 4];
    }
    if rough.is_some() {
        surface.roughness = 1.0;
    }
    let emission = if spatial.emission {
        if em_max > 1e-5 {
            [1.0, 1.0, 1.0, em_max]
        } else {
            [0.0; 4]
        }
    } else {
        let mx = surface.emission[0]
            .max(surface.emission[1])
            .max(surface.emission[2])
            .max(0.0);
        if mx > 1e-5 {
            [
                surface.emission[0] / mx,
                surface.emission[1] / mx,
                surface.emission[2] / mx,
                mx,
            ]
        } else {
            [0.0; 4]
        }
    };
    let transmission = if spatial.trans {
        1.0
    } else {
        surface.transmission
    };
    let glow_flags = [spatial.emission, spatial.trans];
    let bytes = base.as_ref().map_or(0, |i| i.len())
        + normal.as_ref().map_or(0, |i| i.len())
        + rough.as_ref().map_or(0, |i| i.len())
        + glow.as_ref().map_or(0, |i| i.len());
    let baked = Arc::new(Baked {
        surface,
        base,
        normal,
        rough,
        glow,
        glow_flags,
        emission,
        transmission,
        wire_color,
        wire_emission,
        wire_width,
        bytes,
    });
    {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.baked.retain(|(k, _)| *k != cache_key);
        cache.bytes += baked.bytes;
        cache.baked.push((cache_key, baked.clone()));
        while cache.baked.len() > 16 || (cache.bytes > (64 << 20) && cache.baked.len() > 1) {
            let (_, old) = cache.baked.remove(0);
            cache.bytes = cache.bytes.saturating_sub(old.bytes);
        }
    }
    Ok(baked)
}

fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u8
}
fn uniform_vertex_color(mesh: &Mesh) -> Option<[f32; 4]> {
    let first = mesh.first()?;
    let c = [first[6], first[7], first[8], first[9]];
    for v in mesh.iter().skip(1) {
        for i in 0..4 {
            if (v[6 + i] - c[i]).abs() > 1e-4 {
                return None;
            }
        }
    }
    Some(c)
}
fn color_close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-3)
}
fn apply_base(d: &mut Draw, desired: [f32; 4]) {
    let old = d.params[3];
    if let Some(vc) = uniform_vertex_color(&d.mesh)
        && vc.iter().all(|c| c.abs() > 1e-4)
    {
        for i in 0..4 {
            d.params[3][i] = old[i] * desired[i] / vc[i];
        }
        return;
    }
    for i in 0..4 {
        d.params[3][i] = old[i] * desired[i];
    }
    let mut mesh = (*d.mesh).clone();
    for v in &mut mesh {
        v[6] = 1.0;
        v[7] = 1.0;
        v[8] = 1.0;
        v[9] = 1.0;
    }
    d.mesh = Arc::new(mesh);
}
fn apply_baked(d: &mut Draw, baked: &Baked) {
    let s = &baked.surface;
    let mut extra = d.extra.clone();
    extra.emission = baked.emission;
    extra.coat = [s.coat_w, baked.transmission, s.ior, s.sheen_w];
    extra.skin = [s.sss_col[0], s.sss_col[1], s.sss_col[2], s.sss_w];
    extra.brush = [s.anisotropic, s.aniso_rot, 1.0, 1.0];
    extra.maps = [baked.normal.clone(), baked.rough.clone()];
    extra.glow = baked.glow.clone();
    extra.glow_flags = baked.glow_flags;
    extra.wire_color = baked.wire_color;
    extra.wire_emission = baked.wire_emission;
    extra.wire_width = baked.wire_width;
    d.material[0] = s.metallic.clamp(0.0, 1.0);
    d.material[1] = if baked.rough.is_some() {
        1.0
    } else {
        s.roughness.clamp(0.04, 1.0)
    };
    let desired = if baked.base.is_some() {
        [1.0; 4]
    } else {
        [
            s.base[0].clamp(0.0, 1.0),
            s.base[1].clamp(0.0, 1.0),
            s.base[2].clamp(0.0, 1.0),
            s.alpha.clamp(0.0, 1.0),
        ]
    };
    if let Some(base) = &baked.base {
        d.texture = Some(base.clone());
    }
    apply_base(d, desired);
    d.extra = extra;
}
fn apply_graph(
    draws: &mut [Draw],
    g: &Graph,
    local: u64,
    duration: u64,
    maps: &BTreeMap<String, String>,
    fps: f32,
    layers: &BTreeMap<u64, Arc<image::RgbaImage>>,
) -> Result<(), String> {
    let baked = bake(g, local, duration, maps, fps, layers)?;
    for d in draws {
        apply_baked(d, &baked);
    }
    Ok(())
}
fn direct_graph(p: &Value) -> Result<Option<Graph>, String> {
    if !p.is_object() {
        return Ok(None);
    }
    if field(p, &["Nodes", "nodes"]).is_some() {
        return parse_graph(p);
    }
    for key in [
        "NodeGraph",
        "MaterialNodeGraph",
        "MaterialNodeGraphJson",
        "ShaderGraph",
        "MaterialGraph",
    ] {
        if let Some(v) = field(p, &[key]) {
            return parse_graph(v);
        }
    }
    Ok(None)
}

struct EmbMaterial {
    color: [f32; 4],
    graph: Option<Graph>,
}
fn embedded_materials(p: &Value) -> Result<Option<(Vec<EmbMaterial>, Value)>, String> {
    let Some(raw) = p
        .get("EmbeddedMeshData")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        return Ok(None);
    };
    let plain = raw.strip_prefix('\u{feff}').unwrap_or(raw).trim();
    let plain = plain.strip_prefix("IMSH1:").map(str::trim).unwrap_or(plain);
    if (plain.starts_with('{') || plain.starts_with('['))
        && !plain.contains("\"ng\"")
        && !plain.contains("'ng'")
    {
        return Ok(None);
    }
    let text = super::model::embedded_text(raw)?;
    if !text.contains("\"ng\"") && !text.contains("'ng'") {
        return Ok(None);
    }
    let dto: Value =
        serde_json::from_str(&text).map_err(|e| format!("EmbeddedMeshData JSON: {e}"))?;
    let Some(obj) = dto.as_object() else {
        return Ok(None);
    };
    let mut mats = Vec::new();
    if let Some(arr) = obj.get("m").and_then(Value::as_array) {
        if arr.len() > 4096 {
            return Err("EmbeddedMeshData materials exceed size limit".into());
        }
        for entry in arr {
            let mut color = [1.0; 4];
            if let Some(bc) = entry
                .get("bc")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 4)
            {
                for (slot, v) in color.iter_mut().zip(bc) {
                    if let Some(n) = num(v) {
                        *slot = n.clamp(0.0, 1.0);
                    }
                }
            }
            let graph = match field(entry, &["ng"]) {
                Some(v) if !v.is_null() => parse_graph(v)?,
                _ => None,
            };
            mats.push(EmbMaterial { color, graph });
        }
    } else {
        mats.push(EmbMaterial {
            color: [1.0; 4],
            graph: None,
        });
    }
    if mats.iter().all(|m| m.graph.is_none()) {
        return Ok(None);
    }
    Ok(Some((mats, dto)))
}
fn float_arr(v: Option<&Value>) -> Vec<f32> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(|x| num(x).unwrap_or(0.0)).collect())
        .unwrap_or_default()
}
fn embedded_geometry(dto: &Value, mat_count: usize) -> Option<(Vec<[f32; 2]>, Vec<usize>)> {
    let obj = dto.as_object()?;
    let p = float_arr(obj.get("p"));
    if p.len() % 3 != 0 {
        return None;
    }
    let vcount = p.len() / 3;
    let u = float_arr(obj.get("u"));
    let faces = obj.get("f").and_then(Value::as_array)?;
    let fm = obj.get("fm").and_then(Value::as_array);
    let fu = obj.get("fu").and_then(Value::as_array);
    let (mut uvs, mut tris) = (Vec::new(), Vec::new());
    for (fi, face) in faces.iter().enumerate() {
        let Some(corners) = face.as_array() else {
            continue;
        };
        if corners.len() < 3 {
            continue;
        }
        let mut idx = Vec::with_capacity(corners.len());
        let mut valid = true;
        for v in corners {
            let Some(i) = int_val(v).and_then(|i| usize::try_from(i).ok()) else {
                valid = false;
                break;
            };
            if i >= vcount {
                valid = false;
                break;
            }
            idx.push(i);
        }
        if !valid {
            continue;
        }
        let mat = fm
            .and_then(|a| a.get(fi))
            .and_then(int_val)
            .unwrap_or(0)
            .clamp(0, mat_count.max(1) as i64 - 1) as usize;
        let face_uv = fu.and_then(|a| a.get(fi)).and_then(Value::as_array);
        let uv_at = |k: usize, vi: usize| -> [f32; 2] {
            if let Some(arr) = face_uv
                && k * 2 + 1 < arr.len()
            {
                return [
                    num(&arr[k * 2]).unwrap_or(0.0),
                    num(&arr[k * 2 + 1]).unwrap_or(0.0),
                ];
            }
            if vi * 2 + 1 < u.len() {
                return [u[vi * 2], u[vi * 2 + 1]];
            }
            [0.0, 0.0]
        };
        for i in 1..idx.len() - 1 {
            tris.push(mat);
            for (k, vi) in [(0usize, idx[0]), (i, idx[i]), (i + 1, idx[i + 1])] {
                uvs.push(uv_at(k, vi));
            }
        }
    }
    if tris.is_empty() {
        None
    } else {
        Some((uvs, tris))
    }
}

fn embedded_used_materials(dto: &Value, mat_count: usize) -> HashSet<usize> {
    let mut used = HashSet::new();
    let Some(faces) = dto.get("f").and_then(Value::as_array) else {
        return used;
    };
    if mat_count == 0 {
        return used;
    }
    let fm = dto.get("fm").and_then(Value::as_array);
    for (fi, face) in faces.iter().enumerate() {
        let Some(corners) = face.as_array() else {
            continue;
        };
        if corners.len() < 3 {
            continue;
        }
        let mat = fm
            .and_then(|a| a.get(fi))
            .and_then(int_val)
            .unwrap_or(0)
            .clamp(0, mat_count as i64 - 1) as usize;
        used.insert(mat);
    }
    used
}

/// Collect the zero-based layer indices referenced by material node graphs in
/// `p`. Shapes without a graph contribute nothing, so large embedded geometry
/// is only decoded when it can contain a graph; results are bounded by the
/// node and material limits (`MAX_NODES`, `MAX_LAYER`).
pub(super) fn layers(p: &Value, needed: &mut BTreeSet<u64>) -> Result<(), String> {
    fn collect(g: &Graph, needed: &mut BTreeSet<u64>) {
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        if let Some(l) = g.link(g.out, "Surface") {
            queue.push_back(l.from);
        }
        while let Some(id) = queue.pop_front() {
            if !visited.insert(id) {
                continue;
            }
            let Some(n) = g.node(id) else { continue };
            if n.kind == 27 {
                needed.insert(layer_index(n));
            }
            if let Some(links) = g.inputs.get(&id) {
                for l in links {
                    queue.push_back(l.from);
                }
            }
        }
    }
    if let Some(g) = direct_graph(p)? {
        collect(&g, needed);
        return Ok(());
    }
    let Some((mats, dto)) = embedded_materials(p)? else {
        return Ok(());
    };
    let used = embedded_used_materials(&dto, mats.len());
    for &i in &used {
        if let Some(g) = mats.get(i).and_then(|m| m.graph.as_ref()) {
            collect(g, needed);
        }
    }
    Ok(())
}

/// Apply material node graphs carried by a whole shape or effect.
///
/// Shape graphs live in `EmbeddedMeshData` JSON material `m[i].ng`; effect /
/// direct graphs may be under `NodeGraph`, `MaterialNodeGraph`,
/// `MaterialNodeGraphJson`, `ShaderGraph`, `MaterialGraph`, or the object
/// itself. Missing graphs return `Ok(())` without touching draws. `fps` is the
/// project/clip frame rate used by `TimeInfo` and its `UpdateFps` quantization.
/// `layers` holds the rendered target-layer images indexed from zero.
pub(super) fn apply(
    draws: &mut [Draw],
    p: &Value,
    local: u64,
    duration: u64,
    maps: &BTreeMap<String, String>,
    fps: f32,
    layers: &BTreeMap<u64, Arc<image::RgbaImage>>,
) -> Result<(), String> {
    if draws.is_empty() {
        return Ok(());
    }
    if let Some(g) = direct_graph(p)? {
        return apply_graph(draws, &g, local, duration, maps, fps, layers);
    }
    let Some((mats, dto)) = embedded_materials(p)? else {
        return Ok(());
    };
    let geo = embedded_geometry(&dto, mats.len());
    let used: HashSet<usize> = geo
        .as_ref()
        .map(|(_, tris)| tris.iter().copied().collect())
        .unwrap_or_default();
    if used.is_empty() {
        return Ok(());
    }
    if !used
        .iter()
        .any(|&i| mats.get(i).and_then(|m| m.graph.as_ref()).is_some())
    {
        return Ok(());
    }
    if draws.len() == 1 {
        let uv = geo
            .as_ref()
            .and_then(|(uvs, _)| (uvs.len() == draws[0].mesh.len()).then(|| uvs.clone()));
        let idx = if used.len() == 1 {
            *used.iter().next().unwrap()
        } else if let Some(vc) = uniform_vertex_color(&draws[0].mesh) {
            let matches: Vec<usize> = used
                .iter()
                .copied()
                .filter(|&i| {
                    mats.get(i)
                        .is_some_and(|m| m.graph.is_some() && color_close(m.color, vc))
                })
                .collect();
            if matches.len() == 1 {
                matches[0]
            } else {
                let mut fp = None;
                let mut same = true;
                for &i in &used {
                    match mats.get(i).and_then(|m| m.graph.as_ref()) {
                        Some(g) => {
                            let h = graph_hash(g);
                            if fp.is_some_and(|p| p != h) {
                                same = false;
                            }
                            fp = Some(h);
                        }
                        None => same = false,
                    }
                }
                if same && fp.is_some() {
                    *used.iter().next().unwrap()
                } else {
                    return Err("material graph: embedded mesh uses multiple material node graphs; split materials into separate parts".into());
                }
            }
        } else {
            return Err("material graph: embedded mesh uses multiple material node graphs; split materials into separate parts".into());
        };
        if let Some(uv) = uv {
            draws[0].uv = Arc::new(uv);
        }
        if let Some(g) = mats.get(idx).and_then(|m| m.graph.as_ref()) {
            apply_graph(draws, g, local, duration, maps, fps, layers)?;
        }
        return Ok(());
    }
    let total = draws.len();
    let mat_count = mats.len();
    for (i, d) in draws.iter_mut().enumerate() {
        let idx = if let Some(vc) = uniform_vertex_color(&d.mesh) {
            let matches: Vec<usize> = (0..mat_count)
                .filter(|&j| mats[j].graph.is_some() && color_close(mats[j].color, vc))
                .collect();
            if matches.len() == 1 {
                Some(matches[0])
            } else if total == mat_count {
                Some(i)
            } else {
                None
            }
        } else if total == mat_count {
            Some(i)
        } else if used.len() == 1 {
            used.iter().next().copied()
        } else {
            None
        };
        let Some(idx) = idx else {
            return Err("material graph: cannot map embedded material node graphs to draws".into());
        };
        if let Some(g) = mats.get(idx).and_then(|m| m.graph.as_ref()) {
            let baked = bake(g, local, duration, maps, fps, layers)?;
            apply_baked(d, &baked);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;

    fn draw(mesh: Mesh, uv: Vec<[f32; 2]>) -> Draw {
        let mut d = Draw {
            name: Default::default(),
            extra: Extra::default(),
            mesh: Arc::new(mesh),
            uv: Arc::new(uv),
            texture: None,
            material: [0.0; 4],
            params: [[0.0; 4]; 5],
        };
        d.params[3] = [1.0; 4];
        d
    }
    fn vert(color: [f32; 4]) -> [f32; 10] {
        [
            0.0, 0.0, 0.0, 0.0, 0.0, 1.0, color[0], color[1], color[2], color[3],
        ]
    }
    fn tri(color: [f32; 4]) -> Mesh {
        vec![vert(color), vert(color), vert(color)]
    }
    fn graph(nodes: Value, links: Value) -> Value {
        json!({"NodeGraph": {"BakeResolution": 64, "Nodes": nodes, "Links": links}})
    }
    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }
    fn run(
        draws: &mut [Draw],
        p: &Value,
        local: u64,
        duration: u64,
        maps: &BTreeMap<String, String>,
        fps: f32,
    ) -> Result<(), String> {
        apply(draws, p, local, duration, maps, fps, &BTreeMap::new())
    }

    #[test]
    fn scalar_principled_dispatches_material_extra() {
        let p = graph(
            json!([
                {"Id": 1, "Type": 1,
                 "ColorParams": {"BaseColor": [0.8, 0.2, 0.1, 1.0], "EmissionColor": [0.1, 0.2, 0.3, 1.0],
                                 "SubsurfaceColor": [1.0, 0.5, 0.25, 1.0]},
                 "FloatParams": {"Metallic": 0.25, "Roughness": 0.35, "Ior": 1.45, "Transmission": 0.1,
                                 "EmissionStrength": 2.0, "CoatWeight": 0.5, "SheenWeight": 0.2,
                                 "SubsurfaceWeight": 0.3, "Anisotropic": 0.4, "AnisotropicRotation": 0.5}},
                {"Id": 2, "Type": 0}
            ]),
            json!([{"FromNodeId": 1, "FromSocket": "BSDF", "ToNodeId": 2, "ToSocket": "Surface"}]),
        );
        let maps = BTreeMap::new();
        let mut one = [draw(tri([1.0; 4]), vec![])];
        run(&mut one, &p, 0, 10, &maps, 30.0).unwrap();
        let d = &one[0];
        assert!(close(d.material[0], 0.25) && close(d.material[1], 0.35));
        assert!(close(d.extra.coat[0], 0.5) && close(d.extra.coat[1], 0.1));
        assert!(close(d.extra.coat[2], 1.45) && close(d.extra.coat[3], 0.2));
        assert!(
            close(d.extra.skin[0], 1.0)
                && close(d.extra.skin[1], 0.5)
                && close(d.extra.skin[2], 0.25)
                && close(d.extra.skin[3], 0.3)
        );
        assert!(close(d.extra.brush[0], 0.4) && close(d.extra.brush[1], 0.5));
        assert!(close(d.extra.emission[0], 1.0 / 3.0) && close(d.extra.emission[1], 2.0 / 3.0));
        assert!(close(d.extra.emission[2], 1.0) && close(d.extra.emission[3], 0.6));
        assert!(
            close(d.params[3][0], 0.8) && close(d.params[3][1], 0.2) && close(d.params[3][2], 0.1)
        );

        // A uniform embedded material colour is replaced, not multiplied twice.
        let mut colored = [draw(tri([0.8, 0.2, 0.1, 1.0]), vec![])];
        run(&mut colored, &p, 0, 10, &maps, 30.0).unwrap();
        assert!(close(colored[0].params[3][0], 1.0) && close(colored[0].params[3][1], 1.0));
    }

    #[test]
    fn bakes_procedural_color_normal_and_roughness_textures_with_cache() {
        let p = graph(
            json!([
                {"Id": 1, "Type": 21, "FloatParams": {"Scale": 6.0, "Detail": 3.0, "Roughness": 0.5}},
                {"Id": 2, "Type": 31, "RampStops": [
                    {"Position": 0.0, "Color": [0.0, 0.0, 0.0, 1.0]},
                    {"Position": 1.0, "Color": [1.0, 0.5, 0.2, 1.0]}
                ]},
                {"Id": 3, "Type": 41, "FloatParams": {"Strength": 1.0, "Distance": 0.25}},
                {"Id": 4, "Type": 1, "FloatParams": {"Roughness": 0.5}},
                {"Id": 5, "Type": 0}
            ]),
            json!([
                {"FromNodeId": 1, "FromSocket": "Fac", "ToNodeId": 2, "ToSocket": "Fac"},
                {"FromNodeId": 2, "FromSocket": "Color", "ToNodeId": 4, "ToSocket": "BaseColor"},
                {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 3, "ToSocket": "Height"},
                {"FromNodeId": 3, "FromSocket": "Normal", "ToNodeId": 4, "ToSocket": "Normal"},
                {"FromNodeId": 1, "FromSocket": "Fac", "ToNodeId": 4, "ToSocket": "Roughness"},
                {"FromNodeId": 4, "FromSocket": "BSDF", "ToNodeId": 5, "ToSocket": "Surface"}
            ]),
        );
        let maps = BTreeMap::new();
        let mut one = [draw(
            tri([1.0; 4]),
            vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        )];
        run(&mut one, &p, 0, 10, &maps, 30.0).unwrap();
        let a = &one[0];
        let base = a.texture.as_ref().expect("baked base colour");
        let normal = a.extra.maps[0].as_ref().expect("baked normal");
        let rough = a.extra.maps[1].as_ref().expect("baked roughness");
        assert_eq!((base.width(), base.height()), (64, 64));
        assert_eq!((normal.width(), normal.height()), (64, 64));
        assert_eq!((rough.width(), rough.height()), (64, 64));
        assert!(close(a.material[1], 1.0), "roughness map drives scalar");
        let mut colors = HashSet::new();
        let mut reds = HashSet::new();
        for (x, y) in [(0, 0), (17, 9), (32, 32), (63, 63)] {
            let px = base.get_pixel(x, y);
            colors.insert(px.0);
            reds.insert(rough.get_pixel(x, y).0[0]);
            assert_eq!(normal.get_pixel(x, y).0[3], 255);
        }
        assert!(
            colors.len() > 1 && reds.len() > 1,
            "procedural textures vary spatially"
        );
        let mut two = [draw(
            tri([1.0; 4]),
            vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        )];
        run(&mut two, &p, 0, 10, &maps, 30.0).unwrap();
        assert!(Arc::ptr_eq(
            a.texture.as_ref().unwrap(),
            two[0].texture.as_ref().unwrap()
        ));
    }

    #[test]
    fn image_texture_uses_maps_and_missing_map_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tex.png");
        let mut img = image::RgbaImage::new(2, 2);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
        img.put_pixel(0, 1, image::Rgba([0, 0, 255, 255]));
        img.put_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        img.save(&path).unwrap();
        let p = graph(
            json!([
                {"Id": 1, "Type": 20, "StringParams": {"FilePath": "tex.png"}},
                {"Id": 2, "Type": 1},
                {"Id": 3, "Type": 0}
            ]),
            json!([
                {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 2, "ToSocket": "BaseColor"},
                {"FromNodeId": 2, "FromSocket": "BSDF", "ToNodeId": 3, "ToSocket": "Surface"}
            ]),
        );
        let mut maps = BTreeMap::new();
        maps.insert("tex.png".to_owned(), path.to_string_lossy().into_owned());
        let mut one = [draw(tri([1.0; 4]), vec![])];
        run(&mut one, &p, 0, 10, &maps, 30.0).unwrap();
        let tex = one[0].texture.as_ref().expect("baked image colour");
        let px = tex.get_pixel(0, 0).0;
        assert!(
            px[0] > 230 && px[1] < 30 && px[2] < 30,
            "top-left is red, got {px:?}"
        );

        let mut untouched = [draw(tri([1.0; 4]), vec![])];
        let err = run(&mut untouched, &p, 0, 10, &BTreeMap::new(), 30.0).unwrap_err();
        assert!(err.contains("relinked"), "{err}");
    }

    #[test]
    fn embedded_material_graph_recovers_uvs_and_dispatches() {
        let ng = json!({
            "BakeResolution": 64,
            "Nodes": [
                {"Id": 1, "Type": 1, "FloatParams": {"Metallic": 0.3}, "ColorParams": {"BaseColor": [0.2, 0.4, 0.6, 1.0]}},
                {"Id": 2, "Type": 0}
            ],
            "Links": [{"FromNodeId": 1, "FromSocket": "BSDF", "ToNodeId": 2, "ToSocket": "Surface"}]
        });
        let dto = json!({
            "p": [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            "u": [0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
            "m": [{"n": "M", "bc": [1.0, 1.0, 1.0, 1.0], "ng": ng}],
            "f": [[0, 1, 2]],
            "fm": [0],
            "fu": [[0.1, 0.2, 0.9, 0.2, 0.1, 0.8]]
        });
        let data = format!("IMSH1:{}", dto);
        let mesh = super::super::model::embedded_parts(&data)
            .unwrap()
            .remove(0)
            .mesh;
        let p = json!({"EmbeddedMeshData": data});
        let mut one = [draw(mesh, vec![])];
        run(&mut one, &p, 0, 10, &BTreeMap::new(), 30.0).unwrap();
        let d = &one[0];
        assert_eq!(d.uv.len(), 3);
        assert!((d.uv[0][0] - 0.1).abs() < 1e-6 && (d.uv[2][1] - 0.8).abs() < 1e-6);
        assert!(close(d.material[0], 0.3));
        assert!(
            close(d.params[3][0], 0.2) && close(d.params[3][1], 0.4) && close(d.params[3][2], 0.6)
        );
    }

    #[test]
    fn time_info_uses_actual_fps() {
        let p = graph(
            json!([
                {"Id": 1, "Type": 13, "StringParams": {"UpdateFps": "60 fps"}},
                {"Id": 2, "Type": 1},
                {"Id": 3, "Type": 0}
            ]),
            json!([
                {"FromNodeId": 1, "FromSocket": "Time", "ToNodeId": 2, "ToSocket": "BaseColor"},
                {"FromNodeId": 2, "FromSocket": "BSDF", "ToNodeId": 3, "ToSocket": "Surface"}
            ]),
        );
        let maps = BTreeMap::new();
        let mut a = [draw(tri([1.0; 4]), vec![])];
        run(&mut a, &p, 15, 120, &maps, 60.0).unwrap();
        let mut b = [draw(tri([1.0; 4]), vec![])];
        run(&mut b, &p, 15, 120, &maps, 30.0).unwrap();
        assert!(
            close(a[0].params[3][0], 0.25),
            "15 frames at 60 fps = 0.25s"
        );
        assert!(close(b[0].params[3][0], 0.5), "15 frames at 30 fps = 0.5s");
    }

    #[test]
    fn rejects_unsupported_malformed_and_oversized_graphs() {
        let maps = BTreeMap::new();
        let mut d = [draw(tri([1.0; 4]), vec![])];
        for (p, needle) in [
            (
                graph(
                    json!([{"Id": 1, "Type": 9999}, {"Id": 2, "Type": 0}]),
                    json!([]),
                ),
                "unsupported node type",
            ),
            (
                graph(
                    json!([{"Id": 1, "Type": 1}, {"Id": 2, "Type": 0}]),
                    json!([{"FromNodeId": 1, "FromSocket": "BSDF", "ToNodeId": 2, "ToSocket": "Surface"}, {"FromNodeId": 2, "FromSocket": "Surface", "ToNodeId": 1, "ToSocket": "BaseColor"}]),
                ),
                "cycle",
            ),
            (
                graph(
                    json!([{"Id": 1, "Type": 1}, {"Id": 2, "Type": 0}]),
                    json!([]),
                ),
                "Surface",
            ),
        ] {
            let err = run(&mut d, &p, 0, 10, &maps, 30.0).unwrap_err();
            assert!(err.contains(needle), "{err} should contain {needle}");
        }
        let many: Vec<Value> = (0..=MAX_NODES)
            .map(|i| json!({"Id": i, "Type": 1}))
            .collect();
        let err = run(&mut d, &graph(json!(many), json!([])), 0, 10, &maps, 30.0).unwrap_err();
        assert!(err.contains("exceeds 512"), "{err}");
        // Absence of a graph is a no-op.
        run(&mut d, &json!({"ShapeKind": 1}), 0, 10, &maps, 30.0).unwrap();
    }

    #[test]
    fn layer_texture_samples_zero_based_layers_and_refreshes_cache() {
        let p = graph(
            json!([
                {"Id": 1, "Type": 27, "FloatParams": {"Layer": 1.0}},
                {"Id": 2, "Type": 1},
                {"Id": 3, "Type": 0}
            ]),
            json!([
                {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 2, "ToSocket": "BaseColor"},
                {"FromNodeId": 2, "FromSocket": "BSDF", "ToNodeId": 3, "ToSocket": "Surface"}
            ]),
        );
        let mut needed = BTreeSet::new();
        layers(&p, &mut needed).unwrap();
        assert_eq!(needed.into_iter().collect::<Vec<_>>(), vec![1]);
        let mut needed = BTreeSet::new();
        layers(&json!({"ShapeKind": 1}), &mut needed).unwrap();
        assert!(needed.is_empty());

        let red = Arc::new(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([255, 0, 0, 255]),
        ));
        let green = Arc::new(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([0, 255, 0, 255]),
        ));
        let maps = BTreeMap::new();
        let mut layer_map = BTreeMap::new();
        layer_map.insert(1u64, red);
        let mut d = [draw(tri([1.0; 4]), vec![])];
        apply(&mut d, &p, 0, 10, &maps, 30.0, &layer_map).unwrap();
        let tex = d[0].texture.as_ref().expect("baked layer colour");
        assert_eq!(tex.get_pixel(0, 0).0, [255, 0, 0, 255]);

        layer_map.insert(1, green);
        apply(&mut d, &p, 0, 10, &maps, 30.0, &layer_map).unwrap();
        let tex = d[0].texture.as_ref().expect("refreshed layer colour");
        assert_eq!(
            tex.get_pixel(0, 0).0,
            [0, 255, 0, 255],
            "cache must key on layer pixels"
        );
    }

    #[test]
    fn bakes_spatial_emission_and_transmission_into_glow() {
        let p = graph(
            json!([
                {"Id": 1, "Type": 21, "FloatParams": {"Scale": 4.0}},
                {"Id": 2, "Type": 1, "FloatParams": {"EmissionStrength": 2.0}},
                {"Id": 3, "Type": 0}
            ]),
            json!([
                {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 2, "ToSocket": "EmissionColor"},
                {"FromNodeId": 1, "FromSocket": "Fac", "ToNodeId": 2, "ToSocket": "Transmission"},
                {"FromNodeId": 2, "FromSocket": "BSDF", "ToNodeId": 3, "ToSocket": "Surface"}
            ]),
        );
        let mut d = [draw(tri([1.0; 4]), vec![])];
        run(&mut d, &p, 0, 10, &BTreeMap::new(), 30.0).unwrap();
        let e = &d[0].extra;
        assert_eq!(e.glow_flags, [true, true]);
        let glow = e.glow.as_ref().expect("glow map");
        assert_eq!((glow.width(), glow.height()), (64, 64));
        assert!(close(e.emission[0], 1.0) && close(e.emission[1], 1.0));
        assert!(close(e.emission[2], 1.0) && e.emission[3] > 0.0);
        assert!(close(e.coat[1], 1.0));
        let first = glow.get_pixel(0, 0).0;
        let (mut rgb_vary, mut alpha_vary, mut peak) = (false, false, 0u8);
        for pixel in glow.pixels() {
            let px = pixel.0;
            rgb_vary |= px[..3] != first[..3];
            alpha_vary |= px[3] != first[3];
            peak = peak.max(px[0]).max(px[1]).max(px[2]);
        }
        assert!(rgb_vary, "emission map varies spatially");
        assert!(alpha_vary, "transmission map varies spatially");
        assert_eq!(peak, 255, "emission is normalised to the peak channel");
    }

    #[test]
    fn wireframe_populates_overlay_fields() {
        let p = graph(
            json!([
                {"Id": 1, "Type": 17, "FloatParams": {"Size": 2.0}},
                {"Id": 2, "Type": 30,
                 "ColorParams": {"A": [0.0, 0.0, 0.0, 1.0], "B": [0.1, 0.95, 0.65, 1.0]}},
                {"Id": 3, "Type": 1,
                 "ColorParams": {"BaseColor": [0.08, 0.09, 0.12, 1.0]},
                 "FloatParams": {"Roughness": 0.35, "EmissionStrength": 2.5}},
                {"Id": 4, "Type": 0}
            ]),
            json!([
                {"FromNodeId": 1, "FromSocket": "Fac", "ToNodeId": 2, "ToSocket": "Fac"},
                {"FromNodeId": 2, "FromSocket": "Color", "ToNodeId": 3, "ToSocket": "EmissionColor"},
                {"FromNodeId": 3, "FromSocket": "BSDF", "ToNodeId": 4, "ToSocket": "Surface"}
            ]),
        );
        let mut d = [draw(tri([1.0; 4]), vec![])];
        run(&mut d, &p, 0, 10, &BTreeMap::new(), 30.0).unwrap();
        let e = &d[0].extra;
        assert!(close(e.wire_width, 2.0));
        assert!(close(e.wire_color[3], 1.0));
        let expected_em = srgb_to_linear(0.95) * 2.5;
        assert!(
            close(e.wire_emission[3], expected_em),
            "{:?}",
            e.wire_emission
        );
        assert!(close(e.wire_emission[1], 1.0));
        assert!(e.wire_emission[0] < e.wire_emission[1]);
        assert_eq!(
            e.emission, [0.0; 4],
            "solid interior keeps the wire=0 surface"
        );

        let p = graph(
            json!([
                {"Id": 1, "Type": 17, "FloatParams": {"Size": 1.5}, "BoolParams": {"PixelSize": false}},
                {"Id": 2, "Type": 1},
                {"Id": 3, "Type": 0}
            ]),
            json!([
                {"FromNodeId": 1, "FromSocket": "Fac", "ToNodeId": 2, "ToSocket": "EmissionStrength"},
                {"FromNodeId": 2, "FromSocket": "BSDF", "ToNodeId": 3, "ToSocket": "Surface"}
            ]),
        );
        let mut d = [draw(tri([1.0; 4]), vec![])];
        run(&mut d, &p, 0, 10, &BTreeMap::new(), 30.0).unwrap();
        assert!(close(d[0].extra.wire_width, -1.5));
    }

    #[test]
    fn compressed_embedded_graphs_decode_and_collect_layers() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use flate2::{Compression, write::GzEncoder};
        use std::io::Write;
        let ng = json!({
            "BakeResolution": 64,
            "Nodes": [
                {"Id": 1, "Type": 27, "FloatParams": {"Layer": 2.0}},
                {"Id": 2, "Type": 1},
                {"Id": 3, "Type": 0}
            ],
            "Links": [
                {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 2, "ToSocket": "BaseColor"},
                {"FromNodeId": 2, "FromSocket": "BSDF", "ToNodeId": 3, "ToSocket": "Surface"}
            ]
        });
        let dto = json!({
            "p": [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            "u": [0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
            "m": [{"n": "M", "bc": [1.0, 1.0, 1.0, 1.0], "ng": ng}],
            "f": [[0, 1, 2]],
            "fm": [0],
            "fu": [[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]]
        });
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(dto.to_string().as_bytes()).unwrap();
        let data = format!("IMSH1:{}", STANDARD.encode(enc.finish().unwrap()));
        let p = json!({"EmbeddedMeshData": data});
        let mut needed = BTreeSet::new();
        layers(&p, &mut needed).unwrap();
        assert_eq!(needed.into_iter().collect::<Vec<_>>(), vec![2]);
        let mesh = super::super::model::embedded_parts(&data)
            .unwrap()
            .remove(0)
            .mesh;
        let blue = Arc::new(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([0, 0, 255, 255]),
        ));
        let mut layer_map = BTreeMap::new();
        layer_map.insert(2u64, blue);
        let mut d = [draw(mesh, vec![])];
        apply(&mut d, &p, 0, 10, &BTreeMap::new(), 30.0, &layer_map).unwrap();
        let tex = d[0].texture.as_ref().expect("compressed graph baked");
        assert_eq!(tex.get_pixel(0, 0).0, [0, 0, 255, 255]);
    }
}
