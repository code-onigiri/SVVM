use crate::{document::{ClipKind, ItemReplacement, Project, Shape, TransitionSide}, effect_editor, shape_editor, relink};
use regex::{Regex, RegexBuilder};
use std::path::Path;

pub(crate) mod voice;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Text,
    Remark,
    Dialogue,
    Pronunciation,
    Character,
    Source,
    Shape,
    VisualEffect,
    AudioEffect,
}

impl Field {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Text => "テキスト",
            Self::Remark => "備考",
            Self::Dialogue => "セリフ",
            Self::Pronunciation => "発音",
            Self::Character => "キャラクター",
            Self::Source => "素材パス",
            Self::Shape => "図形の名前",
            Self::VisualEffect => "映像エフェクトの名前",
            Self::AudioEffect => "音声エフェクトの名前",
        }
    }
}

#[derive(Clone, Debug)]
enum Location { Value, FaceSource, RuleSource, Shape(Shape), Effect {
    index: usize, side: Option<TransitionSide>, slot: usize, face: bool, enabled: bool, remark: String,
} }

#[derive(Clone, Debug)]
pub(crate) struct Match {
    pub(crate) clip_id: u64,
    pub(crate) frame: u64,
    pub(crate) field: Field,
    pub(crate) value: String,
    location: Location,
}

impl Match {
    pub(crate) fn is_face(&self) -> bool {
        matches!(self.location, Location::FaceSource | Location::Effect { face: true, .. })
    }

    pub(crate) fn is_rule_source(&self) -> bool {
        matches!(self.location, Location::RuleSource)
    }

    pub(crate) fn effect_slot(&self) -> Option<(Option<TransitionSide>, usize)> {
        match self.location {
            Location::Effect { side, slot, .. } => Some((side, slot + 1)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Query {
    regex: Regex,
    expand_captures: bool,
}

impl Query {
    pub(crate) fn new(pattern: &str, regex: bool, case_sensitive: bool) -> Result<Self, String> {
        if pattern.is_empty() {
            return Err("検索語を入力してください。".into());
        }
        let escaped;
        let pattern = if regex { pattern } else { escaped = regex::escape(pattern); &escaped };
        let compiled = RegexBuilder::new(pattern)
            .case_insensitive(!case_sensitive)
            .dot_matches_new_line(true)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self { regex: compiled, expand_captures: regex })
    }

    pub(crate) fn find(&self, project: &Project, fields: &[Field]) -> Vec<Match> {
        let mut hits = Vec::new();
        for clip in project.tracks.iter().flat_map(|track| &track.clips) {
            for &field in fields {
                let mut add = |value: &str, location: &dyn Fn() -> Location| {
                    if value.is_empty() || !self.regex.is_match(value) { return; }
                    hits.push(Match {
                        clip_id: clip.id,
                        frame: clip.start_frame,
                        field,
                        value: value.to_owned(),
                        location: location(),
                    });
                };
                let value = match field {
                    Field::Text => clip.is_caption().then_some(clip.name.as_str()),
                    Field::Remark => Some(clip.remark.as_str()),
                    Field::Dialogue => clip.voice.as_ref().map(|voice| voice.text.as_str()),
                    Field::Pronunciation => clip.voice.as_ref().map(|voice| voice.spoken_text.as_str()),
                    Field::Character => clip.voice.as_ref().map(|voice| voice.character.as_str())
                        .or_else(|| clip.portrait.as_ref().map(|portrait| portrait.character.as_str())),
                    Field::Source => {
                        if let Some(path) = clip.voice_face.as_ref().and_then(|face| face.source.as_deref()) {
                            add(path, &|| Location::FaceSource);
                        }
                        if let Some(path) = clip.transition_rule_file.as_deref() {
                            add(path, &|| Location::RuleSource);
                        }
                        if matches!(clip.kind, ClipKind::Text) { None } else { clip.source.as_deref() }
                    }
                    Field::Shape => {
                        if let Some(shape) = clip.shape {
                            add(shape_editor::kind_label(shape.kind), &|| Location::Shape(shape));
                        }
                        None
                    }
                    Field::VisualEffect | Field::AudioEffect => {
                        for (index, effect) in clip.all_effects().enumerate() {
                            if effect.is_audio() != (field == Field::AudioEffect) { continue; }
                            add(effect_editor::label(effect), &|| {
                                let face = clip.voice_face.is_some() && index >= clip.effects.len();
                                let (side, slot) = if face {
                                    (None, index - clip.effects.len())
                                } else if clip.transition.is_none() {
                                    (None, index)
                                } else if index < clip.transition_before_effects.len() {
                                    (Some(TransitionSide::Before), index)
                                } else {
                                    (Some(TransitionSide::After), index - clip.transition_before_effects.len())
                                };
                                Location::Effect { index, side, slot, face, enabled: effect.enabled(), remark: effect.remark().to_owned() }
                            });
                        }
                        None
                    }
                };
                if let Some(value) = value { add(value, &|| Location::Value); }
            }
        }
        hits.sort_by_key(|hit| hit.frame);
        hits
    }

    fn replacement(&self, hit: &Match, to: &str) -> Option<String> {
        let replaced = if self.expand_captures {
            self.regex.replace_all(&hit.value, to)
        } else {
            self.regex.replace_all(&hit.value, regex::NoExpand(to))
        };
        (replaced != hit.value).then(|| replaced.into_owned())
    }

    pub(crate) fn source_replacement(&self, hit: &Match, to: &str, project: &Project) -> Result<Option<(u64, ItemReplacement)>, String> {
        if hit.field != Field::Source { return Ok(None) }
        let Some(path) = self.replacement(hit, to) else { return Ok(None) };
        let clip = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.id == hit.clip_id && (if hit.is_rule_source() {
                clip.transition_rule_file.as_deref()
            } else if hit.is_face() {
                clip.voice_face.as_ref().and_then(|face| face.source.as_deref())
            } else { clip.source.as_deref() }) == Some(hit.value.as_str()))
            .ok_or_else(|| format!("Media source match for clip {} is stale", hit.clip_id))?;
        if hit.is_rule_source() {
            let asset = relink::Asset::for_transition_rule(clip)
                .ok_or_else(|| format!("Clip {} has no transition rule file", clip.id))?;
            let (_, _, source) = asset.prepare(Path::new(&path))?.pop().unwrap();
            return Ok(Some((clip.id, ItemReplacement::TransitionRuleFile(source))));
        }
        if hit.is_face() {
            return Ok(Some((clip.id, ItemReplacement::FaceSource(crate::portrait::read(Path::new(&path))?))));
        }
        if matches!(clip.kind, ClipKind::Text) {
            return Err(format!("Clip {} is not a sourced media clip", clip.id));
        }
        let asset = relink::Asset::for_active_clip(clip)
            .ok_or_else(|| format!("Clip {} has no media source", clip.id))?;
        let (_, _, source) = asset.prepare(Path::new(&path))?.pop().unwrap();
        Ok(Some((clip.id, ItemReplacement::Source(source))))
    }

    pub(crate) fn replacement_edit(&self, hit: &Match, to: &str) -> Result<Option<(u64, ItemReplacement)>, String> {
        let Some(value) = self.replacement(hit, to) else { return Ok(None) };
        let change = match &hit.location {
            Location::FaceSource => return Err("表情画像の置換には素材の確認が必要です。".into()),
            Location::RuleSource => return Err("トランジションルールの置換には素材の確認が必要です。".into()),
            Location::Value => return Ok(Some((hit.clip_id, match hit.field {
                Field::Text => ItemReplacement::Text(value),
                Field::Remark => ItemReplacement::Remark(value),
                _ => return Err("セリフや話者を変更するには音声の再生成が必要です。".into()),
            }))),
            Location::Shape(shape) => shape_editor::shape_named(&value, *shape).map(ItemReplacement::Shape),
            Location::Effect { index, enabled, remark, .. } => effect_editor::effect_named(&value, hit.field == Field::AudioEffect)
                .map(|effect| ItemReplacement::Effect(*index, effect.with_options(*enabled, remark.clone()))),
        };
        let change = change.ok_or_else(|| format!("{}「{}」は置換先として選べません。", hit.field.label(), value))?;
        Ok(Some((hit.clip_id, change)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, Track, TrackKind};

    fn clip(id: u64, name: &str, frame: u64) -> Clip {
        crate::document::clip(id, name, frame, 1, ClipKind::Text)
    }

    fn project(tracks: Vec<Track>) -> Project {
        Project {
            schema_version: 1, title: String::new(), width: 1, height: 1,
            camera: None,
            frame_rate_num: 30, frame_rate_den: 1, scale: 100.0, rotation: 0.0,
            audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
            position_x: 0.0, position_y: 0.0, opacity: 100.0,
            background_argb: 0xff000000, pronunciation: Default::default(),
            voice_characters: Default::default(), tracks, additional_scenes: vec![],
            current_frame: 0, grid: None,
            selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
            collapsed_groups: Vec::new(),
        }
    }

    fn track(clips: Vec<Clip>) -> Track {
        Track { id: 1, name: String::new(), kind: TrackKind::Text, visible: true, muted: false,
            audio: Default::default(),
            color_argb: 0x00ffffff, volume: 100.0, clips }
    }

    #[test]
    fn unicode_case_insensitive_and_literal_replacement() {
        let project = project(vec![track(vec![clip(1, "Äpfel", 0), clip(2, "price ($5).", 1)])]);
        let query = Query::new("äPFEL", false, false).unwrap();
        assert_eq!(query.find(&project, &[Field::Text])[0].clip_id, 1);
        let query = Query::new("($5).", false, false).unwrap();
        let hits = query.find(&project, &[Field::Text]);
        assert_eq!(hits.len(), 1);
        assert_eq!(query.replacement(&hits[0], "$5"), Some("price $5".into()));
    }

    #[test]
    fn character_search_finds_independent_portraits_and_expressions() {
        use crate::document::{PortraitClip, PortraitRole};
        let clips = [PortraitRole::Base, PortraitRole::Expression].into_iter().enumerate().map(|(i, role)| {
            let mut item = crate::document::clip(1 + i as u64, "口", i as u64, 1, ClipKind::Image);
            item.source = Some("face.png".into());
            item.portrait = Some(PortraitClip { character: "ずんだもん".into(), role, hide_when_no_speech: false });
            item
        }).collect();
        let hits = Query::new("ずんだ", false, false).unwrap().find(&project(vec![track(clips)]), &[Field::Character]);
        assert_eq!(hits.iter().map(|hit| hit.clip_id).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn regex_captures_and_read_only_fields() {
        let project = project(vec![track(vec![clip(1, "item\n42", 0)])]);
        let query = Query::new(r"(item).(\d+)", true, true).unwrap();
        let hit = query.find(&project, &[Field::Text]).remove(0);
        assert_eq!(query.replacement(&hit, "$2:$1"), Some("42:item".into()));
        let source = Match { field: Field::Source, ..hit.clone() };
        assert_eq!(query.replacement(&source, "changed"), Some("changed".into()));
        assert_eq!(query.replacement(&hit, "item\n42"), None);
        assert!(Query::new("", false, false).is_err());
        assert!(Query::new("[", true, false).is_err());
    }

    #[test]
    fn source_search_replaces_only_matching_media_paths_and_validates_targets() {
        let mut matching = clip(1, "matching", 0);
        matching.kind = ClipKind::Video;
        matching.source = Some("/tmp/old-video.mp4".into());
        let mut unrelated = clip(2, "unrelated", 1);
        unrelated.kind = ClipKind::Video;
        unrelated.source = Some("/tmp/other-video.mp4".into());
        let mut timeline = project(vec![track(vec![matching, unrelated])]);
        timeline.tracks[0].clips[0].transition_rule_file = Some("/tmp/old-rule.png".into());
        let query = Query::new("/old-video", false, true).unwrap();
        let hits = query.find(&timeline, &[Field::Source]);
        assert_eq!(hits.iter().map(|hit| hit.clip_id).collect::<Vec<_>>(), [1]);
        assert_eq!(query.replacement(&hits[0], "/new-video"), Some("/tmp/new-video.mp4".into()));
        let rules = Query::new("old-rule", false, true).unwrap().find(&timeline, &[Field::Source]);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].is_rule_source());
        assert_eq!(rules[0].value, "/tmp/old-rule.png");
        assert!(query.source_replacement(&hits[0], "/missing.mp4", &timeline).is_err());

        let mut stale = project(vec![track(vec![clip(1, "not media", 0)])]);
        stale.tracks[0].clips[0].source = Some("/tmp/old-video.mp4".into());
        assert!(query.source_replacement(&hits[0], "/new-video.mp4", &stale).is_err());
    }

    #[test]
    fn voice_face_hits_are_distinct_and_replace_together_without_changing_audio() {
        use crate::document::{ClipEffect, EditCommand, History, VoiceFace, VoiceLine};
        let mut voice = crate::document::clip(1, "声", 0, 30, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), text: "声".into(), spoken_text: "声".into(), speaker: 3,
        custom_style: false, custom_reading: false, timed_duration: None, tuning: None, custom_tuning: Default::default(), pronounce: None });
        voice.source = Some("line.wav".into());
        voice.voice_face = Some(Box::new(VoiceFace {
            source: Some("line.png".into()), effects: vec![ClipEffect::Grayscale.with_options(false, "顔".into())],
        }));
        let mut timeline = project(vec![track(vec![voice])]);
        let query = Query::new("白黒", false, true).unwrap();
        let hit = query.find(&timeline, &[Field::VisualEffect]).remove(0);
        assert!(hit.is_face());
        assert_eq!(hit.effect_slot(), Some((None, 1)));
        timeline.tracks[0].clips[0].effects.push(ClipEffect::Gain { db: 2. });
        let hit = query.find(&timeline, &[Field::VisualEffect]).remove(0);
        assert_eq!(hit.effect_slot(), Some((None, 1)));
        let paths = Query::new("line", false, true).unwrap().find(&timeline, &[Field::Source]);
        assert_eq!(paths.iter().map(|hit| (hit.value.as_str(), hit.is_face())).collect::<Vec<_>>(),
            [("line.png", true), ("line.wav", false)]);
        let mut history = History::default();
        history.execute(&mut timeline, EditCommand::ReplaceItemFields { changes: vec![
            query.replacement_edit(&hit, "反転").unwrap().unwrap(),
            (1, ItemReplacement::FaceSource("new.png".into())),
        ] }).unwrap();
        let audio = &timeline.tracks[0].clips[0];
        assert_eq!(audio.effects, [ClipEffect::Gain { db: 2. }]);
        assert_eq!(audio.source.as_deref(), Some("line.wav"));
        let face = audio.voice_face.as_ref().unwrap();
        assert_eq!(face.effects, [ClipEffect::Invert.with_options(false, "顔".into())]);
        assert_eq!(face.source.as_deref(), Some("new.png"));
        history.undo(&mut timeline).unwrap();
        let face = timeline.tracks[0].clips[0].voice_face.as_ref().unwrap();
        assert_eq!(face.source.as_deref(), Some("line.png"));
        assert_eq!(face.effects, [ClipEffect::Grayscale.with_options(false, "顔".into())]);
    }

    #[test]
    fn results_are_ordered_by_frame_then_layer_and_clip_order() {
        let project = project(vec![
            track(vec![clip(1, "x", 4), clip(2, "x", 2)]),
            track(vec![clip(3, "x", 2), clip(4, "x", 4)]),
        ]);
        let hits = Query::new("x", false, true).unwrap().find(&project, &[Field::Text]);
        assert_eq!(hits.iter().map(|hit| hit.clip_id).collect::<Vec<_>>(), [2, 3, 1, 4]);
    }

    #[test]
    fn mosaic_and_round_corner_are_searchable_and_replaceable_by_name() {
        use crate::document::ClipEffect;
        let mut image = clip(1, "label", 0);
        image.kind = ClipKind::Image;
        image.effects = vec![
            ClipEffect::Mosaic { size: 20.0, shape: Default::default() }.with_options(false, "モザイク備考".into()),
            ClipEffect::RoundCorner { radius: 20.0, blur: 5.0 },
        ];
        let project = project(vec![track(vec![image])]);
        let mosaic = Query::new("モザイク", false, true).unwrap();
        let round_corner = Query::new("角丸め", false, true).unwrap();
        let mosaic_hit = mosaic.find(&project, &[Field::VisualEffect]).remove(0);
        let corner_hit = round_corner.find(&project, &[Field::VisualEffect]).remove(0);
        assert_eq!(mosaic_hit.value, "モザイク");
        assert_eq!(corner_hit.value, "角丸め");
        let (_, replacement) = mosaic.replacement_edit(&mosaic_hit, "角丸め").unwrap().unwrap();
        let ItemReplacement::Effect(index, effect) = replacement else { panic!() };
        assert_eq!(index, 0);
        assert!(matches!(effect.configured(), ClipEffect::RoundCorner { radius: 10.0, blur: 1.0 }));
        assert!(!effect.enabled());
        assert_eq!(effect.remark(), "モザイク備考");

        let (_, replacement) = round_corner.replacement_edit(&corner_hit, "モザイク").unwrap().unwrap();
        let ItemReplacement::Effect(index, effect) = replacement else { panic!() };
        assert_eq!(index, 1);
        assert!(matches!(effect, ClipEffect::Mosaic { size: 10.0, .. }));
    }

    #[test]
    fn standard_effect_names_are_searchable_and_visual_replacements_keep_options() {
        use crate::document::ClipEffect;
        let mut clip = clip(1, "label", 0);
        clip.kind = ClipKind::Video;
        clip.effects = vec![
            ClipEffect::Monaural { ratio: 0.0 },
            ClipEffect::Delay { strength: 100.0, delay_ms: 20.0, feedback: 50.0 },
            ClipEffect::GaussianBlur { blur: 10.0, hard_border: false }.with_options(false, "blur note".into()),
            ClipEffect::ChromaKey { color_argb: 0xffff_ffff, tolerance: 10.0, feather: false, invert: false },
            ClipEffect::Monocolorization { color_argb: 0xffff_ffff, strength: 100.0, keep_brightness: true },
        ];
        let mut project = project(vec![track(vec![clip])]);
        for name in ["モノラル化", "ディレイ", "ぼかし（ガウス）", "クロマキー", "単色化"] {
            let hit = Query::new(name, false, true).unwrap()
                .find(&project, &[Field::VisualEffect, Field::AudioEffect]).into_iter()
                .find(|hit| hit.value == name).unwrap();
            assert_eq!(hit.clip_id, 1);
        }

        let gaussian = Query::new("ぼかし（ガウス）", false, true).unwrap()
            .find(&project, &[Field::VisualEffect]).remove(0);
        let (_, replacement) = Query::new("ぼかし（ガウス）", false, true).unwrap()
            .replacement_edit(&gaussian, "クロマキー").unwrap().unwrap();
        let ItemReplacement::Effect(2, effect) = replacement else { panic!() };
        assert!(matches!(effect.configured(), ClipEffect::ChromaKey { .. }));
        assert!(!effect.enabled());
        assert_eq!(effect.remark(), "blur note");

        let audio = Query::new("モノラル化", false, true).unwrap();
        assert!(audio.find(&project, &[Field::VisualEffect]).is_empty());
        let hit = audio.find(&project, &[Field::AudioEffect]).remove(0);
        assert!(audio.replacement_edit(&hit, "単色化").is_err());
        let changes = vec![audio.replacement_edit(&hit, "ディレイ").unwrap().unwrap()];
        let mut history = crate::document::History::default();
        history.execute(&mut project, crate::document::EditCommand::ReplaceItemFields { changes }).unwrap();
        assert!(matches!(project.tracks[0].clips[0].effects[0], ClipEffect::Delay { .. }));
        history.undo(&mut project).unwrap();
        assert!(matches!(project.tracks[0].clips[0].effects[0], ClipEffect::Monaural { .. }));
    }

    #[test]
    fn same_effect_on_either_side_of_a_fade_is_independently_replaceable() {
        use crate::document::{ClipEffect, EditCommand, History};
        use svvm_core::animation::InterpolationMode;
        let mut fade = clip(1, "fade", 0);
        fade.kind = ClipKind::Image;
        fade.transition = Some(InterpolationMode::Linear);
        fade.transition_before_effects = vec![ClipEffect::Grayscale];
        fade.transition_after_effects = vec![ClipEffect::Grayscale.with_options(false, "後".into())];
        let mut project = project(vec![track(vec![fade])]);
        let query = Query::new("白黒", false, true).unwrap();
        let hits = query.find(&project, &[Field::VisualEffect]);
        assert_eq!(hits[0].effect_slot(), Some((Some(TransitionSide::Before), 1)));
        assert_eq!(hits[1].effect_slot(), Some((Some(TransitionSide::After), 1)));
        let changes = vec![query.replacement_edit(&hits[1], "反転").unwrap().unwrap()];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::ReplaceItemFields { changes }).unwrap();
        let fade = &project.tracks[0].clips[0];
        assert_eq!(fade.transition_before_effects, [ClipEffect::Grayscale]);
        assert_eq!(fade.transition_after_effects, [ClipEffect::Invert.with_options(false, "後".into())]);
        history.undo(&mut project).unwrap();
        assert_eq!(query.find(&project, &[Field::VisualEffect]).len(), 2);
    }

    #[test]
    fn named_replacement_targets_each_visual_effect_slot_and_rejects_unknown_names() {
        use crate::document::{ClipEffect, EditCommand, History, ShapeKind};
        let mut image = clip(1, "label", 0);
        image.kind = ClipKind::Image;
        image.shape = Some(Shape { width: 250.0, round: 12.0, ..Default::default() });
        image.effects = vec![ClipEffect::Grayscale, ClipEffect::Blur { sigma: 3.0 }, ClipEffect::Grayscale.with_options(false, "メモ".into())];
        let mut project = project(vec![track(vec![image])]);
        let shapes = Query::new("四角形", false, true).unwrap();
        let effects = Query::new("白黒", false, true).unwrap();
        let shape_hit = shapes.find(&project, &[Field::Shape]).remove(0);
        let effect_hits = effects.find(&project, &[Field::VisualEffect]);
        assert_eq!(effect_hits.len(), 2);
        assert!(effects.replacement_edit(&effect_hits[0], "ゲイン").is_err());
        let mut changes = vec![shapes.replacement_edit(&shape_hit, "楕円").unwrap().unwrap()];
        changes.extend(effect_hits.iter().map(|hit| effects.replacement_edit(hit, "反転").unwrap().unwrap()));
        let mut history = History::default();
        history.execute(&mut project, EditCommand::ReplaceItemFields { changes }).unwrap();
        let updated = &project.tracks[0].clips[0];
        let shape = updated.shape.unwrap();
        assert_eq!((shape.kind, shape.width, shape.round), (ShapeKind::Ellipse, 250.0, 0.0));
        assert_eq!(updated.effects, [ClipEffect::Invert, ClipEffect::Blur { sigma: 3.0 }, ClipEffect::Invert.with_options(false, "メモ".into())]);
        history.undo(&mut project).unwrap();
        let reverted = &project.tracks[0].clips[0];
        assert_eq!(reverted.shape.unwrap().round, 12.0);
        assert_eq!(reverted.effects, [ClipEffect::Grayscale, ClipEffect::Blur { sigma: 3.0 }, ClipEffect::Grayscale.with_options(false, "メモ".into())]);
    }
}
