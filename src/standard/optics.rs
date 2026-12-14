use super::*;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "DirectionalBlurEffect",
        "方向ぼかし",
        "加工",
        &[
            anim("StandardDeviation", "ぼかし度", 100., 0., 250.).slider(0., 250.),
            anim("Angle", "角度", 0., -100000., 100000.),
            flag("IsHardBorderMode", "サイズ固定", false),
        ],
    ),
    spec("BorderBlurEffect", "境界ぼかし", "加工", &[anim("Blur", "ぼかし", 10., 0., 250.).slider(0., 50.)]),
    spec(
        "DiffusionLightEffect",
        "拡散光",
        "加工",
        &[
            anim("Strength", "強さ", 50., 0., 100.),
            anim("Diffusion", "拡散", 12., 0., 500.).slider(0., 100.),
            flag("IsHardBorderMode", "サイズ固定", false),
        ],
    ),
    spec(
        "RadialBlurEffect",
        "放射ブラー",
        "加工",
        &[
            anim("Blur", "ぼかし", 10., 0., 75.),
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            flag("IsHardBorderMode", "サイズ固定", false),
        ],
    ),
    spec(
        "RadialLightEffect",
        "閃光",
        "加工",
        &[
            anim("Value", "強さ", 10., 0., 100.),
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            flag("IsHardBorderMode", "サイズ固定", false),
        ],
    ),
    spec(
        "NoiseReductionEffect",
        "ノイズ除去",
        "加工",
        &[
            anim("Strength", "強さ", 100., 0., 100.),
            anim("Range", "範囲", 2., 1., 8.),
            anim("Threshold", "しきい値", 20., 0., 200.),
        ],
    ),
    spec(
        "MorphologyEffect",
        "モルフォロジー",
        "加工",
        &[
            choice("Mode", "モード", 0, &["Erode", "Dilate"]),
            fixed("Width", "幅", 1., 1., 100.),
            fixed("Height", "高さ", 1., 1., 100.),
        ],
    ),
    spec(
        "HightlightsAndShadowsEffect",
        "ハイライトとシャドウ",
        "色",
        &[anim("Highlights", "ハイライト", 0., -100., 100.), anim("Shadows", "シャドウ", 0., -100., 100.)],
    ),
    spec(
        "ColorCorrectionEffect",
        "色調補正",
        "色",
        &[
            anim("Lightness", "明るさ", 100., 0., 100000.),
            anim("Contrast", "コントラスト", 100., 0., 100000.),
            anim("HueRotation", "色相", 0., -100000., 100000.),
            anim("Brightness", "輝度", 100., 0., 100000.),
            anim("Saturation", "彩度", 100., 0., 100000.),
        ],
    ),
];

fn sample(x: &str, y: &str, hard: bool) -> (String, String) {
    if hard { (format!("clip(({x}),0,W-1)"), format!("clip(({y}),0,H-1)")) } else { (x.to_owned(), y.to_owned()) }
}
fn noise_delta(channel: &str, radius: i32, range: &str, limit: &str) -> String {
    let mut delta = String::new();
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx == 0 && dy == 0 {
                continue;
            }
            let neighbor = format!("{channel}(clip(X+({dx}),0,W-1),clip(Y+({dy}),0,H-1))");
            let center = format!("{channel}(X,Y)");
            if !delta.is_empty() {
                delta.push('+');
            }
            write!(
                delta,
                "if(between(abs({dx}),0,({range}))*between(abs({dy}),0,({range}))*lt(abs(({neighbor})-({center})),({limit})*255),(({neighbor})-({center})),0)"
            )
            .unwrap();
        }
    }
    delta
}

fn append_noise_reduction(out: &mut String, v: &Video<'_>) {
    let strength = v.time(&v.p(0), "T");
    let range = v.time(&v.p(1), "T");
    let threshold = v.time(&v.p(2), "T");
    let radius = if v.animated(1) { 8 } else { v.n(1).round().clamp(1., 8.) as i32 };
    let range = format!("floor(clip(({range}),1,8)+0.5)");
    let level = format!("clip(({strength}),0,100)/100");
    let limit = format!("clip(({threshold}),0,200)/512");
    out.push_str("format=gbrap,geq=");
    for (i, channel) in ["r", "g", "b"].into_iter().enumerate() {
        if i != 0 {
            out.push(':');
        }
        let delta = noise_delta(channel, radius, &range, &limit);
        write!(
            out,
            "{channel}='clip({channel}(X,Y)+({delta})*({level})/((2*({range})+1)*(2*({range})+1)),0,255)'"
        )
        .unwrap();
    }
    out.push_str(":a='alpha(X,Y)':interpolation=nearest,");
}

#[cfg(test)]
mod noise_reduction_tests {
    use super::*;

    #[test]
    fn noise_reduction_controls_are_animated_and_spatial() {
        let params = SPECS.iter().find(|spec| spec.id == "NoiseReductionEffect").unwrap().params;
        assert!(params.iter().all(|param| param.kind == Kind::Animated));
        assert_eq!(params.iter().map(|param| param.default).collect::<Vec<_>>(), [100., 2., 20.]);
        let delta = noise_delta("r", 1, "2", "20/512");
        assert!(delta.contains("clip(X+(1),0,W-1),clip(Y+(0),0,H-1)"));
        assert!(delta.contains("between(abs(1),0,(2))"));
        assert!(delta.contains("20/512"));
        assert!(!delta.contains("X+(0),Y+(0)"));
    }
}


fn append_sample_filter(out: &mut String, taps: &[(String, String)], pad: u32, hard: bool, glow: Option<&str>) {
    if pad != 0 {
        write!(out, "format=gbrap,pad=iw+{}:ih+{}:{}:{}:color=black@0,", pad * 2, pad * 2, pad, pad).unwrap();
    } else {
        out.push_str("format=gbrap,");
    }
    let coords = taps.iter().map(|(x, y)| sample(x, y, hard)).collect::<Vec<_>>();
    let mut alpha = String::new();
    let mut channels = [String::new(), String::new(), String::new()];
    for (i, (x, y)) in coords.iter().enumerate() {
        if i != 0 {
            alpha.push('+');
        }
        write!(alpha, "alpha({x},{y})").unwrap();
        for (e, name) in channels.iter_mut().zip(["r", "g", "b"]) {
            if i != 0 {
                e.push('+');
            }
            write!(e, "{name}({x},{y})*alpha({x},{y})").unwrap();
        }
    }
    let count = taps.len();
    if let Some(strength) = glow {
        let mut opts = String::new();
        for (i, name) in ["r", "g", "b"].into_iter().enumerate() {
            let glow_sum = coords
                .iter()
                .map(|(x, y)| format!("max({name}({x},{y})-160,0)*alpha({x},{y})"))
                .collect::<Vec<_>>()
                .join("+");
            if i != 0 {
                opts.push(':');
            }
            write!(opts, "{name}='clip({name}(X,Y)+({glow_sum})/({count}*255+0.0001)*({strength}),0,255)'").unwrap();
        }
        write!(out, "geq={opts}:a='alpha(X,Y)':interpolation=nearest,").unwrap();
    } else {
        let mut opts = String::new();
        for (i, e) in channels.iter().enumerate() {
            if i != 0 {
                opts.push(':');
            }
            write!(opts, "{}='({e})/(({alpha})+0.0001)'", ["r", "g", "b"][i]).unwrap();
        }
        write!(out, "geq={opts}:a='({alpha})/{count}':interpolation=nearest,").unwrap();
    }
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    match v.id() {
        "DirectionalBlurEffect" => {
            let hard = v.on(2);
            let radius = (v.extent(0) * 3.).ceil().min(4000.) as u32;
            let mut taps = Vec::with_capacity(9);
            for i in -4..=4 {
                let t = i as f32 / 4.;
                let x = format!("X+({t}*3*({})*cos((({})+90)*0.01745329252))", v.px(0), v.p(1));
                let y = format!("Y+({t}*3*({})*sin((({})+90)*0.01745329252))", v.px(0), v.p(1));
                taps.push((x, y));
            }
            append_sample_filter(out, &taps, if hard { 0 } else { radius }, hard, None);
            !hard && radius != 0
        }
        "BorderBlurEffect" => {
            let sigma = v.px(0);
            let pad = (v.extent(0) * 3.).ceil().min(4000.) as u32;
            if v.n(0) != 0. || v.animated(0) {
                if pad != 0 {
                    write!(out, "format=gbrap,pad=iw+{}:ih+{}:{}:{}:color=black@0,", pad * 2, pad * 2, pad, pad)
                        .unwrap();
                }
                crate::export::animated_blur(out, v.seed, 0, &sigma, "steps=2:planes=8");
            }
            pad != 0
        }
        "DiffusionLightEffect" => {
            let hard = v.on(2);
            let radius = v.extent(1).ceil().min(4000.) as u32;
            let sigma = v.px(1);
            let mut taps = Vec::with_capacity(25);
            for y in -2..=2 {
                for x in -2..=2 {
                    taps.push((format!("X+({}*({sigma})/2)", x as f32), format!("Y+({}*({sigma})/2)", y as f32)));
                }
            }
            let strength = v.p(0);
            if (v.n(0) != 0. || v.animated(0)) && (v.n(1) != 0. || v.animated(1)) {
                append_sample_filter(
                    out,
                    &taps,
                    if hard { 0 } else { radius.saturating_mul(3) },
                    hard,
                    Some(&format!("({strength}/100)")),
                );
            }
            !hard && radius != 0 && (v.n(0) != 0. || v.animated(0))
        }
        "RadialBlurEffect" => {
            let hard = v.on(3);
            let blur = v.p(0);
            let pad = if hard {
                0
            } else {
                ((v.width.max(v.height) as f32 + v.extent(1).max(v.extent(2))) * v.extent(0)
                    / (100. - v.extent(0)).max(1.))
                .ceil()
                .min(4000.) as u32
            };
            let cx = format!("({}+{}+({}))", v.width as f32 / 2., pad, v.px(1));
            let cy = format!("({}+{}+({}))", v.height as f32 / 2., pad, v.px(2));
            let mut taps = Vec::with_capacity(9);
            for i in 0..9 {
                let t = i as f32 / 8.;
                taps.push((format!("X-((X-{cx})*({blur}/100)*{t})"), format!("Y-((Y-{cy})*({blur}/100)*{t})")));
            }
            if v.n(0) != 0. || v.animated(0) {
                append_sample_filter(out, &taps, pad, hard, None);
            }
            !hard && pad != 0 && (v.n(0) != 0. || v.animated(0))
        }
        "RadialLightEffect" => {
            let hard = v.on(3);
            let value = v.p(0);
            let pad = if hard { 0 } else { (v.width.max(v.height) as f32 * 0.25).ceil().min(4000.) as u32 };
            let cx = format!("({}+{}+({}))", v.width as f32 / 2., pad, v.px(1));
            let cy = format!("({}+{}+({}))", v.height as f32 / 2., pad, v.px(2));
            let mut taps = Vec::with_capacity(9);
            for i in 0..9 {
                let t = i as f32 / 8.;
                taps.push((format!("X-((X-{cx})*{t})"), format!("Y-((Y-{cy})*{t})")));
            }
            if v.n(0) != 0. || v.animated(0) {
                append_sample_filter(out, &taps, pad, hard, Some(&format!("({value}/100)")));
            }
            !hard && pad != 0 && (v.n(0) != 0. || v.animated(0))
        }
        "NoiseReductionEffect" => {
            if v.n(0) != 0. || v.animated(0) {
                append_noise_reduction(out, v);
            }
            false
        }
        "MorphologyEffect" => {
            let w = (v.n(1) * v.scale).round().max(1.) as u32;
            let h = (v.n(2) * v.scale).round().max(1.) as u32;
            let filter = if v.n(0) < 0.5 { "erosion" } else { "dilation" };
            for _ in 0..w.saturating_sub(1).div_ceil(2) {
                write!(out, "{filter}=coordinates=24,").unwrap();
            }
            for _ in 0..h.saturating_sub(1).div_ceil(2) {
                write!(out, "{filter}=coordinates=66,").unwrap();
            }
            false
        }
        "HightlightsAndShadowsEffect" => {
            if v.n(0) != 0. || v.n(1) != 0. || v.animated(0) || v.animated(1) {
                let h = v.time(&v.p(0), "T");
                let s = v.time(&v.p(1), "T");
                write!(out, "format=gbrap,geq=r='clip(r(X,Y)+({h}/100)*r(X,Y)*(255-r(X,Y))/255+({s}/100)*(255-r(X,Y))^2/65025*255,0,255)':g='clip(g(X,Y)+({h}/100)*g(X,Y)*(255-g(X,Y))/255+({s}/100)*(255-g(X,Y))^2/65025*255,0,255)':b='clip(b(X,Y)+({h}/100)*b(X,Y)*(255-b(X,Y))/255+({s}/100)*(255-b(X,Y))^2/65025*255,0,255)':a='alpha(X,Y)',").unwrap();
            }
            false
        }
        "ColorCorrectionEffect" => {
            let lightness = v.time(&v.p(0), "t");
            let contrast = v.time(&v.p(1), "t");
            let hue = v.time(&v.p(2), "t");
            let brightness = v.time(&v.p(3), "t");
            let saturation = v.time(&v.p(4), "t");
            write!(
                out,
                "format=gbrap,eq=brightness='clip(({lightness}/100-1),-1,1)':contrast='clip(({contrast}/100),-1000,1000)':gamma='clip(({brightness}/100),0.1,10)':eval=frame,hue=h='({hue})':s='clip(({saturation}/100),0,3)',"
            )
            .unwrap();
            false
        }
        _ => unreachable!(),
    }
}
