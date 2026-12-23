pub(crate) mod path;
use crate::document::{ArrowBarShape, LineCap, LineDashStyle, Shape, ShapeKind, StarRoundTarget};
use std::{fs::File, io::{BufWriter, Write}, path::Path};
use tiny_skia::{FillRule, Mask, PathBuilder, Rect, Stroke, Transform};

// Keep the rotation origin at the wedge center, not the midpoint of the shaft.
pub(super) fn plane_height(shape: Shape) -> f32 {
    if shape.kind == ShapeKind::AudioSpectrum {
        return if shape.audio_spectrum_layout == crate::document::AudioSpectrumLayout::Circular {
            shape.width + 2. * shape.height
        } else { 2. * shape.height };
    }
    if shape.kind == ShapeKind::Superformula { return shape.height * std::f32::consts::SQRT_2; }
    if shape.kind == ShapeKind::Line { return shape.height.max(shape.line_thickness); }
    if shape.kind != ShapeKind::Arrow { return shape.height; }
    let tip = if shape.arrow_bar_shape == ArrowBarShape::Arrow { shape.height / 2. } else { 0. };
    shape.height.max(2. * (arrow_bar_bottom(shape) + tip))
}

pub(super) fn plane_width(shape: Shape) -> f32 {
    if shape.kind == ShapeKind::AudioSpectrum && shape.audio_spectrum_layout == crate::document::AudioSpectrumLayout::Circular {
        return plane_height(shape);
    }
    if shape.kind == ShapeKind::Superformula { return shape.width * std::f32::consts::SQRT_2; }
    if shape.kind == ShapeKind::ConcentrationLine { return shape.width; }
    if shape.kind == ShapeKind::Line {
        let style = shape.line_style;
        if style.start_cap != LineCap::Flat || style.end_cap != LineCap::Flat
            || (style.dash_style != LineDashStyle::Solid || style.length_rate < 100. || style.dash_offset != 0.)
                && style.dash_cap != LineCap::Flat {
            return shape.width + shape.line_thickness;
        }
    }
    shape.width
}

pub(super) fn raster_height(shape: Shape) -> Result<f32, &'static str> {
    if shape.kind == ShapeKind::Background { return Ok(1.); }
    let width = plane_width(shape);
    let raster_height = plane_height(shape);
    validate_size(width, raster_height)?;
    Ok(raster_height)
}

pub(crate) fn validate_size(width: f32, raster_height: f32) -> Result<(), &'static str> {
    // Keep the extended raster within the existing 8192-square pixel budget.
    if width > 32_768. || raster_height > 32_768. || width.ceil() * raster_height.ceil() > 8192. * 8192. {
        return Err("図形が大きすぎます。寸法を小さくしてください。");
    }
    Ok(())
}

// YMM widens the boundary by twice the line width, then intersects it
// with the original fill. Reuse the fill's antialiasing for the outer edge.
fn stroke_mask(shape: Shape, points: Option<&[(f32, f32)]>, width: usize, height: usize, cy: f32)
    -> Result<Option<tiny_skia::Mask>, String>
{
    let Some(thickness) = shape.stroke_thickness else { return Ok(None) };
    if thickness == 0. || thickness * 2. >= shape.width.min(height as f32)
        || matches!(shape.kind, ShapeKind::Background | ShapeKind::Rectangle) || shape.height == 0.
    {
        return Ok(None);
    }
    let mut path = PathBuilder::new();
    let cx = width as f32 * 0.5;
    if shape.kind == ShapeKind::Ellipse {
        let rect = Rect::from_xywh(cx - shape.width / 2., cy - shape.height / 2., shape.width, shape.height)
            .ok_or("Invalid ellipse bounds")?;
        path.push_oval(rect);
    } else if let Some(points) = points {
        let mut contour = |vertices: &[(f32, f32)]| {
            if let Some((first, rest)) = vertices.split_first() {
                path.move_to(cx + first.0, cy + first.1);
                for &(x, y) in rest { path.line_to(cx + x, cy + y); }
                path.close();
            }
        };
        contour(points);
        if let Some([x, y, tip, mid]) = arrow_gap(shape) {
            for side in [-1., 1.] {
                contour(&[(side*x, y), (side*tip, mid), (side*x, 2.*mid-y)]);
            }
        }
    }
    let path = path.finish().ok_or("Invalid shape outline")?;
    Ok(Some(widen(&path, width, height, thickness)?))
}

fn widen(path: &tiny_skia::Path, width: usize, height: usize, thickness: f32) -> Result<Mask, String> {
    let stroke = Stroke { width: thickness * 2., miter_limit: 2., ..Default::default() };
    let widened = path.stroke(&stroke, 1.).ok_or("Could not widen shape outline")?;
    let mut mask = Mask::new(width as u32, height as u32).ok_or("Invalid shape mask dimensions")?;
    mask.fill_path(&widened, FillRule::Winding, true, Transform::identity());
    Ok(mask)
}

// YMM rotates the circular sector before stretching it into an ellipse.
// At base zero the arc is centered below the origin; ±100 pins one radius.
fn fan_mask(shape: Shape, width: usize, height: usize) -> Result<Mask, String> {
    let mut mask = Mask::new(width as u32, height as u32).ok_or("Invalid fan dimensions")?;
    if shape.center_angle == 0. || shape.width == 0. || shape.height == 0. || shape.stroke_thickness == Some(0.) {
        return Ok(mask);
    }
    let (cx, cy) = (width as f32 / 2., height as f32 / 2.);
    let (rx, ry) = (shape.width / 2., shape.height / 2.);
    let mut path = PathBuilder::new();
    let sweep = shape.center_angle.to_radians();
    let start = std::f32::consts::FRAC_PI_2 - sweep / 2.
        + (std::f32::consts::TAU - sweep) * shape.center_angle_base / 200.;
    let pieces = (shape.center_angle / 45.).ceil().max(1.) as u32;
    let step = sweep / pieces as f32;
    let k = (step / 4.).tan() * (4. / 3.);
    path.move_to(cx, cy);
    let (mut s, mut c) = start.sin_cos();
    path.line_to(cx + rx * c, cy + ry * s);
    for i in 1..=pieces {
        let (sn, cn) = (start + i as f32 * step).sin_cos();
        path.cubic_to(cx + rx * (c - k*s), cy + ry * (s + k*c),
            cx + rx * (cn + k*sn), cy + ry * (sn - k*cn), cx + rx * cn, cy + ry * sn);
        (s, c) = (sn, cn);
    }
    path.close();
    let Some(path) = path.finish() else { return Ok(mask) };
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    if let Some(t) = shape.stroke_thickness.filter(|&t| t < rx.min(ry)) {
        let outline = if shape.show_cut_line {
            widen(&path, width, height, t)?
        } else {
            let ellipse = Rect::from_xywh(cx-rx, cy-ry, shape.width, shape.height).ok_or("Invalid fan bounds")?;
            let mut oval = PathBuilder::new();
            oval.push_oval(ellipse);
            widen(&oval.finish().ok_or("Invalid fan outline")?, width, height, t)?
        };
        for (a, &b) in mask.data_mut().iter_mut().zip(outline.data()) {
            *a = ((u16::from(*a) * u16::from(b) + 127) / 255) as u8;
        }
    }
    Ok(mask)
}

fn superformula_mask(shape: Shape, width: usize, height: usize) -> Result<Mask, String> {
    let mut mask = Mask::new(width as u32, height as u32).ok_or("Invalid superformula dimensions")?;
    if shape.width == 0. || shape.height == 0. || shape.superformula_n == 0. || shape.stroke_thickness == Some(0.) {
        return Ok(mask);
    }
    const POINTS: usize = 3600;
    let (cx, cy) = (width as f32 * 0.5, height as f32 * 0.5);
    let mut path = PathBuilder::new();
    let (m, n) = (f64::from(shape.superformula_m.trunc()), f64::from(shape.superformula_n));
    let mut previous = (0., 0.);
    for i in 0..=POINTS {
        let angle = i as f64 * std::f64::consts::TAU / POINTS as f64;
        let (sin, cos) = angle.sin_cos();
        let formula_angle = m * angle / 4.;
        let sum = formula_angle.cos().abs().powf(n) + formula_angle.sin().abs().powf(n);
        let radius = if sum > 0. { sum.powf(-1. / n) } else { 0. };
        let point = ((radius * cos * f64::from(shape.width) * 0.5) as f32,
            (radius * sin * f64::from(shape.height) * 0.5) as f32);
        if i == 0 {
            path.move_to(cx + point.0, cy + point.1);
            previous = point;
        } else if (point.0 - previous.0).hypot(point.1 - previous.1) > 1. {
            path.line_to(cx + point.0, cy + point.1);
            previous = point;
        }
    }
    path.close();
    let Some(path) = path.finish() else { return Ok(mask) };
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    if let Some(thickness) = shape.stroke_thickness.filter(|&t| t * 2. < width.min(height) as f32) {
        let outline = widen(&path, width, height, thickness)?;
        for (fill, &edge) in mask.data_mut().iter_mut().zip(outline.data()) {
            *fill = ((u16::from(*fill) * u16::from(edge) + 127) / 255) as u8;
        }
    }
    Ok(mask)
}

fn rectangle_span(hw: f32, hh: f32, radius: f32, dy: f32) -> f32 {
    let corner_y = (dy - (hh - radius)).max(0.);
    hw - radius + (radius * radius - corner_y * corner_y).max(0.).sqrt()
}

// Deterministic value noise approximates the native static FractalNoise input.
fn concentration_noise(x: f32, y: f32) -> f32 {
    fn hash(x: i32, y: i32) -> f32 {
        let mut n = (x as u32).wrapping_mul(0x8da6_b343)
            ^ (y as u32).wrapping_mul(0xd816_3841) ^ 0x9e37_79b9;
        n ^= n >> 16;
        n = n.wrapping_mul(0x7feb_352d);
        n ^= n >> 15;
        n = n.wrapping_mul(0x846c_a68b);
        n ^= n >> 16;
        (n >> 8) as f32 / 16_777_215.
    }
    let mut sum = 0.;
    let mut amplitude = 0.5;
    let mut frequency = 1.;
    let mut total = 0.;
    for _ in 0..5 {
        let px = x * frequency;
        let py = y * frequency;
        let ix = px.floor() as i32;
        let iy = py.floor() as i32;
        let fx = px - ix as f32;
        let fy = py - iy as f32;
        let sx = fx * fx * (3. - 2. * fx);
        let sy = fy * fy * (3. - 2. * fy);
        let a = hash(ix, iy) * (1. - sx) + hash(ix + 1, iy) * sx;
        let b = hash(ix, iy + 1) * (1. - sx) + hash(ix + 1, iy + 1) * sx;
        sum += (a * (1. - sy) + b * sy) * amplitude;
        total += amplitude;
        amplitude *= 0.5;
        frequency *= 2.;
    }
    sum / total
}

fn concentration_line_mask(shape: Shape, frame: u64, width: usize, height: usize) -> Result<Mask, String> {
    let mut mask = Mask::new(width as u32, height as u32).ok_or("Invalid concentration-line dimensions")?;
    if width == 0 || height == 0 { return Ok(mask); }
    let style = shape.concentration;
    let radius = shape.width.min(shape.height) * 0.5;
    if radius == 0. || style.density == 0. { return Ok(mask); }
    let inner = radius * style.center_width / 100.;
    if inner >= radius { return Ok(mask); }
    let rect_size = (shape.width * std::f32::consts::PI / 4.).max(2.);
    let x_scale = (20. * (1. - style.thickness / 100.)).max(0.001);
    let y_scale = (0.5 * (1. - style.length / 100.)).max(0.001);
    let threshold = 1. - style.density / 100.;
    let phase = (f64::from(style.speed) * frame as f64 / 100.).rem_euclid(65536.) as f32;
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    let pixels = mask.data_mut();
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        let dy = y as f32 + 0.5 - cy;
        for (x, alpha) in row.iter_mut().enumerate() {
            let dx = x as f32 + 0.5 - cx;
            let r = dx.hypot(dy);
            if r <= inner - 0.5 || r >= radius + 0.5 { continue; }
            // At full density the noise threshold is bypassed, so angle and noise
            // are unnecessary; retain the same radial coverage below.
            let coverage = if style.density == 100. {
                1.
            } else {
                let theta = dy.atan2(dx).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
                let radial = (r - inner) / rect_size;
                let edge = 0.045;
                let noise = concentration_noise(theta * x_scale * 8., radial * y_scale * 20. - phase);
                let t = ((noise - threshold + edge) / (2. * edge)).clamp(0., 1.);
                t * t * (3. - 2. * t)
            };
            let radial_coverage = (radius + 0.5 - r).clamp(0., 1.)
                * (r - inner + 0.5).clamp(0., 1.);
            *alpha = (coverage * radial_coverage * 255.).round() as u8;
        }
    }
    Ok(mask)
}

pub(super) fn dimensions(clip: &crate::document::Clip, shape: Shape, frame: u64) -> Result<[usize; 2], String> {
    let size = if let Some(path) = &clip.line_path {
        let [w, h] = path::size(path, frame, shape.line_thickness);
        validate_size(w, h)?;
        [w, h]
    } else {
        [plane_width(shape), raster_height(shape)?]
    };
    Ok(size.map(|n| n.ceil().max(1.) as usize))
}

pub(super) fn write_clip_frame(clip: &crate::document::Clip, shape: Shape, frame: u64, seconds: f64,
    canvas: Option<[usize; 2]>, output: &mut impl Write) -> Result<(), String> {
    if let Some(path) = &clip.line_path {
        let [w, h] = match canvas {
            Some(size) => size,
            None => dimensions(clip, shape, frame)?,
        };
        path::write(path, frame, shape, w, h, output)
    } else {
        write_frame_with_source(shape, frame.saturating_sub(clip.start_frame), clip.source.as_deref(),
            seconds, canvas, output)
    }
}

// A sampled shape is its own cache key except for paths, timed rays and audio.
pub(super) fn write_still(clip: &crate::document::Clip, shape: Shape, frame: u64, seconds: f64, path: &Path) -> Result<(), String> {
    use std::sync::{Arc, Mutex};
    const MAX_PIXELS: usize = 1024 * 1024;
    static CACHE: Mutex<Vec<(Shape, Arc<Vec<u8>>)>> = Mutex::new(Vec::new());
    let [w, h] = dimensions(clip, shape, frame)?;
    if clip.line_path.is_some() || matches!(shape.kind, ShapeKind::AudioSpectrum | ShapeKind::ConcentrationLine)
        || w * h > MAX_PIXELS
    {
        return write(clip, shape, frame, seconds, path);
    }
    let hit = CACHE.lock().unwrap().iter().find(|(s, _)| *s == shape).map(|(_, data)| data.clone());
    let data = if let Some(data) = hit {
        data
    } else {
        let mut pam = Vec::with_capacity(w * h * 4 + 96);
        write_clip_frame(clip, shape, frame, seconds, None, &mut pam)?;
        let data = Arc::new(pam);
        let mut cache = CACHE.lock().unwrap();
        if cache.len() == 12 { cache.remove(0); }
        cache.push((shape, data.clone()));
        data
    };
    std::fs::write(path, data.as_slice()).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

pub(super) fn write(clip: &crate::document::Clip, shape: Shape, frame: u64, seconds: f64, path: &Path) -> Result<(), String> {
    let file = File::create(path).map_err(|error| format!("Could not create {}: {error}", path.display()))?;
    write_clip_frame(clip, shape, frame, seconds, None, &mut BufWriter::new(file))
}

#[cfg(test)]
fn write_frame(shape: Shape, frame: u64, canvas: Option<[usize; 2]>, output: &mut impl Write) -> Result<(), String> {
    write_frame_with_source(shape, frame, None, 0., canvas, output)
}

fn write_frame_with_source(shape: Shape, frame: u64, source: Option<&str>, seconds: f64,
    canvas: Option<[usize; 2]>, output: &mut impl Write) -> Result<(), String> {
    let shape = if shape.kind == ShapeKind::Fan && shape.center_angle == 360. {
        Shape { kind: ShapeKind::Ellipse, ..shape }
    } else { shape };
    let (nominal_width, nominal_height) = if shape.kind == ShapeKind::Background {
        (1.0, 1.0)
    } else {
        (plane_width(shape), plane_height(shape))
    };
    let half_w = nominal_width * 0.5;
    let half_h = nominal_height * 0.5;
    let raster_height = raster_height(shape)?;
    let extent_bottom = raster_height * 0.5;
    let [width, height] = canvas.unwrap_or_else(|| [nominal_width, raster_height].map(|n| n.ceil().max(1.) as usize));
    let [a, r, g, b] = shape.color_argb.to_be_bytes();
    let radius = shape.round.min(half_w).min(half_h);
    let outline = match shape.kind {
        ShapeKind::Triangle => Some(polygon(3, shape.width, shape.height, shape.round)),
        ShapeKind::Pentagon => Some(polygon(5, shape.width, shape.height, shape.round)),
        ShapeKind::Hexagon => Some(polygon(6, shape.width, shape.height, shape.round)),
        ShapeKind::Star => Some(star(shape.width, shape.height, shape.round, shape.star_inflation, shape.star_round_target)),
        ShapeKind::Wedge | ShapeKind::Arrow => Some(arrow(shape)),
        _ => None,
    };

    let center_y = height as f32 * 0.5;
    let triangle;
    let stroke_outline = if shape.kind == ShapeKind::Wedge && !shape.show_cut_line && shape.stroke_thickness.is_some() {
        triangle = polygon(3, shape.width, shape.height, 0.);
        Some(triangle.as_slice())
    } else { outline.as_deref() };
    let mask = match shape.kind {
        ShapeKind::Fan => Some(fan_mask(shape, width, height)?),
        ShapeKind::Superformula => Some(superformula_mask(shape, width, height)?),
        ShapeKind::ConcentrationLine => Some(concentration_line_mask(shape, frame, width, height)?),
        ShapeKind::Line => Some(line_mask(shape, width, height)?),
        ShapeKind::AudioSpectrum => Some(crate::audio_spectrum::render_mask(shape, source, seconds, width, height)?),
        _ => None,
    };
    let stroke = if mask.is_none() { stroke_mask(shape, stroke_outline, width, height, center_y)? } else { None };
    let concave = matches!(shape.kind, ShapeKind::Star | ShapeKind::Wedge | ShapeKind::Arrow);
    let gap = arrow_gap(shape);
    let inset = shape.stroke_thickness.filter(|&t| shape.kind == ShapeKind::Rectangle && t < half_w.min(half_h));
    let mut row = vec![0; width * 4];
    let result = (|| -> std::io::Result<()> {
        write!(output, "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n")?;
        for rgba in row.chunks_exact_mut(4) {
            rgba.copy_from_slice(&[r, g, b, 0]);
        }
        if let Some(mask) = mask {
            for alpha in mask.data().chunks_exact(width) {
                for (rgba, &coverage) in row.chunks_exact_mut(4).zip(alpha) {
                    rgba[3] = ((u16::from(coverage) * u16::from(a) + 127) / 255) as u8;
                }
                output.write_all(&row)?;
            }
            return output.flush();
        }
        let center_x = width as f32 * 0.5;
        let mut crossings = [[0.0; 92]; 8];
        let mut crossing_counts = [0; 8];
        let mut clear = true;
        let flat = stroke.is_none() && inset.is_none()
            && matches!(shape.kind, ShapeKind::Rectangle | ShapeKind::Background);
        let mut last_flat = None;
        for y in 0..height {
            if y as f32 >= center_y + extent_bottom || y as f32 + 1. <= center_y - half_h || half_w == 0. {
                if !clear {
                    for alpha in row.iter_mut().skip(3).step_by(4) { *alpha = 0; }
                    clear = true;
                }
                output.write_all(&row)?;
                continue;
            }
            clear = false;
            let top = (y as f32 - center_y).max(-half_h);
            let bottom = (y as f32 + 1.0 - center_y).min(extent_bottom);
            let covered_y = (bottom - top).max(0.0);
            // Identical rows between the rounded corners need no resampling.
            let straight = flat && top >= radius - half_h && bottom <= half_h - radius;
            if straight && last_flat == Some(covered_y) {
                output.write_all(&row)?;
                continue;
            }
            last_flat = straight.then_some(covered_y);
            let mut spans = [0.0; 8];
            let mut inner = [0.0; 8];
            crossing_counts.fill(0);
            for i in 0..8 {
                if covered_y == 0.0 || half_w == 0.0 || half_h == 0.0 { continue; }
                let sample_y = top + covered_y * (i as f32 + 0.5) / 8.0;
                let dy = sample_y.abs();
                match shape.kind {
                    ShapeKind::Rectangle | ShapeKind::Background => {
                        spans[i] = rectangle_span(half_w, half_h, radius, dy);
                        if let Some(t) = inset.filter(|&t| dy < half_h - t) {
                            inner[i] = rectangle_span(half_w - t, half_h - t, (radius - t).max(0.), dy);
                        }
                    }
                    ShapeKind::Ellipse => spans[i] = half_w * (1.0 - (dy / half_h).powi(2)).max(0.0).sqrt(),
                    ShapeKind::Fan | ShapeKind::Superformula | ShapeKind::Line | ShapeKind::ConcentrationLine | ShapeKind::AudioSpectrum => unreachable!("already rasterized as a mask"),
                    ShapeKind::Triangle | ShapeKind::Pentagon | ShapeKind::Hexagon => {
                        spans[i] = outline.as_ref().map_or(0.0, |points| horizontal_span(points, sample_y));
                    }
                    ShapeKind::Star | ShapeKind::Wedge | ShapeKind::Arrow => {
                        if let Some(points) = &outline {
                            crossing_counts[i] = horizontal_crossings(points, sample_y, &mut crossings[i]);
                            if let Some([x, y, tip, mid]) = gap {
                                let distance = (sample_y - mid).abs();
                                if distance < mid - y {
                                    let outer = tip - (tip - x) * distance / (mid - y);
                                    // Only the positive half is sampled; all these outlines are symmetric.
                                    let n = crossing_counts[i];
                                    crossings[i][n..n+2].copy_from_slice(&[x, outer]);
                                    crossings[i][..n+2].sort_unstable_by(f32::total_cmp);
                                    crossing_counts[i] += 2;
                                }
                            }
                        }
                    }
                }
            }
            let min_span = spans.iter().copied().fold(f32::INFINITY, f32::min);
            let max_span = spans.iter().copied().fold(0.0, f32::max);
            let row_alpha = if shape.stroke_thickness == Some(0.) { 0. } else { f32::from(a) * covered_y };
            let hole = inner.iter().copied().fold(f32::INFINITY, f32::min);
            let hole_edge = inner.iter().copied().fold(0., f32::max);
            for (x, rgba) in row.chunks_exact_mut(4).enumerate() {
                let dx = (x as f32 + 0.5 - center_x).abs();
                let left = dx - 0.5;
                let right = dx + 0.5;
                let coverage = if concave {
                    (0..8).map(|i| crossing_coverage(&crossings[i][..crossing_counts[i]], left, right)).sum::<f32>() / 8.0
                } else if max_span == 0.0 || left >= max_span {
                    0.0
                } else if right <= min_span {
                    1.0
                } else {
                    spans.iter().map(|&span| (right.min(span) - left.max(-span)).max(0.0)).sum::<f32>() / 8.0
                };
                let coverage = if let Some(mask) = &stroke {
                    coverage * f32::from(mask.data()[y * width + x]) / 255.
                } else if right <= hole {
                    0.
                } else if hole_edge > 0. && left < hole_edge {
                    coverage - inner.iter().map(|&s| (right.min(s) - left.max(-s)).max(0.)).sum::<f32>() / 8.
                } else {
                    coverage
                };
                rgba[3] = (coverage * row_alpha).round() as u8;
            }
            output.write_all(&row)?;
        }
        output.flush()
    })();
    result.map_err(|error| format!("Could not rasterize shape: {error}"))
}

// A horizontal stroke is symmetric about its axis. Sample each column once,
// including zero-length dashes (dots), then integrate its vertical coverage.
fn line_mask(shape: Shape, width: usize, height: usize) -> Result<Mask, String> {
    let mut mask = Mask::new(width as u32, height as u32).ok_or("Invalid line dimensions")?;
    let style = &shape.line_style;
    let length = f64::from(shape.width);
    let thickness = f64::from(shape.line_thickness);
    if length == 0. || thickness == 0. || style.length_rate == 0. || shape.stroke_thickness == Some(0.) {
        return Ok(mask);
    }
    let pattern = style.pattern();
    let period = pattern.iter().copied().map(f64::from).sum::<f64>() * thickness;
    let visible = length * f64::from(style.length_rate) / 100.;
    let cycle = visible + length + (length - visible).max(0.);
    let offset = (length * f64::from(style.dash_offset) / 100.).rem_euclid(cycle);
    let half = thickness / 2.;
    let cap_height = |cap, dx: f64| match cap {
        LineCap::Flat => 0.,
        LineCap::Square => if dx <= half { half } else { 0. },
        LineCap::Round => (half * half - dx * dx).max(0.).sqrt(),
        LineCap::Triangle => (half - dx).max(0.),
    };
    let column = |x: f64| {
        let mut span = 0_f64;
        let mut dash = |a: f64, b: f64| {
            if b < 0. || a > length { return; }
            let left = a.max(0.);
            let right = b.min(length);
            let h = if x < left {
                cap_height(if left == 0. { style.start_cap } else { style.dash_cap }, left - x)
            } else if x > right {
                cap_height(if right == length { style.end_cap } else { style.dash_cap }, x - right)
            } else { half };
            span = span.max(h);
        };
        for origin in [offset - cycle, offset] {
            let end = origin + visible;
            if end < 0. || origin > length { continue; }
            if pattern.is_empty() {
                dash(origin, end);
                continue;
            }
            let local = x.clamp(origin.max(0.), end.min(length)) - origin;
            let base = local - local.rem_euclid(period);
            for phase in [base - period, base, base + period] {
                if phase < 0. || phase >= visible { continue; }
                let mut start = origin + phase;
                for pair in pattern.chunks_exact(2) {
                    if start >= end { break; }
                    let stop = start + f64::from(pair[0]) * thickness;
                    dash(start, stop.min(end));
                    start = stop + f64::from(pair[1]) * thickness;
                }
            }
        }
        span
    };
    let cy = height as f64 / 2.;
    let x0 = (width as f64 - length) / 2.;
    for x in 0..width {
        let spans = [0.125, 0.375, 0.625, 0.875].map(|dx| column(x as f64 + dx - x0));
        let extent = spans.into_iter().fold(0., f64::max);
        if extent == 0. { continue; }
        for y in (cy - extent).floor() as usize..height.min((cy + extent).ceil() as usize) {
            let top = y as f64 - cy;
            let coverage = spans.iter().map(|&h| ((top + 1.).min(h) - top.max(-h)).max(0.)).sum::<f64>();
            mask.data_mut()[y * width + x] = (coverage * 63.75).round() as u8;
        }
    }
    Ok(mask)
}

fn arrow_bar_bottom(shape: Shape) -> f32 {
    shape.height * (shape.arrow_length.trunc() / 50.)
}

// Overlapping arrowheads may enclose a triangular void on each side of the shaft.
fn arrow_gap(shape: Shape) -> Option<[f32; 4]> {
    if shape.kind != ShapeKind::Arrow || shape.arrow_bar_shape != ArrowBarShape::Arrow { return None; }
    let mid = arrow_bar_bottom(shape) / 2.;
    let shoulder = shape.height / 4.;
    let dent = shoulder - shape.height * 0.0075 * shape.round;
    if mid >= shoulder || mid <= dent || shape.width == 0. { return None; }
    let slope = (shoulder - dent) / (shape.width * (3_f32.sqrt() / 4.));
    let x = shape.width * shape.arrow_thickness / 400.;
    let y = dent + x * slope;
    (y < mid).then(|| [x, y, (mid - dent) / slope, mid])
}

fn arrow(shape: Shape) -> Vec<(f32, f32)> {
    let h = shape.height;
    let wing = shape.width * (3_f32.sqrt() / 4.);
    if wing == 0. || h == 0. { return Vec::new(); }
    let shoulder = h / 4.;
    let dent = shoulder - h * 0.0075 * shape.round;
    let end = arrow_bar_bottom(shape);
    let bar = shape.width * shape.arrow_thickness / 400.;
    let mut points = Vec::with_capacity(12);
    points.extend([(0., -h/2.), (wing, shoulder)]);
    if shape.kind == ShapeKind::Wedge || (shape.arrow_bar_shape != ArrowBarShape::Arrow && (bar == 0. || end <= dent)) {
        points.push((0., dent));
    } else {
        // Intersect the sloping cut with the shaft edge. A triangular shaft
        // narrows continuously from the origin, including inside the head.
        let slope = (shoulder - dent) / wing;
        let taper = shape.arrow_bar_shape == ArrowBarShape::Triangle;
        let x = if taper { bar * (end - dent) / (end + bar * slope) } else { bar };
        let y = dent + slope * x;
        match shape.arrow_bar_shape {
            ArrowBarShape::Triangle => points.extend([(x, y), (0., end)]),
            ArrowBarShape::Rectangle if y <= end => points.extend([(x, y), (x, end)]),
            ArrowBarShape::Rectangle => points.push(((end - dent) / slope, end)),
            ArrowBarShape::Arrow if end >= h / 2. => {
                points.extend([(x, y), (x, end - y), (wing, end - shoulder), (0., end + h/2.)]);
            }
            ArrowBarShape::Arrow => {
                // The two heads overlap. Their outer edges exchange places
                // where the first slope meets the opposite cut.
                let outer = (end - dent + h / 2.) / (0.75 * h / wing + slope);
                let top = end - dent - outer * slope;
                points.pop();
                let waist = wing * (end + h) / (1.5 * h);
                points.extend([(outer, top), (wing, end - shoulder), (waist, end/2.),
                    (wing, shoulder), (outer, end - top), (0., end + h/2.)]);
            }
        }
    }
    let right = points.len();
    let last_on_axis = points[right - 1].0 == 0.;
    for i in (1..right - usize::from(last_on_axis)).rev() {
        let (x, y) = points[i];
        points.push((-x, y));
    }
    points
}

fn polygon(n: usize, width: f32, height: f32, round: f32) -> Vec<(f32, f32)> {
    let half_w = width * 0.5;
    let half_h = height * 0.5;
    let vertices: Vec<_> = (0..n)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::TAU / n as f32;
            (angle.sin() * half_w, -angle.cos() * half_h)
        })
        .collect();
    round_polygon(vertices, round)
}

fn round_polygon(vertices: Vec<(f32, f32)>, round: f32) -> Vec<(f32, f32)> {
    let n = vertices.len();
    if round <= 0.0 || n < 3 {
        return vertices;
    }
    let width = vertices.iter().map(|point| point.0.abs()).fold(0.0, f32::max) * 2.0;
    let height = vertices.iter().map(|point| point.1.abs()).fold(0.0, f32::max) * 2.0;
    if (0..n).any(|i| length(subtract(vertices[(i + 1) % n], vertices[i])) == 0.0) {
        return vertices;
    }

    let mut edges = Vec::with_capacity(n);
    for i in 0..n {
        let current = vertices[i];
        let to_prev = subtract(vertices[(i + n - 1) % n], current);
        let to_next = subtract(vertices[(i + 1) % n], current);
        let angle = (dot(to_prev, to_next) / (length(to_prev) * length(to_next))).clamp(-1.0, 1.0).acos();
        edges.push(round / (angle * 0.5).tan());
    }

    let mut outline = Vec::with_capacity(n * 10);
    for i in 0..n {
        let current = vertices[i];
        let prev = vertices[(i + n - 1) % n];
        let next = vertices[(i + 1) % n];
        let to_prev = subtract(prev, current);
        let to_next = subtract(next, current);
        let prev_leg = edges[i].min(length(to_prev) * 0.5);
        let next_leg = edges[i].min(length(to_next) * 0.5);
        let prev_end = add(current, scale(normalize(to_prev), prev_leg));
        let next_start = add(current, scale(normalize(to_next), next_leg));
        outline.push(prev_end);
        if prev_end != next_start {
            if (prev_leg - next_leg).abs() <= 0.001 {
                let angle = (dot(to_prev, to_next) / (length(to_prev) * length(to_next))).clamp(-1.0, 1.0).acos();
                let r = next_leg * (angle * 0.5).tan();
                let bisector = normalize(add(normalize(to_prev), normalize(to_next)));
                let center = add(current, scale(bisector, r / (angle * 0.5).sin()));
                let start_angle = (prev_end.1 - center.1).atan2(prev_end.0 - center.0);
                let end_angle = (next_start.1 - center.1).atan2(next_start.0 - center.0);
                // Arrow shoulders and tips wind in opposite directions. Both need the short arc.
                let delta = end_angle - start_angle;
                let sweep = delta.sin().atan2(delta.cos());
                for step in 1..=8 {
                    let angle = start_angle + sweep * step as f32 / 8.0;
                    outline.push((center.0 + r * angle.cos(), center.1 + r * angle.sin()));
                }
            } else {
                let kappa = 4.0 * (2.0_f32.sqrt() - 1.0) / 3.0;
                let correction = if n == 3 {
                    1.0 + (1.0 - width.min(height) / width.max(height)) * 0.5
                } else if n == 5 {
                    0.85
                } else {
                    1.0 - n as f32 / 20.0
                };
                let c1 = subtract(current, scale(normalize(subtract(current, prev_end)), prev_leg * kappa * correction));
                let c2 = add(current, scale(normalize(subtract(next_start, current)), next_leg * kappa * correction));
                for step in 1..=8 {
                    let t = step as f32 / 8.0;
                    let u = 1.0 - t;
                    outline.push((
                        u.powi(3) * prev_end.0 + 3.0 * u * u * t * c1.0 + 3.0 * u * t * t * c2.0 + t.powi(3) * next_start.0,
                        u.powi(3) * prev_end.1 + 3.0 * u * u * t * c1.1 + 3.0 * u * t * t * c2.1 + t.powi(3) * next_start.1,
                    ));
                }
            }
        }
    }
    outline
}
fn star(width: f32, height: f32, round: f32, inflation: f32, target: StarRoundTarget) -> Vec<(f32, f32)> {
    let central_rate = (3.0 - 5.0_f32.sqrt()) * 0.5;
    let max_rate = (std::f32::consts::PI / 5.0).cos();
    let rate = if inflation < 50.0 {
        central_rate * inflation / 50.0
    } else {
        central_rate + (max_rate - central_rate) * (inflation - 50.0) / 50.0
    };
    let vertices: Vec<_> = (0..10)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::TAU / 10.0;
            let radius = if i % 2 == 0 { 1.0 } else { rate };
            (angle.sin() * width * 0.5 * radius, -angle.cos() * height * 0.5 * radius)
        })
        .collect();
    if round <= 0.0 || width <= 0.0 || height <= 0.0 {
        return vertices;
    }
    let mut edges = [0.0; 10];
    for i in 0..10 {
        let inner = i % 2 != 0;
        if matches!((target, inner),
            (StarRoundTarget::Both, _) | (StarRoundTarget::OuterOnly, false) | (StarRoundTarget::InnerOnly, true))
        {
            let current = vertices[i];
            let to_prev = subtract(vertices[(i + 9) % 10], current);
            let to_next = subtract(vertices[(i + 1) % 10], current);
            let angle = (dot(to_prev, to_next) / (length(to_prev) * length(to_next))).clamp(-1.0, 1.0).acos();
            if angle.is_finite() {
                edges[i] = round / (angle * 0.5).tan();
            }
        }
    }
    let mut outline = Vec::with_capacity(90);
    for i in 0..10 {
        let current = vertices[i];
        let prev = vertices[(i + 9) % 10];
        let next = vertices[(i + 1) % 10];
        let to_prev = subtract(prev, current);
        let to_next = subtract(next, current);
        let divisor = if target == StarRoundTarget::Both { 2.0 } else { 1.0 };
        let prev_leg = edges[i].min(length(to_prev) / divisor);
        let next_leg = edges[i].min(length(to_next) / divisor);
        let next_edge_leg = edges[(i + 1) % 10].min(length(to_next) / divisor);
        let prev_end = add(current, scale(normalize(to_prev), prev_leg));
        let next_start = add(current, scale(normalize(to_next), next_leg));
        if i == 0 { outline.push(prev_end); }
        if prev_end != next_start {
            let angle = (dot(to_prev, to_next) / (length(to_prev) * length(to_next))).clamp(-1.0, 1.0).acos();
            if (prev_leg - next_leg).abs() <= 0.001 {
                let r = next_leg * (angle * 0.5).tan();
                let bisector = normalize(add(normalize(to_prev), normalize(to_next)));
                let center = add(current, scale(bisector, r / (angle * 0.5).sin()));
                let start = (prev_end.1 - center.1).atan2(prev_end.0 - center.0);
                let end = (next_start.1 - center.1).atan2(next_start.0 - center.0);
                let sweep = (end - start).rem_euclid(std::f32::consts::TAU);
                let sweep = if dot(add(to_prev, to_next), scale(current, -1.0)) > 0.0 { sweep } else { sweep - std::f32::consts::TAU };
                for step in 1..=8 {
                    let a = start + sweep * step as f32 / 8.0;
                    outline.push((center.0 + r * a.cos(), center.1 + r * a.sin()));
                }
            } else {
                let kappa = 4.0 * (2.0_f32.sqrt() - 1.0) / 3.0;
                let correction = 1.0 + 0.3 * (1.0 - angle / std::f32::consts::PI);
                let c1 = subtract(current, scale(normalize(subtract(current, prev_end)), prev_leg * kappa * correction));
                let c2 = add(current, scale(normalize(subtract(next_start, current)), next_leg * kappa * correction));
                for step in 1..=8 {
                    let t = step as f32 / 8.0;
                    let u = 1.0 - t;
                    outline.push((
                        u.powi(3) * prev_end.0 + 3.0 * u * u * t * c1.0 + 3.0 * u * t * t * c2.0 + t.powi(3) * next_start.0,
                        u.powi(3) * prev_end.1 + 3.0 * u * u * t * c1.1 + 3.0 * u * t * t * c2.1 + t.powi(3) * next_start.1,
                    ));
                }
            }
        }
        outline.push(add(next, scale(normalize(subtract(current, next)), next_edge_leg)));
    }
    outline
}

fn horizontal_crossings(points: &[(f32, f32)], y: f32, crossings: &mut [f32; 92]) -> usize {
    let mut count = 0;
    for i in 0..points.len() {
        let (x1, y1) = points[i];
        let (x2, y2) = points[(i + 1) % points.len()];
        if (y1 <= y && y < y2) || (y2 <= y && y < y1) {
            let x = x1 + (y - y1) * (x2 - x1) / (y2 - y1);
            let mut at = count;
            while at > 0 && crossings[at - 1] > x {
                crossings[at] = crossings[at - 1];
                at -= 1;
            }
            crossings[at] = x;
            count += 1;
        }
    }
    count
}

fn crossing_coverage(crossings: &[f32], left: f32, right: f32) -> f32 {
    crossings.chunks_exact(2).map(|pair| (right.min(pair[1]) - left.max(pair[0])).max(0.0)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_style_applies_patterns_rates_caps_and_export_extents() {
        use crate::document::{LineDashPattern, LineStyle};
        let line = Shape {
            kind: ShapeKind::Line, width: 100., height: 10., line_thickness: 10.,
            line_style: LineStyle::default(), ..Shape::default()
        };
        assert_eq!(plane_width(line), 110.);
        assert_eq!(plane_height(line), 10.);
        let sample = |style, x: i32, y: i32| {
            let mask = line_mask(Shape { line_style: style, ..line }, 110, 10).unwrap();
            mask.data()[((y + 5) * 110 + x + 55) as usize] > 127
        };
        let custom = LineStyle { dash_style: LineDashStyle::Custom, dash_cap: LineCap::Flat,
            dash_pattern: "1,1".parse::<LineDashPattern>().unwrap(), ..line.line_style };
        assert!(sample(custom, -45, 0));
        assert!(!sample(custom, -35, 0));
        assert!(!sample(LineStyle { dash_offset: 10., ..custom }, -45, 0));
        let short = LineStyle { length_rate: 25., ..line.line_style };
        assert!(sample(short, -30, 0));
        assert!(!sample(short, 0, 0));
        let dot = LineStyle { dash_style: LineDashStyle::Dot, ..line.line_style };
        assert!(sample(dot, -30, 0));
        assert!(!sample(dot, -20, 0));
        let cap = |start_cap| LineStyle { start_cap, ..line.line_style };
        assert!(sample(cap(LineCap::Square), -54, 4));
        assert!(!sample(cap(LineCap::Flat), -54, 0));
        assert!(sample(cap(LineCap::Round), -54, 0));
        assert!(!sample(cap(LineCap::Round), -54, 4));
        assert!(sample(cap(LineCap::Triangle), -52, 0));
        assert!(!sample(cap(LineCap::Triangle), -52, 4));
        let mut pam = Vec::new();
        write_frame(line, 0, None, &mut pam).unwrap();
        assert!(pam.starts_with(b"P7\nWIDTH 110\nHEIGHT 10\n"));
        let mut preview = Vec::new();
        write_frame(line, 0, Some([100, 10]), &mut preview).unwrap();
        assert!(preview.starts_with(b"P7\nWIDTH 100\nHEIGHT 10\n"));
    }

    #[test]
    fn flat_rectangle_keeps_fractional_edge_coverage() {
        let shape = Shape {
            kind: ShapeKind::Rectangle,
            width: 8.5,
            height: 6.5,
            color_argb: 0x80ff0000,
            ..Shape::default()
        };
        let mut pam = Vec::new();
        write_frame(shape, 0, None, &mut pam).unwrap();
        let pixels = &pam[pam.windows(7).position(|w| w == b"ENDHDR\n").unwrap() + 7..];
        assert_eq!(&pixels[(3 * 9 + 4) * 4..][..4], &[255, 0, 0, 128]);
        assert_eq!(pixels[(3 * 9) * 4 + 3], 96);
        assert_eq!(pixels[3], 72);
    }

    #[test]
    fn star_scanline_keeps_concave_gaps_and_coverage() {
        let outline = star(100.0, 100.0, 0.0, 50.0, StarRoundTarget::OuterOnly);
        let mut crossings = [0.0; 92];
        let count = horizontal_crossings(&outline, 30.0, &mut crossings);
        assert_eq!(count, 4);
        assert_eq!(crossing_coverage(&crossings[..count], -5.0, 5.0), 0.0);
        assert_eq!(crossing_coverage(&crossings[..count], 20.0, 21.0), 1.0);
        assert_eq!(crossing_coverage(&crossings[..count], -21.0, -20.0), 1.0);
    }
    #[test]
    fn concentration_speed_is_seekable_and_zero_freezes_the_rays() {
        let mut shape = Shape { kind: ShapeKind::ConcentrationLine, width: 72., height: 72., ..Shape::default() };
        let render = |s, f| concentration_line_mask(s, f, 72, 72).unwrap();
        let first = render(shape, 0);
        assert_eq!(first.data()[36 * 72 + 36], 0);
        assert_ne!(first.data(), render(shape, 8).data());
        shape.concentration.speed = 0.;
        assert_eq!(first.data(), render(shape, 8).data());
    }

    #[test]
    fn superformula_is_bounded_and_renders_fill_stroke_and_transparency() {
        let shape = Shape { kind: ShapeKind::Superformula, width: 100., height: 60.,
            color_argb: 0x80ff0000, ..Shape::default() };
        assert_eq!(plane_width(shape), 100. * std::f32::consts::SQRT_2);
        assert_eq!(raster_height(shape), Ok(60. * std::f32::consts::SQRT_2));
        let pixels = |shape| {
            let mut pam = Vec::new();
            write_frame(shape, 0, None, &mut pam).unwrap();
            let width = plane_width(shape).ceil() as usize;
            let height = raster_height(shape).unwrap().ceil() as usize;
            let offset = pam.len() - width * height * 4;
            (pam, width, height, offset)
        };
        let (pam, width, height, offset) = pixels(shape);
        let pixel = |x: usize, y: usize| &pam[offset + (y * width + x) * 4..][..4];
        assert_eq!(pixel(width / 2, height / 2)[3], 128);
        assert_eq!(pixel(0, height / 2)[3], 0);
        assert_eq!(pixel(width / 2, 0)[3], 0);

        let stroked = Shape { stroke_thickness: Some(4.), ..shape };
        let (pam, width, height, offset) = pixels(stroked);
        assert!(pam[offset + ((height / 2) * width + width / 2) * 4 + 3] < 128);
        let transparent = Shape { stroke_thickness: Some(0.), ..shape };
        let (pam, width, height, offset) = pixels(transparent);
        assert_eq!(pam[offset + ((height / 2) * width + width / 2) * 4 + 3], 0);
        let degenerate = Shape { superformula_n: 0., ..shape };
        let (pam, width, height, offset) = pixels(degenerate);
        assert_eq!(pam[offset + ((height / 2) * width + width / 2) * 4 + 3], 0);
    }

    #[test]
    fn fan_sweep_precedes_ellipse_stretch_and_cut_lines_are_optional() {
        let sector = Shape { kind: ShapeKind::Fan, width: 120., height: 60., center_angle: 90.,
            color_argb: 0x80ffffff, ..Default::default() };
        let pixels = |shape| {
            let mut pam = Vec::new();
            write_frame(shape, 0, None, &mut pam).unwrap();
            let offset = pam.len() - 120 * 60 * 4;
            move |x: usize, y: usize| pam[offset + (y * 120 + x) * 4 + 3]
        };
        let sample = pixels(sector);
        assert_eq!([sample(60, 10), sample(80, 45), sample(100, 45)], [0, 128, 0]);
        for (origin, left, right) in [(-100., 0, 128), (100., 128, 0)] {
            let sample = pixels(Shape { center_angle_base: origin, ..sector });
            assert_eq!([sample(40, 20), sample(80, 20)], [left, right]);
        }
        let arc = Shape { center_angle: 180., stroke_thickness: Some(4.), ..sector };
        assert_eq!(pixels(arc)(78, 31), 0);
        assert_eq!(pixels(arc)(60, 58), 128);
        assert_eq!(pixels(Shape { show_cut_line: true, ..arc })(78, 31), 128);
        assert_eq!(pixels(Shape { center_angle: 360., show_cut_line: true, ..arc })(60, 31), 0);
        assert_eq!(pixels(Shape { center_angle: 0., ..sector })(60, 45), 0);
    }

    #[test]
    fn cut_lines_and_overlapping_arrowheads_follow_the_filled_union() {
        let alpha = |shape: Shape| {
            let mut pam = Vec::new();
            write_frame(shape, 0, None, &mut pam).unwrap();
            let height = raster_height(shape).unwrap() as usize;
            let offset = pam.len() - 100 * height * 4;
            move |x: usize, y: usize| pam[offset + ((y + height / 2 - 50) * 100 + x) * 4 + 3]
        };
        let wedge = Shape { kind: ShapeKind::Wedge, round: 30., stroke_thickness: Some(3.), ..Shape::default() };
        assert_eq!(alpha(wedge)(50, 51), 0);
        assert_eq!(alpha(Shape { show_cut_line: true, ..wedge })(50, 51), 255);
        let double = Shape { kind: ShapeKind::Arrow, round: 30., arrow_bar_shape: ArrowBarShape::Arrow,
            arrow_length: 16., ..Shape::default() };
        let sample = alpha(double);
        assert_eq!(sample(50, 66), 255);
        assert_eq!(sample(70, 66), 0);
        assert_eq!(sample(82, 66), 255);
        assert_eq!(alpha(Shape { arrow_length: 0., ..double })(50, 50), 255);
    }

    #[test]
    fn rounded_lines_and_long_arrows_keep_their_geometry() {
        let line = round_polygon(vec![(-50.0, -3.0), (50.0, -3.0), (50.0, 3.0), (-50.0, 3.0)], 2.0);
        let end = horizontal_span(&line, 2.8);
        assert!(end > 48. && end < 50.);

        let shape = Shape { kind: ShapeKind::Arrow, width: 100., height: 100., round: 30., arrow_length: 150., ..Shape::default() };
        assert_eq!(raster_height(shape), Ok(600.));
        let shaft = arrow(Shape { arrow_bar_shape: ArrowBarShape::Rectangle, ..shape });
        assert_eq!(horizontal_span(&shaft, 299.), 12.5);
        assert_eq!(horizontal_span(&shaft, 301.), 0.);
        assert!((horizontal_span(&arrow(shape), 150.) - 6.25).abs() < 0.001);
        let double = Shape { arrow_bar_shape: ArrowBarShape::Arrow, ..shape };
        assert_eq!(raster_height(double), Ok(700.));
        assert!(horizontal_span(&arrow(double), 280.) > 35.);
        let wedge = arrow(Shape { kind: ShapeKind::Wedge, round: 30., ..Shape::default() });
        let mut xs = [0.; 92];
        let n = horizontal_crossings(&wedge, 15., &mut xs);
        assert_eq!(n, 4);
        assert_eq!(crossing_coverage(&xs[..n], -2., 2.), 0.);
        assert!(raster_height(Shape { arrow_length: 100_000., ..shape }).is_err());
    }
}


fn horizontal_span(points: &[(f32, f32)], y: f32) -> f32 {
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    for i in 0..points.len() {
        let (x1, y1) = points[i];
        let (x2, y2) = points[(i + 1) % points.len()];
        if (y1 <= y && y < y2) || (y2 <= y && y < y1) {
            let x = x1 + (y - y1) * (x2 - x1) / (y2 - y1);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
        }
    }
    if min_x.is_finite() { max_x.min(-min_x).max(0.0) } else { 0.0 }
}

fn add(a: (f32, f32), b: (f32, f32)) -> (f32, f32) { (a.0 + b.0, a.1 + b.1) }
fn subtract(a: (f32, f32), b: (f32, f32)) -> (f32, f32) { (a.0 - b.0, a.1 - b.1) }
fn scale(a: (f32, f32), s: f32) -> (f32, f32) { (a.0 * s, a.1 * s) }
fn dot(a: (f32, f32), b: (f32, f32)) -> f32 { a.0 * b.0 + a.1 * b.1 }
fn length(a: (f32, f32)) -> f32 { dot(a, a).sqrt() }
fn normalize(a: (f32, f32)) -> (f32, f32) {
    let len = length(a);
    if len == 0.0 { (0.0, 0.0) } else { scale(a, 1.0 / len) }
}
