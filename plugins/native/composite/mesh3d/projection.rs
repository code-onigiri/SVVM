//! Convert flat media-plane draws into native geometry for Iyahon D3D video
//! effects: cube, sphere, and alpha-shaped extrusion.
//!
//! Coordinates follow the mesh3d convention: local X right, Y up, Z toward the
//! viewer. Plane draws use a unit quad in X/Y, with world width/height (and any
//! horizontal/vertical flip) carried in `params[1][0..2]`. UV Y increases down.
//! All geometry here stays normalized in X/Y and puts the world Z extent in
//! `params[1][2]`, so the existing model matrix, tint, opacity, and transforms
//! continue to apply unchanged.

use super::*;
use std::collections::{HashMap, VecDeque};

const MIN_GRID: usize = 16;
const MAX_GRID: usize = 96;
const MAX_LOOP_POINTS: usize = 2000;
const MAX_LOOPS: usize = 512;

#[derive(Clone, Copy)]
enum Projection {
    Cube,
    Sphere,
    Extrusion,
}

pub(super) fn apply(
    draws: &mut Vec<Draw>,
    kind: &str,
    effect: &Value,
    local: u64,
    duration: u64,
) -> Result<(), String> {
    let projection = parse_kind(kind)?;
    if !flag(effect.get("IsEnabled"), true) || draws.is_empty() {
        return Ok(());
    }

    let mut out = Vec::with_capacity(draws.len());
    for draw in draws.drain(..) {
        match projection {
            Projection::Cube => out.push(project_cube(draw, effect, local, duration)),
            Projection::Sphere => out.push(project_sphere(draw, effect, local, duration)),
            Projection::Extrusion => {
                out.extend(project_extrusion(draw, effect, local, duration));
            }
        }
    }
    *draws = out;
    Ok(())
}

fn parse_kind(kind: &str) -> Result<Projection, String> {
    let base = kind
        .trim()
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .rsplit('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "cubed3dvideoeffect" | "cubed3deffect" | "cube" => Ok(Projection::Cube),
        "sphered3dvideoeffect" | "sphered3deffect" | "sphere" => Ok(Projection::Sphere),
        "extrusiond3dvideoeffect" | "extrusiond3deffect" | "extrusion" => Ok(Projection::Extrusion),
        _ => Err(format!("Unsupported 3D projection effect: {kind}")),
    }
}

fn flag(value: Option<&Value>, default: bool) -> bool {
    match value {
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(text)) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" | "" => false,
            _ => default,
        },
        _ => default,
    }
}

fn side_is_solid(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Number(value)) => value
            .as_f64()
            .is_some_and(|v| v.is_finite() && v.round() as i64 == 2),
        Some(Value::String(text)) => {
            let text = text.trim().to_ascii_lowercase();
            if let Ok(number) = text.parse::<i64>() {
                number == 2
            } else {
                text.contains("solid") || text.contains("単色")
            }
        }
        _ => false,
    }
}

fn sample(effect: &Value, key: &str, default: f32, local: u64, duration: u64) -> f32 {
    super::primitive::value(effect, key, default, local, duration)
}

fn set_light(params: &mut [[f32; 4]; 5], light: f32) {
    let light = light.clamp(0.0, 1.0);
    params[2][3] = params[2][3].max(1.0 - light).clamp(0.0, 1.0);
}

fn safe_extent(value: f32) -> f32 {
    if value.abs() < 1e-4 { 1e-4 } else { value }
}

fn project_cube(mut draw: Draw, effect: &Value, local: u64, duration: u64) -> Draw {
    let depth =
        safe_extent(sample(effect, "DepthScale", 100.0, local, duration).clamp(0.0, 100_000.0));
    let light = sample(effect, "LightIntensity", 0.5, local, duration);

    // Upstream CubeFaces, converted from Y-down to mesh3d's Y-up. UVs stay
    // attached to the same corners, so v=0 is the top of each face.
    const FACES: [([f32; 3], [f32; 3], [f32; 3], [f32; 3], [f32; 3]); 6] = [
        (
            [-0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5],
            [-0.5, 0.5, -0.5],
            [0.5, 0.5, -0.5],
            [0.0, 0.0, -1.0],
        ),
        (
            [0.5, -0.5, 0.5],
            [-0.5, -0.5, 0.5],
            [0.5, 0.5, 0.5],
            [-0.5, 0.5, 0.5],
            [0.0, 0.0, 1.0],
        ),
        (
            [0.5, -0.5, -0.5],
            [0.5, -0.5, 0.5],
            [0.5, 0.5, -0.5],
            [0.5, 0.5, 0.5],
            [1.0, 0.0, 0.0],
        ),
        (
            [-0.5, -0.5, 0.5],
            [-0.5, -0.5, -0.5],
            [-0.5, 0.5, 0.5],
            [-0.5, 0.5, -0.5],
            [-1.0, 0.0, 0.0],
        ),
        (
            [-0.5, -0.5, 0.5],
            [0.5, -0.5, 0.5],
            [-0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5],
            [0.0, -1.0, 0.0],
        ),
        (
            [-0.5, 0.5, -0.5],
            [0.5, 0.5, -0.5],
            [-0.5, 0.5, 0.5],
            [0.5, 0.5, 0.5],
            [0.0, 1.0, 0.0],
        ),
    ];

    let mut mesh = Vec::with_capacity(36);
    let mut uv = Vec::with_capacity(36);
    for (v0, v1, v2, v3, n) in FACES {
        // Upstream is Y-down with Z facing the opposite way; negating Y and Z
        // keeps each face upright and puts the unmirrored front face at +Z.
        let corners = [
            ([v0[0], -v0[1], -v0[2]], [0.0, 0.0]),
            ([v1[0], -v1[1], -v1[2]], [1.0, 0.0]),
            ([v2[0], -v2[1], -v2[2]], [0.0, 1.0]),
            ([v3[0], -v3[1], -v3[2]], [1.0, 1.0]),
        ];
        let normal = [n[0], -n[1], -n[2]];
        for [a, b, c] in [[0, 1, 2], [1, 3, 2]] {
            for i in [a, b, c] {
                let (p, t) = corners[i];
                mesh.push([
                    p[0], p[1], p[2], normal[0], normal[1], normal[2], 1.0, 1.0, 1.0, 1.0,
                ]);
                uv.push(t);
            }
        }
    }

    draw.mesh = Arc::new(mesh);
    draw.uv = Arc::new(uv);
    draw.params[1][2] = depth;
    set_light(&mut draw.params, light);
    draw
}

fn project_sphere(mut draw: Draw, effect: &Value, local: u64, duration: u64) -> Draw {
    let depth_scale = sample(effect, "DepthScale", 1.0, local, duration).clamp(0.0, 10.0);
    let light = sample(effect, "LightIntensity", 0.5, local, duration);
    let width = draw.params[1][0].abs();
    let height = draw.params[1][1].abs();
    let depth = safe_extent(width.min(height) * depth_scale);

    const STACKS: usize = 24;
    const SLICES: usize = 32;
    let mut mesh = Vec::with_capacity(STACKS * SLICES * 6);
    let mut uv = Vec::with_capacity(STACKS * SLICES * 6);

    let point = |stack: usize, slice: usize| -> ([f32; 3], [f32; 3], [f32; 2]) {
        let phi = std::f32::consts::PI * stack as f32 / STACKS as f32;
        let y = phi.cos() * 0.5;
        let r = phi.sin() * 0.5;
        let theta = std::f32::consts::TAU * slice as f32 / SLICES as f32;
        let x = r * theta.cos();
        let z = r * theta.sin();
        let len = (x * x + y * y + z * z).sqrt();
        let normal = if len > 1e-9 {
            [x / len, y / len, z / len]
        } else {
            [0.0, 1.0, 0.0]
        };
        (
            [x, y, z],
            normal,
            [slice as f32 / SLICES as f32, stack as f32 / STACKS as f32],
        )
    };

    let push =
        |mesh: &mut Vec<[f32; 10]>, uv: &mut Vec<[f32; 2]>, v: ([f32; 3], [f32; 3], [f32; 2])| {
            let (p, n, t) = v;
            mesh.push([p[0], p[1], p[2], n[0], n[1], n[2], 1.0, 1.0, 1.0, 1.0]);
            uv.push(t);
        };

    for stack in 0..STACKS {
        for slice in 0..SLICES {
            let a = point(stack, slice);
            let b = point(stack + 1, slice);
            let c = point(stack + 1, slice + 1);
            let d = point(stack, slice + 1);
            push(&mut mesh, &mut uv, a);
            push(&mut mesh, &mut uv, b);
            push(&mut mesh, &mut uv, c);
            push(&mut mesh, &mut uv, a);
            push(&mut mesh, &mut uv, c);
            push(&mut mesh, &mut uv, d);
        }
    }

    draw.mesh = Arc::new(mesh);
    draw.uv = Arc::new(uv);
    draw.params[1][2] = depth;
    set_light(&mut draw.params, light);
    draw
}

fn project_extrusion(base: Draw, effect: &Value, local: u64, duration: u64) -> Vec<Draw> {
    let thickness =
        safe_extent(sample(effect, "Thickness", 100.0, local, duration).clamp(0.0, 10_000.0));
    let light = sample(effect, "LightIntensity", 0.5, local, duration);
    let threshold = sample(effect, "AlphaThreshold", 0.99, local, duration).clamp(0.001, 1.0);
    let fill_alpha = flag(effect.get("FillAlpha"), true);
    let solid_side = side_is_solid(effect.get("SideType"));
    let attenuation = (sample(effect, "Attenuation", 0.0, local, duration).clamp(0.0, 100.0)
        / 100.0)
        .clamp(0.0, 1.0);
    let side_color = effect.get("SideColor").map(super::tint).unwrap_or([1.0; 4]);

    let original = base.texture.clone();
    let (loops, grid_w, grid_h) = if let Some(texture) = original.as_ref() {
        let (grid_w, grid_h) = grid_size(texture.width(), texture.height());
        let alpha = sample_alpha_grid(texture, grid_w, grid_h);
        let loops = extract_contours(&alpha, grid_w, grid_h, threshold);
        (loops, grid_w, grid_h)
    } else {
        (
            vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]],
            MIN_GRID,
            MIN_GRID,
        )
    };

    let all_opaque = original
        .as_ref()
        .is_some_and(|texture| texture.pixels().all(|pixel| pixel[3] == 255));
    let cap_texture = original.as_ref().map(|texture| {
        if all_opaque {
            texture.clone()
        } else {
            threshold_texture(texture, threshold, fill_alpha)
        }
    });
    let side_texture = if solid_side {
        None
    } else {
        original.as_ref().map(|texture| {
            if all_opaque {
                texture.clone()
            } else {
                opaque_texture(texture)
            }
        })
    };

    let mut params = base.params;
    params[1][2] = thickness;
    set_light(&mut params, light);
    let unlit = params[2][3];

    let (cap_mesh, cap_uv) = build_caps();
    let cap = Draw {
        mesh: Arc::new(cap_mesh),
        uv: Arc::new(cap_uv),
        texture: cap_texture,
        material: base.material,
        params,
        ..base.clone()
    };

    let (side_mesh, side_uv) = build_sides(
        &loops,
        grid_w,
        grid_h,
        solid_side,
        side_color,
        attenuation,
        unlit,
    );
    if side_mesh.is_empty() {
        return vec![cap];
    }

    let side = Draw {
        mesh: Arc::new(side_mesh),
        uv: Arc::new(side_uv),
        texture: side_texture,
        material: base.material,
        params,
        ..base
    };
    vec![cap, side]
}

fn build_caps() -> (Vec<[f32; 10]>, Vec<[f32; 2]>) {
    const QUAD: [([f32; 2], [f32; 2]); 6] = [
        ([-0.5, 0.5], [0.0, 0.0]),
        ([-0.5, -0.5], [0.0, 1.0]),
        ([0.5, 0.5], [1.0, 0.0]),
        ([0.5, 0.5], [1.0, 0.0]),
        ([-0.5, -0.5], [0.0, 1.0]),
        ([0.5, -0.5], [1.0, 1.0]),
    ];
    let mut mesh = Vec::with_capacity(12);
    let mut uv = Vec::with_capacity(12);
    for z in [0.5f32, -0.5] {
        let normal = [0.0, 0.0, if z > 0.0 { 1.0 } else { -1.0 }];
        for (p, t) in QUAD {
            mesh.push([
                p[0], p[1], z, normal[0], normal[1], normal[2], 1.0, 1.0, 1.0, 1.0,
            ]);
            uv.push(t);
        }
    }
    (mesh, uv)
}

fn build_sides(
    loops: &[Vec<[f32; 2]>],
    grid_w: usize,
    grid_h: usize,
    solid_side: bool,
    side_color: [f32; 4],
    attenuation: f32,
    unlit: f32,
) -> (Vec<[f32; 10]>, Vec<[f32; 2]>) {
    let nudge = [
        1.5 / grid_w.max(MIN_GRID) as f32,
        1.5 / grid_h.max(MIN_GRID) as f32,
    ];
    let fade_strength = if unlit >= 1.0 { 0.0 } else { attenuation };
    let mut mesh = Vec::new();
    let mut uv = Vec::new();

    for loop_points in loops {
        let count = loop_points.len();
        if count < 3 {
            continue;
        }
        let mut seg_uv_normals = Vec::with_capacity(count);
        for i in 0..count {
            let a = loop_points[i];
            let b = loop_points[(i + 1) % count];
            let d = [b[0] - a[0], b[1] - a[1]];
            let len_sq = d[0] * d[0] + d[1] * d[1];
            seg_uv_normals.push(if len_sq > 1e-12 {
                [d[1] / len_sq.sqrt(), -d[0] / len_sq.sqrt()]
            } else {
                [1.0, 0.0]
            });
        }

        let mut vertex_normals = Vec::with_capacity(count);
        let mut sharp = Vec::with_capacity(count);
        for i in 0..count {
            let prev = seg_uv_normals[(i + count - 1) % count];
            let next = seg_uv_normals[i];
            let dot = prev[0] * next[0] + prev[1] * next[1];
            if dot >= 0.65 {
                let sum = [prev[0] + next[0], prev[1] + next[1]];
                let len_sq = sum[0] * sum[0] + sum[1] * sum[1];
                vertex_normals.push(if len_sq > 1e-12 {
                    [sum[0] / len_sq.sqrt(), sum[1] / len_sq.sqrt()]
                } else {
                    next
                });
                sharp.push(false);
            } else {
                vertex_normals.push(next);
                sharp.push(true);
            }
        }

        for i in 0..count {
            let j = (i + 1) % count;
            let pa = loop_points[i];
            let pb = loop_points[j];
            let du = pb[0] - pa[0];
            let dv = pb[1] - pa[1];
            let edge_len_sq = du * du + dv * dv;
            if edge_len_sq < 1e-12 {
                continue;
            }
            let start_normal = if sharp[i] {
                seg_uv_normals[i]
            } else {
                vertex_normals[i]
            };
            let end_normal = if sharp[j] {
                seg_uv_normals[i]
            } else {
                vertex_normals[j]
            };
            let uv_a = [
                (pa[0] - start_normal[0] * nudge[0]).clamp(0.0, 1.0),
                (pa[1] - start_normal[1] * nudge[1]).clamp(0.0, 1.0),
            ];
            let uv_b = [
                (pb[0] - end_normal[0] * nudge[0]).clamp(0.0, 1.0),
                (pb[1] - end_normal[1] * nudge[1]).clamp(0.0, 1.0),
            ];
            let normal_raw = [dv, du, 0.0];
            let n_len_sq = normal_raw[0] * normal_raw[0] + normal_raw[1] * normal_raw[1];
            let normal = if n_len_sq > 1e-12 {
                let inv = 1.0 / n_len_sq.sqrt();
                [normal_raw[0] * inv, normal_raw[1] * inv, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            };

            let front_color = if solid_side {
                side_color
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            let back_fade = 1.0 - fade_strength;
            let back_color = if solid_side {
                side_color
            } else {
                [back_fade, back_fade, back_fade, 1.0]
            };
            let a = [pa[0] - 0.5, 0.5 - pa[1], 0.5];
            let b = [pb[0] - 0.5, 0.5 - pb[1], 0.5];
            let c = [pb[0] - 0.5, 0.5 - pb[1], -0.5];
            let d = [pa[0] - 0.5, 0.5 - pa[1], -0.5];

            for (p, t, color) in [
                (a, uv_a, front_color),
                (b, uv_b, front_color),
                (c, uv_b, back_color),
                (a, uv_a, front_color),
                (c, uv_b, back_color),
                (d, uv_a, back_color),
            ] {
                mesh.push([
                    p[0], p[1], p[2], normal[0], normal[1], normal[2], color[0], color[1],
                    color[2], color[3],
                ]);
                uv.push(t);
            }
        }
    }
    (mesh, uv)
}

fn grid_size(width: u32, height: u32) -> (usize, usize) {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    if w >= h {
        let gw = w.clamp(MIN_GRID, MAX_GRID);
        let gh = ((gw as f32 * h as f32 / w as f32).round() as usize).clamp(MIN_GRID, MAX_GRID);
        (gw, gh)
    } else {
        let gh = h.clamp(MIN_GRID, MAX_GRID);
        let gw = ((gh as f32 * w as f32 / h as f32).round() as usize).clamp(MIN_GRID, MAX_GRID);
        (gw, gh)
    }
}

fn sample_alpha(image: &image::RgbaImage, u: f32, v: f32) -> f32 {
    let w = image.width() as f32;
    let h = image.height() as f32;
    let x = (u * w - 0.5).clamp(0.0, w - 1.0);
    let y = (v * h - 0.5).clamp(0.0, h - 1.0);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(image.width() - 1);
    let y1 = (y0 + 1).min(image.height() - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let alpha = |px: u32, py: u32| image.get_pixel(px, py)[3] as f32 / 255.0;
    let top = alpha(x0, y0) * (1.0 - fx) + alpha(x1, y0) * fx;
    let bottom = alpha(x0, y1) * (1.0 - fx) + alpha(x1, y1) * fx;
    top * (1.0 - fy) + bottom * fy
}

fn sample_alpha_grid(image: &image::RgbaImage, grid_w: usize, grid_h: usize) -> Vec<f32> {
    let mut alpha = vec![0.0f32; grid_w * grid_h];
    for gy in 0..grid_h {
        let v = (gy as f32 + 0.5) / grid_h as f32;
        for gx in 0..grid_w {
            let u = (gx as f32 + 0.5) / grid_w as f32;
            alpha[gy * grid_w + gx] = sample_alpha(image, u, v);
        }
    }
    alpha
}

fn threshold_texture(
    source: &Arc<image::RgbaImage>,
    threshold: f32,
    fill: bool,
) -> Arc<image::RgbaImage> {
    let target = |alpha: u8| -> u8 {
        let inside = alpha as f32 / 255.0 >= threshold;
        if inside {
            if fill { 255 } else { alpha }
        } else {
            0
        }
    };
    if source.pixels().all(|pixel| target(pixel[3]) == pixel[3]) {
        return source.clone();
    }
    let mut out = (**source).clone();
    for pixel in out.pixels_mut() {
        pixel[3] = target(pixel[3]);
    }
    Arc::new(out)
}

fn opaque_texture(source: &Arc<image::RgbaImage>) -> Arc<image::RgbaImage> {
    if source.pixels().all(|pixel| pixel[3] == 255) {
        return source.clone();
    }
    let mut out = (**source).clone();
    for pixel in out.pixels_mut() {
        pixel[3] = 255;
    }
    Arc::new(out)
}

fn extract_contours(
    alpha: &[f32],
    grid_w: usize,
    grid_h: usize,
    threshold: f32,
) -> Vec<Vec<[f32; 2]>> {
    if grid_w == 0 || grid_h == 0 || alpha.len() < grid_w * grid_h {
        return Vec::new();
    }
    let threshold = threshold.clamp(0.01, 0.99);
    let inside_count = alpha.iter().filter(|&&value| value > threshold).count();
    if inside_count == 0 {
        return Vec::new();
    }
    if inside_count == grid_w * grid_h {
        return vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]];
    }

    let inv_w = 1.0 / grid_w as f32;
    let inv_h = 1.0 / grid_h as f32;
    let grid_point = |gx: f32, gy: f32| -> [f32; 2] {
        [
            ((gx + 0.5) * inv_w).clamp(0.0, 1.0),
            ((gy + 0.5) * inv_h).clamp(0.0, 1.0),
        ]
    };
    let cell = |x: i32, y: i32| -> f32 {
        if x < 0 || y < 0 || x >= grid_w as i32 || y >= grid_h as i32 {
            0.0
        } else {
            alpha[y as usize * grid_w + x as usize]
        }
    };
    let edge_frac = |a: f32, b: f32, t: f32| -> f32 {
        let denom = b - a;
        if denom.abs() < 1e-5 {
            0.5
        } else {
            ((t - a) / denom).clamp(0.02, 0.98)
        }
    };

    let mut segments: Vec<([f32; 2], [f32; 2])> = Vec::new();
    for cy in -1..grid_h as i32 {
        for cx in -1..grid_w as i32 {
            let a0 = cell(cx, cy);
            let a1 = cell(cx + 1, cy);
            let a2 = cell(cx + 1, cy + 1);
            let a3 = cell(cx, cy + 1);
            let mask = (if a0 > threshold { 1 } else { 0 })
                | (if a1 > threshold { 2 } else { 0 })
                | (if a2 > threshold { 4 } else { 0 })
                | (if a3 > threshold { 8 } else { 0 });
            if mask == 0 || mask == 15 {
                continue;
            }
            let e0 = || grid_point(cx as f32 + edge_frac(a0, a1, threshold), cy as f32);
            let e1 = || grid_point(cx as f32 + 1.0, cy as f32 + edge_frac(a1, a2, threshold));
            let e2 = || grid_point(cx as f32 + edge_frac(a3, a2, threshold), cy as f32 + 1.0);
            let e3 = || grid_point(cx as f32, cy as f32 + edge_frac(a0, a3, threshold));

            let mut emit =
                |p0: [f32; 2], p1: [f32; 2], ref_x: i32, ref_y: i32, ref_inside: bool| {
                    let d = [p1[0] - p0[0], p1[1] - p0[1]];
                    if d[0] * d[0] + d[1] * d[1] < 1e-12 {
                        return;
                    }
                    let mid = [(p0[0] + p1[0]) * 0.5, (p0[1] + p1[1]) * 0.5];
                    let corner = grid_point(ref_x as f32, ref_y as f32);
                    let out_hint = [d[1], -d[0]];
                    let dot =
                        (corner[0] - mid[0]) * out_hint[0] + (corner[1] - mid[1]) * out_hint[1];
                    let flip = if ref_inside { dot > 0.0 } else { dot < 0.0 };
                    if flip {
                        segments.push((p1, p0));
                    } else {
                        segments.push((p0, p1));
                    }
                };

            match mask {
                1 => emit(e0(), e3(), cx, cy, true),
                2 => emit(e1(), e0(), cx + 1, cy, true),
                3 => emit(e1(), e3(), cx, cy, true),
                4 => emit(e2(), e1(), cx + 1, cy + 1, true),
                5 => {
                    if 0.25 * (a0 + a1 + a2 + a3) > threshold {
                        emit(e0(), e1(), cx + 1, cy, false);
                        emit(e2(), e3(), cx, cy + 1, false);
                    } else {
                        emit(e0(), e3(), cx, cy, true);
                        emit(e2(), e1(), cx + 1, cy + 1, true);
                    }
                }
                6 => emit(e2(), e0(), cx + 1, cy, true),
                7 => emit(e2(), e3(), cx, cy + 1, false),
                8 => emit(e3(), e2(), cx, cy + 1, true),
                9 => emit(e0(), e2(), cx, cy, true),
                10 => {
                    if 0.25 * (a0 + a1 + a2 + a3) > threshold {
                        emit(e3(), e0(), cx, cy, false);
                        emit(e1(), e2(), cx + 1, cy + 1, false);
                    } else {
                        emit(e1(), e0(), cx + 1, cy, true);
                        emit(e3(), e2(), cx, cy + 1, true);
                    }
                }
                11 => emit(e1(), e2(), cx + 1, cy + 1, false),
                12 => emit(e3(), e1(), cx, cy + 1, true),
                13 => emit(e0(), e1(), cx + 1, cy, false),
                14 => emit(e3(), e0(), cx, cy, false),
                _ => {}
            }
        }
    }
    if segments.is_empty() {
        return Vec::new();
    }

    let raw_loops = chain_segments(&segments);
    if raw_loops.is_empty() {
        return raw_loops;
    }
    let max_dim = grid_w.max(grid_h) as f32;
    let mut tolerance = 0.30 / max_dim;
    let mut simplified = raw_loops;
    for _ in 0..8 {
        let next: Vec<Vec<[f32; 2]>> = simplified
            .iter()
            .filter_map(|loop_points| {
                let result = simplify_closed(loop_points, tolerance);
                (result.len() >= 3).then_some(result)
            })
            .collect();
        simplified = next;
        let total: usize = simplified.iter().map(Vec::len).sum();
        if total <= MAX_LOOP_POINTS {
            break;
        }
        tolerance *= 1.7;
    }

    let mut bounded = Vec::new();
    let mut points = 0usize;
    for mut loop_points in simplified {
        if bounded.len() >= MAX_LOOPS {
            break;
        }
        if loop_points.len() > MAX_LOOP_POINTS {
            let step = loop_points.len() as f32 / MAX_LOOP_POINTS as f32;
            loop_points = (0..MAX_LOOP_POINTS)
                .map(|i| loop_points[(i as f32 * step) as usize])
                .collect();
        }
        if points + loop_points.len() > MAX_LOOP_POINTS && !bounded.is_empty() {
            break;
        }
        points += loop_points.len();
        bounded.push(loop_points);
    }
    bounded
}

fn chain_segments(segments: &[([f32; 2], [f32; 2])]) -> Vec<Vec<[f32; 2]>> {
    let key = |p: [f32; 2]| -> u64 {
        let ix = (p[0] * 65536.0).round() as i64;
        let iy = (p[1] * 65536.0).round() as i64;
        ((ix as u64) << 32) ^ (iy as u32 as u64)
    };
    let mut starts: HashMap<u64, VecDeque<usize>> = HashMap::new();
    for (i, segment) in segments.iter().enumerate() {
        starts.entry(key(segment.0)).or_default().push_back(i);
    }
    let mut used = vec![false; segments.len()];
    let mut loops = Vec::new();
    for i in 0..segments.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut loop_points = vec![segments[i].0];
        let mut current = segments[i].1;
        let start_key = key(segments[i].0);
        let mut safety = segments.len() + 4;
        while safety > 0 {
            if key(current) == start_key && loop_points.len() >= 3 {
                break;
            }
            loop_points.push(current);
            let mut next = None;
            if let Some(bucket) = starts.get_mut(&key(current)) {
                while let Some(candidate) = bucket.pop_front() {
                    if !used[candidate] {
                        next = Some(candidate);
                        break;
                    }
                }
            }
            let Some(next) = next else {
                break;
            };
            used[next] = true;
            current = segments[next].1;
            safety -= 1;
        }
        if loop_points.len() >= 3 {
            loops.push(loop_points);
        }
    }
    loops
}

fn simplify_closed(loop_points: &[[f32; 2]], tolerance: f32) -> Vec<[f32; 2]> {
    let n = loop_points.len();
    if n <= 4 {
        return loop_points.to_vec();
    }
    let p0 = loop_points[0];
    let mut best = 0usize;
    let mut best_d2 = -1.0f32;
    for (i, p) in loop_points.iter().enumerate().skip(1) {
        let dx = p[0] - p0[0];
        let dy = p[1] - p0[1];
        let d2 = dx * dx + dy * dy;
        if d2 > best_d2 {
            best_d2 = d2;
            best = i;
        }
    }
    let mut arc1 = Vec::with_capacity(best + 1);
    arc1.extend_from_slice(&loop_points[..=best]);
    let mut arc2 = Vec::with_capacity(n - best + 1);
    arc2.extend_from_slice(&loop_points[best..]);
    arc2.push(loop_points[0]);
    let simp1 = douglas_peucker(&arc1, tolerance);
    let simp2 = douglas_peucker(&arc2, tolerance);
    let mut result = Vec::with_capacity(simp1.len() + simp2.len());
    if simp1.len() > 1 {
        result.extend_from_slice(&simp1[..simp1.len() - 1]);
    }
    if simp2.len() > 1 {
        result.extend_from_slice(&simp2[..simp2.len() - 1]);
    }
    if result.len() < 3 {
        loop_points.to_vec()
    } else {
        result
    }
}

fn douglas_peucker(points: &[[f32; 2]], tolerance: f32) -> Vec<[f32; 2]> {
    let count = points.len();
    if count <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; count];
    keep[0] = true;
    keep[count - 1] = true;
    let tolerance_sq = tolerance * tolerance;
    let mut stack = vec![(0usize, count - 1)];
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let a = points[start];
        let b = points[end];
        let ab = [b[0] - a[0], b[1] - a[1]];
        let ab_len_sq = ab[0] * ab[0] + ab[1] * ab[1];
        let mut max_index = None;
        let mut max_dist_sq = -1.0f32;
        for (i, p) in points.iter().enumerate().take(end).skip(start + 1) {
            let d2 = if ab_len_sq < 1e-12 {
                let dx = p[0] - a[0];
                let dy = p[1] - a[1];
                dx * dx + dy * dy
            } else {
                let t = ((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / ab_len_sq;
                let proj = [a[0] + ab[0] * t, a[1] + ab[1] * t];
                let dx = p[0] - proj[0];
                let dy = p[1] - proj[1];
                dx * dx + dy * dy
            };
            if d2 > max_dist_sq {
                max_dist_sq = d2;
                max_index = Some(i);
            }
        }
        if let Some(index) = max_index {
            if max_dist_sq > tolerance_sq {
                keep[index] = true;
                stack.push((start, index));
                stack.push((index, end));
            }
        }
    }
    points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| keep[i].then_some(*p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(
        width: u32,
        height: u32,
        pixel: impl Fn(u32, u32) -> [u8; 4],
    ) -> Arc<image::RgbaImage> {
        let mut image = image::RgbaImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                image.put_pixel(x, y, image::Rgba(pixel(x, y)));
            }
        }
        Arc::new(image)
    }

    fn plane(width: f32, height: f32, texture: Option<Arc<image::RgbaImage>>) -> Draw {
        let quad: Vec<[f32; 10]> = [
            [-0.5, 0.5],
            [-0.5, -0.5],
            [0.5, 0.5],
            [0.5, 0.5],
            [-0.5, -0.5],
            [0.5, -0.5],
        ]
        .into_iter()
        .map(|[x, y]| [x, y, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0])
        .collect();
        let uv: Vec<[f32; 2]> = [
            [0.0, 0.0],
            [0.0, 1.0],
            [1.0, 0.0],
            [1.0, 0.0],
            [0.0, 1.0],
            [1.0, 1.0],
        ]
        .to_vec();
        Draw {
            mesh: Arc::new(quad),
            uv: Arc::new(uv),
            texture,
            material: [0.0; 4],
            params: [
                [10.0, 20.0, 30.0, 1000.0],
                [width, height, 1.0, 0.8],
                [0.0, 0.0, 0.0, 0.0],
                [1.0, 1.0, 1.0, 1.0],
                [640.0, 360.0, 0.0, 0.0],
            ],
            ..Default::default()
        }
    }

    fn approx(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn cube_builds_upright_faces_and_animates_depth() {
        let texture = texture(2, 2, |_, _| [255, 255, 255, 255]);
        let mut draws = vec![plane(-120.0, 80.0, Some(texture.clone()))];
        let effect = serde_json::json!({
            "DepthScale": {"AnimationType": "直線移動", "Values": [{"Value": 100.0}, {"Value": 300.0}]},
            "LightIntensity": {"AnimationType": "なし", "Values": [{"Value": 0.25}], "Span": 0}
        });
        apply(&mut draws, "CubeD3DVideoEffect", &effect, 15, 30).unwrap();
        assert_eq!(draws.len(), 1);
        let draw = &draws[0];
        approx(draw.params[1][2], 200.0);
        assert_eq!(draw.params[1][0], -120.0);
        approx(draw.params[2][3], 0.75);
        assert!(Arc::ptr_eq(draw.texture.as_ref().unwrap(), &texture));
        assert_eq!(draw.mesh.len(), 36);
        assert_eq!(draw.mesh.len(), draw.uv.len());

        let front_top_left = draw
            .mesh
            .iter()
            .zip(draw.uv.iter())
            .find(|(v, uv)| {
                approx_uv(uv, [0.0, 0.0]) && v[2] > 0.0 && v[3] == 0.0 && v[4] == 0.0 && v[5] == 1.0
            })
            .expect("front top-left corner");
        approx(front_top_left.0[0], -0.5);
        approx(front_top_left.0[1], 0.5);
        approx(front_top_left.0[2], 0.5);

        let front_bottom_left = draw
            .mesh
            .iter()
            .zip(draw.uv.iter())
            .find(|(v, uv)| approx_uv(uv, [0.0, 1.0]) && v[2] > 0.0)
            .expect("front bottom-left corner");
        approx(front_bottom_left.0[1], -0.5);
        assert!(draw.mesh.iter().any(|v| v[5] == -1.0));
        assert!(draw.mesh.iter().any(|v| v[3] == 1.0));
    }

    fn approx_uv(a: &[f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn sphere_uses_plane_dimensions_and_is_bounded() {
        let mut draws = vec![plane(200.0, -100.0, None)];
        let effect = serde_json::json!({"DepthScale": 1.5, "LightIntensity": 0.0});
        apply(&mut draws, "SphereD3DVideoEffect", &effect, 0, 30).unwrap();
        let draw = &draws[0];
        approx(draw.params[1][2], 150.0);
        approx(draw.params[2][3], 1.0);
        assert_eq!(draw.mesh.len(), 24 * 32 * 6);
        assert_eq!(draw.mesh.len(), draw.uv.len());
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for v in draw.mesh.iter() {
            for i in 0..3 {
                min[i] = min[i].min(v[i]);
                max[i] = max[i].max(v[i]);
            }
        }
        for i in 0..3 {
            approx(min[i], -0.5);
            approx(max[i], 0.5);
        }
        let top = draw
            .mesh
            .iter()
            .zip(draw.uv.iter())
            .find(|(_, uv)| approx_uv(uv, [0.0, 0.0]))
            .expect("sphere top");
        approx(top.0[1], 0.5);
        assert!(top.0[4] > 0.99);
        assert!(draw.mesh.iter().all(|v| {
            let n = [v[3], v[4], v[5]];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            (len - 1.0).abs() < 1e-4
        }));
    }

    #[test]
    fn extrusion_opaque_box_supports_solid_side_and_animation() {
        let texture = texture(4, 4, |_, _| [255, 0, 0, 255]);
        let mut draws = vec![plane(200.0, 100.0, Some(texture.clone()))];
        let effect = serde_json::json!({
            "Thickness": {"AnimationType": "直線移動", "Values": [{"Value": 100.0}, {"Value": 300.0}]},
            "SideType": 2,
            "SideColor": "#80FF0000",
            "Attenuation": 100.0,
            "FillAlpha": true,
            "AlphaThreshold": 0.5,
            "LightIntensity": 0.5
        });
        apply(&mut draws, "ExtrusionD3DVideoEffect", &effect, 15, 30).unwrap();
        assert_eq!(draws.len(), 2);
        let cap = &draws[0];
        let side = &draws[1];
        approx(cap.params[1][2], 200.0);
        approx(side.params[1][2], 200.0);
        assert_eq!(cap.mesh.len(), 12);
        assert_eq!(side.mesh.len(), 24);
        assert!(cap.texture.is_some());
        assert!(side.texture.is_none());
        assert!(Arc::ptr_eq(cap.texture.as_ref().unwrap(), &texture));
        for v in side.mesh.iter() {
            approx(v[6], 1.0);
            approx(v[7], 0.0);
            approx(v[8], 0.0);
            approx(v[9], 128.0 / 255.0);
        }
        let zs: Vec<f32> = side.mesh.iter().map(|v| v[2]).collect();
        assert!(zs.contains(&0.5) && zs.contains(&-0.5));
        assert!(side.mesh.iter().any(|v| v[3] > 0.99));
        assert!(side.mesh.iter().any(|v| v[3] < -0.99));
    }

    #[test]
    fn extrusion_image_side_thresholds_alpha_and_fades_depth() {
        let texture = texture(8, 8, |x, _| {
            if x < 4 {
                [0, 0, 0, 0]
            } else {
                [200, 100, 50, 128]
            }
        });
        let mut draws = vec![plane(160.0, 80.0, Some(texture.clone()))];
        let effect = serde_json::json!({
            "Thickness": 40.0,
            "SideType": 1,
            "Attenuation": 100.0,
            "FillAlpha": true,
            "AlphaThreshold": 0.4,
            "LightIntensity": 1.0
        });
        apply(&mut draws, "ExtrusionD3DVideoEffect", &effect, 0, 30).unwrap();
        assert_eq!(draws.len(), 2);
        let cap = &draws[0];
        let side = &draws[1];
        let cap_texture = cap.texture.as_ref().unwrap();
        assert_eq!(cap_texture.get_pixel(0, 0)[3], 0);
        assert_eq!(cap_texture.get_pixel(7, 7)[3], 255);
        assert_eq!(cap_texture.get_pixel(7, 7)[0], 200);
        let side_texture = side.texture.as_ref().unwrap();
        assert_eq!(side_texture.get_pixel(0, 0)[3], 255);
        assert!(side.mesh.len() >= 6);
        assert!(side.mesh.len() < 2000);
        let min_x = side.mesh.iter().map(|v| v[0]).fold(f32::MAX, f32::min);
        assert!(
            min_x > -0.2,
            "transparent left half should not have a side wall"
        );
        for v in side.mesh.iter() {
            if v[2] > 0.0 {
                approx(v[6], 1.0);
                approx(v[7], 1.0);
                approx(v[8], 1.0);
                approx(v[9], 1.0);
            } else {
                approx(v[6], 0.0);
                approx(v[7], 0.0);
                approx(v[8], 0.0);
                approx(v[9], 1.0);
            }
        }
        for uv in side.uv.iter() {
            assert!((0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]));
        }

        let mut keep_alpha = vec![plane(160.0, 80.0, Some(texture.clone()))];
        apply(
            &mut keep_alpha,
            "ExtrusionD3DVideoEffect",
            &serde_json::json!({"FillAlpha": false, "AlphaThreshold": 0.4}),
            0,
            30,
        )
        .unwrap();
        let kept = keep_alpha[0].texture.as_ref().unwrap();
        assert_eq!(kept.get_pixel(7, 7)[3], 128);
        assert_eq!(kept.get_pixel(0, 0)[3], 0);
    }

    #[test]
    fn extrusion_without_texture_still_makes_a_box() {
        let mut draws = vec![plane(100.0, 100.0, None)];
        apply(
            &mut draws,
            "ExtrusionD3DVideoEffect",
            &serde_json::json!({"Thickness": 30.0}),
            0,
            30,
        )
        .unwrap();
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[0].mesh.len(), 12);
        assert_eq!(draws[1].mesh.len(), 24);
        assert!(draws[0].texture.is_none());
        assert!(draws[1].texture.is_none());
    }

    #[test]
    fn noisy_alpha_keeps_triangulation_bounded_and_deterministic() {
        let texture = texture(256, 256, |x, y| {
            if (x / 2 + y / 2) % 2 == 0 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        let effect = serde_json::json!({"Thickness": 20.0, "AlphaThreshold": 0.5});
        let mut first = vec![plane(512.0, 512.0, Some(texture.clone()))];
        apply(&mut first, "ExtrusionD3DVideoEffect", &effect, 0, 30).unwrap();
        let total: usize = first.iter().map(|d| d.mesh.len()).sum();
        assert!(total > 0);
        assert!(total <= MAX_LOOP_POINTS * 6 + 12);
        let mut second = vec![plane(512.0, 512.0, Some(texture))];
        apply(&mut second, "ExtrusionD3DVideoEffect", &effect, 0, 30).unwrap();
        let lengths: Vec<usize> = second.iter().map(|d| d.mesh.len()).collect();
        assert_eq!(
            first.iter().map(|d| d.mesh.len()).collect::<Vec<_>>(),
            lengths
        );
    }

    #[test]
    fn disabled_unknown_and_threshold_one_edges() {
        let mut draws = vec![plane(100.0, 100.0, None)];
        assert!(apply(&mut draws, "NotAnEffect", &serde_json::json!({}), 0, 30).is_err());
        apply(
            &mut draws,
            "CubeD3DVideoEffect",
            &serde_json::json!({"IsEnabled": false}),
            0,
            30,
        )
        .unwrap();
        assert_eq!(draws[0].mesh.len(), 6);

        let mut empty = Vec::new();
        apply(
            &mut empty,
            "SphereD3DVideoEffect",
            &serde_json::json!({}),
            0,
            30,
        )
        .unwrap();
        assert!(empty.is_empty());

        let texture = texture(2, 2, |_, _| [255, 255, 255, 128]);
        let mut draws = vec![plane(100.0, 100.0, Some(texture))];
        apply(
            &mut draws,
            "ExtrusionD3DVideoEffect",
            &serde_json::json!({"AlphaThreshold": 1.0}),
            0,
            30,
        )
        .unwrap();
        assert_eq!(draws.len(), 1);
        assert!(
            draws[0]
                .texture
                .as_ref()
                .unwrap()
                .pixels()
                .all(|pixel| pixel[3] == 0)
        );
    }
}
