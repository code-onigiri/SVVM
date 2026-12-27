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
