//! Editor entry points for production operations shared with the CLI.
use super::*;
use gpui::Entity;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Letters, Shapes, Bake, Matte, Cues, Cuts, Sound, ImportLabels, ExportLabels, Credits,
    InspectExo, ExportExo, ExportExoV2, ExportObject, ExportAup2, PatchText, ApplyScript, RenderDll,
    Refresh, SaveFace, ApplyFace, LockFace, Watch, Usage, Doctor, Init, Validate,
}
use Tool::*;

#[derive(Clone, Copy)]
enum Input { Text, File, Folder, Output }
use Input::*;

type Field = (&'static str, Input, &'static str);
const TOOLS: &[(Tool, &str, &str)] = &[
    (Letters, "文字別アニメーション", "text"), (Shapes, "配列・粒子・立体", "generators"),
    (Bake, "数値式をキーに変換", "automation"), (Matte, "参照マット", "composite"),
    (Cues, "発話・表情・切替のSE候補", "automation"), (Cuts, "動画のカット候補", "automation"),
    (Sound, "確認した位置にSEを追加", "automation"), (SaveFace, "PSD 表情を保存", "portrait"),
    (ApplyFace, "PSD 表情を適用", "portrait"), (LockFace, "PSD パーツの手動固定", "portrait"),
    (Refresh, "PSD・調声の差分を別名保存", ""), (Watch, "録画・セリフの監視取込", "recording"),
    (ImportLabels, "ラベルを取り込む", "interchange"), (ExportLabels, "ラベルを書き出す", "interchange"),
    (InspectExo, "AviUtl 変換前診断", "interchange"), (ExportExo, "AviUtl 1 EXO 書き出し", "interchange"),
    (Credits, "クレジット出力", "publish"), (Usage, "素材IDと使用箇所", "library"),
    (Doctor, "拡張の欠落診断", ""), (Init, "プラグインひな型作成", ""), (Validate, "プラグイン検証", ""),
    (ExportExoV2, "AviUtl 2 EXO 書き出し", "interchange"),
    (ExportObject, "AviUtl 2 .object 書き出し", "interchange"),
    (ExportAup2, "AviUtl 2 AUP2 書き出し", "interchange"),
    (PatchText, "AUP / AUP2 字幕の差し替え", "interchange"),
    (ApplyScript, "AviUtl スクリプト適用", "interchange"),
    (RenderDll, "AviUtl 1 映像フィルター", "interchange"),
];

impl Tool {
    fn fields(self) -> &'static [Field] {
        match self {
            Letters => &[("単位 grapheme / word / line", Text, "grapheme"), ("動き typing / bounce", Text, "bounce"),
                ("間隔 (f)", Text, "2"), ("動作時間 (f)", Text, "8"), ("回転 (度)", Text, "0"), ("拡大率 (%)", Text, "100"),
                ("パス x,y; x,y（任意）", Text, ""), ("接線に沿う on / off", Text, "off")],
            Shapes => &[("repeat / circle / cube / particle", Text, "circle"), ("個数", Text, "8"), ("半径", Text, "120"),
                ("大きさ", Text, "48"), ("長さ (秒)", Text, "5"), ("乱数シード", Text, "1"), ("色 AARRGGBB", Text, "FFFFFFFF"),
                ("音声（任意）", File, ""), ("帯域 (Hz)", Text, "1000"), ("中心 X", Text, "0"), ("中心 Y", Text, "0")],
            Bake => &[("プロパティ", Text, "position_x"), ("式（t は秒）", Text, "100*sin(t*3)")],
            Matte => &[("参照トラックID（空で解除）", Text, ""), ("時間差 (f)", Text, "0"), ("反転 on / off", Text, "off")],
            Sound => &[("効果音", File, ""), ("適用するフレーム（カンマ区切り）", Text, "")],
            ImportLabels => &[("Audacity ラベル TXT", File, "")],
            ExportLabels => &[("出力先 TXT", Output, "")],
            ExportExo | ExportExoV2 => &[("出力先 EXO", Output, "")],
            ExportObject => &[("出力先 .object", Output, "")],
            InspectExo => &[("プロジェクト・素材・拡張機能", File, "")],
            ExportAup2 => &[("出力先 .aup2", Output, "")],
            PatchText => &[("入力 AUP / AUP2", File, ""), ("出力先（同じ拡張子）", Output, ""), ("診断結果の字幕 ID", Text, "1"), ("置換テキスト", Text, "")],
            ApplyScript => &[("スクリプト .anm / .anm2", File, ""), ("パラメーター JSON", Text, "{}"), ("信頼して実行（on と入力）", Text, "")],
            RenderDll => &[("動画または静止画", File, ""), ("フィルター .auf", File, ""), ("出力先 .mkv / .mp4", Output, ""), ("信頼して実行（on と入力）", Text, "")],
            Credits => &[("素材別の表記 JSON", File, ""), ("出力先 TXT", Output, "")],
            Refresh => &[("元ファイル .psd / .vvproj / .aisp", File, ""), ("新規プロジェクト .json", Output, "")],
            SaveFace => &[("表情ライブラリ JSON（更新）", Output, ""), ("表情名", Text, "")],
            ApplyFace => &[("表情ライブラリ JSON", File, ""), ("表情名", Text, "")],
            LockFace => &[("表情ライブラリ JSON（更新）", File, ""), ("レイヤーの階層名", Text, ""), ("固定 on / off", Text, "on")],
            Watch => &[("監視フォルダー", Folder, ""), ("保存フォルダー", Folder, ""), ("秒数（0 で一度だけ）", Text, "0"), ("話者名（空ならOBS録画）", Text, "")],
            Validate => &[("プラグインフォルダー", Folder, "")],
            Init => &[("作成先の親フォルダー", Folder, ""), ("プラグインID", Text, "org.example.title")],
            Cues | Cuts | Usage | Doctor => &[],
        }
    }
}

pub(super) struct Edit {
    pub focus: FocusHandle,
    index: usize,
    fields: Vec<Entity<TextInput>>,
    message: String,
    busy: bool,
    stop: Arc<AtomicBool>,
    cues: Vec<u64>,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let focus = cx.focus_handle();
    window.focus(&focus);
    if view.is_playing { run_editor_command(view, EditorCommand::PlayPause, window, cx); }
    view.production = Some(Edit { focus, index: 0, fields: vec![], message: String::new(), busy: false, stop: Arc::default(), cues: vec![] });
    choose(view, TOOLS.iter().position(|(_, _, pkg)| pkg.is_empty() || view.packages.enabled(pkg)).unwrap(), cx);
}

fn choose(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    let Some(edit) = view.production.as_mut().filter(|e| !e.busy) else { return };
    let (tool, _, package) = TOOLS[index];
    if !package.is_empty() && !view.packages.enabled(package) { return; }
    edit.index = index;
    edit.fields = tool.fields().iter().map(|&(_, _, value)| cx.new(|cx| TextInput::new(value, view.theme, cx))).collect();
    let set = |i: usize, text: String, cx: &mut Context<Gallery>| edit.fields[i].update(cx, |input, cx| input.set_text(text, cx));
    let selected = view.project.tracks.iter().find_map(|t| t.clips.iter().find(|c| Some(c.id) == view.selected_clip).map(|c| (t, c)));
    edit.message = match tool {
        RenderDll => "Wine 経由で外部コードを実行します。隔離環境ではありません。信頼できる 32bit フィルターだけを指定してください。".into(),
        PatchText => "変換前診断で ID を確認してください。元のファイルは変更せず、別名で保存します。".into(),
        Letters | Bake | Matte | ApplyScript => if let Some((_, clip)) = selected {
            if tool == Matte {
                if let Some(m) = clip.matte {
                    set(0, m.track_id.to_string(), cx);
                    set(1, m.offset.to_string(), cx);
                    set(2, if m.invert { "on" } else { "off" }.into(), cx);
                }
                view.project.tracks.iter().filter(|t| !t.clips.is_empty()).map(|t| format!("ID {}  {}", t.id, t.name)).collect::<Vec<_>>().join("\n")
            } else { format!("対象：{}（ID {}）。適用後は一括で元に戻せます。", clip.name, clip.id) }
        } else { "先にタイムラインで対象を選択してください。".into() },
        Sound => {
            set(1, edit.cues.iter().map(u64::to_string).collect::<Vec<_>>().join(","), cx);
            "候補から不要な位置を取り除いて実行してください。".into()
        }
        LockFace => {
            if let Some((track, _)) = selected { set(1, track.name.clone(), cx); }
            "固定したパーツは表情を適用しても変わりません。".into()
        }
        Cues | Cuts => "検出だけではタイムラインを変更しません。".into(),
        Refresh => "現在の編集を含む新しいファイルを作ります。元のプロジェクトは置き換えません。".into(),
        Watch => "録画、または同名の WAV・TXT（LAB は任意）を別プロジェクトとして取り込みます。".into(),
        SaveFace => "同名の表情は更新します。他の表情は保持します。".into(),
        _ => String::new(),
    };
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if let Some(edit) = &view.production {
        if edit.fields.iter().any(|f| f.read(cx).is_composing()) { return; }
        if edit.busy && TOOLS[edit.index].0 != Watch { return; }
        edit.stop.store(true, Ordering::Release);
    }
    view.production = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn browse(field: Entity<TextInput>, kind: Input, cx: &mut Context<Gallery>) {
    if matches!(kind, Output) {
        let prompt = cx.prompt_for_new_path(Path::new("."), None);
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(path))) = prompt.await { let _ = field.update(cx, |f,cx| f.set_text(path.to_string_lossy().into_owned(), cx)); }
        }).detach();
    } else {
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: matches!(kind, File), directories: matches!(kind, Folder), multiple: false, prompt: None });
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(mut paths))) = prompt.await && let Some(path) = paths.pop() {
                let _ = field.update(cx, |f,cx| f.set_text(path.to_string_lossy().into_owned(), cx));
            }
        }).detach();
    }
}

pub(super) fn dialog(edit: &Edit, packages: &packages::Packages, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let (tool, title, _) = TOOLS[edit.index];
    let menu = div().id("production-list").w(px(194.)).flex_none().h_full().overflow_y_scroll()
        .children(TOOLS.iter().enumerate().map(|(i, &(_, label, package))| {
            let enabled = !edit.busy && (package.is_empty() || packages.enabled(package));
            controls::menu_command(("production-item", i), label, false, None, enabled, palette.theme())
                .when(i == edit.index, |row| row.bg(palette.border))
                .when(enabled, |row| bind_dialog_action(row, palette, cx.listener(move |view, _, _, cx| choose(view, i, cx))))
        }));
    let fields = div().id("production-fields").flex_1().min_w_0().h_full().overflow_y_scroll().p(px(8.))
        .child(controls::pane_header(title, palette.theme()))
        .children(tool.fields().iter().zip(&edit.fields).enumerate().map(|(i, (&(name, kind, _), field))| {
            let input = field.clone();
            let numeric = match (tool, i) {
                (Letters, 2) | (Shapes, 5) | (Watch, 2) => Some((0., u64::MAX as f64, 1.)),
                (Letters, 3) => Some((1., u64::MAX as f64, 1.)),
                (Shapes, 1) => Some((1., 4096., 1.)),
                (Shapes, 3 | 4 | 8) => Some((0.01, f64::from(f32::MAX), 0.1)),
                (Letters, 4 | 5) | (Shapes, 2 | 9 | 10) | (Matte, 1) => Some((f64::from(f32::MIN), f64::from(f32::MAX), 1.)),
                _ => None,
            };
            div().flex().items_center().mt(px(5.)).gap(px(5.)).child(div().w(px(184.)).flex_none().child(name))
                .child(div().flex_1().min_w_0().child(field.clone())
                    .when_some(numeric.filter(|_| !edit.busy), |cell, (min, max, step)| {
                        cell.on_scroll_wheel(crate::wheel::field(cx, field, min, max, step))
                    }))
                .when(!matches!(kind, Text), |row| row.child(file_button("参照…", ("production-browse", i), palette,
                    cx.listener(move |_, _, _, cx| browse(input.clone(), kind, cx)))))
        }))
        .child(div().flex().mt(px(10.)).gap(px(8.)).when(!edit.busy, |row| row
            .child(file_button("実行", "production-run", palette, cx.listener(|view, _, window, cx| start(view, window, cx))))
            .child(file_button("閉じる", "production-close", palette, cx.listener(|view, _, window, cx| cancel(view,window,cx)))))
            .when(edit.busy && tool == Watch, |row| row.child(file_button("監視を停止", "stop-watch", palette,
                cx.listener(|view, _, window, cx| cancel(view, window, cx)))))
            .when(!edit.message.is_empty(), |row| row.child(file_button("結果をコピー", "production-copy", palette,
                cx.listener(|view, _, _, cx| if let Some(e) = &view.production { cx.write_to_clipboard(gpui::ClipboardItem::new_string(e.message.clone())); })))))
        .child(div().mt(px(8.)).child(edit.message.clone()));
    div().id("production").track_focus(&edit.focus).tab_group().size_full().flex().bg(palette.surface)
        .text_color(palette.foreground).text_size(px(12.)).p(px(6.)).child(menu).child(fields)
}

enum ResultData { Message(String), Edit(EditCommand), Proposals(Vec<u64>, String) }

fn start(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.production.as_mut().filter(|e| !e.busy) else { return };
    if edit.fields.iter().any(|field| field.read(cx).is_composing()) { return; }
    // The focused Run button disappears while the background job owns the form.
    window.focus(&edit.focus);
    let tool = TOOLS[edit.index].0;
    let args = edit.fields.iter().enumerate().map(|(index, f)| {
        let text = f.read(cx).text();
        if tool == PatchText && index == 3 { text.to_owned() } else { text.trim().to_owned() }
    }).collect::<Vec<_>>();
    edit.busy = true;
    edit.message = "処理中…".into();
    let identity = edit.focus.clone();
    let stop = edit.stop.clone();
    let revision = (view.project_key.clone(), view.autosave_generation, view.active_scene_index);
    let selected = view.selected_clip;
    let project = match tool {
        Refresh | Credits | Doctor | Usage | ExportAup2 => project_for_save(&view.project, view.active_scene_index).into_owned(),
        _ => view.project.clone(),
    };
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async move { run(project, selected, tool, &args, &stop) }).await;
        let _ = this.update(cx, |view,cx| {
            let Some(edit) = view.production.as_mut().filter(|e| e.focus == identity) else { return };
            edit.busy = false;
            let stale = view.project_key != revision.0 || view.autosave_generation != revision.1 || view.active_scene_index != revision.2;
            match result {
                Err(e) => edit.message = format!("エラー：{e}"),
                Ok(ResultData::Message(text)) => edit.message = text,
                Ok(_) if stale => edit.message = "編集中に内容が変わりました。結果は適用していません。".into(),
                Ok(ResultData::Proposals(frames, message)) => { edit.message = message; edit.cues = frames; }
                Ok(ResultData::Edit(command)) => match view.history.execute(&mut view.project, command) {
                    Ok(()) => {
                        edit.message = "適用しました。閉じて Ctrl+Z で元に戻せます。".into();
                        edit.cues.clear();
                        schedule_autosave(view,cx);
                    }
                    Err(e) => edit.message = e,
                },
            }
            cx.notify();
        });
    }).detach();
}

fn run(mut project: Project, selected: Option<u64>, tool: Tool, a: &[String], stop: &AtomicBool) -> Result<ResultData, String> {
    let path = |i: usize| -> Result<&Path, String> {
        if a[i].is_empty() { Err(format!("{}を指定してください", tool.fields()[i].0)) } else { Ok(Path::new(&a[i])) }
    };
    let switch = |i: usize| match a[i].as_str() { "on" => Ok(true), "off" => Ok(false), _ => Err("on / off を指定してください") };
    let int = |i: usize| a[i].parse::<u64>().map_err(|_| format!("{}は整数で指定してください", tool.fields()[i].0));
    let float = |i: usize| a[i].parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("{}は数値で指定してください",tool.fields()[i].0));
    let target = || selected.ok_or("対象を選択してください");
    let count = project.tracks.len();
    let mut changes = Vec::new();
    let message = |s: String| Ok(ResultData::Message(s));
    let done = || message("完了しました。".to_string());
    match tool {
        Bake | Matte | ApplyScript => {
            let id = target()?;
            if tool == ApplyScript {
                if a[2] != "on" { return Err("信頼するスクリプトの場合のみ on と入力してください".into()); }
                let params = serde_json::from_str(&a[1]).map_err(|e| format!("パラメーター JSON が不正です: {e}"))?;
                exo::script::apply(&mut project, id, path(0)?, &params)?;
            }
            if tool == Bake { numeric_motion::bake(&mut project, id, &a[0], &a[1])?; }
            let (track, clip) = project.tracks.iter_mut().find_map(|t| t.clips.iter_mut().find(|c| c.id == id).map(|c| (t.id, c))).ok_or("対象がありません")?;
            if clip.preview_locked { return Err("対象はロックされています".into()); }
            if tool == Matte {
                clip.matte = if a[0].is_empty() { None } else { Some(scene_render::Matte { track_id: int(0)?, offset: a[1].parse().map_err(|_| "時間差が不正です")?, invert: switch(2)? }) };
            }
            let new = clip.clone();
            scene_render::validate_mattes(&project)?;
            changes.push(EditCommand::ReplaceClips { remove: vec![(track,id)], insert: vec![(track,new)], moves: Default::default() });
        }
        Letters => {
            let id = target()?;
            let points = a[6].split(';').filter(|s| !s.trim().is_empty()).map(|p| {
                let (x,y) = p.split_once(',').ok_or("パスは x,y; x,y で指定してください")?;
                Ok([x.trim().parse::<f32>().map_err(|_| "不正なX座標")?, y.trim().parse::<f32>().map_err(|_| "不正なY座標")?])
            }).collect::<Result<Vec<_>,String>>()?;
            let settings = serde_json::json!({"unit":a[0],"preset":a[1],"stagger_frames":int(2)?,"duration_frames":int(3)?,
                "rotation_degrees":float(4)?,"scale_percent":float(5)?,"path":points,"orient_to_path":switch(7)?});
            letter_motion::apply_json(&mut project,id,settings.to_string().as_bytes())?;
            changes.push(EditCommand::SetClipHidden { clip_id:id, hidden:true });
        }
        Shapes => {
            let color = u32::from_str_radix(a[6].trim_start_matches('#'),16).map_err(|_| "色は AARRGGBB で指定してください")?;
            let mut settings = serde_json::json!({"duration_seconds":float(4)?,"size":float(3)?,"seed":int(5)?,"color_argb":color,
                "shapes":[{"kind":a[0],"count":int(1)?,"radius":float(2)?,"x":float(9)?,"y":float(10)?}]});
            if !a[7].is_empty() { settings["audio_source"] = a[7].clone().into(); settings["frequency_range"] = float(8)?.into(); }
            array_shapes::generate_json(&mut project, &settings.to_string())?;
        }
        Cues | Cuts => {
            let report = if tool == Cuts { auto_sfx::detect_cuts(&project)? } else { auto_sfx::propose(&project) };
            let frames = report["proposals"].as_array().unwrap().iter().filter_map(|p| p["frame"].as_u64()).collect::<BTreeSet<_>>();
            let text = format!("{} 箇所。「確認した位置にSEを追加」で位置を編集できます。\n{}", frames.len(), serde_json::to_string_pretty(&report).unwrap());
            return Ok(ResultData::Proposals(frames.into_iter().collect(),text));
        }
        Sound => {
            let frames = a[1].split(',').map(|f|f.trim().parse::<u64>()).collect::<Result<Vec<_>,_>>().map_err(|_| "フレーム番号が不正です")?;
            auto_sfx::apply(&mut project,path(0)?,&frames)?;
        }
        ImportLabels => {
            let first = cli::next_clip_id(&project)?;
            labels::import(&mut project,path(0)?)?;
            let clips = project.tracks[..count].iter().flat_map(|t| t.clips.iter().filter(|c| c.id >= first).map(|c| (t.id,c.clone()))).collect::<Vec<_>>();
            if !clips.is_empty() { changes.push(EditCommand::AddClips { clips }); }
        }
        ApplyFace => {
            let before = project.tracks.iter().map(|t| t.visible).collect::<Vec<_>>();
            cli::read_expressions(path(0)?)?.apply(&a[1], &mut project)?;
            let flags = project.tracks.iter().zip(before).filter(|(t, old)| t.visible != *old).map(|(t,_)| (t.id,t.visible,t.muted)).collect::<Vec<_>>();
            if !flags.is_empty() { changes.push(EditCommand::SetTrackFlagsMany(flags)); }
        }
        SaveFace | LockFace => {
            let file = path(0)?;
            let mut library = if tool == SaveFace && !file.try_exists().map_err(|e|e.to_string())? { psd::ExpressionLibrary::default() } else { cli::read_expressions(file)? };
            if tool == SaveFace { library.save(&a[1], &project)?; }
            else { if a[1].is_empty() { return Err("レイヤー名を指定してください".into()); } library.set_manual(&a[1],switch(2)?); }
            cli::save_expressions(file,&library)?;
            return done();
        }
        Refresh => {
            let input = path(0)?;
            let format = input.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            if !matches!(format.as_str(),"psd"|"vvproj"|"aisp") { return Err("対応する元ファイルを選択してください".into()); }
            project_open::convert_with_previous(&format,input,path(1)?,Some(project))?;
            return message(format!("更新版を保存しました：{}",a[1]));
        }
        Watch => { watch_input::watch(path(0)?,path(1)?,(!a[3].is_empty()).then_some(a[3].as_str()),int(2)?,stop)?; return done(); }
        ExportLabels => { labels::export(&project,path(0)?)?; return done(); }
        Credits => { credits::export(&project,path(0)?,path(1)?)?; return done(); }
        InspectExo => return message(exo::inspect_file(path(0)?)?.to_string()),
        ExportAup2 => { exo::export_aup2(&project,path(0)?)?; return done(); }
        PatchText => { exo::patch_text(path(0)?,path(1)?,int(2)?,&a[3])?; return done(); }
        RenderDll => {
            if a[3] != "on" { return Err("DLL 実行には明示的な信頼確認として on を入力してください".into()); }
            exo::dll::render(path(0)?,path(1)?,path(2)?)?;
            return done();
        }
        ExportExo => { exo::export(&project,path(0)?)?; return done(); }
        ExportExoV2 => { exo::export_v2(&project,path(0)?)?; return done(); }
        ExportObject => { exo::alias::export(&project,path(0)?)?; return done(); }
        Doctor => return message(plugins::dev::doctor(&project)?.to_string()),
        Usage => return message(serde_json::to_string_pretty(&relink::usage(&project)).map_err(|e|e.to_string())?),
        Init => { plugins::dev::init(&path(0)?.join(&a[1]),&a[1])?; return done(); }
        Validate => return message(plugins::dev::validate(path(0)?)?.to_string()),
    }
    if project.tracks.len() > count { changes.push(EditCommand::AddTracks { tracks:project.tracks.split_off(count) }); }
    Ok(match changes.len() {
        0 => ResultData::Message("変更はありません。".into()),
        1 => ResultData::Edit(changes.pop().unwrap()),
        _ => ResultData::Edit(EditCommand::Batch(changes)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_title_and_keys_are_single_reversible_edits() {
        let mut p = Project::sample();
        p.tracks = vec![document::track(1, "字幕", document::TrackKind::Text, vec![document::clip(1,"あいう",0,90,ClipKind::Text)])];
        let mut history = History::default();
        for tool in [Letters, Shapes, Bake] {
            let args = tool.fields().iter().map(|f| f.2.to_owned()).collect::<Vec<_>>();
            let before = serde_json::to_value(&p).unwrap();
            let ResultData::Edit(cmd) = run(p.clone(),Some(1),tool,&args,&AtomicBool::default()).unwrap() else { panic!() };
            history.execute(&mut p,cmd).unwrap();
            p.validate().unwrap();
            match tool {
                Letters => assert!(p.tracks[0].clips[0].hidden && p.tracks.len() == 4),
                Shapes => assert_eq!(p.tracks.len(),9),
                Bake => assert_eq!(p.tracks[0].clips[0].position_x_keyframes.len(),90),
                _ => unreachable!(),
            }
            history.undo(&mut p).unwrap();
            assert_eq!(serde_json::to_value(&p).unwrap(), before);
        }
        assert!(run(p,Some(1),Matte,&["1".into(),"0".into(),"off".into()],&AtomicBool::default()).is_err());
    }
}
