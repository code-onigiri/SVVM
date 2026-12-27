//! A registry snapshot owns its workers. A retired snapshot cannot start another call.
use super::{Plugin, registry, runtime::Lease, worker::Worker};
use crate::Project;
use std::io::Write;
use std::sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}};

struct Engine {
    plugin: Plugin,
    retired: AtomicBool,
    worker: Mutex<Option<Arc<Worker>>>,
}

static ENGINES: LazyLock<Mutex<Arc<[Engine]>>> = LazyLock::new(|| Mutex::new(Arc::default()));
// A live MCP request can arrive without any change to plugins.json.
pub(crate) static RELOAD: AtomicU64 = AtomicU64::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);

impl Engine {
    fn worker(&self) -> Result<Arc<Worker>, String> {
        if let Some(worker) = self.worker.lock().unwrap().as_ref() { return Ok(worker.clone()); }
        // Verification may itself revoke the plugin. Never hold a worker lock across it.
        let lease = Lease::start(&self.plugin)?;
        let digest = registry::preview_digest(&self.plugin)?;
        let mut slot = self.worker.lock().unwrap();
        if self.retired.load(Ordering::Acquire) || lease.cancelled() { return Err("Plugin disabled".into()); }
        if let Some(worker) = slot.as_ref() { return Ok(worker.clone()); }
        let worker = Arc::new(Worker::preview(&self.plugin.manifest.plugin.id, &digest, lease)?);
        *slot = Some(worker.clone());
        Ok(worker)
    }

    fn stop(&self) {
        self.retired.store(true, Ordering::Release);
        let worker = self.worker.lock().unwrap().take();
        if let Some(worker) = worker { worker.stop(); }
    }
}

pub(crate) fn replace(plugins: &[Plugin]) {
    // Apply the live session's opt-in on startup, registry refresh and backend toggles.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--mcp-gui")
        && std::env::var("SVVM_MCP_PLUGINS").as_deref() != Ok("1")
    {
        return;
    }
    let next: Arc<[Engine]> = plugins.iter().filter(|p| p.enabled && p.manifest.plugin.preview.is_some())
        .map(|p| Engine { plugin: p.clone(), retired: AtomicBool::new(false), worker: Mutex::new(None) }).collect();
    let active = !next.is_empty();
    let old = std::mem::replace(&mut *ENGINES.lock().unwrap(), next);
    ACTIVE.store(active, Ordering::Release);
    for engine in old.iter() { engine.stop(); }
}

pub(super) fn stop(id: Option<&str>) {
    for engine in ENGINES.lock().unwrap().iter() {
        if id.is_none_or(|id| engine.plugin.manifest.plugin.id == id) { engine.stop(); }
    }
}

pub(super) fn append_loaded(ids: &mut Vec<String>) {
    for engine in ENGINES.lock().unwrap().iter() {
        let id = &engine.plugin.manifest.plugin.id;
        if engine.worker.lock().unwrap().is_some() && !ids.contains(id) { ids.push(id.clone()); }
    }
}

pub(crate) fn active() -> bool { ACTIVE.load(Ordering::Acquire) }

// A higher-priority renderer can decline on one frame and draw the next.
// Only reuse an interval when every candidate guarantees stable results.
pub(crate) fn needs_every_frame() -> bool {
    active() && ENGINES.lock().unwrap().iter().any(|e| !e.plugin.manifest.plugin.preview_static)
}

pub(crate) fn render(project: &Arc<Project>, scene: usize, frame: u64, playing: bool) -> Option<svvm_core::render::Bgra> {
    if !active() { return None; }
    let engines = ENGINES.lock().unwrap().clone();
    if engines.iter().all(|e| e.retired.load(Ordering::Acquire)) { return None; }
    let selected = project.scene(scene)?;
    let scale = (1280. / selected.width as f64).min(720. / selected.height as f64).min(1.);
    let even = |n: u32| ((n as f64 * scale).round() as u32).max(2) & !1;
    let (width, height) = (even(selected.width), even(selected.height));
    // Numeric fields only. Even two 20-digit indices and maximum dimensions fit.
    let mut buf = [0; 128];
    let mut suffix = &mut buf[..];
    writeln!(suffix, r#","scene":{scene},"frame":{frame},"playing":{playing},"width":{width},"height":{height}}}"#).ok()?;
    let remaining = suffix.len();
    let request = &buf[..buf.len() - remaining];
    for engine in engines.iter() {
        if engine.retired.load(Ordering::Acquire) { continue; }
        match engine.worker().and_then(|worker| worker.frame(project, request, (width * height * 4) as usize)) {
            Ok(bytes) if !bytes.is_empty() && !engine.retired.load(Ordering::Acquire) => return Some((width, height, bytes)),
            Ok(_) => continue,
            Err(error) => {
                if !engine.retired.load(Ordering::Acquire) {
                    eprintln!("{}: preview stopped: {error}", engine.plugin.manifest.plugin.id);
                    engine.stop();
                }
            }
        }
    }
    None
}
