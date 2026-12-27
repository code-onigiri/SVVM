use super::{Command, Plugin, parse_manifest};
use std::sync::LazyLock;

// Only code matching the shipped digest may run without an explicit installation.
const PACKS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/bundled.rs"));

pub(super) fn all() -> &'static [Plugin] {
    static PLUGINS: LazyLock<Vec<Plugin>> = LazyLock::new(|| PACKS.iter().map(|(text, _)| {
        let manifest = parse_manifest(text).expect("invalid bundled plugin");
        assert!(manifest.plugin.dependencies.is_empty() && manifest.plugin.permissions == ["lua"]);
        assert!(manifest.commands.iter().all(|c| c.kind == "lua" && c.entry == "main.lua"));
        Plugin { dir: Default::default(), manifest, enabled: true }
    }).collect());
    &PLUGINS
}

pub(super) fn get(id: &str) -> Option<&'static Plugin> {
    all().iter().find(|p| p.manifest.plugin.id == id)
}

pub(super) fn contains(id: &str) -> bool { get(id).is_some() }

pub(super) fn source(plugin: &Plugin, command: &Command) -> Result<Vec<u8>, String> {
    use sha2::{Digest, Sha256};
    let (_, (_, digest)) = all().iter().zip(PACKS)
        .find(|(p, _)| p.manifest == plugin.manifest && p.manifest.commands.contains(command))
        .ok_or("標準プラグインが見つかりません。")?;
    let path = super::assets()?.join(format!("{digest}.lua"));
    let bytes = super::lua::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if format!("{:x}", Sha256::digest(&bytes)) != *digest {
        return Err("標準プラグインの SHA-256 が一致しません。".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn align_over_a_hundred_captions_without_touching_locks() {
        if !super::super::registry::isolated() { return; }
        use crate::document::{ClipKind, clip};
        let mut project = crate::empty_timeline("subtitles".into(), [640, 360], [30, 1], 0, 48000);
        let ids = (1..=102).collect::<Vec<_>>();
        project.tracks[0].clips = ids.iter().map(|&id| clip(id, "字幕", id, 1, ClipKind::Text)).collect();
        project.tracks[0].clips[0].preview_locked = true;
        let p = get("org.svvm.bundled.layout").unwrap();
        let (changed, _) = super::super::execute(p, &p.manifest.commands[0], &json!({"y":80}),
            &mut project, std::path::Path::new("."), 0, 0, &ids).unwrap();
        assert!(changed);
        assert_eq!(project.tracks[0].clips[0].position_y, 0.);
        assert!(project.tracks[0].clips[1..].iter().all(|c| c.position_y == 80.));
    }

    #[test]
    fn motion_recipes_preserve_one_editable_item_and_existing_keys() {
        if !super::super::registry::isolated() { return; }
        use crate::document::{ClipKind, clip};
        use svvm_core::animation::Keyframe;
        let p = get("org.svvm.bundled.motion").unwrap();
        let cmd = &p.manifest.commands[0];
        let mut source = crate::empty_timeline("字幕".into(), [640, 360], [24, 1], 0, 48000);
        let mut item = clip(42, "しまった！", 11, 48, ClipKind::Text);
        item.position_x_keyframes = vec![
            Keyframe { frame: 11, value: -80., interpolation: Default::default() },
            Keyframe { frame: 34, value: 10., interpolation: Default::default() },
        ];
        source.tracks[0].clips.push(item);
        let apply = |project: &mut crate::Project, recipe: &str, ids: &[u64]| {
            super::super::execute(p, cmd, &json!({"recipe": recipe}), project,
                std::path::Path::new("."), 0, 11, ids)
        };
        for recipe in &cmd.parameters[0].choices {
            let mut project = source.clone();
            assert!(apply(&mut project, recipe, &[42]).unwrap().0);
            let restored: crate::Project = serde_json::from_value(serde_json::to_value(project).unwrap()).unwrap();
            restored.validate().unwrap();
            let [item] = restored.tracks[0].clips.as_slice() else { panic!("duplicated clip") };
            assert_eq!(item.position_x_keyframes, source.tracks[0].clips[0].position_x_keyframes);
            assert_eq!(item.name, "しまった！");
            assert!(!item.effects.is_empty());
            if recipe == "一文字ずつ弾む" {
                assert!(item.text_style.as_ref().unwrap().split_by_character);
            }
            if recipe == "漫画ツッコミ" {
                assert_eq!(item.scale_keyframes.last().unwrap().frame, 29);
            }
        }
        assert!(apply(&mut source, "漫画ツッコミ", &[]).is_err());
        source.tracks[0].clips[0].preview_locked = true;
        assert!(apply(&mut source, "漫画ツッコミ", &[42]).is_err());
        assert!(source.tracks[0].clips[0].effects.is_empty());
    }

    #[test]
    fn commentary_counts_triple_overlap_once_and_excludes_leading_silence() {
        if !super::super::registry::isolated() { return; }
        let plugin = get("org.svvm.bundled.commentary").unwrap();
        use crate::document::{ClipKind, clip};
        let line = |id, start, duration, name: &str| {
            let mut c = clip(id, "セリフ", start, duration, ClipKind::Audio);
            c.voice = Some(serde_json::from_value(json!({"character":name,"text":"声","spoken_text":"声","speaker":1})).unwrap());
            c
        };
        let mut project = crate::empty_timeline("root".into(), [640, 360], [60, 1], 0, 48000);
        project.tracks[0].clips.push(line(1, 0, 1, "別シーン"));
        let mut scene = crate::empty_timeline("sub".into(), [640, 360], [30, 1], 0, 48000);
        scene.tracks[0].clips = vec![line(1,30,60,"A"),line(2,90,30,"A"),line(3,150,30,"A"),
            line(4,45,30,"A"),line(5,60,30,"A"),line(6,200,30,"B"),clip(7,"字幕",0,1,ClipKind::Text)];
        project.additional_scenes.push(scene);
        let mut run = |ids: &[u64]| {
            let (changed, message) = super::super::execute(plugin, &plugin.manifest.commands[0], &json!({}),
                &mut project, std::path::Path::new("."), 1, 0, ids).unwrap();
            assert!(!changed);
            message.message
        };
        assert!(run(&[7]).contains("対象のボイスがありません"));
        assert!(run(&[]).contains("B　1行　1.00秒"));
        assert!(run(&[1]).contains("空白 0.00秒　重なり 0.00秒"));
        assert!(!run(&[1, 2]).contains("最長"));
        let report = run(&[1, 2, 3, 4, 5, 5, 7]);
        assert!(report.contains("5.00秒　空白 1.00秒　重なり 1.50秒"), "{report}");
        assert!(report.contains("A　5行　6.00秒　100.0%"), "{report}");
        assert!(report.contains("最長の空白 120fから 1.00秒　最長の重なり 45fから 1.50秒"), "{report}");
        let clips = &mut project.additional_scenes[0].tracks[0].clips;
        *clips = vec![line(1,0,30,"A"), line(2,0,15,"B"), line(3,60,30,"A"),
            line(4,60,15,"B"), line(5,120,30,"A")];
        let report = super::super::VoiceReport::capture(&project.additional_scenes[0], &[])
            .run(plugin, &plugin.manifest.commands[0], &json!({}), 0).unwrap();
        assert!(report.message.contains("最長の空白 30fから 1.00秒　最長の重なり 0fから 0.50秒"));
        assert_eq!(report.targets.iter().map(|t| t.frame).collect::<Vec<_>>(), [30, 0]);
    }

    #[test]
    fn report_rejects_invalid_seek_targets_and_edits() {
        use super::super::{VoiceReport, VoiceTiming, registry};
        if !registry::isolated() { return; }
        let manifest = PACKS.iter().find(|(text, _)| text.contains("org.svvm.bundled.commentary")).unwrap().0;
        let plugin = registry::fixture(&manifest.replace("org.svvm.bundled.commentary", "org.example.report"));
        let run = |fields: &str| {
            std::fs::write(plugin.dir.join("main.lua"), format!("return {{message='ok', {fields}}}")).unwrap();
            VoiceReport { frame_rate_num: 30, frame_rate_den: 1, voices: vec![
                VoiceTiming { id: 1, character: "A".into(), start_frame: 0, duration_frames: 30 }
            ] }.run(&plugin, &plugin.manifest.commands[0], &json!({}), 0)
        };
        assert_eq!(run("targets={{label='末尾',frame=29}}").unwrap().targets[0].frame, 29);
        for fields in ["targets={{label='末尾',frame=30}}", "targets={{label='A',frame=-1}}",
            "targets={{label=' ',frame=0}}", "targets={{label='1234567890123',frame=0}}",
            "targets={{label='A',frame=0},{label='B',frame=1},{label='C',frame=2}}", "steps={}"] {
            assert!(run(fields).is_err(), "{fields}");
        }
    }

    #[test]
    fn commentary_tools_respect_selection() {
        if !super::super::registry::isolated() { return; }
        let input = json!({"selected_clips":[1, 3], "timeline":{"frame_rate_num":30,"frame_rate_den":1,"tracks":[{"clips":[
            {"id":1,"kind":"audio","voice":{"character":"霊夢"},"start_frame":30,"duration_frames":45,"sound":{"pan":-15}},
            {"id":2,"kind":"audio","voice":{"character":"魔理沙"},"start_frame":60,"duration_frames":90},
            {"id":3,"kind":"text","position_y":10}
        ]}]},"parameters":{"volume":75,"y":200}});
        let [layout, mix] = ["layout", "mix"].map(|name| {
            let p = get(&format!("org.svvm.bundled.{name}")).unwrap();
            super::super::run(p, &p.manifest.commands[0], &input).unwrap()
        });
        assert_eq!(layout["steps"], json!([{"name":"svvm_align_captions","arguments":{"ids":[3],"y":200}}]));
        assert_eq!(mix["steps"], json!([{"name":"svvm_set_voice_volume","arguments":{"ids":[1],"volume":75}}]));
    }
}
