use crate::voice::TuningFields as _;
mod bench_preview;
pub(crate) mod mcp;
pub(crate) use mcp::plugin_edit;

use crate::document::ClipPlayback;
use crate::document::{Clip, ClipAudio, ClipEcho, ClipEffect, ClipFade, ClipKind, DistortionMode, EditCommand, FadeEasing, Project, SkewCenter, Track, TrackKind, TransformProperty};
use svvm_core::animation::{FadeMode, InterpolationMode};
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
  svvm --ui ID PROJECT.json                 Open an approved UI frontend instead of GPUI
  svvm --plugin-list
  svvm --plugin-install PACKAGE.svvmp
  svvm --plugin-enable ID [--trust-native SHA256]
  svvm --plugin-disable ID
  svvm --plugin-run ID COMMAND PROJECT OUTPUT.json PARAMETERS.json [CLIP_ID...]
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
  svvm --set-aviutl-text INPUT OUTPUT ID TEXT   Edit a caption in a new .aup/.aup2/.exo/.object file
  svvm --apply-aviutl-script PROJECT OUTPUT CLIP SCRIPT PARAMS.json --trust-script
  svvm --render-aviutl-filter INPUT FILTER OUTPUT --trust-filter
  svvm --import-vvproj INPUT.vvproj OUTPUT.json    Synthesize saved VOICEVOX talk queries
  svvm --update-vvproj PROJECT INPUT.vvproj OUTPUT.json   Resynthesize changed audio keys only
  svvm --export-exo PROJECT OUTPUT.exo
  svvm --export-credits PROJECT METADATA.json OUTPUT
  svvm --import-labels PROJECT LABELS.txt OUTPUT.json
  svvm --export-labels PROJECT LABELS.txt
  svvm --watch-input FOLDER OUTPUT_DIR SECONDS [CHARACTER]   OBS, or WAV + TXT/SRT/VTT when CHARACTER is given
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
  svvm --import-srt PROJECT SUBTITLES OUTPUT  Add .srt, .sub, .sbv, .vtt, .lrc or .ass subtitles on new text tracks
  svvm --export-srt PROJECT OUTPUT           Export visible text as .srt, .sub, .sbv, .vtt, .lrc or .ass by extension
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

include!(concat!(env!("OUT_DIR"), "/cli.rs"));

pub fn run(arguments: &[OsString]) -> Result<(), String> {
    let flag = arguments.first().and_then(|arg| arg.to_str()).unwrap_or_default();
    let owner = crate::packages::cli_owner(flag);
    if let Some(id) = owner { crate::packages::require(id)?; }
    if let Some(id) = crate::packages::dependency(flag) { crate::packages::require(id)?; }
    match arguments {
        [flag] if flag == "--help" || flag == "-h" => print!("{USAGE}"),
        [flag, id, project] if flag == "--ui" => return mcp::frontend(id.to_str().ok_or("Invalid UI id")?, Path::new(project)),
        [flag] if flag == "--plugin-list" => {
            for plugin in crate::plugins::registry::list()? {
                let info = &plugin.manifest.plugin;
                let entries = crate::plugins::registry::native_entries(&plugin);
                println!("{}", serde_json::json!({"id":info.id,"version":info.version,"enabled":plugin.enabled,
                    "commands":plugin.manifest.commands,"permissions":info.permissions,"frontend":info.frontend,
                    "preview":info.preview,"preview_static":info.preview_static,
                    "inspector":if plugin.enabled { plugin.manifest.inspector.as_ref() } else { None },
                    "native":entries.as_ref().ok(),"error":entries.as_ref().err()}));
            }
        }
        [flag, file] if flag == "--plugin-install" => {
            let plugin = crate::plugins::registry::install(Path::new(file))?;
            println!("{}", plugin.manifest.plugin.id);
        }
        [flag, id] if flag == "--plugin-disable" => {
            crate::plugins::registry::set_enabled(id.to_str().ok_or("Invalid plugin ID")?, false)?;
        }
        [flag, id, trust @ ..] if flag == "--plugin-enable" => {
            use crate::plugins::registry;
            let plugin = registry::list()?.into_iter().find(|p| id == p.manifest.plugin.id.as_str()).ok_or("Plugin not found")?;
            let entries = registry::native_entries(&plugin)?;
            if !entries.is_empty() {
                use sha2::{Digest, Sha256};
                let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&(&plugin.manifest, &entries)).map_err(|e| e.to_string())?));
                if !matches!(trust, [arg, hash] if arg == "--trust-native" && hash == digest.as_str()) {
                    return Err(format!("Native code runs with full host privileges. Verify the manifest and binaries before passing --trust-native {digest}\n{entries:?}"));
                }
            } else if !trust.is_empty() { return Err(USAGE.into()); }
            registry::enable_confirmed(&plugin, &entries)?;
        }
        [flag, id, cmd, input, output, parameters, selected @ ..] if flag == "--plugin-run" => {
            let plugin = crate::plugins::registry::list()?.into_iter().find(|p| p.enabled && id == p.manifest.plugin.id.as_str())
                .ok_or("Plugin not enabled")?;
            let command = plugin.manifest.commands.iter().find(|c| cmd == c.id.as_str()).ok_or("Unknown plugin command")?;
            let args = serde_json::from_slice(&fs::read(parameters).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let mut project = Project::load(Path::new(input))?;
            let index = project.selected_timeline_index;
            let frame = project.scene(index).ok_or("Scene not found")?.current_frame;
            let root = Path::new(input).canonicalize().map_err(|e| e.to_string())?;
            let selected = selected.iter().map(|id| number(id, "clip ID")).collect::<Result<Vec<_>, _>>()?;
            let (_, message) = crate::plugins::execute(&plugin, command, &args, &mut project, root.parent().ok_or("Missing project directory")?, index, frame, &selected)?;
            save_new_project(&project, Path::new(output))?;
            println!("{}", message.message);
        }
        [flag, dir, id] if flag == "--plugin-init" => {
            crate::plugins::dev::init(Path::new(dir), id.to_str().ok_or("Invalid plugin id")?)?;
        }
        [flag, dir] if flag == "--plugin-validate" => println!("{}", crate::plugins::dev::validate(Path::new(dir))?),
        [flag, input] if flag == "--plugin-doctor" => println!("{}", crate::plugins::dev::doctor(&Project::load(Path::new(input))?)?),
        [flag] if flag == "--mcp" => return mcp::run(Path::new(".")),
        [flag, root] if flag == "--mcp" => return mcp::run(Path::new(root)),
        [flag, input, output] if flag.to_str().is_some_and(|s| matches!(s,
            "--import-ymmp" | "--import-psd" | "--import-obs" | "--import-exo" | "--import-object" | "--import-vvproj" | "--import-aisp" | "--import-aup" | "--import-aup2")) => {
            crate::project_open::convert_file(&flag.to_str().unwrap()[9..], Path::new(input), Path::new(output))?;
        }
        [flag, project, input, output] if matches!(flag.to_str(), Some("--update-vvproj" | "--update-psd" | "--update-aisp")) => {
            crate::project_open::convert_with_previous(&flag.to_str().unwrap()[9..], Path::new(input), Path::new(output),
                Some(Project::load(Path::new(project))?))?;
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
        [flag, input, output, clip, frame] if flag == "--set-clip-source-start" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(EditCommand::SetClipSourceStart {
                clip_id: number(clip, "clip ID")?,
                source_start_frame: number(frame, "source start frame")?,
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
            project.execute(crate::document::display_command(&project, edit))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip] if flag == "--apply-layer-appearance" || flag == "--apply-dialogue-appearance" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(project.appearance(number(clip, "clip ID")?, flag == "--apply-dialogue-appearance")?)?;
            project.save(Path::new(output))?;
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
        _ => {
            let (_, run) = NATIVE_CLI_HANDLERS.iter().find(|(id, _)| Some(*id) == owner).ok_or(USAGE)?;
            return run(arguments);
        }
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
        let source_frames = synthesis.timing.frames(project.frame_rate_num, project.frame_rate_den)?;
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
