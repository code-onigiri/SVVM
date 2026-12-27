use super::*;

pub const TYPES: &[&str] = &["Fractal", "Random", "Block", "Perlin", "Cellular", "Voronoi", "Simplex", "Curl", "Marble", "Flow"];
pub const IDS: [u8; 10] = [0, 3, 100, 101, 102, 103, 104, 105, 106, 107];

pub fn legacy(id: &str, len: usize) -> bool {
    matches!((id, len), ("NoiseEffect", 6) | ("NoiseColorShiftEffect" | "NoiseDisplacementMapEffect", 7 | 9))
}

// Keep existing parameter indices stable for saved animations.
macro_rules! parameters {
    ($($prefix:expr),* $(,)?) => { &[
        $($prefix,)*
        anim("NoiseParameter.Levels", "階調数", 256., 2., 256.),
        anim("NoiseParameter.Octaves", "オクターブ", 5., 0., 32.),
        anim("NoiseParameter.Lacunarity", "周波数倍率", 2., 1., 4.),
        anim("NoiseParameter.Gain", "ゲイン", 0.5, 0., 1.),
        choice("NoiseParameter.FractalMode", "合成方法", 0, &["Normal", "Turbulence", "Ridged"]),
        anim("NoiseParameter.WarpStrength", "歪みの強さ", 0., 0., 100000.).slider(0., 100.),
        anim("NoiseParameter.WarpScale", "歪みの大きさ", 100., 1., 100000.).slider(1., 500.),
        anim("NoiseParameter.X", "位置 X", 0., -100000., 100000.).slider(-500., 500.),
        anim("NoiseParameter.Y", "位置 Y", 0., -100000., 100000.).slider(-500., 500.),
        anim("NoiseParameter.Z", "位置 Z", 0., -100000., 100000.).slider(-500., 500.),
        anim("NoiseParameter.SpeedX", "速度 X", 0., -100000., 100000.).slider(-10., 10.),
        anim("NoiseParameter.SpeedY", "速度 Y", 0., -100000., 100000.).slider(-10., 10.),
        anim("NoiseParameter.SpeedZ", "速度 Z", 0., -100000., 100000.).slider(-10., 10.),
        anim("NoiseParameter.Size", "サイズ", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.ScaleX", "横倍率", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.ScaleY", "縦倍率", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.ScaleZ", "奥行き倍率", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.Angle", "角度", 0., -100000., 100000.).slider(-360., 360.),
        choice("NoiseParameter.DistanceMode", "距離", 0, &["Euclidean", "Manhattan", "Chebyshev"]),
        choice("NoiseParameter.CellularOutput", "セル出力", 0, &["F1", "F2", "Difference"]),
        choice("NoiseParameter.VoronoiOutput", "ボロノイ出力", 0, &["CellValue", "Edge"]),
        anim("NoiseParameter.StripeInterval", "縞の間隔", 64., 1., 2000.),
        anim("NoiseParameter.StripeWarpAmount", "縞の歪み", 100., 0., 1000.),
        anim("NoiseParameter.FlowAmount", "流れの強さ", 100., 0., 1000.),
    ] };
}
pub const MAP: &[Param] = parameters![
    choice("Mode", "モード", 0, &["Move", "Scale", "Rotate"]),
    anim("XScale", "X", 0., -100000., 100000.).slider(-500., 500.),
    anim("YScale", "Y", 0., -100000., 100000.).slider(-500., 500.),
    anim("Blur", "ぼかし", 0., 0., 250.),
    choice("NoiseType", "種類", 3, TYPES),
    anim("NoiseParameter.Strength", "ノイズ強さ", 100., 0., 200.),
    anim("NoiseParameter.Threshold", "しきい値", 0., 0., 100.),
    anim("CenterX", "中心X", 0., -100000., 100000.).slider(-500., 500.),
    anim("CenterY", "中心Y", 0., -100000., 100000.).slider(-500., 500.),
];
pub(super) const SPECS: &[Spec] = &[
    spec("NoiseEffect", "ノイズ", "加工", parameters![
        choice("NoiseType", "種類", 0, TYPES),
        anim("NoiseParameter.Strength", "強さ", 100., 0., 200.),
        anim("NoiseParameter.Threshold", "しきい値", 0., 0., 100.),
        flag("IsColor", "カラー", false), flag("IsAlpha", "アルファ", true), flag("IsUniqueSeed", "個別シード値", false),
    ]),
    spec("NoiseDisplacementMapEffect", "ノイズディスプレイスメントマップ", "変形", MAP),
    spec("NoiseColorShiftEffect", "ノイズカラーシフト", "色", MAP),
];
