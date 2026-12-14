use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

const MAX_PNG_BYTES: usize = 256 * 1024;

pub fn read(path: &Path, seconds: f64) -> Result<Vec<u8>, String> {
    read_playback(path, seconds, false, false)
}

pub fn read_playback(path: &Path, seconds: f64, reverse: bool, looped: bool) -> Result<Vec<u8>, String> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err("Thumbnail timestamp must be finite and non-negative".to_owned());
    }
    let source = path
        .canonicalize()
        .map_err(|error| format!("Could not access thumbnail source: {error}"))?;
    if !source.is_file() {
        return Err("Thumbnail source must be a file".to_owned());
    }
    let mut command = Command::new("ffmpeg");
    command.args(["-v", "error", "-nostdin", "-threads", "1", "-ss"]);
    let mut filter = String::new();
    if reverse {
        let end = crate::media_audio::reverse_cursor(crate::media_audio::duration(&source)?, seconds, looped)
            .ok_or("Thumbnail timestamp past end")?;
        let seek = (end - 2.).max(0.);
        command.arg(seek.to_string()).arg("-noaccurate_seek");
        filter = format!("settb=AVTB,setpts=PTS-round({:.9}/TB)+1,tpad=stop_mode=clone:stop=-1,fps=1:start_time=0:round=up,", end - seek);
    } else {
        let seek = if looped { crate::media_audio::loop_seek(&source, seconds)? } else { seconds };
        command.arg(seek.to_string());
    }
    filter.push_str("scale=160:90:force_original_aspect_ratio=decrease");
    let mut child = command.arg("-i").arg(source)
        .args([
            "-frames:v", "1", "-vf", &filter,
            "-threads", "1", "-f", "image2pipe", "-vcodec", "png", "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start ffmpeg: {error}"))?;
    let mut png = Vec::new();
    let result = child.stdout.take().expect("piped ffmpeg stdout")
        .take((MAX_PNG_BYTES + 1) as u64).read_to_end(&mut png);
    if result.is_err() || png.len() > MAX_PNG_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return Err(result.err().map_or_else(|| "Thumbnail exceeded the maximum size".into(),
            |error| format!("Could not read thumbnail: {error}")));
    }
    let status = child.wait().map_err(|error| format!("Could not wait for ffmpeg: {error}"))?;
    if !status.success() || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Could not extract thumbnail (invalid source or timestamp past end)".to_owned());
    }
    Ok(png)
}

/// Extract a small PNG thumbnail at `seconds` from an image or video.
pub fn write(path: &Path, seconds: f64, output: &Path) -> Result<(), String> {
    if output.file_name().is_none() {
        return Err("Thumbnail destination has no filename".into());
    }
    if fs::symlink_metadata(output).is_ok() {
        return Err("Thumbnail destination already exists".into());
    }
    let bytes = read(path, seconds)?;
    let mut temporary = output.as_os_str().to_os_string();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = Path::new(&temporary);
    let mut file = OpenOptions::new().write(true).create_new(true).open(temporary)
        .map_err(|error| format!("Could not create temporary thumbnail: {error}"))?;
    let result = (|| {
        file.write_all(&bytes).map_err(|error| format!("Could not write thumbnail: {error}"))?;
        drop(file);
        fs::hard_link(temporary, output)
            .map_err(|error| format!("Could not publish thumbnail: {error}"))?;
        Ok(())
    })();
    let _ = fs::remove_file(temporary);
    result
}


#[cfg(test)]
mod tests {
    use super::{read, write};
    use std::path::Path;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn extracts_bounded_thumbnail_and_rejects_past_end() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("svvm-thumbnail-{id}"));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.mp4");
        let generated = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:s=320x180:d=1", "-pix_fmt", "yuv420p", "-y"])
            .arg(&source)
            .status()
            .unwrap();
        assert!(generated.success());
        let output = directory.join("thumbnail.png");
        write(&source, 0.0, &output).unwrap();
        let dimensions = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=s=x:p=0"])
            .arg(&output)
            .output()
            .unwrap();
        assert!(dimensions.status.success());
        let dimensions = String::from_utf8(dimensions.stdout).unwrap();
        let (width, height) = dimensions.trim().split_once('x').unwrap();
        assert!(width.parse::<u32>().unwrap() <= 160);
        assert!(height.parse::<u32>().unwrap() <= 90);

        let missing = directory.join("missing.png");
        assert!(write(&source, 10.0, &missing).is_err());
        assert!(!missing.exists());
        assert!(write(Path::new("does-not-exist"), 0.0, &missing).is_err());
        assert!(write(&source, f64::NAN, &missing).is_err());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn read_extracts_frame_at_offset() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("svvm-thumbnail-offset-{id}"));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.mkv");
        let generated = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:s=160x90:d=1", "-f", "lavfi", "-i", "color=c=blue:s=160x90:d=1", "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0", "-pix_fmt", "yuv420p", "-y"])
            .arg(&source)
            .status()
            .unwrap();
        assert!(generated.success());
        let png = read(&source, 1.5).unwrap();
        assert_eq!(super::read_playback(&source, 0., true, false).unwrap(), png);
        assert_eq!(super::read_playback(&source, 3., true, true).unwrap(), read(&source, 0.5).unwrap());
        assert!(super::read_playback(&source, 2., true, false).is_err());
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let image = directory.join("offset.png");
        std::fs::write(&image, png).unwrap();
        let pixel = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&image)
            .args(["-vf", "scale=1:1:flags=neighbor,format=rgb24", "-frames:v", "1", "-f", "rawvideo", "pipe:1"])
            .output()
            .unwrap();
        assert!(pixel.status.success());
        assert!(pixel.stdout[2] > pixel.stdout[0], "expected blue frame, got {:?}", pixel.stdout);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
