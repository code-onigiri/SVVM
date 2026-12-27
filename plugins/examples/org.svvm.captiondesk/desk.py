#!/usr/bin/env -S python3 -I
"""Terminal frontend. stdin/stdout belong exclusively to the SVVM MCP session."""
import json
import sys


def request(method, params):
    msg = {"jsonrpc": "2.0", "method": method, "params": params}
    if not method.startswith("notifications/"):
        msg["id"] = 1
    print(json.dumps(msg), flush=True)
    if "id" not in msg:
        return
    reply = json.loads(input())
    if "error" in reply:
        raise ValueError(reply["error"]["message"])
    result = reply["result"]
    if result.get("isError"):
        raise ValueError(result["content"][0]["text"])
    return result.get("structuredContent")


def call(name, **args):
    return request("tools/call", {"name": name, "arguments": args})


def display(value):
    return "".join(c if c.isprintable() else " " for c in str(value))


def main():
    request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                           "clientInfo": {"name": "captiondesk", "version": "1"}})
    request("notifications/initialized", {})
    project = sys.argv[1]
    with open("/dev/tty", encoding="utf-8") as keyboard:
        def prompt(text):
            print(text, file=sys.stderr, end="", flush=True)
            return keyboard.readline().rstrip("\n")

        while True:
            scenes = call("svvm_inspect", project=project)["scenes"]
            captions = [(scene, clip) for scene in scenes for track in scene["tracks"]
                        for clip in track["clips"] if clip["kind"] == "text"]
            print("実況字幕デスク —", display(project), file=sys.stderr)
            for i, (scene, clip) in enumerate(captions, 1):
                print(f"{i}. {display(scene['title'])} [{clip['frame']}f] {display(clip['name'])}", file=sys.stderr)
            if not captions:
                print("字幕がありません。", file=sys.stderr)
                return
            choice = prompt("字幕番号（空欄で終了）: ")
            if not choice:
                return
            try:
                index = int(choice)
                if not 1 <= index <= len(captions):
                    raise ValueError("番号が範囲外です。")
                scene, clip = captions[index - 1]
                text = prompt("新しい字幕（空欄で取消）: ")
                if not text:
                    continue
                output = prompt("新規保存名 (.json): ")
                if not output:
                    continue
                call("svvm_set_text", project=project, output=output, scene=scene["scene"],
                     clip_id=clip["clip_id"], text=text)
                project = output
            except ValueError as error:
                print(display(error), file=sys.stderr)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(display(error))
    except KeyboardInterrupt:
        pass
