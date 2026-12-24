use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    Delete,
    Split,
    SplitAllTracks,
    SelectAll,
    PlayPause,
    Group,
    Ungroup,
    Slower,
    Faster,
    ReloadPlayer,
}

impl Action {
    pub const ALL: [(Self, &'static str, &'static str); 15] = [
        (Self::Undo, "undo", "元に戻す"),
        (Self::Redo, "redo", "やり直す"),
        (Self::Copy, "copy", "コピー"),
        (Self::Cut, "cut", "切り取り"),
        (Self::Paste, "paste", "貼り付け"),
        (Self::Delete, "delete", "削除"),
        (Self::Split, "split", "選択を分割"),
        (Self::SplitAllTracks, "split_all_tracks", "再生位置の全クリップを分割"),
        (Self::SelectAll, "select_all", "全アイテムを選択"),
        (Self::PlayPause, "play_pause", "再生 / 一時停止"),
        (Self::Group, "group", "グループ化"),
        (Self::Ungroup, "ungroup", "グループ解除"),
        (Self::Slower, "preview_slower", "プレビューを遅くする"),
        (Self::Faster, "preview_faster", "プレビューを速くする"),
        (Self::ReloadPlayer, "reload_player", "プレイヤーを再読み込み"),
    ];
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileBindings {
    #[serde(default)] undo: Option<String>,
    #[serde(default)] redo: Option<String>,
    #[serde(default)] copy: Option<String>,
    #[serde(default)] cut: Option<String>,
    #[serde(default)] paste: Option<String>,
    #[serde(default)] delete: Option<String>,
    #[serde(default)] split: Option<String>,
    #[serde(default)] split_all_tracks: Option<String>,
    #[serde(default)] select_all: Option<String>,
    #[serde(default)] play_pause: Option<String>,
    #[serde(default)] group: Option<String>,
    #[serde(default)] ungroup: Option<String>,
    #[serde(default)] preview_slower: Option<String>,
    #[serde(default)] preview_faster: Option<String>,
    #[serde(default)] reload_player: Option<String>,
    #[serde(default)] obs_hotkeys: std::collections::BTreeMap<String, SpeakerKey>,
}

/// "Ctrl" in a binding is the secondary key (Command on macOS), so the other one is unbindable.
fn foreign_modifier(mods: gpui::Modifiers) -> bool {
    if cfg!(target_os = "macos") { mods.control } else { mods.platform }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Binding {
    key: String,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

impl Binding {
    fn parse(value: &str) -> Result<Self, String> {
        let mut binding = Self { key: String::new(), ctrl: false, shift: false, alt: false };
        for part in value.split('+') {
            let part = part.trim().to_ascii_lowercase();
            if part.is_empty() { return Err(format!("Invalid shortcut: {value}")); }
            match part.as_str() {
                "ctrl" | "control" | "cmd" | "command" => {
                    if binding.ctrl { return Err(format!("Duplicate modifier in shortcut: {value}")); }
                    binding.ctrl = true;
                }
                "shift" => {
                    if binding.shift { return Err(format!("Duplicate modifier in shortcut: {value}")); }
                    binding.shift = true;
                }
                "alt" | "option" => {
                    if binding.alt { return Err(format!("Duplicate modifier in shortcut: {value}")); }
                    binding.alt = true;
                }
                _ if binding.key.is_empty() => binding.key = part,
                _ => return Err(format!("Invalid shortcut: {value}")),
            }
        }
        if binding.key.is_empty() { return Err(format!("Missing key in shortcut: {value}")); }
        Ok(binding)
    }

    fn matches(&self, key: &str, modifiers: gpui::Modifiers) -> bool {
        self.key.eq_ignore_ascii_case(key)
            && self.ctrl == modifiers.secondary()
            && self.shift == modifiers.shift
            && self.alt == modifiers.alt
    }

    fn shadows_reserved(&self) -> bool {
        (self.ctrl && !self.alt && self.key == "s")
            || (self.ctrl && !self.shift && !self.alt && matches!(self.key.as_str(), "n" | "f" | "h"))
            || (self.ctrl && !self.alt && self.key == "tab")
            || (self.alt && matches!(self.key.as_str(), "f" | "e" | "l" | "t" | "h"))
    }

    fn label(&self) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.ctrl { parts.push("Ctrl".to_owned()); }
        if self.shift { parts.push("Shift".to_owned()); }
        if self.alt { parts.push("Alt".to_owned()); }
        parts.push(match self.key.as_str() {
            "delete" => "Delete".to_owned(),
            "backspace" => "Backspace".to_owned(),
            "space" => "Space".to_owned(),
            key => key.to_ascii_uppercase(),
        });
        parts.join("+")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct SpeakerKey {
    key: SpeakerButton,
    ctrl: bool,
    alt: bool,
    shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SpeakerButton { Alphanumeric(u8), Function(u8) }

impl SpeakerKey {
    // WindowsBase Key values, not Win32 virtual-key codes.
    pub(crate) fn wpf(self) -> (u8, u8) {
        let code = match self.key {
            SpeakerButton::Alphanumeric(c) if c.is_ascii_digit() => 34 + (c - b'0'),
            SpeakerButton::Alphanumeric(c) => 44 + (c - b'a'),
            SpeakerButton::Function(n) => 89 + n,
        };
        (code, self.alt as u8 | (self.ctrl as u8) << 1 | (self.shift as u8) << 2)
    }

    pub(crate) fn from_wpf(code: u8, modifiers: u8) -> Option<Self> {
        if modifiers > 7 { return None; }
        let key = match code {
            34..=43 if modifiers & 3 != 0 => SpeakerButton::Alphanumeric(b'0' + (code - 34)),
            44..=69 if modifiers & 3 != 0 => SpeakerButton::Alphanumeric(b'a' + (code - 44)),
            90..=113 => SpeakerButton::Function(code - 89),
            _ => return None,
        };
        Some(Self { key, ctrl: modifiers & 2 != 0, shift: modifiers & 4 != 0, alt: modifiers & 1 != 0 })
    }

    fn new(key: &str, ctrl: bool, alt: bool, shift: bool) -> Option<Self> {
        let key = match key.as_bytes() {
            [c] if c.is_ascii_alphanumeric() && (ctrl || alt) => SpeakerButton::Alphanumeric(c.to_ascii_lowercase()),
            [b'f' | b'F', ..] => {
                let number = key[1..].parse::<u8>().ok()?;
                if !(1..=24).contains(&number) { return None; }
                SpeakerButton::Function(number)
            }
            _ => return None,
        };
        Some(Self { key, ctrl, alt, shift })
    }

    pub(crate) fn label(self) -> String {
        let key = match self.key {
            SpeakerButton::Alphanumeric(c) => char::from(c).to_string(),
            SpeakerButton::Function(n) => format!("f{n}"),
        };
        Binding { key, ctrl: self.ctrl, alt: self.alt, shift: self.shift }.label()
    }
}

impl std::str::FromStr for SpeakerKey {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, String> {
        let b = Binding::parse(text)?;
        Self::new(&b.key, b.ctrl, b.alt, b.shift)
            .ok_or_else(|| "Ctrl または Alt と英数字の組み合わせ、もしくは F1〜F24 を指定してください。".into())
    }
}

impl TryFrom<String> for SpeakerKey {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> { value.parse() }
}

impl From<SpeakerKey> for String {
    fn from(key: SpeakerKey) -> Self { key.label() }
}

#[derive(Clone, Debug)]
pub struct Shortcuts(Vec<(Action, Binding)>, std::collections::BTreeMap<String, SpeakerKey>);

impl Default for Shortcuts {
    fn default() -> Self { Self::parse(FileBindings::default()).expect("default shortcuts are valid") }
}

impl Shortcuts {
    pub fn load() -> Self {
        Self::path().and_then(|path| fs::read(path).ok())
            .map_or_else(Self::default, |bytes| Self::from_json_or_default(&bytes))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::new(
            std::io::ErrorKind::NotFound, "neither XDG_CONFIG_HOME nor HOME is set",
        ))?;
        let contents = self.to_json().map_err(std::io::Error::other)?;
        crate::workspace::Workspace::write_config(&path, &contents)
    }

    fn to_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        let mut file = serde_json::Map::new();
        for (action, binding) in &self.0 {
            let key = Action::ALL.iter().find(|(candidate, _, _)| candidate == action).unwrap().1;
            file.insert(key.into(), serde_json::Value::String(binding.label()));
        }
        if !self.1.is_empty() {
            file.insert("obs_hotkeys".into(), serde_json::to_value(&self.1)?);
        }
        serde_json::to_vec_pretty(&file)
    }

    fn parse(file: FileBindings) -> Result<Self, String> {
        let defaults = ["Ctrl+Z", "Ctrl+Shift+Z", "Ctrl+C", "Ctrl+X", "Ctrl+V", "Delete",
            "Ctrl+B", "Ctrl+Shift+B", "Ctrl+A", "Space", "Ctrl+G", "Ctrl+Shift+G", "Ctrl+,", "Ctrl+.", "F5"];
        // Existing layouts may already use the new default transport keys.
        let new_defaults = [file.preview_slower.is_none(), file.preview_faster.is_none(), file.reload_player.is_none()];
        let values = [file.undo, file.redo, file.copy, file.cut, file.paste, file.delete,
            file.split, file.split_all_tracks, file.select_all, file.play_pause, file.group, file.ungroup,
            file.preview_slower, file.preview_faster, file.reload_player]
            .into_iter().enumerate().map(|(index, value)| value.unwrap_or_else(|| defaults[index].into()))
            .collect::<Vec<_>>();
        let mut seen = std::collections::HashSet::new();
        let mut bindings = Vec::with_capacity(Action::ALL.len());
        for ((action, _, _), value) in Action::ALL.into_iter().zip(values) {
            let binding = Binding::parse(&value)?;
            if binding.shadows_reserved() {
                return Err(format!("Shortcut is reserved by an editor command: {value}"));
            }
            if !seen.insert((binding.key.clone(), binding.ctrl, binding.shift, binding.alt)) {
                if (action == Action::Slower && new_defaults[0]) || (action == Action::Faster && new_defaults[1])
                    || (action == Action::ReloadPlayer && new_defaults[2]) {
                    continue;
                }
                return Err(format!("Duplicate shortcut: {value}"));
            }
            bindings.push((action, binding));
        }
        let mut result = Self(bindings, Default::default());
        for (name, key) in file.obs_hotkeys {
            result.set_obs(&name, Some(key))?;
        }
        Ok(result)
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let file = serde_json::from_slice(bytes).map_err(|error| format!("Invalid shortcut JSON: {error}"))?;
        Self::parse(file)
    }

    fn from_json_or_default(bytes: &[u8]) -> Self {
        Self::from_json(bytes).unwrap_or_default()
    }

    fn path() -> Option<PathBuf> {
        crate::workspace::config_path().map(|p| p.with_file_name("shortcuts.json"))
    }

    pub(crate) fn obs_bindings(&self) -> &std::collections::BTreeMap<String, SpeakerKey> {
        &self.1
    }

    pub(crate) fn obs_for(&self, key: &str, mods: gpui::Modifiers) -> Option<&str> {
        if self.1.is_empty() || foreign_modifier(mods) { return None; }
        let key = SpeakerKey::new(key, mods.secondary(), mods.alt, mods.shift)?;
        self.1.iter().find(|(_, k)| **k == key).map(|(name, _)| name.as_str())
    }

    pub(crate) fn bind_obs(&mut self, name: &str, key: &str, mods: gpui::Modifiers) -> Result<(), String> {
        let key = SpeakerKey::new(key, mods.secondary(), mods.alt, mods.shift)
            .filter(|_| !foreign_modifier(mods))
            .ok_or("Ctrl または Alt と英数字の組み合わせ、もしくは F1〜F24 を指定してください。")?;
        self.set_obs(name, Some(key))
    }

    pub(crate) fn set_obs(&mut self, name: &str, key: Option<SpeakerKey>) -> Result<(), String> {
        let Some(key) = key else {
            self.1.remove(name);
            return Ok(());
        };
        if name.trim().is_empty() || name.len() > 4096 || name.chars().any(char::is_control) {
            return Err("OBS ホットキー名が不正です".into());
        }
        if self.1.get(name) == Some(&key) { return Ok(()); }
        if !self.speaker_key_available(key)
            || (key.ctrl && !key.alt && !key.shift && key.key == SpeakerButton::Alphanumeric(b'o')) {
            return Err(format!("{} は予約済みか他の操作に割り当て済みです", key.label()));
        }
        self.1.insert(name.to_owned(), key);
        Ok(())
    }

    pub(crate) fn speaker_key_available(&self, key: SpeakerKey) -> bool {
        if self.1.values().any(|k| *k == key) { return false; }
        if let SpeakerButton::Alphanumeric(c) = key.key {
            if key.alt && matches!(c, b'f' | b'e' | b'l' | b't' | b'h') { return false; }
            if key.ctrl && !key.alt && (matches!(c, b's' | b'd') || if key.shift {
                matches!(c, b'a' | b'c' | b'x')
            } else {
                matches!(c, b'n' | b'f' | b'h' | b'm')
            }) { return false; }
        }
        !self.0.iter().any(|(_, b)| SpeakerKey::new(&b.key, b.ctrl, b.alt, b.shift) == Some(key))
    }

    pub(crate) fn speaker_for<'a>(&self, project: &'a crate::document::Project, key: &str, mods: gpui::Modifiers) -> Option<&'a String> {
        if foreign_modifier(mods) { return None; }
        let key = SpeakerKey::new(key, mods.secondary(), mods.alt, mods.shift)?;
        let mut matches = project.voice_characters.iter()
            .filter(|(_, profile)| profile.defaults().and_then(|d| d.shortcut) == Some(key));
        let (name, _) = matches.next()?;
        // An imported project can have conflicting assignments or use a different keyboard layout.
        (matches.next().is_none() && self.speaker_key_available(key)).then_some(name)
    }

    pub fn action_for(&self, key: &str, modifiers: gpui::Modifiers) -> Option<Action> {
        self.0.iter().find(|(_, binding)| binding.matches(key, modifiers)).map(|(action, _)| *action)
    }

    pub fn label(&self, action: Action) -> String {
        self.0.iter().find(|(candidate, _)| *candidate == action)
            .map(|(_, binding)| binding.label()).unwrap_or_default()
    }
    pub fn rebind(&mut self, action: Action, key: &str, modifiers: gpui::Modifiers) -> Result<(), String> {
        let binding = Binding::parse(&format!("{}{}{}{}",
            if modifiers.secondary() { "Ctrl+" } else { "" },
            if modifiers.shift { "Shift+" } else { "" },
            if modifiers.alt { "Alt+" } else { "" },
            key))?;
        if foreign_modifier(modifiers) || binding.key == "tab" || binding.shadows_reserved() {
            return Err(format!("{} はエディターの予約キーです", binding.label()));
        }
        if let Some(name) = self.obs_for(key, modifiers) {
            return Err(format!("{} は OBS「{name}」に割り当て済みです", binding.label()));
        }
        if let Some((other, _)) = self.0.iter().find(|(other, candidate)| *other != action && *candidate == binding) {
            let label = Action::ALL.iter().find(|(candidate, _, _)| candidate == other).unwrap().2;
            return Err(format!("{} は「{}」に割り当て済みです", binding.label(), label));
        }
        if let Some((_, current)) = self.0.iter_mut().find(|(candidate, _)| *candidate == action) {
            *current = binding;
        } else {
            self.0.push((action, binding));
        }
        Ok(())
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_assignments_roundtrip_and_never_shadow_commands() {
        let mut keys = Shortcuts::default();
        let mods = gpui::Modifiers::default();
        keys.bind_obs("OBS.StartRecording", "f9", mods).unwrap();
        assert!(keys.bind_obs("OBS.StopRecording", "f9", mods).is_err());
        assert!(keys.bind_obs("OBS.StopRecording", "f5", mods).is_err());
        assert!(keys.rebind(Action::Undo, "f9", mods).is_err());
        assert!(!keys.speaker_key_available("F9".parse().unwrap()));
        let mut loaded = Shortcuts::from_json(&keys.to_json().unwrap()).unwrap();
        assert_eq!(loaded.obs_for("f9", mods), Some("OBS.StartRecording"));
        loaded.set_obs("OBS.StartRecording", None).unwrap();
        assert_eq!(loaded.obs_for("f9", mods), None);
        assert!(loaded.rebind(Action::Undo, "f9", mods).is_ok());
    }

    #[test]
    fn parses_custom_keys_and_rejects_duplicate_or_invalid_bindings() {
        let mut json = serde_json::json!({"undo":"Ctrl+U"});
        assert!(Shortcuts::from_json(&serde_json::to_vec(&json).unwrap()).is_ok());
        json["redo"] = serde_json::Value::String("Ctrl+U".into());
        assert!(Shortcuts::from_json(&serde_json::to_vec(&json).unwrap()).unwrap_err().contains("Duplicate"));
        json["redo"] = serde_json::Value::String("Ctrl++R".into());
        assert!(Shortcuts::from_json(&serde_json::to_vec(&json).unwrap()).is_err());
        json["undo"] = serde_json::Value::String("Ctrl+S".into());
        assert!(Shortcuts::from_json(&serde_json::to_vec(&json).unwrap()).unwrap_err().contains("reserved"));
    }

    #[test]
    fn speaker_keys_follow_the_project_not_the_active_scene_and_never_shadow_commands() {
        let mut project = crate::document::Project::sample();
        project.voice_characters = serde_json::from_str(r#"{"A":{"style":1,"defaults":{"shortcut":"Control+2"}},"B":3}"#).unwrap();
        project.additional_scenes.push(crate::document::Project::sample());
        crate::swap_scene_timeline(&mut project, 1);
        let mut project: crate::document::Project = serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        let ctrl = gpui::Modifiers::secondary_key();
        let bindings = Shortcuts::default();
        assert_eq!(bindings.speaker_for(&project, "2", ctrl).map(String::as_str), Some("A"));
        assert_eq!(bindings.speaker_for(&project, "2", Default::default()), None);
        assert_eq!(bindings.speaker_for(&project, "2", gpui::Modifiers { shift: true, ..ctrl }), None);
        let custom = Shortcuts::from_json(br#"{"undo":"Ctrl+2"}"#).unwrap();
        assert_eq!(custom.speaker_for(&project, "2", ctrl), None);
        project.voice_characters.insert("B".into(), project.voice_characters["A"].clone());
        assert_eq!(bindings.speaker_for(&project, "2", ctrl), None);
        for key in ["Ctrl+S", "Ctrl+D", "Ctrl+Shift+C", "Ctrl+M", "Alt+T", "F5"] {
            assert!(!bindings.speaker_key_available(key.parse().unwrap()), "{key}");
        }
        for key in ["a", "Shift+1", "F0", "F25", "Ctrl+Ctrl+1", "Ctrl+Enter"] {
            assert!(key.parse::<SpeakerKey>().is_err(), "{key}");
        }
        assert_eq!("alt+shift+f24".parse::<SpeakerKey>().unwrap().label(), "Shift+Alt+F24");
        for (label, code, bits) in [("F1", 90, 0), ("Shift+Alt+F24", 113, 5), ("Ctrl+Z", 69, 2), ("Alt+0", 34, 1)] {
            let key = label.parse::<SpeakerKey>().unwrap();
            assert_eq!(key.wpf(), (code, bits));
            assert_eq!(SpeakerKey::from_wpf(code, bits), Some(key));
        }
        assert_eq!(SpeakerKey::from_wpf(114, 0), None);
    }

    #[test]
    fn existing_custom_bindings_take_priority_over_new_transport_defaults() {
        let old = Shortcuts::from_json(br#"{"undo":"Ctrl+.","split":"F5"}"#).unwrap();
        let saved = Shortcuts::from_json(&old.to_json().unwrap()).unwrap();
        assert_eq!(saved.label(Action::Undo), "Ctrl+.");
        assert_eq!(saved.label(Action::Faster), "");
        assert_eq!(saved.action_for("f5", Default::default()), Some(Action::Split));
        assert_eq!(saved.label(Action::ReloadPlayer), "");
        assert_eq!(saved.label(Action::Slower), "Ctrl+,");
        assert!(Shortcuts::from_json(br#"{"preview_slower":"Ctrl+Z"}"#).is_err());
    }

    #[test]
    fn rebinding_reports_conflicts_and_reset_restores_defaults() {
        let mut shortcuts = Shortcuts::default();
        let ctrl = gpui::Modifiers::secondary_key();
        assert!(shortcuts.rebind(Action::Undo, "x", ctrl).unwrap_err().contains("切り取り"));
        shortcuts.rebind(Action::Undo, "u", ctrl).unwrap();
        assert!(shortcuts.rebind(Action::Redo, "u", ctrl).unwrap_err().contains("元に戻す"));
        assert!(shortcuts.rebind(Action::Undo, "s", ctrl).unwrap_err().contains("予約キー"));
        let loaded = Shortcuts::from_json(&shortcuts.to_json().unwrap()).unwrap();
        assert_eq!(loaded.action_for("u", ctrl), Some(Action::Undo));
        assert_eq!(loaded.action_for("z", ctrl), None);
        assert_eq!(Shortcuts::default().action_for("z", ctrl), Some(Action::Undo));
    }

    #[test]
    fn defaults_match_documented_bindings_and_format_labels() {
        let shortcuts = Shortcuts::default();
        assert_eq!(shortcuts.label(Action::Undo), "Ctrl+Z");
        assert_eq!(shortcuts.label(Action::Split), "Ctrl+B");
        assert_eq!(shortcuts.label(Action::SplitAllTracks), "Ctrl+Shift+B");
        assert_eq!(Shortcuts::from_json_or_default(b"invalid").label(Action::Undo), "Ctrl+Z");
        assert_eq!(Shortcuts::from_json(&shortcuts.to_json().unwrap()).unwrap().label(Action::Undo), "Ctrl+Z");
    }
}
