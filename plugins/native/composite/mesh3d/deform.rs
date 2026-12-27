//! Iyahon `D3DModifierVideoEffect`, `ModifierStackData` and
//! `D3DMeshDeformVideoEffect` (3D lattice FFD) applied to arbitrary mesh draws.
//!
//! Geometry is converted to a per-corner triangle mesh so attributes (UV,
//! vertex colour, normals) survive topology-changing modifiers. Lengths
//! (thickness, bevel width, displace strength, target offsets) are in the draw
//! mesh's local units, matching upstream's `EditableMesh` local space.
//!
//! Upstream references:
//! * `D3DEffect/Effects/D3DModifierVideoEffect.cs`
//! * `D3DEffect/Effects/D3DMeshDeformVideoEffect.cs`
//! * `D3DEffect/Modifiers/D3DModifierEntry.cs`
//! * `Viewport3D/Modifiers/MeshModifierEvaluator.cs`
//! * `D3DEffect/MeshDeform/Lattice3DSolver.cs`
//! * `Viewport3D/Modifiers/MeshBevelSolver.cs`, `MeshBooleanSolver.cs`

use super::*;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

const MAX_FACES: usize = 120_000;
const MAX_VERTS: usize = 150_000;
const MAX_MODIFIERS: usize = 64;
const SHRINKWRAP_BUDGET: usize = 1_000_000;
const CSG_BUDGET: usize = 200_000;
const IMAGE_CACHE_BYTES: usize = 64 << 20;

type V3 = [f32; 3];

#[derive(Clone, Copy, Default)]
struct Corner {
    p: V3,
    n: V3,
    c: [f32; 4],
    uv: [f32; 2],
}

#[derive(Clone, Copy)]
struct Tri {
    v: [Corner; 3],
    surface: usize,
}

/// Keeps the original `Draw` so new fields added to `Draw` are carried over
/// without naming them here.
#[derive(Clone)]
struct Surface {
    template: Draw,
}

#[derive(Clone)]
struct Mesh {
    tris: Vec<Tri>,
    surfaces: Vec<Surface>,
}

// ── small vector helpers ────────────────────────────────────────────────────

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len_sq(a: V3) -> f32 {
    dot(a, a)
}
fn norm(a: V3, fallback: V3) -> V3 {
    let l = len_sq(a);
    if l > 1e-10 {
        let inv = 1.0 / l.sqrt();
        mul(a, inv)
    } else {
        fallback
    }
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn lerp_v3(a: V3, b: V3, t: f32) -> V3 {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}
fn lerp_corner(a: &Corner, b: &Corner, t: f32) -> Corner {
    let mut c = Corner {
        p: lerp_v3(a.p, b.p, t),
        n: norm(lerp_v3(a.n, b.n, t), a.n),
        c: [
            lerp(a.c[0], b.c[0], t),
            lerp(a.c[1], b.c[1], t),
            lerp(a.c[2], b.c[2], t),
            lerp(a.c[3], b.c[3], t),
        ],
        uv: [lerp(a.uv[0], b.uv[0], t), lerp(a.uv[1], b.uv[1], t)],
    };
    if !c.p.iter().all(|v| v.is_finite()) {
        c.p = a.p;
    }
    c
}
fn pos_key(p: V3) -> (i64, i64, i64) {
    (
        (p[0] as f64 * 10000.0).round() as i64,
        (p[1] as f64 * 10000.0).round() as i64,
        (p[2] as f64 * 10000.0).round() as i64,
    )
}
fn face_normal(a: V3, b: V3, c: V3) -> V3 {
    norm(cross(sub(b, a), sub(c, a)), [0.0, 1.0, 0.0])
}
fn surface_offset(surface: usize, offset: i32, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (surface as i32 + offset).clamp(0, count as i32 - 1) as usize
}

fn recalc_tri_normals(tris: &mut [Tri]) {
    let mut sums: HashMap<(i64, i64, i64), [f64; 3]> = HashMap::with_capacity(tris.len());
    for t in tris.iter() {
        let n = cross(sub(t.v[1].p, t.v[0].p), sub(t.v[2].p, t.v[0].p));
        for corner in &t.v {
            let s = sums.entry(pos_key(corner.p)).or_insert([0.0; 3]);
            s[0] += n[0] as f64;
            s[1] += n[1] as f64;
            s[2] += n[2] as f64;
        }
    }
    for t in tris.iter_mut() {
        for corner in &mut t.v {
            if let Some(s) = sums.get(&pos_key(corner.p)) {
                let v = [s[0] as f32, s[1] as f32, s[2] as f32];
                if len_sq(v) > 1e-12 {
                    corner.n = norm(v, corner.n);
                    continue;
                }
            }
            if !corner.n.iter().all(|x| x.is_finite()) || len_sq(corner.n) < 1e-12 {
                corner.n = [0.0, 1.0, 0.0];
            }
        }
    }
}

impl Mesh {
    fn recalc_normals(&mut self) {
        recalc_tri_normals(&mut self.tris);
    }
    fn bounds(&self) -> Option<(V3, V3)> {
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        let mut any = false;
        for t in &self.tris {
            for c in &t.v {
                any = true;
                for i in 0..3 {
                    if c.p[i] < min[i] {
                        min[i] = c.p[i];
                    }
                    if c.p[i] > max[i] {
                        max[i] = c.p[i];
                    }
                }
            }
        }
        any.then_some((min, max))
    }
}

// ── JSON / animation helpers ────────────────────────────────────────────────

fn norm_key(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .flat_map(char::to_lowercase)
        .collect()
}

fn find_key<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<(&'a str, &'a Value)> {
    if let Some((k, v)) = obj.get_key_value(key) {
        return Some((k.as_str(), v));
    }
    let n = norm_key(key);
    obj.iter()
        .find(|(k, _)| norm_key(k) == n)
        .map(|(k, v)| (k.as_str(), v))
}

fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let obj = value.as_object()?;
    find_key(obj, key).map(|(_, v)| v).filter(|v| !v.is_null())
}

fn field_key<'a>(value: &'a Value, key: &str) -> Option<(&'a str, &'a Value)> {
    let obj = value.as_object()?;
    find_key(obj, key).filter(|(_, v)| !v.is_null())
}

fn unwrap_params(value: &Value) -> &Value {
    let Some(obj) = value.as_object() else {
        return value;
    };
    const MARKERS: &[&str] = &[
        "Modifiers",
        "Points",
        "CountX",
        "CountY",
        "CountZ",
        "ModifierStackData",
        "Items",
        "ShapeKind",
        "FilePath",
        "EmbeddedMeshData",
        "ShapeParameter",
    ];
    if MARKERS.iter().any(|m| find_key(obj, m).is_some()) {
        return value;
    }
    for wrapper in [
        "shape_parameter",
        "shapeParameter",
        "parameters",
        "params",
        "parameter",
        "shape",
        "value",
        "data",
    ] {
        if let Some((_, inner)) = find_key(obj, wrapper)
            && inner.is_object()
        {
            return inner;
        }
    }
    value
}

fn num(value: &Value, keys: &[&str], default: f32, local: u64, duration: u64) -> f32 {
    for key in keys {
        if let Some((actual, raw)) = field_key(value, key) {
            if raw.is_object() && !raw.as_object().is_some_and(|o| o.contains_key("Values")) {
                continue;
            }
            return primitive::value(value, actual, default, local, duration);
        }
    }
    default
}

fn flag(value: &Value, keys: &[&str], default: bool, local: u64, duration: u64) -> bool {
    for key in keys {
        let Some((actual, raw)) = field_key(value, key) else {
            continue;
        };
        match raw {
            Value::Bool(b) => return *b,
            Value::Number(n) => {
                if let Some(v) = n.as_f64() {
                    return v != 0.0;
                }
            }
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => return true,
                "false" | "0" | "no" | "off" | "" => return false,
                _ => {}
            },
            Value::Object(o) if o.contains_key("Values") => {
                let d = if default { 1.0 } else { 0.0 };
                return primitive::value(value, actual, d, local, duration) != 0.0;
            }
            _ => {}
        }
    }
    default
}

fn int(
    value: &Value,
    keys: &[&str],
    default: i32,
    lo: i32,
    hi: i32,
    local: u64,
    duration: u64,
) -> i32 {
    let v = num(value, keys, default as f32, local, duration);
    let r = if v.is_finite() {
        v.round() as i32
    } else {
        default
    };
    r.clamp(lo, hi)
}

fn enum_int(
    value: &Value,
    keys: &[&str],
    default: i32,
    map: &[(&str, i32)],
    local: u64,
    duration: u64,
) -> i32 {
    for key in keys {
        let Some((actual, raw)) = field_key(value, key) else {
            continue;
        };
        if let Some(n) = raw.as_f64() {
            return n.round() as i32;
        }
        if let Some(s) = raw.as_str() {
            let n = norm_key(s);
            if let Some((_, v)) = map.iter().find(|(name, _)| norm_key(name) == n) {
                return *v;
            }
            if let Ok(v) = s.trim().parse::<i32>() {
                return v;
            }
        }
        if raw.as_object().is_some_and(|o| o.contains_key("Values")) {
            return num(value, &[actual], default as f32, local, duration).round() as i32;
        }
    }
    default
}

fn text(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        let Some((_, raw)) = field_key(value, key) else {
            continue;
        };
        if let Some(s) = raw.as_str() {
            return Some(s.to_owned());
        }
        if let Some(first) = raw
            .get("Values")
            .and_then(Value::as_array)
            .and_then(|v| v.first())
            .and_then(|v| v.get("Value"))
            .and_then(Value::as_str)
        {
            return Some(first.to_owned());
        }
    }
    None
}

// ── modifier model ──────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Mirror,
    Solidify,
    Boolean,
    Array,
    Triangulate,
    Bevel,
    Shrinkwrap,
    SubdivisionSimple,
    SubdivisionCatmullClark,
    SimpleDeform,
    Displace,
    Lattice,
    GeometryNodes,
}

#[derive(Clone, Debug)]
struct Lattice {
    cx: i32,
    cy: i32,
    cz: i32,
    interp: i32,
    strength: f32,
    offsets: Vec<V3>,
    auto_subdivide: bool,
    subdivide_count: i32,
    subdivide_2d: i32,
    two_d: bool,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct Mod {
    kind: Kind,
    mirror: [bool; 3],
    bisect: [bool; 3],
    flip: [bool; 3],
    merge: bool,
    clip: bool,
    merge_threshold: f32,
    origin: V3,
    thickness: f32,
    offset: f32,
    fill_rim: bool,
    only_rim: bool,
    even_thickness: bool,
    flip_normals: bool,
    material_offset: i32,
    rim_material_offset: i32,
    count: i32,
    use_rel: bool,
    rel: V3,
    use_const: bool,
    cst: V3,
    rot: V3,
    scale: f32,
    array_merge: bool,
    array_merge_threshold: f32,
    bevel_amount: f32,
    bevel_segments: i32,
    bevel_angle: f32,
    bevel_profile: f32,
    bevel_clamp: bool,
    bevel_smooth: bool,
    displace_texture: i32,
    displace_image: String,
    displace_direction: i32,
    displace_coord: i32,
    displace_strength: f32,
    displace_midlevel: f32,
    displace_scale: f32,
    displace_detail: f32,
    displace_offset: V3,
    levels: i32,
    catmull_clark: bool,
    smooth_shading: bool,
    keep_corners: bool,
    boolean_op: i32,
    target_source: i32,
    target_layer: i32,
    target_primitive: i32,
    target_pos: V3,
    target_rot: V3,
    target_scale: V3,
    shrink_mode: i32,
    shrink_snap: i32,
    shrink_axis: i32,
    shrink_offset: f32,
    shrink_mix: f32,
    tri_min_vertices: i32,
    tri_keep_normals: bool,
    tri_quad: i32,
    tri_ngon: i32,
    lattice: Option<Lattice>,
    geometry_nodes: Value,
}

impl Default for Mod {
    fn default() -> Self {
        Self {
            kind: Kind::GeometryNodes,
            mirror: [true, false, false],
            bisect: [false; 3],
            flip: [false; 3],
            merge: true,
            clip: false,
            merge_threshold: 0.002,
            origin: [0.0; 3],
            thickness: 0.08,
            offset: -1.0,
            fill_rim: true,
            only_rim: false,
            even_thickness: true,
            flip_normals: false,
            material_offset: 0,
            rim_material_offset: 0,
            count: 3,
            use_rel: true,
            rel: [1.1, 0.0, 0.0],
            use_const: false,
            cst: [0.0; 3],
            rot: [0.0; 3],
            scale: 1.0,
            array_merge: false,
            array_merge_threshold: 0.002,
            bevel_amount: 0.08,
            bevel_segments: 2,
            bevel_angle: 30.0,
            bevel_profile: 0.5,
            bevel_clamp: true,
            bevel_smooth: true,
            displace_texture: 0,
            displace_image: String::new(),
            displace_direction: 0,
            displace_coord: 0,
            displace_strength: 0.15,
            displace_midlevel: 0.5,
            displace_scale: 4.0,
            displace_detail: 2.0,
            displace_offset: [0.0; 3],
            levels: 1,
            catmull_clark: true,
            smooth_shading: true,
            keep_corners: false,
            boolean_op: 0,
            target_source: 1,
            target_layer: 0,
            target_primitive: 11,
            target_pos: [0.25; 3],
            target_rot: [0.0; 3],
            target_scale: [0.7; 3],
            shrink_mode: 0,
            shrink_snap: 0,
            shrink_axis: 4,
            shrink_offset: 0.01,
            shrink_mix: 1.0,
            tri_min_vertices: 4,
            tri_keep_normals: false,
            tri_quad: 0,
            tri_ngon: 0,
            lattice: None,
            geometry_nodes: Value::Null,
        }
    }
}

fn kind_from_int(n: i32) -> Option<Kind> {
    Some(match n {
        10 => Kind::Mirror,
        20 => Kind::Solidify,
        30 => Kind::Boolean,
        40 => Kind::Array,
        45 => Kind::Triangulate,
        50 => Kind::Bevel,
        60 => Kind::Shrinkwrap,
        70 => Kind::SubdivisionSimple,
        80 => Kind::SubdivisionCatmullClark,
        85 => Kind::SimpleDeform,
        90 => Kind::Displace,
        95 => Kind::Lattice,
        100 => Kind::GeometryNodes,
        _ => return None,
    })
}

fn kind_from_name(raw: &str) -> Option<Kind> {
    let name = raw.split(',').next().unwrap_or(raw);
    let name = name.rsplit('.').next().unwrap_or(name);
    let k = norm_key(name);
    if k.contains("simpledeform") {
        Some(Kind::SimpleDeform)
    } else if k.contains("subdivisioncatmullclark") || k.contains("subdivisioncatmullclark") {
        Some(Kind::SubdivisionCatmullClark)
    } else if k.contains("subdivisionsimple") {
        Some(Kind::SubdivisionSimple)
    } else if k.contains("subdivision") {
        Some(Kind::SubdivisionCatmullClark)
    } else if k.contains("mirror") {
        Some(Kind::Mirror)
    } else if k.contains("solidify") {
        Some(Kind::Solidify)
    } else if k.contains("array") {
        Some(Kind::Array)
    } else if k.contains("bevel") {
        Some(Kind::Bevel)
    } else if k.contains("displace") {
        Some(Kind::Displace)
    } else if k.contains("boolean") {
        Some(Kind::Boolean)
    } else if k.contains("shrinkwrap") {
        Some(Kind::Shrinkwrap)
    } else if k.contains("triangulate") {
        Some(Kind::Triangulate)
    } else if k.contains("lattice") || k.contains("meshdeform") {
        Some(Kind::Lattice)
    } else if k.contains("geometrynode") {
        Some(Kind::GeometryNodes)
    } else {
        None
    }
}

fn parse_mod(obj: &Value, local: u64, duration: u64, stack: bool) -> Result<Option<Mod>, String> {
    let Some(map) = obj.as_object() else {
        return Err("Modifier entry must be an object".into());
    };
    let raw_type = ["Type", "$type", "type", "ModifierType"]
        .iter()
        .find_map(|key| find_key(map, key).map(|(_, v)| v));
    let Some(raw_type) = raw_type else {
        return Ok(None);
    };
    let kind = if let Some(n) = raw_type.as_f64() {
        match kind_from_int(n.round() as i32) {
            Some(k) => k,
            None => return Ok(None),
        }
    } else if let Some(s) = raw_type.as_str() {
        match kind_from_name(s) {
            Some(k) => k,
            None => return Ok(None),
        }
    } else {
        return Ok(None);
    };

    let mut m = Mod {
        kind,
        ..Default::default()
    };
    let enabled = flag(obj, &["IsEnabled", "Enabled"], true, local, duration);
    if !enabled {
        return Ok(None);
    }

    // The generic `D3DSubdivisionModifier` effect entry selects its mode with
    // the `CatmullClark` toggle, while stack items encode it in `Type`.
    let generic_subdivision = raw_type.as_str().is_some_and(|s| {
        let k = norm_key(s.rsplit('.').next().unwrap_or(s));
        k.contains("subdivision") && !k.contains("simple") && !k.contains("catmull")
    });
    if generic_subdivision {
        let cc = flag(obj, &["CatmullClark"], true, local, duration);
        m.kind = if cc {
            Kind::SubdivisionCatmullClark
        } else {
            Kind::SubdivisionSimple
        };
    }

    match m.kind {
        Kind::Mirror => {
            m.mirror = [
                flag(obj, &["MirrorX"], true, local, duration),
                flag(obj, &["MirrorY"], false, local, duration),
                flag(obj, &["MirrorZ"], false, local, duration),
            ];
            m.bisect = [
                flag(obj, &["BisectX", "MirrorBisectX"], false, local, duration),
                flag(obj, &["BisectY", "MirrorBisectY"], false, local, duration),
                flag(obj, &["BisectZ", "MirrorBisectZ"], false, local, duration),
            ];
            m.flip = [
                flag(obj, &["FlipX", "MirrorFlipX"], false, local, duration),
                flag(obj, &["FlipY", "MirrorFlipY"], false, local, duration),
                flag(obj, &["FlipZ", "MirrorFlipZ"], false, local, duration),
            ];
            m.merge = flag(obj, &["Merge", "MirrorMerge"], true, local, duration);
            m.clip = flag(obj, &["Clip", "MirrorClip"], false, local, duration);
            m.merge_threshold = num(
                obj,
                &["MergeThreshold", "MirrorMergeThreshold"],
                0.002,
                local,
                duration,
            )
            .max(0.0);
            m.origin = [
                num(obj, &["MirrorOriginX"], 0.0, local, duration),
                num(obj, &["MirrorOriginY"], 0.0, local, duration),
                num(obj, &["MirrorOriginZ"], 0.0, local, duration),
            ];
        }
        Kind::Solidify => {
            m.thickness = num(
                obj,
                &["Thickness", "SolidifyThickness"],
                0.08,
                local,
                duration,
            );
            m.offset = num(obj, &["Offset", "SolidifyOffset"], -1.0, local, duration);
            m.fill_rim = flag(obj, &["FillRim", "SolidifyFillRim"], true, local, duration);
            m.only_rim = flag(obj, &["OnlyRim", "SolidifyOnlyRim"], false, local, duration);
            m.even_thickness = flag(
                obj,
                &["EvenThickness", "SolidifyEvenThickness"],
                true,
                local,
                duration,
            );
            m.flip_normals = flag(
                obj,
                &["FlipNormals", "SolidifyFlipNormals"],
                false,
                local,
                duration,
            );
            m.material_offset = int(
                obj,
                &["MaterialOffset", "SolidifyMaterialOffset"],
                0,
                -1000,
                1000,
                local,
                duration,
            );
            m.rim_material_offset = int(
                obj,
                &["RimMaterialOffset", "SolidifyRimMaterialOffset"],
                0,
                -1000,
                1000,
                local,
                duration,
            );
        }
        Kind::Array => {
            m.count = int(obj, &["Count", "ArrayCount"], 3, 1, 200, local, duration);
            m.use_rel = flag(
                obj,
                &["UseRelativeOffset", "ArrayUseRelativeOffset"],
                true,
                local,
                duration,
            );
            m.rel = [
                num(obj, &["RelX", "ArrayRelX"], 1.1, local, duration),
                num(obj, &["RelY", "ArrayRelY"], 0.0, local, duration),
                num(obj, &["RelZ", "ArrayRelZ"], 0.0, local, duration),
            ];
            m.use_const = flag(
                obj,
                &["UseConstantOffset", "ArrayUseConstantOffset"],
                false,
                local,
                duration,
            );
            m.cst = [
                num(obj, &["ConstX", "ArrayConstX"], 0.0, local, duration),
                num(obj, &["ConstY", "ArrayConstY"], 0.0, local, duration),
                num(obj, &["ConstZ", "ArrayConstZ"], 0.0, local, duration),
            ];
            m.rot = [
                num(obj, &["RotX", "ArrayRotX"], 0.0, local, duration),
                num(obj, &["RotY", "ArrayRotY"], 0.0, local, duration),
                num(obj, &["RotZ", "ArrayRotZ"], 0.0, local, duration),
            ];
            m.scale = num(obj, &["Scale", "ArrayScale"], 1.0, local, duration);
            m.array_merge = flag(obj, &["Merge", "ArrayMerge"], false, local, duration);
            m.array_merge_threshold = num(
                obj,
                &["MergeThreshold", "ArrayMergeThreshold"],
                0.002,
                local,
                duration,
            )
            .max(0.0);
        }
        Kind::Bevel => {
            m.bevel_amount = num(obj, &["Amount", "BevelAmount"], 0.08, local, duration).max(0.0);
            m.bevel_segments = int(
                obj,
                &["Segments", "BevelSegments"],
                2,
                1,
                16,
                local,
                duration,
            );
            m.bevel_angle = num(
                obj,
                &["AngleLimitDeg", "BevelAngleLimitDeg"],
                30.0,
                local,
                duration,
            )
            .clamp(0.0, 180.0);
            m.bevel_profile =
                num(obj, &["Profile", "BevelProfile"], 0.5, local, duration).clamp(0.05, 1.0);
            m.bevel_clamp = flag(
                obj,
                &["ClampOverlap", "BevelClampOverlap"],
                true,
                local,
                duration,
            );
            m.bevel_smooth = flag(obj, &["Smooth", "BevelSmooth"], true, local, duration);
        }
        Kind::Displace => {
            m.displace_texture = enum_int(
                obj,
                &["Texture", "DisplaceTexture"],
                0,
                &[
                    ("Noise", 0),
                    ("Voronoi", 1),
                    ("Wave", 2),
                    ("Checker", 3),
                    ("Image", 4),
                ],
                local,
                duration,
            )
            .clamp(0, 4);
            m.displace_image = text(obj, &["ImagePath", "DisplaceImagePath"]).unwrap_or_default();
            m.displace_direction = enum_int(
                obj,
                &["Direction", "DisplaceDirection"],
                0,
                &[("Normal", 0), ("X", 1), ("Y", 2), ("Z", 3)],
                local,
                duration,
            )
            .clamp(0, 3);
            m.displace_coord = enum_int(
                obj,
                &["Coord", "DisplaceCoord"],
                0,
                &[("Object", 0), ("UV", 1)],
                local,
                duration,
            )
            .clamp(0, 1);
            m.displace_strength = num(
                obj,
                &["Strength", "DisplaceStrength"],
                0.15,
                local,
                duration,
            );
            m.displace_midlevel = num(obj, &["Midlevel", "DisplaceMidlevel"], 0.5, local, duration);
            m.displace_scale =
                num(obj, &["Scale", "DisplaceScale"], 4.0, local, duration).max(0.01);
            m.displace_detail =
                num(obj, &["Detail", "DisplaceDetail"], 2.0, local, duration).clamp(0.0, 8.0);
            m.displace_offset = [
                num(obj, &["OffsetX", "DisplaceOffsetX"], 0.0, local, duration),
                num(obj, &["OffsetY", "DisplaceOffsetY"], 0.0, local, duration),
                num(obj, &["OffsetZ", "DisplaceOffsetZ"], 0.0, local, duration),
            ];
        }
        Kind::SubdivisionSimple | Kind::SubdivisionCatmullClark => {
            m.levels = int(obj, &["Levels", "SubdivLevels"], 1, 0, 4, local, duration);
            m.smooth_shading = flag(
                obj,
                &["SmoothShading", "SubdivSmoothShading"],
                true,
                local,
                duration,
            );
            m.keep_corners = flag(
                obj,
                &["KeepCorners", "SubdivKeepCorners"],
                false,
                local,
                duration,
            );
        }
        Kind::Boolean | Kind::Shrinkwrap => {
            m.target_source = enum_int(
                obj,
                &["TargetSource"],
                1,
                &[("SceneLayer", 0), ("BuiltInPrimitive", 1)],
                local,
                duration,
            )
            .clamp(0, 1);
            m.target_layer = int(obj, &["TargetLayer"], 0, 0, 10_000, local, duration);
            m.target_primitive = enum_int(
                obj,
                &["TargetPrimitive"],
                11,
                &[
                    ("Cube", 10),
                    ("UvSphere", 11),
                    ("IcoSphere", 12),
                    ("Circle", 13),
                    ("Cylinder", 14),
                    ("Cone", 15),
                    ("Torus", 16),
                    ("BezierCurve", 17),
                    ("Noise3D", 18),
                ],
                local,
                duration,
            )
            .clamp(10, 18);
            let shrink = m.kind == Kind::Shrinkwrap;
            m.target_pos = [
                num(
                    obj,
                    &["TargetPosX"],
                    if shrink { 0.0 } else { 0.25 },
                    local,
                    duration,
                ),
                num(
                    obj,
                    &["TargetPosY"],
                    if shrink { 0.0 } else { 0.25 },
                    local,
                    duration,
                ),
                num(
                    obj,
                    &["TargetPosZ"],
                    if shrink { 0.0 } else { 0.25 },
                    local,
                    duration,
                ),
            ];
            m.target_rot = [
                num(obj, &["TargetRotX"], 0.0, local, duration),
                num(obj, &["TargetRotY"], 0.0, local, duration),
                num(obj, &["TargetRotZ"], 0.0, local, duration),
            ];
            let dflt_scale = if shrink { 0.9 } else { 0.7 };
            m.target_scale = [
                num(obj, &["TargetScaleX"], dflt_scale, local, duration).max(0.0001),
                num(obj, &["TargetScaleY"], dflt_scale, local, duration).max(0.0001),
                num(obj, &["TargetScaleZ"], dflt_scale, local, duration).max(0.0001),
            ];
            if m.kind == Kind::Boolean {
                m.boolean_op = enum_int(
                    obj,
                    &["Operation", "BooleanOperation"],
                    0,
                    &[("Difference", 0), ("Union", 1), ("Intersect", 2)],
                    local,
                    duration,
                )
                .clamp(0, 2);
            } else {
                m.shrink_mode = enum_int(
                    obj,
                    &["Mode", "ShrinkwrapMode"],
                    0,
                    &[
                        ("NearestSurfacePoint", 0),
                        ("ProjectNormal", 1),
                        ("NearestVertex", 2),
                        ("ProjectAxis", 3),
                    ],
                    local,
                    duration,
                )
                .clamp(0, 3);
                m.shrink_snap = enum_int(
                    obj,
                    &["Snap", "ShrinkwrapSnap"],
                    0,
                    &[
                        ("OnSurface", 0),
                        ("OutsideSurface", 1),
                        ("Inside", 2),
                        ("Outside", 3),
                    ],
                    local,
                    duration,
                )
                .clamp(0, 3);
                m.shrink_axis = enum_int(
                    obj,
                    &["Axis", "ShrinkwrapAxis"],
                    4,
                    &[
                        ("X", 0),
                        ("Y", 1),
                        ("Z", 2),
                        ("NegX", 3),
                        ("NegY", 4),
                        ("NegZ", 5),
                    ],
                    local,
                    duration,
                )
                .clamp(0, 5);
                m.shrink_offset = num(obj, &["Offset", "ShrinkwrapOffset"], 0.01, local, duration);
                m.shrink_mix =
                    num(obj, &["Mix", "ShrinkwrapMix"], 1.0, local, duration).clamp(0.0, 1.0);
            }
        }
        Kind::Triangulate => {
            m.tri_quad = enum_int(
                obj,
                &["QuadMethod", "TriangulateQuadMethod"],
                0,
                &[
                    ("Beauty", 0),
                    ("Fixed", 1),
                    ("FixedAlternate", 2),
                    ("ShortestDiagonal", 3),
                    ("LongestDiagonal", 4),
                ],
                local,
                duration,
            )
            .clamp(0, 4);
            m.tri_ngon = enum_int(
                obj,
                &["NgonMethod", "TriangulateNgonMethod"],
                0,
                &[("Beauty", 0), ("Clip", 1)],
                local,
                duration,
            )
            .clamp(0, 1);
            m.tri_min_vertices = int(
                obj,
                &["MinVertices", "TriangulateMinVertices"],
                4,
                3,
                32,
                local,
                duration,
            );
            m.tri_keep_normals = flag(
                obj,
                &["KeepNormals", "TriangulateKeepNormals"],
                false,
                local,
                duration,
            );
        }
        Kind::SimpleDeform => {
            m.rel = [0.0; 3]; // unused
            m.mirror = [false; 3];
            let mode = enum_int(
                obj,
                &["Mode", "SimpleDeformMode"],
                0,
                &[("Twist", 0), ("Bend", 1), ("Taper", 2), ("Stretch", 3)],
                local,
                duration,
            )
            .clamp(0, 3);
            let axis = enum_int(
                obj,
                &["Axis", "SimpleDeformAxis"],
                1,
                &[("X", 0), ("Y", 1), ("Z", 2)],
                local,
                duration,
            )
            .clamp(0, 2);
            m.count = mode;
            m.levels = axis;
            m.thickness = num(
                obj,
                &["Angle", "SimpleDeformAngleDeg"],
                45.0,
                local,
                duration,
            );
            m.offset = num(obj, &["Factor", "SimpleDeformFactor"], 0.5, local, duration);
            m.rot = [
                num(
                    obj,
                    &["LimitMin", "SimpleDeformLimitMin"],
                    0.0,
                    local,
                    duration,
                )
                .clamp(0.0, 1.0),
                num(
                    obj,
                    &["LimitMax", "SimpleDeformLimitMax"],
                    1.0,
                    local,
                    duration,
                )
                .clamp(0.0, 1.0),
                0.0,
            ];
            m.rel[0] = if flag(obj, &["LockX", "SimpleDeformLockX"], false, local, duration) {
                1.0
            } else {
                0.0
            };
            m.rel[1] = if flag(obj, &["LockY", "SimpleDeformLockY"], false, local, duration) {
                1.0
            } else {
                0.0
            };
            m.rel[2] = if flag(obj, &["LockZ", "SimpleDeformLockZ"], false, local, duration) {
                1.0
            } else {
                0.0
            };
        }
        Kind::Lattice => {
            let cx = int(obj, &["LatticeCountX", "CountX"], 2, 2, 6, local, duration);
            let cy = int(obj, &["LatticeCountY", "CountY"], 2, 2, 6, local, duration);
            let cz = int(obj, &["LatticeCountZ", "CountZ"], 2, 1, 6, local, duration);
            let interp = enum_int(
                obj,
                &["LatticeInterpolation", "Interpolation"],
                1,
                &[("Linear", 0), ("CatmullRom", 1), ("BSpline", 2)],
                local,
                duration,
            )
            .clamp(0, 2);
            let strength = num(obj, &["LatticeStrength", "Strength"], 1.0, local, duration);
            let auto = flag(
                obj,
                &["LatticeAutoSubdivide", "AutoSubdivide3D"],
                true,
                local,
                duration,
            );
            let subdiv = int(
                obj,
                &["LatticeSubdivideCount", "Subdivide3D"],
                0,
                0,
                32,
                local,
                duration,
            );
            let offsets =
                if let Some(raw) = get(obj, "LatticeOffsets").or_else(|| get(obj, "Offsets")) {
                    parse_offsets(raw, cx * cy * cz)
                } else if stack {
                    Vec::new()
                } else {
                    parse_points(obj, cx * cy * cz, local, duration)?
                };
            m.lattice = Some(Lattice {
                cx,
                cy,
                cz,
                interp,
                strength,
                offsets,
                auto_subdivide: auto,
                subdivide_count: subdiv,
                subdivide_2d: 0,
                two_d: false,
            });
        }
        Kind::GeometryNodes => {
            m.geometry_nodes = get(obj, "GeometryNodesJson")
                .cloned()
                .unwrap_or(Value::Null);
        }
    }
    Ok(Some(m))
}

fn parse_offsets(raw: &Value, count: i32) -> Vec<V3> {
    let total = count.max(0) as usize;
    let mut out = vec![[0.0; 3]; total];
    let Some(arr) = raw.as_array() else {
        return out;
    };
    if arr.first().is_some_and(Value::is_array) {
        for (i, item) in arr.iter().take(total).enumerate() {
            if let Some(v) = item.as_array() {
                out[i] = [
                    v.first().and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    v.get(1).and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    v.get(2).and_then(Value::as_f64).unwrap_or(0.0) as f32,
                ];
            }
        }
    } else {
        for i in 0..total {
            let get = |k: usize| arr.get(i * 3 + k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            out[i] = [get(0), get(1), get(2)];
        }
    }
    out
}

fn parse_points(obj: &Value, count: i32, local: u64, duration: u64) -> Result<Vec<V3>, String> {
    let total = count.max(0) as usize;
    let mut out = vec![[0.0; 3]; total];
    let Some(raw) = get(obj, "Points") else {
        return Ok(out);
    };
    let Some(arr) = raw.as_array() else {
        return Err("D3DMeshDeformVideoEffect.Points must be an array".into());
    };
    for (i, point) in arr.iter().take(total).enumerate() {
        if !point.is_object() {
            return Err("D3DMeshDeformVideoEffect.Points entries must be objects".into());
        }
        out[i] = [
            num(point, &["X"], 0.0, local, duration),
            num(point, &["Y"], 0.0, local, duration),
            num(point, &["Z"], 0.0, local, duration),
        ];
    }
    Ok(out)
}

fn parse_stack_items(data: &Value, local: u64, duration: u64) -> Result<Vec<Mod>, String> {
    let parsed;
    let root = if let Some(s) = data.as_str() {
        let text = s.trim();
        let text = text.strip_prefix("IMOD1:").unwrap_or(text);
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return Ok(Vec::new());
        };
        parsed = value;
        &parsed
    } else {
        data
    };
    let items = root
        .get("Items")
        .and_then(Value::as_array)
        .or_else(|| root.as_array());
    let Some(items) = items else {
        return Ok(Vec::new());
    };
    if items.len() > MAX_MODIFIERS {
        return Err("ModifierStackData exceeds modifier limit".into());
    }
    let mut mods = Vec::with_capacity(items.len());
    for item in items {
        if !item.is_object() {
            continue;
        }
        if let Some(m) = parse_mod(item, local, duration, true)? {
            mods.push(m);
        }
    }
    Ok(mods)
}

fn parse_cage(effect: &Value, local: u64, duration: u64) -> Result<Lattice, String> {
    let cx = int(effect, &["CountX"], 2, 2, 6, local, duration);
    let cy = int(effect, &["CountY"], 2, 2, 6, local, duration);
    let cz = int(effect, &["CountZ"], 2, 1, 6, local, duration);
    let interp = enum_int(
        effect,
        &["Interpolation"],
        1,
        &[("Linear", 0), ("CatmullRom", 1), ("BSpline", 2)],
        local,
        duration,
    )
    .clamp(0, 2);
    // D3DMeshDeformVideoEffect.Strength is a percentage (100 = identity).
    let strength = num(effect, &["Strength"], 100.0, local, duration) * 0.01;
    let offsets = parse_points(effect, cx * cy * cz, local, duration)?;
    let auto_subdivide = flag(effect, &["AutoSubdivide3D"], true, local, duration);
    let subdivide_count = int(effect, &["Subdivide3D"], 0, 0, 32, local, duration);
    let subdivide_2d = int(effect, &["Subdivide2D"], 24, 4, 64, local, duration);
    Ok(Lattice {
        cx,
        cy,
        cz,
        interp,
        strength,
        offsets,
        auto_subdivide,
        subdivide_count,
        subdivide_2d,
        two_d: false,
    })
}

fn is_cage(effect: &Value) -> bool {
    ["CountX", "CountY", "CountZ", "Points"]
        .iter()
        .any(|k| get(effect, k).is_some())
        || ["$type", "type", "Type"].iter().any(|k| {
            get(effect, k)
                .and_then(Value::as_str)
                .is_some_and(|s| norm_key(s).contains("meshdeformvideoeffect"))
        })
}

/// Apply an Iyahon modifier / mesh-deform effect to a list of draws.
///
/// `effect` may be:
/// * a `D3DModifierVideoEffect` object (`Modifiers` array),
/// * a `D3DMeshDeformVideoEffect` object (lattice cage fields / `Points`),
/// * a shape parameter object carrying `ModifierStackData` (`IMOD1:{...}`),
/// * a `ModifierStackData` string or parsed stack object/array.
///
/// Malformed modifier/point arrays return `Err`; unknown modifiers and
/// unresolvable scene-layer targets are ignored (matching upstream).
#[cfg(test)]
pub(super) fn apply(
    draws: &mut Vec<Draw>,
    effect: &Value,
    local: u64,
    duration: u64,
) -> Result<(), String> {
    let scene = Scene::default();
    let maps = BTreeMap::new();
    apply_with(draws, effect, local, duration, &scene, &maps)
}

/// Like [`apply`], with scene-layer target meshes and resolved texture paths.
///
/// `scene` holds `(layer_id, draws)` pairs where `layer_id` is the upstream
/// 0-based layer number and `draws` are raw pose meshes carrying their world
/// transforms in `Draw::params`. `maps` maps raw displacement `ImagePath`
/// strings to resolved filesystem paths.
pub(super) fn apply_with(
    draws: &mut Vec<Draw>,
    effect: &Value,
    local: u64,
    duration: u64,
    scene: &Scene,
    maps: &BTreeMap<String, String>,
) -> Result<(), String> {
    let root = unwrap_params(effect);

    if let Some(raw) = get(root, "Modifiers") {
        let Some(entries) = raw.as_array() else {
            return Err("D3DModifierVideoEffect.Modifiers must be an array".into());
        };
        if entries.len() > MAX_MODIFIERS {
            return Err("D3DModifierVideoEffect.Modifiers exceeds modifier limit".into());
        }
        let mut mods = Vec::with_capacity(entries.len());
        for entry in entries {
            if !entry.is_object() {
                return Err("D3DModifierVideoEffect.Modifiers entries must be objects".into());
            }
            if let Some(m) = parse_mod(entry, local, duration, false)? {
                mods.push(m);
            }
        }
        if draws.is_empty() || mods.is_empty() {
            return Ok(());
        }
        apply_modifier_draws(draws, &mods, local, duration, scene, maps)?;
        return Ok(());
    }

    if is_cage(root) {
        let mut lattice = parse_cage(root, local, duration)?;
        if draws.is_empty() {
            return Ok(());
        }
        let mut mesh = from_draws(draws);
        // 2D image/video/text planes (unit 1, flat two-triangle quad) use
        // `Subdivide2D` instead of the 3D auto-subdivision settings.
        lattice.two_d = is_plane_quad(&mesh);
        apply_lattice(&mut mesh, &lattice);
        *draws = to_draws(&mesh);
        return Ok(());
    }

    if let Some(data) = get(root, "ModifierStackData") {
        let data = first_animated_value(data);
        let mods = parse_stack_items(data, local, duration)?;
        if draws.is_empty() || mods.is_empty() {
            return Ok(());
        }
        apply_modifier_draws(draws, &mods, local, duration, scene, maps)?;
        return Ok(());
    }

    // A bare `ModifierStackData` string, `{"Items":[...]}` stack, or item list.
    if root.is_string() || get(root, "Items").is_some() || root.is_array() {
        let mods = parse_stack_items(root, local, duration)?;
        if draws.is_empty() || mods.is_empty() {
            return Ok(());
        }
        apply_modifier_draws(draws, &mods, local, duration, scene, maps)?;
    }
    Ok(())
}

/// A 2D image/video/text plane draw: the unit-1 two-triangle quad created by
/// `Renderer::plane`.
fn is_plane_quad(mesh: &Mesh) -> bool {
    mesh.tris.len() == 2
        && mesh
            .surfaces
            .first()
            .is_some_and(|s| s.template.extra.unit == 1.0)
        && mesh
            .bounds()
            .is_some_and(|(min, max)| (max[2] - min[2]).abs() <= 1e-4)
}

fn first_animated_value(value: &Value) -> &Value {
    if let Some(first) = value
        .get("Values")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
        .and_then(|entry| entry.get("Value"))
    {
        first
    } else {
        value
    }
}

// ── Draw <-> Mesh conversion ────────────────────────────────────────────────

fn from_draws(draws: &[Draw]) -> Mesh {
    let mut surfaces = Vec::with_capacity(draws.len());
    let mut tris = Vec::new();
    for draw in draws {
        let surface = surfaces.len();
        surfaces.push(Surface {
            template: draw.clone(),
        });
        for (ti, tri) in draw.mesh.chunks_exact(3).enumerate() {
            let base = ti * 3;
            let mut v = [Corner::default(); 3];
            for k in 0..3 {
                let m = tri[k];
                v[k] = Corner {
                    p: [m[0], m[1], m[2]],
                    n: [m[3], m[4], m[5]],
                    c: [m[6], m[7], m[8], m[9]],
                    uv: draw.uv.get(base + k).copied().unwrap_or([0.0, 0.0]),
                };
            }
            tris.push(Tri { v, surface });
        }
    }
    Mesh { tris, surfaces }
}

fn to_draws(mesh: &Mesh) -> Vec<Draw> {
    if mesh.tris.is_empty() {
        return Vec::new();
    }
    let count = mesh.surfaces.len().max(1);
    let mut buckets: Vec<(Vec<[f32; 10]>, Vec<[f32; 2]>)> =
        (0..count).map(|_| (Vec::new(), Vec::new())).collect();
    for tri in &mesh.tris {
        let idx = tri.surface.min(count - 1);
        let (m, uv) = &mut buckets[idx];
        for c in &tri.v {
            m.push([
                c.p[0], c.p[1], c.p[2], c.n[0], c.n[1], c.n[2], c.c[0], c.c[1], c.c[2], c.c[3],
            ]);
            uv.push(c.uv);
        }
    }
    let mut out = Vec::with_capacity(count);
    for (i, (m, uv)) in buckets.into_iter().enumerate() {
        if m.is_empty() {
            continue;
        }
        let Some(surface) = mesh.surfaces.get(i) else {
            continue;
        };
        let mut draw = surface.template.clone();
        draw.mesh = Arc::new(m);
        draw.uv = Arc::new(uv);
        out.push(draw);
    }
    out
}

fn apply_modifier_draws(
    draws: &mut Vec<Draw>,
    mods: &[Mod],
    local: u64,
    duration: u64,
    scene: &Scene,
    maps: &BTreeMap<String, String>,
) -> Result<(), String> {
    // Planar nodes transform whole triangles, not individual grid points.
    if let [m] = mods && m.kind == Kind::GeometryNodes && super::nodes::planar_only(&m.geometry_nodes)? {
        return super::nodes::evaluate(draws, &m.geometry_nodes, local, duration, scene);
    }
    let mut mesh = from_draws(draws);
    // Upstream `ModifierMeshD3DEffect` evaluates 2D plane modifiers on a
    // 24x24 grid (`BuildQuad2DMesh(..., 24)`).
    if is_plane_quad(&mesh) {
        subdivide_plane_grid(&mut mesh, 24);
    }
    let mut images = ImageCache::default();
    for m in mods {
        if m.kind == Kind::GeometryNodes {
            // A missing payload is a passthrough, not an error.
            if m.geometry_nodes.is_null() {
                continue;
            }
            // Preserve stack order: hand the current mesh to the geometry
            // node evaluator as draws, then continue with the result.
            *draws = to_draws(&mesh);
            super::nodes::evaluate(draws, &m.geometry_nodes, local, duration, scene)?;
            mesh = from_draws(draws);
            continue;
        }
        if mesh.tris.is_empty() {
            continue;
        }
        let before = mesh.tris.len();
        let requester = mesh.surfaces.first().and_then(|s| draw_world(&s.template));
        let next = apply_one(
            &mesh,
            m,
            &scene.objects,
            maps,
            requester.as_ref(),
            &mut images,
        );
        if next.tris.len() > before && next.tris.len() > MAX_FACES {
            // Upstream stops evaluating the stack once a growing modifier
            // exceeds the output budget.
            break;
        }
        mesh = next;
    }
    *draws = to_draws(&mesh);
    Ok(())
}

fn apply_one(
    mesh: &Mesh,
    m: &Mod,
    scene: &[(u64, Vec<Draw>)],
    maps: &BTreeMap<String, String>,
    requester: Option<&Mat>,
    images: &mut ImageCache,
) -> Mesh {
    match m.kind {
        Kind::Mirror => apply_mirror(mesh, m),
        Kind::Solidify => apply_solidify(mesh, m),
        Kind::Array => apply_array(mesh, m),
        Kind::Bevel => apply_bevel(mesh, m),
        Kind::Displace => apply_displace(mesh, m, maps, images),
        Kind::SubdivisionSimple | Kind::SubdivisionCatmullClark => apply_subdivision(mesh, m),
        Kind::SimpleDeform => apply_simple_deform(mesh, m),
        Kind::Lattice => {
            if let Some(lat) = &m.lattice {
                let mut out = mesh.clone();
                apply_lattice(&mut out, lat);
                out
            } else {
                mesh.clone()
            }
        }
        Kind::Boolean => apply_boolean(mesh, m, scene, requester),
        Kind::Shrinkwrap => apply_shrinkwrap(mesh, m, scene, requester),
        Kind::Triangulate | Kind::GeometryNodes => mesh.clone(),
    }
}

// ── Mirror ──────────────────────────────────────────────────────────────────

fn apply_mirror(mesh: &Mesh, m: &Mod) -> Mesh {
    let unit = unit_factor(mesh);
    let mut cur = mesh.clone();
    for axis in 0..3 {
        if !m.mirror[axis] {
            continue;
        }
        if cur.tris.len() * 2 > MAX_FACES {
            continue;
        }
        cur = mirror_axis(
            &cur,
            axis,
            m.origin[axis] * unit,
            m.bisect[axis],
            m.flip[axis],
            m.merge,
            m.merge_threshold * unit,
            m.clip,
            unit,
        );
    }
    cur
}

#[allow(clippy::too_many_arguments)]
fn mirror_axis(
    src: &Mesh,
    axis: usize,
    origin: f32,
    bisect: bool,
    flip_side: bool,
    merge: bool,
    merge_thresh: f32,
    clip: bool,
    unit: f32,
) -> Mesh {
    let work = if bisect {
        bisect_mesh(src, axis, origin, flip_side)
    } else {
        src.clone()
    };
    let half_weld = if merge {
        merge_thresh.max(1e-6) * 0.5
    } else {
        0.0
    };
    let clip_eps = if clip {
        half_weld.max(0.005 * unit)
    } else {
        half_weld
    };
    let mut out = Mesh {
        tris: Vec::with_capacity(work.tris.len() * 2),
        surfaces: work.surfaces.clone(),
    };
    for tri in &work.tris {
        let mut orig = tri.v;
        let mut mirrored = tri.v;
        let mut on_plane = [false; 3];
        for k in 0..3 {
            let c = orig[k].p[axis];
            if merge && (c - origin).abs() <= clip_eps {
                orig[k].p[axis] = origin;
                mirrored[k] = orig[k];
                on_plane[k] = true;
            } else {
                mirrored[k].p[axis] = 2.0 * origin - c;
                mirrored[k].n[axis] = -mirrored[k].n[axis];
            }
        }
        out.tris.push(Tri {
            v: orig,
            surface: tri.surface,
        });
        let rev = [mirrored[2], mirrored[1], mirrored[0]];
        let mut distinct = Vec::with_capacity(3);
        for c in &rev {
            let key = pos_key(c.p);
            if !distinct.contains(&key) {
                distinct.push(key);
            }
        }
        if distinct.len() >= 3 {
            out.tris.push(Tri {
                v: rev,
                surface: tri.surface,
            });
        }
    }
    out
}

fn bisect_mesh(src: &Mesh, axis: usize, origin: f32, keep_negative: bool) -> Mesh {
    let sign = if keep_negative { -1.0 } else { 1.0 };
    let eps = 1e-5;
    let mut out = Mesh {
        tris: Vec::with_capacity(src.tris.len()),
        surfaces: src.surfaces.clone(),
    };
    for tri in &src.tris {
        let mut poly: Vec<Corner> = Vec::with_capacity(4);
        for k in 0..3 {
            let a = tri.v[k];
            let b = tri.v[(k + 1) % 3];
            let da = (a.p[axis] - origin) * sign;
            let db = (b.p[axis] - origin) * sign;
            let in_a = da >= -eps;
            let in_b = db >= -eps;
            if in_a {
                if poly
                    .last()
                    .is_none_or(|last| pos_key(last.p) != pos_key(a.p))
                {
                    poly.push(a);
                }
            }
            if in_a != in_b && (da - db).abs() > 1e-7 {
                let t = (da / (da - db)).clamp(0.0, 1.0);
                let mut cut = lerp_corner(&a, &b, t);
                cut.p[axis] = origin;
                poly.push(cut);
            }
        }
        if poly.len() >= 2 && pos_key(poly[0].p) == pos_key(poly[poly.len() - 1].p) {
            poly.pop();
        }
        for k in 1..poly.len().saturating_sub(1) {
            out.tris.push(Tri {
                v: [poly[0], poly[k], poly[k + 1]],
                surface: tri.surface,
            });
        }
    }
    out
}

// ── Solidify ────────────────────────────────────────────────────────────────

fn apply_solidify(mesh: &Mesh, m: &Mod) -> Mesh {
    if mesh.tris.is_empty() || m.thickness.abs() < 1e-6 {
        return mesh.clone();
    }
    // Build position-welded topology (shared vertices for normals and rims).
    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut pos: Vec<V3> = Vec::new();
    let mut v_uv: Vec<[f32; 2]> = Vec::new();
    let mut v_col: Vec<[f32; 4]> = Vec::new();
    let mut tri_ids: Vec<[usize; 3]> = Vec::with_capacity(mesh.tris.len());
    for tri in &mesh.tris {
        let mut ti = [0usize; 3];
        for k in 0..3 {
            let c = tri.v[k];
            let key = pos_key(c.p);
            let id = *ids.entry(key).or_insert_with(|| {
                let id = pos.len();
                pos.push(c.p);
                v_uv.push(c.uv);
                v_col.push(c.c);
                id
            });
            ti[k] = id;
        }
        tri_ids.push(ti);
    }
    let v_count = pos.len();
    let mut face_normals: Vec<V3> = Vec::with_capacity(mesh.tris.len());
    let mut vert_dir: Vec<V3> = vec![[0.0; 3]; v_count];
    let mut vert_faces: Vec<Vec<usize>> = vec![Vec::new(); v_count];
    let mut directed: std::collections::HashSet<(usize, usize)> =
        std::collections::HashSet::with_capacity(mesh.tris.len() * 3);
    let mut boundary: Vec<(usize, usize, usize)> = Vec::new();
    for (fi, tri) in mesh.tris.iter().enumerate() {
        let fnorm = face_normal(tri.v[0].p, tri.v[1].p, tri.v[2].p);
        face_normals.push(fnorm);
        let vi = tri_ids[fi];
        for k in 0..3 {
            let a = vi[k];
            let b = vi[(k + 1) % 3];
            let prev = vi[(k + 2) % 3];
            let e1 = norm(sub(pos[b], pos[a]), [1.0, 0.0, 0.0]);
            let e2 = norm(sub(pos[prev], pos[a]), [0.0, 0.0, 1.0]);
            let angle = dot(e1, e2).clamp(-1.0, 1.0).acos();
            vert_dir[a] = add(vert_dir[a], mul(fnorm, angle.max(0.05)));
            vert_faces[a].push(fi);
            directed.insert((a, b));
            boundary.push((a, b, tri.surface));
        }
    }
    let mut dirs: Vec<V3> = Vec::with_capacity(v_count);
    let mut scales: Vec<f32> = Vec::with_capacity(v_count);
    for i in 0..v_count {
        let d = if len_sq(vert_dir[i]) > 1e-10 {
            norm(vert_dir[i], [0.0, 1.0, 0.0])
        } else {
            [0.0, 1.0, 0.0]
        };
        dirs.push(d);
        let sc = if m.even_thickness && !vert_faces[i].is_empty() {
            let mut sum = 0.0;
            for fi in &vert_faces[i] {
                sum += dot(d, face_normals[*fi]).max(0.0);
            }
            let cos_avg = sum / vert_faces[i].len() as f32;
            if cos_avg > 0.25 {
                (1.0 / cos_avg).min(2.5)
            } else {
                1.0
            }
        } else {
            1.0
        };
        scales.push(sc);
    }
    let t = m.thickness * unit_factor(mesh);
    let off = m.offset;
    let shift_outer = t * (off + 1.0) * 0.5;
    let shift_inner = t * (off - 1.0) * 0.5;
    let flip_orientation = (t < 0.0) ^ m.flip_normals;

    let mut boundary_count = 0usize;
    for (a, b, _) in &boundary {
        if !directed.contains(&(*b, *a)) {
            boundary_count += 1;
        }
    }
    let shell_tris = if m.only_rim { 0 } else { mesh.tris.len() * 2 };
    let rim_tris = if m.fill_rim { boundary_count * 2 } else { 0 };
    if shell_tris + rim_tris > MAX_FACES || v_count * 2 > MAX_VERTS {
        return mesh.clone();
    }

    let outer_pos: Vec<V3> = (0..v_count)
        .map(|i| add(pos[i], mul(dirs[i], shift_outer * scales[i])))
        .collect();
    let inner_pos: Vec<V3> = (0..v_count)
        .map(|i| add(pos[i], mul(dirs[i], shift_inner * scales[i])))
        .collect();
    let outer_uv = v_uv.clone();
    let inner_uv = v_uv.clone();
    let outer_col = v_col.clone();
    let inner_col = v_col.clone();

    let mut out = Mesh {
        tris: Vec::with_capacity(shell_tris + rim_tris),
        surfaces: mesh.surfaces.clone(),
    };
    let new_shell_outer = off > 0.0;
    if !m.only_rim {
        for (fi, tri) in mesh.tris.iter().enumerate() {
            let vi = tri_ids[fi];
            let orig_surface = tri.surface;
            let shell_surface =
                surface_offset(orig_surface, m.material_offset, mesh.surfaces.len());
            let (outer_surface, inner_surface) = if new_shell_outer {
                (shell_surface, orig_surface)
            } else {
                (orig_surface, shell_surface)
            };
            let mut outer = [Corner::default(); 3];
            let mut inner = [Corner::default(); 3];
            for k in 0..3 {
                let c = tri.v[k];
                let id = vi[k];
                let sign = if flip_orientation { -1.0 } else { 1.0 };
                outer[k] = Corner {
                    p: outer_pos[id],
                    n: mul(c.n, sign),
                    c: outer_col[id],
                    uv: outer_uv[id],
                };
                inner[k] = Corner {
                    p: inner_pos[id],
                    n: mul(c.n, -sign),
                    c: inner_col[id],
                    uv: inner_uv[id],
                };
            }
            if flip_orientation {
                outer = [outer[2], outer[1], outer[0]];
                inner = [inner[0], inner[1], inner[2]];
            } else {
                inner = [inner[2], inner[1], inner[0]];
            }
            out.tris.push(Tri {
                v: outer,
                surface: outer_surface,
            });
            out.tris.push(Tri {
                v: inner,
                surface: inner_surface,
            });
        }
    }
    if m.fill_rim {
        for &(a, b, orig_surface) in &boundary {
            if directed.contains(&(b, a)) {
                continue;
            }
            let surface = surface_offset(orig_surface, m.rim_material_offset, mesh.surfaces.len());
            let oa = Corner {
                p: outer_pos[a],
                n: [0.0; 3],
                c: outer_col[a],
                uv: outer_uv[a],
            };
            let ob = Corner {
                p: outer_pos[b],
                n: [0.0; 3],
                c: outer_col[b],
                uv: outer_uv[b],
            };
            let ia = Corner {
                p: inner_pos[a],
                n: [0.0; 3],
                c: inner_col[a],
                uv: inner_uv[a],
            };
            let ib = Corner {
                p: inner_pos[b],
                n: [0.0; 3],
                c: inner_col[b],
                uv: inner_uv[b],
            };
            let mut quad = if !flip_orientation {
                [ob, oa, ia, ib]
            } else {
                [oa, ob, ib, ia]
            };
            let fnorm = face_normal(quad[0].p, quad[1].p, quad[2].p);
            for c in &mut quad {
                c.n = fnorm;
            }
            out.tris.push(Tri {
                v: [quad[0], quad[1], quad[2]],
                surface,
            });
            out.tris.push(Tri {
                v: [quad[0], quad[2], quad[3]],
                surface,
            });
        }
    }
    out
}

// ── Array ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
pub(super) struct Mat {
    pub(super) m: [[f32; 4]; 4],
}

impl Mat {
    pub(super) fn identity() -> Self {
        Self {
            m: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }
    fn translate(t: V3) -> Self {
        let mut r = Self::identity();
        r.m[3][0] = t[0];
        r.m[3][1] = t[1];
        r.m[3][2] = t[2];
        r
    }
    fn scale(s: f32) -> Self {
        let mut r = Self::identity();
        r.m[0][0] = s;
        r.m[1][1] = s;
        r.m[2][2] = s;
        r
    }
    fn rot_x(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        let mut r = Self::identity();
        r.m[1][1] = c;
        r.m[1][2] = s;
        r.m[2][1] = -s;
        r.m[2][2] = c;
        r
    }
    fn rot_y(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        let mut r = Self::identity();
        r.m[0][0] = c;
        r.m[0][2] = -s;
        r.m[2][0] = s;
        r.m[2][2] = c;
        r
    }
    fn rot_z(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        let mut r = Self::identity();
        r.m[0][0] = c;
        r.m[0][1] = s;
        r.m[1][0] = -s;
        r.m[1][1] = c;
        r
    }
    pub(super) fn mul(self, b: Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += self.m[i][k] * b.m[k][j];
                }
                out[i][j] = sum;
            }
        }
        Self { m: out }
    }
    pub(super) fn point(self, p: V3) -> V3 {
        [
            p[0] * self.m[0][0] + p[1] * self.m[1][0] + p[2] * self.m[2][0] + self.m[3][0],
            p[0] * self.m[0][1] + p[1] * self.m[1][1] + p[2] * self.m[2][1] + self.m[3][1],
            p[0] * self.m[0][2] + p[1] * self.m[1][2] + p[2] * self.m[2][2] + self.m[3][2],
        ]
    }
    pub(super) fn normal(self, n: V3) -> V3 {
        [
            n[0] * self.m[0][0] + n[1] * self.m[1][0] + n[2] * self.m[2][0],
            n[0] * self.m[0][1] + n[1] * self.m[1][1] + n[2] * self.m[2][1],
            n[0] * self.m[0][2] + n[1] * self.m[1][2] + n[2] * self.m[2][2],
        ]
    }
    fn det3(self) -> f32 {
        let a = self.m;
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
            - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    }
    /// Inverse of the row-vector affine transform `p' = p * self`.
    pub(super) fn inverse(self) -> Option<Self> {
        let a = self.m;
        let det = self.det3();
        if !det.is_finite() || det.abs() < 1e-8 {
            return None;
        }
        let inv_det = 1.0 / det;
        let c = [
            [
                (a[1][1] * a[2][2] - a[1][2] * a[2][1]) * inv_det,
                (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * inv_det,
                (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * inv_det,
            ],
            [
                (a[1][2] * a[2][0] - a[1][0] * a[2][2]) * inv_det,
                (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * inv_det,
                (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * inv_det,
            ],
            [
                (a[1][0] * a[2][1] - a[1][1] * a[2][0]) * inv_det,
                (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * inv_det,
                (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * inv_det,
            ],
        ];
        let mut out = Self::identity();
        for i in 0..3 {
            for j in 0..3 {
                out.m[i][j] = c[i][j];
            }
        }
        // Inverse translation: -(t * L^-1).
        for j in 0..3 {
            out.m[3][j] = -(a[3][0] * c[0][j] + a[3][1] * c[1][j] + a[3][2] * c[2][j]);
        }
        out.m.iter().flatten().all(|v| v.is_finite()).then_some(out)
    }
}

/// Row-vector world matrix from a draw's `params` (matching `gpu::model_matrix`).
pub(super) fn draw_world(draw: &Draw) -> Option<Mat> {
    let p = &draw.params;
    let t = [p[0][0], p[0][1], p[0][2]];
    let mut s = [p[1][0], p[1][1], p[1][2]];
    let rot = [p[2][0], p[2][1], p[2][2]];
    if !t
        .iter()
        .chain(s.iter())
        .chain(rot.iter())
        .all(|v| v.is_finite())
    {
        return None;
    }
    // A default/zero scale behaves as identity (guards singular matrices).
    for v in &mut s {
        if v.abs() < 1e-8 {
            *v = 1.0;
        }
    }
    let (sx, cx) = rot[0].sin_cos();
    let (sy, cy) = rot[1].sin_cos();
    let (sz, cz) = rot[2].sin_cos();
    // Rows of Rz * Ry * Rx (same as gpu::rotation).
    let r = [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ];
    let mut m = Mat::identity();
    for i in 0..3 {
        for j in 0..3 {
            // Row-vector linear part = diag(s) * R^T.
            m.m[i][j] = s[i] * r[j][i];
        }
        m.m[3][i] = t[i];
    }
    Some(m)
}

fn resolve_target(
    m: &Mod,
    unit: f32,
    requester: Option<&Mat>,
    scene: &[(u64, Vec<Draw>)],
) -> Option<Mesh> {
    if m.target_source == 0 {
        let requester = requester?;
        let inv = requester.inverse()?;
        let draws = scene
            .iter()
            .find(|(id, _)| *id == m.target_layer.max(0) as u64)
            .map(|(_, draws)| draws)?;
        let mut tris = Vec::new();
        let mut surfaces = Vec::new();
        for draw in draws {
            if draw.mesh.len() < 3 {
                continue;
            }
            let Some(world) = draw_world(draw) else {
                continue;
            };
            let rel = world.mul(inv);
            let flip = rel.det3() < 0.0;
            let surface = surfaces.len();
            let start = tris.len();
            for (ti, tri) in draw.mesh.chunks_exact(3).enumerate() {
                if tris.len() >= MAX_FACES {
                    return None;
                }
                let mut v = [Corner::default(); 3];
                for k in 0..3 {
                    let m = tri[k];
                    v[k] = Corner {
                        p: rel.point([m[0], m[1], m[2]]),
                        n: norm(rel.normal([m[3], m[4], m[5]]), [0.0, 1.0, 0.0]),
                        c: [m[6], m[7], m[8], m[9]],
                        uv: draw.uv.get(ti * 3 + k).copied().unwrap_or([0.0, 0.0]),
                    };
                }
                if flip {
                    v.swap(1, 2);
                }
                if !v.iter().all(|c| c.p.iter().all(|x| x.is_finite())) {
                    continue;
                }
                tris.push(Tri { v, surface });
            }
            if tris.len() > start {
                surfaces.push(Surface {
                    template: draw.clone(),
                });
            }
        }
        if tris.is_empty() {
            return None;
        }
        recalc_tri_normals(&mut tris);
        Some(Mesh { tris, surfaces })
    } else {
        let tris = build_builtin_target(m, unit)?;
        Some(Mesh {
            tris,
            surfaces: Vec::new(),
        })
    }
}

fn build_builtin_target(m: &Mod, unit: f32) -> Option<Vec<Tri>> {
    let mut tris = primitive_tris(m.target_primitive, unit)?;
    let d2r = std::f32::consts::PI / 180.0;
    let rot = Mat::rot_x(m.target_rot[0] * d2r)
        .mul(Mat::rot_y(m.target_rot[1] * d2r))
        .mul(Mat::rot_z(m.target_rot[2] * d2r));
    let s = m.target_scale;
    let det_neg = s[0] * s[1] * s[2] < 0.0;
    let t = mul(m.target_pos, unit);
    for tri in &mut tris {
        for c in &mut tri.v {
            let scaled = [c.p[0] * s[0], c.p[1] * s[1], c.p[2] * s[2]];
            c.p = add(rot.point(scaled), t);
        }
        if det_neg {
            tri.v.swap(1, 2);
        }
    }
    recalc_tri_normals(&mut tris);
    Some(tris)
}

fn apply_array(mesh: &Mesh, m: &Mod) -> Mesh {
    let mut count = m.count.clamp(1, 200) as usize;
    if count <= 1 || mesh.tris.is_empty() {
        return mesh.clone();
    }
    let Some((bmin, bmax)) = mesh.bounds() else {
        return mesh.clone();
    };
    let unit = unit_factor(mesh);
    let ext = sub(bmax, bmin);
    let center = mul(add(bmin, bmax), 0.5);
    let rel = if m.use_rel {
        [m.rel[0] * ext[0], m.rel[1] * ext[1], m.rel[2] * ext[2]]
    } else {
        [0.0; 3]
    };
    let cst = if m.use_const {
        mul(m.cst, unit)
    } else {
        [0.0; 3]
    };
    let step_offset = add(rel, cst);
    let sc = if m.scale.abs() < 1e-4 {
        if m.scale < 0.0 { -1e-4 } else { 1e-4 }
    } else {
        m.scale
    };
    let has_rot_or_scale = m.rot.iter().any(|r| r.abs() > 1e-4) || (sc - 1.0).abs() > 1e-4;
    let step = if has_rot_or_scale {
        let d2r = std::f32::consts::PI / 180.0;
        Mat::translate(mul(center, -1.0))
            .mul(Mat::scale(sc))
            .mul(Mat::rot_x(m.rot[0] * d2r))
            .mul(Mat::rot_y(m.rot[1] * d2r))
            .mul(Mat::rot_z(m.rot[2] * d2r))
            .mul(Mat::translate(add(center, step_offset)))
    } else {
        Mat::translate(step_offset)
    };
    let base = mesh.tris.len();
    count = count.min((MAX_FACES / base).max(1));
    if base * count > MAX_FACES {
        return mesh.clone();
    }
    let mut out = Mesh {
        tris: Vec::with_capacity(base * count),
        surfaces: mesh.surfaces.clone(),
    };
    let mut cur = Mat::identity();
    for c in 0..count {
        for tri in &mesh.tris {
            let mut v = tri.v;
            for corner in &mut v {
                corner.p = cur.point(corner.p);
                if has_rot_or_scale {
                    corner.n = norm(cur.normal(corner.n), corner.n);
                }
            }
            out.tris.push(Tri {
                v,
                surface: tri.surface,
            });
        }
        cur = if has_rot_or_scale {
            cur.mul(step)
        } else {
            Mat::translate(mul(step_offset, (c + 1) as f32))
        };
    }
    if m.array_merge && m.array_merge_threshold > 1e-6 && count > 1 {
        weld_positions(&mut out.tris, m.array_merge_threshold * unit);
    }
    if has_rot_or_scale || m.array_merge {
        out.recalc_normals();
    }
    out
}

fn weld_positions(tris: &mut Vec<Tri>, threshold: f32) {
    let cell = threshold.max(1e-5);
    let inv = 1.0 / cell;
    let t2 = cell * cell;
    let mut buckets: HashMap<(i64, i64, i64), Vec<V3>> = HashMap::new();
    let mut remap: Vec<V3> = Vec::new();
    let mut degenerate = Vec::with_capacity(tris.len());
    degenerate.resize(tris.len(), false);
    for (ti, tri) in tris.iter_mut().enumerate() {
        let mut ids = [0usize; 3];
        for k in 0..3 {
            let p = tri.v[k].p;
            let gx = (p[0] * inv).floor() as i64;
            let gy = (p[1] * inv).floor() as i64;
            let gz = (p[2] * inv).floor() as i64;
            let mut found = None;
            'search: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(list) = buckets.get(&(gx + dx, gy + dy, gz + dz)) {
                            for &cand in list {
                                if len_sq(sub(p, cand)) <= t2 {
                                    found = Some(cand);
                                    break 'search;
                                }
                            }
                        }
                    }
                }
            }
            let rep = if let Some(rep) = found {
                rep
            } else {
                buckets.entry((gx, gy, gz)).or_default().push(p);
                p
            };
            // Identify the representative by its position key.
            let id = if let Some(pos) = remap.iter().position(|q| pos_key(*q) == pos_key(rep)) {
                pos
            } else {
                remap.push(rep);
                remap.len() - 1
            };
            ids[k] = id;
            tri.v[k].p = rep;
        }
        if ids[0] == ids[1] || ids[1] == ids[2] || ids[2] == ids[0] {
            degenerate[ti] = true;
        }
    }
    let mut i = 0;
    tris.retain(|_| {
        let keep = !degenerate[i];
        i += 1;
        keep
    });
}

// ── Subdivision ─────────────────────────────────────────────────────────────

fn apply_subdivision(mesh: &Mesh, m: &Mod) -> Mesh {
    let catmull = m.kind == Kind::SubdivisionCatmullClark;
    let levels = m.levels.clamp(1, 4);
    let mut cur = mesh.clone();
    cur.recalc_normals();
    for _ in 0..levels {
        let next_tris = cur.tris.len().saturating_mul(6);
        if next_tris == 0 || next_tris > MAX_FACES {
            break;
        }
        let Some(next) = subdivide_one(&cur, catmull, m.keep_corners) else {
            break;
        };
        cur = next;
    }
    cur
}

fn subdivide_one(src: &Mesh, catmull: bool, keep_corners: bool) -> Option<Mesh> {
    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut verts: Vec<V3> = Vec::new();
    let mut tri_ids: Vec<[usize; 3]> = Vec::with_capacity(src.tris.len());
    for tri in &src.tris {
        let mut ti = [0usize; 3];
        for k in 0..3 {
            let key = pos_key(tri.v[k].p);
            let id = *ids.entry(key).or_insert_with(|| {
                let id = verts.len();
                verts.push(tri.v[k].p);
                id
            });
            ti[k] = id;
        }
        tri_ids.push(ti);
    }
    let orig_v = verts.len();
    let orig_f = src.tris.len();
    let mut edge_faces: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    let mut v_faces: Vec<Vec<usize>> = vec![Vec::new(); orig_v];
    let mut v_edges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); orig_v];
    let mut face_points: Vec<V3> = Vec::with_capacity(orig_f);
    let mut face_uvs: Vec<[f32; 2]> = Vec::with_capacity(orig_f);
    for (fi, tri) in src.tris.iter().enumerate() {
        let vi = tri_ids[fi];
        let mut psum = [0.0f32; 3];
        let mut uvsum = [0.0f32; 2];
        for k in 0..3 {
            let v = vi[k];
            psum = add(psum, verts[v]);
            uvsum[0] += tri.v[k].uv[0];
            uvsum[1] += tri.v[k].uv[1];
            v_faces[v].push(fi);
            let vn = vi[(k + 1) % 3];
            let key = if v < vn { (v, vn) } else { (vn, v) };
            edge_faces.entry(key).or_default().push(fi);
            if !v_edges[v].contains(&key) {
                v_edges[v].push(key);
            }
            if !v_edges[vn].contains(&key) {
                v_edges[vn].push(key);
            }
        }
        face_points.push(mul(psum, 1.0 / 3.0));
        face_uvs.push([uvsum[0] / 3.0, uvsum[1] / 3.0]);
    }
    let edge_count = edge_faces.len();
    if orig_v + orig_f + edge_count > MAX_VERTS {
        return None;
    }

    let mut new_verts = verts.clone();
    if catmull {
        for vi in 0..orig_v {
            if v_faces[vi].len() < 2 || v_edges[vi].len() < 2 {
                continue;
            }
            let mut avg_m = [0.0f32; 3];
            let mut boundary_others = Vec::new();
            for &key in &v_edges[vi] {
                let (a, b) = key;
                avg_m = add(avg_m, mul(add(verts[a], verts[b]), 0.5));
                if edge_faces.get(&key).is_some_and(|l| l.len() == 1) {
                    boundary_others.push(if a == vi { b } else { a });
                }
            }
            if boundary_others.is_empty() {
                let k = v_faces[vi].len();
                if k >= 3 && v_edges[vi].len() == k {
                    let mut avg_f = [0.0f32; 3];
                    for &fi in &v_faces[vi] {
                        avg_f = add(avg_f, face_points[fi]);
                    }
                    avg_f = mul(avg_f, 1.0 / k as f32);
                    avg_m = mul(avg_m, 1.0 / v_edges[vi].len() as f32);
                    let kf = k as f32;
                    new_verts[vi] = mul(
                        add(add(avg_f, mul(avg_m, 2.0)), mul(verts[vi], kf - 3.0)),
                        1.0 / kf,
                    );
                }
            } else if boundary_others.len() == 2 && !keep_corners {
                new_verts[vi] = add(
                    mul(verts[vi], 0.75),
                    mul(
                        add(verts[boundary_others[0]], verts[boundary_others[1]]),
                        0.125,
                    ),
                );
            }
        }
    }

    let mut face_point_ids = Vec::with_capacity(orig_f);
    for fp in &face_points {
        face_point_ids.push(new_verts.len());
        new_verts.push(*fp);
    }
    let mut edge_point_ids: HashMap<(usize, usize), usize> = HashMap::with_capacity(edge_count);
    for (&key, faces) in &edge_faces {
        let (v0, v1) = key;
        let ep = if catmull && faces.len() == 2 {
            let mut p = add(verts[v0], verts[v1]);
            p = add(p, face_points[faces[0]]);
            p = add(p, face_points[faces[1]]);
            mul(p, 0.25)
        } else {
            mul(add(verts[v0], verts[v1]), 0.5)
        };
        let id = new_verts.len();
        new_verts.push(ep);
        edge_point_ids.insert(key, id);
    }

    let mut out = Mesh {
        tris: Vec::with_capacity(orig_f * 6),
        surfaces: src.surfaces.clone(),
    };
    for (fi, tri) in src.tris.iter().enumerate() {
        let vi = tri_ids[fi];
        let fp = face_point_ids[fi];
        let uv_f = face_uvs[fi];
        let mut avg_col = [0.0f32; 4];
        for k in 0..3 {
            for ch in 0..4 {
                avg_col[ch] += tri.v[k].c[ch] / 3.0;
            }
        }
        for k in 0..3 {
            let cur = vi[k];
            let next = vi[(k + 1) % 3];
            let prev = vi[(k + 2) % 3];
            let uv_cur = tri.v[k].uv;
            let uv_next = tri.v[(k + 1) % 3].uv;
            let uv_prev = tri.v[(k + 2) % 3].uv;
            let col_cur = tri.v[k].c;
            let col_next = tri.v[(k + 1) % 3].c;
            let col_prev = tri.v[(k + 2) % 3].c;
            let e_next = edge_point_ids[&if cur < next { (cur, next) } else { (next, cur) }];
            let e_prev = edge_point_ids[&if prev < cur { (prev, cur) } else { (cur, prev) }];
            let mix = |a: [f32; 4], b: [f32; 4]| {
                [
                    (a[0] + b[0]) * 0.5,
                    (a[1] + b[1]) * 0.5,
                    (a[2] + b[2]) * 0.5,
                    (a[3] + b[3]) * 0.5,
                ]
            };
            let c0 = Corner {
                p: new_verts[cur],
                n: [0.0; 3],
                c: col_cur,
                uv: uv_cur,
            };
            let c1 = Corner {
                p: new_verts[e_next],
                n: [0.0; 3],
                c: mix(col_cur, col_next),
                uv: [
                    (uv_cur[0] + uv_next[0]) * 0.5,
                    (uv_cur[1] + uv_next[1]) * 0.5,
                ],
            };
            let c2 = Corner {
                p: new_verts[fp],
                n: [0.0; 3],
                c: avg_col,
                uv: uv_f,
            };
            let c3 = Corner {
                p: new_verts[e_prev],
                n: [0.0; 3],
                c: mix(col_prev, col_cur),
                uv: [
                    (uv_prev[0] + uv_cur[0]) * 0.5,
                    (uv_prev[1] + uv_cur[1]) * 0.5,
                ],
            };
            out.tris.push(Tri {
                v: [c0, c1, c2],
                surface: tri.surface,
            });
            out.tris.push(Tri {
                v: [c0, c2, c3],
                surface: tri.surface,
            });
        }
    }
    out.recalc_normals();
    Some(out)
}

// ── Simple Deform (Twist / Bend / Taper / Stretch) ──────────────────────────

fn apply_simple_deform(mesh: &Mesh, m: &Mod) -> Mesh {
    if mesh.tris.is_empty() {
        return mesh.clone();
    }
    // Fields repurposed while parsing `SimpleDeform`:
    // count = mode, levels = axis, thickness = angle deg, offset = factor,
    // rot[0..2] = limit min/max, rel[0..3] = lock X/Y/Z.
    let mode = m.count.clamp(0, 3);
    let axis = m.levels.clamp(0, 2);
    let lock_x = m.rel[0] > 0.5;
    let lock_y = m.rel[1] > 0.5;
    let lock_z = m.rel[2] > 0.5;
    let (lock_u, lock_v) = match axis {
        0 => (lock_y, lock_z),
        1 => (lock_z, lock_x),
        _ => (lock_x, lock_y),
    };
    let to_canon = |p: V3| -> (f32, f32, f32) {
        match axis {
            0 => (p[1], p[2], p[0]),
            1 => (p[2], p[0], p[1]),
            _ => (p[0], p[1], p[2]),
        }
    };
    let from_canon = |u: f32, v: f32, w: f32| -> V3 {
        match axis {
            0 => [w, u, v],
            1 => [v, w, u],
            _ => [u, v, w],
        }
    };
    let mut u_min = f32::MAX;
    let mut u_max = f32::MIN;
    let mut w_min = f32::MAX;
    let mut w_max = f32::MIN;
    for tri in &mesh.tris {
        for c in &tri.v {
            let (u, _, w) = to_canon(c.p);
            u_min = u_min.min(u);
            u_max = u_max.max(u);
            w_min = w_min.min(w);
            w_max = w_max.max(w);
        }
    }
    let lim_min = m.rot[0].clamp(0.0, 1.0);
    let lim_max = m.rot[1].clamp(lim_min, 1.0);
    let angle_rad = m.thickness * std::f32::consts::PI / 180.0;
    let factor = m.offset;

    let mut out = mesh.clone();
    for tri in &mut out.tris {
        for c in &mut tri.v {
            let (u, v, w) = to_canon(c.p);
            let np = match mode {
                0 => {
                    // Twist
                    let w_span = w_max - w_min;
                    if w_span < 1e-6 || angle_rad.abs() < 1e-6 {
                        c.p
                    } else {
                        let lo = w_min + lim_min * w_span;
                        let hi = w_min + lim_max * w_span;
                        let center = 0.5 * (lo + hi);
                        let active_span = (hi - lo).max(1e-6);
                        let w_clamped = w.clamp(lo, hi);
                        let s = (w_clamped - center) / active_span;
                        let theta = angle_rad * s;
                        let (sin, cos) = theta.sin_cos();
                        let nu = if lock_u { u } else { u * cos - v * sin };
                        let nv = if lock_v { v } else { u * sin + v * cos };
                        from_canon(nu, nv, w)
                    }
                }
                1 => {
                    // Bend
                    let u_span = u_max - u_min;
                    if u_span < 1e-6 || angle_rad.abs() < 1e-5 {
                        c.p
                    } else {
                        let lo = u_min + lim_min * u_span;
                        let hi = u_min + lim_max * u_span;
                        let center = 0.5 * (lo + hi);
                        let active_span = (hi - lo).max(1e-6);
                        let k = angle_rad / active_span;
                        let radius = 1.0 / k;
                        let u_clamped = u.clamp(lo, hi);
                        let u_rem = u - u_clamped;
                        let du = u_clamped - center;
                        let theta = du * k;
                        let (s_t, c_t) = theta.sin_cos();
                        let nu = center + (radius - v) * s_t + u_rem * c_t;
                        let nv = radius - (radius - v) * c_t + u_rem * s_t;
                        from_canon(nu, nv, w)
                    }
                }
                2 => {
                    // Taper
                    let w_span = w_max - w_min;
                    if w_span < 1e-6 {
                        c.p
                    } else {
                        let lo = w_min + lim_min * w_span;
                        let hi = w_min + lim_max * w_span;
                        let center = 0.5 * (lo + hi);
                        let active_span = (hi - lo).max(1e-6);
                        let w_clamped = w.clamp(lo, hi);
                        let s_norm = ((w_clamped - center) / active_span) * 2.0;
                        let sc = 1.0 + factor * s_norm;
                        let nu = if lock_u { u } else { u * sc };
                        let nv = if lock_v { v } else { v * sc };
                        from_canon(nu, nv, w)
                    }
                }
                _ => {
                    // Stretch
                    let w_span = w_max - w_min;
                    if w_span < 1e-6 {
                        c.p
                    } else {
                        let lo = w_min + lim_min * w_span;
                        let hi = w_min + lim_max * w_span;
                        let center = 0.5 * (lo + hi);
                        let active_span = (hi - lo).max(1e-6);
                        let w_clamped = w.clamp(lo, hi);
                        let w_rem = w - w_clamped;
                        let dw = w_clamped - center;
                        let s_norm = (dw / active_span) * 2.0;
                        let sc_uv = (1.0 + (s_norm * s_norm - 1.0) * factor).max(0.01);
                        let nu = if lock_u { u } else { u * sc_uv };
                        let nv = if lock_v { v } else { v * sc_uv };
                        let nw = center + dw * (1.0 + factor) + w_rem;
                        from_canon(nu, nv, nw)
                    }
                }
            };
            c.p = np;
        }
    }
    out.recalc_normals();
    out
}

// ── Displace + procedural textures ──────────────────────────────────────────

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

fn perm(i: usize) -> i32 {
    PERM[i & 255] as i32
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
    (if (h & 1) == 0 { u } else { -u }) + (if (h & 2) == 0 { v } else { -v })
}
fn perlin(p: V3) -> f32 {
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
    let fx = p[0] - ix as f32;
    let fy = p[1] - iy as f32;
    let fz = p[2] - iz as f32;
    let u = fade(fx);
    let v = fade(fy);
    let w = fade(fz);
    let x = (ix & 255) as usize;
    let y = (iy & 255) as usize;
    let z = (iz & 255) as usize;
    let a = perm(x) + y as i32;
    let aa = perm(a as usize) + z as i32;
    let ab = perm((a + 1) as usize) + z as i32;
    let b = perm(x + 1) + y as i32;
    let ba = perm(b as usize) + z as i32;
    let bb = perm((b + 1) as usize) + z as i32;
    let res = lerp(
        lerp(
            lerp(
                grad(perm(aa as usize), fx, fy, fz),
                grad(perm(ba as usize), fx - 1.0, fy, fz),
                u,
            ),
            lerp(
                grad(perm(ab as usize), fx, fy - 1.0, fz),
                grad(perm(bb as usize), fx - 1.0, fy - 1.0, fz),
                u,
            ),
            v,
        ),
        lerp(
            lerp(
                grad(perm((aa + 1) as usize), fx, fy, fz - 1.0),
                grad(perm((ba + 1) as usize), fx - 1.0, fy, fz - 1.0),
                u,
            ),
            lerp(
                grad(perm((ab + 1) as usize), fx, fy - 1.0, fz - 1.0),
                grad(perm((bb + 1) as usize), fx - 1.0, fy - 1.0, fz - 1.0),
                u,
            ),
            v,
        ),
        w,
    );
    (res * 0.5 + 0.5).clamp(0.0, 1.0)
}
fn fractal_noise(p: V3, detail: f32, roughness: f32, lacunarity: f32) -> f32 {
    let octaves = detail.clamp(0.0, 12.0) + 1.0;
    let full = octaves.floor() as i32;
    let frac = octaves - full as f32;
    let mut amp = 1.0f32;
    let mut freq = 1.0f32;
    let mut sum = 0.0f32;
    let mut max_amp = 0.0f32;
    for _ in 0..full {
        sum += perlin(mul(p, freq)) * amp;
        max_amp += amp;
        freq *= lacunarity;
        amp *= roughness;
    }
    if frac > 1e-4 {
        let partial = amp * frac;
        sum += perlin(mul(p, freq)) * partial;
        max_amp += partial;
    }
    let val = if max_amp > 1e-6 { sum / max_amp } else { sum };
    val.clamp(0.0, 1.0)
}
fn hash21(x: i32, y: i32) -> f32 {
    let mut n = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263));
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}
fn voronoi_f1(x: f32, y: f32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let fx = x - xi as f32;
    let fy = y - yi as f32;
    let mut d1 = 8.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let cx = xi + dx;
            let cy = yi + dy;
            let ox = dx as f32 + hash21(cx, cy);
            let oy = dy as f32 + hash21(cx + 17, cy + 53);
            let ddx = ox - fx;
            let ddy = oy - fy;
            let d = (ddx * ddx + ddy * ddy).sqrt();
            if d < d1 {
                d1 = d;
            }
        }
    }
    d1.clamp(0.0, 1.0)
}

fn sample_image_height(img: Option<&image::RgbaImage>, u: f32, v: f32) -> f32 {
    let Some(img) = img else {
        return 0.5;
    };
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return 0.5;
    }
    let wu = u - u.floor();
    let wv = v - v.floor();
    let px = wu * (w - 1) as f32;
    let py = wv * (h - 1) as f32;
    let x0 = (px.floor() as u32).min(w - 1);
    let y0 = (py.floor() as u32).min(h - 1);
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = px - x0 as f32;
    let ty = py - y0 as f32;
    let lum = |x: u32, y: u32| -> f32 {
        let p = img.get_pixel(x, y);
        (p[0] as f32 / 255.0) * 0.2126
            + (p[1] as f32 / 255.0) * 0.7152
            + (p[2] as f32 / 255.0) * 0.0722
    };
    let a = lerp(lum(x0, y0), lum(x1, y0), tx);
    let b = lerp(lum(x0, y1), lum(x1, y1), tx);
    lerp(a, b, ty).clamp(0.0, 1.0)
}

#[derive(Default)]
struct ImageCache {
    entries: Vec<(String, Option<Arc<image::RgbaImage>>)>,
    bytes: usize,
}

impl ImageCache {
    fn load(
        &mut self,
        raw: &str,
        maps: &BTreeMap<String, String>,
    ) -> Option<Arc<image::RgbaImage>> {
        let key = raw.trim();
        if key.is_empty() {
            return None;
        }
        if let Some((_, image)) = self.entries.iter().find(|(k, _)| k == key) {
            return image.clone();
        }
        // Only resolved paths supplied by the adapter map may be opened.
        let resolved = maps.get(raw).or_else(|| maps.get(key))?;
        let image = super::assets::read(Path::new(resolved.as_str()))
            .ok()
            .and_then(|bytes| super::decode(&bytes).ok());
        if let Some(image) = &image
            && self.entries.len() < 32
            && self.bytes + image.len() <= IMAGE_CACHE_BYTES
        {
            self.bytes += image.len();
            self.entries.push((key.to_owned(), Some(image.clone())));
        } else if image.is_none() && self.entries.len() < 32 {
            self.entries.push((key.to_owned(), None));
        }
        image
    }
}

fn apply_displace(
    mesh: &Mesh,
    m: &Mod,
    maps: &BTreeMap<String, String>,
    images: &mut ImageCache,
) -> Mesh {
    if mesh.tris.is_empty() || m.displace_strength.abs() < 1e-6 {
        return mesh.clone();
    }
    let unit = unit_factor(mesh);
    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut pos: Vec<V3> = Vec::new();
    let mut uv_sum: Vec<[f32; 2]> = Vec::new();
    let mut uv_count: Vec<u32> = Vec::new();
    let mut tri_ids: Vec<[usize; 3]> = Vec::with_capacity(mesh.tris.len());
    for tri in &mesh.tris {
        let mut ti = [0usize; 3];
        for k in 0..3 {
            let c = tri.v[k];
            let key = pos_key(c.p);
            let id = *ids.entry(key).or_insert_with(|| {
                let id = pos.len();
                pos.push(c.p);
                uv_sum.push([0.0; 2]);
                uv_count.push(0);
                id
            });
            uv_sum[id][0] += c.uv[0];
            uv_sum[id][1] += c.uv[1];
            uv_count[id] += 1;
            ti[k] = id;
        }
        tri_ids.push(ti);
    }
    let v_count = pos.len();
    let mut nsum: Vec<V3> = vec![[0.0; 3]; v_count];
    for (fi, tri) in mesh.tris.iter().enumerate() {
        let n = cross(sub(tri.v[1].p, tri.v[0].p), sub(tri.v[2].p, tri.v[0].p));
        for k in 0..3 {
            nsum[tri_ids[fi][k]] = add(nsum[tri_ids[fi][k]], n);
        }
    }
    let vnorm: Vec<V3> = nsum.iter().map(|n| norm(*n, [0.0, 1.0, 0.0])).collect();
    let vuv: Vec<[f32; 2]> = (0..v_count)
        .map(|i| {
            if uv_count[i] > 0 {
                [
                    uv_sum[i][0] / uv_count[i] as f32,
                    uv_sum[i][1] / uv_count[i] as f32,
                ]
            } else {
                [0.0, 0.0]
            }
        })
        .collect();
    let img = if m.displace_texture == 4 {
        images.load(&m.displace_image, maps)
    } else {
        None
    };
    let scale = m.displace_scale.max(0.01);
    let detail = m.displace_detail.clamp(0.0, 8.0);
    let offset = m.displace_offset;
    let is_uv = m.displace_coord == 1;
    let mut moved: Vec<V3> = Vec::with_capacity(v_count);
    for i in 0..v_count {
        let orig = pos[i];
        let coord = if is_uv {
            [vuv[i][0], vuv[i][1], 0.0]
        } else {
            // Upstream evaluates textures in raw model units; convert the
            // draw-space position back to raw units for frequency parity.
            mul(orig, 1.0 / unit)
        };
        let h = match m.displace_texture {
            1 => voronoi_f1(
                coord[0] * scale + offset[0],
                coord[1] * scale + offset[1] + coord[2] * scale * 0.37,
            ),
            2 => {
                let p = add(mul(coord, scale), offset);
                let dist = fractal_noise(mul(p, 0.5), detail.min(3.0), 0.5, 2.0) * (detail * 0.8);
                0.5 + 0.5 * ((p[0] + p[1] + p[2]) * std::f32::consts::PI + dist).sin()
            }
            3 => {
                let p = add(mul(coord, scale), offset);
                let ix = p[0].floor() as i32;
                let iy = p[1].floor() as i32;
                let iz = if is_uv { 0 } else { p[2].floor() as i32 };
                if (ix + iy + iz) & 1 == 0 { 1.0 } else { 0.0 }
            }
            4 => {
                let mult = if is_uv { 1.0 } else { 0.5 * scale };
                sample_image_height(
                    img.as_deref(),
                    coord[0] * mult + offset[0],
                    coord[1] * mult + offset[1],
                )
            }
            _ => fractal_noise(add(mul(coord, scale), offset), detail, 0.5, 2.0),
        };
        let dir = match m.displace_direction {
            1 => [1.0, 0.0, 0.0],
            2 => [0.0, 1.0, 0.0],
            3 => [0.0, 0.0, 1.0],
            _ => vnorm[i],
        };
        moved.push(add(
            orig,
            mul(dir, (h - m.displace_midlevel) * m.displace_strength * unit),
        ));
    }
    let mut out = mesh.clone();
    for (fi, tri) in out.tris.iter_mut().enumerate() {
        for k in 0..3 {
            tri.v[k].p = moved[tri_ids[fi][k]];
        }
    }
    out.recalc_normals();
    out
}

// ── Lattice FFD (D3DMeshDeformVideoEffect / MeshModifierType.Lattice) ───────

fn unit_factor(mesh: &Mesh) -> f32 {
    let raw = mesh
        .surfaces
        .first()
        .map(|s| s.template.extra.unit)
        .unwrap_or(0.0);
    if raw == 0.0 { 1.0 } else { raw.max(1e-5) }
}

fn axis_weights(
    t: f32,
    count: i32,
    interp: i32,
    indices: &mut [usize; 4],
    weights: &mut [f32; 4],
) -> usize {
    if count <= 1 {
        indices[0] = 0;
        weights[0] = 1.0;
        return 1;
    }
    let count = count as usize;
    let scaled = t.clamp(0.0, 1.0) * (count - 1) as f32;
    let seg = (scaled.floor() as isize).clamp(0, count as isize - 2) as usize;
    let f = scaled - seg as f32;
    if interp == 0 || (interp == 1 && count == 2) {
        indices[0] = seg;
        indices[1] = seg + 1;
        weights[0] = 1.0 - f;
        weights[1] = f;
        return 2;
    }
    let f2 = f * f;
    let f3 = f2 * f;
    if interp == 2 {
        let i0 = (seg as isize - 1).clamp(0, count as isize - 1) as usize;
        let i1 = seg;
        let i2 = seg + 1;
        let i3 = (seg as isize + 2).clamp(0, count as isize - 1) as usize;
        let omf = 1.0 - f;
        indices[0] = i0;
        indices[1] = i1;
        indices[2] = i2;
        indices[3] = i3;
        weights[0] = omf * omf * omf / 6.0;
        weights[1] = (3.0 * f3 - 6.0 * f2 + 4.0) / 6.0;
        weights[2] = (-3.0 * f3 + 3.0 * f2 + 3.0 * f + 1.0) / 6.0;
        weights[3] = f3 / 6.0;
        return 4;
    }
    // Catmull-Rom with reflected phantom endpoints.
    let c0 = 0.5 * (-f + 2.0 * f2 - f3);
    let c1 = 0.5 * (2.0 - 5.0 * f2 + 3.0 * f3);
    let c2 = 0.5 * (f + 4.0 * f2 - 3.0 * f3);
    let c3 = 0.5 * (-f2 + f3);
    if seg == 0 {
        indices[0] = 0;
        indices[1] = 1;
        indices[2] = 2.min(count - 1);
        weights[0] = c1 + 2.0 * c0;
        weights[1] = c2 - c0;
        weights[2] = c3;
        return 3;
    }
    if seg == count - 2 {
        indices[0] = count - 3;
        indices[1] = count - 2;
        indices[2] = count - 1;
        weights[0] = c0;
        weights[1] = c1 - c3;
        weights[2] = c2 + 2.0 * c3;
        return 3;
    }
    indices[0] = seg - 1;
    indices[1] = seg;
    indices[2] = seg + 1;
    indices[3] = seg + 2;
    weights[0] = c0;
    weights[1] = c1;
    weights[2] = c2;
    weights[3] = c3;
    4
}

fn lattice_displacement(lat: &Lattice, u: f32, v: f32, w: f32) -> V3 {
    if lat.strength <= 1e-6 {
        return [0.0; 3];
    }
    let cx = lat.cx.max(2) as usize;
    let cy = lat.cy.max(2) as usize;
    let cz = lat.cz.max(1) as usize;
    let total = cx * cy * cz;
    if lat.offsets.len() < total {
        return [0.0; 3];
    }
    let mut ix = [0usize; 4];
    let mut wx = [0.0f32; 4];
    let kx = axis_weights(u, cx as i32, lat.interp, &mut ix, &mut wx);
    let mut iy = [0usize; 4];
    let mut wy = [0.0f32; 4];
    let ky = axis_weights(v, cy as i32, lat.interp, &mut iy, &mut wy);
    let mut iz = [0usize; 4];
    let mut wz = [0.0f32; 4];
    let kz = if cz <= 1 {
        iz[0] = 0;
        wz[0] = 1.0;
        1
    } else {
        axis_weights(w, cz as i32, lat.interp, &mut iz, &mut wz)
    };
    let mut sum = [0.0f32; 3];
    for a in 0..kz {
        let slice = iz[a] * cy * cx;
        let wza = wz[a];
        for b in 0..ky {
            let row = slice + iy[b] * cx;
            let wyz = wza * wy[b];
            for c in 0..kx {
                let o = lat.offsets[row + ix[c]];
                let weight = wyz * wx[c];
                sum = add(sum, mul(o, weight));
            }
        }
    }
    mul(sum, 0.01 * lat.strength)
}

fn lattice_active(lat: &Lattice) -> bool {
    if lat.strength <= 1e-6 || lat.offsets.is_empty() {
        return false;
    }
    let expected = (lat.cx.max(2) * lat.cy.max(2) * lat.cz.max(1)) as usize;
    lat.offsets.iter().take(expected).any(|o| len_sq(*o) > 1e-8)
}

fn apply_lattice(mesh: &mut Mesh, lat: &Lattice) {
    if mesh.tris.is_empty() || !lattice_active(lat) {
        return;
    }
    let Some((bmin, bmax)) = mesh.bounds() else {
        return;
    };
    let span_x = (bmax[0] - bmin[0]).max(1e-4);
    let span_y = (bmax[1] - bmin[1]).max(1e-4);
    let raw_span_z = bmax[2] - bmin[2];
    let flat_z = raw_span_z <= 1e-4;
    let span_z = if flat_z {
        0.5 * (span_x + span_y)
    } else {
        raw_span_z
    };
    if lat.two_d {
        if mesh.tris.len() == 2 {
            subdivide_plane_grid(mesh, lat.subdivide_2d);
        }
    } else if lat.auto_subdivide {
        subdivide_for_lattice(mesh, span_x, span_y, span_z, flat_z, lat);
    }
    // Deform each unique position once (corners of one vertex share it).
    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut pos: Vec<V3> = Vec::new();
    let mut tri_ids: Vec<[usize; 3]> = Vec::with_capacity(mesh.tris.len());
    for tri in &mesh.tris {
        let mut ti = [0usize; 3];
        for k in 0..3 {
            let key = pos_key(tri.v[k].p);
            let id = *ids.entry(key).or_insert_with(|| {
                let id = pos.len();
                pos.push(tri.v[k].p);
                id
            });
            ti[k] = id;
        }
        tri_ids.push(ti);
    }
    let moved: Vec<V3> = pos
        .iter()
        .map(|&p| {
            let u = (p[0] - bmin[0]) / span_x;
            let v = (bmax[1] - p[1]) / span_y;
            let w = if flat_z {
                0.5
            } else {
                (p[2] - bmin[2]) / raw_span_z
            };
            let d = lattice_displacement(lat, u, v, w);
            add(p, [d[0] * span_x, -d[1] * span_y, d[2] * span_z])
        })
        .collect();
    for (fi, tri) in mesh.tris.iter_mut().enumerate() {
        for k in 0..3 {
            tri.v[k].p = moved[tri_ids[fi][k]];
        }
    }
    mesh.recalc_normals();
}

/// Builds the `Subdivide2D` grid for a flat 2D plane draw (upstream
/// `D3DEffectMeshRenderer.BuildQuad2DMesh`).
fn subdivide_plane_grid(mesh: &mut Mesh, sub: i32) {
    let sub = sub.clamp(4, 64) as usize;
    let Some((bmin, bmax)) = mesh.bounds() else {
        return;
    };
    let Some(first) = mesh.tris.first().copied() else {
        return;
    };
    let normal = face_normal(first.v[0].p, first.v[1].p, first.v[2].p);
    let color = first.v[0].c;
    let surface = first.surface;
    let row = sub + 1;
    let mut grid: Vec<Corner> = Vec::with_capacity(row * row);
    for iy in 0..=sub {
        let v = iy as f32 / sub as f32;
        let y = bmax[1] - v * (bmax[1] - bmin[1]);
        for ix in 0..=sub {
            let u = ix as f32 / sub as f32;
            let x = bmin[0] + u * (bmax[0] - bmin[0]);
            grid.push(Corner {
                p: [x, y, bmin[2]],
                n: normal,
                c: color,
                uv: [u, v],
            });
        }
    }
    let mut tris = Vec::with_capacity(sub * sub * 2);
    for iy in 0..sub {
        for ix in 0..sub {
            let a = grid[iy * row + ix];
            let b = grid[(iy + 1) * row + ix];
            let c = grid[(iy + 1) * row + ix + 1];
            let d = grid[iy * row + ix + 1];
            tris.push(Tri {
                v: [a, b, c],
                surface,
            });
            tris.push(Tri {
                v: [a, c, d],
                surface,
            });
        }
    }
    mesh.tris = tris;
}

fn subdivide_for_lattice(
    mesh: &mut Mesh,
    span_x: f32,
    span_y: f32,
    span_z: f32,
    flat_z: bool,
    lat: &Lattice,
) {
    let (max_norm_edge, max_passes) = if lat.subdivide_count <= 0 {
        let max_div = 1.max((lat.cx - 1).max((lat.cy - 1).max(lat.cz - 1)));
        (0.5 / max_div as f32, 3)
    } else {
        let target = lat.subdivide_count.clamp(1, 32);
        (
            1.001 / target as f32,
            ((target as f32).log2().ceil() as i32 + 1).clamp(1, 6),
        )
    };
    let max_sq = max_norm_edge * max_norm_edge;
    for _ in 0..max_passes {
        if mesh.tris.len() >= 80_000 {
            break;
        }
        let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
        let mut verts: Vec<V3> = Vec::new();
        let mut tri_ids: Vec<[usize; 3]> = Vec::with_capacity(mesh.tris.len());
        for tri in &mesh.tris {
            let mut ti = [0usize; 3];
            for k in 0..3 {
                let key = pos_key(tri.v[k].p);
                let id = *ids.entry(key).or_insert_with(|| {
                    let id = verts.len();
                    verts.push(tri.v[k].p);
                    id
                });
                ti[k] = id;
            }
            tri_ids.push(ti);
        }
        if verts.len() >= 100_000 {
            break;
        }
        let mut edge_corners: HashMap<(usize, usize), Corner> = HashMap::new();
        for (fi, ti) in tri_ids.iter().enumerate() {
            let tri = &mesh.tris[fi];
            for k in 0..3 {
                let a = ti[k];
                let b = ti[(k + 1) % 3];
                let key = if a < b { (a, b) } else { (b, a) };
                edge_corners
                    .entry(key)
                    .or_insert_with(|| lerp_corner(&tri.v[k], &tri.v[(k + 1) % 3], 0.5));
            }
        }
        let mut edge_mids: HashMap<(usize, usize), usize> = HashMap::new();
        let mut mid_corners: HashMap<usize, Corner> = HashMap::new();
        for (&key, &mid) in &edge_corners {
            let a = key.0;
            let b = key.1;
            let d = sub(verts[b], verts[a]);
            let nx = d[0] / span_x;
            let ny = d[1] / span_y;
            let nz = if flat_z { 0.0 } else { d[2] / span_z };
            if nx * nx + ny * ny + nz * nz > max_sq {
                let id = verts.len();
                verts.push(mid.p);
                edge_mids.insert(key, id);
                mid_corners.insert(id, mid);
            }
        }
        if edge_mids.is_empty() {
            break;
        }
        let mut next = Mesh {
            tris: Vec::with_capacity(mesh.tris.len() * 2),
            surfaces: mesh.surfaces.clone(),
        };
        for (fi, tri) in mesh.tris.iter().enumerate() {
            let vi = tri_ids[fi];
            let mids = [
                edge_mids
                    .get(&if vi[0] < vi[1] {
                        (vi[0], vi[1])
                    } else {
                        (vi[1], vi[0])
                    })
                    .copied(),
                edge_mids
                    .get(&if vi[1] < vi[2] {
                        (vi[1], vi[2])
                    } else {
                        (vi[2], vi[1])
                    })
                    .copied(),
                edge_mids
                    .get(&if vi[2] < vi[0] {
                        (vi[2], vi[0])
                    } else {
                        (vi[0], vi[2])
                    })
                    .copied(),
            ];
            let split = mids.iter().filter(|m| m.is_some()).count();
            let mid_corner = |k: usize| -> Corner {
                if let Some(id) = mids[k] {
                    let mut c = mid_corners[&id];
                    c.p = verts[id];
                    c.n = [0.0; 3];
                    c
                } else {
                    tri.v[k]
                }
            };
            match split {
                0 => next.tris.push(*tri),
                3 => {
                    let m0 = mid_corner(0);
                    let m1 = mid_corner(1);
                    let m2 = mid_corner(2);
                    let s = tri.surface;
                    next.tris.push(Tri {
                        v: [tri.v[0], m0, m2],
                        surface: s,
                    });
                    next.tris.push(Tri {
                        v: [m0, tri.v[1], m1],
                        surface: s,
                    });
                    next.tris.push(Tri {
                        v: [m2, m1, tri.v[2]],
                        surface: s,
                    });
                    next.tris.push(Tri {
                        v: [m0, m1, m2],
                        surface: s,
                    });
                }
                1 => {
                    let s = mids[0].is_some();
                    let i0 = if s {
                        0
                    } else if mids[1].is_some() {
                        1
                    } else {
                        2
                    };
                    let i1 = (i0 + 1) % 3;
                    let i2 = (i0 + 2) % 3;
                    let m = mid_corner(i0);
                    let surf = tri.surface;
                    next.tris.push(Tri {
                        v: [tri.v[i0], m, tri.v[i2]],
                        surface: surf,
                    });
                    next.tris.push(Tri {
                        v: [m, tri.v[i1], tri.v[i2]],
                        surface: surf,
                    });
                }
                2 => {
                    let u_edge = if mids[0].is_none() {
                        0
                    } else if mids[1].is_none() {
                        1
                    } else {
                        2
                    };
                    let i0 = u_edge;
                    let i1 = (u_edge + 1) % 3;
                    let i2 = (u_edge + 2) % 3;
                    let ma = mid_corner(i1);
                    let mb = mid_corner(i2);
                    let d0a = len_sq(sub(tri.v[i0].p, ma.p));
                    let d1b = len_sq(sub(tri.v[i1].p, mb.p));
                    let surf = tri.surface;
                    next.tris.push(Tri {
                        v: [mb, ma, tri.v[i2]],
                        surface: surf,
                    });
                    if d0a <= d1b {
                        next.tris.push(Tri {
                            v: [tri.v[i0], tri.v[i1], ma],
                            surface: surf,
                        });
                        next.tris.push(Tri {
                            v: [tri.v[i0], ma, mb],
                            surface: surf,
                        });
                    } else {
                        next.tris.push(Tri {
                            v: [tri.v[i0], tri.v[i1], mb],
                            surface: surf,
                        });
                        next.tris.push(Tri {
                            v: [tri.v[i1], ma, mb],
                            surface: surf,
                        });
                    }
                }
                _ => unreachable!(),
            }
        }
        if next.tris.len() > MAX_FACES {
            break;
        }
        *mesh = next;
    }
}

// ── Bevel ───────────────────────────────────────────────────────────────────

fn apply_bevel(mesh: &Mesh, m: &Mod) -> Mesh {
    let amount = m.bevel_amount * unit_factor(mesh);
    if mesh.tris.is_empty() || amount <= 1e-5 {
        return mesh.clone();
    }
    let segs = m.bevel_segments.clamp(1, 8) as usize;
    let profile = m.bevel_profile.clamp(0.05, 1.0);
    let angle_limit = m.bevel_angle.clamp(0.0, 180.0) * std::f32::consts::PI / 180.0;
    let cos_max = angle_limit.max(0.008).cos();

    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut verts: Vec<V3> = Vec::new();
    let mut tri_ids: Vec<[usize; 3]> = Vec::with_capacity(mesh.tris.len());
    for tri in &mesh.tris {
        let mut ti = [0usize; 3];
        for k in 0..3 {
            let key = pos_key(tri.v[k].p);
            let id = *ids.entry(key).or_insert_with(|| {
                let id = verts.len();
                verts.push(tri.v[k].p);
                id
            });
            ti[k] = id;
        }
        tri_ids.push(ti);
    }
    let face_normals: Vec<V3> = mesh
        .tris
        .iter()
        .map(|t| face_normal(t.v[0].p, t.v[1].p, t.v[2].p))
        .collect();
    let mut edge_faces: HashMap<(usize, usize), Vec<(usize, usize, bool)>> = HashMap::new();
    let mut edge_adj_len: Vec<f32> = vec![f32::MAX; verts.len()];
    for (fi, vi) in tri_ids.iter().enumerate() {
        for k in 0..3 {
            let a = vi[k];
            let b = vi[(k + 1) % 3];
            if a == b {
                continue;
            }
            let len = len_sq(sub(verts[a], verts[b])).sqrt();
            edge_adj_len[a] = edge_adj_len[a].min(len);
            edge_adj_len[b] = edge_adj_len[b].min(len);
            let (key, forward) = if a < b {
                ((a, b), true)
            } else {
                ((b, a), false)
            };
            edge_faces.entry(key).or_default().push((fi, k, forward));
        }
    }
    let mut beveled: HashMap<(usize, usize), f32> = HashMap::new();
    for (&key, list) in &edge_faces {
        if list.len() != 2 || list[0].2 == list[1].2 {
            continue;
        }
        let na = face_normals[list[0].0];
        let nb = face_normals[list[1].0];
        if dot(na, nb).clamp(-1.0, 1.0) > cos_max {
            continue;
        }
        let mut w = amount;
        if m.bevel_clamp {
            let min_len = edge_adj_len[key.0].min(edge_adj_len[key.1]);
            w = w.min(min_len * 0.44);
        }
        if w > 1e-5 {
            beveled.insert(key, w);
        }
    }
    if beveled.is_empty() {
        return mesh.clone();
    }

    // Count distinct beveled edges incident to each vertex for corner patches.
    let mut v_beveled: Vec<Vec<(usize, usize)>> = vec![Vec::new(); verts.len()];
    for &key in beveled.keys() {
        v_beveled[key.0].push(key);
        v_beveled[key.1].push(key);
    }
    let estimate = mesh.tris.len() + beveled.len() * segs * 2 + mesh.tris.len() * 3;
    if estimate > MAX_FACES {
        return mesh.clone();
    }

    let mut inset: Vec<[Corner; 3]> = Vec::with_capacity(mesh.tris.len());
    for (fi, tri) in mesh.tris.iter().enumerate() {
        let vi = tri_ids[fi];
        let fnorm = face_normals[fi];
        let p0 = verts[vi[0]];
        let p1 = verts[vi[1]];
        let mut t_vec = norm(sub(p1, p0), [1.0, 0.0, 0.0]);
        if len_sq(sub(p1, p0)) < 1e-10 {
            t_vec = norm(
                if fnorm[1].abs() < 0.9 {
                    cross([0.0, 1.0, 0.0], fnorm)
                } else {
                    cross([1.0, 0.0, 0.0], fnorm)
                },
                [1.0, 0.0, 0.0],
            );
        }
        let b_vec = norm(cross(fnorm, t_vec), [0.0, 0.0, 1.0]);
        let mut corners = [Corner::default(); 3];
        for k in 0..3 {
            let cur = vi[k];
            let prev = vi[(k + 2) % 3];
            let next = vi[(k + 1) % 3];
            let e_prev = if prev < cur { (prev, cur) } else { (cur, prev) };
            let e_next = if cur < next { (cur, next) } else { (next, cur) };
            let w_prev = beveled.get(&e_prev).copied().unwrap_or(0.0);
            let w_next = beveled.get(&e_next).copied().unwrap_or(0.0);
            let p_cur = verts[cur];
            let p_prev = verts[prev];
            let p_next = verts[next];
            if w_prev <= 1e-6 && w_next <= 1e-6 {
                corners[k] = tri.v[k];
                continue;
            }
            let u_prev_to_cur = norm(sub(p_cur, p_prev), t_vec);
            let u_next = norm(sub(p_next, p_cur), b_vec);
            let in_prev = norm(cross(fnorm, u_prev_to_cur), [0.0; 3]);
            let in_next = norm(cross(fnorm, u_next), [0.0; 3]);
            let a1 = dot(in_prev, t_vec);
            let b1 = dot(in_prev, b_vec);
            let a2 = dot(in_next, t_vec);
            let b2 = dot(in_next, b_vec);
            let det = a1 * b2 - a2 * b1;
            let mut offset = if det.abs() > 1e-5 {
                let x = (w_prev * b2 - w_next * b1) / det;
                let y = (a1 * w_next - a2 * w_prev) / det;
                add(mul(t_vec, x), mul(b_vec, y))
            } else {
                let avg_in = norm(add(in_prev, in_next), in_next);
                mul(avg_in, w_prev.max(w_next))
            };
            let max_edge = len_sq(sub(p_cur, p_prev))
                .sqrt()
                .min(len_sq(sub(p_cur, p_next)).sqrt());
            let off_len = len_sq(offset).sqrt();
            let max_allowed = if m.bevel_clamp {
                (max_edge * 0.48).max(1e-5)
            } else {
                (max_edge * 0.9).max(1e-5)
            };
            if off_len > max_allowed && off_len > 1e-6 {
                offset = mul(offset, max_allowed / off_len);
            }
            let uv = compute_uv_gradient_step(tri, k, offset);
            corners[k] = Corner {
                p: add(p_cur, offset),
                n: tri.v[k].n,
                c: tri.v[k].c,
                uv,
            };
        }
        inset.push(corners);
    }

    let mut out = Mesh {
        tris: Vec::with_capacity(estimate),
        surfaces: mesh.surfaces.clone(),
    };
    for (fi, tri) in mesh.tris.iter().enumerate() {
        out.tris.push(Tri {
            v: inset[fi],
            surface: tri.surface,
        });
    }

    let bevel_profile_point = |a: V3, b: V3, ctrl: V3, t: f32| -> V3 {
        if t <= 0.0 {
            return a;
        }
        if t >= 1.0 {
            return b;
        }
        let theta = t * (std::f32::consts::PI * 0.5);
        let p = 2.0f32.powf((0.5 - profile.clamp(0.05, 1.0)) * 4.0);
        let a_w = 1.0 - theta.sin().powf(p);
        let b_w = 1.0 - theta.cos().powf(p);
        add(add(ctrl, mul(sub(a, ctrl), a_w)), mul(sub(b, ctrl), b_w))
    };
    for (&key, _) in &beveled {
        let list = &edge_faces[&key];
        let ref0 = list[0];
        let ref1 = list[1];
        let f0 = mesh.tris[ref0.0];
        let n0 = 3;
        let u = tri_ids[ref0.0][ref0.1];
        let v = tri_ids[ref0.0][(ref0.1 + 1) % n0];
        let cu0 = inset[ref0.0][ref0.1];
        let cv0 = inset[ref0.0][(ref0.1 + 1) % n0];
        let cv1 = inset[ref1.0][ref1.1];
        let cu1 = inset[ref1.0][(ref1.1 + 1) % 3];
        let pos_u = verts[u];
        let pos_v = verts[v];
        let e_dir = norm(sub(pos_v, pos_u), [1.0, 0.0, 0.0]);
        let mid_u = mul(add(cu0.p, cu1.p), 0.5);
        let ctrl_u = add(pos_u, mul(e_dir, dot(sub(mid_u, pos_u), e_dir).max(0.0)));
        let mid_v = mul(add(cv0.p, cv1.p), 0.5);
        let ctrl_v = add(
            pos_v,
            mul(
                mul(e_dir, -1.0),
                dot(sub(mid_v, pos_v), mul(e_dir, -1.0)).max(0.0),
            ),
        );
        let mut arc_u = Vec::with_capacity(segs + 1);
        let mut arc_v = Vec::with_capacity(segs + 1);
        for s in 0..=segs {
            let t = s as f32 / segs as f32;
            if s == 0 {
                arc_u.push(cu0);
                arc_v.push(cv0);
            } else if s == segs {
                arc_u.push(cu1);
                arc_v.push(cv1);
            } else {
                arc_u.push(Corner {
                    p: bevel_profile_point(cu0.p, cu1.p, ctrl_u, t),
                    n: [0.0; 3],
                    c: [
                        lerp(cu0.c[0], cu1.c[0], t),
                        lerp(cu0.c[1], cu1.c[1], t),
                        lerp(cu0.c[2], cu1.c[2], t),
                        lerp(cu0.c[3], cu1.c[3], t),
                    ],
                    uv: [lerp(cu0.uv[0], cu1.uv[0], t), lerp(cu0.uv[1], cu1.uv[1], t)],
                });
                arc_v.push(Corner {
                    p: bevel_profile_point(cv0.p, cv1.p, ctrl_v, t),
                    n: [0.0; 3],
                    c: [
                        lerp(cv0.c[0], cv1.c[0], t),
                        lerp(cv0.c[1], cv1.c[1], t),
                        lerp(cv0.c[2], cv1.c[2], t),
                        lerp(cv0.c[3], cv1.c[3], t),
                    ],
                    uv: [lerp(cv0.uv[0], cv1.uv[0], t), lerp(cv0.uv[1], cv1.uv[1], t)],
                });
            }
        }
        let expected_out = norm(
            add(face_normals[ref0.0], face_normals[ref1.0]),
            face_normals[ref0.0],
        );
        for s in 0..segs {
            let a0 = arc_u[s];
            let a1 = arc_u[s + 1];
            let b1 = arc_v[s + 1];
            let b0 = arc_v[s];
            let tri_n = cross(sub(b0.p, a0.p), sub(b1.p, a0.p));
            let quad = if dot(tri_n, expected_out) >= 0.0 {
                [a0, b0, b1, a1]
            } else {
                [a0, a1, b1, b0]
            };
            out.tris.push(Tri {
                v: [quad[0], quad[1], quad[2]],
                surface: f0.surface,
            });
            out.tris.push(Tri {
                v: [quad[0], quad[2], quad[3]],
                surface: f0.surface,
            });
        }
    }

    // Vertex corner patches: close the ring of inset corners around a vertex
    // where at least two beveled edges meet.
    let mut v_faces: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    for (fi, vi) in tri_ids.iter().enumerate() {
        for &v in vi {
            if !v_faces[v].contains(&fi) {
                v_faces[v].push(fi);
            }
        }
    }
    for vi in 0..verts.len() {
        if v_beveled[vi].len() < 2 || v_faces[vi].len() < 3 {
            continue;
        }
        let mut corners: Vec<(V3, usize, [f32; 4], [f32; 2])> = Vec::new();
        let mut avg_n = [0.0f32; 3];
        for &fi in &v_faces[vi] {
            avg_n = add(avg_n, face_normals[fi]);
            let k = tri_ids[fi].iter().position(|&x| x == vi).unwrap_or(0);
            let c = inset[fi][k];
            if !corners.iter().any(|x| pos_key(x.0) == pos_key(c.p)) {
                corners.push((c.p, mesh.tris[fi].surface, c.c, c.uv));
            }
        }
        if corners.len() < 3 {
            continue;
        }
        let n_v = norm(avg_n, [0.0, 1.0, 0.0]);
        let p_orig = verts[vi];
        let ref_t = if n_v[1].abs() < 0.9 {
            norm(cross([0.0, 1.0, 0.0], n_v), [1.0, 0.0, 0.0])
        } else {
            norm(cross([1.0, 0.0, 0.0], n_v), [1.0, 0.0, 0.0])
        };
        let ref_b = norm(cross(n_v, ref_t), [0.0, 0.0, 1.0]);
        corners.sort_by(|a, b| {
            let da = sub(a.0, p_orig);
            let db = sub(b.0, p_orig);
            dot(da, ref_b)
                .atan2(dot(da, ref_t))
                .total_cmp(&dot(db, ref_b).atan2(dot(db, ref_t)))
        });
        let mut poly_n = [0.0f32; 3];
        for i in 0..corners.len() {
            let p0 = sub(corners[i].0, p_orig);
            let p1 = sub(corners[(i + 1) % corners.len()].0, p_orig);
            poly_n = add(poly_n, cross(p0, p1));
        }
        if dot(poly_n, n_v) < 0.0 {
            corners.reverse();
        }
        let surface = corners[0].1;
        for i in 1..corners.len() - 1 {
            out.tris.push(Tri {
                v: [
                    Corner {
                        p: corners[0].0,
                        n: [0.0; 3],
                        c: corners[0].2,
                        uv: corners[0].3,
                    },
                    Corner {
                        p: corners[i].0,
                        n: [0.0; 3],
                        c: corners[i].2,
                        uv: corners[i].3,
                    },
                    Corner {
                        p: corners[i + 1].0,
                        n: [0.0; 3],
                        c: corners[i + 1].2,
                        uv: corners[i + 1].3,
                    },
                ],
                surface,
            });
        }
    }
    out.recalc_normals();
    out
}

fn compute_uv_gradient_step(tri: &Tri, k: usize, offset: V3) -> [f32; 2] {
    let uv0 = tri.v[k].uv;
    if len_sq(offset) < 1e-12 {
        return uv0;
    }
    let p0 = tri.v[k].p;
    let next = (k + 1) % 3;
    let prev = (k + 2) % 3;
    let e1 = sub(tri.v[next].p, p0);
    let e2 = sub(tri.v[prev].p, p0);
    let d_uv1 = sub2(tri.v[next].uv, uv0);
    let d_uv2 = sub2(tri.v[prev].uv, uv0);
    let g00 = dot(e1, e1);
    let g01 = dot(e1, e2);
    let g11 = dot(e2, e2);
    let det = g00 * g11 - g01 * g01;
    if det < 1e-10 {
        return uv0;
    }
    let r0 = dot(offset, e1);
    let r1 = dot(offset, e2);
    let a = (r0 * g11 - r1 * g01) / det;
    let b = (g00 * r1 - g01 * r0) / det;
    [
        uv0[0] + d_uv1[0] * a + d_uv2[0] * b,
        uv0[1] + d_uv1[1] * a + d_uv2[1] * b,
    ]
}

fn sub2(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

// ── Built-in primitive targets (Boolean / Shrinkwrap) ───────────────────────

fn corner_at(p: V3, uv: [f32; 2]) -> Corner {
    Corner {
        p,
        n: [0.0; 3],
        c: [1.0; 4],
        uv,
    }
}

fn push_tri(tris: &mut Vec<Tri>, a: Corner, b: Corner, c: Corner) {
    tris.push(Tri {
        v: [a, b, c],
        surface: 0,
    });
}

fn push_quad(tris: &mut Vec<Tri>, a: Corner, b: Corner, c: Corner, d: Corner) {
    push_tri(tris, a, b, c);
    push_tri(tris, a, c, d);
}

fn primitive_tris(kind: i32, size: f32) -> Option<Vec<Tri>> {
    let h = size * 0.5;
    let mut tris = Vec::new();
    match kind {
        10 | 18 => {
            // Cube (and noise3d fallback).
            let p = [
                [-h, -h, -h],
                [h, -h, -h],
                [h, h, -h],
                [-h, h, -h],
                [-h, -h, h],
                [h, -h, h],
                [h, h, h],
                [-h, h, h],
            ];
            let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
            let quads = [
                [4, 5, 6, 7],
                [1, 0, 3, 2],
                [5, 1, 2, 6],
                [0, 4, 7, 3],
                [7, 6, 2, 3],
                [0, 1, 5, 4],
            ];
            for q in quads {
                push_quad(
                    &mut tris,
                    corner_at(p[q[0]], uv[0]),
                    corner_at(p[q[1]], uv[1]),
                    corner_at(p[q[2]], uv[2]),
                    corner_at(p[q[3]], uv[3]),
                );
            }
        }
        11 => {
            // UV sphere.
            let segs = 24usize;
            let rings = 16usize;
            let top = corner_at([0.0, h, 0.0], [0.5, 0.0]);
            let mut grid: Vec<Corner> = Vec::new();
            for r in 1..rings {
                let phi = std::f32::consts::PI * r as f32 / rings as f32;
                let y = phi.cos() * h;
                let rad = phi.sin() * h;
                for s in 0..segs {
                    let theta = 2.0 * std::f32::consts::PI * s as f32 / segs as f32;
                    let x = theta.cos() * rad;
                    let z = -theta.sin() * rad;
                    grid.push(corner_at(
                        [x, y, z],
                        [s as f32 / segs as f32, r as f32 / rings as f32],
                    ));
                }
            }
            let bot = corner_at([0.0, -h, 0.0], [0.5, 1.0]);
            for s in 0..segs {
                let s1 = (s + 1) % segs;
                push_tri(&mut tris, top, grid[s], grid[s1]);
            }
            for r in 0..rings - 2 {
                for s in 0..segs {
                    let s1 = (s + 1) % segs;
                    let v00 = grid[r * segs + s];
                    let v10 = grid[(r + 1) * segs + s];
                    let v11 = grid[(r + 1) * segs + s1];
                    let v01 = grid[r * segs + s1];
                    push_quad(&mut tris, v00, v10, v11, v01);
                }
            }
            let last = (rings - 2) * segs;
            for s in 0..segs {
                let s1 = (s + 1) % segs;
                push_tri(&mut tris, bot, grid[last + s1], grid[last + s]);
            }
        }
        12 => {
            // Ico sphere, 2 subdivisions.
            let t = (1.0 + 5.0f32.sqrt()) * 0.5;
            let dirs = [
                [-1.0, t, 0.0],
                [1.0, t, 0.0],
                [-1.0, -t, 0.0],
                [1.0, -t, 0.0],
                [0.0, -1.0, t],
                [0.0, 1.0, t],
                [0.0, -1.0, -t],
                [0.0, 1.0, -t],
                [t, 0.0, -1.0],
                [t, 0.0, 1.0],
                [-t, 0.0, -1.0],
                [-t, 0.0, 1.0],
            ];
            let uv_of = |d: V3| -> [f32; 2] {
                [
                    (-d[2]).atan2(d[0]) / (2.0 * std::f32::consts::PI) + 0.5,
                    d[1].clamp(-1.0, 1.0).acos() / std::f32::consts::PI,
                ]
            };
            let mut verts: Vec<V3> = dirs
                .iter()
                .map(|d| mul(norm(*d, [0.0, 1.0, 0.0]), h))
                .collect();
            let mut faces: Vec<[usize; 3]> = vec![
                [0, 11, 5],
                [0, 5, 1],
                [0, 1, 7],
                [0, 7, 10],
                [0, 10, 11],
                [1, 5, 9],
                [5, 11, 4],
                [11, 10, 2],
                [10, 7, 6],
                [7, 1, 8],
                [3, 9, 4],
                [3, 4, 2],
                [3, 2, 6],
                [3, 6, 8],
                [3, 8, 9],
                [4, 9, 5],
                [2, 4, 11],
                [6, 2, 10],
                [8, 6, 7],
                [9, 8, 1],
            ];
            for _ in 0..2 {
                let mut mids: HashMap<(usize, usize), usize> = HashMap::new();
                let mut next = Vec::with_capacity(faces.len() * 4);
                let mut get_mid = |a: usize, b: usize, verts: &mut Vec<V3>| -> usize {
                    let key = if a < b { (a, b) } else { (b, a) };
                    if let Some(id) = mids.get(&key) {
                        return *id;
                    }
                    let d = norm(mul(add(verts[a], verts[b]), 0.5), [0.0, 1.0, 0.0]);
                    let id = verts.len();
                    verts.push(mul(d, h));
                    mids.insert(key, id);
                    id
                };
                for f in &faces {
                    let ab = get_mid(f[0], f[1], &mut verts);
                    let bc = get_mid(f[1], f[2], &mut verts);
                    let ca = get_mid(f[2], f[0], &mut verts);
                    next.push([f[0], ab, ca]);
                    next.push([f[1], bc, ab]);
                    next.push([f[2], ca, bc]);
                    next.push([ab, bc, ca]);
                }
                faces = next;
            }
            for f in faces {
                let pa = verts[f[0]];
                let pb = verts[f[1]];
                let pc = verts[f[2]];
                let centroid = mul(add(add(pa, pb), pc), 1.0 / 3.0);
                let (b, c) = if dot(cross(sub(pb, pa), sub(pc, pa)), centroid) < 0.0 {
                    (f[2], f[1])
                } else {
                    (f[1], f[2])
                };
                push_tri(
                    &mut tris,
                    corner_at(pa, uv_of(pa)),
                    corner_at(verts[b], uv_of(verts[b])),
                    corner_at(verts[c], uv_of(verts[c])),
                );
            }
        }
        13 => {
            // Circle (XY plane, CCW).
            let segs = 24usize;
            let mut ring = Vec::with_capacity(segs);
            for s in 0..segs {
                let theta = 2.0 * std::f32::consts::PI * s as f32 / segs as f32;
                let (sin, cos) = theta.sin_cos();
                ring.push(corner_at(
                    [cos * h, sin * h, 0.0],
                    [0.5 + 0.5 * cos, 0.5 - 0.5 * sin],
                ));
            }
            for s in 1..segs - 1 {
                push_tri(&mut tris, ring[0], ring[s], ring[s + 1]);
            }
        }
        14 => {
            // Cylinder.
            let segs = 24usize;
            let mut top = Vec::with_capacity(segs);
            let mut bot = Vec::with_capacity(segs);
            for s in 0..segs {
                let theta = 2.0 * std::f32::consts::PI * s as f32 / segs as f32;
                let (sin, cos) = theta.sin_cos();
                top.push(corner_at(
                    [cos * h, h, -sin * h],
                    [s as f32 / segs as f32, 0.0],
                ));
                bot.push(corner_at(
                    [cos * h, -h, -sin * h],
                    [s as f32 / segs as f32, 1.0],
                ));
            }
            for s in 0..segs {
                let s1 = (s + 1) % segs;
                push_quad(&mut tris, top[s], bot[s], bot[s1], top[s1]);
            }
            for s in 1..segs - 1 {
                push_tri(&mut tris, top[0], top[s], top[s + 1]);
                push_tri(&mut tris, bot[0], bot[s + 1], bot[s]);
            }
        }
        15 => {
            // Cone.
            let segs = 24usize;
            let tip = corner_at([0.0, h, 0.0], [0.5, 0.0]);
            let mut bot = Vec::with_capacity(segs);
            for s in 0..segs {
                let theta = 2.0 * std::f32::consts::PI * s as f32 / segs as f32;
                let (sin, cos) = theta.sin_cos();
                bot.push(corner_at(
                    [cos * h, -h, -sin * h],
                    [s as f32 / segs as f32, 1.0],
                ));
            }
            for s in 0..segs {
                let s1 = (s + 1) % segs;
                push_tri(&mut tris, tip, bot[s], bot[s1]);
            }
            for s in 1..segs - 1 {
                push_tri(&mut tris, bot[0], bot[s + 1], bot[s]);
            }
        }
        16 => {
            // Torus.
            let major_segs = 24usize;
            let minor_segs = 12usize;
            let tube = 0.35f32;
            let major_r = h / (1.0 + tube);
            let minor_r = major_r * tube;
            let mut ring: Vec<Corner> = Vec::with_capacity(major_segs * minor_segs);
            for u in 0..major_segs {
                let phi = 2.0 * std::f32::consts::PI * u as f32 / major_segs as f32;
                let (sp, cp) = phi.sin_cos();
                let radial = [cp, 0.0, -sp];
                for v in 0..minor_segs {
                    let theta = 2.0 * std::f32::consts::PI * v as f32 / minor_segs as f32;
                    let (st, ct) = theta.sin_cos();
                    let r = major_r + minor_r * ct;
                    let p = [radial[0] * r, minor_r * st, radial[2] * r];
                    ring.push(corner_at(
                        p,
                        [u as f32 / major_segs as f32, v as f32 / minor_segs as f32],
                    ));
                }
            }
            for u in 0..major_segs {
                let u1 = (u + 1) % major_segs;
                for v in 0..minor_segs {
                    let v1 = (v + 1) % minor_segs;
                    let i00 = ring[u * minor_segs + v];
                    let i10 = ring[u1 * minor_segs + v];
                    let i11 = ring[u1 * minor_segs + v1];
                    let i01 = ring[u * minor_segs + v1];
                    push_quad(&mut tris, i00, i10, i11, i01);
                }
            }
        }
        _ => return None,
    }
    Some(tris)
}

// ── Boolean (BSP CSG, following the classic csg.js split/clip algorithm) ────

const CSG_EPS: f32 = 1e-5;

#[derive(Clone, Copy)]
struct Plane {
    n: V3,
    w: f32,
}

impl Plane {
    fn from_poly(poly: &[Corner]) -> Option<Plane> {
        for i in 1..poly.len().saturating_sub(1) {
            let n = cross(sub(poly[i].p, poly[0].p), sub(poly[i + 1].p, poly[0].p));
            if len_sq(n) > 1e-12 {
                let n = norm(n, [0.0, 1.0, 0.0]);
                return Some(Plane {
                    n,
                    w: dot(n, poly[0].p),
                });
            }
        }
        None
    }
    fn flip(&mut self) {
        self.n = mul(self.n, -1.0);
        self.w = -self.w;
    }
}

#[derive(Clone)]
struct Poly {
    v: Vec<Corner>,
    surface: usize,
}

fn poly_normal(poly: &[Corner]) -> V3 {
    let mut n = [0.0f32; 3];
    let c = poly[0].p;
    for i in 1..poly.len().saturating_sub(1) {
        n = add(n, cross(sub(poly[i].p, c), sub(poly[i + 1].p, c)));
    }
    norm(n, [0.0, 1.0, 0.0])
}

/// Returns (coplanar_front, coplanar_back, front, back).
fn split_polygon(
    plane: &Plane,
    poly: &[Corner],
) -> (Vec<Corner>, Vec<Corner>, Vec<Corner>, Vec<Corner>) {
    let mut dists = Vec::with_capacity(poly.len());
    let mut all_coplanar = true;
    for c in poly {
        let t = dot(plane.n, c.p) - plane.w;
        if t.abs() > CSG_EPS {
            all_coplanar = false;
        }
        dists.push(t);
    }
    if all_coplanar {
        if dot(poly_normal(poly), plane.n) >= 0.0 {
            return (poly.to_vec(), Vec::new(), Vec::new(), Vec::new());
        }
        return (Vec::new(), poly.to_vec(), Vec::new(), Vec::new());
    }
    let mut front = Vec::new();
    let mut back = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let ti = dists[i];
        let tj = dists[j];
        if ti >= -CSG_EPS {
            front.push(poly[i]);
        }
        if ti <= CSG_EPS {
            back.push(poly[i]);
        }
        if (ti > CSG_EPS && tj < -CSG_EPS) || (ti < -CSG_EPS && tj > CSG_EPS) {
            let t = (ti / (ti - tj)).clamp(0.0, 1.0);
            let v = lerp_corner(&poly[i], &poly[j], t);
            front.push(v);
            back.push(v);
        }
    }
    (Vec::new(), Vec::new(), front, back)
}

struct BspNode {
    plane: Option<Plane>,
    front: Option<Box<BspNode>>,
    back: Option<Box<BspNode>>,
    polys: Vec<Poly>,
}

fn spend(budget: &mut usize) -> bool {
    if *budget == 0 {
        false
    } else {
        *budget -= 1;
        true
    }
}

impl BspNode {
    fn new() -> Self {
        Self {
            plane: None,
            front: None,
            back: None,
            polys: Vec::new(),
        }
    }
    fn build(&mut self, polys: Vec<Poly>, depth: usize, budget: &mut usize) -> bool {
        if polys.is_empty() {
            return true;
        }
        if self.plane.is_none() {
            self.plane = polys.iter().find_map(|p| Plane::from_poly(&p.v));
        }
        let Some(plane) = self.plane else {
            for p in polys {
                if !spend(budget) {
                    return false;
                }
                self.polys.push(p);
            }
            return true;
        };
        if depth >= 48 {
            for p in polys {
                if !spend(budget) {
                    return false;
                }
                self.polys.push(p);
            }
            return true;
        }
        let mut front = Vec::new();
        let mut back = Vec::new();
        for p in polys {
            let (cf, cb, f, b) = split_polygon(&plane, &p.v);
            if !cf.is_empty() {
                if !spend(budget) {
                    return false;
                }
                self.polys.push(Poly {
                    v: cf,
                    surface: p.surface,
                });
            }
            if !cb.is_empty() {
                if !spend(budget) {
                    return false;
                }
                self.polys.push(Poly {
                    v: cb,
                    surface: p.surface,
                });
            }
            if !f.is_empty() {
                front.push(Poly {
                    v: f,
                    surface: p.surface,
                });
            }
            if !b.is_empty() {
                back.push(Poly {
                    v: b,
                    surface: p.surface,
                });
            }
            if front.len() + back.len() > MAX_FACES {
                return false;
            }
        }
        if !front.is_empty() {
            let node = self.front.get_or_insert_with(|| Box::new(BspNode::new()));
            if !node.build(front, depth + 1, budget) {
                return false;
            }
        }
        if !back.is_empty() {
            let node = self.back.get_or_insert_with(|| Box::new(BspNode::new()));
            if !node.build(back, depth + 1, budget) {
                return false;
            }
        }
        true
    }
    fn clip_polygons(&self, polys: Vec<Poly>, budget: &mut usize) -> Option<Vec<Poly>> {
        let Some(plane) = self.plane else {
            return Some(polys);
        };
        let mut front = Vec::new();
        let mut back = Vec::new();
        for p in polys {
            let (cf, cb, f, b) = split_polygon(&plane, &p.v);
            if !cf.is_empty() {
                front.push(Poly {
                    v: cf,
                    surface: p.surface,
                });
            }
            if !cb.is_empty() {
                back.push(Poly {
                    v: cb,
                    surface: p.surface,
                });
            }
            if !f.is_empty() {
                front.push(Poly {
                    v: f,
                    surface: p.surface,
                });
            }
            if !b.is_empty() {
                back.push(Poly {
                    v: b,
                    surface: p.surface,
                });
            }
            if !spend(budget) || front.len() + back.len() > MAX_FACES {
                return None;
            }
        }
        let front = if let Some(node) = &self.front {
            node.clip_polygons(front, budget)?
        } else {
            front
        };
        let back = if let Some(node) = &self.back {
            node.clip_polygons(back, budget)?
        } else {
            Vec::new()
        };
        if front.len() + back.len() > MAX_FACES {
            return None;
        }
        let mut out = front;
        out.extend(back);
        Some(out)
    }
    fn clip_to(&mut self, other: &BspNode, budget: &mut usize) -> bool {
        let polys = std::mem::take(&mut self.polys);
        let Some(clipped) = other.clip_polygons(polys, budget) else {
            return false;
        };
        self.polys = clipped;
        if let Some(front) = &mut self.front
            && !front.clip_to(other, budget)
        {
            return false;
        }
        if let Some(back) = &mut self.back
            && !back.clip_to(other, budget)
        {
            return false;
        }
        true
    }
    fn invert(&mut self) {
        for p in &mut self.polys {
            p.v.reverse();
        }
        if let Some(plane) = &mut self.plane {
            plane.flip();
        }
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(b) = &mut self.back {
            b.invert();
        }
        std::mem::swap(&mut self.front, &mut self.back);
    }
    fn all_polygons(&self, out: &mut Vec<Poly>, budget: &mut usize) -> bool {
        for p in &self.polys {
            if !spend(budget) || out.len() >= MAX_FACES {
                return false;
            }
            out.push(p.clone());
        }
        if let Some(f) = &self.front
            && !f.all_polygons(out, budget)
        {
            return false;
        }
        if let Some(b) = &self.back
            && !b.all_polygons(out, budget)
        {
            return false;
        }
        true
    }
}

fn bsp_csg(a_polys: Vec<Poly>, b_polys: Vec<Poly>, op: i32) -> Option<Vec<Poly>> {
    let mut budget = CSG_BUDGET;
    let mut a = BspNode::new();
    let mut b = BspNode::new();
    if !a.build(a_polys, 0, &mut budget) || !b.build(b_polys, 0, &mut budget) {
        return None;
    }
    let mut collected = Vec::new();
    match op {
        1 => {
            // Union
            if !a.clip_to(&b, &mut budget) || !b.clip_to(&a, &mut budget) {
                return None;
            }
            b.invert();
            if !b.clip_to(&a, &mut budget) {
                return None;
            }
            b.invert();
            let mut bp = Vec::new();
            if !b.all_polygons(&mut bp, &mut budget) {
                return None;
            }
            if !a.build(bp, 0, &mut budget) {
                return None;
            }
            if !a.all_polygons(&mut collected, &mut budget) {
                return None;
            }
        }
        2 => {
            // Intersect
            a.invert();
            if !b.clip_to(&a, &mut budget) {
                return None;
            }
            b.invert();
            if !a.clip_to(&b, &mut budget) || !b.clip_to(&a, &mut budget) {
                return None;
            }
            let mut bp = Vec::new();
            if !b.all_polygons(&mut bp, &mut budget) {
                return None;
            }
            if !a.build(bp, 0, &mut budget) {
                return None;
            }
            a.invert();
            if !a.all_polygons(&mut collected, &mut budget) {
                return None;
            }
        }
        _ => {
            // Difference
            a.invert();
            if !a.clip_to(&b, &mut budget) || !b.clip_to(&a, &mut budget) {
                return None;
            }
            b.invert();
            if !b.clip_to(&a, &mut budget) {
                return None;
            }
            b.invert();
            let mut bp = Vec::new();
            if !b.all_polygons(&mut bp, &mut budget) {
                return None;
            }
            if !a.build(bp, 0, &mut budget) {
                return None;
            }
            a.invert();
            if !a.all_polygons(&mut collected, &mut budget) {
                return None;
            }
        }
    }
    Some(collected)
}

fn mesh_to_polys(mesh: &Mesh) -> Vec<Poly> {
    mesh.tris
        .iter()
        .map(|t| Poly {
            v: t.v.to_vec(),
            surface: t.surface,
        })
        .collect()
}

fn apply_boolean(
    mesh: &Mesh,
    m: &Mod,
    scene: &[(u64, Vec<Draw>)],
    requester: Option<&Mat>,
) -> Mesh {
    let unit = unit_factor(mesh);
    let op = m.boolean_op.clamp(0, 2);
    let Some(target) = resolve_target(m, unit, requester, scene) else {
        return mesh.clone();
    };
    combine(mesh, target, op)
}

pub(super) fn boolean(a: &mut Vec<Draw>, b: &[Draw], op: i32) -> Result<(), String> {
    if a.iter().chain(b).map(|d| d.mesh.len() / 3).sum::<usize>() > MAX_FACES {
        return Err("MeshBoolean exceeds triangle budget".into());
    }
    *a = to_draws(&combine(&from_draws(a), from_draws(b), op));
    Ok(())
}

fn combine(mesh: &Mesh, target: Mesh, op: i32) -> Mesh {
    if target.tris.is_empty() && mesh.tris.is_empty() {
        return mesh.clone();
    }
    if target.tris.is_empty() {
        if op == 2 {
            return Mesh {
                tris: Vec::new(),
                surfaces: mesh.surfaces.clone(),
            };
        }
        return mesh.clone();
    }
    if mesh.tris.is_empty() {
        if op == 1 {
            let mut out = Mesh {
                tris: target.tris,
                surfaces: mesh.surfaces.clone(),
            };
            if target.surfaces.is_empty() {
                for t in &mut out.tris {
                    t.surface = 0;
                }
            } else {
                let offset = out.surfaces.len();
                out.surfaces.extend(target.surfaces);
                for t in &mut out.tris {
                    t.surface += offset;
                }
            }
            return out;
        }
        return Mesh {
            tris: Vec::new(),
            surfaces: mesh.surfaces.clone(),
        };
    }
    if mesh.tris.len() + target.tris.len() > MAX_FACES {
        return mesh.clone();
    }
    let disjoint = mesh
        .bounds()
        .zip(target.bounds())
        .is_some_and(|((a, b), (c, d))| (0..3).any(|axis| b[axis] < c[axis] || d[axis] < a[axis]));
    if disjoint && op != 1 {
        return if op == 0 {
            mesh.clone()
        } else {
            Mesh {
                tris: vec![],
                surfaces: mesh.surfaces.clone(),
            }
        };
    }
    let mut a_polys = mesh_to_polys(mesh);
    let mut surfaces = mesh.surfaces.clone();
    let mut b_polys = Vec::with_capacity(target.tris.len());
    if target.surfaces.is_empty() {
        for t in &target.tris {
            b_polys.push(Poly {
                v: t.v.to_vec(),
                surface: 0,
            });
        }
    } else {
        let offset = surfaces.len();
        let req_params = mesh.surfaces.first().map(|s| s.template.params);
        surfaces.extend(target.surfaces.into_iter().map(|mut s| {
            // Target geometry was transformed into requester-local space, so
            // render it with the requester's world transform.
            if let Some(params) = req_params {
                s.template.params = params;
            }
            s
        }));
        for t in &target.tris {
            b_polys.push(Poly {
                v: t.v.to_vec(),
                surface: offset + t.surface,
            });
        }
    }
    let result = if disjoint {
        a_polys.extend(b_polys);
        a_polys
    } else if let Some(result) = bsp_csg(a_polys, b_polys, op) {
        result
    } else {
        return mesh.clone();
    };
    let mut out = Mesh {
        tris: Vec::with_capacity(result.len() * 2),
        surfaces,
    };
    for poly in result {
        if poly.v.len() < 3 {
            continue;
        }
        for i in 1..poly.v.len() - 1 {
            let a = poly.v[0];
            let b = poly.v[i];
            let c = poly.v[i + 1];
            if len_sq(cross(sub(b.p, a.p), sub(c.p, a.p))) < 1e-12 {
                continue;
            }
            out.tris.push(Tri {
                v: [a, b, c],
                surface: poly.surface,
            });
        }
    }
    if out.tris.len() > MAX_FACES {
        return mesh.clone();
    }
    out.recalc_normals();
    out
}

// ── Shrinkwrap ──────────────────────────────────────────────────────────────

fn ray_tri(orig: V3, dir: V3, tri: &Tri) -> Option<f32> {
    let a = tri.v[0].p;
    let e1 = sub(tri.v[1].p, a);
    let e2 = sub(tri.v[2].p, a);
    let pvec = cross(dir, e2);
    let det = dot(e1, pvec);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    let tvec = sub(orig, a);
    let u = dot(tvec, pvec) * inv;
    if u < -1e-6 || u > 1.0 + 1e-6 {
        return None;
    }
    let qvec = cross(tvec, e1);
    let v = dot(dir, qvec) * inv;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = dot(e2, qvec) * inv;
    (t > 1e-6).then_some(t)
}

fn tick(budget: &mut usize) -> bool {
    if *budget == 0 {
        false
    } else {
        *budget -= 1;
        true
    }
}

fn raycast(tris: &[Tri], orig: V3, dir: V3, budget: &mut usize) -> Option<(f32, V3)> {
    let mut best: Option<(f32, V3)> = None;
    for tri in tris {
        if !tick(budget) {
            break;
        }
        if let Some(t) = ray_tri(orig, dir, tri)
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, face_normal(tri.v[0].p, tri.v[1].p, tri.v[2].p)));
        }
    }
    best
}

fn closest_on_tri(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return add(a, mul(ab, v));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return add(a, mul(ac, w));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, mul(sub(c, b), w));
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    add(a, add(mul(ab, v), mul(ac, w)))
}

fn closest_point(tris: &[Tri], p: V3, budget: &mut usize) -> Option<([f32; 3], V3)> {
    let mut best: Option<(f32, V3, V3)> = None;
    for tri in tris {
        if !tick(budget) {
            break;
        }
        let cp = closest_on_tri(p, tri.v[0].p, tri.v[1].p, tri.v[2].p);
        let d = len_sq(sub(p, cp));
        if best.is_none_or(|(bd, _, _)| d < bd) {
            best = Some((d, cp, face_normal(tri.v[0].p, tri.v[1].p, tri.v[2].p)));
        }
    }
    best.map(|(_, cp, n)| (cp, n))
}

fn point_inside(tris: &[Tri], p: V3, budget: &mut usize) -> bool {
    let dir = norm([1.0, 0.000137, 0.000291], [1.0, 0.0, 0.0]);
    let mut hits = 0usize;
    for tri in tris {
        if !tick(budget) {
            break;
        }
        if let Some(t) = ray_tri(p, dir, tri)
            && t > 1e-5
        {
            hits += 1;
        }
    }
    hits % 2 == 1
}

fn snap_offset(
    orig: V3,
    surface_pt: V3,
    surface_normal: V3,
    tris: &[Tri],
    snap: i32,
    offset: f32,
    budget: &mut usize,
) -> V3 {
    match snap {
        3 => {
            if point_inside(tris, orig, budget) {
                add(surface_pt, mul(surface_normal, offset))
            } else {
                orig
            }
        }
        2 => {
            if !point_inside(tris, orig, budget) {
                sub(surface_pt, mul(surface_normal, offset))
            } else {
                orig
            }
        }
        1 => {
            if point_inside(tris, orig, budget) {
                add(surface_pt, mul(surface_normal, offset))
            } else {
                let dir = norm(sub(orig, surface_pt), surface_normal);
                let d = len_sq(sub(orig, surface_pt)).sqrt();
                add(orig, mul(dir, (offset - d).max(0.0)))
            }
        }
        _ => add(surface_pt, mul(surface_normal, offset)),
    }
}

fn apply_shrinkwrap(
    mesh: &Mesh,
    m: &Mod,
    scene: &[(u64, Vec<Draw>)],
    requester: Option<&Mat>,
) -> Mesh {
    if mesh.tris.is_empty() {
        return mesh.clone();
    }
    let unit = unit_factor(mesh);
    let Some(target) = resolve_target(m, unit, requester, scene) else {
        return mesh.clone();
    };
    let target = target.tris;
    if target.is_empty() {
        return mesh.clone();
    }
    let offset = m.shrink_offset * unit;
    let mix = m.shrink_mix.clamp(0.0, 1.0);
    let axis = match m.shrink_axis {
        0 => [1.0, 0.0, 0.0],
        1 => [0.0, 1.0, 0.0],
        2 => [0.0, 0.0, 1.0],
        3 => [-1.0, 0.0, 0.0],
        4 => [0.0, -1.0, 0.0],
        _ => [0.0, 0.0, -1.0],
    };

    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut pos: Vec<V3> = Vec::new();
    let mut tri_ids: Vec<[usize; 3]> = Vec::with_capacity(mesh.tris.len());
    for tri in &mesh.tris {
        let mut ti = [0usize; 3];
        for k in 0..3 {
            let key = pos_key(tri.v[k].p);
            let id = *ids.entry(key).or_insert_with(|| {
                let id = pos.len();
                pos.push(tri.v[k].p);
                id
            });
            ti[k] = id;
        }
        tri_ids.push(ti);
    }
    let v_count = pos.len();
    let mut nsum: Vec<V3> = vec![[0.0; 3]; v_count];
    for (fi, tri) in mesh.tris.iter().enumerate() {
        let n = cross(sub(tri.v[1].p, tri.v[0].p), sub(tri.v[2].p, tri.v[0].p));
        for k in 0..3 {
            nsum[tri_ids[fi][k]] = add(nsum[tri_ids[fi][k]], n);
        }
    }
    let vnorm: Vec<V3> = nsum.iter().map(|n| norm(*n, [0.0, 1.0, 0.0])).collect();

    // Target unique vertices + smooth normals for NearestVertex mode.
    let mut t_ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut t_pos: Vec<V3> = Vec::new();
    let mut t_nsum: Vec<V3> = Vec::new();
    for tri in &target {
        let n = cross(sub(tri.v[1].p, tri.v[0].p), sub(tri.v[2].p, tri.v[0].p));
        for c in &tri.v {
            let key = pos_key(c.p);
            let id = *t_ids.entry(key).or_insert_with(|| {
                let id = t_pos.len();
                t_pos.push(c.p);
                t_nsum.push([0.0; 3]);
                id
            });
            t_nsum[id] = add(t_nsum[id], n);
        }
    }
    let t_norm: Vec<V3> = t_nsum.iter().map(|n| norm(*n, [0.0, 1.0, 0.0])).collect();

    let mut moved = pos.clone();
    let mut budget = SHRINKWRAP_BUDGET;
    for i in 0..v_count {
        if budget == 0 {
            break;
        }
        let p = pos[i];
        let mut target_pos = p;
        let mut resolved = false;
        match m.shrink_mode {
            2 => {
                // NearestVertex
                let mut best = f32::MAX;
                let mut best_i = None;
                for (ti, &tp) in t_pos.iter().enumerate() {
                    if !tick(&mut budget) {
                        break;
                    }
                    let d = len_sq(sub(p, tp));
                    if d < best {
                        best = d;
                        best_i = Some(ti);
                    }
                }
                if let Some(ti) = best_i {
                    target_pos = snap_offset(
                        p,
                        t_pos[ti],
                        t_norm[ti],
                        &target,
                        m.shrink_snap,
                        offset,
                        &mut budget,
                    );
                    resolved = true;
                }
            }
            1 => {
                // ProjectNormal
                let dir = vnorm[i];
                let fwd = raycast(&target, p, dir, &mut budget);
                let bwd = raycast(&target, p, mul(dir, -1.0), &mut budget);
                if let Some((tf, nf)) = fwd
                    && bwd.map_or(true, |(tb, _)| tf <= tb)
                {
                    target_pos = snap_offset(
                        p,
                        add(p, mul(dir, tf)),
                        nf,
                        &target,
                        m.shrink_snap,
                        offset,
                        &mut budget,
                    );
                    resolved = true;
                } else if let Some((tb, nb)) = bwd {
                    target_pos = snap_offset(
                        p,
                        add(p, mul(dir, -tb)),
                        nb,
                        &target,
                        m.shrink_snap,
                        offset,
                        &mut budget,
                    );
                    resolved = true;
                }
            }
            3 => {
                // ProjectAxis
                if let Some((tf, nf)) = raycast(&target, p, axis, &mut budget) {
                    target_pos = snap_offset(
                        p,
                        add(p, mul(axis, tf)),
                        nf,
                        &target,
                        m.shrink_snap,
                        offset,
                        &mut budget,
                    );
                    resolved = true;
                } else if m.shrink_snap == 0
                    && let Some((tb, nb)) = raycast(&target, p, mul(axis, -1.0), &mut budget)
                {
                    target_pos = snap_offset(
                        p,
                        add(p, mul(axis, -tb)),
                        nb,
                        &target,
                        m.shrink_snap,
                        offset,
                        &mut budget,
                    );
                    resolved = true;
                }
            }
            _ => {
                // NearestSurfacePoint
                if let Some((cp, cn)) = closest_point(&target, p, &mut budget) {
                    target_pos =
                        snap_offset(p, cp, cn, &target, m.shrink_snap, offset, &mut budget);
                    resolved = true;
                }
            }
        }
        if resolved {
            moved[i] = lerp_v3(p, target_pos, mix);
        }
    }
    let mut out = mesh.clone();
    for (fi, tri) in out.tris.iter_mut().enumerate() {
        for k in 0..3 {
            tri.v[k].p = moved[tri_ids[fi][k]];
        }
    }
    out.recalc_normals();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn vert(p: V3, n: V3, _uv: [f32; 2]) -> [f32; 10] {
        [p[0], p[1], p[2], n[0], n[1], n[2], 1.0, 1.0, 1.0, 1.0]
    }

    fn draw_from(mesh: Vec<[f32; 10]>, uv: Vec<[f32; 2]>) -> Draw {
        Draw {
            mesh: Arc::new(mesh),
            uv: Arc::new(uv),
            ..Default::default()
        }
    }

    fn quad_draw(x0: f32, y0: f32, x1: f32, y1: f32, z: f32) -> Draw {
        let n = [0.0, 0.0, 1.0];
        let pts = [
            ([x0, y0, z], [0.0, 0.0]),
            ([x1, y0, z], [1.0, 0.0]),
            ([x1, y1, z], [1.0, 1.0]),
            ([x0, y0, z], [0.0, 0.0]),
            ([x1, y1, z], [1.0, 1.0]),
            ([x0, y1, z], [0.0, 1.0]),
        ];
        let mesh = pts.iter().map(|(p, _)| vert(*p, n, [0.0; 2])).collect();
        let uv = pts.iter().map(|(_, u)| *u).collect();
        draw_from(mesh, uv)
    }

    fn cube_draw(size: f32) -> Draw {
        let h = size * 0.5;
        let p = [
            [-h, -h, -h],
            [h, -h, -h],
            [h, h, -h],
            [-h, h, -h],
            [-h, -h, h],
            [h, -h, h],
            [h, h, h],
            [-h, h, h],
        ];
        let quads = [
            [4, 5, 6, 7],
            [1, 0, 3, 2],
            [5, 1, 2, 6],
            [0, 4, 7, 3],
            [7, 6, 2, 3],
            [0, 1, 5, 4],
        ];
        let mut mesh = Vec::new();
        let mut uv = Vec::new();
        for q in quads {
            let n = face_normal(p[q[0]], p[q[1]], p[q[2]]);
            for &(a, b, c) in &[(q[0], q[1], q[2]), (q[0], q[2], q[3])] {
                mesh.push(vert(p[a], n, [0.0, 0.0]));
                mesh.push(vert(p[b], n, [1.0, 0.0]));
                mesh.push(vert(p[c], n, [1.0, 1.0]));
                uv.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]);
            }
        }
        draw_from(mesh, uv)
    }

    fn set_world(draw: &mut Draw, pos: V3, scale: V3, rot: V3) {
        draw.params[0] = [pos[0], pos[1], pos[2], 1000.0];
        draw.params[1] = [scale[0], scale[1], scale[2], 1.0];
        draw.params[2] = [rot[0], rot[1], rot[2], 0.0];
    }

    fn tris_of(draw: &Draw) -> Vec<[V3; 3]> {
        draw.mesh
            .chunks_exact(3)
            .map(|t| {
                [
                    [t[0][0], t[0][1], t[0][2]],
                    [t[1][0], t[1][1], t[1][2]],
                    [t[2][0], t[2][1], t[2][2]],
                ]
            })
            .collect()
    }

    fn apply_mod(draws: &mut Vec<Draw>, modifiers: Value) {
        let effect = json!({"$type": "D3DModifierVideoEffect", "Modifiers": modifiers});
        apply(draws, &effect, 0, 1).unwrap();
    }

    fn bounds(draws: &[Draw]) -> (V3, V3) {
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for d in draws {
            for v in d.mesh.iter() {
                for i in 0..3 {
                    min[i] = min[i].min(v[i]);
                    max[i] = max[i].max(v[i]);
                }
            }
        }
        (min, max)
    }

    #[test]
    fn mirror_doubles_geometry_and_mirrors_normals() {
        let n = [0.6, 0.0, 0.8];
        let pts = [
            ([1.0, -1.0, 0.0], [0.0, 0.0]),
            ([2.0, -1.0, 0.0], [1.0, 0.0]),
            ([2.0, 1.0, 0.0], [1.0, 1.0]),
            ([1.0, -1.0, 0.0], [0.0, 0.0]),
            ([2.0, 1.0, 0.0], [1.0, 1.0]),
            ([1.0, 1.0, 0.0], [0.0, 1.0]),
        ];
        let mesh = pts.iter().map(|(p, _)| vert(*p, n, [0.0; 2])).collect();
        let uv = pts.iter().map(|(_, u)| *u).collect();
        let mut draws = vec![draw_from(mesh, uv)];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DMirrorModifier", "MirrorX": true, "MirrorY": false, "Merge": false}]),
        );
        assert_eq!(draws.len(), 1);
        assert_eq!(tris_of(&draws[0]).len(), 4);
        let (min, max) = bounds(&draws);
        assert!(close(min[0], -2.0) && close(max[0], 2.0));
        // Mirrored corner normals flip their X component.
        let mut saw_mirrored_normal = false;
        for v in draws[0].mesh.iter() {
            if v[0] < 0.0 {
                assert!(close(v[3], -0.6));
                saw_mirrored_normal = true;
            }
        }
        assert!(saw_mirrored_normal);
    }

    #[test]
    fn mirror_bisect_and_merge_handle_plane() {
        // A triangle entirely on the negative side is removed by bisect.
        let mesh = vec![
            vert([-2.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
            vert([-1.0, -1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
            vert([-1.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0]),
        ];
        let mut draws = vec![draw_from(mesh, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]])];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DMirrorModifier", "MirrorX": true, "BisectX": true, "Merge": false}]),
        );
        assert!(draws.is_empty());

        // Merge snaps on-plane vertices to the mirror plane.
        let mesh = vec![
            vert([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
            vert([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
            vert([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
        ];
        let mut draws = vec![draw_from(mesh, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]])];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DMirrorModifier", "MirrorX": true, "Merge": true, "MergeThreshold": 0.002}]),
        );
        assert_eq!(tris_of(&draws[0]).len(), 2);
        let (min, max) = bounds(&draws);
        assert!(close(min[0], -1.0) && close(max[0], 1.0));
        assert!(
            tris_of(&draws[0])
                .iter()
                .flatten()
                .any(|p| close(p[0], 0.0))
        );
    }

    #[test]
    fn solidify_builds_shells_and_rim() {
        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DSolidifyModifier", "Thickness": 0.2, "Offset": -1.0, "FillRim": true}]),
        );
        assert_eq!(tris_of(&draws[0]).len(), 12);
        let (min, max) = bounds(&draws);
        assert!(close(min[2], -0.2) && close(max[2], 0.0));
        // UVs survive on the shell faces.
        assert!(
            draws[0]
                .uv
                .iter()
                .any(|uv| close(uv[0], 1.0) && close(uv[1], 1.0))
        );

        // Offset +1 moves the outer shell forward and keeps the inner shell.
        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DSolidifyModifier", "Thickness": 0.2, "Offset": 1.0, "OnlyRim": true}]),
        );
        assert_eq!(tris_of(&draws[0]).len(), 8);
        let (min, max) = bounds(&draws);
        assert!(close(min[2], 0.0) && close(max[2], 0.2));
    }

    #[test]
    fn array_relative_constant_and_rotation() {
        let mut draws = vec![quad_draw(-0.5, -0.5, 0.5, 0.5, 0.0)];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DArrayModifier", "Count": 3, "UseRelativeOffset": true, "RelX": 1.1, "Merge": false}]),
        );
        assert_eq!(tris_of(&draws[0]).len(), 6);
        let (min, max) = bounds(&draws);
        assert!(close(min[0], -0.5) && close(max[0], 2.7));

        let mut draws = vec![quad_draw(-0.5, -0.5, 0.5, 0.5, 0.0)];
        apply_mod(
            &mut draws,
            json!([{
                "$type": "D3DArrayModifier", "Count": 2,
                "UseRelativeOffset": false, "UseConstantOffset": true, "ConstX": 1.0,
                "RotZ": 90.0, "Scale": 1.0
            }]),
        );
        assert_eq!(tris_of(&draws[0]).len(), 4);
        let mut found = false;
        for t in tris_of(&draws[0]) {
            for p in t {
                if close(p[0], 1.5) && close(p[1], 0.5) {
                    found = true;
                }
            }
        }
        assert!(
            found,
            "rotated second copy should have a corner at (1.5, 0.5, 0)"
        );
    }

    #[test]
    fn subdivision_catmull_clark_and_simple() {
        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DSubdivisionModifier", "CatmullClark": true, "Levels": 1}]),
        );
        assert_eq!(tris_of(&draws[0]).len(), 12);
        assert!(
            tris_of(&draws[0])
                .iter()
                .flatten()
                .all(|p| close(p[2], 0.0))
        );
        // Corner vertex is smoothed inward.
        assert!(
            draws[0]
                .mesh
                .iter()
                .any(|v| close(v[0], -0.75) && close(v[1], -0.75))
        );

        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DSubdivisionModifier", "CatmullClark": false, "Levels": 1}]),
        );
        assert_eq!(tris_of(&draws[0]).len(), 12);
        assert!(
            draws[0]
                .mesh
                .iter()
                .any(|v| close(v[0], -1.0) && close(v[1], -1.0))
        );
    }

    #[test]
    fn simple_deform_twist_is_animated() {
        let mesh = vec![
            vert([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
            vert([1.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
            vert([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0]),
        ];
        let uv = vec![[0.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
        let effect = json!({"$type": "D3DModifierVideoEffect", "Modifiers": [{
            "$type": "D3DSimpleDeformModifier", "Mode": 0, "Axis": 1,
            "Angle": {"AnimationType": 1, "Values": [{"Value": 0.0}, {"Value": 90.0}]},
            "LimitMin": 0.0, "LimitMax": 1.0
        }]});
        let mut draws = vec![draw_from(mesh.clone(), uv.clone())];
        apply(&mut draws, &effect, 0, 1).unwrap();
        assert!(close(draws[0].mesh[0][0], 1.0) && close(draws[0].mesh[0][2], 0.0));

        let mut draws = vec![draw_from(mesh, uv)];
        apply(&mut draws, &effect, 1, 1).unwrap();
        let mut top = false;
        let mut bottom = false;
        for v in draws[0].mesh.iter() {
            if close(v[1], 1.0) && close(v[0], 0.7071) && close(v[2], -0.7071) {
                top = true;
            }
            if close(v[1], 0.0) && close(v[0], 0.7071) && close(v[2], 0.7071) {
                bottom = true;
            }
        }
        assert!(top && bottom);
    }

    #[test]
    fn displace_checker_direction_and_unit_scale() {
        let make_draws = |second_y: f32| {
            let first = quad_draw(0.1, 0.1, 0.9, 0.9, 0.0);
            let second = quad_draw(0.1, second_y + 0.1, 0.9, second_y + 0.9, 0.0);
            let mut mesh = first.mesh.as_ref().clone();
            mesh.extend(second.mesh.iter().copied());
            let mut uv = first.uv.as_ref().clone();
            uv.extend(second.uv.iter().copied());
            vec![draw_from(mesh, uv)]
        };
        let effect = json!({"$type": "D3DModifierVideoEffect", "Modifiers": [{
            "$type": "D3DDisplaceModifier", "Texture": 3, "Direction": 3,
            "Strength": 1.0, "Midlevel": 0.5, "Scale": 1.0, "Coord": 0
        }]});
        let mut draws = make_draws(1.0);
        apply(&mut draws, &effect, 0, 1).unwrap();
        for v in draws[0].mesh.iter() {
            if v[1] < 1.0 {
                assert!(close(v[2], 0.5));
            } else {
                assert!(close(v[2], -0.5));
            }
        }

        let mut draws = make_draws(10.0);
        draws[0].extra.unit = 10.0;
        apply(&mut draws, &effect, 0, 1).unwrap();
        for v in draws[0].mesh.iter() {
            if v[1] < 1.0 {
                assert!(close(v[2], 5.0));
            } else {
                assert!(close(v[2], -5.0));
            }
        }
    }

    #[test]
    fn lattice_weights_and_cage_apply() {
        let lat = Lattice {
            cx: 2,
            cy: 2,
            cz: 1,
            interp: 0,
            strength: 1.0,
            offsets: vec![[100.0, 0.0, 0.0], [0.0; 3], [0.0; 3], [0.0; 3]],
            auto_subdivide: false,
            subdivide_count: 0,
            subdivide_2d: 24,
            two_d: false,
        };
        assert!(close(lattice_displacement(&lat, 0.0, 0.0, 0.5)[0], 1.0));
        assert!(close(lattice_displacement(&lat, 1.0, 1.0, 0.5)[0], 0.0));
        assert!(close(lattice_displacement(&lat, 0.5, 0.5, 0.5)[0], 0.25));

        let catmull = Lattice {
            cx: 4,
            cy: 2,
            cz: 1,
            interp: 1,
            strength: 1.0,
            offsets: vec![
                [0.0; 3],
                [10.0, 0.0, 0.0],
                [0.0; 3],
                [0.0; 3],
                [0.0; 3],
                [0.0; 3],
                [0.0; 3],
                [0.0; 3],
            ],
            auto_subdivide: false,
            subdivide_count: 0,
            subdivide_2d: 24,
            two_d: false,
        };
        assert!(close(
            lattice_displacement(&catmull, 0.5, 0.0, 0.5)[0],
            0.05625
        ));

        let bspline = Lattice {
            cx: 3,
            cy: 2,
            cz: 1,
            interp: 2,
            strength: 1.0,
            offsets: vec![
                [0.0; 3],
                [100.0, 0.0, 0.0],
                [0.0; 3],
                [0.0; 3],
                [0.0; 3],
                [0.0; 3],
            ],
            auto_subdivide: false,
            subdivide_count: 0,
            subdivide_2d: 24,
            two_d: false,
        };
        assert!(close(
            lattice_displacement(&bspline, 0.5, 0.0, 0.5)[0],
            (4. / 6.) * (5. / 6.)
        ));

        // Cage effect: X displacement and Y flip (UI +Y points down).
        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        let effect = json!({
            "$type": "D3DMeshDeformVideoEffect",
            "CountX": 2, "CountY": 2, "CountZ": 1, "Strength": 100.0,
            "Points": [
                {"X": 10.0, "Y": 0.0, "Z": 0.0},
                {"X": 0.0, "Y": 0.0, "Z": 0.0},
                {"X": 0.0, "Y": 0.0, "Z": 0.0},
                {"X": 0.0, "Y": 0.0, "Z": 0.0}
            ]
        });
        apply(&mut draws, &effect, 0, 1).unwrap();
        assert!(
            draws[0]
                .mesh
                .iter()
                .any(|v| close(v[0], -0.8) && close(v[1], 1.0))
        );

        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        let effect = json!({
            "$type": "D3DMeshDeformVideoEffect",
            "CountX": 2, "CountY": 2, "CountZ": 1, "Strength": 100.0,
            "Points": [{"X": 0.0, "Y": 10.0, "Z": 0.0}]
        });
        apply(&mut draws, &effect, 0, 1).unwrap();
        assert!(
            draws[0]
                .mesh
                .iter()
                .any(|v| close(v[0], -1.0) && close(v[1], 0.8))
        );
    }

    #[test]
    fn lattice_2d_plane_uses_subdivide_2d_grid() {
        let mut draws = vec![quad_draw(-0.5, -0.5, 0.5, 0.5, 0.0)];
        draws[0].extra.unit = 1.0;
        let effect = json!({
            "$type": "D3DMeshDeformVideoEffect",
            "CountX": 2, "CountY": 2, "CountZ": 1, "Strength": 100.0,
            "Subdivide2D": 8, "AutoSubdivide3D": false,
            "Points": [{"X": 20.0, "Y": 0.0, "Z": 0.0}]
        });
        apply(&mut draws, &effect, 0, 1).unwrap();
        // 8x8 grid -> 128 triangles; the top-left corner moves by 20% of span.
        assert_eq!(tris_of(&draws[0]).len(), 8 * 8 * 2);
        assert!(
            draws[0]
                .mesh
                .iter()
                .any(|v| close(v[0], -0.3) && close(v[1], 0.5))
        );
        assert!(draws[0].mesh.iter().all(|v| close(v[2], 0.0)));
    }

    #[test]
    fn modifier_stack_data_applies_lattice_item() {
        let stack = json!({
            "Items": [{
                "Type": 95, "Enabled": true,
                "LatticeCountX": 2, "LatticeCountY": 2, "LatticeCountZ": 1,
                "LatticeStrength": 1.0, "LatticeAutoSubdivide": false,
                "LatticeOffsets": [10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
            }]
        });
        let shape = json!({"ModifierStackData": format!("IMOD1:{stack}")});
        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        apply(&mut draws, &shape, 0, 1).unwrap();
        assert!(
            draws[0]
                .mesh
                .iter()
                .any(|v| close(v[0], -0.8) && close(v[1], 1.0))
        );
    }

    #[test]
    fn boolean_cube_difference_union_intersect() {
        let mut draws = vec![cube_draw(1.0)];
        apply_mod(
            &mut draws,
            json!([{
                "$type": "D3DBooleanModifier", "Operation": 0,
                "TargetSource": 1, "TargetPrimitive": 10,
                "TargetPosX": 0.0, "TargetPosY": 0.0, "TargetPosZ": 0.0,
                "TargetScaleX": 0.5, "TargetScaleY": 0.5, "TargetScaleZ": 0.5
            }]),
        );
        let tris = tris_of(&draws[0]);
        assert!(tris.len() > 12 && tris.len() <= MAX_FACES);
        for p in tris.iter().flatten() {
            assert!(p.iter().all(|v| v.is_finite()));
            let inside = p[0].abs() < 0.24 && p[1].abs() < 0.24 && p[2].abs() < 0.24;
            assert!(!inside, "difference must remove interior geometry");
        }

        // Disjoint union keeps both meshes; disjoint intersection is empty.
        let disjoint = |op: i32| {
            let mut draws = vec![cube_draw(1.0)];
            apply_mod(
                &mut draws,
                json!([{
                    "$type": "D3DBooleanModifier", "Operation": op,
                    "TargetSource": 1, "TargetPrimitive": 10,
                    "TargetPosX": 2.0, "TargetPosY": 0.2, "TargetPosZ": 0.1,
                    "TargetScaleX": 1.0, "TargetScaleY": 1.0, "TargetScaleZ": 1.0
                }]),
            );
            draws
        };
        let union = disjoint(1);
        assert_eq!(tris_of(&union[0]).len(), 24);
        let intersect = disjoint(2);
        assert!(intersect.is_empty() || tris_of(&intersect[0]).is_empty());
        let difference = disjoint(0);
        assert_eq!(tris_of(&difference[0]).len(), 12);
    }

    #[test]
    fn shrinkwrap_projects_onto_builtin_cube() {
        let mut draws = vec![quad_draw(-0.4, -0.4, 0.4, 0.4, 1.0)];
        apply_mod(
            &mut draws,
            json!([{
                "$type": "D3DShrinkwrapModifier", "Mode": 0, "Snap": 0,
                "TargetSource": 1, "TargetPrimitive": 10,
                "TargetPosX": 0.0, "TargetPosY": 0.0, "TargetPosZ": 0.0,
                "TargetScaleX": 1.0, "TargetScaleY": 1.0, "TargetScaleZ": 1.0,
                "Offset": 0.0, "Mix": 1.0
            }]),
        );
        for v in draws[0].mesh.iter() {
            assert!(close(v[2], 0.5));
            assert!(close(v[0].abs(), 0.4) || close(v[1].abs(), 0.4));
        }

        // Project -Y onto the cube from above.
        let n = [0.0, 1.0, 0.0];
        let pts = [
            ([-0.2, 2.0, -0.2], [0.0, 0.0]),
            ([0.2, 2.0, -0.2], [1.0, 0.0]),
            ([0.2, 2.0, 0.2], [1.0, 1.0]),
            ([-0.2, 2.0, 0.2], [0.0, 1.0]),
        ];
        let mesh = vec![
            vert(pts[0].0, n, [0.0; 2]),
            vert(pts[1].0, n, [0.0; 2]),
            vert(pts[2].0, n, [0.0; 2]),
            vert(pts[0].0, n, [0.0; 2]),
            vert(pts[2].0, n, [0.0; 2]),
            vert(pts[3].0, n, [0.0; 2]),
        ];
        let uv = vec![[0.0, 0.0]; 6];
        let mut draws = vec![draw_from(mesh, uv)];
        apply_mod(
            &mut draws,
            json!([{
                "$type": "D3DShrinkwrapModifier", "Mode": 3, "Axis": 4, "Snap": 0,
                "TargetSource": 1, "TargetPrimitive": 10,
                "TargetPosX": 0.0, "TargetPosY": 0.0, "TargetPosZ": 0.0,
                "TargetScaleX": 1.0, "TargetScaleY": 1.0, "TargetScaleZ": 1.0,
                "Offset": 0.0, "Mix": 1.0
            }]),
        );
        for v in draws[0].mesh.iter() {
            assert!(close(v[1], 0.5));
        }
    }

    #[test]
    fn bevel_cube_adds_bevel_geometry_and_clamps() {
        let mut draws = vec![cube_draw(1.0)];
        apply_mod(
            &mut draws,
            json!([{
                "$type": "D3DBevelModifier", "Amount": 0.1, "Segments": 2,
                "AngleLimitDeg": 30.0, "Profile": 0.5, "ClampOverlap": true
            }]),
        );
        let tris = tris_of(&draws[0]);
        assert!(tris.len() > 12);
        let (min, max) = bounds(&draws);
        assert!(min.iter().all(|v| *v >= -0.51) && max.iter().all(|v| *v <= 0.51));
        assert!(
            tris.iter()
                .flatten()
                .all(|p| p.iter().all(|v| v.is_finite()))
        );

        let mut draws = vec![cube_draw(1.0)];
        apply_mod(
            &mut draws,
            json!([{
                "$type": "D3DBevelModifier", "Amount": 100.0, "Segments": 8,
                "AngleLimitDeg": 30.0, "Profile": 0.5, "ClampOverlap": true
            }]),
        );
        let (min, max) = bounds(&draws);
        assert!(min.iter().all(|v| *v >= -0.51) && max.iter().all(|v| *v <= 0.51));
    }

    #[test]
    fn disabled_unknown_and_malformed_modifiers() {
        // Malformed arrays are reported even with no draws.
        let mut empty: Vec<Draw> = Vec::new();
        assert!(apply(&mut empty, &json!({"Modifiers": 3}), 0, 1).is_err());
        assert!(apply(&mut empty, &json!({"Modifiers": [3]}), 0, 1).is_err());
        assert!(
            apply(
                &mut empty,
                &json!({"Points": 3, "CountX": 2, "CountY": 2, "CountZ": 1}),
                0,
                1
            )
            .is_err()
        );

        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        let before = draws[0].mesh.clone();
        apply_mod(
            &mut draws,
            json!([
                {"$type": "D3DMirrorModifier", "IsEnabled": false},
                {"$type": "UnknownModifier"},
                {"$type": "D3DTriangulateModifier"},
                {"$type": "D3DGeometryNodesModifier"}
            ]),
        );
        assert_eq!(draws[0].mesh.len(), before.len());
        assert!(draws[0].mesh.iter().zip(before.iter()).all(|(a, b)| a == b));
    }

    #[test]
    fn subdivision_stops_at_face_budget() {
        let tri = [
            vert([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
            vert([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
            vert([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
        ];
        let count = 21_000;
        let mut mesh: Vec<[f32; 10]> = Vec::with_capacity(count * 3);
        let mut uv: Vec<[f32; 2]> = Vec::with_capacity(count * 3);
        for _ in 0..count {
            mesh.extend_from_slice(&tri);
            uv.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        }
        let mut draws = vec![draw_from(mesh, uv)];
        apply_mod(
            &mut draws,
            json!([{"$type": "D3DSubdivisionModifier", "CatmullClark": true, "Levels": 1}]),
        );
        // One level would produce 126k triangles (> 120k budget), so it is skipped.
        assert_eq!(draws[0].mesh.len(), count * 3);
    }

    #[test]
    fn scene_boolean_resolves_relative_to_requester() {
        let mut requester = cube_draw(1.0);
        set_world(&mut requester, [10.0, 0.0, 0.0], [1.0; 3], [0.0; 3]);
        let mut target = cube_draw(1.0);
        set_world(&mut target, [12.0, 0.0, 0.0], [1.0; 3], [0.0; 3]);
        let scene = Scene {
            objects: vec![(7u64, vec![target])],
            ..Default::default()
        };
        let effect = json!({"Modifiers": [{
            "$type": "D3DBooleanModifier", "Operation": 1,
            "TargetSource": 0, "TargetLayer": 7
        }]});
        let mut draws = vec![requester.clone()];
        apply_with(&mut draws, &effect, 0, 1, &scene, &BTreeMap::new()).unwrap();
        let (min, max) = bounds(&draws);
        assert!(close(min[0], -0.5) && close(max[0], 2.5));
        assert_eq!(draws.len(), 2, "scene target surface is appended");

        // Missing layer and malformed (NaN) target transforms leave geometry intact.
        let missing = json!({"Modifiers": [{
            "$type": "D3DBooleanModifier", "Operation": 0,
            "TargetSource": 0, "TargetLayer": 99
        }]});
        let mut draws = vec![requester.clone()];
        apply_with(&mut draws, &missing, 0, 1, &scene, &BTreeMap::new()).unwrap();
        assert_eq!(tris_of(&draws[0]).len(), 12);

        let mut bad = cube_draw(1.0);
        bad.params[0][0] = f32::NAN;
        let bad_scene = Scene {
            objects: vec![(7u64, vec![bad])],
            ..Default::default()
        };
        let mut draws = vec![requester];
        apply_with(&mut draws, &effect, 0, 1, &bad_scene, &BTreeMap::new()).unwrap();
        assert_eq!(tris_of(&draws[0]).len(), 12);
    }

    #[test]
    fn scene_shrinkwrap_uses_relative_transform() {
        let mut requester = quad_draw(-0.4, -0.4, 0.4, 0.4, 1.0);
        set_world(&mut requester, [0.0, 0.0, 5.0], [1.0; 3], [0.0; 3]);
        let mut target = cube_draw(1.0);
        set_world(&mut target, [0.0, 0.0, 5.0], [1.0; 3], [0.0; 3]);
        let scene = Scene {
            objects: vec![(3u64, vec![target])],
            ..Default::default()
        };
        let effect = json!({"Modifiers": [{
            "$type": "D3DShrinkwrapModifier", "Mode": 0, "Snap": 0,
            "TargetSource": 0, "TargetLayer": 3, "Offset": 0.0, "Mix": 1.0
        }]});
        let mut draws = vec![requester];
        apply_with(&mut draws, &effect, 0, 1, &scene, &BTreeMap::new()).unwrap();
        for v in draws[0].mesh.iter() {
            assert!(close(v[2], 0.5));
        }
    }

    #[test]
    fn displace_image_only_reads_mapped_resolved_paths() {
        let path =
            std::env::temp_dir().join(format!("svvm_deform_disp_{}.png", std::process::id()));
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255]));
        img.save(&path).unwrap();
        let raw = path.to_string_lossy().to_string();
        let effect = json!({"Modifiers": [{
            "$type": "D3DDisplaceModifier", "Texture": 4, "ImagePath": raw,
            "Direction": 3, "Strength": 1.0, "Midlevel": 0.5,
            "Scale": 1.0, "Coord": 1
        }]});

        // The raw path exists, but without a maps entry it must not be opened.
        let mut draws = vec![quad_draw(0.1, 0.1, 0.9, 0.9, 0.0)];
        apply_with(
            &mut draws,
            &effect,
            0,
            1,
            &Scene::default(),
            &BTreeMap::new(),
        )
        .unwrap();
        for v in draws[0].mesh.iter() {
            assert!(close(v[2], 0.0));
        }

        let mut maps = BTreeMap::new();
        maps.insert(raw.clone(), raw.clone());
        let mut draws = vec![quad_draw(0.1, 0.1, 0.9, 0.9, 0.0)];
        apply_with(&mut draws, &effect, 0, 1, &Scene::default(), &maps).unwrap();
        for v in draws[0].mesh.iter() {
            assert!(close(v[2], 0.5));
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn geometry_nodes_payload_and_modifier_limit() {
        let m = parse_mod(
            &json!({"Type": 100, "GeometryNodesJson": "{\"nodes\":[]}"}),
            0,
            1,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(m.kind, Kind::GeometryNodes);
        assert_eq!(m.geometry_nodes, json!("{\"nodes\":[]}"));

        let m = parse_mod(&json!({"Type": 100}), 0, 1, true)
            .unwrap()
            .unwrap();
        assert_eq!(m.geometry_nodes, Value::Null);

        let mods: Vec<Value> = (0..MAX_MODIFIERS + 1)
            .map(|_| json!({"$type": "D3DTriangulateModifier"}))
            .collect();
        let mut draws = vec![quad_draw(-1.0, -1.0, 1.0, 1.0, 0.0)];
        assert!(apply(&mut draws, &json!({"Modifiers": mods}), 0, 1).is_err());
    }
}
