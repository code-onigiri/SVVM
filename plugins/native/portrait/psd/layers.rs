use std::io::{Read, Seek, SeekFrom};

#[derive(Clone, Debug, Default)]
pub(crate) struct LayerRecord {
    pub name: String,
    pub visible: bool,
    pub id: Option<i32>,
    pub section: Option<u32>,
}

fn be_u16<R: Read>(r: &mut R) -> Result<u16, String> { let mut b=[0;2]; r.read_exact(&mut b).map_err(|e| e.to_string())?; Ok(u16::from_be_bytes(b)) }
fn be_u32<R: Read>(r: &mut R) -> Result<u32, String> { let mut b=[0;4]; r.read_exact(&mut b).map_err(|e| e.to_string())?; Ok(u32::from_be_bytes(b)) }
fn skip<R: Seek>(r: &mut R, n: u64) -> Result<(), String> { r.seek(SeekFrom::Current(i64::try_from(n).map_err(|_| "PSD section too large")?)).map(|_| ()).map_err(|e| e.to_string()) }

/// Reads PSD layer records and their `lsct`, `luni`, and `lyid` additional data.
pub(crate) fn read<R: Read + Seek>(r: &mut R) -> Result<Vec<LayerRecord>, String> {
    r.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut header=[0;26]; r.read_exact(&mut header).map_err(|e| e.to_string())?;
    if &header[..4] != b"8BPS" || u16::from_be_bytes([header[4],header[5]]) != 1 { return Err("unsupported PSD header".into()); }
    for _ in 0..2 {
        let size = be_u32(r)?;
        skip(r, u64::from(size))?;
    }
    let layer_mask_len=be_u32(r)? as u64;
    if layer_mask_len == 0 { return Ok(Vec::new()); }
    let layer_mask_end=r.stream_position().map_err(|e| e.to_string())?.checked_add(layer_mask_len).ok_or("PSD section overflow")?;
    let layer_info_len=be_u32(r)? as u64;
    if layer_info_len == 0 { return Ok(Vec::new()); }
    let layer_info_end=r.stream_position().map_err(|e| e.to_string())?.checked_add(layer_info_len).ok_or("PSD section overflow")?;
    let count=be_u16(r)? as i16;
    let count=count.unsigned_abs() as usize;
    if layer_info_end > layer_mask_end { return Err("invalid PSD layer section".into()); }
    let mut records=Vec::with_capacity(count);
    for _ in 0..count {
        skip(r, 16)?; // bounds
        let channels=be_u16(r)? as u64;
        skip(r, channels.checked_mul(6).ok_or("PSD section overflow")?)?;
        let mut blend=[0;12]; r.read_exact(&mut blend).map_err(|e| e.to_string())?;
        let extra=be_u32(r)? as u64;
        let extra_end=r.stream_position().map_err(|e| e.to_string())?.checked_add(extra).ok_or("PSD section overflow")?;
        if extra_end > layer_info_end { return Err("invalid PSD layer size".into()); }
        let mask=be_u32(r)? as u64; skip(r,mask)?;
        let blending=be_u32(r)? as u64; skip(r,blending)?;
        let mut name_len=[0;1]; r.read_exact(&mut name_len).map_err(|e| e.to_string())?;
        let mut name=vec![0;name_len[0] as usize]; r.read_exact(&mut name).map_err(|e| e.to_string())?;
        let padded=(4-(1+name_len[0] as usize)%4)%4; skip(r,padded as u64)?;
        let mut record=LayerRecord { name:String::from_utf8_lossy(&name).into_owned(), visible: blend[10] & 2 == 0, ..Default::default() };
        while r.stream_position().map_err(|e| e.to_string())? < extra_end {
            let mut sig=[0;4]; r.read_exact(&mut sig).map_err(|e| e.to_string())?;
            if &sig != b"8BIM" && &sig != b"8B64" { return Err("invalid PSD layer extra signature".into()); }
            let mut key=[0;4]; r.read_exact(&mut key).map_err(|e| e.to_string())?;
            let size=be_u32(r)? as u64;
            let data_end=r.stream_position().map_err(|e| e.to_string())?.checked_add(size).ok_or("PSD section overflow")?;
            if data_end > extra_end { return Err("invalid PSD metadata length".into()); }
            match &key {
                b"lsct" if size >= 4 => record.section=Some(be_u32(r)?),
                b"lyid" if size >= 4 => record.id=Some(be_u32(r)? as i32),
                b"luni" if size >= 4 => {
                    let units=be_u32(r)? as usize;
                    if units > 65536 || units > size.saturating_sub(4) as usize / 2 { return Err("invalid PSD Unicode layer name".into()); }
                    let mut utf16=Vec::with_capacity(units);
                    for _ in 0..units { utf16.push(be_u16(r)?); }
                    record.name=String::from_utf16(&utf16).map_err(|e| format!("invalid PSD layer name: {e}"))?;
                },
                _ => {}
            }
            r.seek(SeekFrom::Start(data_end)).map_err(|e| e.to_string())?;
            if size & 1 != 0 { skip(r,1)?; }
        }
        if r.stream_position().map_err(|e| e.to_string())? > extra_end { return Err("invalid PSD layer extra data".into()); }
        records.push(record);
    }
    r.seek(SeekFrom::Start(layer_info_end)).map_err(|e| e.to_string())?;
    if r.stream_position().map_err(|e| e.to_string())? > layer_mask_end { return Err("invalid PSD layer section".into()); }
    hierarchy(&mut records)?;
    Ok(records)
}

fn hierarchy(records: &mut [LayerRecord]) -> Result<(), String> {
    let mut parents = Vec::new();
    for layer in records.iter_mut().rev() {
        match layer.section {
            Some(1 | 2) => parents.push((layer.name.clone(), layer.visible)),
            Some(3) => { parents.pop().ok_or("unmatched PSD folder terminator")?; }
            _ => {
                layer.visible &= parents.iter().all(|(_,visible)| *visible);
                if !parents.is_empty() {
                    layer.name = parents.iter().map(|(name,_)| name.as_str())
                        .chain(std::iter::once(layer.name.as_str())).collect::<Vec<_>>().join("/");
                }
            }
        }
    }
    if !parents.is_empty() { return Err("unclosed PSD folder".into()); }
    Ok(())
}

#[test]
fn hidden_folder_masks_descendant_without_changing_id() {
    let mut records = [
        LayerRecord { section: Some(3), ..Default::default() },
        LayerRecord { name: "口".into(), visible:true, id:Some(7), ..Default::default() },
        LayerRecord { name: "顔".into(), section:Some(1), ..Default::default() },
    ];
    hierarchy(&mut records).unwrap();
    assert_eq!(records[1].name,"顔/口");
    assert_eq!(records[1].id,Some(7));
    assert!(!records[1].visible);
}
