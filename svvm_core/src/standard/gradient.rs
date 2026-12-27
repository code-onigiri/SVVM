use serde_json::{Value, json};

pub fn parse_argb(color: &Value) -> Option<u32> {
    if let Some(text) = color.as_str() {
        return parse_argb_hex(text);
    }
    let channel = |field| u8::try_from(color.get(field)?.as_u64()?).ok();
    Some(u32::from_be_bytes([channel("A")?, channel("R")?, channel("G")?, channel("B")?]))
}

pub fn parse_argb_hex(text: &str) -> Option<u32> {
    let hex = text.strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let color = u32::from_str_radix(hex, 16).ok()?;
    Some(if hex.len() == 6 { 0xff00_0000 | color } else { color })
}

pub fn read_stops(value: &Value) -> Result<Vec<(f32, u32)>, String> {
    let array = value.as_array().filter(|a| (2..=128).contains(&a.len())).ok_or("Gradient requires 2–128 stops")?;
    let mut stops = Vec::with_capacity(array.len());
    for stop in array {
        let offset = stop["Offset"].as_f64().filter(|v| (0.0..=1.0).contains(v)).ok_or("Invalid gradient offset")?;
        let color = parse_argb(&stop["Color"]).ok_or("Invalid gradient color")?;
        stops.push((offset as f32, color));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(stops)
}

pub fn stop_array(stops: &[(f32, u32)]) -> Value {
    Value::Array(stops.iter().map(|(offset, color)| json!({"Offset":offset,"Color":format!("#{color:08X}")})).collect())
}

pub fn stop_text(stops: &[(f32, u32)]) -> String {
    if matches!(stops, [(0., _), (1., _)]) { String::new() } else { stop_array(stops).to_string() }
}

pub fn gradient_stops(text: &str, from: u32, to: u32) -> Result<Vec<(f32, u32)>, String> {
    if text.is_empty() {
        return Ok(vec![(0., from), (1., to)]);
    }
    let mut stops = read_stops(&serde_json::from_str(text).map_err(|e| format!("Gradient stops: {e}"))?)?;
    stops.first_mut().unwrap().1 = from;
    stops.last_mut().unwrap().1 = to;
    Ok(stops)
}

#[cfg(test)]
#[test]
fn gradient_stops_keep_offsets_alpha_and_hard_edges() {
    let stops = [(0.2, 0x80402010), (0.6, 0xff00ff00), (0.6, 0xff000000), (0.9, 0x000000ff)];
    let data = stop_text(&stops);
    assert_eq!(gradient_stops(&data, stops[0].1, stops[3].1).unwrap(), stops);
    assert!(read_stops(&json!([{"Offset":0.5,"Color":"#FFFFFF;bad"},{"Offset":1,"Color":"#FFFFFF"}])).is_err());
}
