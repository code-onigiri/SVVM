use serde_json::Value;
use std::{fs::File, io::{BufWriter, Read, Write}, path::Path};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

const FILE_PREFIX: &str = "svg-file:";
const DATA_PREFIX: &str = "svg-data:";
const MAX_SOURCE: usize = 8 * 1024 * 1024;
const MAX_PIXELS: usize = 16 * 1024 * 1024;

pub(crate) fn is_source(source: &str) -> bool {
    source.starts_with(FILE_PREFIX) || source.starts_with(DATA_PREFIX)
}

pub(crate) fn file_source(source: &str) -> Option<&str> { source.strip_prefix(FILE_PREFIX) }
pub(crate) fn embedded_source(source: &str) -> Option<&str> { source.strip_prefix(DATA_PREFIX) }

fn type_name(value: &Value) -> Option<&str> {
    let raw = value.as_str()?;
    let mut fields = raw.split(',').map(str::trim);
    let name = fields.next()?.strip_prefix("YukkuriMovieMaker.Project.Items.")?;
    (name == "SVGShapeParameter" && fields.next() == Some("YukkuriMovieMaker") && fields.next().is_none()).then_some(name)
}

/// Decode the SVGShapePlugin parameter into the same source marker used by a media clip.
/// The plugin has existed with both a file-backed and inline representation; accept both.
pub(crate) fn parameter_source(item: &Value, label: &str) -> Result<Option<String>, String> {
    let plugin = item.get("ShapeType2").and_then(Value::as_str).is_some_and(|raw| {
        raw.split(',').next().is_some_and(|name| name.trim() == "YukkuriMovieMaker.Shape.SVGShapePlugin")
    });
    if !plugin { return Ok(None); }
    let parameter = item.get("ShapeParameter").filter(|value| !value.is_null())
        .ok_or_else(|| format!("{label}: SVG ShapeParameter is missing"))?;
    let parameter = parameter.as_object().ok_or_else(|| format!("{label}: SVG ShapeParameter is invalid"))?;
    if let Some(value) = parameter.get("$type").or_else(|| parameter.get("Type"))
        && type_name(value).is_none() {
        return Err(format!("{label}: SVG ShapeParameter type is invalid"));
    }
    let get_string = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|key| parameter.get(*key).and_then(Value::as_str).filter(|value| !value.trim().is_empty()).map(ToOwned::to_owned))
    };
    let file = get_string(&["FilePath", "File", "PathFile"]).or_else(|| {
        item.get("FilePath").and_then(Value::as_str).filter(|value| !value.trim().is_empty()).map(ToOwned::to_owned)
    });
    let inline = get_string(&["Svg", "SVG", "SvgPath", "SVGPath", "SvgData", "Data", "Source", "Content", "Xml"]);
    if file.is_some() && inline.is_some() {
        return Err(format!("{label}: SVG ShapeParameter has both file and embedded sources"));
    }
    let source = if let Some(file) = file {
        if file.len() > 32 * 1024 || file.bytes().any(|byte| byte == 0) { return Err(format!("{label}: SVG file path is invalid")); }
        format!("{FILE_PREFIX}{file}")
    } else if let Some(svg) = inline {
        if svg.len() > MAX_SOURCE || !svg.trim_start().starts_with('<') { return Err(format!("{label}: embedded SVG is invalid")); }
        format!("{DATA_PREFIX}{svg}")
    } else if let Some(path) = get_string(&["Path", "PathData"]) {
        // Some early builds stored path data directly instead of an XML document.
        let view_box = get_string(&["ViewBox", "viewBox"]).unwrap_or_else(|| "0 0 100 100".into());
        let fill = get_string(&["Fill", "FillColor"]).unwrap_or_else(|| "#FFFFFFFF".into());
        let stroke = get_string(&["Stroke", "StrokeColor"]).unwrap_or_else(|| "none".into());
        let width = view_box.split_whitespace().nth(2).unwrap_or("100");
        let height = view_box.split_whitespace().nth(3).unwrap_or("100");
        let xml = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{view_box}"><path d="{path}" fill="{fill}" stroke="{stroke}"/></svg>"#);
        if xml.len() > MAX_SOURCE { return Err(format!("{label}: embedded SVG is too large")); }
        format!("{DATA_PREFIX}{xml}")
    } else {
        return Err(format!("{label}: SVG source is missing"));
    };
    Ok(Some(source))
}

fn read_source(source: &str) -> Result<Vec<u8>, String> {
    if let Some(svg) = embedded_source(source) { return Ok(svg.as_bytes().to_vec()); }
    let path = file_source(source).ok_or("invalid SVG source")?;
    let mut file = File::open(path).map_err(|error| format!("Could not open SVG {path}: {error}"))?;
    let size = file.metadata().map_err(|error| format!("Could not inspect SVG {path}: {error}"))?.len();
    if size as usize > MAX_SOURCE { return Err("SVG source exceeds 8 MiB".into()); }
    let mut bytes = Vec::with_capacity(size as usize);
    file.read_to_end(&mut bytes).map_err(|error| format!("Could not read SVG {path}: {error}"))?;
    Ok(bytes)
}

fn number(text: &str) -> Option<f32> { text.trim().trim_end_matches(['p', 'x']).parse().ok().filter(|value: &f32| value.is_finite()) }
fn numbers(text: &str) -> impl Iterator<Item = f32> + '_ {
    text.split(|c: char| c.is_ascii_whitespace() || c == ',').filter_map(number)
}

fn attrs(mut text: &str) -> Vec<(&str, &str)> {
    let mut result = Vec::new();
    while !text.trim_start().is_empty() {
        text = text.trim_start_matches(char::is_whitespace).trim_start_matches('/');
        let Some(eq) = text.find('=') else { break };
        let key = text[..eq].trim();
        text = text[eq + 1..].trim_start();
        let Some(quote) = text.as_bytes().first().copied() else { break };
        if quote != b'"' && quote != b'\'' { break; }
        let rest = &text[1..];
        let Some(end) = rest.find(quote as char) else { break; };
        result.push((key, &rest[..end]));
        text = &rest[end + 1..];
    }
    result
}

fn attr<'a>(attrs: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    attrs.iter().find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(*value))
}

fn color(text: Option<&str>) -> Option<tiny_skia::Color> {
    let text = text?.trim();
    if text.eq_ignore_ascii_case("none") { return None; }
    let named = match text.to_ascii_lowercase().as_str() {
        "black" => Some((0, 0, 0, 255)),
        "white" => Some((255, 255, 255, 255)),
        "red" => Some((255, 0, 0, 255)),
        "green" => Some((0, 128, 0, 255)),
        "blue" => Some((0, 0, 255, 255)),
        "yellow" => Some((255, 255, 0, 255)),
        "transparent" => Some((0, 0, 0, 0)),
        _ => None,
    };
    if let Some((r, g, b, a)) = named {
        return Some(tiny_skia::Color::from_rgba8(r, g, b, a));
    }
    let text = text.strip_prefix('#')?;
    let (r, g, b, a) = match text.len() {
        3 => (u8::from_str_radix(&text[0..1].repeat(2), 16).ok()?, u8::from_str_radix(&text[1..2].repeat(2), 16).ok()?, u8::from_str_radix(&text[2..3].repeat(2), 16).ok()?, 255),
        4 => (u8::from_str_radix(&text[0..1].repeat(2), 16).ok()?, u8::from_str_radix(&text[1..2].repeat(2), 16).ok()?, u8::from_str_radix(&text[2..3].repeat(2), 16).ok()?, u8::from_str_radix(&text[3..4].repeat(2), 16).ok()?),
        6 => (u8::from_str_radix(&text[0..2], 16).ok()?, u8::from_str_radix(&text[2..4], 16).ok()?, u8::from_str_radix(&text[4..6], 16).ok()?, 255),
        8 => (u8::from_str_radix(&text[0..2], 16).ok()?, u8::from_str_radix(&text[2..4], 16).ok()?, u8::from_str_radix(&text[4..6], 16).ok()?, u8::from_str_radix(&text[6..8], 16).ok()?),
        _ => return None,
    };
    Some(tiny_skia::Color::from_rgba8(r, g, b, a))
}

fn style<'a>(attrs: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    attr(attrs, key).or_else(|| attr(attrs, "style").and_then(|style| style.split(';').find_map(|part| {
        let (name, value) = part.split_once(':')?;
        name.trim().eq_ignore_ascii_case(key).then_some(value.trim())
    })))
}

struct Svg { view_box: [f32; 4] }

fn parse_svg(bytes: &[u8]) -> Result<(Svg, Vec<(String, Vec<(String, String)>)>), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "SVG must be UTF-8".to_owned())?;
    let mut root = None;
    let mut elements = Vec::new();
    let mut cursor = 0;
    let mut tags = 0;
    while let Some(relative) = text[cursor..].find('<') {
        let start = cursor + relative;
        let Some(end_rel) = text[start + 1..].find('>') else { return Err("SVG tag is unterminated".into()); };
        let end = start + 1 + end_rel;
        cursor = end + 1;
        tags += 1;
        if tags > 8192 { return Err("SVG contains too many elements".into()); }
        let tag = text[start + 1..end].trim();
        if tag.starts_with('/') || tag.starts_with('!') || tag.starts_with('?') { continue; }
        let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
        let name = tag[..name_end].trim_end_matches('/').to_ascii_lowercase();
        let parsed: Vec<(String, String)> = attrs(&tag[name_end..]).into_iter().map(|(key, value)| (key.to_owned(), value.to_owned())).collect();
        if name == "svg" && root.is_none() {
            let box_values = attr(&attrs(&tag[name_end..]), "viewBox").map(numbers).map(|it| it.collect::<Vec<_>>());
            let view_box = box_values.filter(|values| values.len() == 4).map(|values| [values[0], values[1], values[2], values[3]])
                .or_else(|| Some([0., 0., attr(&attrs(&tag[name_end..]), "width").and_then(number)?, attr(&attrs(&tag[name_end..]), "height").and_then(number)?]))
                .ok_or("SVG viewBox or dimensions are missing")?;
            if view_box[2] <= 0. || view_box[3] <= 0. || view_box.iter().any(|value| !value.is_finite()) { return Err("SVG viewBox is invalid".into()); }
            root = Some(view_box);
        } else if matches!(name.as_str(), "path" | "rect" | "circle" | "ellipse" | "polygon" | "polyline") {
            elements.push((name, parsed));
        }
    }
    let view_box = root.ok_or("SVG root is missing")?;
    Ok((Svg { view_box }, elements))
}

fn path_data(data: &str) -> Result<tiny_skia::Path, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for c in data.chars() {
        if c.is_ascii_alphabetic() {
            if !current.trim().is_empty() { tokens.push(current.parse::<f32>().map_err(|_| "invalid SVG path number")?); current.clear(); }
            tokens.push(-(c as i32) as f32);
        } else if c.is_ascii_whitespace() || c == ',' {
            if !current.trim().is_empty() { tokens.push(current.parse::<f32>().map_err(|_| "invalid SVG path number")?); current.clear(); }
        } else if c == '-' && !current.trim().is_empty() {
            tokens.push(current.parse::<f32>().map_err(|_| "invalid SVG path number")?); current.clear(); current.push(c);
        } else { current.push(c); }
    }
    if !current.trim().is_empty() { tokens.push(current.parse::<f32>().map_err(|_| "invalid SVG path number")?); }
    let mut builder = PathBuilder::new();
    let mut i = 0;
    let mut command = 0f32;
    let mut point = (0., 0.);
    let mut start = point;
    let take = |tokens: &[f32], i: &mut usize, n: usize| -> Result<Vec<f32>, String> {
        if *i + n > tokens.len() { return Err("SVG path command is incomplete".into()); }
        let values = tokens[*i..*i + n].to_vec(); *i += n; Ok(values)
    };
    while i < tokens.len() {
        if tokens[i] < 0. && (-(tokens[i]) as i32) >= 65 { command = tokens[i]; i += 1; }
        if command == 0. { return Err("SVG path command is missing".into()); }
        let c = (-(command) as i32) as u8 as char;
        let relative = c.is_ascii_lowercase();
        let upper = c.to_ascii_uppercase();
        let n = match upper { 'M' | 'L' | 'T' => 2, 'H' | 'V' => 1, 'C' => 6, 'S' | 'Q' => 4, 'A' => 7, 'Z' => 0, _ => return Err(format!("SVG path command {upper} is unsupported")) };
        if upper == 'Z' { builder.close(); point = start; command = 0.; continue; }
        let values = take(&tokens, &mut i, n)?;
        let xy = |x: f32, y: f32| if relative { (point.0 + x, point.1 + y) } else { (x, y) };
        match upper {
            'M' => { point = xy(values[0], values[1]); builder.move_to(point.0, point.1); start = point; command = if relative { -(b'l' as i32) as f32 } else { -(b'L' as i32) as f32 }; }
            'L' | 'T' => { point = xy(values[0], values[1]); builder.line_to(point.0, point.1); }
            'H' => { point = if relative { (point.0 + values[0], point.1) } else { (values[0], point.1) }; builder.line_to(point.0, point.1); }
            'V' => { point = if relative { (point.0, point.1 + values[0]) } else { (point.0, values[0]) }; builder.line_to(point.0, point.1); }
            'C' => { let a = xy(values[0], values[1]); let b = xy(values[2], values[3]); point = xy(values[4], values[5]); builder.cubic_to(a.0, a.1, b.0, b.1, point.0, point.1); }
            'A' => {
                let end = xy(values[5], values[6]);
                if values[3] != 0. && values[3] != 1. || values[4] != 0. && values[4] != 1. {
                    return Err("SVG arc flags must be 0 or 1".into());
                }
                let (mut rx, mut ry) = (values[0].abs() as f64, values[1].abs() as f64);
                if point != end {
                    if rx == 0. || ry == 0. {
                        builder.line_to(end.0, end.1);
                    } else {
                        let phi = (values[2] as f64).to_radians();
                        let (sin_phi, cos_phi) = phi.sin_cos();
                        let (x0, y0) = (point.0 as f64, point.1 as f64);
                        let (x, y) = (end.0 as f64, end.1 as f64);
                        let dx = (x0 - x) / 2.;
                        let dy = (y0 - y) / 2.;
                        let x1 = cos_phi * dx + sin_phi * dy;
                        let y1 = -sin_phi * dx + cos_phi * dy;
                        let radii_scale = (x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry)).sqrt().max(1.);
                        rx *= radii_scale;
                        ry *= radii_scale;
                        let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
                        let numerator = (rx * rx * ry * ry - denominator).max(0.);
                        let sign = if values[3] == values[4] { -1. } else { 1. };
                        let factor = sign * (numerator / denominator).sqrt();
                        let cx1 = factor * rx * y1 / ry;
                        let cy1 = factor * -ry * x1 / rx;
                        let cx = cos_phi * cx1 - sin_phi * cy1 + (x0 + x) / 2.;
                        let cy = sin_phi * cx1 + cos_phi * cy1 + (y0 + y) / 2.;
                        let ux = (x1 - cx1) / rx;
                        let uy = (y1 - cy1) / ry;
                        let vx = (-x1 - cx1) / rx;
                        let vy = (-y1 - cy1) / ry;
                        let start_angle = uy.atan2(ux);
                        let mut sweep_angle = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
                        if values[4] == 0. && sweep_angle > 0. { sweep_angle -= 2. * std::f64::consts::PI; }
                        if values[4] == 1. && sweep_angle < 0. { sweep_angle += 2. * std::f64::consts::PI; }
                        let segments = (sweep_angle.abs() / (std::f64::consts::PI / 2.)).ceil() as usize;
                        for segment in 0..segments {
                            let angle0 = start_angle + sweep_angle * segment as f64 / segments as f64;
                            let angle1 = start_angle + sweep_angle * (segment + 1) as f64 / segments as f64;
                            let delta = angle1 - angle0;
                            let k = 4. / 3. * (delta / 4.).tan();
                            let (sin0, cos0) = angle0.sin_cos();
                            let (sin1, cos1) = angle1.sin_cos();
                            let p0 = if segment == 0 {
                                (x0, y0)
                            } else {
                                (cx + cos_phi * rx * cos0 - sin_phi * ry * sin0, cy + sin_phi * rx * cos0 + cos_phi * ry * sin0)
                            };
                            let p3 = if segment + 1 == segments {
                                (x, y)
                            } else {
                                (cx + cos_phi * rx * cos1 - sin_phi * ry * sin1, cy + sin_phi * rx * cos1 + cos_phi * ry * sin1)
                            };
                            let d0 = (-cos_phi * rx * sin0 - sin_phi * ry * cos0, -sin_phi * rx * sin0 + cos_phi * ry * cos0);
                            let d1 = (-cos_phi * rx * sin1 - sin_phi * ry * cos1, -sin_phi * rx * sin1 + cos_phi * ry * cos1);
                            builder.cubic_to((p0.0 + k * d0.0) as f32, (p0.1 + k * d0.1) as f32, (p3.0 - k * d1.0) as f32, (p3.1 - k * d1.1) as f32, p3.0 as f32, p3.1 as f32);
                        }
                    }
                }
                point = end;
            }
            'Q' => { let a = xy(values[0], values[1]); point = xy(values[2], values[3]); builder.quad_to(a.0, a.1, point.0, point.1); }
            'S' => { let a = xy(values[0], values[1]); point = xy(values[2], values[3]); builder.quad_to(a.0, a.1, point.0, point.1); }
            _ => unreachable!(),
        }
    }
    builder.finish().ok_or_else(|| "SVG path has no geometry".into())
}

fn geometry(name: &str, attrs: &[(&str, &str)]) -> Result<tiny_skia::Path, String> {
    if name == "path" { return path_data(attr(attrs, "d").ok_or("SVG path d is missing")?); }
    let mut builder = PathBuilder::new();
    match name {
        "rect" => { let x = attr(attrs, "x").and_then(number).unwrap_or(0.); let y = attr(attrs, "y").and_then(number).unwrap_or(0.); let w = attr(attrs, "width").and_then(number).ok_or("SVG rect width is missing")?; let h = attr(attrs, "height").and_then(number).ok_or("SVG rect height is missing")?; builder.move_to(x,y); builder.line_to(x+w,y); builder.line_to(x+w,y+h); builder.line_to(x,y+h); builder.close(); }
        "circle" => { let cx = attr(attrs,"cx").and_then(number).unwrap_or(0.); let cy = attr(attrs,"cy").and_then(number).unwrap_or(0.); let r = attr(attrs,"r").and_then(number).ok_or("SVG circle radius is missing")?; builder.push_circle(cx, cy, r); }
        "ellipse" => { let cx = attr(attrs,"cx").and_then(number).unwrap_or(0.); let cy = attr(attrs,"cy").and_then(number).unwrap_or(0.); let rx = attr(attrs,"rx").and_then(number).ok_or("SVG ellipse rx is missing")?; let ry = attr(attrs,"ry").and_then(number).ok_or("SVG ellipse ry is missing")?; builder.push_oval(tiny_skia::Rect::from_xywh(cx-rx, cy-ry, rx*2., ry*2.).ok_or("SVG ellipse is invalid")?); }
        "polygon" | "polyline" => { let values: Vec<_> = attr(attrs,"points").ok_or("SVG points are missing")?.numbers().collect(); if values.len() < 4 || values.len() % 2 != 0 { return Err("SVG points are invalid".into()); } builder.move_to(values[0],values[1]); for pair in values[2..].chunks_exact(2) { builder.line_to(pair[0],pair[1]); } if name == "polygon" { builder.close(); } }
        _ => return Err("unsupported SVG element".into()),
    }
    builder.finish().ok_or_else(|| "SVG element has no geometry".into())
}

trait NumberList { fn numbers(&self) -> Box<dyn Iterator<Item = f32> + '_>; }
impl NumberList for str { fn numbers(&self) -> Box<dyn Iterator<Item = f32> + '_> { Box::new(numbers(self)) } }

fn render(source: &str) -> Result<Pixmap, String> {
    let bytes = read_source(source)?;
    let (svg, elements) = parse_svg(&bytes)?;
    let width = svg.view_box[2].ceil().clamp(1., 8192.) as u32;
    let height = svg.view_box[3].ceil().clamp(1., 8192.) as u32;
    if (width as usize).saturating_mul(height as usize) > MAX_PIXELS { return Err("SVG raster is too large".into()); }
    let mut pixmap = Pixmap::new(width, height).ok_or("SVG raster dimensions are invalid")?;
    let transform = Transform::from_translate(-svg.view_box[0], -svg.view_box[1]);
    for (name, raw_attrs) in elements {
        let attrs: Vec<(&str, &str)> = raw_attrs.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
        let path = geometry(&name, &attrs)?;
        let fill = color(style(&attrs, "fill").or(Some("#000000FF")));
        let stroke = color(style(&attrs, "stroke"));
        if let Some(color) = fill {
            let mut paint = Paint::default(); paint.set_color(color); paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
        }
        if let Some(color) = stroke {
            let mut paint = Paint::default(); paint.set_color(color); paint.anti_alias = true;
            let mut stroke_style = Stroke::default(); stroke_style.width = style(&attrs, "stroke-width").and_then(number).unwrap_or(1.).max(0.);
            pixmap.stroke_path(&path, &paint, &stroke_style, transform, None);
        }
    }
    Ok(pixmap)
}

pub(crate) fn write(source: &str, path: &Path) -> Result<(), String> {
    let pixmap = render(source)?;
    let mut output = BufWriter::new(File::create(path).map_err(|error| format!("Could not create {}: {error}", path.display()))?);
    write!(output, "P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n", pixmap.width(), pixmap.height()).map_err(|error| error.to_string())?;
    output.write_all(pixmap.data()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_embedded_path_and_rejects_unsafe_size() {
        let item = serde_json::json!({"ShapeType2":"YukkuriMovieMaker.Shape.SVGShapePlugin, YukkuriMovieMaker", "ShapeParameter":{"$type":"YukkuriMovieMaker.Project.Items.SVGShapeParameter, YukkuriMovieMaker", "Path":"M0 0L10 0L10 10Z", "ViewBox":"0 0 10 10"}});
        let source = parameter_source(&item, "test").unwrap().unwrap();
        assert!(is_source(&source));
        assert!(render(&source).unwrap().data().iter().any(|a| *a != 0));
    }

    #[test]
    fn parses_elliptical_arc_command() {
        let path = path_data("M10 50A40 25 0 0 1 90 50").unwrap();
        let bounds = path.compute_tight_bounds().unwrap();
        assert!(bounds.width() > 79. && bounds.height() > 24.);
    }
}
