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
