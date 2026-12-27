use super::*;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const LIMIT: usize = 1 << 20;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    geo: bool,
    graph: Value,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    version: u8,
    groups: Vec<Group>,
}
#[derive(Default)]
pub(super) struct Library {
    name: String,
    local: Option<Vec<Group>>,
    external: Vec<(String, Vec<Group>)>,
    error: Option<String>,
}
fn valid(groups: &[Group]) -> Result<()> {
    if groups.len() > 256 {
        return Err("グループの上限は256件です");
    }
    let mut names = std::collections::HashSet::new();
    for group in groups {
        let name = group.name.trim();
        if name.is_empty()
            || name.len() > 128
            || name.chars().any(char::is_control)
            || !names.insert((group.geo, name))
        {
            return Err("重複しないグループ名を入力してください");
        }
        if group.graph["Nodes"].as_array().is_none_or(Vec::is_empty) {
            return Err("保存するノードを選択してください");
        }
        node_design::validate_group(&group.graph, schema(group.geo))?;
    }
    Ok(())
}
fn decode(bytes: &[u8]) -> Result<Vec<Group>> {
    if bytes.len() > LIMIT {
        return Err("ライブラリは1 MiB以下にしてください");
    }
    let pack: Pack = serde_json::from_slice(bytes).map_err(|_| "ライブラリの形式が不正です")?;
    if pack.version != 1 {
        return Err("未対応のライブラリです");
    }
    valid(&pack.groups)?;
    Ok(pack.groups)
}
fn read(path: &Path) -> Result<Vec<Group>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Ok(m) if m.is_file() && m.len() <= LIMIT as u64 => {}
        _ => return Err("nodes.json は1 MiB以下の通常ファイルにしてください"),
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .and_then(|f| f.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| "ノードを読み込めません")?;
    decode(&bytes)
}
pub(crate) fn validate_plugin(dir: &Path) -> Result<bool, String> {
    read(&dir.join("nodes.json"))
        .map(|g| !g.is_empty())
        .map_err(str::to_owned)
}
fn personal() -> Result<PathBuf> {
    crate::workspace::config_path()
        .map(|p| p.with_file_name("graph-library.json"))
        .ok_or("設定フォルダーがありません")
}
fn encode(groups: &[Group]) -> Result<Vec<u8>> {
    #[derive(serde::Serialize)]
    struct Data<'a> {
        version: u8,
        groups: &'a [Group],
    }
    let data = serde_json::to_vec(&Data { version: 1, groups }).map_err(|_| "保存できません")?;
    if data.len() > LIMIT {
        return Err("1 MiBを超えています");
    }
    Ok(data)
}
fn save(groups: &[Group]) -> Result<()> {
    valid(groups)?;
    let data = encode(groups)?;
    let path = personal()?;
    let dir = path.parent().ok_or("保存先がありません")?;
    fs::create_dir_all(dir).map_err(|_| "設定フォルダーを作成できません")?;
    let mut file =
        tempfile::NamedTempFile::new_in(dir).map_err(|_| "保存用ファイルを作成できません")?;
    file.write_all(&data).map_err(|_| "保存できません")?;
    file.persist(path)
        .map_err(|_| "ライブラリを保存できません")?;
    Ok(())
}
fn append(lib: &mut Library, groups: Vec<Group>) -> Result<()> {
    let local = lib.local.as_mut().ok_or("ライブラリを開いてください")?;
    let len = local.len();
    local.extend(groups);
    if let Err(e) = save(local) {
        local.truncate(len);
        return Err(e);
    }
    lib.name.clear();
    Ok(())
}
pub(super) fn panel(v: &Gallery, p: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let geo = geometry(v);
    let lib = &v.mesh_ui.graphs.library;
    let opened = lib.local.is_some();
    let mut panel = div().flex().flex_col().gap(px(3.)).child(action(
        "library-toggle",
        if opened {
            "ライブラリを閉じる"
        } else {
            "ノードライブラリ"
        },
        p,
        cx,
        move |v, _, cx| {
            let lib = &mut v.mesh_ui.graphs.library;
            *lib = Library::default();
            if !opened {
                match personal().and_then(|p| read(&p)) {
                    Ok(groups) => lib.local = Some(groups),
                    Err(e) => lib.error = Some(e.into()),
                }
                for plugin in v.plugin_menu.iter().filter(|p| {
                    p.enabled
                        && p.manifest
                            .plugin
                            .capabilities
                            .iter()
                            .any(|cap| cap == "presets")
                }) {
                    match read(&plugin.dir.join("nodes.json")) {
                        Ok(groups) if !groups.is_empty() => lib
                            .external
                            .push((plugin.manifest.plugin.id.clone(), groups)),
                        Ok(_) => {}
                        Err(e) => lib.error = Some(format!("{}: {e}", plugin.manifest.plugin.name)),
                    }
                }
            }
            cx.notify()
        },
    ));
    if let Some(e) = &lib.error {
        panel = panel.child(e.clone())
    }
    let Some(groups) = &lib.local else {
        return panel;
    };
    panel = panel
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .child("名前")
                .child(field(
                    v,
                    "group-name",
                    lib.name.clone(),
                    p,
                    cx,
                    |v, t, _| {
                        v.mesh_ui.graphs.library.name = t.trim().to_owned();
                        Ok(())
                    },
                ))
                .child(action(
                    "group-save",
                    "選択を保存",
                    p,
                    cx,
                    move |v, _, cx| {
                        let Some((_, c)) = crate::selected_clip_in_project(v) else {
                            return;
                        };
                        let Ok(g) = current(v, c) else { return };
                        let group = Group {
                            name: v.mesh_ui.graphs.library.name.clone(),
                            geo,
                            graph: copy_group(&g, &v.mesh_ui.graphs),
                        };
                        let lib = &mut v.mesh_ui.graphs.library;
                        lib.error = append(lib, vec![group]).err().map(str::to_owned);
                        cx.notify()
                    },
                )),
        )
        .child(
            div()
                .flex()
                .gap(px(3.))
                .child(action(
                    "group-import",
                    "クリップボードから追加",
                    p,
                    cx,
                    |v, _, cx| {
                        let lib = &mut v.mesh_ui.graphs.library;
                        lib.error = cx
                            .read_from_clipboard()
                            .and_then(|item| item.text())
                            .ok_or("JSONをコピーしてください")
                            .and_then(|s| decode(s.as_bytes()))
                            .and_then(|groups| append(lib, groups))
                            .err()
                            .map(str::to_owned);
                        cx.notify()
                    },
                ))
                .child(action(
                    "group-export",
                    "個人設定をコピー",
                    p,
                    cx,
                    |v, _, cx| {
                        let lib = &mut v.mesh_ui.graphs.library;
                        match encode(lib.local.as_ref().unwrap()) {
                            Ok(bytes) => {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    String::from_utf8(bytes).unwrap(),
                                ));
                                v.status = "ノードライブラリをコピーしました"
                            }
                            Err(e) => lib.error = Some(e.into()),
                        }
                        cx.notify()
                    },
                )),
        );
    let packs = std::iter::once(("", groups)).chain(
        lib.external
            .iter()
            .filter(|(id, _)| {
                v.plugin_menu
                    .iter()
                    .any(|pl| pl.enabled && pl.manifest.plugin.id == *id)
            })
            .map(|(id, groups)| (id.as_str(), groups)),
    );
    for (source, items) in packs {
        for (i, group) in items.iter().enumerate().filter(|(_, g)| g.geo == geo) {
            let id = source.to_owned();
            let label = if id.is_empty() {
                group.name.clone()
            } else {
                format!("{id} / {}", group.name)
            };
            let mut row = div().flex().gap(px(3.)).child(action(
                SharedString::from(format!("group-{id}-{i}")),
                label,
                p,
                cx,
                move |v, _, cx| {
                    let lib = &v.mesh_ui.graphs.library;
                    let items = if id.is_empty() {
                        lib.local.as_ref()
                    } else {
                        lib.external.iter().find(|(k, _)| k == &id).map(|(_, g)| g)
                    };
                    if let Some(group) = items.and_then(|g| g.get(i)) {
                        let graph = group.graph.clone();
                        insert_group(v, &graph, cx)
                    }
                },
            ));
            if source.is_empty() {
                row = row.child(action(
                    ("group-remove", i),
                    "削除",
                    p,
                    cx,
                    move |v, _, cx| {
                        let lib = &mut v.mesh_ui.graphs.library;
                        let groups = lib.local.as_mut().unwrap();
                        let old = groups.remove(i);
                        lib.error = save(groups).err().map(|e| {
                            groups.insert(i, old);
                            e.into()
                        });
                        cx.notify()
                    },
                ))
            }
            panel = panel.child(row);
        }
    }
    panel
}
#[test]
fn malformed_packs_do_not_replace_named_groups() {
    let mut groups = vec![Group {
        name: "Orbit".into(),
        geo: true,
        graph: node_design::preset("orbit").unwrap(),
    }];
    assert_eq!(decode(&encode(&groups).unwrap()).unwrap()[0].name, "Orbit");
    groups[0].graph["Links"][0]["FromNodeId"] = json!(999);
    assert!(decode(&encode(&groups).unwrap()).is_err());
}
