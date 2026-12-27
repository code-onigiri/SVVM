use svvm_native_sdk::{Value, json};

svvm_native_sdk::export!(run);

fn run(input: Value) -> Result<Value, String> {
    if input["command"] != "subtitles" {
        return Err("不明なコマンドです。".into());
    }
    let track_id = input["next_track_id"].as_u64().ok_or("トラックIDがありません。")?;
    let params = &input["parameters"];
    let lines = params["lines"].as_str().ok_or("台本がありません。")?;
    let mut frame = params["frame"].as_u64().ok_or("開始フレームが不正です。")?;
    let duration = params["duration"]
        .as_u64()
        .filter(|&n| n > 0)
        .ok_or("表示時間が不正です。")?;
    let mut steps = vec![json!({"name": "svvm_add_track", "arguments": {"name": "実況字幕"}})];
    for text in lines.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if steps.len() == 100 {
            return Err("台本は空行を除いて99行以内にしてください。".into());
        }
        steps.push(json!({"name": "svvm_add_text", "arguments": {
            "track_id": track_id, "frame": frame, "duration": duration, "text": text
        }}));
        frame = frame.checked_add(duration).ok_or("終了フレームが大きすぎます。")?;
    }
    if steps.len() == 1 {
        return Err("字幕にする行がありません。".into());
    }
    let mut response = json!({});
    response["steps"] = Value::Array(steps);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_lines_do_not_consume_frames_or_edit_slots() {
        let request = |lines: &str| json!({
            "command": "subtitles", "next_track_id": 7,
            "parameters": {"lines": lines, "frame": 30, "duration": 60}
        });
        let response = run(request("実況：開始！\r\n  \n 解説：注目です。 ")).unwrap();
        assert_eq!(response["steps"][2]["arguments"], json!({
            "text": "解説：注目です。", "track_id": 7, "frame": 90, "duration": 60
        }));
        assert!(run(request(&"台詞\n\n".repeat(99))).is_ok());
        assert!(run(request(&"台詞\n".repeat(100))).is_err());
    }
}
