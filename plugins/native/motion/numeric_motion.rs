use crate::document::{Project, TransformProperty};
use svvm_core::animation::{InterpolationMode, Keyframe};

pub(crate) fn bake(project: &mut Project, id: u64, property: &str, expr: &str) -> Result<(), String> {
    let property = parse_property(property)?;
    let clip = project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| clip.id == id).ok_or_else(|| format!("Clip {id} not found"))?;
    let start = clip.start_frame;
    let duration = clip.duration_frames;
    let end = start.checked_add(duration).ok_or("Clip frame range overflows")?;
    if !clip.supports_property(property) || clip.preview_locked { return Err("Property unavailable or clip locked".into()); }
    if expr.len() > 256 || duration > 1_000_000 { return Err("Expression or key range is too long".into()); }
    let peaks = if expr.contains("volume") {
        let path = std::path::Path::new(clip.source.as_deref().ok_or("volume requires audio")?);
        crate::waveform::peaks_with_duration_track(path, duration.min(16384) as usize, clip.audio_track_index)?
            .ok_or("Source has no audio")?
    } else { (0., Vec::new()) };
    let seconds = project.frame_rate_den as f64 / project.frame_rate_num as f64;
    let bins_per_second = if peaks.0 > 0. { peaks.1.len() as f64 / peaks.0 } else { 0. };
    let mut keys = Vec::with_capacity(duration as usize);
    for frame in start..end {
        let t = (frame - start) as f64 * seconds;
        let at = (clip.source_start_frame as f64 * seconds + t) * bins_per_second;
        let mut parser = Parser { input: expr.as_bytes(), pos: 0, t, source: Some((clip, property)), ab: [0.;2],
            frame: frame as f64, index: (frame - start) as f64,
            volume: peaks.1.get(at as usize).copied().unwrap_or(0.) as f64 };
        let value = parser.expression()?;
        parser.space();
        if parser.pos != parser.input.len() || !clip.property_range(property).contains(&(value as f32)) {
            return Err(format!("Invalid expression or out-of-range result at frame {frame}"));
        }
        keys.push(Keyframe { frame, value: value as f32, interpolation: InterpolationMode::Step });
    }
    let clip = project.tracks.iter_mut().flat_map(|track| &mut track.clips).find(|clip| clip.id == id).unwrap();
    *clip.keyframes_mut(property) = keys;
    Ok(())
}

fn parse_property(name: &str) -> Result<TransformProperty, String> {
    TransformProperty::ALL.into_iter().find(|&p| property_name(p) == name)
        .ok_or_else(|| format!("Unsupported property: {name}"))
}
fn property_name(p: TransformProperty) -> &'static str { match p {
    TransformProperty::Scale => "scale", TransformProperty::PositionX => "position_x", TransformProperty::PositionY => "position_y",
    TransformProperty::PositionZ => "position_z", TransformProperty::Rotation => "rotation", TransformProperty::Opacity => "opacity",
    TransformProperty::Volume => "volume", TransformProperty::Pan => "pan", TransformProperty::Speed => "speed",
    TransformProperty::ShapeWidth => "width", TransformProperty::ShapeHeight => "height", TransformProperty::StrokeThickness => "stroke",
    TransformProperty::CenterAngle => "center_angle", TransformProperty::CenterAngleBase => "center_angle_base",
    TransformProperty::SuperformulaM => "superformula_m", TransformProperty::SuperformulaN => "superformula_n",
    TransformProperty::LineLengthRate => "line_length_rate", TransformProperty::LineDashOffset => "line_dash_offset",
    TransformProperty::LineThickness => "line_thickness", TransformProperty::ShapeRound => "round", TransformProperty::Dent => "dent",
    TransformProperty::MaskBlur => "mask_blur", TransformProperty::TransitionAngle => "transition_angle",
    TransformProperty::TransitionFadeStart => "transition_fade_start", TransformProperty::TransitionSlices => "transition_slices",
    TransformProperty::TransitionShift => "transition_shift", TransformProperty::TransitionFov => "transition_fov",
    TransformProperty::TransitionRadius => "transition_radius", TransformProperty::TransitionFit => "transition_fit",
    TransformProperty::TransitionShadow => "transition_shadow", TransformProperty::TransitionLines => "transition_lines",
    TransformProperty::TransitionRandomness => "transition_randomness", TransformProperty::TransitionTolerance => "transition_tolerance",
    TransformProperty::TextSize => "text_size", TransformProperty::TextHeight => "text_height",
    TransformProperty::TextSpacing => "text_spacing", TransformProperty::TextWidth => "text_width",
} }

pub(crate) fn node_formula(expr: &str, ab: [f32; 2], frame: f32, index: i32, seconds: f32) -> Result<f32, String> {
    if expr.len() > 128 || !expr.is_ascii() { return Err("半角128文字以内で入力してください".into()); }
    let mut parser = Parser { input: expr.as_bytes(), pos: 0, t: seconds.into(), frame: frame.into(),
        index: index.into(), volume: 0., source: None, ab: ab.map(f64::from) };
    let result = parser.expression()?;
    parser.space();
    if parser.pos != expr.len() { return Err("式の末尾が不正です".into()); }
    Ok(result as f32)
}

struct Parser<'a> { input: &'a [u8], pos: usize, t: f64, frame: f64, index: f64, volume: f64,
    source: Option<(&'a crate::document::Clip, TransformProperty)>, ab: [f64;2] }
impl Parser<'_> {
    fn space(&mut self) { while self.input.get(self.pos).is_some_and(u8::is_ascii_whitespace) { self.pos += 1; } }
    fn expression(&mut self) -> Result<f64, String> { let mut n = self.term()?; loop { self.space(); match self.input.get(self.pos) { Some(b'+') => { self.pos += 1; n += self.term()? }, Some(b'-') => { self.pos += 1; n -= self.term()? }, _ => break } } Ok(n) }
    fn term(&mut self) -> Result<f64, String> { let mut n = self.atom()?; loop { self.space(); match self.input.get(self.pos) { Some(b'*') => { self.pos += 1; n *= self.atom()? }, Some(b'/') => { self.pos += 1; n /= self.atom()? }, _ => break } } Ok(n) }
    fn atom(&mut self) -> Result<f64, String> {
        self.space();
        if self.input.get(self.pos) == Some(&b'-') { self.pos += 1; return Ok(-self.atom()?); }
        if self.input.get(self.pos) == Some(&b'(') { self.pos += 1; let n = self.expression()?; self.space(); if self.input.get(self.pos) != Some(&b')') { return Err("Expected ')'".into()); } self.pos += 1; return Ok(n); }
        let rest = std::str::from_utf8(&self.input[self.pos..]).map_err(|_| "Invalid expression")?;
        if self.source.is_none() {
            match rest.as_bytes().first() {
                Some(b'A' | b'a') => { self.pos += 1; return Ok(self.ab[0]); }
                Some(b'B' | b'b') => { self.pos += 1; return Ok(self.ab[1]); }
                _ => {}
            }
        }
        if let Some((clip, property)) = self.source && let Some(arg) = rest.strip_prefix("prop(") {
            let (name, _) = arg.split_once(')').ok_or("Expected ')'")?;
            let source = parse_property(name.trim())?;
            if source == property || !clip.supports_property(source) { return Err("Self reference or unsupported property".into()); }
            self.pos += 6 + name.len();
            return Ok(clip.value_at(source, self.frame as u64) as f64);
        }
        for (name, value) in [("frame", self.frame), ("index", self.index), ("volume", self.volume), ("t", self.t)] {
            if name == "volume" && self.source.is_none() { continue; }
            if rest.starts_with(name) && rest.as_bytes().get(name.len()).is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_') { self.pos += name.len(); return Ok(value); }
        }
        for (name, fun) in [("sin", f64::sin as fn(f64)->f64), ("cos", f64::cos)] {
            if let Some(arg) = rest.strip_prefix(name).and_then(|s| s.strip_prefix('(')) { let _ = arg; self.pos += name.len() + 1; let x = self.expression()?; self.space(); if self.input.get(self.pos) != Some(&b')') { return Err("Expected ')'".into()); } self.pos += 1; return Ok(fun(x)); }
        }
        let bytes = self.input;
        let start = self.pos;
        while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) { self.pos += 1; }
        if bytes.get(self.pos) == Some(&b'.') { self.pos += 1; while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) { self.pos += 1; } }
        if self.pos == start { return Err("Expected number, variable, or function".into()); }
        if matches!(bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(bytes.get(self.pos), Some(b'+' | b'-')) { self.pos += 1; }
            let exponent = self.pos;
            while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) { self.pos += 1; }
            if exponent == self.pos { return Err("Invalid exponent".into()); }
        }
        Ok(std::str::from_utf8(&bytes[start..self.pos]).map_err(|_| "Invalid number")?.parse::<f64>().map_err(|_| "Invalid number")?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bakes_expression_to_editable_keys_without_mutating_on_error() {
        let mut project = Project::sample();
        let track = project.tracks.first_mut().unwrap();
        let clip = track.clips.first_mut().unwrap();
        let (id, start, duration) = (clip.id, clip.start_frame, clip.duration_frames);
        bake(&mut project, id, "position_x", "10 + 2 * sin(t)").unwrap();
        let keys = &project.tracks[0].clips[0].position_x_keyframes;
        assert_eq!(keys.len(), duration as usize);
        assert_eq!(keys[0].frame, start);
        let before = keys.clone();
        assert!(bake(&mut project, id, "position_x", "position_x + 1").is_err());
        assert_eq!(project.tracks[0].clips[0].position_x_keyframes, before);
    }
}
