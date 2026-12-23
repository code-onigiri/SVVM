use super::{Gallery, file_button, schedule_autosave, selected_clip_in_project};
use crate::{
    document::{ClipKind, EditCommand},
    subtitles,
};
use dynamic_aero2_for_gpui::{
    Palette,
    text_input::{TextInput, TextInputEvent},
};
use gpui::{Context, Entity, Focusable, IntoElement, Subscription, Window, div, prelude::*, px};
use std::{
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
#[path = "transcribe_range.rs"]
mod range_edit;
use range_edit::Action;

pub(super) struct Edit {
    source: PathBuf,
    clip_id: u64,
    language: (Entity<TextInput>, Subscription),
    model: (Entity<TextInput>, Subscription),
    filter: Entity<TextInput>,
    _filter_subscription: gpui::Subscription,
    busy: bool,
    error: Option<String>,
    review: Option<Vec<ReviewCue>>,
    audition: Option<gpui::Task<()>>,
    generation: u64,
    waveform: Option<(crate::export_range::FrameRange, Vec<f32>)>,
    selected: usize,
}

struct ReviewCue {
    cue: subtitles::Cue,
    included: bool,
    input: Entity<TextInput>,
    matched: bool,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view)
        .filter(|(_, clip)| matches!(clip.kind, ClipKind::Audio | ClipKind::Video))
    else {
        view.status = "音声または動画クリップを選択してください";
        cx.notify();
        return;
    };
    let Some(source) = clip
        .source
        .as_deref()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        view.status = "選択したクリップの音声ファイルが見つかりません";
        cx.notify();
        return;
    };
    let clip_id = clip.id;
    let theme = view.theme;
    let language = cx.new(|cx| TextInput::new("ja", theme, cx));
    let model = cx.new(|cx| TextInput::new("tiny", theme, cx));
    let subscribe = |input: &Entity<TextInput>, cx: &mut Context<Gallery>| {
        cx.subscribe_in(input, window, |view, _, event, window, cx| {
            if matches!(event, TextInputEvent::Cancel) {
                cancel(view, window, cx);
            }
        })
    };
    let language_sub = subscribe(&language, cx);
    let model_sub = subscribe(&model, cx);
    window.focus(&language.read(cx).focus_handle(cx));
    view.open_menu = None;
    let filter = cx.new(|cx| TextInput::new("", theme, cx).with_placeholder("発話を検索"));
    let filter_subscription = cx.observe(&filter, |_, _, cx| cx.notify());
    view.transcribe = Some(Edit {
        source,
        clip_id,
        language: (language, language_sub),
        model: (model, model_sub),
        filter,
        _filter_subscription: filter_subscription,
        busy: false,
            error: None,
            review: None,
            audition: None,
            generation: view.autosave_generation,
            waveform: None,
            selected: 0,
        });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.transcribe.as_ref().is_some_and(|edit| edit.busy) {
        return;
    }
    view.transcribe = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn run_transcription(
    clip_id: u64,
    language: &str,
    model: &str,
    mut project: crate::document::Project,
) -> Result<(Vec<subtitles::Cue>, crate::export_range::FrameRange, Vec<f32>), String> {
    if language.trim().is_empty() || model.trim().is_empty() {
        return Err("言語とモデルを入力してください".into());
    }
    let dir = std::env::temp_dir().join(format!(
        "svvm-transcribe-{}-{}",
        std::process::id(),
        TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir)
        .map_err(|error| format!("一時フォルダーを作成できません: {error}"))?;
    let result = (|| {
        let wav = dir.join("audio.wav");
        // Isolate the selected clip but keep its source trim, speed curve and loop timing.
        project.tracks.retain_mut(|track| {
            track.clips.retain(|clip| clip.id == clip_id);
            track.visible = true;
            track.muted = false;
            track.audio = Default::default();
            track.volume = 100.;
            !track.clips.is_empty()
        });
        let clip = &mut project
            .tracks
            .first_mut()
            .ok_or("対象のクリップがありません")?
            .clips[0];
        clip.hidden = false;
        let start = clip.start_frame;
        let end = start + clip.duration_frames;
        let range = crate::export_range::FrameRange { start, end };
        let (mut command, _assets) =
            crate::audio::wav_command(&project, 0, Some(range))?.into_parts();
        let output = command
            .args(["-ar", "16000", "-ac", "1"])
            .arg(&wav)
            .output()
            .map_err(|error| format!("ffmpeg を起動できません: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "音声を切り出せません: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let output_prefix = dir.join("transcript");
        let model = model.trim();
        let language = language.trim();
        let cpp_model = std::env::var_os("SVVM_WHISPER_MODEL").map(PathBuf::from);
        let srt = if let Some(model_path) = cpp_model {
            let executable = find_executable(&["whisper-cli"])
                .ok_or("whisper.cpp がありません。PATH に whisper-cli を追加してください。")?;
            let status = Command::new(executable)
                .args(["-m"])
                .arg(model_path)
                .args(["-f"])
                .arg(&wav)
                .args(["-l", language, "-osrt", "-of"])
                .arg(&output_prefix)
                .status()
                .map_err(|error| format!("whisper.cpp を起動できません: {error}"))?;
            if !status.success() {
                return Err(format!("whisper.cpp が終了コード {status} で失敗しました"));
            }
            dir.join("transcript.srt")
        } else {
            let executable = find_executable(&["whisper"]).ok_or("OpenAI Whisper CLI がありません。`pip install -U openai-whisper` でインストールしてください。")?;
            if !cached_openai_model(model) {
                return Err(format!(
                    "Whisper モデル `{model}` がローカルにありません。ネット接続を許可して明示的に取得するには `whisper --model {model} --language {language} --output_format srt --output_dir . <音声ファイル>` を実行してください。"
                ));
            }
            let status = Command::new(executable)
                .arg(&wav)
                .args([
                    "--model",
                    model,
                    "--language",
                    language,
                    "--output_format",
                    "srt",
                    "--output_dir",
                ])
                .arg(&dir)
                .status()
                .map_err(|error| format!("Whisper を起動できません: {error}"))?;
            if !status.success() {
                return Err(format!("Whisper が終了コード {status} で失敗しました"));
            }
            dir.join("audio.srt")
        };
        let cues = subtitles::read(&srt, project.frame_rate_num, project.frame_rate_den)?;
        let peaks = crate::waveform::peaks(&wav, range.len().min(16384) as usize)?;
        Ok((place_cues(cues, range), range, peaks))
    })();
    let _ = std::fs::remove_dir_all(dir);
    result
}

fn place_cues(
    mut cues: Vec<subtitles::Cue>,
    range: crate::export_range::FrameRange,
) -> Vec<subtitles::Cue> {
    cues.retain_mut(|cue| {
        cue.start_frame = range.start.saturating_add(cue.start_frame);
        cue.end_frame = range.start.saturating_add(cue.end_frame).min(range.end);
        cue.start_frame < range.end
    });
    cues
}

fn find_executable(names: &[&str]) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|path| path.is_file())
}

fn cached_openai_model(model: &str) -> bool {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .is_some_and(|dir| dir.join("whisper").join(format!("{model}.pt")).is_file())
}

fn start(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.transcribe else {
        return;
    };
    if edit.busy {
        return;
    }
    let language = edit.language.0.read(cx).text().trim().to_owned();
    let model = edit.model.0.read(cx).text().trim().to_owned();
    let clip_id = edit.clip_id;
    let session = edit.language.0.entity_id();
    let target = view.project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| clip.id == clip_id)
        .map(|clip| (clip.source.clone(), clip.start_frame, clip.duration_frames));
    edit.audition = None;
    edit.generation = view.autosave_generation;
    let project = view.project.clone();
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    edit.busy = true;
    edit.error = None;
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { run_transcription(clip_id, &language, &model, project) })
            .await;
        let _ = this.update_in(cx, |view, _, cx| {
            if view.project_key != key || view.active_scene_index != scene {
                return;
            }
            let current_target = view.project.tracks.iter().flat_map(|track| &track.clips)
                .find(|clip| clip.id == clip_id)
                .map(|clip| (clip.source.clone(), clip.start_frame, clip.duration_frames));
            let Some(edit) = view
                .transcribe
                .as_mut()
                .filter(|edit| edit.language.0.entity_id() == session)
            else {
                return;
            };
            edit.busy = false;
            if current_target != target {
                edit.error = Some("対象クリップが変更されました。もう一度実行してください。".into());
                cx.notify();
                return;
            }
            if edit.generation != view.autosave_generation {
                edit.review = None;
                edit.error = Some("編集中にプロジェクトが変更されました。もう一度実行してください。".into());
                cx.notify();
                return;
            }
            match result {
                Ok((cues, range, peaks)) => {
                    edit.waveform = Some((range, peaks));
                    edit.selected = 0;
                    let theme = view.theme;
                    let existing: Vec<String> = view.project.tracks.iter().flat_map(|track| &track.clips)
                        .filter(|clip| matches!(clip.kind, ClipKind::Text))
                        .map(|clip| clip.name.trim().to_lowercase())
                        .filter(|text| !text.is_empty()).collect();
                    let rows: Vec<_> = cues.into_iter().map(|cue| {
                        let matched = matches_existing(&cue.text, &existing);
                        let input = cx.new(|cx| TextInput::new(cue.text.clone(), theme, cx));
                        ReviewCue { cue, included: true, input, matched }
                    }).collect();
                    edit.review = Some(rows);
                }
                Err(error) => edit.error = Some(error),
            }
            cx.notify();
        });
    })
    .detach();
}

fn toggle_review(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    if let Some(row) = view.transcribe.as_mut().and_then(|edit| edit.review.as_mut()).and_then(|rows| rows.get_mut(index)) {
        row.included = !row.included;
        cx.notify();
    }
}

fn cue_action(view: &mut Gallery, index: usize, action: Option<Action>, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.transcribe else { return };
    let Some(row) = edit.review.as_ref().and_then(|rows| rows.get(index)) else { return };
    if edit.busy { return; }
    cx.notify();
    if edit.generation != view.autosave_generation {
        edit.error = Some("タイムラインが変更されました。再文字起こしが必要です。".into());
        return;
    }
    let id = edit.clip_id;
    let start = row.cue.start_frame;
    let end = row.cue.end_frame;
    if let Some(action) = action {
        match range_edit::edit(&view.project, id, start, end, action)
            .and_then(|cmd| view.history.execute(&mut view.project, cmd)) {
            Ok(()) => {
                schedule_autosave(view, cx);
                cancel(view, window, cx);
                view.status = "発話区間を編集しました（Ctrl+Z で元に戻す）";
            }
            Err(e) => edit.error = Some(e),
        }
        return;
    }
    if edit.audition.take().is_some() { return; }
    let volume = view.preview_volume;
    if view.preview_muted || volume == 0 {
        edit.error = Some("試聴するにはプレビューのミュートを解除してください。".into());
        return;
    }
    let mut project = view.project.clone();
    edit.error = None;
    edit.audition = Some(cx.spawn(async move |this, cx| {
        let wav = cx.background_executor().spawn(async move {
            project.tracks.retain_mut(|t| {
                t.clips.retain(|c| c.id == id);
                t.visible = true;
                t.muted = false;
                !t.clips.is_empty()
            });
            let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("cue.wav"))?;
            let path = dir.0.join("cue.wav");
            let (mut cmd, _assets) = crate::audio::wav_command(&project, 0, Some(crate::export_range::FrameRange { start, end }))?.into_parts();
            let output = cmd.arg(&path).output().map_err(|e| e.to_string())?;
            if !output.status.success() { return Err(String::from_utf8_lossy(&output.stderr).into_owned()); }
            std::fs::File::open(path).map_err(|e| e.to_string())
        }).await;
        let result = crate::audio::Audition::play(wav, volume).await;
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.transcribe {
                edit.error = result.err();
                edit.audition = None;
                cx.notify();
            }
        });
    }));
}

fn apply_review(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &view.transcribe else { return };
    let Some(rows) = &edit.review else { return };
    if rows.iter().any(|row| row.input.read(cx).is_composing()) {
        return;
    }
    let cues = review_cues(rows.iter().map(|row| (row.cue.clone(), row.included, row.input.read(cx).text().to_owned())));
    let result = if edit.generation != view.autosave_generation {
        Err("タイムラインが変更されました。再文字起こしが必要です。".into())
    } else if cues.is_empty() {
        Err("字幕を1つ以上選択してください".to_owned())
    } else if cues.iter().any(|cue| cue.text.trim().is_empty()) {
        Err("字幕の文字を空にできません".to_owned())
    } else {
        subtitles::import_tracks(&view.project, cues, &edit.source)
            .and_then(|tracks| view.history.execute(&mut view.project, EditCommand::AddTracks { tracks }).map_err(|error| error.to_string()))
    };
    match result {
        Ok(()) => {
            view.status = "字幕を自動文字起こししました（Ctrl+Z で元に戻す）";
            schedule_autosave(view, cx);
            cancel(view, window, cx);
        }
        Err(error) => {
            if let Some(edit) = &mut view.transcribe {
                edit.error = Some(error);
            }
            cx.notify();
        }
    }
}

fn adjust(edit: &mut Edit, start: bool, delta: i64) {
    let Some((range, _)) = &edit.waveform else { return };
    let Some(rows) = &mut edit.review else { return };
    let i = edit.selected;
    if i >= rows.len() { return; }
    let lower = i.checked_sub(1).map_or(range.start, |j| rows[j].cue.end_frame);
    let upper = rows.get(i + 1).map_or(range.end, |r| r.cue.start_frame);
    let cue = &mut rows[i].cue;
    if start && lower < cue.end_frame {
        cue.start_frame = cue.start_frame.saturating_add_signed(delta).clamp(lower, cue.end_frame - 1);
    } else if !start && upper > cue.start_frame {
        cue.end_frame = cue.end_frame.saturating_add_signed(delta).clamp(cue.start_frame + 1, upper);
    }
}

fn matches_existing(text: &str, existing: &[String]) -> bool {
    let text = text.trim().to_lowercase();
    existing.iter().any(|candidate| candidate == &text)
}

fn review_cues(rows: impl IntoIterator<Item = (subtitles::Cue, bool, String)>) -> Vec<subtitles::Cue> {
    rows.into_iter().filter_map(|(mut cue, included, text)| {
        if included {
            cue.text = text;
            Some(cue)
        } else {
            None
        }
    }).collect()
}

pub(super) fn dialog(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let Some(edit) = &view.transcribe else {
        return div().into_any_element();
    };
    let composing = edit.review.as_ref().is_some_and(|rows| rows.iter().any(|row| row.input.read(cx).is_composing()));
    let language = edit.language.0.clone();
    let model = edit.model.0.clone();
    let body = div().flex().flex_col().gap(px(10.)).p(px(12.))
        .child(div().text_size(px(12.)).child(format!("対象: {}", edit.source.display())))
        .child(div().flex().items_center().gap(px(8.)).child("言語").child(div().w(px(190.)).child(language)))
        .when(std::env::var_os("SVVM_WHISPER_MODEL").is_none(), |body|
            body.child(div().flex().items_center().gap(px(8.)).child("モデル").child(div().w(px(190.)).child(model))))
        .child(div().text_size(px(11.)).child("OpenAI Whisper はローカルキャッシュ済みモデルのみ使用。SVVM_WHISPER_MODEL 設定時は whisper.cpp を使用します。"));
    let body = if let Some(rows) = &edit.review {
        let filter = edit.filter.clone();
        let query = filter.read(cx).text().trim().to_lowercase();
        let mut list = div().id("cue-review").max_h(px(295.)).overflow_y_scroll();
        for (index, row) in rows.iter().enumerate() {
            if !query.is_empty() && !row.input.read(cx).text().to_lowercase().contains(&query) { continue; }
            if index > 0 {
                let last = &rows[index - 1].cue;
                let gap = row.cue.start_frame.saturating_sub(last.end_frame);
                if last.text.trim() == row.cue.text.trim() {
                    list = list.child("言い直し候補（直前と同文）");
                } else if gap * u64::from(view.project.frame_rate_den) >= u64::from(view.project.frame_rate_num) {
                    list = list.child(format!("無音候補: 発話間隔 {gap}f"));
                }
            }
            list = list.child(div().flex().items_center().gap(px(8.)).child(file_button(
                if row.included { "☑" } else { "☐" },
                ("transcribe-include", index),
                palette,
                cx.listener(move |v, _, _, cx| toggle_review(v, index, cx)),
            ))                .child(format!("{}–{}f", row.cue.start_frame, row.cue.end_frame))
                .child(file_button(if row.matched { "一致・波形" } else { "未一致・波形" }, ("cue-wave", index), palette,
                    cx.listener(move |view, _, _, cx| {
                        if let Some(edit) = &mut view.transcribe { edit.selected = index; cx.notify(); }
                    })))
                .child(div().flex_1().child(row.input.clone())))
                .child(div().id(("cue-actions", index)).flex().gap(px(4.)).children([
                    ("試聴 / 停止", None), ("消音", Some(Action::Mute)), ("間を残して削除", Some(Action::Gap)), ("詰めて削除", Some(Action::Ripple))
                ].into_iter().map(|(label, action)| file_button(label, label, palette,
                    cx.listener(move |view, _, window, cx| cue_action(view, index, action, window, cx))))));
        }
        let mut panel = body.child(div().w(px(260.)).child(filter));
        if let (Some((range, peaks)), Some(row)) = (&edit.waveform, rows.get(edit.selected)) {
            let cue = &row.cue;
            let lo = cue.start_frame.saturating_sub(10).max(range.start);
            let hi = cue.end_frame.saturating_add(10).min(range.end);
            panel = panel.child(div().flex().items_center().h(px(36.)).children((0..96).map(|n| {
                let frame = lo + (hi - lo) * n / 96;
                let i = ((frame-range.start) as f64 * peaks.len() as f64 / range.len() as f64) as usize;
                let amplitude = peaks.get(i).copied().unwrap_or_default();
                div().flex_1().h(px((amplitude * 36.).clamp(1.,36.))).bg(if (cue.start_frame..cue.end_frame).contains(&frame) { palette.foreground } else { palette.border })
            }))).child(div().flex().gap(px(4.)).child(format!("{}–{}f",cue.start_frame,cue.end_frame))
                .children([("始−",true,-1),("始＋",true,1),("終−",false,-1),("終＋",false,1)].into_iter().map(|(label,start,delta)|
                    file_button(label,label,palette,cx.listener(move |view,_,_,cx| {
                        if let Some(edit) = &mut view.transcribe { adjust(edit,start,delta); cx.notify(); }
                    })))));
        }
        panel
            .child("既存字幕候補は同じ文面の字幕です。適用は字幕のみ。消音・削除はその区間を直接編集します（Ctrl+Z で復元）。").child(list)
    } else {
        body
    };
    let body = if let Some(error) = &edit.error {
        body.child(div().child(error.clone()))
    } else {
        body
    };
    let body = body.child(
        div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .when(!edit.busy && edit.review.is_some(), |row| row.child(file_button(
                if composing { "編集中…" } else { "適用" }, "transcribe-apply", palette,
                cx.listener(|v, _, w, cx| apply_review(v, w, cx)),
            )))
            .when(edit.busy, |row| row.child("文字起こし中…"))
            .when(!edit.busy, |row| {
                row.child(file_button(
                    "キャンセル",
                    "transcribe-cancel",
                    palette,
                    cx.listener(|v, _, w, cx| cancel(v, w, cx)),
                ))
                .child(file_button(
                    if edit.review.is_some() { "再文字起こし" } else { "文字起こし" },
                    "transcribe-run",
                    palette,
                    cx.listener(|v, _, w, cx| start(v, w, cx)),
                ))
            }),
    );
    super::studio_dialog("音声を文字起こし", 460., palette, body).into_any_element()
}

#[test]
fn existing_subtitle_matches_are_trimmed_and_case_insensitive() {
    let existing = vec![" hello ".trim().to_lowercase()];
    assert!(matches_existing("Hello", &existing));
    assert!(!matches_existing("different", &existing));
}

#[test]
fn review_excludes_unchecked_cues_and_edits_text_without_changing_timing() {
    let cues = review_cues([
        (subtitles::Cue { text: "before".into(), start_frame: 7, end_frame: 13 }, true, "edited".into()),
        (subtitles::Cue { text: "excluded".into(), start_frame: 20, end_frame: 29 }, false, "ignored".into()),
    ]);
    assert_eq!(cues, [subtitles::Cue { text: "edited".into(), start_frame: 7, end_frame: 13 }]);
}

#[test]
fn parsed_srt_cues_are_placed_on_timeline_with_offset_and_nonoverlap() {
    let path = std::env::temp_dir().join(format!("svvm-srt-test-{}.srt", std::process::id()));
    std::fs::write(
        &path,
        "1\n00:00:01,000 --> 00:00:02,000\nhello\n\n2\n00:00:02,000 --> 00:00:03,000\nworld\n",
    )
    .unwrap();
    let cues = subtitles::read(&path, 30, 1).unwrap();
    let _ = std::fs::remove_file(path);
    let cues = place_cues(
        cues,
        crate::export_range::FrameRange {
            start: 90,
            end: 165,
        },
    );
    let project = crate::document::Project::sample();
    let tracks =
        subtitles::import_tracks(&project, cues, std::path::Path::new("speech.srt")).unwrap();

    assert_eq!(tracks.len(), 1);
    assert_eq!(
        tracks[0]
            .clips
            .iter()
            .map(|clip| (clip.name.as_str(), clip.start_frame, clip.duration_frames))
            .collect::<Vec<_>>(),
        [("hello", 120, 30), ("world", 150, 15)]
    );
}
