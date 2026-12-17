use super::*;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "BackgroundImageEffect",
        "背景画像",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Zoom", "拡大率", 100., 0., 100000.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            anim("Top", "上", 0., 0., 100000.),
            anim("Bottom", "下", 0., 0., 100000.),
            anim("Left", "左", 0., 0., 100000.),
            anim("Right", "右", 0., 0., 100000.),
        ],
    )
    .file("FilePath"),
    spec(
        "TextureEffect",
        "テクスチャ",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Zoom", "拡大率", 100., 0., 100000.),
            anim("Rotation", "回転", 0., -100000., 100000.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            scalar("ContentOffset", "再生位置", 0., -100000., 100000.),
            flag("IsInverted", "反転", false),
        ],
    )
    .file("FilePath"),
    spec(
        "DisplacementMapEffect",
        "ディスプレイスメントマップ",
        "加工",
        &[
            choice("Mode", "モード", 0, &["Move", "Scale", "Rotate"]),
            anim("XScale", "変形X", 0., -100000., 100000.),
            anim("YScale", "変形Y", 0., -100000., 100000.),
            anim("Blur", "ぼかし", 10., 0., 250.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            scalar("ContentOffset", "再生位置", 0., -100000., 100000.),
            flag("IsPatternMapPreviewEnabled", "マップを表示", false),
            anim("ScaleX", "拡大X", 100., 10., 100000.),
            anim("ScaleY", "拡大Y", 100., 10., 100000.),
            anim("CenterX", "中心X", 0., -100000., 100000.),
            anim("CenterY", "中心Y", 0., -100000., 100000.),
            anim("Angle", "角度", 0., -100000., 100000.),
            anim("BrushX", "画像X", 0., -100000., 100000.),
            anim("BrushY", "画像Y", 0., -100000., 100000.),
            anim("BrushZoom", "画像拡大率", 100., 0., 100000.),
            anim("BrushAngle", "画像回転", 0., -100000., 100000.),
            anim("BrushAspect", "縦横比", 0., -100., 100.),
            flag("IsInverted", "画像反転", false),
            choice("ExtendModeX", "横方向", 1, &["Clamp", "Wrap", "Mirror"]),
            choice("ExtendModeY", "縦方向", 1, &["Clamp", "Wrap", "Mirror"]),
        ],
    )
    .file("FilePath"),
    spec(
        "InOutTransitionEffect",
        "場面切り替え",
        "加工",
        &[
            anim("Tolerance", "ぼかし", 3., -50., 450.),
            anim("Angle", "角度", 0., -100000., 100000.),
            flag("KeepAspect", "縦横比を維持", true),
            flag("IsFixedCoveringScale", "全体を覆う", false),
            flag("IsInEffect", "イン", true),
            flag("IsReversedInEffect", "イン反転", false),
            flag("IsOutEffect", "アウト", true),
            flag("IsReversedOutEffect", "アウト反転", false),
            scalar("EffectTimeSeconds", "効果時間", 1., 0., 100000.),
            choice(
                "EasingType",
                "イージング種別",
                0,
                &[
                    "Linear", "Sine", "Quad", "Cubic", "Quart", "Quint", "Expo", "Circ", "Back", "Elastic", "Bounce",
                    "Jump",
                ],
            ),
            choice("EasingMode", "イージングモード", 2, &["In", "Out", "InOut", "OutIn"]),
        ],
    )
    .file("File"),
];

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    if v.text().trim().is_empty() {
        return false;
    }
    let (media, width, height) = match v.media() {
        Ok(media) => media,
        Err(error) => {
            v.fail(error);
            return false;
        }
    };
    let id = v.seed;
    match v.id() {
        "BackgroundImageEffect" | "TextureEffect" => {
            let bg = v.id() == "BackgroundImageEffect";
            let (px, py) = if bg {
                (v.extent(7).max(v.extent(8)).ceil(), v.extent(5).max(v.extent(6)).ceil())
            } else { (0., 0.) };
            if px > 0. || py > 0. {
                write!(out, "format=rgba,pad=iw+2*{px}:ih+2*{py}:{px}:{py}:color=black@0,").unwrap();
            }
            // Sample the repeating source directly; never allocate a zoomed mosaic.
            let x = if !bg && v.on(6) { "W-X-1" } else { "X" };
            let angle = if bg { "0".into() } else { v.p(3) };
            let zoom = v.p(if bg { 3 } else { 2 });
            let setup = format!("st(0,{x}+0.5-{px}-({}));st(1,Y+0.5-{py}-({}));st(2,({angle})*PI/180);st(3,100/max(0.1,({zoom}))/{});", v.px(0), v.px(1), v.scale);
            write!(out,"format=rgba,split=3[base{id}][xsrc{id}][ysrc{id}];").unwrap();
            for (axis, coord, size, margin) in [
                ("x", "ld(0)*cos(ld(2))+ld(1)*sin(ld(2))", width, if bg { v.px(7) } else { "0".into() }),
                ("y", "ld(1)*cos(ld(2))-ld(0)*sin(ld(2))", height, if bg { v.px(5) } else { "0".into() }),
            ] {
                write!(out,"[{axis}src{id}]format=gray16le,geq=lum='{setup}mod(mod(floor(({coord})*ld(3)+({margin})/{}),{size})+{size},{size})':i=nearest[{axis}map{id}];",v.scale).unwrap();
            }
            write!(out,"{media},format=rgba[tile{id}];[tile{id}][xmap{id}][ymap{id}]remap=fill=black@0,format=rgba").unwrap();
            if bg {
                write!(out,",format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*({})/100*between(X,{px}-({}),W-1-{px}+({}))*between(Y,{py}-({}),H-1-{py}+({}))':i=nearest[trim{id}];[trim{id}][base{id}]overlay=format=rgb,",v.p(2),v.px(7),v.px(8),v.px(5),v.px(6)).unwrap();
                return px > 0. || py > 0.;
            }
            write!(out,",split[color{id}][mask{id}];[mask{id}]alphaextract[a{id}];[base{id}]alphaextract[b{id}];[a{id}][b{id}]blend=all_mode=multiply[alpha{id}];[color{id}][alpha{id}]alphamerge,").unwrap();
        }
        "DisplacementMapEffect" => {
            write!(
                out,
                "format=rgba,split[ref{id}][plane{id}];{media}[mapin{id}];[mapin{id}][ref{id}]scale=rw:rh,format=gray,"
            )
            .unwrap();
            if (12..20).any(|i| v.animated(i) || v.n(i) != v.effect.entry.spec.params[i].default) {
                let wrap = |s: &str, w: &str, i| match v.n(i) as u8 {
                    0 => format!("clip({s},0,{w}-1)"),
                    1 => format!("mod(mod({s},{w})+{w},{w})"),
                    _ => format!("{w}-1-abs(mod(mod({s},2*{w})+2*{w},2*{w})-{w}+1)"),
                };
                let flip = if v.on(17) { -1 } else { 1 };
                let x = wrap(
                    &format!("W/2+{flip}*(ld(5)*cos(ld(7))+ld(6)*sin(ld(7)))/max(0.001,ld(8)*(1-max(0,ld(9))))"),
                    "W",
                    18,
                );
                let y = wrap("H/2+(ld(6)*cos(ld(7))-ld(5)*sin(ld(7)))/max(0.001,ld(8)*(1+min(0,ld(9))))", "H", 19);
                write!(out,"geq=lum='st(5,X-W/2-({}));st(6,Y-H/2-({}));st(7,({})*PI/180);st(8,({})/100);st(9,({})/100);lum({x},{y})':i=nearest,",v.px(12),v.px(13),v.p(15),v.p(14),v.p(16)).unwrap();
            }
            if v.animated(3) {
                crate::export::animated_blur(out, id, 0, &v.px(3), "steps=2");
            } else if v.n(3) > 0. {
                write!(out, "gblur=sigma={}:steps=2,", v.px(3)).unwrap();
            }
            if v.on(6) {
                write!(out, "format=rgba[pattern{id}];[plane{id}]nullsink;[pattern{id}]null,").unwrap();
                return false;
            }
            let mode = match v.n(0) {
                0. => 0,
                1. => 1,
                2. => 2,
                mode => {
                    v.fail(format!("DisplacementMapEffect mode {mode} is unsupported"));
                    return false;
                }
            };
            let (x, y) = match mode {
                1 => (v.p(7), v.p(8)),
                2 => (v.p(11), String::new()),
                _ => (v.px(1), v.px(2)),
            };
            let [sx, sy] = coordinates(mode, &x, &y, &v.px(9), &v.px(10));
            write!(out, "format=gray16le,split[xsrc{id}][ysrc{id}];").unwrap();
            for (axis, coord) in [("x", sx), ("y", sy)] {
                write!(out,"[{axis}src{id}]geq=lum='st(9,(lum(X,Y)-32768)/32768);clip(round({coord}),0,65535)':i=nearest[{axis}map{id}];").unwrap();
            }
            write!(out, "[plane{id}][xmap{id}][ymap{id}]remap=fill=black@0,").unwrap();
        }
        "InOutTransitionEffect" => {
            let duration = v.n(8);
            if duration == 0. || (!v.on(4) && !v.on(6)) {
                return false;
            }
            let t = v.seconds();
            let enter = if v.on(4) { format!("clip({t}/{duration},0,1)") } else { "1".into() };
            let exit = if v.on(6) { format!("clip(({}-{t})/{duration},0,1)", v.duration) } else { "1".into() };
            let map = |invert| if invert { "255-lum(X,Y)" } else { "lum(X,Y)" };
            let threshold = format!("if(lte({enter},{exit}),{},{})", map(v.on(5)), map(v.on(7)));
            let tolerance = format!("(abs({})*2.55+1)", v.p(0));
            let angle = v.time(&v.p(1), "t");
            let progress =
                entrance::eased_remaining(&format!("min({enter},{exit})"), v.n(9) as usize, v.n(10) as usize);
            let scale = if !v.on(2) {
                "rw:rh"
            } else if v.on(3) {
                "rw:rh:force_original_aspect_ratio=increase"
            } else {
                "rw:rh:force_original_aspect_ratio=decrease"
            };
            write!(out,"format=rgba,split=3[base{id}][blank{id}][ref{id}];[blank{id}]colorchannelmixer=aa=0[clear{id}];{media},rotate='({angle})*PI/180'[map{id}];[map{id}][ref{id}]scale={scale},format=gray,geq=lum='clip(255*(0.5+((255+{tolerance})*(1-({progress}))-({threshold})-{tolerance}/2)/{tolerance}),0,255)'[cover{id}];[base{id}]split[orig{id}][canvas{id}];[canvas{id}]format=gray,lut=y=0[bg{id}];[bg{id}][cover{id}]overlay=x=(W-w)/2:y=(H-h)/2:format=auto,format=gray[mask{id}];[clear{id}][orig{id}][mask{id}]maskedmerge,").unwrap();
        }
        _ => unreachable!(),
    }
    false
}

// Inverse sampling shared by bitmap and noise maps. ld(9) is the signed map value.
pub(super) fn coordinates(mode: u8, x: &str, y: &str, cx: &str, cy: &str) -> [String; 2] {
    let (u, w) = (format!("(X-W/2-({cx}))"), format!("(Y-H/2-({cy}))"));
    match mode {
        1 => [
            format!("X-{u}+{u}/max(0.001,1+(({x})/100-1)*ld(9))"),
            format!("Y-{w}+{w}/max(0.001,1+(({y})/100-1)*ld(9))"),
        ],
        2 => {
            let a = format!("(({x})*ld(9)*PI/180)");
            [format!("X-{u}+{u}*cos({a})+{w}*sin({a})"), format!("Y-{w}-{u}*sin({a})+{w}*cos({a})")]
        }
        _ => [format!("X+({x})*ld(9)"), format!("Y+({y})*ld(9)")],
    }
}
const BRUSH_KEYS: [(&str, &str); 8] = [
    ("X", "BrushX"),
    ("Y", "BrushY"),
    ("Zoom", "BrushZoom"),
    ("Angle", "BrushAngle"),
    ("Aspect", "BrushAspect"),
    ("IsInverted", "IsInverted"),
    ("ExtendModeX", "ExtendModeX"),
    ("ExtendModeY", "ExtendModeY"),
];
pub(super) fn decode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id == "TextureEffect" {
        let seconds = fields.get("ContentOffset").map(parse_timespan).transpose()?.unwrap_or(0.);
        fields.insert("ContentOffset".into(), serde_json::Value::from(seconds));
    }
    if id == "DisplacementMapEffect" {
        let mode = displacement_mode(fields.get("Mode"))?;
        if let Some(transform) = fields.remove("Transform") {
            let ty = nested_property(&transform, "$type").and_then(serde_json::Value::as_str).unwrap_or("");
            let keys: &[&str] = match mode {
                "Move" if ty.contains("DisplacementMapMoveTransform") => &["XScale", "YScale"],
                "Scale" if ty.contains("DisplacementMapScaleTransform") => &["ScaleX", "ScaleY", "CenterX", "CenterY"],
                "Rotate" if ty.contains("DisplacementMapRotateTransform") => &["Angle", "CenterX", "CenterY"],
                _ => return Err("DisplacementMapEffect transform does not match mode".into()),
            };
            for key in keys {
                if let Some(value) = nested_property(&transform, key) {
                    fields.insert((*key).into(), value.clone());
                }
            }
        }
        if let Some(brush) = fields.remove("Brush") {
            let ty = nested_property(&brush, "Type").and_then(serde_json::Value::as_str).unwrap_or("");
            if !ty.contains("BitmapBrushPlugin") {
                return Err("DisplacementMapEffect only supports bitmap brushes".into());
            }
            let parameter =
                nested_property(&brush, "Parameter").ok_or("DisplacementMapEffect brush parameter is missing")?;
            let parameter_object =
                parameter.as_object().ok_or("DisplacementMapEffect brush parameter must be an object")?;
            for (key, field) in BRUSH_KEYS {
                if let Some(value) = parameter_object.get(key) {
                    fields.insert(field.into(), value.clone());
                }
            }
            let path = nested_property(parameter, "FilePath")
                .map_or(Ok(""), |v| if v.is_null() { Ok("") } else { v.as_str().ok_or("invalid brush FilePath") })?
                .to_owned();
            let rate = nested_property(parameter, "PlaybackRate")
                .map_or(Ok(100.), |v| v.as_f64().ok_or("invalid brush PlaybackRate"))?;
            let offset = nested_property(parameter, "ContentOffset").map(parse_timespan).transpose()?.unwrap_or(0.);
            fields.insert("FilePath".into(), serde_json::Value::String(path));
            fields.insert("PlaybackRate".into(), serde_json::Value::from(rate));
            fields.insert("ContentOffset".into(), serde_json::Value::from(offset));
        } else {
            fields.insert("FilePath".into(), serde_json::Value::String(String::new()));
            fields.insert("PlaybackRate".into(), serde_json::Value::from(100.));
            fields.insert("ContentOffset".into(), serde_json::Value::from(0.));
        }
    }
    Ok(())
}

fn displacement_mode(value: Option<&serde_json::Value>) -> Result<&'static str, String> {
    match value {
        None | Some(serde_json::Value::Null) => Ok("Move"),
        Some(serde_json::Value::Number(n)) => match n.as_u64() {
            Some(0) => Ok("Move"),
            Some(1) => Ok("Scale"),
            Some(2) => Ok("Rotate"),
            _ => Err(format!("DisplacementMapEffect mode {n} is unsupported")),
        },
        Some(serde_json::Value::String(mode)) => match mode.as_str() {
            "Move" => Ok("Move"),
            "Scale" => Ok("Scale"),
            "Rotate" => Ok("Rotate"),
            _ => Err(format!("DisplacementMapEffect mode {mode} is unsupported")),
        },
        Some(value) => Err(format!("DisplacementMapEffect mode {value} is unsupported")),
    }
}

pub(super) fn encode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id == "TextureEffect" {
        let seconds = fields.get("ContentOffset").and_then(serde_json::Value::as_f64).unwrap_or(0.);
        fields.insert("ContentOffset".into(), serde_json::Value::String(format_timespan(seconds)?));
    }
    if id != "DisplacementMapEffect" {
        return Ok(());
    }
    let mode = fields.get("Mode").and_then(serde_json::Value::as_str).unwrap_or("Move");
    let (ty, keys): (&str, &[&str]) = match mode {
        "Move" => ("DisplacementMapMoveTransform", &["XScale", "YScale"]),
        "Scale" => ("DisplacementMapScaleTransform", &["ScaleX", "ScaleY", "CenterX", "CenterY"]),
        "Rotate" => ("DisplacementMapRotateTransform", &["Angle", "CenterX", "CenterY"]),
        _ => return Err(format!("DisplacementMapEffect mode {mode} is unsupported")),
    };
    let mut transform = serde_json::Map::new();
    transform.insert(
        "$type".into(),
        serde_json::Value::String(format!("YukkuriMovieMaker.Project.Effects.{ty}, YukkuriMovieMaker")),
    );
    for key in keys {
        if let Some(value) = fields.remove(*key) {
            transform.insert((*key).into(), value);
        }
    }
    fields.insert("Transform".into(), serde_json::Value::Object(transform));
    for key in ["XScale", "YScale", "ScaleX", "ScaleY", "CenterX", "CenterY", "Angle"] {
        fields.remove(key);
    }
    let mut parameter = serde_json::Map::new();
    for (key, field) in BRUSH_KEYS {
        if let Some(value) = fields.remove(field) {
            parameter.insert(key.into(), value);
        }
    }
    let path = fields.remove("FilePath").unwrap_or_default();
    let rate = fields.get("PlaybackRate").and_then(serde_json::Value::as_f64).unwrap_or(100.);
    let offset = fields.get("ContentOffset").and_then(serde_json::Value::as_f64).unwrap_or(0.);
    parameter.insert(
        "$type".into(),
        serde_json::Value::String("YukkuriMovieMaker.Brush.BitmapBrushParameter, YukkuriMovieMaker".into()),
    );
    parameter.insert("FilePath".into(), path);
    parameter.insert("PlaybackRate".into(), serde_json::Value::from(rate));
    parameter.insert("ContentOffset".into(), serde_json::Value::String(format_timespan(offset)?));
    fields.insert(
        "Brush".into(),
        serde_json::json!({
            "Type": "YukkuriMovieMaker.Brush.BitmapBrushPlugin, YukkuriMovieMaker",
            "Parameter": parameter,
        }),
    );
    fields.remove("FilePath");
    fields.remove("PlaybackRate");
    fields.remove("ContentOffset");
    Ok(())
}

fn parse_timespan(value: &serde_json::Value) -> Result<f32, String> {
    if let Some(seconds) = value.as_f64() {
        return Ok(seconds as f32);
    }
    let text = value.as_str().ok_or("invalid ContentOffset TimeSpan")?;
    let (negative, text) = text.strip_prefix('-').map_or((false, text), |s| (true, s));
    let mut parts = text.split(':');
    let hour_part = parts.next().ok_or("invalid ContentOffset TimeSpan")?;
    let minute: f64 =
        parts.next().ok_or("invalid ContentOffset TimeSpan")?.parse().map_err(|_| "invalid ContentOffset TimeSpan")?;
    let second: f64 =
        parts.next().ok_or("invalid ContentOffset TimeSpan")?.parse().map_err(|_| "invalid ContentOffset TimeSpan")?;
    if parts.next().is_some() {
        return Err("invalid ContentOffset TimeSpan".into());
    }
    let (days, hour) = if let Some((days, hour)) = hour_part.split_once('.') {
        (days.parse::<f64>().map_err(|_| "invalid ContentOffset TimeSpan")?, hour)
    } else {
        (0., hour_part)
    };
    let hour: f64 = hour.parse().map_err(|_| "invalid ContentOffset TimeSpan")?;
    let value = days * 86400. + hour * 3600. + minute * 60. + second;
    if !value.is_finite() {
        return Err("invalid ContentOffset TimeSpan".into());
    }
    Ok((if negative { -value } else { value }) as f32)
}

fn format_timespan(seconds: f64) -> Result<String, String> {
    if !seconds.is_finite() {
        return Err("invalid ContentOffset seconds".into());
    }
    let ticks = (seconds * 10_000_000.).round() as i128;
    let negative = ticks < 0;
    let ticks = ticks.abs();
    let sec = ticks / 10_000_000;
    let days = sec / 86400;
    let hours = sec / 3600 % 24;
    let minutes = sec / 60 % 60;
    let seconds = sec % 60;
    let fraction = ticks % 10_000_000;
    Ok(format!("{}{days}.{:02}:{minutes:02}:{seconds:02}.{fraction:07}", if negative { "-" } else { "" }, hours))
}

fn nested_property<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => {
            map.get(key).or_else(|| map.values().find_map(|child| nested_property(child, key)))
        }
        serde_json::Value::Array(values) => values.iter().find_map(|child| nested_property(child, key)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, format_timespan, parse_timespan};

    #[test]
    fn content_offset_round_trips_days_and_negative_values() {
        for seconds in [93_784.5_f64, -1.25] {
            let encoded = format_timespan(seconds).unwrap();
            let decoded = parse_timespan(&serde_json::Value::String(encoded)).unwrap();
            assert!((f64::from(decoded) - seconds).abs() < 0.000001);
        }
    }

    #[test]
    fn displacement_map_rejects_unknown_modes() {
        let mut fields = serde_json::Map::from_iter([("Mode".into(), serde_json::json!("Perspective"))]);
        let error = decode("DisplacementMapEffect", &mut fields).unwrap_err();
        assert_eq!(error, "DisplacementMapEffect mode Perspective is unsupported");
    }
}
