//! Native implementations of the Iyahon D3D instance effects:
//! `D3DRandomPlacementVideoEffect` and `ParticleD3DVideoEffect`.
//!
//! World coordinates are native mesh3d coordinates: +X right, +Y up, +Z toward
//! the camera. The upstream effects operate on YMM's +Y-down world, so vertical
//! inputs/outputs are flipped where they cross that boundary.

use super::*;
use image::RgbaImage;
use serde_json::Value;
use std::sync::{Arc, LazyLock};

const MAX_DRAWS: usize = 4096;
const MAX_VERTICES: usize = 4_000_000;
const TAU: f32 = std::f32::consts::TAU;
const DEG2RAD: f32 = std::f32::consts::PI / 180.0;

type V3 = [f32; 3];
type V4 = [f32; 4];

pub(super) fn apply(
    draws: &mut Vec<Draw>,
    kind: &str,
    effect: &Value,
    local: u64,
    duration: u64,
    fps: f32,
) -> Result<(), String> {
    let short = kind.split(',').next().unwrap_or(kind).trim();
    let name: String = short
        .rsplit('.')
        .next()
        .unwrap_or(short)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match name.as_str() {
        "d3drandomplacementvideoeffect"
        | "d3drandomplacementeffect"
        | "randomplacement"
        | "randomplacementvideoeffect" => random_placement(draws, effect, local, duration, fps),
        "particled3dvideoeffect"
        | "particled3deffect"
        | "particle"
        | "particles"
        | "particles3d" => particles(draws, effect, local, duration, fps),
        _ => Ok(()),
    }
}

// ── Effect parameter helpers ───────────────────────────────────────────────

fn norm_key(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-' | ' ' | '(' | ')' | '（' | '）'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn raw<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let obj = value.as_object()?;
    if let Some(v) = obj.get(key)
        && !v.is_null()
    {
        return Some(v);
    }
    let wanted = norm_key(key);
    obj.iter()
        .find(|(name, _)| norm_key(name) == wanted)
        .map(|(_, v)| v)
        .filter(|v| !v.is_null())
}

fn number(effect: &Value, key: &str, default: f32, local: u64, duration: u64) -> f32 {
    primitive::value(effect, key, default, local, duration)
}

fn boolean(effect: &Value, key: &str, default: bool, local: u64, duration: u64) -> bool {
    match raw(effect, key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" => false,
            _ => default,
        },
        Some(Value::Object(_)) => {
            number(
                effect,
                key,
                if default { 1.0 } else { 0.0 },
                local,
                duration,
            ) != 0.0
        }
        _ => default,
    }
}

fn enum_value(
    effect: &Value,
    key: &str,
    default: i32,
    local: u64,
    duration: u64,
    names: &[(&str, i32)],
) -> i32 {
    let Some(v) = raw(effect, key) else {
        return default;
    };
    match v {
        Value::Number(n) => n
            .as_f64()
            .filter(|x| x.is_finite())
            .map(|x| x.round() as i32)
            .unwrap_or(default),
        Value::String(s) => {
            let t = s.trim();
            if let Ok(n) = t.parse::<i32>() {
                return n;
            }
            let n = norm_key(t);
            names
                .iter()
                .find(|(name, _)| norm_key(name) == n)
                .map(|(_, v)| *v)
                .unwrap_or(default)
        }
        Value::Object(_) => number(effect, key, default as f32, local, duration).round() as i32,
        _ => default,
    }
}

fn color(effect: &Value, key: &str, default: &str) -> V4 {
    match raw(effect, key) {
        Some(v @ Value::String(_)) => tint(v),
        _ => tint(&Value::String(default.into())),
    }
}

// ── Random placement ───────────────────────────────────────────────────────

fn hash_seed(seed: u32, index: u32) -> u32 {
    let mut x = seed
        .wrapping_mul(0x9E3779B9)
        .wrapping_add(index.wrapping_mul(0x85EBCA6B))
        .wrapping_add(0xC2B2AE35);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846CA68B);
    x ^= x >> 16;
    if x == 0 { 1 } else { x }
}

fn next01(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    (*state & 0x00FFFFFF) as f32 / 16_777_216.0
}

fn next_signed(state: &mut u32) -> f32 {
    next01(state) * 2.0 - 1.0
}

fn budget(draws: usize, vertices: usize) -> Result<(), String> {
    if draws > MAX_DRAWS || vertices > MAX_VERTICES {
        Err("3D scene exceeds the draw budget".into())
    } else {
        Ok(())
    }
}

fn random_placement(
    draws: &mut Vec<Draw>,
    effect: &Value,
    local: u64,
    duration: u64,
    fps: f32,
) -> Result<(), String> {
    if draws.is_empty() {
        return Ok(());
    }
    let count = number(effect, "Count", 10.0, local, duration)
        .round()
        .clamp(1.0, 200.0) as usize;
    let distribution = enum_value(
        effect,
        "Distribution",
        0,
        local,
        duration,
        &[
            ("box", 0),
            ("sphere", 1),
            ("cylinder", 2),
            ("ring", 3),
            ("直方体", 0),
            ("球状", 1),
            ("円柱", 2),
            ("リング", 3),
        ],
    );
    let rx = number(effect, "RangeX", 400.0, local, duration).max(0.0);
    let ry = number(effect, "RangeY", 300.0, local, duration).max(0.0);
    let rz = number(effect, "RangeZ", 400.0, local, duration).max(0.0);
    let min_scale = (number(effect, "MinScale", 100.0, local, duration) / 100.0).max(0.01);
    let max_scale = (number(effect, "MaxScale", 100.0, local, duration) / 100.0).max(min_scale);
    let rot_x = number(effect, "RandomRotationX", 0.0, local, duration);
    let rot_y = number(effect, "RandomRotationY", 0.0, local, duration);
    let rot_z = number(effect, "RandomRotationZ", 0.0, local, duration);
    let move_speed = number(effect, "RandomMoveSpeed", 0.0, local, duration);
    let rot_speed = number(effect, "RandomRotSpeed", 0.0, local, duration);
    let seed = number(effect, "Seed", 1.0, local, duration)
        .max(0.0)
        .round() as u32;
    let include_original = boolean(effect, "IncludeOriginal", true, local, duration);
    let time_sec = if fps > 0.0 { local as f32 / fps } else { 0.0 };

    let copies = count + usize::from(include_original);
    let base_verts: usize = draws.iter().map(|d| d.mesh.len()).sum();
    let out_draws = draws
        .len()
        .checked_mul(copies)
        .ok_or_else(|| "3D scene exceeds the draw budget".to_string())?;
    let out_verts = base_verts
        .checked_mul(copies)
        .ok_or_else(|| "3D scene exceeds the draw budget".to_string())?;
    budget(out_draws, out_verts)?;

    let mut out = Vec::with_capacity(out_draws);
    if include_original {
        out.extend(draws.iter().cloned());
    }
    for i in 0..count {
        let mut state = hash_seed(seed, (i + 1) as u32);
        let mut offset = match distribution {
            1 => {
                let u = next_signed(&mut state);
                let theta = next01(&mut state) * TAU;
                let r = next01(&mut state).cbrt();
                let sin_phi = (1.0 - u * u).max(0.0).sqrt();
                [
                    sin_phi * theta.cos() * rx * r,
                    u * ry * r,
                    sin_phi * theta.sin() * rz * r,
                ]
            }
            2 => {
                let theta = next01(&mut state) * TAU;
                let r = next01(&mut state).sqrt();
                let y = next_signed(&mut state);
                [theta.cos() * rx * r, y * ry, theta.sin() * rz * r]
            }
            3 => {
                let theta = next01(&mut state) * TAU;
                let radial = 0.85 + 0.30 * next01(&mut state);
                let y = next_signed(&mut state) * 0.25;
                [theta.cos() * rx * radial, y * ry, theta.sin() * rz * radial]
            }
            _ => [
                next_signed(&mut state) * rx,
                next_signed(&mut state) * ry,
                next_signed(&mut state) * rz,
            ],
        };
        let mut motion_state = hash_seed(seed ^ 0x51A7BEEF, (i + 1) as u32);
        if move_speed.abs() > 1e-4 {
            let fx = 0.6 + 0.8 * next01(&mut motion_state);
            let fy = 0.6 + 0.8 * next01(&mut motion_state);
            let fz = 0.6 + 0.8 * next01(&mut motion_state);
            let ph_x = next01(&mut motion_state) * TAU;
            let ph_y = next01(&mut motion_state) * TAU;
            let ph_z = next01(&mut motion_state) * TAU;
            let amp = move_speed * 0.35;
            offset[0] += (time_sec * fx * 2.0 + ph_x).sin() * amp - ph_x.sin() * amp;
            offset[1] += (time_sec * fy * 2.0 + ph_y).sin() * amp - ph_y.sin() * amp;
            offset[2] += (time_sec * fz * 2.0 + ph_z).sin() * amp - ph_z.sin() * amp;
        }
        let scale_mul = min_scale + (max_scale - min_scale) * next01(&mut state);
        let mut drot = [
            next_signed(&mut state) * rot_x * 0.5,
            next_signed(&mut state) * rot_y * 0.5,
            next_signed(&mut state) * rot_z * 0.5,
        ];
        if rot_speed.abs() > 1e-4 {
            let spin = [
                next_signed(&mut motion_state),
                next_signed(&mut motion_state),
                next_signed(&mut motion_state),
            ];
            for k in 0..3 {
                drot[k] += spin[k] * rot_speed * time_sec;
            }
        }
        // YMM (+Y down) -> native (+Y up): flip Y on offsets and X/Z on rotations.
        let native_offset = [offset[0], -offset[1], offset[2]];
        let native_rot = [-drot[0] * DEG2RAD, drot[1] * DEG2RAD, -drot[2] * DEG2RAD];
        for base in draws.iter() {
            let mut d = base.clone();
            for k in 0..3 {
                d.params[0][k] += native_offset[k];
                d.params[1][k] *= scale_mul;
                d.params[2][k] += native_rot[k];
            }
            if d.params.iter().flatten().any(|v| !v.is_finite()) {
                return Err("Invalid instance transform".into());
            }
            out.push(d);
        }
    }
    *draws = out;
    Ok(())
}

// ── Particle effect configuration ──────────────────────────────────────────

#[derive(Clone, Copy, Default)]
struct TrajFrame {
    start_pos: V3,
    speed: f32,
    end_pos: V3,
    op_start: f32,
    gravity: V3,
    op_mid: f32,
    force_rad: V3,
    op_end: f32,
    scale_start: V3,
    scale_end: V3,
    rot_start: V3,
    rot_end: V3,
}

#[derive(Clone)]
struct Config {
    count: i32,
    seed: u32,
    time_sec: f32,
    prewarm: bool,
    show_original: bool,
    cast_shadow: bool,
    affect_wind: bool,

    emitter_shape: i32,
    emitter_size: V3,
    emission_mode: i32,
    lifetime: f32,
    life_random: f32,
    burst_stagger: f32,

    speed: f32,
    speed_random: f32,
    spread_angle_deg: f32,
    emit_direction: V3,
    drag: f32,
    gravity: V3,
    turbulence_strength: f32,
    turbulence_freq: f32,
    flutter_strength: f32,

    size_base: f32,
    size_random: f32,
    size_start_mul: f32,
    size_end_mul: f32,
    aspect_ratio: f32,
    velocity_stretch: f32,

    rotation_speed_deg: f32,
    fade_in_frac: f32,
    fade_out_frac: f32,
    twinkle_strength: f32,

    shape_mode: i32,
    orientation_mode: i32,
    blend_mode: i32,
    color_start: V4,
    color_end: V4,
    hue_variation: f32,
    emissive_intensity: f32,
    lighting_influence: f32,
    use_source_color: bool,

    calculation_mode: i32,
    fps: f32,
    cycle_time_frames: f32,
    travel_time_frames: f32,
    loop_toggle: bool,
    fixed_trajectory: bool,
    start_pos: V3,
    end_pos: V3,
    use_force_angles: bool,
    force_angles_deg: V3,
    force_random_angles_deg: V3,
    air_resistance: f32,
    gravity_arrive_at_end: bool,
    curve_range: f32,

    random_pos_enabled: V3,
    random_pos_sync_se: V3,
    random_start_pos_range: V3,
    random_end_pos_range: V3,

    scale_start: V3,
    scale_end: V3,
    random_scale_enabled: bool,
    random_scale_sync_se: bool,
    random_scale_sync_xyz: bool,
    random_start_scale_range: f32,
    random_end_scale_range: f32,

    rot_start_deg: V3,
    rot_end_deg: V3,
    random_rot_enabled: V3,
    random_rot_sync_se: V3,
    random_start_rot_range_deg: V3,
    random_end_rot_range_deg: V3,

    start_opacity: f32,
    end_opacity: f32,
    opacity_map_enabled: bool,
    opacity_map_mid: f32,
    opacity_map_ease: f32,
    random_opacity_enabled: bool,
    random_opacity_min: f32,
    random_opacity_max: f32,
    random_sat_range: f32,
    random_lum_range: f32,

    traj_frames: Option<Vec<TrajFrame>>,
    traj_window_start: f32,
    traj_window_inv_span: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            count: 150,
            seed: 1,
            time_sec: 0.0,
            prewarm: true,
            show_original: false,
            cast_shadow: false,
            affect_wind: true,
            emitter_shape: 0,
            emitter_size: [800.0, 500.0, 400.0],
            emission_mode: 0,
            lifetime: 3.5,
            life_random: 0.35,
            burst_stagger: 0.05,
            speed: 90.0,
            speed_random: 0.40,
            spread_angle_deg: 180.0,
            emit_direction: [0.0, 1.0, 0.0],
            drag: 0.25,
            gravity: [0.0, 60.0, 0.0],
            turbulence_strength: 45.0,
            turbulence_freq: 0.8,
            flutter_strength: 15.0,
            size_base: 40.0,
            size_random: 0.45,
            size_start_mul: 1.0,
            size_end_mul: 0.6,
            aspect_ratio: 1.0,
            velocity_stretch: 1.0,
            rotation_speed_deg: 90.0,
            fade_in_frac: 0.15,
            fade_out_frac: 0.30,
            twinkle_strength: 0.0,
            shape_mode: 6,
            orientation_mode: 2,
            blend_mode: 0,
            color_start: [1.0; 4],
            color_end: [1.0; 4],
            hue_variation: 0.0,
            emissive_intensity: 0.0,
            lighting_influence: 0.5,
            use_source_color: false,
            calculation_mode: 0,
            fps: 60.0,
            cycle_time_frames: 2.0,
            travel_time_frames: 120.0,
            loop_toggle: true,
            fixed_trajectory: false,
            start_pos: [0.0; 3],
            end_pos: [0.0, 300.0, 0.0],
            use_force_angles: false,
            force_angles_deg: [-90.0, 0.0, 0.0],
            force_random_angles_deg: [0.0; 3],
            air_resistance: 0.0,
            gravity_arrive_at_end: true,
            curve_range: 0.0,
            random_pos_enabled: [0.0; 3],
            random_pos_sync_se: [1.0; 3],
            random_start_pos_range: [0.0; 3],
            random_end_pos_range: [0.0; 3],
            scale_start: [1.0; 3],
            scale_end: [0.6; 3],
            random_scale_enabled: false,
            random_scale_sync_se: false,
            random_scale_sync_xyz: true,
            random_start_scale_range: 0.0,
            random_end_scale_range: 0.0,
            rot_start_deg: [0.0; 3],
            rot_end_deg: [0.0; 3],
            random_rot_enabled: [0.0; 3],
            random_rot_sync_se: [0.0; 3],
            random_start_rot_range_deg: [0.0; 3],
            random_end_rot_range_deg: [0.0; 3],
            start_opacity: 1.0,
            end_opacity: 1.0,
            opacity_map_enabled: false,
            opacity_map_mid: 1.0,
            opacity_map_ease: 0.7,
            random_opacity_enabled: false,
            random_opacity_min: 0.5,
            random_opacity_max: 1.0,
            random_sat_range: 0.0,
            random_lum_range: 0.0,
            traj_frames: None,
            traj_window_start: 0.0,
            traj_window_inv_span: 0.0,
        }
    }
}

fn flip_y(v: V3) -> V3 {
    [v[0], -v[1], v[2]]
}

fn compute_force_direction(angles: V3) -> V3 {
    let pitch = angles[0];
    let yaw = angles[1];
    let roll = angles[2];
    let cp = pitch.cos();
    let x = yaw.sin() * cp;
    let y = -pitch.sin();
    let z = yaw.cos() * cp;
    let (sr, cr) = roll.sin_cos();
    let d = [x * cr - y * sr, x * sr + y * cr, z];
    let len2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if len2 > 1e-6 {
        let inv = 1.0 / len2.sqrt();
        [d[0] * inv, d[1] * inv, d[2] * inv]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn configure(effect: &Value, local: u64, duration: u64, fps: f32) -> Config {
    let safe_fps = fps.max(1.0);
    let time_sec = local as f32 / safe_fps;
    let time_scale = number(effect, "TimeScale", 100.0, local, duration) / 100.0;
    let size_scale = number(effect, "SizeScale", 100.0, local, duration) / 100.0;
    let area_scale = number(effect, "AreaScale", 100.0, local, duration) / 100.0;
    let preset = enum_value(
        effect,
        "Preset",
        0,
        local,
        duration,
        &[
            ("custom", 0),
            ("カスタム", 0),
            ("snow", 1),
            ("雪", 1),
            ("sakura", 2),
            ("桜吹雪", 2),
            ("confetti", 3),
            ("紙吹雪", 3),
            ("sparks", 4),
            ("火花", 4),
            ("fireflies", 5),
            ("ホタル", 5),
            ("rain", 6),
            ("雨", 6),
            ("stardust", 7),
            ("星屑", 7),
            ("smoke", 8),
            ("煙", 8),
            ("burstexplosion", 9),
            ("爆発", 9),
            ("dissolvesource", 10),
            ("粒子化", 10),
        ],
    );
    let preset = if (0..=10).contains(&preset) {
        preset
    } else {
        0
    };
    let count = number(effect, "ParticleCount", 150.0, local, duration)
        .round()
        .clamp(1.0, 50_000.0) as i32;
    let seed = number(effect, "Seed", 1.0, local, duration)
        .max(0.0)
        .round() as u32;
    let prewarm = boolean(effect, "Prewarm", true, local, duration);
    let show_original = boolean(effect, "ShowOriginal", false, local, duration);
    let cast_shadow = boolean(effect, "CastShadow", false, local, duration);
    let use_source_in_preset = boolean(effect, "UseSourceItemInPreset", false, local, duration);

    let mut c = Config::default();
    c.affect_wind = boolean(effect, "AffectBySceneWind", true, local, duration);
    c.fps = safe_fps;
    c.emitter_shape = enum_value(
        effect,
        "EmitterShape",
        0,
        local,
        duration,
        &[
            ("box", 0),
            ("sphere", 1),
            ("spheresurface", 2),
            ("ring", 3),
            ("plane", 4),
            ("point", 5),
            ("sourceimagealpha", 6),
            ("sourcealpha", 6),
            ("直方体", 0),
            ("球体内部", 1),
            ("球面", 2),
            ("リング", 3),
            ("平面", 4),
            ("点", 5),
            ("元画像の不透明部分", 6),
        ],
    )
    .clamp(0, 6);
    c.emission_mode = enum_value(
        effect,
        "EmissionMode",
        0,
        local,
        duration,
        &[
            ("continuous", 0),
            ("burst", 1),
            ("frameinterval", 2),
            ("cycle", 2),
            ("連続ループ発生", 0),
            ("一斉バースト発生", 1),
            ("フレーム周期発生", 2),
        ],
    )
    .clamp(0, 2);
    c.fixed_trajectory = boolean(effect, "FixedTrajectory", true, local, duration);
    c.emitter_size = [
        number(effect, "EmitterSizeX", 800.0, local, duration),
        number(effect, "EmitterSizeY", 500.0, local, duration),
        number(effect, "EmitterSizeZ", 400.0, local, duration),
    ];
    c.lifetime = number(effect, "Lifetime", 3.5, local, duration);
    c.life_random = number(effect, "LifeRandom", 35.0, local, duration) / 100.0;
    c.cycle_time_frames = number(effect, "CycleTime", 2.0, local, duration);
    c.travel_time_frames = number(effect, "TravelTime", 120.0, local, duration);
    c.loop_toggle = boolean(effect, "LoopToggle", true, local, duration);
    c.calculation_mode = enum_value(
        effect,
        "CalculationMode",
        0,
        local,
        duration,
        &[
            ("force", 0),
            ("endposition", 1),
            ("力・物理発射", 0),
            ("最終地点指定", 1),
        ],
    )
    .clamp(0, 1);

    let sx = number(effect, "StartX", 0.0, local, duration);
    let sy = number(effect, "StartY", 0.0, local, duration);
    let sz = number(effect, "StartZ", 0.0, local, duration);
    let mut ex = number(effect, "EndX", 0.0, local, duration);
    let mut ey = number(effect, "EndY", 300.0, local, duration);
    let mut ez = number(effect, "EndZ", 0.0, local, duration);
    if boolean(effect, "SyncStartEndPosX", false, local, duration) {
        ex += sx;
    }
    if boolean(effect, "SyncStartEndPosY", false, local, duration) {
        ey += sy;
    }
    if boolean(effect, "SyncStartEndPosZ", false, local, duration) {
        ez += sz;
    }
    c.start_pos = flip_y([sx, sy, sz]);
    c.end_pos = flip_y([ex, ey, ez]);
    c.gravity_arrive_at_end = boolean(effect, "GravityArriveAtEnd", true, local, duration);
    c.speed = number(effect, "Speed", 90.0, local, duration);
    c.speed_random = number(effect, "SpeedRandom", 40.0, local, duration) / 100.0;
    c.spread_angle_deg = number(effect, "SpreadAngle", 180.0, local, duration);
    c.use_force_angles = true;
    let force_angles = [
        number(effect, "ForcePitch", -90.0, local, duration),
        number(effect, "ForceYaw", 0.0, local, duration),
        number(effect, "ForceRoll", 0.0, local, duration),
    ];
    c.force_angles_deg = force_angles;
    c.force_random_angles_deg = [
        number(effect, "ForceRandomPitch", 0.0, local, duration),
        number(effect, "ForceRandomYaw", 0.0, local, duration),
        number(effect, "ForceRandomRoll", 0.0, local, duration),
    ];
    c.emit_direction = flip_y(compute_force_direction([
        force_angles[0] * DEG2RAD,
        force_angles[1] * DEG2RAD,
        force_angles[2] * DEG2RAD,
    ]));
    c.gravity = flip_y([
        number(effect, "GravityX", 0.0, local, duration),
        number(effect, "GravityY", 60.0, local, duration),
        number(effect, "GravityZ", 0.0, local, duration),
    ]);
    let air = (number(effect, "AirResistance", 0.0, local, duration) / 100.0).clamp(0.0, 1.0);
    c.air_resistance = air;
    c.drag = if air > 1e-4 {
        -(1.0 - air.min(0.99)).ln() * 2.0
    } else {
        0.0
    };
    c.random_pos_enabled = [
        boolean(effect, "RandomPosToggleX", false, local, duration) as i32 as f32,
        boolean(effect, "RandomPosToggleY", false, local, duration) as i32 as f32,
        boolean(effect, "RandomPosToggleZ", false, local, duration) as i32 as f32,
    ];
    c.random_pos_sync_se = [
        boolean(effect, "RandomPosSyncSEX", true, local, duration) as i32 as f32,
        boolean(effect, "RandomPosSyncSEY", true, local, duration) as i32 as f32,
        boolean(effect, "RandomPosSyncSEZ", true, local, duration) as i32 as f32,
    ];
    c.random_start_pos_range = [
        number(effect, "RandomStartPosRangeX", 0.0, local, duration),
        number(effect, "RandomStartPosRangeY", 0.0, local, duration),
        number(effect, "RandomStartPosRangeZ", 0.0, local, duration),
    ];
    c.random_end_pos_range = [
        number(effect, "RandomEndPosRangeX", 0.0, local, duration),
        number(effect, "RandomEndPosRangeY", 0.0, local, duration),
        number(effect, "RandomEndPosRangeZ", 0.0, local, duration),
    ];
    let curve_toggle = boolean(effect, "CurveToggle", false, local, duration);
    c.curve_range = if curve_toggle {
        number(effect, "CurveRange", 200.0, local, duration).max(0.0)
    } else {
        0.0
    };
    c.turbulence_strength = number(effect, "TurbulenceStrength", 0.0, local, duration);
    c.turbulence_freq = number(effect, "TurbulenceFreq", 0.8, local, duration);
    c.flutter_strength = number(effect, "FlutterStrength", 0.0, local, duration);
    c.shape_mode = enum_value(
        effect,
        "ShapeMode",
        6,
        local,
        duration,
        &[
            ("softcircle", 0),
            ("hardcircle", 1),
            ("star", 2),
            ("petal", 3),
            ("spark", 4),
            ("ring", 5),
            ("sourcetexture", 6),
            ("quadcard", 7),
            ("cube3d", 8),
            ("diamond3d", 9),
            ("ソフト円", 0),
            ("ハード円", 1),
            ("キラキラ星", 2),
            ("花びら", 3),
            ("火花", 4),
            ("光輪", 5),
            ("元アイテム", 6),
            ("カード板", 7),
            ("3d立方体", 8),
            ("3dダイヤ", 9),
        ],
    )
    .clamp(0, 9);
    c.orientation_mode = enum_value(
        effect,
        "OrientationMode",
        2,
        local,
        duration,
        &[
            ("billboard", 0),
            ("velocityaligned", 1),
            ("free3d", 2),
            ("billboardy", 3),
            ("velocityaligned2d", 4),
            ("xyz軸ビルボード", 0),
            ("進行方向を向く", 1),
            ("3d自由回転", 2),
            ("y軸ビルボード", 3),
        ],
    )
    .clamp(0, 4);
    c.size_base = number(effect, "ParticleSize", 40.0, local, duration);
    c.size_random = 0.0;
    c.size_start_mul = 1.0;
    c.size_end_mul = 1.0;
    c.aspect_ratio = 1.0;
    c.scale_start = [
        number(effect, "ScaleStartX", 100.0, local, duration) / 100.0,
        number(effect, "ScaleStartY", 100.0, local, duration) / 100.0,
        number(effect, "ScaleStartZ", 100.0, local, duration) / 100.0,
    ];
    c.scale_end = [
        number(effect, "ScaleEndX", 100.0, local, duration) / 100.0,
        number(effect, "ScaleEndY", 100.0, local, duration) / 100.0,
        number(effect, "ScaleEndZ", 100.0, local, duration) / 100.0,
    ];
    c.random_scale_enabled = boolean(effect, "RandomScaleToggle", false, local, duration);
    c.random_scale_sync_se = boolean(effect, "RandomScaleSyncSE", true, local, duration);
    c.random_scale_sync_xyz = boolean(effect, "RandomScaleSyncXYZ", true, local, duration);
    c.random_start_scale_range =
        number(effect, "RandomStartScaleRange", 40.0, local, duration) / 100.0;
    c.random_end_scale_range = number(effect, "RandomEndScaleRange", 0.0, local, duration) / 100.0;
    c.velocity_stretch = number(effect, "VelocityStretch", 1.0, local, duration);
    c.use_source_color = boolean(effect, "UseSourceColor", false, local, duration);
    c.rot_start_deg = [
        number(effect, "RotStartX", 0.0, local, duration),
        number(effect, "RotStartY", 0.0, local, duration),
        number(effect, "RotStartZ", 0.0, local, duration),
    ];
    c.rot_end_deg = [
        number(effect, "RotEndX", 0.0, local, duration),
        number(effect, "RotEndY", 0.0, local, duration),
        number(effect, "RotEndZ", 0.0, local, duration),
    ];
    c.rotation_speed_deg = number(effect, "RotationSpeed3D", 90.0, local, duration);
    c.random_rot_enabled = [
        boolean(effect, "RandomRotToggleX", false, local, duration) as i32 as f32,
        boolean(effect, "RandomRotToggleY", false, local, duration) as i32 as f32,
        boolean(effect, "RandomRotToggleZ", false, local, duration) as i32 as f32,
    ];
    c.random_rot_sync_se = [
        boolean(effect, "RandomRotSyncSEX", true, local, duration) as i32 as f32,
        boolean(effect, "RandomRotSyncSEY", true, local, duration) as i32 as f32,
        boolean(effect, "RandomRotSyncSEZ", true, local, duration) as i32 as f32,
    ];
    c.random_start_rot_range_deg = [
        number(effect, "RandomStartRotRangeX", 0.0, local, duration),
        number(effect, "RandomStartRotRangeY", 0.0, local, duration),
        number(effect, "RandomStartRotRangeZ", 0.0, local, duration),
    ];
    c.random_end_rot_range_deg = [
        number(effect, "RandomEndRotRangeX", 0.0, local, duration),
        number(effect, "RandomEndRotRangeY", 0.0, local, duration),
        number(effect, "RandomEndRotRangeZ", 0.0, local, duration),
    ];
    c.start_opacity =
        (number(effect, "StartOpacity", 100.0, local, duration) / 100.0).clamp(0.0, 1.0);
    c.end_opacity = (number(effect, "EndOpacity", 100.0, local, duration) / 100.0).clamp(0.0, 1.0);
    c.opacity_map_enabled = boolean(effect, "OpacityMapToggle", false, local, duration);
    c.opacity_map_mid =
        (number(effect, "OpacityMapMidPoint", 100.0, local, duration) / 100.0).clamp(0.0, 1.0);
    c.opacity_map_ease = number(effect, "OpacityMapEase", 0.7, local, duration).clamp(0.0, 1.0);
    c.fade_in_frac = number(effect, "FadeIn", 15.0, local, duration) / 100.0;
    c.fade_out_frac = number(effect, "FadeOut", 30.0, local, duration) / 100.0;
    c.random_opacity_enabled = boolean(effect, "RandomOpacityToggle", false, local, duration);
    c.random_opacity_min =
        (number(effect, "RandomOpacityMin", 50.0, local, duration) / 100.0).clamp(0.0, 1.0);
    c.random_opacity_max =
        (number(effect, "RandomOpacityMax", 100.0, local, duration) / 100.0).clamp(0.0, 1.0);
    c.twinkle_strength = number(effect, "TwinkleStrength", 0.0, local, duration) / 100.0;
    c.blend_mode = enum_value(
        effect,
        "BlendMode",
        0,
        local,
        duration,
        &[
            ("alpha", 0),
            ("additive", 1),
            ("通常透過", 0),
            ("加算発光", 1),
        ],
    )
    .clamp(0, 1);
    c.color_start = color(effect, "ColorStart", "#FFFFFFFF");
    c.color_end = color(effect, "ColorEnd", "#FFFFFFFF");
    let random_color = boolean(effect, "RandomColorToggle", false, local, duration);
    c.hue_variation = if random_color {
        (number(effect, "RandomHueRange", 0.0, local, duration) / 360.0) * 0.5
    } else {
        0.0
    };
    c.random_sat_range = if random_color {
        number(effect, "RandomSatRange", 0.0, local, duration) / 100.0
    } else {
        0.0
    };
    c.random_lum_range = if random_color {
        number(effect, "RandomLumRange", 0.0, local, duration) / 100.0
    } else {
        0.0
    };
    c.emissive_intensity = number(effect, "EmissiveIntensity", 0.0, local, duration);
    c.lighting_influence = number(effect, "LightingInfluence", 50.0, local, duration) / 100.0;

    if preset == 0 && c.fixed_trajectory {
        let max_life_sec = if c.emission_mode == 2 {
            (c.travel_time_frames / safe_fps).max(0.05)
        } else {
            (c.lifetime * (1.0 + c.life_random.clamp(0.0, 0.85))).max(0.05)
        };
        let scaled_now = time_sec * time_scale.max(0.0);
        let win_start = scaled_now - max_life_sec;
        let win_span = max_life_sec.max(0.01);
        let sample_count = ((max_life_sec * safe_fps).ceil() as i32 + 1).clamp(2, 256) as usize;
        let sync = [
            boolean(effect, "SyncStartEndPosX", false, local, duration),
            boolean(effect, "SyncStartEndPosY", false, local, duration),
            boolean(effect, "SyncStartEndPosZ", false, local, duration),
        ];
        let mut samples = Vec::with_capacity(sample_count);
        for i in 0..sample_count {
            let t_norm = i as f32 / (sample_count - 1) as f32;
            let sample_scaled = win_start + win_span * t_norm;
            let sample_frame = if time_scale > 1e-4 {
                (((sample_scaled / time_scale) * safe_fps).round() as i64).clamp(0, duration as i64)
                    as u64
            } else {
                local.min(duration)
            };
            samples.push(trajectory_sample(effect, sample_frame, duration, fps, sync));
        }
        c.traj_frames = Some(samples);
        c.traj_window_start = win_start;
        c.traj_window_inv_span = 1.0 / win_span;
    }

    resolve_preset(
        &c,
        preset,
        count,
        seed,
        time_sec,
        time_scale,
        size_scale,
        area_scale,
        prewarm,
        show_original,
        cast_shadow,
        use_source_in_preset,
    )
}

fn trajectory_sample(
    effect: &Value,
    frame: u64,
    duration: u64,
    fps: f32,
    sync: [bool; 3],
) -> TrajFrame {
    let _ = fps;
    let sx = number(effect, "StartX", 0.0, frame, duration);
    let sy = number(effect, "StartY", 0.0, frame, duration);
    let sz = number(effect, "StartZ", 0.0, frame, duration);
    let mut ex = number(effect, "EndX", 0.0, frame, duration);
    let mut ey = number(effect, "EndY", 300.0, frame, duration);
    let mut ez = number(effect, "EndZ", 0.0, frame, duration);
    if sync[0] {
        ex += sx;
    }
    if sync[1] {
        ey += sy;
    }
    if sync[2] {
        ez += sz;
    }
    let force = [
        number(effect, "ForcePitch", -90.0, frame, duration) * DEG2RAD,
        number(effect, "ForceYaw", 0.0, frame, duration) * DEG2RAD,
        number(effect, "ForceRoll", 0.0, frame, duration) * DEG2RAD,
    ];
    TrajFrame {
        start_pos: flip_y([sx, sy, sz]),
        speed: number(effect, "Speed", 90.0, frame, duration),
        end_pos: flip_y([ex, ey, ez]),
        op_start: (number(effect, "StartOpacity", 100.0, frame, duration) / 100.0).clamp(0.0, 1.0),
        gravity: flip_y([
            number(effect, "GravityX", 0.0, frame, duration),
            number(effect, "GravityY", 60.0, frame, duration),
            number(effect, "GravityZ", 0.0, frame, duration),
        ]),
        op_mid: (number(effect, "OpacityMapMidPoint", 100.0, frame, duration) / 100.0)
            .clamp(0.0, 1.0),
        force_rad: force,
        op_end: (number(effect, "EndOpacity", 100.0, frame, duration) / 100.0).clamp(0.0, 1.0),
        scale_start: [
            number(effect, "ScaleStartX", 100.0, frame, duration) / 100.0,
            number(effect, "ScaleStartY", 100.0, frame, duration) / 100.0,
            number(effect, "ScaleStartZ", 100.0, frame, duration) / 100.0,
        ],
        scale_end: [
            number(effect, "ScaleEndX", 100.0, frame, duration) / 100.0,
            number(effect, "ScaleEndY", 100.0, frame, duration) / 100.0,
            number(effect, "ScaleEndZ", 100.0, frame, duration) / 100.0,
        ],
        rot_start: [
            number(effect, "RotStartX", 0.0, frame, duration) * DEG2RAD,
            number(effect, "RotStartY", 0.0, frame, duration) * DEG2RAD,
            number(effect, "RotStartZ", 0.0, frame, duration) * DEG2RAD,
        ],
        rot_end: [
            number(effect, "RotEndX", 0.0, frame, duration) * DEG2RAD,
            number(effect, "RotEndY", 0.0, frame, duration) * DEG2RAD,
            number(effect, "RotEndZ", 0.0, frame, duration) * DEG2RAD,
        ],
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_preset(
    custom: &Config,
    preset: i32,
    count: i32,
    seed: u32,
    time_sec: f32,
    time_scale: f32,
    size_scale: f32,
    area_scale: f32,
    prewarm: bool,
    show_original: bool,
    cast_shadow: bool,
    use_source_item_in_preset: bool,
) -> Config {
    let scaled_time = time_sec * time_scale.max(0.0);
    let s_scale = size_scale.max(0.05);
    let a_scale = area_scale.max(0.05);
    let clamped_count = count.clamp(1, 50_000);
    if preset == 0 {
        let mut c = custom.clone();
        c.count = clamped_count;
        c.seed = seed;
        c.time_sec = scaled_time;
        c.prewarm = prewarm;
        c.show_original = show_original;
        c.cast_shadow = cast_shadow;
        c.size_base *= s_scale;
        for k in 0..3 {
            c.emitter_size[k] *= a_scale;
        }
        c.lifetime = c.lifetime.max(0.05);
        return c;
    }

    let mut p = Config::default();
    p.count = clamped_count;
    p.seed = seed;
    p.time_sec = scaled_time;
    p.prewarm = prewarm;
    p.affect_wind = custom.affect_wind;
    p.show_original = show_original;
    p.cast_shadow = cast_shadow;
    p.emitter_size = [
        p.emitter_size[0] * a_scale,
        p.emitter_size[1] * a_scale,
        p.emitter_size[2] * a_scale,
    ];
    p.size_base *= s_scale;
    match preset {
        1 => {
            p.emitter_shape = 0;
            p.emitter_size = [1600.0 * a_scale, 900.0 * a_scale, 1000.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 5.5;
            p.life_random = 0.35;
            p.speed = 35.0;
            p.speed_random = 0.45;
            p.spread_angle_deg = 45.0;
            p.emit_direction = flip_y([0.15, 1.0, 0.0]);
            p.gravity = flip_y([10.0, 95.0, 0.0]);
            p.drag = 0.6;
            p.turbulence_strength = 55.0;
            p.turbulence_freq = 0.65;
            p.flutter_strength = 28.0;
            p.size_base = 18.0 * s_scale;
            p.size_random = 0.55;
            p.size_start_mul = 0.9;
            p.size_end_mul = 0.8;
            p.shape_mode = 0;
            p.orientation_mode = 0;
            p.blend_mode = 0;
            p.color_start = [0.95, 0.98, 1.0, 0.92];
            p.color_end = [0.85, 0.93, 1.0, 0.85];
            p.emissive_intensity = 0.45;
            p.lighting_influence = 0.35;
            p.fade_in_frac = 0.15;
            p.fade_out_frac = 0.25;
        }
        2 => {
            p.emitter_shape = 0;
            p.emitter_size = [1600.0 * a_scale, 900.0 * a_scale, 900.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 5.0;
            p.life_random = 0.30;
            p.speed = 75.0;
            p.speed_random = 0.40;
            p.spread_angle_deg = 55.0;
            p.emit_direction = flip_y([0.6, 0.7, 0.1]);
            p.gravity = flip_y([35.0, 110.0, 0.0]);
            p.drag = 0.8;
            p.turbulence_strength = 70.0;
            p.turbulence_freq = 1.1;
            p.flutter_strength = 42.0;
            p.rotation_speed_deg = 190.0;
            p.size_base = 24.0 * s_scale;
            p.size_random = 0.35;
            p.size_start_mul = 1.0;
            p.size_end_mul = 0.9;
            p.shape_mode = 3;
            p.orientation_mode = 2;
            p.blend_mode = 0;
            p.color_start = [1.0, 0.74, 0.85, 0.96];
            p.color_end = [1.0, 0.88, 0.93, 0.90];
            p.hue_variation = 0.04;
            p.emissive_intensity = 0.25;
            p.lighting_influence = 0.55;
            p.fade_in_frac = 0.12;
            p.fade_out_frac = 0.22;
        }
        3 => {
            p.emitter_shape = 0;
            p.emitter_size = [1400.0 * a_scale, 600.0 * a_scale, 800.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 4.2;
            p.life_random = 0.25;
            p.speed = 120.0;
            p.speed_random = 0.45;
            p.spread_angle_deg = 75.0;
            p.emit_direction = flip_y([0.0, 1.0, 0.0]);
            p.gravity = flip_y([0.0, 160.0, 0.0]);
            p.drag = 0.9;
            p.turbulence_strength = 50.0;
            p.turbulence_freq = 1.3;
            p.flutter_strength = 55.0;
            p.rotation_speed_deg = 320.0;
            p.size_base = 22.0 * s_scale;
            p.size_random = 0.35;
            p.aspect_ratio = 0.58;
            p.shape_mode = 7;
            p.orientation_mode = 2;
            p.blend_mode = 0;
            p.color_start = [1.0, 0.28, 0.35, 1.0];
            p.color_end = [1.0, 0.82, 0.20, 1.0];
            p.hue_variation = 1.0;
            p.emissive_intensity = 0.2;
            p.lighting_influence = 0.7;
            p.fade_in_frac = 0.08;
            p.fade_out_frac = 0.18;
        }
        4 => {
            p.emitter_shape = 5;
            p.emitter_size = [40.0 * a_scale, 40.0 * a_scale, 40.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 1.6;
            p.life_random = 0.45;
            p.speed = 520.0;
            p.speed_random = 0.55;
            p.spread_angle_deg = 110.0;
            p.emit_direction = flip_y([0.0, -1.0, 0.0]);
            p.gravity = flip_y([0.0, 420.0, 0.0]);
            p.drag = 0.45;
            p.turbulence_strength = 25.0;
            p.turbulence_freq = 2.2;
            p.flutter_strength = 0.0;
            p.size_base = 14.0 * s_scale;
            p.size_random = 0.45;
            p.size_start_mul = 1.1;
            p.size_end_mul = 0.25;
            p.velocity_stretch = 2.4;
            p.shape_mode = 4;
            p.orientation_mode = 1;
            p.blend_mode = 1;
            p.color_start = [1.0, 0.88, 0.45, 1.0];
            p.color_end = [1.0, 0.22, 0.04, 0.85];
            p.hue_variation = 0.06;
            p.emissive_intensity = 2.2;
            p.lighting_influence = 0.0;
            p.fade_in_frac = 0.04;
            p.fade_out_frac = 0.40;
        }
        5 => {
            p.emitter_shape = 0;
            p.emitter_size = [1400.0 * a_scale, 800.0 * a_scale, 900.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 4.8;
            p.life_random = 0.40;
            p.speed = 30.0;
            p.speed_random = 0.50;
            p.spread_angle_deg = 180.0;
            p.emit_direction = flip_y([0.0, -1.0, 0.0]);
            p.gravity = flip_y([0.0, -12.0, 0.0]);
            p.drag = 0.5;
            p.turbulence_strength = 85.0;
            p.turbulence_freq = 0.9;
            p.flutter_strength = 25.0;
            p.size_base = 26.0 * s_scale;
            p.size_random = 0.50;
            p.size_start_mul = 0.8;
            p.size_end_mul = 0.8;
            p.twinkle_strength = 0.75;
            p.shape_mode = 0;
            p.orientation_mode = 0;
            p.blend_mode = 1;
            p.color_start = [0.75, 1.0, 0.35, 0.95];
            p.color_end = [1.0, 0.82, 0.25, 0.85];
            p.hue_variation = 0.12;
            p.emissive_intensity = 1.6;
            p.lighting_influence = 0.0;
            p.fade_in_frac = 0.22;
            p.fade_out_frac = 0.30;
        }
        6 => {
            p.emitter_shape = 4;
            p.emitter_size = [1800.0 * a_scale, 900.0 * a_scale, 1100.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 1.1;
            p.life_random = 0.20;
            p.speed = 1400.0;
            p.speed_random = 0.20;
            p.spread_angle_deg = 4.0;
            p.emit_direction = flip_y([0.08, 1.0, 0.0]);
            p.gravity = flip_y([0.0, 600.0, 0.0]);
            p.drag = 0.0;
            p.turbulence_strength = 4.0;
            p.turbulence_freq = 1.0;
            p.size_base = 16.0 * s_scale;
            p.size_random = 0.25;
            p.velocity_stretch = 4.5;
            p.shape_mode = 4;
            p.orientation_mode = 1;
            p.blend_mode = 0;
            p.color_start = [0.72, 0.86, 1.0, 0.55];
            p.color_end = [0.82, 0.92, 1.0, 0.35];
            p.emissive_intensity = 0.35;
            p.lighting_influence = 0.25;
            p.fade_in_frac = 0.05;
            p.fade_out_frac = 0.15;
        }
        7 => {
            p.emitter_shape = 1;
            p.emitter_size = [1200.0 * a_scale, 800.0 * a_scale, 800.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 4.0;
            p.life_random = 0.40;
            p.speed = 40.0;
            p.speed_random = 0.60;
            p.spread_angle_deg = 180.0;
            p.emit_direction = flip_y([0.0, -1.0, 0.0]);
            p.gravity = flip_y([0.0, -15.0, 0.0]);
            p.drag = 0.4;
            p.turbulence_strength = 45.0;
            p.turbulence_freq = 0.7;
            p.rotation_speed_deg = 80.0;
            p.twinkle_strength = 0.85;
            p.size_base = 24.0 * s_scale;
            p.size_random = 0.55;
            p.shape_mode = 2;
            p.orientation_mode = 0;
            p.blend_mode = 1;
            p.color_start = [0.65, 0.85, 1.0, 1.0];
            p.color_end = [1.0, 0.72, 0.96, 0.90];
            p.hue_variation = 0.35;
            p.emissive_intensity = 1.9;
            p.lighting_influence = 0.0;
            p.fade_in_frac = 0.20;
            p.fade_out_frac = 0.30;
        }
        8 => {
            p.emitter_shape = 1;
            p.emitter_size = [140.0 * a_scale, 80.0 * a_scale, 140.0 * a_scale];
            p.emission_mode = 0;
            p.lifetime = 3.8;
            p.life_random = 0.30;
            p.speed = 95.0;
            p.speed_random = 0.30;
            p.spread_angle_deg = 28.0;
            p.emit_direction = flip_y([0.0, -1.0, 0.0]);
            p.gravity = flip_y([8.0, -55.0, 0.0]);
            p.drag = 0.55;
            p.turbulence_strength = 60.0;
            p.turbulence_freq = 0.7;
            p.rotation_speed_deg = 45.0;
            p.size_base = 85.0 * s_scale;
            p.size_random = 0.35;
            p.size_start_mul = 0.45;
            p.size_end_mul = 2.1;
            p.shape_mode = 0;
            p.orientation_mode = 0;
            p.blend_mode = 0;
            p.color_start = [0.86, 0.88, 0.92, 0.42];
            p.color_end = [0.65, 0.68, 0.74, 0.20];
            p.emissive_intensity = 0.05;
            p.lighting_influence = 0.75;
            p.fade_in_frac = 0.18;
            p.fade_out_frac = 0.45;
        }
        9 => {
            p.emitter_shape = 2;
            p.emitter_size = [30.0 * a_scale, 30.0 * a_scale, 30.0 * a_scale];
            p.emission_mode = 1;
            p.prewarm = false;
            p.lifetime = 2.2;
            p.life_random = 0.30;
            p.burst_stagger = 0.06;
            p.speed = 620.0;
            p.speed_random = 0.45;
            p.spread_angle_deg = 180.0;
            p.emit_direction = flip_y([0.0, -1.0, 0.0]);
            p.gravity = flip_y([0.0, 240.0, 0.0]);
            p.drag = 1.6;
            p.turbulence_strength = 25.0;
            p.turbulence_freq = 1.8;
            p.size_base = 24.0 * s_scale;
            p.size_random = 0.45;
            p.size_start_mul = 1.25;
            p.size_end_mul = 0.15;
            p.velocity_stretch = 1.6;
            p.shape_mode = 4;
            p.orientation_mode = 1;
            p.blend_mode = 1;
            p.color_start = [1.0, 0.92, 0.55, 1.0];
            p.color_end = [1.0, 0.20, 0.05, 0.90];
            p.hue_variation = 0.08;
            p.emissive_intensity = 2.5;
            p.lighting_influence = 0.0;
            p.fade_in_frac = 0.02;
            p.fade_out_frac = 0.45;
        }
        10 => {
            p.emitter_shape = 6;
            p.emitter_size = [0.0, 0.0, 16.0 * a_scale];
            p.emission_mode = 1;
            p.prewarm = false;
            p.show_original = false;
            p.lifetime = 2.4;
            p.life_random = 0.35;
            p.burst_stagger = 0.35;
            p.speed = 140.0;
            p.speed_random = 0.50;
            p.spread_angle_deg = 85.0;
            p.emit_direction = flip_y([0.4, -0.8, 0.2]);
            p.gravity = flip_y([30.0, -90.0, 0.0]);
            p.drag = 0.5;
            p.turbulence_strength = 65.0;
            p.turbulence_freq = 1.4;
            p.rotation_speed_deg = 180.0;
            p.size_base = 16.0 * s_scale;
            p.size_random = 0.40;
            p.size_start_mul = 1.0;
            p.size_end_mul = 0.1;
            p.shape_mode = 0;
            p.orientation_mode = 0;
            p.blend_mode = 0;
            p.use_source_color = true;
            p.color_start = [1.0; 4];
            p.color_end = [1.0; 4];
            p.emissive_intensity = 0.25;
            p.lighting_influence = 0.4;
            p.fade_in_frac = 0.05;
            p.fade_out_frac = 0.35;
        }
        _ => {}
    }
    if use_source_item_in_preset {
        p.shape_mode = 6;
        p.blend_mode = 0;
        p.color_start = [1.0; 4];
        p.color_end = [1.0; 4];
        p.emissive_intensity = 0.0;
        p.lighting_influence = 0.7;
        if matches!(preset, 4 | 6 | 9) {
            p.velocity_stretch = 0.25;
        }
    }
    p.scale_start = [
        p.size_start_mul,
        p.size_start_mul * p.aspect_ratio,
        p.size_start_mul,
    ];
    p.scale_end = [
        p.size_end_mul,
        p.size_end_mul * p.aspect_ratio,
        p.size_end_mul,
    ];
    p.aspect_ratio = 1.0;
    p.start_opacity = 1.0;
    p.end_opacity = 1.0;
    p.opacity_map_enabled = false;
    p.fixed_trajectory = false;
    p.traj_frames = None;
    p.use_force_angles = false;
    p.calculation_mode = 0;
    p
}

// ── Particle simulation ────────────────────────────────────────────────────

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846CA68B);
    x ^= x >> 16;
    x
}

fn hash01(id: u32, seed: u32, salt: u32) -> f32 {
    let h = hash_u32(
        id.wrapping_mul(0x9E3779B9) ^ seed.wrapping_mul(0x85EBCA6B) ^ salt.wrapping_mul(0xC2B2AE35),
    );
    (h & 0x00FFFFFF) as f32 / 16_777_216.0
}

fn hsl_adjust(rgb: V3, hue_shift_turns: f32, sat_delta: f32, lum_delta: f32) -> V3 {
    if hue_shift_turns.abs() < 1e-4 && sat_delta.abs() < 1e-4 && lum_delta.abs() < 1e-4 {
        return rgb;
    }
    let r = rgb[0];
    let g = rgb[1];
    let b = rgb[2];
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let delta = max_c - min_c;
    let l = 0.5 * (max_c + min_c);
    let mut h = 0.0;
    let mut s = 0.0;
    if delta > 1e-5 {
        s = delta / (1e-5_f32).max(1.0 - (2.0 * l - 1.0).abs());
        if max_c == r {
            h = ((g - b) / delta) % 6.0;
        } else if max_c == g {
            h = (b - r) / delta + 2.0;
        } else {
            h = (r - g) / delta + 4.0;
        }
        h /= 6.0;
        if h < 0.0 {
            h += 1.0;
        }
    }
    h = (h + hue_shift_turns) % 1.0;
    if h < 0.0 {
        h += 1.0;
    }
    s = (s * (1.0 + sat_delta)).clamp(0.0, 1.0);
    let l = (l * (1.0 + lum_delta)).clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
    let m = l - 0.5 * c;
    let (r, g, b) = if h * 6.0 < 1.0 {
        (c, x, 0.0)
    } else if h * 6.0 < 2.0 {
        (x, c, 0.0)
    } else if h * 6.0 < 3.0 {
        (0.0, c, x)
    } else if h * 6.0 < 4.0 {
        (0.0, x, c)
    } else if h * 6.0 < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r + m, g + m, b + m]
}

struct SpawnPoint {
    uv: [f32; 2],
    color: V4,
}

struct Particle {
    pos: V3,
    vel: V3,
    rot: V3,
    scale: V3,
    color: V4,
}

#[derive(Clone, Copy)]
struct Emitter {
    rot: V3,
    scale: V3,
    pos: V3,
}

impl Emitter {
    fn point(&self, p: V3) -> V3 {
        let scaled = [
            p[0] * self.scale[0],
            p[1] * self.scale[1],
            p[2] * self.scale[2],
        ];
        let r = rotate_euler(scaled, self.rot);
        [r[0] + self.pos[0], r[1] + self.pos[1], r[2] + self.pos[2]]
    }
    fn vector(&self, v: V3) -> V3 {
        let scaled = [
            v[0] * self.scale[0],
            v[1] * self.scale[1],
            v[2] * self.scale[2],
        ];
        rotate_euler(scaled, self.rot)
    }
}

fn rotate_euler(v: V3, r: V3) -> V3 {
    let (sx, cx) = r[0].sin_cos();
    let a = [v[0], v[1] * cx - v[2] * sx, v[1] * sx + v[2] * cx];
    let (sy, cy) = r[1].sin_cos();
    let b = [a[0] * cy + a[2] * sy, a[1], -a[0] * sy + a[2] * cy];
    let (sz, cz) = r[2].sin_cos();
    [b[0] * cz - b[1] * sz, b[0] * sz + b[1] * cz, b[2]]
}

fn normalize(v: V3) -> V3 {
    let len2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len2 > 1e-12 {
        let inv = 1.0 / len2.sqrt();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn lerp3(a: V3, b: V3, t: f32) -> V3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn sample_traj(cfg: &Config, birth: f32) -> TrajFrame {
    if let Some(frames) = cfg.traj_frames.as_ref()
        && !frames.is_empty()
    {
        let last = frames.len() - 1;
        if last == 0 || cfg.traj_window_inv_span <= 0.0 {
            return frames[0];
        }
        let u = ((birth - cfg.traj_window_start) * cfg.traj_window_inv_span).clamp(0.0, 1.0);
        let idx_f = u * last as f32;
        let i0 = (idx_f as i32).clamp(0, last as i32) as usize;
        let i1 = (i0 + 1).min(last);
        let t = idx_f - i0 as f32;
        let a = &frames[i0];
        let b = &frames[i1];
        return TrajFrame {
            start_pos: lerp3(a.start_pos, b.start_pos, t),
            speed: a.speed + (b.speed - a.speed) * t,
            end_pos: lerp3(a.end_pos, b.end_pos, t),
            op_start: a.op_start + (b.op_start - a.op_start) * t,
            gravity: lerp3(a.gravity, b.gravity, t),
            op_mid: a.op_mid + (b.op_mid - a.op_mid) * t,
            force_rad: lerp3(a.force_rad, b.force_rad, t),
            op_end: a.op_end + (b.op_end - a.op_end) * t,
            scale_start: lerp3(a.scale_start, b.scale_start, t),
            scale_end: lerp3(a.scale_end, b.scale_end, t),
            rot_start: lerp3(a.rot_start, b.rot_start, t),
            rot_end: lerp3(a.rot_end, b.rot_end, t),
        };
    }
    TrajFrame {
        start_pos: cfg.start_pos,
        speed: cfg.speed,
        end_pos: cfg.end_pos,
        op_start: cfg.start_opacity,
        gravity: cfg.gravity,
        op_mid: cfg.opacity_map_mid,
        force_rad: [
            cfg.force_angles_deg[0] * DEG2RAD,
            cfg.force_angles_deg[1] * DEG2RAD,
            cfg.force_angles_deg[2] * DEG2RAD,
        ],
        op_end: cfg.end_opacity,
        scale_start: cfg.scale_start,
        scale_end: cfg.scale_end,
        rot_start: [
            cfg.rot_start_deg[0] * DEG2RAD,
            cfg.rot_start_deg[1] * DEG2RAD,
            cfg.rot_start_deg[2] * DEG2RAD,
        ],
        rot_end: [
            cfg.rot_end_deg[0] * DEG2RAD,
            cfg.rot_end_deg[1] * DEG2RAD,
            cfg.rot_end_deg[2] * DEG2RAD,
        ],
    }
}

fn eval_particle(
    instance: usize,
    cfg: &Config,
    emitter: &Emitter,
    tex_w: f32,
    tex_h: f32,
    spawns: &[SpawnPoint],
) -> Option<Particle> {
    let id = instance as u32;
    let age;
    let life;
    let mut cycle = 0u32;

    if cfg.emission_mode == 2 {
        let fps = cfg.fps.max(1.0);
        let cycle_f = cfg.cycle_time_frames.max(0.01);
        let life_f = cfg.travel_time_frames.max(0.5);
        life = life_f / fps;
        let t_start_f = id as f32 * cycle_f;
        let time_f = cfg.time_sec * fps;
        if cfg.loop_toggle {
            let loop_dur_f = cycle_f.max(cfg.count.max(1) as f32 * cycle_f);
            let mut t_in_loop = (time_f + 1e-3) % loop_dur_f;
            if t_in_loop < 0.0 {
                t_in_loop += loop_dur_f;
            }
            let mut rel_f = t_in_loop - t_start_f;
            if rel_f < 0.0 {
                rel_f += loop_dur_f;
            }
            if rel_f >= life_f {
                return None;
            }
            age = rel_f / fps;
        } else {
            let age_f = (time_f + 1e-3) - t_start_f;
            if age_f < 0.0 || age_f >= life_f {
                return None;
            }
            age = age_f / fps;
        }
    } else {
        let life_rand =
            1.0 + (hash01(id, cfg.seed, 1) * 2.0 - 1.0) * cfg.life_random.clamp(0.0, 0.85);
        life = (cfg.lifetime * life_rand).max(0.05);
        if cfg.emission_mode == 1 {
            let stagger = hash01(id, cfg.seed, 2) * cfg.burst_stagger.max(0.0);
            age = cfg.time_sec - stagger;
            if age < 0.0 || age >= life {
                return None;
            }
        } else {
            let phase = hash01(id, cfg.seed, 2) * life;
            let t_eff = if cfg.prewarm {
                cfg.time_sec + phase
            } else {
                cfg.time_sec - phase
            };
            if t_eff < 0.0 {
                return None;
            }
            cycle = (t_eff / life).floor() as u32;
            age = t_eff - cycle as f32 * life;
        }
    }

    let birth_time = cfg.time_sec - age;
    let tf = sample_traj(cfg, birth_time);
    let life_t = (age / life).clamp(0.0, 1.0);
    let salt_base = cycle.wrapping_mul(31);

    let u1 = hash01(id, cfg.seed, 10u32.wrapping_add(salt_base));
    let u2 = hash01(id, cfg.seed, 11u32.wrapping_add(salt_base));
    let u3 = hash01(id, cfg.seed, 12u32.wrapping_add(salt_base));
    let u4 = hash01(id, cfg.seed, 13u32.wrapping_add(salt_base));
    let u5 = hash01(id, cfg.seed, 14u32.wrapping_add(salt_base));
    let u6 = hash01(id, cfg.seed, 15u32.wrapping_add(salt_base));

    let half = mul(cfg.emitter_size, 0.5);
    let local_spawn;
    let mut src_color = [1.0; 4];
    match cfg.emitter_shape {
        0 => {
            local_spawn = [
                (u1 * 2.0 - 1.0) * half[0],
                -(u2 * 2.0 - 1.0) * half[1],
                (u3 * 2.0 - 1.0) * half[2],
            ];
        }
        1 | 2 => {
            let z = u1 * 2.0 - 1.0;
            let phi = u2 * TAU;
            let r_sin = (1.0 - z * z).max(0.0).sqrt();
            let rad = if cfg.emitter_shape == 2 {
                1.0
            } else {
                u3.cbrt()
            };
            local_spawn = [
                r_sin * phi.cos() * rad * half[0],
                -z * rad * half[1],
                r_sin * phi.sin() * rad * half[2],
            ];
        }
        3 => {
            let ang = u1 * TAU;
            let rad = 0.85 + 0.30 * u2;
            local_spawn = [
                ang.cos() * rad * half[0],
                -(u3 * 2.0 - 1.0) * half[1] * 0.2,
                ang.sin() * rad * half[2],
            ];
        }
        4 => {
            local_spawn = [
                (u1 * 2.0 - 1.0) * half[0],
                half[1],
                (u3 * 2.0 - 1.0) * half[2],
            ];
        }
        5 => {
            local_spawn = [
                (u1 * 2.0 - 1.0) * 2.0,
                -(u2 * 2.0 - 1.0) * 2.0,
                (u3 * 2.0 - 1.0) * 2.0,
            ];
        }
        _ => {
            if !spawns.is_empty() {
                let idx = hash_u32(id ^ cfg.seed.wrapping_mul(747_796_405).wrapping_add(cycle))
                    as usize
                    % spawns.len();
                let sp = &spawns[idx];
                local_spawn = [
                    (sp.uv[0] - 0.5) * tex_w,
                    (0.5 - sp.uv[1]) * tex_h,
                    (u3 * 2.0 - 1.0) * half[2],
                ];
                src_color = sp.color;
            } else {
                local_spawn = [
                    (u1 - 0.5) * tex_w,
                    (0.5 - u2) * tex_h,
                    (u3 * 2.0 - 1.0) * half[2],
                ];
            }
        }
    }

    let start_off_ymm = [
        if cfg.random_pos_enabled[0] > 0.5 {
            (hash01(id, cfg.seed, 60u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_start_pos_range[0]
        } else {
            0.0
        },
        if cfg.random_pos_enabled[1] > 0.5 {
            (hash01(id, cfg.seed, 61u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_start_pos_range[1]
        } else {
            0.0
        },
        if cfg.random_pos_enabled[2] > 0.5 {
            (hash01(id, cfg.seed, 62u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_start_pos_range[2]
        } else {
            0.0
        },
    ];
    let start_off = flip_y(start_off_ymm);

    let (mut pos, mut vel);
    if cfg.calculation_mode == 1 {
        let end_off_ymm = [
            if cfg.random_pos_enabled[0] > 0.5 {
                (if cfg.random_pos_sync_se[0] > 0.5 {
                    start_off_ymm[0]
                } else {
                    0.0
                }) + (hash01(id, cfg.seed, 63u32.wrapping_add(salt_base)) - 0.5)
                    * cfg.random_end_pos_range[0]
            } else {
                0.0
            },
            if cfg.random_pos_enabled[1] > 0.5 {
                (if cfg.random_pos_sync_se[1] > 0.5 {
                    start_off_ymm[1]
                } else {
                    0.0
                }) + (hash01(id, cfg.seed, 64u32.wrapping_add(salt_base)) - 0.5)
                    * cfg.random_end_pos_range[1]
            } else {
                0.0
            },
            if cfg.random_pos_enabled[2] > 0.5 {
                (if cfg.random_pos_sync_se[2] > 0.5 {
                    start_off_ymm[2]
                } else {
                    0.0
                }) + (hash01(id, cfg.seed, 65u32.wrapping_add(salt_base)) - 0.5)
                    * cfg.random_end_pos_range[2]
            } else {
                0.0
            },
        ];
        let end_off = flip_y(end_off_ymm);
        let p0 = emitter.point(add(add(local_spawn, tf.start_pos), start_off));
        let p1 = emitter.point(add(add(local_spawn, tf.end_pos), end_off));
        let (u, du_dt) = if cfg.air_resistance > 1e-3 {
            let k = cfg.air_resistance.clamp(0.0, 1.0) * 6.0;
            let denom = (1.0 - (-k).exp()).max(1e-4);
            let ek = (-k * life_t).exp();
            ((1.0 - ek) / denom, (k * ek) / (denom * life))
        } else {
            (life_t, 1.0 / life)
        };
        pos = lerp3(p0, p1, u);
        vel = mul(sub(p1, p0), du_dt);
        let (g_term, dg_dt) = if cfg.gravity_arrive_at_end {
            (life_t * life_t - life_t, (2.0 * life_t - 1.0) / life)
        } else {
            (life_t * life_t, (2.0 * life_t) / life)
        };
        pos = add(pos, mul(tf.gravity, g_term));
        vel = add(vel, mul(tf.gravity, dg_dt));
    } else {
        let emit_axis = if cfg.emitter_shape == 2
            && local_spawn[0] * local_spawn[0]
                + local_spawn[1] * local_spawn[1]
                + local_spawn[2] * local_spawn[2]
                > 1e-4
        {
            normalize(local_spawn)
        } else if cfg.use_force_angles {
            let ang = [
                tf.force_rad[0]
                    + (hash01(id, cfg.seed, 69u32.wrapping_add(salt_base)) - 0.5)
                        * cfg.force_random_angles_deg[0]
                        * DEG2RAD,
                tf.force_rad[1]
                    + (hash01(id, cfg.seed, 70u32.wrapping_add(salt_base)) - 0.5)
                        * cfg.force_random_angles_deg[1]
                        * DEG2RAD,
                tf.force_rad[2]
                    + (hash01(id, cfg.seed, 71u32.wrapping_add(salt_base)) - 0.5)
                        * cfg.force_random_angles_deg[2]
                        * DEG2RAD,
            ];
            flip_y(compute_force_direction(ang))
        } else {
            let len2 = dot(cfg.emit_direction, cfg.emit_direction);
            if len2 > 1e-6 {
                normalize(cfg.emit_direction)
            } else {
                [0.0, 1.0, 0.0]
            }
        };
        let ref_up = if emit_axis[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let tan1 = normalize(cross(ref_up, emit_axis));
        let tan2 = cross(emit_axis, tan1);
        let max_cone = cfg.spread_angle_deg.clamp(0.0, 180.0) * DEG2RAD;
        let cos_theta = 1.0 - u4 * (1.0 - max_cone.cos());
        let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
        let phi_cone = u5 * TAU;
        let local_dir = add(
            mul(emit_axis, cos_theta),
            mul(
                add(mul(tan1, phi_cone.cos()), mul(tan2, phi_cone.sin())),
                sin_theta,
            ),
        );
        let spd = (tf.speed * (1.0 + (u6 * 2.0 - 1.0) * cfg.speed_random)).max(0.0);
        let p0 = emitter.point(add(add(local_spawn, tf.start_pos), start_off));
        let v0 = emitter.vector(mul(local_dir, spd));
        let k = cfg.drag.max(0.0);
        let ekt = if k > 1e-4 { (-k * age).exp() } else { 1.0 };
        let pos_term_v = if k > 1e-4 { (1.0 - ekt) / k } else { age };
        let pos_term_g = if k > 1e-4 {
            (age - pos_term_v) / k
        } else {
            0.5 * age * age
        };
        pos = add(add(p0, mul(v0, pos_term_v)), mul(tf.gravity, pos_term_g));
        vel = add(mul(v0, ekt), mul(tf.gravity, pos_term_v));
    }

    if cfg.curve_range.abs() > 1e-3 {
        let c_off_ymm = [
            (hash01(id, cfg.seed, 66u32.wrapping_add(salt_base)) - 0.5) * cfg.curve_range,
            (hash01(id, cfg.seed, 67u32.wrapping_add(salt_base)) - 0.5) * cfg.curve_range,
            (hash01(id, cfg.seed, 68u32.wrapping_add(salt_base)) - 0.5) * cfg.curve_range,
        ];
        let c_off = flip_y(c_off_ymm);
        let arch = 4.0 * life_t * (1.0 - life_t);
        let d_arch = 4.0 * (1.0 - 2.0 * life_t) / life;
        pos = add(pos, mul(c_off, arch));
        vel = add(vel, mul(c_off, d_arch));
    }

    let age_ramp = (age * 4.0).clamp(0.0, 1.0);
    let ph_x = hash01(id, cfg.seed, 20u32.wrapping_add(salt_base)) * TAU;
    let ph_y = hash01(id, cfg.seed, 21u32.wrapping_add(salt_base)) * TAU;
    let ph_z = hash01(id, cfg.seed, 22u32.wrapping_add(salt_base)) * TAU;
    let w = (cfg.turbulence_freq * TAU).max(0.05);

    if cfg.turbulence_strength.abs() > 1e-4 {
        let turb_ymm = [
            (age * w + ph_x).sin() * (age * w * 0.57 + ph_z).cos(),
            (age * w * 0.83 + ph_y).sin(),
            (age * w * 0.71 + ph_z).cos() * (age * w * 0.43 + ph_x).sin(),
        ];
        pos = add(
            pos,
            mul(flip_y(turb_ymm), cfg.turbulence_strength * age_ramp),
        );
        let dv_ymm = [
            (age * w + ph_x).cos() * w * cfg.turbulence_strength * age_ramp * 0.5,
            (age * w * 0.83 + ph_y).cos() * w * 0.83 * cfg.turbulence_strength * age_ramp * 0.5,
            -(age * w * 0.71 + ph_z).sin() * w * 0.71 * cfg.turbulence_strength * age_ramp * 0.5,
        ];
        vel = add(vel, flip_y(dv_ymm));
    }
    if cfg.flutter_strength.abs() > 1e-4 {
        let fw = 4.2;
        let flt_ymm = [
            (age * fw + ph_x).sin() * cfg.flutter_strength * age_ramp,
            (age * fw * 1.3 + ph_y).sin() * cfg.flutter_strength * 0.35 * age_ramp,
            (age * fw * 0.9 + ph_z).cos() * cfg.flutter_strength * age_ramp,
        ];
        pos = add(pos, flip_y(flt_ymm));
    }

    let mut s_start = tf.scale_start;
    let mut s_end = tf.scale_end;
    if cfg.random_scale_enabled {
        if cfg.random_scale_sync_xyz {
            let ds = (hash01(id, cfg.seed, 30u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_start_scale_range;
            let de = (if cfg.random_scale_sync_se { ds } else { 0.0 })
                + (hash01(id, cfg.seed, 33u32.wrapping_add(salt_base)) - 0.5)
                    * cfg.random_end_scale_range;
            for k in 0..3 {
                s_start[k] += ds;
                s_end[k] += de;
            }
        } else {
            let ds = [
                (hash01(id, cfg.seed, 30u32.wrapping_add(salt_base)) - 0.5)
                    * cfg.random_start_scale_range,
                (hash01(id, cfg.seed, 31u32.wrapping_add(salt_base)) - 0.5)
                    * cfg.random_start_scale_range,
                (hash01(id, cfg.seed, 32u32.wrapping_add(salt_base)) - 0.5)
                    * cfg.random_start_scale_range,
            ];
            let de = [
                (if cfg.random_scale_sync_se { ds[0] } else { 0.0 })
                    + (hash01(id, cfg.seed, 33u32.wrapping_add(salt_base)) - 0.5)
                        * cfg.random_end_scale_range,
                (if cfg.random_scale_sync_se { ds[1] } else { 0.0 })
                    + (hash01(id, cfg.seed, 34u32.wrapping_add(salt_base)) - 0.5)
                        * cfg.random_end_scale_range,
                (if cfg.random_scale_sync_se { ds[2] } else { 0.0 })
                    + (hash01(id, cfg.seed, 35u32.wrapping_add(salt_base)) - 0.5)
                        * cfg.random_end_scale_range,
            ];
            for k in 0..3 {
                s_start[k] += ds[k];
                s_end[k] += de[k];
            }
        }
    } else if cfg.size_random > 1e-4 {
        let size_rand = 1.0
            + (hash01(id, cfg.seed, 30u32.wrapping_add(salt_base)) * 2.0 - 1.0)
                * cfg.size_random.clamp(0.0, 0.9);
        for k in 0..3 {
            s_start[k] *= size_rand;
            s_end[k] *= size_rand;
        }
    }
    let s_cur = lerp3(s_start, s_end, life_t);
    let scale = [
        (cfg.size_base * s_cur[0].max(0.01)).max(0.5),
        (cfg.size_base * s_cur[1].max(0.01)).max(0.5),
        (cfg.size_base * s_cur[2].max(0.01)).max(0.5),
    ];

    let op_curve;
    if cfg.opacity_map_enabled {
        let power = 1.0 + cfg.opacity_map_ease.clamp(0.0, 1.0) * 4.0;
        if life_t < 0.5 {
            let t_ease = 1.0 - (1.0 - life_t * 2.0).max(0.0).powf(power);
            op_curve = tf.op_start + (tf.op_mid - tf.op_start) * t_ease;
        } else {
            let t_ease = ((life_t - 0.5) * 2.0).max(0.0).powf(power);
            op_curve = tf.op_mid + (tf.op_end - tf.op_mid) * t_ease;
        }
    } else {
        let base_op = tf.op_start + (tf.op_end - tf.op_start) * life_t;
        let fade_in = if cfg.fade_in_frac > 1e-4 {
            (life_t / cfg.fade_in_frac).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let fade_out = if cfg.fade_out_frac > 1e-4 {
            ((1.0 - life_t) / cfg.fade_out_frac).clamp(0.0, 1.0)
        } else {
            1.0
        };
        op_curve = (base_op * fade_in * fade_out).clamp(0.0, 1.0);
    }
    let mut op_curve = op_curve.clamp(0.0, 1.0);
    if cfg.random_opacity_enabled {
        let min_o = cfg.random_opacity_min.min(cfg.random_opacity_max);
        let max_o = cfg.random_opacity_min.max(cfg.random_opacity_max);
        op_curve *= min_o + (max_o - min_o) * hash01(id, cfg.seed, 43u32.wrapping_add(salt_base));
    }
    let twinkle = 1.0 - cfg.twinkle_strength * (0.5 - 0.5 * (age * 9.0 + ph_x * 3.0).sin());

    let mut col = [
        cfg.color_start[0] + (cfg.color_end[0] - cfg.color_start[0]) * life_t,
        cfg.color_start[1] + (cfg.color_end[1] - cfg.color_start[1]) * life_t,
        cfg.color_start[2] + (cfg.color_end[2] - cfg.color_start[2]) * life_t,
        cfg.color_start[3] + (cfg.color_end[3] - cfg.color_start[3]) * life_t,
    ];
    if cfg.use_source_color {
        col[0] *= src_color[0];
        col[1] *= src_color[1];
        col[2] *= src_color[2];
        col[3] *= src_color[3];
    }
    if cfg.hue_variation > 1e-4 || cfg.random_sat_range > 1e-4 || cfg.random_lum_range > 1e-4 {
        let h_shift = if cfg.hue_variation > 1e-4 {
            (hash01(id, cfg.seed, 40u32.wrapping_add(salt_base)) * 2.0 - 1.0) * cfg.hue_variation
        } else {
            0.0
        };
        let s_shift = if cfg.random_sat_range > 1e-4 {
            (hash01(id, cfg.seed, 41u32.wrapping_add(salt_base)) * 2.0 - 1.0) * cfg.random_sat_range
        } else {
            0.0
        };
        let l_shift = if cfg.random_lum_range > 1e-4 {
            (hash01(id, cfg.seed, 42u32.wrapping_add(salt_base)) * 2.0 - 1.0) * cfg.random_lum_range
        } else {
            0.0
        };
        let shifted = hsl_adjust([col[0], col[1], col[2]], h_shift, s_shift, l_shift);
        col[0] = shifted[0];
        col[1] = shifted[1];
        col[2] = shifted[2];
    }
    col[3] = (col[3] * op_curve * twinkle).clamp(0.0, 1.0);
    if col[3] <= 0.002 {
        return None;
    }

    let r_start_off = [
        if cfg.random_rot_enabled[0] > 0.5 {
            (hash01(id, cfg.seed, 53u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_start_rot_range_deg[0]
                * DEG2RAD
        } else {
            0.0
        },
        if cfg.random_rot_enabled[1] > 0.5 {
            (hash01(id, cfg.seed, 54u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_start_rot_range_deg[1]
                * DEG2RAD
        } else {
            0.0
        },
        if cfg.random_rot_enabled[2] > 0.5 {
            (hash01(id, cfg.seed, 55u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_start_rot_range_deg[2]
                * DEG2RAD
        } else {
            0.0
        },
    ];
    let r_end_off = [
        if cfg.random_rot_enabled[0] > 0.5 {
            (if cfg.random_rot_sync_se[0] > 0.5 {
                r_start_off[0]
            } else {
                0.0
            }) + (hash01(id, cfg.seed, 56u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_end_rot_range_deg[0]
                * DEG2RAD
        } else {
            0.0
        },
        if cfg.random_rot_enabled[1] > 0.5 {
            (if cfg.random_rot_sync_se[1] > 0.5 {
                r_start_off[1]
            } else {
                0.0
            }) + (hash01(id, cfg.seed, 57u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_end_rot_range_deg[1]
                * DEG2RAD
        } else {
            0.0
        },
        if cfg.random_rot_enabled[2] > 0.5 {
            (if cfg.random_rot_sync_se[2] > 0.5 {
                r_start_off[2]
            } else {
                0.0
            }) + (hash01(id, cfg.seed, 58u32.wrapping_add(salt_base)) - 0.5)
                * cfg.random_end_rot_range_deg[2]
                * DEG2RAD
        } else {
            0.0
        },
    ];
    let mut r_curve = lerp3(
        add(tf.rot_start, r_start_off),
        add(tf.rot_end, r_end_off),
        life_t,
    );
    if cfg.rotation_speed_deg.abs() > 1e-4 {
        let spin_rad = cfg.rotation_speed_deg * DEG2RAD;
        r_curve[0] +=
            (hash01(id, cfg.seed, 50u32.wrapping_add(salt_base)) * 2.0 - 1.0) * spin_rad * age
                + ph_x;
        r_curve[1] +=
            (hash01(id, cfg.seed, 51u32.wrapping_add(salt_base)) * 2.0 - 1.0) * spin_rad * age
                + ph_y;
        r_curve[2] +=
            (hash01(id, cfg.seed, 52u32.wrapping_add(salt_base)) * 2.0 - 1.0) * spin_rad * age
                + ph_z;
    }
    let rot = [-r_curve[0], r_curve[1], -r_curve[2]];
    Some(Particle {
        pos,
        vel,
        rot,
        scale,
        color: col,
    })
}

// ── Source texture / spawn points / geometry ───────────────────────────────

fn is_plane_like(draws: &[Draw]) -> bool {
    let Some(base) = draws.first() else {
        return true;
    };
    let mut extent = 0.0f32;
    for v in base.mesh.iter() {
        for k in 0..3 {
            extent = extent.max(v[k].abs());
        }
    }
    extent <= 2.0
}

fn source_dims(draws: &[Draw]) -> (f32, f32) {
    for d in draws {
        if let Some(tex) = d.texture.as_ref() {
            return (tex.width().max(1) as f32, tex.height().max(1) as f32);
        }
    }
    (100.0, 100.0)
}

fn spawn_points(draws: &[Draw]) -> Vec<SpawnPoint> {
    let Some(tex) = draws.iter().find_map(|d| d.texture.as_ref()) else {
        return Vec::new();
    };
    let tex_w = tex.width().max(1) as i32;
    let tex_h = tex.height().max(1) as i32;
    let (grid_w, grid_h) = if tex_w >= tex_h {
        let gw = (tex_w / 4).clamp(16, 128);
        let gh = ((gw as f32 * tex_h as f32 / tex_w as f32).round() as i32).clamp(16, 128);
        (gw, gh)
    } else {
        let gh = (tex_h / 4).clamp(16, 128);
        let gw = ((gh as f32 * tex_w as f32 / tex_h as f32).round() as i32).clamp(16, 128);
        (gw, gh)
    };
    let mut candidates = Vec::new();
    for y in 0..grid_h {
        for x in 0..grid_w {
            let uv = [
                (x as f32 + 0.5) / grid_w as f32,
                (y as f32 + 0.5) / grid_h as f32,
            ];
            let px_x = ((uv[0] * tex_w as f32) as u32).min(tex.width() - 1);
            let px_y = ((uv[1] * tex_h as f32) as u32).min(tex.height() - 1);
            let px = tex.get_pixel(px_x, px_y);
            let a_byte = px[3];
            if a_byte < 26 {
                continue;
            }
            let a = a_byte as f32 / 255.0;
            let r = ((px[0] as f32 / 255.0) / a).clamp(0.0, 1.0);
            let g = ((px[1] as f32 / 255.0) / a).clamp(0.0, 1.0);
            let b = ((px[2] as f32 / 255.0) / a).clamp(0.0, 1.0);
            candidates.push(SpawnPoint {
                uv,
                color: [r, g, b, a],
            });
        }
    }
    if candidates.len() > 4096 {
        let step = candidates.len() as f64 / 4096.0;
        (0..4096)
            .map(|i| {
                let idx = ((i as f64 * step) as usize).min(candidates.len() - 1);
                SpawnPoint {
                    uv: candidates[idx].uv,
                    color: candidates[idx].color,
                }
            })
            .collect()
    } else {
        candidates
    }
}

fn emitter_for(base: &Draw, plane_like: bool, tex_w: f32, tex_h: f32) -> Emitter {
    let pos = [base.params[0][0], base.params[0][1], base.params[0][2]];
    let rot = [base.params[2][0], base.params[2][1], base.params[2][2]];
    let scale = if plane_like {
        [
            base.params[1][0] / tex_w.max(1.0),
            base.params[1][1] / tex_h.max(1.0),
            base.params[1][2],
        ]
    } else {
        [1.0, 1.0, 1.0]
    };
    Emitter { rot, scale, pos }
}

fn mask_image(shape: usize) -> Arc<RgbaImage> {
    const N: usize = 64;
    let mut data = vec![255u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let u = (x as f32 + 0.5) / N as f32;
            let v = (y as f32 + 0.5) / N as f32;
            let p = [u * 2.0 - 1.0, v * 2.0 - 1.0];
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            let aa = (2.0 / N as f32).max(0.02);
            let smoothstep = |e0: f32, e1: f32, v: f32| {
                let t = ((v - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            };
            let alpha = match shape {
                0 => {
                    let s = (1.0 - r).clamp(0.0, 1.0);
                    s * s * 0.985
                }
                1 => 1.0 - smoothstep(1.0 - aa, 1.0, r),
                2 => {
                    let core = (1.0 - r * 1.15).clamp(0.0, 1.0).powf(2.5);
                    let ray_x = (-p[1].abs() * 9.0).exp() * (1.0 - p[0].abs()).clamp(0.0, 1.0);
                    let ray_y = (-p[0].abs() * 9.0).exp() * (1.0 - p[1].abs()).clamp(0.0, 1.0);
                    let diag = (1.0 - r * 1.4).clamp(0.0, 1.0).powf(2.0) * 0.45;
                    core.max(ray_x + ray_y).max(diag).clamp(0.0, 1.0) * 0.985
                }
                3 => {
                    let q = [p[0] * 1.25, p[1]];
                    let rad = ((q[0]) * (q[0]) + (q[1] + 0.05) * (q[1] + 0.05)).sqrt();
                    let notch = ((-q[1] - 0.52) - q[0].abs() * 0.55).max(0.0);
                    let d = rad + notch * 0.85 - 0.78;
                    (1.0 - smoothstep(-aa, aa, d)) * 0.96
                }
                4 => {
                    let d = ((p[0] * 2.2) * (p[0] * 2.2) + (p[1] * 0.85) * (p[1] * 0.85)).sqrt();
                    let s = (1.0 - d).clamp(0.0, 1.0);
                    s * s * 0.985
                }
                _ => {
                    let ring_d = (r - 0.72).abs();
                    (1.0 - smoothstep(0.10, 0.16 + aa, ring_d)) * 0.985
                }
            };
            let i = (y * N + x) * 4;
            data[i + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    Arc::new(RgbaImage::from_raw(N as u32, N as u32, data).unwrap())
}

static MASKS: LazyLock<[Arc<RgbaImage>; 6]> = LazyLock::new(|| std::array::from_fn(mask_image));

#[derive(Clone, Copy, Debug)]
struct UnitVertex {
    pos: V3,
    normal: V3,
    uv: [f32; 2],
}

fn quad_vertices() -> [UnitVertex; 6] {
    let p = |x, y, u, v| UnitVertex {
        pos: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [u, v],
    };
    let a = p(-0.5, -0.5, 0.0, 1.0);
    let b = p(0.5, -0.5, 1.0, 1.0);
    let c = p(-0.5, 0.5, 0.0, 0.0);
    let d = p(0.5, 0.5, 1.0, 0.0);
    [a, b, c, b, d, c]
}

fn cube_vertices() -> [UnitVertex; 36] {
    let mut out = Vec::with_capacity(36);
    let mut add_quad = |v0: V3, v1: V3, v2: V3, v3: V3, n: V3| {
        let uv = [
            ([0.0, 0.0], v0),
            ([1.0, 0.0], v1),
            ([0.0, 1.0], v2),
            ([1.0, 0.0], v1),
            ([1.0, 1.0], v3),
            ([0.0, 1.0], v2),
        ];
        for (u, p) in uv {
            out.push(UnitVertex {
                pos: p,
                normal: n,
                uv: u,
            });
        }
    };
    add_quad(
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [0.5, 0.5, -0.5],
        [0.0, 0.0, -1.0],
    );
    add_quad(
        [0.5, -0.5, 0.5],
        [-0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
        [0.0, 0.0, 1.0],
    );
    add_quad(
        [0.5, -0.5, -0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, -0.5],
        [0.5, 0.5, 0.5],
        [1.0, 0.0, 0.0],
    );
    add_quad(
        [-0.5, -0.5, 0.5],
        [-0.5, -0.5, -0.5],
        [-0.5, 0.5, 0.5],
        [-0.5, 0.5, -0.5],
        [-1.0, 0.0, 0.0],
    );
    add_quad(
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.0, -1.0, 0.0],
    );
    add_quad(
        [-0.5, 0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, 0.5],
        [0.5, 0.5, 0.5],
        [0.0, 1.0, 0.0],
    );
    out.try_into().unwrap()
}

fn diamond_vertices() -> [UnitVertex; 24] {
    let mut out = Vec::with_capacity(24);
    let top = [0.0, -0.55, 0.0];
    let bot = [0.0, 0.55, 0.0];
    let ring = [
        [0.5, 0.0, 0.0],
        [0.0, 0.0, 0.5],
        [-0.5, 0.0, 0.0],
        [0.0, 0.0, -0.5],
    ];
    let mut add_tri = |a: V3, b: V3, c: V3, uva: [f32; 2], uvb: [f32; 2], uvc: [f32; 2]| {
        let mut n = normalize(cross(sub(b, a), sub(c, a)));
        let centroid = mul(add(add(a, b), c), 1.0 / 3.0);
        if dot(n, centroid) < 0.0 {
            n = mul(n, -1.0);
        }
        out.push(UnitVertex {
            pos: a,
            normal: n,
            uv: uva,
        });
        out.push(UnitVertex {
            pos: b,
            normal: n,
            uv: uvb,
        });
        out.push(UnitVertex {
            pos: c,
            normal: n,
            uv: uvc,
        });
    };
    for i in 0..4 {
        let a = ring[i];
        let b = ring[(i + 1) & 3];
        add_tri(top, b, a, [0.5, 0.0], [1.0, 0.5], [0.0, 0.5]);
        add_tri(bot, a, b, [0.5, 1.0], [0.0, 0.5], [1.0, 0.5]);
    }
    out.try_into().unwrap()
}

fn shape_vertex_count(shape: i32) -> usize {
    match shape {
        8 => 36,
        9 => 24,
        _ => 6,
    }
}

struct Basis {
    ax: V3,
    ay: V3,
    az: V3,
}

impl Basis {
    fn apply(&self, p: V3) -> V3 {
        add(
            add(mul(self.ax, p[0]), mul(self.ay, p[1])),
            mul(self.az, p[2]),
        )
    }
}

const CAM_RIGHT: V3 = [1.0, 0.0, 0.0];
const CAM_UP: V3 = [0.0, 1.0, 0.0];
const CAM_DOWN: V3 = [0.0, -1.0, 0.0];
const CAM_FWD: V3 = [0.0, 0.0, 1.0];

fn billboard_basis(rot_z: f32) -> Basis {
    let (s, c) = rot_z.sin_cos();
    Basis {
        ax: add(mul(CAM_RIGHT, c), mul(CAM_UP, s)),
        ay: add(mul(CAM_RIGHT, -s), mul(CAM_UP, c)),
        az: CAM_FWD,
    }
}

fn billboard_y_basis(pos: V3, cam_pos: V3) -> Basis {
    let mut to_cam = [cam_pos[0] - pos[0], 0.0, cam_pos[2] - pos[2]];
    if dot(to_cam, to_cam) <= 1e-6 {
        to_cam = [0.0, 0.0, 1.0];
    }
    let az = normalize(to_cam);
    let ay = [0.0, 1.0, 0.0];
    let mut ax = cross(ay, az);
    if dot(ax, ax) <= 1e-6 {
        ax = [1.0, 0.0, 0.0];
    } else {
        ax = normalize(ax);
    }
    let az = normalize(cross(ax, ay));
    Basis { ax, ay, az }
}

fn velocity_basis(pos: V3, vel: V3, cam_pos: V3, stretch_scale: f32) -> Basis {
    let speed = dot(vel, vel).sqrt();
    let view_dir = normalize(sub(cam_pos, pos));
    let axis_up = if speed > 1e-3 {
        mul(vel, 1.0 / speed)
    } else {
        CAM_UP
    };
    let side = cross(axis_up, view_dir);
    let side = if dot(side, side) < 1e-6 {
        CAM_RIGHT
    } else {
        normalize(side)
    };
    let fwd = normalize(cross(side, axis_up));
    let stretch = 1.0 + (speed * 0.0025 * stretch_scale.max(0.0)).clamp(0.0, 12.0);
    Basis {
        ax: side,
        ay: mul(axis_up, stretch),
        az: fwd,
    }
}

fn velocity_2d_basis(vel: V3, rot_z: f32, stretch_scale: f32) -> Basis {
    let vx = dot(vel, CAM_RIGHT);
    let vy = dot(vel, CAM_DOWN);
    let mag2 = (vx * vx + vy * vy).sqrt();
    let dx = if mag2 > 1e-3 { vx / mag2 } else { 0.0 };
    let dy = if mag2 > 1e-3 { vy / mag2 } else { 1.0 };
    let ax0 = normalize(sub(mul(CAM_RIGHT, dy), mul(CAM_DOWN, dx)));
    let ay0 = normalize(add(mul(CAM_RIGHT, dx), mul(CAM_DOWN, dy)));
    let (s, c) = rot_z.sin_cos();
    let ax = normalize(add(mul(ax0, c), mul(ay0, s)));
    let ay = normalize(add(mul(ax0, -s), mul(ay0, c)));
    let stretch = 1.0 + (mag2 * 0.0025 * stretch_scale.max(0.0)).clamp(0.0, 12.0);
    Basis {
        ax,
        ay: mul(ay, stretch),
        az: CAM_FWD,
    }
}

fn free_basis_for_plane(emitter: &Emitter) -> Basis {
    Basis {
        ax: emitter.vector([1.0, 0.0, 0.0]),
        ay: emitter.vector([0.0, 1.0, 0.0]),
        az: emitter.vector([0.0, 0.0, 1.0]),
    }
}

fn free_basis_for_item(rot: V3) -> Basis {
    Basis {
        ax: rotate_euler([1.0, 0.0, 0.0], rot),
        ay: rotate_euler([0.0, 1.0, 0.0], rot),
        az: rotate_euler([0.0, 0.0, 1.0], rot),
    }
}

fn vertex_color(color: V4) -> [f32; 4] {
    [
        color[0].clamp(0.0, 1.0),
        color[1].clamp(0.0, 1.0),
        color[2].clamp(0.0, 1.0),
        color[3].clamp(0.0, 1.0),
    ]
}

fn push_vertex(
    mesh: &mut Vec<[f32; 10]>,
    uv: &mut Vec<[f32; 2]>,
    pos: V3,
    normal: V3,
    uv_coord: [f32; 2],
    color: V4,
) {
    let n = normalize(normal);
    let c = vertex_color(color);
    mesh.push([
        pos[0], pos[1], pos[2], n[0], n[1], n[2], c[0], c[1], c[2], c[3],
    ]);
    uv.push(uv_coord);
}

#[allow(clippy::too_many_arguments)]
fn transform_particle_vertex(
    mode: i32,
    particle: &Particle,
    emitter: &Emitter,
    item_rot: V3,
    cam_pos: V3,
    plane_like: bool,
    velocity_stretch: f32,
    local: V3,
    local_normal: V3,
) -> (V3, V3) {
    let (basis, rotated_local, rotated_normal) = match mode {
        0 => {
            let b = billboard_basis(particle.rot[2]);
            (b, local, local_normal)
        }
        3 => {
            let b = billboard_y_basis(particle.pos, cam_pos);
            let r = [particle.rot[0], 0.0, particle.rot[2]];
            (b, rotate_euler(local, r), rotate_euler(local_normal, r))
        }
        1 => {
            let b = velocity_basis(particle.pos, particle.vel, cam_pos, velocity_stretch);
            (b, local, local_normal)
        }
        4 => {
            let b = velocity_2d_basis(particle.vel, particle.rot[2], velocity_stretch);
            (b, local, local_normal)
        }
        _ => {
            let rotated = rotate_euler(local, particle.rot);
            let rotated_normal = rotate_euler(local_normal, particle.rot);
            if plane_like {
                (free_basis_for_plane(emitter), rotated, rotated_normal)
            } else {
                (free_basis_for_item(item_rot), rotated, rotated_normal)
            }
        }
    };
    let offset = basis.apply(rotated_local);
    let normal = basis.apply(rotated_normal);
    (offset, normal)
}

fn particles(
    draws: &mut Vec<Draw>,
    effect: &Value,
    local: u64,
    duration: u64,
    fps: f32,
) -> Result<(), String> {
    if draws.is_empty() {
        return Ok(());
    }
    let cfg = configure(effect, local, duration, fps);
    let base_draws = draws.len();
    let plane_like = is_plane_like(draws);
    let (tex_w, tex_h) = source_dims(draws);
    let base_verts: usize = draws.iter().map(|d| d.mesh.len()).sum();
    let count = cfg.count.max(1) as usize;

    let particle_draws = if cfg.shape_mode == 6 {
        draws.iter().filter(|d| !d.mesh.is_empty()).count().max(1)
    } else {
        1
    };
    let particle_verts_per_particle = if cfg.shape_mode == 6 {
        base_verts
    } else {
        shape_vertex_count(cfg.shape_mode)
    };
    let particle_verts = count
        .checked_mul(particle_verts_per_particle)
        .ok_or_else(|| "3D scene exceeds the draw budget".to_string())?;
    let out_draws = particle_draws + usize::from(cfg.show_original) * base_draws;
    let out_verts = particle_verts + usize::from(cfg.show_original) * base_verts;
    budget(out_draws, out_verts)?;

    let base = &draws[0];
    let emitter = emitter_for(base, plane_like, tex_w, tex_h);
    let spawns = if cfg.emitter_shape == 6 {
        spawn_points(draws)
    } else {
        Vec::new()
    };
    let mut particles = Vec::with_capacity(count);
    for id in 0..count {
        if let Some(p) = eval_particle(id, &cfg, &emitter, tex_w, tex_h, &spawns) {
            particles.push(p);
        }
    }

    let mut out = Vec::with_capacity(out_draws);
    if cfg.show_original {
        out.extend(draws.iter().cloned());
    }
    let cam_pos = [0.0, 0.0, base.params[0][3].max(1.0)];
    let item_rot = [base.params[2][0], base.params[2][1], base.params[2][2]];
    let item_scale = [base.params[1][0], base.params[1][1], base.params[1][2]];
    let unlit = (1.0 - cfg.lighting_influence.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let emission = [
        cfg.color_start[0].clamp(0.0, 1.0),
        cfg.color_start[1].clamp(0.0, 1.0),
        cfg.color_start[2].clamp(0.0, 1.0),
        cfg.emissive_intensity.max(0.0),
    ];
    let additive = cfg.blend_mode == 1;
    let no_shadow = !cfg.cast_shadow;

    if cfg.shape_mode == 6 {
        for (di, base) in draws.iter().enumerate() {
            if base.mesh.is_empty() {
                continue;
            }
            let mut mesh = Vec::with_capacity(particles.len() * base.mesh.len());
            let mut uv = Vec::with_capacity(particles.len() * base.mesh.len());
            let draw_plane = plane_like;
            let aspect = if draw_plane {
                base.texture
                    .as_ref()
                    .map(|t| t.height() as f32 / t.width().max(1) as f32)
                    .unwrap_or(1.0)
            } else {
                1.0
            };
            for p in particles.iter() {
                for (vi, v) in base.mesh.iter().enumerate() {
                    let local_pos = if draw_plane {
                        [
                            v[0] * p.scale[0],
                            v[1] * p.scale[1] * aspect,
                            v[2] * p.scale[2],
                        ]
                    } else {
                        [
                            v[0] * item_scale[0] * p.scale[0] / 100.0,
                            v[1] * item_scale[1] * p.scale[1] / 100.0,
                            v[2] * item_scale[2] * p.scale[2] / 100.0,
                        ]
                    };
                    let local_n = [v[3], v[4], v[5]];
                    let (offset, normal) = transform_particle_vertex(
                        cfg.orientation_mode,
                        p,
                        &emitter,
                        item_rot,
                        cam_pos,
                        draw_plane,
                        cfg.velocity_stretch,
                        local_pos,
                        local_n,
                    );
                    let world = add(p.pos, offset);
                    let uv_coord = base
                        .uv
                        .get(vi)
                        .copied()
                        .unwrap_or_else(|| quad_uv_from_mesh(v));
                    push_vertex(&mut mesh, &mut uv, world, normal, uv_coord, p.color);
                }
            }
            if mesh.iter().flatten().any(|v| !v.is_finite()) {
                return Err("Invalid particle transform".into());
            }
            let mut d = base.clone();
            d.mesh = Arc::new(mesh);
            d.uv = if base.texture.is_some() {
                Arc::new(uv)
            } else {
                Arc::new(Vec::new())
            };
            d.params[0] = [0.0, 0.0, 0.0, base.params[0][3]];
            d.params[1] = [1.0, 1.0, 1.0, base.params[1][3]];
            d.params[2] = [0.0, 0.0, 0.0, unlit];
            d.extra.emission = emission;
            d.extra.additive = additive;
            d.extra.no_shadow = no_shadow;
            let _ = di;
            out.push(d);
        }
    } else {
        let shape = cfg.shape_mode;
        let units: Vec<UnitVertex> = match shape {
            8 => cube_vertices().to_vec(),
            9 => diamond_vertices().to_vec(),
            _ => quad_vertices().to_vec(),
        };
        let texture = if (0..=5).contains(&shape) {
            Some(MASKS[shape as usize].clone())
        } else {
            None
        };
        let mut mesh = Vec::with_capacity(particles.len() * units.len());
        let mut uv = Vec::with_capacity(particles.len() * units.len());
        for p in particles.iter() {
            for u in &units {
                let local_pos = [
                    u.pos[0] * p.scale[0],
                    u.pos[1] * p.scale[1],
                    u.pos[2] * p.scale[2],
                ];
                let (offset, normal) = transform_particle_vertex(
                    cfg.orientation_mode,
                    p,
                    &emitter,
                    item_rot,
                    cam_pos,
                    plane_like,
                    cfg.velocity_stretch,
                    local_pos,
                    u.normal,
                );
                let world = add(p.pos, offset);
                push_vertex(&mut mesh, &mut uv, world, normal, u.uv, p.color);
            }
        }
        if mesh.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Invalid particle transform".into());
        }
        let mut d = base.clone();
        d.mesh = Arc::new(mesh);
        d.uv = if texture.is_some() {
            Arc::new(uv)
        } else {
            Arc::new(Vec::new())
        };
        d.texture = texture;
        d.material[0] = 0.0;
        d.material[1] = 0.6;
        d.params[0] = [0.0, 0.0, 0.0, base.params[0][3]];
        d.params[1] = [1.0, 1.0, 1.0, base.params[1][3]];
        d.params[2] = [0.0, 0.0, 0.0, unlit];
        d.extra.emission = emission;
        d.extra.additive = additive;
        d.extra.no_shadow = no_shadow;
        out.push(d);
    }
    *draws = out;
    Ok(())
}

fn quad_uv_from_mesh(v: &[f32; 10]) -> [f32; 2] {
    [v[0] + 0.5, 0.5 - v[1]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn quad_mesh() -> Arc<Vec<[f32; 10]>> {
        let p = |x: f32, y: f32| [x, y, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        Arc::new(vec![
            p(-0.5, -0.5),
            p(0.5, -0.5),
            p(-0.5, 0.5),
            p(0.5, -0.5),
            p(0.5, 0.5),
            p(-0.5, 0.5),
        ])
    }

    fn base_draw(texture: Option<Arc<RgbaImage>>) -> Draw {
        let mesh = quad_mesh();
        let uv = Arc::new(
            mesh.iter()
                .map(|v| [v[0] + 0.5, 0.5 - v[1]])
                .collect::<Vec<_>>(),
        );
        Draw {
            mesh,
            uv,
            texture,
            material: [0.0, 0.5, 1.0, 0.5],
            params: [
                [10.0, 20.0, 30.0, 1000.0],
                [200.0, 100.0, 1.0, 0.9],
                [0.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
                [640.0, 480.0, 0.0, 0.0],
            ],
            ..Default::default()
        }
    }

    fn positions(draws: &[Draw]) -> Vec<[f32; 3]> {
        draws
            .iter()
            .map(|d| [d.params[0][0], d.params[0][1], d.params[0][2]])
            .collect()
    }

    #[test]
    fn random_placement_distributions_and_animation() {
        let effect = json!({
            "$type": "D3DRandomPlacementVideoEffect",
            "Count": {"AnimationType": 1, "Values": [{"Value": 2.0}, {"Value": 6.0}]},
            "Distribution": 0,
            "RangeX": 100.0, "RangeY": 50.0, "RangeZ": 25.0,
            "MinScale": 50.0, "MaxScale": 150.0,
            "RandomRotationX": 180.0, "RandomRotationZ": 90.0,
            "RandomMoveSpeed": 40.0, "RandomRotSpeed": 30.0,
            "Seed": 7, "IncludeOriginal": false,
        });
        let mut a = vec![base_draw(None)];
        apply(
            &mut a,
            "D3DRandomPlacementVideoEffect",
            &effect,
            0,
            10,
            30.0,
        )
        .unwrap();
        assert_eq!(a.len(), 2);
        let mut b = vec![base_draw(None)];
        apply(
            &mut b,
            "D3DRandomPlacementVideoEffect",
            &effect,
            0,
            10,
            30.0,
        )
        .unwrap();
        assert_eq!(positions(&a), positions(&b));
        let mut c = vec![base_draw(None)];
        apply(
            &mut c,
            "D3DRandomPlacementVideoEffect",
            &effect,
            10,
            10,
            30.0,
        )
        .unwrap();
        assert_eq!(c.len(), 6);
        assert_ne!(positions(&a), positions(&c));
        for d in &c {
            let [x, y, z] = [
                d.params[0][0] - 10.0,
                d.params[0][1] - 20.0,
                d.params[0][2] - 30.0,
            ];
            assert!(x.abs() <= 140.0 && y.abs() <= 80.0 && z.abs() <= 50.0);
            assert!(d.params[1][0] >= 200.0 * 0.5 - 1e-3 && d.params[1][0] <= 200.0 * 1.5 + 1e-3);
        }

        for dist in 1..=3 {
            let eff = json!({"Count": 20, "Distribution": dist, "RangeX": 60.0,
                "RangeY": 30.0, "RangeZ": 40.0, "IncludeOriginal": false, "Seed": 11});
            let mut d = vec![base_draw(None)];
            apply(&mut d, "D3DRandomPlacementVideoEffect", &eff, 0, 10, 30.0).unwrap();
            assert_eq!(d.len(), 20);
            for draw in &d {
                let [x, y, z] = [
                    draw.params[0][0] - 10.0,
                    draw.params[0][1] - 20.0,
                    draw.params[0][2] - 30.0,
                ];
                assert!(x.is_finite() && y.is_finite() && z.is_finite());
                assert!(x.abs() <= 70.0 && y.abs() <= 31.0 && z.abs() <= 47.0);
            }
        }

        let mut keep = vec![base_draw(None)];
        let eff = json!({"Count": 3, "IncludeOriginal": true, "Seed": 2});
        apply(
            &mut keep,
            "D3DRandomPlacementVideoEffect",
            &eff,
            0,
            10,
            30.0,
        )
        .unwrap();
        assert_eq!(keep.len(), 4);
        assert_eq!(keep[0].params[0], [10.0, 20.0, 30.0, 1000.0]);
    }

    #[test]
    fn kind_names_accept_assembly_suffix_and_unknown_is_noop() {
        let mut d = vec![base_draw(None)];
        let eff = json!({"Count": 2, "IncludeOriginal": false});
        apply(
            &mut d,
            "Iyahon_D3D11Renderer_Core.D3DEffect.Effects.D3DRandomPlacementVideoEffect, Iyahon_D3D11Renderer_Core",
            &eff,
            0,
            10,
            30.0,
        )
        .unwrap();
        assert_eq!(d.len(), 2);
        let before = d.len();
        apply(&mut d, "SomeOtherEffect", &eff, 0, 10, 30.0).unwrap();
        assert_eq!(d.len(), before);
    }

    #[test]
    fn random_placement_budget_is_checked_before_expansion() {
        let base = base_draw(None);
        let mut draws = vec![base; 30];
        let before = draws.len();
        let eff = json!({"Count": 200, "IncludeOriginal": true});
        let err = apply(
            &mut draws,
            "D3DRandomPlacementVideoEffect",
            &eff,
            0,
            10,
            30.0,
        )
        .unwrap_err();
        assert!(err.contains("budget"));
        assert_eq!(draws.len(), before);
    }

    #[test]
    fn particle_presets_seek_and_show_original() {
        let base = base_draw(None);
        let eff = json!({"$type": "ParticleD3DVideoEffect", "Preset": 1,
            "ParticleCount": 12, "Seed": 3});
        let mut a = vec![base.clone()];
        apply(&mut a, "ParticleD3DVideoEffect", &eff, 0, 60, 30.0).unwrap();
        assert_eq!(a.len(), 1);
        assert!(!a[0].mesh.is_empty());
        assert!(a[0].mesh.len() <= 12 * 6);
        assert!(a[0].texture.is_some());
        assert_eq!(a[0].mesh.len(), a[0].uv.len());
        let mut b = vec![base.clone()];
        apply(&mut b, "ParticleD3DVideoEffect", &eff, 0, 60, 30.0).unwrap();
        assert_eq!(a[0].mesh.as_ref(), b[0].mesh.as_ref());

        let mut later = vec![base.clone()];
        apply(&mut later, "ParticleD3DVideoEffect", &eff, 15, 60, 30.0).unwrap();
        assert_ne!(a[0].mesh.as_ref(), later[0].mesh.as_ref());

        let mut original = vec![base.clone()];
        let show = json!({"Preset": 0, "ParticleCount": 4, "ShowOriginal": true,
            "ShapeMode": 0, "ParticleSize": 10.0, "FixedTrajectory": false,
            "FadeIn": 0.0, "FadeOut": 0.0});
        apply(&mut original, "ParticleD3DVideoEffect", &show, 0, 60, 30.0).unwrap();
        assert_eq!(original.len(), 2);
        assert_eq!(original[0].mesh.as_ref(), base.mesh.as_ref());
        assert!(!original[1].mesh.is_empty());
    }

    #[test]
    fn particle_shapes_orientations_and_animated_count() {
        for shape in 0..=9 {
            for orient in 0..=4 {
                let eff = json!({"Preset": 0, "ParticleCount": 2, "ShapeMode": shape,
                    "OrientationMode": orient, "ParticleSize": 8.0,
                    "FixedTrajectory": false, "VelocityStretch": 2.0});
                let mut d = vec![base_draw(None)];
                apply(&mut d, "ParticleD3DVideoEffect", &eff, 5, 30, 30.0).unwrap();
                assert_eq!(d.len(), 1);
                assert!(d[0].mesh.iter().flatten().all(|v| v.is_finite()));
                let expected = shape_vertex_count(shape);
                assert!(d[0].mesh.len() <= 2 * expected);
                if shape <= 5 {
                    assert!(d[0].texture.is_some());
                    assert_eq!(d[0].mesh.len(), d[0].uv.len());
                } else if shape >= 7 {
                    assert!(d[0].texture.is_none());
                }
            }
        }

        let anim = json!({"Preset": 0, "ShapeMode": 0, "ParticleSize": 10.0,
            "FixedTrajectory": false, "Prewarm": true,
            "ParticleCount": {"AnimationType": 1, "Values": [{"Value": 1.0}, {"Value": 8.0}]}});
        let mut one = vec![base_draw(None)];
        apply(&mut one, "ParticleD3DVideoEffect", &anim, 0, 10, 30.0).unwrap();
        let mut many = vec![base_draw(None)];
        apply(&mut many, "ParticleD3DVideoEffect", &anim, 10, 10, 30.0).unwrap();
        assert!(many[0].mesh.len() > one[0].mesh.len());
    }

    #[test]
    fn particle_source_texture_model_and_source_alpha() {
        let mut model = base_draw(Some(Arc::new(RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([255, 0, 0, 255]),
        ))));
        model.mesh = Arc::new(vec![
            [-10.0, -10.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            [10.0, -10.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            [0.0, 10.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        ]);
        model.uv = Arc::new(vec![[0.0, 1.0], [1.0, 1.0], [0.5, 0.0]]);
        model.params[1] = [0.01, 0.01, 0.01, 1.0];
        let eff = json!({"Preset": 0, "ParticleCount": 3, "ShapeMode": 6,
            "ParticleSize": 100.0, "FixedTrajectory": false});
        let mut d = vec![model.clone()];
        apply(&mut d, "ParticleD3DVideoEffect", &eff, 10, 60, 30.0).unwrap();
        assert_eq!(d.len(), 1);
        assert!(d[0].mesh.len() <= 3 * 3);
        assert_eq!(d[0].mesh.len(), d[0].uv.len());

        let dissolve = json!({"Preset": 10, "ParticleCount": 10, "Seed": 1});
        let mut p = vec![model];
        apply(&mut p, "ParticleD3DVideoEffect", &dissolve, 10, 60, 30.0).unwrap();
        assert_eq!(p.len(), 1);
        assert!(
            p[0].mesh
                .iter()
                .any(|v| v[6] > 0.9 && v[7] < 0.1 && v[8] < 0.1)
        );
    }

    #[test]
    fn particle_budget_is_checked_before_expansion() {
        let mut base = base_draw(None);
        base.mesh = Arc::new(vec![[0.0; 10]; 100]);
        base.uv = Arc::new(Vec::new());
        let mut draws = vec![base];
        let eff = json!({"Preset": 0, "ParticleCount": 50000, "ShapeMode": 6,
            "FixedTrajectory": false});
        let err = apply(&mut draws, "ParticleD3DVideoEffect", &eff, 0, 60, 30.0).unwrap_err();
        assert!(err.contains("budget"));
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].mesh.len(), 100);
    }
}
