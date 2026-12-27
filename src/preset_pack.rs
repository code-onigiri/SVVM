use crate::{document::{TextBorderJoin, TextDropShadow, TextOuterOutline, TextShadow, TextStyle}, workspace::Workspace};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io::{self, Read, Write}, path::{Path, PathBuf}};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Look {
    pub name: String,
    pub category: String,
    pub fill: String,
    pub outline: String,
    pub outline_width: u16,
    #[serde(default)]
    pub border_join: TextBorderJoin,
    pub shadow: Option<TextShadow>,
    pub outer_outline: Option<TextOuterOutline>,
    pub drop_shadow: Option<TextDropShadow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack { version: u8, styles: Vec<Look> }

const LIMIT: u64 = 1024 * 1024;

fn validate(styles: &[Look]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    let label = |s: &str| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
    if styles.len() > 512 { return Err("1パックに登録できる書式は512件までです".into()); }
    for look in styles {
        let style = TextStyle { outline_width: look.outline_width, shadow: look.shadow,
            outer_outline: look.outer_outline, drop_shadow: look.drop_shadow, ..Default::default() };
        if !label(&look.name) || !label(&look.category) || !style.validate() || look.outline.len() != 7
            || crate::ymmp::parse_argb_hex(&look.fill).is_none() || crate::ymmp::parse_argb_hex(&look.outline).is_none() {
            return Err("プリセットの名前・カテゴリ・色・装飾の値を確認してください".into());
        }
        if !names.insert((&look.category, &look.name)) {
            return Err(format!("{} に同名のプリセットがあります：{}", look.category, look.name));
        }
    }
    Ok(())
}

fn read(path: &Path) -> Result<Vec<Look>, String> {
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > LIMIT { return Err("1 MiB 以下の JSON ファイルを選んでください".into()); }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut pack: Pack = serde_json::from_reader(file.take(LIMIT + 1)).map_err(|e| e.to_string())?;
    for look in &mut pack.styles {
        if look.outline.len() == 9 && look.outline.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("#ff")) {
            look.outline.replace_range(1..3, "");
        }
    }
    if pack.version != 1 { return Err("未対応のプリセット形式です".into()); }
    validate(&pack.styles)?;
    Ok(pack.styles)
}

fn templates(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let root = dir.join("templates");
    match root.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Ok(m) if m.is_dir() => (),
        _ => return Err("invalid templates directory".into()),
    }
    let mut paths = Vec::new();
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() || path.extension().is_none_or(|e| e != "svvmt") {
            return Err("templates には .svvmt ファイルのみ置けます".into());
        }
        crate::clip_template::validate_pack_template(&path)?;
        paths.push(path);
    }
    paths.sort();
    Ok(paths)
}

pub(crate) fn validate_plugin(dir: &Path) -> Result<(), String> {
    let styles = read(&dir.join("presets.json"))?;
    let nodes=crate::preview_position::validate_node_pack(dir)?;
    if templates(dir)?.is_empty() && styles.is_empty() && !nodes { return Err("空のプリセットパックです".into()); }
    Ok(())
}

fn packs() -> Result<impl Iterator<Item = crate::plugins::Plugin>, String> {
    Ok(crate::plugins::registry::list()?.into_iter().filter(|p| p.enabled && p.manifest.plugin.capabilities.iter().any(|c| c == "presets")))
}

pub(crate) fn template_paths() -> Vec<PathBuf> {
    packs().into_iter().flatten().filter_map(|p| templates(&p.dir).ok()).flatten().collect()
}

// Source, category and name identify favorites independently of plugin load order.
type Key = (String, String, String);
pub(crate) struct Library {
    pub looks: Vec<Look>,
    sources: Vec<String>,
    favorites: BTreeSet<Key>,
    config: Option<PathBuf>,
}

impl Default for Library {
    fn default() -> Self {
        let pack: Pack = serde_json::from_str(include_str!("presets.json")).expect("bundled caption presets");
        Self { sources: vec!["builtin".into(); pack.styles.len()], looks: pack.styles, favorites: BTreeSet::new(), config: None }
    }
}

impl Library {
    pub fn load() -> Result<Self, String> {
        let mut lib = Self::default();
        for plugin in packs()? {
            let styles = read(&plugin.dir.join("presets.json"))?;
            lib.sources.extend(std::iter::repeat_n(format!("plugin:{}", plugin.manifest.plugin.id), styles.len()));
            lib.looks.extend(styles);
        }
        if let Some(path) = crate::workspace::config_path() {
            lib.load_personal(path.with_file_name("caption-presets.json"))?;
        }
        Ok(lib)
    }

    fn load_personal(&mut self, path: PathBuf) -> Result<(), String> {
        if path.try_exists().map_err(|e| e.to_string())? { self.looks.extend(read(&path)?); }
        let favorites = path.with_file_name("caption-favorites.json");
        if favorites.try_exists().map_err(|e| e.to_string())? {
            self.favorites = serde_json::from_slice(&fs::read(favorites).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        }
        self.config = Some(path);
        Ok(())
    }

    fn path(&self) -> Result<&Path, String> { self.config.as_deref().ok_or_else(|| "設定フォルダーを利用できません".into()) }
    pub fn local(&self, i: usize) -> bool { (self.sources.len()..self.looks.len()).contains(&i) }
    fn key(&self, i: usize) -> Key {
        let look = &self.looks[i];
        (self.sources.get(i).cloned().unwrap_or_else(|| "personal".into()), look.category.clone(), look.name.clone())
    }
    pub fn favorite(&self, i: usize) -> bool { !self.favorites.is_empty() && self.favorites.contains(&self.key(i)) }
    pub fn toggle(&mut self, i: usize) -> Result<(), String> {
        let mut next = self.favorites.clone();
        let key = self.key(i);
        if !next.remove(&key) { next.insert(key); }
        let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        Workspace::write_config(&self.path()?.with_file_name("caption-favorites.json"), &bytes).map_err(|e| e.to_string())?;
        self.favorites = next;
        Ok(())
    }

    fn encoded(&self) -> Result<Vec<u8>, String> {
        let styles = &self.looks[self.sources.len()..];
        validate(styles)?;
        #[derive(Serialize)]
        struct Output<'a> { version: u8, styles: &'a [Look] }
        serde_json::to_vec_pretty(&Output { version: 1, styles }).map_err(|e| e.to_string())
    }
    fn persist(&self) -> Result<(), String> {
        Workspace::write_config(self.path()?, &self.encoded()?).map_err(|e| e.to_string())
    }
    fn append(&mut self, looks: impl IntoIterator<Item = Look>) -> Result<(), String> {
        let before = self.looks.len();
        self.looks.extend(looks);
        if let Err(e) = self.persist() { self.looks.truncate(before); return Err(e); }
        Ok(())
    }
    pub fn save(&mut self, look: Look) -> Result<(), String> { self.append([look]) }
    pub fn remove(&mut self, i: usize) -> Result<(), String> {
        if !self.local(i) { return Err("自分のプリセットだけ削除できます".into()); }
        let old = self.looks.remove(i);
        if let Err(e) = self.persist() { self.looks.insert(i, old); return Err(e); }
        Ok(())
    }
    pub fn import(&mut self, path: &Path) -> Result<(), String> {
        let styles = read(path)?;
        if styles.is_empty() { return Err("書式がありません".into()); }
        self.append(styles)
    }
    pub fn export(&self, path: &Path) -> Result<(), String> {
        if self.looks.len() == self.sources.len() { return Err("自分のプリセットを先に保存してください".into()); }
        let bytes = self.encoded()?;
        let mut file = fs::File::create_new(path).map_err(|e| e.to_string())?;
        if let Err(e) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
            let _ = fs::remove_file(path);
            return Err(e.to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_pack_personal_round_trip_and_failed_import_are_independent() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("styles.json")).unwrap();
        let path = dir.0.join("mine.json");
        let export = dir.0.join("presets.json");
        let mut lib = Library::default();
        validate(&lib.looks).unwrap();
        lib.load_personal(path.clone()).unwrap();
        lib.save(lib.looks[0].clone()).unwrap();
        lib.toggle(3).unwrap();
        lib.export(&export).unwrap();
        validate_plugin(&dir.0).unwrap();
        assert!(lib.export(&export).is_err());
        let mut restored = Library::default();
        restored.load_personal(path).unwrap();
        assert!(restored.favorite(3) && !restored.favorite(0));
        assert!(restored.import(&export).is_err());
        assert_eq!(restored.looks.len(), 4);
        assert!(restored.remove(0).is_err());
        restored.remove(3).unwrap();
        restored.import(&export).unwrap();
        fs::remove_file(&export).unwrap();
        assert_eq!(restored.looks[3].outer_outline.unwrap().color_argb, 0xffff_d400);
        fs::write(&export, include_str!("presets.json").replace("#000000", "invalid")).unwrap();
        assert!(validate_plugin(&dir.0).is_err());
        assert!(restored.import(&export).is_err());
        assert_eq!(restored.looks.len(), 4);
    }
}
