use super::*;

impl Project {
    pub fn validate(&self) -> Result<(), String> {
        let scenes = std::iter::once(self).chain(self.additional_scenes.iter()).collect::<Vec<_>>();
        for (index, scene) in scenes.iter().enumerate() {
            if index != 0 && !scene.additional_scenes.is_empty() {
                return Err("Additional scenes must not contain additional scenes".into());
            }
            if index != 0 && !scene.voice_characters.is_empty() {
                return Err("Additional scenes must not define voice characters".into());
            }
            if index != 0 && !scene.pronunciation.is_empty() {
                return Err("Additional scenes must not define pronunciation".into());
            }
            scene.validate_local()?;
            crate::scene::validate_mattes(scene)?;
            for clip in scene.tracks.iter().flat_map(|track| &track.clips) {
                if let Some(target) = clip.scene_ref {
                    if target >= scenes.len() {
                        return Err(format!("Scene reference {target} for clip {} is out of range", clip.id));
                    }
                }
            }
        }
        let mut indegree = vec![0usize; scenes.len()];
        for scene in &scenes {
            for target in scene.tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| clip.scene_ref) {
                indegree[target] += 1;
            }
        }
        let mut ready = indegree.iter().enumerate().filter_map(|(i, &degree)| (degree == 0).then_some(i)).collect::<Vec<_>>();
        let mut visited = 0;
        while let Some(index) = ready.pop() {
            visited += 1;
            for target in scenes[index].tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| clip.scene_ref) {
                indegree[target] -= 1;
                if indegree[target] == 0 {
                    ready.push(target);
                }
            }
        }
        if visited != scenes.len() {
            return Err("Scene references contain a cycle".into());
        }
        Ok(())
    }

    fn validate_local(&self) -> Result<(), String> {
        if let Some(grid) = self.grid { grid.validate()?; }
        if self.schema_version != 1 {
            return Err(format!("Unsupported project schema {}", self.schema_version));
        }
        if self.width == 0 || self.height == 0 || self.frame_rate_num == 0 || self.frame_rate_den == 0 {
            return Err("Project dimensions and frame rate must be positive".into());
        }
        if !valid_audio_sample_rate(self.audio_sample_rate) {
            return Err("Audio sample rate must be between 8000 and 192000 Hz".into());
        }
        if self.camera.as_ref().is_some_and(|camera| !camera.validate()) {
            return Err("Invalid project camera settings".into());
        }
        use TransformProperty::*;
        if !Scale.range().contains(&self.scale)
            || !PositionX.range().contains(&self.position_x)
            || !PositionY.range().contains(&self.position_y)
            || !Opacity.range().contains(&self.opacity)
            || !Rotation.range().contains(&self.rotation)
        {
            return Err("Project transform values are outside their supported range".into());
        }
        validate_characters(&self.voice_characters)?;
        if !valid_pronunciation(&self.pronunciation) {
            return Err("Pronunciation terms and readings must not be blank or contain control or line-separator characters".into());
        }
        let mut track_ids = HashSet::new();
        let mut clip_ids = HashSet::new();
        for track in &self.tracks {
            if !track_ids.insert(track.id) {
                return Err(format!("Duplicate track ID {}", track.id));
            }
            if !track.volume.is_finite() || !(0.0..=10_000.0).contains(&track.volume) {
                return Err(format!("Invalid volume for track {}", track.id));
            }
            if !track.audio.validate() {
                return Err(format!("Invalid audio settings for track {}", track.id));
            }
            for clip in &track.clips {
                if !clip_ids.insert(clip.id) {
                    return Err(format!("Duplicate clip ID {}", clip.id));
                }
                Self::validate_project_clip(clip)?;
            }
        }
        Ok(())
    }

    pub fn validate_project_clip(clip: &Clip) -> Result<(), String> {
        use TransformProperty::*;
        validate_clip(clip)?;
        for (name, property, base) in [
            ("scale", Scale, clip.scale),
            ("font_size", TextSize, 48.),
            ("line_height", TextHeight, 100.),
            ("letter_spacing", TextSpacing, 0.),
            ("max_width", TextWidth, 0.),
            ("position_x", PositionX, clip.position_x),
            ("position_y", PositionY, clip.position_y),
            ("position_z", PositionZ, clip.depth.z),
            ("opacity", Opacity, clip.opacity),
            ("rotation", Rotation, clip.rotation),
            ("stroke", StrokeThickness, clip.stroke_shape().and_then(|s| s.stroke_thickness).unwrap_or(4000.)),
            ("width", ShapeWidth, clip.geometry().map_or(100., |shape| shape.width)),
            ("height", ShapeHeight, clip.geometry().map_or(100., |shape| shape.height)),
            ("center_angle", CenterAngle, clip.geometry().map_or(270., |shape| shape.center_angle)),
            ("center_angle_base", CenterAngleBase, clip.geometry().map_or(0., |shape| shape.center_angle_base)),
            ("superformula_m", SuperformulaM, clip.geometry().map_or(4., |shape| shape.superformula_m)),
            ("superformula_n", SuperformulaN, clip.geometry().map_or(2.5, |shape| shape.superformula_n)),
            ("line_length_rate", LineLengthRate, clip.geometry().map_or(100., |s| s.line_style.length_rate)),
            ("line_dash_offset", LineDashOffset, clip.geometry().map_or(0., |s| s.line_style.dash_offset)),
            ("line_thickness", LineThickness, clip.geometry().map_or(default_line_thickness(), |s| s.line_thickness)),
            ("round", ShapeRound, 0.),
            ("dent", Dent, 0.),
            ("mask_blur", MaskBlur, 0.),
            ("volume", Volume, clip.sound.volume),
            ("pan", Pan, clip.sound.pan),
            ("speed", Speed, clip.playback.percent),
            ("transition_angle", TransitionAngle, clip.transition_style.angle().unwrap_or(0.)),
            ("transition_fade_start", TransitionFadeStart, match clip.transition_style {
                TransitionStyle::ShrinkRotate { fade_start, .. } => fade_start, _ => 50.,
            }),
            ("transition_slices", TransitionSlices, match clip.transition_style {
                TransitionStyle::Slice { slices, .. } => slices, _ => 6.,
            }),
                    ("transition_shift", TransitionShift, match clip.transition_style {
                TransitionStyle::Slice { shift, .. } => shift, _ => 0.,
            }),
            ("transition_fov", TransitionFov, match clip.transition_style {
                TransitionStyle::Flip { fov, .. } | TransitionStyle::CubeRotation { fov, .. } | TransitionStyle::Swap { fov, .. } => fov, _ => 56.738094,
            }),
            ("transition_radius", TransitionRadius, match clip.transition_style {
                TransitionStyle::Swap { radius, .. } => radius, _ => 100.,
            }),
            ("transition_fit", TransitionFit, match clip.transition_style {
                TransitionStyle::Flip { fit, .. } | TransitionStyle::CubeRotation { fit, .. } => fit, _ => 100.,
            }),
            ("transition_shadow", TransitionShadow, match clip.transition_style {
                TransitionStyle::Flip { shadow, .. } | TransitionStyle::CubeRotation { shadow, .. } => shadow, _ => 50.,
            }),
            ("transition_lines", TransitionLines, match clip.transition_style {
                TransitionStyle::RandomLine { lines, .. } => lines, _ => 4000.,
            }),
            ("transition_randomness", TransitionRandomness, match clip.transition_style {
                TransitionStyle::RandomLine { randomness, .. } => randomness, _ => 100.,
            }),
            ("transition_tolerance", TransitionTolerance, match clip.transition_style {
                TransitionStyle::RuleImage { tolerance, .. } => tolerance, _ => 3.,
            }),
        ] {
            if !property.range().contains(&base) {
                return Err(format!("Invalid transform values for clip {}", clip.id));
            }
            let keyframes = clip.keyframes(property);
            if keyframes.iter().any(|keyframe| !keyframe.interpolation.valid() || !clip.accepts_property_value(property, keyframe.value))
                || !valid_channel_modes(keyframes)
                || keyframes.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
            {
                return Err(format!("Invalid {name} keyframes for clip {}", clip.id));
            }
        }
        Ok(())
    }
}

pub fn validate_clip(clip: &Clip) -> Result<(), String> {
    if clip.plugin_effect.as_ref().is_some_and(|e| !e.valid_for(clip)) {
        return Err(format!("Invalid plugin effect for clip {}", clip.id));
    }
    if clip.portrait.as_ref().is_some_and(|p| !clip.accepts_portrait(p)) {
        return Err(format!("Invalid portrait for clip {}", clip.id));
    }
    if clip.audio_track_index > 100_000 || clip.audio_track_index != 0
        && (!matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
            || clip.source.is_none() || clip.voice.is_some() || clip.scene_ref.is_some())
    {
        return Err(format!("Invalid audio track index for clip {}", clip.id));
    }
    clip.check_shape_animation(clip.geometry().map(|s| s.kind))?;
    if clip.line_path.as_ref().is_some_and(|p| !p.validate()) {
        return Err(format!("Invalid line path for clip {}", clip.id));
    }
    if !clip.mask_blur_keyframes.is_empty() { clip.check_property(TransformProperty::MaskBlur)?; }
    if matches!(clip.kind, ClipKind::Audio) && !clip.blend.is_normal() {
        return Err(format!("Invalid audio blend for clip {}", clip.id));
    }
    if !clip.scene_ref_is_valid() {
        return Err(format!("Invalid scene reference clip {}", clip.id));
    }
    if clip.shape.is_some_and(|shape| !shape.validate() || !matches!(clip.kind, ClipKind::Image)
        || clip.source.as_deref().is_some_and(|source| {
            !matches!(shape.kind, ShapeKind::AudioSpectrum) && !is_svg_source(source)
        })
        || clip.source_start_frame != 0) {
        return Err(format!("Invalid shape clip {}", clip.id));
    }
    if !clip.transition_style.valid() || (clip.transition.is_none() && !clip.transition_style.is_fade())
        || clip.transition_style.angle().is_none() && !clip.transition_angle_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::ShrinkRotate { .. }) && !clip.transition_fade_start_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::Slice { .. })
            && (!clip.transition_slices_keyframes.is_empty() || !clip.transition_shift_keyframes.is_empty())
        || !matches!(clip.transition_style, TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. } | TransitionStyle::Swap { .. })
            && !clip.transition_fov_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::Swap { .. }) && !clip.transition_radius_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. })
            && (!clip.transition_fit_keyframes.is_empty() || !clip.transition_shadow_keyframes.is_empty())
        || !matches!(clip.transition_style, TransitionStyle::RandomLine { .. })
            && (!clip.transition_lines_keyframes.is_empty() || !clip.transition_randomness_keyframes.is_empty())
        || !matches!(clip.transition_style, TransitionStyle::RuleImage { .. })
            && (!clip.transition_tolerance_keyframes.is_empty() || clip.transition_rule_file.is_some())
        || clip.transition_rule_file.as_ref().is_some_and(|file| file.trim().is_empty()) {
        return Err(format!("Invalid transition settings for clip {}", clip.id));
    }
    if let Some(mode) = clip.transition {
        if !mode.is_transition_easing() || !matches!(clip.kind, ClipKind::Image) || clip.source.is_some()
            || clip.source_start_frame != 0 || clip.shape.is_some() || clip.layer_item.is_some() || !clip.effects.is_empty()
            || clip.opacity != 100. || clip.scale != 100. || clip.rotation != 0.
            || clip.position_x != 0. || clip.position_y != 0. || clip.fade != ClipFade::default()
            || clip.depth != ClipDepth::default() || !clip.blend.is_normal() || clip.flip_horizontal
            || clip.always_on_top || clip.clipping
            || TransformProperty::ALL.iter().any(|&p| {
                !(p.is_transition_property() && clip.supports_property(p))
                    && !clip.keyframes(p).is_empty()
            })
        {
            return Err(format!("Invalid scene transition {}", clip.id));
        }
    }
    if clip.layer_item.as_ref().is_some_and(|item| !valid_layer_item(item)
        || !matches!(clip.kind, ClipKind::Image) || clip.source.is_some() || clip.shape.is_some()) {
        return Err(format!("Invalid layer item clip {}", clip.id));
    }
    if clip.native_image_size && (!matches!(clip.kind, ClipKind::Image)
        || clip.shape.is_some() || clip.source.is_none())
    {
        return Err(format!("Native image sizing requires a file-backed image clip ({})", clip.id));
    }
    if clip.duration_frames == 0 || clip.start_frame.checked_add(clip.duration_frames).is_none() {
        return Err(format!("Invalid time range for clip {}", clip.id));
    }
    if clip.shared_keyframes.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(format!("Unsorted or duplicate shared keyframes for clip {}", clip.id));
    }
    if !clip.fade.validate() {
        return Err(format!("Invalid clip fade for clip {}", clip.id));
    }
    if !clip.sound.validate()
        || (!matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
            && (clip.sound != ClipAudio::default() || !clip.volume_keyframes.is_empty() || !clip.pan_keyframes.is_empty()))
    {
        return Err(format!("Invalid audio settings for clip {}", clip.id));
    }
    if !clip.echo.validate()
        || (!clip.supports_echo() && clip.echo != ClipEcho::default())
    {
        return Err(format!("Invalid echo settings for clip {}", clip.id));
    }
    if !clip.speed_offset.is_finite()
        || crate::speed::animated(clip) && (!clip.supports_speed() || clip.duration_frames > 4_000_000)
    {
        return Err(format!("Invalid speed settings for clip {}", clip.id));
    }
    if !clip.playback.validate()
        || (clip.playback != ClipPlayback::default()
            && !((matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
                && (clip.source.is_some() || clip.voice.is_some()))
                || clip.scene_ref.is_some()))
    {
        return Err(format!("Invalid playback settings for clip {}", clip.id));
    }
    validate_effects(clip, &clip.effects)?;
    validate_transition_effects(clip, &clip.transition_before_effects)?;
    validate_transition_effects(clip, &clip.transition_after_effects)?;
    if clip.timer.is_some_and(|timer| !timer.valid() || !matches!(clip.kind, ClipKind::Text)
        || clip.source.is_some() || clip.source_start_frame != 0) {
        return Err(format!("Invalid timer for clip {}", clip.id));
    }
    if !clip.decorations.is_empty() && (!clip.is_caption() || !valid_decorations(&clip.name, &clip.decorations)) {
        return Err(format!("Invalid text decorations for clip {}", clip.id));
    }
    if clip.text_style.as_ref().is_some_and(|style| {
        !matches!(clip.kind, ClipKind::Text) || !style.validate()
    }) || clip.has_text_animation() && !clip.is_caption() {
        return Err(format!("Invalid text style for clip {}", clip.id));
    }
    if !clip.depth.validate() {
        return Err(format!("Invalid depth settings for clip {}", clip.id));
    }
    if clip.always_on_top && matches!(clip.kind, ClipKind::Audio) {
        return Err(format!("Audio clip {} cannot be always on top", clip.id));
    }
    if clip.flip_horizontal && matches!(clip.kind, ClipKind::Audio) {
        return Err(format!("Audio clip {} cannot be flipped", clip.id));
    }
    if clip.group_id == Some(0) {
        return Err(format!("Invalid group ID for clip {}", clip.id));
    }
    if let Some(face) = &clip.voice_face && (clip.voice.is_none() || !face.valid())
    {
        return Err(format!("Invalid voice face for clip {}", clip.id));
    }
    if clip.voice.as_ref().is_some_and(|voice| {
        !matches!(clip.kind, ClipKind::Audio)
            || voice.character.trim().is_empty()
            || voice.text.trim().is_empty()
            || voice.spoken_text.trim().is_empty()
            || voice.timed_duration == Some(0)
            || voice.source.validate().is_err()
            || voice.pronounce.as_ref().is_some_and(|p| crate::voice::validate_pronounce(p).is_err())
            || (voice.custom_reading && !valid_pronunciation_value(&voice.spoken_text))
            || voice.tuning.is_some_and(|tuning| tuning.validate().is_err())
            || voice.custom_tuning.validate().is_err()
    }) {
        return Err(format!("Invalid voice metadata for clip {}", clip.id));
    }
    Ok(())
}

pub(super) fn valid_layer_item(item: &LayerItem) -> bool {
    match item {
        LayerItem::FrameBuffer { .. } => true,
        LayerItem::Group { range, center, .. } => (1..=999).contains(range)
            && matches!(center.as_str(), "ScreenCenter" | "ImageCenter"),
        LayerItem::Effect { mask, blur, .. } => mask.validate() && blur.is_finite() && (0.0..=250.0).contains(blur),
    }
}

pub(super) fn validate_transition_effects(clip: &Clip, effects: &[ClipEffect]) -> Result<(), String> {
    if effects.iter().any(|effect| clip.transition.is_none() || effect.is_audio()
        || !effect.supports_visual_kind(clip.kind) || !effect.validate()) {
        return Err(format!("Invalid transition effects for clip {}", clip.id));
    }
    Ok(())
}

pub(super) fn validate_effects(clip: &Clip, effects: &[ClipEffect]) -> Result<(), String> {
    if effects.iter().any(|effect| {
        clip.transition.is_some() || !effect.validate()
            || if effect.is_audio() {
                !clip.supports_audio_effects()
            } else {
                !effect.supports_visual_kind(clip.kind)
            }
    }) {
        return Err(format!("Invalid effects for clip {}", clip.id));
    }
    Ok(())
}
