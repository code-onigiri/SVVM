use super::*;

fn point(x: f32, y: f32) -> V3 {
    [x, y, 0.]
}
fn fc_at(mut f: FC, p: V3, i: usize) -> FC {
    f.p = p;
    f.idx = i as i32;
    f
}
fn planar_geo(ctx: &Ctx) -> Geo {
    Geo {
        mats: default_mat(&ctx.input),
        ..Default::default()
    }
}
fn add_loop(g: &mut Geo, pts: &[V3]) -> Vec<u32> {
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    pts.iter()
        .map(|&p| {
            addv(
                g,
                p,
                [
                    (p[0] - lo[0]) / (hi[0] - lo[0]).max(1e-8),
                    (p[1] - lo[1]) / (hi[1] - lo[1]).max(1e-8),
                ],
                UZ,
            )
        })
        .collect()
}
// Ordered convex or radial outlines need only a linear fan, including concave stars.
fn fan(g: &mut Geo, pts: &[V3]) {
    let ids = add_loop(g, pts);
    let center = addv(g, Z, [0.5, 0.5], UZ);
    for i in 0..ids.len() {
        pusht(g, center, ids[i], ids[(i + 1) % ids.len()], 0, false)
    }
}
fn polygon(g: &mut Geo, pts: &[V3]) {
    if pts.len() < 3 {
        return;
    }
    let area: f32 = pts
        .iter()
        .zip(pts.iter().cycle().skip(1))
        .take(pts.len())
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    if area.abs() < 1e-10 {
        return;
    }
    let ids = add_loop(g, pts);
    let mut ring: Vec<usize> = (0..pts.len()).collect();
    let mut budget = PROX_BUDGET;
    if area < 0. {
        ring.reverse();
    }
    while ring.len() > 3 {
        let mut ear = None;
        for i in 0..ring.len() {
            let (a, b, c) = (
                ring[(i + ring.len() - 1) % ring.len()],
                ring[i],
                ring[(i + 1) % ring.len()],
            );
            let cross = (pts[b][0] - pts[a][0]) * (pts[c][1] - pts[a][1])
                - (pts[b][1] - pts[a][1]) * (pts[c][0] - pts[a][0]);
            if cross <= 1e-8 {
                continue;
            }
            let Some(left) = budget.checked_sub(ring.len()) else {
                return;
            };
            budget = left;
            let inside = ring
                .iter()
                .copied()
                .filter(|&p| p != a && p != b && p != c)
                .any(|p| {
                    let e0 = (pts[b][0] - pts[a][0]) * (pts[p][1] - pts[a][1])
                        - (pts[b][1] - pts[a][1]) * (pts[p][0] - pts[a][0]);
                    let e1 = (pts[c][0] - pts[b][0]) * (pts[p][1] - pts[b][1])
                        - (pts[c][1] - pts[b][1]) * (pts[p][0] - pts[b][0]);
                    let e2 = (pts[a][0] - pts[c][0]) * (pts[p][1] - pts[c][1])
                        - (pts[a][1] - pts[c][1]) * (pts[p][0] - pts[c][0]);
                    e0 >= -1e-8 && e1 >= -1e-8 && e2 >= -1e-8
                });
            if !inside {
                ear = Some((i, a, b, c));
                break;
            }
        }
        let Some((i, a, b, c)) = ear else {
            return;
        };
        pusht(g, ids[a], ids[b], ids[c], 0, false);
        ring.remove(i);
    }
    pusht(g, ids[ring[0]], ids[ring[1]], ids[ring[2]], 0, false);
}
fn transform(g: &mut Geo, x: f32, y: f32, angle: f32, scale: f32) {
    let (s, c) = (angle * DEG).sin_cos();
    let convert = |[a, b, z]: V3| [(a * c - b * s) * scale + x, (a * s + b * c) * scale + y, z];
    for v in &mut g.vs {
        v.p = convert(v.p);
        let [a, b, z] = v.n;
        v.n = [a * c - b * s, a * s + b * c, z];
    }
    for p in &mut g.pts {
        p.p = convert(p.p);
    }
}
fn repeat(ctx: &Ctx, node: &Node, f: FC, radial: bool) -> Result<Geo, String> {
    let Some(input) = linked_geo(ctx, node.id, "Geometry") else {
        return Ok(Geo::default());
    };
    if input.fs.is_empty() {
        return Ok(Geo::default());
    }
    let count = ii(ctx, node, if radial { "Count" } else { "Columns" }, f, 0)
        .clamp(1, if radial { 512 } else { 64 });
    let rows = if radial {
        1
    } else {
        ii(ctx, node, "Rows", f, 0).clamp(1, 64)
    };
    let copies = (count * rows) as usize;
    if copies * input.fs.len() > MAX_FACES || copies * input.vs.len() > MAX_VERTS {
        return Err("Planar replicator exceeds mesh limits".into());
    }
    let mut out = Geo {
        mats: input.mats.clone(),
        vs: Vec::with_capacity(copies * input.vs.len()),
        fs: Vec::with_capacity(copies * input.fs.len()),
        ..Default::default()
    };
    for j in 0..rows {
        for i in 0..count {
            let field = fc_at(f, point(i as f32, j as f32), (j * count + i) as usize);
            let get = |k| fi(ctx, node, k, field, 0);
            let (x, y, angle) = if radial {
                let a = 360. * i as f32 / count as f32 + get("Angle");
                let (s, c) = (a * DEG).sin_cos();
                let r = get("Radius");
                (r * c, r * s, a + get("Spin"))
            } else {
                (
                    (i as f32 - (count - 1) as f32 * 0.5) * get("StepX"),
                    ((rows - 1) as f32 * 0.5 - j as f32) * get("StepY"),
                    0.,
                )
            };
            let scale = get("Scale");
            if scale.abs() < 1e-6 {
                continue;
            }
            append_mesh(
                &mut out,
                input,
                Some(Xf::new(
                    [scale, scale, 1.],
                    [0., 0., angle],
                    [x, y, 0.],
                    false,
                )),
                true,
            )?;
        }
    }
    Ok(out)
}

pub(super) fn geometry(ctx: &mut Ctx, node: &Node, f: FC, d: i32) -> Result<Geo, String> {
    let mut g = planar_geo(ctx);
    match node.kind {
        700 => {
            let (w, h) = (
                fi(ctx, node, "Width", f, d).abs().clamp(0.001, 10000.),
                fi(ctx, node, "Height", f, d).abs().clamp(0.001, 10000.),
            );
            let sides = ii(ctx, node, "Sides", f, d).clamp(3, 256) as usize;
            let inner = fi(ctx, node, "Inner", f, d).clamp(0., 1.);
            let shape = node.str("Shape", "Ellipse");
            let star = shape.eq_ignore_ascii_case("Star");
            let polygon_mode = shape.eq_ignore_ascii_case("Polygon");
            let n = if star || polygon_mode {
                sides * if star { 2 } else { 1 }
            } else {
                sides.max(24)
            };
            let outer: Vec<V3> = (0..n)
                .map(|i| {
                    let a = TAU * i as f32 / n as f32;
                    let r = if star && i % 2 == 1 { inner } else { 1. };
                    point(w * 0.5 * r * a.cos(), h * 0.5 * r * a.sin())
                })
                .collect();
            if star || n > 8 {
                fan(&mut g, &outer)
            } else {
                polygon(&mut g, &outer)
            }
        }
        701 => {
            let (w, h) = (
                fi(ctx, node, "Width", f, d).abs().clamp(0.001, 10000.),
                fi(ctx, node, "Height", f, d).abs().clamp(0.001, 10000.),
            );
            let r = fi(ctx, node, "Corner", f, d).clamp(0., w.min(h) * 0.5);
            let pts = if r == 0. {
                vec![
                    point(-w / 2., -h / 2.),
                    point(w / 2., -h / 2.),
                    point(w / 2., h / 2.),
                    point(-w / 2., h / 2.),
                ]
            } else {
                let mut p = Vec::with_capacity(32);
                for (cx, cy, start) in [
                    (w / 2. - r, -h / 2. + r, -90.),
                    (w / 2. - r, h / 2. - r, 0.),
                    (-w / 2. + r, h / 2. - r, 90.),
                    (-w / 2. + r, -h / 2. + r, 180.),
                ] {
                    for k in 0..8 {
                        let a = (start + k as f32 * 90. / 7.) * DEG;
                        p.push(point(cx + r * a.cos(), cy + r * a.sin()));
                    }
                }
                p
            };
            if r == 0. {
                polygon(&mut g, &pts)
            } else {
                fan(&mut g, &pts)
            }
        }
        708 => {
            // The caption texture is centered. Keep each cell's UVs fixed while
            // evaluating its transform and alpha in the character's field context.
            let mat = &g.mats[0];
            let Some((count, advance)) = mat.extra.text_cells else {
                return Err("文字分割にはテキストを選択してください".into());
            };
            if count > 4096 {
                return Err("文字分割は4096文字までです".into());
            }
            let aspect = mat.extra.plane_aspect;
            let pitch = fi(ctx, node, "Pitch", f, d);
            let step = if pitch > 0. {
                pitch / mat.params[4][0].max(1.)
            } else {
                advance
            };
            let left = 0.5 - count as f32 * step * 0.5;
            for i in 0..count {
                let u = left + i as f32 * step;
                let center = (u + step * 0.5 - 0.5) * aspect;
                let field = fc_at(f, point(center, 0.), i);
                let get = |key| fi(ctx, node, key, field, d);
                let alpha = get("Opacity").clamp(0., 1.);
                let scale = get("Scale");
                if alpha == 0. || scale.abs() < 1e-6 {
                    continue;
                }
                let (sin, cos) = (get("Angle") * DEG).sin_cos();
                let x = center + get("X");
                let y = get("Y");
                let [a, b, c, d] = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]].map(|[s, t]| {
                    let dx = (s - 0.5) * step * aspect * scale;
                    let dy = (0.5 - t) * scale;
                    let id = addv(
                        &mut g,
                        point(x + cos * dx - sin * dy, y + sin * dx + cos * dy),
                        [u + s * step, t],
                        UZ,
                    );
                    g.vs[id as usize].c[3] = alpha;
                    id
                });
                pushq(&mut g, a, b, c, d, 0, false);
            }
        }
        702 => return repeat(ctx, node, f, true),
        703 => return repeat(ctx, node, f, false),
        704 => {
            g = input_geo(ctx, node.id, "Geometry");
            let x = fi(ctx, node, "X", f, d);
            let y = fi(ctx, node, "Y", f, d);
            let a = fi(ctx, node, "Angle", f, d);
            let s = fi(ctx, node, "Scale", f, d);
            transform(&mut g, x, y, a, s);
        }
        705 => {
            let raw = node.str("Points", "[[-0.5,0],[0,0.5],[0.5,0]]");
            let pts: Vec<[f32; 2]> =
                serde_json::from_str(&raw).map_err(|e| format!("Planar path Points: {e}"))?;
            if pts.len() > MAX_POINTS {
                return Err("Planar path exceeds point limit".into());
            }
            let points: Vec<V3> = pts.into_iter().map(|p| point(p[0], p[1])).collect();
            let closed = bi(ctx, node, "Closed", f, d);
            if closed {
                polygon(&mut g, &points);
                if g.fs.len() + 2 != points.len() {
                    return Err("閉じたパスを三角形に分割できません".into());
                }
            }
            let thick = fi(ctx, node, "Thickness", f, d).max(0.);
            if thick > 0. && points.len() > 1 {
                let n = points.len();
                let edges = if closed { n } else { n - 1 };
                for i in 0..edges {
                    let a = points[i];
                    let b = points[(i + 1) % n];
                    let dx = b[0] - a[0];
                    let dy = b[1] - a[1];
                    let len = (dx * dx + dy * dy).sqrt();
                    if len <= 1e-8 {
                        continue;
                    }
                    let ox = -dy / len * thick * 0.5;
                    let oy = dx / len * thick * 0.5;
                    let [a, b, c, d] = [
                        point(a[0] - ox, a[1] - oy),
                        point(b[0] - ox, b[1] - oy),
                        point(b[0] + ox, b[1] + oy),
                        point(a[0] + ox, a[1] + oy),
                    ]
                    .map(|p| addv(&mut g, p, [p[0] + 0.5, p[1] + 0.5], UZ));
                    pushq(&mut g, a, b, c, d, 0, false);
                }
            }
        }
        _ => {}
    }
    if g.fs.len() > MAX_FACES || g.vs.len() > MAX_VERTS {
        return Err("Planar geometry exceeds mesh limits".into());
    }
    Ok(g)
}

pub(super) fn time_wave(ctx: &Ctx, node: &Node, f: FC, depth: i32) -> f32 {
    let period = fi(ctx, node, "Period", f, depth).abs().max(1e-6);
    let delay = fi(ctx, node, "Delay", f, depth);
    let amplitude = fi(ctx, node, "Amplitude", f, depth);
    let offset = fi(ctx, node, "Offset", f, depth);
    offset + amplitude * (TAU * (f.t.seconds - delay) / period).sin()
}

pub(super) fn ease(ctx: &Ctx, node: &Node, f: FC, depth: i32) -> f32 {
    let progress = if has_link(ctx, node.id, "Progress") || node.p.contains_key("progress") {
        fi(ctx, node, "Progress", f, depth)
    } else {
        f.t.progress
    }
    .clamp(0., 1.);
    let controls = [
        fi(ctx, node, "X1", f, depth),
        fi(ctx, node, "Y1", f, depth),
        fi(ctx, node, "X2", f, depth),
        fi(ctx, node, "Y2", f, depth),
    ];
    let [a, b, c, d] = controls;
    let value =
        svvm_core::animation::InterpolationMode::Bezier([a.clamp(0., 1.), b, c.clamp(0., 1.), d])
            .value_at(progress);
    fl(
        fi(ctx, node, "From", f, depth),
        fi(ctx, node, "To", f, depth),
        value,
    )
}
