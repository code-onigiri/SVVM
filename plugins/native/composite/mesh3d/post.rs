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

const POST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const FOCAL: f32 = 1000.0;
const UNIFORM_BYTES: usize = 256;
const UNIFORM_SLOTS: usize = 8;

const MODE_OUTLINE_MASK: f32 = 0.0;
const MODE_BLUR_H: f32 = 1.0;
const MODE_BLUR_V: f32 = 2.0;
const MODE_OUTLINE_COMPOSITE: f32 = 3.0;
const MODE_DOF: f32 = 4.0;
const MODE_FOG: f32 = 5.0;

// Light direction toward the light for the default directional light in gpu.rs.
const LIGHT_TOWARD: [f32; 3] = [-0.4, 0.6, 0.7];
// Deterministic screen-space light centre for god rays (no light data in post).
const SUN_UV: [f32; 2] = [0.75, 0.20];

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

fn outline_mask(px: vec2<i32>) -> f32 {
    let uv = (vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(0.5, 0.5)) * u.dims.zw;
    let center = geom_mask(px);
    let thickness = max(u.p0.x, 0.0);
    if (thickness <= 0.01) {
        return center;
    }
    let quality = min(max(i32(round(u.p0.z)), 8), 64);
    let rings: i32 = 3;
    var best = center;
    for (var ring = 1; ring <= rings; ring = ring + 1) {
        let radius = thickness * (f32(ring) / f32(rings));
        let weight = 1.0 - smoothstep(max(thickness - 0.5, 0.0), thickness + 0.5, radius);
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
    return clamp(best, 0.0, 1.0);
}

fn blur_pass(px: vec2<i32>) -> vec4<f32> {
    let uv = (vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(0.5, 0.5)) * u.dims.zw;
    let sigma = max(u.blur.z, 0.001);
    let radius = clamp(u.blur.w, 1.0, 128.0);
    let dir = vec2<f32>(u.blur.x, u.blur.y) * u.dims.zw;
    let taps: i32 = 12;
    var sum = textureSampleLevel(src_tex, src_samp, uv, 0.0).r;
    var wsum = 1.0;
    for (var i = 1; i <= taps; i = i + 1) {
        let off = (f32(i) / f32(taps)) * radius;
        let x = off / sigma;
        let w = exp(-0.5 * x * x);
        let uv_a = clamp(uv + dir * off, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
        let uv_b = clamp(uv - dir * off, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
        let a = textureSampleLevel(src_tex, src_samp, uv_a, 0.0).r;
        let b = textureSampleLevel(src_tex, src_samp, uv_b, 0.0).r;
        sum = sum + (a + b) * w;
        wsum = wsum + 2.0 * w;
    }
    let v = clamp(sum / max(wsum, 1e-5), 0.0, 1.0);
    return vec4<f32>(v, v, v, 1.0);
}

fn outline_composite(px: vec2<i32>) -> vec4<f32> {
    let uv = (vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(0.5, 0.5)) * u.dims.zw;
    let base = aux_px(px);
    let center = geom_mask(px);
    let outline_alpha = clamp(textureSampleLevel(src_tex, src_samp, uv, 0.0).r, 0.0, 1.0);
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

fn linear_depth(d: f32) -> f32 {
    if (d >= 0.999999) {
        return 100000.0;
    }
    // mesh3d projects with clip.z = w - 1, clip.w = w (WebGPU NDC z 0..1),
    // so depth = 1 - 1/w and w = 1 / (1 - depth) is the distance in pixels.
    return min(1.0 / max(1.0 - d, 1e-6), 100000.0);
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
    // Keep transparent/background pixels untouched: effects are scoped to the
    // rendered group in this target.
    if (center.a <= 0.0001 || d >= 0.99999) {
        return center;
    }
    let pix = vec2<f32>(f32(px.x), f32(px.y));
    let ign = fract(52.9829189 * fract(dot(pix, vec2<f32>(0.06711056, 0.00583715))));
    let angle = ign * 6.2831853;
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

fn hash_noise(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.5453);
}

fn vnoise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let n000 = hash_noise(i + vec3<f32>(0.0, 0.0, 0.0));
    let n100 = hash_noise(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash_noise(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash_noise(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash_noise(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash_noise(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash_noise(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash_noise(i + vec3<f32>(1.0, 1.0, 1.0));
    let nx00 = mix(n000, n100, w.x);
    let nx10 = mix(n010, n110, w.x);
    let nx01 = mix(n001, n101, w.x);
    let nx11 = mix(n011, n111, w.x);
    let nxy0 = mix(nx00, nx10, w.y);
    let nxy1 = mix(nx01, nx11, w.y);
    return mix(nxy0, nxy1, w.z);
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
    var in_scatter = u.fog_color.rgb + u.fog_color.rgb * hg * scatter_strength * 0.35;
    if (fog_mode > 0.5 && fog_mode < 1.5) {
        in_scatter = in_scatter * clamp(u.god_params.z, 0.0, 5.0);
    }
    let effective = select(dist, end, is_bg);
    if (fog_mode > 1.5) {
        let dist_factor = clamp((effective - start) / max(end - start, 1.0), 0.0, 1.0);
        let height_factor = exp(-max(0.0, base_y - world.y) / falloff);
        let amount = clamp(dist_factor * density * mix(1.0, height_factor * 1.4, height_str), 0.0, 1.0);
        return FogOut(in_scatter, 1.0 - amount);
    }
    var path_len = max(effective - start, 0.0);
    if (fog_mode > 0.5 && fog_mode < 1.5) {
        path_len = min(path_len, max(u.god_params.w, 0.0));
    }
    if (path_len <= 0.01) {
        return FogOut(vec3<f32>(0.0), 1.0);
    }
    let dist_range = max(end - start, 100.0);
    var sigma = (density * 3.2) / dist_range;
    if (fog_mode > 0.5 && fog_mode < 1.5) {
        let scale = max(u.vol_noise.y, 1.0);
        let p = world / scale + vec3<f32>(u.vol_noise.z / scale, 0.0, 0.0);
        let n = vnoise(p) * 2.0 - 1.0;
        sigma = sigma * max(1.0 + n * clamp(u.vol_noise.x, 0.0, 1.0), 0.0);
    }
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

fn god_rays(uv: vec2<f32>, px: vec2<i32>) -> vec3<f32> {
    let intensity = u.fog_ray.y;
    if (intensity <= 0.001) {
        return vec3<f32>(0.0);
    }
    let samples: i32 = 16;
    let sun = u.god_params.xy;
    let aspect = u.light.w;
    var delta = (uv - sun) * ((1.0 / f32(samples)) * u.fog_ray.w);
    let pix = vec2<f32>(f32(px.x), f32(px.y));
    let ign = fract(52.9829189 * fract(dot(pix, vec2<f32>(0.06711056, 0.00583715))));
    var tc = uv - delta * ign;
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
            let sky = select(
                ray_col,
                min(bg.rgb / max(bg.a, 1e-4), vec3<f32>(4.0, 4.0, 4.0)) * 0.65 + ray_col * 0.6,
                bg.a > 0.5,
            );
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
    if (is_bg) {
        var premul = src.rgb;
        var alpha = clamp(src.a, 0.0, 1.0);
        if (fog_on) {
            let bg_blend = clamp(u.fog_ray.x, 0.0, 1.0);
            if (bg_blend > 0.001) {
                let ndc_x = uv.x * 2.0 - 1.0;
                let ndc_y = 1.0 - uv.y * 2.0;
                let w = 25000.0;
                let far_pos = vec3<f32>(
                    ndc_x * u.dims.x * w / (2.0 * 1000.0),
                    ndc_y * u.dims.y * w / (2.0 * 1000.0),
                    1000.0 - w,
                );
                let fog = analytical_fog(far_pos, u.fog_range.y, true);
                let amount = clamp((1.0 - fog.trans) * bg_blend, 0.0, 1.0);
                premul = premul * (1.0 - amount) + fog.scatter * amount;
                alpha = clamp(alpha + amount * (1.0 - alpha), 0.0, 1.0);
            }
        }
        if (god_on) {
            let luma = dot(god, vec3<f32>(0.2126, 0.7152, 0.0722));
            let ray_alpha = clamp(luma / (1.0 + luma) * 1.4, 0.0, 1.0);
            let contrib = god * ray_alpha * (1.0 - alpha);
            let out_a = clamp(alpha + ray_alpha * (1.0 - alpha), 0.0, 1.0);
            return vec4<f32>(premul + contrib, out_a);
        }
        if (alpha <= 1e-4) {
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
        return vec4<f32>(premul, alpha);
    }
    var straight = src.rgb / max(src.a, 1e-4);
    var changed = false;
    if (fog_on) {
        let w = min(1.0 / max(1.0 - d, 1e-6), 100000.0);
        let ndc_x = uv.x * 2.0 - 1.0;
        let ndc_y = 1.0 - uv.y * 2.0;
        let world = vec3<f32>(
            ndc_x * u.dims.x * w / (2.0 * 1000.0),
            ndc_y * u.dims.y * w / (2.0 * 1000.0),
            1000.0 - w,
        );
        let fog = analytical_fog(world, w, false);
        if (fog.trans < 0.999999) {
            straight = straight * fog.trans + fog.scatter * (1.0 - fog.trans);
            changed = true;
        }
    }
    if (god_on) {
        straight = straight + god;
        changed = true;
    }
    if (!changed) {
        return src;
    }
    return vec4<f32>(straight * src.a, src.a);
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
}

impl Outline {
    fn active(&self) -> bool {
        self.outline_only || (self.color[3] > 0.001 && self.thickness + self.blur > 0.001)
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
}

/// Post effect parameters gathered from the clips of one rendered group.
#[derive(Clone, Debug, Default)]
pub(super) struct Settings {
    outline: Option<Outline>,
    dof: Option<Dof>,
    atmosphere: Option<Atmosphere>,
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
                self.atmosphere = Some(atmosphere);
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
    let mode = enum_number(&value, &["auto", "invertedhull3d", "screenspace"], 0);
    mode.clamp(0, 2)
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
            if text.starts_with("vol") {
                1
            } else if text.starts_with("lin") {
                2
            } else if text.starts_with("exp") {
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
            if text.starts_with("low") {
                16
            } else if text.starts_with("high") {
                48
            } else if text.starts_with("med") {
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
    // All modes use the depth silhouette in this post pass. Inverted-hull mode
    // is a geometry pass upstream and is represented by the same depth edge.
    let _mode = outline_mode(p, local, duration);
    let thickness = number(p, "Thickness", 4.0, local, duration)?.clamp(0.0, 500.0);
    let _world_space = flag(p, "WorldSpaceThickness", false, local, duration);
    let color = color(p, "Color", [0.0, 0.0, 0.0, 1.0], local, duration);
    let opacity = number(p, "Opacity", 100.0, local, duration)?.clamp(0.0, 100.0) / 100.0;
    let blur = number(p, "Blur", 0.0, local, duration)?.clamp(0.0, 100.0);
    let quality = number(p, "Quality", 16.0, local, duration)?
        .round()
        .clamp(8.0, 64.0);
    let outline_only = flag(p, "OutlineOnly", false, local, duration);
    let _depth_bias = number(p, "DepthBias", 0.0005, local, duration)?.clamp(-0.05, 0.05);
    let _smooth = flag(p, "SmoothNormals", true, local, duration);
    Ok(Outline {
        color: [color[0], color[1], color[2], color[3] * opacity],
        thickness,
        blur,
        quality,
        outline_only,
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

pub(super) struct Post {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: Vec<wgpu::Buffer>,
    target: Option<PostTarget>,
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
        Self {
            pipeline,
            layout,
            sampler,
            uniforms,
            target: None,
        }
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
        let len = (LIGHT_TOWARD[0] * LIGHT_TOWARD[0]
            + LIGHT_TOWARD[1] * LIGHT_TOWARD[1]
            + LIGHT_TOWARD[2] * LIGHT_TOWARD[2])
            .sqrt();
        let light = [
            LIGHT_TOWARD[0] / len,
            LIGHT_TOWARD[1] / len,
            LIGHT_TOWARD[2] / len,
            width as f32 / height.max(1) as f32,
        ];
        let Self {
            pipeline,
            layout,
            sampler,
            uniforms,
            target,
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
            let mut p = base(MODE_OUTLINE_MASK);
            put(&mut p, 2, ol.color);
            put(
                &mut p,
                3,
                [
                    ol.thickness,
                    ol.blur,
                    ol.quality,
                    if ol.outline_only { 1.0 } else { 0.0 },
                ],
            );
            let dst = other(current);
            pass(&p, current, dst)?;
            current = dst;
            if ol.blur > 0.05 {
                let sigma = ol.blur.max(0.05);
                let radius = (3.0 * sigma).ceil().clamp(1.0, 128.0);
                for (mode, dir) in [(MODE_BLUR_H, [1.0, 0.0]), (MODE_BLUR_V, [0.0, 1.0])] {
                    let mut bp = base(mode);
                    put(&mut bp, 15, [dir[0], dir[1], sigma, radius]);
                    let dst = other(current);
                    pass(&bp, current, dst)?;
                    current = dst;
                }
            }
            let mut cp = base(MODE_OUTLINE_COMPOSITE);
            put(&mut cp, 2, ol.color);
            put(
                &mut cp,
                3,
                [
                    ol.thickness,
                    ol.blur,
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
            put(
                &mut p,
                7,
                [
                    atmo.fog_color[0],
                    atmo.fog_color[1],
                    atmo.fog_color[2],
                    atmo.density,
                ],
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
            put(
                &mut p,
                10,
                [
                    atmo.bg_blend,
                    atmo.god_intensity,
                    atmo.god_decay,
                    atmo.god_density,
                ],
            );
            put(
                &mut p,
                11,
                [atmo.god_color[0], atmo.god_color[1], atmo.god_color[2], 0.0],
            );
            put(
                &mut p,
                12,
                [
                    SUN_UV[0],
                    SUN_UV[1],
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
}
