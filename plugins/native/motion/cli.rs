use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input, output, clip, property, frame, mode] if flag == "--set-keyframe-mode" => {
            let property = match property.to_str() {
                Some("scale") => TransformProperty::Scale,
                Some("x") => TransformProperty::PositionX,
                Some("y") => TransformProperty::PositionY,
                Some("z") => TransformProperty::PositionZ,
                Some("rotation") => TransformProperty::Rotation,
                Some("opacity") => TransformProperty::Opacity,
                Some("volume") => TransformProperty::Volume,
                Some("pan") => TransformProperty::Pan,
                Some("speed") => TransformProperty::Speed,
                Some("stroke") => TransformProperty::StrokeThickness,
                Some("shape-width") => TransformProperty::ShapeWidth,
                Some("shape-height") => TransformProperty::ShapeHeight,
                Some("center-angle") => TransformProperty::CenterAngle,
                Some("shape-round") => TransformProperty::ShapeRound,
                Some("dent") => TransformProperty::Dent,
                Some("center-angle-base") => TransformProperty::CenterAngleBase,
                Some("superformula-m") => TransformProperty::SuperformulaM,
                Some("superformula-n") => TransformProperty::SuperformulaN,
                Some("font-size") => TransformProperty::TextSize,
                Some("line-height") => TransformProperty::TextHeight,
                Some("letter-spacing") => TransformProperty::TextSpacing,
                Some("max-width") => TransformProperty::TextWidth,
                Some("line-length-rate") => TransformProperty::LineLengthRate,
                Some("line-dash-offset") => TransformProperty::LineDashOffset,
                Some("line-thickness") => TransformProperty::LineThickness,
                Some("mask-blur") => TransformProperty::MaskBlur,
                Some("transition-angle") => TransformProperty::TransitionAngle,
                Some("transition-fade-start") => TransformProperty::TransitionFadeStart,
                Some("transition-slices") => TransformProperty::TransitionSlices,
                Some("transition-shift") => TransformProperty::TransitionShift,
                Some("transition-radius") => TransformProperty::TransitionRadius,
                Some("transition-fov") => TransformProperty::TransitionFov,
                Some("transition-fit") => TransformProperty::TransitionFit,
                Some("transition-shadow") => TransformProperty::TransitionShadow,
                Some("transition-lines") => TransformProperty::TransitionLines,
                Some("transition-randomness") => TransformProperty::TransitionRandomness,
                Some("transition-tolerance") => TransformProperty::TransitionTolerance,
                _ => return Err("Property must be scale, x, y, z, rotation, opacity, volume, pan, speed, stroke, shape-width, shape-height, shape-round, dent, center-angle, center-angle-base, superformula-m, superformula-n, line-length-rate, line-dash-offset, line-thickness, mask-blur, transition-angle, transition-fade-start, transition-slices, transition-shift, transition-radius, transition-fov, transition-fit, transition-shadow, transition-lines, transition-randomness, or transition-tolerance".into()),
            };
            let clip_id = number(clip, "clip ID")?;
            let frame = number(frame, "frame")?;
            let mut project = Project::load(Path::new(input))?;
            let mode = mode.to_str().ok_or("Invalid interpolation mode")?;
            let command = match mode.split_once(':') {
                Some(("velocity", value)) => project.motion_edit(clip_id, property, frame, svvm_core::animation::Motion::Velocity, value)?,
                Some(("repeat", value)) => project.motion_edit(clip_id, property, frame, svvm_core::animation::Motion::Repeat, value)?,
                Some(("random", value)) => project.motion_edit(clip_id, property, frame, svvm_core::animation::Motion::Random, value)?,
                Some(("bezier", value)) => {
                    let mut coords = value.split(',');
                    let mut points = [0.; 4];
                    for point in &mut points {
                        *point = coords.next().and_then(|s| s.parse().ok()).ok_or("Expected bezier:X1,Y1,X2,Y2")?;
                    }
                    if coords.next().is_some() { return Err("Expected four Bezier coordinates".into()); }
                    project.animation_edit(clip_id, property, frame, InterpolationMode::Bezier(points), None)?
                }
                _ => {
                    let interpolation = match mode {
                        "linear" => InterpolationMode::Linear,
                        "step" => InterpolationMode::Step,
                        "smoothstep" => InterpolationMode::Smoothstep,
                        "spline" => InterpolationMode::Spline,
                        name => InterpolationMode::EASINGS.iter()
                            .find(|entry| entry.3 == name || (entry.1 >= 10001 && name.strip_suffix("-int") == Some(entry.3)))
                            .map(|entry| if name.ends_with("-int") { InterpolationMode::GlobalEasing(entry.1 as u16 + 4) } else { entry.0 })
                            .ok_or("Expected velocity:DELTA, repeat:SECONDS, random:SECONDS, bezier:X1,Y1,X2,Y2, linear, spline, step, smoothstep, acceleration or easing name with optional -int")?,
                    };
                    project.animation_edit(clip_id, property, frame, interpolation, None)?
                }
            };
            project.execute(command)?;
            project.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
