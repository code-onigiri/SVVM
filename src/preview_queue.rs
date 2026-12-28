mod proxy;

use super::{Gallery, Project, project_for_render};
use gpui::{App, Context, ImageId, RenderImage, Window};
use svvm_core::render::Backend;
use std::{
    collections::{HashMap, VecDeque},
    ops::{Deref, Range},
    sync::{Arc, Condvar, LazyLock, Mutex, Once, Weak},
};

pub(super) type Frame = Arc<PreviewFrame>;

#[derive(Debug)]
pub(super) struct PreviewFrame(Arc<RenderImage>);

impl PreviewFrame {
    pub(super) fn image(&self) -> Arc<RenderImage> {
        self.0.clone()
    }
}

impl Deref for PreviewFrame {
    type Target = RenderImage;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Default)]
struct PreviewTextures(HashMap<ImageId, (Weak<PreviewFrame>, Arc<RenderImage>)>);

impl PreviewTextures {
    fn track(&mut self, frame: Option<&Frame>) -> Vec<Arc<RenderImage>> {
        if let Some(frame) = frame {
            self.0.entry(frame.id).or_insert_with(|| (Arc::downgrade(frame), frame.image()));
        }
        // GPUI's Metal atlas may retain a removed image's key after freeing its
        // texture. Only retire images that can no longer come back from the cache.
        self.0.extract_if(|_, (frame, _)| frame.strong_count() == 0)
            .map(|(_, (_, image))| image)
            .collect()
    }
}

pub(super) fn track_texture(window: &mut Window, cx: &mut App, frame: Option<&Frame>) {
    let textures = window.use_keyed_state("preview-texture", cx, |_, _| PreviewTextures::default());
    let retired = textures.update(cx, |textures, _| textures.track(frame));
    if !retired.is_empty() {
        window.on_next_frame(move |window, _| {
            for image in retired {
                let _ = window.drop_image(image);
            }
        });
    }
}

#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    project: Arc<Project>,
    proxied: bool,
    input_paths: Option<Arc<Vec<crate::plugins::live::PreviewInput>>>,
    scene: usize,
    revision: u64,
    epoch: u64,
    end: u64,
    displayed: Range<u64>,
}

impl Snapshot {
    fn current(&self, revision: u64, epoch: u64) -> bool {
        self.revision == revision && self.epoch == epoch
    }

    fn can_hold(&self, frame: u64, revision: u64, epoch: impl FnOnce() -> u64) -> bool {
        self.revision == revision
            && self.displayed.contains(&frame)
            // Resume the worker in time to prefetch the next visible change.
            && (self.displayed.end >= self.end || frame.saturating_add(LOOKAHEAD) < self.displayed.end)
            && self.epoch == epoch()
    }
}

pub(super) fn schedule_preview(view: &mut Gallery, cx: &mut Context<Gallery>) {
    queue_preview(view, true, cx);
}

pub(super) fn seek_preview(view: &mut Gallery, cx: &mut Context<Gallery>) {
    // Native providers receive the frame separately. External providers also
    // see the serialized playhead, so keep their full snapshot refresh.
    if crate::plugins::preview::active() || super::preview_position::Workspace::navigating(view) {
        schedule_preview(view, cx);
    } else {
        view.preview_queue.cancel_job();
        // A paused seek needs no lookahead. Never wait on a renderer or stat
        // live inputs on the UI thread; misses take the normal worker path.
        if !view.is_playing && view.preview_visible
            && view.plugin_preview.is_none() && view.preview_position_drag.is_none()
            && let Ok(mut cache) = CACHE.try_lock()
            && let Some(image) = view.preview_queue.cached_seek(
                &mut cache, &view.project_key, view.autosave_generation, view.project.current_frame,
            )
        {
            view.preview_image = Some(image);
            cx.notify();
            return;
        }
        if let Some(snapshot) = &mut view.preview_queue.snapshot {
            snapshot.displayed = 0..0;
        }
        queue_preview(view, false, cx);
    }
}

pub(super) fn queue_preview(view: &mut Gallery, invalidate: bool, cx: &mut Context<Gallery>) {
    if !view.preview_visible {
        return;
    }
    // A static caption or gap is already on screen. Avoid scheduling either
    // executor, scanning the timeline or notifying the UI again for this tick.
    if !invalidate
        && view.is_playing
        && !view.preview_queue.pending()
        && view.plugin_preview.is_none()
        && view.preview_position_drag.is_none()
        && view.preview_image.is_some()
        && view.preview_queue.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.can_hold(
                view.project.current_frame,
                view.autosave_generation,
                || CACHE.lock().unwrap().generation,
            )
        })
    {
        return;
    }
    if !view.preview_queue.request(invalidate) {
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
                .and_then(|drag| drag.command(&view.project))
                .or_else(|| {
                    let (id, super::NumberTarget::Mesh(key), value, frame, _) = view.inspector_number_drag? else { return None };
                    let (_, clip) = super::selected_clip_in_project(view).filter(|(_, clip)| clip.id == id)?;
                    super::preview_position::rotation::command(&view.project, clip, frame, key, value).ok()
                });
            let navigation = super::preview_position::Workspace::navigating(view);
            let draft = navigation || view.plugin_preview.is_some() || position.is_some();
            let epoch = CACHE.lock().unwrap().generation;
            let revision = view.autosave_generation;
            // Keep an Arc in the queue so rapid seeks can supersede in-flight
            // frames without cloning the timeline again.
            let previous = view.preview_queue.snapshot.as_ref()
                .filter(|snapshot| !draft && snapshot.current(revision, epoch)).cloned();
            let fresh = previous.is_none();
            let snapshot = previous.unwrap_or_else(|| {
                let (mut project, scene) = project_for_render(view);
                if navigation {
                    let active = if scene == 0 { &mut project } else { &mut project.additional_scenes[scene-1] };
                    view.mesh_ui.nav.apply(active);
                }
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
                let end = crate::export_range::scene_frames(&view.project);
                Snapshot {
                    project: Arc::new(project),
                    proxied: false,
                    input_paths: None,
                    scene,
                    revision,
                    epoch,
                    end,
                    displayed: 0..0,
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
                        snapshot.proxied = proxy::use_video_proxies(Arc::make_mut(&mut snapshot.project));
                    }
                    let result = if draft {
                        render_frame(&snapshot.project, scene, frame, playing, job.backend)
                    } else {
                        render_cached_frame(&mut snapshot, frame, playing, proxies, project_key, job.backend)
                    };
                    (result, snapshot)
                })
                .await;
            if this
                .update(cx, |view, cx| {
                    if view.preview_queue.accepts(job) {
                        if !draft {
                            view.preview_queue.snapshot = Some(snapshot);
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
    generation: u64,
    inputs: u64,
    backend: Backend,
    scene: usize,
    playing: bool,
    proxy_enabled: bool,
    project: String,
}

#[derive(Default)]
struct PreviewCache {
    frames: VecDeque<(RenderKey, Range<u64>, Frame)>,
    bytes: usize,
    generation: u64,
    ahead: Option<(RenderKey, Arc<Project>, Range<u64>)>,
    busy: Option<(RenderKey, u64, Option<u64>)>,
}

const PREVIEW_CACHE_ENTRIES: usize = 24;
const PREVIEW_CACHE_BYTES: usize = 48 * 1024 * 1024;

impl PreviewCache {
    fn begin_request(&mut self, key: &RenderKey) {
        self.ahead = None;
        let obsolete = |old: &RenderKey| old.generation != key.generation && old.project == key.project;
        if let Some((busy, _, epoch)) = &mut self.busy && obsolete(busy) {
            // The prefetch worker still owns this job; don't let it repopulate
            // the cache with pixels from before the edit.
            *epoch = None;
        }
        if self.frames.front().is_some_and(|(old, _, _)| old.generation != key.generation || old.project != key.project) {
            self.frames.retain(|(old, _, image)| {
                if !obsolete(old) { return true; }
                self.bytes -= image.as_bytes(0).unwrap().len();
                false
            });
        }
    }

    fn find(&self, key: &RenderKey, frame: u64) -> Option<usize> {
        self.frames.iter().position(|(cached, span, _)| span.contains(&frame) && cached == key)
    }

    fn get(&mut self, key: &RenderKey, frame: u64) -> Option<(Range<u64>, Frame)> {
        let index = self.find(key, frame)?;
        self.promote(index)
    }

    fn promote(&mut self, index: usize) -> Option<(Range<u64>, Frame)> {
        if index != 0 {
            let item = self.frames.remove(index)?;
            self.frames.push_front(item);
        }
        let (_, span, image) = &self.frames[0];
        Some((span.clone(), Arc::clone(image)))
    }

    fn insert(&mut self, key: RenderKey, mut span: Range<u64>, mut image: Frame) -> (Range<u64>, Frame) {
        let size = image.as_bytes(0).unwrap().len();
        if size > PREVIEW_CACHE_BYTES {
            return (span, image);
        }
        // A held pose may still require per-frame rendering. Compare pixels only
        // at touching intervals of the same render, never across a seek gap.
        self.frames.retain(|(cached, range, old)| {
            if range.end < span.start || range.start > span.end || cached != &key {
                return true;
            }
            if old.size(0) == image.size(0) && old.as_bytes(0) == image.as_bytes(0) {
                span.start = span.start.min(range.start);
                span.end = span.end.max(range.end);
                image = Arc::clone(old);
            } else if !range.contains(&span.start) {
                return true;
            }
            self.bytes -= old.as_bytes(0).unwrap().len();
            false
        });
        self.bytes += size;
        self.frames.push_front((key, span.clone(), Arc::clone(&image)));
        while self.frames.len() > PREVIEW_CACHE_ENTRIES || self.bytes > PREVIEW_CACHE_BYTES {
            let (_, _, removed) = self.frames.pop_back().unwrap();
            self.bytes -= removed.as_bytes(0).unwrap().len();
        }
        (span, image)
    }

    fn next_frame(&mut self) -> Option<(RenderKey, Arc<Project>, u64)> {
        let (key, project, mut window) = self.ahead.take()?;
        while let Some(frame) = window.next() {
            if let Some(index) = self.find(&key, frame) {
                window.start = self.frames[index].1.end;
            } else if window.is_empty() {
                return Some((key, project, frame));
            } else {
                let next = (key.clone(), Arc::clone(&project), frame);
                self.ahead = Some((key, project, window));
                return Some(next);
            }
        }
        None
    }
}

static CACHE: LazyLock<Mutex<PreviewCache>> = LazyLock::new(|| Mutex::new(PreviewCache::default()));
static CHANGED: Condvar = Condvar::new();
const LOOKAHEAD: u64 = 3;

fn lookahead(frame_bytes: usize) -> u64 {
    // Reserve one slot for the requested frame. A speculative frame larger
    // than the cache would be discarded and rendered again on the next tick.
    let slots = PREVIEW_CACHE_BYTES / frame_bytes.max(1);
    LOOKAHEAD.min(slots.saturating_sub(1) as u64)
}

pub(super) fn invalidate_cache() {
    let mut cache = CACHE.lock().unwrap();
    cache.generation = cache.generation.wrapping_add(1);
    cache.frames.clear();
    cache.ahead = None;
    cache.bytes = 0;
    CHANGED.notify_all();
}

pub(super) fn preview_span(project: &Project, scene: usize, frame: u64, backend: Backend) -> Range<u64> {
    if backend == Backend::Auto && crate::plugins::preview::needs_every_frame() {
        frame..frame.saturating_add(1)
    } else {
        crate::export::caption_span(project, scene, frame)
    }
}

// One persistent worker. Replacing the window discards unstarted work on skips/seeks.
fn read_ahead() {
    let mut cache = CACHE.lock().unwrap();
    loop {
        let Some((key, project, frame)) = cache.next_frame() else {
            cache = CHANGED.wait(cache).unwrap();
            continue;
        };
        let (scene, backend) = (key.scene, key.backend);
        cache.busy = Some((key, frame, Some(cache.generation)));
        drop(cache);
        let span = preview_span(&project, scene, frame, backend);
        let result = (span.start == frame).then(|| render_frame(&project, scene, frame, true, backend));
        drop(project);
        cache = CACHE.lock().unwrap();
        let (key, _, epoch) = cache.busy.take().unwrap();
        if epoch == Some(cache.generation)
            && let Some(Ok(image)) = result
        {
            cache.insert(key, span, image);
        }
        CHANGED.notify_all();
    }
}

fn render_cached_frame(
    snapshot: &mut Snapshot,
    frame: u64,
    playing: bool,
    proxy_enabled: bool,
    project_key: String,
    backend: Backend,
) -> Result<Frame, String> {
    let project = &snapshot.project;
    let paths = snapshot.input_paths.get_or_insert_with(|| Arc::new(crate::plugins::live::input_paths(project, snapshot.scene)));
    let key = RenderKey {
        backend,
        project: project_key,
        // Different visible files are cache variants, not edits that evict every frame.
        generation: snapshot.revision,
        inputs: crate::plugins::live::input_generation(paths, frame, if playing { LOOKAHEAD } else { 0 }),
        scene: snapshot.scene,
        playing,
        proxy_enabled,
    };
    let mut cache = CACHE.lock().unwrap();
    // A prefetched image also carries its verified caption/gap interval.
    // Only scan the timeline on a miss, never while holding the cache lock.
    if cache.generation == snapshot.epoch {
        cache.begin_request(&key);
    }
    let mut span = None;
    let image = loop {
        if cache.generation == snapshot.epoch {
            if let Some((cached, image)) = cache.get(&key, frame) {
                snapshot.displayed = cached;
                break image;
            }
            if let Some((busy, pending, epoch)) = &cache.busy
                && *pending <= frame && *epoch == Some(snapshot.epoch) && busy == &key
            {
                // A skipped tick may land inside the interval being prefetched.
                if *pending < frame && span.is_none() {
                    drop(cache);
                    span = Some(preview_span(project, key.scene, frame, backend));
                    cache = CACHE.lock().unwrap();
                    continue;
                }
                if *pending == span.as_ref().map_or(frame, |s| s.start) {
                    cache = CHANGED.wait(cache).unwrap();
                    continue;
                }
            }
        }
        drop(cache);
        let span = span.unwrap_or_else(|| preview_span(project, key.scene, frame, backend));
        let image = render_frame(project, key.scene, frame, playing, backend)?;
        cache = CACHE.lock().unwrap();
        let (span, image) = if cache.generation == snapshot.epoch {
            cache.insert(key.clone(), span, image)
        } else {
            (span, image)
        };
        snapshot.displayed = span;
        break image;
    };
    if playing && cache.generation == snapshot.epoch && snapshot.displayed.end < snapshot.end {
        let ahead = lookahead(image.as_bytes(0).unwrap().len());
        let end = frame.saturating_add(ahead + 1).min(snapshot.end);
        if snapshot.displayed.end >= end { return Ok(image); }
        static START: Once = Once::new();
        START.call_once(|| {
            std::thread::spawn(read_ahead);
        });
        cache.ahead = Some((key, Arc::clone(project), snapshot.displayed.end..end));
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

impl Snapshot {
    pub(super) fn benchmark(project: Arc<Project>, end: u64) -> Self {
        Self {
            project, proxied: false, input_paths: None, scene: 0, revision: 0,
            epoch: CACHE.lock().unwrap().generation, end, displayed: 0..0,
        }
    }

    pub(super) fn benchmark_frame(&mut self, frame: u64, playing: bool) -> Result<(), String> {
        render_cached_frame(self, frame, playing, false, "<benchmark>".into(), Backend::Auto).map(drop)
    }
}

fn display_image(pixels: image::RgbaImage) -> Frame {
    Arc::new(PreviewFrame(Arc::new(RenderImage::new([image::Frame::new(pixels)]))))
}

pub(super) fn render_frame(
    project: &Arc<Project>,
    scene: usize,
    frame: u64,
    playing: bool,
    backend: Backend,
) -> Result<Frame, String> {
    let (width, height, data) = crate::preview_bgra(project, scene, frame, playing, backend)?;
    Ok(display_image(
        image::RgbaImage::from_raw(width, height, data).unwrap(),
    ))
}

/// One render request consumed by the preview worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewJob {
    pub id: u64,
    epoch: u64,
    backend: Backend,
}

/// Coalesces requests for a single preview worker.
#[derive(Debug, Default)]
pub struct PreviewQueue {
    snapshot: Option<Snapshot>,
    queued: bool,
    running: bool,
    requested: bool,
    epoch: u64,
    serial: u64,
    proxy_enabled: bool,
    backend: Backend,
    backend_revision: u64,
}

impl PreviewQueue {
    /// Queue the latest state. Timer ticks and drag samples pass `false` so they do not
    /// invalidate an in-flight frame. Document and shutdown updates pass
    /// `true`; seek_preview cancels stale jobs separately from snapshots.
    ///
    /// Returns `true` only when the caller must spawn a worker.
    pub fn request(&mut self, invalidate: bool) -> bool {
        self.requested = true;
        self.queued = true;
        if invalidate {
            self.invalidate();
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
            backend: self.backend,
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

    pub(super) fn backend(&self) -> Backend {
        self.backend
    }

    pub(super) fn backend_revision(&self) -> u64 {
        self.backend_revision
    }

    // Only use this for navigation. Some edits restart audio before advancing
    // the document revision, and must mix the just-edited project instead.
    pub(super) fn original(&self, revision: u64) -> Option<(Arc<Project>, usize)> {
        let snapshot = self.snapshot.as_ref()?;
        if snapshot.proxied || !snapshot.current(revision, CACHE.lock().unwrap().generation) {
            return None;
        }
        Some((snapshot.project.clone(), snapshot.scene))
    }

    fn cached_seek(&mut self, cache: &mut PreviewCache, project: &str, revision: u64, frame: u64) -> Option<Frame> {
        let snapshot = self.snapshot.as_mut()?;
        if !snapshot.input_paths.as_ref()?.is_empty() {
            return None;
        }
        if !snapshot.current(revision, cache.generation) {
            return None;
        }
        let index = cache.frames.iter().position(|(key, span, _)| {
            span.contains(&frame) && !key.playing && key.inputs == 0
                && key.generation == revision && key.scene == snapshot.scene
                && key.backend == self.backend && key.proxy_enabled == self.proxy_enabled
                && key.project == project
        })?;
        let (span, image) = cache.promote(index)?;
        snapshot.displayed = span;
        self.queued = false;
        Some(image)
    }

    fn cancel_job(&mut self) {
        self.epoch = self.epoch.checked_add(1).expect("preview epoch exhausted");
    }

    fn invalidate(&mut self) {
        self.cancel_job();
        self.snapshot = None;
    }

    fn change_backend(&mut self, backend: Backend) {
        self.backend = backend;
        self.backend_revision = self.backend_revision.wrapping_add(1);
        // A hidden preview won't request another job until it is shown again.
        self.invalidate();
        self.queued = false;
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

pub(super) fn ffmpeg_only(view: &Gallery) -> bool {
    view.preview_queue.backend() == Backend::Fallback
}

pub(super) fn toggle_backend(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let backend = if ffmpeg_only(view) { Backend::Auto } else { Backend::Fallback };
    crate::plugins::preview::replace(if backend == Backend::Auto { &view.plugin_menu } else { &[] });
    view.open_menu = None;
    view.focus_handle.focus(window);
    change_backend(view, backend, cx);
    cx.notify();
}

pub(super) fn change_backend(view: &mut Gallery, backend: Backend, cx: &mut Context<Gallery>) {
    view.preview_queue.change_backend(backend);
    view.preview_image = None;
    invalidate_cache();
    queue_preview(view, false, cx);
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
    use super::{Backend, PreviewQueue};

    #[test]
    fn switching_during_playback_rejects_old_jobs_even_after_switching_back() {
        let mut queue = PreviewQueue::default();
        assert!(queue.request(false));
        let auto = queue.next().unwrap();
        assert_eq!(auto.backend, Backend::Auto);
        queue.change_backend(Backend::Fallback);
        assert!(!queue.request(false));
        let software = queue.next().unwrap();
        assert_eq!(software.backend, Backend::Fallback);
        assert!(!queue.accepts(auto));
        queue.change_backend(Backend::Auto);
        assert!(!queue.accepts(software));
        assert!(!queue.accepts(auto));
        assert!(!queue.request(false));
        let latest = queue.next().unwrap();
        assert!(queue.accepts(latest));
        assert_eq!(latest.backend, Backend::Auto);
    }

    #[test]
    fn preview_texture_survives_cached_seek_and_retires_once_after_eviction() {
        let mut cache = super::PreviewCache::default();
        let key = super::RenderKey {
            project: "test".into(),
            generation: 0,
            inputs: 0,
            backend: Backend::Auto,
            scene: 0,
            playing: false,
            proxy_enabled: false,
        };
        let first = super::display_image(image::RgbaImage::new(1, 1));
        let first_id = first.id;
        let second = super::display_image(image::RgbaImage::new(1, 1));
        let mut textures = super::PreviewTextures::default();
        assert!(textures.track(None).is_empty());
        cache.insert(key.clone(), 0..1, first.clone());
        assert!(textures.track(Some(&first)).is_empty());
        drop(first);
        assert!(textures.track(Some(&second)).is_empty());
        let (_, cached) = cache.get(&key, 0).unwrap();
        assert_eq!(cached.id, first_id);
        assert!(textures.track(Some(&cached)).is_empty());

        cache.begin_request(&super::RenderKey { generation: 1, ..key.clone() });
        assert!(cache.get(&key, 0).is_none());
        assert!(textures.track(Some(&second)).is_empty());
        drop(cached);
        let retired = textures.track(Some(&second));
        assert_eq!(retired.len(), 1);
        assert_eq!(retired[0].id, first_id);
        assert!(textures.track(None).is_empty());
        drop(second);
        assert_eq!(textures.track(None).len(), 1);
        assert!(textures.track(None).is_empty());
    }

    #[test]
    fn lru_cache_is_bounded_by_entries_and_bytes() {
        let mut cache = super::PreviewCache::default();
        let key = super::RenderKey {
            project: "test".into(),
            backend: Backend::Auto,
            generation: 0,
            inputs: 0,
            scene: 0,
            playing: false,
            proxy_enabled: false,
        };
        let first = super::display_image(image::RgbaImage::new(1, 1));
        cache.insert(key.clone(), 0..1, first.clone());
        for frame in 1..=super::PREVIEW_CACHE_ENTRIES as u64 {
            if frame == super::PREVIEW_CACHE_ENTRIES as u64 {
                assert!(std::sync::Arc::ptr_eq(&first, &cache.get(&key, 0).unwrap().1));
            }
            let mut pixels = image::RgbaImage::new(1, 1);
            pixels[(0, 0)][0] = frame as u8;
            cache.insert(key.clone(), frame..frame + 1, super::display_image(pixels));
        }
        assert_eq!(cache.frames.len(), super::PREVIEW_CACHE_ENTRIES);
        assert!(cache.get(&key, 1).is_none());
        assert!(cache.get(&key, 0).is_some());
        cache.insert(
            key,
            99..100,
            super::display_image(image::RgbaImage::new(4096, 3072)),
        );
        assert_eq!(cache.bytes, super::PREVIEW_CACHE_BYTES);
        assert_eq!(cache.frames.len(), 1);
    }

    #[test]
    fn edit_releases_stale_frames_and_cancels_outstanding_prefetch() {
        let mut cache = super::PreviewCache::default();
        let key = super::RenderKey {
            project: "edited".into(), backend: Backend::Auto, generation: 2, inputs: 0, scene: 0,
            playing: true, proxy_enabled: false,
        };
        let paused = super::RenderKey { playing: false, ..key.clone() };
        let new = super::RenderKey { generation: 3, ..key.clone() };
        let image = super::display_image(image::RgbaImage::new(1280, 720));
        cache.insert(paused.clone(), 0..1, image.clone());
        cache.insert(key.clone(), 1..2, super::display_image(image::RgbaImage::new(1280, 720)));
        cache.busy = Some((key.clone(), 2, Some(cache.generation)));
        let different_input = super::RenderKey { inputs: 1, ..paused.clone() };
        cache.begin_request(&different_input);
        assert!(cache.get(&different_input, 0).is_none());
        cache.begin_request(&paused);
        assert!(cache.get(&paused, 0).is_some());
        assert_eq!(cache.bytes, 2 * 1280 * 720 * 4);
        assert!(cache.get(&key, 1).is_some());
        let other = super::RenderKey { project: "other".into(), ..key.clone() };
        cache.insert(other.clone(), 0..1, super::display_image(image::RgbaImage::new(1, 1)));
        cache.begin_request(&new);
        assert_eq!(cache.bytes, 4);
        assert!(cache.get(&other, 0).is_some());
        assert!(cache.busy.unwrap().2.is_none());
        assert_eq!(std::sync::Arc::strong_count(&image), 1);
    }

    #[test]
    fn prefetch_fits_next_frames_without_displacing_the_current_one() {
        assert_eq!(super::lookahead(1280 * 720 * 4), super::LOOKAHEAD);
        assert_eq!(super::lookahead(2560 * 1440 * 4), 2);
        assert_eq!(super::lookahead(3840 * 2160 * 4), 0);
        assert_eq!(super::lookahead(super::PREVIEW_CACHE_BYTES + 1), 0);
    }

    #[test]
    fn identical_holds_merge_only_across_rendered_neighbors() {
        let mut cache = super::PreviewCache::default();
        let key = super::RenderKey {
            project: "hold".into(),
            backend: Backend::Auto,
            generation: 0,
            inputs: 0,
            scene: 0,
            playing: true,
            proxy_enabled: false,
        };
        let held = || super::display_image(image::RgbaImage::new(2, 1));
        cache.insert(key.clone(), 2..4, held());
        cache.insert(key.clone(), 5..6, held());
        assert!(cache.get(&key, 4).is_none());
        let (span, image) = cache.insert(key.clone(), 4..5, held());
        assert_eq!(span, 2..6);
        assert_eq!(cache.bytes, 8);
        assert!(std::sync::Arc::ptr_eq(&image, &cache.get(&key, 5).unwrap().1));

        let other = super::RenderKey { project: "other".into(), ..key.clone() };
        cache.insert(other, 6..7, held());
        assert!(cache.get(&key, 6).is_none());
        cache.insert(key.clone(), 6..7, super::display_image(image::RgbaImage::new(1, 2)));
        assert_eq!(cache.get(&key, 6).unwrap().0, 6..7);
    }

    #[test]
    fn paused_seek_only_reuses_the_current_full_quality_frame() {
        let mut queue = PreviewQueue::default();
        let mut snapshot = super::Snapshot::benchmark(std::sync::Arc::new(crate::Project::sample()), 100);
        let mut cache = super::PreviewCache { generation: snapshot.epoch, ..Default::default() };
        snapshot.input_paths = Some(Default::default());
        queue.snapshot = Some(snapshot);
        let key = super::RenderKey {
            backend: queue.backend, scene: 0, generation: 0, inputs: 0, playing: false,
            proxy_enabled: queue.proxy_enabled, project: "a".into(),
        };
        let image = super::display_image(image::RgbaImage::new(2, 2));
        cache.insert(key.clone(), 4..8, image.clone());
        cache.insert(super::RenderKey { playing: true, ..key }, 4..12,
            super::display_image(image::RgbaImage::new(1, 1)));
        queue.request(false);
        assert!(queue.cached_seek(&mut cache, "a", 0, 8).is_none());
        assert!(queue.cached_seek(&mut cache, "b", 0, 4).is_none());
        assert!(queue.cached_seek(&mut cache, "a", 1, 4).is_none());
        assert!(queue.queued);
        let hit = queue.cached_seek(&mut cache, "a", 0, 7).unwrap();
        assert!(std::sync::Arc::ptr_eq(&hit, &image));
        assert!(queue.next().is_none());
        cache.generation += 1;
        assert!(queue.cached_seek(&mut cache, "a", 0, 4).is_none());
    }

    #[test]
    fn static_playback_wakes_before_changes_and_after_invalidation() {
        let mut snapshot = super::Snapshot {
            project: std::sync::Arc::new(crate::Project::sample()),
            proxied: false,
            input_paths: None,
            scene: 0,
            revision: 9,
            epoch: 2,
            end: 100,
            displayed: 10..40,
        };
        assert!(!snapshot.can_hold(9, 9, || 2));
        assert!(snapshot.can_hold(10, 9, || 2));
        assert!(!snapshot.can_hold(15, 10, || 2));
        assert!(!snapshot.can_hold(15, 9, || 3));
        assert!(!snapshot.can_hold(40 - super::LOOKAHEAD, 9, || 2));
        assert!(!snapshot.can_hold(40, 9, || 2));
        snapshot.end = 40;
        assert!(snapshot.can_hold(39, 9, || 2));
    }

    #[test]
    fn read_ahead_skips_cached_frames_and_stops_at_scene_end() {
        let mut cache = super::PreviewCache::default();
        let key = super::RenderKey {
            project: "lookahead".into(),
            backend: Backend::Auto,
            generation: 0,
            inputs: 0,
            scene: 0,
            playing: true,
            proxy_enabled: false,
        };
        let image = super::display_image(image::RgbaImage::new(1, 1));
        cache.insert(key.clone(), 6..9, image.clone());
        assert!(std::sync::Arc::ptr_eq(&image, &cache.get(&key, 8).unwrap().1));
        assert!(cache.get(&key, 9).is_none());
        let software = super::RenderKey { backend: Backend::Fallback, ..key.clone() };
        assert!(cache.get(&software, 8).is_none());
        let mut edited = key.clone();
        edited.generation += 1;
        assert!(cache.get(&edited, 8).is_none());
        cache.ahead = Some((key, std::sync::Arc::new(crate::Project::sample()), 5..10));
        assert_eq!(cache.next_frame().unwrap().2, 5);
        assert_eq!(cache.next_frame().unwrap().2, 9);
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
        let mut project = std::sync::Arc::new(project);
        for scene in [0, 1] {
            if scene == 1 {
                let child = (*project).clone();
                std::sync::Arc::make_mut(&mut project).additional_scenes.push(child);
            }
            let frame = super::render_frame(&project, scene, 0, true, Backend::Fallback).unwrap();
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
    fn seek_rejects_stale_image_but_edit_also_discards_snapshot() {
        if !crate::plugins::registry::isolated() { return; }
        let mut queue = PreviewQueue::default();
        let project = std::sync::Arc::new(crate::Project::sample());
        queue.snapshot = Some(super::Snapshot::benchmark(project.clone(), 10));
        assert!(queue.request(false));
        let old = queue.next().unwrap();
        queue.cancel_job();
        assert!(!queue.accepts(old));
        let retained = queue.snapshot.as_ref().unwrap();
        assert!(std::sync::Arc::ptr_eq(&project, &retained.project));
        let (audio, scene) = queue.original(0).unwrap();
        assert_eq!(scene, 0);
        assert!(std::sync::Arc::ptr_eq(&audio, &project));
        assert!(queue.original(1).is_none());
        assert!(!retained.current(1, retained.epoch));
        assert!(!retained.current(0, retained.epoch.wrapping_add(1)));
        queue.toggle_proxy();
        assert!(std::sync::Arc::ptr_eq(&queue.original(0).unwrap().0, &project));
        queue.snapshot.as_mut().unwrap().proxied = true;
        assert!(queue.original(0).is_none());
        queue.toggle_proxy();
        assert!(queue.original(0).is_none());
        queue.snapshot.as_mut().unwrap().proxied = false;
        super::invalidate_cache();
        assert!(queue.original(0).is_none());
        queue.request(true);
        assert!(queue.snapshot.is_none());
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
