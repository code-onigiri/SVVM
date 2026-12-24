use super::{Gallery, file_button, restart_playback_from_cursor, schedule_autosave, select_only, toggle_playback};
use crate::document::{EditCommand, Track};
use std::collections::BTreeSet;
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px, rgba};

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    inputs: Option<[(Entity<TextInput>, Subscription); 3]>,
    target: Target,
    error: Option<&'static str>,
}

enum Target {
    Settings(u64),
    Remove { track_ids: BTreeSet<u64>, count: usize, name: String },
    ResetLayers,
    RemoveScene { index: usize, message: String },
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.inputs.as_ref().is_some_and(|inputs| inputs.iter().any(|(input, _)| input.read(cx).is_composing()))
    }
}


pub(super) fn select_header(view: &mut Gallery, id: u64, index: usize, modifiers: gpui::Modifiers) {
    if modifiers.shift && let Some(anchor) = view.project.tracks.iter().position(|t| Some(t.id) == view.active_layer) {
        view.extra_layers.clear();
        view.extra_layers.extend(view.project.tracks[anchor.min(index)..=anchor.max(index)].iter()
            .map(|track| track.id).filter(|id| Some(*id) != view.active_layer));
    } else if modifiers.secondary() && view.active_layer.is_some() {
        if view.active_layer == Some(id) {
            view.active_layer = view.extra_layers.pop_first();
        } else if !view.extra_layers.remove(&id) {
            view.extra_layers.insert(id);
        }
    } else {
        super::activate_layer(view, id);
    }
}

fn selected(view: &Gallery, id: u64) -> impl DoubleEndedIterator<Item = &Track> {
    view.project.tracks.iter().filter(move |t|
        t.id == id || view.active_layer == Some(t.id) || view.extra_layers.contains(&t.id))
}

pub(super) fn item_ids(view: &Gallery, id: u64) -> impl Iterator<Item = u64> + '_ {
    selected(view, id).flat_map(|track| track.clips.iter().map(|clip| clip.id))
}

pub(super) fn can_move(view: &Gallery, id: u64, down: bool) -> bool {
    let tracks = &view.project.tracks;
    let edge = if down { tracks.last() } else { tracks.first() };
    edge.is_some_and(|t| t.id != id && view.active_layer != Some(t.id) && !view.extra_layers.contains(&t.id))
}

pub(super) fn show_layers(view: &mut Gallery, only: Option<u64>, cx: &mut Context<Gallery>) {
    let flags: Vec<_> = view.project.tracks[..view.project.used_layers()].iter()
        .filter_map(|track| {
            let visible = only.is_none_or(|id| id == track.id);
            (track.visible != visible).then_some((track.id, visible, track.muted))
        }).collect();
    if flags.is_empty() { return; }
    if view.history.execute(&mut view.project, EditCommand::SetTrackFlagsMany(flags)).is_ok() {
        view.status = if only.is_some() { "指定したレイヤー以外を非表示にしました" } else { "すべてのレイヤーを表示しました" };
        schedule_autosave(view, cx);
        restart_playback_from_cursor(view, cx);
    } else {
        view.status = "レイヤーの表示状態を変更できません";
    }
    cx.notify();
}

pub(super) fn reset_layers(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let changed = view.project.tracks.iter().any(|track|
        !track.name.is_empty() || track.color_argb != crate::document::DEFAULT_TRACK_COLOR
            || track.volume != 100.0 || !track.visible || track.muted);
    if !changed { return; }
    let focus = cx.focus_handle();
    window.focus(&focus);
    view.track_edit = Some(Edit { focus, inputs: None, target: Target::ResetLayers, error: None });
    cx.notify();
}

pub(super) fn add(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(id) = view.project.tracks.iter().map(|track| track.id).max().unwrap_or(0).checked_add(1) else {
        view.status = "レイヤーIDを作成できません";
        cx.notify();
        return;
    };
    let selected = view.active_layer.or_else(|| super::selected_clip_in_project(view).map(|(id, _)| id));
    let index = view.project.tracks.iter().position(|track| Some(track.id) == selected)
        .map_or_else(|| view.project.used_layers(), |index| index + 1);
    if view.history.execute(&mut view.project, EditCommand::InsertTracks { index, tracks: vec![Track::empty_layer(id)] }).is_ok() {
        super::activate_layer(view, id);
        view.reveal_layer(index);
        view.status = "レイヤーを追加しました";
        schedule_autosave(view, cx);
    } else {
        view.status = "レイヤーを追加できません";
    }
    cx.notify();
}

pub(super) fn move_by(view: &mut Gallery, track_id: u64, delta: isize, cx: &mut Context<Gallery>) {
    let track_ids = selected(view, track_id).map(|t| t.id).collect();
    if view.history.execute(&mut view.project, EditCommand::MoveTracks { track_ids, delta }).is_ok() {
        if let Some(index) = view.project.tracks.iter().position(|track| track.id == track_id) {
            view.reveal_layer(index);
        }
        view.status = "レイヤーの順序を変更しました";
        schedule_autosave(view, cx);
        cx.notify();
    }
}

pub(super) fn rename(view: &mut Gallery, track_id: u64, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(track) = view.project.tracks.iter().find(|track| track.id == track_id) else { return };
    let inputs = [
        track.name.clone(),
        format!("#{:08X}", track.color_argb),
        track.volume.to_string(),
    ].map(|value| {
        let input = cx.new(|cx| TextInput::new(value, view.theme, cx));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            TextInputEvent::Cancel => cancel(view, window, cx),
            TextInputEvent::Submit => finish_settings(view, window, cx),
        });
        (input, subscription)
    });
    let focus = cx.focus_handle();
    window.focus(&inputs[0].0.read(cx).focus_handle(cx));
    view.track_edit = Some(Edit { focus, inputs: Some(inputs), target: Target::Settings(track_id), error: None });
    cx.notify();
}

pub(super) fn remove_scene(view: &mut Gallery, index: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.is_playing { toggle_playback(view, cx); }
    let p = &view.project;
    let Some(scene) = p.editor_timeline(index, view.active_scene_index) else { return };
    let count: usize = scene.tracks.iter().map(|t| t.clips.len()).sum();
    let refs = p.tracks.iter().chain(p.additional_scenes.iter().flat_map(|s| &s.tracks))
        .flat_map(|t| &t.clips).filter(|c| c.scene_ref == Some(index)).count();
    if count == 0 && refs == 0 {
        super::delete_scene(view, index, cx);
        return;
    }
    let title = &p.scene(index).unwrap().title;
    let mut message = format!("シーン「{title}」と中のアイテム {count} 件を削除しますか？");
    if refs != 0 { message.push_str(&format!(" 他のシーンから参照するアイテム {refs} 件も削除されます。")); }
    let focus = cx.focus_handle();
    window.focus(&focus);
    view.track_edit = Some(Edit { focus, inputs: None, target: Target::RemoveScene { index, message }, error: None });
    cx.notify();
}

pub(super) fn remove(view: &mut Gallery, track_id: u64, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(index) = view.project.tracks.iter().position(|track| track.id == track_id) else { return };
    let track_ids: BTreeSet<_> = selected(view, track_id).map(|track| track.id).collect();
    let count = selected(view, track_id).map(|track| track.clips.len()).sum();
    if count == 0 && track_ids.len() == 1 {
        remove_now(view, track_ids, cx);
    } else {
        let track = &view.project.tracks[index];
        let name = if track_ids.len() > 1 { format!("選択した {} レイヤー", track_ids.len()) }
            else if track.name.is_empty() { format!("レイヤー {index:02}") }
            else { format!("「{}」", track.name) };
        let focus = cx.focus_handle();
        window.focus(&focus);
        view.track_edit = Some(Edit { focus, inputs: None,
            target: Target::Remove { track_ids, count, name }, error: None });
    }
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.track_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn finish_settings(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.track_edit.as_mut() else { return };
    if edit.is_composing(cx) { return; }
    let (Target::Settings(track_id), Some(inputs)) = (&edit.target, &edit.inputs) else { return };
    let track_id = *track_id;
    let name = inputs[0].0.read(cx).text().trim().to_owned();
    let color = inputs[1].0.read(cx).text().trim();
    let volume = inputs[2].0.read(cx).text().trim();
    let color_argb = if let Some(hex) = color.strip_prefix('#') {
        match hex.len() {
            6 => u32::from_str_radix(hex, 16).ok().map(|rgb| 0xff00_0000 | rgb),
            8 => u32::from_str_radix(hex, 16).ok(),
            _ => None,
        }
    } else { None };
    let volume = crate::normalize_number(volume).parse::<f64>().ok().filter(|volume| volume.is_finite() && (0.0..=10_000.0).contains(volume));
    if color_argb.is_none() {
        edit.error = Some("色は #AARRGGBB または #RRGGBB で入力してください。");
    } else if volume.is_none() {
        edit.error = Some("音量は0〜10000の有限数で入力してください。");
    } else {
        let color_argb = color_argb.unwrap();
        let volume = volume.unwrap();
        let previous_volume = view.project.tracks.iter().find(|track| track.id == track_id).map(|track| track.volume);
        let changed = view.project.tracks.iter().find(|track| track.id == track_id)
            .is_some_and(|track| track.name != name || track.color_argb != color_argb || track.volume != volume);
        if changed {
            if view.history.execute(&mut view.project, EditCommand::SetTrackSettings {
                track_id, name, color_argb, volume,
            }).is_ok() {
                view.status = "レイヤー設定を変更しました";
                schedule_autosave(view, cx);
                if previous_volume.is_some_and(|previous| previous != volume) {
                    restart_playback_from_cursor(view, cx);
                }
            } else {
                edit.error = Some("レイヤー設定を変更できませんでした。");
                cx.notify();
                return;
            }
        }
        cancel(view, window, cx);
        return;
    }
    cx.notify();
}

fn remove_now(view: &mut Gallery, track_ids: BTreeSet<u64>, cx: &mut Context<Gallery>) {
    if view.history.execute(&mut view.project, EditCommand::RemoveTracks { track_ids }).is_ok() {
        select_only(view, None);
        if view.is_playing { toggle_playback(view, cx); }
        view.status = "レイヤーを削除しました";
        schedule_autosave(view, cx);
    } else {
        view.status = "レイヤーを削除できません";
    }
    cx.notify();
}

fn confirm_reset_layers(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(Edit { target: Target::ResetLayers, .. }) = view.track_edit.take() else { return };
    let states = view.project.tracks[..view.project.used_layers()].iter().map(|track| (
        track.id, String::new(), crate::document::DEFAULT_TRACK_COLOR, 100.0, true, false,
    )).collect();
    if view.history.execute(&mut view.project, EditCommand::SetTrackStateMany(states)).is_ok() {
        view.status = "全レイヤーの設定を初期化しました";
        schedule_autosave(view, cx);
        restart_playback_from_cursor(view, cx);
    } else {
        view.status = "レイヤー設定を初期化できません";
    }
    window.focus(&view.focus_handle);
    cx.notify();
}

fn confirm_remove(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(Edit { target: Target::Remove { track_ids, .. }, .. }) = view.track_edit.take() else { return };
    remove_now(view, track_ids, cx);
    window.focus(&view.focus_handle);
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let settings = matches!(&edit.target, Target::Settings(_));
    let (title, message) = match &edit.target {
        Target::Settings(_) => ("レイヤー設定", None),
        Target::RemoveScene { message, .. } => ("シーンを削除", Some(message.clone())),
        Target::Remove { count, name, .. } => ("レイヤーを削除", Some(format!("{name}と、その中のアイテム {count} 件を削除しますか？"))),
        Target::ResetLayers => ("全レイヤーの設定を初期化", Some("すべてのレイヤー名・色・音量・表示・ミュート状態を初期値に戻します。この操作は元に戻せます。".to_owned())),
    };
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("track-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(520.)).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header(title, theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().flex().flex_col().gap(px(10.)).p(px(12.)).text_size(px(12.))
                .when_some(message, |this, message| this.child(div().text_color(palette.foreground).child(message)))
                .when(settings, |this| {
                    let inputs = edit.inputs.as_ref().unwrap();
                    this.child(div().flex().items_center().gap(px(8.)).child(div().w(px(132.)).flex_shrink_0().child("レイヤー名")).child(div().flex_1().child(inputs[0].0.clone())))
                        .child(div().flex().items_center().gap(px(8.)).child(div().w(px(132.)).flex_shrink_0().child("色（#AARRGGBB）")).child(div().flex_1().child(inputs[1].0.clone())))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().w(px(132.)).flex_shrink_0().child("音量（%）"))
                        .child(div().flex_1().on_scroll_wheel(crate::wheel::field(cx, &inputs[2].0, 0., 10000., 1.)).child(inputs[2].0.clone())))
                })
                .children(edit.error.map(|error| div().text_color(palette.foreground).child(error)))
                .child(div().flex().justify_end().gap(px(6.))
                    .child(file_button("キャンセル", "cancel-track-edit", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                    .child(match edit.target {
                        Target::Settings(_) => file_button("変更", "commit-track-settings", palette, cx.listener(|view, _, window, cx| finish_settings(view, window, cx))).into_any_element(),
                        Target::Remove { .. } => file_button("削除", "confirm-track-remove", palette, cx.listener(|view, _, window, cx| confirm_remove(view, window, cx))).into_any_element(),
                        Target::RemoveScene { index, .. } => file_button("削除", "confirm-scene-remove", palette,
                            cx.listener(move |view, _, window, cx| {
                                super::delete_scene(view, index, cx);
                                window.focus(&view.focus_handle);
                            })).into_any_element(),
                        Target::ResetLayers => file_button("初期化", "confirm-reset-layers", palette, cx.listener(|view, _, window, cx| confirm_reset_layers(view, window, cx))).into_any_element(),
                    })))))
}
