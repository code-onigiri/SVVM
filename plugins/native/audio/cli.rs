use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input, buckets] if flag == "--waveform" => {
            let buckets = usize::try_from(number(buckets, "bucket count")?)
                .map_err(|_| "Bucket count is too large")?;
            let peaks = waveform::peaks(Path::new(input), buckets)?;
            println!("{}", serde_json::to_string(&peaks).map_err(|error| error.to_string())?);
        }
        [flag, input, output, clip, fade_in, fade_out] if flag == "--set-clip-fade" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(crate::document::display_command(&project, EditCommand::SetClipFade {
                clip_id: number(clip, "clip ID")?,
                fade: ClipFade { in_seconds: real(fade_in, "fade-in seconds")?, out_seconds: real(fade_out, "fade-out seconds")? },
            }))?;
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
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
