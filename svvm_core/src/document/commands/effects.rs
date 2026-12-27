use super::*;
use super::validation::{validate_effects, validate_transition_effects};

impl Project {
    pub(super) fn apply_clip_effects(&mut self, clip_id: u64, effects: Vec<ClipEffect>) -> Result<EditCommand, String> {
        let clip = self
            .tracks
            .iter_mut()
            .flat_map(|track| track.clips.iter_mut())
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        validate_effects(clip, &effects)?;
        Ok(EditCommand::SetClipEffects {
            clip_id,
            effects: std::mem::replace(&mut clip.effects, effects),
        })
    }

    pub(super) fn apply_transition_effects(
        &mut self,
        clip_id: u64,
        side: TransitionSide,
        effects: Vec<ClipEffect>,
    ) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id && clip.transition.is_some())
            .ok_or_else(|| format!("Transition {clip_id} not found"))?;
        validate_transition_effects(clip, &effects)?;
        let stack = clip.effect_stack_mut(side);
        Ok(EditCommand::SetTransitionEffects { clip_id, side, effects: std::mem::replace(stack, effects) })
    }

    pub(super) fn apply_clip_effects_many(
        &mut self,
        side: TransitionSide,
        mut changes: Vec<(u64, Vec<ClipEffect>)>,
    ) -> Result<EditCommand, String> {
        let positions = self.field_positions(changes.iter().map(|&(id, _)| id));
        if positions.len() != changes.len() || changes.iter().any(|(id, effects)| {
            let Some((layer, index)) = positions.get(*id) else { return true };
            let clip = &self.tracks[layer].clips[index];
            if clip.transition.is_some() {
                validate_transition_effects(clip, effects).is_err()
            } else {
                validate_effects(clip, effects).is_err()
            }
        }) {
            return Err("Invalid clip effect selection".into());
        }
        for (id, effects) in &mut changes {
            let (layer, index) = positions.get(*id).expect("prevalidated clip");
            let clip = &mut self.tracks[layer].clips[index];
            std::mem::swap(clip.effect_stack_mut(side), effects);
        }
        Ok(EditCommand::SetClipEffectsMany { side, changes })
    }

    pub(super) fn apply_clip_fade(&mut self, clip_id: u64, fade: ClipFade) -> Result<EditCommand, String> {
        if !fade.validate() {
            return Err("Invalid clip fade".into());
        }
        let clip = self.drawable_mut(clip_id)?;
        Ok(EditCommand::SetClipFade {
            clip_id,
            fade: std::mem::replace(&mut clip.fade, fade),
        })
    }

    pub(super) fn apply_clip_transition(
        &mut self,
        clip_id: u64,
        transition: InterpolationMode,
        style: TransitionStyle,
    ) -> Result<EditCommand, String> {
        if !transition.is_transition_easing() || !style.valid() {
            return Err("Invalid transition settings".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        let easing = clip.transition.as_mut().ok_or("Clip is not a transition")?;
        let old_transition = std::mem::replace(easing, transition);
        let old_style = std::mem::replace(&mut clip.transition_style, style);
        let mut inverse = vec![EditCommand::SetClipTransition {
            clip_id, transition: old_transition, style: old_style,
        }];
        if !matches!(style, TransitionStyle::RuleImage { .. }) && clip.transition_rule_file.is_some() {
            inverse.push(EditCommand::SetTransitionRuleFile {
                clip_id, file: clip.transition_rule_file.take(),
            });
        }
        for property in TransformProperty::ALL {
            if property.is_transition_property() && !clip.supports_property(property) && !clip.keyframes(property).is_empty() {
                inverse.push(EditCommand::SetTransitionKeyframes {
                    clip_id, property, keys: std::mem::take(clip.keyframes_mut(property)),
                });
            }
        }
        Ok(if inverse.len() == 1 { inverse.remove(0) } else { EditCommand::Batch(inverse) })
    }

    pub(super) fn apply_transition_rule_file(
        &mut self,
        clip_id: u64,
        file: Option<String>,
    ) -> Result<EditCommand, String> {
        if file.as_ref().is_some_and(|file| file.trim().is_empty()) {
            return Err("Invalid transition rule file".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !matches!(clip.transition_style, TransitionStyle::RuleImage { .. }) {
            return Err("ルール画像を選択してください。".into());
        }
        Ok(EditCommand::SetTransitionRuleFile {
            clip_id, file: std::mem::replace(&mut clip.transition_rule_file, file),
        })
    }

    pub(super) fn apply_transition_keyframes(
        &mut self,
        clip_id: u64,
        property: TransformProperty,
        keys: Vec<Keyframe>,
    ) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !property.is_transition_property() || !clip.supports_property(property)
            || keys.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
            || keys.iter().any(|key| !key.interpolation.valid() || !clip.accepts_property_value(property, key.value))
            || !valid_channel_modes(&keys) {
            return Err("Invalid transition keyframes".into());
        }
        Ok(EditCommand::SetTransitionKeyframes {
            clip_id, property, keys: std::mem::replace(clip.keyframes_mut(property), keys),
        })
    }
}
