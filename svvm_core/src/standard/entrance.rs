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
