//! Editor entry points for production operations shared with the CLI.
use super::*;
use gpui::Entity;

#[path = "production_tools/collect.rs"]
mod collect;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Letters, Shapes, Bake, Matte, Cues, Cuts, Sound, ImportLabels, ExportLabels, Credits,
    InspectExo, ExportExo, ExportExoV2, ExportObject, ExportAup2, PatchText, ApplyScript, RenderDll,
    Refresh, SaveFace, ApplyFace, LockFace, Watch, Usage, Doctor, Init, Validate, Collect, Silence, ImageMatch, ApplyCut,
    DialogueImages, Bleep, Bands, Stems, Trails, Items, Affine, Scopes, Chapter, Timestamps,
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
    (PatchText, "AviUtl 字幕の差し替え", "interchange"),
    (ApplyScript, "AviUtl スクリプト適用", "interchange"),
    (RenderDll, "AviUtl 1 映像フィルター", "interchange"),
    (Collect, "プロジェクトと素材を集約", "library"),
    (Silence, "録画・音声の無音カット", "automation"),
    (DialogueImages, "台本画像・話者アイコン", "automation"),
    (Bleep, "範囲指定の規制音・消音", "audio"),
    (Bands, "32バンドEQ", "audio"),
    (Stems, "音声ステム書き出し", "audio"),
    (Trails, "時間差複製・残像", "generators"),
    (Items, "選択アイテムを書き出す", "interchange"),
    (Affine, "選択位置の一括変換", "automation"),
    (Scopes, "映像スコープ", "effects"),
    (ImageMatch, "録画の画像一致カット", "automation"),
    (Chapter, "チャプターを追加", "publish"),
    (Timestamps, "投稿用タイムスタンプ", "publish"),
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
            Sound => &[("効果音", File, ""), ("位置 (f、カンマ区切り)", Text, "")],
            ImageMatch => &[("比較用の画像", File, ""), ("最低一致率 (%)", Text, "97"),
                ("最短の一致 (f)", Text, "5"), ("削除する範囲 (f)", Text, "")],
            Silence | ApplyCut => &[("無音のしきい値 (dB)", Text, "-40"), ("最短の無音 (秒)", Text, "0.5"),
                ("前後に残す長さ (f)", Text, "2"), ("削除する範囲 (f)", Text, "")],
            DialogueImages => &[("画像一覧 CSV / TSV", File, ""), ("中心 X", Text, "0"), ("中心 Y", Text, "0"), ("拡大率 (%)", Text, "100")],
            Bleep => &[("周波数 (Hz)", Text, "1000"), ("振幅 (%)・0で消音", Text, "15"), ("対象範囲 (f)", Text, "")],
            Bands => &[("周波数:ゲイン:Q", Text, "125:-3,1000:2:0.7")],
            Stems => &[("新規フォルダーの保存先", Output, "")],
            Trails => &[("複製数", Text, "3"), ("時間差 (f)", Text, "2"), ("移動量 X", Text, "0"),
                ("移動量 Y", Text, "0"), ("不透明度の保持率 (%)", Text, "60")],
            Items => &[("対象アイテム ID", Text, ""), ("出力先 EXO / object / 画像", Output, ""), ("静止画のフレーム", Text, "0")],
            Affine => &[("対象アイテム ID", Text, ""), ("時間方向の倍率 (%)", Text, "100"),
                ("移動量 (f)", Text, "0"), ("レイヤー移動量", Text, "0"), ("上下反転 on / off", Text, "off")],
            Scopes => &[("解析するフレーム", Text, "0")],
            Chapter => &[("章のタイトル", Text, ""), ("開始フレーム", Text, "0")],
            Timestamps => &[("保存先 TXT（省略可）", Output, "")],
            ImportLabels => &[("Audacity ラベル TXT", File, "")],
            ExportLabels => &[("出力先 TXT", Output, "")],
            ExportExo | ExportExoV2 => &[("出力先 EXO", Output, "")],
            ExportObject => &[("出力先 .object", Output, "")],
            InspectExo => &[("プロジェクト・素材・拡張機能", File, "")],
            ExportAup2 => &[("出力先 .aup2", Output, "")],
            PatchText => &[("AUP / AUP2 / EXO / .object", File, ""), ("出力先（同じ拡張子）", Output, ""), ("診断結果の字幕 ID", Text, "1"), ("置換テキスト", Text, "")],
            ApplyScript => &[("スクリプト .anm / .anm2", File, ""), ("パラメーター JSON", Text, "{}"), ("信頼して実行（on と入力）", Text, "")],
            RenderDll => &[("動画または静止画", File, ""), ("フィルター .auf", File, ""), ("出力先 .mkv / .mp4", Output, ""), ("信頼して実行（on と入力）", Text, "")],
            Credits => &[("素材別の表記 JSON", File, ""), ("出力先 TXT", Output, "")],
            Refresh => &[("元ファイル .psd / .vvproj / .aisp", File, ""), ("新規プロジェクト .json", Output, "")],
            SaveFace => &[("表情ライブラリ JSON（更新）", Output, ""), ("表情名", Text, "")],
            ApplyFace => &[("表情ライブラリ JSON", File, ""), ("表情名", Text, "")],
            LockFace => &[("表情ライブラリ JSON（更新）", File, ""), ("レイヤーの階層名", Text, ""), ("固定 on / off", Text, "on")],
            Watch => &[("監視フォルダー", Folder, ""), ("保存フォルダー", Folder, ""), ("秒数（0 で一度だけ）", Text, "0"), ("話者名（空ならOBS録画）", Text, "")],
            Validate => &[("プラグインフォルダー", Folder, "")],
            Collect => &[("新規フォルダーの保存先", Output, "")],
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
    cues: BTreeSet<u64>,
    report: Option<Arc<auto_sfx::Report>>,
    scope: Option<Arc<gpui::Image>>,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let focus = cx.focus_handle();
    window.focus(&focus);
    if view.is_playing { run_editor_command(view, EditorCommand::PlayPause, window, cx); }
    view.production = Some(Edit { focus, index: 0, fields: vec![], message: String::new(), busy: false, stop: Arc::default(), cues: BTreeSet::new(), report: None, scope: None });
    choose(view, TOOLS.iter().position(|(_, _, pkg)| pkg.is_empty() || view.packages.enabled(pkg)).unwrap(), cx);
}

fn choose(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    let (tool, _, package) = TOOLS[index];
    let selection = matches!(tool, Items | Affine).then(|| clip_selection::selected(view));
    let Some(edit) = view.production.as_mut().filter(|e| !e.busy) else { return };
    if !package.is_empty() && !view.packages.enabled(package) { return; }
    edit.index = index;
    edit.report = None;
    edit.scope = None;
    edit.fields = tool.fields().iter().map(|&(_, _, value)| cx.new(|cx| TextInput::new(value, view.theme, cx))).collect();
    let set = |i: usize, text: String, cx: &mut Context<Gallery>| edit.fields[i].update(cx, |input, cx| input.set_text(text, cx));
    let selected = view.project.tracks.iter().find_map(|t| t.clips.iter().find(|c| Some(c.id) == view.selected_clip).map(|c| (t, c)));
    if let Some(ids) = selection {
        set(0, ids.iter().map(u64::to_string).collect::<Vec<_>>().join(","), cx);
        if tool == Items { set(2, view.project.current_frame.to_string(), cx); }
    }
    edit.message = match tool {
        RenderDll => "Wine 経由で外部コードを実行します。隔離環境ではありません。信頼できる 32bit フィルターだけを指定してください。".into(),
        PatchText => "変換前診断で字幕 ID を確認し、同じフォルダーに新しい名前で保存してください。".into(),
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
            use std::fmt::Write;
            let mut positions = String::new();
            for frame in &edit.cues {
                if !positions.is_empty() { positions.push(','); }
                write!(positions, "{frame}").unwrap();
            }
            set(1, positions, cx);
            "効果音ファイルと配置するフレームを確認して実行してください。".into()
        }
        LockFace => {
            if let Some((track, _)) = selected { set(1, track.name.clone(), cx); }
            "固定したパーツは表情を適用しても変わりません。".into()
        }
        Cues | Cuts => "検出だけではタイムラインを変更しません。".into(),
        Scopes => {
            set(0, view.project.current_frame.to_string(), cx);
            "出力時の映像から輝度波形、色差、RGB分布とパレードを表示します。".into()
        }
        Items => "選択部分だけを保存します。.exo / .object は先頭を0フレームに、.png は背景を透明にします。.jpg では背景色を使います。".into(),
        Affine => "クリップの尺を変えずに開始位置の間隔とレイヤーを一括変更します。負の倍率で順序を逆にできます。".into(),
        Bands => "音声・動画を選択し、周波数 (Hz):ゲイン (dB):Q をカンマ区切りで最大32組指定します。Q は省略時1。ゲインは −60～60 dB。".into(),
        Stems => "現在のシーンの音声をレイヤーごとに同じ長さの WAV として新規フォルダーに出力します。".into(),
        Trails => "選択した映像・画像・図形・文字を時間と位置をずらして複製します。複製ごとに不透明度を減らし、音声は重ねません。".into(),
        Bleep => if let Some((_, clip)) = selected {
            format!("{}（{}～{} f）\nシーン先頭からの開始-終了を 10-20,35-50 の形式で指定します。終了は含みません。字幕と元の素材は変更しません。",
                clip.voice.as_ref().map_or(clip.name.as_str(), |v| &v.text), clip.start_frame, clip.start_frame + clip.duration_frames)
        } else { "先にタイムラインで音声または動画を選択してください。".into() },
        DialogueImages => "例：@霊夢,霊夢.png または 3,地図.png。表と同じフォルダーからの相対パスを指定します。開始順のセリフ番号（1から）が話者指定より優先されます。".into(),
        Chapter => {
            set(1, view.project.current_frame.to_string(), cx);
            "非表示のラベルレイヤーに章を追加します。動画には表示されません。".into()
        }
        Timestamps => "OBS のチャプターと Audacity ラベルを時刻順に並べます。保存先を空欄にすると結果をコピーできます。".into(),
        ImageMatch => "通常速度の録画を選び、ロード画面などの見本画像を指定します。画面全体の色を比較します。候補を確認してからカットしてください。".into(),
        Silence => if let Some((_, clip)) = selected {
            format!("対象：{}。検出後、不要な候補を外してからカットしてください。開始-終了（終了は含まない）をカンマで区切ります。他のアイテムは動きません。", clip.name)
        } else { "先にタイムラインで単独の録画または音声を選択してください。".into() },
        Refresh => "現在の編集を含む新しいファイルを作ります。元のプロジェクトは置き換えません。".into(),
        Collect => "未保存の編集を含む全シーンと使用素材を新規フォルダーにコピーします。コピー先の素材は絶対パスで参照するため、移動後は再リンクが必要です。".into(),
        Watch => "録画、または WAV と同名の TXT・SRT・VTT のいずれか（LAB は任意）を別プロジェクトとして取り込みます。".into(),
        SaveFace => "同名の表情は更新します。他の表情は保持します。".into(),
        _ => String::new(),
    };
    cx.notify();
}

pub(super) fn revoke_disabled(view: &mut Gallery) {
    if let Some(edit) = &view.production {
        let package = TOOLS[edit.index].2;
        if !package.is_empty() && !view.packages.enabled(package) {
            edit.stop.store(true, Ordering::Release);
            view.production = None;
        }
    }
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if let Some(edit) = &view.production {
        if edit.fields.iter().any(|f| f.read(cx).is_composing()) { return; }
        if edit.busy && !matches!(TOOLS[edit.index].0, Watch | ImageMatch | Cuts | Silence) { return; }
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
                (ImageMatch, 1) => Some((0., 100., 1.)),
                (ImageMatch, 2) => Some((1., u64::MAX as f64, 1.)),
                (Silence, 0) => Some((-100., -1., 1.)),
                (Silence, 1) => Some((0.01, 60., 0.1)),
                (Silence, 2) => Some((0., 10000., 1.)),
                (Bleep, 0) => Some((20., 20000., 10.)),
                (Bleep, 1) => Some((0., 100., 1.)),
                (Trails, 0) => Some((1., 64., 1.)),
                (Trails, 1) => Some((0., u64::MAX as f64, 1.)),
                (Trails, 4) => Some((0.01, 100., 1.)),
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
            .child(file_button(match tool { Silence => "無音を検出", ImageMatch => "一致を検出", _ => "実行" }, "production-run", palette,
                cx.listener(move |view, _, window, cx| start(view, tool, window, cx))))
            .when(matches!(tool, Silence | ImageMatch), |row| row.child(file_button("指定範囲をカット", "production-cut", palette,
                cx.listener(|view, _, window, cx| start(view, ApplyCut, window, cx)))))
            .child(file_button("閉じる", "production-close", palette, cx.listener(|view, _, window, cx| cancel(view,window,cx)))))
            .when(edit.busy && matches!(tool, Watch | ImageMatch | Cuts | Silence), |row| row.child(file_button(if tool == Watch { "監視を停止" } else { "検出を中止" }, "stop-watch", palette,
                cx.listener(|view, _, window, cx| cancel(view, window, cx)))))
            .when(!edit.message.is_empty(), |row| row.child(file_button("結果をコピー", "production-copy", palette,
                cx.listener(|view, _, _, cx| if let Some(e) = &view.production {
                    let mut text = e.message.clone();
                    if let Some(report) = &e.report {
                        text.push('\n');
                        text.push_str(&serde_json::to_string_pretty(report.as_ref()).unwrap());
                    }
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                })))))
        .child(div().mt(px(8.)).child(edit.message.clone()))
        .when_some(edit.report.as_ref().filter(|r| !r.proposals.is_empty()), |panel, report| {
            let report = Arc::clone(report);
            let count = report.proposals.len();
            panel.child(div().flex().items_center().mt(px(8.)).gap(px(8.))
                .child(file_button("全選択", "cues-all", palette, cx.listener(|view, _, _, cx| {
                    if let Some(edit) = &mut view.production && let Some(report) = &edit.report {
                        edit.cues.extend(report.proposals.iter().map(|cue| cue.frame));
                        cx.notify();
                    }
                })))
                .child(file_button("全解除", "cues-clear", palette, cx.listener(|view, _, _, cx| {
                    if let Some(edit) = &mut view.production {
                        edit.cues.clear();
                        cx.notify();
                    }
                })))
                .child(format!("{} 箇所を選択中", edit.cues.len()))
                .when(!edit.cues.is_empty(), |row| row.child(file_button("選択位置にSEを追加…", "cues-sound", palette,
                    cx.listener(|view, _, _, cx| {
                        if let Some(i) = TOOLS.iter().position(|t| t.0 == Sound) { choose(view, i, cx); }
                    })))))
            .when(tool == Cues, |panel| panel.child(div().flex().items_center().mt(px(8.)).gap(px(8.))
                .child("種類で選択")
                .children([("voice", "発話のみ"), ("expression", "表情のみ"), ("cut", "切替のみ")].into_iter().map(|(kind, name)| {
                    file_button(name, kind, palette, cx.listener(move |view, _, _, cx| {
                        if let Some(edit) = &mut view.production && let Some(report) = &edit.report {
                            edit.cues = report.proposals.iter().filter(|cue| cue.kind == kind).map(|cue| cue.frame).collect();
                            cx.notify();
                        }
                    }))
                }))))
            .child(gpui::uniform_list("production-cues", count, cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                let p = &view.project;
                range.map(|i| {
                    let cue = &report.proposals[i];
                    let label = match cue.kind { "voice" => "発話", "expression" => "表情", _ => "切替" };
                    let name = cue.source(p).map(|clip| match cue.kind {
                        "voice" => clip.voice.as_ref().map(|v| &v.character),
                        "expression" => clip.portrait.as_ref().map(|v| &v.character),
                        _ => None,
                    }.unwrap_or(&clip.name));
                    let time = format_time(cue.frame, p.frame_rate_num, p.frame_rate_den);
                    let frame = cue.frame;
                    let checked = view.production.as_ref().is_some_and(|edit| edit.cues.contains(&frame));
                    div().w_full().h(px(25.)).flex().items_center()
                        .child(div().w(px(130.)).child(dialog_checkbox(("cue-position", i), time, checked, palette,
                            cx.listener(move |view, _, _, cx| {
                                if let Some(edit) = &mut view.production {
                                    if !edit.cues.remove(&frame) { edit.cues.insert(frame); }
                                    cx.notify();
                                }
                            }))))
                        .child(div().w(px(94.)).child(format!("{} f", cue.frame)))
                        .child(div().w(px(54.)).child(label))
                        .child(div().flex_1().min_w_0().truncate().child(name.cloned().unwrap_or_default()))
                        .child(div().ml(px(8.)).flex_none().text_color(palette.muted).child(format!("ID {}", cue.source_id)))
                }).collect()
            })).mt(px(8.)).w_full().h(px(25. * count.min(15) as f32)).flex_none())
        })
        .when_some(edit.scope.as_ref(), |panel, image| panel.child(
            gpui::img(image.clone()).w_full().h(px(352.)).object_fit(gpui::ObjectFit::Contain)));
    div().id("production").track_focus(&edit.focus).tab_group().size_full().flex().bg(palette.surface)
        .text_color(palette.foreground).text_size(px(12.)).p(px(6.)).child(menu).child(fields)
}

enum ResultData { Message(String), Edit(EditCommand), Proposals(BTreeSet<u64>, Arc<auto_sfx::Report>), Ranges(Vec<(u64, u64)>), Scope(Vec<u8>, String) }

fn review_cues(mut report: auto_sfx::Report) -> ResultData {
    report.proposals.sort_by_key(|cue| cue.frame);
    let frames = report.proposals.iter().map(|cue| cue.frame).collect();
    ResultData::Proposals(frames, Arc::new(report))
}

fn start(view: &mut Gallery, tool: Tool, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.production.as_mut().filter(|e| !e.busy) else { return };
    let (current, _, package) = TOOLS[edit.index];
    if current != tool && !matches!((tool, current), (ApplyCut, Silence | ImageMatch)) { return; }
    if !package.is_empty() && !view.packages.enabled(package) { return; }
    if edit.fields.iter().any(|field| field.read(cx).is_composing()) { return; }
    // The focused Run button disappears while the background job owns the form.
    window.focus(&edit.focus);
    let args = edit.fields.iter().enumerate().map(|(index, f)| {
        let text = f.read(cx).text();
        if tool == PatchText && index == 3 { text.to_owned() } else { text.trim().to_owned() }
    }).collect::<Vec<_>>();
    if matches!(tool, ImageMatch | Silence) {
        edit.fields[3].update(cx, |input, cx| input.set_text(String::new(), cx));
    }
    edit.busy = true;
    edit.report = None;
    if matches!(tool, Cues | Cuts) { edit.cues.clear(); }
    edit.scope = None;
    edit.message = "処理中…".into();
    let identity = edit.focus.clone();
    let stop = edit.stop.clone();
    let revision = (view.project_key.clone(), view.autosave_generation, view.active_scene_index);
    let task = if tool == Cues {
        // Only frame numbers, kinds and IDs cross the thread boundary.
        let report = auto_sfx::propose(&view.project);
        cx.background_executor().spawn(async move { Ok(review_cues(report)) })
    } else if tool == Cuts {
        let detect = auto_sfx::cut_job(&view.project);
        cx.background_executor().spawn(async move { detect(&stop).map(review_cues) })
    } else {
        let selection = Selection::new(&view.project, view.selected_clip, tool);
        let project_path = view.project_path.as_ref().filter(|_| matches!(tool, Collect | Silence | ImageMatch)).cloned();
        let project = match tool {
            Silence | ImageMatch | ApplyCut | Bleep | Bands | Trails => clip_input(&view.project, selection.id),
            Watch | Init | Validate | InspectExo | PatchText | RenderDll | LockFace => clip_input(&view.project, None),
            Refresh | Credits | Doctor | Usage | ExportAup2 | Collect | Stems | Items | Scopes => project_for_save(&view.project, view.active_scene_index).into_owned(),
            _ => view.project.clone(),
        };
        cx.background_executor().spawn(async move { run(project, project_path.as_deref(), selection, tool, &args, &stop) })
    };
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = task.await;
        let _ = this.update(cx, |view,cx| {
            let Some(edit) = view.production.as_mut().filter(|e| e.focus == identity) else { return };
            edit.busy = false;
            let stale = view.project_key != revision.0 || view.autosave_generation != revision.1 || view.active_scene_index != revision.2;
            match result {
                Err(e) => edit.message = format!("エラー：{e}"),
                Ok(ResultData::Message(text)) => edit.message = text,
                Ok(_) if stale => edit.message = "編集中に内容が変わりました。結果は適用していません。".into(),
                Ok(ResultData::Scope(png, stats)) => {
                    edit.message = stats;
                    edit.scope = Some(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
                }
                Ok(ResultData::Proposals(frames, report)) => {
                    edit.message = if frames.is_empty() {
                        "SEの候補はありません。".into()
                    } else {
                        format!("候補 {} 件・{} 箇所。同じフレームの候補はまとめて選択されます。", report.proposals.len(), frames.len())
                    };
                    edit.cues = frames;
                    edit.report = Some(report);
                }
                Ok(ResultData::Ranges(ranges)) => {
                    let total: u64 = ranges.iter().map(|(a, b)| b - a).sum();
                    let text = ranges.iter().map(|(a,b)| format!("{a}-{b}")).collect::<Vec<_>>().join(",");
                    edit.fields[3].update(cx, |input, cx| input.set_text(text, cx));
                    edit.message = format!("候補 {} 件、計 {total} フレーム。削除範囲は開始-終了（終了を含まない）です。範囲を確認・修正してからカットしてください。", ranges.len());
                }
                Ok(ResultData::Edit(command)) => match view.history.execute(&mut view.project, command) {
                    Ok(()) => {
                        edit.message = "適用しました。閉じて Ctrl+Z で元に戻せます。".into();
                        edit.cues.clear();
                        if tool == ApplyCut {
                            edit.fields[3].update(cx, |input, cx| input.set_text(String::new(), cx));
                        }
                        schedule_autosave(view,cx);
                    }
                    Err(e) => edit.message = e,
                },
            }
            cx.notify();
        });
    }).detach();
}

// A single-clip snapshot cannot allocate IDs from its own contents.
struct Selection {
    id: Option<u64>,
    last_clip: u64,
    last_track: u64,
}

impl Selection {
    fn new(project: &Project, id: Option<u64>, tool: Tool) -> Self {
        let last_clip = if matches!(tool, ApplyCut | Trails) { silence::last_clip_id(project) } else { 0 };
        let last_track = if tool == Trails { project.tracks.iter().map(|t| t.id).max().unwrap_or(0) } else { 0 };
        Self { id, last_clip, last_track }
    }
}

fn clip_input(p: &Project, selected: Option<u64>) -> Project {
    let mut input = empty_timeline(String::new(), [p.width, p.height],
        [p.frame_rate_num, p.frame_rate_den], p.background_argb, p.audio_sample_rate);
    if let Some(id) = selected
        && let Some((track, clip)) = p.tracks.iter().find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    {
        input.tracks[0].id = track.id;
        input.tracks[0].clips.push(clip.clone());
    }
    input
}

fn run(mut project: Project, project_path: Option<&Path>, selection: Selection, tool: Tool, a: &[String], stop: &AtomicBool) -> Result<ResultData, String> {
    let path = |i: usize| -> Result<&Path, String> {
        if a[i].is_empty() { Err(format!("{}を指定してください", tool.fields()[i].0)) } else { Ok(Path::new(&a[i])) }
    };
    let switch = |i: usize| match a[i].as_str() { "on" => Ok(true), "off" => Ok(false), _ => Err("on / off を指定してください") };
    let int = |i: usize| a[i].parse::<u64>().map_err(|_| format!("{}は整数で指定してください", tool.fields()[i].0));
    let float = |i: usize| a[i].parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("{}は数値で指定してください",tool.fields()[i].0));
    let target = || selection.id.ok_or("対象を選択してください");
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
        Items | Affine => {
            let ids = a[0].split([',','、']).map(|s| s.trim().parse::<u64>().map_err(|_| "対象アイテムのIDをカンマ区切りで指定してください。"))
                .collect::<Result<BTreeSet<_>,_>>()?;
            if tool == Items {
                let scene = project.selected_timeline_index;
                item_export::save(&mut project, scene, ids, path(1)?, int(2)?)?;
                return done();
            }
            let shift = |i: usize| a[i].parse::<i64>().map_err(|_| "移動量は整数で指定してください。");
            return item_affine::edit(&project, &ids, a[1].parse().map_err(|_| "倍率は数値で指定してください。")?,
                shift(2)?, shift(3)?, switch(4)?).map(ResultData::Edit);
        }
        Scopes => {
            let (png, stats) = scopes::render(&project, project.selected_timeline_index, int(0)?)?;
            return Ok(ResultData::Scope(png, stats));
        }
        Bands => return bands::edit(&project, target()?, &a[0]).map(ResultData::Edit),
        Stems => return message(stems::export(&project, project.selected_timeline_index, path(0)?)?),
        Trails => {
            let id = target()?;
            let source = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == id).ok_or("複製元がありません。")?;
            return trails::duplicate(source, selection.last_track, selection.last_clip, int(0)?, int(1)?,
                float(2)?, float(3)?, float(4)?).map(ResultData::Edit);
        }
        DialogueImages => {
            let tracks = dialogue_images::build(&project, path(0)?, float(1)?, float(2)?, float(3)?)?;
            return Ok(ResultData::Edit(EditCommand::AddTracks { tracks }));
        }
        Silence | ImageMatch => {
            let root = project_path.and_then(Path::parent).unwrap_or(Path::new("."));
            let value = |i: usize| a[i].parse::<f64>().map_err(|_| format!("{}は数値で指定してください", tool.fields()[i].0));
            if tool == ImageMatch {
                return silence::detect_image(&project, target()?, root, &root.join(path(0)?), value(1)?, int(2)?, stop).map(ResultData::Ranges);
            }
            return silence::detect(&project, target()?, value(0)?, value(1)?, int(2)?, root, stop).map(ResultData::Ranges);
        }
        ApplyCut | Bleep => {
            let error = "範囲を 10-20,35-50 の形式で指定してください。";
            let ranges = a[if tool == Bleep { 2 } else { 3 }].split([',', '、']).map(|range| {
                let (a,b) = range.split_once('-').ok_or(error)?;
                Ok((a.trim().parse().map_err(|_| error)?, b.trim().parse().map_err(|_| error)?))
            }).collect::<Result<Vec<_>, &str>>()?;
            if tool == ApplyCut {
                return silence::edit_with_last_id(&project, target()?, &ranges, selection.last_clip).map(ResultData::Edit);
            }
            return bleep::edit(&project, target()?, &ranges, float(0)?, float(1)?).map(ResultData::Edit);
        }
        Cues | Cuts => unreachable!("cue review runs on extracted inputs"),
        Sound => {
            if a[1].is_empty() { return Err("配置するフレームを指定してください。".into()); }
            let frames = a[1].split(',').map(|f|f.trim().parse::<u64>()).collect::<Result<Vec<_>,_>>().map_err(|_| "フレーム番号が不正です")?;
            auto_sfx::apply(&mut project,path(0)?,&frames)?;
        }
        Timestamps => {
            let text = labels::timestamps(&project)?;
            if !a[0].is_empty() {
                use std::io::Write;
                std::fs::File::create_new(path(0)?).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| e.to_string())?;
            }
            return message(text);
        }
        ImportLabels | Chapter => {
            let first = cli::next_clip_id(&project)?;
            if tool == Chapter { labels::add_chapter(&mut project, int(1)?, &a[0])?; }
            else { labels::import(&mut project,path(0)?)?; }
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
        Collect => return message(collect::save(project, project_path, path(0)?)?),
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
    fn review_preserves_simultaneous_sources_but_offers_each_frame_once() {
        let mut p = Project::sample();
        p.tracks = vec![
            document::track(1, "a", document::TrackKind::Mixed, vec![document::clip(1, "a", 60, 30, ClipKind::Video)]),
            document::track(2, "b", document::TrackKind::Mixed, vec![
                document::clip(2, "b", 10, 30, ClipKind::Image),
                document::clip(3, "c", 60, 30, ClipKind::Image),
            ]),
        ];
        let ResultData::Proposals(frames, report) = review_cues(auto_sfx::propose(&p)) else { panic!() };
        assert_eq!(frames, BTreeSet::from([10, 60]));
        assert_eq!(report.proposals.iter().map(|cue| cue.source_id).collect::<Vec<_>>(), [2, 1, 3]);
        assert_eq!(report.proposals[0].source(&p).unwrap().name, "b");
        p.tracks.swap(0, 1);
        assert!(report.proposals[0].source(&p).is_none());
    }

    #[test]
    fn range_cut_keeps_selected_layer_and_allocates_above_other_layers() {
        let mut project = Project::sample();
        let mut take = document::clip(3, "録音", 10, 30, ClipKind::Audio);
        take.source = Some("voice.wav".into());
        project.tracks = vec![
            document::track(7, "字幕", document::TrackKind::Text, vec![document::clip(80, "台詞", 0, 15, ClipKind::Text)]),
            document::track(12, "録音", document::TrackKind::Audio, vec![take]),
        ];
        let before = serde_json::to_value(&project).unwrap();
        let args = ["", "", "", "15-20"].map(String::from);
        let ResultData::Edit(command) = run(clip_input(&project, Some(3)), None,
            Selection::new(&project, Some(3), ApplyCut), ApplyCut, &args, &AtomicBool::default()).unwrap() else { panic!() };
        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.tracks[1].clips.iter().map(|c| (c.id, c.start_frame, c.duration_frames))
            .collect::<Vec<_>>(), [(3, 10, 5), (81, 15, 20)]);
        history.undo(&mut project).unwrap();
        assert_eq!(serde_json::to_value(&project).unwrap(), before);
    }

    #[test]
    fn generated_title_and_keys_are_single_reversible_edits() {
        let mut p = Project::sample();
        p.tracks = vec![document::track(1, "字幕", document::TrackKind::Text, vec![document::clip(1,"あいう",0,90,ClipKind::Text)])];
        let mut history = History::default();
        for tool in [Letters, Shapes, Bake] {
            let args = tool.fields().iter().map(|f| f.2.to_owned()).collect::<Vec<_>>();
            let before = serde_json::to_value(&p).unwrap();
            let ResultData::Edit(cmd) = run(p.clone(),None,Selection::new(&p, Some(1), tool),tool,&args,&AtomicBool::default()).unwrap() else { panic!() };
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
        let selection = Selection::new(&p, Some(1), Matte);
        assert!(run(p,None,selection,Matte,&["1".into(),"0".into(),"off".into()],&AtomicBool::default()).is_err());
    }
}
