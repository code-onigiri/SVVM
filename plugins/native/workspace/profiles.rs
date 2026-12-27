use crate::plugins;
pub(crate) use plugins::inspector::{Layout, Profile, Transform};
use std::{fs, io::Read, path::Path};

const MAX_ENTRIES: usize = 128;
const MAX_BYTES: usize = 4096;

pub(crate) struct Catalog {
    pub(crate) profiles: Vec<Profile>,
}

impl Catalog {
    pub(crate) fn from_plugins(installed: &[plugins::Plugin]) -> Self {
        let mut catalog = Self::builtins();
        if !plugins::safe_mode() {
            for plugin in installed.iter().filter(|p| p.enabled) {
                if let Some(profile) = &plugin.manifest.inspector
                    && !catalog.profiles.iter().any(|p| p.id == profile.id) {
                    catalog.profiles.push(profile.clone());
                }
            }
            if let Ok(root) = plugins::data_root() { catalog.load_dir(&root.join("profiles")); }
        }
        catalog
    }

    pub(crate) fn index(&self, id: &str) -> usize {
        self.profiles.iter().position(|profile| profile.id == id).unwrap_or(0)
    }

    fn builtins() -> Self {
        let mut catalog = Self { profiles: Vec::new() };
        catalog.add(include_str!("../../profiles/native.toml")).expect("invalid fallback inspector profile");
        if let Ok(path) = plugins::assets() {
            catalog.load_dir(&path.join("profiles"));
            catalog.profiles[1..].sort_by_key(|p| p.order);
        }
        catalog
    }

    fn load_dir(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut paths: Vec<_> = entries.take(MAX_ENTRIES).flatten()
            .filter(|entry| entry.file_type().is_ok_and(|ty| ty.is_file()))
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        // Earlier filenames win duplicate IDs; built-ins always win.
        paths.sort_unstable();
        let mut text = String::new();
        for path in paths {
            text.clear();
            let result = fs::File::open(&path)
                .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_string(&mut text))
                .map_err(|err| err.to_string())
                .and_then(|_| self.add(&text));
            if let Err(err) = result {
                eprintln!("{}: {err}", path.display());
            }
        }
    }

    fn add(&mut self, text: &str) -> Result<(), String> {
        if text.len() > MAX_BYTES {
            return Err("inspector profile too large".into());
        }
        let profile: Profile = toml::from_str(text).map_err(|err| err.to_string())?;
        profile.validate()?;
        if !profile.actions.is_empty() || self.profiles.iter().any(|p| p.id == profile.id) {
            return Err(format!("duplicate ID or unowned actions: {:?}", profile.id));
        }
        self.profiles.push(profile);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUSTOM: &str = "id = 'org.example.custom'\nlabel = '縦並び'\nlayout = 'stacked'\ntop_left = true\n";

    #[test]
    fn duplicate_ids_cannot_replace_builtins_or_earlier_profiles() {
        let mut catalog = Catalog::builtins();
        assert!(catalog.add(&CUSTOM.replace("org.example.custom", "native")).is_err());
        catalog.add(CUSTOM).unwrap();
        assert!(catalog.add(&CUSTOM.replace("stacked", "paired")).is_err());
        let custom = &catalog.profiles[catalog.index("org.example.custom")];
        assert_eq!(custom.layout, Layout::Stacked);
        assert!(custom.top_left);
        assert!(!custom.key_navigation());
        assert!(!custom.key_edit());
        assert!(custom.properties().contains(&Transform::Z));
        let fallback = &catalog.profiles[catalog.index("missing")];
        assert_eq!(fallback.layout, Layout::Native);
        assert!(!fallback.top_left);
    }

    #[test]
    fn profile_controls_and_transform_order_are_independent_of_layout() {
        let mut catalog = Catalog::builtins();
        catalog.add(&format!("{CUSTOM}key_navigation = true\nkey_edit = false\nproperties = ['z', 'x']")).unwrap();
        let profile = &catalog.profiles[catalog.index("org.example.custom")];
        assert!(profile.key_navigation());
        assert!(!profile.key_edit());
        assert_eq!(profile.properties(), &[Transform::Z, Transform::X]);
    }

    #[test]
    fn malformed_profiles_do_not_reserve_an_id() {
        let mut catalog = Catalog::builtins();
        for invalid in [
            CUSTOM.replace("org.example.custom", "../bad"),
            CUSTOM.replace("縦並び", "   "),
            CUSTOM.replace("stacked", "unknown"),
            format!("{CUSTOM}script = 'run'"),
            format!("{CUSTOM}timeline = ['zoom', 'zoom']"),
            format!("{CUSTOM}preview = []"),
            format!("{CUSTOM}menus = ['file','edit','layout','tools','tools']"),
            format!("{CUSTOM}properties = ['x', 'z', 'x']"),
            format!("{CUSTOM}properties = ['unknown']"),
            format!("{CUSTOM}#{}", "x".repeat(MAX_BYTES)),
        ] {
            assert!(catalog.add(&invalid).is_err());
        }
        catalog.add(CUSTOM).unwrap();
    }
}
