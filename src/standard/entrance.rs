use super::*;

macro_rules! entrance_params {
    ($($params:expr),* $(,)?) => {
        &[
            $($params,)*
            flag("IsInEffect", "登場", true),
            flag("IsOutEffect", "退場", true),
            scalar("EffectTimeSeconds", "効果時間（秒）", 0.3, 0., 100000.),
            choice("EasingType", "イージング種別", 6, &["Linear","Sine","Quad","Cubic","Quart","Quint","Expo","Circ","Back","Elastic","Bounce","Jump"]),
            choice("EasingMode", "イージングモード", 1, &["In","Out","InOut","OutIn"]),
        ]
    };
}

pub(super) const SPECS: &[Spec] = &[
    spec("InOutFadeEffect", "フェードイン・アウト", "登場", entrance_params![scalar("Value", "強さ", 0., 0., 100.)]),
    spec(
        "InOutGaussianBlurEffect",
        "ぼかしを解除しながら登場",
        "登場",
        entrance_params![scalar("Value", "ぼかし", 3., 0., 250.).slider(0., 10.)],
    ),
    spec(
        "InOutMosaicEffect",
        "モザイクを解除しながら登場",
        "登場",
        entrance_params![scalar("Value", "モザイク", 10., 0., 5000.).slider(1., 500.)],
    ),
    spec(
        "InOutBorderBlurEffect",
        "境界ぼかしを解除しながら登場退場",
        "登場",
        entrance_params![scalar("Value", "ぼかし", 10., 0., 250.).slider(0., 50.)],
    ),
    spec(
        "InOutMoveEffect",
        "移動しながら登場",
        "登場",
        entrance_params![
            scalar("Value", "X", 0., -100000., 100000.).slider(-500., 500.),
            scalar("Value2", "Y", 0., -100000., 100000.).slider(-500., 500.),
            scalar("Value3", "Z", 0., -100000., 100000.).slider(-500., 500.),
        ],
    ),
    spec(
        "InOutMoveFromOutsideFrameEffect",
        "画面外から登場",
        "登場",
        entrance_params![choice("Value", "方向", 2, &["Top", "Bottom", "Left", "Right"])],
    ),
    spec(
        "InOutMoveFromOutsideImageEffect",
        "領域外から登場",
        "登場",
        entrance_params![choice("Value", "方向", 2, &["Top", "Bottom", "Left", "Right"])],
    ),
    spec(
        "InOutRotateEffect",
        "回転しながら登場",
        "登場",
        entrance_params![
            scalar("ValueX", "X回転", 0., -100000., 100000.).slider(-360., 360.),
            scalar("ValueY", "Y回転", 0., -100000., 100000.).slider(-360., 360.),
            scalar("ValueZ", "Z回転", 90., -100000., 100000.).slider(-360., 360.),
            flag("Is3D", "3D", false),
        ],
    ),
    spec(
        "InOutSkewEffect",
        "傾斜変形しながら登場退場",
        "登場",
        entrance_params![
            scalar("AngleX", "X傾斜", 0., -100000., 100000.).slider(-90., 90.),
            scalar("AngleY", "Y傾斜", 0., -100000., 100000.).slider(-90., 90.),
            choice("CenterPoint", "中心位置", 0, oscillate::CENTERS),
            scalar("CenterX", "中心X", 0., -100000., 100000.).slider(-500., 500.),
            scalar("CenterY", "中心Y", 0., -100000., 100000.).slider(-500., 500.),
        ],
    ),
    spec(
        "InOutZoomEffect",
        "拡大しながら登場",
        "登場",
        entrance_params![
            scalar("Value", "拡大率", 0., 0., 100000.).slider(0., 100.),
            scalar("X", "X拡大率", 100., 0., 100000.).slider(0., 100.),
            scalar("Y", "Y拡大率", 100., 0., 100000.).slider(0., 100.),
        ],
    ),
    spec(
        "InOutGetUpEffect",
        "起き上がりながら登場",
        "登場",
        entrance_params![
            choice(
                "Base",
                "起点",
                1,
                &["Top", "Bottom", "Left", "Right", "CenterX", "CenterY", "TrueCenterX", "TrueCenterY"]
            ),
            choice("Direction", "方向", 0, &["Back", "Front"]),
            flag("Is3D", "3D", false),
        ],
    ),
];

pub(super) fn factor(v: &Video<'_>) -> String {
    let i = v.effect.values.len() - 5;
    let time = v.n(i + 2);
    if time == 0. || (!v.on(i) && !v.on(i + 1)) {
        return "0".into();
    }
    let t = v.seconds();
    let intro = if v.on(i) { format!("({t})/{time}") } else { "1".into() };
    let outro = if v.on(i + 1) { format!("({}-{t})/{time}", v.duration) } else { "1".into() };
    let p = format!("clip(min({intro},{outro}),0,1)");
    eased_remaining(&p, v.n(i + 3) as usize, v.n(i + 4) as usize)
}
pub(super) fn eased_remaining(p: &str, kind: usize, mode: usize) -> String {
    if kind == 11 {
        use crate::document::FadeMode::*;
        let curve = crate::audio::jump_curve(p, [In, Out, InOut, OutIn][mode]);
        return format!("(1-{curve})");
    }
    let x = match mode {
        1 => format!("(1-{p})"),
        2 => format!("(2*min({p},1-{p}))"),
        3 => format!("abs(2*{p}-1)"),
        _ => p.to_owned(),
    };
    use crate::document::FadeEasing::*;
    let curve = match kind {
        0 => x.clone(),
        1 => format!("(1-cos({x}*PI/2))"),
        n @ 2..=5 => format!("pow({x},{n})"),
        n @ 6..=10 => crate::audio::easing_shape([Expo, Circ, Back, Elastic, Bounce][n - 6], &x),
        _ => unreachable!("unknown easing type"),
    };
    let curve = format!("if(gt({x},0)*lt({x},1),{curve},{x})");
    match mode {
        1 => curve,
        2 => format!("(0.5-sgn({p}-0.5)*(1-{curve})/2)"),
        3 => format!("(0.5-sgn({p}-0.5)*{curve}/2)"),
        _ => format!("(1-{curve})"),
    }
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    let i = v.effect.values.len() - 5;
    if v.n(i + 2) == 0. || (!v.on(i) && !v.on(i + 1)) {
        return false;
    }
    let f = factor(v);
    match v.id() {
        "InOutFadeEffect" => write!(
            out,
            "format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*(1-({f})*(1-({}/100)))':i=nearest,",
            v.p(0)
        )
        .unwrap(),
        "InOutGaussianBlurEffect" | "InOutBorderBlurEffect" => {
            let border = v.id() == "InOutBorderBlurEffect";
            let pad = v.extent(0).ceil() as u32;
            if pad == 0 {
                return false;
            }
            write!(out, "format=gbrap,pad=iw+{}:ih+{}:{pad}:{pad}:color=black@0,", pad * 2, pad * 2).unwrap();
            if !border {
                out.push_str("premultiply=inplace=1,");
            }
            crate::export::animated_blur(
                out,
                v.seed,
                0,
                &format!("max(0,{}*({f}))", v.px(0)),
                if border { "steps=3:planes=8" } else { "steps=3" },
            );
            if !border {
                out.push_str("unpremultiply=inplace=1,");
            }
            return true;
        }
        "InOutMosaicEffect" => {
            let size = format!("max(1,round({}*({f})))", v.px(0));
            out.push_str("format=gbrap,geq=");
            for (key, c) in [("r", "r"), ("g", "g"), ("b", "b"), ("a", "alpha")] {
                write!(
                    out,
                    "{key}='st(9,{size});{c}(floor(X/ld(9))*ld(9)+floor(ld(9)/2),floor(Y/ld(9))*ld(9)+floor(ld(9)/2))':"
                )
                .unwrap();
            }
            out.push_str("i=nearest,");
        }
        "InOutMoveEffect" => {
            if v.n(2) != 0. {
                let z = format!("(1/max(0.01,1-({})*({f})/1000))", v.p(2));
                oscillate::append_scale(out, &z, &z, v);
            }
            return oscillate::append_move(
                out,
                &format!("({})*({f})", v.px(0)),
                &format!("({})*({f})", v.px(1)),
                v.extent(0),
                v.extent(1),
                v,
            );
        }
        "InOutMoveFromOutsideImageEffect" => {
            let vertical = v.n(0) < 2.;
            let sign = if matches!(v.n(0) as usize, 0 | 2) { -1 } else { 1 };
            let distance = if vertical { "H" } else { "W" };
            let delta = format!("{sign}*({distance})*({f})");
            let (x, y) =
                if vertical { ("X".into(), format!("Y-({delta})")) } else { (format!("X-({delta})"), "Y".into()) };
            write!(out,"format=gbrap,geq=r='r({x},{y})':g='g({x},{y})':b='b({x},{y})':a='alpha({x},{y})*between({x},0,W-1)*between({y},0,H-1)':i=nearest,").unwrap();
        }
        "InOutSkewEffect" => {
            if !v.on(0) && !v.on(1) { return false; }
            return oscillate::append_skew(out, [0, 1].map(|i| format!("{}*({f})", v.p(i))), 2, v);
        }
        "InOutZoomEffect" => {
            let zoom = |i| format!("(1+({}/100-1)*({f}))", v.p(i));
            let value = zoom(0);
            return oscillate::append_scale(out, &format!("({value}*{})", zoom(1)), &format!("({value}*{})", zoom(2)), v);
        }
        "InOutGetUpEffect" => {
            let k = format!("max(0.001,cos(({f})*PI/2))");
            let horizontal = matches!(v.n(0) as u32, 2 | 3 | 5 | 7);
            let pivot = match v.n(0) as u32 {
                0 | 2 => "0",
                1 => "H-1",
                3 => "W-1",
                _ if horizontal => "W/2",
                _ => "H/2",
            };
            let slope = if v.on(2) { if v.on(1) { -0.25 } else { 0.25 } } else { 0. };
            let (x, y) = if horizontal {
                (format!("{pivot}+(X-({pivot}))/{k}"), format!("H/2+(Y-H/2)*(1+{slope}*({f})*X/W)"))
            } else {
                (format!("W/2+(X-W/2)*(1+{slope}*({f})*Y/H)"), format!("{pivot}+(Y-({pivot}))/{k}"))
            };
            write!(out,"format=gbrap,geq=r='r({x},{y})':g='g({x},{y})':b='b({x},{y})':a='alpha({x},{y})*between({x},0,W-1)*between({y},0,H-1)',").unwrap();
        }
        _ => unreachable!(),
    }
    false
}
