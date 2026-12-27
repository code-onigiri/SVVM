use crate::document::{Project, TransformProperty::{self, *}};
use svvm_core::animation::{InterpolationMode, Keyframe};
use mlua::{ChunkMode, HookTriggers, Lua, StdLib, Table, Value};
use serde_json::{Value as Json, json};
use std::{cell::Cell, fs, io::Read, path::Path};

const CHANNELS: [(&str, TransformProperty, f32); 6] = [
    ("x", PositionX, 1.), ("y", PositionY, 1.), ("zoom", Scale, 100.),
    ("alpha", Opacity, 100.), ("rz", Rotation, 1.), ("z", PositionZ, 1.),
];

struct Script {
    source: String,
    tracks: Vec<(String, f64, f64, f64)>,
    checks: Vec<(String, bool, bool)>, // name, checked, numeric Lua value
}

fn load(path: &Path) -> Result<(String, bool), String> {
    let mut bytes = Vec::new();
    fs::File::open(path).and_then(|f| f.take(1_048_577).read_to_end(&mut bytes)).map_err(|e| e.to_string())?;
    if bytes.len() > 1_048_576 { return Err("script exceeds 1 MiB".into()); }
    let legacy = match super::extension(path).as_str() {
        "anm" => true, "anm2" => false, _ => return Err("expected .anm or .anm2".into()),
    };
    let encoding = if legacy { encoding_rs::SHIFT_JIS } else { encoding_rs::UTF_8 };
    let source = encoding.decode_without_bom_handling_and_without_replacement(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .ok_or("invalid script encoding")?.into_owned();
    Ok((source, legacy))
}

// Offsets into the decoded source, so CP932 names and CRLF don't skew the cuts.
struct Section<'a> {
    name: &'a str,
    header: usize,
    body: usize,
}

fn sections(source: &str) -> Result<Vec<Section<'_>>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut sections = Vec::new();
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        if let Some(name) = line.strip_prefix('@').map(str::trim) {
            if name.is_empty() || !seen.insert(name) { return Err("empty or duplicate script section".into()); }
            sections.push(Section { name, header: offset, body: offset + line.len() });
        }
        offset += line.len();
    }
    Ok(sections)
}

fn parse(source: String, legacy: bool) -> Result<Script, String> {
    let mut tracks = Vec::new();
    let mut checks = Vec::new();
    for line in source.lines().map(str::trim) {
        let (kind, decl) = if let Some(decl) = line.strip_prefix("--track") {
            ("track", decl)
        } else if let Some(decl) = line.strip_prefix("--check") {
            ("check", decl)
        } else { continue };
        let (id, settings) = decl.split_once(':').ok_or("invalid parameter declaration")?;
        let named = !legacy && id.starts_with('@');
        let key = if named {
            id.strip_prefix('@').filter(|v| !v.is_empty() && v.chars().all(|c| c.is_alphanumeric() || c == '_')).ok_or("invalid parameter name")?.to_owned()
        } else {
            let index = id.parse::<usize>().map_err(|_| "invalid parameter index")?;
            if index > 15 { return Err("parameter index exceeds 15".into()); }
            format!("{kind}{index}")
        };
        if tracks.iter().any(|(k,_,_,_)| k == &key) || checks.iter().any(|(k,_,_)| k == &key) {
            return Err(format!("duplicate parameter {key}"));
        }
        if kind == "check" {
            if checks.len() == 16 { return Err("excess checks".into()); }
            // ExEdit2 --check@name with 0/1 is numeric; --check0 is always boolean.
            let (value, numeric) = match settings.split_once(',').map(|(_, v)| v.trim()) {
                Some("0") => (false, named),
                Some("1") => (true, named),
                Some("false") if named => (false, false),
                Some("true") if named => (true, false),
                _ => return Err(format!("invalid default for {key}")),
            };
            checks.push((key, value, numeric));
            continue;
        }
        if tracks.len() == 16 { return Err("excess tracks".into()); }
        let mut values = settings.split(',').skip(1);
        let mut next = || values.next().and_then(|n| n.trim().parse::<f64>().ok()).filter(|n| n.is_finite()).ok_or("invalid track value");
        let (min, max, value) = (next()?, next()?, next()?);
        if !(min..=max).contains(&value) { return Err(format!("invalid default for {key}")); }
        tracks.push((key, min, max, value));
    }
    Ok(Script { source, tracks, checks })
}

pub(crate) fn inspect(input: &Path) -> Result<Json, String> {
    let (mut source, legacy) = load(input)?;
    let entries = sections(&source)?;
    let mut info = json!({
        "format":super::extension(input), "sections":entries.iter().map(|s| s.name).collect::<Vec<_>>(),
        "channels":["x","y","z","zoom","alpha","rz"], "execution":"not run"
    });
    // List even sections using unsupported APIs; only shared declarations belong at the top level.
    if let Some(first) = entries.first() { source.truncate(first.header); }
    let script = parse(source, legacy)?;
    info["tracks"] = script.tracks.iter().map(|(name,min,max,value)| json!({"name":name,"min":min,"max":max,"default":value})).collect();
    info["checks"] = script.checks.iter().map(|(name,value,numeric)| json!({"name":name,"default":value,"numeric":numeric})).collect();
    Ok(info)
}

fn select(mut source: String, legacy: bool, params: &Json) -> Result<Script, String> {
    let params = params.as_object().ok_or("expected JSON object")?;
    let entries = sections(&source)?;
    if let Some(value) = params.get("$section") {
        let name = value.as_str().ok_or("expected a string for $section")?;
        let i = entries.iter().position(|s| s.name == name).ok_or_else(|| format!("unknown script section {name}"))?;
        let skip = entries[0].header..entries[i].body;
        if let Some(next) = entries.get(i + 1) { source.truncate(next.header); }
        source.replace_range(skip, "");
    } else if !entries.is_empty() {
        return Err("select a script with $section".into());
    }
    let mut script = parse(source, legacy)?;
    for (name, value) in params {
        if name == "$section" { continue; }
        if let Some((_, current, _)) = script.checks.iter_mut().find(|(k,_,_)| k == name) {
            *current = value.as_bool().ok_or_else(|| format!("expected a boolean for {name}"))?;
            continue;
        }
        let (_, lo, hi, current) = script.tracks.iter_mut().find(|(k,_,_,_)| k == name).ok_or_else(|| format!("unknown parameter {name}"))?;
        *current = value.as_f64().filter(|v| (*lo..=*hi).contains(v)).ok_or_else(|| format!("invalid value for {name}"))?;
    }
    Ok(script)
}

pub(crate) fn apply(project: &mut Project, id: u64, path: &Path, params: &Json) -> Result<(), String> {
    let (source, legacy) = load(path)?;
    let script = select(source, legacy, params)?;
    bake(project, id, script).map_err(|e| format!("AviUtl Lua: {e}"))
}

fn bake(project: &mut Project, id: u64, script: Script) -> mlua::Result<()> {
    let error = mlua::Error::runtime;
    let clip = project.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id).ok_or_else(|| error("clip not found"))?;
    if clip.preview_locked || !clip.supports_property(PositionX) || !(1..=100_000).contains(&clip.duration_frames) {
        return Err(error("locked, unsupported or oversized clip"));
    }
    let dt = project.frame_rate_den as f64 / project.frame_rate_num as f64;
    let lua = Lua::new_with(StdLib::MATH, mlua::LuaOptions::default())?;
    lua.set_memory_limit(32 * 1024 * 1024)?;
    let remaining = Cell::new(50_000u32);
    lua.set_hook(HookTriggers::new().every_nth_instruction(1000), move |_, _| {
        remaining.set(remaining.get().saturating_sub(1));
        if remaining.get() == 0 { Err(mlua::Error::runtime("instruction limit exceeded")) } else { Ok(mlua::VmState::Continue) }
    })?;
    let env = lua.create_table()?;
    let math: Table = lua.globals().get("math")?;
    for name in ["sin", "cos", "tan", "abs", "min", "max", "floor", "ceil", "sqrt", "pi", "rad", "deg", "pow"] {
        env.set(name, math.get::<Value>(name)?)?;
    }
    env.set("math", math)?;
    let inputs = lua.create_table()?;
    inputs.set("totalframe", clip.duration_frames)?;
    inputs.set("totaltime", clip.duration_frames as f64 * dt)?;
    inputs.set("framerate", 1. / dt)?;
    inputs.set("screen_w", project.width)?;
    inputs.set("screen_h", project.height)?;
    for (name, _, _, value) in script.tracks { inputs.set(name.as_str(), value)?; env.set(name, value)?; }
    for (name, checked, numeric) in script.checks {
        let value = if numeric { Value::Integer(checked as _) } else { Value::Boolean(checked) };
        inputs.set(name.as_str(), value.clone())?;
        env.set(name, value)?;
    }
    let meta = lua.create_table()?;
    meta.set("__index", inputs.clone())?;
    let body = lua.load(&script.source).set_mode(ChunkMode::Text).set_environment(env.clone()).into_function()?;
    let mut keys: [Vec<Keyframe>; 6] = std::array::from_fn(|_| Vec::new());
    for offset in 0..clip.duration_frames {
        let frame = clip.start_frame + offset;
        let obj = lua.create_table()?;
        obj.set_metatable(Some(meta.clone()))?;
        inputs.set("time", offset as f64 * dt)?;
        inputs.set("frame", offset)?;
        for (name, channel, factor) in CHANNELS { inputs.set(name, clip.value_at(channel, frame) / factor)?; }
        inputs.set("rot", clip.value_at(Rotation, frame))?;
        env.set("obj", obj.clone())?;
        body.call::<()>(())?;
        for pair in obj.pairs::<String, Value>() {
            let (name, raw) = pair?;
            let name = if name == "rot" { "rz" } else { name.as_str() };
            let index = CHANNELS.iter().position(|(n,_,_)| *n == name).ok_or_else(|| error("unsupported obj field"))?;
            let (_, channel, factor) = CHANNELS[index];
            let value = match raw { Value::Integer(v) => v as f32, Value::Number(v) => v as f32, _ => return Err(error("expected numeric transform")) } * factor;
            if !clip.supports_property(channel) || !clip.property_range(channel).contains(&value) { return Err(error("transform out of range")); }
            let out = &mut keys[index];
            if out.last().is_some_and(|k| k.frame == frame) { return Err(error("conflicting rotation assignments")); }
            for missing in clip.start_frame + out.len() as u64..frame {
                out.push(Keyframe { frame: missing, value: clip.value_at(channel, missing), interpolation: InterpolationMode::Step });
            }
            out.push(Keyframe { frame, value, interpolation: InterpolationMode::Step });
        }
    }
    if keys.iter().all(Vec::is_empty) { return Err(error("script produced no supported transforms")); }
    for ((_, channel, _), mut out) in CHANNELS.into_iter().zip(keys) {
        if out.is_empty() { continue; }
        for frame in clip.start_frame + out.len() as u64..clip.start_frame + clip.duration_frames {
            out.push(Keyframe { frame, value: clip.value_at(channel, frame), interpolation: InterpolationMode::Step });
        }
        *clip.keyframes_mut(channel) = out;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_section_and_check_types() {
        let mut project = Project::sample();
        project.tracks[0].clips = vec![crate::document::clip(12345, "text", 90, 4, crate::document::ClipKind::Text)];
        let legacy = "local base=4\r\n@横\r\n--check0:反転,1\r\nobj.x=obj.check0 and -base or base\r\n@縦\r\n--check0:反転,0\r\nobj.y=base";
        let modern = "--track@step:幅,0,20,5\n@他\n--check@flip:反転,false\nos.execute('false')\n@縦\n--check@flip:反転,true\n--check@extra:加算,1\nobj.y=(flip and -step or step)+extra\n@末尾\nobj.y=99";
        for (code, old, params, channel, expected) in [
            (legacy, true, json!({"$section":"横","check0":false}), PositionX, 4.),
            (modern, false, json!({"$section":"縦","step":10}), PositionY, -9.),
            (modern, false, json!({"$section":"縦","flip":false,"extra":false}), PositionY, 5.),
        ] {
            bake(&mut project, 12345, select(code.into(), old, &params).unwrap()).unwrap();
            assert_eq!(project.tracks[0].clips[0].value_at(channel, 90), expected);
        }
        for params in [json!({}), json!({"$section":1}), json!({"$section":"無"}), json!({"$section":"縦","flip":0})] {
            assert!(select(modern.into(), false, &params).is_err());
        }
        assert!(sections("@a\n@a\n").is_err());
        assert!(sections("@ \r\n").is_err());
        assert!(parse("--track@a:A,0,1,0\n--check@a:A,false".into(), false).is_err());
    }

    #[test]
    fn sandbox_and_absolute_frames() {
        let mut project = Project::sample();
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        let clip = crate::document::clip(12345, "text", 90, 4, crate::document::ClipKind::Text);
        project.tracks[0].clips = vec![clip];
        let mut run = |code: &str| bake(&mut project, 12345, Script { source: code.into(), tracks: vec![("track0".into(),0.,100.,30.)], checks: vec![] });
        assert!(run("os.execute('false')").is_err());
        assert!(run("obj.effect('blur')").is_err());
        assert!(run("while true do end").unwrap_err().to_string().contains("instruction limit"));
        run("obj.x=obj.track0*obj.time; if obj.frame==1 then obj.alpha=.5 end").unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.value_at(PositionX, 93), 3.);
        assert_eq!(clip.value_at(Opacity, 91), 50.);
        assert_eq!(clip.value_at(Opacity, 92), 100.);
        assert!(clip.scale_keyframes.is_empty());
    }
}
