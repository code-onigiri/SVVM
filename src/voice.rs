use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    net::Ipv6Addr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};


mod coeiroink;
mod engine;
mod irodori;
mod style_bert_vits2;
pub(crate) use engine::{Engine, Source};
const CURL_TIMEOUT: &str = "120";
const STATUS_MARKER: &str = "\n__VOICEVOX_HTTP_STATUS__:";
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceTuning {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intonation: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_phoneme_length: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_phoneme_length: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_length_scale: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_time: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub morphing_style_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub morphing_rate: Option<f32>,
}

fn tuning_value(field: &str) -> Result<Option<f32>, &'static str> {
    let field = field.trim();
    if field.is_empty() {
        Ok(None)
    } else {
        crate::input_number(field).map(Some).ok_or("音声の調整値は数値で入力してください。")
    }
}

impl VoiceTuning {
    pub(crate) fn with_morphing(mut self, [target, rate]: [&str; 2]) -> Result<Self, &'static str> {
        self.morphing_style_id = if target.trim().is_empty() { None } else {
            Some(crate::normalize_number(target.trim()).parse::<i32>()
                .map_err(|_| "モーフィング先のスタイルIDは整数で入力してください。")?)
        };
        self.morphing_rate = tuning_value(rate)?;
        self.validate().map_err(|_| "モーフィング先は−1（無効）か0以上、割合は0～100％です。")?;
        Ok(self)
    }

    pub(crate) fn with_additional_time(mut self, seconds: &str) -> Result<Self, &'static str> {
        self.additional_time = tuning_value(seconds)?;
        self.validate().map_err(|_| "余韻は−100000～100000秒で入力してください。")?;
        Ok(self)
    }

    pub(crate) fn with_timing(mut self, [pre, post, pause]: [&str; 3]) -> Result<Self, &'static str> {
        self.pre_phoneme_length = tuning_value(pre)?;
        self.post_phoneme_length = tuning_value(post)?;
        self.pause_length_scale = tuning_value(pause)?;
        self.validate().map_err(|_| "前後の無音は0～1.5秒、間の倍率は0～100です。")?;
        Ok(self)
    }

    pub(crate) fn from_fields([speed, pitch, intonation, volume]: [&str; 4]) -> Result<Self, &'static str> {
        let tuning = Self {
            speed: tuning_value(speed)?,
            pitch: tuning_value(pitch)?,
            intonation: tuning_value(intonation)?,
            volume: tuning_value(volume)?,
            ..Default::default()
        };
        tuning.validate().map_err(|_| "話速は0.5～2、音高は−0.15～0.15、抑揚と音量は0～2です。")?;
        Ok(tuning)
    }

    pub(crate) fn with_defaults(self, defaults: Self) -> Self {
        Self {
            speed: self.speed.or(defaults.speed),
            pitch: self.pitch.or(defaults.pitch),
            intonation: self.intonation.or(defaults.intonation),
            volume: self.volume.or(defaults.volume),
            pre_phoneme_length: self.pre_phoneme_length.or(defaults.pre_phoneme_length),
            post_phoneme_length: self.post_phoneme_length.or(defaults.post_phoneme_length),
            pause_length_scale: self.pause_length_scale.or(defaults.pause_length_scale),
            additional_time: self.additional_time.or(defaults.additional_time),
            morphing_style_id: self.morphing_style_id.or(defaults.morphing_style_id),
            morphing_rate: self.morphing_rate.or(defaults.morphing_rate),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.morphing_style_id.is_some_and(|id| id < -1) {
            return Err("morphing_style_id must be -1 or a nonnegative style ID".into());
        }
        for (name, value, min, max) in [
            ("speed", self.speed, 0.5, 2.0),
            ("pitch", self.pitch, -0.15, 0.15),
            ("intonation", self.intonation, 0.0, 2.0),
            ("volume", self.volume, 0.0, 2.0),
            ("pre_phoneme_length", self.pre_phoneme_length, 0.0, 1.5),
            ("post_phoneme_length", self.post_phoneme_length, 0.0, 1.5),
            ("pause_length_scale", self.pause_length_scale, 0.0, 100.0),
            ("additional_time", self.additional_time, -100_000.0, 100_000.0),
            ("morphing_rate", self.morphing_rate, 0.0, 100.0),
        ] {
            if let Some(value) = value {
                if !value.is_finite() || !(min..=max).contains(&value) {
                    return Err(format!("{name} must be between {min} and {max}"));
                }
            }
        }
        Ok(())
    }
}

pub(crate) struct Synthesis {
    pub(crate) intervals: Option<crate::lipsync::Intervals>,
    pub(crate) pronounce: Option<serde_json::Value>,
}

pub(crate) fn synthesize(
    source: &Source, text: &str, custom_reading: bool, speaker: u32, tuning: VoiceTuning, output: &Path,
    lipsync: bool, audio_query: Option<&serde_json::Value>,
) -> Result<Synthesis, String> {
    with_synthesized_wav(source, text, custom_reading, speaker, tuning, output, audio_query, |temporary, query| {
        fs::hard_link(temporary, output)
            .map_err(|error| format!("Could not install synthesized audio without overwriting output: {error}"))?;
        Ok(Synthesis {
            // AivisSpeech moras carry pronunciation but their durations are dummy zeros.
            intervals: if lipsync && source.engine == Engine::Voicevox {
                query.as_ref().and_then(|q| crate::lipsync::voicevox_intervals(&q.to_string()))
            } else { None },
            pronounce: query.map(|q| serde_json::json!({"AudioQuery":q})),
        })
    })
}

pub(crate) fn audition(
    source: &Source, text: &str, custom_reading: bool, speaker: u32, tuning: VoiceTuning, audio_query: Option<&serde_json::Value>,
) -> Result<File, String> {
    with_synthesized_wav(source, text, custom_reading, speaker, tuning,
        &std::env::temp_dir().join("svvm-preview.wav"), audio_query, |temporary, _| {
            File::open(temporary).map_err(|error| format!("試聴用の音声を開けません: {error}"))
        })
}

// An accent mark distinguishes VOICEVOX kana notation from an ordinary reading.
fn accent_kana(text: &str) -> Option<String> {
    if !text.contains(['\'', '’']) || !text.chars().all(|c| matches!(c,
        'ぁ'..='ゖ' | 'ァ'..='ヺ' | 'ー' | '\'' | '’' | '/' | '／' | '_' | '＿' | '、' | '？')) {
        return None;
    }
    Some(text.chars().map(|c| match c {
        '’' => '\'', '／' => '/', '＿' => '_',
        'ぁ'..='ゖ' => char::from_u32(c as u32 + 0x60).unwrap(),
        _ => c,
    }).collect())
}


fn with_synthesized_wav<T>(
    source: &Source, text: &str, custom_reading: bool, speaker: u32, tuning: VoiceTuning,
    output: &Path, audio_query: Option<&serde_json::Value>,
    consume: impl FnOnce(&Path, Option<serde_json::Value>) -> Result<T, String>,
) -> Result<T, String> {
    source.validate()?;
    tuning.validate()?;
    let engine = source.engine;
    if engine != Engine::Voicevox && tuning.morphing_style_id.is_some_and(|id| id >= 0) {
        return Err(format!("{} ではモーフィングを無効にしてください。", engine.label()));
    }
    let base = if engine == Engine::Plugin { String::new() } else { engine.base_url()? };
    let (temporary, _file) = temporary_file(output)?;
    let result = (|| {
        let query = if engine.is_voicevox_api() {
            compatible_synthesis(engine, &base, text, custom_reading, speaker, tuning, audio_query, &temporary)?
        } else if engine == Engine::Plugin {
            plugin_synthesize(source, text, speaker, tuning, &temporary)?;
            None
        } else {
            let run = match engine {
                Engine::Coeiroink => coeiroink::synthesize,
                Engine::StyleBertVits2 => style_bert_vits2::synthesize,
                Engine::Irodori => irodori::synthesize,
                _ => unreachable!(),
            };
            run(&base, source, speaker, text, tuning, &temporary)?;
            None
        };
        parse_wav(&temporary)?;
        consume(&temporary, query)
    })();
    let _ = fs::remove_file(&temporary);
    result.map_err(|e| format!("{}: {e}", engine.label()))
}

pub(crate) fn compatible_query(
    engine: Engine, base_url: &str, text: &str, custom_reading: bool, speaker: u32, tuning: VoiceTuning,
    audio_query: Option<&serde_json::Value>,
) -> Result<serde_json::Value, String> {
    // AivisSpeech's kana contains ordinary text, not VOICEVOX accent notation.
    let aivis = engine == Engine::AivisSpeech;
    let mut data = if let Some(query) = audio_query {
        query.clone()
    } else {
        let kana = (custom_reading && !aivis).then(|| accent_kana(text)).flatten();
        let url = format!("{base_url}/audio_query?text={}&speaker={speaker}",
            form_encode(if kana.is_some() { "" } else { text }));
        let response = curl("POST", &url, None, None)?;
        let (query, status) = response_status(&response)?;
        ensure_success(status, "audio query", query)?;
        let mut data: serde_json::Value = serde_json::from_str(query).map_err(|e| format!("Invalid audio query: {e}"))?;
        if let Some(kana) = kana {
            let url = format!("{base_url}/accent_phrases?text={}&speaker={speaker}&is_kana=true", form_encode(&kana));
            let response = curl("POST", &url, None, None)?;
            let (phrases, status) = response_status(&response)?;
            ensure_success(status, "accent phrases", phrases)?;
            if !data.is_object() { return Err("Invalid audio query".into()); }
            data["accent_phrases"] = serde_json::from_str(phrases).map_err(|e| format!("Invalid accent phrases: {e}"))?;
            data["kana"] = kana.into();
        }
        data
    };
    validate_compatible_query(engine, &data)?;
    apply_tuning(&mut data, tuning)?;
    Ok(data)
}

pub(crate) fn validate_compatible_query(engine: Engine, query: &serde_json::Value) -> Result<(), String> {
    if engine == Engine::AivisSpeech && let Some(value) = query.get("tempoDynamicsScale")
        && !value.as_f64().is_some_and(|n| (0.0..=2.0).contains(&n)) {
        return Err("Invalid AivisSpeech tempoDynamicsScale".into());
    }
    crate::ymmp_voice::validate_query(query)
}

fn compatible_synthesis(
    engine: Engine, base_url: &str, text: &str, custom_reading: bool, speaker: u32, tuning: VoiceTuning,
    audio_query: Option<&serde_json::Value>, output: &Path,
) -> Result<Option<serde_json::Value>, String> {
    let data = compatible_query(engine, base_url, text, custom_reading, speaker, tuning, audio_query)?;
    let target = tuning.morphing_style_id.filter(|&id| id >= 0);
    let url = if let Some(target) = target {
        let rate = tuning.morphing_rate.unwrap_or(50.) / 100.;
        format!("{base_url}/synthesis_morphing?base_speaker={speaker}&target_speaker={target}&morph_rate={rate}")
    } else {
        format!("{base_url}/synthesis?speaker={speaker}")
    };
    request_wav(&url, Some(&data.to_string()), output).map_err(|e| match target {
        Some(target) => format!("モーフィング（{speaker} → {target}）に失敗しました。スタイルの組み合わせを確認してください。{e}"),
        None => e,
    })?;
    Ok(Some(data))
}

fn request_wav(url: &str, body: Option<&str>, output: &Path) -> Result<(), String> {
    let response = curl("POST", url, body, Some(output))?;
    let (_, status) = response_status(&response)?;
    if !(200..300).contains(&status) {
        ensure_success(status, "synthesis", &fs::read_to_string(output).unwrap_or_default())?;
    }
    Ok(())
}

fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let response = curl("GET", url, None, None)?;
    let (body, status) = response_status(&response)?;
    ensure_success(status, "話者一覧", body)?;
    serde_json::from_str(body).map_err(|e| format!("話者一覧を読み込めません：{e}"))
}

pub fn duration_frames(path: &Path, fps_num: u32, fps_den: u32) -> Result<u64, String> {
    if fps_num == 0 || fps_den == 0 {
        return Err("Frame rate numerator and denominator must be nonzero".into());
    }
    let (samples, sample_rate) = parse_wav(path)?;
    let numerator = u128::from(samples)
        .checked_mul(u128::from(fps_num))
        .ok_or_else(|| "WAV duration overflow".to_owned())?;
    let denominator = u128::from(sample_rate)
        .checked_mul(u128::from(fps_den))
        .ok_or_else(|| "WAV duration overflow".to_owned())?;
    let frames = numerator
        .checked_add(denominator - 1)
        .ok_or_else(|| "WAV duration overflow".to_owned())?
        / denominator;
    u64::try_from(frames).map_err(|_| "WAV duration exceeds frame range".into())
}

fn validate_base_url(base_url: &str) -> Result<String, String> {
    let Some((scheme, rest)) = base_url.split_once("://") else {
        return Err("must be an absolute http:// or https:// URL".into());
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || rest.is_empty()
        || rest.bytes().any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control() || byte == b'\\')
        || rest.contains('?')
        || rest.contains('#')
        || rest.contains('@')
    {
        return Err("must be an absolute http:// or https:// URL without credentials, query, or fragment".into());
    }
    let authority = rest.split('/').next().unwrap_or_default();
    let host_port = if authority.starts_with('[') {
        let end = authority.find(']').ok_or("has an invalid IPv6 host")?;
        authority[1..end]
            .parse::<Ipv6Addr>()
            .map_err(|_| "has an invalid IPv6 host")?;
        let suffix = &authority[end + 1..];
        if !suffix.is_empty() && !suffix.starts_with(':') {
            return Err("has an invalid host".into());
        }
        suffix.strip_prefix(':')
    } else {
        let mut parts = authority.split(':');
        let host = parts.next().unwrap_or_default();
        if host.is_empty()
            || !host.split('.').all(|label| {
                !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
            || parts.clone().count() > 1
        {
            return Err("has an invalid host".into());
        }
        parts.next()
    };
    if authority.is_empty() || host_port.is_some_and(|port| port.is_empty() || port.parse::<u16>().is_err()) {
        return Err("has an invalid host or port".into());
    }
    Ok(base_url.trim_end_matches('/').to_owned())
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Speaker {
    #[serde(skip_deserializing)]
    pub source: Source,
    pub name: String,
    pub styles: Vec<Style>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Style {
    pub id: u32,
    pub name: String,
    #[serde(skip_serializing)]
    r#type: Option<String>,
}

fn local_api(base: &str) -> bool {
    let Some((_, rest)) = base.split_once("://") else { return false };
    let authority = rest.split('/').next().unwrap_or_default();
    matches!(authority, "127.0.0.1" | "localhost" | "[::1]")
        || authority.rsplit_once(':').is_some_and(|(host, port)| {
            matches!(host, "127.0.0.1" | "localhost" | "[::1]") && port.parse::<u16>().is_ok()
        })
}

pub(crate) fn local_speaker_status(engine: Engine) -> &'static str {
    let Ok(base) = engine.base_url() else { return "接続先の設定エラー" };
    if !local_api(&base) { return "外部接続先（確認対象外）"; }
    match speakers_at(engine, &base) {
        Ok(list) if !list.is_empty() => "話者を取得済み",
        Ok(_) => "話者なし",
        Err(_) => "話者を取得できません",
    }
}

pub(crate) fn speakers(engine: Engine) -> Result<Vec<Speaker>, String> {
    if engine == Engine::Plugin { return plugin_speakers(); }
    speakers_at(engine, &engine.base_url()?)
}

fn speakers_at(engine: Engine, base: &str) -> Result<Vec<Speaker>, String> {
    let result = (|| match engine {
        Engine::Coeiroink => coeiroink::speakers(base),
        Engine::StyleBertVits2 => style_bert_vits2::speakers(base),
        Engine::Irodori => irodori::speakers(base),
        Engine::Plugin => unreachable!(),
        _ => {
            let response = curl("GET", &format!("{base}/speakers"), None, None)?;
            let (body, status) = response_status(&response)?;
            ensure_success(status, "話者一覧", body)?;
            let mut speakers = parse_speakers(body)?;
            for speaker in &mut speakers { speaker.source.engine = engine; }
            Ok(speakers)
        }
    })();
    result.map_err(|e| format!("{}: {e}", engine.label()))
}

fn parse_speakers(body: &str) -> Result<Vec<Speaker>, String> {
    let mut speakers: Vec<Speaker> = serde_json::from_str(body)
        .map_err(|e| format!("話者一覧を読み込めません：{e}"))?;
    for speaker in &mut speakers {
        // VOICEVOX 0.26 reports talk styles that also stream as "streaming_talk".
        speaker.styles.retain(|s| s.r#type.as_deref().is_none_or(|kind| matches!(kind, "talk" | "streaming_talk")));
    }
    speakers.retain(|speaker| !speaker.styles.is_empty());
    if speakers.is_empty() { return Err("読み上げ用の話者がありません。".into()); }
    Ok(speakers)
}

fn plugin_speakers() -> Result<Vec<Speaker>, String> {
    let mut result = Vec::new();
    for plugin in crate::plugins::registry::list()? {
        if !plugin.enabled || !plugin.manifest.voice { continue; }
        let Some(command) = plugin.manifest.commands.iter().find(|command| command.id == "voice" && command.kind == "external") else { continue };
        let response = crate::plugins::run(&plugin, command, &serde_json::json!({
            "api_version": 1, "command": "voice", "action": "speakers",
        }))?;
        let entries = response.get("speakers").and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("プラグイン {} の話者一覧が不正です。", plugin.manifest.plugin.name))?;
        for entry in entries {
            let name = entry.get("name").and_then(serde_json::Value::as_str).ok_or("プラグイン話者名が不正です。")?;
            let voice = entry.get("voice").and_then(serde_json::Value::as_str).ok_or("プラグイン話者IDが不正です。")?;
            let style = entry.get("style").and_then(serde_json::Value::as_u64)
                .and_then(|style| u32::try_from(style).ok()).ok_or("プラグイン話者スタイルが不正です。")?;
            if name.is_empty() || voice.is_empty() || [name, voice].iter().any(|s| s.chars().any(char::is_control)) {
                return Err("プラグイン話者名またはIDが不正です。".into());
            }
            result.push(Speaker {
                source: Source { engine: Engine::Plugin, model: plugin.manifest.plugin.id.clone(), voice: voice.into() },
                name: format!("{} / {name}", plugin.manifest.plugin.name),
                styles: vec![Style { id: style, name: format!("{name}（{style}）"), r#type: None }],
            });
        }
    }
    if result.is_empty() { return Err("有効な音声プラグインに話者がありません。".into()); }
    Ok(result)
}

fn plugin_synthesize(source: &Source, text: &str, style: u32, tuning: VoiceTuning, output: &Path) -> Result<(), String> {
    let plugin = crate::plugins::registry::list()?.into_iter()
        .find(|plugin| plugin.enabled && plugin.manifest.voice && plugin.manifest.plugin.id == source.model)
        .ok_or_else(|| format!("有効な音声プラグインが見つかりません: {}", source.model))?;
    let command = plugin.manifest.commands.iter().find(|command| command.id == "voice" && command.kind == "external")
        .ok_or("音声プラグインの voice コマンドが見つかりません。")?;
    let parent = fs::canonicalize(output.parent().unwrap_or(Path::new(".")))
        .map_err(|error| format!("一時出力先を解決できません: {error}"))?;
    let absolute_output = parent.join(output.file_name().ok_or("一時出力パスが不正です。")?);
    crate::plugins::run(&plugin, command, &serde_json::json!({
        "api_version": 1, "command": "voice", "action": "synthesize",
        "text": text, "voice": source.voice, "style": style, "tuning": tuning, "output": absolute_output,
    }))?;
    Ok(())
}

pub(crate) fn speaker_styles(source: &Source, style: u32) -> Result<Vec<(u32, String)>, String> {
    let speaker = speakers(source.engine)?.into_iter().find(|s| {
        (source.model.is_empty() || s.source.model == source.model)
            && (source.voice.is_empty() || s.source.voice == source.voice)
            && (source.engine != Engine::StyleBertVits2 || s.source.model == if source.model.is_empty() { "0" } else { &source.model })
            && s.styles.iter().any(|v| v.id == style)
    }).ok_or_else(|| format!("{} にスタイルID {style} の話者が見つかりません。", source.engine.label()))?;
    Ok(speaker.styles.into_iter().map(|s| {
        (s.id, format!("{} / {}（{}）", speaker.name, s.name, s.id))
    }).collect())
}

pub(crate) fn morphing_styles(source: &Source, base: u32) -> Result<Vec<(u32, String)>, String> {
    if source.engine != Engine::Voicevox { return Err("モーフィングはVOICEVOX専用です。".into()); }
    let url = format!("{}/morphable_targets", source.engine.base_url()?);
    let response = curl("POST", &url, Some(&format!("[{base}]")), None)?;
    let (body, status) = response_status(&response)?;
    ensure_success(status, "VOICEVOX モーフィング対象", body)?;
    permitted_styles(body, speakers(source.engine)?)
}

fn permitted_styles(body: &str, speakers: Vec<Speaker>) -> Result<Vec<(u32, String)>, String> {
    #[derive(Deserialize)]
    struct Target { is_morphable: bool }
    let [targets]: [std::collections::HashMap<u32, Target>; 1] = serde_json::from_str(body)
        .map_err(|e| format!("モーフィング対象を読み込めません：{e}"))?;
    let mut choices = Vec::new();
    for speaker in speakers {
        for style in speaker.styles {
            if targets.get(&style.id).is_some_and(|target| target.is_morphable) {
                choices.push((style.id, format!("{} / {}（{}）", speaker.name, style.name, style.id)));
            }
        }
    }
    if choices.is_empty() { return Err("このスタイルに混ぜられる音声はありません。".into()); }
    Ok(choices)
}

fn curl(method: &str, url: &str, body: Option<&str>, output: Option<&Path>) -> Result<String, String> {
    let mut command = Command::new("curl");
    command.args([
        "--disable",
        "--globoff",
        "--noproxy",
        "*",
        "--request",
        method,
        "--silent",
        "--show-error",
        "--connect-timeout",
        "5",
        "--max-time",
        CURL_TIMEOUT,
        "--write-out",
        concat!("\n__VOICEVOX_HTTP_STATUS__:", "%{http_code}"),
    ]);
    if method == "GET" || url.ends_with("/morphable_targets") {
        command.args(["--max-filesize", "4194304", "--max-time", "10"]);
    }
    if let Some(path) = output {
        command.args(["--output", path.to_str().ok_or("Output path is not valid UTF-8")?]);
    }
    if body.is_some() {
        command.args(["--header", "Content-Type: application/json", "--data-binary", "@-"]);
    }
    command.arg(url);
    let mut child = command
        .stdin(if body.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start curl: {error}"))?;
    if let Some(body) = body {
        child
            .stdin
            .take()
            .expect("curl stdin is piped")
            .write_all(body.as_bytes())
            .map_err(|error| format!("Could not send speech request: {error}"))?;
    }
    let result = child
        .wait_with_output()
        .map_err(|error| format!("Could not wait for speech response: {error}"))?;
    if result.status.code() == Some(7) {
        return Err(format!("音声合成エンジンに接続できません。起動状態と接続先を確認してください: {}", url.split('?').next().unwrap()));
    }
    if !result.status.success() {
        return Err(format!(
            "curl failed{}",
            if result.stderr.is_empty() {
                String::new()
            } else {
                format!(": {}", String::from_utf8_lossy(&result.stderr).trim())
            }
        ));
    }
    String::from_utf8(result.stdout).map_err(|error| format!("Engine returned non-UTF-8 response: {error}"))
}

fn response_status(response: &str) -> Result<(&str, u16), String> {
    let (body, status) = response
        .rsplit_once(STATUS_MARKER)
        .ok_or_else(|| "Response did not include an HTTP status".to_owned())?;
    let status = status
        .trim()
        .parse::<u16>()
        .map_err(|_| "Engine returned an invalid HTTP status".to_owned())?;
    Ok((body, status))
}

fn ensure_success(status: u16, operation: &str, body: &str) -> Result<(), String> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(format!("{operation} failed with HTTP {status}: {}", body.trim()))
    }
}

fn apply_tuning(query: &mut serde_json::Value, tuning: VoiceTuning) -> Result<(), String> {
    let query = query
        .as_object_mut()
        .ok_or_else(|| "VOICEVOX audio query was not an object".to_owned())?;
    query.insert("pauseLength".into(), serde_json::Value::Null);
    for (field, value, default) in [
        ("speedScale", tuning.speed, 1.0),
        ("pitchScale", tuning.pitch, 0.0),
        ("intonationScale", tuning.intonation, 1.0),
        ("volumeScale", tuning.volume, 1.0),
        ("prePhonemeLength", tuning.pre_phoneme_length, 0.1),
        ("postPhonemeLength", tuning.post_phoneme_length, 0.1),
        ("pauseLengthScale", tuning.pause_length_scale, 1.0),
    ] {
        query.insert(field.into(), value.unwrap_or(default).into());
    }
    Ok(())
}

fn form_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'*') {
            encoded.push(char::from(byte));
        } else if byte == b' ' {
            encoded.push('+');
        } else {
            use std::fmt::Write as _;
            write!(encoded, "%{byte:02X}").expect("writing to String cannot fail");
        }
    }
    encoded
}

fn temporary_file(output: &Path) -> Result<(PathBuf, File), String> {
    let parent = output.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = output
        .file_name()
        .ok_or_else(|| "Output path must name a file".to_owned())?;
    for _ in 0..100 {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = name.to_os_string();
        temp_name.push(format!(".voicevox-{}-{id}.tmp.wav", std::process::id()));
        let path = parent.join(temp_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Could not create temporary audio file: {error}")),
        }
    }
    Err("Could not allocate a unique temporary audio file".into())
}

fn parse_wav(path: &Path) -> Result<(u64, u32), String> {
    let bytes = fs::read(path).map_err(|error| format!("Could not read WAV file: {error}"))?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Invalid WAV: missing RIFF/WAVE header".into());
    }
    let riff_end = 8usize
        .checked_add(read_u32(&bytes, 4)? as usize)
        .filter(|&end| end <= bytes.len() && end >= 12)
        .ok_or_else(|| "Invalid WAV: truncated RIFF data".to_owned())?;
    let mut offset = 12usize;
    let mut format = None;
    let mut data = None;
    while offset < riff_end {
        if riff_end - offset < 8 {
            return Err("Invalid WAV: truncated chunk header".into());
        }
        let size = read_u32(&bytes, offset + 4)? as usize;
        let start = offset + 8;
        let end = start
            .checked_add(size)
            .filter(|&end| end <= riff_end)
            .ok_or_else(|| "Invalid WAV: truncated chunk".to_owned())?;
        match &bytes[offset..offset + 4] {
            b"fmt " => {
                if size < 16 {
                    return Err("Invalid WAV: short format chunk".into());
                }
                format = Some((
                    read_u16(&bytes, start)?,
                    read_u16(&bytes, start + 2)?,
                    read_u32(&bytes, start + 4)?,
                    read_u32(&bytes, start + 8)?,
                    read_u16(&bytes, start + 12)?,
                    read_u16(&bytes, start + 14)?,
                ));
            }
            b"data" => data = Some(size),
            _ => {}
        }
        offset = end + (size & 1);
        if offset > riff_end {
            return Err("Invalid WAV: missing chunk padding".into());
        }
    }
    let Some((encoding, channels, sample_rate, byte_rate, block_align, bits)) = format else {
        return Err("Invalid WAV: missing format chunk".into());
    };
    let Some(data_size) = data else {
        return Err("Invalid WAV: missing data chunk".into());
    };
    // scipy.io.wavfile (Style-Bert-VITS2) can return IEEE float audio.
    if channels == 0 || sample_rate == 0 || !matches!((encoding, bits), (1, 8 | 16 | 24 | 32) | (3, 32)) {
        return Err("Invalid WAV: expected PCM or float32 audio".into());
    }
    let expected_align = u32::from(channels) * u32::from(bits) / 8;
    let expected_byte_rate = sample_rate
        .checked_mul(expected_align)
        .ok_or_else(|| "Invalid WAV: PCM byte rate overflow".to_owned())?;
    if u32::from(block_align) != expected_align || byte_rate != expected_byte_rate {
        return Err("Invalid WAV: inconsistent PCM format".into());
    }
    if data_size == 0 || data_size % usize::from(block_align) != 0 {
        return Err("Invalid WAV: empty or incomplete PCM data".into());
    }
    Ok(((data_size / usize::from(block_align)) as u64, sample_rate))
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "Invalid WAV: truncated field".to_owned())?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "Invalid WAV: truncated field".to_owned())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_accented_readings_without_reinterpreting_prose() {
        assert_eq!(accent_kana("ずんだ’／モン’").as_deref(), Some("ズンダ'/モン'"));
        assert_eq!(accent_kana("ズンダモン"), None);
        assert_eq!(accent_kana("Don't"), None);
    }

    fn wav() -> Vec<u8> {
        let mut wav = b"RIFF\0\0\0\0WAVEJUNK\x03\0\0\0abc\0fmt \x10\0\0\0\x01\0\x01\0\xE8\x03\0\0\xD0\x07\0\0\x02\0\x10\0data\x04\0\0\0\0\0\0\0".to_vec();
        let size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        wav
    }
    
    #[test]
    fn duration_accepts_extra_chunks_and_rejects_truncation() {
        let mut path = std::env::temp_dir();
        path.push(format!("svvm-voice-test-{}.wav", std::process::id()));
        fs::write(&path, wav()).unwrap();
        assert_eq!(duration_frames(&path, 30, 1).unwrap(), 1);
        let mut truncated = wav();
        truncated.pop();
        fs::write(&path, truncated).unwrap();
        assert!(duration_frames(&path, 30, 1).is_err());
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn style_choices_use_engine_identity_and_only_spoken_styles() {
        let body = r#"[{"name":"A","styles":[{"id":0,"name":"普通"}]},
            {"name":"B","styles":[{"id":1,"name":"柔らかい"},{"id":3,"name":"普通","type":"talk"},
            {"id":8,"name":"歌","type":"sing"},{"id":9,"name":"ささやき","type":"streaming_talk"}]}]"#;
        let speakers = parse_speakers(body).unwrap();
        assert_eq!(speakers[0].styles[0].id, 0);
        assert_eq!(speakers[1].name, "B");
        assert_eq!(speakers[1].styles.iter().map(|s| (s.id, s.name.as_str())).collect::<Vec<_>>(),
            [(1, "柔らかい"), (3, "普通"), (9, "ささやき")]);
        assert!(parse_speakers(r#"[{"name":"A","styles":[{"id":8,"name":"歌","type":"sing"}]}]"#).is_err());
        assert!(parse_speakers("{}").is_err());
    }

    #[test]
    fn morphing_only_offers_explicitly_allowed_talk_styles() {
        let speakers = || parse_speakers(r#"[{"name":"A","styles":[{"id":1,"name":"普通"},{"id":2,"name":"声"}]},
            {"name":"B","styles":[{"id":3,"name":"低音"},{"id":4,"name":"歌","type":"sing"}]}]"#).unwrap();
        let targets = r#"[{"1":{"is_morphable":false},"3":{"is_morphable":true},"4":{"is_morphable":true}}]"#;
        assert_eq!(permitted_styles(targets, speakers()).unwrap(), [(3, "B / 低音（3）".to_owned())]);
        assert!(permitted_styles("[{}]", speakers()).is_err());
        assert!(permitted_styles("[]", speakers()).is_err());
    }

    #[test]
    fn setup_only_queries_local_engine_endpoints() {
        for url in ["http://localhost:50021", "http://127.0.0.1/path", "http://[::1]:8088/api"] {
            assert!(local_api(url));
        }
        for url in ["https://localhost.example:50021", "http://example.org/127.0.0.1", "http://127.0.0.1.example", "http://[::10]"] {
            assert!(!local_api(url));
        }
    }

    #[test]
    fn engine_base_url_validates_without_connecting() {
        assert_eq!(validate_base_url("https://voice.example:50021/api/").unwrap(), "https://voice.example:50021/api");
        assert!(validate_base_url("ftp://voice.example").is_err());
        assert!(validate_base_url("http://").is_err());
        assert!(validate_base_url("http://user@voice.example").is_err());
        assert!(validate_base_url("http://voice.example/path?query").is_err());
        assert!(validate_base_url("http://[not-ipv6]").is_err());
    }

    #[test]
    fn tuning_fields_parse_and_override_defaults_individually() {
        let tuning = VoiceTuning::from_fields(["", "0", "1.25", ""]).unwrap()
            .with_defaults(VoiceTuning {
                speed: Some(1.5),
                pitch: Some(0.05),
                intonation: Some(0.75),
                volume: Some(0.8),
                ..Default::default()
            });
        assert_eq!(tuning, VoiceTuning {
            speed: Some(1.5),
            pitch: Some(0.0),
            intonation: Some(1.25),
            volume: Some(0.8),
            ..Default::default()
        });
        assert_eq!(VoiceTuning::from_fields(["１", "−０．１", "", ""]).unwrap().pitch, Some(-0.1));
        assert!(VoiceTuning::from_fields(["bad", "", "", ""]).is_err());
        assert!(VoiceTuning::from_fields(["0", "", "", ""]).is_err());
        assert!(VoiceTuning::from_fields(["2.1", "", "", ""]).is_err());
    }

    #[test]
    fn morphing_overrides_can_disable_a_character_default() {
        let profile = VoiceTuning::default().with_morphing(["１", "75"]).unwrap();
        let disabled = VoiceTuning::default().with_morphing(["−１", ""]).unwrap().with_defaults(profile);
        assert_eq!(disabled.morphing_style_id, Some(-1));
        assert_eq!(disabled.morphing_rate, Some(75.));
        assert_eq!(profile.with_morphing(["", ""]).unwrap(), VoiceTuning::default());
        for invalid in [["-2", ""], ["1.5", ""], ["2", "-1"], ["1", "101"]] {
            assert!(profile.with_morphing(invalid).is_err());
        }
    }

    #[test]
    fn dialogue_timing_overrides_preserve_pitch_and_clear_fixed_pause() {
        let base = VoiceTuning::from_fields(["", "0.1", "", ""]).unwrap();
        let tuned = base.with_timing(["０．２５", "1.5", "0"]).unwrap();
        let mut query = serde_json::json!({"pauseLength": 0.3});
        apply_tuning(&mut query, tuned).unwrap();
        assert_eq!(query["prePhonemeLength"], 0.25);
        assert_eq!(query["postPhonemeLength"], 1.5);
        assert_eq!(query["pauseLengthScale"], 0.);
        assert_eq!(query.get("pauseLength"), Some(&serde_json::Value::Null));
        assert_eq!(tuned.with_timing(["", "", ""]).unwrap(), base);
        assert!(base.with_timing(["0", "0", "100"]).is_ok());
        for invalid in [["-0.1", "", ""], ["", "1.51", ""], ["", "", "101"], ["", "", "abc"]] {
            assert!(base.with_timing(invalid).is_err());
        }
    }

    #[test]
    fn cleared_tuning_resets_engine_values_without_discarding_pronunciation_edits() {
        let mut query = serde_json::json!({
            "speedScale": 1.5,
            "pitchScale": 0.05,
            "intonationScale": 0.8,
            "volumeScale": 0.75,
            "prePhonemeLength": 0.5,
            "postPhonemeLength": 0.4,
            "pauseLengthScale": 2.0,
            "pauseLength": 0.3,
            "accent_phrases": [{"moras": [{"pitch": 5.7}]}]
        });
        apply_tuning(
            &mut query,
            VoiceTuning {
                speed: Some(1.5),
                pitch: None,
                intonation: None,
                volume: Some(0.75),
                pre_phoneme_length: Some(0.5),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(query["speedScale"], 1.5);
        assert_eq!(query["pitchScale"], 0.0);
        assert_eq!(query["intonationScale"], 1.0);
        assert_eq!(query["volumeScale"], 0.75);
        assert_eq!(query["prePhonemeLength"], 0.5);
        apply_tuning(&mut query, VoiceTuning::default()).unwrap();
        assert_eq!(query["speedScale"], 1.0);
        assert_eq!(query["pitchScale"], 0.0);
        assert_eq!(query["intonationScale"], 1.0);
        assert_eq!(query["volumeScale"], 1.0);
        assert_eq!(query["prePhonemeLength"], 0.1_f32);
        assert_eq!(query["postPhonemeLength"], 0.1_f32);
        assert_eq!(query["pauseLengthScale"], 1.0);
        assert_eq!(query["pauseLength"], serde_json::Value::Null);
        assert_eq!(query["accent_phrases"], serde_json::json!([{"moras": [{"pitch": 5.7}]}]));
 

        assert!(VoiceTuning { speed: Some(2.1), ..Default::default() }.validate().is_err());
        assert!(VoiceTuning { pitch: Some(f32::NAN), ..Default::default() }.validate().is_err());
    }
}
