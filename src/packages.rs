use super::*;
use std::collections::BTreeSet;

use crate::NATIVE_SETS as SETS;

fn owner(table: &[(&str, &'static str)], name: &str) -> Option<&'static str> {
    table.binary_search_by(|entry| entry.0.cmp(name)).ok().map(|i| table[i].1)
}

pub(crate) fn cli_owner(flag: &str) -> Option<&'static str> {
    owner(NATIVE_CLI, flag)
}

pub(crate) fn dependency(name: &str) -> Option<&'static str> {
    owner(NATIVE_REQUIRES, name)
}

pub(crate) fn mcp_owner(name: &str) -> Option<&'static str> {
    owner(NATIVE_MCP, name)
}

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

    pub(super) fn apply_preview_providers(&self) {
        crate::gpu_preview::set_enabled(self.enabled("composite"));
        for provider in &NATIVE_PREVIEWS {
            provider.set_enabled(self.enabled(provider.id));
        }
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
        self.apply_preview_providers();
        Ok(())
    }

    pub(super) fn panel(&self, palette: Palette, cx: &Context<Gallery>) -> gpui::Div {
        let toggle = |ids: Vec<&'static str>| {
            cx.listener(move |view, _, _, cx| {
                let result = view.packages.toggle(&ids);
                if result.is_ok() {
                    production_tools::revoke_disabled(view);
                    #[cfg(target_os = "macos")]
                    { view.native_menus.key = None; }
                    if ids.contains(&"workspace") {
                        view.apply_profile_dock();
                    }
                    if ids.iter().any(|id| NATIVE_PREVIEWS.iter().any(|p| p.id == *id)) {
                        let backend = view.preview_queue.backend();
                        preview_queue::change_backend(view, backend, cx);
                    } else if ids.contains(&"workspace") {
                        preview_queue::invalidate_cache();
                        queue_preview(view, true, cx);
                    }
                }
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
            .child("標準プラグイン（編集機能）・オフにしても既存の映像と音声は維持")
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
                    .children(features.iter().map(|&(id, description, _)| {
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
fn native_commands_match_exact_names_including_aliases() {
    for alias in ["--inspect-aviutl", "--inspect-exo", "--inspect-aup", "--inspect-aup2"] {
        assert_eq!(cli_owner(alias), Some("interchange"));
    }
    assert_eq!(mcp_owner("svvm_inspect_aviutl"), Some("interchange"));
    assert_eq!(cli_owner("--inspect"), None);
    assert_eq!(mcp_owner("svvm_inspect"), None);
    assert_eq!(cli_owner("--split-clip"), None);
    assert_eq!(mcp_owner("svvm_list_packages"), None);
    assert_eq!(cli_owner("--add-effect"), Some("effects"));
    assert_eq!(mcp_owner("svvm_add_effect"), Some("effects"));
    assert_eq!(cli_owner("--export-mp4"), Some("publish"));
    assert_eq!(mcp_owner("svvm_live_preview"), Some("publish"));
}

#[test]
fn package_sets_are_unique_and_disabling_keeps_other_features() {
    let mut ids = BTreeSet::new();
    for &(_, features) in SETS {
        for &(id, _, _) in features {
            assert!(ids.insert(id), "duplicate provider {id}");
        }
    }
    let settings: Packages = serde_json::from_str(r#"["motion"]"#).unwrap();
    let active = |label| NATIVE_EDITORS.iter().any(|&(id, name, _)| {
        name == label && settings.enabled(id)
    });
    assert!(!active("グラフエディター…"));
    assert!(active("3Dカメラ…"));
    assert!(NATIVE_EDITORS.iter().any(|&(id, _, _)| id == "motion"));
    assert!(NATIVE_EDITORS.iter().chain(NATIVE_CONNECTIONS).all(|(id, _, _)| ids.contains(id)));
}
