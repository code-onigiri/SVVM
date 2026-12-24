use serde_json::{Value, json};
use std::{fs, path::Path, process::{Command, Stdio}};

/// Reads PE metadata and the export directory without mapping or executing the image.
pub(crate) fn inspect(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let u16at = |o: usize| -> Option<u16> { Some(u16::from_le_bytes(bytes.get(o..o.checked_add(2)?)?.try_into().ok()?)) };
    let u32at = |o: usize| -> Option<u32> { Some(u32::from_le_bytes(bytes.get(o..o.checked_add(4)?)?.try_into().ok()?)) };
    if bytes.get(..2) != Some(b"MZ") { return Err("not a PE executable (missing MZ header)".into()); }
    let pe = u32at(0x3c).ok_or("truncated DOS header")? as usize;
    if bytes.get(pe..pe.checked_add(4).ok_or("PE offset overflow")?) != Some(b"PE\0\0") { return Err("invalid PE signature".into()); }
    let machine = u16at(pe.checked_add(4).ok_or("PE offset overflow")?).ok_or("truncated PE header")?;
    let sections = u16at(pe.checked_add(6).ok_or("PE offset overflow")?).ok_or("truncated PE header")? as usize;
    let opt_size = u16at(pe.checked_add(20).ok_or("PE offset overflow")?).ok_or("truncated PE header")? as usize;
    let opt = pe.checked_add(24).ok_or("PE offset overflow")?;
    let magic = u16at(opt).ok_or("truncated optional header")?;
    if magic != 0x10b && magic != 0x20b { return Err("unsupported PE optional-header format".into()); }
    let dir = opt.checked_add(if magic == 0x10b { 96 } else { 112 }).ok_or("PE offset overflow")?;
    let export_rva = u32at(dir).ok_or("truncated PE data directories")?;
    let _export_size = u32at(dir.checked_add(4).ok_or("PE offset overflow")?).ok_or("truncated PE data directories")?;
    let table = opt.checked_add(opt_size).ok_or("PE offset overflow")?;
    if table.checked_add(sections.checked_mul(40).ok_or("section table overflow")?).filter(|&end| end <= bytes.len()).is_none() { return Err("truncated PE section table".into()); }
    let map_rva = |rva: u32| -> Option<usize> {
        for n in 0..sections {
            let s = table.checked_add(n.checked_mul(40)?)?;
            let virtual_size = u32at(s.checked_add(8)?)?;
            let virtual_addr = u32at(s.checked_add(12)?)?;
            let raw_size = u32at(s.checked_add(16)?)?;
            let raw = u32at(s.checked_add(20)?)?;
            let span = virtual_size.max(raw_size);
            if rva >= virtual_addr && rva - virtual_addr < span {
                let delta = (rva - virtual_addr) as usize;
                if delta >= raw_size as usize { return None; }
                let at = (raw as usize).checked_add(delta)?;
                return (at < bytes.len()).then_some(at);
            }
        }
        None
    };
    let mut exports = Vec::new();
    if export_rva != 0 {
        let e = map_rva(export_rva).ok_or("export directory is outside PE sections")?;
        let count = u32at(e.checked_add(24).ok_or("export offset overflow")?).ok_or("truncated export directory")?.min(4096);
        let names_rva = u32at(e.checked_add(32).ok_or("export offset overflow")?).ok_or("truncated export directory")?;
        let names = map_rva(names_rva).ok_or("invalid export name table")?;
        for n in 0..count as usize {
            let at = names.checked_add(n.checked_mul(4).ok_or("export table overflow")?).ok_or("export table overflow")?;
            let rva = u32at(at).ok_or("truncated export name table")?;
            let at = map_rva(rva).ok_or("invalid export name")?;
            let tail = bytes.get(at..).ok_or("invalid export name")?;
            let end = tail.iter().take(4096).position(|&b| b == 0).ok_or("unterminated export name")?;
            exports.push(String::from_utf8_lossy(&tail[..end]).into_owned());
        }
    }
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    let format = if ext == "auf2" { "aviutl2_filter" } else if ext == "auf" { "aviutl1_filter" } else { "pe_dll" };
    let bits = if magic == 0x10b { 32 } else { 64 };
    Ok(json!({"format":format,"architecture":match machine { 0x14c => "x86", 0x8664 => "x86_64", 0xaa64 => "arm64", _ => "unknown" }, "bits":bits,"exports":exports,"supported":ext == "auf" && machine == 0x14c && bits == 32 && exports.iter().any(|e| e == "GetFilterTable"),"execution":"not loaded"}))
}

fn run(mut command: Command, name: &str) -> Result<std::process::Child, String> {
    command.spawn().map_err(|e| format!("could not start {name}: {e}"))
}
fn success(child: &mut std::process::Child, name: &str) -> Result<(), String> {
    let status = child.wait().map_err(|e| format!("could not wait for {name}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{name} failed ({status})")) }
}

/// Apply an explicitly trusted 32-bit AviUtl1 filter to a media file through the external Wine host.
pub(crate) fn render(input: &Path, filter: &Path, output: &Path) -> Result<(), String> {
    if output.try_exists().map_err(|e| e.to_string())? { return Err("output already exists".into()); }
    let format = super::extension(output);
    if !matches!(format.as_str(), "mp4" | "mkv" | "png") { return Err("expected .mp4, .mkv or .png output".into()); }
    let input = &input.canonicalize().map_err(|e| e.to_string())?;
    let filter = &filter.canonicalize().map_err(|e| e.to_string())?;
    let info = inspect(filter)?;
    if info["supported"] != true { return Err("filter must be a 32-bit x86 AviUtl1 .auf with GetFilterTable export".into()); }
    let host = std::env::var_os("SVVM_AVIUTL_HOST").ok_or("SVVM_AVIUTL_HOST must name the 32-bit AviUtl host executable")?;
    let probe = Command::new("ffprobe").args(["-v", "error", "-show_streams", "-show_format", "-of", "json"]).arg(input).output().map_err(|e| format!("could not start ffprobe: {e}"))?;
    if !probe.status.success() { return Err(format!("ffprobe failed: {}", String::from_utf8_lossy(&probe.stderr).trim())); }
    let metadata: Value = serde_json::from_slice(&probe.stdout).map_err(|e| format!("invalid ffprobe output: {e}"))?;
    let stream = metadata["streams"].as_array().and_then(|streams| streams.iter().find(|s| s["codec_type"] == "video")).ok_or("input has no video stream")?;
    let width = stream["width"].as_u64().filter(|&v| v > 0 && v <= 32768).ok_or("invalid input width")?;
    let height = stream["height"].as_u64().filter(|&v| v > 0 && v <= 32768).ok_or("invalid input height")?;
    let is_image = input.extension().and_then(|s| s.to_str()).is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp"));
    if !is_image && format == "png" { return Err("PNG requires a still image".into()); }
    if width > 16384 || height > 16384 || width * height > 64_000_000 { return Err("frame too large".into()); }
    let rate = if is_image { "25/1" } else {
        stream["avg_frame_rate"].as_str().filter(|s| *s != "0/0" && stream["r_frame_rate"] == *s)
            .ok_or("input must have a constant frame rate")?
    };
    let frames = if is_image { 1 } else if let Some(n) = stream["nb_frames"].as_str().and_then(|s| s.parse::<u32>().ok()) { n } else {
        let count = Command::new("ffprobe").args(["-v","error","-select_streams","v:0","-count_packets","-show_entries","stream=nb_read_packets","-of","csv=p=0"])
            .arg(input).output().map_err(|e| e.to_string())?;
        String::from_utf8_lossy(&count.stdout).trim().parse().map_err(|_| "cannot determine frame count")?
    };
    if frames == 0 || frames > i32::MAX as u32 { return Err("invalid frame count".into()); }
    let assets = crate::export::TemporaryAssets::create(output)?;
    let staged = assets.0.join(format!("render.{format}"));
    let mut decoder = Command::new("ffmpeg");
    decoder.args(["-v","error","-nostdin","-noautorotate","-i"]).arg(input)
        .args(["-map","0:v:0","-fps_mode","passthrough","-f","rawvideo","-pix_fmt","rgb24","-"]).stdout(Stdio::piped());
    let mut decoder = run(decoder,"ffmpeg decoder")?;
    let mut wine = Command::new("wine");
    // Wine's 32-bit loader can crash on the large environment inherited from nix develop.
    wine.env_remove("NIX_CFLAGS_COMPILE").env_remove("NIX_LDFLAGS").env_remove("PKG_CONFIG_PATH");
    wine.arg(host).arg(filter).args([width.to_string(),height.to_string(),frames.to_string()])
        .stdin(decoder.stdout.take().unwrap()).stdout(Stdio::piped());
    let mut wine = match run(wine,"Wine filter host") {
        Ok(child) => child,
        Err(e) => { let _ = decoder.kill(); let _ = decoder.wait(); return Err(e); }
    };
    let mut encoder = Command::new("ffmpeg");
    encoder.args(["-v","error","-nostdin","-f","rawvideo","-pixel_format","rgb24","-video_size"])
        .arg(format!("{width}x{height}")).args(["-framerate",rate,"-i","-"]);
    if !is_image { encoder.arg("-i").arg(input).args(["-map","0:v:0","-map","1:a?"]); }
    match format.as_str() {
        "mkv" => encoder.args(["-c:v","ffv1","-c:a","copy"]),
        "mp4" => encoder.args(["-c:v","libx264","-pix_fmt","yuv420p","-c:a","aac"]),
        _ => encoder.args(["-frames:v","1","-update","1"]),
    };
    encoder.arg(&staged).stdin(wine.stdout.take().unwrap());
    let mut encoder = match run(encoder,"ffmpeg encoder") {
        Ok(child) => child,
        Err(e) => {
            let _ = wine.kill(); let _ = decoder.kill();
            let _ = wine.wait(); let _ = decoder.wait();
            return Err(e);
        }
    };
    let encoded = success(&mut encoder,"ffmpeg encoder");
    let filtered = success(&mut wine,"Wine filter host");
    let decoded = success(&mut decoder,"ffmpeg decoder");
    filtered?;
    decoded?;
    encoded?;
    fs::hard_link(&staged,output).map_err(|e| format!("{}: {e}",output.display()))
}
