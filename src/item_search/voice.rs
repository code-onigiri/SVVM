use super::{Field, Match, Query};
use crate::{document::{ItemReplacement, Project}, scenario::Retake};
use std::collections::BTreeMap;

pub(crate) struct Plan {
    pub(crate) changes: Vec<(u64, ItemReplacement)>,
    pub(crate) requests: Vec<(u64, Retake, String)>,
}

#[derive(Default)]
struct VoiceEdit {
    dialogue: Option<String>,
    reading: Option<String>,
    character: Option<String>,
    source_hit: bool,
}

pub(crate) fn plan(project: &Project, query: &Query, hits: &[Match], to: &str) -> Result<Plan, String> {
    let mut changes = Vec::new();
    let mut voices = BTreeMap::<u64, VoiceEdit>::new();

    let clips: std::collections::HashMap<_, _> = project.tracks.iter()
        .flat_map(|track| &track.clips).map(|clip| (clip.id, clip)).collect();
    for hit in hits {
        let clip = clips.get(&hit.clip_id)
            .ok_or_else(|| format!("Search match for clip {} is stale", hit.clip_id))?;

        if hit.field == Field::Character && clip.voice.is_none() {
            if let (Some(value), Some(_)) = (query.replacement(hit, to), clip.portrait.as_ref()) {
                changes.push((clip.id, ItemReplacement::PortraitCharacter(value)));
            }
            continue;
        }
        if clip.voice.is_none() || hit.is_face() || hit.is_rule_source() {
            if hit.field == Field::Source {
                if let Some(change) = query.source_replacement(hit, to, project)? { changes.push(change); }
            } else if let Some(change) = query.replacement_edit(hit, to)? {
                changes.push(change);
            }
            continue;
        }

        let line = clip.voice.as_ref().expect("voice was checked");
        let current = match hit.field {
            Field::Dialogue => Some(line.text.as_str()),
            Field::Pronunciation => Some(line.spoken_text.as_str()),
            Field::Character => Some(line.character.as_str()),
            Field::Source => clip.source.as_deref(),
            _ => None,
        };
        if current.is_some_and(|value| value != hit.value) {
            return Err(format!("Search match for clip {} is stale", clip.id));
        }

        let edit = voices.entry(clip.id).or_default();
        if hit.field == Field::Source {
            edit.source_hit |= query.replacement(hit, to).is_some();
            continue;
        }
        let Some(value) = query.replacement(hit, to) else { continue };
        match hit.field {
            Field::Dialogue => edit.dialogue = Some(value),
            Field::Pronunciation => edit.reading = Some(value),
            Field::Character => edit.character = Some(value),
            _ => {
                if let Some(change) = query.replacement_edit(hit, to)? { changes.push(change); }
            }
        }
    }

    let mut requests = Vec::new();
    for (id, edit) in voices {
        let voice_clip = clips[&id];
        let line = voice_clip.voice.as_ref().expect("voice hit was checked");
        let regenerates = edit.dialogue.is_some() || edit.reading.is_some() || edit.character.is_some();
        if edit.source_hit && regenerates {
            return Err(format!("Clip {id} cannot replace its audio source and regenerate voice together"));
        }
        if edit.source_hit {
            for hit in hits.iter().filter(|hit| hit.clip_id == id && hit.field == Field::Source && !hit.is_face()) {
                if let Some(change) = query.source_replacement(hit, to, project)? { changes.push(change); }
            }
        }
        if !regenerates { continue; }

        let character = edit.character.as_deref();
        let mut request = Retake::new(project, id, edit.reading.as_deref(), None, None, character)?;
        request.duration_lock = Some(true);
        let text = edit.dialogue.unwrap_or_else(|| line.text.clone());
        if text.trim().is_empty() { return Err("セリフは空にできません。".into()); }
        requests.push((id, request, text));
    }

    Ok(Plan { changes, requests })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, ClipKind, PortraitClip, PortraitRole, Track, VoiceLine, VoiceProfile};

    fn project(clips: Vec<Clip>) -> Project {
        Project {
            voice_characters: [("A".into(), VoiceProfile::Style(1))].into(),
            tracks: vec![Track { clips, ..Track::empty_layer(1) }],
            ..Project::sample()
        }
    }

    fn clips(caption: &str) -> Vec<Clip> {
        let mut voice = crate::document::clip(1, "音声", 0, 10, ClipKind::Audio);
        voice.group_id = Some(9);
        voice.source = Some("voice.wav".into());
        voice.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), text: "hello".into(), spoken_text: "hello".into(),
            custom_reading: true, timed_duration: None, custom_tuning: Default::default(), speaker: 1,
            custom_style: false, tuning: None, pronounce: None });
        let mut text = crate::document::clip(2, caption, 0, 10, ClipKind::Text);
        text.group_id = Some(9);
        vec![voice, text]
    }

    #[test]
    fn retake_locks_timing_and_does_not_request_an_unrelated_caption_edit() {
        let project = project(clips("manual caption"));
        let query = Query::new("hello", false, true).unwrap();
        let hits = query.find(&project, &[Field::Dialogue]);
        let plan = plan(&project, &query, &hits, "hi").unwrap();
        assert_eq!(plan.requests.len(), 1);
        assert_eq!(plan.requests[0].2, "hi");
        assert_eq!(plan.requests[0].1.duration_lock, Some(true));
        assert!(plan.changes.is_empty());
    }

    #[test]
    fn mixed_caption_and_dialogue_replacement_is_not_duplicated() {
        let project = project(clips("hello"));
        let query = Query::new("hello", false, true).unwrap();
        let mut hits = query.find(&project, &[Field::Dialogue]);
        hits.extend(query.find(&project, &[Field::Text]));
        let plan = plan(&project, &query, &hits, "hi").unwrap();
        assert_eq!(plan.requests.len(), 1);
        assert_eq!(plan.changes.len(), 1);
        assert!(matches!(&plan.changes[0].1, ItemReplacement::Text(text) if text == "hi"));
    }

    #[test]
    fn unknown_voice_character_is_rejected() {
        let project = project(clips("hello"));
        let query = Query::new("A", false, true).unwrap();
        let hits = query.find(&project, &[Field::Character]);
        assert!(plan(&project, &query, &hits, "missing").is_err());
    }

    #[test]
    fn source_and_voice_regeneration_conflict_and_portraits_replace_directly() {
        let scene = project(clips("hello"));
        let query = Query::new("hello|voice", true, true).unwrap();
        let hits = query.find(&scene, &[Field::Dialogue, Field::Source]);
        assert!(plan(&scene, &query, &hits, "hi").err().unwrap().contains("regenerate"));

        let mut portrait = crate::document::clip(3, "portrait", 0, 1, ClipKind::Image);
        portrait.portrait = Some(PortraitClip { character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: false });
        let project = project(vec![portrait]);
        let query = Query::new("A", false, true).unwrap();
        let changes = plan(&project, &query, &query.find(&project, &[Field::Character]), "B").unwrap().changes;
        assert!(matches!(&changes[0].1, ItemReplacement::PortraitCharacter(name) if name == "B"));
    }
}
