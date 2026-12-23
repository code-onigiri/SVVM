#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
for tool in cargo python3 ffmpeg ffprobe ffplay fc-match; do
    command -v "$tool" || { echo "Missing: $tool" >&2; exit 1; }
done
encoder=cpu
if [[ $(uname -s) == Darwin ]]; then
    xcrun -sdk macosx -find metal
    xcrun -sdk macosx -find metallib
    encoder=videotoolbox
fi
filters=$(ffmpeg -hide_banner -filters)
for filter in drawtext ass; do
    grep -qw "$filter" <<< "$filters" || { echo "Missing FFmpeg filter: $filter" >&2; exit 1; }
done
cargo build --locked -p svvm
cargo test --locked -p svvm --bin svvm -- hardware::tests encoder_option_tests renders_gpu_alpha_media typewriter_uses_rounded_frame_times
svvm=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])')/debug/svvm
d=$(mktemp -d "${TMPDIR:-/tmp}/svvm-check.XXXXXXXX")
trap 'rm -rf "$d"' EXIT
python3 bench_regression.py record "$d" "$d/base.json" --generate --svvm "$svvm"
python3 bench_regression.py compare "$d" "$d/base.json" --svvm "$svvm"
# Some hardware encoders reject the tiny 64x64 pixel-test fixture.
python3 - "$d/caption.json" > "$d/hd.json" <<'PY'
import json, sys
with open(sys.argv[1]) as src:
    project = json.load(src)
project.update(width=1280, height=720)
json.dump(project, sys.stdout)
PY
"$svvm" --export-mp4 "$d/hd.json" "$d/check.mp4" --frames 0 9 --encoder "$encoder"
frames=$(ffprobe -v error -select_streams v:0 -count_frames -show_entries stream=nb_read_frames -of csv=p=0 "$d/check.mp4")
[[ $frames == 10 ]] || { echo "Expected 10 frames, got $frames" >&2; exit 1; }
echo "$encoder: 10 frames OK"
