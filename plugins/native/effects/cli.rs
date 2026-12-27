use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag] if flag == "--list-standard-effects" => {
            for entry in crate::standard::ENTRIES.iter() {
                let mut fields = entry.spec.params.iter().map(|p| match p.kind {
                    crate::standard::Kind::Choice(names) => format!("{}={}",p.key,names[p.default as usize]),
                    _ => format!("{}={}",p.key,p.default),
                }).collect::<Vec<_>>();
                let data = entry.create();
                if let Some(n) = data.color { fields.push(format!("Color=#{n:08X}")); }
                if let Some(n) = data.color2 { fields.push(format!("Color2=#{n:08X}")); }
                if let Some(key) = entry.spec.text { fields.push(format!("{key}=…")); }
                println!("{}\t{}\t{}",entry.name,entry.spec.label,fields.join(" "));
            }
        }
        [flag, input, output, clip, effect, values @ ..] if flag == "--add-effect" => {
            let argb = |value: &OsString| value.to_str().and_then(ymmp::parse_argb_hex)
                .ok_or("Color must be #RRGGBB or #AARRGGBB");
            let flag = |value: &OsString, name: &str| value.to_str().and_then(|s| s.parse::<bool>().ok())
                .ok_or_else(|| format!("{name} must be true or false"));
            let effect = match (effect.to_str(), values) {
                (Some("standard"), [id, options @ ..]) => {
                    let entry = crate::standard::ENTRIES.iter().find(|e| Some(e.name.as_str()) == id.to_str())
                        .ok_or("Unknown standard effect; see --list-standard-effects")?;
                    let mut data = entry.create();
                    for option in options {
                        let (key,value) = option.to_str().and_then(|s|s.split_once('=')).ok_or("Expected KEY=VALUE")?;
                        if let Some(i) = entry.spec.params.iter().position(|p|p.key == key) {
                            let p = entry.spec.params[i];
                            let number = match p.kind {
                                crate::standard::Kind::Choice(_) if key == "NoiseType" && !entry.audio() && value.parse::<u8>().is_ok() => {
                                    let id = value.parse::<u8>().unwrap();
                                    Some(crate::standard::noise::IDS.iter().position(|&n| n == id).ok_or("Invalid noise type")? as f32)
                                }
                                crate::standard::Kind::Flag => value.parse::<bool>().ok().map(|b|b as u8 as f32),
                                crate::standard::Kind::Choice(names) => names.iter().position(|&s|s==value).map(|n|n as f32),
                                _ => None,
                            };
                            data.values[i] = number.or_else(||value.parse().ok()).filter(|&n|p.valid(n))
                                .ok_or_else(||format!("Invalid {key}: expected {}–{}",p.min,p.max))?;
                        } else if entry.spec.text == Some(key) {
                            data.text = value.into();
                        } else {
                            let color = match key {
                                "Color" => data.color.as_mut(), "Color2" => data.color2.as_mut(), _ => None,
                            }.ok_or_else(||format!("Unknown {} parameter {key}", entry.name))?;
                            *color = ymmp::parse_argb_hex(value).ok_or("Expected #AARRGGBB or #RRGGBB")?;
                        }
                    }
                    ClipEffect::Standard(Box::new(data))
                }
                (Some("grayscale"), []) => ClipEffect::Grayscale,
                (Some("invert"), []) => ClipEffect::Invert,
                (Some("flip-horizontal"), []) => ClipEffect::FlipHorizontal,
                (Some("flip-vertical"), []) => ClipEffect::FlipVertical,
                (Some("blur"), [sigma]) => ClipEffect::Blur { sigma: real(sigma, "blur radius")? },
                (Some("mosaic"), [size]) => ClipEffect::Mosaic {
                    size: real(size, "mosaic size")?, shape: crate::document::MosaicShape::default(),
                },
                (Some("mosaic"), [size, shape]) => ClipEffect::Mosaic {
                    size: real(size, "mosaic size")?,
                    shape: crate::document::MosaicShape::ALL.into_iter()
                        .find(|item| shape.to_str().is_some_and(|s| s.eq_ignore_ascii_case(item.name())))
                        .ok_or("Mosaic shape must be circle, triangle, rectangle, hexagon, delaunay, or voronoi")?,
                },
                (Some("skew"), [angle_x, angle_y]) => ClipEffect::Skew {
                    angle_x: real(angle_x, "skew X angle")?,
                    angle_y: real(angle_y, "skew Y angle")?,
                    center: SkewCenter::Center, center_x: 0., center_y: 0.,
                },
                (Some("skew"), [angle_x, angle_y, center]) => ClipEffect::Skew {
                    angle_x: real(angle_x, "skew X angle")?,
                    angle_y: real(angle_y, "skew Y angle")?,
                    center: match center.to_str() {
                        Some("center") => SkewCenter::Center,
                        Some("top") => SkewCenter::Top,
                        Some("bottom") => SkewCenter::Bottom,
                        Some("left") => SkewCenter::Left,
                        Some("right") => SkewCenter::Right,
                        _ => return Err("Skew center must be center, top, bottom, left, right, or custom X Y".into()),
                    },
                    center_x: 0., center_y: 0.,
                },
                (Some("skew"), [angle_x, angle_y, center, center_x, center_y]) if center.to_str() == Some("custom") => ClipEffect::Skew {
                    angle_x: real(angle_x, "skew X angle")?,
                    angle_y: real(angle_y, "skew Y angle")?,
                    center: SkewCenter::Custom,
                    center_x: real(center_x, "skew center X")?,
                    center_y: real(center_y, "skew center Y")?,
                },
                (Some("round-corner"), [radius, blur]) => ClipEffect::RoundCorner {
                    radius: real(radius, "corner radius")?, blur: real(blur, "corner blur")?,
                },
                (Some("chromatic-aberration"), [strength]) => ClipEffect::ChromaticAberration {
                    strength: real(strength, "chromatic aberration strength")?,
                },
                (Some("fill-foreground"), [color, opacity]) => ClipEffect::FillForeground {
                    color_argb: argb(color)?, opacity: real(opacity, "fill opacity")?, brush_only: false,
                },
                (Some("fill-foreground"), [color, opacity, brush_only]) => ClipEffect::FillForeground {
                    color_argb: argb(color)?, opacity: real(opacity, "fill opacity")?,
                    brush_only: flag(brush_only, "Brush only")?,
                },
                (Some("fill-background"), [color, opacity, round, left, right, top, bottom]) => ClipEffect::FillBackground {
                    color_argb: argb(color)?, opacity: real(opacity, "fill opacity")?, round: real(round, "fill round")?,
                    left: real(left, "fill left")?, right: real(right, "fill right")?,
                    top: real(top, "fill top")?, bottom: real(bottom, "fill bottom")?, background_only: false,
                },
                (Some("fill-background"), [color, opacity, round, left, right, top, bottom, background_only]) => ClipEffect::FillBackground {
                    color_argb: argb(color)?, opacity: real(opacity, "fill opacity")?, round: real(round, "fill round")?,
                    left: real(left, "fill left")?, right: real(right, "fill right")?,
                    top: real(top, "fill top")?, bottom: real(bottom, "fill bottom")?,
                    background_only: flag(background_only, "Background only")?,
                },
                (Some("gaussian-blur"), [blur, hard]) => ClipEffect::GaussianBlur {
                    blur: real(blur, "blur amount")?, hard_border: flag(hard, "Hard border")?,
                },
                (Some("chroma-key"), [color, tolerance, feather, invert]) => ClipEffect::ChromaKey {
                    color_argb: argb(color)?, tolerance: real(tolerance, "chroma key tolerance")?,
                    feather: flag(feather, "Feather")?, invert: flag(invert, "Invert")?,
                },
                (Some("monocolorization"), [color, strength, keep]) => ClipEffect::Monocolorization {
                    color_argb: argb(color)?, strength: real(strength, "monocolorization strength")?,
                    keep_brightness: flag(keep, "Keep brightness")?,
                },
                (Some("outline"), [color, thickness, opacity, options @ ..]) => {
                    let (outline_only, x, y) = match options {
                        [] => (false, 0., 0.),
                        [only] => (flag(only, "Outline only")?, 0., 0.),
                        [only, x, y] => (flag(only, "Outline only")?, real(x, "outline X")?, real(y, "outline Y")?),
                        _ => return Err("Expected [OUTLINE_ONLY [X_PX Y_PX]]".into()),
                    };
                    ClipEffect::Outline {
                        color_argb: argb(color)?, thickness: real(thickness, "outline thickness")?,
                        opacity: real(opacity, "outline opacity")?, outline_only, x, y,
                    }
                }
                (Some("monaural"), [ratio]) => ClipEffect::Monaural { ratio: real(ratio, "left/right ratio")? },
                (Some("delay"), [strength, delay, feedback]) => ClipEffect::Delay {
                    strength: real(strength, "delay strength")?, delay_ms: real(delay, "delay time")?,
                    feedback: real(feedback, "delay feedback")?,
                },
                (Some("gain"), [db]) => ClipEffect::Gain { db: real(db, "gain")? },
                (Some("low-pass"), [hz, q]) => ClipEffect::LowPass {
                    hz: real(hz, "low-pass frequency")?, q: real(q, "low-pass Q")?,
                },
                (Some("high-pass"), [hz, q]) => ClipEffect::HighPass {
                    hz: real(hz, "high-pass frequency")?, q: real(q, "high-pass Q")?,
                },
                (Some("band-pass"), [hz, q]) => ClipEffect::BandPass {
                    hz: real(hz, "band-pass frequency")?, q: real(q, "band-pass Q")?,
                },
                (Some("notch"), [hz, q]) => ClipEffect::Notch {
                    hz: real(hz, "notch frequency")?, q: real(q, "notch Q")?,
                },
                (Some(kind @ ("peak" | "low-shelf" | "high-shelf")), [hz, q, db]) => {
                    let hz = real(hz, "filter frequency")?;
                    let q = real(q, "filter Q")?;
                    let db = real(db, "filter gain (dB)")?;
                    match kind {
                        "peak" => ClipEffect::Peak { hz, q, db },
                        "low-shelf" => ClipEffect::LowShelf { hz, q, db },
                        _ => ClipEffect::HighShelf { hz, q, db },
                    }
                }
                (Some("volume"), [percent]) => ClipEffect::Volume { percent: real(percent, "volume percent")? },
                (Some("opacity"), [percent]) => ClipEffect::Opacity { percent: real(percent, "opacity percent")?, absolute: false },
                (Some("opacity"), [percent, absolute]) => ClipEffect::Opacity {
                    percent: real(percent, "opacity percent")?,
                    absolute: flag(absolute, "Opacity mode")?,
                },
                (Some("brightness"), [value]) => ClipEffect::Brightness { amount: real(value, "brightness")? },
                (Some("exposure"), [percent]) => ClipEffect::Exposure { percent: real(percent, "exposure percent")? },
                (Some("sepia"), [strength, intensity]) => ClipEffect::Sepia {
                    strength: real(strength, "sepia strength")?,
                    intensity: real(intensity, "sepia intensity")?,
                },
                (Some("linear-transfer"), [red_slope, green_slope, blue_slope, alpha_slope, red_offset, green_offset, blue_offset, alpha_offset]) => ClipEffect::LinearTransfer {
                    slope: [
                        real(red_slope, "red slope")?,
                        real(green_slope, "green slope")?,
                        real(blue_slope, "blue slope")?,
                        real(alpha_slope, "alpha slope")?,
                    ],
                    intercept: [
                        real(red_offset, "red offset")?,
                        real(green_offset, "green offset")?,
                        real(blue_offset, "blue offset")?,
                        real(alpha_offset, "alpha offset")?,
                    ],
                },
                (Some("saturation"), [value]) => ClipEffect::Saturation { amount: real(value, "saturation")? },
                (Some("gamma"), [gamma, red, green, blue]) => ClipEffect::Gamma {
                    gamma: real(gamma, "gamma")?, red: real(red, "red gamma")?,
                    green: real(green, "green gamma")?, blue: real(blue, "blue gamma")?,
                },
                (Some("tint"), [color]) => ClipEffect::Tint { color_argb: argb(color)? },
                (Some("shadow"), [color, x, y, opacity, blur]) => ClipEffect::Shadow {
                    color_argb: argb(color)?,
                    x: real(x, "shadow X offset")?,
                    y: real(y, "shadow Y offset")?,
                    opacity: real(opacity, "shadow opacity")?,
                    blur: real(blur, "shadow blur")?,
                },
                (Some("posterize"), [red, green, blue]) => ClipEffect::Posterize {
                    red: real(red, "posterize red")?,
                    green: real(green, "posterize green")?,
                    blue: real(blue, "posterize blue")?,
                },
                (Some("bloom"), [strength, threshold, blur, fixed, colorize, color]) => ClipEffect::Bloom {
                    strength: real(strength, "bloom strength")?, threshold: real(threshold, "bloom threshold")?,
                    blur: real(blur, "bloom blur")?, fixed_size: flag(fixed, "Fixed size")?,
                    colorize: flag(colorize, "Colorize")?, color_argb: argb(color)?,
                },
                (Some("binarization"), [threshold]) => ClipEffect::Binarization {
                    threshold: real(threshold, "binarization threshold")?,
                    inverted: false,
                    keep_color: false,
                },
                (Some("binarization"), [threshold, inverted, keep_color]) => ClipEffect::Binarization {
                    threshold: real(threshold, "binarization threshold")?,
                    inverted: flag(inverted, "Binarization inverted flag")?,
                    keep_color: flag(keep_color, "Binarization keep-color flag")?,
                },
                (Some("sharpen"), [sharpness, threshold]) => ClipEffect::Sharpen {
                    sharpness: real(sharpness, "sharpness")?, threshold: real(threshold, "threshold percent")?,
                },
                (Some("tremolo"), [strength, hz, depth, index]) => ClipEffect::Tremolo {
                    strength: real(strength, "tremolo strength")?,
                    hz: real(hz, "tremolo frequency")?,
                    depth: real(depth, "tremolo depth")?,
                    index: real(index, "tremolo index")?,
                },
                (Some("bit-crusher"), [strength, bits]) => ClipEffect::BitCrusher {
                    strength: real(strength, "bit-crusher strength")?,
                    bits: u8::try_from(number(bits, "bit depth")?)
                        .map_err(|_| "Bit depth must be an integer from 1 to 32")?,
                },
                (Some("distortion"), [strength, input_db, output_db, mode]) => ClipEffect::Distortion {
                    strength: real(strength, "distortion strength")?,
                    input_db: real(input_db, "distortion input gain")?,
                    output_db: real(output_db, "distortion output gain")?,
                    mode: match mode.to_str() {
                        Some("soft_clipping") => DistortionMode::SoftClipping,
                        Some("hard_clipping") => DistortionMode::HardClipping,
                        Some("exponential") => DistortionMode::Exponential,
                        Some("full_wave_rectify") => DistortionMode::FullWaveRectify,
                        Some("half_wave_rectify") => DistortionMode::HalfWaveRectify,
                        _ => return Err("Distortion mode must be soft_clipping, hard_clipping, exponential, full_wave_rectify, or half_wave_rectify".into()),
                    },
                },
                (Some("compressor"), [ratio, threshold, makeup, attack, release, minimum]) => ClipEffect::Compressor {
                    ratio: real(ratio, "compressor ratio")?,
                    threshold_db: real(threshold, "compressor threshold")?,
                    makeup_gain_db: real(makeup, "compressor makeup gain")?,
                    attack: real(attack, "compressor attack time")?,
                    release: real(release, "compressor release time")?,
                    min_amplitude_db: real(minimum, "compressor minimum amplitude")?,
                },
                (Some("crop"), values) => {
                    let (left, right, top, bottom, center) = match values {
                        [left, right, top, bottom] => (left, right, top, bottom, true),
                        [left, right, top, bottom, center] => (
                            left, right, top, bottom,
                            flag(center, "Crop centering")?,
                        ),
                        _ => return Err("Use --help for supported effects and their arguments".into()),
                    };
                    ClipEffect::Crop {
                        left: real(left, "left crop margin")?,
                        right: real(right, "right crop margin")?,
                        top: real(top, "top crop margin")?,
                        bottom: real(bottom, "bottom crop margin")?,
                        center,
                    }
                }
                (Some("margin"), [left, right, top, bottom]) => ClipEffect::Margin {
                    left: real(left, "left margin")?,
                    right: real(right, "right margin")?,
                    top: real(top, "top margin")?,
                    bottom: real(bottom, "bottom margin")?,
                },
                (Some("fade-in"), [value]) => ClipEffect::FadeIn { seconds: real(value, "fade-in seconds")? },
                (Some("fade-out"), [value]) => ClipEffect::FadeOut { seconds: real(value, "fade-out seconds")? },
                (Some("audio-fade"), [seconds, volume, fade_in, fade_out, easing, mode]) => ClipEffect::AudioFade {
                    seconds: real(seconds, "audio-fade seconds")?,
                    volume: real(volume, "audio-fade volume")?,
                    fade_in: flag(fade_in, "Audio-fade fade-in flag")?,
                    fade_out: flag(fade_out, "Audio-fade fade-out flag")?,
                    easing: match easing.to_str() {
                        Some("linear") => FadeEasing::Linear,
                        Some("sine") => FadeEasing::Sine,
                        Some("quad") => FadeEasing::Quad,
                        Some("cubic") => FadeEasing::Cubic,
                        Some("quart") => FadeEasing::Quart,
                        Some("quint") => FadeEasing::Quint,
                        Some("expo") => FadeEasing::Expo,
                        Some("circ") => FadeEasing::Circ,
                        Some("back") => FadeEasing::Back,
                        Some("elastic") => FadeEasing::Elastic,
                        Some("bounce") => FadeEasing::Bounce,
                        Some("jump") => FadeEasing::Jump,
                        _ => return Err("Audio-fade easing must be linear, sine, quad, cubic, quart, quint, expo, circ, back, elastic, bounce, or jump".into()),
                    },
                    mode: match mode.to_str() {
                        Some("in") => FadeMode::In,
                        Some("out") => FadeMode::Out,
                        Some("in_out") => FadeMode::InOut,
                        Some("out_in") => FadeMode::OutIn,
                        _ => return Err("Audio-fade mode must be in, out, in_out, or out_in".into()),
                    },
                },
                (Some("preview-only"), []) => ClipEffect::PreviewOnly { playing: true, paused: false },
                (Some("preview-only"), [playing, paused]) => ClipEffect::PreviewOnly {
                    playing: flag(playing, "Preview playing flag")?,
                    paused: flag(paused, "Preview paused flag")?,
                },
                _ => return Err("Use --help for supported effects and their arguments".into()),
            };
            if matches!(&effect, ClipEffect::LowShelf { .. } | ClipEffect::HighShelf { .. }) && !effect.validate() {
                return Err("Invalid shelf filter: require 0 < Hz < 24000, Q 0.001–1000, gain 0–60 dB, and a stable Q/gain combination".into());
            }
            if matches!(&effect, ClipEffect::BitCrusher { .. } | ClipEffect::Distortion { .. }) && !effect.validate() {
                return Err("Invalid bit-crusher or distortion parameters".into());
            }
            if matches!(&effect, ClipEffect::Compressor { .. }) && !effect.validate() {
                return Err("Invalid compressor parameters".into());
            }
            if matches!(&effect, ClipEffect::Posterize { .. }) && !effect.validate() {
                return Err("Posterize red, green, and blue values must each be from 2 to 16".into());
            }
            if matches!(&effect, ClipEffect::Binarization { .. }) && !effect.validate() {
                return Err("Binarization threshold must be from 0 to 100 percent".into());
            }
            if matches!(&effect, ClipEffect::Shadow { .. }) && !effect.validate() {
                return Err("Shadow X/Y must be ±100000 px, opacity 0–100%, and blur 0–250 px".into());
            }
            if matches!(&effect, ClipEffect::Crop { .. } | ClipEffect::Margin { .. }) && !effect.validate() {
                return Err("Crop and margin edges must each be from 0 to 100000 px".into());
            }
            if matches!(&effect, ClipEffect::ChromaticAberration { .. } | ClipEffect::FillForeground { .. } | ClipEffect::FillBackground { .. })
                && !effect.validate()
            {
                return Err("Invalid chromatic-aberration or fill parameters".into());
            }
            let id = number(clip, "clip ID")?;
            let mut project = Project::load(Path::new(input))?;
            let clip = project.tracks.iter().flat_map(|track| &track.clips)
                .find(|clip| clip.id == id)
                .ok_or_else(|| format!("Clip {id} not found"))?;
            let mut effects = clip.effects.clone();
            let mut effect = effect;
            let fps = (project.frame_rate_num as f64 / project.frame_rate_den as f64).round() as u32;
            crate::standard::upgrade_mesh(&mut effect, clip.start_frame, clip.duration_frames, fps)?;
            effects.push(effect);
            let edit = EditCommand::SetClipEffects { clip_id: id, effects };
            project.execute(svvm_core::history::EditTarget::prepare(&project, edit)?)?;
            project.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
