use super::*;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "CopyAndReverseEffect",
        "複製して反転",
        "加工",
        &[
            fixed("Distance", "距離", 0., -100000., 100000.),
            choice("Position", "位置", 1, &["Top", "Bottom", "Left", "Right"]),
            flag("IsTopBottomReversed", "上下反転", false),
            flag("IsLeftRightReversed", "左右反転", false),
            flag("IsCentering", "中央揃え", false),
        ],
    ),
    spec(
        "CircularDuplicatorEffect",
        "円周配置",
        "加工",
        &[
            fixed("Count", "複製数", 4., 1., 100000.).slider(1., 10.),
            anim("Radius", "半径", 100., -100000., 100000.).slider(-500., 500.),
            fixed("CircumferenceRate", "配置範囲", 100., 0., 100000.).slider(0., 100.),
            flag("IsSyncedAngle", "角度を同期", true),
        ],
    ),
    spec(
        "RandomDuplicatorEffect",
        "ランダム配置",
        "加工",
        &[
            fixed("Count", "複製数", 1., 1., 100000.).slider(1., 50.),
            anim("Range", "範囲", 500., 0., 100000.).slider(0., 500.),
            anim("Rotation", "回転", 0., 0., 100000.).slider(0., 360.),
            flag("IsThreeDimensional", "3D", false),
            anim("RandomMove", "ランダム移動", 0., 0., 100000.).slider(0., 500.),
            anim("RandomRotation", "ランダム回転", 0., 0., 100000.).slider(0., 360.),
        ],
    ),
    spec(
        "ParticleOutputEffect",
        "パーティクル",
        "装飾",
        &[
            anim("Rate", "発生頻度", 10., 0., 2000.).slider(0., 100.),
            anim("Lifetime", "寿命", 2., 0.01, 20.).slider(0.1, 5.),
            scalar("Preroll", "事前再生", 0., 0., 100.),
            anim("X", "X", 0., -100000., 100000.).slider(-500., 500.),
            anim("Y", "Y", 0., -100000., 100000.).slider(-500., 500.),
            anim("Z", "Z", 0., -100000., 100000.).slider(-500., 500.),
            anim("EmitRange", "発生範囲", 0., 0., 100000.).slider(0., 500.),
            anim("Size", "粒子サイズ", 100., 0.1, 100000.).slider(1., 100.),
            anim("Perspective", "遠近感", 100., 0., 1000.).slider(0., 200.),
            anim("EndScale", "サイズ変化", 100., 0., 100000.).slider(0., 200.),
            anim("Fade", "フェード", 100., 0., 100.).slider(0., 100.),
            anim("Randomness", "ばらつき", 50., 0., 100000.).slider(0., 100.),
            anim("EmitAngle", "射出方向", -90., -36000., 36000.).slider(-180., 180.),
            anim("EmitElevation", "射出仰角", 0., -36000., 36000.).slider(-90., 90.),
            anim("SpreadAngle", "拡散水平角", 60., 0., 360.).slider(0., 360.),
            anim("ElevationSpreadAngle", "拡散仰角", 0., 0., 180.).slider(0., 180.),
            anim("Speed", "初速", 400., 0., 100000.).slider(0., 1000.),
            anim("Gravity", "重力", 0., -100000., 100000.).slider(-500., 500.),
            anim("WindAngle", "風向き", 0., -36000., 36000.).slider(-180., 180.),
            anim("WindSpeed", "風速", 0., 0., 100000.).slider(0., 500.),
            anim("Turbulence", "揺らぎ", 30., 0., 100000.).slider(0., 100.),
            choice("CurlType", "カール乱流タイプ", 0, &["Displacement", "Advection"]),
            anim("CurlStrength", "カール乱流強さ", 0., 0., 100000.).slider(0., 200.),
            anim("CurlScale", "カール乱流大きさ", 100., 1., 100000.).slider(10., 500.),
            anim("CurlSpeed", "カール乱流変化速度", 100., 0., 100000.).slider(0., 200.),
            anim("Rotation", "回転", 90., 0., 100000.).slider(0., 360.),
        ],
    ),
    spec(
        "CrashEffect",
        "砕け散る",
        "登場",
        &[
            scalar("StartTime", "開始時間", 0., -100000., 100000.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            scalar("Size", "破片サイズ", 50., 0., 100000.),
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Z", "Z", 0., -100000., 100000.),
            scalar("FlySpeed", "飛ぶ速度", 100., 0., 100000.),
            scalar("FallSpeed", "落下速度", 100., 0., 100000.),
            scalar("Delay", "遅延", 100., 0., 100000.),
            scalar("Impact", "衝撃", 100., 0., 100000.),
            scalar("RandomRotate", "ランダム回転", 100., 0., 100000.),
            scalar("RandomVector", "ランダム方向", 100., 0., 100000.),
        ],
    ),
    spec(
        "InOutCrashEffect",
        "砕け散る",
        "登場",
        &[
            flag("IsInEffect", "登場", true),
            flag("IsOutEffect", "退場", true),
            scalar("EffectTimeSeconds", "効果時間", 3., 0., 100000.),
            scalar("PlaybackRate", "再生速度", 100., -100000., 100000.),
            scalar("Size", "破片サイズ", 50., 0., 100000.),
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Z", "Z", 0., -100000., 100000.),
            scalar("FlySpeed", "飛ぶ速度", 100., 0., 100000.),
            scalar("FallSpeed", "落下速度", 100., 0., 100000.),
            scalar("Delay", "遅延", 100., 0., 100000.),
            scalar("Impact", "衝撃", 100., 0., 100000.),
            scalar("RandomRotate", "ランダム回転", 100., 0., 100000.),
            scalar("RandomVector", "ランダム方向", 100., 0., 100000.),
        ],
    ),
    spec(
        "InOutRandomLineEffect",
        "ランダムライン",
        "登場",
        &[
            flag("IsInEffect", "登場", true),
            flag("IsOutEffect", "退場", true),
            scalar("EffectTimeSeconds", "効果時間", 0.3, 0., 100000.),
            choice("Direction", "方向", 0, &["Horizontal", "Vertical"]),
            scalar("Lines", "ライン数", 4000., 1., 100000.),
            scalar("Randomness", "ランダム性", 100., 0., 100.),
            choice("EasingType", "イージング種別", 6, &["Linear","Sine","Quad","Cubic","Quart","Quint","Expo","Circ","Back","Elastic","Bounce","Jump"]),
            choice("EasingMode", "イージングモード", 1, &["In","Out","InOut","OutIn"]),
        ],
    ),
    spec(
        "RandomLineEffect",
        "ランダムライン",
        "加工",
        &[
            anim("Progress", "進行度", 50., 0., 100.),
            choice("Direction", "方向", 0, &["Horizontal", "Vertical"]),
            anim("Lines", "ライン数", 4000., 1., 100000.),
            anim("Randomness", "ランダム性", 100., 0., 100.),
        ],
    ),
    spec(
        "JumpEffect",
        "跳ねる",
        "登場",
        &[
            anim("JumpHeight", "ジャンプの高さ", 100., 0., 100000.),
            anim("Stretch", "伸縮", 25., 0., 100000.),
            anim("Period", "周期", 0.5, 0., 100000.),
            anim("Distortion", "着地の歪み", 25., 0., 100.),
            anim("Interval", "間隔", 0.3, 0., 100000.),
            anim("X", "移動X", 0., -100000., 100000.),
            anim("Y", "移動Y", 0., -100000., 100000.),
        ],
    ),
    spec(
        "InOutJumpEffect",
        "跳ねる",
        "登場",
        &[
            flag("IsInEffect", "登場", true),
            flag("IsInReverse", "登場時に反転", false),
            flag("IsOutEffect", "退場", true),
            flag("IsOutReverse", "退場時に反転", true),
            scalar("EffectTimeSeconds", "効果時間", 3., 0., 100000.),
            scalar("JumpHeight", "ジャンプの高さ", 100., 0., 100000.),
            scalar("Stretch", "伸縮", 10., 0., 100000.),
            scalar("Period", "周期", 0.5, 0., 100000.),
            scalar("Distortion", "着地の歪み", 25., 0., 100.),
            scalar("Interval", "間隔", 0.3, 0., 100000.),
            scalar("X", "移動X", 1000., -100000., 100000.),
            scalar("Y", "移動Y", 0., -100000., 100000.),
        ],
    ),
];

fn copies(out: &mut String, count: usize, padding: &str, mut transform: impl FnMut(usize) -> (String, String, String)) {
    write!(out, "format=rgba,split={}[copy_canvas]", count + 1).unwrap();
    for i in 0..count {
        write!(out, "[p{i}]").unwrap();
    }
    write!(out, ";[copy_canvas]colorchannelmixer=aa=0,pad={padding}:color=black@0[cp0];").unwrap();
    for i in 0..count {
        let (filters, x, y) = transform(i);
        write!(out, "[p{i}]{filters}null[c{i}];[cp{i}][c{i}]overlay=x='{x}':y='{y}':shortest=1:format=rgb").unwrap();
        if i + 1 < count {
            write!(out, "[cp{}];", i + 1).unwrap();
        } else {
            out.push(',');
        }
    }
}

fn rand01(seed: u64, i: usize, channel: usize) -> f64 {
    ((seed as f64 + i as f64 * 127.1 + channel as f64 * 311.7) * 12.9898).sin().abs().mul_add(43758.5453, 0.).fract()
}
fn crash_tiles(out: &mut String, v: &Video<'_>, inout: bool) {
    let time = v.time(&v.seconds(), "t");
    let start = if inout {
        let d = f64::from(v.n(2).max(0.001));
        let inn = if v.on(0) { format!("if(lt({time},{d}),{d}-{time},0)") } else { "0".into() };
        let out =
            if v.on(1) { format!("if(gt({time},{}),{time}-{},0)", v.duration - d, v.duration - d) } else { "0".into() };
        let active = format!("if(gt({inn},0),if(gt({out},0),min({inn},{out}),{inn}),{out})");
        format!("({active})*{}", v.n(3) / 100.)
    } else {
        let rate = v.n(1) / 100.;
        if rate < 0. {
            format!("max(0,({}-{})*{})", v.n(0), time, -rate)
        } else {
            format!("max(0,({}-{})*{})", time, v.n(0), rate)
        }
    };
    let seed = v.seed;
    let base = if inout { 2 } else { 0 };
    let tile = v.n(base + 2).max(1.);
    let cols = ((v.width as f32 / tile).ceil() as usize).clamp(2, 64);
    let rows = ((v.height as f32 / tile).ceil() as usize).clamp(2, 64);
    let count = cols * rows;
    let impact = v.n(base + 9) / 10.;
    let speed = v.n(base + 6) / 100. * impact.sqrt();
    let fall = v.n(base + 7) * 6.;
    let spin = v.n(base + 10) * 0.03;
    let vector = v.n(base + 11) * 0.0125;
    let delay = v.n(base + 8) / 100.;
    let x = v.time(&v.px(base + 3), "t");
    let y = v.time(&v.px(base + 4), "t");
    let z = v.time(&v.px(base + 5), "t");
    write!(out, "split={}[bg]", count + 1).unwrap();
    for i in 0..count {
        write!(out, "[s{i}]").unwrap();
    }
    out.push_str(";[bg]format=rgba,colorchannelmixer=aa=0[shatter];");
    for i in 0..count {
        let col = i % cols;
        let row = i / cols;
        let rx = rand01(seed, i, 0);
        let ry = rand01(seed, i, 1);
        let rr = rand01(seed, i, 2);
        let tx = (col as f64 + 0.5) / cols as f64 - 0.5;
        let ty = (row as f64 + 0.5) / rows as f64 - 0.5;
        let distance = (tx * tx + ty * ty).sqrt() * 2.0_f64.sqrt();
        let progress = format!("max(0,{start}-{distance}*{delay}*0.2)");
        let dx = format!("(({x}+({rx}*2-1)*{vector}*{speed}*{progress}+{z}*{progress}*0.01))");
        let dy = format!("(({y}+({ry}*2-1)*{vector}*{speed}*{progress}+{fall}*{progress}*{progress}))");
        let angle = format!("(({rr}*2-1)*{spin}*{progress})");
        write!(out,"[s{i}]format=rgba,crop=ceil(iw/{cols}):ceil(ih/{rows}):{col}*iw/{cols}:{row}*ih/{rows},rotate='{angle}':ow=iw:oh=ih:c=black@0[t{i}];").unwrap();
        let x = format!("({col}*W/{cols}+{dx})");
        let y = format!("({row}*H/{rows}+{dy})");
        let previous = if i == 0 { "shatter".to_string() } else { format!("shatter{i}") };
        write!(out, "[{previous}][t{i}]overlay=x='{x}':y='{y}':shortest=1:format=rgb").unwrap();
        if i + 1 < count {
            write!(out, "[shatter{}];", i + 1).unwrap();
        } else {
            out.push(',');
        }
    }
}

fn particle_output(out: &mut String, v: &Video<'_>) -> bool {
    // frame_composite supplies a sampled frame. Integrate only animated rates;
    // constant emitters can seek directly to the active lifetime window.
    let frame = v.preview.unwrap_or(v.clip.start_frame).saturating_sub(v.clip.start_frame);
    let now = frame as f64 / v.fps + f64::from(v.n(2));
    let sample = |i: usize, t: f64| {
        let keys = v.source.channel(i);
        if keys.is_empty() { return v.n(i); }
        let p = v.effect.param(i).unwrap();
        let local = ((t - f64::from(v.n(2))) * v.fps).max(0.).floor() as u64;
        sample_keys(keys, v.clip.start_frame.saturating_add(local)).clamp(p.min, p.max)
    };
    let mut live = Vec::new();
    let mut emitted = 0.;
    let mut emit = |t: f64, dt: f64| {
        let rate = f64::from(sample(0, t));
        let end = emitted + rate * dt;
        if rate > 0. && t + dt > now - 20. {
            let first = (emitted + (now - 20. - t).max(0.) * rate).floor() as usize;
            let end_id = end.floor() as usize + usize::from(end.fract() == 0.);
            for id in first..end_id {
                let born = t + (id as f64 - emitted) / rate;
                let age = (now - born) as f32;
                let lifetime = sample(1, born);
                if age < 0. || age >= lifetime { continue; }
                let p = |i| sample(i, born);
                let rand = |c| rand01(v.seed, id, c) as f32 * 2. - 1.;
                let k = 1.5 / lifetime;
                let damp = -(-k * age).exp_m1() / k;
                let randomness = p(11) / 100.;
                let speed_factor = (1. - randomness) + randomness * (0.3 + 0.7 * (rand(2) + 1.) / 2.);
                let speed = p(16) * speed_factor;
                let angle = (p(12) + rand(1) * p(14) / 2.).to_radians() + rand(3) * p(20) * 0.03 * damp;
                let elevation = (p(13) + rand(8) * p(15) / 2.).to_radians();
                let z = p(5) + elevation.sin() * speed * damp;
                let depth = 1. + z * v.n(8) / 100000.;
                if depth <= 0.05 { continue; }
                let wind = p(18).to_radians();
                let distance = speed * elevation.cos() * damp;
                let mut x = p(3) + rand(6)*p(6) + angle.cos()*distance + wind.cos()*p(19)*(age-damp);
                let mut y = p(4) + rand(7)*p(6) + angle.sin()*distance + (p(17)+wind.sin()*p(19))*(age-damp);
                if v.n(22) > 0. {
                    let steps = if v.on(21) { (age * v.fps as f32).ceil().clamp(1., 120.) as usize } else { 1 };
                    let amount = v.n(22) * if v.on(21) { age / steps as f32 } else { 1. };
                    for step in 1..=steps {
                        let phase = (born as f32 + age * step as f32 / steps as f32) * v.n(24) / 100.;
                        let dx = (y/v.n(23) + phase).sin();
                        y += amount * (x/v.n(23) - phase).cos();
                        x += amount * dx;
                    }
                }
                let fraction = age / lifetime;
                let scale = p(7) / 100. * (1. + rand(5)*p(11)/100.).max(0.) *
                    (1. + (p(9)/100. - 1.) * fraction) / depth;
                if scale <= 0. { continue; }
                let alpha = if p(10) > 0. { ((1.-fraction)*100./p(10)).min(1.) } else { 1. };
                live.push((z, x*v.scale/depth, y*v.scale/depth, scale, rand(4)*p(25).to_radians()*age, alpha));
                // ponytail: one FFmpeg branch per live particle; batch on GPU for larger emitters.
                if live.len() > 128 { return false; }
            }
        }
        emitted = end;
        true
    };
    let ok = if v.source.channel(0).is_empty() {
        emit(0., now)
    } else {
        emit(0., f64::from(v.n(2))) && (0..frame).all(|i| emit(f64::from(v.n(2)) + i as f64/v.fps, 1./v.fps))
    };
    if !ok { v.fail("同時に表示できるパーティクルは128個までです"); return false; }
    if live.is_empty() { out.push_str("format=rgba,colorchannelmixer=aa=0,"); return false; }
    live.sort_by(|a,b| b.0.total_cmp(&a.0));
    let padding = format!("iw+{}:ih+{}:(ow-iw)/2:(oh-ih)/2", v.width, v.height);
    copies(out, live.len(), &padding, |i| {
        let (_, x, y, scale, angle, alpha) = live[i];
        let filters = format!("scale=w='clip(round(iw*{scale}),1,4096)':h='clip(round(ih*{scale}),1,4096)',\
            rotate={angle}:ow=rotw({angle}):oh=roth({angle}):c=black@0,format=rgba,colorchannelmixer=aa={alpha},");
        (filters, format!("(W-w)/2+({x})"), format!("(H-h)/2+({y})"))
    });
    true
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    match v.id() {
        "CopyAndReverseEffect" => {
            let distance = v.n(0) * v.scale;
            let vertical = v.n(1) < 2.;
            let direction = if matches!(v.n(1) as usize, 0 | 2) { -1 } else { 1 };
            let gap = distance.abs().ceil();
            let factor = if v.on(4) { 1 } else { 2 };
            let padding = if vertical {
                format!("iw:ih+{factor}*(ih+{gap}):0:0")
            } else {
                format!("iw+{factor}*(iw+{gap}):ih:0:0")
            };
            copies(out, 2, &padding, |i| {
                let offset = if v.on(4) { i as f32 - 0.5 } else { i as f32 } * direction as f32;
                let sx = if i == 1 && v.on(3) { "hflip," } else { "" };
                let sy = if i == 1 && v.on(2) { "vflip," } else { "" };
                let dx = if vertical { "0".into() } else { format!("{offset}*(w+{distance})") };
                let dy = if vertical { format!("{offset}*(h+{distance})") } else { "0".into() };
                (format!("{sx}{sy}"), format!("(W-w)/2+{dx}"), format!("(H-h)/2+{dy}"))
            });
            return true;
        }
        "CircularDuplicatorEffect" => {
            let count = v.n(0).round() as usize;
            if count > 128 {
                v.fail("複製数は128個までです");
                return false;
            }
            let pad = (v.extent(1) * 2.).ceil();
            let radius = v.time(&v.px(1), "t");
            let rate = v.n(2) / 100.;
            let sync = v.on(3);
            copies(out, count, &format!("iw+{pad}:ih+{pad}:0:0"), |i| {
                let radians = format!("(2*PI*({rate})*({i}-({count}-1)/2)/{count})");
                let dx = format!("({radius}*sin({radians}))");
                let dy = format!("(-{radius}*cos({radians}))");
                let rot = if !sync {
                    format!("format=rgba,rotate='-{radians}':ow=iw:oh=ih:c=black@0,")
                } else {
                    "format=rgba,".into()
                };
                (rot, format!("(W-w)/2+{dx}"), format!("(H-h)/2+{dy}"))
            });
        }
        "RandomDuplicatorEffect" => {
            let count = v.n(0).round() as usize;
            if count > 128 {
                v.fail("複製数は128個までです");
                return false;
            }
            let pad = (v.extent(1) * 2.).ceil();
            let range = v.time(&v.px(1), "t");
            let rotation = v.p(2);
            let seed = v.seed;
            let move_speed = v.time(&v.p(4), "t");
            let spin = v.time(&v.p(5), "t");
            copies(out, count, &format!("iw+{pad}:ih+{pad}:0:0"), |i| {
                let rx = rand01(seed, i, 0);
                let ry = rand01(seed, i, 1);
                let move_x = rand01(seed, i, 3);
                let move_y = rand01(seed, i, 4);
                let phase = rand01(seed, i, 2);
                let rotate_rand = rand01(seed, i, 11);
                let dx = format!("(({rx}-0.5)*{range}+({move_x}*2-1)*({move_speed})*t)");
                let dy = format!("(({ry}-0.5)*{range}+({move_y}*2-1)*({move_speed})*t)");
                let angle = format!("(({phase}*2-1)*({})+({rotate_rand}*2-1)*({spin})*t)", v.time(&rotation, "t"));
                let depth = if v.on(3) {
                    let scale = 0.5 + rand01(seed, i, 5);
                    format!("scale=iw*{scale}:ih*{scale},")
                } else {
                    String::new()
                };
                (
                    format!("format=rgba,{depth}rotate='{angle}*PI/180':ow=iw:oh=ih:c=black@0,"),
                    format!("(W-w)/2+{dx}"),
                    format!("(H-h)/2+{dy}"),
                )
            });
        }
        "ParticleOutputEffect" => return particle_output(out, v),
        "CrashEffect" | "InOutCrashEffect" => {
            let inout = v.id() == "InOutCrashEffect";
            if inout && !v.on(0) && !v.on(1) {
                return false;
            }
            crash_tiles(out, v, inout);
        }
        "InOutRandomLineEffect" | "RandomLineEffect" => {
            let is_inout = v.id() == "InOutRandomLineEffect";
            let (direction, lines, randomness, progress) = if is_inout {
                let duration = v.n(2);
                if duration <= 0. || (!v.on(0) && !v.on(1)) {
                    return false;
                }
                let t = v.seconds();
                let intro = if v.on(0) { format!("clip({t}/{duration},0,1)") } else { "1".into() };
                let outro = if v.on(1) {
                    format!("clip(({}-{t})/{duration},0,1)", v.duration)
                } else {
                    "1".into()
                };
                let eased = |rate: &str| entrance::eased_remaining(rate, v.n(6) as usize, v.n(7) as usize);
                let remaining = eased(&format!("min({intro},{outro})"));
                let visible = if v.on(1) {
                    let last = (1. / (v.fps * f64::from(duration))).min(1.);
                    let threshold = eased(&last.to_string());
                    let scale = if v.on(0) { format!("if(lt(2*{t},{}),1,{threshold})", v.duration) } else { threshold };
                    format!("(1-clip(({remaining})/if(gt({scale},0),{scale},1),0,1))")
                } else { format!("(1-{remaining})") };
                (v.n(3), v.n(4).round().to_string(), v.n(5).to_string(), visible)
            } else {
                (v.n(1), v.p(2), v.p(3), format!("({}/100)", v.p(0)))
            };
            let seed = v.seed;
            let axis = if direction < 0.5 { "Y" } else { "X" };
            let length = if direction < 0.5 { "H" } else { "W" };
            let randomness = format!("({randomness}/100)");
            let bands = format!("floor({axis}*max({lines},1)/{length})");
            let rand = format!("mod(abs(sin(({bands}+{seed})*12.9898)*43758.5453),1)");
            let threshold = format!("lerp(({bands}+0.5)/max({lines},1),{rand},{randomness})");
            write!(out, "format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*lt({threshold},{progress})':i=nearest,").unwrap();
        }
        "JumpEffect" | "InOutJumpEffect" => {
            let is_inout = v.id() == "InOutJumpEffect";
            if is_inout && ((!v.on(0) && !v.on(2)) || v.n(4) <= 0.) {
                return false;
            }
            let (height, stretch, period, distortion, interval, x, y) = if is_inout {
                (
                    format!("{}", v.n(5) * v.scale),
                    v.n(6).to_string(),
                    v.n(7).to_string(),
                    v.n(8).to_string(),
                    v.n(9).to_string(),
                    format!("{}", v.n(10) * v.scale),
                    format!("{}", v.n(11) * v.scale),
                )
            } else {
                (v.px(0), v.p(1), v.p(2), v.p(3), v.p(4), v.px(5), v.px(6))
            };
            let (time, source_x) = if is_inout {
                let duration = v.n(4);
                let t = v.seconds();
                let intro = if v.on(0) { format!("clip({t}/{duration},0,1)") } else { "1".into() };
                let outro = if v.on(2) { format!("clip(({}-{t})/{duration},0,1)", v.duration) } else { "1".into() };
                let reverse = match (v.on(1), v.on(3)) {
                    (true,true) => format!("not(eq({intro},{outro}))"),
                    (true,false) => format!("lt({intro},{outro})"),
                    (false,true) => format!("lt({outro},{intro})"),
                    _ => "0".into(),
                };
                (format!("{duration}*(1-min({intro},{outro}))"), format!("if({reverse},W-1-X,X)"))
            } else { (v.seconds(), "X".into()) };
            let cycle = format!("max(({period}+{interval}),0.001)");
            let total_time = if is_inout { v.n(4).max(0.001).to_string() } else { v.duration.to_string() };
            let q = format!("mod(({time}),{cycle})");
            let jump = if is_inout {
                format!(
                    "if(lt({q},{interval}),-{distortion}*sin(PI*{q}/max({interval},0.001)),{height}*sin(PI*clip(({q}-{interval})/max({period},0.001),0,1)))"
                )
            } else {
                format!(
                    "if(lt({q},{period}),{height}*sin(PI*min({q}/{period},1)),-{distortion}*sin(PI*({q}-{period})/max({interval},0.001)))"
                )
            };
            let sx = format!("(1/max(0.1,1+min(2*({jump})/{},({stretch})/100)))", v.height.max(1));
            let cycles = format!("floor(({time})/{cycle})");
            let phase_rate = if is_inout {
                format!("clip(({q}-{interval})/max({period},0.001),0,1)")
            } else {
                format!("clip({q}/max({period},0.001),0,1)")
            };
            let phase = format!("({cycles}+{phase_rate})/max({total_time}/{cycle},0.001)");
            let dy = format!("({y}*{phase}-{jump})");
            let dx = format!("({x}*{phase})");
            write!(out, "format=rgba,geq=r='r(({source_x}-W/2)/{sx}+W/2-{dx},(Y-H/2)*{sx}+H/2-{dy})':g='g(({source_x}-W/2)/{sx}+W/2-{dx},(Y-H/2)*{sx}+H/2-{dy})':b='b(({source_x}-W/2)/{sx}+W/2-{dx},(Y-H/2)*{sx}+H/2-{dy})':a='alpha(({source_x}-W/2)/{sx}+W/2-{dx},(Y-H/2)*{sx}+H/2-{dy})',").unwrap();
        }
        _ => unreachable!(),
    }
    matches!(v.id(), "CircularDuplicatorEffect" | "RandomDuplicatorEffect")
}
