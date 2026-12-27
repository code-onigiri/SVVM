pub(super) fn decode(
    id: &str,
    fields: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    if id == "MotionTrackingEffect" {
        if let Some(path) = fields.remove("Path") {
            fields.insert(
                "Path".into(),
                serde_json::Value::String(serde_json::to_string(&path).map_err(|e| e.to_string())?),
            );
        }
    }
    Ok(())
}

pub(super) fn encode(
    id: &str,
    fields: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    if id == "MotionTrackingEffect" {
        if let Some(path) = fields.remove("Path") {
            let json = path
                .as_str()
                .ok_or("MotionTrackingEffect.Path must be JSON text")?;
            if json.is_empty() {
                return Ok(());
            }
            let path = serde_json::from_str(json)
                .map_err(|e| format!("invalid MotionTrackingEffect.Path: {e}"))?;
            if crate::ymmp_export::contains_typed_object(&path) {
                return Err("Unexpected typed object in tracking path".into());
            }
            fields.insert("Path".into(), path);
        }
    }
    Ok(())
}
