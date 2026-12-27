//! Opt-in wall timings. FFmpeg tasks overlap: neither codec calls nor the
//! latency of frames travelling through a filter chain are exclusive CPU time.
use std::{collections::BTreeMap, sync::LazyLock, time::Instant};

pub(super) fn enabled() -> bool {
    static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var_os("SVVM_EXPORT_PROFILE").is_some_and(|v| v == "1"));
    *ENABLED
}

fn emit(stage: &str, seconds: f64, samples: u64) {
    eprintln!("SVVM_PROFILE {}", serde_json::json!({"stage":stage, "seconds":seconds, "samples":samples}));
}

pub(super) struct Timer(&'static str, Option<Instant>);
impl Timer {
    pub(super) fn start(stage: &'static str) -> Self {
        Self(stage, enabled().then(Instant::now))
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(t) = self.1 { emit(self.0, t.elapsed().as_secs_f64(), 1); }
    }
}

// Each pair brackets only its own chain. In particular, never time across
// fps/tpad: duplicated frames inherit the original frame's start timestamp.
pub(super) fn effects(chain: String, index: usize) -> String {
    if !enabled() || chain.is_empty() { return chain; }
    format!("bench=start,{chain}bench@svvm_effects{index}=stop,")
}

pub(super) fn overlay(main: &str, plane: &str, options: std::fmt::Arguments<'_>, label: &str) -> String {
    if enabled() {
        format!("[{main}]bench=start[clock{label}];[clock{label}][{plane}]overlay={options},bench@svvm_overlay{label}=stop[{label}]")
    } else {
        format!("[{main}][{plane}]overlay={options}[{label}]")
    }
}

#[derive(Default)]
pub(super) struct Timings(BTreeMap<&'static str, (f64, u64)>);

impl Timings {
    pub(super) fn consume(&mut self, line: &str) -> bool {
        let (stage, seconds) = if let Some(rest) = line.strip_prefix("bench:") {
            // -benchmark_all reports microseconds, including flush calls.
            let mut fields = rest.split_ascii_whitespace();
            // Concurrent FFmpeg workers can report a negative delta formatted
            // as uint64 (e.g. 18446744073709551612 for -4 µs). Omit that sample.
            let micros = fields.nth(4).and_then(|s| s.parse::<i64>().ok()).filter(|&n| n >= 0);
            if fields.next() != Some("real") { return false; }
            let stage = match fields.next() {
                Some("decode_video") => "decode_video",
                Some("decode_audio") => "decode_audio",
                Some("encode_video" | "flush_video") => "encode_video",
                Some("encode_audio" | "flush_audio") => "encode_audio",
                _ => return false,
            };
            let Some(us) = micros else { return true; };
            (stage, Some(us as f64 * 1e-6))
        } else if let Some(rest) = line.strip_prefix("[bench@svvm_") {
            let stage = if rest.starts_with("effects") { "effects_latency" } else { "overlay_latency" };
            (stage, rest.split_once("] t:").and_then(|(_, t)| t.split_ascii_whitespace().next()?.parse().ok()))
        } else { return false; };
        let Some(seconds) = seconds else { return false; };
        let entry = self.0.entry(stage).or_default();
        entry.0 += seconds;
        entry.1 += 1;
        true
    }

    pub(super) fn report(self) {
        for (stage, (seconds, samples)) in self.0 { emit(stage, seconds, samples); }
    }
}

#[test]
fn codec_flush_and_filter_latency_have_different_units() {
    let mut t = Timings::default();
    assert!(t.consume("bench:       1 user  2 sys   123 real encode_video 0.0"));
    assert!(t.consume("bench: 2 user 1 sys 877 real flush_video 0.0"));
    assert!(t.consume("bench: 170 user 26 sys 18446744073709551612 real encode_video 0.0"));
    assert_eq!(t.0["encode_video"].1, 2);
    assert!(t.consume("[bench@svvm_effects5 @ 0x123] t:0.123 avg:0.05 max:0.123 min:0"));
    assert!(!t.consume("[bench@svvm_effects5 @ 0x123] Failed to configure filter"));
    assert!((t.0["encode_video"].0 - 0.001).abs() < 1e-12);
    assert_eq!(t.0["effects_latency"], (0.123, 1));
}
