use crate::document::{Clip, ClipKind, Project, EditCommand};

mod detect;
mod image_match;
pub(crate) use image_match::detect_image;
mod cut;
pub(crate) use detect::detect;
pub(crate) use cut::{edit, edit_with_last_id, last_clip_id};

fn target(project: &Project, id: u64) -> Result<(u64, &Clip), String> {
    let (track, clip) = project.tracks.iter().find_map(|track| {
        track.clips.iter().find(|c| c.id == id).map(|clip| (track.id, clip))
    }).ok_or("対象のクリップがありません。")?;
    if clip.preview_locked || clip.group_id.is_some() || clip.time_anchor.is_some() || clip.voice.is_some() {
        return Err("ロック、グループ、時間アンカー、ボイスのない単独の素材を選んでください。".into());
    }
    if !matches!(clip.kind, ClipKind::Audio | ClipKind::Video) || clip.scene_ref.is_some()
        || clip.source.as_deref().is_none_or(|s| s.is_empty()) || clip.playback.looped
        || clip.playback.percent != 100. || crate::speed::animated(clip)
    {
        return Err("通常速度の録画または音声ファイルを選んでください。".into());
    }
    if clip.fade.in_seconds != 0. || clip.fade.out_seconds != 0. || clip.echo.enabled
        || clip.plugin_effect.is_some() || clip.transition.is_some() || !clip.effects.is_empty()
    {
        return Err("効果が各区間で再開始するため、エフェクトやフェードを付ける前にカットしてください。".into());
    }
    Ok((track, clip))
}
