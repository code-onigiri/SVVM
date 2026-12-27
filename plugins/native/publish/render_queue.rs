use super::*;
use dynamic_aero2_for_gpui::text_input::{TextInput, TextInputEvent};
use gpui::{Entity, FocusHandle, Focusable, Subscription};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

#[derive(Default)]
pub(super) struct Jobs {
    entries: Vec<Job>,
    output_dir: Option<PathBuf>,
    run: Option<Arc<Run>>,
    error: Option<String>,
    status: String,
    presets: Vec<Preset>,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Preset {
    name: String,
    target_size_mb: Option<u64>,
}

struct Job {
    source: Source,
    name: String,
    scene: usize,
    range: (Option<u64>, Option<u64>),
    target_size_mb: Option<u64>,
    done: bool,
    actual_size_bytes: Option<u64>,
    warning: Option<String>,
    output: Option<PathBuf>,
}

enum Source {
    Snapshot(Box<Project>, Option<PathBuf>),
    File(PathBuf),
}

pub(super) struct Edit {
    fields: [(Entity<TextInput>, Subscription, Subscription); 5],
    pub(super) focus: FocusHandle,
}

impl Edit {
    fn new(theme: ThemeKind, window: &mut Window, cx: &mut Context<Gallery>) -> Self {
        let fields = std::array::from_fn(|index| {
            let input = cx.new(|cx| {
                TextInput::new("", theme, cx).with_placeholder(match index {
                    0 => "シーン番号（0 = 先頭）",
                    1 => "開始フレーム（省略可）",
                    2 => "終了フレーム（省略可）",
                    3 => "目標サイズ MB（省略可）",
                    _ => "プリセット名",
                })
            });
            let events = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
                if matches!(event, TextInputEvent::Cancel) {
                    view.render_queue = None;
                    window.focus(&view.focus_handle);
                    cx.notify();
                }
            });
            let observer = cx.observe(&input, |_, _, cx| cx.notify());
            (input, events, observer)
        });
        window.focus(&fields[0].0.read(cx).focus_handle(cx));
        Self {
            fields,
            focus: cx.focus_handle(),
        }
    }

    fn selection(&self, cx: &App) -> Result<(usize, (Option<u64>, Option<u64>), Option<u64>), String> {
        if self
            .fields
            .iter()
            .any(|(input, _, _)| input.read(cx).is_composing())
        {
            return Err("入力を確定してください。".into());
        }
        let values = self
            .fields
            .each_ref()
            .map(|(input, _, _)| input.read(cx).text().trim().to_owned());
        let scene = if values[0].is_empty() {
            0
        } else {
            values[0]
                .parse()
                .map_err(|_| "シーン番号は0以上の整数で指定してください。")?
        };
        let parse_frame = |value: &str, label| {
            if value.is_empty() {
                Ok(None)
            } else {
                value
                    .parse()
                    .map(Some)
                    .map_err(|_| format!("{label}フレームが不正です。"))
            }
        };
        let range = (
            parse_frame(&values[1], "開始")?,
            parse_frame(&values[2], "終了")?,
        );
        let target_size_mb = if values[3].is_empty() {
            None
        } else {
            Some(values[3].parse().map_err(|_| "目標サイズはMB単位の整数で指定してください。")?)
        };
        if let (Some(start), Some(end)) = range
            && start > end
        {
            return Err("開始フレームは終了フレーム以下にしてください。".into());
        }
        Ok((scene, range, target_size_mb))
    }

    fn preset_name(&self, cx: &App) -> String {
        self.fields[4].0.read(cx).text().trim().to_owned()
    }

    fn apply_preset(&self, target_size_mb: Option<u64>, cx: &mut App) {
        let value = target_size_mb.map_or_else(String::new, |mb| mb.to_string());
        self.fields[3].0.update(cx, |input, cx| input.set_text(value, cx));
    }
}

#[derive(Default)]
struct Run {
    cancel: AtomicBool,
    job: AtomicU64,
    count: AtomicU64,
    frame: AtomicU64,
    total: AtomicU64,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !view.packages.enabled("publish") { return; }
    if view.render_queue.is_none() {
        if let Some(path) = workspace::config_path().map(|p| p.with_file_name("render-presets.json")) && path.exists() {
            match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|data| serde_json::from_slice(&data).map_err(|e| e.to_string())) {
                Ok(presets) => view.render_jobs.presets = presets,
                Err(e) => view.render_jobs.error = Some(format!("プリセットを読み込めません: {e}")),
            }
        }
        view.render_queue = Some(Edit::new(view.theme, window, cx));
    }
    view.open_menu = None;
    window.focus(&view.render_queue.as_ref().unwrap().focus);
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.render_queue = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

pub(super) fn dialog(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let jobs = &view.render_jobs;
    let close = cx.listener(|view, _, window, cx| cancel(view, window, cx));
    let choose_projects =
        cx.listener(|_, _, _, cx| {
            let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some("追加する SVVM プロジェクト".into()),
            });
            cx.spawn(async move |this, cx| {
                let result = receiver.await;
                let _ =
                    this.update(cx, |view, cx| {
                        if let Ok(Ok(Some(paths))) = result {
                            if let Some(edit) = &view.render_queue {
                                match edit.selection(cx) {
                                    Ok((scene, range, target_size_mb)) => view.render_jobs.entries.extend(
                                        paths.into_iter().map(|path| Job {
                                            name: path
                                                .file_stem()
                                                .unwrap_or_default()
                                                .to_string_lossy()
                                                .into_owned(),
                                            source: Source::File(path),
                                            scene,
                                            range,
                                            target_size_mb,
                                            done: false,
                                            actual_size_bytes: None,
                                            warning: None,
                                            output: None,
                                        }),
                                    ),
                                    Err(error) => view.render_jobs.error = Some(error),
                                }
                            }
                        }
                        cx.notify();
                    });
            })
            .detach();
        });
    let add_current = cx.listener(|view, _, _, cx| {
        let Some(edit) = view.render_queue.as_ref() else {
            return;
        };
        let (scene, range, target_size_mb) = match edit.selection(cx) {
            Ok(selection) => selection,
            Err(error) => {
                view.render_jobs.error = Some(error);
                cx.notify();
                return;
            }
        };
        let name = view
            .project_path
            .as_deref()
            .and_then(Path::file_stem)
            .map_or_else(
                || "現在のプロジェクト".to_owned(),
                |path| path.to_string_lossy().into_owned(),
            );
        view.render_jobs.entries.push(Job {
            source: Source::Snapshot(
                Box::new(project_for_save(&view.project, view.active_scene_index).into_owned()),
                view.project_path.clone(),
            ),
            name,
            scene,
            range,
            target_size_mb,
            done: false,
            actual_size_bytes: None,
            warning: None,
            output: None,
        });
        view.render_jobs.error = None;
        cx.notify();
    });
    let choose_output = cx.listener(|_, _, _, cx| {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("書き出し先フォルダー".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = receiver.await {
                let _ = this.update(cx, |view, cx| {
                    view.render_jobs.output_dir = paths.pop();
                    cx.notify();
                });
            }
        })
        .detach();
    });
    let start = cx.listener(|view, _, _, cx| start(view, cx));
    let save_preset = cx.listener(|view, _, _, cx| {
        let Some(edit) = view.render_queue.as_ref() else { return };
        let name = edit.preset_name(cx);
        if name.is_empty() {
            view.render_jobs.error = Some("プリセット名を入力してください。".into());
        } else {
            match edit.selection(cx) {
                Ok((_, _, target_size_mb)) => {
                    let mut presets = view.render_jobs.presets.clone();
                    if let Some(preset) = presets.iter_mut().find(|p| p.name == name) {
                        preset.target_size_mb = target_size_mb;
                    } else {
                        presets.push(Preset { name, target_size_mb });
                    }
                    let result = workspace::config_path().ok_or_else(|| "設定先がありません".to_owned()).and_then(|path| {
                        let path = path.with_file_name("render-presets.json");
                        if path.try_exists().map_err(|e| e.to_string())? {
                            let current: Vec<Preset> = serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?)
                                .map_err(|e| format!("プリセットの破損を検出しました: {e}"))?;
                            if current != view.render_jobs.presets {
                                return Err("別のウィンドウで変更されました。キューを開き直してください".into());
                            }
                        }
                        let bytes = serde_json::to_vec_pretty(&presets).map_err(|e| e.to_string())?;
                        workspace::Workspace::write_config(&path, &bytes).map_err(|e| e.to_string())
                    });
                    if result.is_ok() { view.render_jobs.presets = presets; }
                    view.render_jobs.error = result.err();
                }
                Err(error) => view.render_jobs.error = Some(error),
            }
        }
        cx.notify();
    });
    let stop = cx.listener(|view, _, _, cx| {
        if let Some(run) = &view.render_jobs.run {
            run.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    });
    let Some(edit) = view.render_queue.as_ref() else {
        return div().into_any_element();
    };
    let running = jobs.run.as_ref();
    let content = div()
        .id("render-queue-dialog")
        .track_focus(&edit.focus)
        .tab_group()
        .w(px(560.))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(12.))
        .text_color(palette.foreground)
        .child(format!("エンコーダー: {}", view.encoder.label()))
        .child(jobs.output_dir.as_ref().map_or_else(
            || "出力先: 各プロジェクトと同じフォルダー".to_owned(),
            |dir| format!("出力先: {}", dir.display()),
        ))
        .when_some(running, |panel, run| {
            panel
                .child(format!(
                    "ジョブ {} / {} · {} / {} フレーム",
                    run.job.load(Ordering::Relaxed),
                    run.count.load(Ordering::Relaxed),
                    run.frame.load(Ordering::Relaxed),
                    run.total.load(Ordering::Relaxed)
                ))
                .child(file_button(
                    "キューをキャンセル",
                    "cancel-render-queue",
                    palette,
                    stop,
                ))
        })
        .when(running.is_none(), |panel| {
            panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(file_button(
                            "現在のプロジェクトを追加",
                            "queue-current",
                            palette,
                            add_current,
                        ))
                        .child(file_button(
                            "プロジェクトを追加…",
                            "queue-projects",
                            palette,
                            choose_projects,
                        ))
                        .child(file_button(
                            "出力先…",
                            "queue-output-folder",
                            palette,
                            choose_output,
                        )),
                )
                .children(edit.fields.iter().enumerate().map(|(i, (input, _, _))| {
                    div().child(input.clone()).when(i < 4, |field| {
                        field.on_scroll_wheel(crate::wheel::field(cx, input, if i == 3 { 1. } else { 0. }, u64::MAX as f64, 1.))
                    })
                }))
                .child(file_button("プリセットを保存", "save-render-preset", palette, save_preset))
                .children(jobs.presets.iter().enumerate().map(|(index, preset)| {
                    let preset = preset.clone();
                    let apply = cx.listener(move |view, _, _, cx| {
                        if let Some(edit) = &view.render_queue {
                            edit.apply_preset(preset.target_size_mb, cx);
                            view.render_jobs.error = None;
                            cx.notify();
                        }
                    });
                    file_button(format!("適用: {}", preset.name), ("apply-render-preset", index), palette, apply)
                }))
                .children(jobs.entries.iter().enumerate().map(|(index, item)| {
                    let range = match item.range {
                        (None, None) => "全範囲".to_owned(),
                        (start, end) => format!(
                            "{}–{}",
                            start.map_or_else(|| "0".into(), |frame| frame.to_string()),
                            end.map_or_else(|| "末尾".into(), |frame| frame.to_string())
                        ),
                    };
                    let title = format!(
                        "{} · シーン {} · {} · {}{}",
                        item.name,
                        item.scene,
                        range,
                        if item.done { "完了" } else { "待機中" },
                        item.target_size_mb.map_or_else(String::new, |mb| format!(" · 目標 {} MB", mb))
                    );
                    let remove = cx.listener(move |view, _, _, cx| {
                        if view.render_jobs.run.is_none() && index < view.render_jobs.entries.len()
                        {
                            view.render_jobs.entries.remove(index);
                            cx.notify();
                        }
                    });
                    let inspect = item.output.clone().map(|path| {
                        let inspect = cx.listener(move |view, _, _, cx| {
                            let Some(job) = view.render_jobs.entries.get_mut(index) else { return };
                            job.warning = Some("検査中…".into());
                            let path = path.clone();
                            cx.spawn(async move |this, cx| {
                                let target = path.clone();
                                let result = cx.background_executor().spawn(async move {
                                    inspect_output(&path)
                                }).await;
                                let _ = this.update(cx, |view, cx| {
                                    if let Some(job) = view.render_jobs.entries.iter_mut().find(|job| job.output.as_ref() == Some(&target)) {
                                        job.warning = Some(result.unwrap_or_else(|error| format!("検査失敗: {error}")));
                                    }
                                    cx.notify();
                                });
                            }).detach();
                            cx.notify();
                        });
                        file_button("投稿前検査", ("inspect-render-job", index), palette, inspect)
                    });
                    let details = format!(
                        "{}{}",
                        item.actual_size_bytes.map_or_else(String::new, |bytes| format!(" · 実サイズ {:.2} MB", bytes as f64 / 1_000_000.)),
                        item.warning.as_ref().map_or_else(String::new, |warning| format!(" · {warning}"))
                    );
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().child(format!("{title}{details}")))
                        .when_some(inspect, |row, button| row.child(button))
                        .child(file_button(
                            "削除",
                            ("remove-render-job", index),
                            palette,
                            remove,
                        ))
                }))
                .child(file_button(
                    "キューを開始 / 未完了を再試行",
                    "start-render-queue",
                    palette,
                    start,
                ))
        })
        .when(!jobs.status.is_empty(), |panel| {
            panel.child(jobs.status.clone())
        })
        .when_some(jobs.error.as_ref(), |panel, error| {
            panel.child(div().text_color(palette.muted).child(error.clone()))
        })
        .child(file_button("閉じる", "close-render-queue", palette, close));
    crate::studio_dialog("書き出しキュー", 580., palette, content).into_any_element()
}

fn inspect_output(path: &Path) -> Result<String, String> {
    use std::process::Command;
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,duration", "-of", "csv=p=0"])
        .arg(path).output().map_err(|e| format!("ffprobe 起動失敗: {e}"))?;
    if !probe.status.success() {
        return Err(String::from_utf8_lossy(&probe.stderr).trim().to_owned());
    }
    let meta = String::from_utf8_lossy(&probe.stdout);
    let (width, rest) = meta.trim().split_once(',').ok_or("映像情報を読めません")?;
    let (height, duration) = rest.split_once(',').ok_or("尺を読めません")?;
    let duration: f64 = duration.parse().map_err(|_| "尺が不正です")?;
    let mut findings = Vec::new();
    if duration <= 0.0 { findings.push("尺が0以下".to_owned()); }
    if width.parse::<u32>().unwrap_or(0) < 1280 || height.parse::<u32>().unwrap_or(0) < 720 {
        findings.push(format!("解像度が小さい ({width}x{height})"));
    }
    let scan = Command::new("ffmpeg")
        .args(["-hide_banner", "-i"]).arg(path)
        .args(["-vf", "blackdetect=d=1:pix_th=0.10", "-af", "silencedetect=n=-50dB:d=2,volumedetect", "-f", "null", "-"])
        .output().map_err(|e| format!("ffmpeg 起動失敗: {e}"))?;
    let log = String::from_utf8_lossy(&scan.stderr);
    if !scan.status.success() {
        return Err(format!("メディア解析失敗: {}", log.trim()));
    }
    let black = log.matches("black_start:").count();
    let silence = log.matches("silence_start:").count();
    if black > 0 { findings.push(format!("黒画面候補 {black} 箇所")); }
    if silence > 0 { findings.push(format!("無音候補 {silence} 箇所")); }
    if let Some(peak) = log.lines().find_map(|line| line.split_once("max_volume: ").map(|(_,v)| v.trim())) {
        if peak.trim_end_matches(" dB").parse::<f64>().is_ok_and(|db| db >= 0.0) {
            findings.push(format!("音声ピーククリップ ({peak})"));
        }
    }
    if !log.contains("Audio:") {
        findings.push("音声トラックなし".into());
    }
    if findings.is_empty() { Ok(format!("検査OK: {duration:.1}秒、{width}x{height}、黒画面/無音なし")) }
    else { Ok(format!("{duration:.1}秒、{width}x{height}: {}", findings.join("・"))) }
}

fn publish_no_replace(temp: &Path, output: &Path) -> Result<(), String> {
    std::fs::hard_link(temp, output).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{} already exists; refusing to overwrite", output.display())
        } else {
            format!("Could not publish {}: {error}", output.display())
        }
    })
}

fn target_size_exceeded(actual_bytes: u64, target_mb: u64) -> bool {
    actual_bytes > target_mb.saturating_mul(1_000_000)
}

fn target_video_bitrate_kbps(
    size_mb: u64,
    frames: u64,
    fps_num: u32,
    fps_den: u32,
    audio_kbps: u32,
) -> Result<u32, String> {
    if size_mb == 0 || frames == 0 || fps_num == 0 || fps_den == 0 {
        return Err("目標サイズと書き出し時間は0より大きくしてください。".into());
    }
    // Reserve 5% for container overhead and rate-control variance, then subtract audio.
    let total_kbps = u128::from(size_mb) * 8_000 * u128::from(fps_num) * 95
        / (u128::from(frames) * u128::from(fps_den) * 100);
    let video = total_kbps.saturating_sub(u128::from(audio_kbps));
    u32::try_from(video)
        .ok()
        .filter(|rate| (1_000..=100_000).contains(rate))
        .ok_or_else(|| "目標サイズでは対応範囲内の映像ビットレートを設定できません。".into())
}

#[cfg(test)]
mod tests {
    use super::{publish_no_replace, target_size_exceeded, target_video_bitrate_kbps};

    #[test]
    fn target_size_bitrate_accounts_for_audio_and_safety_margin() {
        assert_eq!(target_video_bitrate_kbps(100, 30 * 60, 30, 1, 128).unwrap(), 12_538);
        assert!(target_video_bitrate_kbps(1, 30 * 60, 30, 1, 128).is_err());
        assert!(target_video_bitrate_kbps(100, 0, 30, 1, 128).is_err());
        assert!(!target_size_exceeded(1_000_000, 1));
        assert!(target_size_exceeded(1_000_001, 1));
    }

    #[test]
    fn publishing_never_replaces_an_existing_file() {
        let dir = std::env::temp_dir().join(format!("svvm-queue-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let temp = dir.join("render.tmp");
        let output = dir.join("existing.mp4");
        std::fs::write(&temp, b"new").unwrap();
        std::fs::write(&output, b"keep").unwrap();
        assert!(publish_no_replace(&temp, &output).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn start(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if !view.packages.enabled("publish") || view.render_jobs.run.is_some() {
        return;
    }
    if view.render_jobs.entries.iter().all(|job| job.done) {
        view.render_jobs.error = Some("キューに未完了のジョブがありません。".into());
        cx.notify();
        return;
    }
    let encoder = view.encoder;
    let default_settings = export::ExportSettings {
        video_bitrate_kbps: view.export_video_bitrate_kbps,
        audio_bitrate_kbps: view.export_audio_bitrate_kbps,
    };
    let output_dir = view.render_jobs.output_dir.clone();
    let entries = std::mem::take(&mut view.render_jobs.entries);
    let run = Arc::new(Run::default());
    run.count.store(entries.len() as u64, Ordering::Relaxed);
    view.render_jobs.run = Some(run.clone());
    view.render_jobs.status = "書き出しを準備中".into();
    view.render_jobs.error = None;
    let polled = run.clone();
    let poll_run = run.clone();
    cx.spawn(async move |this, cx| {
        let (entries, failure) = cx
            .background_executor()
            .spawn(async move {
                let mut entries = entries;
                for index in 0..entries.len() {
                    if entries[index].done {
                        continue;
                    }
                    if run.cancel.load(Ordering::Relaxed) {
                        return (entries, None);
                    }
                    run.job.store(index as u64 + 1, Ordering::Relaxed);
                    let name = entries[index].name.clone();
                    let scene = entries[index].scene;
                    let selected_range = entries[index].range;
                    let target_size_mb = entries[index].target_size_mb;
                    let (project, source_path) = match &entries[index].source {
                        Source::Snapshot(project, path) => {
                            (Ok(Cow::Borrowed(project.as_ref())), path.clone())
                        }
                        Source::File(path) => {
                            (project_open::load(path).map(Cow::Owned), Some(path.clone()))
                        }
                    };
                    let project = match project {
                        Ok(project) => project,
                        Err(error) => return (entries, Some(format!("{name}: {error}"))),
                    };
                    let timeline = match project.scene(scene) {
                        Some(timeline) => timeline,
                        None => {
                            return (
                                entries,
                                Some(format!("{name}: シーン {scene} がありません。")),
                            );
                        }
                    };
                    let frame_count = crate::export_range::scene_frames(timeline);
                    let range = match selected_range {
                        (None, None) => None,
                        (start, last) => match crate::export_range::FrameRange::from_inclusive(
                            start.unwrap_or(0),
                            last.unwrap_or_else(|| frame_count.saturating_sub(1)),
                        )
                        .and_then(|range| range.validate(frame_count))
                        {
                            Ok(range) => Some(range),
                            Err(error) => return (entries, Some(format!("{name}: {error}"))),
                        },
                    };
                    run.frame.store(0, Ordering::Relaxed);
                    let render_frames = range.map_or(frame_count, crate::export_range::FrameRange::len);
                    run.total.store(render_frames, Ordering::Relaxed);
                    let settings = match target_size_mb {
                        Some(mb) => match target_video_bitrate_kbps(
                            mb, render_frames, project.frame_rate_num, project.frame_rate_den,
                            default_settings.audio_bitrate_kbps,
                        ) {
                            Ok(video_bitrate_kbps) => export::ExportSettings {
                                video_bitrate_kbps,
                                ..default_settings
                            },
                            Err(error) => return (entries, Some(format!("{name}: {error}"))),
                        },
                        None => default_settings,
                    };
                    let dir = output_dir
                        .clone()
                        .or_else(|| {
                            source_path
                                .as_deref()
                                .and_then(Path::parent)
                                .map(Path::to_path_buf)
                        })
                        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
                    if let Err(error) = std::fs::create_dir_all(&dir) {
                        return (
                            entries,
                            Some(format!("Could not create {}: {error}", dir.display())),
                        );
                    }
                    let frames = range.map_or_else(
                        || "all-frames".to_owned(),
                        |r| format!("frames-{}-{}", r.start, r.end - 1),
                    );
                    let output = dir.join(format!(
                        "job-{}-{name}-scene-{}-{frames}.mp4",
                        index + 1,
                        scene + 1
                    ));
                    let temp = dir.join(format!(
                        ".render-{}-{}-{}.mp4",
                        std::process::id(),
                        index,
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ));
                    let result = crate::hardware::with_encoder(encoder, || {
                        scene_render::export(
                            &project,
                            scene,
                            &temp,
                            settings,
                            &run.cancel,
                            range,
                            |frame| run.frame.store(frame, Ordering::Relaxed),
                        )
                    });
                    if let Err(error) = result {
                        let _ = std::fs::remove_file(&temp);
                        return (entries, Some(format!("{name}: {error}")));
                    }
                    let result = publish_no_replace(&temp, &output);
                    let _ = std::fs::remove_file(&temp);
                    if let Err(error) = result {
                        return (entries, Some(error));
                    }
                    entries[index].done = true;
                    let actual_size_bytes = match std::fs::metadata(&output) {
                        Ok(metadata) => metadata.len(),
                        Err(error) => return (entries, Some(format!("{}: 出力サイズを確認できません: {error}", output.display()))),
                    };
                    entries[index].actual_size_bytes = Some(actual_size_bytes);
                    entries[index].output = Some(output);
                    entries[index].warning = target_size_mb.and_then(|mb| {
                        target_size_exceeded(actual_size_bytes, mb)
                            .then(|| format!("目標 {} MB を超過", mb))
                    });
                }
                (entries, None)
            })
            .await;
        let canceled = polled.cancel.load(Ordering::Relaxed);
        let _ = this.update(cx, |view, cx| {
            if view
                .render_jobs
                .run
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &polled))
            {
                view.render_jobs.entries = entries;
                view.render_jobs.run = None;
                match failure {
                    Some(error) if canceled && error == export::EXPORT_CANCELLED => {
                        view.render_jobs.status = "キャンセルしました".into()
                    }
                    Some(error) => {
                        view.render_jobs.status.clear();
                        view.render_jobs.error = Some(error);
                    }
                    None if canceled => view.render_jobs.status = "キャンセルしました".into(),
                    None => view.render_jobs.status = "書き出しが完了しました".into(),
                }
                cx.notify();
            }
        });
    })
    .detach();
    cx.spawn(async move |this, cx| {
        loop {
            Timer::after(std::time::Duration::from_millis(150)).await;
            let active = this.update(cx, |view, cx| {
                let active = view
                    .render_jobs
                    .run
                    .as_ref()
                    .is_some_and(|run| Arc::ptr_eq(run, &poll_run));
                if active {
                    cx.notify();
                }
                active
            });
            if !active.unwrap_or(false) {
                break;
            }
        }
    })
    .detach();
    cx.notify();
}
