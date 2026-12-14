use serde::{Deserialize, Serialize};

/// Numeric values are YMM4 Project.Blend identifiers, not FFmpeg mode IDs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Blend {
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

    // Direct2D HSL uses weighted luminance and max-minus-min saturation.
    // A hue is a ray from gray: rescale its RGB deltas until the requested
    // saturation or the first gamut boundary, whichever comes first.
    fn color_filter(self) -> String {
        let channel = |c: &str| {
            let bg = "0.30*r(X,Y)+0.59*g(X,Y)+0.11*b(X,Y)";
            let fg = "0.30*r(X+W/2,Y)+0.59*g(X+W/2,Y)+0.11*b(X+W/2,Y)";
            if matches!(self, Self::LighterColor | Self::DarkerColor) {
                let test = if self == Self::LighterColor { "gt" } else { "lt" };
                return format!("if({test}({fg},{bg}),{c}(X+W/2,Y),{c}(X,Y))");
            }
            let (x, lum) = if matches!(self, Self::Hue | Self::Color) { ("X+W/2", fg) } else { ("X", bg) };
            let target = if self == Self::Luminosity { fg } else { bg };
            let sat = match self {
                Self::Hue => "max(r(X,Y),max(g(X,Y),b(X,Y)))-min(r(X,Y),min(g(X,Y),b(X,Y)))",
                Self::Saturation => "max(r(X+W/2,Y),max(g(X+W/2,Y),b(X+W/2,Y)))-min(r(X+W/2,Y),min(g(X+W/2,Y),b(X+W/2,Y)))",
                _ => "ld(3)-ld(2)",
            };
            format!("st(0,{lum});st(1,{target});st(2,min(r({x},Y),min(g({x},Y),b({x},Y))));\
                st(3,max(r({x},Y),max(g({x},Y),b({x},Y))));\
                st(4,min(({sat})/max(1,ld(3)-ld(2)),min(ld(1)/max(0.00001,ld(0)-ld(2)),(255-ld(1))/max(0.00001,ld(3)-ld(0)))));\
                clip(round(ld(1)+({c}({x},Y)-ld(0))*ld(4)),0,255)")
        };
        format!("hstack,geq=r='{}':g='{}':b='{}':i=nearest,crop=iw/2:ih:0:0", channel("r"), channel("g"), channel("b"))
    }

    /// Both inputs cover the canvas; source alpha includes fades and clipping.
    pub fn composite(self, filters: &mut Vec<String>, base: &str, source: &str, out: &str, alpha: bool) {
        let mode = match self {
            Self::Normal => {
                filters.push(format!("[{base}][{source}]overlay=format=auto:alpha=straight[{out}]"));
                return;
            }
            Self::Dissolve => {
                let noise = "mod(abs(sin(X*12.9898+Y*78.233)*43758.5453),1)";
                filters.push(format!("[{source}]format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255*gt(alpha(X,Y),255*{noise})':i=nearest,format=rgba[{out}dots];[{base}][{out}dots]overlay=format=auto:alpha=straight[{out}]"));
                return;
            }
            Self::MaskInvert => {
                filters.push(format!("[{base}]format=gbrap,split[{out}back][{out}tap];[{out}tap]alphaextract[{out}alpha];[{out}back]premultiply=inplace=1,split[{out}d][{out}inv];[{out}inv]negate=components=r+g+b[{out}inverse]"));
                filters.push(format!("[{source}]format=gbrap,premultiply=inplace=1,split[{out}s][{out}mask];[{out}mask]geq=r='255-alpha(X,Y)':g='255-alpha(X,Y)':b='255-alpha(X,Y)':i=nearest[{out}keep]"));
                filters.push(format!("[{out}d][{out}keep]blend=all_mode=multiply[{out}old];[{out}s][{out}inverse]blend=all_mode=multiply[{out}new];[{out}old][{out}new]blend=all_mode=addition[{out}sum];[{out}sum][{out}alpha]alphamerge,format=gbrap,unpremultiply=inplace=1,format=rgba[{out}]"));
                return;
            }
            Self::Hue | Self::Saturation | Self::Color | Self::Luminosity | Self::DarkerColor | Self::LighterColor => "",
            Self::DestinationOver => {
                filters.push(format!("[{source}][{base}]overlay=format=auto:alpha=straight[{out}]"));
                return;
            }
            Self::Add | Self::DestinationOut | Self::SourceAtop | Self::XOR => {
                // Porter-Duff factors operate on premultiplied RGBA, including alpha.
                filters.push(format!("[{base}]format=gbrap,premultiply=inplace=1[{out}d]"));
                filters.push(format!("[{source}]format=gbrap,premultiply=inplace=1[{out}s]"));
                let mask = |input: &str, coverage: &str, invert: bool, target: &str| {
                    let value = if invert { "255-alpha(X,Y)" } else { "alpha(X,Y)" };
                    format!("[{out}{coverage}]geq=r='{value}':g='{value}':b='{value}':a='{value}':i=nearest[{out}{target}mask];[{out}{input}][{out}{target}mask]blend=all_mode=multiply[{out}{target}]")
                };
                match self {
                    Self::Add => filters.push(format!("[{out}d][{out}s]blend=all_mode=addition[{out}sum]")),
                    Self::DestinationOut => filters.push(mask("d", "s", true, "sum")),
                    _ => {
                        filters.push(format!("[{out}d]split[{out}dc][{out}da];[{out}s]split[{out}sc][{out}sa]"));
                        filters.push(mask("dc", "sa", true, "back"));
                        filters.push(mask("sc", "da", self == Self::XOR, "front"));
                        filters.push(format!("[{out}back][{out}front]blend=all_mode=addition[{out}sum]"));
                    }
                }
                filters.push(format!("[{out}sum]unpremultiply=inplace=1,format=rgba[{out}]"));
                return;
            }
            Self::Multiply => "all_mode=multiply",
            Self::Screen => "all_mode=screen",
            Self::Darker => "all_mode=darken",
            Self::Lighter => "all_mode=lighten",
            Self::Subtract => "all_mode=subtract",
            Self::LinearBurn => "all_expr='max(0,A+B-255)'",
            Self::LinearDodge => "all_mode=addition",
            Self::Difference => "all_mode=difference",
            Self::Exclusion => "all_mode=exclusion",
            Self::Overlay => "all_mode=overlay",
            Self::HardLight => "all_mode=hardlight",
            Self::SoftLight => "all_mode=softlight",
            Self::LinearLight => "all_mode=linearlight",
            Self::VividLight => "all_mode=vividlight",
            Self::PinLight => "all_mode=pinlight",
            Self::HardMix => "all_mode=hardmix",
            Self::ColorBurn => "all_expr='if(eq(A,255),255,if(eq(B,0),0,max(0,255-(255-A)*255/B)))'",
            Self::ColorDodge => "all_expr='if(eq(A,0),0,if(eq(B,255),255,min(255,A*255/(255-B))))'",
            Self::Division => "all_expr='if(eq(B,0),255,min(255,A*255/B))'",
        };
        // Blend only the overlap. Outside backdrop coverage the source keeps its own RGB.
        let parts = if alpha { 3 } else { 2 };
        let mask = if alpha { format!("[{out}mask]") } else { String::new() };
        filters.push(format!("[{base}]format=rgba,split={parts}[{out}bg][{out}a]{mask}"));
        let original = if alpha { format!("[{out}original]") } else { String::new() };
        filters.push(format!("[{source}]format=rgba,split={parts}[{out}alpha][{out}b]{original}"));
        let operation = if mode.is_empty() { self.color_filter() } else { format!("blend={mode}") };
        filters.push(format!("[{out}a]format=gbrp[{out}rgb];[{out}b]format=gbrp[{out}src];[{out}rgb][{out}src]{operation}[{out}mix]"));
        let color = if alpha {
            filters.push(format!("[{out}mask]alphaextract,format=gbrp[{out}coverage];[{out}original]format=gbrp[{out}raw];[{out}raw][{out}mix][{out}coverage]maskedmerge[{out}color]"));
            "color"
        } else { "mix" };
        filters.push(format!("[{out}alpha]alphaextract[{out}opacity];[{out}{color}][{out}opacity]alphamerge[{out}fg];[{out}bg][{out}fg]overlay=format=auto:alpha=straight[{out}]"));
    }
}

#[cfg(test)]
mod tests {
    use super::Blend;
    use std::process::Command;

    #[test]
    fn color_blending_preserves_source_coverage_and_porter_duff_alpha() {
        for (mode, background, expected) in [
            (Blend::Multiply, "0x804020", [96, 48, 24, 255]),
            (Blend::Screen, "0x804020", [160, 112, 88, 255]),
            (Blend::Multiply, "black@0", [128, 128, 128, 128]),
            (Blend::Add, "0x804020", [192, 128, 96, 255]),
            (Blend::DestinationOut, "0x804020", [128, 64, 32, 127]),
            (Blend::SourceAtop, "black@0", [0, 0, 0, 0]),
            (Blend::XOR, "0x804020", [128, 64, 32, 127]),
            (Blend::Color, "0x804020", [104, 72, 56, 255]),
            (Blend::Saturation, "0x804020", [104, 72, 56, 255]),
            (Blend::Luminosity, "0x804020", [152, 88, 56, 255]),
            (Blend::LighterColor, "0x804020", [128, 96, 80, 255]),
            (Blend::DarkerColor, "0x804020", [128, 64, 32, 255]),
            (Blend::MaskInvert, "0x804020", [96, 80, 72, 255]),
        ] {
            let mut graph = vec![
                format!("color=c={background}:s=4x4:d=1,format=rgba[bg]"),
                "color=c=0x808080@0.5:s=4x4:d=1,format=rgba[fg]".into(),
            ];
            mode.composite(&mut graph, "bg", "fg", "out", true);
            let output = Command::new("ffmpeg").args(["-v", "error", "-filter_complex_threads", "1",
                "-filter_complex", &graph.join(";"), "-map", "[out]", "-frames:v", "1",
                "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{mode:?}: {}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(output.stdout.len(), 4 * 4 * 4);
            for pixel in output.stdout.chunks_exact(4) {
                assert!(pixel.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 3),
                    "{mode:?} on {background}: {pixel:?} != {expected:?}");
            }
        }
    }
}
