use crate::document::{clip, track, ClipKind, Project, TrackKind};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, BTreeSet}, fs::File, path::Path, process::Command};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExpressionLibrary {
    presets: Vec<ExpressionPreset>,
    #[serde(default)]
    manual: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExpressionPreset {
    pub name: String,
    layers: BTreeMap<String, bool>,
}

impl ExpressionLibrary {

    pub(crate) fn save(&mut self, name: impl Into<String>, project: &Project) -> Result<(), String> {
        let name = name.into().trim().to_owned();
        if name.is_empty() { return Err("表情プリセット名が空です".into()); }
        let mut layers = BTreeMap::new();
        for index in psd_layer_indices(project) {
            let track = &project.tracks[index];
            if layers.insert(track.name.clone(), track.visible).is_some() {
                return Err(format!("PSD の同名レイヤーを識別できません: {}", track.name));
            }
        }
        if layers.is_empty() { return Err("PSD レイヤーがありません".into()); }
        let preset = ExpressionPreset { name: name.clone(), layers };
        if let Some(existing) = self.presets.iter_mut().find(|preset| preset.name == name) {
            *existing = preset;
        } else {
            self.presets.push(preset);
        }
        Ok(())
    }

    pub(crate) fn apply(&self, name: &str, project: &mut Project) -> Result<(), String> {
        let preset = self.presets.iter().find(|preset| preset.name == name)
            .ok_or_else(|| format!("表情プリセットがありません: {name}"))?;
        let indices = psd_layer_indices(project);
        let current: BTreeSet<_> = indices.iter().map(|&index| project.tracks[index].name.as_str()).collect();
        if current.len() != indices.len() { return Err("PSD の同名レイヤーを識別できません".into()); }
        let missing: Vec<_> = preset.layers.keys().filter(|name| !current.contains(name.as_str())).cloned().collect();
        if !missing.is_empty() { return Err(format!("PSD の欠落パーツ: {}", missing.join("、"))); }
        for index in indices {
            let track = &mut project.tracks[index];
            if !self.manual.contains(&track.name) {
                if let Some(visible) = preset.layers.get(&track.name) { track.visible = *visible; }
            }
        }
        Ok(())
    }

    pub(crate) fn set_manual(&mut self, layer_path: &str, fixed: bool) {
        if fixed { self.manual.insert(layer_path.to_owned()); }
        else { self.manual.remove(layer_path); }
    }
}

fn layer_path(source: Option<&str>) -> Option<&Path> {
    let path = Path::new(source?);
    let number = path.file_name()?.to_str()?.strip_prefix("layer-")?.strip_suffix(".png")?;
    let number = number.strip_prefix("id-").unwrap_or(number);
    (path.parent()?.extension()? == "assets" && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())).then_some(path)
}

fn psd_layer_indices(project: &Project) -> Vec<usize> {
    project.tracks.iter().enumerate().filter_map(|(index, track)| {
        track.clips.iter().any(|clip| layer_path(clip.source.as_deref()).is_some()).then_some(index)
    }).collect()
}

mod layers;

pub(crate) fn import(input: &Path, assets: &Path) -> Result<Project, String> {
    let input = input.canonicalize().map_err(|e| e.to_string())?;
    let identify = Command::new("magick").arg("identify").arg("-ping")
        .arg("-format").arg("%s\t%[label]\t%wx%h%X%Y\n").arg(&input)
        .output().map_err(|e| format!("cannot run ImageMagick magick: {e}"))?;
    if !identify.status.success() { return Err(format!("cannot read PSD: {}", String::from_utf8_lossy(&identify.stderr).trim())); }
    let text = String::from_utf8(identify.stdout).map_err(|e| format!("invalid ImageMagick metadata: {e}"))?;
    let layers: Vec<_> = text.lines().filter_map(|line| {
        let mut fields = line.splitn(3, '\t');
        Some((fields.next()?.parse::<usize>().ok()?, fields.next()?.to_owned(), fields.next()?.to_owned()))
    }).collect();
    if layers.is_empty() { return Err("PSD contains no readable layers".into()); }
    let records = layers::read(&mut File::open(&input).map_err(|e| format!("cannot open PSD: {e}"))?)?;
    let drawable: Vec<_> = records.iter().filter(|r| r.section.unwrap_or(0) == 0).collect();
    let count = layers.len().saturating_sub(1);
    if !records.is_empty() && count != records.len() && count != drawable.len() {
        return Err("PSD のレイヤーと抽出画像を対応付けられません".into());
    }
    let (w, h, _, _) = parse_page(&layers[0].2)?;
    let mut project = crate::empty_timeline(input.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        [w, h], [30, 1], 0xff000000, 48000);
    project.tracks.clear();
    for (idx, (scene, label, page)) in layers.iter().skip(usize::from(layers.len() > 1)).enumerate() {
        let (width, height, x, y) = parse_page(page)?;
        let record = if count == records.len() { records.get(idx) } else { drawable.get(idx).copied() };
        if record.is_some_and(|r| r.section.unwrap_or(0) != 0) { continue; }
        let filename = record.and_then(|r| r.id).map_or_else(|| format!("layer-{idx:04}.png"), |id| format!("layer-id-{id}.png"));
        let path = assets.join(filename);
        if path.exists() { return Err("PSD のレイヤー ID が重複しています".into()); }
        let mut frame = input.as_os_str().to_os_string();
        frame.push(format!("[{scene}]"));
        let result = Command::new("magick").arg(frame).arg("+repage").arg(&path)
            .output().map_err(|e| format!("cannot run ImageMagick magick: {e}"))?;
        if !result.status.success() { return Err(format!("cannot extract PSD layer {scene}: {}", String::from_utf8_lossy(&result.stderr).trim())); }
        let name = record.map(|r| r.name.as_str()).filter(|n| !n.is_empty())
            .unwrap_or_else(|| if label.is_empty() { "" } else { label }).to_owned();
        let name = if name.is_empty() { format!("Layer {}", idx + 1) } else { name };
        let mut item = clip(idx as u64 + 1, name.clone(), 0, 150, ClipKind::Image);
        item.native_image_size = true;
        item.source = Some(path.to_string_lossy().into_owned());
        item.position_x = x as f32 + width as f32 / 2. - project.width as f32 / 2.;
        item.position_y = y as f32 + height as f32 / 2. - project.height as f32 / 2.;
        item.scale = 100.0;
        let mut layer = track(idx as u64 + 1, &name, TrackKind::Video, vec![item]);
        layer.visible = record.is_none_or(|r| r.visible);
        project.tracks.push(layer);
    }
    Ok(project)
}

/// Re-extract PSD layers while retaining edits on layers that still exist.
pub(crate) fn refresh(project: &mut Project, input: &Path, assets: &Path) -> Result<(), String> {
    refresh_layers(project, import(input, assets)?)
}

fn refresh_layers(project: &mut Project, updated: Project) -> Result<(), String> {
    if (project.width, project.height) != (updated.width, updated.height) {
        return Err("PSD のキャンバス寸法が変わっています。新規変換してください。".into());
    }
    let key = |name: &str, path: &Path| {
        path.file_name().and_then(|s| s.to_str()).filter(|s| s.starts_with("layer-id-"))
            .map_or_else(|| format!("name:{name}"), str::to_owned)
    };
    let mut by_name = std::collections::HashMap::new();
    for layer in updated.tracks {
        let source = layer.clips.into_iter().next().unwrap().source;
        let identifier = key(&layer.name, Path::new(source.as_deref().unwrap()));
        if by_name.insert(identifier, source).is_some() {
            return Err(format!("PSD の同名レイヤーを識別できません: {}", layer.name));
        }
    }
    let mut changes = Vec::new();
    let mut missing = Vec::new();
    let mut extraction = None;
    let tracks = project.tracks.iter_mut()
        .chain(project.additional_scenes.iter_mut().flat_map(|scene| &mut scene.tracks));
    for clip in tracks.flat_map(|track| &mut track.clips) {
        let Some(path) = layer_path(clip.source.as_deref()) else { continue };
        let directory = path.parent().unwrap();
        if extraction.get_or_insert_with(|| directory.to_owned()).as_path() != directory {
            return Err("複数の PSD 抽出先があるため更新対象を識別できません".into());
        }
        if let Some(new) = by_name.get(&key(&clip.name, path)) { changes.push((clip, new)); }
        else { missing.push(clip.name.clone()); }
    }
    if !missing.is_empty() { return Err(format!("PSD の欠落パーツ: {}", missing.join("、"))); }
    if changes.is_empty() { return Err("更新対象の PSD パーツがありません".into()); }
    for (clip, source) in changes { clip.source.clone_from(source); }
    Ok(())
}

#[cfg(test)]
mod expression_tests {
    use super::*;
    use crate::document::{track, ClipKind, TrackKind};

    fn project() -> Project {
        let mut project = crate::empty_timeline("test".into(), [10, 10], [30, 1], 0xff000000, 48_000);
        let mut layer = clip(1, "顔/口", 0, 1, ClipKind::Image);
        layer.source = Some("/tmp/test.assets/layer-id-1.png".into());
        project.tracks = vec![track(1, "顔/口", TrackKind::Video, vec![layer])];
        project
    }

    #[test]
    fn expression_library_requires_presets() {
        for json in ["{}", r#"{"manual":[]}"#, r#"{"tracks":[]}"#, r#"{"presets":[],"tracks":[]}"#] {
            assert!(serde_json::from_str::<ExpressionLibrary>(json).is_err(), "{json}");
        }
        let library: ExpressionLibrary = serde_json::from_str(
            r#"{"presets":[{"name":"笑顔","layers":{"顔/口":false}}]}"#,
        ).unwrap();
        let mut project = project();
        library.apply("笑顔", &mut project).unwrap();
        assert!(!project.tracks[0].visible);
    }

    #[test]
    fn refresh_rejects_colliding_layer_ids_across_extractions_atomically() {
        let mut root = project();
        let mut other = project();
        other.tracks[0].clips[0].source = Some("/tmp/other.assets/layer-id-1.png".into());
        root.additional_scenes.push(other);
        let mut updated = project();
        updated.tracks[0].clips[0].source = Some("/tmp/new.assets/layer-id-1.png".into());

        let error = refresh_layers(&mut root, updated).unwrap_err();
        assert!(error.contains("複数の PSD"));
        assert_eq!(root.tracks[0].clips[0].source.as_deref(), Some("/tmp/test.assets/layer-id-1.png"));
        assert_eq!(root.additional_scenes[0].tracks[0].clips[0].source.as_deref(), Some("/tmp/other.assets/layer-id-1.png"));
    }

    #[test]
    fn refresh_updates_all_scenes_but_not_unrelated_images() {
        let mut root = project();
        let mut scene = project();
        scene.tracks[0].clips[0].position_x = 42.;
        let mut unrelated = clip(2, "顔/口", 1, 1, ClipKind::Image);
        unrelated.source = Some("/tmp/photos/layer-id-1.png".into());
        scene.tracks[0].clips.push(unrelated);
        root.additional_scenes.push(scene);
        let mut updated = project();
        let new = "/tmp/new.assets/layer-id-1.png";
        updated.tracks[0].clips[0].source = Some(new.into());

        refresh_layers(&mut root, updated).unwrap();
        assert_eq!(root.tracks[0].clips[0].source.as_deref(), Some(new));
        let clips = &root.additional_scenes[0].tracks[0].clips;
        assert_eq!(clips[0].source.as_deref(), Some(new));
        assert_eq!(clips[0].position_x, 42.);
        assert_eq!(clips[1].source.as_deref(), Some("/tmp/photos/layer-id-1.png"));
    }

    #[test]
    fn presets_restore_visibility_and_preserve_manual_layers() {
        let mut project = project();
        let mut library = ExpressionLibrary::default();
        library.save("笑顔", &project).unwrap();
        project.tracks[0].visible = false;
        library.set_manual("顔/口", true);
        library.apply("笑顔", &mut project).unwrap();
        assert!(!project.tracks[0].visible);
        library.set_manual("顔/口", false);
        library.apply("笑顔", &mut project).unwrap();
        assert!(project.tracks[0].visible);
        let mut other = crate::document::track(2, "ordinary", TrackKind::Video, Vec::new());
        other.visible = false;
        project.tracks.push(other);
        project.tracks[1].visible = true;
        library.apply("笑顔", &mut project).unwrap();
        assert!(project.tracks[1].visible);
    }
}

fn parse_page(page: &str) -> Result<(u32, u32, i32, i32), String> {
    let invalid = || format!("unsupported PSD geometry: {page}");
    let geometry = page.find(['+', '-']).ok_or_else(invalid)?;
    let (w, h) = page[..geometry].split_once('x').ok_or_else(invalid)?;
    let offset = &page[geometry..];
    let second = offset[1..].find(['+', '-']).map(|i| i + 1).ok_or_else(invalid)?;
    let x = &offset[..second];
    let y = &offset[second..];
    Ok((w.parse().map_err(|_| invalid())?, h.parse().map_err(|_| invalid())?,
        x.parse().map_err(|_| invalid())?, y.parse().map_err(|_| invalid())?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_layer_geometry() {
        assert_eq!(parse_page("20x30+4+5").unwrap(), (20, 30, 4, 5));
        assert_eq!(parse_page("20x30+4-5").unwrap(), (20, 30, 4, -5));
        assert_eq!(parse_page("20x30-4+5").unwrap(), (20, 30, -4, 5));
        assert_eq!(parse_page("20x30-4-5").unwrap(), (20, 30, -4, -5));
        assert!(parse_page("bad").is_err());
    }
}
