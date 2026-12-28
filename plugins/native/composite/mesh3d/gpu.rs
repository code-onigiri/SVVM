use super::Vertex;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Weak, mpsc};
use wgpu::util::DeviceExt;

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const UNIFORM_FLOATS: usize = 384;
const UNIFORM_BYTES: usize = UNIFORM_FLOATS * 4;
const UNIFORM_BINDING: u64 = UNIFORM_BYTES as u64;
const SHADOW_SIZE: u32 = 1024;
const MAX_TEXTURES: usize = 256;
const MAX_UVS: usize = 256;
const MAX_LIGHTS: usize = 16;
const ENV_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEFAULT_LIGHT_DIR: [f32; 3] = [0.4, -0.6, -0.7];
const DEFAULT_LIGHT_INTENSITY: f32 = 1.0;

const ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4];
const UV_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![3 => Float32x2];

const SHADER: &str = concat!(
    include_str!("noise.wgsl"),
    r#"
struct Light {
    // position xyz, kind (0 directional, 1 point, 2 spot, 3 area)
    pos_kind: vec4<f32>,
    // direction xyz from light towards scene, range (0 = unbounded)
    dir_range: vec4<f32>,
    // rgb, intensity
    color_int: vec4<f32>,
    // cos inner, cos outer, area width, area height
    spot_area: vec4<f32>,
};

struct Uniforms {
    model: mat4x4<f32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    tint: vec4<f32>,
    // focal px, unlit, logical width, logical height
    view: vec4<f32>,
    light_vp: mat4x4<f32>,
    // metallic, roughness, ambient intensity, shadow strength
    material: vec4<f32>,
    // textured, shadow map valid, env map valid, light count
    flags: vec4<f32>,
    // env rotation rad, env intensity, env max mip, shadow light index + 1
    env: vec4<f32>,
    lights: array<Light, 16>,
    emission: vec4<f32>,
    coat: vec4<f32>,
    skin: vec4<f32>,
    brush: vec4<f32>,
    options: vec4<f32>,
    maps: vec4<f32>,
    wire_color: vec4<f32>,
    wire_emission: vec4<f32>,
    noise: array<vec4<f32>,7>,
    workbench: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var color_samp: sampler;
@group(2) @binding(0) var shadow_tex: texture_depth_2d;
@group(2) @binding(1) var shadow_samp: sampler_comparison;
@group(2) @binding(2) var normal_tex: texture_2d<f32>;
@group(2) @binding(3) var rough_tex: texture_2d<f32>;
@group(2) @binding(4) var glow_tex: texture_2d<f32>;
@group(3) @binding(0) var env_tex: texture_2d<f32>;
@group(3) @binding(1) var env_samp: sampler;

struct In {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv: vec2<f32>,
};
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) world: vec3<f32>,
    @location(4) bary: vec3<f32>,
    @location(5) local: vec3<f32>,
};

@vertex fn vs(v: In, @builtin(vertex_index) index: u32) -> Out {
    let world = (u.model * vec4<f32>(v.pos, 1.0)).xyz;
    // Camera sits at (0, 0, focal) looking down -Z; Z points toward the viewer.
    let focal = max(u.view.x, 1.0);
    let w = focal - world.z;
    // Homogeneous near-plane clipping, infinite far plane. World origin is canvas centre.
    var o: Out;
    o.pos = vec4<f32>(world.xy * (2.0 * focal) / u.view.zw, w - 1.0, w);
    o.normal = u.n0.xyz * v.normal.x + u.n1.xyz * v.normal.y + u.n2.xyz * v.normal.z;
    o.color = v.color;
    o.uv = v.uv;
    o.world = world;
    o.local = v.pos / 150.0;
    let vi = index % 3u;
    o.bary = vec3<f32>(
        select(0.0, 1.0, vi == 0u),
        select(0.0, 1.0, vi == 1u),
        select(0.0, 1.0, vi == 2u),
    );
    return o;
}

@vertex fn shadow_vs(v: In) -> @builtin(position) vec4<f32> {
    return u.light_vp * (u.model * vec4<f32>(v.pos, 1.0));
}

const PI: f32 = 3.14159265;

fn safe_normalize(v: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    return select(vec3<f32>(0.0, 0.0, 1.0), v / len, len > 1e-6);
}

// Cook-Torrance GGX terms matching upstream LightingShaderCode.hlsl.
fn distribution_ggx(ndh: f32, roughness: f32) -> f32 {
    let a = max(roughness * roughness, 0.0025);
    let a2 = a * a;
    let denom = ndh * ndh * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denom * denom, 1e-6);
}

fn geometry_schlick_ggx(ndv: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = r * r * 0.125;
    return ndv / max(ndv * (1.0 - k) + k, 1e-5);
}

fn geometry_smith(ndv: f32, ndl: f32, roughness: f32) -> f32 {
    return geometry_schlick_ggx(ndv, roughness) * geometry_schlick_ggx(ndl, roughness);
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let x = clamp(1.0 - cos_theta, 0.0, 1.0);
    let x2 = x * x;
    return f0 + (vec3<f32>(1.0) - f0) * (x2 * x2 * x);
}

fn d_ggx_aniso(ndh: f32, tdh: f32, bdh: f32, ax: f32, ay: f32) -> f32 {
    let a2 = ax * ay;
    let v = vec3<f32>(ay * tdh, ax * bdh, a2 * ndh);
    let w2 = a2 / max(dot(v, v), 1e-6);
    return a2 * w2 * w2 * (1.0 / PI);
}

fn v_smith_ggx_correlated_aniso(
    ndv: f32,
    ndl: f32,
    tdv: f32,
    bdv: f32,
    tdl: f32,
    bdl: f32,
    ax: f32,
    ay: f32,
) -> f32 {
    let lambda_v = ndl * length(vec3<f32>(ax * tdv, ay * bdv, ndv));
    let lambda_l = ndv * length(vec3<f32>(ax * tdl, ay * bdl, ndl));
    return 0.5 / max(lambda_v + lambda_l, 1e-5);
}

fn d_charlie(roughness: f32, ndh: f32) -> f32 {
    let inv_r = 1.0 / max(roughness * roughness, 0.005);
    let sin2h = max(1.0 - ndh * ndh, 0.005);
    return (2.0 + inv_r) * pow(sin2h, inv_r * 0.5) / (2.0 * PI);
}

fn v_ashikhmin(ndv: f32, ndl: f32) -> f32 {
    return 1.0 / max(4.0 * (ndl + ndv - ndl * ndv), 1e-4);
}

struct DirectPbr {
    diff: vec3<f32>,
    spec: vec3<f32>,
};

// Upstream EvalPbrDirectExtended (no thin film / Oren-Nayar uniforms here).
fn pbr_direct_split(
    base: vec3<f32>,
    metallic: f32,
    n: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    spec_l: vec3<f32>,
    roughness: f32,
    spec_scale: f32,
    aniso: f32,
    tangent: vec3<f32>,
    bitangent: vec3<f32>,
) -> DirectPbr {
    let ndl = max(dot(n, l), 0.0);
    let ndl_s = max(dot(n, spec_l), 0.0);
    let ndv = max(dot(n, v), 0.001);
    let h = safe_normalize(v + spec_l);
    let ndh = max(dot(n, h), 0.0);
    let vdh = max(dot(v, h), 0.0);
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let fresnel = fresnel_schlick(vdh, f0);
    var spec_term = vec3<f32>(0.0);
    if abs(aniso) > 0.001 {
        let a = max(roughness * roughness, 0.004);
        let aspect = sqrt(1.0 - clamp(abs(aniso), 0.0, 0.96) * 0.9);
        let ax = max(0.0025, a / aspect);
        let ay = max(0.0025, a * aspect);
        let tdh = dot(tangent, h);
        let bdh = dot(bitangent, h);
        let tdv = dot(tangent, v);
        let bdv = dot(bitangent, v);
        let tdl = dot(tangent, spec_l);
        let bdl = dot(bitangent, spec_l);
        let d = d_ggx_aniso(ndh, tdh, bdh, ax, ay);
        let vis = v_smith_ggx_correlated_aniso(
            ndv, max(ndl_s, 0.001), tdv, bdv, tdl, bdl, ax, ay,
        );
        spec_term = vec3<f32>(d * vis);
    } else {
        let d = distribution_ggx(ndh, roughness);
        let g = geometry_smith(ndv, max(ndl_s, 0.001), roughness);
        spec_term = vec3<f32>(d * g / max(4.0 * ndv * max(ndl_s, 0.001), 1e-4));
    }
    let matte_fade = mix(1.0 - smoothstep(0.80, 1.0, roughness) * 0.75, 1.0, metallic);
    let spec = min(spec_term * fresnel * PI * spec_scale, vec3<f32>(32.0)) * matte_fade * ndl_s;
    let kd = (vec3<f32>(1.0) - clamp(fresnel, vec3<f32>(0.0), vec3<f32>(1.0)))
        * (1.0 - metallic);
    let diff = kd * base * ndl;
    return DirectPbr(diff, spec);
}

struct TangentFrame {
    tangent: vec3<f32>,
    bitangent: vec3<f32>,
};

// Upstream ComputeAnisoTangentFrame: derivative frame rotated by `rot`.
fn tangent_frame(world: vec3<f32>, n: vec3<f32>, uv: vec2<f32>, rot: f32) -> TangentFrame {
    let dp1 = dpdx(world);
    let dp2 = dpdy(world);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    var raw_t = dp2perp * duv1.x + dp1perp * duv2.x;
    if dot(raw_t, raw_t) > 1e-8 {
        raw_t = safe_normalize(raw_t - n * dot(n, raw_t));
    } else {
        let up_ref = select(
            vec3<f32>(0.0, 1.0, 0.0),
            vec3<f32>(0.0, 0.0, 1.0),
            abs(n.y) > 0.9,
        );
        raw_t = safe_normalize(cross(up_ref, n));
    }
    let raw_b = safe_normalize(cross(n, raw_t));
    let t = raw_t * cos(rot) + raw_b * sin(rot);
    return TangentFrame(t, cross(n, t));
}

// Upstream PerturbNormalCotangent.
fn perturb_normal(
    n: vec3<f32>,
    world: vec3<f32>,
    uv: vec2<f32>,
    sample: vec4<f32>,
    strength: f32,
) -> vec3<f32> {
    let nn = safe_normalize(n);
    if strength <= 0.0001 {
        return nn;
    }
    let xy = sample.xy * 2.0 - 1.0;
    let z = select(
        sqrt(max(1.0 - dot(xy, xy), 0.0)),
        sample.z * 2.0 - 1.0,
        sample.z > 0.05,
    );
    let map_n = safe_normalize(vec3<f32>(xy.x * strength, xy.y * strength, max(z, 0.001)));
    let dp1 = dpdx(world);
    let dp2 = dpdy(world);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, nn);
    let dp1perp = cross(nn, dp1);
    let t = dp2perp * duv1.x + dp1perp * duv2.x;
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let inv_max = max(dot(t, t), dot(b, b));
    if inv_max < 1e-10 {
        return nn;
    }
    let s = 1.0 / sqrt(inv_max);
    return safe_normalize(t * s * map_n.x + b * s * map_n.y + nn * map_n.z);
}

// Equirectangular UV for a world direction (+Y up), rotated about Y by `rot`.
fn env_uv(dir: vec3<f32>, rot: f32) -> vec2<f32> {
    let d = safe_normalize(dir);
    let s = sin(rot);
    let c = cos(rot);
    let r = vec3<f32>(d.x * c + d.z * s, d.y, -d.x * s + d.z * c);
    return vec2<f32>(
        atan2(r.x, -r.z) / (2.0 * PI) + 0.5,
        acos(clamp(r.y, -1.0, 1.0)) / PI,
    );
}

fn env_brdf_approx(f0: vec3<f32>, roughness: f32, ndotv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * ndotv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + vec3<f32>(ab.y);
}

@fragment fn fs(v: Out, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if !front && u.options.y > 0.5 { discard; }
    if u.noise[6].x > 0.0 {
        if dot(v.normal,v.world-vec3<f32>(0.0,0.0,u.view.x)) >= 0.0 { discard; }
        let noise_pixel = noise_color(v);
        if noise_pixel.a <= 0.0 { discard; }
        return noise_pixel;
    }
    var base = v.color.rgb * u.tint.rgb;
    var alpha = v.color.a * u.tint.a;
    if u.flags.x > 0.5 {
        let t = textureSampleLevel(color_tex, color_samp, v.uv, 0.0);
        base = base * t.rgb;
        alpha = alpha * t.a;
    }
    if u.workbench.x>0.0 {
        if u.workbench.y==1.0 || u.workbench.y==2.0 {base=u.tint.rgb;}
        if u.workbench.y==3.0 {base=safe_normalize(v.normal)*0.5+0.5;}
        alpha*=u.workbench.w;
    }
    // Upstream GPU barycentric wireframe overlay; maps.w = 0 disables.
    var wire_fac = 0.0;
    if u.maps.w != 0.0 {
        let d_px = max(fwidth(v.bary), vec3<f32>(1e-6));
        if u.maps.w > 0.0 {
            let dist_px = v.bary / d_px;
            let min_dist = min(dist_px.x, min(dist_px.y, dist_px.z));
            let half_w = max(u.maps.w, 0.25) * 0.5;
            wire_fac = 1.0 - smoothstep(max(half_w - 0.75, 0.0), half_w + 0.75, min_dist);
        } else {
            let d_uv = max(fwidth(v.bary), vec3<f32>(1e-5));
            let thresh = clamp(-u.maps.w * 0.08, 0.005, 0.45);
            let min_b = min(v.bary.x, min(v.bary.y, v.bary.z));
            let aa = min(d_uv.x, min(d_uv.y, d_uv.z)) * 1.25;
            wire_fac = 1.0 - smoothstep(max(thresh - aa, 0.0), thresh + aa, min_b);
        }
    }
    if wire_fac > 0.0 {
        base = mix(base, u.wire_color.rgb, wire_fac * clamp(u.wire_color.a, 0.0, 1.0));
    }
    var a = clamp(alpha, 0.0, 1.0);
    if a == 0.0 { discard; }

    var map_uv = fract(v.uv * u.brush.w);
    // Unlit must match the original tinted output exactly.
    var rgb = base;
    let unlit = select(clamp(u.view.y, 0.0, 1.0),1.0,u.workbench.x>=2.0 || u.workbench.y==3.0);
    if u.workbench.x==2.0 && u.workbench.y!=3.0 {
        let normal=safe_normalize(v.normal);
        let light=vec3<f32>(cos(u.workbench.z)*0.6,sin(u.workbench.z)*0.6,0.8);
        let t=saturate(dot(normal,light));
        rgb=base*(0.2+0.8*t)+vec3<f32>(0.35*pow(t,30.0));
    }
    if unlit < 1.0 {
        let nlen = length(v.normal);
        var n = select(vec3<f32>(0.0, 0.0, 1.0), v.normal / nlen, nlen > 1e-6);
        var uv = v.uv;
        if u.maps.z < 0.5 {
            uv = vec2<f32>(
                atan2(n.x, n.z) / (2.0 * PI) + 0.5,
                acos(clamp(n.y, -1.0, 1.0)) / PI,
            );
        }
        map_uv = fract(uv * u.brush.w);
        if u.maps.x > 0.5 {
            let sample = textureSampleLevel(normal_tex, color_samp, map_uv, 0.0);
            n = perturb_normal(n, v.world, v.uv, sample, u.brush.z);
        }
        let view_dir = safe_normalize(vec3<f32>(0.0, 0.0, max(u.view.x, 1.0)) - v.world);
        let metallic = clamp(u.material.x, 0.0, 1.0);
        var roughness = clamp(u.material.y, 0.04, 1.0);
        if u.maps.y > 0.5 {
            roughness = clamp(textureSampleLevel(rough_tex, color_samp, map_uv, 0.0).r, 0.04, 1.0);
        }
        var occlusion = 0.0;
        let ndotv = max(dot(n, view_dir), 0.001);
        let f0 = mix(vec3<f32>(0.04), base, metallic);
        let frame = tangent_frame(v.world, n, v.uv, u.brush.y);
        let shadow_idx = i32(u.env.w) - 1;
        let light_count = i32(u.flags.w);
        let sheen_w = clamp(u.coat.w, 0.0, 1.0);
        let sss_w = clamp(u.skin.w, 0.0, 1.0);
        var diff_rgb = vec3<f32>(0.0);
        var spec_rgb = vec3<f32>(0.0);

        for (var i = 0; i < 16; i = i + 1) {
            if i >= light_count { break; }
            let light = u.lights[i];
            let kind = light.pos_kind.w;
            let intensity = light.color_int.w;
            if !(intensity > 0.0001) { continue; }
            let light_pos = light.pos_kind.xyz;
            let forward = safe_normalize(light.dir_range.xyz);
            let range = light.dir_range.w;
            let color = light.color_int.rgb;
            var l = vec3<f32>(0.0, 0.0, 1.0);
            var attenuation = 1.0;
            var spec_l = l;
            var spec_scale = 1.0;
            var spec_roughness = roughness;

            if kind < 0.5 {
                // Directional: direction points from light towards scene.
                l = -forward;
                spec_l = l;
            } else if kind > 2.5 {
                // Area rectangle facing `forward`.
                let up_fallback = select(
                    vec3<f32>(0.0, 1.0, 0.0),
                    vec3<f32>(0.0, 0.0, 1.0),
                    abs(forward.y) > 0.9,
                );
                let right = safe_normalize(cross(forward, up_fallback));
                let up = safe_normalize(cross(right, forward));
                let to_pixel = v.world - light_pos;
                if dot(to_pixel, forward) <= 0.0 { continue; }
                let half_w = max(light.spot_area.z, 0.0) * 0.5;
                let half_h = max(light.spot_area.w, 0.0) * 0.5;
                let closest = light_pos
                    + right * clamp(dot(to_pixel, right), -half_w, half_w)
                    + up * clamp(dot(to_pixel, up), -half_h, half_h);
                let to_light = closest - v.world;
                let dist = length(to_light);
                l = to_light / max(dist, 0.001);
                spec_l = l;
                if range > 0.0 {
                    let falloff = clamp(1.0 - dist / range, 0.0, 1.0);
                    attenuation = falloff * falloff;
                }
                let cos_inner = light.spot_area.x;
                let cos_outer = light.spot_area.y;
                let emit_cos = clamp(dot(-l, forward), 0.0, 1.0);
                if emit_cos <= cos_outer { continue; }
                attenuation *= emit_cos
                    * clamp((emit_cos - cos_outer) / max(cos_inner - cos_outer, 0.001), 0.0, 1.0);
                // Representative point for specular.
                let rray = reflect(-view_dir, n);
                let denom = dot(rray, forward);
                if denom < -1e-4 {
                    let t_hit = dot(light_pos - v.world, forward) / denom;
                    if t_hit > 0.0 {
                        let hit = v.world + rray * t_hit - light_pos;
                        let spec_pt = light_pos
                            + right * clamp(dot(hit, right), -half_w, half_w)
                            + up * clamp(dot(hit, up), -half_h, half_h);
                        let to_spec = spec_pt - v.world;
                        let dist_spec = max(length(to_spec), 0.001);
                        spec_l = to_spec / dist_spec;
                        let a0 = max(roughness * roughness, 0.0025);
                        let cone = max(light.spot_area.z, light.spot_area.w) * 0.25;
                        let a_prime = clamp(a0 + cone / (2.0 * dist_spec), 0.0, 1.0);
                        spec_scale = (a0 * a0) / max(a_prime * a_prime, 1e-4);
                        spec_roughness = clamp(roughness + 0.08 * (1.0 - spec_scale), 0.06, 1.0);
                    }
                }
            } else {
                // Point (1) / spot (2).
                let to_light = light_pos - v.world;
                let dist = length(to_light);
                if range > 0.0 && dist >= range { continue; }
                l = to_light / max(dist, 0.001);
                spec_l = l;
                if range > 0.0 {
                    let falloff = clamp(1.0 - dist / range, 0.0, 1.0);
                    attenuation = falloff * falloff;
                }
                if kind > 1.5 {
                    let cos_inner = light.spot_area.x;
                    let cos_outer = light.spot_area.y;
                    let spot_cos = dot(-l, forward);
                    if spot_cos <= cos_outer { continue; }
                    attenuation *= clamp(
                        (spot_cos - cos_outer) / max(cos_inner - cos_outer, 0.001),
                        0.0,
                        1.0,
                    );
                }
            }
            if !(attenuation > 0.0001) { continue; }
            let raw_ndl = dot(n, l);
            let ndotl = max(raw_ndl, 0.0);
            if ndotl <= 0.0001 && sss_w <= 0.001 { continue; }

            var shadow = 1.0;
            if kind < 0.5 && i == shadow_idx && u.flags.y > 0.5 && u.material.w > 0.0 {
                let lp = u.light_vp * vec4<f32>(v.world, 1.0);
                let uv = lp.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
                if uv.x > 0.0 && uv.x < 1.0 && uv.y > 0.0 && uv.y < 1.0 {
                    let lit = textureSampleCompareLevel(shadow_tex, shadow_samp, uv, lp.z - 0.0015);
                    shadow = mix(1.0, lit, clamp(u.material.w, 0.0, 1.0));
                }
            }

            let light_rad = color * intensity * attenuation * shadow;
            occlusion = max(occlusion, 1.0 - shadow);
            var direct = pbr_direct_split(
                base, metallic, n, view_dir, l, spec_l, spec_roughness, spec_scale,
                u.brush.x, frame.tangent, frame.bitangent,
            );
            if sss_w > 0.001 {
                let w = sss_w * (1.0 - metallic);
                let wrap = 0.35;
                let wrapped = clamp(
                    (raw_ndl + wrap) / ((1.0 + wrap) * (1.0 + wrap)),
                    0.0,
                    1.0,
                );
                let shadow_band = clamp(wrapped - ndotl * 0.65, 0.0, 1.0);
                let back = l + n * 0.35;
                let h_back = select(l, safe_normalize(back), dot(back, back) > 1e-8);
                let v_back = pow(clamp(dot(view_dir, -h_back), 0.0, 1.0), 4.0);
                let sss_scatter = base * u.skin.rgb * (shadow_band * 0.75 + v_back * 0.45);
                direct.diff = mix(direct.diff, direct.diff * 0.55 + sss_scatter, w);
            }
            if sheen_w > 0.001 {
                let h = safe_normalize(view_dir + spec_l);
                let ndh = max(dot(n, h), 0.0);
                let ndl_s = max(dot(n, spec_l), 0.0);
                let dsh = d_charlie(0.5, ndh);
                let vsh = v_ashikhmin(ndotv, max(ndl_s, 0.001));
                direct.spec += base * min(dsh * vsh * PI, 12.0) * ndl_s * sheen_w;
            }
            if u.coat.x > 0.001 {
                let cc = clamp(u.coat.x, 0.0, 1.0);
                let cc_rough = 0.08;
                let h = safe_normalize(view_dir + spec_l);
                let ndh = max(dot(n, h), 0.0);
                let vdh = max(dot(view_dir, h), 0.0);
                let ndl_s = max(dot(n, spec_l), 0.0);
                let coat_f0 = vec3<f32>(0.04);
                let fc = fresnel_schlick(vdh, coat_f0).r * cc;
                let dc = distribution_ggx(ndh, cc_rough);
                let gc = geometry_smith(ndotv, max(ndl_s, 0.001), cc_rough);
                let cc_spec = min(
                    (dc * gc * fc) / max(4.0 * ndotv * max(ndl_s, 0.001), 1e-4) * PI,
                    32.0,
                );
                direct.diff *= 1.0 - fc;
                direct.spec = direct.spec * (1.0 - fc) + vec3<f32>(cc_spec) * ndl_s;
            }
            diff_rgb += direct.diff * light_rad;
            spec_rgb += direct.spec * light_rad;
        }

        let sheen_rim = pow(1.0 - clamp(ndotv, 0.0, 1.0), 3.4);
        let env_valid = u.flags.z > 0.5;
        let env_int = max(u.env.y, 0.0);
        let max_mip = max(u.env.z, 0.0);
        let amb = clamp(u.material.z, 0.0, 1.0);
        if env_valid {
            let rot = u.env.x;
            let r_vec = reflect(-view_dir, n);
            let fresnel = f0 + (max(vec3<f32>(1.0 - roughness), f0) - f0)
                * pow(1.0 - ndotv, 5.0);
            let kd = (vec3<f32>(1.0) - fresnel) * (1.0 - metallic);
            let diffuse_env = min(
                textureSampleLevel(env_tex, env_samp, env_uv(n, rot), max_mip).rgb,
                vec3<f32>(64.0),
            );
            let mip = clamp(
                pow(clamp((roughness - 0.04) / 0.96, 0.0, 1.0), 0.85) * max_mip,
                0.0,
                max_mip,
            );
            let spec_env = min(
                textureSampleLevel(env_tex, env_samp, env_uv(r_vec, rot), mip).rgb,
                vec3<f32>(256.0),
            );
            var env_diff = kd * base * diffuse_env * amb;
            var env_spec = spec_env * env_brdf_approx(f0, roughness, ndotv);
            if sss_w > 0.001 {
                let opp = min(
                    textureSampleLevel(env_tex, env_samp, env_uv(-n, rot), max_mip).rgb,
                    vec3<f32>(64.0),
                );
                env_diff += base * u.skin.rgb * opp * sss_w * amb * 0.55;
            }
            if sheen_w > 0.001 {
                env_diff += base * sheen_w * sheen_rim * diffuse_env * amb * 0.8;
            }
            if u.coat.x > 0.001 {
                let cc = clamp(u.coat.x, 0.0, 1.0);
                let cc_rough = 0.08;
                let coat_f0 = vec3<f32>(0.04);
                let cc_fres = fresnel_schlick(ndotv, coat_f0).r * cc;
                let cc_mip = clamp(
                    pow(clamp((cc_rough - 0.04) / 0.96, 0.0, 1.0), 0.85) * max_mip,
                    0.0,
                    max_mip,
                );
                let cc_env = min(
                    textureSampleLevel(
                        env_tex,
                        env_samp,
                        env_uv(reflect(-view_dir, n), rot),
                        cc_mip,
                    ).rgb,
                    vec3<f32>(256.0),
                ) * env_brdf_approx(coat_f0, cc_rough, ndotv) * cc;
                env_diff *= 1.0 - cc_fres;
                env_spec = env_spec * (1.0 - cc_fres) + cc_env;
            }
            diff_rgb += env_diff * env_int;
            spec_rgb += env_spec * env_int;
        } else {
            diff_rgb += base * amb;
            if sss_w > 0.001 {
                diff_rgb += base * u.skin.rgb * sss_w * amb * 0.55;
            }
            if sheen_w > 0.001 {
                diff_rgb += base * sheen_w * sheen_rim * amb * 0.8;
            }
        }

        var trans = u.coat.y;
        if u.options.w > 0.5 {
            trans = textureSampleLevel(glow_tex, color_samp, map_uv, 0.0).a;
        }
        trans = clamp(trans, 0.0, 1.0) * (1.0 - metallic);
        var lit_rgb = diff_rgb + spec_rgb;
        if trans > 0.0 {
            let ior = clamp(select(1.5, u.coat.z, u.coat.z > 1.0), 1.01, 3.0);
            let f = (ior - 1.0) / (ior + 1.0);
            let transmit = trans * (1.0 - f * f)
                * (1.0 - pow(1.0 - clamp(ndotv, 0.0, 1.0), 5.0));
            if env_valid {
                let refraction = refract(-view_dir, n, 1.0 / ior);
                let refr_mip = clamp(
                    pow(clamp((roughness - 0.04) / 0.96, 0.0, 1.0), 0.85) * max_mip,
                    0.0,
                    max_mip,
                );
                let behind = min(
                    textureSampleLevel(
                        env_tex,
                        env_samp,
                        env_uv(refraction, u.env.x),
                        refr_mip,
                    ).rgb,
                    vec3<f32>(256.0),
                );
                lit_rgb = diff_rgb * (1.0 - transmit)
                    + base * behind * env_int * transmit
                    + spec_rgb;
            } else {
                a *= 1.0 - transmit;
            }
        }
        if u.options.x > 0.5 {
            if occlusion <= 0.0 { discard; }
            return vec4<f32>(0.0, 0.0, 0.0, a * occlusion);
        }
        rgb = mix(lit_rgb, base, unlit);
    }
    var em = u.emission.rgb * u.emission.a;
    if u.options.z > 0.5 {
        em = textureSampleLevel(glow_tex, color_samp, map_uv, 0.0).rgb * u.emission.a;
    }
    if wire_fac > 0.0 {
        em += u.wire_emission.rgb * u.wire_emission.a * wire_fac;
    }
    rgb += em;
    // Premultiplied output; converted to straight RGBA after readback.
    return vec4<f32>(rgb * a, a);
}
"#
);

pub(super) struct Gpu {
    post: Option<super::post::Post>,
    additive: wgpu::RenderPipeline,
    shadow_layout: wgpu::BindGroupLayout,
    shadow_sampler: wgpu::Sampler,
    white_view: wgpu::TextureView,
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_info: wgpu::AdapterInfo,
    pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    env_sampler: wgpu::Sampler,
    env: Option<EnvEntry>,
    uniform: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    meshes: HashMap<usize, MeshEntry>,
    uvs: HashMap<usize, UvEntry>,
    textures: HashMap<usize, TextureEntry>,
    white_bind: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    shadow_bind: wgpu::BindGroup,
    fallback_uv: wgpu::Buffer,
    fallback_uv_count: u32,
    target: Option<Target>,
    frame: u64,
}

struct EnvEntry {
    image: Weak<image::Rgb32FImage>,
    bind_group: wgpu::BindGroup,
    max_mip: f32,
}

struct MeshEntry {
    mesh: Weak<Vec<Vertex>>,
    buffer: wgpu::Buffer,
    count: u32,
    min: [f32; 3],
    max: [f32; 3],
}

struct UvEntry {
    uv: Weak<Vec<[f32; 2]>>,
    buffer: wgpu::Buffer,
}

struct TextureEntry {
    view: wgpu::TextureView,
    image: Weak<image::RgbaImage>,
    bind_group: wgpu::BindGroup,
    last_used: u64,
}

struct Target {
    width: u32,
    height: u32,
    stride: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    readback: wgpu::Buffer,
}

impl Target {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mesh3d color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mesh3d depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_view = depth.create_view(&Default::default());
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh3d readback"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            width,
            height,
            stride,
            texture,
            view,
            depth,
            depth_view,
            readback,
        }
    }
}

impl Gpu {
    pub(super) fn new() -> Result<Self, String> {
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
                .map_err(|err| format!("mesh3d: no GPU adapter: {err}"))?;
            let adapter_info = adapter.get_info();
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("SVVM mesh3d renderer"),
                    ..Default::default()
                })
                .await
                .map_err(|err| format!("mesh3d: no GPU device: {err}"))?;
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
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
            let texture_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("mesh3d texture layout"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });
            let map_slot = |binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            };
            let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("mesh3d shadow layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                        count: None,
                    },
                    map_slot(2),
                    map_slot(3),
                    map_slot(4),
                ],
            });
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("mesh3d sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Nearest,
                ..Default::default()
            });
            let env_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("mesh3d env sampler"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            let (white_bind, white_view) = upload_texture_bind_group(
                &device,
                &queue,
                &texture_layout,
                &sampler,
                1,
                1,
                &[255, 255, 255, 255],
                1,
            )
            .ok_or_else(|| "mesh3d: failed to create fallback texture".to_string())?;
            let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("mesh3d shadow"),
                size: wgpu::Extent3d {
                    width: SHADOW_SIZE,
                    height: SHADOW_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let shadow_view = shadow_texture.create_view(&Default::default());
            let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("mesh3d shadow sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                mipmap_filter: wgpu::FilterMode::Nearest,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            });
            let shadow_bind = material_bind(
                &device,
                &shadow_layout,
                &shadow_view,
                &shadow_sampler,
                &white_view,
                &white_view,
                &white_view,
            );
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
            let vertex_buffers = [
                wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRS,
                },
                wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 2]>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &UV_ATTRS,
                },
            ];
            let create_pipeline = |add: bool| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("mesh3d"),
                    layout: Some(
                        &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                            label: None,
                            bind_group_layouts: &[
                                &layout,
                                &texture_layout,
                                &shadow_layout,
                                &texture_layout,
                            ],
                            push_constant_ranges: &[],
                        }),
                    ),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &vertex_buffers,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: COLOR_FORMAT,
                            blend: Some(wgpu::BlendState {
                                color: wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::One,
                                    dst_factor: if add {
                                        wgpu::BlendFactor::One
                                    } else {
                                        wgpu::BlendFactor::OneMinusSrcAlpha
                                    },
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
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: !add,
                        depth_compare: wgpu::CompareFunction::LessEqual,
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    multiview: None,
                    cache: None,
                })
            };
            let pipeline = create_pipeline(false);
            let additive = create_pipeline(true);
            let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mesh3d shadow"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: None,
                        bind_group_layouts: &[&layout],
                        push_constant_ranges: &[],
                    }),
                ),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("shadow_vs"),
                    compilation_options: Default::default(),
                    buffers: &vertex_buffers,
                },
                fragment: None,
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
            });
            let fallback_uv = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh3d fallback uv"),
                contents: &[0u8; 8],
                usage: wgpu::BufferUsages::VERTEX,
            });
            Ok(Self {
                post: None,
                additive,
                shadow_layout,
                shadow_sampler,
                white_view,
                device,
                queue,
                adapter_info,
                pipeline,
                shadow_pipeline,
                layout,
                texture_layout,
                sampler,
                env_sampler,
                env: None,
                uniform: None,
                meshes: HashMap::new(),
                uvs: HashMap::new(),
                textures: HashMap::new(),
                white_bind,
                shadow_view,
                shadow_bind,
                fallback_uv,
                fallback_uv_count: 1,
                target: None,
                frame: 0,
            })
        })
    }

    pub(super) fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    pub(super) fn render(
        &mut self,
        width: u32,
        height: u32,
        draws: &[super::Draw],
        lighting: &super::Lighting,
    ) -> Result<Vec<u8>, String> {
        if width == 0 || height == 0 {
            return Ok(Vec::new());
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "mesh3d: target {width}x{height} exceeds GPU texture limit {limit}"
            ));
        }
        if draws.is_empty() {
            return Ok(vec![0; width as usize * height as usize * 4]);
        }

        // Drop buffers/textures for resources the caller no longer holds.
        self.meshes.retain(|_, entry| entry.mesh.strong_count() > 0);
        self.uvs.retain(|_, entry| entry.uv.strong_count() > 0);
        self.textures
            .retain(|_, entry| entry.image.strong_count() > 0);
        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;

        let Self {
            post,
            additive,
            shadow_layout,
            shadow_sampler,
            white_view,
            device,
            queue,
            pipeline,
            shadow_pipeline,
            layout,
            texture_layout,
            adapter_info: _,
            sampler,
            env_sampler,
            env,
            uniform,
            meshes,
            uvs,
            textures,
            white_bind,
            shadow_view,
            shadow_bind,
            fallback_uv,
            fallback_uv_count,
            target,
            frame: _,
        } = self;

        let mut mesh_keys = Vec::with_capacity(draws.len());
        for draw in draws {
            if draw.mesh.is_empty() {
                mesh_keys.push(None);
            } else {
                mesh_keys.push(Some(mesh_buffer(meshes, device, &draw.mesh)));
            }
        }

        let mut uv_keys = Vec::with_capacity(draws.len());
        let mut fallback_vertices = 0u32;
        for (i, draw) in draws.iter().enumerate() {
            if mesh_keys[i].is_none() {
                uv_keys.push(None);
                continue;
            }
            if (draw.texture.is_some()
                || draw.extra.maps.iter().any(Option::is_some)
                || draw.extra.glow.is_some())
                && draw.uv.len() == draw.mesh.len()
                && !draw.uv.is_empty()
            {
                uv_keys.push(Some(uv_buffer(uvs, device, &draw.uv, &uv_keys)));
            } else {
                fallback_vertices = fallback_vertices.max(draw.mesh.len() as u32);
                uv_keys.push(None);
            }
        }
        if fallback_vertices > *fallback_uv_count {
            *fallback_uv = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh3d fallback uv"),
                size: u64::from(fallback_vertices) * 8,
                usage: wgpu::BufferUsages::VERTEX,
                mapped_at_creation: false,
            });
            *fallback_uv_count = fallback_vertices;
        }

        let max_dim = device.limits().max_texture_dimension_2d;
        let mut texture_keys = Vec::with_capacity(draws.len());
        for (i, draw) in draws.iter().enumerate() {
            let key = if mesh_keys[i].is_some() {
                draw.texture.as_ref().and_then(|image| {
                    texture_key(
                        textures,
                        device,
                        queue,
                        texture_layout,
                        sampler,
                        image,
                        frame,
                        max_dim,
                    )
                })
            } else {
                None
            };
            if key.is_none() && draw.texture.is_some() && mesh_keys[i].is_some() {
                return Err("3D texture size or count exceeds GPU limits".into());
            }
            texture_keys.push(key);
        }

        let mut bindings = HashMap::new();
        for d in draws {
            let keys = map_keys(d);
            if keys == [0; 3] {
                continue;
            }
            if bindings.contains_key(&keys) {
                continue;
            }
            for image in d.extra.maps.iter().flatten() {
                texture_key(
                    textures,
                    device,
                    queue,
                    texture_layout,
                    sampler,
                    image,
                    frame,
                    max_dim,
                )
                .ok_or("Material map exceeds GPU limits")?;
            }
            if let Some(image) = &d.extra.glow {
                texture_key(
                    textures,
                    device,
                    queue,
                    texture_layout,
                    sampler,
                    image,
                    frame,
                    max_dim,
                )
                .ok_or("Material map exceeds GPU limits")?;
            }
            let view = |k: usize| {
                if k == 0 {
                    &*white_view
                } else {
                    textures.get(&k).map_or(&*white_view, |e| &e.view)
                }
            };
            bindings.insert(
                keys,
                material_bind(
                    device,
                    shadow_layout,
                    shadow_view,
                    shadow_sampler,
                    view(keys[0]),
                    view(keys[1]),
                    view(keys[2]),
                ),
            );
        }
        let (env_valid, env_max_mip) = match lighting.environment.as_ref() {
            Some(image) => {
                match env_key(
                    env,
                    device,
                    queue,
                    texture_layout,
                    env_sampler,
                    image,
                    max_dim,
                ) {
                    Some(max_mip) => (true, max_mip),
                    None => (false, 0.0),
                }
            }
            None => (false, 0.0),
        };

        let mut shadow_casters = vec![false; draws.len()];
        let mut any_caster = false;
        for (i, draw) in draws.iter().enumerate() {
            if mesh_keys[i].is_some() && casts_shadow(draw) {
                shadow_casters[i] = true;
                any_caster = true;
            }
        }
        // Shadow map follows the first directional light, or the default light.
        let shadow_dir = if lighting.lights.is_empty() {
            Some(DEFAULT_LIGHT_DIR)
        } else {
            lighting
                .lights
                .iter()
                .take(MAX_LIGHTS)
                .find(|light| light[0][3] < 0.5)
                .map(|light| [light[1][0], light[1][1], light[1][2]])
        };
        let light_vp = match (any_caster, shadow_dir) {
            (true, Some(dir)) => shadow_view_proj(meshes, &mesh_keys, draws, &shadow_casters, dir),
            _ => None,
        };
        let shadows = light_vp.is_some();
        let light_vp = light_vp.unwrap_or([0.; 16]);

        let logical = draws.first().map(|draw| draw.params[4]).unwrap_or([
            width as f32,
            height as f32,
            0.,
            0.,
        ]);
        let logical_w = if logical[0] > 0. {
            logical[0]
        } else {
            width as f32
        };
        let logical_h = if logical[1] > 0. {
            logical[1]
        } else {
            height as f32
        };

        let align = device.limits().min_uniform_buffer_offset_alignment.max(1) as usize;
        let stride = UNIFORM_BYTES.next_multiple_of(align);
        let total = stride * draws.len();

        if !matches!(uniform, Some((buffer, _)) if buffer.size() >= total as u64) {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh3d uniforms"),
                size: total as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &buffer,
                        offset: 0,
                        size: NonZeroU64::new(UNIFORM_BINDING),
                    }),
                }],
            });
            *uniform = Some((buffer, bind_group));
        }
        let (buffer, bind_group) = uniform.as_ref().unwrap();

        write_uniforms(queue, buffer, total, |out| {
            for (i, draw) in draws.iter().enumerate() {
                let packed = pack_uniform(
                    draw,
                    logical_w,
                    logical_h,
                    light_vp,
                    shadows,
                    texture_keys[i].is_some(),
                    lighting,
                    env_valid,
                    env_max_mip,
                );
                out[i * stride..i * stride + UNIFORM_BYTES]
                    .copy_from_slice(bytemuck::cast_slice(&packed));
            }
        });

        let target = match target {
            Some(target) if target.width == width && target.height == height => target,
            slot => slot.insert(Target::new(device, width, height)),
        };

        let mut encoder = device.create_command_encoder(&Default::default());
        if shadows {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mesh3d shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(shadow_pipeline);
            for (i, key) in mesh_keys.iter().enumerate() {
                if !shadow_casters[i] {
                    continue;
                }
                let Some(key) = key else { continue };
                let entry = &meshes[key];
                pass.set_vertex_buffer(0, entry.buffer.slice(..));
                let uv_slice = match uv_keys[i] {
                    Some(k) => uvs[&k].buffer.slice(..),
                    None => fallback_uv.slice(..),
                };
                pass.set_vertex_buffer(1, uv_slice);
                pass.set_bind_group(0, bind_group, &[(i * stride) as u32]);
                pass.draw(0..entry.count, 0..1);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear({
                            let [r, g, b, a] = lighting.background.map(f64::from);
                            wgpu::Color {
                                r: r * a,
                                g: g * a,
                                b: b * a,
                                a,
                            }
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            let mut current_add = false;
            let mut current_maps = [0; 3];
            pass.set_bind_group(2, &*shadow_bind, &[]);
            let env_bind = env
                .as_ref()
                .map(|entry| &entry.bind_group)
                .unwrap_or(&*white_bind);
            pass.set_bind_group(3, env_bind, &[]);
            for (i, key) in mesh_keys.iter().enumerate() {
                let Some(key) = key else { continue };
                let entry = &meshes[key];
                if current_add != draws[i].extra.additive {
                    current_add = draws[i].extra.additive;
                    pass.set_pipeline(if current_add { &*additive } else { &*pipeline });
                }
                let keys = map_keys(&draws[i]);
                if current_maps != keys {
                    current_maps = keys;
                    pass.set_bind_group(2, bindings.get(&keys).unwrap_or(&*shadow_bind), &[]);
                }
                let tex_bind = match texture_keys[i] {
                    Some(k) => &textures[&k].bind_group,
                    None => &*white_bind,
                };
                pass.set_vertex_buffer(0, entry.buffer.slice(..));
                let uv_slice = match uv_keys[i] {
                    Some(k) => uvs[&k].buffer.slice(..),
                    None => fallback_uv.slice(..),
                };
                pass.set_vertex_buffer(1, uv_slice);
                pass.set_bind_group(0, bind_group, &[(i * stride) as u32]);
                pass.set_bind_group(1, tex_bind, &[]);
                pass.draw(0..entry.count, 0..1);
            }
        }
        if lighting.post.active() {
            let post = post.get_or_insert_with(|| super::post::Post::new(device));
            let mut settings = lighting.post.clone();
            post.hull(
                device,
                queue,
                &mut encoder,
                &target.texture,
                &target.depth,
                draws,
                &mut settings,
            )?;
            post.run(
                device,
                queue,
                &mut encoder,
                &target.texture,
                &target.depth,
                &settings,
            )?;
        }
        encoder.copy_texture_to_buffer(
            target.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &target.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(target.stride),
                    rows_per_image: Some(height),
                },
            },
            target.texture.size(),
        );
        let submission = queue.submit([encoder.finish()]);

        let (tx, rx) = mpsc::channel();
        target
            .readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        if let Err(err) = device.poll(wgpu::PollType::WaitForSubmissionIndex(submission)) {
            target.readback.unmap();
            return Err(format!("mesh3d: GPU poll failed: {err:?}"));
        }
        match rx.recv() {
            Ok(Ok(())) => {}
            other => {
                target.readback.unmap();
                return Err(format!("mesh3d: readback map failed: {other:?}"));
            }
        }
        let pixels = {
            let mapped = target.readback.slice(..).get_mapped_range();
            straight_rgba(
                &mapped,
                target.stride as usize,
                width as usize,
                height as usize,
            )
        };
        target.readback.unmap();
        Ok(pixels)
    }
}

pub(super) fn write_uniforms(
    queue: &wgpu::Queue, buffer: &wgpu::Buffer, total: usize, pack: impl FnOnce(&mut [u8]),
) {
    let Some(size) = NonZeroU64::new(total as u64) else { return };
    if let Some(mut view) = queue.write_buffer_with(buffer, 0, size) {
        pack(&mut view);
    } else {
        let mut data = vec![0; total];
        pack(&mut data);
        queue.write_buffer(buffer, 0, &data);
    }
}

fn map_keys(d: &super::Draw) -> [usize; 3] {
    [
        d.extra.maps[0]
            .as_ref()
            .map_or(0, |m| Arc::as_ptr(m) as usize),
        d.extra.maps[1]
            .as_ref()
            .map_or(0, |m| Arc::as_ptr(m) as usize),
        d.extra.glow.as_ref().map_or(0, |m| Arc::as_ptr(m) as usize),
    ]
}
fn material_bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    shadow: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    normal: &wgpu::TextureView,
    rough: &wgpu::TextureView,
    glow: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("mesh3d material"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(shadow),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(normal),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(rough),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(glow),
            },
        ],
    })
}

fn upload_texture_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
    data: &[u8],
    max_dim: u32,
) -> Option<(wgpu::BindGroup, wgpu::TextureView)> {
    if width == 0
        || height == 0
        || width > max_dim
        || height > max_dim
        || data.len()
            < (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4)
    {
        return None;
    }
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("mesh3d texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        data,
    );
    let view = texture.create_view(&Default::default());
    Some((
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh3d texture bind"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        }),
        view,
    ))
}

fn texture_key(
    textures: &mut HashMap<usize, TextureEntry>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    image: &Arc<image::RgbaImage>,
    frame: u64,
    max_dim: u32,
) -> Option<usize> {
    let ptr = Arc::as_ptr(image) as usize;
    if let Some(entry) = textures.get_mut(&ptr) {
        if entry.image.upgrade().is_some() {
            entry.last_used = frame;
            return Some(ptr);
        }
    }
    textures.remove(&ptr);
    if textures.len() >= MAX_TEXTURES {
        let victim = textures
            .iter()
            .filter(|(_, entry)| entry.last_used != frame)
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(&ptr, _)| ptr);
        match victim {
            Some(victim) => {
                textures.remove(&victim);
            }
            None => return None,
        }
    }
    let (bind_group, view) = upload_texture_bind_group(
        device,
        queue,
        layout,
        sampler,
        image.width(),
        image.height(),
        &image.as_raw()[..],
        max_dim,
    )?;
    textures.insert(
        ptr,
        TextureEntry {
            image: Arc::downgrade(image),
            view,
            bind_group,
            last_used: frame,
        },
    );
    Some(ptr)
}

/// IEEE f32 to f16 bits, saturating finite values and mapping non-finite to zero.
fn f32_to_f16(value: f32) -> u16 {
    if !value.is_finite() {
        return 0;
    }
    let v = value.clamp(-65504.0, 65504.0);
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    if exp == 0 {
        return sign;
    }
    let mut e = exp - 127 + 15;
    if e >= 31 {
        return sign | 0x7bff;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = mant | 0x0080_0000;
        let shift = (14 - e) as u32;
        let mut out = m >> shift;
        let rem = m & ((1u32 << shift) - 1);
        let half = 1u32 << (shift - 1);
        if rem > half || (rem == half && (out & 1) != 0) {
            out += 1;
        }
        return sign | out as u16;
    }
    let round = 0x0000_0fff + ((mant >> 13) & 1);
    let mut m = mant + round;
    if m & 0x0080_0000 != 0 {
        m = 0;
        e += 1;
        if e >= 31 {
            return sign | 0x7bff;
        }
    }
    sign | ((e as u16) << 10) | ((m >> 13) as u16)
}

fn upload_environment(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    image: &image::Rgb32FImage,
    max_dim: u32,
) -> Option<(wgpu::BindGroup, f32)> {
    let (src_w, src_h) = (image.width(), image.height());
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let raw = image.as_raw();
    // Downscale oversized maps instead of rejecting them.
    let factor = src_w.max(src_h).saturating_sub(1) / max_dim.max(1) + 1;
    let dst_w = (src_w / factor.max(1)).max(1);
    let dst_h = (src_h / factor.max(1)).max(1);
    let mut level: Vec<[f32; 4]> = Vec::with_capacity((dst_w * dst_h) as usize);
    if factor <= 1 {
        for px in raw.chunks_exact(3) {
            level.push([px[0], px[1], px[2], 1.0]);
        }
    } else {
        for y in 0..dst_h {
            let y0 = y * src_h / dst_h;
            let y1 = ((y + 1) * src_h / dst_h).max(y0 + 1).min(src_h);
            for x in 0..dst_w {
                let x0 = x * src_w / dst_w;
                let x1 = ((x + 1) * src_w / dst_w).max(x0 + 1).min(src_w);
                let mut sum = [0f32; 3];
                let mut n = 0u32;
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let i = ((sy * src_w + sx) * 3) as usize;
                        sum[0] += raw[i];
                        sum[1] += raw[i + 1];
                        sum[2] += raw[i + 2];
                        n += 1;
                    }
                }
                let inv = 1.0 / n.max(1) as f32;
                level.push([sum[0] * inv, sum[1] * inv, sum[2] * inv, 1.0]);
            }
        }
    }

    let mip_count = 32 - dst_w.max(dst_h).leading_zeros();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mesh3d environment"),
        size: wgpu::Extent3d {
            width: dst_w,
            height: dst_h,
            depth_or_array_layers: 1,
        },
        mip_level_count: mip_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: ENV_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (mut w, mut h) = (dst_w, dst_h);
    for mip in 0..mip_count {
        let row_bytes = (w * 8) as usize;
        let stride = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
        let mut bytes = vec![0u8; stride * h as usize];
        for y in 0..h as usize {
            let row = &mut bytes[y * stride..y * stride + row_bytes];
            for (x, px) in level[y * w as usize..(y + 1) * w as usize]
                .iter()
                .enumerate()
            {
                let o = x * 8;
                row[o..o + 2].copy_from_slice(&f32_to_f16(px[0]).to_le_bytes());
                row[o + 2..o + 4].copy_from_slice(&f32_to_f16(px[1]).to_le_bytes());
                row[o + 4..o + 6].copy_from_slice(&f32_to_f16(px[2]).to_le_bytes());
                row[o + 6..o + 8].copy_from_slice(&f32_to_f16(px[3]).to_le_bytes());
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride as u32),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        if mip + 1 >= mip_count {
            break;
        }
        let nw = (w / 2).max(1);
        let nh = (h / 2).max(1);
        let mut next = Vec::with_capacity((nw * nh) as usize);
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0f32; 4];
                for dy in 0..2 {
                    let sy = (y * 2 + dy).min(h - 1);
                    for dx in 0..2 {
                        let sx = (x * 2 + dx).min(w - 1);
                        let px = level[(sy * w + sx) as usize];
                        for c in 0..4 {
                            sum[c] += px[c];
                        }
                    }
                }
                next.push([sum[0] * 0.25, sum[1] * 0.25, sum[2] * 0.25, sum[3] * 0.25]);
            }
        }
        level = next;
        w = nw;
        h = nh;
    }
    let view = texture.create_view(&Default::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("mesh3d environment bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    Some((bind_group, (mip_count - 1) as f32))
}

fn env_key(
    env: &mut Option<EnvEntry>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    image: &Arc<image::Rgb32FImage>,
    max_dim: u32,
) -> Option<f32> {
    if let Some(entry) = env.as_ref() {
        if entry.image.as_ptr() == Arc::as_ptr(image) && entry.image.strong_count() > 0 {
            return Some(entry.max_mip);
        }
    }
    *env = None;
    let (bind_group, max_mip) = upload_environment(device, queue, layout, sampler, image, max_dim)?;
    *env = Some(EnvEntry {
        image: Arc::downgrade(image),
        bind_group,
        max_mip,
    });
    Some(max_mip)
}

fn mesh_buffer(
    meshes: &mut HashMap<usize, MeshEntry>,
    device: &wgpu::Device,
    mesh: &Arc<Vec<Vertex>>,
) -> usize {
    let ptr = Arc::as_ptr(mesh) as usize;
    // Weak entries pin allocation identities; a live Arc's immutable data never needs re-upload.
    meshes.entry(ptr).or_insert_with(|| {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for v in mesh.iter() {
            for i in 0..3 {
                min[i] = min[i].min(v[i]);
                max[i] = max[i].max(v[i]);
            }
        }
        MeshEntry {
            mesh: Arc::downgrade(mesh),
            buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh3d vertices"),
                contents: bytemuck::cast_slice(mesh.as_slice()),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            count: mesh.len() as u32,
            min,
            max,
        }
    });
    ptr
}

fn uv_buffer(
    uvs: &mut HashMap<usize, UvEntry>,
    device: &wgpu::Device,
    uv: &Arc<Vec<[f32; 2]>>,
    active: &[Option<usize>],
) -> usize {
    let ptr = Arc::as_ptr(uv) as usize;
    if !uvs.contains_key(&ptr) && uvs.len() >= MAX_UVS {
        let victim = uvs
            .keys()
            .copied()
            .find(|key| !active.contains(&Some(*key)));
        if let Some(victim) = victim {
            uvs.remove(&victim);
        }
    }
    uvs.entry(ptr).or_insert_with(|| UvEntry {
        uv: Arc::downgrade(uv),
        buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh3d uvs"),
            contents: bytemuck::cast_slice(uv.as_slice()),
            usage: wgpu::BufferUsages::VERTEX,
        }),
    });
    ptr
}

/// Rows of `Rz * Ry * Rx` (X, then Y, then Z).
fn rotation(x: f32, y: f32, z: f32) -> [[f32; 3]; 3] {
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

fn model_matrix(draw: &super::Draw) -> [f32; 16] {
    let p = &draw.params;
    let [wx, wy, wz, _] = p[0];
    let [sx, sy, sz, _] = p[1];
    let [rx, ry, rz, _] = p[2];
    let r = rotation(rx, ry, rz);
    let col = |j: usize| [r[0][j], r[1][j], r[2][j]];
    let (c0, c1, c2) = (col(0), col(1), col(2));
    let mut m = [0f32; 16];
    m[0..4].copy_from_slice(&[c0[0] * sx, c0[1] * sx, c0[2] * sx, 0.]);
    m[4..8].copy_from_slice(&[c1[0] * sy, c1[1] * sy, c1[2] * sy, 0.]);
    m[8..12].copy_from_slice(&[c2[0] * sz, c2[1] * sz, c2[2] * sz, 0.]);
    m[12..16].copy_from_slice(&[wx, wy, wz, 1.]);
    m
}

fn pack_uniform(
    draw: &super::Draw,
    logical_w: f32,
    logical_h: f32,
    light_vp: [f32; 16],
    shadows: bool,
    textured: bool,
    lighting: &super::Lighting,
    env_valid: bool,
    env_max_mip: f32,
) -> [f32; UNIFORM_FLOATS] {
    let p = &draw.params;
    let focal = p[0][3];
    let [sx, sy, sz, opacity] = p[1];
    let [rx, ry, rz, unlit] = p[2];
    let tint = p[3];
    let r = rotation(rx, ry, rz);
    let col = |j: usize| [r[0][j], r[1][j], r[2][j]];
    let (c0, c1, c2) = (col(0), col(1), col(2));
    let inv = |s: f32| if s.abs() > 1e-6 { 1.0 / s } else { 0.0 };

    let mut u = [0f32; UNIFORM_FLOATS];
    let e = &draw.extra;
    u[320..324].copy_from_slice(&e.emission);
    u[324..328].copy_from_slice(&e.coat);
    u[328..332].copy_from_slice(&e.skin);
    u[332..336].copy_from_slice(&e.brush);
    u[336] = e.catcher as u8 as f32;
    u[337] = e.cull as u8 as f32;
    let has_glow = e.glow.is_some();
    u[338] = (e.glow_flags[0] && has_glow) as u8 as f32;
    u[339] = (e.glow_flags[1] && has_glow) as u8 as f32;
    u[340] = e.maps[0].is_some() as u8 as f32;
    u[341] = e.maps[1].is_some() as u8 as f32;
    u[342] = (!draw.uv.is_empty() && draw.uv.len() == draw.mesh.len()) as u8 as f32;
    u[343] = if e.wire_width.is_finite() {
        e.wire_width
    } else {
        0.0
    };
    u[344..348].copy_from_slice(&e.wire_color);
    u[348..352].copy_from_slice(&e.wire_emission);
    if let Some(noise) = &e.noise {
        u[352..380].copy_from_slice(noise.as_flattened());
    }
    u[380..384].copy_from_slice(&lighting.workbench);
    u[0..16].copy_from_slice(&model_matrix(draw));
    let i0 = inv(sx);
    let i1 = inv(sy);
    let i2 = inv(sz);
    u[16..20].copy_from_slice(&[c0[0] * i0, c0[1] * i0, c0[2] * i0, 0.]);
    u[20..24].copy_from_slice(&[c1[0] * i1, c1[1] * i1, c1[2] * i1, 0.]);
    u[24..28].copy_from_slice(&[c2[0] * i2, c2[1] * i2, c2[2] * i2, 0.]);
    u[28..32].copy_from_slice(&[tint[0], tint[1], tint[2], tint[3] * opacity]);
    u[32..36].copy_from_slice(&[focal, unlit, logical_w, logical_h]);
    u[36..52].copy_from_slice(&light_vp);
    u[52..56].copy_from_slice(&draw.material);
    let (light_count, shadow_index) = if lighting.lights.is_empty() {
        // Old single-light default: direction (-0.4, 0.6, 0.7) towards the scene at unit intensity.
        let [dx, dy, dz] = normalize(DEFAULT_LIGHT_DIR);
        let rows = [
            [0., 0., 0., 0.],
            [dx, dy, dz, 0.],
            [1., 1., 1., DEFAULT_LIGHT_INTENSITY],
            [0.; 4],
        ];
        for (r, row) in rows.iter().enumerate() {
            u[64 + r * 4..64 + r * 4 + 4].copy_from_slice(row);
        }
        (1usize, 0i32)
    } else {
        let mut count = 0usize;
        let mut shadow_index = -1i32;
        for (i, light) in lighting.lights.iter().take(MAX_LIGHTS).enumerate() {
            let base = 64 + i * 16;
            for r in 0..4 {
                for c in 0..4 {
                    let v = light[r][c];
                    u[base + r * 4 + c] = if v.is_finite() { v } else { 0. };
                }
            }
            if u[base + 3] < 0.5 {
                if shadow_index < 0 {
                    shadow_index = i as i32;
                }
                let dir = [u[base + 4], u[base + 5], u[base + 6]];
                if dot(dir, dir) <= 1e-12 {
                    u[base + 4..base + 7].copy_from_slice(&DEFAULT_LIGHT_DIR);
                }
            }
            count += 1;
        }
        (count, shadow_index)
    };
    u[56] = if textured { 1. } else { 0. };
    u[57] = if shadows { 1. } else { 0. };
    u[58] = if env_valid { 1. } else { 0. };
    u[59] = light_count as f32;
    let rotation = if lighting.rotation.is_finite() {
        lighting.rotation
    } else {
        0.
    };
    let intensity = if lighting.intensity.is_finite() {
        lighting.intensity
    } else {
        0.
    };
    u[60..64].copy_from_slice(&[
        rotation,
        intensity,
        if env_max_mip.is_finite() {
            env_max_mip
        } else {
            0.
        },
        (shadow_index + 1) as f32,
    ]);
    u
}

fn casts_shadow(draw: &super::Draw) -> bool {
    !draw.extra.no_shadow && draw.material[3] > 0.0 && draw.params[2][3] < 1.0
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-12 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0., 0., 1.]
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// World-space orthographic light projection mapping the AABB into clip x/y [-1,1], z [0,1].
/// `dir` points from the light towards the scene.
fn light_view_proj(min: [f32; 3], max: [f32; 3], dir: [f32; 3]) -> Option<[f32; 16]> {
    if !min.iter().chain(max.iter()).all(|v| v.is_finite()) {
        return None;
    }
    let dir = if dir.iter().all(|v| v.is_finite()) {
        dir
    } else {
        DEFAULT_LIGHT_DIR
    };
    let len = dot(dir, dir).sqrt();
    let f = if len > 1e-12 {
        [dir[0] / len, dir[1] / len, dir[2] / len]
    } else {
        normalize(DEFAULT_LIGHT_DIR)
    };
    let up = if f[1].abs() > 0.99 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let r = normalize(cross(up, f));
    let u = cross(f, r);
    let mut lmin = [f32::INFINITY; 3];
    let mut lmax = [f32::NEG_INFINITY; 3];
    for c in 0..8 {
        let p = [
            if c & 1 == 0 { min[0] } else { max[0] },
            if c & 2 == 0 { min[1] } else { max[1] },
            if c & 4 == 0 { min[2] } else { max[2] },
        ];
        let l = [dot(p, r), dot(p, u), dot(p, f)];
        for j in 0..3 {
            lmin[j] = lmin[j].min(l[j]);
            lmax[j] = lmax[j].max(l[j]);
        }
    }
    let extent = (0..3).map(|j| lmax[j] - lmin[j]).fold(0f32, f32::max);
    let pad = extent.max(1e-3) * 0.05 + 1e-3;
    let cx = (lmin[0] + lmax[0]) * 0.5;
    let cy = (lmin[1] + lmax[1]) * 0.5;
    let hx = ((lmax[0] - lmin[0]) * 0.5 + pad).max(1e-3);
    let hy = ((lmax[1] - lmin[1]) * 0.5 + pad).max(1e-3);
    let near = lmin[2] - pad;
    let far = lmax[2] + pad;
    let dz = (far - near).max(1e-4);
    let mut m = [0f32; 16];
    m[0] = r[0] / hx;
    m[4] = r[1] / hx;
    m[8] = r[2] / hx;
    m[12] = -cx / hx;
    m[1] = u[0] / hy;
    m[5] = u[1] / hy;
    m[9] = u[2] / hy;
    m[13] = -cy / hy;
    m[2] = f[0] / dz;
    m[6] = f[1] / dz;
    m[10] = f[2] / dz;
    m[14] = -near / dz;
    m[3] = 0.;
    m[7] = 0.;
    m[11] = 0.;
    m[15] = 1.;
    Some(m)
}

fn shadow_view_proj(
    meshes: &HashMap<usize, MeshEntry>,
    keys: &[Option<usize>],
    draws: &[super::Draw],
    casters: &[bool],
    dir: [f32; 3],
) -> Option<[f32; 16]> {
    let mut wmin = [f32::INFINITY; 3];
    let mut wmax = [f32::NEG_INFINITY; 3];
    let mut any = false;
    for (i, draw) in draws.iter().enumerate() {
        if !casters[i] {
            continue;
        }
        let Some(key) = keys[i] else { continue };
        let entry = &meshes[&key];
        let m = model_matrix(draw);
        for c in 0..8 {
            let x = if c & 1 == 0 {
                entry.min[0]
            } else {
                entry.max[0]
            };
            let y = if c & 2 == 0 {
                entry.min[1]
            } else {
                entry.max[1]
            };
            let z = if c & 4 == 0 {
                entry.min[2]
            } else {
                entry.max[2]
            };
            let p = [
                m[0] * x + m[4] * y + m[8] * z + m[12],
                m[1] * x + m[5] * y + m[9] * z + m[13],
                m[2] * x + m[6] * y + m[10] * z + m[14],
            ];
            if !p.iter().all(|v| v.is_finite()) {
                continue;
            }
            for j in 0..3 {
                wmin[j] = wmin[j].min(p[j]);
                wmax[j] = wmax[j].max(p[j]);
            }
            any = true;
        }
    }
    if !any {
        return None;
    }
    light_view_proj(wmin, wmax, dir)
}

/// Strip row padding and unpremultiply the render target into straight RGBA8.
fn straight_rgba(mapped: &[u8], stride: usize, width: usize, height: usize) -> Vec<u8> {
    let row_bytes = width * 4;
    let mut out = Vec::with_capacity(row_bytes * height);
    for row in mapped.chunks_exact(stride).take(height) {
        let start = out.len();
        out.extend_from_slice(&row[..row_bytes]);
        for block in out[start..].chunks_mut(256) {
            if block == &[0; 256][..block.len()] { continue; }
            for px in block.chunks_exact_mut(4) {
                let a = px[3];
                if a != 0 && a != 255 {
                    for c in &mut px[..3] {
                        *c = ((u32::from(*c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "{a} != {b}");
    }

    fn draw(material: [f32; 4], unlit: f32) -> super::super::Draw {
        super::super::Draw {
            name: Default::default(),
            extra: Default::default(),
            mesh: Arc::new(Vec::new()),
            uv: Arc::new(Vec::new()),
            texture: None,
            material,
            params: [
                [10., 20., 30., 500.],
                [2., 4., 8., 0.5],
                [0., 0., 0., unlit],
                [1., 0.5, 0.25, 0.8],
                [640., 480., 0., 0.],
            ],
        }
    }

    fn lighting(lights: Vec<[[f32; 4]; 4]>) -> super::super::Lighting {
        super::super::Lighting {
            lights,
            ..Default::default()
        }
    }

    fn directional(dir: [f32; 3], color: [f32; 3], intensity: f32) -> [[f32; 4]; 4] {
        [
            [0., 0., 0., 0.],
            [dir[0], dir[1], dir[2], 0.],
            [color[0], color[1], color[2], intensity],
            [0.; 4],
        ]
    }

    fn quad_mesh(normal: [f32; 3]) -> Arc<Vec<Vertex>> {
        let v = |x: f32, y: f32| [x, y, 0., normal[0], normal[1], normal[2], 1., 1., 1., 1.];
        Arc::new(vec![
            v(-0.5, -0.5),
            v(0.5, -0.5),
            v(0.5, 0.5),
            v(-0.5, -0.5),
            v(0.5, 0.5),
            v(-0.5, 0.5),
        ])
    }

    fn quad_draw(
        pos: [f32; 3],
        material: [f32; 4],
        unlit: f32,
        tint: [f32; 4],
    ) -> super::super::Draw {
        super::super::Draw {
            name: Default::default(),
            extra: Default::default(),
            mesh: quad_mesh([0., 0., 1.]),
            uv: Arc::new(Vec::new()),
            texture: None,
            material,
            params: [
                [pos[0], pos[1], pos[2], 100.],
                [16., 16., 1., 1.],
                [0., 0., 0., unlit],
                tint,
                [64., 64., 0., 0.],
            ],
        }
    }

    fn center(pixels: &[u8]) -> [u8; 4] {
        let i = (32 * 64 + 32) * 4;
        pixels[i..i + 4].try_into().unwrap()
    }

    fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * 64 + x) * 4;
        pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn rotation_xyz_is_intrinsic_x_then_y_then_z() {
        let r = rotation(0., 0., std::f32::consts::FRAC_PI_2);
        // +X rotates onto +Y.
        close(r[0][0], 0.);
        close(r[1][0], 1.);
        close(r[2][0], 0.);
        let r = rotation(std::f32::consts::FRAC_PI_2, 0., 0.);
        // +Y rotates onto +Z (toward viewer).
        close(r[0][1], 0.);
        close(r[1][1], 0.);
        close(r[2][1], 1.);
        let r = rotation(0., std::f32::consts::FRAC_PI_2, 0.);
        // +Z rotates onto +X.
        close(r[0][2], 1.);
        close(r[1][2], 0.);
        close(r[2][2], 0.);
    }

    #[test]
    fn uniform_packs_translation_scale_tint_and_material() {
        let draw = draw([0.2, 0.7, 0.3, 0.5], 0.);
        let light_vp: [f32; 16] = std::array::from_fn(|i| i as f32);
        let u = pack_uniform(
            &draw,
            640.,
            480.,
            light_vp,
            true,
            true,
            &lighting(vec![]),
            false,
            0.,
        );
        assert_eq!(&u[0..4], &[2., 0., 0., 0.]);
        assert_eq!(&u[4..8], &[0., 4., 0., 0.]);
        assert_eq!(&u[8..12], &[0., 0., 8., 0.]);
        assert_eq!(&u[12..16], &[10., 20., 30., 1.]);
        close(u[16], 0.5);
        close(u[21], 0.25);
        close(u[26], 0.125);
        assert_eq!(&u[28..32], &[1., 0.5, 0.25, 0.4]);
        assert_eq!(&u[32..36], &[500., 0., 640., 480.]);
        assert_eq!(&u[36..52], &light_vp);
        assert_eq!(&u[52..56], &[0.2, 0.7, 0.3, 0.5]);
        assert_eq!(&u[56..58], &[1., 1.]);
    }

    #[test]
    fn untextured_and_unshadowed_flags_are_zero() {
        let draw = draw([0., 0.65, 0.35, 0.], 1.);
        let u = pack_uniform(
            &draw,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(vec![]),
            false,
            0.,
        );
        assert_eq!(&u[56..58], &[0., 0.]);
    }

    #[test]
    fn shadow_only_requested_when_strength_and_lit() {
        assert!(casts_shadow(&draw([0., 0.65, 0.35, 1.], 0.)));
        assert!(!casts_shadow(&draw([0., 0.65, 0.35, 0.], 0.)));
        assert!(!casts_shadow(&draw([0., 0.65, 0.35, 1.], 1.)));
    }

    #[test]
    fn light_matrix_maps_bounds_into_unit_cube() {
        let min = [-100., -50., 0.];
        let max = [120., 80., 60.];
        let m = light_view_proj(min, max, DEFAULT_LIGHT_DIR).unwrap();
        let xform = |p: [f32; 3]| {
            [
                m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
                m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
                m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
            ]
        };
        let mut near = f32::INFINITY;
        let mut far = f32::NEG_INFINITY;
        for c in 0..8 {
            let p = [
                if c & 1 == 0 { min[0] } else { max[0] },
                if c & 2 == 0 { min[1] } else { max[1] },
                if c & 4 == 0 { min[2] } else { max[2] },
            ];
            let q = xform(p);
            assert!(q[0] >= -1.0 - 1e-4 && q[0] <= 1.0 + 1e-4, "{q:?}");
            assert!(q[1] >= -1.0 - 1e-4 && q[1] <= 1.0 + 1e-4, "{q:?}");
            assert!(q[2] >= -1e-4 && q[2] <= 1.0 + 1e-4, "{q:?}");
            near = near.min(q[2]);
            far = far.max(q[2]);
        }
        assert!(near < far);
        // A point toward the light maps nearer than one away from it.
        let light = normalize([-0.4, 0.6, 0.7]);
        let toward = xform([light[0] * 100., light[1] * 100., light[2] * 100.]);
        let away = xform([-light[0] * 100., -light[1] * 100., -light[2] * 100.]);
        assert!(toward[2] < away[2]);
        assert!(light_view_proj([f32::NAN; 3], [1.; 3], DEFAULT_LIGHT_DIR).is_none());
        // A custom light direction maps its own axis into depth.
        let m = light_view_proj(min, max, [0., 0., -1.]).unwrap();
        let depth = |z: f32| m[10] * z + m[14];
        assert!(depth(60.) < depth(0.));
    }

    #[test]
    fn straight_rgba_strips_padding_and_unpremultiplies() {
        // 1x2 image with 256-byte row stride; row 0 has a premultiplied half-alpha pixel.
        let mut mapped = vec![0u8; 512];
        mapped[0..4].copy_from_slice(&[128, 64, 0, 128]);
        mapped[256..260].copy_from_slice(&[10, 20, 30, 0]);
        let out = straight_rgba(&mapped, 256, 1, 2);
        assert_eq!(out, vec![255, 128, 0, 128, 10, 20, 30, 0]);
        mapped[..256].fill(0);
        mapped[256..260].copy_from_slice(&[0, 32, 64, 64]);
        let out = straight_rgba(&mapped, 512, 65, 1);
        assert_eq!(&out[..256], &[0; 256]);
        assert_eq!(&out[256..], &[0, 128, 255, 64]);
    }

    #[test]
    fn empty_lights_pack_old_default_directional_light() {
        let draw = draw([0., 0.5, 0.35, 0.], 0.);
        let u = pack_uniform(
            &draw,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(vec![]),
            false,
            0.,
        );
        assert_eq!(&u[56..60], &[0., 0., 0., 1.]);
        assert_eq!(&u[60..64], &[0., 1., 0., 1.]);
        assert_eq!(&u[64..68], &[0., 0., 0., 0.]);
        let dir = normalize(DEFAULT_LIGHT_DIR);
        for i in 0..3 {
            close(u[68 + i], dir[i]);
        }
        close(u[71], 0.);
        assert_eq!(&u[72..76], &[1., 1., 1., DEFAULT_LIGHT_INTENSITY]);
        assert_eq!(&u[76..80], &[0.; 4]);
    }

    #[test]
    fn lights_pack_rows_and_shadow_follows_first_directional() {
        let draw = draw([0., 0.5, 0.35, 0.], 0.);
        let mut lights = vec![
            [
                [1., 2., 3., 1.],
                [0., 0., -1., 50.],
                [1., 0.5, 0.25, 2.],
                [0., 0., 0., 0.],
            ],
            directional([0., 0., -1.], [1., 1., 1.], 3.),
            directional([1., 0., 0.], [0., 0., 1.], 4.),
        ];
        let u = pack_uniform(
            &draw,
            640.,
            480.,
            [0.; 16],
            true,
            false,
            &super::super::Lighting {
                lights: lights.clone(),
                environment: None,
                rotation: 0.5,
                intensity: 2.0,
                ..Default::default()
            },
            true,
            4.0,
        );
        assert_eq!(&u[58..60], &[1., 3.]);
        assert_eq!(&u[60..64], &[0.5, 2.0, 4.0, 2.0]);
        for (i, light) in lights[..3].iter().enumerate() {
            for r in 0..4 {
                let base = 64 + i * 16 + r * 4;
                assert_eq!(&u[base..base + 4], &light[r]);
            }
        }
        // Supported maximum of 16 lights is never dropped early.
        for i in 0..20 {
            lights.push(directional([0., 0., -1.], [1., 1., 1.], i as f32));
        }
        let u = pack_uniform(
            &draw,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(lights),
            false,
            0.,
        );
        assert_eq!(u[59], 16.);
        // Non-finite light components are sanitized.
        let bad = [[[f32::NAN; 4]; 4]];
        let u = pack_uniform(
            &draw,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(bad.to_vec()),
            false,
            0.,
        );
        assert_eq!(&u[64..68], &[0.; 4]);
        assert_eq!(&u[68..71], &DEFAULT_LIGHT_DIR);
        assert_eq!(&u[72..80], &[0.; 8]);
    }

    #[test]
    fn f32_to_f16_encodes_filterable_hdr_values() {
        assert_eq!(f32_to_f16(0.0), 0);
        assert_eq!(f32_to_f16(1.0), 0x3c00);
        assert_eq!(f32_to_f16(-2.0), 0xc000);
        assert_eq!(f32_to_f16(0.5), 0x3800);
        assert_eq!(f32_to_f16(65504.0), 0x7bff);
        assert_eq!(f32_to_f16(1e9), 0x7bff);
        assert_eq!(f32_to_f16(f32::NAN), 0);
        assert_eq!(f32_to_f16(f32::INFINITY), 0);
    }

    fn gpu() -> Option<Gpu> {
        Gpu::new().ok()
    }

    #[test]
    fn noise_density_and_modes_change_coverage() {
        use super::super::primitive;
        let Some(mut gpu) = gpu() else { return };
        let mut shape = serde_json::json!({"ShapeKind":18,"NoiseStepCount":16,"NoiseDensity":0.0,"NoiseThreshold":0.2});
        let mut draw = quad_draw([0.; 3], [0.; 4], 0., [1.; 4]);
        draw.mesh = Arc::new(primitive::build(&shape, 0, 1).unwrap());
        draw.params[1] = [0.1, 0.1, 0.1, 1.];
        let mut render = |s: &serde_json::Value| {
            draw.extra.noise = primitive::noise(s, 0, 1);
            gpu.render(64, 64, std::slice::from_ref(&draw), &lighting(vec![]))
                .unwrap()
        };
        assert_eq!(center(&render(&shape))[3], 0);
        shape["NoiseDensity"] = serde_json::json!(1.0);
        let volume = render(&shape);
        assert!(center(&volume)[3] > 0);
        shape["NoiseRenderMode"] = serde_json::json!(1);
        let iso = render(&shape);
        assert_eq!(center(&iso)[3], 255);
        shape["NoiseRenderMode"] = serde_json::json!(2);
        let surface = render(&shape);
        assert_ne!(surface, iso);
        assert_ne!(surface, volume);
    }

    #[test]
    fn no_light_matches_explicit_default_and_unlit_is_exact() {
        let Some(mut gpu) = gpu() else { return };
        let base = quad_draw([0., 0., 0.], [0., 0.5, 0.35, 0.], 0., [1.; 4]);
        let a = gpu
            .render(64, 64, &[base.clone()], &lighting(vec![]))
            .unwrap();
        let explicit = lighting(vec![directional(
            normalize(DEFAULT_LIGHT_DIR),
            [1., 1., 1.],
            DEFAULT_LIGHT_INTENSITY,
        )]);
        let b = gpu.render(64, 64, &[base], &explicit).unwrap();
        assert_eq!(a, b);
        assert_ne!(center(&a), [0, 0, 0, 255]);

        let unlit = quad_draw([0., 0., 0.], [0., 0.5, 0.35, 0.], 1., [1., 0.5, 0.25, 1.]);
        let u0 = gpu
            .render(64, 64, &[unlit.clone()], &lighting(vec![]))
            .unwrap();
        let bright = lighting(vec![directional([0., 0., -1.], [1., 1., 1.], 5.)]);
        let u1 = gpu.render(64, 64, &[unlit], &bright).unwrap();
        assert_eq!(u0, u1);
        assert_eq!(center(&u0), [255, 128, 64, 255]);
    }

    #[test]
    fn directional_shadow_follows_first_directional_light() {
        let Some(mut gpu) = gpu() else { return };
        let receiver = quad_draw([0., 0., 0.], [0., 0.5, 0.35, 1.], 0., [1.; 4]);
        // Occluder sits twenty pixels along the light ray in front of the receiver.
        let occluder = quad_draw([-12., 0., 16.], [0., 0.5, 0.35, 1.], 0., [1.; 4]);
        let dir = [0.6, 0., -0.8];
        let light = lighting(vec![directional(
            dir,
            [1., 1., 1.],
            DEFAULT_LIGHT_INTENSITY,
        )]);
        let shadowed = center(
            &gpu.render(64, 64, &[receiver.clone(), occluder.clone()], &light)
                .unwrap(),
        );

        // A leading non-directional light does not steal the shadow.
        let point = [
            [0., 0., 0., 1.],
            [0., 0., -1., 0.],
            [1., 1., 1., 0.],
            [0.; 4],
        ];
        let light2 = lighting(vec![
            point,
            directional(dir, [1., 1., 1.], DEFAULT_LIGHT_INTENSITY),
        ]);
        let shadowed2 = center(
            &gpu.render(64, 64, &[receiver.clone(), occluder.clone()], &light2)
                .unwrap(),
        );
        assert_eq!(shadowed, shadowed2);

        // A light along -Z does not align this occluder over the receiver.
        let light3 = lighting(vec![directional(
            [0., 0., -1.],
            [1., 1., 1.],
            DEFAULT_LIGHT_INTENSITY,
        )]);
        let lit = center(
            &gpu.render(64, 64, &[receiver.clone(), occluder.clone()], &light3)
                .unwrap(),
        );
        assert!(shadowed[0] + 60 < lit[0], "{shadowed:?} vs {lit:?}");

        // Shadow strength zero leaves the receiver lit.
        let receiver0 = quad_draw([0., 0., 0.], [0., 0.5, 0.35, 0.], 0., [1.; 4]);
        let occluder0 = quad_draw([-12., 0., 16.], [0., 0.5, 0.35, 0.], 0., [1.; 4]);
        let noshadow = center(&gpu.render(64, 64, &[receiver0, occluder0], &light).unwrap());
        assert!(
            shadowed[0] + 60 < noshadow[0],
            "{shadowed:?} vs {noshadow:?}"
        );
    }

    #[test]
    fn environment_samples_rotate_and_scale_with_intensity() {
        let Some(mut gpu) = gpu() else { return };
        let env = Arc::new(image::Rgb32FImage::from_fn(16, 8, |x, _| {
            if x == 11 || x == 12 {
                image::Rgb([1.0, 1.0, 1.0])
            } else {
                image::Rgb([0.0, 0.0, 0.0])
            }
        }));
        // Zero-intensity light suppresses the default directional light.
        let zero = directional([0., 0., -1.], [1., 1., 1.], 0.);
        let metal = quad_draw([0., 0., 0.], [1., 0.04, 1., 0.], 0., [1.; 4]);
        let with_env = |rot, intensity| super::super::Lighting {
            lights: vec![zero],
            environment: Some(env.clone()),
            rotation: rot,
            intensity,
            ..Default::default()
        };
        let dark = center(
            &gpu.render(64, 64, &[metal.clone()], &with_env(0., 0.))
                .unwrap(),
        );
        assert_eq!(dark, [0, 0, 0, 255]);
        // +Z reflection maps to the seam (dark) at rotation 0 and the lit texel at 90 degrees.
        let a = center(
            &gpu.render(64, 64, &[metal.clone()], &with_env(0., 1.))
                .unwrap(),
        );
        let b = center(
            &gpu.render(64, 64, &[metal], &with_env(std::f32::consts::FRAC_PI_2, 1.))
                .unwrap(),
        );
        assert_eq!(a, [0, 0, 0, 255]);
        assert!(b[0] > 20, "{b:?}");

        // Rough dielectric gets ambient diffuse from the environment.
        let flat = Arc::new(image::Rgb32FImage::from_pixel(
            4,
            2,
            image::Rgb([0.5, 0.25, 0.1]),
        ));
        let rough = quad_draw([0., 0., 0.], [0., 1.0, 1.0, 0.], 0., [1.; 4]);
        let l = super::super::Lighting {
            lights: vec![zero],
            environment: Some(flat),
            ..Default::default()
        };
        let c = center(&gpu.render(64, 64, &[rough], &l).unwrap());
        assert!(c[0] > 10 && c[1] > 5, "{c:?}");
    }

    #[test]
    fn uniform_packs_glow_flags_wire_and_falls_back_without_glow() {
        let mut d = draw([0., 0.5, 0.35, 0.], 0.);
        d.extra.glow_flags = [true, true];
        d.extra.wire_width = 2.5;
        d.extra.wire_color = [0.1, 0.2, 0.3, 0.4];
        d.extra.wire_emission = [0.5, 0.6, 0.7, 0.8];
        let u = pack_uniform(
            &d,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(vec![]),
            false,
            0.,
        );
        // Flags only activate when a glow texture is actually bound.
        assert_eq!(&u[338..340], &[0., 0.]);
        assert_eq!(u[343], 2.5);
        assert_eq!(&u[344..348], &[0.1, 0.2, 0.3, 0.4]);
        assert_eq!(&u[348..352], &[0.5, 0.6, 0.7, 0.8]);

        d.extra.glow = Some(Arc::new(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([255, 0, 0, 128]),
        )));
        d.extra.glow_flags = [true, false];
        let u = pack_uniform(
            &d,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(vec![]),
            false,
            0.,
        );
        assert_eq!(&u[338..340], &[1., 0.]);
        d.extra.glow_flags = [false, true];
        let u = pack_uniform(
            &d,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(vec![]),
            false,
            0.,
        );
        assert_eq!(&u[338..340], &[0., 1.]);
        d.extra.wire_width = f32::NAN;
        let u = pack_uniform(
            &d,
            640.,
            480.,
            [0.; 16],
            false,
            false,
            &lighting(vec![]),
            false,
            0.,
        );
        assert_eq!(u[343], 0.);
    }

    #[test]
    fn spatial_emission_uses_glow_rgb_scaled_by_intensity() {
        let Some(mut gpu) = gpu() else { return };
        let mut d = quad_draw([0., 0., 0.], [0., 0.5, 0.35, 0.], 1., [0., 0., 0., 1.]);
        d.extra.emission = [1., 0., 0., 1.];
        let red = center(&gpu.render(64, 64, &[d.clone()], &lighting(vec![])).unwrap());
        assert_eq!(red, [255, 0, 0, 255]);

        let glow = Arc::new(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([64, 128, 0, 0]),
        ));
        d.extra.glow = Some(glow.clone());
        d.extra.glow_flags = [true, false];
        d.extra.emission = [0., 0., 0., 2.0];
        let green = center(&gpu.render(64, 64, &[d.clone()], &lighting(vec![])).unwrap());
        assert!((120..=136).contains(&green[0]), "{green:?}");
        assert_eq!(green[1], 255);
        assert_eq!(green[2], 0);

        // Flag false falls back to the uniform emission even with a glow bound.
        d.extra.glow_flags = [false, false];
        d.extra.emission = [1., 0., 0., 1.];
        let fallback = center(&gpu.render(64, 64, &[d.clone()], &lighting(vec![])).unwrap());
        assert_eq!(fallback, [255, 0, 0, 255]);

        // Flag true without a texture also falls back to the uniform.
        d.extra.glow = None;
        d.extra.glow_flags = [true, false];
        let missing = center(&gpu.render(64, 64, &[d], &lighting(vec![])).unwrap());
        assert_eq!(missing, [255, 0, 0, 255]);
    }

    #[test]
    fn spatial_transmission_uses_glow_alpha_absolute() {
        let Some(mut gpu) = gpu() else { return };
        let env = Arc::new(image::Rgb32FImage::from_fn(16, 8, |x, _| {
            if x == 7 || x == 8 {
                image::Rgb([1.0, 1.0, 1.0])
            } else {
                image::Rgb([0.0, 0.0, 0.0])
            }
        }));
        let l = super::super::Lighting {
            lights: vec![directional([0., 0., -1.], [1., 1., 1.], 0.)],
            environment: Some(env),
            rotation: 0.,
            intensity: 1.,
            ..Default::default()
        };
        let mut d = quad_draw([0., 0., 0.], [0., 0.04, 0., 0.], 0., [1.; 4]);
        let clear = center(&gpu.render(64, 64, &[d.clone()], &l).unwrap());
        assert!(clear[0] < 10, "{clear:?}");

        let glow = Arc::new(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([0, 0, 0, 255]),
        ));
        d.extra.glow = Some(glow);
        d.extra.glow_flags = [false, true];
        let trans = center(&gpu.render(64, 64, &[d.clone()], &l).unwrap());
        assert!(trans[0] > 100, "{trans:?}");

        // Uniform transmission with flag false matches the absolute alpha path.
        d.extra.glow_flags = [false, false];
        d.extra.coat[1] = 1.0;
        let uniform = center(&gpu.render(64, 64, &[d.clone()], &l).unwrap());
        assert_eq!(uniform, trans);

        // Spatial alpha 0 overrides a uniform transmission of 1.
        d.extra.glow = Some(Arc::new(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([0, 0, 0, 0]),
        )));
        d.extra.glow_flags = [false, true];
        let off = center(&gpu.render(64, 64, &[d], &l).unwrap());
        assert!(off[0] < 10, "{off:?}");
    }

    #[test]
    fn wireframe_overlay_uses_barycentric_edges_and_emission() {
        let Some(mut gpu) = gpu() else { return };
        let mut d = quad_draw([0., 0., 0.], [0., 0.5, 0.35, 0.], 1., [0., 0., 0., 1.]);
        // Disabled by default. The 16px quad spans pixels 24..40; (32,27) is
        // well inside a triangle, (24,32) sits on the left edge.
        let plain = gpu.render(64, 64, &[d.clone()], &lighting(vec![])).unwrap();
        assert_eq!(pixel(&plain, 24, 32), [0, 0, 0, 255]);
        assert_eq!(pixel(&plain, 32, 27), [0, 0, 0, 255]);

        d.extra.wire_width = 2.0;
        d.extra.wire_color = [0., 1., 0., 1.];
        let wire = gpu.render(64, 64, &[d.clone()], &lighting(vec![])).unwrap();
        assert_eq!(pixel(&wire, 32, 27), [0, 0, 0, 255]);
        assert!(pixel(&wire, 24, 32)[1] > 100, "{:?}", pixel(&wire, 24, 32));

        // Negative width selects the non-pixel barycentric threshold mode.
        d.extra.wire_width = -1.0;
        let uv_wire = gpu.render(64, 64, &[d.clone()], &lighting(vec![])).unwrap();
        assert_eq!(pixel(&uv_wire, 32, 27), [0, 0, 0, 255]);
        assert!(
            pixel(&uv_wire, 24, 32)[1] > 100,
            "{:?}",
            pixel(&uv_wire, 24, 32)
        );

        // Wire emission is additive and scaled by its strength.
        d.extra.wire_width = 2.0;
        d.extra.wire_color = [0., 0., 0., 0.];
        d.extra.wire_emission = [0., 0., 1., 0.5];
        let em = gpu.render(64, 64, &[d], &lighting(vec![])).unwrap();
        assert_eq!(pixel(&em, 32, 27), [0, 0, 0, 255]);
        assert!(pixel(&em, 24, 32)[2] > 100, "{:?}", pixel(&em, 24, 32));
    }

    #[test]
    fn material_sss_and_clearcoat_follow_upstream_shading() {
        let Some(mut gpu) = gpu() else { return };
        let l = lighting(vec![directional([0., 0., -1.], [1., 1., 1.], 1.)]);
        let base = quad_draw([0., 0., 0.], [0., 0.5, 0., 0.], 0., [0.5, 0.5, 0.5, 1.]);
        let plain = center(&gpu.render(64, 64, &[base.clone()], &l).unwrap());
        assert!(plain[0] > 100 && plain[0] < 200, "{plain:?}");

        let mut sss = base.clone();
        sss.extra.skin = [1., 0.25, 0.12, 0.75];
        let sss_px = center(&gpu.render(64, 64, &[sss.clone()], &l).unwrap());
        let back = lighting(vec![directional([0., 0., 1.], [1.; 3], 1.)]);
        let scatter = center(&gpu.render(64, 64, &[sss], &back).unwrap());
        assert!(scatter[0] > scatter[1].saturating_add(5), "{scatter:?}");
        assert!(
            sss_px[0] > sss_px[1] && sss_px[1] > sss_px[2] && sss_px[0] < plain[0],
            "{sss_px:?} vs {plain:?}"
        );

        let mut coat = base;
        coat.extra.coat[0] = 1.0;
        let coat_px = center(&gpu.render(64, 64, &[coat], &l).unwrap());
        assert!(
            coat_px[0] > plain[0].saturating_add(10),
            "{coat_px:?} vs {plain:?}"
        );
    }
}
