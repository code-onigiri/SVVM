use super::*;

pub const ID: &str = "Lut3DEffect";
pub(super) const SPECS: &[Spec] = &[spec(
    ID,
    "3D LUT (.cube)",
    "色",
    &[
        anim("Strength", "強度", 100., 0., 100.),
        choice("Interpolation", "補間", 2, &["Nearest", "Trilinear", "Tetrahedral"]),
    ],
)
.file("FilePath")];
