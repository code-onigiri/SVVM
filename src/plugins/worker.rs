//! Keep untrusted lifetimes out of the editor: a blocked native call can be stopped
//! without unwinding foreign frames or unloading code while a thread is executing it.
//! This is process isolation, not a permissions sandbox.
mod pixels;

use super::{Plugin, Command, native, registry, runtime::Lease};
use crate::Project;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    os::fd::OwnedFd,
    process::{Child, Stdio},
    sync::{Arc, Mutex, Weak},
};

pub(super) struct Worker {
    child: Mutex<Child>,
    channel: Mutex<(BufReader<UnixStream>, Weak<Project>)>,
    pixels: Option<memmap2::MmapRaw>,
    lease: Lease,
    // The parent removes private images even after a forced termination.
    _dir: tempfile::TempDir,
}

static WORKERS: Mutex<BTreeMap<String, Arc<Worker>>> = Mutex::new(BTreeMap::new());

fn write_line(out: &mut impl Write, prefix: &[u8], value: &impl serde::Serialize) -> std::io::Result<()> {
    let mut writer = std::io::BufWriter::new(out);
    writer.write_all(prefix)?;
    serde_json::to_writer(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

// A '{' line replaces the project prefix; a ',' line completes one native request.
fn write_frame(out: &mut impl Write, cached: &mut Weak<Project>, project: &Arc<Project>, suffix: &[u8]) -> std::io::Result<()> {
    // The weak reference keeps the address unique without keeping the snapshot alive.
    if cached.as_ptr() != Arc::as_ptr(project) {
        write_line(out, br#"{"api_version":3,"project":"#, project.as_ref())?;
        *cached = Arc::downgrade(project);
    }
    out.write_all(suffix)
}

fn read_frame(reader: &mut impl BufRead, input: &mut Vec<u8>, prefix_len: &mut usize) -> std::io::Result<bool> {
    match reader.fill_buf()?.first() {
        None => return Ok(false),
        Some(b'{') => {
            input.clear();
            reader.read_until(b'\n', input)?;
            if input.pop() != Some(b'\n') { return Err(std::io::ErrorKind::UnexpectedEof.into()); }
            *prefix_len = input.len();
        }
        Some(b',') if *prefix_len != 0 => input.truncate(*prefix_len),
        _ => return Err(std::io::ErrorKind::InvalidData.into()),
    }
    reader.read_until(b'\n', input)?;
    if input.pop() != Some(b'\n') { return Err(std::io::ErrorKind::UnexpectedEof.into()); }
    Ok(true)
}

impl Worker {
    fn spawn(args: &[&str], lease: Lease) -> Result<Self, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (parent, child) = UnixStream::pair().map_err(|e| e.to_string())?;
        let pixels = if args[0] == "--preview-worker" {
            let timeout = Some(std::time::Duration::from_secs(2));
            parent.set_read_timeout(timeout).and_then(|_| parent.set_write_timeout(timeout))
                .map_err(|e| e.to_string())?;
            pixels::offer(&parent).map_err(|e| e.to_string())?
        } else { None };
        let child = std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .args(args).env("TMPDIR", dir.path())
            .stdin(Stdio::from(OwnedFd::from(child))).stdout(Stdio::null()).process_group(0)
            .spawn().map_err(|e| e.to_string())?;
        let channel = Mutex::new((BufReader::new(parent), Weak::new()));
        Ok(Self { child: Mutex::new(child), channel, pixels, lease, _dir: dir })
    }

    pub(super) fn preview(id: &str, digest: &str, lease: Lease) -> Result<Self, String> {
        Self::spawn(&["--preview-worker", id, digest], lease)
    }

    pub(super) fn frame(&self, project: &Arc<Project>, suffix: &[u8], expected: usize) -> Result<Vec<u8>, String> {
        let (channel, cached) = &mut *self.channel.lock().unwrap();
        if self.lease.cancelled() { return Err("Plugin disabled".into()); }
        let mut exchange = || -> std::io::Result<Vec<u8>> {
            write_frame(channel.get_mut(), cached, project, suffix)?;
            // Hold the channel lock until the slot has been copied into the frame cache's own buffer.
            pixels::receive(channel, self.pixels.as_ref(), expected)
        };
        exchange().map_err(|e| e.to_string())
    }

    pub(super) fn stop(&self) {
        let mut child = self.child.lock().unwrap();
        if matches!(child.try_wait(), Ok(None)) {
            // This process owns the unreaped group leader. Do not signal a reused PID.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL); }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub(crate) fn unload(id: &str) {
    super::preview::stop(Some(id));
    let worker = WORKERS.lock().unwrap().remove(id);
    if let Some(worker) = worker { worker.stop(); }
}

pub(crate) fn unload_all() {
    super::preview::stop(None);
    let workers = std::mem::take(&mut *WORKERS.lock().unwrap());
    for worker in workers.values() { worker.stop(); }
}

pub(crate) fn loaded() -> Vec<String> {
    let mut ids: Vec<_> = WORKERS.lock().unwrap().keys().cloned().collect();
    super::preview::append_loaded(&mut ids);
    ids
}

pub(super) fn call(plugin: &Plugin, command: &Command, input: &Value, lease: &Lease) -> Result<Value, String> {
    let id = &plugin.manifest.plugin.id;
    let digest = registry::native_digest(plugin, command)?;
    let worker = {
        let mut workers = WORKERS.lock().unwrap();
        if lease.cancelled() { return Err("Plugin disabled".into()); }
        if let Some(worker) = workers.get(id) { worker.clone() } else {
            let worker = Arc::new(Worker::spawn(&["--native-worker", id], lease.clone())?);
            workers.insert(id.clone(), worker.clone());
            worker
        }
    };
    let (channel, _) = &mut *worker.channel.lock().unwrap();
    if worker.lease.cancelled() { return Err("Plugin disabled".into()); }
    let mut exchange = || -> std::io::Result<Result<Value, String>> {
        write_line(channel.get_mut(), b"", &(&command.id, &digest, input))?;
        let mut reply = Vec::new();
        (&mut *channel).take(8 * 1024 * 1024).read_until(b'\n', &mut reply)?;
        Ok(serde_json::from_slice(&reply)?)
    };
    match exchange() {
        Ok(result) => result,
        Err(e) => {
            let mut workers = WORKERS.lock().unwrap();
            if workers.get(id).is_some_and(|current| Arc::ptr_eq(current, &worker)) { workers.remove(id); }
            drop(workers);
            worker.stop();
            Err(format!("{id}: native worker stopped: {e}"))
        }
    }
}

pub(crate) fn serve(id: &str, preview_digest: Option<&str>) -> Result<(), String> {
    use std::os::fd::AsFd;
    // Only the private socket passed as stdin, never project-supplied paths or loader settings.
    let mut socket = UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned().map_err(|e| e.to_string())?);
    let mut reader = BufReader::new(socket.try_clone().map_err(|e| e.to_string())?);
    if let Some(expected) = preview_digest {
        // Pin the approved image for this worker's lifetime, never rehash it per frame.
        let plugin = registry::enabled(id)?;
        if registry::preview_digest(&plugin)? != expected { return Err("Plugin changed".into()); }
        let path = plugin.dir.join(plugin.manifest.plugin.preview.ok_or("Missing preview entry")?);
        let mut output = pixels::Output::open(&socket).map_err(|e| e.to_string())?;
        let mut input = Vec::new();
        let mut prefix_len = 0;
        while read_frame(&mut reader, &mut input, &mut prefix_len).map_err(|e| e.to_string())? {
            let len = native::preview(id, &path, expected, &mut input, prefix_len, output.buffer())?;
            output.send(&mut socket, len).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    for line in reader.lines() {
        let line = line.map_err(|e| e.to_string())?;
        // The host already serialized the payload. Validate the envelope and
        // borrow the JSON bytes for the duration of the synchronous ABI call.
        let (name, expected, input): (String, String, &serde_json::value::RawValue) =
            serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let result = (|| {
            let plugin = registry::enabled(id)?;
            let command = plugin.manifest.commands.iter().find(|c| c.id == name).ok_or("Unknown command")?;
            let digest = registry::native_digest(&plugin, command)?;
            if digest != expected { return Err("Plugin changed".into()); }
            native::call(id, &plugin.dir.join(&command.entry), &digest, input)
        })();
        drop(line);
        write_line(&mut socket, b"", &result).map_err(|e| e.to_string())?;
    }
    native::unload_all();
    Ok(())
}

#[test]
fn worker_lines_preserve_large_commands_and_report_disconnects() {
    let mut wire = Vec::new();
    let input = serde_json::json!({"caption": "実況\n字幕".repeat(1200)});
    let request = ("edit", "digest", &input);
    let result: Result<Value, String> = Err("失敗\n詳細".into());
    write_line(&mut wire, b"", &request).unwrap();
    write_line(&mut wire, b"", &result).unwrap();
    let mut lines = wire.as_slice().lines();
    let line = lines.next().unwrap().unwrap();
    let (_, _, payload): (&str, &str, &serde_json::value::RawValue) = serde_json::from_str(&line).unwrap();
    assert_eq!(payload.get(), serde_json::to_string(&input).unwrap());
    let line = lines.next().unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Result<Value, String>>(&line).unwrap(), result);
    let (mut sender, receiver) = UnixStream::pair().unwrap();
    drop(receiver);
    let mut cached = Weak::new();
    let project = Arc::new(Project::sample());
    assert!(write_frame(&mut sender, &mut cached, &project, b",\"frame\":0}\n").is_err());
    assert!(cached.upgrade().is_none());
}

#[test]
fn preview_wire_reuses_only_the_current_snapshot() {
    let a = Arc::new(Project::sample());
    let mut changed = Project::sample();
    changed.tracks = vec![crate::document::Track::empty_layer(1)];
    let b = Arc::new(changed);
    let mut cached = Weak::new();
    let mut wire = Vec::new();
    let mut input = Vec::new();
    let mut prefix_len = 0;
    let mut full_bytes = 0;
    for (frame, project) in [&a, &a, &a, &b, &b, &a].into_iter().enumerate() {
        let suffix = format!(r#","scene":0,"frame":{frame},"playing":true,"width":640,"height":360}}"#);
        let full = format!(r#"{{"api_version":3,"project":{}{}"#, serde_json::to_string(project.as_ref()).unwrap(), suffix);
        full_bytes += full.len() + 1;
        let start = wire.len();
        write_frame(&mut wire, &mut cached, project, format!("{suffix}\n").as_bytes()).unwrap();
        let mut line = &wire[start..];
        if matches!(frame, 1 | 2 | 4) {
            assert_eq!(line, format!("{suffix}\n").as_bytes());
        } else {
            assert_eq!(line.len(), full.len() + 2);
        }
        assert!(read_frame(&mut line, &mut input, &mut prefix_len).unwrap());
        assert!(line.is_empty());
        assert_eq!(input, full.as_bytes());
        assert_eq!(&input[prefix_len..], suffix.as_bytes());
    }
    eprintln!("6 preview frames: {} wire bytes vs {full_bytes} full JSON bytes", wire.len());
}
