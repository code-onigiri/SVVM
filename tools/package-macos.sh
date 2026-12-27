#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:?expected release version}
binary=target/release/svvm
lipo "$binary" -verify_arch arm64
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root="$work/disk"
app="$root/SVVM.app"
contents="$app/Contents"
resources="$contents/Resources"
icons="$work/SVVM.iconset"
mkdir -p "$contents/MacOS" "$resources/licenses" "$icons" dist
install -m 755 "$binary" "$contents/MacOS/svvm"
cp -R target/release/svvm-plugins "$resources/"
cp LICENSE DynamicAero2_for_GPUI/upstream/LICENSE.* DynamicAero2_for_GPUI/vendor/xattr/LICENSE-* "$resources/licenses/"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/svvm.png --out "$icons/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size*2))" "$((size*2))" assets/svvm.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$resources/SVVM.icns"
# Finder launches do not inherit the user's shell configuration.
python3 - "$contents/Info.plist" "$version" <<'PY'
import plistlib, sys
with open(sys.argv[1], 'wb') as out:
    plistlib.dump(dict(CFBundleName='SVVM', CFBundleExecutable='svvm', CFBundleIconFile='SVVM.icns',
                      CFBundleIdentifier='io.github.code-onigiri.svvm', CFBundlePackageType='APPL',
                      CFBundleVersion=sys.argv[2], CFBundleShortVersionString=sys.argv[2],
                      LSMinimumSystemVersion='15.0', NSHighResolutionCapable=True,
                      LSEnvironment={'PATH': '/opt/homebrew/opt/ffmpeg-full/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin'}), out)
PY
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
ln -s /Applications "$root/Applications"
dmg="dist/SVVM-$version-macos-arm64.dmg"
hdiutil create -volname SVVM -srcfolder "$root" -format UDZO -fs HFS+ "$dmg"
hdiutil verify "$dmg"
mount="$work/mounted"
hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$dmg"
trap 'hdiutil detach "$mount" && rm -rf "$work"' EXIT
app="$mount/SVVM.app"
codesign --verify --strict --verbose "$app"
PATH=$(plutil -extract LSEnvironment.PATH raw "$app/Contents/Info.plist")
export PATH
for tool in ffmpeg ffplay ffprobe fc-match; do command -v "$tool"; done
filters=$(ffmpeg -hide_banner -filters)
for filter in ass drawtext; do grep -qw "$filter" <<< "$filters"; done
"$app/Contents/MacOS/svvm" --export-mp4 "$RUNNER_TEMP/roundtrip.json" "$work/test.mp4" --frames 0 9 --encoder cpu
frames=$(ffprobe -v error -select_streams v:0 -count_frames -show_entries stream=nb_read_frames -of csv=p=0 "$work/test.mp4")
[[ $frames == 10 ]] || { echo "Expected 10 frames, got $frames" >&2; exit 1; }
echo "Mounted SVVM.app exported 10 frames"
