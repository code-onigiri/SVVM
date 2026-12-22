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
const EXAMPLES: &[&[u8]] = &[
    include_bytes!("../../plugins/dist/org.svvm.quickstart.svvmp"),
    include_bytes!("../../plugins/dist/org.svvm.wasm-title.svvmp"),
    include_bytes!("../../plugins/dist/org.svvm.glow.svvmp"),
    include_bytes!("../../plugins/dist/org.svvm.lua-captions.svvmp"),
    include_bytes!("../../plugins/dist/org.svvm.waves.svvmp"),
    include_bytes!("../../plugins/dist/org.svvm.wavgain.svvmp"),
    include_bytes!("../../plugins/dist/org.svvm.espeak.svvmp"),
];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub url: String,
    pub sha256: String,
    #[serde(skip)]
    source_dir: Option<PathBuf>,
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
    for entry in &mut entries {
        entry.source_dir.clone_from(&local_dir);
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
    fn checksum_verifies_exact_bytes_and_hex_shape() {
        let bytes = b"plugin archive";
        let digest = format!("{:x}", Sha256::digest(bytes));
        assert!(checksum_matches(bytes, &digest));
        assert!(checksum_matches(bytes, &digest.to_uppercase()));
        assert!(!checksum_matches(b"different", &digest));
        assert!(!checksum_matches(bytes, "not-a-checksum"));
    }
}
