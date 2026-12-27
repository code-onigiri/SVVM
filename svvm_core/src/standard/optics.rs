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
