use super::*;
use deform::Mat;

fn object(ctx: &Ctx, node: &Node, f: FC, depth: i32) -> Option<(bool, u64)> {
    let layer = ii(ctx, node, "Layer", f, depth).clamp(0, 99) as u64;
    if ctx.scene.self_layer == Some(layer) {
        return None;
    }
    Some((original(node), layer))
}
fn original(n: &Node) -> bool {
    n.str("TransformSpace", "Relative")
        .eq_ignore_ascii_case("Original")
}
fn unit(d: &Draw) -> f32 {
    if d.extra.unit > 0. { d.extra.unit } else { 1. }
}
fn targets<'a>(ctx: &Ctx<'a>, layer: u64) -> Option<&'a [Draw]> {
    ctx.scene
        .objects
        .iter()
        .find(|(l, _)| *l == layer)
        .map(|(_, d)| d.as_slice())
}
fn relative(ctx: &Ctx, d: &Draw) -> Mat {
    deform::draw_world(d)
        .unwrap_or_else(Mat::identity)
        .mul(ctx.inverse)
}

pub(super) fn geometry(ctx: &Ctx, node: &Node, f: FC) -> Result<Geo, String> {
    let Some((space, layer)) = object(ctx, node, f, 0) else {
        return Ok(Geo::default());
    };
    let Some(target) = targets(ctx, layer) else {
        return Ok(Geo::default());
    };
    if target.iter().map(|d| d.mesh.len()).sum::<usize>() > MAX_VERTS {
        return Err("ObjectInfo exceeds vertex limit".into());
    }
    let mut g = from_draws(target);
    let mut index = 0;
    for (d, mat) in target.iter().zip(&mut g.mats) {
        let m = if space {
            Mat::identity()
        } else {
            relative(ctx, d)
        };
        let scale = if space { unit(d) } else { ctx.unit };
        for v in &mut g.vs[index..index + d.mesh.len()] {
            v.p = vm(m.point(v.p), 1. / scale);
            v.n = vn(m.normal(v.n), v.n);
        }
        index += d.mesh.len();
        if let Some(owner) = ctx.input.mats.first() {
            mat.params = owner.params;
            mat.extra.unit = ctx.unit;
        }
    }
    Ok(g)
}

pub(super) fn vector(ctx: &Ctx, node: &Node, socket: &str, f: FC, depth: i32) -> V3 {
    if node.kind == 324 {
        let (eye, dir) = ctx
            .paths
            .get(&node.id)
            .copied()
            .unwrap_or((Z, [0., 0., 1.]));
        return if socket == "direction" { dir } else { eye };
    }
    if node.kind == 113 {
        let cam = ctx.scene.camera.unwrap_or(camera::CameraView {
            view: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            eye: [0., 0., 1000.],
            focal: 1000.,
        });
        let (m, scale) = if original(node) {
            (Mat::identity(), 100.)
        } else {
            (ctx.inverse, ctx.unit)
        };
        let dir = match socket {
            "forward" => vneg(cam.view[2]),
            "up" => cam.view[1],
            "right" => cam.view[0],
            _ => return vm(m.point(cam.eye), 1. / scale),
        };
        return vn(m.normal(dir), dir);
    }
    let Some((space, d)) =
        object(ctx, node, f, depth).and_then(|(s, l)| Some((s, targets(ctx, l)?.first()?)))
    else {
        return if socket == "scale" { O } else { Z };
    };
    let (matrix, scale) = if space {
        (deform::draw_world(d).unwrap_or_else(Mat::identity), unit(d))
    } else {
        (relative(ctx, d), ctx.unit)
    };
    let cols: M3 = std::array::from_fn(|i| std::array::from_fn(|j| matrix.m[i][j]));
    match socket {
        "scale" => vm(cols.map(vl), unit(d) / scale),
        "rotation" => camera::decompose_rotation(std::array::from_fn(|r| {
            std::array::from_fn(|c| vn(cols[c], Z)[r])
        }))
        .map(f32::to_degrees),
        _ => vm(matrix.point(Z), 1. / scale),
    }
}

pub(super) fn sound(ctx: &Ctx, node: &Node, socket: &str, f: FC, depth: i32) -> f32 {
    let Some(audio) = &ctx.scene.audio else {
        return 0.;
    };
    let pos = match socket {
        "bandvalue" => Some(fi(ctx, node, "Band", f, depth)),
        "wave" if has_link(ctx, node.id, "WavePos") => Some(fi(ctx, node, "WavePos", f, depth)),
        _ => None,
    };
    audio.get(socket, pos, fi(ctx, node, "Gain", f, depth))
}

pub(super) fn sample(ctx: &Ctx, node: &Node, f: FC, d: i32) -> [f32; 4] {
    let layer = ii(ctx, node, "Layer", f, d).clamp(0, 99) as u64;
    let Some(tex) = ctx.scene.layers.get(&layer) else {
        return [0.; 4];
    };
    let uv = if has_link(ctx, node.id, "Vector") {
        let p = vi(ctx, node, "Vector", f, d);
        [p[0], p[1]]
    } else {
        match node.str("CoordMode", "UV").as_str() {
            "XY" => [f.p[0] + 0.5, 0.5 - f.p[1]],
            "XZ" => [f.p[0] + 0.5, f.p[2] + 0.5],
            _ => f.uv,
        }
    };
    let repeat = node
        .str("ExtendMode", "Clamp")
        .eq_ignore_ascii_case("Repeat");
    let scale = fi(ctx, node, "Scale", f, d).max(0.001);
    let coord = |v: f32, key: &str, size: u32| {
        let x = v * scale + fi(ctx, node, key, f, d);
        let u = if repeat {
            x - x.floor()
        } else {
            x.clamp(0., 1.)
        };
        (u * (size - 1) as f32).min((size - 1) as f32)
    };
    let x = coord(uv[0], "OffsetX", tex.width());
    let y = coord(uv[1], "OffsetY", tex.height());
    let row = |j: u32, k: usize| {
        fl(
            tex[(x as u32, j)][k] as f32,
            tex[(x.ceil() as u32, j)][k] as f32,
            x.fract(),
        )
    };
    std::array::from_fn(|k| fl(row(y as u32, k), row(y.ceil() as u32, k), y.fract()) / 255.)
}

pub(super) fn follow(ctx: &mut Ctx, node: &Node, f: FC) -> Geo {
    let g = input_geo(ctx, node.id, "Geometry");
    let points = g.pts.len() >= 2;
    let n = if points { g.pts.len() } else { g.vs.len() };
    if n < 2 {
        return g;
    }
    let p = |i: usize| {
        if points {
            g.pts[i % n].p
        } else {
            g.vs[i % n].p
        }
    };
    let looping = bi(ctx, node, "Loop", f, 0);
    let progress = fi(ctx, node, "Progress", f, 0);
    let segments = if looping { n } else { n - 1 };
    let len = |i| vdist(p(i), p(i + 1));
    let total = (0..segments).map(len).sum::<f32>();
    let mut at = total
        * if looping {
            progress - progress.floor()
        } else {
            progress.clamp(0., 1.)
        };
    let mut i = 0;
    while i + 1 < segments && at > len(i) {
        at -= len(i);
        i += 1;
    }
    let t = (at / len(i).max(1e-6)).clamp(0., 1.);
    let eye = va(vl3(p(i), p(i + 1), t), vi(ctx, node, "Offset", f, 0));
    let fallback = vn(vs(p(i + 1), p(i)), [0., 0., 1.]);
    let tangent = vn(
        vl3(
            vn(vs(p(i + 1), p(i.saturating_sub(1))), fallback),
            vn(vs(p(i + 2), p(i)), fallback),
            t,
        ),
        fallback,
    );
    let dir = match node.str("LookMode", "Tangent").as_str() {
        "Target" => vn(vs(vi(ctx, node, "Target", f, 0), eye), tangent),
        "Origin" => vn(vneg(eye), tangent),
        _ => tangent,
    };
    ctx.paths.insert(node.id, (eye, dir));
    if bi(ctx, node, "Enable", f, 0) {
        let world = ctx.world;
        let forward = vn(world.normal(dir), [0., 0., -1.]);
        let mut up = vn(world.normal([0., 1., 0.]), [0., 1., 0.]);
        if vd(forward, up).abs() > 0.99 {
            up = world.normal([0., 0., 1.]);
        }
        let right = vn(vc(forward, up), [1., 0., 0.]);
        let (s, c) = (fi(ctx, node, "Roll", f, 0) * DEG).sin_cos();
        let right = va(vm(right, c), vm(vc(forward, right), s));
        ctx.scene.follow.set(Some(camera::CameraView {
            view: [right, vc(right, forward), vneg(forward)],
            eye: world.point(vm(eye, ctx.unit)),
            focal: 1000.,
        }));
    }
    g
}
