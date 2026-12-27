use super::*;

use svvm_core::standard::sound::{NOISE_TYPES, PITCH_TYPES, WAVEFORMS};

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

use crate::audio::append_tempo as atempo;

fn phase_sample_offset(elapsed: f64, rate: u32) -> u64 {
    (elapsed * f64::from(rate)).round() as u64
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

    #[test]
    fn seek_phase_uses_the_item_local_sample_offset() {
        assert_eq!(phase_sample_offset(0.5, 48_000), 24_000);
        assert_eq!(phase_sample_offset(0., 48_000), 0);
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
}
