use super::*;

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !view.packages.enabled("publish") { return; }
    if view.export_range_editor.is_none() {
        view.export_range_editor = Some(export_range_editor::Edit::new(view.theme, window, cx));
    }
    view.open_menu = None;
    view.export_dialog_open = true;
    window.focus(&view.export_range_editor.as_ref().unwrap().focus);
    cx.notify();
}

pub(super) fn render(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let wav = view.export_wav;
    let title = if wav { "音声を書き出し" } else { "動画を書き出し" };
    let browse = cx.listener(move |view, _, _, cx| {
        let (extension, default_name) = if wav { ("wav", "output.wav") } else { ("mp4", "output.mp4") };
        let directory = view.project_path.as_deref().and_then(Path::parent)
            .filter(|path| path.is_absolute()).map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        let receiver = cx.prompt_for_new_path(&directory, Some(default_name));
        cx.spawn(async move |this, cx| {
            let Ok(choice) = receiver.await else { return };
            let _ = this.update(cx, |view, cx| {
                if !view.export_dialog_open || view.export_wav != wav {
                    return;
                }
                match choice {
                    Ok(Some(path)) if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case(extension)) => {
                        view.export_path = Some(path);
                        view.export_error = None;
                    }
                    Ok(Some(_)) => {
                        view.export_path = None;
                        view.export_error = Some(format!("拡張子 .{extension} の保存先を指定してください。"));
                    }
                    Ok(None) => return,
                    Err(error) => view.export_error = Some(format!("保存先を選べませんでした: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    });
    let close = cx.listener(|this, _, window, cx| {
        this.export_dialog_open = false;
        window.focus(&this.focus_handle);
        cx.notify();
    });
    let set_1080 = cx.listener(|this, _, _, cx| {
        this.export_width = 1920;
        this.export_height = 1080;
        cx.notify();
    });
    let set_720 = cx.listener(|this, _, _, cx| {
        this.export_width = 1280;
        this.export_height = 720;
        cx.notify();
    });
    let lower_video_rate = cx.listener(|this, _, _, cx| {
        this.export_video_bitrate_kbps = this
            .export_video_bitrate_kbps
            .saturating_sub(1000)
            .max(1000);
        cx.notify();
    });
    let raise_video_rate = cx.listener(|this, _, _, cx| {
        this.export_video_bitrate_kbps = this
            .export_video_bitrate_kbps
            .saturating_add(1000)
            .min(100_000);
        cx.notify();
    });
    let lower_audio_rate = cx.listener(|this, _, _, cx| {
        this.export_audio_bitrate_kbps = this.export_audio_bitrate_kbps.saturating_sub(32).max(32);
        cx.notify();
    });
    let raise_audio_rate = cx.listener(|this, _, _, cx| {
        this.export_audio_bitrate_kbps = this.export_audio_bitrate_kbps.saturating_add(32).min(512);
        cx.notify();
    });
    let start_export = cx.listener(move |this, _, _, cx| {
        if !this.packages.enabled("publish") || this.export_job.is_some() {
            return;
        }
        let length = export_range::scene_frames(&this.project);
        let editor = this.export_range_editor.as_ref().expect("export dialog initialized");
        if editor.is_composing(cx) {
            return;
        }
        let range = match editor.range(length, cx) {
            Ok(range) => range,
            Err(message) => {
                this.export_error = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(path) = this.export_path.clone() else {
            this.export_error = Some("保存先を指定してください。".into());
            cx.notify();
            return;
        };
        let settings = export::ExportSettings {
            video_bitrate_kbps: this.export_video_bitrate_kbps,
            audio_bitrate_kbps: this.export_audio_bitrate_kbps,
        };
        let sidecars = this.export_sidecars;
        let encoder = this.encoder;
        let (mut project, scene_index) = if !wav && (sidecars.materials || sidecars.voice_list) {
            (project_for_save(&this.project, this.active_scene_index).into_owned(), this.active_scene_index)
        } else {
            project_for_render(this)
        };
        let scene = if scene_index == 0 { &mut project } else { &mut project.additional_scenes[scene_index - 1] };
        if !wav {
            scene.width = this.export_width;
            scene.height = this.export_height;
        }
        let total_frames = range.map_or_else(|| {
            if length == 0 && !wav { u64::from(scene.frame_rate_num) } else { length }
        }, export_range::FrameRange::len);
        let progress = Arc::new(ExportProgress::default());
        let polled_progress = progress.clone();
        this.export_job = Some(ExportJob { progress: progress.clone(), total_frames });
        this.export_error = None;
        this.status = "書き出しを準備中";
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let report = |frame| progress.frame.store(frame, Ordering::Relaxed);
                    if wav {
                        export::export_scene_wav(&project, scene_index, &path, &progress.cancel, range, report)?;
                        Ok(None)
                    } else {
                        let prepared = sidecars.prepare(&project, scene_index, &path, range)?;
                        crate::hardware::with_encoder(encoder, || {
                            scene_render::export(&project, scene_index, &path, settings, &progress.cancel, range, report)
                        })?;
                        Ok(prepared.and_then(export_sidecars::Prepared::publish))
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.export_job = None;
                view.status = match result {
                    Ok(None) => {
                        view.export_path = None;
                        view.export_dialog_open = false;
                        "書き出しが完了しました"
                    }
                    Ok(Some(warning)) => {
                        view.export_error = Some(warning);
                        "動画を書き出しました（一部の付随ファイルを保存できませんでした）"
                    }
                    Err(error) if error == export::EXPORT_CANCELLED => {
                        view.export_dialog_open = false;
                        "書き出しをキャンセルしました"
                    }
                    Err(error) => {
                        view.export_error = Some(error);
                        "書き出しに失敗しました"
                    }
                };
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                Timer::after(std::time::Duration::from_millis(150)).await;
                let rendering = this.update(cx, |view, cx| {
                    let still_rendering = view.export_job.as_ref()
                        .is_some_and(|job| Arc::ptr_eq(&job.progress, &polled_progress));
                    if still_rendering {
                        cx.notify();
                    }
                    still_rendering
                });
                if !rendering.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    });
    if let Some(job) = &view.export_job {
        let canceling = job.progress.cancel.load(Ordering::Relaxed);
        let frame = job.progress.frame.load(Ordering::Relaxed).min(job.total_frames);
        let progress = if canceling {
            "Canceling…".to_owned()
        } else {
            format!("{} / {} frames", frame, job.total_frames)
        };
        return div()
            .absolute().top_0().bottom_0().left_0().right_0().occlude()
            .flex().items_center().justify_center()
            .bg(rgba(0x00000099))
            .child(popup::movable(
                div().id("export-panel").w(px(460.)).max_w_full().flex().flex_col().gap(px(7.)).p(px(10.))
                    .bg(palette.window).text_color(palette.foreground)
                    .child(section_title(title))
                    .child(progress)
                    .when(!canceling, |dialog| dialog.child(file_button(
                        "Cancel export", "stop-export", palette,
                        cx.listener(|this, _, _, cx| {
                            if let Some(job) = &this.export_job {
                                job.progress.cancel.store(true, Ordering::Relaxed);
                            }
                            cx.notify();
                        }),
                    ))),
            ))
            .into_any_element();
    }
    let selected_path = view
        .export_path
        .as_deref()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "No output file selected".into());
    let range_editor = view.export_range_editor.as_ref().expect("export dialog initialized");
    let duration_frames = export_range::scene_frames(&view.project);
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000099))
        .child(popup::movable(
            div().id("export-panel")
                .track_focus(&range_editor.focus)
                .tab_group()
                .w(px(460.)).max_w_full()
                .flex()
                .flex_col()
                .gap(px(7.))
                .p(px(10.))
                .bg(palette.window)
                .border_1()
                .border_color(palette.border)
                .text_color(palette.foreground)
                .child(section_title(title))
                .child(div().flex().gap(px(6.)).children(
                    [(false, "MP4（動画）", "export-format-mp4"), (true, "WAV（音声）", "export-format-wav")]
                        .map(|(audio, label, id)| file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                            if view.export_wav != audio {
                                view.export_wav = audio;
                                view.export_path = None;
                                view.export_error = None;
                                cx.notify();
                            }
                        }))),
                ))
                .child(div().text_size(px(11.)).child(if wav {
                    "WAV / PCM 16-bit / 48 kHz / ステレオ"
                } else {
                    "MP4 / H.264 + AAC"
                }))
                .when(!wav, |dialog| dialog
                .child(div().text_size(px(11.)).child(format!(
                    "Video size: {} × {}",
                    view.export_width, view.export_height
                )).on_scroll_wheel(crate::wheel::control(cx, "export-size-wheel", |view, steps, _, cx| {
                    let delta = steps.saturating_mul(16);
                    view.export_width = view.export_width.saturating_add_signed(delta).max(16);
                    view.export_height = view.export_height.saturating_add_signed(delta).max(16);
                    cx.notify();
                })))
                .child(
                    div()
                        .flex()
                        .gap(px(5.))
                        .child(file_button("1080p", "export-1080", palette, set_1080))
                        .child(file_button("720p", "export-720", palette, set_720)),
                )
                .child(div().text_size(px(11.)).child(format!("エンコーダー: {}", view.encoder.label())))
                .child(div().flex().flex_wrap().gap(px(5.)).children(
                    crate::hardware::available().iter().copied().map(|encoder| {
                            let selected = view.encoder == encoder;
                            file_button(encoder.label(), encoder.label(), palette,
                                cx.listener(move |view, _, _, cx| {
                                    view.encoder = encoder;
                                    view.export_error = None;
                                    cx.notify();
                                }))
                                .when(selected, |button| button.border_1().border_color(palette.border))
                        }),
                ))
                .child(div().text_size(px(11.)).child(format!(
                    "Video bitrate: {} kbps",
                    view.export_video_bitrate_kbps
                )).on_scroll_wheel(crate::wheel::control(cx, "export-video-bitrate-wheel", |view, steps, _, cx| {
                    view.export_video_bitrate_kbps = view.export_video_bitrate_kbps.saturating_add_signed(steps.saturating_mul(1000)).clamp(1000, 100_000);
                    cx.notify();
                })))
                .child(
                    div()
                        .flex()
                        .gap(px(5.))
                        .child(file_button(
                            "− 1 Mbps",
                            "video-rate-down",
                            palette,
                            lower_video_rate,
                        ))
                        .child(file_button(
                            "+ 1 Mbps",
                            "video-rate-up",
                            palette,
                            raise_video_rate,
                        )),
                )
                .child(div().text_size(px(11.)).child(format!(
                    "Audio bitrate: {} kbps",
                    view.export_audio_bitrate_kbps
                )).on_scroll_wheel(crate::wheel::control(cx, "export-audio-bitrate-wheel", |view, steps, _, cx| {
                    view.export_audio_bitrate_kbps = view.export_audio_bitrate_kbps.saturating_add_signed(steps.saturating_mul(32)).clamp(32, 512);
                    cx.notify();
                })))
                .child(
                    div()
                        .flex()
                        .gap(px(5.))
                        .child(file_button(
                            "− 32 kbps",
                            "audio-rate-down",
                            palette,
                            lower_audio_rate,
                        ))
                        .child(file_button(
                            "+ 32 kbps",
                            "audio-rate-up",
                            palette,
                            raise_audio_rate,
                        )),
                )
                )
                .child(export_range_editor::controls(range_editor, view, duration_frames, palette, cx))
                .when(!wav, |dialog| dialog
                    .child(div().flex().flex_wrap().items_center().gap(px(8.))
                        .child(dialog_checkbox("export-caption-sidecar", "テキスト字幕（SRT）", view.export_sidecars.subtitles, palette,
                            cx.listener(|view, _, _, cx| {
                                view.export_sidecars.subtitles = !view.export_sidecars.subtitles;
                                view.export_error = None;
                                save_workspace(view);
                                cx.notify();
                            })))
                        .child(dialog_checkbox("export-voice-subtitles", "ボイス字幕（SUB）", view.export_sidecars.voice_subtitles, palette,
                            cx.listener(|view, _, _, cx| {
                                view.export_sidecars.voice_subtitles = !view.export_sidecars.voice_subtitles;
                                view.export_error = None;
                                save_workspace(view);
                                cx.notify();
                            })))
                        .when(view.export_sidecars.voice_subtitles, |row| row.child(dialog_checkbox(
                            "export-voice-subtitle-character", "話者名を含める", view.export_sidecars.include_character, palette,
                            cx.listener(|view, _, _, cx| {
                                view.export_sidecars.include_character = !view.export_sidecars.include_character;
                                view.export_error = None;
                                save_workspace(view);
                                cx.notify();
                            }),
                        )))
                        .child(dialog_checkbox("export-material-sidecar", "素材一覧（CSV）", view.export_sidecars.materials, palette,
                            cx.listener(|view, _, _, cx| {
                                view.export_sidecars.materials = !view.export_sidecars.materials;
                                view.export_error = None;
                                save_workspace(view);
                                cx.notify();
                            })))
                        .child(dialog_checkbox("export-voice-sidecar", "セリフ一覧（CSV）", view.export_sidecars.voice_list, palette,
                            cx.listener(|view, _, _, cx| {
                                view.export_sidecars.voice_list = !view.export_sidecars.voice_list;
                                view.export_error = None;
                                save_workspace(view);
                                cx.notify();
                            })))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .text_size(px(10.))
                                .child(selected_path),
                        )
                        .child(file_button(
                            "参照…",
                            "browse-export-path",
                            palette,
                            browse,
                        )),
                )
                .children(view.export_error.as_ref().map(|error| {
                    div().text_size(px(11.)).child(error.clone())
                }))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(file_button("キャンセル", "cancel-export", palette, close))
                        .child(file_button("書き出し", "start-export", palette, start_export)),
                ),
        ))
        .into_any_element()
}


