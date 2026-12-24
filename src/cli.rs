mod bench_preview;
pub(crate) mod mcp;
pub(crate) use mcp::plugin_edit;

use crate::document::ClipPlayback;
use crate::document::{
    Clip, ClipAudio, ClipEcho, ClipEffect, ClipFade, ClipKind, DistortionMode, EditCommand, FadeEasing, FadeMode,
    InterpolationMode, Project, SkewCenter, Track, TrackKind, TransformProperty,
};
use crate::{clip_template::Template, export, lipsync, portrait, relink, scenario, scene_render, subtitles, thumbnail, voice, waveform, ymmp, ymmp_export, ymmp_patch};
use std::fs;
use std::{ffi::OsString, path::Path};
use std::collections::BTreeSet;

const USAGE: &str = "Usage:
  svvm [PROJECT.json|PROJECT.ymmp]             Open the editor
  svvm --mcp [WORKSPACE]                     Serve MCP tools over stdio (default: current directory)
  svvm --mcp-gui WORKSPACE [PROJECT.json]    Open an MCP-controlled editor (project relative to workspace)
  svvm --inspect-ymmp INPUT.ymmp              Print a read-only compatibility report
  svvm --import-ymmp INPUT.ymmp OUTPUT.json   Convert supported items to native SVVM JSON
  svvm --import-psd INPUT.psd OUTPUT.json    Extract PSD layers (requires ImageMagick)
  svvm --spine-render MODEL.json ATLAS ANIMATION OUTPUT.mov [SKIN]
  svvm --spine-fixture NEW_DIR
  svvm --update-psd PROJECT INPUT.psd OUTPUT.json
  svvm --save-psd-expression PROJECT LIBRARY.json NAME
  svvm --apply-psd-expression PROJECT LIBRARY.json NAME OUTPUT.json
  svvm --fix-psd-layer LIBRARY.json LAYER_PATH on|off
  svvm --import-aisp INPUT.aisp OUTPUT.json
  svvm --update-aisp PROJECT INPUT.aisp OUTPUT.json
  svvm --plugin-init DIRECTORY ID
  svvm --plugin-validate DIRECTORY
  svvm --plugin-doctor PROJECT
  svvm --matte PROJECT OUTPUT.json CLIP TRACK SIGNED_FRAME_OFFSET [--invert]
  svvm --import-obs RECORDING OUTPUT.json    Separate synchronized recording tracks
  svvm --import-exo INPUT.exo OUTPUT.json    Convert supported AviUtl objects
  svvm --import-aup INPUT.aup OUTPUT.json
  svvm --import-aup2 INPUT.aup2 OUTPUT.json
  svvm --export-aup2 PROJECT OUTPUT.aup2
  svvm --inspect-aviutl INPUT
  svvm --inspect-aup INPUT.aup
  svvm --inspect-aup2 INPUT.aup2
  svvm --set-aviutl-text INPUT OUTPUT ID TEXT
  svvm --apply-aviutl-script PROJECT OUTPUT CLIP SCRIPT PARAMS.json --trust-script
  svvm --render-aviutl-filter INPUT FILTER OUTPUT --trust-filter
  svvm --import-vvproj INPUT.vvproj OUTPUT.json    Synthesize saved VOICEVOX talk queries
  svvm --update-vvproj PROJECT INPUT.vvproj OUTPUT.json   Resynthesize changed audio keys only
  svvm --export-exo PROJECT OUTPUT.exo
  svvm --export-credits PROJECT METADATA.json OUTPUT
  svvm --import-labels PROJECT LABELS.txt OUTPUT.json
  svvm --export-labels PROJECT LABELS.txt
  svvm --watch-input FOLDER OUTPUT_DIR SECONDS [CHARACTER]   OBS, or WAV + TXT when CHARACTER is given
  svvm --suggest-sfx PROJECT
  svvm --detect-cuts PROJECT
  svvm --inspect-exo INPUT.exo
  svvm --export-exo2 PROJECT OUTPUT.exo
  svvm --import-object INPUT.object OUTPUT.json
  svvm --inspect-object INPUT.object
  svvm --export-object PROJECT OUTPUT.object
  svvm --apply-sfx PROJECT OUTPUT.json SOUND FRAME...
  svvm --bake-motion PROJECT OUTPUT.json CLIP PROPERTY EXPRESSION
  svvm --generate-array PROJECT OUTPUT.json CONFIG.json
  svvm --letter-motion PROJECT OUTPUT.json CLIP CONFIG.json
  svvm --set-ymmp-text INPUT.ymmp OUTPUT.ymmp SCENE ITEM TEXT
  svvm --import-srt PROJECT SUBTITLES OUTPUT  Add .srt, .sub, .sbv or .vtt subtitles on new text tracks
  svvm --export-srt PROJECT OUTPUT           Export visible text as .srt, .sub, .sbv or .vtt by extension
  svvm --export-mp4 PROJECT OUTPUT.mp4 [SCENE] [--frames FIRST LAST] [--encoder cpu|nvenc|vaapi|qsv|videotoolbox] [--subtitles] [--voice-subtitles [--no-speaker-names]] [--materials] [--voice-list]
  svvm --export-wav PROJECT OUTPUT.wav [SCENE] [--frames FIRST LAST]
  svvm --waveform AUDIO BUCKETS              Print normalized audio peaks as JSON
  svvm --thumbnail MEDIA SECONDS OUTPUT.png
  svvm --list-speakers ENGINE                voicevox | nemo | aivis_speech | sharevox | coeiroink | style_bert_vits2 | irodori
  svvm --add-dialogue PROJECT OUTPUT FRAME CHARACTER NEW_AUDIO_DIR TEXT
  svvm --add-voicevox PROJECT OUTPUT FRAME SPEAKER WAV TEXT
  svvm --add-recorded-voice PROJECT OUTPUT.json FRAME CHARACTER AUDIO [AUDIO ...]
  VOICEVOX URL: set SVVM_VOICEVOX_URL (default: http://127.0.0.1:50021)
  svvm --regenerate-dialogue PROJECT OUTPUT VOICE_CLIP NEW_AUDIO_DIR TEXT [--reading READING] [--style ID] [--tuning SPEED PITCH INTONATION VOLUME] [--timing PRE POST PAUSE] [--additional-time SECONDS] [--morphing STYLE RATE] [--ripple]
  svvm --set-keyframe-mode PROJECT OUTPUT CLIP PROPERTY FRAME MODE
      PROPERTY: font-size | line-height | letter-spacing | max-width | scale | x | y | z | rotation | opacity | volume | pan | speed | stroke | shape-width | shape-height | shape-round | dent | center-angle | center-angle-base | superformula-m | superformula-n | line-length-rate | line-dash-offset | line-thickness | mask-blur | transition-angle | transition-fade-start | transition-slices | transition-shift | transition-radius | transition-fov | transition-fit | transition-shadow | transition-lines | transition-randomness | transition-tolerance
      MODE: velocity:DELTA_PER_FRAME | repeat:SECONDS | random:SECONDS | bezier:X1,Y1,X2,Y2 | linear | spline | step | smoothstep | acceleration | EASING[-int]
  svvm --split-clip PROJECT OUTPUT TRACK CLIP FRAME
  svvm --trim-clip-start PROJECT OUTPUT TRACK CLIP FRAME
  svvm --add-scene PROJECT SCENE OUTPUT
  svvm --add-scene-clip PROJECT OUTPUT OWNER_SCENE SOURCE_SCENE FRAME DURATION
  svvm --set-scene-background PROJECT OUTPUT SCENE '#AARRGGBB'
  svvm --preview-frame PROJECT OUTPUT.png SCENE FRAME [--playing]
  svvm --bench-preview PROJECT [SAMPLES]     Measure preview, seek, edit/undo and peak RSS (1–120, default 8)
  svvm --save-frame PROJECT OUTPUT.(png|jpg) SCENE FRAME [--alpha (PNG only)]
  svvm --extract-scene PROJECT INDEX OUTPUT  Extract a scene (zero-based) for editing or export
  svvm --replace-scene PROJECT INDEX SCENE OUTPUT
  svvm --list-standard-effects                List additional YMM4 IDs and editable fields
  svvm --add-effect PROJECT OUTPUT CLIP standard ID [KEY=VALUE ...]
  svvm --add-effect PROJECT OUTPUT CLIP grayscale|invert|flip-horizontal|flip-vertical
  svvm --add-effect PROJECT OUTPUT CLIP chromatic-aberration STRENGTH_PERCENT
  svvm --add-effect PROJECT OUTPUT CLIP fill-foreground COLOR OPACITY_PERCENT [BRUSH_ONLY]
  svvm --add-effect PROJECT OUTPUT CLIP fill-background COLOR OPACITY_PERCENT ROUND LEFT RIGHT TOP BOTTOM [BACKGROUND_ONLY]
  svvm --add-effect PROJECT OUTPUT CLIP volume|blur|gain|brightness|saturation|pan|fade-in|fade-out VALUE
  svvm --add-effect PROJECT OUTPUT CLIP mosaic SIZE_PX [circle|triangle|rectangle|hexagon|delaunay|voronoi]
  svvm --add-effect PROJECT OUTPUT CLIP skew ANGLE_X ANGLE_Y [center|top|bottom|left|right]
  svvm --add-effect PROJECT OUTPUT CLIP skew ANGLE_X ANGLE_Y custom CENTER_X CENTER_Y
  svvm --add-effect PROJECT OUTPUT CLIP round-corner RADIUS_PX BLUR_PERCENT
  svvm --add-effect PROJECT OUTPUT CLIP gaussian-blur BLUR_PX HARD_BORDER
  svvm --add-effect PROJECT OUTPUT CLIP chroma-key COLOR TOLERANCE_PERCENT FEATHER INVERT
  svvm --add-effect PROJECT OUTPUT CLIP monocolorization COLOR STRENGTH_PERCENT KEEP_BRIGHTNESS
  svvm --add-effect PROJECT OUTPUT CLIP outline COLOR THICKNESS_PX OPACITY_PERCENT [OUTLINE_ONLY [X_PX Y_PX]]
  svvm --add-effect PROJECT OUTPUT CLIP monaural LR_RATIO_PERCENT
  svvm --add-effect PROJECT OUTPUT CLIP delay STRENGTH_PERCENT DELAY_MS FEEDBACK_PERCENT
  svvm --add-effect PROJECT OUTPUT CLIP audio-fade SECONDS VOLUME FADE_IN FADE_OUT EASING(linear|sine|quad|cubic|quart|quint|expo|circ|back|elastic|bounce|jump) MODE(in|out|in_out|out_in)
  svvm --add-effect PROJECT OUTPUT CLIP tremolo STRENGTH HZ DEPTH INDEX
  svvm --add-effect PROJECT OUTPUT CLIP bit-crusher STRENGTH BITS (1–32)
  svvm --add-effect PROJECT OUTPUT CLIP distortion STRENGTH INPUT_DB OUTPUT_DB MODE(soft_clipping|hard_clipping|exponential|full_wave_rectify|half_wave_rectify)
  svvm --add-effect PROJECT OUTPUT CLIP compressor RATIO THRESHOLD_DB MAKEUP_GAIN_DB ATTACK_SECONDS RELEASE_SECONDS MIN_AMPLITUDE_DB
  svvm --add-effect PROJECT OUTPUT CLIP high-pass HZ Q
  svvm --add-effect PROJECT OUTPUT CLIP band-pass HZ Q
  svvm --add-effect PROJECT OUTPUT CLIP notch HZ Q
  svvm --add-effect PROJECT OUTPUT CLIP peak|low-shelf|high-shelf HZ Q DB
  svvm --add-effect PROJECT OUTPUT CLIP opacity PERCENT [true|false] (absolute defaults to false)
  svvm --add-effect PROJECT OUTPUT CLIP gamma GAMMA RED GREEN BLUE
  svvm --add-effect PROJECT OUTPUT CLIP posterize RED GREEN BLUE (2–16 each)
  svvm --add-effect PROJECT OUTPUT CLIP binarization THRESHOLD_PERCENT [INVERTED KEEP_COLOR]
  svvm --add-effect PROJECT OUTPUT CLIP bloom STRENGTH_PERCENT THRESHOLD_PERCENT BLUR_PX FIXED_SIZE COLORIZE COLOR
  svvm --add-effect PROJECT OUTPUT CLIP tint COLOR (#RRGGBB or #AARRGGBB)
  svvm --add-effect PROJECT OUTPUT CLIP shadow COLOR X_PX Y_PX OPACITY_PERCENT BLUR_PX (defaults: white 0 0 50 3; X/Y ±100000, opacity 0–100, blur 0–250)
  svvm --add-effect PROJECT OUTPUT CLIP sharpen SHARPNESS THRESHOLD_PERCENT
  svvm --add-effect PROJECT OUTPUT CLIP exposure PERCENT
  svvm --add-effect PROJECT OUTPUT CLIP sepia STRENGTH INTENSITY
  svvm --add-effect PROJECT OUTPUT CLIP linear-transfer RED_SLOPE GREEN_SLOPE BLUE_SLOPE ALPHA_SLOPE RED_OFFSET GREEN_OFFSET BLUE_OFFSET ALPHA_OFFSET
  svvm --add-effect PROJECT OUTPUT CLIP crop LEFT RIGHT TOP BOTTOM [true|false] (center defaults to true)
  svvm --add-effect PROJECT OUTPUT CLIP margin LEFT RIGHT TOP BOTTOM
  svvm --add-effect PROJECT OUTPUT CLIP preview-only [PLAYING PAUSED]
  svvm --set-clip-fade PROJECT OUTPUT CLIP IN_SECONDS OUT_SECONDS
  svvm --set-clip-hidden PROJECT OUTPUT CLIP true|false
  svvm --set-clip-always-on-top PROJECT OUTPUT CLIP true|false
  svvm --set-clip-depth PROJECT OUTPUT CLIP Z true|false (Z ordering)
  svvm --set-clip-clipping PROJECT OUTPUT CLIP true|false
  svvm --set-clip-flip-horizontal PROJECT OUTPUT CLIP true|false
  svvm --set-clip-audio PROJECT OUTPUT CLIP VOLUME PAN
  svvm --set-clip-echo PROJECT OUTPUT CLIP ENABLED INTERVAL ATTENUATION
  svvm --set-clip-playback PROJECT OUTPUT CLIP PERCENT [PRESERVE_PITCH]
  svvm --set-audio-track PROJECT OUTPUT CLIP INDEX
  svvm --set-clip-loop PROJECT OUTPUT CLIP true|false
  svvm --set-clip-source-start PROJECT OUTPUT CLIP FRAME
  svvm --set-clip-remark PROJECT OUTPUT CLIP TEXT
  svvm --add-scenario PROJECT SCRIPT.{csv,tsv,txt,ymmp} SPEAKERS.json OUTPUT FRAME NEW_AUDIO_DIR
  svvm --set-voice-characters PROJECT OUTPUT SPEAKERS.json
  svvm --add-project-scenario PROJECT SCRIPT.{csv,tsv,txt,ymmp} OUTPUT FRAME NEW_AUDIO_DIR
  svvm --add-ymmp-voices PROJECT INPUT.ymmp OUTPUT.json NEW_AUDIO_DIR  Re-synthesize selected scene at original times
  svvm --add-portrait PROJECT OUTPUT IMAGE FRAME DURATION X
  svvm --add-mouth-animation PROJECT OUTPUT AUDIO_CLIP CLOSED_IMAGE OPEN_IMAGE X THRESHOLD [--blink CLOSED_BLINK OPEN_BLINK INTERVAL_SECONDS DURATION_SECONDS]
  svvm --set-text-style PROJECT OUTPUT CLIP STYLE.json
  svvm --clear-text-style PROJECT OUTPUT CLIP
  svvm --apply-layer-appearance PROJECT OUTPUT CLIP   Copy caption style or image placement
  svvm --apply-dialogue-appearance PROJECT OUTPUT CLIP   Copy speaker caption style or one line's portrait placement
  svvm --group-clips PROJECT OUTPUT CLIP CLIP [CLIP ...]
  svvm --ungroup-clips PROJECT OUTPUT CLIP
  svvm --move-clip-group PROJECT OUTPUT CLIP FRAME
  svvm --save-template PROJECT OUTPUT.svvmt CLIP [CLIP ...]
  svvm --insert-template PROJECT TEMPLATE.svvmt OUTPUT FRAME
  svvm --save-scene-template PROJECT OUTPUT.svvms SCENE
  svvm --insert-scene-template PROJECT TEMPLATE.svvms OUTPUT
  svvm --apply-template-effects PROJECT TEMPLATE.svvmt OUTPUT [--after] CLIP [CLIP ...]
  svvm --media-usage PROJECT                  List asset IDs and all scene/clip references
  svvm --relink-id PROJECT OUTPUT ASSET_ID NEW_FILE
  svvm --relink-media PROJECT OUTPUT OLD_FILE NEW_FILE
  svvm --export-ymmp PROJECT OUTPUT.ymmp [--bundle-media]  Copy media and freeze voices (no voice profiles or dictionary) with --bundle-media
";

pub fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag] if flag == "--help" || flag == "-h" => print!("{USAGE}"),
        [flag, ..] if matches!(flag.to_str(), Some("--spine-render" | "--spine-fixture")) => {
            crate::packages::require("portrait")?;
            return crate::spine::cli(arguments);
        }
        [flag, dir, id] if flag == "--plugin-init" => {
            crate::plugins::dev::init(Path::new(dir), id.to_str().ok_or("Invalid plugin id")?)?;
        }
        [flag, dir] if flag == "--plugin-validate" => println!("{}", crate::plugins::dev::validate(Path::new(dir))?),
        [flag, input] if flag == "--plugin-doctor" => println!("{}", crate::plugins::dev::doctor(&Project::load(Path::new(input))?)?),
        [flag, input, output, clip, track, offset, opts @ ..] if flag == "--matte" && (opts.is_empty() || opts == ["--invert"]) => {
            crate::packages::require("composite")?;
            let mut project = Project::load(Path::new(input))?;
            let id = number(clip, "clip")?;
            let clip = project.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id).ok_or("Unknown clip")?;
            clip.matte = Some(scene_render::Matte {
                track_id: number(track, "track")?,
                offset: offset.to_str().and_then(|s| s.parse().ok()).ok_or("Invalid frame offset")?,
                invert: !opts.is_empty(),
            });
            project.validate()?;
            project.save(Path::new(output))?;
        }
        [flag, path, args @ ..] if flag == "--bench-preview" && args.len() <= 1 => {
            let samples = args.first().map(|s| number(s, "samples")).transpose()?.unwrap_or(8);
            return bench_preview::run(Path::new(path), samples);
        }
        [flag] if flag == "--mcp" => return mcp::run(Path::new(".")),
        [flag, root] if flag == "--mcp" => return mcp::run(Path::new(root)),
        [flag, input] if flag == "--inspect-ymmp" => {
            let report = ymmp::inspect(Path::new(input))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
            );
        }
        [flag, input, output] if flag.to_str().is_some_and(|s| matches!(s,
            "--import-ymmp" | "--import-psd" | "--import-obs" | "--import-exo" | "--import-object" | "--import-vvproj" | "--import-aisp" | "--import-aup" | "--import-aup2")) => {
            crate::project_open::convert_file(&flag.to_str().unwrap()[9..], Path::new(input), Path::new(output))?;
        }
        [flag, project, input, output] if matches!(flag.to_str(), Some("--update-vvproj" | "--update-psd" | "--update-aisp")) => {
            crate::project_open::convert_with_previous(&flag.to_str().unwrap()[9..], Path::new(input), Path::new(output),
                Some(Project::load(Path::new(project))?))?;
        }
        [flag, input, library, name] if flag == "--save-psd-expression" => {
            let path = Path::new(library);
            let mut expressions = if path.try_exists().map_err(|e| e.to_string())? {
                read_expressions(path)?
            } else { crate::psd::ExpressionLibrary::default() };
            expressions.save(name.to_str().ok_or("Invalid expression name")?, &Project::load(Path::new(input))?)?;
            save_expressions(path, &expressions)?;
        }
        [flag, input, library, name, output] if flag == "--apply-psd-expression" => {
            let mut project = Project::load(Path::new(input))?;
            read_expressions(Path::new(library))?.apply(name.to_str().ok_or("Invalid expression name")?, &mut project)?;
            project.save(Path::new(output))?;
        }
        [flag, library, layer, state] if flag == "--fix-psd-layer" => {
            let path = Path::new(library);
            let mut expressions = read_expressions(path)?;
            let fixed = match state.to_str() {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("Expected on or off".into()),
            };
            expressions.set_manual(layer.to_str().ok_or("Invalid layer path")?, fixed);
            save_expressions(path, &expressions)?;
        }
        [flag, folder, output, seconds, rest @ ..] if flag == "--watch-input" && rest.len() <= 1 => {
            crate::packages::require("recording")?;
            crate::watch_input::run(Path::new(folder), Path::new(output),
                rest.first().map(|v| v.to_str().ok_or("Invalid character name")).transpose()?, number(seconds, "seconds")?)?;
        }
        [flag, input] if flag == "--detect-cuts" => {
            println!("{}", crate::auto_sfx::detect_cuts(&Project::load(Path::new(input))?)?);
        }
        [flag, input] if matches!(flag.to_str(), Some("--inspect-exo" | "--inspect-aviutl" | "--inspect-aup" | "--inspect-aup2")) => {
            println!("{}", serde_json::to_string_pretty(&crate::exo::inspect_file(Path::new(input))?)
                .map_err(|error| error.to_string())?);
        }
        [flag, input] if flag == "--inspect-object" => {
            println!("{}", crate::exo::alias::inspect(Path::new(input))?);
        }
        [flag, input, output] if flag == "--export-exo2" => {
            let project = Project::load(Path::new(input))?;
            crate::exo::export_v2(&project, Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-aup2" => {
            crate::exo::export_aup2(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output, id, text] if flag == "--set-aviutl-text" => {
            crate::exo::patch_text(Path::new(input), Path::new(output), number(id, "id")?, text.to_str().ok_or("Invalid text")?)?;
        }
        [flag, input, filter, output, trust] if flag == "--render-aviutl-filter" && trust == "--trust-filter" => {
            crate::exo::dll::render(Path::new(input), Path::new(filter), Path::new(output))?;
        }
        [flag, input, output, clip, script, params, trust] if flag == "--apply-aviutl-script" && trust == "--trust-script" => {
            let mut project = Project::load(Path::new(input))?;
            let id = number(clip, "clip id")?;
            let params: serde_json::Value = serde_json::from_slice(&fs::read(params).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            crate::exo::script::apply(&mut project, id, Path::new(script), &params)?;
            save_new_project(&project, Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-object" => {
            let project = Project::load(Path::new(input))?;
            crate::exo::alias::export(&project, Path::new(output))?;
        }
        [flag, input] if flag == "--suggest-sfx" => {
            println!("{}", crate::auto_sfx::propose(&Project::load(Path::new(input))?));
        }
        [flag, input, output, sound, frames @ ..] if flag == "--apply-sfx" && !frames.is_empty() => {
            let mut project = Project::load(Path::new(input))?;
            let frames = frames.iter().map(|f| number(f, "frame")).collect::<Result<Vec<_>, _>>()?;
            crate::auto_sfx::apply(&mut project, Path::new(sound), &frames)?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, id, property, expr] if flag == "--bake-motion" => {
            crate::packages::require("automation")?;
            let mut project = Project::load(Path::new(input))?;
            crate::numeric_motion::bake(&mut project, number(id, "clip")?, property.to_str().ok_or("Invalid property")?,
                expr.to_str().ok_or("Invalid expression")?)?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, config] if flag == "--generate-array" => {
            crate::packages::require("generators")?;
            let mut project = Project::load(Path::new(input))?;
            crate::array_shapes::generate(&mut project, Path::new(config))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, id, config] if flag == "--letter-motion" => {
            crate::packages::require("text")?;
            let mut project = Project::load(Path::new(input))?;
            crate::letter_motion::apply(&mut project, number(id, "clip")?, Path::new(config))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-exo" => {
            crate::exo::export(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, metadata, output] if flag == "--export-credits" => {
            crate::credits::export(&Project::load(Path::new(input))?, Path::new(metadata), Path::new(output))?;
        }
        [flag, input, labels, output] if flag == "--import-labels" => {
            let mut project = Project::load(Path::new(input))?;
            crate::labels::import(&mut project, Path::new(labels))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-labels" => {
            crate::labels::export(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output, scene, item, text] if flag == "--set-ymmp-text" => {
            let scene = usize::try_from(number(scene, "scene index")?).map_err(|_| "Scene index is too large")?;
            let item = usize::try_from(number(item, "item index")?).map_err(|_| "Item index is too large")?;
            let text = text.to_str().ok_or("Text must be valid UTF-8")?;
            ymmp_patch::set_text(Path::new(input), Path::new(output), scene, item, text)?;
        }
        [flag, source, time, output] if flag == "--thumbnail" => {
            let seconds = time.to_str().and_then(|text| text.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .ok_or("Thumbnail time must be a non-negative finite number")?;
            let output = Path::new(output);
            if output.extension().is_none_or(|extension| extension != "png") {
                return Err("Choose a .png destination".into());
            }
            thumbnail::write(Path::new(source), seconds, output)?;
        }
        [flag, input, output] if flag == "--export-srt" => {
            subtitles::write(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output, options @ ..] if flag == "--export-mp4" || flag == "--export-wav" => {
            let wav = flag == "--export-wav";
            let mut sidecars = crate::export_sidecars::Options::default();
            let mut options = options;
            while let Some((flag, rest)) = options.split_last() {
                match flag.to_str() {
                    Some("--subtitles") if !wav && !sidecars.subtitles => sidecars.subtitles = true,
                    Some("--voice-subtitles") if !wav && !sidecars.voice_subtitles => sidecars.voice_subtitles = true,
                    Some("--no-speaker-names") if !wav && sidecars.include_character => sidecars.include_character = false,
                    Some("--materials") if !wav && !sidecars.materials => sidecars.materials = true,
                    Some("--voice-list") if !wav && !sidecars.voice_list => sidecars.voice_list = true,
                    _ => break,
                }
                options = rest;
            }
            if !sidecars.include_character && !sidecars.voice_subtitles {
                return Err("--no-speaker-names requires --voice-subtitles".into());
            }
            use crate::hardware::Encoder;
            let mut encoder = Encoder::Cpu;
            if !wav && let [rest @ .., flag, value] = options && flag == "--encoder" {
                encoder = match value.to_str() {
                    Some("cpu") => Encoder::Cpu,
                    Some("nvenc") => Encoder::Nvenc,
                    Some("vaapi") => Encoder::Vaapi,
                    Some("qsv") => Encoder::QuickSync,
                    Some("videotoolbox") => Encoder::VideoToolbox,
                    _ => return Err("Expected --encoder cpu|nvenc|vaapi|qsv|videotoolbox".into()),
                };
                crate::hardware::check_available(encoder)?;
                options = rest;
            }
            let (scene, range) = match options {
                [scene @ .., frames, start, last] if frames == "--frames" => (scene, Some(
                    crate::export_range::FrameRange::from_inclusive(number(start, "first frame")?, number(last, "last frame")?)?,
                )),
                scene => (scene, None),
            };
            let output = Path::new(output);
            let extension = if wav { "wav" } else { "mp4" };
            if !output.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case(extension)) {
                return Err(format!("Choose a .{extension} destination"));
            }
            let project = Project::load(Path::new(input))?;
            let index = match scene {
                [index] => scene_index(index)?,
                [] if project.additional_scenes.is_empty() => 0,
                [] => return Err("Specify the zero-based scene index to render".into()),
                _ => return Err("Specify [SCENE] [--frames FIRST LAST]".into()),
            };
            let settings = export::ExportSettings {
                video_bitrate_kbps: 18_000,
                audio_bitrate_kbps: 320,
            };
            let prepared = sidecars.prepare(&project, index, output, range)?;
            if wav {
                export::export_scene_wav(&project, index, output, &std::sync::atomic::AtomicBool::new(false), range, |_| {})?;
            } else {
                crate::hardware::with_encoder(encoder, || scene_render::export(
                    &project, index, output, settings,
                    &std::sync::atomic::AtomicBool::new(false), range, |_| {},
                ))?;
            }
            if let Some(warning) = prepared.and_then(crate::export_sidecars::Prepared::publish) {
                return Err(warning);
            }
        }
        [flag, input, buckets] if flag == "--waveform" => {
            let buckets = usize::try_from(number(buckets, "bucket count")?)
                .map_err(|_| "Bucket count is too large")?;
            let peaks = waveform::peaks(Path::new(input), buckets)?;
            println!("{}", serde_json::to_string(&peaks).map_err(|error| error.to_string())?);
        }
        [flag, input, output, frame, character, files @ ..] if flag == "--add-recorded-voice" && !files.is_empty() => {
            let mut project = Project::load(Path::new(input))?;
            let output = Path::new(output);
            if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
                return Err("Choose a .json output for the native project".into());
            }
            let name = character.to_str().ok_or("Character name must be UTF-8")?;
            let profile = project.voice_characters.get(name).ok_or("Unknown character")?.clone();
            let mut tracks = scenario::recorded::prepare(scenario::Placement::new(&project)?, name.into(), profile,
                files.iter().map(std::path::PathBuf::from).collect(), number(frame, "frame")?)?;
            scenario::link_dialogue(&project, &mut tracks)?;
            crate::dialogue::place_tracks(&mut project, &mut Default::default(), tracks, false, 0)?;
            project.save(output)?;
        }
        [flag, engine] if flag == "--list-speakers" => {
            let engine = engine.to_str().ok_or("Engine name must be UTF-8")?;
            let engine = serde_json::from_value(serde_json::Value::from(engine)).map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&voice::speakers(engine)?).map_err(|e| e.to_string())?);
        }
        [flag, input, output, frame, character, directory, text] if flag == "--add-dialogue" => {
            let mut project = Project::load(Path::new(input))?;
            let name = character.to_str().ok_or("Character name must be UTF-8")?;
            let profile = project.voice_characters.get(name).ok_or("Unknown character")?.clone();
            let text = text.to_str().ok_or("Dialogue must be valid UTF-8")?;
            let prepared = scenario::prepare_dialogue(scenario::Placement::new(&project)?, name.into(),
                text.into(), profile, None, number(frame, "frame")?, Path::new(directory))?;
            save_scenario(&mut project, prepared, Path::new(output))?;
        }
        [flag, input, output, frame, speaker, wav, text] if flag == "--add-voicevox" => {
            let mut project = Project::load(Path::new(input))?;
            let frame = number(frame, "frame")?;
            let speaker = u32::try_from(number(speaker, "VOICEVOX speaker ID")?)
                .map_err(|_| "Invalid VOICEVOX speaker ID")?;
            let text = text.to_str().ok_or("Dialogue must be valid UTF-8")?;
            let wav = Path::new(wav);
            let output = Path::new(output);
            add_voicevox(&mut project, frame, speaker, wav, text, output)?;
        }
        [flag, input, output, voice, directory, text, options @ ..] if flag == "--regenerate-dialogue" => {
            let mut ripple = false;
            let mut reading = None;
            let mut style = None;
            let mut tuning_fields = None;
            let mut timing_fields = None;
            let mut additional_time = None;
            let mut morphing_fields = None;
            let mut args = options.iter();
            while let Some(arg) = args.next() {
                if arg == "--ripple" && !ripple {
                    ripple = true;
                } else if arg == "--tuning" && tuning_fields.is_none() {
                    let mut fields = [""; 4];
                    for field in &mut fields {
                        *field = args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                            .ok_or("Expected --tuning SPEED PITCH INTONATION VOLUME")?;
                    }
                    tuning_fields = Some(fields);
                } else if arg == "--additional-time" && additional_time.is_none() {
                    additional_time = Some(args.next().and_then(|v| v.to_str()).filter(|v| !v.starts_with("--"))
                        .ok_or("Expected --additional-time SECONDS")?);
                } else if arg == "--timing" && timing_fields.is_none() {
                    let mut fields = [""; 3];
                    for field in &mut fields {
                        *field = args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                            .ok_or("Expected --timing PRE POST PAUSE")?;
                    }
                    timing_fields = Some(fields);
                } else if arg == "--morphing" && morphing_fields.is_none() {
                    let mut fields = [""; 2];
                    for field in &mut fields {
                        *field = args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                            .ok_or("Expected --morphing STYLE RATE")?;
                    }
                    morphing_fields = Some(fields);
                } else if arg == "--reading" && reading.is_none() {
                    reading = Some(args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                        .ok_or("Expected UTF-8 text after --reading")?);
                } else if arg == "--style" && style.is_none() {
                    style = Some(match args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                        .ok_or("Expected --style ID (or default)")? {
                        "default" => "",
                        value => value,
                    });
                } else {
                    return Err("Expected --reading READING, --style ID, --tuning SPEED PITCH INTONATION VOLUME, --timing PRE POST PAUSE, --additional-time SECONDS, --morphing STYLE RATE or --ripple once each".into());
                }
            }
            if Path::new(output).extension().is_none_or(|ext| ext != "json") {
                return Err("Choose a .json project destination".into());
            }
            let mut project = Project::load(Path::new(input))?;
            let id = number(voice, "voice clip ID")?;
            let text = text.to_str().ok_or("Dialogue must be valid UTF-8")?;
            let tuning = if tuning_fields.is_some() || timing_fields.is_some() || morphing_fields.is_some() || additional_time.is_some() {
                let (clip, _) = crate::regenerate::retake_sources(&project, id)?;
                let mut tuning = clip.voice.as_ref().ok_or("セリフの音声を指定してください。")?.custom_tuning;
                if let Some(fields) = tuning_fields {
                    let fields = voice::VoiceTuning::from_fields(fields)?;
                    tuning.speed = fields.speed;
                    tuning.pitch = fields.pitch;
                    tuning.intonation = fields.intonation;
                    tuning.volume = fields.volume;
                }
                if let Some(fields) = timing_fields {
                    tuning = tuning.with_timing(fields)?;
                }
                if let Some(seconds) = additional_time {
                    tuning = tuning.with_additional_time(seconds)?;
                }
                if let Some(fields) = morphing_fields {
                    tuning = tuning.with_morphing(fields)?;
                }
                Some(tuning)
            } else {
                None
            };
            let mut prepared = scenario::Retake::new(&project, id, reading, tuning, style, None)?.synthesize(text.to_owned(), Path::new(directory))?;
            project.execute(prepared.retake(&project, id, ripple)?)?;
            project.save(Path::new(output))?;
            prepared.keep_audio();
        }
        [flag, input, subtitles, output] if flag == "--import-srt" => {
            let mut project = Project::load(Path::new(input))?;
            let path = Path::new(subtitles);
            let cues = subtitles::read(path, project.frame_rate_num, project.frame_rate_den)?;
            let tracks = subtitles::import_tracks(&project, cues, path)?;
            project.execute(EditCommand::AddTracks { tracks })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clips @ ..] if flag == "--save-template" && !clips.is_empty() => {
            let project = Project::load(Path::new(input))?;
            let selection = clips.iter().map(|id| number(id, "clip ID")).collect::<Result<BTreeSet<_>, _>>()?;
            Template::capture(&project, &selection)?.save(Path::new(output))?;
        }
        [flag, input, output, scene] if flag == "--save-scene-template" => {
            let output = Path::new(output);
            if output.extension().is_none_or(|extension| extension != "svvms") {
                return Err("Choose a .svvms destination".into());
            }
            if fs::symlink_metadata(output).is_ok() {
                return Err("The scene template destination already exists".into());
            }
            let project = Project::load(Path::new(input))?;
            let template = crate::scene_template::capture(&project, 0, scene_index(scene)?)?;
            crate::scene_template::save(template, output)?;
        }
        [flag, input, template, output] if flag == "--insert-scene-template" => {
            let output = Path::new(output);
            if output.extension().is_none_or(|extension| extension != "json") {
                return Err("Choose a .json project destination".into());
            }
            if fs::symlink_metadata(output).is_ok() {
                return Err("The project destination already exists".into());
            }
            let mut project = Project::load(Path::new(input))?;
            crate::restore_active_scene(&mut project);
            let template = crate::scene_template::load(Path::new(template))?;
            crate::insert_scene_template(&mut project, &mut crate::document::History::default(), template)?;
            crate::project_for_save(&project, project.selected_timeline_index).save(output)?;
        }
        [flag, input, path, output, clips @ ..] if flag == "--apply-template-effects" && !clips.is_empty() => {
            let mut project = Project::load(Path::new(input))?;
            let (side, clips) = match clips {
                [flag, rest @ ..] if flag == "--after" => (crate::document::TransitionSide::After, rest),
                _ => (crate::document::TransitionSide::Before, clips),
            };
            let selection = clips.iter().map(|id| number(id, "clip ID")).collect::<Result<BTreeSet<_>, _>>()?;
            let effects = Template::read(Path::new(path))?.effects(&project, side)?;
            effects.paste(&mut project, &mut Default::default(), &selection, side, true)?;
            project.save(Path::new(output))?;
        }
        [flag, input, path, output, frame] if flag == "--insert-template" => {
            let mut project = Project::load(Path::new(input))?;
            let tracks = Template::load(Path::new(path))?.place(&project, number(frame, "frame")?)?;
            project.execute(EditCommand::AddTracks { tracks })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, property, frame, mode] if flag == "--set-keyframe-mode" => {
            let property = match property.to_str() {
                Some("scale") => TransformProperty::Scale,
                Some("x") => TransformProperty::PositionX,
                Some("y") => TransformProperty::PositionY,
                Some("z") => TransformProperty::PositionZ,
                Some("rotation") => TransformProperty::Rotation,
                Some("opacity") => TransformProperty::Opacity,
                Some("volume") => TransformProperty::Volume,
                Some("pan") => TransformProperty::Pan,
                Some("speed") => TransformProperty::Speed,
                Some("stroke") => TransformProperty::StrokeThickness,
                Some("shape-width") => TransformProperty::ShapeWidth,
                Some("shape-height") => TransformProperty::ShapeHeight,
                Some("center-angle") => TransformProperty::CenterAngle,
                Some("shape-round") => TransformProperty::ShapeRound,
                Some("dent") => TransformProperty::Dent,
                Some("center-angle-base") => TransformProperty::CenterAngleBase,
                Some("superformula-m") => TransformProperty::SuperformulaM,
                Some("superformula-n") => TransformProperty::SuperformulaN,
                Some("font-size") => TransformProperty::TextSize,
                Some("line-height") => TransformProperty::TextHeight,
                Some("letter-spacing") => TransformProperty::TextSpacing,
                Some("max-width") => TransformProperty::TextWidth,
                Some("line-length-rate") => TransformProperty::LineLengthRate,
                Some("line-dash-offset") => TransformProperty::LineDashOffset,
                Some("line-thickness") => TransformProperty::LineThickness,
                Some("mask-blur") => TransformProperty::MaskBlur,
                Some("transition-angle") => TransformProperty::TransitionAngle,
                Some("transition-fade-start") => TransformProperty::TransitionFadeStart,
                Some("transition-slices") => TransformProperty::TransitionSlices,
                Some("transition-shift") => TransformProperty::TransitionShift,
                Some("transition-radius") => TransformProperty::TransitionRadius,
                Some("transition-fov") => TransformProperty::TransitionFov,
                Some("transition-fit") => TransformProperty::TransitionFit,
                Some("transition-shadow") => TransformProperty::TransitionShadow,
                Some("transition-lines") => TransformProperty::TransitionLines,
                Some("transition-randomness") => TransformProperty::TransitionRandomness,
                Some("transition-tolerance") => TransformProperty::TransitionTolerance,
                _ => return Err("Property must be scale, x, y, z, rotation, opacity, volume, pan, speed, stroke, shape-width, shape-height, shape-round, dent, center-angle, center-angle-base, superformula-m, superformula-n, line-length-rate, line-dash-offset, line-thickness, mask-blur, transition-angle, transition-fade-start, transition-slices, transition-shift, transition-radius, transition-fov, transition-fit, transition-shadow, transition-lines, transition-randomness, or transition-tolerance".into()),
            };
            let clip_id = number(clip, "clip ID")?;
            let frame = number(frame, "frame")?;
            let mut project = Project::load(Path::new(input))?;
            let mode = mode.to_str().ok_or("Invalid interpolation mode")?;
            let command = match mode.split_once(':') {
                Some(("velocity", value)) => project.motion_edit(clip_id, property, frame, crate::document::Motion::Velocity, value)?,
                Some(("repeat", value)) => project.motion_edit(clip_id, property, frame, crate::document::Motion::Repeat, value)?,
                Some(("random", value)) => project.motion_edit(clip_id, property, frame, crate::document::Motion::Random, value)?,
                Some(("bezier", value)) => {
                    let mut coords = value.split(',');
                    let mut points = [0.; 4];
                    for point in &mut points {
                        *point = coords.next().and_then(|s| s.parse().ok()).ok_or("Expected bezier:X1,Y1,X2,Y2")?;
                    }
                    if coords.next().is_some() { return Err("Expected four Bezier coordinates".into()); }
                    project.animation_edit(clip_id, property, frame, InterpolationMode::Bezier(points), None)?
                }
                _ => {
                    let interpolation = match mode {
                        "linear" => InterpolationMode::Linear,
                        "step" => InterpolationMode::Step,
                        "smoothstep" => InterpolationMode::Smoothstep,
                        "spline" => InterpolationMode::Spline,
                        name => InterpolationMode::EASINGS.iter()
                            .find(|entry| entry.3 == name || (entry.1 >= 10001 && name.strip_suffix("-int") == Some(entry.3)))
                            .map(|entry| if name.ends_with("-int") { InterpolationMode::GlobalEasing(entry.1 as u16 + 4) } else { entry.0 })
                            .ok_or("Expected velocity:DELTA, repeat:SECONDS, random:SECONDS, bezier:X1,Y1,X2,Y2, linear, spline, step, smoothstep, acceleration or easing name with optional -int")?,
                    };
                    project.animation_edit(clip_id, property, frame, interpolation, None)?
                }
            };
            project.execute(command)?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, track, clip, frame]
            if flag == "--split-clip" || flag == "--trim-clip-start" =>
        {
            let track_id = number(track, "track ID")?;
            let clip_id = number(clip, "clip ID")?;
            let frame = number(frame, "frame")?;
            let mut project = Project::load(Path::new(input))?;
            let command = if flag == "--split-clip" {
                EditCommand::SplitClip {
                    track_id,
                    clip_id,
                    frame,
                    right_id: next_clip_id(&project)?,
                }
            } else {
                EditCommand::TrimClipStart {
                    track_id,
                    clip_id,
                    start_frame: frame,
                }
            };
            project.execute(command)?;
            project.save(Path::new(output))?;
        }
        [flag, input, scene, output] if flag == "--add-scene" => {
            let mut project = Project::load(Path::new(input))?;
            let mut scene = Project::load(Path::new(scene))?;
            if !scene.additional_scenes.is_empty() {
                return Err("Add one scene at a time; extract it first".into());
            }
            merge_scene_settings(&mut project, &mut scene)?;
            project.additional_scenes.push(scene);
            project.save(Path::new(output))?;
        }
        [flag, input, index, output] if flag == "--extract-scene" => {
            let index = usize::try_from(number(index, "scene index")?)
                .map_err(|_| "Scene index is too large")?;
            let scene = Project::load(Path::new(input))?.take_scene(index)?;
            let output = Path::new(output);
            if fs::symlink_metadata(output).is_ok() {
                return Err("Choose a new destination when extracting a scene".into());
            }
            scene.save(output)?;
        }
        [flag, input, index, scene, output] if flag == "--replace-scene" => {
            let mut project = Project::load(Path::new(input))?;
            let mut scene = Project::load(Path::new(scene))?;
            if !scene.additional_scenes.is_empty() {
                return Err("Replace with a single scene; extract it first".into());
            }
            let index = usize::try_from(number(index, "scene index")?)
                .map_err(|_| "Scene index is too large")?;
            merge_scene_settings(&mut project, &mut scene)?;
            if index == 0 {
                scene.additional_scenes = project.additional_scenes;
                scene.voice_characters = project.voice_characters;
                scene.pronunciation = project.pronunciation;
                project = scene;
            } else {
                *project.additional_scenes.get_mut(index - 1)
                    .ok_or_else(|| format!("Scene {index} not found"))? = scene;
            }
            project.save(Path::new(output))?;
        }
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
            project.execute(crate::document::History::expand_effects(&project, edit)?)?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, fade_in, fade_out] if flag == "--set-clip-fade" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(crate::display_command(&project, EditCommand::SetClipFade {
                clip_id: number(clip, "clip ID")?,
                fade: ClipFade { in_seconds: real(fade_in, "fade-in seconds")?, out_seconds: real(fade_out, "fade-out seconds")? },
            }))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, percent, preserve_pitch @ ..] if flag == "--set-clip-playback" => {
            let preserve_pitch = match preserve_pitch {
                [] => false,
                [value] => value.to_str().and_then(|value| value.parse().ok())
                    .ok_or("Preserve-pitch flag must be true or false")?,
                _ => return Err(USAGE.into()),
            };
            let mut project = Project::load(Path::new(input))?;
            let clip_id = number(clip, "clip ID")?;
            let looped = project.tracks.iter().flat_map(|track| &track.clips)
                .find(|item| item.id == clip_id)
                .ok_or_else(|| format!("Clip {clip_id} not found"))?.playback.looped;
            project.execute(EditCommand::SetClipPlayback {
                clip_id,
                playback: ClipPlayback { percent: real(percent, "playback percent")?, preserve_pitch, looped },
            })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, value] if flag == "--set-clip-loop" => {
            let looped = value.to_str().and_then(|value| value.parse().ok())
                .ok_or("Loop flag must be true or false")?;
            let mut project = Project::load(Path::new(input))?;
            let clip_id = number(clip, "clip ID")?;
            let playback = project.tracks.iter().flat_map(|track| &track.clips)
                .find(|item| item.id == clip_id)
                .ok_or_else(|| format!("Clip {clip_id} not found"))?.playback;
            project.execute(EditCommand::SetClipPlayback {
                clip_id,
                playback: ClipPlayback { looped, ..playback },
            })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, index] if flag == "--set-audio-track" => {
            let mut project = Project::load(Path::new(input))?;
            let index = usize::try_from(number(index, "audio track index")?)
                .map_err(|_| "Audio track index is too large")?;
            project.execute(EditCommand::SetAudioTrackIndex {
                clip_id: number(clip, "clip ID")?,
                index,
            })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, frame] if flag == "--set-clip-source-start" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(EditCommand::SetClipSourceStart {
                clip_id: number(clip, "clip ID")?,
                source_start_frame: number(frame, "source start frame")?,
            })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, z, ordered] if flag == "--set-clip-depth" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(crate::display_command(&project, EditCommand::SetClipDepth {
                clip_id: number(clip, "clip ID")?,
                depth: crate::document::ClipDepth {
                    z: real(z, "Z")?,
                    ordered: ordered.to_str().and_then(|s| s.parse().ok()).ok_or("Z ordering must be true or false")?,
                },
            }))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, volume, pan] if flag == "--set-clip-audio" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(EditCommand::SetClipAudio {
                clip_id: number(clip, "clip ID")?,
                sound: ClipAudio {
                    volume: real(volume, "clip volume")?,
                    pan: real(pan, "clip pan")?,
                },
            })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, enabled, interval, attenuation] if flag == "--set-clip-echo" => {
            let enabled = enabled.to_str().and_then(|value| value.parse().ok())
                .ok_or("Echo enabled flag must be true or false")?;
            let mut project = Project::load(Path::new(input))?;
            project.execute(EditCommand::SetClipEcho {
                clip_id: number(clip, "clip ID")?,
                echo: ClipEcho {
                    enabled,
                    interval: real(interval, "echo interval")?,
                    attenuation: real(attenuation, "echo attenuation")?,
                },
            })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, value]
            if matches!(flag.to_str(), Some("--set-clip-hidden" | "--set-clip-always-on-top" | "--set-clip-clipping" | "--set-clip-flip-horizontal" | "--set-clip-remark")) => {
            let mut project = Project::load(Path::new(input))?;
            let clip_id = number(clip, "clip ID")?;
            let value = value.to_str().ok_or("Value must be valid UTF-8")?;
            let edit = if flag == "--set-clip-hidden" {
                EditCommand::SetClipHidden { clip_id, hidden: value.parse().map_err(|_| "Hidden flag must be true or false")? }
            } else if flag == "--set-clip-always-on-top" {
                EditCommand::SetClipAlwaysOnTop { clip_id, always_on_top: value.parse().map_err(|_| "Always-on-top flag must be true or false")? }
            } else if flag == "--set-clip-clipping" {
                EditCommand::SetClipClipping { clip_id, clipping: value.parse().map_err(|_| "Clipping flag must be true or false")? }
            } else if flag == "--set-clip-flip-horizontal" {
                EditCommand::SetClipFlipHorizontal { clip_id, flip_horizontal: value.parse().map_err(|_| "Horizontal flip flag must be true or false")? }
            } else {
                EditCommand::SetClipRemark { clip_id, remark: value.to_owned() }
            };
            project.execute(crate::display_command(&project, edit))?;
            project.save(Path::new(output))?;
        }
        [flag, input, script, speakers, output, frame, directory] if flag == "--add-scenario" => {
            let mut project = Project::load(Path::new(input))?;
            let speakers = scenario::speakers(Path::new(speakers))?;
            let prepared = scenario::prepare(scenario::Placement::new(&project)?, Path::new(script), &speakers,
                number(frame, "frame")?, Path::new(directory))?;
            save_scenario(&mut project, prepared, Path::new(output))?;
        }
        [flag, input, output, speakers] if flag == "--set-voice-characters" => {
            let mut project = Project::load(Path::new(input))?;
            project.voice_characters = scenario::speakers(Path::new(speakers))?;
            project.save(Path::new(output))?;
        }
        [flag, input, script, output, directory] if flag == "--add-ymmp-voices" => {
            let mut project = Project::load(Path::new(input))?;
            let output = Path::new(output);
            if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
                return Err("Choose a .json output for the native project".into());
            }
            let prepared = scenario::prepare_ymmp(scenario::Placement::new(&project)?, Path::new(script),
                &project.voice_characters, Path::new(directory))?;
            save_scenario(&mut project, prepared, output)?;
        }
        [flag, input, script, output, frame, directory] if flag == "--add-project-scenario" => {
            let mut project = Project::load(Path::new(input))?;
            let prepared = scenario::prepare(scenario::Placement::new(&project)?, Path::new(script), &project.voice_characters,
                number(frame, "frame")?, Path::new(directory))?;
            save_scenario(&mut project, prepared, Path::new(output))?;
        }
        [flag, input, output, image, frame, duration, x] if flag == "--add-portrait" => {
            let mut project = Project::load(Path::new(input))?;
            let path = portrait::read(Path::new(image))?;
            let clip = Clip { portrait: None, source: Some(path),
            position_x: real(x, "X position")?,
            ..crate::document::clip(
                next_clip_id(&project)?, Path::new(image).file_stem().unwrap_or_default().to_string_lossy(),
                number(frame, "frame")?, number(duration, "duration")?, ClipKind::Image,
            ) };
            let id = next_track_id(&project)?;
            project.tracks.push(Track {
                id, name: "Portrait".into(), kind: TrackKind::Video,
                audio: Default::default(),
                visible: true, muted: false,
                color_argb: crate::document::DEFAULT_TRACK_COLOR,
                volume: 100.0,
                clips: vec![clip],
            });
            project.save(Path::new(output))?;
        }
        [flag, input, output, audio, closed, open, x, threshold, extra @ ..] if flag == "--add-mouth-animation" => {
            let blink = match extra {
                [] => None,
                [option, closed, open, interval, duration] if option == "--blink" => Some(lipsync::Blink {
                    closed_mouth: closed.into(),
                    open_mouth: open.into(),
                    interval_seconds: interval.to_str().and_then(|s| s.parse().ok()).ok_or("Invalid blink interval")?,
                    duration_seconds: duration.to_str().and_then(|s| s.parse().ok()).ok_or("Invalid blink duration")?,
                }),
                _ => return Err("Expected --blink CLOSED_BLINK OPEN_BLINK INTERVAL_SECONDS DURATION_SECONDS".into()),
            };
            let mut project = Project::load(Path::new(input))?;
            let placement = lipsync::Placement::new(&project, number(audio, "audio clip ID")?)?;
            let track = lipsync::prepare(
                placement,
                Path::new(closed),
                Path::new(open),
                real(x, "X position")?,
                real(threshold, "mouth threshold")?,
                blink,
            )?;
            project.execute(EditCommand::AddTracks { tracks: vec![track] })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, style] if flag == "--set-text-style" => {
            let style = fs::read(style).map_err(|error| format!("Could not read text style: {error}"))?;
            let style = serde_json::from_slice(&style).map_err(|error| format!("Invalid text style: {error}"))?;
            set_text_style(input, output, clip, Some(style))?;
        }
        [flag, input, output, clip] if flag == "--apply-layer-appearance" || flag == "--apply-dialogue-appearance" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(project.appearance(number(clip, "clip ID")?, flag == "--apply-dialogue-appearance")?)?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip] if flag == "--clear-text-style" => {
            set_text_style(input, output, clip, None)?;
        }
        [flag, input, output, clips @ ..] if flag == "--group-clips" && clips.len() >= 2 => {
            let mut project = Project::load(Path::new(input))?;
            let group_id = project.tracks.iter().flat_map(|track| &track.clips)
                .filter_map(|clip| clip.group_id).max().unwrap_or(0)
                .checked_add(1).ok_or("No clip group IDs left")?;
            let groups = clips.iter().map(|clip| number(clip, "clip ID").map(|id| (id, Some(group_id))))
                .collect::<Result<Vec<_>, _>>()?;
            project.execute(EditCommand::SetClipGroups { groups })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, anchor] if flag == "--ungroup-clips" => {
            let mut project = Project::load(Path::new(input))?;
            let anchor = number(anchor, "clip ID")?;
            let group = project.tracks.iter().flat_map(|track| &track.clips)
                .find(|clip| clip.id == anchor).and_then(|clip| clip.group_id)
                .ok_or("Selected clip is not in a group")?;
            let groups = project.tracks.iter().flat_map(|track| &track.clips)
                .filter(|clip| clip.group_id == Some(group)).map(|clip| (clip.id, None)).collect();
            project.execute(EditCommand::SetClipGroups { groups })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, frame] if flag == "--move-clip-group" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(EditCommand::MoveClipGroup {
                clip_id: number(clip, "clip ID")?,
                start_frame: number(frame, "frame")?,
            })?;
            project.save(Path::new(output))?;
        }
        [flag, input] if flag == "--media-usage" => {
            let project = Project::load(Path::new(input))?;
            println!("{}", serde_json::Value::Array(relink::usage(&project)));
        }
        [flag, input, output, id, new] if flag == "--relink-id" => {
            let mut project = Project::load(Path::new(input))?;
            let count = relink::replace_id(&mut project, id.to_str().ok_or("Invalid asset ID")?, Path::new(new))?;
            project.save(Path::new(output))?;
            println!("Relinked {count} clips");
        }
        [flag, input, output, old, new] if flag == "--relink-media" => {
            let mut project = Project::load(Path::new(input))?;
            let count = relink::replace(&mut project, Path::new(old), Path::new(new))?;
            project.save(Path::new(output))?;
            println!("Relinked {count} clips");
        }
        [flag, input, output, option] if flag == "--export-ymmp" && option == "--bundle-media" => {
            ymmp_export::write_bundle(Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-ymmp" => {
            ymmp_export::write(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output, owner, source, frame, duration] if flag == "--add-scene-clip" => {
            let mut project = Project::load(Path::new(input))?;
            add_scene_clip(&mut project, scene_index(owner)?, scene_index(source)?,
                number(frame, "frame")?, number(duration, "duration")?)?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, scene, color] if flag == "--set-scene-background" => {
            let mut project = Project::load(Path::new(input))?;
            let index = scene_index(scene)?;
            let color = color.to_str().and_then(|value| value.strip_prefix('#'))
                .filter(|value| value.len() == 8 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .and_then(|value| u32::from_str_radix(value, 16).ok())
                .ok_or("Background color must be #AARRGGBB")?;
            let timeline = if index == 0 { &mut project } else {
                project.additional_scenes.get_mut(index - 1)
                    .ok_or_else(|| format!("Scene {index} does not exist"))?
            };
            timeline.background_argb = color;
            project.save(Path::new(output))?;
        }
        [flag, input, output, scene, frame, options @ ..] if flag == "--preview-frame" => {
            let playing = match options {
                [] => false,
                [option] if option == "--playing" => true,
                _ => return Err(USAGE.into()),
            };
            let project = Project::load(Path::new(input))?;
            let output = Path::new(output);
            if output.extension().is_none_or(|extension| extension != "png") {
                return Err("Choose an unused .png destination".into());
            }
            if fs::symlink_metadata(output).is_ok() {
                return Err("Preview destination already exists".into());
            }
            scene_render::preview(&project, scene_index(scene)?, number(frame, "frame")?, output, playing)?;
        }
        [flag, input, output, scene, frame, options @ ..] if flag == "--save-frame" => {
            let alpha = match options {
                [] => false,
                [option] if option == "--alpha" => true,
                _ => return Err(USAGE.into()),
            };
            let project = Project::load(Path::new(input))?;
            scene_render::snapshot(&project, scene_index(scene)?, number(frame, "frame")?, Path::new(output), alpha)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn save_new_project(project: &Project, output: &Path) -> Result<(), String> {
    if output.extension().is_none_or(|ext| !ext.eq_ignore_ascii_case("json"))
        || fs::symlink_metadata(output).is_ok()
    {
        return Err("Output must be an unused .json file".into());
    }
    let staging = crate::export::TemporaryAssets::create(output)?;
    let temporary = staging.0.join("project.json");
    project.save(&temporary)?;
    fs::hard_link(temporary, output).map_err(|e| format!("{}: {e}", output.display()))
}

fn scene_index(index: &OsString) -> Result<usize, String> {
    usize::try_from(number(index, "scene index")?).map_err(|_| "Scene index is too large".into())
}

fn add_scene_clip(project: &mut Project, owner: usize, source: usize, frame: u64, duration: u64) -> Result<(), String> {
    let title = project.scene(source).ok_or_else(|| format!("Scene {source} does not exist"))?.title.clone();
    let owner_scene = if owner == 0 { project } else {
        project.additional_scenes.get_mut(owner - 1).ok_or_else(|| format!("Scene {owner} does not exist"))?
    };
    let clip = Clip { portrait: None, scene_ref: Some(source),
    ..crate::document::clip(next_clip_id(owner_scene)?, title, frame, duration, ClipKind::Video) };
    owner_scene.execute(EditCommand::AddTracks {
        tracks: vec![Track {
            id: next_track_id(owner_scene)?,
            audio: Default::default(),
            name: "Scene".into(),
            kind: TrackKind::Video,
            visible: true,
            muted: false,
            color_argb: crate::document::DEFAULT_TRACK_COLOR,
            volume: 100.0,
            clips: vec![clip],
        }],
    })?;
    Ok(())
}

fn set_text_style(
    input: &OsString,
    output: &OsString,
    clip: &OsString,
    style: Option<crate::document::TextStyle>,
) -> Result<(), String> {
    let mut project = Project::load(Path::new(input))?;
    project.execute(EditCommand::SetTextStyle {
        clip_id: number(clip, "clip ID")?,
        style,
    })?;
    project.save(Path::new(output))
}

fn number(value: &OsString, name: &str) -> Result<u64, String> {
    value
        .to_str()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| format!("Invalid {name}: expected a non-negative integer"))
}

fn real(value: &OsString, name: &str) -> Result<f32, String> {
    value.to_str().and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("Invalid {name}: expected a finite number"))
}

pub(crate) fn next_track_id(project: &Project) -> Result<u64, String> {
    project.tracks.iter().map(|track| track.id).max().unwrap_or(0)
        .checked_add(1).ok_or_else(|| "No track IDs left".into())
}

pub(crate) fn next_clip_id(project: &Project) -> Result<u64, String> {
    project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .map(|clip| clip.id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| "No clip IDs left".into())
}

fn add_voicevox(
    project: &mut Project,
    start_frame: u64,
    speaker: u32,
    wav: &Path,
    text: &str,
    output: &Path,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("Dialogue is empty".into());
    }
    if wav.extension().is_none_or(|extension| extension != "wav")
        || output.extension().is_none_or(|extension| extension != "json")
    {
        return Err("Choose distinct .wav and .json destinations".into());
    }
    let audio_id = next_clip_id(project)?;
    let text_id = audio_id.checked_add(1).ok_or("No clip IDs left")?;
    let parent_track_id = project.tracks.iter().map(|track| track.id).max().unwrap_or(0);
    let audio_track_id = parent_track_id.checked_add(1).ok_or("No track IDs left")?;
    let text_track_id = audio_track_id.checked_add(1).ok_or("No track IDs left")?;
    let spoken_text = scenario::spoken_text(text, &project.pronunciation).into_owned();
    let synthesis = voice::synthesize(&voice::Source::VOICEVOX, &spoken_text, false, speaker, Default::default(), wav, false, None)?;
    let result = (|| {
        let source_frames = voice::duration_frames(wav, project.frame_rate_num, project.frame_rate_den)?;
        let duration_frames = scenario::dialogue_frames(source_frames, None, project.frame_rate_num, project.frame_rate_den);
        let source = wav.canonicalize().map_err(|error| format!("Could not resolve WAV: {error}"))?;
        let source = source.to_str().ok_or("WAV path must be valid UTF-8")?;
        let mut caption = crate::document::clip(text_id, text, start_frame, duration_frames, ClipKind::Text);
        crate::caption_layout::style_dialogue(&mut caption, project.width, project.height);
        let audio = Clip { portrait: None, source: Some(source.into()),
        voice: Some(crate::document::VoiceLine {
            source: Default::default(), character: format!("VOICEVOX {speaker}"), speaker, text: text.into(), spoken_text,
            pronounce: synthesis.pronounce,
            custom_reading: false, timed_duration: None,
            custom_tuning: Default::default(), custom_style: false,
            tuning: None,
        }),
        ..crate::document::clip(audio_id, format!("VOICEVOX {speaker}"), start_frame, duration_frames, ClipKind::Audio) };
        let mut tracks = [
            (audio_track_id, "VOICEVOX", TrackKind::Audio, audio),
            (text_track_id, "Dialogue", TrackKind::Text, caption),
        ].map(|(id, name, kind, clip)| Track {
            id, name: name.into(), kind, visible: true, muted: false,
            audio: Default::default(),
            color_argb: crate::document::DEFAULT_TRACK_COLOR,
            volume: 100.0, clips: vec![clip],
        });
        scenario::link_dialogue(project, &mut tracks)?;
        crate::dialogue::place_tracks(project, &mut Default::default(), tracks.into(), false, 0)?;
        project.save(output)
    })();
    if result.is_err() {
        let _ = fs::remove_file(wav);
    }
    result
}

fn merge_scene_settings(project: &mut Project, scene: &mut Project) -> Result<(), String> {
    for (name, speaker) in &scene.voice_characters {
        if project.voice_characters.get(name).is_some_and(|existing| existing != speaker) {
            return Err(format!("Conflicting voice profiles for character {name}"));
        }
    }
    for (term, reading) in &scene.pronunciation {
        if project.pronunciation.get(term).is_some_and(|existing| existing != reading) {
            return Err(format!("Conflicting pronunciations for {term:?}"));
        }
    }
    project.voice_characters.append(&mut scene.voice_characters);
    project.pronunciation.append(&mut scene.pronunciation);
    Ok(())
}

pub(super) fn read_expressions(path: &Path) -> Result<crate::psd::ExpressionLibrary, String> {
    let data = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn save_expressions(path: &Path, library: &crate::psd::ExpressionLibrary) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(library).map_err(|e| e.to_string())?;
    crate::workspace::Workspace::write_config(path, &data).map_err(|e| format!("{}: {e}", path.display()))
}

fn save_scenario(project: &mut Project, mut prepared: scenario::PreparedScenario, output: &Path) -> Result<(), String> {
    let tracks = prepared.take_tracks(project)?;
    crate::dialogue::place_tracks(project, &mut Default::default(), tracks, false, 0)?;
    project.save(output)?;
    prepared.keep_audio();
    Ok(())
}
