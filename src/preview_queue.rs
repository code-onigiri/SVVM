use super::{Gallery, project_for_render, replace_preview_image, scene_render};
use gpui::{Context, Window};
use std::{
    collections::{HashSet, VecDeque},
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{LazyLock, Mutex, mpsc::SyncSender},
};

pub(super) fn schedule_preview(view: &mut Gallery, cx: &mut Context<Gallery>) {
    queue_preview(view, true, cx);
}

pub(super) fn queue_preview(view: &mut Gallery, invalidate: bool, cx: &mut Context<Gallery>) {
    if !view.preview_visible || !view.preview_queue.request(invalidate) {
        return;
    }
    cx.spawn(async move |this, cx| {
        // One in-flight render bounds work during scrubbing. Take the latest
        // snapshot immediately, including after an obsolete render completes.
        while let Ok(Some((
            job,
            mut project,
            scene,
            frame,
            playing,
            proxy_enabled,
            project_key,
            generation,
            draft,
            svg_renderer,
            position,
        ))) = this.update(cx, |view, cx| {
            let Some(job) = view.preview_queue.next() else {
                if view.preview_image.is_none() {
                    cx.notify();
                }
                return None;
            };
            let (mut project, scene) = project_for_render(view);
            // Slider drafts are private to this preview, never part of save, export or undo.
            if let Some((index, id, effect)) = &view.plugin_preview
                && *index == view.active_scene_index
                && Some(*id) == view.selected_clip
            {
                let active = if scene == 0 {
                    &mut project
                } else {
                    &mut project.additional_scenes[scene - 1]
                };
                if let Some(clip) = active
                    .tracks
                    .iter_mut()
                    .flat_map(|t| &mut t.clips)
                    .find(|c| c.id == *id)
                {
                    clip.plugin_effect = Some(effect.clone());
                }
            }
            let position = view
                .preview_position_drag
                .as_ref()
                .and_then(|drag| drag.command(&view.project));
            let draft = view.plugin_preview.is_some() || position.is_some();
            Some((
                job,
                project,
                scene,
                view.project.current_frame,
                view.is_playing,
                view.preview_queue.proxy_enabled,
                view.project_key.clone(),
                view.autosave_generation,
                draft,
                cx.svg_renderer(),
                position,
            ))
        }) {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if let Some(command) = position {
                        let active = if scene == 0 {
                            &mut project
                        } else {
                            &mut project.additional_scenes[scene - 1]
                        };
                        let _ = active.execute(command);
                    }
                    let bytes = if draft {
                        if proxy_enabled {
                            use_video_proxies(&mut project);
                        }
                        render_frame(&project, scene, frame, playing)
                    } else {
                        render_cached_frame(
                            project,
                            scene,
                            frame,
                            playing,
                            proxy_enabled,
                            project_key,
                            generation,
                        )
                    };
                    gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes?)
                        .to_image_data(svg_renderer)
                        .map_err(|e| e.to_string())
                })
                .await;
            if this
                .update(cx, |view, cx| {
                    if view.preview_queue.accepts(job) {
                        let image = match result {
                            Ok(image) => Some(image),
                            Err(error) => {
                                eprintln!("Preview failed (scene {scene}, frame {frame}): {error}");
                                None
                            }
                        };
                        replace_preview_image(view, image);
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

#[derive(Clone, PartialEq, Eq)]
struct RenderKey {
    project: String,
    generation: u64,
    scene: usize,
    frame: u64,
    playing: bool,
    proxy_enabled: bool,
}

#[derive(Default)]
struct PreviewCache {
    frames: VecDeque<(RenderKey, Vec<u8>)>,
    bytes: usize,
    generation: u64,
    next: Option<(RenderKey, std::thread::JoinHandle<Result<Vec<u8>, String>>)>,
}

const PREVIEW_CACHE_ENTRIES: usize = 24;
const PREVIEW_CACHE_BYTES: usize = 48 * 1024 * 1024;

impl PreviewCache {
    fn get(&mut self, key: &RenderKey) -> Option<Vec<u8>> {
        let index = self.frames.iter().position(|(cached, _)| cached == key)?;
        let item = self.frames.remove(index)?;
        let bytes = item.1.clone();
        self.frames.push_front(item);
        Some(bytes)
    }

    fn insert(&mut self, key: RenderKey, bytes: Vec<u8>) {
        if bytes.len() > PREVIEW_CACHE_BYTES {
            return;
        }
        if let Some(index) = self.frames.iter().position(|(cached, _)| cached == &key) {
            if let Some((_, old)) = self.frames.remove(index) {
                self.bytes -= old.len();
            }
        }
        self.bytes += bytes.len();
        self.frames.push_front((key, bytes));
        while self.frames.len() > PREVIEW_CACHE_ENTRIES || self.bytes > PREVIEW_CACHE_BYTES {
            if let Some((_, removed)) = self.frames.pop_back() {
                self.bytes -= removed.len();
            }
        }
    }
}

static CACHE: LazyLock<Mutex<PreviewCache>> = LazyLock::new(|| Mutex::new(PreviewCache::default()));

pub(super) fn invalidate_cache() {
    let mut cache = CACHE.lock().unwrap();
    cache.generation = cache.generation.wrapping_add(1);
    cache.frames.clear();
    cache.next = None;
    cache.bytes = 0;
}

fn render_cached_frame(
    mut project: crate::Project,
    scene: usize,
    frame: u64,
    playing: bool,
    proxy_enabled: bool,
    project_key: String,
    generation: u64,
) -> Result<Vec<u8>, String> {
    let mut key = RenderKey {
        project: project_key,
        generation: crate::plugins::live::input_generation(&project, generation),
        scene,
        frame,
        playing,
        proxy_enabled,
    };
    let (cached, pending, epoch) = {
        let mut cache = CACHE.lock().unwrap();
        let pending = if cache.next.as_ref().is_some_and(|(next, _)| *next == key) {
            cache.next.take()
        } else {
            None
        };
        (cache.get(&key), pending, cache.generation)
    };
    if proxy_enabled && (playing || cached.is_none()) {
        use_video_proxies(&mut project);
    }
    let bytes = match cached {
        Some(bytes) => bytes,
        None => {
            // Only the background renderer waits, and only for this exact snapshot.
            let bytes = if let Some((_, worker)) = pending {
                worker.join().map_err(|_| "Preview worker failed")??
            } else {
                render_frame(&project, scene, frame, playing)?
            };
            let mut cache = CACHE.lock().unwrap();
            if cache.generation != epoch {
                return Ok(bytes);
            }
            cache.insert(key.clone(), bytes.clone());
            bytes
        }
    };
    if playing
        && project
            .scene(scene)
            .is_some_and(|s| frame.saturating_add(1) < crate::export_range::scene_frames(s))
    {
        key.frame += 1;
        let mut cache = CACHE.lock().unwrap();
        if cache.generation == epoch
            && cache.next.as_ref().is_none_or(|(_, job)| job.is_finished())
            && !cache.frames.iter().any(|(k, _)| k == &key)
        {
            let worker = std::thread::spawn(move || render_frame(&project, scene, frame + 1, true));
            cache.next = Some((key, worker));
        }
    }
    Ok(bytes)
}
static PENDING_PROXIES: LazyLock<Mutex<HashSet<PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn proxy_sender() -> &'static SyncSender<(PathBuf, PathBuf)> {
    static SENDER: LazyLock<SyncSender<(PathBuf, PathBuf)>> = LazyLock::new(|| {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<(PathBuf, PathBuf)>(4);
        std::thread::spawn(move || {
            while let Ok((source, output)) = receiver.recv() {
                encode_video_proxy(&source, &output);
                PENDING_PROXIES.lock().unwrap().remove(&output);
            }
        });
        sender
    });
    &SENDER
}

pub(super) fn finish_read_ahead() -> Result<(), String> {
    let pending = CACHE.lock().unwrap().next.take();
    if let Some((_, worker)) = pending {
        worker.join().map_err(|_| "Preview worker failed")??;
    }
    Ok(())
}

pub(super) fn benchmark_frame(
    project: &crate::Project,
    frame: u64,
    playing: bool,
) -> Result<Vec<u8>, String> {
    render_cached_frame(
        project.clone(),
        0,
        frame,
        playing,
        false,
        "<benchmark>".into(),
        0,
    )
}

pub(super) fn render_frame(
    project: &crate::Project,
    scene: usize,
    frame: u64,
    playing: bool,
) -> Result<Vec<u8>, String> {
    if let Some(bytes) = crate::gpu_preview::render(project, scene, frame, playing) {
        return Ok(bytes);
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("dynamic-aero2-gpui/preview");
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let output = directory.join(format!(
        "frame-{}-{}.png",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let bytes = scene_render::preview(project, scene, frame, &output, playing)
        .and_then(|()| std::fs::read(&output).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(output);
    bytes
}

fn use_video_proxies(project: &mut crate::Project) {
    for track in &mut project.tracks {
        for clip in &mut track.clips {
            if !matches!(clip.kind, crate::document::ClipKind::Video) {
                continue;
            }
            let Some(source) = clip.source.as_deref() else {
                continue;
            };
            let Some(path) = create_video_proxy(source) else {
                continue;
            };
            if clip.native_image_size {
                clip.scale *= 2.;
                for key in &mut clip.scale_keyframes {
                    key.value *= 2.;
                }
            }
            clip.source = Some(path.to_string_lossy().into_owned());
        }
    }
    for scene in &mut project.additional_scenes {
        use_video_proxies(scene);
    }
}

fn create_video_proxy(source: &str) -> Option<PathBuf> {
    use std::time::UNIX_EPOCH;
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
    if output.is_file() {
        return Some(output);
    }
    let mut pending = PENDING_PROXIES.lock().unwrap();
    if pending.insert(output.clone()) {
        if proxy_sender().try_send((input, output.clone())).is_err() {
            pending.remove(&output);
        }
    }
    None
}

fn encode_video_proxy(input: &std::path::Path, output: &std::path::Path) {
    let temporary = output.with_extension(format!("{}.tmp.mkv", std::process::id()));
    // Intra frames for seeking, preserving alpha on transparent character footage.
    let result = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        .arg(input)
        .args([
            "-vf",
            "scale=ceil(iw/2):ceil(ih/2):flags=area",
            "-an",
            "-c:v",
            "ffv1",
            "-threads",
            "2",
        ])
        .arg(&temporary)
        .status();
    if result.is_ok_and(|status| status.success()) && std::fs::rename(&temporary, output).is_ok() {
        invalidate_cache();
    } else {
        let _ = std::fs::remove_file(temporary);
    }
}

/// One render request consumed by the preview worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewJob {
    pub id: u64,
    epoch: u64,
}

/// Coalesces requests for a single preview worker.
#[derive(Debug, Default)]
pub struct PreviewQueue {
    queued: bool,
    running: bool,
    requested: bool,
    epoch: u64,
    serial: u64,
    proxy_enabled: bool,
}

impl PreviewQueue {
    /// Queue the latest state. Timer ticks and drag samples pass `false` so they do not
    /// invalidate an in-flight frame; document, seek, and shutdown updates
    /// should pass `true`.
    ///
    /// Returns `true` only when the caller must spawn a worker.
    pub fn request(&mut self, invalidate: bool) -> bool {
        self.requested = true;
        self.queued = true;
        if invalidate {
            self.epoch = self.epoch.checked_add(1).expect("preview epoch exhausted");
        }
        if self.running {
            false
        } else {
            self.running = true;
            true
        }
    }

    /// Take the next queued job, or stop the worker when the queue is empty.
    pub fn next(&mut self) -> Option<PreviewJob> {
        if !self.queued {
            self.running = false;
            return None;
        }
        self.queued = false;
        self.serial = self
            .serial
            .checked_add(1)
            .expect("preview job serial exhausted");
        Some(PreviewJob {
            id: self.serial,
            epoch: self.epoch,
        })
    }

    /// Whether a job still belongs to the current structural state.
    pub fn accepts(&self, job: PreviewJob) -> bool {
        job.epoch == self.epoch
    }

    /// Whether a worker is active or work is queued.
    pub fn pending(&self) -> bool {
        self.running || self.queued
    }

    /// Whether generated low-resolution video sources should be used for preview only.
    pub fn proxy_enabled(&self) -> bool {
        self.proxy_enabled
    }

    pub fn toggle_proxy(&mut self) {
        self.proxy_enabled = !self.proxy_enabled;
    }

    /// Whether any preview request has been made, including a non-invalidating one.
    pub fn has_requested(&self) -> bool {
        self.requested
    }
}

pub(super) fn proxy_enabled(view: &Gallery) -> bool {
    view.preview_queue.proxy_enabled()
}

pub(super) fn toggle_proxy(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.preview_queue.toggle_proxy();
    invalidate_cache();
    view.open_menu = None;
    view.focus_handle.focus(window);
    queue_preview(view, true, cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::PreviewQueue;

    #[test]
    fn lru_cache_is_bounded_by_entries_and_bytes() {
        let mut cache = super::PreviewCache::default();
        let key = |frame| super::RenderKey {
            project: "test".into(),
            generation: 0,
            scene: 0,
            frame,
            playing: false,
            proxy_enabled: false,
        };
        for frame in 0..super::PREVIEW_CACHE_ENTRIES as u64 {
            cache.insert(key(frame), vec![0; 4]);
        }
        assert!(cache.get(&key(0)).is_some());
        cache.insert(key(super::PREVIEW_CACHE_ENTRIES as u64), vec![1; 4]);
        assert_eq!(cache.frames.len(), super::PREVIEW_CACHE_ENTRIES);
        assert!(cache.get(&key(1)).is_none());
        assert!(cache.get(&key(0)).is_some());
        cache.insert(key(99), vec![0; super::PREVIEW_CACHE_BYTES]);
        assert_eq!(cache.bytes, super::PREVIEW_CACHE_BYTES);
        assert_eq!(cache.frames.len(), 1);
    }

    #[test]
    fn invalidation_prevents_obsolete_insert() {
        let cache = super::CACHE.lock().unwrap().generation;
        super::invalidate_cache();
        assert_ne!(super::CACHE.lock().unwrap().generation, cache);
    }

    #[test]
    fn requests_coalesce_and_worker_stops_when_drained() {
        let mut queue = PreviewQueue::default();
        assert!(queue.request(false));
        let first = queue.next().unwrap();
        assert!(!queue.request(false));
        assert!(!queue.request(false));
        assert!(queue.accepts(first), "continuous motion must not starve the display");
        let latest = queue.next().unwrap();
        assert_ne!(first.id, latest.id);
        assert!(queue.next().is_none());
        assert!(!queue.pending());
        assert!(queue.request(false));
    }

    #[test]
    fn invalidation_rejects_old_job_and_allows_worker_restart() {
        let mut queue = PreviewQueue::default();
        assert!(!queue.has_requested());
        assert!(queue.request(false));
        assert!(queue.has_requested());
        let old = queue.next().unwrap();
        assert!(queue.accepts(old));
        assert!(!queue.request(true));
        assert!(!queue.accepts(old));
        let current = queue.next().unwrap();
        assert!(queue.accepts(current));
        assert!(queue.next().is_none());
        assert!(queue.request(false));
        assert!(queue.pending());
    }
}
