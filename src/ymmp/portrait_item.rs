use serde_json::Value;

/// Built-in YMM4 static-image portrait sources. Other portrait parameter types
/// are intentionally rejected rather than interpreted as plugin data.
pub(super) fn character_name<'a>(item: &'a Value, label: &str) -> Result<&'a str, String> {
    item.get("CharacterName")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| format!("{label}: missing or invalid CharacterName"))
}

pub(super) fn file_path<'a>(
    item: &'a Value,
    kind: &str,
    label: &str,
) -> Result<Option<&'a str>, String> {
    let Some(parameter) = item.get(match kind {
        "TachieItem" => "TachieItemParameter",
        "TachieFaceItem" => "TachieFaceParameter",
        _ => return Ok(None),
    }) else {
        return Err(format!("{label}: missing portrait parameter"));
    };
    if parameter.is_null() {
        return Err(format!("{label}: portrait parameter is missing"));
    }
    let object = parameter
        .as_object()
        .ok_or_else(|| format!("{label}: unsupported portrait parameter type"))?;
    let allowed = if kind == "TachieItem" {
        &["$type", "DefaultFace", "IsHiddenWhenNoSpeech"][..]
    } else {
        &["$type", "Face"][..]
    };
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("{label}: unsupported portrait parameter fields"));
    }
    let expected_type = if kind == "TachieItem" {
        "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.ItemParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie"
    } else {
        "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie"
    };
    if object
        .get("$type")
        .is_some_and(|value| value.as_str() != Some(expected_type))
    {
        return Err(format!("{label}: unsupported portrait parameter type"));
    }
    let file = match kind {
        "TachieItem" => object.get("DefaultFace"),
        "TachieFaceItem" => object.get("Face"),
        _ => unreachable!(),
    };
    match file {
        Some(Value::String(path)) if !path.is_empty() => Ok(Some(path)),
        Some(Value::Null) | None => Err(format!("{label}: portrait image path is missing")),
        Some(_) => Err(format!("{label}: invalid portrait image path")),
    }
}

pub(super) fn hide_when_no_speech(item: &Value, label: &str) -> Result<bool, String> {
    let Some(parameter) = item.get("TachieItemParameter") else {
        return Err(format!("{label}: missing portrait parameter"));
    };
    let object = parameter
        .as_object()
        .ok_or_else(|| format!("{label}: unsupported portrait parameter type"))?;
    match object.get("IsHiddenWhenNoSpeech") {
        None => Ok(false),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| format!("{label}: IsHiddenWhenNoSpeech must be a boolean")),
    }
}
pub(super) fn voice_face_source<'a>(
    item: &'a Value,
    label: &str,
) -> Result<Option<Option<&'a str>>, String> {
    let Some(parameter) = item.get("TachieFaceParameter").filter(|value| !value.is_null()) else {
        return Ok(Some(None));
    };
    let Some(object) = parameter.as_object() else {
        return Ok(None);
    };
    let expected_type = "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie";
    if object.get("$type").is_some_and(|value| value.as_str() != Some(expected_type))
        || object.keys().any(|key| !matches!(key.as_str(), "$type" | "Face"))
    {
        return Ok(None);
    }
    match object.get("Face") {
        None | Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(path)) => Ok(Some((!path.trim().is_empty()).then_some(path))),
        Some(_) => Err(format!("{label}: invalid TachieFaceParameter.Face")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn static_portrait_parameters_resolve_image_paths_and_reject_other_shapes() {
        assert!(file_path(&json!({"TachieItemParameter":{"$type":"YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.ItemParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie","DefaultFace":"faces/base.png"}}), "TachieItem", "item").unwrap().is_some());
        assert_eq!(
            file_path(
                &json!({"TachieFaceParameter":{"Face":"faces/happy.png"}}),
                "TachieFaceItem",
                "item"
            )
            .unwrap(),
            Some("faces/happy.png")
        );
        assert!(
            file_path(
                &json!({"TachieItemParameter":{"Layers":[]}}),
                "TachieItem",
                "item"
            )
            .unwrap_err()
            .contains("unsupported portrait parameter fields")
        );
        assert!(
            file_path(
                &json!({"TachieItemParameter":"plugin payload"}),
                "TachieItem",
                "item"
            )
            .unwrap_err()
            .contains("unsupported portrait parameter type")
        );
        assert_eq!(
            hide_when_no_speech(
                &json!({"TachieItemParameter":{"DefaultFace":"a.png","IsHiddenWhenNoSpeech":true}}),
                "item"
            )
            .unwrap(),
            true
        );
    }
}
