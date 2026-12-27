use crate::document::{Clip, ClipKind, Project, clip};
use crate::subtitles;
use gpui::{Context, PathPromptOptions};
use std::path::{Path, PathBuf};
use crate::{
    Gallery, ThemeKind, clip_selection, editor_menu_command, insertion_layer, item_placement,
    recent_media, report_project_error, restart_playback_from_cursor, save_workspace,
    schedule_autosave,
};

pub(super) fn media_direction_toggle(view: &Gallery, theme: ThemeKind, cx: &Context<Gallery>) -> gpui::Stateful<gpui::Div> {
    editor_menu_command("複数素材を横に並べる", None, view.horizontal_media, view.packages.enabled("library"), theme, cx, |view, _, _| {
        view.horizontal_media = !view.horizontal_media;
        save_workspace(view);
    })
}

pub(super) fn paste_image(view: &mut Gallery, _: &mut gpui::Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    let image = cx.read_from_clipboard().into_iter().flat_map(|item| item.into_entries())
        .find_map(|entry| match entry {
            gpui::ClipboardEntry::Image(image) => Some(image),
            _ => None,
        });
    let Some(image) = image else {
        report_project_error(view, "画像を貼り付けられません", "画像をコピーしてください。".into());
        cx.notify();
        return;
    };
    let paths = cx.background_executor().spawn(async move {
        let dir = crate::plugins::data_root()?.join("clipboard");
        store_image(&dir, image.bytes()).map(|path| vec![path])
    });
    import_paths(view, None, None, paths, cx);
}

fn store_image(dir: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};
    use std::{fs, io::{Read, Write}};
    if bytes.len() > 64 * 1024 * 1024 { return Err("画像は64 MiBまでです。".into()); }
    let ext = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::WebP) => "webp",
        Ok(image::ImageFormat::Gif) => "gif",
        Ok(image::ImageFormat::Bmp) => "bmp",
        Ok(image::ImageFormat::Tiff) => "tiff",
        _ => return Err("未対応の画像形式です。".into()),
    };
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{:x}.{ext}", Sha256::digest(bytes)));
    match fs::File::create_new(&path) {
        Ok(mut file) => {
            if let Err(e) = file.write_all(bytes) {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(e.to_string());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let info = path.symlink_metadata().map_err(|e| e.to_string())?;
            let conflict = "保存先の画像が変更されています。";
            if !info.is_file() || info.len() != bytes.len() as u64 { return Err(conflict.into()); }
            let mut file = fs::File::open(&path).map_err(|e| e.to_string())?;
            let mut buf = [0; 8192];
            for chunk in bytes.chunks(buf.len()) {
                let part = &mut buf[..chunk.len()];
                file.read_exact(part).map_err(|e| e.to_string())?;
                if part != chunk { return Err(conflict.into()); }
            }
        }
        Err(e) => return Err(e.to_string()),
    }
    Ok(path)
}

#[test]
fn clipboard_keeps_images_and_refuses_to_overwrite_changes() {
    let dir = std::env::temp_dir().join(format!("svvm-paste-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let png = include_bytes!("../../../assets/svvm.png");
    let path = store_image(&dir, png).unwrap();
    assert_eq!(store_image(&dir, png).unwrap(), path);
    assert_eq!(std::fs::read(&path).unwrap(), png);
    assert!(store_image(&dir, b"<svg/>").is_err());
    std::fs::write(&path, "edited").unwrap();
    assert!(store_image(&dir, png).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"edited");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

pub(super) fn open_media_import(view: &Gallery, expected: Option<ClipKind>, title: &'static str, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: true, prompt: Some(title.into()),
    });
    import_paths(view, expected, None, async move {
        receiver.await.map_err(|e| e.to_string())?.map_err(|e| e.to_string()).map(Option::unwrap_or_default)
    }, cx);
}

pub(super) fn import_paths(view: &Gallery, expected: Option<ClipKind>, drop_target: Option<(u64, u64)>,
    paths: impl Future<Output = Result<Vec<PathBuf>, String>> + 'static, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let (preferred, frame) = drop_target.map_or_else(
        || (view.project.tracks.get(insertion_layer(view, None)).map(|track| track.id), view.project.current_frame),
        |(id, frame)| (Some(id), frame));
    let generation = view.autosave_generation;
    let horizontal = view.horizontal_media;
    let fps = (view.project.frame_rate_num, view.project.frame_rate_den);
    cx.spawn(async move |this, cx| {
        let imported = match paths.await {
            Ok(paths) if !paths.is_empty() => cx.background_executor().spawn(async move {
                prepare(&paths, expected, frame, fps, horizontal).map(|clips| (paths, clips))
            }).await,
            Err(error) => Err(error),
            _ => return,
        };
        let _ = this.update(cx, |view, cx| {
            if !view.packages.enabled("library") { return; }
            if view.project_key != key || view.active_scene_index != scene {
                view.status = "読み込みを中止しました。シーンが変わりました";
            } else {
                match imported.and_then(|(paths, clips)| {
                    let target = media_target(&view.project, preferred, generation, view.autosave_generation)?;
                    add_imported_media(view, paths, clips, target, horizontal)
                }) {
                    Ok(()) => {
                        if drop_target.is_some() { view.project.current_frame = frame; }
                        schedule_autosave(view, cx);
                        restart_playback_from_cursor(view, cx);
                    }
                    Err(error) => report_project_error(view, "素材を読み込めませんでした", error),
                }
            }
            cx.notify();
        });
    }).detach();
}

fn media_target(project: &Project, preferred: Option<u64>, requested: u64, current: u64) -> Result<usize, String> {
    // An edit can delete a layer and reuse its numeric ID while the file picker is open.
    if requested != current {
        return Err("読み込み中にプロジェクトが変更されました。配置先を選び直してください。".into());
    }
    match preferred {
        Some(id) => project.tracks.iter().position(|track| track.id == id).ok_or_else(|| "読み込み先のレイヤーがありません。".into()),
        None if project.tracks.is_empty() => Ok(0),
        _ => Err("読み込み先のレイヤーがありません。".into()),
    }
}

fn add_imported_media(
    view: &mut Gallery, paths: Vec<PathBuf>, mut clips: Vec<(usize, Clip)>,
    preferred: usize, horizontal: bool,
) -> Result<(), String> {
    let mut id = view.project.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max().unwrap_or(0);
    for (_, clip) in &mut clips {
        id = id.checked_add(1).ok_or("アイテムIDを確保できませんでした")?;
        clip.id = id;
    }
    let ids = clips.iter().map(|(_, clip)| clip.id).collect();
    if !horizontal && clips.len() > 1 && !paths.iter().any(|path| subtitles::supported(path)) {
        item_placement::stack(&mut view.project, &mut view.history, preferred, clips)?;
    } else {
        item_placement::add(&mut view.project, &mut view.history, preferred, clips)?;
    }
    clip_selection::select_added(view, ids, Some(id));
    view.reveal_selected_layer();
    view.status = "素材をタイムラインに追加しました";
    if let Err(error) = recent_media::remember(&mut view.recent_media, paths) {
        eprintln!("最近使った素材を保存できません: {error}");
        view.status = "素材を追加しましたが履歴を保存できませんでした";
    }
    Ok(())
}

fn prepare(
    paths: &[PathBuf], expected: Option<ClipKind>, mut frame: u64, fps: (u32, u32), horizontal: bool,
) -> Result<Vec<(usize, Clip)>, String> {
    if !horizontal && paths.len() > 1000 { return Err("一度に縦に配置できる素材は1000個までです。".into()); }
    let fps_value = f64::from(fps.0) / f64::from(fps.1);
    let mut clips = Vec::new();
    let mut layer = 0;
    let mut subtitle_layers = Vec::new();
    for path in paths {
        let error = |reason: &str| format!("{}: {reason}", path.display());
        if expected.is_none() && subtitles::supported(path) {
            let cues = subtitles::read(path, fps.0, fps.1)?;
            let rows = subtitles::layers(cues, 0).map_err(|reason| error(&reason))?;
            if rows.len() + subtitle_layers.len() > 1000 { return Err(error("字幕のレイヤーが多すぎます。")); }
            subtitle_layers.extend(rows);
            continue;
        }
        let item = if expected.is_none() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")) {
            clip(0, crate::text_file::read(path)?, frame, 90, ClipKind::Text)
        } else {
            let (kind, seconds, _) = crate::probe_import_media(path).map_err(|reason| error(&reason))?;
            if expected.is_some_and(|wanted| std::mem::discriminant(&wanted) != std::mem::discriminant(&kind)) {
                return Err(error("選んだ素材の種別が一致しません"));
            }
            let duration = (seconds.unwrap_or(300. / fps_value) * fps_value).ceil().max(1.) as u64;
            let source = path.to_str().ok_or_else(|| error("ファイル名がUTF-8ではありません"))?;
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or(source);
            Clip { source: Some(source.to_owned()), native_image_size: matches!(kind, ClipKind::Image),
                ..clip(0, name, frame, duration, kind) }
        };
        let end = frame.checked_add(item.duration_frames).ok_or("素材がタイムラインの範囲を超えます")?;
        clips.push((layer, item));
        if horizontal { frame = end; } else { layer += 1; }
    }
    let first = clips.last().map_or(0, |(row, _)| row + 1);
    for (index, row) in subtitle_layers.into_iter().enumerate() {
        clips.extend(row.into_iter().map(|clip| (first + index, clip)));
    }
    Ok(clips)
}

#[test]
fn media_target_rejects_disappeared_or_reused_layers() {
    let mut project = Project::sample();
    let layer = project.tracks.pop().unwrap();
    assert!(media_target(&project, Some(layer.id), 3, 3).is_err());
    let id = layer.id;
    project.tracks.push(crate::document::Track::empty_layer(id));
    assert!(media_target(&project, Some(id), 3, 4).is_err());
    assert_eq!(media_target(&project, Some(id), 4, 4), Ok(project.tracks.len() - 1));
}

#[test]
fn text_is_editable_and_uses_drop_frame_in_both_orientations() {
    let file = std::env::temp_dir().join(format!("svvm-text-drop-{}.TXT", std::process::id()));
    std::fs::write(&file, "ずんだもん\r\n次の行").unwrap();
    let files = [file.clone(), file];
    let stacked = prepare(&files, None, 23, (30, 1), false).unwrap();
    let sequence = prepare(&files, None, 23, (30, 1), true).unwrap();
    let overflow = prepare(&files, None, u64::MAX - 90, (30, 1), true);
    for malformed in [b"\x00abc".as_slice(), b" \r\n", b"\xff\xfe\x00"] {
        std::fs::write(&files[0], malformed).unwrap();
        assert!(prepare(&files, None, 0, (30, 1), false).is_err());
    }
    std::fs::File::create(&files[0]).unwrap().set_len(1024 * 1024 + 1).unwrap();
    assert!(crate::text_file::read(&files[0]).unwrap_err().contains("1 MiB"));
    std::fs::remove_file(&files[0]).unwrap();
    assert!(matches!(stacked[0].1.kind, ClipKind::Text));
    assert_eq!(stacked[0].1.name, "ずんだもん\n次の行");
    assert!(stacked[0].1.source.is_none());
    assert_eq!((stacked[1].1.start_frame, sequence[1].1.start_frame), (23, 113));
    assert!(overflow.is_err());
}

#[test]
fn subtitles_keep_absolute_times_and_reuse_layers() {
    let first = std::env::temp_dir().join(format!("svvm-subtitle-drop-{}.srt", std::process::id()));
    let second = std::env::temp_dir().join(format!("svvm-subtitle-drop-{}-2.srt", std::process::id()));
    let content = "1\n00:00:01,000 --> 00:00:02,000\nA\n\n2\n00:00:02,000 --> 00:00:03,000\nB\n\n3\n00:00:01,500 --> 00:00:02,500\nC\n";
    std::fs::write(&first, content).unwrap();
    std::fs::write(&second, content).unwrap();

    let horizontal = prepare(&[first.clone()], None, 900, (30, 1), true).unwrap();
    let vertical = prepare(&[first.clone(), second.clone()], None, 900, (30, 1), false).unwrap();
    let text = first.with_extension("txt");
    std::fs::write(&text, "plain").unwrap();
    for orientation in [false, true] {
        let mixed = prepare(&[first.clone(), text.clone()], None, 900, (30, 1), orientation).unwrap();
        assert_eq!(mixed.iter().map(|(row, clip)| (*row, clip.start_frame)).collect::<Vec<_>>(),
            [(0, 900), (1, 30), (1, 60), (2, 45)]);
    }
    std::fs::write(&first, "").unwrap();
    assert!(prepare(&[text.clone(), first.clone()], None, 0, (30, 1), false).is_err());
    std::fs::remove_file(text).unwrap();
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(second).unwrap();

    assert_eq!(horizontal.iter().map(|(_, clip)| clip.start_frame).collect::<Vec<_>>(), [30, 60, 45]);
    assert_eq!(horizontal.iter().map(|(row, _)| *row).collect::<Vec<_>>(), [0, 0, 1]);
    assert_eq!(vertical.iter().map(|(row, _)| *row).collect::<Vec<_>>(), [0, 0, 1, 2, 2, 3]);
}
