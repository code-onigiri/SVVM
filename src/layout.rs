use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preset {
    #[serde(default)]
    pub(crate) dock: Option<crate::dock::Dock>,
    pub(crate) preview_width: Option<f32>,
    pub(crate) preview_height: f32,
    pub(crate) preview_visible: bool,
    pub(crate) inspector_visible: bool,
    #[serde(default)]
    pub(crate) inspector_dock: crate::workspace::InspectorDock,
    #[serde(default = "crate::workspace::default_inspector_profile")]
    pub(crate) inspector_profile: String,
    pub(crate) tool_titles_visible: bool,
    #[serde(default)]
    pub(crate) status_bar_hidden: bool,
    pub(crate) always_show_scene_tabs: bool,
    #[serde(default)]
    pub(crate) compact_dialogue: bool,
    pub(crate) layer_height: f32,
}

impl Preset {
    pub(crate) fn load(path: &Path) -> io::Result<Self> {
        let preset: Self = serde_json::from_slice(&fs::read(path)?)
            .map_err(io::Error::other)?;
        let valid = |value: f32| value.is_finite() && value > 0.0;
        if preset.preview_width.is_some_and(|width| !valid(width))
            || !valid(preset.preview_height)
            || preset.dock.as_ref().is_some_and(|dock| !dock.valid())
            || !valid(preset.layer_height)
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid layout dimensions"));
        }
        Ok(preset)
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        let valid = |value: f32| value.is_finite() && value > 0.0;
        if self.preview_width.is_some_and(|width| !valid(width))
            || !valid(self.preview_height)
            || self.dock.as_ref().is_some_and(|dock| !dock.valid())
            || !valid(self.layer_height)
        {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid layout dimensions"));
        }
        let bytes = serde_json::to_vec_pretty(&self).map_err(io::Error::other)?;
        fs::write(path, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_round_trip_and_invalid_input() {
        let path = std::env::temp_dir().join(format!("svvm-layout-{}.json", std::process::id()));
        let preset = Preset {
            dock: Some(crate::dock::Dock::legacy(Some(640.), 360., crate::workspace::InspectorDock::Left)),
            preview_width: Some(640.), preview_height: 360., preview_visible: false,
            inspector_visible: true, inspector_dock: crate::workspace::InspectorDock::Left,
            inspector_profile: "custom-profile".into(),
            tool_titles_visible: false, status_bar_hidden: true, always_show_scene_tabs: true, compact_dialogue: true, layer_height: 28.,
        };
        preset.save(&path).unwrap();
        assert_eq!(Preset::load(&path).unwrap(), preset);
        fs::write(&path, br#"{"preview_width":-1,"preview_height":360,"preview_visible":true,"inspector_visible":true,"tool_titles_visible":true,"always_show_scene_tabs":true,"layer_height":28}"#).unwrap();
        assert_eq!(Preset::load(&path).unwrap_err().kind(), io::ErrorKind::InvalidData);
        fs::write(&path, br#"{"preview_width":640,"preview_height":360,"preview_visible":true,"inspector_visible":true,"tool_titles_visible":true,"always_show_scene_tabs":true,"layer_height":28}"#).unwrap();
        let legacy = Preset::load(&path).unwrap();
        assert_eq!(legacy.inspector_dock, crate::workspace::InspectorDock::Right);
        assert_eq!(legacy.inspector_profile, "native");
        assert!(!legacy.status_bar_hidden);
        let _ = fs::remove_file(path);
    }
}
