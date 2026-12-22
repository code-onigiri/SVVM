#!/usr/bin/env python3
"""SVVM voice-provider sample backed by the system espeak-ng executable."""
import json
import subprocess
import sys


def speakers():
    result = subprocess.run(["espeak-ng", "--voices"], check=True, text=True,
                           capture_output=True)
    items = []
    for line in result.stdout.splitlines()[1:]:
        fields = line.split()
        if len(fields) >= 5 and fields[0].isdigit():
            items.append({"name": fields[3], "voice": fields[4], "style": 0})
    return {"speakers": items}


def main(data):
    if data["api_version"] != 1 or data["command"] != "voice":
        raise ValueError("Unsupported SVVM plugin request")
    if data.get("action") == "speakers":
        return speakers()
    if data.get("action") != "synthesize":
        raise ValueError("Unknown voice action")
    subprocess.run(["espeak-ng", "-v", data["voice"], "-w", data["output"]],
                   input=data["text"], text=True, check=True)
    return {}


if __name__ == "__main__":
    try:
        print(json.dumps(main(json.load(sys.stdin)), ensure_ascii=False))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(str(error), file=sys.stderr)
        raise SystemExit(1)
