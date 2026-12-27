use super::*;

const ORIGINS: &[&str] = &[
    "BottomRight",
    "BottomLeft",
    "TopLeft",
    "TopRight",
    "Right",
    "Left",
    "Top",
    "Bottom",
];

pub(super) const SPECS: &[Spec] = &[spec(
    "PageTurnEffect",
    "ページめくり",
    "変形",
    &[
        anim("Progress", "めくり度合い", 50., 0., 100.),
        choice("Origin", "めくり始めの位置", 0, ORIGINS),
        anim("Radius", "丸みの半径", 200., 1., 4000.).slider(10., 500.),
        anim("Shadow", "影の濃さ", 50., 0., 100.),
        anim("BackLightness", "裏面の明るさ", 60., 0., 100.),
    ],
)];
