use serde::Deserialize;
use std::{collections::BTreeSet, env, fmt::Write, fs, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Provider {
    group: String,
    order: u32,
    label: String,
    status: String,
    preview: Option<String>,
    editor: Option<String>,
    mcp_mode: Option<String>,
    #[serde(default)]
    requires: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    cli: Vec<String>,
    #[serde(default)]
    mcp: Vec<String>,
    #[serde(default)]
    editors: Vec<Command>,
    #[serde(default)]
    connections: Vec<Command>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    order: u32,
    label: String,
    run: String,
}

fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn label(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && !s.contains(char::is_control)
}

fn profiles(assets: &Path) -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=plugins/profiles");
    let dir = assets.join("profiles");
    fs::create_dir_all(&dir)?;
    for entry in fs::read_dir("plugins/profiles")? {
        let path = entry?.path();
        if path.ends_with("native.toml") || path.extension().is_none_or(|ext| ext != "toml") { continue; }
        assert!(path.symlink_metadata()?.is_file(), "expected file {path:?}");
        fs::copy(&path, dir.join(path.file_name().unwrap()))?;
    }
    Ok(())
}

// Standard kernels depend only on std and use an explicit C ABI, never host Rust layouts.
fn kernel(id: &str, path: &Path, out: &Path, assets: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let binary = out.join(format!("{id}.kernel"));
    let status = std::process::Command::new(env::var_os("RUSTC").unwrap())
        .args(["--crate-type=cdylib", "--edition=2024", "-Copt-level=3", "-Cpanic=abort", "-Cstrip=debuginfo"])
        .arg("--target").arg(env::var_os("TARGET").unwrap())
        .arg("--crate-name").arg(format!("svvm_{id}"))
        .arg(path).arg("-o").arg(&binary).status()?;
    assert!(status.success(), "failed to build {id} kernel");
    let bytes = fs::read(binary)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    fs::write(assets.join(format!("{digest}.kernel")), bytes)?;
    Ok(digest)
}

fn main() -> std::io::Result<()> {
    // Only compiled source providers belong here, never runtime plugin search paths.
    println!("cargo:rerun-if-changed=plugins/native");
    let root = Path::new("plugins/native");
    assert!(root.symlink_metadata()?.is_dir(), "expected a real plugins/native directory");
    let mut providers = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        assert!(!kind.is_symlink(), "unexpected symlink: {:?}", entry.path());
        if !kind.is_dir() {
            continue;
        }
        let id = entry.file_name().into_string().expect("non-UTF-8 provider ID");
        assert!(identifier(&id), "invalid native provider ID {id:?}");
        for file in ["native.toml", "plugin.rs"] {
            let path = entry.path().join(file);
            assert!(path.symlink_metadata().is_ok_and(|m| m.is_file()), "expected file {path:?}");
        }
        let manifest = fs::read_to_string(entry.path().join("native.toml"))?;
        let provider: Provider = toml::from_str(&manifest)
            .unwrap_or_else(|e| panic!("{id}/native.toml: {e}"));
        assert!(label(&provider.group) && label(&provider.label) && label(&provider.status),
            "{id}/native.toml: invalid group, label or status");
        providers.push((id, provider));
    }
    providers.sort_unstable_by(|(a, p), (b, q)| (p.order, a).cmp(&(q.order, b)));

    let mut code = String::new();
    let mut groups: Vec<&str> = Vec::new();
    for (id, p) in &providers {
        writeln!(code, r#"include!(concat!(env!("CARGO_MANIFEST_DIR"), "/plugins/native/{id}/plugin.rs"));"#).unwrap();
        // Groups appear at their first provider's position.
        if !groups.contains(&p.group.as_str()) {
            groups.push(&p.group);
        }
    }
    code.push_str("const NATIVE_SETS: &[(&str, &[(&str, &str, &str)])] = &[\n");
    for group in groups {
        writeln!(code, "({group:?}, &[").unwrap();
        for (id, p) in &providers {
            if p.group == group {
                writeln!(code, "({id:?}, {:?}, {:?}),", p.label, p.status).unwrap();
            }
        }
        code.push_str("]),\n");
    }
    code.push_str("];\n");

    for (kind, prefix, separator) in [("CLI", "--", '-'), ("MCP", "svvm_", '_')] {
        let mut owners = std::collections::BTreeMap::new();
        for (id, provider) in &providers {
            let names = if kind == "CLI" { &provider.cli } else { &provider.mcp };
            for name in names {
                assert!(name.strip_prefix(prefix).is_some_and(|s| s.split(separator).all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                }) && s.starts_with(|c: char| c.is_ascii_lowercase())),
                    "{id}/native.toml: invalid {kind} command {name:?}");
                assert!(owners.insert(name, id).is_none(),
                    "{id}/native.toml: duplicate {kind} command {name:?}");
            }
        }
        writeln!(code, "const NATIVE_{kind}: &[(&str, &str)] = &[").unwrap();
        for (name, id) in owners {
            writeln!(code, "({name:?}, {id:?}),").unwrap();
        }
        code.push_str("];\n");
    }

    let mut requires = std::collections::BTreeMap::new();
    for (id, provider) in &providers {
        for (name, dependency) in &provider.requires {
            assert!(provider.cli.contains(name) || provider.mcp.contains(name), "{id} does not own {name}");
            assert!(id != dependency && providers.iter().any(|(other, _)| other == dependency),
                "{name} requires unknown or redundant provider {dependency}");
            requires.insert(name, dependency);
        }
    }
    writeln!(code, "const NATIVE_REQUIRES: &[(&str, &str)] = &{:?};", requires.into_iter().collect::<Vec<_>>()).unwrap();

    for menu in ["EDITORS", "CONNECTIONS"] {
        let mut commands = Vec::new();
        let mut labels = BTreeSet::new();
        for (id, p) in &providers {
            let entries = if menu == "EDITORS" { &p.editors } else { &p.connections };
            for command in entries {
                assert!(label(&command.label) && labels.insert(&command.label),
                    "{id}/native.toml: invalid or duplicate {menu} label {:?}", command.label);
                assert!(command.run.split("::").all(identifier),
                    "{id}/native.toml: invalid handler {:?}", command.run);
                commands.push((command.order, id, &command.label, &command.run));
            }
        }
        commands.sort_unstable();
        writeln!(code, "const NATIVE_{menu}: &[NativeEditor] = &[").unwrap();
        for (_, id, label, run) in commands {
            writeln!(code, "native_command!({id:?}, {label:?}, {run}),").unwrap();
        }
        code.push_str("];\n");
    }
    let out = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&out);
    // Cargo uses both build/<crate>-<hash>/out and build/<crate>/<hash>/out.
    let profile = out.ancestors().find(|dir| dir.ends_with("build"))
        .and_then(Path::parent).expect("Cargo build directory missing from OUT_DIR");
    let assets = profile.join("svvm-plugins");
    println!("cargo:rustc-env=SVVM_TEST_ASSETS={}", assets.display());
    profiles(&assets)?;
    let mut kernels = String::from("&[\n");
    for (id, _) in &providers {
        let path = root.join(id).join("kernel.rs");
        if path.try_exists()? {
            assert!(path.symlink_metadata()?.is_file());
            let digest = kernel(id, &path, out, &assets)?;
            writeln!(kernels, "({id:?}, {digest:?}),").unwrap();
        }
    }
    fs::write(out.join("kernels.rs"), kernels + "]")?;
    let mut editors = providers.iter().filter_map(|(_, p)| p.editor.as_deref());
    let editor = editors.next().expect("missing editor provider");
    assert!(editor.split("::").all(identifier) && editors.next().is_none(), "expected one editor entry point");
    writeln!(code, "const NATIVE_EDITOR: fn(Option<std::path::PathBuf>, bool) = {editor};").unwrap();
    let count = providers.iter().filter(|(_, p)| p.preview.is_some()).count();
    let mut previews = format!("static NATIVE_PREVIEWS: [svvm_core::render::Provider; {count}] = [\n");
    let mut cli = String::new();
    let mut cli_table = String::from("const NATIVE_CLI_HANDLERS: &[(&str, fn(&[OsString]) -> Result<(), String>)] = &[\n");
    let mut mcp = String::new();
    let mut mcp_table = String::from("const NATIVE_MCP_HANDLERS: &[(fn(&mut Vec<Value>), Handler, Mode)] = &[\n");
    for (id, provider) in &providers {
        if let Some(render) = &provider.preview {
            assert!(render.split("::").all(identifier), "invalid preview handler: {render}");
            writeln!(previews, "svvm_core::render::Provider::new({id:?}, {render}),").unwrap();
        }
        for (file, modules) in [("cli", &mut cli), ("mcp", &mut mcp)] {
            let path = root.join(id).join(format!("{file}.rs"));
            if !path.try_exists()? { continue; }
            assert!(path.symlink_metadata()?.is_file(), "expected regular file {path:?}");
            writeln!(modules, r#"mod native_{id} {{ include!(concat!(env!("CARGO_MANIFEST_DIR"), "/plugins/native/{id}/{file}.rs")); }}"#).unwrap();
            if file == "cli" {
                assert!(!provider.cli.is_empty(), "{id} has no declared CLI commands");
                writeln!(cli_table, "({id:?}, native_{id}::run),").unwrap();
            } else {
                let mode = provider.mcp_mode.as_deref().unwrap_or("Edit");
                assert!(matches!(mode, "Edit" | "Generate" | "Export" | "Read"), "invalid MCP mode: {mode}");
                writeln!(mcp_table, "(native_{id}::register, native_{id}::call, Mode::{mode}),").unwrap();
            }
        }
    }
    code.push_str(&previews);
    code.push_str("];\n");
    fs::write(out.join("cli.rs"), cli + &cli_table + "];\n")?;
    fs::write(out.join("mcp.rs"), mcp + &mcp_table + "];\n")?;
    // Optional frontends also ship in dist, but only catalog entries install offline.
    #[derive(Deserialize)]
    struct CatalogItem { id: String }
    println!("cargo:rerun-if-changed=plugins/catalog.json");
    let catalog: Vec<CatalogItem> = serde_json::from_slice(&fs::read("plugins/catalog.json")?)?;
    let mut offline = String::from("&[\n");
    for entry in catalog {
        let package = Path::new("plugins/dist").join(format!("{}.svvmp", entry.id));
        assert_eq!(package.parent(), Some(Path::new("plugins/dist")));
        assert!(package.symlink_metadata()?.is_file());
        writeln!(offline, "include_bytes!({:?}),", package.canonicalize()?).unwrap();
    }
    fs::write(out.join("dist.rs"), offline + "]")?;
    {
        let path = Path::new("plugins/bundled");
        println!("cargo:rerun-if-changed={}", path.display());
        let mut names = fs::read_dir(path)?.map(|e| e.map(|e| e.path())).collect::<Result<Vec<_>, _>>()?;
        names.sort();
        let mut items = String::from("&[\n");
        for path in names {
            let kind = path.symlink_metadata()?.file_type();
            if kind.is_dir() {
                let manifest = path.join("plugin.toml");
                let lua = path.join("main.lua");
                assert!(manifest.symlink_metadata()?.is_file() && lua.symlink_metadata()?.is_file());
                use sha2::{Digest, Sha256};
                let source = fs::read(lua)?;
                let digest = format!("{:x}", Sha256::digest(&source));
                fs::write(assets.join(format!("{digest}.lua")), source)?;
                writeln!(items, "(include_str!({:?}), {digest:?}),", manifest.canonicalize()?).unwrap();
            }
        }
        fs::write(out.join("bundled.rs"), items + "]")?;
    }
    fs::write(out.join("native.rs"), code)
}
