use super::*;

const TONES: &[&str] = &[
    "Custom", "Bleep", "A0", "AS0", "B0", "C1", "CS1", "D1", "DS1", "E1", "F1", "FS1", "G1", "GS1", "A1", "AS1", "B1",
    "C2", "CS2", "D2", "DS2", "E2", "F2", "FS2", "G2", "GS2", "A2", "AS2", "B2", "C3", "CS3", "D3", "DS3", "E3", "F3",
    "FS3", "G3", "GS3", "A3", "AS3", "B3", "C4", "CS4", "D4", "DS4", "E4", "F4", "FS4", "G4", "GS4", "A4", "AS4", "B4",
    "C5", "CS5", "D5", "DS5", "E5", "F5", "FS5", "G5", "GS5", "A5", "AS5", "B5", "C6", "CS6", "D6", "DS6", "E6", "F6",
    "FS6", "G6", "GS6", "A6", "AS6", "B6", "C7", "CS7", "D7", "DS7", "E7", "F7", "FS7", "G7", "GS7", "A7", "AS7", "B7",
    "C8",
];
const PITCH_TYPES: &[&str] = &["Percent", "Octaves", "Semitones"];
const WAVEFORMS: &[&str] = &["Sine", "Square", "Triangle", "Sawtooth"];
const NOISE_TYPES: &[&str] = &["White", "Pink", "Brown", "Blue", "Violet"];

fn choice_index(value: f32, kind: &str, names: &[&str]) -> Result<usize, String> {
    if !value.is_finite() || value.fract() != 0. || !(0. ..names.len() as f32).contains(&value) {
        return Err(format!(
            "unsupported {kind} value {value}; expected an integer index 0..={} ({})",
            names.len() - 1,
            names.join(", ")
        ));
    }
    Ok(value as usize)
}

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

use crate::audio::append_tempo as atempo;

fn phase_sample_offset(elapsed: f64, rate: u32) -> u64 {
    (elapsed * f64::from(rate)).round() as u64
}

pub(super) fn decode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id == "AcousticWaveEffect"
        && let Some(value) = fields.get_mut("Tone")
        && let Some(hz_milli) = value.as_f64()
    {
        let index = if hz_milli == 0. {
            0
        } else if hz_milli == 1_000_000. {
            1
        } else {
            let index = (2. + 12. * (hz_milli / 27_500.).log2()).round();
            if !index.is_finite() || !(2.0..TONES.len() as f64).contains(&index) {
                return Err(format!("Tone: unsupported frequency {hz_milli} mHz"));
            }
            index as usize
        };
        *value = serde_json::json!(index);
    }
    if id != "PitchEffect" {
        return Ok(());
    }
    let ty = fields.get("PitchType").and_then(serde_json::Value::as_str).unwrap_or("Percent").to_owned();
    if !PITCH_TYPES.contains(&ty.as_str()) {
        return Err(format!("unsupported pitch type {ty}; expected {}", PITCH_TYPES.join(", ")));
    }
    let value = fields.remove("PitchValue");
    let Some(value) = value else {
        if ty != "Percent" {
            fields.insert("PitchValue".into(), serde_json::json!(0));
        }
        return Ok(());
    };
    let key = match ty.as_str() {
        "Percent" => "Percent2",
        "Octaves" => "Octave2",
        "Semitones" => "Semitone2",
        _ => return Err(format!("unsupported pitch type {ty}; expected {}", PITCH_TYPES.join(", "))),
    };
    let animation = value.get(key).cloned().ok_or_else(|| format!("PitchValue: missing {key}"))?;
    fields.insert("PitchValue".into(), animation);
    Ok(())
}

pub(super) fn encode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id != "PitchEffect" {
        return Ok(());
    }
    let ty = fields.get("PitchType").and_then(serde_json::Value::as_str).unwrap_or("Percent");
    let (key, concrete) = match ty {
        "Percent" => ("Percent2", "PitchPercentages"),
        "Octaves" => ("Octave2", "PitchOctaves"),
        "Semitones" => ("Semitone2", "PitchSemitones"),
        _ => return Err(format!("unsupported pitch type {ty}; expected {}", PITCH_TYPES.join(", "))),
    };
    let animation = fields.remove("PitchValue").ok_or("PitchValue: missing animation")?;
    fields.insert(
        "PitchValue".into(),
        serde_json::json!({
            "$type": format!("YukkuriMovieMaker.Project.Effects.Audio.{concrete}, YukkuriMovieMaker"),
            (key): animation,
        }),
    );
    Ok(())
}

pub(super) fn render(out: &mut String, a: &Audio<'_>) {
    match a.id() {
        "PitchEffect" => {
            let value = f64::from(a.n(1));
            let unit = match choice_index(a.n(0), "pitch unit", PITCH_TYPES) {
                Ok(unit) => unit,
                Err(error) => {
                    a.fail(error);
                    return;
                }
            };
            let range = match unit {
                0 => (0., 1600.),
                1 => (-4., 4.),
                2 => (-48., 48.),
                _ => {
                    a.fail("unsupported pitch unit");
                    return;
                }
            };
            if !(range.0..=range.1).contains(&value) {
                a.fail("pitch is outside the selected unit's range");
                return;
            }
            let rate = match unit {
                0 => value / 100.,
                1 => 2f64.powf(value),
                2 => 2f64.powf(value / 12.),
                _ => unreachable!(),
            };
            if !rate.is_finite() || rate <= 0. {
                a.fail("pitch must be positive");
                return;
            }
            if (rate - 1.).abs() < 1e-9 {
                return;
            }
            if a.n(2) == 1. {
                write!(out, ",rubberband=pitch={rate}").unwrap();
            } else {
                // Resample for the pitch shift, then restore duration with the Sola-style tempo stage.
                write!(out, ",asetrate={},aresample={}", (f64::from(a.rate) * rate).round() as u64, a.rate).unwrap();
                atempo(out, 1. / rate);
            }
        }
        "TimeStretchEffect" => {
            let rate = f64::from(a.n(0)) / 100.;
            if !rate.is_finite() || rate <= 0. {
                a.fail("playback rate must be positive");
                return;
            }
            if (rate - 1.).abs() < 1e-9 {
                return;
            }
            if a.n(1) == 1. {
                write!(out, ",rubberband=tempo={rate}").unwrap();
            } else {
                atempo(out, rate);
            }
        }
        "PlaybackRateEffect" => {
            let raw = f64::from(a.n(0)) / 100.;
            if !raw.is_finite() {
                a.fail("playback rate must be finite");
                return;
            }
            if raw == 0. {
                out.push_str(",volume=0");
                return;
            }
            let rate = raw.abs();
            if a.n(1) == 0. {
                if raw < 0. {
                    out.push_str(",areverse");
                }
                write!(out, ",asetrate={},aresample={}", (f64::from(a.rate) * rate).round() as u64, a.rate).unwrap();
            } else {
                if raw < 0. {
                    out.push_str(",areverse");
                }
                atempo(out, rate);
            }
        }
        "AcousticWaveEffect" => {
            let amplitude = a.p(0);
            let strength = a.p(1);
            let frequency =
                if a.n(3) == 0. { a.p(4) } else { format!("if(eq({},1),1000,27.5*pow(2,({}-2)/12))", a.n(3), a.n(3)) };
            let phase = format!("(2*PI*({frequency})*(n+{})/{})", phase_sample_offset(a.elapsed, a.rate), a.rate);
            let wave = match choice_index(a.n(2), "waveform", WAVEFORMS) {
                Ok(0) => format!("sin({phase})"),
                Ok(1) => format!("if(lt(mod({phase}/(2*PI),1),0.5),-1,1)"),
                Ok(2) => format!("(1-4*abs(mod({phase}/(2*PI)+0.25,1)-0.5))"),
                Ok(3) => format!("(2*mod({phase}/(2*PI),1)-1)"),
                Err(error) => {
                    a.fail(error);
                    return;
                }
                _ => unreachable!(),
            };
            write!(out, ",aeval=exprs='val(ch)*(1-clip(({strength})/100,0,1))+({wave})*clip(({amplitude})/100,0,100)*clip(({strength})/100,0,1)':c=same").unwrap();
        }
        "NoiseEffect" => {
            // Keep random state separate from color-filter and animation registers.
            let seed = a.seed % 2147483647 + 1;
            let channel = if a.on(3) { "+ch*104729" } else { "" };
            let white = format!("(if(eq(n,0),st(9,{seed}{channel}));2*random(9)-1)");
            // ponytail: colored variants use short one-pole approximations; replace with YMM's spectral generators if color accuracy matters.
            let noise = match choice_index(a.n(0), "noise type", NOISE_TYPES) {
                Ok(0) => white.to_owned(),
                Ok(1) => format!("st(1,{white});st(0,0.94*ld(0)+0.06*ld(1));3*ld(0)"),
                Ok(2) => format!("st(1,{white});st(0,clip(ld(0)+0.02*ld(1),-1,1));ld(0)"),
                Ok(3) => format!("st(1,ld(0));st(0,{white});ld(0)-ld(1)"),
                Ok(4) => format!("st(2,{white});st(3,ld(2)-ld(0));st(4,ld(3)-ld(1));st(0,ld(2));st(1,ld(3));ld(4)"),
                Err(error) => {
                    a.fail(error);
                    return;
                }
                _ => unreachable!(),
            };
            write!(out, ",aeval=exprs='val(ch)*(1-clip(({strength})/100,0,1))+({noise})*clip(({amplitude})/100,0,100)*clip(({strength})/100,0,1)':c=same",
                strength = a.p(2), amplitude = a.p(1)).unwrap();
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numeric_acoustic_tones_decode_as_milli_hertz() {
        for (tone, expected) in [(0., 0), (1_000_000., 1), (440_000., 50)] {
            let mut fields = serde_json::Map::from_iter([("Tone".into(), json!(tone))]);
            decode("AcousticWaveEffect", &mut fields).unwrap();
            assert_eq!(fields["Tone"], json!(expected));
        }
    }

    #[test]
    fn numeric_acoustic_tones_reject_frequencies_outside_the_catalog() {
        let mut fields = serde_json::Map::from_iter([("Tone".into(), json!(20_000.))]);
        assert!(decode("AcousticWaveEffect", &mut fields).is_err());
    }

    #[test]
    fn seek_phase_uses_the_item_local_sample_offset() {
        assert_eq!(phase_sample_offset(0.5, 48_000), 24_000);
        assert_eq!(phase_sample_offset(0., 48_000), 0);
    }

    #[test]
    fn pitch_value_roundtrips_ymm_animation_by_unit() {
        for (unit, concrete, key) in [
            ("Percent", "PitchPercentages", "Percent2"),
            ("Octaves", "PitchOctaves", "Octave2"),
            ("Semitones", "PitchSemitones", "Semitone2"),
        ] {
            let animation = json!({"Value": 125.0});
            let mut fields = serde_json::Map::from_iter([
                ("PitchType".into(), json!(unit)),
                ("PitchValue".into(), json!({(key): animation.clone()})),
            ]);
            decode("PitchEffect", &mut fields).unwrap();
            assert_eq!(fields["PitchValue"], animation);
            encode("PitchEffect", &mut fields).unwrap();
            assert_eq!(
                fields["PitchValue"]["$type"],
                format!("YukkuriMovieMaker.Project.Effects.Audio.{concrete}, YukkuriMovieMaker")
            );
            assert_eq!(fields["PitchValue"][key], animation);
        }
    }

    #[test]
    fn render_choice_validation_reports_value_and_supported_variants() {
        let error = choice_index(9., "waveform", WAVEFORMS).unwrap_err();
        assert_eq!(
            error,
            "unsupported waveform value 9; expected an integer index 0..=3 (Sine, Square, Triangle, Sawtooth)"
        );
        let error = choice_index(f32::NAN, "noise type", NOISE_TYPES).unwrap_err();
        assert!(error.starts_with("unsupported noise type value NaN; expected an integer index 0..=4"));
    }

    #[test]
    fn pitch_decode_rejects_unknown_type_without_animation() {
        let mut fields = serde_json::Map::from_iter([("PitchType".into(), json!("Cents"))]);
        assert_eq!(
            decode("PitchEffect", &mut fields).unwrap_err(),
            "unsupported pitch type Cents; expected Percent, Octaves, Semitones"
        );
    }
}
