use std::{
    io::{BufRead, BufReader, Read},
    process::{Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering}, mpsc},
    thread, time::Duration,
};

pub(super) const CANCELLED: &str = "検出を中止しました。";

fn read_lines(mut log: impl BufRead, mut event: impl FnMut(&str) -> Result<(), String>) -> Result<String, String> {
    let mut line = Vec::new();
    let mut last = String::new();
    loop {
        line.clear();
        let n = log.by_ref().take(8192).read_until(b'\n', &mut line).map_err(|e| e.to_string())?;
        if n == 0 { return Ok(last); }
        if !line.ends_with(b"\n") { log.skip_until(b'\n').map_err(|e| e.to_string())?; }
        let text = String::from_utf8_lossy(&line);
        if text.trim().is_empty() { continue; }
        event(&text)?;
        last.clear();
        last.push_str(text.trim());
    }
}

pub(super) fn run(command: &mut Command, stop: &AtomicBool, event: impl FnMut(&str) -> Result<(), String> + Send) -> Result<(), String> {
    if stop.load(Ordering::Acquire) { return Err(CANCELLED.into()); }
    let mut child = command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("ffmpeg を起動できません: {e}"))?;
    let stderr = child.stderr.take().unwrap();
    // A static shot or uninterrupted speech can leave the pipe silent for minutes.
    let result = thread::scope(|scope| {
        let (send, recv) = mpsc::channel();
        scope.spawn(move || { let _ = send.send(read_lines(BufReader::new(stderr), event)); });
        let result = loop {
            if stop.load(Ordering::Acquire) { break Err(CANCELLED.into()); }
            match recv.recv_timeout(Duration::from_millis(25)) {
                Ok(result) => break result,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break Err("検出ログを取得できません。".into()),
            }
        };
        // Close the pipe before leaving the scope, which joins the reader.
        if result.is_err() { let _ = child.kill(); }
        result
    });
    let status = child.wait().map_err(|e| e.to_string())?;
    let last = result?;
    if !status.success() { return Err(if last.is_empty() { status.to_string() } else { last }); }
    Ok(())
}

#[test]
fn reads_events_across_buffers_and_skips_oversized_diagnostics() {
    let mut log = vec![b'x'; 16000];
    log.extend_from_slice(b"pts_time:9\nshowinfo pts_time:0.25 more\npts_time:1\nbad input");
    let mut events = Vec::new();
    let last = read_lines(BufReader::with_capacity(7, &log[..]), |line| {
        if line.contains("pts_time:") { events.push(line.trim().to_owned()); }
        Ok(())
    }).unwrap();
    assert_eq!(events, ["showinfo pts_time:0.25 more", "pts_time:1"]);
    assert_eq!(last, "bad input");
}
