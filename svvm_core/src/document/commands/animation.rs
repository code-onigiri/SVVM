use super::*;
use super::validation::{validate_effects, validate_transition_effects};

impl Project {
    pub(super) fn apply_restore_auto_fill(
        &mut self,
        edit: Box<EditCommand>,
        ids: Vec<u64>,
    ) -> Result<EditCommand, String> {
        let redo = self.execute(*edit)?;
        for clip in self.tracks.iter_mut().flat_map(|track| &mut track.clips) {
            if ids.contains(&clip.id) { clip.geometry_mut().stroke_thickness = None; }
        }
        Ok(redo)
    }

    pub(super) fn apply_clip_position(
        &mut self,
        clip_id: u64,
        frame: u64,
        axes: [Option<PositionValue>; 2],
    ) -> Result<EditCommand, String> {
        if axes.iter().flatten().filter_map(|axis| match axis {
            PositionValue::Static(value) => Some(*value),
            PositionValue::Animated(key) => key.map(|key| key.value),
        }).any(|value| !TransformProperty::PositionX.range().contains(&value)) {
            return Err("Position is outside its supported range".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if clip.preview_locked { return Err("Item is locked in the preview".into()); }
        for (keys, axis) in [&clip.position_x_keyframes, &clip.position_y_keyframes].into_iter().zip(&axes) {
            if let Some(PositionValue::Animated(key)) = axis {
                check_bezier_edit(keys, frame, key.map(|k| k.interpolation))?;
            }
        }
        let mut previous = [None; 2];
        for (((base, keys), axis), old) in [
            (&mut clip.position_x, &mut clip.position_x_keyframes),
            (&mut clip.position_y, &mut clip.position_y_keyframes),
        ].into_iter().zip(axes).zip(&mut previous) {
            *old = axis.map(|axis| match axis {
                PositionValue::Static(value) => PositionValue::Static(std::mem::replace(base, value)),
                PositionValue::Animated(new) => {
                    let new = new.map(|key| Keyframe { frame, ..key });
                    let old = match (keys.binary_search_by_key(&frame, |key| key.frame), new) {
                        (Ok(index), Some(new)) => Some(std::mem::replace(&mut keys[index], new)),
                        (Ok(index), None) => Some(keys.remove(index)),
                        (Err(index), Some(new)) => { keys.insert(index, new); None }
                        (Err(_), None) => None,
                    };
                    PositionValue::Animated(old)
                }
            });
        }
        Ok(EditCommand::SetClipPosition { clip_id, frame, axes: previous })
    }

    pub(super) fn apply_keyframe(
        &mut self,
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
        value: Option<f32>,
    ) -> Result<EditCommand, String> {
        let removed = if value.is_none() {
            self.clip_keyframes(clip_id, property)
                .and_then(|keys| keys.iter().find(|key| key.frame == frame))
                .copied()
        } else {
            None
        };
        let old = self.set_keyframe_value(clip_id, property, frame, value)?;
        if let Some(keyframe) = removed {
            return Ok(EditCommand::RestoreKeyframe { clip_id, property, keyframe });
        }
        Ok(EditCommand::SetKeyframe {
            clip_id,
            property,
            frame,
            value: old,
        })
    }

    pub(super) fn apply_move_marker(&mut self, clip_id: u64, from: u64, to: u64) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !clip.marker_limits(from).is_some_and(|(min, max)| (min..=max).contains(&to)) {
            return Err("キーフレームを隣のキーフレームやアイテムの端まで移動できません。".into());
        }
        for frame in clip.animation_frames_mut().filter(|frame| **frame == from) {
            *frame = to;
        }
        Ok(EditCommand::MoveMarker { clip_id, from: to, to: from })
    }

    pub(super) fn apply_transform_frame(
        &mut self,
        clip_id: u64,
        frame: u64,
        shared: bool,
        values: [Option<(f32, InterpolationMode)>; TransformProperty::ALL.len()],
        effects: [Option<Vec<ClipEffect>>; 3],
    ) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        for (property, value) in TransformProperty::ALL.into_iter().zip(values) {
            if let Some((v, _)) = value {
                if clip.transition.is_some() && !property.is_transition_property() {
                    return Err("シーン切り替えには通常の描画設定を適用できません。".into());
                }
                clip.check_property(property)?;
                if !clip.accepts_property_value(property, v) {
                    return Err("Keyframe value is outside its supported range".into());
                }
            }
        }
        let [normal, before, after] = effects;
        if let Some(stack) = &normal { validate_effects(clip, stack)?; }
        for stack in before.iter().chain(&after) { validate_transition_effects(clip, stack)?; }
        let effects = [
            normal.map(|v| std::mem::replace(&mut clip.effects, v)),
            before.map(|v| std::mem::replace(&mut clip.transition_before_effects, v)),
            after.map(|v| std::mem::replace(&mut clip.transition_after_effects, v)),
        ];
        let was_shared = match (clip.shared_keyframes.binary_search(&frame), shared) {
            (Ok(index), false) => { clip.shared_keyframes.remove(index); true }
            (Ok(_), true) => true,
            (Err(index), true) => { clip.shared_keyframes.insert(index, frame); false }
            (Err(_), false) => false,
        };
        let old = std::array::from_fn(|i| {
            let keys = clip.keyframes_mut(TransformProperty::ALL[i]);
            match (keys.binary_search_by_key(&frame, |key| key.frame), values[i]) {
                (Ok(index), Some((value, interpolation))) => {
                    let old = std::mem::replace(&mut keys[index], Keyframe { frame, value, interpolation });
                    Some((old.value, old.interpolation))
                }
                (Ok(index), None) => {
                    let old = keys.remove(index);
                    Some((old.value, old.interpolation))
                }
                (Err(index), Some((value, interpolation))) => {
                    keys.insert(index, Keyframe { frame, value, interpolation });
                    None
                }
                (Err(_), None) => None,
            }
        });
        Ok(EditCommand::SetTransformFrame { clip_id, frame, shared: was_shared, values: old, effects })
    }

    pub(super) fn apply_restore_keyframe(
        &mut self,
        clip_id: u64,
        property: TransformProperty,
        keyframe: Keyframe,
    ) -> Result<EditCommand, String> {
        let inverse = self.execute(EditCommand::SetKeyframe {
            clip_id, property, frame: keyframe.frame, value: Some(keyframe.value),
        })?;
        self.execute(EditCommand::SetKeyframeInterpolation {
            clip_id, property, frame: keyframe.frame, interpolation: keyframe.interpolation, end_value: None,
        })?;
        Ok(inverse)
    }

    pub(super) fn apply_property_animation(
        &mut self,
        clip_id: u64,
        property: TransformProperty,
        keys: Vec<Keyframe>,
        base: Option<f32>,
    ) -> Result<EditCommand, String> {
        let clip = self.property_clip_mut(clip_id, property)?;
        clip.check_property(property)?;
        if keys.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
            || keys.iter().any(|k| !k.interpolation.valid() || !clip.accepts_property_value(property, k.value))
            || !valid_channel_modes(&keys)
            || base.is_some_and(|value| !clip.accepts_property_value(property, value)) {
            return Err("キーフレームまたは移動後の値が範囲外です。".into());
        }
        let keys = std::mem::replace(clip.keyframes_mut(property), keys);
        let auto = base.is_some() && clip.auto_fill(property);
        let base = base.map(|value| clip.replace_transform(property, value));
        let inverse = EditCommand::SetPropertyAnimation { clip_id, property, keys, base };
        Ok(if auto { EditCommand::RestoreAutoFill { edit: Box::new(inverse), ids: vec![clip_id] } } else { inverse })
    }

    pub(super) fn apply_keyframe_interpolation(
        &mut self,
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
        interpolation: InterpolationMode,
        end_value: Option<f32>,
    ) -> Result<EditCommand, String> {
        if !interpolation.valid() { return Err("補間の周期または制御点が範囲外です。".into()); }
        let clip = self.property_clip_mut(clip_id, property)?;
        clip.check_property(property)?;
        if end_value.is_some_and(|value| !clip.accepts_property_value(property, value)) {
            return Err("移動後の値が設定範囲を超えます。".into());
        }
        let keys = clip.keyframes_mut(property);
        check_bezier_edit(keys, frame, Some(interpolation))?;
        let index = keys.binary_search_by_key(&frame, |key| key.frame)
            .map_err(|_| format!("Keyframe at frame {frame} not found"))?;
        if matches!(interpolation, InterpolationMode::GlobalEasing(_))
            || matches!(keys[0].interpolation, InterpolationMode::GlobalEasing(_))
        {
            if keys.len() < 2 { return Err("補間イージングには始点と終点が必要です。".into()); }
            let old = keys.clone();
            if let Some(value) = end_value {
                keys.get_mut(index + 1).ok_or("次のキーフレームが必要です。")?.value = value;
            }
            for key in keys { key.interpolation = interpolation; }
            return Ok(EditCommand::SetPropertyAnimation { clip_id, property, keys: old, base: None });
        }
        let end_value = if let Some(value) = end_value {
            let next = keys.get_mut(index + 1).ok_or("次のキーフレームが必要です。")?;
            Some(std::mem::replace(&mut next.value, value))
        } else { None };
        let old = std::mem::replace(&mut keys[index].interpolation, interpolation);
        Ok(EditCommand::SetKeyframeInterpolation { clip_id, property, frame, interpolation: old, end_value })
    }

    pub(super) fn apply_transform(
        &mut self,
        clip_id: Option<u64>,
        property: TransformProperty,
        value: f32,
    ) -> Result<EditCommand, String> {
        if !value.is_finite() {
            return Err("Transform value must be finite".into());
        }
        if !property.range().contains(&value) {
            return Err("Transform value is outside its supported range".into());
        }
        let old_value = if let Some(clip_id) = clip_id {
            let clip = self.property_clip_mut(clip_id, property)?;
            clip.check_property(property)?;
            if !clip.accepts_property_value(property, value) {
                return Err("Transform value is outside its supported range".into());
            }
            let auto = clip.auto_fill(property);
            let old = clip.replace_transform(property, value);
            if auto {
                let edit = EditCommand::SetTransform { clip_id: Some(clip_id), property, value: old };
                return Ok(EditCommand::RestoreAutoFill { edit: Box::new(edit), ids: vec![clip_id] });
            }
            old
        } else {
            let current = match property {
                TransformProperty::Scale => &mut self.scale,
                TransformProperty::PositionX => &mut self.position_x,
                TransformProperty::PositionY => &mut self.position_y,
                TransformProperty::PositionZ => return Err("Z position requires a clip".into()),
                TransformProperty::TextSize | TransformProperty::TextHeight | TransformProperty::TextSpacing
                | TransformProperty::TextWidth => return Err("テキストを選択してください。".into()),
                TransformProperty::Opacity => &mut self.opacity,
                TransformProperty::Rotation => &mut self.rotation,
                TransformProperty::StrokeThickness => return Err("輪郭線には図形が必要です。".into()),
                TransformProperty::ShapeWidth | TransformProperty::ShapeHeight => return Err("寸法には図形が必要です。".into()),
                TransformProperty::CenterAngle | TransformProperty::CenterAngleBase => return Err("扇形には図形が必要です。".into()),
                TransformProperty::SuperformulaM | TransformProperty::SuperformulaN => return Err("スーパー多角形には図形が必要です。".into()),
                TransformProperty::LineLengthRate | TransformProperty::LineDashOffset | TransformProperty::LineThickness =>
                    return Err("直線の図形が必要です。".into()),
                TransformProperty::ShapeRound | TransformProperty::Dent => return Err("角丸半径・へこみには図形が必要です。".into()),
                TransformProperty::MaskBlur => return Err("マスクのぼかしには部分フィルタが必要です。".into()),
                TransformProperty::Volume | TransformProperty::Pan | TransformProperty::Speed => return Err("音声または動画を選択してください。".into()),
                TransformProperty::TransitionAngle | TransformProperty::TransitionFadeStart
                | TransformProperty::TransitionSlices | TransformProperty::TransitionShift
                | TransformProperty::TransitionFov | TransformProperty::TransitionFit | TransformProperty::TransitionShadow
                | TransformProperty::TransitionRadius | TransformProperty::TransitionLines
                | TransformProperty::TransitionRandomness | TransformProperty::TransitionTolerance =>
                    return Err("シーン切り替えを選択してください。".into()),
            };
            let old = *current;
            *current = value;
            old
        };
        Ok(EditCommand::SetTransform {
            clip_id,
            property,
            value: old_value,
        })
    }

    pub(super) fn apply_transform_group(
        &mut self,
        property: TransformProperty,
        frame: u64,
        edits: Vec<(u64, PositionValue)>,
    ) -> Result<EditCommand, String> {
        let mut updates = HashMap::with_capacity(edits.len());
        for (id, edit) in edits {
            if updates.insert(id, edit).is_some() {
                return Err("Transform value is outside its supported range".into());
            }
        }
        if updates.is_empty() {
            return Err("Transform value is outside its supported range".into());
        }
        let mut found = 0;
        for clip in self.tracks.iter().flat_map(|track| &track.clips) {
            if let Some(edit) = updates.get(&clip.id) {
                clip.check_property(property)?;
                if let PositionValue::Animated(key) = edit {
                    check_bezier_edit(clip.keyframes(property), frame, key.map(|k| k.interpolation))?;
                }
                let valid = match edit {
                    PositionValue::Static(v) => clip.accepts_property_value(property, *v),
                    PositionValue::Animated(Some(k)) => k.frame == frame && k.interpolation.valid()
                        && clip.accepts_property_value(property, k.value),
                    PositionValue::Animated(None) => true,
                };
                if !valid { return Err("Transform value is outside its supported range".into()); }
                if clip.preview_locked || clip.transition.is_some() {
                    return Err("Transform target is missing, locked, or transitioning".into());
                }
                found += 1;
            }
        }
        if found != updates.len() {
            return Err("Transform target is missing, locked, or transitioning".into());
        }

        let mut inverse = Vec::with_capacity(updates.len());
        let mut auto = Vec::new();
        for clip in self.tracks.iter_mut().flat_map(|track| &mut track.clips) {
            let Some(edit) = updates.remove(&clip.id) else { continue };
            if matches!(edit, PositionValue::Static(_)) && clip.auto_fill(property) { auto.push(clip.id); }
            let previous = match edit {
                PositionValue::Static(value) => PositionValue::Static(clip.replace_transform(property, value)),
                PositionValue::Animated(key) => {
                    let keys = clip.keyframes_mut(property);
                    let index = keys.binary_search_by_key(&frame, |key| key.frame);
                    let old = index.ok().map(|index| keys[index]);
                    match (index, key) {
                        (Ok(index), Some(key)) => keys[index] = key,
                        (Ok(index), None) => { keys.remove(index); }
                        (Err(index), Some(key)) => keys.insert(index, key),
                        (Err(_), None) => {}
                    }
                    PositionValue::Animated(old)
                }
            };
            inverse.push((clip.id, previous));
        }
        inverse.reverse();
        let inverse = EditCommand::SetTransformGroup { property, frame, edits: inverse };
        Ok(if auto.is_empty() { inverse } else { EditCommand::RestoreAutoFill { edit: Box::new(inverse), ids: auto } })
    }
}
