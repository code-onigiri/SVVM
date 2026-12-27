use crate::document::{Clip, ClipKind, Project, Track, TrackKind, VoiceProfile, validate_characters};
use crate::{lipsync, voice};
pub(crate) mod recorded;
mod spreadsheet;
use std::{borrow::Cow, collections::BTreeMap, fs, io::Write, path::{Path, PathBuf}, sync::atomic::{AtomicU64, Ordering}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub character: String,
    pub text: String,
}

/// Reads YMM4 scenarios, subtitle text, text scripts, or voice items from a `.ymmp` scene.
pub fn read(path: &Path) -> Result<Vec<Line>, String> {
    if crate::document::is_ymmp(path) {
        return parse_ymmp_scenario(&read_ymmp(path)?).map_err(|error| format!("{}: {error}", path.display()));
    }
    if crate::subtitles::supported(path) {
        return crate::subtitles::read_texts(path).map(|texts| texts.into_iter().map(subtitle_line).collect());
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    if ext.eq_ignore_ascii_case("xlsx") || ext.eq_ignore_ascii_case("ods") {
        return spreadsheet::read(path, ext).map_err(|e| format!("{}: {e}", path.display()));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if ext.eq_ignore_ascii_case("txt") {
        Ok(parse_txt(&text))
    } else if ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown") {
        parse_markdown(&text).map_err(|(line, reason)| format!("{}:{line}: {reason}", path.display()))
    } else if ext.eq_ignore_ascii_case("json") {
        parse_kakiniwa(&text).map_err(|reason| format!("{}: {reason}", path.display()))
    } else {
        parse_csv(&text, separator(path)).map_err(|(line, reason)| {
            format!("{}:{line}: malformed scenario CSV: {reason}", path.display())
        })
    }
}

fn parse_markdown(input: &str) -> Result<Vec<Line>, (usize, &'static str)> {
    let mut lines = Vec::new();
    for (index, row) in input.lines().enumerate() {
        let row = row.trim();
        if row.is_empty() || row.starts_with('#') || row.starts_with("<!--") || row.starts_with('>') {
            continue;
        }
        if row.starts_with(['/', '!', '@']) { return Err((index + 1, "unsupported Markdown dialogue command")); }
        let Some((speaker, text)) = row.split_once([':', '：']) else {
            return Err((index + 1, "malformed Markdown dialogue: expected Speaker: text"));
        };
        let speaker = speaker.trim();
        let text = text.trim();
        if speaker.is_empty() || text.is_empty() {
            return Err((index + 1, "malformed Markdown dialogue: expected non-empty Speaker: text"));
        }
        lines.push(Line { character: speaker.to_owned(), text: text.to_owned() });
    }
    Ok(lines)
}

fn parse_kakiniwa(input: &str) -> Result<Vec<Line>, String> {
    let root: serde_json::Value = serde_json::from_str(input.strip_prefix('\u{feff}').unwrap_or(input))
        .map_err(|e| format!("malformed 書き庭 timeline.json: {e}"))?;
    let object = root.as_object().ok_or("malformed 書き庭 timeline.json: expected object")?;
    if object.get("version").and_then(serde_json::Value::as_u64) != Some(1) {
        return Err("unsupported 書き庭 timeline.json version (expected 1)".into());
    }
    let events = object.get("events").and_then(serde_json::Value::as_array)
        .ok_or("malformed 書き庭 timeline.json: missing events array")?;
    let characters = object.get("characters").and_then(serde_json::Value::as_array)
        .ok_or("malformed 書き庭 timeline.json: missing characters array")?;
    let names = characters.iter().filter_map(|c| Some((c.get("id")?.as_str()?, c.get("name")?.as_str()?)))
        .collect::<BTreeMap<_, _>>();
    let mut lines = Vec::new();
    for (i, event) in events.iter().enumerate() {
        let kind = event.get("type").and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("malformed 書き庭 event {}: missing type", i + 1))?;
        match kind {
            "serif" => {
                let text = event.get("text").and_then(serde_json::Value::as_str)
                    .ok_or_else(|| format!("malformed 書き庭 serif event {}: missing text", i + 1))?;
                if text.trim().is_empty() { continue; }
                let speaker = event.get("speaker").and_then(serde_json::Value::as_str)
                    .and_then(|id| names.get(id).copied())
                    .or_else(|| event.get("speakerName").and_then(serde_json::Value::as_str)).unwrap_or("");
                lines.push(Line { character: speaker.into(), text: text.into() });
            }
            "stage" | "bg" | "bgm" | "bgm_stop" | "se" | "layout" | "window" | "window_stop"
            | "prop" | "prop_stop" | "effect" | "portrait" | "custom" => {}
            _ => return Err(format!("unsupported 書き庭 event type `{kind}` at event {}", i + 1)),
        }
    }
    Ok(lines)
}

fn caption_speaker(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix(">>").and_then(|prefix| prefix.split_once([':', '\n']))
        .map(|(character, text)| (character.trim(), text.trim_start()))
}

fn subtitle_line(text: String) -> Line {
    let (character, text) = caption_speaker(&text)
        .map(|(character, text)| (character.to_owned(), text.to_owned()))
        .unwrap_or_else(|| (String::new(), text));
    Line { character, text }
}

fn parse_ymmp_scenario(root: &serde_json::Value) -> Result<Vec<Line>, String> {
    Ok(voice_script(root, None)?.lines)
}

fn read_ymmp(path: &Path) -> Result<serde_json::Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|e| format!("{}: malformed YMMP JSON: {e}", path.display()))
}

struct VoiceScript<'a> {
    lines: Vec<Line>,
    times: Vec<(u64, u64)>,
    items: Vec<&'a serde_json::Value>,
    characters: BTreeMap<&'a str, &'a serde_json::Value>,
}

fn voice_script(root: &serde_json::Value, target_rate: Option<[u32; 2]>) -> Result<VoiceScript<'_>, String> {
    use serde_json::Value;

    let timelines = match (root.get("Timelines").and_then(Value::as_array), root.get("Timeline")) {
        (Some(timelines), _) if !timelines.is_empty() => timelines,
        (Some(_), _) => return Err("Timelines array is empty".into()),
        (_, Some(timeline)) if timeline.is_object() => std::slice::from_ref(timeline),
        _ => return Err("expected a Timeline object or non-empty Timelines array".into()),
    };
    let scene = match root.get("SelectedTimelineIndex") {
        None | Some(Value::Null) => 0,
        Some(value) => usize::try_from(value.as_u64().ok_or("SelectedTimelineIndex must be a non-negative integer")?)
            .map_err(|_| "SelectedTimelineIndex is too large")?,
    };
    let timeline = timelines.get(scene).ok_or_else(|| format!("SelectedTimelineIndex {scene} is outside the {} available scenes", timelines.len()))?;
    let source_fps = if target_rate.is_some() {
        timeline["VideoInfo"]["FPS"].as_u64().filter(|n| (1..=240).contains(n))
            .ok_or_else(|| format!("Timeline {scene}: invalid FPS"))? as u32
    } else { 1 };
    let items = timeline.get("Items").and_then(Value::as_array)
        .ok_or_else(|| format!("Timeline {scene} has no Items array"))?;
    let mut lines = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let item_type = item.get("$type").or_else(|| item.get("Type")).or_else(|| item.get("type"))
            .and_then(Value::as_str).and_then(|raw| raw.split(',').next()).map(str::trim);
        if item_type != Some("YukkuriMovieMaker.Project.Items.VoiceItem") { continue; }
        let label = format!("Timeline {scene} VoiceItem {index}");
        let field = |name: &str| item.get(name).and_then(Value::as_str)
            .ok_or_else(|| format!("{label}: {name} is missing or not a string"));
        let frame = match item.get("Frame") {
            None => 0,
            Some(value) => value.as_u64().ok_or_else(|| format!("{label}: Frame must be a non-negative integer"))?,
        };
        let line = Line { character: field("CharacterName")?.to_owned(), text: field("Serif")?.to_owned() };
        let timing = if let Some(rate) = target_rate {
            let length = item.get("Length").and_then(Value::as_u64).filter(|n| *n > 0)
                .ok_or_else(|| format!("{label}: invalid Length"))?;
            let convert = |frame| svvm_core::time::convert_timeline_frame(frame, [source_fps, 1], rate)
                .ok_or_else(|| format!("{label}: frame overflow"));
            let start = convert(frame)?;
            let end = convert(frame.checked_add(length).ok_or("VoiceItem frame overflow")?)?;
            Some((start, end.max(start.checked_add(1).ok_or("VoiceItem frame overflow")?)))
        } else { None };
        lines.push((frame, line, timing, item));
    }
    if lines.is_empty() { return Err(format!("シーン {scene} にボイスアイテムがありません。")); }
    lines.sort_by_key(|row| row.0);
    let mut script = VoiceScript { lines: Vec::with_capacity(lines.len()), times: Vec::new(), items: Vec::new(), characters: BTreeMap::new() };
    if target_rate.is_some() && let Some(characters) = root["Characters"].as_array() {
        for character in characters {
            if let Some(name) = character["Name"].as_str() {
                script.characters.insert(name, character);
            }
        }
    }
    for (_, line, timing, item) in lines {
        script.lines.push(line);
        if let Some(time) = timing {
            script.times.push(time);
            script.items.push(item);
        }
    }
    Ok(script)
}

fn parse_txt(input: &str) -> Vec<Line> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let input = input.replace("\r\n", "\n").replace('\r', "\n");
    let input = input.split('\n').filter(|line| !line.starts_with('#')).collect::<Vec<_>>().join("\r\n");
    let mut lines = Vec::new();
    let mut start = 0;
    while let Some(open_rel) = input[start..].match_indices('「')
        .find(|(index, _)| index.checked_sub(1).map_or(true, |i| input.as_bytes()[start + i] != b'\\'))
        .map(|(index, _)| index)
    {
        let open = start + open_rel;
        let content_start = open + '「'.len_utf8();
        let Some((close_rel, _)) = input[content_start..].match_indices('」')
            .find(|(index, _)| index.checked_sub(1).map_or(true, |i| input.as_bytes()[content_start + i] != b'\\'))
        else { break };
        let close = content_start + close_rel;
        let character = input[start..open].trim_start_matches(['\r', '\n']).replace("\\「", "「").replace("\\」", "」");
        let text = input[content_start..close].replace("\\「", "「").replace("\\」", "」");
        lines.push(Line { character, text });
        start = close + '」'.len_utf8();
    }
    while lines.last().is_some_and(|line| line.text.trim().is_empty()) {
        lines.pop();
    }
    lines
}

fn separator(path: &Path) -> u8 {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tsv")) { b'\t' } else { b',' }
}
pub(crate) fn parse_spreadsheet(input: &str) -> Result<Vec<Line>, (usize, &'static str)> {
    parse_table(input, b'\t', true)
}

#[test]
fn spreadsheet_preserves_multiline_cells_and_rejects_extra_columns() {
    let rows = parse_spreadsheet("A\t\"one\ntwo\"\n#B\tthree").unwrap();
    assert_eq!(rows[0].text, "one\ntwo");
    assert_eq!(rows[1].character, "#B");
    assert_eq!(parse_spreadsheet("A\tone\nB\ttwo\textra").unwrap_err().0, 2);
}

/// Writes a scenario file, replacing the destination atomically.
pub fn write(path: &Path, lines: &[Line]) -> Result<(), String> {
    if crate::document::is_ymmp(path) {
        return Err("Refusing to overwrite a YMMP project as a scenario file; choose CSV, TSV, or TXT".into());
    }
    if crate::subtitles::supported(path) {
        return Err("Refusing to overwrite a subtitle file as a scenario file; choose CSV, TSV, or TXT".into());
    }
    let mut contents = String::new();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")) {
        for line in lines {
            for character in line.character.chars() {
                if matches!(character, '「' | '」') { contents.push('\\'); }
                contents.push(character);
            }
            contents.push('「');
            for character in line.text.chars() {
                if matches!(character, '「' | '」') { contents.push('\\'); }
                contents.push(character);
            }
            contents.push_str("」\n");
        }
    } else {
        let delimiter = separator(path) as char;
        for line in lines {
            for (index, field) in [&line.character, &line.text].into_iter().enumerate() {
                if index != 0 { contents.push(delimiter); }
                if field.chars().any(|character| character == delimiter || matches!(character, '"' | '\r' | '\n') || character.is_whitespace())
                    || (index == 0 && field.starts_with('#'))
                {
                    contents.push('"');
                    for character in field.chars() {
                        if character == '"' { contents.push('"'); }
                        contents.push(character);
                    }
                    contents.push('"');
                } else {
                    contents.push_str(field);
                }
            }
            contents.push('\n');
        }
    }

    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let (temporary, mut file) = loop {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".svvm-scenario-{}-{sequence}.tmp", std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&temporary) {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Could not create temporary scenario: {error}")),
        }
    };
    let result = (|| {
        file.write_all(contents.as_bytes()).map_err(|error| format!("Could not write scenario: {error}"))?;
        file.sync_all().map_err(|error| format!("Could not sync scenario: {error}"))?;
        fs::rename(&temporary, path).map_err(|error| format!("Could not finish saving scenario: {error}"))
    })();
    if result.is_err() { let _ = fs::remove_file(temporary); }
    result
}
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn image_table(path: &Path) -> Result<Vec<Line>, String> {
    let text = crate::text_file::read(path)?;
    parse_table(&text, separator(path), true)
        .map_err(|(line, reason)| format!("画像一覧の{line}行目：{reason}"))
}

fn parse_csv(input: &str, delimiter: u8) -> Result<Vec<Line>, (usize, &'static str)> {
    parse_table(input, delimiter, false)
}

fn parse_table(input: &str, delimiter: u8, spreadsheet: bool) -> Result<Vec<Line>, (usize, &'static str)> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let bytes = input.as_bytes();
    let mut rows = Vec::new();
    let (mut i, mut line, mut row_line) = (0, 1, 1);
    let mut fields: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut closed = false;
    while i < bytes.len() {
        let b = bytes[i];
        if spreadsheet && !quoted && b == delimiter && !fields.is_empty() {
            return Err((row_line, "2列のデータを指定してください"));
        }
        if !spreadsheet && b == b'#' && !quoted && !closed && fields.is_empty() && field.is_empty() {
            let end = bytes[i..].iter().position(|byte| matches!(byte, b'\r' | b'\n'));
            let Some(end) = end else { break };
            i += end;
            if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') { i += 1; }
            i += 1;
            line += 1;
            row_line = line;
            continue;
        }
        if quoted {
            match b {
                b'"' if bytes.get(i + 1) == Some(&b'"') => { field.push('"'); i += 2; continue; }
                b'"' => { quoted = false; closed = true; }
                b'\r' | b'\n' => {
                    field.push(b as char);
                    if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                        field.push('\n');
                        i += 1;
                    }
                    line += 1;
                }
                _ => {
                    let character = input[i..].chars().next().expect("valid UTF-8");
                    field.push(character);
                    i += character.len_utf8() - 1;
                }
            }
        } else if closed {
            if b != delimiter && b != b'\r' && b != b'\n' { return Err((line, "unexpected character after closing quote")); }
            if b == delimiter { fields.push(std::mem::take(&mut field)); closed = false; i += 1; continue; }
            fields.push(std::mem::take(&mut field));
            push_row(&mut rows, &mut fields);
            closed = false;
            if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') { i += 1; }
            line += 1; row_line = line;
        } else {
            match b {
                b'"' if field.is_empty() => quoted = true,
                b'"' => return Err((line, "quote in unquoted field")),
                b if b == delimiter => fields.push(std::mem::take(&mut field)),
                b'\r' | b'\n' => {
                    if !fields.is_empty() || !field.is_empty() {
                        fields.push(std::mem::take(&mut field));
                        push_row(&mut rows, &mut fields);
                    }
                    if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') { i += 1; }
                    line += 1; row_line = line;
                }
                _ => {
                    let character = input[i..].chars().next().expect("valid UTF-8");
                    field.push(character);
                    i += character.len_utf8() - 1;
                }
            }
        }
        i += 1;
    }
    if quoted { return Err((row_line, "unterminated quoted field")); }
    if closed || !field.is_empty() || !fields.is_empty() {
        fields.push(field);
        push_row(&mut rows, &mut fields);
    }
    Ok(rows.into_iter().map(|(character, text)| Line { character, text }).collect())
}

fn push_row(rows: &mut Vec<(String, String)>, fields: &mut Vec<String>) {
    if fields.is_empty() { return; }
    rows.push((std::mem::take(&mut fields[0]), fields.get(1).cloned().unwrap_or_default()));
    fields.clear();
}

/// Reads style IDs and optional engine and synthesis settings by character.
pub fn speakers(path: &Path) -> Result<BTreeMap<String, VoiceProfile>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let map = serde_json::from_slice(&bytes)
        .map_err(|e| format!("{}: invalid speaker JSON: {e}", path.display()))?;
    validate_characters(&map).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retake_preserves_explicit_style_until_cleared_without_changing_character() {
        use crate::document::{clip, VoiceLine};
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
        project.voice_characters.insert("A".into(), VoiceProfile::Style(3));
        let mut audio = clip(1, "voice", 0, 10, ClipKind::Audio);
        audio.group_id = Some(1);
        audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 1, custom_style: true, text: "声".into(), spoken_text: "声".into(),
        custom_reading: false, timed_duration: None,
        custom_tuning: voice::VoiceTuning { speed: Some(1.5), morphing_style_id: Some(4), morphing_rate: Some(50.), ..Default::default() }, tuning: None, pronounce: None });
        project.tracks[0].clips.push(audio);
        let mut caption = clip(2, "声", 0, 10, ClipKind::Text);
        caption.group_id = Some(1);
        project.tracks[1].clips.push(caption);
        let request = |style| Retake::new(&project, 1, None, None, style, None);
        for (input, expected, pinned) in [(None, 1, true), (Some(""), 3, false), (Some("３"), 3, true), (Some("0"), 0, true)] {
            let retake = request(input).unwrap();
            assert_eq!(retake.speaker.settings().0, expected);
            assert_eq!(retake.custom_style, pinned);
            assert_eq!(retake.character, "A");
            assert_eq!(retake.custom_tuning, project.tracks[0].clips[0].voice.as_ref().unwrap().custom_tuning);
        }
        for invalid in ["-1", "1.5", "4294967296"] {
            assert!(request(Some(invalid)).is_err());
        }
        project.tracks[0].clips[0].voice.as_mut().unwrap().custom_style = false;
        assert_eq!(Retake::new(&project, 1, None, None, None, None).unwrap().speaker.settings().0, 3);
        let mut request = Retake::new(&project, 1, None, None, None, None).unwrap();
        assert!(request.keep_duration().unwrap()); // Missing audio: preserve timing by default.
        request.duration_lock = Some(false);
        assert!(!request.keep_duration().unwrap());
        request.duration_lock = Some(true);
        assert!(request.keep_duration().unwrap());
        project.voice_characters.insert("B".into(), VoiceProfile::Configured { source: Default::default(),
            style: 8, tuning: voice::VoiceTuning { volume: Some(0.7), ..Default::default() },
            portrait: Some("/new/portrait".into()), defaults: None,
        });
        let switched = Retake::new(&project, 1, None, None, None, Some("B")).unwrap();
        assert_eq!(switched.character, "B");
        assert_eq!(switched.speaker.settings(), (8, voice::VoiceTuning { volume: Some(0.7), ..Default::default() }));
        assert_eq!(switched.speaker.portrait(), Some("/new/portrait"));
        assert_eq!(switched.custom_tuning, Default::default());
        project.voice_characters.insert("C".into(), VoiceProfile::Style(2));
        assert_eq!(Retake::new(&project, 1, None, None, None, Some("C")).unwrap().speaker.portrait(), None);
        assert!(!switched.custom_style);
        let explicit_tuning = voice::VoiceTuning { speed: Some(1.2), morphing_style_id: Some(9), morphing_rate: Some(25.), ..Default::default() };
        let switched = Retake::new(&project, 1, None, Some(explicit_tuning), Some("12"), Some("B")).unwrap();
        assert_eq!(switched.speaker.settings().0, 12);
        assert_eq!(switched.custom_tuning, explicit_tuning);
        assert!(switched.custom_style);
        assert!(Retake::new(&project, 1, None, None, None, Some("missing")).is_err());
        project.voice_characters.clear();
        assert_eq!(Retake::new(&project, 1, None, None, Some(""), None).unwrap().speaker.settings().0, 1);

        // Style IDs are local to an engine. Never replay another engine's cached query.
        let line = project.tracks[0].clips[0].voice.as_mut().unwrap();
        line.custom_style = true;
        line.pronounce = Some(serde_json::json!({"AudioQuery":{"accent_phrases":[]}}));
        project.voice_characters = serde_json::from_str(r#"{"A":{"style":1,"source":{"engine":"nemo"}}}"#).unwrap();
        let switched = Retake::new(&project, 1, None, None, None, None).unwrap();
        assert_eq!(switched.speaker.source().engine, voice::Engine::Nemo);
        assert_eq!(switched.pronounce, None);
        assert!(!switched.custom_style);
        assert_eq!(switched.custom_tuning, Default::default());

        project.voice_characters.clear();
        let line = project.tracks[0].clips[0].voice.as_mut().unwrap();
        line.source = switched.speaker.source().clone();
        let restored: Project = serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        let request = Retake::new(&restored, 1, None, None, None, None).unwrap();
        assert_eq!(request.speaker.source().engine, voice::Engine::Nemo);
        assert!(request.pronounce.is_some());
    }

    #[test]
    fn dialogue_inherits_only_the_speakers_previous_static_layout() {
        use crate::document::{clip, VoiceLine};
        use svvm_core::animation::Keyframe;
        let line = |id, start, character: &str| Clip { portrait: None, voice: Some(VoiceLine { source: Default::default(), character: character.into(), text: "a".into(), spoken_text: "a".into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), speaker: 3, tuning: None, pronounce: None }),
        ..clip(id, "voice", start, 10, ClipKind::Audio) };
        let image = |id, frame, source: &str| Clip { portrait: None, source: Some(source.into()),
            ..clip(id, if source.ends_with("closed.png") { "Mouth closed" } else { "Mouth open" }, frame, 5, ClipKind::Image) };
        let mut project = Project::sample();
        let mut prior = clip(2, "a", 0, 10, ClipKind::Text);
        prior.text_style = Some(crate::document::TextStyle { font_size: 51, font_family: "DejaVu Serif".into(), ..Default::default() });
        prior.position_x = 45.;
        let mut face = image(7, 0, "a/closed.png");
        face.position_x = -350.;
        face.scale = 120.;
        face.rotation = 12.;
        face.opacity = 70.;
        face.depth = crate::document::ClipDepth { z: -75., ordered: true };
        face.blend = crate::blend::Blend::Screen;
        face.always_on_top = true;
        face.native_image_size = true;
        face.fade.in_seconds = 0.25;
        face.position_y = 55.;
        face.position_y_keyframes.push(Keyframe { frame: 1, value: 70., interpolation: Default::default() });
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2), Track::empty_layer(3)];
        project.tracks[0].clips = vec![line(1, 0, "A"), line(3, 10, "B"), line(5, 50, "A")];
        project.tracks[1].clips = vec![prior];
        project.tracks[2].name = "Scenario voices · 立ち絵".into();
        project.tracks[2].clips = vec![face];
        let mut added = vec![Track::empty_layer(4), Track::empty_layer(5), Track::empty_layer(6)];
        added[0].clips = vec![line(8, 20, "A"), line(10, 30, "B"), line(12, 40, "A")];
        added[1].clips = vec![clip(9, "new", 20, 10, ClipKind::Text), clip(11, "b", 30, 10, ClipKind::Text),
            clip(13, "newer", 40, 10, ClipKind::Text)];
        added[2].clips = vec![image(14, 20, "a/open.png"), image(15, 25, "a/closed.png"), image(16, 40, "other/open.png")];
        project.tracks[0].clips[1].group_id = Some(50);
        link_dialogue(&project, &mut added).unwrap();
        assert_eq!(added[0].clips.iter().map(|c| c.group_id).collect::<Vec<_>>(), [Some(51), Some(52), Some(53)]);
        assert_eq!(added[1].clips.iter().map(|c| c.group_id).collect::<Vec<_>>(), [Some(51), Some(52), Some(53)]);
        assert_eq!(added[2].clips.iter().map(|c| c.group_id).collect::<Vec<_>>(), [Some(51), Some(51), Some(53)]);
        let text = &added[1].clips[0];
        let style = text.text_style.as_ref().unwrap();
        assert_eq!((text.name.as_str(), text.position_x, style.font_size, style.font_family.as_str()), ("new", 45., 51, "DejaVu Serif"));
        assert!(added[1].clips[1].text_style.is_none());
        for face in &added[2].clips[..2] {
            assert_eq!((face.position_x, face.position_y, face.scale), (-350., 0., 120.));
            assert_eq!((face.rotation, face.opacity), (12., 70.));
            assert_eq!((face.depth.z, face.depth.ordered), (-75., true));
            assert_eq!(face.blend, crate::blend::Blend::Screen);
            assert!(face.always_on_top && face.native_image_size);
            assert_eq!(face.fade.in_seconds, 0.);
            assert!(face.position_y_keyframes.is_empty());
        }
        assert_eq!(added[2].clips[2].position_x, 0.);
        assert_eq!(added[2].clips[2].opacity, 100.);
        assert!(!added[2].clips[2].always_on_top);
        assert_eq!(added[2].clips[2].blend, crate::blend::Blend::Normal);
        assert_eq!(added[2].clips[2].depth.z, 0.);

        // A copied line can have unrelated IDs and a renamed portrait layer.
        project.tracks[0].clips[0].group_id = Some(12);
        project.tracks[1].clips[0].id = 88;
        project.tracks[1].clips[0].group_id = Some(12);
        project.tracks[2].name = "表情".into();
        project.tracks[2].clips[0].group_id = Some(12);
        let mut unrelated = image(72, 0, "a/closed.png");
        unrelated.group_id = Some(12);
        unrelated.name = "飾り".into();
        project.tracks[2].clips[0].opacity_keyframes.push(Keyframe { frame: 0, value: 10., interpolation: Default::default() });
        added[2].clips[0].opacity = 100.;
        project.tracks[2].clips.insert(0, unrelated);
        added[1].clips[0].position_x = 0.;
        added[2].clips[0].position_x = 0.;
        link_dialogue(&project, &mut added).unwrap();
        assert_eq!(added[1].clips[0].position_x, 45.);
        assert_eq!(added[2].clips[0].position_x, -350.);
        assert_eq!(added[2].clips[0].opacity, 100.);
        project.tracks[0].clips[1].group_id = Some(u64::MAX);
        assert!(link_dialogue(&project, &mut added).is_err());
    }

    #[test]
    fn character_caption_defaults_apply_without_prior_layout() {
        use crate::document::{clip, VoiceLine};
        let mut defaults = crate::voice_defaults::Defaults::default();
        let mut template = clip(99, "template", 0, 10, ClipKind::Text);
        template.position_x = 42.;
        template.text_style = Some(crate::document::TextStyle { font_size: 37, ..Default::default() });
        defaults.capture(crate::voice_defaults::Part::Caption, &template).unwrap();

        let mut project = Project::sample();
        project.voice_characters.insert("A".into(), VoiceProfile::Configured { source: Default::default(),
            style: 1, tuning: Default::default(), portrait: None, defaults: Some(Box::new(defaults)),
        });
        project.voice_characters.insert("B".into(), VoiceProfile::Configured { source: Default::default(),
            style: 1, tuning: Default::default(), portrait: None, defaults: None,
        });
        let line = |id, character: &str| Clip {
            voice: Some(VoiceLine { source: Default::default(), character: character.into(), text: "text".into(), spoken_text: "text".into(), speaker: 1,
            custom_reading: false, custom_style: false, timed_duration: None,
            custom_tuning: Default::default(), tuning: None, pronounce: None }),
            ..clip(id, "voice", 0, 10, ClipKind::Audio)
        };
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
        let mut added = vec![Track::empty_layer(3), Track::empty_layer(4)];
        added[0].clips = vec![line(1, "A"), line(2, "B")];
        added[1].clips = vec![clip(3, "A", 0, 10, ClipKind::Text), clip(4, "B", 0, 10, ClipKind::Text)];

        link_dialogue(&project, &mut added).unwrap();

        let a = &added[1].clips[0];
        assert_eq!(a.position_x, 42.);
        assert_eq!(a.text_style.as_ref().unwrap().font_size, 37);
        let b = &added[1].clips[1];
        assert_eq!(b.position_x, 0.);
        assert!(b.text_style.is_none());
    }

    #[test]
    fn parses_japanese_quotes_and_multiline() {
        let lines = parse_csv("\u{feff}#comment\r\n\"ずんだもん\",\"こんにちは, \"\"世界\"\"\r\n次\"\r\n四国めたん,やっほー\r\n,\r\n", b',').unwrap();
        assert_eq!(lines, [
            Line { character: "ずんだもん".into(), text: "こんにちは, \"世界\"\r\n次".into() },
            Line { character: "四国めたん".into(), text: "やっほー".into() },
            Line { character: String::new(), text: String::new() },
        ]);
    }

    #[test]
    fn timed_voice_import_preserves_gaps_overlap_and_short_cues() {
        let mut root = serde_json::json!({"Timeline":{"VideoInfo":{"FPS":60},"Items":[
            {"$type":"YukkuriMovieMaker.Project.Items.VoiceItem","CharacterName":"B","Serif":"b","Frame":12,"Length":1},
            {"$type":"YukkuriMovieMaker.Project.Items.VoiceItem","CharacterName":"A","Serif":"a","Frame":10,"Length":30}
        ]}});
        let script = voice_script(&root, Some([30, 1])).unwrap();
        assert_eq!(script.times, [(5, 20), (6, 7)]);
        assert_eq!(script.lines[0].character, "A");
        root["Timeline"]["Items"][0]["Length"] = serde_json::json!(0);
        assert!(voice_script(&root, Some([30, 1])).is_err());
        assert_eq!(parse_ymmp_scenario(&root).unwrap().len(), 2);
    }

    #[test]
    fn reads_voice_items_from_selected_ymmp_scene_in_chronological_order() {
        let root = serde_json::json!({
            "SelectedTimelineIndex": 1,
            "Timelines": [
                {"Items": [{"$type": "YukkuriMovieMaker.Project.Items.VoiceItem", "CharacterName": "wrong", "Serif": "wrong"}]},
                {"Items": [
                    {"$type": "YukkuriMovieMaker.Project.Items.TextItem", "Frame": 0, "Text": "ignore"},
                    {"$type": "YukkuriMovieMaker.Project.Items.VoiceItem", "CharacterName": "B", "Serif": "later", "Frame": 20},
                    {"$type": "YukkuriMovieMaker.Project.Items.VoiceItem", "CharacterName": "A", "Serif": "first", "Frame": 10},
                    {"$type": "YukkuriMovieMaker.Project.Items.VoiceItem", "CharacterName": "C", "Serif": "same frame", "Frame": 10}
                ]}
            ]
        });
        assert_eq!(parse_ymmp_scenario(&root).unwrap(), [
            Line { character: "A".into(), text: "first".into() },
            Line { character: "C".into(), text: "same frame".into() },
            Line { character: "B".into(), text: "later".into() },
        ]);
    }

    #[test]
    fn rejects_ambiguous_or_malformed_ymmp_scenarios() {
        assert!(parse_ymmp_scenario(&serde_json::json!({
            "SelectedTimelineIndex": 2,
            "Timelines": [{"Items": []}]
        })).unwrap_err().contains("outside"));
        assert!(parse_ymmp_scenario(&serde_json::json!({
            "Timeline": {"Items": [{"$type": "YukkuriMovieMaker.Project.Items.VoiceItem", "Frame": 0, "Serif": "missing character"}]}
        })).unwrap_err().contains("CharacterName"));
        assert!(parse_ymmp_scenario(&serde_json::json!({
            "Timeline": {"Items": [{"$type": "YukkuriMovieMaker.Project.Items.VoiceItem", "CharacterName": "A", "Serif": "bad frame", "Frame": -1}]}
        })).unwrap_err().contains("Frame"));
    }

    #[test]
    fn scenario_write_refuses_ymmp_extension() {
        assert!(write(Path::new("source.ymmp"), &[]).unwrap_err().contains("Refusing to overwrite"));
        for extension in ["srt", "sub", "sbv", "SRT", "VTT", "LRC", "ASS"] {
            assert!(write(Path::new(&format!("source.{extension}")), &[]).unwrap_err().contains("subtitle"));
        }
    }

    #[test]
    fn read_dispatches_ymmp_by_extension() {
        let path = std::env::temp_dir().join(format!("svvm-scenario-read-{}-{}.ymmp", std::process::id(), TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        fs::write(&path, r#"{"Timeline":{"Items":[{"$type":"YukkuriMovieMaker.Project.Items.VoiceItem","CharacterName":"ずんだもん","Serif":"台詞","Frame":4}]}}"#).unwrap();
        assert_eq!(read(&path).unwrap(), [Line { character: "ずんだもん".into(), text: "台詞".into() }]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn read_dispatches_txt_by_extension() {
        let path = std::env::temp_dir().join(format!("svvm-scenario-read-{}-{}.TXT", std::process::id(), TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        fs::write(&path, "ずんだもん「台詞」").unwrap();
        assert_eq!(read(&path).unwrap(), [Line { character: "ずんだもん".into(), text: "台詞".into() }]);
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn subtitle_texts_keep_character_prefixes_and_anonymous_text() {
        assert_eq!(subtitle_line(">>未知の話者: 一行\n二行".into()), Line {
            character: "未知の話者".into(), text: "一行\n二行".into(),
        });
        assert_eq!(subtitle_line(">>:匿名の台詞".into()), Line {
            character: String::new(), text: "匿名の台詞".into(),
        });
        assert_eq!(subtitle_line("通常の字幕\n二行".into()), Line {
            character: String::new(), text: "通常の字幕\n二行".into(),
        });
        assert_eq!(subtitle_line(">> ずんだもん\n一行\n二行".into()), Line {
            character: "ずんだもん".into(), text: "一行\n二行".into(),
        });

        let path = std::env::temp_dir().join(format!("svvm-scenario-read-{}-{}.vtt", std::process::id(), TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        fs::write(&path, "\u{feff}WEBVTT\n\nNOTE comment\nignored --> text\n\ncue-id\n00:00.000 --> 00:01.000\n&gt;&gt; A: Hello &amp; bye\n").unwrap();
        assert_eq!(read(&path).unwrap(), [Line { character: "A".into(), text: "Hello & bye".into() }]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn markdown_ignores_headings_and_rejects_commands_and_notes() {
        assert_eq!(parse_markdown("# 章\n\nAlice: Hello\nBob：Hi").unwrap(), [
            Line { character: "Alice".into(), text: "Hello".into() },
            Line { character: "Bob".into(), text: "Hi".into() },
        ]);
        assert!(parse_markdown("<!-- note -->\n").unwrap().is_empty());
        assert!(parse_markdown("Alice: Hi\n/scene dusk").unwrap_err().1.contains("command"));
        assert!(parse_markdown("random prose").is_err());
    }

    #[test]
    fn reads_kakiniwa_v1_serif_lines_and_skips_non_speech_events() {
        let json = r#"{"version":1,"title":"T","episode":"E","timing":{},"characters":[{"id":"a","name":"A"}],"events":[{"no":1,"scene":"E","type":"stage","start":0,"seconds":1,"text":"note"},{"no":2,"scene":"E","type":"serif","start":0,"seconds":1,"speaker":"a","speakerName":"Other","text":"Hi"},{"no":3,"scene":"E","type":"serif","start":1,"seconds":0,"speaker":null,"speakerName":"Guest","text":"Yo"},{"no":4,"scene":"E","type":"bg","start":2,"seconds":0,"asset":{"name":"x","path":null}}]}"#;
        assert_eq!(parse_kakiniwa(json).unwrap(), [
            Line { character: "A".into(), text: "Hi".into() },
            Line { character: "Guest".into(), text: "Yo".into() },
        ]);
    }

    #[test]
    fn reads_txt_character_dialogue_comments_multiline_and_escaped_quotes() {
        assert_eq!(
            parse_txt("# comment\r\nずんだもん「こんにちは\r\n世界」\r\n# 「除外」\r\n四国めたん「逃げる\\」記号と\\「括弧\\」」"),
            [
                Line { character: "ずんだもん".into(), text: "こんにちは\r\n世界".into() },
                Line { character: "四国めたん".into(), text: "逃げる」記号と「括弧」".into() },
            ]
        );
    }

    #[test]
    fn preserves_hash_names_empty_fields_and_crlf_records() {
        let lines = parse_csv("#comment\r\n\"#ずんだ\",\"\"\r\n,台詞\r\nキャラ\r\n  whitespace  ,保持\r\n", b',').unwrap();
        assert_eq!(lines, [
            Line { character: "#ずんだ".into(), text: String::new() },
            Line { character: String::new(), text: "台詞".into() },
            Line { character: "キャラ".into(), text: String::new() },
            Line { character: "  whitespace  ".into(), text: "保持".into() },
        ]);
    }

    #[test]
    fn keeps_crlf_inside_quoted_fields() {
        let lines = parse_csv("\"ずんだ\",\"一\r\n二\"\r\n", b',').unwrap();
        assert_eq!(lines[0].text, "一\r\n二");
    }
    #[test]
    fn treats_headerless_first_row_as_dialogue() {
        assert_eq!(
            parse_csv("character,text\r\n", b',').unwrap(),
            [Line { character: "character".into(), text: "text".into() }]
        );
    }
    #[test]
    fn preserves_explicit_empty_row() {
        assert_eq!(
            parse_csv(",\r\n", b',').unwrap(),
            [Line { character: String::new(), text: String::new() }]
        );
    }

    #[test]
    fn reports_malformed_csv_without_partial_results() {
        assert_eq!(parse_csv("ずんだ,ok\n坏,\"unfinished", b','), Err((2, "unterminated quoted field")));
        assert_eq!(parse_csv("a,\"b\"x", b','), Err((1, "unexpected character after closing quote")));
    }

    #[test]
    fn writes_and_reads_quoted_multiline_txt() {
        let root = std::env::temp_dir().join(format!("svvm-scenario-txt-{}-{}",
            std::process::id(), TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&root).unwrap();
        let path = root.join("script.txt");
        let lines = [
            Line { character: "ずんだもん".into(), text: "「こんにちは」\n｢次の行｣".into() },
            Line { character: "四国めたん".into(), text: "「引用符」も保持".into() },
        ];
        write(&path, &lines).unwrap();
        assert_eq!(read(&path).unwrap(), [
            Line { character: "ずんだもん".into(), text: "「こんにちは」\r\n｢次の行｣".into() },
            Line { character: "四国めたん".into(), text: "「引用符」も保持".into() },
        ]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn writes_and_reads_quoted_multiline_csv_and_tsv() {
        let root = std::env::temp_dir().join(format!("svvm-scenario-write-{}-{}",
            std::process::id(), TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&root).unwrap();
        let lines = [
            Line { character: "ずんだ,もん".into(), text: "「こんにちは」\n次の行".into() },
            Line { character: "四国めたん".into(), text: "引用\"符\tつき".into() },
            Line { character: "#追加キャラ".into(), text: "  空白を保持  ".into() },
            Line { character: "末尾".into(), text: String::new() },
            Line { character: String::new(), text: String::new() },
        ];
        for (name, expected) in [("script.csv", b','), ("script.tsv", b'\t')] {
            let path = root.join(name);
            write(&path, &lines).unwrap();
            assert_eq!(read(&path).unwrap(), lines);
            assert_eq!(separator(&path), expected);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_draft_does_not_create_audio_directory() {
        let root = std::env::temp_dir().join(format!("svvm-scenario-invalid-{}-{}",
            std::process::id(), TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        let audio = root.join("audio");
        let placement = Placement { fps_num: 30, fps_den: 1, width: 1280, height: 720, audio_track_id: 1,
            text_track_id: 2, first_clip_id: 1, pronunciation: BTreeMap::new() };
        let lines = vec![
            Line { character: "known".into(), text: "OK".into() },
            Line { character: "unknown".into(), text: "NG".into() },
        ];
        let speakers = BTreeMap::from([("known".to_owned(), VoiceProfile::Style(1))]);
        assert!(prepare_draft(placement, lines, &speakers, 0, &audio)
            .err().unwrap().contains("row 2"));
        assert!(!audio.exists());
        assert!(!root.exists());
    }
}

#[cfg(test)]
mod pronunciation_tests {
    use super::*;

    #[test]
    fn saved_pronunciation_is_reused_only_for_matching_text_and_morph_target() {
        let pronounce = serde_json::json!({"AudioQuery":{"accent_phrases":[{"moras":[{"pitch":5.7}]}]}});
        let query = saved_query(Some(&pronounce), Some("テキスト"), "テキスト").unwrap();
        assert_eq!(query["accent_phrases"][0]["moras"][0]["pitch"], 5.7);
        assert!(saved_query(Some(&pronounce), Some("変更後"), "テキスト").is_none());
        assert!(same_morphing_target(None, Some(-1)));
        assert!(same_morphing_target(Some(-1), None));
        assert!(!same_morphing_target(None, Some(3)));
        assert!(!same_morphing_target(Some(2), Some(3)));
    }

    #[test]
    fn rewrites_longest_literal_match_once_and_borrows_when_unmatched() {
        let pronunciation = BTreeMap::from([
            ("猫".to_owned(), "ねこ".to_owned()),
            ("猫舌".to_owned(), "ねこ(舌)".to_owned()),
            ("ねこ".to_owned(), "recursive".to_owned()),
            ("猫(舌)".to_owned(), "猫".to_owned()),
        ]);
        assert_eq!(spoken_text("猫舌、猫(舌)!", &pronunciation), "ねこ(舌)、猫!");
        assert!(matches!(spoken_text("話さない", &pronunciation), Cow::Borrowed("話さない")));
        assert!(matches!(spoken_text("猫", &BTreeMap::new()), Cow::Borrowed("猫")));
        assert_eq!(spoken_text("<#ff0000><rb東京,とうきょう><#><w1>猫舌", &pronunciation), "とうきょうねこ(舌)");
    }
}

pub struct PreparedScenario {
    tracks: Vec<Track>,
    imported_captions: bool,
    audio: AudioDirectory,
}

impl PreparedScenario {
    pub fn take_tracks(&mut self, project: &Project) -> Result<Vec<Track>, String> {
        let mut tracks = std::mem::take(&mut self.tracks);
        link_tracks(project, &mut tracks, !self.imported_captions)?;
        if tracks[0].clips.windows(2).any(|pair| pair[0].start_frame + pair[0].duration_frames > pair[1].start_frame) {
            separate_overlaps(tracks)
        } else {
            Ok(tracks)
        }
    }

    pub(crate) fn retake(&mut self, project: &Project, voice_id: u64, ripple: bool) -> Result<crate::document::EditCommand, String> {
        crate::regenerate::replacement(project, voice_id, std::mem::take(&mut self.tracks), ripple)
    }

    pub(crate) fn assign_pose_ids(&mut self, last: &mut u64) -> Result<(), String> {
        for pose in self.tracks.iter_mut().skip(2).flat_map(|track| &mut track.clips) {
            *last = last.checked_add(1).ok_or("No clip IDs left")?;
            pose.id = *last;
        }
        Ok(())
    }

    pub fn keep_audio(mut self) {
        self.audio.keep = true;
    }
}

pub(super) fn link_dialogue(project: &Project, tracks: &mut [Track]) -> Result<(), String> {
    link_tracks(project, tracks, true)
}

fn link_tracks(project: &Project, tracks: &mut [Track], inherit_caption: bool) -> Result<(), String> {
    let [audio, captions, portraits @ ..] = tracks else { return Err("Missing dialogue tracks".into()) };
    let first = audio.clips.first().ok_or("Dialogue is empty")?;
    let mut previous = BTreeMap::new();
    let mut group = 0;
    for clip in project.tracks.iter().flat_map(|track| &track.clips) {
        group = group.max(clip.group_id.unwrap_or(0));
        let Some(line) = &clip.voice else { continue };
        if clip.start_frame.saturating_add(clip.duration_frames) > first.start_frame { continue; }
        let prior = previous.entry(line.character.as_str()).or_insert(clip);
        if clip.start_frame > prior.start_frame { *prior = clip; }
    }
    let layouts = previous.into_iter().map(|(name, old)| {
        // Only legacy ungrouped dialogue relies on consecutive IDs and generated layer names.
        let linked = |clip: &Clip| clip.group_id == old.group_id && clip.start_frame == old.start_frame;
        let caption = project.tracks.iter().flat_map(|track| &track.clips).find(|clip|
            linked(clip) && clip.is_caption() && clip.duration_frames == old.duration_frames
            && (old.group_id.is_some() || clip.id == old.id.saturating_add(1)));
        let style = caption.and_then(|clip| clip.text_style.as_ref().filter(|style|
            **style != crate::caption_layout::dialogue_style(&clip.name, project.width, project.height)));
        let portrait = project.tracks.iter()
            .filter(|track| old.group_id.is_some() || matches!(track.name.as_str(), "Scenario voices · 立ち絵" | "Dialogue voices · 立ち絵"))
            .flat_map(|track| &track.clips)
            .find(|clip| linked(clip) && clip.duration_frames <= old.duration_frames
                && crate::regenerate::generated_pose(clip));
        (name, (caption, style, portrait))
    }).collect::<BTreeMap<_, _>>();
    let mut images = portraits.first_mut().map_or(&mut [][..], |track| track.clips.as_mut_slice());
    for (voice, caption) in audio.clips.iter_mut().zip(&mut captions.clips) {
        let end = voice.start_frame + voice.duration_frames;
        let count = images.iter().take_while(|image| image.group_id == voice.group_id && image.start_frame < end).count();
        let (mouth, rest) = images.split_at_mut(count);
        images = rest;
        group = group.checked_add(1).ok_or("No group IDs left")?;
        voice.group_id = Some(group);
        caption.group_id = Some(group);
        for image in &mut *mouth { image.group_id = Some(group); }
        let character = voice.voice.as_ref().unwrap().character.as_str();
        if let Some(&(prior, style, portrait)) = layouts.get(character) {
            if inherit_caption && let Some(prior) = prior {
                inherit_placement(caption, prior);
                if let Some(style) = style { caption.text_style = Some(style.clone()); }
            }
            if let Some(prior) = portrait
                && let Some(source) = mouth.first().and_then(|clip| clip.source.as_deref())
                && let Some(old) = prior.source.as_deref()
                && Path::new(source).parent() == Path::new(old).parent()
            {
                for image in mouth.iter_mut() {
                    inherit_placement(image, prior);
                    image.native_image_size = prior.native_image_size;
                    image.depth = prior.depth;
                    image.blend = prior.blend;
                    image.always_on_top = prior.always_on_top;
                    if prior.opacity_keyframes.is_empty() { image.opacity = prior.opacity; }
                }
            }
        }
        if let Some(defaults) = project.voice_characters.get(character).and_then(VoiceProfile::defaults) {
            defaults.apply(voice, caption, inherit_caption)?;
        }
    }
    Ok(())
}

fn inherit_placement(clip: &mut Clip, prior: &Clip) {
    if prior.position_x_keyframes.is_empty() { clip.position_x = prior.position_x; }
    if prior.position_y_keyframes.is_empty() { clip.position_y = prior.position_y; }
    if prior.scale_keyframes.is_empty() { clip.scale = prior.scale; }
    if prior.rotation_keyframes.is_empty() { clip.rotation = prior.rotation; }
    clip.flip_horizontal = prior.flip_horizontal;
}

struct AudioDirectory {
    path: PathBuf,
    wavs: Vec<PathBuf>,
    keep: bool,
}

impl Drop for AudioDirectory {
    fn drop(&mut self) {
        if !self.keep {
            for wav in &self.wavs { let _ = fs::remove_file(wav); }
            let _ = fs::remove_dir(&self.path);
        }
    }
}

pub struct Placement {
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    audio_track_id: u64,
    text_track_id: u64,
    first_clip_id: u64,
    pronunciation: BTreeMap<String, String>,
}

impl Placement {
    pub fn new(project: &Project) -> Result<Self, String> {
        if project.frame_rate_num == 0 || project.frame_rate_den == 0 {
            return Err("Frame rate numerator and denominator must be nonzero".into());
        }
        let audio_track_id = project.tracks.iter().map(|track| track.id).max()
            .unwrap_or(0).checked_add(1).ok_or("No track IDs left")?;
        let text_track_id = audio_track_id.checked_add(1).ok_or("No track IDs left")?;
        let first_clip_id = project.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max()
            .unwrap_or(0).checked_add(1).ok_or("No clip IDs left")?;
        Ok(Self { fps_num: project.frame_rate_num, fps_den: project.frame_rate_den,
            width: project.width, height: project.height,
            audio_track_id, text_track_id, first_clip_id, pronunciation: project.pronunciation.clone() })
    }
}

pub(super) fn spoken_text<'a>(text: &'a str, pronunciation: &BTreeMap<String, String>) -> Cow<'a, str> {
    let clean = crate::caption_tags::spoken(text);
    if pronunciation.is_empty() { return clean; }
    let text = clean.as_ref();

    let (mut offset, mut copied, mut output) = (0, 0, None);
    while offset < text.len() {
        let rest = &text[offset..];
        let first = &rest[..rest.chars().next().expect("offset is inside the text").len_utf8()];
        if let Some((term, reading)) = pronunciation
            .range::<str, _>((std::ops::Bound::Included(first), std::ops::Bound::Unbounded))
            .take_while(|(term, _)| term.starts_with(first))
            .filter(|(term, _)| rest.starts_with(term.as_str()))
            .max_by_key(|(term, _)| term.len())
        {
            let output = output.get_or_insert_with(|| String::with_capacity(text.len()));
            output.push_str(&text[copied..offset]);
            output.push_str(reading);
            offset += term.len();
            copied = offset;
        } else {
            offset += first.len();
        }
    }
    if let Some(mut output) = output {
        output.push_str(&text[copied..]);
        Cow::Owned(output)
    } else { clean }
}

/// Prepares speech and tracks without mutating the source project.
pub fn prepare(
    placement: Placement,
    script: &Path,
    speakers: &BTreeMap<String, VoiceProfile>,
    frame: u64,
    directory: &Path,
) -> Result<PreparedScenario, String> {
    prepare_draft(placement, read(script)?, speakers, frame, directory)
}

/// Validates scenario lines, then prepares speech and tracks.
pub fn prepare_draft(
    placement: Placement,
    lines: Vec<Line>,
    speakers: &BTreeMap<String, VoiceProfile>,
    frame: u64,
    directory: &Path,
) -> Result<PreparedScenario, String> {
    prepare_script(placement, VoiceScript { lines, times: Vec::new(), items: Vec::new(), characters: BTreeMap::new() }, speakers, frame, directory)
}

pub(crate) fn prepare_ymmp(placement: Placement, path: &Path, speakers: &BTreeMap<String, VoiceProfile>, directory: &Path)
    -> Result<PreparedScenario, String>
{
    let root = read_ymmp(path)?;
    let script = voice_script(&root, Some([placement.fps_num, placement.fps_den]))?;
    prepare_script(placement, script, speakers, 0, directory)
}

fn prepare_script(placement: Placement, script: VoiceScript<'_>, speakers: &BTreeMap<String, VoiceProfile>, frame: u64, directory: &Path)
    -> Result<PreparedScenario, String>
{
    validate_characters(speakers)?;
    let VoiceScript { lines, times, items, characters } = script;
    if lines.is_empty() { return Err("Script has no dialogue".into()); }
    let lines: Vec<_> = lines.into_iter().enumerate().map(|(index, line)| {
        if line.text.trim().is_empty() {
            return Err(format!("Scenario row {}: dialogue for {:?} is empty", index + 1, line.character));
        }
        let speaker = speakers.get(&line.character)
            .ok_or_else(|| format!("Scenario row {}: no speaker configured for {:?}", index + 1, line.character))?;
        let item = items.get(index).copied();
        let reading = item.and_then(|item| crate::ymmp_voice::reading(item, &line.text));
        let custom_tuning = item.map(crate::ymmp_voice::tuning).transpose()
            .map_err(|e| format!("{}行目 ({}): {e}", index + 1, line.character))?.unwrap_or_default();
        let pronounce = item.map(crate::ymmp_voice::pronounce).transpose()
            .map_err(|e| format!("{}行目 ({}): {e}", index + 1, line.character))?.flatten();
        let pronounce_spoken_text = if let Some(item) = item
            && speaker.source().is_default()
            && crate::ymmp_voice::speaker(item)? == Some(speaker.settings().0)
            && same_morphing_target(custom_tuning.with_defaults(speaker.settings().1).morphing_style_id, custom_tuning.morphing_style_id) {
            Some(reading.clone().unwrap_or_else(|| crate::caption_tags::spoken(&line.text).into_owned()))
        } else { None };
        Ok(SynthesisLine { character: line.character, text: line.text, speaker, reading, custom_tuning, custom_style: false,
            pronounce, pronounce_spoken_text })
    }).collect::<Result<_, String>>()?;
    let mut prepared = prepare_lines(placement, lines, frame, directory, "Scenario voices", "Scenario captions", &times)?;
    if !items.is_empty() {
        prepared.imported_captions = true;
        let [audio, captions, poses @ ..] = prepared.tracks.as_mut_slice() else { unreachable!() };
        let mut poses = poses.first_mut().into_iter().flat_map(|track| &mut track.clips).peekable();
        for ((item, audio), caption) in items.into_iter().zip(&mut audio.clips).zip(&mut captions.clips) {
            let name = &audio.voice.as_ref().unwrap().character;
            crate::ymmp_caption::apply(item, characters.get(name.as_str()).copied(), caption)?;
            let hidden = crate::ymmp::optional_bool(item, "IsHidden", name)?;
            let locked = crate::ymmp::optional_bool(item, "IsLocked", name)?;
            audio.remark = crate::ymmp::optional_string(item, "Remark", name)?;
            caption.remark.clone_from(&audio.remark);
            audio.hidden = hidden;
            caption.hidden |= hidden;
            audio.preview_locked = locked;
            caption.preview_locked = locked;
            while let Some(pose) = poses.next_if(|pose| pose.group_id == Some(audio.id)) {
                pose.hidden = hidden;
                pose.preview_locked = locked;
            }
        }
    }
    Ok(prepared)
}

fn saved_query<'a>(pronounce: Option<&'a serde_json::Value>, original: Option<&str>, spoken: &str) -> Option<&'a serde_json::Value> {
    if original != Some(spoken) { return None; }
    pronounce?.get("AudioQuery").filter(|q| !q.is_null())
}
fn same_morphing_target(left: Option<i32>, right: Option<i32>) -> bool {
    left.filter(|&id| id >= 0) == right.filter(|&id| id >= 0)
}


struct SynthesisLine<'a> {
    character: String,
    text: String,
    speaker: &'a VoiceProfile,
    reading: Option<String>,
    custom_tuning: voice::VoiceTuning,
    custom_style: bool,
    pronounce: Option<serde_json::Value>,
    pronounce_spoken_text: Option<String>,
}

pub(crate) struct Retake {
    placement: Placement,
    reading: Option<String>,
    custom_tuning: voice::VoiceTuning,
    custom_style: bool,
    original: Option<PathBuf>,
    original_tail: Option<f32>,
    duration: u64,
    pub(crate) duration_lock: Option<bool>,
    character: String,
    speaker: VoiceProfile,
    frame: u64,
    pronounce: Option<serde_json::Value>,
    pronounce_spoken_text: String,
}

impl Retake {
    pub(crate) fn new(
        project: &Project, voice_id: u64, reading: Option<&str>, tuning: Option<voice::VoiceTuning>,
        style: Option<&str>, character: Option<&str>,
    ) -> Result<Self, String> {
        let (clip, portrait) = crate::regenerate::retake_sources(project, voice_id)?;
        let line = clip.voice.as_ref().ok_or("セリフの音声を指定してください。")?;
        let switched = character.is_some_and(|name| name != line.character);
        let character = character.unwrap_or(&line.character);
        let profile = project.voice_characters.get(character);
        if switched && profile.is_none() {
            return Err(format!("No speaker configured for {character:?}"));
        }
        let source = profile.map_or(&line.source, VoiceProfile::source);
        let changed_voice = switched || source != &line.source;
        let custom_tuning = tuning.unwrap_or(if changed_voice { Default::default() } else { line.custom_tuning });
        custom_tuning.validate()?;
        let reading = reading.or_else(|| line.custom_reading.then_some(line.spoken_text.as_str()))
            .map(str::trim).filter(|text| !text.is_empty());
        if reading.is_some_and(|text| !crate::document::valid_pronunciation_value(text)) {
            return Err("読みは改行や制御文字を含めずに入力してください。".into());
        }
        let (default_style, default_tuning) = profile
            .map_or((line.speaker, line.tuning.unwrap_or_default()), VoiceProfile::settings);
        let override_style = match style.map(str::trim) {
            None if !changed_voice => line.custom_style.then_some(line.speaker),
            None | Some("") => None,
            Some(value) => Some(crate::normalize_number(value).parse::<u32>()
                .map_err(|_| "スタイルIDは0以上の整数で入力してください。")?),
        };
        let style = override_style.unwrap_or(default_style);
        let portrait = if switched { profile.and_then(VoiceProfile::portrait) } else { portrait };
        let speaker = VoiceProfile::Configured { source: source.clone(), style, tuning: default_tuning, portrait: portrait.map(str::to_owned), defaults: None };
        let original_morph = line.custom_tuning.with_defaults(line.tuning.unwrap_or_default()).morphing_style_id;
        let effective_morph = custom_tuning.with_defaults(default_tuning).morphing_style_id;
        let pronounce = (!changed_voice && style == line.speaker && same_morphing_target(effective_morph, original_morph))
            .then(|| line.pronounce.clone()).flatten();
        Ok(Self {
            placement: Placement::new(project)?, character: character.to_owned(),
            reading: reading.map(str::to_owned),
            custom_tuning,
            custom_style: override_style.is_some(),
            original: clip.source.as_deref().map(PathBuf::from),
            original_tail: line.custom_tuning.additional_time.or_else(|| line.tuning?.additional_time),
            duration: clip.duration_frames,
            duration_lock: (line.timed_duration.is_some() || clip.source_start_frame != 0
                || clip.playback != Default::default()).then_some(true),
            speaker, frame: clip.start_frame, pronounce, pronounce_spoken_text: line.spoken_text.clone(),
        })
    }

    fn keep_duration(&self) -> Result<bool, String> {
        if let Some(locked) = self.duration_lock { return Ok(locked); }
        let Some(path) = self.original.as_deref().filter(|path| path.is_file()) else { return Ok(true) };
        let (num, den) = (self.placement.fps_num, self.placement.fps_den);
        let source = voice::duration_frames(path, num, den)?;
        Ok(self.duration != dialogue_frames(source, self.original_tail, num, den)
            && !(self.original_tail.is_none() && self.duration == source))
    }

    pub(crate) fn audition(self, text: &str) -> Result<std::fs::File, String> {
        let custom = self.reading.is_some();
        let reading = self.reading.map(Cow::Owned).unwrap_or_else(|| spoken_text(text, &self.placement.pronunciation));
        let (speaker, tuning) = self.speaker.settings();
        let query = saved_query(self.pronounce.as_ref(), Some(&self.pronounce_spoken_text), &reading);
        voice::audition(self.speaker.source(), &reading, custom, speaker, self.custom_tuning.with_defaults(tuning), query)
    }

    pub(crate) fn synthesize(self, text: String, directory: &Path) -> Result<PreparedScenario, String> {
        let keep_duration = self.keep_duration()?;
        let line = SynthesisLine {
            character: self.character, text, speaker: &self.speaker, reading: self.reading, custom_tuning: self.custom_tuning,
            custom_style: self.custom_style, pronounce: self.pronounce,
            pronounce_spoken_text: Some(self.pronounce_spoken_text),
        };
        if keep_duration {
            if line.text.trim().is_empty() { return Err("Dialogue text must not be empty".into()); }
            return prepare_lines(self.placement, vec![line], self.frame, directory, "Dialogue voices", "Dialogue captions",
                &[(self.frame, self.frame + self.duration)]);
        }
        prepare_single(self.placement, line, self.frame, directory)
    }
}

/// Prepares one dialogue line without reading or writing a scenario file.
pub fn prepare_dialogue(
    placement: Placement,
    character: String,
    text: String,
    speaker: VoiceProfile,
    reading: Option<String>,
    frame: u64,
    directory: &Path,
) -> Result<PreparedScenario, String> {
    prepare_single(placement, SynthesisLine {
        character, text, speaker: &speaker, reading, custom_tuning: Default::default(), custom_style: false,
        pronounce: None, pronounce_spoken_text: None,
    }, frame, directory)
}

fn prepare_single(placement: Placement, line: SynthesisLine<'_>, frame: u64, directory: &Path) -> Result<PreparedScenario, String> {
    if line.character.trim().is_empty() { return Err("Character must not be empty".into()); }
    if line.text.trim().is_empty() { return Err("Dialogue text must not be empty".into()); }
    prepare_lines(placement, vec![line], frame, directory,
        "Dialogue voices", "Dialogue captions", &[])
}

fn recognized_subtitle<'a>(
    text: &'a str, speakers: &BTreeMap<String, VoiceProfile>,
) -> Option<(&'a str, &'a str)> {
    caption_speaker(text).filter(|(name, _)| speakers.contains_key(*name))
}

fn subtitle_speaker<'a>(text: &'a str, default: &'a str, speakers: &BTreeMap<String, VoiceProfile>) -> (&'a str, &'a str) {
    recognized_subtitle(text, speakers).unwrap_or((default, text))
}

pub(crate) fn prepare_subtitles(
    placement: Placement, mut cues: Vec<crate::subtitles::Cue>, default: &str,
    speakers: &BTreeMap<String, VoiceProfile>, directory: &Path,
) -> Result<PreparedScenario, String> {
    if cues.is_empty() { return Err("字幕がありません。".into()); }
    cues.sort_by_key(|cue| cue.start_frame);
    let mut times = Vec::with_capacity(cues.len());
    let mut lines = Vec::with_capacity(cues.len());
    for cue in cues {
        let (name, text) = subtitle_speaker(&cue.text, default, speakers);
        if text.trim().is_empty() { return Err("空のセリフがあります。".into()); }
        let speaker = speakers.get(name).ok_or("話者が見つかりません。")?;
        lines.push(SynthesisLine { character: name.into(), text: text.into(), speaker, reading: None, custom_tuning: Default::default(), custom_style: false,
            pronounce: None, pronounce_spoken_text: None });
        times.push((cue.start_frame, cue.end_frame));
    }
    prepare_lines(placement, lines, 0, directory, "字幕音声", "字幕", &times)
}

/// Synthesizes only subtitle cues with configured `>> Character` prefixes.
pub(crate) fn prepare_recognized_subtitles(
    placement: Placement, cues: Vec<crate::subtitles::Cue>,
    speakers: &BTreeMap<String, VoiceProfile>, directory: &Path,
) -> Result<Option<PreparedScenario>, String> {
    let mut lines = Vec::new();
    let mut times = Vec::new();
    let mut plain = Vec::new();
    let mut cues = cues;
    cues.sort_by_key(|cue| cue.start_frame);
    for cue in cues {
        let Some((character, text)) = recognized_subtitle(&cue.text, speakers) else {
            plain.push(cue);
            continue;
        };
        if text.trim().is_empty() { return Err("空のセリフがあります。".into()); }
        let speaker = &speakers[character];
        lines.push(SynthesisLine {
            character: character.into(), text: text.into(), speaker, reading: None,
            custom_tuning: Default::default(), custom_style: false,
            pronounce: None, pronounce_spoken_text: None,
        });
        times.push((cue.start_frame, cue.end_frame));
    }
    if lines.is_empty() { return Ok(None); }
    let mut prepared = prepare_lines(placement, lines, 0, directory, "字幕音声", "字幕", &times)?;
    if !plain.is_empty() {
        let last_clip = prepared.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max().unwrap_or(0);
        let layers = crate::subtitles::layers(plain, last_clip)?;
        prepared.tracks[1].clips.extend(layers.into_iter().flatten());
    }
    Ok(Some(prepared))
}

pub(crate) fn dialogue_frames(source: u64, seconds: Option<f32>, num: u32, den: u32) -> u64 {
    let extra = f64::from(seconds.unwrap_or(0.3)) * f64::from(num) / f64::from(den);
    source.saturating_add_signed(extra.round() as i64).max(1)
}

#[test]
fn dialogue_tail_changes_the_interval_not_the_playback_rate() {
    assert_eq!(dialogue_frames(60, None, 30, 1), 69);
    assert_eq!(dialogue_frames(60, Some(0.), 30, 1), 60);
    assert_eq!(dialogue_frames(60, Some(0.5), 30_000, 1001), 75);
    assert_eq!(dialogue_frames(60, Some(-0.5), 30, 1), 45);
    assert_eq!(dialogue_frames(60, Some(-10.), 30, 1), 1);
}

fn subtitle_timing(
    source: u64, playback: crate::document::ClipPlayback, timing: Option<(u64, u64)>, additional_time: Option<f32>, num: u32, den: u32,
) -> Result<(u64, crate::document::ClipPlayback, Option<u64>), String> {
    if let Some((start, end)) = timing && end > start {
        let duration = end - start;
        return Ok((duration, subtitle_playback(source, duration)?, Some(duration)));
    }
    let length = if playback.percent == 0. { 300 } else {
        dialogue_frames((source as f64 / playback.rate()).round() as u64, additional_time, num, den)
    };
    Ok((length, playback, None))
}

#[test]
fn zero_frame_subtitle_uses_natural_audio_duration() {
    let source_frames = 30;
    let (duration, playback, timed) = subtitle_timing(source_frames, Default::default(), Some((0, 0)), None, 30, 1).unwrap();
    assert_eq!(duration, dialogue_frames(source_frames, None, 30, 1));
    assert_eq!(playback, Default::default());
    assert_eq!(timed, None);
    let slow = crate::document::ClipPlayback { percent: 50., ..Default::default() };
    assert_eq!(subtitle_timing(30, slow, None, None, 30, 1).unwrap(), (69, slow, None));
    assert_eq!(subtitle_timing(12, slow, Some((4, 8)), None, 30, 1).unwrap().2, Some(4));
}

fn subtitle_playback(source: u64, length: u64) -> Result<crate::document::ClipPlayback, String> {
    let mut playback = crate::document::ClipPlayback::default();
    if source > length {
        playback.percent = (100. * source as f64 / length as f64) as f32;
        playback.preserve_pitch = true;
        if source > length.saturating_mul(4) { return Err("音声が字幕の4倍を超えています。字幕の時間を長くしてください。".into()); }
    }
    Ok(playback)
}

#[test]
fn recognized_subtitles_require_a_configured_speaker() {
    let speakers = BTreeMap::from([("A".into(), VoiceProfile::Style(3))]);
    assert_eq!(recognized_subtitle(">> A: Hello", &speakers), Some(("A", "Hello")));
    assert_eq!(recognized_subtitle(">> B: Hello", &speakers), None);
    assert_eq!(recognized_subtitle("plain text", &speakers), None);
}

#[test]
fn subtitle_voice_timing_and_character_prefix() {
    let speakers = BTreeMap::from([("A".into(), VoiceProfile::Style(3))]);
    assert_eq!(subtitle_speaker(">> A: こんにちは", "B", &speakers), ("A", "こんにちは"));
    assert_eq!(subtitle_speaker(">>A\nHi", "B", &speakers), ("A", "Hi"));
    assert_eq!(subtitle_speaker(">> C: Hi", "B", &speakers), ("B", ">> C: Hi"));
    assert_eq!(subtitle_playback(30, 60).unwrap().percent, 100.);
    assert_eq!(subtitle_playback(120, 30).unwrap().percent, 400.);
    assert!(subtitle_playback(121, 30).is_err());
}

fn prepare_lines(
    placement: Placement,
    lines: Vec<SynthesisLine<'_>>,
    frame: u64,
    directory: &Path,
    audio_track_name: &str,
    text_track_name: &str,
    times: &[(u64, u64)],
) -> Result<PreparedScenario, String> {
    let Placement { width, height, fps_num, fps_den, audio_track_id, text_track_id, first_clip_id, pronunciation } = placement;
    let clip_count = u64::try_from(lines.len()).ok().and_then(|len| len.checked_mul(2))
        .ok_or("Too many dialogue lines")?;
    let mut last_id = first_clip_id.checked_add(clip_count - 1).ok_or("No clip IDs left")?;
    let mut images = BTreeMap::new();
    for SynthesisLine { character: name, speaker: profile, .. } in &lines {
        if let Some(folder) = profile.portrait()
            && let std::collections::btree_map::Entry::Vacant(slot) = images.entry(folder)
        {
            slot.insert(lipsync::Images::from_directory(Path::new(folder), fps_num, fps_den)
                .map_err(|e| format!("{name} の立ち絵 ({folder}): {e}"))?);
        }
    }

    fs::create_dir(directory).map_err(|error| format!("Could not create a new audio directory: {error}"))?;
    let mut audio_dir = AudioDirectory { path: directory.to_owned(), wavs: Vec::with_capacity(lines.len()), keep: false };
    let result = (|| {
        let directory = directory.canonicalize().map_err(|error| format!("Could not locate audio directory: {error}"))?;
        audio_dir.path = directory.clone();
        let mut audio = Vec::with_capacity(lines.len());
        let mut captions = Vec::with_capacity(lines.len());
        let mut portraits: Option<Track> = None;
        let mut frame = frame;
        for (index, line) in lines.into_iter().enumerate() {
            let SynthesisLine { character, text, speaker, reading, custom_tuning, custom_style, pronounce, pronounce_spoken_text } = line;
            let wav = directory.join(format!("{:04}.wav", index + 1));
            let source = wav.to_str().ok_or("Audio path must be valid UTF-8")?.to_owned();
            let custom_reading = reading.is_some();
            let spoken = reading.unwrap_or_else(|| spoken_text(&text, &pronunciation).into_owned());
            let portrait = speaker.portrait().map(|folder| &images[folder]);
            let playback = speaker.defaults().map_or_else(Default::default, crate::voice_defaults::Defaults::playback);
            let synth_source = speaker.source();
            let (speaker, tuning) = speaker.settings();
            let effective = custom_tuning.with_defaults(tuning);
            let query = saved_query(pronounce.as_ref(), pronounce_spoken_text.as_deref(), &spoken);
            let synthesis = voice::synthesize(synth_source, &spoken, custom_reading, speaker, effective, &wav, portrait.is_some(), query)
                .map_err(|e| format!("{}行目（{character}）: {e}", index + 1))?;
            let intervals = synthesis.intervals;
            audio_dir.wavs.push(wav);
            let source_frames = synthesis.timing.frames(fps_num, fps_den)?;
            let timing = times.get(index).copied();
            if let Some((start, _)) = timing { frame = start; }
            let (duration_frames, playback, timed_duration) =
                subtitle_timing(source_frames, playback, timing, effective.additional_time, fps_num, fps_den)?;
            let id = first_clip_id + index as u64 * 2;
            let mut caption = crate::document::clip(id + 1, text, frame, duration_frames, ClipKind::Text);
            crate::caption_layout::style_dialogue(&mut caption, width, height);
            let name = format!("{character} ({} {speaker})", synth_source.engine.label());
            audio.push(Clip { portrait: None, voice: Some(crate::document::VoiceLine {
                source: synth_source.clone(),
                character, speaker, text: caption.name.clone(), spoken_text: spoken, custom_reading, custom_tuning,
                custom_style,
                timed_duration,
                tuning: (tuning != Default::default()).then_some(tuning),
                pronounce: synthesis.pronounce,
            }),
            source: Some(source), playback,
            ..crate::document::clip(id, name, frame, duration_frames, ClipKind::Audio) });
            if let Some(images) = portrait {
                let track_id = text_track_id.checked_add(1).ok_or("No track IDs left")?;
                let placement = lipsync::Placement::for_audio(&audio[index], fps_num, fps_den, last_id, track_id)?;
                let mut track = lipsync::dialogue(placement, images, -(width as f32 / 4.).min(1920.), intervals, source_frames)?;
                last_id = track.clips.last().unwrap().id;
                // Temporary owner until link_dialogue assigns project group IDs, even for simultaneous cues.
                if !times.is_empty() {
                    audio[index].group_id = Some(id);
                    for pose in &mut track.clips { pose.group_id = Some(id); }
                }
                if let Some(existing) = &mut portraits {
                    existing.clips.append(&mut track.clips);
                } else {
                    track.name = format!("{audio_track_name} · 立ち絵");
                    portraits = Some(track);
                }
            }
            captions.push(caption);
            frame = frame.checked_add(duration_frames).ok_or("Dialogue extends beyond the frame range")?;
        }
        let mut tracks = vec![
            Track { id: audio_track_id, name: audio_track_name.into(), kind: TrackKind::Audio, visible: true, muted: false,
                audio: Default::default(),
                color_argb: crate::document::DEFAULT_TRACK_COLOR, volume: 100.0, clips: audio },
            Track { id: text_track_id, name: text_track_name.into(), kind: TrackKind::Text, visible: true, muted: false,
                audio: Default::default(),
                color_argb: crate::document::DEFAULT_TRACK_COLOR, volume: 100.0, clips: captions },
        ];
        tracks.extend(portraits);
        Ok(tracks)
    })();
    match result {
        Ok(tracks) => Ok(PreparedScenario { tracks, audio: audio_dir, imported_captions: false }),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;

    #[test]
    fn audio_directory_is_removed_on_drop_unless_kept() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("svvm-scenario-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let names = root.join("speakers.json");
        fs::write(&names, r#"{" \t":1}"#).unwrap();
        assert!(speakers(&names).is_err());
        fs::write(&names, r#"{"A":{"style":2,"tuning":{"volume":-1}}}"#).unwrap();
        assert!(speakers(&names).unwrap_err().contains("volume"));
        fs::write(&names, r#"{"A":3,"B":{"style":2,"tuning":{"pitch":-0.05}}}"#).unwrap();
        let profiles = speakers(&names).unwrap();
        assert_eq!(profiles["A"].settings(), (3, Default::default()));
        assert_eq!(profiles["B"].settings(), (2, voice::VoiceTuning { pitch: Some(-0.05), ..Default::default() }));
        fs::remove_file(names).unwrap();
        let discarded = root.join("discarded");
        fs::create_dir(&discarded).unwrap();
        let wav = discarded.join("0001.wav");
        fs::write(&wav, b"wav").unwrap();
        drop(AudioDirectory { path: discarded.clone(), wavs: vec![wav.clone()], keep: false });
        assert!(!discarded.exists());

        let kept = root.join("kept");
        fs::create_dir(&kept).unwrap();
        let wav = kept.join("0001.wav");
        fs::write(&wav, b"wav").unwrap();
        drop(AudioDirectory { path: kept.clone(), wavs: vec![wav.clone()], keep: true });
        assert!(wav.exists());
        fs::remove_file(wav).unwrap();
        fs::remove_dir(kept).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

fn separate_overlaps(mut tracks: Vec<crate::document::Track>) -> Result<Vec<crate::document::Track>, String> {
    let mut ends = Vec::new();
    let mut lanes = std::collections::HashMap::new();
    for clip in &tracks[0].clips {
        let lane = ends.iter().position(|&end| end <= clip.start_frame).unwrap_or(ends.len());
        if lane == ends.len() { ends.push(0); }
        ends[lane] = clip.start_frame + clip.duration_frames;
        lanes.insert(clip.group_id, lane);
    }
    if ends.len() <= 1 { return Ok(tracks); }
    let count = tracks.len();
    for index in 0..count {
        let clips = std::mem::take(&mut tracks[index].clips);
        for lane in 1..ends.len() {
            let mut extra = tracks[index].clone();
            extra.id = extra.id.checked_add((lane * count) as u64).ok_or("No track IDs left")?;
            tracks.push(extra);
        }
        for clip in clips {
            let lane = clip.group_id.and_then(|group| lanes.get(&Some(group)).copied()).unwrap_or(0);
            let target = if lane == 0 { index } else { count + index * (ends.len() - 1) + lane - 1 };
            tracks[target].clips.push(clip);
        }
    }
    tracks.retain(|track| !track.clips.is_empty());
    Ok(tracks)
}

#[test]
fn unlinked_captions_stay_on_the_first_overlap_lane() {
    use crate::document::{clip, ClipKind, Track};
    let mut audio = Track::empty_layer(10);
    let mut captions = Track::empty_layer(11);
    for id in [1, 2] {
        let mut voice = clip(id, "voice", id - 1, 10, ClipKind::Audio);
        voice.group_id = Some(id);
        audio.clips.push(voice);
    }
    for id in [1, 2] {
        let mut caption = clip(id + 10, "caption", id - 1, 10, ClipKind::Text);
        caption.group_id = Some(id);
        captions.clips.push(caption);
    }
    captions.clips.push(clip(20, "plain", 0, 2, ClipKind::Text));
    let tracks = separate_overlaps(vec![audio, captions]).unwrap();
    assert_eq!(tracks[1].clips.iter().map(|clip| clip.name.as_str()).collect::<Vec<_>>(), ["caption", "plain"]);
    assert_eq!(tracks[3].clips.iter().map(|clip| clip.name.as_str()).collect::<Vec<_>>(), ["caption"]);
}

#[test]
fn overlapping_voices_keep_their_own_captions() {
    use crate::document::{clip, ClipKind, Track};
    let tracks = [ClipKind::Audio, ClipKind::Text].into_iter().enumerate().map(|(i, kind)| {
        let mut track = Track::empty_layer(10 + i as u64);
        for (id, start) in [(1, 0), (2, 1), (3, 2), (4, 10)] {
            let mut item = clip(id + 5 * i as u64, "test", start, 10, kind);
            item.group_id = Some(id);
            track.clips.push(item);
        }
        track
    }).collect();
    let tracks = separate_overlaps(tracks).unwrap();
    assert_eq!(tracks.len(), 6);
    for track in tracks {
        let expected = match (track.id - 10) / 2 { 0 => vec![1, 4], 1 => vec![2], _ => vec![3] };
        assert_eq!(track.clips.iter().map(|clip| clip.group_id.unwrap()).collect::<Vec<_>>(), expected);
    }
}

