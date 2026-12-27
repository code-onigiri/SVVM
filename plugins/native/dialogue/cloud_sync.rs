//! Explicit, per-window WebDAV sync of the same dialogue JSON as the script list.
use super::*;
use gpui::{WeakEntity, WindowBounds, WindowOptions, size};
#[path = "cloud_sync/webdav.rs"]
mod webdav;
use webdav::WebDav;

struct Version {
    tag: Option<String>,
    lines: Vec<ExportedCaption>,
}

enum Preview {
    Pull(Version, Result<Merge, String>),
    Push,
}

struct SyncWindow {
    editor: WeakEntity<Gallery>,
    theme: dynamic_aero2_for_gpui::ThemeKind,
    url: gpui::Entity<TextInput>,
    // A version is scoped to this endpoint and this scene, never to a project file.
    endpoint: String,
    key: String,
    scene: usize,
    base: Option<Version>,
    pending: Option<(ImportTarget, Preview)>,
    busy: bool,
    status: String,
}

pub(crate) fn open(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    view.open_menu = None;
    let editor = cx.weak_entity();
    let theme = view.theme;
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    cx.notify();
    cx.defer(move |cx| {
        let options = WindowOptions {
            kind: gpui::WindowKind::Floating,
            window_bounds: Some(WindowBounds::centered(size(px(700.), px(520.)), cx)),
            window_min_size: Some(size(px(540.), px(360.))),
            ..Default::default()
        };
        if let Err(e) = cx.open_window(options, move |window, cx| {
            window.set_window_title("SVVM — 台本のクラウド同期");
            let url = cx.new(|cx| TextInput::new(String::new(), theme, cx).with_placeholder("https://dav.example.org/team/dialogue.json"));
            window.focus(&url.read(cx).focus_handle(cx));
            cx.new(|_| SyncWindow { editor, theme, url, endpoint: String::new(), key, scene,
                base: None, pending: None, busy: false, status: "まずクラウドの台本を取得してください".into() })
        }) { eprintln!("クラウド同期画面を開けません: {e}"); }
    });
}

fn prepare(remote: webdav::Remote, base: Option<&Version>, local: &[ExportedCaption]) -> Result<Preview, String> {
    let file: DialogueFile = serde_json::from_slice(&remote.bytes).map_err(|_| "台本 JSON の形式が不正です")?;
    let mut ids = std::collections::HashSet::new();
    if file.captions.iter().any(|c| c.caption.trim().is_empty() || !ids.insert(c.id)) {
        return Err("クラウドの台本に空の字幕または重複 ID があります".into());
    }
    ids.clear();
    if file.original.iter().any(|c| !ids.insert(c.id)) { return Err("基準台本に重複 ID があります".into()); }
    let original = base.map_or_else(|| if local.is_empty() { &[][..] } else { file.original.as_slice() }, |v| v.lines.as_slice());
    let merge = if file.captions == local || file.captions == original && base.is_some() {
        // Local-only additions, deletions and reordering are reviewed on push.
        Ok(Merge { lines: local.to_vec(), conflicts: vec![], keep_local_order: false })
    } else {
        let mut result = merge_export(original, local, &file.captions);
        if base.is_none() && let Ok(merge) = &mut result {
            // No common version was witnessed here. An unchanged remote field
            // might be a new copy of the project, not a local-only edit.
            let remote: HashMap<_, _> = file.captions.iter().map(|l| (l.id, l)).collect();
            let previous: HashMap<_, _> = original.iter().map(|l| (l.id, l)).collect();
            for (index, line) in merge.lines.iter_mut().enumerate() {
                if let Some(incoming) = remote.get(&line.id) && incoming.caption != line.caption {
                    merge.conflicts.push(Conflict { index, base: previous[&line.id].caption.clone(),
                        local: std::mem::replace(&mut line.caption, incoming.caption.clone()) });
                }
            }
        }
        if let Ok(merge) = &mut result && merge.keep_local_order {
            let positions: HashMap<_, _> = local.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
            merge.lines.sort_by_key(|c| positions[&c.id]);
            let new_positions: HashMap<_, _> = merge.lines.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
            for conflict in &mut merge.conflicts {
                conflict.index = new_positions[&file.captions[conflict.index].id];
            }
            merge.keep_local_order = false;
        }
        result
    };
    Ok(Preview::Pull(Version { tag: Some(remote.etag), lines: file.captions }, merge))
}

fn describe(from: &[ExportedCaption], to: &[ExportedCaption]) -> String {
    use std::fmt::Write;
    let mut remaining: HashMap<_, _> = from.iter().enumerate().map(|(i, c)| (c.id, (i, c))).collect();
    let mut summary = String::new();
    for (i, line) in to.iter().enumerate() {
        match remaining.remove(&line.id) {
            Some((j, prev)) if i == j && line == prev => (),
            Some((j, prev)) => { let _ = writeln!(summary, "ID {} ({} → {}): {} → {}", line.id, j + 1, i + 1, prev.caption, line.caption); }
            None => { let _ = writeln!(summary, "追加 ID {}: {}", line.id, line.caption); }
        }
    }
    for line in from.iter().filter(|c| remaining.contains_key(&c.id)) {
        let _ = writeln!(summary, "削除 ID {}: {}", line.id, line.caption);
    }
    if summary.is_empty() { "差分なし".into() } else { summary }
}

impl SyncWindow {
    fn target(&self, cx: &gpui::App) -> Result<ImportTarget, String> {
        let editor = self.editor.upgrade().ok_or("編集画面が閉じられました")?;
        let view = editor.read(cx);
        if view.project_key != self.key || view.active_scene_index != self.scene || view.is_playing {
            return Err("再生を停止し、元のプロジェクト・シーンに戻ってください".into());
        }
        Ok(ImportTarget::capture(view))
    }

    fn transfer(&mut self, send: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let mut target = self.target(cx)?;
        let url = self.url.read(cx).text().trim().to_owned();
        let client = WebDav::new(&url, std::env::var_os("SVVM_WEBDAV_NETRC").map(Into::into))?;
        if self.endpoint != url {
            self.endpoint = url;
            self.base = None;
            self.pending = None;
        }
        let upload = if send {
            let base = self.base.as_ref().ok_or("取得し直してください")?;
            if target.local == base.lines && base.tag.is_some() { return Err("送信する変更はありません".into()); }
            if target.local.iter().any(|c| c.caption.trim().is_empty()) { return Err("空の字幕は送信できません".into()); }
            let Some((snapshot, Preview::Push)) = self.pending.take() else {
                self.status = "送信差分を確認してください。削除もクラウドに反映されます".into();
                self.pending = Some((target, Preview::Push));
                return Ok(());
            };
            if snapshot.generation != target.generation || snapshot.local != target.local { return Err("編集内容が変わりました。再確認してください".into()); }
            let file = DialogueFile { original: if base.tag.is_some() { base.lines.clone() } else { target.local.clone() }, captions: std::mem::take(&mut target.local) };
            let bytes = serde_json::to_vec(&file).map_err(|_| "台本を変換できません")?;
            Some((bytes, base.tag.clone()))
        } else { None };
        self.pending = None;
        self.busy = true;
        self.status = if send { "送信中（閉じても送信は続きます）" } else { "取得中…" }.into();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                if let Some((bytes, tag)) = upload {
                    client.push(&bytes, tag.as_deref())?;
                    Ok(None)
                } else { client.pull() }
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.status = match result {
                    Err(error) => error,
                    Ok(_) if send => {
                        this.base = None;
                        "送信しました。次の同期前に再取得してください".into()
                    }
                    Ok(remote) => match this.target(cx) {
                        Ok(now) if now.generation == target.generation && now.local == target.local => match remote {
                            None => {
                                this.base = Some(Version { tag: None, lines: vec![] });
                                "ファイルなし。送信すると新規作成します".into()
                            }
                            Some(remote) => match prepare(remote, this.base.as_ref(), &target.local) {
                                Ok(preview) => {
                                    this.pending = Some((target, preview));
                                    "取得差分を確認してください。反映は一括 Undo できます".into()
                                }
                                Err(e) => e,
                            },
                        },
                        _ => "編集中に対象が変わりました。再取得してください".into(),
                    },
                };
                cx.notify();
            });
        }).detach();
        Ok(())
    }

    fn accept(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Some((target, Preview::Pull(version, merge))) = self.pending.take() else { return Ok(()) };
        let editor = self.editor.upgrade().ok_or("編集画面が閉じられました")?;
        editor.update(cx, |view, cx| -> Result<(), String> {
            if !target.matches(view) || view.is_playing || captions(&view.project) != target.local {
                return Err("編集内容が変わりました。再取得してください".into());
            }
            if let Ok(merge) = merge && merge.lines != target.local {
                let edit = import_edit(&view.project, &target.local, merge)?;
                view.history.execute(&mut view.project, edit)?;
                schedule_autosave(view, cx);
                if let Some(list) = &mut view.script_list { list.rows = rows(&view.project).into(); }
                cx.notify();
            }
            Ok(())
        })?;
        self.base = Some(version);
        self.status = "確認済み。クラウドへの反映には「送信差分」を選択してください".into();
        Ok(())
    }
}

impl Render for SyncWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.theme.palette();
        let transfer = |send| cx.listener(move |this, _, _, cx| {
            if this.busy || this.url.read(cx).is_composing() { return; }
            if let Err(e) = this.transfer(send, cx) { this.status = e; }
            cx.notify();
        });
        let mut panel = div().size_full().flex().flex_col().bg(palette.surface).text_color(palette.foreground)
            .font_family(crate::JAPANESE_FONT)
            .p(px(12.)).gap(px(8.)).text_size(px(13.))
            .child(controls::pane_header("台本のクラウド同期（WebDAV）", self.theme))
            .child(format!("シーン {} の字幕 ID・順序・本文のみ。認証は SVVM_WEBDAV_NETRC。", self.scene + 1))
            .child("URL に認証情報を含めないでください。操作時のみ curl で通信します。");
        if self.busy || self.pending.is_some() { panel = panel.child(self.endpoint.clone()); }
        else { panel = panel.child(self.url.clone()); }
        panel = panel.child(self.status.clone());
        let mut buttons = div().flex().gap(px(6.));
        if let Some((target, preview)) = &self.pending {
            let mut scroll = div().id("webdav-diff").flex_1().min_h_0().overflow_y_scroll();
            match preview {
                Preview::Pull(version, result) => {
                    let mut label = "ローカルに反映";
                    let mut ready = true;
                    match result {
                        Ok(merge) => if let Some(conflict) = merge.conflicts.last() {
                            let line = &merge.lines[conflict.index];
                            ready = false;
                            scroll = scroll.child(format!("競合 ID {}（残り {} 件）\n基準：{}\nローカル：{}\nクラウド：{}", line.id, merge.conflicts.len(), conflict.base, conflict.local, line.caption));
                            for (id, label, incoming) in [("dav-local", "ローカルを残す", false), ("dav-remote", "クラウドを採用", true)] {
                                buttons = buttons.child(file_button(label, id, palette, cx.listener(move |this, _, _, cx| {
                                    if let Some((_, Preview::Pull(_, Ok(m)))) = &mut this.pending { m.choose(incoming); }
                                    cx.notify();
                                })));
                            }
                        } else {
                            scroll = scroll.child(describe(&target.local, &merge.lines));
                        },
                        Err(error) => {
                            label = "ローカル全体を残す";
                            scroll = scroll.child(format!("{error}\n自動統合できません。中止またはローカル全体を保持してください。\nクラウド → ローカル\n{}", describe(&version.lines, &target.local)));
                        }
                    }
                    if ready {
                        buttons = buttons.child(file_button(label, "dav-accept", palette, cx.listener(|this, _, _, cx| {
                            if let Err(e) = this.accept(cx) { this.status = e; }
                            cx.notify();
                        })));
                    }
                }
                Preview::Push => {
                    if let Some(base) = &self.base { scroll = scroll.child(describe(&base.lines, &target.local)); }
                    buttons = buttons.child(file_button("送信を確定", "dav-confirm", palette, transfer(true)));
                }
            }
            panel = panel.child(scroll);
            buttons = buttons.child(file_button("中止", "dav-cancel", palette, cx.listener(|this, _, _, cx| {
                this.pending = None;
                this.status = "中止しました".into();
                cx.notify();
            })));
        } else if !self.busy {
            buttons = buttons.child(file_button("取得", "dav-pull", palette, transfer(false)));
            if self.base.is_some() { buttons = buttons.child(file_button("送信差分", "dav-push", palette, transfer(true))); }
        }
        panel.child(buttons.child(file_button("閉じる", "dav-close", palette, |_, window, _| window.remove_window())))
    }
}

#[test]
fn cloud_merge_uses_the_seen_remote_and_rejects_duplicate_ids() {
    let line = |id, text: &str| ExportedCaption { id, caption: text.into() };
    let remote = |captions| webdav::Remote {
        bytes: serde_json::to_vec(&DialogueFile { original: vec![line(1, "remote"), line(2, "second")], captions }).unwrap(),
        etag: "\"v2\"".into(),
    };
    let old = Version { tag: Some("\"v1\"".into()), lines: vec![line(1, "base"), line(2, "second")] };
    let local = [line(2, "local only"), line(1, "local")];
    let Preview::Pull(_, Ok(mut m)) = prepare(remote(vec![line(1, "remote"), line(2, "second")]), Some(&old), &local).unwrap()
        else { panic!("expected merge") };
    assert_eq!(m.conflicts.len(), 1);
    assert_eq!(m.conflicts[0].base, "base");
    assert_eq!(m.lines, [line(2, "local only"), line(1, "remote")]);
    m.choose(false);
    assert_eq!(m.lines, local);
    assert!(prepare(remote(vec![line(1, "duplicate"), line(1, "duplicate")]), None, &local).is_err());
    let Preview::Pull(_, Ok(import)) = prepare(remote(vec![line(1, "remote")]), None, &[]).unwrap()
        else { panic!("expected first import") };
    assert_eq!(import.lines, [line(1, "remote")]);
}
