use super::*;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "FlangerEffect",
        "フランジャー",
        "音声",
        &[
            anim("Strength", "強さ", 100., 0., 100.),
            fixed("LfoFrequency", "LFO周波数", 1., 0., 100.),
            fixed("Width", "幅", 3., 0., 100000.),
            fixed("Depth", "深さ", 50., 0., 100.),
            fixed("Feedback", "フィードバック", 0., 0., 100.),
            flag("Inverted", "反転", false),
        ],
    ),
    spec(
        "AutoWahEffect",
        "オートワウ",
        "音声",
        &[
            anim("Strength", "強さ", 100., 0., 100.),
            fixed("MinFrequency", "最小周波数", 30., 0., 192000.),
            fixed("MaxFrequency", "最大周波数", 2000., 0., 192000.),
            fixed("Q", "Q", 0.5, 0., 100000.),
            fixed("Attack", "アタック", 0.01, 0.01, 5.),
            fixed("Release", "リリース", 0.05, 0.01, 5.),
        ],
    ),
    spec(
        "PhaserEffect",
        "フェイザー",
        "音声",
        &[
            anim("Strength", "強さ", 100., 0., 100.),
            fixed("LfoFrequency", "LFO周波数", 1., 0., 192000.),
            fixed("MinFrequency", "最小周波数", 300., 0., 192000.),
            fixed("MaxFrequency", "最大周波数", 3000., 0., 192000.),
            fixed("Q", "Q", 0.5, 0., 100000.),
        ],
    ),
    spec(
        "WahWahEffect",
        "ワウワウ",
        "音声",
        &[
            anim("Strength", "強さ", 100., 0., 100.),
            fixed("LfoFrequency", "LFO周波数", 1., 0., 192000.),
            fixed("MinFrequency", "最小周波数", 300., 0., 192000.),
            fixed("MaxFrequency", "最大周波数", 1500., 0., 192000.),
            fixed("Q", "Q", 0.5, 0., 100000.),
        ],
    ),
    spec(
        "RobotEffect",
        "ロボット化",
        "音声",
        &[
            anim("Strength", "強さ", 100., 0., 100.),
            scalar("FftSize", "FFTサイズ", 10., 8., 12.),
            scalar("HopSize", "ホップサイズ", 0., 0., 100.),
        ],
    ),
];
