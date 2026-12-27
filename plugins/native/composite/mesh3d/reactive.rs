use super::*;
use std::hash::{Hash, Hasher};

// Reuse the playback mix (including mute, retiming and effects). One second
// of PCM plus one FFT window; no audio process for graphs without this node.
#[derive(Default)]
pub(super) struct Window {
    data: Option<(u64, Vec<u8>)>,
}
impl Window {
    pub fn sample(&mut self, project: &Project, frame: u64) -> Result<Option<Metrics>, String> {
        let fps = project.frame_rate_num as f64 / project.frame_rate_den as f64;
        let chunk = (fps.floor() as u64).max(1);
        let start = frame - frame % chunk;
        let Some(mut cmd) = svvm_renderer::audio::mix_command(project, 0, start)? else {
            return Ok(None);
        };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        start.hash(&mut hash);
        let mut source = false;
        for arg in cmd.get_args() {
            arg.hash(&mut hash);
            if source {
                std::fs::metadata(arg)
                    .and_then(|m| m.modified())
                    .ok()
                    .hash(&mut hash);
            }
            source = arg == "-i";
        }
        let key = hash.finish();
        if self.data.as_ref().is_none_or(|(k, _)| *k != key) {
            let out = cmd
                .args([
                    "-ar", "48000", "-ac", "1", "-t", "1.022", "-f", "f32le", "pipe:1",
                ])
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(format!(
                    "AudioReactive: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
            self.data = Some((key, out.stdout));
        }
        let offset = 4 * ((frame - start) as f64 * 48000. / fps).round() as usize;
        let data = &self.data.as_ref().unwrap().1;
        let mut pcm = [0.; 1024];
        for (s, bytes) in pcm
            .iter_mut()
            .zip(data.get(offset..).unwrap_or_default().chunks_exact(4))
        {
            let v = f32::from_le_bytes(bytes.try_into().unwrap());
            if v.is_finite() {
                *s = v.clamp(-2., 2.)
            }
        }
        Ok(Some(Metrics::analyze(pcm)))
    }
}

pub(super) struct Metrics {
    level: f32,
    peak: f32,
    wave: f32,
    ranges: [f32; 3],
    bands: [f32; 32],
    waveform: [f32; 64],
}
impl Metrics {
    fn analyze(samples: [f32; 1024]) -> Self {
        let mag = svvm_renderer::audio_spectrum::hann_magnitudes(samples);
        let bin = 48000. / 1024.;
        let compress = |x: f32| ((1. + 12. * x).log10() / 1.12).clamp(0., 1.);
        let range = |lo: f32, hi: f32, gain: f32| {
            let vs = &mag[(lo / bin).ceil() as usize..(hi / bin).ceil() as usize];
            compress(vs.iter().sum::<f32>() * gain / vs.len() as f32)
        };
        let edge = |i: usize| 30. * (16000f32 / 30.).powf(i as f32 / 32.) / bin;
        Self {
            level: (2. * (samples.iter().map(|v| v * v).sum::<f32>() / 1024.).sqrt()).min(1.),
            peak: samples.iter().map(|v| v.abs()).fold(0., f32::max).min(1.),
            wave: (samples[..64].iter().sum::<f32>() / 64.).clamp(-1., 1.),
            ranges: [
                range(20., 250., 1.4),
                range(250., 2500., 2.2),
                range(2500., 16000., 3.5),
            ],
            bands: std::array::from_fn(|i| {
                compress(
                    1.8 * mag[(edge(i).floor() as usize).max(1)..=edge(i + 1).ceil() as usize]
                        .iter()
                        .copied()
                        .fold(0., f32::max),
                )
            }),
            waveform: std::array::from_fn(|i| samples[i * 16].clamp(-1., 1.)),
        }
    }
    pub fn get(&self, socket: &str, pos: Option<f32>, gain: f32) -> f32 {
        let interp = |v: &[f32], x: f32| {
            let t = x.clamp(0., 1.) * (v.len() - 1) as f32;
            let i = t as usize;
            v[i] + (v[(i + 1).min(v.len() - 1)] - v[i]) * t.fract()
        };
        let value = match socket {
            "peak" => self.peak,
            "bass" => self.ranges[0],
            "mid" => self.ranges[1],
            "treble" => self.ranges[2],
            "bandvalue" => interp(&self.bands, pos.unwrap_or(0.2)),
            "wave" => pos.map_or(self.wave, |p| interp(&self.waveform, p)),
            _ => self.level,
        };
        (value * gain.max(0.)).clamp(-1., 1.)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frequency_bands_and_waveform_follow_pcm() {
        let tone = |k: f32| {
            Metrics::analyze(std::array::from_fn(|i| {
                0.5 * (i as f32 * std::f32::consts::TAU * k / 1024.).sin()
            }))
        };
        let bass = tone(2.);
        let mid = tone(24.);
        let high = tone(128.);
        assert!(
            bass.ranges[0] > mid.ranges[0]
                && mid.ranges[1] > high.ranges[1]
                && high.ranges[2] > bass.ranges[2]
        );
        assert!((bass.level - 0.7071).abs() < 0.001);
        assert!(bass.get("wave", Some(24. / 63.), 1.) < -0.49);
        assert_eq!(bass.get("peak", None, 3.), 1.);
    }
}
