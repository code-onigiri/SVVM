use serde::de::{DeserializeOwned, IgnoredAny};
use std::{fs, io::Write, path::Path, sync::atomic::{AtomicU64, Ordering}};

const TEXT_ITEM: &str = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Edit a confirmed YMM4 TextItem in the original project JSON, preserving all other data.
pub fn set_text(input: &Path, output: &Path, scene: usize, item: usize, text: &str) -> Result<(), String> {
    let source = input.canonicalize().map_err(|e| format!("resolve input: {e}"))?;
    let input_parent = source.parent().ok_or("input path has no parent")?;
    let output_parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
        .canonicalize().map_err(|e| format!("resolve output directory: {e}"))?;
    if input_parent != output_parent {
        return Err("output must be beside the input project".into());
    }
    if !output.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("ymmp")) {
        return Err("choose a new .ymmp output file".into());
    }
    let doc = fs::read_to_string(source).map_err(|e| format!("read input: {e}"))?;
    let json = doc.strip_prefix('\u{feff}').unwrap_or(&doc);
    // Validate the whole document, including trailing data, without rounding unknown numbers.
    serde_json::from_str::<IgnoredAny>(json).map_err(|e| format!("invalid YMM4 JSON: {e}"))?;
    let [timelines, legacy] = fields(json, ["Timelines", "Timeline"], "project must be an object")?;
    let timeline = if let Some(timelines) = timelines {
        element(timelines, scene, "Timelines must be an array", "scene index out of range")?
    } else {
        let timeline = legacy.ok_or("missing Timelines or Timeline")?;
        if !timeline.starts_with('{') { return Err("Timeline must be an object".into()); }
        if scene != 0 { return Err("legacy Timeline has only scene 0".into()); }
        timeline
    };
    let items_error = "Timeline.Items must be an array";
    let [items] = fields(timeline, ["Items"], items_error)?;
    let item = element(items.ok_or(items_error)?, item, items_error, "item index out of range")?;
    let [kind, field] = fields(item, ["$type", "Text"], "item must be an object")?;
    if kind.and_then(|mut s| take::<String>(&mut s).ok()).as_deref() != Some(TEXT_ITEM) {
        return Err("item is not a confirmed canonical YMM4 TextItem".into());
    }
    let mut suffix = field.ok_or("TextItem has no Text field")?;
    let start = doc.len() - suffix.len();
    if !suffix.starts_with('"') { return Err("TextItem.Text must be a string".into()); }
    take::<String>(&mut suffix)?;
    write_new(output, &doc[..start], text, suffix)
}

// Each slice remains a suffix of the original document. Let serde_json find
// exact token boundaries, even for escaped quotes and nested plugin data.
fn take<T: DeserializeOwned>(input: &mut &str) -> Result<T, String> {
    let mut stream = serde_json::Deserializer::from_str(input).into_iter::<T>();
    let value = stream.next().ok_or("missing JSON value")?.map_err(|e| format!("invalid YMM4 JSON: {e}"))?;
    *input = &input[stream.byte_offset()..];
    Ok(value)
}

fn fields<'a, const N: usize>(object: &'a str, names: [&str; N], error: &str) -> Result<[Option<&'a str>; N], String> {
    let mut input = object.trim_start().strip_prefix('{').ok_or(error)?.trim_start();
    let mut found = [None; N];
    while !input.starts_with('}') {
        let key = take::<String>(&mut input)?;
        input = input.trim_start().strip_prefix(':').ok_or("missing JSON colon")?.trim_start();
        if let Some(i) = names.iter().position(|&name| name == key)
            && found[i].replace(input).is_some()
        {
            return Err(format!("duplicate YMM4 key: {key}"));
        }
        take::<IgnoredAny>(&mut input)?;
        let Some(rest) = input.trim_start().strip_prefix(',') else { break };
        input = rest.trim_start();
    }
    Ok(found)
}

fn element<'a>(array: &'a str, index: usize, error: &str, bounds: &str) -> Result<&'a str, String> {
    let mut input = array.strip_prefix('[').ok_or(error)?.trim_start();
    for _ in 0..index {
        if input.starts_with(']') { return Err(bounds.into()); }
        take::<IgnoredAny>(&mut input)?;
        input = input.trim_start().strip_prefix(',').ok_or(bounds)?.trim_start();
    }
    if input.starts_with(']') { return Err(bounds.into()); }
    Ok(input)
}

fn write_new(output: &Path, prefix: &str, text: &str, suffix: &str) -> Result<(), String> {
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = output.file_name().ok_or("output path has no filename")?;
    let mut temp = None;
    for _ in 0..100 {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".{}.{}.{}.tmp", name.to_string_lossy(), std::process::id(), id));
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => { temp = Some((path, file)); break; }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("create temporary output: {e}")),
        }
    }
    let (temp_path, mut file) = temp.ok_or("could not reserve temporary output")?;
    let result = (|| {
        file.write_all(prefix.as_bytes()).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut file, text).map_err(|e| e.to_string())?;
        file.write_all(suffix.as_bytes()).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        drop(file);
        fs::hard_link(&temp_path, output).map_err(|e| format!("create output without overwriting: {e}"))?;
        Ok(())
    })();
    let _ = fs::remove_file(temp_path);
    result.map_err(|e: String| format!("write output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn fixture(doc: Value) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("svvm-patch-{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.ymmp");
        let output = dir.join("out.ymmp");
        fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();
        (dir, input, output)
    }

    #[test]
    fn changes_only_text_and_preserves_unknown_data() {
        let (dir, input, output) = fixture(json!({"mystery":{"keep":[1,2]},"Timelines":[{"Items":[
            {"$type":TEXT_ITEM,"Text":"old","future":{"x":true}},
            {"$type":"ThirdParty.PluginItem, Plugin","opaque":7}
        ]}]}));
        set_text(&input, &output, 0, 0, "new").unwrap();
        let result: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
        assert_eq!(result["Timelines"][0]["Items"][0]["Text"], "new");
        assert_eq!(result["Timelines"][0]["Items"][0]["future"], json!({"x":true}));
        assert_eq!(result["Timelines"][0]["Items"][1], json!({"$type":"ThirdParty.PluginItem, Plugin","opaque":7}));
        assert_eq!(result["mystery"], json!({"keep":[1,2]}));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preserves_bytes_around_selected_escaped_text() {
        let (dir, input, output) = fixture(json!(null));
        let prefix = concat!(
            "\u{feff} \r\n{\r\n",
            r#"  "z": [1.2300e+02,18446744073709551617123,1e500,"\u0041\/"],"#,
            r#" "Timelines":[{"Items":[]},{"Items":[{"Text":"old"},{"nested":{"Text":"old"},"Te\u0078t" : "#,
        );
        let suffix = format!(" , \"$type\":\"{TEXT_ITEM}\"}}]}}]}}\r\n");
        let original = format!(r#"{prefix}"old\"\\}}日本語"{suffix}"#);
        fs::write(&input, &original).unwrap();
        set_text(&input, &output, 1, 1, "new\"\n\\").unwrap();
        assert_eq!(fs::read_to_string(&output).unwrap(), format!(r#"{prefix}"new\"\n\\"{suffix}"#));
        assert_eq!(fs::read_to_string(&input).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_ambiguous_keys_including_escaped_spellings() {
        let (dir, input, output) = fixture(json!(null));
        let item = format!(r#""$type":"{TEXT_ITEM}","Text":"old""#);
        for extra in [r#""Te\u0078t":"other""#, r#""$type":"Plugin""#] {
            fs::write(&input, format!(r#"{{"Timeline":{{"Items":[{{{extra},{item}}}]}}}}"#)).unwrap();
            assert!(set_text(&input, &output, 0, 0, "new").unwrap_err().contains("duplicate"));
            assert!(!output.exists());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_scene_zero_only_and_never_overwrites() {
        let (dir, input, output) = fixture(json!({"Timeline":{"Items":[{"$type":TEXT_ITEM,"Text":"old"}]}}));
        assert!(set_text(&input, &output, 1, 0, "wrong scene").is_err());
        set_text(&input, &output, 0, 0, "first").unwrap();
        assert!(set_text(&input, &output, 0, 0, "second").is_err());
        let result: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
        assert_eq!(result["Timeline"]["Items"][0]["Text"], "first");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejection_and_existing_destination_do_not_change_destination() {
        let (dir, input, output) = fixture(json!({"Timeline":{"Items":[{"$type":"ThirdParty.PluginItem, Plugin"}]}}));
        fs::write(&output, b"keep me").unwrap();
        assert!(set_text(&input, &output, 0, 0, "x").is_err());
        assert_eq!(fs::read(&output).unwrap(), b"keep me");
        let missing = dir.join("missing.ymmp");
        assert!(set_text(&input, &missing, 0, 0, "x").is_err());
        assert!(!missing.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
