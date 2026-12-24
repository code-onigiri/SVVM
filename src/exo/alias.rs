//! AviUtl ExEdit2 UTF-8 aliases. Unlike EXO, frame and layer numbers start at zero.
use super::{Fields, motion, sound, text};
use crate::document::{ClipKind, Project};
use std::{fmt::Write as _, path::Path};

const ALIGN: [&str; 9] = ["左寄せ[上]", "中央揃え[上]", "右寄せ[上]", "左寄せ[中]", "中央揃え[中]", "右寄せ[中]", "左寄せ[下]", "中央揃え[下]", "右寄せ[下]"];
const TEXT_KEYS: &[(&str, &str)] = &[("font", "フォント"), ("color", "文字色"), ("align", "文字揃え"), ("spacing_x", "字間"), ("spacing_y", "行間"), ("text", "テキスト"), ("color2", "影・縁色"), ("type", "文字装飾"), ("autoadjust", "オブジェクトの長さを自動調節"), ("移動座標上に表示する", "移動座標上に表示")];

pub(crate) fn inspect(input: &Path) -> Result<serde_json::Value, String> {
    super::report(input, true)
}

pub(crate) fn import(input: &Path) -> Result<Project, String> {
    let (project, issues) = super::parse(input, true)?;
    if issues.is_empty() { Ok(project) } else { Err(issues.join("\n")) }
}

pub(super) fn timing(fields: &mut Fields) -> Result<(), String> {
    let increment = |raw: &str| raw.parse::<u32>().ok().and_then(|n| n.checked_add(1))
        .ok_or("invalid AviUtl2 layer or frame").map(|n| n.to_string());
    let range = fields.remove("frame").ok_or("missing .object frame")?;
    let (start, end) = range.split_once(',').ok_or("expected .object frame=start,end")?;
    let layer = increment(fields.get("layer").map_or("0", String::as_str))?;
    fields.insert("layer".into(), layer);
    fields.insert("start".into(), increment(start)?);
    fields.insert("end".into(), increment(end)?);
    Ok(())
}

pub(super) fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace("\r\n", "\n").replace(['\r','\n'], "\\n")
}

pub(super) fn unescape(raw: &str) -> Result<String, String> {
    let mut chars = raw.chars();
    let mut decoded = String::with_capacity(raw.len());
    while let Some(c) = chars.next() {
        decoded.push(if c == '\\' {
            match chars.next() {
                Some('n') => '\n', Some('\\') => '\\', _ => return Err("unknown .object text escape".into()),
            }
        } else { c });
    }
    Ok(decoded)
}

pub(super) fn normalize(props: &mut Fields, section: &str, issues: &mut Vec<String>, fps: f64) -> Result<(), String> {
    let mut name = props.remove("effect.name").ok_or_else(|| format!("missing effect.name in [{section}]"))?;
    let unsupported = |key: &str| format!("unsupported AviUtl2 {key} in [{section}]");
    match name.as_str() {
        "テキスト" => {
            for &(key, native) in TEXT_KEYS {
                if let Some(value) = props.remove(native) { props.insert(key.into(), value); }
            }
            if let Some(align) = props.get_mut("align") {
                *align = ALIGN.iter().position(|s| *s == align.as_str()).ok_or_else(|| unsupported("文字揃え"))?.to_string();
            }
            if props.get("type").is_some_and(|v| v == "標準文字") { props.remove("type"); }
            if props.get("文字毎に個別オブジェクト").is_some_and(|v| v == "0") { props.remove("文字毎に個別オブジェクト"); }
            for key in ["サイズ", "spacing_y"] {
                if let Some(value) = props.get_mut(key)
                    && let Some((number, fraction)) = value.split_once('.')
                    && fraction.bytes().all(|b| b == b'0') {
                    *value = number.to_string();
                }
            }
        }
        "標準描画" => {
            for (key, value) in props.iter_mut() {
                match key.as_str() {
                    "X" | "Y" | "Z軸回転" | "拡大率" | "透明度" => {
                        if let Some(pair) = value.strip_suffix(",直線移動,0") { *value = format!("{pair},1"); }
                    }
                    "Group" | "Group2" => (),
                    "合成モード" if value == "通常" => (),
                    "中心X" | "中心Y" | "中心Z" | "X軸回転" | "Y軸回転" | "縦横比" | "Z" if value.parse::<f32>() == Ok(0.) => (),
                    _ => issues.push(unsupported(key)),
                }
            }
            if let Some(rotation) = props.remove("Z軸回転") { props.insert("回転".into(), rotation); }
        }
        "画像ファイル" | "音声ファイル" | "動画ファイル" => {
            if let Some(path) = props.remove("ファイル") { props.insert("file".into(), path); }
            if let Some(position) = props.get_mut("再生位置") {
                let raw = if let Some(pair) = position.strip_suffix(",再生範囲,0") {
                    pair.split_once(',').ok_or_else(|| unsupported("再生範囲"))?.0
                } else { position.as_str() };
                let seconds = raw.parse::<f64>().map_err(|_| unsupported("再生位置"))?;
                if !seconds.is_finite() || seconds < 0. { return Err(unsupported("再生位置")); }
                *position = if name == "動画ファイル" { (seconds * fps + 1.).to_string() } else { seconds.to_string() };
            }
            if props.get("トラック").is_some_and(|v| v != "0") { issues.push(unsupported("トラック")); }
        }
        "音声再生" => name = "標準再生".into(),
        _ => (),
    }
    props.insert("_name".into(), name);
    Ok(())
}

pub(crate) fn export(project: &Project, output: &Path) -> Result<(), String> {
    super::check_project(project)?;
    let mut data = String::new();
    write_objects(project, &mut data, None, 0)?;
    super::publish(output, data.as_bytes())
}

pub(super) fn write_objects(project: &Project, data: &mut String, scene: Option<usize>, mut id: usize) -> Result<usize, String> {
    let fps = project.frame_rate_num as f64 / project.frame_rate_den as f64;
    let single = scene.is_none() && project.tracks.iter().map(|t| t.clips.len()).sum::<usize>() == 1;
    let mut fields = String::new();
    for (layer, track) in project.tracks.iter().enumerate() {
        for c in &track.clips {
            if layer >= super::MAX_LAYERS { return Err("too many .object layers".into()); }
            let section = if single && layer == 0 && c.group_id.is_none() { "Object".to_owned() } else { id.to_string() };
            writeln!(data, "[{section}]").unwrap();
            if section != "Object" { writeln!(data, "layer={layer}").unwrap(); }
            if let Some(scene) = scene { writeln!(data, "scene={scene}").unwrap(); }
            if let Some(group) = c.group_id { writeln!(data, "group={group}").unwrap(); }
            writeln!(data, "frame={},{}\n[{section}.0]", c.start_frame, c.start_frame + c.duration_frames - 1).unwrap();
            if matches!(c.kind, ClipKind::Text) {
                data.push_str("effect.name=テキスト\n");
                fields.clear();
                text::write(c, &mut fields)?;
                for line in fields.lines() {
                    let (key, value) = line.split_once('=').unwrap();
                    if matches!(key, "type" | "color2" | "autoadjust" | "移動座標上に表示する") { continue; }
                    let value = if key == "align" { ALIGN[value.parse::<usize>().unwrap()] } else { value };
                    let native = TEXT_KEYS.iter().find(|(k, _)| *k == key).map_or(key, |(_, n)| *n);
                    writeln!(data, "{native}={value}").unwrap();
                }
                if c.name.contains('\0') { return Err("invalid .object text".into()); }
                writeln!(data, "テキスト={}", escape(&c.name)).unwrap();
            } else {
                let kind = match c.kind { ClipKind::Audio => "音声", ClipKind::Video => "動画", _ => "画像" };
                writeln!(data, "effect.name={kind}ファイル\nファイル={}", c.source.as_deref().unwrap()).unwrap();
                if !matches!(c.kind, ClipKind::Image) {
                    let first = c.source_start_frame as f64 / fps;
                    let last = first + (c.duration_frames - 1) as f64 * c.playback.rate() / fps;
                    writeln!(data, "再生位置={first:.3},{last:.3},再生範囲,0\n再生速度={:.2}\nループ再生={}", c.playback.percent, u8::from(c.playback.looped)).unwrap();
                    if matches!(c.kind, ClipKind::Video) {
                        if !matches!(c.sound.volume, 0. | 100.) || c.sound.pan != 0. { return Err("use separate audio for .object video gain/pan".into()); }
                        writeln!(data, "音声付き={}", u8::from(c.sound.volume != 0.)).unwrap();
                    }
                }
            }
            writeln!(data, "[{section}.1]").unwrap();
            if matches!(c.kind, ClipKind::Audio) {
                data.push_str("effect.name=音声再生\n");
                sound::write(c, data, true, fps)?;
            } else {
                data.push_str("effect.name=標準描画\n");
                fields.clear();
                motion::write(c, &mut fields)?;
                for line in fields.lines() {
                    let (key, value) = line.split_once('=').unwrap();
                    let key = if key == "回転" { "Z軸回転" } else { key };
                    if let Some(pair) = value.strip_suffix(",1").filter(|pair| pair.contains(',')) {
                        writeln!(data, "{key}={pair},直線移動,0").unwrap();
                    } else { writeln!(data, "{key}={value}").unwrap(); }
                }
                data.push_str("合成モード=通常\n");
            }
            id += 1;
        }
    }
    Ok(id)
}
