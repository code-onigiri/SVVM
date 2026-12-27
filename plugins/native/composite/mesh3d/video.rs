use super::*;
use std::process::{Child, Command, Stdio};

#[derive(Default)]
pub(super) struct Streams(VecDeque<Stream>);
struct Stream {
    clip: u64,
    path: String,
    stamp: std::fs::Metadata,
    size: [u32; 2],
    rate: [u32; 2],
    cursor: u64,
    remaining: u64,
    process: Child,
}
fn unchanged(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (a.dev(), a.ino(), a.ctime(), a.ctime_nsec())
            != (b.dev(), b.ino(), b.ctime(), b.ctime_nsec())
        {
            return false;
        }
    }
    a.len() == b.len() && a.modified().is_ok_and(|t| b.modified().ok() == Some(t))
}
impl Drop for Stream {
    fn drop(&mut self) {
        drop(self.process.stdout.take());
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Streams {
    // Only accelerate the common one-source-frame-per-tick case. Leave all
    // retiming, variable-rate media and unsupported inputs to plane_rgba.
    pub(super) fn next(
        &mut self,
        p: &Project,
        c: &Clip,
        frame: u64,
        size: [u32; 2],
    ) -> Option<Arc<image::RgbaImage>> {
        if c.playback.percent != 100.
            || c.playback.looped
            || svvm_core::speed::animated(c)
            || c.native_image_size
            || c.scene_ref.is_some()
        {
            return None;
        }
        let path = c.source.as_deref()?;
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let rate = [p.frame_rate_num, p.frame_rate_den];
        let cursor = c
            .source_start_frame
            .checked_add(frame.checked_sub(c.start_frame)?)?;
        let [w, h] = size;
        let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if len > 64 << 20 || len == 0 {
            return None;
        }
        let previous = self
            .0
            .iter()
            .position(|s| s.clip == c.id)
            .and_then(|i| self.0.remove(i));
        let mut stream = if let Some(s) = previous.filter(|s| {
            s.size == size
                && s.path == path
                && unchanged(&s.stamp, &meta)
                && s.rate == rate
                && cursor.checked_sub(s.cursor).is_some_and(|skip| {
                    skip < s.remaining && skip <= 6 && skip * len as u64 <= 16 << 20
                })
        }) {
            s
        } else {
            let [num, den] = svvm_renderer::media_audio::audio_info(Path::new(path))
                .ok()?
                .frame_rate?;
            if u64::from(num) * u64::from(rate[1]) != u64::from(den) * u64::from(rate[0]) {
                return None;
            }
            let count = (c.duration_frames - (frame - c.start_frame)).min(120);
            let start = cursor as f64 * rate[1] as f64 / rate[0] as f64;
            let filter = format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease,format=rgba,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:black@0"
            );
            let process = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file",
                    "-threads",
                    "2",
                    "-filter_threads",
                    "1",
                    "-ss",
                    &format!("{start:.9}"),
                    "-i",
                    path,
                    "-map",
                    "0:V:0",
                    "-an",
                    "-vf",
                    &filter,
                    "-fps_mode",
                    "passthrough",
                    "-frames:v",
                    &count.to_string(),
                    "-threads",
                    "1",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .ok()?;
            Stream {
                clip: c.id,
                path: path.into(),
                stamp: meta,
                size,
                rate,
                cursor,
                remaining: count,
                process,
            }
        };
        let mut pixels = vec![0; len];
        // Decode short forward seeks into the same buffer instead of restarting FFmpeg.
        while stream.cursor <= cursor {
            stream
                .process
                .stdout
                .as_mut()?
                .read_exact(&mut pixels)
                .ok()?;
            stream.cursor = stream.cursor.checked_add(1)?;
            stream.remaining -= 1;
        }
        if stream.remaining > 0 && frame - c.start_frame + 1 < c.duration_frames {
            self.0.push_front(stream);
            self.0.truncate(2);
        }
        Some(Arc::new(image::RgbaImage::from_raw(w, h, pixels)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consecutive_frames_share_decoder_and_seek_restarts_at_trim() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("rgb.mkv");
        let mut child = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgb24",
                "-s",
                "16x16",
                "-r",
                "30",
                "-i",
                "-",
                "-c:v",
                "ffv1",
            ])
            .arg(&path)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        for color in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0, 0, 0]] {
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(&color.repeat(256))
                .unwrap()
        }
        assert!(child.wait().unwrap().success());
        let p = crate::document::empty_timeline("Test".into(), [16, 16], [30, 1], 0, 48000);
        let mut c = crate::document::clip(1, "movie", 5, 3, ClipKind::Video);
        c.source = Some(path.to_string_lossy().into_owned());
        c.source_start_frame = 1;
        let mut streams = Streams::default();
        for (t, primary) in [(5, 1), (6, 2), (5, 1)] {
            let pid = streams.0.front().map(|s| s.process.id());
            let image = streams.next(&p, &c, t, [16, 16]).unwrap();
            assert!(image.get_pixel(8, 8)[primary] > 240);
            if t == 6 {
                assert_eq!(Some(streams.0[0].process.id()), pid)
            }
        }
        let end = streams.next(&p, &c, 7, [16, 16]).unwrap();
        assert_eq!(end.get_pixel(8, 8).0, [0, 0, 0, 255]);
        c.playback.percent = 50.;
        assert!(streams.next(&p, &c, 6, [16, 16]).is_none());
    }
}
