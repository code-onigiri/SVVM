use super::Line;
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::{fs::File, io::Read, path::Path};
use zip::ZipArchive;

const LIMIT: usize = 32 * 1024 * 1024;

pub(super) fn read(path: &Path, ext: &str) -> Result<Vec<Line>, String> {
    let mut zip =
        ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let xlsx = ext.eq_ignore_ascii_case("xlsx");
    let mut strings = Vec::new();
    if xlsx && zip.index_for_name("xl/sharedStrings.xml").is_some() {
        parse(&xml(&mut zip, "xl/sharedStrings.xml")?, &mut strings, true)?;
    }
    let name = if xlsx {
        "xl/worksheets/sheet1.xml"
    } else {
        "content.xml"
    };
    parse(&xml(&mut zip, name)?, &mut strings, false)
}

fn xml(zip: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    zip.by_name(name)
        .map_err(|e| format!("{name}: {e}"))?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err(format!("{name} exceeds size limit"));
    }
    Ok(bytes)
}

fn attr(e: &BytesStart<'_>, key: &[u8]) -> Result<Option<String>, String> {
    for a in e.attributes() {
        let a = a.map_err(|e| e.to_string())?;
        if a.key.local_name().as_ref() == key {
            return Ok(Some(
                std::str::from_utf8(&a.value)
                    .map_err(|e| e.to_string())?
                    .to_owned(),
            ));
        }
    }
    Ok(None)
}

fn repeat(e: &BytesStart<'_>, key: &[u8]) -> Result<usize, String> {
    attr(e, key)?.map_or(Ok(1), |s| {
        s.parse::<usize>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or("invalid repeat count".into())
    })
}

fn parse(bytes: &[u8], strings: &mut Vec<String>, dictionary: bool) -> Result<Vec<Line>, String> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().expand_empty_elements = true;
    let mut lines = Vec::new();
    let mut row = [String::new(), String::new()];
    let (mut col, mut cols, mut rows) = (0usize, 1usize, 1usize);
    let mut text = String::new();
    let (mut capture, mut shared, mut inside) = (false, false, false);
    let mut remaining = LIMIT;
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => match e.local_name().as_ref() {
                b"row" | b"table-row" => {
                    col = 0;
                    row.iter_mut().for_each(String::clear);
                    rows = repeat(&e, b"number-rows-repeated")?;
                }
                b"si" | b"c" | b"table-cell" | b"covered-table-cell" => {
                    inside = true;
                    text.clear();
                    if let Some(reference) = attr(&e, b"r")? {
                        let letters = reference.trim_end_matches(|c: char| c.is_ascii_digit());
                        col = match letters {
                            "A" => 0,
                            "B" => 1,
                            _ => 2,
                        };
                    }
                    cols = repeat(&e, b"number-columns-repeated")?;
                    shared = attr(&e, b"t")?.as_deref() == Some("s");
                }
                b"v" | b"p" | b"t" if inside => {
                    if e.local_name().as_ref() == b"p" && !text.is_empty() {
                        text.push('\n');
                    }
                    capture = true;
                }
                b"line-break" if capture => text.push('\n'),
                _ => {}
            },
            Event::Text(e) if capture => text.push_str(&e.decode().map_err(|e| e.to_string())?),
            Event::CData(e) if capture => text.push_str(&e.decode().map_err(|e| e.to_string())?),
            Event::GeneralRef(e) if capture => {
                let entity = format!("&{};", e.decode().map_err(|e| e.to_string())?);
                text.push_str(&quick_xml::escape::unescape(&entity).map_err(|e| e.to_string())?);
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"v" | b"p" | b"t" => capture = false,
                b"si" if dictionary => {
                    strings.push(std::mem::take(&mut text));
                    inside = false;
                }
                b"c" | b"table-cell" | b"covered-table-cell" => {
                    inside = false;
                    let value = if shared {
                        strings
                            .get(text.parse::<usize>().map_err(|_| "invalid shared string")?)
                            .ok_or("missing shared string")?
                    } else {
                        &text
                    };
                    let end = col.saturating_add(cols);
                    if !value.is_empty() && end > 2 {
                        return Err("台本は話者・字幕の2列で指定してください".into());
                    }
                    for field in row.iter_mut().take(end).skip(col) {
                        field.clone_from(value);
                    }
                    col = end;
                }
                b"row" | b"table-row" if row.iter().any(|s| !s.is_empty()) => {
                    if lines.len().saturating_add(rows) > 100_000 {
                        return Err("spreadsheet row limit exceeded".into());
                    }
                    remaining = remaining
                        .checked_sub((row[0].len() + row[1].len()).saturating_mul(rows))
                        .ok_or("expanded spreadsheet too large")?;
                    lines.extend((0..rows).map(|_| Line {
                        character: row[0].clone(),
                        text: row[1].clone(),
                    }));
                }
                b"table" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(lines)
}

#[test]
fn shared_inline_and_repeated_dialogue() {
    let mut strings = Vec::new();
    parse(b"<sst><si><t>A&amp;B</t></si></sst>", &mut strings, true).unwrap();
    let lines = parse(
        b"<row><c r='A1' t='s'><v>0</v></c><c t='inlineStr'><is><t>one&#10;two</t></is></c></row>",
        &mut strings,
        false,
    )
    .unwrap();
    assert_eq!(lines[0].character, "A&B");
    assert_eq!(lines[0].text, "one\ntwo");
    let lines = parse(b"<table><table-row number-rows-repeated='2'><table-cell/><table-cell><p>one</p><p>two</p></table-cell><table-cell number-columns-repeated='999999'/></table-row></table>", &mut strings, false).unwrap();
    assert_eq!(lines[1].text, "one\ntwo");
    assert!(lines[0].character.is_empty());
}
