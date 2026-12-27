use crate::document::ClipKind;
use std::{collections::VecDeque, path::{Path, PathBuf}, sync::Mutex, time::SystemTime};

#[derive(Clone, Copy)]
pub struct MediaInfo {
    pub audio_streams: usize,
    pub duration: Option<f64>,
    video: bool,
    image_container: bool,
    pub dimensions: Option<(u64, u64)>,
    pub frame_rate: Option<[u32; 2]>,
}

#[derive(Clone, Copy, PartialEq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

fn stamp(path: &Path) -> Option<Stamp> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let meta = path.metadata().ok()?;
    meta.is_file().then_some(Stamp {
        size: meta.len(),
        modified: meta.modified().ok()?,
        #[cfg(unix)]
        identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
    })
}

// A playlist's dependencies can change independently of the playlist itself.
pub(crate) fn local_video(path: &Path) -> bool {
    path.is_absolute() && path.extension().and_then(|s| s.to_str()).is_some_and(|ext|
        ["mp4", "m4v", "mkv", "mov", "avi", "webm", "wmv"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

pub(crate) fn video_info(path: &Path) -> Result<MediaInfo, String> {
    let Some(before) = stamp(path) else { return inspect(path, "file") };
    static RECENT: Mutex<VecDeque<(PathBuf, Stamp, MediaInfo)>> = Mutex::new(VecDeque::new());
    if let Some((_, _, info)) = RECENT.lock().unwrap().iter().rev()
        .find(|(file, version, _)| file == path && *version == before)
    {
        return Ok(*info);
    }
    let info = inspect(path, "file")?;
    if stamp(path) == Some(before) {
        let mut recent = RECENT.lock().unwrap();
        recent.retain(|(file, _, _)| file != path);
        if recent.len() == 32 { recent.pop_front(); }
        recent.push_back((path.to_owned(), before, info));
    }
    Ok(info)
}

pub fn audio_info(path: &Path) -> Result<MediaInfo, String> {
    if local_video(path) { video_info(path) } else { inspect(path, "file") }
}

fn inspect(path: &Path, protocols: &str) -> Result<MediaInfo, String> {
    if let Some(duration) = crate::media_audio::pcm_duration(path) {
        return Ok(MediaInfo { audio_streams: 1, duration: Some(duration), video: false, image_container: false, dimensions: None, frame_rate: None });
    }
    let output = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-protocol_whitelist", protocols, "-show_entries",
            "format=duration,format_name:stream=codec_type,width,height,r_frame_rate,avg_frame_rate:stream_disposition=attached_pic", "-of", "json", "-i"])
        .arg(path).output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("対応する素材として開けません".into());
    }
    let meta: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let streams = meta["streams"].as_array().ok_or("映像・音声ストリームがありません")?;
    let video = streams.iter().find(|stream| stream["codec_type"] == "video" && stream["disposition"]["attached_pic"] != 1);
    let dimensions = video.and_then(|stream| Some((stream["width"].as_u64()?, stream["height"].as_u64()?)))
        .filter(|&(w, h)| w > 0 && h > 0);
    let duration = meta["format"]["duration"].as_str().and_then(|value| value.parse::<f64>().ok())
        .filter(|duration| duration.is_finite() && *duration > 0.);
    let audio_streams = streams.iter().filter(|stream| stream["codec_type"] == "audio").count();
    let image_container = meta["format"]["format_name"].as_str().is_some_and(image_format);
    let frame_rate = video.filter(|v| v["r_frame_rate"] == v["avg_frame_rate"]).and_then(|v| {
        let (n, d) = v["r_frame_rate"].as_str()?.split_once('/')?;
        Some([n.parse().ok()?, d.parse().ok()?])
    }).filter(|&[n,d]| n > 0 && d > 0);
    Ok(MediaInfo { audio_streams, duration, video: video.is_some(), image_container, dimensions, frame_rate })
}

pub(crate) fn image_format(formats: &str) -> bool {
    formats.split(',').any(|name| {
        matches!(name, "image2" | "image2pipe" | "gif" | "apng" | "ico") || name.ends_with("_pipe")
    })
}

// Metadata only. Portrait validation still decodes a frame, and APNG needs
// the demuxer's timing rather than just the canvas dimensions.
fn static_png_size(path: &Path) -> Option<(u64, u64)> {
    use image::{ImageDecoder, codecs::png::PngDecoder};
    use std::io::{BufReader, Read, Seek, SeekFrom};
    let mut file = BufReader::new(std::fs::File::open(path).ok()?);
    let decoder = PngDecoder::new(&mut file).ok()?;
    if decoder.is_apng().ok()? { return None; }
    let (width, height) = decoder.dimensions();
    drop(decoder);
    file.seek(SeekFrom::End(-12)).ok()?;
    let mut end = [0; 12];
    file.read_exact(&mut end).ok()?;
    (&end == b"\0\0\0\0IEND\xae\x42\x60\x82").then_some((width.into(), height.into()))
}

pub fn probe_import_media(path: &Path) -> Result<(ClipKind, Option<f64>, Option<(u64, u64)>), String> {
    let (kind, info) = import_info(path)?;
    Ok((kind, info.duration, info.dimensions))
}

/// Inspect once for all references. Animated portraits may occupy an image
/// slot, and a video with sound may also replace a standalone audio clip.
pub fn probe_replacement(path: &Path) -> Result<impl Fn(ClipKind) -> bool, String> {
    let (kind, info) = import_info(path)?;
    Ok(move |expected| match expected {
        ClipKind::Image => info.video && info.image_container,
        ClipKind::Video => matches!(kind, ClipKind::Video),
        ClipKind::Audio => info.audio_streams > 0,
        ClipKind::Text => false,
    })
}

pub fn import_info(path: &Path) -> Result<(ClipKind, MediaInfo), String> {
    if !path.is_file() {
        return Err("ファイルが見つかりません".into());
    }
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        && let Some(size) = static_png_size(path)
    {
        return Ok((ClipKind::Image, MediaInfo {
            audio_streams: 0, duration: None, video: true, image_container: true, dimensions: Some(size), frame_rate: None,
        }));
    }
    let mut info = if local_video(path) {
        video_info(path)?
    } else {
        inspect(path, "file,pipe")?
    };
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
    if info.video && info.image_container {
        if info.dimensions.is_none() {
            return Err("画像の寸法を取得できません。ファイルが破損していないか確認してください。".into());
        }
        let animated = extension.eq_ignore_ascii_case("apng")
            || (["webp", "gif"].iter().any(|ext| extension.eq_ignore_ascii_case(ext)) && info.duration.is_some());
        if !animated {
            info.duration = None;
            return Ok((ClipKind::Image, info));
        }
    }
    let kind = if info.video { ClipKind::Video } else if info.audio_streams > 0 {
        ClipKind::Audio
    } else {
        return Err("対応する映像・音声ストリームがありません".into());
    };
    Ok((kind, info))
}

#[test]
fn png_metadata_rejects_a_truncated_image() {
    let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("probe.png")).unwrap();
    let path = assets.0.join("frame.PNG");
    std::fs::write(&path, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\x0bIDAT").unwrap();
    assert_eq!(static_png_size(&path), None);
    assert!(probe_import_media(&path).is_err());
    std::fs::write(&path, b"not an image").unwrap();
    assert!(probe_replacement(&path).is_err());
}
