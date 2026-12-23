#!/usr/bin/env python3
"""Record/compare small SVVM CLI regression fixtures and preview benchmark JSON."""
import argparse
import hashlib
import json
import pathlib
import resource
import struct
import subprocess
import sys
import tempfile
import wave


def run(command):
    result = subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True)
    return result.stdout.strip()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def generate(folder):
    folder.mkdir(parents=True, exist_ok=True)
    audio = folder / "tone.wav"
    with wave.open(str(audio), "wb") as wav:
        wav.setparams((1, 2, 48000, 48000, "NONE", "not compressed"))
        wav.writeframes(b"".join(struct.pack("<h", int(12000 * ((i % 100) / 50 - 1))) for i in range(48000)))
    def clip(ident, kind, **fields):
        return {"id": ident, "name": f"fixture-{ident}", "start_frame": 0, "duration_frames": 30,
                "source": None, "kind": kind, "layer_item": None, "shape": None, **fields}
    def save(name, clips):
        kind = "audio" if name == "audio" else "text" if name == "caption" else "video"
        tracks = [{"id": c["id"], "name": "fixture", "kind": kind, "visible": True, "muted": False, "clips": [c]} for c in clips]
        data = {"schema_version": 1, "title": name, "width": 64, "height": 64,
                "frame_rate_num": 30, "frame_rate_den": 1, "tracks": tracks}
        (folder / f"{name}.json").write_text(json.dumps(data, separators=(",", ":")))
    save("caption", [clip(1, "text", name="字")])
    base = clip(1, "image", shape={"kind": "rectangle", "width": 48, "height": 48, "round": 0, "color_argb": 0xffff0000})
    circle = {"kind": "ellipse", "width": 24, "height": 24, "round": 0, "color_argb": 0xff0000ff}
    save("blend", [base, clip(2, "image", shape=circle, blend="Screen")])
    save("mask", [base, clip(2, "image", layer_item={"type": "effect", "mask": circle, "invert": False, "blur": 0},
                             effects=[{"kind": "grayscale"}])])
    save("audio", [clip(1, "audio", source=str(audio.resolve()), start_frame=5, duration_frames=25)])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("record", "compare"))
    parser.add_argument("fixtures", type=pathlib.Path, help="fixture directory (caption/blend/mask/audio JSON)")
    parser.add_argument("baseline", type=pathlib.Path, help="JSON snapshot to write/read")
    parser.add_argument("--svvm", default="target/release/svvm", help="built SVVM executable")
    parser.add_argument("--generate", action="store_true", help="generate small self-contained fixtures first")
    args = parser.parse_args()
    if args.generate:
        generate(args.fixtures)
    actual = {"fixtures": {}}
    with tempfile.TemporaryDirectory(prefix="svvm-regression-") as temporary:
        out = pathlib.Path(temporary)
        for name in ("caption", "blend", "mask", "audio"):
            project = args.fixtures / f"{name}.json"
            if not project.is_file():
                raise SystemExit(f"missing fixture: {project}")
            preview = out / f"{name}.png"
            run([args.svvm, "--preview-frame", str(project), str(preview), "0", "0"])
            entry = {"preview_sha256": digest(preview)}
            if name == "audio":
                wav_path = out / "audio.wav"
                run([args.svvm, "--export-wav", str(project), str(wav_path), "0", "--frames", "0", "29"])
                with wave.open(str(wav_path), "rb") as audio:
                    entry["audio"] = {"rate": audio.getframerate(), "channels": audio.getnchannels(),
                                      "frames": audio.getnframes(), "pcm_sha256": hashlib.sha256(audio.readframes(audio.getnframes())).hexdigest()}
            actual["fixtures"][name] = entry
        actual["preview_benchmark"] = json.loads(run([args.svvm, "--bench-preview", str(args.fixtures / "caption.json"), "2"]))
        rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        actual["harness_peak_rss_kib"] = rss // 1024 if sys.platform == "darwin" else rss
    benchmark = actual["preview_benchmark"]
    required = {"clips", "frames", "samples", "playback_render_fps", "seek_median_ms", "repeat_seek_median_ms", "edit_undo_median_ms", "svvm_peak_rss_kib"}
    if not required <= benchmark.keys():
        raise SystemExit(f"invalid --bench-preview JSON; missing {sorted(required - benchmark.keys())}")
    if args.mode == "record":
        args.baseline.write_text(json.dumps(actual, indent=2, sort_keys=True) + "\n")
        print(f"recorded {args.baseline}")
    else:
        baseline = json.loads(args.baseline.read_text())
        if actual["fixtures"] != baseline.get("fixtures"):
            raise SystemExit("regression mismatch: fixture output differs")
        print("functional fixtures match")
        previous = baseline["preview_benchmark"]
        for key in ("load_ms", "seek_median_ms", "repeat_seek_median_ms", "edit_undo_median_ms", "playback_render_fps", "svvm_peak_rss_kib"):
            if previous.get(key) and benchmark.get(key) is not None:
                delta = 100 * (benchmark[key] / previous[key] - 1)
                print(f"{key}: {previous[key]:.4g} -> {benchmark[key]:.4g} ({delta:+.1f}%)")
        print(json.dumps(benchmark, indent=2, sort_keys=True))
        print(f"harness_peak_rss_kib: {actual['harness_peak_rss_kib']}")


if __name__ == "__main__":
    main()
