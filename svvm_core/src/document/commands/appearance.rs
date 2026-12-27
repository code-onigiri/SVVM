use super::*;
use super::validation::valid_layer_item;

type Position = (usize, usize);

pub(super) enum FieldPositions {
    Single(u64, Option<Position>),
    Many(HashMap<u64, Option<Position>>),
}

impl FieldPositions {
    pub(super) fn get(&self, id: u64) -> Option<Position> {
        match self {
            Self::Single(key, pos) => (id == *key).then_some(*pos).flatten(),
            Self::Many(map) => map.get(&id).copied().flatten(),
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Single(..) => 1,
            Self::Many(map) => map.len(),
        }
    }
}

impl Project {
    // Field edits never reorder tracks. Resolve only the requested IDs, with
    // no allocation for a single target, even when editing it repeatedly.
    pub(super) fn field_positions(&self, ids: impl Iterator<Item = u64> + Clone) -> FieldPositions {
        let mut clips = self.tracks.iter().enumerate().flat_map(|(layer, track)| {
            track.clips.iter().enumerate().map(move |(index, clip)| (clip.id, (layer, index)))
        });
        let mut probe = ids.clone();
        if let Some(id) = probe.next() && probe.all(|other| id == other) {
            return FieldPositions::Single(id, clips.find(|(key, _)| *key == id).map(|(_, pos)| pos));
        }
        let mut targets: HashMap<_, _> = ids.map(|id| (id, None)).collect();
        let mut remaining = targets.len();
        if remaining > 0 {
            for (id, position) in clips {
                if let Some(slot) = targets.get_mut(&id) && slot.is_none() {
                    *slot = Some(position);
                    remaining -= 1;
                    if remaining == 0 { break; }
                }
            }
        }
        FieldPositions::Many(targets)
    }

    pub(super) fn swap_styles(&mut self, edits: &mut [EditCommand]) -> Result<(), String> {
        use EditCommand::{SetTextStyle, SetVoiceFace};
        let id = |edit: &EditCommand| match edit {
            SetTextStyle { clip_id, .. } | SetVoiceFace { clip_id, .. } => *clip_id,
            _ => unreachable!(),
        };
        let positions = self.field_positions(edits.iter().map(id));
        // Validation depends only on clip kind and voice presence, neither of
        // which these edits change. Swapping in order also handles repeated IDs.
        for edit in edits.iter() {
            let clip_id = id(edit);
            let clip = positions.get(clip_id).map(|(layer, i)| &self.tracks[layer].clips[i]);
            match edit {
                SetTextStyle { style, .. } => {
                    if style.as_ref().is_some_and(|style| !style.validate()) {
                        return Err("Invalid text style".into());
                    }
                    let clip = clip.ok_or_else(|| format!("Clip {clip_id} not found"))?;
                    if !matches!(clip.kind, ClipKind::Text) {
                        return Err("Text style can only be set on text clips".into());
                    }
                }
                SetVoiceFace { face, .. } => {
                    if clip.is_none_or(|clip| clip.voice.is_none()) {
                        return Err(format!("Voice {clip_id} not found"));
                    }
                    if face.as_deref().is_some_and(|face| !face.valid()) {
                        return Err(format!("Invalid voice face for clip {clip_id}"));
                    }
                }
                _ => unreachable!(),
            }
        }
        for edit in edits {
            let (layer, i) = positions.get(id(edit)).expect("prevalidated clip");
            let clip = &mut self.tracks[layer].clips[i];
            match edit {
                SetTextStyle { style, .. } => std::mem::swap(&mut clip.text_style, style),
                SetVoiceFace { face, .. } => std::mem::swap(&mut clip.voice_face, face),
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    pub(super) fn apply_clip_item_color(&mut self, clip_id: u64, color: Option<u32>) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        let previous = std::mem::replace(&mut clip.item_color, color);
        Ok(EditCommand::SetClipItemColor { clip_id, color: previous })
    }

    pub(super) fn apply_clip_always_on_top(
        &mut self,
        clip_id: u64,
        always_on_top: bool,
    ) -> Result<EditCommand, String> {
        let clip = self.drawable_mut(clip_id)?;
        if always_on_top && matches!(clip.kind, ClipKind::Audio) {
            return Err("Audio clips cannot be always on top".into());
        }
        Ok(EditCommand::SetClipAlwaysOnTop {
            clip_id,
            always_on_top: std::mem::replace(&mut clip.always_on_top, always_on_top),
        })
    }

    pub(super) fn apply_clip_depth(&mut self, clip_id: u64, depth: ClipDepth) -> Result<EditCommand, String> {
        if !depth.validate() {
            return Err("Clip depth must be between -100000 and 100000".into());
        }
        let clip = self.drawable_mut(clip_id)?;
        Ok(EditCommand::SetClipDepth { clip_id, depth: std::mem::replace(&mut clip.depth, depth) })
    }

    pub(super) fn apply_clip_blend(&mut self, clip_id: u64, blend: crate::blend::Blend) -> Result<EditCommand, String> {
        let clip = self.drawable_mut(clip_id)?;
        if matches!(clip.kind, ClipKind::Audio) {
            return Err("Audio clips cannot be blended".into());
        }
        Ok(EditCommand::SetClipBlend { clip_id, blend: std::mem::replace(&mut clip.blend, blend) })
    }

    pub(super) fn apply_clip_flip_horizontal(
        &mut self,
        clip_id: u64,
        flip_horizontal: bool,
    ) -> Result<EditCommand, String> {
        let clip = self.drawable_mut(clip_id)?;
        if flip_horizontal && matches!(clip.kind, ClipKind::Audio) {
            return Err("Audio clips cannot be flipped".into());
        }
        Ok(EditCommand::SetClipFlipHorizontal {
            clip_id,
            flip_horizontal: std::mem::replace(&mut clip.flip_horizontal, flip_horizontal),
        })
    }

    pub(super) fn apply_clip_clipping(&mut self, clip_id: u64, clipping: bool) -> Result<EditCommand, String> {
        let clip = self.drawable_mut(clip_id)?;
        Ok(EditCommand::SetClipClipping {
            clip_id,
            clipping: std::mem::replace(&mut clip.clipping, clipping),
        })
    }

    pub(super) fn apply_spectrum_source(
        &mut self,
        clip_id: u64,
        source: Option<String>,
    ) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !clip.shape.is_some_and(|s| s.kind == ShapeKind::AudioSpectrum) {
            return Err("音声波形の図形を選択してください。".into());
        }
        Ok(EditCommand::SetSpectrumSource { clip_id, source: std::mem::replace(&mut clip.source, source) })
    }

    pub(super) fn apply_line_path(&mut self, clip_id: u64, path: Option<Box<LinePath>>) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !clip.supports_line() || path.as_ref().is_some_and(|p| !p.validate()) {
            return Err("線の操作点が無効です。".into());
        }
        Ok(EditCommand::SetLinePath { clip_id, path: std::mem::replace(&mut clip.line_path, path) })
    }

    pub(super) fn apply_clip_shape(&mut self, clip_id: u64, shape: Shape) -> Result<EditCommand, String> {
        if !shape.validate() {
            return Err("Invalid shape dimensions or corner radius".into());
        }
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        clip.check_shape_animation(Some(shape.kind))?;
        if clip.source.is_some() && shape.kind != ShapeKind::AudioSpectrum {
            return Err("音声波形の音源を解除してください。".into());
        }
        let current = clip.shape.as_mut().ok_or_else(|| format!("Clip {clip_id} is not a shape"))?;
        Ok(EditCommand::SetClipShape { clip_id, shape: std::mem::replace(current, shape) })
    }

    pub(super) fn apply_layer_item(&mut self, clip_id: u64, item: LayerItem) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if !valid_layer_item(&item) {
            return Err(format!("Invalid layer item for clip {clip_id}"));
        }
        if !clip.mask_blur_keyframes.is_empty() && !matches!(item, LayerItem::Effect { .. }) {
            return Err("部分フィルタのぼかしのアニメーションを解除してください。".into());
        }
        clip.check_shape_animation(match &item {
            LayerItem::Effect { mask, .. } => Some(mask.kind),
            _ => None,
        })?;
        let current = clip.layer_item.as_mut().ok_or_else(|| format!("Clip {clip_id} has no layer item"))?;
        Ok(EditCommand::SetLayerItem { clip_id, item: std::mem::replace(current, item) })
    }

    pub(super) fn apply_clip_hidden(&mut self, clip_id: u64, hidden: bool) -> Result<EditCommand, String> {
        let clip = self
            .tracks
            .iter_mut()
            .flat_map(|track| track.clips.iter_mut())
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        Ok(EditCommand::SetClipHidden {
            clip_id,
            hidden: std::mem::replace(&mut clip.hidden, hidden),
        })
    }

    pub(super) fn apply_portrait(
        &mut self,
        clip_id: u64,
        portrait: Option<PortraitClip>,
    ) -> Result<EditCommand, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        if portrait.as_ref().is_some_and(|p| !clip.accepts_portrait(p)) {
            return Err("立ち絵には画像とキャラクターが必要です".into());
        }
        Ok(EditCommand::SetPortrait {
            clip_id, portrait: std::mem::replace(&mut clip.portrait, portrait),
        })
    }

    pub(super) fn apply_clip_remark(&mut self, clip_id: u64, remark: String) -> Result<EditCommand, String> {
        let clip = self
            .tracks
            .iter_mut()
            .flat_map(|track| track.clips.iter_mut())
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        Ok(EditCommand::SetClipRemark {
            clip_id,
            remark: std::mem::replace(&mut clip.remark, remark),
        })
    }

    pub(super) fn apply_replace_item_fields(
        &mut self,
        changes: Vec<(u64, ItemReplacement)>,
    ) -> Result<EditCommand, String> {
        use ItemReplacement::*;
        let positions = self.field_positions(changes.iter().map(|&(id, _)| id));
        for (id, change) in &changes {
            let (layer, index) = positions.get(*id).ok_or("置換対象のアイテムが見つかりません。")?;
            let clip = &self.tracks[layer].clips[index];
            let valid = match change {
                PortraitCharacter(character) => !clip.preview_locked
                    && !character.trim().is_empty()
                    && clip.portrait.as_ref().is_some_and(|portrait|
                        clip.accepts_portrait(&PortraitClip {
                            character: character.clone(),
                            role: portrait.role,
                            hide_when_no_speech: portrait.hide_when_no_speech,
                        })),
                Text(_) => clip.is_caption(),
                RichText(text, ranges, _) => clip.is_caption() && valid_decorations(text, ranges),
                RestoreCaption(text, ranges, _, style) => clip.is_caption() && valid_decorations(text, ranges)
                    && style.as_ref().is_none_or(TextStyle::validate),
                Timer(timer) => clip.timer.is_some() && timer.valid(),
                Remark(_) => true,
                PluginEffect(effect) => effect.as_ref().is_none_or(|e| e.valid_for(clip)),
                Shape(shape) => clip.shape.is_some() && (clip.source.is_none() || shape.kind == ShapeKind::AudioSpectrum)
                    && shape.validate() && clip.check_shape_animation(Some(shape.kind)).is_ok(),
                CaptionStyle(style) => matches!(clip.kind, ClipKind::Text) && style.as_ref().is_none_or(TextStyle::validate),
                CaptionReview(_) => clip.is_caption(),
                ImageDisplay { fade, depth, .. } => matches!(clip.kind, ClipKind::Image) && !clip.preview_locked
                    && fade.validate() && depth.validate(),
                ImagePlacement { x, y, scale } => clip.static_image() && !clip.preview_locked
                    && TransformProperty::PositionX.range().contains(x)
                    && TransformProperty::PositionY.range().contains(y)
                    && TransformProperty::Scale.range().contains(scale),
                Source(_) => !matches!(clip.kind, ClipKind::Text) && clip.source.is_some(),
                FaceSource(path) => !path.trim().is_empty() && clip.voice_face.as_ref().is_some_and(|f| f.source.is_some()),
                TransitionRuleFile(path) => !path.trim().is_empty()
                    && matches!(clip.transition_style, TransitionStyle::RuleImage { .. })
                    && clip.transition_rule_file.is_some(),
                Effect(index, effect) => effect.validate()
                    && clip.all_effects().nth(*index).is_some_and(|old| old.is_audio() == effect.is_audio())
                    && (effect.is_audio() || effect.supports_visual_kind(
                        if clip.voice_face.is_some() && *index >= clip.effects.len() { ClipKind::Image } else { clip.kind })),
            };
            if !valid {
                return Err("置換対象のアイテムまたは設定が無効です。".into());
            }
        }
        let mut changes = changes.into_iter().map(|(id, change)| {
            let (layer, index) = positions.get(id).expect("prevalidated clip");
            let clip = &mut self.tracks[layer].clips[index];
            (id, match change {
                PortraitCharacter(character) => PortraitCharacter(std::mem::replace(
                    &mut clip.portrait.as_mut().unwrap().character, character)),
                Text(text) => {
                    let ranges = remap_decorations(&clip.name, &text, &clip.decorations);
                    let style = crate::caption_layout::refit_dialogue(clip, &text, self.width, self.height);
                    RestoreCaption(std::mem::replace(&mut clip.name, text),
                        std::mem::replace(&mut clip.decorations, ranges), clip.hidden, style)
                }
                RichText(text, ranges, hidden) => {
                    let style = crate::caption_layout::refit_dialogue(clip, &text, self.width, self.height);
                    RestoreCaption(std::mem::replace(&mut clip.name, text),
                        std::mem::replace(&mut clip.decorations, ranges),
                        std::mem::replace(&mut clip.hidden, hidden), style)
                }
                RestoreCaption(text, ranges, hidden, style) => RestoreCaption(
                    std::mem::replace(&mut clip.name, text),
                    std::mem::replace(&mut clip.decorations, ranges),
                    std::mem::replace(&mut clip.hidden, hidden),
                    style.and_then(|style| clip.text_style.replace(style)),
                ),
                Remark(remark) => Remark(std::mem::replace(&mut clip.remark, remark)),
                PluginEffect(effect) => PluginEffect(std::mem::replace(&mut clip.plugin_effect, effect)),
                Shape(shape) => Shape(clip.shape.replace(shape).unwrap()),
                CaptionStyle(style) => CaptionStyle(std::mem::replace(&mut clip.text_style, style)),
                CaptionReview(review) => CaptionReview(std::mem::replace(&mut clip.review, review)),
                Timer(timer) => Timer(clip.timer.replace(timer).unwrap()),
                ImageDisplay { hidden, flip_horizontal, clipping, always_on_top, fade, depth, blend } => ImageDisplay {
                    depth: std::mem::replace(&mut clip.depth, depth),
                    blend: std::mem::replace(&mut clip.blend, blend),
                    fade: std::mem::replace(&mut clip.fade, fade),
                    hidden: std::mem::replace(&mut clip.hidden, hidden),
                    flip_horizontal: std::mem::replace(&mut clip.flip_horizontal, flip_horizontal),
                    clipping: std::mem::replace(&mut clip.clipping, clipping),
                    always_on_top: std::mem::replace(&mut clip.always_on_top, always_on_top),
                },
                ImagePlacement { x, y, scale } => ImagePlacement {
                    x: std::mem::replace(&mut clip.position_x, x),
                    y: std::mem::replace(&mut clip.position_y, y),
                    scale: std::mem::replace(&mut clip.scale, scale),
                },
                Source(path) => Source(clip.source.replace(path).expect("validated media source")),
                FaceSource(path) => FaceSource(clip.voice_face.as_mut().unwrap().source.replace(path).expect("validated face source")),
                TransitionRuleFile(path) => TransitionRuleFile(
                    clip.transition_rule_file.replace(path).expect("validated transition rule file")),
                Effect(index, effect) =>
                    Effect(index, std::mem::replace(clip.all_effects_mut().nth(index).expect("validated effect slot"), effect)),
            })
        }).collect::<Vec<_>>();
        changes.reverse();
        Ok(EditCommand::ReplaceItemFields { changes })
    }
}
