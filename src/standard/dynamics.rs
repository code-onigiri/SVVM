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

pub(super) fn render(out: &mut String, a: &Audio<'_>) {
    match a.id() {
        "ExpanderEffect" => {
            let ratio = a.n(0).clamp(0.01, 32.);
            let threshold = a.n(1).clamp(-60., 0.);
            let gain = a.n(2).clamp(-80., 80.);
            let attack = a.n(3).clamp(0.01, 5.);
            let release = a.n(4).clamp(0.001, 30.);
            let floor = a.n(5).clamp(-120., 0.);
            let floor_out = (threshold + ratio * (-120. - threshold)).max(floor);
            write!(out, ",compand=attacks={attack}:decays={release}:points=-120/{floor_out}|{threshold}/{threshold}|0/0:gain={gain}").unwrap();
        }
        "NoiseGateEffect" => {
            let threshold = 10f32.powf(a.n(1).clamp(-60., 0.) / 20.);
            let makeup = 10f32.powf(a.n(2).clamp(-80., 80.) / 20.);
            let attack = a.n(3).clamp(0.01, 5.) * 1000.;
            let release = a.n(4).clamp(0.001, 30.) * 1000.;
            let range = 10f32.powf(a.n(5).clamp(-120., 0.) / 20.);
            let ratio = a.n(0).clamp(1., 32.);
            write!(out, ",agate=threshold={threshold}:ratio={ratio}:attack={attack}:release={release}:range={range},volume={makeup}").unwrap();
        }
        "TubeDistortionEffect" => {
            let strength = a.n(0).clamp(0., 100.) / 100.;
            if strength == 0. {
                return;
            }
            let input = 10f32.powf(a.n(1).clamp(-60., 60.) / 20.) * strength;
            let output = 10f32.powf(a.n(2).clamp(-60., 60.) / 20.);
            let q = a.n(3).clamp(-100000., 100000.);
            let dist = a.n(4).clamp(0.001, 60.);
            let rh = a.n(5).clamp(0., 1.);
            let rl = a.n(6).clamp(0., 1.);
            let mut expr = tube_channel(q, dist, rh, rl, input, output);
            if a.stereo {
                expr = format!("{expr}|{expr}");
            }
            // Nonlinear transfer and the YMM-style two-stage IIR output filter.
            write!(out, ",aeval=exprs='{expr}'").unwrap();
        }
        "EchoEffect" => {
            let strength = a.n(0).clamp(0., 100.) / 100.;
            let delay = a.n(1).clamp(0., 100000.);
            if strength == 0. || delay == 0. {
                return;
            }
            if f64::from(delay) >= a.duration * 1000. {
                return;
            }
            let feedback = a.n(2).clamp(0., 100.) / 100.;
            write!(out, ",aecho=1:1:{delay}:{}", strength * feedback).unwrap();
        }
        "AudioNoiseReductionEffect" => {
            let attenuation = a.n(0).clamp(-40., 0.);
            let sensitivity = a.n(1).clamp(100., 300.);
            if attenuation == 0. {
                return;
            }
            write!(out, ",afftdn=nr={}:nf=-50", (-attenuation * sensitivity / 100.).clamp(0.01, 97.)).unwrap();
        }
        "AiNoiseReductionEffect" => {
            let strength = a.n(0).clamp(0., 100.) / 100.;
            if strength == 0. {
                return;
            }
            if let Ok(model) = std::env::var("SVVM_RNNOISE_MODEL") {
                if !std::path::Path::new(&model).is_file()
                    || !model.chars().all(|c| c.is_alphanumeric() || "/_.- ".contains(c))
                {
                    a.fail("SVVM_RNNOISE_MODEL: 読み込めないモデルパスです");
                    return;
                }
                write!(out, ",aresample=48000,arnndn=model='{model}':mix={strength},aresample={}", a.rate).unwrap();
            } else {
                write!(out, ",afftdn=nr={}:nf=-50", (24. * strength).max(0.01)).unwrap();
            }
        }
        _ => unreachable!(),
    }
}

fn tube_channel(q: f32, dist: f32, rh: f32, rl: f32, input: f32, output: f32) -> String {
    let x = format!("(val(ch)*{input})");
    let transfer = if q.abs() < 1e-10 {
        format!("if(lt(abs({x}),0.0000000001),{},{x}/(1-exp(clip(-{dist}*{x},-80,80))))", 1. / dist)
    } else {
        let delta = format!("({x}-{q})");
        let bias = format!("{q}/(1-exp(clip({dist}*{q},-80,80)))");
        format!(
            "if(lt(abs({delta}),0.0000000001),{}+{bias},{delta}/(1-exp(clip(-{dist}*{delta},-80,80)))+{bias})",
            1. / dist
        )
    };
    let high = format!("({transfer}-2*ld(0)+ld(1)+2*{rh}*ld(2)-{}*ld(3))", rh * rh);
    let low = format!("((1-{rl})*{high}+{rl}*ld(4))");
    format!("st(5,{low})*{output}+0*st(0,{x}+0*st(1,ld(0)+0*st(2,{high}+0*st(3,ld(2)+0*st(4,{low})))))")
}
