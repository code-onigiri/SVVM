#!/usr/bin/env python3
"""SVVM external-plugin example: stdin JSON in, stdout JSON out."""
import json
import sys


def main(data):
    if data["api_version"] != 1:
        raise ValueError("Unsupported SVVM plugin API")
    timeline = data["timeline"]
    tracks = timeline.get("tracks", [])
    command = data["command"]
    accepted = {"text", "mixed"} if command in {"title", "text"} else {"video", "mixed"}
    track = next((track for track in tracks if track["kind"] in accepted), None)
    track_id = track["id"] if track else data["next_track_id"]
    steps = []
    if track is None:
        steps.append({"name": "svvm_add_track", "arguments": {"name": "プラグイン"}})
    params = data["parameters"]
    frame = params["frame"]
    duration = params["duration"]
    if command in {"title", "text"}:
        steps.append({"name": "svvm_add_text", "arguments": {
            "track_id": track_id, "frame": frame, "duration": duration,
            "text": params["text"]}})
    elif command == "shape":
        steps.append({"name": "svvm_add_shape", "arguments": {
            "track_id": track_id, "frame": frame, "duration": duration,
            "settings": {"kind": "rectangle", "width": 240, "height": 120,
                         "color_argb": int(params["color"][1:], 16) | 0xff000000}}})
    else:
        raise ValueError("Unknown quickstart command")
    return {"steps": steps}


if __name__ == "__main__":
    try:
        print(json.dumps(main(json.load(sys.stdin)), ensure_ascii=False))
    except Exception as error:
        print(str(error), file=sys.stderr)
        raise SystemExit(1)
