use super::{Gallery, file_button};
use crate::document::{EditCommand, TransformProperty};
use svvm_core::animation::{InterpolationMode, Keyframe};
use dynamic_aero2_for_gpui::{Palette, text_input::TextInput};
use gpui::{Context, Entity, Focusable, IntoElement, Window, div, prelude::*, px};
use std::{
    io::{BufReader, Read},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

static NEXT_EDIT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Region {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    frame: u64,
    x: f32,
    y: f32,
}

type Matcher = unsafe extern "C" fn(*const u8, usize, usize, *const u8, usize, usize, usize, usize, usize) -> usize;

fn track_stream(
    matcher: Matcher,
    mut read_frame: impl FnMut(&mut [u8]) -> bool,
    size: (usize, usize),
    initial: Region,
    search: usize,
    max_frames: u64,
) -> Vec<Point> {
    let mut pixels = vec![0; size.0 * size.1];
    if !read_frame(&mut pixels)
        || initial.width < 2
        || initial.height < 2
        || initial.x + initial.width > size.0
        || initial.y + initial.height > size.1
    {
        return Vec::new();
    }
    let template: Vec<_> = (0..initial.height)
        .flat_map(|y| {
            pixels[(initial.y + y) * size.0 + initial.x
                ..(initial.y + y) * size.0 + initial.x + initial.width]
                .iter()
                .copied()
        })
        .collect();
    let mut region = initial;
    let mut points = vec![Point {
        frame: 0,
        x: (region.x + region.width / 2) as f32,
        y: (region.y + region.height / 2) as f32,
    }];
    for frame in 1..max_frames {
        if !read_frame(&mut pixels) {
            break;
        }
        // Buffers have the exact sizes established above. The image stays pinned for the stream.
        let offset = unsafe { matcher(pixels.as_ptr(), size.0, size.1, template.as_ptr(),
            region.x, region.y, region.width, region.height, search) };
        if offset == usize::MAX { break; }
        let (x, y) = (offset % size.0, offset / size.0);
        region.x = x;
        region.y = y;
        points.push(Point {
            frame,
            x: (x + region.width / 2) as f32,
            y: (y + region.height / 2) as f32,
        });
    }
    points
}

fn decode_and_track(
    path: &std::path::Path,
    offset: f64,
    fps: f64,
    size: (usize, usize),
    region: Region,
    max_frames: u64,
    active: impl Fn() -> bool,
) -> Result<Vec<Point>, String> {
    if !offset.is_finite() || offset < 0. || !fps.is_finite() || fps <= 0. {
        return Err("開始位置・fpsを確認してください".into());
    }
    let image = crate::plugins::native::kernel("acting")?;
    let matcher = unsafe { image.symbol::<Matcher>()? };
    let filter = format!("fps={fps},scale=320:{}:flags=area,format=gray", size.1);
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-ss"])
        .arg(offset.to_string())
        .arg("-i")
        .arg(path)
        .args(["-vf", &filter, "-frames:v"])
        .arg(max_frames.to_string())
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("ffmpegを起動できません: {e}"))?;
    let mut reader = BufReader::new(child.stdout.take().ok_or("ffmpegの出力を読めません")?);
    let mut eof = false;
    let points = track_stream(
        *matcher,
        |frame| {
            if !active() {
                return false;
            }
            eof = reader.read_exact(frame).is_err();
            !eof
        },
        size,
        region,
        16,
        max_frames,
    );
    // Stop decoding when the target is lost. Waiting with a full pipe would deadlock.
    let stopped = !eof && (points.len() as u64) < max_frames;
    if stopped {
        let _ = child.kill();
    }
    drop(reader);
    let status = child
        .wait()
        .map_err(|e| format!("ffmpegの終了待ちに失敗: {e}"))?;
    if !stopped && !status.success() {
        return Err("ffmpegで動画フレームを読み込めませんでした".into());
    }
    Ok(points)
}

pub(super) struct Edit {
    id: u64,
    session: Arc<()>,
    path: Option<PathBuf>,
    inputs: [Entity<TextInput>; 5],
    result: String,
    busy: bool,
}
pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let video = view
        .project
        .tracks
        .iter()
        .filter(|t| t.visible)
        .flat_map(|t| &t.clips)
        .find(|clip| {
            matches!(clip.kind, crate::document::ClipKind::Video)
                && !clip.hidden
                && clip.source.is_some()
                && view.project.current_frame >= clip.start_frame
                && view.project.current_frame
                    < clip.start_frame.saturating_add(clip.duration_frames)
        });
    let path = video
        .and_then(|clip| clip.source.as_ref())
        .map(PathBuf::from);
    let offset = video.map_or(0., |clip| {
        let frame = view.project.current_frame - clip.start_frame;
        (clip.source_start_frame as f64 + frame as f64 * clip.playback.rate())
            * f64::from(view.project.frame_rate_den)
            / f64::from(view.project.frame_rate_num)
    });
    let inputs = ["20", "20", "40", "40", &offset.to_string()]
        .map(|text| cx.new(|cx| TextInput::new(text.to_owned(), view.theme, cx).with_height(24.)));
    view.tracking = Some(Edit {
        id: NEXT_EDIT.fetch_add(1, Ordering::Relaxed),
        session: Arc::new(()),
        path,
        inputs,
        result: "ROIは320px幅の縮小動画座標です。位置を適用するクリップを選択してください。".into(),
        busy: false,
    });
    view.open_menu = None;
    window.focus(
        &view.tracking.as_ref().unwrap().inputs[0]
            .read(cx)
            .focus_handle(cx),
    );
    cx.notify();
}
pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.tracking = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

pub(super) fn dialog(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let Some(edit) = &view.tracking else {
        return super::studio_dialog("モーショントラッキング", 420., palette, div());
    };
    let id = edit.id;
    let choose = cx.listener(move |view, _, window, cx| {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("追跡する動画を選択".into()),
        });
        let key = view.project_key.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await {
                let path = paths.pop();
                let _ = this.update_in(cx, |view, _, cx| {
                    if view.project_key == key
                        && view.tracking.as_ref().is_some_and(|edit| edit.id == id)
                    {
                        if let Some(edit) = view.tracking.as_mut() {
                            edit.path = path;
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    });
    let path = edit
        .path
        .as_ref()
        .map_or("動画未選択".into(), |p| p.display().to_string());
    let inputs = edit.inputs.clone();
    let run = cx.listener(move |view, _, window, cx| {
        let Some(edit) = view.tracking.as_mut().filter(|edit| edit.id == id) else {
            return;
        };
        if edit.busy {
            return;
        }
        let Some(path) = edit.path.clone() else {
            edit.result = "先に動画を選んでください".into();
            cx.notify();
            return;
        };
        let Some(target) = view.selected_clip else {
            edit.result =
                "位置を適用するテキスト／画像／モザイクのクリップを選択してください".into();
            cx.notify();
            return;
        };
        let values = edit
            .inputs
            .each_ref()
            .map(|input| input.read(cx).text().parse::<f64>().unwrap_or(f64::NAN));
        let [x, y, w, h, offset] = values;
        if ![x, y, w, h, offset].into_iter().all(f64::is_finite)
            || [x, y, w, h].into_iter().any(|v| v < 0. || v > 3200.)
            || w < 2.
            || h < 2.
            || offset < 0.
        {
            edit.result = "矩形 (x,y,w,h) と開始位置を確認してください".into();
            cx.notify();
            return;
        }
        let region = Region {
            x: x as usize,
            y: y as usize,
            width: w as usize,
            height: h as usize,
        };
        let fps = f64::from(view.project.frame_rate_num) / f64::from(view.project.frame_rate_den);
        let frame_start = view.project.current_frame;
        let (width, height) = (view.project.width as usize, view.project.height as usize);
        let Some(clip) = view
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find(|clip| clip.id == target)
        else {
            edit.result = "対象クリップがありません".into();
            cx.notify();
            return;
        };
        let frame_end = clip.start_frame.saturating_add(clip.duration_frames);
        if frame_start < clip.start_frame || frame_start >= frame_end {
            edit.result = "再生位置を対象クリップ内に移動してください".into();
            cx.notify();
            return;
        }
        let max_frames = frame_end - frame_start;
        let session = Arc::downgrade(&edit.session);
        let key = view.project_key.clone();
        edit.busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let scaled_height = (height * 320 / width).max(2);
                    let dims = (320, scaled_height);
                    if region.x + region.width > dims.0 || region.y + region.height > dims.1 {
                        return Err("ROIが縮小動画の範囲外です".into());
                    }
                    let points = decode_and_track(&path, offset, fps, dims, region, max_frames, || session.strong_count() > 0)?;
                    if points.len() < 2 {
                        return Err("矩形が追跡できませんでした".into());
                    }
                    Ok((dims, points))
                })
                .await;
            let _ = this.update_in(cx, |view, _, cx| {
                let Some(edit) = view.tracking.as_mut().filter(|edit| edit.id == id) else {
                    return;
                };
                edit.busy = false;
                if view.project_key != key {
                    return;
                }
                match result {
                    Ok((dims, points)) => {
                        let clips = view.project.tracks.iter().flat_map(|t| &t.clips);
                        let Some(clip) = clips.into_iter().find(|clip| clip.id == target) else {
                            edit.result = "対象クリップがありません".into();
                            cx.notify();
                            return;
                        };
                        // Keep keys outside the successfully tracked interval.
                        let tracked = points.len() as u64;
                        let old_x = clip.keyframes(TransformProperty::PositionX);
                        let old_y = clip.keyframes(TransformProperty::PositionY);
                        let initial_x = clip.value_at(TransformProperty::PositionX, frame_start);
                        let initial_y = clip.value_at(TransformProperty::PositionY, frame_start);
                        let (start_x, start_y) = (points[0].x, points[0].y);
                        let mut keys_x = old_x
                            .iter()
                            .copied()
                            .filter(|k| {
                                k.frame < frame_start
                                    || k.frame >= frame_start.saturating_add(tracked)
                            })
                            .collect::<Vec<_>>();
                        let mut keys_y = old_y
                            .iter()
                            .copied()
                            .filter(|k| {
                                k.frame < frame_start
                                    || k.frame >= frame_start.saturating_add(tracked)
                            })
                            .collect::<Vec<_>>();
                        for point in points {
                            let frame = frame_start + point.frame;
                            let x = initial_x + (point.x - start_x) / dims.0 as f32 * width as f32;
                            let y = initial_y + (point.y - start_y) / dims.1 as f32 * height as f32;
                            keys_x.push(Keyframe {
                                frame,
                                value: x,
                                interpolation: InterpolationMode::Linear,
                            });
                            keys_y.push(Keyframe {
                                frame,
                                value: y,
                                interpolation: InterpolationMode::Linear,
                            });
                        }
                        keys_x.sort_by_key(|key| key.frame);
                        keys_y.sort_by_key(|key| key.frame);
                        let command = EditCommand::Batch(vec![
                            EditCommand::SetPropertyAnimation {
                                clip_id: target,
                                property: TransformProperty::PositionX,
                                keys: keys_x,
                                base: None,
                            },
                            EditCommand::SetPropertyAnimation {
                                clip_id: target,
                                property: TransformProperty::PositionY,
                                keys: keys_y,
                                base: None,
                            },
                        ]);
                        if let Err(error) = view.history.execute(&mut view.project, command) {
                            edit.result = error;
                        } else {
                            edit.result = format!("{tracked} フレームの位置に追跡キーを適用しました（Ctrl+Z で元に戻す）");
                            view.status = "モーショントラッキングを適用しました";
                            super::schedule_autosave(view, cx);
                        }
                    }
                    Err(error) => edit.result = error,
                }
                cx.notify();
            });
        })
        .detach();
    });
    super::studio_dialog(
        "モーショントラッキング",
        460.,
        palette,
        div()
            .p(px(12.))
            .gap(px(8.))
            .flex()
            .flex_col()
            .child(file_button("動画を選択", "tracking-video", palette, choose))
            .child(div().text_color(palette.muted).child(path))
            .child(
                div()
                    .text_color(palette.muted)
                    .child("縮小動画 (320px幅) ROI: x, y, 幅, 高さ、および動画開始位置 (秒)"),
            )
            .child(
                div().flex().gap(px(4.)).children(
                    inputs
                        .into_iter()
                        .enumerate().map(|(i, input)| {
                            let (min, max, step) = match i {
                                0 | 1 => (0., 3200., 1.),
                                2 | 3 => (2., 3200., 1.),
                                _ => (0., f64::MAX, 0.1),
                            };
                            div().w(px(70.)).on_scroll_wheel(crate::wheel::field(cx, &input, min, max, step)).child(input)
                        }),
                ),
            )
            .child(div().child(edit.result.clone()))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(file_button(
                        if edit.busy {
                            "キャンセル"
                        } else {
                            "閉じる"
                        },
                        "tracking-cancel",
                        palette,
                        cx.listener(|view, _, window, cx| cancel(view, window, cx)),
                    ))
                    .child(file_button(
                        if edit.busy {
                            "追跡中…"
                        } else {
                            "追跡して適用"
                        },
                        "tracking-run",
                        palette,
                        run,
                    )),
            ),
    )
}

#[test]
fn tracks_synthetic_translation_and_rejects_flat_templates() {
    let image = crate::plugins::native::kernel("acting").unwrap();
    let matcher = unsafe { image.symbol::<Matcher>().unwrap() };
    let (w, h) = (48, 32);
    let mut a = vec![0; w * h];
    for y in 8..14 {
        for x in 10..16 {
            a[y * w + x] = ((x * 17 + y * 31) % 240 + 10) as u8;
        }
    }
    let mut b = vec![0; w * h];
    for y in 11..17 {
        for x in 15..21 {
            b[y * w + x] = a[(y - 3) * w + x - 5];
        }
    }
    let mut frames = [Some(a), Some(b)].into_iter();
    let points = track_stream(
        *matcher,
        |buffer| {
            frames.next().flatten().is_some_and(|frame| {
                buffer.copy_from_slice(&frame);
                true
            })
        },
        (w, h),
        Region {
            x: 10,
            y: 8,
            width: 6,
            height: 6,
        },
        10,
        2,
    );
    assert_eq!(points.len(), 2);
    assert_eq!((points[1].x, points[1].y), (18., 14.));
    let flat = vec![0; w * h];
    assert_eq!(unsafe { matcher(flat.as_ptr(), w, h, flat.as_ptr(), 1, 1, 6, 6, 5) }, usize::MAX);
}
#[test]
fn tracks_a_synthetic_ffmpeg_video() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        return;
    }
    let path = std::env::temp_dir().join(format!(
        "svvm-track-{}.nut",
        crate::recovery::new_session_key()
    ));
    let output = Command::new("ffmpeg")
        .args([
            "-v", "error", "-f", "lavfi", "-i",
            "color=black:s=320x180:r=4:d=1[bg];color=white:s=12x12:r=4:d=1[fg];[bg][fg]overlay=x=10+20*t:y=20+12*t",
            "-c:v", "rawvideo", "-pix_fmt", "gray", "-f", "nut",
        ])
        .arg(&path)
        .output()
        .expect("ffmpeg should start");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let points = decode_and_track(
        &path,
        0.,
        4.,
        (320, 180),
        Region {
            x: 8,
            y: 18,
            width: 16,
            height: 16,
        },
        4,
        || true,
    );
    let _ = std::fs::remove_file(path);
    let points = points.expect("generated video should decode");
    assert_eq!(points.len(), 4);
    assert!(points.last().unwrap().x > points[0].x);
}
