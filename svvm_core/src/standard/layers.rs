use super::*;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "BackgroundImageEffect",
        "背景画像",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Zoom", "拡大率", 100., 0., 100000.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            anim("Top", "上", 0., 0., 100000.),
            anim("Bottom", "下", 0., 0., 100000.),
            anim("Left", "左", 0., 0., 100000.),
            anim("Right", "右", 0., 0., 100000.),
        ],
    )
    .file("FilePath"),
    spec(
        "TextureEffect",
        "テクスチャ",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Zoom", "拡大率", 100., 0., 100000.),
            anim("Rotation", "回転", 0., -100000., 100000.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            scalar("ContentOffset", "再生位置", 0., -100000., 100000.),
            flag("IsInverted", "反転", false),
        ],
    )
    .file("FilePath"),
    spec(
        "DisplacementMapEffect",
        "ディスプレイスメントマップ",
        "加工",
        &[
            choice("Mode", "モード", 0, &["Move", "Scale", "Rotate"]),
            anim("XScale", "変形X", 0., -100000., 100000.),
            anim("YScale", "変形Y", 0., -100000., 100000.),
            anim("Blur", "ぼかし", 10., 0., 250.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            scalar("ContentOffset", "再生位置", 0., -100000., 100000.),
            flag("IsPatternMapPreviewEnabled", "マップを表示", false),
            anim("ScaleX", "拡大X", 100., 10., 100000.),
            anim("ScaleY", "拡大Y", 100., 10., 100000.),
            anim("CenterX", "中心X", 0., -100000., 100000.),
            anim("CenterY", "中心Y", 0., -100000., 100000.),
            anim("Angle", "角度", 0., -100000., 100000.),
            anim("BrushX", "画像X", 0., -100000., 100000.),
            anim("BrushY", "画像Y", 0., -100000., 100000.),
            anim("BrushZoom", "画像拡大率", 100., 0., 100000.),
            anim("BrushAngle", "画像回転", 0., -100000., 100000.),
            anim("BrushAspect", "縦横比", 0., -100., 100.),
            flag("IsInverted", "画像反転", false),
            choice("ExtendModeX", "横方向", 1, &["Clamp", "Wrap", "Mirror"]),
            choice("ExtendModeY", "縦方向", 1, &["Clamp", "Wrap", "Mirror"]),
        ],
    )
    .file("FilePath"),
    spec(
        "InOutTransitionEffect",
        "場面切り替え",
        "加工",
        &[
            anim("Tolerance", "ぼかし", 3., -50., 450.),
            anim("Angle", "角度", 0., -100000., 100000.),
            flag("KeepAspect", "縦横比を維持", true),
            flag("IsFixedCoveringScale", "全体を覆う", false),
            flag("IsInEffect", "イン", true),
            flag("IsReversedInEffect", "イン反転", false),
            flag("IsOutEffect", "アウト", true),
            flag("IsReversedOutEffect", "アウト反転", false),
            scalar("EffectTimeSeconds", "効果時間", 1., 0., 100000.),
            choice(
                "EasingType",
                "イージング種別",
                0,
                &[
                    "Linear", "Sine", "Quad", "Cubic", "Quart", "Quint", "Expo", "Circ", "Back", "Elastic", "Bounce",
                    "Jump",
                ],
            ),
            choice("EasingMode", "イージングモード", 2, &["In", "Out", "InOut", "OutIn"]),
        ],
    )
    .file("File"),
    spec(
        "ComicBalloonEffect",
        "漫画吹き出し・集中線",
        "加工",
        &[
            scalar("Padding", "余白", 24., 0., 500.),
            scalar("Outline", "枠の太さ", 5., 0., 100.),
            scalar("Lines", "集中線の本数", 72., 0., 500.),
        ],
    )
    .color("FillColor", 0xffffffff)
    .color2("LineColor", 0xff17131f),
];
