use super::*;

const EASING: &[&str] =
    &["Linear", "Sine", "Quad", "Cubic", "Quart", "Quint", "Expo", "Circ", "Back", "Elastic", "Bounce", "Jump"];
const MODES: &[&str] = &["In", "Out", "InOut", "OutIn"];
pub(super) const CENTERS: &[&str] = &crate::document::SkewCenter::NAMES;

const SPAN: Param = anim("Span", "周期", 1., 0., 100000.).slider(0., 5.);
const CURVE: Param = choice("EasingType", "種類", 1, EASING);
const MODE: Param = choice("EasingMode", "加減速", 2, MODES);
const CENTER: Param = flag("IsCentering", "中央を基準にする", true);
const fn repeat(id: &'static str, label: &'static str, params: &'static [Param]) -> Spec {
    spec(id, label, "変形", params)
}
const fn random(id: &'static str, label: &'static str, params: &'static [Param]) -> Spec {
    spec(id, label, "変形", params)
}

pub(super) const SPECS: &[Spec] = &[
    repeat(
        "RepeatMoveEffect",
        "反復移動",
        &[
            SPAN,
            CURVE,
            MODE,
            CENTER,
            anim("X", "X", 0., -100000., 100000.).slider(-500., 500.),
            anim("Y", "Y", -100., -100000., 100000.).slider(-500., 500.),
            anim("Z", "Z", 0., -100000., 100000.).slider(-500., 500.),
        ],
    ),
    repeat("RepeatOpacityEffect", "反復不透明度", &[SPAN, CURVE, MODE, anim("Opacity", "不透明度", 0., 0., 100.)]),
    repeat(
        "RepeatRotateEffect",
        "反復回転",
        &[
            SPAN,
            CURVE,
            MODE,
            CENTER,
            anim("X", "X", 0., -100000., 100000.).slider(-360., 360.),
            anim("Y", "Y", 0., -100000., 100000.).slider(-360., 360.),
            anim("Z", "Z", 30., -100000., 100000.).slider(-360., 360.),
            flag("Is3D", "3D", false),
        ],
    ),
    repeat(
        "RepeatSkewEffect",
        "反復傾斜変形",
        &[
            SPAN,
            CURVE,
            MODE,
            CENTER,
            anim("AngleX", "X角度", 0., -100000., 100000.).slider(-90., 90.),
            anim("AngleY", "Y角度", 0., -100000., 100000.).slider(-90., 90.),
            choice("CenterPoint", "基準点", 0, CENTERS),
            anim("CenterX", "中心X", 0., -100000., 100000.).slider(-500., 500.),
            anim("CenterY", "中心Y", 0., -100000., 100000.).slider(-500., 500.),
        ],
    ),
    repeat(
        "RepeatZoomEffect",
        "反復拡大縮小",
        &[
            SPAN,
            CURVE,
            MODE,
            CENTER,
            anim("Zoom", "拡大率", 90., 0., 100000.).slider(0., 100.),
            anim("ZoomX", "横拡大率", 100., 0., 100000.).slider(0., 100.),
            anim("ZoomY", "縦拡大率", 100., 0., 100000.).slider(0., 100.),
        ],
    ),
    random(
        "RandomMoveEffect",
        "ランダム移動",
        &[
            anim("Span", "周期", 0.13, 0., 100000.).slider(0., 0.25),
            anim("X", "X", 100., 0., 100000.).slider(0., 500.),
            anim("Y", "Y", 100., 0., 100000.).slider(0., 500.),
            anim("Z", "Z", 0., 0., 100000.).slider(0., 500.),
        ],
    ),
    random(
        "RandomOpacityEffect",
        "ランダム不透明度",
        &[anim("Span", "周期", 0.13, 0., 100000.).slider(0., 0.25), anim("Opacity", "不透明度", 0., 0., 100.)],
    ),
    random(
        "RandomRotateEffect",
        "ランダム回転",
        &[
            anim("Span", "周期", 0.13, 0., 100000.).slider(0., 0.25),
            anim("X", "X", 0., 0., 100000.).slider(0., 360.),
            anim("Y", "Y", 0., 0., 100000.).slider(0., 360.),
            anim("Z", "Z", 30., 0., 100000.).slider(0., 360.),
            flag("Is3D", "3D", false),
        ],
    ),
    random(
        "RandomSkewEffect",
        "ランダム傾斜変形",
        &[
            anim("Span", "周期", 0.13, 0., 100000.).slider(0., 0.25),
            anim("AngleX", "X角度", 0., -100000., 100000.).slider(-90., 90.),
            anim("AngleY", "Y角度", 0., -100000., 100000.).slider(-90., 90.),
            choice("CenterPoint", "基準点", 0, CENTERS),
            anim("CenterX", "中心X", 0., -100000., 100000.).slider(-500., 500.),
            anim("CenterY", "中心Y", 0., -100000., 100000.).slider(-500., 500.),
        ],
    ),
    random(
        "RandomZoomEffect",
        "ランダム拡大縮小",
        &[
            anim("Span", "周期", 0.13, 0., 100000.).slider(0., 0.25),
            anim("Zoom", "拡大率", 0., 0., 800.),
            anim("ZoomX", "横拡大率", 100., 0., 800.),
            anim("ZoomY", "縦拡大率", 100., 0., 800.),
        ],
    ),
];

fn number(v: &Video<'_>, i: usize) -> String {
    v.p(i)
}
fn choose(v: &Video<'_>, index: usize) -> usize {
    v.n(index).round().max(0.) as usize
}
fn easing_rate(v: &Video<'_>, sec: &str, centered: bool) -> String {
    let span = v.p(0);
    let sec = if centered && (choose(v, 2) == 2 || choose(v, 1) == 11) {
        format!("({sec}+({span})/4)")
    } else {
        sec.to_owned()
    };
    let half = format!("(({span})/2)");
    let phase = format!("mod(({sec}),({span}))");
    let linear = format!("if(lt({phase},{half}),({phase})/({half}),1-mod(({phase}),({half}))/({half}))");
    if choose(v, 1) == 11 {
        return format!(
            "if(eq(({span}),0),0,if(gte(mod((({sec})+0.000001)/({span}),1),0.25),if(lt(mod((({sec})+0.000001)/({span}),1),0.75),1,0),0))"
        );
    }
    let t = "@";
    let mode = choose(v, 2);
    let typ = choose(v, 1);
    let ease = match typ {
        0 => t.to_string(),
        1 => format!("(1-cos(({t})*PI/2))"),
        2 => format!("({t})^2"),
        3 => format!("({t})^3"),
        4 => format!("({t})^4"),
        5 => format!("({t})^5"),
        6 => format!("if(eq({t},0),0,2^(10*(({t})-1)))"),
        7 => format!("(1-sqrt(max(0,1-({t})^2)))"),
        8 => format!("(({t})^2*(2.70158*({t})-1.70158))"),
        9 => format!("(56*({t})^5-105*({t})^4+60*({t})^3-10*({t})^2)"),
        10 => format!(
            "if(lt({t},1/11),1/64-7.5625*(1/22-({t}))^2,if(lt({t},3/11),1/16-7.5625*(2/11-({t}))^2,if(lt({t},7/11),1/4-7.5625*(5/11-({t}))^2,1-7.5625*(1-({t}))^2)))"
        ),
        _ => t.to_string(),
    };
    let in_expr = ease.replace(t, &format!("({linear})"));
    match mode {
        0 => in_expr,
        1 => format!("(1-({}) )", in_expr.replace(&linear, &format!("(1-({linear}))"))),
        3 => format!(
            "if(lt(({linear}),0.5),0.5*(1-({})),0.5+0.5*({}))",
            in_expr.replace(&linear, &format!("(1-2*({linear}))")),
            in_expr.replace(&linear, &format!("(2*({linear})-1)"))
        ),
        _ => format!(
            "if(lt(({linear}),0.5),0.5*({}),1-0.5*({}))",
            in_expr.replace(&linear, &format!("(2*({linear}))")),
            in_expr.replace(&linear, &format!("(2-2*({linear}))"))
        ),
    }
}
pub(super) fn repeat_value(v: &Video<'_>, value: &str, center: bool, opacity: bool) -> String {
    repeat_value_from(v, value, center, if opacity { "100" } else { "0" })
}

fn repeat_value_from(v: &Video<'_>, value: &str, center: bool, from: &str) -> String {
    let rate = easing_rate(v, &v.seconds(), center);
    let offset = if center { format!("-(({value})-({from}))/2") } else { "0".into() };
    let even = format!("(({offset})+({from}))");
    let odd = format!("(({offset})+({value}))");
    format!(
        "if(eq({},0),if(mod({},2),{odd},{even}),(({offset})+({from})+(({value})-({from}))*({rate})))",
        v.p(0),
        v.frame()
    )
}
pub(super) fn rand_value(v: &Video<'_>, param: usize) -> String {
    let span = v.p(0);
    let pos = format!("if(eq(({span}),0),({}),({})/({span}))", v.frame(), v.seconds());
    let base = format!("floor({pos})");
    let frac = format!("(({pos})-floor({pos}))");
    let hash = |index: &str| {
        format!(
            "(sin((({index})+{}+{})*12.9898)*43758.5453-floor(sin((({index})+{}+{})*12.9898)*43758.5453))",
            v.seed as f64, param, v.seed as f64, param
        )
    };
    let a = hash(&base);
    let b = hash(&format!("(({base})+1)"));
    format!("(({a})+(({b})-({a}))*({frac})^2*(3-2*({frac})))")
}

// Shared filters for sibling effects which need centered-plane transforms.
pub(super) fn append_rotate(out: &mut String, angle: &str, v: &Video<'_>) -> bool {
    let angle = v.time(angle, "t");
    write!(out, "rotate=angle='({angle})*PI/180':ow='hypot(iw,ih)':oh='hypot(iw,ih)':c=black@0:bilinear=0,").unwrap();
    true
}
pub(super) fn append_scale(out: &mut String, x: &str, y: &str, v: &Video<'_>) -> bool {
    let x = v.time(x, "t");
    let y = v.time(y, "t");
    let flags = if v.id() == "ZoomEffect" && v.on(3) { ":flags=neighbor" } else { "" };
    write!(out, "scale=w='max(1,round(iw*({x})))':h='max(1,round(ih*({y})))':eval=frame{flags},").unwrap();
    true
}
pub(super) fn append_move(out: &mut String, x: &str, y: &str, max_x: f32, max_y: f32, v: &Video<'_>) -> bool {
    let max_x = max_x.ceil();
    let max_y = max_y.ceil();
    let id = v.seed;
    let x = v.time(x, "t");
    let y = v.time(y, "t");
    write!(out,"format=rgba,split[move{id}][blank{id}];[blank{id}]colorchannelmixer=aa=0,pad=iw+{}:ih+{}:{max_x}:{max_y}:color=black@0[canvas{id}];[canvas{id}][move{id}]overlay=x='{max_x}+({x})':y='{max_y}+({y})':eval=frame:format=rgb:alpha=straight,",max_x*2.,max_y*2.).unwrap();
    true
}
fn depth_scale(v: &Video<'_>, z: &str) -> String {
    let original = v.clip.depth.z;
    format!(
        "if(lt(({original})+({z}),1000),if(lt({original},1000),(1-({original})/1000)/(1-(({original})+({z}))/1000),1),0)"
    )
}

pub(super) fn append_skew(out: &mut String, angles: [String; 2], index: usize, v: &Video<'_>) -> bool {
    let center = crate::document::SkewCenter::ALL[choose(v, index)];
    let mut angles = angles;
    for (i, angle) in angles.iter_mut().enumerate() {
        if !v.animated(index - 2 + i) && !v.on(index - 2 + i) { *angle = "0".into(); }
    }
    let pivot = [index+1, index+2].map(|i| if v.is_text { v.px(i) } else { v.p(i) });
    crate::export::skew_plane(out, angles, center, pivot, [0,0], v.project, v.is_text);
    true
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    match v.id() {
        "RepeatMoveEffect" => {
            if v.extent(4) == 0. && v.extent(5) == 0. && v.extent(6) == 0. {
                return false;
            }
            let x = repeat_value(v, &v.px(4), v.on(3), false);
            let y = repeat_value(v, &v.px(5), v.on(3), false);
            let z = repeat_value(v, &v.p(6), v.on(3), false);
            if v.extent(6) != 0. {
                let scale = depth_scale(v, &z);
                let _ = append_scale(out, &scale, &scale, v);
            }
            if v.extent(4) == 0. && v.extent(5) == 0. {
                return v.extent(6) != 0.;
            }
            append_move(out, &x, &y, v.extent(4), v.extent(5), v)
        }
        "RepeatOpacityEffect" => {
            let value = repeat_value(v, &number(v, 3), false, true);
            write!(out, "format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*clip(({value})/100,0,1)':i=nearest,format=rgba,").unwrap();
            false
        }
        "RepeatSkewEffect" | "RandomSkewEffect" => {
            let repeat = v.id() == "RepeatSkewEffect";
            let angle_offset = if repeat { 4 } else { 1 };
            if !(0..2).any(|k| v.animated(angle_offset + k) || v.n(angle_offset + k) != 0.) {
                return false;
            }
            let offset = if repeat { 4 } else { 1 };
            let x = if repeat {
                repeat_value(v, &number(v, offset), v.on(3), false)
            } else {
                let a = number(v, offset);
                let r = rand_value(v, 0);
                format!("(({a})*({r})-({a})/2)")
            };
            let y = if repeat {
                repeat_value(v, &number(v, offset + 1), v.on(3), false)
            } else {
                let a = number(v, offset + 1);
                let r = rand_value(v, 1);
                format!("(({a})*({r})-({a})/2)")
            };
            append_skew(out, [x, y], if repeat { 6 } else { 3 }, v)
        }
        "RepeatZoomEffect" | "RandomZoomEffect" => {
            let repeat = v.id() == "RepeatZoomEffect";
            let value_offset = if repeat { 4 } else { 1 };
            if !(0..3).any(|k| v.animated(value_offset + k) || v.n(value_offset + k) != 100.) {
                return false;
            }
            let i = if repeat { 4 } else { 1 };
            let factors: Vec<String> = (0..3)
                .map(|k| {
                    let val = number(v, i + k);
                    let value = if repeat {
                        repeat_value_from(v, &val, v.on(3), "100")
                    } else {
                        let r = rand_value(v, k);
                        format!("(100+(({val})-100)*({r}))")
                    };
                    format!("({value})/100")
                })
                .collect();
            let base_x = format!("({}*{})", factors[0], factors[1]);
            let base_y = format!("({}*{})", factors[0], factors[2]);
            append_scale(out, &base_x, &base_y, v)
        }
        "RandomMoveEffect" => {
            let x = format!("{}*(({})-0.5)", v.px(1), rand_value(v, 0));
            let y = format!("{}*(({})-0.5)", v.px(2), rand_value(v, 1));
            let z = format!("({}*({})-({})/2)", v.p(3), rand_value(v, 2), v.p(3));
            if v.extent(3) != 0. {
                let scale = depth_scale(v, &z);
                let _ = append_scale(out, &scale, &scale, v);
            }
            if v.extent(1) == 0. && v.extent(2) == 0. {
                return v.extent(3) != 0.;
            }
            append_move(out, &x, &y, v.extent(1), v.extent(2), v)
        }
        "RandomOpacityEffect" => {
            let a = number(v, 1);
            let r = rand_value(v, 0);
            write!(out, "format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*clip((100+(({a})-100)*({r}))/100,0,1)':i=nearest,format=rgba,")
                .unwrap();
            false
        }
        _ => unreachable!(),
    }
}
