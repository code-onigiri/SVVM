use crate::document::Project;
use std::{fs, path::Path};

const PROJECT_HEADER: &[u8] = b"AviUtl ProjectFile version 0.18\0";
const FILTER_HEADER: &[u8] = b"FilterProject 0.1\0";

struct Filter {
    name: String,
    data_start: usize,
    data_end: usize,
    payload: Vec<u8>,
}

struct Container {
    bytes: Vec<u8>,
    filters: Vec<Filter>,
}

impl Container {
    fn read(input: &Path) -> Result<Self, String> {
        Self::parse(fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?)
    }

    fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        let mut pos = PROJECT_HEADER.len();
        if !bytes.starts_with(PROJECT_HEADER) {
            return Err("invalid AviUtl project header".into());
        }
        let footer = bytes[pos..].windows(PROJECT_HEADER.len()).position(|w| w == PROJECT_HEADER)
            .map(|n| pos + n).ok_or("missing AviUtl project footer")?;
        pos = footer + PROJECT_HEADER.len();
        let mut filters = Vec::new();
        let mut budget = 256usize * 1024 * 1024;
        while pos < bytes.len() {
            if bytes.len() - pos < FILTER_HEADER.len() || &bytes[pos..pos + FILTER_HEADER.len()] != FILTER_HEADER {
                return Err("invalid AUP filter record".into());
            }
            pos += FILTER_HEADER.len();
            let name_len = read_i32(&bytes, &mut pos)?;
            if name_len <= 0 { return Err("invalid AUP filter name length".into()); }
            let name_end = pos.checked_add(name_len as usize).filter(|&n| n <= bytes.len())
                .ok_or("truncated AUP filter name")?;
            let raw_name = bytes.get(pos..name_end).ok_or("truncated AUP filter name")?;
            if raw_name.last() != Some(&0) { return Err("unterminated AUP filter name".into()); }
            let (name, _, errors) = encoding_rs::SHIFT_JIS.decode(&raw_name[..raw_name.len()-1]);
            if errors { return Err("invalid AUP filter name".into()); }
            pos = name_end;
            let data_len = read_i32(&bytes, &mut pos)?;
            if data_len < 0 { return Err("invalid AUP filter data length".into()); }
            budget = budget.checked_sub(data_len as usize).ok_or("AUP filter data exceeds 256 MiB")?;
            let data_start = pos;
            let payload = decompress(&bytes, &mut pos, data_len as usize)?;
            filters.push(Filter { name: name.into_owned(), data_start, data_end: pos, payload });
        }
        Ok(Self { bytes, filters })
    }

    fn exedit(&self) -> Result<&[u8], String> {
        self.filters.iter().find(|f| f.name.eq_ignore_ascii_case("拡張編集") || f.name.eq_ignore_ascii_case("ExEdit") || f.name.eq_ignore_ascii_case("Extended Editing") )
            .map(|f| f.payload.as_slice()).ok_or_else(|| "AUP has no ExEdit filter data".into())
    }
}

fn read_i32(bytes: &[u8], pos: &mut usize) -> Result<i32, String> {
    let end = pos.checked_add(4).filter(|&n| n <= bytes.len()).ok_or("truncated AUP field")?;
    let n = i32::from_le_bytes(bytes[*pos..end].try_into().unwrap());
    *pos = end;
    Ok(n)
}

fn decompress(bytes: &[u8], pos: &mut usize, size: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        let tag = *bytes.get(*pos).ok_or("truncated AUP compressed data")?;
        *pos += 1;
        let (run, repeat) = if tag & 0x80 != 0 {
            if tag & 0x7f == 0 {
                (read_u24(bytes, pos)?, true)
            } else { ((tag & 0x7f) as usize, true) }
        } else if tag == 0 { (read_u24(bytes, pos)?, false) }
        else { (tag as usize, false) };
        if run == 0 || run > size - out.len() { return Err("invalid AUP compressed block".into()); }
        if repeat {
            let b = *bytes.get(*pos).ok_or("truncated AUP repeated byte")?;
            *pos += 1;
            out.resize(out.len() + run, b);
        } else {
            let end = pos.checked_add(run).filter(|&n| n <= bytes.len()).ok_or("truncated AUP literal data")?;
            out.extend_from_slice(&bytes[*pos..end]);
            *pos = end;
        }
    }
    Ok(out)
}

fn read_u24(bytes: &[u8], pos: &mut usize) -> Result<usize, String> {
    let end = pos.checked_add(3).filter(|&n| n <= bytes.len()).ok_or("truncated AUP block length")?;
    let n = bytes[*pos] as usize | (bytes[*pos+1] as usize) << 8 | (bytes[*pos+2] as usize) << 16;
    *pos = end;
    Ok(n)
}

pub(crate) fn inspect(input: &Path) -> Result<serde_json::Value, String> {
    let container = Container::read(input)?;
    if let Ok(data) = container.exedit() { super::exedit::inspect(data) }
    else { Ok(serde_json::json!({"format":"AUP","exedit":false})) }
}

pub(crate) fn import(input: &Path) -> Result<Project, String> {
    let container = Container::read(input)?;
    let mut pos = PROJECT_HEADER.len();
    if read_i32(&container.bytes, &mut pos)? != 0x4c09e8 { return Err("unsupported AUP edit handle".into()); }
    pos += 0x20c;
    let data = decompress(&container.bytes, &mut pos, 0x4c09e8 - 0x20c)?;
    let mut header = super::Fields::new();
    for (name, offset) in [("width",0x310),("height",0x314),("audio_rate",0x3fc),("scale",0x468),("rate",0x46c)] {
        let mut at = offset - 0x20c;
        header.insert(name.into(),read_i32(&data, &mut at)?.to_string());
    }
    super::exedit::import(container.exedit()?, input, header)
}

pub(crate) fn patch(input: &Path, output: &Path, id: u64, text: &str) -> Result<(), String> {
    let mut container = Container::read(input)?;
    let (data_start, data_end, payload) = {
        let filter = container.filters.iter_mut().find(|f| f.name.eq_ignore_ascii_case("拡張編集") || f.name.eq_ignore_ascii_case("ExEdit") || f.name.eq_ignore_ascii_case("Extended Editing"))
            .ok_or("AUP has no ExEdit filter data")?;
        super::exedit::patch(&mut filter.payload, id, text)?;
        (filter.data_start, filter.data_end, &filter.payload)
    };
    let compressed = compress(payload);
    let mut bytes = Vec::with_capacity(container.bytes.len() - (data_end-data_start) + compressed.len());
    bytes.extend_from_slice(&container.bytes[..data_start]);
    bytes.extend_from_slice(&compressed);
    bytes.extend_from_slice(&container.bytes[data_end..]);
    let length_at = data_start - 4;
    bytes[length_at..length_at+4].copy_from_slice(&(payload.len() as i32).to_le_bytes());
    super::publish(output, &bytes)
}

fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let mut run = 1;
        while run < 0xff_ffff && i + run < data.len() && data[i + run] == data[i] { run += 1; }
        if run >= 4 {
            if run < 128 { out.push(0x80 | run as u8); }
            else { out.extend_from_slice(&[0x80, run as u8, (run >> 8) as u8, (run >> 16) as u8]); }
            out.push(data[i]);
            i += run;
        } else {
            let start = i;
            i += run;
            while i < data.len() && i-start < 0x7f_ffff {
                let mut n = 1;
                while i+n < data.len() && data[i+n] == data[i] && n < 4 { n += 1; }
                if n >= 4 { break; }
                i += n;
            }
            let len = i-start;
            if len < 128 { out.push(len as u8); }
            else { out.extend_from_slice(&[0, len as u8, (len >> 8) as u8, (len >> 16) as u8]); }
            out.extend_from_slice(&data[start..i]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_caption_preserves_other_filter_data() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("svvm-test.aup")).unwrap();
        let input = dir.0.join("before.aup");
        let output = dir.0.join("after.aup");
        let mut data = vec![0u8; 256 + 112 + 0x5c8 + 0x830];
        data[..4].copy_from_slice(b"80EE");
        data[4] = 1;
        data[8] = 1;
        data[260] = 2;
        data[264] = 5;
        data[268..272].copy_from_slice(&0x830u32.to_le_bytes());
        data[272..280].copy_from_slice(&encoding_rs::SHIFT_JIS.encode("テキスト").0);
        let obj = &mut data[368..];
        obj[8] = 9;
        obj[12] = 12;
        obj[0x50..0x54].fill(255);
        obj[0x60..0x64].fill(255);
        obj[0xe4] = 1;
        obj[0xf4..0xf8].copy_from_slice(&0x830u32.to_le_bytes());
        obj[0xf8] = 34;
        obj[0x5c8+0x10..0x5c8+0x15].copy_from_slice(b"Arial");
        obj[0x5c8+0x30] = b'A';
        let mut bytes = PROJECT_HEADER.to_vec();
        bytes.extend(0x4c09e8u32.to_le_bytes());
        bytes.extend([0;0x20c]);
        let mut handle = vec![0;0x4c09e8-0x20c];
        for (at, v) in [(0x310,640u32),(0x314,480),(0x468,1001),(0x46c,30000),(0x3fc,44100)] {
            handle[at-0x20c..at-0x208].copy_from_slice(&v.to_le_bytes());
        }
        bytes.extend(compress(&handle));
        bytes.extend(PROJECT_HEADER);
        for (name, payload) in [("ExEdit\0",data.as_slice()),("Opaque\0",b"untouched".as_slice())] {
            bytes.extend(FILTER_HEADER);
            bytes.extend((name.len() as i32).to_le_bytes());
            bytes.extend(name.as_bytes());
            bytes.extend((payload.len() as i32).to_le_bytes());
            bytes.extend(compress(payload));
        }
        fs::write(&input,&bytes).unwrap();
        patch(&input,&output,1,"字幕").unwrap();
        assert_eq!(fs::read(&input).unwrap(),bytes);
        assert_eq!(Container::read(&output).unwrap().filters[1].payload,b"untouched");
        let p = import(&output).unwrap();
        let c = &p.tracks[0].clips[0];
        assert_eq!((c.name.as_str(),c.start_frame,c.duration_frames),("字幕",9,4));
        assert_eq!((p.width,p.height,p.frame_rate_num,p.frame_rate_den,p.audio_sample_rate),(640,480,30000,1001,44100));
        assert!(patch(&input,&output,1,"overwrite").is_err());
        assert!(patch(&input,&dir.0.join("long.aup"),1,&"あ".repeat(1024)).is_err());
    }
}
