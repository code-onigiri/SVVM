use super::*;

const LAYOUTS: &[&str] = &["Triangle", "Rectangle", "Rhombus"];
pub(super) const SPECS: &[Spec] = &[
    spec(
        "HalfToneEffect",
        "ハーフトーン",
        "加工",
        &[
            choice("Layout", "配列", 2, LAYOUTS),
            anim("Distance", "間隔", 5., 0.1, 500.).slider(0.1, 50.),
            anim("Size", "サイズ", 100., 0., 100.),
            anim("Strength", "強さ", 100., 0., 100.),
        ],
    )
    .color("Color", 0xffffffff),
    spec(
        "HalfToneBorderBlurEffect",
        "ハーフトーン境界ぼかし",
        "加工",
        &[
            anim("Blur", "ぼかし", 10., 0., 250.).slider(0., 50.),
            choice("Layout", "配列", 2, LAYOUTS),
            anim("Distance", "間隔", 5., 0.1, 500.).slider(0.1, 50.),
            anim("Size", "サイズ", 100., 0., 100.),
            anim("Strength", "強さ", 100., 0., 100.),
        ],
    ),
    spec(
        "HalfToneOutlineEffect",
        "ハーフトーン縁取り",
        "加工",
        &[
            anim("StrokeThickness", "太さ", 20., 0., 500.).slider(0., 10.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Blur", "ぼかし", 10., 0., 1000.).slider(0., 5.),
            flag("IsOutlineOnly", "縁取りのみ", false),
            choice("Layout", "配列", 2, LAYOUTS),
            anim("Distance", "間隔", 15., 0.1, 500.).slider(0.1, 50.),
            anim("Size", "サイズ", 100., 0., 100.),
            anim("Strength", "強さ", 0., 0., 100.),
        ],
    )
    .color("Color", 0xffffffff),
    spec(
        "HalfToneShadowEffect",
        "ハーフトーン影",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Angle", "角度", 0., -100000., 100000.),
            anim("Blur", "ぼかし", 3., 0., 250.).slider(0., 10.),
            choice("Layout", "配列", 2, LAYOUTS),
            anim("Distance", "間隔", 5., 0.1, 500.).slider(0.1, 50.),
            anim("Size", "サイズ", 100., 0., 100.),
            anim("Strength", "強さ", 100., 0., 100.),
            flag("KeepBrightness", "明るさを維持", false),
            flag("IsRotateAtCenter", "中心を基準に回転", false),
        ],
    )
    .color("Color", 0xffffffff),
    spec(
        "InnerHalfToneShadowEffect",
        "ハーフトーン影（内側）",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Blur", "ぼかし", 20., 0., 250.).slider(0., 10.),
            scalar("BlendMode", "合成モード", 0., 0., 120.),
            choice("Layout", "配列", 2, LAYOUTS),
            anim("Distance", "間隔", 5., 0.1, 500.).slider(0.1, 50.),
            anim("Size", "サイズ", 100., 0., 100.),
            anim("Strength", "強さ", 100., 0., 100.),
        ],
    )
    .color("Color", 0xffffffff),
    spec(
        "InnerShadowEffect",
        "内側の影",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Opacity", "不透明度", 50., 0., 100.),
            anim("Blur", "ぼかし", 3., 0., 250.).slider(0., 10.),
            scalar("BlendMode", "合成モード", 0., 0., 120.),
        ],
    )
    .color("Brush", 0xffffffff),
    spec(
        "FrameLineEffect",
        "枠線",
        "加工",
        &[
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Thickness", "太さ", 10., 0., 100000.).slider(0., 100.),
            choice("RenderPlacement", "描画位置", 1, &["Front", "Back"]),
            choice("Type", "種類", 0, &["All", "Top", "Bottom", "Left", "Right"]),
            anim("Top", "上", 0., -100000., 100000.),
            anim("Bottom", "下", 0., -100000., 100000.),
            anim("Left", "左", 0., -100000., 100000.),
            anim("Right", "右", 0., -100000., 100000.),
        ],
    )
    .color("Brush", 0xffffffff),
];

fn rgba(argb: u32) -> [f32; 4] {
    let [a, r, g, b] = argb.to_be_bytes();
    [r as f32, g as f32, b as f32, a as f32 / 255.]
}

fn half_tone(
    out: &mut String,
    v: &Video<'_>,
    distance: usize,
    size: usize,
    strength: usize,
    color: u32,
    layout: usize,
    opacity: Option<usize>,
) {
    if (!v.animated(distance) && v.n(distance) <= 0.)
        || (!v.animated(size) && v.n(size) <= 0.)
        || (!v.animated(strength) && v.n(strength) <= 0.)
        || color >> 24 == 0
    {
        return;
    }
    let cell = v.px(distance);
    let size = v.p(size);
    let strength = v.p(strength);
    let phase = match layout {
        0 => format!("(mod(floor(Y/({cell})),2)*({cell})/2)"),
        _ => "0".into(),
    };
    let dx = format!("(mod(X+{phase},({cell}))-({cell})/2)");
    let dy = format!("(mod(Y,({cell}))-({cell})/2)");
    let luminance = "(0.2126*r(X,Y)+0.7152*g(X,Y)+0.0722*b(X,Y))";
    let radius = format!("({luminance}/255*({cell})*({size})/200)");
    let dist = if layout == 2 { format!("(abs({dx})+abs({dy}))") } else { format!("sqrt(({dx})^2+({dy})^2)") };
    let [r, g, b, a] = rgba(color);
    let strength = opacity.map_or_else(|| strength.clone(), |i| format!("({strength})*({}/100)", v.p(i)));
    let dot = format!("(if(lte({dist},{radius}),clip(({strength})/100*{a},0,1),0))");
    write!(out, "format=gbrap,geq=r='r(X,Y)*(1-{dot})+{r}*{dot}':g='g(X,Y)*(1-{dot})+{g}*{dot}':b='b(X,Y)*(1-{dot})+{b}*{dot}':a='alpha(X,Y)':i=nearest,").unwrap();
}

fn shadow(
    out: &mut String,
    v: &Video<'_>,
    x: usize,
    y: usize,
    blur: usize,
    opacity: usize,
    color: u32,
    inner: bool,
    half: Option<(usize, usize, usize, usize)>,
    rotation: Option<(usize, usize)>,
    blend_mode: Option<usize>,
    keep_brightness: bool,
) -> bool {
    if (!v.animated(opacity) && v.n(opacity) <= 0.) || color >> 24 == 0 {
        return false;
    }
    let [r, g, b, a] = rgba(color);
    let mut ox = v.px(x);
    let mut oy = v.px(y);
    if let Some((angle, enabled)) = rotation
        && v.on(enabled)
    {
        let angle = v.p(angle);
        (ox, oy) = (
            format!("(({ox})*cos(({angle})*PI/180)-({oy})*sin(({angle})*PI/180))"),
            format!("(({ox})*sin(({angle})*PI/180)+({oy})*cos(({angle})*PI/180))"),
        );
    }
    let blur_expr = v.px(blur);
    let pad = if inner { 0. } else { 3. * v.extent(blur) + v.extent(x).hypot(v.extent(y)) };
    if pad > 0. {
        let p = pad.ceil() as u32;
        write!(out, "format=rgba,pad=iw+2*{p}:ih+2*{p}:{p}:{p}:color=black@0,").unwrap();
    }
    let tag = v.seed;
    let a0 = format!("base{tag}");
    let a1 = format!("mask{tag}");
    let layer = format!("shade{tag}");
    let (halftone, size, strength, layout) = half.map_or((false, 0, 0, 0), |(_, s, st, l)| (true, s, st, l));
    let dot_alpha = if halftone {
        let cell = v.px(half.unwrap().0);
        let sz = v.p(size);
        let st = v.p(strength);
        let phase = if layout == 0 { format!("(mod(floor(Y/({cell})),2)*({cell})/2)") } else { "0".into() };
        let xx = format!("(mod(X+{phase},({cell}))-({cell})/2)");
        let yy = format!("(mod(Y,({cell}))-({cell})/2)");
        let dist = if layout == 2 { format!("abs({xx})+abs({yy})") } else { format!("sqrt(({xx})^2+({yy})^2)") };
        let luminance = "(0.2126*r(X,Y)+0.7152*g(X,Y)+0.0722*b(X,Y))";
        format!("if(lte({dist},{luminance}/255*({cell})*({sz})/200),({st})/100,0)")
    } else {
        "1".into()
    };
    let dot_alpha = if keep_brightness {
        format!("({dot_alpha})*(0.2126*r(X,Y)+0.7152*g(X,Y)+0.0722*b(X,Y))/255")
    } else {
        dot_alpha
    };
    let alpha = if inner {
        format!("clip(alpha(X,Y)*(1-alpha(X-({ox}),Y-({oy}))*{dot_alpha}*({a})*({}/100)/255),0,255)", v.p(opacity))
    } else {
        format!("clip(alpha(X-({ox}),Y-({oy}))*{dot_alpha}*({a})*({}/100),0,255)", v.p(opacity))
    };
    let mix = format!("mix{tag}");
    let mut filters = Vec::new();
    let Some(mode) = crate::blend::Blend::decode(blend_mode.map(|i| serde_json::json!(v.n(i) as i64)).as_ref()) else {
        v.fail("Unknown shadow blend mode");
        return false;
    };
    mode.composite(&mut filters, &a0, &layer, &mix, true);
    filters.push(format!("[{mix}]null"));
    write!(out, "format=gbrap,split=2[{a0}][{a1}];[{a1}]").unwrap();
    if v.animated(blur) {
        crate::export::animated_blur(out, v.seed, 0, &blur_expr, "steps=2:planes=8");
    } else if v.n(blur) > 0. {
        write!(out, "gblur=sigma={blur_expr}:steps=2:planes=8,").unwrap();
    }
    write!(out, "geq=r='{r}':g='{g}':b='{b}':a='{alpha}':i=nearest[{layer}];{}", filters.join(";")).unwrap();
    out.push(',');
    !inner && pad > 0.
}

fn outline(out: &mut String, v: &Video<'_>) -> bool {
    if (!v.animated(1) && v.n(1) <= 0.)
        || (!v.animated(0) && v.n(0) <= 0.)
        || (!v.animated(7) && v.n(7) <= 0.)
        || v.color() >> 24 == 0
    {
        return false;
    }
    let pad = (v.extent(0) + 3. * v.extent(2)).ceil().min(4000.) as u32;
    if pad == 0 && !v.animated(0) && v.n(0) == 0. {
        return false;
    }
    let tag = v.seed;
    let (base, expand, original, grown_a, grown_b) = (
        format!("outlinebase{tag}"),
        format!("outlineexpand{tag}"),
        format!("outlineoriginal{tag}"),
        format!("outlinegrowna{tag}"),
        format!("outlinegrownb{tag}"),
    );
    let (grown, original_mask, ring, paint, dots, paint_mask, result) = (
        format!("outlinegrown{tag}"),
        format!("outlineoriginalmask{tag}"),
        format!("outlinering{tag}"),
        format!("outlinepaint{tag}"),
        format!("outlinedots{tag}"),
        format!("outlinepaintmask{tag}"),
        format!("outlineresult{tag}"),
    );
    let [r, g, b, a] = rgba(v.color());
    let opacity = format!("({}*{a}/100)", v.p(1));
    let thickness = v.px(0);
    let blur = v.px(2);
    let distance = v.px(5);
    let size = v.p(6);
    let strength = v.p(7);
    if pad != 0 {
        write!(out, "format=rgba,pad=iw+{}:ih+{}:{}:{}:color=black@0,", pad * 2, pad * 2, pad, pad).unwrap();
    } else {
        out.push_str("format=rgba,");
    }
    write!(out, "split=3[{base}][{expand}][{original}];[{expand}]").unwrap();
    if v.animated(0) {
        crate::export::animated_blur(out, v.seed, 0, &thickness, "steps=2:planes=8");
    } else {
        write!(out, "gblur=sigma={thickness}:steps=2:planes=8,").unwrap();
    }
    write!(out, "split=2[{grown_a}][{grown_b}];[{grown_a}]alphaextract[{grown}];[{original}]alphaextract[{original_mask}];[{grown}][{original_mask}]blend=all_expr='max(A-B,0)'[{ring}];[{ring}]").unwrap();
    if v.animated(2) {
        crate::export::animated_blur(out, v.seed, 1, &blur, "steps=2");
    } else if v.n(2) > 0. {
        write!(out, "gblur=sigma={blur}:steps=2,").unwrap();
    }
    let cell = distance;
    let phase =
        if v.n(4).round() as usize == 0 { format!("(mod(floor(Y/({cell})),2)*({cell})/2)") } else { "0".into() };
    let dx = format!("(mod(X+{phase},({cell}))-({cell})/2)");
    let dy = format!("(mod(Y,({cell}))-({cell})/2)");
    let dist =
        if v.n(4).round() as usize == 2 { format!("abs({dx})+abs({dy})") } else { format!("sqrt(({dx})^2+({dy})^2)") };
    let dot = format!("if(lte({dist},r(X,Y)/255*({cell})*({size})/200),clip(({strength})/100*({opacity}),0,1),0)");
    write!(out, "format=gbrap,geq=r='255*{dot}':g='255*{dot}':b='255*{dot}':a='255*{dot}':i=nearest,format=gray[{dots}];[{grown_b}]format=gbrap,geq=r='{r}':g='{g}':b='{b}':a='0':i=nearest[{paint}];[{paint}][{dots}]alphamerge[{paint_mask}];").unwrap();
    let mut composite = Vec::new();
    if v.on(3) {
        composite.push(format!("[{base}]nullsink;[{paint_mask}]null[{result}]"));
    } else {
        crate::blend::Blend::Normal.composite(&mut composite, &paint_mask, &base, &result, true);
    }
    composite.push(format!("[{result}]null"));
    write!(out, "{}", composite.join(";")).unwrap();
    out.push(',');
    pad != 0
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    let mut resized = false;
    match v.id() {
        "HalfToneEffect" => half_tone(out, v, 1, 2, 3, v.color(), v.n(0).round() as usize, None),
        "HalfToneBorderBlurEffect" => {
            out.push_str("format=gbrap,");
            if v.animated(0) {
                crate::export::animated_blur(out, v.seed, 0, &v.px(0), "steps=2:planes=8");
            } else if v.n(0) > 0. {
                write!(out, "gblur=sigma={}:steps=2:planes=8,", v.px(0)).unwrap();
            }
            half_tone(out, v, 2, 3, 4, 0xffffffff, v.n(1).round() as usize, None);
        }
        "HalfToneOutlineEffect" => {
            resized = outline(out, v);
        }
        "HalfToneShadowEffect" => {
            resized = shadow(out, v, 0, 1, 4, 2, v.color(), false, Some((6, 7, 8, 5)), Some((3, 10)), None, v.on(9));
        }
        "InnerHalfToneShadowEffect" => {
            shadow(out, v, 0, 1, 3, 2, v.color(), true, Some((6, 7, 8, 5)), None, Some(4), false);
        }
        "InnerShadowEffect" => {
            shadow(out, v, 0, 1, 3, 2, v.color(), true, None, None, Some(4), false);
        }
        "FrameLineEffect" => {
            let [r, g, b, a] = rgba(v.color());
            let active = (v.animated(1) || v.n(1) > 0.)
                && (v.animated(0) || v.n(0) > 0.)
                && v.color() >> 24 != 0;
            if active {
                let thick = format!("clip({},0,4000)", v.px(1));
                let margins = [4, 5, 6, 7].map(|i| format!("clip({},-4000,4000)", v.px(i)));
                let [top, bottom, left, right] = margins;
                let pad = (v.extent(1).min(4000.)
                    + [4, 5, 6, 7].into_iter().map(|i| v.extent(i).min(4000.)).fold(0., f32::max))
                    .ceil()
                    .min(4000.) as u32;
                let bounds = format!("st(0,{pad}-({left}));st(1,W-{pad}+({right}));\
                    st(2,{pad}-({top}));st(3,H-{pad}+({bottom}));st(4,{thick});");
                let edges = match v.n(3) as usize {
                    1 => "gte(X,ld(0))*lt(X,ld(1))*gte(Y,ld(2)-ld(4))*lt(Y,ld(2))",
                    2 => "gte(X,ld(0))*lt(X,ld(1))*gte(Y,ld(3))*lt(Y,ld(3)+ld(4))",
                    3 => "gte(Y,ld(2))*lt(Y,ld(3))*gte(X,ld(0)-ld(4))*lt(X,ld(0))",
                    4 => "gte(Y,ld(2))*lt(Y,ld(3))*gte(X,ld(1))*lt(X,ld(1)+ld(4))",
                    _ => "gte(X,ld(0)-ld(4))*lt(X,ld(1)+ld(4))*gte(Y,ld(2)-ld(4))*lt(Y,ld(3)+ld(4))*\
                        not(gte(X,ld(0))*lt(X,ld(1))*gte(Y,ld(2))*lt(Y,ld(3)))",
                };
                let tag = v.seed;
                let base = format!("framebase{tag}");
                let mask = format!("framemask{tag}");
                let layer = format!("framelayer{tag}");
                let alpha = format!("clip(({a})*({})/100,0,1)", v.p(0));
                write!(
                    out,
                    "format=rgba,pad=iw+2*{pad}:ih+2*{pad}:{pad}:{pad}:color=black@0,split=2[{base}][{mask}];[{mask}]format=gbrap,geq=r='{r}':g='{g}':b='{b}':a='{bounds}255*if({edges},{alpha},0)':i=nearest[{layer}];"
                )
                .unwrap();
                if v.n(2) < 0.5 {
                    write!(out, "[{base}][{layer}]overlay=format=auto:alpha=straight,").unwrap();
                } else {
                    write!(out, "[{layer}][{base}]overlay=format=auto:alpha=straight,").unwrap();
                }
                resized = pad != 0;
            }
        }
        _ => unreachable!(),
    }
    resized
}
