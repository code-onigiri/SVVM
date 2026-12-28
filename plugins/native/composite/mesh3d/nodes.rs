//! Iyahon `GeometryNodesJson` (`IGN1:`) graph evaluator.
//!
//! Native port of `Viewport3D/GeometryNodes/GeometryNodeEvaluator.cs`: only the
//! subgraph reachable from the group output is evaluated, in topological order,
//! so cycles and long chains cannot recurse without bound.
#[path = "node_scene.rs"]
mod scene;
use super::*;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
const MAX_SOURCE: usize = 4 << 20;
const MAX_NODES: usize = 512;
const MAX_LINKS: usize = 4096;
const MAX_FACES: usize = 120_000;
const MAX_VERTS: usize = 150_000;
const MAX_POINTS: usize = 4000;
const MAX_DEPTH: i32 = 64;
// ponytail: shared per-apply proximity check budget; add a BVH if large targets need full accuracy.
const PROX_BUDGET: usize = 2_000_000;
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
// Keep short ASCII sockets on the stack during per-vertex evaluation.
fn nk_cow<'a>(key: &'a str, buf: &'a mut [u8]) -> Cow<'a, str> {
    if key.len() > buf.len() || !key.is_ascii() {
        return Cow::Owned(nk(key));
    }
    let mut len = 0;
    for byte in key.bytes() {
        if matches!(byte, b'_' | b'-' | b' ') { continue; }
        buf[len] = byte.to_ascii_lowercase();
        len += 1;
    }
    Cow::Borrowed(std::str::from_utf8(&buf[..len]).unwrap())
}

#[test]
fn socket_lookup_matches_import_normalization() {
    for key in ["Scale", "sourceposition", "A B_c-d", "İ幅", "ThisSocketNameIsLongerThanThirtyTwoBytes"] {
        assert_eq!(nk_cow(key, &mut [0; 32]), nk(key));
    }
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
    ("planarshape", 700),
    ("planarrectangle", 701),
    ("radialreplicator", 702),
    ("gridreplicator", 703),
    ("planartransform", 704),
    ("planarpath", 705),
    ("timewave", 706),
    ("customeasing", 707),
    ("textcells", 708),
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
    in_links: HashMap<i32, HashMap<String, (i32, String)>>,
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
// Dependency discovery and rendering see the same serialized graph on every frame.
fn parsed(data: &Value) -> Result<Option<std::rc::Rc<Graph>>, String> {
    use std::rc::Rc;
    thread_local! {static CACHE:std::cell::RefCell<VecDeque<(String,Rc<Graph>)>>=const{std::cell::RefCell::new(VecDeque::new())};}
    let Some(key) = data.as_str().filter(|s| s.len() <= 128 << 10) else {
        return parse_graph(data).map(|g| g.map(Rc::new));
    };
    CACHE.with_borrow_mut(|cache| {
        if let Some(i) = cache.iter().position(|(s, _)| s == key) {
            if i != 0 {
                let entry = cache.remove(i).unwrap();
                cache.push_front(entry)
            }
            return Ok(Some(cache[0].1.clone()));
        }
        let Some(graph) = parse_graph(data)? else {
            return Ok(None);
        };
        let graph = Rc::new(graph);
        if cache.len() == 8 {
            cache.pop_back();
        }
        cache.push_front((key.to_owned(), graph.clone()));
        Ok(Some(graph))
    })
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
        if kind == 600
            && let Some(expr) = p.get("formula").and_then(Value::as_str)
        {
            crate::numeric_motion::node_formula(expr, [0., 1.], 0., 0, 0.)?;
        }
        nodes.insert(id, Node { id, kind, label, p });
    }
    let (mut in_links, mut to_links, mut out_sockets): (
        HashMap<i32, HashMap<String, (i32, String)>>,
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
        if !nodes.contains_key(&from_id) || !nodes.contains_key(&to_id) {
            continue;
        }
        let (Some(Value::String(fs)), Some(Value::String(ts))) =
            (get_ci(eo, "FromSocket"), get_ci(eo, "ToSocket"))
        else {
            continue;
        };
        let (fs, ts) = (nk(fs), nk(ts));
        let inputs = in_links.entry(to_id).or_default();
        if inputs.contains_key(&ts) {
            continue;
        }
        inputs.insert(ts, (from_id, fs.clone()));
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
        if self.p.is_empty() { return None; }
        let mut buf = [0; 32];
        let key = nk_cow(key, &mut buf);
        self.p.get(&*key)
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
        self.str_ref(key, d).into_owned()
    }
    fn str_ref<'a>(&'a self, key: &str, d: &'a str) -> Cow<'a, str> {
        match self.raw(key) {
            Some(Value::String(s)) => Cow::Borrowed(s),
            Some(Value::Number(n)) => Cow::Owned(n.to_string()),
            Some(Value::Bool(b)) => Cow::Owned(b.to_string()),
            _ => Cow::Borrowed(d),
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
        (700, "width") => F(1.),
        (700, "height") => F(1.),
        (700, "inner") => F(0.5),
        (700, "sides") => I(5),
        (701, "width" | "height") => F(1.),
        (701, "corner") => F(0.),
        (702, "count") => I(8),
        (702, "radius") => F(1.),
        (702, "angle") => F(0.),
        (702, "spin") => F(0.),
        (702 | 703, "scale") => F(1.),
        (703, "columns" | "rows") => I(3),
        (703, "stepx" | "stepy") => F(1.),
        (704, "scale") => F(1.),
        (706, "period") => F(1.),
        (706, "delay") => F(0.),
        (706, "amplitude") => F(1.),
        (706, "offset") => F(0.),
        (705, "thickness") => F(0.05),
        (707, "x1") => F(0.42),
        (707, "y1") => F(0.),
        (707, "x2") => F(0.58),
        (707, "y2") => F(1.),
        (707, "from") => F(0.),
        (707, "to") => F(1.),
        (708, "scale" | "opacity") => F(1.),
        (112, "gain") => F(1.5),
        (112, "band") => F(0.2),
        (112, "wavepos") => F(0.5),
        (324, "enable") => B(true),
        (503, "scale") => F(1.),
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
        (303, "level") => I(1),
        (304, "selection" | "individual") => B(true),
        (304, "offsetscale") => F(0.25),
        (305, "selection" | "shadesmooth") => B(true),
        (306, "selection") => B(true),
        (307, "selection") => B(true),
        (307, "materialindex") => I(0),
        (309, "thickness") => F(0.08),
        (309, "offset") => F(0.),
        (310, "angle") => F(45.),
        (313, "radius") => F(0.08),
        (313, "resolution") => I(12),
        (313, "fillcaps") => B(true),
        (314, "selection") => B(false),
        (315, "selection") => B(true),
        (315, "scale") => F(0.85),
        (318, "sourceposition") => V(Z),
        (319, "count") => I(32),
        (319, "length") => F(0.1),
        (320, "selection") => B(true),
        (320, "radius") => F(0.08),
        (321, "distance") => F(0.001),
        (322, "selection") => B(true),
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
        (606, "fac") => F(0.5),
        (608, "vector") => V([0., 1., 0.]),
        (608, "factor") => F(1.),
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
    scene: &'a Scene,
    world: deform::Mat,
    inverse: deform::Mat,
    unit: f32,
    paths: HashMap<i32, (V3, V3)>,
    graph: &'a Graph,
    input: Geo,
    cache: HashMap<i32, HashMap<String, Geo>>,
    time: Time,
    budget: Cell<usize>,
    field_calls: Cell<usize>,
    sampling: bool,
}
fn has_link(ctx: &Ctx, id: i32, sock: &str) -> bool {
    link_of(ctx, id, sock).is_some()
}
fn link_of<'a>(ctx: &'a Ctx, id: i32, sock: &str) -> Option<&'a (i32, String)> {
    let inputs = ctx.graph.in_links.get(&id)?;
    inputs.get(nk_cow(sock, &mut [0; 32]).as_ref())
}
fn input_geo(ctx: &Ctx, id: i32, sock: &str) -> Geo {
    match link_of(ctx, id, sock) {
        Some((fid, fs)) => ctx
            .cache
            .get(fid)
            .and_then(|out| out.get(fs))
            .cloned()
            .unwrap_or_default(),
        None => Geo::default(),
    }
}
fn fi(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> f32 {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_f32(ctx, *id, s, f, d + 1),
        None => {
            let mut buf = [0; 32];
            let k = nk_cow(sock, &mut buf);
            node.f32(k.as_ref(), df(node.kind, k.as_ref()))
        }
    }
}
fn ii(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> i32 {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_f32(ctx, *id, s, f, d + 1).round() as i32,
        None => {
            let mut buf = [0; 32];
            let k = nk_cow(sock, &mut buf);
            node.i32(k.as_ref(), di(node.kind, k.as_ref()))
        }
    }
}
fn bi(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> bool {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_f32(ctx, *id, s, f, d + 1) >= 0.5,
        None => {
            let mut buf = [0; 32];
            let k = nk_cow(sock, &mut buf);
            node.bool(k.as_ref(), db(node.kind, k.as_ref()))
        }
    }
}
fn vi(ctx: &Ctx, node: &Node, sock: &str, f: FC, d: i32) -> V3 {
    match link_of(ctx, node.id, sock) {
        Some((id, s)) => eval_vec(ctx, *id, s, f, d + 1),
        None => {
            let mut buf = [0; 32];
            let k = nk_cow(sock, &mut buf);
            node.vec(k.as_ref(), dv(node.kind, k.as_ref()))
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
    match node.str_ref("Op", "Add").as_ref() {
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
    let dir = node.str_ref("Direction", "X");
    let prof = node.str_ref("Profile", "Sin");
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
fn linked_geo<'a>(ctx: &'a Ctx, id: i32, sock: &str) -> Option<&'a Geo> {
    let (fid, fs) = link_of(ctx, id, sock)?;
    ctx.cache.get(fid)?.get(fs)
}
fn geo_bounds(geo: &Geo) -> (V3, V3) {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let mut any = false;
    for v in &geo.vs {
        for i in 0..3 {
            lo[i] = lo[i].min(v.p[i]);
            hi[i] = hi[i].max(v.p[i]);
        }
        any = true;
    }
    for p in &geo.pts {
        for i in 0..3 {
            lo[i] = lo[i].min(p.p[i]);
            hi[i] = hi[i].max(p.p[i]);
        }
        any = true;
    }
    if any { (lo, hi) } else { (Z, Z) }
}
fn closest_on_tri(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let (ab, ac, ap) = (vs(b, a), vs(c, a), vs(p, a));
    let (d1, d2) = (vd(ab, ap), vd(ac, ap));
    if d1 <= 0. && d2 <= 0. {
        return a;
    }
    let bp = vs(p, b);
    let (d3, d4) = (vd(ab, bp), vd(ac, bp));
    if d3 >= 0. && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0. && d1 >= 0. && d3 <= 0. {
        return va(a, vm(ab, d1 / (d1 - d3)));
    }
    let cp = vs(p, c);
    let (d5, d6) = (vd(ab, cp), vd(ac, cp));
    if d6 >= 0. && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0. && d2 >= 0. && d6 <= 0. {
        return va(a, vm(ac, d2 / (d2 - d6)));
    }
    let vaa = d3 * d6 - d5 * d4;
    if vaa <= 0. && (d4 - d3) >= 0. && (d5 - d6) >= 0. {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return va(b, vm(vs(c, b), w));
    }
    let denom = 1. / (vaa + vb + vc);
    va(a, va(vm(ab, vb * denom), vm(ac, vc * denom)))
}
fn proximity(ctx: &Ctx, node: &Node, f: FC, depth: i32) -> (V3, f32) {
    let Some(tg) = linked_geo(ctx, node.id, "Target") else {
        return (f.p, 0.);
    };
    let src = if has_link(ctx, node.id, "SourcePosition") {
        vi(ctx, node, "SourcePosition", f, depth)
    } else {
        f.p
    };
    let points_only = node
        .str("TargetElement", "Faces")
        .eq_ignore_ascii_case("Points");
    let mut budget = ctx.budget.get();
    let (mut best, mut best_d2, mut found) = (src, f32::MAX, false);
    if !points_only && !tg.fs.is_empty() {
        for face in &tg.fs {
            if budget == 0 {
                ctx.budget.set(0);
                return if found {
                    (best, best_d2.sqrt())
                } else {
                    (src, 0.)
                };
            }
            budget -= 1;
            let ids = face.v;
            if ids.iter().any(|&i| i as usize >= tg.vs.len()) {
                continue;
            }
            let cp = closest_on_tri(
                src,
                tg.vs[ids[0] as usize].p,
                tg.vs[ids[1] as usize].p,
                tg.vs[ids[2] as usize].p,
            );
            let d = vs(src, cp);
            let d2 = vd(d, d);
            if d2 < best_d2 {
                best_d2 = d2;
                best = cp;
                found = true;
            }
        }
        ctx.budget.set(budget);
        return if found {
            (best, best_d2.sqrt())
        } else {
            (src, 0.)
        };
    }
    for p in tg.pts.iter().map(|p| p.p).chain(tg.vs.iter().map(|v| v.p)) {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let d = vs(src, p);
        let d2 = vd(d, d);
        if d2 < best_d2 {
            best_d2 = d2;
            best = p;
            found = true;
        }
    }
    ctx.budget.set(budget);
    if found {
        (best, best_d2.sqrt())
    } else {
        (src, 0.)
    }
}
fn qslerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let mut b = b;
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0. {
        dot = -dot;
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    if dot > 0.9995 {
        return qnorm([
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ]);
    }
    let theta = dot.clamp(-1., 1.).acos();
    let sin_t = theta.sin();
    if sin_t.abs() < 1e-6 {
        return a;
    }
    let (w0, w1) = (((1. - t) * theta).sin() / sin_t, (t * theta).sin() / sin_t);
    qnorm([
        a[0] * w0 + b[0] * w1,
        a[1] * w0 + b[1] * w1,
        a[2] * w0 + b[2] * w1,
        a[3] * w0 + b[3] * w1,
    ])
}
fn align_euler(ctx: &Ctx, node: &Node, f: FC, depth: i32) -> V3 {
    let dir = vi(ctx, node, "Vector", f, depth);
    let factor = fi(ctx, node, "Factor", f, depth).clamp(0., 1.);
    let src_axis = match node.str_ref("Axis", "Y").as_ref() {
        "X" => UX,
        "Z" => UZ,
        _ => UY,
    };
    let dst_axis = vn(dir, src_axis);
    let q = qbetween(src_axis, dst_axis);
    let q = if factor < 1. {
        qslerp([0., 0., 0., 1.], q, factor)
    } else {
        q
    };
    qeuler(qnorm(q))
}
struct RampStop {
    pos: f32,
    br: f32,
    col: V3,
}
fn ramp_stops(raw: &str) -> Vec<RampStop> {
    let mut out = Vec::new();
    for item in raw.split(';').filter(|s| !s.trim().is_empty()) {
        let parts: Vec<&str> = item.split(':').collect();
        let parse = |i: usize| {
            parts
                .get(i)
                .and_then(|s| s.trim().parse::<f32>().ok())
                .filter(|x| x.is_finite())
        };
        let rgb = if parts.len() >= 4 {
            match (parse(0), parse(1), parse(2), parse(3)) {
                (Some(p), Some(r), Some(g), Some(b)) => {
                    let (r, g, b) = (r.clamp(0., 1.), g.clamp(0., 1.), b.clamp(0., 1.));
                    Some(RampStop {
                        pos: p.clamp(0., 1.),
                        br: 0.2126 * r + 0.7152 * g + 0.0722 * b,
                        col: [r, g, b],
                    })
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(stop) = rgb {
            out.push(stop);
        } else if parts.len() >= 2 {
            if let (Some(p), Some(v)) = (parse(0), parse(1)) {
                let v = v.clamp(0., 1.);
                out.push(RampStop {
                    pos: p.clamp(0., 1.),
                    br: v,
                    col: [v; 3],
                });
            }
        }
    }
    if out.is_empty() {
        return vec![
            RampStop {
                pos: 0.,
                br: 0.,
                col: [0.; 3],
            },
            RampStop {
                pos: 1.,
                br: 1.,
                col: [1.; 3],
            },
        ];
    }
    out.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    out
}
fn color_ramp(ctx: &Ctx, node: &Node, f: FC, depth: i32) -> (f32, V3) {
    let fac = fi(ctx, node, "Fac", f, depth);
    let stops = ramp_stops(&node.str_ref("RampStops", ""));
    let interp = node.str_ref("Interpolation", "Linear");
    let ff = fac.clamp(0., 1.);
    let first = &stops[0];
    if ff <= first.pos || stops.len() == 1 {
        return (first.br, first.col);
    }
    let last = &stops[stops.len() - 1];
    if ff >= last.pos {
        return (last.br, last.col);
    }
    for i in 0..stops.len() - 1 {
        let (a, b) = (&stops[i], &stops[i + 1]);
        if ff <= b.pos {
            if interp.eq_ignore_ascii_case("Constant") {
                return (a.br, a.col);
            }
            let span = b.pos - a.pos;
            let mut t = if span > 1e-6 {
                ((ff - a.pos) / span).clamp(0., 1.)
            } else {
                0.
            };
            if interp.eq_ignore_ascii_case("Ease") {
                t = t * t * (3. - 2. * t);
            }
            return (
                a.br + (b.br - a.br) * t,
                [
                    a.col[0] + (b.col[0] - a.col[0]) * t,
                    a.col[1] + (b.col[1] - a.col[1]) * t,
                    a.col[2] + (b.col[2] - a.col[2]) * t,
                ],
            );
        }
    }
    (last.br, last.col)
}
// Branching math graphs can otherwise grow exponentially even with a depth cap.
const MAX_FIELD_CALLS: usize = 8_000_000;
fn exhausted(ctx: &Ctx, depth: i32) -> bool {
    let calls = ctx.field_calls.get();
    if depth > MAX_DEPTH || calls >= MAX_FIELD_CALLS {
        ctx.field_calls.set(MAX_FIELD_CALLS + 1);
        return true;
    }
    ctx.field_calls.set(calls + 1);
    false
}
pub(crate) fn sample_node(
    data: &Value,
    id: i32,
    project: &Project,
    clip: &Clip,
    index: i32,
) -> Option<f32> {
    let graph = parsed(data).ok()??;
    let local = project.current_frame.checked_sub(clip.start_frame)?;
    if local >= clip.duration_frames || !graph.nodes.contains_key(&id) {
        return None;
    }
    let time = Time::new(
        local,
        clip.duration_frames,
        project.frame_rate_num as f32 / project.frame_rate_den as f32,
    );
    let ctx = Ctx {
        scene: &Scene::default(),
        world: deform::Mat::identity(),
        inverse: deform::Mat::identity(),
        unit: 1.,
        paths: HashMap::new(),
        graph: &graph,
        input: Geo::default(),
        cache: HashMap::new(),
        time,
        budget: Cell::new(0),
        field_calls: Cell::new(0),
        sampling: true,
    };
    let result = eval_f32(
        &ctx,
        id,
        "value",
        FC {
            idx: index,
            t: time,
            ..Default::default()
        },
        0,
    );
    (ctx.field_calls.get() <= MAX_FIELD_CALLS && result.is_finite()).then_some(result)
}
fn eval_f32(ctx: &Ctx, id: i32, socket: &str, f: FC, depth: i32) -> f32 {
    if exhausted(ctx, depth) {
        return 0.;
    }
    let Some(node) = ctx.graph.nodes.get(&id) else {
        return 0.;
    };
    // No geometry or media sampling on the inspector thread.
    if ctx.sampling
        && (!matches!(node.kind, 102 | 105..=107 | 109 | 600 | 601 | 706 | 707)
            || ctx.field_calls.get() > 1024)
    {
        ctx.field_calls.set(MAX_FIELD_CALLS + 1);
        return 0.;
    }
    match node.kind {
        110 | 113 | 324 => {
            let v = scene::vector(ctx, node, socket, f, depth);
            if node.kind == 113 && socket == "distance" {
                vdist(f.p, v)
            } else {
                avg(v)
            }
        }
        112 => scene::sound(ctx, node, socket, f, depth),
        706 => planar::time_wave(ctx, node, f, depth),
        707 => planar::ease(ctx, node, f, depth),
        503 => {
            let [r, g, b, a] = scene::sample(ctx, node, f, depth);
            if socket == "alpha" {
                a
            } else {
                0.2126 * r + 0.7152 * g + 0.0722 * b
            }
        }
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
        600 if node.p.contains_key("formula") => {
            let expr = node.p["formula"].as_str().unwrap_or("");
            let ab = [fi(ctx, node, "A", f, depth), fi(ctx, node, "B", f, depth)];
            let value =
                crate::numeric_motion::node_formula(expr, ab, f.t.frame, f.idx, f.t.seconds)
                    .unwrap_or(f32::NAN);
            if value.is_finite() {
                value
            } else {
                if ctx.sampling {
                    ctx.field_calls.set(MAX_FIELD_CALLS + 1);
                }
                0.
            }
        }
        600 => math_op(
            &node.str_ref("Op", "Add"),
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
            let ok = match node.str_ref("Op", "Greater").as_ref() {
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
            if node.str_ref("DataType", "Float").eq_ignore_ascii_case("Vector") || socket == "vecresult"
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
            let r = match node.str_ref("Op", "And").as_ref() {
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
        317 | 608 => avg(eval_vec(ctx, id, socket, f, depth)),
        318 => {
            let (pos, dist) = proximity(ctx, node, f, depth);
            if socket == "position" { avg(pos) } else { dist }
        }
        606 => {
            let (val, col) = color_ramp(ctx, node, f, depth);
            if socket == "color" { avg(col) } else { val }
        }
        _ => 0.,
    }
}
fn eval_vec(ctx: &Ctx, id: i32, socket: &str, f: FC, depth: i32) -> V3 {
    if exhausted(ctx, depth) {
        return Z;
    }
    let Some(node) = ctx.graph.nodes.get(&id) else {
        return Z;
    };
    match node.kind {
        110 | 113 | 324 => scene::vector(ctx, node, socket, f, depth),
        112 => [scene::sound(ctx, node, socket, f, depth); 3],
        503 => {
            let [r, g, b, a] = scene::sample(ctx, node, f, depth);
            match socket {
                "alpha" => [a; 3],
                "value" => [0.2126 * r + 0.7152 * g + 0.0722 * b; 3],
                _ => [r, g, b],
            }
        }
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
            if node.str_ref("DataType", "Float").eq_ignore_ascii_case("Vector") || socket == "vecresult"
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
        317 => {
            let (lo, hi) = linked_geo(ctx, node.id, "Geometry")
                .map(geo_bounds)
                .unwrap_or((Z, Z));
            if socket == "max" { hi } else { lo }
        }
        318 => {
            let (pos, dist) = proximity(ctx, node, f, depth);
            if socket == "distance" { [dist; 3] } else { pos }
        }
        606 => {
            let (val, col) = color_ramp(ctx, node, f, depth);
            if socket == "value" { [val; 3] } else { col }
        }
        608 => align_euler(ctx, node, f, depth),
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
fn prim_uvsphere(seg: i32, rings: i32, r: f32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    let (segs, rc) = (seg.clamp(3, 64), rings.clamp(3, 48));
    let top = g.vs.len() as u32;
    addv(&mut g, [0., r, 0.], [0.5, 0.], Z);
    let grid = g.vs.len() as u32;
    for rr in 1..rc {
        let phi = std::f32::consts::PI * rr as f32 / rc as f32;
        let (y, rad) = (phi.cos() * r, phi.sin() * r);
        for s in 0..segs {
            let th = TAU * s as f32 / segs as f32;
            addv(
                &mut g,
                [th.cos() * rad, y, -th.sin() * rad],
                [s as f32 / segs as f32, rr as f32 / rc as f32],
                Z,
            );
        }
    }
    let bot = g.vs.len() as u32;
    addv(&mut g, [0., -r, 0.], [0.5, 1.], Z);
    for s in 0..segs {
        let s1 = (s + 1) % segs;
        pusht(&mut g, top, grid + s as u32, grid + s1 as u32, 0, true);
    }
    for rr in 0..rc - 2 {
        let row0 = grid + (rr * segs) as u32;
        let row1 = grid + ((rr + 1) * segs) as u32;
        for s in 0..segs {
            let s1 = (s + 1) % segs;
            pushq(
                &mut g,
                row0 + s as u32,
                row1 + s as u32,
                row1 + s1 as u32,
                row0 + s1 as u32,
                0,
                true,
            );
        }
    }
    let last = grid + ((rc - 2) * segs) as u32;
    for s in 0..segs {
        let s1 = (s + 1) % segs;
        pusht(&mut g, bot, last + s1 as u32, last + s as u32, 0, true);
    }
    g.recalc();
    g
}
fn prim_icosphere(sub: i32, r: f32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    let t = (1. + 5f32.sqrt()) * 0.5;
    let raw = [
        [-1., t, 0.],
        [1., t, 0.],
        [-1., -t, 0.],
        [1., -t, 0.],
        [0., -1., t],
        [0., 1., t],
        [0., -1., -t],
        [0., 1., -t],
        [t, 0., -1.],
        [t, 0., 1.],
        [-t, 0., -1.],
        [-t, 0., 1.],
    ];
    let uv_of = |d: V3| -> V2 {
        [
            (-d[2]).atan2(d[0]) / (2. * std::f32::consts::PI) + 0.5,
            d[1].clamp(-1., 1.).acos() / std::f32::consts::PI,
        ]
    };
    for d in raw {
        let d = vn(d, UY);
        addv(&mut g, vm(d, r), uv_of(d), d);
    }
    let mut tris: Vec<[u32; 3]> = vec![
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
    let mut mids: HashMap<(u32, u32), u32> = HashMap::new();
    for _ in 0..sub.clamp(0, 4) {
        let mut next = Vec::with_capacity(tris.len() * 4);
        for &[a, b, c] in &tris {
            let mut mid = |x: u32, y: u32| -> u32 {
                let key = if x < y { (x, y) } else { (y, x) };
                if let Some(&m) = mids.get(&key) {
                    return m;
                }
                let d = vn(va(g.vs[x as usize].p, g.vs[y as usize].p), UY);
                let id = g.vs.len() as u32;
                addv(&mut g, vm(d, r), uv_of(d), d);
                mids.insert(key, id);
                id
            };
            let ab = mid(a, b);
            let bc = mid(b, c);
            let ca = mid(c, a);
            next.push([a, ab, ca]);
            next.push([b, bc, ab]);
            next.push([c, ca, bc]);
            next.push([ab, bc, ca]);
        }
        tris = next;
    }
    for &[a, b, c] in &tris {
        let (pa, pb, pc) = (g.vs[a as usize].p, g.vs[b as usize].p, g.vs[c as usize].p);
        let centroid = vm(va(va(pa, pb), pc), 1. / 3.);
        let (v1, v2) = if vd(vc(vs(pb, pa), vs(pc, pa)), centroid) < 0. {
            (c, b)
        } else {
            (b, c)
        };
        pusht(&mut g, a, v1, v2, 0, true);
    }
    g.recalc();
    g
}
fn prim_cylinder(verts: i32, r: f32, h: f32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    let segs = verts.clamp(3, 64);
    let (hh, rr) = (h * 0.5, r);
    let top = g.vs.len() as u32;
    for s in 0..segs {
        let th = TAU * s as f32 / segs as f32;
        addv(
            &mut g,
            [th.cos() * rr, hh, -th.sin() * rr],
            [s as f32 / segs as f32, 0.],
            Z,
        );
    }
    let bot = g.vs.len() as u32;
    for s in 0..segs {
        let th = TAU * s as f32 / segs as f32;
        addv(
            &mut g,
            [th.cos() * rr, -hh, -th.sin() * rr],
            [s as f32 / segs as f32, 1.],
            Z,
        );
    }
    for s in 0..segs {
        let s1 = (s + 1) % segs;
        pushq(
            &mut g,
            top + s as u32,
            bot + s as u32,
            bot + s1 as u32,
            top + s1 as u32,
            0,
            true,
        );
    }
    let (mut ti, mut tu, mut bi, mut bu) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for s in 0..segs {
        let th = TAU * s as f32 / segs as f32;
        ti.push(top + s as u32);
        tu.push([0.5 + 0.5 * th.cos(), 0.5 + 0.5 * th.sin()]);
        let bs = segs - 1 - s;
        let bth = TAU * bs as f32 / segs as f32;
        bi.push(bot + bs as u32);
        bu.push([0.5 + 0.5 * bth.cos(), 0.5 + 0.5 * bth.sin()]);
    }
    pushpoly(&mut g, &ti, &tu, 0, false);
    pushpoly(&mut g, &bi, &bu, 0, false);
    g.recalc();
    g
}
fn prim_cone(verts: i32, r: f32, h: f32, mats: Vec<Draw>) -> Geo {
    let mut g = Geo {
        mats,
        ..Default::default()
    };
    let segs = verts.clamp(3, 64);
    let (hh, rr) = (h * 0.5, r);
    let tip = g.vs.len() as u32;
    addv(&mut g, [0., hh, 0.], [0.5, 0.], Z);
    let bot = g.vs.len() as u32;
    for s in 0..segs {
        let th = TAU * s as f32 / segs as f32;
        addv(
            &mut g,
            [th.cos() * rr, -hh, -th.sin() * rr],
            [s as f32 / segs as f32, 1.],
            Z,
        );
    }
    for s in 0..segs {
        let s1 = (s + 1) % segs;
        pusht(&mut g, tip, bot + s as u32, bot + s1 as u32, 0, true);
    }
    let (mut bi, mut bu) = (Vec::new(), Vec::new());
    for s in (0..segs).rev() {
        let th = TAU * s as f32 / segs as f32;
        bi.push(bot + s as u32);
        bu.push([0.5 + 0.5 * th.cos(), 0.5 + 0.5 * th.sin()]);
    }
    pushpoly(&mut g, &bi, &bu, 0, false);
    g.recalc();
    g
}
fn subdivide_once(src: &Geo, catmull: bool) -> Option<Geo> {
    let vc = src.vs.len();
    let fc = src.fs.len();
    if fc == 0 {
        return Some(src.clone());
    }
    if fc.saturating_mul(6) > MAX_FACES {
        return None;
    }
    let mut face_pos = Vec::with_capacity(fc);
    let mut face_uv = Vec::with_capacity(fc);
    let mut v_faces: Vec<Vec<usize>> = vec![Vec::new(); vc];
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    let mut v_edges: Vec<Vec<(u32, u32)>> = vec![Vec::new(); vc];
    for (fi, f) in src.fs.iter().enumerate() {
        if f.v.iter().any(|&i| i as usize >= vc) {
            return None;
        }
        let p = vm(
            va(
                va(src.vs[f.v[0] as usize].p, src.vs[f.v[1] as usize].p),
                src.vs[f.v[2] as usize].p,
            ),
            1. / 3.,
        );
        let uv = [
            (f.uv[0][0] + f.uv[1][0] + f.uv[2][0]) / 3.,
            (f.uv[0][1] + f.uv[1][1] + f.uv[2][1]) / 3.,
        ];
        face_pos.push(p);
        face_uv.push(uv);
        for k in 0..3 {
            let a = f.v[k];
            let b = f.v[(k + 1) % 3];
            v_faces[a as usize].push(fi);
            let key = if a < b { (a, b) } else { (b, a) };
            edges.entry(key).or_default().push(fi);
            if !v_edges[a as usize].contains(&key) {
                v_edges[a as usize].push(key);
            }
            if !v_edges[b as usize].contains(&key) {
                v_edges[b as usize].push(key);
            }
        }
    }
    let new_vc = vc + fc + edges.len();
    if new_vc > MAX_VERTS {
        return None;
    }
    let mut dst = Geo {
        mats: src.mats.clone(),
        pts: Vec::new(),
        vs: Vec::with_capacity(new_vc),
        fs: Vec::with_capacity(fc * 6),
    };
    for vi in 0..vc {
        let mut nv = src.vs[vi];
        if catmull && v_faces[vi].len() >= 2 && v_edges[vi].len() >= 2 {
            let inc = &v_edges[vi];
            let mut avg_m = Z;
            let mut boundary: Vec<u32> = Vec::new();
            for &key in inc {
                let (e0, e1) = key;
                avg_m = va(
                    avg_m,
                    vm(va(src.vs[e0 as usize].p, src.vs[e1 as usize].p), 0.5),
                );
                if edges.get(&key).is_some_and(|l| l.len() == 1) {
                    boundary.push(if e0 == vi as u32 { e1 } else { e0 });
                }
            }
            if boundary.is_empty() {
                let k = v_faces[vi].len();
                if k >= 3 && inc.len() == k {
                    let mut avg_f = Z;
                    for &fi in &v_faces[vi] {
                        avg_f = va(avg_f, face_pos[fi]);
                    }
                    avg_f = vm(avg_f, 1. / k as f32);
                    avg_m = vm(avg_m, 1. / inc.len() as f32);
                    nv.p = vm(
                        va(va(avg_f, vm(avg_m, 2.)), vm(nv.p, k as f32 - 3.)),
                        1. / k as f32,
                    );
                }
            }
        }
        dst.vs.push(nv);
    }
    let face_base = dst.vs.len() as u32;
    for fi in 0..fc {
        dst.vs.push(V {
            p: face_pos[fi],
            n: Z,
            c: [1.; 4],
            uv: face_uv[fi],
        });
    }
    let mut edge_idx: HashMap<(u32, u32), u32> = HashMap::with_capacity(edges.len());
    for (&key, fl) in &edges {
        let (e0, e1) = key;
        let p = if catmull && fl.len() == 2 {
            vm(
                va(
                    va(src.vs[e0 as usize].p, src.vs[e1 as usize].p),
                    va(face_pos[fl[0]], face_pos[fl[1]]),
                ),
                0.25,
            )
        } else {
            vm(va(src.vs[e0 as usize].p, src.vs[e1 as usize].p), 0.5)
        };
        let uv = [
            (src.vs[e0 as usize].uv[0] + src.vs[e1 as usize].uv[0]) * 0.5,
            (src.vs[e0 as usize].uv[1] + src.vs[e1 as usize].uv[1]) * 0.5,
        ];
        let id = dst.vs.len() as u32;
        dst.vs.push(V {
            p,
            n: Z,
            c: [1.; 4],
            uv,
        });
        edge_idx.insert(key, id);
    }
    let ekey = |x: u32, y: u32| if x < y { (x, y) } else { (y, x) };
    let mid = |x: V2, y: V2| -> V2 { [(x[0] + y[0]) * 0.5, (x[1] + y[1]) * 0.5] };
    for (fi, f) in src.fs.iter().enumerate() {
        let [a, b, c] = f.v;
        let fp = face_base + fi as u32;
        let uvf = face_uv[fi];
        let uv = f.uv;
        let e_ab = *edge_idx.get(&ekey(a, b))?;
        let e_bc = *edge_idx.get(&ekey(b, c))?;
        let e_ca = *edge_idx.get(&ekey(c, a))?;
        let smooth = if catmull { true } else { f.smooth };
        let uv_ab = mid(uv[0], uv[1]);
        let uv_bc = mid(uv[1], uv[2]);
        let uv_ca = mid(uv[2], uv[0]);
        pushquv(
            &mut dst,
            [a, e_ab, fp, e_ca],
            [uv[0], uv_ab, uvf, uv_ca],
            f.mat,
            smooth,
        );
        pushquv(
            &mut dst,
            [b, e_bc, fp, e_ab],
            [uv[1], uv_bc, uvf, uv_ab],
            f.mat,
            smooth,
        );
        pushquv(
            &mut dst,
            [c, e_ca, fp, e_bc],
            [uv[2], uv_ca, uvf, uv_bc],
            f.mat,
            smooth,
        );
    }
    dst.recalc();
    Some(dst)
}
fn subdivide_mesh(mut geo: Geo, levels: i32, catmull: bool) -> Geo {
    let pts = geo.pts.clone();
    for _ in 0..levels.clamp(0, 3) {
        let Some(next) = subdivide_once(&geo, catmull) else {
            break;
        };
        geo = next;
    }
    geo.pts = pts;
    geo
}
fn split_faces(geo: &Geo) -> Result<Geo, String> {
    if geo.fs.len() > MAX_FACES || geo.fs.len().saturating_mul(3) > MAX_VERTS {
        return Err("GeometryNodesJson output exceeds the geometry budget".into());
    }
    let mut dst = Geo {
        mats: geo.mats.clone(),
        ..Default::default()
    };
    dst.vs.reserve(geo.fs.len() * 3);
    dst.fs.reserve(geo.fs.len());
    for f in &geo.fs {
        if f.v.iter().any(|&i| i as usize >= geo.vs.len()) {
            continue;
        }
        let mut ids = [0u32; 3];
        for k in 0..3 {
            let mut v = geo.vs[f.v[k] as usize];
            v.uv = f.uv[k];
            ids[k] = dst.vs.len() as u32;
            dst.vs.push(v);
        }
        dst.fs.push(F {
            v: ids,
            uv: f.uv,
            mat: f.mat,
            smooth: f.smooth,
            n: f.n,
        });
    }
    dst.recalc();
    Ok(dst)
}
fn solidify_mesh(geo: &Geo, thickness: f32, offset: f32) -> Geo {
    if geo.fs.is_empty() || geo.vs.len() < 3 || thickness.abs() < 1e-6 {
        return geo.clone();
    }
    let mut work = geo.clone();
    work.recalc();
    let vc = work.vs.len();
    let mut vert_dir_sum = vec![Z; vc];
    let mut v_faces: Vec<Vec<usize>> = vec![Vec::new(); vc];
    let mut directed: HashSet<(u32, u32)> = HashSet::with_capacity(work.fs.len() * 3);
    let mut boundary_order: Vec<(u32, u32, usize, bool)> = Vec::new();
    for (fi, f) in work.fs.iter().enumerate() {
        if f.v.iter().any(|&i| i as usize >= vc) {
            return geo.clone();
        }
        let fnrm = f.n;
        for k in 0..3 {
            let a = f.v[k];
            let b = f.v[(k + 1) % 3];
            let prev = f.v[(k + 2) % 3];
            let pa = work.vs[a as usize].p;
            let e1 = vn(vs(work.vs[b as usize].p, pa), UX);
            let e2 = vn(vs(work.vs[prev as usize].p, pa), UZ);
            let angle = vd(e1, e2).clamp(-1., 1.).acos();
            vert_dir_sum[a as usize] = va(vert_dir_sum[a as usize], vm(fnrm, angle.max(0.05)));
            v_faces[a as usize].push(fi);
            directed.insert((a, b));
            boundary_order.push((a, b, f.mat, f.smooth));
        }
    }
    let mut dirs = vec![UY; vc];
    let mut scales = vec![1f32; vc];
    for i in 0..vc {
        let s = vert_dir_sum[i];
        dirs[i] = if vd(s, s) > 1e-10 {
            vn(s, UY)
        } else {
            vn(work.vs[i].n, UY)
        };
        if !v_faces[i].is_empty() {
            let mut dot_sum = 0f32;
            for &fi in &v_faces[i] {
                dot_sum += vd(dirs[i], work.fs[fi].n).max(0.);
            }
            let cos_avg = dot_sum / v_faces[i].len() as f32;
            scales[i] = if cos_avg > 0.25 {
                (1. / cos_avg).min(2.5)
            } else {
                1.
            };
        }
    }
    let (t, off) = (thickness, offset);
    let shift_outer = t * (off + 1.) * 0.5;
    let shift_inner = t * (off - 1.) * 0.5;
    let flip = t < 0.;
    let est_faces = work.fs.len() * 2 + boundary_order.len() * 2;
    if est_faces > MAX_FACES || vc.saturating_mul(2) > MAX_VERTS {
        return geo.clone();
    }
    let mut dst = Geo {
        mats: geo.mats.clone(),
        pts: geo.pts.clone(),
        vs: Vec::with_capacity(vc * 2),
        fs: Vec::with_capacity(est_faces),
    };
    for i in 0..vc {
        let mut v = work.vs[i];
        v.p = va(v.p, vm(dirs[i], shift_outer * scales[i]));
        dst.vs.push(v);
    }
    for i in 0..vc {
        let mut v = work.vs[i];
        v.p = va(v.p, vm(dirs[i], shift_inner * scales[i]));
        dst.vs.push(v);
    }
    let vo = vc as u32;
    for f in &work.fs {
        let mut outer = *f;
        if flip {
            outer.v.swap(0, 2);
            outer.uv.swap(0, 2);
        }
        dst.fs.push(outer);
        let mut inner = *f;
        for k in 0..3 {
            inner.v[k] += vo;
        }
        if !flip {
            inner.v.reverse();
            inner.uv.reverse();
        }
        dst.fs.push(inner);
    }
    for &(a, b, mat, smooth) in &boundary_order {
        if directed.contains(&(b, a)) {
            continue;
        }
        let (oa, ob, ia, ib) = (a, b, vo + a, vo + b);
        let verts = if !flip {
            [ob, oa, ia, ib]
        } else {
            [oa, ob, ib, ia]
        };
        let uvs = [
            dst.vs[verts[0] as usize].uv,
            dst.vs[verts[1] as usize].uv,
            dst.vs[verts[2] as usize].uv,
            dst.vs[verts[3] as usize].uv,
        ];
        pushquv(&mut dst, verts, uvs, mat, smooth);
    }
    dst.recalc();
    dst
}
fn merge_by_distance(geo: &Geo, dist: f32) -> Geo {
    let cell = dist.max(1e-5);
    let inv = 1. / cell;
    let dist_sq = dist * dist;
    let mut buckets: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    let mut dst = Geo {
        mats: geo.mats.clone(),
        pts: geo.pts.clone(),
        ..Default::default()
    };
    let mut remap = vec![0usize; geo.vs.len()];
    // ponytail: cap pairwise merge checks; the 3x3 bucket grid covers normal meshes.
    let mut checks = 0usize;
    for (i, v) in geo.vs.iter().enumerate() {
        let p = v.p;
        let gx = (p[0] * inv).floor() as i64;
        let gy = (p[1] * inv).floor() as i64;
        let gz = (p[2] * inv).floor() as i64;
        let mut matched: Option<usize> = None;
        let mut best_d2 = dist_sq;
        'search: for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(list) = buckets.get(&(gx + dx, gy + dy, gz + dz)) {
                        for &cand in list {
                            if checks >= 4_000_000 {
                                break 'search;
                            }
                            checks += 1;
                            let d = vs(p, dst.vs[cand].p);
                            let d2 = vd(d, d);
                            if d2 <= best_d2 {
                                best_d2 = d2;
                                matched = Some(cand);
                            }
                        }
                    }
                }
            }
        }
        if let Some(m) = matched {
            remap[i] = m;
        } else {
            let id = dst.vs.len();
            dst.vs.push(*v);
            remap[i] = id;
            buckets.entry((gx, gy, gz)).or_default().push(id);
        }
    }
    for f in &geo.fs {
        if f.v.iter().any(|&i| i as usize >= remap.len()) {
            continue;
        }
        let (mut ids, mut uvs): (Vec<u32>, Vec<V2>) = (Vec::new(), Vec::new());
        for k in 0..3 {
            let mapped = remap[f.v[k] as usize] as u32;
            if ids.last() == Some(&mapped) {
                continue;
            }
            ids.push(mapped);
            uvs.push(f.uv[k]);
        }
        if ids.len() >= 2 && ids.last() == ids.first() {
            ids.pop();
            uvs.pop();
        }
        if ids.len() >= 3 {
            pushpoly(&mut dst, &ids, &uvs, f.mat, f.smooth);
        }
    }
    dst.recalc();
    dst
}
fn extract_points(geo: &Geo) -> Vec<P> {
    if !geo.pts.is_empty() {
        return geo.pts.clone();
    }
    let cap = geo.vs.len().min(MAX_POINTS);
    let mut out = Vec::with_capacity(cap);
    for i in 0..cap {
        let v = geo.vs[i];
        let n = vn(v.n, UY);
        out.push(P {
            p: v.p,
            n,
            rot: deuler(n),
            scale: O,
            radius: 0.,
            index: i as i32,
        });
    }
    out
}
fn delete_geometry(ctx: &Ctx, node: &Node, mut geo: Geo, f: FC, d: i32) -> Geo {
    if !geo.fs.is_empty() {
        geo.recalc();
    }
    let has_sel = has_link(ctx, node.id, "Selection");
    let def_sel = bi(ctx, node, "Selection", f, d);
    let point_domain = node.str_ref("Domain", "Face").eq_ignore_ascii_case("Point");
    if !point_domain {
        let mut out = Geo {
            mats: geo.mats.clone(),
            pts: geo.pts.clone(),
            ..Default::default()
        };
        let mut vmap: HashMap<u32, u32> = HashMap::new();
        for fi in 0..geo.fs.len() {
            let face = geo.fs[fi];
            if face.v.iter().any(|&i| i as usize >= geo.vs.len()) {
                continue;
            }
            let fc = fctx(ctx.time, &geo, &face, fi);
            let del = if has_sel {
                bi(ctx, node, "Selection", fc, d)
            } else {
                def_sel
            };
            if del {
                continue;
            }
            let mut nf = face;
            for k in 0..3 {
                let old = face.v[k];
                let nv = if let Some(&m) = vmap.get(&old) {
                    m
                } else {
                    let id = out.vs.len() as u32;
                    out.vs.push(geo.vs[old as usize]);
                    vmap.insert(old, id);
                    id
                };
                nf.v[k] = nv;
            }
            out.fs.push(nf);
        }
        out.recalc();
        return out;
    }
    let vc = geo.vs.len();
    let mut keep = vec![false; vc];
    let mut vmap = vec![u32::MAX; vc];
    let mut out = Geo {
        mats: geo.mats.clone(),
        ..Default::default()
    };
    for vi in 0..vc {
        let v = geo.vs[vi];
        let vc_f = vctx(ctx.time, &v, vi);
        let del = if has_sel {
            bi(ctx, node, "Selection", vc_f, d)
        } else {
            def_sel
        };
        if !del {
            keep[vi] = true;
            vmap[vi] = out.vs.len() as u32;
            out.vs.push(v);
        }
    }
    for face in &geo.fs {
        if face
            .v
            .iter()
            .any(|&i| i as usize >= vc || !keep[i as usize])
        {
            continue;
        }
        let mut nf = *face;
        for k in 0..3 {
            nf.v[k] = vmap[face.v[k] as usize];
        }
        out.fs.push(nf);
    }
    for pi in 0..geo.pts.len() {
        let p = geo.pts[pi];
        let pc = pctx(ctx.time, &p, pi);
        let del = if has_sel {
            bi(ctx, node, "Selection", pc, d)
        } else {
            def_sel
        };
        if !del {
            out.pts.push(p);
        }
    }
    out.recalc();
    out
}
fn separate_geometry(ctx: &Ctx, node: &Node, mut geo: Geo, f: FC, d: i32, want_sel: bool) -> Geo {
    if !geo.fs.is_empty() {
        geo.recalc();
    }
    let has_sel = has_link(ctx, node.id, "Selection");
    let def_sel = bi(ctx, node, "Selection", f, d);
    let point_domain = node.str_ref("Domain", "Face").eq_ignore_ascii_case("Point");
    if !point_domain {
        let mut out = Geo {
            mats: geo.mats.clone(),
            pts: if want_sel {
                geo.pts.clone()
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        let mut vmap: HashMap<u32, u32> = HashMap::new();
        for fi in 0..geo.fs.len() {
            let face = geo.fs[fi];
            if face.v.iter().any(|&i| i as usize >= geo.vs.len()) {
                continue;
            }
            let fc = fctx(ctx.time, &geo, &face, fi);
            let sel = if has_sel {
                bi(ctx, node, "Selection", fc, d)
            } else {
                def_sel
            };
            if sel != want_sel {
                continue;
            }
            let mut nf = face;
            for k in 0..3 {
                let old = face.v[k];
                let nv = if let Some(&m) = vmap.get(&old) {
                    m
                } else {
                    let id = out.vs.len() as u32;
                    out.vs.push(geo.vs[old as usize]);
                    vmap.insert(old, id);
                    id
                };
                nf.v[k] = nv;
            }
            out.fs.push(nf);
        }
        out.recalc();
        return out;
    }
    let vc = geo.vs.len();
    let mut keep = vec![false; vc];
    let mut vmap = vec![u32::MAX; vc];
    let mut out = Geo {
        mats: geo.mats.clone(),
        ..Default::default()
    };
    for vi in 0..vc {
        let v = geo.vs[vi];
        let vc_f = vctx(ctx.time, &v, vi);
        let sel = if has_sel {
            bi(ctx, node, "Selection", vc_f, d)
        } else {
            def_sel
        };
        if sel == want_sel {
            keep[vi] = true;
            vmap[vi] = out.vs.len() as u32;
            out.vs.push(v);
        }
    }
    for face in &geo.fs {
        if face
            .v
            .iter()
            .any(|&i| i as usize >= vc || !keep[i as usize])
        {
            continue;
        }
        let mut nf = *face;
        for k in 0..3 {
            nf.v[k] = vmap[face.v[k] as usize];
        }
        out.fs.push(nf);
    }
    for pi in 0..geo.pts.len() {
        let p = geo.pts[pi];
        let pc = pctx(ctx.time, &p, pi);
        let sel = if has_sel {
            bi(ctx, node, "Selection", pc, d)
        } else {
            def_sel
        };
        if sel == want_sel {
            out.pts.push(p);
        }
    }
    out.recalc();
    out
}
#[path = "planar.rs"]
mod planar;
fn eval_geo_node(ctx: &mut Ctx, node: &Node, sock: &str) -> Result<Geo, String> {
    let f = FC {
        t: ctx.time,
        ..Default::default()
    };
    let d = 0;
    Ok(match node.kind {
        0 => ctx.input.clone(),
        1 => Geo::default(),
        700..=705 | 708 => planar::geometry(ctx, node, f, d)?,
        200 => prim_cube(
            vi(ctx, node, "Size", f, d),
            ii(ctx, node, "VerticesX", f, d).clamp(2, 32),
            ii(ctx, node, "VerticesY", f, d).clamp(2, 32),
            ii(ctx, node, "VerticesZ", f, d).clamp(2, 32),
            default_mat(&ctx.input),
        ),
        201 => prim_uvsphere(
            ii(ctx, node, "Segments", f, d).clamp(3, 64),
            ii(ctx, node, "Rings", f, d).clamp(3, 48),
            fi(ctx, node, "Radius", f, d).clamp(0.01, 50.),
            default_mat(&ctx.input),
        ),
        202 => prim_icosphere(
            ii(ctx, node, "Subdivisions", f, d).clamp(0, 4),
            fi(ctx, node, "Radius", f, d).clamp(0.01, 50.),
            default_mat(&ctx.input),
        ),
        203 => prim_cylinder(
            ii(ctx, node, "Vertices", f, d).clamp(3, 64),
            fi(ctx, node, "Radius", f, d).clamp(0.01, 50.),
            fi(ctx, node, "Depth", f, d).clamp(0.01, 100.),
            default_mat(&ctx.input),
        ),
        204 => prim_cone(
            ii(ctx, node, "Vertices", f, d).clamp(3, 64),
            fi(ctx, node, "Radius", f, d).clamp(0.01, 50.),
            fi(ctx, node, "Depth", f, d).clamp(0.01, 100.),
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
        303 => {
            let geo = input_geo(ctx, node.id, "Mesh");
            let levels = ii(ctx, node, "Level", f, d).clamp(0, 3);
            if levels <= 0 || geo.fs.is_empty() {
                return Ok(geo);
            }
            let catmull = !node.str_ref("Mode", "Catmull").eq_ignore_ascii_case("Simple");
            subdivide_mesh(geo, levels, catmull)
        }
        304 => {
            let mut geo = input_geo(ctx, node.id, "Mesh");
            if geo.fs.is_empty() {
                return Ok(geo);
            }
            geo.recalc();
            let has_sel = has_link(ctx, node.id, "Selection");
            let def_sel = bi(ctx, node, "Selection", f, d);
            let individual = bi(ctx, node, "Individual", f, d);
            let mut dst = Geo {
                vs: geo.vs.clone(),
                fs: Vec::new(),
                pts: geo.pts.clone(),
                mats: geo.mats.clone(),
            };
            for fi_idx in 0..geo.fs.len() {
                let face = geo.fs[fi_idx];
                let fc = fctx(ctx.time, &geo, &face, fi_idx);
                let sel = if has_sel {
                    bi(ctx, node, "Selection", fc, d)
                } else {
                    def_sel
                };
                if !sel {
                    if dst.fs.len() + 1 > MAX_FACES {
                        break;
                    }
                    dst.fs.push(face);
                    continue;
                }
                let dist = fi(ctx, node, "OffsetScale", fc, d);
                let sides = individual || dist.abs() > 1e-6;
                let need_f = 1 + if sides { 6 } else { 0 };
                if dst.fs.len() + need_f > MAX_FACES || dst.vs.len() + 3 > MAX_VERTS {
                    break;
                }
                let push = vm(fc.n, dist);
                let mut cap = [0u32; 3];
                for k in 0..3 {
                    let orig = geo.vs[face.v[k] as usize];
                    let id = dst.vs.len() as u32;
                    dst.vs.push(V {
                        p: va(orig.p, push),
                        n: fc.n,
                        c: orig.c,
                        uv: face.uv[k],
                    });
                    cap[k] = id;
                }
                pushf(&mut dst, cap, face.uv, face.mat, face.smooth);
                if sides {
                    for k in 0..3 {
                        let kn = (k + 1) % 3;
                        let uv0 = face.uv[k];
                        let uv1 = face.uv[kn];
                        pushquv(
                            &mut dst,
                            [face.v[k], face.v[kn], cap[kn], cap[k]],
                            [uv0, uv1, uv1, uv0],
                            face.mat,
                            false,
                        );
                    }
                }
            }
            dst.recalc();
            dst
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
        306 => {
            let mut geo = input_geo(ctx, node.id, "Mesh");
            if geo.fs.is_empty() {
                return Ok(geo);
            }
            geo.recalc();
            let has_sel = has_link(ctx, node.id, "Selection");
            let def_sel = bi(ctx, node, "Selection", f, d);
            for fi_idx in 0..geo.fs.len() {
                let face = geo.fs[fi_idx];
                let sel = if has_sel {
                    let fc = fctx(ctx.time, &geo, &face, fi_idx);
                    bi(ctx, node, "Selection", fc, d)
                } else {
                    def_sel
                };
                if !sel {
                    continue;
                }
                geo.fs[fi_idx].v.swap(0, 2);
                geo.fs[fi_idx].uv.swap(0, 2);
            }
            geo.recalc();
            geo
        }
        307 => {
            let mut geo = input_geo(ctx, node.id, "Geometry");
            let has_sel = has_link(ctx, node.id, "Selection");
            let def_sel = bi(ctx, node, "Selection", f, d);
            let max_mat = geo.mats.len().saturating_sub(1) as i32;
            let def_mat = ii(ctx, node, "MaterialIndex", f, d).clamp(0, max_mat) as usize;
            for fi_idx in 0..geo.fs.len() {
                let face = geo.fs[fi_idx];
                if has_sel {
                    let fc = fctx(ctx.time, &geo, &face, fi_idx);
                    if !bi(ctx, node, "Selection", fc, d) {
                        continue;
                    }
                    geo.fs[fi_idx].mat =
                        ii(ctx, node, "MaterialIndex", fc, d).clamp(0, max_mat) as usize;
                } else if def_sel {
                    geo.fs[fi_idx].mat = def_mat;
                }
            }
            geo
        }
        308 => {
            let mut geo = input_geo(ctx, node.id, "Mesh");
            if !geo.fs.is_empty() {
                geo.recalc();
            }
            geo
        }
        309 => {
            let geo = input_geo(ctx, node.id, "Mesh");
            if geo.fs.is_empty() {
                return Ok(geo);
            }
            let thickness = fi(ctx, node, "Thickness", f, d);
            let offset = fi(ctx, node, "Offset", f, d);
            solidify_mesh(&geo, thickness, offset)
        }
        310 => {
            let mut geo = input_geo(ctx, node.id, "Mesh");
            if geo.vs.is_empty() {
                return Ok(geo);
            }
            let (mode, axis, angle) = (
                node.str_ref("DeformMode", "Twist"),
                node.str_ref("Axis", "Y"),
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
        311 => {
            let mut g1 = input_geo(ctx, node.id, "Mesh1");
            let g2 = input_geo(ctx, node.id, "Mesh2");
            if g1.fs.is_empty() || g2.fs.is_empty() {
                return Ok(g1);
            }
            let op = match node.str_ref("BoolOp", "Difference").as_ref() {
                "Union" => 1,
                "Intersect" => 2,
                _ => 0,
            };
            let mut ad = to_draws(&mut g1);
            let mut g2m = g2;
            let bd = to_draws(&mut g2m);
            super::deform::boolean(&mut ad, &bd, op)?;
            let mut out = from_draws(&ad);
            if !out.fs.is_empty() {
                out.recalc();
            }
            out
        }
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
        314 => delete_geometry(ctx, node, input_geo(ctx, node.id, "Geometry"), f, d),
        315 => {
            let mut geo = input_geo(ctx, node.id, "Geometry");
            if geo.fs.is_empty() {
                return Ok(geo);
            }
            geo.recalc();
            let mut dst = split_faces(&geo)?;
            dst.pts = geo.pts.clone();
            let has_sel = has_link(ctx, node.id, "Selection");
            let def_sel = bi(ctx, node, "Selection", f, d);
            for fi_idx in 0..dst.fs.len() {
                let face = dst.fs[fi_idx];
                let fc = fctx(ctx.time, &dst, &face, fi_idx);
                let sel = if has_sel {
                    bi(ctx, node, "Selection", fc, d)
                } else {
                    def_sel
                };
                if !sel {
                    continue;
                }
                let scale = fi(ctx, node, "Scale", fc, d).clamp(0., 10.);
                for k in 0..3 {
                    let vi = face.v[k] as usize;
                    if vi < dst.vs.len() {
                        dst.vs[vi].p = va(fc.p, vm(vs(dst.vs[vi].p, fc.p), scale));
                    }
                }
            }
            dst.recalc();
            dst
        }
        316 => {
            let geo = input_geo(ctx, node.id, "Mesh");
            if geo.fs.is_empty() {
                return Ok(geo);
            }
            split_faces(&geo)?
        }
        317 => {
            let (lo, hi, mat) = match linked_geo(ctx, node.id, "Geometry") {
                Some(g) => {
                    let (l, h) = geo_bounds(g);
                    (l, h, g.mats.first().cloned().unwrap_or_else(default_draw))
                }
                None => (Z, Z, default_draw()),
            };
            let center = vm(va(lo, hi), 0.5);
            let size = vs(hi, lo);
            let box_size = [size[0].max(1e-4), size[1].max(1e-4), size[2].max(1e-4)];
            let mut boxg = prim_cube(box_size, 2, 2, 2, vec![mat]);
            for v in &mut boxg.vs {
                v.p = va(v.p, center);
            }
            boxg.recalc();
            boxg
        }
        319 => {
            let geo = input_geo(ctx, node.id, "Curve");
            let src_pts = extract_points(&geo);
            if src_pts.len() < 2 {
                return Ok(geo);
            }
            let mut cum = vec![0f32; src_pts.len()];
            let mut total = 0f32;
            for i in 1..src_pts.len() {
                total += vdist(src_pts[i - 1].p, src_pts[i].p);
                cum[i] = total;
            }
            if total <= 1e-6 {
                return Ok(geo);
            }
            let target = if node.str_ref("Mode", "Count").eq_ignore_ascii_case("Length") {
                let step = fi(ctx, node, "Length", f, d).max(0.005);
                ((total / step).ceil() as i32 + 1).clamp(2, MAX_POINTS as i32) as usize
            } else {
                ii(ctx, node, "Count", f, d).clamp(2, MAX_POINTS as i32) as usize
            };
            let mut out = Vec::with_capacity(target);
            let mut seg = 0usize;
            for i in 0..target {
                let dist = if target > 1 {
                    total * i as f32 / (target - 1) as f32
                } else {
                    0.
                };
                while seg + 1 < cum.len() - 1 && cum[seg + 1] < dist {
                    seg += 1;
                }
                let s0 = cum[seg];
                let s1 = cum[(seg + 1).min(cum.len() - 1)];
                let span = s1 - s0;
                let t = if span > 1e-6 {
                    ((dist - s0) / span).clamp(0., 1.)
                } else {
                    0.
                };
                let a = src_pts[seg];
                let b = src_pts[(seg + 1).min(src_pts.len() - 1)];
                out.push(P {
                    p: vl3(a.p, b.p, t),
                    n: vn(vl3(a.n, b.n, t), UY),
                    rot: vl3(a.rot, b.rot, t),
                    scale: vl3(a.scale, b.scale, t),
                    radius: a.radius + (b.radius - a.radius) * t,
                    index: i as i32,
                });
            }
            Geo {
                pts: out,
                ..Default::default()
            }
        }
        320 => {
            let mut geo = input_geo(ctx, node.id, "Curve");
            let mut pts = extract_points(&geo);
            let has_sel = has_link(ctx, node.id, "Selection");
            let def_sel = bi(ctx, node, "Selection", f, d);
            for i in 0..pts.len() {
                let p = pts[i];
                let pc = pctx(ctx.time, &p, i);
                let sel = if has_sel {
                    bi(ctx, node, "Selection", pc, d)
                } else {
                    def_sel
                };
                if sel {
                    pts[i].radius = fi(ctx, node, "Radius", pc, d).max(0.001);
                }
            }
            geo.pts = pts;
            geo
        }
        321 => {
            let geo = input_geo(ctx, node.id, "Geometry");
            let dist = fi(ctx, node, "Distance", f, d).max(0.);
            if dist <= 0. || geo.vs.is_empty() {
                return Ok(geo);
            }
            merge_by_distance(&geo, dist)
        }
        322 => separate_geometry(
            ctx,
            node,
            input_geo(ctx, node.id, "Geometry"),
            f,
            d,
            !sock.eq_ignore_ascii_case("inverted"),
        ),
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
                node.str_ref("Mode", "Vertices").eq_ignore_ascii_case("Faces"),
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
        110 => scene::geometry(ctx, node, f)?,
        324 => scene::follow(ctx, node, f),
        610 => {
            let cond = bi(ctx, node, "Switch", f, d);
            input_geo(ctx, node.id, if cond { "TrueGeo" } else { "FalseGeo" })
        }
        _ => Geo::default(),
    })
}
fn geo_producer(k: u32) -> bool {
    matches!(k, 0|110|200..=207|210..=212|300..=311|313..=317|319..=324|400..=402|610|700..=705|708)
}

fn reachable(graph: &Graph, root_id: i32) -> HashSet<i32> {
    let mut seen = HashSet::new();
    let mut stack = vec![root_id];
    while let Some(id) = stack.pop() {
        if seen.insert(id)
            && let Some(ins) = graph.to_links.get(&id)
        {
            stack.extend(ins.iter().map(|(from, _)| *from));
        }
    }
    seen
}

pub(super) fn dependencies(data: &Value, needed: &mut Needs) -> Result<(), String> {
    let Some(graph) = parsed(data)? else {
        return Ok(());
    };
    let Some(output) = graph
        .nodes
        .values()
        .filter(|n| n.kind == 1)
        .map(|n| n.id)
        .min()
    else {
        return Ok(());
    };
    for id in reachable(&graph, output) {
        let n = &graph.nodes[&id];
        let layers = match n.kind {
            110 => &mut needed.objects,
            503 => &mut needed.layers,
            112 => {
                needed.audio = true;
                continue;
            }
            _ => continue,
        };
        if graph
            .in_links
            .get(&id)
            .is_some_and(|inputs| inputs.contains_key("layer"))
        {
            layers.extend(0..100)
        } else {
            layers.insert(n.i32("Layer", 0).clamp(0, 99) as u64);
        }
    }
    Ok(())
}

#[cfg(test)]
fn apply(draws: &mut Vec<Draw>, data: &Value, local: u64, duration: u64) -> Result<(), String> {
    evaluate(draws, data, local, duration, &Scene::default())
}
pub(super) fn planar_only(data: &Value) -> Result<bool, String> {
    let Some(graph) = parsed(data)? else {
        return Ok(false);
    };
    Ok(graph
        .nodes
        .values()
        .any(|n| matches!(n.kind, 700..=705 | 708))
        && graph
            .nodes
            .values()
            .all(|n| !geo_producer(n.kind) || matches!(n.kind, 0 | 700..=705 | 708)))
}
pub(super) fn evaluate(
    draws: &mut Vec<Draw>,
    data: &Value,
    local: u64,
    duration: u64,
    scene: &Scene,
) -> Result<(), String> {
    let Some(graph) = parsed(data)? else {
        return Ok(());
    };
    let Some(out_id) = graph
        .nodes
        .values()
        .filter(|n| n.kind == 1)
        .map(|n| n.id)
        .min()
    else {
        return Ok(());
    };
    let Some((root_id, root_sock)) = graph
        .in_links
        .get(&out_id)
        .and_then(|inputs| inputs.get("geometry"))
        .cloned()
    else {
        return Ok(());
    };
    let reachable = reachable(&graph, root_id);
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
        if !TYPES.iter().any(|&(_, k)| k == n.kind) {
            return Err(format!(
                "GeometryNodesJson: unsupported node {} ({})",
                n.id, n.label
            ));
        }
    }
    if draws.iter().map(|d| d.mesh.len()).sum::<usize>() > MAX_FACES * 3 {
        return Err("GeometryNodesJson: input exceeds triangle limit".into());
    }
    let world = draws
        .first()
        .and_then(deform::draw_world)
        .unwrap_or_else(deform::Mat::identity);
    let unit = draws.first().map_or(1., |d| d.extra.unit);
    let unit = if unit > 0. { unit } else { 1. };
    // Media quads use normalized UV space; rotate in square units, then restore it.
    let aspect = draws.first().map_or(0., |d| d.extra.plane_aspect);
    let aspect = if aspect > 0.
        && order
            .iter()
            .any(|id| matches!(graph.nodes[id].kind, 700..=705 | 708))
    {
        aspect
    } else {
        1.
    };
    let mut input = if order.iter().any(|id| graph.nodes[id].kind == 0) {
        from_draws(draws)
    } else {
        Geo {
            mats: draws.first().cloned().into_iter().collect(),
            ..Default::default()
        }
    };
    if unit != 1. || aspect != 1. {
        for v in &mut input.vs {
            v.p = vm(v.p, 1. / unit);
            v.p[0] *= aspect;
        }
    }
    let mut ctx = Ctx {
        world,
        inverse: world.inverse().unwrap_or_else(deform::Mat::identity),
        unit,
        scene,
        paths: HashMap::new(),
        graph: &graph,
        input,
        cache: HashMap::new(),
        time: Time::new(local, duration, draws.first().map_or(FPS, |d| d.extra.fps)),
        budget: Cell::new(PROX_BUDGET),
        field_calls: Cell::new(0),
        sampling: false,
    };
    let mut cached = 0usize;
    let mut store = |ctx: &mut Ctx, id: i32, socket: String, g: Geo| -> Result<(), String> {
        cached += g.vs.len() * size_of::<V>()
            + g.fs.len() * size_of::<F>()
            + g.pts.len() * size_of::<P>()
            + g.mats.len() * size_of::<Draw>();
        if cached > 128 << 20 {
            return Err("Geometry node outputs exceed memory budget".into());
        }
        ctx.cache.entry(id).or_default().insert(socket, g);
        Ok(())
    };
    for &id in &order {
        let node = &graph.nodes[&id];
        if !geo_producer(node.kind) {
            continue;
        }
        let Some(sockets) = graph.out_sockets.get(&id).cloned() else {
            continue;
        };
        if sockets.is_empty() {
            continue;
        }
        if sockets.len() > 8 {
            return Err("Geometry node exceeds output socket limit".into());
        }
        if node.kind == 322 {
            for sock in sockets {
                let g = eval_geo_node(&mut ctx, node, &sock)?;
                store(&mut ctx, id, sock, g)?;
            }
        } else {
            let g = eval_geo_node(&mut ctx, node, "")?;
            for sock in sockets.iter().skip(1) {
                store(&mut ctx, id, sock.clone(), g.clone())?;
            }
            store(&mut ctx, id, sockets[0].clone(), g)?;
        }
    }
    if ctx.field_calls.get() > MAX_FIELD_CALLS {
        return Err("Geometry node field evaluation limit exceeded".into());
    }
    let mut payload = ctx
        .cache
        .get_mut(&root_id)
        .and_then(|out| out.remove(&root_sock))
        .unwrap_or_default();
    if payload.fs.is_empty() && !payload.pts.is_empty() {
        if payload.mats.is_empty() {
            payload.mats = default_mat(&ctx.input);
        }
        point_markers(&mut payload)?;
    }
    if unit != 1. || aspect != 1. {
        for v in &mut payload.vs {
            v.p = vm(v.p, unit);
            v.p[0] /= aspect;
        }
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
    fn scene_refs_are_relative_ignore_self_and_skip_unreachable_audio() {
        let graph = graph(
            vec![
                gn(1, 110, json!({"IntParams":{"Layer":7}})),
                gn(2, 1, json!({})),
                gn(3, 112, json!({})),
            ],
            vec![link(1, "Geometry", 2, "Geometry")],
        );
        let mut needed = Needs::default();
        dependencies(&graph, &mut needed).unwrap();
        assert!(!needed.audio && needed.objects.contains(&7));
        let mut target = quad();
        target.params[0][0] = 12.;
        let mut scene = Scene {
            objects: vec![(7, vec![target])],
            ..Default::default()
        };
        let mut owner = quad();
        owner.params[0][0] = 10.;
        let mut d = vec![owner];
        evaluate(&mut d, &graph, 0, 1, &scene).unwrap();
        assert_eq!(bounds(&d).0[0], 1.5);
        scene.self_layer = Some(7);
        evaluate(&mut d, &graph, 0, 1, &scene).unwrap();
        assert!(d.is_empty());
    }
    #[test]
    fn live_formula_tracks_local_frame_index_and_connected_values() {
        let mut project =
            crate::document::empty_timeline(String::new(), [640, 360], [30, 1], 0, 48000);
        let clip = crate::document::clip(1, "字幕", 10, 75, ClipKind::Text);
        let mut g = graph(
            vec![
                gn(1, 105, json!({})),
                gn(
                    2,
                    600,
                    json!({"FloatParams":{"B":4},"StringParams":{"Formula":"frame - A * B + index + cos(t)"}}),
                ),
            ],
            vec![link(1, "Index", 2, "A")],
        );
        let sample = |g: &Value, p: &Project| sample_node(g, 2, p, &clip, 2);
        assert_eq!(sample(&g, &project), None);
        project.current_frame = 10;
        assert_eq!(sample(&g, &project), Some(-5.));
        project.current_frame = 40;
        assert_eq!(sample(&g, &project), Some((24. + 1f64.cos()) as f32));
        g["Nodes"][1]["StringParams"]["Formula"] = json!("A / 0");
        assert_eq!(sample(&g, &project), None);
        g["Nodes"][1]["StringParams"]["Formula"] = json!("A + (");
        assert!(parse_graph(&g).is_err());
    }
    #[test]
    fn indexed_letters_use_local_time_and_distinct_texture_regions() {
        let mut source = quad();
        source.extra.plane_aspect = 2.;
        source.extra.text_cells = Some((3, 0.2));
        let g = graph(
            vec![
                gn(1, 105, json!({})),
                gn(2, 102, json!({})),
                gn(3, 600, json!({"StringParams":{"Op":"Subtract"}})),
                gn(4, 708, json!({})),
                gn(5, 1, json!({})),
            ],
            vec![
                link(2, "Frame", 3, "A"),
                link(1, "Index", 3, "B"),
                link(3, "Value", 4, "Opacity"),
                link(4, "Geometry", 5, "Geometry"),
            ],
        );
        for frame in [3, 0, 1, 2] {
            let mut draws = vec![source.clone()];
            apply(&mut draws, &g, frame, 10).unwrap();
            assert_eq!(tris(&draws), frame as usize * 2);
            if frame > 0 {
                let uv = draws[0].uv.iter().map(|v| v[0]).fold(0., f32::max);
                assert!((uv - (0.2 + 0.2 * frame as f32)).abs() < 1e-5);
            }
        }
    }
    #[test]
    fn planar_rotation_preserves_media_pixel_aspect() {
        let mut draws = vec![quad()];
        draws[0].extra.plane_aspect = 2.;
        let g = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 704, json!({"FloatParams":{"Angle":90}})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 2, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        apply(&mut draws, &g, 0, 1).unwrap();
        let (_, hi) = bounds(&draws);
        assert!((hi[0] - 0.25).abs() < 1e-5 && (hi[1] - 1.).abs() < 1e-5);
    }
    #[test]
    fn planar_presets_evaluate_connected_animation_and_cache_edits() {
        let mut g = crate::preview_position::node_design::preset("grid").unwrap();
        let render = |g: &Value, f| {
            let mut d = vec![quad()];
            apply(&mut d, &Value::String(format!("IGN1:{g}")), f, 61).unwrap();
            bounds(&d)
        };
        let (lo, hi) = render(&g, 0);
        assert!(lo[0] < -1. && hi[1] > 0.6);
        assert!(render(&g, 15).1[0] > hi[0]);
        g["Nodes"][1]["IntParams"]["Columns"] = serde_json::json!(2);
        assert!(render(&g, 0).1[0] < 0.3);
        for name in ["star", "path", "orbit", "spectrum"] {
            let g = crate::preview_position::node_design::preset(name).unwrap();
            let (lo, hi) = render(&g, 0);
            assert!(lo[0] < 0. && hi[0] > 0., "{name}");
        }
    }
    #[test]
    fn planar_nodes_emit_wound_mesh_and_evaluate_time_nodes() {
        let g = graph(
            vec![
                gn(
                    1,
                    700,
                    json!({"StringParams":{"Shape":"Polygon"},"FloatParams":{"Width":2.,"Height":1.},"IntParams":{"Sides":4}}),
                ),
                gn(2, 1, json!({})),
            ],
            vec![link(1, "Geometry", 2, "Geometry")],
        );
        let mut draws = vec![quad()];
        apply(&mut draws, &g, 0, 1).unwrap();
        assert_eq!(tris(&draws), 2);
        assert!(draws.iter().all(|d| d.mesh.iter().all(|v| v[5] > 0.99)));
        let raw = graph(
            vec![gn(
                1,
                706,
                json!({"FloatParams":{"Period":1.,"Delay":0.,"Amplitude":2.,"Offset":3.}}),
            )],
            vec![],
        );
        let parsed = parse_graph(&raw).unwrap().unwrap();
        let scene = Scene::default();
        let ctx = Ctx {
            scene: &scene,
            world: deform::Mat::identity(),
            inverse: deform::Mat::identity(),
            unit: 1.,
            paths: HashMap::new(),
            graph: &parsed,
            input: Geo::default(),
            cache: HashMap::new(),
            time: Time::new(0, 10, FPS),
            budget: Cell::new(PROX_BUDGET),
            field_calls: Cell::new(0),
            sampling: false,
        };
        assert!(
            (planar::time_wave(
                &ctx,
                &parsed.nodes[&1],
                FC {
                    t: ctx.time,
                    ..Default::default()
                },
                0
            ) - 3.)
                .abs()
                < 1e-5
        );
    }
    #[test]
    fn scene_camera_and_layer_texture_drive_geometry() {
        let mut scene = Scene::default();
        scene.layers.insert(
            2,
            Arc::new(image::RgbaImage::from_pixel(
                1,
                1,
                image::Rgba([255, 0, 0, 255]),
            )),
        );
        let graph = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 503, json!({"IntParams":{"Layer":2}})),
                gn(3, 302, json!({"BoolParams":{"Selection":true}})),
                gn(4, 324, json!({"StringParams":{"LookMode":"Origin"}})),
                gn(5, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 3, "Geometry"),
                link(2, "Color", 3, "Offset"),
                link(3, "Geometry", 4, "Geometry"),
                link(4, "Geometry", 5, "Geometry"),
            ],
        );
        let mut draws = vec![quad()];
        evaluate(&mut draws, &graph, 0, 1, &scene).unwrap();
        let view = scene.follow.get().unwrap();
        assert_eq!(view.eye, [0.5, 0.5, 0.]);
        assert!(vd(view.eye, view.view[2]) > 0.7);
    }
    #[test]
    fn errors_cycles_and_reachable_only() {
        let unsupported = graph(
            vec![gn(1, 99999, json!({})), gn(2, 1, json!({}))],
            vec![link(1, "Geometry", 2, "Geometry")],
        );
        let mut d = vec![quad()];
        assert!(
            apply(&mut d, &unsupported, 0, 1)
                .unwrap_err()
                .contains("unsupported node")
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
    #[test]
    fn primitives_uv_ico_cyl_cone() {
        let run = |kind: u32, params: Value| {
            let g = graph(
                vec![gn(1, kind, params), gn(2, 1, json!({}))],
                vec![link(1, "Mesh", 2, "Geometry")],
            );
            let mut d = vec![quad()];
            apply(&mut d, &g, 0, 1).unwrap();
            (tris(&d), bounds(&d))
        };
        let (t, (lo, hi)) = run(
            201,
            json!({"IntParams":{"Segments":8,"Rings":6},"FloatParams":{"Radius":1.}}),
        );
        assert_eq!(t, 80);
        assert!((lo[1] + 1.).abs() < 1e-4 && (hi[1] - 1.).abs() < 1e-4);
        assert!((lo[0] + 1.).abs() < 1e-4 && (hi[0] - 1.).abs() < 1e-4);
        let (t, (lo, hi)) = run(
            202,
            json!({"IntParams":{"Subdivisions":1},"FloatParams":{"Radius":1.}}),
        );
        assert_eq!(t, 80);
        assert!(hi[1] <= 1.0001 && lo[1] >= -1.0001 && hi[1] > 0.7);
        let (t, (lo, hi)) = run(
            203,
            json!({"IntParams":{"Vertices":8},"FloatParams":{"Radius":1.,"Depth":2.}}),
        );
        assert_eq!(t, 28);
        assert!((lo[1] + 1.).abs() < 1e-4 && (hi[1] - 1.).abs() < 1e-4);
        assert!((hi[0] - 1.).abs() < 1e-4);
        let (t, (lo, hi)) = run(
            204,
            json!({"IntParams":{"Vertices":8},"FloatParams":{"Radius":1.,"Depth":2.}}),
        );
        assert_eq!(t, 14);
        assert!((lo[1] + 1.).abs() < 1e-4 && (hi[1] - 1.).abs() < 1e-4);
    }
    #[test]
    fn subdivide_extrude_solidify_flip_material_triangulate() {
        let cube = |id: i32| gn(id, 200, json!({"VectorParams":{"Size":[2.,2.,2.]}}));
        let run = |g: Value| {
            let mut d = vec![quad()];
            apply(&mut d, &g, 0, 1).unwrap();
            d
        };
        let d = run(graph(
            vec![
                cube(1),
                gn(2, 303, json!({"IntParams":{"Level":1}})),
                gn(3, 1, json!({})),
            ],
            vec![link(1, "Mesh", 2, "Mesh"), link(2, "Mesh", 3, "Geometry")],
        ));
        assert_eq!(tris(&d), 72);
        let d = run(graph(
            vec![
                cube(1),
                gn(
                    2,
                    304,
                    json!({"FloatParams":{"OffsetScale":0.25},"BoolParams":{"Individual":true}}),
                ),
                gn(3, 1, json!({})),
            ],
            vec![link(1, "Mesh", 2, "Mesh"), link(2, "Mesh", 3, "Geometry")],
        ));
        assert_eq!(tris(&d), 84);
        let (lo, hi) = bounds(&d);
        for i in 0..3 {
            assert!((lo[i] + 1.25).abs() < 1e-4 && (hi[i] - 1.25).abs() < 1e-4);
        }
        let d = run(graph(
            vec![
                cube(1),
                gn(2, 309, json!({"FloatParams":{"Thickness":0.1,"Offset":0.}})),
                gn(3, 1, json!({})),
            ],
            vec![link(1, "Mesh", 2, "Mesh"), link(2, "Mesh", 3, "Geometry")],
        ));
        assert_eq!(tris(&d), 24);
        let (lo, hi) = bounds(&d);
        for i in 0..3 {
            assert!(lo[i] < -1.04 && lo[i] > -1.06);
            assert!(hi[i] > 1.04 && hi[i] < 1.06);
        }
        let d = run(graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 306, json!({})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 2, "Mesh"),
                link(2, "Mesh", 3, "Geometry"),
            ],
        ));
        assert!(d[0].mesh.iter().all(|v| v[5] < -0.5));
        let d = run(graph(
            vec![cube(1), gn(2, 308, json!({})), gn(3, 1, json!({}))],
            vec![link(1, "Mesh", 2, "Mesh"), link(2, "Mesh", 3, "Geometry")],
        ));
        assert_eq!(tris(&d), 12);
        let mut q2 = quad();
        q2.material = [1., 0., 0., 0.];
        let mut draws = vec![quad(), q2];
        let g = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 307, json!({"IntParams":{"MaterialIndex":1}})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 2, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        apply(&mut draws, &g, 0, 1).unwrap();
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].material[0], 1.);
    }
    #[test]
    fn delete_scale_split_bounds_and_proximity() {
        let run = |g: Value, mut d: Vec<Draw>| {
            apply(&mut d, &g, 0, 1).unwrap();
            d
        };
        let cube = || gn(1, 200, json!({"VectorParams":{"Size":[2.,2.,2.]}}));
        let g = graph(
            vec![
                cube(),
                gn(2, 314, json!({"BoolParams":{"Selection":true}})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Mesh", 2, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        assert_eq_empty(&run(g, vec![quad()]));
        let g = graph(
            vec![cube(), gn(2, 314, json!({})), gn(3, 1, json!({}))],
            vec![
                link(1, "Mesh", 2, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        assert_eq!(tris(&run(g, vec![quad()])), 12);
        let g = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 315, json!({"FloatParams":{"Scale":0.5}})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 2, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        let (lo, hi) = bounds(&d);
        for i in 0..2 {
            assert!((lo[i] + 1. / 3.).abs() < 1e-4);
            assert!((hi[i] - 1. / 3.).abs() < 1e-4);
        }
        let g = graph(
            vec![cube(), gn(2, 316, json!({})), gn(3, 1, json!({}))],
            vec![link(1, "Mesh", 2, "Mesh"), link(2, "Mesh", 3, "Geometry")],
        );
        let d = run(g, vec![quad()]);
        assert_eq!(tris(&d), 12);
        let g = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 317, json!({})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 2, "Geometry"),
                link(2, "BoundingBox", 3, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        assert_eq!(tris(&d), 12);
        let (lo, hi) = bounds(&d);
        assert!((lo[0] + 0.5).abs() < 1e-4 && (hi[0] - 0.5).abs() < 1e-4);
        assert!(lo[2].abs() < 1e-4 && hi[2].abs() < 1e-4);
        let g = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 317, json!({})),
                gn(3, 200, json!({})),
                gn(4, 300, json!({})),
                gn(5, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 2, "Geometry"),
                link(2, "Min", 4, "Translation"),
                link(3, "Mesh", 4, "Geometry"),
                link(4, "Geometry", 5, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        let (lo, hi) = bounds(&d);
        assert!((lo[0] + 1.).abs() < 1e-4 && hi[0].abs() < 1e-4);
        assert!((lo[1] + 1.).abs() < 1e-4 && hi[1].abs() < 1e-4);
        let g = graph(
            vec![
                gn(1, 0, json!({})),
                gn(2, 318, json!({})),
                gn(3, 302, json!({})),
                gn(4, 200, json!({"VectorParams":{"Size":[2.,2.,2.]}})),
                gn(5, 108, json!({"VectorParams":{"Vector":[3.,0.,0.]}})),
                gn(6, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 3, "Geometry"),
                link(4, "Mesh", 2, "Target"),
                link(5, "Vector", 2, "SourcePosition"),
                link(2, "Position", 3, "Position"),
                link(3, "Geometry", 6, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        let (lo, hi) = bounds(&d);
        for i in 0..3 {
            assert!((lo[i] - if i == 0 { 1. } else { 0. }).abs() < 1e-4);
            assert!((hi[i] - if i == 0 { 1. } else { 0. }).abs() < 1e-4);
        }
    }
    fn assert_eq_empty(d: &[Draw]) {
        assert_eq!(tris(d), 0);
    }
    #[test]
    fn curves_merge_separate_ramp_align_boolean() {
        let run = |g: Value, mut d: Vec<Draw>| {
            apply(&mut d, &g, 0, 1).unwrap();
            d
        };
        let g = graph(
            vec![
                gn(
                    1,
                    210,
                    json!({"VectorParams":{"Start":[-1.,0.,0.],"End":[1.,0.,0.]},"IntParams":{"Count":2}}),
                ),
                gn(2, 319, json!({"IntParams":{"Count":5}})),
                gn(3, 200, json!({})),
                gn(4, 402, json!({"BoolParams":{"AlignRotation":false}})),
                gn(5, 323, json!({})),
                gn(6, 1, json!({})),
            ],
            vec![
                link(1, "Curve", 2, "Curve"),
                link(2, "Curve", 4, "Points"),
                link(3, "Mesh", 4, "Instance"),
                link(4, "Instances", 5, "Geometry"),
                link(5, "Geometry", 6, "Geometry"),
            ],
        );
        assert_eq!(tris(&run(g, vec![quad()])), 60);
        let g = graph(
            vec![
                gn(
                    1,
                    210,
                    json!({"VectorParams":{"Start":[0.,0.,0.],"End":[0.,1.,0.]},"IntParams":{"Count":2}}),
                ),
                gn(2, 320, json!({"FloatParams":{"Radius":0.5}})),
                gn(3, 313, json!({"IntParams":{"Resolution":4}})),
                gn(4, 1, json!({})),
            ],
            vec![
                link(1, "Curve", 2, "Curve"),
                link(2, "Curve", 3, "Curve"),
                link(3, "Mesh", 4, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        let (lo, hi) = bounds(&d);
        assert!((hi[0] - lo[0] - 1.).abs() < 0.05);
        assert!((hi[2] - lo[2] - 1.).abs() < 0.05);
        let g = graph(
            vec![
                gn(1, 200, json!({"VectorParams":{"Size":[0.001,0.001,0.001]}})),
                gn(2, 321, json!({"FloatParams":{"Distance":0.01}})),
                gn(3, 1, json!({})),
            ],
            vec![
                link(1, "Mesh", 2, "Geometry"),
                link(2, "Geometry", 3, "Geometry"),
            ],
        );
        assert_eq!(tris(&run(g, vec![quad()])), 0);
        let sep = |sock: &str| {
            graph(
                vec![
                    gn(1, 200, json!({"VectorParams":{"Size":[2.,2.,2.]}})),
                    gn(2, 322, json!({})),
                    gn(3, 1, json!({})),
                ],
                vec![link(1, "Mesh", 2, "Geometry"), link(2, sock, 3, "Geometry")],
            )
        };
        assert_eq!(tris(&run(sep("Selection"), vec![quad()])), 12);
        assert_eq!(tris(&run(sep("Inverted"), vec![quad()])), 0);
        let g = graph(
            vec![
                gn(1, 200, json!({"VectorParams":{"Size":[2.,2.,2.]}})),
                gn(2, 322, json!({})),
                gn(3, 103, json!({})),
                gn(4, 604, json!({})),
                gn(
                    5,
                    605,
                    json!({"StringParams":{"Op":"Greater"},"FloatParams":{"B":0.75}}),
                ),
                gn(6, 1, json!({})),
            ],
            vec![
                link(1, "Mesh", 2, "Geometry"),
                link(3, "Position", 4, "Vector"),
                link(4, "X", 5, "A"),
                link(5, "Result", 2, "Selection"),
                link(2, "Selection", 6, "Geometry"),
            ],
        );
        assert_eq!(tris(&run(g, vec![quad()])), 2);
        let g = graph(
            vec![
                gn(1, 0, json!({})),
                gn(
                    2,
                    606,
                    json!({"FloatParams":{"Fac":0.25},"StringParams":{"RampStops":"0:0:0:0;1:1:1:1","Interpolation":"Linear"}}),
                ),
                gn(3, 302, json!({})),
                gn(4, 1, json!({})),
            ],
            vec![
                link(1, "Geometry", 3, "Geometry"),
                link(2, "Color", 3, "Offset"),
                link(3, "Geometry", 4, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        let (lo, hi) = bounds(&d);
        assert!((lo[0] + 0.25).abs() < 1e-4 && (hi[0] - 0.75).abs() < 1e-4);
        assert!((lo[1] + 0.25).abs() < 1e-4 && (hi[1] - 0.75).abs() < 1e-4);
        assert!((lo[2] - 0.25).abs() < 1e-4 && (hi[2] - 0.25).abs() < 1e-4);
        let g = graph(
            vec![
                gn(
                    1,
                    206,
                    json!({"FloatParams":{"SizeX":2.,"SizeY":2.},"IntParams":{"VerticesX":4,"VerticesY":4}}),
                ),
                gn(2, 608, json!({"StringParams":{"Axis":"Y"}})),
                gn(3, 108, json!({"VectorParams":{"Vector":[0.,0.,1.]}})),
                gn(4, 300, json!({})),
                gn(5, 1, json!({})),
            ],
            vec![
                link(3, "Vector", 2, "Vector"),
                link(2, "Rotation", 4, "Rotation"),
                link(1, "Mesh", 4, "Geometry"),
                link(4, "Geometry", 5, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        let (lo, hi) = bounds(&d);
        assert!(hi[1] - lo[1] > 1.5);
        assert!(hi[2] - lo[2] < 1e-4);
        let g = graph(
            vec![
                gn(1, 200, json!({"VectorParams":{"Size":[2.,2.,2.]}})),
                gn(2, 200, json!({"VectorParams":{"Size":[2.,2.,2.]}})),
                gn(3, 300, json!({"VectorParams":{"Translation":[1.,0.,0.]}})),
                gn(4, 311, json!({"StringParams":{"BoolOp":"Union"}})),
                gn(5, 1, json!({})),
            ],
            vec![
                link(1, "Mesh", 4, "Mesh1"),
                link(2, "Mesh", 3, "Geometry"),
                link(3, "Geometry", 4, "Mesh2"),
                link(4, "Mesh", 5, "Geometry"),
            ],
        );
        let d = run(g, vec![quad()]);
        assert!(tris(&d) > 12);
        let (lo, hi) = bounds(&d);
        assert!(lo[0] < -0.9 && hi[0] > 1.9);
    }
}
