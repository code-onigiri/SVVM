use super::{Gallery, HelpPage, Palette, character_editor, file_button, voice, workspace};
use gpui::{Context, Window, div, prelude::*, px};
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Report {
    tools: [bool; 3],
    font: Option<String>,
    engines: Vec<(voice::Engine, &'static str)>,
}

pub(super) fn first_run() -> bool {
    workspace::config_path().is_some_and(|path| !path.with_file_name("setup-done").exists())
}

pub(super) fn dismiss(view: &mut Gallery) {
    if matches!(view.help_page, Some(HelpPage::Setup))
        && let Some(path) = workspace::config_path().map(|p| p.with_file_name("setup-done"))
        && !path.exists()
        && let Err(error) = workspace::Workspace::write_config(&path, b"done")
    {
        eprintln!("セットアップの状態を保存できません: {error}");
        view.status = "セットアップの状態を保存できませんでした";
    }
    view.help_page = None;
}

pub(super) fn open(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    view.help_page = Some(HelpPage::Setup);
    if !view.setup_running {
        view.setup_report = None;
        view.setup_running = true;
        cx.spawn(async move |this, cx| {
            let report = cx.background_executor().spawn(async { detect() }).await;
            let _ = this.update(cx, |view, cx| {
                view.setup_report = Some(report);
                view.setup_running = false;
                cx.notify();
            });
        })
        .detach();
    }
    cx.notify();
}

fn detect() -> Report {
    thread::scope(|scope| {
        // Reuse the editor's speaker API and its bounded GET, without sending any script.
        let probes: Vec<_> = voice::Engine::ALL
            .into_iter()
            .filter(|engine| *engine != voice::Engine::Plugin)
            .map(|engine| {
                (
                    engine,
                    scope.spawn(move || voice::local_speaker_status(engine)),
                )
            })
            .collect();
        let tools = ["ffmpeg", "ffprobe", "ffplay"].map(executable);
        let font = Command::new("fc-list")
            .args([":lang=ja", "-f", "%{family[0]}\\n"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|names| {
                names
                    .lines()
                    .filter(|name| !name.trim().is_empty())
                    .max_by_key(|name| (*name == "Noto Sans CJK JP", name.ends_with(" JP")))
                    .map(str::to_owned)
            });
        let engines = probes
            .into_iter()
            .map(|(engine, task)| (engine, task.join().unwrap()))
            .collect();
        Report {
            tools,
            font,
            engines,
        }
    })
}

fn executable(name: &str) -> bool {
    let Ok(mut child) = Command::new(name)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

pub(super) fn body(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let mut body = div().flex().flex_col().gap(px(8.));
    if let Some(report) = &view.setup_report {
        let state = |ok| if ok { "利用可能" } else { "未検出" };
        let [ffmpeg, probe, play] = report.tools;
        body = body
            .child("映像・音声と字幕")
            .child(format!(
                "FFmpeg：{}　　ffprobe：{}　　ffplay：{}",
                state(ffmpeg),
                state(probe),
                state(play)
            ))
            .child(format!(
                "日本語フォント：{}",
                report
                    .font
                    .as_deref()
                    .unwrap_or("未検出（Fontconfig と日本語フォントを確認してください）")
            ));
        if !ffmpeg || !probe || !play || report.font.is_none() {
            #[cfg(target_os = "macos")]
            let (system, command) = ("macOS / Homebrew", "brew install ffmpeg-full fontconfig");
            #[cfg(not(target_os = "macos"))]
            let (system, command) = (
                "Ubuntu / Debian",
                "sudo apt install ffmpeg fontconfig fonts-noto-cjk curl",
            );
            body = body
                .child(format!("{system} の導入例（ターミナルで実行）"))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(command)
                        .child(file_button(
                            "コピー",
                            "setup-copy",
                            palette,
                            move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    command.into(),
                                ));
                            },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(file_button(
                            "FFmpeg 配布元",
                            "setup-ffmpeg",
                            palette,
                            |_, _, cx| cx.open_url("https://ffmpeg.org/download.html"),
                        ))
                        .child(file_button(
                            "日本語フォントを入手",
                            "setup-fonts",
                            palette,
                            |_, _, cx| {
                                cx.open_url("https://fonts.google.com/noto/specimen/Noto+Sans+JP")
                            },
                        )),
                );
        }
        body = body.child("音声合成（任意）")
            .child("使いたいエンジンを起動し、再チェック後に「キャラクター設定」から話者を追加できます。")
            .children(report.engines.iter().map(|(engine, status)| {
                let url = match engine {
                    voice::Engine::Voicevox => "https://voicevox.hiroshiba.jp/",
                    voice::Engine::Nemo => "https://github.com/VOICEVOX/voicevox_nemo_engine",
                    voice::Engine::AivisSpeech => "https://github.com/Aivis-Project/AivisSpeech-Engine",
                    voice::Engine::Sharevox => "https://github.com/SHAREVOX/sharevox_engine",
                    voice::Engine::Coeiroink => "https://coeiroink.com/help/031",
                    voice::Engine::StyleBertVits2 => "https://github.com/litagin02/Style-Bert-VITS2",
                    voice::Engine::Irodori => "https://github.com/Aratako/Irodori-TTS-Server",
                    voice::Engine::Plugin => unreachable!(),
                };
                div().flex().items_center().gap(px(8.))
                    .child(div().w(px(148.)).child(engine.label()))
                    .child(div().flex_1().child(*status))
                    .child(file_button("配布元を開く", engine.label(), palette, move |_, _, cx| cx.open_url(url)))
            }));
    } else {
        body = body.child("ツール・日本語フォント・この端末で起動中の音声エンジンを確認中…");
    }
    body.child(
        "外部サーバーへの自動接続やインストールは行いません。あとから「ヘルプ」で再確認できます。",
    )
    .child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .when(!view.setup_running, |row| {
                row.child(file_button(
                    "再チェック",
                    "setup-recheck",
                    palette,
                    cx.listener(|view, _, window, cx| open(view, window, cx)),
                ))
            })
            .child(file_button(
                "キャラクター設定",
                "setup-speakers",
                palette,
                cx.listener(|view, _, window, cx| {
                    dismiss(view);
                    character_editor::open(view, window, cx);
                }),
            )),
    )
}
