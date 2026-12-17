#!/usr/bin/env python3
"""Small reproducible Linux SVVM MP4 export benchmark; uses Python stdlib and FFmpeg."""
import argparse
import hashlib
import json
import math
import os
import pathlib
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib


def png(path, w, h, seed=0, alpha=False):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))
    color_type = 6 if alpha else 2
    rows = bytearray()
    for y in range(h):
        rows.append(0)
        for x in range(w):
            a = ((x // 32 + y // 32 + seed) % 4) * 64 + 63 if alpha else 255
            rows.extend(((x * 3 + seed * 53) % 256, (y * 4 + seed * 71) % 256,
                         ((x + y) * 2 + seed * 31) % 256))
            if alpha:
                rows.append(a)
    header = struct.pack(">2I5B", w, h, 8, color_type, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) +
                     chunk(b"IDAT", zlib.compress(rows, 2)) + chunk(b"IEND", b""))


def clip(i, start, duration, kind, source=None, name="", **fields):
    return {"id": i, "name": name or f"clip-{i}", "start_frame": start, "duration_frames": duration,
            "source": source, "kind": kind, "layer_item": None, "shape": None, **fields}


def track(i, kind, clips, name):
    return {"id": i, "name": name, "kind": kind, "visible": True, "muted": False, "clips": clips}


def project(tracks, width, height):
    return {"schema_version": 1, "title": "SVVM export benchmark", "width": width, "height": height,
            "frame_rate_num": 30, "frame_rate_den": 1, "tracks": tracks}


def write_project(folder, name, data):
    path = folder / f"{name}.json"
    path.write_text(json.dumps(data, separators=(",", ":")))
    return path


def make_cases(folder, ffmpeg):
    # Many changing titles, not repeated source images.
    labels = [clip(i + 1, i, 1, "text", name=f"Benchmark label {i:03}") for i in range(96)]
    cases = {"many-short-layers": {
        "project": write_project(folder, "many-short-layers", project([track(1, "text", labels, "labels")], 320, 180)),
        "frames": None, "expected_frames": 96, "width": 320, "height": 180, "audio": False}}

    # Three distinct 640x480 RGBA mouth poses fitted into 160x90.
    poses = []
    pose_paths = []
    for i in range(3):
        pose = folder / f"pose-{i}.png"
        png(pose, 640, 480, seed=i + 1, alpha=True)
        pose_paths.append(str(pose))
    for i in range(72):
        poses.append(clip(1000 + i, i, 1, "image", pose_paths[i % 3], f"pose-{i % 3}", scale=25.0))
    cases["repeated-poses"] = {
        "project": write_project(folder, "repeated-poses", project([track(1, "video", poses, "mouth poses")], 640, 360)),
        "frames": None, "expected_frames": 72, "width": 640, "height": 360, "audio": False}

    # Ten concurrent geometric layers, captions with different durations, and an animated shape.
    shapes = []
    for i in range(10):
        c = clip(2000 + i, 0, 90 - i * 5, "image", name=f"shape-{i}",
                 shape={"kind": "rectangle", "width": 50 + i * 8, "height": 35 + i * 4,
                        "round": 4, "color_argb": 0xff000000 | ((i * 0x253f71) & 0xffffff)},
                 position_x=(i - 5) * 35, position_y=(i % 3 - 1) * 28)
        shapes.append(c)
    title_style = {"font_size": 28, "fill": 0xffffff, "outline": 0x202040, "outline_width": 2,
                   "bold": True, "wrap_width": 560}
    titles = [clip(2100 + i, i * 12, 90 - i * 15, "text", name=f"Styled caption {i + 1}",
                   text_style=title_style, position_y=-110 + i * 40) for i in range(4)]
    foreground = clip(2200, 0, 90, "image", name="animated foreground",
                      shape={"kind": "ellipse", "width": 100, "height": 70, "round": 0,
                             "color_argb": 0xffff9040},
                      position_x_keyframes=[{"frame": 0, "value": -220}, {"frame": 89, "value": 220}])
    cases["static-heavy"] = {
        "project": write_project(folder, "static-heavy", project([
            track(1, "video", shapes, "static shapes"), track(2, "text", titles, "captions"),
            track(3, "video", [foreground], "foreground")], 640, 360)),
        "frames": None, "expected_frames": 90, "width": 640, "height": 360, "audio": False}

    # Full-size, off-center captions and a moving card with two alpha effects.
    labels = [clip(2300 + i, 0, 30, "text", name=f"字幕テスト / Label {i}",
                   text_style={**title_style, "alignment": "left" if i % 2 == 0 else "right"},
                   position_x=-610 if i % 2 == 0 else 610, position_y=y)
              for i, y in enumerate([-326, -326, 320, 320])]
    card = clip(2400, 0, 30, "video", str(folder / "card.mp4"), name="moving card",
                effects=[{"kind": "outline", "thickness": 2, "color_argb": 0xff80ff20,
                          "opacity": 55, "outline_only": False},
                         {"kind": "shadow", "color_argb": 0xaa000000, "x": -6, "y": 8, "opacity": 65, "blur": 4}])
    subprocess.run([ffmpeg, "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=1",
                    "-an", "-c:v", "mpeg4", "-q:v", "4", card["source"]], check=True)
    cases["caption-effects"] = {
        "project": write_project(folder, "caption-effects", project([
            track(1, "video", [card], "card"), track(2, "text", labels, "captions")], 1280, 720)),
        "frames": None, "expected_frames": 30, "width": 1280, "height": 720, "audio": False}

    # Reuse one tone for the short video and the longer windowed timeline.
    duration = 150
    video = folder / "source.mp4"
    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
                    "testsrc2=size=320x180:rate=30:duration=1", "-an", "-c:v", "mpeg4", "-q:v", "4",
                    "-y", str(video)], check=True)
    audio = folder / "tone.wav"
    rate, samples = 48000, duration * 48000 // 30
    with audio.open("wb") as f:
        f.write(b"RIFF" + struct.pack("<I", 36 + samples * 2) + b"WAVEfmt " +
                struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16) +
                b"data" + struct.pack("<I", samples * 2))
        for j in range(samples):
            f.write(struct.pack("<h", int(9000 * math.sin(2 * math.pi * 440 * j / rate))))
    cases["video-audio"] = {
        "project": write_project(folder, "video-audio", project([
            track(1, "video", [clip(3000, 0, 30, "video", str(video), "video")], "video"),
            track(2, "audio", [clip(3001, 0, 30, "audio", str(audio), "tone")], "audio")], 320, 180)),
        "frames": (5, 24), "expected_frames": 20, "width": 320, "height": 180, "audio": True}

    # More than 36 distinct planes; the first window ends during the tone.
    captions = [clip(5000 + i, 0, duration, "text", name=f"Static caption {i}",
                     text_style=title_style, position_x=(-470 if i == 0 else 470),
                     position_y=(-300 if i == 0 else 300)) for i in range(2)]
    overlays = [clip(5100 + i, i * 3, 3, "image", name=f"Changing overlay {i}",
                     shape={"kind": "rectangle", "width": 160 + i * 4, "height": 90,
                            "round": 8, "color_argb": 0xff000000 | ((i * 0x315f79) & 0xffffff)},
                     position_x=i * 16 - 400)
                for i in range(duration // 3)]
    cases["multi-window-720p"] = {
        "project": write_project(folder, "multi-window-720p", project([
            track(1, "text", captions, "static captions"),
            track(2, "video", overlays, "changing overlays"),
            track(3, "audio", [clip(5200, 0, duration, "audio", str(audio), "tone")], "audio")
        ], 1280, 720)),
        "frames": None, "expected_frames": duration, "width": 1280, "height": 720, "audio": True}

    cuts = [clip(4000 + i, i * 3, 3, "video", str(video), source_start_frame=(i * 7) % 27)
            for i in range(10)]
    cases["video-cuts"] = {
        "project": write_project(folder, "video-cuts", project([track(1, "video", cuts, "cuts")], 320, 180)),
        "frames": None, "expected_frames": 30, "width": 320, "height": 180, "audio": False}
    return cases


def tree_pids(root):
    # Linux exposes each process's children directly; no global /proc scan.
    found, pending = {root}, [root]
    while pending:
        pid = pending.pop()
        try:
            # SVVM spawns encoders on worker threads too. FFmpeg and ffprobe
            # are leaves: polling every scaler thread biases high-thread runs.
            if pid != root and pathlib.Path(f"/proc/{pid}/comm").read_text().strip() in ("ffmpeg", "ffprobe"):
                continue
            for task in pathlib.Path(f"/proc/{pid}/task").iterdir():
                for raw in (task / "children").read_text().split():
                    child = int(raw)
                    if child not in found:
                        found.add(child)
                        pending.append(child)
        except (OSError, ValueError):
            pass
    return found


def sample_tree(pid):
    rss = threads = 0
    for child in tree_pids(pid):
        try:
            values = {}
            for line in pathlib.Path(f"/proc/{child}/status").read_text().splitlines():
                key, sep, value = line.partition(":")
                if sep and key in ("VmRSS", "Threads"):
                    values[key] = value.strip()
            rss += int(values.get("VmRSS", "0 kB").split()[0]) * 1024
            threads += int(values.get("Threads", "0"))
        except (OSError, ValueError, IndexError):
            pass
    return rss, threads


def run_measured(command, profile=False):
    start = time.perf_counter()
    env = {**os.environ, "SVVM_EXPORT_PROFILE": "1" if profile else "0"}
    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        proc = subprocess.Popen(command, stdout=stdout, stderr=stderr, env=env)
        peak_rss = peak_threads = 0
        done = threading.Event()

        def sampler():
            nonlocal peak_rss, peak_threads
            while not done.is_set():
                rss, threads = sample_tree(proc.pid)
                peak_rss, peak_threads = max(peak_rss, rss), max(peak_threads, threads)
                done.wait(.01)

        sampling = threading.Thread(target=sampler)
        sampling.start()
        # wait4 returns the process and reaped descendant CPU usage without polling waitpid.
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = time.perf_counter() - start
        proc.returncode = os.waitstatus_to_exitcode(status)
        done.set()
        sampling.join()
        stdout.seek(max(0, os.fstat(stdout.fileno()).st_size - 4000))
        stderr.seek(0 if profile else max(0, os.fstat(stderr.fileno()).st_size - 4000))
        out, err = stdout.read().decode(errors="replace"), stderr.read().decode(errors="replace")
    if proc.returncode:
        raise RuntimeError(f"command failed ({proc.returncode}): {' '.join(command)}\n{err}")
    measured = {"seconds": elapsed, "cpu_seconds": usage.ru_utime + usage.ru_stime,
                "peak_rss_bytes": peak_rss, "peak_threads": peak_threads, "stdout": out, "stderr": err}
    if profile:
        measured["profile"] = []
        for line in err.splitlines():
            if line.startswith("SVVM_PROFILE "):
                try:
                    record = json.loads(line[len("SVVM_PROFILE "):])
                except json.JSONDecodeError as exc:
                    raise RuntimeError(f"invalid SVVM_PROFILE JSON: {exc}") from exc
                if not isinstance(record, dict):
                    raise RuntimeError(f"invalid SVVM_PROFILE record: {record!r}")
                measured["profile"].append(record)
        if not measured["profile"]:
            raise RuntimeError("no SVVM_PROFILE timings; use a profiling-capable binary")
    return measured


def probe(ffprobe, path):
    p = subprocess.run([ffprobe, "-v", "error", "-count_frames", "-show_entries",
                        "stream=codec_type,nb_read_frames,width,height,sample_aspect_ratio,avg_frame_rate,sample_rate,channels",
                        "-of", "json", str(path)],
                       check=True, capture_output=True, text=True)
    streams = json.loads(p.stdout)["streams"]
    video = [s for s in streams if s["codec_type"] == "video"]
    frames = sum(int(s.get("nb_read_frames", 0)) for s in video)
    if frames <= 0:
        raise RuntimeError(f"{path}: ffprobe found no decoded video frames")
    return {"streams": streams, "video_frames": frames, "width": video[0]["width"], "height": video[0]["height"]}


def decoded_hash(ffmpeg, path, stream):
    p = subprocess.run([ffmpeg, "-v", "error", "-i", str(path), "-map", f"0:{stream}", "-f", "framemd5", "-"],
                       check=True, capture_output=True, text=True)
    data = "\n".join(line for line in p.stdout.splitlines() if line and not line.startswith("#"))
    return hashlib.sha256(data.encode()).hexdigest()


def compare(ffmpeg, a, b, has_audio):
    p = subprocess.run([ffmpeg, "-hide_banner", "-i", str(a), "-i", str(b), "-lavfi",
                        "[0:v:0][1:v:0]psnr", "-f", "null", "-"], capture_output=True, text=True)
    if p.returncode:
        raise RuntimeError(f"PSNR comparison failed:\n{p.stderr[-2000:]}")
    psnr = None
    if "average:" in p.stderr:
        try:
            psnr = float(p.stderr.rsplit("average:", 1)[1].split()[0])
            if math.isinf(psnr):
                psnr = "inf"
        except ValueError:
            pass
    result = {"psnr_db": psnr, "exact_decoded_hash_equal": decoded_hash(ffmpeg, a, "v:0") == decoded_hash(ffmpeg, b, "v:0")}
    if has_audio:
        result["audio_decoded_hash_equal"] = decoded_hash(ffmpeg, a, "a:0") == decoded_hash(ffmpeg, b, "a:0")
    return result


def expected_project_frames(data, frame_range):
    if frame_range:
        return frame_range[1] - frame_range[0] + 1
    return max((int(c["start_frame"]) + int(c["duration_frames"])
                for t in data["tracks"] for c in t["clips"]), default=1)


def main():
    target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary", default=str(target / "debug/svvm"), help="SVVM executable (default: $CARGO_TARGET_DIR/debug/svvm)")
    ap.add_argument("--baseline", help="optional comparison executable; runner order alternates per repetition")
    ap.add_argument("--project", help="also benchmark this project")
    ap.add_argument("--frames", nargs=2, type=int, metavar=("START", "LAST"), help="inclusive range for --project")
    ap.add_argument("--case", action="append", choices=("many-short-layers", "repeated-poses", "static-heavy", "caption-effects", "video-audio", "video-cuts", "multi-window-720p", "user-project"), help="case to run; repeat to select several")
    ap.add_argument("--profile", action="store_true", help="collect SVVM_PROFILE export timings (binary only; adds profiling overhead)")
    ap.add_argument("--repeat", type=int, default=3, help="measured runs per case; reports the median")
    ap.add_argument("--require-equal", action="store_true", help="fail on any decoded video or audio difference")
    ap.add_argument("--warmup", type=int, default=0)
    ap.add_argument("--json", dest="json_path", help="write JSON report to this path")
    args = ap.parse_args()
    binary = shutil.which(args.binary) if os.sep not in args.binary else args.binary
    baseline = shutil.which(args.baseline) if args.baseline and os.sep not in args.baseline else args.baseline
    for label, path in (("binary", binary), ("baseline", baseline)):
        if (label == "binary" or args.baseline) and (not path or not pathlib.Path(path).is_file()):
            ap.error(f"{label} executable not found: {path}")
    if args.repeat < 1 or args.warmup < 0 or (args.frames and args.frames[0] > args.frames[1]):
        ap.error("repeat must be >= 1, warmup >= 0, and frame range ordered")
    if args.require_equal and not args.baseline:
        ap.error("--require-equal requires --baseline")
    if args.frames and not args.project:
        ap.error("--frames requires --project")
    if args.project and not pathlib.Path(args.project).is_file():
        ap.error(f"project not found: {args.project}")
    if args.case and "user-project" in args.case and not args.project:
        ap.error("--case user-project requires --project")
    ffmpeg, ffprobe = shutil.which("ffmpeg"), shutil.which("ffprobe")
    if not ffmpeg or not ffprobe:
        ap.error("ffmpeg and ffprobe must be available on PATH (e.g. nix develop)")
    runners = [("binary", binary)] + ([('baseline', baseline)] if baseline else [])
    results = []
    ffmpeg_version = subprocess.run([ffmpeg, "-version"], capture_output=True, text=True, check=True).stdout.splitlines()[0]
    with tempfile.TemporaryDirectory(prefix="svvm-bench-") as tmp:
        folder = pathlib.Path(tmp)
        cases = make_cases(folder, ffmpeg)
        if args.project:
            path = pathlib.Path(args.project).resolve()
            scene = json.loads(path.read_text())
            cases["user-project"] = {"project": path, "frames": tuple(args.frames) if args.frames else None,
                                     "expected_frames": expected_project_frames(scene, args.frames),
                                     "width": (scene["width"] + 1) // 2 * 2, "height": (scene["height"] + 1) // 2 * 2,
                                     "audio": None}
        selected = args.case or list(cases)
        for case in selected:
            spec = cases[case]
            path = spec["project"]
            frame_range = spec["frames"]
            outputs = {}
            for warm in range(args.warmup):
                order = runners if warm % 2 == 0 else runners[::-1]
                for key, exe in order:
                    out = folder / f"warm-{case}-{key}-{warm}.mp4"
                    cmd = [exe, "--export-mp4", str(path), str(out)]
                    if frame_range:
                        cmd += ["--frames", *map(str, frame_range)]
                    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                    out.unlink(missing_ok=True)
            for rep in range(args.repeat):
                order = runners if rep % 2 == 0 else runners[::-1]
                for key, exe in order:
                    out = folder / f"{case}-{key}-{rep}.mp4"
                    cmd = [exe, "--export-mp4", str(path), str(out)]
                    if frame_range:
                        cmd += ["--frames", *map(str, frame_range)]
                    measured = run_measured(cmd, profile=args.profile and key == "binary")
                    check = probe(ffprobe, out)
                    for field in ("video_frames", "width", "height"):
                        expected = spec["expected_frames"] if field == "video_frames" else spec[field]
                        if expected is not None and check[field] != expected:
                            raise RuntimeError(f"{case}/{key}: expected {field}={expected}, got {check[field]}")
                    has_audio = any(s["codec_type"] == "audio" for s in check["streams"])
                    if spec["audio"] is not None and has_audio != spec["audio"]:
                        raise RuntimeError(f"{case}/{key}: unexpected audio stream presence")
                    measured.update({"case": case, "runner": key, "repeat": rep, "project": str(path),
                                     "frames_range": frame_range, "expected_frames": spec["expected_frames"], **check})
                    measured["frames_per_second"] = check["video_frames"] / measured["seconds"]
                    outputs[key] = (out, measured)
                    results.append(measured)
                if baseline:
                    a, ma = outputs["binary"]
                    b, mb = outputs["baseline"]
                    audio_a = any(s["codec_type"] == "audio" for s in ma["streams"])
                    audio_b = any(s["codec_type"] == "audio" for s in mb["streams"])
                    if audio_a != audio_b:
                        raise RuntimeError(f"{case}: A/B exports differ in audio stream presence")
                    if ma["streams"] != mb["streams"]:
                        raise RuntimeError(f"{case}: A/B stream parameters differ: {ma['streams']} vs {mb['streams']}")
                    comparison = compare(ffmpeg, a, b, audio_a)
                    ma["comparison"] = mb["comparison"] = comparison
                    a.unlink(missing_ok=True)
                    b.unlink(missing_ok=True)
                else:
                    outputs["binary"][0].unlink(missing_ok=True)
        summary = {"binary": binary, "baseline": baseline, "repeat": args.repeat, "warmup": args.warmup,
                   "ffmpeg_version": ffmpeg_version, "results": [
                       {k: v for k, v in row.items() if k not in ("stdout", "stderr")} for row in results]}
        print("SVVM export benchmark: median wall/CPU, peak sampled tree RSS and threads")
        for case in selected:
            for key, _ in runners:
                sample = [r for r in results if r["case"] == case and r["runner"] == key]
                elapsed = statistics.median(r["seconds"] for r in sample)
                print(f"{case:24} {key:8} {elapsed:7.3f}s  "
                      f"{sample[-1]['video_frames'] / elapsed:7.1f} fps  "
                      f"CPU {statistics.median(r['cpu_seconds'] for r in sample):.2f}s  "
                      f"RSS {max(r['peak_rss_bytes'] for r in sample) / 1048576:.1f} MiB  threads {max(r['peak_threads'] for r in sample)}")
            if baseline:
                checks = [r["comparison"] for r in results if r["case"] == case and r["runner"] == "binary"]
                print("  A/B decode:", checks[0] if all(c == checks[0] for c in checks) else checks)
            if args.profile:
                timings = {}
                for run in results:
                    if run["case"] != case or run["runner"] != "binary":
                        continue
                    run_timings = {}
                    for row in run.get("profile", []):
                        if isinstance(row, dict) and isinstance(row.get("stage"), str) and isinstance(row.get("seconds"), (int, float)):
                            run_timings[row["stage"]] = run_timings.get(row["stage"], 0) + row["seconds"]
                    for stage, seconds in run_timings.items():
                        timings.setdefault(stage, []).append(seconds)
                print("  profile (binary only; timings overlap and are not additive; profiling adds overhead):")
                for stage, seconds in sorted(timings.items()):
                    print(f"    {stage}: median {statistics.median(seconds):.6f}s across {len(seconds)} runs")
        encoded = json.dumps(summary, indent=2)
        if args.json_path:
            pathlib.Path(args.json_path).write_text(encoded + "\n")
        else:
            print("\nJSON:")
            print(encoded)
        if args.require_equal and any(not row["comparison"]["exact_decoded_hash_equal"] or
                                      not row["comparison"].get("audio_decoded_hash_equal", True) for row in results):
            raise RuntimeError("decoded A/B mismatch")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError, RuntimeError) as exc:
        print(f"bench_export.py: {exc}", file=sys.stderr)
        sys.exit(1)
