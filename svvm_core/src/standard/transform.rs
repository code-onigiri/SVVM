use super::*;

const HORIZONTAL: &[&str] = &["Origin", "Left", "Center", "Right", "Custom"];
const VERTICAL: &[&str] = &["Origin", "Top", "Center", "Bottom", "Custom"];
const AUTO_ZOOM_MODE: &[&str] = &["UpDown", "UpOnly", "DownOnly"];
const AUTO_ZOOM_TARGET: &[&str] = &["WidthHeight", "WidthOnly", "HeightOnly"];

pub(super) const SPECS: &[Spec] = &[
    spec(
        "DrawPositionEffect",
        "座標",
        "変形",
        &[
            anim("X", "X", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Y", "Y", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Z", "Z", 0., -100_000., 100_000.).slider(-500., 500.),
        ],
    ),
    spec(
        "ZoomEffect",
        "拡大縮小",
        "変形",
        &[
            anim("Zoom", "拡大率", 100., 0., 100_000.).slider(0., 100.),
            anim("ZoomX", "横方向", 100., 0., 100_000.).slider(0., 100.),
            anim("ZoomY", "縦方向", 100., 0., 100_000.).slider(0., 100.),
            flag("IsNearestNeighbor", "補間なし", false),
        ],
    ),
    spec(
        "RotateEffect",
        "回転",
        "変形",
        &[
            anim("X", "X", 0., -100_000., 100_000.).slider(-360., 360.),
            anim("Y", "Y", 0., -100_000., 100_000.).slider(-360., 360.),
            anim("Z", "Z", 0., -100_000., 100_000.).slider(-360., 360.),
            flag("Is3D", "3D", false),
        ],
    ),
    spec(
        "PolarDrawPositionEffect",
        "描画位置（極座標）",
        "変形",
        &[
            anim("Radius", "半径", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Angle", "角度", 0., -100_000., 100_000.).slider(-360., 360.),
            anim("Angle2", "角度2", 0., -100_000., 100_000.).slider(-360., 360.),
            flag("IsSyncRotation", "回転と同期", true),
        ],
    ),
    spec(
        "CenterPointEffect",
        "中心位置",
        "変形",
        &[
            choice("Horizontal", "横位置", 0, HORIZONTAL),
            choice("Vertical", "縦位置", 0, VERTICAL),
            anim("X", "X", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Y", "Y", 0., -100_000., 100_000.).slider(-500., 500.),
            flag("IsKeepPosition", "位置を維持", false),
        ],
    ),
    spec(
        "AutomaticZoomEffect",
        "画面内に収まるように拡大縮小",
        "変形",
        &[
            choice("AutomaticZoomMode", "拡大縮小", 2, AUTO_ZOOM_MODE),
            choice("AutomaticZoomTarget", "対象", 0, AUTO_ZOOM_TARGET),
            anim("AutomaticZoomMarginTop", "上下余白", 0., -100_000., 100_000.).slider(-100., 100.),
            anim("AutomaticZoomMarginLeft", "左右余白", 0., -100_000., 100_000.).slider(-100., 100.),
            flag("IgnoreRotation", "回転を無視", false),
        ],
    ),
    spec(
        "XYToPolarTransformEffect",
        "極座標変換（描画位置）",
        "変形",
        &[
            anim("XRange", "X範囲", 500., 0., 100_000.).slider(0., 500.),
            anim("ZRange", "Z範囲", 500., 0., 100_000.).slider(0., 500.),
            flag("IsClockwise", "時計回り", true),
            flag("IsSyncRotation", "回転と同期", true),
        ],
    ),
];
