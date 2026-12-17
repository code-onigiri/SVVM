use super::{Gallery, file_button, regenerate, schedule_autosave};
use crate::lipsync;
use dynamic_aero2_for_gpui::{Palette, controls};
use gpui::{Context, FocusHandle, IntoElement, PathPromptOptions, Window, div, prelude::*, px, rgba};
use std::path::{Path, PathBuf};

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    voice_id: u64,
    current: PathBuf,
    directories: Result<Vec<PathBuf>, String>,
    thumbnails: Vec<[PathBuf; 2]>,
    page: usize,
    recipe: Option<Recipe>,
    editing: bool,
    generating: bool,
    previewing: bool,
    preview: Option<(crate::export::TemporaryAssets, PathBuf)>,
    error: Option<String>,
}

#[derive(serde::Deserialize)]
struct Groups {
    mouth: String,
    eyes: Option<String>,
}

#[derive(serde::Deserialize)]
struct Recipe {
    source: PathBuf,
    groups: Option<Groups>,
    #[serde(skip)]
    simple_mouth: bool,
    parts: Vec<Part>,
    symbols: Vec<String>,
    #[serde(default)]
    symbol_choices: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Part {
    key: String,
    choices: Vec<String>,
    value: Option<String>,
}

impl Part {
    fn label(&self) -> Option<&str> {
        if let Some(path) = self.key.strip_prefix("part:") {
            return path.rsplit('/').next().filter(|name| !name.is_empty() && !path.contains('='));
        }
        Some(match self.key.as_str() {
            "brow" => "眉", "eyes" => "目", "blink" => "まばたき",
            "closed" => "閉じ口", "open" => "開き口", "left-arm" => "左腕",
            "right-arm" => "右腕", "complexion" => "顔色",
            "mouth-a" => "あ", "mouth-i" => "い", "mouth-u" => "う",
            "mouth-e" => "え", "mouth-o" => "お", _ => return None,
        })
    }

    fn step(&mut self, forward: bool) {
        let count = self.choices.len();
        let current = self.choices.iter().position(|v| Some(v) == self.value.as_ref());
        let next = match current {
            Some(i) if forward => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
            None if forward => 0,
            None => count - 1,
        };
        self.value = Some(self.choices[next].clone());
    }
}

impl Recipe {
    fn vowels(&self) -> bool {
        !self.simple_mouth && self.parts.iter().any(|p| p.key.starts_with("mouth-"))
    }

    fn toggle_vowels(&mut self) {
        if self.parts.iter().any(|p| p.key.starts_with("mouth-")) {
            self.simple_mouth = !self.simple_mouth;
        } else if let Some(open) = self.parts.iter().find(|p| p.key == "open") {
            let choices = open.choices.clone();
            let fallback = open.value.clone().or_else(|| choices.first().cloned());
            for (key, value) in [("mouth-a", "*ほあー"), ("mouth-i", "*んへー"), ("mouth-u", "*ゆ"),
                ("mouth-e", "*ほあ"), ("mouth-o", "*お")] {
                let selected = if self.groups.is_some() { fallback.clone() }
                    else { choices.iter().find(|s| *s == value).cloned().or_else(|| fallback.clone()) };
                self.parts.push(Part { key: key.into(), choices: choices.clone(), value: selected });
            }
        }
    }

    fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new("zundamon");
        if let Some(groups) = &self.groups {
            command.arg(format!("--mouth-group={}", groups.mouth));
            if let Some(eyes) = &groups.eyes { command.arg(format!("--eyes-group={eyes}")); }
        }
        if !self.vowels() { command.arg("--simple-mouth"); }
        for part in &self.parts {
            if self.simple_mouth && part.key.starts_with("mouth-") { continue; }
            if let Some(value) = &part.value {
                if let Some(path) = part.key.strip_prefix("part:") {
                    command.arg(format!("--part={path}={value}"));
                } else {
                    command.arg(format!("--{}={value}", part.key));
                }
            }
        }
        for symbol in &self.symbols { command.arg(format!("--symbol={symbol}")); }
        command
    }

    fn load(folder: &std::path::Path) -> Option<Self> {
        use std::io::Read;
        let path = folder.join("portrait.json");
        let path = if path.exists() { path } else { folder.join("zundamon.json") };
        let metadata = path.symlink_metadata().ok()?;
        if !metadata.is_file() || metadata.len() > 65536 { return None; }
        let recipe: Self = serde_json::from_reader(std::fs::File::open(path).ok()?.take(65537)).ok()?;
        (recipe.source.is_absolute() && !recipe.parts.is_empty()
            && recipe.parts.iter().all(|part| part.label().is_some() && !part.choices.is_empty()))
            .then_some(recipe)
    }
}

fn expression_choices(current: &Path, profile: Option<&Path>, project: Option<&Path>, blink: bool, recipe: Option<&Recipe>)
    -> Result<Vec<PathBuf>, String>
{
    let parent = current.parent().ok_or("立ち絵フォルダーの親フォルダーがありません。")?;
    let mut dirs = lipsync::expression_directories(parent, current, blink)?;
    let Some(recipe) = recipe else { return Ok(dirs) };
    let profile_parent = profile.and_then(Path::parent);
    for root in [profile_parent, project.filter(|p| Some(*p) != profile_parent)].into_iter().flatten() {
        if root == parent { continue; }
        if let Ok(more) = lipsync::expression_directories(root, current, blink) {
            dirs.extend(more);
        }
    }
    dirs.sort_unstable();
    dirs.retain(|folder| match Recipe::load(folder) {
        Some(other) => other.source == recipe.source,
        None => Some(folder.as_path()) == profile || (folder.parent() == Some(parent) && Some(parent) != project),
    });
    if let Some(index) = dirs.iter().position(|p| Some(p.as_path()) == profile) {
        dirs[..=index].rotate_right(1);
    }
    Ok(dirs)
}

#[test]
fn expression_choices_keep_original_and_matching_generated_faces() {
    let root = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("svvm-expression.png")).unwrap();
    let assets = root.0.join("assets");
    let project = root.0.join("project");
    let face = |folder: PathBuf, source: &str| {
        std::fs::create_dir_all(&folder).unwrap();
        for file in ["open.png", "closed.png"] { std::fs::write(folder.join(file), []).unwrap(); }
        let recipe = serde_json::json!({"source": source, "symbols": [], "parts": [{"key":"eyes","choices":["a"]}]});
        std::fs::write(folder.join("zundamon.json"), recipe.to_string()).unwrap();
        folder
    };
    let original = face(assets.join("normal"), "/a.psd");
    let smile = face(assets.join("happy"), "/a.psd");
    let created = face(project.join("generated"), "/a.psd");
    face(project.join("other"), "/b.psd");
    let list = |current: &Path, profile: &Path| expression_choices(current, Some(profile), Some(&project), false,
        Recipe::load(current).as_ref()).unwrap();
    assert_eq!(list(&created, &original), [original.clone(), smile.clone()]);
    assert_eq!(list(&original, &original), [smile.clone(), created.clone()]);
    assert_eq!(list(&smile, &created), [created, original]);
}

#[test]
fn psd_choices_wrap_in_both_directions() {
    let mut part = Part { key: "eyes".into(), choices: vec!["通常".into(), "笑顔".into()], value: None };
    part.step(false);
    assert_eq!(part.value.as_deref(), Some("笑顔"));
    part.step(true);
    assert_eq!(part.value.as_deref(), Some("通常"));
    part.step(false);
    assert_eq!(part.value.as_deref(), Some("笑顔"));
}

#[test]
fn old_recipes_keep_simple_mouth_until_vowels_are_enabled() {
    let mut recipe: Recipe = serde_json::from_value(serde_json::json!({
        "source":"/original.psd","symbols":[],
        "parts":[{"key":"open","choices":["*ほあー","*お"],"value":"*ほあー"}]
    })).unwrap();
    assert!(recipe.command().get_args().any(|a| a == "--simple-mouth"));
    recipe.toggle_vowels();
    let command = recipe.command();
    assert!(command.get_args().any(|a| a == "--mouth-o=*お"));
    assert!(!command.get_args().any(|a| a == "--simple-mouth"));
    recipe.parts[1].step(true);
    recipe.toggle_vowels();
    assert!(!recipe.vowels());
    assert_eq!(recipe.parts[0].value.as_deref(), Some("*ほあー"));
    recipe.toggle_vowels();
    assert_eq!(recipe.parts[1].value.as_deref(), Some("*お"));
}

const PAGE_SIZE: usize = 6;

impl Edit {
    fn choices(&self) -> &[PathBuf] {
        let Ok(dirs) = &self.directories else { return &[] };
        let start = self.page * PAGE_SIZE;
        &dirs[start..dirs.len().min(start + PAGE_SIZE)]
    }

    pub(super) fn previews(&self) -> impl Iterator<Item = PathBuf> + '_ {
        std::iter::once(&self.thumbnails[0]).chain(self.thumbnails.iter().skip(1 + self.page * PAGE_SIZE).take(PAGE_SIZE))
            .flatten().cloned()
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, selected)) = super::selected_clip_in_project(view) else { return };
    let Some(voice_id) = regenerate::portrait_voice_id(&view.project, selected) else { return };
    let Some((current, blink)) = regenerate::portrait_info(&view.project, voice_id) else { return };
    let profile = view.project.tracks.iter().flat_map(|track| &track.clips).find(|c| c.id == voice_id)
        .and_then(|clip| clip.voice.as_ref()).and_then(|line| view.project.voice_characters.get(&line.character))
        .and_then(|profile| profile.portrait()).map(PathBuf::from);
    let directory = view.project_path.as_deref().and_then(Path::parent).map(Path::to_owned);
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    cx.spawn_in(window, async move |this, cx| {
        let (current, directories, thumbnails, recipe) = cx.background_executor().spawn(async move {
            let recipe = Recipe::load(&current);
            let choices = expression_choices(&current, profile.as_deref(), directory.as_deref(), blink, recipe.as_ref());
            let thumbnails = std::iter::once(&current).chain(choices.iter().flatten())
                .map(|dir| ["closed.png", "open.png"].map(|name| lipsync::pose_path(dir, name))).collect();
            (current, choices, thumbnails, recipe)
        }).await;
        let _ = this.update_in(cx, |view, window, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation
                || super::selected_clip_in_project(view).and_then(|(_, c)| regenerate::portrait_voice_id(&view.project, c)) != Some(voice_id) { return; }
            let focus = cx.focus_handle();
            window.focus(&focus);
            view.expression_edit = Some(Edit { focus, voice_id, current, directories, thumbnails, page: 0,
                recipe, editing: false, generating: false, previewing: false, preview: None, error: None });
            cx.notify();
        });
    }).detach();
}

pub(super) fn close(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.expression_edit.as_ref().is_some_and(|edit| edit.generating) { return; }
    view.expression_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn generate(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.expression_edit else { return };
    let Some(recipe) = &edit.recipe else { return };
    if edit.generating { return; }
    let Some(parent) = view.project_path.as_deref().and_then(|p| p.parent()) else {
        edit.error = Some("先にプロジェクトを保存してください。".into());
        cx.notify();
        return;
    };
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let folder = parent.join(format!("表情-{nonce}"));
    let mut command = recipe.command();
    let source = recipe.source.clone();
    let focus = edit.focus.clone();
    edit.generating = true;
    edit.error = None;
    window.focus(&focus);
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = cx.background_executor().spawn(async move {
            crate::portrait::convert_zundamon(&mut command, &source, &folder)?;
            Ok(folder)
        }).await;
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.expression_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.generating = false;
            match result {
                Ok(folder) => choose(view, Some(folder), window, cx),
                Err(error) => { edit.error = Some(error); cx.notify(); }
            }
        });
    }).detach();
}

fn refresh_preview(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.expression_edit.as_mut() else { return };
    let Some(recipe) = edit.recipe.as_ref() else { return };
    if edit.previewing || edit.generating { return; }
    edit.previewing = true;
    edit.error = None;
    let mut command = recipe.command();
    let source = recipe.source.clone();
    let focus = edit.focus.clone();
    window.focus(&focus);
    let folder = std::env::temp_dir().join("svvm-expression-preview.png");
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = cx.background_executor().spawn(async move {
            let assets = crate::export::TemporaryAssets::create(&folder)?;
            let folder = assets.0.join("portrait");
            crate::portrait::convert_zundamon(&mut command, &source, &folder)?;
            Ok::<_, String>((assets, folder))
        }).await;
        let _ = this.update_in(cx, |view, _, cx| {
            let Some(edit) = view.expression_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.previewing = false;
            match result {
                Ok(preview) => edit.preview = Some(preview),
                Err(error) => edit.error = Some(error),
            }
            cx.notify();
        });
    }).detach();
}

fn parts_panel(edit: &Edit, recipe: &Recipe, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let mut panel = div().id("psd-parts").flex().flex_col().p(px(10.)).gap(px(6.)).overflow_y_scroll()
        .child(if recipe.groups.is_some() { "立ち絵 / PSD パーツ" } else { "ずんだもん 2.3 / PSD パーツ" })
        .child(recipe.source.display().to_string());
    if edit.previewing { return panel.child("プレビューを合成しています…"); }
    if edit.generating { return panel.child("表情を合成しています…"); }
    if recipe.parts.iter().any(|p| p.key == "open") {
        panel = panel.child(super::dialog_checkbox("psd-vowels", "母音ごとに口を変える", recipe.vowels(), palette,
            cx.listener(|view, _, _, cx| {
                if let Some(edit) = &mut view.expression_edit && let Some(recipe) = &mut edit.recipe {
                    recipe.toggle_vowels();
                    edit.preview = None;
                    cx.notify();
                }
            })));
    }
    if let Some((_, folder)) = &edit.preview {
        let poses = [("閉", "closed"), ("開", "open"), ("あ", "a"), ("い", "i"), ("う", "u"), ("え", "e"), ("お", "o")];
        let width = if recipe.vowels() { 46. } else { 108. };
        let eye_states = if recipe.parts.iter().any(|p| p.key == "blink") { 2 } else { 1 };
        panel = panel.child(div().flex().flex_shrink_0().justify_center().gap(px(4.))
            .children(poses.into_iter().take(if recipe.vowels() { 7 } else { 2 }).map(|(label, name)| {
                div().flex().flex_col().items_center().child(label).children(["", "blink-"].into_iter().take(eye_states).map(|prefix| {
                    gpui::img(folder.join(format!("{prefix}{name}.png"))).bg(palette.border)
                        .w(px(width)).h(px(width * 1.5)).object_fit(gpui::ObjectFit::Contain)
                }))
            })));
    }
    for (index, part) in recipe.parts.iter().enumerate() {
        if recipe.simple_mouth && part.key.starts_with("mouth-") { continue; }
        let step = |forward| cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
            if let Some(edit) = view.expression_edit.as_mut() {
                edit.recipe.as_mut().unwrap().parts[index].step(forward);
                edit.preview = None;
                cx.notify();
            }
        });
        panel = panel.child(div().id(("psd-part", index)).flex().items_center().gap(px(6.)).flex_shrink_0()
            .child(div().w(px(84.)).flex_shrink_0().truncate().child(part.label().unwrap().to_owned()))
            .child(file_button("＜", "previous", palette, step(false)))
            .child(div().flex_1().min_w_0().truncate().text_center().child(part.value.clone().unwrap_or_else(|| "元の設定".into())))
            .child(file_button("＞", "next", palette, step(true))));
    }
    if !recipe.symbol_choices.is_empty() {
        panel = panel.child(div().flex().flex_wrap().gap(px(8.)).flex_shrink_0()
            .children(recipe.symbol_choices.iter().enumerate().map(|(index, symbol)| {
                super::dialog_checkbox(("psd-symbol", index), symbol.clone(), recipe.symbols.contains(symbol), palette,
                    cx.listener(move |view, _, _, cx| {
                        let Some(edit) = view.expression_edit.as_mut() else { return };
                        let Some(recipe) = &mut edit.recipe else { return };
                        let name = &recipe.symbol_choices[index];
                        if recipe.symbols.contains(name) {
                            recipe.symbols.retain(|value| value != name);
                        } else {
                            recipe.symbols.push(name.clone());
                        }
                        edit.preview = None;
                        cx.notify();
                    }))
            })));
    }
    panel.when_some(edit.error.clone(), |panel, error| panel.child(error))
        .child(div().flex().flex_shrink_0().gap(px(8.)).justify_end()
            .child(file_button("プレビュー", "preview-psd", palette, cx.listener(|view, _, window, cx| refresh_preview(view, window, cx))))
            .child(file_button("合成して適用", "apply-psd", palette, cx.listener(|view, _, window, cx| generate(view, window, cx))))
            .child(file_button("一覧に戻る", "back-psd", palette, cx.listener(|view, _, window, cx| {
                if let Some(edit) = &mut view.expression_edit {
                    window.focus(&edit.focus);
                    edit.editing = false;
                    edit.error = None;
                    edit.preview = None;
                    cx.notify();
                }
            }))))
}

fn choose(view: &mut Gallery, folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(voice_id) = view.expression_edit.as_ref().map(|edit| edit.voice_id) else { return };
    let prompt = folder.is_none().then(|| cx.prompt_for_paths(PathPromptOptions {
        files: false, directories: true, multiple: false, prompt: Some("立ち絵フォルダーを選択".into()),
    }));
    close(view, window, cx);
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let fps = (view.project.frame_rate_num, view.project.frame_rate_den);
    cx.spawn_in(window, async move |this, cx| {
        let selected = if let Some(prompt) = prompt {
            match prompt.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|mut paths| paths.pop())),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            }
        } else { Ok(folder) };
        let result = match selected {
            Ok(Some(folder)) => cx.background_executor().spawn(async move {
                lipsync::Images::from_directory(&folder, fps.0, fps.1)
            }).await,
            Ok(None) => return,
            Err(error) => Err(error),
        };
        let _ = this.update_in(cx, |view, _, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation { return; }
            match result.and_then(|images| regenerate::portrait_replacement(&view.project, voice_id, &images))
                .and_then(|edit| view.history.execute(&mut view.project, edit)) {
                Ok(()) => {
                    view.status = "セリフの立ち絵を変更しました（Ctrl+Z で元に戻す）";
                    schedule_autosave(view, cx);
                }
                Err(error) => super::report_project_error(view, "立ち絵を変更できませんでした", error),
            }
            cx.notify();
        });
    }).detach();
}

pub(super) fn dialog(edit: &Edit, cache: &super::ThumbnailCache, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let preview = |index: usize| div().flex().items_center().gap(px(2.)).flex_shrink_0()
        .children(edit.thumbnails[index].iter().map(|path| {
            let image = path.to_str().and_then(|s| super::thumbnail_entry(cache, (s, 0, false, false))).and_then(Option::as_ref);
            div().w(px(54.)).h(px(64.)).bg(palette.border).overflow_hidden()
                .when_some(image, |tile, image| tile.child(gpui::img(image.clone()).w(px(54.)).h(px(64.)).object_fit(gpui::ObjectFit::Contain)))
        }));
    let mut rows = div().id("expressions").max_h(px(500.)).overflow_y_scroll().p(px(8.)).flex().flex_col().gap(px(4.))
        .child(div().flex().items_center().gap(px(8.)).flex_shrink_0().child(preview(0))
            .child(format!("現在：{}", edit.current.file_name().unwrap_or_default().to_string_lossy())));
    rows = match &edit.directories {
        Ok(dirs) if dirs.is_empty() => rows.child("切り替え可能な表情がありません。"),
        Err(error) => rows.child(format!("表情一覧を取得できません：{error}")),
        Ok(_) => rows.children(edit.choices().iter().cloned().enumerate().map(|(index, folder)| {
            let label = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
            div().id(("expression-set", index)).flex_shrink_0().flex().items_center().gap(px(8.))
                .child(preview(1 + edit.page * PAGE_SIZE + index))
                .child(file_button(label, "choose", palette, cx.listener(move |view, _, window, cx| {
                    choose(view, Some(folder.clone()), window, cx);
                })).flex_1().min_w_0().h(px(48.)))
        })),
    };
    let pages = edit.directories.as_ref().map_or(0, |dirs| dirs.len().div_ceil(PAGE_SIZE));
    let page = edit.page;
    let goto = |target| cx.listener(move |view, _: &gpui::ClickEvent, window, cx| {
        if let Some(edit) = &mut view.expression_edit {
            edit.page = target;
            window.focus(&edit.focus);
            cx.notify();
        }
    });
    div().absolute().inset_0().occlude().bg(rgba(0x00000050))
        .flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("expression-set-dialog").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(400.)).max_w_full().max_h_full().flex().flex_col()
            .bg(palette.surface).border_1().border_color(palette.border).shadow_sm()
            .child(controls::pane_header("表情フォルダーを選択", theme))
            .when_some(edit.recipe.as_ref().filter(|_| edit.editing), |panel, recipe| panel.child(parts_panel(edit, recipe, palette, cx)))
            .when(!edit.editing, |panel| panel.child(rows)
            .when(pages > 1, |panel| panel.child(div().flex().justify_center().items_center().gap(px(8.))
                .when(page > 0, |row| row.child(file_button("前へ", "prev-expression", palette, goto(page - 1))))
                .child(format!("{} / {pages}", page + 1))
                .when(page + 1 < pages, |row| row.child(file_button("次へ", "next-expression", palette, goto(page + 1))))))
            .child(div().flex().justify_end().gap(px(6.)).p(px(8.))
                .when(edit.recipe.is_some(), |row| row.child(file_button("PSD パーツ…", "edit-psd", palette, cx.listener(|view, _, window, cx| {
                    if let Some(edit) = &mut view.expression_edit {
                        edit.editing = true;
                        window.focus(&edit.focus);
                        cx.notify();
                    }
                }))))
                .child(file_button("別のフォルダー…", "browse-expression", palette, cx.listener(|view, _, window, cx| choose(view, None, window, cx))))
                .child(file_button("閉じる", "close-expression", palette, cx.listener(|view, _, window, cx| close(view, window, cx))))))))
}
