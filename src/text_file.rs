use std::{fs::File, io::Read, path::Path};

const MAX_TEXT_BYTES: u64 = 1024 * 1024;

pub(super) fn read(path: &Path) -> Result<String, String> {
    if !path.is_file() { return Err(format!("通常のファイルを選択してください: {}", path.display())); }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_TEXT_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > MAX_TEXT_BYTES {
        return Err(format!("テキストが1 MiBを超えています: {}", path.display()));
    }

    let text = decode(&bytes).ok_or_else(|| format!("UTF-8・UTF-16・Shift-JISとして読み込めません: {}", path.display()))?;
    if text.chars().any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t')) {
        return Err(format!("テキストに制御文字が含まれています: {}", path.display()));
    }
    let text = normalize_line_breaks(text);
    if text.trim().is_empty() {
        return Err(format!("テキストが空です: {}", path.display()));
    }
    Ok(text)
}

fn decode(bytes: &[u8]) -> Option<String> {
    let (encoding, skip) = if let Some(bom) = encoding_rs::Encoding::for_bom(bytes) {
        bom
    } else if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    } else {
        (encoding_rs::SHIFT_JIS, 0)
    };
    encoding.decode_without_bom_handling_and_without_replacement(&bytes[skip..]).map(|text| text.into_owned())
}

fn normalize_line_breaks(text: String) -> String {
    if !text.contains('\r') { return text; }
    let mut normalized = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') { chars.next(); }
            normalized.push('\n');
        } else {
            normalized.push(ch);
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::{decode, normalize_line_breaks};

    #[test]
    fn decodes_bom_encodings_and_normalizes_legacy_newlines() {
        assert_eq!(decode(b"\xEF\xBB\xBFhello\r\nworld\r!"), Some("hello\r\nworld\r!".into()));
        assert_eq!(decode(&[0xFF, 0xFE, b'A', 0, 0x0D, 0, 0x0A, 0]), Some("A\r\n".into()));
        assert_eq!(decode(&[0x82, 0xA0]), Some("あ".into()));
        assert_eq!(normalize_line_breaks("one\r\ntwo\rthree".into()), "one\ntwo\nthree");
        assert_eq!(decode(&[0xFF, 0xFE, 0]), None);
    }
}
