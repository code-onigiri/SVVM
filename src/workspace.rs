use dynamic_aero2_for_gpui::ThemeKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InspectorDock {
    Left,
    #[default]
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WaveformVisibility {
    Always,
    #[default]
    Hover,
    Hidden,
}

impl WaveformVisibility {
    pub(crate) fn shows(self, pinned: bool, hovered: bool) -> bool {
        pinned || self == Self::Always || (self == Self::Hover && hovered)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ControlPointVisibility {
    #[default]
    Selected,
    Hover,
    Hidden,
}

impl ControlPointVisibility {
    pub(crate) const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Selected, "選択時に表示"),
        (Self::Hover, "マウスオーバー時のみ表示"),
        (Self::Hidden, "表示しない"),
    ];

    pub(crate) fn shows(self, hovered: bool, dragging: bool) -> bool {
        match self {
            Self::Selected => true,
            Self::Hover => hovered || dragging,
            Self::Hidden => false,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Workspace {
    pub(crate) dock: Option<crate::dock::Dock>,
    pub(crate) previous_dock: Option<(crate::dock::Dock, bool, bool)>,
    pub(crate) theme: ThemeKind,
    pub(crate) follow_system_theme: bool,
    pub(crate) preview_width: Option<f32>,
    pub(crate) preview_height: f32,
    pub(crate) preview_visible: bool,
    pub(crate) inspector_visible: bool,
    pub(crate) inspector_dock: InspectorDock,
    pub(crate) inspector_profile: String,
    pub(crate) tool_titles_visible: bool,
    pub(crate) status_bar_hidden: bool,
    pub(crate) always_show_scene_tabs: bool,
    pub(crate) compact_dialogue: bool,
    pub(crate) auto_portrait: bool,
    pub(crate) seek_after_voice: bool,
    pub(crate) timeline_snap: bool,
    pub(crate) snap_distance: f32,
    pub(crate) layer_distance: u32,
    pub(crate) layer_height: f32,
    pub(crate) preview_snap: bool,
    pub(crate) control_points: ControlPointVisibility,
    pub(crate) timeline_guides: bool,
    pub(crate) repeat_preview: bool,
    pub(crate) preview_volume: u8,
    pub(crate) preview_muted: bool,
    pub(crate) preview_speed: u16,
    pub(crate) waveform_visibility: WaveformVisibility,
    pub(crate) horizontal_media: bool,
    pub(crate) new_project_video: [u32; 3],
    pub(crate) new_project_audio_rate: u32,
    pub(crate) item_colors: crate::item_color_editor::ItemColors,
    pub(crate) export_sidecars: crate::export_sidecars::Options,
    pub(crate) asterisk_word_sets: Vec<crate::caption_tags::replacement::WordSet>,
}

pub(crate) fn default_inspector_profile() -> String {
    "native".into()
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            dock: None,
            previous_dock: None,
            theme: ThemeKind::NormalColor,
            follow_system_theme: true,
            preview_width: None,
            preview_height: 358.0,
            preview_visible: true,
            inspector_visible: true,
            inspector_dock: InspectorDock::Right,
            inspector_profile: default_inspector_profile(),
            tool_titles_visible: true,
            status_bar_hidden: false,
            always_show_scene_tabs: true,
            compact_dialogue: false,
            auto_portrait: false,
            seek_after_voice: true,
            timeline_snap: true,
            snap_distance: 8.,
            layer_distance: 1,
            layer_height: 32.,
            preview_snap: true,
            control_points: Default::default(),
            timeline_guides: true,
            repeat_preview: false,
            preview_volume: 100,
            preview_muted: false,
            preview_speed: 100,
            waveform_visibility: WaveformVisibility::default(),
            horizontal_media: false,
            new_project_video: [1920, 1080, 60],
            new_project_audio_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
            item_colors: Default::default(),
            export_sidecars: Default::default(),
            asterisk_word_sets: Vec::new(),

        }
    }
}

#[derive(Serialize)]
struct StoredWorkspace<'a> {
    dock: &'a Option<crate::dock::Dock>,
    previous_dock: &'a Option<(crate::dock::Dock, bool, bool)>,
    theme: &'a str,
    follow_system_theme: bool,
    preview_width: Option<f32>,
    preview_height: f32,
    preview_visible: bool,
    inspector_visible: bool,
    inspector_dock: InspectorDock,
    inspector_profile: &'a str,
    tool_titles_visible: bool,
    status_bar_hidden: bool,
    always_show_scene_tabs: bool,
    compact_dialogue: bool,
    auto_portrait: bool,
    seek_after_voice: bool,
    timeline_snap: bool,
    snap_distance: f32,
    layer_distance: u32,
    layer_height: f32,
    preview_snap: bool,
    control_points: ControlPointVisibility,
    timeline_guides: bool,
    repeat_preview: bool,
    preview_volume: u8,
    preview_muted: bool,
    preview_speed: u16,
    waveform_visibility: WaveformVisibility,
    horizontal_media: bool,
    new_project_video: [u32; 3],
    new_project_audio_rate: u32,
    item_colors: crate::item_color_editor::ItemColors,
    export_sidecars: crate::export_sidecars::Options,
    asterisk_word_sets: &'a [crate::caption_tags::replacement::WordSet],
}

impl Workspace {
    pub(crate) fn load() -> Self {
        config_path().map_or_else(Self::default, |path| Self::load_from(&path))
    }

    pub(crate) fn save(&self) -> io::Result<()> {
        let path = config_path().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "neither XDG_CONFIG_HOME nor HOME is set")
        })?;
        self.save_to(&path)
    }

    fn load_from(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else { return Self::default() };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else { return Self::default() };
        let mut workspace = Self::default();
        let Some(object) = value.as_object() else { return workspace };

        workspace.previous_dock = object.get("previous_dock")
            .and_then(|v| <(crate::dock::Dock, bool, bool)>::deserialize(v).ok())
            .filter(|(dock, _, _)| dock.valid());
        workspace.dock = object.get("dock").and_then(|v| crate::dock::Dock::deserialize(v).ok()).filter(crate::dock::Dock::valid);
        if let Some(theme) = object.get("theme").and_then(Value::as_str) {
            workspace.theme = match theme {
                "normalcolor" => ThemeKind::NormalColor,
                "black" => ThemeKind::Black,
                "dark" => ThemeKind::Dark,
                "light" => ThemeKind::Light,
                _ => ThemeKind::NormalColor,
            };
        }
        // Workspaces saved before this setting existed keep the theme the user chose.
        workspace.follow_system_theme = object.get("follow_system_theme").and_then(Value::as_bool)
            .unwrap_or(!object.contains_key("theme"));
        workspace.preview_visible = object.get("preview_visible").and_then(Value::as_bool).unwrap_or(true);
        workspace.inspector_visible = object.get("inspector_visible").and_then(Value::as_bool).unwrap_or(true);
        workspace.inspector_dock = object.get("inspector_dock")
            .and_then(|value| InspectorDock::deserialize(value).ok()).unwrap_or_default();
        if let Some(profile) = object.get("inspector_profile").and_then(Value::as_str) {
            profile.clone_into(&mut workspace.inspector_profile);
        }
        workspace.tool_titles_visible = object.get("tool_titles_visible").and_then(Value::as_bool).unwrap_or(true);
        workspace.status_bar_hidden = object.get("status_bar_hidden").and_then(Value::as_bool).unwrap_or(false);
        workspace.always_show_scene_tabs = object.get("always_show_scene_tabs").and_then(Value::as_bool).unwrap_or(true);
        workspace.compact_dialogue = object.get("compact_dialogue").and_then(Value::as_bool).unwrap_or(false);
        workspace.auto_portrait = object.get("auto_portrait").and_then(Value::as_bool).unwrap_or(false);
        workspace.seek_after_voice = object.get("seek_after_voice").and_then(Value::as_bool).unwrap_or(true);
        workspace.timeline_snap = object.get("timeline_snap").and_then(Value::as_bool).unwrap_or(true);
        workspace.snap_distance = object.get("snap_distance").and_then(valid_dimension).unwrap_or(8.);
        workspace.layer_distance = object.get("layer_distance").and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok()).unwrap_or(1);
        if let Some(height) = object.get("layer_height").and_then(valid_dimension) {
            workspace.layer_height = height.round().max(14.);
        }
        workspace.preview_snap = object.get("preview_snap").and_then(Value::as_bool).unwrap_or(true);
        workspace.control_points = object.get("control_points")
            .and_then(|value| ControlPointVisibility::deserialize(value).ok()).unwrap_or_default();
        workspace.repeat_preview = object.get("repeat_preview").and_then(Value::as_bool).unwrap_or(false);
        if let Some(volume) = object.get("preview_volume").and_then(Value::as_u64) {
            workspace.preview_volume = volume.min(100) as u8;
        }
        workspace.preview_muted = object.get("preview_muted").and_then(Value::as_bool).unwrap_or(false);
        if let Some(speed) = object.get("preview_speed").and_then(Value::as_u64)
            .and_then(|value| u16::try_from(value).ok())
            .filter(|speed| crate::playback_clock::PREVIEW_SPEEDS.iter().any(|(rate, _)| rate == speed))
        {
            workspace.preview_speed = speed;
        }
        workspace.waveform_visibility = match object.get("waveform_visibility").and_then(Value::as_str) {
            Some("always") => WaveformVisibility::Always,
            Some("hidden") => WaveformVisibility::Hidden,
            _ => WaveformVisibility::Hover,
        };
        workspace.horizontal_media = object.get("horizontal_media").and_then(Value::as_bool).unwrap_or(false);
        if let Some(video) = object.get("new_project_video")
            .and_then(|value| <[u32; 3]>::deserialize(value).ok())
            .filter(|&video| validate_video_settings(video).is_ok())
        {
            workspace.new_project_video = video;
        }
        if let Some(rate) = object.get("new_project_audio_rate").and_then(Value::as_u64)
            .and_then(|rate| u32::try_from(rate).ok()).filter(|&rate| crate::document::valid_audio_sample_rate(rate))
        {
            workspace.new_project_audio_rate = rate;
        }
        if let Some(colors) = object.get("item_colors")
            .and_then(|value| crate::item_color_editor::ItemColors::deserialize(value).ok())
        {
            workspace.item_colors = colors;
        }
        if let Some(sidecars) = object.get("export_sidecars")
            .and_then(|value| crate::export_sidecars::Options::deserialize(value).ok())
        {
            workspace.export_sidecars = sidecars;
        }
        workspace.asterisk_word_sets = object.get("asterisk_word_sets")
            .and_then(|value| Vec::<crate::caption_tags::replacement::WordSet>::deserialize(value).ok())
            .unwrap_or_default();
        workspace.timeline_guides = object.get("timeline_guides").and_then(Value::as_bool).unwrap_or(true);
        workspace.preview_width = object.get("preview_width").and_then(valid_dimension);
        if let Some(height) = object.get("preview_height").and_then(valid_dimension) {
            workspace.preview_height = height;
        }
        workspace
    }

    fn save_to(&self, path: &Path) -> io::Result<()> {
        let theme = match self.theme {
            ThemeKind::NormalColor => "normalcolor",
            ThemeKind::Black => "black",
            ThemeKind::Dark => "dark",
            ThemeKind::Light => "light",
        };
        let contents = serde_json::to_vec_pretty(&StoredWorkspace {
            dock: &self.dock,
            previous_dock: &self.previous_dock,
            theme,
            follow_system_theme: self.follow_system_theme,
            preview_width: self.preview_width.filter(|value| value.is_finite() && *value > 0.0),
            preview_height: if self.preview_height.is_finite() && self.preview_height > 0.0 {
                self.preview_height
            } else {
                Self::default().preview_height
            },
            preview_visible: self.preview_visible,
            inspector_visible: self.inspector_visible,
            inspector_dock: self.inspector_dock,
            inspector_profile: &self.inspector_profile,
            tool_titles_visible: self.tool_titles_visible,
            status_bar_hidden: self.status_bar_hidden,
            always_show_scene_tabs: self.always_show_scene_tabs,
            compact_dialogue: self.compact_dialogue,
            auto_portrait: self.auto_portrait,
            seek_after_voice: self.seek_after_voice,
            timeline_snap: self.timeline_snap,
            snap_distance: if self.snap_distance.is_finite() && self.snap_distance > 0.0 { self.snap_distance } else { 8. },
            layer_distance: self.layer_distance,
            layer_height: if self.layer_height.is_finite() && self.layer_height > 0.0 { self.layer_height } else { Self::default().layer_height },
            preview_snap: self.preview_snap,
            control_points: self.control_points,
            timeline_guides: self.timeline_guides,
            repeat_preview: self.repeat_preview,
            preview_volume: self.preview_volume,
            preview_muted: self.preview_muted,
            preview_speed: self.preview_speed,
            waveform_visibility: self.waveform_visibility,
            horizontal_media: self.horizontal_media,
            new_project_video: self.new_project_video,
            new_project_audio_rate: self.new_project_audio_rate,
            item_colors: self.item_colors,
            export_sidecars: self.export_sidecars,
            asterisk_word_sets: &self.asterisk_word_sets,
        })
        .map_err(io::Error::other)?;
        Self::write_config(path, &contents)
    }

    pub(crate) fn write_config(path: &Path, contents: &[u8]) -> io::Result<()> {

        let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let (temporary, mut file) = loop {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let temporary = parent.join(format!(".workspace-{}-{timestamp}-{sequence}.tmp", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&temporary) {
                Ok(file) => break (temporary, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        };
        let result = (|| {
            file.write_all(contents)?;
            file.sync_all()?;
            fs::rename(&temporary, path)
        })();
        drop(file);
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

fn character_path() -> Option<PathBuf> {
    config_path().map(|path| path.with_file_name("characters.json"))
}

pub(super) fn with_characters(mut project: crate::Project) -> crate::Project {
    if let Some(path) = character_path() && path.exists() {
        match crate::scenario::speakers(&path) {
            Ok(characters) => project.voice_characters = characters,
            Err(error) => eprintln!("{error}"),
        }
    }
    project
}

pub(super) fn save_characters(view: &mut crate::Gallery) {
    let result = character_path()
        .ok_or_else(|| io::Error::other("neither XDG_CONFIG_HOME nor HOME is set"))
        .and_then(|path| {
            let bytes = serde_json::to_vec_pretty(&view.project.voice_characters)?;
            Workspace::write_config(&path, &bytes)
        });
    if let Err(error) = result {
        crate::report_project_error(view, "キャラクター設定を新規プロジェクト用に保存できませんでした", error.to_string());
    }
}

pub(super) fn validate_video_size([width, height]: [u32; 2]) -> Result<(), &'static str> {
    if [width, height].into_iter().any(|size| !(2..=8192).contains(&size) || size % 2 != 0) {
        return Err("幅と高さは2〜8192の偶数で入力してください。");
    }
    Ok(())
}

fn validate_video_settings([width, height, fps]: [u32; 3]) -> Result<(), &'static str> {
    validate_video_size([width, height])?;
    if !(1..=240).contains(&fps) {
        return Err("フレームレートは1〜240の整数で入力してください。");
    }
    Ok(())
}

fn valid_dimension(value: &Value) -> Option<f32> {
    let value = value.as_f64()?;
    let dimension = value as f32;
    (dimension.is_finite() && dimension > 0.0).then_some(dimension)
}

pub(crate) fn config_path() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    let root = xdg.or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(root.join("svvm/workspace.json"))
}

pub(crate) fn layout_profiles_path() -> Option<PathBuf> {
    config_path().map(|path| path.with_file_name("layouts"))
}

pub(crate) fn layout_profile_path(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    (!name.is_empty() && name != "." && name != ".."
        && !name.contains(['/', '\\', '\0']))
        .then_some(())?;
    Some(layout_profiles_path()?.join(format!("{name}.json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_profile_names_cannot_escape_the_profiles_directory() {
        for name in ["", ".", "..", "../other", "a/b", "a\\\\b"] {
            assert!(layout_profile_path(name).is_none(), "{name:?}");
        }
    }

    #[test]
    fn character_config_round_trips_and_can_be_cleared() {
        let root = std::env::temp_dir().join(format!("svvm-characters-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        let path = root.join("characters.json");
        let data = br#"{"A":{"style":3,"source":{"engine":"nemo"},"portrait":"/tmp/A","defaults":{"color":4278255360}}}"#;
        Workspace::write_config(&path, data).unwrap();
        let profiles = crate::scenario::speakers(&path).unwrap();
        assert_eq!(profiles["A"].settings().0, 3);
        assert_eq!(profiles["A"].source().engine, crate::voice::Engine::Nemo);
        assert_eq!(profiles["A"].portrait(), Some("/tmp/A"));
        Workspace::write_config(&path, b"{}").unwrap();
        assert!(crate::scenario::speakers(&path).unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pinned_waveform_overrides_global_auto_display() {
        for mode in [WaveformVisibility::Always, WaveformVisibility::Hover, WaveformVisibility::Hidden] {
            assert!(mode.shows(true, false));
        }
        assert!(WaveformVisibility::Always.shows(false, false));
        assert!(WaveformVisibility::Hover.shows(false, true));
        assert!(!WaveformVisibility::Hover.shows(false, false));
        assert!(!WaveformVisibility::Hidden.shows(false, true));
    }

    #[test]
    fn workspace_round_trip_and_corrupt_fallback() {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let root = std::env::temp_dir().join(format!("svvm-workspace-test-{}-{timestamp}", std::process::id()));
        let path = root.join("workspace.json");
        let workspace = Workspace {
            dock: Some(crate::dock::Dock::legacy(None, 240., InspectorDock::Left)),
            previous_dock: Some((crate::dock::Dock::legacy(None, 300., InspectorDock::Right), true, false)),
            theme: ThemeKind::Dark,
            follow_system_theme: false,
            preview_width: Some(412.5),
            preview_height: 301.0,
            preview_visible: false,
            inspector_visible: false,
            inspector_dock: InspectorDock::Left,
            inspector_profile: "ymm4".into(),
            tool_titles_visible: false,
            status_bar_hidden: true,
            always_show_scene_tabs: false,
            compact_dialogue: true,
            auto_portrait: true,
            seek_after_voice: false,
            timeline_snap: false,
            snap_distance: 256.,
            layer_distance: 12,
            layer_height: 1024.,
            preview_snap: false,
            control_points: ControlPointVisibility::Hover,
            timeline_guides: false,
            repeat_preview: true,
            preview_volume: 37,
            preview_muted: true,
            preview_speed: 175,
            waveform_visibility: WaveformVisibility::Hidden,
            horizontal_media: true,
            new_project_video: [1080, 1920, 30],
            new_project_audio_rate: 44_100,
            item_colors: [None, Some(0xff80_00ff), None, None, None, None],
            export_sidecars: crate::export_sidecars::Options {
                subtitles: true,
                materials: true,
                voice_list: true,
                voice_subtitles: true,
                include_character: false,
            },
            asterisk_word_sets: vec![crate::caption_tags::replacement::WordSet {
                from: "foo".into(), to: "bar".into(), ..Default::default()
            }],
        };

        workspace.save_to(&path).unwrap();
        assert_eq!(Workspace::load_from(&path).theme, ThemeKind::Dark);
        assert!(!Workspace::load_from(&path).follow_system_theme);
        let loaded = Workspace::load_from(&path);
        assert_eq!(loaded.dock, workspace.dock);
        assert_eq!(loaded.preview_width, Some(412.5));
        assert_eq!(loaded.preview_height, 301.0);
        assert!(!loaded.preview_visible && !loaded.inspector_visible);
        assert_eq!(loaded.inspector_dock, InspectorDock::Left);
        assert_eq!(loaded.inspector_profile, workspace.inspector_profile);
        assert_eq!(loaded.previous_dock, workspace.previous_dock);
        assert!(!loaded.tool_titles_visible && !loaded.always_show_scene_tabs);
        assert!(loaded.status_bar_hidden);
        assert!(loaded.compact_dialogue);
        assert!(loaded.auto_portrait);
        assert!(!loaded.seek_after_voice);
        assert!(!loaded.timeline_snap);
        assert_eq!(loaded.snap_distance, 256.);
        assert_eq!(loaded.layer_distance, 12);
        assert_eq!(loaded.layer_height, 1024.);
        assert!(!loaded.preview_snap);
        assert_eq!(loaded.control_points, ControlPointVisibility::Hover);
        assert!(!loaded.timeline_guides);
        assert!(loaded.repeat_preview);
        assert_eq!((loaded.preview_volume, loaded.preview_muted), (37, true));
        assert_eq!(loaded.preview_speed, 175);
        assert_eq!(loaded.waveform_visibility, WaveformVisibility::Hidden);
        assert!(loaded.horizontal_media);
        assert_eq!(loaded.new_project_video, [1080, 1920, 30]);
        assert_eq!(loaded.new_project_audio_rate, 44_100);
        assert_eq!(loaded.item_colors, [None, Some(0xff80_00ff), None, None, None, None]);
        assert_eq!(loaded.export_sidecars, workspace.export_sidecars);
        assert_eq!(loaded.asterisk_word_sets, workspace.asterisk_word_sets);
        fs::write(&path, b"not json").unwrap();
        let fallback = Workspace::load_from(&path);
        assert_eq!(fallback.theme, ThemeKind::NormalColor);
        assert_eq!(fallback.preview_width, None);
        assert_eq!(fallback.preview_height, Workspace::default().preview_height);
        assert_eq!(fallback.inspector_dock, InspectorDock::Right);
        assert!(fallback.timeline_snap);
        assert_eq!(fallback.snap_distance, 8.);
        assert_eq!(fallback.layer_distance, 1);
        assert!(fallback.preview_snap);
        assert!(fallback.timeline_guides);
        assert!(!fallback.repeat_preview);
        assert_eq!((fallback.preview_volume, fallback.preview_muted), (100, false));
        assert_eq!(fallback.preview_speed, 100);
        assert_eq!(fallback.waveform_visibility, WaveformVisibility::Hover);
        assert!(!fallback.horizontal_media);
        assert_eq!(fallback.new_project_video, [1920, 1080, 60]);
        assert_eq!(fallback.item_colors, [None; 6]);
        fs::write(&path, br#"{"theme":"light","preview_width":-3,"preview_height":0,"timeline_snap":"false","horizontal_media":"true","new_project_video":[1079,1920,30],"new_project_audio_rate":0,"ignored":true}"#).unwrap();
        let invalid_dimensions = Workspace::load_from(&path);
        assert_eq!(invalid_dimensions.theme, ThemeKind::Light);
        assert_eq!(invalid_dimensions.preview_width, None);
        assert!(invalid_dimensions.timeline_snap);
        assert_eq!(invalid_dimensions.layer_height, 32.);
        assert_eq!(invalid_dimensions.snap_distance, 8.);
        assert_eq!(invalid_dimensions.layer_distance, 1);
        assert!(!invalid_dimensions.horizontal_media);
        fs::write(&path, br#"{"snap_distance":1024,"layer_distance":4294967295,"layer_height":8192}"#).unwrap();
        let expanded_limits = Workspace::load_from(&path);
        assert_eq!(expanded_limits.inspector_profile, "native");
        assert_eq!(expanded_limits.snap_distance, 1024.);
        assert_eq!(expanded_limits.layer_distance, u32::MAX);
        assert_eq!(expanded_limits.layer_height, 8192.);
        fs::write(&path, br#"{"layer_height":1}"#).unwrap();
        assert_eq!(Workspace::load_from(&path).layer_height, 14.);
        assert_eq!(invalid_dimensions.preview_height, Workspace::default().preview_height);
        assert_eq!(invalid_dimensions.new_project_video, [1920, 1080, 60]);
        assert_eq!(invalid_dimensions.new_project_audio_rate, 48_000);
        fs::write(&path, br#"{"theme":"dark","export_sidecars":{"subtitles":"invalid","materials":true}}"#).unwrap();
        let invalid_sidecars = Workspace::load_from(&path);
        assert_eq!(invalid_sidecars.theme, ThemeKind::Dark);
        assert_eq!(invalid_sidecars.export_sidecars, Default::default());
        fs::write(&path, br#"{"theme":"light"}"#).unwrap();
        let legacy = Workspace::load_from(&path);
        assert!(legacy.preview_visible && legacy.inspector_visible);
        assert!(legacy.tool_titles_visible && legacy.always_show_scene_tabs);
        assert!(!legacy.status_bar_hidden && !legacy.follow_system_theme);
        assert_eq!(legacy.inspector_dock, InspectorDock::Right);
        assert_eq!(legacy.control_points, ControlPointVisibility::Selected);
        assert!(!legacy.horizontal_media);
        assert_eq!(legacy.export_sidecars, Default::default());
        assert!(Workspace::load_from(&path).timeline_snap);
        assert_eq!(Workspace::load_from(&path).new_project_video, [1920, 1080, 60]);
        let _ = fs::remove_dir_all(root);
    }
}
