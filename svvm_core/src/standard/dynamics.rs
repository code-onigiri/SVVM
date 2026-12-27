use super::*;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "ExpanderEffect",
        "エクスパンダー",
        "音声",
        &[
            fixed("Ratio", "比率", 2., 0., 32.),
            fixed("Threshold", "しきい値", -12., -60., 0.),
            fixed("MakeupGain", "増幅", 0., -80., 80.),
            fixed("Attack", "アタック", 0.03, 0.01, 5.),
            fixed("Release", "リリース", 0.12, 0.001, 30.),
            scalar("MinAmplitudeDb", "最小振幅", -120., -100000., 0.),
        ],
    ),
    spec(
        "NoiseGateEffect",
        "ノイズゲート",
        "音声",
        &[
            fixed("Ratio", "比率", 2., 0., 32.),
            fixed("Threshold", "しきい値", -12., -60., 0.),
            fixed("MakeupGain", "増幅", 0., -80., 80.),
            fixed("Attack", "アタック", 0.03, 0.01, 5.),
            fixed("Release", "リリース", 0.12, 0.001, 30.),
            scalar("MinAmplitudeDb", "最小振幅", -120., -100000., 0.),
        ],
    ),
    spec(
        "TubeDistortionEffect",
        "チューブディストーション（ソフトクリップ近似）",
        "音声",
        &[
            fixed("Strength", "強さ", 100., 0., 100.),
            fixed("InputGain", "入力ゲイン", 12., -60., 60.),
            fixed("OutputGain", "出力ゲイン", -12., -60., 60.),
            fixed("Q", "Q", 0.5, 0., 100000.),
            fixed("Dist", "歪み", 5., 0., 60.),
            scalar("Rh", "高域フィルター", 0.995, 0., 1.),
            scalar("Rl", "低域フィルター", 0.5, 0., 1.),
        ],
    ),
    spec(
        "EchoEffect",
        "エコー（aecho近似）",
        "音声",
        &[
            fixed("Strength", "強さ", 100., 0., 100.),
            fixed("Delay", "遅延 (ms)", 100., 0., 100000.),
            fixed("Feedback", "フィードバック", 50., 0., 100.),
        ],
    ),
    spec(
        "AudioNoiseReductionEffect",
        "ノイズ除去",
        "音声",
        &[fixed("Attenuation", "減衰量 (dB)", -15., -40., 0.), fixed("Sensitivity", "感度", 100., 100., 300.)],
    ),
    spec(
        "AiNoiseReductionEffect",
        "AIノイズ除去（RNNoise、afftdnフォールバック）",
        "音声",
        &[fixed("Strength", "強さ", 100., 0., 100.)],
    ),
];
