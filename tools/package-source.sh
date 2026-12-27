#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
export LC_ALL=C
shopt -s globstar failglob
files=(
    .gitignore .github/ISSUE_TEMPLATE/bug_report.yml .github/workflows/release.yml LICENSE README.md
    Cargo.toml Cargo.lock build.rs flake.nix flake.lock zundamon.py bench_export.py bench_regression.py tools/package-source.sh tools/check-desktop.sh
    tools/package-macos.sh tools/check-plan.py tools/check-editor.py tools/aviutl/frame.h tools/aviutl/filter_host.c tools/aviutl/test_filter.c
    assets/svvm.png screenshots/{timeline,captions,export,nodes}.png screenshots/demo.gif src/**/*.rs src/preview_position/catalog.json
    svvm_core/Cargo.toml svvm_core/src/**/*.rs
    plugins/{SDK.md,catalog.json,catalog-v2.json,package.py,dist/*.svvmp,examples/*/plugin.toml}
    plugins/sdk-native/{Cargo.toml,src/lib.rs} plugins/examples/org.svvm.nativecommentary/Cargo.toml
    plugins/native/composite/mesh3d/noise.wgsl
    plugins/renderer/Cargo.toml plugins/renderer/src/**/*.rs plugins/native/*/native.toml plugins/native/**/*.rs plugins/profiles/*.toml plugins/bundled/*/{plugin.toml,main.lua} src/presets.json
    plugins/examples/*/*.{py,lua,wgsl,wasm} plugins/examples/*/src/*.rs
    DynamicAero2_for_GPUI/{Cargo.toml,README.md,THIRD_PARTY_NOTICES.md,assets/themes.json,src/{lib,controls,text_input,theme}.rs}
    DynamicAero2_for_GPUI/upstream/{DynamicAero2.lock,LICENSE.DynamicAero2,LICENSE.GPUI}
    DynamicAero2_for_GPUI/vendor/xattr/{Cargo.toml,LICENSE-APACHE,LICENSE-MIT,src/**/*.rs}
)
for path in "${files[@]}"; do
    if [[ ! -f $path || $(realpath --relative-to=. -- "$path") != "$path" ]]; then
        echo "Missing file or symbolic link: $path" >&2
        exit 1
    fi
done
name="${1:-svvm-source}"
mkdir -p dist
archive=$(mktemp "dist/.${name}.XXXXXXXX")
trap 'rm -f -- "$archive"' EXIT
tar --no-recursion --owner=0 --group=0 --numeric-owner --mtime=@0 \
    --transform="s,^,${name}/," -cf - -- "${files[@]}" | gzip -n > "$archive"
mv -fT -- "$archive" "dist/${name}.tar.gz"
(cd dist && sha256sum "${name}.tar.gz" > "${name}.tar.gz.sha256")
