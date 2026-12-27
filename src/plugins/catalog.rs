use super::{Plugin, registry};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

const DEFAULT_CATALOG: &str = "https://raw.githubusercontent.com/code-onigiri/SVVM/main/plugins/catalog.json";
const MAX_CATALOG_BYTES: usize = 1024 * 1024;
const MAX_PLUGIN_BYTES: usize = 64 * 1024 * 1024;

// Keep SDK examples usable offline; updated versions still come from the catalog.
const EXAMPLES: &[&[u8]] = include!(concat!(env!("OUT_DIR"), "/dist.rs"));

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    #[serde(default)]
    pub category: String,
    pub url: String,
    pub sha256: String,
    #[serde(skip)]
    source_dir: Option<PathBuf>,
}


pub(crate) fn is_newer(candidate: &str, installed: &str) -> bool {
    fn parse(value: &str) -> Option<(Vec<u64>, Option<&str>)> {
        let (core, prerelease) = value.split_once('-').map_or((value, None), |(a, b)| (a, Some(b)));
        let parts = core.split('.').map(str::parse).collect::<Result<Vec<_>, _>>().ok()?;
        (!parts.is_empty()).then_some((parts, prerelease))
    }
    let (Some((mut new, new_pre)), Some((mut old, old_pre))) = (parse(candidate), parse(installed)) else {
        return false;
    };
    let width = new.len().max(old.len());
    new.resize(width, 0);
    old.resize(width, 0);
    if new != old {
        return new > old;
    }
    match (new_pre, old_pre) {
        (None, Some(_)) => true,
        (Some(new), Some(old)) => prerelease_cmp(new, old).is_gt(),
        _ => false,
    }
}

fn prerelease_cmp(new: &str, old: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    for (new, old) in new.split('.').zip(old.split('.')) {
        let ordering = match (new.parse::<u64>(), old.parse::<u64>()) {
            (Ok(new), Ok(old)) => new.cmp(&old),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => new.cmp(old),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    new.split('.').count().cmp(&old.split('.').count())
}
pub(crate) fn load() -> Result<Vec<Entry>, String> {
    let override_value = std::env::var("SVVM_PLUGIN_CATALOG").ok();
    let (bytes, local_dir) = match override_value.as_deref() {
        Some(value) if value.starts_with("https://") => (fetch(value, MAX_CATALOG_BYTES)?, None),
        Some(value) => {
            let path = Path::new(value);
            if !path.is_absolute() {
                return Err("SVVM_PLUGIN_CATALOG must be an absolute path or HTTPS URL".into());
            }
            (
                read_limited(path, MAX_CATALOG_BYTES)?,
                path.parent().map(Path::to_path_buf),
            )
        }
        None => match fetch(DEFAULT_CATALOG, MAX_CATALOG_BYTES) {
            Ok(bytes) => (bytes, None),
            Err(_) => (include_str!("../../plugins/catalog.json").as_bytes().to_vec(), None),
        },
    };
    let mut entries: Vec<Entry> =
        serde_json::from_slice(&bytes).map_err(|e| format!("無効なプラグインカタログ: {e}"))?;
    // The published catalog can lag the local release. Respect explicit private catalogs.
    if override_value.is_none() {
        let bundled: Vec<Entry> = serde_json::from_str(include_str!("../../plugins/catalog.json"))
            .map_err(|e| e.to_string())?;
        for item in bundled {
            if !entries.iter().any(|entry| entry.id == item.id) {
                entries.push(item);
            }
        }
    }
    for entry in &mut entries {
        entry.source_dir.clone_from(&local_dir);
        if entry.category.is_empty() {
            entry.category = match entry.id.as_str() {
                "org.svvm.espeak" => "音声合成",
                "org.svvm.glow" | "org.svvm.stylize" | "org.svvm.optics" | "org.svvm.wipes"
                | "org.svvm.atmosphere" | "org.svvm.glass" | "org.svvm.print" => "映像効果",
                "org.svvm.waves" | "org.svvm.backdrops" => "映像素材",
                "org.svvm.quickstart" | "org.svvm.lua-captions" | "org.svvm.wasm-title" => "編集",
                "org.svvm.wavgain" => "音声処理",
                _ => "その他",
            }
            .into();
        }
    }
    Ok(entries)
}

pub(crate) fn install(entry: &Entry) -> Result<Plugin, String> {
    if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("カタログのSHA-256チェックサムが無効です".into());
    }
    if let Some(bytes) = EXAMPLES.iter().find(|b| checksum_matches(b, &entry.sha256)) {
        return registry::install_bytes(bytes, Some((&entry.id, &entry.version)));
    }
    let bytes = if entry.url.starts_with("https://") {
        fetch(&entry.url, MAX_PLUGIN_BYTES)?
    } else {
        let catalog = entry
            .source_dir
            .as_ref()
            .ok_or("ローカルファイルはローカルカタログでのみ利用できます")?;
        let path = Path::new(&entry.url);
        read_limited(
            &if path.is_absolute() {
                path.to_path_buf()
            } else {
                catalog.join(path)
            },
            MAX_PLUGIN_BYTES,
        )?
    };
    if !checksum_matches(&bytes, &entry.sha256) {
        return Err(format!("プラグイン {} のSHA-256が一致しません", entry.id));
    }
    registry::install_bytes(&bytes, Some((&entry.id, &entry.version)))
}

fn checksum_matches(bytes: &[u8], expected: &str) -> bool {
    expected.len() == 64
        && expected.bytes().all(|b| b.is_ascii_hexdigit())
        && format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(expected)
}

fn fetch(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err("プラグインURLはHTTPSである必要があります".into());
    }
    let mut child = Command::new("curl")
        .args([
            "--disable",
            "--globoff",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto-redir",
            "=https",
            "--max-time",
            "15",
            "--max-filesize",
        ])
        .arg(limit.to_string())
        .arg(url)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("curlを起動できません: {e}"))?;
    let mut bytes = Vec::with_capacity(limit.min(64 * 1024));
    child
        .stdout
        .take()
        .unwrap()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("HTTPSダウンロードを読み込めません: {e}"))?;
    if bytes.len() > limit {
        let _ = child.kill();
        let _ = child.wait();
        return Err("ダウンロードサイズが上限を超えています".into());
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("curlの終了を待てません: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "HTTPSダウンロードに失敗しました: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(bytes)
}

fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("{}を開けません: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}を読み込めません: {e}", path.display()))?;
    if bytes.len() > limit {
        return Err("ファイルサイズが上限を超えています".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_catalog_keeps_downloads_and_distinguishes_mixed_runtimes() {
        let legacy: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../plugins/catalog.json")).unwrap();
        let extended: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../plugins/catalog-v2.json")).unwrap();
        assert_eq!(legacy.len(), extended.len());
        for item in legacy {
            let entry = extended.iter().find(|e| e["id"] == item["id"]).unwrap();
            for (key, value) in item.as_object().unwrap() {
                assert_eq!(&entry[key], value);
            }
            assert!(entry["platforms"].as_array().is_some_and(|p| !p.is_empty()));
        }
        let studio = extended.iter().find(|e| e["id"] == "org.svvm.studio").unwrap();
        assert_eq!(studio["runtimes"], serde_json::json!(["lua", "wgsl"]));
    }

    #[test]
    fn offline_examples_match_their_manifests() {
        let entries: Vec<Entry> = serde_json::from_str(include_str!("../../plugins/catalog.json")).unwrap();
        for bytes in EXAMPLES {
            let entry = entries.iter().find(|e| checksum_matches(bytes, &e.sha256)).unwrap();
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            let mut text = String::new();
            archive
                .by_name("plugin.toml")
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            let manifest = super::super::parse_manifest(&text).unwrap();
            assert_eq!(manifest.plugin.id, entry.id);
            assert_eq!(manifest.plugin.version, entry.version);
            for cmd in manifest.commands {
                let file = archive.by_name(&cmd.entry).unwrap();
                if cmd.kind == "external" {
                    assert_ne!(file.unix_mode().unwrap() & 0o111, 0);
                }
            }
        }
    }

    #[test]
    fn version_comparison_only_marks_forward_releases() {
        assert!(is_newer("1.2.0", "1.1.9"));
        assert!(is_newer("1.2", "1.2.0-rc.1"));
        assert!(is_newer("1.0.0-rc.2", "1.0.0-rc.1"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("v2.0.0", "1.0.0"));
        assert!(!is_newer("1.0.0-rc.1", "1.0.0-rc.2"));
        assert!(is_newer("1.0.0-rc.10", "1.0.0-rc.2"));
        assert!(is_newer("1.0.0-beta.1", "1.0.0-alpha.1"));
    }

    #[test]
    fn checksum_verifies_exact_bytes_and_hex_shape() {
        let bytes = b"plugin archive";
        let digest = format!("{:x}", Sha256::digest(bytes));
        assert!(checksum_matches(bytes, &digest));
        assert!(checksum_matches(bytes, &digest.to_uppercase()));
        assert!(!checksum_matches(b"different", &digest));
        assert!(!checksum_matches(bytes, "not-a-checksum"));
    }
}
