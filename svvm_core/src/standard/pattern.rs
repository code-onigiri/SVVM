use super::*;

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
    spec(
        "StripePatternEffect",
        "ストライプ",
        "色",
        &[
            anim("Angle", "角度", 0., -100000., 100000.).slider(-180., 180.),
            anim("Period", "間隔", 32., 1., 100000.).slider(1., 256.),
            anim("Width", "線幅", 8., 0., 100000.).slider(0., 128.),
            anim("Offset", "オフセット", 0., -100000., 100000.).slider(-256., 256.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            flag("Cutout", "切り抜き", false),
        ],
    )
    .color("Color", 0xff000000),
];
