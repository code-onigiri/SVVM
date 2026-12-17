use super::*;
use serde_json::{Map, Value, json};
mod grd;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "ChromaKeyEffect2",
        "クロマキー",
        "色",
        &[
            choice("DistanceMode", "色空間", 2, &["RGB", "YUV", "YUVIgnoreLuma", "CIEDE2000", "ColorDifference"]),
            anim("Threshold2", "しきい値", 30., 0., 100.),
            anim("Smoothness", "滑らかさ", 2., 0., 100.),
            anim("Despill", "スピル抑制", 0., 0., 200.),
            flag("IsInvert", "反転", false),
        ],
    )
    .color("KeyColor", 0xff00ff00),
    spec(
        "GradientEffect",
        "グラデーション",
        "色",
        &[
            choice("GradientType", "種類", 0, &["Linear", "Round", "Square", "Convex"]),
            choice("CoordinateMode", "単位", 0, &["Pixel", "Relative"]),
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Size", "サイズ", 100., 0., 100000.),
            anim("Rotation", "角度", 0., -100000., 100000.),
            choice("ExtendMode", "範囲外", 0, &["Clamp", "Wrap", "Mirror"]),
            scalar("Blend", "合成", 0., 0., 120.),
        ],
    )
    .color("ColorFrom", 0xff000000)
    .color2("ColorTo", 0xffffffff)
    .text("Stops"),
    spec(
        "GradientMapEffect",
        "グラデーションマップ",
        "色",
        &[
            anim("Opacity", "不透明度", 100., 0., 100.),
            scalar("BlendMode", "合成モード", 0., 0., 120.),
            scalar("GradientIndex", "グラデーション番号", 0., 0., 10000.),
            flag("IsHorizontal", "横方向", true),
        ],
    )
    .color("ColorFrom", 0xff000000)
    .color2("ColorTo", 0xffffffff)
    .file("GradientFilePath"),
];

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    match v.id() {
        "ChromaKeyEffect2" => {
            let (kr, kg, kb) = rgb(v.color());
            let (kr, kg, kb) = (kr as f32, kg as f32, kb as f32);
            let d = match v.n(0) as u32 {
                0 => format!("hypot(hypot(r(X,Y)-{kr},g(X,Y)-{kg}),b(X,Y)-{kb})/441.673"),
                1 => format!(
                    "hypot(hypot((r(X,Y)-{kr})*0.299+(g(X,Y)-{kg})*0.587+(b(X,Y)-{kb})*0.114,(r(X,Y)-{kr})*-0.14713+(g(X,Y)-{kg})*-0.28886+(b(X,Y)-{kb})*0.436),(r(X,Y)-{kr})*0.615+(g(X,Y)-{kg})*-0.51499+(b(X,Y)-{kb})*-0.10001)/441.673"
                ),
                2 => format!(
                    "hypot((r(X,Y)-{kr})*-0.14713+(g(X,Y)-{kg})*-0.28886+(b(X,Y)-{kb})*0.436,(r(X,Y)-{kr})*0.615+(g(X,Y)-{kg})*-0.51499+(b(X,Y)-{kb})*-0.10001)/441.673"
                ),
                3 => ciede2000_expr(kr, kg, kb),
                _ => lab_delta_expr(kr, kg, kb),
            };
            let t = v.p(1);
            let s = v.p(2);
            let despill = v.p(3);
            let inv = if v.on(4) { "1-" } else { "" };
            write!(out,"format=gbrap,geq=r='r(X,Y)':g='clip(g(X,Y)-({despill})/200*max(g(X,Y)-max(r(X,Y),b(X,Y)),0)*(1-clip(({d})-({t})/100,0,1)),0,255)':b='b(X,Y)':a='alpha(X,Y)*({inv}clip((({d})-({t})/100)/(max(({s})/100,0.0001)),0,1))':i=nearest,").unwrap();
        }
        "GradientMapEffect" => {
            if !v.animated(0) && v.n(0) == 0. { return false; }
            let Some(blend) = crate::blend::Blend::decode(Some(&json!(v.n(1) as i64))) else {
                v.fail("Unknown gradient map blend mode");
                return false;
            };
            let stops = if v.text().is_empty() {
                gradient_stops(v.effect.stops(), v.color(), v.color2())
            } else {
                image_stops(v.text(), v.on(3), v.n(2) as usize)
            };
            let stops = match stops { Ok(stops) => stops, Err(e) => { v.fail(e); return false; } };
            let id = v.seed;
            let base = format!("gmb{id}");
            let mapped = format!("gms{id}");
            let mixed = format!("gmm{id}");
            if !blend.is_normal() {
                write!(out, "format=rgba,split=3[{base}][orig{id}][src{id}];[src{id}]").unwrap();
            }
            out.push_str("format=gbrap,geq=");
            let alpha = interpolate(&stops, 0);
            for (i, ch) in ["r","g","b"].iter().enumerate() {
                let color = interpolate(&stops, i+1);
                let opacity = if blend.is_normal() { v.p(0) } else { "100".into() };
                write!(out,"{ch}='st(8,(0.299*r(X,Y)+0.587*g(X,Y)+0.114*b(X,Y))/255);\
                    lerp({ch}(X,Y),{color},({alpha})*({opacity})/25500)':").unwrap();
            }
            out.push_str("a='alpha(X,Y)':i=nearest,");
            if !blend.is_normal() {
                let mut graph = Vec::new();
                blend.composite(&mut graph, &base, &mapped, &mixed, true);
                write!(out, "format=rgba[{mapped}];{};[orig{id}]format=gbrap[old{id}];[{mixed}]format=gbrap[new{id}];\
                    [old{id}][new{id}]blend=all_expr='lerp(A,B,({})/100)':shortest=1,", graph.join(";"), v.p(0)).unwrap();
            }
        }
        "GradientEffect" => {
            if !v.animated(4) && v.n(4) == 0. {
                return false;
            }
            let Some(blend) = crate::blend::Blend::decode(Some(&json!(v.n(8) as i64))) else {
                v.fail("Unknown gradient blend mode");
                return false;
            };
            if !blend.is_normal() {
                out.push_str("format=rgba,split[gradient_base][gradient_color];[gradient_color]");
            }
            let stops = match gradient_stops(v.text(), v.color(), v.color2()) {
                Ok(stops) => stops,
                Err(error) => {
                    v.fail(&error);
                    return false;
                }
            };
            let cx = if v.n(1) == 0. { format!("({}+W/2)", v.px(2)) } else { format!("(W/2+({})*W/200)", v.p(2)) };
            let cy = if v.n(1) == 0. { format!("({}+H/2)", v.px(3)) } else { format!("(H/2+({})*H/200)", v.p(3)) };
            let angle = v.p(6);
            let size =
                if v.on(1) { format!("max(0.001,({})*W/100)", v.p(5)) } else { format!("max(0.001,{})", v.px(5)) };
            let axis = format!("((X-{cx})*cos(({angle})*PI/180)+(Y-{cy})*sin(({angle})*PI/180))");
            let t = match v.n(0) as usize {
                0 => format!("(({axis})/({size})+0.5)"),
                1 => format!("(hypot(X-{cx},Y-{cy})/({size}))"),
                2 => format!("(max(abs(X-{cx}),abs(Y-{cy}))/({size}))"),
                _ => format!("(1-hypot(X-{cx},Y-{cy})/({size}))"),
            };
            let t = match v.n(7) as usize {
                1 => format!("({t}-floor({t}))"),
                2 => format!("(1-abs(mod(abs({t}),2)-1))"),
                _ => format!("clip({t},0,1)"),
            };
            out.push_str("format=gbrap,geq=");
            let alpha = interpolate(&stops, 0);
            for (i, channel) in ["r", "g", "b"].into_iter().enumerate() {
                let color = interpolate(&stops, i + 1);
                write!(
                    out,
                    "{channel}='st(8,{t});st(9,({})*({alpha})/25500);{channel}(X,Y)*(1-ld(9))+({color})*ld(9)':",
                    v.p(4)
                )
                .unwrap();
            }
            out.push_str("a='alpha(X,Y)':i=nearest,");
            if !blend.is_normal() {
                let mut graph = Vec::new();
                blend.composite(&mut graph, "gradient_base", "gradient_src", "gradient_mix", true);
                write!(out, "format=rgba[gradient_src];{};[gradient_mix]null,", graph.join(";")).unwrap();
            }
        }
        _ => unreachable!(),
    }
    false
}

pub(super) fn decode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if noise::is_noise(id) { noise::codec::decode(id, fields)?; }
    if matches!(id, "NoiseDisplacementMapEffect" | "NoiseColorShiftEffect") {
        if let Some(value) = fields.remove("Transform") {
            let Value::Object(mut transform) = value else { return Err(format!("{id}: Transform must be an object")) };
            let ty = match transform.remove("$type") {
                Some(Value::String(ty)) => ty,
                None => return Err(format!("{id}: Transform.$type is missing")),
                Some(value) => return Err(format!("{id}: Transform.$type must be text, got {value}")),
            };
            let (mode, keys): (&str, &[&str]) = if ty.ends_with("DisplacementMapMoveTransform, YukkuriMovieMaker") {
                ("Move", &["XScale", "YScale"])
            } else if ty.ends_with("DisplacementMapScaleTransform, YukkuriMovieMaker") {
                ("Scale", &["ScaleX", "ScaleY"])
            } else if ty.ends_with("DisplacementMapRotateTransform, YukkuriMovieMaker") {
                ("Rotate", &["Angle"])
            } else {
                return Err(format!("{id}: unsupported Transform type {ty}"));
            };
            let mode_index = match mode {
                "Move" => 0.,
                "Scale" => 1.,
                _ => 2.,
            };
            if let Some(value) = fields.get("Mode") {
                let matches = value.as_str() == Some(mode) || value.as_f64() == Some(mode_index);
                if !matches {
                    return Err(format!("{id}: Transform type {ty} does not match Mode {value}"));
                }
            }
            fields.entry("Mode").or_insert_with(|| json!(mode));
            for (index, key) in keys.iter().enumerate() {
                if let Some(value) = transform.remove(*key) {
                    fields.insert(if index == 0 { "XScale" } else { "YScale" }.into(), value);
                }
            }
            if mode != "Move" {
                for key in ["CenterX", "CenterY"] {
                    if let Some(value) = transform.remove(key) {
                        fields.insert(key.into(), value);
                    }
                }
            }
            if let Some(key) = transform.keys().next() {
                return Err(format!("{id}: Transform type {ty} has unsupported field {key}"));
            }
        }
    }
    if id == "GradientEffect" {
        if let Some(value) = fields.remove("Stops") {
            let stops = read_stops(&value)?;
            fields.insert("ColorFrom".into(), json!(format!("#{:08X}", stops[0].1)));
            fields.insert("ColorTo".into(), json!(format!("#{:08X}", stops.last().unwrap().1)));
            fields.insert("Stops".into(), json!(stop_text(&stops)));
        }
    }
    Ok(())
}

pub(super) fn encode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if noise::is_noise(id) { noise::codec::encode(id, fields)?; }
    if matches!(id, "NoiseDisplacementMapEffect" | "NoiseColorShiftEffect") {
        let mode = fields.get("Mode").and_then(Value::as_str).unwrap_or("Move").to_owned();
        let x = fields.remove("XScale").unwrap();
        let y = fields.remove("YScale").unwrap();
        let mut value = match mode.as_str() {
            "Move" => json!({"XScale":x,"YScale":y}),
            "Scale" => json!({"ScaleX":x,"ScaleY":y}),
            "Rotate" => json!({"Angle":x}),
            _ => return Err("Invalid displacement mode".into()),
        };
        for key in ["CenterX", "CenterY"] {
            let n = fields.remove(key).unwrap();
            if mode != "Move" {
                value[key] = n;
            }
        }
        value["$type"] =
            json!(format!("YukkuriMovieMaker.Project.Effects.DisplacementMap{mode}Transform, YukkuriMovieMaker"));
        fields.insert("Transform".into(), value);
    }
    if id == "GradientEffect" {
        let from =
            crate::ymmp::parse_argb(&fields.remove("ColorFrom").unwrap()).ok_or("Invalid gradient start color")?;
        let to = crate::ymmp::parse_argb(&fields.remove("ColorTo").unwrap()).ok_or("Invalid gradient end color")?;
        let raw = fields.remove("Stops").unwrap();
        let stops = gradient_stops(raw.as_str().ok_or("Invalid gradient data")?, from, to)?;
        fields.insert("Stops".into(), stop_array(&stops));
    }
    Ok(())
}

fn image_stops(path: &str, horizontal: bool, index: usize) -> Result<Vec<(f32,u32)>, String> {
    if path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("grd")) {
        return grd::read(path, index);
    }
    let scale = if horizontal { "scale=256:1" } else { "scale=1:256" };
    let output = std::process::Command::new("ffmpeg")
        .args(["-v","error","-nostdin","-protocol_whitelist","file,pipe","-i",path,
            "-vf",scale,"-frames:v","1","-pix_fmt","rgba","-f","rawvideo","pipe:1"])
        .output().map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.len() != 1024 {
        return Err(format!("グラデーション画像を開けません: {path}"));
    }
    Ok(output.stdout.chunks_exact(4).enumerate().map(|(i,c)| {
        (i as f32 / 255., u32::from_be_bytes([c[3],c[0],c[1],c[2]]))
    }).collect())
}

pub(super) fn read_stops(value: &Value) -> Result<Vec<(f32, u32)>, String> {
    let array = value.as_array().filter(|a| (2..=128).contains(&a.len())).ok_or("Gradient requires 2–128 stops")?;
    let mut stops = Vec::with_capacity(array.len());
    for stop in array {
        let offset = stop["Offset"].as_f64().filter(|v| (0.0..=1.0).contains(v)).ok_or("Invalid gradient offset")?;
        let color = crate::ymmp::parse_argb(&stop["Color"]).ok_or("Invalid gradient color")?;
        stops.push((offset as f32, color));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(stops)
}

pub(super) fn stop_array(stops: &[(f32, u32)]) -> Value {
    Value::Array(stops.iter().map(|(offset, color)| json!({"Offset":offset,"Color":format!("#{color:08X}")})).collect())
}

pub(crate) fn stop_text(stops: &[(f32, u32)]) -> String {
    if matches!(stops, [(0., _), (1., _)]) { String::new() } else { stop_array(stops).to_string() }
}

pub(crate) fn gradient_stops(text: &str, from: u32, to: u32) -> Result<Vec<(f32, u32)>, String> {
    if text.is_empty() {
        return Ok(vec![(0., from), (1., to)]);
    }
    let mut stops = read_stops(&serde_json::from_str(text).map_err(|e| format!("Gradient stops: {e}"))?)?;
    stops.first_mut().unwrap().1 = from;
    stops.last_mut().unwrap().1 = to;
    Ok(stops)
}

fn interpolate(stops: &[(f32, u32)], channel: usize) -> String {
    let c = |i: usize| stops[i].1.to_be_bytes()[channel];
    if stops.len() == 1 {
        return c(0).to_string();
    }
    if stops.len() == 2 {
        let (a, b) = (stops[0].0, stops[1].0);
        if a == b {
            return format!("if(lt(ld(8),{a}),{},{})", c(0), c(1));
        }
        return format!("lerp({},{},clip((ld(8)-{a})/{},0,1))", c(0), c(1), b - a);
    }
    let m = stops.len() / 2;
    format!("if(lt(ld(8),{}),{},{})", stops[m].0, interpolate(&stops[..=m], channel), interpolate(&stops[m..], channel))
}

#[cfg(test)]
#[test]
fn gradient_stops_keep_offsets_alpha_and_hard_edges() {
    let stops = [(0.2, 0x80402010), (0.6, 0xff00ff00), (0.6, 0xff000000), (0.9, 0x000000ff)];
    let data = stop_text(&stops);
    assert_eq!(gradient_stops(&data, stops[0].1, stops[3].1).unwrap(), stops);
    assert!(read_stops(&json!([{"Offset":0.5,"Color":"#FFFFFF;bad"},{"Offset":1,"Color":"#FFFFFF"}])).is_err());
}

#[cfg(test)]
#[test]
fn displacement_transform_diagnostics_identify_unsupported_parts() {
    let mut fields = Map::new();
    fields.insert(
        "Transform".into(),
        json!({"$type":"YukkuriMovieMaker.Project.Effects.DisplacementMapSkewTransform, YukkuriMovieMaker"}),
    );
    assert_eq!(
        decode("NoiseDisplacementMapEffect", &mut fields).unwrap_err(),
        "NoiseDisplacementMapEffect: unsupported Transform type YukkuriMovieMaker.Project.Effects.DisplacementMapSkewTransform, YukkuriMovieMaker",
    );

    let mut fields = Map::new();
    fields.insert("Transform".into(), json!({
        "$type":"YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker",
        "CenterX": 10,
    }));
    assert_eq!(
        decode("NoiseDisplacementMapEffect", &mut fields).unwrap_err(),
        "NoiseDisplacementMapEffect: Transform type YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker has unsupported field CenterX",
    );

    let mut fields = Map::new();
    fields.insert("Mode".into(), json!("Scale"));
    fields.insert(
        "Transform".into(),
        json!({"$type":"YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker"}),
    );
    assert_eq!(
        decode("NoiseDisplacementMapEffect", &mut fields).unwrap_err(),
        "NoiseDisplacementMapEffect: Transform type YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker does not match Mode \"Scale\"",
    );
}

fn lab_delta_expr(kr: f32, kg: f32, kb: f32) -> String {
    lab_distance(kr, kg, kb, false)
}
fn ciede2000_expr(kr: f32, kg: f32, kb: f32) -> String {
    lab_distance(kr, kg, kb, true)
}
fn lab_distance(kr: f32, kg: f32, kb: f32, ciede: bool) -> String {
    let [r, g, b] = [kr, kg, kb].map(|n| {
        let c = n as f64 / 255.;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16. / 116. };
    let fx = f((r * 0.4124564 + g * 0.3575761 + b * 0.1804375) / 0.95047);
    let fy = f(r * 0.2126729 + g * 0.7151522 + b * 0.072175);
    let fz = f((r * 0.0193339 + g * 0.119192 + b * 0.9503041) / 1.08883);
    let (l, a, b) = (116. * fy - 16., 500. * (fx - fy), 200. * (fy - fz));
    let mut expr = String::new();
    for (i, c) in ["r", "g", "b"].iter().enumerate() {
        write!(
            expr,
            "st({i},{c}(X,Y)/255);st({i},if(lte(ld({i}),0.04045),ld({i})/12.92,((ld({i})+0.055)/1.055)^2.4));"
        )
        .unwrap();
    }
    for (i, row) in [
        "(0.4124564*ld(0)+0.3575761*ld(1)+0.1804375*ld(2))/0.95047",
        "0.2126729*ld(0)+0.7151522*ld(1)+0.072175*ld(2)",
        "(0.0193339*ld(0)+0.119192*ld(1)+0.9503041*ld(2))/1.08883",
    ]
    .iter()
    .enumerate()
    {
        let j = i + 3;
        write!(expr, "st({j},{row});st({j},if(gt(ld({j}),0.008856),ld({j})^(1/3),7.787*ld({j})+16/116));").unwrap();
    }
    expr.push_str("st(0,116*ld(4)-16);st(1,500*(ld(3)-ld(4)));st(2,200*(ld(4)-ld(5)));");
    if !ciede {
        return format!("{expr}hypot(hypot(ld(0)-({l}),ld(1)-({a})),ld(2)-({b}))/100");
    }
    // AVExpr has ten registers. Reuse Lab slots after computing adjusted chroma and hue.
    write!(expr,"st(3,((hypot(ld(1),ld(2))+{})/50)^7);st(3,1.5-0.5*sqrt(ld(3)/(ld(3)+1)));st(1,ld(1)*ld(3));st(3,ld(3)*({a}));st(4,hypot(ld(1),ld(2)));st(5,hypot(ld(3),{b}));st(6,mod(atan2(ld(2),ld(1))+2*PI,2*PI));st(7,mod(atan2({b},ld(3))+2*PI,2*PI));",a.hypot(b)).unwrap();
    write!(expr,"st(1,((ld(0)+{l})/2-50)^2);st(0,(ld(0)-{l})/(1+0.015*ld(1)/sqrt(20+ld(1))));st(1,(ld(4)+ld(5))/2);st(2,(ld(4)-ld(5))/(1+0.045*ld(1)));st(3,ld(6)-ld(7));st(8,if(eq(ld(4)*ld(5),0),ld(6)+ld(7),mod((ld(6)+ld(7))/2+gt(abs(ld(3)),PI)*PI,2*PI)));st(3,2*sqrt(ld(4)*ld(5))*sin((ld(3)-sgn(ld(3))*gt(abs(ld(3)),PI)*2*PI)/2));").unwrap();
    expr.push_str("st(3,ld(3)/(1+0.015*ld(1)*(1-0.17*cos(ld(8)-PI/6)+0.24*cos(2*ld(8))+0.32*cos(3*ld(8)+PI/30)-0.20*cos(4*ld(8)-63*PI/180))));st(4,(ld(1)/25)^7);st(5,-2*sqrt(ld(4)/(ld(4)+1))*sin(PI/3*exp(-1*((ld(8)*180/PI-275)/25)^2)));sqrt(max(0,ld(0)^2+ld(2)^2+ld(3)^2+ld(5)*ld(2)*ld(3)))/100");
    expr
}
fn rgb(color: u32) -> (u8, u8, u8) {
    (((color >> 16) & 255) as u8, ((color >> 8) & 255) as u8, (color & 255) as u8)
}
