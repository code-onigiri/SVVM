use super::*;
use std::collections::BTreeSet;

const SETS: &[(&str, &[(&str, &str, &str, &str)])] = &[
    (
        "基本編集",
        &[
            ("workspace", "全体・設定・プロジェクト", "内蔵", "なし"),
            ("library", "素材一覧・検索・再リンク", "内蔵", "素材管理"),
            ("text", "テキスト・字幕編集", "内蔵", "タイムライン編集"),
            ("motion", "キーフレーム・グラフ編集", "内蔵", "タイムライン編集"),
            ("composite", "レイヤー合成", "内蔵", "タイムライン表示"),
            ("effects", "内蔵映像・音声エフェクト", "内蔵", "タイムライン編集"),
            ("audio", "音声ミキサー・波形", "内蔵", "音声編集"),
            ("publish", "映像書き出し", "内蔵", "書き出し"),
        ],
    ),
    ("会話・実況", &[
        ("dialogue", "セリフ・字幕一覧", "内蔵", "会話・字幕編集"),
        ("speech", "読み上げ辞書・音声", "内蔵", "読み上げ設定"),
        ("portrait", "立ち絵・表情", "内蔵", "会話表示"),
        ("acting", "モーショントラッキング", "内蔵", "トラッキング編集"),
    ]),
    ("MV・映像演出", &[
        ("camera", "3Dカメラ", "内蔵", "カメラ編集"),
        ("generators", "素材・図形生成", "内蔵", "素材生成"),
        ("automation", "自動化・一括処理", "内蔵", "自動編集"),
    ]),
    ("録画・文字起こし", &[
        ("recording", "録画取り込み", "未検証", "録画連携"),
        ("transcription", "Whisper文字起こし", "内蔵", "文字起こし"),
    ]),
    ("他ソフトとの交換", &[("interchange", "他ソフトとの交換", "内蔵", "インポート・書き出し")]),
];

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub(super) struct Packages(BTreeSet<String>);

impl Packages {
    pub(super) fn load() -> Self {
        workspace::config_path()
            .and_then(|p| std::fs::read(p.with_file_name("disabled-packages.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(super) fn enabled(&self, id: &str) -> bool {
        !self.0.contains(id)
    }

    fn toggle(&mut self, ids: &[&str]) -> Result<(), String> {
        let mut next = Self(self.0.clone());
        let enable = ids.iter().any(|id| !self.enabled(id));
        for &id in ids {
            if enable {
                next.0.remove(id);
            } else {
                next.0.insert(id.into());
            }
        }
        let path = workspace::config_path()
            .ok_or("設定先がありません")?
            .with_file_name("disabled-packages.json");
        workspace::Workspace::write_config(
            &path,
            &serde_json::to_vec(&next).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        *self = next;
        Ok(())
    }

    pub(super) fn panel(&self, palette: Palette, cx: &Context<Gallery>) -> gpui::Div {
        let toggle = |ids: Vec<&'static str>| {
            cx.listener(move |view, _, _, cx| {
                let result = view.packages.toggle(&ids);
                if let Some(edit) = &mut view.plugin_edit {
                    edit.error = result.err();
                }
                cx.notify();
            })
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child("内蔵機能（Linux／macOS 未検証）・無効化しても既存の映像と音声は維持")
            .children(SETS.iter().enumerate().map(|(i, &(name, features))| {
                let ids: Vec<_> = features.iter().map(|feature| feature.0).collect();
                let all = ids.iter().all(|id| self.enabled(id));
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(3.))
                    .child(file_button(
                        format!("{name}：{}", if all { "一括オフ" } else { "一括オン" }),
                        ("package-set", i),
                        palette,
                        toggle(ids),
                    ))
                    .children(features.iter().map(|&(id, description, _, _)| {
                        file_button(
                            format!("{} {description}", if self.enabled(id) { "✓" } else { "−" }),
                            id, palette, toggle(vec![id]),
                        )
                    }))
            }))
    }
}

pub(super) fn require(id: &str) -> Result<(), String> {
    if Packages::load().enabled(id) {
        Ok(())
    } else {
        Err(format!("プラグイン管理で {id} を有効にしてください。"))
    }
}

#[test]
fn package_sets_are_unique_and_disabling_keeps_other_features() {
    let ids: BTreeSet<_> = SETS
        .iter()
        .flat_map(|(_, features)| features.iter().map(|feature| feature.0))
        .collect();
    assert_eq!(ids.len(), 18);
    let settings: Packages = serde_json::from_str(r#"["motion"]"#).unwrap();
    assert!(!settings.enabled("motion"));
    assert!(settings.enabled("camera"));
    assert!(SETS.iter().flat_map(|(_, features)| features.iter()).any(|(id, _, os, _)| *id == "recording" && *os == "未検証"));
}
