use std::{collections::BTreeSet, fs, ops::Range, path::Path};

// Only replace the value bytes. Do not decode or serialize unrelated plugin payloads.
fn scan(input: &Path, source: &str, target: Option<u64>) -> Result<(serde_json::Value, Option<Range<usize>>), String> {
    let mut scenes = Vec::new();
    let mut objects = Vec::new();
    let mut dependencies = BTreeSet::new();
    let mut sections = BTreeSet::new();
    let mut selected = None;
    let mut section = "";
    let mut object = None;
    let mut effect = None;
    let mut subtitle = None;
    let mut offset = 0;
    for raw in source.split_inclusive('\n').chain(std::iter::once("[]")) {
        let line = raw.trim_end_matches(['\n','\r']).trim_start_matches('\u{feff}');
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let (Some(id), Some("テキスト"), Some((text, range))) = (object, effect, subtitle.take()) {
                objects.push(serde_json::json!({"id":id,"section":section,"text":super::alias::unescape(text)?}));
                if target == Some(id) && selected.replace(range).is_some() { return Err("ambiguous subtitle".into()); }
            }
            if !sections.insert(name) { return Err(format!("duplicate AUP2 section [{name}]")); }
            section = name;
            effect = None;
            object = name.strip_suffix(".0").and_then(|s| s.parse::<u64>().ok()).and_then(|n| n.checked_add(1));
        } else if let Some((key, value)) = line.split_once('=') {
            match key {
                "effect.name" if effect.replace(value).is_some() => return Err("duplicate effect.name".into()),
                "テキスト" if object.is_some() => {
                    let start = offset + key.len() + 1;
                    if subtitle.replace((value, start..start + value.len())).is_some() { return Err("duplicate subtitle".into()); }
                }
                "ファイル" => { dependencies.insert(value); }
                "name" if section.starts_with("scene.") => scenes.push(serde_json::json!({"section":section,"name":value})),
                _ => (),
            }
        }
        offset += raw.len();
    }
    if !sections.contains("project") || !sections.contains("scene.0") { return Err("missing AUP2 project or root scene".into()); }
    if let Some(id) = target {
        if id == 0 || !sections.contains((id - 1).to_string().as_str()) { return Err("unknown AUP2 object".into()); }
        return Ok((serde_json::Value::Null, selected));
    }
    let issues = match super::decode_sections(input, source, true, true) {
        Ok((_, issues)) => issues,
        Err(e) => vec![e],
    };
    Ok((serde_json::json!({"format":"aup2","objects":objects,"scenes":scenes,"dependencies":dependencies,"unsupported":issues}), None))
}

pub(crate) fn aup2(input: &Path, output: &Path, id: u64, text: &str) -> Result<(), String> {
    let mut source = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let range = scan(input, &source, Some(id))?.1.ok_or("object has no text source")?;
    source.replace_range(range, &super::alias::escape(text));
    super::publish(output, source.as_bytes())
}

pub(crate) fn inspect(input: &Path) -> Result<serde_json::Value, String> {
    let source = fs::read_to_string(input).map_err(|e| e.to_string())?;
    Ok(scan(input, &source, None)?.0)
}
