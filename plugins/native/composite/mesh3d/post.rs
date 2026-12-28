//! Native WGPU depth-based post effects for Iyahon D3D effects.
//!
//! The main mesh3d pass leaves premultiplied RGBA in an `Rgba8Unorm` color
//! target and camera-space depth in a `Depth32Float` target. This module runs
//! fullscreen passes over those textures (never reading them back to the CPU),
//! writing the result into ping-pong scratch targets and copying the final
//! image into the color texture through `COPY_DST`.

use super::primitive;
use super::tint;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Weak};
use wgpu::util::DeviceExt;

const POST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const FOCAL: f32 = 1000.0;
const UNIFORM_BYTES: usize = 256;
const HULL_UNIFORM_BYTES: usize = 256;
const UNIFORM_SLOTS: usize = 16;
const HULL_ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4];
const HULL_SMOOTH_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![3 => Float32x3];

const MODE_OUTLINE_MASK: f32 = 0.0;
const MODE_BLUR_H: f32 = 1.0;
const MODE_BLUR_V: f32 = 2.0;
const MODE_OUTLINE_COMPOSITE: f32 = 3.0;
const MODE_DOF: f32 = 4.0;
const MODE_FOG: f32 = 5.0;

// Light direction toward the light for the default directional light in gpu.rs.
const LIGHT_TOWARD: [f32; 3] = [-0.4, 0.6, 0.7];
const SUN_FALLBACK_UV: [f32; 2] = [0.5, 0.25];

const HULL_SHADER: &str = r#"
struct HullParams {
    model: mat4x4<f32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    color: vec4<f32>,
    params: vec4<f32>,
    view: vec4<f32>,
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: HullParams;

struct In {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) welded: vec3<f32>,
};

struct Out {
    @builtin(position) pos: vec4<f32>,
};

fn project(world: vec3<f32>) -> vec4<f32> {
    let focal = max(u.view.x, 1.0);
    let w = focal - world.z;
    return vec4<f32>(world.xy * (2.0 * focal) / u.view.yz, w - 1.0, w);
}

@vertex
fn hull_vs(v: In) -> Out {
    var raw = v.normal;
    if (u.params.w > 0.5 && dot(v.welded, v.welded) > 1e-8) {
        raw = v.welded;
    }
    if (dot(raw, raw) <= 1e-8) {
        raw = select(vec3<f32>(0.0, 1.0, 0.0), v.pos, dot(v.pos, v.pos) > 1e-8);
    }
    let n = normalize(raw);
    let world_pos = (u.model * vec4<f32>(v.pos, 1.0)).xyz;
    var world_n = u.n0.xyz * n.x + u.n1.xyz * n.y + u.n2.xyz * n.z;
    let nl = dot(world_n, world_n);
    world_n = select(vec3<f32>(0.0, 1.0, 0.0), world_n / sqrt(max(nl, 1e-20)), nl > 1e-10);
    let thickness = max(u.params.x, 0.0);
    var clip = project(world_pos);
    if (u.params.y > 0.5) {
        clip = project(world_pos + world_n * thickness);
    } else {
        let clip_n = project(world_pos + world_n * 0.5);
        let w0 = max(abs(clip.w), 1e-4);
        let w1 = max(abs(clip_n.w), 1e-4);
        let ndc_dir = clip_n.xy / w1 - clip.xy / w0;
        let half = vec2<f32>(u.view.w, u.viewport.x) * 0.5;
        let px_dir = ndc_dir * half;
        let px_len_sq = dot(px_dir, px_dir);
        if (px_len_sq > 1e-10 && clip.w > 0.0) {
            let dir = px_dir / sqrt(px_len_sq);
            let ndc_offset = (dir / half) * thickness;
            clip = vec4<f32>(clip.xy + ndc_offset * clip.w, clip.z, clip.w);
        }
    }
    // Matches the upstream inverted-hull depth offset scale for projected clip space.
    clip.z += u.params.z * 0.1 * clip.w;
    var o: Out;
    o.pos = clip;
    return o;
}

@fragment
fn hull_fs() -> @location(0) vec4<f32> {
    let a = clamp(u.color.a, 0.0, 1.0);
    if (a <= 0.004) {
        discard;
    }
    return vec4<f32>(u.color.rgb * a, a);
}
"#;

const SHADER: &str = r#"
struct Params {
    dims: vec4<f32>,
    settings: vec4<f32>,
    color: vec4<f32>,
    p0: vec4<f32>,
    p1: vec4<f32>,
    p2: vec4<f32>,
    p3: vec4<f32>,
    fog_color: vec4<f32>,
    fog_range: vec4<f32>,
    fog_extra: vec4<f32>,
    fog_ray: vec4<f32>,
    god_color: vec4<f32>,
    god_params: vec4<f32>,
    vol_noise: vec4<f32>,
    light: vec4<f32>,
    blur: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var aux_tex: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var src_samp: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let xy = corners[i];
    return vec4<f32>(xy, 0.0, 1.0);
}

fn clamp_px(p: vec2<i32>) -> vec2<i32> {
    let mx = max(i32(u.dims.x) - 1, 0);
    let my = max(i32(u.dims.y) - 1, 0);
    return vec2<i32>(min(max(p.x, 0), mx), min(max(p.y, 0), my));
}

fn depth_px(p: vec2<i32>) -> f32 {
    return textureLoad(depth_tex, clamp_px(p), 0);
}

fn depth_uv(uv: vec2<f32>) -> f32 {
    let c = clamp(uv, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
    return depth_px(vec2<i32>(floor(c * u.dims.xy)));
}

fn src_px(p: vec2<i32>) -> vec4<f32> {
    return textureLoad(src_tex, clamp_px(p), 0);
}

fn aux_px(p: vec2<i32>) -> vec4<f32> {
    return textureLoad(aux_tex, clamp_px(p), 0);
}

fn geom_mask(p: vec2<i32>) -> f32 {
    return aux_px(p).a;
}

fn sample_mask(uv: vec2<f32>) -> f32 {
    let c = clamp(uv, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
    let p = vec2<i32>(floor(c * u.dims.xy));
    return geom_mask(p);
}

fn linear_depth(d: f32) -> f32 {
    if (d >= 0.999999) {
        return 100000.0;
    }
    // mesh3d projects with clip.z = w - 1, clip.w = w (WebGPU NDC z 0..1),
    // so depth = 1 - 1/w and w = 1 / (1 - depth) is the distance in pixels.
    return min(1.0 / max(1.0 - d, 1e-6), 100000.0);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    let lo = x * 12.92;
    let hi = 1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, x <= vec3<f32>(0.0031308));
}

fn ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn outline_thickness_px(px: vec2<i32>, center: f32) -> f32 {
    let thickness = max(u.p0.x, 0.0);
    if (u.p2.x < 0.5 || thickness <= 0.01) {
        return thickness;
    }
    // Inverted-hull thickness is in world units. Find a nearby silhouette
    // pixel's depth and project the world thickness to screen pixels.
    var depth = linear_depth(depth_px(px));
    if (center <= 0.5) {
        var found = false;
        for (var r = 1; r <= 16; r = r + 1) {
            let radius = f32(r);
            for (var i = 0; i < 8; i = i + 1) {
                let angle = f32(i) * 0.78539816;
                let off = vec2<f32>(cos(angle), sin(angle)) * radius;
                let q = px + vec2<i32>(i32(round(off.x)), i32(round(off.y)));
                if (geom_mask(q) > 0.5) {
                    depth = linear_depth(depth_px(q));
                    found = true;
                    break;
                }
            }
            if (found) {
                break;
            }
        }
    }
    return clamp(thickness * 1000.0 / max(depth, 1.0), 0.0, 128.0);
}

fn outline_mask(px: vec2<i32>) -> f32 {
    let uv = (vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(0.5, 0.5)) * u.dims.zw;
    let center = geom_mask(px);
    let thickness = outline_thickness_px(px, center);
    if (thickness <= 0.01) {
        return center;
    }
    let quality = min(max(i32(round(u.p0.z)), 8), 64);
    var best = center;
    let edge_lo = max(thickness - 0.5, 0.0);
    let edge_hi = thickness + 0.5;
    if (thickness <= 2.5) {
        // Exact small-radius dilation, matching the upstream DilateSmall pass.
        let r = min(max(i32(ceil(thickness)), 1), 4);
        for (var dy = -r; dy <= r; dy = dy + 1) {
            for (var dx = -r; dx <= r; dx = dx + 1) {
                if (dx == 0 && dy == 0) {
                    continue;
                }
                let q = px + vec2<i32>(dx, dy);
                if (q.x < 0 || q.y < 0 || q.x >= i32(u.dims.x) || q.y >= i32(u.dims.y)) {
                    continue;
                }
                let dist = sqrt(f32(dx * dx + dy * dy));
                let weight = 1.0 - smoothstep(edge_lo, edge_hi, dist);
                if (weight <= 0.001) {
                    continue;
                }
                best = max(best, geom_mask(q) * weight);
            }
        }
    } else {
        let rings = min(max(i32(ceil(thickness)), 3), 16);
        for (var ring = 1; ring <= rings; ring = ring + 1) {
            let radius = thickness * (f32(ring) / f32(rings));
            let weight = 1.0 - smoothstep(edge_lo, edge_hi, radius);
            if (weight <= 0.001) {
                continue;
            }
            for (var i = 0; i < quality; i = i + 1) {
                let angle = (f32(i) + 0.5) * 6.2831853 / f32(quality);
                let dir = vec2<f32>(cos(angle), sin(angle));
                let suv = uv + dir * radius * u.dims.zw;
                let m = sample_mask(suv);
                best = max(best, m * weight);
            }
        }
    }
    return clamp(best, 0.0, 1.0);
}

fn blur_pass(px: vec2<i32>) -> vec4<f32> {
    let uv = (vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(0.5, 0.5)) * u.dims.zw;
    let inv_two = u.blur.z;
    let radius = min(max(i32(round(u.blur.w)), 1), 125);
    let dir = vec2<f32>(u.blur.x, u.blur.y) * u.dims.zw;
    var sum = textureSampleLevel(src_tex, src_samp, uv, 0.0).r;
    var wsum = 1.0;
    for (var i = 1; i <= radius; i = i + 2) {
        let fi1 = f32(i);
        let w1 = exp(-(fi1 * fi1) * inv_two);
        let fi2 = fi1 + 1.0;
        let w2 = select(exp(-(fi2 * fi2) * inv_two), 0.0, i + 1 <= radius);
        let wpair = w1 + w2;
        if (wpair <= 1e-6) {
            break;
        }
        let off = (fi1 * w1 + fi2 * w2) / wpair;
        let d = dir * off;
        let uv_a = clamp(uv + d, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
        let uv_b = clamp(uv - d, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
        let a = textureSampleLevel(src_tex, src_samp, uv_a, 0.0).r;
        let b = textureSampleLevel(src_tex, src_samp, uv_b, 0.0).r;
        sum = sum + (a + b) * wpair;
        wsum = wsum + 2.0 * wpair;
    }
    let v = clamp(sum / max(wsum, 1e-5), 0.0, 1.0);
    return vec4<f32>(v, v, v, 1.0);
}

fn outline_composite(px: vec2<i32>) -> vec4<f32> {
    let base = aux_px(px);
    let center = geom_mask(px);
    let outline_alpha = clamp(textureLoad(src_tex, clamp_px(px), 0).r, 0.0, 1.0);
    let rim = clamp(outline_alpha * (1.0 - center), 0.0, 1.0);
    let outline_only = u.p0.w > 0.5;
    var under = base;
    if (outline_only) {
        under = base * (1.0 - center);
    }
    let out_alpha = clamp(rim * u.color.a, 0.0, 1.0);
    if (out_alpha <= 0.002) {
        return under;
    }
    let rgb = u.color.rgb * out_alpha + under.rgb * (1.0 - out_alpha);
    let alpha = out_alpha + under.a * (1.0 - out_alpha);
    return vec4<f32>(rgb, alpha);
}

fn blur_amount(depth: f32) -> f32 {
    let focus = u.p1.x;
    let aperture = u.p1.y;
    let range = u.p1.z;
    let near_boundary = focus - range * 0.5;
    let far_boundary = focus + range * 0.5;
    var blur = 0.0;
    if (depth < near_boundary) {
        blur = (near_boundary - depth) * (aperture * 0.001) * u.p1.w;
    } else if (depth > far_boundary) {
        blur = (depth - far_boundary) * (aperture * 0.001) * u.p2.x;
    }
    return min(max(blur, 0.0), max(u.p2.y, 0.0));
}

const POISSON: array<vec2<f32>, 16> = array<vec2<f32>, 16>(
    vec2<f32>(-0.94201624, -0.39906216),
    vec2<f32>(0.94558609, -0.76890725),
    vec2<f32>(-0.094184101, -0.9293887),
    vec2<f32>(0.34495938, 0.2938776),
    vec2<f32>(-0.91588581, 0.45771432),
    vec2<f32>(-0.81544232, -0.87912464),
    vec2<f32>(-0.38208752, 0.27476561),
    vec2<f32>(0.97484398, 0.7564837),
    vec2<f32>(0.44323325, -0.97511554),
    vec2<f32>(0.53742981, -0.4737342),
    vec2<f32>(-0.26496911, -0.41893023),
    vec2<f32>(0.79197514, 0.19090188),
    vec2<f32>(-0.2418884, 0.99706507),
    vec2<f32>(-0.81272995, 0.612513),
    vec2<f32>(0.71638662, 0.57612097),
    vec2<f32>(0.29012752, 0.72926164),
);

fn dof_pass(px: vec2<i32>) -> vec4<f32> {
    let uv = (vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(0.5, 0.5)) * u.dims.zw;
    let center = src_px(px);
    let d = depth_px(px);
    let center_depth = linear_depth(d);
    let center_blur = blur_amount(center_depth);
    if (center_blur < 0.1) {
        return center;
    }
    let pix = vec2<f32>(f32(px.x), f32(px.y));
    let angle = ign(pix) * 6.2831853;
    let s = sin(angle);
    let c = cos(angle);
    var acc = center;
    var wacc = 1.0;
    for (var i = 0; i < 16; i = i + 1) {
        let p = POISSON[i];
        let rot = vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
        let suv = uv + rot * center_blur * u.dims.zw;
        if (suv.x < 0.0 || suv.x > 1.0 || suv.y < 0.0 || suv.y > 1.0) {
            continue;
        }
        let scol = textureSampleLevel(src_tex, src_samp, suv, 0.0);
        let sdep = linear_depth(depth_uv(suv));
        let sblur = blur_amount(sdep);
        var w = select(clamp(center_blur, 0.0, 1.0), clamp(sblur, 0.0, 1.0), sdep < center_depth);
        if (scol.a < 0.001) {
            w = w * 0.25;
        }
        acc = acc + scol * w;
        wacc = wacc + w;
    }
    return acc / max(wacc, 1e-5);
}

fn hg_phase(cos_theta: f32, g: f32) -> f32 {
    let gc = clamp(g, -0.85, 0.92);
    let g2 = gc * gc;
    let denom = max(1.0 + g2 - 2.0 * gc * cos_theta, 0.015);
    return min((1.0 - g2) / (4.0 * 3.14159265 * denom * sqrt(denom)) * 4.0, 8.0);
}

fn hash31(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q = q + vec3<f32>(dot(q, q.yzx + vec3<f32>(33.33)));
    return fract((q.x + q.y) * q.z);
}

fn vnoise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let n000 = hash31(i + vec3<f32>(0.0, 0.0, 0.0));
    let n100 = hash31(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash31(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash31(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash31(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash31(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash31(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash31(i + vec3<f32>(1.0, 1.0, 1.0));
    let nx00 = mix(n000, n100, w.x);
    let nx10 = mix(n010, n110, w.x);
    let nx01 = mix(n001, n101, w.x);
    let nx11 = mix(n011, n111, w.x);
    let nxy0 = mix(nx00, nx10, w.y);
    let nxy1 = mix(nx01, nx11, w.y);
    return mix(nxy0, nxy1, w.z);
}

fn fbm3d(p: vec3<f32>) -> f32 {
    return vnoise(p) * 0.667 + vnoise(p * 2.07 + vec3<f32>(13.1, 7.7, 5.3)) * 0.333;
}

struct FogOut {
    scatter: vec3<f32>,
    trans: f32,
};

fn analytical_fog(world: vec3<f32>, dist: f32, is_bg: bool) -> FogOut {
    let density = u.fog_color.a;
    if (density <= 0.0001) {
        return FogOut(vec3<f32>(0.0), 1.0);
    }
    let start = u.fog_range.x;
    let end = max(u.fog_range.y, start + 50.0);
    let height_str = clamp(u.fog_range.z, 0.0, 1.0);
    let base_y = u.fog_range.w;
    let falloff = max(u.fog_extra.y, 30.0);
    let scatter_strength = max(u.fog_extra.z, 0.0);
    let aniso = u.fog_extra.w;
    let fog_mode = u.fog_extra.x;
    let cam = vec3<f32>(0.0, 0.0, 1000.0);
    let ray_dir = normalize(world - cam);
    let l_dir = normalize(u.light.xyz);
    let cos_theta = dot(ray_dir, l_dir);
    let hg = hg_phase(cos_theta, aniso);
    let dom_light = vec3<f32>(1.0, 0.95, 0.88);
    let in_scatter = u.fog_color.rgb
        + dom_light * u.fog_color.rgb * hg * scatter_strength * 0.35;
    let effective = select(dist, end, is_bg);
    if (fog_mode > 1.5) {
        let dist_factor = clamp((effective - start) / max(end - start, 1.0), 0.0, 1.0);
        let height_factor = exp(-max(0.0, base_y - world.y) / falloff);
        let amount = clamp(dist_factor * density * mix(1.0, height_factor * 1.4, height_str), 0.0, 1.0);
        return FogOut(in_scatter, 1.0 - amount);
    }
    let path_len = max(effective - start, 0.0);
    if (path_len <= 0.01) {
        return FogOut(vec3<f32>(0.0), 1.0);
    }
    let dist_range = max(end - start, 100.0);
    let sigma = (density * 3.2) / dist_range;
    let start_y = mix(0.0, world.y, clamp(start / max(effective, 1.0), 0.0, 1.0));
    let a0 = max(0.0, base_y - start_y) / falloff;
    let a1 = max(0.0, base_y - world.y) / falloff;
    let da = a1 - a0;
    let h_avg = select(
        clamp((exp(-a0) - exp(-a1)) / da, 0.0, 1.0),
        exp(-0.5 * (a0 + a1)),
        abs(da) < 1e-4,
    );
    let height_mul = mix(1.0, clamp(h_avg * 1.6, 0.05, 2.0), height_str);
    let optical = sigma * path_len * height_mul;
    return FogOut(in_scatter, exp(-optical));
}

fn volumetric_fog(uv: vec2<f32>, px: vec2<i32>, scene_dist: f32, is_bg: bool) -> FogOut {
    let density = u.fog_color.a;
    if (density <= 0.0001) {
        return FogOut(vec3<f32>(0.0), 1.0);
    }
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let slope = vec3<f32>(
        ndc.x * u.dims.x / 2000.0,
        ndc.y * u.dims.y / 2000.0,
        -1.0,
    );
    let ray_len = length(slope);
    let world_dir = slope / max(ray_len, 1e-6);
    let world_origin = vec3<f32>(0.0, 0.0, 1000.0);
    let max_dist = max(u.god_params.w, 100.0);
    let scene_ray_dist = select(min(scene_dist * ray_len, max_dist), max_dist, is_bg);
    let t_start = max(u.fog_range.x, 5.0);
    let t_end = scene_ray_dist;
    if (t_end <= t_start + 0.5) {
        return FogOut(vec3<f32>(0.0), 1.0);
    }
    let steps = min(max(i32(round(u.vol_noise.w)), 8), 64);
    let span = t_end - t_start;
    let step_size = span / f32(steps);
    let jitter = ign(vec2<f32>(f32(px.x), f32(px.y)));
    let fog_color = u.fog_color.rgb;
    let base_sigma = (density * 3.2) / max(u.fog_range.y - u.fog_range.x, 100.0);
    let height_strength = clamp(u.fog_range.z, 0.0, 1.0);
    let base_y = u.fog_range.w;
    let falloff = max(u.fog_extra.y, 30.0);
    let vol_intensity = max(u.god_params.z, 0.0);
    let aniso = u.fog_extra.w;
    let noise_str = clamp(u.vol_noise.x, 0.0, 1.0);
    let noise_scale = max(u.vol_noise.y, 10.0);
    let noise_off = u.vol_noise.z;
    let scatter_mul = max(u.fog_extra.z, 0.0);
    let ambient = fog_color * (0.28 + 0.55 * 0.3);
    let light_dir = normalize(u.light.xyz);
    let dom_light = vec3<f32>(1.0, 0.95, 0.88);
    var in_scatter = vec3<f32>(0.0);
    var trans = 1.0;
    for (var s = 0; s < steps; s = s + 1) {
        let t = t_start + (f32(s) + jitter) * step_size;
        let p = world_origin + world_dir * t;
        let above = max(0.0, base_y - p.y);
        let h_mul = exp(-above / falloff);
        var local_sigma = base_sigma * mix(1.0, h_mul * 1.6, height_strength);
        if (noise_str > 0.001) {
            let n3 = fbm3d(p / noise_scale + vec3<f32>(noise_off * 0.01, 0.0, noise_off * 0.006));
            local_sigma = local_sigma * mix(1.0, 0.2 + 1.6 * n3, noise_str);
        }
        if (local_sigma <= 1e-7) {
            continue;
        }
        var direct = vec3<f32>(0.0);
        if (scatter_mul > 0.001) {
            let hg = hg_phase(dot(world_dir, light_dir), aniso);
            let phase = mix(1.0, hg, clamp(scatter_mul, 0.0, 1.0));
            direct = dom_light * 0.45 * phase * fog_color;
        }
        let step_od = local_sigma * step_size;
        let step_trans = exp(-step_od);
        let total = ambient + direct * vol_intensity;
        in_scatter = in_scatter + trans * total * (1.0 - step_trans);
        trans = trans * step_trans;
        if (trans < 0.01) {
            trans = 0.0;
            break;
        }
    }
    return FogOut(in_scatter, trans);
}

fn god_rays(uv: vec2<f32>, px: vec2<i32>) -> vec3<f32> {
    let intensity = u.fog_ray.y;
    if (intensity <= 0.001) {
        return vec3<f32>(0.0);
    }
    let samples: i32 = 24;
    let sun = u.god_params.xy;
    let aspect = u.light.w;
    var delta = (uv - sun) * ((1.0 / f32(samples)) * u.fog_ray.w);
    let pix = vec2<f32>(f32(px.x), f32(px.y));
    var tc = uv - delta * ign(pix);
    var accum = vec3<f32>(0.0);
    var illum = 1.0;
    let decay = clamp(u.fog_ray.z, 0.75, 0.995);
    for (var i = 0; i < samples; i = i + 1) {
        tc = tc - delta;
        let clamped = clamp(tc, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
        let inb = select(0.0, 1.0, tc.x >= 0.0 && tc.x <= 1.0 && tc.y >= 0.0 && tc.y <= 1.0);
        let p = vec2<i32>(floor(clamped * u.dims.xy));
        let d = depth_px(p);
        if (d >= 0.99999) {
            let bg = src_px(p);
            let ray_col = u.god_color.rgb;
            var sky = ray_col;
            if (bg.a > 0.5) {
                let straight = clamp(bg.rgb / bg.a, vec3<f32>(0.0), vec3<f32>(1.0));
                sky = min(srgb_to_linear(straight), vec3<f32>(4.0, 4.0, 4.0)) * 0.65 + ray_col * 0.6;
            }
            let dd = (clamped - sun) * vec2<f32>(aspect, 1.0);
            let sun_disc = exp(-dot(dd, dd) * 4.5);
            accum = accum + sky * (0.25 + 1.25 * sun_disc) * inb * illum;
        }
        illum = illum * decay;
    }
    return (accum / f32(samples)) * intensity;
}

fn fog_pass(px: vec2<i32>) -> vec4<f32> {
    let uv = (vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(0.5, 0.5)) * u.dims.zw;
    let src = src_px(px);
    let d = depth_px(px);
    let fog_on = u.fog_color.a > 0.0001;
    let god_on = u.fog_ray.y > 0.001;
    if (!fog_on && !god_on) {
        return src;
    }
    let is_bg = src.a <= 0.0001 || d >= 0.99999;
    let god = god_rays(uv, px);
    let volumetric = u.fog_extra.x > 0.5 && u.fog_extra.x < 1.5;
    if (is_bg) {
        var premul = vec3<f32>(0.0);
        var alpha = clamp(src.a, 0.0, 1.0);
        if (alpha > 1e-4) {
            premul = srgb_to_linear(src.rgb / alpha) * alpha;
        }
        if (fog_on) {
            let bg_blend = clamp(u.fog_ray.x, 0.0, 1.0);
            if (bg_blend > 0.001) {
                if (volumetric) {
                    let f = volumetric_fog(uv, px, u.fog_range.y, true);
                    premul = premul * mix(1.0, f.trans, bg_blend) + f.scatter * bg_blend;
                    let vol_alpha = clamp((1.0 - f.trans) * bg_blend, 0.0, 1.0);
                    alpha = clamp(alpha + vol_alpha * (1.0 - alpha), 0.0, 1.0);
                } else {
                    let ndc_x = uv.x * 2.0 - 1.0;
                    let ndc_y = 1.0 - uv.y * 2.0;
                    let w = 25000.0;
                    let far_pos = vec3<f32>(
                        ndc_x * u.dims.x * w / 2000.0,
                        ndc_y * u.dims.y * w / 2000.0,
                        1000.0 - w,
                    );
                    let f = analytical_fog(far_pos, u.fog_range.y, true);
                    let amount = clamp((1.0 - f.trans) * bg_blend, 0.0, 1.0);
                    premul = premul * (1.0 - amount) + f.scatter * amount;
                    alpha = clamp(alpha + amount * (1.0 - alpha), 0.0, 1.0);
                }
            }
        }
        var final_premul = premul;
        var final_alpha = alpha;
        if (god_on) {
            let luma = dot(god, vec3<f32>(0.2126, 0.7152, 0.0722));
            let ray_alpha = clamp(luma / (1.0 + luma) * 1.4, 0.0, 1.0);
            if (alpha <= 1e-4) {
                final_premul = god;
                final_alpha = ray_alpha;
            } else {
                final_premul = premul + god;
                final_alpha = clamp(alpha + ray_alpha * (1.0 - alpha), 0.0, 1.0);
            }
        }
        if (final_alpha <= 1e-4) {
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
        let straight = linear_to_srgb(final_premul / max(final_alpha, 1e-4));
        return vec4<f32>(straight * final_alpha, final_alpha);
    }
    let straight_srgb = src.rgb / max(src.a, 1e-4);
    var straight = srgb_to_linear(straight_srgb);
    var changed = false;
    if (fog_on) {
        let w = linear_depth(d);
        if (volumetric) {
            let f = volumetric_fog(uv, px, w, false);
            straight = straight * f.trans + f.scatter;
            changed = true;
        } else {
            let ndc_x = uv.x * 2.0 - 1.0;
            let ndc_y = 1.0 - uv.y * 2.0;
            let world = vec3<f32>(
                ndc_x * u.dims.x * w / 2000.0,
                ndc_y * u.dims.y * w / 2000.0,
                1000.0 - w,
            );
            let f = analytical_fog(world, w, false);
            if (f.trans < 0.999999) {
                straight = straight * f.trans + f.scatter * (1.0 - f.trans);
                changed = true;
            }
        }
    }
    if (god_on) {
        straight = straight + god;
        changed = true;
    }
    if (!changed) {
        return src;
    }
    let out_srgb = linear_to_srgb(straight);
    return vec4<f32>(out_srgb * src.a, src.a);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(floor(pos.xy));
    let mode = i32(round(u.settings.x));
    if (mode == 0) {
        let m = outline_mask(px);
        return vec4<f32>(m, m, m, 1.0);
    }
    if (mode == 1 || mode == 2) {
        return blur_pass(px);
    }
    if (mode == 3) {
        return outline_composite(px);
    }
    if (mode == 4) {
        return dof_pass(px);
    }
    return fog_pass(px);
}
"#;

#[derive(Clone, Debug)]
struct Outline {
    color: [f32; 4],
    thickness: f32,
    blur: f32,
    quality: f32,
    outline_only: bool,
    mode: i32,
    world_space: bool,
    depth_bias: f32,
    smooth_normals: bool,
}

impl Outline {
    // Upstream Auto picks the inverted hull for 3D models unless blur is on,
    // in which case it switches to the screen-space silhouette pass.
    fn screen_space(&self) -> bool {
        match self.mode {
            1 => false,
            2 => true,
            _ => self.blur > 0.01,
        }
    }

    fn active(&self) -> bool {
        if self.outline_only {
            return true;
        }
        if self.color[3] <= 0.001 {
            return false;
        }
        if self.screen_space() {
            self.thickness + self.blur > 0.001
        } else {
            self.thickness > 0.001
        }
    }
}

#[derive(Clone, Debug)]
struct Dof {
    focus_distance: f32,
    aperture: f32,
    focus_range: f32,
    near_scale: f32,
    far_scale: f32,
    max_blur: f32,
}

impl Dof {
    fn active(&self) -> bool {
        self.max_blur > 0.001
            && self.aperture > 0.0001
            && (self.near_scale > 0.0 || self.far_scale > 0.0)
    }
}

#[derive(Clone, Debug)]
struct Atmosphere {
    fog_color: [f32; 3],
    density: f32,
    fog_start: f32,
    fog_end: f32,
    height_strength: f32,
    height_base_y: f32,
    fog_mode: u8,
    height_falloff: f32,
    fog_scattering: f32,
    fog_anisotropy: f32,
    bg_blend: f32,
    vol_intensity: f32,
    vol_max_distance: f32,
    vol_steps: f32,
    noise_strength: f32,
    noise_scale: f32,
    noise_offset: f32,
    god_intensity: f32,
    god_decay: f32,
    god_density: f32,
    god_color: [f32; 3],
}

impl Atmosphere {
    fn active(&self) -> bool {
        self.density > 0.0001 || self.god_intensity > 0.001
    }

    fn copy_fog(&mut self, other: &Atmosphere) {
        self.fog_color = other.fog_color;
        self.density = other.density;
        self.fog_start = other.fog_start;
        self.fog_end = other.fog_end;
        self.height_strength = other.height_strength;
        self.height_base_y = other.height_base_y;
        self.fog_mode = other.fog_mode;
        self.height_falloff = other.height_falloff;
        self.fog_scattering = other.fog_scattering;
        self.fog_anisotropy = other.fog_anisotropy;
        self.bg_blend = other.bg_blend;
        self.vol_intensity = other.vol_intensity;
        self.vol_max_distance = other.vol_max_distance;
        self.vol_steps = other.vol_steps;
        self.noise_strength = other.noise_strength;
        self.noise_scale = other.noise_scale;
        self.noise_offset = other.noise_offset;
    }

    fn copy_god(&mut self, other: &Atmosphere) {
        self.god_intensity = other.god_intensity;
        self.god_decay = other.god_decay;
        self.god_density = other.god_density;
        self.god_color = other.god_color;
    }
}

/// Post effect parameters gathered from the clips of one rendered group.
#[derive(Clone, Debug, Default)]
pub(super) struct Settings {
    outline: Option<Outline>,
    dof: Option<Dof>,
    atmosphere: Option<Atmosphere>,
    /// World-space direction toward the dominant scene light. `None` uses the
    /// default directional light from gpu.rs.
    pub(super) light: Option<[f32; 3]>,
}

impl Settings {
    pub(super) fn active(&self) -> bool {
        self.outline.as_ref().is_some_and(Outline::active)
            || self.dof.as_ref().is_some_and(Dof::active)
            || self.atmosphere.as_ref().is_some_and(Atmosphere::active)
    }

    /// Apply one YMM effect/shape parameter. `kind` may be a bare class name or
    /// a full `$type` string; unknown kinds are ignored so callers can feed
    /// every opaque effect of a clip.
    pub(super) fn apply(
        &mut self,
        kind: &str,
        effect: &Value,
        local: u64,
        duration: u64,
    ) -> Result<(), String> {
        let name = basename(kind);
        let known = [
            "D3DOutlineVideoEffect",
            "D3DDepthOfFieldVideoEffect",
            "D3DAtmosphereVideoEffect",
            "D3DEnvironmentShapePlugin",
            "D3DEnvironmentShapeParameter",
        ]
        .iter()
        .any(|k| name.eq_ignore_ascii_case(k));
        if !known {
            return Ok(());
        }
        let p = body(effect);
        if !p.is_object() {
            return Err(format!("{name}: expected an effect object"));
        }
        if !flag(p, "IsEnabled", true, local, duration) {
            match name.to_ascii_lowercase().as_str() {
                "d3doutlinevideoeffect" => self.outline = None,
                "d3ddepthoffieldvideoeffect" => self.dof = None,
                "d3datmospherevideoeffect" => self.atmosphere = None,
                _ => {}
            }
            return Ok(());
        }
        if name.eq_ignore_ascii_case("D3DOutlineVideoEffect") {
            self.outline = Some(outline_settings(p, local, duration)?);
        } else if name.eq_ignore_ascii_case("D3DDepthOfFieldVideoEffect") {
            self.dof = Some(dof_settings(p, local, duration)?);
        } else if name.eq_ignore_ascii_case("D3DAtmosphereVideoEffect") {
            self.atmosphere = Some(atmosphere_settings(p, true, false, local, duration)?);
        } else {
            let environment = true;
            if let Some(atmosphere) = environment_atmosphere(p, environment, local, duration)? {
                let enable_fog = flag(p, "EnableFog", false, local, duration);
                let enable_god = flag(p, "EnableGodRays", false, local, duration);
                if let Some(existing) = self.atmosphere.as_mut() {
                    if enable_fog {
                        existing.copy_fog(&atmosphere);
                    }
                    if enable_god {
                        existing.copy_god(&atmosphere);
                    }
                } else {
                    self.atmosphere = Some(atmosphere);
                }
            }
        }
        Ok(())
    }
}

fn basename(kind: &str) -> &str {
    let head = kind.split(',').next().unwrap_or(kind).trim();
    head.rsplit('.').next().unwrap_or(head).trim()
}

fn normalized(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-' | ' ' | '(' | ')' | '（' | '）'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn lookup<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let obj = value.as_object()?;
    if let Some(found) = obj.get(key).filter(|v| !v.is_null()) {
        return Some(found);
    }
    let target = normalized(key);
    obj.iter()
        .find(|(k, v)| !v.is_null() && normalized(k) == target)
        .map(|(_, v)| v)
}

fn body(effect: &Value) -> &Value {
    let Some(obj) = effect.as_object() else {
        return effect;
    };
    const MARKERS: &[&str] = &[
        "Mode",
        "Thickness",
        "Color",
        "FocusDistance",
        "Aperture",
        "EnableFog",
        "FogDensity",
        "EnableGodRays",
        "OverrideEnvironmentMap",
        "IsEnabled",
    ];
    if MARKERS.iter().any(|key| lookup(effect, key).is_some()) {
        return effect;
    }
    for key in [
        "EffectParameter",
        "ShapeParameter",
        "parameters",
        "params",
        "value",
    ] {
        if let Some(inner) = obj.get(key)
            && inner.is_object()
        {
            return inner;
        }
    }
    effect
}

fn sampled(raw: &Value, frame: u64, duration: u64) -> Value {
    let Some(obj) = raw.as_object() else {
        return raw.clone();
    };
    let Some(values) = obj.get("Values").and_then(Value::as_array) else {
        return raw.clone();
    };
    if values.is_empty() {
        return Value::Null;
    }
    let first = values[0].get("Value").cloned().unwrap_or(Value::Null);
    let mode = obj.get("AnimationType");
    let none = match mode {
        None => true,
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::String(s)) => s == "なし",
        _ => false,
    };
    if none || values.len() == 1 {
        return first;
    }
    let explicit = values.iter().all(|v| v.get("Frame").is_some());
    let ticks: Vec<f64> = if explicit {
        values
            .iter()
            .map(|v| v.get("Frame").and_then(Value::as_f64).unwrap_or(f64::NAN))
            .collect()
    } else if values.len() == 2 {
        vec![0.0, duration as f64]
    } else {
        return first;
    };
    if ticks.iter().any(|t| !t.is_finite()) || ticks.windows(2).any(|w| w[1] <= w[0]) {
        return first;
    }
    let frame_f = frame as f64;
    if frame_f >= *ticks.last().unwrap() {
        return values
            .last()
            .and_then(|v| v.get("Value"))
            .cloned()
            .unwrap_or(Value::Null);
    }
    let index = ticks
        .partition_point(|tick| *tick <= frame_f)
        .saturating_sub(1);
    values[index].get("Value").cloned().unwrap_or(Value::Null)
}

fn number(p: &Value, key: &str, default: f32, local: u64, duration: u64) -> Result<f32, String> {
    let value = primitive::value(p, key, default, local, duration);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("{key}: non-finite value"))
    }
}

fn as_bool(value: &Value, default: bool) -> bool {
    match value {
        Value::Bool(v) => *v,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" | "" => false,
            _ => default,
        },
        _ => default,
    }
}

fn flag(p: &Value, key: &str, default: bool, local: u64, duration: u64) -> bool {
    let Some(raw) = lookup(p, key) else {
        return default;
    };
    let value = sampled(raw, local, duration);
    as_bool(&value, default)
}

fn color(p: &Value, key: &str, default: [f32; 4], local: u64, duration: u64) -> [f32; 4] {
    let Some(raw) = lookup(p, key) else {
        return default;
    };
    let value = sampled(raw, local, duration);
    match value {
        Value::String(_) => {
            let c = tint(&value);
            if c.iter().all(|v| v.is_finite()) {
                c
            } else {
                default
            }
        }
        Value::Number(n) => match n.as_f64().filter(|v| v.is_finite()) {
            Some(v) => {
                let [a, r, g, b] = (v.round() as u32).to_be_bytes();
                [
                    r as f32 / 255.0,
                    g as f32 / 255.0,
                    b as f32 / 255.0,
                    a as f32 / 255.0,
                ]
            }
            None => default,
        },
        _ => default,
    }
}

fn enum_number(value: &Value, names: &[&str], default: i32) -> i32 {
    match value {
        Value::Number(n) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v.round() as i32)
            .unwrap_or(default),
        Value::String(s) => {
            let text = s.trim();
            if let Ok(n) = text.parse::<i32>() {
                return n;
            }
            let norm = normalized(text);
            names
                .iter()
                .position(|name| normalized(name) == norm)
                .map(|i| i as i32)
                .unwrap_or(default)
        }
        Value::Bool(v) => i32::from(*v),
        _ => default,
    }
}

fn outline_mode(p: &Value, local: u64, duration: u64) -> i32 {
    let Some(raw) = lookup(p, "Mode") else {
        return 0;
    };
    let value = sampled(raw, local, duration);
    if let Value::String(s) = &value {
        let text = s.trim();
        if let Ok(n) = text.parse::<i32>() {
            return n.clamp(0, 2);
        }
        let norm = normalized(text);
        if norm.starts_with("auto") || norm.starts_with("自動") {
            return 0;
        }
        if norm.starts_with("invertedhull") || norm.contains("反転") {
            return 1;
        }
        if norm.starts_with("screen") || norm.contains("スクリーン") {
            return 2;
        }
    }
    enum_number(&value, &["auto", "invertedhull3d", "screenspace"], 0).clamp(0, 2)
}

fn fog_mode(p: &Value, local: u64, duration: u64) -> u8 {
    let Some(raw) = lookup(p, "FogMode") else {
        return 0;
    };
    let value = sampled(raw, local, duration);
    match value {
        Value::Number(n) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v.round().clamp(0.0, 2.0) as u8)
            .unwrap_or(0),
        Value::String(s) => {
            let text = s.trim().to_ascii_lowercase();
            if let Ok(n) = text.parse::<i32>() {
                return n.clamp(0, 2) as u8;
            }
            if text.starts_with("vol") || text.starts_with("ボリュ") {
                1
            } else if text.starts_with("lin") || text.starts_with("リニア") {
                2
            } else if text.starts_with("exp") || text.starts_with("指数") {
                0
            } else {
                enum_number(
                    &Value::String(s),
                    &["exponential", "volumetric", "linear"],
                    0,
                ) as u8
            }
        }
        _ => 0,
    }
}

fn volumetric_quality(p: &Value, local: u64, duration: u64) -> f32 {
    let Some(raw) = lookup(p, "VolumetricQuality") else {
        return 32.0;
    };
    let value = sampled(raw, local, duration);
    let quality = match value {
        Value::Number(n) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v.round() as i32)
            .unwrap_or(32),
        Value::String(s) => {
            let text = s.trim().to_ascii_lowercase();
            if text.starts_with("low") || text.starts_with("軽") {
                16
            } else if text.starts_with("high") || text.starts_with("高") {
                48
            } else if text.starts_with("med") || text.starts_with("標") {
                32
            } else if let Ok(n) = text.parse::<i32>() {
                n
            } else {
                32
            }
        }
        _ => 32,
    };
    if quality <= 16 {
        16.0
    } else if quality >= 48 {
        48.0
    } else {
        32.0
    }
}

fn outline_settings(p: &Value, local: u64, duration: u64) -> Result<Outline, String> {
    let mode = outline_mode(p, local, duration);
    let thickness = number(p, "Thickness", 4.0, local, duration)?.clamp(0.0, 500.0);
    let world_space = flag(p, "WorldSpaceThickness", false, local, duration);
    let color = color(p, "Color", [0.0, 0.0, 0.0, 1.0], local, duration);
    let opacity = number(p, "Opacity", 100.0, local, duration)?.clamp(0.0, 100.0) / 100.0;
    let blur = number(p, "Blur", 0.0, local, duration)?.clamp(0.0, 100.0);
    let quality = number(p, "Quality", 16.0, local, duration)?
        .round()
        .clamp(8.0, 64.0);
    let outline_only = flag(p, "OutlineOnly", false, local, duration);
    let depth_bias = number(p, "DepthBias", 0.0005, local, duration)?.clamp(-0.05, 0.05);
    let smooth_normals = flag(p, "SmoothNormals", true, local, duration);
    Ok(Outline {
        color: [color[0], color[1], color[2], color[3] * opacity],
        thickness,
        blur,
        quality,
        outline_only,
        mode,
        world_space,
        depth_bias,
        smooth_normals,
    })
}

fn dof_settings(p: &Value, local: u64, duration: u64) -> Result<Dof, String> {
    let focus_distance = number(p, "FocusDistance", 1000.0, local, duration)?.clamp(0.0, 100000.0);
    let aperture = number(p, "Aperture", 30.0, local, duration)?.clamp(0.0, 10000.0);
    let focus_range = number(p, "FocusRange", 100.0, local, duration)?.clamp(0.0, 100000.0);
    // Upstream TryCollectDof converts the percent sliders to multipliers.
    let near_scale = number(p, "NearBlurScale", 100.0, local, duration)?.clamp(0.0, 1000.0) / 100.0;
    let far_scale = number(p, "FarBlurScale", 100.0, local, duration)?.clamp(0.0, 1000.0) / 100.0;
    let max_blur = number(p, "MaxBlur", 15.0, local, duration)?.clamp(0.0, 100.0);
    // These bokeh-shape controls are consumed by the upstream Cycles path; the
    // D3D DoF shader only uses the scalar focus/blur parameters. Parse and
    // validate them so animated values are accepted.
    let _blades = number(p, "ApertureBlades", 0.0, local, duration)?
        .round()
        .clamp(0.0, 12.0);
    let _rotation = number(p, "ApertureRotation", 0.0, local, duration)?.clamp(-360.0, 360.0);
    let _anamorphic = number(p, "AnamorphicRatio", 1.0, local, duration)?.clamp(0.25, 4.0);
    Ok(Dof {
        focus_distance,
        aperture,
        focus_range,
        near_scale,
        far_scale,
        max_blur,
    })
}

fn atmosphere_settings(
    p: &Value,
    default_enable_fog: bool,
    use_blender_axis: bool,
    local: u64,
    duration: u64,
) -> Result<Atmosphere, String> {
    let enable_fog = flag(p, "EnableFog", default_enable_fog, local, duration);
    let enable_god = flag(p, "EnableGodRays", false, local, duration);
    let fog_color = color(
        p,
        "FogColor",
        [184.0 / 255.0, 204.0 / 255.0, 224.0 / 255.0, 1.0],
        local,
        duration,
    );
    let fog_start = number(p, "FogStart", 800.0, local, duration)?.clamp(0.0, 20000.0);
    let fog_end = number(p, "FogEnd", 4000.0, local, duration)?.clamp(0.0, 50000.0);
    let fog_end = fog_end.max(fog_start + 50.0);
    let density = if enable_fog {
        number(p, "FogDensity", 25.0, local, duration)?.clamp(0.0, 100.0) / 100.0
    } else {
        0.0
    };
    let height_strength =
        number(p, "HeightFogStrength", 0.0, local, duration)?.clamp(0.0, 100.0) / 100.0;
    let mut height_base_y =
        number(p, "HeightFogBaseY", 300.0, local, duration)?.clamp(-5000.0, 5000.0);
    if use_blender_axis {
        height_base_y = -height_base_y;
    }
    let height_falloff = number(p, "HeightFogFalloff", 400.0, local, duration)?.clamp(30.0, 5000.0);
    let fog_scattering =
        number(p, "FogScattering", 50.0, local, duration)?.clamp(0.0, 300.0) / 100.0;
    let fog_anisotropy = number(p, "FogAnisotropy", 0.65, local, duration)?.clamp(-0.5, 0.95);
    let bg_blend =
        number(p, "FogBackgroundBlend", 70.0, local, duration)?.clamp(0.0, 100.0) / 100.0;
    let vol_intensity =
        number(p, "VolumetricIntensity", 100.0, local, duration)?.clamp(0.0, 500.0) / 100.0;
    let vol_max_distance =
        number(p, "VolumetricMaxDistance", 4000.0, local, duration)?.clamp(200.0, 20000.0);
    let vol_steps = volumetric_quality(p, local, duration);
    let noise_strength =
        number(p, "VolumetricNoiseStrength", 25.0, local, duration)?.clamp(0.0, 100.0) / 100.0;
    let noise_scale =
        number(p, "VolumetricNoiseScale", 300.0, local, duration)?.clamp(30.0, 3000.0);
    let noise_offset =
        number(p, "VolumetricNoiseOffset", 0.0, local, duration)?.clamp(-10000.0, 10000.0);
    let god_intensity = if enable_god {
        number(p, "GodRayIntensity", 60.0, local, duration)?.clamp(0.0, 300.0) / 100.0
    } else {
        0.0
    };
    let god_decay = number(p, "GodRayDecay", 0.95, local, duration)?.clamp(0.80, 0.99);
    let god_density = number(p, "GodRayDensity", 0.90, local, duration)?.clamp(0.1, 2.0);
    let god_color = color(
        p,
        "GodRayColor",
        [1.0, 242.0 / 255.0, 214.0 / 255.0, 1.0],
        local,
        duration,
    );
    Ok(Atmosphere {
        fog_color: [fog_color[0], fog_color[1], fog_color[2]],
        density,
        fog_start,
        fog_end,
        height_strength,
        height_base_y,
        fog_mode: fog_mode(p, local, duration),
        height_falloff,
        fog_scattering,
        fog_anisotropy,
        bg_blend,
        vol_intensity,
        vol_max_distance,
        vol_steps,
        noise_strength,
        noise_scale,
        noise_offset,
        god_intensity,
        god_decay,
        god_density,
        god_color: [god_color[0], god_color[1], god_color[2]],
    })
}

fn environment_atmosphere(
    p: &Value,
    environment: bool,
    local: u64,
    duration: u64,
) -> Result<Option<Atmosphere>, String> {
    let enable_fog = flag(p, "EnableFog", false, local, duration);
    let enable_god = flag(p, "EnableGodRays", false, local, duration);
    if !enable_fog && !enable_god {
        return Ok(None);
    }
    let use_blender_axis = environment && flag(p, "UseBlenderAxis", false, local, duration);
    atmosphere_settings(p, false, use_blender_axis, local, duration).map(Some)
}

fn srgb_to_linear_channel(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn light_toward(light: Option<[f32; 3]>) -> [f32; 3] {
    let candidate = light.unwrap_or(LIGHT_TOWARD);
    let len_sq = candidate.iter().map(|v| *v * *v).sum::<f32>();
    if candidate.iter().all(|v| v.is_finite()) && len_sq > 1e-12 {
        let len = len_sq.sqrt();
        [candidate[0] / len, candidate[1] / len, candidate[2] / len]
    } else {
        let len = (LIGHT_TOWARD[0] * LIGHT_TOWARD[0]
            + LIGHT_TOWARD[1] * LIGHT_TOWARD[1]
            + LIGHT_TOWARD[2] * LIGHT_TOWARD[2])
            .sqrt();
        [
            LIGHT_TOWARD[0] / len,
            LIGHT_TOWARD[1] / len,
            LIGHT_TOWARD[2] / len,
        ]
    }
}

fn light_screen(dir: [f32; 3], width: u32, height: u32) -> ([f32; 2], f32) {
    let w = -dir[2] * 50000.0;
    if w > 0.01 && width > 0 && height > 0 {
        let f = FOCAL * 50000.0 * 2.0 / w;
        let x = dir[0] * f / width as f32;
        let y = dir[1] * f / height as f32;
        let u = 0.5 + x * 0.5;
        let v = 0.5 - y * 0.5;
        let dx = u - 0.5;
        let dy = v - 0.5;
        let radial = (dx * dx + dy * dy).sqrt();
        let vis = (1.0 - (radial - 0.85).max(0.0) * 1.1).clamp(0.0, 1.0);
        ([u, v], vis)
    } else {
        (SUN_FALLBACK_UV, 0.0)
    }
}

fn hull_rotation(x: f32, y: f32, z: f32) -> [[f32; 3]; 3] {
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

fn smooth_key(v: &[f32; 10]) -> (i64, i64, i64) {
    (
        (v[0] * 10000.0).round() as i64,
        (v[1] * 10000.0).round() as i64,
        (v[2] * 10000.0).round() as i64,
    )
}

fn smooth_normals(mesh: &[[f32; 10]]) -> Vec<[f32; 3]> {
    let mut accum: HashMap<(i64, i64, i64), [f32; 3]> = HashMap::with_capacity(mesh.len());
    for v in mesh {
        let n = [v[3], v[4], v[5]];
        let len_sq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
        let unit = if len_sq > 1e-10 && len_sq.is_finite() {
            let len = len_sq.sqrt();
            [n[0] / len, n[1] / len, n[2] / len]
        } else {
            [0.0; 3]
        };
        let sum = accum.entry(smooth_key(v)).or_insert([0.0; 3]);
        for (s, u) in sum.iter_mut().zip(unit) {
            *s += u;
        }
    }
    let mut out = Vec::with_capacity(mesh.len());
    for v in mesh {
        let sum = accum
            .get(&smooth_key(v))
            .copied()
            .unwrap_or([v[3], v[4], v[5]]);
        let len_sq = sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2];
        if len_sq > 1e-10 && len_sq.is_finite() {
            let len = len_sq.sqrt();
            out.push([sum[0] / len, sum[1] / len, sum[2] / len]);
        } else {
            let fallback = [v[3], v[4], v[5]];
            let fallback_sq =
                fallback[0] * fallback[0] + fallback[1] * fallback[1] + fallback[2] * fallback[2];
            if fallback_sq > 1e-10 && fallback_sq.is_finite() {
                let len = fallback_sq.sqrt();
                out.push([fallback[0] / len, fallback[1] / len, fallback[2] / len]);
            } else {
                out.push([0.0, 1.0, 0.0]);
            }
        }
    }
    out
}

fn pack_hull_uniform(draw: &super::Draw, ol: &Outline, width: u32, height: u32) -> [f32; 64] {
    let p = &draw.params;
    let [wx, wy, wz, _] = p[0];
    let [sx, sy, sz, opacity] = p[1];
    let [rx, ry, rz, _] = p[2];
    let r = hull_rotation(rx, ry, rz);
    let col = |j: usize| [r[0][j], r[1][j], r[2][j]];
    let (c0, c1, c2) = (col(0), col(1), col(2));
    let mut u = [0.0f32; 64];
    u[0..4].copy_from_slice(&[c0[0] * sx, c0[1] * sx, c0[2] * sx, 0.0]);
    u[4..8].copy_from_slice(&[c1[0] * sy, c1[1] * sy, c1[2] * sy, 0.0]);
    u[8..12].copy_from_slice(&[c2[0] * sz, c2[1] * sz, c2[2] * sz, 0.0]);
    u[12..16].copy_from_slice(&[wx, wy, wz, 1.0]);
    let inv = |s: f32| if s.abs() > 1e-6 { 1.0 / s } else { 0.0 };
    u[16..20].copy_from_slice(&[c0[0] * inv(sx), c0[1] * inv(sx), c0[2] * inv(sx), 0.0]);
    u[20..24].copy_from_slice(&[c1[0] * inv(sy), c1[1] * inv(sy), c1[2] * inv(sy), 0.0]);
    u[24..28].copy_from_slice(&[c2[0] * inv(sz), c2[1] * inv(sz), c2[2] * inv(sz), 0.0]);
    let alpha = (ol.color[3] * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    u[28..32].copy_from_slice(&[ol.color[0], ol.color[1], ol.color[2], alpha]);
    u[32..36].copy_from_slice(&[
        ol.thickness,
        if ol.world_space { 1.0 } else { 0.0 },
        ol.depth_bias,
        if ol.smooth_normals { 1.0 } else { 0.0 },
    ]);
    let logical_w = if p[4][0].is_finite() && p[4][0] > 0.0 {
        p[4][0]
    } else {
        width as f32
    };
    let logical_h = if p[4][1].is_finite() && p[4][1] > 0.0 {
        p[4][1]
    } else {
        height as f32
    };
    let focal = if p[0][3].is_finite() {
        p[0][3].max(1.0)
    } else {
        FOCAL
    };
    u[36..40].copy_from_slice(&[focal, logical_w, logical_h, width as f32]);
    u[40..44].copy_from_slice(&[height as f32, 0.0, 0.0, 0.0]);
    u
}

fn is_flat_mesh(mesh: &[[f32; 10]]) -> bool {
    let Some(first) = mesh.first() else {
        return false;
    };
    let z = first[2];
    mesh.iter().all(|v| (v[2] - z).abs() <= 1e-4)
}

fn hull_mesh_buffer(
    meshes: &mut HashMap<usize, HullMeshEntry>,
    device: &wgpu::Device,
    mesh: &Arc<Vec<[f32; 10]>>,
) -> usize {
    let ptr = Arc::as_ptr(mesh) as usize;
    meshes.entry(ptr).or_insert_with(|| HullMeshEntry {
        mesh: Arc::downgrade(mesh),
        buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh3d hull vertices"),
            contents: bytemuck::cast_slice(mesh.as_slice()),
            usage: wgpu::BufferUsages::VERTEX,
        }),
        count: mesh.len() as u32,
        smooth: None,
    });
    ptr
}

pub(super) struct Post {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: Vec<wgpu::Buffer>,
    target: Option<PostTarget>,
    hull_layout: wgpu::BindGroupLayout,
    hull_ccw: wgpu::RenderPipeline,
    hull_cw: wgpu::RenderPipeline,
    hull_uniform: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    hull_meshes: HashMap<usize, HullMeshEntry>,
}

struct HullMeshEntry {
    mesh: Weak<Vec<[f32; 10]>>,
    buffer: wgpu::Buffer,
    count: u32,
    smooth: Option<wgpu::Buffer>,
}

struct PostTarget {
    width: u32,
    height: u32,
    a: wgpu::Texture,
    a_view: wgpu::TextureView,
    b: wgpu::Texture,
    b_view: wgpu::TextureView,
}

impl PostTarget {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let make = |label| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: POST_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            (texture, view)
        };
        let (a, a_view) = make("mesh3d post a");
        let (b, b_view) = make("mesh3d post b");
        Self {
            width,
            height,
            a,
            a_view,
            b,
            b_view,
        }
    }
}

impl Post {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh3d post layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mesh3d post sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh3d post"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh3d post"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("mesh3d post"),
                    bind_group_layouts: &[&layout],
                    push_constant_ranges: &[],
                }),
            ),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: POST_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let uniforms = (0..UNIFORM_SLOTS)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("mesh3d post uniform"),
                    size: UNIFORM_BYTES as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let hull_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh3d hull layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let hull_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh3d hull"),
            source: wgpu::ShaderSource::Wgsl(HULL_SHADER.into()),
        });
        let hull_vertex_buffers = [
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<[f32; 10]>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &HULL_ATTRS,
            },
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<[f32; 3]>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &HULL_SMOOTH_ATTRS,
            },
        ];
        let make_hull_pipeline = |front_face: wgpu::FrontFace| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mesh3d hull"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("mesh3d hull"),
                        bind_group_layouts: &[&hull_layout],
                        push_constant_ranges: &[],
                    }),
                ),
                vertex: wgpu::VertexState {
                    module: &hull_shader,
                    entry_point: Some("hull_vs"),
                    compilation_options: Default::default(),
                    buffers: &hull_vertex_buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &hull_shader,
                    entry_point: Some("hull_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: POST_FORMAT,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: Some(wgpu::Face::Front),
                    front_face,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let hull_ccw = make_hull_pipeline(wgpu::FrontFace::Ccw);
        let hull_cw = make_hull_pipeline(wgpu::FrontFace::Cw);
        Self {
            pipeline,
            layout,
            sampler,
            uniforms,
            target: None,
            hull_layout,
            hull_ccw,
            hull_cw,
            hull_uniform: None,
            hull_meshes: HashMap::new(),
        }
    }

    /// Render the actual inverted-hull geometry for InvertedHull/Auto outline
    /// modes. On success the outline is consumed so `run` only handles DoF/fog;
    /// screen-space outlines are left in `settings` for `run`.
    pub(super) fn hull(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::Texture,
        depth: &wgpu::Texture,
        draws: &[super::Draw],
        settings: &mut Settings,
    ) -> Result<(), String> {
        let Some(ol) = settings.outline.take() else {
            return Ok(());
        };
        if ol.screen_space() {
            settings.outline = Some(ol);
            return Ok(());
        }
        if ol.mode == 0 {
            // Upstream Auto falls back to the screen-space silhouette for flat
            // 2D cards (planes/circles), which have no back faces to hull.
            let flat_cards = draws
                .iter()
                .filter(|draw| !draw.mesh.is_empty())
                .all(|draw| is_flat_mesh(&draw.mesh));
            if flat_cards {
                settings.outline = Some(ol);
                return Ok(());
            }
        }
        match self.draw_hull(device, queue, encoder, color, depth, draws, &ol) {
            Ok(()) => Ok(()),
            Err(err) => {
                settings.outline = Some(ol);
                Err(err)
            }
        }
    }

    fn draw_hull(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::Texture,
        depth: &wgpu::Texture,
        draws: &[super::Draw],
        ol: &Outline,
    ) -> Result<(), String> {
        let width = color.width();
        let height = color.height();
        if width == 0 || height == 0 {
            return Ok(());
        }
        if depth.width() != width || depth.height() != height {
            return Err(format!(
                "mesh3d hull: depth {}x{} does not match color {width}x{height}",
                depth.width(),
                depth.height()
            ));
        }
        let limit = device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "mesh3d hull: target {width}x{height} exceeds GPU texture limit {limit}"
            ));
        }
        let draw_geometry = ol.thickness > 0.001 && ol.color[3] > 0.001;
        if !draw_geometry && !ol.outline_only {
            return Ok(());
        }
        self.hull_meshes
            .retain(|_, entry| entry.mesh.strong_count() > 0);
        let mut keys = Vec::with_capacity(draws.len());
        let mut any_mesh = false;
        if draw_geometry {
            for draw in draws {
                if draw.mesh.is_empty() || draw.params[1][3] <= 0.001 {
                    keys.push(None);
                    continue;
                }
                let key = hull_mesh_buffer(&mut self.hull_meshes, device, &draw.mesh);
                if ol.smooth_normals {
                    let entry = self
                        .hull_meshes
                        .get_mut(&key)
                        .expect("hull mesh entry was just inserted");
                    if entry.smooth.is_none() {
                        let smooth = smooth_normals(draw.mesh.as_slice());
                        entry.smooth = Some(device.create_buffer_init(
                            &wgpu::util::BufferInitDescriptor {
                                label: Some("mesh3d hull smooth normals"),
                                contents: bytemuck::cast_slice(smooth.as_slice()),
                                usage: wgpu::BufferUsages::VERTEX,
                            },
                        ));
                    }
                }
                keys.push(Some(key));
                any_mesh = true;
            }
        } else {
            keys.resize(draws.len(), None);
        }
        if !any_mesh && !ol.outline_only {
            return Ok(());
        }
        let mut stride = 0usize;
        let mut uniform_bind = None;
        if any_mesh {
            let align = device.limits().min_uniform_buffer_offset_alignment.max(1) as usize;
            stride = HULL_UNIFORM_BYTES.next_multiple_of(align);
            let total = stride * draws.len();
            let reuse = self
                .hull_uniform
                .as_ref()
                .is_some_and(|(buffer, _)| buffer.size() >= total as u64);
            if !reuse {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("mesh3d hull uniforms"),
                    size: total as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mesh3d hull uniforms"),
                    layout: &self.hull_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &buffer,
                            offset: 0,
                            size: std::num::NonZeroU64::new(HULL_UNIFORM_BYTES as u64),
                        }),
                    }],
                });
                self.hull_uniform = Some((buffer, bind_group));
            }
            let (buffer, bind_group) = self.hull_uniform.as_ref().expect("hull uniform allocated");
            super::gpu::write_uniforms(queue, buffer, total, |data| {
                for (i, draw) in draws.iter().enumerate() {
                    let packed = pack_hull_uniform(draw, ol, width, height);
                    data[i * stride..i * stride + HULL_UNIFORM_BYTES]
                        .copy_from_slice(bytemuck::cast_slice(&packed));
                }
            });
            uniform_bind = Some(bind_group);
        }
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mesh3d hull"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if ol.outline_only {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        if let Some(bind_group) = uniform_bind {
            let mut current_cw: Option<bool> = None;
            for (i, key) in keys.iter().enumerate() {
                let Some(key) = key else {
                    continue;
                };
                let entry = &self.hull_meshes[key];
                let draw = &draws[i];
                let det = draw.params[1][0] * draw.params[1][1] * draw.params[1][2];
                let cw = det < 0.0;
                if current_cw != Some(cw) {
                    current_cw = Some(cw);
                    pass.set_pipeline(if cw { &self.hull_cw } else { &self.hull_ccw });
                }
                pass.set_vertex_buffer(0, entry.buffer.slice(..));
                let smooth = if ol.smooth_normals {
                    entry
                        .smooth
                        .as_ref()
                        .expect("smooth normals buffer was prepared")
                        .slice(..)
                } else {
                    // The smooth attribute is unused when SmoothNormals is off;
                    // the raw buffer is large enough for the 12-byte stride.
                    entry.buffer.slice(..)
                };
                pass.set_vertex_buffer(1, smooth);
                pass.set_bind_group(0, bind_group, &[(i * stride) as u32]);
                pass.draw(0..entry.count, 0..1);
            }
        }
        drop(pass);
        Ok(())
    }

    pub(super) fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::Texture,
        depth: &wgpu::Texture,
        settings: &Settings,
    ) -> Result<(), String> {
        if !settings.active() {
            return Ok(());
        }
        let width = color.width();
        let height = color.height();
        if width == 0 || height == 0 {
            return Ok(());
        }
        if depth.width() != width || depth.height() != height {
            return Err(format!(
                "mesh3d post: depth {}x{} does not match color {width}x{height}",
                depth.width(),
                depth.height()
            ));
        }
        let limit = device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "mesh3d post: target {width}x{height} exceeds GPU texture limit {limit}"
            ));
        }
        if !self
            .target
            .as_ref()
            .is_some_and(|t| t.width == width && t.height == height)
        {
            self.target = Some(PostTarget::new(device, width, height));
        }
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        let dims = [
            width as f32,
            height as f32,
            1.0 / width as f32,
            1.0 / height as f32,
        ];
        let light_dir = light_toward(settings.light);
        let (sun_uv, light_vis) = light_screen(light_dir, width, height);
        let light = [
            light_dir[0],
            light_dir[1],
            light_dir[2],
            width as f32 / height.max(1) as f32,
        ];
        let Self {
            pipeline,
            layout,
            sampler,
            uniforms,
            target,
            ..
        } = &*self;
        let target = target.as_ref().expect("post target allocated");
        let mut current = Source::Color;
        let mut slot = 0usize;
        let mut pass = |params: &[f32; 64], src: Source, dst: Source| -> Result<(), String> {
            let uniform = uniforms
                .get(slot)
                .ok_or_else(|| "mesh3d post: uniform slot overflow".to_string())?;
            slot += 1;
            let src_view = view_of(src, &color_view, target);
            let dst_view = view_of(dst, &color_view, target);
            render_pass(
                device,
                queue,
                encoder,
                pipeline,
                layout,
                sampler,
                uniform,
                params,
                src_view,
                &color_view,
                &depth_view,
                dst_view,
            );
            Ok(())
        };
        let base = |mode: f32| -> [f32; 64] {
            let mut p = [0.0f32; 64];
            put(&mut p, 0, dims);
            put(&mut p, 1, [mode, FOCAL, 0.0, 0.0]);
            put(&mut p, 14, light);
            p
        };
        if let Some(ol) = settings.outline.as_ref().filter(|o| o.active()) {
            let screen = ol.screen_space();
            let blur = if screen { ol.blur } else { 0.0 };
            let flags = [
                if ol.world_space && !screen { 1.0 } else { 0.0 },
                ol.mode as f32,
                ol.depth_bias,
                if ol.smooth_normals { 1.0 } else { 0.0 },
            ];
            let mut p = base(MODE_OUTLINE_MASK);
            put(&mut p, 2, ol.color);
            put(&mut p, 5, flags);
            put(
                &mut p,
                3,
                [
                    ol.thickness,
                    blur,
                    ol.quality,
                    if ol.outline_only { 1.0 } else { 0.0 },
                ],
            );
            let dst = other(current);
            pass(&p, current, dst)?;
            current = dst;
            if screen && blur > 0.01 {
                let (passes, sigma) = if blur <= 24.0 {
                    (1, blur)
                } else if blur <= 48.0 {
                    (2, blur / std::f32::consts::SQRT_2)
                } else {
                    (4, blur * 0.5)
                };
                let radius = (sigma * 2.5).ceil().clamp(1.0, 125.0);
                let inv_two = 1.0 / (2.0 * sigma * sigma).max(1e-4);
                for _ in 0..passes {
                    for (mode, dir) in [(MODE_BLUR_H, [1.0, 0.0]), (MODE_BLUR_V, [0.0, 1.0])] {
                        let mut bp = base(mode);
                        put(&mut bp, 15, [dir[0], dir[1], inv_two, radius]);
                        let dst = other(current);
                        pass(&bp, current, dst)?;
                        current = dst;
                    }
                }
            }
            let mut cp = base(MODE_OUTLINE_COMPOSITE);
            put(&mut cp, 2, ol.color);
            put(&mut cp, 5, flags);
            put(
                &mut cp,
                3,
                [
                    ol.thickness,
                    blur,
                    ol.quality,
                    if ol.outline_only { 1.0 } else { 0.0 },
                ],
            );
            let dst = other(current);
            pass(&cp, current, dst)?;
            current = dst;
        }
        if let Some(dof) = settings.dof.as_ref().filter(|d| d.active()) {
            let mut p = base(MODE_DOF);
            put(
                &mut p,
                4,
                [
                    dof.focus_distance,
                    dof.aperture,
                    dof.focus_range,
                    dof.near_scale,
                ],
            );
            put(&mut p, 5, [dof.far_scale, dof.max_blur, 0.0, 0.0]);
            put(&mut p, 6, [1.0, FOCAL, 0.0, 0.0]);
            let dst = other(current);
            pass(&p, current, dst)?;
            current = dst;
        }
        if let Some(atmo) = settings.atmosphere.as_ref().filter(|a| a.active()) {
            let mut p = base(MODE_FOG);
            let fog_color = atmo.fog_color.map(srgb_to_linear_channel);
            let god_color = atmo.god_color.map(srgb_to_linear_channel);
            put(
                &mut p,
                7,
                [fog_color[0], fog_color[1], fog_color[2], atmo.density],
            );
            put(
                &mut p,
                8,
                [
                    atmo.fog_start,
                    atmo.fog_end,
                    atmo.height_strength,
                    atmo.height_base_y,
                ],
            );
            put(
                &mut p,
                9,
                [
                    atmo.fog_mode as f32,
                    atmo.height_falloff,
                    atmo.fog_scattering,
                    atmo.fog_anisotropy,
                ],
            );
            let god_intensity = atmo.god_intensity * (0.25 + 0.75 * light_vis);
            put(
                &mut p,
                10,
                [
                    atmo.bg_blend,
                    god_intensity,
                    atmo.god_decay,
                    atmo.god_density,
                ],
            );
            put(&mut p, 11, [god_color[0], god_color[1], god_color[2], 0.0]);
            put(
                &mut p,
                12,
                [
                    sun_uv[0],
                    sun_uv[1],
                    atmo.vol_intensity,
                    atmo.vol_max_distance,
                ],
            );
            put(
                &mut p,
                13,
                [
                    atmo.noise_strength,
                    atmo.noise_scale,
                    atmo.noise_offset,
                    atmo.vol_steps,
                ],
            );
            let dst = other(current);
            pass(&p, current, dst)?;
            current = dst;
        }
        drop(pass);
        let source = match current {
            Source::A => &target.a,
            Source::B => &target.b,
            Source::Color => return Ok(()),
        };
        encoder.copy_texture_to_texture(
            source.as_image_copy(),
            color.as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Color,
    A,
    B,
}

fn other(source: Source) -> Source {
    match source {
        Source::A => Source::B,
        _ => Source::A,
    }
}

fn view_of<'a>(
    source: Source,
    color: &'a wgpu::TextureView,
    target: &'a PostTarget,
) -> &'a wgpu::TextureView {
    match source {
        Source::Color => color,
        Source::A => &target.a_view,
        Source::B => &target.b_view,
    }
}

fn put(p: &mut [f32; 64], slot: usize, value: [f32; 4]) {
    p[slot * 4..slot * 4 + 4].copy_from_slice(&value);
}

#[allow(clippy::too_many_arguments)]
fn render_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    uniform: &wgpu::Buffer,
    params: &[f32; 64],
    src: &wgpu::TextureView,
    aux: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    dst: &wgpu::TextureView,
) {
    queue.write_buffer(uniform, 0, bytemuck::cast_slice(params));
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("mesh3d post bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniform,
                    offset: 0,
                    size: None,
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(src),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(aux),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(depth),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("mesh3d post"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: dst,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use wgpu::util::DeviceExt;

    #[test]
    fn outline_samples_animation_clamps_and_clears() {
        let mut s = Settings::default();
        assert!(!s.active());
        s.apply(
            "Iyahon_D3D11Renderer_Core.D3DEffect.Effects.D3DOutlineVideoEffect, Iyahon_D3D11Renderer_Core",
            &json!({
                "$type": "D3DOutlineVideoEffect",
                "Mode": "ScreenSpace",
                "Thickness": {
                    "AnimationType": "直線移動",
                    "Values": [{"Frame": 0, "Value": 0.0}, {"Frame": 10, "Value": 10.0}]
                },
                "Color": "#FF112233",
                "Opacity": {"AnimationType": "なし", "Values": [{"Value": 50.0}]},
                "Blur": 2.0,
                "Quality": 999,
                "OutlineOnly": false
            }),
            5,
            10,
        )
        .unwrap();
        assert!(s.active());
        let o = s.outline.as_ref().unwrap();
        assert!((o.thickness - 5.0).abs() < 1e-5);
        assert!((o.color[0] - 0x11 as f32 / 255.0).abs() < 1e-6);
        assert!((o.color[1] - 0x22 as f32 / 255.0).abs() < 1e-6);
        assert!((o.color[2] - 0x33 as f32 / 255.0).abs() < 1e-6);
        assert!((o.color[3] - 0.5).abs() < 1e-6);
        assert_eq!(o.quality, 64.0);
        assert!(!o.outline_only);

        // Outline-only hides the body even when the stroke has zero opacity.
        s.apply(
            "D3DOutlineVideoEffect",
            &json!({"Color": "#00000000", "Opacity": 0.0, "OutlineOnly": true, "Thickness": 0.0}),
            0,
            10,
        )
        .unwrap();
        assert!(s.active());
        s.apply("D3DOutlineVideoEffect", &json!({"IsEnabled": false}), 0, 10)
            .unwrap();
        assert!(!s.active());
        assert!(s.outline.is_none());
    }

    #[test]
    fn unknown_kinds_are_ignored_and_bad_known_effects_error() {
        let mut s = Settings::default();
        s.apply("D3DModelVideoEffect", &json!({"IsEnabled": false}), 0, 10)
            .unwrap();
        assert!(!s.active());
        assert!(
            s.apply("D3DOutlineVideoEffect", &json!("nope"), 0, 10)
                .is_err()
        );
        assert!(
            s.apply("D3DDepthOfFieldVideoEffect", &json!([]), 0, 10)
                .is_err()
        );
    }

    #[test]
    fn dof_animation_and_percent_scales() {
        let mut s = Settings::default();
        s.apply(
            "D3DDepthOfFieldVideoEffect",
            &json!({
                "FocusDistance": {
                    "AnimationType": "直線移動",
                    "Values": [{"Frame": 0, "Value": 0.0}, {"Frame": 10, "Value": 1000.0}]
                },
                "Aperture": 30.0,
                "FocusRange": 100.0,
                "NearBlurScale": 200.0,
                "FarBlurScale": 50.0,
                "MaxBlur": 500.0,
                "ApertureBlades": 99,
                "ApertureRotation": 720.0,
                "AnamorphicRatio": 100.0
            }),
            5,
            10,
        )
        .unwrap();
        assert!(s.active());
        let d = s.dof.as_ref().unwrap();
        assert!((d.focus_distance - 500.0).abs() < 1e-4);
        assert!((d.near_scale - 2.0).abs() < 1e-6);
        assert!((d.far_scale - 0.5).abs() < 1e-6);
        assert_eq!(d.max_blur, 100.0);
        s.apply(
            "D3DDepthOfFieldVideoEffect",
            &json!({"MaxBlur": 0.0}),
            0,
            10,
        )
        .unwrap();
        assert!(!s.active());
    }

    #[test]
    fn atmosphere_and_environment_fog_settings() {
        let mut s = Settings::default();
        s.apply(
            "D3DAtmosphereVideoEffect",
            &json!({
                "FogColor": {
                    "AnimationType": "瞬間移動",
                    "Values": [{"Frame": 0, "Value": "#FFFF0000"}, {"Frame": 10, "Value": "#FF0000FF"}]
                },
                "FogDensity": 50.0,
                "FogStart": 0.0,
                "FogEnd": 100.0,
                "FogMode": "Volumetric",
                "FogBackgroundBlend": 0.0,
                "EnableGodRays": true,
                "GodRayIntensity": 100.0,
                "GodRayColor": "#FF102030",
                "VolumetricQuality": "High",
                "HeightFogBaseY": 300.0
            }),
            10,
            10,
        )
        .unwrap();
        assert!(s.active());
        let a = s.atmosphere.as_ref().unwrap();
        assert_eq!(a.fog_color, [0.0, 0.0, 1.0]);
        assert!((a.density - 0.5).abs() < 1e-6);
        assert_eq!(a.fog_mode, 1);
        assert_eq!(a.fog_end, 100.0);
        assert_eq!(a.bg_blend, 0.0);
        assert!((a.god_intensity - 1.0).abs() < 1e-6);
        assert_eq!(a.vol_steps, 48.0);
        assert!((a.god_color[0] - 0x10 as f32 / 255.0).abs() < 1e-6);

        // An environment shape without fog leaves an active atmosphere intact.
        s.apply(
            "D3DEnvironmentShapePlugin",
            &json!({"EnableFog": false, "OverrideEnvironmentMap": true}),
            0,
            10,
        )
        .unwrap();
        assert!(s.atmosphere.is_some());

        s.apply(
            "D3DEnvironmentShapePlugin",
            &json!({
                "EnableFog": true,
                "UseBlenderAxis": true,
                "FogDensity": 10.0,
                "HeightFogBaseY": 300.0,
                "FogMode": 2
            }),
            0,
            10,
        )
        .unwrap();
        let env = s.atmosphere.as_ref().unwrap();
        assert!((env.density - 0.1).abs() < 1e-6);
        assert!((env.height_base_y + 300.0).abs() < 1e-6);
        assert_eq!(env.fog_mode, 2);

        // D3DAtmosphereVideoEffect enables fog by default.
        s.apply(
            "D3DAtmosphereVideoEffect",
            &json!({"FogDensity": 25.0}),
            0,
            10,
        )
        .unwrap();
        assert!((s.atmosphere.as_ref().unwrap().density - 0.25).abs() < 1e-6);
        s.apply(
            "D3DAtmosphereVideoEffect",
            &json!({"EnableFog": false}),
            0,
            10,
        )
        .unwrap();
        assert!(!s.active());
    }

    #[test]
    fn wrapped_effect_and_normalized_keys_are_accepted() {
        let mut s = Settings::default();
        let wrapped = json!({
            "field": "VideoEffects",
            "normal_before": 0,
            "value": {"$type": "D3DOutlineVideoEffect", "thickness": 3.0, "outline_only": true}
        });
        s.apply("D3DOutlineVideoEffect", &wrapped, 0, 10).unwrap();
        let o = s.outline.as_ref().unwrap();
        assert!((o.thickness - 3.0).abs() < 1e-6);
        assert!(o.outline_only);
    }

    #[test]
    fn outline_modes_and_environment_atmosphere_merge() {
        let mut s = Settings::default();
        s.apply(
            "D3DOutlineVideoEffect",
            &json!({
                "Mode": "InvertedHull3D",
                "Thickness": 5.0,
                "Blur": 20.0,
                "WorldSpaceThickness": true,
                "DepthBias": 0.01,
                "SmoothNormals": false,
                "Color": "#FF000000"
            }),
            0,
            10,
        )
        .unwrap();
        let o = s.outline.as_ref().unwrap();
        assert_eq!(o.mode, 1);
        assert!(!o.screen_space());
        assert!(o.world_space);
        assert!((o.depth_bias - 0.01).abs() < 1e-6);
        assert!(!o.smooth_normals);

        // Explicit inverted hull ignores Blur when deciding whether to run.
        s.apply(
            "D3DOutlineVideoEffect",
            &json!({"Mode": "InvertedHull3D", "Thickness": 0.0, "Blur": 10.0, "Color": "#FF000000"}),
            0,
            10,
        )
        .unwrap();
        assert!(!s.active());

        // Auto switches to the screen-space pass once blur is enabled.
        s.apply(
            "D3DOutlineVideoEffect",
            &json!({"Mode": "Auto", "Thickness": 2.0, "Blur": 3.0, "Color": "#FF000000"}),
            0,
            10,
        )
        .unwrap();
        assert!(s.outline.as_ref().unwrap().screen_space());
        assert!(s.active());

        // Screen space ignores world-space thickness; Japanese enum names work.
        s.apply(
            "D3DOutlineVideoEffect",
            &json!({"Mode": "スクリーンスペース (輪郭合成)", "Thickness": 2.0, "Blur": 0.0, "WorldSpaceThickness": true, "Color": "#FF000000"}),
            0,
            10,
        )
        .unwrap();
        let o = s.outline.as_ref().unwrap();
        assert_eq!(o.mode, 2);
        assert!(o.screen_space());
        assert!(o.world_space);

        // Environment god rays merge into an existing fog effect, and
        // environment fog merges without clearing existing god rays.
        let mut a = Settings::default();
        a.apply(
            "D3DAtmosphereVideoEffect",
            &json!({"FogDensity": 50.0, "FogStart": 10.0, "FogEnd": 500.0}),
            0,
            10,
        )
        .unwrap();
        a.apply(
            "D3DEnvironmentShapePlugin",
            &json!({"EnableGodRays": true, "GodRayIntensity": 120.0, "GodRayDecay": 0.9}),
            0,
            10,
        )
        .unwrap();
        let atmo = a.atmosphere.as_ref().unwrap();
        assert!((atmo.density - 0.5).abs() < 1e-6);
        assert!((atmo.fog_start - 10.0).abs() < 1e-6);
        assert!((atmo.god_intensity - 1.2).abs() < 1e-6);

        a.apply(
            "D3DEnvironmentShapePlugin",
            &json!({"EnableFog": true, "FogDensity": 10.0, "FogStart": 0.0, "FogEnd": 200.0}),
            0,
            10,
        )
        .unwrap();
        let atmo = a.atmosphere.as_ref().unwrap();
        assert!((atmo.density - 0.1).abs() < 1e-6);
        assert!((atmo.god_intensity - 1.2).abs() < 1e-6);
    }

    #[test]
    fn light_direction_helpers_normalize_and_project_sun() {
        let dir = light_toward(Some([0.0, 0.0, -2.0]));
        assert!((dir[0]).abs() < 1e-6 && (dir[1]).abs() < 1e-6 && (dir[2] + 1.0).abs() < 1e-6);
        let fallback = light_toward(Some([0.0, 0.0, 0.0]));
        assert!((fallback[2] - 0.7 / 1.005).abs() < 1e-3);
        let (uv, vis) = light_screen(dir, 64, 64);
        assert!((uv[0] - 0.5).abs() < 1e-6 && (uv[1] - 0.5).abs() < 1e-6);
        assert!((vis - 1.0).abs() < 1e-6);
        let (fallback_uv, fallback_vis) = light_screen([0.0, 0.0, 1.0], 64, 64);
        assert_eq!(fallback_uv, SUN_FALLBACK_UV);
        assert_eq!(fallback_vis, 0.0);
    }

    #[test]
    fn smooth_normals_average_welded_positions() {
        let mesh = vec![
            [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            [0.00001, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        ];
        let smooth = smooth_normals(&mesh);
        let inv_sqrt3 = 1.0 / 3.0f32.sqrt();
        for v in &smooth[..3] {
            assert!((v[0] - inv_sqrt3).abs() < 1e-5);
            assert!((v[1] - inv_sqrt3).abs() < 1e-5);
            assert!((v[2] - inv_sqrt3).abs() < 1e-5);
        }
        assert_eq!(smooth[3], [1.0, 0.0, 0.0]);
    }

    fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
        pollster::block_on(async {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN | wgpu::Backends::METAL,
                ..Default::default()
            });
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    force_fallback_adapter: false,
                    compatible_surface: None,
                })
                .await
                .ok()?;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("mesh3d post test"),
                    ..Default::default()
                })
                .await
                .ok()?;
            Some((device, queue))
        })
    }

    fn color_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("post test color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
    }

    fn depth_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("post test depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
    }

    fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture, bytes: &[u8], width: u32, height: u32) {
        queue.write_texture(
            texture.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn read_rgba(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post test readback"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let submission = queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        device
            .poll(wgpu::PollType::WaitForSubmissionIndex(submission))
            .unwrap();
        rx.recv().unwrap().unwrap();
        let mapped = buffer.slice(..).get_mapped_range();
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for row in mapped.chunks_exact(stride as usize).take(height as usize) {
            out.extend_from_slice(&row[..(width * 4) as usize]);
        }
        drop(mapped);
        buffer.unmap();
        out
    }

    fn px(data: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        data[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn gpu_outline_fog_and_dof_are_scoped_to_rendered_pixels() {
        let Some((device, queue)) = gpu() else {
            return;
        };
        let (w, h) = (64u32, 64u32);
        let color = color_texture(&device, w, h);
        let depth = depth_texture(&device, w, h);
        let mut post = Post::new(&device);

        let mut base_color = vec![0u8; (w * h * 4) as usize];
        // WebGPU does not allow CPU uploads to Depth32Float.
        let view = depth.create_view(&Default::default());
        let mut init = device.create_command_encoder(&Default::default());
        init.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.999),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        queue.submit([init.finish()]);
        for y in 22..42 {
            for x in 22..42 {
                let i = ((y * w + x) * 4) as usize;
                base_color[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let upload_base = || {
            upload(&queue, &color, &base_color, w, h);
        };
        let run = |post: &mut Post, settings: &Settings| -> Vec<u8> {
            let mut encoder = device.create_command_encoder(&Default::default());
            post.run(&device, &queue, &mut encoder, &color, &depth, settings)
                .unwrap();
            queue.submit([encoder.finish()]);
            read_rgba(&device, &queue, &color, w, h)
        };

        upload_base();
        let mut outline = Settings::default();
        outline
            .apply(
                "D3DOutlineVideoEffect",
                &json!({"Thickness": 2.0, "Color": "#FFFF0000", "Opacity": 100.0, "Blur": 0.0}),
                0,
                10,
            )
            .unwrap();
        let out = run(&mut post, &outline);
        assert_eq!(px(&out, w, 2, 2), [0, 0, 0, 0]);
        assert_eq!(px(&out, w, 32, 32), [255, 255, 255, 255]);
        let edge = px(&out, w, 21, 32);
        assert!(
            edge[0] > 200 && edge[1] == 0 && edge[2] == 0 && edge[3] > 200,
            "outline edge {edge:?}"
        );

        upload_base();
        let mut only = Settings::default();
        only.apply(
            "D3DOutlineVideoEffect",
            &json!({"Thickness": 2.0, "Color": "#FFFF0000", "Opacity": 100.0, "OutlineOnly": true}),
            0,
            10,
        )
        .unwrap();
        let out = run(&mut post, &only);
        assert_eq!(px(&out, w, 32, 32), [0, 0, 0, 0]);
        assert_eq!(px(&out, w, 2, 2), [0, 0, 0, 0]);
        let edge = px(&out, w, 21, 32);
        assert!(edge[0] > 200 && edge[3] > 200, "outline-only {edge:?}");

        upload_base();
        let mut fog = Settings::default();
        fog.apply(
            "D3DAtmosphereVideoEffect",
            &json!({
                "EnableFog": true,
                "FogColor": "#FF808080",
                "FogDensity": 50.0,
                "FogStart": 0.0,
                "FogEnd": 1000.0,
                "FogBackgroundBlend": 0.0,
                "GodRayIntensity": 0.0
            }),
            0,
            10,
        )
        .unwrap();
        let out = run(&mut post, &fog);
        assert_eq!(px(&out, w, 2, 2), [0, 0, 0, 0]);
        let center = px(&out, w, 32, 32);
        assert_eq!(center[3], 255);
        assert!(
            (130..=180).contains(&center[0])
                && (130..=180).contains(&center[1])
                && (130..=180).contains(&center[2]),
            "fogged center {center:?}"
        );

        upload_base();
        let mut dof = Settings::default();
        dof.apply(
            "D3DDepthOfFieldVideoEffect",
            &json!({
                "FocusDistance": 10.0,
                "Aperture": 100.0,
                "FocusRange": 10.0,
                "NearBlurScale": 100.0,
                "FarBlurScale": 100.0,
                "MaxBlur": 15.0
            }),
            0,
            10,
        )
        .unwrap();
        let out = run(&mut post, &dof);
        assert_eq!(px(&out, w, 2, 2), [0, 0, 0, 0]);

        // Full opaque split field: focus inside the range is exact, far blur mixes.
        let mut split_color = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let c = if x < w / 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                };
                split_color[i..i + 4].copy_from_slice(&c);
            }
        }
        upload(&queue, &color, &split_color, w, h);
        let mut focused = Settings::default();
        focused
            .apply(
                "D3DDepthOfFieldVideoEffect",
                &json!({"FocusDistance": 1000.0, "Aperture": 30.0, "FocusRange": 100.0}),
                0,
                10,
            )
            .unwrap();
        let out = run(&mut post, &focused);
        assert_eq!(px(&out, w, 31, 32), [255, 0, 0, 255]);
        assert_eq!(px(&out, w, 32, 32), [0, 0, 255, 255]);

        let out = run(&mut post, &dof);
        let left = px(&out, w, 31, 32);
        assert!(
            left[0] > 0 && left[0] < 255 && left[2] > 0,
            "dof boundary {left:?}"
        );
        assert_eq!(px(&out, w, 2, 32), [255, 0, 0, 255]);
    }

    #[test]
    fn gpu_outline_modes_light_sun_volumetric_fog_and_dof_bleed() {
        let Some((device, queue)) = gpu() else {
            return;
        };
        let (w, h) = (64u32, 64u32);
        let color = color_texture(&device, w, h);
        let depth = depth_texture(&device, w, h);
        let mut post = Post::new(&device);

        let mut base_color = vec![0u8; (w * h * 4) as usize];
        for y in 22..42 {
            for x in 22..42 {
                let i = ((y * w + x) * 4) as usize;
                base_color[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let upload_base = || upload(&queue, &color, &base_color, w, h);
        let clear_depth = |value: f32| {
            let view = depth.create_view(&Default::default());
            let mut init = device.create_command_encoder(&Default::default());
            init.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(value),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            queue.submit([init.finish()]);
        };
        let run = |post: &mut Post, settings: &Settings| -> Vec<u8> {
            let mut encoder = device.create_command_encoder(&Default::default());
            post.run(&device, &queue, &mut encoder, &color, &depth, settings)
                .unwrap();
            queue.submit([encoder.finish()]);
            read_rgba(&device, &queue, &color, w, h)
        };

        clear_depth(0.999);
        upload_base();

        // InvertedHull3D ignores Blur; ScreenSpace blurs the silhouette.
        let mut hull = Settings::default();
        hull.apply(
            "D3DOutlineVideoEffect",
            &json!({"Mode": "InvertedHull3D", "Thickness": 2.0, "Blur": 10.0, "Color": "#FFFF0000"}),
            0,
            10,
        )
        .unwrap();
        let out = run(&mut post, &hull);
        let edge = px(&out, w, 21, 32);
        assert!(edge[0] > 200 && edge[3] > 200, "hull edge {edge:?}");
        assert_eq!(px(&out, w, 18, 32), [0, 0, 0, 0]);

        upload_base();
        let mut screen = Settings::default();
        screen
            .apply(
                "D3DOutlineVideoEffect",
                &json!({"Mode": "ScreenSpace", "Thickness": 2.0, "Blur": 10.0, "Color": "#FFFF0000"}),
                0,
                10,
            )
            .unwrap();
        let out = run(&mut post, &screen);
        let halo = px(&out, w, 18, 32);
        assert!(halo[0] > 0 && halo[3] > 0, "screen halo {halo:?}");

        // World-space hull thickness scales with depth (1000 px -> 4 px here).
        upload_base();
        let mut world = Settings::default();
        world
            .apply(
                "D3DOutlineVideoEffect",
                &json!({
                    "Mode": "InvertedHull3D",
                    "Thickness": 4.0,
                    "WorldSpaceThickness": true,
                    "Color": "#FFFF0000"
                }),
                0,
                10,
            )
            .unwrap();
        let out = run(&mut post, &world);
        assert!(px(&out, w, 18, 32)[0] > 0, "world edge missing");
        assert_eq!(px(&out, w, 17, 32), [0, 0, 0, 0]);

        // DOF matches upstream: transparent background can receive blurred
        // foreground colour instead of being skipped.
        upload_base();
        let mut dof = Settings::default();
        dof.apply(
            "D3DDepthOfFieldVideoEffect",
            &json!({
                "FocusDistance": 10.0,
                "Aperture": 100.0,
                "FocusRange": 10.0,
                "NearBlurScale": 100.0,
                "FarBlurScale": 100.0,
                "MaxBlur": 15.0
            }),
            0,
            10,
        )
        .unwrap();
        let out = run(&mut post, &dof);
        let bleed = px(&out, w, 19, 32);
        assert!(bleed[0] > 0 && bleed[3] > 0, "dof bleed {bleed:?}");
        assert_eq!(px(&out, w, 2, 2), [0, 0, 0, 0]);

        // God rays follow Settings.light; a light in front projects the sun to
        // screen centre, while a light behind falls back off-centre.
        clear_depth(1.0);
        upload(&queue, &color, &vec![0u8; (w * h * 4) as usize], w, h);
        let mut god = Settings::default();
        god.apply(
            "D3DAtmosphereVideoEffect",
            &json!({
                "EnableFog": false,
                "EnableGodRays": true,
                "GodRayIntensity": 100.0,
                "GodRayColor": "#FFFFFFFF",
                "FogBackgroundBlend": 0.0
            }),
            0,
            10,
        )
        .unwrap();
        god.light = Some([0.0, 0.0, -1.0]);
        let front = run(&mut post, &god);
        let center = px(&front, w, 32, 32);
        assert!(center[0] > 150 && center[3] > 120, "front sun {center:?}");
        upload(&queue, &color, &vec![0u8; (w * h * 4) as usize], w, h);
        god.light = Some([0.0, 0.0, 1.0]);
        let back = run(&mut post, &god);
        let behind = px(&back, w, 32, 32);
        assert!(
            center[3] > behind[3] + 20,
            "front {center:?} should beat behind {behind:?}"
        );

        // Volumetric fog on a transparent background writes premultiplied
        // scatter and alpha instead of taking the analytical background path.
        upload(&queue, &color, &vec![0u8; (w * h * 4) as usize], w, h);
        let mut vol = Settings::default();
        vol.apply(
            "D3DAtmosphereVideoEffect",
            &json!({
                "EnableFog": true,
                "EnableGodRays": false,
                "FogMode": "Volumetric",
                "FogColor": "#FF808080",
                "FogDensity": 50.0,
                "FogStart": 0.0,
                "FogEnd": 1000.0,
                "FogBackgroundBlend": 100.0,
                "VolumetricMaxDistance": 1000.0,
                "VolumetricQuality": "Low",
                "VolumetricNoiseStrength": 0.0
            }),
            0,
            10,
        )
        .unwrap();
        let out = run(&mut post, &vol);
        let bg = px(&out, w, 32, 32);
        assert!(bg[3] > 100 && bg[0] > 20, "volumetric background {bg:?}");
    }

    const BODY_SHADER: &str = r#"
@vertex
fn vs(@location(0) pos: vec3<f32>) -> @builtin(position) vec4<f32> {
    let w = 1000.0 - pos.z;
    return vec4<f32>(pos.xy * 2000.0 / 64.0, w - 1.0, w);
}

@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 1.0, 1.0, 1.0);
}
"#;

    fn hull_test_cube(h: f32) -> Arc<Vec<[f32; 10]>> {
        let faces: [([[f32; 3]; 4], [f32; 3]); 6] = [
            (
                [[-h, -h, h], [h, -h, h], [h, h, h], [-h, h, h]],
                [0.0, 0.0, 1.0],
            ),
            (
                [[h, -h, -h], [-h, -h, -h], [-h, h, -h], [h, h, -h]],
                [0.0, 0.0, -1.0],
            ),
            (
                [[h, -h, h], [h, -h, -h], [h, h, -h], [h, h, h]],
                [1.0, 0.0, 0.0],
            ),
            (
                [[-h, -h, -h], [-h, -h, h], [-h, h, h], [-h, h, -h]],
                [-1.0, 0.0, 0.0],
            ),
            (
                [[-h, h, h], [h, h, h], [h, h, -h], [-h, h, -h]],
                [0.0, 1.0, 0.0],
            ),
            (
                [[-h, -h, -h], [h, -h, -h], [h, -h, h], [-h, -h, h]],
                [0.0, -1.0, 0.0],
            ),
        ];
        let mut mesh = Vec::with_capacity(36);
        for (p, n) in faces {
            for tri in [[p[0], p[1], p[2]], [p[0], p[2], p[3]]] {
                for v in tri {
                    mesh.push([v[0], v[1], v[2], n[0], n[1], n[2], 1.0, 1.0, 1.0, 1.0]);
                }
            }
        }
        Arc::new(mesh)
    }

    fn hull_test_draw(mesh: Arc<Vec<[f32; 10]>>) -> super::super::Draw {
        super::super::Draw {
            name: "hull".into(),
            mesh,
            params: [
                [0.0, 0.0, 0.0, 1000.0],
                [1.0, 1.0, 1.0, 1.0],
                [0.0, 0.0, 0.0, 0.0],
                [1.0; 4],
                [64.0, 64.0, 0.0, 0.0],
            ],
            ..Default::default()
        }
    }

    fn body_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
        const BODY_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hull test body"),
            source: wgpu::ShaderSource::Wgsl(BODY_SHADER.into()),
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hull test body"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 10]>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &BODY_ATTRS,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: POST_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        })
    }

    #[test]
    fn gpu_hull_geometry_modes_smooth_depth_bias_and_outline_only() {
        let Some((device, queue)) = gpu() else {
            return;
        };
        let (w, h) = (64u32, 64u32);
        let color = color_texture(&device, w, h);
        let depth = depth_texture(&device, w, h);
        let mut post = Post::new(&device);
        let mesh = hull_test_cube(10.0);
        let draws = [hull_test_draw(mesh.clone())];
        let body = body_pipeline(&device);
        let body_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hull test body"),
            contents: bytemuck::cast_slice(mesh.as_slice()),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let render_body = || {
            let color_view = color.create_view(&Default::default());
            let depth_view = depth.create_view(&Default::default());
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("hull test body"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&body);
                pass.set_vertex_buffer(0, body_vb.slice(..));
                pass.draw(0..mesh.len() as u32, 0..1);
            }
            queue.submit([encoder.finish()]);
        };
        let run_hull = |post: &mut Post, settings: &mut Settings| -> Vec<u8> {
            let mut encoder = device.create_command_encoder(&Default::default());
            post.hull(
                &device,
                &queue,
                &mut encoder,
                &color,
                &depth,
                &draws,
                settings,
            )
            .unwrap();
            queue.submit([encoder.finish()]);
            read_rgba(&device, &queue, &color, w, h)
        };

        // Flat normals on a head-on cube cannot expand the front-facing
        // silhouette; smooth normals average corner normals outward.
        let mut flat = Settings::default();
        flat.apply(
            "D3DOutlineVideoEffect",
            &json!({
                "Mode": "InvertedHull3D",
                "Thickness": 3.0,
                "SmoothNormals": false,
                "Color": "#FFFF0000"
            }),
            0,
            10,
        )
        .unwrap();
        render_body();
        let out = run_hull(&mut post, &mut flat);
        assert!(flat.outline.is_none());
        assert_eq!(px(&out, w, 32, 32), [255, 255, 255, 255]);
        assert_eq!(px(&out, w, 20, 32), [0, 0, 0, 0]);

        // Auto with blur disabled uses the hull path and smooth normals make
        // the expanded silhouette visible outside the body.
        let mut auto = Settings::default();
        auto.apply(
            "D3DOutlineVideoEffect",
            &json!({
                "Mode": "Auto",
                "Thickness": 3.0,
                "SmoothNormals": true,
                "Color": "#FFFF0000"
            }),
            0,
            10,
        )
        .unwrap();
        render_body();
        let out = run_hull(&mut post, &mut auto);
        assert!(auto.outline.is_none());
        let edge = px(&out, w, 20, 32);
        assert!(edge[0] > 200 && edge[3] > 200, "smooth hull edge {edge:?}");
        assert_eq!(px(&out, w, 32, 32), [255, 255, 255, 255]);
        assert_eq!(px(&out, w, 5, 5), [0, 0, 0, 0]);

        // World-space thickness expands in world units rather than pixels.
        let mut world = Settings::default();
        world
            .apply(
                "D3DOutlineVideoEffect",
                &json!({
                    "Mode": "InvertedHull3D",
                    "Thickness": 4.0,
                    "WorldSpaceThickness": true,
                    "SmoothNormals": true,
                    "Color": "#FFFF0000"
                }),
                0,
                10,
            )
            .unwrap();
        render_body();
        let out = run_hull(&mut post, &mut world);
        let edge = px(&out, w, 20, 32);
        assert!(edge[0] > 200 && edge[3] > 200, "world hull edge {edge:?}");
        assert_eq!(px(&out, w, 5, 5), [0, 0, 0, 0]);

        // Negative depth bias pulls the hull in front of the body.
        let mut bias = Settings::default();
        bias.apply(
            "D3DOutlineVideoEffect",
            &json!({
                "Mode": "InvertedHull3D",
                "Thickness": 3.0,
                "SmoothNormals": true,
                "DepthBias": -0.02,
                "Color": "#FFFF0000"
            }),
            0,
            10,
        )
        .unwrap();
        render_body();
        let out = run_hull(&mut post, &mut bias);
        let center = px(&out, w, 32, 32);
        assert!(
            center[0] > 200 && center[1] < 50 && center[3] > 200,
            "negative bias center {center:?}"
        );

        // OutlineOnly clears the 3D group's color target while preserving
        // body depth so the hull stays an outline.
        let mut only = Settings::default();
        only.apply(
            "D3DOutlineVideoEffect",
            &json!({
                "Mode": "InvertedHull3D",
                "Thickness": 3.0,
                "SmoothNormals": true,
                "OutlineOnly": true,
                "Color": "#FFFF0000"
            }),
            0,
            10,
        )
        .unwrap();
        render_body();
        let out = run_hull(&mut post, &mut only);
        assert_eq!(px(&out, w, 32, 32), [0, 0, 0, 0]);
        let edge = px(&out, w, 20, 32);
        assert!(edge[0] > 200 && edge[3] > 200, "outline-only edge {edge:?}");
        assert_eq!(px(&out, w, 5, 5), [0, 0, 0, 0]);

        // Screen-space outlines stay in Settings for the post run pass.
        let mut screen = Settings::default();
        screen
            .apply(
                "D3DOutlineVideoEffect",
                &json!({
                    "Mode": "ScreenSpace",
                    "Thickness": 2.0,
                    "Blur": 0.0,
                    "Color": "#FFFF0000"
                }),
                0,
                10,
            )
            .unwrap();
        render_body();
        let _ = run_hull(&mut post, &mut screen);
        assert!(screen.outline.is_some());
    }
}
