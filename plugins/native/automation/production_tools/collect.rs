use crate::{document::{EditCommand, Project}, relink};
use std::{collections::HashMap, fs, io, path::Path};

pub(super) fn save(mut project: Project, project_path: Option<&Path>, folder: &Path) -> Result<String, String> {
    let base = project_path.and_then(Path::parent).unwrap_or(Path::new(""));
    // Resolve everything before creating output: a missing input must never match a new copy.
    let assets = relink::assets(&project).into_iter().map(|asset| {
        let path = base.join(&asset.path);
        let source = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
        if !source.is_file() { return Err(format!("素材がファイルではありません：{}", path.display())); }
        Ok((asset, source))
    }).collect::<Result<Vec<_>, String>>()?;

    fs::create_dir(folder).map_err(|e| format!("新規フォルダーを作成できません：{}: {e}", folder.display()))?;
    let media = folder.join("media");
    let mut copies = HashMap::new();
    let result = (|| {
        fs::create_dir(&media).map_err(|e| e.to_string())?;
        let mut changes = Vec::new();
        for (asset, source) in assets {
            let index = copies.len() + 1;
            let copy = match copies.entry(source) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let name = Path::new(&asset.path).file_name().ok_or("素材のファイル名がありません")?;
                    let target = media.join(format!("{index:04}-{}", name.to_string_lossy()));
                    let mut input = fs::File::open(entry.key()).map_err(|e| format!("{}: {e}", asset.path))?;
                    let mut output = fs::File::create_new(&target).map_err(|e| format!("{}: {e}", target.display()))?;
                    let copy = entry.insert(target);
                    io::copy(&mut input, &mut output).map_err(|e| format!("{}: {e}", copy.display()))?;
                    copy
                }
            };
            changes.extend(asset.prepare(copy)?);
        }
        if !changes.is_empty() { project.execute(EditCommand::ReplaceMediaSources { changes })?; }
        let output = folder.join("project.json");
        project.save(&output)?;
        Ok(format!("素材 {} 件を集約しました：{}", copies.len(), output.display()))
    })();
    if result.is_err() {
        // Remove only files we created, never other files added to the folder during the copy.
        for copy in copies.values() { let _ = fs::remove_file(copy); }
        let _ = fs::remove_dir(media);
        let _ = fs::remove_dir(folder);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn collects_scenes_without_overwriting_or_confusing_same_named_files() {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("svvm-collect-{id}"));
        fs::create_dir_all(root.join("other")).unwrap();
        let original = root.join("original.json");
        let output = root.join("集約");
        let mut project = Project::sample();
        project.tracks.truncate(1);
        project.tracks[0].clips[0].source = Some("背景.png".into());
        project.tracks[0].clips[1].source = Some("other/背景.png".into());
        let mut lut = crate::standard::ENTRIES.iter().find(|e| e.name == "Lut3DEffect").unwrap().create();
        lut.text = "映像.cube".into();
        project.tracks[0].clips[0].effects.push(crate::document::ClipEffect::Standard(Box::new(lut)));
        fs::write(root.join("映像.cube"), "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").unwrap();
        let mut scene = project.clone();
        scene.tracks[0].clips[0].source = Some("./背景.png".into());
        project.additional_scenes.push(scene);
        project.selected_timeline_index = 1;
        project.save(&original).unwrap();
        let before = fs::read(&original).unwrap();
        project.additional_scenes[0].title = "未保存".into();
        image::RgbaImage::new(1, 1).save(root.join("背景.png")).unwrap();
        assert!(save(project.clone(), Some(&original), &output).is_err());
        assert!(!output.exists());
        image::RgbaImage::new(2, 1).save(root.join("other/背景.png")).unwrap();
        save(project.clone(), Some(&original), &output).unwrap();
        assert!(save(project, Some(&original), &output).is_err());
        assert_eq!(fs::read(&original).unwrap(), before);
        let saved = Project::load(&output.join("project.json")).unwrap();
        assert_eq!(saved.selected_timeline_index, 1);
        assert_eq!(saved.additional_scenes[0].title, "未保存");
        let media = output.join("media").canonicalize().unwrap();
        assert_eq!(fs::read_dir(&media).unwrap().count(), 3);
        for scene in [&saved, &saved.additional_scenes[0]] {
            let crate::document::ClipEffect::Standard(effect) = scene.tracks[0].clips[0].effects.last().unwrap() else { panic!() };
            assert!(Path::new(&effect.text).starts_with(&media));
            assert_eq!(fs::read(&effect.text).unwrap(), fs::read(root.join("映像.cube")).unwrap());
        }
        for (i, name) in ["背景.png", "other/背景.png"].iter().enumerate() {
            let copy = saved.tracks[0].clips[i].source.as_deref().unwrap();
            assert!(Path::new(copy).starts_with(&media));
            assert_eq!(saved.additional_scenes[0].tracks[0].clips[i].source.as_deref(), Some(copy));
            assert_eq!(fs::read(copy).unwrap(), fs::read(root.join(name)).unwrap());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
