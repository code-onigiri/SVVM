#[cfg(test)]
use crate::voice::TuningFields as _;
use crate::document::{Clip, ClipKind, LayerItem, Project, ShapeKind, StarRoundTarget};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io::{self, Write}, path::Path, sync::atomic::{AtomicU64, Ordering}};

pub(crate) fn contains_typed_object(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.contains_key("$type") || fields.values().any(contains_typed_object),
        Value::Array(values) => values.iter().any(contains_typed_object),
        _ => false,
    }
}

pub(crate) fn solid_brush(color: u32) -> Value {
    json!({
        "Type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushPlugin, YukkuriMovieMaker",
        "Parameter":{
            "$type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushParameter, YukkuriMovieMaker",
            "Color":format!("#{color:08X}")
        }
    })
}

fn text_style_id(style: &crate::document::TextStyle, label: &str) -> Result<u8, String> {
    let [normal, light] = crate::caption_layout::border_widths(style.font_size);
    use crate::document::TextShadow;
    Ok(match (style.shadow, style.outline_width, style.border_join) {
        (None, 0, _) => 0,
        (Some(TextShadow::Normal), 0, _) => 1,
        (Some(TextShadow::Light), 0, _) => 2,
        (None, width, crate::document::TextBorderJoin::Round) if width == normal => 3,
        (None, width, crate::document::TextBorderJoin::Round) if width == light => 4,
        (None, width, crate::document::TextBorderJoin::MiterOrBevel) if width == normal => 5,
        (None, width, crate::document::TextBorderJoin::MiterOrBevel) if width == light => 6,
        _ => return Err(format!("{label}: at {} px, YMMP supports outline widths of 0, {light} or {normal} px", style.font_size)),
    })
}

fn write_timer(value: &mut Value, clip: &Clip, label: &str) -> Result<(), String> {
    let timer = clip.timer.ok_or_else(|| format!("{label}: missing timer"))?;
    if !timer.valid() {
        return Err(format!("{label}: invalid timer parameters"));
    }
    let style = clip.text_style.as_ref().ok_or_else(|| format!("{label}: missing timer text style"))?;
    let style_id = text_style_id(style, label)?;
    let base_point = if style.vertical {
        9 + (2 - match style.alignment {
            crate::document::TextAlign::Left => 0,
            crate::document::TextAlign::Center => 1,
            crate::document::TextAlign::Right => 2,
        }) * 3 + match style.vertical_alignment {
            crate::document::TextVerticalAlign::Top => 0,
            crate::document::TextVerticalAlign::Center => 1,
            crate::document::TextVerticalAlign::Bottom => 2,
        }
    } else {
        (match style.vertical_alignment {
            crate::document::TextVerticalAlign::Top => 0,
            crate::document::TextVerticalAlign::Center => 3,
            crate::document::TextVerticalAlign::Bottom => 6,
        }) + match style.alignment {
            crate::document::TextAlign::Left => 0,
            crate::document::TextAlign::Center => 1,
            crate::document::TextAlign::Right => 2,
        }
    };
    value["ShapeType2"] = json!("YukkuriMovieMaker.Shape.TimerShapePlugin, YukkuriMovieMaker");
    value["ShapeParameter"] = json!({
        "$type":"YukkuriMovieMaker.Project.Items.TimerShapeParameter, YukkuriMovieMaker",
        "Format": timer.format as usize,
        "Direction": if timer.count_down { 1 } else { 0 },
        "InitialValue":{"Values":[{"Frame":0,"Value":timer.initial_value}]},
        "PlaybackRate":{"Values":[{"Frame":0,"Value":timer.playback_rate}]},
        "Font": style.font_family,
        "FontSize":{"Values":[{"Frame":0,"Value":style.font_size}]},
        "LetterSpacing2":{"Values":[{"Frame":0,"Value":style.letter_spacing}]},
        "BasePoint": base_point,
        "FontColor":format!("#{:02X}{:06X}", style.fill_alpha, style.fill),
        "Style":style_id,
        "StyleColor":format!("#FF{:06X}", style.outline),
        "Bold":style.bold,
        "Italic":style.italic
    });
    Ok(())
}

fn write_shape(value: &mut Value, shape: &crate::document::Shape, canvas_width: u32, canvas_height: u32) -> Result<(), String> {
    write_shape_with_source(value, shape, canvas_width, canvas_height, None)
}

fn write_shape_with_source(value: &mut Value, shape: &crate::document::Shape, canvas_width: u32, canvas_height: u32,
    source: Option<&str>) -> Result<(), String> {
    if shape.kind == ShapeKind::AudioSpectrum {
        if !shape.validate() { return Err("invalid audio spectrum shape settings".into()); }
        let spectrum_type = match shape.audio_spectrum_type {
            crate::document::AudioSpectrumType::Bar => "BarAudioSpectrumParameter",
            crate::document::AudioSpectrumType::Blocks => "BlocksAudioSpectrumParameter",
            crate::document::AudioSpectrumType::Bezier => "BezierAudioSpectrumParameter",
        };
        let layout = match shape.audio_spectrum_layout {
            crate::document::AudioSpectrumLayout::Linear => "Linear",
            crate::document::AudioSpectrumLayout::Circular => "Circular",
        };
        let direction = match shape.audio_spectrum_direction {
            crate::document::AudioSpectrumDirection::Upward => "Upward",
            crate::document::AudioSpectrumDirection::Downward => "Downward",
            crate::document::AudioSpectrumDirection::Both => "Both",
        };
        let data_type = match shape.audio_spectrum_data_type {
            crate::document::AudioSpectrumDataType::Spectrum => "Spectrum",
            crate::document::AudioSpectrumDataType::Waveform => "Waveform",
        };
        let channel = match shape.audio_spectrum_channel {
            crate::document::AudioSpectrumChannel::Both => "Both",
            crate::document::AudioSpectrumChannel::Left => "Left",
            crate::document::AudioSpectrumChannel::Right => "Right",
        };
        let mut spectrum = json!({
            "$type": format!("YukkuriMovieMaker.Shape.AudioSpectrum.{spectrum_type}, YukkuriMovieMaker"),
            "Layout": layout,
            "Direction": direction,
            "Color": format!("#{0:08X}", shape.color_argb),
            "Width":{"Values":[{"Frame":0,"Value":shape.width}]},
            "Height":{"Values":[{"Frame":0,"Value":shape.height}]},
            "Thickness":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_thickness}]},
        });
        spectrum["Blocks"] = json!({"Values":[{"Frame":0,"Value":shape.audio_spectrum_blocks}]});
        spectrum["BlockWidth"] = json!({"Values":[{"Frame":0,"Value":shape.audio_spectrum_block_width}]});
        spectrum["BlockHeight"] = json!({"Values":[{"Frame":0,"Value":shape.audio_spectrum_block_height}]});
        spectrum["IsEdgeBlockOnly"] = json!(shape.audio_spectrum_edge_only);
        spectrum["IsLineOnly"] = json!(shape.audio_spectrum_line_only);
        let mut parameter = json!({
            "$type":"YukkuriMovieMaker.Shape.AudioSpectrumShapeParameter, YukkuriMovieMaker",
            "AudioType":"File",
            "Volume":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_volume}]},
            "ContentOffset":format!("{}{}", if shape.audio_spectrum_content_offset < 0. { "-" } else { "" },
                crate::ymmp_time::format_ticks((f64::from(shape.audio_spectrum_content_offset.abs()) * 10_000_000.).round() as u64)),
            "WaveformDataType":data_type,
            "FrequencyResolution":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_frequency_resolution}]},
            "FrequencyRange":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_frequency_range}]},
            "FrequencyPosition":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_frequency_position}]},
            "Smooth":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_smooth}]},
            "Duration":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_duration}]},
            "WaveformResolution":{"Values":[{"Frame":0,"Value":shape.audio_spectrum_waveform_resolution}]},
            "Channel":channel,
            "IsAbsolute":shape.audio_spectrum_absolute,
            "SpectrumType":format!("YukkuriMovieMaker.Shape.AudioSpectrum.{spectrum_type}Plugin, YukkuriMovieMaker",
                spectrum_type = spectrum_type.trim_end_matches("Parameter")),
            "AudioSpectrumParameter":spectrum,
        });
        if let Some(source) = source {
            parameter["AudioSourceParameter"] = json!({
                "$type":"YukkuriMovieMaker.Project.Items.AudioSourceParameters.FileAudioSourceParameter, YukkuriMovieMaker",
                "FilePath":source
            });
        }
        value["ShapeType2"] = json!("YukkuriMovieMaker.Shape.AudioSpectrumShapePlugin, YukkuriMovieMaker");
        value["ShapeParameter"] = parameter;
        return Ok(());
    }
    if shape.kind == ShapeKind::ConcentrationLine {
        let defaults = crate::document::Shape::default();
        let unsupported = [
            (shape.height != shape.width, "height (concentration lines must be square)"),
            (shape.round != 0.0, "round"),
            (shape.star_inflation != defaults.star_inflation, "star_inflation"),
            (shape.star_round_target != defaults.star_round_target, "star_round_target"),
            (shape.arrow_length != defaults.arrow_length, "arrow_length"),
            (shape.arrow_thickness != defaults.arrow_thickness, "arrow_thickness"),
            (shape.arrow_bar_shape != defaults.arrow_bar_shape, "arrow_bar_shape"),
            (shape.show_cut_line, "show_cut_line"),
            (shape.line_thickness != defaults.line_thickness, "line_thickness"),
            (shape.line_style != defaults.line_style, "line_style"),
            (shape.stroke_thickness.is_some(), "stroke_thickness"),
            (shape.center_angle != defaults.center_angle, "center_angle"),
            (shape.center_angle_base != defaults.center_angle_base, "center_angle_base"),
            (shape.superformula_m != defaults.superformula_m, "superformula_m"),
            (shape.superformula_n != defaults.superformula_n, "superformula_n"),
        ];
        if let Some((true, field)) = unsupported.into_iter().find(|(present, _)| *present) {
            return Err(format!("unsupported concentration-line shape setting: {field}"));
        }
        value["ShapeType2"] = Value::String("YukkuriMovieMaker.Shape.ConcentrationLineShapePlugin, YukkuriMovieMaker".into());
        value["ShapeParameter"] = json!({
            "$type":"YukkuriMovieMaker.Project.Items.ConcentrationLineShapeParameter, YukkuriMovieMaker",
            "Size":{"Values":[{"Frame":0,"Value":shape.width}]},
            "Density":{"Values":[{"Frame":0,"Value":shape.concentration.density}]},
            "Thickness":{"Values":[{"Frame":0,"Value":shape.concentration.thickness}]},
            "Length":{"Values":[{"Frame":0,"Value":shape.concentration.length}]},
            "CenterWidth":{"Values":[{"Frame":0,"Value":shape.concentration.center_width}]},
            "Speed":{"Values":[{"Frame":0,"Value":shape.concentration.speed}]},
            "Stroke":format!("#{0:08X}", shape.color_argb)
        });
        return Ok(());
    }
    let (plugin, parameter) = match shape.kind {
        ShapeKind::Rectangle => ("QuadrilateralShapePlugin", "RectangleShapeParameter"),
        ShapeKind::Ellipse => ("CircleShapePlugin", "CircleShapeParameter"),
        ShapeKind::Triangle => ("TriangleShapePlugin", "TriangleShapeParameter"),
        ShapeKind::Pentagon => ("PentagonShapePlugin", "PentagonShapeParameter"),
        ShapeKind::Hexagon => ("HexagonShapePlugin", "HexagonShapeParameter"),
        ShapeKind::Star => ("StarShapePlugin", "StarShapeParameter"),
        ShapeKind::Background => ("BackgroundShapePlugin", "BackgroundShapeParameter"),
        ShapeKind::Arrow => ("ArrowShapePlugin", "ArrowShapeParameter"),
        ShapeKind::Wedge => ("WedgeShapePlugin", "WedgeShapeParameter"),
        ShapeKind::Line => ("LineShapePlugin", "LineShapeParameter"),
        ShapeKind::Fan => ("FanShapePlugin", "FanShapeParameter"),
        ShapeKind::Superformula => ("SuperformulaShapePlugin", "SuperformulaShapeParameter"),
        ShapeKind::ConcentrationLine | ShapeKind::AudioSpectrum => unreachable!(),
    };
    let namespace = if shape.kind == ShapeKind::Line { "YukkuriMovieMaker.Shape" } else { "YukkuriMovieMaker.Project.Items" };
    let mut parameter = json!({
        "$type": format!("{namespace}.{parameter}, YukkuriMovieMaker"),
        "StrokeThickness":{"Values":[{"Frame":0,"Value":shape.resolved_stroke(canvas_width, canvas_height)}]},
        "Brush":solid_brush(shape.color_argb)
    });
    if shape.kind != ShapeKind::Background {
        parameter["SizeMode"] = json!("WidthHeight");
        parameter["Width"] = json!({"Values":[{"Frame":0,"Value":shape.width}]});
        parameter["Height"] = json!({"Values":[{"Frame":0,"Value":shape.height}]});
    }
    if matches!(shape.kind, ShapeKind::Arrow | ShapeKind::Wedge) {
        parameter["Dent"] = json!({"Values":[{"Frame":0,"Value":shape.round}]});
    } else if !matches!(shape.kind, ShapeKind::Ellipse | ShapeKind::Background | ShapeKind::Fan) {
        parameter["Round"] = json!({"Values":[{"Frame":0,"Value":shape.round}]});
    }
    if matches!(shape.kind, ShapeKind::Wedge | ShapeKind::Fan) {
        parameter["IsShowCutLine"] = json!(shape.show_cut_line);
    }
    if shape.kind == ShapeKind::Fan {
        parameter["CenterAngle"] = json!({"Values":[{"Frame":0,"Value":shape.center_angle}]});
        parameter["CenterAngleBase"] = json!({"Values":[{"Frame":0,"Value":shape.center_angle_base}]});
    }
    if shape.kind == ShapeKind::Superformula {
        parameter["M"] = json!({"Values":[{"Frame":0,"Value":shape.superformula_m}]});
        parameter["N"] = json!({"Values":[{"Frame":0,"Value":shape.superformula_n}]});
    }
    if shape.kind == ShapeKind::Arrow {
        parameter["BarLength"] = json!({"Values":[{"Frame":0,"Value":shape.arrow_length}]});
        parameter["BarThickness"] = json!({"Values":[{"Frame":0,"Value":shape.arrow_thickness}]});
        parameter["BarShapeType"] = json!(match shape.arrow_bar_shape {
            crate::document::ArrowBarShape::Triangle => 0,
            crate::document::ArrowBarShape::Rectangle => 1,
            crate::document::ArrowBarShape::Arrow => 2,
        });
    }
    if shape.kind == ShapeKind::Line {
        let style = shape.line_style;
        parameter["Thickness"] = json!({"Values":[{"Frame":0,"Value":shape.line_thickness}]});
        parameter["DashStyle"] = json!(match style.dash_style {
            crate::document::LineDashStyle::Solid => 0,
            crate::document::LineDashStyle::Dash => 1,
            crate::document::LineDashStyle::Dot => 2,
            crate::document::LineDashStyle::DashDot => 3,
            crate::document::LineDashStyle::DashDotDot => 4,
            crate::document::LineDashStyle::Custom => 5,
        });
        parameter["DashPattern"] = json!(style.dash_pattern.to_string());
        parameter["DashOffset"] = json!({"Values":[{"Frame":0,"Value":style.dash_offset}]});
        parameter["LengthRate"] = json!({"Values":[{"Frame":0,"Value":style.length_rate}]});
        let cap = |cap| match cap {
            crate::document::LineCap::Flat => 0,
            crate::document::LineCap::Square => 1,
            crate::document::LineCap::Round => 2,
            crate::document::LineCap::Triangle => 3,
        };
        parameter["StartCap"] = json!(cap(style.start_cap));
        parameter["EndCap"] = json!(cap(style.end_cap));
        parameter["DashCap"] = json!(cap(style.dash_cap));
    }
    if shape.kind == ShapeKind::Star {
        parameter["InflationRatio"] = json!({"Values":[{"Frame":0,"Value":shape.star_inflation}]});
        parameter["CornerRoundTarget"] = json!(match shape.star_round_target {
            StarRoundTarget::Both => 0,
            StarRoundTarget::OuterOnly => 1,
            StarRoundTarget::InnerOnly => 2,
        });
    }
    value["ShapeType2"] = Value::String(format!("YukkuriMovieMaker.Shape.{plugin}, YukkuriMovieMaker"));
    value["ShapeParameter"] = parameter;
    Ok(())
}

fn write_line_path(
    value: &mut Value,
    path: Option<&crate::document::LinePath>,
    width: f32,
    clip: &Clip,
    markers: &[u64],
    fps: u32,
    label: &str,
) -> Result<(), String> {
    let legacy;
    let path = match path {
        Some(path) => path,
        None => {
            legacy = crate::document::LinePath::straight(width);
            &legacy
        }
    };
    if !path.validate() { return Err(format!("{label}: invalid line path")); }
    let parameter = &mut value["ShapeParameter"];
    parameter["LineType"] = json!(match path.kind {
        crate::document::LineKind::Straight => 0,
        crate::document::LineKind::QuadraticBezier => 1,
        crate::document::LineKind::CubicBezier => 2,
    });
    parameter["IsClosed"] = json!(path.closed);
    parameter["LineJoin"] = json!(match path.join {
        crate::document::LineJoin::Miter => 0,
        crate::document::LineJoin::Bevel => 1,
        crate::document::LineJoin::Round => 2,
        crate::document::LineJoin::MiterOrBevel => 3,
    });
    parameter["MiterLimit"] = crate::ymmp_animation::encode(
        &path.miter_keys, path.miter, clip.start_frame, clip.duration_frames, markers, fps, 100.0,
    ).map_err(|error| format!("{label} MiterLimit: {error}"))?
        .unwrap_or_else(|| json!({"Values":[{"Value":path.miter}]}));
    parameter["FillBrush"] = solid_brush(path.fill_argb);
    let cubic = path.kind == crate::document::LineKind::CubicBezier;
    let ty = if cubic { "YukkuriMovieMaker.Shape.CubicBezierLineShapePoint, YukkuriMovieMaker" }
        else { "YukkuriMovieMaker.Shape.LineShapePoint, YukkuriMovieMaker" };
    parameter["Points"] = Value::Array(path.points.iter().enumerate().map(|(index, point)| {
        let mut object = json!({"$type": ty});
        for (channel, name) in ["X", "Y", "Angle", "Length1", "Length2"].into_iter().enumerate() {
            if channel >= 2 && !cubic && point.channels[channel].is_empty()
                && point.values[channel] == if channel == 2 { 0. } else { 25. } { continue; }
            let fallback = point.channels[channel].first().map_or(point.values[channel], |key| key.value);
            object[name] = crate::ymmp_animation::encode(
                &point.channels[channel], point.values[channel], clip.start_frame,
                clip.duration_frames, markers, fps, fallback,
            ).map_err(|error| format!("{label} point {index} {name}: {error}"))?
                .unwrap_or_else(|| json!({"Values":[{"Value":fallback}]}));
        }
        Ok::<_, String>(object)
    }).collect::<Result<Vec<_>, _>>()?);
    Ok(())
}

static SAVE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
pub const PORTABLE_ROOT: &str = r"C:\__SVVM_PROJECT_MEDIA__\";

const TEXT_ITEM: &str = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
const TIMER_ITEM: &str = "YukkuriMovieMaker.Project.Items.ShapeItem, YukkuriMovieMaker";
const IMAGE_ITEM: &str = "YukkuriMovieMaker.Project.Items.ImageItem, YukkuriMovieMaker";
const SHAPE_ITEM: &str = "YukkuriMovieMaker.Project.Items.ShapeItem, YukkuriMovieMaker";
const VIDEO_ITEM: &str = "YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker";
const AUDIO_ITEM: &str = "YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker";
const SCENE_ITEM: &str = "YukkuriMovieMaker.Project.Items.SceneItem, YukkuriMovieMaker";
const TRANSITION_ITEM: &str = "YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker";
const FRAME_BUFFER_ITEM: &str = "YukkuriMovieMaker.Project.Items.FrameBufferItem, YukkuriMovieMaker";
const GROUP_ITEM: &str = "YukkuriMovieMaker.Project.Items.GroupItem, YukkuriMovieMaker";
const EFFECT_ITEM: &str = "YukkuriMovieMaker.Project.Items.EffectItem, YukkuriMovieMaker";
const TACHIE_ITEM: &str = "YukkuriMovieMaker.Project.Items.TachieItem, YukkuriMovieMaker";
const TACHIE_FACE_ITEM: &str = "YukkuriMovieMaker.Project.Items.TachieFaceItem, YukkuriMovieMaker";
mod voice;
mod character_defaults;


// Work on the export snapshot only. A bundle carries synthesized audio, not editable voice settings.
pub(crate) fn write_bundle(mut project: Project, output: &Path) -> Result<(), String> {
    project.validate()?;
    if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ymmp")) || output.exists() {
        return Err("新しい .ymmp ファイルを指定してください。".into());
    }
    let folder = output.with_extension("media");
    fs::create_dir(&folder).map_err(|e| format!("{}: 素材フォルダーを新規作成できません: {e}", folder.display()))?;
    let mut media = BTreeMap::new();
    let result = (|| {
        let mut scenes = std::mem::take(&mut project.additional_scenes);
        for scene in std::iter::once(&mut project).chain(&mut scenes) {
            // Resolve speech visibility and expression priority before removing VoiceItems.
            if scene.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.voice.is_some())
                && let std::borrow::Cow::Owned(mut resolved) = crate::portrait_timeline::resolve(scene)?
            {
                for clip in resolved.tracks.iter_mut().filter(|track| track.visible).flat_map(|track| &mut track.clips) {
                    clip.portrait = None;
                }
                scene.tracks = resolved.tracks;
            }
            scene.characters = None;
            scene.voice_characters.clear();
            scene.pronunciation.clear();
            let mut bundle = |source: &mut String, shader: bool| -> Result<Option<(u64,u64)>, String> {
                let path = Path::new(source).canonicalize().map_err(|e| format!("{source}: {e}"))?;
                let number = media.len() + 1;
                let (file, dimensions) = match media.entry(path) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let path = entry.key();
                        let dimensions = if shader {
                            if !path.is_file() || !path.extension().is_some_and(|e|e.eq_ignore_ascii_case("hlsl")) {
                                return Err(format!("{source}: expected an HLSL source file"));
                            }
                            None
                        } else if crate::ymmp::is_mesh_path(path) || crate::ymmp::valid_shape_source("EnvironmentMapPath",path) || path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("svg")) {
                            None
                        } else { crate::probe_import_media(path).map_err(|e| format!("{source}: {e}"))?.2 };
                        let ext = path.extension().and_then(|e| e.to_str())
                            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
                            .ok_or_else(|| format!("{source}: 素材の拡張子を確認してください。"))?;
                        let dest = folder.join(format!("{number:04}.{ext}"));
                        let file = dest.to_str().ok_or("素材の保存先は UTF-8 で指定してください。")?.to_owned();
                        let mut input = fs::File::open(path).map_err(|e| format!("{source}: {e}"))?;
                        let mut output = fs::File::create_new(&dest).map_err(|e| format!("{file}: {e}"))?;
                        let saved = entry.insert((file, dimensions));
                        io::copy(&mut input, &mut output).and_then(|_| output.sync_all()).map_err(|e| format!("{source}: {e}"))?;
                        saved
                    }
                };
                source.clone_from(file);
                Ok(*dimensions)
            };
            for clip in scene.tracks.iter_mut().flat_map(|t| &mut t.clips) {
                if let Some(metadata) = &mut clip.ymmp_opaque {
                    for sources in metadata.shape.iter_mut().map(|s|&mut s.sources)
                        .chain(metadata.effects.iter_mut().map(|e|&mut e.sources)) {
                        for source in sources.values_mut() { bundle(source, false)?; }
                    }
                }
                for effect in clip.all_effects_mut() {
                    if let crate::document::ClipEffect::Standard(data) = effect.base_mut()
                        && data.entry.spec.file && !data.text.is_empty() {
                        if data.entry.spec.id == "Lut3DEffect" {
                            return Err("3D LUT は YMMP に書き出せません。".into());
                        }
                        bundle(&mut data.text, data.entry.spec.id == "HlslPixelShaderFileEffect")?;
                    }
                }
                let Some(source) = &mut clip.source else {
                    if clip.voice.is_some() { return Err(format!("音声がありません。再生成してください: {}", clip.name)); }
                    continue;
                };
                if crate::svg_shape::is_source(source) {
                    if let Some(path) = crate::svg_shape::file_source(source) {
                        let mut bundled = path.to_owned();
                        bundle(&mut bundled, false)?;
                        *source = format!("svg-file:{bundled}");
                    }
                    clip.voice = None;
                    clip.recorded = false;
                    clip.voice_face = None;
                    continue;
                }
                let dimensions = bundle(source, false)?;
                apply_fit_image_size(clip, dimensions, scene.width, scene.height)
                    .map_err(|e| format!("clip {}: {e}", clip.id))?;
                clip.voice = None;
                clip.recorded = false;
                clip.voice_face = None;
            }
        }
        project.additional_scenes = scenes;
        write(&project, output)
    })();
    if result.is_err() {
        for (path, _) in media.values() { let _ = fs::remove_file(path); }
        let _ = fs::remove_dir(folder);
    }
    result
}

fn normalize_fit_images(project: &mut Project) -> Result<(), String> {
    let (canvas_width, canvas_height) = (project.width, project.height);
    let mut sizes = std::collections::HashMap::new();
    for clip in project.tracks.iter_mut().flat_map(|track| &mut track.clips) {
        if !matches!(clip.kind, ClipKind::Image) || clip.native_image_size || clip.shape.is_some() || clip.transition.is_some() || clip.layer_item.is_some()
            || clip.ymmp_opaque.as_ref().is_some_and(|metadata| metadata.shape.is_some())
            || clip.source.as_deref().is_some_and(crate::svg_shape::is_source) {
            continue;
        }
        let source = clip.source.as_deref().ok_or_else(|| format!("clip {}: missing media path", clip.id))?;
        // Mouth animation reuses the same two or four files across many short clips.
        let dimensions = if let Some(&size) = sizes.get(source) {
            size
        } else {
            let path = Path::new(source).canonicalize()
                .map_err(|e| format!("clip {}: media path is missing or ambiguous: {e}", clip.id))?;
            let (_, _, size) = crate::probe_import_media(&path).map_err(|e| format!("{source}: {e}"))?;
            sizes.insert(source.to_owned(), size);
            size
        };
        apply_fit_image_size(clip, dimensions, canvas_width, canvas_height)
            .map_err(|e| format!("clip {}: {e}", clip.id))?;
    }
    Ok(())
}

fn apply_fit_image_size(
    clip: &mut Clip,
    dimensions: Option<(u64, u64)>,
    canvas_width: u32,
    canvas_height: u32,
) -> Result<(), String> {
    if !matches!(clip.kind, ClipKind::Image) || clip.native_image_size || clip.shape.is_some() || clip.transition.is_some()
        || clip.ymmp_opaque.as_ref().is_some_and(|metadata| metadata.shape.is_some())
    {
        return Ok(());
    }
    let (width, height) = dimensions.filter(|(width, height)| *width > 0 && *height > 0)
        .ok_or_else(|| format!("clip {}: image dimensions are unavailable", clip.id))?;
    let fit = (f64::from(canvas_width) / width as f64).min(f64::from(canvas_height) / height as f64);
    if !fit.is_finite() || fit <= 0.0 {
        return Err(format!("clip {}: invalid image fit scale", clip.id));
    }
    let scale = f64::from(clip.scale) * fit;
    if !scale.is_finite() || scale > 100_000.0 {
        return Err(format!("clip {}: fitted image scale exceeds 100000", clip.id));
    }
    for key in &clip.scale_keyframes {
        let value = f64::from(key.value) * fit;
        if !value.is_finite() || value > 100_000.0 {
            return Err(format!("clip {}: fitted image scale keyframe exceeds 100000", clip.id));
        }
    }
    clip.scale = scale as f32;
    for key in &mut clip.scale_keyframes {
        key.value = (f64::from(key.value) * fit) as f32;
    }
    clip.native_image_size = true;
    Ok(())
}

pub fn write(project: &Project, output: &Path) -> Result<(), String> {
    if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ymmp")) {
        return Err("choose a new .ymmp output file".into());
    }
    project.validate()?;
    let mut normalized;
    let project = if project.tracks.iter().flat_map(|track| &track.clips)
        .chain(project.additional_scenes.iter().flat_map(|scene| scene.tracks.iter().flat_map(|track| &track.clips)))
        .any(|clip| matches!(clip.kind, ClipKind::Image) && !clip.native_image_size && clip.shape.is_none() && clip.transition.is_none() && clip.layer_item.is_none()
            && clip.ymmp_opaque.as_ref().is_none_or(|metadata| metadata.shape.is_none())
            && !clip.source.as_deref().is_some_and(crate::svg_shape::is_source))
    {
        normalized = project.clone();
        normalize_fit_images(&mut normalized)?;
        for scene in &mut normalized.additional_scenes {
            normalize_fit_images(scene)?;
        }
        &normalized
    } else {
        project
    };

    if project.selected_timeline_index >= project.additional_scenes.len() + 1 {
        return Err("SelectedTimelineIndex is outside the project timeline range".into());
    }
    let characters = voice::characters(project, output)?;
    if project.tool_states.as_ref().is_some_and(contains_typed_object) {
        return Err("ToolStates contains typed objects and cannot be safely passed through".into());
    }
    if let Some(states) = &project.tool_states {
        for state in states.as_object().into_iter().flat_map(|states| states.values()) {
            if let Some(saved_state) = state.get("SavedState").and_then(Value::as_str) {
                if serde_json::from_str::<Value>(saved_state).is_ok_and(|value| contains_typed_object(&value)) {
                    return Err("ToolStates contains typed SavedState objects and cannot be safely passed through".into());
                }
            }
        }
    }
    let timelines = std::iter::once(project).chain(&project.additional_scenes).enumerate()
        .map(|(index, scene)| timeline(scene, output, index))
        .collect::<Result<Vec<_>, _>>()?;
    // YMM4 relocates missing absolute media from the saved project's directory to
    // the opened project's directory. Store assets under the same portable root.
    let mut root = json!({
        "FilePath": format!("{PORTABLE_ROOT}project.ymmp"),
        "SelectedTimelineIndex": project.selected_timeline_index,
        "Timelines": timelines
    });
    let object = root.as_object_mut().unwrap();
    if let Some(value) = &project.layout_xml { object.insert("LayoutXml".into(), json!(value)); }
    if let Some(value) = &project.tool_states { object.insert("ToolStates".into(), value.clone()); }
    if let Some(value) = characters { object.insert("Characters".into(), value); }
    if !project.pronunciation.is_empty() {
        // Terms are data, never JSON property names such as Json.NET's "$type".
        object.insert("SVVMPronunciation".into(), Value::Array(project.pronunciation.iter()
            .map(|(term, reading)| json!([term, reading])).collect()));
    }
    if !project.collapsed_groups.is_empty() { object.insert("CollapsedGroups".into(), json!(project.collapsed_groups)); }
    let bytes = serde_json::to_vec_pretty(&root).map_err(|e| format!("Could not serialize YMMP: {e}"))?;
    atomic_new(output, &bytes)
}

fn timeline(project: &Project, output: &Path, scene_index: usize) -> Result<Value, String> {
    if project.camera.is_some() {
        return Err(format!("{}: SVVM camera settings cannot be represented in YMMP", project.title));
    }
    if let Some(track) = project.tracks.iter().find(|track| !crate::document::TrackAudio::is_default(&track.audio)) {
        return Err(format!("{}: SVVM mixer effects cannot be represented in YMMP", track.name));
    }
    let tracks = crate::document::persisted_tracks(&project.tracks);
    if tracks.len() > 1000 {
        return Err(format!("{}: YMMP supports at most 1000 tracks", project.title));
    }
    if project.frame_rate_num % project.frame_rate_den != 0 {
        return Err(format!("{}: fractional frame rate is unsupported", project.title));
    }
    let fps = project.frame_rate_num / project.frame_rate_den;
    if fps == 0 || fps > 240 || project.width > 16_384 || project.height > 16_384 {
        return Err(format!("{}: video dimensions or frame rate exceed YMM4 supported ranges", project.title));
    }
    if project.scale != 100.0 || project.position_x != 0.0 || project.position_y != 0.0
        || project.rotation != 0.0 || project.opacity != 100.0 {
        return Err(format!("{}: project transforms cannot be represented", project.title));
    }
    let mut group_ids = BTreeMap::new();
    for clip in project.tracks.iter().flat_map(|track| &track.clips) {
        if let Some(group_id) = clip.group_id {
            if !group_ids.contains_key(&group_id) {
                let id = i32::try_from(group_ids.len() + 1)
                    .map_err(|_| format!("{}: too many groups for YMMP", project.title))?;
                group_ids.insert(group_id, id);
            }
        }
    }
    let mut items = Vec::new();
    let mut layer_settings = Vec::with_capacity(tracks.len());
    for (layer, track) in tracks.iter().enumerate() {
        if track.muted {
            return Err(format!("{}: muted tracks cannot be represented", track.name));
        }
        layer_settings.push(json!({
            "Layer": layer,
            "Label": track.name,
            "Color": format!("#{:08X}", track.color_argb),
            "IsHidden": !track.visible,
            "Volume": track.volume
        }));
        for clip in &track.clips {
            let group_id = clip.group_id.map(|id| group_ids[&id]);
            let profile = clip.voice.as_ref().and_then(|line| project.voice_characters.get(&line.character));
            let mut value = item_with_voice_profile(layer, clip, output, fps, project.width, project.height, group_id, profile)?;
            // SVVM-to-SVVM metadata. YMM4 ignores ItemColor and uses its local palette.
            if let Some(color) = clip.item_color {
                value["ItemColor"] = json!(format!("#{color:08X}"));
            }
            items.push(value);
        }
    }
    merge_voice_captions(&mut items, &layer_settings);
    let current = i32::try_from(project.current_frame).map_err(|_| "CurrentFrame exceeds YMM4's frame range")?;
    let mut timeline = json!({"ID":timeline_id(scene_index),"Name":project.title,"CurrentFrame":current,"VideoInfo":{
        "Width":project.width,"Height":project.height,"FPS":fps,
        "Hz":project.audio_sample_rate,
        "BackgroundColor":format!("#{:08X}", project.background_argb)
    },"LayerSettings":{"Items":layer_settings},"Items":items});
    if let Some(grid) = project.grid { timeline["VerticalLine"] = grid.encode(); }
    Ok(timeline)
}

fn merge_voice_captions(items: &mut Vec<Value>, layers: &[Value]) {
    let mut pairs = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        let Some(group) = item["Group"].as_i64() else { continue };
        let slot = match item["$type"].as_str() {
            Some(voice::ITEM_TYPE) => 0,
            Some(TEXT_ITEM) => 1,
            _ => continue,
        };
        let (pair, ambiguous) = pairs.entry(group).or_insert(([None; 2], false));
        *ambiguous |= pair[slot].replace(index).is_some();
    }
    for pair in pairs.into_values() {
        let ([Some(audio), Some(text)], false) = pair else { continue };
        let voice = &items[audio];
        let caption = &items[text];
        let a = voice["Layer"].as_u64().unwrap() as usize;
        let b = caption["Layer"].as_u64().unwrap() as usize;
        // A VoiceItem shares its layer, timing, markers, lock, and notes with its caption.
        if a.abs_diff(b) != 1 || layers[a]["IsHidden"] != layers[b]["IsHidden"]
            || caption["Text"].as_str().is_none_or(|text| text.trim().is_empty())
            || (voice["IsHidden"] == true && caption["IsHidden"] != true)
            || ["Frame", "Length", "IsLocked", "Remark", "ItemColor", "KeyFrames"]
                .iter().any(|&key| voice[key] != caption[key])
        {
            continue;
        }
        let hidden_caption = caption["IsHidden"] == true && voice["IsHidden"] != true;
        let Value::Object(mut fields) = items[text].take() else { unreachable!() };
        let item = &mut items[audio];
        // YMM4 displays Serif, but synthesizes Hatsuon. Keep the original audio label for SVVM.
        if item["Serif"] != fields["Text"] {
            let original = std::mem::replace(&mut item["Serif"], fields.remove("Text").unwrap());
            item["SVVM"]["OriginalSerif"] = original;
        }
        item["JimakuVisibility"] = json!(if hidden_caption { 2 } else { 3 });
        item["SVVMCaptionLayer"] = json!(b);
        for (key, value) in fields {
            match key.as_str() {
                "$type" | "Text" | "Layer" | "Frame" | "Length" | "Group" | "IsHidden" | "IsLocked"
                | "Remark" | "ItemColor" | "KeyFrames" => continue,
                "X" | "Y" | "Z" | "Zoom" | "Opacity" | "Rotation" | "FadeIn" | "FadeOut" | "Blend"
                | "IsInverted" | "IsAlwaysOnTop" | "IsClippingWithObjectAbove" | "IsZOrderEnabled"
                | "VideoEffects" => item[format!("Jimaku{key}")] = value,
                _ => item[key] = value,
            }
        }
    }
    items.retain(|item| !item.is_null());
}

fn portable_effects<'a>(source: &'a [crate::document::ClipEffect], output: &Path, label: &str)
    -> Result<std::borrow::Cow<'a, [crate::document::ClipEffect]>, String>
{
    let mut effects = std::borrow::Cow::Borrowed(source);
    for (index, effect) in source.iter().enumerate() {
        if let crate::document::ClipEffect::Standard(data) = effect.base()
            && data.entry.spec.file && !data.text.is_empty() {
            let path = portable_path(&data.text, output, label)?;
            if let crate::document::ClipEffect::Standard(copy) = effects.to_mut()[index].base_mut() { copy.text = path; }
        }
    }
    Ok(effects)
}

fn encode_transition_effects(
    effects: &[crate::document::ClipEffect], label: &str, output: &Path,
    start: u64, duration: u64, markers: &[u64], fps: u32,
) -> Result<Vec<Value>, String> {
    if effects.iter().any(|effect| effect.is_audio() || !effect.supports_visual_kind(ClipKind::Image)) {
        return Err(format!("{label}: transition effects must be supported video effects"));
    }
    let effects = portable_effects(effects, output, label)?;
    let (audio, video) = crate::ymmp_effects::encode_for_clip(&effects, label, start, duration, markers, fps)?;
    if !audio.is_empty() {
        return Err(format!("{label}: transition effects must be video effects"));
    }
    Ok(video)
}

fn encode_transition(mode: svvm_core::animation::InterpolationMode) -> Option<(Value, u8)> {
    use svvm_core::animation::{Degree, FadeMode, InterpolationMode};
    let (easing, mode) = match mode {
        // YMM accepts this legacy transition easing by name; it has no direction.
        InterpolationMode::Acceleration => return Some((json!("Acceleration"), 3)),
        InterpolationMode::Linear => (1, FadeMode::InOut),
        InterpolationMode::SineIn => (2, FadeMode::In),
        InterpolationMode::SineOut => (2, FadeMode::Out),
        InterpolationMode::SineInOut => (2, FadeMode::InOut),
        InterpolationMode::SineOutIn => (2, FadeMode::OutIn),
        InterpolationMode::Power(Degree::Quad, mode) => (3, mode),
        InterpolationMode::Power(Degree::Cubic, mode) => (4, mode),
        InterpolationMode::Power(Degree::Quart, mode) => (5, mode),
        InterpolationMode::Power(Degree::Quint, mode) => (6, mode),
        InterpolationMode::Expo(mode) => (7, mode),
        InterpolationMode::Circ(mode) => (8, mode),
        InterpolationMode::Back(mode) => (9, mode),
        InterpolationMode::Elastic(mode) => (10, mode),
        InterpolationMode::Bounce(mode) => (11, mode),
        InterpolationMode::Jump(mode) => (12, mode),
        _ => return None,
    };
    Some((json!(easing), match mode {
        FadeMode::In => 1,
        FadeMode::Out => 2,
        FadeMode::InOut => 3,
        FadeMode::OutIn => 4,
    }))
}

fn timeline_id(index: usize) -> String {
    let index = index as u64;
    format!("00000000-{:04x}-4000-8000-{:012x}", index >> 48, index & 0xffff_ffff_ffff)
}

#[cfg(test)]
fn item(layer: usize, clip: &Clip, output: &Path, fps: u32, canvas_width: u32, canvas_height: u32, group_id: Option<i32>) -> Result<Value, String> {
    item_with_voice_profile(layer, clip, output, fps, canvas_width, canvas_height, group_id, None)
}

fn item_with_voice_profile(
    layer: usize, clip: &Clip, output: &Path, fps: u32, canvas_width: u32, canvas_height: u32,
    group_id: Option<i32>, voice_profile: Option<&crate::document::VoiceProfile>,
) -> Result<Value, String> {
    let label = format!("clip {}", clip.id);
    let opaque_shape = clip.ymmp_opaque.as_deref().and_then(|metadata| metadata.shape.as_deref());
    let opaque_effects = clip.ymmp_opaque.as_deref().map_or(&[][..], |metadata| metadata.effects.as_slice());
    let remap=|value:&mut Value,sources:&std::collections::BTreeMap<String,String>|{
        if sources.is_empty(){return Ok(())}
        crate::ymmp::map_textures(value,&mut |raw|{
            let Some(source)=sources.get(raw) else {return Ok(None)};
            let base=output.parent().unwrap_or(Path::new("."));
            if base.join(raw.replace('\\', "/")).canonicalize().ok().as_deref()==Some(Path::new(source)){return Ok(None)}
            portable_path(source,output,&label).map(Some)
        },0).map(drop)
    };
    let mut rewritten;
    let opaque_effects = if opaque_effects.iter().any(|e| !e.sources.is_empty()) {
        rewritten = opaque_effects.to_vec();
        for effect in &mut rewritten { remap(&mut effect.value,&effect.sources)?; }
        rewritten.as_slice()
    } else { opaque_effects };
    if let Some(opaque) = opaque_shape {
        if !matches!(clip.kind, ClipKind::Image) || clip.scene_ref.is_some() || clip.shape.is_some()
            || clip.transition.is_some() || clip.layer_item.is_some()
            || clip.source.as_deref().is_some_and(|file|
                crate::ymmp::shape_source_key(opaque).is_none_or(|key| !crate::ymmp::valid_shape_source(key, Path::new(file))))
            || clip.source_start_frame != 0 || clip.portrait.is_some()
        {
            return Err(format!("{label}: opaque YMMP shape metadata requires a source-less shape clip"));
        }
        if !crate::ymmp::iyahon_type_name(&opaque.shape_type2).is_some_and(|name| name.ends_with("ShapePlugin"))
            || !opaque.shape_parameter.is_object()
        {
            return Err(format!("{label}: invalid opaque YMMP shape metadata"));
        }
    }
    if opaque_effects.iter().any(|entry| !crate::ymmp::is_iyahon_effect(&entry.value)) {
        return Err(format!("{label}: invalid opaque YMMP effect metadata"));
    }
    if clip.voice.is_some() && !matches!(clip.kind, ClipKind::Audio) {
        return Err(format!("{label}: voice metadata requires an audio clip"));
    }
    if clip.voice_face.is_some() && clip.voice.is_none() {
        return Err(format!("{label}: voice-face settings require voice metadata"));
    }
    if clip.transition.is_some() && (!matches!(clip.kind, ClipKind::Image) || clip.scene_ref.is_some() || clip.shape.is_some() || clip.source.is_some()) {
        return Err(format!("{label}: transition clips must be source-less image items"));
    }
    if clip.transition.is_some() && !clip.effects.is_empty() {
        return Err(format!("{label}: normal effects are unsupported on transition clips"));
    }
    if clip.transition.is_none() && (!clip.transition_before_effects.is_empty() || !clip.transition_after_effects.is_empty()) {
        return Err(format!("{label}: transition effects require a transition clip"));
    }

    let (kind, type_name) = match (clip.kind, clip.scene_ref, clip.shape, clip.transition, clip.layer_item.as_ref()) {
        (ClipKind::Image, None, None, None, Some(LayerItem::FrameBuffer { .. })) => ("frame_buffer", FRAME_BUFFER_ITEM),
        (ClipKind::Image, None, None, None, Some(LayerItem::Group { .. })) => ("group", GROUP_ITEM),
        (ClipKind::Image, None, None, None, Some(LayerItem::Effect { .. })) => ("effect_item", EFFECT_ITEM),
        (ClipKind::Image, None, None, Some(_), None) => ("transition", TRANSITION_ITEM),
        (ClipKind::Video, Some(_), None, None, None) => ("scene", SCENE_ITEM),
        (ClipKind::Text, None, None, None, None) if clip.timer.is_some() => ("timer", TIMER_ITEM),
        (ClipKind::Text, None, None, None, None) => ("text", TEXT_ITEM),
        (ClipKind::Image, None, None, None, None) if opaque_shape.is_some() => ("shape", SHAPE_ITEM),
        (ClipKind::Image, None, Some(_), None, None) => ("shape", SHAPE_ITEM),
        (ClipKind::Image, None, None, None, None) if clip.source.as_deref().is_some_and(crate::svg_shape::is_source) => ("svg_shape", SHAPE_ITEM),
        (ClipKind::Image, None, None, None, None) if clip.portrait.as_ref().is_some_and(|portrait| portrait.role == crate::document::PortraitRole::Base) => ("tachie", TACHIE_ITEM),
        (ClipKind::Image, None, None, None, None) if clip.portrait.as_ref().is_some_and(|portrait| portrait.role == crate::document::PortraitRole::Expression) => ("tachie_face", TACHIE_FACE_ITEM),
        (ClipKind::Image, None, None, None, None) if clip.portrait.is_none() => ("image", IMAGE_ITEM),
        (ClipKind::Video, None, None, None, None) => ("video", VIDEO_ITEM),
        (ClipKind::Audio, None, None, None, None) if clip.voice.is_some() => ("voice", voice::ITEM_TYPE),
        (ClipKind::Audio, None, None, None, None) => ("audio", AUDIO_ITEM),
        _ => return Err(format!("{label}: clip and track types are incompatible")),
    };
    if clip.effects.iter().any(|effect| effect.is_audio())
        && !clip.supports_audio_effects()
    {
        return Err(format!("{label}: audio effects require an audio, video, scene, or group item"));
    }
    if clip.effects.iter().any(|effect| !effect.is_audio() && !effect.supports_visual_kind(clip.kind)) {
        return Err(format!("{label}: visual effects are unsupported for this item"));
    }
    if layer > 999 || clip.start_frame.saturating_add(clip.duration_frames) > i32::MAX as u64 {
        return Err(format!("{label}: layer or time range is too large for YMM4"));
    }
    if clip.audio_track_index > 100_000
        || clip.audio_track_index != 0 && !matches!(kind, "video" | "audio")
    {
        return Err(format!("{label}: audio track index requires a direct audio or video item and must be at most 100000"));
    }
    let mut value = json!({"$type":type_name,"Layer":layer,"Frame":clip.start_frame,"Length":clip.duration_frames});
    if matches!(kind, "video" | "audio" | "voice" | "scene") {
        if !clip.echo.validate() {
            return Err(format!("{label}: EchoInterval or EchoAttenuation is out of range"));
        }
        if kind != "voice" {
            value["EchoIsEnabled"] = json!(clip.echo.enabled);
            value["EchoInterval"] = json!(clip.echo.interval);
            value["EchoAttenuation"] = json!(clip.echo.attenuation);
        }
    }
    if clip.audio_track_index != 0 { value["AudioTrackIndex"] = json!(clip.audio_track_index); }
    let markers = crate::ymmp_animation::markers(clip);
    if !clip.supports_line() && (!clip.line_length_rate_keyframes.is_empty()
        || !clip.line_dash_offset_keyframes.is_empty() || !clip.line_thickness_keyframes.is_empty()) {
        return Err(format!("{label}: line animations require a line shape"));
    }
    match clip.layer_item.as_ref() {
        Some(LayerItem::FrameBuffer { clear_background, alpha, frame_out }) => {
            value["ClearBackground"] = json!(clear_background);
            value["IsAlphaEnabled"] = json!(alpha);
            value["IsFrameOutImageRenderingEnabled"] = json!(frame_out);
        }
        Some(LayerItem::Group { range, group_only, composite, audio_composite, center }) => {
            value["GroupRange"] = json!(range);
            value["IsGroupOnly"] = json!(group_only);
            value["IsComposite"] = json!(composite);
            value["IsAudioComposite"] = json!(audio_composite);
            value["CompositeCenter"] = json!(center);
        }
        Some(LayerItem::Effect { mask, invert, blur }) => {
            write_shape(&mut value, mask, canvas_width, canvas_height)?;
            if mask.kind == ShapeKind::Line {
                write_line_path(&mut value, clip.line_path.as_deref(), mask.width, clip, &markers, fps, &label)?;
            }
            value["InvertMask"] = json!(invert);
            if let Some(blur) = crate::ymmp_animation::encode(
                &clip.mask_blur_keyframes, *blur, clip.start_frame, clip.duration_frames, &markers, fps, 0.,
            ).map_err(|e| format!("{label} Blur: {e}"))? {
                value["Blur"] = blur;
            }
        }
        None => {}
    }
    if kind == "transition" {
        use crate::document::TransitionStyle;
        let (easing, mode) = encode_transition(clip.transition.unwrap())
            .ok_or_else(|| format!("{label}: unsupported transition interpolation"))?;
        let parameter = match clip.transition_style {
            TransitionStyle::Fade => {
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.FadeTransitionPlugin, YukkuriMovieMaker");
                json!({
                    "$type":"YukkuriMovieMaker.Transition.FadeTransitionParameter, YukkuriMovieMaker",
                    "EasingType":easing,
                    "EasingMode":mode
                })
            }
            TransitionStyle::ColorFade { color_argb, hold } => {
                if !hold.is_finite() || !(0.0..=100.0).contains(&hold) {
                    return Err(format!("{label}: transition Hold must be between 0 and 100"));
                }
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.ColorFadeTransitionPlugin, YukkuriMovieMaker");
                json!({
                    "$type":"YukkuriMovieMaker.Transition.ColorFadeTransitionParameter, YukkuriMovieMaker",
                    "Color":format!("#{color_argb:08X}"),
                    "Hold":hold,
                    "EasingType":easing,
                    "EasingMode":mode
                })
            }
            TransitionStyle::Flip { direction, fov, fit, shadow }
            | TransitionStyle::CubeRotation { direction, fov, fit, shadow } => {
                for (name, value, keys, max) in [
                    ("Fov", fov, &clip.transition_fov_keyframes, 179.9),
                    ("Fit", fit, &clip.transition_fit_keyframes, 100.),
                    ("Shadow", shadow, &clip.transition_shadow_keyframes, 100.),
                ] {
                    if !value.is_finite() || !(0.0..=max).contains(&value)
                        || keys.iter().any(|key| !key.value.is_finite() || !(0.0..=max).contains(&key.value))
                    {
                        return Err(format!("{label}: transition {name} must be between 0 and {max}"));
                    }
                }
                let flip = matches!(clip.transition_style, TransitionStyle::Flip { .. });
                let (plugin, parameter_type) = if flip {
                    ("FlipTransitionPlugin", "FlipTransitionParameter")
                } else { ("CubeRotationTransitionPlugin", "CubeRotationTransitionParameter") };
                value["TransitionType"] = json!(format!("YukkuriMovieMaker.Transition.{plugin}, YukkuriMovieMaker"));
                let mut parameter = json!({
                    "$type":format!("YukkuriMovieMaker.Transition.{parameter_type}, YukkuriMovieMaker"),
                    "EasingType":easing,
                    "EasingMode":mode,
                    "Direction":match direction {
                        crate::document::TurnDirection::Left => 0,
                        crate::document::TurnDirection::Right => 1,
                        crate::document::TurnDirection::Up => 2,
                        crate::document::TurnDirection::Down => 3,
                    }
                });
                for (name, keys, base, default) in [
                    ("Fov", &clip.transition_fov_keyframes, fov, if flip { 56.738094 } else { 30. }),
                    ("Fit", &clip.transition_fit_keyframes, fit, 100.),
                    ("Shadow", &clip.transition_shadow_keyframes, shadow, 50.),
                ] {
                    if let Some(encoded) = crate::ymmp_animation::encode(keys, base, clip.start_frame,
                        clip.duration_frames, &markers, fps, default)
                        .map_err(|error| format!("{label}: {name}: {error}"))?
                    { parameter[name] = encoded; }
                }
                parameter
            }
            TransitionStyle::Swap { orbit, direction, radius, fov } => {
                for (name, value, keys, max) in [
                    ("Radius", radius, &clip.transition_radius_keyframes, 100_000.),
                    ("Fov", fov, &clip.transition_fov_keyframes, 179.9),
                ] {
                    if !value.is_finite() || !(0.0..=max).contains(&value)
                        || keys.iter().any(|key| !key.value.is_finite() || !(0.0..=max).contains(&key.value))
                    {
                        return Err(format!("{label}: transition {name} must be between 0 and {max}"));
                    }
                }
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.SwapTransitionPlugin, YukkuriMovieMaker");
                let mut parameter = json!({
                    "$type":"YukkuriMovieMaker.Transition.SwapTransitionParameter, YukkuriMovieMaker",
                    "EasingType":easing,
                    "EasingMode":mode,
                    "Orbit":match orbit {
                        crate::document::SwapOrbit::HalfCircle => 0,
                        crate::document::SwapOrbit::FullCircle => 1,
                    },
                    "Direction":match direction {
                        crate::document::TurnDirection::Right => 0,
                        crate::document::TurnDirection::Left => 1,
                        crate::document::TurnDirection::Up => 2,
                        crate::document::TurnDirection::Down => 3,
                    }
                });
                for (name, keys, base, default) in [
                    ("Radius", &clip.transition_radius_keyframes, radius, 100.),
                    ("Fov", &clip.transition_fov_keyframes, fov, 56.738094),
                ] {
                    if let Some(encoded) = crate::ymmp_animation::encode(keys, base, clip.start_frame,
                        clip.duration_frames, &markers, fps, default)
                        .map_err(|error| format!("{label}: {name}: {error}"))?
                    { parameter[name] = encoded; }
                }
                parameter
            }
            TransitionStyle::RandomLine { vertical, lines, randomness } => {
                for (name, base, keys, min, max) in [
                    ("Lines", lines, &clip.transition_lines_keyframes, 1., 100_000.),
                    ("Randomness", randomness, &clip.transition_randomness_keyframes, 0., 100.),
                ] {
                    if !base.is_finite() || !(min..=max).contains(&base)
                        || keys.iter().any(|key| !key.value.is_finite() || !(min..=max).contains(&key.value))
                    {
                        return Err(format!("{label}: transition {name} must be between {min} and {max}"));
                    }
                }
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.RandomLineTransitionPlugin, YukkuriMovieMaker");
                let mut parameter = json!({
                    "$type":"YukkuriMovieMaker.Transition.RandomLineTransitionParameter, YukkuriMovieMaker",
                    "Direction":if vertical { 1 } else { 0 },
                    "EasingType":easing,
                    "EasingMode":mode
                });
                for (name, keys, base, default) in [
                    ("Lines", &clip.transition_lines_keyframes, lines, 4000.),
                    ("Randomness", &clip.transition_randomness_keyframes, randomness, 100.),
                ] {
                    if let Some(encoded) = crate::ymmp_animation::encode(
                        keys, base, clip.start_frame, clip.duration_frames, &markers, fps, default,
                    ).map_err(|error| format!("{label}: {name}: {error}"))? {
                        parameter[name] = encoded;
                    }
                }
                parameter
            }
            TransitionStyle::RuleImage { angle, tolerance, keep_aspect, fixed_scale, reversed } => {
                if !angle.is_finite() || !(-100_000.0..=100_000.0).contains(&angle)
                    || clip.transition_angle_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(-100_000.0..=100_000.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition Angle is out of range"));
                }
                if !tolerance.is_finite() || !(-50.0..=450.0).contains(&tolerance)
                    || clip.transition_tolerance_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(-50.0..=450.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition Tolerance must be between -50 and 450"));
                }
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.RuleImageTransitionPlugin, YukkuriMovieMaker");
                let mut parameter = json!({
                    "$type":"YukkuriMovieMaker.Transition.RuleImageTransitionParameter, YukkuriMovieMaker",
                    "KeepAspect":keep_aspect,
                    "IsFixedCoveringScale":fixed_scale,
                    "IsReversed":reversed,
                    "EasingType":easing,
                    "EasingMode":mode
                });
                if let Some(file) = &clip.transition_rule_file {
                    parameter["File"] = json!(portable_path(file, output, &label)?);
                } else {
                    parameter["File"] = Value::Null;
                }
                for (name, keys, base, default) in [
                    ("Angle", &clip.transition_angle_keyframes, angle, 0.),
                    ("Tolerance", &clip.transition_tolerance_keyframes, tolerance, 3.),
                ] {
                    if let Some(encoded) = crate::ymmp_animation::encode(
                        keys, base, clip.start_frame, clip.duration_frames, &markers, fps, default,
                    ).map_err(|error| format!("{label}: {name}: {error}"))? {
                        parameter[name] = encoded;
                    }
                }
                parameter
            }
            TransitionStyle::Switch => {
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.SwitchTransitionPlugin, YukkuriMovieMaker");
                json!({"$type":"YukkuriMovieMaker.Transition.SwitchTransitionParameter, YukkuriMovieMaker"})
            }
            TransitionStyle::Overlay { target } => {
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.NoneTransitionPlugin, YukkuriMovieMaker");
                json!({
                    "$type":"YukkuriMovieMaker.Transition.NoneTransitionParameter, YukkuriMovieMaker",
                    "OverlayTarget":match target {
                        crate::document::TransitionSide::Before => 0,
                        crate::document::TransitionSide::After => 1,
                    }
                })
            }
            TransitionStyle::GetUp { base, target } => {
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.GetUpTransitionPlugin, YukkuriMovieMaker");
                json!({
                    "$type":"YukkuriMovieMaker.Transition.GetUpTransitionParameter, YukkuriMovieMaker",
                    "EasingType":easing,
                    "EasingMode":mode,
                    "Base":match base {
                        crate::document::TurnDirection::Up => 0,
                        crate::document::TurnDirection::Down => 1,
                        crate::document::TurnDirection::Left => 2,
                        crate::document::TurnDirection::Right => 3,
                    },
                    "Target":match target {
                        crate::document::TransitionSide::Before => 0,
                        crate::document::TransitionSide::After => 1,
                    }
                })
            }
            TransitionStyle::Slice { angle, slices, shift, target, start, direction } => {
                if !angle.is_finite() || !(-100_000.0..=100_000.0).contains(&angle)
                    || clip.transition_angle_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(-100_000.0..=100_000.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition Angle is out of range"));
                }
                if !slices.is_finite() || !(1.0..=100.0).contains(&slices)
                    || clip.transition_slices_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(1.0..=100.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition Slices must be between 1 and 100"));
                }
                if !shift.is_finite() || !(0.0..=100_000.0).contains(&shift)
                    || clip.transition_shift_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(0.0..=100_000.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition Shift must be between 0 and 100000"));
                }
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.SliceTransitionPlugin, YukkuriMovieMaker");
                let mut parameter = json!({
                    "$type":"YukkuriMovieMaker.Transition.SliceTransitionParameter, YukkuriMovieMaker",
                    "EasingType":easing,
                    "EasingMode":mode,
                    "Target":match target {
                        crate::document::TransitionSide::Before => 0,
                        crate::document::TransitionSide::After => 1,
                    },
                    "Start":match start {
                        crate::document::SliceStart::Left => 0,
                        crate::document::SliceStart::Right => 1,
                        crate::document::SliceStart::Center => 2,
                        crate::document::SliceStart::Outside => 3,
                    },
                    "Direction":match direction {
                        crate::document::SliceDirection::Up => 0,
                        crate::document::SliceDirection::Down => 1,
                        crate::document::SliceDirection::Alternating => 2,
                    }
                });
                for (name, keys, base, default) in [
                    ("Angle", &clip.transition_angle_keyframes, angle, 0.0),
                    ("Slices", &clip.transition_slices_keyframes, slices, 6.0),
                    ("Shift", &clip.transition_shift_keyframes, shift, 0.0),
                ] {
                    if let Some(encoded) = crate::ymmp_animation::encode(
                        keys, base, clip.start_frame, clip.duration_frames, &markers, fps, default,
                    ).map_err(|error| format!("{label}: {name}: {error}"))? {
                        parameter[name] = encoded;
                    }
                }
                parameter
            }
            TransitionStyle::ShrinkRotate { angle, fade_start, target } => {
                if !angle.is_finite() || !(-100_000.0..=100_000.0).contains(&angle)
                    || clip.transition_angle_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(-100_000.0..=100_000.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition Angle is out of range"));
                }
                if !fade_start.is_finite() || !(0.0..=100.0).contains(&fade_start)
                    || clip.transition_fade_start_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(0.0..=100.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition FadeStart must be between 0 and 100"));
                }
                value["TransitionType"] = json!("YukkuriMovieMaker.Transition.ShrinkRotateTransitionPlugin, YukkuriMovieMaker");
                let mut parameter = json!({
                    "$type":"YukkuriMovieMaker.Transition.ShrinkRotateTransitionParameter, YukkuriMovieMaker",
                    "EasingType":easing,
                    "EasingMode":mode,
                    "Target":match target {
                        crate::document::TransitionSide::Before => 0,
                        crate::document::TransitionSide::After => 1,
                    }
                });
                if let Some(encoded) = crate::ymmp_animation::encode(
                    &clip.transition_angle_keyframes, angle, clip.start_frame, clip.duration_frames, &markers, fps, 360.,
                ).map_err(|error| format!("{label}: Angle: {error}"))? {
                    parameter["Angle"] = encoded;
                }
                if let Some(encoded) = crate::ymmp_animation::encode(
                    &clip.transition_fade_start_keyframes, fade_start, clip.start_frame, clip.duration_frames, &markers, fps, 50.,
                ).map_err(|error| format!("{label}: FadeStart: {error}"))? {
                    parameter["FadeStart"] = encoded;
                }
                parameter
            }
            TransitionStyle::Push { angle } | TransitionStyle::Slide { angle, .. }
            | TransitionStyle::DoubleOpenDoor { angle, .. } | TransitionStyle::DoubleSlideDoor { angle, .. } => {
                if !angle.is_finite() || !(-100_000.0..=100_000.0).contains(&angle)
                    || clip.transition_angle_keyframes.iter().any(|key|
                        !key.value.is_finite() || !(-100_000.0..=100_000.0).contains(&key.value))
                {
                    return Err(format!("{label}: transition Angle is out of range"));
                }
                let (plugin, parameter_type, target) = match clip.transition_style {
                    TransitionStyle::Push { .. } => (
                        "PushTransitionPlugin", "PushTransitionParameter", None,
                    ),
                    TransitionStyle::Slide { target, .. } => (
                        "SlideTransitionPlugin", "SlideTransitionParameter", Some(target),
                    ),
                    TransitionStyle::DoubleOpenDoor { target, .. } => (
                        "DoubleOpenDoorTransitionPlugin", "DoubleOpenDoorTransitionParameter", Some(target),
                    ),
                    TransitionStyle::DoubleSlideDoor { target, .. } => (
                        "DoubleSlideDoorTransitionPlugin", "DoubleSlideDoorTransitionParameter", Some(target),
                    ),
                    _ => unreachable!(),
                };
                value["TransitionType"] = json!(format!("YukkuriMovieMaker.Transition.{plugin}, YukkuriMovieMaker"));
                let mut parameter = json!({
                    "$type":format!("YukkuriMovieMaker.Transition.{parameter_type}, YukkuriMovieMaker"),
                    "EasingType":easing,
                    "EasingMode":mode
                });
                if let Some(encoded) = crate::ymmp_animation::encode(
                    &clip.transition_angle_keyframes, angle, clip.start_frame, clip.duration_frames, &markers, fps, 0.0,
                ).map_err(|error| format!("{label}: Angle: {error}"))? {
                    parameter["Angle"] = encoded;
                }
                if let Some(target) = target {
                    parameter["Target"] = json!(match target {
                        crate::document::TransitionSide::Before => 0,
                        crate::document::TransitionSide::After => 1,
                    });
                }
                parameter
            }
        };
        value["TransitionParameter"] = parameter;
        for (key, effects) in [
            ("BeforeVideoEffects", clip.transition_before_effects.as_slice()),
            ("AfterVideoEffects", clip.transition_after_effects.as_slice()),
        ] {
            if effects.is_empty() && !opaque_effects.iter().any(|entry| entry.field == key) {
                continue;
            }
            let encoded = encode_transition_effects(
                effects, &label, output, clip.start_frame, clip.duration_frames, &markers, fps,
            )?;
            let merged = crate::ymmp_effects::merge_opaque_effects(encoded, opaque_effects, key);
            if !merged.is_empty() { value[key] = json!(merged); }
        }
    }
    if matches!(kind, "video" | "audio" | "voice" | "scene") { value["IsLooped"] = json!(clip.playback.looped); }
    if clip.playback != crate::document::ClipPlayback::default() || !clip.speed_keyframes.is_empty()
        || clip.speed_offset != 0.0 || clip.speed_reverse.is_some()
    {
        if !matches!(kind, "video" | "audio" | "voice" | "scene") || !clip.playback.validate()
            || !clip.speed_offset.is_finite()
        {
            return Err(format!("{label}: playback changes are supported only for media or scene references"));
        }
        if let Some(animation) = crate::ymmp_animation::encode(
            &clip.speed_keyframes, clip.playback.percent, clip.start_frame, clip.duration_frames, &markers, fps, 100.0,
        ).map_err(|error| format!("{label} PlaybackRate2: {error}"))? {
            value["PlaybackRate2"] = animation;
        } else {
            value["PlaybackRate2"] = json!({"AnimationType":"なし","Values":[{"Value":clip.playback.percent}]});
        }
        value["PlaybackRateAudioProcessingMode"] = json!(if clip.playback.preserve_pitch { 1 } else { 0 });
        if clip.speed_offset != 0.0 { value["SVVMSpeedOffset"] = json!(clip.speed_offset); }
        if let Some(reverse) = clip.speed_reverse { value["SVVMSpeedReverse"] = json!(reverse); }
    }
    if matches!(kind, "audio" | "voice" | "video" | "scene") {
        value["IsWaveformEnabled"] = json!(clip.waveform_enabled);
        for (property, keyframes, base, bounds, default) in [
            ("Volume", clip.volume_keyframes.as_slice(), clip.sound.volume, 0.0..=10_000.0, 50.0),
            ("Pan", clip.pan_keyframes.as_slice(), clip.sound.pan, -100.0..=100.0, 0.0),
        ] {
            if !bounds.contains(&base) || keyframes.iter().any(|key| !bounds.contains(&key.value)) {
                return Err(format!("{label}: {property} is out of range"));
            }
            if let Some(animation) = crate::ymmp_animation::encode(
                keyframes, base, clip.start_frame, clip.duration_frames, &markers, fps, default,
            ).map_err(|e| format!("{label} {property}: {e}"))? {
                value[property] = animation;
            }
        }
    }
    if let Some(group_id) = group_id { value["Group"] = json!(group_id); }
    let mut effects = portable_effects(&clip.effects, output, &label)?;
    if let Some(style) = clip.text_style.as_ref().filter(|s| s.has_paint_layers()) {
        effects.to_mut().splice(..0, style.paint_layers(1.));
    }
    let (audio_effects, video_effects) = crate::ymmp_effects::encode_for_clip(
        &effects, &label, clip.start_frame, clip.duration_frames, &markers, fps,
    )?;
    let audio_effects = crate::ymmp_effects::merge_opaque_effects(audio_effects, opaque_effects, "AudioEffects");
    if !audio_effects.is_empty() { value["AudioEffects"] = json!(audio_effects); }
    let video_field = if clip.portrait.as_ref().is_some_and(|portrait|
        portrait.role == crate::document::PortraitRole::Expression
    ) { "TachieFaceEffects" } else { "VideoEffects" };
    let video_effects = crate::ymmp_effects::merge_opaque_effects(video_effects, opaque_effects, video_field);
    if !video_effects.is_empty() {
        value[video_field] = json!(video_effects);
    }
    if clip.hidden { value["IsHidden"] = json!(true); }
    if clip.preview_locked { value["IsLocked"] = json!(true); }
    if clip.always_on_top { value["IsAlwaysOnTop"] = json!(true); }
    if !clip.blend.is_normal() { value["Blend"] = json!(clip.blend); }
    if clip.depth.ordered { value["IsZOrderEnabled"] = json!(true); }
    if clip.depth_test { value["_useD3D11DepthSort"] = json!(true); }
    if clip.unlit { value["_disableD3D11Lighting"] = json!(true); }
    if clip.flip_horizontal { value["IsInverted"] = json!(true); }
    if clip.clipping { value["IsClippingWithObjectAbove"] = json!(true); }
    if !clip.remark.is_empty() { value["Remark"] = json!(clip.remark); }
    if clip.fade.in_seconds != 0.0 { value[if kind == "voice" { "VoiceFadeIn" } else { "FadeIn" }] = json!(clip.fade.in_seconds); }
    if clip.fade.out_seconds != 0.0 { value[if kind == "voice" { "VoiceFadeOut" } else { "FadeOut" }] = json!(clip.fade.out_seconds); }
    if !markers.is_empty() {
        value["KeyFrames"] = json!({"Frames":markers});
    }
    let mut transforms = vec![
        ("Zoom", clip.scale_keyframes.as_slice(), clip.scale, 100.0),
        ("X", clip.position_x_keyframes.as_slice(), clip.position_x, 0.0),
        ("Y", clip.position_y_keyframes.as_slice(), clip.position_y, 0.0),
        ("Rotation", clip.rotation_keyframes.as_slice(), clip.rotation, 0.0),
        ("Opacity", clip.opacity_keyframes.as_slice(), clip.opacity, 100.0),
    ];
    transforms.push(("Z", &clip.z_keyframes, clip.depth.z, 0.0));
    for (property, keyframes, base, default) in transforms {
        if let Some(animation) = crate::ymmp_animation::encode(
            keyframes, base, clip.start_frame, clip.duration_frames, &markers, fps, default,
        ).map_err(|e| format!("{label} {property}: {e}"))? {
            value[property] = animation;
        }
    }
    if (kind == "timer") != clip.timer.is_some() {
        return Err(format!("{label}: timer settings are only valid on timer clips"));
    }
    if kind != "text" && kind != "timer" && clip.text_style.is_some() {
        return Err(format!("{label}: text style is only valid on text clips"));
    }
    if clip.source_start_frame != 0 && !matches!(kind, "video" | "audio" | "voice" | "scene") {
        return Err(format!("{label}: content offset is unsupported for this item type"));
    }
    if clip.source_start_frame != 0 || clip.speed_offset != 0.0 {
        let ticks = crate::ymmp_time::parse_ticks(&crate::ymmp_time::format_offset(clip.source_start_frame, fps)
            .map_err(|e| format!("{label}: {e}"))?).ok_or_else(|| format!("{label}: invalid content offset"))?;
        let adjusted = ticks as f64 + clip.speed_offset * 10_000_000.0 / f64::from(fps);
        if !adjusted.is_finite() || adjusted < 0.0 || adjusted > i64::MAX as f64 {
            return Err(format!("{label}: content offset and speed offset are out of range"));
        }
        value["ContentOffset"] = json!(crate::ymmp_time::format_ticks(adjusted.round() as u64));
    }
    if let Some(target) = clip.scene_ref {
        value["SceneId"] = json!(timeline_id(target));
    } else if kind == "voice" {
        value.as_object_mut().unwrap().extend(voice::encode(clip, voice_profile, output, &label)?.as_object().unwrap().clone());
        value.as_object_mut().unwrap().extend(voice::encode_face(clip, output, &label, &markers, fps)?.as_object().unwrap().clone());
    } else if kind == "text" {
        if clip.source.is_some() || clip.name.is_empty() {
            return Err(format!("{label}: empty or file-backed text is not representable"));
        }
        value["Text"] = json!(clip.name);
        let default = crate::document::TextStyle::default();
        let style = clip.text_style.as_ref().unwrap_or(&default);
        encode_text_decorations(&mut value, clip, style.letter_spacing, &label)?;
        if !style.display_interval_ms.is_finite() || !(0.0..=100_000.0).contains(&style.display_interval_ms)
            || !style.hide_interval_ms.is_finite() || !(0.0..=100_000.0).contains(&style.hide_interval_ms)
        {
            return Err(format!("{label}: typewriter intervals must be between 0 and 100000 milliseconds"));
        }
        if !style.font_family.is_empty() {
            if !crate::document::valid_font_family(&style.font_family) {
                return Err(format!("{label}: invalid Font"));
            }
            value["Font"] = json!(style.font_family);
        }
        if style.line_spacing != 0 {
            let percent = 100.0 + 100.0 * f64::from(style.line_spacing) / f64::from(style.font_size);
            value["LineHeight2"] = json!({"AnimationType":"なし","Values":[{"Value":percent}]});
        }
        value["Style"] = json!(text_style_id(style, &label)?);
        value["StyleColor"] = json!(format!("#FF{:06X}", style.outline));
        let horizontal = match style.alignment {
            crate::document::TextAlign::Left => 0,
            crate::document::TextAlign::Center => 1,
            crate::document::TextAlign::Right => 2,
        };
        let vertical = match style.vertical_alignment {
            crate::document::TextVerticalAlign::Top => 0,
            crate::document::TextVerticalAlign::Center => 1,
            crate::document::TextVerticalAlign::Bottom => 2,
        };
        value["FontColor"] = json!(format!("#{:02X}{:06X}", style.fill_alpha, style.fill));
        value["FontSize"] = json!({"Values":[{"Frame":0,"Value":style.font_size}]});
        value["LetterSpacing2"] = json!({"Values":[{"Frame":0,"Value":style.letter_spacing}]});
        value["Bold"] = json!(style.bold);
        value["Italic"] = json!(style.italic);
        value["Underline"] = json!(style.underline);
        value["Strikethrough"] = json!(style.strikethrough);
        value["IsTrimEndSpace"] = json!(style.trim_end_space);
        value["IsDevidedPerCharacter"] = json!(style.split_by_character);
        let base_point = if style.vertical {
            9 + (2 - horizontal) * 3 + vertical
        } else {
            vertical * 3 + horizontal
        };
        value["BasePoint"] = json!(base_point);
        value["DisplayInterval"] = json!(style.display_interval_ms);
        value["HideInterval"] = json!(style.hide_interval_ms);
        let direction = |d| match d {
            crate::document::TypewriterDirection::FromFirst => "FromFirst",
            crate::document::TypewriterDirection::FromLast => "FromLast",
            crate::document::TypewriterDirection::Random => "Random",
        };
        value["DisplayDirection"] = json!(direction(style.display_direction));
        value["HideDirection"] = json!(direction(style.hide_direction));
        if style.wrap_width == 0 {
            value["WordWrap"] = json!(1);
            value["MaxWidth"] = json!({"Values":[{"Frame":0,"Value":1920}]});
        } else if style.wrap_width <= 100_000 {
            value["WordWrap"] = json!(if style.whole_word { 3 } else { 4 });
            value["MaxWidth"] = json!({"Values":[{"Frame":0,"Value":style.wrap_width}]});
        } else {
            return Err(format!("{label}: text wrap width must be 0 or between 1 and 100000"));
        }
        for (property, keys) in [
            ("FontSize", &clip.text_font_size_keyframes),
            ("LineHeight2", &clip.text_line_height_keyframes),
            ("LetterSpacing2", &clip.text_letter_spacing_keyframes),
            ("MaxWidth", &clip.text_max_width_keyframes),
        ] {
            let Some(first) = keys.first() else { continue };
            if property == "MaxWidth" && style.wrap_width == 0 { value["WordWrap"] = json!(4); }
            if let Some(animation) = crate::ymmp_animation::encode(
                keys, first.value, clip.start_frame, clip.duration_frames, &markers, fps, 0.,
            ).map_err(|e| format!("{label} {property}: {e}"))? {
                value[property] = animation;
            }
        }
    } else if matches!(kind, "shape" | "svg_shape") {
        if clip.source_start_frame != 0 {
            return Err(format!("{label}: content offset is invalid for a shape"));
        }
        if let Some(opaque) = opaque_shape {
            value["ShapeType2"] = json!(opaque.shape_type2);
            if let Some(shape_type) = &opaque.shape_type {
                value["ShapeType"] = shape_type.clone();
            }
            value["ShapeParameter"] = opaque.shape_parameter.clone();
            remap(&mut value["ShapeParameter"],&opaque.sources)?;
            if let Some(source) = &clip.source {
                let key = crate::ymmp::shape_source_key(opaque).ok_or("Unsupported 3D source")?;
                let original = opaque.shape_parameter[key].as_str().unwrap_or_default().replace('\\', "/");
                let base = output.parent().unwrap_or(Path::new("."));
                if base.join(original).canonicalize().ok().as_deref() != Some(Path::new(source)) {
                    value["ShapeParameter"][key] = json!(portable_path(source, output, &label)?);
                }
            }
        } else if kind == "svg_shape" {
            let source = clip.source.as_deref().expect("SVG shape mapping requires source");
            write_svg_shape(&mut value, source, output, &label)?;
        } else {
            let shape = clip.shape.expect("shape item mapping requires shape");
            if clip.source.is_some() && shape.kind != ShapeKind::AudioSpectrum {
                return Err(format!("{label}: source is invalid for a shape"));
            }
            if !shape.validate() { return Err(format!("{label}: invalid shape")); }
            let source = clip.source.as_deref().map(|s| portable_path(s, output, &label)).transpose()?;
            write_shape_with_source(&mut value, &shape, canvas_width, canvas_height, source.as_deref())?;
            if shape.kind == ShapeKind::Line {
                write_line_path(&mut value, clip.line_path.as_deref(), shape.width, clip, &markers, fps, &label)?;
            }
        }
    } else if kind == "timer" {
        if clip.source.is_some() || clip.source_start_frame != 0 || clip.name != "タイマー" {
            return Err(format!("{label}: invalid timer item content"));
        }
        write_timer(&mut value, clip, &label)?;
    } else if !matches!(kind, "transition" | "voice" | "frame_buffer" | "group" | "effect_item") {
        let source = clip.source.as_deref().ok_or_else(|| format!("{label}: missing media path"))?;
        if kind == "image" && group_id.is_some() && crate::regenerate::generated_pose(clip)
            && Path::new(source).symlink_metadata().is_ok_and(|entry| entry.file_type().is_symlink())
        {
            return Err(format!("{label}: linked portrait asset cannot be a symlink"));
        }
        let path = portable_path(source, output, &label)?;
        value["FilePath"] = json!(path);
        if kind == "image" && group_id.is_some() && crate::regenerate::generated_pose(clip) {
            value["SVVMPose"] = json!(clip.name);
            if clip.manual_pose { value["SVVMManualPose"] = json!(true); }
        }
        if let Some(portrait) = &clip.portrait {
            if portrait.character.is_empty() {
                return Err(format!("{label}: portrait character association is missing"));
            }
            value["CharacterName"] = json!(portrait.character);
            if clip.follow_expressions { value["SVVMFollowExpressions"] = json!(true); }
            match portrait.role {
                crate::document::PortraitRole::Base => {
                    if clip.single_dialogue { value["SVVMSingleDialogue"] = json!(true); }
                    value["TachieItemParameter"] = json!({
                        "$type":"YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.ItemParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie",
                        "DefaultFace":path,
                        "IsHiddenWhenNoSpeech":portrait.hide_when_no_speech
                    });
                }
                crate::document::PortraitRole::Expression => {
                    value["TachieFaceParameter"] = json!({
                        "$type":"YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie",
                        "Face":path
                    });
                }
            }
        }
    }
    if opaque_shape.is_none() {
        for (name, keys, default) in [
            ("StrokeThickness", &clip.stroke_keyframes, 4000.),
            ("Width", &clip.width_keyframes, 100.),
            ("Height", &clip.height_keyframes, 100.),
            ("CenterAngle", &clip.center_angle_keyframes, 270.),
            ("CenterAngleBase", &clip.center_angle_base_keyframes, 0.),
            ("M", &clip.superformula_m_keyframes, 4.),
            ("N", &clip.superformula_n_keyframes, 2.5),
            ("Round", &clip.round_keyframes, 0.),
            ("Dent", &clip.dent_keyframes, 30.),
        ] {
            if let Some(first) = keys.first() {
                let parameter = &mut value["ShapeParameter"];
                let target = if parameter.get("AudioSpectrumParameter").is_some() {
                    &mut parameter["AudioSpectrumParameter"]
                } else { parameter };
                target[name] = crate::ymmp_animation::encode(
                    keys, first.value, clip.start_frame, clip.duration_frames, &markers, fps, default,
                ).map_err(|e| format!("{label} {name}: {e}"))?
                    .unwrap_or_else(|| json!({"Values":[{"Value":default}]}));
            }
        }
    }
    if clip.supports_line() {
        let shape = clip.geometry().expect("line support requires geometry");
        for (name, keys, base, default) in [
            ("LengthRate", &clip.line_length_rate_keyframes, shape.line_style.length_rate, 100.0),
            ("DashOffset", &clip.line_dash_offset_keyframes, shape.line_style.dash_offset, 0.0),
            ("Thickness", &clip.line_thickness_keyframes, shape.line_thickness, 6.0),
        ] {
            let bounds = match name {
                "LengthRate" => 0.0..=100_000.0,
                "DashOffset" => -100_000.0..=100_000.0,
                _ => 0.0..=100_000.0,
            };
            if !bounds.contains(&base) || keys.iter().any(|key| !bounds.contains(&key.value)) {
                return Err(format!("{label}: line {name} is out of range"));
            }
            if let Some(animation) = crate::ymmp_animation::encode(
                keys, base, clip.start_frame, clip.duration_frames, &markers, fps, default,
            ).map_err(|e| format!("{label} {name}: {e}"))? {
                value["ShapeParameter"][name] = animation;
            }
        }
    }
    Ok(value)
}

fn encode_text_decorations(value: &mut Value, clip: &Clip, letter_spacing: f64, label: &str) -> Result<(), String> {
    let text = &clip.name;
    if !letter_spacing.is_finite() || !(-100_000.0..=100_000.0).contains(&letter_spacing) {
        return Err(format!("{label}: letter spacing must be between -100000 and 100000 px"));
    }
    if !crate::document::valid_decorations(text, &clip.decorations) {
        return Err(format!("{label}: invalid text decoration ranges"));
    }
    if letter_spacing != 0.0 {
        value["LetterSpacing2"] = json!({"AnimationType":"なし","Values":[{"Value":letter_spacing}]});
    }
    if !clip.decorations.is_empty() {
        // RichTextEditor.CreateDocument rebuilds paragraphs solely from these
        // runs. Omitting a plain gap would delete that text on the next edit.
        let mut runs = Vec::new();
        let mut ranges = clip.decorations.iter().peekable();
        let plain = crate::document::TextDecoration::default();
        let mut start = 0;
        let mut chars = text.chars().peekable();
        while let Some(&ch) = chars.peek() {
            if matches!(ch, '\r' | '\n') {
                chars.next();
                let length = if ch == '\r' && chars.next_if_eq(&'\n').is_some() { 2 } else { 1 };
                if runs.is_empty() { runs.push(json!({"Start":0,"Length":0,"Scale":1.0})); }
                runs.push(json!({"Start":start,"Length":length,"IsLineBreak":true,"Scale":1.0}));
                start += length;
                continue;
            }
            while ranges.peek().is_some_and(|r| r.start + r.length <= start) { ranges.next(); }
            let (decoration, limit) = match ranges.peek() {
                Some(r) if r.start <= start => (*r, r.start + r.length),
                Some(r) => (&plain, r.start),
                None => (&plain, usize::MAX),
            };
            let mut end = start;
            while end < limit {
                let Some(ch) = chars.next_if(|c| !matches!(c, '\r' | '\n')) else { break };
                end += ch.len_utf16();
            }
            let mut value = json!({
                "Start":start, "Length":end - start,
                "IsBold":decoration.bold, "IsItalic":decoration.italic,
                "IsUnderline":decoration.underline, "IsStrikethrough":decoration.strikethrough,
                "Scale":decoration.scale
            });
            if let Some(font) = &decoration.font { value["Font"] = json!(font); }
            if let Some(color) = decoration.foreground { value["Foreground"] = json!(format!("#{color:08X}")); }
            if let Some(color) = decoration.decoration_color { value["DecorationColor"] = json!(format!("#{color:08X}")); }
            if let Some(spacing) = decoration.character_spacing { value["CharacterSpacing"] = json!(spacing); }
            if let Some(id) = decoration.style_type { value["StyleType"] = json!(id); }
            if decoration.offset_x != 0.0 { value["OffsetX"] = json!(decoration.offset_x); }
            if decoration.offset_y != 0.0 { value["OffsetY"] = json!(decoration.offset_y); }
            if decoration.absolute_x { value["IsAbsoluteX"] = json!(true); }
            if decoration.absolute_y { value["IsAbsoluteY"] = json!(true); }
            if decoration.rotation_z != 0.0 { value["RotationZ"] = json!(decoration.rotation_z); }
            if decoration.rotation_group != 0 { value["RotationGroupId"] = json!(decoration.rotation_group); }
            if decoration.position_group != 0 { value["PositionGroupId"] = json!(decoration.position_group); }
            runs.push(value);
            start = end;
        }
        value["Decorations"] = Value::Array(runs);
    }
    Ok(())
}

fn portable_path(source: &str, output: &Path, label: &str) -> Result<String,String> {
    let source_path = Path::new(source).canonicalize()
        .map_err(|e| format!("{label}: media path is missing or ambiguous: {e}"))?;
    if !source_path.is_file() { return Err(format!("{label}: media path is not a file")); }
    let out_dir = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let out_dir = out_dir.canonicalize().map_err(|e| format!("output directory is unavailable: {e}"))?;
    let Ok(relative) = source_path.strip_prefix(&out_dir) else {
        let absolute = source_path.to_str().ok_or_else(|| format!("{label}: media name is not UTF-8"))?;
        if source_path.components().any(|component| {
            let std::path::Component::Normal(component) = component else { return false };
            component.to_str().is_none_or(|component|
                component.contains(['\\', ':', '*', '?', '"', '<', '>', '|', '#']))
        }) {
            return Err(format!("{label}: media path contains a character invalid on Windows"));
        }
        return Ok(absolute.to_owned());
    };
    let relative = relative.to_str().ok_or_else(|| format!("{label}: media name is not UTF-8"))?;
    if relative.contains(['\\', ':', '*', '?', '"', '<', '>', '|', '#']) {
        return Err(format!("{label}: media path contains a character invalid on Windows"));
    }
    Ok(format!("{PORTABLE_ROOT}{}", relative.replace('/', "\\")))
}


fn write_svg_shape(value: &mut Value, source: &str, output: &Path, label: &str) -> Result<(), String> {
    let parameter_type = "YukkuriMovieMaker.Project.Items.SVGShapeParameter, YukkuriMovieMaker";
    if let Some(svg) = crate::svg_shape::embedded_source(source) {
        if svg.len() > 8 * 1024 * 1024 || !svg.trim_start().starts_with('<') {
            return Err(format!("{label}: embedded SVG is invalid"));
        }
        value["ShapeType2"] = json!("YukkuriMovieMaker.Shape.SVGShapePlugin, YukkuriMovieMaker");
        value["ShapeParameter"] = json!({"$type":parameter_type,"Data":svg});
        Ok(())
    } else if let Some(path) = crate::svg_shape::file_source(source) {
        let path = portable_path(path, output, label)?;
        value["ShapeType2"] = json!("YukkuriMovieMaker.Shape.SVGShapePlugin, YukkuriMovieMaker");
        value["ShapeParameter"] = json!({"$type":parameter_type,"FilePath":path});
        Ok(())
    } else {
        Err(format!("{label}: invalid SVG source"))
    }
}

fn atomic_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let name = path.file_name().ok_or_else(|| "output path has no file name".to_owned())?;
    let (temporary, mut file) = loop {
        let seq = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".svvm-ymmp-{}-{seq}.tmp", std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Could not create temporary YMMP: {e}")),
        }
    };
    let result = (|| {
        file.write_all(bytes).map_err(|e| format!("Could not write YMMP: {e}"))?;
        file.sync_all().map_err(|e| format!("Could not sync YMMP: {e}"))?;
        let final_path = parent.join(name);
        fs::hard_link(&temporary, &final_path).map_err(|e| format!("Could not create new YMMP without overwriting: {e}"))?;
        Ok(())
    })();
    let _ = fs::remove_file(temporary);
    result
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{LineCap, LineDashStyle, TrackKind};
    #[test]
    fn exports_external_media_as_absolute_file_path() {
        let root = std::env::temp_dir().join(format!(
            "svvm-ymmp-external-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        let output_dir = root.join("project");
        fs::create_dir_all(&output_dir).unwrap();
        let external = root.join("outside.png");
        fs::write(&external, b"fixture").unwrap();
        let output = output_dir.join("edit.ymmp");

        assert_eq!(
            portable_path(external.to_str().unwrap(), &output, "clip 1").unwrap(),
            external.canonicalize().unwrap().to_str().unwrap(),
        );
        assert!(portable_path(root.join("missing.png").to_str().unwrap(), &output, "clip 1").is_err());

        let invalid = root.join("outside#name.png");
        fs::write(&invalid, b"fixture").unwrap();
        assert!(portable_path(invalid.to_str().unwrap(), &output, "clip 1").unwrap_err()
            .contains("invalid on Windows"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exports_acceleration_transition_easing_by_name() {
        let encoded = encode_transition(svvm_core::animation::InterpolationMode::Acceleration).unwrap();
        assert_eq!(encoded, (json!("Acceleration"), 3));
    }

    #[test]
    fn rejects_slice_transition_export_ranges() {
        use crate::document::{SliceDirection, SliceStart, TransitionSide, TransitionStyle};
        use svvm_core::animation::InterpolationMode;
        let mut clip = crate::document::clip(1, "slice", 0, 30, ClipKind::Image);
        clip.transition = Some(InterpolationMode::Expo(svvm_core::animation::FadeMode::InOut));
        clip.transition_style = TransitionStyle::Slice {
            angle: 0.0, slices: 6.0, shift: 0.0, target: TransitionSide::Before,
            start: SliceStart::Left, direction: SliceDirection::Alternating,
        };
        for (slices, shift) in [(0.0, 0.0), (101.0, 0.0), (6.0, -1.0), (6.0, 100_001.0)] {
            if let TransitionStyle::Slice { slices: current_slices, shift: current_shift, .. } = &mut clip.transition_style {
                *current_slices = slices;
                *current_shift = shift;
            }
            assert!(item(0, &clip, Path::new("."), 30, 1920, 1080, None).is_err());
        }
    }

    #[test]
    fn writes_complete_line_style() {
        let mut shape = crate::document::Shape { kind: ShapeKind::Line, ..Default::default() };
        shape.line_style = crate::document::LineStyle {
            dash_style: LineDashStyle::DashDotDot,
            dash_pattern: "5,2,1,2".parse().unwrap(),
            dash_offset: -25.0,
            length_rate: 125.0,
            start_cap: LineCap::Triangle,
            end_cap: LineCap::Square,
            dash_cap: LineCap::Flat,
        };
        let mut value = json!({});
        write_shape(&mut value, &shape, 1920, 1080).unwrap();
        let parameter = &value["ShapeParameter"];
        assert_eq!(parameter["DashStyle"], 4);
        assert_eq!(parameter["DashPattern"], "5,2,1,2");
        assert_eq!(parameter["DashOffset"]["Values"][0]["Value"], -25.0);
        assert_eq!(parameter["LengthRate"]["Values"][0]["Value"], 125.0);
        assert_eq!(parameter["StartCap"], 3);
        assert_eq!(parameter["EndCap"], 1);
        assert_eq!(parameter["DashCap"], 0);
    }

    #[test]
    fn dictionary_roundtrip_keeps_longest_match_and_excludes_frozen_copies() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("dictionary.ymmp")).unwrap();
        let mut project = Project::sample();
        project.tracks.clear();
        project.pronunciation = [
            ("東京".into(), "とうきょう".into()), ("東京駅".into(), "とうきょうえき".into()),
            ("$type".into(), "タイプ".into()),
        ].into();
        project.voice_characters.insert("非公開の話者".into(), crate::document::VoiceProfile::Style(3));
        let path = dir.0.join("editable.ymmp");
        write(&project, &path).unwrap();
        let load = || crate::ymmp::import(&path, &dir.0.join("out.json"));
        let restored = load().unwrap();
        assert_eq!(crate::scenario::spoken_text("東京駅 $type", &restored.pronunciation), "とうきょうえき タイプ");
        let bundle = dir.0.join("frozen.ymmp");
        write_bundle(restored, &bundle).unwrap();
        let frozen: Value = serde_json::from_slice(&fs::read(bundle).unwrap()).unwrap();
        assert!(frozen.get("SVVMPronunciation").is_none());
        assert!(frozen.get("Characters").is_none());
        let mut root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for invalid in [json!([["東京", 1]]), json!([["東京", " "]]), json!([["駅", "えき"], ["駅", "エキ"]])] {
            root["SVVMPronunciation"] = invalid;
            fs::write(&path, root.to_string()).unwrap();
            assert!(load().is_err());
        }
    }

    #[test]
    fn exports_project_settings_and_refuses_typed_passthrough() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-root-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let output = dir.join("root.ymmp");
        let mut project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"root","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,"tracks":[]
        })).unwrap();
        project.selected_timeline_index = 1;
        project.additional_scenes.push(Project {
            title: "Scene 2".into(),
            current_frame: 305,
            grid: crate::timeline_grid::Grid::parse("00:00:00.125 7 3").unwrap(),
            tracks: Vec::new(),
            ..Project::sample()
        });
        project.layout_xml = Some("<layout/>".into());
        project.tool_states = Some(json!({"timeline":{"Title":"Timeline","SavedState":"{}"}}));
        project.characters = Some(json!([{"Name":"Alice"}]));
        project.collapsed_groups = vec!["Group".into()];
        write(&project, &output).unwrap();
        let root: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(root["SelectedTimelineIndex"], 1);
        let restored = crate::ymmp::import(&output, &dir.join("native.json")).unwrap();
        let native: Project = serde_json::from_slice(&serde_json::to_vec(&restored).unwrap()).unwrap();
        assert_eq!(native.additional_scenes[0].current_frame, 305);
        assert_eq!(native.additional_scenes[0].grid, project.additional_scenes[0].grid);
        assert_eq!(native.grid, None);
        assert_eq!(root["LayoutXml"], "<layout/>");
        assert_eq!(root["ToolStates"], project.tool_states.as_ref().unwrap().clone());
        assert_eq!(root["Characters"], project.characters.as_ref().unwrap().clone());
        assert_eq!(root["CollapsedGroups"], json!(["Group"]));

        let tuning = crate::voice::VoiceTuning::from_fields(["1.25", "-0.1", "0.8", ""]).unwrap()
            .with_timing(["0.25", "0.5", "1.25"]).unwrap().with_morphing(["1", "25"]).unwrap();
        project.voice_characters.insert("Alice".into(), crate::document::VoiceProfile::Configured { source: Default::default(),
            style: 3, tuning, portrait: None, defaults: None,
        });
        let profiles = dir.join("profiles.ymmp");
        write(&project, &profiles).unwrap();
        let mut restored = crate::ymmp::import(&profiles, &dir.join("profiles.json")).unwrap();
        assert_eq!(restored.voice_characters["Alice"].settings(), (3, tuning));
        restored.voice_characters.insert("Alice".into(), crate::document::VoiceProfile::Style(7));
        let changed = dir.join("changed.ymmp");
        write(&restored, &changed).unwrap();
        let edited = crate::ymmp::import(&changed, &dir.join("changed.json")).unwrap();
        assert_eq!(edited.voice_characters["Alice"].settings(), (7, Default::default()));

        let mut unsafe_project = project;
        unsafe_project.characters = Some(json!([{"$type":"Untrusted.Type"}]));
        assert!(write(&unsafe_project, &dir.join("unsafe.ymmp")).unwrap_err()
            .contains("Characters contains typed objects"));
        unsafe_project.characters = None;
        unsafe_project.tool_states = Some(json!({
            "timeline":{"Title":"Timeline","SavedState":r#"{"$type":"Untrusted.Type"}"#}
        }));
        assert!(write(&unsafe_project, &dir.join("typed-state.ymmp")).unwrap_err()
            .contains("typed SavedState objects"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn timer_preserves_light_round_and_sharp_borders() {
        let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("timer.ymmp")).unwrap();
        for join in [crate::document::TextBorderJoin::Round, crate::document::TextBorderJoin::MiterOrBevel] {
            let mut project = Project::sample();
            let mut item = crate::document::clip(1, "タイマー", 0, 20, ClipKind::Text);
            item.timer = Some(crate::timer::Timer::default());
            item.text_style = Some(crate::document::TextStyle { font_size: 34, outline_width: 1, border_join: join,
                ..Default::default() });
            project.tracks = vec![crate::document::track(1, "Timer", crate::document::TrackKind::Mixed, vec![item])];
            let path = assets.0.join(format!("{join:?}.ymmp"));
            write(&project, &path).unwrap();
            let restored = crate::ymmp::import(&path, &assets.0.join("native.json")).unwrap();
            let style = restored.tracks[0].clips[0].text_style.as_ref().unwrap();
            assert_eq!((style.border_join, style.outline_width), (join, 1));
        }
    }

    #[test]
    fn caption_paint_layers_survive_ymmp_as_effects_before_user_effects() {
        use crate::document::{ClipEffect, TextStyle, TrackKind};
        let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("paint.ymmp")).unwrap();
        let mut caption = crate::document::clip(1, "字幕", 0, 20, ClipKind::Text);
        caption.text_style = Some(TextStyle {
            outer_outline: Some(Default::default()), drop_shadow: Some(Default::default()), ..Default::default()
        });
        caption.effects = vec![ClipEffect::Invert];
        let mut project = Project::sample();
        project.tracks = vec![crate::document::track(1, "Caption", TrackKind::Text, vec![caption])];
        let path = assets.0.join("paint.ymmp");
        write(&project, &path).unwrap();
        let restored = crate::ymmp::import(&path, &assets.0.join("native.json")).unwrap();
        assert!(matches!(restored.tracks[0].clips[0].effects.as_slice(), [
            ClipEffect::Outline { thickness: 3., .. },
            ClipEffect::Shadow { x: 4., y: 4., blur: 3., color_argb: 0x9900_0000, .. },
            ClipEffect::Invert,
        ]));
    }

    #[test]
    fn exports_sharp_border_styles_without_collapsing_to_round() {
        for (join, width, expected) in [
            ("round", 3, 3),
            ("round", 1, 4),
            ("miter_or_bevel", 3, 5),
            ("miter_or_bevel", 1, 6),
        ] {
            let clip: Clip = serde_json::from_value(json!({
                "id":1,"name":"sharp","start_frame":0,"duration_frames":10,"kind":"text",
                "text_style":{"font_size":42,"outline_width":width,"border_join":join}
            })).unwrap();
            let exported = item(0, &clip, Path::new("test.ymmp"), 30, 1920, 1080, None).unwrap();
            assert_eq!(exported["Style"], expected);
        }
    }

    #[test]
    fn exports_text_decoration_flags() {
        let clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"decorated","start_frame":0,"duration_frames":10,"kind":"text",
            "text_style":{"underline":true,"strikethrough":true}
        })).unwrap();
        let decorated = item(0, &clip, Path::new("test.ymmp"), 30, 1920, 1080, None).unwrap();
        assert_eq!(decorated["Underline"], true);
        assert_eq!(decorated["Strikethrough"], true);

        let plain: Clip = serde_json::from_value(json!({
            "id":2,"name":"plain","start_frame":0,"duration_frames":10,"kind":"text"
        })).unwrap();
        let item = item(0, &plain, Path::new("test.ymmp"), 30, 1920, 1080, None).unwrap();
        assert_eq!(item["Underline"], false);
        assert_eq!(item["Strikethrough"], false);
    }

    #[test]
    fn bundle_media_refuses_overwrite_and_cleans_up_missing_sources() {
        let dir = std::env::temp_dir().join(format!("svvm-bundle-{}-{}", std::process::id(), SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&dir).unwrap();
        let target = dir.join("copy.ymmp");
        let folder = target.with_extension("media");
        fs::create_dir(&folder).unwrap();
        let existing = folder.join("0001.wav");
        fs::write(&existing, b"kept").unwrap();
        let mut project = Project::sample();
        project.tracks[0].clips[0].source = Some(dir.join("missing.wav").to_string_lossy().into_owned());
        assert!(write_bundle(project.clone(), &target).is_err());
        assert_eq!(fs::read(existing).unwrap(), b"kept");
        fs::remove_dir_all(&folder).unwrap();
        assert!(write_bundle(project, &target).is_err());
        assert!(!folder.exists() && !target.exists());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn legacy_fit_image_export_normalizes_scale_and_animation_once() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-fit-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let media = dir.join("still.png");
        fs::write(&media, [
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d,
            b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0,
            0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0b, b'I', b'D', b'A', b'T', 8, 0xd7,
            0x63, 0x60, 0, 2, 0, 0, 5, 0, 1, 0xa5, 0xf6, 0x45, 0x40, 0, 0, 0,
            0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
        ]).unwrap();
        let media = media.canonicalize().unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"legacy-fit","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"image","kind":"mixed","visible":true,"muted":false,
                "clips":[{"id":1,"name":"still","start_frame":0,"duration_frames":10,
                    "source":media.to_str().unwrap(),"kind":"image","scale":0.1,
                    "scale_keyframes":[{"frame":0,"value":50.0},{"frame":10,"value":75.0}]}]}]
        })).unwrap();
        let output = dir.join("legacy-fit.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let item = &saved["Timelines"][0]["Items"][0];
        let values = item["Zoom"]["Values"].as_array().unwrap();
        assert!(values.iter().any(|value| value["Value"] == 54_000.0));
        assert!(values.iter().any(|value| value["Value"] == 81_000.0));

        let mut already_native = project.tracks[0].clips[0].clone();
        apply_fit_image_size(&mut already_native, Some((1, 1)), 1920, 1080).unwrap();
        assert_eq!(already_native.scale, 108.0);
        assert_eq!(already_native.scale_keyframes[0].value, 54_000.0);
        apply_fit_image_size(&mut already_native, Some((1, 1)), 1920, 1080).unwrap();
        assert_eq!(already_native.scale, 108.0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_fit_image_conversion_rejects_missing_dimensions_and_out_of_range_results() {
        let mut clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"still","start_frame":0,"duration_frames":1,"kind":"image",
            "source":"still.png","scale":100.0
        })).unwrap();
        assert!(apply_fit_image_size(&mut clip, None, 1920, 1080).is_err());
        assert!(apply_fit_image_size(&mut clip, Some((0, 1)), 1920, 1080).is_err());
        assert!(apply_fit_image_size(&mut clip, Some((1, 1)), 1920, 1080).is_err());
        clip.scale = 1.0;
        clip.scale_keyframes.push(svvm_core::animation::Keyframe {
            frame: 0,
            value: 100.0,
            interpolation: svvm_core::animation::InterpolationMode::Linear,
        });
        assert!(apply_fit_image_size(&mut clip, Some((1, 1)), 1920, 1080).is_err());
    }

    #[test]
    fn roundtrips_shape_clips_as_canonical_static_shape_items() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-shapes-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"shapes","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"shapes","kind":"mixed","visible":true,"muted":false,
                "clips":[
                    {"id":1,"name":"rect","start_frame":0,"duration_frames":10,"kind":"image",
                     "shape":{"kind":"rectangle","width":120.0,"height":60.0,"round":12.0,"color_argb":0x8044_5566u32,"stroke_thickness":23.5},
                     "position_x":30.0,"fade":{"in_seconds":0.5,"out_seconds":0.0}},
                    {"id":2,"name":"ellipse","start_frame":10,"duration_frames":10,"kind":"image",
                     "shape":{"kind":"ellipse","width":80.0,"height":40.0,"round":0.0,"color_argb":0xffcc_ccccu32}},
                    {"id":3,"name":"star","start_frame":20,"duration_frames":10,"kind":"image",
                     "shape":{"kind":"star","width":120.0,"height":60.0,"round":8.0,"color_argb":0xff11_2233u32,
                              "star_inflation":65.0,"star_round_target":"inner_only"}},
                    {"id":4,"name":"line","start_frame":30,"duration_frames":10,"kind":"image",
                     "shape":{"kind":"line","width":220.0,"height":40.0,"round":0.0,"color_argb":0xffff_ffffu32,
                              "line_thickness":3.5,"line_style":{"dash_style":"custom","dash_pattern":"2,1,0,1",
                              "length_rate":80.0,"dash_offset":-12.5,"start_cap":"square","end_cap":"flat","dash_cap":"triangle"}}},
                     {"id":5,"name":"concentration","start_frame":40,"duration_frames":10,"kind":"image",
                     "shape":{"kind":"concentration_line","width":300.0,"height":300.0,"round":0.0,"color_argb":0xff11_2233u32,
                              "concentration":{"density":55.0,"thickness":2.0,"length":70.0,"center_width":15.0,"speed":35.0}}}
                 ]}
            ]
        })).unwrap();
        let output = dir.join("shapes.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items.len(), 5);
        assert_eq!(items[0]["$type"], SHAPE_ITEM);
        assert_eq!(items[0]["ShapeType2"], "YukkuriMovieMaker.Shape.QuadrilateralShapePlugin, YukkuriMovieMaker");
        assert_eq!(items[0]["ShapeParameter"]["SizeMode"], "WidthHeight");
        assert_eq!(items[0]["ShapeParameter"]["Width"]["Values"][0]["Value"], 120.0);
        assert_eq!(items[0]["ShapeParameter"]["StrokeThickness"]["Values"][0]["Value"], 23.5);
        assert_eq!(items[0]["ShapeParameter"]["Brush"]["Parameter"]["Color"], "#80445566");
        assert_eq!(items[1]["ShapeType2"], "YukkuriMovieMaker.Shape.CircleShapePlugin, YukkuriMovieMaker");
        assert!(items[1]["ShapeParameter"].get("Round").is_none());
        assert_eq!(items[2]["ShapeType2"], "YukkuriMovieMaker.Shape.StarShapePlugin, YukkuriMovieMaker");
        assert_eq!(items[2]["ShapeParameter"]["InflationRatio"]["Values"][0]["Value"], 65.0);
        assert_eq!(items[2]["ShapeParameter"]["CornerRoundTarget"], 2);
        assert_eq!(items[3]["ShapeParameter"]["DashPattern"], "2,1,0,1");
        assert_eq!(items[4]["ShapeType2"], "YukkuriMovieMaker.Shape.ConcentrationLineShapePlugin, YukkuriMovieMaker");
        assert_eq!(items[4]["ShapeParameter"]["Size"]["Values"][0]["Value"], 300.0);
        assert_eq!(items[4]["ShapeParameter"]["Density"]["Values"][0]["Value"], 55.0);
        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        for (index, original) in project.tracks[0].clips.iter().enumerate() {
            assert_eq!(imported.tracks[0].clips[index].shape, original.shape);
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn roundtrips_animated_line_channels_on_shapes_and_masks() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-line-animation-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let keys = json!([{"frame":0,"value":12.0},{"frame":8,"value":24.0}]);
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"line animation","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"lines","kind":"video","visible":true,"muted":false,
                "clips":[
                    {"id":1,"name":"line","start_frame":0,"duration_frames":10,"kind":"image",
                     "shape":{"kind":"line","width":220.0,"height":40.0,"round":0.0,"color_argb":4294967295u32,
                              "line_thickness":3.5,"line_style":{"length_rate":80.0,"dash_offset":-12.5}},
                     "line_length_rate_keyframes":[{"frame":0,"value":40.0},{"frame":8,"value":60.0}],
                     "line_dash_offset_keyframes":[{"frame":0,"value":-10.0},{"frame":8,"value":20.0}],
                     "line_thickness_keyframes":keys},
                    {"id":2,"name":"mask","start_frame":10,"duration_frames":10,"kind":"image",
                     "layer_item":{"type":"effect","mask":{"kind":"line","width":100.0,"height":50.0,"round":0.0,
                         "color_argb":4294967295u32,"line_thickness":2.0,"line_style":{"length_rate":70.0,"dash_offset":-5.0}},
                        "invert":false,"blur":0.0},
                     "line_path":{"kind":"cubic_bezier","points":[
                        {"values":[-40,0,35,4,12],"channels":[[],[{"frame":10,"value":0},{"frame":18,"value":22},{"frame":20,"value":17}],[],[],[]]},
                        {"values":[70,10,55,20,5]}]},
                     "line_length_rate_keyframes":[{"frame":10,"value":30.0},{"frame":18,"value":50.0}],
                     "line_dash_offset_keyframes":[{"frame":10,"value":-25.0},{"frame":18,"value":15.0}],
                     "line_thickness_keyframes":[{"frame":10,"value":12.0},{"frame":18,"value":24.0}]}
                ]}
            ]
        })).unwrap();
        let output = dir.join("lines.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let line_params = &saved["Timelines"][0]["Items"][0]["ShapeParameter"];
        assert_eq!(line_params["Points"][0]["X"]["Values"][0]["Value"], -110.);
        assert_eq!(line_params["Points"][1]["X"]["Values"][0]["Value"], 110.);
        assert_eq!(line_params["LengthRate"]["Values"][0]["Value"], 40.0);
        assert_eq!(line_params["DashOffset"]["Values"][0]["Value"], -10.0);
        assert_eq!(line_params["Thickness"]["Values"][0]["Value"], 12.0);
        let mask_params = &saved["Timelines"][0]["Items"][1]["ShapeParameter"];
        assert_eq!(mask_params["Points"][0]["$type"], "YukkuriMovieMaker.Shape.CubicBezierLineShapePoint, YukkuriMovieMaker");
        assert_eq!(mask_params["LengthRate"]["Values"][0]["Value"], 30.0);
        assert_eq!(mask_params["DashOffset"]["Values"][0]["Value"], -25.0);
        assert_eq!(mask_params["Thickness"]["Values"][0]["Value"], 12.0);
        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        for index in 0..2 {
            let actual = &imported.tracks[0].clips[index];
            let expected = &project.tracks[0].clips[index];
            assert_eq!(actual.line_length_rate_keyframes.iter().map(|key| key.value).take(expected.line_length_rate_keyframes.len()).collect::<Vec<_>>(),
                expected.line_length_rate_keyframes.iter().map(|key| key.value).collect::<Vec<_>>());
            assert_eq!(actual.line_dash_offset_keyframes.iter().map(|key| key.value).take(expected.line_dash_offset_keyframes.len()).collect::<Vec<_>>(),
                expected.line_dash_offset_keyframes.iter().map(|key| key.value).collect::<Vec<_>>());
            assert_eq!(actual.line_thickness_keyframes.iter().map(|key| key.value).take(expected.line_thickness_keyframes.len()).collect::<Vec<_>>(),
                expected.line_thickness_keyframes.iter().map(|key| key.value).collect::<Vec<_>>());
            assert_eq!(actual.line_path, expected.line_path);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exports_background_shape_with_canvas_sized_stroke_only() {
        let clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"background","start_frame":0,"duration_frames":1,"kind":"image",
            "shape":{"kind":"background","width":100.0,"height":100.0,"round":0.0,"color_argb":0x80445566u32}
        })).unwrap();
        let value = item(0, &clip, Path::new("."), 30, 10000, 8000, None).unwrap();
        let parameter = &value["ShapeParameter"];
        assert_eq!(value["ShapeType2"], "YukkuriMovieMaker.Shape.BackgroundShapePlugin, YukkuriMovieMaker");
        assert_eq!(parameter["$type"], "YukkuriMovieMaker.Project.Items.BackgroundShapeParameter, YukkuriMovieMaker");
        assert_eq!(parameter["StrokeThickness"]["Values"][0]["Value"], 4001.0);
        assert_eq!(parameter["Brush"]["Parameter"]["Color"], "#80445566");
        for key in ["SizeMode", "Width", "Height", "Round", "Size", "AspectRate"] {
            assert!(parameter.get(key).is_none());
        }
    }

    #[test]
    fn identifies_unsupported_concentration_shape_setting() {
        let shape = crate::document::Shape {
            kind: ShapeKind::ConcentrationLine,
            width: 300.0,
            height: 200.0,
            ..Default::default()
        };
        let mut value = json!({});
        assert_eq!(
            write_shape(&mut value, &shape, 1920, 1080).unwrap_err(),
            "unsupported concentration-line shape setting: height (concentration lines must be square)"
        );
    }

    use crate::document::Clip;
    #[test]
    fn native_character_defaults_roundtrip_without_svvm_metadata() {
        use crate::document::{ClipEffect, VoiceLine, clip};
        let temp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("native-character.ymmp")).unwrap();
        let input = temp.0.join("original.ymmp");
        let output = temp.0.join("export.ymmp");
        let native = temp.0.join("project.json");
        let effect = json!({"$type":"YukkuriMovieMaker.Project.Effects.InvertEffect, YukkuriMovieMaker"});
        let root = json!({
            "Characters":[{
                "Name":"A", "Voice":{"API":"voicevox","Arg":"3"},
                "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":3},
                "VoiceItemLength":40,"VoiceItemKeyFrames":{"Frames":[10]},
                "PlaybackRate":150, "PlaybackRateAudioProcessingMode":"Sola", "IsJimakuLocked":true,
                "Volume":{"AnimationType":1,"Values":[{"Value":10},{"Value":60},{"Value":90}]},
                "Pan":-20, "VoiceFadeIn":0.25, "EchoIsEnabled":true, "EchoInterval":0.2, "EchoAttenuation":45,
                "JimakuLength":20, "JimakuKeyFrames":{"Frames":[10]}, "Font":"メイリオ", "FontSize":40,
                "Style":0, "IsJimakuVisible":false, "JimakuFadeOut":0.5, "JimakuVideoEffects":[effect],
                "X":{"AnimationType":1,"Values":[{"Value":10},{"Value":20},{"Value":40}]},
                "TachieFaceLength":30, "TachieFaceKeyFrames":{"Frames":[15]},
                "TachieDefaultFaceParameter":{"$type":"YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie","Face":"eye.png"},
                "TachieDefaultFaceEffects":[effect]
            }],
            "Timelines":[{"VideoInfo":{"Width":1280,"Height":720,"FPS":30},"Items":[]}]
        });
        let mut with_line = root.clone();
        with_line["Timelines"][0]["Items"] = json!([{
            "$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker",
            "CharacterName":"A","Serif":"line","Frame":100,"Length":80,"Layer":0,
            "KeyFrames":{"Frames":[5,15]},"JimakuVisibility":1,
            "VoiceParameter":root["Characters"][0]["VoiceParameter"]
        }]);
        fs::write(temp.0.join("eye.png"), b"fixture").unwrap();
        fs::write(&input, with_line.to_string()).unwrap();
        let imported = crate::ymmp::import(&input, &native).unwrap();
        let inherited = imported.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.is_caption()).unwrap();
        assert_eq!(inherited.shared_keyframes, [140]);
        assert_eq!(inherited.position_x_keyframes[1].frame, 140);
        assert!(!inherited.hidden);
        fs::write(&input, root.to_string()).unwrap();
        let project = crate::ymmp::import(&input, &native).unwrap();
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let character = &saved["Characters"][0];
        assert!(character.get("SVVMDialogueDefaults").is_none());
        assert_eq!(character["VoiceItemKeyFrames"]["Frames"], json!([10]));
        assert_eq!(character["JimakuLength"], 20);
        assert_eq!(character["TachieFaceLength"], 30);
        assert_eq!(character["TachieDefaultFaceParameter"]["Face"], format!("{PORTABLE_ROOT}eye.png"));
        let restored = crate::ymmp::import(&output, &native).unwrap();
        let mut audio = clip(1, "audio", 100, 80, ClipKind::Audio);
        audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "new".into(), spoken_text: "new".into(),
        custom_reading: false, custom_style: false, timed_duration: None,
        custom_tuning: Default::default(), tuning: None, pronounce: None });
        let mut text = clip(2, "new", 100, 80, ClipKind::Text);
        restored.voice_characters["A"].defaults().unwrap().apply(&mut audio, &mut text, true).unwrap();
        assert_eq!((audio.volume_keyframes[1].frame, audio.volume_keyframes[1].value), (120, 60.));
        assert_eq!((audio.sound.pan, audio.echo.enabled, audio.fade.in_seconds), (-20., true, 0.25));
        assert_eq!((audio.playback.percent, audio.playback.preserve_pitch), (150., true));
        assert!(text.preview_locked);
        audio.voice.as_mut().unwrap().timed_duration = Some(80);
        audio.playback.percent = 175.;
        restored.voice_characters["A"].defaults().unwrap().apply(&mut audio, &mut text, true).unwrap();
        assert_eq!(audio.playback.percent, 175.);
        assert!(text.hidden);
        assert_eq!((text.position_x_keyframes[1].frame, text.position_x_keyframes[1].value), (140, 20.));
        assert_eq!((text.fade.out_seconds, text.text_style.unwrap().font_size), (0.5, 40));
        assert_eq!(text.effects, [ClipEffect::Invert]);
        assert_eq!(audio.shared_keyframes, [120, 140]);
        let face = audio.voice_face.unwrap();
        assert_eq!(face.source.as_deref(), temp.0.join("eye.png").canonicalize().unwrap().to_str());
        assert_eq!(face.effects, [ClipEffect::Invert]);
    }

    #[test]
    fn portrait_profile_follows_moved_project_and_rejects_escaping_assets() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("profile.ymmp")).unwrap();
        let base = dir.0.join("original");
        let folder = base.join("立ち絵");
        fs::create_dir_all(&folder).unwrap();
        for file in ["closed.png", "open.png"] { fs::write(folder.join(file), b"fixture").unwrap(); }
        let mut project = Project::sample();
        project.tracks.clear();
        let mut defaults = crate::voice_defaults::Defaults::default();
        let mut voice = crate::document::clip(1, "voice", 0, 30, ClipKind::Audio);
        voice.voice = Some(crate::document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
            custom_reading: false, custom_style: false, timed_duration: None,
            custom_tuning: Default::default(), tuning: None,
        });
        voice.voice_face = Some(Box::new(crate::document::VoiceFace {
            source: Some(folder.join("open.png").to_string_lossy().into_owned()),
            effects: vec![crate::document::ClipEffect::Grayscale],
        }));
        defaults.capture(crate::voice_defaults::Part::Face, &voice).unwrap();
        project.voice_characters.insert("A".into(), crate::document::VoiceProfile::Configured { source: Default::default(),
            style: 3, tuning: Default::default(), portrait: Some(folder.to_str().unwrap().into()),
            defaults: Some(Box::new(defaults)),
        });
        write(&project, &base.join("edit.ymmp")).unwrap();
        let moved = dir.0.join("moved");
        fs::rename(base, &moved).unwrap();
        let path = moved.join("edit.ymmp");
        let load = || crate::ymmp::import(&path, &moved.join("out.json"));
        let mut restored = load().unwrap();
        let target = moved.join("立ち絵").canonicalize().unwrap();
        assert_eq!(restored.voice_characters["A"].portrait(), target.to_str());
        voice.voice_face = None;
        let mut caption = crate::document::clip(2, "声", 0, 30, ClipKind::Text);
        restored.voice_characters["A"].defaults().unwrap().apply(&mut voice, &mut caption, true).unwrap();
        let face = voice.voice_face.unwrap();
        assert_eq!(face.source.as_deref(), target.join("open.png").to_str());
        assert_eq!(face.effects, [crate::document::ClipEffect::Monocolorization {
            color_argb: 0xffff_ffff, strength: 100., keep_brightness: true,
        }]);
        restored.voice_characters.insert("A".into(), crate::document::VoiceProfile::Style(3));
        let cleared = moved.join("cleared.ymmp");
        write(&restored, &cleared).unwrap();
        let reset = crate::ymmp::import(&cleared, &moved.join("out.json")).unwrap();
        assert_eq!(reset.voice_characters["A"].portrait(), None);
        assert!(reset.voice_characters["A"].defaults().is_none());
        #[cfg(unix)]
        {
            let outside = dir.0.join("open.png");
            fs::rename(target.join("open.png"), &outside).unwrap();
            std::os::unix::fs::symlink(outside, target.join("open.png")).unwrap();
            assert!(load().is_err());

            fs::write(target.join("a-outside.png"), b"fixture").unwrap();
            std::os::unix::fs::symlink(target.join("a-outside.png"), target.join("a.png")).unwrap();
            assert!(load().is_err());
            fs::remove_file(target.join("a.png")).unwrap();
        }
        let mut root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        root["Characters"][0]["SVVMPortraitSource"] = json!("../closed.png");
        fs::write(&path, root.to_string()).unwrap();
        assert!(load().unwrap_err().contains("escapes"));
    }

    #[test]
    fn linked_portrait_roundtrip_keeps_mouth_and_blink_runs_editable() {
        use crate::document::{Track, VoiceLine, clip};
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("poses.ymmp")).unwrap();
        let mut project = Project::sample();
        project.tracks = (1..=3).map(Track::empty_layer).collect();
        let mut audio = clip(1, "voice", 0, 20, ClipKind::Audio);
        audio.group_id = Some(1);
        audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
        custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None });
        project.tracks[0].clips.push(audio);
        let mut caption = clip(2, "声", 0, 20, ClipKind::Text);
        caption.group_id = Some(1);
        project.tracks[1].clips.push(caption);
        for (index, (name, file)) in [
            ("Mouth closed", "closed.gif"), ("Mouth open", "open.png"),
            ("Blink (mouth open)", "blink-open.apng"), ("Blink (mouth closed)", "blink-closed.png"),
            ("Mouth a", "a.gif"), ("Mouth i", "open.png"),
            ("Decoration", "open.png"),
        ].into_iter().enumerate() {
            let source = dir.0.join(file);
            fs::write(&source, b"fixture").unwrap();
            let mut pose = clip(index as u64 + 3, name, index as u64 * 5, 5, ClipKind::Image);
            pose.native_image_size = true;
            pose.source = Some(source.to_str().unwrap().into());
            pose.group_id = Some(1);
            project.tracks[2].clips.push(pose);
        }
        let path = dir.0.join("poses.ymmp");
        write(&project, &path).unwrap();
        let restored = crate::ymmp::import(&path, &dir.0.join("out.json")).unwrap();
        let poses = &restored.tracks[2].clips;
        let run = crate::clip_selection::portrait_run(&restored, poses[1].id).unwrap();
        assert_eq!(run.len(), 6);
        assert_eq!(poses[4].name, "Mouth a");
        assert_eq!(poses[5].name, "Mouth i");
        assert!(!crate::regenerate::generated_pose(poses.last().unwrap()));
        let voice = restored.tracks[0].clips[0].id;
        assert_eq!(crate::regenerate::portrait_voice_id(&restored, &poses[2]), Some(voice));
        assert!(crate::regenerate::portrait_info(&restored, voice).unwrap().1);

        #[cfg(unix)]
        {
            let vowel = dir.0.join("a.gif");
            fs::rename(&vowel, dir.0.join("a-original.png")).unwrap();
            std::os::unix::fs::symlink(dir.0.join("open.png"), &vowel).unwrap();
            assert!(write(&project, &dir.0.join("symlink.ymmp")).is_err());
            assert!(crate::ymmp::import(&path, &dir.0.join("symlink.json")).is_err());
            fs::remove_file(&vowel).unwrap();
            fs::rename(dir.0.join("a-original.png"), vowel).unwrap();
        }

        for pose in &mut project.tracks[2].clips[..4] {
            let source = dir.0.join(format!("表情{}.png", pose.id));
            fs::write(&source, b"fixture").unwrap();
            pose.source = Some(source.to_string_lossy().into_owned());
            pose.manual_pose = true;
        }
        let path = dir.0.join("manual.ymmp");
        write(&project, &path).unwrap();
        let restored = crate::ymmp::import(&path, &dir.0.join("manual.json")).unwrap();
        let poses = &restored.tracks[2].clips;
        let run = crate::clip_selection::portrait_run(&restored, poses[1].id).unwrap();
        assert_eq!(run.len(), 4);
        assert!(run.iter().all(|pose| pose.manual_pose));
        assert!(!crate::regenerate::generated_pose(poses.last().unwrap()));
        assert!(crate::regenerate::retake_sources(&restored, restored.tracks[0].clips[0].id).is_err());
    }

    #[test]
    fn roundtrips_voice_face_parameters_and_effects() {
        use crate::document::{ClipEffect, Track, VoiceLine};
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-voice-face-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let face_path = dir.join("happy.png");
        fs::write(&face_path, b"face").unwrap();
        let face_path = face_path.canonicalize().unwrap();
        let effects = vec![ClipEffect::AnimatedGaussianBlur {
            keys: vec![
                Keyframe { frame: 20, value: 2., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 25, value: 80., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 30, value: 40., interpolation: InterpolationMode::Linear },
            ],
            hard_border: true,
        }];
        let mut voice = crate::document::clip(1, "voice", 20, 10, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: "Character".into(), speaker: 3, text: "hello".into(), spoken_text: "hello".into(),
        custom_reading: false, custom_style: false, timed_duration: None,
        custom_tuning: Default::default(), tuning: None, pronounce: None });
        voice.voice_face = Some(Box::new(crate::document::VoiceFace {
            source: Some(face_path.to_string_lossy().into_owned()),
            effects: effects.clone(),
        }));
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1)];
        project.tracks[0].clips.push(voice);
        let output = dir.join("voice-face.ymmp");
        write(&project, &output).unwrap();

        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let item = &saved["Timelines"][0]["Items"][0];
        assert_eq!(item["TachieFaceParameter"]["$type"],
            "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie");
        assert_eq!(item["TachieFaceParameter"]["Face"], format!(
            "{PORTABLE_ROOT}happy.png"
        ));
        assert_eq!(item["TachieFaceEffects"][0]["$type"],
            "YukkuriMovieMaker.Project.Effects.GaussianBlurEffect, YukkuriMovieMaker");
        assert_eq!(item["TachieFaceEffects"][0]["Blur"]["Values"],
            json!([{"Value":2.0},{"Value":80.0},{"Value":40.0}]));
        assert_eq!(item["KeyFrames"]["Frames"], json!([5]));
        assert!(item.get("VideoEffects").is_none());
        assert!(item.get("AudioEffects").is_none());

        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        let imported = imported.tracks[0].clips[0].voice_face.as_ref().unwrap();
        assert_eq!(imported.source.as_deref(), Some(face_path.to_str().unwrap()));
        assert_eq!(imported.effects, effects);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn linked_voice_roundtrips_custom_caption_without_duplicating_edited_text() {
        use crate::document::{Track, VoiceLine, clip};
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("caption.ymmp")).unwrap();
        let mut project = Project::sample();
        let mut audio = clip(1, "voice", 0, 30, ClipKind::Audio);
        audio.group_id = Some(2);
        audio.shared_keyframes = vec![10];
        audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "こえ".into(),
        custom_reading: true, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None });
        let mut caption = clip(2, "声", 0, 30, ClipKind::Text);
        caption.group_id = audio.group_id;
        caption.position_y = 210.;
        caption.depth.z = -5.0;
        caption.z_keyframes = [
            svvm_core::animation::Keyframe { frame: 0, value: -5.0, interpolation: Default::default() },
            svvm_core::animation::Keyframe { frame: 10, value: 5.0, interpolation: Default::default() },
            svvm_core::animation::Keyframe { frame: 30, value: 15.0, interpolation: Default::default() },
        ].to_vec();
        caption.fade.in_seconds = 0.2;
        caption.text_style = Some(crate::caption_layout::dialogue_style("声", 1280, 720));
        audio.depth = crate::document::ClipDepth { z: 7.0, ordered: true };
        audio.z_keyframes = vec![
            svvm_core::animation::Keyframe { frame: 0, value: 7.0, interpolation: Default::default() },
            svvm_core::animation::Keyframe { frame: 30, value: 14.0, interpolation: Default::default() },
        ];
        audio.clipping = true;
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
        project.tracks[0].clips.push(audio.clone());
        project.tracks[1].clips.push(caption);
        for (file, text, hidden, count) in [
            ("same.ymmp", "声", false, 1), ("hidden.ymmp", "声", true, 1),
            ("changed.ymmp", "字幕だけ変更", false, 1),
            ("hidden-changed.ymmp", "変更後", true, 1),
            ("blank.ymmp", " ", false, 2),
            ("pinned.ymmp", "声", false, 1),
        ] {
            let spoken = if file == "pinned.ymmp" { "声" } else { "こえ" };
            project.tracks[0].clips[0].voice.as_mut().unwrap().spoken_text = spoken.into();
            project.tracks[1].clips[0].name = text.into();
            project.tracks[1].clips[0].hidden = hidden;
            let path = dir.0.join(file);
            write(&project, &path).unwrap();
            let root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let items = root["Timelines"][0]["Items"].as_array().unwrap();
            assert_eq!(items.len(), count);
            assert_eq!(items[0]["Serif"], if count == 1 { text } else { "声" });
            assert_eq!(items[0]["IsZOrderEnabled"], true);
            assert_eq!(items[0]["IsClippingWithObjectAbove"], true);
            let z_values = items[0]["Z"]["Values"].as_array().unwrap().iter()
                .map(|value| value["Value"].as_f64().unwrap()).collect::<Vec<_>>();
            assert_eq!(z_values.len(), 3);
            for (actual, expected) in z_values.into_iter().zip([7.0, 28.0 / 3.0, 14.0]) {
                assert!((actual - expected).abs() < 1e-5);
            }
            assert_eq!(items[0]["Hatsuon"], spoken);
            if count == 1 {
                assert_eq!(items[0]["JimakuVisibility"], if hidden { 2 } else { 3 });
                assert_eq!(items[0]["JimakuY"]["Values"][0]["Value"], 210.);
                assert_eq!(items[0]["JimakuZ"]["Values"].as_array().unwrap().iter()
                    .map(|value| value["Value"].as_f64().unwrap()).collect::<Vec<_>>(), [-5.0, 5.0, 15.0]);
                assert_eq!(items[0]["JimakuFadeIn"].as_f64().unwrap() as f32, 0.2);
            }
            let restored = crate::ymmp::import(&path, &dir.0.join("out.json")).unwrap();
            assert_eq!(restored.tracks.len(), 2);
            let restored_caption = &restored.tracks[1].clips[0];
            assert_eq!(restored_caption.name, text);
            assert_eq!(restored_caption.hidden, hidden);
            assert!(!restored.tracks[0].clips[0].hidden);
            let line = restored.tracks[0].clips[0].voice.as_ref().unwrap();
            assert_eq!((line.text.as_str(), line.spoken_text.as_str(), line.custom_reading), ("声", spoken, true));
            assert_eq!(restored_caption.position_y, 210.);
            assert_eq!(restored_caption.z_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
                [(0, -5.0), (10, 5.0), (30, 15.0)]);
            assert_eq!(restored_caption.fade.in_seconds, 0.2);
            assert_eq!(restored_caption.group_id, restored.tracks[0].clips[0].group_id);
            assert_eq!(restored.tracks[0].clips[0].depth, audio.depth);
            let restored_z = &restored.tracks[0].clips[0].z_keyframes;
            assert_eq!(restored_z.len(), 3);
            for (actual, expected) in restored_z.iter().zip([(0, 7.0), (10, 28.0 / 3.0), (30, 14.0)]) {
                assert_eq!(actual.frame, expected.0);
                assert!((actual.value - expected.1).abs() < 1e-5);
            }
            assert!(restored.tracks[0].clips[0].clipping);
        }
    }

    #[test]
    fn voice_items_export_echo_values_and_reject_invalid_ranges() {
        let mut clip = crate::document::clip(1, "voice", 0, 10, ClipKind::Audio);
        clip.voice = Some(crate::document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "speaker".into(),
            speaker: 1,
            text: "hello".into(),
            spoken_text: "hello".into(),
            custom_reading: false,
            custom_style: false,
            timed_duration: None,
            custom_tuning: Default::default(),
            tuning: None,
        });
        clip.echo = crate::document::ClipEcho { enabled: false, interval: 0.0, attenuation: 90.0 };
        clip.depth = crate::document::ClipDepth { z: 10.0, ordered: true };
        clip.z_keyframes = vec![
            svvm_core::animation::Keyframe { frame: 0, value: 10.0, interpolation: Default::default() },
            svvm_core::animation::Keyframe { frame: 10, value: 20.0, interpolation: Default::default() },
        ];
        clip.clipping = true;
        let saved = item(0, &clip, Path::new("."), 30, 1920, 1080, None).unwrap();
        assert_eq!(saved["$type"], voice::ITEM_TYPE);
        assert_eq!(saved["EchoIsEnabled"], false);
        assert_eq!(saved["EchoInterval"], 0.0);
        assert_eq!(saved["EchoAttenuation"], 90.0);
        assert_eq!(saved["IsZOrderEnabled"], true);
        assert_eq!(saved["IsClippingWithObjectAbove"], true);
        assert_eq!(saved["Z"]["Values"].as_array().unwrap().iter()
            .map(|value| value["Value"].as_f64().unwrap()).collect::<Vec<_>>(), [10.0, 20.0]);
        clip.echo.attenuation = 90.1;
        assert!(item(0, &clip, Path::new("."), 30, 1920, 1080, None).unwrap_err().contains("Echo"));
    }

    #[test]
    fn scene_playback_export_roundtrips_rate_pitch_offset_and_loop() {
        let mut clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"scene","start_frame":0,"duration_frames":40,"kind":"video",
            "scene_ref":1,"source_start_frame":15,
            "playback":{"percent":87.5,"preserve_pitch":true,"looped":true}
        })).unwrap();
        let value = item(0, &clip, Path::new("."), 30, 1920, 1080, None).unwrap();
        assert_eq!(value["$type"], SCENE_ITEM);
        assert_eq!(value["IsLooped"], true);
        assert_eq!(value["PlaybackRate2"]["Values"][0]["Value"], 87.5);
        assert_eq!(value["PlaybackRateAudioProcessingMode"], 1);
        assert_eq!(value["ContentOffset"], "00:00:00.5000000");
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("scene-rate.ymmp")).unwrap();
        let mut project = Project::sample();
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        project.tracks = vec![crate::document::Track::empty_layer(1)];
        project.additional_scenes.push(project.clone());
        project.tracks[0].clips.push(clip.clone());
        let output = dir.0.join("speed.ymmp");
        write(&project, &output).unwrap();
        let imported = crate::ymmp::import(&output, &dir.0.join("roundtrip.svvm")).unwrap();
        let restored = &imported.tracks[0].clips[0];
        assert_eq!(restored.playback, clip.playback);
        assert_eq!(restored.source_start_frame, 15);

        clip.playback.percent = 0.0;
        let frozen = item(0, &clip, Path::new("."), 30, 1920, 1080, None).unwrap();
        assert_eq!(frozen["PlaybackRate2"]["Values"][0]["Value"], 0.);
        project.tracks[0].clips[0].playback.percent = -100.;
        let output = dir.0.join("reverse.ymmp");
        write(&project, &output).unwrap();
        let imported = crate::ymmp::import(&output, &dir.0.join("reverse.svvm")).unwrap();
        assert_eq!(imported.tracks[0].clips[0].playback.percent, -100.);
    }
    #[test]
    fn roundtrips_static_and_animated_clip_audio() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-audio-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("audio.wav"), b"fixture").unwrap();
        let source = dir.join("audio.wav").canonicalize().unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"audio","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "audio_sample_rate":44100,
            "tracks":[{"id":1,"name":"audio","kind":"audio","visible":true,"muted":false,
                "clips":[
                    {"id":1,"name":"unity","start_frame":0,"duration_frames":10,"kind":"audio","source":source},
                    {"id":2,"name":"panned","start_frame":10,"duration_frames":10,"kind":"audio",
                     "source":source,"waveform_enabled":true,"preview_locked":true,"sound":{"volume":37.5,"pan":-25.25},
                     "depth":{"z":125.0,"ordered":true},"clipping":true,
                     "z_keyframes":[
                        {"frame":10,"value":125.0},{"frame":15,"value":250.0},{"frame":20,"value":375.0}],
                     "volume_keyframes":[
                        {"frame":10,"value":37.5},{"frame":15,"value":60.0},{"frame":20,"value":80.0}],
                     "pan_keyframes":[
                        {"frame":10,"value":-25.25},{"frame":15,"value":0.0},{"frame":20,"value":25.25}]}
                ]}]
        })).unwrap();
        let output = dir.join("audio.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(saved["Timelines"][0]["VideoInfo"]["Hz"], 44_100);
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items[0]["Volume"]["Values"][0]["Value"], 100.0);
        assert_eq!(items[0]["IsLooped"], false);
        assert_eq!(items[1]["IsLooped"], false);
        assert_eq!(items[0]["IsWaveformEnabled"], false);
        assert_eq!(items[1]["IsWaveformEnabled"], true);
        assert!(items[0].get("IsLocked").is_none());
        assert_eq!(items[1]["IsLocked"], true);
        assert!(items[0].get("Pan").is_none());
        assert_eq!(items[1]["Volume"]["Values"].as_array().unwrap().iter()
            .map(|value| value["Value"].as_f64().unwrap()).collect::<Vec<_>>(), [37.5, 60.0, 80.0]);
        assert_eq!(items[1]["Pan"]["Values"].as_array().unwrap().iter()
            .map(|value| value["Value"].as_f64().unwrap()).collect::<Vec<_>>(), [-25.25, 0.0, 25.25]);
        assert_eq!(items[1]["IsZOrderEnabled"], true);
        assert_eq!(items[1]["IsClippingWithObjectAbove"], true);
        assert_eq!(items[1]["Z"]["Values"].as_array().unwrap().iter()
            .map(|value| value["Value"].as_f64().unwrap()).collect::<Vec<_>>(), [125.0, 250.0, 375.0]);
        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        assert_eq!(imported.audio_sample_rate, 44_100);
        assert!(!imported.tracks[0].clips[0].waveform_enabled);
        assert!(imported.tracks[0].clips[1].waveform_enabled);
        assert!(!imported.tracks[0].clips[0].preview_locked);
        assert!(imported.tracks[0].clips[1].preview_locked);
        assert_eq!(imported.tracks[0].clips.iter().map(|clip| clip.sound).collect::<Vec<_>>(),
            project.tracks[0].clips.iter().map(|clip| clip.sound).collect::<Vec<_>>());
        assert_eq!(imported.tracks[0].clips[1].volume_keyframes, project.tracks[0].clips[1].volume_keyframes);
        assert_eq!(imported.tracks[0].clips[1].pan_keyframes, project.tracks[0].clips[1].pan_keyframes);
        assert_eq!(imported.tracks[0].clips[1].depth, project.tracks[0].clips[1].depth);
        assert_eq!(imported.tracks[0].clips[1].z_keyframes, project.tracks[0].clips[1].z_keyframes);
        assert!(imported.tracks[0].clips[1].clipping);
        fs::remove_dir_all(dir).unwrap();
    }


    #[test]
    fn roundtrips_animated_z_position() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-z-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let mut project = Project::sample();
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        project.tracks = vec![crate::document::Track::empty_layer(1)];
        let clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"z","start_frame":0,"duration_frames":10,"kind":"text",
            "z_keyframes":[
                {"frame":0,"value":-10.0,"interpolation":"linear"},
                {"frame":5,"value":20.0,"interpolation":"linear"},
                {"frame":10,"value":40.0,"interpolation":"linear"}
            ]
        })).unwrap();
        project.tracks[0].clips.push(clip);
        let output = dir.join("z.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let item = &saved["Timelines"][0]["Items"][0];
        assert_eq!(item["KeyFrames"]["Frames"], json!([5]));
        assert_eq!(item["Z"]["Values"].as_array().unwrap().iter()
            .map(|value| value["Value"].as_f64().unwrap()).collect::<Vec<_>>(), [-10.0, 20.0, 40.0]);
        let restored = crate::ymmp::import(&output, &dir.join("z.svvm")).unwrap();
        assert_eq!(restored.tracks[0].clips[0].z_keyframes.iter()
            .map(|key| (key.frame, key.value)).collect::<Vec<_>>(), [(0, -10.0), (5, 20.0), (10, 40.0)]);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn exports_only_set_clip_details() {
        let mut clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"hello","start_frame":0,"duration_frames":1,
            "source":null,"kind":"text","hidden":true,"always_on_top":true,
            "depth":{"z":125.5,"ordered":true},
            "depth_test":true,"unlit":true,
            "clipping":true,"flip_horizontal":true,"remark":"first\nsecond"
        })).unwrap();
        let value = item(0, &clip, Path::new("."), 30, 1920, 1080, None).unwrap();
        assert_eq!(value["IsHidden"], true);
        assert_eq!(value["IsAlwaysOnTop"], true);
        assert_eq!(value["IsZOrderEnabled"], true);
        assert_eq!(value["_useD3D11DepthSort"], true);
        assert_eq!(value["_disableD3D11Lighting"], true);
        assert_eq!(value["Z"]["Values"][0]["Value"], 125.5);
        assert_eq!(value["IsInverted"], true);
        assert_eq!(value["IsClippingWithObjectAbove"], true);
        assert!(value.get("Group").is_none());
        assert_eq!(value["Remark"], "first\nsecond");
        assert!(value.get("Volume").is_none());
        assert!(value.get("Pan").is_none());

        clip.hidden = false;
        clip.always_on_top = false;
        clip.depth = Default::default();
        clip.flip_horizontal = false;
        clip.clipping = false;
        clip.remark.clear();
        let value = item(0, &clip, Path::new("."), 30, 1920, 1080, None).unwrap();
        assert!(value.get("Group").is_none());
        assert!(value.get("IsHidden").is_none());
        assert!(value.get("IsAlwaysOnTop").is_none());
        assert!(value.get("IsZOrderEnabled").is_none());
        assert!(value.get("Z").is_none());
        assert!(value.get("IsInverted").is_none());
        assert!(value.get("IsClippingWithObjectAbove").is_none());
        assert!(value.get("Remark").is_none());
    }
    #[test]
    fn exports_groups_compacted_per_scene_across_tracks() {
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"groups","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[
                {"id":1,"name":"a","kind":"text","visible":true,"muted":false,
                 "clips":[
                    {"id":1,"name":"one","start_frame":0,"duration_frames":1,"kind":"text","group_id":18446744073709551614_u64},
                    {"id":2,"name":"two","start_frame":1,"duration_frames":1,"kind":"text"}
                 ]},
                {"id":2,"name":"b","kind":"text","visible":true,"muted":false,
                 "clips":[
                    {"id":3,"name":"three","start_frame":2,"duration_frames":1,"kind":"text","group_id":18446744073709551614_u64},
                    {"id":4,"name":"four","start_frame":3,"duration_frames":1,"kind":"text","group_id":u64::MAX}
                 ]}
            ]
        })).unwrap();
        let items = timeline(&project, Path::new("."), 0).unwrap();
        let items = items["Items"].as_array().unwrap();
        assert_eq!(items[0]["Group"], 1);
        assert!(items[1].get("Group").is_none());
        assert_eq!(items[2]["Group"], 1);
        assert_eq!(items[3]["Group"], 2);
    }
    #[test]
    fn exports_track_settings_and_rejects_muted_without_overwriting() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-layers-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"layers","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[
                {"id":1,"name":"hidden named","kind":"text","visible":false,"muted":false,
                 "color_argb":1122867,"volume":0.0,"clips":[]},
                {"id":2,"name":"visible empty","kind":"mixed","visible":true,"muted":false,
                 "color_argb":0x8044_5566_u32,"volume":23.75,"clips":[]}
            ]
        })).unwrap();
        let output = dir.join("out.ymmp");
        write(&project, &output).unwrap();
        let bytes = fs::read(&output).unwrap();
        let saved: Value = serde_json::from_slice(&bytes).unwrap();
        let settings = saved["Timelines"][0]["LayerSettings"]["Items"].as_array().unwrap();
        assert_eq!(settings.len(), 2);
        assert_eq!(settings[0], json!({
            "Layer":0,"Label":"hidden named","Color":"#00112233","IsHidden":true,"Volume":0.0
        }));
        assert_eq!(settings[1], json!({
            "Layer":1,"Label":"visible empty","Color":"#80445566","IsHidden":false,"Volume":23.75
        }));
        assert!(saved["Timelines"][0]["Items"].as_array().unwrap().is_empty());
        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        assert_eq!((imported.tracks[0].color_argb, imported.tracks[0].volume), (0x0011_2233, 0.0));
        assert_eq!((imported.tracks[1].color_argb, imported.tracks[1].volume), (0x8044_5566, 23.75));

        let mut muted = project.clone();
        muted.tracks[0].muted = true;
        assert!(write(&muted, &output).unwrap_err().contains("muted tracks"));
        assert_eq!(fs::read(&output).unwrap(), bytes);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn exports_supported_static_video_effects_in_order_with_portable_media() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-export-effects-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let source = dir.join("still.png");
        fs::write(&source, b"portable image fixture").unwrap();
        let source = source.canonicalize().unwrap();
        let clip: Clip = serde_json::from_value(json!({
            "id":2,"name":"still","start_frame":0,"duration_frames":1,
            "source":source.to_str().unwrap(),"kind":"image",
            "effects":[
                {"kind":"gamma","gamma":1.2,"red":1.0,"green":0.9,"blue":0.8},
                {"kind":"sharpen","sharpness":2.0,"threshold":10.0}
            ]
        })).unwrap();
        let value = item(0, &clip, &dir.join("out.ymmp"), 30, 1920, 1080, None).unwrap();
        let effects = value["VideoEffects"].as_array().unwrap();
        assert_eq!(effects.len(), 2);
        assert_eq!(effects[0]["$type"], "YukkuriMovieMaker.Project.Effects.GammaCorrectionEffect, YukkuriMovieMaker");
        assert_eq!(effects[0]["Gamma"]["Values"][0]["Value"].as_f64().unwrap() as f32, 1.2);
        assert_eq!(effects[1]["$type"], "YukkuriMovieMaker.Project.Effects.SharpenEffect, YukkuriMovieMaker");
        assert_eq!(effects[1]["Sharpness"]["Values"][0]["Value"], 2.0);
        assert_eq!(value["FilePath"], format!("{PORTABLE_ROOT}still.png"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_video_effects_round_trip_with_fractional_crop() {
        let mut clip: Clip = serde_json::from_value(json!({
            "id":2,"name":"字幕","start_frame":0,"duration_frames":3,"kind":"text",
            "effects":[{"kind":"invert"},{"kind":"opacity","percent":60.0,"absolute":true}]
        })).unwrap();
        let path = Path::new("test.ymmp");
        let saved = item(0, &clip, path, 30, 1920, 1080, None).unwrap();
        assert_eq!(saved["Text"], "字幕");
        assert_eq!(crate::ymmp_effects::decode(&saved, ClipKind::Text, "text").unwrap(), clip.effects);
        clip.effects.push(crate::document::ClipEffect::Crop {
            left: 10.5, right: 0., top: 0., bottom: 0., center: true,
        });
        let saved = item(0, &clip, path, 30, 1920, 1080, None).unwrap();
        assert_eq!(crate::ymmp_effects::decode(&saved, ClipKind::Text, "text").unwrap(), clip.effects);
    }

    #[test]
    fn roundtrips_animated_gaussian_blur_through_ymmp() {
        use crate::document::ClipEffect;
        use svvm_core::animation::{InterpolationMode, Keyframe};

        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-blur-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let media = dir.join("still.png");
        fs::write(&media, b"fixture").unwrap();
        let media = media.canonicalize().unwrap();
        let expected = [ClipEffect::AnimatedGaussianBlur {
            keys: vec![
                Keyframe { frame: 20, value: 2., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 25, value: 80., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 30, value: 240., interpolation: InterpolationMode::Linear },
            ],
            hard_border: true,
        }.with_options(false, "focus".into())];
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"blur","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"video","kind":"video","visible":true,"muted":false,
                "clips":[{"id":1,"name":"still","start_frame":20,"duration_frames":10,
                    "source":media.to_str().unwrap(),"kind":"image","native_image_size":true,
                    "effects":expected}]}
            ]
        })).unwrap();
        let output = dir.join("blur.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let blur = &saved["Timelines"][0]["Items"][0]["VideoEffects"][0];
        assert_eq!(blur["Blur"]["Values"], json!([{"Value":2.0},{"Value":80.0},{"Value":240.0}]));
        assert_eq!(blur["IsHardBorderMode"], true);
        assert_eq!(blur["IsEnabled"], false);
        assert_eq!(blur["Remark"], "focus");
        assert_eq!(saved["Timelines"][0]["Items"][0]["KeyFrames"]["Frames"], json!([5]));
        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        assert_eq!(imported.tracks[0].clips[0].effects, expected);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrips_animated_fractional_crop_and_margin_effects_in_ymm_parameter_shape() {
        use crate::document::ClipEffect;
        use svvm_core::animation::{InterpolationMode, Keyframe};

        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-crop-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let media = dir.join("still.png");
        fs::write(&media, b"fixture").unwrap();
        let media = media.canonicalize().unwrap();
        let keys = |a, b| vec![
            Keyframe { frame: 0, value: a, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 10, value: b, interpolation: InterpolationMode::Linear },
        ];
        let expected = [
            ClipEffect::Animated {
                effect: Box::new(ClipEffect::Crop {
                    left: 17.25, right: 3.5, top: 8.75, bottom: 4.125, center: true,
                }),
                channels: vec![keys(17.25, 20.5), keys(3.5, 6.75), keys(8.75, 11.25), keys(4.125, 9.875)],
            },
            ClipEffect::Animated {
                effect: Box::new(ClipEffect::Margin {
                    left: 1.25, right: 2.5, top: 3.75, bottom: 4.125,
                }),
                channels: vec![keys(1.25, 5.5), keys(2.5, 6.75), keys(3.75, 7.25), keys(4.125, 8.875)],
            },
            ClipEffect::Gamma { gamma: 1.2, red: 1.0, green: 0.9, blue: 0.8 },
        ];
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"crop","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"video","kind":"video","visible":true,"muted":false,
                "clips":[{"id":1,"name":"still","start_frame":0,"duration_frames":10,
                    "source":media.to_str().unwrap(),"kind":"image","native_image_size":true,"effects":expected}]}
            ]
        })).unwrap();
        let output = dir.join("crop.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let effects = &saved["Timelines"][0]["Items"][0]["VideoEffects"];
        let crop = &effects[0];
        assert_eq!(crop["$type"], "YukkuriMovieMaker.Project.Effects.CropEffect, YukkuriMovieMaker");
        assert_eq!(crop["Left"]["Values"], json!([{"Value":17.25},{"Value":20.5}]));
        assert_eq!(crop["Right"]["Values"], json!([{"Value":3.5},{"Value":6.75}]));
        assert_eq!(crop["Top"]["Values"], json!([{"Value":8.75},{"Value":11.25}]));
        assert_eq!(crop["Bottom"]["Values"], json!([{"Value":4.125},{"Value":9.875}]));
        assert_eq!(crop["IsCentering"], true);
        let margin = &effects[1];
        assert_eq!(margin["$type"], "YukkuriMovieMaker.Project.Effects.MarginEffect, YukkuriMovieMaker");
        assert_eq!(margin["Left"]["Values"], json!([{"Value":1.25},{"Value":5.5}]));
        assert_eq!(margin["Right"]["Values"], json!([{"Value":2.5},{"Value":6.75}]));
        assert_eq!(margin["Top"]["Values"], json!([{"Value":3.75},{"Value":7.25}]));
        assert_eq!(margin["Bottom"]["Values"], json!([{"Value":4.125},{"Value":8.875}]));
        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        assert_eq!(imported.tracks[0].clips[0].effects, expected);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn layer_space_in_ymmp_preserves_only_explicit_and_used_rows() {
        let mut project = Project::sample();
        project.tracks = vec![crate::document::Track::empty_layer(1)];
        project.ensure_layer_space(9, &crate::document::History::default());
        project.tracks[3].name = "字幕".into();
        let timeline = timeline(&project, Path::new("test.ymmp"), 0).unwrap();
        let layers = timeline["LayerSettings"]["Items"].as_array().unwrap();
        assert_eq!(layers.len(), 4);
        assert_eq!(layers[3]["Label"], "字幕");
    }

    #[test]
    fn roundtrips_mixed_layer_items_without_moving_other_layers() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-mixed-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let media = dir.join("still.png");
        fs::write(&media, b"fixture").unwrap();
        let media = media.canonicalize().unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"mixed","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[
                {"id":1,"name":"mixed layer","kind":"video","visible":true,"muted":false,
                 "clips":[
                    {"id":1,"name":"text first","start_frame":0,"duration_frames":5,"kind":"text"},
                    {"id":2,"name":"still","start_frame":5,"duration_frames":5,"kind":"image",
                     "source":media.to_str().unwrap(),"native_image_size":true,"clipping":true},
                    {"id":3,"name":"text last","start_frame":10,"duration_frames":5,"kind":"text"}
                 ]},
                {"id":2,"name":"other layer","kind":"text","visible":true,"muted":false,
                 "clips":[{"id":4,"name":"other","start_frame":2,"duration_frames":5,"kind":"text"}]}
            ]
        })).unwrap();
        let output = dir.join("out.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items.iter().map(|item| item["$type"].as_str().unwrap().rsplit('.').next().unwrap())
            .collect::<Vec<_>>(), ["TextItem, YukkuriMovieMaker", "ImageItem, YukkuriMovieMaker",
                "TextItem, YukkuriMovieMaker", "TextItem, YukkuriMovieMaker"]);
        assert_eq!(items.iter().map(|item| item["Layer"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 0, 0, 1]);
        assert_eq!(items[1]["IsClippingWithObjectAbove"], true);

        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        assert!(matches!(imported.tracks[0].kind, TrackKind::Mixed));
        assert_eq!(imported.tracks[0].clips.iter().map(|clip| match clip.kind {
            ClipKind::Text => "text",
            ClipKind::Image => "image",
            ClipKind::Video => "video",
            ClipKind::Audio => "audio",
        }).collect::<Vec<_>>(), ["text", "image", "text"]);
        assert!(imported.tracks[0].clips[1].clipping);
        assert!(matches!(imported.tracks[1].kind, TrackKind::Text));
        assert_eq!(imported.tracks[1].clips[0].name, "other");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn roundtrips_framebuffer_group_and_effect_items() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-layer-items-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"layer items","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"video","kind":"video","visible":true,"muted":false,
                "clips":[
                    {"id":1,"name":"buffer","start_frame":0,"duration_frames":10,"kind":"image",
                     "layer_item":{"type":"frame_buffer","clear_background":true,"alpha":true,"frame_out":false}},
                    {"id":2,"name":"group","start_frame":10,"duration_frames":10,"kind":"image",
                     "effects":[{"kind":"volume","percent":75.0}],
                     "layer_item":{"type":"group","range":75,"group_only":true,"composite":true,
                        "audio_composite":false,"center":"ImageCenter"}},
                     {"id":3,"name":"effect","start_frame":20,"duration_frames":10,"kind":"image",
                      "layer_item":{"type":"effect","mask":{"kind":"rectangle","width":300.0,"height":200.0,
                         "round":0.0,"color_argb":u32::MAX,"stroke_thickness":20.25},"invert":true,"blur":12.0}}
                ]}
            ]
        })).unwrap();
        let output = dir.join("items.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(saved["Timelines"][0]["Items"][2]["ShapeParameter"]["StrokeThickness"]["Values"][0]["Value"], 20.25);
        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        assert_eq!(imported.tracks[0].clips[1].effects, project.tracks[0].clips[1].effects);
        assert_eq!(imported.tracks[0].clips.iter().map(|clip| clip.layer_item.clone()).collect::<Vec<_>>(),
            project.tracks[0].clips.iter().map(|clip| clip.layer_item.clone()).collect::<Vec<_>>());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrips_simple_tachie_base_and_expression() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-tachie-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let base = dir.join("base.png");
        let face = dir.join("happy.png");
        fs::write(&base, b"base").unwrap();
        fs::write(&face, b"face").unwrap();
        let base = base.canonicalize().unwrap();
        let face = face.canonicalize().unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"tachie","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"portraits","kind":"video","visible":true,"muted":false,
                "clips":[
                    {"id":1,"name":"base","start_frame":0,"duration_frames":30,"kind":"image",
                     "source":base.to_str().unwrap(),"native_image_size":true,
                     "follow_expressions":true,"single_dialogue":true,"portrait":{"character":"Character","role":"base","hide_when_no_speech":true}},
                    {"id":2,"name":"happy","start_frame":0,"duration_frames":30,"kind":"image",
                     "source":face.to_str().unwrap(),"native_image_size":true,
                     "portrait":{"character":"Character","role":"expression"},
                     "effects":[{"kind":"invert"}]}
                ]}]
        })).unwrap();
        let output = dir.join("tachie.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items[0]["$type"], TACHIE_ITEM);
        assert_eq!(items[0]["CharacterName"], "Character");
        assert_eq!(items[0]["TachieItemParameter"]["$type"],
            "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.ItemParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie");
        assert_eq!(items[0]["TachieItemParameter"]["DefaultFace"], items[0]["FilePath"]);
        assert_eq!(items[0]["TachieItemParameter"]["IsHiddenWhenNoSpeech"], true);
        assert_eq!(items[1]["$type"], TACHIE_FACE_ITEM);
        assert_eq!(items[1]["CharacterName"], "Character");
        assert_eq!(items[1]["TachieFaceParameter"]["$type"],
            "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie");
        assert_eq!(items[1]["TachieFaceParameter"]["Face"], items[1]["FilePath"]);
        assert!(items[1].get("VideoEffects").is_none());
        assert_eq!(items[1]["TachieFaceEffects"][0]["$type"],
            "YukkuriMovieMaker.Project.Effects.InvertEffect, YukkuriMovieMaker");

        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        let clips = &imported.tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].portrait.as_ref().unwrap().character, "Character");
        assert!(clips[0].portrait.as_ref().unwrap().hide_when_no_speech);
        assert!(clips[0].follow_expressions);
        assert!(clips[0].single_dialogue);
        assert!(!clips[1].single_dialogue);
        assert!(!clips[1].follow_expressions);
        assert_eq!(clips[0].portrait.as_ref().unwrap().role, crate::document::PortraitRole::Base);
        assert_eq!(clips[1].portrait.as_ref().unwrap().character, "Character");
        assert_eq!(clips[1].portrait.as_ref().unwrap().role, crate::document::PortraitRole::Expression);
        assert_eq!(clips[1].effects, [crate::document::ClipEffect::Invert]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_playback_on_non_media_clips() {
        let clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"still","start_frame":0,"duration_frames":1,
            "kind":"image","playback":{"percent":125.0,"preserve_pitch":false}
        })).unwrap();
        assert!(item(0, &clip, Path::new("."), 30, 1920, 1080, None)
            .unwrap_err().contains("playback changes are supported only"));
    }
    #[test]
    fn exports_audio_effects_on_scene_references() {
        let clip: Clip = serde_json::from_value(json!({
            "id":1,"name":"nested","start_frame":0,"duration_frames":10,"kind":"video",
            "scene_ref":1,"sound":{"volume":75.0,"pan":-12.5},
            "effects":[{"kind":"volume","percent":125.0},{"kind":"pan","amount":0.4}]
        })).unwrap();
        let item = item(0, &clip, Path::new("."), 30, 1920, 1080, None).unwrap();
        assert_eq!(item["$type"], SCENE_ITEM);
        assert_eq!(item["Volume"]["Values"][0]["Value"], 75.0);
        assert_eq!(item["Pan"]["Values"][0]["Value"], -12.5);
        assert_eq!(item["AudioEffects"][0]["Volume"]["Values"][0]["Value"], 125.0);
        assert_eq!(item["AudioEffects"][1]["Pan"]["Values"][0]["Value"], 40.0);
    }

    #[test]
    fn roundtrips_audio_and_invert_effects_in_separate_arrays() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-audio-effects-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let media = dir.join("media.wav");
        fs::write(&media, b"fixture").unwrap();
        let media = media.canonicalize().unwrap();
        let project: Project = serde_json::from_value(json!({
            "schema_version":1,"title":"effects","width":1920,"height":1080,
            "frame_rate_num":30,"frame_rate_den":1,
            "tracks":[{"id":1,"name":"mixed","kind":"mixed","visible":true,"muted":false,
                "clips":[
                    {"id":1,"name":"audio","start_frame":0,"duration_frames":10,"kind":"audio",
                     "source":media.to_str().unwrap(),"effects":[
                        {"kind":"volume","percent":125.5},{"kind":"pan","amount":-0.25}]},
                    {"id":2,"name":"video","start_frame":10,"duration_frames":10,"kind":"video",
                     "source":media.to_str().unwrap(),"effects":[
                        {"kind":"invert"},{"kind":"pan","amount":0.4},{"kind":"volume","percent":75.0}]}
                ]}]
        })).unwrap();
        let output = dir.join("effects.ymmp");
        write(&project, &output).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items[0]["AudioEffects"][0]["$type"],
            "YukkuriMovieMaker.Project.Effects.Audio.VolumeEffect, YukkuriMovieMaker");
        assert_eq!(items[0]["AudioEffects"][0]["Volume"]["Values"][0]["Value"], 125.5);
        assert_eq!(items[0]["AudioEffects"][1]["Pan"]["Values"][0]["Value"], -25.0);
        assert!(items[0].get("VideoEffects").is_none());
        assert_eq!(items[1]["AudioEffects"].as_array().unwrap().len(), 2);
        assert_eq!(items[1]["AudioEffects"][0]["Pan"]["Values"][0]["Value"], 40.0);
        assert_eq!(items[1]["VideoEffects"][0]["$type"],
            "YukkuriMovieMaker.Project.Effects.InvertEffect, YukkuriMovieMaker");

        let imported = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        let clips = &imported.tracks[0].clips;
        assert_eq!(clips[0].effects, [
            crate::document::ClipEffect::Volume { percent: 125.5 },
            crate::document::ClipEffect::Pan { amount: -0.25 },
        ]);
        assert_eq!(clips[1].effects, [
            crate::document::ClipEffect::Pan { amount: 0.4 },
            crate::document::ClipEffect::Volume { percent: 75.0 },
            crate::document::ClipEffect::Invert,
        ]);

        for invalid in [
            (true, json!({"$type":"YukkuriMovieMaker.Project.Effects.Audio.VolumeEffect, YukkuriMovieMaker",
                "Volume":{"AnimationType":"直線移動","Values":[{"Value":100.0},{"Value":10001.0}]}})),
            (true, json!({"$type":"YukkuriMovieMaker.Project.Effects.Audio.PanEffect, YukkuriMovieMaker",
                "Pan":{"Values":[{"Value":100.00001}]}})),
            (true, json!({"$type":"YukkuriMovieMaker.Project.Effects.Audio.VolumeEffect, WrongAssembly",
                "Volume":{"Values":[{"Value":100.0}]}})),
            (false, json!({"$type":"YukkuriMovieMaker.Project.Effects.InvertEffect, YukkuriMovieMaker",
                "IsEnabled":"false"})),
            (false, json!({"$type":"YukkuriMovieMaker.Project.Effects.InvertEffect, YukkuriMovieMaker",
                "FutureSetting":true})),
        ] {
            let (audio, effect) = invalid;
            let kind = if audio { ClipKind::Audio } else { ClipKind::Video };
            let item = if audio { json!({"AudioEffects":[effect]}) } else { json!({"VideoEffects":[effect]}) };
            assert!(crate::ymmp_effects::decode(&item, kind, "item").is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrips_native_random_line_and_rule_image_transitions() {
        let dir = std::env::temp_dir().join(format!(
            "svvm-ymmp-transitions-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        fs::write(dir.join("rule.png"), b"fixture").unwrap();
        let input = dir.join("source.ymmp");
        fs::write(&input, serde_json::to_vec(&json!({
            "Timelines":[{
                "ID":"00000000-0000-0000-0000-000000000001","Name":"Main",
                "VideoInfo":{"Width":1920,"Height":1080,"FPS":30},
                "Items":[
                    {
                        "$type":TRANSITION_ITEM,"Frame":0,"Length":10,"Layer":0,"KeyFrames":{"Frames":[5]},
                        "TransitionType":"YukkuriMovieMaker.Transition.RandomLineTransitionPlugin, YukkuriMovieMaker",
                        "TransitionParameter":{
                            "$type":"YukkuriMovieMaker.Transition.RandomLineTransitionParameter, YukkuriMovieMaker",
                            "Direction":1,
                            "Lines":{"AnimationType":"直線移動","Values":[{"Value":5000.0},{"Value":6000.0},{"Value":7000.0}]},
                            "Randomness":{"AnimationType":"直線移動","Values":[{"Value":35.0},{"Value":45.0},{"Value":55.0}]},
                            "EasingType":"Linear","EasingMode":"In"
                        }
                    },
                    {
                        "$type":TRANSITION_ITEM,"Frame":10,"Length":10,"Layer":0,"KeyFrames":{"Frames":[5]},
                        "TransitionType":"YukkuriMovieMaker.Transition.RuleImageTransitionPlugin, YukkuriMovieMaker",
                        "TransitionParameter":{
                            "$type":"YukkuriMovieMaker.Transition.RuleImageTransitionParameter, YukkuriMovieMaker",
                            "File":"rule.png",
                            "Angle":{"AnimationType":"直線移動","Values":[{"Value":12.5},{"Value":22.5},{"Value":32.5}]},
                            "Tolerance":{"AnimationType":"直線移動","Values":[{"Value":45.0},{"Value":50.0},{"Value":55.0}]},
                            "KeepAspect":false,"IsFixedCoveringScale":false,"IsReversed":false,
                            "EasingType":2,"EasingMode":3
                        }
                    },
                    {
                        "$type":TRANSITION_ITEM,"Frame":20,"Length":10,"Layer":0,
                        "TransitionType":"YukkuriMovieMaker.Transition.RuleImageTransitionPlugin, YukkuriMovieMaker",
                        "TransitionParameter":{"$type":"YukkuriMovieMaker.Transition.RuleImageTransitionParameter, YukkuriMovieMaker"}
                    },
                    {
                        "$type":TRANSITION_ITEM,"Frame":30,"Length":10,"Layer":0,
                        "TransitionType":"YukkuriMovieMaker.Transition.RuleImageTransitionPlugin, YukkuriMovieMaker",
                        "TransitionParameter":{"$type":"YukkuriMovieMaker.Transition.RuleImageTransitionParameter, YukkuriMovieMaker","File":null}
                    }
                ]
            }]
        })).unwrap()).unwrap();
        let project_file = dir.join("import.svvm");
        let imported = crate::ymmp::import(&input, &project_file).unwrap();
        let clips = &imported.tracks[0].clips;
        assert_eq!(clips[0].transition_style, crate::document::TransitionStyle::RandomLine {
            vertical: true, lines: 5000.0, randomness: 35.0,
        });
        assert_eq!(clips[0].transition_lines_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 5000.0), (5, 6000.0), (10, 7000.0)]);
        assert_eq!(clips[0].transition_randomness_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 35.0), (5, 45.0), (10, 55.0)]);
        assert_eq!(clips[1].transition_style, crate::document::TransitionStyle::RuleImage {
            angle: 12.5, tolerance: 45.0, keep_aspect: false, fixed_scale: false, reversed: false,
        });
        assert_eq!(clips[1].transition_angle_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(10, 12.5), (15, 22.5), (20, 32.5)]);
        assert_eq!(clips[1].transition_tolerance_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(10, 45.0), (15, 50.0), (20, 55.0)]);
        assert_eq!(clips[1].transition_rule_file.as_deref(), Some(dir.join("rule.png").to_str().unwrap()));
        for clip in &clips[2..] {
            assert_eq!(clip.transition_style, crate::document::TransitionStyle::RuleImage {
                angle: 0.0, tolerance: 3.0, keep_aspect: true, fixed_scale: false, reversed: false,
            });
            assert_eq!(clip.transition_rule_file, None);
        }

        let output = dir.join("roundtrip.ymmp");
        write(&imported, &output).unwrap();
        let native: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let items = native["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items[0]["TransitionParameter"]["Direction"], 1);
        assert_eq!(items[0]["TransitionParameter"]["Lines"]["Values"][1]["Value"], 6000.0);
        assert_eq!(items[0]["TransitionParameter"]["Randomness"]["Values"][1]["Value"], 45.0);
        assert_eq!(items[1]["TransitionParameter"]["Angle"]["Values"][1]["Value"], 22.5);
        assert_eq!(items[1]["TransitionParameter"]["Tolerance"]["Values"][1]["Value"], 50.0);
        assert_eq!(items[1]["TransitionParameter"]["File"], format!("{PORTABLE_ROOT}rule.png"));
        assert_eq!(items[2]["TransitionParameter"]["File"], Value::Null);
        assert_eq!(items[3]["TransitionParameter"]["File"], Value::Null);
        assert_eq!(items[1]["TransitionParameter"]["EasingType"], 2);
        for flag in ["KeepAspect", "IsFixedCoveringScale", "IsReversed"] {
            assert_eq!(items[1]["TransitionParameter"][flag], false);
        }
        let roundtrip = crate::ymmp::import(&output, &dir.join("roundtrip.svvm")).unwrap();
        assert_eq!(roundtrip.tracks[0].clips[0].transition_style, clips[0].transition_style);
        for index in 1..4 {
            assert_eq!(roundtrip.tracks[0].clips[index].transition_style, clips[index].transition_style);
            assert_eq!(roundtrip.tracks[0].clips[index].transition_rule_file, clips[index].transition_rule_file);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
