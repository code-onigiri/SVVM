use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, mpsc::SyncSender},
    time::UNIX_EPOCH,
};

#[derive(Default)]
struct ProxyState {
    pending: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
}

static PROXIES: LazyLock<Mutex<ProxyState>> = LazyLock::new(|| Mutex::new(ProxyState::default()));

fn proxy_sender() -> &'static SyncSender<(PathBuf, PathBuf)> {
    static SENDER: LazyLock<SyncSender<(PathBuf, PathBuf)>> = LazyLock::new(|| {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<(PathBuf, PathBuf)>(4);
        std::thread::spawn(move || {
            while let Ok((source, output)) = receiver.recv() {
                let succeeded = encode_video_proxy(&source, &output);
                let mut state = PROXIES.lock().unwrap();
                state.pending.remove(&output);
                if !succeeded {
                    state.failed.insert(output);
                }
                drop(state);
                // Also refill the bounded queue when all four pending jobs failed.
                super::invalidate_cache();
            }
        });
        sender
    });
    &SENDER
}

/// Only snapshots with actual substitutions must be kept away from audio.
pub(super) fn use_video_proxies(project: &mut crate::Project) -> bool {
    let mut sources = HashMap::new();
    let mut replaced = false;
    for scene in std::iter::once(&mut project.tracks)
        .chain(project.additional_scenes.iter_mut().map(|s| &mut s.tracks))
    {
        for clip in scene.iter_mut().flat_map(|t| &mut t.clips) {
            if !matches!(clip.kind, crate::document::ClipKind::Video) {
                continue;
            }
            let Some(source) = clip.source.as_mut() else { continue };
            let path = match sources.get(source.as_str()) {
                Some(path) => path,
                None => sources.entry(source.clone()).or_insert_with(||
                    create_video_proxy(source).map(|p| p.to_string_lossy().into_owned())
                ),
            };
            let Some(path) = path else { continue };
            if clip.native_image_size {
                clip.scale *= 2.;
                for key in &mut clip.scale_keyframes {
                    key.value *= 2.;
                }
            }
            source.clone_from(path);
            replaced = true;
        }
    }
    replaced
}

fn create_video_proxy(source: &str) -> Option<PathBuf> {
    let input = PathBuf::from(source);
    let metadata = std::fs::metadata(&input).ok()?;
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    metadata.len().hash(&mut hasher);
    modified.hash(&mut hasher);
    let directory = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("dynamic-aero2-gpui/proxies");
    std::fs::create_dir_all(&directory).ok()?;
    let output = directory.join(format!("{:016x}.mkv", hasher.finish()));
    if std::fs::metadata(&output).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Some(output);
    }
    let mut state = PROXIES.lock().unwrap();
    if state.failed.contains(&output) {
        return None;
    }
    if state.pending.insert(output.clone())
        && proxy_sender().try_send((input, output.clone())).is_err()
    {
        state.pending.remove(&output);
    }
    None
}

fn encode_video_proxy(input: &Path, output: &Path) -> bool {
    let temporary = output.with_extension(format!("{}.tmp.mkv", std::process::id()));
    let result = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        .arg(input)
        .args([
            "-map",
            "0:v:0",
            "-vf",
            "scale=ceil(iw/2):ceil(ih/2):flags=area",
            "-an",
            "-sn",
            "-dn",
            "-fps_mode",
            "passthrough",
            "-c:v",
            "ffv1",
            "-g",
            "1",
            "-threads",
            "2",
        ])
        .arg(&temporary)
        .status();
    if result.is_ok_and(|status| status.success())
        && std::fs::metadata(&temporary).is_ok_and(|metadata| metadata.len() > 0)
        && std::fs::rename(&temporary, output).is_ok()
    {
        true
    } else {
        let _ = std::fs::remove_file(temporary);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::encode_video_proxy;

    #[test]
    fn transparent_proxy_keeps_alpha_and_half_size() {
        let root = std::env::temp_dir().join(format!("svvm-alpha-proxy-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("alpha.png");
        let output = root.join("half.mkv");
        let mut image = image::RgbaImage::new(16, 8);
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            *pixel = image::Rgba([255, 0, 0, if x < 8 { 0 } else { 128 }]);
        }
        image.save(&source).unwrap();
        assert!(encode_video_proxy(&source, &output));
        let decoded = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&output)
            .args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
            .output()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(decoded.status.success());
        assert_eq!(decoded.stdout.len(), 8 * 4 * 4);
        assert_eq!(decoded.stdout[3], 0);
        assert!(decoded.stdout[31].abs_diff(128) <= 1);
    }

    #[test]
    fn failed_proxy_encoding_is_not_published() {
        let root = std::env::temp_dir().join(format!("svvm-proxy-failure-{}", std::process::id()));
        let output = root.join("proxy.mkv");
        let missing_input = root.join("missing.mp4");
        assert!(!encode_video_proxy(&missing_input, &output));
        assert!(!output.exists());
        assert!(
            !output
                .with_extension(format!("{}.tmp.mkv", std::process::id()))
                .exists()
        );
    }
}
