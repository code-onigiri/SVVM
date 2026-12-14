use serde_json::Value;
use std::io::Read;

// Photoshop descriptors contain variable-length identifiers and nested lists.
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Result<&'a [u8], String> {
        let (data, rest) = self.0.split_at_checked(count).ok_or("Truncated GRD file")?;
        self.0 = rest;
        Ok(data)
    }
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.bytes(N)?.try_into().unwrap())
    }
    fn short(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.take()?))
    }
    fn int(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take()?))
    }
    fn id(&mut self) -> Result<&'a str, String> {
        let n = self.int()? as usize;
        std::str::from_utf8(self.bytes(if n == 0 { 4 } else { n })?).map_err(|e| e.to_string())
    }
    fn skip_name(&mut self) -> Result<(), String> {
        let n = self.int()? as usize;
        self.bytes(n.checked_mul(2).ok_or("Invalid GRD name")?)?;
        Ok(())
    }
    fn descriptor(&mut self, depth: usize) -> Result<Value, String> {
        self.skip_name()?;
        let class = self.id()?;
        let mut map = serde_json::Map::new();
        map.insert("_class".into(), class.into());
        for _ in 0..self.int()? {
            let key = self.id()?;
            map.insert(key.into(), self.value(depth + 1)?);
        }
        Ok(Value::Object(map))
    }
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 32 {
            return Err("GRD descriptor nesting too deep".into());
        }
        match &self.take::<4>()? {
            b"Objc" | b"GlbO" => return self.descriptor(depth),
            b"VlLs" => {
                let mut items = Vec::new();
                for _ in 0..self.int()? {
                    items.push(self.value(depth + 1)?);
                }
                return Ok(Value::Array(items));
            }
            b"doub" => return Ok(f64::from_be_bytes(self.take()?).into()),
            b"UntF" => {
                self.bytes(4)?;
                return Ok(f64::from_be_bytes(self.take()?).into());
            }
            b"long" => return Ok((self.int()? as i32).into()),
            b"bool" => {
                self.bytes(1)?;
            }
            b"TEXT" => self.skip_name()?,
            b"enum" => {
                self.id()?;
                self.id()?;
            }
            b"type" | b"GlbC" => {
                self.skip_name()?;
                self.id()?;
            }
            b"tdta" | b"alis" => {
                let n = self.int()?;
                self.bytes(n as usize)?;
            }
            b"obj " => {
                for _ in 0..self.int()? {
                    let kind = self.take::<4>()?;
                    if !matches!(&kind, b"Idnt" | b"indx") {
                        self.skip_name()?;
                        self.id()?;
                    }
                    match &kind {
                        b"prop" => {
                            self.id()?;
                        }
                        b"Clss" => {}
                        b"Enmr" => {
                            self.id()?;
                            self.id()?;
                        }
                        b"rele" | b"Idnt" | b"indx" => {
                            self.int()?;
                        }
                        b"name" => self.skip_name()?,
                        _ => return Err("Invalid GRD reference".into()),
                    }
                }
            }
            tag => {
                return Err(format!(
                    "Unsupported GRD field {}",
                    String::from_utf8_lossy(tag)
                ));
            }
        }
        Ok(Value::Null)
    }
}

type Stop<const N: usize> = (f32, f32, [f32; N]);
fn sample<const N: usize>(stops: &[Stop<N>], t: f32) -> [f32; N] {
    let i = stops.partition_point(|s| s.0 <= t);
    if i == 0 {
        return stops[0].2;
    }
    let (left, mid, a) = stops[i - 1];
    let Some(&(right, _, b)) = stops.get(i) else {
        return a;
    };
    let f = (t - left) / (right - left);
    let k = if f == 0. {
        0.
    } else if f <= mid {
        0.5 * f / mid
    } else {
        0.5 + 0.5 * (f - mid) / (1. - mid)
    };
    std::array::from_fn(|j| a[j] + (b[j] - a[j]) * k)
}
fn pixels(colors: &[Stop<3>], alpha: &[Stop<1>]) -> Result<Vec<(f32, u32)>, String> {
    if colors.is_empty() {
        return Err("GRD has no color stops".into());
    }
    Ok((0..256)
        .map(|i| {
            let t = i as f32 / 255.;
            let [r, g, b] = sample(colors, t);
            let a = if alpha.is_empty() {
                255.
            } else {
                sample(alpha, t)[0]
            };
            (t, u32::from_be_bytes([a, r, g, b].map(|v| v.round() as u8)))
        })
        .collect())
}
fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let [_, r, g, b] =
        crate::item_color_editor::hsv_color(h, s.clamp(0., 1.), v.clamp(0., 1.)).to_be_bytes();
    [r, g, b].map(f32::from)
}
fn lab(l: f32, a: f32, b: f32) -> [f32; 3] {
    let f = |t: f32| {
        if t > 6. / 29. {
            t.powi(3)
        } else {
            (t - 4. / 29.) / 7.787
        }
    };
    let fy = (l + 16.) / 116.;
    let (x, y, z) = (
        0.95047 * f(fy + a / 500.),
        f(fy),
        1.08883 * f(fy - b / 200.),
    );
    [
        3.2406 * x - 1.5372 * y - 0.4986 * z,
        -0.9689 * x + 1.8758 * y + 0.0415 * z,
        0.0557 * x - 0.204 * y + 1.057 * z,
    ]
    .map(|v| {
        255. * if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        }
    })
}
fn number(v: &Value, key: &str, fallback: f32) -> f32 {
    v[key].as_f64().map_or(fallback, |n| n as f32)
}
fn grd_desc(root: &Value, index: usize) -> Result<Vec<(f32, u32)>, String> {
    let list = root["GrdL"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("GRD has no gradients")?;
    let item = &list[index.min(list.len() - 1)];
    let gradient = item
        .get("Grad")
        .filter(|g| g.get("Clrs").is_some())
        .unwrap_or(item);
    let pos = |s: &Value| (number(s, "Lctn", 0.) / 4096., number(s, "Mdpn", 50.) / 100.);
    let mut colors = Vec::new();
    for stop in gradient["Clrs"].as_array().ok_or("Invalid GRD colors")? {
        let (x, mid) = pos(stop);
        let c = &stop["Clr "];
        let n = |key| number(c, key, 0.);
        let rgb = match c["_class"].as_str() {
            Some("RGBC") => [n("Rd  "), n("Grn "), n("Bl  ")],
            Some("Grsc") => [n("Gry ") * 2.55; 3],
            Some("HSBC") => hsv(n("H   ") / 360., n("Strt") / 100., n("Brgh") / 100.),
            Some("CMYC") => ["Cyn ", "Mgnt", "Ylw "]
                .map(|k| 255. * (1. - n(k) / 100.) * (1. - n("Blck") / 100.)),
            Some("LbCl") => lab(n("Lmnc"), n("A   "), n("B   ")),
            _ => [0.; 3],
        };
        colors.push((x, mid, rgb));
    }
    let mut alpha = Vec::new();
    for s in gradient["Trns"].as_array().into_iter().flatten() {
        let (x, mid) = pos(s);
        alpha.push((x, mid, [number(s, "Opct", 100.) * 2.55]));
    }
    pixels(&colors, &alpha)
}

pub(super) fn read(path: &str, index: usize) -> Result<Vec<(f32, u32)>, String> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut data))
        .map_err(|e| format!("{path}: {e}"))?;
    if data.len() as u64 > LIMIT {
        return Err("GRD exceeds 16 MiB".into());
    }
    parse(&data, index)
}
fn parse(data: &[u8], index: usize) -> Result<Vec<(f32, u32)>, String> {
    let mut r = Reader(data);
    if r.bytes(4)? != b"8BGR" {
        return Err("Invalid GRD signature".into());
    }
    if r.short()? >= 5 {
        r.int()?;
        return grd_desc(&r.descriptor(0)?, index);
    }
    if r.short()? == 0 {
        return Err("GRD has no gradients".into());
    }
    let name_len = r.short()?;
    r.bytes(name_len as usize)?;
    if r.short()? != 0 {
        return Err("Unsupported GRD gradient type".into());
    }
    r.int()?;
    let mut colors = Vec::new();
    for _ in 0..r.short()? {
        let x = r.int()? as f32 / 4096.;
        let mid = r.int()? as f32 / 100.;
        let model = r.short()?;
        let raw = [r.short()?, r.short()?, r.short()?, r.short()?];
        let [a, b, c, k] = raw.map(|v| v as f32 / 65535.);
        let rgb = match model {
            0 => [raw[0], raw[1], raw[2]].map(|v| (v >> 8) as f32),
            1 => hsv(a, b, c),
            2 => [a, b, c].map(|v| 255. * (1. - v) * (1. - k)),
            3 => lab(a * 100., b * 255. - 128., c * 255. - 128.),
            7 => [(raw[0] >> 8) as f32; 3],
            _ => [0.; 3],
        };
        colors.push((x, mid, rgb));
    }
    let mut alpha = Vec::new();
    for _ in 0..r.short()? {
        alpha.push((
            r.int()? as f32 / 4096.,
            r.int()? as f32 / 100.,
            [r.short()? as f32 / 257.],
        ));
    }
    pixels(&colors, &alpha)
}

#[test]
fn indexed_grd_reads_nested_descriptors_and_midpoints() {
    let mut file = b"8BGR\0\x05\0\0\0\x10".to_vec();
    let int = |n: u32| n.to_be_bytes();
    let object = |class: &[u8], count| [int(0).as_slice(), &int(0), class, &int(count)].concat();
    file.extend(object(b"null", 1));
    file.extend(b"\0\0\0\0GrdLVlLs");
    file.extend(int(2));
    for channel in [b"Rd  ", b"Bl  "] {
        file.extend(b"Objc");
        file.extend(object(b"Grdn", 1));
        file.extend(b"\0\0\0\0ClrsVlLs");
        file.extend(int(2));
        for i in [0, 1] {
            file.extend(b"Objc");
            file.extend(object(b"Clrt", 3));
            file.extend(b"\0\0\0\0Lctnlong");
            file.extend(int(4096 * i));
            file.extend(b"\0\0\0\0Mdpnlong");
            file.extend(int(25));
            file.extend(b"\0\0\0\0Clr Objc");
            file.extend(object(b"RGBC", 1));
            file.extend(int(0));
            file.extend(channel);
            file.extend(b"doub");
            file.extend((255. * i as f64).to_be_bytes());
        }
    }
    assert_eq!(parse(&file, 0).unwrap()[255].1, 0xffff0000);
    for index in [1, 99] {
        let gradient = parse(&file, index).unwrap();
        assert_eq!(gradient[255].1, 0xff0000ff);
        assert_eq!(gradient[64].1, 0xff000080);
    }
    file.pop();
    assert!(parse(&file, 0).is_err());
}
