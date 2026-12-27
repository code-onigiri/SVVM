use crate::document::{Clip, ClipKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        })
}

/// Project data references a command, never an executable path or a shader body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub plugin: String,
    pub command: String,
    pub parameters: Value,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<EffectRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectRow {
    pub plugin: String,
    pub command: String,
    pub parameters: Value,
    pub enabled: bool,
}

fn input_map(params: &Value) -> Option<&serde_json::Map<String, Value>> {
    // Legacy numeric parameters named "inputs" may hold a ramp or a keyframe curve.
    params.get("inputs")?.as_object().filter(|m| {
        !m.get("keyframes").is_some_and(Value::is_array)
            && !(m.len() == 2 && m.contains_key("from") && m.contains_key("to")
                && m.values().any(|v| !v.is_u64()))
    })
}

pub fn bindings(params: &Value) -> impl Iterator<Item = u64> + '_ {
    input_map(params).into_iter()
        .flat_map(|map| map.values().filter_map(Value::as_u64))
}

pub fn references(effect: &Effect) -> impl Iterator<Item = u64> + '_ {
    std::iter::once(&effect.parameters).chain(effect.stack.iter().map(|r| &r.parameters))
        .flat_map(bindings)
}

fn valid_values(values: &Value) -> bool {
    values.as_object().is_some_and(|p| {
        let inputs = input_map(values);
        p.len() <= 64 + usize::from(inputs.is_some())
            && inputs.is_none_or(|slots| slots.len() <= 7 && slots.values().all(Value::is_u64))
    })
}

impl Effect {
    pub fn row(&self, index: usize) -> Option<EffectRow> {
        if index == 0 {
            Some(EffectRow {
                plugin: self.plugin.clone(),
                command: self.command.clone(),
                parameters: self.parameters.clone(),
                enabled: self.enabled,
            })
        } else {
            self.stack.get(index - 1).cloned()
        }
    }

    pub fn rows(&self) -> impl Iterator<Item = EffectRow> + '_ {
        (0..=self.stack.len()).filter_map(|index| self.row(index))
    }

    pub fn set_row(&mut self, index: usize, row: EffectRow) -> bool {
        if index == 0 {
            self.plugin = row.plugin;
            self.command = row.command;
            self.parameters = row.parameters;
            self.enabled = row.enabled;
            true
        } else if let Some(target) = self.stack.get_mut(index - 1) {
            *target = row;
            true
        } else {
            false
        }
    }

    pub fn push_row(&mut self, row: EffectRow) -> bool {
        if self.stack.len() >= 63 {
            return false;
        }
        self.stack.push(row);
        true
    }

    pub fn remove_row(&mut self, index: usize) -> bool {
        if index > self.stack.len() {
            return false;
        }
        if index == 0 {
            if self.stack.is_empty() {
                return false;
            }
            let first = self.stack.remove(0);
            self.plugin = first.plugin;
            self.command = first.command;
            self.parameters = first.parameters;
            self.enabled = first.enabled;
        } else {
            self.stack.remove(index - 1);
        }
        true
    }

    pub fn move_row(&mut self, index: usize, direction: isize) -> bool {
        let Some(target) = index.checked_add_signed(direction) else { return false; };
        if index > self.stack.len() || target > self.stack.len() {
            return false;
        }
        if index == target {
            return true;
        }
        if index == 0 || target == 0 {
            let row = &mut self.stack[index.max(target) - 1];
            std::mem::swap(&mut self.plugin, &mut row.plugin);
            std::mem::swap(&mut self.command, &mut row.command);
            std::mem::swap(&mut self.parameters, &mut row.parameters);
            std::mem::swap(&mut self.enabled, &mut row.enabled);
        } else {
            self.stack.swap(index - 1, target - 1);
        }
        true
    }

    pub fn has_enabled(&self) -> bool {
        self.enabled || self.stack.iter().any(|row| row.enabled)
    }

    pub fn valid_for(&self, clip: &Clip) -> bool {
        matches!(clip.kind, ClipKind::Image | ClipKind::Video)
            && clip.source.is_some()
            && clip.scene_ref.is_none()
            && clip.shape.is_none()
            && clip.portrait.is_none()
            && valid_id(&self.plugin)
            && valid_id(&self.command)
            && valid_values(&self.parameters)
            && self.stack.len() <= 63
            && self.stack.iter().all(|row| {
                valid_id(&row.plugin)
                    && valid_id(&row.command)
                    && valid_values(&row.parameters)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::clip;
    use serde_json::json;

    #[test]
    fn disabled_effects_preserve_unknown_parameters_but_reject_invalid_references() {
        let mut image = clip(1, "image", 0, 10, ClipKind::Image);
        image.source = Some("input.png".into());
        let saved = json!({
            "plugin":"missing.plugin", "command":"filter", "enabled":false,
            "parameters":{"opaque":[null,{"nested":true}]},
            "stack":[{"plugin":"another.plugin", "command":"mask", "enabled":false,
                      "parameters":{"inputs":{"mask":2}}}]
        });
        let mut effect: Effect = serde_json::from_value(saved.clone()).unwrap();
        assert!(effect.valid_for(&image));
        assert!(!effect.has_enabled());
        assert_eq!(serde_json::to_value(&effect).unwrap(), saved);
        effect.stack[0].parameters["inputs"]["mask"] = json!("/tmp/input.png");
        assert!(!effect.valid_for(&image));
        effect.stack[0].parameters = json!({});
        effect.stack[0].command = "../command".into();
        assert!(!effect.valid_for(&image));
        effect.stack.clear();
        effect.plugin = "bad..id".into();
        assert!(!effect.valid_for(&image));
    }

    #[test]
    fn effect_stack_reorders_removes_and_reads_legacy_data() {
        let mut effect: Effect = serde_json::from_value(serde_json::json!({
            "plugin":"first.plugin", "command":"first", "parameters":{}, "enabled":true
        })).unwrap();
        assert!(effect.push_row(EffectRow {
            plugin: "second.plugin".into(), command: "second".into(),
            parameters: serde_json::json!({}), enabled: true,
        }));
        assert!(effect.move_row(1, -1));
        let saved = serde_json::to_value(&effect).unwrap();
        assert_eq!(saved["stack"][0]["plugin"], "first.plugin");
        let mut effect: Effect = serde_json::from_value(saved).unwrap();
        assert_eq!(effect.plugin, "second.plugin");
        assert!(effect.remove_row(0));
        assert_eq!(effect.plugin, "first.plugin");
        assert!(effect.has_enabled());
        assert!(serde_json::to_value(effect).unwrap().get("stack").is_none());
    }
}
