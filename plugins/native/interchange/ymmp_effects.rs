use crate::document::{ClipEffect, ClipKind, DistortionMode, FadeEasing, MosaicShape, SkewCenter};
use svvm_core::animation::FadeMode;
use crate::ymmp_export::solid_brush;
use serde_json::{Value, json};

const OPACITY: &str = "YukkuriMovieMaker.Project.Effects.OpacityEffect, YukkuriMovieMaker";
const GAMMA: &str = "YukkuriMovieMaker.Project.Effects.GammaCorrectionEffect, YukkuriMovieMaker";
const POSTERIZE: &str = "YukkuriMovieMaker.Project.Effects.PosterizeEffect, YukkuriMovieMaker";
const BINARIZATION: &str = "YukkuriMovieMaker.Plugin.Community.Effect.Video.Binarization.BinarizationEffect, YukkuriMovieMaker.Plugin.Community";
const BLOOM: &str = "YukkuriMovieMaker.Plugin.Community.Effect.Video.Bloom.BloomEffect, YukkuriMovieMaker.Plugin.Community";
const TINT: &str = "YukkuriMovieMaker.Project.Effects.TintEffect, YukkuriMovieMaker";
const SHADOW: &str = "YukkuriMovieMaker.Project.Effects.ShadowEffect, YukkuriMovieMaker";
const SHARPEN: &str = "YukkuriMovieMaker.Project.Effects.SharpenEffect, YukkuriMovieMaker";
const CROP: &str = "YukkuriMovieMaker.Project.Effects.CropEffect, YukkuriMovieMaker";
const MARGIN: &str = "YukkuriMovieMaker.Project.Effects.MarginEffect, YukkuriMovieMaker";
const SKEW: &str = "YukkuriMovieMaker.Project.Effects.SkewEffect, YukkuriMovieMaker";
const INVERT: &str = "YukkuriMovieMaker.Project.Effects.InvertEffect, YukkuriMovieMaker";
const FLIP: &str = "YukkuriMovieMaker.Plugin.Community.Effect.Video.Flip.FlipEffect, YukkuriMovieMaker.Plugin.Community";
const VOLUME: &str = "YukkuriMovieMaker.Project.Effects.Audio.VolumeEffect, YukkuriMovieMaker";
const AUDIO_FADE: &str = "YukkuriMovieMaker.Project.Effects.Audio.AudioFadeEffect, YukkuriMovieMaker";
const LOW_PASS: &str = "YukkuriMovieMaker.Project.Effects.Audio.LowPassFilterEffect, YukkuriMovieMaker";
const HIGH_PASS: &str = "YukkuriMovieMaker.Project.Effects.Audio.HighPassFilterEffect, YukkuriMovieMaker";
const BAND_PASS: &str = "YukkuriMovieMaker.Project.Effects.Audio.BandPassFilterEffect, YukkuriMovieMaker";
const NOTCH: &str = "YukkuriMovieMaker.Project.Effects.Audio.NotchFilterEffect, YukkuriMovieMaker";
const PEAK: &str = "YukkuriMovieMaker.Project.Effects.Audio.PeakFilterEffect, YukkuriMovieMaker";
const LOW_SHELF: &str = "YukkuriMovieMaker.Project.Effects.Audio.LowShelfFilterEffect, YukkuriMovieMaker";
const HIGH_SHELF: &str = "YukkuriMovieMaker.Project.Effects.Audio.HighShelfFilterEffect, YukkuriMovieMaker";
const DECIBEL_VOLUME: &str = "YukkuriMovieMaker.Plugin.Community.Effect.Audio.DecibelVolume.DecibelVolumeEffect, YukkuriMovieMaker.Plugin.Community";
const PAN: &str = "YukkuriMovieMaker.Project.Effects.Audio.PanEffect, YukkuriMovieMaker";
const TREMOLO: &str = "YukkuriMovieMaker.Project.Effects.Audio.TremoloEffect, YukkuriMovieMaker";
const BIT_CRUSHER: &str = "YukkuriMovieMaker.Project.Effects.Audio.BitCrusherEffect, YukkuriMovieMaker";
const DISTORTION: &str = "YukkuriMovieMaker.Project.Effects.Audio.DistortionEffect, YukkuriMovieMaker";
const COMPRESSOR: &str = "YukkuriMovieMaker.Project.Effects.Audio.CompressorEffect, YukkuriMovieMaker";
const LIMITER: &str = "YukkuriMovieMaker.Project.Effects.Audio.LimiterEffect, YukkuriMovieMaker";
const VIBRATO: &str = "YukkuriMovieMaker.Project.Effects.Audio.VibratoEffect, YukkuriMovieMaker";
const EXPOSURE: &str = "YukkuriMovieMaker.Project.Effects.ExposureEffect, YukkuriMovieMaker";
const SEPIA: &str = "YukkuriMovieMaker.Project.Effects.SepiaEffect, YukkuriMovieMaker";
const LINEAR_TRANSFER: &str = "YukkuriMovieMaker.Project.Effects.LinearTransferEffect, YukkuriMovieMaker";
const SHOW_ONLY_PREVIEW: &str = "YukkuriMovieMaker.Project.Effects.ShowOnlyPreviewEffect, YukkuriMovieMaker";
const MOSAIC: &str = "YukkuriMovieMaker.Project.Effects.MosaicEffect, YukkuriMovieMaker";
#[cfg(test)]
const RECTANGLE_MOSAIC: &str = "YukkuriMovieMaker.Project.Effects.MosaicParameters.RectangleMosaicParameter, YukkuriMovieMaker";

fn mosaic_parameter(shape: MosaicShape) -> String {
    format!("YukkuriMovieMaker.Project.Effects.MosaicParameters.{}MosaicParameter, YukkuriMovieMaker", shape.name())
}
const ROUND_CORNER: &str = "YukkuriMovieMaker.Project.Effects.RoundCornerEffect, YukkuriMovieMaker";
const MONAURAL: &str = "YukkuriMovieMaker.Project.Effects.Audio.MonauralEffect, YukkuriMovieMaker";
const DELAY: &str = "YukkuriMovieMaker.Project.Effects.Audio.DelayEffect, YukkuriMovieMaker";
const GAUSSIAN_BLUR: &str = "YukkuriMovieMaker.Project.Effects.GaussianBlurEffect, YukkuriMovieMaker";
const CHROMA_KEY: &str = "YukkuriMovieMaker.Project.Effects.ChromaKeyEffect, YukkuriMovieMaker";
const MONOCOLORIZATION: &str = "YukkuriMovieMaker.Project.Effects.MonocolorizationEffect, YukkuriMovieMaker";
const OUTLINE: &str = "YukkuriMovieMaker.Project.Effects.OutlineEffect, YukkuriMovieMaker";
const CHROMATIC_ABERRATION: &str = "YukkuriMovieMaker.Project.Effects.ChromaticAberrationEffect, YukkuriMovieMaker";
const FILL_FOREGROUND: &str = "YukkuriMovieMaker.Project.Effects.FillForegroundEffect, YukkuriMovieMaker";
const FILL_BACKGROUND: &str = "YukkuriMovieMaker.Project.Effects.FillBackgroundEffect, YukkuriMovieMaker";
const COLOR_CORRECTION: &str = "YukkuriMovieMaker.Plugin.Community.Effect.Video.ColorCorrection.ColorCorrectionEffect, YukkuriMovieMaker.Plugin.Community";

#[cfg(test)]
pub(crate) fn decode(item: &Value, kind: ClipKind, label: &str) -> Result<Vec<ClipEffect>, String> {
    decode_for_clip(item, kind, label, 0, 1, 30, &[])
}

pub(crate) fn decode_for_clip(
    item: &Value, kind: ClipKind, label: &str, start: u64, duration: u64, fps: u32, markers: &[u64],
) -> Result<Vec<ClipEffect>, String> {
    decode_for_clip_with_opaque(item, kind, label, start, duration, fps, markers)
        .map(|(effects, _)| effects)
}

pub(crate) fn decode_for_clip_with_opaque(
    item: &Value, kind: ClipKind, label: &str, start: u64, duration: u64, fps: u32, markers: &[u64],
) -> Result<(Vec<ClipEffect>, Vec<crate::document::YmmpOpaqueEffect>), String> {
    let array = |key| match item.get(key) {
        None | Some(Value::Null) => Ok(&[][..]),
        Some(Value::Array(values)) => Ok(values.as_slice()),
        _ => Err(format!("{label}: invalid {key} array")),
    };
    let audio = array("AudioEffects")?;
    if !audio.is_empty() && !matches!(kind, ClipKind::Audio | ClipKind::Video)
        && crate::ymmp::type_name(item) != Some("GroupItem") {
        return Err(format!("{label}: AudioEffects are unsupported for this item"));
    }
    let video_key = if crate::ymmp::type_name(item) == Some("TachieFaceItem")
        && item.get("TachieFaceEffects").is_some_and(|v| !v.is_null())
    {
        "TachieFaceEffects"
    } else {
        "VideoEffects"
    };
    let video = array(video_key)?;
    if !video.is_empty() && matches!(kind, ClipKind::Audio) {
        return Err(format!("{label}: VideoEffects are unsupported for this item"));
    }
    let mut decoded = Vec::with_capacity(audio.len() + video.len());
    let mut opaque = Vec::new();
    for (index, effect) in audio.iter().enumerate() {
        if crate::ymmp::is_iyahon_effect(effect) {
            return Err(format!("{label} AudioEffects[{index}]: visual effect in audio array"));
        }
        let decoded_effect = decode_effect(effect, start, duration, fps, markers)
            .map_err(|error| format!("{label} AudioEffects[{index}]: {error}"))?;
        if !decoded_effect.is_audio() {
            return Err(format!("{label} AudioEffects[{index}]: visual effect in audio array"));
        }
        decoded.push(decoded_effect);
    }
    let mut video_normal = 0usize;
    for (index, effect) in video.iter().enumerate() {
        if crate::ymmp::is_iyahon_effect(effect) {
            opaque.push(crate::document::YmmpOpaqueEffect {
                field: video_key.to_owned(),
                normal_before: video_normal,
                sources: Default::default(),
                value: effect.clone(),
            });
            continue;
        }
        let decoded_effect = decode_effect(effect, start, duration, fps, markers)
            .map_err(|error| format!("{label} {video_key}[{index}]: {error}"))?;
        if decoded_effect.is_audio() {
            return Err(format!("{label} {video_key}[{index}]: audio effect in video array"));
        }
        if !decoded_effect.supports_visual_kind(kind) {
            return Err(format!("{label} {video_key}[{index}]: effect is unsupported for this item"));
        }
        video_normal += 1;
        decoded.push(decoded_effect);
    }
    Ok((decoded, opaque))
}

/// Re-insert opaque plugin effects at their original positions among decoded effects.
pub(crate) fn merge_opaque_effects(
    normal: Vec<Value>, opaque: &[crate::document::YmmpOpaqueEffect], field: &str,
) -> Vec<Value> {
    let mut entries = opaque.iter().filter(|entry| entry.field == field).peekable();
    if entries.peek().is_none() { return normal; }
    let mut merged = Vec::with_capacity(normal.len() + opaque.len());
    for (index, value) in normal.into_iter().enumerate() {
        while entries.peek().is_some_and(|entry| entry.normal_before <= index) {
            merged.push(entries.next().expect("peeked opaque effect").value.clone());
        }
        merged.push(value);
    }
    for entry in entries {
        merged.push(entry.value.clone());
    }
    merged
}

pub(crate) fn effect_color(effect: &Value, brush_key: &str, legacy_key: &str) -> Result<u32, String> {
    let legacy = effect.get(legacy_key).filter(|v| !v.is_null());
    let color = if let Some(brush) = effect.get(brush_key) {
        let parameter = crate::ymmp::solid_brush_parameter(brush)?;
        if legacy.is_some() || brush.as_object().unwrap().keys().any(|k| !matches!(k.as_str(), "Type" | "Parameter"))
            || parameter.as_object().unwrap().keys().any(|k| !matches!(k.as_str(), "$type" | "Type" | "Color")) {
            return Err(format!("{brush_key}: unsupported or conflicting brush settings"));
        }
        parameter.get("Color")
    } else { legacy };
    color.map_or(Ok(u32::MAX), |v| crate::ymmp::parse_argb(v).ok_or_else(|| format!("{brush_key}: invalid color")))
}

fn normal_blend(effect: &Value) -> Result<(), String> {
    match effect.get("BlendMode") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Number(value)) if value.as_u64() == Some(0) => Ok(()),
        Some(Value::String(value)) if value == "Normal" => Ok(()),
        Some(value) if value.is_object() && constant(Some(value), 0.).ok() == Some(0.) => Ok(()),
        Some(_) => Err("BlendMode: only Normal is supported".into()),
    }
}

fn decode_effect(effect: &Value, start: u64, duration: u64, fps: u32, markers: &[u64]) -> Result<ClipEffect, String> {
    let fields = effect.as_object().ok_or("expected an effect object")?;
    let raw = effect.get("$type").and_then(Value::as_str).ok_or("missing effect $type")?;
    let params: &[&str] = match raw {
        GAMMA => &["Gamma", "Red", "Green", "Blue"],
        POSTERIZE => &["R", "G", "B"],
        BINARIZATION => &["Threshold", "IsInverted", "KeepColor"],
        BLOOM => &["Strength", "Threshold", "Blur", "IsFixedSizeEnabled", "IsColorizationEnabled", "Color"],
        TINT => &["Color"],
        SHADOW => &["X", "Y", "Opacity", "Zoom", "Angle", "Blur", "IsRotateAtCenter", "Brush", "Color"],
        SHARPEN => &["Sharpness", "Threshold"],
        CROP => &["Left", "Right", "Top", "Bottom", "IsCentering"],
        MARGIN => &["Top", "Bottom", "Left", "Right"],
        SKEW => &["AngleX", "AngleY", "CenterPoint", "CenterX", "CenterY"],
        INVERT => &[],
        FLIP => &["IsHorizontal", "IsVertical"],
        OPACITY => &["Opacity", "IsAbsolute"],
        EXPOSURE => &["Value"],
        SEPIA => &["Strength", "SepiaIntensity", "Intensity"],
        LINEAR_TRANSFER => &[
            "RedSlope", "RedYIntercept", "GreenSlope", "GreenYIntercept",
            "BlueSlope", "BlueYIntercept", "AlphaSlope", "AlphaYIntercept",
        ],
        LOW_PASS | HIGH_PASS | BAND_PASS | NOTCH => &["Frequency", "Q"],
        PEAK | LOW_SHELF | HIGH_SHELF => &["Frequency", "Q", "Gain"],
        AUDIO_FADE => &["Volume", "EffectTimeSeconds", "IsInEffect", "IsOutEffect", "EasingType", "EasingMode"],
        DECIBEL_VOLUME => &["Decibel"],
        VOLUME => &["Volume"],
        TREMOLO => &["Strength", "Frequency", "Depth", "Index"],
        BIT_CRUSHER => &["Strength", "BitDepth"],
        DISTORTION => &["Strength", "InputGain", "OutputGain", "Mode"],
        COMPRESSOR | LIMITER => &["Ratio", "Threshold", "MakeupGain", "Attack", "Release", "MinAmplitudeDb"],
        VIBRATO => &["Strength", "LfoFrequency", "Width"],
        PAN => &["Pan"],
        SHOW_ONLY_PREVIEW => &["IsPlaying", "IsPaused"],
        MOSAIC => &["MosaicType", "MosaicParameter"],
        ROUND_CORNER => &["Radius", "Blur"],
        MONAURAL => &["LRRatio"],
        DELAY => &["Strength", "Delay", "Feedback"],
        GAUSSIAN_BLUR => &["Blur", "IsHardBorderMode"],
        CHROMA_KEY => &["Color", "Tolerance", "Feather", "IsInvert"],
        MONOCOLORIZATION => &["Strength", "Color", "KeepBrightness"],
        OUTLINE => &[
            "StrokeThickness", "Opacity", "StrokeBrush", "StrokeColor", "IsOutlineOnly",
            "Quality", "Blur", "Smoothness", "X", "Y", "Rotation", "Zoom", "IsAngular",
        ],
        CHROMATIC_ABERRATION => &["Strength"],
        FILL_FOREGROUND => &["Opacity", "BlendMode", "IsBrushOnly", "Brush"],
        FILL_BACKGROUND => &["Opacity", "Round", "BlendMode", "IsBackgroundOnly", "Brush", "Top", "Bottom", "Left", "Right", "Color"],

        _ => return crate::standard::decode(raw, fields, start, duration, fps, markers),
    };
    if let Some(key) = fields.keys().find(|key| !matches!(key.as_str(), "$type" | "IsEnabled" | "Remark") && !params.contains(&key.as_str())) {
        return Err(format!("unsupported effect field {key}"));
    }
    let remark = match effect.get("Remark") {
        None | Some(Value::Null) => "",
        Some(value) => value.as_str().ok_or("Remark: expected a string")?,
    };
    let boolean = |key, default| match effect.get(key) {
        None => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| format!("{key}: expected a boolean")),
    };
    let enabled = boolean("IsEnabled", true)?;
    let channel_count = match raw {
        GAMMA => 4,
        POSTERIZE => 3,
        ROUND_CORNER => 2,
        LINEAR_TRANSFER => 8,
        SHADOW => 4, BLOOM => 3, OUTLINE => 4, MOSAIC => 1,
        SEPIA | SHARPEN => 2,
        EXPOSURE | MONOCOLORIZATION | CHROMA_KEY | BINARIZATION | CHROMATIC_ABERRATION => 1,
        FILL_FOREGROUND => 1,
        FILL_BACKGROUND => 6,
        CROP | MARGIN => 4,
        SKEW => 4,
        VOLUME | DECIBEL_VOLUME | PAN => 1,
        _ => 0,
    };
    let mut channels = vec![Vec::new(); channel_count];
    let mut channel = |index: usize, value: Option<&Value>, default, min, max| -> Result<f32, String> {
        let (base, keys) = crate::ymmp_animation::decode(value, markers, start, duration, fps, default)
            .map_err(|error| format!("animation: {error}"))?;
        if !(min as f32..=max as f32).contains(&base)
            || keys.iter().any(|key| !(min as f32..=max as f32).contains(&key.value))
        {
            return Err(format!("animated parameter outside range {min}–{max}"));
        }
        channels[index] = keys;
        Ok(base)
    };
    let decoded = match raw {
        GAMMA => ClipEffect::Gamma {
            gamma: channel(0, effect.get("Gamma"), 1., 0.01, 10.)?,
            red: channel(1, effect.get("Red"), 1., 0.01, 10.)?,
            green: channel(2, effect.get("Green"), 1., 0.01, 10.)?,
            blue: channel(3, effect.get("Blue"), 1., 0.01, 10.)?,
        },
        TINT => ClipEffect::Tint {
            color_argb: match effect.get("Color") {
                None => 0xffff_ffff,
                Some(color) => crate::ymmp::parse_argb(color).ok_or("Color: expected a hex ARGB/RGB color")?,
            },
        },
        SHADOW => {
            let number = |key, default| constant(effect.get(key), default).map_err(|error|
                format!("{key}: {error}"));
            if number("Zoom", 100.)? != 100. || number("Angle", 0.)? != 0. {
                return Err("Shadow Zoom must be 100% and Angle must be 0°".into());
            }
            if boolean("IsRotateAtCenter", false)? {
                return Err("Shadow center rotation is unsupported".into());
            }
            ClipEffect::Shadow {
                color_argb: effect_color(effect, "Brush", "Color")?,
                x: channel(0, effect.get("X"), 0., -100_000., 100_000.)?,
                y: channel(1, effect.get("Y"), 0., -100_000., 100_000.)?,
                opacity: channel(2, effect.get("Opacity"), 50., 0., 100.)?,
                blur: channel(3, effect.get("Blur"), 3., 0., 250.)?,
            }
        }
        SHARPEN => ClipEffect::Sharpen {
            sharpness: channel(0, effect.get("Sharpness"), 0., 0., 10.)?,
            threshold: channel(1, effect.get("Threshold"), 0., 0., 100.)?,
        },
        INVERT => ClipEffect::Invert,
        FLIP => {
            let axis = |key, default| match effect.get(key) {
                None => Ok(default),
                Some(value) => value.as_bool().ok_or_else(|| format!("{key}: expected a boolean")),
            };
            match (axis("IsHorizontal", true)?, axis("IsVertical", false)?) {
                (true, false) => ClipEffect::FlipHorizontal,
                (false, true) => ClipEffect::FlipVertical,
                (horizontal, vertical) => ClipEffect::Flip { horizontal, vertical },
            }
        }
        OPACITY => {
            let absolute = match effect.get("IsAbsolute") {
                None => false,
                Some(value) => value.as_bool().ok_or("IsAbsolute: expected a boolean")?,
            };
            let opacity = effect.get("Opacity");
            if opacity.is_some_and(|value| !crate::ymmp_animation::is_static(Some(value))) {
                let (_base, keys) = crate::ymmp_animation::decode(opacity, markers, start, duration, fps, 100.)
                    .map_err(|error| format!("Opacity: {error}"))?;
                if keys.len() < 2 || keys.iter().any(|key| !(0.0..=100.0).contains(&key.value)) {
                    return Err("Opacity: animation requires at least two keyframes in range 0–100".into());
                }
                ClipEffect::AnimatedOpacity { keys, absolute }
            } else {
                ClipEffect::Opacity { percent: bounded(opacity, 100., 0., 100.)?, absolute }
            }
        }
        POSTERIZE => ClipEffect::Posterize {
            red: channel(0, effect.get("R"), 4., 2., 16.)?,
            green: channel(1, effect.get("G"), 4., 2., 16.)?,
            blue: channel(2, effect.get("B"), 4., 2., 16.)?,
        },
        BLOOM => ClipEffect::Bloom {
            strength: channel(0, effect.get("Strength"), 100., 0., 100_000.)?,
            threshold: channel(1, effect.get("Threshold"), 50., 0., 100.)?,
            blur: channel(2, effect.get("Blur"), 50., 0., 250.)?,
            fixed_size: boolean("IsFixedSizeEnabled", false)?,
            colorize: boolean("IsColorizationEnabled", false)?,
            color_argb: effect.get("Color").map_or(Ok(u32::MAX), |c| crate::ymmp::parse_argb(c).ok_or("invalid bloom color"))?,
        },
        BINARIZATION => ClipEffect::Binarization {
            threshold: channel(0, effect.get("Threshold"), 50., 0., 100.)?,
            inverted: boolean("IsInverted", false)?,
            keep_color: boolean("KeepColor", false)?,
        },
        EXPOSURE => ClipEffect::Exposure { percent: channel(0, effect.get("Value"), 0., -200., 200.)? },
        SEPIA => ClipEffect::Sepia {
            strength: channel(0, effect.get("Strength"), 100., 0., 100.)?,
            intensity: match (effect.get("SepiaIntensity"), effect.get("Intensity")) {
                (modern, None) => channel(1, modern, 0.5, 0., 100.)?,
                (None, Some(legacy)) => legacy.as_f64().filter(|n| (0. ..=100.).contains(n))
                    .ok_or("Intensity: expected 0–100")? as f32,
                (Some(_), Some(_)) => return Err("conflicting SepiaIntensity and Intensity".into()),
            },
        },
        LINEAR_TRANSFER => ClipEffect::LinearTransfer {
            slope: [
                channel(0, effect.get("RedSlope"), 100., -100_000., 100_000.)?,
                channel(1, effect.get("GreenSlope"), 100., -100_000., 100_000.)?,
                channel(2, effect.get("BlueSlope"), 100., -100_000., 100_000.)?,
                channel(3, effect.get("AlphaSlope"), 100., -100_000., 100_000.)?,
            ],
            intercept: [
                channel(4, effect.get("RedYIntercept"), 0., -100_000., 100_000.)?,
                channel(5, effect.get("GreenYIntercept"), 0., -100_000., 100_000.)?,
                channel(6, effect.get("BlueYIntercept"), 0., -100_000., 100_000.)?,
                channel(7, effect.get("AlphaYIntercept"), 0., -100_000., 100_000.)?,
            ],
        },
        LOW_PASS | HIGH_PASS | BAND_PASS | NOTCH | PEAK | LOW_SHELF | HIGH_SHELF => {
            let frequency = bounded(
                effect.get("Frequency"),
                if raw == LOW_PASS { 60. } else { 1000. },
                0., 24_000.,
            )?;
            if !(0. ..24_000.).contains(&frequency) {
                return Err("Frequency: expected a value greater than 0 and less than 24000".into());
            }
            let q = bounded(effect.get("Q"), 1., 0.001, 1000.)?;
            if raw == PEAK || raw == LOW_SHELF || raw == HIGH_SHELF {
                let db = bounded(effect.get("Gain"), 1., 0., 60.)?;
                match raw {
                    PEAK => ClipEffect::Peak { hz: frequency, q, db },
                    LOW_SHELF => ClipEffect::LowShelf { hz: frequency, q, db },
                    _ => ClipEffect::HighShelf { hz: frequency, q, db },
                }
            } else {
                match raw {
                    LOW_PASS => ClipEffect::LowPass { hz: frequency, q },
                    HIGH_PASS => ClipEffect::HighPass { hz: frequency, q },
                    BAND_PASS => ClipEffect::BandPass { hz: frequency, q },
                    _ => ClipEffect::Notch { hz: frequency, q },
                }
            }
        }
        DECIBEL_VOLUME => ClipEffect::Gain { db: channel(0, effect.get("Decibel"), 0., -60., 60.)? },
        BIT_CRUSHER => {
            let bits = match effect.get("BitDepth") {
                None => 4,
                Some(value) => value.as_u64().filter(|bits| (1..=32).contains(bits))
                    .ok_or("BitDepth: expected an integer from 1 to 32")? as u8,
            };
            ClipEffect::BitCrusher {
                strength: bounded(effect.get("Strength"), 100., 0., 100.)?,
                bits,
            }
        }
        DISTORTION => {
            let scalar = |key, default, min: f64, max: f64| -> Result<f32, String> {
                let number = effect.get(key).map_or(Some(default as f64), Value::as_f64)
                    .ok_or_else(|| format!("{key}: expected a number"))?;
                if !(min..=max).contains(&number) || !(number as f32).is_finite() {
                    return Err(format!("{key}: expected a value from {min} to {max}"));
                }
                Ok(number as f32)
            };
            let mode = match effect.get("Mode") {
                None => DistortionMode::SoftClipping,
                Some(Value::String(name)) => match name.as_str() {
                    "SoftClipping" => DistortionMode::SoftClipping,
                    "HardClipping" => DistortionMode::HardClipping,
                    "Exponential" => DistortionMode::Exponential,
                    "FullWaveRectify" => DistortionMode::FullWaveRectify,
                    "HalfWaveRectify" => DistortionMode::HalfWaveRectify,
                    _ => return Err("Mode: unknown enum value".into()),
                },
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(0) => DistortionMode::SoftClipping,
                    Some(1) => DistortionMode::HardClipping,
                    Some(2) => DistortionMode::Exponential,
                    Some(3) => DistortionMode::FullWaveRectify,
                    Some(4) => DistortionMode::HalfWaveRectify,
                    _ => return Err("Mode: unknown enum value".into()),
                },
                _ => return Err("Mode: expected a string or enum number".into()),
            };
            ClipEffect::Distortion {
                strength: scalar("Strength", 100., 0., 100.)?,
                input_db: scalar("InputGain", 12., -60., 60.)?,
                output_db: scalar("OutputGain", -12., -60., 60.)?,
                mode,
            }
        }
        COMPRESSOR | LIMITER => {
            let scalar = |key, default, min: f64, max: f64| -> Result<f32, String> {
                let number = effect.get(key).map_or(Some(default as f64), Value::as_f64)
                    .ok_or_else(|| format!("{key}: expected a number"))?;
                if !(min..=max).contains(&number) || !(number as f32).is_finite() {
                    return Err(format!("{key}: expected a value from {min} to {max}"));
                }
                Ok(number as f32)
            };
            let ratio = bounded(effect.get("Ratio"), 2., 0., 32.)?;
            let threshold_db = bounded(effect.get("Threshold"), -12., -60., 0.)?;
            let makeup_gain_db = bounded(effect.get("MakeupGain"), 0., -80., 80.)?;
            let attack = bounded(effect.get("Attack"), 0.03, 0.01, 5.)?;
            let release = bounded(effect.get("Release"), 0.12, 0.12, 30.)?;
            let min_amplitude_db = scalar("MinAmplitudeDb", -120., -100_000., 0.)?;
            if raw == LIMITER {
                ClipEffect::Limiter { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db }
            } else {
                ClipEffect::Compressor { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db }
            }
        }
        VIBRATO => ClipEffect::Vibrato {
            strength: bounded(effect.get("Strength"), 100., 0., 100.)?,
            hz: bounded(effect.get("LfoFrequency"), 1., 0., 100.)?,
            width_ms: bounded(effect.get("Width"), 10., 0., 1_000.)?,
        },
        TREMOLO => ClipEffect::Tremolo {
            strength: bounded(effect.get("Strength"), 100., 0., 100.)?,
            hz: bounded(effect.get("Frequency"), 10., 0., 192_000.)?,
            depth: bounded(effect.get("Depth"), 50., 0., 100.)?,
            index: bounded(effect.get("Index"), 0.5, 0., 10.)?,
        },
        VOLUME => ClipEffect::Volume { percent: channel(0, effect.get("Volume"), 100., 0., 10_000.)? },
        AUDIO_FADE => {
            let easing = match effect.get("EasingType") {
                None => FadeEasing::Linear,
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(1) => FadeEasing::Linear, Some(2) => FadeEasing::Sine,
                    Some(3) => FadeEasing::Quad, Some(4) => FadeEasing::Cubic,
                    Some(5) => FadeEasing::Quart, Some(6) => FadeEasing::Quint,
                    Some(7) => FadeEasing::Expo, Some(8) => FadeEasing::Circ,
                    Some(9) => FadeEasing::Back, Some(10) => FadeEasing::Elastic,
                    Some(11) => FadeEasing::Bounce, Some(12) => FadeEasing::Jump,
                    _ => return Err("EasingType: unknown enum value".into()),
                },
                Some(Value::String(name)) => serde_json::from_value(Value::String(name.to_ascii_lowercase()))
                    .map_err(|_| "EasingType: unknown enum value")?,
                _ => return Err("EasingType: expected a string or enum number".into()),
            };
            let mode = match effect.get("EasingMode") {
                None => FadeMode::Out,
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(1) => FadeMode::In, Some(2) => FadeMode::Out,
                    Some(3) => FadeMode::InOut, Some(4) => FadeMode::OutIn,
                    _ => return Err("EasingMode: unknown enum value".into()),
                },
                Some(Value::String(name)) => match name.as_str() {
                    "In" => FadeMode::In,
                    "Out" => FadeMode::Out,
                    "InOut" => FadeMode::InOut,
                    "OutIn" => FadeMode::OutIn,
                    _ => return Err("EasingMode: unknown enum value".into()),
                },
                _ => return Err("EasingMode: expected a string or enum number".into()),
            };
            let scalar = |key, default, max| -> Result<f32, String> {
                let number = effect.get(key).map_or(Some(default as f64), Value::as_f64)
                    .ok_or_else(|| format!("{key}: expected a number"))?;
                if !(0.0..=max).contains(&number) || !(number as f32).is_finite() {
                    return Err(format!("{key}: expected a value from 0 to {max}"));
                }
                Ok(number as f32)
            };
            ClipEffect::AudioFade {
                seconds: scalar("EffectTimeSeconds", 0.3, 100_000.)?,
                volume: scalar("Volume", 0., 10_000.)?,
                fade_in: boolean("IsInEffect", true)?,
                fade_out: boolean("IsOutEffect", true)?,
                easing,
                mode,
            }
        }
        SHOW_ONLY_PREVIEW => ClipEffect::PreviewOnly {
            playing: boolean("IsPlaying", true)?,
            paused: boolean("IsPaused", false)?,
        },
        MOSAIC => {
            let shape = match effect.get("MosaicType") {
                None | Some(Value::Null) => MosaicShape::Rectangle,
                Some(value) => MosaicShape::ALL.into_iter()
                    .find(|shape| value.as_u64() == Some(*shape as u64) || value.as_str() == Some(shape.name()))
                    .ok_or("MosaicType: unsupported value")?,
            };
            let parameter = match effect.get("MosaicParameter") {
                None => None,
                Some(value) => {
                    let fields = value.as_object().ok_or("MosaicParameter: expected an object")?;
                    if fields.keys().any(|key| !matches!(key.as_str(), "$type" | "Size")) {
                        return Err("MosaicParameter: unsupported field".into());
                    }
                    match value.get("$type").and_then(Value::as_str) {
                        Some(actual) if actual == mosaic_parameter(shape) => (),
                        Some(_) => return Err("MosaicParameter: type does not match MosaicType".into()),
                        None => return Err("MosaicParameter: missing $type".into()),
                    }
                    Some(value)
                }
            };
            ClipEffect::Mosaic {
                size: channel(0, parameter.and_then(|value| value.get("Size")), 10., 0., 2000.)?,
                shape,
            }
        }
        ROUND_CORNER => ClipEffect::RoundCorner {
            radius: channel(0, effect.get("Radius"), 10., 0., 250.)?,
            blur: channel(1, effect.get("Blur"), 1., 0., 100.)?,
        },
        MONAURAL => ClipEffect::Monaural { ratio: bounded(effect.get("LRRatio"), 0., -100., 100.)? },
        DELAY => ClipEffect::Delay {
            strength: bounded(effect.get("Strength"), 100., 0., 100.)?,
            delay_ms: bounded(effect.get("Delay"), 20., 0., 100_000.)?,
            feedback: bounded(effect.get("Feedback"), 50., 0., 100.)?,
        },
        GAUSSIAN_BLUR => {
            let hard_border = boolean("IsHardBorderMode", false)?;
            let blur = effect.get("Blur");
            if blur.is_some_and(|value| !crate::ymmp_animation::is_static(Some(value))) {
                let (_base, keys) = crate::ymmp_animation::decode(blur, markers, start, duration, fps, 10.)
                    .map_err(|error| format!("Blur: {error}"))?;
                if keys.len() < 2 || keys.iter().any(|key| !(0.0..=250.0).contains(&key.value)) {
                    return Err("Blur: animation requires at least two keyframes in range 0–250".into());
                }
                ClipEffect::AnimatedGaussianBlur { keys, hard_border }
            } else {
                ClipEffect::GaussianBlur {
                    blur: bounded(blur, 10., 0., 250.)?,
                    hard_border,
                }
            }
        }
        CHROMA_KEY => ClipEffect::ChromaKey {
            color_argb: match effect.get("Color") {
                None => 0xffff_ffff,
                Some(color) => crate::ymmp::parse_argb(color).ok_or("Color: expected a hex ARGB/RGB color")?,
            },
            tolerance: channel(0, effect.get("Tolerance"), 10., 0., 100.)?,
            feather: boolean("Feather", false)?,
            invert: boolean("IsInvert", false)?,
        },
        MONOCOLORIZATION => ClipEffect::Monocolorization {
            color_argb: match effect.get("Color") {
                None => 0xffff_ffff,
                Some(color) => crate::ymmp::parse_argb(color).ok_or("Color: expected a hex ARGB/RGB color")?,
            },
            strength: channel(0, effect.get("Strength"), 100., 0., 100.)?,
            keep_brightness: boolean("KeepBrightness", true)?,
        },
        OUTLINE => {
            for (key, default) in [
                ("Quality", 64.0), ("Blur", 0.0), ("Smoothness", 100.0),
                ("Rotation", 0.0), ("Zoom", 100.0),
            ] {
                if constant(effect.get(key), default).map_err(|error| format!("{key}: {error}"))? != default {
                    return Err(format!("{key}: nondefault settings are unsupported"));
                }
            }
            if boolean("IsAngular", false)? {
                return Err("IsAngular: only false is supported".into());
            }
            ClipEffect::Outline {
                color_argb: effect_color(effect, "StrokeBrush", "StrokeColor")?,
                thickness: channel(0, effect.get("StrokeThickness"), 3., 0., 500.)?,
                opacity: channel(1, effect.get("Opacity"), 100., 0., 100.)?,
                x: channel(2, effect.get("X"), 0., -100_000., 100_000.)?,
                y: channel(3, effect.get("Y"), 0., -100_000., 100_000.)?,
                outline_only: boolean("IsOutlineOnly", false)?,
            }
        },
        PAN => {
            let amount = channel(0, effect.get("Pan"), 0., -100., 100.)? / 100.;
            for key in &mut channels[0] { key.value /= 100.; }
            ClipEffect::Pan { amount }
        },
        CHROMATIC_ABERRATION => ClipEffect::ChromaticAberration {
            strength: channel(0, effect.get("Strength"), 1., 0., 100.)?,
        },
        FILL_FOREGROUND => {
            normal_blend(effect)?;
            ClipEffect::FillForeground {
                color_argb: effect_color(effect, "Brush", "Color")?,
                opacity: channel(0, effect.get("Opacity"), 100., 0., 100.)?,
                brush_only: boolean("IsBrushOnly", false)?,
            }
        }
        FILL_BACKGROUND => {
            normal_blend(effect)?;
            ClipEffect::FillBackground {
                color_argb: effect_color(effect, "Brush", "Color")?,
                opacity: channel(0, effect.get("Opacity"), 100., 0., 100.)?,
                round: channel(1, effect.get("Round"), 0., 0., 100_000.)?,
                left: channel(2, effect.get("Left"), 0., -100_000., 100_000.)?,
                right: channel(3, effect.get("Right"), 0., -100_000., 100_000.)?,
                top: channel(4, effect.get("Top"), 0., -100_000., 100_000.)?,
                bottom: channel(5, effect.get("Bottom"), 0., -100_000., 100_000.)?,
                background_only: boolean("IsBackgroundOnly", false)?,
            }
        }
        SKEW => {
            let center = match effect.get("CenterPoint") {
                None | Some(Value::Null) => SkewCenter::Center,
                Some(Value::Number(value)) => {
                    let index = value.as_u64().ok_or("CenterPoint: invalid enum value")? as usize;
                    *SkewCenter::ALL.get(index).ok_or("CenterPoint: invalid enum value")?
                }
                Some(Value::String(value)) => SkewCenter::ALL.iter().copied()
                    .find(|center| center.name() == value)
                    .ok_or("CenterPoint: invalid enum value")?,
                Some(_) => return Err("CenterPoint: expected an enum number or name".into()),
            };
            ClipEffect::Skew {
                angle_x: channel(0, effect.get("AngleX"), 0., -100_000., 100_000.)?,
                angle_y: channel(1, effect.get("AngleY"), 0., -100_000., 100_000.)?,
                center,
                center_x: channel(2, effect.get("CenterX"), 0., -100_000., 100_000.)?,
                center_y: channel(3, effect.get("CenterY"), 0., -100_000., 100_000.)?,
            }
        }
        CROP | MARGIN => {
            let left = channel(0, effect.get("Left"), 0., 0., 100_000.)?;
            let right = channel(1, effect.get("Right"), 0., 0., 100_000.)?;
            let top = channel(2, effect.get("Top"), 0., 0., 100_000.)?;
            let bottom = channel(3, effect.get("Bottom"), 0., 0., 100_000.)?;
            if raw == MARGIN {
                ClipEffect::Margin { left, right, top, bottom }
            } else {
                ClipEffect::Crop { left, right, top, bottom, center: boolean("IsCentering", true)? }
            }
        }
        _ => return Err(format!("Unsupported effect: {raw}")),
    };
    let decoded = if channels.iter().any(|keys| !keys.is_empty()) {
        ClipEffect::Animated { effect: Box::new(decoded), channels }
    } else {
        decoded
    };
    if !decoded.validate() {
        return Err("effect parameter outside supported range".into());
    }
    Ok(decoded.with_options(enabled, remark.to_owned()))
}

fn constant(value: Option<&Value>, default: f32) -> Result<f32, &'static str> {
    let Some(value) = value else { return Ok(default); };
    if value.is_number() {
        return value.as_f64().map(|n| n as f32).filter(|n| n.is_finite()).ok_or("invalid parameter value");
    }
    let fields = value.as_object().ok_or("expected an animation object")?;
    if fields.keys().any(|key| !matches!(key.as_str(), "AnimationType" | "Span" | "Values" | "Bezier")) {
        return Err("unknown animation field");
    }
    if !crate::ymmp_animation::is_static(Some(value)) || value.get("Span").is_some_and(|span| span.as_f64() != Some(0.)) {
        return Err("animated or nondefault animation settings are unsupported");
    }
    if value.get("Bezier").is_some_and(|bezier| !crate::ymmp_animation::default_bezier(bezier)) {
        return Err("custom Bezier settings cannot be preserved");
    }
    let values = value.get("Values").and_then(Value::as_array).ok_or("missing animation Values")?;
    let [number] = values.as_slice() else { return Err("expected exactly one static value"); };
    if number.as_object().is_none_or(|fields| {
        fields.keys().any(|key| !matches!(key.as_str(), "Value" | "Frame"))
            || fields.get("Frame").is_some_and(|frame| frame.as_u64() != Some(0))
    }) {
        return Err("unknown keyframe fields");
    }
    number.get("Value").and_then(Value::as_f64).map(|n| n as f32).filter(|n| n.is_finite())
        .ok_or("invalid parameter value")
}

fn bounded(value: Option<&Value>, default: f32, min: f32, max: f32) -> Result<f32, String> {
    let number = constant(value, default).map_err(str::to_owned)?;
    if !(min..=max).contains(&number) {
        return Err("effect parameter outside supported range".into());
    }
    Ok(number)
}
#[cfg(test)]
pub(crate) fn encode(effects: &[ClipEffect], label: &str) -> Result<(Vec<Value>, Vec<Value>), String> {
    encode_for_clip(effects, label, 0, 1, &[], 30)
}

pub(crate) fn encode_for_clip(
    effects: &[ClipEffect], label: &str, start: u64, duration: u64, markers: &[u64], fps: u32,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    fn value(value: impl serde::Serialize) -> Value {
        json!({"AnimationType":"なし","Values":[{"Value":value}]})
    }
    let (mut audio, mut video) = (Vec::new(), Vec::new());
    for (index, effect) in effects.iter().enumerate() {
        let parameter = |channel: usize, base: f32, default: f32, name: &str| -> Result<Value, String> {
            if effect.channel(channel).is_empty() {
                return Ok(value(base));
            }
            crate::ymmp_animation::encode(effect.channel(channel), base, start, duration, markers, fps, default)
                .map_err(|error| format!("{label} VideoEffects[{index}] {name}: {error}"))?
                .ok_or_else(|| format!("{label} VideoEffects[{index}] {name}: animation is not representable"))
        };
        let mapped_parameter = |channel: usize, base: f32, default: f32, name: &str, map: &dyn Fn(f32) -> f32|
            -> Result<Value, String> {
            if effect.channel(channel).is_empty() {
                return Ok(value(map(base)));
            }
            let keys = effect.channel(channel).iter().map(|key| svvm_core::animation::Keyframe {
                value: map(key.value), ..*key
            }).collect::<Vec<_>>();
            crate::ymmp_animation::encode(&keys, map(base), start, duration, markers, fps, default)
                .map_err(|error| format!("{label} VideoEffects[{index}] {name}: {error}"))?
                .ok_or_else(|| format!("{label} VideoEffects[{index}] {name}: animation is not representable"))
        };
        let mut encoded = match *effect.base() {
            ClipEffect::Standard(ref data) => crate::standard::encode(data, parameter)?,
            ClipEffect::ChromaticAberration { strength } => json!({
                "$type":CHROMATIC_ABERRATION,
                "Strength":parameter(0, strength, 1., "Strength")?
            }),
            ClipEffect::FillForeground { color_argb, opacity, brush_only } => json!({
                "$type":FILL_FOREGROUND, "Opacity":parameter(0, opacity, 100., "Opacity")?,
                "BlendMode":0, "IsBrushOnly":brush_only, "Brush":solid_brush(color_argb)
            }),
            ClipEffect::FillBackground { color_argb, opacity, round, left, right, top, bottom, background_only } => json!({
                "$type":FILL_BACKGROUND,
                "Opacity":parameter(0, opacity, 100., "Opacity")?,
                "Round":parameter(1, round, 0., "Round")?,
                "Left":parameter(2, left, 0., "Left")?,
                "Right":parameter(3, right, 0., "Right")?,
                "Top":parameter(4, top, 0., "Top")?,
                "Bottom":parameter(5, bottom, 0., "Bottom")?,
                "BlendMode":0, "IsBackgroundOnly":background_only, "Brush":solid_brush(color_argb)
            }),
            ClipEffect::Gamma { gamma, red, green, blue } => json!({
                "$type":GAMMA,
                "Gamma":parameter(0, gamma, 1., "Gamma")?,
                "Red":parameter(1, red, 1., "Red")?,
                "Green":parameter(2, green, 1., "Green")?,
                "Blue":parameter(3, blue, 1., "Blue")?
            }),
            ClipEffect::Sharpen { sharpness, threshold } => json!({
                "$type":SHARPEN,
                "Sharpness":parameter(0, sharpness, 0., "Sharpness")?,
                "Threshold":parameter(1, threshold, 0., "Threshold")?
            }),
            ClipEffect::Margin { top, bottom, left, right } => json!({
                "$type":MARGIN,
                "Top":parameter(2, top, 0., "Top")?,
                "Bottom":parameter(3, bottom, 0., "Bottom")?,
                "Left":parameter(0, left, 0., "Left")?,
                "Right":parameter(1, right, 0., "Right")?
            }),
            ClipEffect::Skew { angle_x, angle_y, center, center_x, center_y } => json!({
                "$type":SKEW,
                "AngleX":parameter(0, angle_x, 0., "AngleX")?,
                "AngleY":parameter(1, angle_y, 0., "AngleY")?,
                "CenterPoint":SkewCenter::ALL.iter().position(|value| *value == center).unwrap(),
                "CenterX":parameter(2, center_x, 0., "CenterX")?,
                "CenterY":parameter(3, center_y, 0., "CenterY")?
            }),
            ClipEffect::Crop { left, right, top, bottom, center } => json!({
                "$type":CROP,
                "Left":parameter(0, left, 0., "Left")?,
                "Right":parameter(1, right, 0., "Right")?,
                "Top":parameter(2, top, 0., "Top")?,
                "Bottom":parameter(3, bottom, 0., "Bottom")?,
                "IsCentering":center
            }),
            ClipEffect::Invert => json!({"$type":INVERT}),
            ClipEffect::FlipHorizontal => json!({"$type":FLIP,"IsHorizontal":true,"IsVertical":false}),
            ClipEffect::FlipVertical => json!({"$type":FLIP,"IsHorizontal":false,"IsVertical":true}),
            ClipEffect::Flip { horizontal, vertical } =>
                json!({"$type":FLIP,"IsHorizontal":horizontal,"IsVertical":vertical}),
            ClipEffect::Opacity { percent, absolute } => json!({
                "$type":OPACITY,"Opacity":value(percent),"IsAbsolute":absolute
            }),
            ClipEffect::AnimatedOpacity { ref keys, absolute } => {
                let animation = crate::ymmp_animation::encode(keys, keys.first().map_or(100., |key| key.value),
                    start, duration, markers, fps, 100.)
                    .map_err(|error| format!("{label} VideoEffects[{index}] Opacity: {error}"))?
                    .ok_or_else(|| format!("{label} VideoEffects[{index}] Opacity: animation is not representable"))?;
                json!({"$type":OPACITY,"Opacity":animation,"IsAbsolute":absolute})
            },
            ClipEffect::AnimatedGaussianBlur { ref keys, hard_border } => {
                let animation = crate::ymmp_animation::encode(keys, keys.first().map_or(10., |key| key.value),
                    start, duration, markers, fps, 10.)
                    .map_err(|error| format!("{label} VideoEffects[{index}] Blur: {error}"))?
                    .ok_or_else(|| format!("{label} VideoEffects[{index}] Blur: animation is not representable"))?;
                json!({"$type":GAUSSIAN_BLUR,"Blur":animation,"IsHardBorderMode":hard_border})
            },
            ClipEffect::Exposure { percent } =>
                json!({"$type":EXPOSURE,"Value":parameter(0, percent, 0., "Value")?}),
            ClipEffect::Sepia { strength, intensity } => json!({
                "$type":SEPIA,
                "Strength":parameter(0, strength, 100., "Strength")?,
                "SepiaIntensity":parameter(1, intensity, 0.5, "SepiaIntensity")?
            }),
            ClipEffect::Posterize { red, green, blue } => json!({
                "$type":POSTERIZE,
                "R":parameter(0, red, 4., "R")?,
                "G":parameter(1, green, 4., "G")?,
                "B":parameter(2, blue, 4., "B")?
            }),
            ClipEffect::Bloom { strength, threshold, blur, fixed_size, colorize, color_argb } => json!({
                "$type":BLOOM,
                "Strength":parameter(0, strength, 100., "Strength")?,
                "Threshold":parameter(1, threshold, 50., "Threshold")?,
                "Blur":parameter(2, blur, 50., "Blur")?,
                "IsFixedSizeEnabled":fixed_size, "IsColorizationEnabled":colorize, "Color":format!("#{color_argb:08X}")
            }),
            ClipEffect::Binarization { threshold, inverted, keep_color } => json!({
                "$type":BINARIZATION,
                "Threshold":parameter(0, threshold, 50., "Threshold")?,
                "IsInverted":inverted, "KeepColor":keep_color
            }),
            ClipEffect::Tint { color_argb } => json!({
                "$type":TINT, "Color":format!("#{color_argb:08X}")
            }),
            ClipEffect::Shadow { color_argb, x, y, opacity, blur } => json!({
                "$type":SHADOW,
                "X":parameter(0, x, 0., "X")?,
                "Y":parameter(1, y, 0., "Y")?,
                "Opacity":parameter(2, opacity, 50., "Opacity")?,
                "Zoom":value(100.), "Angle":value(0.),
                "Blur":parameter(3, blur, 3., "Blur")?,
                "IsRotateAtCenter":false, "Brush":solid_brush(color_argb),
            }),
            ClipEffect::LinearTransfer { slope, intercept } => json!({
                "$type":LINEAR_TRANSFER,
                "RedSlope":parameter(0, slope[0], 100., "RedSlope")?,
                "GreenSlope":parameter(1, slope[1], 100., "GreenSlope")?,
                "BlueSlope":parameter(2, slope[2], 100., "BlueSlope")?,
                "AlphaSlope":parameter(3, slope[3], 100., "AlphaSlope")?,
                "RedYIntercept":parameter(4, intercept[0], 0., "RedYIntercept")?,
                "GreenYIntercept":parameter(5, intercept[1], 0., "GreenYIntercept")?,
                "BlueYIntercept":parameter(6, intercept[2], 0., "BlueYIntercept")?,
                "AlphaYIntercept":parameter(7, intercept[3], 0., "AlphaYIntercept")?,
            }),
            ClipEffect::Volume { percent } => json!({"$type":VOLUME,"Volume":parameter(0, percent, 100., "Volume")?}),
            ClipEffect::AudioFade { seconds, volume, fade_in, fade_out, easing, mode } => json!({
                "$type":AUDIO_FADE, "Volume":volume, "EffectTimeSeconds":seconds,
                "IsInEffect":fade_in, "IsOutEffect":fade_out,
                "EasingType":format!("{easing:?}"), "EasingMode":format!("{mode:?}")
            }),
            ClipEffect::LowPass { hz, q } => json!({"$type":LOW_PASS,"Frequency":value(hz),"Q":value(q)}),
            ClipEffect::HighPass { hz, q } => json!({"$type":HIGH_PASS,"Frequency":value(hz),"Q":value(q)}),
            ClipEffect::BandPass { hz, q } => json!({"$type":BAND_PASS,"Frequency":value(hz),"Q":value(q)}),
            ClipEffect::Notch { hz, q } => json!({"$type":NOTCH,"Frequency":value(hz),"Q":value(q)}),
            ClipEffect::Peak { db, .. } if db < 0. =>
                return Err(format!("{label} AudioEffects[{index}]: YMMP のピークフィルターは負のゲインに対応していません。")),
            ClipEffect::Peak { hz, q, db } => json!({"$type":PEAK,"Frequency":value(hz),"Q":value(q),"Gain":value(db)}),
            ClipEffect::LowShelf { hz, q, db } => json!({"$type":LOW_SHELF,"Frequency":value(hz),"Q":value(q),"Gain":value(db)}),
            ClipEffect::HighShelf { hz, q, db } => json!({"$type":HIGH_SHELF,"Frequency":value(hz),"Q":value(q),"Gain":value(db)}),
            ClipEffect::Tremolo { strength, hz, depth, index } => json!({
                "$type":TREMOLO,
                "Strength":value(strength), "Frequency":value(hz),
                "Depth":value(depth), "Index":value(index)
            }),
            ClipEffect::BitCrusher { strength, bits } => json!({
                "$type":BIT_CRUSHER, "Strength":value(strength), "BitDepth":bits
            }),
            ClipEffect::Distortion { strength, input_db, output_db, mode } => json!({
                "$type":DISTORTION, "Strength":strength, "InputGain":input_db, "OutputGain":output_db,
                "Mode":match mode {
                    DistortionMode::SoftClipping => "SoftClipping",
                    DistortionMode::HardClipping => "HardClipping",
                    DistortionMode::Exponential => "Exponential",
                    DistortionMode::FullWaveRectify => "FullWaveRectify",
                    DistortionMode::HalfWaveRectify => "HalfWaveRectify",
                }
            }),
            ClipEffect::Compressor { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db } => json!({
                "$type":COMPRESSOR,
                "Ratio":value(ratio), "Threshold":value(threshold_db), "MakeupGain":value(makeup_gain_db),
                // The nearest f32 for each minimum is slightly below YMM4's decimal bound.
                "Attack":value(f64::from(attack).max(0.01)), "Release":value(f64::from(release).max(0.12)),
                "MinAmplitudeDb":min_amplitude_db
            }),
            ClipEffect::Limiter { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db } => json!({
                "$type":LIMITER,
                "Ratio":value(ratio), "Threshold":value(threshold_db), "MakeupGain":value(makeup_gain_db),
                "Attack":value(f64::from(attack).max(0.01)), "Release":value(release),
                "MinAmplitudeDb":min_amplitude_db
            }),
            ClipEffect::Vibrato { strength, hz, width_ms } => json!({
                "$type":VIBRATO, "Strength":value(strength),
                "LfoFrequency":value(hz), "Width":value(width_ms)
            }),
            ClipEffect::Gain { db } => json!({"$type":DECIBEL_VOLUME,"Decibel":parameter(0, db, 0., "Decibel")?}),
            ClipEffect::Pan { amount } => {
                let keys = effect.channel(0);
                let pan = if keys.is_empty() { None } else {
                    let mut scaled = keys.to_vec();
                    for key in &mut scaled { key.value *= 100.; }
                    crate::ymmp_animation::encode(&scaled, amount * 100., start, duration, markers, fps, 0.)
                        .map_err(|error| format!("{label} AudioEffects[{index}] Pan: {error}"))?
                };
                json!({"$type":PAN,"Pan":pan.unwrap_or_else(|| value(amount * 100.))})
            }
            ClipEffect::PreviewOnly { playing, paused } =>
                json!({"$type":SHOW_ONLY_PREVIEW,"IsPlaying":playing,"IsPaused":paused}),
            ClipEffect::Mosaic { size, shape } => {
                json!({
                    "$type":MOSAIC, "MosaicType":shape.name(),
                    "MosaicParameter":{"$type":mosaic_parameter(shape), "Size":parameter(0, size, 10., "Size")?}
                })
            },
            ClipEffect::RoundCorner { radius, blur } => json!({
                "$type":ROUND_CORNER,
                "Radius":parameter(0, radius, 10., "Radius")?,
                "Blur":parameter(1, blur, 1., "Blur")?
            }),
            ClipEffect::Monaural { ratio } => json!({"$type":MONAURAL, "LRRatio":value(ratio)}),
            ClipEffect::Delay { strength, delay_ms, feedback } => json!({
                "$type":DELAY, "Strength":value(strength), "Delay":value(delay_ms), "Feedback":value(feedback)
            }),
            ClipEffect::Blur { sigma } => json!({
                "$type":GAUSSIAN_BLUR, "Blur":parameter(0, sigma, 10., "Blur")?, "IsHardBorderMode":false
            }),
            ClipEffect::GaussianBlur { blur, hard_border } => json!({
                "$type":GAUSSIAN_BLUR, "Blur":value(blur), "IsHardBorderMode":hard_border
            }),
            ClipEffect::ChromaKey { color_argb, tolerance, feather, invert } => json!({
                "$type":CHROMA_KEY, "Color":format!("#{color_argb:08X}"),
                "Tolerance":parameter(0, tolerance, 10., "Tolerance")?,
                "Feather":feather, "IsInvert":invert
            }),
            ClipEffect::Monocolorization { color_argb, strength, keep_brightness } => json!({
                "$type":MONOCOLORIZATION, "Color":format!("#{color_argb:08X}"),
                "Strength":parameter(0, strength, 100., "Strength")?, "KeepBrightness":keep_brightness
            }),
            ClipEffect::Grayscale => json!({
                "$type":MONOCOLORIZATION, "Color":"#FFFFFFFF",
                "Strength":value(100.), "KeepBrightness":true
            }),
            ClipEffect::Brightness { amount } => json!({
                "$type":COLOR_CORRECTION,
                "Lightness":mapped_parameter(0, amount, 100., "Lightness", &|value| 100. + 100. * value)?,
                "Contrast":value(100.), "HueRotation":value(0.), "Brightness":value(100.), "Saturation":value(100.)
            }),
            ClipEffect::Saturation { amount } => json!({
                "$type":COLOR_CORRECTION,
                "Lightness":value(100.), "Contrast":value(100.), "HueRotation":value(0.),
                "Brightness":value(100.),
                "Saturation":mapped_parameter(0, amount, 100., "Saturation", &|value| 100. + 100. * value)?
            }),
            ClipEffect::Outline { color_argb, thickness, opacity, x, y, outline_only } => json!({
                "$type":OUTLINE,
                "StrokeThickness":parameter(0, thickness, 3., "StrokeThickness")?,
                "Opacity":parameter(1, opacity, 100., "Opacity")?,
                "X":parameter(2, x, 0., "X")?,
                "Y":parameter(3, y, 0., "Y")?,
                "StrokeBrush":solid_brush(color_argb), "IsOutlineOnly":outline_only,
                "Quality":value(64.), "Blur":value(0.), "Smoothness":value(100.),
                "Rotation":value(0.), "Zoom":value(100.),
                "IsAngular":false
            }),
            _ => return Err(format!("{label} effect {index}: unsupported effect for YMMP export")),
        };
        if !effect.enabled() { encoded["IsEnabled"] = json!(false); }
        if !effect.remark().is_empty() { encoded["Remark"] = json!(effect.remark()); }
        if effect.is_audio() { audio.push(encoded); } else { video.push(encoded); }
    }
    Ok((audio, video))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_shared_effects_round_trip_animated_channels_brushes_flags_and_markers() {
        use svvm_core::animation::{InterpolationMode, Keyframe};

        let keys = |a, b| vec![
            Keyframe { frame: 5, value: a, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 25, value: b, interpolation: InterpolationMode::Linear },
        ];
        let animated = |effect, channels| ClipEffect::Animated { effect: Box::new(effect), channels };
        let effects = vec![
            animated(ClipEffect::ChromaticAberration { strength: 1. }, vec![keys(0., 100.)]),
            animated(ClipEffect::FillForeground { color_argb: 0x8040_3020, opacity: 80., brush_only: true }, vec![keys(0., 100.)]),
            animated(ClipEffect::FillBackground {
                color_argb: 0xff12_3456, opacity: 75., round: 12., left: -10., right: 20.,
                top: 30., bottom: -40., background_only: true,
            }, vec![keys(0., 100.), keys(0., 100.), keys(-100., 100.), keys(-100., 100.), keys(-100., 100.), keys(-100., 100.)]),
            animated(ClipEffect::Volume { percent: 100. }, vec![keys(0., 10_000.)]),
            animated(ClipEffect::Gain { db: 0. }, vec![keys(-60., 60.)]),
            animated(ClipEffect::Pan { amount: 0. }, vec![keys(-1., 1.)]),
        ];
        let effects: Vec<_> = effects.into_iter().map(|e| e.with_options(false, "round trip".into())).collect();
        let (audio, video) = encode_for_clip(&effects, "item", 5, 20, &[15], 30).unwrap();
        assert_eq!(audio.len(), 3);
        assert_eq!(video.len(), 3);
        assert_eq!(video[1]["Brush"]["Parameter"]["Color"], "#80403020");
        assert_eq!(video[2]["IsBackgroundOnly"], true);
        assert_eq!(audio[2]["Pan"]["Values"][0]["Value"], -100.);
        let mut serialized = json!({"AudioEffects":audio,"VideoEffects":video});
        // YMMP separates audio and video and inserts the shared marker into each curve.
        let round_trip = decode_for_clip(&serialized, ClipKind::Video, "item", 5, 20, 30, &[15]).unwrap();
        assert_eq!(round_trip[2].channel(0)[1].frame, 20);
        assert_eq!(round_trip[2].channel(0)[1].value, 0.5);
        let (audio, video) = encode_for_clip(&round_trip, "item", 5, 20, &[15], 30).unwrap();
        assert_eq!(serialized, json!({"AudioEffects":audio,"VideoEffects":video}));

        serialized["VideoEffects"][1]["BlendMode"] = json!(1);
        assert!(decode_for_clip(&serialized, ClipKind::Video, "item", 5, 20, 30, &[15]).is_err());
    }

    #[test]
    fn standard_effects_round_trip_defaults_flags_colors_and_reject_unsupported_values() {
        let defaults = [
            ClipEffect::Monaural { ratio: 0. },
            ClipEffect::Delay { strength: 100., delay_ms: 20., feedback: 50. },
            ClipEffect::GaussianBlur { blur: 10., hard_border: false },
            ClipEffect::ChromaKey { color_argb: 0xffff_ffff, tolerance: 10., feather: false, invert: false },
            ClipEffect::Monocolorization { color_argb: 0xffff_ffff, strength: 100., keep_brightness: true },
        ];
        let item = json!({
            "AudioEffects":[{"$type":MONAURAL},{"$type":DELAY}],
            "VideoEffects":[{"$type":GAUSSIAN_BLUR},{"$type":CHROMA_KEY},{"$type":MONOCOLORIZATION}]
        });
        assert_eq!(decode(&item, ClipKind::Video, "video").unwrap(), defaults);

        let effects = [
            ClipEffect::Monaural { ratio: -100. },
            ClipEffect::Delay { strength: 37.5, delay_ms: 4321., feedback: 87.5 },
            ClipEffect::GaussianBlur { blur: 250., hard_border: true },
            ClipEffect::ChromaKey {
                color_argb: 0x8012_34ab, tolerance: 75., feather: true, invert: true,
            },
            ClipEffect::Monocolorization {
                color_argb: 0xff01_0203, strength: 62.5, keep_brightness: false,
            },
        ];
        let (audio, video) = encode(&effects, "video").unwrap();
        assert_eq!(audio[0]["$type"], MONAURAL);
        assert_eq!(audio[0]["LRRatio"]["Values"][0]["Value"], -100.);
        assert_eq!(audio[1]["Strength"]["Values"][0]["Value"], 37.5);
        assert_eq!(audio[1]["Delay"]["Values"][0]["Value"], 4321.);
        assert_eq!(audio[1]["Feedback"]["Values"][0]["Value"], 87.5);
        assert_eq!(video[0]["IsHardBorderMode"], true);
        assert_eq!(video[1]["Color"], "#801234AB");
        assert_eq!(video[1]["Feather"], true);
        assert_eq!(video[1]["IsInvert"], true);
        assert_eq!(video[2]["KeepBrightness"], false);
        assert_eq!(decode(&json!({"AudioEffects":audio,"VideoEffects":video}),
            ClipKind::Video, "video").unwrap(), effects);

        for effect in [
            json!({"$type":MONAURAL,"LRRatio":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":1}]}}),
            json!({"$type":DELAY,"Delay":{"AnimationType":"直線移動","Values":[{"Value":20},{"Value":30}]}}),
            json!({"$type":DELAY,"Strength":100.1}),
            json!({"$type":DELAY,"Feedback":-0.1}),
        ] {
            assert!(decode(&json!({"AudioEffects":[effect]}), ClipKind::Audio, "audio").is_err());
        }
        for effect in [
            json!({"$type":GAUSSIAN_BLUR,"Blur":250.1}),
            json!({"$type":GAUSSIAN_BLUR,"IsHardBorderMode":1}),
            json!({"$type":CHROMA_KEY,"Tolerance":-0.1}),
            json!({"$type":CHROMA_KEY,"Color":"not-a-color"}),
            json!({"$type":CHROMA_KEY,"Feather":1}),
            json!({"$type":MONOCOLORIZATION,"Strength":100.1}),
            json!({"$type":MONOCOLORIZATION,"KeepBrightness":0}),
            json!({"$type":MONOCOLORIZATION,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn scalar_and_zero_frame_static_effect_values_decode_and_round_trip() {
        let source = json!({"VideoEffects":[
            {"$type":GAUSSIAN_BLUR,"Blur":12.5},
            {"$type":CHROMA_KEY,"Tolerance":{"Values":[{"Frame":0,"Value":25.}]}}
        ]});
        let decoded = decode(&source, ClipKind::Image, "image").unwrap();
        assert_eq!(decoded, [
            ClipEffect::GaussianBlur { blur: 12.5, hard_border: false },
            ClipEffect::ChromaKey {
                color_argb: u32::MAX, tolerance: 25., feather: false, invert: false,
            },
        ]);
        let (_, encoded) = encode(&decoded, "image").unwrap();
        assert_eq!(decode(&json!({"VideoEffects":encoded}), ClipKind::Image, "image").unwrap(), decoded);

        for value in [-0.1, 100.1] {
            assert!(decode(&json!({"VideoEffects":[{"$type":CHROMA_KEY,"Tolerance":value}]}),
                ClipKind::Image, "image").is_err());
        }
        assert!(decode(&json!({"VideoEffects":[{"$type":CHROMA_KEY,
            "Tolerance":{"Values":[{"Frame":1,"Value":25.}]}}]}), ClipKind::Image, "image").is_err());
    }

    #[test]
    fn outline_round_trips_static_brush_values_and_rejects_unsupported_parameters() {
        let defaults = [ClipEffect::Outline {
            color_argb: u32::MAX, thickness: 3., opacity: 100., x: 0., y: 0., outline_only: false,
        }];
        assert_eq!(decode(&json!({"VideoEffects":[{"$type":OUTLINE}]}),
            ClipKind::Image, "image").unwrap(), defaults);

        let effects = [ClipEffect::Outline {
            color_argb: 0x8044_5566, thickness: 3.5, opacity: 75., x: -12., y: 25., outline_only: true,
        }.with_options(false, "outlined".into())];
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(video[0]["StrokeThickness"]["Values"][0]["Value"], 3.5);
        assert_eq!(video[0]["Opacity"]["Values"][0]["Value"], 75.);
        assert_eq!(video[0]["X"]["Values"][0]["Value"], -12.);
        assert_eq!(video[0]["Y"]["Values"][0]["Value"], 25.);
        assert_eq!(video[0]["StrokeBrush"], solid_brush(0x8044_5566));
        for (key, expected) in [
            ("Quality", 64.), ("Blur", 0.), ("Smoothness", 100.),
            ("Rotation", 0.), ("Zoom", 100.),
        ] {
            assert_eq!(video[0][key]["Values"][0]["Value"], expected);
        }
        assert_eq!(video[0]["IsAngular"], false);
        assert_eq!(video[0]["IsOutlineOnly"], true);
        assert_eq!(video[0]["IsEnabled"], false);
        assert_eq!(video[0]["Remark"], "outlined");
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);

        for effect in [
            json!({"$type":OUTLINE,"StrokeThickness":{"Values":[{"Value":500.1}]}}),
            json!({"$type":OUTLINE,"Opacity":{"Values":[{"Value":100.1}]}}),
            json!({"$type":OUTLINE,"Quality":{"Values":[{"Value":32}]}}),
            json!({"$type":OUTLINE,"Blur":{"Values":[{"Value":1}]}}),
            json!({"$type":OUTLINE,"Smoothness":{"Values":[{"Value":99}]}}),
            json!({"$type":OUTLINE,"X":{"Values":[{"Value":100001}]}}),
            json!({"$type":OUTLINE,"Y":{"Values":[{"Value":-100001}]}}),
            json!({"$type":OUTLINE,"Rotation":{"Values":[{"Value":1}]}}),
            json!({"$type":OUTLINE,"Zoom":{"Values":[{"Value":99}]}}),
            json!({"$type":OUTLINE,"IsAngular":true}),
            json!({"$type":OUTLINE,"StrokeBrush":{"$type":"FutureBrush, Vendor"}}),
            json!({"$type":OUTLINE,"IsOutlineOnly":1}),
            json!({"$type":OUTLINE,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn mosaic_and_round_corner_import_export_static_typed_parameters() {
        let defaults = [
            ClipEffect::Mosaic { size: 10., shape: MosaicShape::Rectangle },
            ClipEffect::RoundCorner { radius: 10., blur: 1. },
        ];
        let source = json!({"VideoEffects":[
            {"$type":MOSAIC},
            {"$type":ROUND_CORNER}
        ]});
        assert_eq!(decode(&source, ClipKind::Image, "image").unwrap(), defaults);

        let effects = [
            ClipEffect::Mosaic { size: 42.5, shape: MosaicShape::Rectangle }.with_options(false, "keep".into()),
            ClipEffect::RoundCorner { radius: 250., blur: 100. },
        ];
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(video[0]["MosaicType"], "Rectangle");
        assert_eq!(video[0]["MosaicParameter"]["$type"], RECTANGLE_MOSAIC);
        assert_eq!(video[0]["MosaicParameter"]["Size"]["Values"][0]["Value"], 42.5);
        assert_eq!(video[0]["IsEnabled"], false);
        assert_eq!(video[0]["Remark"], "keep");
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);

        for effect in [
            json!({"$type":MOSAIC,"MosaicType":"Unknown"}),
            json!({"$type":MOSAIC,"MosaicType":6}),
            json!({"$type":MOSAIC,"MosaicType":0.5}),
            json!({"$type":MOSAIC,"MosaicType":"Circle","MosaicParameter":{"$type":RECTANGLE_MOSAIC,"Size":{"Values":[{"Value":10}]}}}),
            json!({"$type":MOSAIC,"MosaicParameter":{"$type":"FutureParameter, Vendor","Size":{"Values":[{"Value":10}]}}}),
            json!({"$type":MOSAIC,"MosaicParameter":{"$type":RECTANGLE_MOSAIC,"FutureParameter":0}}),
            json!({"$type":MOSAIC,"MosaicParameter":{"$type":RECTANGLE_MOSAIC,"Size":{"Values":[{"Value":2000.1}]}}}),
            json!({"$type":ROUND_CORNER,"Radius":{"Values":[{"Value":250.1}]}}),
            json!({"$type":ROUND_CORNER,"Blur":{"Values":[{"Value":-0.1}]}}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn mosaic_shapes_round_trip_numeric_and_named_types() {
        let effects: Vec<_> = MosaicShape::ALL.into_iter().enumerate().map(|(index, shape)| {
            let value = if index % 2 == 0 { json!(index) } else { json!(shape.name()) };
            let parameter_type = format!("YukkuriMovieMaker.Project.Effects.MosaicParameters.{shape:?}MosaicParameter, YukkuriMovieMaker");
            (json!({"$type":MOSAIC,"MosaicType":value,
                "MosaicParameter":{"$type":parameter_type,"Size":{"Values":[{"Value":42.5}]}}}),
             ClipEffect::Mosaic { size: 42.5, shape })
        }).collect();
        let input = json!({"VideoEffects":effects.iter().map(|(value, _)| value).collect::<Vec<_>>()});
        let decoded = decode(&input, ClipKind::Image, "image").unwrap();
        assert_eq!(decoded, effects.iter().map(|(_, effect)| effect.clone()).collect::<Vec<_>>());
        let (_, output) = encode(&decoded, "image").unwrap();
        assert_eq!(decode(&json!({"VideoEffects":output}), ClipKind::Image, "image").unwrap(), decoded);
        assert_eq!(decode(&json!({"VideoEffects":[{"$type":MOSAIC,"MosaicType":1}]}),
            ClipKind::Image, "image").unwrap(), [ClipEffect::Mosaic { size: 10., shape: MosaicShape::Triangle }]);
    }

    #[test]
    fn audio_filters_and_gain_round_trip_and_reject_unsupported_values() {
        let defaults = [
            ClipEffect::LowPass { hz: 60., q: 1. },
            ClipEffect::HighPass { hz: 1000., q: 1. },
            ClipEffect::BandPass { hz: 1000., q: 1. },
            ClipEffect::Notch { hz: 1000., q: 1. },
            ClipEffect::Gain { db: 0. },
        ];
        let item = json!({"AudioEffects":[
            {"$type":LOW_PASS},
            {"$type":HIGH_PASS},
            {"$type":BAND_PASS},
            {"$type":NOTCH},
            {"$type":DECIBEL_VOLUME}
        ]});
        assert_eq!(decode(&item, ClipKind::Audio, "audio").unwrap(), defaults);

        let effects = [
            ClipEffect::LowPass { hz: 23999.5, q: 0.001 },
            ClipEffect::HighPass { hz: 0.5, q: 1000. },
            ClipEffect::BandPass { hz: 12_345., q: 0.5 },
            ClipEffect::Notch { hz: 0.5, q: 1000. },
            ClipEffect::Gain { db: -60. },
        ];
        let (audio, video) = encode(&effects, "audio").unwrap();
        assert!(video.is_empty());
        assert_eq!(audio[2]["$type"], BAND_PASS);
        assert_eq!(audio[3]["$type"], NOTCH);
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(), effects);

        for effect in [
            json!({"$type":LOW_PASS,"Frequency":{"AnimationType":"なし","Values":[{"Value":24000}]}}),
            json!({"$type":HIGH_PASS,"Frequency":{"AnimationType":"なし","Values":[{"Value":0}]}}),
            json!({"$type":LOW_PASS,"Q":{"AnimationType":"なし","Values":[{"Value":0.0009}]}}),
            json!({"$type":HIGH_PASS,"Q":{"AnimationType":"なし","Values":[{"Value":1000.1}]}}),
            json!({"$type":BAND_PASS,"Frequency":{"AnimationType":"直線移動","Values":[{"Value":1000},{"Value":1100}]}}),
            json!({"$type":NOTCH,"Q":{"AnimationType":"直線移動","Values":[{"Value":1},{"Value":2}]}}),
            json!({"$type":LOW_PASS,"Frequency":{"AnimationType":"直線移動","Values":[{"Value":60},{"Value":61}]}}),
            json!({"$type":DECIBEL_VOLUME,"Decibel":{"AnimationType":"なし","Values":[{"Value":60.1}]}}),
            json!({"$type":DECIBEL_VOLUME,"Decibel":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":-60.1}]}}),
        ] {
            assert!(decode(&json!({"AudioEffects":[effect]}), ClipKind::Audio, "audio").is_err());
        }
    }
    #[test]
    fn tremolo_defaults_round_trip_and_rejects_unrepresentable_values() {
        let defaults = [ClipEffect::Tremolo {
            strength: 100., hz: 10., depth: 50., index: 0.5,
        }];
        assert_eq!(decode(&json!({"AudioEffects":[{"$type":TREMOLO}]}),
            ClipKind::Audio, "audio").unwrap(), defaults);

        let effects = [ClipEffect::Tremolo {
            strength: 40., hz: 1234.5, depth: 75., index: 2.5,
        }];
        let (audio, video) = encode(&effects, "audio").unwrap();
        assert!(video.is_empty());
        assert_eq!(audio[0]["$type"], TREMOLO);
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(), effects);

        for effect in [
            json!({"$type":TREMOLO,"Strength":{"AnimationType":"なし","Values":[{"Value":100.1}]}}),
            json!({"$type":TREMOLO,"Strength":{"AnimationType":"なし","Values":[{"Value":-0.1}]}}),
            json!({"$type":TREMOLO,"Frequency":{"AnimationType":"なし","Values":[{"Value":192001}]}}),
            json!({"$type":TREMOLO,"Depth":{"AnimationType":"なし","Values":[{"Value":100.1}]}}),
            json!({"$type":TREMOLO,"Index":{"AnimationType":"なし","Values":[{"Value":10.1}]}}),
            json!({"$type":TREMOLO,"Frequency":{"AnimationType":"直線移動","Values":[{"Value":10},{"Value":20}]}}),
            json!({"$type":TREMOLO,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"AudioEffects":[effect]}), ClipKind::Audio, "audio").is_err());
        }
    }

    #[test]
    fn bitcrusher_and_distortion_round_trip_and_reject_unsupported_values() {
        let defaults = [
            ClipEffect::BitCrusher { strength: 100., bits: 4 },
            ClipEffect::Distortion {
                strength: 100., input_db: 12., output_db: -12.,
                mode: DistortionMode::SoftClipping,
            },
        ];
        assert_eq!(decode(&json!({"AudioEffects":[
            {"$type":BIT_CRUSHER}, {"$type":DISTORTION}
        ]}), ClipKind::Audio, "audio").unwrap(), defaults);

        let effects = [
            ClipEffect::BitCrusher { strength: 42.5, bits: 32 },
            ClipEffect::Distortion {
                strength: 75., input_db: -60., output_db: 60.,
                mode: DistortionMode::HalfWaveRectify,
            },
        ];
        let (audio, video) = encode(&effects, "audio").unwrap();
        assert!(video.is_empty());
        assert_eq!(audio[1]["Mode"], "HalfWaveRectify");
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(), effects);

        for (mode, expected) in [
            (json!("SoftClipping"), DistortionMode::SoftClipping),
            (json!(1), DistortionMode::HardClipping),
            (json!(2), DistortionMode::Exponential),
            (json!(3), DistortionMode::FullWaveRectify),
            (json!(4), DistortionMode::HalfWaveRectify),
        ] {
            assert_eq!(decode(&json!({"AudioEffects":[{"$type":DISTORTION,"Mode":mode}]}),
                ClipKind::Audio, "audio").unwrap(),
                [ClipEffect::Distortion { strength: 100., input_db: 12., output_db: -12., mode: expected }]);
        }

        for effect in [
            json!({"$type":BIT_CRUSHER,"BitDepth":0}),
            json!({"$type":BIT_CRUSHER,"BitDepth":33}),
            json!({"$type":BIT_CRUSHER,"BitDepth":4.5}),
            json!({"$type":BIT_CRUSHER,"Strength":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":100}]}}),
            json!({"$type":BIT_CRUSHER,"FutureParameter":0}),
            json!({"$type":DISTORTION,"Mode":"softClipping"}),
            json!({"$type":DISTORTION,"Mode":5}),
            json!({"$type":DISTORTION,"Mode":true}),
            json!({"$type":DISTORTION,"InputGain":60.1}),
            json!({"$type":DISTORTION,"OutputGain":-60.1}),
            json!({"$type":DISTORTION,"Strength":"100"}),
            json!({"$type":DISTORTION,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"AudioEffects":[effect]}), ClipKind::Audio, "audio").is_err());
        }
    }

    #[test]
    fn compressor_round_trips_static_parameters_and_effect_options() {
        let default = ClipEffect::Compressor {
            ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 0.12,
            min_amplitude_db: -120.,
        };
        assert_eq!(decode(&json!({"AudioEffects":[{"$type":COMPRESSOR}]}),
            ClipKind::Audio, "audio").unwrap(), [default.clone()]);
        let minimum = ClipEffect::Compressor {
            ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.01, release: 0.12,
            min_amplitude_db: -120.,
        };
        let (audio, _) = encode(std::slice::from_ref(&minimum), "audio").unwrap();
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(), [minimum]);

        let effect = ClipEffect::Compressor {
            ratio: 8., threshold_db: -36., makeup_gain_db: 6., attack: 0.5, release: 4.,
            min_amplitude_db: -90.,
        }.with_options(false, "voice bus".into());
        let (audio, video) = encode(&[effect.clone()], "audio").unwrap();
        assert!(video.is_empty());
        assert_eq!(audio[0]["IsEnabled"], false);
        assert_eq!(audio[0]["Remark"], "voice bus");
        assert_eq!(audio[0]["Ratio"]["Values"][0]["Value"], 8.);
        assert_eq!(audio[0]["Threshold"]["Values"][0]["Value"], -36.);
        assert_eq!(audio[0]["MakeupGain"]["Values"][0]["Value"], 6.);
        assert_eq!(audio[0]["Attack"]["Values"][0]["Value"], 0.5);
        assert_eq!(audio[0]["Release"]["Values"][0]["Value"], 4.);
        assert_eq!(audio[0]["MinAmplitudeDb"], -90.);
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(), [effect]);

        for invalid in [
            json!({"$type":COMPRESSOR,"Ratio":{"Values":[{"Value":32.1}]}}),
            json!({"$type":COMPRESSOR,"Threshold":{"Values":[{"Value":-60.1}]}}),
            json!({"$type":COMPRESSOR,"MakeupGain":{"Values":[{"Value":80.1}]}}),
            json!({"$type":COMPRESSOR,"Attack":{"Values":[{"Value":0.009}]}}),
            json!({"$type":COMPRESSOR,"Release":{"Values":[{"Value":0.1}]}}),
            json!({"$type":COMPRESSOR,"MinAmplitudeDb":0.1}),
            json!({"$type":COMPRESSOR,"Ratio":{"AnimationType":"直線移動","Values":[{"Value":2},{"Value":4}]}}),
            json!({"$type":COMPRESSOR,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"AudioEffects":[invalid]}), ClipKind::Audio, "audio").is_err());
        }
    }

    #[test]
    fn limiter_and_vibrato_round_trip_and_reject_unsupported_ranges() {
        let limiter = ClipEffect::Limiter {
            ratio: 12., threshold_db: -3., makeup_gain_db: 2., attack: 0.02, release: 1.5,
            min_amplitude_db: -90.,
        }.with_options(false, "master".into());
        let vibrato = ClipEffect::Vibrato { strength: 45., hz: 3.5, width_ms: 24. };
        let (audio, video) = encode(&[limiter.clone(), vibrato.clone()], "audio").unwrap();
        assert!(video.is_empty());
        assert_eq!(audio[0]["$type"], LIMITER);
        assert_eq!(audio[0]["Release"]["Values"][0]["Value"], 1.5);
        assert_eq!(audio[1]["$type"], VIBRATO);
        assert_eq!(audio[1]["LfoFrequency"]["Values"][0]["Value"], 3.5);
        assert_eq!(audio[1]["Width"]["Values"][0]["Value"], 24.);
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(),
            [limiter, vibrato]);

        assert_eq!(decode(&json!({"AudioEffects":[{"$type":LIMITER}]}), ClipKind::Audio, "audio").unwrap(),
            [ClipEffect::Limiter {
                ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 0.12,
                min_amplitude_db: -120.,
            }]);
        for effect in [
            json!({"$type":LIMITER,"Release":{"Values":[{"Value":0.1}]}}),
            json!({"$type":VIBRATO,"Width":{"Values":[{"Value":1000.1}]}}),
            json!({"$type":VIBRATO,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"AudioEffects":[effect]}), ClipKind::Audio, "audio").is_err());
        }
    }

    #[test]
    fn audio_fade_round_trip_and_rejects_unsupported_values() {
        let effects = [ClipEffect::AudioFade {
            seconds: 1.25, volume: 42., fade_in: false, fade_out: true,
            easing: FadeEasing::Bounce, mode: FadeMode::InOut,
        }];
        let item = json!({"AudioEffects":[{
            "$type":AUDIO_FADE, "Volume":42, "EffectTimeSeconds":1.25,
            "IsInEffect":false, "IsOutEffect":true, "EasingType":"Bounce", "EasingMode":3
        }]});
        assert_eq!(decode(&item, ClipKind::Audio, "audio").unwrap(), effects);
        let (audio, video) = encode(&effects, "audio").unwrap();
        assert!(video.is_empty());
        assert_eq!(audio[0]["Volume"], 42.);
        assert_eq!(audio[0]["EffectTimeSeconds"], 1.25);
        assert_eq!(audio[0]["IsInEffect"], false);
        assert_eq!(audio[0]["IsOutEffect"], true);
        assert_eq!(audio[0]["EasingType"], "Bounce");
        assert_eq!(audio[0]["EasingMode"], "InOut");
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(), effects);

        for effect in [
            json!({"$type":AUDIO_FADE,"Volume":-1}),
            json!({"$type":AUDIO_FADE,"EffectTimeSeconds":100001}),
            json!({"$type":AUDIO_FADE,"Volume":"42"}),
            json!({"$type":AUDIO_FADE,"IsInEffect":1}),
            json!({"$type":AUDIO_FADE,"EasingType":"future"}),
            json!({"$type":AUDIO_FADE,"EasingType":13}),
            json!({"$type":AUDIO_FADE,"EasingMode":5}),
            json!({"$type":AUDIO_FADE,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"AudioEffects":[effect]}), ClipKind::Audio, "audio").is_err());
        }
    }

    #[test]
    fn peak_and_shelf_filters_round_trip_defaults_and_reject_unsupported_values() {
        assert!(encode(&[ClipEffect::Peak { hz: 125., q: 1., db: -3. }], "audio").is_err());
        let defaults = [
            ClipEffect::Peak { hz: 1000., q: 1., db: 1. },
            ClipEffect::LowShelf { hz: 1000., q: 1., db: 1. },
            ClipEffect::HighShelf { hz: 1000., q: 1., db: 1. },
        ];
        let item = json!({"AudioEffects":[
            {"$type":PEAK},
            {"$type":LOW_SHELF},
            {"$type":HIGH_SHELF}
        ]});
        assert_eq!(decode(&item, ClipKind::Audio, "audio").unwrap(), defaults);

        let effects = [
            ClipEffect::Peak { hz: 23999.5, q: 0.001, db: 0. },
            ClipEffect::LowShelf { hz: 100., q: 1., db: 12.5 },
            ClipEffect::HighShelf { hz: 12_345., q: 0.5, db: 60. },
        ];
        let (audio, video) = encode(&effects, "audio").unwrap();
        assert!(video.is_empty());
        assert_eq!(audio[0]["$type"], PEAK);
        assert_eq!(audio[1]["$type"], LOW_SHELF);
        assert_eq!(audio[2]["$type"], HIGH_SHELF);
        assert_eq!(decode(&json!({"AudioEffects":audio}), ClipKind::Audio, "audio").unwrap(), effects);

        for effect in [
            json!({"$type":PEAK,"Frequency":{"AnimationType":"直線移動","Values":[{"Value":1000},{"Value":1100}]}}),
            json!({"$type":LOW_SHELF,"Q":{"AnimationType":"直線移動","Values":[{"Value":1},{"Value":2}]}}),
            json!({"$type":HIGH_SHELF,"Gain":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":1}]}}),
            json!({"$type":PEAK,"Gain":{"AnimationType":"なし","Values":[{"Value":60.1}]}}),
            json!({"$type":LOW_SHELF,"Frequency":{"AnimationType":"なし","Values":[{"Value":24000}]}}),
            json!({"$type":HIGH_SHELF,"Q":{"AnimationType":"なし","Values":[{"Value":0.0009}]}}),
            json!({"$type":LOW_SHELF,"Q":{"AnimationType":"なし","Values":[{"Value":1000}]},"Gain":{"AnimationType":"なし","Values":[{"Value":60}]}}),
        ] {
            assert!(decode(&json!({"AudioEffects":[effect]}), ClipKind::Audio, "audio").is_err());
        }
    }

    #[test]
    fn sepia_imports_legacy_and_modern_parameters() {
        let item = json!({"VideoEffects":[{"$type":SEPIA,"Intensity":72.5}]});
        let effects = decode(&item, ClipKind::Image, "image").unwrap();
        assert_eq!(effects, [ClipEffect::Sepia { strength: 100., intensity: 72.5 }]);
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(video[0]["SepiaIntensity"]["Values"][0]["Value"], 72.5);
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);
        let animated = decode_effect(&json!({"$type":SEPIA,
            "Strength":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":100}]}
        }), 0, 30, 30, &[]).unwrap();
        assert_eq!(svvm_core::animation::sample_keys(animated.channel(0), 15), 50.);
    }

    #[test]
    fn exposure_and_linear_transfer_round_trip_static_values_and_defaults() {
        let defaults = [
            ClipEffect::Exposure { percent: 0. },
            ClipEffect::LinearTransfer { slope: [100.; 4], intercept: [0.; 4] },
        ];
        let item = json!({"VideoEffects":[
            {"$type":EXPOSURE},
            {"$type":LINEAR_TRANSFER}
        ]});
        assert_eq!(decode(&item, ClipKind::Image, "image").unwrap(), defaults);

        let effects = [
            ClipEffect::Exposure { percent: -125.5 },
            ClipEffect::LinearTransfer {
                slope: [-100_000., -2., 3.5, 100_000.],
                intercept: [100_000., 0., -0.25, -100_000.],
            },
        ];
        let item = json!({"VideoEffects":[
            {"$type":EXPOSURE,"Value":{"AnimationType":"なし","Values":[{"Value":-125.5}]}},
            {"$type":LINEAR_TRANSFER,
                "RedSlope":{"AnimationType":"なし","Values":[{"Value":-100000}]},
                "GreenSlope":{"AnimationType":"なし","Values":[{"Value":-2}]},
                "BlueSlope":{"AnimationType":"なし","Values":[{"Value":3.5}]},
                "AlphaSlope":{"AnimationType":"なし","Values":[{"Value":100000}]},
                "RedYIntercept":{"AnimationType":"なし","Values":[{"Value":100000}]},
                "GreenYIntercept":{"AnimationType":"なし","Values":[{"Value":0}]},
                "BlueYIntercept":{"AnimationType":"なし","Values":[{"Value":-0.25}]},
                "AlphaYIntercept":{"AnimationType":"なし","Values":[{"Value":-100000}]}}
        ]});
        assert_eq!(decode(&item, ClipKind::Image, "image").unwrap(), effects);
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);

        for effect in [
            json!({"$type":EXPOSURE,"Value":{"AnimationType":"なし","Values":[{"Value":200.1}]}}),
            json!({"$type":EXPOSURE,"FutureParameter":0}),
            json!({"$type":LINEAR_TRANSFER,"RedSlope":{"AnimationType":"なし","Values":[{"Value":100001}]}}),
            json!({"$type":LINEAR_TRANSFER,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn posterize_defaults_decode_authored_ymm_channels_and_round_trip() {
        let defaults = [ClipEffect::Posterize { red: 4., green: 4., blue: 4. }];
        assert_eq!(decode(&json!({"VideoEffects":[{"$type":POSTERIZE}]}),
            ClipKind::Image, "image").unwrap(), defaults);

        let authored = json!({"VideoEffects":[{
            "$type":POSTERIZE,
            "R":{"AnimationType":"なし","Values":[{"Value":2.5}]},
            "G":{"AnimationType":"なし","Values":[{"Value":8.75}]},
            "B":{"AnimationType":"なし","Values":[{"Value":16}]}
        }]});
        let effects = [ClipEffect::Posterize { red: 2.5, green: 8.75, blue: 16. }];
        assert_eq!(decode(&authored, ClipKind::Image, "image").unwrap(), effects);
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(video[0]["$type"], POSTERIZE);
        assert_eq!(video[0]["R"]["Values"][0]["Value"], 2.5);
        assert_eq!(video[0]["G"]["Values"][0]["Value"], 8.75);
        assert_eq!(video[0]["B"]["Values"][0]["Value"], 16.);
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);

        for effect in [
            json!({"$type":POSTERIZE,"G":{"AnimationType":"なし","Values":[{"Value":1.9}]}}),
            json!({"$type":POSTERIZE,"B":{"AnimationType":"なし","Values":[{"Value":16.1}]}}),
            json!({"$type":POSTERIZE,"Red":{"AnimationType":"なし","Values":[{"Value":4}]}}),
            json!({"$type":POSTERIZE,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn bloom_preserves_disabled_color_and_rejects_unsupported_settings() {
        let effect = ClipEffect::Bloom { strength: 175., threshold: 72., blur: 14., fixed_size: true,
            colorize: false, color_argb: 0x8040_2010 }.with_options(false, "glow".into());
        let (_, video) = encode(std::slice::from_ref(&effect), "test").unwrap();
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Text, "test").unwrap(), [effect]);
        for invalid in [json!({"$type":BLOOM,"Blur":{"Values":[{"Value":251}]}}),
            json!({"$type":BLOOM,"IsColorizationEnabled":1}), json!({"$type":BLOOM,"Color":"#xx"})] {
            assert!(decode_effect(&invalid, 0, 30, 30, &[]).is_err());
        }
    }

    #[test]
    fn binarization_defaults_decode_authored_settings_and_round_trip_options() {
        let defaults = [ClipEffect::Binarization { threshold: 50., inverted: false, keep_color: false }];
        assert_eq!(
            decode(&json!({"VideoEffects":[{"$type":BINARIZATION}]}), ClipKind::Image, "image").unwrap(),
            defaults
        );

        let effect = ClipEffect::Binarization { threshold: 63.25, inverted: true, keep_color: true }
            .with_options(false, "binary".into());
        let authored = json!({"VideoEffects":[{
            "$type":BINARIZATION,
            "Threshold":{"AnimationType":"なし","Values":[{"Value":63.25}]},
            "IsInverted":true,
            "KeepColor":true,
            "IsEnabled":false,
            "Remark":"binary"
        }]});
        assert_eq!(decode(&authored, ClipKind::Image, "image").unwrap(), [effect.clone()]);
        let (_, video) = encode(&[effect.clone()], "image").unwrap();
        assert_eq!(video[0]["$type"], BINARIZATION);
        assert_eq!(video[0]["Threshold"]["Values"][0]["Value"], 63.25);
        assert_eq!(video[0]["IsInverted"], true);
        assert_eq!(video[0]["KeepColor"], true);
        assert_eq!(video[0]["IsEnabled"], false);
        assert_eq!(video[0]["Remark"], "binary");
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), [effect]);

        for invalid in [
            json!({"$type":BINARIZATION,"Threshold":{"AnimationType":"なし","Values":[{"Value":100.1}]}}),
            json!({"$type":BINARIZATION,"IsInverted":1}),
            json!({"$type":BINARIZATION,"KeepColor":1}),
            json!({"$type":BINARIZATION,"FutureParameter":0}),
        ] {
            assert!(decode(&json!({"VideoEffects":[invalid]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn tint_defaults_parses_argb_and_rejects_malformed_colors() {
        assert_eq!(
            decode(&json!({"VideoEffects":[{"$type":TINT}]}), ClipKind::Image, "image").unwrap(),
            [ClipEffect::Tint { color_argb: 0xffff_ffff }]
        );
        let authored = json!({"VideoEffects":[
            {"$type":TINT,"Color":"#804080FF"},
            {"$type":TINT,"Color":"#4080FF"}
        ]});
        let effects = [
            ClipEffect::Tint { color_argb: 0x8040_80ff },
            ClipEffect::Tint { color_argb: 0xff40_80ff },
        ];
        assert_eq!(decode(&authored, ClipKind::Image, "image").unwrap(), effects);
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(video[0]["Color"], "#804080FF");
        assert_eq!(video[1]["Color"], "#FF4080FF");
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);
        for color in [json!("804080FF"), json!("#12345"), json!("#GG4080FF"), json!(42)] {
            assert!(decode(&json!({"VideoEffects":[{"$type":TINT,"Color":color}]}),
                ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn shadow_round_trips_static_subset_and_rejects_unsupported_settings() {
        let defaults = [ClipEffect::Shadow {
            color_argb: u32::MAX, x: 0., y: 0., opacity: 50., blur: 3.,
        }];
        assert_eq!(decode(&json!({"VideoEffects":[{"$type":SHADOW}]}),
            ClipKind::Image, "image").unwrap(), defaults);

        let shadow = ClipEffect::Shadow {
            color_argb: 0x8040_80ff, x: -12.5, y: 24., opacity: 73.5, blur: 18.,
        }.with_options(false, "static shadow".into());
        let (_, video) = encode(std::slice::from_ref(&shadow), "image").unwrap();
        assert_eq!(video[0]["$type"], SHADOW);
        assert_eq!(video[0]["X"]["Values"][0]["Value"], -12.5);
        assert_eq!(video[0]["Y"]["Values"][0]["Value"], 24.);
        assert_eq!(video[0]["Opacity"]["Values"][0]["Value"], 73.5);
        assert_eq!(video[0]["Blur"]["Values"][0]["Value"], 18.);
        assert_eq!(video[0]["Brush"]["Parameter"]["Color"], "#804080FF");
        assert_eq!(video[0]["Zoom"]["Values"][0]["Value"], 100.);
        assert_eq!(video[0]["Angle"]["Values"][0]["Value"], 0.);
        assert_eq!(video[0]["IsRotateAtCenter"], false);
        assert_eq!(video[0]["IsEnabled"], false);
        assert_eq!(video[0]["Remark"], "static shadow");
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), [shadow]);

        let legacy = json!({"VideoEffects":[{"$type":SHADOW,"Color":"#FF000000"}]});
        assert_eq!(decode(&legacy, ClipKind::Image, "image").unwrap(),
            [ClipEffect::Shadow { color_argb: 0xff00_0000, x: 0., y: 0., opacity: 50., blur: 3. }]);

        for invalid in [
            json!({"$type":SHADOW,"Opacity":{"Values":[{"Value":100.1}]}}),
            json!({"$type":SHADOW,"Blur":{"Values":[{"Value":250.1}]}}),
            json!({"$type":SHADOW,"Zoom":{"Values":[{"Value":99}]}}),
            json!({"$type":SHADOW,"Angle":{"Values":[{"Value":1}]}}),
            json!({"$type":SHADOW,"IsRotateAtCenter":true}),
            json!({"$type":SHADOW,"FutureParameter":0}),
            json!({"$type":SHADOW,"Brush":{"Type":"FutureBrush","Parameter":{}}}),
            json!({"$type":SHADOW,"Brush":{"Type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushPlugin, YukkuriMovieMaker","Parameter":{"$type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushParameter, YukkuriMovieMaker","Color":"bad"}}}),
        ] {
            assert!(decode(&json!({"VideoEffects":[invalid]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn flip_preserves_axes_and_stack_order() {
        let item = json!({"VideoEffects":[
            {"$type":FLIP},
            {"$type":FLIP,"IsHorizontal":false,"IsVertical":true},
            {"$type":INVERT},
            {"$type":FLIP,"IsHorizontal":true,"IsVertical":true},
            {"$type":FLIP,"IsHorizontal":false,"IsVertical":false}
        ]});
        let expected = [
            ClipEffect::FlipHorizontal,
            ClipEffect::FlipVertical,
            ClipEffect::Invert,
            ClipEffect::Flip { horizontal: true, vertical: true },
            ClipEffect::Flip { horizontal: false, vertical: false },
        ];
        assert_eq!(decode(&item, ClipKind::Image, "image").unwrap(), expected);
        let (_, video) = encode(&expected, "image").unwrap();
        assert_eq!(video[0]["IsHorizontal"], true);
        assert_eq!(video[0]["IsVertical"], false);
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), expected);
        assert!(decode(&json!({"VideoEffects":[{"$type":FLIP,"IsVertical":"true"}]}),
            ClipKind::Image, "image").is_err());
    }


    #[test]
    fn preview_only_defaults_and_round_trips_boolean_settings() {
        let effects = [
            ClipEffect::PreviewOnly { playing: true, paused: false },
            ClipEffect::PreviewOnly { playing: false, paused: true },
        ];
        let item = json!({"VideoEffects":[
            {"$type":SHOW_ONLY_PREVIEW},
            {"$type":SHOW_ONLY_PREVIEW,"IsPlaying":false,"IsPaused":true}
        ]});
        assert_eq!(decode(&item, ClipKind::Image, "image").unwrap(), effects);
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(video[0]["IsPlaying"], true);
        assert_eq!(video[0]["IsPaused"], false);
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);

        for effect in [
            json!({"$type":SHOW_ONLY_PREVIEW,"IsPlaying":"true"}),
            json!({"$type":SHOW_ONLY_PREVIEW,"IsPaused":0}),
            json!({"$type":SHOW_ONLY_PREVIEW,"FutureParameter":false}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }
    #[test]
    fn opacity_defaults_order_and_round_trip() {
        let effects = [
            ClipEffect::Opacity { percent: 100., absolute: false },
            ClipEffect::Opacity { percent: 42.5, absolute: true },
            ClipEffect::Invert,
        ];
        let item = json!({"VideoEffects":[
            {"$type":OPACITY},
            {"$type":OPACITY,
                "Opacity":{"AnimationType":"なし","Values":[{"Value":42.5}],"Span":0},
                "IsAbsolute":true},
            {"$type":INVERT}
        ]});
        assert_eq!(decode(&item, ClipKind::Image, "image").unwrap(), effects);
        let (_, video) = encode(&effects, "image").unwrap();
        assert_eq!(video[0]["$type"], OPACITY);
        assert_eq!(video[0]["Opacity"]["Values"][0]["Value"], 100.);
        assert_eq!(video[0]["IsAbsolute"], false);
        assert_eq!(decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap(), effects);
    }

    #[test]
    fn animated_gaussian_blur_round_trips_with_markers_and_effect_options() {
        use svvm_core::animation::{InterpolationMode, Keyframe};

        let source = json!({"VideoEffects":[
            {"$type":GAUSSIAN_BLUR,
             "Blur":{"AnimationType":"直線移動","Values":[{"Value":2},{"Value":80},{"Value":240}]},
             "IsHardBorderMode":true,"IsEnabled":false,"Remark":"focus"}
        ]});
        let effects = decode_for_clip(&source, ClipKind::Image, "image", 20, 10, 30, &[5]).unwrap();
        assert_eq!(effects, [ClipEffect::AnimatedGaussianBlur {
            keys: vec![
                Keyframe { frame: 20, value: 2., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 25, value: 80., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 30, value: 240., interpolation: InterpolationMode::Linear },
            ],
            hard_border: true,
        }.with_options(false, "focus".into())]);
        let (audio, video) = encode_for_clip(&effects, "image", 20, 10, &[5], 30).unwrap();
        assert!(audio.is_empty());
        assert_eq!(video[0]["IsEnabled"], false);
        assert_eq!(video[0]["Remark"], "focus");
        assert_eq!(video[0]["IsHardBorderMode"], true);
        assert_eq!(video[0]["Blur"]["Values"], json!([{"Value":2.0},{"Value":80.0},{"Value":240.0}]));
        assert_eq!(decode_for_clip(&json!({"VideoEffects":video}), ClipKind::Image,
            "image", 20, 10, 30, &[5]).unwrap(), effects);
    }

    #[test]
    fn rejects_malformed_animated_gaussian_blur() {
        for effect in [
            json!({"$type":GAUSSIAN_BLUR,"Blur":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":251}]}}),
            json!({"$type":GAUSSIAN_BLUR,"Blur":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":50},{"Value":100}]}}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn animated_opacity_round_trips_with_markers_and_effect_options() {
        use svvm_core::animation::{InterpolationMode, Keyframe};

        let source = json!({"VideoEffects":[
            {"$type":OPACITY,"IsAbsolute":true,
             "Opacity":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":50},{"Value":100}]},
             "IsEnabled":false,"Remark":"fade"},
            {"$type":OPACITY,"Opacity":{"AnimationType":"なし","Values":[{"Value":42}]}}
        ]});
        let effects = decode_for_clip(&source, ClipKind::Image, "image", 20, 10, 30, &[5]).unwrap();
        assert_eq!(effects, [
            ClipEffect::AnimatedOpacity {
                keys: vec![
                    Keyframe { frame: 20, value: 0., interpolation: InterpolationMode::Linear },
                    Keyframe { frame: 25, value: 50., interpolation: InterpolationMode::Linear },
                    Keyframe { frame: 30, value: 100., interpolation: InterpolationMode::Linear },
                ],
                absolute: true,
            }.with_options(false, "fade".into()),
            ClipEffect::Opacity { percent: 42., absolute: false },
        ]);
        let (audio, video) = encode_for_clip(&effects, "image", 20, 10, &[5], 30).unwrap();
        assert!(audio.is_empty());
        assert_eq!(video[0]["IsEnabled"], false);
        assert_eq!(video[0]["Remark"], "fade");
        assert_eq!(video[0]["IsAbsolute"], true);
        assert_eq!(video[0]["Opacity"]["Values"], json!([{"Value":0.0},{"Value":50.0},{"Value":100.0}]));
        assert_eq!(decode_for_clip(&json!({"VideoEffects":video}), ClipKind::Image,
            "image", 20, 10, 30, &[5]).unwrap(), effects);
    }

    #[test]
    fn animated_opacity_preserves_random_bezier_and_options() {
        use svvm_core::animation::{InterpolationMode, Keyframe};

        for animation in [
            json!({"AnimationType":6,"Span":0.5,"Values":[{"Value":0},{"Value":100}]}),
            json!({"AnimationType":"Linear_Bezier","Values":[{"Value":0},{"Value":100}],
                "Bezier":{"IsQuadratic":false,"Points":[
                    {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.25,"Y":0.125}},
                    {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.25,"Y":-0.125},"ControlPoint2":{"X":0.3,"Y":0.3}}
                ]}})
        ] {
            let effect = json!({"VideoEffects":[{"$type":OPACITY,"Opacity":animation,
                "IsEnabled":false,"Remark":"kept"}]});
            let decoded = decode_for_clip(&effect, ClipKind::Image, "image", 5, 20, 30, &[]).unwrap();
            let (_, encoded) = encode_for_clip(&decoded, "image", 5, 20, &[], 30).unwrap();
            assert_eq!(encoded[0]["IsEnabled"], false);
            assert_eq!(encoded[0]["Remark"], "kept");
            let round_trip = decode_for_clip(&json!({"VideoEffects":encoded}), ClipKind::Image,
                "image", 5, 20, 30, &[]).unwrap();
            assert_eq!(round_trip, decoded);
        }

        let keys = vec![
            Keyframe { frame: 5, value: 0., interpolation: InterpolationMode::Bezier([0.25, 0.125, 0.75, 0.875]) },
            Keyframe { frame: 25, value: 100., interpolation: InterpolationMode::Linear },
        ];
        let effect = ClipEffect::AnimatedOpacity { keys, absolute: false }.with_options(true, String::new());
        let (_, encoded) = encode_for_clip(&[effect], "image", 5, 20, &[], 30).unwrap();
        assert_eq!(encoded[0]["Opacity"]["AnimationType"], "Linear_Bezier");
    }

    #[test]
    fn rejects_malformed_opacity() {
        for effect in [
            json!({"$type":OPACITY,"Opacity":{"AnimationType":"なし","Values":[{"Value":-1}]}}),
            json!({"$type":OPACITY,"Opacity":{"AnimationType":"なし","Values":[{"Value":100.1}]}}),
            json!({"$type":OPACITY,"IsAbsolute":"true"}),
            json!({"$type":OPACITY,"FutureParameter":0}),
            json!({"$type":OPACITY,"Opacity":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":101}]}}),
            json!({"$type":OPACITY,"Opacity":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":50},{"Value":100}]}}),
            json!({"$type":OPACITY,"Opacity":{"AnimationType":"直線移動","Values":[{"Value":0},{"Value":50}],"Future":1}}),
        ] {
            assert!(decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn rejects_effect_state_that_cannot_survive_a_round_trip() {
        let cases = [
            ("IsEnabled", json!("false")), ("Remark", json!(1)),
            ("FutureParameter", json!(true)), ("$type", json!("Unknown.Effect, Vendor")),
            ("Gamma", json!({"Values":[{"Value":2,"Frame":3}]})),
            ("Gamma", json!({"Values":[{"Value":0}]})),
        ];
        for (key, value) in cases {
            let mut effect = json!({"$type":GAMMA});
            effect[key] = value;
            let error = decode(&json!({"VideoEffects":[effect]}), ClipKind::Image, "Timeline 2 item 4").unwrap_err();
            assert!(error.contains("Timeline 2 item 4 VideoEffects[0]"), "{error}");
        }
        assert!(decode(&json!({"VideoEffects":{}}), ClipKind::Video, "invalid").is_err());
    }

    #[test]
    fn preserves_disabled_effects_remarks_and_order_in_both_arrays() {
        let source = json!({
            "AudioEffects":[{"$type":DECIBEL_VOLUME,"Decibel":{"Values":[{"Value":-12}]},"IsEnabled":false,"Remark":"音声\r\n確認"}],
            "VideoEffects":[{"$type":INVERT,"Remark":"映像"},{"$type":OPACITY,"Opacity":{"Values":[{"Value":40}]},"IsEnabled":false}]
        });
        let effects = decode(&source, ClipKind::Video, "item").unwrap();
        assert_eq!(effects, [
            ClipEffect::Gain { db: -12.0 }.with_options(false, "音声\r\n確認".into()),
            ClipEffect::Invert.with_options(true, "映像".into()),
            ClipEffect::Opacity { percent: 40.0, absolute: false }.with_options(false, String::new()),
        ]);
        let (audio, video) = encode(&effects, "item").unwrap();
        assert_eq!(audio[0]["IsEnabled"], false);
        assert_eq!(video[1]["IsEnabled"], false);
        assert!(video[0].get("IsEnabled").is_none());
        assert_eq!(audio[0]["Remark"], "音声\r\n確認");
        assert_eq!(video[0]["Remark"], "映像");
        let legacy: ClipEffect = serde_json::from_value(json!({"kind":"disabled","effect":{"kind":"invert"}})).unwrap();
        assert_eq!(legacy, ClipEffect::Invert.with_options(false, String::new()));
        assert_eq!(decode(&json!({"AudioEffects":audio,"VideoEffects":video}), ClipKind::Video, "item").unwrap(), effects);
    }
    #[test]
    fn decodes_ymm_crop_defaults_and_rejects_invalid_margins() {
        let crop_type = CROP;
        let actual = json!({"$type":crop_type,
            "Left":{"AnimationType":"なし","Values":[{"Value":17.5}],"Span":0},
            "Bottom":{"AnimationType":"なし","Values":[{"Value":8.25}],"Span":0}
        });
        assert_eq!(decode(&json!({"VideoEffects":[actual]}), ClipKind::Image, "image").unwrap(),
            [ClipEffect::Crop { left:17.5, right:0., top:0., bottom:8.25, center:true }]);

        for bad in [
            json!({"$type":crop_type,"Left":-0.1}),
            json!({"$type":crop_type,"Left":100001}),
            json!({"$type":crop_type,"IsCentering":1}),
            json!({"$type":crop_type,"FutureParameter":0}),
            json!({"$type":MARGIN,"Bottom":100001}),
        ] {
            assert!(decode(&json!({"VideoEffects":[bad]}), ClipKind::Image, "image").is_err());
        }
    }

    #[test]
    fn color_transfer_effect_channels_round_trip() {
        let animated = |values: [f32; 2]| json!({
            "AnimationType":"直線移動",
            "Values":values.map(|value| json!({"Value":value}))
        });
        let source = json!({"VideoEffects":[
            {"$type":GAMMA, "Gamma":animated([0.01, 10.]), "Red":animated([1., 2.]),
             "Green":{"Values":[{"Value":1}]}, "Blue":animated([3., 4.])},
            {"$type":POSTERIZE, "R":animated([2., 16.]), "G":animated([4., 8.]), "B":{"Values":[{"Value":12}]}},
            {"$type":LINEAR_TRANSFER, "RedSlope":animated([-100000., 100000.]),
             "AlphaSlope":{"Values":[{"Value":100}]}, "GreenYIntercept":animated([-5., 5.])},
            {"$type":ROUND_CORNER, "Radius":animated([0., 250.]), "Blur":animated([0., 100.])}
        ]});
        let effects = decode_for_clip(&source, ClipKind::Image, "image", 0, 30, 30, &[]).unwrap();
        assert_eq!(effects[0].channel(0).len(), 2);
        assert_eq!(effects[0].channel(1).len(), 2);
        assert_eq!(effects[1].channel(0).len(), 2);
        assert_eq!(effects[2].channel(0).len(), 2);
        assert_eq!(effects[2].channel(5).len(), 2);
        assert_eq!(effects[3].channel(0).len(), 2);
        assert_eq!(effects[3].channel(1).len(), 2);
        let (_, encoded) = encode_for_clip(&effects, "image", 0, 30, &[], 30).unwrap();
        assert_eq!(decode_for_clip(&json!({"VideoEffects":encoded}), ClipKind::Image, "image", 0, 30, 30, &[]).unwrap(), effects);

        for (raw, key, value) in [
            (GAMMA, "Gamma", json!({"AnimationType":"なし","Values":[{"Value":0.009}]})),
            (POSTERIZE, "R", json!({"AnimationType":"なし","Values":[{"Value":16.1}]})),
            (LINEAR_TRANSFER, "AlphaYIntercept", json!({"AnimationType":"直線移動","Values":[{"Value":0},{"Value":100001}]})),
            (ROUND_CORNER, "Blur", json!({"AnimationType":"なし","Values":[{"Value":100.1}]})),
        ] {
            let mut invalid = json!({"$type":raw});
            invalid[key] = value;
            assert!(decode_effect(&invalid, 0, 30, 30, &[]).is_err());
        }
    }

    #[test]
    fn animated_effect_channels_round_trip_with_shared_markers_and_options() {

        let animated = |values: [f32; 3]| json!({
            "AnimationType":"直線移動",
            "Values":values.map(|value| json!({"Value":value}))
        });
        let source = json!({"VideoEffects":[
            {"$type":SHADOW,"X":animated([-10.,0.,10.]),"Blur":{"Values":[{"Value":8}]},
             "IsEnabled":false,"Remark":"shadow"},
            {"$type":BLOOM,"Strength":animated([20.,40.,60.]),"Threshold":{"Values":[{"Value":75}]},
             "Blur":animated([10.,20.,30.]),"IsFixedSizeEnabled":true},
            {"$type":OUTLINE,"StrokeThickness":animated([1.,3.,5.]),"Opacity":animated([30.,60.,90.]),
             "X":animated([-12.,0.,12.]),"Y":animated([5.,0.,-5.])},
            {"$type":MOSAIC,"MosaicParameter":{"$type":RECTANGLE_MOSAIC,"Size":animated([2.,8.,16.])}},
            {"$type":EXPOSURE,"Value":animated([-20.,0.,20.])},
            {"$type":MONOCOLORIZATION,"Strength":animated([10.,50.,90.])},
            {"$type":CHROMA_KEY,"Tolerance":animated([5.,25.,50.])},
            {"$type":SEPIA,"Strength":animated([10.,50.,90.]),"SepiaIntensity":animated([0.,25.,75.])},
            {"$type":BINARIZATION,"Threshold":animated([10.,50.,90.])},
            {"$type":SHARPEN,"Sharpness":animated([0.,5.,10.]),"Threshold":{"Values":[{"Value":40}]}}
        ]});
        let effects = decode_for_clip(&source, ClipKind::Image, "image", 20, 10, 30, &[5]).unwrap();
        assert!(matches!(effects[0], ClipEffect::Configured { enabled: false, .. }));
        assert_eq!(effects[0].remark(), "shadow");
        assert_eq!(effects[0].channel(0).len(), 3);
        assert!(effects[0].channel(1).is_empty());
        assert_eq!(effects[0].channel(3).len(), 0);
        assert_eq!(effects[2].channel(0).len(), 3);
        assert_eq!(effects[2].channel(1).len(), 3);
        assert_eq!(effects[2].channel(2).len(), 3);
        assert_eq!(effects[2].channel(3).len(), 3);
        assert_eq!(effects[2].base(), &ClipEffect::Outline {
            color_argb: u32::MAX, thickness: 1., opacity: 30., x: -12., y: 5., outline_only: false,
        });

        let (audio, video) = encode_for_clip(&effects, "image", 20, 10, &[5], 30).unwrap();
        assert!(audio.is_empty());
        assert_eq!(video[0]["X"]["Values"], json!([{"Value":-10.0},{"Value":0.0},{"Value":10.0}]));
        assert_eq!(video[0]["Blur"]["Values"][0]["Value"], 8.);
        assert_eq!(video[0]["IsEnabled"], false);
        assert_eq!(video[0]["Remark"], "shadow");
        assert_eq!(video[1]["Threshold"]["Values"][0]["Value"], 75.);
        assert_eq!(video[2]["StrokeThickness"]["Values"][1]["Value"], 3.);
        assert_eq!(video[2]["Opacity"]["Values"][1]["Value"], 60.);
        assert_eq!(video[2]["X"]["Values"][1]["Value"], 0.);
        assert_eq!(video[2]["Y"]["Values"][1]["Value"], 0.);
        assert_eq!(video[3]["MosaicParameter"]["Size"]["Values"][1]["Value"], 8.);
        assert_eq!(video[4]["Value"]["Values"][1]["Value"], 0.);
        assert_eq!(video[5]["Strength"]["Values"][1]["Value"], 50.);
        assert_eq!(video[6]["Tolerance"]["Values"][1]["Value"], 25.);
        assert_eq!(video[7]["SepiaIntensity"]["Values"][1]["Value"], 25.);
        assert_eq!(video[8]["Threshold"]["Values"][1]["Value"], 50.);
        assert_eq!(video[9]["Threshold"]["Values"][0]["Value"], 40.);
        assert_eq!(decode_for_clip(&json!({"VideoEffects":video}), ClipKind::Image,
            "image", 20, 10, 30, &[5]).unwrap(), effects);
        for invalid in [
            json!({"$type":SHADOW,"Opacity":animated([0.,50.,101.])}),
            json!({"$type":OUTLINE,"StrokeThickness":animated([0.,250.,501.])}),
        ] {
            assert!(decode_for_clip(&json!({"VideoEffects":[invalid]}), ClipKind::Image,
                "image", 20, 10, 30, &[5]).is_err());
        }

        let effects = [
            ClipEffect::Brightness { amount: 0.25 },
            ClipEffect::Saturation { amount: -0.5 },
            ClipEffect::Animated {
                effect: Box::new(ClipEffect::Brightness { amount: 0. }),
                channels: vec![vec![
                    svvm_core::animation::Keyframe { frame: 0, value: -0.5, interpolation: svvm_core::animation::InterpolationMode::Linear },
                    svvm_core::animation::Keyframe { frame: 1, value: 0.5, interpolation: svvm_core::animation::InterpolationMode::Linear },
                ]],
            },
        ];
        let (_, video) = encode(&effects, "image").unwrap();
        assert!(video.iter().all(|effect| effect["$type"] == COLOR_CORRECTION));
        assert_eq!(video[0]["Lightness"]["Values"][0]["Value"], 125.);
        assert_eq!(video[1]["Saturation"]["Values"][0]["Value"], 50.);
        assert_eq!(video[2]["Lightness"]["Values"][0]["Value"], 50.);
        assert_eq!(video[2]["Lightness"]["Values"][1]["Value"], 150.);
        let round_trip = decode(&json!({"VideoEffects":video}), ClipKind::Image, "image").unwrap();
        let (_, encoded) = encode(&round_trip, "image").unwrap();
        assert_eq!(encoded, video);
    }

    #[test]
    fn animated_effect_channel_preserves_bezier_curve() {
        use crate::document::ClipEffect;
        use svvm_core::animation::{InterpolationMode, Keyframe};

        let effect = ClipEffect::Animated {
            effect: Box::new(ClipEffect::Exposure { percent: 0. }),
            channels: vec![vec![
                Keyframe { frame: 10, value: -20., interpolation: InterpolationMode::Bezier([0.2, 0.1, 0.8, 0.9]) },
                Keyframe { frame: 20, value: 20., interpolation: InterpolationMode::Linear },
            ]],
        };
        let (_, video) = encode_for_clip(std::slice::from_ref(&effect), "image", 10, 10, &[], 30).unwrap();
        assert_eq!(video[0]["Value"]["AnimationType"], "Linear_Bezier");
        let decoded = decode_for_clip(&json!({"VideoEffects":video}), ClipKind::Image,
            "image", 10, 10, 30, &[]).unwrap();
        for frame in 10..=20 {
            assert_eq!(svvm_core::animation::sample_keys(decoded[0].channel(0), frame),
                svvm_core::animation::sample_keys(effect.channel(0), frame));
        }
    }

    #[test]
    fn native_effect_bezier_channels_round_trip_samples_and_errors() {
        use svvm_core::animation::sample_keys;

        let native = |mode| json!({
            "$type": PAN,
            "Pan": {
                "AnimationType": mode,
                "Span": 0,
                "Values": [{"Value": -100}, {"Value": 20}, {"Value": 80}],
                "Bezier": {
                    "IsQuadratic": false,
                    "Points": [
                        {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.12,"Y":0.08}},
                        {"Point":{"X":0.35,"Y":0.7},"ControlPoint1":{"X":-0.08,"Y":-0.12},"ControlPoint2":{"X":0.1,"Y":0.05}},
                        {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.2,"Y":-0.1},"ControlPoint2":{"X":0.3,"Y":0.3}}
                    ]
                }
            }
        });
        let markers = [3];
        for mode in [json!("Interpolation_Bezier"), json!(100001)] {
            let source = json!({"AudioEffects":[native(mode)], "VideoEffects":[]});
            let effects = decode_for_clip(&source, ClipKind::Audio, "audio", 20, 12, 30, &markers).unwrap();
            let effects = [effects[0].clone().with_options(false, "bezier sample".into())];
            assert!(effects[0].is_audio());
            assert_eq!(sample_keys(effects[0].channel(0), 20), -1.);
            assert_eq!(sample_keys(effects[0].channel(0), 32), 0.8);
            let (audio, video) = encode_for_clip(&effects, "audio", 20, 12, &markers, 30).unwrap();
            assert!(video.is_empty());
            assert_eq!(audio[0]["Pan"]["AnimationType"], "Interpolation_Bezier");
            assert_eq!(audio[0]["Pan"]["Values"].as_array().unwrap().len(), markers.len() + 2);
            assert_eq!(audio[0]["IsEnabled"], false);
            assert_eq!(audio[0]["Remark"], "bezier sample");
            let restored = decode_for_clip(&json!({"AudioEffects":audio}), ClipKind::Audio,
                "audio", 20, 12, 30, &markers).unwrap();
            assert!(!restored[0].enabled());
            assert_eq!(restored[0].remark(), "bezier sample");
            for frame in 20..=32 {
                let before = sample_keys(effects[0].channel(0), frame);
                let after = sample_keys(restored[0].channel(0), frame);
                assert!((before - after).abs() < 0.0001, "frame {frame}: {before} != {after}");
            }
        }

        for bad in [
            json!({"AnimationType":"Interpolation_Bezier","Values":[{"Value":0},{"Value":10}],
                "Bezier":{"IsQuadratic":false,"Points":[]}}),
            json!({"AnimationType":100002,"Values":[{"Value":0},{"Value":10}]}),
        ] {
            let source = json!({"VideoEffects":[{"$type":EXPOSURE,"Value":bad}]});
            assert!(decode_for_clip(&source, ClipKind::Image, "image", 0, 10, 30, &[]).is_err());
        }

        for bad in [
            json!({"$type":CROP,"Left":{"AnimationType":"Interpolation_Bezier","Values":[{"Value":0},{"Value":1}],"Bezier":{}}}),
            json!({"$type":SKEW,"CenterPoint":6}),
            json!({"$type":SKEW,"CenterPoint":"Future"}),
            json!({"$type":SKEW,"CenterPoint":1.5}),
        ] {
            assert!(decode_for_clip(&json!({"VideoEffects":[bad]}), ClipKind::Image,
                "image", 0, 10, 30, &[]).is_err());
        }
    }

    #[test]
    fn native_quadratic_and_multipoint_bezier_effects_round_trip() {
        let point = |x, y, first: [f32; 2], second: [f32; 2]| json!({
            "Point":{"X":x,"Y":y},
            "ControlPoint1":{"X":first[0],"Y":first[1]},
            "ControlPoint2":{"X":second[0],"Y":second[1]}
        });
        let start = point(0., 0., [-0.3, -0.3], [0.3, 0.3]);
        let middle = point(0.5, 0.75, [-0.2, -0.25], [0.2, 0.1]);
        let end = point(1., 1., [-0.3, -0.3], [0.3, 0.3]);

        let quadratic = json!({
            "AnimationType":"Linear_Bezier",
            "Values":[{"Value":0},{"Value":100}],
            "Bezier":{"IsQuadratic":true,"Points":[start.clone(),middle.clone(),end.clone()]}
        });
        let source = json!({"VideoEffects":[{"$type":OPACITY,"Opacity":quadratic}]});
        let decoded = decode_for_clip(&source, ClipKind::Image, "image", 0, 20, 30, &[]).unwrap();
        let (_, encoded) = encode_for_clip(&decoded, "image", 0, 20, &[], 30).unwrap();
        assert_eq!(decode_for_clip(&json!({"VideoEffects":encoded}),
            ClipKind::Image, "image", 0, 20, 30, &[]).unwrap(), decoded);

        let multipoint = json!({
            "AnimationType":"Linear_Bezier",
            "Values":[{"Value":0},{"Value":50},{"Value":100}],
            "Bezier":{"IsQuadratic":false,"Points":[start.clone(),middle.clone(),end.clone()]}
        });
        let source = json!({"VideoEffects":[{"$type":OPACITY,"Opacity":multipoint}]});
        let decoded = decode_for_clip(&source, ClipKind::Image, "image", 0, 20, 30, &[10]).unwrap();
        let keys = decoded[0].channel(0);
        assert_eq!(keys.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 0.), (10, 75.), (20, 100.)]);
        let (_, encoded) = encode_for_clip(&decoded, "image", 0, 20, &[10], 30).unwrap();
        assert_eq!(decode_for_clip(&json!({"VideoEffects":encoded}),
            ClipKind::Image, "image", 0, 20, 30, &[10]).unwrap(), decoded);

        let invalid = json!({"VideoEffects":[{"$type":OPACITY,"Opacity":{
            "AnimationType":"Linear_Bezier","Values":[{"Value":0},{"Value":50},{"Value":100}],
            "Bezier":{"IsQuadratic":false,"Points":[
                start,point(0.6,0.9,[-0.2,-0.1],[0.2,0.1]),point(0.4,0.8,[-0.2,-0.1],[0.2,0.1]),end
            ]}
        }}]});
        assert!(decode_for_clip(&invalid, ClipKind::Image, "image", 0, 20, 30, &[10]).is_err());
    }

    #[test]
    fn skew_round_trips_animated_channels_and_every_pivot() {
        use svvm_core::animation::{InterpolationMode, Keyframe};

        let keys = |a, b| vec![
            Keyframe { frame: 0, value: a, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 10, value: b, interpolation: InterpolationMode::Linear },
        ];
        for (index, center) in SkewCenter::ALL.into_iter().enumerate() {
            for center_point in [json!(index), json!(center.name())] {
                let source = json!({"VideoEffects":[{
                    "$type":SKEW,
                    "AngleX":{"AnimationType":"直線移動","Values":[{"Value":-20},{"Value":30}]},
                    "AngleY":{"AnimationType":"直線移動","Values":[{"Value":40},{"Value":-50}]},
                    "CenterPoint":center_point,
                    "CenterX":{"AnimationType":"直線移動","Values":[{"Value":-100},{"Value":200}]},
                    "CenterY":{"AnimationType":"直線移動","Values":[{"Value":300},{"Value":-400}]}
                }]});
                let decoded = decode_for_clip(&source, ClipKind::Image, "image", 0, 10, 30, &[]).unwrap();
                assert_eq!(decoded[0].base(), &ClipEffect::Skew {
                    angle_x: -20., angle_y: 40., center, center_x: -100., center_y: 300.,
                });
                assert_eq!(decoded[0].channel(0), keys(-20., 30.));
                assert_eq!(decoded[0].channel(1), keys(40., -50.));
                assert_eq!(decoded[0].channel(2), keys(-100., 200.));
                assert_eq!(decoded[0].channel(3), keys(300., -400.));
                let (_, encoded) = encode_for_clip(&decoded, "image", 0, 10, &[], 30).unwrap();
                assert_eq!(encoded[0]["CenterPoint"], index);
                assert_eq!(decode_for_clip(&json!({"VideoEffects":encoded}),
                    ClipKind::Image, "image", 0, 10, 30, &[]).unwrap(), decoded);
            }
        }
    }

    #[test]
    fn crop_encode_decode_preserves_order_and_values() {
        let effects = [
            ClipEffect::Margin { top: 11., bottom: 12., left: 13., right: 14. },
            ClipEffect::Skew { angle_x: -12.5, angle_y: 23., center: SkewCenter::Center,
                center_x: 0., center_y: 0. },
            ClipEffect::Crop { left: 12., right: 3., top: 7., bottom: 4., center: false },
            ClipEffect::Gamma { gamma: 1.2, red: 1., green: 1., blue: 1. },
        ];
        let (audio, video) = encode(&effects, "image").unwrap();
        assert_eq!(decode(&json!({"VideoEffects":video,"AudioEffects":audio}), ClipKind::Image, "image").unwrap(), effects);
    }
}
