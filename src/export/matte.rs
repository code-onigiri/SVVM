use super::*;
use std::collections::HashMap;

pub(super) enum Sample<'a> {
    Still(u64, StillOptions),
    Movie(
        u64,
        ExportSettings,
        &'a AtomicBool,
        &'a HashMap<u64, crate::scene_render::SceneTiming>,
    ),
}

pub(super) fn prepare<'a>(
    project: &Project,
    clips: impl Iterator<Item = &'a Clip>,
    sample: Sample<'_>,
    dir: &Path,
    command: &mut Command,
    mut input: usize,
    mask: &mut Mask<'_>,
) -> Result<(), String> {
    let mut rendered = HashMap::new();
    for (index, clip) in clips.enumerate() {
        let Some(matte) = clip.matte else { continue };
        let offset = i64::from(matte.offset);
        let key = (matte.track_id, offset);
        let stream = if let Some(&stream) = rendered.get(&key) {
            stream
        } else {
            let mut layer = project.clone();
            for track in &mut layer.tracks {
                track.visible = track.id == matte.track_id;
                track.muted = true;
            }
            layer.background_argb = 0;
            let path = match sample {
                Sample::Still(frame, options) => {
                    let path = dir.join(format!("matte-{index}.png"));
                    if frame.checked_add_signed(offset).is_none() {
                        for t in &mut layer.tracks {
                            t.visible = false;
                        }
                    }
                    render_preview_frame_mode_inner(
                        &layer,
                        frame.saturating_add_signed(offset),
                        &path,
                        StillOptions {
                            preserve_alpha: true,
                            ..options
                        },
                        false,
                    )?;
                    path
                }
                Sample::Movie(end, settings, cancel, timing) => {
                    let path = dir.join(format!("matte-{index}.mkv"));
                    let limit = end.saturating_add_signed(offset.max(0));
                    export_transition_project_until(
                        &layer,
                        &path,
                        settings,
                        cancel,
                        limit,
                        true,
                        timing,
                        Some(FrameRange {
                            start: 0,
                            end: limit,
                        }),
                        |_| {},
                    )?;
                    path
                }
            };
            command.arg("-i").arg(path);
            input += 1;
            rendered.insert(key, input);
            input
        };
        let shift = if matches!(sample, Sample::Still(..)) {
            0
        } else {
            offset
        };
        mask.references.insert(index, (stream, shift, matte.invert));
    }
    Ok(())
}
