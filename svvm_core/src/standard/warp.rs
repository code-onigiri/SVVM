use super::*;

const SHAPES: &[&str] = &["Background", "Circle", "Triangle", "Quadrilateral", "Pentagon", "Hexagon", "Star"];
pub(super) const SPECS: &[Spec] = &[
    spec(
        "MaskEffect",
        "マスク",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.).slider(-500., 500.),
            anim("Y", "Y", 0., -100000., 100000.).slider(-500., 500.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Angle", "角度", 0., -100000., 100000.).slider(-360., 360.),
            choice("ShapeType", "形状", 3, SHAPES),
            anim("Width", "幅", 100., 0., 100000.).slider(0., 1000.),
            anim("Height", "高さ", 100., 0., 100000.).slider(0., 1000.),
            anim("Blur", "ぼかし", 0., 0., 250.),
            flag("InvertMask", "反転", false),
        ],
    )
    .text("MaskData"),
    spec(
        "CropByAngleEffect",
        "斜めクリッピング",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Angle", "角度", 0., -100000., 100000.).slider(-360., 360.),
            anim("Blur", "ぼかし", 0., 0., 250.),
            anim("Width", "幅", 0., -100000., 100000.),
        ],
    ),
    spec(
        "ArcBendEffect",
        "湾曲",
        "変形",
        &[
            anim("BendAngle", "曲げ角度", 0., -100000., 100000.).slider(-360., 360.),
            anim("AxisAngle", "軸の角度", 0., -100000., 100000.).slider(-360., 360.),
            anim("Anchor", "アンカー", 50., 0., 100.),
        ],
    ),
    spec(
        "PolarTransformEffect",
        "極座標変換",
        "変形",
        &[anim("CoreWidth", "中心幅", 0., 0., 2000.), anim("TwistAngle", "渦巻き", 0., -2880., 2880.)],
    ),
    spec(
        "MeshDeformationEffect",
        "メッシュ変形",
        "変形",
        &[
            anim("Smoothness", "滑らかさ", 0., 0., 100.),
            anim("X0", "左上 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y0", "左上 Y", 0., -100000., 100000.).slider(-200., 200.),
            anim("X1", "右上 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y1", "右上 Y", 0., -100000., 100000.).slider(-200., 200.),
            anim("X2", "左下 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y2", "左下 Y", 0., -100000., 100000.).slider(-200., 200.),
            anim("X3", "右下 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y3", "右下 Y", 0., -100000., 100000.).slider(-200., 200.),
        ],
    )
    .text("MeshData"),
    spec(
        "TilingEffect",
        "画像ループ",
        "変形",
        &[anim("X", "横回数", 3., 1., 100000.).slider(1., 10.), anim("Y", "縦回数", 3., 1., 100000.).slider(1., 10.)],
    ),
];
