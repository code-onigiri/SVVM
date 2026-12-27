use crate::document::{
    ArrowBarShape, Clip, LineCap, LineDashStyle, LineJoin, LineKind, LinePath, Project, Shape, ShapeKind,
};

pub fn shape_size(clip: &Clip, shape: Shape, project: &Project, frame: u64) -> (f32, f32) {
    if let Some(path) = &clip.line_path {
        path_size(path, frame, shape.line_thickness).into()
    } else if shape.kind == ShapeKind::Background {
        (project.width as f32, project.height as f32)
    } else {
        (plane_width(shape), plane_height(shape))
    }
}

// Keep the rotation origin at the wedge center, not the midpoint of the shaft.
pub fn plane_height(shape: Shape) -> f32 {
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

pub fn plane_width(shape: Shape) -> f32 {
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

pub fn arrow_bar_bottom(shape: Shape) -> f32 {
    shape.height * (shape.arrow_length.trunc() / 50.)
}

pub fn path_handle(p: [f32; 5], length: f32) -> (f32, f32) {
    let (s, c) = p[2].to_radians().sin_cos();
    (p[0] + c * length, p[1] + s * length)
}

pub fn path_size(path: &LinePath, frame: u64, thickness: f32) -> [f32; 2] {
    let mut bounds = [0_f32; 2];
    let mut include = |(x, y): (f32, f32)| {
        bounds[0] = bounds[0].max(x.abs());
        bounds[1] = bounds[1].max(y.abs());
    };
    for (i, point) in path.points.iter().enumerate() {
        let p = point.at(frame);
        include((p[0], p[1]));
        if path.kind == LineKind::CubicBezier {
            if path.closed || i > 0 { include(path_handle(p, -p[3])); }
            if path.closed || i + 1 < path.points.len() { include(path_handle(p, p[4])); }
        }
    }
    let margin = match path.join {
        LineJoin::Miter | LineJoin::MiterOrBevel => (path.miter_at(frame) / 100.).max(std::f32::consts::SQRT_2),
        _ => std::f32::consts::SQRT_2,
    };
    bounds.map(|v| (2. * v + margin * thickness).ceil().max(1.))
}
