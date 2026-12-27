#!/usr/bin/env python3
"""Build deterministic .svvmp archives and matching legacy and extended catalogs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parent
EXAMPLES = ROOT / "examples"
DIST = ROOT / "dist"
CATALOG = ROOT / "catalog.json"
DEFAULT_BASE = "https://raw.githubusercontent.com/code-onigiri/SVVM/main/plugins/dist"


def archive(example, target, manifest):
    plugin_id = manifest["plugin"]["id"]
    entries = [(Path("plugin.toml"), example / "plugin.toml")]
    entries += [(path.relative_to(example), path) for path in example.rglob("*")
                if path.is_file() and path.name != "plugin.toml"]
    if any(path.is_symlink() for _, path in entries):
        raise ValueError(f"{plugin_id}: symlinks are not supported")
    names = [str(name) for name, _ in entries]
    if len(names) > 1024 or len(names) != len(set(names)):
        raise ValueError(f"{plugin_id}: invalid archive entries")
    for command in manifest.get("commands", []):
        entry = command["entry"]
        if Path(entry).is_absolute() or ".." in Path(entry).parts or entry not in names:
            raise ValueError(f"{plugin_id}: missing or unsafe entry {entry!r}")
    target.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(target, "w", compression=ZIP_DEFLATED, compresslevel=9) as bundle:
        for name, path in sorted(entries, key=lambda pair: str(pair[0])):
            data = path.read_bytes()
            if len(data) > 32 * 1024 * 1024:
                raise ValueError(f"{plugin_id}: {name} exceeds 32 MiB")
            mode = stat.S_IFREG | (0o755 if os.access(path, os.X_OK) else 0o644)
            item = ZipInfo(str(name), date_time=(1980, 1, 1, 0, 0, 0))
            item.compress_type = ZIP_DEFLATED
            item.external_attr = mode << 16
            bundle.writestr(item, data, compress_type=ZIP_DEFLATED, compresslevel=9)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base-url", default=DEFAULT_BASE,
                        help="raw URL prefix used by catalog entries")
    parser.add_argument("--native", type=Path, help="package the native commentary library without publishing it to the portable catalog")
    parser.add_argument("--frontend", type=Path, help="write a standalone caption desk .svvmp package")
    parser.add_argument("--studio3d", type=Path, help="package the optional Blender 3D studio")
    args = parser.parse_args()
    if args.studio3d:
        from tempfile import TemporaryDirectory
        source = EXAMPLES / "org.svvm.studio3d"
        # The host runs the approved frontend from an isolated, single-file copy.
        script = "#!/usr/bin/env -S python3 -I\n" + "\n\n".join(
            (source / f"{module}.py").read_text(encoding="utf-8")
            for module in ("items", "lighting", "effects", "rig", "depth", "iy_curve", "iyahon",
                           "iy_mesh", "iy_models", "iy_world", "iy_effects", "iy_rig",
                           "iy_material", "iy_geometry", "iy_bind", "studio")
        )
        with TemporaryDirectory() as tmp:
            example = Path(tmp)
            manifest = (source / "plugin.toml").read_bytes()
            (example / "plugin.toml").write_bytes(manifest)
            for shader in source.glob("*.wgsl"):
                (example / shader.name).write_bytes(shader.read_bytes())
            for name in ("studio.py", "render.py"):
                (example / name).write_text(script, encoding="utf-8")
                (example / name).chmod(0o755)
            archive(example, args.studio3d, tomllib.loads(manifest.decode()))
        return
    if args.frontend:
        example = EXAMPLES / "org.svvm.captiondesk"
        archive(example, args.frontend, tomllib.loads((example / "plugin.toml").read_text(encoding="utf-8")))
        return
    if args.native:
        from tempfile import TemporaryDirectory
        library = args.native
        if library.name not in ("libsvvm_native_commentary.so", "libsvvm_native_commentary.dylib", "svvm_native_commentary.dll") or library.is_symlink():
            parser.error("expected a native commentary library for the target OS")
        with TemporaryDirectory() as tmp:
            example = Path(tmp)
            text = (EXAMPLES / "org.svvm.nativecommentary/plugin.toml").read_text(encoding="utf-8")
            text = text.replace("libsvvm_native_commentary.so", library.name)
            (example / "plugin.toml").write_text(text, encoding="utf-8")
            (example / library.name).write_bytes(library.read_bytes())
            target = library.with_name("org.svvm.nativecommentary.svvmp")
            archive(example, target, tomllib.loads(text))
            print(target)
        return
    catalog = []
    extended = []
    for example in sorted(EXAMPLES.iterdir()):
        if not example.is_dir() or not (example / "plugin.toml").is_file():
            continue
        manifest = tomllib.loads((example / "plugin.toml").read_text(encoding="utf-8"))
        info = manifest["plugin"]
        if "frontend" in info or any(cmd["kind"] == "native" for cmd in manifest.get("commands", [])):
            continue
        package = DIST / f"{info['id']}.svvmp"
        archive(example, package, manifest)
        digest = hashlib.sha256(package.read_bytes()).hexdigest()
        entry = {
            "id": info["id"], "name": info["name"], "version": info["version"],
            "description": info.get("description", ""),
            "url": f"{args.base_url.rstrip('/')}/{package.name}", "sha256": digest,
        }
        # Released SVVM versions reject unknown fields in catalog.json.
        catalog.append(entry)
        kinds = {cmd["kind"] for cmd in manifest.get("commands", [])}
        extended.append({
            **entry,
            "author": info.get("author", ""),
            "api_version": info["api_version"],
            "platforms": info.get("platforms") or ["any"],
            "dependencies": info.get("dependencies", []),
            "runtimes": sorted({kind if kind in ("wasm", "external") else
                                "wgsl" if kind in ("shader", "transition") else "lua"
                                for kind in kinds}),
        })
    for path, entries in [(CATALOG, catalog), (ROOT / "catalog-v2.json", extended)]:
        path.write_text(json.dumps(entries, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
