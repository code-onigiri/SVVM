use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, path, args @ ..] if flag == "--bench-preview" && args.len() <= 1 => {
            let samples = args.first().map(|s| number(s, "samples")).transpose()?.unwrap_or(8);
            return bench_preview::run(Path::new(path), samples);
        }
        [flag, input, metadata, output] if flag == "--export-credits" => {
            crate::credits::export(&Project::load(Path::new(input))?, Path::new(metadata), Path::new(output))?;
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
