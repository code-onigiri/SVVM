mod proxy;

use super::{Gallery, Project, project_for_render, scene_render};
use gpui::{Context, RenderImage, Window};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Condvar, LazyLock, Mutex, Once},
};

type Frame = Arc<RenderImage>;

#[derive(Debug)]
struct Snapshot {
    project: Arc<Project>,
    scene: usize,
    revision: u64,
    epoch: u64,
    end: u64,
}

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
            mut snapshot,
            frame,
            playing,
            proxies,
            project_key,
            draft,
            position,
            fresh,
        ))) = this.update(cx, |view, cx| {
            let Some(job) = view.preview_queue.next() else {
                if view.preview_image.is_none() {
                    cx.notify();
                }
                return None;
            };
            let position = view
                .preview_position_drag
                .as_ref()
                .and_then(|drag| drag.command(&view.project));
            let draft = view.plugin_preview.is_some() || position.is_some();
            let epoch = CACHE.lock().unwrap().generation;
            let revision = view.autosave_generation;
            // Playback ticks move the playhead, not the document. A seek/edit invalidates
            // this snapshot; proxy completion invalidates its epoch from the worker.
            let previous = view.preview_queue.playback.take().filter(|snapshot| {
                view.is_playing
                    && !draft
                    && snapshot.epoch == epoch
                    && snapshot.revision == revision
            });
            let fresh = previous.is_none();
            let snapshot = previous.unwrap_or_else(|| {
                let (mut project, scene) = project_for_render(view);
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
                let end = if view.is_playing {
                    crate::export_range::scene_frames(&view.project)
                } else {
                    0
                };
                Snapshot {
                    project: Arc::new(project),
                    scene,
                    revision,
                    epoch,
                    end,
                }
            });
            Some((
                job,
                snapshot,
                view.project.current_frame,
                view.is_playing,
                view.preview_queue.proxy_enabled,
                view.project_key.clone(),
                draft,
                position,
                fresh,
            ))
        }) {
            let scene = snapshot.scene;
            let (result, snapshot) = cx
                .background_executor()
                .spawn(async move {
                    if let Some(command) = position {
                        let project = Arc::make_mut(&mut snapshot.project);
                        let active = if scene == 0 {
                            project
                        } else {
                            &mut project.additional_scenes[scene - 1]
                        };
                        let _ = active.execute(command);
                    }
                    if fresh && proxies {
                        proxy::use_video_proxies(Arc::make_mut(&mut snapshot.project));
                    }
                    let result = if draft {
                        render_frame(&snapshot.project, scene, frame, playing)
                    } else {
                        render_cached_frame(&snapshot, frame, playing, proxies, project_key)
                    };
                    (result, snapshot)
                })
                .await;
            if this
                .update(cx, |view, cx| {
                    if view.preview_queue.accepts(job) {
                        if playing && !draft {
                            view.preview_queue.playback = Some(snapshot);
                        }
                        let image = match result {
                            Ok(image) => Some(image),
                            Err(error) => {
                                eprintln!("Preview failed (scene {scene}, frame {frame}): {error}");
                                None
                            }
                        };
                        view.preview_image = image;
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
    frames: VecDeque<(RenderKey, Frame)>,
    bytes: usize,
    generation: u64,
    ahead: Option<(RenderKey, Arc<Project>, u64)>,
    busy: Option<(RenderKey, u64)>,
}

const PREVIEW_CACHE_ENTRIES: usize = 24;
const PREVIEW_CACHE_BYTES: usize = 48 * 1024 * 1024;

impl PreviewCache {
    fn get(&mut self, key: &RenderKey) -> Option<Frame> {
        let index = self.frames.iter().position(|(cached, _)| cached == key)?;
        let item = self.frames.remove(index)?;
        let bytes = item.1.clone();
        self.frames.push_front(item);
        Some(bytes)
    }

    fn insert(&mut self, key: RenderKey, image: Frame) {
        let size = image.as_bytes(0).unwrap().len();
        if size > PREVIEW_CACHE_BYTES {
            return;
        }
        if let Some(index) = self.frames.iter().position(|(cached, _)| cached == &key) {
            let (_, old) = self.frames.remove(index).unwrap();
            self.bytes -= old.as_bytes(0).unwrap().len();
        }
        self.bytes += size;
        self.frames.push_front((key, image));
        while self.frames.len() > PREVIEW_CACHE_ENTRIES || self.bytes > PREVIEW_CACHE_BYTES {
            let (_, removed) = self.frames.pop_back().unwrap();
            self.bytes -= removed.as_bytes(0).unwrap().len();
        }
    }

    fn next_frame(&mut self) -> Option<(RenderKey, Arc<Project>)> {
        let (key, project, end) = self.ahead.as_mut()?;
        while key.frame < *end {
            let next = key.clone();
            key.frame += 1;
            if !self.frames.iter().any(|(cached, _)| *cached == next) {
                return Some((next, Arc::clone(project)));
            }
        }
        self.ahead = None;
        None
    }
}

static CACHE: LazyLock<Mutex<PreviewCache>> = LazyLock::new(|| Mutex::new(PreviewCache::default()));
static CHANGED: Condvar = Condvar::new();
const LOOKAHEAD: u64 = 3;

pub(super) fn invalidate_cache() {
    let mut cache = CACHE.lock().unwrap();
    cache.generation = cache.generation.wrapping_add(1);
    cache.frames.clear();
    cache.ahead = None;
    cache.bytes = 0;
    CHANGED.notify_all();
}

// One persistent worker. Replacing the window discards unstarted work on skips/seeks.
fn read_ahead() {
    let mut cache = CACHE.lock().unwrap();
    loop {
        let Some((key, project)) = cache.next_frame() else {
            cache = CHANGED.wait(cache).unwrap();
            continue;
        };
        let epoch = cache.generation;
        cache.busy = Some((key.clone(), epoch));
        drop(cache);
        let span = crate::export::caption_span(&project, key.scene, key.frame);
        let result =
            (span.start == key.frame).then(|| render_frame(&project, key.scene, key.frame, true));
        drop(project);
        cache = CACHE.lock().unwrap();
        cache.busy = None;
        if epoch == cache.generation
            && let Some(Ok(image)) = result
        {
            cache.insert(key, image);
        }
        CHANGED.notify_all();
    }
}

fn render_cached_frame(
    snapshot: &Snapshot,
    frame: u64,
    playing: bool,
    proxy_enabled: bool,
    project_key: String,
) -> Result<Frame, String> {
    let project = &snapshot.project;
    let span = if playing {
        crate::export::caption_span(project, snapshot.scene, frame)
    } else {
        frame..frame.saturating_add(1)
    };
    let mut key = RenderKey {
        project: project_key,
        generation: crate::plugins::live::input_generation(project, snapshot.revision),
        scene: snapshot.scene,
        frame: span.start,
        playing,
        proxy_enabled,
    };
    let mut cache = CACHE.lock().unwrap();
    while cache.generation == snapshot.epoch
        && cache
            .busy
            .as_ref()
            .is_some_and(|(k, epoch)| k == &key && *epoch == snapshot.epoch)
    {
        cache = CHANGED.wait(cache).unwrap();
    }
    cache.ahead = None;
    let image = if let Some(image) = cache.get(&key) {
        image
    } else {
        drop(cache);
        let image = render_frame(project, key.scene, frame, playing)?;
        cache = CACHE.lock().unwrap();
        if cache.generation == snapshot.epoch {
            cache.insert(key.clone(), Arc::clone(&image));
        }
        image
    };
    let end = frame.saturating_add(LOOKAHEAD + 1).min(snapshot.end);
    if playing && span.end < end && cache.generation == snapshot.epoch {
        static START: Once = Once::new();
        START.call_once(|| {
            std::thread::spawn(read_ahead);
        });
        key.frame = span.end;
        cache.ahead = Some((key, Arc::clone(project), end));
        CHANGED.notify_all();
    }
    Ok(image)
}

pub(super) fn finish_read_ahead() {
    let mut cache = CACHE.lock().unwrap();
    cache.ahead = None;
    while cache.busy.is_some() {
        cache = CHANGED.wait(cache).unwrap();
    }
}

pub(super) fn benchmark_frame(
    project: &Arc<Project>,
    frame: u64,
    playing: bool,
    end: u64,
) -> Result<Frame, String> {
    let epoch = CACHE.lock().unwrap().generation;
    let snapshot = Snapshot {
        project: Arc::clone(project),
        scene: 0,
        revision: 0,
        epoch,
        end,
    };
    render_cached_frame(&snapshot, frame, playing, false, "<benchmark>".into())
}

fn display_image(pixels: image::RgbaImage) -> Frame {
    Arc::new(RenderImage::new([image::Frame::new(pixels)]))
}

pub(super) fn render_frame(
    project: &Project,
    scene: usize,
    frame: u64,
    playing: bool,
) -> Result<Frame, String> {
    let pixels = if let Some(raw) = crate::gpu_preview::render_bgra(project, scene, frame, playing)
    {
        raw
    } else if scene_render::flat_preview(project, scene) {
        crate::export::preview_bgra(project, frame, playing)?
    } else {
        return composite_preview(project, scene, frame, playing);
    };
    let (width, height, data) = pixels;
    if data.len() != width as usize * height as usize * 4 {
        return Err("Incomplete preview frame".into());
    }
    Ok(display_image(
        image::RgbaImage::from_raw(width, height, data).unwrap(),
    ))
}

fn composite_preview(
    project: &Project,
    scene: usize,
    frame: u64,
    playing: bool,
) -> Result<Frame, String> {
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
    let pixels = scene_render::preview(project, scene, frame, &output, playing)
        .and_then(|()| image::open(&output).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(output);
    let mut pixels = pixels?.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(display_image(pixels))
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
    playback: Option<Snapshot>,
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
            self.playback = None;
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
        let first = super::display_image(image::RgbaImage::new(1, 1));
        cache.insert(key(0), first.clone());
        for frame in 1..super::PREVIEW_CACHE_ENTRIES as u64 {
            cache.insert(
                key(frame),
                super::display_image(image::RgbaImage::new(1, 1)),
            );
        }
        assert!(std::sync::Arc::ptr_eq(&first, &cache.get(&key(0)).unwrap()));
        cache.insert(
            key(super::PREVIEW_CACHE_ENTRIES as u64),
            super::display_image(image::RgbaImage::new(1, 1)),
        );
        assert_eq!(cache.frames.len(), super::PREVIEW_CACHE_ENTRIES);
        assert!(cache.get(&key(1)).is_none());
        assert!(cache.get(&key(0)).is_some());
        cache.insert(
            key(99),
            super::display_image(image::RgbaImage::new(4096, 3072)),
        );
        assert_eq!(cache.bytes, super::PREVIEW_CACHE_BYTES);
        assert_eq!(cache.frames.len(), 1);
    }

    #[test]
    fn read_ahead_skips_cached_frames_and_stops_at_scene_end() {
        let mut cache = super::PreviewCache::default();
        let key = super::RenderKey {
            project: "lookahead".into(),
            generation: 0,
            scene: 0,
            frame: 5,
            playing: true,
            proxy_enabled: false,
        };
        cache.insert(
            super::RenderKey {
                frame: 6,
                ..key.clone()
            },
            super::display_image(image::RgbaImage::new(1, 1)),
        );
        cache.ahead = Some((key, std::sync::Arc::new(crate::Project::sample()), 8));
        assert_eq!(cache.next_frame().unwrap().0.frame, 5);
        assert_eq!(cache.next_frame().unwrap().0.frame, 7);
        assert!(cache.next_frame().is_none());
    }

    #[test]
    fn ffmpeg_preview_delivers_opaque_bgra_for_flat_and_nested_paths() {
        let mut project = crate::Project::sample();
        project.width = 64;
        project.height = 32;
        project.background_argb = 0xffff0000;
        for track in &mut project.tracks {
            track.clips.clear();
        }
        for scene in [0, 1] {
            if scene == 1 {
                project.additional_scenes.push(project.clone());
            }
            let frame = super::render_frame(&project, scene, 0, true).unwrap();
            let bytes = frame.as_bytes(0).unwrap();
            assert_eq!(bytes.len(), 64 * 32 * 4);
            assert!(
                bytes[0] < 8 && bytes[1] < 8 && bytes[2] > 245 && bytes[3] == 255,
                "{:?}",
                &bytes[..4]
            );
        }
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
        assert!(
            queue.accepts(first),
            "continuous motion must not starve the display"
        );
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
