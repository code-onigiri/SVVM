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

pub(super) fn exchange(input: &Path, output: &Path, id: u64, text: &str, native: bool) -> Result<(), String> {
    let index = id.checked_sub(1).ok_or("invalid object ID")?;
    if !input.symlink_metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("expected a regular AviUtl file".into());
    }
    let input = input.canonicalize().map_err(|e| e.to_string())?;
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
        .canonicalize().map_err(|e| e.to_string())?;
    if input.parent() != Some(parent.as_path()) { return Err("output must be beside the input project".into()); }
    let output = parent.join(output.file_name().ok_or("invalid output path")?);
    let mut bytes = fs::read(&input).map_err(|e| e.to_string())?;
    let source = super::decode(&input, &bytes, native)?;
    if source.contains('\0') || source.lines().any(|line| line.contains('\r')) {
        return Err("invalid AviUtl line".into());
    }
    let sections = super::read_sections(&source, native, false)?;
    drop(source);
    let (Some(_), filters) = sections.objects.get(&index).ok_or("unknown object ID")? else {
        return Err("missing object header".into());
    };
    let (name, key) = if native { ("effect.name", "テキスト") } else { ("_name", "text") };
    let mut selected = None;
    for (&n, props) in filters {
        match props.get(name).map(String::as_str) {
            Some("テキスト") => {
                if selected.replace(n).is_some() || (native && props.contains_key("text"))
                    || props.keys().any(|k| (k != name && k.eq_ignore_ascii_case(name)) || (k != key && k.eq_ignore_ascii_case(key))) {
                    return Err("ambiguous subtitle".into());
                }
                let value = props.get(key).ok_or("missing subtitle")?;
                if native {
                    super::alias::unescape(value)?;
                } else {
                    if value.len() > 4096 { return Err("oversized EXO text field".into()); }
                    super::decode_text(value)?;
                }
            }
            Some("画像ファイル" | "動画ファイル" | "音声ファイル") => return Err("not a unique text source".into()),
            None => return Err(format!("missing {name}")),
            _ => (),
        }
    }
    let filter = selected.ok_or("object has no text source")?;
    drop(sections);
    let section = format!("[{index}.{filter}]");
    let alias = (native && index == 0).then(|| format!("[Object.{filter}]"));
    // Keys and section delimiters are unambiguous in both encodings. Count original
    // bytes, not decoded characters: CP932 has non-round-tripping byte sequences.
    let mut offset = 0;
    let mut active = false;
    for raw in bytes.split_inclusive(|&b| b == b'\n') {
        let line = raw.strip_suffix(b"\n").unwrap_or(raw);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"[") && line.ends_with(b"]") {
            active = line == section.as_bytes() || alias.as_ref().is_some_and(|s| line == s.as_bytes());
        } else if active && let Some(old) = line.strip_prefix(key.as_bytes()).and_then(|s| s.strip_prefix(b"=")) {
            let replacement = if native {
                super::alias::escape(text)
            } else {
                let mut hex = String::with_capacity(4096);
                super::encode_text(&mut hex, text)?;
                hex
            };
            let end = offset + line.len();
            let range = end - old.len()..end;
            bytes.splice(range, replacement.bytes());
            return super::publish(&output, &bytes);
        }
        offset += raw.len();
    }
    Err("missing canonical text field".into())
}

pub(crate) fn inspect(input: &Path) -> Result<serde_json::Value, String> {
    let source = fs::read_to_string(input).map_err(|e| e.to_string())?;
    Ok(scan(input, &source, None)?.0)
}

#[cfg(test)]
mod tests {
    use super::super::{inspect_file, patch_text};
    use std::fs;

    #[test]
    fn patch_exchange_preserves_effects_and_refuses_overwrite() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("caption.exo")).unwrap();
        let input = dir.0.join("title.exo");
        let output = dir.0.join("patched.exo");
        let data = "[exedit]\r\n[6]\r\nstart=1\r\nend=30\r\nlayer=2\r\n[6.0]\r\n_name=テキスト\r\nfont=ＭＳ ゴシック\r\ntext=41000000\r\n[6.1]\n_name=縁取り\nサイズ=3\ntext=extra\n;keep=";
        let mut original = encoding_rs::SHIFT_JIS.encode(data).0.into_owned();
        original.extend_from_slice(&[0xfa, 0x40]);
        fs::write(&input, &original).unwrap();
        let report = inspect_file(&input).unwrap();
        assert_eq!(report["clips"][0]["id"], 7);
        patch_text(&input, &output, 7, "字\n𠮷").unwrap();
        assert_eq!(inspect_file(&output).unwrap()["clips"][0]["text"], "字\n𠮷");
        let pos = original.windows(8).position(|s| s == b"41000000").unwrap();
        let patched = fs::read(&output).unwrap();
        assert_eq!(&patched[..pos], &original[..pos]);
        assert_eq!(&patched[pos + 4096..], &original[pos + 8..]);
        assert!(patch_text(&input, &output, 7, "other").is_err());
        assert_eq!(fs::read(&output).unwrap(), patched);
        assert_eq!(fs::read(&input).unwrap(), original);
    }

    #[test]
    fn patch_exchange_exo_refuses_duplicate_fields_and_utf16_overflow() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("caption.exo")).unwrap();
        let input = dir.0.join("title.exo");
        let output = dir.0.join("patched.exo");
        let data = "[exedit]\n[0]\nstart=1\nend=30\nlayer=1\n[0.0]\n_name=テキスト\ntext=41000000\n";
        fs::write(&input, encoding_rs::SHIFT_JIS.encode(&format!("{data}text=42000000")).0).unwrap();
        assert!(patch_text(&input, &output, 1, "new").is_err());
        fs::write(&input, encoding_rs::SHIFT_JIS.encode(data).0).unwrap();
        assert!(patch_text(&input, &output, 1, &"𠮷".repeat(512)).is_err());
        assert!(!output.exists());
    }

    #[test]
    fn patch_exchange_object_escapes_only_the_confirmed_source() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("caption.object")).unwrap();
        let input = dir.0.join("title.object");
        let output = dir.0.join("patched.object");
        let data = "\u{feff}[Object]\nframe=0,80\n[Object.0]\neffect.name=テキスト\n文字装飾=影付き文字\nテキスト=old\r\n[Object.1]\neffect.name=縁取り\nテキスト=old\n色=abcdef";
        fs::write(&input, data).unwrap();
        assert_eq!(inspect_file(&input).unwrap()["clips"][0]["id"], 1);
        patch_text(&input, &output, 1, "新\\文\r\n[2]=x").unwrap();
        assert_eq!(fs::read_to_string(&output).unwrap(), data.replacen("old", "新\\\\文\\n[2]=x", 1));
        assert!(patch_text(&input, &output, 1, "other").is_err());
    }

    #[test]
    fn patch_exchange_rejects_duplicate_targets_and_unsafe_paths() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("caption.object")).unwrap();
        let input = dir.0.join("title.object");
        let output = dir.0.join("patched.object");
        let data = "[Object]\nframe=0,80\n[Object.0]\neffect.name=テキスト\nテキスト=old\n";
        for extra in ["テキスト=other", "[0.0]\neffect.name=テキスト\nテキスト=other", "[Object.1]\neffect.name=テキスト\nテキスト=other"] {
            fs::write(&input, format!("{data}{extra}")).unwrap();
            assert!(patch_text(&input, &output, 1, "new").is_err());
            assert!(!output.exists());
        }
        fs::write(&input, data).unwrap();
        let sub = dir.0.join("sub");
        fs::create_dir(&sub).unwrap();
        assert!(patch_text(&input, &sub.join("new.object"), 1, "new").is_err());
        assert!(patch_text(&input, &input, 1, "new").is_err());
        assert!(patch_text(&input, &output, 1, "<?bad?>").is_err());
        assert!(patch_text(&input, &output, 0, "new").is_err());
        assert_eq!(fs::read_to_string(input).unwrap(), data);
    }
}
