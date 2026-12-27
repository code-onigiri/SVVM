use super::{Gallery, audio, audio_snapshot, export_range::{FrameRange, scene_frames}};
use gpui::{Context, Task, Timer};

#[derive(Default)]
pub(super) struct Scrub {
    pub enabled: bool,
    pending: bool,
    requested: bool,
    mixing: bool,
    playback: Option<Task<()>>,
}

impl Scrub {
    pub fn stop(&mut self) {
        self.pending = false;
        self.requested = false;
        self.playback = None;
    }
}

pub(super) fn seek(view: &mut Gallery, cx: &mut Context<Gallery>) {
    view.scrub.stop();
    if !view.scrub.enabled || view.is_playing || view.preview_muted || view.preview_volume == 0
        || !view.packages.enabled("audio") { return; }
    view.scrub.pending = true;
    view.scrub.requested = true;
    if view.scrub.mixing { return; }
    view.scrub.mixing = true;
    // Never queue a mix per mouse event. A seek during rendering supersedes its result.
    cx.spawn(async move |this, cx| loop {
        Timer::after(std::time::Duration::from_millis(35)).await;
        let Ok(Some((project, scene, start))) = this.update(cx, |view, _| {
            let start = view.project.current_frame;
            if !std::mem::take(&mut view.scrub.pending) || start >= scene_frames(&view.project) {
                view.scrub.mixing = false;
                return None;
            }
            let (project, scene) = audio_snapshot(view, true);
            Some((project, scene, start))
        }) else { break };
        let wav = cx.background_executor().spawn(async move {
            audio::audition_wav(&project, scene, FrameRange { start, end: start+1 })
        }).await;
        if this.update(cx, |view, cx| {
            if view.scrub.pending { return true; }
            view.scrub.mixing = false;
            if view.scrub.requested && !view.is_playing && !view.preview_muted && view.project.current_frame == start {
                let volume = view.preview_volume;
                view.scrub.playback = Some(cx.spawn(async move |_, _| {
                    if let Err(e) = audio::Audition::play(wav, volume, gpui::Timer::after).await { eprintln!("Audio scrub: {e}"); }
                }));
            }
            false
        }).ok() != Some(true) { break; }
    }).detach();
}
