use super::{Fields, Objects};
use crate::document::Project;
use std::{ops::Range, path::Path};

// ExEdit 0.92 layout, offsets relative to the start of each record.
const BASE: usize = 0x5c8;
const TEXT: Range<usize> = 0x30..0x830;
fn word(b: &[u8], p: usize) -> u32 { u32::from_le_bytes(b[p..p+4].try_into().unwrap()) }
fn sjis(b: &[u8]) -> Result<String,String> {
    let bytes = b.split(|&c| c == 0).next().unwrap();
    encoding_rs::SHIFT_JIS.decode_without_bom_handling_and_without_replacement(bytes).map(|s| s.into_owned()).ok_or("invalid AUP string".into())
}

struct Effect<'a> {
    name: &'a str,
    extension: Range<usize>,
    track: usize,
    check: usize,
    enabled: bool,
}
struct Object<'a> { id: u64, record: &'a [u8], effects: Vec<Effect<'a>> }

fn visit(data: &[u8], mut process: impl FnMut(Object<'_>) -> Result<(),String>) -> Result<(),String> {
    if data.len() < 256 || !data.starts_with(b"80EE") { return Err("invalid ExEdit header".into()); }
    let mut pos = 256usize;
    for (offset, size) in [(0x6c,76), (0x68,220), (0x7c,128)] {
        pos = (word(data,offset) as usize).checked_mul(size).and_then(|n| pos.checked_add(n)).filter(|&n| n <= data.len()).ok_or("truncated ExEdit table")?;
    }
    let mut types = Vec::new();
    for _ in 0..word(data,4) {
        let b = data.get(pos..pos+112).ok_or("truncated effect type")?;
        types.push((sjis(&b[16..])?, word(b,4) as usize, word(b,8) as usize, word(b,12) as usize));
        pos += 112;
    }
    for index in 0..word(data,8) {
        let b = data.get(pos..pos+BASE).ok_or("truncated ExEdit object")?;
        pos += BASE;
        let size = word(b,0xf4) as usize;
        let end = pos.checked_add(size).filter(|&n| n <= data.len()).ok_or("truncated object extension")?;
        if word(b,12) < word(b,8) { return Err("invalid ExEdit frame range".into()); }
        let mut effects = Vec::new();
        let (mut track, mut check) = (0,0);
        for i in 0..12 {
            let kind = word(b,0x54+i*12);
            if kind == u32::MAX { break; }
            let (name, tracks, checks, len) = types.get(kind as usize).ok_or("invalid effect type")?;
            let extension = if size == 0 && word(b,0x50) != u32::MAX { pos..pos } else {
                let first = pos.checked_add(word(b,0x5c+i*12) as usize).ok_or("invalid effect offset")?;
                first..first.checked_add(*len).filter(|&n| n <= end).ok_or("invalid effect size")?
            };
            effects.push(Effect { name, extension, track, check, enabled:b[0xe4+i]&1 != 0 });
            track += tracks;
            check += checks;
            if track > 64 || check > 48 { return Err("invalid effect controls".into()); }
        }
        process(Object { id:u64::from(index)+1, record:b, effects })?;
        pos = end;
    }
    Ok(())
}

fn subtitle(e: &Effect) -> Option<Range<usize>> {
    (e.name == "テキスト" && e.extension.len() >= TEXT.end).then(|| e.extension.start+TEXT.start..e.extension.start+TEXT.end)
}

pub(super) fn inspect(data: &[u8]) -> Result<serde_json::Value,String> {
    let mut objects = Vec::new();
    let mut unsupported = Vec::new();
    visit(data, |obj| {
        let b = obj.record;
        let mut text = None;
        for e in &obj.effects {
            if let Some(range) = subtitle(e) {
                let units = data[range].chunks_exact(2).map(|c| u16::from_le_bytes([c[0],c[1]])).take_while(|&u| u!=0);
                text = Some(char::decode_utf16(units).collect::<Result<String,_>>().map_err(|e| e.to_string())?);
            }
            if !matches!(e.name,"画像ファイル"|"動画ファイル"|"音声ファイル"|"テキスト"|"標準描画"|"標準再生") || !e.enabled {
                unsupported.push(format!("{}: {}", obj.id, e.name));
            }
        }
        objects.push(serde_json::json!({"id":obj.id,"scene":word(b,0x5c4),"layer":u64::from(word(b,0x5c0))+1,
            "start_frame":word(b,8),"end_frame":u64::from(word(b,12))+1,"text":text,"effects":obj.effects.iter().map(|e| e.name).collect::<Vec<_>>() }));
        Ok(())
    })?;
    Ok(serde_json::json!({"format":"aup","objects":objects,"unsupported":unsupported}))
}

pub(super) fn import(data: &[u8], input: &Path, header: Fields) -> Result<Project,String> {
    let mut objects = Objects::new();
    visit(data, |obj| {
        let b = obj.record;
        if word(b,0x5c4) != 0 || word(b,0x50) != u32::MAX { return Err(format!("object {}: scenes or intermediate points unsupported",obj.id)); }
        let mut fields = Fields::new();
        for (key, offset) in [("start",8),("end",12),("layer",0x5c0)] { fields.insert(key.into(), (u64::from(word(b,offset))+1).to_string()); }
        fields.insert("group".into(), word(b,0x4bc).to_string());
        let mut filters = std::collections::BTreeMap::new();
        for (i,e) in obj.effects.iter().enumerate() {
            let ext = &data[e.extension.clone()];
            let mut props = Fields::from([("_name".into(), e.name.to_owned())]);
            if !e.enabled { return Err(format!("disabled effect {}",e.name)); }
            let mut control = |n:usize, key:&str, unit:f64| -> Result<(),String> {
                let idx = e.track+n;
                if idx >= 64 { return Err("invalid trackbar".into()); }
                let read = |at| word(b,at+idx*4) as i32 as f64 / unit;
                let first = read(0xf8);
                let v = match word(b,0x2f8+idx*4) {
                    0 => first.to_string(),
                    1 => format!("{first},{},1",read(0x1f8)),
                    _ => return Err(format!("unsupported {key} motion")),
                };
                props.insert(key.into(),v);
                Ok(())
            };
            let checked = |n:usize| word(b,0x3f8+4*(e.check+n)).to_string();
            match e.name {
                "テキスト" => {
                    control(0,"サイズ",1.)?; control(1,"表示速度",10.)?;
                    let range = subtitle(e).ok_or("missing text payload")?;
                    use std::fmt::Write;
                    let mut hex = String::with_capacity(4096);
                    for byte in &data[range] { write!(hex,"{byte:02x}").unwrap(); }
                    props.insert("text".into(),hex);
                    props.insert("font".into(),sjis(&ext[16..48])?);
                    props.insert("color".into(),format!("{:02x}{:02x}{:02x}",ext[8],ext[9],ext[10]));
                    for (k,v) in [("type",ext[0]),("align",ext[4]),("spacing_y",ext[6])] { props.insert(k.into(),v.to_string()); }
                    props.insert("spacing_x".into(),(ext[5] as i8).to_string());
                    props.insert("B".into(),checked(3)); props.insert("I".into(),checked(4));
                }
                "標準描画" => {
                    for (n,(k,unit)) in [("X",10.),("Y",10.),("Z",10.),("拡大率",100.),("透明度",10.),("回転",100.)].into_iter().enumerate() { control(n,k,unit)?; }
                    if ext.len() >= 4 { props.insert("blend".into(),word(ext,0).to_string()); }
                }
                "標準再生" => { control(0,"音量",10.)?; control(1,"左右",10.)?; }
                "動画ファイル" | "音声ファイル" | "画像ファイル" => {
                    let offset = if e.name == "画像ファイル" { 4 } else { 0 };
                    if offset == 0 {
                        control(0,"再生位置",if e.name=="動画ファイル" {1.} else {100.})?;
                        control(1,"再生速度",10.)?;
                        props.insert("ループ再生".into(),checked(0));
                        if e.name == "音声ファイル" { props.insert("動画ファイルと連携".into(),checked(1)); }
                    }
                    props.insert("file".into(),sjis(ext.get(offset..offset+260).ok_or("missing media path")?)?);
                }
                _ => return Err(format!("unsupported effect {} in object {}",e.name,obj.id)),
            }
            filters.insert(i as u32,props);
        }
        objects.insert(obj.id-1,(Some(fields),filters));
        Ok(())
    })?;
    let (project, errors) = super::build_scene(input,header,objects,false)?;
    if errors.is_empty() { Ok(project) } else { Err(errors.join("\n")) }
}

pub(super) fn patch(data:&mut [u8], id:u64, text:&str) -> Result<(),String> {
    let mut target = None;
    visit(data, |obj| {
        if obj.id == id {
            for range in obj.effects.iter().filter_map(subtitle) {
                if target.replace(range).is_some() { return Err("ambiguous text effect".into()); }
            }
        }
        Ok(())
    })?;
    let dst = &mut data[target.ok_or("object has no editable text")?];
    if text.encode_utf16().count() >= dst.len()/2 { return Err("AUP text exceeds 1023 UTF-16 units".into()); }
    dst.fill(0);
    for (buf, unit) in dst.chunks_exact_mut(2).zip(text.encode_utf16()) { buf.copy_from_slice(&unit.to_le_bytes()); }
    Ok(())
}
