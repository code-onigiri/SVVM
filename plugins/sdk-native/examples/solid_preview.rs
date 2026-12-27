use svvm_native_sdk::Value;

svvm_native_sdk::export_preview!(render);

fn render(request: Value) -> Result<Option<Vec<u8>>, String> {
    let (Some(width @ 1..=1280), Some(height @ 1..=720)) =
        (request["width"].as_u64(), request["height"].as_u64())
    else {
        return Err("Invalid preview dimensions".into());
    };
    Ok(background(&request).map(|pixel| pixel.repeat((width * height) as usize)))
}

fn background(request: &Value) -> Option<[u8; 4]> {
    if request["api_version"] != 3 {
        return None;
    }
    let project = &request["project"];
    let scene = match usize::try_from(request["scene"].as_u64()?).ok()? {
        0 => project,
        n => project["additional_scenes"].get(n - 1)?,
    };
    // Project omits opaque black from serialized scenes.
    let argb = match scene.get("background_argb") {
        Some(value) => u32::try_from(value.as_u64()?).ok()?,
        None => 0xff00_0000,
    };
    let [255, red, green, blue] = argb.to_be_bytes() else {
        return None;
    };
    let frame = request["frame"].as_u64()?;
    for track in scene["tracks"].as_array()? {
        if !track["visible"].as_bool()? {
            continue;
        }
        for clip in track["clips"].as_array()? {
            if clip["hidden"] == true || clip["kind"] == "audio" {
                continue;
            }
            let start = clip["start_frame"].as_u64()?;
            if frame >= start && frame - start < clip["duration_frames"].as_u64()? {
                return None;
            }
        }
    }
    Some([blue, green, red, 255])
}

#[cfg(test)]
mod tests {
    use super::*;
    use svvm_native_sdk::json;

    #[test]
    fn renders_selected_background_only_outside_visible_clips() {
        let mut request = json!({
            "api_version": 3, "width": 2, "height": 1, "scene": 1, "frame": 4, "playing": false,
            "project": {"tracks": [], "additional_scenes": [{
                "background_argb": 0xff12_3456u32,
                "tracks": [{"visible": true, "clips": [
                    {"kind": "image", "start_frame": 4, "duration_frames": 2}
                ]}]
            }]}
        });
        assert_eq!(background(&request), None);
        request["frame"] = json!(6);
        assert_eq!(render(request.clone()).unwrap(), Some(vec![86, 52, 18, 255, 86, 52, 18, 255]));
        request["project"]["additional_scenes"][0]["background_argb"] = json!(0);
        assert_eq!(background(&request), None);
        request["scene"] = json!(0);
        assert_eq!(background(&request), Some([0, 0, 0, 255]));
        request["width"] = json!(1281);
        assert!(render(request).is_err());
    }
}
