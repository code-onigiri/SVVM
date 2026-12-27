use serde_json::{Map, Value, json};

pub(super) fn decode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if id == "MaskEffect" {
        if let Some(ty) = fields.remove("ShapeType2") {
            let name = ty
                .as_str()
                .and_then(|s| s.strip_prefix("YukkuriMovieMaker.Shape."))
                .and_then(|s| s.strip_suffix("ShapePlugin, YukkuriMovieMaker"))
                .ok_or("Unsupported mask shape")?;
            fields.insert("ShapeType".into(), json!(name));
        }
        if let Some(p) = fields.remove("ShapeParameter") {
            let Value::Object(mut shape) = p else { return Err("Expected shape parameters".into()) };
            for key in ["Width", "Height"] {
                if let Some(n) = shape.remove(key) {
                    fields.insert(key.into(), n);
                }
            }
            shape.remove("$type");
            if shape.get("SizeMode").and_then(Value::as_str) == Some("WidthHeight") {
                shape.remove("SizeMode");
            }
            if !shape.is_empty() {
                fields.insert("MaskData".into(), json!(Value::Object(shape).to_string()));
            }
        }
    }
    Ok(())
}

pub(super) fn encode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if id == "MaskEffect" {
        let name = fields.remove("ShapeType").unwrap();
        let name = name.as_str().unwrap();
        let kind = if name == "Quadrilateral" { "Rectangle" } else { name };
        fields.insert(
            "ShapeType2".into(),
            json!(format!("YukkuriMovieMaker.Shape.{name}ShapePlugin, YukkuriMovieMaker")),
        );
        let mut shape: Value = fields
            .remove("MaskData")
            .and_then(|v| v.as_str().and_then(|s| serde_json::from_str(s).ok()))
            .unwrap_or_else(|| json!({}));
        let shape = shape.as_object_mut().ok_or("Expected mask shape parameters")?;
        shape.insert(
            "$type".into(),
            json!(format!("YukkuriMovieMaker.Project.Items.{kind}ShapeParameter, YukkuriMovieMaker")),
        );
        shape.entry("SizeMode").or_insert(json!("WidthHeight"));
        for key in ["Width", "Height"] {
            if let Some(value) = fields.remove(key) {
                shape.insert(key.into(), value);
            }
        }
        fields.insert("ShapeParameter".into(), Value::Object(shape.clone()));
    }
    Ok(())
}
