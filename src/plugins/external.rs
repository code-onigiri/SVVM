use std::{
    io::{Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const MAX_OUTPUT: usize = 1024 * 1024;
const MAX_STDERR: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) fn run(entry: &Path, input: &serde_json::Value, cancelled: impl Fn() -> bool) -> Result<serde_json::Value, String> {
    let input = super::limited_input(input, Vec::new(), "plugin")?;
    let cwd = entry.parent().ok_or("plugin executable has no parent directory")?;
    let mut command = Command::new(entry);
    command
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Give the plugin its own process group so timeouts and spawned children are cleaned up.
    command.process_group(0);
    let mut child = command.spawn().map_err(|e| format!("start plugin: {e}"))?;
    let pid = child.id() as i32;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let stdin = child.stdin.take().unwrap();
    let too_large = Arc::new(AtomicBool::new(false));
    let out_flag = too_large.clone();
    let out_thread = thread::spawn(move || read_capped(stdout, MAX_OUTPUT, Some(out_flag)));
    let err_thread = thread::spawn(move || read_capped(stderr, MAX_STDERR, None));
    let in_thread = thread::spawn(move || {
        let mut stdin = stdin;
        let _ = stdin.write_all(&input);
    });

    let deadline = Instant::now() + TIMEOUT;
    let (status, timed_out) = loop {
        if cancelled() || too_large.load(Ordering::Relaxed) {
            kill_group(pid);
            break (child.wait().map_err(|e| format!("wait for plugin: {e}"))?, false);
        }
        if let Some(status) = child.try_wait().map_err(|e| format!("wait for plugin: {e}"))? {
            // A plugin may leave descendants holding the pipes open; do not let them outlive it.
            kill_group(pid);
            break (status, false);
        }
        if Instant::now() >= deadline {
            kill_group(pid);
            break (child.wait().map_err(|e| format!("wait for plugin: {e}"))?, true);
        }
        thread::sleep(Duration::from_millis(10));
    };
    let output = out_thread
        .join()
        .map_err(|_| "plugin stdout reader panicked")?
        .map_err(|e| format!("read plugin stdout: {e}"))?;
    let stderr = err_thread
        .join()
        .map_err(|_| "plugin stderr reader panicked")?
        .map_err(|e| format!("read plugin stderr: {e}"))?;
    let _ = in_thread.join();

    if cancelled() { return Err("Plugin disabled".into()); }
    if too_large.load(Ordering::Relaxed) {
        return Err("plugin output exceeds 1 MiB".into());
    }
    if timed_out {
        return Err("plugin timed out after 120 seconds".into());
    }
    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr);
        return Err(if detail.trim().is_empty() {
            format!("plugin exited with {status}")
        } else {
            format!("plugin exited with {status}: {}", detail.trim())
        });
    }
    serde_json::from_slice(&output).map_err(|e| format!("invalid plugin JSON output: {e}"))
}

fn read_capped(
    mut reader: impl Read,
    limit: usize,
    overflow: Option<Arc<AtomicBool>>,
) -> std::io::Result<Vec<u8>> {
    let mut kept = Vec::with_capacity(limit.min(8192));
    let mut buffer = [0; 8192];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            return Ok(kept);
        }
        let remaining = limit.saturating_sub(kept.len());
        kept.extend_from_slice(&buffer[..n.min(remaining)]);
        if n > remaining {
            if let Some(flag) = &overflow {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }
}

fn kill_group(pid: i32) {
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, time::SystemTime};

    struct Script(std::path::PathBuf);
    impl Script {
        fn new(body: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "svvm-plugin-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }
    }
    impl Drop for Script {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn runs_direct_executable_and_parses_json() {
        let script = Script::new("cat; printf '\\n'");
        assert_eq!(
            run(&script.0, &serde_json::json!({"ok": true}), || false).unwrap(),
            serde_json::json!({"ok": true})
        );
    }

    #[test]
    fn cancellation_discards_pending_output_and_kills_the_group() {
        let script = Script::new("sleep 5 & wait; echo '{}'");
        assert_eq!(run(&script.0, &serde_json::Value::Null, || true).unwrap_err(), "Plugin disabled");
    }

    #[test]
    fn reports_nonzero_exit() {
        let script = Script::new("echo bad >&2; exit 7");
        let error = run(&script.0, &serde_json::Value::Null, || false).unwrap_err();
        assert!(error.contains("bad") && error.contains("exit status: 7"), "{error}");
    }

    #[test]
    fn rejects_oversized_output() {
        let script = Script::new("head -c 1048577 /dev/zero");
        assert!(
            run(&script.0, &serde_json::Value::Null, || false)
                .unwrap_err()
                .contains("exceeds 1 MiB")
        );
    }
}
