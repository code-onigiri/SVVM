const FRAMES: usize = 800;
const RMS: usize = 6;
const MOMENTARY: usize = 24;
const SHORT_TERM: usize = 180;
const HOLD_TICKS: usize = 600;
const FLOOR_DB: f32 = -60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub peak: [f32; 3],
    pub rms: [f32; 3],
    pub hold: [f32; 3],
}

impl Default for Levels {
    fn default() -> Self { Self { peak: [FLOOR_DB; 3], rms: [FLOOR_DB; 3], hold: [FLOOR_DB; 3] } }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 3],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[1] * self.y[0]
            - self.a[2] * self.y[1];
        self.x[1] = self.x[0];
        self.x[0] = x;
        self.y[1] = self.y[0];
        self.y[0] = y;
        y
    }

    fn k_weighting() -> (Self, Self) {
        // ITU-R BS.1770, tables 1 and 2 for 48 kHz.
        (Self {
            b: [1.53512485958697, -2.69169618940638, 1.19839281085285],
            a: [1., -1.69065929318241, 0.73248077421585],
            ..Self::default()
        }, Self {
            b: [1., -2., 1.],
            a: [1., -1.99004745483398, 0.99007225036621],
            ..Self::default()
        })
    }
}

pub struct Analyzer {
    tick: usize,
    peak_db: [f32; 3],
    hold_db: [f32; 3],
    hold_age: [usize; 3],
    rms_ring: [[f64; 2]; RMS],
    weighted_ring: [f64; SHORT_TERM],
    shelf: [Biquad; 2],
    high_pass: [Biquad; 2],
}

impl Default for Analyzer {
    fn default() -> Self {
        let (s, hp) = Biquad::k_weighting();
        Self {
            tick: 0,
            peak_db: [FLOOR_DB; 3],
            hold_db: [FLOOR_DB; 3],
            hold_age: [HOLD_TICKS + 1; 3],
            rms_ring: [[0.; 2]; RMS],
            weighted_ring: [0.; SHORT_TERM],
            shelf: [s; 2],
            high_pass: [hp; 2],
        }
    }
}

impl Analyzer {
    /// Analyze 800 interleaved stereo frames of 48 kHz little-endian f32 PCM.
    pub fn process(&mut self, block: &[u8; 6400]) -> Levels {
        let mut peak = [0.0f32; 2];
        let mut energy = [0.; 2];
        let mut weighted = 0.;
        for frame in 0..FRAMES {
            let offset = frame * 8;
            let left = f32::from_le_bytes(block[offset..offset + 4].try_into().unwrap());
            let right = f32::from_le_bytes(block[offset + 4..offset + 8].try_into().unwrap());
            let samples = [left, right];
            for ch in 0..2 {
                let sample = if samples[ch].is_finite() { f64::from(samples[ch]) } else { 0.0 };
                peak[ch] = peak[ch].max(sample.abs() as f32);
                energy[ch] += sample * sample;
                let filtered = self.high_pass[ch].process(self.shelf[ch].process(sample));
                weighted += filtered * filtered;
            }
        }
        self.rms_ring[self.tick % RMS] = energy;
        self.weighted_ring[self.tick % SHORT_TERM] = weighted;
        self.tick += 1;
        let rms = |ch: usize| {
            let sum: f64 = self.rms_ring.iter().map(|e| e[ch]).sum();
            db((sum / (RMS * FRAMES) as f64).sqrt() as f32)
        };
        let loudness = |ticks: usize| {
            if self.tick < ticks { return FLOOR_DB; }
            let sum: f64 = (self.tick - ticks..self.tick).map(|i| self.weighted_ring[i % SHORT_TERM]).sum();
            loudness_db(sum / (ticks * FRAMES) as f64)
        };
        let raw_db = [db(peak[0]), db(peak[1]), loudness(MOMENTARY)];
        for ch in 0..3 {
            self.peak_db[ch] = raw_db[ch].max(self.peak_db[ch] - 0.5);
            self.hold_age[ch] += 1;
            if raw_db[ch] >= self.hold_db[ch] || self.hold_age[ch] > HOLD_TICKS {
                self.hold_db[ch] = raw_db[ch];
                self.hold_age[ch] = 0;
            }
        }

        Levels {
            peak: self.peak_db,
            rms: [rms(0), rms(1), loudness(SHORT_TERM)],
            hold: self.hold_db,
        }
    }
}

fn db(amplitude: f32) -> f32 {
    if amplitude < 0.001 { FLOOR_DB } else { 20.0 * amplitude.log10() }
}

fn loudness_db(mean_square: f64) -> f32 {
    if mean_square <= 0.0 { FLOOR_DB } else { (-0.691 + 10.0 * mean_square.log10()).max(FLOOR_DB as f64) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(sample: impl Fn(usize, usize) -> f32) -> [u8; 6400] {
        let mut bytes = [0; 6400];
        for frame in 0..FRAMES {
            for ch in 0..2 {
                let offset = (frame * 2 + ch) * 4;
                bytes[offset..offset + 4].copy_from_slice(&sample(frame, ch).to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn non_finite_samples_do_not_poison_loudness() {
        let mut analyzer = Analyzer::default();
        let invalid = block(|_, ch| if ch == 0 { f32::NAN } else { f32::INFINITY });
        assert_eq!(analyzer.process(&invalid), Levels::default());
        let tone = block(|i, _| (std::f32::consts::TAU * i as f32 / 40.).sin());
        for _ in 1..MOMENTARY { analyzer.process(&tone); }
        assert!(analyzer.process(&tone).peak[2] > FLOOR_DB);
    }

    #[test]
    fn tone_silence_and_channels_are_calibrated() {
        let mut analyzer = Analyzer::default();
        // Exactly 20 cycles per repeated block, including full-scale peaks.
        let tone = block(|i, ch| if ch == 0 { (std::f32::consts::TAU * i as f32 / 40.).sin() } else { 0.0 });
        let levels = analyzer.process(&tone);
        assert!((levels.peak[0]).abs() < 0.001);
        assert_eq!(levels.peak[1], FLOOR_DB);
        let mut levels = levels;
        for _ in 0..5 { levels = analyzer.process(&tone); }
        assert!((levels.rms[0] + 3.0103).abs() < 0.02);
        assert_eq!(levels.rms[1], FLOOR_DB);
        for _ in 0..180 { levels = analyzer.process(&[0; 6400]); }
        assert_eq!(levels.peak[0], FLOOR_DB);
        assert_eq!(levels.rms[0], FLOOR_DB);
        assert!(levels.peak[2].is_finite() && levels.rms[2].is_finite());
    }

    #[test]
    fn full_scale_1khz_mono_is_minus_three_lufs() {
        let mut analyzer = Analyzer::default();
        let mut levels = Levels::default();
        for tick in 0..SHORT_TERM {
            levels = analyzer.process(&block(|i, ch| if ch == 1 { 0. } else {
                (std::f64::consts::TAU * ((tick * FRAMES + i) % 48) as f64 / 48.).sin() as f32
            }));
        }
        for value in [levels.peak[2], levels.rms[2]] {
            assert!((value + 3.).abs() < 0.05, "{value}");
        }
    }

    #[test]
    fn peak_hold_expires_after_ten_seconds() {
        let mut analyzer = Analyzer::default();
        let impulse = block(|i, ch| if i == 0 && ch == 0 { 1.0 } else { 0.0 });
        assert_eq!(analyzer.process(&impulse).hold[0], 0.0);
        let mut levels = Levels::default();
        for _ in 0..600 { levels = analyzer.process(&[0; 6400]); }
        assert_eq!(levels.hold[0], 0.0);
        levels = analyzer.process(&[0; 6400]);
        assert_eq!(levels.hold[0], FLOOR_DB);
    }
}
