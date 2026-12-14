use serde_json::Value;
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
    let bytes = fs::read(source).map_err(|e| format!("read input: {e}"))?;
    let (bom, json) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).map_or((false, bytes.as_slice()), |b| (true, b));
    let mut root: Value = serde_json::from_slice(json).map_err(|e| format!("invalid YMM4 JSON: {e}"))?;
    let timelines = match root.get_mut("Timelines") {
        Some(Value::Array(timelines)) => timelines,
        Some(_) => return Err("Timelines must be an array".into()),
        None => {
            let timeline = root.get_mut("Timeline").ok_or("missing Timelines or Timeline")?;
            let Value::Object(_) = timeline else { return Err("Timeline must be an object".into()) };
            if scene != 0 { return Err("legacy Timeline has only scene 0".into()); }
            let items = timeline.get_mut("Items").and_then(Value::as_array_mut).ok_or("Timeline.Items must be an array")?;
            patch_item(items.get_mut(item).ok_or("item index out of range")?, text)?;
            return write_new(output, &root, bom);
        }
    };
    let timeline = timelines.get_mut(scene).ok_or("scene index out of range")?;
    let items = timeline.get_mut("Items").and_then(Value::as_array_mut).ok_or("Timeline.Items must be an array")?;
    patch_item(items.get_mut(item).ok_or("item index out of range")?, text)?;
    write_new(output, &root, bom)
}


fn patch_item(item: &mut Value, text: &str) -> Result<(), String> {
    let obj = item.as_object_mut().ok_or("item must be an object")?;
    if obj.get("$type").and_then(Value::as_str) != Some(TEXT_ITEM) {
        return Err("item is not a confirmed canonical YMM4 TextItem".into());
    }
    let field = obj.get_mut("Text").ok_or("TextItem has no Text field")?;
    if !field.is_string() { return Err("TextItem.Text must be a string".into()); }
    *field = Value::String(text.to_owned());
    Ok(())
}

fn write_new(output: &Path, root: &Value, bom: bool) -> Result<(), String> {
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
        if bom { file.write_all(&[0xef, 0xbb, 0xbf]).map_err(|e| e.to_string())?; }
        serde_json::to_writer(&mut file, root).map_err(|e| e.to_string())?;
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
    use serde_json::json;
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
