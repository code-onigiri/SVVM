use super::*;

pub const TONES: &[&str] = &[
    "Custom", "Bleep", "A0", "AS0", "B0", "C1", "CS1", "D1", "DS1", "E1", "F1", "FS1", "G1", "GS1", "A1", "AS1", "B1",
    "C2", "CS2", "D2", "DS2", "E2", "F2", "FS2", "G2", "GS2", "A2", "AS2", "B2", "C3", "CS3", "D3", "DS3", "E3", "F3",
    "FS3", "G3", "GS3", "A3", "AS3", "B3", "C4", "CS4", "D4", "DS4", "E4", "F4", "FS4", "G4", "GS4", "A4", "AS4", "B4",
    "C5", "CS5", "D5", "DS5", "E5", "F5", "FS5", "G5", "GS5", "A5", "AS5", "B5", "C6", "CS6", "D6", "DS6", "E6", "F6",
    "FS6", "G6", "GS6", "A6", "AS6", "B6", "C7", "CS7", "D7", "DS7", "E7", "F7", "FS7", "G7", "GS7", "A7", "AS7", "B7",
    "C8",
];
pub const PITCH_TYPES: &[&str] = &["Percent", "Octaves", "Semitones"];
pub const WAVEFORMS: &[&str] = &["Sine", "Square", "Triangle", "Sawtooth"];
pub const NOISE_TYPES: &[&str] = &["White", "Pink", "Brown", "Blue", "Violet"];

pub(super) const SPECS: &[Spec] = &[
    spec(
        "PitchEffect",
        "音程",
        "音声",
        &[
            choice("PitchType", "単位", 0, PITCH_TYPES),
            fixed("PitchValue", "音程", 100., -48., 1600.),
            choice("Algorithm", "アルゴリズム", 0, &["Sola", "PhaseVocoderPhaseLocking"]),
        ],
    ),
    spec(
        "TimeStretchEffect",
        "再生速度（音程維持）",
        "音声",
        &[
            scalar("Rate", "再生速度 (%)", 100., 10., 10000.).slider(10., 100.),
            choice("Algorithm", "アルゴリズム", 0, &["Sola", "PhaseVocoderPhaseLocking"]),
        ],
    ),
    spec(
        "PlaybackRateEffect",
        "再生速度",
        "音声",
        &[
            fixed("Rate2", "再生速度 (%)", 100., -10000., 10000.).slider(-100., 100.),
            choice("PlaybackRateAudioProcessingMode", "音声処理", 0, &["Resampling", "Sola"]),
        ],
    ),
    spec(
        "AcousticWaveEffect",
        "音波",
        "音声",
        &[
            anim("Amplitude", "振幅 (%)", 50., 0., 10000.).slider(0., 100.),
            anim("Strength", "強さ (%)", 100., 0., 100.).slider(0., 100.),
            choice("Type", "波形", 0, WAVEFORMS),
            choice("Tone", "音程", 1, TONES),
            anim("Frequency", "周波数 (Hz)", 1000., 20., 20000.).slider(20., 1000.),
        ],
    ),
    spec(
        "NoiseEffect",
        "ノイズ",
        "音声",
        &[
            choice("NoiseType", "種類", 0, NOISE_TYPES),
            anim("Amplitude", "振幅 (%)", 50., 0., 10000.).slider(0., 100.),
            anim("Strength", "強さ (%)", 100., 0., 100.).slider(0., 100.),
            flag("IsStereo", "ステレオ", true),
        ],
    ),
];
