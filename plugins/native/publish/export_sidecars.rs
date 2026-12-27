use crate::{document::Project, export::TemporaryAssets, export_range::FrameRange};
use std::{ffi::OsString, fs, io, path::{Path, PathBuf}};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Options {
    pub(crate) subtitles: bool,
    pub(crate) voice_subtitles: bool,
    pub(crate) include_character: bool,
    pub(crate) materials: bool,
    pub(crate) voice_list: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { subtitles: false, voice_subtitles: false, include_character: true, materials: false, voice_list: false }
    }
}

pub(crate) struct Prepared {
    assets: TemporaryAssets,
    files: Vec<(&'static str, PathBuf)>,
}

impl Options {
    pub(crate) fn prepare(self, project: &Project, scene: usize, output: &Path, range: Option<FrameRange>) -> Result<Option<Prepared>, String> {
        if !self.subtitles && !self.voice_subtitles && !self.materials && !self.voice_list {
            return Ok(None);
        }
        let mut files = Vec::with_capacity(4);
        if self.voice_subtitles {
            files.push(("voices.sub", output.with_extension("sub"),
                crate::subtitles::render_voices(project, scene, range, self.include_character)?));
        }
        if self.subtitles {
            let selected = project.scene(scene).ok_or("書き出すシーンが見つかりません。")?;
            files.push(("captions.srt", output.with_extension("srt"), crate::subtitles::render(selected, range)?));
        }
        if self.materials {
            let mut name = OsString::from(output.file_stem().ok_or("書き出しファイル名がありません。")?);
            name.push(" - 素材一覧.csv");
            files.push(("assets.csv", output.with_file_name(name), crate::media_inventory::render(project)));
        }
        if self.voice_list {
            files.push(("voices.csv", output.with_extension("csv"), crate::voice_list::render(project)));
        }
        for (_, path, _) in &files {
            match fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Ok(_) => return Err(format!("付随ファイルが既に存在します: {}", path.display())),
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        }
        let assets = TemporaryAssets::create(output)?;
        let files = files.into_iter().map(|(name, path, content)| {
            fs::write(assets.0.join(name), content).map_err(|error| format!("{}: {error}", path.display()))?;
            Ok((name, path))
        }).collect::<Result<_, String>>()?;
        Ok(Some(Prepared { assets, files }))
    }
}

impl Prepared {
    /// Publish only after the main file succeeds. A concurrent creator's file is never replaced.
    pub(crate) fn publish(self) -> Option<String> {
        let failures = self.files.iter().filter_map(|(name, path)| {
            fs::hard_link(self.assets.0.join(name), path).err().map(|error| format!("{}: {error}", path.display()))
        }).collect::<Vec<_>>();
        (!failures.is_empty()).then(|| format!("動画は保存しましたが、一部の付随ファイルを保存できませんでした。\n{}", failures.join("\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_subtitles_follow_visible_nested_dialogue_not_reading_or_caption() {
        use crate::document::{ClipKind, clip};
        let mut root = Project::sample();
        root.tracks.truncate(1);
        root.frame_rate_num = 10;
        root.frame_rate_den = 1;
        let mut child = root.clone();
        let mut line = clip(1, "voice", 1, 3, ClipKind::Audio);
        line.voice = Some(serde_json::from_value(serde_json::json!({
            "character":"ずんだもん", "text":"一行\r\n \n二行", "spoken_text":"よみ", "speaker":3
        })).unwrap());
        let mut hidden = line.clone();
        hidden.hidden = true;
        hidden.id = 2;
        hidden.start_frame = 4;
        child.tracks[0].clips = vec![line, hidden];
        let mut reference = clip(2, "child", 10, 14, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.playback.looped = true;
        root.tracks[0].clips = vec![clip(1, "タイトル", 0, 5, ClipKind::Text), reference];
        root.additional_scenes.push(child);
        let outer = TemporaryAssets::create(&std::env::temp_dir().join("movie.mp4")).unwrap();
        let output = outer.0.join("movie.mp4");
        let options = Options { subtitles: true, voice_subtitles: true, ..Default::default() };
        let range = Some(FrameRange { start: 12, end: 20 });
        let prepared = options.prepare(&root, 0, &output, range).unwrap().unwrap();
        assert!(prepared.publish().is_none());
        assert_eq!(fs::read_to_string(output.with_extension("srt")).unwrap(), "");
        assert_eq!(fs::read_to_string(output.with_extension("sub")).unwrap(),
            "00:00:00,00:00:00.2000000\n>> ずんだもん\n一行\n二行\n\n00:00:00.6000000,00:00:00.8000000\n>> ずんだもん\n一行\n二行\n\n");
        assert!(options.prepare(&root, 0, &output, range).is_err());
        assert_eq!(crate::subtitles::render_voices(&root, 1, None, false).unwrap(),
            "00:00:00.1000000,00:00:00.4000000\n一行\n二行\n\n");
        root.tracks[0].visible = false;
        assert_eq!(crate::subtitles::render_voices(&root, 0, None, true).unwrap(), "");
    }

    #[test]
    fn publish_does_not_overwrite_a_sidecar_created_during_render() {
        let outer = TemporaryAssets::create(&std::env::temp_dir().join("movie.mp4")).unwrap();
        let output = outer.0.join("movie.mp4");
        let assets = TemporaryAssets::create(&output).unwrap();
        let captions = output.with_extension("srt");
        let inventory = output.with_extension("csv");
        fs::write(assets.0.join("captions"), b"new subtitles").unwrap();
        fs::write(assets.0.join("inventory"), b"materials").unwrap();
        let prepared = Prepared { assets, files: vec![("captions", captions.clone()), ("inventory", inventory.clone())] };
        fs::write(&captions, b"concurrent writer").unwrap();
        let warning = prepared.publish().unwrap();
        assert!(warning.contains("movie.srt"));
        assert_eq!(fs::read(&captions).unwrap(), b"concurrent writer");
        assert_eq!(fs::read(&inventory).unwrap(), b"materials");
    }
}
