use super::{Gallery, project_for_render, replace_preview_image, scene_render};
use gpui::Context;
use std::path::PathBuf;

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
        while let Ok(Some((job, mut project, scene, frame, playing, svg_renderer, position))) =
            this.update(cx, |view, cx| {
                let Some(job) = view.preview_queue.next() else {
                    if view.preview_image.is_none() { cx.notify(); }
                    return None;
                };
                let (mut project, scene) = project_for_render(view);
                // Slider drafts are private to this preview, never part of save, export or undo.
                if let Some((index, id, effect)) = &view.plugin_preview
                    && *index == view.active_scene_index && Some(*id) == view.selected_clip
                {
                    let active = if scene == 0 { &mut project } else { &mut project.additional_scenes[scene - 1] };
                    if let Some(clip) = active.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == *id) {
                        clip.plugin_effect = Some(effect.clone());
                    }
                }
                let position = view.preview_position_drag.as_ref().and_then(|drag| drag.command(&view.project));
                Some((job, project, scene, view.project.current_frame, view.is_playing, cx.svg_renderer(), position))
            })
        {
            let result = cx.background_executor().spawn(async move {
                if let Some(command) = position {
                    let active = if scene == 0 { &mut project } else { &mut project.additional_scenes[scene - 1] };
                    let _ = active.execute(command);
                }
                let bytes = render_frame(&project, scene, frame, playing);
                gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes?)
                    .to_image_data(svg_renderer).map_err(|e| e.to_string())
            }).await;
            if this.update(cx, |view, cx| {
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
            }).is_err() {
                break;
            }
        }
    }).detach();
}

pub(super) fn render_frame(project: &crate::Project, scene: usize, frame: u64, playing: bool) -> Result<Vec<u8>, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("dynamic-aero2-gpui/preview");
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let output = directory.join(format!("frame-{}-{}.png", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed)));
    let bytes = scene_render::preview(project, scene, frame, &output, playing)
        .and_then(|()| std::fs::read(&output).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(output);
    bytes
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
}

impl PreviewQueue {
    /// Queue the latest state. Timer ticks should pass `false` so they do not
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
        self.serial = self.serial.checked_add(1).expect("preview job serial exhausted");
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

    /// Whether any preview request has been made, including a non-invalidating one.
    pub fn has_requested(&self) -> bool {
        self.requested
    }
}

#[cfg(test)]
mod tests {
    use super::PreviewQueue;

    #[test]
    fn requests_coalesce_and_worker_stops_when_drained() {
        let mut queue = PreviewQueue::default();
        assert!(queue.request(false));
        let first = queue.next().unwrap();
        assert!(!queue.request(false));
        assert!(!queue.request(false));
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
