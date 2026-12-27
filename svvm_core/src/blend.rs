use serde::{Deserialize, Serialize};

/// Numeric values are YMM4 Project.Blend identifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend {
    #[default]
    Normal = 0,
    Add = 1,
    Subtract = 2,
    Multiply = 3,
    Screen = 4,
    Overlay = 5,
    Lighter = 6,
    Darker = 7,
    Luminosity = 8,
    Color = 9,
    LinearBurn = 10,
    LinearLight = 11,
    Difference = 12,
    ColorBurn = 101,
    DarkerColor = 102,
    ColorDodge = 103,
    LinearDodge = 104,
    LighterColor = 105,
    SoftLight = 106,
    HardLight = 107,
    VividLight = 108,
    PinLight = 109,
    HardMix = 110,
    Exclusion = 111,
    Hue = 112,
    Saturation = 113,
    Dissolve = 114,
    Division = 115,
    DestinationOver = 116,
    DestinationOut = 117,
    SourceAtop = 118,
    XOR = 119,
    MaskInvert = 120,
}

impl Blend {
    pub const OPTIONS: &'static [(Self, &'static str)] = &[
        (Self::Normal, "通常"), (Self::Dissolve, "ディザ合成"),
        (Self::Darker, "比較（暗）"), (Self::Multiply, "乗算"),
        (Self::ColorBurn, "焼き込みカラー"), (Self::LinearBurn, "焼き込みリニア"),
        (Self::Lighter, "比較（明）"), (Self::Screen, "スクリーン"),
        (Self::ColorDodge, "覆い焼きカラー"), (Self::LinearDodge, "覆い焼きリニア"),
        (Self::Add, "加算"), (Self::Overlay, "オーバーレイ"), (Self::SoftLight, "ソフトライト"),
        (Self::HardLight, "ハードライト"), (Self::VividLight, "ビビッドライト"),
        (Self::LinearLight, "リニアライト"), (Self::PinLight, "ピンライト"),
        (Self::HardMix, "ハードミックス"), (Self::Difference, "差の絶対値"),
        (Self::Exclusion, "除外"), (Self::Subtract, "減算"), (Self::Division, "除算"),
        (Self::Hue, "色相"), (Self::Saturation, "彩度"), (Self::Color, "カラー"),
        (Self::Luminosity, "輝度"), (Self::LighterColor, "カラー比較（明）"), (Self::DarkerColor, "カラー比較（暗）"),
        (Self::DestinationOver, "背面に描画"), (Self::DestinationOut, "切り抜き"),
        (Self::SourceAtop, "背景の内側に描画"), (Self::XOR, "排他的論理和"),
        (Self::MaskInvert, "マスク反転"),
    ];

    pub fn is_normal(&self) -> bool { *self == Self::Normal }

    pub fn label(self) -> &'static str {
        Self::OPTIONS.iter().find(|(mode, _)| *mode == self).unwrap().1
    }

    pub fn decode(value: Option<&serde_json::Value>) -> Option<Self> {
        let Some(value) = value.filter(|v| !v.is_null()) else { return Some(Self::Normal) };
        if let Some(id) = value.as_i64() {
            Self::OPTIONS.iter().find(|(mode, _)| *mode as i64 == id).map(|&(mode, _)| mode)
        } else {
            Self::deserialize(value).ok()
        }
    }

    pub fn removes_alpha(self) -> bool {
        matches!(self, Self::DestinationOut | Self::XOR)
    }
}
