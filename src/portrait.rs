use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn convert_zundamon(command: &mut Command, source: &Path, folder: &Path) -> Result<(), String> {
    if !source.is_file() || !source.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("psd")
    }) {
        return Err("ずんだもん立ち絵素材 2.3 の ZIP または PSD を指定してください。".into());
    }
    let output = command.arg("--").arg(source).arg(folder).output()
        .map_err(|e| format!("zundamon を起動できません。nix develop から起動してください：{e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).lines().last()
            .unwrap_or("立ち絵の合成に失敗しました。").to_owned());
    }
    Ok(())
}

pub(crate) fn import_zundamon(source: &Path, parent: &Path) -> Result<PathBuf, String> {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    let folder = parent.canonicalize().map_err(|e| e.to_string())?.join(format!("ずんだもん-{nonce}"));
    convert_zundamon(&mut Command::new("zundamon"), source, &folder)?;
    Ok(folder)
}

/// Validate an existing, single-frame image and return its canonical path.
/// Animated images and layered PSD documents are intentionally not imported.
pub fn read(path: &Path) -> Result<String, String> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("Could not access portrait image: {error}"))?;
    if !path.is_file() {
        return Err("Portrait must be an image file".to_owned());
    }

    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-read_intervals",
            "%+#8",
            "-count_frames",
            "-show_entries",
            "stream=codec_type,codec_name,nb_frames,nb_read_frames:format=format_name",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(&path)
        .output()
        .map_err(|error| format!("Could not start ffprobe: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not read portrait image: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let metadata = String::from_utf8_lossy(&output.stdout);
    let field = |name: &str| {
        metadata.lines().filter_map(|line| line.split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    };
    let still_format = field("format_name").is_some_and(|format| {
        matches!(format, "image2" | "gif" | "apng" | "ico") || format.ends_with("_pipe")
    });
    if !still_format || field("codec_type") != Some("video") || field("codec_name") == Some("psd") {
        return Err("Portrait must be a still image, not a video or layered PSD".to_owned());
    }
    if field("nb_read_frames") != Some("1")
        || field("nb_frames").and_then(|frames| frames.parse::<u64>().ok()).is_some_and(|frames| frames > 1)
    {
        return Err("Portrait must contain exactly one readable frame".to_owned());
    }

    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "Portrait path is not valid UTF-8".to_owned())
}

#[cfg(test)]
mod tests {
    use super::read;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn accepts_static_png_and_returns_canonical_utf8_path() {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("svvm-portrait-{id}"));
        fs::create_dir_all(&directory).unwrap();
        let image = directory.join("transparent.png");
        // A valid 1x1 transparent PNG.
        fs::write(
            &image,
            [
                0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d,
                b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f,
                0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0b, b'I', b'D', b'A', b'T', 8, 0xd7,
                0x63, 0x60, 0, 2, 0, 0, 5, 0, 1, 0xa5, 0xf6, 0x45, 0x40, 0x00, 0x00,
                0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
            ],
        )
        .unwrap();
        let canonical = fs::canonicalize(&image).unwrap();
        assert_eq!(read(&image).unwrap(), canonical.to_str().unwrap());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_non_images_and_missing_paths() {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = PathBuf::from(std::env::temp_dir()).join(format!("svvm-portrait-{id}.txt"));
        fs::write(&path, "not an image").unwrap();
        assert!(read(&path).is_err());
        fs::remove_file(path).unwrap();
        assert!(read(PathBuf::from("missing-portrait.png").as_path()).is_err());
    }

    #[test]
    fn rejects_animated_gif() {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("svvm-portrait-animation-{id}.gif"));
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "color=red:s=16x16:r=5",
                "-frames:v", "2", "-threads", "1"])
            .arg(&path).status().unwrap();
        assert!(status.success());
        let result = read(&path);
        fs::remove_file(path).unwrap();
        assert!(result.unwrap_err().contains("exactly one readable frame"));
    }
}
