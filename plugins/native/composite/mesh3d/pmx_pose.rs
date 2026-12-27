use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::collections::HashMap;

const MAX_TIMELINE_RAW: usize = 4 << 20;
const MAX_TIMELINE_GZ: usize = 4 << 20;
const MAX_TIMELINE_JSON: usize = 8 << 20;
const MAX_TIMELINE_BASE: usize = 65_536;
const MAX_TIMELINE_KEYS: usize = 200_000;
const MAX_TIMELINE_PER_BONE: usize = 100_000;
const MAX_TRACK_ENTRIES: usize = 4_096;
const MAX_TRACK_JSON: usize = 256 << 10;

pub(super) struct Timeline {
    base: Vec<(usize, [f32; 3], [f32; 4])>,
    keyed: Vec<(usize, Vec<(f32, [f32; 3], [f32; 4])>)>,
    has_any: bool,
}

impl Timeline {
    pub(super) fn has_any_pose(&self) -> bool {
        self.has_any
    }

    pub(super) fn bytes(&self) -> usize {
        self.base.len() * std::mem::size_of::<(usize, [f32; 3], [f32; 4])>()
            + self.keyed.len() * std::mem::size_of::<(usize, Vec<(f32, [f32; 3], [f32; 4])>)>()
            + self
                .keyed
                .iter()
                .map(|(_, keys)| keys.len() * std::mem::size_of::<(f32, [f32; 3], [f32; 4])>())
                .sum::<usize>()
    }

    pub(super) fn evaluate(&self, frame: f32, delta_t: &mut [[f32; 3]], delta_q: &mut [[f32; 4]]) {
        let count = delta_t.len();
        for &(bone, pos, rot) in &self.base {
            if bone < count {
                delta_t[bone] = pos;
                delta_q[bone] = rot;
            }
        }
        for (bone, keys) in &self.keyed {
            let bone = *bone;
            if bone >= count || keys.is_empty() {
                continue;
            }
            let first = &keys[0];
            let last = keys.last().unwrap();
            let (pos, rot) = if frame <= first.0 {
                (first.1, first.2)
            } else if frame >= last.0 {
                (last.1, last.2)
            } else {
                let next = keys.partition_point(|k| k.0 <= frame);
                let a = &keys[next - 1];
                let b = &keys[next];
                let span = (b.0 - a.0).max(1e-5);
                let t = ((frame - a.0) / span).clamp(0.0, 1.0);
                let pos = [
                    a.1[0] + (b.1[0] - a.1[0]) * t,
                    a.1[1] + (b.1[1] - a.1[1]) * t,
                    a.1[2] + (b.1[2] - a.1[2]) * t,
                ];
                (pos, slerp(a.2, b.2, t))
            };
            delta_t[bone] = pos;
            delta_q[bone] = rot;
        }
    }
}

pub(super) fn flag(shape: &Value, key: &str, default: bool) -> bool {
    let Some(value) = shape.get(key) else {
        return default;
    };
    match value {
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|v| v != 0.0),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" | "" => false,
            _ => default,
        },
        _ => default,
    }
}

fn entry_flag(entry: &Value, key: &str, default: bool) -> bool {
    entry.get(key).map_or(default, |value| match value {
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|v| v != 0.0),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" | "" => false,
            _ => default,
        },
        _ => default,
    })
}

/// Visits a bounded list stored either as a JSON array or as a JSON string.
pub(super) fn for_each_entry(shape: &Value, key: &str, mut visit: impl FnMut(&Value)) {
    let Some(raw) = shape.get(key) else {
        return;
    };
    match raw {
        Value::Array(entries) => {
            for entry in entries.iter().take(MAX_TRACK_ENTRIES) {
                visit(entry);
            }
        }
        Value::String(text) if text.len() <= MAX_TRACK_JSON => {
            if let Ok(parsed) = serde_json::from_str::<Value>(text) {
                if let Some(entries) = parsed.as_array() {
                    for entry in entries.iter().take(MAX_TRACK_ENTRIES) {
                        visit(entry);
                    }
                }
            }
        }
        _ => {}
    }
}

pub(super) fn bone_tracks_present(shape: &Value) -> bool {
    let mut present = false;
    for_each_entry(shape, "BoneTracks", |entry| {
        if present {
            return;
        }
        let Some(name) = entry.get("BoneName").and_then(Value::as_str) else {
            return;
        };
        if !name.is_empty() && entry_flag(entry, "IsEnabled", true) {
            present = true;
        }
    });
    present
}

pub(super) fn shape_keys_present(shape: &Value) -> bool {
    let mut present = false;
    for_each_entry(shape, "ShapeKeys", |entry| {
        if present {
            return;
        }
        let Some(name) = entry.get("KeyName").and_then(Value::as_str) else {
            return;
        };
        if !name.is_empty() && entry_flag(entry, "IsEnabled", true) {
            present = true;
        }
    });
    present
}

pub(super) fn eval_bone_tracks(
    shape: &Value,
    local: u64,
    duration: u64,
    resolve: &mut impl FnMut(&str) -> Option<usize>,
    delta_t: &mut [[f32; 3]],
    delta_q: &mut [[f32; 4]],
) {
    let duration = duration.max(1);
    let count = delta_t.len();
    for_each_entry(shape, "BoneTracks", |entry| {
        if !entry_flag(entry, "IsEnabled", true) {
            return;
        }
        let Some(name) = entry.get("BoneName").and_then(Value::as_str) else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let value = |key: &str| super::super::primitive::value(entry, key, 0.0, local, duration);
        let pos = [value("PosX"), value("PosY"), value("PosZ")];
        let rot_deg = [value("RotX"), value("RotY"), value("RotZ")];
        let pos_sq = pos[0] * pos[0] + pos[1] * pos[1] + pos[2] * pos[2];
        let rot = euler_to_quat([
            rot_deg[0].to_radians(),
            rot_deg[1].to_radians(),
            rot_deg[2].to_radians(),
        ]);
        let has_pos = pos_sq > 1e-10;
        let has_rot = rot[3].abs() < 0.999999;
        if !has_pos && !has_rot {
            return;
        }
        let Some(bone) = resolve(name) else {
            return;
        };
        if bone >= count {
            return;
        }
        if has_pos {
            let t = &mut delta_t[bone];
            t[0] += pos[0];
            t[1] += pos[1];
            t[2] += pos[2];
        }
        if has_rot {
            delta_q[bone] = normalize_quat(quat_mul(delta_q[bone], rot));
        }
    });
}

pub(crate) fn decode(raw: &str) -> Option<Value> {
    unpack(raw, "IPK1:")
}
pub(crate) fn unpack(raw: &str, prefix: &str) -> Option<Value> {
    use std::io::Read;
    let encoded = raw.trim().strip_prefix(prefix)?;
    if encoded.len() > MAX_TIMELINE_RAW {
        return None;
    }
    let cleaned;
    let text = if encoded.bytes().any(|c| c.is_ascii_whitespace()) {
        cleaned = encoded
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect::<String>();
        &cleaned
    } else {
        encoded
    };
    let gz = STANDARD.decode(text).ok()?;
    if gz.len() > MAX_TIMELINE_GZ {
        return None;
    }
    let mut json = Vec::new();
    flate2::read::GzDecoder::new(gz.as_slice())
        .take(MAX_TIMELINE_JSON as u64 + 1)
        .read_to_end(&mut json)
        .ok()?;
    if json.len() > MAX_TIMELINE_JSON {
        return None;
    }
    serde_json::from_slice(&json).ok()
}

pub(crate) fn encode(data: &Value) -> Option<String> {
    pack(data, "IPK1:")
}
pub(crate) fn pack(data: &Value, prefix: &str) -> Option<String> {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    let raw = serde_json::to_vec(data).ok()?;
    if raw.len() > MAX_TIMELINE_JSON {
        return None;
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&raw).ok()?;
    let encoded = STANDARD.encode(encoder.finish().ok()?);
    (encoded.len() <= MAX_TIMELINE_RAW).then(|| format!("{prefix}{encoded}"))
}

pub(crate) fn sample_key(raw: &str, name: &str, frame: u64) -> Option<Value> {
    let mut pos = [[0.; 3]];
    let mut rot = [[0., 0., 0., 1.]];
    if !raw.is_empty() {
        let timeline = parse_timeline(raw, |n| (n == name).then_some(0))?;
        timeline.evaluate(frame as f32, &mut pos, &mut rot);
    }
    Some(serde_json::json!({"n":name,"p":pos[0],"r":rot[0]}))
}

pub(crate) fn components(entry: &Value) -> Option<[f32; 6]> {
    let (_, [x, y, z], rotation) = read_entry(entry)?;
    let [rx, ry, rz] = quat_to_euler(rotation).map(f32::to_degrees);
    Some([x, y, z, rx, ry, rz])
}

pub(crate) fn set_components(entry: &mut Value, values: [f32; 6]) {
    entry["p"] = serde_json::json!(&values[..3]);
    entry["r"] = serde_json::json!(euler_to_quat(
        [values[3], values[4], values[5]].map(f32::to_radians)
    ));
}

fn read_entry(value: &Value) -> Option<(String, [f32; 3], [f32; 4])> {
    let name = value.get("n")?.as_str()?;
    if name.is_empty() {
        return None;
    }
    let read_f32 = |value: Option<&Value>| -> f32 {
        match value {
            Some(Value::Number(number)) => number
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| v as f32)
                .unwrap_or(0.0),
            Some(Value::String(text)) => text
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .unwrap_or(0.0),
            _ => 0.0,
        }
    };
    let array = |key: &str| value.get(key).and_then(Value::as_array);
    let p = array("p");
    let pos = [
        read_f32(p.and_then(|p| p.first())),
        read_f32(p.and_then(|p| p.get(1))),
        read_f32(p.and_then(|p| p.get(2))),
    ];
    let r = array("r");
    let mut raw = [0.0, 0.0, 0.0, 1.0];
    if let Some(r) = r {
        if r.len() >= 4 {
            for (k, slot) in raw.iter_mut().enumerate() {
                *slot = read_f32(r.get(k));
            }
        }
    }
    let len_sq = raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2] + raw[3] * raw[3];
    let rot = if len_sq > 1e-8 && len_sq.is_finite() {
        normalize_quat(raw)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    };
    Some((name.to_string(), pos, rot))
}

pub(super) fn parse_timeline(
    raw: &str,
    resolve: impl Fn(&str) -> Option<usize>,
) -> Option<Timeline> {
    let value = decode(raw)?;
    let object = value.as_object()?;
    let mut has_any = false;
    let mut base_map: HashMap<usize, ([f32; 3], [f32; 4])> = HashMap::new();
    if let Some(entries) = object.get("b").and_then(Value::as_array) {
        if entries.len() > MAX_TIMELINE_BASE {
            return None;
        }
        for entry in entries {
            if let Some((name, pos, rot)) = read_entry(entry) {
                has_any = true;
                if let Some(bone) = resolve(&name) {
                    base_map.insert(bone, (pos, rot));
                }
            }
        }
    }
    let mut keyed_map: HashMap<usize, HashMap<i64, ([f32; 3], [f32; 4])>> = HashMap::new();
    let mut total_keys = 0usize;
    if let Some(keyframes) = object.get("k").and_then(Value::as_array) {
        if keyframes.len() > MAX_TIMELINE_KEYS {
            return None;
        }
        for keyframe in keyframes {
            let Some(frame) = keyframe
                .get("f")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.round() as i64)
            else {
                continue;
            };
            let Some(entries) = keyframe.get("b").and_then(Value::as_array) else {
                continue;
            };
            if entries.len() > MAX_TRACK_ENTRIES {
                return None;
            }
            if !entries.is_empty() {
                has_any = true;
            }
            for entry in entries {
                let Some((name, pos, rot)) = read_entry(entry) else {
                    continue;
                };
                let Some(bone) = resolve(&name) else {
                    continue;
                };
                total_keys += 1;
                if total_keys > MAX_TIMELINE_KEYS {
                    return None;
                }
                let keys = keyed_map.entry(bone).or_default();
                if keys.len() >= MAX_TIMELINE_PER_BONE && !keys.contains_key(&frame) {
                    return None;
                }
                keys.insert(frame, (pos, rot));
            }
        }
    }
    let mut base: Vec<(usize, [f32; 3], [f32; 4])> = base_map
        .into_iter()
        .map(|(bone, (pos, rot))| (bone, pos, rot))
        .collect();
    base.sort_by_key(|entry| entry.0);
    let mut keyed: Vec<(usize, Vec<(f32, [f32; 3], [f32; 4])>)> = keyed_map
        .into_iter()
        .map(|(bone, keys)| {
            let mut keys: Vec<(f32, [f32; 3], [f32; 4])> = keys
                .into_iter()
                .map(|(frame, (pos, rot))| (frame as f32, pos, rot))
                .collect();
            keys.sort_by(|a, b| a.0.total_cmp(&b.0));
            (bone, keys)
        })
        .collect();
    keyed.sort_by_key(|entry| entry.0);
    Some(Timeline {
        base,
        keyed,
        has_any,
    })
}

// ---------------------------------------------------------------------------
// Auto blink (matches AutoLipSyncAndBlinkEvaluator)
// ---------------------------------------------------------------------------

pub(super) fn auto_blink(scene_frame: u64, fps: f32, interval: f32, seed: u32) -> f32 {
    let safe_fps = if fps.is_finite() {
        fps.clamp(1.0, 240.0)
    } else {
        30.0
    };
    let base_int = if interval.is_finite() {
        interval.clamp(1.0, 12.0)
    } else {
        3.5
    };
    let t = scene_frame as f64 / safe_fps as f64;
    let mut cycle_start = 0.0f64;
    for index in 0..50_000u32 {
        let h = hash_cycle(index, seed);
        let jitter = 0.65f32 + (h & 0xFFFF) as f32 / 65535.0 * 0.70;
        let gap = (base_int * jitter) as f64;
        let blink_start = cycle_start + gap;
        let double_blink = ((h >> 16) & 0xFF) < 38;
        let w = single_blink(t - blink_start);
        if w > 0.0 {
            return w as f32;
        }
        let mut next_cycle_start = blink_start + 0.21;
        if double_blink {
            let second_start = blink_start + 0.26;
            let w2 = single_blink(t - second_start);
            if w2 > 0.0 {
                return w2 as f32;
            }
            next_cycle_start = second_start + 0.21;
        }
        if t < next_cycle_start {
            return 0.0;
        }
        cycle_start = next_cycle_start;
    }
    0.0
}

fn single_blink(dt: f64) -> f64 {
    const CLOSE: f64 = 0.070;
    const HOLD: f64 = 0.025;
    const OPEN: f64 = 0.110;
    if dt < 0.0 || dt > CLOSE + HOLD + OPEN {
        return 0.0;
    }
    if dt < CLOSE {
        let u = dt / CLOSE;
        return u * u * (3.0 - 2.0 * u);
    }
    if dt < CLOSE + HOLD {
        return 1.0;
    }
    let v = (1.0 - (dt - CLOSE - HOLD) / OPEN).clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

fn hash_cycle(index: u32, seed: u32) -> u32 {
    let mut x = index
        .wrapping_mul(747_796_405)
        .wrapping_add(seed.wrapping_mul(2_891_336_453))
        .wrapping_add(277_803_737);
    let shift = (x >> 28) + 4;
    x = ((x >> shift) ^ x).wrapping_mul(277_803_737);
    (x >> 22) ^ x
}
