//! A generation stays cancelled even if the same package is immediately re-enabled.
use super::{Plugin, registry};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak, atomic::{AtomicBool, Ordering}},
};

// CLI and MCP may block on a provider or stdin for an arbitrary time. Start the
// watcher only on first execution, never on ordinary editor startup.
static MONITOR: std::sync::Once = std::sync::Once::new();
static STARTED: std::sync::Condvar = std::sync::Condvar::new();

fn monitor() {
    let mut stamp = registry::stamp();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        // A resident worker keeps its lease. With no live leases there is
        // nothing to revoke, even in an MCP server waiting on stdin for hours.
        let running = STARTED.wait_while(ACTIVE.lock().unwrap(), |active| {
            active.retain(|_, token| token.strong_count() != 0);
            active.is_empty()
        }).unwrap();
        drop(running);
        let latest = registry::stamp();
        if stamp != latest {
            stamp = latest;
            let running = snapshot();
            if !running.is_empty() {
                reconcile(running, &registry::list().unwrap_or_default(), None);
            }
        }
    });
}

type Running = BTreeMap<String, Weak<AtomicBool>>;
static ACTIVE: Mutex<Running> = Mutex::new(BTreeMap::new());

// Registry reads may overlap installation or re-enabling. Never apply an old
// list to a generation that started after the scan began.
pub(super) fn snapshot() -> Running {
    let mut active = ACTIVE.lock().unwrap();
    active.retain(|_, token| token.strong_count() != 0);
    active.clone()
}

#[derive(Clone)]
pub(crate) struct Lease(Arc<AtomicBool>);

impl Lease {
    pub(crate) fn start(plugin: &Plugin) -> Result<Self, String> {
        MONITOR.call_once(monitor);
        let token = {
            let mut active = ACTIVE.lock().unwrap();
            let slot = active.entry(plugin.manifest.plugin.id.clone()).or_default();
            slot.upgrade().unwrap_or_else(|| {
                let token = Arc::new(AtomicBool::new(false));
                *slot = Arc::downgrade(&token);
                STARTED.notify_one();
                token
            })
        };
        let lease = Self(token);
        lease.check(plugin)?;
        Ok(lease)
    }

    pub(crate) fn cancelled(&self) -> bool { self.0.load(Ordering::Acquire) }

    pub(crate) fn check(&self, plugin: &Plugin) -> Result<(), String> {
        if self.cancelled() { return Err("プラグインの実行は取り消されました。".into()); }
        registry::ensure_active(plugin)
    }
}

pub(super) fn reconcile(running: Running, plugins: &[Plugin], changed: Option<&str>) {
    let mut active = ACTIVE.lock().unwrap();
    let mut revoked = Vec::new();
    active.retain(|id, weak| {
        let Some(token) = weak.upgrade() else { return false };
        if !running.get(id).is_some_and(|old| old.ptr_eq(weak)) {
            return true;
        }
        if Some(id.as_str()) != changed && plugins.iter().any(|p| p.enabled && p.manifest.plugin.id == *id) {
            return true;
        }
        token.store(true, Ordering::Release);
        revoked.push(id.clone());
        false
    });
    drop(active);
    for id in revoked { super::worker::unload(&id); }
}
