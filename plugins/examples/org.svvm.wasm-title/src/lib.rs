use std::slice;

static mut INPUT: [u8; 65_536] = [0; 65_536];
static mut OUTPUT: [u8; 65_536] = [0; 65_536];

#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: i32) -> i32 {
    if !(0..=65_536).contains(&len) { return 0; }
    std::ptr::addr_of_mut!(INPUT) as *mut u8 as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn run(ptr: i32, len: i32) -> i64 {
    if ptr == 0 || len < 0 || len > 65_536 { return 0; }
    let input = unsafe { slice::from_raw_parts(ptr as *const u8, len as usize) };
    let text = string_field(input, b"\"text\":\"").unwrap_or("WASM plugin");
    let existing_track = first_track_id(input);
    let track_id = existing_track.or_else(|| number_field(input, b"\"next_track_id\":")).unwrap_or(1);
    let add_track = if existing_track.is_none() {
        r#"{{"name":"svvm_add_track","arguments":{{"name":"WASM字幕"}}}},"#
    } else {
        ""
    };
    let output = format!(
        r#"{{"steps":[{}{{"name":"svvm_add_text","arguments":{{"track_id":{},"frame":0,"duration":90,"text":"{}"}}}}]}}"#,
        add_track, track_id, text,
    );
    let bytes = output.as_bytes();
    if bytes.len() > 65_536 { return 0; }
    let output_ptr = std::ptr::addr_of_mut!(OUTPUT) as *mut u8;
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), output_ptr, bytes.len()); }
    (((output_ptr as u64) << 32) | bytes.len() as u64) as i64
}

fn string_field<'a>(input: &'a [u8], key: &[u8]) -> Option<&'a str> {
    let start = input.windows(key.len()).position(|window| window == key)? + key.len();
    let rest = &input[start..];
    let mut end = 0;
    while end < rest.len() {
        match rest[end] {
            b'\\' => end += 2,
            b'"' => break,
            _ => end += 1,
        }
    }
    std::str::from_utf8(rest.get(..end)?).ok()
}

fn first_track_id(input: &[u8]) -> Option<u64> {
    let tracks = input.windows(10).position(|window| window == b"\"tracks\":[")? + 10;
    let rest = &input[tracks..];
    let start = rest.windows(5).position(|window| window == b"\"id\":")? + 5;
    number_from(&rest[start..])
}

fn number_field(input: &[u8], key: &[u8]) -> Option<u64> {
    let start = input.windows(key.len()).position(|window| window == key)? + key.len();
    number_from(&input[start..])
}

fn number_from(input: &[u8]) -> Option<u64> {
    let digits = input.iter().take_while(|byte| byte.is_ascii_digit()).count();
    std::str::from_utf8(input.get(..digits)?).ok()?.parse().ok()
}
