use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn convert_zundamon(command: &mut Command, source: &Path, folder: &Path) -> Result<(), String> {
    if !source.is_file() || !source.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("psd")
    }) {
        return Err("立ち絵の PSD または PSD を含む ZIP を指定してください。".into());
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
    let folder = parent.canonicalize().map_err(|e| e.to_string())?.join(format!("立ち絵-{nonce}"));
    convert_zundamon(&mut Command::new("zundamon"), source, &folder)?;
    Ok(folder)
}

// APNG may have a .png suffix. acTL precedes image data.
pub(crate) fn animation_control(path: &Path) -> Option<(u64, [u8; 12])> {
    use std::io::Read;
    let ext = path.extension()?;
    if !ext.eq_ignore_ascii_case("png") && !ext.eq_ignore_ascii_case("apng") { return None; }
    let mut reader = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut header = [0; 8];
    reader.read_exact(&mut header).ok()?;
    if &header != b"\x89PNG\r\n\x1a\n" { return None; }
    let mut offset = 8u64;
    loop {
        reader.read_exact(&mut header).ok()?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap());
        match &header[4..] {
            b"acTL" if size == 8 => {
                let mut data = *b"acTL\0\0\0\0\0\0\0\0";
                reader.read_exact(&mut data[4..]).ok()?;
                return Some((offset + 12, data));
            }
            b"IDAT" | b"IEND" => return None,
            _ => {
                reader.seek_relative(i64::from(size) + 4).ok()?;
                offset += u64::from(size) + 12;
            }
        }
    }
}

// FFmpeg's generic -stream_loop breaks APNG decoder state. Use the demuxer's
// native repeat mode, overriding finite play counts only in a temporary copy.
pub(crate) fn animation_input(command: &mut Command, path: &Path, assets: &Path, index: usize) -> Result<Option<PathBuf>, String> {
    use std::io::{Seek, SeekFrom, Write};
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gif")) {
        command.args(["-stream_loop", "-1"]);
        return Ok(Some(path.to_owned()));
    }
    let Some((offset, mut data)) = animation_control(path) else { return Ok(None) };
    command.args(["-ignore_loop", "0"]);
    if data[8..] == [0; 4] { return Ok(Some(path.to_owned())); }
    let copy = assets.join(format!("portrait-{index}.apng"));
    data[8..].fill(0);
    let prepare = || -> std::io::Result<()> {
        let mut output = std::fs::File::create_new(&copy)?;
        std::io::copy(&mut std::fs::File::open(path)?, &mut output)?;
        output.seek(SeekFrom::Start(offset))?;
        output.write_all(&data[8..])?;
        output.write_all(&crc32fast::hash(&data).to_be_bytes())
    };
    prepare().map_err(|e| format!("APNG {}: {e}", path.display()))?;
    Ok(Some(copy))
}

pub fn read(path: &Path) -> Result<String, String> {
    read_image(path, true)
}

pub(crate) fn read_image(path: &Path, allow_animation: bool) -> Result<String, String> {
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
        return Err("Portrait must be an image, not a video or layered PSD".to_owned());
    }
    let frames = field("nb_read_frames").and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
    if frames == 0 { return Err("Portrait contains no readable frame".into()); }
    if (frames > 1 || field("nb_frames").and_then(|n| n.parse::<u64>().ok()).is_some_and(|n| n > 1))
        && !(allow_animation && match field("format_name") {
            Some("gif") => path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gif")),
            Some("apng") => animation_control(&path).is_some(),
            _ => false,
        })
    {
        return Err("Expected a still image or a supported GIF/APNG portrait".into());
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
    fn animated_gif_is_a_portrait_but_not_a_transition_rule() {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("svvm-portrait-animation-{id}.gif"));
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "color=red:s=16x16:r=5",
                "-frames:v", "2", "-threads", "1"])
            .arg(&path).status().unwrap();
        assert!(status.success());
        assert_eq!(read(&path).unwrap(), path.canonicalize().unwrap().to_str().unwrap());
        assert!(super::read_image(&path, false).is_err());
        fs::remove_file(path).unwrap();
    }
}
