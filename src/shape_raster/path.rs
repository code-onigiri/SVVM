use crate::document::{LineCap, LineJoin, LineKind, LinePath, Shape};
use std::io::Write;
use tiny_skia::{FillRule, LineJoin as SkiaJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

type Point = (f32, f32);

fn xy(p: [f32; 5]) -> Point { (p[0], p[1]) }
fn handle(p: [f32; 5], length: f32) -> Point {
    let (s, c) = p[2].to_radians().sin_cos();
    (p[0] + c * length, p[1] + s * length)
}
fn midpoint(a: Point, b: Point) -> Point { ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5) }

// YMM's quadratic points are controls, with adjacent midpoints as anchors.
// Cubic points instead carry a tangent and two independent handle lengths.
fn flattened(path: &LinePath, frame: u64) -> Vec<Point> {
    let first = path.points[0].at(frame);
    let mut out = Vec::with_capacity(path.points.len() + 1);
    let quadratic = path.kind == LineKind::QuadraticBezier;
    let start = if quadratic && path.closed {
        midpoint(xy(first), xy(path.points.last().unwrap().at(frame)))
    } else { xy(first) };
    out.push(start);
    let mut a = first;
    let count = path.points.len();
    for i in 1..count + usize::from(path.closed) {
        let z = path.points[i % count].at(frame);
        if path.kind == LineKind::Straight || quadratic && !path.closed && count == 2 {
            out.push(xy(z));
        } else if !quadratic || path.closed || i > 1 {
            let from = *out.last().unwrap();
            let to = if quadratic && (path.closed || i + 1 < count) { midpoint(xy(a), xy(z)) } else { xy(z) };
            let (c, d) = if quadratic { (xy(a), xy(a)) } else { (handle(a, a[4]), handle(z, -z[3])) };
            // Sample 100 steps per curve segment so trim and dash arc-length positions are consistent.
            for j in 1..=100 {
                let t = j as f32 / 100.;
                let u = 1. - t;
                let coord = |x, y, p, q| if quadratic { u*u*x + 2.*u*t*p + t*t*y }
                    else { u*u*u*x + 3.*u*u*t*p + 3.*u*t*t*q + t*t*t*y };
                out.push((coord(from.0, to.0, c.0, d.0), coord(from.1, to.1, c.1, d.1)));
            }
        }
        a = z;
    }
    out.dedup();
    out
}

pub(crate) fn size(path: &LinePath, frame: u64, thickness: f32) -> [f32; 2] {
    let mut bounds = [0_f32; 2];
    let mut include = |(x, y): Point| {
        bounds[0] = bounds[0].max(x.abs());
        bounds[1] = bounds[1].max(y.abs());
    };
    for (i, point) in path.points.iter().enumerate() {
        let p = point.at(frame);
        include(xy(p));
        if path.kind == LineKind::CubicBezier {
            if path.closed || i > 0 { include(handle(p, -p[3])); }
            if path.closed || i + 1 < path.points.len() { include(handle(p, p[4])); }
        }
    }
    let margin = match path.join {
        LineJoin::Miter | LineJoin::MiterOrBevel => (path.miter_at(frame) / 100.).max(std::f32::consts::SQRT_2),
        _ => std::f32::consts::SQRT_2,
    };
    bounds.map(|v| (2. * v + margin * thickness).ceil().max(1.))
}

fn add_cap(builder: &mut PathBuilder, cap: LineCap, p: Point, outward: Point, radius: f32) {
    if cap == LineCap::Flat { return; }
    if cap == LineCap::Round {
        if let Some(rect) = tiny_skia::Rect::from_xywh(p.0-radius, p.1-radius, radius*2., radius*2.) {
            builder.push_oval(rect);
        }
        return;
    }
    let scale = radius / outward.0.hypot(outward.1);
    let (x, y) = (scale * outward.0, scale * outward.1);
    builder.move_to(p.0-y, p.1+x);
    builder.line_to(p.0+y, p.1-x);
    if cap == LineCap::Square {
        builder.line_to(p.0+x+y, p.1+y-x);
        builder.line_to(p.0+x-y, p.1+y+x);
    } else {
        builder.line_to(p.0+x, p.1+y);
    }
    builder.close();
}

fn paint(argb: u32) -> Paint<'static> {
    let [a, r, g, b] = argb.to_be_bytes();
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

fn trace(points: &[Point], closed: bool) -> PathBuilder {
    let mut b = PathBuilder::new();
    b.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] { b.line_to(x, y); }
    if closed { b.close(); }
    b
}

fn segments(points: &[Point], shape: Shape, closed: bool) -> Result<(PathBuilder, PathBuilder), String> {
    let style = shape.line_style;
    let pattern = style.pattern();
    let mut strokes = PathBuilder::new();
    let mut caps = PathBuilder::new();
    let radius = shape.line_thickness / 2.;
    let delta = |p: Point, q: Point| (p.0-q.0, p.1-q.1);
    let n = points.len();
    if pattern.is_empty() && style.length_rate >= 100. && style.dash_offset == 0. {
        if !closed {
            add_cap(&mut caps, style.start_cap, points[0], delta(points[0], points[1]), radius);
            add_cap(&mut caps, style.end_cap, points[n-1], delta(points[n-1], points[n-2]), radius);
        }
        return Ok((trace(points, closed), caps));
    }
    let mut lengths = Vec::with_capacity(n);
    lengths.push(0_f64);
    for pair in points.windows(2) {
        let (dx, dy) = delta(pair[0], pair[1]);
        lengths.push(lengths.last().unwrap() + f64::from(dx.hypot(dy)));
    }
    let total = lengths[n-1];
    let visible = total * f64::from(style.length_rate) / 100.;
    let cycle = visible + total + (total-visible).max(0.);
    let offset = (total * f64::from(style.dash_offset) / 100.).rem_euclid(cycle);
    let period = pattern.iter().map(|&v| f64::from(v)).sum::<f64>() * f64::from(shape.line_thickness);
    let at = |i: usize, d: f64| {
        let t = ((d-lengths[i-1]) / (lengths[i]-lengths[i-1])) as f32;
        let (dx, dy) = delta(points[i], points[i-1]);
        (points[i-1].0 + t*dx, points[i-1].1 + t*dy)
    };
    let mut dash = |a: f64, b: f64| {
        if b < 0. || a > total { return; }
        let (a, b) = (a.max(0.), b.min(total));
        let i = lengths.partition_point(|&d| d <= a).min(n-1);
        let j = lengths.partition_point(|&d| d < b).max(1);
        let (p, q) = (at(i, a), at(j, b));
        if b > a {
            strokes.move_to(p.0, p.1);
            for &(x, y) in &points[i..j] { strokes.line_to(x, y); }
            strokes.line_to(q.0, q.1);
        }
        add_cap(&mut caps, if a == 0. && !closed { style.start_cap } else { style.dash_cap },
            p, delta(points[i-1], points[i]), radius);
        add_cap(&mut caps, if b == total && !closed { style.end_cap } else { style.dash_cap },
            q, delta(points[j], points[j-1]), radius);
    };
    for origin in [offset-cycle, offset] {
        let stop = (origin+visible).min(total);
        if stop <= 0. || origin >= total { continue; }
        if pattern.is_empty() { dash(origin, stop); continue; }
        let start = origin + ((-origin / period).floor().max(0.)) * period;
        let repeats = ((stop-start)/period).ceil();
        if repeats * pattern.len() as f64 > 500_000. { return Err("破線の間隔が細かすぎます。".into()); }
        for k in 0..repeats as usize {
            let mut cursor = start + k as f64 * period;
            for pair in pattern.chunks_exact(2) {
                if cursor >= stop { break; }
                let end = cursor + f64::from(pair[0]) * f64::from(shape.line_thickness);
                dash(cursor, end.min(stop));
                cursor = end + f64::from(pair[1]) * f64::from(shape.line_thickness);
            }
        }
    }
    Ok((strokes, caps))
}

pub(super) fn write(path: &LinePath, frame: u64, shape: Shape, width: usize, height: usize, output: &mut impl Write) -> Result<(), String> {
    let points = flattened(path, frame);
    let mut pixmap = Pixmap::new(width as u32, height as u32).ok_or("Invalid multipoint raster dimensions")?;
    let offset = Transform::from_translate(width as f32 * 0.5, height as f32 * 0.5);
    if path.fill_argb >> 24 != 0 && let Some(fill) = trace(&points, true).finish() {
        pixmap.fill_path(&fill, &paint(path.fill_argb), FillRule::EvenOdd, offset, None);
    }
    if points.len() > 1 && shape.line_thickness > 0. && shape.line_style.length_rate > 0. && shape.color_argb >> 24 != 0 {
        let (strokes, caps) = segments(&points, shape, path.closed)?;
        let stroke = Stroke { width: shape.line_thickness, miter_limit: (path.miter_at(frame) / 100.).max(1.),
            line_join: match path.join {
                LineJoin::Miter => SkiaJoin::MiterClip, LineJoin::MiterOrBevel => SkiaJoin::Miter,
                LineJoin::Bevel => SkiaJoin::Bevel, LineJoin::Round => SkiaJoin::Round,
            }, ..Default::default() };
        let mut mask = tiny_skia::Mask::new(width as u32, height as u32).ok_or("Invalid stroke mask")?;
        if let Some(band) = strokes.finish().and_then(|p| p.stroke(&stroke, 1.)) {
            mask.fill_path(&band, FillRule::Winding, true, offset);
        }
        if let Some(caps) = caps.finish() { mask.fill_path(&caps, FillRule::Winding, true, offset); }
        let bounds = tiny_skia::Rect::from_xywh(0., 0., width as f32, height as f32).unwrap();
        pixmap.fill_rect(bounds, &paint(shape.color_argb), Transform::identity(), Some(&mask));
    }
    let data = pixmap.data();
    output.write_all(format!("P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut row = vec![0; width * 4];
    for source in data.chunks_exact(width * 4) {
        for (pixel, out) in source.chunks_exact(4).zip(row.chunks_exact_mut(4)) {
            let a = pixel[3];
            let unpremul = |c: u8| if a == 0 { 0 } else { ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8 };
            out.copy_from_slice(&[unpremul(pixel[0]), unpremul(pixel[1]), unpremul(pixel[2]), a]);
        }
        output.write_all(&row).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::LineDashStyle;

    #[test]
    fn quadratic_controls_and_closed_cubic_return_follow_native_anchors() {
        let mut path = LinePath::straight(100.);
        path.points.insert(1, crate::document::LinePoint::default());
        path.points[1].values[1] = -60.;
        path.kind = LineKind::QuadraticBezier;
        let open = flattened(&path, 0);
        assert_eq!(open[50], (0., -30.));
        path.closed = true;
        let closed = flattened(&path, 0);
        assert_eq!(closed[0], (0., 0.));
        assert_eq!(closed[100], (-25., -30.));
        path.kind = LineKind::CubicBezier;
        path.points[2].values[2] = 90.;
        let closed = flattened(&path, 0);
        assert!(closed[250].1 > 9.);
        assert_eq!(closed.first(), closed.last());
    }

    #[test]
    fn size_bounds_and_stroke_raster() {
        let path = LinePath::default();
        let dimensions = size(&path, 0, 6.);
        assert!(dimensions[0] >= 200. && dimensions[1] >= 6.);
        let shape = Shape { line_thickness: 6., color_argb: 0xffff0000, ..Shape::default() };
        let mut pam = Vec::new();
        write(&path, 0, shape, 202, 8, &mut pam).unwrap();
        let pixel_data = pam.windows(7).position(|window| window == b"ENDHDR\n").unwrap() + 7;
        let center = pixel_data + (4 * 202 + 101) * 4;
        assert_eq!(&pam[center..center+4], &[255, 0, 0, 255]);
    }

    #[test]
    fn zero_length_dashes_render_as_dots() {
        let path = LinePath::default();
        let shape = Shape { line_thickness: 6., color_argb: 0xffffffff,
            line_style: crate::document::LineStyle { dash_style: LineDashStyle::Dot, ..Default::default() },
            ..Shape::default() };
        let mut pam = Vec::new();
        write(&path, 0, shape, 202, 12, &mut pam).unwrap();
        let pixels = pam.windows(7).position(|window| window == b"ENDHDR\n").unwrap() + 7;
        let alpha = |x: usize| pam[pixels + (6 * 202 + x)*4 + 3];
        assert_eq!([alpha(13), alpha(19), alpha(25)], [255, 0, 255]);
    }
}
