use super::{Gallery, file_button, restart_playback_from_cursor, schedule_autosave};
use crate::document::{EditCommand, TrackAudio};
use dynamic_aero2_for_gpui::Palette;
use gpui::{Context, FocusHandle, IntoElement, Window, div, prelude::*, px};

pub(super) struct Edit {
    focus: FocusHandle,
    track_id: u64,
    volume: f64,
    audio: TrackAudio,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(track) = view
        .selected_clip
        .and_then(|id| {
            view.project
                .tracks
                .iter()
                .find(|t| t.clips.iter().any(|c| c.id == id))
        })
        .or_else(|| {
            view.project
                .tracks
                .iter()
                .find(|t| Some(t.id) == view.active_layer)
        })
        .or_else(|| view.project.tracks.first())
    else {
        return;
    };
    let focus = cx.focus_handle();
    view.open_menu = None;
    view.mixer = Some(Edit {
        focus,
        track_id: track.id,
        volume: track.volume,
        audio: track.audio,
    });
    window.focus(&view.mixer.as_ref().unwrap().focus);
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.mixer = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn adjust(view: &mut Gallery, field: usize, delta: f32, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.mixer else { return };
    match field {
        0 => edit.volume = (edit.volume + f64::from(delta) * 5.).clamp(0., 10_000.),
        1 => edit.audio.bass_db = (edit.audio.bass_db + delta).clamp(-24., 24.),
        2 => edit.audio.mid_db = (edit.audio.mid_db + delta).clamp(-24., 24.),
        3 => edit.audio.treble_db = (edit.audio.treble_db + delta).clamp(-24., 24.),
        4 => edit.audio.compressor_ratio = (edit.audio.compressor_ratio + delta).clamp(1., 20.),
        5 => {
            edit.audio.compressor_threshold_db =
                (edit.audio.compressor_threshold_db + delta).clamp(-60., 0.)
        }
        6 => edit.audio.duck_amount_db = (edit.audio.duck_amount_db + delta).clamp(0., 24.),
        7 => {
            edit.audio.duck_voices = false;
            let ids: Vec<_> = view
                .project
                .tracks
                .iter()
                .filter(|t| t.id != edit.track_id)
                .map(|t| t.id)
                .collect();
            edit.audio.duck_from = match edit
                .audio
                .duck_from
                .and_then(|id| ids.iter().position(|candidate| *candidate == id))
            {
                Some(index) if index + 1 < ids.len() => Some(ids[index + 1]),
                Some(_) => None,
                None => ids.first().copied(),
            };
        }
        8 => {
            edit.audio.duck_from = None;
            edit.audio.duck_voices = !edit.audio.duck_voices;
        }
        _ => {}
    }
    cx.notify();
}

fn apply(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.mixer.take() else {
        return;
    };
    let command = EditCommand::SetTrackMixer {
        track_id: edit.track_id,
        volume: edit.volume,
        audio: edit.audio,
    };
    if view.history.execute(&mut view.project, command).is_ok() {
        schedule_autosave(view, cx);
        restart_playback_from_cursor(view, cx);
        view.status = "ミキサー設定を反映しました";
    }
    window.focus(&view.focus_handle);
    cx.notify();
}

pub(super) fn dialog(
    view: &Gallery,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let edit = view.mixer.as_ref().expect("mixer dialog is open");
    let track_name = view
        .project
        .tracks
        .iter()
        .find(|t| t.id == edit.track_id)
        .map_or("レイヤー", |t| {
            if t.name.is_empty() {
                "レイヤー"
            } else {
                &t.name
            }
        });
    let values = [
        edit.volume as f32,
        edit.audio.bass_db,
        edit.audio.mid_db,
        edit.audio.treble_db,
        edit.audio.compressor_ratio,
        edit.audio.compressor_threshold_db,
        edit.audio.duck_amount_db,
    ];
    let labels = [
        "音量 (%)",
        "低音 (dB)",
        "中音 (dB)",
        "高音 (dB)",
        "コンプレッサー比",
        "しきい値 (dB)",
        "ダッキング量 (dB)",
    ];
    let focus = edit.focus.clone();
    let rows = labels
        .into_iter()
        .zip(values)
        .enumerate()
        .map(|(field, (label, value))| {
            let step = if field == 4 { 0.5 } else { 1. };
            let down = cx.listener(move |view, _, _, cx| adjust(view, field, -step, cx));
            let up = cx.listener(move |view, _, _, cx| adjust(view, field, step, cx));
            div()
                .id(("mixer-row", field))
                .flex()
                .items_center()
                .gap(px(8.))
                .on_scroll_wheel(crate::wheel::control(cx, ("mixer-wheel", field), move |view, steps, _, cx| {
                    adjust(view, field, steps as f32 * step, cx);
                }))
                .child(div().w(px(145.)).child(label))
                .child(file_button("−", "mixer-down", palette, down).w(px(34.)))
                .child(div().w(px(70.)).text_center().child(format!("{value:.1}")))
                .child(file_button("+", "mixer-up", palette, up).w(px(34.)))
        });
    let duck_track = edit
        .audio
        .duck_from
        .and_then(|id| view.project.tracks.iter().find(|t| t.id == id))
        .map_or("なし", |t| {
            if t.name.is_empty() {
                "レイヤー"
            } else {
                &t.name
            }
        });
    let duck_click = cx.listener(|view, _, _, cx| adjust(view, 7, 0., cx));
    let levels = view
        .audio_child
        .as_ref()
        .map_or(svvm_core::meter::Levels::default(), |playback| {
            playback.meter.levels
        });
    let meter = div()
        .id("mixer-meter")
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(12.))
        .children(levels.rms[..2].iter().enumerate().map(|(index, level)| {
            div()
                .id(("mixer-meter-channel", index))
                .h(px(8.))
                .bg(if *level > -3. {
                    palette.foreground
                } else {
                    palette.border
                })
                .w(px(((*level + 60.).clamp(0., 60.) / 60.) * 130.))
        }));
    let apply_click = cx.listener(|view, _, window, cx| apply(view, window, cx));
    let cancel_click = cx.listener(|view, _, window, cx| cancel(view, window, cx));
    crate::studio_dialog(
        "音声ミキサー",
        500.,
        palette,
        div()
            .id("mixer-dialog-content")
            .track_focus(&focus)
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .child(
                div()
                    .text_color(palette.muted)
                    .child(format!("対象: {track_name}")),
            )
            .child(meter)
            .children(rows)
            .child(
                div()
                    .id("mixer-duck-source")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(145.)).child("ダッキング元"))
                    .child(file_button(
                        if edit.audio.duck_voices { "ボイス連動".to_owned() } else { duck_track.to_owned() },
                        "mixer-duck-source-button",
                        palette,
                        duck_click,
                    ).max_w(px(148.)).truncate())
                    .child(file_button(if edit.audio.duck_voices { "連動を解除" } else { "全話者に連動" },
                        "mixer-voices", palette, cx.listener(|view, _, _, cx| adjust(view, 8, 0., cx)))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .child(file_button(
                        "キャンセル",
                        "mixer-cancel",
                        palette,
                        cancel_click,
                    ))
                    .child(file_button("適用", "mixer-apply", palette, apply_click)),
            ),
    )
}
