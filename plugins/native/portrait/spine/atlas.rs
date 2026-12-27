use super::*;

pub(super) struct Region {
    pub texture: Pixmap,
    pub original: [u32; 2],
    pub offset: [u32; 2],
}

type Fields<'a> = HashMap<&'a str, &'a str>;
fn coords<const N: usize>(value: &str) -> Result<[u32; N], String> {
    let mut parts = value.split(',');
    let mut result = [0; N];
    for n in &mut result {
        *n = parts.next().and_then(|s| s.trim().parse().ok()).ok_or_else(|| format!("invalid atlas coordinates: {value}"))?;
    }
    if parts.next().is_some() { return Err(format!("too many atlas coordinates: {value}")); }
    Ok(result)
}

fn region(page: &Pixmap, fields: &Fields, budget: &mut u64) -> Result<Region, String> {
    let [x, y, w, h] = if let Some(s) = fields.get("bounds") { coords(s)? } else {
        let [x, y] = coords(fields.get("xy").ok_or("missing xy")?)?;
        let [w, h] = coords(fields.get("size").ok_or("missing size")?)?;
        [x, y, w, h]
    };
    let [left, bottom, ow, oh] = if let Some(s) = fields.get("offsets") { coords(s)? } else {
        let [left, bottom] = coords(fields.get("offset").unwrap_or(&"0,0"))?;
        let [ow, oh] = fields.get("orig").map(|s| coords(s)).transpose()?.unwrap_or([w, h]);
        [left, bottom, ow, oh]
    };
    let rotated = match fields.get("rotate").copied().unwrap_or("false") {
        "true" | "90" => true, "false" | "0" => false,
        other => return Err(format!("unsupported atlas rotation {other}")),
    };
    let (pw, ph) = if rotated { (h, w) } else { (w, h) };
    if w == 0 || h == 0 || pw > page.width().saturating_sub(x) || ph > page.height().saturating_sub(y)
        || w > ow.saturating_sub(left) || h > oh.saturating_sub(bottom) { return Err("invalid atlas bounds or trim".into()); }
    *budget = budget.checked_sub(w as u64 * h as u64).ok_or("atlas regions exceed 64 megapixels")?;
    let mut texture = Pixmap::new(w, h).ok_or("invalid texture size")?;
    for j in 0..h {
        for i in 0..w {
            let (u, v) = if rotated { (j, w-1-i) } else { (i, j) };
            texture.pixels_mut()[(j*w+i) as usize] = page.pixels()[((y+v)*page.width()+x+u) as usize];
        }
    }
    Ok(Region { texture, original: [ow, oh], offset: [left, bottom] })
}

pub(super) fn load(path: &Path) -> Result<HashMap<String, Region>, String> {
    let root = path.canonicalize().map_err(|e| e.to_string())?.parent().ok_or("missing atlas parent")?.to_owned();
    let src = read_text(path)?;
    let mut lines = src.trim_start_matches('\u{feff}').lines().map(str::trim).peekable();
    let mut page = None;
    let mut regions = HashMap::new();
    let mut budget = 64_000_000;
    while let Some(name) = lines.next() {
        if name.is_empty() { continue; }
        let mut fields = Fields::new();
        while let Some((k, v)) = lines.peek().and_then(|line| line.split_once(':')) {
            fields.insert(k.trim(), v.trim());
            lines.next();
        }
        if page.is_none() || name.to_ascii_lowercase().ends_with(".png") && !fields.contains_key("xy") && !fields.contains_key("bounds") {
            let file = root.join(name).canonicalize().map_err(|e| format!("{name}: {e}"))?;
            if !file.starts_with(&root) || !file.is_file() { return Err(format!("atlas page outside atlas folder: {name}")); }
            let bytes = read_bytes(&file, 128 << 20)?;
            if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.len() < 26 { return Err(format!("not a PNG page: {name}")); }
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            if width as u64 * height as u64 > 32_000_000 { return Err("atlas PNG exceeds 32 megapixels".into()); }
            let mut png = Pixmap::decode_png(&bytes).map_err(|e| format!("{name}: {e}"))?;
            if let Some(size) = fields.get("size") {
                if coords(size)? != [width, height] { return Err(format!("atlas page size mismatch: {name}")); }
            }
            if fields.get("pma") == Some(&"true") {
                // The PNG decoder premultiplies. Undo that extra multiplication once.
                for pixel in png.pixels_mut() {
                    let c = pixel.demultiply();
                    let a = c.alpha();
                    *pixel = tiny_skia::PremultipliedColorU8::from_rgba(c.red().min(a), c.green().min(a), c.blue().min(a), a).unwrap();
                }
            }
            page = Some(png);
        } else if let Some(png) = &page {
            let region = region(png, &fields, &mut budget).map_err(|e| format!("{name}: {e}"))?;
            if regions.insert(name.to_owned(), region).is_some() { return Err(format!("duplicate atlas region: {name}")); }
        }
    }
    if regions.is_empty() { return Err("no regions in atlas".into()); }
    Ok(regions)
}
