#!/usr/bin/env python3
"""Amplify a selected PCM 16-bit WAV clip using only Python's standard library."""
import json
import struct
import sys
import wave
from pathlib import Path


def main(data):
    if data["api_version"] != 1:
        raise ValueError("Unsupported SVVM plugin API")
    selected = data.get("selected_clip")
    if selected is None:
        raise ValueError("先にタイムライン上のWAVクリップを選択してください")
    source_clip = next((clip for track in data["timeline"]["tracks"]
                        for clip in track["clips"] if clip["id"] == selected), None)
    if source_clip is None or not source_clip.get("source"):
        raise ValueError("選択クリップに音声ファイルがありません")
    source = Path(source_clip["source"])
    if not source.is_absolute():
        source = Path(data["output_dir"]).parent / source
    with wave.open(str(source), "rb") as wav:
        if wav.getcomptype() != "NONE" or wav.getsampwidth() != 2:
            raise ValueError("PCM 16-bit WAVのみ対応しています")
        params = wav.getparams()
    fps_num = data["timeline"]["frame_rate_num"]
    fps_den = data["timeline"]["frame_rate_den"]
    sample_start = round(source_clip["source_start_frame"] * params.framerate * fps_den / fps_num)
    sample_count = round(source_clip["duration_frames"] * params.framerate * fps_den / fps_num)
    gain = data["parameters"]["gain"]
    output_dir = Path(data["output_dir"])
    output_dir.mkdir(parents=True, exist_ok=True)
    output = output_dir / f"gain-{selected}.wav"
    with wave.open(str(source), "rb") as wav, wave.open(str(output), "wb") as result:
        result.setparams(params)
        wav.setpos(sample_start)
        remaining = sample_count
        while remaining:
            raw = wav.readframes(min(32768, remaining))
            if not raw:
                raise ValueError("選択範囲がWAVの長さを超えています")
            samples = struct.unpack("<" + "h" * (len(raw) // 2), raw)
            adjusted = (max(-32768, min(32767, round(sample * gain))) for sample in samples)
            result.writeframesraw(struct.pack("<" + "h" * len(samples), *adjusted))
            remaining -= len(samples) // params.nchannels
    track_id = data["next_track_id"]
    return {"steps": [
        {"name": "svvm_add_track", "arguments": {"name": "WAV加工"}},
        {"name": "svvm_add_media", "arguments": {
            "source": str(output), "media_kind": "audio", "track_id": track_id,
            "frame": source_clip["start_frame"], "duration": source_clip["duration_frames"]}},
    ]}


if __name__ == "__main__":
    try:
        print(json.dumps(main(json.load(sys.stdin)), ensure_ascii=False))
    except (OSError, ValueError, wave.Error) as error:
        print(str(error), file=sys.stderr)
        raise SystemExit(1)
