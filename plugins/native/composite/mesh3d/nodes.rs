//! Iyahon `GeometryNodesJson` (`IGN1:`) graph evaluator.
//!
//! Native port of `Viewport3D/GeometryNodes/GeometryNodeEvaluator.cs`: only the
//! subgraph reachable from the group output is evaluated, in topological order,
//! so cycles and long chains cannot recurse without bound. Nodes needing scene
//! context (other layers, audio, camera, layer textures, boolean solving) are
//! rejected with descriptive errors when reachable.
use super::*;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
const MAX_SOURCE: usize = 4 << 20;
const MAX_NODES: usize = 512;
const MAX_LINKS: usize = 4096;
const MAX_FACES: usize = 120_000;
const MAX_VERTS: usize = 150_000;
const MAX_POINTS: usize = 4000;
const MAX_DEPTH: i32 = 64;
const FPS: f32 = 30.0;
const DEG: f32 = std::f32::consts::PI / 180.0;
const TAU: f32 = std::f32::consts::TAU;
type V2 = [f32; 2];
type V3 = [f32; 3];
type M3 = [[f32; 3]; 3];
const Z: V3 = [0.; 3];
const O: V3 = [1.; 3];
const UX: V3 = [1., 0., 0.];
const UY: V3 = [0., 1., 0.];
const UZ: V3 = [0., 0., 1.];
fn va(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn vs(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn vm(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn vp(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
fn vneg(a: V3) -> V3 {
    [-a[0], -a[1], -a[2]]
}
fn vd(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn vc(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn vl(a: V3) -> f32 {
    vd(a, a).sqrt()
}
fn vdist(a: V3, b: V3) -> f32 {
    vl(vs(a, b))
}
fn vn(a: V3, fb: V3) -> V3 {
    let l = vd(a, a);
    if l > 1e-10 { vm(a, 1.0 / l.sqrt()) } else { fb }
}
fn fl(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn vl3(a: V3, b: V3, t: f32) -> V3 {
    [fl(a[0], b[0], t), fl(a[1], b[1], t), fl(a[2], b[2], t)]
}
fn fin3(v: V3) -> bool {
    v.iter().all(|x| x.is_finite())
}
fn nz(v: f32) -> f32 {
    if v.abs() < 1e-4 {
        if v >= 0. { 1e-4 } else { -1e-4 }
    } else {
        v
    }
}
fn avg(v: V3) -> f32 {
    (v[0] + v[1] + v[2]) / 3.
}
fn nk(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .flat_map(char::to_lowercase)
        .collect()
}
fn rmul(v: V3, m: M3) -> V3 {
    [
        v[0] * m[0][0] + v[1] * m[1][0] + v[2] * m[2][0],
        v[0] * m[0][1] + v[1] * m[1][1] + v[2] * m[2][1],
        v[0] * m[0][2] + v[1] * m[1][2] + v[2] * m[2][2],
    ]
}
fn mmul(a: M3, b: M3) -> M3 {
    let mut r = [[0.; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    r
}
fn emat(deg: V3) -> M3 {
    let (sx, cx) = (deg[0] * DEG).sin_cos();
    let (sy, cy) = (deg[1] * DEG).sin_cos();
    let (sz, cz) = (deg[2] * DEG).sin_cos();
    let rx = [[1., 0., 0.], [0., cx, sx], [0., -sx, cx]];
    let ry = [[cy, 0., -sy], [0., 1., 0.], [sy, 0., cy]];
    let rz = [[cz, sz, 0.], [-sz, cz, 0.], [0., 0., 1.]];
    mmul(mmul(rx, ry), rz)
}
fn qmat(q: [f32; 4]) -> M3 {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz, wx, wy, wz) = (x * y, x * z, y * z, w * x, w * y, w * z);
    [
        [1. - 2. * (yy + zz), 2. * (xy + wz), 2. * (xz - wy)],
        [2. * (xy - wz), 1. - 2. * (xx + zz), 2. * (yz + wx)],
        [2. * (xz + wy), 2. * (yz - wx), 1. - 2. * (xx + yy)],
    ]
}
fn qbetween(from: V3, to: V3) -> [f32; 4] {
    let d = vd(from, to).clamp(-1., 1.);
    if d > 0.99999 {
        return [0., 0., 0., 1.];
    }
    if d < -0.99999 {
        let ortho = if from[0].abs() < 0.9 {
            vn(vc(from, UX), UX)
        } else {
            vn(vc(from, UY), UY)
        };
        let (s, c) = std::f32::consts::FRAC_PI_2.sin_cos();
        return [ortho[0] * s, ortho[1] * s, ortho[2] * s, c];
    }
    let axis = vn(vc(from, to), UX);
    let (s, c) = (d.acos() * 0.5).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}
fn qnorm(q: [f32; 4]) -> [f32; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 1e-8 {
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    } else {
        [0., 0., 0., 1.]
    }
}
fn qeuler(q: [f32; 4]) -> V3 {
    let m = qmat(qnorm(q));
    let rx = (-m[2][1]).clamp(-1., 1.).asin();
    let (ry, rz) = if rx.cos().abs() > 1e-4 {
        (m[2][0].atan2(m[2][2]), m[0][1].atan2(m[1][1]))
    } else {
        ((-m[0][2]).atan2(m[0][0]), 0.)
    };
    [rx / DEG, ry / DEG, rz / DEG]
}
fn deuler(dir: V3) -> V3 {
    let d = vn(dir, UY);
    if vd(vs(d, UY), vs(d, UY)) < 1e-6 {
        return Z;
    }
    if vd(vs(d, vneg(UY)), vs(d, vneg(UY))) < 1e-6 {
        return [180., 0., 0.];
    }
    let axis = vn(vc(UY, d), UX);
    let (s, c) = (vd(UY, d).clamp(-1., 1.).acos() * 0.5).sin_cos();
    qeuler([axis[0] * s, axis[1] * s, axis[2] * s, c])
}
#[derive(Clone, Copy)]
struct Xf {
    s: V3,
    m: M3,
    t: V3,
}
impl Xf {
    fn new(s: V3, rot: V3, t: V3, nonzero: bool) -> Self {
        Self {
            s: if nonzero {
                [nz(s[0]), nz(s[1]), nz(s[2])]
            } else {
                s
            },
            m: emat(rot),
            t,
        }
    }
    fn det(self) -> f32 {
        self.s[0] * self.s[1] * self.s[2]
    }
    fn pos(self, p: V3) -> V3 {
        va(rmul(vp(p, self.s), self.m), self.t)
    }
    fn nrm(self, n: V3) -> V3 {
        vn(rmul(vp(n, self.s), self.m), UY)
    }
}
#[derive(Clone, Copy, Default)]
struct V {
    p: V3,
    n: V3,
    c: [f32; 4],
    uv: V2,
}
#[derive(Clone, Copy, Default)]
struct F {
    v: [u32; 3],
    uv: [V2; 3],
    mat: usize,
    smooth: bool,
    n: V3,
}
#[derive(Clone, Copy)]
struct P {
    p: V3,
    n: V3,
    rot: V3,
    scale: V3,
    radius: f32,
    index: i32,
}
#[derive(Clone, Default)]
struct Geo {
    vs: Vec<V>,
    fs: Vec<F>,
    pts: Vec<P>,
    mats: Vec<Draw>,
}
fn pkey(p: V3) -> (i64, i64, i64) {
    (
        (p[0] as f64 * 1e4).round() as i64,
        (p[1] as f64 * 1e4).round() as i64,
        (p[2] as f64 * 1e4).round() as i64,
    )
}
fn fnormal(a: V3, b: V3, c: V3) -> V3 {
    vn(vc(vs(b, a), vs(c, a)), UY)
}
impl Geo {
    fn recalc(&mut self) {
        let mut sums: HashMap<(i64, i64, i64), V3> = HashMap::new();
        for fi in 0..self.fs.len() {
            let v = self.fs[fi].v;
            let n = fnormal(
                self.vs[v[0] as usize].p,
                self.vs[v[1] as usize].p,
                self.vs[v[2] as usize].p,
            );
            self.fs[fi].n = n;
            for idx in v {
                let p = self.vs[idx as usize].p;
                let s = sums.entry(pkey(p)).or_insert(Z);
                *s = va(*s, n);
            }
        }
        for v in &mut self.vs {
            if let Some(s) = sums.get(&pkey(v.p)) {
                v.n = vn(*s, UY);
            } else if !fin3(v.n) || vd(v.n, v.n) < 1e-12 {
                v.n = UY;
            }
        }
    }
}
fn default_draw() -> Draw {
    let mut d = Draw::default();
    d.extra.unit = 1.0;
    d.params = [
        [0., 0., 0., 1000.],
        [1., 1., 1., 1.],
        [0., 0., 0., 1.],
        [1.; 4],
        [1920., 1080., 0., 0.],
    ];
    d.material = [0., 0.5, 0., 0.];
    d
}
fn default_mat(input: &Geo) -> Vec<Draw> {
    vec![input.mats.first().cloned().unwrap_or_else(default_draw)]
}
fn same_slot(a: &Draw, b: &Draw) -> bool {
    a.material == b.material
        && a.params == b.params
        && a.extra.unit == b.extra.unit
        && match (&a.texture, &b.texture) {
            (None, None) => true,
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            _ => false,
        }
}
fn merge_mats(dst: &mut Geo, src: &Geo) -> usize {
    if dst.mats.is_empty() {
        dst.mats = src.mats.clone();
        if dst.mats.is_empty() {
            dst.mats.push(default_draw());
        }
        return 0;
    }
    if src.mats.is_empty() || (src.mats.len() == 1 && same_slot(&dst.mats[0], &src.mats[0])) {
        return 0;
    }
    let off = dst.mats.len();
    dst.mats.extend(src.mats.iter().cloned());
    off
}
fn append_mesh(dst: &mut Geo, src: &Geo, xf: Option<Xf>, same_mats: bool) -> Result<(), String> {
    if src.vs.is_empty() || src.fs.is_empty() {
        return Ok(());
    }
    if dst.fs.len() + src.fs.len() > MAX_FACES || dst.vs.len() + src.vs.len() > MAX_VERTS {
        return Err("GeometryNodesJson output exceeds the geometry budget".into());
    }
    let off = if same_mats { 0 } else { merge_mats(dst, src) };
    let vo = dst.vs.len() as u32;
    let flip = xf.is_some_and(|x| x.det() < 0.);
    for v in &src.vs {
        let mut nv = *v;
        if let Some(x) = xf {
            nv.p = x.pos(v.p);
            nv.n = x.nrm(v.n);
        }
        dst.vs.push(nv);
    }
    let max_mat = dst.mats.len().saturating_sub(1);
    for f in &src.fs {
        let mut nf = F {
            v: [f.v[0] + vo, f.v[1] + vo, f.v[2] + vo],
            uv: f.uv,
            mat: (f.mat + off).min(max_mat),
            smooth: f.smooth,
            n: xf.map_or(f.n, |x| x.nrm(f.n)),
        };
        if flip {
            nf.v.swap(1, 2);
            nf.uv.swap(1, 2);
        }
        dst.fs.push(nf);
    }
    Ok(())
}
fn from_draws(draws: &[Draw]) -> Geo {
    let mut g = Geo::default();
    for d in draws {
        let mat = g.mats.len();
        g.mats.push(d.clone());
        for (ti, tri) in d.mesh.chunks_exact(3).enumerate() {
            let base = g.vs.len() as u32;
            let mut vs = [V::default(); 3];
            for k in 0..3 {
                let m = tri[k];
                let uv = d.uv.get(ti * 3 + k).copied().unwrap_or([0.; 2]);
                vs[k] = V {
                    p: [m[0], m[1], m[2]],
                    n: [m[3], m[4], m[5]],
                    c: [m[6], m[7], m[8], m[9]],
                    uv,
                };
            }
            let n = fnormal(vs[0].p, vs[1].p, vs[2].p);
            g.vs.extend(vs);
            g.fs.push(F {
                v: [base, base + 1, base + 2],
                uv: [vs[0].uv, vs[1].uv, vs[2].uv],
                mat,
                smooth: true,
                n,
            });
        }
    }
    g
}
fn to_draws(g: &mut Geo) -> Vec<Draw> {
    if g.fs.is_empty() {
        return Vec::new();
    }
    g.recalc();
    let n = g.mats.len().max(1);
    let mut buckets: Vec<(Vec<[f32; 10]>, Vec<V2>)> =
        (0..n).map(|_| (Vec::new(), Vec::new())).collect();
    for f in &g.fs {
        let (m, uv) = &mut buckets[f.mat.min(n - 1)];
        for k in 0..3 {
            let v = g.vs[f.v[k] as usize];
            let nn = if f.smooth { v.n } else { f.n };
            m.push([
                v.p[0], v.p[1], v.p[2], nn[0], nn[1], nn[2], v.c[0], v.c[1], v.c[2], v.c[3],
            ]);
            uv.push(f.uv[k]);
        }
    }
    let mut out = Vec::new();
    for (i, (m, uv)) in buckets.into_iter().enumerate() {
        if m.is_empty() {
            continue;
        }
        let mut d = g.mats.get(i).cloned().unwrap_or_else(default_draw);
        d.mesh = Arc::new(m);
        d.uv = Arc::new(uv);
        out.push(d);
    }
    out
}
fn addv(g: &mut Geo, p: V3, uv: V2, n: V3) -> u32 {
    let id = g.vs.len() as u32;
    g.vs.push(V {
        p,
        n,
        c: [1.; 4],
        uv,
    });
    id
}
fn pushf(g: &mut Geo, v: [u32; 3], uv: [V2; 3], mat: usize, smooth: bool) {
    g.fs.push(F {
        v,
        uv,
        mat,
        smooth,
        n: Z,
    });
}
fn pusht(g: &mut Geo, a: u32, b: u32, c: u32, mat: usize, smooth: bool) {
    let uv = [
        g.vs[a as usize].uv,
        g.vs[b as usize].uv,
        g.vs[c as usize].uv,
    ];
    pushf(g, [a, b, c], uv, mat, smooth);
}
fn pushq(g: &mut Geo, a: u32, b: u32, c: u32, d: u32, mat: usize, smooth: bool) {
    pusht(g, a, b, c, mat, smooth);
    pusht(g, a, c, d, mat, smooth);
}
fn pushquv(g: &mut Geo, v: [u32; 4], uv: [V2; 4], mat: usize, smooth: bool) {
    pushf(g, [v[0], v[1], v[2]], [uv[0], uv[1], uv[2]], mat, smooth);
    pushf(g, [v[0], v[2], v[3]], [uv[0], uv[2], uv[3]], mat, smooth);
}
fn pushpoly(g: &mut Geo, ids: &[u32], uvs: &[V2], mat: usize, smooth: bool) {
    for i in 1..ids.len().saturating_sub(1) {
        pushf(
            g,
            [ids[0], ids[i], ids[i + 1]],
            [uvs[0], uvs[i], uvs[i + 1]],
            mat,
            smooth,
        );
    }
}
fn point_markers(g: &mut Geo) -> Result<(), String> {
    if g.pts.is_empty() {
        return Ok(());
    }
    if g.mats.is_empty() {
        g.mats.push(default_draw());
    }
    let r = 0.04;
    let mut m = Geo {
        mats: vec![g.mats[0].clone()],
        ..Default::default()
    };
    for (p, n) in [
        ([r, 0., 0.], [1., 0., 0.]),
        ([-r, 0., 0.], [-1., 0., 0.]),
        ([0., r, 0.], [0., 1., 0.]),
        ([0., -r, 0.], [0., -1., 0.]),
        ([0., 0., r], [0., 0., 1.]),
        ([0., 0., -r], [0., 0., -1.]),
    ] {
        addv(&mut m, p, [0.; 2], n);
    }
    for f in [
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ] {
        pusht(&mut m, f[0], f[1], f[2], 0, false);
    }
    m.recalc();
    for p in g.pts.iter().take(1000).copied().collect::<Vec<_>>() {
        append_mesh(g, &m, Some(Xf::new(p.scale, Z, p.p, true)), true)?;
    }
    Ok(())
}
// ── Graph parsing ───────────────────────────────────────────────────────────
const TYPES: &[(&str, u32)] = &[
    ("groupinput", 0),
    ("groupoutput", 1),
    ("scenetime", 102),
    ("position", 103),
    ("normal", 104),
    ("index", 105),
    ("value", 106),
    ("integer", 107),
    ("vectorinput", 108),
    ("randomvalue", 109),
    ("objectinfo", 110),
    ("uvmap", 111),
    ("audioreactive", 112),
    ("camerainfo", 113),
    ("meshcube", 200),
    ("meshuvsphere", 201),
    ("meshicosphere", 202),
    ("meshcylinder", 203),
    ("meshcone", 204),
    ("meshtorus", 205),
    ("meshgrid", 206),
    ("meshcircle", 207),
    ("curveline", 210),
    ("curvecircle", 211),
    ("curvespiral", 212),
    ("transformgeometry", 300),
    ("joingeometry", 301),
    ("setposition", 302),
    ("subdividemesh", 303),
    ("extrudemesh", 304),
    ("setshadesmooth", 305),
    ("flipfaces", 306),
    ("setmaterialindex", 307),
    ("triangulate", 308),
    ("solidify", 309),
    ("simpledeform", 310),
    ("meshboolean", 311),
    ("curvetomesh", 313),
    ("deletegeometry", 314),
    ("scaleelements", 315),
    ("splitedges", 316),
    ("boundingbox", 317),
    ("geometryproximity", 318),
    ("resamplecurve", 319),
    ("setcurveradius", 320),
    ("mergebydistance", 321),
    ("separategeometry", 322),
    ("realizeinstances", 323),
    ("camerafollowcurve", 324),
    ("distributepointsonfaces", 400),
    ("meshtopoints", 401),
    ("instanceonpoints", 402),
    ("noisetexture", 500),
    ("wavetexture", 501),
    ("voronoitexture", 502),
    ("layertexture", 503),
    ("math", 600),
    ("maprange", 601),
    ("vectormath", 602),
    ("combinexyz", 603),
    ("separatexyz", 604),
    ("compare", 605),
    ("colorramp", 606),
    ("mix", 607),
    ("aligneulertovector", 608),
    ("booleanmath", 609),
    ("switch", 610),
];
#[derive(Clone)]
struct Node {
    id: i32,
    kind: u32,
    label: String,
    p: HashMap<String, Value>,
}
struct Graph {
    nodes: HashMap<i32, Node>,
    in_links: HashMap<(i32, String), (i32, String)>,
    to_links: HashMap<i32, Vec<(i32, String)>>,
    out_sockets: HashMap<i32, Vec<String>>,
}
fn get_ci<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    obj.get(key).or_else(|| {
        let k = nk(key);
        obj.iter().find(|(n, _)| nk(n) == k).map(|(_, v)| v)
    })
}
fn as_i32(v: &Value) -> Option<i32> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .filter(|x| x.is_finite())
            .map(|x| x.round() as i32),
        Value::String(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .map(|x| x.round() as i32),
        _ => None,
    }
}
fn type_label(kind: u32, fb: &str) -> String {
    TYPES
        .iter()
        .find(|(_, k)| *k == kind)
        .map(|(n, _)| n.to_string())
        .unwrap_or_else(|| fb.to_string())
}
fn parse_graph(data: &Value) -> Result<Option<Graph>, String> {
    let owned;
    let root: &Value = match data {
        Value::String(s) => {
            if s.len() > MAX_SOURCE {
                return Err("GeometryNodesJson exceeds source size limit".into());
            }
            let text = s.trim();
            if text.is_empty() {
                return Ok(None);
            }
            let text = text.strip_prefix("IGN1:").unwrap_or(text);
            owned = serde_json::from_str::<Value>(text)
                .map_err(|e| format!("GeometryNodesJson: {e}"))?;
            &owned
        }
        Value::Object(_) => data,
        Value::Null => return Ok(None),
        _ => return Err("GeometryNodesJson must be a JSON string or object".into()),
    };
    let Some(obj) = root.as_object() else {
        return Err("GeometryNodesJson must contain an object".into());
    };
    let raw_nodes = match get_ci(obj, "Nodes") {
        Some(Value::Array(a)) => a,
        None | Some(Value::Null) => return Ok(None),
        _ => return Err("GeometryNodesJson.Nodes must be an array".into()),
    };
    if raw_nodes.is_empty() {
        return Ok(None);
    }
    if raw_nodes.len() > MAX_NODES {
        return Err("GeometryNodesJson exceeds node count limit".into());
    }
    let raw_links = match get_ci(obj, "Links") {
        Some(Value::Array(a)) => a.as_slice(),
        None | Some(Value::Null) => &[],
        _ => return Err("GeometryNodesJson.Links must be an array".into()),
    };
    if raw_links.len() > MAX_LINKS {
        return Err("GeometryNodesJson exceeds link count limit".into());
    }
    let mut nodes = HashMap::new();
    for entry in raw_nodes {
        let Some(eo) = entry.as_object() else {
            continue;
        };
        let Some(id) = get_ci(eo, "Id").and_then(as_i32) else {
            continue;
        };
        if nodes.contains_key(&id) {
            continue;
        }
        let Some(raw_type) = get_ci(eo, "Type") else {
            continue;
        };
        let (kind, label) = match raw_type {
            Value::String(s) if as_i32(raw_type).is_none() => {
                let n = nk(s);
                match TYPES.iter().find(|(name, _)| *name == n) {
                    Some((_, k)) => (*k, s.clone()),
                    None => (u32::MAX, s.clone()),
                }
            }
            Value::String(_) | Value::Number(_) => {
                let Some(n) = as_i32(raw_type) else { continue };
                let k = n as u32;
                (k, type_label(k, &n.to_string()))
            }
            _ => continue,
        };
        let mut p = HashMap::new();
        for map_name in [
            "FloatParams",
            "IntParams",
            "BoolParams",
            "VectorParams",
            "StringParams",
        ] {
            if let Some(Value::Object(map)) = get_ci(eo, map_name) {
                for (k, v) in map {
                    p.entry(nk(k)).or_insert_with(|| v.clone());
                }
            }
        }
        nodes.insert(id, Node { id, kind, label, p });
    }
    let (mut in_links, mut to_links, mut out_sockets): (
        HashMap<_, _>,
        HashMap<i32, Vec<(i32, String)>>,
        HashMap<i32, Vec<String>>,
    ) = (HashMap::new(), HashMap::new(), HashMap::new());
    for entry in raw_links {
        let Some(eo) = entry.as_object() else {
            continue;
        };
        let Some(from_id) = get_ci(eo, "FromNodeId").and_then(as_i32) else {
            continue;
        };
        let Some(to_id) = get_ci(eo, "ToNodeId").and_then(as_i32) else {
            continue;
        };
        if from_id == to_id || !nodes.contains_key(&from_id) || !nodes.contains_key(&to_id) {
            continue;
        }
        let (Some(Value::String(fs)), Some(Value::String(ts))) =
            (get_ci(eo, "FromSocket"), get_ci(eo, "ToSocket"))
        else {
            continue;
        };
        let (fs, ts) = (nk(fs), nk(ts));
        if in_links.contains_key(&(to_id, ts.clone())) {
            continue;
        }
        in_links.insert((to_id, ts), (from_id, fs.clone()));
        to_links
            .entry(to_id)
            .or_default()
            .push((from_id, fs.clone()));
        let os = out_sockets.entry(from_id).or_default();
        if !os.contains(&fs) {
            os.push(fs);
        }
    }
    Ok(Some(Graph {
        nodes,
        in_links,
        to_links,
        out_sockets,
    }))
}
fn num_f32(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map(|x| x as f32),
        Value::String(s) => s.trim().parse::<f32>().ok().filter(|x| x.is_finite()),
        Value::Bool(b) => Some(if *b { 1. } else { 0. }),
        _ => None,
    }
}
impl Node {
    fn raw(&self, key: &str) -> Option<&Value> {
        self.p.get(&nk(key))
    }
    fn f32(&self, key: &str, d: f32) -> f32 {
        self.raw(key).and_then(num_f32).unwrap_or(d)
    }
    fn i32(&self, key: &str, d: i32) -> i32 {
        match self.raw(key) {
            Some(Value::Bool(_)) | None => d,
            Some(Value::Number(n)) => n
                .as_f64()
                .filter(|x| x.is_finite())
                .map(|x| x.round() as i32)
                .unwrap_or(d),
            Some(Value::String(s)) => s
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .map(|x| x.round() as i32)
                .unwrap_or(d),
            _ => d,
        }
    }
    fn bool(&self, key: &str, d: bool) -> bool {
        match self.raw(key) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.),
            Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => true,
                "false" | "0" | "no" | "off" | "" => false,
                _ => d,
            },
            _ => d,
        }
    }
    fn vec(&self, key: &str, d: V3) -> V3 {
        match self.raw(key) {
            Some(Value::Array(a)) if a.len() >= 3 => [
                num_f32(&a[0]).unwrap_or(d[0]),
                num_f32(&a[1]).unwrap_or(d[1]),
                num_f32(&a[2]).unwrap_or(d[2]),
            ],
            Some(v @ Value::Number(_)) => num_f32(v).map_or(d, |n| [n; 3]),
            _ => d,
        }
    }
    fn str(&self, key: &str, d: &str) -> String {
        match self.raw(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => d.to_string(),
        }
    }
}
// ── Socket defaults ─────────────────────────────────────────────────────────
enum Def {
    F(f32),
    I(i32),
    B(bool),
    V(V3),
}
fn def(kind: u32, s: &str) -> Def {
    use Def::*;
    match (kind, s) {
        (200, "size") => V(O),
        (200, "verticesx" | "verticesy" | "verticesz") => I(2),
        (201, "segments") => I(24),
        (201, "rings") => I(16),
        (201 | 202 | 203 | 204 | 205 | 207, "radius") => F(0.5),
        (202, "subdivisions") => I(2),
        (203 | 204, "vertices") => I(24),
        (203 | 204, "depth") => F(1.),
        (205, "majorsegments") => I(28),
        (205, "minorsegments") => I(14),
        (205, "tuberatio") => F(0.35),
        (206, "sizex" | "sizey") => F(2.),
        (206, "verticesx" | "verticesy") => I(16),
        (207, "vertices") => I(24),
        (210, "start") => V([-1., 0., 0.]),
        (210, "end") => V([1., 0., 0.]),
        (210, "count") => I(10),
        (211, "resolution") => I(24),
        (211, "radius") => F(1.),
        (212, "resolution") => I(36),
        (212, "rotations") => F(3.),
        (212, "startradius") => F(0.2),
        (212, "endradius") => F(1.2),
        (212, "height") => F(1.6),
        (300, "translation" | "rotation") => V(Z),
        (300, "scale") => V(O),
        (302, "selection") => B(true),
        (302, "position" | "offset") => V(Z),
        (305, "selection" | "shadesmooth") => B(true),
        (310, "angle") => F(45.),
        (313, "radius") => F(0.08),
        (313, "resolution") => I(12),
        (313, "fillcaps") => B(true),
        (400, "count") => I(50),
        (400, "seed") => I(0),
        (401, "selection") => B(true),
        (402, "selection" | "alignrotation") => B(true),
        (402, "rotation") => V(Z),
        (402, "scale") => V(O),
        (500, "vector") => V(Z),
        (500, "w") => F(0.),
        (500, "scale") => F(2.5),
        (500, "detail") => F(2.),
        (501, "vector") => V(Z),
        (501, "scale") => F(3.),
        (501, "distortion" | "phaseoffset") => F(0.),
        (502, "vector") => V(Z),
        (502, "scale") => F(3.),
        (502, "randomness") => F(1.),
        (600, "a") => F(0.),
        (600, "b") => F(1.),
        (601, "value") => F(0.5),
        (601, "frommin" | "tomin") => F(0.),
        (601, "frommax" | "tomax") => F(1.),
        (601, "clamp") => B(true),
        (602, "a") => V(Z),
        (602, "b") => V(O),
        (602, "scale") => F(1.),
        (603, "x" | "y" | "z") => F(0.),
        (604, "vector") => V(Z),
        (605, "a" | "b") => F(0.),
        (605, "epsilon") => F(0.001),
        (607, "factor") => F(0.5),
        (607, "clamp") => B(true),
        (607, "a") => F(0.),
        (607, "b") => F(1.),
        (607, "veca") => V(Z),
        (607, "vecb") => V(O),
        (609, "a" | "b") => B(true),
        (610, "switch") => B(false),
        (610, "falsefloat") => F(0.),
        (610, "truefloat") => F(1.),
        (610, "falsevec") => V(Z),
        (610, "truevec") => V(O),
        (106, "value") => F(1.),
        (107, "value") => I(1),
        (108, "vector") => V(Z),
        (109, "min") => F(0.),
        (109, "max") => F(1.),
        (109, "id" | "seed") => I(0),
        _ => F(0.),
    }
}
fn df(k: u32, s: &str) -> f32 {
    match def(k, s) {
        Def::F(v) => v,
        Def::I(v) => v as f32,
        Def::B(v) => {
            if v {
                1.
            } else {
                0.
            }
        }
        Def::V(v) => v[0],
    }
}
fn di(k: u32, s: &str) -> i32 {
    match def(k, s) {
        Def::I(v) => v,
        _ => 0,
    }
}
fn db(k: u32, s: &str) -> bool {
    match def(k, s) {
        Def::B(v) => v,
        _ => false,
    }
}
fn dv(k: u32, s: &str) -> V3 {
    match def(k, s) {
        Def::V(v) => v,
        _ => Z,
    }
}
// ── Fields and evaluation ───────────────────────────────────────────────────
#[derive(Clone, Copy, Default)]
struct Time {
    frame: f32,
    seconds: f32,
    progress: f32,
}
impl Time {
    fn new(local: u64, duration: u64, fps: f32) -> Self {
        let fps = if fps > 0. { fps } else { FPS };
        Self {
            frame: local as f32,
            seconds: local as f32 / fps,
            progress: if duration > 1 {
                (local as f32 / (duration - 1) as f32).clamp(0., 1.)
            } else {
                0.
            },
        }
    }
}
#[derive(Clone, Copy, Default)]
struct FC {
    p: V3,
    n: V3,
    uv: V2,
    rot: V3,
    idx: i32,
    t: Time,
}
struct Ctx<'a> {
    graph: &'a Graph,
    input: Geo,
    cache: HashMap<(i32, String), Geo>,
    time: Time,
}
fn has_link(ctx: &Ctx, id: i32, sock: &str) -> bool {
    ctx.graph.in_links.contains_key(&(id, nk(sock)))
}
fn link_of<'a>(ctx: &'a Ctx, id: i32, sock: &str) -> Option<&'a (i32, String)> {
    ctx.graph.in_links.get(&(id, nk(sock)))
}
fn input_geo(ctx: &Ctx, id: i32, sock: &str) -> Geo {
    match link_of(ctx, id, sock) {
        Some((fid, fs)) => ctx
            .cache
            .get(&(*fid, fs.clone()))
            .cloned()
            .unwrap_or_default(),
        None => Geo::default(),
    }
}
fn fi(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> f32 {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_f32(ctx, *id, s, f, d + 1),
        None => {
            let k = nk(sock);
            node.f32(&k, df(node.kind, &k))
        }
    }
}
fn ii(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> i32 {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_f32(ctx, *id, s, f, d + 1).round() as i32,
        None => {
            let k = nk(sock);
            node.i32(&k, di(node.kind, &k))
        }
    }
}
fn bi(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> bool {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_f32(ctx, *id, s, f, d + 1) >= 0.5,
        None => {
            let k = nk(sock);
            node.bool(&k, db(node.kind, &k))
        }
    }
}
fn vi(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> V3 {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_vec(ctx, *id, s, f, d + 1),
        None => {
            let k = nk(sock);
            node.vec(&k, dv(node.kind, &k))
        }
    }
}
fn vctx(t: Time, v: &V, i: usize) -> FC {
    FC {
        p: v.p,
        n: v.n,
        uv: v.uv,
        rot: Z,
        idx: i as i32,
        t,
    }
}
fn pctx(t: Time, p: &P, i: usize) -> FC {
    FC {
        p: p.p,
        n: p.n,
        uv: [0.; 2],
        rot: p.rot,
        idx: i as i32,
        t,
    }
}
fn fctx(t: Time, g: &Geo, face: &F, i: usize) -> FC {
    let (mut sum, mut uv) = (Z, [0.; 2]);
    for k in 0..3 {
        let v = g.vs[face.v[k] as usize];
        sum = va(sum, v.p);
        uv[0] += face.uv[k][0];
        uv[1] += face.uv[k][1];
    }
    let n = if vd(face.n, face.n) > 1e-6 {
        vn(face.n, UY)
    } else {
        UY
    };
    FC {
        p: vm(sum, 1. / 3.),
        n,
        uv: [uv[0] / 3., uv[1] / 3.],
        rot: deuler(n),
        idx: i as i32,
        t,
    }
}
fn safe_mod(a: f32, b: f32) -> f32 {
    if b.abs() > 1e-6 {
        a - b * (a / b).floor()
    } else {
        0.
    }
}
fn math_op(op: &str, a: f32, b: f32) -> f32 {
    let r = match op {
        "Subtract" => a - b,
        "Multiply" => a * b,
        "Divide" => {
            if b.abs() > 1e-6 {
                a / b
            } else {
                0.
            }
        }
        "Power" => {
            if a < 0. && (b - b.round()).abs() > 1e-4 {
                0.
            } else {
                a.powf(b)
            }
        }
        "Sine" => a.sin(),
        "Cosine" => a.cos(),
        "Abs" => a.abs(),
        "Min" => a.min(b),
        "Max" => a.max(b),
        "Modulo" => safe_mod(a, b),
        "Floor" => a.floor(),
        "Round" => a.round(),
        "Sqrt" => {
            if a >= 0. {
                a.sqrt()
            } else {
                0.
            }
        }
        "PingPong" => {
            if b.abs() > 1e-6 {
                (safe_mod(a - b, 2. * b) - b).abs()
            } else {
                0.
            }
        }
        "SmoothMin" => {
            let k = 0.5f32;
            let h = (0.5 + 0.5 * (b - a) / k.max(1e-4)).clamp(0., 1.);
            b * (1. - h) + a * h - k * h * (1. - h)
        }
        _ => a + b,
    };
    if r.is_finite() { r } else { 0. }
}
fn vecmath(ctx: &Ctx, node: &Node, f: FC, d: i32) -> (V3, f32) {
    let (a, b, sc) = (
        vi(ctx, node, "A", f, d),
        vi(ctx, node, "B", f, d),
        fi(ctx, node, "Scale", f, d),
    );
    match node.str("Op", "Add").as_str() {
        "Subtract" => (vs(a, b), 0.),
        "Multiply" => (vp(a, b), 0.),
        "Scale" => (vm(a, sc), 0.),
        "Normalize" => {
            let l = vl(a);
            (if l > 1e-6 { vm(a, 1. / l) } else { Z }, l)
        }
        "Length" => {
            let l = vl(a);
            ([l; 3], l)
        }
        "Distance" => {
            let x = vdist(a, b);
            ([x; 3], x)
        }
        "Dot" => {
            let x = vd(a, b);
            ([x; 3], x)
        }
        "Cross" => (vc(a, b), 0.),
        "Modulo" => (
            [
                safe_mod(a[0], b[0]),
                safe_mod(a[1], b[1]),
                safe_mod(a[2], b[2]),
            ],
            0.,
        ),
        "Sine" => ([a[0].sin(), a[1].sin(), a[2].sin()], 0.),
        "Cosine" => ([a[0].cos(), a[1].cos(), a[2].cos()], 0.),
        _ => (va(a, b), 0.),
    }
}
fn hash01(a: i32, b: i32, c: i32) -> f32 {
    let mut h = (a as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((b as u32).wrapping_mul(668_265_263))
        .wrapping_add((c as u32).wrapping_mul(2_147_483_647))
        .wrapping_add(0x9e37_79b9);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_216.0
}
fn vnoise(p: V3) -> f32 {
    let (ix, iy, iz) = (
        p[0].floor() as i32,
        p[1].floor() as i32,
        p[2].floor() as i32,
    );
    let sm = |t: f32| t * t * (3. - 2. * t);
    let (fx, fy, fz) = (
        sm(p[0] - ix as f32),
        sm(p[1] - iy as f32),
        sm(p[2] - iz as f32),
    );
    let (c000, c100, c010, c110) = (
        hash01(ix, iy, iz),
        hash01(ix + 1, iy, iz),
        hash01(ix, iy + 1, iz),
        hash01(ix + 1, iy + 1, iz),
    );
    let (c001, c101, c011, c111) = (
        hash01(ix, iy, iz + 1),
        hash01(ix + 1, iy, iz + 1),
        hash01(ix, iy + 1, iz + 1),
        hash01(ix + 1, iy + 1, iz + 1),
    );
    fl(
        fl(fl(c000, c100, fx), fl(c010, c110, fx), fy),
        fl(fl(c001, c101, fx), fl(c011, c111, fx), fy),
        fz,
    )
}
fn fbm(p: V3, oct: i32) -> f32 {
    let (mut sum, mut amp, mut norm, mut q) = (0., 0.5, 0., p);
    for _ in 0..oct {
        sum += vnoise(q) * amp;
        norm += amp;
        q = vm(q, 2.03);
        amp *= 0.5;
    }
    if norm > 0. { sum / norm } else { 0.5 }
}
fn voronoi(p: V3, rnd: f32) -> f32 {
    let (ix, iy, iz) = (
        p[0].floor() as i32,
        p[1].floor() as i32,
        p[2].floor() as i32,
    );
    let mut best = f32::MAX;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy, cz) = (ix + dx, iy + dy, iz + dz);
                let r = [
                    hash01(cx, cy, cz),
                    hash01(cx + 17, cy - 31, cz + 7),
                    hash01(cx - 11, cy + 53, cz - 19),
                ];
                let pt = [
                    cx as f32 + 0.5 + (r[0] - 0.5) * rnd,
                    cy as f32 + 0.5 + (r[1] - 0.5) * rnd,
                    cz as f32 + 0.5 + (r[2] - 0.5) * rnd,
                ];
                let d = vs(p, pt);
                best = best.min(vd(d, d));
            }
        }
    }
    best.sqrt()
}
fn noise_s(ctx: &Ctx, node: &Node, f: FC, d: i32) -> (V3, i32) {
    let p = if has_link(ctx, node.id, "Vector") {
        vi(ctx, node, "Vector", f, d)
    } else {
        f.p
    };
    let w = fi(ctx, node, "W", f, d);
    let scale = fi(ctx, node, "Scale", f, d).max(0.001);
    let detail = fi(ctx, node, "Detail", f, d).round().clamp(1., 6.) as i32;
    (va(vm(p, scale), [w * 0.37, w * 0.71, w * 0.53]), detail)
}
fn wave_s(ctx: &Ctx, node: &Node, f: FC, d: i32) -> f32 {
    let p = if has_link(ctx, node.id, "Vector") {
        vi(ctx, node, "Vector", f, d)
    } else {
        f.p
    };
    let (scale, distort, phase) = (
        fi(ctx, node, "Scale", f, d),
        fi(ctx, node, "Distortion", f, d),
        fi(ctx, node, "PhaseOffset", f, d),
    );
    let dir = node.str("Direction", "X");
    let prof = node.str("Profile", "Sin");
    let mut coord = if dir.eq_ignore_ascii_case("Y") {
        p[1]
    } else if dir.eq_ignore_ascii_case("Z") {
        p[2]
    } else if dir.eq_ignore_ascii_case("Spherical") {
        vl(p)
    } else {
        p[0]
    };
    if distort.abs() > 1e-4 {
        coord += (fbm(vm(p, 2.), 2) - 0.5) * distort;
    }
    let n = coord * scale + phase;
    if prof.eq_ignore_ascii_case("Saw") {
        n - n.floor()
    } else if prof.eq_ignore_ascii_case("Tri") {
        1. - (((n - n.floor()) * 2.) - 1.).abs()
    } else {
        0.5 + 0.5 * (n * std::f32::consts::PI * 2.).sin()
    }
}
fn voro_s(ctx: &Ctx, node: &Node, f: FC, d: i32) -> f32 {
    let p = if has_link(ctx, node.id, "Vector") {
        vi(ctx, node, "Vector", f, d)
    } else {
        f.p
    };
    voronoi(
        vm(p, fi(ctx, node, "Scale", f, d).max(0.001)),
        fi(ctx, node, "Randomness", f, d).clamp(0., 1.),
    )
}
fn eval_f32(ctx: &Ctx, id: i32, socket: &str, f: FC, depth: i32) -> f32 {
    if depth > MAX_DEPTH {
        return 0.;
    }
    let Some(node) = ctx.graph.nodes.get(&id) else {
        return 0.;
    };
    match node.kind {
        102 => match socket {
            "frame" => f.t.frame,
            "progress" => f.t.progress,
            _ => f.t.seconds,
        },
        105 => f.idx as f32,
        106 => fi(ctx, node, "Value", f, depth),
        107 => ii(ctx, node, "Value", f, depth) as f32,
        109 => {
            let (mn, mx) = (
                fi(ctx, node, "Min", f, depth),
                fi(ctx, node, "Max", f, depth),
            );
            let idv = if has_link(ctx, node.id, "ID") {
                ii(ctx, node, "ID", f, depth)
            } else {
                f.idx
            };
            mn + (mx - mn) * hash01(idv, ii(ctx, node, "Seed", f, depth), 0)
        }
        500 => {
            let (sp, det) = noise_s(ctx, node, f, depth);
            fbm(sp, det)
        }
        501 => wave_s(ctx, node, f, depth),
        502 => voro_s(ctx, node, f, depth),
        600 => math_op(
            &node.str("Op", "Add"),
            fi(ctx, node, "A", f, depth),
            fi(ctx, node, "B", f, depth),
        ),
        601 => {
            let (val, fmin, fmax, tmin, tmax) = (
                fi(ctx, node, "Value", f, depth),
                fi(ctx, node, "FromMin", f, depth),
                fi(ctx, node, "FromMax", f, depth),
                fi(ctx, node, "ToMin", f, depth),
                fi(ctx, node, "ToMax", f, depth),
            );
            let span = fmax - fmin;
            let mut t = if span.abs() > 1e-6 {
                (val - fmin) / span
            } else {
                0.
            };
            if bi(ctx, node, "Clamp", f, depth) {
                t = t.clamp(0., 1.);
            }
            tmin + (tmax - tmin) * t
        }
        602 => {
            let (v, s) = vecmath(ctx, node, f, depth);
            if socket == "value" { s } else { v[0] }
        }
        604 => {
            let v = vi(ctx, node, "Vector", f, depth);
            match socket {
                "x" => v[0],
                "y" => v[1],
                _ => v[2],
            }
        }
        605 => {
            let (a, b, eps) = (
                fi(ctx, node, "A", f, depth),
                fi(ctx, node, "B", f, depth),
                fi(ctx, node, "Epsilon", f, depth).max(0.),
            );
            let ok = match node.str("Op", "Greater").as_str() {
                "GreaterEqual" => a >= b - eps,
                "Less" => a < b,
                "LessEqual" => a <= b + eps,
                "Equal" => (a - b).abs() <= eps,
                "NotEqual" => (a - b).abs() > eps,
                _ => a > b,
            };
            if ok { 1. } else { 0. }
        }
        607 => {
            let mut factor = fi(ctx, node, "Factor", f, depth);
            if bi(ctx, node, "Clamp", f, depth) {
                factor = factor.clamp(0., 1.);
            }
            if node.str("DataType", "Float").eq_ignore_ascii_case("Vector") || socket == "vecresult"
            {
                avg(vl3(
                    vi(ctx, node, "VecA", f, depth),
                    vi(ctx, node, "VecB", f, depth),
                    factor,
                ))
            } else {
                fl(
                    fi(ctx, node, "A", f, depth),
                    fi(ctx, node, "B", f, depth),
                    factor,
                )
            }
        }
        609 => {
            let (a, b) = (bi(ctx, node, "A", f, depth), bi(ctx, node, "B", f, depth));
            let r = match node.str("Op", "And").as_str() {
                "Or" => a || b,
                "Not" => !a,
                "Xor" => a ^ b,
                "Nand" => !(a && b),
                "Nor" => !(a || b),
                _ => a && b,
            };
            if r { 1. } else { 0. }
        }
        610 => {
            let cond = bi(ctx, node, "Switch", f, depth);
            if node
                .str("DataType", "Geometry")
                .eq_ignore_ascii_case("Vector")
                || socket == "outputvec"
            {
                avg(vi(
                    ctx,
                    node,
                    if cond { "TrueVec" } else { "FalseVec" },
                    f,
                    depth,
                ))
            } else {
                fi(
                    ctx,
                    node,
                    if cond { "TrueFloat" } else { "FalseFloat" },
                    f,
                    depth,
                )
            }
        }
        103 | 104 | 108 | 111 | 400 => avg(eval_vec(ctx, id, socket, f, depth)),
        _ => 0.,
    }
}
fn eval_vec(ctx: &Ctx, id: i32, socket: &str, f: FC, depth: i32) -> V3 {
    if depth > MAX_DEPTH {
        return Z;
    }
    let Some(node) = ctx.graph.nodes.get(&id) else {
        return Z;
    };
    match node.kind {
        103 => f.p,
        104 => f.n,
        111 => [f.uv[0], f.uv[1], 0.],
        108 => vi(ctx, node, "Vector", f, depth),
        109 => {
            let (mn, mx) = (
                fi(ctx, node, "Min", f, depth),
                fi(ctx, node, "Max", f, depth),
            );
            let idv = if has_link(ctx, node.id, "ID") {
                ii(ctx, node, "ID", f, depth)
            } else {
                f.idx
            };
            let seed = ii(ctx, node, "Seed", f, depth);
            if socket == "value" {
                [mn + (mx - mn) * hash01(idv, seed, 0); 3]
            } else {
                [
                    mn + (mx - mn) * hash01(idv, seed, 1),
                    mn + (mx - mn) * hash01(idv, seed, 2),
                    mn + (mx - mn) * hash01(idv, seed, 3),
                ]
            }
        }
        500 => {
            let (sp, det) = noise_s(ctx, node, f, depth);
            if socket == "fac" {
                [fbm(sp, det); 3]
            } else {
                [
                    fbm(va(sp, [13.1, 0., 0.]), det),
                    fbm(va(sp, [0., 29.7, 0.]), det),
                    fbm(va(sp, [0., 0., 47.3]), det),
                ]
            }
        }
        602 => {
            let (v, s) = vecmath(ctx, node, f, depth);
            if socket == "value" { [s; 3] } else { v }
        }
        603 => [
            fi(ctx, node, "X", f, depth),
            fi(ctx, node, "Y", f, depth),
            fi(ctx, node, "Z", f, depth),
        ],
        607 => {
            let mut factor = fi(ctx, node, "Factor", f, depth);
            if bi(ctx, node, "Clamp", f, depth) {
                factor = factor.clamp(0., 1.);
            }
            if node.str("DataType", "Float").eq_ignore_ascii_case("Vector") || socket == "vecresult"
            {
                vl3(
                    vi(ctx, node, "VecA", f, depth),
                    vi(ctx, node, "VecB", f, depth),
                    factor,
                )
            } else {
                [fl(
                    fi(ctx, node, "A", f, depth),
                    fi(ctx, node, "B", f, depth),
                    factor,
                ); 3]
            }
        }
        610 => {
            let cond = bi(ctx, node, "Switch", f, depth);
            if node
                .str("DataType", "Geometry")
                .eq_ignore_ascii_case("Float")
                || socket == "outputfloat"
            {
                [fi(
                    ctx,
                    node,
                    if cond { "TrueFloat" } else { "FalseFloat" },
                    f,
                    depth,
                ); 3]
            } else {
                vi(
                    ctx,
                    node,
                    if cond { "TrueVec" } else { "FalseVec" },
                    f,
                    depth,
                )
            }
        }
        400 => {
            if socket == "rotation" {
                f.rot
            } else {
                f.n
            }
        }
        _ => [eval_f32(ctx, id, socket, f, depth); 3],
    }
}
// ── Primitives ──────────────────────────────────────────────────────────────
fn add_plane(g: &mut Geo, origin: V3, u: V3, v: V3, n: V3, cu: i32, cv: i32, mat: usize) {
    let base = g.vs.len() as u32;
    for j in 0..cv {
        let tv = j as f32 / (cv - 1) as f32;
        for i in 0..cu {
            let tu = i as f32 / (cu - 1) as f32;
            addv(g, va(va(origin, vm(u, tu)), vm(v, tv)), [tu, tv], n);
        }
    }
    for j in 0..cv - 1 {
        for i in 0..cu - 1 {
            let i00 = base + (j * cu + i) as u32;
            let i10 = i00 + 1;
            let i01 = i00 + cu as u32;
            let i11 = i01 + 1;
            pushq(g, i00, i10, i11, i01, mat, false);
        }
    }
}
fn prim_cube(size: V3, vx: i32, vy: i32, vz: i32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    if vx == 2 && vy == 2 && vz == 2 {
        let h = vm(size, 0.5);
        for p in [
            [-h[0], -h[1], -h[2]],
            [h[0], -h[1], -h[2]],
            [h[0], h[1], -h[2]],
            [-h[0], h[1], -h[2]],
            [-h[0], -h[1], h[2]],
            [h[0], -h[1], h[2]],
            [h[0], h[1], h[2]],
            [-h[0], h[1], h[2]],
        ] {
            addv(&mut g, p, [0.; 2], Z);
        }
        let uv = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];
        for q in [
            [4, 5, 6, 7],
            [1, 0, 3, 2],
            [5, 1, 2, 6],
            [0, 4, 7, 3],
            [7, 6, 2, 3],
            [0, 1, 5, 4],
        ] {
            pushquv(&mut g, [q[0], q[1], q[2], q[3]], uv, 0, false);
        }
        g.recalc();
        return g;
    }
    let (hx, hy, hz) = (
        size[0].abs().max(0.005) * 0.5,
        size[1].abs().max(0.005) * 0.5,
        size[2].abs().max(0.005) * 0.5,
    );
    add_plane(
        &mut g,
        [-hx, -hy, hz],
        [2. * hx, 0., 0.],
        [0., 2. * hy, 0.],
        UZ,
        vx,
        vy,
        0,
    );
    add_plane(
        &mut g,
        [hx, -hy, -hz],
        [-2. * hx, 0., 0.],
        [0., 2. * hy, 0.],
        vneg(UZ),
        vx,
        vy,
        0,
    );
    add_plane(
        &mut g,
        [hx, -hy, hz],
        [0., 0., -2. * hz],
        [0., 2. * hy, 0.],
        UX,
        vz,
        vy,
        0,
    );
    add_plane(
        &mut g,
        [-hx, -hy, -hz],
        [0., 0., 2. * hz],
        [0., 2. * hy, 0.],
        vneg(UX),
        vz,
        vy,
        0,
    );
    add_plane(
        &mut g,
        [-hx, hy, hz],
        [2. * hx, 0., 0.],
        [0., 0., -2. * hz],
        UY,
        vx,
        vz,
        0,
    );
    add_plane(
        &mut g,
        [-hx, -hy, -hz],
        [2. * hx, 0., 0.],
        [0., 0., 2. * hz],
        vneg(UY),
        vx,
        vz,
        0,
    );
    g.recalc();
    g
}
fn prim_torus(maj: i32, min: i32, r: f32, ratio: f32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    let (ms, ns, tr) = (maj.clamp(3, 64), min.clamp(3, 32), ratio.clamp(0.05, 0.95));
    let (major, minor) = (r / (1. + tr), r / (1. + tr) * tr);
    let start = g.vs.len() as u32;
    for u in 0..ms {
        let phi = TAU * u as f32 / ms as f32;
        let radial = [phi.cos(), 0., -phi.sin()];
        for v in 0..ns {
            let th = TAU * v as f32 / ns as f32;
            addv(
                &mut g,
                va(
                    vm(radial, major + minor * th.cos()),
                    [0., minor * th.sin(), 0.],
                ),
                [u as f32 / ms as f32, v as f32 / ns as f32],
                UY,
            );
        }
    }
    for u in 0..ms {
        for v in 0..ns {
            let (u1, v1) = ((u + 1) % ms, (v + 1) % ns);
            pushq(
                &mut g,
                start + (u * ns + v) as u32,
                start + (u1 * ns + v) as u32,
                start + (u1 * ns + v1) as u32,
                start + (u * ns + v1) as u32,
                0,
                true,
            );
        }
    }
    g.recalc();
    g
}
fn prim_grid(sx: f32, sy: f32, vx: i32, vy: i32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    for iy in 0..vy {
        let v = iy as f32 / (vy - 1) as f32;
        for ix in 0..vx {
            let u = ix as f32 / (vx - 1) as f32;
            addv(&mut g, [(u - 0.5) * sx, 0., (v - 0.5) * sy], [u, v], UY);
        }
    }
    for iy in 0..vy - 1 {
        for ix in 0..vx - 1 {
            let i00 = (iy * vx + ix) as u32;
            pushq(
                &mut g,
                i00,
                i00 + vx as u32,
                i00 + vx as u32 + 1,
                i00 + 1,
                0,
                false,
            );
        }
    }
    g.recalc();
    g
}
fn prim_circle(verts: i32, r: f32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    let segs = verts.clamp(3, 64);
    let (mut ids, mut uvs) = (Vec::new(), Vec::new());
    for s in 0..segs {
        let th = TAU * s as f32 / segs as f32;
        let uv = [0.5 + 0.5 * th.cos(), 0.5 - 0.5 * th.sin()];
        ids.push(addv(&mut g, [th.cos() * r, th.sin() * r, 0.], uv, UZ));
        uvs.push(uv);
    }
    pushpoly(&mut g, &ids, &uvs, 0, false);
    g.recalc();
    g
}
fn eval_geo_node(ctx: &mut Ctx, node: &Node) -> Result<Geo, String> {
    let f = FC {
        t: ctx.time,
        ..Default::default()
    };
    let d = 0;
    Ok(match node.kind {
        0 => ctx.input.clone(),
        1 => Geo::default(),
        200 => prim_cube(
            vi(ctx, node, "Size", f, d),
            ii(ctx, node, "VerticesX", f, d).clamp(2, 32),
            ii(ctx, node, "VerticesY", f, d).clamp(2, 32),
            ii(ctx, node, "VerticesZ", f, d).clamp(2, 32),
            default_mat(&ctx.input),
        ),
        205 => prim_torus(
            ii(ctx, node, "MajorSegments", f, d).clamp(3, 64),
            ii(ctx, node, "MinorSegments", f, d).clamp(3, 32),
            fi(ctx, node, "Radius", f, d).clamp(0.01, 50.),
            fi(ctx, node, "TubeRatio", f, d).clamp(0.05, 0.95),
            default_mat(&ctx.input),
        ),
        206 => prim_grid(
            fi(ctx, node, "SizeX", f, d).clamp(0.01, 100.),
            fi(ctx, node, "SizeY", f, d).clamp(0.01, 100.),
            ii(ctx, node, "VerticesX", f, d).clamp(2, 96),
            ii(ctx, node, "VerticesY", f, d).clamp(2, 96),
            default_mat(&ctx.input),
        ),
        207 => prim_circle(
            ii(ctx, node, "Vertices", f, d).clamp(3, 64),
            fi(ctx, node, "Radius", f, d).clamp(0.01, 50.),
            default_mat(&ctx.input),
        ),
        210 => {
            let (p0, p1) = (vi(ctx, node, "Start", f, d), vi(ctx, node, "End", f, d));
            let cnt = ii(ctx, node, "Count", f, d).clamp(2, MAX_POINTS as i32) as usize;
            let dir = vs(p1, p0);
            let tang = if vd(dir, dir) > 1e-8 { vn(dir, UX) } else { UX };
            let rot = deuler(tang);
            Geo {
                pts: (0..cnt)
                    .map(|i| P {
                        p: vl3(p0, p1, i as f32 / (cnt - 1) as f32),
                        n: tang,
                        rot,
                        scale: O,
                        radius: 0.,
                        index: i as i32,
                    })
                    .collect(),
                ..Default::default()
            }
        }
        211 => {
            let (res, r) = (
                ii(ctx, node, "Resolution", f, d).clamp(3, MAX_POINTS as i32),
                fi(ctx, node, "Radius", f, d).clamp(0.01, 100.),
            );
            Geo {
                pts: (0..res)
                    .map(|i| {
                        let a = TAU * i as f32 / res as f32;
                        let rad = [a.cos(), 0., a.sin()];
                        P {
                            p: vm(rad, r),
                            n: rad,
                            rot: deuler([-a.sin(), 0., a.cos()]),
                            scale: O,
                            radius: 0.,
                            index: i,
                        }
                    })
                    .collect(),
                ..Default::default()
            }
        }
        212 => {
            let (res, rots) = (
                ii(ctx, node, "Resolution", f, d).clamp(3, MAX_POINTS as i32),
                fi(ctx, node, "Rotations", f, d).clamp(0.05, 50.),
            );
            let (r0, r1, h) = (
                fi(ctx, node, "StartRadius", f, d),
                fi(ctx, node, "EndRadius", f, d),
                fi(ctx, node, "Height", f, d),
            );
            Geo {
                pts: (0..res)
                    .map(|i| {
                        let t = i as f32 / (res - 1) as f32;
                        let a = TAU * rots * t;
                        let r = r0 + (r1 - r0) * t;
                        P {
                            p: [a.cos() * r, (t - 0.5) * h, a.sin() * r],
                            n: [a.cos(), 0., a.sin()],
                            rot: deuler([-a.sin(), 0., a.cos()]),
                            scale: O,
                            radius: 0.,
                            index: i,
                        }
                    })
                    .collect(),
                ..Default::default()
            }
        }
        300 => {
            let mut geo = input_geo(ctx, node.id, "Geometry");
            let (tr, rot, sc) = (
                vi(ctx, node, "Translation", f, d),
                vi(ctx, node, "Rotation", f, d),
                vi(ctx, node, "Scale", f, d),
            );
            let xf = Xf::new(sc, rot, tr, true);
            for v in &mut geo.vs {
                let (p, n) = (xf.pos(v.p), xf.nrm(v.n));
                v.p = p;
                v.n = n;
            }
            if xf.det() < 0. {
                for face in &mut geo.fs {
                    face.v.swap(1, 2);
                    face.uv.swap(1, 2);
                }
            }
            for p in &mut geo.pts {
                p.p = xf.pos(p.p);
                p.n = xf.nrm(p.n);
                p.rot = va(p.rot, rot);
                p.scale = vp(p.scale, sc);
            }
            geo.recalc();
            geo
        }
        301 => {
            let mut out = Geo::default();
            for name in ["GeoA", "GeoB", "GeoC", "GeoD"] {
                let part = input_geo(ctx, node.id, name);
                append_mesh(&mut out, &part, None, false)?;
                if !part.pts.is_empty() && out.pts.len() < MAX_POINTS {
                    let base = out.pts.len() as i32;
                    for k in 0..(MAX_POINTS - out.pts.len()).min(part.pts.len()) {
                        let mut p = part.pts[k];
                        p.index = base + k as i32;
                        out.pts.push(p);
                    }
                }
            }
            out
        }
        302 => {
            let mut geo = input_geo(ctx, node.id, "Geometry");
            let (hp, hs) = (
                has_link(ctx, node.id, "Position"),
                has_link(ctx, node.id, "Selection"),
            );
            let ds = bi(ctx, node, "Selection", f, d);
            let n = geo.vs.len();
            for i in 0..n {
                let v = geo.vs[i];
                let vc = vctx(ctx.time, &v, i);
                if !(if hs {
                    bi(ctx, node, "Selection", vc, d)
                } else {
                    ds
                }) {
                    continue;
                }
                let base = if hp {
                    vi(ctx, node, "Position", vc, d)
                } else {
                    v.p
                };
                let np = va(base, vi(ctx, node, "Offset", vc, d));
                if fin3(np) {
                    geo.vs[i].p = np;
                }
            }
            if !geo.fs.is_empty() {
                geo.recalc();
            }
            let n = geo.pts.len();
            for i in 0..n {
                let p = geo.pts[i];
                let pc = pctx(ctx.time, &p, i);
                if !(if hs {
                    bi(ctx, node, "Selection", pc, d)
                } else {
                    ds
                }) {
                    continue;
                }
                let base = if hp {
                    vi(ctx, node, "Position", pc, d)
                } else {
                    p.p
                };
                let np = va(base, vi(ctx, node, "Offset", pc, d));
                if fin3(np) {
                    geo.pts[i].p = np;
                }
            }
            geo
        }
        305 => {
            let mut geo = input_geo(ctx, node.id, "Geometry");
            let (hs, ds, smooth) = (
                has_link(ctx, node.id, "Selection"),
                bi(ctx, node, "Selection", f, d),
                bi(ctx, node, "ShadeSmooth", f, d),
            );
            for i in 0..geo.fs.len() {
                let face = geo.fs[i];
                if hs {
                    let fc = fctx(ctx.time, &geo, &face, i);
                    if bi(ctx, node, "Selection", fc, d) {
                        geo.fs[i].smooth = bi(ctx, node, "ShadeSmooth", fc, d);
                    }
                } else if ds {
                    geo.fs[i].smooth = smooth;
                }
            }
            geo
        }
        310 => {
            let mut geo = input_geo(ctx, node.id, "Mesh");
            if geo.vs.is_empty() {
                return Ok(geo);
            }
            let (mode, axis, angle) = (
                node.str("DeformMode", "Twist"),
                node.str("Axis", "Y"),
                fi(ctx, node, "Angle", f, d),
            );
            let canon = |p: V3| {
                if axis == "X" {
                    (p[1], p[2], p[0])
                } else if axis == "Y" {
                    (p[2], p[0], p[1])
                } else {
                    (p[0], p[1], p[2])
                }
            };
            let fromc = |u: f32, v: f32, w: f32| {
                if axis == "X" {
                    [w, u, v]
                } else if axis == "Y" {
                    [v, w, u]
                } else {
                    [u, v, w]
                }
            };
            let (mut umin, mut umax, mut wmin, mut wmax) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for v in &geo.vs {
                let (u, _, w) = canon(v.p);
                umin = umin.min(u);
                umax = umax.max(u);
                wmin = wmin.min(w);
                wmax = wmax.max(w);
            }
            let ar = angle * DEG;
            for v in &mut geo.vs {
                let (u, vv, w) = canon(v.p);
                let np = if mode.eq_ignore_ascii_case("Bend") {
                    if umax - umin < 1e-6 || ar.abs() < 1e-5 {
                        continue;
                    }
                    let (center, k) = (0.5 * (umin + umax), ar / (umax - umin).max(1e-6));
                    let radius = 1. / k;
                    let uc = u.clamp(umin, umax);
                    let theta = (uc - center) * k;
                    let (st, ct) = theta.sin_cos();
                    fromc(
                        center + (radius - vv) * st + (u - uc) * ct,
                        radius - (radius - vv) * ct + (u - uc) * st,
                        w,
                    )
                } else if mode.eq_ignore_ascii_case("Taper") {
                    if wmax - wmin < 1e-6 {
                        continue;
                    }
                    let (center, active) = (0.5 * (wmin + wmax), (wmax - wmin).max(1e-6));
                    let sc = 1. + ar * (((w.clamp(wmin, wmax) - center) / active) * 2.);
                    fromc(u * sc, vv * sc, w)
                } else if mode.eq_ignore_ascii_case("Stretch") {
                    if wmax - wmin < 1e-6 {
                        continue;
                    }
                    let (center, active) = (0.5 * (wmin + wmax), (wmax - wmin).max(1e-6));
                    let wc = w.clamp(wmin, wmax);
                    let s = ((wc - center) / active) * 2.;
                    let sc = (1. + (s * s - 1.) * ar).max(0.01);
                    fromc(
                        u * sc,
                        vv * sc,
                        center + (wc - center) * (1. + ar) + (w - wc),
                    )
                } else {
                    if wmax - wmin < 1e-6 || ar.abs() < 1e-6 {
                        continue;
                    }
                    let theta = ar
                        * ((w.clamp(wmin, wmax) - 0.5 * (wmin + wmax)) / (wmax - wmin).max(1e-6));
                    let (st, ct) = theta.sin_cos();
                    fromc(u * ct - vv * st, u * st + vv * ct, w)
                };
                v.p = np;
            }
            geo.recalc();
            geo
        }
        311 => return Err("GeometryNodesJson: MeshBoolean is not supported natively".into()),
        313 => {
            let curve = input_geo(ctx, node.id, "Curve");
            let mut path: Vec<V3> = if curve.pts.len() >= 2 {
                curve.pts.iter().map(|p| p.p).collect()
            } else if curve.vs.len() >= 2 {
                curve.vs.iter().map(|v| v.p).collect()
            } else {
                Vec::new()
            };
            if path.len() < 2 {
                return Ok(Geo::default());
            }
            let closed = vd(
                vs(path[0], path[path.len() - 1]),
                vs(path[0], path[path.len() - 1]),
            ) < 1e-6;
            if closed && path.len() >= 3 {
                path.pop();
            }
            let mut profile: Vec<V2> = Vec::new();
            if has_link(ctx, node.id, "ProfileCurve") {
                let pg = input_geo(ctx, node.id, "ProfileCurve");
                if pg.pts.len() >= 3 {
                    for p in &pg.pts {
                        profile.push([p.p[0], p.p[1]]);
                    }
                } else if pg.vs.len() >= 3 {
                    for v in pg.vs.iter().take(64) {
                        profile.push([v.p[0], v.p[1]]);
                    }
                }
            }
            let radius = fi(ctx, node, "Radius", f, d).max(0.001);
            if profile.len() < 3 {
                let res = ii(ctx, node, "Resolution", f, d).clamp(3, 48);
                for k in 0..res {
                    let a = k as f32 / res as f32 * TAU;
                    profile.push([a.cos() * radius, a.sin() * radius]);
                }
            }
            let caps = bi(ctx, node, "FillCaps", f, d);
            let mut mesh = Geo {
                mats: default_mat(&ctx.input),
                ..Default::default()
            };
            let (plen, prlen) = (path.len(), profile.len());
            let mut prev = vn(vs(path[1], path[0]), UZ);
            let ref_up = if vd(prev, UY).abs() > 0.92 { UX } else { UY };
            let mut right = vn(vc(ref_up, prev), UX);
            let mut up = vn(vc(prev, right), UY);
            let mut rings = vec![0u32; plen];
            for i in 0..plen {
                let tan = if closed {
                    vn(vs(path[(i + 1) % plen], path[(i + plen - 1) % plen]), prev)
                } else if i == 0 {
                    vn(vs(path[1], path[0]), prev)
                } else if i == plen - 1 {
                    vn(vs(path[i], path[i - 1]), prev)
                } else {
                    vn(vs(path[i + 1], path[i - 1]), prev)
                };
                let rot = qbetween(prev, tan);
                right = vn(rmul(right, qmat(rot)), right);
                up = vn(vc(tan, right), up);
                right = vn(vc(up, tan), right);
                prev = tan;
                let rf = if curve.pts.len() == plen && curve.pts[i].radius > 0. {
                    curve.pts[i].radius / radius
                } else {
                    1.
                };
                rings[i] = mesh.vs.len() as u32;
                let uc = if plen > 1 {
                    i as f32 / if closed { plen } else { plen - 1 } as f32
                } else {
                    0.
                };
                for k in 0..prlen {
                    let p2 = [profile[k][0] * rf, profile[k][1] * rf];
                    addv(
                        &mut mesh,
                        va(va(path[i], vm(right, p2[0])), vm(up, p2[1])),
                        [uc, k as f32 / prlen as f32],
                        vn(va(vm(right, p2[0]), vm(up, p2[1])), UY),
                    );
                }
            }
            for i in 0..(if closed { plen } else { plen - 1 }) {
                let (cur, next) = (rings[i], rings[(i + 1) % plen]);
                for k in 0..prlen {
                    let kn = (k + 1) % prlen;
                    pushq(
                        &mut mesh,
                        cur + k as u32,
                        next + k as u32,
                        next + kn as u32,
                        cur + kn as u32,
                        0,
                        true,
                    );
                }
            }
            if !closed && caps && prlen >= 3 {
                let (mut ids, mut uvs) = (Vec::new(), Vec::new());
                for k in (0..prlen).rev() {
                    let id = rings[0] + k as u32;
                    ids.push(id);
                    uvs.push(mesh.vs[id as usize].uv);
                }
                pushpoly(&mut mesh, &ids, &uvs, 0, false);
                ids.clear();
                uvs.clear();
                for k in 0..prlen {
                    let id = rings[plen - 1] + k as u32;
                    ids.push(id);
                    uvs.push(mesh.vs[id as usize].uv);
                }
                pushpoly(&mut mesh, &ids, &uvs, 0, false);
            }
            mesh.recalc();
            mesh
        }
        323 => {
            let mut geo = input_geo(ctx, node.id, "Geometry");
            if geo.fs.is_empty() && !geo.pts.is_empty() {
                if geo.mats.is_empty() {
                    geo.mats = default_mat(&ctx.input);
                }
                point_markers(&mut geo)?;
            }
            if !geo.fs.is_empty() {
                geo.recalc();
            }
            geo.pts.clear();
            geo
        }
        400 => {
            let geo = input_geo(ctx, node.id, "Mesh");
            let count = ii(ctx, node, "Count", f, d).clamp(1, MAX_POINTS as i32) as usize;
            let seed = ii(ctx, node, "Seed", f, d);
            let (mut tris, mut total): (Vec<(V3, V3, V3, V3, f32)>, f32) = (Vec::new(), 0.);
            for face in &geo.fs {
                let (a, b, c) = (
                    geo.vs[face.v[0] as usize].p,
                    geo.vs[face.v[1] as usize].p,
                    geo.vs[face.v[2] as usize].p,
                );
                let cr = vc(vs(b, a), vs(c, a));
                let l = vl(cr);
                if l * 0.5 <= 1e-8 {
                    continue;
                }
                total += l * 0.5;
                tris.push((a, b, c, vm(cr, 1. / l), total));
            }
            if tris.is_empty() || total <= 1e-8 {
                return Ok(Geo::default());
            }
            let mut pts = Vec::with_capacity(count);
            for i in 0..count {
                let pick = hash01(i as i32, seed, 10) * total;
                let (mut lo, mut hi) = (0usize, tris.len() - 1);
                while lo < hi {
                    let mid = (lo + hi) >> 1;
                    if tris[mid].4 < pick {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                let t = tris[lo];
                let (mut u, mut v) = (hash01(i as i32, seed, 11), hash01(i as i32, seed, 12));
                if u + v > 1. {
                    u = 1. - u;
                    v = 1. - v;
                }
                let w = 1. - u - v;
                pts.push(P {
                    p: va(va(vm(t.0, w), vm(t.1, u)), vm(t.2, v)),
                    n: t.3,
                    rot: deuler(t.3),
                    scale: O,
                    radius: 0.,
                    index: i as i32,
                });
            }
            Geo {
                pts,
                ..Default::default()
            }
        }
        401 => {
            let geo = input_geo(ctx, node.id, "Mesh");
            let (fm, hs, ds) = (
                node.str("Mode", "Vertices").eq_ignore_ascii_case("Faces"),
                has_link(ctx, node.id, "Selection"),
                bi(ctx, node, "Selection", f, d),
            );
            let mut pts = Vec::new();
            if fm {
                for i in 0..geo.fs.len() {
                    if pts.len() >= MAX_POINTS {
                        break;
                    }
                    let face = geo.fs[i];
                    let fc = fctx(ctx.time, &geo, &face, i);
                    if !(if hs {
                        bi(ctx, node, "Selection", fc, d)
                    } else {
                        ds
                    }) {
                        continue;
                    }
                    pts.push(P {
                        p: fc.p,
                        n: fc.n,
                        rot: deuler(fc.n),
                        scale: O,
                        radius: 0.,
                        index: pts.len() as i32,
                    });
                }
            } else {
                for i in 0..geo.vs.len() {
                    if pts.len() >= MAX_POINTS {
                        break;
                    }
                    let v = geo.vs[i];
                    let vc = vctx(ctx.time, &v, i);
                    if !(if hs {
                        bi(ctx, node, "Selection", vc, d)
                    } else {
                        ds
                    }) {
                        continue;
                    }
                    pts.push(P {
                        p: v.p,
                        n: v.n,
                        rot: deuler(v.n),
                        scale: O,
                        radius: 0.,
                        index: pts.len() as i32,
                    });
                }
            }
            Geo {
                pts,
                ..Default::default()
            }
        }
        402 => {
            let pg = input_geo(ctx, node.id, "Points");
            let inst = input_geo(ctx, node.id, "Instance");
            if inst.fs.is_empty() || inst.vs.is_empty() {
                return Ok(Geo::default());
            }
            let mut points = pg.pts.clone();
            if points.is_empty() {
                for (i, v) in pg.vs.iter().take(MAX_POINTS).enumerate() {
                    let n = vn(v.n, UY);
                    points.push(P {
                        p: v.p,
                        n,
                        rot: deuler(n),
                        scale: O,
                        radius: 0.,
                        index: i as i32,
                    });
                }
            }
            if points.is_empty() {
                return Ok(Geo::default());
            }
            let (align, hs, ds) = (
                bi(ctx, node, "AlignRotation", f, d),
                has_link(ctx, node.id, "Selection"),
                bi(ctx, node, "Selection", f, d),
            );
            let mut out = Geo {
                mats: inst.mats.clone(),
                ..Default::default()
            };
            let n = points.len();
            for i in 0..n {
                let pt = points[i];
                let pc = pctx(ctx.time, &pt, i);
                if !(if hs {
                    bi(ctx, node, "Selection", pc, d)
                } else {
                    ds
                }) {
                    continue;
                }
                let total_scale = vp(pt.scale, vi(ctx, node, "Scale", pc, d));
                let total_rot = va(
                    if align { pt.rot } else { Z },
                    vi(ctx, node, "Rotation", pc, d),
                );
                append_mesh(
                    &mut out,
                    &inst,
                    Some(Xf::new(total_scale, total_rot, pt.p, true)),
                    true,
                )?;
            }
            out
        }
        503 => return Err("GeometryNodesJson: LayerTexture is not supported natively".into()),
        610 => {
            let cond = bi(ctx, node, "Switch", f, d);
            input_geo(ctx, node.id, if cond { "TrueGeo" } else { "FalseGeo" })
        }
        _ => Geo::default(),
    })
}
fn supported(k: u32) -> bool {
    matches!(k, 0|1|102..=109|111|200|205..=207|210..=212|300..=302|305|310|313|323|400..=402|500..=502|600..=605|607|609|610)
}
fn geo_producer(k: u32) -> bool {
    matches!(k, 0|200|205..=207|210..=212|300..=302|305|310|313|323|400..=402|610)
}
fn unsupported_reason(k: u32) -> &'static str {
    match k {
        110 => "ObjectInfo requires scene layer context",
        112 => "AudioReactive requires timeline audio",
        113 => "CameraInfo requires a scene camera",
        201..=204 => "primitive is not supported natively",
        303 | 304 | 314..=317 | 319 | 320 => "geometry operation is not supported natively",
        306 | 307 => "geometry operation is not supported natively",
        309 => "Solidify is not supported natively",
        311 => "MeshBoolean requires a boolean solver",
        318 => "GeometryProximity is not supported natively",
        321 => "MergeByDistance is not supported natively",
        322 => "SeparateGeometry is not supported natively",
        324 => "CameraFollowCurve requires a camera context",
        503 => "LayerTexture requires layer image sampling",
        606 | 608 => "field operation is not supported natively",
        _ => "unsupported node type",
    }
}
pub(super) fn apply(
    draws: &mut Vec<Draw>,
    data: &Value,
    local: u64,
    duration: u64,
) -> Result<(), String> {
    let Some(graph) = parse_graph(data)? else {
        return Ok(());
    };
    let Some(out_id) = graph.nodes.values().find(|n| n.kind == 1).map(|n| n.id) else {
        return Ok(());
    };
    let Some((root_id, root_sock)) = graph.in_links.get(&(out_id, nk("Geometry"))).cloned() else {
        return Ok(());
    };
    let mut reachable = HashSet::new();
    let mut stack = vec![root_id];
    while let Some(id) = stack.pop() {
        if !reachable.insert(id) {
            continue;
        }
        if let Some(ins) = graph.to_links.get(&id) {
            for (from, _) in ins {
                stack.push(*from);
            }
        }
    }
    let mut indeg: HashMap<i32, usize> = reachable.iter().map(|&id| (id, 0)).collect();
    let mut out_adj: HashMap<i32, Vec<i32>> = HashMap::new();
    for &id in &reachable {
        if let Some(ins) = graph.to_links.get(&id) {
            for (from, _) in ins {
                if reachable.contains(from) {
                    *indeg.get_mut(&id).unwrap() += 1;
                    out_adj.entry(*from).or_default().push(id);
                }
            }
        }
    }
    let mut q: VecDeque<i32> = indeg
        .iter()
        .filter(|&(_, &d)| d == 0)
        .map(|(&id, _)| id)
        .collect();
    let mut order = Vec::with_capacity(reachable.len());
    while let Some(id) = q.pop_front() {
        order.push(id);
        if let Some(ds) = out_adj.get(&id) {
            for &to in ds {
                let e = indeg.get_mut(&to).unwrap();
                *e -= 1;
                if *e == 0 {
                    q.push_back(to);
                }
            }
        }
    }
    if order.len() != reachable.len() {
        return Err("GeometryNodesJson graph contains a cycle".into());
    }
    for &id in &order {
        let n = &graph.nodes[&id];
        if !supported(n.kind) {
            return Err(format!(
                "GeometryNodesJson: node {} ({}) is not supported: {}",
                n.id,
                n.label,
                unsupported_reason(n.kind)
            ));
        }
    }
    let mut ctx = Ctx {
        graph: &graph,
        input: from_draws(draws),
        cache: HashMap::new(),
        time: Time::new(local, duration, draws.first().map_or(FPS, |d| d.extra.fps)),
    };
    for &id in &order {
        let node = graph.nodes[&id].clone();
        if !geo_producer(node.kind) {
            continue;
        }
        let Some(sockets) = graph.out_sockets.get(&id).cloned() else {
            continue;
        };
        if sockets.is_empty() {
            continue;
        }
        let g = eval_geo_node(&mut ctx, &node)?;
        for sock in sockets {
            ctx.cache.insert((id, sock), g.clone());
        }
    }
    let mut payload = ctx
        .cache
        .get(&(root_id, root_sock))
        .cloned()
        .unwrap_or_default();
    if payload.fs.is_empty() && !payload.pts.is_empty() {
        if payload.mats.is_empty() {
            payload.mats = default_mat(&ctx.input);
        }
        point_markers(&mut payload)?;
    }
    *draws = to_draws(&mut payload);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn gn(id: i32, ty: u32, rest: Value) -> Value {
        let mut o = json!({"Id":id,"Type":ty,"FloatParams":{},"IntParams":{},"BoolParams":{},"VectorParams":{},"StringParams":{}});
        if let Some(src) = rest.as_object() {
            for (k, v) in src {
                o.as_object_mut().unwrap().insert(k.clone(), v.clone());
            }
        }
        o
    }
    fn link(a: i32, sa: &str, b: i32, sb: &str) -> Value {
        json!({"FromNodeId":a,"FromSocket":sa,"ToNodeId":b,"ToSocket":sb})
    }
    fn graph(nodes: Vec<Value>, links: Vec<Value>) -> Value {
        json!({"Nodes":nodes,"Links":links})
    }
    fn quad() -> Draw {
        let v: [f32; 10] = [-0.5, 0.5, 0., 0., 1., 0., 1., 1., 1., 1.];
        let mut d = Draw::default();
        d.extra.unit = 1.;
        d.mesh = Arc::new(vec![
            v,
            [-0.5, -0.5, 0., 0., 1., 0., 1., 1., 1., 1.],
            [0.5, 0.5, 0., 0., 1., 0., 1., 1., 1., 1.],
            [0.5, 0.5, 0., 0., 1., 0., 1., 1., 1., 1.],
            [-0.5, -0.5, 0., 0., 1., 0., 1., 1., 1., 1.],
            [0.5, -0.5, 0., 0., 1., 0., 1., 1., 1., 1.],
        ]);
        d.uv = Arc::new(vec![[0., 1.]; 6]);
        d
    }
    fn bounds(draws: &[Draw]) -> (V3, V3) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for d in draws {
            for v in d.mesh.iter() {
                for i in 0..3 {
                    lo[i] = lo[i].min(v[i]);
                    hi[i] = hi[i].max(v[i]);
                }
            }
        }
        (lo, hi)
    }
    fn tris(draws: &[Draw]) -> usize {
        draws.iter().map(|d| d.mesh.len() / 3).sum()
    }
    #[test]
    fn cube_transform_ign1_bounds() {
        let g = graph(
            vec![
                gn(
                    1,
                    200,
                    json!({"VectorParams":{"Size":[2.,4.,6.]},"IntParams":{"VerticesX":2,"VerticesY":2,"VerticesZ":2}}),
                ),
                gn(2, 300, json!({"VectorParams":{"Translation":[1.,2.,3.]}})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Mesh", 2, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        let mut draws = vec![quad()];
        apply(&mut draws, &Value::String(format!("IGN1:{g}")), 0, 1).unwrap();
        let (lo, hi) = bounds(&draws);
        for (a, b) in lo.iter().zip([0., 0., 0.]) {
            assert!((*a - b).abs() < 1e-4, "{lo:?}");
        }
        for (a, b) in hi.iter().zip([2., 4., 6.]) {
            assert!((*a - b).abs() < 1e-4, "{hi:?}");
        }
        assert_eq!(tris(&draws), 12);
    }
    #[test]
    fn time_wave_fields_change_z() {
        let g = graph(
            vec![
                gn(
                    1,
                    206,
                    json!({"FloatParams":{"SizeX":2.,"SizeY":2.},"IntParams":{"VerticesX":4,"VerticesY":4}}),
                ),
                gn(2, 102, json!({})),
                gn(
                    3,
                    600,
                    json!({"StringParams":{"Op":"Multiply"},"FloatParams":{"B":0.25}}),
                ),
                gn(
                    4,
                    501,
                    json!({"FloatParams":{"Scale":1.25},"StringParams":{"Direction":"X","Profile":"Sin"}}),
                ),
                gn(5, 601, json!({"FloatParams":{"ToMin":-0.2,"ToMax":0.2}})),
                gn(6, 603, json!({})),
                gn(7, 302, json!({"BoolParams":{"Selection":true}})),
                gn(
                    8,
                    305,
                    json!({"BoolParams":{"Selection":true,"ShadeSmooth":true}}),
                ),
                gn(9, 1, json!({})),
            ],
            vec![
                link(2, "Frame", 3, "A"),
                link(3, "Value", 4, "PhaseOffset"),
                link(4, "Fac", 5, "Value"),
                link(5, "Result", 6, "Z"),
                link(1, "Mesh", 7, "Geometry"),
                link(6, "Vector", 7, "Offset"),
                link(7, "Geometry", 8, "Geometry"),
                link(8, "Geometry", 9, "Geometry"),
            ],
        );
        let run = |frame| {
            let mut d = vec![quad()];
            apply(&mut d, &g, frame, 20).unwrap();
            (tris(&d), bounds(&d), d[0].mesh[0][2])
        };
        let (t0, (lo0, hi0), z0) = run(0);
        let (_, (lo10, hi10), z10) = run(10);
        assert_eq!(t0, 18);
        assert!(hi0[2] - lo0[2] > 0.05 && hi10[2] - lo10[2] > 0.05);
        assert!((z0 - z10).abs() > 1e-4);
    }
    #[test]
    fn spiral_instances_and_distribute() {
        let g = graph(
            vec![
                gn(
                    1,
                    212,
                    json!({"IntParams":{"Resolution":12},"FloatParams":{"Rotations":1.,"StartRadius":0.5,"EndRadius":1.,"Height":1.}}),
                ),
                gn(2, 200, json!({"VectorParams":{"Size":[0.1,0.1,0.1]}})),
                gn(3, 402, json!({"BoolParams":{"AlignRotation":false}})),
                gn(4, 323, json!({})),
                gn(5, 1, json!({})),
            ],
            vec![
                link(1, "Curve", 3, "Points"),
                link(2, "Mesh", 3, "Instance"),
                link(3, "Instances", 4, "Geometry"),
                link(4, "Geometry", 5, "Geometry"),
            ],
        );
        let mut d = vec![quad()];
        apply(&mut d, &g, 0, 1).unwrap();
        assert_eq!(tris(&d), 12 * 12);
        let g2 = graph(
            vec![
                gn(0, 0, json!({})),
                gn(1, 400, json!({"IntParams":{"Count":50,"Seed":0}})),
                gn(2, 200, json!({"VectorParams":{"Size":[0.05,0.05,0.05]}})),
                gn(
                    3,
                    402,
                    json!({"BoolParams":{"AlignRotation":true,"Selection":true}}),
                ),
                gn(4, 323, json!({})),
                gn(5, 1, json!({})),
            ],
            vec![
                link(0, "Geometry", 1, "Mesh"),
                link(1, "Points", 3, "Points"),
                link(2, "Mesh", 3, "Instance"),
                link(3, "Instances", 4, "Geometry"),
                link(4, "Geometry", 5, "Geometry"),
            ],
        );
        let mut d = vec![quad()];
        apply(&mut d, &g2, 0, 1).unwrap();
        assert_eq!(tris(&d), 50 * 12);
    }
    #[test]
    fn errors_cycles_and_reachable_only() {
        let unsupported = graph(
            vec![gn(1, 110, json!({})), gn(2, 1, json!({}))],
            vec![link(1, "Geometry", 2, "Geometry")],
        );
        let mut d = vec![quad()];
        assert!(
            apply(&mut d, &unsupported, 0, 1)
                .unwrap_err()
                .contains("ObjectInfo")
        );
        let cyc = graph(
            vec![
                gn(1, 300, json!({})),
                gn(2, 300, json!({})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 2, "Geometry"),
                link(2, "Geometry", 1, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        let mut d = vec![quad()];
        assert!(apply(&mut d, &cyc, 0, 1).unwrap_err().contains("cycle"));
        let un = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 1, json!({})),
                gn(3, 99999, json!({})),
            ],
            vec![link(1, "Geometry", 2, "Geometry")],
        );
        let mut d = vec![quad()];
        assert!(apply(&mut d, &un, 0, 1).is_ok());
        assert!(apply(&mut d, &Value::String("IGN1:{bad".into()), 0, 1).is_err());
    }
}
