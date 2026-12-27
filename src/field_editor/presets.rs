use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 64 * 1024;
const MAX_PRESETS: usize = 128;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    name: String,
    points: [f32; 4],
}

const BUILT_IN: &[(&str, [f32; 4])] = &[
    ("Linear", [0.0, 0.0, 1.0, 1.0]),
    ("Ease", [0.25, 0.1, 0.25, 1.0]),
    ("Ease In", [0.42, 0.0, 1.0, 1.0]),
    ("Ease Out", [0.0, 0.0, 0.58, 1.0]),
    ("Ease In Out", [0.42, 0.0, 0.58, 1.0]),
    ("Back In", [0.36, 0.0, 0.66, -0.56]),
    ("Back Out", [0.34, 1.56, 0.64, 1.0]),
    ("Back In Out", [0.68, -0.6, 0.32, 1.6]),
];

fn path() -> Option<std::path::PathBuf> {
    crate::workspace::config_path().map(|path| path.with_file_name("bezier-presets.json"))
}

fn valid(presets: &[Preset]) -> bool {
    presets.len() <= MAX_PRESETS
        && presets.iter().all(|preset| {
            !preset.name.trim().is_empty()
                && preset.name.len() <= 128
                && !preset.name.chars().any(char::is_control)
                && svvm_core::animation::InterpolationMode::Bezier(preset.points).valid()
        })
}

fn load(path: &Path) -> Result<Vec<Preset>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err("プリセットファイルが大きすぎるか不正です。".into());
    }
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("プリセットファイルが大きすぎます。".into());
    }
    let presets: Vec<Preset> = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if !valid(&presets) {
        return Err("プリセットファイルの内容が不正です。".into());
    }
    Ok(presets)
}

pub(super) fn all() -> Vec<(String, [f32; 4])> {
    BUILT_IN
        .iter()
        .map(|(name, points)| ((*name).to_owned(), *points))
        .chain(
            path()
                .and_then(|path| load(&path).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|preset| (preset.name, preset.points)),
        )
        .collect()
}

pub(super) fn save(name: &str, points: [f32; 4]) -> Result<Vec<(String, [f32; 4])>, String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 128
        || name.chars().any(char::is_control)
        || !svvm_core::animation::InterpolationMode::Bezier(points).valid()
    {
        return Err("プリセット名または制御点が不正です。".into());
    }
    let path = path().ok_or("設定フォルダーを取得できません。")?;
    let mut saved = load(&path)?;
    if let Some(preset) = saved.iter_mut().find(|preset| preset.name == name) {
        preset.points = points;
    } else {
        if saved.len() == MAX_PRESETS {
            return Err("保存できるユーザープリセットは128件までです。".into());
        }
        saved.push(Preset {
            name: name.to_owned(),
            points,
        });
    }
    let bytes = serde_json::to_vec_pretty(&saved).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("プリセットファイルが大きすぎます。".into());
    }
    fs::create_dir_all(path.parent().ok_or("設定フォルダーを取得できません。")?)
        .map_err(|error| error.to_string())?;
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    temp.write_all(&bytes).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(BUILT_IN
        .iter()
        .map(|(name, points)| ((*name).to_owned(), *points))
        .chain(saved.into_iter().map(|preset| (preset.name, preset.points)))
        .collect())
}
