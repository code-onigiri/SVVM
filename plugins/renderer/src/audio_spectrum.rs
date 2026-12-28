use crate::document::{AudioSpectrumChannel, AudioSpectrumDataType, AudioSpectrumDirection, AudioSpectrumLayout, AudioSpectrumType, Shape};
use std::{cell::RefCell, path::Path, process::Command};
use tiny_skia::{FillRule, Mask, PathBuilder, Rect, Stroke, Transform};

const RATE: usize = 48_000;

struct Window {
    source: String,
    modified: std::time::SystemTime,
    start: usize,
    bytes: Vec<u8>,
}

thread_local! {
    // Keep one bounded decode window per rendering thread, not whole soundtracks.
    static AUDIO: RefCell<Option<Window>> = const { RefCell::new(None) };
    static PHASES: RefCell<Vec<(f32, f32)>> = const { RefCell::new(Vec::new()) };
    static IMAG: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    static HANN: [f32; 1024] = std::array::from_fn(|i|
        0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / 1023.).cos());
}

fn samples(source: &str, start: i64, count: usize, channel: AudioSpectrumChannel) -> Result<Vec<f32>, String> {
    let mut mono = vec![0.; count];
    let pad = start.saturating_neg().clamp(0, count as i64) as usize;
    if pad == count { return Ok(mono); }
    let start = start.max(0) as usize;
    let modified = Path::new(source).metadata().and_then(|m| m.modified()).map_err(|e| format!("{source}: {e}"))?;
    AUDIO.with_borrow_mut(|cache| {
        if !cache.as_ref().is_some_and(|w| w.source == source && w.modified == modified &&
            start >= w.start && start - w.start <= (RATE * 12).saturating_sub(count - pad)) {
            let data = Command::new("ffmpeg")
                .args(["-v", "error", "-nostdin", "-protocol_whitelist", "file,pipe", "-ss"])
                .arg(format!("{:.9}", start as f64 / RATE as f64))
                .arg("-i").arg(source)
                .args(["-t", "12", "-map", "0:a:0", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1"])
                .output().map_err(|e| e.to_string())?;
            if !data.status.success() { return Err(format!("{source}: {}", String::from_utf8_lossy(&data.stderr))); }
            *cache = Some(Window { source: source.into(), modified, start, bytes: data.stdout });
        }
        let w = cache.as_ref().unwrap();
        let offset = (start - w.start).saturating_mul(8);
        let available = w.bytes.get(offset..).unwrap_or_default().chunks_exact(8);
        for (out, pair) in mono[pad..].iter_mut().zip(available) {
            let l = f32::from_le_bytes(pair[..4].try_into().unwrap());
            let r = f32::from_le_bytes(pair[4..].try_into().unwrap());
            *out = match channel {
                AudioSpectrumChannel::Left => l,
                AudioSpectrumChannel::Right => r,
                AudioSpectrumChannel::Both => (l + r) * 0.5,
            };
        }
        Ok(mono)
    })
}

fn fft(real: &mut [f32], imag: &mut [f32]) {
    let n = real.len();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - n.ilog2());
        if i < j { real.swap(i, j); }
    }
    PHASES.with_borrow_mut(|phases| {
        if phases.len() != n / 2 {
            phases.clear();
            phases.extend((0..n / 2).map(|k| (-std::f32::consts::TAU * k as f32 / n as f32).sin_cos()));
        }
        butterflies(real, imag, phases);
    });
}

pub fn hann_magnitudes(mut samples: [f32; 1024]) -> [f32; 512] {
    let mut imag = [0.; 1024];
    HANN.with(|weights| {
        for (s, weight) in samples.iter_mut().zip(weights.iter()) {
            *s *= *weight;
        }
    });
    fft(&mut samples, &mut imag);
    std::array::from_fn(|i| samples[i].hypot(imag[i]) / 256.)
}

fn spectrum(mut real: Vec<f32>, shape: Shape, count: usize) -> Vec<f32> {
    let n = real.len();
    IMAG.with_borrow_mut(|imag| {
        imag.clear();
        imag.resize(n, 0.);
        fft(&mut real, imag);
        let range = shape.audio_spectrum_frequency_range / 100.;
        let start = (1. - range) * shape.audio_spectrum_frequency_position / 100.;
        let edge = |i| 20. * (RATE as f32 / 40.).powf(start + range * i as f32 / count as f32);
        let volume = shape.audio_spectrum_volume;
        let denominator = 100. * (n as f32 / 2.).sqrt();
        let threshold = 10f32.powf(-5. / 20.);
        let mut lo = edge(0);
        (0..count).map(|i| {
            let hi = edge(i + 1);
            let a = ((lo * n as f32 / RATE as f32).max(0.) as usize).min(n / 2);
            let b = ((hi * n as f32 / RATE as f32).max(0.) as usize).min(n / 2);
            let avg = (a..=b).map(|j| real[j].hypot(imag[j])).sum::<f32>() / (b - a + 1) as f32;
            let f2 = ((lo + hi) * 0.5).powi(2);
            let weight = 148840000. * f2 * f2 / ((f2 + 424.36) * ((f2 + 11599.29) * (f2 + 544496.4)).sqrt() * (f2 + 148840000.));
            let v = avg * weight * volume / denominator;
            let value = if v > threshold { (threshold * (v / threshold).powf(2. / 3.)).min(1.) } else { v };
            lo = hi;
            value
        }).collect()
    })
}

fn butterflies(real: &mut [f32], imag: &mut [f32], phases: &[(f32, f32)]) {
    let n = real.len();
    let mut size = 2;
    while size <= n {
        let half = size / 2;
        let stride = n / size;
        // Process each butterfly block contiguously instead of striding across
        // the whole spectrum once for every phase.
        for (r, im) in real.chunks_exact_mut(size).zip(imag.chunks_exact_mut(size)) {
            let (a, b) = r.split_at_mut(half);
            let (u, v) = im.split_at_mut(half);
            for k in 0..half {
                let (s, c) = phases[k * stride];
                let x = c * b[k] - s * v[k];
                let y = s * b[k] + c * v[k];
                b[k] = a[k] - x;
                v[k] = u[k] - y;
                a[k] += x;
                u[k] += y;
            }
        }
        size *= 2;
    }
}

fn amplitudes(shape: Shape, source: &str, seconds: f64) -> Result<Vec<f32>, String> {
    let position = ((seconds + f64::from(shape.audio_spectrum_content_offset)) * RATE as f64).round() as i64;
    let count = shape.audio_spectrum_frequency_resolution.clamp(1., 1024.) as usize;
    if shape.audio_spectrum_data_type == AudioSpectrumDataType::Waveform {
        let n = (shape.audio_spectrum_duration * RATE as f32).max(1.) as usize;
        let mut data = samples(source, position, n, shape.audio_spectrum_channel)?;
        let resolution = (shape.audio_spectrum_waveform_resolution / 100.).max(1. / n as f32);
        let bins = (n as f32 * resolution).max(1.) as usize;
        let gain = shape.audio_spectrum_volume / 100.;
        // Resolution never exceeds 100%, so unread samples are always ahead.
        for i in 0..bins {
            let sample = data[((i as f32 / resolution) as usize).min(n - 1)];
            data[i] = (if shape.audio_spectrum_absolute { sample.abs() } else { sample }) * gain;
        }
        data.truncate(bins);
        return Ok(data);
    }
    let first = 20. * (RATE as f32 / 40.).powf(1. / count as f32);
    let n = ((shape.audio_spectrum_smooth.clamp(1., 10.).floor() * RATE as f32 / first) as usize).max(2).next_power_of_two();
    let data = samples(source, position.saturating_sub(n as i64), n, shape.audio_spectrum_channel)?;
    Ok(spectrum(data, shape, count))
}

fn rect(mask: &mut Mask, x: f32, y: f32, w: f32, h: f32) {
    if w <= 0.0 || h <= 0.0 { return; }
    let Some(rect) = Rect::from_xywh(x, y, w, h) else { return; };
    mask.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, Transform::identity());
}

// Subpixel bars vanish when rasterized individually. Preserve both peaks
// of each display column without cancelling opposite phases.
fn columns(values: &[f32], length: f32) -> (usize, impl Iterator<Item = (usize, f32)> + '_) {
    let count = values.len().min(length.ceil().max(1.) as usize);
    let peaks = (0..count).flat_map(move |i| {
        let samples = &values[i * values.len() / count..(i + 1) * values.len() / count];
        let (lo, hi) = samples.iter().fold((0_f32, 0_f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        [lo, hi].into_iter().filter(|&v| v != 0.).map(move |v| (i, v))
    });
    (count, peaks)
}

fn radial_rect(mask: &mut Mask, rotation: Transform, r0: f32, r1: f32, width: f32) {
    if let Some(rect) = Rect::from_xywh(-width / 2., -r0.max(r1), width, (r1-r0).abs()) {
        mask.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, rotation);
    }
}

fn linear_bezier(mask: &mut Mask, values: &[f32], width: f32, height: f32, line_only: bool, thickness: f32) {
    if values.is_empty() { return; }
    let span = width / values.len() as f32;
    let mut path = PathBuilder::new();
    let point = |index: isize| {
        let x = if index < 0 { -width * 0.5 } else if index >= values.len() as isize { width * 0.5 } else { -width * 0.5 + span * (index as f32 + 0.5) };
        let index = if line_only { index.clamp(0, values.len() as isize - 1) } else { index };
        let y = if index < 0 || index >= values.len() as isize { 0. } else { -height * values[index as usize] };
        (x, y)
    };
    let center = Transform::from_translate(mask.width() as f32 / 2., mask.height() as f32 / 2.);
    path.move_to(-width / 2., point(-1).1);
    for index in -1..values.len() as isize {
        let p0 = point(index - 1); let p1 = point(index); let p2 = point(index + 1); let p3 = point(index + 2);
        let c1 = (p1.0 + (p2.0 - p0.0) / 6., p1.1 + (p2.1 - p0.1) / 6.);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6., p2.1 - (p3.1 - p1.1) / 6.);
        path.cubic_to(c1.0, c1.1, c2.0, c2.1, p2.0, p2.1);
    }
    if !line_only { path.close(); }
    let Some(path) = path.finish() else { return; };
    if line_only {
        if let Some(stroke) = path.stroke(&Stroke { width: thickness.max(0.1), ..Default::default() }, 1.0) {
            mask.fill_path(&stroke, FillRule::Winding, true, center);
        }
    } else { mask.fill_path(&path, FillRule::Winding, true, center); }
}

pub(crate) fn render_mask(shape: Shape, source: Option<&str>, seconds: f64, width: usize, height: usize) -> Result<Mask, String> {
    let mut mask = Mask::new(width as u32, height as u32).ok_or("Invalid audio spectrum dimensions")?;
    let Some(source) = source else { return Ok(mask); };
    let values = amplitudes(shape, source, seconds)?;
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    let upward = matches!(shape.audio_spectrum_direction, AudioSpectrumDirection::Upward | AudioSpectrumDirection::Both);
    let downward = matches!(shape.audio_spectrum_direction, AudioSpectrumDirection::Downward | AudioSpectrumDirection::Both);
    match shape.audio_spectrum_type {
        AudioSpectrumType::Bar | AudioSpectrumType::Blocks => {
            let circular = shape.audio_spectrum_layout == AudioSpectrumLayout::Circular;
            let bars = shape.audio_spectrum_type == AudioSpectrumType::Bar;
            let radius = shape.width / 2.;
            let length = if circular { std::f32::consts::TAU * radius } else { shape.width };
            let (count, levels) = columns(&values, length);
            let span = length / count as f32;
            let bw = span.min(if bars { shape.audio_spectrum_thickness } else { shape.audio_spectrum_block_width });
            let blocks = shape.audio_spectrum_blocks.floor();
            let step = shape.height / blocks;
            let bh = shape.audio_spectrum_block_height.min(step);
            let gap = (step - bh) / 2.;
            let center_offset = if circular && count > 2 {
                bw / (2. * (std::f32::consts::PI / count as f32).tan())
            } else { 0. };
            let inner_limit = (radius - center_offset).max(0.);
            for (i, value) in levels {
                let x = cx - radius + span * i as f32 + (span - bw) / 2.;
                let rotation = if circular {
                    Transform::from_rotate(360. * i as f32 / count as f32).post_translate(cx, cy)
                } else { Transform::identity() };
                let mut draw = |start: f32, end: f32, outside: bool| {
                    if circular {
                        let sign = if outside { 1. } else { -1. };
                        radial_rect(&mut mask, rotation, radius + sign * start, radius + sign * end, bw);
                    } else {
                        let y = if outside { cy - start.max(end) } else { cy + start.min(end) };
                        rect(&mut mask, x, y, bw, (end - start).abs());
                    }
                };
                if bars {
                    if upward { draw(0., value * shape.height, true); }
                    if downward {
                        let h = if circular { (value * (shape.height - center_offset).max(0.)).min(inner_limit) }
                            else { value * shape.height };
                        draw(0., h, false);
                    }
                    continue;
                }
                if bh == 0. || (circular && value < 0.) { continue; }
                let n = ((value.abs().min(1.) * blocks) as usize).max(usize::from(!circular));
                let first = if shape.audio_spectrum_edge_only { n.saturating_sub(1) } else { 0 };
                let sign = value.signum();
                // Adjacent subpixel blocks share a raster row; paint each row once.
                let stride = (1. / step).floor().max(1.) as usize;
                for block in (first..n).step_by(stride) {
                    let start = (gap + block as f32 * step) * sign;
                    let end = start + sign * (bh * stride.min(n - block) as f32);
                    if upward { draw(start, end, true); }
                    if downward && (!circular || (block+1) as f32 * step <= inner_limit) {
                        draw(start, end, false);
                    }
                }
            }
        }
        AudioSpectrumType::Bezier => match shape.audio_spectrum_layout {
            AudioSpectrumLayout::Linear => {
                if upward { linear_bezier(&mut mask, &values, shape.width, shape.height, shape.audio_spectrum_line_only, shape.audio_spectrum_thickness); }
                if downward { linear_bezier(&mut mask, &values, shape.width, -shape.height, shape.audio_spectrum_line_only, shape.audio_spectrum_thickness); }
            }
            AudioSpectrumLayout::Circular => {
                let mut path = PathBuilder::new();
                let mut ring = |height: f32| {
                    let n = values.len();
                    let point = |i: usize| {
                        let i = i % n;
                        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
                        let r = (shape.width * 0.5 + values[i] * height).max(0.);
                        let (s, c) = angle.sin_cos();
                        (cx + c*r, cy + s*r)
                    };
                    let first = point(0);
                    path.move_to(first.0, first.1);
                    for i in 0..n {
                        let (a,b,c,d) = (point(i+n-1), point(i), point(i+1), point(i+2));
                        path.cubic_to(b.0+(c.0-a.0)/6., b.1+(c.1-a.1)/6.,
                            c.0-(d.0-b.0)/6., c.1-(d.1-b.1)/6., c.0,c.1);
                    }
                    path.close();
                };
                if shape.audio_spectrum_line_only {
                    ring(if upward { shape.height } else { -shape.height });
                } else {
                    ring(if upward { shape.height } else { 0. });
                    ring(if downward { -shape.height } else { 0. });
                }
                if let Some(path) = path.finish() {
                    if shape.audio_spectrum_line_only {
                        if let Some(stroke) = path.stroke(&Stroke { width: shape.audio_spectrum_thickness.max(0.1), ..Default::default() }, 1.) {
                            mask.fill_path(&stroke, FillRule::Winding, true, Transform::identity());
                        }
                    } else { mask.fill_path(&path, FillRule::EvenOdd, true, Transform::identity()); }
                }
            }
        },
    }
    Ok(mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn different_tones_peak_in_different_logarithmic_bands() {
        for hz in [500., 3000.] {
            let data = (0..8192).map(|i| (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin() * 0.1).collect();
            let levels = spectrum(data, Shape::default(), 32);
            let (peak, level) = levels.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
            assert!(*level > 0.01);
            assert_eq!(peak, (32. * (hz / 20.).ln() / 1200f32.ln()) as usize);
        }
    }

    #[test]
    fn cached_sample_offsets_preserve_channels_and_padding() {
        let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("sample-offset.png")).unwrap();
        let file = assets.0.join("stereo.wav");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "aevalsrc=-0.5|0.25:s=48000:d=0.1"]).arg(&file).status().unwrap().success());
        let source = file.to_str().unwrap();
        let first = samples(source, 0, 8, AudioSpectrumChannel::Left).unwrap();
        let offset = samples(source, 4, 4, AudioSpectrumChannel::Right).unwrap();
        let padded = samples(source, -2, 6, AudioSpectrumChannel::Left).unwrap();
        assert!(first.iter().all(|&sample| (sample + 0.5).abs() < 0.001));
        assert!(offset.iter().all(|&sample| (sample - 0.25).abs() < 0.001));
        assert_eq!(&padded[..2], &[0., 0.]);
        assert!(padded[2..].iter().all(|&sample| (sample + 0.5).abs() < 0.001));
    }

    #[test]
    fn waveform_signed_and_absolute_modes_render_opposite_halves() {
        let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("signed.png")).unwrap();
        let file = assets.0.join("stereo.wav");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "aevalsrc=-0.5|0.5:s=48000:d=0.1"]).arg(&file).status().unwrap().success());
        let mut shape = Shape { kind: crate::document::ShapeKind::AudioSpectrum,
            width: 64., height: 24., audio_spectrum_data_type: AudioSpectrumDataType::Waveform,
            audio_spectrum_channel: AudioSpectrumChannel::Left, audio_spectrum_duration: 0.01,
            audio_spectrum_waveform_resolution: 2., ..Default::default() };
        for kind in [AudioSpectrumType::Bar, AudioSpectrumType::Blocks, AudioSpectrumType::Bezier] {
            shape.audio_spectrum_type = kind;
            for absolute in [false, true] {
                shape.audio_spectrum_absolute = absolute;
                let mask = render_mask(shape, file.to_str(), 0., 64, 64).unwrap();
                let (top, bottom) = mask.data().split_at(32*64);
                let ink = |pixels: &[u8]| pixels.iter().any(|&p| p > 128);
                assert_eq!((ink(top), ink(bottom)), (absolute, !absolute), "{kind:?}");
            }
        }
    }

    #[test]
    fn dense_waveform_keeps_both_polarities_and_edge_blocks() {
        let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("dense.png")).unwrap();
        let file = assets.0.join("dense.wav");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "aevalsrc=0.55*cos(PI*n)|0.55:s=48000:d=1"]).arg(&file).status().unwrap().success());
        let mut shape = Shape { kind: crate::document::ShapeKind::AudioSpectrum,
            width: 64., height: 20., audio_spectrum_data_type: AudioSpectrumDataType::Waveform,
            audio_spectrum_channel: AudioSpectrumChannel::Left, audio_spectrum_duration: 1.,
            audio_spectrum_waveform_resolution: 100., ..Default::default() };
        let render = |s| render_mask(s, file.to_str(), 0., 64, 40).unwrap();
        let bars = render(shape);
        for y in [12, 27] {
            assert!(bars.data()[y*64..(y+1)*64].iter().all(|&a| a > 200));
        }
        shape.audio_spectrum_type = AudioSpectrumType::Blocks;
        shape.audio_spectrum_edge_only = true;
        let blocks = render(shape);
        assert!(blocks.data()[10*64] > 200 && blocks.data()[29*64] > 200);
        assert_eq!(blocks.data()[17*64], 0);
        shape.audio_spectrum_edge_only = false;
        shape.audio_spectrum_direction = AudioSpectrumDirection::Both;
        shape.audio_spectrum_blocks = 4.;
        shape.audio_spectrum_block_height = 1.;
        let spaced = render(shape);
        for y in 0..20 {
            assert_eq!(spaced.data()[y*64] > 128, matches!(y, 12 | 17));
            assert_eq!(spaced.data()[y*64], spaced.data()[(39-y)*64]);
        }
        shape.audio_spectrum_blocks = 10.;
        shape.audio_spectrum_block_height = 2.;
        shape.audio_spectrum_edge_only = true;
        shape.audio_spectrum_channel = AudioSpectrumChannel::Right;
        shape.audio_spectrum_layout = AudioSpectrumLayout::Circular;
        shape.audio_spectrum_direction = AudioSpectrumDirection::Downward;
        shape.audio_spectrum_block_width = 1.;
        shape.audio_spectrum_waveform_resolution = 0.01;
        let ring = render_mask(shape, file.to_str(), 0., 104, 104).unwrap();
        assert!(ring.data()[29*104+52] > 80);
        assert_eq!(ring.data()[22*104+52], 0);
    }

    #[test]
    fn missing_audio_is_deterministic_and_empty() {
        let shape = Shape { kind: crate::document::ShapeKind::AudioSpectrum, ..Shape::default() };
        let mask = render_mask(shape, None, 0., 64, 64).unwrap();
        assert!(mask.data().iter().all(|&value| value == 0));
    }
}
