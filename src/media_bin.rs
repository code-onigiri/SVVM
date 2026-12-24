mod preset;

use crate::document::ClipKind;
use crate::{Gallery, media_import, thumbnail, waveform};
use dynamic_aero2_for_gpui::{
    Palette,
    text_input::{TextInput, TextInputEvent},
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, img,
    prelude::*, px, rgba,
};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    search: Entity<TextInput>,
    _subscription: Subscription,
    _observer: Subscription,
    items: Vec<Item>,
    presets: Vec<preset::Preset>,
    routes: String,
    editing: HashSet<PathBuf>,
    favorites: HashSet<PathBuf>,
    favorites_only: bool,
}

struct Item {
    path: PathBuf,
    digest: Option<[u8; 32]>,
    kind: ClipKind,
    duration: Option<f64>,
    thumbnail: Option<Arc<gpui::Image>>,
    peaks: Vec<f32>,
}

/// Typed GPUI drag payload; timeline rows accept this and reuse the normal import path.
#[derive(Clone)]
pub(super) struct MediaDrag {
    pub(super) path: PathBuf,
}

struct DragPreview;
impl gpui::Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .bg(rgba(0xe02b2b2b))
            .text_color(gpui::rgb(0xffffff))
            .child("素材を配置")
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let search = cx.new(|cx| {
        TextInput::new(String::new(), view.theme, cx)
            .with_height(24.)
            .with_placeholder("素材・プリセットを検索")
    });
    let _subscription = cx.subscribe_in(&search, window, |view, _, event, window, cx| {
        if matches!(event, TextInputEvent::Cancel) {
            cancel(view, window, cx);
        }
    });
    let _observer = cx.observe(&search, |_, _, cx| cx.notify());
    let focus = cx.focus_handle();
    let query_focus = search.read(cx).focus_handle(cx);
    let mut paths = view.recent_media.clone();
    let favorites = load_favorites(view.project_path.as_deref());
    paths.extend(favorites.iter().cloned());
    paths.extend(
        view.project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .filter_map(|clip| clip.source.as_ref().map(PathBuf::from)),
    );
    paths.retain(|p| !is_pack_path(p));
    paths.extend(crate::preset_pack::template_paths());
    paths.sort();
    paths.dedup();
    view.media_bin = Some(Edit {
        focus,
        search,
        _subscription,
        _observer,
        items: Vec::new(),
        presets: Vec::new(),
        routes: String::new(),
        editing: HashSet::new(),
        favorites,
        favorites_only: false,
    });
    view.open_menu = None;
    window.focus(&query_focus);
    load_paths(view, paths, cx);
    cx.notify();
}

fn is_pack_path(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| ext == "svvmt")
        && crate::plugins::data_root().is_ok_and(|root| path.starts_with(root.join("plugins")))
}

pub(super) fn refresh_templates(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.media_bin else { return };
    edit.presets.retain(|p| !is_pack_path(&p.path));
    load_paths(view, crate::preset_pack::template_paths(), cx);
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.media_bin = None;
    window.focus(&view.focus_handle);
    crate::EditorPane::Media.set_visible(view, false, cx);
}

pub(super) fn focused(view: &Gallery, window: &Window, cx: &App) -> bool {
    view.media_bin
        .as_ref()
        .is_some_and(|edit| edit.search.read(cx).focus_handle(cx).is_focused(window))
}

pub(super) fn dialog(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let Some(edit) = view.media_bin.as_ref() else {
        return div().into_any_element();
    };
    let query = edit.search.read(cx).text().to_lowercase();
    let items = edit
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| (!edit.favorites_only || edit.favorites.contains(&item.path))
            && (query.is_empty() || matches_search(&item.path, &query)));
    let presets = edit.presets.iter().filter(|preset| {
        (!edit.favorites_only || edit.favorites.contains(&preset.path))
            && preset.matches(&query)
    });
    let add = cx.listener(|view, _, window, cx| add_files(view, window, cx));
    let mut panel = div()
        .id("media-bin")
        .track_focus(&edit.focus)
        .tab_index(-1)
        .tab_stop(false)
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .on_drop(cx.listener(|view, files: &gpui::ExternalPaths, _, cx| {
            cx.stop_propagation();
            add_paths(view, files.paths().to_vec(), cx);
        }))
        .when(!edit.routes.is_empty(), |panel| panel.child(
            div().px(px(6.)).text_size(px(11.)).child(edit.routes.clone())
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .p(px(8.))
                .child(edit.search.clone())
                .child(crate::file_button(
                    if edit.favorites_only { "★お気に入り" } else { "☆すべて" },
                    "media-bin-favorites-filter",
                    palette,
                    cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.media_bin {
                            edit.favorites_only = !edit.favorites_only;
                            cx.notify();
                        }
                    }),
                ))
                .child(crate::file_button("追加", "media-bin-add", palette, add)),
        )
        .child(
            div()
                .id("media-bin-list")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(presets.map(|preset| preset.row(edit.favorites.contains(&preset.path), palette, cx)))
                .children(items.map(|(_, item)| media_row(edit.favorites.contains(&item.path), item, palette, cx))),
        );
    panel = panel.child(
        div()
            .px(px(8.))
            .py(px(4.))
            .text_size(px(10.))
            .text_color(palette.muted)
            .flex()
            .items_center()
            .justify_between()
            .child("素材はドラッグで参照配置 · プリセットは設定をコピー")
            .child(crate::file_button(
                "閉じる",
                "media-bin-close",
                palette,
                cx.listener(|view, _, window, cx| cancel(view, window, cx)),
            )),
    );
    panel.into_any_element()
}

fn media_row(is_favorite: bool, item: &Item, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement + use<> {
    let path = item.path.clone();
    let title = item
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("素材")
        .to_owned();
    let details = format!(
        "{}{}",
        kind_label(item.kind),
        item.duration
            .map_or(String::new(), |seconds| format!(" · {:.1}秒", seconds))
    );
    let mut row = div()
        .id(gpui::SharedString::from(format!("media-bin-item:{}", path.display())))
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(58.))
        .flex_shrink_0()
        .px(px(6.))
        .border_1()
        .border_color(palette.border)
        .on_drag(MediaDrag { path: path.clone() }, |_, _, _, cx| cx.new(|_| DragPreview))
        .child(favorite_button(&path, is_favorite, palette, cx))
        .on_click(cx.listener({
            let path = path.clone();
            move |view, _, window, cx| {
                let usages: Vec<_> = view.project.tracks.iter().flat_map(|track| &track.clips)
                    .filter(|clip| clip.source.as_deref() == Some(path.to_string_lossy().as_ref()))
                    .map(|clip| clip.id).collect();
                if usages.is_empty() { return; }
                let next = next_usage_index(&usages, view.selected_clip);
                view.media_bin = None;
                crate::EditorPane::Media.set_visible(view, false, cx);
                crate::reveal_search_hit(view, usages[next], window, cx);
            }
        }))
        .on_mouse_down(gpui::MouseButton::Right, {
            let path = path.clone();
            cx.listener(move |view, _: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let path = path.clone();
                if !externally_editable(&path) {
                    return;
                }
                let Some(bin) = view.media_bin.as_ref() else { return };
                let session = bin.search.entity_id();
                if bin.editing.contains(&path) { return; }
                let Some(bin) = view.media_bin.as_mut() else { return };
                bin.editing.insert(path.clone());
                let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
                let mut initial = file_stamp(&path);
                let Ok(mut child) = std::process::Command::new(opener).arg(&path).spawn() else {
                    view.media_bin.as_mut().unwrap().editing.remove(&path);
                    view.status = "外部アプリを起動できませんでした";
                    cx.notify();
                    return;
                };
                cx.background_executor().spawn(async move { let _ = child.wait(); }).detach();
                cx.spawn(async move |this, cx| {
                    let mut changed = None;
                    for _ in 0..600 {
                        cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                        if !this.update(cx, |view, _| view.media_bin.as_ref().is_some_and(|bin| bin.search.entity_id() == session)).unwrap_or(false) {
                            break;
                        }
                        let Some(stamp) = file_stamp(&path) else {
                            changed = None;
                            continue;
                        };
                        if !stable_change(changed, Some(stamp), initial) {
                            changed = Some(stamp);
                            continue;
                        }
                        if changed == Some(stamp) {
                            let updated = cx.background_executor().spawn({
                                let path = path.clone();
                                async move { load_item(path) }
                            }).await;
                            let Some(updated) = updated else {
                                // A stable but incomplete/invalid write must never replace the last valid item.
                                changed = None;
                                continue;
                            };
                            if file_stamp(&path) != Some(stamp) { changed = None; continue; }
                            let keep_watching = this.update(cx, |view, cx| {
                                let Some(edit) = view.media_bin.as_mut().filter(|bin| bin.search.entity_id() == session) else { return false };
                                if let Some(item) = edit.items.iter_mut().find(|item| item.path == updated.path) {
                                    if updated.digest.is_some() && item.digest == updated.digest { return true; }
                                    if std::mem::discriminant(&item.kind) != std::mem::discriminant(&updated.kind)
                                        || updated.thumbnail.is_none() && updated.peaks.is_empty() {
                                        view.status = "外部保存を読み取れません。直前のプレビューを保持しました";
                                        cx.notify();
                                        return true;
                                    }
                                    *item = updated;
                                    super::invalidate_media(view);
                                    crate::preview_queue::schedule_preview(view, cx);
                                    cx.notify();
                                }
                                true
                            }).unwrap_or(false);
                            if !keep_watching { break; }
                            initial = Some(stamp);
                        }
                        changed = Some(stamp);
                    }
                    let _ = this.update(cx, |view, _| {
                        if let Some(edit) = view.media_bin.as_mut().filter(|bin| bin.search.entity_id() == session) {
                            edit.editing.remove(&path);
                        }
                    });
                }).detach();
            })
        });
    if let Some(preview) = &item.thumbnail {
        row = row.child(
            img(preview.clone())
                .w(px(78.))
                .h(px(44.))
                .object_fit(gpui::ObjectFit::Contain)
                .bg(palette.border),
        );
    } else if !item.peaks.is_empty() {
        row = row.child(waveform_preview(&item.peaks, palette));
    } else {
        row = row.child(
            div()
                .w(px(78.))
                .h(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.border)
                .text_size(px(10.))
                .child(kind_label(item.kind)),
        );
    }
    row.child(
        div()
            .min_w(px(0.))
            .flex_1()
            .child(div().truncate().text_size(px(11.)).child(title))
            .child(
                div()
                    .text_size(px(9.))
                    .text_color(palette.muted)
                    .child(details),
            ),
    )
}

fn waveform_preview(peaks: &[f32], palette: Palette) -> gpui::Div {
    div().w(px(78.)).h(px(44.)).flex().items_center().gap(px(1.))
        .overflow_hidden().bg(palette.border)
        .children(peaks.iter().map(|peak| {
            div().flex_1().h(px((peak * 38.).max(1.))).bg(palette.foreground)
        }))
}

fn favorite_button(path: &std::path::Path, is_favorite: bool, palette: Palette, cx: &Context<Gallery>) -> gpui::Stateful<gpui::Div> {
    let path = path.to_owned();
    crate::file_button(
        if is_favorite { "★" } else { "☆" },
        gpui::SharedString::from(format!("media-bin-favorite:{}", path.display())),
        palette,
        cx.listener(move |view, _, _, cx| {
            let Some(edit) = view.media_bin.as_mut() else { return };
            cx.stop_propagation();
            let mut next = edit.favorites.clone();
            if !next.remove(&path) { next.insert(path.clone()); }
            match save_favorites(view.project_path.as_deref(), &next) {
                Ok(()) => edit.favorites = next,
                Err(error) => crate::report_project_error(view, "お気に入りを保存できません", error),
            }
            cx.notify();
        }),
    )
}

fn externally_editable(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "png" | "wav"))
}

fn file_stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn stable_change(
    previous: Option<(std::time::SystemTime, u64)>,
    observed: Option<(std::time::SystemTime, u64)>,
    accepted: Option<(std::time::SystemTime, u64)>,
) -> bool {
    observed.is_some() && observed != accepted && previous == observed
}

fn matches_search(path: &std::path::Path, query: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_lowercase()
        .contains(query)
}

fn kind_label(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Image => "画像",
        ClipKind::Video => "動画",
        ClipKind::Audio => "音声",
        ClipKind::Text => "テキスト",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropRoute { Media, ImageSequence, Script, Psd, VoicePair, Preset, Unsupported }

fn classify_drop(path: &std::path::Path) -> DropRoute {
    let ext = path.extension().and_then(|value| value.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "tif" | "tiff" => {
            if path.file_stem().is_some_and(|stem| stem.as_encoded_bytes().last().is_some_and(u8::is_ascii_digit)) {
                DropRoute::ImageSequence
            } else {
                DropRoute::Media
            }
        }
        "wav" | "mp3" | "flac" | "ogg" | "m4a" | "mp4" | "mov" | "mkv" | "webm" | "avi" => DropRoute::Media,
        "txt" | "csv" | "tsv" | "md" => DropRoute::Script,
        "psd" => DropRoute::Psd,
        "svvmt" | "svvms" => DropRoute::Preset,
        _ => DropRoute::Unsupported,
    }
}

fn next_usage_index(usages: &[u64], selected: Option<u64>) -> usize {
    selected.and_then(|id| usages.iter().position(|usage| *usage == id))
        .map_or(0, |index| (index + 1) % usages.len())
}

fn drop_route_label(route: DropRoute) -> &'static str {
    match route {
        DropRoute::Media => "素材として追加",
        DropRoute::ImageSequence => "画像素材（連番候補）",
        DropRoute::Script => "台本として読み込み",
        DropRoute::Psd => "PSD立ち絵として読み込み",
        DropRoute::VoicePair => "WAV＋TXT → 外部音声の取り込み",
        DropRoute::Preset => "プリセット棚に追加",
        DropRoute::Unsupported => "未対応形式",
    }
}

fn route_paths(paths: Vec<PathBuf>) -> (Vec<PathBuf>, String) {
    let mut wav = HashSet::new();
    let mut txt = HashSet::new();
    for path in &paths {
        if let Some(ext) = path.extension() {
            if ext.eq_ignore_ascii_case("wav") { wav.insert(path.with_extension("")); }
            if ext.eq_ignore_ascii_case("txt") { txt.insert(path.with_extension("")); }
        }
    }
    let mut routes = std::collections::BTreeSet::new();
    let media = paths.into_iter().filter(|path| {
        let route = match path.extension() {
            Some(ext) if ext.eq_ignore_ascii_case("wav") && txt.contains(&path.with_extension("")) => DropRoute::VoicePair,
            Some(ext) if ext.eq_ignore_ascii_case("txt") && wav.contains(&path.with_extension("")) => DropRoute::VoicePair,
            Some(ext) if ext.eq_ignore_ascii_case("lab") && wav.contains(&path.with_extension(""))
                && txt.contains(&path.with_extension("")) => DropRoute::VoicePair,
            _ => classify_drop(path),
        };
        routes.insert(drop_route_label(route));
        matches!(route, DropRoute::Media | DropRoute::ImageSequence | DropRoute::Preset)
    }).collect();
    (media, routes.into_iter().collect::<Vec<_>>().join("・"))
}

fn add_paths(view: &mut Gallery, paths: Vec<PathBuf>, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.media_bin else { return };
    let (media, routes) = route_paths(paths);
    edit.routes = format!("取り込み先: {routes}");
    load_paths(view, media, cx);
    cx.notify();
}

fn add_files(_: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some("素材・プリセットを追加 (.svvmt / .svvms)".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = receiver.await else {
            return;
        };
        let _ = this.update_in(cx, |view, _, cx| add_paths(view, paths, cx));
    })
    .detach();
}

fn load_paths(view: &mut Gallery, paths: Vec<PathBuf>, cx: &mut Context<Gallery>) {
    let Some(edit) = view.media_bin.as_mut() else {
        return;
    };
    let mut existing: HashSet<_> = edit.items.iter().map(|item| item.path.clone()).collect();
    existing.extend(edit.presets.iter().map(|preset| preset.path.clone()));
    let (presets, paths): (Vec<_>, Vec<_>) = paths.into_iter()
        .filter(|path| existing.insert(path.clone()))
        .partition(|path| classify_drop(path) == DropRoute::Preset);
    let session = edit.search.entity_id();
    if !presets.is_empty() {
        preset::load_paths(presets, session, cx);
    }
    if paths.is_empty() {
        return;
    }
    cx.spawn(async move |this, cx| {
        for path in paths {
            let loaded = cx
                .background_executor()
                .spawn(async move { load_item(path) })
                .await;
            if this
                .update(cx, |view, cx| {
                    let edit = view
                        .media_bin
                        .as_mut()
                        .filter(|e| e.search.entity_id() == session)?;
                    if let Some(item) = loaded
                        && !edit.items.iter().any(|i| i.path == item.path)
                    {
                        edit.items.push(item);
                        cx.notify();
                    }
                    Some(())
                })
                .ok()
                .flatten()
                .is_none()
            {
                break;
            }
        }
    })
    .detach();
}

fn favorites_path(project: Option<&std::path::Path>) -> Option<PathBuf> {
    project.map(|path| path.with_extension("media-favorites.json"))
}

fn load_favorites(project: Option<&std::path::Path>) -> HashSet<PathBuf> {
    favorites_path(project)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_favorites(project: Option<&std::path::Path>, favorites: &HashSet<PathBuf>) -> Result<(), String> {
    let Some(path) = favorites_path(project) else { return Ok(()) };
    let bytes = serde_json::to_vec(favorites).map_err(|e| e.to_string())?;
    crate::workspace::Workspace::write_config(&path, &bytes).map_err(|e| e.to_string())
}

fn digest(path: &std::path::Path) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    if !externally_editable(path) { return None; }
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).ok()?, &mut hash).ok()?;
    Some(hash.finalize().into())
}

fn load_item(path: PathBuf) -> Option<Item> {
    let (kind, duration, _) = media_import::probe_import_media(&path).ok()?;
    let (thumbnail, peaks) = match kind {
        ClipKind::Image | ClipKind::Video => (
            thumbnail::read(&path, 0.)
                .ok()
                .map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png))),
            Vec::new(),
        ),
        ClipKind::Audio => (None, waveform::peaks(&path, 72).unwrap_or_default()),
        _ => (None, Vec::new()),
    };
    Some(Item {
        digest: digest(&path),
        path,
        kind,
        duration,
        thumbnail,
        peaks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_content_identity_survives_path_change_but_not_same_size_edits() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("bin.png")).unwrap();
        let path = dir.0.join("one.png");
        std::fs::write(&path, b"abc").unwrap();
        let first = digest(&path).unwrap();
        let renamed = dir.0.join("two.png");
        std::fs::rename(path, &renamed).unwrap();
        assert_eq!(digest(&renamed), Some(first));
        std::fs::write(&renamed, b"abd").unwrap();
        assert_ne!(digest(&renamed), Some(first));
    }

    #[test]
    fn favorites_persist_per_project_and_filter_by_path() {
        let project = std::env::temp_dir().join(format!("svvm-favorites-{}.svvmp", std::process::id()));
        let first = PathBuf::from("/media/a.png");
        let second = PathBuf::from("/media/b.png");
        let favorites = HashSet::from([first.clone()]);
        save_favorites(Some(&project), &favorites).unwrap();
        assert_eq!(load_favorites(Some(&project)), favorites);
        assert!(favorites.contains(&first));
        assert!(!favorites.contains(&second));
        let _ = std::fs::remove_file(favorites_path(Some(&project)).unwrap());
    }

    #[test]
    fn search_matches_case_insensitively_against_filename_only() {
        let path = PathBuf::from("/media/Scene.MP4");
        assert!(matches_search(&path, "scene"));
        assert!(matches_search(&path, ".mp4"));
        assert!(!matches_search(&path, "media"));
    }

    #[test]
    fn labels_cover_media_types_and_keep_unknown_non_media_distinct() {
        assert_eq!(kind_label(ClipKind::Image), "画像");
        assert_eq!(kind_label(ClipKind::Video), "動画");
        assert_eq!(kind_label(ClipKind::Audio), "音声");
        assert_eq!(kind_label(ClipKind::Text), "テキスト");
    }
    #[test]
    fn usage_navigation_starts_at_first_and_cycles_after_selected() {
        let usages = [3, 8, 13];
        assert_eq!(next_usage_index(&usages, None), 0);
        assert_eq!(next_usage_index(&usages, Some(3)), 1);
        assert_eq!(next_usage_index(&usages, Some(13)), 0);
        assert_eq!(next_usage_index(&usages, Some(99)), 0);
    }

    #[test]
    fn drop_classification_suggests_routes_for_mixed_files() {
        assert_eq!(classify_drop(std::path::Path::new("shot_001.png")), DropRoute::ImageSequence);
        assert_eq!(classify_drop(std::path::Path::new("lines.tsv")), DropRoute::Script);
        assert_eq!(classify_drop(std::path::Path::new("actor.psd")), DropRoute::Psd);
        assert_eq!(classify_drop(std::path::Path::new("voice.wav")), DropRoute::Media);
        assert_eq!(classify_drop(std::path::Path::new("unknown.bin")), DropRoute::Unsupported);
        assert_eq!(drop_route_label(DropRoute::Script), "台本として読み込み");
    }

    #[test]
    fn pairs_are_order_independent_and_do_not_consume_unrelated_scripts_or_audio() {
        let paths = ["a/voice.01.TXT", "b/voice.01.wav", "a/voice.01.WaV", "script.txt", "title.svvmt", "scene.svvms"];
        let (media, labels) = route_paths(paths.map(PathBuf::from).into());
        assert_eq!(media, ["b/voice.01.wav", "title.svvmt", "scene.svvms"].map(PathBuf::from));
        assert!(labels.contains("WAV＋TXT"));
        assert!(labels.contains("台本"));
        assert!(labels.contains("プリセット"));
        let (_, pair) = route_paths(vec!["voice.wav".into(), "voice.txt".into(), "voice.lab".into()]);
        assert!(!pair.contains("台本") && !pair.contains("未対応"));
    }

    #[test]
    fn only_png_and_wav_are_external_editable() {
        assert!(externally_editable(std::path::Path::new("image.PNG")));
        assert!(externally_editable(std::path::Path::new("sound.wav")));
        assert!(!externally_editable(std::path::Path::new("movie.mp4")));
        assert!(!externally_editable(std::path::Path::new("sound.mp3")));
    }

    #[test]
    fn reload_requires_two_identical_stamps_and_ignores_missing_or_accepted_files() {
        let original = (std::time::SystemTime::UNIX_EPOCH, 10);
        let changed = (std::time::SystemTime::UNIX_EPOCH, 20);
        assert!(!stable_change(None, Some(changed), Some(original)));
        assert!(stable_change(Some(changed), Some(changed), Some(original)));
        assert!(!stable_change(Some(changed), None, Some(original)));
        assert!(!stable_change(Some(original), Some(original), Some(original)));
        assert!(!stable_change(Some(changed), Some((changed.0, 21)), Some(original)));
    }
}
