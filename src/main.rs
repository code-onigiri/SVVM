use gpui::{
    App, Application, Context, ElementId, FocusHandle, MouseButton, PathPromptOptions, Render,
    SharedString, Timer, Window, WindowDecorations, WindowOptions, div, img,
    prelude::*, px, rgb, rgba, size,
};

mod icons;
use icons::Icon;
mod clipboard;
mod clipping;
mod blend;
mod audio;
mod meter;
mod meter_dsp;
mod meter_ui;
mod audio_spectrum;
mod cli;
mod psd;
mod obs;
mod obs_keys;
mod spine;
mod production_tools;
mod anchors;
mod vvproj;
mod exo;
mod credits;
mod labels;
mod watch_input;
mod auto_sfx;
mod numeric_motion;
mod array_shapes;
mod letter_motion;
mod document;
mod export;
mod recovery;
mod setup;
mod file_menu;
mod native_menu;
mod portrait;
mod portrait_timeline;
mod subtitles;
mod scenario;
mod regenerate;
mod expression_editor;
mod voice;
mod voice_defaults;
mod playback_clock;
mod preview_queue;
mod gpu_preview;
mod media_bin;
mod curves;
mod mixer;
mod render_queue;
mod hardware;
mod transcribe;
mod tracking;
mod camera;
mod speed;
use preview_queue::{queue_preview, schedule_preview};
mod playback_editor;
mod waveform;
mod wheel;
mod ymmp;
mod ymmp_voice;
mod ymmp_caption;
mod ymmp_patch;
mod thumbnail;
mod media_audio;
mod lipsync;
mod ymmp_export;
mod ymmp_animation;
mod ymmp_effects;
mod ymmp_time;
mod scene_render;
mod scene_template;
mod scene_anchor;
mod scene_preview;
mod relink;
mod caption_layout;
mod caption_ranges;
mod caption_tags;
mod caption_style;
mod preset_pack;
mod timer;
mod effect_editor;
mod standard;
mod clip_selection;
mod item_menu;
mod timeline_menu;
use timeline_menu::{gap_menu_entries, global_track_entries, space_menu_entry, timeline_menu, track_menu, track_menu_entries};
mod item_markers;
mod item_arrange;
mod item_duplicate;
mod item_placement;
mod character_editor;
mod plugins;
mod plugin_editor;
mod packages;
use plugins::launch_plugin;
use plugins::live::{clear_plugin_preview, preview_plugin_effect};
mod scenario_editor;
mod script_list;
use script_list::cloud_sync;
mod mouth_editor;
mod srt_actions;
mod clip_template;
mod template_actions;
mod relink_editor;
mod track_editor;
mod field_editor;
mod item_color_editor;
mod preview_position;
mod preview_menu;
mod property_menu;
mod popup;
mod workspace;
mod dock;
use dock::{EditorPane, focus_dialogue};
mod layout;
mod timeline_grid;
mod timeline_snap;
mod export_range;
mod export_range_editor;
mod export_sidecars;
mod export_dialog;
mod media_inventory;
mod voice_list;
mod ripple;
mod space_editor;
mod project_open;
 mod shape_raster;
 mod shape_editor;
 mod svg_shape;
 mod ymmp_actions;
mod item_search;
mod search_editor;
mod dialogue;
mod character_item;
mod recent_media;
mod text_file;
mod media_import;
use media_import::{import_paths, media_direction_toggle, open_media_import, probe_import_media};
mod shortcuts;
mod shortcut_editor;
use std::borrow::Cow;
use std::collections::BTreeSet;
use document::{LayerItem, TransitionSide, TransitionStyle};
use document::{
    Clip, ClipEffect, ClipKind, EditCommand, History, InterpolationMode, Project, Track, TransformProperty,
};
use dynamic_aero2_for_gpui::{Palette, ThemeKind, controls, text_input::{self, TextInput, TextInputEvent}};
use gpui::Focusable;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::path::Path;
use std::rc::Rc;
use workspace::WaveformVisibility;

type ButtonAction = dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static;

fn button_click_handler(
    action: Rc<ButtonAction>,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| action(event, window, cx)
}

fn button_key_handler(
    action: Rc<ButtonAction>,
) -> impl Fn(&gpui::KeyDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
            window.prevent_default();
            cx.stop_propagation();
            action(&gpui::ClickEvent::default(), window, cx);
        }
    }
}

const TIMELINE_WINDOW_X: f32 = 100.0;
const MIN_TIMELINE_ZOOM: f32 = 0.00001;
const MAX_TIMELINE_ZOOM: f32 = 1024.;
const MAX_PREVIEW_ZOOM: f32 = 64.;
const MAX_LAYER_HEIGHT: f32 = 16_384.;
const INSPECTOR_ROW_HEIGHT: f32 = 26.;
const INSPECTOR_PADDING: f32 = 8.;
const INSPECTOR_LABEL_WIDTH: f32 = 80.;
const INSPECTOR_SLIDER_START: f32 = INSPECTOR_PADDING + INSPECTOR_LABEL_WIDTH + 67. + 12.;

#[derive(Clone, Copy, PartialEq)]
enum EditorMenu {
    File,
    Edit,
    Layout,
    Tools,
    Help,
    Timeline { position: gpui::Point<gpui::Pixels>, track_id: Option<u64>, cursor_split_frame: Option<u64> },
    PreviewContext { position: gpui::Point<gpui::Pixels> },
    PropertyContext { position: gpui::Point<gpui::Pixels>, clip_id: u64, property: Property },
    Track { position: gpui::Point<gpui::Pixels>, track_id: Option<u64> },
    Scene { position: gpui::Point<gpui::Pixels>, index: usize },
    SceneSource { adding: bool },
    SceneUses(usize),
    RecentMedia(gpui::Bounds<gpui::Pixels>),
    PreviewZoom(gpui::Bounds<gpui::Pixels>),
    PreviewSpeed(gpui::Bounds<gpui::Pixels>),
    ControlPoints(gpui::Bounds<gpui::Pixels>),
    FrameImage(gpui::Bounds<gpui::Pixels>),
    Waveform(gpui::Bounds<gpui::Pixels>),
    Blend(gpui::Bounds<gpui::Pixels>),
    PortraitCharacter(gpui::Bounds<gpui::Pixels>),
    TransitionType(gpui::Bounds<gpui::Pixels>),
    TransitionEasing(gpui::Bounds<gpui::Pixels>),
    TimerFormat(gpui::Bounds<gpui::Pixels>),
    AddEffect { bounds: gpui::Bounds<gpui::Pixels>, audio: bool },
    EffectAnimation { position: gpui::Point<gpui::Pixels>, clip_id: u64, index: usize, parameter: usize },
    Interpolation {
        position: gpui::Point<gpui::Pixels>,
        clip_id: u64,
        property: Property,
        frame: u64,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum EditBranch { Preview, Items, Voice, Timeline }

impl EditBranch {
    const ROWS: [(Self, &'static str); 4] = [
        (Self::Preview, "プレビュー操作"),
        (Self::Items, "アイテム操作"),
        (Self::Voice, "ボイス操作"),
        (Self::Timeline, "タイムライン"),
    ];
}

#[derive(Clone, Copy)]
enum HelpPage {
    QuickStart,
    Setup,
    Shortcuts,
    About,
    PluginResult,
    ProjectError,
}

impl EditorMenu {
    const HEADERS: [(Self, &'static str, f32); 5] = [
        (Self::File, "ファイル(F)", 74.),
        (Self::Edit, "編集(E)", 53.),
        (Self::Layout, "レイアウト(L)", 84.),
        (Self::Tools, "ツール(T)", 62.),
        (Self::Help, "ヘルプ(H)", 64.),
    ];

    fn header_index(self) -> Option<usize> {
        Self::HEADERS.iter().position(|&(menu, _, _)| menu == self)
    }

    fn adjacent_header(self, forward: bool) -> Option<Self> {
        let index = self.header_index()?;
        let count = Self::HEADERS.len();
        Some(Self::HEADERS[(index + if forward { 1 } else { count - 1 }) % count].0)
    }

    fn left(self) -> f32 {
        2. + Self::HEADERS.iter().take_while(|(menu, _, _)| *menu != self)
            .map(|(_, _, width)| width).sum::<f32>()
    }
}

#[test]
fn menu_navigation_wraps_without_leaving_context_menus() {
    assert!(EditorMenu::Help.adjacent_header(true) == Some(EditorMenu::File));
    assert!(EditorMenu::File.adjacent_header(false) == Some(EditorMenu::Help));
    assert!(EditorMenu::Layout.adjacent_header(false) == Some(EditorMenu::Edit));
    assert!(EditorMenu::SceneSource { adding: true }.adjacent_header(true).is_none());
}

#[derive(Clone, Copy)]
enum PlayheadAction { Select, Copy, Cut, Delete }

#[derive(Clone, Copy)]
enum EditorCommand {
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    CopyLayers { track_id: u64, cut: bool },
    PasteLayers(u64),
    SelectLayerItems(u64),
    SelectAll,
    SelectSide { right: bool },
    SelectNeighbor(clip_selection::Direction),
    PlayheadItems(PlayheadAction),
    Delete,
    RippleDelete { all_tracks: bool },
    DeleteIsolated,
    ResetLength,
    CloseGap { track_id: Option<u64>, all_gaps: bool },
    Group,
    Ungroup,
    Split { all_tracks: bool },
    SplitAtCursor { frame: u64 },
    TrimHead,
    TrimTail,
    PlayPause,
    ToggleRepeat,
    StopPlayback,
    ReloadPlayer,
    SeekStart,
    SeekEnd,
    StepFrame { forward: bool },
    SeekEditPoint { forward: bool },
    StepSecond { forward: bool },
    PreviewSpeed { step: i8 },
    ScrollLayer { down: bool },
    ResizeLayer { taller: bool },
    SwitchScene { forward: bool },
    PreviewZoom { factor: Option<f32> },
}

fn run_editor_command(view: &mut Gallery, command: EditorCommand, window: &Window, cx: &mut Context<Gallery>) {
    let changed = match command {
        EditorCommand::Undo | EditorCommand::Redo => {
            let redo = matches!(command, EditorCommand::Redo);
            let switched = view.history.pending(redo).is_some_and(|(scene, _)| *scene != view.active_scene_index);
            let pending = view.history.pending(redo).map(|(_, command)| command);
            let scene_swap = if let Some(EditCommand::SwapScenes { left }) = pending { Some(*left) } else { None };
            let scene_change = match pending {
                Some(EditCommand::DeleteScene { index, .. }) => Some((*index, 1, false)),
                Some(EditCommand::RestoreScene { index, .. }) => Some((*index, 1, true)),
                Some(EditCommand::InsertSceneTemplate { index, scenes }) => Some((*index, scenes.len(), true)),
                Some(EditCommand::RemoveSceneTemplate { index, count }) => Some((*index, *count, false)),
                _ => None,
            };
            let old_rate = [view.project.frame_rate_num, view.project.frame_rate_den];
            match if redo { view.history.redo(&mut view.project) } else { view.history.undo(&mut view.project) } {
                Ok(true) => {
                    preview_queue::invalidate_cache();
                    view.status = if redo { "Redo" } else { "Undo" };
                    if let Some(left) = scene_swap { sync_scene_swap(view, left); }
                    if let Some((index, count, insert)) = scene_change {
                        if insert { view.scene_windows.insert(index, count); }
                        else { view.scene_windows.remove(index, count); }
                        sync_scene_count(view);
                    } else if switched {
                        view.active_scene_index = view.project.selected_timeline_index;
                        reset_scene_local_state(view);
                    }
                    view.extra_layers.retain(|id| view.project.tracks.iter().any(|track| track.id == *id));
                    if view.active_layer.is_some_and(|id| !view.project.tracks.iter().any(|track| track.id == id)) {
                        view.active_layer = view.extra_layers.pop_first();
                    }
                    view.extra_clips.retain(|id| view.project.tracks.iter().any(|track| track.clips.iter().any(|clip| clip.id == *id)));
                    if view.selected_clip.is_some_and(|id| !view.project.tracks.iter().any(|track| track.clips.iter().any(|clip| clip.id == id))) {
                        view.selected_clip = view.extra_clips.pop_first();
                    }
                    view.reveal_selected_layer();
                    if scene_change.is_none() && !switched { retime_timeline_cursor(view, old_rate); }
                    restart_playback_from_cursor(view, cx);
                    true
                }
                Ok(false) => {
                    view.status = if redo { "Nothing to redo" } else { "Nothing to undo" };
                    false
                }
                Err(_) => {
                    view.status = if redo { "Could not redo" } else { "Could not undo" };
                    false
                }
            }
        }
        EditorCommand::SelectLayerItems(track_id) => {
            let mut ids: BTreeSet<_> = track_editor::item_ids(view, track_id).collect();
            select_only(view, ids.pop_first());
            view.extra_clips = ids;
            view.status = "レイヤーのアイテムを選択しました";
            false
        }
        EditorCommand::Copy | EditorCommand::Cut | EditorCommand::CopyLayers { .. }
        | EditorCommand::PlayheadItems(PlayheadAction::Copy | PlayheadAction::Cut) => {
            let selected = match command {
                EditorCommand::CopyLayers { track_id, .. } => track_editor::item_ids(view, track_id).collect(),
                EditorCommand::PlayheadItems(_) => clip_selection::overlapping_groups(view),
                _ => clip_selection::selected(view),
            };
            if selected.is_empty() { return; }
            let cut = matches!(command, EditorCommand::Cut | EditorCommand::CopyLayers { cut: true, .. }
                | EditorCommand::PlayheadItems(PlayheadAction::Cut));
            let copy = clipboard::ClipCopy::new(&view.project, &selected).and_then(|mut copy| {
                copy.remember_selection(view.selected_clip);
                if cut {
                    copy.remove_originals(&mut view.project, &mut view.history)?;
                }
                Ok(copy)
            });
            match copy {
                Ok(copy) => {
                    view.clipboard = Some(copy);
                    view.status = match command {
                        EditorCommand::CopyLayers { .. } => {
                            view.extra_layers.clear();
                            if cut { "レイヤーのアイテムを切り取りました" } else { "レイヤーのアイテムをコピーしました" }
                        }
                        EditorCommand::PlayheadItems(_) if cut => "再生位置のアイテムを切り取りました",
                        EditorCommand::PlayheadItems(_) => "再生位置のアイテムをコピーしました",
                        _ if cut => "選択アイテムを切り取りました",
                        _ => "選択アイテムをコピーしました",
                    };
                    if cut {
                        clip_selection::unselect_removed(view, &selected);
                        restart_playback_from_cursor(view, cx);
                    }
                    cut
                }
                Err(error) => {
                    view.status = if cut { "アイテムを切り取れませんでした" } else { "アイテムをコピーできませんでした" };
                    view.project_io_error = Some(error);
                    false
                }
            }
        }
        EditorCommand::Paste | EditorCommand::PasteLayers(_) => match view.clipboard.as_ref().map(|copy| {
            if let EditorCommand::PasteLayers(id) = command {
                copy.paste_layers(&mut view.project, &mut view.history, id)
            } else {
                let frame = view.project.current_frame;
                copy.paste(&mut view.project, &mut view.history, frame, view.active_layer)
            }
        }) {
            Some(Ok(ids)) => {
                let focus = view.clipboard.as_ref().and_then(|copy| copy.pasted_focus(&ids));
                clip_selection::select_added(view, ids, focus);
                view.reveal_selected_layer();
                view.status = "アイテムを貼り付けました";
                restart_playback_from_cursor(view, cx);
                true
            }
            Some(Err(error)) => {
                view.status = "アイテムを貼り付けられませんでした";
                view.project_io_error = Some(error);
                false
            }
            None => { view.status = "Clipboard is empty"; false }
        },
        EditorCommand::SelectAll | EditorCommand::SelectSide { .. } => {
            let (side, status) = match command {
                EditorCommand::SelectSide { right: false } => (Some(false), "再生位置より左のアイテムを選択しました"),
                EditorCommand::SelectSide { right: true } => (Some(true), "再生位置以降のアイテムを選択しました"),
                _ => (None, "すべてのアイテムを選択しました"),
            };
            view.status = if clip_selection::select_at_playhead(view, side) { status } else { "該当するアイテムはありません" };
            false
        }
        EditorCommand::PlayheadItems(PlayheadAction::Select) => {
            if clip_selection::select_overlapping(view) { view.status = "再生位置のアイテムを選択しました"; }
            false
        }
        EditorCommand::SelectNeighbor(direction) => {
            let viewport = timeline_visible_frames(view);
            if let Some((layer, clip)) = view.selected_clip.and_then(|id| {
                direction.target(&view.project, id, view.timeline_origin_frame, viewport, &view.folded_layers())
            }) {
                let id = clip.id;
                let start = clip.start_frame;
                let end = start.saturating_add(clip.duration_frames);
                if view.extra_clips.remove(&id) {
                    view.extra_clips.extend(view.selected_clip.replace(id));
                } else {
                    select_only(view, Some(id));
                }
                view.reveal_layer(layer);
                if end <= view.timeline_origin_frame {
                    view.timeline_origin_frame = start;
                    view.timeline_fraction = 0.;
                } else if start >= view.timeline_origin_frame.saturating_add(viewport) {
                    view.timeline_origin_frame = end.saturating_sub(viewport).min(start);
                    view.timeline_fraction = 0.;
                }
                view.status = "隣接アイテムを選択しました";
            }
            false
        }
        EditorCommand::SwitchScene { forward } => {
            if let Some(index) = adjacent_scene(view.active_scene_index, view.project.additional_scenes.len(), forward) {
                switch_active_scene(view, index, cx);
            }
            false
        }
        EditorCommand::Delete | EditorCommand::PlayheadItems(PlayheadAction::Delete) => {
            let ids = if matches!(command, EditorCommand::Delete) {
                clip_selection::selected(view)
            } else {
                clip_selection::overlapping_groups(view)
            };
            delete_clips(view, &ids)
        }
        EditorCommand::ResetLength => {
            playback_editor::reset_length(view, cx);
            return;
        }
        EditorCommand::DeleteIsolated => {
            let selected = clip_selection::selected(view);
            match ripple::delete_isolated(&view.project, &selected).and_then(|(edit, kept)| {
                view.history.execute(&mut view.project, edit)?;
                Ok(kept)
            }) {
                Ok(kept) => {
                    let focus = view.selected_clip.filter(|id| kept.contains(id));
                    clip_selection::select_added(view, kept, focus);
                    restart_playback_from_cursor(view, cx);
                    view.status = "孤立区間を削除しました";
                    true
                }
                Err(error) => {
                    report_project_error(view, "孤立区間を削除できませんでした", error);
                    false
                }
            }
        }
        EditorCommand::RippleDelete { all_tracks } => {
            let selected = clip_selection::selected(view);
            if let Some((edit, frame)) = ripple::delete(&view.project, &selected, all_tracks, view.project.current_frame) {
                if view.history.execute(&mut view.project, edit).is_ok() {
                    select_only(view, None);
                    view.project.current_frame = frame;
                    restart_playback_from_cursor(view, cx);
                    view.status = "削除して左寄せしました";
                    true
                } else {
                    view.status = "左寄せできませんでした";
                    false
                }
            } else { false }
        }
        EditorCommand::CloseGap { track_id, all_gaps } => {
            let at = (!all_gaps).then_some(view.project.current_frame);
            if let Some(edit) = ripple::gap(&view.project, track_id, at) {
                let seek = at.filter(|_| track_id.is_none())
                    .and_then(|frame| ripple::gap_start(&view.project, None, frame));
                if view.history.execute(&mut view.project, edit).is_ok() {
                    if let Some(frame) = seek { view.project.current_frame = frame; }
                    restart_playback_from_cursor(view, cx);
                    view.status = "隙間を削除しました";
                    true
                } else {
                    view.status = "隙間を削除できませんでした";
                    false
                }
            } else { false }
        }
        EditorCommand::Group => clip_selection::make_group(view),
        EditorCommand::Ungroup => clip_selection::break_groups(view),
        EditorCommand::Split { .. } | EditorCommand::SplitAtCursor { .. } => {
            let cursor = match command { EditorCommand::SplitAtCursor { frame } => Some(frame), _ => None };
            let selected = (!matches!(command, EditorCommand::Split { all_tracks: true })).then(|| clip_selection::selected(view));
            let frame = cursor.unwrap_or(view.project.current_frame);
            match view.project.split_clips(frame, selected.as_ref()) {
                Ok(Some((edit, right))) => {
                    let focus = view.selected_clip.and_then(|id| clip_selection::split_focus(&view.project, &edit, id, frame));
                    if view.history.execute(&mut view.project, edit).is_ok() {
                        clip_selection::select_added(view, right.into_iter().collect(), focus);
                        restart_playback_from_cursor(view, cx);
                        view.status = if cursor.is_some() { "マウス位置で分割しました" } else { "再生位置で分割しました" };
                        true
                    } else {
                        view.status = "クリップを分割できませんでした";
                        false
                    }
                }
                Err(_) => { view.status = "クリップを分割できませんでした"; false }
                Ok(None) => false,
            }
        }
        EditorCommand::TrimHead | EditorCommand::TrimTail => {
            match cut_at_playhead(view, command) {
                Ok(status) => {
                    view.status = status;
                    true
                }
                Err(status) => {
                    view.status = status;
                    false
                }
            }
        }
        EditorCommand::PlayPause => {
            if view.is_playing {
                finish_preview_playback(view, view.project.current_frame, cx);
                view.status = "一時停止";
            } else {
                toggle_playback(view, cx);
            }
            false
        }
        EditorCommand::ToggleRepeat => {
            view.repeat_preview = !view.repeat_preview;
            save_workspace(view);
            false
        }
        EditorCommand::ReloadPlayer => {
            invalidate_media(view);
            schedule_preview(view, cx);
            restart_playback_from_cursor(view, cx);
            view.status = "プレイヤーの再読み込みを開始しました";
            false
        }
        EditorCommand::StopPlayback => {
            view.is_playing = false;
            view.playback_generation = view.playback_generation.wrapping_add(1);
            view.playback_started_at = None;
            kill_audio_child(view);
            view.project.current_frame = 0;
            view.status = "再生を停止しました";
            schedule_preview(view, cx);
            false
        }
        EditorCommand::SeekStart => { set_playhead(view, 0, cx); false }
        EditorCommand::SeekEnd => {
            set_playhead(view, export_range::scene_frames(&view.project), cx);
            false
        }
        EditorCommand::StepFrame { forward } => {
            let frame = if forward { view.project.current_frame.saturating_add(1) }
                        else { view.project.current_frame.saturating_sub(1) };
            set_playhead(view, frame, cx);
            false
        }
        EditorCommand::SeekEditPoint { forward } => {
            set_playhead(view, playback_clock::edit_point(&view.project, view.project.current_frame, forward), cx);
            false
        }
        EditorCommand::StepSecond { forward } => {
            let frame = playback_clock::step_second(view.project.current_frame, view.project.frame_rate_num, view.project.frame_rate_den, forward);
            set_playhead(view, frame, cx);
            false
        }
        EditorCommand::PreviewSpeed { step } => {
            let speeds = &playback_clock::PREVIEW_SPEEDS;
            let index = speeds.partition_point(|&(speed, _)| speed < view.preview_speed);
            let speed = if step == 0 { 100 } else {
                speeds[index.saturating_add_signed(step as isize).min(speeds.len() - 1)].0
            };
            set_preview_speed(view, speed, cx);
            false
        }
        EditorCommand::ResizeLayer { taller } => {
            let height = if taller {
                (view.layer_height + 1.).min(MAX_LAYER_HEIGHT)
            } else {
                (view.layer_height - 1.).max(14.)
            };
            if height != view.layer_height {
                set_layer_height(view, height);
                save_workspace(view);
            }
            false
        }
        EditorCommand::ScrollLayer { down } => {
            let scroll = view.timeline_scroll_handle();
            let offset = scroll.offset();
            let current_layer = (-f32::from(offset.y) / view.layer_height).floor();
            let target_layer = current_layer + if down { 1.0 } else { -1.0 };
            let top = px(target_layer * view.layer_height).clamp(px(0.0), scroll.max_offset().height);
            scroll.set_offset(gpui::point(offset.x, -top));
            false
        }
        EditorCommand::PreviewZoom { factor } => {
            view.preview_zoom = factor.map(|factor| {
                let (width, height) = view.preview_size();
                let (_, _, scale) = preview_canvas(width, height, view.project.width, view.project.height, view.preview_zoom);
                (scale * factor).clamp(0.01, scale.max(MAX_PREVIEW_ZOOM))
            });
            if view.preview_zoom.is_none() {
                view.preview_pan = gpui::Point::default();
            }
            false
        }
    };
    if matches!(command, EditorCommand::SeekStart | EditorCommand::SeekEnd | EditorCommand::StopPlayback
        | EditorCommand::StepFrame { .. } | EditorCommand::SeekEditPoint { .. } | EditorCommand::StepSecond { .. }) {
        reveal_playhead(view, window);
    }
    if changed {
        schedule_autosave(view, cx);
    }
    cx.notify();
}

fn timeline_visible_frames(view: &Gallery) -> u64 {
    let width = view.panel_bounds[EditorPane::Timeline as usize].w;
    ((width - TIMELINE_WINDOW_X).max(1.0) / view.timeline_zoom.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM)).ceil() as u64
}

fn reveal_playhead(view: &mut Gallery, _window: &Window) {
    let frames = timeline_visible_frames(view);
    let origin = playback_clock::seek_origin(view.timeline_origin_frame, frames, view.project.current_frame);
    if origin != view.timeline_origin_frame || origin == view.project.current_frame {
        view.timeline_origin_frame = origin;
        view.timeline_fraction = 0.;
    }
}

fn reveal_search_hit(view: &mut Gallery, clip_id: u64, window: &Window, cx: &mut Context<Gallery>) {
    let Some((index, frame)) = view.project.tracks.iter().enumerate().find_map(|(index, track)| {
        track.clips.iter().find(|clip| clip.id == clip_id).map(|clip| (index, clip.start_frame))
    }) else { return };
    select_only(view, Some(clip_id));
    set_playhead(view, frame, cx);
    reveal_playhead(view, window);
    view.reveal_layer(index);
    cx.notify();
}

fn selected_clip_in_project(view: &Gallery) -> Option<(u64, &Clip)> {
    let id = view.selected_clip?;
    view.project.tracks.iter().find_map(|track| track.clips.iter()
        .find(|clip| clip.id == id).map(|clip| (track.id, clip)))
}

fn apply_appearance(view: &mut Gallery, dialogue: bool, cx: &mut Context<Gallery>) {
    let Some(id) = view.selected_clip else { return };
    match view.project.appearance(id, dialogue).and_then(|edit| view.history.execute(&mut view.project, edit)) {
        Ok(_) => {
            view.status = "反映しました（Ctrl+Z で元に戻す）";
            schedule_autosave(view, cx);
        }
        Err(error) => report_project_error(view, "反映できませんでした", error),
    }
    cx.notify();
}
fn add_acting(view: &mut Gallery, build: fn(&Project, &Clip) -> Result<EditCommand, String>, cx: &mut Context<Gallery>) {
    let Some((_, base)) = selected_clip_in_project(view) else { return };
    match build(&view.project, base).and_then(|edit| view.history.execute(&mut view.project, edit)) {
        Ok(()) => {
            schedule_autosave(view, cx);
            view.status = "立ち絵にモーションを追加しました（Ctrl+Z で元に戻す）";
        }
        Err(error) => report_project_error(view, "モーションを追加できませんでした", error),
    }
    cx.notify();
}

fn create_portrait(view: &mut Gallery, single_dialogue: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, pose)) = selected_clip_in_project(view) else { return };
    let result = portrait_timeline::portrait_track(&view.project, pose, single_dialogue).and_then(|track| {
        let id = track.clips[0].id;
        let layer = view.project.used_layers();
        view.history.execute(&mut view.project, EditCommand::AddTracks { tracks: vec![track] })?;
        select_only(view, Some(id));
        view.reveal_layer(layer);
        window.focus(&view.focus_handle);
        schedule_autosave(view, cx);
        view.status = if single_dialogue { "このセリフの立ち絵を追加しました" } else { "セリフをまたぐ立ち絵を追加しました" };
        Ok(())
    });
    if let Err(error) = result { report_project_error(view, "立ち絵を追加できませんでした", error); }
    cx.notify();
}

fn change_dialogue_portrait(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    expression_editor::open(view, window, cx);
}

fn display_command(project: &Project, command: EditCommand) -> EditCommand {
    use document::ItemReplacement::ImageDisplay;
    let clip_id = match command {
        EditCommand::SetClipFade { clip_id, .. } | EditCommand::SetClipDepth { clip_id, .. }
        | EditCommand::SetClipBlend { clip_id, .. } | EditCommand::SetClipHidden { clip_id, .. }
        | EditCommand::SetClipFlipHorizontal { clip_id, .. }
        | EditCommand::SetClipClipping { clip_id, .. } | EditCommand::SetClipAlwaysOnTop { clip_id, .. } => clip_id,
        _ => return command,
    };
    let Some(run) = clip_selection::portrait_run(project, clip_id) else { return command };
    let first = &run[0];
    let display = ImageDisplay {
        depth: if let EditCommand::SetClipDepth { depth, .. } = command { depth } else { first.depth },
        blend: if let EditCommand::SetClipBlend { blend, .. } = command { blend } else { first.blend },
        fade: if let EditCommand::SetClipFade { fade, .. } = command { fade } else { first.fade },
        hidden: if let EditCommand::SetClipHidden { hidden, .. } = command { hidden } else { first.hidden },
        flip_horizontal: if let EditCommand::SetClipFlipHorizontal { flip_horizontal, .. } = command { flip_horizontal } else { first.flip_horizontal },
        clipping: if let EditCommand::SetClipClipping { clipping, .. } = command { clipping } else { first.clipping },
        always_on_top: if let EditCommand::SetClipAlwaysOnTop { always_on_top, .. } = command { always_on_top } else { first.always_on_top },
    };
    EditCommand::ReplaceItemFields { changes: run.iter().map(|pose| (pose.id, display.clone())).collect() }
}

fn toggle_clip_hidden(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    set_item_hidden(view, clip.id, !clip.hidden, matches!(clip.kind, ClipKind::Audio | ClipKind::Video), cx);
}

fn set_item_hidden(view: &mut Gallery, clip_id: u64, hidden: bool, audible: bool, cx: &mut Context<Gallery>) {
    let command = display_command(&view.project, EditCommand::SetClipHidden { clip_id, hidden });
    if view.history.execute(&mut view.project, command).is_ok() {
        view.status = if hidden { "アイテムを非表示にしました" } else { "アイテムを表示しました" };
        if audible { restart_playback_from_cursor(view, cx); }
        schedule_autosave(view, cx);
        cx.notify();
    }
}

fn preview_lock_selection(view: &Gallery) -> impl Iterator<Item = &Clip> {
    let ids = clip_selection::selected(view);
    view.project.tracks.iter().flat_map(|track| &track.clips).filter(move |clip| ids.contains(&clip.id))
}

fn toggle_preview_lock(view: &mut Gallery, grouped: bool, cx: &mut Context<Gallery>) {
    set_preview_lock(view, grouped, None, cx);
}

fn set_preview_lock(view: &mut Gallery, grouped: bool, target: Option<bool>, cx: &mut Context<Gallery>) {
    let (locked, locks) = if grouped {
        let mut locks: Vec<_> = preview_lock_selection(view).map(|clip| (clip.id, clip.preview_locked)).collect();
        let locked = target.unwrap_or_else(|| locks.iter().any(|&(_, state)| !state));
        locks.retain_mut(|(_, state)| {
            let changed = *state != locked;
            *state = locked;
            changed
        });
        (locked, locks)
    } else {
        let Some((_, clip)) = selected_clip_in_project(view) else { return };
        (!clip.preview_locked, vec![(clip.id, !clip.preview_locked)])
    };
    if !locks.is_empty() && view.history.execute(&mut view.project, EditCommand::SetClipPreviewLocks { locks }).is_ok() {
        view.status = if locked { "プレビュー操作をロックしました" } else { "プレビューのロックを解除しました" };
        schedule_autosave(view, cx);
        cx.notify();
    }
}

fn set_portrait(view: &mut Gallery, portrait: Option<document::PortraitClip>, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    if clip.portrait == portrait { return; }
    let command = EditCommand::SetPortrait { clip_id: clip.id, portrait };
    if view.history.execute(&mut view.project, command).is_ok() {
        schedule_autosave(view, cx);
        cx.notify();
    }
}

fn toggle_clip_waveform(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    let command = EditCommand::SetClipWaveform { clip_id: clip.id, enabled: !clip.waveform_enabled };
    if view.history.execute(&mut view.project, command).is_ok() {
        schedule_autosave(view, cx);
        cx.notify();
    }
}
fn toggle_clip_echo(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view)
        .filter(|(_, clip)| clip.supports_echo())
    else { return };
    let command = EditCommand::SetClipEcho {
        clip_id: clip.id,
        echo: document::ClipEcho { enabled: !clip.echo.enabled, ..clip.echo },
    };
    match playback_editor::inspector_command(view, command) {
        Ok(command) => match view.history.execute(&mut view.project, command) {
            Ok(()) => {
                view.reveal_selected_layer();
                schedule_autosave(view, cx);
                restart_playback_from_cursor(view, cx);
            }
            Err(error) => report_project_error(view, "エコーを変更できませんでした", error),
        },
        Err(error) => view.status = error,
    }
    cx.notify();
}

fn toggle_clip_clipping(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view)
        .filter(|(_, clip)| !matches!(clip.kind, ClipKind::Audio))
    else { return };
    let (clip_id, clipping) = (clip.id, !clip.clipping);
    let command = display_command(&view.project, EditCommand::SetClipClipping { clip_id, clipping });
    if view.history.execute(&mut view.project, command).is_ok() {
        view.status = if clipping { "一つ上のアイテムでクリッピングします" } else { "クリッピングを解除しました" };
        schedule_autosave(view, cx);
        cx.notify();
    }
}

fn toggle_clip_flip_horizontal(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    let (clip_id, flip_horizontal) = (clip.id, !clip.flip_horizontal);
    let command = display_command(&view.project, EditCommand::SetClipFlipHorizontal { clip_id, flip_horizontal });
    if view.history.execute(&mut view.project, command).is_ok() {
        view.status = if flip_horizontal { "左右反転しました" } else { "左右反転を解除しました" };
        schedule_autosave(view, cx);
        cx.notify();
    }
}

fn toggle_clip_front(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| !matches!(clip.kind, ClipKind::Audio)) else { return };
    let (clip_id, always_on_top) = (clip.id, !clip.always_on_top);
    let command = display_command(&view.project, EditCommand::SetClipAlwaysOnTop { clip_id, always_on_top });
    if view.history.execute(&mut view.project, command).is_ok() {
        view.status = if always_on_top { "手前に表示します" } else { "レイヤー順に表示します" };
        schedule_autosave(view, cx);
        cx.notify();
    }
}

fn cut_at_playhead(view: &mut Gallery, command: EditorCommand) -> Result<&'static str, &'static str> {
    let (track_id, clip) = selected_clip_in_project(view).ok_or("Select a clip first")?;
    if clip_selection::portrait_run(&view.project, clip.id).is_some() {
        return Err("立ち絵の各コマをトリムするにはグループを解除してください");
    }
    let (clip_id, start, frame) = (clip.id, clip.start_frame, view.project.current_frame);
    let end = start.checked_add(clip.duration_frames).ok_or("Clip end exceeds timeline range")?;
    if !(start < frame && frame < end) {
        return Err("Playhead must be inside the selected clip");
    }
    let (edit, success) = match command {
        EditorCommand::TrimHead => (EditCommand::TrimClipStart { track_id, clip_id, start_frame: frame }, "Clip head trimmed to playhead"),
        EditorCommand::TrimTail => (EditCommand::TrimClip { track_id, clip_id, duration_frames: frame - start }, "Clip tail trimmed to playhead"),
        _ => unreachable!("not a cut command"),
    };
    commit_trim(view, edit)?;
    Ok(success)
}

fn commit_trim(view: &mut Gallery, edit: EditCommand) -> Result<(), &'static str> {
    let (_, clip) = selected_clip_in_project(view).ok_or("アイテムを選択してください")?;
    let edit = if view.project.in_dialogue(clip) && (clip.voice.is_some() || clip.is_caption() || clip.single_dialogue) {
        let (voice, _) = regenerate::editor_pair(&view.project, clip).ok_or("セリフの範囲とロックを確認してください")?;
        match edit {
            EditCommand::TrimClipStart { start_frame, .. } =>
                regenerate::trim_head(&view.project, voice.id, start_frame).map_err(|_| "セリフの先頭を変更できません")?,
            _ => playback_editor::inspector_command(view, edit)?,
        }
    } else { edit };
    view.history.execute(&mut view.project, edit).map_err(|_| "トリミング先の空きと素材の範囲を確認してください")
}

fn cut_available(view: &Gallery) -> bool {
    selected_clip_in_project(view).is_some_and(|(_, clip)| {
        view.project.current_frame > clip.start_frame
            && view.project.current_frame - clip.start_frame < clip.duration_frames
            && clip_selection::portrait_run(&view.project, clip.id).is_none()
    })
}

fn split_available(view: &Gallery, all_tracks: bool) -> bool {
    split_available_at(view, all_tracks, view.project.current_frame)
}

fn split_available_at(view: &Gallery, all_tracks: bool, frame: u64) -> bool {
    let selected = (!all_tracks).then(|| clip_selection::selected(view));
    view.project.tracks.iter().flat_map(|track| &track.clips).any(|clip| {
        selected.as_ref().is_none_or(|ids| ids.contains(&clip.id))
            && frame > clip.start_frame
            && frame - clip.start_frame < clip.duration_frames
    }) || view.project.pose_boundaries(frame).any(|pose| selected.as_ref().is_none_or(|ids| ids.contains(&pose.id)))
}

fn timeline_cursor_frame(origin: u64, scale: f32, x: gpui::Pixels, timeline_window_x: f32) -> u64 {
    origin.saturating_add(((f32::from(x) - timeline_window_x).max(0.) / scale).floor() as u64)
}

#[test]
fn cursor_split_uses_the_frame_under_the_mouse_even_when_zoomed_and_scrolled() {
    let cursor = |offset| px(TIMELINE_WINDOW_X + offset);
    assert_eq!(timeline_cursor_frame(450, 0.5, cursor(10.25), TIMELINE_WINDOW_X), 470);
    assert_eq!(timeline_cursor_frame(450, 1.25, cursor(12.5), TIMELINE_WINDOW_X), 460);
    assert_eq!(timeline_cursor_frame(450, 1.25, cursor(-20.), TIMELINE_WINDOW_X), 450);
    assert_eq!(timeline_cursor_frame(450, 0.5, px(523.25), 513.), 470);
}
fn toggle_timeline_transform_frame(view: &mut Gallery, clip_id: u64, frame: u64, cursor: gpui::Pixels, timeline_window_x: f32, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
    if frame <= clip.start_frame || frame - clip.start_frame >= clip.duration_frames { return; }
    if clip_selection::portrait_run(&view.project, clip_id).is_some() { return; }
    let offset = f32::from(cursor) - timeline_window_x;
    let distance = |key: u64| {
        (((i128::from(key) - i128::from(view.timeline_origin_frame)) as f32 * view.timeline_zoom) - offset).abs()
    };
    let nearby = clip.animation_frames()
        .filter(|&key| key > clip.start_frame && key - clip.start_frame < clip.duration_frames && distance(key) <= 4.)
        .min_by(|&a, &b| distance(a).total_cmp(&distance(b)));
    let Some(command) = clip.toggle_transform_frame(nearby.unwrap_or(frame)) else { return };
    if view.history.execute(&mut view.project, command).is_ok() {
        view.status = if nearby.is_some() { "キーフレームを削除しました" } else { "キーフレームを追加しました" };
        schedule_autosave(view, cx);
    }
}

fn inspector_row() -> gpui::Div {
    div().h(px(INSPECTOR_ROW_HEIGHT)).flex_shrink_0().flex().items_center()
        .px(px(INSPECTOR_PADDING)).text_size(px(11.))
}

fn inspector_slider_width(panel_width: f32) -> f32 {
    (panel_width - INSPECTOR_SLIDER_START - INSPECTOR_PADDING - 26.).max(16.)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Property {
    Scale,
    PositionX,
    PositionY,
    PositionZ,
    Rotation,
    Opacity,
    Volume,
    Pan,
    Speed,
    StrokeThickness,
    LineLengthRate,
    LineDashOffset,
    LineThickness,
    ShapeWidth,
    ShapeHeight,
    CenterAngle,
    CenterAngleBase,
    SuperformulaM,
    SuperformulaN,
    TextSize, TextHeight, TextSpacing, TextWidth,
    ShapeRound,
    Dent,
    MaskBlur,
    TransitionAngle,
    TransitionFadeStart,
    TransitionSlices,
    TransitionShift,
    TransitionRadius,
    TransitionFov,
    TransitionFit,
    TransitionShadow,
    TransitionLines,
    TransitionRandomness,
    TransitionTolerance,
}

struct ClipDragSession {
    track_id: u64,
    clip_id: u64,
    original_frame: u64,
    original_duration: u64,
    pointer_x: f32,
    pixels_per_frame: f32,
    kind: ClipDragKind,
    targets: Option<timeline_snap::Targets>,
    snap_line: Option<u64>,
}


#[derive(Clone, Copy)]
enum InspectorDragSession {
    Frame { clip_id: u64, target: u64 },
    Length {
        track_id: u64,
        clip_id: u64,
        original_duration: u64,
        current_duration: u64,
    },
    Layer {
        clip_id: u64,
        original_track_id: u64,
        current_track_id: u64,
    },
}

enum ClipDragKind {
    Move(ClipMotion),
    Marker { from: u64, target: u64, minimum: u64, maximum: u64 },
    Trim { head: bool, edge: u64, minimum: u64, maximum: u64 },
}

struct ClipMotion {
    folded: Vec<usize>,
    anchor_layer: usize,
    clips: BTreeSet<u64>,
    pointer_y: f32,
    layers: isize,
    min_layers: isize,
    max_layers: isize,
    anchor: u64,
    target: u64,
    minimum: u64,
    maximum: u64,
}

fn physical_layer(folded: &[usize], row: usize) -> usize {
    let mut index = row;
    for &hidden in folded {
        if hidden > index { break; }
        index += 1;
    }
    index
}

impl ClipMotion {
    fn new(view: &Gallery, anchor: u64, pointer_y: gpui::Pixels) -> Self {
        let clips = clip_selection::selected(view);
        let mut first = anchor;
        let mut last = anchor;
        let mut top = view.project.tracks.len() - 1;
        let mut bottom = 0;
        for (index, track) in view.project.tracks.iter().enumerate() {
            for clip in track.clips.iter().filter(|clip| clips.contains(&clip.id)) {
                top = top.min(index);
                bottom = bottom.max(index);
                first = first.min(clip.start_frame);
                last = last.max(clip.start_frame.saturating_add(clip.duration_frames));
                for frame in clip.animation_frames() {
                    first = first.min(frame);
                    last = last.max(frame);
                }
            }
        }
        Self {
            folded: view.folded_layers(),
            anchor_layer: view.selected_clip.and_then(|id| view.project.tracks.iter()
                .position(|track| track.clips.iter().any(|clip| clip.id == id))).unwrap_or(top),
            clips, anchor, target: anchor, minimum: anchor - first, maximum: anchor + (u64::MAX - last),
            pointer_y: (pointer_y - view.timeline_scroll_handle().offset().y).into(), layers: 0,
            min_layers: -(top as isize), max_layers: (view.project.tracks.len() - 1 - bottom) as isize,
        }
    }

    fn shifted(&self, start: u64) -> u64 {
        if self.target >= self.anchor {
            start + (self.target - self.anchor)
        } else {
            start - (self.anchor - self.target)
        }
    }

    fn commit(self, view: &mut Gallery) -> bool {
        if self.target == self.anchor && self.layers == 0 { return false; }
        let moves = view.project.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| self.clips.contains(&clip.id)).map(|clip| (clip.id, self.shifted(clip.start_frame))).collect();
        if view.history.execute(&mut view.project, EditCommand::DragClips { moves, layers: self.layers }).is_err() {
            view.status = "アイテムを移動できませんでした";
            return false;
        }
        view.status = "アイテムを移動しました";
        true
    }
}

fn activate_layer(view: &mut Gallery, id: u64) {
    select_only(view, None);
    view.active_layer = Some(id);
}

fn select_only(view: &mut Gallery, clip: Option<u64>) {
    view.active_layer = None;
    view.extra_layers.clear();
    if view.selected_clip != clip {
        view.plugin_preview = None;
        view.effect_rows = [0; 2];
        view.mesh_point = 0;
    }
    view.selected_clip = clip;
    view.extra_clips.clear();
}

fn select_for_move(view: &mut Gallery, clip_id: u64) {
    if view.selected_clip == Some(clip_id) { return; }
    if !view.extra_clips.is_empty() && clip_selection::selected(view).contains(&clip_id) {
        if let Some(previous) = view.selected_clip.replace(clip_id) {
            view.extra_clips.insert(previous);
        }
        if !view.extra_clips.remove(&clip_id)
            && let Some(group) = selected_clip_in_project(view).and_then(|(_, clip)| clip.group_id)
        {
            for clip in view.project.tracks.iter().flat_map(|track| &track.clips).filter(|clip| clip.group_id == Some(group)) {
                view.extra_clips.remove(&clip.id);
            }
        }
        view.effect_rows = [0; 2];
        view.mesh_point = 0;
    } else {
        select_only(view, Some(clip_id));
    }
}

impl Property {
    fn model_property(self) -> TransformProperty {
        match self {
            Self::Scale => TransformProperty::Scale,
            Self::PositionX => TransformProperty::PositionX,
            Self::PositionY => TransformProperty::PositionY,
            Self::PositionZ => TransformProperty::PositionZ,
            Self::Rotation => TransformProperty::Rotation,
            Self::Opacity => TransformProperty::Opacity,
            Self::Volume => TransformProperty::Volume,
            Self::Pan => TransformProperty::Pan,
            Self::Speed => TransformProperty::Speed,
            Self::StrokeThickness => TransformProperty::StrokeThickness,
            Self::LineLengthRate => TransformProperty::LineLengthRate,
            Self::LineDashOffset => TransformProperty::LineDashOffset,
            Self::LineThickness => TransformProperty::LineThickness,
            Self::ShapeWidth => TransformProperty::ShapeWidth,
            Self::ShapeHeight => TransformProperty::ShapeHeight,
            Self::CenterAngle => TransformProperty::CenterAngle,
            Self::CenterAngleBase => TransformProperty::CenterAngleBase,
            Self::SuperformulaM => TransformProperty::SuperformulaM,
            Self::SuperformulaN => TransformProperty::SuperformulaN,
            Self::TextSize => TransformProperty::TextSize,
            Self::TextHeight => TransformProperty::TextHeight,
            Self::TextSpacing => TransformProperty::TextSpacing,
            Self::TextWidth => TransformProperty::TextWidth,
            Self::ShapeRound => TransformProperty::ShapeRound,
            Self::Dent => TransformProperty::Dent,
            Self::MaskBlur => TransformProperty::MaskBlur,
            Self::TransitionAngle => TransformProperty::TransitionAngle,
            Self::TransitionFadeStart => TransformProperty::TransitionFadeStart,
            Self::TransitionSlices => TransformProperty::TransitionSlices,
            Self::TransitionShift => TransformProperty::TransitionShift,
            Self::TransitionRadius => TransformProperty::TransitionRadius,
            Self::TransitionFov => TransformProperty::TransitionFov,
            Self::TransitionFit => TransformProperty::TransitionFit,
            Self::TransitionShadow => TransformProperty::TransitionShadow,
            Self::TransitionLines => TransformProperty::TransitionLines,
            Self::TransitionRandomness => TransformProperty::TransitionRandomness,
            Self::TransitionTolerance => TransformProperty::TransitionTolerance,
        }
    }

    fn command(self, gallery: &Gallery, value: f32, frame: u64) -> EditCommand {
        let selected = clip_selection::transform_targets(gallery);
        if selected.len() > 1 && !self.model_property().is_transition_property() {
            let property = self.model_property();
            let edits = gallery.project.tracks.iter().flat_map(|track| &track.clips)
                .filter(|clip| selected.contains(&clip.id) && !clip.preview_locked && clip.transition.is_none()
                    && clip.supports_property(self.model_property()))
                .map(|clip| {
                    let keys = clip.keyframes(property);
                    let value = if keys.is_empty() {
                        document::PositionValue::Static(value)
                    } else {
                        let interpolation = keys.binary_search_by_key(&frame, |key| key.frame).ok()
                            .map(|index| keys[index].interpolation)
                            .or_else(|| keys.partition_point(|key| key.frame < frame).checked_sub(1)
                                .map(|index| keys[index].interpolation))
                            .or_else(|| keys.first().map(|key| key.interpolation).filter(|m| matches!(m, InterpolationMode::GlobalEasing(_))))
                            .unwrap_or_default();
                        document::PositionValue::Animated(Some(document::Keyframe { frame, value, interpolation }))
                    };
                    (clip.id, value)
                }).collect();
            return EditCommand::SetTransformGroup { property, frame, edits };
        }
        if let Some(clip_id) = gallery.selected_clip.filter(|clip_id| {
            gallery.project.clip_has_animation(*clip_id, self.model_property())
        }) {
            EditCommand::SetKeyframe {
                clip_id,
                property: self.model_property(),
                frame,
                value: Some(value),
            }
        } else {
            EditCommand::SetTransform {
                clip_id: gallery.selected_clip,
                property: self.model_property(),
                value,
            }
        }
    }
    fn value(self, gallery: &Gallery) -> f32 {
        gallery
            .selected_clip
            .and_then(|id| {
                gallery
                    .project
                    .value_at(id, self.model_property(), gallery.project.current_frame)
            })
            .unwrap_or_else(|| match self {
                Self::Scale => gallery.project.scale,
                Self::PositionX => gallery.project.position_x,
                Self::PositionY => gallery.project.position_y,
                Self::PositionZ => 0.,
                Self::Rotation => gallery.project.rotation,
                Self::Opacity => gallery.project.opacity,
                _ => self.initial_value(),
            })
    }

    fn initial_value(self) -> f32 {
        match self {
                Self::Scale | Self::Opacity => 100.,
                Self::PositionX | Self::PositionY | Self::PositionZ | Self::Rotation => 0.,
                Self::Volume => 100.,
                Self::Pan => 0.,
                Self::Speed => 100.,
                Self::StrokeThickness => 4000.,
                Self::LineLengthRate => 100.,
                Self::LineDashOffset => 0.,
                Self::LineThickness => document::Shape::default().line_thickness,
                Self::ShapeWidth | Self::ShapeHeight => 100.,
                Self::CenterAngle => 270.,
                Self::CenterAngleBase => 0.,
                Self::SuperformulaM => 4.,
                Self::SuperformulaN => 2.5,
                Self::TextSize => 48.,
                Self::TextHeight => 100.,
                Self::TextSpacing | Self::TextWidth => 0.,
                Self::ShapeRound | Self::Dent | Self::MaskBlur | Self::TransitionAngle => 0.,
                Self::TransitionFadeStart => 50.,
                Self::TransitionSlices => 6.,
                Self::TransitionShift => 0.,
                Self::TransitionRadius => 100.,
                Self::TransitionFov => 56.738094,
                Self::TransitionFit => 100.,
                Self::TransitionShadow => 50.,
                Self::TransitionLines => 4000.,
                Self::TransitionRandomness => 100.,
                Self::TransitionTolerance => 3.,
        }
    }

    fn needs_group_change(self, gallery: &Gallery, value: f32, frame: u64) -> bool {
        let selected = clip_selection::transform_targets(gallery);
        selected.len() > 1 && gallery.project.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| selected.contains(&clip.id) && !clip.preview_locked && clip.transition.is_none()
                    && clip.supports_property(self.model_property()))
            .any(|clip| {
                let keys = clip.keyframes(self.model_property());
                if keys.is_empty() { clip.value_at(self.model_property(), frame) != value }
                else { keys.binary_search_by_key(&frame, |key| key.frame).ok()
                    .is_none_or(|index| keys[index].value != value) }
            })
    }

    fn clamp(self, value: f32) -> f32 {
        self.model_property().clamp(value)
    }

    fn step(self) -> f32 {
        match self {
            Self::PositionX | Self::PositionY | Self::PositionZ => 10.,
            Self::SuperformulaN => 0.1,
            _ => 1.,
        }
    }

}

#[derive(Default)]
struct ExportProgress {
    cancel: AtomicBool,
    frame: AtomicU64,
}

struct ExportJob {
    progress: Arc<ExportProgress>,
    total_frames: u64,
}

impl Drop for ExportJob {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

struct Gallery {
    theme: ThemeKind,
    follow_system_theme: bool,
    status: &'static str,
    export_error: Option<String>,
    export_job: Option<ExportJob>,
    export_dialog_open: bool,
    export_range_editor: Option<export_range_editor::Edit>,
    export_wav: bool,
    export_sidecars: export_sidecars::Options,
    export_path: Option<std::path::PathBuf>,
    export_width: u32,
    export_height: u32,
    export_video_bitrate_kbps: u32,
    export_audio_bitrate_kbps: u32,
    focus_handle: FocusHandle,
    menu_focus: FocusHandle,
    edit_pane_focus: FocusHandle,
    edit_headers: [FocusHandle; 4],
    edit_branch: Option<EditBranch>,
    item_flyout: Option<item_menu::Flyout>,
    item_headers: [FocusHandle; item_menu::Page::Shapes as usize],
    open_menu: Option<EditorMenu>,
    file_menu_section: Option<file_menu::Section>,
    native_menus: native_menu::NativeMenus,
    help_page: Option<HelpPage>,
    setup_report: Option<setup::Report>,
    setup_running: bool,
    expression_edit: Option<expression_editor::Edit>,
    project_io_error: Option<String>,
    shortcuts: shortcuts::Shortcuts,
    shortcut_recording: Option<shortcuts::Action>,
    shortcut_error: Option<String>,
    editing: Option<NumberEdit>,
    collapsed_inspector_sections: BTreeSet<&'static str>,
    project: Project,
    clipboard: Option<crate::clipboard::ClipCopy>,
    effect_clipboard: Option<crate::clipboard::EffectStackCopy>,
    active_scene_index: usize,
    scene_windows: scene_anchor::Anchors,
    history: History,
    caption_edit: Option<CaptionEdit>,
    caption_style: Option<caption_style::Edit>,
    effects_edit: Option<effect_editor::Edit>,
    effect_search: Option<effect_editor::Search>,
    effect_rows: [usize; 2],
    transition_effect_side: document::TransitionSide,
    inspector_number_drag: Option<(u64, NumberTarget, f32, u64, f32)>,
    inline_text_edit: Option<InlineTextEdit>,
    playback_edit: Option<playback_editor::Edit>,
    character_edit: Option<character_editor::Edit>,
    media_bin: Option<media_bin::Edit>,
    curves: Option<curves::Edit>,
    mixer: Option<mixer::Edit>,
    render_queue: Option<render_queue::Edit>,
    render_jobs: render_queue::Jobs,
    encoder: hardware::Encoder,
    transcribe: Option<transcribe::Edit>,
    tracking: Option<tracking::Edit>,
    camera: Option<camera::Edit>,
    plugin_effect_index: Option<usize>,
    plugin_edit: Option<plugin_editor::Edit>,
    plugin_panels: plugin_editor::Panels,
    plugin_preview: Option<(usize, u64, plugins::Effect)>,
    plugin_busy: bool,
    packages: packages::Packages,
    plugin_report: String,
    motion_report: String,
    plugin_menu: Vec<plugins::Plugin>,
    video_info_edit: Option<project_open::VideoInfoEdit>,
    scenario_edit: Option<scenario_editor::Edit>,
    mouth_edit: Option<mouth_editor::Edit>,
    relink_edit: Option<relink_editor::Edit>,
    track_edit: Option<track_editor::Edit>,
    field_edit: Option<field_editor::Edit>,
    item_color_edit: Option<item_color_editor::Edit>,
    item_colors: item_color_editor::ItemColors,
    space_edit: Option<space_editor::Edit>,
    search_edit: Option<search_editor::Edit>,
    script_list: Option<script_list::List>,
    production: Option<production_tools::Edit>,
    obs_keys: Option<obs_keys::Edit>,
    shape_edit: Option<shape_editor::Edit>,
    dirty: bool,
    scenario_generation: u64,
    scenario_error: Option<String>,
    dialogue_input: gpui::Entity<TextInput>,
    dialogue_character: Option<String>,
    recent_media: Vec<std::path::PathBuf>,
    horizontal_media: bool,
    dialogue_menu_open: bool,
    auto_portrait: bool,
    seek_after_voice: bool,
    dialogue_busy: bool,
    autosave_generation: u64,
    project_key: String,
    recoveries: Vec<recovery::RecoveryEntry>,
    project_path: Option<std::path::PathBuf>,
    selected_clip: Option<u64>,
    active_layer: Option<u64>,
    extra_layers: BTreeSet<u64>,
    extra_clips: BTreeSet<u64>,
    reveal_cursor: bool,
    timeline_zoom: f32,
    timeline_origin_frame: u64,
    timeline_fraction: f64,
    wheel_steps: wheel::Steps,
    timeline_scroll: gpui::UniformListScrollHandle,
    is_playing: bool,
    repeat_preview: bool,
    playback_start_frame: u64,
    playback_generation: u64,
    playback_started_at: Option<std::time::Instant>,
    clip_drag: Option<ClipDragSession>,
    property_drag: Option<(u64, u64, Option<EditCommand>)>,
    inspector_drag: Option<InspectorDragSession>,
    preview_image: Option<std::sync::Arc<gpui::RenderImage>>,
    preview_zoom: Option<f32>,
    preview_zoom_input: Option<(gpui::Entity<TextInput>, gpui::Subscription, gpui::Subscription)>,
    seek_input: Option<(bool, gpui::Entity<TextInput>, gpui::Subscription, gpui::Subscription)>,
    preview_pan: gpui::Point<gpui::Pixels>,
    preview_pan_drag: Option<(gpui::Point<gpui::Pixels>, gpui::Point<gpui::Pixels>)>,
    preview_position_drag: Option<preview_position::Drag>,
    mesh_point: usize,
    mesh_source_size: Option<(String, Option<[f32; 2]>, Option<f64>)>,
    media_metadata: std::collections::HashMap<String, (Option<[f32; 2]>, Option<f64>)>,
    control_points: workspace::ControlPointVisibility,
    preview_hovered: bool,
    preview_queue: preview_queue::PreviewQueue,
    audio_child: Option<audio::Playback>,
    audio_generation: u64,
    preview_volume: u8,
    preview_muted: bool,
    preview_speed: u16,
    preview_volume_update: Option<gpui::Task<()>>,
    media_generation: u64,
    waveform_cache: WaveformCache,
    waveform_pending: bool,
    waveform_visibility: WaveformVisibility,
    new_project_video: [u32; 3],
    new_project_audio_rate: u32,
    waveform_hover: Option<u64>,
    thumbnail_cache: ThumbnailCache,
    thumbnail_pending: bool,
    dock: dock::Dock,
    panel_bounds: [dock::Rect; 5],
    detached: [Option<gpui::AnyWindowHandle>; 5],
    menu_window: Option<gpui::WindowId>,
    dialog_host: popup::Host,
    preview_visible: bool,
    inspector_visible: bool,
    tool_titles_visible: bool,
    status_bar_hidden: bool,
    always_show_scene_tabs: bool,
    compact_dialogue: bool,
    workspace_resized: bool,
    timeline_snap: bool,
    snap_distance: f32,
    layer_distance: u32,
    layer_height: f32,
    preview_snap: bool,
    timeline_guides: bool,
}

#[derive(Default)]
struct WaveformCache {
    files: std::collections::HashMap<std::path::PathBuf, std::collections::HashMap<usize, Option<waveform::Peaks>>>,
    scenes: std::collections::HashMap<usize, Option<waveform::Peaks>>,
    scene_revision: u64,
}

impl WaveformCache {
    fn get(&self, clip: &Clip) -> Option<&Option<waveform::Peaks>> {
        if let Some(scene) = clip.scene_ref {
            self.scenes.get(&scene)
        } else {
            self.files.get(Path::new(clip.source.as_deref()?))?.get(&clip.audio_track_index)
        }
    }
}

enum WaveformKey {
    File(std::path::PathBuf, usize),
    Scene(usize),
}
type ThumbnailCache = std::collections::VecDeque<((String, u64, bool, bool), Option<std::sync::Arc<gpui::Image>>)>;

fn set_layer_height(view: &mut Gallery, height: f32) {
    let height = height.clamp(14., MAX_LAYER_HEIGHT);
    let scroll = view.timeline_scroll_handle();
    let offset = scroll.offset();
    let top = f32::from(offset.y) / view.layer_height;
    view.layer_height = height;
    scroll.set_offset(gpui::point(offset.x, px(top * height)));
}

fn set_inspector_dock(view: &mut Gallery, dock: workspace::InspectorDock, cx: &mut Context<Gallery>) {
    if view.dock.inspector_side() != Some(dock) || !view.inspector_visible || view.detached[EditorPane::Inspector as usize].is_some() {
        view.dock.inspector(dock);
        view.detached[EditorPane::Inspector as usize] = None;
        view.inspector_visible = true;
        save_workspace(view);
        cx.notify();
    }
}

fn save_workspace(view: &mut Gallery) {
    if let Err(error) = (workspace::Workspace {
            theme: view.theme,
            follow_system_theme: view.follow_system_theme,
            dock: Some(view.dock.clone()),
            preview_width: Some(view.panel_bounds[EditorPane::Preview as usize].w),
            preview_height: view.preview_size().1,
            preview_visible: view.preview_visible,
            inspector_visible: view.inspector_visible,
            inspector_dock: view.dock.inspector_side().unwrap_or_default(),
            tool_titles_visible: view.tool_titles_visible,
            status_bar_hidden: view.status_bar_hidden,
            always_show_scene_tabs: view.always_show_scene_tabs,
            compact_dialogue: view.compact_dialogue,
            auto_portrait: view.auto_portrait,
            seek_after_voice: view.seek_after_voice,
            horizontal_media: view.horizontal_media,
            timeline_snap: view.timeline_snap,
            snap_distance: view.snap_distance,
            layer_distance: view.layer_distance,
            layer_height: view.layer_height,
            preview_snap: view.preview_snap,
            control_points: view.control_points,
            timeline_guides: view.timeline_guides,
            repeat_preview: view.repeat_preview,
            preview_volume: view.preview_volume,
            preview_muted: view.preview_muted,
            preview_speed: view.preview_speed,
            waveform_visibility: view.waveform_visibility,
            new_project_video: view.new_project_video,
            new_project_audio_rate: view.new_project_audio_rate,
            item_colors: view.item_colors,
            export_sidecars: view.export_sidecars,
            asterisk_word_sets: crate::workspace::Workspace::load().asterisk_word_sets,
        }).save()
    {
        eprintln!("Could not save workspace settings: {error}");
        view.status = "設定を保存できませんでした";
    }
}

fn save_layout_preset(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    let receiver = cx.prompt_for_new_path(Path::new("."), Some("layout.json"));
    let preset = layout::Preset {
        dock: Some(view.dock.clone()),
        preview_width: Some(view.panel_bounds[EditorPane::Preview as usize].w.max(1.)),
        preview_height: view.preview_size().1,
        preview_visible: view.preview_visible,
        inspector_visible: view.inspector_visible,
        inspector_dock: view.dock.inspector_side().unwrap_or_default(),
        tool_titles_visible: view.tool_titles_visible,
        status_bar_hidden: view.status_bar_hidden,
        always_show_scene_tabs: view.always_show_scene_tabs,
        compact_dialogue: view.compact_dialogue,
        layer_height: view.layer_height,
    };
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(path))) => preset.save(&path).map_err(|error| error.to_string()),
            Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => return,
        };
        let _ = this.update(cx, |view, cx| {
            view.status = if result.is_ok() { "レイアウトを保存しました" } else { "レイアウトを保存できませんでした" };
            cx.notify();
        });
    }).detach();
}

fn open_layout_preset(_view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: false, prompt: Some("レイアウトを開く".into()),
    });
    cx.spawn(async move |this, cx| {
        let preset = match receiver.await {
            Ok(Ok(Some(mut paths))) if !paths.is_empty() => layout::Preset::load(&paths.remove(0)).map_err(|error| error.to_string()),
            Ok(Ok(Some(_))) | Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => return,
        };
        let _ = this.update(cx, |view, cx| {
            match preset {
                Ok(preset) => {
                    view.dock = preset.dock.unwrap_or_else(|| dock::Dock::legacy(preset.preview_width, preset.preview_height, preset.inspector_dock));
                    view.detached.fill(None);
                    view.preview_visible = preset.preview_visible;
                    view.inspector_visible = preset.inspector_visible;
                    view.tool_titles_visible = preset.tool_titles_visible;
                    view.status_bar_hidden = preset.status_bar_hidden;
                    view.always_show_scene_tabs = preset.always_show_scene_tabs;
                    view.compact_dialogue = preset.compact_dialogue;
                    set_layer_height(view, preset.layer_height);
                    view.status = "レイアウトを読み込みました";
                    save_workspace(view);
                    schedule_preview(view, cx);
                }
                Err(_) => view.status = "レイアウトを読み込めませんでした",
            }
            cx.notify();
        });
    }).detach();
}

fn toggle_timeline_guides(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if let Some(mut grid) = view.project.grid {
        grid.enabled = !grid.enabled;
        if view.history.execute(&mut view.project, EditCommand::SetGrid(Some(grid))).is_ok() {
            schedule_autosave(view, cx);
        }
        cx.notify();
        return;
    }
    view.timeline_guides = !view.timeline_guides;
    save_workspace(view);
    cx.notify();
}

fn thumbnail_key(
    clip: &Clip, seconds_per_frame: f64, duration: Option<f64>,
) -> Option<(&str, u64, bool, bool)> {
    let source = clip.source.as_deref()?;
    let reverse = speed::reverse(clip);
    let micros = match clip.kind {
        ClipKind::Image => 0,
        ClipKind::Video => {
            let micros = if let Some(duration) = duration {
                let position = speed::position(clip, 0., duration / seconds_per_frame);
                let frame = speed::sampled_frame(position, reverse);
                if frame == u64::MAX { return None; }
                if reverse {
                    (duration - (frame + 1) as f64 * seconds_per_frame).max(0.) * 1_000_000.0
                } else {
                    frame as f64 * seconds_per_frame * 1_000_000.0
                }
            } else if !speed::animated(clip) {
                clip.source_start_frame as f64 * seconds_per_frame * 1_000_000.0
            } else {
                return None;
            };
            micros.round().max(0.) as u64
        }
        _ => return None,
    };
    Some((source, micros, reverse, clip.playback.looped))
}

fn thumbnail_entry<'a>(
    cache: &'a ThumbnailCache, (source, micros, reverse, looped): (&str, u64, bool, bool),
) -> Option<&'a Option<std::sync::Arc<gpui::Image>>> {
    cache.iter().find(|((path, at, backward, repeats), _)| {
        path == source && *at == micros && *backward == reverse && *repeats == looped
    }).map(|(_, image)| image)
}

const CLIP_DETAIL_WIDTH: f32 = 24.;

fn invalidate_media(view: &mut Gallery) {
    preview_queue::invalidate_cache();
    view.media_generation = view.media_generation.wrapping_add(1);
    view.media_metadata.clear();
    view.mesh_source_size = None;
    view.thumbnail_cache.clear();
    view.waveform_cache = Default::default();
}

fn schedule_thumbnail(view: &mut Gallery, viewport_width: f32, cx: &mut Context<Gallery>) {
    if view.thumbnail_pending || view.clip_drag.is_some() {
        return;
    }
    let generation = view.media_generation;
    let selected_source = selected_clip_in_project(view).and_then(|(_, clip)| {
        (matches!(clip.kind, ClipKind::Audio | ClipKind::Video)
            || (matches!(clip.kind, ClipKind::Image)
                && (view.preview_position_drag.is_some() || clip.effects.iter().any(|e| matches!(e.base(), ClipEffect::Standard(d) if d.mesh_size.is_some())))))
            .then_some(clip.source.as_deref()).flatten()
    });
    let end = view.timeline_origin_frame.saturating_add(((viewport_width + view.timeline_inset()) / view.timeline_zoom).ceil() as u64);
    let start = view.timeline_origin_frame;
    let selected_probe = selected_source.filter(|source| !view.media_metadata.contains_key(*source)
        && view.mesh_source_size.as_ref().is_none_or(|(cached, _, _)| cached != source));
    let probe = selected_probe.or_else(|| {
        if view.media_metadata.len() >= 128 { return None; }
        view.project.tracks.iter().filter(|track| track.visible)
            .flat_map(|track| &track.clips)
            .filter(|clip| clip.start_frame < end && clip.start_frame.saturating_add(clip.duration_frames) > start
                && clip.duration_frames as f32 * view.timeline_zoom >= CLIP_DETAIL_WIDTH
                && matches!(clip.kind, ClipKind::Audio | ClipKind::Video))
            .filter_map(|clip| clip.source.as_deref())
            .find(|source| !view.media_metadata.contains_key(*source))
    }).map(str::to_owned);
    if let Some(source) = selected_source
        && view.mesh_source_size.as_ref().is_none_or(|(cached, _, _)| cached != source)
        && let Some((size, duration)) = view.media_metadata.get(source)
    {
        view.mesh_source_size = Some((source.to_owned(), *size, *duration));
    }
    if let Some(path) = probe {
        view.thumbnail_pending = true;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                let (duration, size) = probe_import_media(Path::new(&path))
                    .ok()
                    .map_or((None, None), |(_, duration, size)| {
                        (duration, size.map(|(w, h)| [w as f32, h as f32]))
                    });
                (path, size, duration)
            }).await;
            let _ = this.update(cx, |view, cx| {
                view.thumbnail_pending = false;
                cx.notify();
                if view.media_generation != generation { return; }
                let (path, size, duration) = result;
                if view.media_metadata.len() < 128 {
                    view.media_metadata.insert(path, (size, duration));
                } else {
                    view.mesh_source_size = Some((path, size, duration));
                }
            });
        }).detach();
        return;
    }
    let fps_num = view.project.frame_rate_num;
    let fps_den = view.project.frame_rate_den;
    let scale = view.timeline_zoom;
    let seconds_per_frame = f64::from(fps_den) / f64::from(fps_num);
    // Give the inspector priority even if the selected clip is outside the timeline viewport.
    let selected = selected_clip_in_project(view).filter(|_| view.inspector_visible)
        .and_then(|(_, clip)| thumbnail_key(clip, seconds_per_frame, view.selected_media_duration(clip)));
    // ponytail: one image per clip and at most 64 timeline candidates per viewport; use a strip cache if needed.
    let visible = view.project.tracks.iter().filter(|track| track.visible)
        .flat_map(|track| &track.clips)
        .filter(|clip| clip.start_frame < end && clip.start_frame.saturating_add(clip.duration_frames) > start
            && clip.duration_frames as f32 * scale >= CLIP_DETAIL_WIDTH)
        .filter_map(|clip| thumbnail_key(clip, seconds_per_frame, view.selected_media_duration(clip)))
        .take(64);
    let expression = view.expression_edit.as_ref().and_then(|edit| edit.previews()
        .find(|path| path.to_str().is_some_and(|s| thumbnail_entry(&view.thumbnail_cache, (s, 0, false, false)).is_none())));
    let (source, micros, reverse, looped) = if let Some(path) = expression {
        (path.to_string_lossy().into_owned(), 0, false, false)
    } else {
        let Some((source, micros, reverse, looped)) = selected.into_iter().chain(visible)
            .find(|&key| thumbnail_entry(&view.thumbnail_cache, key).is_none())
        else { return; };
        (source.to_owned(), micros, reverse, looped)
    };
    view.thumbnail_pending = true;
    cx.spawn(async move |this, cx| {
        let path = std::path::PathBuf::from(&source);
        let image = cx.background_executor().spawn(async move {
            thumbnail::read_playback(&path, micros as f64 / 1_000_000.0, reverse, looped).ok()
                .map(|bytes| std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)))
        }).await;
        let _ = this.update(cx, |view, cx| {
            view.thumbnail_pending = false;
            cx.notify();
            if view.media_generation != generation { return; }
            if view.thumbnail_cache.len() == 128 {
                view.thumbnail_cache.pop_front();
            }
            view.thumbnail_cache.push_back(((source, micros, reverse, looped), image));
        });
    }).detach();
}

fn schedule_waveform(view: &mut Gallery, viewport_width: f32, cx: &mut Context<Gallery>) {
    let revision = view.autosave_generation;
    if view.waveform_cache.scene_revision != revision {
        view.waveform_cache.scenes.clear();
        view.waveform_cache.scene_revision = revision;
    }
    // ponytail: bound session caches; add eviction if a project needs over 128 visible sources of either kind.
    if view.waveform_pending { return; }
    let pixels_per_frame = view.timeline_zoom;
    let start = view.timeline_origin_frame;
    let end = start.saturating_add(((viewport_width + view.timeline_inset()) / pixels_per_frame).ceil() as u64);
    let Some(key) = view.project.tracks.iter().flat_map(|track| &track.clips)
        .filter(|clip| !clip.hidden && clip.duration_frames as f32 * pixels_per_frame >= CLIP_DETAIL_WIDTH
            && clip.has_waveform_source()
            && view.waveform_visibility.shows(clip.waveform_enabled, view.waveform_hover == Some(clip.id))
            && clip.start_frame < end
            && clip.start_frame.saturating_add(clip.duration_frames) > start
            && view.waveform_cache.get(clip).is_none())
        .find_map(|clip| {
            if let Some(scene) = clip.scene_ref {
                (view.waveform_cache.scenes.len() < 128).then_some(WaveformKey::Scene(scene))
            } else if view.waveform_cache.files.len() < 128 {
                clip.source.as_deref().map(|source| WaveformKey::File(source.into(), clip.audio_track_index))
            } else {
                None
            }
        })
    else { return; };
    let project = matches!(key, WaveformKey::Scene(_)).then(|| project_for_render(view).0);
    let generation = view.media_generation;
    view.waveform_pending = true;
    cx.spawn(async move |this, cx| {
        let (key, data) = cx.background_executor().spawn(async move {
            let data = match &key {
                WaveformKey::File(path, index) => waveform::peaks_with_duration_track(path, 1_024, *index)
                    .ok().flatten(),
                WaveformKey::Scene(index) => project.as_ref()
                    .and_then(|project| waveform::scene_peaks(project, *index, 1_024).ok().flatten()),
            };
            (key, data)
        }).await;
        let _ = this.update(cx, |view, cx| {
            view.waveform_pending = false;
            cx.notify();
            if view.media_generation != generation { return; }
            match key {
                WaveformKey::File(path, index) => {
                    view.waveform_cache.files.entry(path).or_default().insert(index, data);
                }
                WaveformKey::Scene(index) if revision == view.autosave_generation => {
                    view.waveform_cache.scenes.insert(index, data);
                }
                WaveformKey::Scene(_) => {}
            }
        });
    }).detach();
}

fn clip_waveform(
    cache: &WaveformCache,
    clip: &Clip,
    width: f32,
    clip_height: f32,
    seconds_per_frame: f64,
) -> Vec<gpui::Div> {
    let Some(Some((duration, peaks))) = cache.get(clip) else { return Vec::new(); };
    if !duration.is_finite() || *duration <= 0.0 || peaks.is_empty() { return Vec::new(); }
    let bins = ((width / 4.5).ceil() as usize).clamp(1, 96);
    let step = width / bins as f32;
    let length = *duration / seconds_per_frame;
    let Ok(map) = speed::Map::new(clip) else { return Vec::new(); };
    let to_bin = |time: f64| time * peaks.len() as f64 / duration;
    let bin_max = |start: f64, end: f64| {
        let first = (to_bin(start).floor() as usize).min(peaks.len());
        let last = (to_bin(end).ceil() as usize).min(peaks.len());
        peaks.get(first..last).unwrap_or_default().iter().copied().fold(0.0, f32::max)
    };
    (0..bins).filter_map(|index| {
        let local = clip.duration_frames as f64 * index as f64 / bins as f64;
        let next = clip.duration_frames as f64 * (index + 1) as f64 / bins as f64;
        let from = map.position(clip, local, length) * seconds_per_frame;
        let travel = (map.consumed(next) - map.consumed(local)) * seconds_per_frame;
        let span = travel.abs();
        let start = from + travel.min(0.);
        let amplitude = if clip.playback.looped {
            if span >= *duration {
                peaks.iter().copied().fold(0.0, f32::max)
            } else {
                let start = start.rem_euclid(*duration);
                let end = start + span;
                if end <= *duration { bin_max(start, end) }
                else { bin_max(start, *duration).max(bin_max(0., end - *duration)) }
            }
        } else if start < *duration && start + span > 0. {
            bin_max(start.max(0.), (start + span).min(*duration))
        } else {
            0.
        };
        let height = amplitude * (clip_height - 2.);
        (height >= 0.5).then(|| div().absolute().left(px(index as f32 * step))
            .top(px((clip_height - height) * 0.5)).w(px(1.0)).h(px(height)).bg(rgba(0xffffff70)))
    }).collect()
}


impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if cfg!(target_os = "macos") {
            native_menu::sync(self, cx);
            let title = format!("SVVM — {}", self.project_title());
            if window.window_title() != title { window.set_window_title(&title); }
            window.set_window_edited(self.dirty);
        }
        let geometry = self.geometry(window, cx);
        let modal = popup::sync(self, window, cx);
        if !modal { plugin_editor::open_pending(self, window, cx); }
        if std::mem::take(&mut self.reveal_cursor) { reveal_playhead(self, window); }
        if self.detached[EditorPane::Inspector as usize].is_none() && self.inline_text_edit.as_ref().is_some_and(|edit| {
            Some(edit.owner_id) != self.selected_clip || !edit.lines.iter().any(|(line, _)| {
                line.read(cx).focus_handle(cx).is_focused(window)
            })
        }) {
            finish_inline_text_edit(self, true, window, cx);
        }
        if self.editing.as_ref().is_some_and(|edit| Some(edit.clip_id) != self.selected_clip) {
            self.editing = None;
        }
        if !self.history.can_redo() && !self.dock.timeline_hidden {
            let height = self.panel_bounds[EditorPane::Timeline as usize].h;
            self.project.ensure_layer_space((height / self.layer_height).ceil() as usize, &self.history);
        }
        if !self.preview_queue.has_requested() {
            schedule_preview(self, cx);
        }
        let viewport_width = (self.panel_bounds[EditorPane::Timeline as usize].w - TIMELINE_WINDOW_X).max(1.);
        if !self.dock.timeline_hidden { schedule_waveform(self, viewport_width, cx); }
        schedule_thumbnail(self, viewport_width, cx);
        self.main_surface(window, &geometry, cx)
            .when(modal, |root| root.child(popup::shield(cx)))
            .when(self.dialog_host.inline, |root| root.child(self.dialogs(self.theme.palette(), cx)))
            .child(popup::resize_edges())
    }
}

impl Gallery {
    fn key_down(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
                let this = self;
                let key = event.keystroke.key.as_str();
                if let Some(action) = this.shortcut_recording {
                    if key == "escape" {
                        this.shortcut_recording = None;
                        this.shortcut_error = None;
                    } else if !matches!(key, "control" | "ctrl" | "shift" | "alt" | "meta" | "cmd") {
                        let mut bindings = this.shortcuts.clone();
                        let result = if let Some(name) = this.shortcuts.speaker_for(&this.project, key, event.keystroke.modifiers) {
                            Err(format!("話者「{name}」に割り当て済みです"))
                        } else {
                            bindings.rebind(action, key, event.keystroke.modifiers)
                        };
                        match result {
                            Ok(()) => match bindings.save() {
                                Ok(()) => {
                                    this.shortcuts = bindings;
                                    this.shortcut_recording = None;
                                    this.shortcut_error = None;
                                    this.status = "ショートカットを変更しました";
                                }
                                Err(error) => this.shortcut_error = Some(format!("保存できませんでした: {error}")),
                            },
                            Err(error) => this.shortcut_error = Some(error),
                        }
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.help_page.is_none() {
                    let cancel: Option<fn(&mut Gallery, &mut Window, &mut Context<Gallery>)> =
                        if this.curves.is_some() { Some(curves::cancel) }
                        else if this.mixer.is_some() { Some(mixer::cancel) }
                        else if this.render_queue.is_some() { Some(render_queue::cancel) }
                        else if this.transcribe.is_some() { Some(transcribe::cancel) }
                        else if this.tracking.is_some() { Some(tracking::cancel) }
                        else if this.camera.is_some() { Some(camera::cancel) }
                        else { None };
                    if let Some(cancel) = cancel {
                        if key == "escape" {
                            cancel(this, window, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                        } else if key == "tab" {
                            if event.keystroke.modifiers.shift { window.focus_prev(); } else { window.focus_next(); }
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                        return;
                    }
                    if this.media_bin.is_some() && media_bin::focused(this, window, cx) {
                        if key == "escape" { media_bin::cancel(this, window, cx); }
                        return;
                    }
                }
                if this.preview_position_drag.is_some() {
                    if key == "escape" {
                        preview_position::cancel(this, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if matches!(this.open_menu, Some(EditorMenu::AddEffect { .. }))
                    && this.effect_search.as_ref().is_some_and(|search| search.focused(window, cx))
                    && !matches!(key, "up" | "down" | "tab") { return; }
                if (this.preview_zoom_input.is_some() || this.seek_input.is_some()) && key != "tab" {
                    return;
                }
                if let Some(edit) = &this.editing {
                    if edit.input.read(cx).is_composing() { return; }
                    let modifiers = event.keystroke.modifiers;
                    if key != "tab" && !(key == "s" && modifiers.secondary() && !modifiers.alt) { return; }
                    finish_number_edit(this, true, window, cx);
                    if this.editing.is_some() { return; }
                }
                if let Some(edit) = &this.playback_edit {
                    if edit.is_composing(cx) { return; }
                    let modifiers = event.keystroke.modifiers;
                    if key == "tab" || (key == "s" && modifiers.secondary() && !modifiers.alt) {
                        playback_editor::commit(this, window, cx);
                        if this.playback_edit.is_some() { return; }
                    } else {
                        return;
                    }
                }
                if let Some(edit) = &this.inline_text_edit {
                    if edit.is_composing(cx) { return; }
                    let modifiers = event.keystroke.modifiers;
                    if key == "s" && modifiers.secondary() && !modifiers.alt {
                        finish_inline_text_edit(this, true, window, cx);
                        if this.inline_text_edit.is_some() { return; }
                    } else if key != "tab" {
                        return;
                    }
                }
                if key == "escape" && matches!(this.inspector_drag, Some(InspectorDragSession::Frame { .. } | InspectorDragSession::Length { .. })) {
                    this.inspector_drag = None;
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.clip_drag.is_some() {
                    if key == "escape" {
                        this.clip_drag = None;
                        this.status = "ドラッグ編集をキャンセルしました";
                        cx.notify();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.scenario_edit.as_ref().is_some_and(|edit| edit.busy)
                    || this.mouth_edit.as_ref().is_some_and(|edit| edit.busy)
                    || this.relink_edit.as_ref().is_some_and(|edit| edit.busy) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if let Some(focus) = this.caption_style.as_ref().map(|edit| &edit.focus)
                    .or_else(|| this.caption_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.expression_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.effects_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.character_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.plugin_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.video_info_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.scenario_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.mouth_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.relink_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.track_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.field_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.item_color_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.space_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.search_edit.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.script_list.as_ref().map(|list| &list.focus))
                    .or_else(|| this.production.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.obs_keys.as_ref().map(|edit| &edit.focus))
                    .or_else(|| this.shape_edit.as_ref().map(|edit| &edit.focus)) {
                    if key == "tab" {
                        let previous = window.focused(cx);
                        if event.keystroke.modifiers.shift { window.focus_prev(); } else { window.focus_next(); }
                        if !focus.contains_focused(window, cx) && let Some(previous) = previous {
                            window.focus(&previous);
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    } else if key == "escape" {
                        if let Some(edit) = &this.caption_edit {
                            if !edit.is_composing(cx) {
                                finish_caption_edit(this, false, window, cx);
                            }
                        } else if let Some(edit) = &this.effects_edit {
                            if !edit.is_composing(cx) { effect_editor::cancel(this, window, cx); }
                        } else if this.expression_edit.is_some() {
                            expression_editor::close(this, window, cx);
                        } else if let Some(edit) = &this.caption_style {
                            if !edit.is_composing(cx) { caption_style::cancel(this, window, cx); }
                        } else if let Some(edit) = &this.character_edit
                            && !edit.is_composing(cx) {
                            character_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.plugin_edit && !edit.is_composing(cx) {
                            plugin_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.video_info_edit && !edit.is_composing(cx) {
                            project_open::cancel(this, window, cx);
                        } else if let Some(edit) = &this.scenario_edit
                            && !edit.is_composing(cx) {
                            scenario_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.mouth_edit
                            && !edit.is_composing(cx) {
                            mouth_editor::cancel(this, window, cx);
                        } else if this.relink_edit.is_some() {
                            relink_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.track_edit && !edit.is_composing(cx) {
                            track_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.field_edit && !edit.is_composing(cx) {
                            field_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.item_color_edit && !edit.is_composing(cx) {
                            item_color_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.space_edit && !edit.is_composing(cx) {
                            space_editor::cancel(this, window, cx);
                        } else if this.obs_keys.is_some() {
                            obs_keys::cancel(this, window, cx);
                        } else if this.production.is_some() {
                            production_tools::cancel(this, window, cx);
                        } else if this.script_list.take().is_some() {
                            window.focus(&this.focus_handle);
                            cx.notify();
                        } else if let Some(edit) = &this.search_edit && !edit.is_composing(cx) {
                            search_editor::cancel(this, window, cx);
                        } else if let Some(edit) = &this.shape_edit && !edit.is_composing(cx) {
                            shape_editor::cancel(this, window, cx);
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if this.help_page.is_some() {
                    if key == "tab" {
                        if event.keystroke.modifiers.shift { window.focus_prev(); } else { window.focus_next(); }
                    } else if matches!(key, "escape" | "enter" | "space") {
                        this.shortcut_error = None;
                        setup::dismiss(this);
                        this.project_io_error = None;
                        window.focus(&this.focus_handle);
                        cx.notify();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.export_dialog_open {
                    if key == "escape" {
                        if let Some(job) = &this.export_job {
                            job.progress.cancel.store(true, Ordering::Relaxed);
                        } else {
                            this.export_dialog_open = false;
                            window.focus(&this.focus_handle);
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    } else if key == "tab" {
                        if event.keystroke.modifiers.shift { window.focus_prev(); } else { window.focus_next(); }
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if !cfg!(target_os = "macos") && event.keystroke.modifiers.alt && let Some(menu) = match key {
                    "f" => Some(EditorMenu::File), "e" => Some(EditorMenu::Edit),
                    "l" => Some(EditorMenu::Layout), "t" => Some(EditorMenu::Tools),
                    "h" => Some(EditorMenu::Help), _ => None,
                } {
                    this.toggle_menu(menu, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if matches!(this.open_menu, Some(EditorMenu::Timeline { .. }))
                    && matches!(key, "escape" | "left")
                    && let Some(flyout) = this.item_flyout.take()
                {
                    window.focus(&flyout.header);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.open_menu == Some(EditorMenu::Edit)
                    && matches!(key, "escape" | "left")
                    && let Some(branch) = this.edit_branch.take()
                {
                    window.focus(&this.edit_headers[branch as usize]);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // Branch rows consume Right themselves; Left closes a branch before switching headers.
                if matches!(key, "left" | "right") && !event.keystroke.modifiers.modified()
                    && let Some(next) = this.open_menu.and_then(|menu| menu.adjacent_header(key == "right"))
                {
                    this.toggle_menu(next, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if key == "escape" && this.open_menu.take().is_some() {
                    window.focus(&this.focus_handle);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.open_menu.is_some() && matches!(key, "up" | "down" | "tab") {
                    let previous = window.focused(cx);
                    let flyout = this.item_flyout.as_ref().filter(|_| matches!(this.open_menu, Some(EditorMenu::Timeline { .. })));
                    let in_pane = flyout.is_some_and(|f| f.contains_focus(window, cx));
                    if key == "up" || (key == "tab" && event.keystroke.modifiers.shift) {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    if (!this.menu_focus.contains_focused(window, cx)
                        || in_pane != flyout.is_some_and(|f| f.contains_focus(window, cx)))
                        && let Some(previous) = previous {
                        window.focus(&previous);
                    } else if flyout.is_some() && !in_pane {
                        this.item_flyout = None;
                        cx.notify();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" && this.dialogue_menu_open {
                    this.dialogue_menu_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                if key == "tab" && modifiers.secondary() && !modifiers.shift && !modifiers.alt {
                    if !event.is_held && !this.dialogue_input.read(cx).is_composing() {
                        focus_item_text_edit(this, window, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                // ⌃⌘F is the macOS full screen shortcut.
                if matches!(key, "f" | "h") && modifiers.secondary() && !modifiers.alt && !modifiers.shift
                    && !(cfg!(target_os = "macos") && modifiers.control)
                    && !this.dialogue_input.read(cx).is_composing() {
                    if !event.is_held {
                        this.open_menu = None;
                        search_editor::open(this, key == "h", window, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if (key == "n" || (key == "o" && this.open_shortcut()))
                    && modifiers.secondary() && !modifiers.alt && !modifiers.shift {
                    if !event.is_held && !this.dialogue_input.read(cx).is_composing() {
                        if key == "o" {
                            this.open_menu = None;
                            window.focus(&this.focus_handle);
                            project_open::open(this, window, cx);
                            cx.notify();
                        } else {
                            project_open::create(this, window, cx);
                        }
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if key == "s" && modifiers.secondary() && !modifiers.alt {
                    if !event.is_held && this.caption_edit.is_none()
                        && !this.dialogue_input.read(cx).is_composing() {
                        save_project(this, window, cx, modifiers.shift);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.open_menu.is_none() && !this.dialogue_input.read(cx).is_composing()
                    && let Some(name) = this.shortcuts.speaker_for(&this.project, key, modifiers)
                {
                    if !event.is_held {
                        this.dialogue_character = Some(name.clone());
                        this.dialogue_menu_open = false;
                        cx.notify();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if modifiers.secondary() && !modifiers.alt && this.open_menu.is_none()
                    && !this.dialogue_input.read(cx).is_composing()
                    && (key == "d" || (!modifiers.shift && matches!(key, "up" | "down" | "m")))
                    && this.shortcuts.action_for(key, modifiers).is_none()
                {
                    if key == "m" {
                        if !event.is_held { dialogue::toggle_seek(this, cx); }
                    } else {
                        dialogue::change_speaker(this, key == "up", key == "d", cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.dialogue_input.read(cx).focus_handle(cx).is_focused(window) {
                    if event.keystroke.key == "enter" && event.keystroke.modifiers.secondary()
                        && !this.dialogue_input.read(cx).is_composing()
                    {
                        dialogue::add_dialogue(this, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if obs_keys::keydown(this, event, window, cx) { return; }
                let configured = this.shortcuts.action_for(key, modifiers);
                let command = configured.map(shortcut_command).or_else(|| {
                    if event.keystroke.modifiers.secondary() {
                        match key {
                            "a" | "c" | "x" if modifiers.shift && !modifiers.alt =>
                                Some(EditorCommand::PlayheadItems(match key {
                                    "a" => PlayheadAction::Select, "c" => PlayheadAction::Copy, _ => PlayheadAction::Cut,
                                })),
                            "left" | "right" | "up" | "down" if modifiers.shift && modifiers.alt =>
                                Some(EditorCommand::SelectNeighbor(match key {
                                    "left" => clip_selection::Direction::Left,
                                    "right" => clip_selection::Direction::Right,
                                    "up" => clip_selection::Direction::Up,
                                    _ => clip_selection::Direction::Down,
                                })),
                            "left" | "right" if modifiers.shift && !modifiers.alt =>
                                Some(EditorCommand::SelectSide { right: key == "right" }),
                            "delete" if modifiers.shift => Some(EditorCommand::RippleDelete { all_tracks: false }),
                            "pageup" | "pagedown" if !modifiers.shift && !modifiers.alt =>
                                Some(EditorCommand::SwitchScene { forward: key == "pagedown" }),
                            "right" | "left" if !modifiers.shift && !modifiers.alt =>
                                Some(EditorCommand::SeekEditPoint { forward: key == "right" }),
                            _ => None,
                        }
                    } else {
                        match key {
                            "delete" if modifiers.shift => Some(EditorCommand::RippleDelete { all_tracks: true }),
                            "backspace" => Some(EditorCommand::Delete),
                            "right" | "left" if !modifiers.shift && !modifiers.alt =>
                                Some(EditorCommand::StepFrame { forward: key == "right" }),
                            "up" | "down" if !modifiers.shift && !modifiers.alt =>
                                Some(EditorCommand::ScrollLayer { down: key == "down" }),
                            "home" if !modifiers.shift && !modifiers.alt => Some(EditorCommand::SeekStart),
                            "end" if !modifiers.shift && !modifiers.alt => Some(EditorCommand::SeekEnd),
                            _ => None,
                        }
                    }
                });
                if this.open_menu.is_none() && let Some(command) = command {
                    run_editor_command(this, command, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
    }

    fn surface(&self, palette: Palette, cx: &Context<Self>) -> gpui::Div {
        div()
            .relative()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event, _, cx| {
                    preview_position::finish(this, event, cx);
                    if std::mem::take(&mut this.workspace_resized) {
                        save_workspace(this);
                    }
                    let property_changed = finish_property_drag(this);
                    if property_changed {
                        schedule_autosave(this, cx);
                    }
                    let clip_changed = finish_clip_drag(this, event);
                    if clip_changed {
                        restart_playback_from_cursor(this, cx);
                        schedule_autosave(this, cx);
                    }
                    let inspector_changed = finish_inspector_drag(this, cx);
                    if inspector_changed {
                        schedule_autosave(this, cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up_out(MouseButton::Left, cx.listener(|view, _, _, cx| {
                preview_position::cancel(view, cx);
                view.clip_drag = None;
                if std::mem::take(&mut view.workspace_resized) { save_workspace(view); }
                if finish_property_drag(view) || finish_inspector_drag(view, cx) {
                    schedule_autosave(view, cx);
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, cx| {
                preview_position::update(view, event, cx);
                if event.pressed_button != Some(MouseButton::Middle) {
                    view.preview_pan_drag = None;
                } else if let Some((previous, limit)) = view.preview_pan_drag {
                    let offset = clamp_preview_pan(view.preview_pan + (event.position - previous), limit);
                    view.preview_pan_drag = Some((event.position, limit));
                    if view.preview_pan != offset {
                        view.preview_pan = offset;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|view, _, _, _| view.preview_pan_drag = None))
            .size_full()
            .flex()
            .flex_col()
            .border_1()
            .border_color(palette.border)
            .bg(palette.window)
            .text_color(palette.foreground)
            .font_family(JAPANESE_FONT)
    }

    pub(crate) fn project_title(&self) -> &str {
        self.project_path.as_deref().and_then(Path::file_name)
            .and_then(|name| name.to_str()).unwrap_or(&self.project.title)
    }

    fn request_quit(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.export_job {
            job.progress.cancel.store(true, Ordering::Relaxed);
            self.export_dialog_open = true;
            cx.notify();
        } else if self.dirty && project_for_save(&self.project, self.active_scene_index)
            .save(&recovery::snapshot_path(&self.project_key, self.autosave_generation)).is_err() {
            self.status = "Could not preserve recovery snapshot";
            cx.notify();
        } else {
            cx.quit();
        }
    }

    fn main_surface(&self, window: &mut Window, geometry: &dock::Geometry, cx: &mut Context<Self>) -> gpui::Div {
        let duration = export_range::scene_frames(&self.project);
        let palette = self.theme.palette();
        self.surface(palette, cx)
            .on_action(cx.listener(native_menu::run))
            .on_action(cx.listener(native_menu::run_shortcut))
            .when(!cfg!(target_os = "macos"), |root| root.child(
                div()
                    .h(px(25.))
                    .flex_shrink_0()
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .bg(palette.window)
                    .border_b_1()
                    .border_color(palette.border)
                    .text_size(px(11.))
                    .child(
                        div()
                            .size(px(14.))
                            .rounded(px(3.))
                            .bg(rgb(0x1f6feb))
                            .text_color(rgb(0xffffff))
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("S"),
                    )
                    .child(
                        div()
                            .ml(px(7.))
                            .min_w_0().truncate()
                            .child({
                                format!("SVVM — {}{}", self.project_title(), if self.dirty { " *" } else { "" })
                            }),
                    )
                    .child(
                        div()
                            .id("window-drag-region")
                            .flex_1()
                            .h_full()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, event: &gpui::MouseDownEvent, window, _| {
                                    if event.click_count >= 2 {
                                        window.zoom_window();
                                    } else {
                                        window.start_window_move();
                                    }
                                }),
                            ),
                    )
                    .when(!cfg!(target_os = "macos"), |bar| bar.child(titlebar_button(
                        Icon::Minimize, "最小化",
                        "window-minimize",
                        28.,
                        palette,
                        cx.listener(|_, _, window, _| window.minimize_window()),
                    ))
                    .child(titlebar_button(
                        Icon::Maximize, "最大化 / 元に戻す",
                        "window-maximize",
                        28.,
                        palette,
                        cx.listener(|_, _, window, _| window.zoom_window()),
                    ))
                    .child(titlebar_button(
                        Icon::ClosePane, "閉じる",
                        "window-close",
                        32.,
                        palette,
                        cx.listener(|this, _, _, cx| this.request_quit(cx)),
                    ))),
            )
            .child(
                controls::menu_bar(palette.theme()).h(px(18.)).px(px(2.))
                    .children(EditorMenu::HEADERS.into_iter().enumerate().map(|(index, (menu, label, width))| {
                        let activate: Rc<ButtonAction> = Rc::new(cx.listener(move |this, _, window, cx| {
                            this.toggle_menu(menu, window, cx);
                        }));
                        controls::menu_header(("editor-menu", index), label, palette.theme(), true, self.open_menu == Some(menu))
                            .w(px(width)).flex_shrink_0()
                            .on_mouse_move(cx.listener(move |view, _, window, cx| {
                                if view.open_menu != Some(menu) && view.open_menu.and_then(EditorMenu::header_index).is_some() {
                                    view.toggle_menu(menu, window, cx);
                                }
                            }))
                            .on_click(button_click_handler(activate.clone()))
                            .on_key_down(button_key_handler(activate))
                    }))
                    .child(controls::menu_header("plugin-manager", "プラグイン管理", palette.theme(), !self.plugin_busy, false)
                        .flex_none()
                        .when(!self.plugin_busy, |button| button.on_click(cx.listener(|view, _, window, cx| {
                            plugin_editor::open(view, window, cx);
                        })))),
            ))
            .child(self.editor(window, geometry, false, palette, cx))
            .when(!self.status_bar_hidden, |root| root.child(
                controls::status_bar(palette.theme())
                    .min_h(px(26.)).h(px(26.)).px(px(4.)).gap(px(0.))
                    .text_size(px(11.))
                    .child(seek_field(self, true, palette, cx))
                    .child(format!(" / {}　", format_time(duration, self.project.frame_rate_num, self.project.frame_rate_den)))
                    .child(seek_field(self, false, palette, cx))
                    .child(format!(
                        " / {}　×{}　{}{}",
                        duration,
                        zoom_label(self.timeline_zoom),
                        self.project.title,
                        if self.dirty { "*" } else { "" },
                    ))
                    .map(|bar| {
                        let p = &self.project;
                        let rate = if p.frame_rate_den == 1 { p.frame_rate_num.to_string() }
                            else { format!("{}/{}", p.frame_rate_num, p.frame_rate_den) };
                        let bar = bar.child(file_button(
                            format!("{}×{}  {rate}fps  {}Hz", p.width, p.height, p.audio_sample_rate),
                            "status-video-info", palette, cx.listener(|view, _, window, cx| project_open::edit_video_info(view, window, cx)))
                            .ml(px(8.)).h(px(21.)).text_size(px(11.)).flex_shrink_0())
                            .child(div().ml(px(10.)).min_w_0().truncate().child(self.status)
                                .when(self.status == "軌跡を記録しました", |s| s.child(format!("　{}", self.motion_report)))
                                .when(self.status == "プラグインの実行が完了しました", |s| s.child(format!("　{}", self.plugin_report))));
                        if let Some(error) = self.scenario_error.as_ref().filter(|_| {
                            matches!(self.status, "話者設定を読み込めませんでした" | "台本を開けませんでした"
                                | "セリフを追加できませんでした" | "字幕を読み込めませんでした" | "字幕を書き出せませんでした"
                                | "テンプレートを保存できませんでした" | "テンプレートを挿入できませんでした")
                        }) {
                            bar.child(div().ml(px(5.)).overflow_hidden().child(error.clone()))
                        } else {
                            bar
                        }
                    }),
            ))
    }

    fn dialogs(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        div().relative().size_full().track_focus(&self.focus_handle)
            .when(self.curves.is_some(), |root| root.child(curves::dialog(self, palette, cx)))
            .when(self.mixer.is_some(), |root| root.child(mixer::dialog(self, palette, cx)))
            .when(self.render_queue.is_some(), |root| root.child(render_queue::dialog(self, palette, cx)))
            .when(self.transcribe.is_some(), |root| root.child(transcribe::dialog(self, palette, cx)))
            .when(self.tracking.is_some(), |root| root.child(tracking::dialog(self, palette, cx)))
            .when(self.camera.is_some(), |root| root.child(camera::dialog(self, palette, cx)))
            .when(self.export_dialog_open, |root| root.child(export_dialog::render(self, palette, cx)))
            .when_some(self.help_page, |root, page| root.child(help_dialog(page, self, palette, cx)))
            .when_some(self.expression_edit.as_ref(), |root, edit| root.child(expression_editor::dialog(edit, &self.thumbnail_cache, palette, cx)))
            .when_some(self.caption_style.as_ref(), |root, edit| root.child(caption_style::dialog(edit, palette, cx)))
            .when_some(self.effects_edit.as_ref(), |root, edit| root.child(effect_editor::dialog(edit, palette, cx)))
            .when_some(self.caption_edit.as_ref(), |root, edit| root.child(caption_dialog(edit, &self.project, palette, cx)))
            .when_some(self.character_edit.as_ref(), |root, edit| root.child(character_editor::dialog(edit, palette, cx)))
            .when_some(self.plugin_edit.as_ref(), |root, edit| root.child(plugin_editor::dialog(edit, &self.packages, palette, cx)))
            .when_some(self.video_info_edit.as_ref(), |root, edit| root.child(project_open::dialog(edit, self.dirty, palette, cx)))
            .when_some(self.scenario_edit.as_ref(), |root, edit| root.child(scenario_editor::dialog(edit, &self.project, palette, cx)))
            .when_some(self.mouth_edit.as_ref(), |root, edit| root.child(mouth_editor::dialog(edit, palette, cx)))
            .when_some(self.relink_edit.as_ref(), |root, edit| root.child(relink_editor::dialog(edit, palette, cx)))
            .when_some(self.track_edit.as_ref(), |root, edit| root.child(track_editor::dialog(edit, palette, cx)))
            .when_some(self.field_edit.as_ref(), |root, edit| root.child(field_editor::dialog(edit, palette, cx)))
            .when_some(self.item_color_edit.as_ref(), |root, edit| root.child(item_color_editor::dialog(edit, palette, cx)))
            .when_some(self.space_edit.as_ref(), |root, edit| root.child(space_editor::dialog(edit, palette, cx)))
            .when_some(self.search_edit.as_ref(), |root, edit| root.child(search_editor::dialog(edit, palette, cx)))
            .when_some(self.script_list.as_ref(), |root, list| root.child(script_list::dialog(list, palette, cx)))
            .when_some(self.production.as_ref(), |root, edit| root.child(production_tools::dialog(edit, &self.packages, palette, cx)))
            .when_some(self.obs_keys.as_ref(), |root, edit| root.child(obs_keys::dialog(edit, palette, cx)))
            .when_some(self.shape_edit.as_ref(), |root, edit| root.child(shape_editor::dialog(edit, palette, cx)))
            .into_any_element()
    }
}

impl Gallery {
    fn selected_media_duration(&self, clip: &Clip) -> Option<f64> {
        let path = clip.source.as_deref()?;
        self.media_metadata.get(path).and_then(|(_, duration)| *duration)
            .or_else(|| self.mesh_source_size.as_ref().filter(|(cached, _, _)| cached == path)?.2)
            .or_else(|| self.waveform_cache.files.get(Path::new(path))?
                .get(&clip.audio_track_index)?.as_ref().map(|(duration, _)| *duration))
    }

    fn content_boundaries(&self, clip: &Clip) -> Option<timeline_snap::ContentBoundaries> {
        let seconds_per_frame = f64::from(self.project.frame_rate_den) / f64::from(self.project.frame_rate_num);
        let duration = if let Some(scene) = clip.scene_ref {
            let timeline = self.project.editor_timeline(scene, self.active_scene_index)?;
            export_range::scene_frames(timeline) as f64 * f64::from(timeline.frame_rate_den) / f64::from(timeline.frame_rate_num)
        } else {
            self.selected_media_duration(clip)?
        };
        timeline_snap::ContentBoundaries::new(clip, duration, seconds_per_frame)
    }

    fn timeline_start(&self) -> f64 {
        self.timeline_origin_frame as f64 + self.timeline_fraction
    }

    fn set_timeline_start(&mut self, start: f64) {
        self.timeline_origin_frame = start as u64;
        self.timeline_fraction = start.fract();
    }

    fn timeline_inset(&self) -> f32 {
        (self.timeline_fraction * f64::from(self.timeline_zoom)) as f32
    }

    fn timeline_scroll_handle(&self) -> gpui::ScrollHandle {
        self.timeline_scroll.0.borrow().base_handle.clone()
    }

    fn folded_layers(&self) -> Vec<usize> {
        if self.compact_dialogue || self.auto_portrait {
            clip_selection::folded_layers(&self.project, self.selected_clip, self.compact_dialogue)
        } else { Vec::new() }
    }

    fn reveal_layer(&self, index: usize) {
        let row = index - self.folded_layers().partition_point(|&hidden| hidden < index);
        self.timeline_scroll.scroll_to_item(row, gpui::ScrollStrategy::Center);
    }

    fn reveal_selected_layer(&self) {
        if let Some(id) = self.selected_clip
            && let Some(index) = self.project.tracks.iter().position(|t| t.clips.iter().any(|clip| clip.id == id))
        {
            self.reveal_layer(index);
        }
    }

    fn open_shortcut(&self) -> bool {
        let ctrl = gpui::Modifiers::secondary_key();
        self.shortcuts.action_for("o", ctrl).is_none() && self.shortcuts.speaker_for(&self.project, "o", ctrl).is_none()
    }

    fn toggle_menu(&mut self, menu: EditorMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = (self.open_menu != Some(menu)).then_some(menu);
        self.menu_window = Some(window.window_handle().window_id());
        if self.open_menu == Some(EditorMenu::Tools) {
            self.plugin_menu = plugins::registry::list().unwrap_or_default();
        }
        self.edit_branch = None;
        self.item_flyout = None;
        self.dialogue_menu_open = false;
        self.file_menu_section = None;
        self.editing = None;
        window.focus(&self.focus_handle);
        if let Some(EditorMenu::AddEffect { audio, .. }) = self.open_menu {
            self.effect_search = Some(effect_editor::Search::new(audio, self.theme, window, cx));
        } else if let Some(menu) = self.open_menu.filter(|m| m.header_index().is_some() || matches!(m,
            EditorMenu::Timeline { .. } | EditorMenu::Track { .. } | EditorMenu::PreviewContext { .. }
            | EditorMenu::PropertyContext { .. })) {
            let focus = if menu == EditorMenu::Edit {
                self.edit_headers[EditBranch::Preview as usize].clone()
            } else {
                self.edit_pane_focus.clone()
            };
            window.on_next_frame(move |window, _| window.focus(&focus));
        } else if matches!(self.open_menu, Some(EditorMenu::Scene { .. } | EditorMenu::SceneSource { .. } | EditorMenu::SceneUses(_) | EditorMenu::RecentMedia(_) | EditorMenu::PreviewZoom(_) | EditorMenu::PreviewSpeed(_) | EditorMenu::ControlPoints(_) | EditorMenu::FrameImage(_) | EditorMenu::Waveform(_) | EditorMenu::Blend(_) | EditorMenu::PortraitCharacter(_) | EditorMenu::TransitionType(_) | EditorMenu::TransitionEasing(_) | EditorMenu::TimerFormat(_))) {
            let focus = self.edit_pane_focus.clone();
            window.on_next_frame(move |window, _| window.focus(&focus));
        } else if self.open_menu.is_some() {
            window.on_next_frame(|window, _| {
                window.blur();
                window.focus_next();
            });
        }
        cx.notify();
    }

    fn editor(
        &self,
        window: &mut Window,
        geometry: &dock::Geometry,
        detached: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let window_width = f32::from(window.viewport_size().width);
        let window_height = f32::from(window.viewport_size().height);
        let owns_menu = self.menu_window == Some(window.window_handle().window_id());
        if owns_menu && matches!(self.open_menu, Some(EditorMenu::Timeline { .. })) && let Some(flyout) = &self.item_flyout {
            flyout.focus_first_row(window);
        }
        let (preview_panel_width, preview_height) = self.preview_size();
        let inspector = self.panel_bounds[EditorPane::Inspector as usize];
        let right_panel_width = inspector.w;
        let timeline = self.panel_bounds[EditorPane::Timeline as usize];
        let inset = self.timeline_inset();
        let timeline_window_x = timeline.x + TIMELINE_WINDOW_X - inset;
        let (canvas_width, canvas_height, canvas_zoom) = preview_canvas(
            preview_panel_width, preview_height, self.project.width, self.project.height, self.preview_zoom,
        );
        let preview_content: gpui::AnyElement = self
            .preview_image
            .as_ref()
            .map(|image| {
                img(image.clone()).size_full().object_fit(gpui::ObjectFit::Contain).into_any_element()
            })
            .unwrap_or_else(|| {
                div()
                    .text_color(rgb(0xe7e7e7))
                    .child(if self.preview_queue.pending() {
                        "Rendering preview…"
                    } else if self.preview_queue.has_requested() {
                        "Preview unavailable"
                    } else {
                        "Preparing preview…"
                    })
                    .into_any_element()
            });
        let pixels_per_frame = self.timeline_zoom;
        let timeline_panel_width = timeline.w;
        let timeline_view_width = (timeline_panel_width - TIMELINE_WINDOW_X).max(1.0);
        let marks: Vec<_> = ruler_marks(self.project.frame_rate_num, self.project.frame_rate_den,
            pixels_per_frame, self.timeline_origin_frame, timeline_view_width + inset)
            .map(|(frame, x, index)| (frame, x - inset, index)).collect();
        let project_end_frame = export_range::scene_frames(&self.project);
        let (max_origin, timeline_thumb_width) = timeline_scrollbar(timeline_view_width, project_end_frame, pixels_per_frame);
        let timeline_thumb_left = if max_origin > 0. {
            (self.timeline_start() / max_origin).min(1.) as f32 * (timeline_view_width - timeline_thumb_width)
        } else { 0. };
        let scroll_timeline = cx.listener(move |this, event: &gpui::DragMoveEvent<ScrollTimeline>, _, cx| {
            let travel = f32::from(event.bounds.size.width) - timeline_thumb_width;
            if travel > 0. {
                let x = f32::from(event.event.position.x - event.bounds.left()) - timeline_thumb_width / 2.;
                this.set_timeline_start(f64::from((x / travel).clamp(0., 1.)) * max_origin);
                cx.notify();
            }
        });
        let selection = clip_selection::selected(self);
        let ruler = timeline_ruler(self.project.current_frame, pixels_per_frame, self.timeline_origin_frame,
            timeline_window_x, inset, self.project.frame_rate_num, self.project.frame_rate_den, &marks, palette, cx);
        let guides = match self.project.grid {
            Some(grid) if grid.enabled => {
                let mut marks = grid.spacing(&self.project).marks(self.timeline_origin_frame, pixels_per_frame, timeline_view_width + inset);
                for (x, _) in &mut marks { *x -= inset; }
                marks
            }
            None if self.timeline_guides => marks.iter()
                .filter(|(_, _, i)| i % 10 == 0).map(|&(_, x, _)| (x, false)).collect(),
            _ => Vec::new(),
        };
        let folded = self.folded_layers();
        let timeline_tracks = gpui::uniform_list("timeline-track-scroll", self.project.tracks.len() - folded.len(),
            cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                range.map(|row| {
                    let index = physical_layer(&folded, row);
                    let track = &view.project.tracks[index];
                    timeline_track(
                        track, index, view.active_layer == Some(track.id) || view.extra_layers.contains(&track.id),
                        view.layer_height, view, timeline_view_width, &selection, view.clip_drag.as_ref(), view.project.current_frame,
                        palette, pixels_per_frame, view.timeline_origin_frame, timeline_window_x,
                        &guides,
                        view.open_menu.is_none(), &view.item_colors, &view.waveform_cache,
                        (view.waveform_visibility, view.waveform_hover), &view.thumbnail_cache,
                        view.project.frame_rate_den as f64 / view.project.frame_rate_num as f64, cx,
                    )
                }).collect()
            }))
            .track_scroll(self.timeline_scroll.clone())
            .flex_1().min_h(px(0.));
        let voice_tools = |cx: &Context<Gallery>| div().flex().flex_col().flex_shrink_0()
                    .child(file_menu_button(
                        "話者設定を読み込む…",
                        "load-voice-characters",
                        palette,
                        cx.listener(|this, _, _, cx| load_voice_characters(this, cx)),
                    ));
        let file_toolbar = |cx: &Context<Gallery>| {
            let scene_buttons = std::iter::once((0, self.project.title.clone()))
                .chain(
                    self.project
                        .additional_scenes
                        .iter()
                        .enumerate()
                        .map(|(index, scene)| (index + 1, scene.title.clone())),
                )
                .map(|(index, name)| {
                    let activate: Rc<ButtonAction> = Rc::new(cx.listener(move |this, _, _, cx| {
                            this.open_menu = None;
                            switch_active_scene(this, index, cx);
                            cx.notify();
                    }));
                    controls::menu_item(("scene", index), name, index == self.active_scene_index, palette.theme())
                        .on_click(button_click_handler(activate.clone()))
                        .on_key_down(button_key_handler(activate))
                });
            let recovery_buttons = self.recoveries.iter().map(|entry| {
                let path = entry.path.clone();
                let label = format!("復旧データを読み込む（{}）", entry.label);
                let id = SharedString::from(format!("recover-{}", path.display()));
                file_menu_button(
                    label,
                    id,
                    palette,
                    cx.listener(move |this, _, window, cx| load_recovery(this, path.clone(), window, cx)),
                )
            });
            let section = |section, title, content| file_menu::section(
                title,
                self.file_menu_section == Some(section),
                content,
                palette,
                cx.listener(move |view, _, _, cx| {
                    file_menu::toggle(view, section);
                    cx.notify();
                }),
            );
            controls::menu_popup(palette.theme())
                .id("file-popup").absolute().top_0().left(px(2.)).w(px(318.))
                .max_h(px((window_height - 66.).max(24.))).overflow_y_scroll()
                .child(editor_menu_command("新規プロジェクト…", Some("Ctrl+N"), false, true,
                    palette.theme(), cx, project_open::create)
                    .menu_icon(Icon::NewFile, palette.theme(), true)
                    .track_focus(&self.edit_pane_focus))
                .child(editor_menu_command("プロジェクトを開く…", self.open_shortcut().then_some("Ctrl+O"), false, true,
                    palette.theme(), cx, project_open::open)
                    .menu_icon(Icon::OpenFile, palette.theme(), true))
                .child(editor_menu_command("PSD・OBS・AviUtl・音声合成を変換…", None, false, true,
                    palette.theme(), cx, project_open::convert))
                .child(editor_menu_command("上書き保存", Some("Ctrl+S"), false, true, palette.theme(), cx,
                    |view, window, cx| save_project(view, window, cx, false))
                    .menu_icon(Icon::Save, palette.theme(), true))
                .child(editor_menu_command("名前を付けて保存…", Some("Ctrl+Shift+S"), false, true, palette.theme(), cx,
                    |view, window, cx| save_project(view, window, cx, true))
                    .menu_icon(Icon::SaveAs, palette.theme(), true))
                .child(controls::menu_separator(palette.theme()))
                .child(editor_menu_command("書き出し…", None, false, true, palette.theme(), cx,
                    export_dialog::open)
                    .menu_icon(Icon::Export, palette.theme(), true))
                .child(editor_menu_command("動画設定…", None, false, true, palette.theme(), cx, project_open::edit_video_info)
                    .menu_icon(Icon::Settings, palette.theme(), true))
                .child(editor_menu_command("素材を読み込む…", None, false, true, palette.theme(), cx,
                    |view, _, cx| open_media_import(view, None, "素材を読み込む", cx))
                    .menu_icon(Icon::AddVideo, palette.theme(), true))
                .child(media_direction_toggle(self, palette.theme(), cx))
                .child(editor_menu_command("欠落素材を再リンク…", None, false, true, palette.theme(), cx, relink_editor::open))
                .child(controls::menu_separator(palette.theme()))
                .child(editor_menu_command("YMM4互換コピーを保存…", None, false, true,
                    palette.theme(), cx, |view, _, cx| ymmp_actions::save_copy(view, false, cx))
                    .menu_icon(Icon::Copy, palette.theme(), true))
                .child(editor_menu_command("YMM4用に素材もコピー（合成音声を固定）…", None, false, true,
                    palette.theme(), cx, |view, _, cx| ymmp_actions::save_copy(view, true, cx))
                    .menu_icon(Icon::Copy, palette.theme(), true))
                .child(controls::menu_separator(palette.theme()))
                .child(section(file_menu::Section::FrameImages, "フレーム画像",
                    div().flex().flex_col().children(frame_image_commands(palette.theme(), cx))))
                .child(section(file_menu::Section::Subtitles, "字幕",
                    div().flex().flex_col()
                        .child(editor_menu_command("字幕を読み込む（SRT・SUB・SBV・VTT）…", None, false, true, palette.theme(), cx, srt_actions::import)
                            .menu_icon(Icon::AddText, palette.theme(), true))
                        .child(editor_menu_command("字幕から音声を生成…", None, false, !self.dialogue_busy, palette.theme(), cx,
                            |view, _, cx| srt_actions::import_voice(view, false, cx)))
                        .child(editor_menu_command("YMMPのセリフを時刻どおりに再合成…", None, false, !self.dialogue_busy, palette.theme(), cx,
                            |view, _, cx| srt_actions::import_voice(view, true, cx)))
                        .child(editor_menu_command("字幕を書き出す（SRT・SUB・SBV・VTT）…", None, false, true, palette.theme(), cx, srt_actions::export)
                            .menu_icon(Icon::Export, palette.theme(), true))))
                .child(section(file_menu::Section::Templates, "テンプレート",
                    div().flex().flex_col()
                        .child(editor_menu_command("選択をテンプレートとして保存…", None, false,
                            self.selected_clip.is_some(), palette.theme(), cx, template_actions::save)
                            .menu_icon(Icon::Template, palette.theme(), self.selected_clip.is_some()))
                        .child(editor_menu_command("再生位置にテンプレートを挿入…", None, false,
                            true, palette.theme(), cx, template_actions::insert)
                            .menu_icon(Icon::Template, palette.theme(), true))
                        .child(editor_menu_command("テンプレートの効果だけを追加…", None, false,
                            self.selected_clip.is_some(), palette.theme(), cx, template_actions::add_effects)
                            .menu_icon(Icon::Template, palette.theme(), self.selected_clip.is_some()))
                        .child(editor_menu_command("シーンをテンプレートとして保存…", None, false, true, palette.theme(), cx,
                            |view, _, cx| template_actions::save_scene(view, view.active_scene_index, cx))
                            .menu_icon(Icon::Template, palette.theme(), true))
                        .child(editor_menu_command("シーンテンプレートを挿入…", None, false, true, palette.theme(), cx,
                            template_actions::insert_scene)
                            .menu_icon(Icon::Template, palette.theme(), true))))
                .child(section(file_menu::Section::Scenes, "シーン",
                    div().flex().flex_col()
                        .children(scene_buttons)
                        .child(file_menu_button(
                            "シーンを追加",
                            "new-scene",
                            palette,
                            cx.listener(|this, _, _, cx| create_scene(this, cx)),
                        ))
                        .child(editor_menu_command("再生位置にシーンを挿入…", None, false,
                            !self.project.additional_scenes.is_empty(), palette.theme(), cx,
                            |view, window, cx| view.toggle_menu(EditorMenu::SceneSource { adding: true }, window, cx))
                            .menu_icon(Icon::Scene, palette.theme(), !self.project.additional_scenes.is_empty()))))
                .when(!self.recoveries.is_empty(), |menu| menu.child(section(
                    file_menu::Section::Recoveries,
                    "復旧データ",
                    div().flex().flex_col().children(recovery_buttons),
                )))
        };
        let popup = self.open_menu.filter(|_| owns_menu).map(|menu| match menu {
            EditorMenu::File => file_toolbar(cx).into_any_element(),
            EditorMenu::Timeline { position, track_id, cursor_split_frame } => {
                let parent = timeline_menu(self, track_id, cursor_split_frame, item_menu::Page::Main, palette, cx);
                div().absolute().inset_0().child(context_popup(position, window_height, parent))
                    .when_some(self.item_flyout.as_ref(), |root, flyout| {
                        let pane = timeline_menu(self, track_id, cursor_split_frame, flyout.page, palette, cx);
                        root.child(flyout.popup(pane, window_width, window_height))
                    }).into_any_element()
            }
            EditorMenu::Track { position, track_id } => context_popup(position, window_height,
                track_menu(self, track_id, palette, cx)).into_any_element(),
            EditorMenu::PreviewContext { position } => context_popup(position, window_height,
                preview_menu::menu(self, palette, cx)).into_any_element(),
            EditorMenu::PropertyContext { position, clip_id, property } => context_popup(position, window_height,
                property_menu::menu(self, clip_id, property, palette, cx)).into_any_element(),
            EditorMenu::Scene { position, index } => {
                let [move_left, move_right, delete, uses] = scene_tab_entries(self, index, palette.theme(), cx);
                gpui::anchored().position(position).snap_to_window()
                    .child(controls::menu_popup(palette.theme()).id("scene-tab-menu").w(px(252.))
                        .child(editor_menu_command("名前を変更", None, false, true, palette.theme(), cx,
                            move |view, window, cx| field_editor::open(view, index, window, cx))
                            .menu_icon(Icon::Settings, palette.theme(), true)
                            .track_focus(&self.edit_pane_focus))
                        .child(controls::menu_separator(palette.theme()))
                        .child(move_left)
                        .child(move_right)
                        .child(controls::menu_separator(palette.theme()))
                        .child(delete)
                        .child(controls::menu_separator(palette.theme()))
                        .child(uses)
                        .child(editor_menu_command("別ウィンドウでプレビュー", None, false, true, palette.theme(), cx,
                            move |view, _, cx| scene_preview::open(view, index, cx))
                            .menu_icon(Icon::Scene, palette.theme(), true))
                        .child(controls::menu_separator(palette.theme()))
                        .child(editor_menu_command("シーンをテンプレートとして保存…", None, false, true, palette.theme(), cx,
                            move |view, _, cx| template_actions::save_scene(view, index, cx))
                            .menu_icon(Icon::Template, palette.theme(), true))
                        .child(editor_menu_command("シーンテンプレートを挿入…", None, false, true, palette.theme(), cx,
                            template_actions::insert_scene)
                            .menu_icon(Icon::Template, palette.theme(), true)))
                    .into_any_element()
            },
            EditorMenu::SceneSource { adding } => scene_source_menu(self, adding, palette, cx).into_any_element(),
            EditorMenu::SceneUses(index) => scene_uses_menu(self, index, palette, cx).into_any_element(),
            EditorMenu::RecentMedia(bounds) => {
                let theme = palette.theme();
                let browse = editor_menu_command("素材を読み込む…", None, false, true, theme, cx,
                    |view, _, cx| open_media_import(view, None, "素材を読み込む", cx)).track_focus(&self.edit_pane_focus);
                let entries = self.recent_media.iter().enumerate().map(|(row, path)| {
                    let label = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let path = path.clone();
                    let hint = path.display().to_string();
                    editor_menu_command_element(("recent-media", row), label, None, false, true, theme, cx,
                        move |view, _, cx| import_paths(view, None, None, std::future::ready(Ok(vec![path.clone()])), cx))
                        .tooltip(move |_, app| app.new(|_| EditorTooltip { text: hint.clone().into(), theme }).into())
                });
                editor_combo_popup(bounds, window_height, 300., self.recent_media.len() + 2, theme,
                    [browse, media_direction_toggle(self, theme, cx)].into_iter().chain(entries)).into_any_element()
            }
            EditorMenu::PreviewZoom(bounds) => preview_zoom_menu(self, bounds, window_height, palette, cx).into_any_element(),
            EditorMenu::PreviewSpeed(bounds) => preview_speed_menu(self, bounds, window_height, palette, cx).into_any_element(),
            EditorMenu::ControlPoints(bounds) => editor_combo_popup(bounds, window_height, 198., 3, palette.theme(),
                workspace::ControlPointVisibility::OPTIONS.map(|(visibility, label)| {
                    let selected = self.control_points == visibility;
                    editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, _| {
                        view.control_points = visibility;
                        save_workspace(view);
                    }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                })).into_any_element(),
            EditorMenu::FrameImage(bounds) => editor_combo_popup(bounds, window_height, 244., FRAME_IMAGE_ACTIONS.len(), palette.theme(),
                frame_image_commands(palette.theme(), cx).enumerate().map(|(index, row)| {
                    row.when(index == 0, |row| row.track_focus(&self.edit_pane_focus))
                })).into_any_element(),
            EditorMenu::Waveform(bounds) => editor_combo_popup(bounds, window_height, 168., 3, palette.theme(),
                [(WaveformVisibility::Always, "常に表示"), (WaveformVisibility::Hover, "マウスを重ねたときに表示"),
                    (WaveformVisibility::Hidden, "自動表示しない")].map(|(visibility, label)| {
                    let selected = self.waveform_visibility == visibility;
                    editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, _| {
                        view.waveform_visibility = visibility;
                        view.waveform_hover = None;
                        save_workspace(view);
                    }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                })).into_any_element(),
            EditorMenu::AddEffect { bounds, audio } =>
                effect_editor::add_menu(self, audio, bounds, window_height, palette, cx).into_any_element(),
            EditorMenu::PortraitCharacter(bounds) => {
                let current = selected_clip_in_project(self).and_then(|(_, clip)| clip.portrait.as_ref());
                let names: BTreeSet<_> = self.project.voice_characters.keys()
                    .chain(self.project.tracks.iter().flat_map(|track| &track.clips)
                        .filter_map(|clip| clip.voice.as_ref().map(|v| &v.character)
                            .or_else(|| clip.portrait.as_ref().map(|p| &p.character))))
                    .collect();
                let hide = current.is_some_and(|p| p.hide_when_no_speech);
                let role = current.map_or(document::PortraitRole::Base, |p| p.role);
                editor_combo_popup(bounds, window_height, 166., names.len() + 1, palette.theme(),
                    std::iter::once(None).chain(names.into_iter().map(Some)).enumerate().map(|(i, name)| {
                        let selected = current.map(|p| &p.character) == name;
                        let label = name.map_or_else(|| "指定なし（画像）".to_owned(), Clone::clone);
                        let name = name.cloned();
                        editor_menu_command_element(("portrait-character", i), label, None, selected, true,
                            palette.theme(), cx, move |view, _, cx| {
                                if !selected {
                                    set_portrait(view, name.clone().map(|character| document::PortraitClip {
                                        character, role, hide_when_no_speech: hide,
                                    }), cx);
                                }
                            }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::Blend(bounds) => {
                let current = selected_clip_in_project(self).map(|(_, clip)| clip.blend);
                let modes = blend::Blend::OPTIONS;
                editor_combo_popup(bounds, window_height, 166., modes.len(), palette.theme(),
                    modes.iter().map(|&(blend, label)| {
                        let selected = current == Some(blend);
                        editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            let Some(clip_id) = view.selected_clip else { return };
                            if selected { return; }
                            let edit = display_command(&view.project, EditCommand::SetClipBlend { clip_id, blend });
                            if view.history.execute(&mut view.project, edit).is_ok() {
                                schedule_autosave(view, cx);
                            }
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::TransitionType(bounds) => {
                let current = selected_clip_in_project(self).map(|(_, clip)| clip.transition_style);
                editor_combo_popup(bounds, window_height, 166., TRANSITION_TYPES.len(), palette.theme(),
                    TRANSITION_TYPES.into_iter().map(|style| {
                        let selected = current.is_some_and(|s| std::mem::discriminant(&s) == std::mem::discriminant(&style));
                        editor_menu_command(transition_label(style), None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            if selected { return; }
                            let easing = match style {
                                TransitionStyle::ColorFade { .. } | TransitionStyle::Switch | TransitionStyle::Overlay { .. } => InterpolationMode::Linear,
                                TransitionStyle::ShrinkRotate { .. } | TransitionStyle::Flip { .. }
                                | TransitionStyle::CubeRotation { .. } | TransitionStyle::Swap { .. } => InterpolationMode::SineInOut,
                                TransitionStyle::GetUp { .. } => InterpolationMode::Expo(document::FadeMode::Out),
                                TransitionStyle::RandomLine { .. } | TransitionStyle::RuleImage { .. } => InterpolationMode::Linear,
                                _ => InterpolationMode::Expo(document::FadeMode::InOut),
                            };
                            set_transition(view, style, easing, cx);
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::TimerFormat(bounds) => {
                let current = selected_clip_in_project(self).and_then(|(_, clip)| clip.timer);
                let formats = timer::TimerFormat::ALL;
                editor_combo_popup(bounds, window_height, 166., formats.len(), palette.theme(),
                    formats.into_iter().map(|format| {
                        let selected = current.is_some_and(|timer| timer.format == format);
                        editor_menu_command(format.label(), None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            if !selected { edit_timer(view, cx, |timer| timer.format = format); }
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::TransitionEasing(bounds) => {
                let current = selected_clip_in_project(self).and_then(|(_, clip)| clip.transition);
                let choices = transition_easing_choices();
                let count = choices.clone().count();
                editor_combo_popup(bounds, window_height, 188., count, palette.theme(),
                    choices.map(|(mode, label)| {
                        let selected = current == Some(mode);
                        editor_menu_command(label, None, selected, true, palette.theme(), cx, move |view, _, cx| {
                            if !selected && let Some((_, clip)) = selected_clip_in_project(view) {
                                let style = clip.transition_style;
                                set_transition(view, style, mode, cx);
                            }
                        }).when(selected, |row| row.track_focus(&self.edit_pane_focus))
                    })).into_any_element()
            }
            EditorMenu::EffectAnimation { position, clip_id, index, parameter } => gpui::anchored()
                .position(position).snap_to_window()
                .child(effect_editor::animation_menu(self, clip_id, index, parameter, palette, cx)).into_any_element(),
            EditorMenu::Interpolation { position, clip_id, property, frame } => gpui::anchored()
                .position(position).snap_to_window()
                .child(interpolation_menu(self, clip_id, property, frame, palette, cx)).into_any_element(),
            EditorMenu::Edit => edit_menu_popup(self, window_width, window_height, palette, cx).into_any_element(),
            _ => editor_menu_popup(self, menu, window_width, window_height, voice_tools, palette, cx).into_any_element(),
        });

        let position_x = Property::PositionX.value(self);
        let scale_value = Property::Scale.value(self);
        let opacity_value = Property::Opacity.value(self);
        let selected = self.selected_clip;
        let selected_metrics = selected.and_then(|clip_id| {
            self.project
                .tracks
                .iter()
                .enumerate()
                .find_map(|(index, track)| {
                    track
                        .clips
                        .iter()
                        .find(|clip| clip.id == clip_id)
                        .map(|clip| (track.id, index, clip))
                })
        });
        let (selected_track_id, selected_layer_index) =
            selected_metrics.map_or((0, 0), |(track, index, _)| (track, index));
        let selected_item = selected_metrics.map(|(_, _, clip)| clip);
        let displayed_layer = selected_layer_index as u64;
        let displayed_length = if let Some(InspectorDragSession::Length { clip_id, current_duration, .. }) = self.inspector_drag
            && selected == Some(clip_id) {
            current_duration
        } else {
            selected_item.map_or(0, |clip| clip.duration_frames)
        };
        let pan_limit = preview_pan_limit(
            gpui::size(px(canvas_width), px(canvas_height)),
            gpui::size(px(preview_panel_width), px(preview_height)),
        );
        let pan = clamp_preview_pan(self.preview_pan, pan_limit);
        let can_pan = pan_limit != gpui::Point::default();
        let preview = div().absolute().w(px(canvas_width)).h(px(canvas_height))
            .left(px((preview_panel_width - canvas_width) / 2.) + pan.x)
            .top(px((preview_height - canvas_height) / 2.) + pan.y)
            .flex().items_center().justify_center().bg(rgb(0x000000))
            .child(preview_content)
            .children(preview_position::handle(self, [canvas_width, canvas_height], canvas_zoom, cx))
            .into_any_element();

        let mut panels = geometry.root(palette, cx);
        let preview_panel = geometry.panel(EditorPane::Preview, self, detached, cx);
        track_preview_texture(window, cx, preview_panel.as_ref().and(self.preview_image.as_ref()));
        if let Some(panel) = preview_panel {
            panels = panels.child(panel.child(
                        div()
                            .relative()
                            .id("preview-surface")
                            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                                view.preview_hovered = *hovered;
                                if view.control_points == workspace::ControlPointVisibility::Hover { cx.notify(); }
                            }))
                            .on_mouse_down(MouseButton::Right, cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                                view.toggle_menu(EditorMenu::PreviewContext { position: event.position }, window, cx);
                                cx.stop_propagation();
                            }))
                            .when(can_pan, |surface| surface
                                .on_mouse_down(MouseButton::Middle, cx.listener(move |view, event: &gpui::MouseDownEvent, _, _| {
                                    view.preview_pan = pan;
                                    view.preview_pan_drag = Some((event.position, pan_limit));
                                })))
                            .h(px(preview_height))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(if palette.is_dark {
                                rgb(0x202020)
                            } else {
                                palette.surface
                            })
                            .child(preview)
                            .child(preview_zoom_wheel(cx.weak_entity())),
                    )
                    .child(playback_bar(self, canvas_zoom, palette, cx)));
        }
        if let Some(panel) = geometry.panel(EditorPane::Timeline, self, detached, cx) {
            panels = panels.child(panel
                    .when(self.always_show_scene_tabs || !self.project.additional_scenes.is_empty()
                        || self.project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.scene_ref.is_some()),
                        |column| column.child(
                        div()
                            .h(px(28.)).flex_shrink_0()
                            .flex()
                            .items_center()
                            .bg(palette.raised)
                            .border_b_1()
                            .border_color(palette.border)
                            .child(div().id("scene-tab-strip").max_w(px((timeline_panel_width - 28.).max(0.))).min_w(px(0.)).h_full()
                                .flex().items_center().overflow_x_scroll()
                                .children(std::iter::once(self.project.title.as_str())
                                    .chain(self.project.additional_scenes.iter().map(|scene| scene.title.as_str()))
                                    .enumerate().map(|(index, title)| {
                                        let activate: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                                            switch_active_scene(view, index, cx);
                                            cx.notify();
                                        }));
                                        controls::tab_item(("timeline-tab", index), title.to_owned(),
                                            index == self.active_scene_index, palette.theme())
                                            .min_h(px(24.)).h(px(24.)).flex_shrink_0().text_size(px(11.))
                                            .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                                                if event.click_count() >= 2 {
                                                    field_editor::open(view, index, window, cx);
                                                } else {
                                                    switch_active_scene(view, index, cx);
                                                    cx.notify();
                                                }
                                            }))
                                            .on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                                                view.toggle_menu(EditorMenu::Scene { position: event.position, index }, window, cx);
                                                cx.stop_propagation();
                                            }))
                                            .on_key_down(button_key_handler(activate))
                                    })))
                            .child(icons::button(Icon::AddTab, "シーンを追加", "add-scene-tab", palette,
                                cx.listener(|view, _, _, cx| create_scene(view, cx))))
                    ))
                    .child(timeline_toolbar(self, palette, timeline_view_width, project_end_frame, cx))
                    .child(
                        div()
                            .relative().flex_1().min_h(px(0.)).overflow_hidden()
                            .flex()
                            .flex_col()
                            .bg(palette.surface)
                            .border_b_1()
                            .border_color(palette.border)
                            .child(
                                div()
                                    .h(px(27.)).flex_shrink_0()
                                    .flex()
                                    .bg(palette.raised)
                                    .child(
                                        div()
                                            .w(px(TIMELINE_WINDOW_X - 1.))
                                            .flex_shrink_0()
                                            .h_full()
                                            .border_r_1()
                                            .border_color(palette.border),
                                    )
                                    .child(ruler),
                            )
                            .child(
                                timeline_tracks
                                    .on_drag_move(cx.listener(|view, event: &gpui::DragMoveEvent<u64>, _, cx| {
                                        update_clip_drag(view, event.event.position, event.event.modifiers.shift);
                                        cx.notify();
                                    }))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                                        if this.clip_drag.is_none() {
                                            select_only(this, None);
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                        if f32::from(event.position.x) < timeline_window_x + inset {
                                            this.toggle_menu(EditorMenu::Track { position: event.position, track_id: None }, window, cx);
                                            return;
                                        }
                                        let scale = this.timeline_zoom;
                                        let frame = this.timeline_origin_frame.saturating_add(
                                            ((f32::from(event.position.x) - timeline_window_x) / scale).round() as u64);
                                        select_only(this, None);
                                        set_playhead(this, frame, cx);
                                        this.toggle_menu(EditorMenu::Timeline { position: event.position, track_id: None, cursor_split_frame: None }, window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .relative()
                                    .ml(px(TIMELINE_WINDOW_X))
                                    .h(px(17.))
                                    .flex_shrink_0()
                                    .bg(palette.theme().color_resource("ScrollBar.Static.Background").unwrap_or(palette.track))
                                    .child(
                                        div()
                                            .absolute()
                                            .left(px(timeline_thumb_left))
                                            .top(px(2.))
                                            .w(px(timeline_thumb_width))
                                            .h(px(13.))
                                            .id("timeline-scroll-thumb")
                                            .bg(palette.theme().color_resource("ScrollBar.Static.Thumb").unwrap_or(palette.raised))
                                            .hover(|s| s.bg(palette.theme().color_resource("ScrollBar.MouseOver.Thumb").unwrap_or(palette.hover)))
                                            .active(|s| s.bg(palette.theme().color_resource("ScrollBar.Pressed.Thumb").unwrap_or(palette.pressed))),
                                    )
                                    .cursor_col_resize()
                                    .id("timeline-horizontal-scrollbar")
                                    .on_drag(ScrollTimeline, |_, _, _, cx| cx.new(|_| DragPreview))
                                    .on_drag_move(scroll_timeline),
                            )
                            .child(timeline_wheel(cx.weak_entity(), timeline_view_width, project_end_frame)),
                    )
            );
        }
        if let Some(panel) = geometry.panel(EditorPane::Inspector, self, detached, cx) {
            panels = panels.child(panel
                    .when(selected_item.is_none(), |panel| panel.child(
                        div().flex_1().flex().items_center().justify_center().px(px(8.))
                            .text_size(px(12.)).text_color(palette.muted)
                            .child("アイテムが選択されていません"),
                    ))
                    .when_some(selected_item, |panel, clip| {
                        let linked_portrait = clip.single_dialogue && clip.portrait.is_some() && self.project.in_dialogue(clip);
                        if let Some(run) = clip_selection::portrait_run(&self.project, clip.id) {
                            let first = &run[0];
                            let last = &run[run.len() - 1];
                            let length = last.start_frame + last.duration_frames - first.start_frame;
                            return panel.child(div().id("portrait-properties").flex_1().min_h(px(0.))
                                .flex().flex_col().overflow_y_scroll()
                                .child(inspector_section(self, "立ち絵", palette, cx, |cx| {
                                    let folder = first.source.as_deref().and_then(|p| Path::new(p).parent())
                                        .and_then(Path::file_name).unwrap_or_default().to_string_lossy();
                                    let visible = !first.hidden && self.project.tracks.iter().any(|track| track.visible
                                        && track.clips.iter().any(|c| c.id == first.id));
                                    let base = portrait_timeline::linked_base(&self.project, run);
                                    div().flex().flex_col()
                                        .child(inspector_row().child(timeline_item_label(&self.project, first)))
                                        .child(inspector_row().child(format!("素材フォルダー：{folder}")))
                                        .child(inspector_row().child(format!("開始：{}　長さ：{} フレーム", first.start_frame, length)))
                                        .when_some(base.filter(|_| visible),
                                            |rows, (layer, id)| rows.child(file_button("連動中の立ち絵を選択", "select-active-portrait", palette,
                                                cx.listener(move |view, _, window, cx| {
                                                    select_only(view, Some(id));
                                                    view.reveal_layer(layer);
                                                    window.focus(&view.focus_handle);
                                                    cx.notify();
                                                }))))
                                        .when(regenerate::editor_pair(&self.project, clip).is_some(), |rows| rows
                                            .when(visible && base.is_none() && !first.manual_pose, |rows| rows
                                                .child(file_button("セリフをまたぐ立ち絵を作成", "create-continuous-portrait", palette,
                                                    cx.listener(|view, _, window, cx| create_portrait(view, false, window, cx))))
                                                .child(file_button("このセリフだけの立ち絵を作成", "create-line-portrait", palette,
                                                    cx.listener(|view, _, window, cx| create_portrait(view, true, window, cx)))))
                                            .child(file_button("セリフを編集…", "edit-linked-dialogue", palette,
                                                cx.listener(|view, _, window, cx| focus_item_text_edit(view, window, cx))))
                                            .child(file_button("このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                                cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))))
                                        .child(file_button("グループを解除して各コマを編集", "ungroup-portrait", palette,
                                            cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::Ungroup, window, cx))))
                                }))
                                .when(!clip.preview_locked, |panel| panel.child(inspector_section(self, "描画", palette, cx, |cx| {
                                    let mut rows = div().flex().flex_col();
                                    for (name, property, min, max, unit) in [
                                        ("X", Property::PositionX, -500., 500., "px"),
                                        ("Y", Property::PositionY, -500., 500., "px"),
                                        ("Z", Property::PositionZ, -500., 500., "px"),
                                        ("不透明度", Property::Opacity, 0., 100., "%"),
                                        ("拡大率", Property::Scale, 0., 100., "%"),
                                        ("回転角", Property::Rotation, -360., 360., "°"),
                                    ] {
                                        let value = property.value(self);
                                        rows = rows.child(transform_controls(self, clip.id, name, property, value, min, max, unit, palette, cx));
                                    }
                                    rows.child(NumberField::FadeIn.row(self, clip, palette, cx))
                                        .child(NumberField::FadeOut.row(self, clip, palette, cx))
                                        .child(blend_row(self, clip, palette, cx))
                                        .child(inspector_row().child(depth_order_cell(clip, palette, cx)))
                                        .child(inspector_row()
                                        .child(inspector_toggle_cell("clip-flip-horizontal", "左右反転", clip.flip_horizontal, 68.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_flip_horizontal(view, cx)))))
                                        .child(inspector_toggle_cell("clip-hidden", "非表示", clip.hidden, 64.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_hidden(view, cx))))))
                                    .child(inspector_row()
                                        .child(inspector_toggle_cell("clip-clipping", "クリッピング", clip.clipping, 68.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_clipping(view, cx)))))
                                        .child(inspector_toggle_cell("clip-front", "手前に表示", clip.always_on_top, 68.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_front(view, cx))))))
                                    .child(file_button("同じレイヤー・フォルダーの画像に位置と拡大率を反映", "layer-image-placement", palette,
                                        cx.listener(|view, _, _, cx| apply_appearance(view, false, cx))))
                                }))
                                .child(inspector_section(self, "映像エフェクト", palette, cx,
                                    |cx| effect_editor::property(self, clip, false, palette, cx))))
                                .when(clip.preview_locked, |panel| panel.child(file_button(
                                    "プレビュー操作のロックを解除", "unlock-portrait", palette,
                                    cx.listener(|view, _, _, cx| set_preview_lock(view, true, Some(false), cx))))));
                        }
                        let general = inspector_section(self, "全般", palette, cx, |cx| {
                            div().flex().flex_col()
                                .child(inspector_frame_row(self, clip, right_panel_width, inspector.x, palette, cx))
                                .child(inspector_layer_row(self, displayed_layer, right_panel_width, inspector.x, palette, cx))
                                .child(inspector_length_row(self, displayed_length, selected_track_id, selected,
                                    right_panel_width, inspector.x, palette, cx))
                                .when(self.packages.enabled("dialogue"), |rows| rows.child(anchors::row(clip, palette, cx)))
                                .child(item_color_property(self, clip, palette, cx))
                                .child(item_text_property(self, ItemText::Remark, palette, cx))
                                        .child(inspector_row()
                                            .child(inspector_toggle_cell("preview-item-lock", "ロック", clip.preview_locked, 64.,
                                        palette, Rc::new(cx.listener(|view, _, _, cx| toggle_preview_lock(view, false, cx)))))
                                    .child(inspector_toggle_cell("clip-hidden", "非表示", clip.hidden, 64.,
                                        palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_hidden(view, cx))))))
                                .when(clip.has_waveform_source(), |group| group.child(inspector_clip_toggle(
                                    "clip-waveform", "波形を表示", clip.waveform_enabled, palette,
                                    Rc::new(cx.listener(|view, _, _, cx| toggle_clip_waveform(view, cx))),
                                )))
                        });
                        panel.child(div().id("inspector-properties").flex_1().min_h(px(0.))
                            .flex().flex_col().overflow_y_scroll().pb(px(8.))
                            .child(general)
                            .when(matches!(clip.kind, ClipKind::Image) && clip.source.is_some()
                                && !regenerate::generated_pose(clip), |items| {
                                items.child(inspector_section(self, "立ち絵", palette, cx, |cx| {
                                    let portrait = clip.portrait.as_ref();
                                    if linked_portrait {
                                        return div().flex().flex_col()
                                            .child(inspector_row().child(format!("{}（セリフに連動）", clip.name)))
                                            .when(regenerate::editor_pair(&self.project, clip).is_some(), |rows| rows
                                                .child(file_button("セリフを編集…", "edit-linked-dialogue", palette,
                                                    cx.listener(|view, _, window, cx| focus_item_text_edit(view, window, cx))))
                                                .child(file_button("このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                                    cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))));
                                    }
                                    div().flex().flex_col()
                                        .child(inspector_row()
                                            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("キャラクター"))
                                            .child(div().w(px(12.)))
                                            .child(editor_combo_trigger("portrait-character-select",
                                                portrait.map_or("指定なし（画像）", |p| p.character.as_str()).to_owned(),
                                                palette.theme(), matches!(self.open_menu, Some(EditorMenu::PortraitCharacter(_))),
                                                EditorMenu::PortraitCharacter, cx).flex_1().min_w_0().h(px(22.)).text_size(px(11.))))
                                        .when_some(portrait, |rows, _| rows.child(inspector_row().child(inspector_toggle_cell(
                                            "portrait-expression", "表情アイテムとして使用", clip.is_expression(), 144.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| {
                                                let Some(mut p) = selected_clip_in_project(view).and_then(|(_, c)| c.portrait.clone()) else { return };
                                                p.role = match p.role {
                                                    document::PortraitRole::Base => document::PortraitRole::Expression,
                                                    document::PortraitRole::Expression => document::PortraitRole::Base,
                                                };
                                                p.hide_when_no_speech = false;
                                                set_portrait(view, Some(p), cx);
                                            })),
                                        ))))
                                        .when(portrait.is_some() && !clip.is_expression() && !clip.preview_locked && !clip.manual_pose, |rows| {
                                            rows.when(clip.position_y_keyframes.is_empty(), |rows| rows.child(file_button("発話バウンスを追加", "speech-bounce", palette,
                                                cx.listener(|view, _, _, cx| script_list::bounce(view, cx)))))
                                                .when(clip.scale_keyframes.is_empty(), |rows| rows.child(file_button("呼吸モーションを追加", "idle-breath", palette,
                                                    cx.listener(|view, _, _, cx| add_acting(view, portrait_timeline::breathing, cx)))))
                                                .when(clip.position_x_keyframes.is_empty(), |rows| rows.child(file_button("話者へ身を寄せる", "listener-gaze", palette,
                                                    cx.listener(|view, _, _, cx| add_acting(view, portrait_timeline::gaze, cx)))))
                                        })
                                        .when_some(portrait.filter(|_| !clip.is_expression()), |rows, p| rows.child(inspector_row().child(inspector_toggle_cell(
                                            "portrait-speaking-only", "話している時のみ表示", p.hide_when_no_speech, 144.,
                                            palette, Rc::new(cx.listener(|view, _, _, cx| {
                                                let Some(mut p) = selected_clip_in_project(view).and_then(|(_, c)| c.portrait.clone()) else { return };
                                                p.hide_when_no_speech = !p.hide_when_no_speech;
                                                set_portrait(view, Some(p), cx);
                                            })),
                                        ))))
                                }))
                            })
                            .when_some(clip.layer_item.as_ref(), |items, item| {
                                items.child(layer_settings(self, clip, item, palette, cx))
                            })
                            .when(clip.transition.is_some(), |items| {
                                items.child(transition_settings(self, clip, palette, cx))
                                    .child(effect_editor::transition_property(self, clip, palette, cx))
                            })
                            .when(clip.transition.is_none() && !matches!(clip.kind, ClipKind::Audio) && !clip.is_expression(), |items| {
                                items.child(inspector_section(self, "描画", palette, cx, |cx| {
                                    let clip_id = clip.id;
                                    let mut rows = div().flex().flex_col();
                                    if clip.animation_frames().next().is_some() {
                                        rows = rows.child(inspector_row().gap(px(6.))
                                            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("キー移動"))
                                            .child(key_navigation(clip, clip.animation_frames(),
                                                self.project.current_frame, "clip", palette, cx)));
                                    }
                                    for (label, property, value, min, max, unit) in [
                                        ("X", Property::PositionX, position_x, -500., 500., "px"),
                                        ("Y", Property::PositionY, Property::PositionY.value(self), -500., 500., "px"),
                                        ("Z", Property::PositionZ, Property::PositionZ.value(self), -500., 500., "px"),
                                        ("不透明度", Property::Opacity, opacity_value, 0., 100., "%"),
                                        ("拡大率", Property::Scale, scale_value, 0., 100., "%"),
                                        ("回転角", Property::Rotation, Property::Rotation.value(self), -360., 360., "°"),
                                    ] {
                                        let model = property.model_property();
                                        rows = rows.child(property_row(self, clip_id, label, property, value, min, max, unit,
                                            palette, clip.keyframes(model), cx));
                                    }
                                    if clip.supports_stroke() {
                                        let property = Property::StrokeThickness;
                                        rows = rows.child(property_row(self, clip_id, "輪郭線の太さ", property,
                                            property.value(self), 0., 100., "px", palette, &clip.stroke_keyframes, cx));
                                    }
                                    if clip.supports_line() {
                                        for (label, property, min, max, unit, keys) in [
                                            ("線の長さ", Property::LineLengthRate, 0., 100., "%", &clip.line_length_rate_keyframes),
                                            ("オフセット", Property::LineDashOffset, -100., 100., "%", &clip.line_dash_offset_keyframes),
                                            ("線の太さ", Property::LineThickness, 0., 100., "px", &clip.line_thickness_keyframes),
                                        ] {
                                            rows = rows.child(property_row(self, clip_id, label, property,
                                                property.value(self), min, max, unit, palette, keys, cx));
                                        }
                                    }
                                    if clip.supports_dimensions() {
                                        for (name, property) in [
                                            ("幅", Property::ShapeWidth),
                                            ("高さ", Property::ShapeHeight),
                                        ] {
                                            let keys = clip.keyframes(property.model_property());
                                            rows = rows.child(property_row(self, clip_id, name, property,
                                                property.value(self), 0., 500., "px", palette, keys, cx));
                                        }
                                    }
                                    if clip.supports_round() {
                                        let property = Property::ShapeRound;
                                        rows = rows.child(property_row(self, clip_id, "角丸半径", property,
                                            property.value(self), 0., 50., "px", palette, &clip.round_keyframes, cx));
                                    }
                                    if clip.supports_dent() {
                                        let property = Property::Dent;
                                        let maximum = *clip.property_range(TransformProperty::Dent).end();
                                        rows = rows.child(property_row(self, clip_id, "へこみ", property,
                                            property.value(self), 0., maximum, "%", palette, &clip.dent_keyframes, cx));
                                    }
                                    if clip.supports_superformula() {
                                        for (name, property) in [("頂点数", Property::SuperformulaM), ("丸み", Property::SuperformulaN)] {
                                            rows = rows.child(property_row(self, clip_id, name, property,
                                                property.value(self), 0., 5., "", palette,
                                                clip.keyframes(property.model_property()), cx));
                                        }
                                    }
                                    if clip.supports_fan() {
                                        for (name, property, min, max, unit) in [
                                            ("中心角", Property::CenterAngle, 0., 360., "°"),
                                            ("中心角基準", Property::CenterAngleBase, -100., 100., "%"),
                                        ] {
                                            rows = rows.child(property_row(self, clip_id, name, property,
                                                property.value(self), min, max, unit, palette,
                                                clip.keyframes(property.model_property()), cx));
                                        }
                                    }
                                    rows.child(NumberField::FadeIn.row(self, clip, palette, cx))
                                        .child(NumberField::FadeOut.row(self, clip, palette, cx))
                                        .child(blend_row(self, clip, palette, cx))
                                        .child(inspector_row()
                                            .child(inspector_toggle_cell("clip-flip-horizontal", "左右反転", clip.flip_horizontal, 68.,
                                                palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_flip_horizontal(view, cx)))))
                                            .child(inspector_toggle_cell("clip-clipping", "クリッピング", clip.clipping, 68.,
                                                palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_clipping(view, cx))))))
                                        .child(inspector_row()
                                            .child(depth_order_cell(clip, palette, cx))
                                            .child(inspector_toggle_cell("clip-front", "手前に表示", clip.always_on_top, 68.,
                                                palette, Rc::new(cx.listener(|view, _, _, cx| toggle_clip_front(view, cx))))))
                                }))
                            })
                            .when(clip.transition.is_none() && matches!(clip.kind, ClipKind::Audio | ClipKind::Video), |items| {
                                items.child(inspector_section(self, "音声", palette, cx, |cx| {
                                    let volume = Property::Volume;
                                    let pan = Property::Pan;
                                    let frames = clip.keyframes(TransformProperty::Volume).iter()
                                        .chain(clip.keyframes(TransformProperty::Pan))
                                        .map(|key| key.frame);
                                    let mut rows = div().flex().flex_col();
                                    if frames.clone().next().is_some() {
                                        rows = rows.child(inspector_row().gap(px(6.))
                                            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("キー移動"))
                                            .child(key_navigation(clip, frames, self.project.current_frame, "audio-clip", palette, cx)));
                                    }
                                    rows.child(property_row(self, clip.id, "音量", volume, volume.value(self),
                                        0., 10000., "%", palette, clip.keyframes(TransformProperty::Volume), cx))
                                        .child(property_row(self, clip.id, "左右バランス", pan, pan.value(self),
                                            -100., 100., "", palette, clip.keyframes(TransformProperty::Pan), cx))
                                        .when(matches!(clip.kind, ClipKind::Audio), |rows| rows
                                            .child(NumberField::FadeIn.row(self, clip, palette, cx))
                                            .child(NumberField::FadeOut.row(self, clip, palette, cx)))
                                }))
                            })
                            .when(clip.supports_echo(), |items| {
                                items.child(inspector_section(self, "エコー", palette, cx, |cx| {
                                    div().flex().flex_col()
                                        .child(inspector_row()
                                            .child(inspector_toggle_cell("clip-echo-enabled", "有効",
                                                clip.echo.enabled, 64., palette,
                                                Rc::new(cx.listener(|view, _, _, cx| toggle_clip_echo(view, cx))))))
                                        .child(NumberField::EchoInterval.row(self, clip, palette, cx))
                                        .child(NumberField::EchoAttenuation.row(self, clip, palette, cx))
                                }))
                            })
                            .when(clip.transition.is_none() && clip.layer_item.is_none() && !matches!(clip.kind, ClipKind::Text), |items| {
                                let title = match clip.kind {
                                    ClipKind::Image if clip.shape.is_some() => "図形",
                                    ClipKind::Image => "画像",
                                    ClipKind::Video if clip.scene_ref.is_some() => "シーン",
                                    ClipKind::Video => "動画",
                                    ClipKind::Audio => "音声ファイル",
                                    ClipKind::Text => unreachable!(),
                                };
                                items.child(inspector_section(self, title, palette, cx, |cx| div().flex().flex_col()
                                    .when_some(clip.scene_ref, |rows, index| rows.child(inspector_referenced_scene(&self.project, index, palette, cx)))
                                    .when(clip.voice.is_some() && clip.group_id.is_none(), |rows| rows.child(file_button(
                                        "同じ範囲の字幕・立ち絵とまとめる", "link-dialogue", palette,
                                        cx.listener(|view, _, _, cx| link_selected_dialogue(view, cx)))))
                                    .when((clip.voice.is_some() || regenerate::generated_pose(clip))
                                        && regenerate::editor_pair(&self.project, clip).is_some(), |rows| rows
                                        .when(clip.voice.is_some(), |rows| rows.child(item_text_property(self, ItemText::Caption, palette, cx)))
                                        .child(file_button("セリフを編集…", "edit-linked-dialogue", palette,
                                            cx.listener(|view, _, window, cx| focus_item_text_edit(view, window, cx)))))
                                    .when(clip.voice.is_some(), |rows| {
                                        let Some((_, caption)) = regenerate::editor_pair(&self.project, clip) else { return rows };
                                        let (id, visible) = (caption.id, !caption.hidden);
                                        let rows = rows.child(file_button("字幕と辞書から音声を再生成", "regenerate-from-caption", palette,
                                            cx.listener(|view, _, window, cx| {
                                                begin_item_text_edit(view, ItemText::Caption, window, cx);
                                                if reset_dialogue_reading(view, window, cx) {
                                                    dialogue::regenerate_caption(view, window, cx);
                                                }
                                            })))
                                            .child(inspector_row().child(inspector_toggle_cell(
                                            "voice-caption-visible", "字幕を表示", visible, INSPECTOR_LABEL_WIDTH, palette,
                                            Rc::new(cx.listener(move |view, _, _, cx| set_item_hidden(view, id, visible, false, cx))))))
                                            .when(visible, |rows| rows.child(file_button("字幕をテキストに分離", "separate-voice-caption", palette,
                                                cx.listener(|view, _, window, cx| dialogue::separate(view, window, cx)))));
                                        if !self.compact_dialogue && !self.auto_portrait { return rows; }
                                        let pose = self.project.tracks.iter().flat_map(|track| &track.clips)
                                            .find(|p| p.group_id == clip.group_id && regenerate::generated_pose(p));
                                        rows.children([("字幕を選択", self.compact_dialogue.then_some(caption)), ("口パクを選択", pose)].into_iter()
                                            .filter_map(|(label, target)| {
                                                let id = target?.id;
                                                Some(file_button(label, label, palette, cx.listener(move |view, _, window, cx| {
                                                    select_only(view, Some(id));
                                                    view.reveal_selected_layer();
                                                    window.focus(&view.focus_handle);
                                                    cx.notify();
                                                })))
                                            }))
                                    })
                                    .when(clip.voice.is_some(), |rows| {
                                        let id = clip.id;
                                        let path = clip.voice_face.as_ref().and_then(|f| f.source.as_deref());
                                        let label = path.and_then(|p| Path::new(p).file_name()).map_or_else(|| "標準".into(), |s| s.to_string_lossy().into_owned());
                                        rows.child(inspector_row().gap(px(4.))
                                            .child("表情")
                                            .child(controls::text_box(label, palette.theme()).flex_1().min_w_0().overflow_hidden())
                                            .when(!clip.preview_locked, |row| row
                                                .child(file_button("参照…", "voice-face-source", palette, cx.listener(move |view, _, window, cx| dialogue::choose_face(view, id, window, cx))))
                                                .when(path.is_some(), |row| row.child(file_button("解除", "voice-clear-face", palette,
                                                    cx.listener(move |view, _, window, cx| dialogue::set_face(view, id, None, window, cx)))))))
                                            .when(!clip.preview_locked, |rows| rows.child(file_button(
                                                format!("表情エフェクト（{}）…", clip.voice_face.as_ref().map_or(0, |f| f.effects.len())),
                                                "voice-face-effects", palette, cx.listener(|view, _, window, cx|
                                                    effect_editor::open(view, effect_editor::Target::VoiceFace, window, cx)))))
                                            .child(file_button("表情アイテムを作成", "voice-create-face", palette,
                                                cx.listener(|view, _, window, cx| dialogue::create_faces(view, window, cx))))
                                            .child(file_button("キャラクターの既定値に反映…", "voice-to-character", palette,
                                                cx.listener(|view, _, window, cx| character_editor::from_voice(view, window, cx))))
                                            .when_some(clip.voice.as_ref().and_then(|line| self.project.voice_characters.get(&line.character))
                                                .and_then(|profile| profile.defaults()).filter(|_| !clip.preview_locked), |rows, defaults| {
                                                rows.children(dialogue::RESTORE.into_iter().filter(|(_, part)| defaults.has(*part))
                                                    .map(|(label, part)| file_button(label, label, palette, cx.listener(move |view, _, window, cx|
                                                        dialogue::restore(view, part, window, cx)))))
                                            })
                                    })
                                    .when(clip.shape.is_none() && clip.scene_ref.is_none() && !linked_portrait,
                                        |rows| rows.child(inspector_source(self, clip, palette, cx)))
                                    .when(matches!(clip.kind, ClipKind::Image) && clip.source.is_some() && !clip.is_expression()
                                        && !linked_portrait, |rows| rows
                                        .when(self.project.in_dialogue(clip), |rows| rows
                                            .child(file_button("このセリフの立ち絵に位置と拡大率を反映", "dialogue-image-placement", palette,
                                                cx.listener(|view, _, _, cx| apply_appearance(view, true, cx))))
                                            .when(regenerate::portrait_voice_id(&self.project, clip).is_some(), |rows| rows.child(file_button(
                                                "このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                                cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx))))))
                                        .child(file_button("同じレイヤー・フォルダーの画像に位置と拡大率を反映", "layer-image-placement", palette,
                                            cx.listener(|view, _, _, cx| apply_appearance(view, false, cx)))))
                                    .when(matches!(clip.kind, ClipKind::Audio) && regenerate::portrait_voice_id(&self.project, clip).is_some(), |rows| rows
                                        .child(file_button("このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                            cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))))
                                    .child(shape_editor::property(self, palette, cx))
                                    .child(playback_editor::property(self, palette, cx))))
                            })
                            .when(clip.transition.is_none() && matches!(clip.kind, ClipKind::Text), |items| {
                                if let Some(timer) = clip.timer {
                                    return items.child(inspector_section(self, "タイマー", palette, cx, |cx| {
                                        let frame = self.project.current_frame.saturating_sub(clip.start_frame).min(clip.duration_frames - 1);
                                        let fps = self.project.frame_rate_num as f64 / self.project.frame_rate_den as f64;
                                        div().flex().flex_col()
                                            .child(inspector_row()
                                                .child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("表示形式"))
                                                .child(div().w(px(12.)))
                                                .child(editor_combo_trigger("timer-format", timer.format.label(), palette.theme(),
                                                    matches!(self.open_menu, Some(EditorMenu::TimerFormat(_))), EditorMenu::TimerFormat, cx)
                                                    .flex_1().min_w_0().h(px(22.)).text_size(px(11.))))
                                            .child(inspector_row().child(inspector_toggle_cell("timer-direction", "カウントダウン",
                                                timer.count_down, INSPECTOR_LABEL_WIDTH, palette, Rc::new(cx.listener(|view, _, _, cx| {
                                                    edit_timer(view, cx, |timer| timer.count_down = !timer.count_down);
                                                })))))
                                            .child(NumberField::TimerOffset.row(self, clip, palette, cx))
                                            .child(NumberField::TimerRate.row(self, clip, palette, cx))
                                            .child(inspector_row().justify_center().child(timer.text(frame, clip.duration_frames, fps)))
                                            .child(caption_style::property(self, palette, cx))
                                    }));
                                }
                                items.child(inspector_section(self, "テキスト", palette, cx, |cx| div().flex().flex_col()
                                    .child(item_text_property(self, ItemText::Caption, palette, cx))
                                    .child(caption_style::property(self, palette, cx))
                                    .when(!clip.preview_locked && regenerate::editor_pair(&self.project, clip).is_some(),
                                        |rows| rows.child(script_list::anchor_row(clip, palette, cx)))
                                    .when(regenerate::portrait_voice_id(&self.project, clip).is_some(), |rows| rows.child(file_button(
                                        "このセリフの立ち絵フォルダーを変更…", "change-dialogue-portrait", palette,
                                        cx.listener(|view, _, window, cx| change_dialogue_portrait(view, window, cx)))))
                                    .when(self.project.in_dialogue(clip), |rows| rows.child(file_button(
                                        "同じ話者の字幕に書式を反映", "speaker-text-style", palette,
                                        cx.listener(|view, _, _, cx| apply_appearance(view, true, cx)))))
                                    .child(file_button("同じレイヤーの字幕に書式を反映", "layer-text-style", palette,
                                        cx.listener(|view, _, _, cx| apply_appearance(view, false, cx))))))
                            })
                            .when(clip.transition.is_none() && !matches!(clip.kind, ClipKind::Audio), |items| {
                                items.child(inspector_section(self, "映像エフェクト", palette, cx,
                                    |cx| effect_editor::property(self, clip, false, palette, cx)))
                            })
                            .when(clip.plugin_effect.is_some() || (matches!(clip.kind, ClipKind::Image | ClipKind::Video)
                                && clip.source.is_some() && clip.scene_ref.is_none() && clip.shape.is_none()
                                && clip.portrait.is_none() && clip.playback.percent == 100.
                                && !clip.playback.looped && !speed::animated(clip)), |items| {
                                items.child(inspector_section(self, "プラグイン映像エフェクト", palette, cx,
                                    |cx| plugins::live::inspector(self, palette, cx)))
                            })
                            .when(clip.transition.is_none() && clip.supports_audio_effects(), |items| {
                                items.child(inspector_section(self, "音声エフェクト", palette, cx,
                                    |cx| effect_editor::property(self, clip, true, palette, cx)))
                            }))
                    })
            );
        }
        if let Some(panel) = geometry.panel(EditorPane::Media, self, detached, cx) {
            panels = panels.child(panel.child(media_bin::dialog(self, palette, cx)));
        }
        if let Some(panel) = geometry.panel(EditorPane::Dialogue, self, detached, cx) {
            panels = panels.child(panel.child(dialogue::editor_dialogue_bar(self, palette, cx)));
            if self.dialogue_menu_open {
                panels = panels.child(dialogue::speaker_menu(self, window_height, palette, cx));
            }
        }
        panels.when_some(popup, |this, popup| {
                let dismiss = |this: &mut Self, _: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                    this.open_menu = None;
                    window.focus(&this.focus_handle);
                    cx.stop_propagation();
                    cx.notify();
                };
                this.child(div().id("editor-menu-overlay").absolute().inset_0()
                    .track_focus(&self.menu_focus).tab_index(-1).tab_stop(false).tab_group()
                    .child(div().id("dismiss-editor-menu").absolute().inset_0().occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(dismiss))
                        .on_mouse_down(MouseButton::Right, cx.listener(dismiss)))
                    .child(popup))
            }).into_any_element()
    }
}

fn editor_menu_popup(
    view: &Gallery,
    menu: EditorMenu,
    window_width: f32,
    window_height: f32,
    voice_tools: impl FnOnce(&Context<Gallery>) -> gpui::Div,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let theme = palette.theme();
    let width = 298.;
    let popup = controls::menu_popup(theme).id("editor-command-popup")
        .absolute().top_0().left(px(menu.left().min((window_width - width).max(2.))))
        .w(px(width)).max_h(px((window_height - 66.).max(24.))).overflow_y_scroll();
    match menu {
        EditorMenu::File | EditorMenu::Edit | EditorMenu::Timeline { .. } | EditorMenu::Track { .. }
        | EditorMenu::PreviewContext { .. } | EditorMenu::PropertyContext { .. }
        | EditorMenu::Scene { .. } | EditorMenu::SceneSource { .. } | EditorMenu::SceneUses(_) | EditorMenu::RecentMedia(_) | EditorMenu::PreviewZoom(_)
        | EditorMenu::PreviewSpeed(_) | EditorMenu::ControlPoints(_) | EditorMenu::FrameImage(_) | EditorMenu::Waveform(_)
        | EditorMenu::Blend(_) | EditorMenu::PortraitCharacter(_) | EditorMenu::TransitionType(_) | EditorMenu::TransitionEasing(_) | EditorMenu::TimerFormat(_)
        | EditorMenu::AddEffect { .. } | EditorMenu::EffectAnimation { .. }
        | EditorMenu::Interpolation { .. } => unreachable!("handled in the editor"),
        EditorMenu::Layout => popup.child(controls::menu_group_label("テーマ", theme))
            .child(editor_menu_command("システムに合わせる", None, view.follow_system_theme, true, theme, cx, toggle_system_theme))
            .children(ThemeKind::ALL.into_iter().map(|item| {
                let checked = !view.follow_system_theme && theme == item;
                editor_menu_command(item.name(), None, checked, true, theme, cx, move |view, _, cx| set_theme(view, item, cx)).when(theme == item, |row| row.track_focus(&view.edit_pane_focus))
            }))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("ツールのタイトルを表示", None, view.tool_titles_visible, true, theme, cx,
                |view, _, _| {
                    view.tool_titles_visible = !view.tool_titles_visible;
                    save_workspace(view);
                }))
            .child(editor_menu_command("ステータスバーを表示", None, !view.status_bar_hidden, true, theme, cx,
                |view, _, cx| {
                    view.status_bar_hidden = !view.status_bar_hidden;
                    save_workspace(view);
                    cx.notify();
                }))
            .child(editor_menu_command("シーンタブを常に表示", None, view.always_show_scene_tabs, true, theme, cx,
                |view, _, _| {
                    view.always_show_scene_tabs = !view.always_show_scene_tabs;
                    save_workspace(view);
                }))
            .child(editor_menu_command("セリフを1行にまとめて表示", None, view.compact_dialogue, true, theme, cx,
                toggle_compact_dialogue))
            .child(editor_menu_command("アイテムパネルを左に配置", None,
                view.dock.inspector_side() == Some(workspace::InspectorDock::Left), true, theme, cx,
                |view, _, cx| set_inspector_dock(view, workspace::InspectorDock::Left, cx)))
            .child(editor_menu_command("アイテムパネルを右に配置", None,
                view.dock.inspector_side() == Some(workspace::InspectorDock::Right), true, theme, cx,
                |view, _, cx| set_inspector_dock(view, workspace::InspectorDock::Right, cx)))
            .child(controls::menu_separator(theme))
            .when(view.packages.enabled("workspace"), |menu| menu.child(dock::profiles(view, palette, cx)))
            .child(editor_menu_command("レイアウトを保存…", None, false, true, theme, cx, save_layout_preset))
            .child(editor_menu_command("レイアウトを開く…", None, false, true, theme, cx, open_layout_preset))
            .child(editor_menu_command("レイアウトを初期化", None, false, true, theme, cx, reset_layout)),
        EditorMenu::Tools => popup
            .children(dock::PANES.map(|pane| {
                editor_menu_command(pane.title(), None, pane.visible(view), true, theme, cx,
                    move |view, _, cx| pane.set_visible(view, !pane.visible(view), cx))
                    .when(matches!(pane, EditorPane::Preview), |row| row.track_focus(&view.edit_pane_focus))
            }))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("プロキシを使ってプレビュー", None, preview_queue::proxy_enabled(view), true, theme, cx, preview_queue::toggle_proxy))
            .child(editor_menu_command("グラフエディター…", None, false, view.packages.enabled("motion"), theme, cx, curves::open))
            .child(editor_menu_command("3Dカメラ…", None, false, view.packages.enabled("camera"), theme, cx, camera::open))
            .child(editor_menu_command("モーショントラッキング…", None, false, view.packages.enabled("acting"), theme, cx, tracking::open))
            .child(editor_menu_command("音声ミキサー…", None, false, view.packages.enabled("audio"), theme, cx, mixer::open))
            .child(editor_menu_command("文字起こし（Whisper）…", None, false, view.packages.enabled("transcription"), theme, cx, transcribe::open))
            .child(editor_menu_command("書き出しキュー…", None, false, view.packages.enabled("publish"), theme, cx, render_queue::open))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("制作ツール・外部連携…", None, false, true, theme, cx, production_tools::open))
            .child(editor_menu_command("Spine 立ち絵…", None, false, view.packages.enabled("portrait"), theme, cx, spine::open))
            .child(editor_menu_command("OBS ホットキー…", None, false, view.packages.enabled("recording"), theme, cx, obs_keys::open))
            .child(editor_menu_command("台本のクラウド同期…", None, false, view.packages.enabled("dialogue"), theme, cx, cloud_sync::open))
            .child(editor_menu_command("プラグイン管理…", None, false, !view.plugin_busy, theme, cx, plugin_editor::open))
            .children(view.plugin_menu.iter().enumerate().filter(|(_, p)| p.enabled).flat_map(|(index, plugin)| {
                plugin.manifest.commands.iter().enumerate()
                    .filter(move |(_, command)| !(plugin.manifest.voice && command.id == "voice"))
                    .map(move |(i, command)| (index, i, format!("{} / {}…", plugin.manifest.plugin.name, command.name)))
            }).enumerate().map(|(id, (index, i, label))| {
                editor_menu_command_element(("plugin-command", id), label, None, false, !view.plugin_busy, theme, cx,
                    move |view, window, cx| {
                        view.plugin_effect_index = None;
                        let plugin = &view.plugin_menu[index];
                        plugin_editor::configure(view, plugin.clone(), plugin.manifest.commands[i].clone(), window, cx);
                    })
            }))
            .child(controls::menu_separator(theme))
            .child(controls::menu_group_label("音声合成", theme))
            .child(editor_menu_command("キャラクター設定…", None, false, true, theme, cx, character_editor::open)
                .menu_icon(Icon::AddPortrait, theme, true))
            .child(editor_menu_command("読み上げ辞書…", None, false, view.packages.enabled("speech"), theme, cx, character_editor::open_pronunciation)
                .menu_icon(Icon::AddVoice, theme, true))
            .child(voice_tools(cx))
            .child(controls::menu_separator(theme))
            .child(controls::menu_group_label("台本・セリフ", theme))
            .child(editor_menu_command("セリフ・字幕一覧…", None, false, view.packages.enabled("dialogue"), theme, cx, script_list::open))
            .child(editor_menu_command("台本を作成…", None, false, true, theme, cx, |view, window, cx| {
                scenario_editor::open(view, Vec::new(), window, cx);
            }))
            .child(editor_menu_command("台本を開く…", None, false, true, theme, cx, dialogue::open_scenario_draft)
                .menu_icon(Icon::OpenFile, theme, true))
            .child(editor_menu_command("セリフ入力へ移動", None, false, true, theme, cx, |view, window, cx| {
                focus_dialogue(view, window, cx);
            }))
            .child(controls::menu_separator(theme))
            .child(controls::menu_group_label("素材・書き出し", theme))
            .child(editor_menu_command("欠落素材を再リンク…", None, false, view.packages.enabled("library"), theme, cx, relink_editor::open))
            .child(editor_menu_command("口パク立ち絵を作成…", None, false, view.packages.enabled("portrait") && can_create_mouth(view), theme, cx, mouth_editor::open))
            .child(editor_menu_command("書き出し…", None, false, true, theme, cx, export_dialog::open)
                .menu_icon(Icon::Export, theme, true)),
        EditorMenu::Help => popup
            .child(editor_menu_command("セットアップの確認…", None, false, true, theme, cx, setup::open))
            .child(editor_menu_command("コマンド検索…", None, false, view.packages.enabled("workspace"), theme, cx, plugin_editor::search_commands))
            .child(editor_menu_command("基本操作…", None, false, true, theme, cx, |view, _, _| {
                view.help_page = Some(HelpPage::QuickStart);
            }).menu_icon(Icon::Help, theme, true).track_focus(&view.edit_pane_focus))
            .child(editor_menu_command("キーボードショートカット…", None, false, true, theme, cx, |view, _, _| {
                view.help_page = Some(HelpPage::Shortcuts);
            }).menu_icon(Icon::Keyboard, theme, true))
            .child(editor_menu_command("ショートカット設定を読み込む…", None, false, true, theme, cx, import_shortcuts))
            .child(editor_menu_command("既定のショートカットに戻す", None, false, true, theme, cx, reset_shortcuts))
            .child(controls::menu_separator(theme))
            .child(editor_menu_command("SVVM について…", None, false, true, theme, cx, |view, _, _| {
                view.help_page = Some(HelpPage::About);
            }).menu_icon(Icon::Info, theme, true)),
    }
}

fn edit_menu_popup(
    view: &Gallery, window_width: f32, window_height: f32,
    palette: Palette, cx: &mut Context<Gallery>,
) -> impl IntoElement {
    use EditorCommand::*;
    const WIDTH: f32 = 248.;
    const BRANCH_WIDTH: f32 = 354.;
    let theme = palette.theme();
    let left = EditorMenu::Edit.left().min((window_width - WIDTH).max(2.));
    let command = |(action, label, shortcut, enabled): (EditorCommand, &'static str, Option<&'static str>, bool)| {
        editor_command_menu_item(view, action, label, shortcut, enabled, theme, cx,
            move |view, window, cx| run_editor_command(view, action, window, cx))
    };
    let parent = controls::menu_popup(theme).id("edit-menu")
        .absolute().top_0().left(px(left)).w(px(WIDTH))
        .child(command((Undo, "元に戻す", Some("Ctrl+Z"), view.history.can_undo())))
        .child(command((Redo, "やり直す", Some("Ctrl+Shift+Z"), view.history.can_redo())))
        .child(controls::menu_separator(theme))
        .children(EditBranch::ROWS.map(|(branch, label)| {
            let open: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _: &gpui::ClickEvent, window, cx| {
                view.edit_branch = Some(branch);
                let focus = view.edit_pane_focus.clone();
                window.on_next_frame(move |window, _| window.focus(&focus));
                cx.notify();
            }));
            let keyboard = button_key_handler(open.clone());
            controls::menu_command(label, label, false, Some("▸"), true, theme)
                .menu_icon(match branch {
                    EditBranch::Preview => Icon::Play,
                    EditBranch::Items => Icon::Split,
                    EditBranch::Voice => Icon::AddVoice,
                    EditBranch::Timeline => Icon::Scene,
                }, theme, true)
                .track_focus(&view.edit_headers[branch as usize])
                .when(view.edit_branch == Some(branch), |row| row.bg(palette.hover))
                .on_mouse_move(cx.listener(move |view, _, window, cx| {
                    if view.edit_branch != Some(branch) {
                        view.edit_branch = Some(branch);
                        window.focus(&view.edit_headers[branch as usize]);
                        cx.notify();
                    }
                }))
                .on_click(button_click_handler(open.clone()))
                .on_key_down(move |event, window, cx| {
                    if event.keystroke.key == "right" {
                        window.prevent_default();
                        cx.stop_propagation();
                        open(&gpui::ClickEvent::default(), window, cx);
                    } else {
                        keyboard(event, window, cx);
                    }
                })
        }));
    div().absolute().inset_0().child(parent).when_some(view.edit_branch, |root, branch| {
        let top = 54. + branch as usize as f32 * 23.;
        let right = left + WIDTH - 1.;
        let branch_left = if right + BRANCH_WIDTH <= window_width { right } else { (left - BRANCH_WIDTH + 1.).max(0.) };
        let menu = controls::menu_popup(theme).id("edit-submenu")
            .absolute().top(px(top)).left(px(branch_left)).w(px(BRANCH_WIDTH))
            .max_h(px((window_height - top - 66.).max(24.))).overflow_y_scroll();
        root.child(match branch {
            EditBranch::Preview => menu
                .child(command((PlayPause, "再生 / 一時停止", Some("Space"), true)).track_focus(&view.edit_pane_focus))
                .child(editor_menu_command("別ウィンドウでプレビュー", None, false, true, theme, cx,
                    |view, _, cx| scene_preview::open(view, view.active_scene_index, cx)))
                .child(editor_menu_command("リピート再生", None, view.repeat_preview, true, theme, cx,
                    |view, window, cx| run_editor_command(view, ToggleRepeat, window, cx)))
                .child(editor_menu_command("プレビューで吸着", None, view.preview_snap, true, theme, cx,
                    |view, _, _| {
                        view.preview_snap = !view.preview_snap;
                        save_workspace(view);
                    }))
                .children([
                (StopPlayback, "停止して先頭に戻る", None, view.is_playing || view.project.current_frame != 0),
                (ReloadPlayer, "プレイヤーを再読み込み", Some("F5"), true),
                (SeekStart, "先頭に移動", Some("Home"), view.project.current_frame != 0),
                (SeekEnd, "末尾に移動", Some("End"), view.project.tracks.iter().any(|track| !track.clips.is_empty())),
                (SeekEditPoint { forward: false }, "前の編集点へ", Some("Ctrl+←"), view.project.current_frame != 0),
                (SeekEditPoint { forward: true }, "次の編集点へ", Some("Ctrl+→"), view.project.current_frame < export_range::scene_frames(&view.project)),
                (StepFrame { forward: false }, "前のフレームへ", Some("←"), view.project.current_frame != 0),
                (StepFrame { forward: true }, "次のフレームへ", Some("→"), true),
                (StepSecond { forward: false }, "1秒戻る", None, view.project.current_frame != 0),
                (StepSecond { forward: true }, "1秒進む", None, true),
            ].map(command)).child(controls::menu_separator(theme)).children([
                (PreviewSpeed { step: -1 }, "プレビューを遅くする", None, view.preview_speed > playback_clock::PREVIEW_SPEEDS[0].0),
                (PreviewSpeed { step: 1 }, "プレビューを速くする", None, view.preview_speed < playback_clock::PREVIEW_SPEEDS.last().unwrap().0),
                (PreviewSpeed { step: 0 }, "プレビューを等速に戻す", None, view.preview_speed != 100),
            ].map(command)).child(controls::menu_separator(theme)).children([
                (PreviewZoom { factor: Some(1.25) }, "プレビューを拡大", None, view.preview_zoom.is_none_or(|scale| scale < MAX_PREVIEW_ZOOM)),
                (PreviewZoom { factor: Some(0.8) }, "プレビューを縮小", None, view.preview_zoom.is_none_or(|scale| scale > 0.01)),
                (PreviewZoom { factor: None }, "プレビューをフィット", None, view.preview_zoom.is_some()),
            ].map(command)),
            EditBranch::Items => {
                let actions = item_commands(view);
                let first = actions.iter().position(|entry| entry.3);
                menu.children(actions.into_iter().enumerate().map(|(index, action)| {
                    command(action).when(first == Some(index), |row| row.track_focus(&view.edit_pane_focus))
                })).child(controls::menu_separator(theme))
                .child(editor_menu_command("アイテムのテキストを編集…", Some("Ctrl+Tab"), false,
                    !view.inspector_visible || caption_edit_label(view).is_some(),
                    theme, cx, focus_item_text_edit))
                .child(editor_menu_command("検索…", Some("Ctrl+F"), false, true, theme, cx,
                    |view, window, cx| search_editor::open(view, false, window, cx))
                    .menu_icon(Icon::Zoom, theme, true)
                    .when(first.is_none(), |row| row.track_focus(&view.edit_pane_focus)))
                .child(editor_menu_command("置換…", Some("Ctrl+H"), false, true, theme, cx,
                    |view, window, cx| search_editor::open(view, true, window, cx)))
            }
            EditBranch::Voice => menu
                .child(editor_menu_command("セリフ入力へ移動", None, false, true, theme, cx, |view, window, cx| {
                    focus_dialogue(view, window, cx);
                }).track_focus(&view.edit_pane_focus))
                .child(editor_menu_command("キャラクター設定…", None, false, true, theme, cx, character_editor::open)
                    .menu_icon(Icon::AddPortrait, theme, true))
                .child(editor_menu_command("音声をボイスとして追加…", None, false, !view.dialogue_busy, theme, cx, dialogue::import_recording))
                .child(editor_menu_command("キャラクターの既定値に反映…", None, false,
                    selected_clip_in_project(view).is_some_and(|(_, clip)| clip.voice.is_some() || regenerate::editor_pair(&view.project, clip).is_some()),
                    theme, cx, character_editor::from_voice))
                .children(dialogue::RESTORE.map(|(label, part)| {
                    editor_menu_command(label, None, false, view.selected_clip.is_some() && view.project.voice_characters.values()
                        .any(|profile| profile.defaults().is_some_and(|d| d.has(part))), theme, cx,
                        move |view, window, cx| dialogue::restore(view, part, window, cx))
                }))
                .child(editor_menu_command("字幕をテキストに分離", None, false, dialogue::can_separate(view), theme, cx, dialogue::separate))
                .child(editor_menu_command("ボイスから表情アイテムを作成", None, false,
                    selected_clip_in_project(view).is_some_and(|(_, clip)| clip.voice.is_some() || regenerate::editor_pair(&view.project, clip).is_some()),
                    theme, cx, dialogue::create_faces))
                .child(controls::menu_separator(theme))
                .children([("話者を順に切り替え", "Ctrl+D", false, true), ("前の話者へ", "Ctrl+↑", true, false),
                    ("次の話者へ", "Ctrl+↓", false, false)].map(|(label, shortcut, prev, wrap)| {
                    editor_menu_command(label, Some(shortcut), false, view.project.voice_characters.len() > 1, theme, cx,
                        move |view, _, cx| dialogue::change_speaker(view, prev, wrap, cx))
                }))
                .child(editor_menu_command("追加してシーク", Some("Ctrl+M"), view.seek_after_voice, true, theme, cx,
                    |view, _, cx| dialogue::toggle_seek(view, cx))),
            EditBranch::Timeline => menu
                .child(editor_menu_command("シーンを追加", None, false, true, theme, cx,
                    |view, _, cx| create_scene(view, cx)).menu_icon(Icon::Scene, theme, true)
                    .track_focus(&view.edit_pane_focus))
                .child(editor_menu_command("シーンの名前を変更", None, false, true, theme, cx,
                    |view, window, cx| field_editor::open(view, view.active_scene_index, window, cx)))
                .children(scene_tab_entries(view, view.active_scene_index, theme, cx))
                .children([
                (SwitchScene { forward: false }, "前のシーンを選択", Some("Ctrl+PageUp"),
                    adjacent_scene(view.active_scene_index, view.project.additional_scenes.len(), false).is_some()),
                (SwitchScene { forward: true }, "次のシーンを選択", Some("Ctrl+PageDown"),
                    adjacent_scene(view.active_scene_index, view.project.additional_scenes.len(), true).is_some()),
                (ResizeLayer { taller: true }, "レイヤーを高くする", None, view.layer_height < MAX_LAYER_HEIGHT),
                (ResizeLayer { taller: false }, "レイヤーを低くする", None, view.layer_height > 14.),
                (ScrollLayer { down: false }, "上のレイヤーへスクロール", Some("↑"), view.timeline_scroll_handle().offset().y < px(0.)),
                (ScrollLayer { down: true }, "下のレイヤーへスクロール", Some("↓"),
                    -view.timeline_scroll_handle().offset().y < view.timeline_scroll_handle().max_offset().height),
            ].map(command)).child(space_menu_entry(view, theme, cx))
                .children(gap_menu_entries(view, None, theme, cx))
                .child(controls::menu_separator(theme))
                .children(track_menu_entries(view, view.active_layer.or_else(|| selected_clip_in_project(view).map(|(id, _)| id)), theme, cx).into_iter().flatten())
                .children(global_track_entries(view, theme, cx)),
        })
    })
}

fn load_voice_characters(this: &mut Gallery, cx: &mut Context<Gallery>) {
    this.open_menu = None;
    this.scenario_error = None;
    cx.notify();
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("話者設定を読み込む（JSON）".into()),
    });
    let key = this.project_key.clone();
    let generation = this.autosave_generation;
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => {
                let Some(path) = paths.pop() else { return; };
                cx.background_executor().spawn(async move { scenario::speakers(&path) }).await
            }
            Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(format!("File chooser: {error}")),
            Err(error) => Err(format!("File chooser closed: {error}")),
        };
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key || view.autosave_generation != generation {
                return;
            }
            match result {
                Ok(characters) => {
                    if characters != view.project.voice_characters {
                        match view.history.execute(&mut view.project, EditCommand::SetVoiceCharacters { characters }) {
                            Ok(()) => {
                                view.status = "話者設定を読み込みました";
                                schedule_autosave(view, cx);
                                workspace::save_characters(view);
                            }
                            Err(error) => {
                                view.status = "話者設定を読み込めませんでした";
                                view.scenario_error = Some(error);
                            }
                        }
                    }
                }
                Err(error) => {
                    view.status = "話者設定を読み込めませんでした";
                    view.scenario_error = Some(error);
                }
            }
            cx.notify();
        });
    }).detach();
}

fn load_recovery(this: &mut Gallery, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Gallery>) {
    this.open_menu = None;
    window.focus(&this.focus_handle);
    if this.dirty
        && project_for_save(&this.project, this.active_scene_index)
            .save(&recovery::snapshot_path(&this.project_key, this.autosave_generation))
            .is_err()
    {
        this.status = "現在のプロジェクトを復旧用に保存できませんでした";
        cx.notify();
        return;
    }
    this.recoveries = recovery::list();
    match Project::load(&path) {
        Ok(mut project) => {
            this.autosave_generation = this.autosave_generation.wrapping_add(1);
            this.active_scene_index = restore_active_scene(&mut project);
            this.project = project;
            project_open::discard_scene_copy(this);
            this.history = History::default();
            this.scene_windows.clear();
            invalidate_media(this);
            reset_scene_local_state(this);
            this.dirty = true;
            this.project_path = None;
            this.project_key = recovery::new_session_key();
            this.status = "復旧データを読み込みました";
            schedule_preview(this, cx);
        }
        Err(_) => this.status = "復旧データを読み込めませんでした",
    }
    cx.notify();
}

fn import_shortcuts(_: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: false,
        prompt: Some("キーボードショートカット設定（JSON）".into()),
    });
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => {
                let Some(path) = paths.pop() else { return; };
                cx.background_executor().spawn(async move {
                    shortcuts::Shortcuts::from_json(&std::fs::read(path).map_err(|error| error.to_string())?)
                }).await
            }
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(error)) => Err(error.to_string()),
        };
        let _ = this.update(cx, |view, cx| {
            match result {
                Ok(bindings) => match bindings.save() {
                    Ok(()) => {
                        view.shortcuts = bindings;
                        view.status = "ショートカット設定を読み込みました";
                    }
                    Err(error) => report_project_error(view, "ショートカット設定を保存できませんでした", error.to_string()),
                },
                Err(error) => report_project_error(view, "ショートカット設定を読み込めませんでした", error),
            }
            cx.notify();
        });
    }).detach();
}

fn reset_shortcuts(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    let bindings = shortcuts::Shortcuts::default();
    match bindings.save() {
        Ok(()) => {
            view.shortcuts = bindings;
            view.status = "既定のショートカットに戻しました";
        }
        Err(error) => report_project_error(view, "ショートカット設定を保存できませんでした", error.to_string()),
    }
    cx.notify();
}

fn reset_layout(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    let defaults = workspace::Workspace::default();
    view.dock = dock::Dock::legacy(None, defaults.preview_height, defaults.inspector_dock);
    view.detached.fill(None);
    view.preview_visible = defaults.preview_visible;
    view.inspector_visible = defaults.inspector_visible;
    view.tool_titles_visible = defaults.tool_titles_visible;
    view.status_bar_hidden = defaults.status_bar_hidden;
    view.always_show_scene_tabs = defaults.always_show_scene_tabs;
    view.compact_dialogue = defaults.compact_dialogue;
    set_layer_height(view, defaults.layer_height);
    view.status = "レイアウトを初期化しました";
    save_workspace(view);
    schedule_preview(view, cx);
}

fn toggle_compact_dialogue(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    view.compact_dialogue = !view.compact_dialogue;
    if view.compact_dialogue && let Some((_, clip)) = selected_clip_in_project(view)
        && let Some((voice, _)) = regenerate::editor_pair(&view.project, clip) {
        let id = voice.id;
        select_only(view, Some(id));
    }
    view.reveal_selected_layer();
    save_workspace(view);
    cx.notify();
}

fn system_theme(appearance: gpui::WindowAppearance) -> ThemeKind {
    match appearance {
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => ThemeKind::Dark,
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => ThemeKind::NormalColor,
    }
}

fn apply_theme(view: &mut Gallery, item: ThemeKind, cx: &mut Context<Gallery>) {
    view.theme = item;
    view.dialogue_input.update(cx, |input, cx| input.set_theme(item, cx));
}

fn set_theme(view: &mut Gallery, item: ThemeKind, cx: &mut Context<Gallery>) {
    view.follow_system_theme = false;
    apply_theme(view, item, cx);
    view.status = "テーマを変更しました";
    save_workspace(view);
}

fn toggle_system_theme(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.follow_system_theme = !view.follow_system_theme;
    if view.follow_system_theme {
        apply_theme(view, system_theme(window.appearance()), cx);
    }
    view.status = "テーマを変更しました";
    save_workspace(view);
}

fn item_commands(view: &Gallery) -> Vec<(EditorCommand, &'static str, Option<&'static str>, bool)> {
    use EditorCommand::*;
    let has_clip = view.selected_clip.is_some();
    let overlapping = clip_selection::has_overlapping(view);
    vec![
                (Cut, "切り取り", Some("Ctrl+X"), has_clip),
                (Copy, "コピー", Some("Ctrl+C"), has_clip),
                (Paste, "再生位置に貼り付け", Some("Ctrl+V"), view.clipboard.is_some()),
                (Delete, "削除", Some("Delete"), has_clip),
                (RippleDelete { all_tracks: true }, "削除して左寄せ", Some("Shift+Delete"), has_clip),
                (RippleDelete { all_tracks: false }, "削除してレイヤーを左寄せ", Some("Ctrl+Shift+Delete"), has_clip),
                (DeleteIsolated, "孤立区間を削除", None, has_clip && ripple::can_delete_isolated(&view.project, &clip_selection::selected(view))),
                (ResetLength, "アイテムの長さをリセット", None, has_clip),
                (Group, "グループ化", Some("Ctrl+G"), clip_selection::can_group(view)),
                (Ungroup, "グループを解除", Some("Ctrl+Shift+G"), clip_selection::can_ungroup(view)),
                (SelectAll, "すべて選択", Some("Ctrl+A"), view.project.tracks.iter().any(|track| !track.clips.is_empty())),
                (SelectSide { right: false }, "再生位置より左を選択", Some("Ctrl+Shift+←"),
                    view.project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.start_frame < view.project.current_frame)),
                (SelectSide { right: true }, "再生位置以降を選択", Some("Ctrl+Shift+→"),
                    view.project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.start_frame >= view.project.current_frame)),
                (SelectNeighbor(clip_selection::Direction::Left), "左のアイテムを選択", Some("Ctrl+Alt+Shift+←"), has_clip),
                (SelectNeighbor(clip_selection::Direction::Right), "右のアイテムを選択", Some("Ctrl+Alt+Shift+→"), has_clip),
                (SelectNeighbor(clip_selection::Direction::Up), "上のアイテムを選択", Some("Ctrl+Alt+Shift+↑"), has_clip),
                (SelectNeighbor(clip_selection::Direction::Down), "下のアイテムを選択", Some("Ctrl+Alt+Shift+↓"), has_clip),
                (PlayheadItems(PlayheadAction::Select), "再生位置のアイテムを選択", Some("Ctrl+Shift+A"), overlapping),
                (PlayheadItems(PlayheadAction::Copy), "再生位置のアイテムをコピー", Some("Ctrl+Shift+C"), overlapping),
                (PlayheadItems(PlayheadAction::Cut), "再生位置のアイテムを切り取り", Some("Ctrl+Shift+X"), overlapping),
                (PlayheadItems(PlayheadAction::Delete), "再生位置のアイテムを削除", None, overlapping),
                (Split { all_tracks: false }, "再生位置で分割", Some("Ctrl+B"), split_available(view, false)),
                (Split { all_tracks: true }, "再生位置の全クリップを分割", Some("Ctrl+Shift+B"), split_available(view, true)),
                (TrimHead, "再生位置まで先頭をトリム", None, cut_available(view)),
                (TrimTail, "再生位置から末尾をトリム", None, cut_available(view)),
    ]
}

fn interpolation_label(mode: InterpolationMode) -> &'static str {
    match mode {
        InterpolationMode::Linear => "直線",
        InterpolationMode::Velocity => "移動量",
        InterpolationMode::Repeat(_) => "反復",
        InterpolationMode::Random(..) => "ランダム",
        InterpolationMode::Bezier(_) => "ベジェ",
        InterpolationMode::InterpolationBezier { .. } => "補ベジェ",
        InterpolationMode::GlobalEasing(_) => "全体補間",
        InterpolationMode::Step => "瞬間",
        InterpolationMode::Smoothstep => "緩急",
        InterpolationMode::Spline => "補間移動",
        InterpolationMode::SineIn => "正弦入",
        InterpolationMode::SineOut => "正弦出",
        InterpolationMode::SineInOut => "サイン",
        InterpolationMode::SineOutIn => "正弦逆",
        InterpolationMode::Acceleration => "加減速",
        InterpolationMode::Power(degree, direction) => {
            use document::Degree::*;
            match degree {
                Quad => direction_label(direction, ["2入", "2出", "2入出", "2出入"]),
                Cubic => direction_label(direction, ["3入", "3出", "3入出", "3出入"]),
                Quart => direction_label(direction, ["4入", "4出", "4入出", "4出入"]),
                Quint => direction_label(direction, ["5入", "5出", "5入出", "5出入"]),
            }
        }
        InterpolationMode::Circ(d) => direction_label(d, ["円入", "円出", "円入出", "円出入"]),
        InterpolationMode::Expo(d) => direction_label(d, ["指入", "指出", "指入出", "指出入"]),
        InterpolationMode::Back(d) => direction_label(d, ["戻入", "戻出", "戻入出", "戻出入"]),
        InterpolationMode::Elastic(d) => direction_label(d, ["弾入", "弾出", "弾入出", "弾出入"]),
        InterpolationMode::Bounce(d) => direction_label(d, ["跳入", "跳出", "跳入出", "跳出入"]),
        InterpolationMode::Jump(d) => direction_label(d, ["終端", "始端", "中間", "両端"]),
    }
}

fn direction_label(direction: document::FadeMode, labels: [&'static str; 4]) -> &'static str {
    use document::FadeMode::*;
    match direction {
        In => labels[0],
        Out => labels[1],
        InOut => labels[2],
        OutIn => labels[3],
    }
}

fn bezier_points(view: &Gallery, clip_id: u64, target: NumberTarget, frame: u64) -> Option<[f32; 4]> {
    let mode = match target {
        NumberTarget::Transform(property) => view.project.animation_pair(clip_id, property.model_property(), frame)?[0].interpolation,
        NumberTarget::Effect(index, parameter) => {
            let (_, clip) = selected_clip_in_project(view).filter(|(_, c)| c.id == clip_id)?;
            let effect = clip.effect_stack(view.transition_effect_side).get(index)?;
            effect.channel_range(parameter)?;
            effect.channel(parameter).first().map_or(InterpolationMode::Linear, |k| k.interpolation)
        }
        _ => return None,
    };
    Some(match mode { InterpolationMode::Bezier(points) => points, _ => [0.3, 0.3, 0.7, 0.7] })
}

fn bezier_command(view: &Gallery, clip_id: u64, target: NumberTarget, frame: u64, points: [f32; 4]) -> Result<EditCommand, String> {
    let interpolation = InterpolationMode::Bezier(points);
    if !interpolation.valid() { return Err("制御点の X は 0～1、Y は −10～10 で指定してください。".into()); }
    match target {
        NumberTarget::Transform(property) => view.project.animation_edit(clip_id, property.model_property(), frame, interpolation, None),
        NumberTarget::Effect(index, parameter) => {
            let side = view.transition_effect_side;
            let (_, clip) = selected_clip_in_project(view).filter(|(_, c)| c.id == clip_id && index < c.effect_stack(side).len())
                .ok_or("対象のエフェクトが見つかりません。")?;
            Ok(clip.effect_command(side, effect_editor::effect_animation_mode(clip, side, index, parameter, frame, Some(interpolation))))
        }
        _ => Err("ベジェ補間を設定できません。".into()),
    }
}

fn motion_choices(current: Option<InterpolationMode>) -> [(document::Motion, &'static str, bool); 3] {
    [
        (document::Motion::Velocity, "移動量指定…", current == Some(InterpolationMode::Velocity)),
        (document::Motion::Random, "ランダム移動…", matches!(current, Some(InterpolationMode::Random(..)))),
        (document::Motion::Repeat, "反復移動…", matches!(current, Some(InterpolationMode::Repeat(_)))),
    ]
}

fn interpolation_choices() -> impl Iterator<Item = (InterpolationMode, SharedString)> {
    [(InterpolationMode::Linear, "直線"), (InterpolationMode::Spline, "補間移動"),
        (InterpolationMode::Step, "瞬間"), (InterpolationMode::Smoothstep, "緩急")]
        .into_iter().chain(InterpolationMode::EASINGS.iter().map(|e| (e.0, e.4)))
        .map(|(mode, label)| (mode, label.into()))
        .chain(InterpolationMode::EASINGS.iter().filter(|entry| entry.1 >= 10001)
            .map(|entry| (InterpolationMode::GlobalEasing(entry.1 as u16 + 4), format!("補間{}", entry.4).into())))
}

fn interpolation_menu(
    view: &Gallery, clip_id: u64, property: Property, frame: u64, palette: Palette, cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let theme = palette.theme();
    let target = NumberTarget::Transform(property);
    let ui_property = property;
    let property = property.model_property();
    let current = view.project.keyframe_segment(clip_id, property, frame);
    let animated = view.project.clip_has_animation(clip_id, property);
    controls::menu_popup(theme).id("interpolation-options").w(px(188.)).max_h(px(320.)).overflow_y_scroll()
        .child(controls::menu_group_label(match current {
            Some(mode) if mode.item_wide() => "アニメーション（全体）",
            Some(_) => "補間（次のキーまで）",
            None => "アニメーション",
        }, theme))
        .child(editor_menu_command("なし（現在値で固定）", None, !animated, animated, theme, cx, move |view, _, cx| {
                let Some(value) = view.project.value_at(clip_id, property, view.project.current_frame) else { return };
                let command = EditCommand::SetPropertyAnimation { clip_id, property, keys: Vec::new(), base: Some(ui_property.clamp(value)) };
                if view.history.execute(&mut view.project, command).is_ok() { schedule_autosave(view, cx); }
            }))
        .child(editor_menu_command("ベジェ曲線…", None, matches!(current, Some(InterpolationMode::Bezier(_))), true, theme, cx,
            move |view, window, cx| field_editor::open_bezier(view, clip_id, target, frame, window, cx)))
        .children(motion_choices(current).map(|(motion, label, selected)| editor_menu_command(label, None, selected, true, theme, cx,
            move |view, window, cx| field_editor::open_motion(view, clip_id, property, frame, motion, window, cx))))
        .children(interpolation_choices().enumerate().map(|(index, (mode, label))| {
            editor_menu_command_element(("curve", index), label, None, current == Some(mode), true, theme, cx,
                move |view, _, cx| {
                    if current != Some(mode)
                        && let Ok(edit) = view.project.animation_edit(clip_id, property, frame, mode, None)
                        && view.history.execute(&mut view.project, edit).is_ok()
                    {
                        view.status = "Keyframe interpolation changed";
                        schedule_autosave(view, cx);
                    }
                })
        }))
}

fn context_popup(position: gpui::Point<gpui::Pixels>, window_height: f32, menu: gpui::Div) -> impl IntoElement {
    gpui::anchored().position(position)
        .child(menu.id("editor-context-menu").max_h(px((window_height - 52.).max(24.))).overflow_y_scroll())
}

const TRANSITION_TYPES: [TransitionStyle; 16] = [
    TransitionStyle::Fade,
    TransitionStyle::ColorFade { color_argb: 0xff000000, hold: 0. },
    TransitionStyle::Push { angle: 0. },
    TransitionStyle::Slide { angle: 0., target: TransitionSide::Before },
    TransitionStyle::DoubleOpenDoor { angle: 0., target: TransitionSide::Before },
    TransitionStyle::DoubleSlideDoor { angle: 0., target: TransitionSide::Before },
    TransitionStyle::ShrinkRotate { angle: 360., fade_start: 50., target: TransitionSide::Before },
    TransitionStyle::Slice {
        angle: 0., slices: 6., shift: 0., target: TransitionSide::Before,
        start: document::SliceStart::Left, direction: document::SliceDirection::Alternating,
    },
    TransitionStyle::Flip { direction: document::TurnDirection::Left, fov: 56.738094, fit: 100., shadow: 50. },
    TransitionStyle::CubeRotation { direction: document::TurnDirection::Left, fov: 30., fit: 100., shadow: 50. },
    TransitionStyle::GetUp { base: document::TurnDirection::Down, target: TransitionSide::After },
    TransitionStyle::Swap {
        orbit: document::SwapOrbit::FullCircle, direction: document::TurnDirection::Right,
        radius: 100., fov: 56.738094,
    },
    TransitionStyle::Switch,
    TransitionStyle::Overlay { target: TransitionSide::Before },
    TransitionStyle::RandomLine { vertical: false, lines: 4000., randomness: 100. },
    TransitionStyle::RuleImage { angle: 0., tolerance: 3., keep_aspect: true, fixed_scale: false, reversed: false },
];

fn transition_label(style: TransitionStyle) -> &'static str {
    match style {
        TransitionStyle::Fade => "クロスフェード",
        TransitionStyle::ColorFade { .. } => "明転・暗転",
        TransitionStyle::Push { .. } => "押し出し",
        TransitionStyle::Slide { .. } => "スライド移動",
        TransitionStyle::DoubleOpenDoor { .. } => "両開き扉",
        TransitionStyle::DoubleSlideDoor { .. } => "両引き戸",
        TransitionStyle::ShrinkRotate { .. } => "縮小回転",
        TransitionStyle::Slice { .. } => "帯状スライド移動",
        TransitionStyle::Flip { .. } => "裏返し",
        TransitionStyle::CubeRotation { .. } => "キューブ回転",
        TransitionStyle::GetUp { .. } => "起き上がる",
        TransitionStyle::Swap { .. } => "スワップ",
        TransitionStyle::Switch => "切り替えのみ",
        TransitionStyle::Overlay { .. } => "重ねのみ",
        TransitionStyle::RandomLine { .. } => "ランダムライン",
        TransitionStyle::RuleImage { .. } => "ルール画像",
    }
}

fn set_transition(view: &mut Gallery, style: TransitionStyle, transition: InterpolationMode, cx: &mut Context<Gallery>) {
    let Some(clip_id) = view.selected_clip else { return };
    match view.history.execute(&mut view.project, EditCommand::SetClipTransition { clip_id, transition, style }) {
        Ok(()) => schedule_autosave(view, cx),
        Err(error) => report_project_error(view, "トランジションを変更できませんでした", error),
    }
    cx.notify();
}

fn set_transition_rule(view: &mut Gallery, clip_id: u64, file: Option<String>, cx: &mut Context<Gallery>) {
    match view.history.execute(&mut view.project, EditCommand::SetTransitionRuleFile { clip_id, file }) {
        Ok(()) => schedule_autosave(view, cx),
        Err(error) => report_project_error(view, "ルール画像を変更できませんでした", error),
    }
    cx.notify();
}

fn transition_direction_row(
    original: TransitionStyle,
    mode: InterpolationMode,
    current: document::TurnDirection,
    palette: Palette,
    cx: &Context<Gallery>,
) -> gpui::Div {
    let choices = if matches!(original, TransitionStyle::Swap { .. }) {
        [
            (document::TurnDirection::Right, "右", "swap-right"),
            (document::TurnDirection::Left, "左", "swap-left"),
            (document::TurnDirection::Up, "上", "swap-up"),
            (document::TurnDirection::Down, "下", "swap-down"),
        ]
    } else {
        [
            (document::TurnDirection::Left, "左", "turn-left"),
            (document::TurnDirection::Right, "右", "turn-right"),
            (document::TurnDirection::Up, "上", "turn-up"),
            (document::TurnDirection::Down, "下", "turn-down"),
        ]
    };
    inspector_row()
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("方向"))
        .child(div().w(px(12.)))
        .children(choices.map(|(choice, label, id)| {
            let selected = current == choice;
            file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                if !selected {
                    let mut next = original;
                    match &mut next {
                        TransitionStyle::Flip { direction, .. }
                        | TransitionStyle::CubeRotation { direction, .. }
                        | TransitionStyle::Swap { direction, .. } => *direction = choice,
                        _ => unreachable!(),
                    }
                    set_transition(view, next, mode, cx);
                }
            })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
        }))
}

fn transition_settings(view: &Gallery, clip: &Clip, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let mode = clip.transition.expect("transition item");
    inspector_section(view, "トランジション", palette, cx, |cx| {
        let row = |label: &'static str| inspector_row()
            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child(label))
            .child(div().w(px(12.)));
        let mut rows = div().flex().flex_col().child(row("種類")
            .child(editor_combo_trigger("transition-type", transition_label(clip.transition_style), palette.theme(),
                matches!(view.open_menu, Some(EditorMenu::TransitionType(_))), EditorMenu::TransitionType, cx)
                .flex_1().min_w_0().h(px(22.)).text_size(px(11.))));
        let original = clip.transition_style;
        let mut style = original;
        match &mut style {
            TransitionStyle::Fade => {}
            TransitionStyle::ColorFade { color_argb, .. } => {
                let color_argb = *color_argb;
                let open: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
                    item_color_editor::open_color(view, item_color_editor::Target::Transition, color_argb, window, cx);
                }));
                rows = rows.child(row("色").child(div().id("transition-color").flex_1().min_w_0()
                    .focusable().tab_stop(true).cursor_pointer()
                    .focus(|style| style.border_1().border_dashed().border_color(palette.foreground))
                    .on_click(button_click_handler(open.clone())).on_key_down(button_key_handler(open))
                    .child(controls::color_swatch(rgba(color_argb.rotate_left(8)), palette.theme()).w_full().h(px(22.)))))
                    .child(NumberField::TransitionHold.row(view, clip, palette, cx));
            }
            TransitionStyle::Push { .. } | TransitionStyle::Switch
            | TransitionStyle::RandomLine { .. } | TransitionStyle::RuleImage { .. } => {}
            TransitionStyle::Swap { orbit, direction, .. } => {
                let current_orbit = *orbit;
                rows = rows.child(row("軌道").gap(px(3.)).children([
                    (document::SwapOrbit::HalfCircle, "半円", "swap-orbit-half"),
                    (document::SwapOrbit::FullCircle, "全円", "swap-orbit-full"),
                ].map(|(choice, label, id)| {
                    let selected = current_orbit == choice;
                    file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                        if !selected {
                            let mut next = original;
                            if let TransitionStyle::Swap { orbit, .. } = &mut next { *orbit = choice; }
                            set_transition(view, next, mode, cx);
                        }
                    })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
                })));
                rows = rows.child(transition_direction_row(original, mode, *direction, palette, cx));
            }
            TransitionStyle::Flip { direction, .. } | TransitionStyle::CubeRotation { direction, .. } => {
                rows = rows.child(transition_direction_row(original, mode, *direction, palette, cx));
            }
            TransitionStyle::GetUp { base, target } => {
                let current_base = *base;
                let current_target = *target;
                rows = rows.child(row("起点").gap(px(3.)).children([
                    (document::TurnDirection::Up, "上", "get-up-up"),
                    (document::TurnDirection::Down, "下", "get-up-down"),
                    (document::TurnDirection::Left, "左", "get-up-left"),
                    (document::TurnDirection::Right, "右", "get-up-right"),
                ].map(|(choice, label, id)| {
                    let selected = current_base == choice;
                    file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                        if !selected {
                            let mut next = original;
                            if let TransitionStyle::GetUp { base, .. } = &mut next { *base = choice; }
                            set_transition(view, next, mode, cx);
                        }
                    })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
                }))).child(row("操作対象").gap(px(3.)).children([
                    (TransitionSide::Before, "前の場面", "get-up-before"),
                    (TransitionSide::After, "後の場面", "get-up-after"),
                ].map(|(choice, label, id)| {
                    let selected = current_target == choice;
                    file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                        if !selected {
                            let mut next = original;
                            if let TransitionStyle::GetUp { target, .. } = &mut next { *target = choice; }
                            set_transition(view, next, mode, cx);
                        }
                    })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
                })));
            }
            TransitionStyle::Slide { target, .. } | TransitionStyle::DoubleOpenDoor { target, .. }
            | TransitionStyle::DoubleSlideDoor { target, .. } | TransitionStyle::ShrinkRotate { target, .. }
            | TransitionStyle::Slice { target, .. } | TransitionStyle::Overlay { target } => {
                let current = *target;
                *target = match current {
                    TransitionSide::Before => TransitionSide::After,
                    TransitionSide::After => TransitionSide::Before,
                };
                let label = if matches!(original, TransitionStyle::Overlay { .. }) { "手前に描画" } else { "操作対象" };
                rows = rows.child(row(label).gap(px(3.)).children([
                    (TransitionSide::Before, "前の場面", "slide-before"),
                    (TransitionSide::After, "後の場面", "slide-after"),
                ].map(|(side, label, id)| {
                    let selected = current == side;
                    file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                        if !selected {
                            let mut next = original;
                            match &mut next {
                                TransitionStyle::Slide { target, .. } | TransitionStyle::DoubleOpenDoor { target, .. }
                                | TransitionStyle::DoubleSlideDoor { target, .. } | TransitionStyle::ShrinkRotate { target, .. }
                                | TransitionStyle::Slice { target, .. } | TransitionStyle::Overlay { target } => *target = side,
                                _ => unreachable!(),
                            }
                            set_transition(view, next, mode, cx);
                        }
                    })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
                })));
            }
        }
        if let TransitionStyle::RandomLine { vertical, .. } = original {
            rows = rows.child(row("ライン方向").gap(px(3.)).children([
                (false, "横線", "random-line-horizontal"),
                (true, "縦線", "random-line-vertical"),
            ].map(|(choice, label, id)| {
                let selected = vertical == choice;
                file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                    if !selected {
                        let mut next = original;
                        if let TransitionStyle::RandomLine { vertical, .. } = &mut next { *vertical = choice; }
                        set_transition(view, next, mode, cx);
                    }
                })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
            })))
                .child(property_row(view, clip.id, "ライン数", Property::TransitionLines,
                    Property::TransitionLines.value(view), 1., 10000., "", palette, &clip.transition_lines_keyframes, cx))
                .child(property_row(view, clip.id, "ランダム度", Property::TransitionRandomness,
                    Property::TransitionRandomness.value(view), 0., 100., "%", palette, &clip.transition_randomness_keyframes, cx));
        }
        if let TransitionStyle::RuleImage { keep_aspect, fixed_scale, reversed, .. } = original {
            let clip_id = clip.id;
            let scene = view.project.selected_timeline_index;
            let name = clip.transition_rule_file.as_deref().and_then(|path| std::path::Path::new(path).file_name())
                .and_then(|name| name.to_str()).unwrap_or("ファイルを選択").to_owned();
            rows = rows
                .child(row("パターン").child(file_button(
                    name, "transition-rule-file", palette, cx.listener(move |view, _, _, cx| {
                        let receiver = cx.prompt_for_paths(PathPromptOptions {
                            files: true, directories: false, multiple: false, prompt: Some("ルール画像を選択".into()),
                        });
                        let project = view.project_path.clone();
                        cx.spawn(async move |this, cx| {
                            let path = match receiver.await {
                                Ok(Ok(Some(mut paths))) => match paths.pop() { Some(path) => path, None => return },
                                Ok(Ok(None)) => return,
                                _ => {
                                    let _ = this.update(cx, |view, cx| { view.status = "ルール画像を選択できませんでした"; cx.notify(); });
                                    return;
                                }
                            };
                            let file = cx.background_executor().spawn(async move {
                                match probe_import_media(&path) {
                                    Ok((ClipKind::Image, _, Some(_))) => Ok(path.to_string_lossy().into_owned()),
                                    Ok(_) => Err("画像ファイルを選択してください".to_owned()),
                                    Err(error) => Err(error),
                                }
                            }).await;
                            let _ = this.update(cx, |view, cx| {
                                if view.project_path != project || view.project.selected_timeline_index != scene
                                    || view.selected_clip != Some(clip_id) { return; }
                                match file {
                                    Ok(file) => set_transition_rule(view, clip_id, Some(file), cx),
                                    Err(error) => report_project_error(view, "ルール画像を変更できませんでした", error),
                                }
                            });
                        }).detach();
                    })
                ).flex_1().min_w_0().truncate().h(px(22.)))
                .when(clip.transition_rule_file.is_some(), |row| row.child(file_button(
                    "クリア", "transition-rule-clear", palette, cx.listener(move |view, _, window, cx| {
                        window.focus(&view.focus_handle);
                        set_transition_rule(view, clip_id, None, cx);
                    })
                ).h(px(22.)))))
                .child(property_row(view, clip.id, "回転角", Property::TransitionAngle,
                    Property::TransitionAngle.value(view), -360., 360., "°", palette, &clip.transition_angle_keyframes, cx))
                .child(property_row(view, clip.id, "ぼかし度", Property::TransitionTolerance,
                    Property::TransitionTolerance.value(view), -50., 50., "", palette, &clip.transition_tolerance_keyframes, cx));
            let toggle = |label: &'static str, checked: bool, id: &'static str, update: fn(&mut TransitionStyle, bool)| {
                inspector_row().child(inspector_toggle_cell(id, label, checked, 126., palette, Rc::new(cx.listener(move |view, _, _, cx| {
                    let mut next = original;
                    update(&mut next, !checked);
                    set_transition(view, next, mode, cx);
                }))))
            };
            rows = rows.child(toggle("アスペクト比を維持", keep_aspect, "rule-keep-aspect", |style, value| {
                    if let TransitionStyle::RuleImage { keep_aspect, .. } = style { *keep_aspect = value; }
                }))
                .child(toggle("拡大率を固定", fixed_scale, "rule-fixed-scale", |style, value| {
                    if let TransitionStyle::RuleImage { fixed_scale, .. } = style { *fixed_scale = value; }
                }))
                .child(toggle("反転", reversed, "rule-reversed", |style, value| {
                    if let TransitionStyle::RuleImage { reversed, .. } = style { *reversed = value; }
                }));
        }
        if matches!(original, TransitionStyle::Swap { .. }) {
            rows = rows.child(property_row(view, clip.id, "半径", Property::TransitionRadius,
                Property::TransitionRadius.value(view), 0., 200., "%", palette,
                &clip.transition_radius_keyframes, cx));
        }
        if clip.supports_property(TransformProperty::TransitionFov) {
            rows = rows.child(property_row(view, clip.id, "視野角", Property::TransitionFov,
                Property::TransitionFov.value(view), 0., 179., "°", palette, &clip.transition_fov_keyframes, cx));
        }
        if matches!(original, TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. }) {
            for (property, label, minimum, maximum, unit, keys) in [
                (Property::TransitionFit, "画面に収める", 0., 100., "%", &clip.transition_fit_keyframes),
                (Property::TransitionShadow, "陰影", 0., 100., "%", &clip.transition_shadow_keyframes),
            ] {
                rows = rows.child(property_row(view, clip.id, label, property, property.value(view),
                    minimum, maximum, unit, palette, keys, cx));
            }
        }
        if style.angle().is_some() && !matches!(original, TransitionStyle::RuleImage { .. }) {
            let (label, limit) = match style {
                TransitionStyle::Slide { .. } | TransitionStyle::Push { .. } => ("移動方向", 360.),
                TransitionStyle::ShrinkRotate { .. } => ("回転角度", 720.),
                _ => ("角度", 360.),
            };
            let property = Property::TransitionAngle;
            rows = rows.child(property_row(view, clip.id, label, property, property.value(view),
                -limit, limit, "°", palette, &clip.transition_angle_keyframes, cx));
            if matches!(style, TransitionStyle::ShrinkRotate { .. }) {
                let property = Property::TransitionFadeStart;
                rows = rows.child(property_row(view, clip.id, "フェード開始", property, property.value(view),
                    0., 100., "%", palette, &clip.transition_fade_start_keyframes, cx));
            }
            let original = clip.transition_style;
            if let TransitionStyle::Slice { start, direction, .. } = original {
                rows = rows.child(property_row(view, clip.id, "分割数", Property::TransitionSlices, Property::TransitionSlices.value(view),
                    1., 10., "", palette, &clip.transition_slices_keyframes, cx))
                    .child(property_row(view, clip.id, "ズレ", Property::TransitionShift, Property::TransitionShift.value(view),
                        0., 100., "%", palette, &clip.transition_shift_keyframes, cx));
                rows = rows.child(row("開始").gap(px(3.)).children([
                    (document::SliceStart::Left, "左から", "slice-start-left"),
                    (document::SliceStart::Right, "右から", "slice-start-right"),
                    (document::SliceStart::Center, "中央から", "slice-start-center"),
                    (document::SliceStart::Outside, "外側から", "slice-start-outside"),
                ].map(|(choice, label, id)| {
                    let selected = start == choice;
                    file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                        if !selected {
                            let mut style = original;
                            if let TransitionStyle::Slice { start, .. } = &mut style { *start = choice; }
                            set_transition(view, style, mode, cx);
                        }
                    })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
                })));
                rows = rows.child(row("方向").gap(px(3.)).children([
                    (document::SliceDirection::Up, "上", "slice-direction-up"),
                    (document::SliceDirection::Down, "下", "slice-direction-down"),
                    (document::SliceDirection::Alternating, "交互", "slice-direction-alternating"),
                ].map(|(choice, label, id)| {
                    let selected = direction == choice;
                    file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
                        if !selected {
                            let mut style = original;
                            if let TransitionStyle::Slice { direction, .. } = &mut style { *direction = choice; }
                            set_transition(view, style, mode, cx);
                        }
                    })).flex_1().min_w_0().h(px(22.)).when(selected, |button| button.bg(palette.selected))
                })));
            }
        }
        let mut frames = TransformProperty::ALL.into_iter().filter(|property| property.is_transition_property())
            .flat_map(|property| clip.keyframes(property)).map(|key| key.frame).peekable();
        if frames.peek().is_some() {
            rows = rows.child(row("キー移動").child(key_navigation(clip, frames, view.project.current_frame, "transition-key", palette, cx)));
        }
        let label = transition_easing_choices().find_map(|(choice, label)| (choice == mode).then_some(label)).unwrap_or("直線");
        if matches!(original, TransitionStyle::Switch | TransitionStyle::Overlay { .. }) {
            rows
        } else {
            rows.child(row("イージング").child(editor_combo_trigger("transition-easing", label, palette.theme(),
                matches!(view.open_menu, Some(EditorMenu::TransitionEasing(_))), EditorMenu::TransitionEasing, cx)
                .flex_1().min_w_0().h(px(22.)).text_size(px(11.))))
        }
    })
}

fn transition_easing_choices() -> impl Iterator<Item = (InterpolationMode, &'static str)> + Clone {
    std::iter::once((InterpolationMode::Linear, "直線"))
        .chain(InterpolationMode::EASINGS.iter()
            .filter(|(mode, ..)| mode.is_transition_easing())
            .map(|(mode, _, _, _, label)| (*mode, *label)))
        .chain([
            (InterpolationMode::Jump(document::FadeMode::In), "ジャンプ（終端）"),
            (InterpolationMode::Jump(document::FadeMode::Out), "ジャンプ（始端）"),
            (InterpolationMode::Jump(document::FadeMode::InOut), "ジャンプ（中間）"),
            (InterpolationMode::Jump(document::FadeMode::OutIn), "ジャンプ（両端）"),
        ])
}

#[test]
fn transition_easing_choices_include_linear_and_regular_easings_only() {
    let mut choices = transition_easing_choices();
    assert!(choices.clone().any(|choice| choice == (InterpolationMode::Linear, "直線")));
    assert!(choices.clone().any(|choice|
        choice == (InterpolationMode::Expo(document::FadeMode::InOut), "指数（加速 → 減速）")));
    assert!(!choices.any(|(mode, _)| mode == InterpolationMode::Acceleration));
}

fn can_create_mouth(view: &Gallery) -> bool {
    selected_clip_in_project(view).is_some_and(|(_, clip)| matches!(clip.kind, ClipKind::Audio) && clip.source.is_some())
}

trait MenuIcon {
    fn menu_icon(self, icon: Icon, theme: ThemeKind, enabled: bool) -> Self;
}

impl MenuIcon for gpui::Stateful<gpui::Div> {
    fn menu_icon(self, icon: Icon, theme: ThemeKind, enabled: bool) -> Self {
        let palette = theme.palette();
        self.relative().child(icon.view(if enabled { palette.foreground } else { palette.muted })
            .absolute().left(px(6.)).top(px(3.)))
    }
}

fn editor_menu_command(
    label: &'static str,
    shortcut: Option<&'static str>,
    checked: bool,
    enabled: bool,
    theme: ThemeKind,
    cx: &Context<Gallery>,
    run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    editor_menu_command_element(label, label, shortcut, checked, enabled, theme, cx, run)
}

fn editor_menu_command_element(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    checked: bool,
    enabled: bool,
    theme: ThemeKind,
    cx: &Context<Gallery>,
    run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    controls::menu_command(id, label, false, shortcut, enabled, theme)
        .when(checked, |item| item.menu_icon(Icon::Check, theme, enabled))
        .when(enabled, |item| {
        let activate: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
            view.open_menu = None;
            window.focus(&view.focus_handle);
            run(view, window, cx);
            cx.notify();
        }));
        item.on_click(button_click_handler(activate.clone()))
            .on_key_down(button_key_handler(activate))
    })
}

fn shortcut_command(action: shortcuts::Action) -> EditorCommand {
    use shortcuts::Action::*;
    match action {
        Undo => EditorCommand::Undo,
        Redo => EditorCommand::Redo,
        Copy => EditorCommand::Copy,
        Cut => EditorCommand::Cut,
        Paste => EditorCommand::Paste,
        Delete => EditorCommand::Delete,
        Split => EditorCommand::Split { all_tracks: false },
        SplitAllTracks => EditorCommand::Split { all_tracks: true },
        SelectAll => EditorCommand::SelectAll,
        PlayPause => EditorCommand::PlayPause,
        ReloadPlayer => EditorCommand::ReloadPlayer,
        Group => EditorCommand::Group,
        Ungroup => EditorCommand::Ungroup,
        Slower => EditorCommand::PreviewSpeed { step: -1 },
        Faster => EditorCommand::PreviewSpeed { step: 1 },
    }
}

fn configured_command_action(command: EditorCommand) -> Option<shortcuts::Action> {
    use EditorCommand::*;
    Some(match command {
        Undo => shortcuts::Action::Undo,
        Redo => shortcuts::Action::Redo,
        Copy => shortcuts::Action::Copy,
        Cut => shortcuts::Action::Cut,
        Paste => shortcuts::Action::Paste,
        Delete => shortcuts::Action::Delete,
        Split { all_tracks: false } => shortcuts::Action::Split,
        Split { all_tracks: true } => shortcuts::Action::SplitAllTracks,
        SelectAll => shortcuts::Action::SelectAll,
        PlayPause => shortcuts::Action::PlayPause,
        ReloadPlayer => shortcuts::Action::ReloadPlayer,
        Group => shortcuts::Action::Group,
        Ungroup => shortcuts::Action::Ungroup,
        PreviewSpeed { step: -1 } => shortcuts::Action::Slower,
        PreviewSpeed { step: 1 } => shortcuts::Action::Faster,
        _ => return None,
    })
}

fn editor_command_menu_item(
    view: &Gallery,
    command: EditorCommand,
    label: &'static str,
    shortcut: Option<&'static str>,
    enabled: bool,
    theme: ThemeKind,
    cx: &Context<Gallery>,
    run: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    use EditorCommand::*;
    let item = if let Some(action) = configured_command_action(command) {
        let key = view.shortcuts.label(action);
        editor_menu_command(label, None, false, enabled, theme, cx, run)
            .when(!key.is_empty(), |item| item.child(div().pl(px(12.)).flex_shrink_0().child(key)))
    } else {
        editor_menu_command(label, shortcut, false, enabled, theme, cx, run)
    };
    let icon = match command {
        Undo => Icon::Undo,
        Redo => Icon::Redo,
        Copy | CopyLayers { cut: false, .. } | PlayheadItems(PlayheadAction::Copy) => Icon::Copy,
        Cut | CopyLayers { cut: true, .. } | PlayheadItems(PlayheadAction::Cut) => Icon::Cut,
        Paste | PasteLayers(_) => Icon::Paste,
        Delete | PlayheadItems(PlayheadAction::Delete) => Icon::Delete,
        Split { .. } | SplitAtCursor { .. } => Icon::Split,
        Group => Icon::GroupControl,
        TrimHead => Icon::TrimHead,
        PreviewSpeed { step: -1 } => Icon::Slower,
        PreviewSpeed { step: 1 } => Icon::Faster,
        SelectAll => Icon::SelectAll,
        SelectSide { right } => if right { Icon::SelectRight } else { Icon::SelectLeft },
        PlayPause => if view.is_playing { Icon::Pause } else { Icon::Play },
        StopPlayback => Icon::Stop,
        ReloadPlayer => Icon::Reload,
        SeekStart => Icon::SeekStart,
        SeekEnd => Icon::SeekEnd,
        StepFrame { forward } => if forward { Icon::StepForward } else { Icon::StepBackward },
        SeekEditPoint { forward } => if forward { Icon::EditPointForward } else { Icon::EditPointBackward },
        PreviewZoom { factor: None } => Icon::Fit,
        PreviewZoom { factor: Some(s) } => if s > 1. { Icon::ZoomIn } else { Icon::ZoomOut },
        _ => return item,
    };
    item.menu_icon(icon, theme, enabled)
}

fn save_project(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>, save_as: bool) {
    view.open_menu = None;
    window.focus(&view.focus_handle);
    cx.notify();
    let current = if save_as { None } else { view.project_path.clone() };
    let prompt = current.is_none().then(|| {
        cx.prompt_for_new_path(Path::new("."), Some("project.svvm.json"))
    });
    let project = project_for_save(&view.project, view.active_scene_index).into_owned();
    let generation = view.autosave_generation;
    let key = view.project_key.clone();
    cx.spawn(async move |this, cx| {
        let path = if let Some(prompt) = prompt {
            match prompt.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |view, cx| {
                        if view.project_key == key {
                            report_project_error(view, "保存先を選べませんでした", error.to_string());
                            cx.notify();
                        }
                    });
                    return;
                }
                Err(_) => return,
            }
        } else if let Some(path) = current {
            path
        } else {
            return;
        };
        let result = project.save(&path);
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key { return; }
            match result {
                Ok(()) => {
                    if recovery::is_current(generation, view.autosave_generation) {
                        view.project_key = recovery::key_for_path(Some(&path));
                        view.project_path = Some(path);
                        let _ = recovery::remove(&key);
                        view.dirty = false;
                        view.recoveries = recovery::list();
                    }
                    view.status = if view.dirty {
                        "保存しました。保存開始後の編集はまだ保存されていません"
                    } else {
                        "プロジェクトを保存しました"
                    };
                }
                Err(error) => report_project_error(view, "プロジェクトを保存できませんでした", error),
            }
            cx.notify();
        });
    }).detach();
}

const JAPANESE_FONT: &str = if cfg!(target_os = "macos") { "Hiragino Sans" } else { "Noto Sans CJK JP" };

#[cfg(target_os = "macos")]
fn copy_snapshot_png(image: &Path) -> Result<(), String> {
    // Pass the path as data, not interpolated AppleScript. pbcopy only handles text.
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "set pngFile to POSIX file (item 1 of argv)",
            "-e", "set the clipboard to (read pngFile as «class PNGf»)", "-e", "end run"])
        .arg(image).output().map_err(|e| e.to_string())?;
    if output.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&output.stderr).into_owned()) }
}

#[cfg(not(target_os = "macos"))]
fn copy_snapshot_png(image: &Path) -> Result<(), String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
        || std::env::var_os("WAYLAND_SOCKET").is_some();
    let (tool, arguments, install): (&str, &[&str], &str) = if wayland {
        ("wl-copy", &["--type", "image/png"], "wl-clipboard")
    } else {
        ("xclip", &["-selection", "clipboard", "-t", "image/png", "-i"], "xclip")
    };
    let input = std::fs::File::open(image).map_err(|error| error.to_string())?;
    let status = std::process::Command::new(tool).args(arguments)
        .stdin(input).status().map_err(|error| format!("{tool} を起動できません ({error})。{install} が必要です。"))?;
    if status.success() { Ok(()) } else { Err(format!("{tool}: {status}")) }
}

const FRAME_IMAGE_ACTIONS: [(&str, Option<&str>, bool); 5] = [
    ("現在のフレームをPNGで保存…", Some("png"), false),
    ("現在のフレームを透過PNGで保存…", Some("png"), true),
    ("現在のフレームをJPEGで保存…", Some("jpg"), false),
    ("現在のフレームをコピー", None, false),
    ("現在のフレームを透過PNGでコピー", None, true),
];

fn frame_image_commands(theme: ThemeKind, cx: &Context<Gallery>) -> impl Iterator<Item = gpui::Stateful<gpui::Div>> {
    FRAME_IMAGE_ACTIONS.into_iter().map(move |(label, extension, alpha)| editor_menu_command(label, None, false, true, theme, cx,
        move |view, _, cx| capture_current_frame(view, extension, alpha, cx)))
}

fn capture_current_frame(view: &mut Gallery, extension: Option<&'static str>, alpha: bool, cx: &mut Context<Gallery>) {
    let (project, scene) = project_for_render(view);
    let frame = view.project.current_frame;
    let prompt = extension.map(|ext| (ext, cx.prompt_for_new_path(Path::new("."), Some(&format!("frame-{frame}.{ext}")))));
    let save = prompt.is_some();
    cx.spawn(async move |this, cx| {
        let destination = if let Some((extension, prompt)) = prompt {
            match prompt.await {
                Ok(Ok(Some(mut path))) => {
                    if path.extension().is_none() { path.set_extension(extension); }
                    Ok(Some(path))
                }
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => Err(error.to_string()),
            }
        } else {
            Ok(None)
        };
        let result = match destination {
            Ok(output) => cx.background_executor().spawn(async move {
                if let Some(output) = output {
                    scene_render::snapshot(&project, scene, frame, &output, alpha)
                } else {
                    scene_render::with_snapshot(&project, scene, frame, &std::env::temp_dir().join("snapshot.png"), alpha, copy_snapshot_png)
                }
            }).await,
            Err(error) => Err(error),
        };
        let _ = this.update(cx, |view, cx| {
            match result {
                Ok(()) => view.status = if save { "フレーム画像を保存しました" } else { "フレーム画像をコピーしました" },
                Err(error) => report_project_error(view, "フレーム画像を出力できませんでした", error),
            }
            cx.notify();
        });
    }).detach();
}

fn report_project_error(view: &mut Gallery, status: &'static str, error: String) {
    view.status = status;
    view.project_io_error = Some(error);
    view.help_page = Some(HelpPage::ProjectError);
}

fn studio_dialog(title: &'static str, width: f32, palette: Palette, body: impl IntoElement) -> impl IntoElement {
    div().absolute().inset_0().occlude().bg(rgba(0x00000050))
        .flex().items_center().justify_center().p(px(12.))
        .child(popup::movable(div().id(title).tab_group().w(px(width)).max_w_full().max_h_full()
            .flex().flex_col().border_1().border_color(palette.border).bg(palette.surface)
            .text_color(palette.foreground).text_size(px(12.)).shadow_sm()
            .child(controls::pane_header(title, palette.theme()))
            .child(div().id("studio-body").min_h_0().overflow_y_scroll().p(px(12.)).child(body))))
}

fn help_dialog(page: HelpPage, view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let (title, body) = match page {
        HelpPage::Setup => ("セットアップの確認", setup::body(view, palette, cx)),
        HelpPage::QuickStart => ("基本操作", div().flex().flex_col().gap(px(8.))
            .child("1. ファイルメニューからプロジェクトを開くか、素材を追加します。")
            .child("2. タイムラインでアイテムを選択し、右側のプロパティで編集します。")
            .child("3. 編集メニューから再生位置の移動、分割、元に戻す操作ができます。")
            .child("4. ツール → 書き出しで、編集した動画を出力します。")),
        HelpPage::Shortcuts => ("キーボードショートカット", div().flex().flex_col().gap(px(5.))
            .child(shortcut_editor::rows(view, cx))
            .children([
                ("Alt+F/E/L/T/H", "ファイル / 編集 / レイアウト / ツール / ヘルプ"),
                if view.open_shortcut() { ("Ctrl+N / Ctrl+O", "新規プロジェクト / 開く") } else { ("Ctrl+N", "新規プロジェクト") },
                ("Ctrl+S / Ctrl+Shift+S", "上書き保存 / 名前を付けて保存"),
                ("Ctrl+Shift+A/C/X", "再生位置のアイテムを選択 / コピー / 切り取り"),
                ("Ctrl+Shift+← / Ctrl+Shift+→", "再生位置より左 / 再生位置以降を選択"),
                ("Ctrl+Alt+Shift+矢印", "隣接アイテムを選択"),
                ("Ctrl+PageUp / Ctrl+PageDown", "前 / 次のシーンを選択"),
                ("Ctrl+Tab", "アイテム欄を表示し、選択したテキスト・セリフを編集"),
                ("Ctrl+F / Ctrl+H", "タイムラインの検索 / 置換"),
                ("Shift+Delete", "削除して左寄せ"),
                ("Ctrl+Shift+Delete", "削除してレイヤーを左寄せ"),
                ("← / →", "前後1フレームへ"),
                ("Ctrl+← / Ctrl+→", "前後の編集点へ"),
                ("Home / End", "先頭 / 末尾へ"),
                ("↑ / ↓", "レイヤーを1段ずつスクロール"),
                ("Ctrl+Enter", "セリフを追加"),
            ].into_iter().map(|(key, label)| div().flex().gap(px(14.))
                .child(div().w(px(148.)).flex_shrink_0().child(key))
                .child(div().child(label))))),
        HelpPage::About => (concat!("SVVM ", env!("CARGO_PKG_VERSION")), div().flex().flex_col().gap(px(4.))
            .child("Linux 向け動画編集ソフト")
            .child("GUI: DynamicAero2 for GPUI")),
        HelpPage::PluginResult => ("プラグインの実行結果", div().child(div()
            .id("plugin-result-detail").max_h(px(240.)).overflow_y_scroll().child(view.plugin_report.clone()))),
        HelpPage::ProjectError => ("プロジェクト操作のエラー", div().child(div()
            .id("project-io-error-detail").max_h(px(200.)).overflow_y_scroll()
            .child(view.project_io_error.clone().unwrap_or_default()))),
    };
    div().absolute().inset_0().occlude().bg(rgba(0x00000050))
        .flex().items_center().justify_center().p(px(12.))
        .child(popup::movable(div().id("help-dialog").w(px(600.)).max_w_full().max_h_full().overflow_y_scroll().bg(palette.surface)
            .border_1().border_color(palette.border).shadow_sm()
            .child(controls::pane_header(title, theme))
            .child(div().p(px(14.)).text_size(px(12.)).child(body))
            .child(div().flex().justify_end().px(px(14.)).pb(px(12.))
                .child(file_button("閉じる", "close-help", palette, cx.listener(|view, _, window, cx| {
                    setup::dismiss(view);
                    view.project_io_error = None;
                    view.shortcut_recording = None;
                    view.shortcut_error = None;
                    window.focus(&view.focus_handle);
                    cx.notify();
                }))))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemText { Caption, Remark, EffectRemark(usize), EffectColor(usize), EffectText(usize), EffectColor2(usize) }

impl ItemText {
    fn value(self, clip: &Clip, side: document::TransitionSide) -> Option<std::borrow::Cow<'_, str>> {
        match self {
            Self::Caption if clip.is_caption() => Some(clip.name.as_str().into()),
            Self::Caption => None,
            Self::Remark => Some(clip.remark.as_str().into()),
            Self::EffectRemark(index) => Some(clip.effect_stack(side).get(index)?.remark().into()),
            Self::EffectColor(index) => Some(format!("#{:08X}", effect_editor::color(clip.effect_stack(side).get(index)?)?).into()),
            Self::EffectText(index) | Self::EffectColor2(index) => {
                let ClipEffect::Standard(e) = clip.effect_stack(side).get(index)?.base() else { return None };
                if matches!(self, Self::EffectText(_)) { Some(e.text.as_str().into()) }
                else { Some(format!("#{:08X}", e.color2?).into()) }
            }
        }
    }
}

struct InlineTextEdit {
    owner_id: u64,
    clip_id: u64,
    target: ItemText,
    lines: Vec<(gpui::Entity<TextInput>, gpui::Subscription)>,
}

impl InlineTextEdit {
    fn is_composing(&self, cx: &App) -> bool {
        self.lines.iter().any(|(line, _)| line.read(cx).is_composing())
    }
}

fn joined_lines(lines: &[(gpui::Entity<TextInput>, gpui::Subscription)], cx: &App) -> String {
    let mut text = String::new();
    for (index, (line, _)) in lines.iter().enumerate() {
        if index > 0 { text.push('\n'); }
        text.push_str(line.read(cx).text());
    }
    text
}

fn dialogue_reading<'a>(line: &'a document::VoiceLine, caption: &str) -> Cow<'a, str> {
    if line.custom_reading {
        return Cow::Borrowed(&line.spoken_text);
    }
    if line.text == caption {
        return Cow::Borrowed("");
    }
    // A caption-only edit deliberately left the audio unchanged.
    if document::valid_pronunciation_value(&line.spoken_text) {
        Cow::Borrowed(&line.spoken_text)
    } else {
        Cow::Owned(line.spoken_text.replace(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'), " "))
    }
}

struct CaptionVoiceEdit {
    id: u64,
    character: String,
    choosing_character: bool,
    initial_timed: bool,
    timed: bool,
    style: gpui::Entity<TextInput>,
    source: voice::Source,
    default_style: u32,
    styles: Vec<(u32, String)>,
    morph_base: Option<u32>,
    loading_styles: Option<gpui::Task<()>>,
    reading: gpui::Entity<TextInput>,
    speed: gpui::Entity<TextInput>,
    pitch: gpui::Entity<TextInput>,
    intonation: gpui::Entity<TextInput>,
    volume: gpui::Entity<TextInput>,
    timing: [gpui::Entity<TextInput>; 4],
    morphing: [gpui::Entity<TextInput>; 2],
}

impl CaptionVoiceEdit {
    fn base_style(&self, cx: &App) -> Option<u32> {
        let value = self.style.read(cx).text().trim();
        if value.is_empty() { Some(self.default_style) } else { normalize_number(value).parse().ok() }
    }

    fn changed(&self, project: &Project, caption_id: u64, cx: &App) -> bool {
        let Some(line) = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.id == self.id).and_then(|clip| clip.voice.as_ref()) else { return true };
        let Some(caption) = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.id == caption_id) else { return true };
        let reading = dialogue_reading(line, &caption.name);
        let style = self.style.read(cx).text().trim();
        self.timed != self.initial_timed || self.character != line.character
            || self.reading.read(cx).text() != reading || self.tuning(cx) != Ok(line.custom_tuning)
            || if line.custom_style { normalize_number(style).parse() != Ok(line.speaker) } else { !style.is_empty() }
    }

    fn tuning(&self, cx: &App) -> Result<voice::VoiceTuning, &'static str> {
        voice::VoiceTuning::from_fields([&self.speed, &self.pitch, &self.intonation, &self.volume]
            .map(|field| field.read(cx).text()))?
            .with_timing(std::array::from_fn(|i| self.timing[i].read(cx).text()))?
            .with_additional_time(self.timing[3].read(cx).text())?
            .with_morphing(self.morphing.each_ref().map(|field| field.read(cx).text()))
    }
}

struct CaptionEdit {
    clip_id: u64,
    hidden: bool,
    ranges: caption_ranges::Draft,
    range_font: gpui::Entity<TextInput>,
    range_color: gpui::Entity<TextInput>,
    range_color_picker: item_color_editor::Picker,
    range_color_picker_open: bool,
    target: ItemText,
    voice: Option<CaptionVoiceEdit>,
    audition: Option<gpui::Task<()>>,
    generating: bool,
    ripple: bool,
    error: Option<String>,
    focus: FocusHandle,
    lines: Vec<(gpui::Entity<TextInput>, gpui::Subscription)>,
}

impl CaptionEdit {
    fn is_composing(&self, cx: &App) -> bool {
        self.range_font.read(cx).is_composing() || self.range_color.read(cx).is_composing()
            || self.lines.iter().any(|(line, _)| line.read(cx).is_composing())
            || self.voice.as_ref().is_some_and(|voice| [
                &voice.reading, &voice.style, &voice.speed, &voice.pitch, &voice.intonation, &voice.volume,
            ].into_iter().chain(&voice.timing).chain(&voice.morphing).any(|field| field.read(cx).is_composing()))
    }

    fn text(&self, cx: &App) -> String { joined_lines(&self.lines, cx) }
}

fn caption_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut lines = text.split('\n').peekable();
    std::iter::from_fn(move || {
        let line = lines.next()?;
        Some(if lines.peek().is_some() { line.strip_suffix('\r').unwrap_or(line) } else { line })
    }).flat_map(|line| line.split(['\r', '\u{2028}', '\u{2029}']))
}

#[test]
fn caption_lines_keep_blank_lines_and_mixed_line_endings() {
    assert!(caption_lines("ずんだ\r\n\n豆\u{2028}餅\r").eq(["ずんだ", "", "豆", "餅", ""]));
}

fn caption_input(
    text: &str,
    theme: ThemeKind,
    inline: bool,
    window: &Window,
    cx: &mut Context<Gallery>,
) -> (gpui::Entity<TextInput>, gpui::Subscription) {
    let input = cx.new(|cx| TextInput::new(text.to_owned(), theme, cx).with_height(if inline { 22. } else { 26. }));
    let subscription = cx.subscribe_in(&input, window, move |view, _, event, window, cx| {
        let submit = matches!(event, TextInputEvent::Submit);
        if inline { finish_inline_text_edit(view, submit, window, cx); }
        else if submit && let Some(edit) = &mut view.caption_edit
            && let Some(voice) = &edit.voice
            && voice.changed(&view.project, edit.clip_id, cx)
        {
            edit.error = Some("音声設定が変更されています。「音声も再生成」か「字幕のみ適用」を選択してください。".into());
            cx.notify();
        } else { finish_caption_edit(view, submit, window, cx); }
    });
    (input, subscription)
}

enum LineAction { Break, Paste, Backspace, Delete }

fn edit_caption_lines(view: &mut Gallery, action: LineAction, window: &mut Window, cx: &mut Context<Gallery>) {
    let inline = view.inline_text_edit.is_some();
    let lines = if let Some(edit) = &mut view.inline_text_edit {
        &mut edit.lines
    } else if let Some(edit) = &mut view.caption_edit {
        &mut edit.lines
    } else { return };
    let Some(index) = lines.iter().position(|(line, _)| line.read(cx).focus_handle(cx).is_focused(window)) else { return };
    let field = lines[index].0.read(cx);
    if field.is_composing() { return; }
    let selection = field.selection();
    let text = field.text();
    let (focus, caret) = match action {
        LineAction::Backspace | LineAction::Delete => {
            if !selection.is_empty() { return; }
            let left = match action {
                LineAction::Backspace if selection.start == 0 && index > 0 => index - 1,
                LineAction::Delete if selection.end == text.len() && index + 1 < lines.len() => index,
                _ => return,
            };
            let first = lines[left].0.read(cx).text();
            let caret = first.len();
            let joined = format!("{first}{}", lines[left + 1].0.read(cx).text());
            lines[left].0.update(cx, |field, cx| field.set_text(joined, cx));
            drop(lines.remove(left + 1));
            (left, caret)
        }
        LineAction::Break | LineAction::Paste => {
            let clipboard;
            let insert = if matches!(action, LineAction::Paste) {
                let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
                clipboard = value;
                clipboard.as_str()
            } else { "\n" };
            let combined = format!("{}{}{}", &text[..selection.start], insert, &text[selection.end..]);
            let tail_len = text.len() - selection.end;
            let mut parts = caption_lines(&combined);
            let head = parts.next().unwrap();
            lines[index].0.update(cx, |field, cx| field.set_text(head.to_owned(), cx));
            let old_len = lines.len();
            lines.splice(index + 1..index + 1, parts.map(|line| caption_input(line, view.theme, inline, window, cx)));
            let focus = index + (lines.len() - old_len);
            (focus, lines[focus].0.read(cx).text().len() - tail_len)
        }
    };
    lines[focus].0.update(cx, |field, cx| field.set_caret(caret, cx));
    window.focus(&lines[focus].0.read(cx).focus_handle(cx));
    window.prevent_default();
    cx.stop_propagation();
    cx.notify();
}

fn caption_fields(cx: &mut Context<Gallery>) -> gpui::Div {
    div().flex().flex_col()
        .capture_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.key == "enter" && event.keystroke.modifiers.shift {
                edit_caption_lines(view, LineAction::Break, window, cx);
            }
        }))
        .capture_action(cx.listener(|view, _: &text_input::Backspace, window, cx| {
            edit_caption_lines(view, LineAction::Backspace, window, cx);
        }))
        .capture_action(cx.listener(|view, _: &text_input::Delete, window, cx| {
            edit_caption_lines(view, LineAction::Delete, window, cx);
        }))
        .capture_action(cx.listener(|view, _: &text_input::Paste, window, cx| {
            edit_caption_lines(view, LineAction::Paste, window, cx);
        }))
}

fn link_selected_dialogue(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, voice)) = selected_clip_in_project(view) else { return };
    let Some(edit) = clip_selection::link_dialogue(&view.project, voice) else {
        view.status = "同じ範囲の未グループの字幕と、重複やロックのない立ち絵を確認してください";
        cx.notify();
        return;
    };
    if view.history.execute(&mut view.project, edit).is_ok() {
        view.status = "セリフをグループ化しました（Ctrl+Z で元に戻す）";
        schedule_autosave(view, cx);
    } else {
        view.status = "セリフをグループ化できませんでした";
    }
    cx.notify();
}

fn caption_edit_label(view: &Gallery) -> Option<&'static str> {
    let (_, clip) = selected_clip_in_project(view)?;
    if regenerate::editor_pair(&view.project, clip).is_some() { return Some("セリフを編集…"); }
    clip.is_caption().then_some("テキストを編集…")
}

fn focus_item_text_edit(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !view.inspector_visible {
        EditorPane::Inspector.set_visible(view, true, cx);
    }
    begin_item_text_edit(view, ItemText::Caption, window, cx);
}

fn begin_item_text_edit(view: &mut Gallery, target: ItemText, window: &mut Window, cx: &mut Context<Gallery>) {
    finish_inline_text_edit(view, true, window, cx);
    if view.inline_text_edit.is_some() { return; }
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    let pair = if matches!(target, ItemText::Caption) {
        regenerate::editor_pair(&view.project, clip)
    } else { None };
    let clip = pair.map_or(clip, |(_, caption)| caption);
    let text = match target {
        ItemText::EffectRemark(index) if view.effects_edit.is_some() => effect_editor::remark(view, index).map(Into::into),
        _ => target.value(clip, view.transition_effect_side),
    };
    let Some(text) = text else { return };
    let lines: Vec<_> = caption_lines(&text).map(|text| caption_input(text, view.theme, false, window, cx)).collect();
    window.focus(&lines[0].0.read(cx).focus_handle(cx));
    let voice = pair.and_then(|(c, _)| c.voice.as_ref().map(|line| {
        let reading = dialogue_reading(line, &clip.name).into_owned();
        let profile = view.project.voice_characters.get(&line.character);
        let source = profile.map_or(&line.source, document::VoiceProfile::source);
        let tuning = if source == &line.source { line.custom_tuning } else { Default::default() };
        let mut input = |value: Option<f32>| cx.new(|cx| TextInput::new(
            value.map_or_else(String::new, |value| value.to_string()), view.theme, cx,
        ).with_height(22.));
        let timed = line.timed_duration.is_some() || c.source_start_frame != 0
            || c.playback != Default::default() || c.source.is_none();
        CaptionVoiceEdit {
            id: c.id,
            character: line.character.clone(),
            choosing_character: false,
            initial_timed: timed,
            timed,
            speed: input(tuning.speed),
            pitch: input(tuning.pitch),
            intonation: input(tuning.intonation),
            volume: input(tuning.volume),
            timing: [tuning.pre_phoneme_length, tuning.post_phoneme_length, tuning.pause_length_scale, tuning.additional_time].map(input),
            source: source.clone(),
            default_style: profile.map_or(line.speaker, |p| p.settings().0),
            styles: Vec::new(),
            morph_base: None,
            loading_styles: None,
            style: cx.new(|cx| TextInput::new(
                if line.custom_style && source == &line.source { line.speaker.to_string() } else { String::new() }, view.theme, cx,
            ).with_height(22.)),
            morphing: [
                cx.new(|cx| TextInput::new(tuning.morphing_style_id.map_or_else(String::new, |v| v.to_string()), view.theme, cx).with_height(22.)),
                cx.new(|cx| TextInput::new(tuning.morphing_rate.map_or_else(String::new, |v| v.to_string()), view.theme, cx).with_height(22.)),
            ],
            reading: cx.new(|cx| TextInput::new(reading, view.theme, cx)),
        }
    }));
    let range_font = cx.new(|cx| TextInput::new(String::new(), view.theme, cx));
    let range_color = cx.new(|cx| TextInput::new("#FFFFFFFF", view.theme, cx));
    let range_color_picker = item_color_editor::Picker::new(&range_color, cx);
    view.caption_edit = Some(CaptionEdit {
        hidden: clip.hidden,
        ranges: caption_ranges::Draft::new(&text, &clip.decorations),
        range_font, range_color, range_color_picker, range_color_picker_open: false,
        clip_id: clip.id, target, voice, audition: None, generating: false, ripple: false, error: None, focus: cx.focus_handle(), lines,
    });
    view.editing = None;
    view.dialogue_menu_open = false;
    cx.notify();
}

fn reset_dialogue_reading(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) -> bool {
    let Some(edit) = &mut view.caption_edit else { return false };
    if edit.generating || edit.is_composing(cx) { return false; }
    let Some(voice) = &edit.voice else { return false };
    voice.reading.update(cx, |input, cx| input.set_text("", cx));
    edit.error = None;
    window.focus(&voice.reading.read(cx).focus_handle(cx));
    cx.notify();
    true
}

fn finish_caption_edit(view: &mut Gallery, apply: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    if apply && view.caption_edit.as_ref().is_some_and(|edit| edit.generating || edit.is_composing(cx)) { return; }
    let Some(edit) = view.caption_edit.take() else { return };
    if apply { apply_item_text(view, edit.target, edit.clip_id, &edit.lines, Some((&edit.ranges, edit.hidden)), cx); }
    window.focus(view.effects_edit.as_ref().map_or(&view.focus_handle, |edit| &edit.focus));
    cx.notify();
}

fn apply_item_text(view: &mut Gallery, target: ItemText, clip_id: u64,
    lines: &[(gpui::Entity<TextInput>, gpui::Subscription)], ranges: Option<(&caption_ranges::Draft, bool)>, cx: &mut Context<Gallery>) -> bool {
    let old = match target {
        ItemText::EffectRemark(index) if view.effects_edit.is_some() => effect_editor::remark(view, index).map(Into::into),
        _ => view.project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.id == clip_id).and_then(|clip| target.value(clip, view.transition_effect_side)),
    };
    let Some(old) = old else { return true };
    let unchanged = caption_lines(&old).eq(lines.iter().map(|(line, _)| line.read(cx).text()));
    if unchanged && (!matches!(target, ItemText::Caption) || ranges.is_none()) { return true; }
    let text = if unchanged { old.into_owned() } else { joined_lines(lines, cx) };
    let command = match target {
        ItemText::Caption => {
            let change = if let Some((draft, hidden)) = ranges {
                let ranges = draft.finish(&text);
                if unchanged && view.project.tracks.iter().flat_map(|track| &track.clips)
                    .any(|clip| clip.id == clip_id && clip.hidden == hidden && clip.decorations == ranges) { return true; }
                document::ItemReplacement::RichText(text, ranges, hidden)
            } else { document::ItemReplacement::Text(text) };
            EditCommand::ReplaceItemFields { changes: vec![(clip_id, change)] }
        }
        ItemText::Remark => EditCommand::SetClipRemark { clip_id, remark: text },
        ItemText::EffectRemark(index) if view.effects_edit.is_some() => {
            effect_editor::set_remark(view, index, text);
            return true;
        }
        ItemText::EffectRemark(index) | ItemText::EffectColor(index) | ItemText::EffectText(index) | ItemText::EffectColor2(index) => {
            let Some(clip) = view.project.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == clip_id) else { return true };
            let mut effects = clip.effect_stack(view.transition_effect_side).clone();
            let effect = &mut effects[index];
            if matches!(target, ItemText::EffectText(_)) {
                let ClipEffect::Standard(e) = effect.base_mut() else { return false };
                e.text = text;
            } else if matches!(target, ItemText::EffectColor(_) | ItemText::EffectColor2(_)) {
                let Some(color) = ymmp::parse_argb_hex(text.trim()) else {
                    view.status = "色は #RRGGBB または #AARRGGBB で指定してください（Escでキャンセル）";
                    return false;
                };
                if matches!(target, ItemText::EffectColor2(_)) {
                    let ClipEffect::Standard(e) = effect.base_mut() else { return false };
                    e.color2 = Some(color);
                } else { effect_editor::set_color(effect, color); }
            } else {
                *effect = effect.configured().clone().with_options(effect.enabled(), text);
            }
            clip.effect_command(view.transition_effect_side, effects)
        }
    };
    if view.history.execute(&mut view.project, command).is_ok() {
        view.status = "入力内容を適用しました";
        schedule_autosave(view, cx);
        true
    } else {
        view.status = "入力内容を適用できませんでした";
        false
    }
}

fn inline_target<'a>(project: &'a Project, clip: &'a Clip, target: ItemText) -> Option<&'a Clip> {
    if target == ItemText::Caption && clip.voice.is_some() {
        return regenerate::editor_pair(project, clip).map(|(_, caption)| caption);
    }
    Some(clip)
}

fn begin_inline_text_edit(view: &mut Gallery, target: ItemText, index: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, owner)) = selected_clip_in_project(view) else { return };
    let owner_id = owner.id;
    let Some(clip) = inline_target(&view.project, owner, target) else { return };
    let clip_id = clip.id;
    let Some(text) = target.value(clip, view.transition_effect_side) else { return };
    let lines: Vec<_> = caption_lines(&text).map(|text| caption_input(text, view.theme, true, window, cx)).collect();
    window.focus(&lines[index].0.read(cx).focus_handle(cx));
    view.inline_text_edit = Some(InlineTextEdit { owner_id, clip_id, target, lines });
    cx.notify();
}

fn finish_inline_text_edit(view: &mut Gallery, apply: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    if apply && view.inline_text_edit.as_ref().is_some_and(|edit| edit.is_composing(cx)) {
        return;
    }
    let Some(edit) = view.inline_text_edit.take() else { return };
    if apply && !apply_item_text(view, edit.target, edit.clip_id, &edit.lines, None, cx)
        && view.selected_clip == Some(edit.owner_id)
    {
        window.focus(&edit.lines[0].0.read(cx).focus_handle(cx));
        view.inline_text_edit = Some(edit);
    } else if edit.lines.iter().any(|(line, _)| line.read(cx).focus_handle(cx).is_focused(window)) {
        window.focus(&view.focus_handle);
    }
    cx.notify();
}

fn item_text_property(view: &Gallery, target: ItemText, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let selected = selected_clip_in_project(view);
    let linked = target == ItemText::Caption && selected.is_some_and(|(_, clip)| clip.voice.is_some());
    let text = selected.and_then(|(_, clip)| inline_target(&view.project, clip, target))
        .and_then(|clip| target.value(clip, view.transition_effect_side));
    let (label, id) = match target {
        ItemText::Caption if linked => ("字幕のみ", "edit-caption"),
        ItemText::Caption => ("テキスト", "edit-caption"),
        ItemText::Remark => ("備考", "edit-clip-remark"),
        ItemText::EffectRemark(_) => ("備考", "edit-effect-remark"),
        ItemText::EffectColor(_) => ("色", "edit-effect-color"),
        ItemText::EffectColor2(_) => ("終了色", "edit-effect-color2"),
        ItemText::EffectText(_) => ("データ", "edit-effect-data"),
    };
    let clip_id = selected.map(|(_, clip)| clip.id);
    let inline = view.inline_text_edit.as_ref().filter(|edit| Some(edit.owner_id) == clip_id && edit.target == target);
    let fields = if inline.is_some() { caption_fields(cx) } else { div().flex().flex_col() }
        .gap(px(2.)).flex_1().min_w(px(0.));
    inspector_row().h_auto().min_h(px(INSPECTOR_ROW_HEIGHT))
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child(label))
        .child(div().w(px(12.)))
        .child(if let Some(edit) = inline {
            fields.on_mouse_down_out(cx.listener(|view, _, window, cx| {
                if view.inline_text_edit.as_ref().is_some_and(|edit|
                    edit.lines.iter().any(|(line, _)| line.read(cx).context_menu_open())) { return; }
                finish_inline_text_edit(view, true, window, cx);
                if view.inline_text_edit.is_some() { window.prevent_default(); cx.stop_propagation(); }
            }))
                .children(edit.lines.iter().map(|(line, _)| line.clone()))
        } else {
            fields.children(caption_lines(text.as_deref().unwrap_or("—")).enumerate().map(|(index, line)| {
                controls::text_box(line.to_owned(), palette.theme())
                    .h(px(22.)).overflow_hidden().text_size(px(11.)).cursor_text()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, window, cx| {
                        begin_inline_text_edit(view, target, index, window, cx);
                        cx.stop_propagation();
                    }))
            }))
        })
        .when_some(match target {
            ItemText::EffectColor(index) => selected.and_then(|(_, clip)| clip.effect_stack(view.transition_effect_side).get(index).and_then(effect_editor::color)),
            ItemText::EffectColor2(index) => selected.and_then(|(_, clip)| match clip.effect_stack(view.transition_effect_side).get(index)?.base() {
                ClipEffect::Standard(data) => data.color2, _ => None,
            }),
            _ => None,
        }, |row, color| row.child(div().id(("effect-color-swatch", usize::from(matches!(target, ItemText::EffectColor2(_)))))
            .ml(px(6.)).w(px(44.)).h(px(20.)).border_1().border_color(palette.border).bg(rgba(color.rotate_left(8))).cursor_pointer()
            .on_click(cx.listener(move |view, _, window, cx| {
                let (index, slot) = match target {
                    ItemText::EffectColor(index) => (index, item_color_editor::Slot::First),
                    ItemText::EffectColor2(index) => (index, item_color_editor::Slot::Last),
                    _ => return,
                };
                item_color_editor::open_color(view, item_color_editor::Target::Effect(index, slot), color, window, cx);
            }))))
        .when(!linked && text.is_some() && !matches!(target, ItemText::EffectColor(_) | ItemText::EffectColor2(_)), |row| {
            row.child(div().w(px(6.)))
                .child(file_button("編集…", id, palette, cx.listener(move |view, _, window, cx| {
                    begin_item_text_edit(view, target, window, cx);
                })))
        })
}

fn caption_dialog(edit: &CaptionEdit, project: &Project, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    div().absolute().inset_0().occlude().bg(rgba(0x00000050))
        .flex().items_center().justify_center().p(px(12.))
        .child(popup::movable(div().id("caption-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(510.)).max_w_full().max_h_full().overflow_y_scroll().bg(palette.surface)
            .border_1().border_color(palette.border).shadow_sm()
            .child(controls::pane_header(match edit.target {
                ItemText::Caption if edit.voice.is_some() => "セリフを編集",
                ItemText::Caption => "テキストクリップを編集",
                ItemText::Remark => "備考を編集",
                ItemText::EffectRemark(_) => "エフェクトの備考を編集",
                ItemText::EffectColor(_) => "エフェクトの色を編集",
                ItemText::EffectColor2(_) => "終了色を編集",
                ItemText::EffectText(_) => "エフェクトのデータを編集",
            }, palette.theme()))
            .when(edit.generating, |panel| panel.child(div().p(px(12.)).child("音声を再生成中…")))
            .when(!edit.generating && matches!(edit.target, ItemText::Caption), |panel| panel.child(caption_ranges::toolbar(edit, palette, cx)))
            .when(!edit.generating, |panel| panel.child(caption_fields(cx).id("caption-lines").gap(px(5.)).p(px(12.)).max_h(px(270.))
                .overflow_y_scroll()
                .children(edit.lines.iter().enumerate().map(|(index, (line, _))| {
                    div().id(("caption-line", line.entity_id())).flex().items_center().gap(px(6.)).flex_shrink_0()
                        .child(div().w(px(24.)).text_right().text_size(px(10.)).child((index + 1).to_string()))
                        .child(line.clone())
                        .when(edit.lines.len() > 1, |row| row.child(file_button(
                            "行を削除", "remove-caption-line", palette,
                            cx.listener(move |view, _, window, cx| {
                                let Some(edit) = view.caption_edit.as_mut() else { return };
                                drop(edit.lines.remove(index));
                                let next = &edit.lines[index.min(edit.lines.len() - 1)].0;
                                window.focus(&next.read(cx).focus_handle(cx));
                                cx.notify();
                            }),
                        )))
                }))))
            .when_some(edit.voice.as_ref().filter(|_| !edit.generating), |panel, voice| panel.child(div().px(px(12.)).pb(px(8.)).text_size(px(12.))
                .capture_action(cx.listener(|view, _: &text_input::Submit, window, cx| {
                    cx.stop_propagation();
                    dialogue::regenerate_caption(view, window, cx);
                }))
                .capture_action(cx.listener(|view, _: &text_input::Cancel, window, cx| {
                    cx.stop_propagation();
                    if view.caption_edit.as_ref().is_some_and(|edit| !edit.is_composing(cx)) {
                        finish_caption_edit(view, false, window, cx);
                    }
                }))
                .child(dialogue::character_picker(voice, project, palette, cx))
                .child(div().flex().items_center().gap(px(6.)).pb(px(8.))
                    .child("読み").child(div().flex_1().min_w_0().child(voice.reading.clone()))
                    .child(file_button("字幕から読み直す", "reset-dialogue-reading", palette,
                        cx.listener(|view, _, window, cx| { reset_dialogue_reading(view, window, cx); })))
                    .child(file_button(if edit.audition.is_some() { "停止" } else { "試聴" },
                        "audition-dialogue", palette, cx.listener(dialogue::audition_caption))))
                .child(div().flex().items_center().gap(px(5.)).pb(px(8.)).text_size(px(10.))
                    .children([
                        ("話速", &voice.speed),
                        ("音高", &voice.pitch),
                        ("抑揚", &voice.intonation),
                        ("音量", &voice.volume),
                    ].into_iter().enumerate().map(|(index, (label, input))| {
                        let (min, max, step) = match index {
                            0 => (0.5, 2., 0.1),
                            1 => (-0.15, 0.15, 0.01),
                            _ => (0., 2., 0.1),
                        };
                        div().flex_1().min_w_0().flex().items_center().gap(px(3.))
                            .child(label).child(div().min_w_0().flex_1().child(input.clone())
                                .on_scroll_wheel(crate::wheel::field(cx, input, min, max, step)))
                    })))
                .child(div().flex().items_center().gap(px(5.)).pb(px(8.)).text_size(px(10.))
                    .children(["前の無音（秒）", "後の無音（秒）", "間の倍率", "余韻（秒）"].into_iter().zip(&voice.timing)
                        .enumerate().map(|(index, (label, input))| {
                            let (min, max, step) = match index {
                                0 | 1 => (0., 1.5, 0.1),
                                2 => (0., 100., 0.1),
                                _ => (-100_000., 100_000., 0.1),
                            };
                            div().flex_1().min_w_0().flex().items_center().gap(px(3.))
                                .child(label).child(div().min_w_0().flex_1().child(input.clone())
                                    .on_scroll_wheel(crate::wheel::field(cx, input, min, max, step)))
                        })))
                .child(div().flex().items_center().gap(px(5.)).pb(px(8.)).text_size(px(10.))
                    .child(format!("スタイルID（既定 {}）", voice.default_style))
                    .child(div().w(px(75.)).child(voice.style.clone())
                        .on_scroll_wheel(crate::wheel::field(cx, &voice.style, 0., u32::MAX as f64, 1.)))
                    .child(file_button(if voice.morph_base.is_none() && voice.loading_styles.is_some() { "取得中…" }
                        else if voice.morph_base.is_some() || voice.styles.is_empty() { "名前から選択…" } else { "一覧を閉じる" },
                        "voice-style-list", palette, cx.listener(|view, _, _, cx| dialogue::toggle_styles(view, false, cx))))
                    .child(file_button("既定に戻す", "voice-style-reset", palette,
                        cx.listener(|view, _, window, cx| dialogue::select_style(view, false, String::new(), window, cx)))))
                .when(voice.source.is_default(), |panel| panel.child(div().flex().items_center().gap(px(5.)).pb(px(8.)).text_size(px(10.))
                    .child("モーフィング先ID")
                    .child(div().flex_1().min_w_0().child(voice.morphing[0].clone())
                        .on_scroll_wheel(crate::wheel::field(cx, &voice.morphing[0], -1., i32::MAX as f64, 1.)))
                    .child(file_button(if voice.morph_base.is_some() && voice.loading_styles.is_some() { "取得中…" }
                        else if voice.morph_base.is_none() || voice.styles.is_empty() { "名前から選択…" } else { "一覧を閉じる" },
                        "voice-morph-list", palette, cx.listener(|view, _, _, cx| dialogue::toggle_styles(view, true, cx))))
                    .child(file_button("無効", "voice-morph-disable", palette,
                        cx.listener(|view, _, window, cx| dialogue::select_style(view, true, "-1".into(), window, cx))))
                    .child("割合（％）").child(div().flex_1().min_w_0().child(voice.morphing[1].clone())
                        .on_scroll_wheel(crate::wheel::field(cx, &voice.morphing[1], 0., 100., 1.)))))
                .when(!voice.styles.is_empty(), |panel| {
                    let morphing = voice.morph_base.is_some();
                    let current = if morphing {
                        normalize_number(voice.morphing[0].read(cx).text().trim()).parse::<u32>().ok()
                    } else { voice.base_style(cx) };
                    panel.child(controls::combo_box_popup(palette.theme()).id("voice-style-options").max_h(px(132.)).overflow_y_scroll()
                        .children(voice.styles.iter().map(|&(id, ref label)| {
                            let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
                                dialogue::select_style(view, morphing, id.to_string(), window, cx);
                            }));
                            controls::combo_box_option(("voice-style", id as usize), label.clone(), Some(id) == current, palette.theme())
                                .flex_shrink_0().focusable().tab_stop(true)
                                .focus(|style| style.border_color(palette.foreground))
                                .on_click(button_click_handler(choose.clone())).on_key_down(button_key_handler(choose))
                        })))
                })
                .child(div().pb(px(6.)).text_size(px(10.)).child("読みが空欄なら字幕と辞書を使用。音声設定の空欄はキャラクター設定を使用。Enterで再生成"))
                .child(dialog_checkbox("dialogue-caption-visible", "字幕を表示", !edit.hidden, palette,
                    cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.caption_edit { edit.hidden = !edit.hidden; cx.notify(); }
                    })))
                .child(dialog_checkbox("retake-fixed-length", "字幕の長さを固定", voice.timed, palette,
                    cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.caption_edit
                            && let Some(voice) = &mut edit.voice {
                            voice.timed = !voice.timed;
                            cx.notify();
                        }
                    })))
                .when(voice.timed, |panel| panel.child("再生成しても元の字幕の開始・終了時刻を維持します。"))
                .when(!voice.timed, |panel| panel.child(dialog_checkbox("retake-ripple", "音声の再生成時に全レイヤーの後続アイテムをずらす", edit.ripple,
                    palette, cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.caption_edit { edit.ripple = !edit.ripple; cx.notify(); }
                    }))))))
            .when_some(edit.error.as_ref(), |panel, error| panel.child(div().id("regeneration-error")
                .max_h(px(100.)).overflow_y_scroll().px(px(12.)).pb(px(8.)).text_size(px(12.)).child(error.clone())))
            .child(div().flex().gap(px(6.)).px(px(12.)).pb(px(12.))
                .when(!edit.generating, |row| row.child(file_button("行を追加", "add-caption-line", palette, cx.listener(|view, _, window, cx| {
                    if let Some(edit) = &mut view.caption_edit {
                        let line = caption_input("", view.theme, false, window, cx);
                        window.focus(&line.0.read(cx).focus_handle(cx));
                        edit.lines.push(line);
                        cx.notify();
                    }
                }))))
                .child(div().flex_1())
                .child(file_button("キャンセル", "cancel-caption", palette, cx.listener(|view, _, window, cx| {
                    finish_caption_edit(view, false, window, cx);
                })))
                .when(!edit.generating, |row| row
                    .when(edit.voice.is_some(), |row| row.child(file_button("音声も再生成", "regenerate-dialogue",
                        palette, cx.listener(|view, _, window, cx| dialogue::regenerate_caption(view, window, cx)))))
                    .child(file_button(if edit.voice.is_some() { "字幕のみ適用" } else { "適用" },
                        "apply-caption", palette, cx.listener(|view, _, window, cx| {
                            finish_caption_edit(view, true, window, cx);
                        })))))))
}

fn section_title(title: &'static str) -> impl IntoElement {
    div()
        .h(px(22.))
        .flex()
        .items_center()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::BOLD)
        .child(title)
}

fn preview_canvas(view_width: f32, view_height: f32, width: u32, height: u32, scale: Option<f32>) -> (f32, f32, f32) {
    let (width, height) = (width as f32, height as f32);
    let scale = scale.unwrap_or_else(|| (view_width / width).min(view_height / height));
    (width * scale, height * scale, scale)
}

#[test]
fn preview_canvas_fits_landscape_and_portrait_and_supports_zoom() {
    let (width, height, zoom) = preview_canvas(880., 360., 1920, 1080, None);
    assert!((width - 640.).abs() < 0.01 && (height - 360.).abs() < 0.01);
    assert_eq!((zoom * 100.).round(), 33.);
    assert_eq!(preview_canvas(320., 640., 1080, 1920, None).1.round(), 569.);
    assert_eq!(preview_canvas(320., 640., 1080, 1920, Some(0.5)), (540., 960., 0.5));
    assert_eq!(preview_canvas(880., 360., 1080, 1920, Some(0.5)), (540., 960., 0.5));
}

fn preview_pan_limit(
    canvas: gpui::Size<gpui::Pixels>,
    viewport: gpui::Size<gpui::Pixels>,
) -> gpui::Point<gpui::Pixels> {
    gpui::point((canvas.width - viewport.width).max(px(0.)) / 2.,
        (canvas.height - viewport.height).max(px(0.)) / 2.)
}

fn anchored_preview_pan(
    pan: gpui::Point<gpui::Pixels>,
    cursor: gpui::Point<gpui::Pixels>,
    ratio: f32,
) -> gpui::Point<gpui::Pixels> {
    gpui::point(cursor.x - (cursor.x - pan.x) * ratio, cursor.y - (cursor.y - pan.y) * ratio)
}

fn scroll_preview(
    event: &gpui::ScrollWheelEvent, bounds: gpui::Bounds<gpui::Pixels>,
    (width, height): (u32, u32), max_zoom: f32,
    zoom: &mut Option<f32>, pan: &mut gpui::Point<gpui::Pixels>,
) -> bool {
    let (width, height) = (width as f32, height as f32);
    let fit = (f32::from(bounds.size.width) / width).min(f32::from(bounds.size.height) / height);
    let scale = zoom.unwrap_or(fit);
    let limit = |s| preview_pan_limit(gpui::size(px(width * s), px(height * s)), bounds.size);
    let current = clamp_preview_pan(*pan, limit(scale));
    if wheel::modified(event) {
        let next = (scale * 1.2_f32.powf(wheel::zoom(event))).clamp(fit.min(scale), fit.max(max_zoom));
        if next == scale { return false; }
        *pan = clamp_preview_pan(anchored_preview_pan(current, event.position - bounds.center(), next / scale), limit(next));
        *zoom = (next != fit).then_some(next);
    } else if let Some(delta) = wheel::pixels(event.delta) {
        let next = clamp_preview_pan(current + delta, limit(scale));
        if next == current { return false; }
        *pan = next;
    } else { return false; }
    true
}

fn preview_zoom_wheel(view: gpui::WeakEntity<Gallery>) -> impl IntoElement {
    gpui::canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &gpui::ScrollWheelEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) { return; }
                let _ = view.update(cx, |view, cx| {
                    if view.open_menu.is_some() || popup::has_modal(view) || view.preview_position_drag.is_some() { return; }
                    if scroll_preview(event, hitbox.bounds, (view.project.width, view.project.height),
                        MAX_PREVIEW_ZOOM, &mut view.preview_zoom, &mut view.preview_pan) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                });
            });
        },
    ).absolute().inset_0()
}

#[test]
fn preview_trackpad_moves_both_axes_only_when_enlarged() {
    let bounds = gpui::Bounds::new(gpui::point(px(0.), px(24.)), gpui::size(px(640.), px(360.)));
    let mut zoom = None;
    let mut pan = gpui::Point::default();
    let mut event = gpui::ScrollWheelEvent {
        position: bounds.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(px(3.), px(-2.))), ..Default::default()
    };
    assert!(!scroll_preview(&event, bounds, (640, 360), 8., &mut zoom, &mut pan));
    zoom = Some(2.);
    assert!(scroll_preview(&event, bounds, (640, 360), 8., &mut zoom, &mut pan));
    assert_eq!(pan, gpui::point(px(3.), px(-2.)));
    event.modifiers.control = true;
    event.delta = gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(1.)));
    assert!(scroll_preview(&event, bounds, (640, 360), 8., &mut zoom, &mut pan));
    assert!(zoom.is_some_and(|scale| scale > 2. && scale < 2.4));
}

#[test]
fn preview_zoom_keeps_the_same_canvas_point_under_the_cursor() {
    let cursor = gpui::point(px(160.), px(-90.));
    let pan = gpui::point(px(30.), px(40.));
    let next = anchored_preview_pan(pan, cursor, 1.5);
    assert_eq!(next, gpui::point(px(-35.), px(105.)));
    assert_eq!(anchored_preview_pan(next, cursor, 2. / 3.), pan);
}

fn clamp_preview_pan(
    offset: gpui::Point<gpui::Pixels>,
    limit: gpui::Point<gpui::Pixels>,
) -> gpui::Point<gpui::Pixels> {
    gpui::point(offset.x.clamp(-limit.x, limit.x), offset.y.clamp(-limit.y, limit.y))
}

#[test]
fn preview_pan_stops_at_the_canvas_edge_on_each_axis() {
    let limit = gpui::point(px(100.), px(75.));
    assert_eq!(clamp_preview_pan(gpui::point(px(250.), px(-200.)), limit), gpui::point(px(100.), px(-75.)));
    assert_eq!(clamp_preview_pan(gpui::point(px(40.), px(50.)), gpui::point(px(0.), px(75.))),
        gpui::point(px(0.), px(50.)));
}

fn editor_combo_popup(
    bounds: gpui::Bounds<gpui::Pixels>, window_height: f32, min_width: f32, rows: usize, theme: ThemeKind,
    items: impl IntoIterator<Item = gpui::Stateful<gpui::Div>>,
) -> impl IntoElement {
    combo_panel(bounds, window_height, min_width, (rows as f32 * 23. + 2.).min(200.), theme,
        div().id("combo-choices").flex().flex_col().min_h_0().overflow_y_scroll().children(items))
}

fn combo_panel(bounds: gpui::Bounds<gpui::Pixels>, window_height: f32, min_width: f32, preferred: f32,
    theme: ThemeKind, content: impl IntoElement) -> impl IntoElement {
    let above = (f32::from(bounds.top()) - dock::WINDOW_CHROME - 2.).max(0.);
    let below = (window_height - 26. - f32::from(bounds.bottom())).max(0.);
    let (anchor, y, room) = if below < preferred && above > below {
        (gpui::Corner::BottomLeft, bounds.top(), above)
    } else {
        (gpui::Corner::TopLeft, bounds.bottom(), below)
    };
    gpui::anchored().anchor(anchor).position(gpui::point(bounds.left(), y)).snap_to_window()
        .child(controls::combo_box_popup(theme).id("editor-combo-popup")
            .w(bounds.size.width.max(px(min_width))).max_h(px(preferred.min(room.max(25.))))
            .child(content))
}

fn preview_zoom_menu(view: &Gallery, bounds: gpui::Bounds<gpui::Pixels>, window_height: f32, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let items = [("フィット", None), ("50%", Some(0.5)), ("75%", Some(0.75)), ("100%", Some(1.)),
        ("150%", Some(1.5)), ("200%", Some(2.)), ("400%", Some(4.)), ("800%", Some(8.))];
    editor_combo_popup(bounds, window_height, 88., items.len(), theme, items.map(|(label, scale)| {
        editor_menu_command(label, None, view.preview_zoom == scale, true, theme, cx,
            move |view, _, _| {
                view.preview_zoom = scale;
                if scale.is_none() { view.preview_pan = gpui::Point::default(); }
            })
            .when(view.preview_zoom == scale, |item| item.track_focus(&view.edit_pane_focus))
    }))
}

fn speed_label(speed: u16) -> &'static str {
    playback_clock::PREVIEW_SPEEDS.iter().find(|&&(rate, _)| rate == speed)
        .map_or("×1.0", |&(_, label)| label)
}

fn set_preview_speed(view: &mut Gallery, speed: u16, cx: &mut Context<Gallery>) {
    if view.preview_speed != speed {
        view.preview_speed = speed;
        save_workspace(view);
        restart_playback_from_cursor(view, cx);
    }
}

fn preview_speed_menu(view: &Gallery, bounds: gpui::Bounds<gpui::Pixels>, window_height: f32, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let items = playback_clock::PREVIEW_SPEEDS;
    editor_combo_popup(bounds, window_height, 88., items.len(), theme, items.map(|(speed, label)| {
        editor_menu_command(label, None, view.preview_speed == speed, true, theme, cx,
            move |view, _, cx| set_preview_speed(view, speed, cx))
            .when(view.preview_speed == speed, |item| item.track_focus(&view.edit_pane_focus))
    }))
}

fn editor_combo_trigger(
    id: &'static str, label: impl Into<SharedString>, theme: ThemeKind, expanded: bool,
    menu: impl Fn(gpui::Bounds<gpui::Pixels>) -> EditorMenu + 'static, cx: &Context<Gallery>,
) -> gpui::Stateful<gpui::Div> {
    let bounds = Rc::new(std::cell::Cell::new(None));
    let measured = bounds.clone();
    let toggle: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
        if let Some(bounds) = measured.get() {
            view.toggle_menu(menu(bounds), window, cx);
        }
    }));
    controls::combo_box_trigger(id, label, theme, expanded).relative()
        .child(gpui::canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {}).absolute().inset_0())
        .on_click(button_click_handler(toggle.clone()))
        .on_key_down(button_key_handler(toggle))
}

fn icon_combo_trigger(
    id: &'static str, icon: Icon, palette: Palette, expanded: bool,
    menu: impl Fn(gpui::Bounds<gpui::Pixels>) -> EditorMenu + 'static, cx: &Context<Gallery>,
) -> gpui::Stateful<gpui::Div> {
    editor_combo_trigger(id, "", palette.theme(), expanded, menu, cx)
        .px_0().flex_shrink_0()
        .child(icon.view(palette.foreground).absolute().left(px(2.)).top(px(1.)))
}

fn preview_percent(text: &str, fit: f32) -> Option<f32> {
    let text = text.trim();
    let percent = input_number(text.strip_suffix(['%', '％']).unwrap_or(text))?;
    Some((percent / 100.).clamp(fit, fit.max(MAX_PREVIEW_ZOOM)))
}

#[test]
fn preview_zoom_numeric_entry_accepts_fraction_and_rejects_nonfinite_values() {
    assert_eq!(preview_percent(" 125.5 % ", 0.5), Some(1.255));
    assert_eq!(preview_percent(" １２５．５％ ", 0.5), Some(1.255));
    assert_eq!(preview_percent("100%%", 0.5), None);
    assert_eq!(preview_percent("20", 0.5), Some(0.5));
    assert_eq!(preview_percent("900%", 0.5), Some(9.));
    assert_eq!(preview_percent("900%", 10.), Some(10.));
    assert_eq!(preview_percent("99999%", 0.5), Some(MAX_PREVIEW_ZOOM));
    assert_eq!(preview_percent("NaN", 0.5), None);
    assert_eq!(preview_percent("inf", 0.5), None);
    assert_eq!(preview_percent("200%abc", 0.5), None);
}

fn finish_preview_zoom_input(view: &mut Gallery, apply: bool, window: &Window, cx: &mut Context<Gallery>) {
    let Some((input, _, _)) = &view.preview_zoom_input else { return };
    let input = input.read(cx);
    if apply && !input.is_composing() {
        let (width, height) = view.preview_size();
        let (_, _, fit) = preview_canvas(width, height, view.project.width, view.project.height, None);
        if let Some(scale) = preview_percent(input.text(), fit) {
            view.preview_zoom = (scale != fit).then_some(scale);
            if scale == fit { view.preview_pan = gpui::Point::default(); }
            view.status = "プレビュー倍率を変更しました";
        } else {
            view.status = "プレビュー倍率は数値で入力してください（例：125%）";
            if input.focus_handle(cx).is_focused(window) {
                cx.notify();
                return;
            }
        }
    }
    view.preview_zoom_input = None;
    cx.notify();
}

fn preview_zoom_control(view: &Gallery, canvas_zoom: f32, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let expanded = matches!(view.open_menu, Some(EditorMenu::PreviewZoom(_)));
    let label = format!("{:.0}%", canvas_zoom * 100.);
    let edit: Rc<ButtonAction> = Rc::new(cx.listener({
        let label = label.clone();
        move |view, _, window, cx| {
            let input = cx.new(|cx| TextInput::new(label.clone(), view.theme, cx).with_height(20.));
            let focus = input.read(cx).focus_handle(cx);
            let submit = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
                finish_preview_zoom_input(view, matches!(event, TextInputEvent::Submit), window, cx);
                if view.preview_zoom_input.is_none() { window.focus(&view.focus_handle); }
            });
            let blur = cx.on_blur(&focus, window, |view, window, cx| finish_preview_zoom_input(view, true, window, cx));
            view.preview_zoom_input = Some((input, submit, blur));
            window.on_next_frame(move |window, _| window.focus(&focus));
            cx.notify();
        }
    }));
    let field = div().absolute().inset_0().right(px(18.)).flex().items_center().occlude();
    let field = if let Some((input, _, _)) = &view.preview_zoom_input {
        field.id("preview-zoom-draft").child(input.clone())
            .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                if view.preview_zoom_input.as_ref().is_some_and(|(input, _, _)| input.read(cx).context_menu_open()) { return; }
                finish_preview_zoom_input(view, true, window, cx);
            }))
    } else {
        field.id("preview-zoom-edit").pl(px(7.)).text_size(px(11.)).cursor_text().child(label)
            .focusable().tab_stop(true).focus(|style| style.border_dashed().border_color(palette.foreground))
            .on_click(button_click_handler(edit.clone())).on_key_down(button_key_handler(edit))
    };
    div().relative().w(px(68.)).flex_shrink_0().h(px(20.))
        .on_scroll_wheel(crate::wheel::number(cx, "preview-zoom-number", |view, delta, _, cx| {
            let (width, height) = view.preview_size();
            let (_, _, fit) = preview_canvas(width, height, view.project.width, view.project.height, None);
            let scale = view.preview_zoom.unwrap_or(fit);
            let next = (scale * 1.1_f32.powf(delta)).clamp(fit, fit.max(MAX_PREVIEW_ZOOM));
            if next != scale {
                view.preview_zoom = (next != fit).then_some(next);
                cx.notify();
            }
        }))
        .child(editor_combo_trigger("preview-zoom-select", "", theme, expanded, EditorMenu::PreviewZoom, cx)
            .size_full().min_w(px(0.)))
        .child(field)
}

fn playback_bar(
    view: &Gallery,
    canvas_zoom: f32,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let (is_playing, repeat_preview) = (view.is_playing, view.repeat_preview);
    let (volume, muted, speed) = (view.preview_volume, view.preview_muted, view.preview_speed);
    let (frame, end_frame) = (view.project.current_frame, export_range::scene_frames(&view.project));
    let speed_menu_open = matches!(view.open_menu, Some(EditorMenu::PreviewSpeed(_)));
    let play = cx.listener(|view, _, window, cx| run_editor_command(view, EditorCommand::PlayPause, window, cx));
    let repeat: Rc<ButtonAction> = Rc::new(cx.listener(|view, _, window, cx| {
        run_editor_command(view, EditorCommand::ToggleRepeat, window, cx);
    }));
    let bar = controls::toolbar(palette.theme()).min_h(px(23.)).h(px(23.)).gap_0().px(px(1.))
        .min_w(px(600.))
        .child(icons::button(
            if is_playing { Icon::Pause } else { Icon::Play },
            if is_playing { "一時停止" } else { "再生" },
            "preview-play", palette, play,
        ))
        .child(icons::button(
            Icon::Stop, "再生を停止", "preview-stop", palette,
            cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::StopPlayback, window, cx)),
        ))
        .child(editor_combo_trigger("preview-speed", speed_label(speed), palette.theme(), speed_menu_open, EditorMenu::PreviewSpeed, cx)
            .on_scroll_wheel(crate::wheel::control(cx, "preview-speed-wheel", |view, delta, _, cx| {
                let rates = playback_clock::PREVIEW_SPEEDS;
                let index = rates.iter().position(|&(rate, _)| rate == view.preview_speed).unwrap_or(0);
                let next = rates[index.saturating_add_signed(delta as isize).clamp(0, rates.len() - 1)].0;
                set_preview_speed(view, next, cx);
            }))
            .w(px(52.)).min_w(px(0.)).h(px(20.)).text_size(px(10.))
            .when(speed != 100, |button| button.text_color(gpui::rgb(if palette.is_dark { 0xff7777 } else { 0xb71c1c })).font_weight(gpui::FontWeight::BOLD)))
        .child(controls::button_with_state("preview-repeat", "", palette.theme(),
            controls::ButtonState { selected: repeat_preview, ..Default::default() })
            .child(Icon::Repeat.view(palette.foreground))
            .w(px(21.)).min_w(px(0.)).h(px(20.)).px(px(0.)).text_size(px(10.))
            .focusable().tab_stop(true)
            .focus(|style| style.border_dashed().border_color(palette.foreground))
            .on_click(button_click_handler(repeat.clone()))
            .on_key_down(button_key_handler(repeat))
            .tooltip(move |_, app| app.new(|_| EditorTooltip {
                text: "リピート再生：停止時に再生開始位置へ戻る".into(), theme: palette.theme(),
            }).into()))
        .child(icon_combo_trigger("preview-control-points", Icon::ControlPoints, palette,
            matches!(view.open_menu, Some(EditorMenu::ControlPoints(_))), EditorMenu::ControlPoints, cx)
            .w(px(32.)).min_w(px(0.)).h(px(20.)).text_size(px(11.))
            .tooltip(move |_, cx| cx.new(|_| EditorTooltip {
                text: "制御点の表示".into(), theme: palette.theme(),
            }).into()))
        .child(icons::button(
            Icon::SeekStart, "先頭フレームへ", "preview-first-frame", palette,
            cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::SeekStart, window, cx)),
        ))
        .child(icons::button(
            Icon::EditPointBackward, "前の編集点へ", "preview-rewind", palette,
            cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::SeekEditPoint { forward: false }, window, cx)),
        ))
        .child(icons::button(
            Icon::StepBackward, "1フレーム戻る", "preview-previous-frame", palette,
            cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::StepFrame { forward: false }, window, cx)),
        ))
        .child(icons::button(Icon::ZoomOut, "プレビューを縮小", "preview-zoom-out", palette, cx.listener(|view, _, window, cx| {
            run_editor_command(view, EditorCommand::PreviewZoom { factor: Some(0.8) }, window, cx);
        })))
        .child(preview_zoom_control(view, canvas_zoom, palette, cx))
        .child(icons::button(Icon::ZoomIn, "プレビューを拡大", "preview-zoom-in", palette, cx.listener(|view, _, window, cx| {
            run_editor_command(view, EditorCommand::PreviewZoom { factor: Some(1.25) }, window, cx);
        })))
        .child(icons::button(Icon::Fit, "プレビューを画面に合わせる", "preview-zoom-fit", palette,
            cx.listener(|view, _, window, cx| {
                run_editor_command(view, EditorCommand::PreviewZoom { factor: None }, window, cx);
            })))
        .child(div().w(px(6.)))
        .child(controls::seek_slider(
            "preview-seek-track",
            (frame as f64 / end_frame.max(1) as f64).clamp(0.0, 1.0) as f32,
            1.0 / end_frame.max(1) as f32,
            palette.theme(),
            cx.listener(move |view, fraction: &f32, _, cx| {
                // Pause on scrub so a drag doesn't restart FFplay for every pointer event.
                if view.is_playing {
                    toggle_playback(view, cx);
                }
                set_playhead(view, (f64::from(*fraction) * end_frame as f64).round() as u64, cx);
            }),
        ).max_w(px(285.)).on_scroll_wheel(wheel::control(cx, "preview-seek-wheel", move |view, delta, window, cx| {
            if view.is_playing { toggle_playback(view, cx); }
            let frame = view.project.current_frame.saturating_add_signed(i64::from(delta)).min(end_frame);
            set_playhead(view, frame, cx);
            reveal_playhead(view, window);
        })))
        .child(div().w(px(5.)))
        .child(icons::button(
            Icon::StepForward,
            "1フレーム進む",
            "preview-forward",
            palette,
            cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::StepFrame { forward: true }, window, cx)),
        ))
        .child(icons::button(
            Icon::EditPointForward,
            "次の編集点へ",
            "preview-next-frame",
            palette,
            cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::SeekEditPoint { forward: true }, window, cx)),
        ))
        .child(icons::button(
            Icon::SeekEnd,
            "末尾フレームへ",
            "preview-last-frame",
            palette,
            cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::SeekEnd, window, cx)),
        ))
        .child(icons::button(
            if muted || volume == 0 { Icon::Muted } else { Icon::Volume },
            if volume == 0 { "音量が0です。スライダーで音量を上げてください" } else if muted { "ミュートを解除" } else { "音声をミュート" },
            "preview-audio",
            palette,
            cx.listener(|view, _, _, cx| {
                if view.preview_volume != 0 {
                    view.preview_muted = !view.preview_muted;
                    view.preview_volume_update = None;
                    apply_preview_volume(view, cx);
                }
            }),
        ))
        .child(div().flex().flex_none().items_center()
            .on_scroll_wheel(wheel::control(cx, "preview-volume-wheel", |view, delta, _, cx| {
                let volume = i32::from(view.preview_volume).saturating_add(delta).clamp(0, 100);
                set_preview_volume(view, volume as u8, cx);
            }))
            .child(div().w(px(55.)).pl(px(6.)).text_size(px(9.))
                .text_color(if muted { palette.muted } else { palette.foreground })
                .child(format!("{volume}.0 %")))
            .child(controls::seek_slider("preview-volume", f32::from(volume) / 100., 0.01, palette.theme(),
                cx.listener(|view, fraction: &f32, _, cx| {
                    set_preview_volume(view, (*fraction * 100.).round() as u8, cx);
                }),
            ).flex_basis(px(62.)).flex_none()))
        .child(meter_ui::render(view.audio_child.as_ref().map(|p| p.meter.levels).unwrap_or_default(), palette));
    div().id("preview-toolbar").flex().flex_shrink_0().min_w_0()
        .overflow_x_scroll().overflow_y_hidden().child(bar.flex_1())
}

fn set_preview_volume(view: &mut Gallery, volume: u8, cx: &mut Context<Gallery>) {
    if view.preview_volume == volume && !view.preview_muted { return; }
    view.preview_volume = volume;
    view.preview_muted = false;
    // Coalesce slider and wheel updates before relaunching the audio device.
    view.preview_volume_update = Some(cx.spawn(async move |view, cx| {
        Timer::after(std::time::Duration::from_millis(120)).await;
        let _ = view.update(cx, apply_preview_volume);
    }));
    cx.notify();
}

fn apply_preview_volume(view: &mut Gallery, cx: &mut Context<Gallery>) {
    save_workspace(view);
    if view.is_playing {
        kill_audio_child(view);
        launch_audio_playback(view, view.playback_generation, cx);
    }
    cx.notify();
}

fn inspector_section<E: IntoElement>(
    view: &Gallery,
    title: &'static str,
    palette: Palette,
    cx: &mut Context<Gallery>,
    content: impl FnOnce(&mut Context<Gallery>) -> E,
) -> gpui::Div {
    let expanded = !view.collapsed_inspector_sections.contains(title);
    let toggle: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
        if !view.collapsed_inspector_sections.remove(title) {
            view.collapsed_inspector_sections.insert(title);
        }
        cx.notify();
    }));
    div().flex().flex_col().flex_shrink_0()
        .child(controls::expander_header(title, title, expanded, true, palette.theme())
            .px(px(INSPECTOR_PADDING))
            .focus(|style| style.border_1().border_dashed().border_color(palette.foreground))
            .on_click(button_click_handler(toggle.clone()))
            .on_key_down(button_key_handler(toggle)))
        .when(expanded, |group| group.child(content(cx)))
}

fn inspector_source(view: &Gallery, clip: &Clip, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let file = clip.source.as_deref().and_then(|path| Path::new(path).file_name())
        .map(|name| name.to_string_lossy().into_owned());
    let clip_id = clip.id;
    let seconds_per_frame = f64::from(view.project.frame_rate_den) / f64::from(view.project.frame_rate_num);
    let thumbnail = thumbnail_key(clip, seconds_per_frame, view.selected_media_duration(clip));
    inspector_row()
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("ファイル"))
        .child(div().w(px(12.)))
        .when_some(thumbnail, |row, key| row.child(
            div().w(px(48.)).h(px(24.)).flex_shrink_0()
                .overflow_hidden()
                .border_1().border_color(palette.border).bg(palette.raised)
                .when_some(thumbnail_entry(&view.thumbnail_cache, key).and_then(Option::as_ref), |tile, image| {
                    tile.child(img(image.clone()).w(px(46.)).h(px(22.)).object_fit(gpui::ObjectFit::Contain))
                }),
        ))
        .child(controls::text_box(file.unwrap_or_else(|| "—".into()), palette.theme())
            .h(px(22.)).flex_1().min_w(px(0.)).overflow_hidden().text_size(px(11.)))
        .when(clip.source.is_some(), |row| row.child(file_button("参照…", "browse-clip-source", palette,
            cx.listener(move |view, _, _, cx| relink_editor::replace_clip_source(view, clip_id, cx)))))
}

fn scene_source_menu(view: &Gallery, adding: bool, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let selected = if adding { None } else {
        selected_clip_in_project(view).and_then(|(track, clip)| clip.scene_ref.map(|index| (track, clip.id, index)))
    };
    let owner = view.active_scene_index;
    let theme = palette.theme();
    let mut choices = (0..=view.project.additional_scenes.len())
        .filter(|&target| !view.project.scene_reaches(target, owner)).peekable();
    div().absolute().inset_0().flex().items_center().justify_center()
        .child(controls::menu_popup(theme).id("scene-source-menu").w(px(280.)).max_h(px(280.)).overflow_y_scroll()
            .child(controls::menu_group_label(
                if adding { "再生位置に追加するシーンを選択" } else { "参照先のシーンを選択" }, theme))
            .when(choices.peek().is_none(), |menu| menu.child(controls::menu_group_label("追加できるシーンがありません", theme)))
            .children(choices.enumerate().map(|(row, target)| {
                let checked = selected.is_some_and(|(_, _, current)| target == current);
                let label = view.project.scene(target).expect("in-range scene").title.clone();
                let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
                    view.open_menu = None;
                    window.focus(&view.focus_handle);
                    if adding {
                        insert_scene_clip(view, target, cx);
                    } else if let Some((track_id, clip_id, _)) = selected.filter(|(_, _, current)| *current != target) {
                        match view.history.execute(&mut view.project,
                            EditCommand::SetSceneReference { track_id, clip_id, owner, target }) {
                            Ok(()) => {
                                view.status = "参照先のシーンを変更しました";
                                schedule_autosave(view, cx);
                                restart_playback_from_cursor(view, cx);
                            }
                            Err(error) => report_project_error(view, "参照先を変更できませんでした", error),
                        }
                    }
                    cx.notify();
                }));
                controls::menu_item(("scene-source", target), label, checked, theme)
                    .when(checked || (adding && row == 0), |item| item.track_focus(&view.edit_pane_focus))
                    .on_click(button_click_handler(choose.clone()))
                    .on_key_down(button_key_handler(choose))
            })))
}

fn open_scene_item(view: &mut Gallery, index: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    if clip.scene_ref != Some(index) { return; }
    let Some(target) = view.project.editor_timeline(index, view.active_scene_index) else { return };
    let local = view.project.current_frame.saturating_sub(clip.start_frame).min(clip.duration_frames.saturating_sub(1));
    let frame = speed::scene_frame(clip, local, &view.project, target);
    let frame = frame.min(export_range::scene_frames(target).saturating_sub(1));
    switch_active_scene(view, index, cx);
    view.project.current_frame = frame;
    reveal_playhead(view, window);
    window.focus(&view.focus_handle);
    cx.notify();
}

fn scene_uses(project: &Project, active: usize, target: usize) -> impl Iterator<Item = (usize, usize, &Clip)> {
    (0..=project.additional_scenes.len()).flat_map(move |owner| {
        project.editor_timeline(owner, active).unwrap().tracks.iter().enumerate().flat_map(move |(layer, track)| {
            track.clips.iter().filter(move |clip| clip.scene_ref == Some(target)).map(move |clip| (owner, layer, clip))
        })
    })
}

fn scene_uses_menu(view: &Gallery, index: usize, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let uses = scene_uses(&view.project, view.active_scene_index, index).enumerate().map(|(row, (owner, layer, clip))| {
        let title = &view.project.scene(owner).unwrap().title;
        let (id, frame) = (clip.id, clip.start_frame);
        let label = format!("{title}  /  レイヤー {layer:02}  /  {frame} F");
        editor_menu_command_element(("scene-use", row), label, None, false, true, theme, cx, move |view, window, cx| {
            switch_active_scene(view, owner, cx);
            select_only(view, Some(id));
            set_playhead(view, frame, cx);
            reveal_playhead(view, window);
            view.reveal_selected_layer();
        }).when(row == 0, |item| item.track_focus(&view.edit_pane_focus))
    });
    div().absolute().inset_0().flex().items_center().justify_center()
        .child(controls::menu_popup(theme).id("scene-uses").w(px(340.)).max_h(px(280.)).overflow_y_scroll()
            .child(controls::menu_group_label("参照元のシーンアイテムに移動", theme))
            .children(uses))
}

fn inspector_referenced_scene(project: &Project, index: usize, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    inspector_row()
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("参照先"))
        .child(div().w(px(12.)))
        .child({
            let choose: Rc<ButtonAction> = Rc::new(cx.listener(|view, _, window, cx| {
                view.toggle_menu(EditorMenu::SceneSource { adding: false }, window, cx);
            }));
            controls::combo_box_trigger("select-referenced-scene",
                project.scene(index).map_or("—", |scene| scene.title.as_str()).to_owned(), palette.theme(), false)
                .h(px(22.)).flex_1().min_w(px(0.)).overflow_hidden().text_size(px(11.))
                .on_click(button_click_handler(choose.clone()))
                .on_key_down(button_key_handler(choose))
        })
        .child(file_button("別窓", "preview-referenced-scene", palette, cx.listener(move |view, _, _, cx| {
            scene_preview::open(view, index, cx);
        })))
        .child(file_button("開く", "open-referenced-scene", palette, cx.listener(move |view, _, window, cx| {
            open_scene_item(view, index, window, cx);
        })))
}

fn inspector_frame_row(
    view: &Gallery,
    clip: &Clip,
    right_panel_width: f32,
    panel_x: f32,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let clip_id = clip.id;
    let frame = match view.inspector_drag {
        Some(InspectorDragSession::Frame { clip_id: active, target }) if active == clip_id => target,
        _ => clip.start_frame,
    };
    let maximum = export_range::scene_frames(&view.project).max(1500);
    let frame_at = move |offset, width| {
        (f64::from(controls::slider_fraction(offset, width)) * maximum as f64).round() as u64
    };
    struct FrameDrag;
    let track = controls::slider("inspector-frame-slider", frame as f32 / maximum as f32, palette.theme())
        .on_drag(FrameDrag, |_, _, _, cx| cx.new(|_| DragPreview))
        .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
            let offset = f32::from(event.position.x) - panel_x - 1. - INSPECTOR_SLIDER_START;
            let target = frame_at(offset, inspector_slider_width(right_panel_width));
            view.inspector_drag = Some(InspectorDragSession::Frame { clip_id, target });
            cx.notify();
        }))
        .on_drag_move(cx.listener(move |view, event: &gpui::DragMoveEvent<FrameDrag>, _, cx| {
            if let Some(InspectorDragSession::Frame { clip_id: active, target }) = &mut view.inspector_drag
                && *active == clip_id
            {
                *target = frame_at((event.event.position.x - event.bounds.left()).into(), event.bounds.size.width.into());
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
            let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
            let target = match event.keystroke.key.as_str() {
                "left" | "down" => clip.start_frame.saturating_sub(1),
                "right" | "up" => clip.start_frame.saturating_add(1),
                _ => return,
            };
            if commit_inspector_frame(view, clip_id, target, cx) {
                schedule_autosave(view, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }));
    inspector_row()
        .on_scroll_wheel(wheel::control(cx, "inspector-frame-wheel", move |view, delta, _, cx| {
            if view.playback_edit.is_some() || view.inspector_drag.is_some() { return; }
            let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
            let target = clip.start_frame.saturating_add_signed(i64::from(delta));
            if commit_inspector_frame(view, clip_id, target, cx) {
                schedule_autosave(view, cx);
            }
            cx.notify();
        }))
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("フレーム"))
        .child(div().w(px(12.)))
        .child(playback_editor::timing_value(view, playback_editor::Mode::TimelineStart, frame, palette, cx))
        .child(track)
        .child(div().w(px(26.)))
}

fn inspector_layer_row(
    view: &Gallery,
    layer: u64,
    right_panel_width: f32,
    panel_x: f32,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let last = view.project.tracks.len().saturating_sub(1);
    let position = layer as f32 / last.max(1) as f32;
    struct LayerDrag;
    let change = move |view: &mut Gallery, offset, width, cx: &mut Context<Gallery>| {
        let Some(clip_id) = view.selected_clip else { return };
        let index = (controls::slider_fraction(offset, width) * last as f32).round() as usize;
        let Some(target) = view.project.tracks.get(index).map(|track| track.id) else { return };
        let original = match view.inspector_drag {
            Some(InspectorDragSession::Layer { clip_id: active, original_track_id, current_track_id })
                if active == clip_id && target != current_track_id => original_track_id,
            None if index != layer as usize => view.project.tracks[layer as usize].id,
            _ => return,
        };
        if view.project.move_clip_to_track(clip_id, target).is_ok() {
            view.inspector_drag = Some(InspectorDragSession::Layer {
                clip_id, original_track_id: original, current_track_id: target,
            });
            view.status = "レイヤーを変更中";
            cx.notify();
        }
    };
    let on_drag_move = cx.listener(move |view, event: &gpui::DragMoveEvent<LayerDrag>, _, cx| {
        change(view, (event.event.position.x - event.bounds.left()).into(), event.bounds.size.width.into(), cx);
    });
    let on_mouse_down = cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
        change(view, f32::from(event.position.x) - panel_x - 1. - INSPECTOR_SLIDER_START,
            inspector_slider_width(right_panel_width), cx);
    });
    let keyboard_move = cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
        let delta = match event.keystroke.key.as_str() {
            "left" | "down" => -1_isize,
            "right" | "up" => 1_isize,
            _ => return,
        };
        let Some(clip_id) = this.selected_clip else {
            return;
        };
        let Some(current_index) = this
            .project
            .tracks
            .iter()
            .position(|track| track.clips.iter().any(|clip| clip.id == clip_id))
        else {
            return;
        };
        let target_index = (current_index as isize + delta)
            .clamp(0, this.project.tracks.len().saturating_sub(1) as isize)
            as usize;
        if target_index == current_index {
            return;
        }
        let target_track_id = this.project.tracks[target_index].id;
        if this
            .history
            .execute(
                &mut this.project,
                EditCommand::MoveClipToTrack {
                    clip_id,
                    track_id: target_track_id,
                },
            )
            .is_ok()
        {
            this.status = "レイヤーを変更しました";
            this.reveal_layer(target_index);
            schedule_autosave(this, cx);
            restart_playback_from_cursor(this, cx);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }
    });
    let track = controls::slider("inspector-layer-slider", position, palette.theme())
        .on_drag(LayerDrag, |_, _, _, cx| cx.new(|_| DragPreview))
        .on_drag_move(on_drag_move)
        .on_mouse_down(MouseButton::Left, on_mouse_down)
        .on_key_down(keyboard_move);
    inspector_row()
        .on_scroll_wheel(wheel::control(cx, "inspector-layer-wheel", |view, delta, window, cx| {
            if view.playback_edit.is_some() || view.inspector_drag.is_some() { return; }
            let Some(clip_id) = view.selected_clip else { return };
            let Some(current) = view.project.tracks.iter().position(|track| track.clips.iter().any(|clip| clip.id == clip_id)) else { return };
            let target = (current as i64 + i64::from(delta)).clamp(0, view.project.tracks.len().saturating_sub(1) as i64) as usize;
            if target == current { return; }
            let track_id = view.project.tracks[target].id;
            if view.history.execute(&mut view.project, EditCommand::MoveClipToTrack { clip_id, track_id }).is_ok() {
                view.status = "レイヤーを変更しました";
                view.reveal_layer(target);
                schedule_autosave(view, cx);
                restart_playback_from_cursor(view, cx);
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("レイヤー"))
        .child(div().w(px(12.)))
        .child(playback_editor::timing_value(view, playback_editor::Mode::Layer, layer, palette, cx))
        .child(track)
        .child(div().w(px(26.)))
}

fn inspector_length_row(
    view: &Gallery,
    length: u64,
    track_id: u64,
    selected_clip: Option<u64>,
    right_panel_width: f32,
    panel_x: f32,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    const MAX_LENGTH: f32 = 2000.0;
    let position = (length as f32 / MAX_LENGTH).clamp(0.0, 1.0);
    struct LengthDrag;
    let preview = move |view: &mut Gallery, fraction: f32, cx: &mut Context<Gallery>| {
        let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| selected_clip == Some(clip.id)) else { return };
        let duration = ((fraction * MAX_LENGTH).round() as u64).clamp(1, u64::MAX - clip.start_frame);
        view.inspector_drag = Some(InspectorDragSession::Length {
            track_id, clip_id: clip.id, original_duration: clip.duration_frames, current_duration: duration,
        });
        cx.notify();
    };
    let on_drag_move = cx.listener(move |this, event: &gpui::DragMoveEvent<LengthDrag>, _, cx| {
        if !matches!(this.inspector_drag, Some(InspectorDragSession::Length { .. })) { return; }
        let width = f32::from(event.bounds.size.width);
        if width > 0. {
            let offset = f32::from(event.event.position.x - event.bounds.left());
            preview(this, controls::slider_fraction(offset, width), cx);
        }
    });
    let on_mouse_down = cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
        let offset = f32::from(event.position.x) - panel_x - 1. - INSPECTOR_SLIDER_START;
        preview(this, controls::slider_fraction(offset, inspector_slider_width(right_panel_width)), cx);
    });
    let keyboard_trim = cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
        let delta = match event.keystroke.key.as_str() {
            "left" | "down" => -1_i64,
            "right" | "up" => 1_i64,
            _ => return,
        };
        let Some(clip_id) = selected_clip.filter(|id| this.selected_clip == Some(*id)) else {
            return;
        };
        let Some((track_id, duration)) = this.project.tracks.iter().find_map(|track| {
            track
                .clips
                .iter()
                .find(|clip| clip.id == clip_id)
                .map(|clip| (track.id, clip.duration_frames))
        }) else {
            return;
        };
        let duration_frames = if delta < 0 {
            duration.saturating_sub(1).max(1)
        } else {
            duration.saturating_add(1)
        };
        if duration_frames != duration && commit_trim(this, EditCommand::TrimClip { track_id, clip_id, duration_frames }).is_ok() {
            this.status = "Clip length changed";
            restart_playback_from_cursor(this, cx);
            schedule_autosave(this, cx);
            schedule_preview(this, cx);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }
    });
    let track = controls::slider("inspector-length-slider", position, palette.theme())
        .on_drag(LengthDrag, |_, _, _, cx| cx.new(|_| DragPreview))
        .on_drag_move(on_drag_move)
        .on_mouse_down(MouseButton::Left, on_mouse_down)
        .on_key_down(keyboard_trim);
    inspector_row()
        .on_scroll_wheel(wheel::control(cx, "inspector-length-wheel", move |view, delta, _, cx| {
            if view.playback_edit.is_some() || view.inspector_drag.is_some() { return; }
            let Some(clip_id) = selected_clip.filter(|id| view.selected_clip == Some(*id)) else { return };
            let Some((track_id, duration)) = view.project.tracks.iter().find_map(|track| {
                track.clips.iter().find(|clip| clip.id == clip_id).map(|clip| (track.id, clip.duration_frames))
            }) else { return };
            let duration_frames = duration.saturating_add_signed(i64::from(delta)).max(1);
            if duration_frames != duration && commit_trim(view, EditCommand::TrimClip { track_id, clip_id, duration_frames }).is_ok() {
                view.status = "Clip length changed";
                restart_playback_from_cursor(view, cx);
                schedule_autosave(view, cx);
                schedule_preview(view, cx);
                cx.notify();
            }
        }))
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("長さ"))
        .child(div().w(px(12.)))
        .child(playback_editor::timing_value(view, playback_editor::Mode::Duration, length, palette, cx))
        .child(track)
        .child(div().w(px(26.)))
}

fn layer_settings(view: &Gallery, clip: &Clip, item: &LayerItem, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let clip_id = clip.id;
    let title = match item {
        LayerItem::FrameBuffer { .. } => "フレームバッファ",
        LayerItem::Effect { .. } => "部分フィルタ",
        LayerItem::Group { .. } => "グループ制御",
    };
    inspector_section(view, title, palette, cx, move |cx| {
        let toggle = |id, label, checked, cx: &Context<Gallery>| {
            inspector_clip_toggle(id, label, checked, palette, Rc::new(cx.listener(move |view, _, _, cx| {
                let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, c)| c.id == clip_id) else { return };
                let Some(mut item) = clip.layer_item.clone() else { return };
                match (&mut item, id) {
                    (LayerItem::FrameBuffer { clear_background, .. }, "fb-clear") => *clear_background = !checked,
                    (LayerItem::FrameBuffer { alpha, .. }, "fb-alpha") => *alpha = !checked,
                    (LayerItem::FrameBuffer { frame_out, .. }, "fb-out") => *frame_out = !checked,
                    (LayerItem::Group { composite, .. }, "group-composite") => *composite = !checked,
                    (LayerItem::Group { group_only, .. }, "group-only") => *group_only = !checked,
                    (LayerItem::Group { audio_composite, .. }, "group-audio") => *audio_composite = !checked,
                    (LayerItem::Group { center, .. }, "group-center") => *center = if checked { "ScreenCenter" } else { "ImageCenter" }.into(),
                    (LayerItem::Effect { invert, .. }, "mask-invert") => *invert = !checked,
                    _ => return,
                }
                if view.history.execute(&mut view.project, EditCommand::SetLayerItem { clip_id, item }).is_ok() {
                    schedule_autosave(view, cx);
                    cx.notify();
                }
            })))
        };
        let rows = div().flex().flex_col();
        match item {
            LayerItem::FrameBuffer { clear_background, alpha, frame_out } => rows
                .child(toggle("fb-clear", "背景をクリア", *clear_background, cx))
                .child(toggle("fb-alpha", "透明度を有効化", *alpha, cx))
                .child(toggle("fb-out", "画面外も描画", *frame_out, cx)),
            LayerItem::Group { group_only, composite, audio_composite, center, .. } => rows
                .child(NumberField::GroupRange.row(view, clip, palette, cx))
                .child(toggle("group-only", "同じグループのみ", *group_only, cx))
                .child(toggle("group-composite", "映像を合成", *composite, cx))
                .child(toggle("group-audio", "音声を合成", *audio_composite, cx))
                .when(*composite, |rows| rows.child(toggle("group-center", "画像中心を使用", center == "ImageCenter", cx))),
            LayerItem::Effect { invert, .. } => rows
                .child(file_button("マスクの図形を編集…", "mask-shape", palette, cx.listener(|view, _, window, cx| shape_editor::open(view, window, cx))))
                .child(property_row(view, clip_id, "ぼかし", Property::MaskBlur,
                    Property::MaskBlur.value(view), 0., 50., "px", palette, &clip.mask_blur_keyframes, cx))
                .child(toggle("mask-invert", "マスクを反転", *invert, cx)),
        }
    })
}

fn inspector_clip_toggle(
    id: &'static str,
    label: &'static str,
    checked: bool,
    palette: Palette,
    action: Rc<ButtonAction>,
) -> impl IntoElement {
    inspector_row().child(inspector_toggle_cell(id, label, checked, INSPECTOR_LABEL_WIDTH, palette, action))
}

fn blend_row(view: &Gallery, clip: &Clip, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    inspector_row()
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("合成モード"))
        .child(div().w(px(12.)))
        .child(editor_combo_trigger("clip-blend", clip.blend.label(), palette.theme(),
            matches!(view.open_menu, Some(EditorMenu::Blend(_))), EditorMenu::Blend, cx)
            .flex_1().min_w_0().h(px(22.)).text_size(px(11.)))
}

fn depth_order_cell(clip: &Clip, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let clip_id = clip.id;
    inspector_toggle_cell("clip-depth-ordered", "Z順を優先", clip.depth.ordered, 90.,
        palette, Rc::new(cx.listener(move |view, _, _, cx| {
            let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
            let depth = document::ClipDepth { ordered: !clip.depth.ordered, ..clip.depth };
            let edit = display_command(&view.project, EditCommand::SetClipDepth { clip_id, depth });
            if view.history.execute(&mut view.project, edit).is_ok() {
                schedule_autosave(view, cx);
                cx.notify();
            }
        })))
}

fn inspector_toggle_cell(
    id: &'static str,
    label: &'static str,
    checked: bool,
    label_width: f32,
    palette: Palette,
    action: Rc<ButtonAction>,
) -> impl IntoElement {
    div().id(id).flex_1().min_w_0().h_full().flex().items_center()
        .focusable().tab_stop(true).cursor_pointer()
        .focus(|style| style.border_1().border_dashed().border_color(palette.foreground))
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
        .child(div().w(px(label_width)).mr(px(12.)).flex_shrink_0().text_right().child(label))
        .child(controls::toggle("", checked, palette.theme()))
}

fn item_color_property(view: &Gallery, clip: &Clip, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let color = rgba(item_color(view, clip).rotate_left(8));
    let open: Rc<ButtonAction> = Rc::new(cx.listener(|view, _, window, cx| item_color_editor::open(view, window, cx)));
    inspector_row()
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("アイテムの色"))
        .child(div().w(px(12.)))
        .child(div().id("edit-item-color").flex_1().min_w_0().focusable().tab_stop(true).cursor_pointer()
            .focus(|style| style.border_1().border_dashed().border_color(palette.foreground))
            .on_click(button_click_handler(open.clone())).on_key_down(button_key_handler(open))
            .child(controls::color_swatch(color, palette.theme()).w_full().h(px(22.))))
}

fn dialog_checkbox(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    checked: bool,
    palette: Palette,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    bind_dialog_action(controls::check_box(id, label, checked, palette.theme()), palette, on_toggle)
}

fn file_button(
    label: impl Into<gpui::SharedString>,
    id: impl Into<gpui::ElementId>,
    palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    bind_dialog_action(controls::button(id, label, palette.theme()), palette, on_click)
}

fn bind_dialog_action(
    control: gpui::Stateful<gpui::Div>,
    palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let action: Rc<ButtonAction> = Rc::new(on_click);
    control.focusable().tab_stop(true)
        .focus(|style| style.border_dashed().border_color(palette.foreground))
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumberTarget { Field(NumberField), Transform(Property), Effect(usize, usize), Gradient(usize, usize) }

impl NumberTarget {
    fn display_value(self, view: &Gallery, clip_id: u64, saved: f32) -> f32 {
        view.inspector_number_drag.filter(|&(clip, row, ..)| clip == clip_id && row == self)
            .map_or(saved, |(_, _, value, _, _)| value)
    }

    fn current_value(self, view: &Gallery, clip: &Clip, frame: u64) -> Option<f32> {
        match self {
            Self::Field(field) => Some(match field {
                NumberField::FontSize => clip.text_style.as_ref().map_or_else(|| document::TextStyle::default().font_size as f32, |style| style.font_size as f32),
                NumberField::TimerOffset => clip.timer?.initial_value as f32,
                NumberField::TimerRate => clip.timer?.playback_rate as f32,
                NumberField::FadeIn => clip.fade.in_seconds,
                NumberField::FadeOut => clip.fade.out_seconds,
                NumberField::Speed => clip.playback.percent,
                NumberField::AudioTrack => clip.audio_track_index as f32,
                NumberField::GroupRange => match clip.layer_item.as_ref()? { LayerItem::Group { range, .. } => *range as f32, _ => return None },
                NumberField::EchoInterval => clip.echo.interval,
                NumberField::EchoAttenuation => clip.echo.attenuation,
                NumberField::TransitionHold => match clip.transition_style { TransitionStyle::ColorFade { hold, .. } => hold, _ => return None },
            }),
            Self::Transform(property) => view.project.value_at(clip.id, property.model_property(), frame),
            Self::Effect(index, parameter) => effect_editor::current_value(clip.effect_stack(view.transition_effect_side).get(index)?, parameter, frame),
            Self::Gradient(index, stop) => {
                let ClipEffect::Standard(data) = clip.effect_stack(view.transition_effect_side).get(index)?.base() else { return None };
                Some(crate::standard::gradient_stops(data.stops(), data.color?, data.color2?).ok()?.get(stop)?.0 * 100.)
            }
        }
    }

    fn slider(self, view: &Gallery, clip_id: u64, id: impl Into<gpui::ElementId>, saved: f32,
        min: f32, max: f32, decimals: usize, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
        let span = max - min;
        let ticks = 10_f32.powi(decimals as i32);
        let value = self.display_value(view, clip_id, saved);
        let id = id.into();
        controls::edit_slider(id.clone(), ((value - min) / span).clamp(0., 1.), 1. / (span * ticks),
            palette.theme(), cx.listener(move |view, &(fraction, commit): &(f32, bool), _, cx| {
                let value = ((min + fraction * span) * ticks).round() / ticks;
                let drag = view.inspector_number_drag
                    .filter(|&(clip, target, ..)| clip == clip_id && target == self);
                let (frame, original) = drag.map_or((view.project.current_frame, saved), |(_, _, _, frame, original)| (frame, original));
                view.inspector_number_drag = (!commit).then_some((clip_id, self, value, frame, original));
                cx.notify();
                if !commit || value == original { return; }
                self.apply(view, clip_id, frame, value, cx);
            }))
            .on_scroll_wheel(self.wheel(cx, id, clip_id, decimals))
    }

    fn wheel(self, cx: &Context<Gallery>, id: gpui::ElementId, clip_id: u64, decimals: usize)
        -> impl Fn(&gpui::ScrollWheelEvent, &mut Window, &mut App) + 'static {
        wheel::number(cx, id, move |view, multiplier, _, cx| {
            if view.editing.is_some() || view.property_drag.is_some() || view.inspector_number_drag.is_some() { return; }
            let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
            let frame = view.project.current_frame;
            let Some(current) = self.current_value(view, clip, frame) else { return };
            let value = match self {
                Self::Transform(property) => {
                    let step = if property == Property::SuperformulaM { multiplier.signum() * multiplier.abs().max(1.) }
                        else { multiplier * property.step().min(1.) };
                    property.clamp(current + step)
                }
                _ if decimals == 0 => current + multiplier.signum() * multiplier.abs().max(1.),
                _ => current + multiplier / 10_f32.powi(decimals as i32),
            };
            if value != current {
                self.apply(view, clip_id, frame, value, cx);
                cx.notify();
            }
        })
    }

    fn apply(self, view: &mut Gallery, clip_id: u64, frame: u64, value: f32, cx: &mut Context<Gallery>) -> bool {
        let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return false };
        let (command, sound) = match self {
            Self::Field(field) => (field.command(clip, value), field.affects_sound()),
            Self::Gradient(index, stop) => (effect_editor::move_stop(clip, view.transition_effect_side, index, stop, value), false),
            Self::Effect(index, parameter) => (effect_editor::change_value(clip, view.transition_effect_side, index, parameter, value, frame),
                clip.effect_stack(view.transition_effect_side).get(index).and_then(ClipEffect::active).is_some_and(ClipEffect::is_audio)),
            Self::Transform(property) if property.clamp(value) != value => (Err("入力した値は設定範囲外です"), false),
            Self::Transform(property) => (Ok(property.command(view, value, frame)), matches!(property, Property::Volume | Property::Pan | Property::Speed)),
        };
        let command = match command.and_then(|cmd| playback_editor::inspector_command(view, cmd)) {
            Ok(command) => command,
            Err(error) => {
                view.status = error;
                cx.notify();
                return false;
            }
        };
        if let Err(error) = view.history.execute(&mut view.project, command) {
            report_project_error(view, "数値を変更できませんでした", error);
            return false;
        }
        if self == Self::Field(NumberField::Speed) { view.reveal_selected_layer(); }
        schedule_autosave(view, cx);
        if sound { restart_playback_from_cursor(view, cx); }
        view.status = "数値を変更しました";
        true
    }
}

fn normalize_number(text: &str) -> Cow<'_, str> {
    let text = text.trim();
    if text.is_ascii() { return text.into(); }
    text.chars().map(|c| match c {
        '０'..='９' | '．' | '－' | '＋' | '：' | '／' | '，' => char::from_u32(c as u32 - 0xfee0).unwrap(),
        '−' => '-',
        _ => c,
    }).collect::<String>().into()
}

fn input_number(text: &str) -> Option<f32> {
    normalize_number(text).parse::<f32>().ok().filter(|v| v.is_finite())
}

struct NumberEdit {
    clip_id: u64,
    target: NumberTarget,
    frame: u64,
    original: f32,
    input: gpui::Entity<TextInput>,
    _subscription: gpui::Subscription,
}

fn finish_number_edit(view: &mut Gallery, apply: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &view.editing else { return };
    if apply && view.selected_clip == Some(edit.clip_id) {
        let Some(value) = input_number(edit.input.read(cx).text()) else {
            view.status = "数値を入力してください";
            cx.notify();
            return;
        };
        if value != edit.original || matches!(edit.target, NumberTarget::Transform(property)
            if property.needs_group_change(view, value, edit.frame))
        {
            if !edit.target.apply(view, edit.clip_id, edit.frame, value, cx) { return; }
        }
    }
    view.editing = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn number_input(view: &Gallery, clip_id: u64, target: NumberTarget, id: impl Into<gpui::ElementId>, value: f32,
    label: String, decimals: usize, palette: Palette, cx: &Context<Gallery>) -> gpui::AnyElement {
    if let Some(edit) = &view.editing && edit.clip_id == clip_id && edit.target == target {
        let step = match target {
            NumberTarget::Transform(property) => f64::from(property.step().min(1.)),
            _ => 10f64.powi(-(decimals as i32)),
        };
        return div().w(px(67.)).flex_shrink_0().child(edit.input.clone())
            .on_scroll_wheel(wheel::field(cx, &edit.input, f64::from(f32::MIN), f64::from(f32::MAX), step))
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                if view.editing.as_ref().is_some_and(|edit| edit.input.read(cx).context_menu_open()) { return; }
                finish_number_edit(view, true, window, cx);
                if view.editing.is_some() { window.prevent_default(); cx.stop_propagation(); }
            })).into_any_element();
    }
    let open: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
        begin_number_edit(view, clip_id, target, value, window, cx);
    }));
    let id = id.into();
    controls::button(id.clone(), label, palette.theme())
        .on_scroll_wheel(target.wheel(cx, id, clip_id, decimals))
        .w(px(67.)).min_w_0().h(px(22.)).px(px(2.)).text_size(px(11.))
        .focusable().tab_stop(true)
        .on_click(button_click_handler(open.clone())).on_key_down(button_key_handler(open))
        .into_any_element()
}

fn begin_number_edit(view: &mut Gallery, clip_id: u64, target: NumberTarget, value: f32, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.selected_clip != Some(clip_id) { return; }
    let input = cx.new(|cx| TextInput::new(value.to_string(), view.theme, cx).right_aligned().with_height(22.).selected());
    let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
        finish_number_edit(view, matches!(event, TextInputEvent::Submit), window, cx);
    });
    window.focus(&input.read(cx).focus_handle(cx));
    view.editing = Some(NumberEdit { clip_id, target, frame: view.project.current_frame, original: value, input, _subscription: subscription });
    cx.notify();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumberField { FontSize, TimerOffset, TimerRate, FadeIn, FadeOut, Speed, AudioTrack, GroupRange, EchoInterval, EchoAttenuation, TransitionHold }

impl NumberField {
    fn command(self, clip: &Clip, value: f32) -> Result<EditCommand, &'static str> {
        let clip_id = clip.id;
        match self {
            Self::TransitionHold => {
                let transition = clip.transition.ok_or("トランジションを選択してください")?;
                let TransitionStyle::ColorFade { color_argb, .. } = clip.transition_style else {
                    return Err("明転・暗転を選択してください");
                };
                let style = TransitionStyle::ColorFade { color_argb, hold: value };
                if !style.valid() { return Err("入力した値は設定範囲外です"); }
                Ok(EditCommand::SetClipTransition { clip_id, transition, style })
            }
            Self::GroupRange => {
                let mut item = clip.layer_item.clone().ok_or("対象のアイテムがありません")?;
                let LayerItem::Group { range, .. } = &mut item else { return Err("グループ制御を選択してください") };
                if !(1.0..=999.).contains(&value) || value.fract() != 0. {
                    return Err("対象レイヤー数は1～999の整数で入力してください");
                }
                *range = value as u32;
                Ok(EditCommand::SetLayerItem { clip_id, item })
            }
            Self::AudioTrack => {
                if !(0.0..=100_000.).contains(&value) || value.fract() != 0. {
                    return Err("音声トラックは 0（自動）～100000 の整数で入力してください");
                }
                Ok(EditCommand::SetAudioTrackIndex { clip_id, index: value as usize })
            }
            Self::Speed => {
                let playback = document::ClipPlayback { percent: value, ..clip.playback };
                if !playback.validate() { return Err("再生速度は 0%（停止）または ±0.1～100000% で入力してください"); }
                Ok(EditCommand::SetClipPlayback { clip_id, playback })
            }

            Self::FadeIn | Self::FadeOut => {
                let mut fade = clip.fade;
                if self == Self::FadeIn { fade.in_seconds = value; } else { fade.out_seconds = value; }
                if !fade.validate() { return Err("フェード時間は 0～100000 秒で入力してください"); }
                Ok(EditCommand::SetClipFade { clip_id, fade })
            }
            Self::EchoInterval | Self::EchoAttenuation => {
                let mut echo = clip.echo;
                if self == Self::EchoInterval {
                    if !(0.0..=2.0).contains(&value) { return Err("エコーの間隔は 0～2 秒で入力してください"); }
                    echo.interval = value;
                } else {
                    if !(0.0..=90.0).contains(&value) { return Err("エコーの減衰は 0～90 %で入力してください"); }
                    echo.attenuation = value;
                }
                if !echo.validate() { return Err("エコー設定が無効です"); }
                Ok(EditCommand::SetClipEcho { clip_id, echo })
            }
            Self::TimerOffset | Self::TimerRate => {
                let mut timer = clip.timer.ok_or("タイマーを選択してください")?;
                if self == Self::TimerOffset { timer.initial_value = value as f64; }
                else { timer.playback_rate = value as f64; }
                if !timer.valid() { return Err("タイマーの設定が範囲外です"); }
                Ok(timer.command(clip_id))
            }
            Self::FontSize => {
                if !TransformProperty::TextSize.range().contains(&value) || value.fract() != 0. {
                    return Err("文字サイズは 1 ～ 4096 の整数で入力してください");
                }
                let mut style = clip.text_style.clone().unwrap_or_default();
                style.font_size = value as u16;
                Ok(EditCommand::SetTextStyle { clip_id, style: Some(style) })
            }
        }
    }

    fn row(self, view: &Gallery, clip: &Clip, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
        let clip_id = clip.id;
        let (label, id, min, max, decimals, unit, saved) = match self {
            Self::GroupRange => {
                let Some(LayerItem::Group { range, .. }) = &clip.layer_item else { unreachable!() };
                ("対象レイヤー数", "group-range", 1., 999., 0, "", *range as f32)
            }
            Self::TransitionHold => match clip.transition_style {
                TransitionStyle::ColorFade { hold, .. } => ("色の保持時間", "transition-hold", 0., 100., 1, " %", hold),
                _ => unreachable!(),
            },
            Self::TimerOffset => ("初期値", "timer-offset", -100., 100., 2, " 秒", clip.timer.unwrap().initial_value as f32),
            Self::TimerRate => ("再生速度", "timer-rate", 0., 100., 1, " %", clip.timer.unwrap().playback_rate as f32),
            Self::FontSize => ("文字サイズ", "caption-size", 1., 256., 0, " px",
                clip.text_style.as_ref().unwrap_or(&document::TextStyle::default()).font_size as f32),
            Self::AudioTrack => ("音声トラック", "edit-audio-track", 0., 3., 0, "", clip.audio_track_index as f32),
            Self::Speed => ("再生速度", "edit-clip-playback", -400., 400., 1, " %", clip.playback.percent),

            Self::FadeIn => ("フェードイン", "edit-clip-fade-in", 0., 1., 2, " 秒", clip.fade.in_seconds),
            Self::FadeOut => ("フェードアウト", "edit-clip-fade-out", 0., 1., 2, " 秒", clip.fade.out_seconds),
            Self::EchoInterval => ("間隔", "clip-echo-interval", 0., 0.5, 2, " 秒", clip.echo.interval),
            Self::EchoAttenuation => ("減衰", "clip-echo-attenuation", 0., 90., 2, " %", clip.echo.attenuation),
        };
        let target = NumberTarget::Field(self);
        let value = target.display_value(view, clip_id, saved);
        inspector_row()
            .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child(label))
            .child(div().w(px(12.)))
            .child(number_input(view, clip_id, NumberTarget::Field(self), id, value,
                if self == Self::AudioTrack && value == 0. { "0（自動）".into() }
                else { format!("{value:.decimals$}{unit}") }, decimals, palette, cx))
            .child(div().w(px(6.)))
            .child(target.slider(view, clip_id, (id, clip_id as usize), saved, min, max, decimals, palette, cx))
    }

    fn affects_sound(self) -> bool {
        matches!(self, Self::FadeIn | Self::FadeOut | Self::Speed | Self::AudioTrack
            | Self::EchoInterval | Self::EchoAttenuation)
    }
}

#[test]
fn timer_numeric_edits_preserve_direction_format_and_other_values() {
    let mut clip = document::clip(17, "タイマー", 0, 90, ClipKind::Text);
    assert!(NumberField::TimerRate.command(&clip, 50.).is_err());
    let original = timer::Timer {
        format: timer::TimerFormat::Hhmmss, count_down: true, initial_value: -1.25, playback_rate: 125.,
    };
    clip.timer = Some(original);
    for (field, value, expected) in [
        (NumberField::TimerRate, 0., timer::Timer { playback_rate: 0., ..original }),
        (NumberField::TimerOffset, 5.5, timer::Timer { initial_value: 5.5, ..original }),
    ] {
        let EditCommand::ReplaceItemFields { changes } = field.command(&clip, value).unwrap() else { panic!() };
        assert!(matches!(changes.as_slice(), [(17, document::ItemReplacement::Timer(t))] if *t == expected));
    }
    for rate in [-0.1, 100_001., f32::NAN] {
        assert!(NumberField::TimerRate.command(&clip, rate).is_err());
    }
}

#[test]
fn transition_numeric_edits_keep_easing_color_and_slide_target() {
    let mut clip = document::clip(1, "transition", 0, 60, ClipKind::Image);
    clip.transition = Some(InterpolationMode::SineOut);
    let field = NumberField::TransitionHold;
    clip.transition_style = TransitionStyle::ColorFade { color_argb: 0x80765432, hold: 50. };
    assert!(field.command(&clip, -0.1).is_err());
    assert!(field.command(&clip, 100.1).is_err());
    let EditCommand::SetClipTransition { transition, style, .. } = field.command(&clip, 15.5).unwrap() else { panic!() };
    assert_eq!(transition, InterpolationMode::SineOut);
    assert_eq!(style, TransitionStyle::ColorFade { color_argb: 0x80765432, hold: 15.5 });
    let target = TransitionSide::After;
    for (initial, expected) in [
        (TransitionStyle::Slide { angle: 30., target }, TransitionStyle::Slide { angle: -450., target }),
        (TransitionStyle::DoubleOpenDoor { angle: 30., target }, TransitionStyle::DoubleOpenDoor { angle: -450., target }),
        (TransitionStyle::DoubleSlideDoor { angle: 30., target }, TransitionStyle::DoubleSlideDoor { angle: -450., target }),
    ] {
        clip.transition_style = initial;
        let mut project = Project::sample();
        project.tracks = vec![document::track(1, "transition", document::TrackKind::Mixed, vec![clip.clone()])];
        let edit = |value| EditCommand::SetTransform { clip_id: Some(1), property: TransformProperty::TransitionAngle, value };
        project.execute(edit(-450.)).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_style, expected);
        assert_eq!(project.tracks[0].clips[0].transition, Some(InterpolationMode::SineOut));
        assert!(project.execute(edit(100001.)).is_err());
    }
}

#[test]
fn inspector_echo_fields_preserve_other_values_and_reject_out_of_range_input() {
    let mut clip = document::clip(1, "audio", 0, 90, ClipKind::Audio);
    clip.echo = document::ClipEcho { enabled: true, interval: 0.2, attenuation: 35. };
    for (field, value) in [
        (NumberField::EchoInterval, -0.01),
        (NumberField::EchoInterval, 2.01),
        (NumberField::EchoAttenuation, -0.01),
        (NumberField::EchoAttenuation, 90.01),
    ] {
        assert!(field.command(&clip, value).is_err());
    }
    let EditCommand::SetClipEcho { echo, .. } = NumberField::EchoInterval.command(&clip, 1.5).unwrap()
        else { panic!("expected an echo change") };
    assert_eq!(echo, document::ClipEcho { enabled: true, interval: 1.5, attenuation: 35. });
    let EditCommand::SetClipEcho { echo, .. } = NumberField::EchoAttenuation.command(&clip, 70.25).unwrap()
        else { panic!("expected an echo change") };
    assert_eq!(echo, document::ClipEcho { enabled: true, interval: 0.2, attenuation: 70.25 });
}

#[test]
fn inspector_font_size_keeps_other_style_and_depth() {
    let mut clip = document::clip(1, "caption", 0, 30, ClipKind::Text);
    clip.depth.z = 35.;
    clip.text_style = Some(document::TextStyle { bold: true, italic: true, ..Default::default() });
    for value in [0., 12.5, 4097.] {
        assert!(NumberField::FontSize.command(&clip, value).is_err());
    }
    for size in [1, 512, 4096] {
        let EditCommand::SetTextStyle { style: Some(style), .. } = NumberField::FontSize.command(&clip, size as f32).unwrap()
            else { panic!("expected a text style change") };
        assert_eq!(style, document::TextStyle { font_size: size, bold: true, italic: true, ..Default::default() });
    }
}

#[test]
fn inspector_audio_and_fade_change_only_the_target_value() {
    let mut clip = document::clip(1, "audio", 0, 90, ClipKind::Audio);
    clip.sound.pan = -35.;
    clip.fade.in_seconds = 0.35;
    clip.playback.looped = true;
    clip.playback.preserve_pitch = true;
    for invalid in [-1., 1.5, 100_001.] { assert!(NumberField::AudioTrack.command(&clip, invalid).is_err()); }
    for index in [0, 1, 2, 100_000] {
        assert!(matches!(NumberField::AudioTrack.command(&clip, index as f32),
            Ok(EditCommand::SetAudioTrackIndex { clip_id: 1, index: n }) if n == index));
    }
    for speed in [0.01, -100_001.] { assert!(NumberField::Speed.command(&clip, speed).is_err()); }
    for speed in [0., 0.1, -0.1, -25., 25., 137.5, -400., 800., -100_000., 100_000.] {
        let EditCommand::SetClipPlayback { playback, .. } = NumberField::Speed.command(&clip, speed).unwrap() else { panic!() };
        assert_eq!((playback.percent, playback.looped, playback.preserve_pitch), (speed, true, true));
    }
    for field in [NumberField::FadeIn, NumberField::FadeOut] {
        assert!(field.command(&clip, -101.).is_err());
        assert!(field.command(&clip, 100001.).is_err());
    }
    let EditCommand::SetClipFade { fade, .. } = NumberField::FadeOut.command(&clip, 1.5).unwrap() else { panic!() };
    assert_eq!((fade.in_seconds, fade.out_seconds), (0.35, 1.5));
}

fn titlebar_button(
    icon: Icon,
    hint: &'static str,
    id: &'static str,
    width: f32,
    palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let action: Rc<ButtonAction> = Rc::new(on_click);
    controls::toolbar_button(id, "", palette.theme()).w(px(width)).px_0().justify_center()
        .child(icon.view(palette.foreground).size(px(13.)))
        .tooltip(move |_, app| app.new(|_| EditorTooltip { text: hint.into(), theme: palette.theme() }).into())
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
}
fn transform_controls(
    view: &Gallery, clip_id: u64, name: &'static str, property: Property, value: f32,
    minimum: f32, maximum: f32, unit: &'static str, palette: Palette, cx: &mut Context<Gallery>,
) -> gpui::Div {
    let position = ((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0);
    inspector_row()
        .on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
            view.toggle_menu(EditorMenu::PropertyContext { position: event.position, clip_id, property }, window, cx);
            cx.stop_propagation();
        }))
        .child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child(name))
        .child(div().w(px(12.)))
        .child(number_input(view, clip_id, NumberTarget::Transform(property), name, value,
            if property == Property::SuperformulaM { format!("{value:.0}") } else { format!("{value:.1} {unit}") }, 1, palette, cx))
        .child(slider(name, clip_id, position, minimum, maximum, property, palette, cx))
}

fn property_row(
    view: &Gallery,
    clip_id: u64,
    name: &'static str,
    property: Property,
    value: f32,
    minimum: f32,
    maximum: f32,
    unit: &'static str,
    palette: Palette,
    keys: &[document::Keyframe],
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let next = keys.partition_point(|key| key.frame <= view.project.current_frame);
    let at = next.checked_sub(1).map(|i| keys[i]).filter(|key| key.frame == view.project.current_frame);
    let (frame, label) = if keys.len() < 2 {
        (view.project.current_frame, "なし")
    } else {
        let key = keys[next.saturating_sub(1).min(keys.len() - 2)];
        (key.frame, interpolation_label(key.interpolation))
    };
    let value = at.map_or(value, |key| key.value);
    let toggle_keyframe = cx.listener(move |view, _, _, cx| {
        property_menu::toggle_keyframe(view, clip_id, property, cx);
    });
    transform_controls(view, clip_id, name, property, value, minimum, maximum, unit, palette, cx)
        .child(div().w(px(8.)))
        .child(property_keyframe_button(
            if at.is_some() { "−" } else { "+" },
            format!("keyframe-{}", name),
            palette,
            toggle_keyframe,
        ))
        .child(controls::button((name, 0usize), label, palette.theme())
                .ml(px(4.)).w(px(48.)).min_w(px(0.)).h(px(18.)).px(px(0.)).text_size(px(10.))
                .focusable().tab_stop(true)
                .focus(|style| style.border_dashed().border_color(palette.foreground))
                .on_key_down(|event, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") { cx.stop_propagation(); }
                })
                .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                    view.toggle_menu(EditorMenu::Interpolation { position: event.position(), clip_id, property, frame }, window, cx);
                })))
}
fn slider(
    id: &'static str,
    clip_id: u64,
    position: f32,
    minimum: f32,
    maximum: f32,
    property: Property,
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let span = maximum - minimum;
    controls::edit_slider((id, clip_id as usize), position, property.step() / span, palette.theme(),
        cx.listener(move |view, &(fraction, commit): &(f32, bool), _, cx| {
            if view.selected_clip != Some(clip_id) {
                return;
            }
            if view.property_drag.as_ref().is_some_and(|(active_clip, ..)| *active_clip != clip_id)
                && finish_property_drag(view)
            {
                schedule_autosave(view, cx);
            }
            let value = minimum + fraction * span;
            let value = match property {
                Property::SuperformulaM => value.round(),
                Property::SuperformulaN => (value * 10.).round() / 10.,
                _ => value,
            };
            // Playback may advance between pointer events. One drag edits one frame.
            let frame = view.property_drag.get_or_insert((clip_id, view.project.current_frame, None)).1;
            if view.project.value_at(clip_id, property.model_property(), frame) != Some(value)
                || property.needs_group_change(view, value, frame) {
                let command = property.command(view, value, frame);
                if let Ok(inverse) = view.project.execute(command) {
                    view.property_drag.as_mut().unwrap().2.get_or_insert(inverse);
                    schedule_preview(view, cx);
                }
            }
            if commit && finish_property_drag(view) {
                schedule_autosave(view, cx);
            }
            cx.notify();
        }))
        .on_scroll_wheel(NumberTarget::Transform(property).wheel(cx, (id, clip_id).into(), clip_id, 1))
}

struct DragPreview;
struct ScrollTimeline;

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.))
    }
}

fn action_button_sized(
    label: impl Into<SharedString> + 'static,
    id: String,
    palette: Palette,
    width: f32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let action: Rc<ButtonAction> = Rc::new(on_click);
    controls::button(SharedString::from(id), label, palette.theme())
        .w(px(width)).min_w(px(0.)).h(px(20.)).px(px(0.)).text_size(px(10.))
        .focusable().tab_stop(true)
        .focus(|style| style.border_dashed().border_color(palette.foreground))
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
}

fn key_navigation(clip: &Clip, frames: impl Iterator<Item = u64>, frame: u64, id: &'static str, palette: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let mut prev = None;
    let mut next = None;
    for key in frames {
        let key = key.clamp(clip.start_frame, clip.start_frame + clip.duration_frames);
        if key < frame && prev.is_none_or(|p| p < key) { prev = Some(key); }
        if key > frame && next.is_none_or(|n| n > key) { next = Some(key); }
    }
    div().flex().gap(px(3.)).items_center().children([("前", prev), ("次", next)].into_iter().enumerate().map(|(i, (label, target))| {
        controls::button((id, i), label, palette.theme())
            .min_w(px(0.)).w(px(28.)).px(px(0.)).h(px(19.)).text_size(px(11.))
            .when(target.is_none(), |b| b.opacity(0.4))
            .when_some(target, |b, frame| {
                let action: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
                    set_playhead(view, frame, cx);
                    reveal_playhead(view, window);
                }));
                b.focusable().tab_stop(true).on_click(button_click_handler(action.clone())).on_key_down(button_key_handler(action))
            })
    }))
}

fn property_keyframe_button(
    label: &'static str,
    id: String,
    palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let action: Rc<ButtonAction> = Rc::new(on_click);
    controls::button(SharedString::from(id), label, palette.theme())
        .w(px(18.)).min_w(px(0.)).h(px(18.)).px(px(0.)).text_size(px(10.))
        .focusable().tab_stop(true)
        .focus(|style| style.border_dashed().border_color(palette.foreground))
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
}
fn adjust_snap_distance(distance: f32, decrease: bool) -> f32 {
    if decrease { (distance / 2.).max(1.) } else { (distance * 2.).min(4096.) }
}

#[test]
fn snap_distance_shift_decreases_and_limits_stay_finite() {
    assert_eq!(adjust_snap_distance(8., true), 4.);
    assert_eq!(adjust_snap_distance(1., true), 1.);
    assert_eq!(adjust_snap_distance(2048., false), 4096.);
    assert_eq!(adjust_snap_distance(f32::MAX, false), 4096.);
}

fn timeline_toolbar(
    view: &Gallery,
    palette: Palette,
    width: f32,
    end: u64,
    cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let (timeline_snap, timeline_zoom) = (view.timeline_snap, view.timeline_zoom);
    let frame_image_menu_open = matches!(view.open_menu, Some(EditorMenu::FrameImage(_)));
    let add = cx.listener(|view, _, _, cx| add_text_clip(view, None, cx));
    let remove = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Delete, window, cx));
    let undo = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Undo, window, cx));
    let redo = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Redo, window, cx));
    let move_left = cx.listener(|this, _, _, cx| {
        if move_selected(this, -1) { schedule_autosave(this, cx); }
        cx.notify();
    });
    let move_right = cx.listener(|this, _, _, cx| {
        if move_selected(this, 1) { schedule_autosave(this, cx); }
        cx.notify();
    });
    let split_at_playhead = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::Split { all_tracks: false }, window, cx));
    let trim_head = cx.listener(|this, _, window, cx| run_editor_command(this, EditorCommand::TrimHead, window, cx));
    let trim_shorter = cx.listener(|this, _, _, cx| trim_selected(this, -1, cx));
    let trim_longer = cx.listener(|this, _, _, cx| trim_selected(this, 1, cx));
    let next_frame = cx.listener(|this, _, _, cx| {
        set_playhead(this, this.project.current_frame.saturating_add(1), cx);
    });
    let pan = |direction: f64| cx.listener(move |view, _, _, cx| {
        let shift = direction * 0.8 * f64::from(width) / f64::from(view.timeline_zoom);
        view.set_timeline_start(timeline_offset(view.timeline_start(), shift, width, end, view.timeline_zoom));
        cx.notify();
    });
    let pan_left = pan(-1.);
    let pan_right = pan(1.);
    let zoom_changed = cx.listener(move |this, position: &f32, _, cx| {
        zoom_timeline(this, timeline_zoom_from_position(*position), None, width, end);
        cx.notify();
    });
    let zoom_slider_position = timeline_zoom_position(timeline_zoom);
    let guides: Rc<ButtonAction> = Rc::new(cx.listener(|view, _, _, cx| toggle_timeline_guides(view, cx)));
    controls::toolbar(palette.theme()).id("timeline-toolbar")
        .h(px(26.)).gap(px(1.)).px(px(2.)).min_w_0().overflow_x_scroll().overflow_y_hidden().border_b_1()
        .border_color(palette.border)
        .child(
            div()
                .h(px(20.))
                .flex()
                .items_center()
                .gap(px(2.))
                .flex_none()
                .on_scroll_wheel(wheel::number(cx, "timeline-zoom", move |view, steps, _, cx| {
                    zoom_timeline(view, view.timeline_zoom * 1.125_f32.powf(steps), None, width, end);
                    cx.notify();
                }))
                .child(Icon::Zoom.view(palette.foreground))
                .child(file_button(format!("{}%", zoom_label(timeline_zoom * 100.)), "timeline-zoom-reset", palette,
                    cx.listener(move |view, _, _, cx| {
                        zoom_timeline(view, 1., None, width, end);
                        cx.notify();
                    })).w(px(58.)).text_size(px(10.)))
                .child(
                    controls::seek_slider("timeline-zoom-track", zoom_slider_position, 0.0064, palette.theme(), zoom_changed)
                        .flex_basis(px(60.)).flex_none(),
                )
                .children([("全体", false), ("選択", true)].map(|(label, selection)| {
                    file_button(label, ("timeline-fit", selection as usize), palette,
                        cx.listener(move |view, _, _, cx| {
                            fit_timeline(view, selection, width, end);
                            cx.notify();
                        })).min_w_0().w(px(32.)).px_0().text_size(px(11.))
                })),
        )
        .child(div().w(px(6.)))
        .child(tool_button(Icon::AddVoice, "ボイスを追加", "add-voice", palette, true,
            cx.listener(|view, _, window, cx| add_voice(view, window, cx))))
        .child(tool_button(Icon::AddText, "テキストを追加", "add-text-clip", palette, true, add))
        .children([
            (Icon::AddVideo, "add-video", "動画を追加", ClipKind::Video),
            (Icon::AddAudio, "add-audio", "音声を追加", ClipKind::Audio),
            (Icon::AddImage, "add-image", "画像を追加", ClipKind::Image),
        ].map(|(glyph, id, title, kind)| {
            tool_button(glyph, title, id, palette, true, cx.listener(move |view, _, _, cx| open_media_import(view, Some(kind), title, cx)))
        }))
        .child(tool_button(Icon::AddShape, "図形を追加", "add-shape-item", palette, true, cx.listener(|view, _, _, cx| {
            add_shape_clip(view, document::Shape::default().kind, None, cx);
        })))
        .children([
            (Icon::AddPortrait, "add-portrait", "立ち絵を追加", document::PortraitRole::Base),
            (Icon::AddExpression, "add-expression", "表情を追加", document::PortraitRole::Expression),
        ].map(|(glyph, id, title, role)| {
            tool_button(glyph, title, id, palette, true, cx.listener(move |view, _, window, cx| add_character_item(view, role, None, window, cx)))
        }))
        .children(control_items().map(|(glyph, id, name, item)| {
            tool_button(glyph, name, id, palette, true, cx.listener(move |view, _, _, cx| {
                add_control_clip(view, None, Some(item.clone()), name, cx);
            }))
        }))
        .child(tool_button(Icon::Transition, "トランジションを追加", "add-transition-item", palette, true, cx.listener(|view, _, _, cx| {
            add_transition_clip(view, None, cx);
        })))
        .child(tool_button(Icon::Scene, "シーンを追加", "add-scene-item", palette, true, cx.listener(|view, _, window, cx| {
            view.toggle_menu(EditorMenu::SceneSource { adding: true }, window, cx);
        })))
        .child(editor_combo_trigger("timeline-waveform", "波形", palette.theme(),
            matches!(view.open_menu, Some(EditorMenu::Waveform(_))), EditorMenu::Waveform, cx)
            .h(px(22.)).w(px(40.)).min_w(px(40.)).text_size(px(10.)))
        .child(controls::button_with_state("timeline-guides", "", palette.theme(), controls::ButtonState {
                selected: view.project.grid.map_or(view.timeline_guides, |g| g.enabled), ..Default::default()
            }).size(px(20.)).min_w(px(0.)).px_0().flex_shrink_0()
            .child(Icon::Guides.view(palette.foreground))
            .focusable().tab_stop(true)
            .on_click(button_click_handler(guides.clone()))
            .on_key_down(button_key_handler(guides))
            .tooltip(move |_, app| app.new(|_| EditorTooltip {
                text: "タイムラインの縦ガイドを切り替え".into(), theme: palette.theme(),
            }).into()))
        .child(tool_button(Icon::Template, "テンプレートを挿入", "insert-template", palette, true, cx.listener(|view, _, window, cx| template_actions::insert(view, window, cx))))
        .child(icon_combo_trigger("recent-media", Icon::Recent, palette,
            matches!(view.open_menu, Some(EditorMenu::RecentMedia(_))), EditorMenu::RecentMedia, cx)
            .h(px(22.)).w(px(38.)).min_w(px(38.)).text_size(px(12.))
            .tooltip(move |_, app| app.new(|_| EditorTooltip { text: "最近使った素材".into(), theme: palette.theme() }).into()))
        .child(tool_button(Icon::Undo, "元に戻す", "undo-edit", palette, view.history.can_undo(), undo))
        .child(tool_button(Icon::Redo, "やり直す", "redo-edit", palette, view.history.can_redo(), redo))
        .child(tool_button(Icon::Delete, "選択アイテムを削除", "delete-clip", palette, true, remove))
        .child(tool_button(Icon::MoveLeft, "選択アイテムを左へ移動", "move-clip-left", palette, true, move_left))
        .child(tool_button(Icon::MoveRight, "選択アイテムを右へ移動", "move-clip-right", palette, true, move_right))
        .child(tool_button(Icon::Split, "再生位置で分割", "split-at-playhead", palette, true, split_at_playhead))
        .child(tool_button(Icon::TrimHead, "先頭を再生位置までトリミング", "trim-head-to-playhead", palette, true, trim_head))
        .child(tool_button(Icon::TrimShorter, "選択アイテムを短くする", "trim-clip-shorter", palette, true, trim_shorter))
        .child(tool_button(Icon::TrimLonger, "選択アイテムを長くする", "trim-clip-longer", palette, true, trim_longer))
        .child(tool_button(Icon::PanLeft, "タイムラインを左へ移動", "timeline-pan-left", palette, true, pan_left))
        .child(tool_button(Icon::PanRight, "タイムラインを右へ移動", "timeline-pan-right", palette, true, pan_right))
        .child(tool_button(Icon::StepForward, "次のフレームへ", "next-frame", palette, true, next_frame))
        .child(controls::toolbar_separator(palette.theme()))
        .children([
            (Icon::SelectLeft, "select-left-items", "再生位置より左を選択 (Ctrl+Shift+←)", EditorCommand::SelectSide { right: false }),
            (Icon::SelectRight, "select-right-items", "再生位置以降を選択 (Ctrl+Shift+→)", EditorCommand::SelectSide { right: true }),
            (Icon::SelectAll, "select-all-items", "すべてのアイテムを選択 (Ctrl+A)", EditorCommand::SelectAll),
        ].map(|(glyph, id, text, command)| {
            tool_button(glyph, text, id, palette, true, cx.listener(move |view, _, window, cx| {
                run_editor_command(view, command, window, cx);
            }))
        }))
        .child(file_button(if timeline_snap { "吸着 ON" } else { "吸着 OFF" }, "timeline-snap", palette,
            cx.listener(|view, _, _, cx| {
                view.timeline_snap = !view.timeline_snap;
                save_workspace(view);
                cx.notify();
            })).min_w_0().px(px(3.)))
        .child(file_button(format!("距離 {:.0}px", view.snap_distance), "timeline-snap-distance", palette,
            cx.listener(|view, event: &gpui::ClickEvent, _, cx| {
                view.snap_distance = adjust_snap_distance(view.snap_distance, event.modifiers().shift);
                save_workspace(view);
                cx.notify();
            })).min_w_0().px(px(3.)).on_scroll_wheel(wheel::control(cx, "snap-distance", |view, steps, _, cx| {
                view.snap_distance = (view.snap_distance + steps as f32).clamp(1., 4096.);
                save_workspace(view);
                cx.notify();
            })))
        .child(file_button(format!("範囲 {}L", view.layer_distance), "timeline-snap-layers", palette,
            cx.listener(|view, event: &gpui::ClickEvent, _, cx| {
                view.layer_distance = if event.modifiers().shift {
                    view.layer_distance.saturating_sub(1)
                } else {
                    view.layer_distance.saturating_add(1)
                };
                save_workspace(view);
                cx.notify();
            })).min_w_0().px(px(3.)).on_scroll_wheel(wheel::control(cx, "snap-layers", |view, steps, _, cx| {
                view.layer_distance = view.layer_distance.saturating_add_signed(steps);
                save_workspace(view);
                cx.notify();
            })))
        .child(editor_combo_trigger("timeline-frame-image", "画像", palette.theme(), frame_image_menu_open, EditorMenu::FrameImage, cx)
            .h(px(22.)).w(px(49.)).min_w(px(49.)).text_size(px(11.)))
}

fn control_items() -> [(Icon, &'static str, &'static str, LayerItem); 3] {
    [
        (Icon::AddFilter, "add-filter", "部分フィルタ", LayerItem::Effect { mask: document::Shape::default(), invert: false, blur: 0. }),
        (Icon::FrameBuffer, "add-frame-buffer", "フレームバッファ", LayerItem::FrameBuffer { clear_background: false, alpha: false, frame_out: false }),
        (Icon::GroupControl, "add-group-control", "グループ制御", LayerItem::Group { range: 50, group_only: false, composite: false,
            audio_composite: false, center: "ScreenCenter".into() }),
    ]
}

fn timeline_ruler(
    playhead_frame: u64,
    zoom: f32,
    origin_frame: u64,
    timeline_window_x: f32,
    inset: f32,
    frame_rate_num: u32,
    frame_rate_den: u32,
    marks: &[(u64, f32, u64)],
    palette: Palette,
    cx: &mut Context<Gallery>,
) -> impl IntoElement + use<> {
    let seek = cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
        // The ruler starts after the fixed-width track header.
        let local_x = (f32::from(event.position.x) - timeline_window_x).max(0.0);
        let frame = origin_frame.saturating_add((local_x / zoom).round() as u64);
        set_playhead(this, frame, cx);
        this.status = "Playhead moved";
    });
    let tick_color = if palette.is_dark {
        rgba(0xe4e4e499)
    } else {
        rgba(0x25252599)
    };
    let marks = marks.iter().map(|&(frame, x, index)| {
            let major = index % 10 == 0;
            div().absolute().left(px(x)).top_0().bottom_0()
                .child(div().absolute().bottom_0().w(px(0.6))
                    .h(px(if major { 14. } else if index % 5 == 0 { 9. } else { 5. }))
                    .bg(tick_color))
                .when(major, |mark| mark.child(div().absolute().top_0().left(px(2.))
                    .whitespace_nowrap().text_size(px(9.3))
                    .child(format_time(frame, frame_rate_num, frame_rate_den))))
        });
    div()
        .h_full()
        .flex_1()
        .relative()
        .overflow_hidden()
        .bg(palette.surface)
        .border_b_1()
        .border_color(palette.border)
        .children(marks)
        .children(playhead_frame.checked_sub(origin_frame).map(|offset|
            div().absolute().left(px(offset as f32 * zoom - inset)).bottom_0()
                .h(px(14.)).w(px(1.)).bg(rgb(0xe94b4b))
        ))
        .on_mouse_down(MouseButton::Left, seek)
}

fn ruler_marks(num: u32, den: u32, zoom: f32, origin: u64, width: f32) -> impl Iterator<Item = (u64, f32, u64)> {
    let zoom = zoom.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
    let (num, den) = (u64::from(num), u64::from(den.max(1)));
    let target = ((13.0 / zoom) as u64).max(1);
    let span = (1..120).filter(|frame| num % (frame * 10 * den) == 0)
        .chain([1, 2, 5, 10, 15, 20, 30, 60, 120, 300, 600, 900, 1200, 1800, 3600,
            7200, 14400, 21600, 43200, 86400].into_iter().filter_map(|seconds| {
                let frames = seconds * num;
                (den != 1 || frames % 10 == 0).then_some((frames + 5 * den) / (10 * den))
            }))
        .filter(|span| span * 10 >= target * 7)
        .min_by_key(|span| span.abs_diff(target))
        .unwrap_or(target);
    std::iter::successors(Some(origin.div_ceil(span)), |index| index.checked_add(1)).map_while(move |index| {
        let frame = index.checked_mul(span)?;
        let x = (frame - origin) as f32 * zoom;
        (x <= width).then_some((frame, x, index))
    })
}

#[test]
fn ruler_keeps_ticks_on_absolute_frames_at_different_zoom_and_rates() {
    assert_eq!(ruler_marks(60, 1, 1.0, 0, 125.).last(), Some((120, 120., 10)));
    assert_eq!(ruler_marks(60, 1, 1.0, 115, 10.).collect::<Vec<_>>(), [(120, 5., 10)]);
    assert_eq!(ruler_marks(60, 1, 2.0, 115, 10.).last(), Some((120, 10., 20)));
    assert_eq!(ruler_marks(30_000, 1001, 1.0, 0, 125.).last(), Some((120, 120., 8)));
}

fn zoom_label(value: f32) -> String {
    let precision = if value < 0.01 { 5 } else if value < 1. { 3 } else if value < 100. { 2 } else { 1 };
    let mut label = format!("{value:.precision$}");
    label.truncate(label.trim_end_matches('0').trim_end_matches('.').len());
    label
}

fn timeline_scrollbar(width: f32, end: u64, scale: f32) -> (f64, f32) {
    let visible = f64::from(width) / f64::from(scale);
    let max_origin = (end as f64 - visible).max(0.);
    let thumb = width * (visible / (visible + max_origin)) as f32;
    (max_origin, thumb.max(24.).min(width))
}

fn timeline_offset(origin: f64, shift: f64, width: f32, end: u64, scale: f32) -> f64 {
    (origin + shift).clamp(0., timeline_scrollbar(width, end, scale).0)
}

fn fit_range(start: u64, stop: u64, width: f32, end: u64) -> (f32, f64) {
    let span = stop.saturating_sub(start).max(1) as f64;
    let scale = (((width - 2.).max(1.) as f64 / span) as f32).clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
    let origin = timeline_offset(start as f64, (span - f64::from(width) / f64::from(scale)) * 0.5, width, end, scale);
    (scale, origin)
}

fn fit_timeline(view: &mut Gallery, selection: bool, width: f32, end: u64) {
    let (start, stop) = if selection {
        let ids = clip_selection::selected(view);
        let Some(range) = view.project.tracks.iter().flat_map(|t| &t.clips)
            .filter(|clip| ids.contains(&clip.id))
            .map(|clip| (clip.start_frame, clip.start_frame.saturating_add(clip.duration_frames)))
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d))) else {
                view.status = "表示するアイテムを選択してください";
                return;
            };
        range
    } else { (0, end) };
    let (scale, origin) = if end == 0 { (1., 0.) } else { fit_range(start, stop, width, end) };
    view.timeline_zoom = scale;
    view.set_timeline_start(origin);
    view.status = if selection { "選択範囲を表示しました" } else { "タイムライン全体を表示しました" };
}

fn zoom_timeline(view: &mut Gallery, scale: f32, cursor: Option<f32>, width: f32, end: u64) {
    let scale = scale.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
    let old = f64::from(view.timeline_zoom);
    let origin = view.timeline_start();
    let anchor = cursor.map(f64::from).unwrap_or_else(|| {
        let playhead = (view.project.current_frame as f64 - origin) * old;
        if (0.0..=f64::from(width)).contains(&playhead) { playhead } else { f64::from(width) / 2. }
    });
    view.set_timeline_start(timeline_offset(origin, anchor / old - anchor / f64::from(scale), width, end, scale));
    view.timeline_zoom = scale;
    view.status = "タイムラインの倍率を変更しました";
}

fn timeline_pan(event: &gpui::ScrollWheelEvent, header: bool, height: f32) -> gpui::Point<f32> {
    if let Some(delta) = wheel::pixels(event.delta) {
        let (x, y) = (f32::from(delta.x), f32::from(delta.y));
        return if event.shift && x == 0. { gpui::point(y, 0.) } else { gpui::point(x, y) };
    }
    if header || event.alt {
        gpui::point(0., wheel::zoom(event) * height)
    } else {
        gpui::point(wheel::zoom(event) * 120., 0.)
    }
}

fn timeline_wheel(view: gpui::WeakEntity<Gallery>, width: f32, end: u64) -> impl IntoElement {
    gpui::canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &gpui::ScrollWheelEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Capture || !hitbox.should_handle_scroll(window) { return; }
                let x = f32::from(event.position.x - hitbox.bounds.left()) - TIMELINE_WINDOW_X;
                let _ = view.update(cx, |view, cx| {
                    if view.clip_drag.is_some() || view.open_menu.is_some() || popup::has_modal(view) { return; }
                    cx.stop_propagation();
                    if wheel::modified(event) && x < 0. {
                        let Some(steps) = view.wheel_steps.take(event, &"layer-height".into(), window.window_handle().window_id()) else { return };
                        let height = (view.layer_height + steps as f32).clamp(14., MAX_LAYER_HEIGHT);
                        if height == view.layer_height { return; }
                        set_layer_height(view, height);
                        save_workspace(view);
                    } else if wheel::modified(event) {
                        let ticks = wheel::zoom(event);
                        if ticks == 0. { return; }
                        let scale = view.timeline_zoom * 1.125_f32.powf(ticks);
                        zoom_timeline(view, scale, Some(x.min(width)), width, end);
                    } else {
                        let delta = timeline_pan(event, x < 0., view.layer_height);
                        if delta.x != 0. {
                            let shift = -f64::from(delta.x) / f64::from(view.timeline_zoom);
                            view.set_timeline_start(timeline_offset(view.timeline_start(), shift, width, end, view.timeline_zoom));
                        }
                        if delta.y != 0. {
                            let scroll = view.timeline_scroll_handle();
                            let offset = scroll.offset();
                            let y = (offset.y + px(delta.y)).clamp(-scroll.max_offset().height, px(0.));
                            scroll.set_offset(gpui::point(offset.x, y));
                        }
                    }
                    cx.notify();
                });
            });
        },
    ).absolute().inset_0()
}

#[test]
fn timeline_pan_preserves_trackpad_axes_and_mouse_layer_steps() {
    let mut event = gpui::ScrollWheelEvent {
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(-0.25), px(1.5))), ..Default::default()
    };
    assert_eq!(timeline_pan(&event, false, 32.), gpui::point(-0.25, 1.5));
    assert_eq!(timeline_pan(&event, true, 32.), gpui::point(-0.25, 1.5));
    event.delta = gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2.)));
    event.modifiers.shift = true;
    assert_eq!(timeline_pan(&event, false, 32.), gpui::point(-2., 0.));
    event.modifiers.shift = false;
    event.delta = gpui::ScrollDelta::Lines(gpui::point(0., if cfg!(target_os = "macos") { -1. } else { -3. }));
    assert_eq!(timeline_pan(&event, false, 32.), gpui::point(-120., 0.));
    assert_eq!(timeline_pan(&event, true, 32.), gpui::point(0., -32.));
    event.modifiers.alt = true;
    assert_eq!(timeline_pan(&event, false, 24.), gpui::point(0., -24.));
}

#[test]
fn timeline_offset_preserves_zoom_anchor_and_stops_at_both_ends() {
    assert_eq!(timeline_offset(100., 200. / 2. - 200. / 4., 600., 900, 4.), 150.);
    assert_eq!(timeline_offset(150., -50., 600., 900, 2.), 100.);
    assert_eq!(timeline_offset(30., -120., 600., 900, 1.), 0.);
    assert_eq!(timeline_offset(290., 120., 600., 900, 1.), 300.);
    assert_eq!(timeline_offset(290., 120., 600., 900, 0.5), 0.);
    assert_eq!(timeline_offset(100., 0.25 / 1024., 600., 900, 1024.), 100. + 0.25 / 1024.);
}

#[test]
fn timeline_fit_spans_long_projects_and_one_frame_selections() {
    let (scale, origin) = fit_range(0, 30_000_000, 800., 30_000_000);
    assert_eq!(origin, 0.);
    assert!((scale * 30_000_000. - 798.).abs() < 0.001);
    assert_eq!(timeline_scrollbar(800., 30_000_000, scale), (0., 800.));
    let (scale, origin) = fit_range(757, 758, 2048., 1000);
    assert_eq!(scale, MAX_TIMELINE_ZOOM);
    assert_eq!(origin, 756.5);
    assert_eq!(zoom_label(MIN_TIMELINE_ZOOM * 100.), "0.001");
    assert_eq!(zoom_label(100.), "100");
    assert!(ruler_marks(60, 1, MIN_TIMELINE_ZOOM, 0, 1920.).count() < 220);
}

fn timeline_zoom_from_position(position: f32) -> f32 {
    let position = position.clamp(0.0, 1.0);
    MIN_TIMELINE_ZOOM * (MAX_TIMELINE_ZOOM / MIN_TIMELINE_ZOOM).powf(position)
}

fn timeline_zoom_position(zoom: f32) -> f32 {
    let zoom = zoom.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
    (zoom / MIN_TIMELINE_ZOOM).ln() / (MAX_TIMELINE_ZOOM / MIN_TIMELINE_ZOOM).ln()
}

#[test]
fn timeline_zoom_slider_covers_safe_range_and_round_trips() {
    assert_eq!(timeline_zoom_from_position(0.), MIN_TIMELINE_ZOOM);
    assert!((timeline_zoom_from_position(1.) - MAX_TIMELINE_ZOOM).abs() < 0.001);
    for zoom in [MIN_TIMELINE_ZOOM, 0.1, 1., 8., 64., MAX_TIMELINE_ZOOM] {
        assert!((timeline_zoom_from_position(timeline_zoom_position(zoom)) - zoom).abs() < 0.001);
    }
}

fn toggle_playback(gallery: &mut Gallery, cx: &mut Context<Gallery>) {
    gallery.is_playing = !gallery.is_playing;
    gallery.playback_generation = gallery.playback_generation.wrapping_add(1);
    let generation = gallery.playback_generation;
    let timeline_end = export_range::scene_frames(&gallery.project);
    schedule_preview(gallery, cx);
    if gallery.is_playing {
        if gallery.project.current_frame >= timeline_end {
            gallery.project.current_frame = timeline_end;
            gallery.is_playing = false;
            gallery.status = "Playback reached end";
            kill_audio_child(gallery);
            return;
        }
        gallery.playback_started_at = Some(std::time::Instant::now());
        launch_audio_playback(gallery, generation, cx);
        spawn_playback_clock(gallery, generation, timeline_end, cx);
    } else {
        gallery.playback_started_at = None;
        kill_audio_child(gallery);
    }
}

fn finish_preview_playback(view: &mut Gallery, stopped_at: u64, cx: &mut Context<Gallery>) {
    view.project.current_frame = if view.repeat_preview { view.playback_start_frame } else { stopped_at };
    if view.timeline_origin_frame >= view.project.current_frame {
        view.timeline_origin_frame = view.project.current_frame;
        view.timeline_fraction = 0.;
    }
    toggle_playback(view, cx);
}

fn spawn_playback_clock(
    gallery: &mut Gallery,
    generation: u64,
    timeline_end: u64,
    cx: &mut Context<Gallery>,
) {
    let started_at = gallery.playback_started_at.unwrap_or_else(std::time::Instant::now);
    let start_frame = gallery.project.current_frame;
    gallery.playback_start_frame = start_frame;
    let fps_num = gallery.project.frame_rate_num.max(1);
    let fps_den = gallery.project.frame_rate_den.max(1);
    let speed = gallery.preview_speed;
    cx.spawn(async move |this, cx| {
        loop {
            Timer::after(std::time::Duration::from_millis(16)).await;
            let keep_running = this
                .update(cx, |this, cx| {
                    if !this.is_playing || this.playback_generation != generation {
                        return false;
                    }
                    let next_frame = playback_clock::frame_at(
                        start_frame,
                        started_at.elapsed(),
                        fps_num,
                        fps_den,
                        timeline_end,
                        speed,
                    );
                    if next_frame >= timeline_end {
                        finish_preview_playback(this, timeline_end, cx);
                        this.status = "Playback reached end";
                        cx.notify();
                        return false;
                    }
                    let levels_changed = this.audio_child.as_mut().is_some_and(|p| p.meter.update());
                    if next_frame != this.project.current_frame {
                        this.project.current_frame = next_frame;
                        queue_preview(this, false, cx);
                        cx.notify();
                    } else if levels_changed {
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if !keep_running {
                break;
            }
        }
    })
    .detach();
}

fn move_selected(view: &mut Gallery, direction: i64) -> bool {
    let Some((_, clip)) = selected_clip_in_project(view) else { return false };
    let start = clip.start_frame;
    let mut motion = ClipMotion::new(view, start, px(0.));
    let step = (view.project.frame_rate_num / view.project.frame_rate_den.max(1)).max(1);
    motion.target = start.saturating_add_signed(i64::from(step) * direction)
        .clamp(motion.minimum, motion.maximum);
    motion.commit(view)
}

fn update_clip_drag(gallery: &mut Gallery, pointer: gpui::Point<gpui::Pixels>, shift: bool) {
    let content_boundaries = if !shift && gallery.timeline_snap {
        gallery.clip_drag.as_ref().and_then(|session| {
            matches!(&session.kind, ClipDragKind::Trim { head: false, .. } | ClipDragKind::Marker { .. }).then(|| {
                gallery.project.tracks.iter().flat_map(|track| &track.clips)
                    .find(|clip| clip.id == session.clip_id)
                    .and_then(|clip| gallery.content_boundaries(clip))
            }).flatten()
        })
    } else {
        None
    };
    let Some(session) = &mut gallery.clip_drag else { return };
    let clip_id = session.clip_id;
    let delta = ((f32::from(pointer.x) - session.pointer_x) / session.pixels_per_frame).round() as i64;
    if let ClipDragKind::Move(motion) = &mut session.kind {
        let y = f32::from(pointer.y - gallery.timeline_scroll.0.borrow().base_handle.offset().y);
        let rows = ((y - motion.pointer_y) / gallery.layer_height).round() as isize;
        let row = motion.anchor_layer - motion.folded.partition_point(|&hidden| hidden < motion.anchor_layer);
        let destination = physical_layer(&motion.folded, row.saturating_add_signed(rows));
        motion.layers = (destination as isize - motion.anchor_layer as isize).clamp(motion.min_layers, motion.max_layers);
    }
    if gallery.timeline_snap && session.targets.is_none() {
        let project = &gallery.project;
        let playhead = gallery.project.current_frame;
        let layer = project.tracks.iter().position(|track| track.id == session.track_id).unwrap_or(0);
        let layer_distance = gallery.layer_distance as usize;
        session.targets = Some(match &session.kind {
            ClipDragKind::Move(motion) => timeline_snap::Targets::new(project,
                timeline_snap::moving_edges(project, &motion.clips),
                |id| motion.clips.contains(&id), playhead, motion.anchor, layer, layer_distance, false),
            ClipDragKind::Marker { from, .. } => timeline_snap::Targets::new(project,
                std::iter::once(*from), |id| id == clip_id, playhead, *from, layer, layer_distance, false),
            ClipDragKind::Trim { head, .. } => {
                let edge = if *head { session.original_frame } else { session.original_frame.saturating_add(session.original_duration) };
                timeline_snap::Targets::new(project, std::iter::once(edge), |id| id == clip_id, playhead, edge, layer, layer_distance, true)
            }
        });
    }
    let (target, original, minimum, maximum) = match &mut session.kind {
        ClipDragKind::Move(motion) => (&mut motion.target, motion.anchor, motion.minimum, motion.maximum),
        ClipDragKind::Marker { from, target, minimum, maximum } => (target, *from, *minimum, *maximum),
        ClipDragKind::Trim { head, edge, minimum, maximum } => (edge,
            if *head { session.original_frame } else { session.original_frame.saturating_add(session.original_duration) },
            *minimum, *maximum),
    };
    let proposed = original.saturating_add_signed(delta).clamp(minimum, maximum);
    let mut snapped = (delta != 0 && !shift && gallery.timeline_snap).then(|| session.targets.as_ref()).flatten().and_then(|targets| {
        targets.closest(proposed, minimum, maximum, session.pixels_per_frame, gallery.snap_distance)
    });
    if let Some(boundaries) = content_boundaries {
        let start = session.original_frame;
        for local in boundaries.near(proposed.saturating_sub(start)) {
            let Some(frame) = start.checked_add(local) else { continue };
            let distance = proposed.abs_diff(frame);
            if (minimum..=maximum).contains(&frame)
                && distance as f64 * f64::from(session.pixels_per_frame) <= f64::from(gallery.snap_distance)
                && snapped.is_none_or(|(current, _)| distance < proposed.abs_diff(current))
            {
                snapped = Some((frame, frame));
            }
        }
    }
    *target = snapped.map_or(proposed, |(anchor, _)| anchor);
    if let ClipDragKind::Move(motion) = &mut session.kind && motion.layers != 0 {
        motion.layers = timeline_snap::legal_layer_delta(&gallery.project, &motion.clips, motion.layers,
            i128::from(motion.target) - i128::from(motion.anchor));
    }
    session.snap_line = snapped.map(|(_, edge)| edge);
}

fn finish_clip_drag(gallery: &mut Gallery, event: &gpui::MouseUpEvent) -> bool {
    let Some(session) = &gallery.clip_drag else { return false };
    // A quick gesture can start a GPUI drag without delivering a DragMoveEvent.
    let dx = (f32::from(event.position.x) - session.pointer_x).abs();
    let dy = match &session.kind {
        ClipDragKind::Move(motion) => (f32::from(event.position.y - gallery.timeline_scroll_handle().offset().y) - motion.pointer_y).abs(),
        ClipDragKind::Trim { .. } | ClipDragKind::Marker { .. } => 0.,
    };
    if dx.max(dy) < 2. {
        gallery.clip_drag = None;
        return false;
    }
    update_clip_drag(gallery, event.position, event.modifiers.shift);
    let session = gallery.clip_drag.take().unwrap();
    match session.kind {
        ClipDragKind::Move(motion) => motion.commit(gallery),
        ClipDragKind::Marker { from, target, .. } => {
            if from == target { return false; }
            let command = EditCommand::MoveMarker { clip_id: session.clip_id, from, to: target };
            if gallery.history.execute(&mut gallery.project, command).is_err() {
                gallery.status = "キーフレームを移動できませんでした";
                return false;
            }
            gallery.status = "キーフレームを移動しました";
            true
        }
        ClipDragKind::Trim { head, edge, .. } => {
            let track_id = session.track_id;
            let clip_id = session.clip_id;
            let command = if head {
                if edge == session.original_frame { return false; }
                EditCommand::TrimClipStart { track_id, clip_id, start_frame: edge }
            } else {
                let duration_frames = edge - session.original_frame;
                if duration_frames == session.original_duration { return false; }
                EditCommand::TrimClip { track_id, clip_id, duration_frames }
            };
            if let Err(error) = commit_trim(gallery, command) {
                gallery.status = error;
                return false;
            }
            gallery.status = "クリップをトリミングしました";
            true
        }
    }
}

fn finish_property_drag(gallery: &mut Gallery) -> bool {
    let Some((_, _, Some(inverse))) = gallery.property_drag.take() else { return false };
    gallery.history.record_inverse(gallery.active_scene_index, inverse);
    gallery.status = "Property changed";
    true
}

fn commit_inspector_frame(view: &mut Gallery, clip_id: u64, target: u64, cx: &mut Context<Gallery>) -> bool {
    if selected_clip_in_project(view).is_none_or(|(_, clip)| clip.id != clip_id || clip.start_frame == target) {
        return false;
    }
    if view.history.execute(&mut view.project, EditCommand::MoveClipGroup { clip_id, start_frame: target }).is_err() {
        view.status = "開始フレームを変更できませんでした";
        return false;
    }
    view.status = "開始フレームを変更しました";
    restart_playback_from_cursor(view, cx);
    true
}

fn finish_inspector_drag(gallery: &mut Gallery, cx: &mut Context<Gallery>) -> bool {
    match gallery.inspector_drag.take() {
        Some(InspectorDragSession::Frame { clip_id, target }) => commit_inspector_frame(gallery, clip_id, target, cx),
        Some(InspectorDragSession::Length {
            track_id,
            clip_id,
            original_duration,
            current_duration,
        }) if original_duration != current_duration => {
            if gallery.selected_clip != Some(clip_id) { return false; }
            if let Err(error) = commit_trim(gallery, EditCommand::TrimClip { track_id, clip_id, duration_frames: current_duration }) {
                gallery.status = error;
                return false;
            }
            restart_playback_from_cursor(gallery, cx);
            gallery.status = "Clip length changed";
            true
        }
        Some(InspectorDragSession::Layer {
            clip_id,
            original_track_id,
            current_track_id,
        }) if original_track_id != current_track_id => {
            gallery
                .history
                .record_inverse(gallery.active_scene_index, EditCommand::MoveClipToTrack {
                    clip_id,
                    track_id: original_track_id,
                });
            gallery.status = "レイヤーを変更しました";
            gallery.reveal_selected_layer();
            restart_playback_from_cursor(gallery, cx);
            true
        }
        _ => false,
    }
}

fn delete_clips(gallery: &mut Gallery, selected: &std::collections::BTreeSet<u64>) -> bool {
    if selected.is_empty() { return false; }
    let clips = gallery.project.tracks.iter().flat_map(|track| track.clips.iter().map(move |clip| (track.id, clip.id)))
        .filter(|(_, id)| selected.contains(id)).collect();
    if gallery.history.execute(&mut gallery.project, EditCommand::RemoveClips { clips }).is_err() { return false; }
    clip_selection::unselect_removed(gallery, selected);
    gallery.status = "Selected clips deleted";
    true
}

fn trim_selected(gallery: &mut Gallery, direction: i64, cx: &mut Context<Gallery>) {
    let Some(id) = gallery.selected_clip else {
        return;
    };
    if clip_selection::portrait_run(&gallery.project, id).is_some() {
        gallery.status = "立ち絵の各コマをトリムするにはグループを解除してください";
        cx.notify();
        return;
    }
    let current = gallery.project.tracks.iter().find_map(|track| {
        track
            .clips
            .iter()
            .find(|clip| clip.id == id)
            .map(|clip| (track.id, clip.duration_frames))
    });
    let Some((track_id, duration)) = current else {
        return;
    };
    let step =
        (gallery.project.frame_rate_num / gallery.project.frame_rate_den.max(1)).max(1) as u64;
    let new_duration = if direction < 0 {
        duration.saturating_sub(step).max(1)
    } else {
        duration.saturating_add(step)
    };
    gallery.status = match commit_trim(gallery, EditCommand::TrimClip { track_id, clip_id: id, duration_frames: new_duration }) {
        Ok(()) => {
            restart_playback_from_cursor(gallery, cx);
            schedule_autosave(gallery, cx);
            "Clip trimmed"
        }
        Err(error) => error,
    };
    cx.notify();
}

fn tool_button(
    icon: Icon, hint: &'static str, id: &'static str, palette: Palette, enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let theme = palette.theme();
    let button = if enabled {
        let action: Rc<ButtonAction> = Rc::new(on_click);
        controls::toolbar_button(id, "", theme)
            .on_click(button_click_handler(action.clone()))
            .on_key_down(button_key_handler(action))
    } else {
        div().id(id).flex().items_center().opacity(0.45)
    };
    button.size(px(20.)).flex_shrink_0().px_0().justify_center()
        .child(icon.view(palette.foreground))
        .tooltip(move |_, app| app.new(|_| EditorTooltip { text: hint.into(), theme }).into())
}

fn file_menu_button(
    label: impl Into<SharedString> + 'static,
    id: impl Into<ElementId> + 'static,
    palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let action: Rc<ButtonAction> = Rc::new(on_click);
    controls::menu_item(id, label, false, palette.theme())
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
}

fn track_icon_button(
    icon: Icon,
    hint: &'static str,
    id: String,
    palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let action: Rc<ButtonAction> = Rc::new(on_click);
    controls::toolbar_button(SharedString::from(id), "", palette.theme())
        .w(px(14.)).h(px(17.)).max_h_full().px_0().justify_center().flex_shrink_0()
        .child(icon.view(palette.foreground).size(px(12.)))
        .tooltip(move |_, app| app.new(|_| EditorTooltip { text: hint.into(), theme: palette.theme() }).into())
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
}

fn timeline_item_text<'a>(project: &'a Project, clip: &'a Clip) -> &'a str {
    match clip.scene_ref {
        Some(index) => project.scene(index).map_or("シーン", |scene| scene.title.as_str()),
        None => clip.voice.as_ref().map_or(clip.name.as_str(), |voice| voice.text.as_str()),
    }
}

fn timeline_item_label(project: &Project, clip: &Clip) -> String {
    timeline_label(project, clip, item_color_editor::character(project, clip))
}

fn timeline_label(project: &Project, clip: &Clip, character: Option<&str>) -> String {
    if let Some(p) = &clip.portrait {
        let kind = if p.role == document::PortraitRole::Base { "立ち絵" } else { "表情" };
        return format!("{kind} / {}", p.character);
    }
    if clip.group_id.is_some() {
        if let Some(voice) = &clip.voice {
            return format!("{} / {}", voice.character, voice.text).replace(['\r', '\n'], "");
        }
        if regenerate::generated_pose(clip) {
            if let Some(name) = character {
                return format!("立ち絵 / {name}");
            }
            return clip.source.as_deref().and_then(|p| Path::new(p).parent())
                .and_then(Path::file_name).map_or_else(|| "立ち絵".into(),
                    |folder| format!("立ち絵 / {}", folder.to_string_lossy()));
        }
    }
    timeline_item_text(project, clip).replace(['\r', '\n'], "")
}

fn timeline_item_description(project: &Project, clip: &Clip) -> String {
    if regenerate::generated_pose(clip) && let Some(run) = clip_selection::portrait_run(project, clip.id) {
        let last = &run[run.len() - 1];
        let duration = last.start_frame + last.duration_frames - run[0].start_frame;
        return format!("{}\n{} フレーム", timeline_item_label(project, clip), duration);
    }
    let kind = if clip.scene_ref.is_some() {
        "シーン"
    } else if clip.shape.is_some() || clip.timer.is_some() {
        "図形"
    } else {
        match clip.kind {
            ClipKind::Audio => "音声",
            ClipKind::Image => "画像",
            ClipKind::Text => "テキスト",
            ClipKind::Video => "動画",
        }
    };
    let mut description = if let Some(voice) = &clip.voice {
        let mut text = format!("{} / {}", voice.character, voice.text);
        if voice.spoken_text != voice.text {
            text.push_str("\n読み：");
            text.push_str(&voice.spoken_text);
        }
        if let Some(path) = &clip.source {
            text.push('\n');
            text.push_str(path);
        }
        text
    } else {
        let content = clip.source.as_deref().unwrap_or_else(|| timeline_item_text(project, clip));
        format!("{kind} / {content}")
    };
    if !clip.remark.is_empty() {
        description.push('\n');
        description.push_str(&clip.remark);
    }
    description
}

struct EditorTooltip {
    text: SharedString,
    theme: ThemeKind,
}

impl Render for EditorTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        controls::tool_tip(self.text.clone(), self.theme).max_w(px(440.))
    }
}

fn timeline_track(
    track: &Track,
    layer_index: usize,
    active: bool,
    layer_height: f32,
    view: &Gallery,
    viewport_width: f32,
    selected: &BTreeSet<u64>,
    drag: Option<&ClipDragSession>,
    playhead_frame: u64,
    palette: Palette,
    pixels_per_frame: f32,
    origin_frame: u64,
    timeline_window_x: f32,
    guides: &[(f32, bool)],
    show_tooltips: bool,
    item_colors: &item_color_editor::ItemColors,
    waveform_cache: &WaveformCache,
    waveform_view: (WaveformVisibility, Option<u64>),
    thumbnails: &ThumbnailCache,
    seconds_per_frame: f64,
    cx: &mut Context<Gallery>,
) -> impl IntoElement + use<> {
    let project = &view.project;
    let inset = view.timeline_inset();
    let viewport_end = origin_frame.saturating_add(((viewport_width + inset) / pixels_per_frame).ceil() as u64);
    let origin = origin_frame;
    let scale = pixels_per_frame;
    let track_id = track.id;
    let seek = cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
        if this.clip_drag.is_some() { return; }
        activate_layer(this, track_id);
        cx.stop_propagation();
        cx.notify();
        let local_x = (f32::from(event.position.x) - timeline_window_x).max(0.0);
        let frame = origin.saturating_add((local_x / scale).round() as u64);
        set_playhead(this, frame, cx);
        this.status = "Playhead moved";
    });
    let visible = track.visible;
    let muted = track.muted;
    let toggle_visible = cx.listener(move |this, _, _, cx| {
        if this
            .history
            .execute(
                &mut this.project,
                EditCommand::SetTrackFlags {
                    track_id,
                    visible: !visible,
                    muted,
                },
            )
            .is_ok()
        {
            schedule_autosave(this, cx);
            restart_playback_from_cursor(this, cx);
        }
        cx.notify();
    });
    let toggle_muted = cx.listener(move |this, _, _, cx| {
        if this
            .history
            .execute(
                &mut this.project,
                EditCommand::SetTrackFlags {
                    track_id,
                    visible,
                    muted: !muted,
                },
            )
            .is_ok()
        {
            schedule_autosave(this, cx);
            restart_playback_from_cursor(this, cx);
        }
        cx.notify();
    });
    let moving = drag.and_then(|session| match &session.kind {
        ClipDragKind::Move(motion) if motion.layers != 0 => Some(motion),
        _ => None,
    });
    let incoming = moving.and_then(|motion| layer_index.checked_add_signed(-motion.layers))
        .and_then(|source| project.tracks.get(source));
    let clips = track.clips.chunk_by(regenerate::matching_poses)
        .filter(|run| moving.is_none_or(|motion| !motion.clips.contains(&run[0].id)))
        .chain(incoming.into_iter().flat_map(|source| source.clips.chunk_by(regenerate::matching_poses))
            .filter(|run| selected.contains(&run[0].id)));
    let clip_height = layer_height - 3.;
    let timeline_background = rgb(if palette.is_dark { 0x282828 } else { 0xffffff });
    let clip_backdrop = if visible && track.color_argb >> 24 != 0 {
        timeline_background.blend(track_tint(track.color_argb))
    } else {
        timeline_background
    };
    div()
        .w_full()
        .h(px(layer_height))
        .flex_shrink_0()
        .flex()
        .opacity(if track.visible && !track.muted {
            1.0
        } else {
            0.55
        })
        .border_b_1()
        .border_color(palette.border)
        .child(
            div()
                .relative()
                .w(px(TIMELINE_WINDOW_X - 1.))
                .flex_shrink_0()
                .h_full()
                .px(px(5.))
                .flex()
                .items_center()
                .bg(if active { palette.track } else { palette.raised })
                .when(visible && track.color_argb >> 24 != 0, |this| {
                    this.child(div().absolute().inset_0().bg(track_tint(track.color_argb)))
                })
                .text_size(px(9.))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    if !active { activate_layer(this, track_id); }
                    this.toggle_menu(EditorMenu::Track { position: event.position, track_id: Some(track_id) }, window, cx);
                    cx.stop_propagation();
                }))
                .child(div().flex_1().min_w(px(0.)).h_full().flex().items_center().truncate()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                        track_editor::select_header(view, track_id, layer_index, event.modifiers);
                        window.focus(&view.focus_handle);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(if track.name.is_empty() {
                        format!("レイヤー {layer_index:02}")
                    } else {
                        track.name.clone()
                    }))
                .child(track_icon_button(
                    if visible { Icon::Visible } else { Icon::Hidden },
                    if visible { "レイヤーを非表示にする" } else { "レイヤーを表示する" },
                    format!("track-visible-{track_id}"),
                    palette,
                    toggle_visible,
                ))
                .child(track_icon_button(
                    if muted { Icon::Muted } else { Icon::Volume },
                    if muted { "レイヤーのミュートを解除" } else { "レイヤーをミュート" },
                    format!("track-muted-{track_id}"),
                    palette,
                    toggle_muted,
                )),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .bg(timeline_background)
                .when(visible && track.color_argb >> 24 != 0, |this| {
                    this.child(div().absolute().inset_0().bg(track_tint(track.color_argb)))
                })
                .when((track.volume - 100.0).abs() > f64::EPSILON, |this| {
                    this.child(div().absolute().right(px(4.)).top(px(2.)).text_size(px(9.))
                        .text_color(palette.muted).child(format!("{}%", track.volume)))
                })
                .on_mouse_down(MouseButton::Left, seek)
                .on_drop(cx.listener(move |view, item: &media_bin::MediaDrag, window, cx| {
                    let x = (f32::from(window.mouse_position().x) - timeline_window_x).max(0.);
                    let frame = origin.saturating_add((x / scale).round() as u64);
                    import_paths(view, None, Some((track_id, frame)), std::future::ready(Ok(vec![item.path.clone()])), cx);
                    cx.stop_propagation();
                }))
                .on_drop(cx.listener(move |view, files: &gpui::ExternalPaths, window, cx| {
                    if files.paths().is_empty() || view.open_menu.is_some() { return; }
                    if let [path] = files.paths() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svvmp")) {
                        if !view.plugin_busy { plugin_editor::install_file(view, path.clone(), window, cx); }
                        cx.stop_propagation();
                        return;
                    }
                    let x = (f32::from(window.mouse_position().x) - timeline_window_x).max(0.);
                    let frame = origin.saturating_add((x / scale).round() as u64);
                    import_paths(view, None, Some((track_id, frame)), std::future::ready(Ok(files.paths().to_vec())), cx);
                    cx.stop_propagation();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let offset = ((f32::from(event.position.x) - timeline_window_x).max(0.) / scale).round() as u64;
                    activate_layer(this, track_id);
                    set_playhead(this, origin.saturating_add(offset), cx);
                    this.toggle_menu(EditorMenu::Timeline { position: event.position, track_id: Some(track_id), cursor_split_frame: None }, window, cx);
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .bg(palette.border),
                )
                .children(guides.iter().map(|&(x, major)| {
                    div().absolute().left(px(x)).top_0().bottom_0().w(px(1.))
                        .bg(if major { rgba(0x428bd4a6) } else if palette.is_dark { rgba(0xffffff24) } else { rgba(0x00000020) })
                }))
                .children(clips.filter_map(|run| {
                    let clip = &run[0];
                    let last = run.last()?;
                    let is_selected = selected.contains(&clip.id);
                    let original_end = last.start_frame.saturating_add(last.duration_frames);
                    let (draw_start, draw_end) = match drag.map(|drag| &drag.kind) {
                        Some(ClipDragKind::Move(motion)) if motion.clips.contains(&clip.id) =>
                            (motion.shifted(clip.start_frame), motion.shifted(original_end)),
                        Some(ClipDragKind::Trim { head, edge, .. }) if drag.is_some_and(|drag| drag.clip_id == clip.id) => {
                            if *head { (*edge, original_end) } else { (clip.start_frame, *edge) }
                        }
                        _ => (clip.start_frame, original_end),
                    };
                    if draw_end <= origin_frame || draw_start >= viewport_end { return None; }
                    let left = (i128::from(draw_start) - i128::from(origin_frame)) as f32 * pixels_per_frame - inset;
                    let clip_id = clip.id;
                    let original_frame = clip.start_frame;
                    let original_duration = clip.duration_frames;
                    let track_id = track.id;
                    let source_range = (clip.playback.percent != 0. && matches!(clip.kind, ClipKind::Audio | ClipKind::Video))
                        .then_some((clip.source_start_frame, clip.playback.rate()));
                    let can_edit_text = clip.is_caption() || clip.voice.is_some()
                        || (clip.group_id.is_some() && regenerate::generated_pose(clip));
                    let clip_width = (draw_end - draw_start) as f32 * pixels_per_frame;
                    let detailed = clip_width >= CLIP_DETAIL_WIDTH;
                    let handle_width = if run.len() > 1 || clip_width < 8. || clip_selection::linked_single_pose(project, clip) {
                        0.
                    } else { (clip_width / 4.).floor().min(6.) };
                    let thumbnail = detailed.then(|| thumbnail_key(clip, seconds_per_frame, view.selected_media_duration(clip))).flatten()
                        .and_then(|key| thumbnail_entry(thumbnails, key)).and_then(Option::as_ref).cloned();
                    let thumbnail_width = if thumbnail.is_some() { (clip_width * 0.48).min(32.0) } else { 0.0 };
                    let waveform_source = detailed && !clip.hidden && clip.has_waveform_source();
                    let hover_waveform = waveform_source && waveform_view.0 == WaveformVisibility::Hover;
                    let waveform = if waveform_source
                        && waveform_view.0.shows(clip.waveform_enabled, waveform_view.1 == Some(clip_id)) {
                        Some(clip_waveform(waveform_cache, clip, clip_width, clip_height, seconds_per_frame))
                    } else {
                        None
                    };
                    let on_mouse_down =
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle);
                            if event.modifiers.secondary() {
                                clip_selection::toggle(this, clip_id);
                                cx.stop_propagation();
                                cx.notify();
                                return;
                            }
                            if this.clip_drag.as_ref().is_some_and(|drag| drag.clip_id == clip_id && !matches!(drag.kind, ClipDragKind::Move(_))) {
                                return;
                            }
                            select_for_move(this, clip_id);
                            let motion = ClipMotion::new(this, original_frame, event.position.y);
                            this.clip_drag = Some(ClipDragSession {
                                track_id,
                                clip_id,
                                original_frame,
                                original_duration,
                                pointer_x: f32::from(event.position.x),
                                pixels_per_frame,
                                kind: ClipDragKind::Move(motion),
                                targets: None,
                                snap_line: None,
                            });
                            this.status = "Moving clip";
                            cx.notify();
                        });
                    let gallery = cx.weak_entity();
                    let character = item_color_editor::character(project, clip);
                    let color = item_color_editor::custom_color(project, item_colors, clip, character)
                        .map(|argb| rgba(argb.rotate_left(8)));
                    let (background, foreground) = if let Some(color) = color {
                        let color_on_track = clip_backdrop.blend(color);
                        (color.into(), contrasting_clip_text(color_on_track))
                    } else {
                        let (start, end) = clip_default_gradient(clip.kind);
                        (gpui::linear_gradient(90., gpui::linear_color_stop(rgb(start), 0.),
                            gpui::linear_color_stop(rgb(end), 1.)), rgb(0xffffff))
                    };
                    Some(div()
                        .id(gpui::SharedString::from(format!("clip-{clip_id}")))
                        .absolute()
                        .left(px(left))
                        .top_0()
                        .h(px(clip_height))
                        .w(px(clip_width.max(1.))).overflow_hidden()
                        .bg(background)
                        .when(clip.hidden, |this| this.opacity(0.45))
                        .when(is_selected && clip_width < 4., |this| this.bg(rgb(0xdddddd)))
                        .when(is_selected && clip_width >= 4., |this| this.border_1().border_dashed().border_color(rgb(0xdddddd)))
                        .when(!is_selected && clip_width >= 4., |this| this.border(px(0.5)).border_color(rgb(0x777777)))
                        .cursor_pointer()
                        .when(hover_waveform, |item| item.on_hover(cx.listener(move |view, over: &bool, _, cx| {
                            if *over {
                                view.waveform_hover = Some(clip_id);
                                cx.notify();
                            } else if view.waveform_hover == Some(clip_id) {
                                view.waveform_hover = None;
                                cx.notify();
                            }
                        })))
                        .when(show_tooltips, |item| item.tooltip(move |_, app| {
                            let text = gallery.upgrade().and_then(|gallery| {
                                let view = gallery.read(app);
                                view.project.tracks.iter().find(|track| track.id == track_id)
                                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                                    .map(|clip| timeline_item_description(&view.project, clip))
                            }).unwrap_or_default();
                            app.new(|_| EditorTooltip { text: text.into(), theme: palette.theme() }).into()
                        }))
                        .on_mouse_down(MouseButton::Left, on_mouse_down)
                        .on_mouse_down(MouseButton::Middle, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            select_for_move(this, clip_id);
                            let frame = timeline_cursor_frame(origin, scale, event.position.x, timeline_window_x);
                            if event.modifiers.secondary() || event.modifiers.shift {
                                run_editor_command(this, EditorCommand::SplitAtCursor { frame }, window, cx);
                            } else {
                                toggle_timeline_transform_frame(this, clip_id, frame, event.position.x, timeline_window_x, cx);
                            }
                            window.focus(&this.focus_handle);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            select_for_move(this, clip_id);
                            this.toggle_menu(EditorMenu::Timeline {
                                position: event.position, track_id: Some(track_id),
                                cursor_split_frame: Some(timeline_cursor_frame(origin, scale, event.position.x, timeline_window_x)),
                            }, window, cx);
                            cx.stop_propagation();
                        }))
                        .on_drag(clip_id, |_, _, _, cx| cx.new(|_| DragPreview))
                        .children(waveform.into_iter().flatten())
                        .children(thumbnail.into_iter().map(|image| {
                            img(image).absolute().left(px(1.)).top(px(1.)).w(px(thumbnail_width)).h(px(clip_height - 2.))
                                .object_fit(gpui::ObjectFit::Cover)
                        }))
                        .when(detailed && draw_start < viewport_end && clip.has_waveform_source(), |item| {
                            let Some(bounds) = view.content_boundaries(clip) else { return item };
                            let base = if draw_start != original_frame && draw_end == original_end { original_frame } else { draw_start };
                            let start = origin_frame.max(draw_start).saturating_sub(base);
                            let end = draw_end.min(viewport_end).saturating_sub(base);
                            item.children(bounds.visible(start, end, pixels_per_frame).map(|frame| {
                                let x = (base + frame - draw_start) as f32 * pixels_per_frame;
                                div().absolute().left(px(x)).top_0().bottom_0().w(px(1.)).bg(rgba(0xffffffb0))
                            }))
                        })
                        .when(detailed, |item| item.child(
                            div()
                                .pl(px(5. + thumbnail_width)).pr(px(5.))
                                .h_full().flex().items_center().text_color(foreground)
                                .text_size(px(10.))
                                .overflow_hidden()
                                .when(clip.preview_locked, |item| item.child(
                                    div().flex_shrink_0().mr(px(4.)).text_color(rgb(0xffd65a)).child("🔒")))
                                .child(timeline_label(project, clip, character)),
                        ))
                        .children([true, false].into_iter().filter(|_| handle_width > 0.).map(|head| {
                            div()
                                .absolute()
                                .when(head, |handle| handle.left_0())
                                .when(!head, |handle| handle.right_0())
                                .top_0().h_full().w(px(handle_width))
                                .cursor_col_resize().hover(|style| style.bg(palette.hover))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                    if event.modifiers.secondary() { return; }
                                    window.focus(&this.focus_handle);
                                    select_only(this, Some(clip_id));
                                    let (edge, minimum, maximum) = if head {
                                        (original_frame, source_range.map_or(0, |(source, rate)| {
                                            original_frame.saturating_sub((source as f64 / rate).floor() as u64)
                                        }), source_range.map_or(original_end - 1, |(source, rate)| {
                                            (original_end - 1).min(original_frame.saturating_add(
                                                ((u64::MAX - source) as f64 / rate).floor() as u64
                                            ))
                                        }))
                                    } else {
                                        (original_end, original_frame + 1, u64::MAX)
                                    };
                                    let Some(clip) = this.project.tracks.iter().flat_map(|track| &track.clips)
                                        .find(|clip| clip.id == clip_id) else { return };
                                    let (minimum, maximum) = timeline_snap::trim_limits(clip, head, minimum, maximum);
                                    this.clip_drag = Some(ClipDragSession {
                                        track_id, clip_id, original_frame, original_duration,
                                        pointer_x: f32::from(event.position.x), pixels_per_frame,
                                        kind: ClipDragKind::Trim { head, edge, minimum, maximum },
                                        targets: None, snap_line: None,
                                    });
                                    this.status = "クリップをトリミング中";
                                    cx.notify();
                                }))
                        }))
                        .when(clip_width >= 8. && draw_start == clip.start_frame && draw_end == original_end, |item| {
                            let markers = clip.animation_frames()
                                .filter(|&frame| frame >= origin_frame && frame > draw_start && frame < draw_end)
                                .collect::<std::collections::BTreeSet<_>>();
                            item.children(markers.into_iter().map(|frame| {
                                let shown = match drag {
                                    Some(ClipDragSession { clip_id: id, kind: ClipDragKind::Marker { from, target, .. }, .. })
                                        if *id == clip_id && *from == frame => *target,
                                    _ => frame,
                                };
                                let x = (shown - draw_start) as f32 * pixels_per_frame;
                                div().absolute().left(px(x - 4.)).bottom(px(1.)).w(px(8.)).h(px(10.))
                                    .flex().justify_center().items_center().text_color(foreground).text_size(px(9.)).child("◆")
                                    .cursor_col_resize().hover(|style| style.text_color(rgb(0xffd65a)))
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                        if event.modifiers.secondary() { return; }
                                        let Some(clip) = this.project.tracks[layer_index].clips.iter().find(|item| item.id == clip_id) else { return };
                                        let cursor = timeline_cursor_frame(origin, scale, event.position.x - px(1.), timeline_window_x);
                                        let Some(frame) = clip.animation_frames()
                                            .filter(|&key| key > original_frame && key < original_end)
                                            .min_by_key(|key| key.abs_diff(cursor)) else { return };
                                        let Some((minimum, maximum)) = clip.marker_limits(frame) else { return };
                                        window.focus(&this.focus_handle);
                                        select_only(this, Some(clip_id));
                                        this.clip_drag = Some(ClipDragSession {
                                            track_id, clip_id, original_frame, original_duration,
                                            pointer_x: f32::from(event.position.x), pixels_per_frame,
                                            kind: ClipDragKind::Marker { from: frame, target: frame, minimum, maximum },
                                            targets: None, snap_line: None,
                                        });
                                        this.status = "キーフレームを移動中";
                                        cx.stop_propagation();
                                        cx.notify();
                                    }))
                            }))
                        })
                        .on_click(
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                if event.modifiers().secondary() { return; }
                                select_only(this, Some(clip_id));
                                if event.click_count() >= 2 && can_edit_text {
                                    begin_item_text_edit(this, ItemText::Caption, window, cx);
                                    if this.caption_edit.is_none() {
                                        this.status = "同じ範囲の音声と字幕を1組だけグループ化し、ロックを解除してください";
                                    }
                                } else {
                                    this.status = "アイテムを選択しました";
                                }
                                cx.notify();
                            }),
                        ))
                }))
                .children(playhead_frame.checked_sub(origin_frame).map(|offset|
                    div().absolute().left(px(offset as f32 * pixels_per_frame - inset)).top_0()
                        .h_full().w(px(1.)).bg(rgb(0xe94b4b))
                ))
                .children(drag.and_then(|drag| drag.snap_line).filter(|&frame| frame >= origin_frame).map(|frame| {
                    div().absolute().left(px((frame - origin_frame) as f32 * pixels_per_frame - inset))
                        .top_0().h_full().w(px(2.)).bg(rgb(0x26a86d))
                })),
        )
}

fn clip_default_gradient(clip_kind: ClipKind) -> (u32, u32) {
    match clip_kind {
        ClipKind::Video => (0x263957, 0x42699b),
        ClipKind::Audio => (0x285342, 0x428567),
        ClipKind::Text => (0x5a5430, 0x8b7e3e),
        ClipKind::Image => (0x57405b, 0x895a91),
    }
}

fn item_color(view: &Gallery, clip: &Clip) -> u32 {
    let name = item_color_editor::character(&view.project, clip);
    item_color_editor::custom_color(&view.project, &view.item_colors, clip, name)
        .unwrap_or_else(|| 0xff00_0000 | clip_default_gradient(clip.kind).1)
}

fn contrasting_clip_text(color: gpui::Rgba) -> gpui::Rgba {
    let linear = |channel: f32| if channel <= 0.04045 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) };
    let luminance = 0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b);
    rgb(if luminance > 0.179 { 0x000000 } else { 0xffffff })
}
fn track_tint(argb: u32) -> gpui::Rgba {
    let alpha = ((argb >> 24) + 1) / 2;
    rgba(((argb >> 16 & 0xff) << 24) | ((argb >> 8 & 0xff) << 16) | ((argb & 0xff) << 8) | alpha)
}

fn seek_target(text: &str, clock: bool, current: u64, num: u32, den: u32) -> Option<u64> {
    let text = normalize_number(text);
    // The displayed hundredths can be less precise than one frame.
    if clock && text == format_time(current, num, den) { return Some(current); }
    let frame = if clock && text.bytes().all(|c| c.is_ascii_digit()) {
        playback_editor::parse_frames(&format!("{text}s"), num, den)?
    } else {
        playback_editor::parse_frames(&text, num, den)?
    };
    (frame <= i32::MAX as u64).then_some(frame)
}

#[test]
fn status_seek_preserves_subcentisecond_frames_and_distinguishes_units() {
    assert_eq!(seek_target("00:00:00.00", true, 1, 120, 1), Some(1));
    assert_eq!(seek_target("２", true, 1, 30_000, 1001), Some(60));
    assert_eq!(seek_target("２", false, 1, 30_000, 1001), Some(2));
    assert_eq!(seek_target("00:01.5", true, 1, 30, 1), Some(45));
    assert_eq!(seek_target("0", false, 100, 30, 1), Some(0));
    for invalid in ["-1", "", "00:60", "2147483648", "NaN"] {
        assert_eq!(seek_target(invalid, false, 1, 30, 1), None);
    }
}

fn finish_seek(view: &mut Gallery, apply: bool, window: &Window, cx: &mut Context<Gallery>) {
    let Some((clock, input, ..)) = &view.seek_input else { return };
    let input = input.read(cx);
    if apply && !input.is_composing() && !view.is_playing {
        let project = &view.project;
        if let Some(frame) = seek_target(input.text(), *clock, project.current_frame, project.frame_rate_num, project.frame_rate_den) {
            set_playhead(view, frame, cx);
            reveal_playhead(view, window);
            view.status = "再生位置を移動しました";
        } else {
            view.status = "再生位置には0以上のフレーム数または時刻を入力してください";
            if input.focus_handle(cx).is_focused(window) { cx.notify(); return; }
        }
    }
    view.seek_input = None;
    cx.notify();
}

fn seek_field(view: &Gallery, clock: bool, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let field = div().id(if clock { "seek-time" } else { "seek-frame" }).flex_shrink_0();
    if let Some((active, input, ..)) = &view.seek_input && clock == *active {
        return field.w(px(if clock { 104. } else { 80. })).child(input.clone());
    }
    let frame = view.project.current_frame;
    let label = if clock { format_time(frame, view.project.frame_rate_num, view.project.frame_rate_den) } else { frame.to_string() };
    if view.is_playing { return field.child(label); }
    let edit: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
        let p = &view.project;
        let value = if clock { format_time(p.current_frame, p.frame_rate_num, p.frame_rate_den) } else { p.current_frame.to_string() };
        let input = cx.new(|cx| TextInput::new(value, view.theme, cx).with_height(20.).selected());
        let focus = input.read(cx).focus_handle(cx);
        let submit = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
            finish_seek(view, matches!(event, TextInputEvent::Submit), window, cx);
            if view.seek_input.is_none() { window.focus(&view.focus_handle); }
        });
        let blur = cx.on_blur(&focus, window, |view, window, cx| finish_seek(view, true, window, cx));
        view.seek_input = Some((clock, input, submit, blur));
        window.on_next_frame(move |window, _| window.focus(&focus));
        cx.notify();
    }));
    field.child(label).cursor_text().focusable().tab_stop(true)
        .on_scroll_wheel(wheel::control(cx, if clock { "seek-time" } else { "seek-frame" }, move |view, steps, window, cx| {
            if view.is_playing || view.seek_input.is_some() { return; }
            let unit = if clock {
                (f64::from(view.project.frame_rate_num) / f64::from(view.project.frame_rate_den)).round().max(1.) as i64
            } else { 1 };
            let frame = view.project.current_frame.saturating_add_signed(i64::from(steps).saturating_mul(unit));
            set_playhead(view, frame.min(i32::MAX as u64), cx);
            reveal_playhead(view, window);
        }))
        .hover(|s| s.bg(palette.hover)).focus(|s| s.bg(palette.hover))
        .on_click(button_click_handler(edit.clone())).on_key_down(button_key_handler(edit))
}

fn format_time(frame: u64, rate_num: u32, rate_den: u32) -> String {
    let centis = if rate_num == 0 {
        0
    } else {
        u128::from(frame) * u128::from(rate_den) * 100 / u128::from(rate_num)
    };
    let hours = centis / 360_000;
    let minutes = (centis / 6_000) % 60;
    let seconds = (centis / 100) % 60;
    let remainder = centis % 100;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{remainder:02}")
}

fn insertion_layer(view: &Gallery, clicked_track: Option<u64>) -> usize {
    if let Some(id) = clicked_track.or(view.active_layer)
        && let Some(index) = view.project.tracks.iter().position(|track| track.id == id)
    {
        return index;
    }
    let row = (-f32::from(view.timeline_scroll_handle().offset().y) / view.layer_height) as usize;
    physical_layer(&view.folded_layers(), row).min(view.project.tracks.len().saturating_sub(1))
}

fn add_voice(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if dialogue::selected_voice(view).is_none() { character_editor::open(view, window, cx); }
    else if view.dialogue_input.read(cx).text().trim().is_empty() {
        focus_dialogue(view, window, cx);
    } else { dialogue::add_dialogue(view, cx); }
}

fn add_text_clip(view: &mut Gallery, track: Option<u64>, cx: &mut Context<Gallery>) {
    let Some(id) = view.project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0).checked_add(1)
    else { view.status = "アイテムIDが不足しています"; cx.notify(); return };
    let clip = document::clip(id, "Text", view.project.current_frame, 90, ClipKind::Text);
    insert_visual_clip(view, track, clip, cx);
}

fn add_transition_clip(gallery: &mut Gallery, clicked_track: Option<u64>, cx: &mut Context<Gallery>) -> bool {
    add_control_clip(gallery, clicked_track, None, "Transition", cx)
}

fn add_control_clip(gallery: &mut Gallery, clicked_track: Option<u64>, item: Option<LayerItem>, name: &str, cx: &mut Context<Gallery>) -> bool {
    let Some(id) = gallery.project.tracks.iter().flat_map(|track| &track.clips)
        .map(|clip| clip.id).max().unwrap_or(0).checked_add(1) else {
        gallery.status = "Could not create transition";
        cx.notify();
        return false;
    };
    let duration = (u64::from(gallery.project.frame_rate_num.max(1))
        / u64::from(gallery.project.frame_rate_den.max(1))).max(1);
    let mut clip = document::clip(id, name, gallery.project.current_frame, duration, ClipKind::Image);
    if item.is_none() { clip.transition = Some(InterpolationMode::Expo(document::FadeMode::InOut)); }
    clip.layer_item = item;
    insert_visual_clip(gallery, clicked_track, clip, cx)
}

fn add_character_item(view: &mut Gallery, role: document::PortraitRole, track: Option<u64>, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((name, profile)) = dialogue::selected_voice(view) else {
        character_editor::open(view, window, cx);
        return;
    };
    match character_item::create(&view.project, name, profile, role) {
        Ok(clip) => {
            if insert_visual_clip(view, track, clip, cx) {
                EditorPane::Inspector.set_visible(view, true, cx);
                window.focus(&view.focus_handle);
            }
        }
        Err(error) => { report_project_error(view, "キャラクターのアイテムを追加できませんでした", error); cx.notify(); }
    }
}

fn edit_timer(view: &mut Gallery, cx: &mut Context<Gallery>, change: impl FnOnce(&mut timer::Timer)) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    let Some(mut timer) = clip.timer else { return };
    change(&mut timer);
    let command = timer.command(clip.id);
    match view.history.execute(&mut view.project, command) {
        Ok(()) => schedule_autosave(view, cx),
        Err(error) => report_project_error(view, "タイマーを変更できませんでした", error),
    }
    cx.notify();
}

fn add_timer_clip(view: &mut Gallery, clicked_track: Option<u64>, cx: &mut Context<Gallery>) {
    let Some(id) = view.project.tracks.iter().flat_map(|track| &track.clips)
        .map(|clip| clip.id).max().unwrap_or(0).checked_add(1) else {
        view.status = "タイマーを追加できませんでした";
        cx.notify();
        return;
    };
    let duration = (u64::from(view.project.frame_rate_num) * 5 / u64::from(view.project.frame_rate_den)).max(1);
    let mut clip = document::clip(id, "タイマー", view.project.current_frame, duration, ClipKind::Text);
    clip.timer = Some(timer::Timer::default());
    clip.text_style = Some(document::TextStyle {
        font_size: 34, alignment: document::TextAlign::Left, vertical_alignment: document::TextVerticalAlign::Top,
        ..Default::default()
    });
    if insert_visual_clip(view, clicked_track, clip, cx) {
        EditorPane::Inspector.set_visible(view, true, cx);
    }
}

fn add_shape_clip(
    gallery: &mut Gallery,
    kind: document::ShapeKind,
    clicked_track: Option<u64>,
    cx: &mut Context<Gallery>,
) -> bool {
    let Some(id) = gallery.project.tracks.iter().flat_map(|track| &track.clips)
        .map(|clip| clip.id).max().unwrap_or(0).checked_add(1) else {
        gallery.status = "Could not create shape";
        cx.notify();
        return false;
    };
    let name = match kind {
        document::ShapeKind::Rectangle => "Rectangle",
        document::ShapeKind::Ellipse => "Ellipse",
        document::ShapeKind::Triangle => "Triangle",
        document::ShapeKind::Pentagon => "Pentagon",
        document::ShapeKind::Hexagon => "Hexagon",
        document::ShapeKind::Star => "Star",
        document::ShapeKind::Background => "Background",
        document::ShapeKind::Arrow => "Arrow",
        document::ShapeKind::Wedge => "Wedge",
        document::ShapeKind::Fan => "Fan",
        document::ShapeKind::Superformula => "Superformula",
        document::ShapeKind::Line => "Line",
        document::ShapeKind::ConcentrationLine => "ConcentrationLine",
        document::ShapeKind::AudioSpectrum => "AudioSpectrum",
    };
    let duration = (u64::from(gallery.project.frame_rate_num.max(1)) * 5
        / u64::from(gallery.project.frame_rate_den.max(1))).max(1);
    let size = if kind == document::ShapeKind::ConcentrationLine {
        document::ConcentrationLineStyle::DEFAULT_SIZE
    } else if kind == document::ShapeKind::AudioSpectrum { 500. } else if kind == document::ShapeKind::Line { 200. } else { 100. };
    let clip = Clip { portrait: None, shape: Some(document::Shape {
        kind, width: size, height: size,
        round: if matches!(kind, document::ShapeKind::Arrow | document::ShapeKind::Wedge) { 30.0 } else { 0.0 },
        ..document::Shape::default()
    }),
    ..document::clip(id, name, gallery.project.current_frame, duration, ClipKind::Image) };
    insert_visual_clip(gallery, clicked_track, clip, cx)
}

fn insert_visual_clip(gallery: &mut Gallery, clicked_track: Option<u64>, clip: Clip, cx: &mut Context<Gallery>) -> bool {
    let id = clip.id;
    let preferred = insertion_layer(gallery, clicked_track);
    if let Err(error) = item_placement::add(&mut gallery.project, &mut gallery.history, preferred, vec![(0, clip)]) {
        report_project_error(gallery, "アイテムを追加できませんでした", error);
        cx.notify();
        return false;
    }
    select_only(gallery, Some(id));
    gallery.reveal_selected_layer();
    gallery.status = "アイテムを追加しました";
    schedule_autosave(gallery, cx);
    restart_playback_from_cursor(gallery, cx);
    cx.notify();
    true
}


fn insert_scene_clip(gallery: &mut Gallery, source_scene_index: usize, cx: &mut Context<Gallery>) -> bool {
    let Some(source) = gallery.project.editor_timeline(source_scene_index, gallery.active_scene_index) else {
        gallery.status = "参照先のシーンが見つかりません";
        return false;
    };
    if gallery.project.scene_reaches(source_scene_index, gallery.active_scene_index) {
        gallery.status = "循環参照になるシーンは挿入できません";
        return false;
    }
    let duration_frames = scene_clip_duration(source, &gallery.project);
    // Editing swaps timeline contents, not scene titles.
    let title = &gallery.project.scene(source_scene_index).expect("validated scene").title;
    let id = gallery.project.tracks.iter()
        .flat_map(|track| &track.clips)
        .map(|clip| clip.id)
        .max().unwrap_or(0).saturating_add(1);
    let clip = Clip { portrait: None, scene_ref: Some(source_scene_index),
    ..document::clip(id, title, gallery.project.current_frame, duration_frames, ClipKind::Video) };
    insert_visual_clip(gallery, None, clip, cx)
}

fn scene_clip_duration(source: &Project, owner: &Project) -> u64 {
    let end = source.tracks.iter().flat_map(|track| &track.clips)
        .map(|clip| clip.start_frame + clip.duration_frames).max();
    let owner_rate = u128::from(owner.frame_rate_num);
    let owner_unit = u128::from(owner.frame_rate_den);
    let frames = match end {
        None => owner_rate.div_ceil(owner_unit),
        Some(end) => (u128::from(end) * u128::from(source.frame_rate_den) * owner_rate)
            .div_ceil(u128::from(source.frame_rate_num) * owner_unit),
    };
    frames.min(u128::from(u64::MAX)) as u64
}


fn insert_scene_template(project: &mut Project, history: &mut History, mut template: Project) -> Result<usize, String> {
    let index = project.selected_timeline_index + 1;
    let children = std::mem::take(&mut template.additional_scenes);
    let mut scenes = Vec::with_capacity(1 + children.len());
    scenes.push(template);
    scenes.extend(children);
    for c in scenes.iter_mut().flat_map(|s| &mut s.tracks).flat_map(|t| &mut t.clips) {
        if let Some(target) = &mut c.scene_ref { *target += index; }
    }
    let count = scenes.len();
    history.execute(project, EditCommand::InsertSceneTemplate { index, scenes })?;
    Ok(count)
}

fn create_scene(view: &mut Gallery, cx: &mut Context<Gallery>) {
    view.open_menu = None;
    let command = new_scene_edit(&view.project);
    if let Err(error) = view.history.execute(&mut view.project, command) {
        report_project_error(view, "シーンを追加できませんでした", error);
        return;
    }
    if let Some(copy) = &mut view.clipboard {
        copy.insert_scenes(view.project.selected_timeline_index, 1);
    }
    view.scene_windows.insert(view.project.selected_timeline_index, 1);
    view.active_scene_index = view.project.selected_timeline_index;
    reset_scene_local_state(view);
    view.status = "シーンを追加しました";
    schedule_autosave(view, cx);
    cx.notify();
}

fn new_scene_edit(project: &Project) -> EditCommand {
    let index = project.selected_timeline_index + 1;
    let names: BTreeSet<_> = std::iter::once(&project.title).chain(project.additional_scenes.iter().map(|s| &s.title)).collect();
    let title = (1..).map(|i| format!("Scene {i}")).find(|name| !names.contains(name)).unwrap();
    let mut scene = empty_timeline(title, [project.width, project.height],
        [project.frame_rate_num, project.frame_rate_den], 0, project.audio_sample_rate);
    scene.grid = project.grid;
    EditCommand::RestoreScene { index, active: index, scene: Box::new(scene), references: Vec::new() }
}

#[cfg(test)]
fn add_empty_scene(project: &mut Project) {
    let EditCommand::RestoreScene { scene, .. } = new_scene_edit(project) else { unreachable!() };
    project.additional_scenes.push(*scene);
}

fn empty_timeline(title: String, [width, height]: [u32; 2], [frame_rate_num, frame_rate_den]: [u32; 2], background_argb: u32, audio_sample_rate: u32) -> Project {
    Project {
        schema_version: 1,
        title, width, height, frame_rate_num, frame_rate_den, background_argb,
        camera: None,
        audio_sample_rate,
        voice_characters: Default::default(),
        pronunciation: Default::default(),
        scale: 100.0,
        position_x: 0.0,
        position_y: 0.0,
        rotation: 0.0,
        opacity: 100.0,
        tracks: vec![Track::empty_layer(1)],
        additional_scenes: Vec::new(),
        current_frame: 0, grid: None,
        selected_timeline_index: 0,
        layout_xml: None,
        tool_states: None,
        characters: None,
        collapsed_groups: Vec::new(),
    }
}

fn retimed_zoom(zoom: f32, old_rate: [u32; 2], new_rate: [u32; 2]) -> f32 {
    (f64::from(zoom) * f64::from(old_rate[0]) * f64::from(new_rate[1])
        / (f64::from(old_rate[1].max(1)) * f64::from(new_rate[0].max(1))))
        .clamp(f64::from(MIN_TIMELINE_ZOOM), f64::from(MAX_TIMELINE_ZOOM)) as f32
}

#[test]
fn retimed_zoom_preserves_frame_width_and_stays_in_safe_range() {
    assert!((retimed_zoom(2., [30, 1], [60, 1]) - 1.).abs() < f32::EPSILON);
    assert_eq!(retimed_zoom(MAX_TIMELINE_ZOOM, [60, 1], [1, 1]), MAX_TIMELINE_ZOOM);
    assert_eq!(retimed_zoom(MIN_TIMELINE_ZOOM, [1, 1], [60, 1]), MIN_TIMELINE_ZOOM);
}

fn retime_timeline_cursor(view: &mut Gallery, old_rate: [u32; 2]) {
    let new_rate = [view.project.frame_rate_num, view.project.frame_rate_den];
    if old_rate != new_rate {
        let end = export_range::scene_frames(&view.project);
        let retime = |frame| document::convert_timeline_frame(frame, old_rate, new_rate).unwrap_or(end).min(end);
        view.project.current_frame = retime(view.project.current_frame);
        view.timeline_origin_frame = retime(view.timeline_origin_frame);
        view.timeline_fraction = 0.;
        view.timeline_zoom = retimed_zoom(view.timeline_zoom, old_rate, new_rate);
    }
}

fn set_playhead(gallery: &mut Gallery, frame: u64, cx: &mut Context<Gallery>) {
    if gallery.project.current_frame == frame {
        return;
    }
    gallery.project.current_frame = frame;
    schedule_preview(gallery, cx);
    restart_playback_from_cursor(gallery, cx);
    cx.notify();
}

fn restart_playback_from_cursor(gallery: &mut Gallery, cx: &mut Context<Gallery>) {
    if gallery.is_playing {
        gallery.playback_generation = gallery.playback_generation.wrapping_add(1);
        let generation = gallery.playback_generation;
        let timeline_end = export_range::scene_frames(&gallery.project);
        gallery.playback_started_at = Some(std::time::Instant::now());
        kill_audio_child(gallery);
        if gallery.project.current_frame >= timeline_end {
            gallery.project.current_frame = timeline_end;
            gallery.is_playing = false;
            gallery.playback_started_at = None;
            gallery.status = "Playback reached end";
            schedule_preview(gallery, cx);
        } else {
            launch_audio_playback(gallery, generation, cx);
            spawn_playback_clock(gallery, generation, timeline_end, cx);
        }
    }
}

fn launch_audio_playback(gallery: &mut Gallery, generation: u64, cx: &mut Context<Gallery>) {
    let volume = if gallery.preview_muted { 0 } else { gallery.preview_volume };
    if volume == 0 {
        return;
    }
    gallery.audio_generation = gallery.audio_generation.wrapping_add(1);
    let audio_generation = gallery.audio_generation;
    let (project, scene) = project_for_render(gallery);
    let frame = gallery.project.current_frame;
    let speed = gallery.preview_speed;
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { audio::start_scene_playback(&project, scene, frame, volume, speed) })
            .await;
        let _ = this.update(cx, |view, cx| {
            if !view.is_playing || view.playback_generation != generation || view.audio_generation != audio_generation {
                return;
            }
            match result {
                Ok(child) => view.audio_child = child,
                Err(error) => {
                    eprintln!("{error}");
                    view.status = "Could not start audio playback";
                }
            }
            cx.notify();
        });
    })
    .detach();
}

fn kill_audio_child(gallery: &mut Gallery) {
    gallery.audio_generation = gallery.audio_generation.wrapping_add(1);
    gallery.audio_child = None;
}

// A cached frame can return before the next presentation (A → B → A).
// Only retire frames actually painted in this window, never another window's atlas.
fn track_preview_texture(window: &mut Window, cx: &mut App, image: Option<&std::sync::Arc<gpui::RenderImage>>) {
    let painted = window.use_keyed_state("preview-texture", cx, |_, _| None::<std::sync::Arc<gpui::RenderImage>>);
    if painted.read(cx).as_ref().map(std::sync::Arc::as_ptr) == image.map(std::sync::Arc::as_ptr) { return; }
    let old = painted.update(cx, |last, _| std::mem::replace(last, image.cloned()));
    if let Some(old) = old {
        window.on_next_frame(move |window, cx| {
            if painted.read(cx).as_ref().is_none_or(|current| !std::sync::Arc::ptr_eq(current, &old)) {
                let _ = window.drop_image(old);
            }
        });
    }
}

fn reset_scene_local_state(gallery: &mut Gallery) {
    preview_queue::invalidate_cache();
    gallery.media_bin = None;
    gallery.project.prepare_editor_layers();
    gallery.preview_image = None;
    gallery.preview_pan = gpui::Point::default();
    gallery.preview_pan_drag = None;
    gallery.active_layer = None;
    gallery.extra_layers.clear();
    select_only(gallery, None);
    gallery.open_menu = None;
    gallery.waveform_hover = None;
    gallery.reveal_cursor = true;
    gallery.timeline_origin_frame = 0;
    gallery.timeline_fraction = 0.;
    gallery.timeline_scroll_handle().set_offset(gpui::point(px(0.), px(0.)));
    gallery.is_playing = false;
    gallery.playback_generation = gallery.playback_generation.wrapping_add(1);
    gallery.playback_started_at = None;
    gallery.clip_drag = None;
    gallery.property_drag = None;
    gallery.inspector_drag = None;
    gallery.editing = None;
    gallery.caption_edit = None;
    gallery.export_dialog_open = false;
    gallery.export_range_editor = None;
    gallery.export_path = None;
    gallery.export_error = None;
    gallery.caption_style = None;
    gallery.effects_edit = None;
    gallery.effect_rows = [0; 2];
    gallery.mesh_source_size = None;
    gallery.media_metadata.clear();
    gallery.mesh_point = 0;
    gallery.playback_edit = None;
    gallery.seek_input = None;
    gallery.inspector_number_drag = None;
    gallery.inline_text_edit = None;
    gallery.character_edit = None;
    gallery.curves = None;
    gallery.mixer = None;
    gallery.transcribe = None;
    gallery.tracking = None;
    gallery.camera = None;
    gallery.render_queue = None;
    gallery.plugin_effect_index = None;
    gallery.plugin_edit = None;
    gallery.plugin_preview = None;
    gallery.scenario_edit = None;
    gallery.mouth_edit = None;
    gallery.relink_edit = None;
    gallery.track_edit = None;
    gallery.field_edit = None;
    gallery.item_color_edit = None;
    gallery.expression_edit = None;
    gallery.space_edit = None;
    gallery.search_edit = None;
    gallery.script_list = None;
    gallery.production = None;
    gallery.obs_keys = None;
    gallery.shape_edit = None;
    gallery.video_info_edit = None;
    gallery.preview_position_drag = None;
    kill_audio_child(gallery);
}

fn project_for_render(gallery: &Gallery) -> (Project, usize) {
    if gallery.project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.scene_ref.is_some()) {
        return (project_for_save(&gallery.project, gallery.active_scene_index).into_owned(), gallery.active_scene_index);
    }
    let mut project = gallery.project.clone();
    project.additional_scenes.clear();
    (project, 0)
}

fn swap_scene_timeline(project: &mut Project, scene_index: usize) -> bool {
    let Some(scene) = scene_index
        .checked_sub(1)
        .and_then(|index| project.additional_scenes.get_mut(index))
    else {
        return false;
    };
    std::mem::swap(&mut project.current_frame, &mut scene.current_frame);
    std::mem::swap(&mut project.grid, &mut scene.grid);
    std::mem::swap(&mut project.camera, &mut scene.camera);
    std::mem::swap(&mut project.width, &mut scene.width);
    std::mem::swap(&mut project.height, &mut scene.height);
    std::mem::swap(&mut project.frame_rate_num, &mut scene.frame_rate_num);
    std::mem::swap(&mut project.frame_rate_den, &mut scene.frame_rate_den);
    std::mem::swap(&mut project.audio_sample_rate, &mut scene.audio_sample_rate);
    std::mem::swap(&mut project.background_argb, &mut scene.background_argb);
    std::mem::swap(&mut project.scale, &mut scene.scale);
    std::mem::swap(&mut project.position_x, &mut scene.position_x);
    std::mem::swap(&mut project.position_y, &mut scene.position_y);
    std::mem::swap(&mut project.rotation, &mut scene.rotation);
    std::mem::swap(&mut project.opacity, &mut scene.opacity);
    std::mem::swap(&mut project.tracks, &mut scene.tracks);
    true
}

fn restore_active_scene(project: &mut Project) -> usize {
    let index = project.selected_timeline_index.min(project.additional_scenes.len());
    switch_project_scene(project, 0, index);
    project.selected_timeline_index = index;
    index
}

fn switch_project_scene(
    project: &mut Project,
    active_scene_index: usize,
    target_scene_index: usize,
) -> bool {
    let scene_count = project.additional_scenes.len() + 1;
    if active_scene_index >= scene_count || target_scene_index >= scene_count {
        return false;
    }
    if active_scene_index == target_scene_index {
        return true;
    }
    if active_scene_index > 0 && !swap_scene_timeline(project, active_scene_index) {
        return false;
    }
    target_scene_index == 0 || swap_scene_timeline(project, target_scene_index)
}

fn project_for_save(project: &Project, active_scene_index: usize) -> Cow<'_, Project> {
    let active_scene_index = active_scene_index.min(project.additional_scenes.len());
    if active_scene_index == 0 && project.selected_timeline_index == 0 {
        return Cow::Borrowed(project);
    }
    let mut canonical = project.clone();
    if active_scene_index > 0 {
        assert!(switch_project_scene(&mut canonical, active_scene_index, 0));
    }
    canonical.selected_timeline_index = active_scene_index;
    Cow::Owned(canonical)
}

fn sync_scene_swap(view: &mut Gallery, left: usize) {
    view.scene_windows.swap(left);
    view.active_scene_index = view.project.selected_timeline_index;
    if let Some(copy) = &mut view.clipboard { copy.swap_scenes(left); }
}

fn sync_scene_count(view: &mut Gallery) {
    view.active_scene_index = view.project.selected_timeline_index;
    reset_scene_local_state(view);
    project_open::discard_scene_copy(view);
}

fn delete_scene(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    let active = view.active_scene_index;
    let select = if active > index { active - 1 } else { active.min(view.project.additional_scenes.len().saturating_sub(1)) };
    if let Err(error) = view.history.execute(&mut view.project, EditCommand::DeleteScene { index, select }) {
        report_project_error(view, "シーンを削除できませんでした", error);
        return;
    }
    view.scene_windows.remove(index, 1);
    sync_scene_count(view);
    view.status = "シーンを削除しました";
    schedule_autosave(view, cx);
    cx.notify();
}

fn scene_tab_entries(view: &Gallery, index: usize, theme: ThemeKind, cx: &Context<Gallery>)
    -> [gpui::Stateful<gpui::Div>; 4]
{
    let [left, right] = [("シーンを左に移動", false), ("シーンを右に移動", true)].map(|(label, right)| {
        let target = adjacent_scene(index, view.project.additional_scenes.len(), right);
        let enabled = target.is_some();
        editor_menu_command(label, None, false, enabled, theme, cx, move |view, _, cx| {
            let Some(target) = target else { return };
            let left = index.min(target);
            if let Err(error) = view.history.execute(&mut view.project, EditCommand::SwapScenes { left }) {
                report_project_error(view, "シーンを移動できませんでした", error);
                return;
            }
            sync_scene_swap(view, left);
            view.status = "シーンを移動しました";
            schedule_autosave(view, cx);
            cx.notify();
        }).menu_icon(if right { Icon::MoveRight } else { Icon::MoveLeft }, theme, enabled)
    });
    [left, right,
        editor_menu_command("シーンを削除…", None, false, !view.project.additional_scenes.is_empty(),
            theme, cx, move |view, window, cx| track_editor::remove_scene(view, index, window, cx))
            .menu_icon(Icon::Delete, theme, !view.project.additional_scenes.is_empty()),
        editor_menu_command("参照元のアイテムに移動…", None, false,
            scene_uses(&view.project, view.active_scene_index, index).next().is_some(), theme, cx,
            move |view, window, cx| view.toggle_menu(EditorMenu::SceneUses(index), window, cx))
            .menu_icon(Icon::Scene, theme, scene_uses(&view.project, view.active_scene_index, index).next().is_some())]
}

fn adjacent_scene(active: usize, last: usize, forward: bool) -> Option<usize> {
    if forward {
        (active < last).then(|| active + 1)
    } else {
        active.checked_sub(1)
    }
}

fn switch_active_scene(
    gallery: &mut Gallery,
    scene_index: usize,
    cx: &mut Context<Gallery>,
) {
    if scene_index == gallery.active_scene_index
        || !switch_project_scene(
            &mut gallery.project,
            gallery.active_scene_index,
            scene_index,
        )
    {
        return;
    }
    gallery.active_scene_index = scene_index;
    gallery.project.selected_timeline_index = scene_index;
    reset_scene_local_state(gallery);
    gallery.plugin_preview = None;
    gallery.status = "シーンを切り替えました";
    schedule_preview(gallery, cx);
}

fn schedule_autosave(gallery: &mut Gallery, cx: &mut Context<Gallery>) {
    gallery.plugin_preview = None;
    schedule_preview(gallery, cx);
    gallery.dirty = true;
    gallery.autosave_generation = gallery.autosave_generation.wrapping_add(1);
    let generation = gallery.autosave_generation;
    let key = gallery.project_key.clone();
    cx.spawn(async move |this, cx| {
        Timer::after(std::time::Duration::from_secs(3)).await;
        let snapshot = this
            .update(cx, |gallery, _| {
                (gallery.dirty && gallery.autosave_generation == generation).then(|| {
                    project_for_save(&gallery.project, gallery.active_scene_index).into_owned()
                })
            })
            .ok()
            .flatten();
        let Some(project) = snapshot else { return };
        let result = project.save(&recovery::snapshot_path(&key, generation));
        let _ = this.update(cx, |gallery, cx| {
            if gallery.autosave_generation == generation && gallery.project_key == key {
                if result.is_ok() {
                    gallery.recoveries = recovery::list();
                } else {
                    gallery.status = "Autosave failed";
                }
                cx.notify();
            }
        });
    })
    .detach();
}

// An unbundled binary has no Info.plist icon, so the Dock would show a terminal icon.
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    let Some(main_thread) = MainThreadMarker::new() else { return };
    let data = NSData::with_bytes(include_bytes!("../assets/svvm.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: called on the main thread with a fully initialised image.
        unsafe { NSApplication::sharedApplication(main_thread).setApplicationIconImage(Some(&image)) };
    }
}

// GPUI's start_window_move/resize are compositor requests, not AppKit operations.
fn native_titlebar() -> Option<gpui::TitlebarOptions> {
    cfg!(target_os = "macos").then(gpui::TitlebarOptions::default)
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let live = arguments.first().is_some_and(|flag| flag == "--mcp-gui");
    let startup_path = match arguments.as_slice() {
        [_, root, rest @ ..] if live && rest.len() <= 1 => {
            match cli::mcp::startup(Path::new(root), rest.first().map(Path::new)) {
                Ok(path) => path,
                Err(error) => { eprintln!("{error}"); std::process::exit(1); }
            }
        }
        [path] if ymmp::is_ymmp(Path::new(path)) ||
            Path::new(path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json")) => {
            Some(std::path::PathBuf::from(path))
        }
        [] => None,
        _ => {
            if let Err(error) = cli::run(&arguments) {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return;
        }
    };
    let startup_is_ymmp = startup_path.as_deref().is_some_and(ymmp::is_ymmp);
    let initial_project = match startup_path.as_deref().map(project_open::load).transpose() {
        Ok(project) => project,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    Application::new().with_assets(icons::Assets).run(move |cx: &mut App| {
        #[cfg(target_os = "macos")]
        set_dock_icon();
        text_input::bind_keys(cx);
        let layout = workspace::Workspace::load();
        let mut project = initial_project.unwrap_or_else(|| {
            let [width, height, fps] = layout.new_project_video;
            workspace::with_characters(empty_timeline("無題".into(), [width, height], [fps, 1], 0xff00_0000, layout.new_project_audio_rate))
        });
        let active_scene_index = restore_active_scene(&mut project);
        project.prepare_editor_layers();
        let startup_project_path = startup_path.filter(|_| !startup_is_ymmp);
        let mut options = WindowOptions::default();
        options.window_decorations = Some(WindowDecorations::Client);
        options.titlebar = native_titlebar();
        options.window_min_size = Some(size(px(710.), px(412.)));
        cx.open_window(options, move |window, cx| {
            window.set_window_title("SVVM");
            window.set_app_id("svvm");
            let focus_handle = cx.focus_handle();
            window.focus(&focus_handle);
            let recoveries = recovery::list();
            let theme = if layout.follow_system_theme { system_theme(window.appearance()) } else { layout.theme };
            let dialogue_input = cx.new(|cx| {
                TextInput::new("", theme, cx).with_height(22.).fill_height().with_placeholder("ここにセリフを入力")
            });
            let menu_focus = cx.focus_handle().tab_index(-1);
            let edit_pane_focus = cx.focus_handle().tab_stop(true);
            let edit_headers = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
            let item_headers = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
            let view = cx.new(|_| Gallery {
                theme,
                follow_system_theme: layout.follow_system_theme,
                status: if startup_is_ymmp { "YMM4プロジェクトを読み込みました。編集はSVVM形式で保存できます" }
                    else if startup_project_path.is_none() { "Ctrl+S で保存してから話者を設定してください" }
                    else { "プロジェクトを開きました" },
                export_error: None,
                export_job: None,
                export_dialog_open: false,
                export_range_editor: None,
                export_wav: false,
                export_sidecars: layout.export_sidecars,
                export_path: None,
                export_width: 1920,
                export_height: 1080,
                export_video_bitrate_kbps: 18_000,
                export_audio_bitrate_kbps: 320,
                focus_handle,
                menu_focus,
                edit_pane_focus,
                edit_headers,
                edit_branch: None,
                item_flyout: None,
                item_headers,
                scenario_generation: 0,
                scenario_error: None,
                dialogue_input,
                dialogue_character: None,
                recent_media: recent_media::load(),
                dialogue_menu_open: false,
                auto_portrait: layout.auto_portrait,
                seek_after_voice: layout.seek_after_voice,
                horizontal_media: layout.horizontal_media,
                dialogue_busy: false,
                open_menu: None,
                file_menu_section: None,
                native_menus: Default::default(),
                help_page: None,
                setup_report: None,
                setup_running: false,
                expression_edit: None,
                project_io_error: None,
                shortcuts: shortcuts::Shortcuts::load(),
                shortcut_recording: None,
                shortcut_error: None,
                editing: None,
                collapsed_inspector_sections: BTreeSet::new(),
                caption_edit: None,
                caption_style: None,
                effects_edit: None,
                effect_search: None,
                effect_rows: [0; 2],
                transition_effect_side: document::TransitionSide::Before,
                inspector_number_drag: None,
                inline_text_edit: None,
                playback_edit: None,
                character_edit: None,
                media_bin: None,
                curves: None,
                mixer: None,
                render_queue: None,
                render_jobs: Default::default(),
                encoder: Default::default(),
                transcribe: None,
                tracking: None,
                camera: None,
                plugin_effect_index: None,
                plugin_edit: None,
                plugin_panels: Default::default(),
                plugin_preview: None,
                plugin_busy: false,
                packages: packages::Packages::load(),
                plugin_report: String::new(),
                motion_report: String::new(),
                // The macOS menu bar lists plugin commands without opening the in-window Tools menu.
                plugin_menu: if cfg!(target_os = "macos") { plugins::registry::list().unwrap_or_default() } else { Vec::new() },
                video_info_edit: None,
                scenario_edit: None,
                mouth_edit: None,
                relink_edit: None,
                track_edit: None,
                field_edit: None,
                space_edit: None,
                search_edit: None,
                script_list: None,
                production: None,
                obs_keys: None,
                clipboard: None,
                effect_clipboard: None,
                active_scene_index,
                scene_windows: Default::default(),
                project,
                history: History::default(),
                selected_clip: None,
                active_layer: None,
                extra_layers: BTreeSet::new(),
                extra_clips: Default::default(),
                dirty: startup_is_ymmp,
                autosave_generation: 0,
                project_key: startup_project_path.as_deref().map(|path| recovery::key_for_path(Some(path)))
                    .unwrap_or_else(recovery::new_session_key),
                recoveries,
                project_path: startup_project_path,
                reveal_cursor: true,
                timeline_zoom: 1.0,
                timeline_origin_frame: 0,
                timeline_fraction: 0.,
                wheel_steps: Default::default(),
                timeline_scroll: Default::default(),
                is_playing: false,
                playback_generation: 0,
                playback_started_at: None,
                playback_start_frame: 0,
                repeat_preview: layout.repeat_preview,
                clip_drag: None,
                property_drag: None,
                inspector_drag: None,
                preview_image: None,
                preview_zoom: None,
                preview_zoom_input: None,
                seek_input: None,
                preview_pan: gpui::Point::default(),
                preview_pan_drag: None,
                preview_position_drag: None,
                mesh_point: 0,
                mesh_source_size: None,
                media_metadata: Default::default(),
                control_points: layout.control_points,
                preview_hovered: false,
                preview_queue: Default::default(),
                audio_child: None,
                audio_generation: 0,
                preview_volume: layout.preview_volume,
                preview_muted: layout.preview_muted,
                preview_speed: layout.preview_speed,
                preview_volume_update: None,
                media_generation: 0,
                waveform_cache: Default::default(),
                waveform_pending: false,
                waveform_visibility: layout.waveform_visibility,
                new_project_video: layout.new_project_video,
                new_project_audio_rate: layout.new_project_audio_rate,
                item_colors: layout.item_colors,
                item_color_edit: None,
                waveform_hover: None,
                thumbnail_cache: Default::default(),
                thumbnail_pending: false,
                dock: layout.dock.unwrap_or_else(|| dock::Dock::legacy(layout.preview_width, layout.preview_height, layout.inspector_dock)),
                panel_bounds: Default::default(),
                detached: [None; 5],
                menu_window: None,
                dialog_host: Default::default(),
                preview_visible: layout.preview_visible,
                inspector_visible: layout.inspector_visible,
                tool_titles_visible: layout.tool_titles_visible,
                status_bar_hidden: layout.status_bar_hidden,
                always_show_scene_tabs: layout.always_show_scene_tabs,
                compact_dialogue: layout.compact_dialogue,
                timeline_snap: layout.timeline_snap,
                snap_distance: layout.snap_distance,
                layer_distance: layout.layer_distance,
                layer_height: layout.layer_height.clamp(14., MAX_LAYER_HEIGHT),
                preview_snap: layout.preview_snap,
                timeline_guides: layout.timeline_guides,
                workspace_resized: false,
                shape_edit: None,
            });
            let owner = view.downgrade();
            window.observe_window_appearance(move |window, cx| {
                let _ = owner.update(cx, |view, cx| {
                    if view.follow_system_theme {
                        apply_theme(view, system_theme(window.appearance()), cx);
                        cx.notify();
                    }
                });
            }).detach();
            if cfg!(target_os = "macos") {
                let owner = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = owner.update(cx, Gallery::request_quit);
                    false
                });
                // The editor's own listener handles commands while it is key; this one covers
                // detached panes and dialogs, whose dispatch falls through to global listeners.
                let (handle, owner) = (window.window_handle(), view.downgrade());
                cx.on_action(move |command: &native_menu::NativeCommand, cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        owner.update(cx, |view, cx| native_menu::run(view, command, window, cx))
                    });
                });
                let (handle, owner) = (window.window_handle(), view.downgrade());
                cx.on_action(move |shortcut: &native_menu::NativeShortcut, cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        owner.update(cx, |view, cx| native_menu::run_shortcut(view, shortcut, window, cx))
                    });
                });
            }
            if startup_is_ymmp {
                view.update(cx, schedule_autosave);
            } else if !live && view.read(cx).project_path.is_none() && view.read(cx).recoveries.is_empty() && setup::first_run() {
                view.update(cx, |view, cx| setup::open(view, window, cx));
            }
            if live {
                view.update(cx, |view, cx| cli::mcp::attach(view, window, cx));
            }
            view
        })
        .expect("open GPUI window");
    });
}
#[cfg(test)]
mod thumbnail_speed_tests {
    use super::*;

    #[test]
    fn thumbnail_uses_fractional_speed_origin_and_video_frame_sampling() {
        let mut clip = document::clip(1, "video", 0, 30, ClipKind::Video);
        clip.source = Some("movie.mp4".into());
        clip.source_start_frame = 10;
        clip.speed_offset = 2.5;
        assert_eq!(thumbnail_key(&clip, 1. / 30., Some(10.)),
            Some(("movie.mp4", 400_000, false, false)));
    }
}

#[cfg(test)]
mod scene_switch_tests {
    use super::*;

    #[test]
    fn nested_scene_template_rebases_both_graphs_and_undo_restores_original() {
        let mut project = Project::sample();
        add_empty_scene(&mut project);
        add_empty_scene(&mut project);
        project.tracks[0].clips[0].scene_ref = Some(2);
        project.selected_timeline_index = 1;
        restore_active_scene(&mut project);
        let original = serde_json::to_value(&project).unwrap();
        let mut template = Project::sample();
        add_empty_scene(&mut template);
        template.tracks[0].clips[0].scene_ref = Some(1);
        let mut history = History::default();
        assert_eq!(insert_scene_template(&mut project, &mut history, template).unwrap(), 2);
        let saved = project_for_save(&project, 2);
        assert_eq!(saved.tracks[0].clips[0].scene_ref, Some(4));
        assert_eq!(saved.additional_scenes[1].tracks[0].clips[0].scene_ref, Some(3));
        let inserted = serde_json::to_value(&project).unwrap();
        history.undo(&mut project).unwrap();
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
        history.redo(&mut project).unwrap();
        assert_eq!(serde_json::to_value(&project).unwrap(), inserted);
    }

    #[test]
    fn cross_scene_history_tracks_duplicate_ids_and_replays_insert_after_active() {
        let mut p = Project::sample();
        p.additional_scenes = vec![Project::sample()];
        p.additional_scenes[0].title = "Scene 2".into();
        p.grid = timeline_grid::Grid::parse("120bpm 15 3").unwrap();
        let mut history = History::default();
        let original = serde_json::to_value(&p).unwrap();
        let create = new_scene_edit(&p);
        history.execute(&mut p, create).unwrap();
        assert_eq!(p.selected_timeline_index, 1);
        assert_eq!(p.additional_scenes[0].title, "Scene 1");
        assert_eq!(p.grid, p.additional_scenes[0].grid);
        for (scene, title) in [(0, "first"), (2, "second")] {
            let previous = p.selected_timeline_index;
            assert!(switch_project_scene(&mut p, previous, scene));
            p.selected_timeline_index = scene;
            let track_id = p.tracks[0].id;
            history.execute(&mut p, EditCommand::SetTrackSettings { track_id, name: title.into(),
                color_argb: document::DEFAULT_TRACK_COLOR, volume: 100. }).unwrap();
        }
        assert!(switch_project_scene(&mut p, 2, 1));
        p.selected_timeline_index = 1;
        for expected in [2, 0, 0] {
            assert!(history.undo(&mut p).unwrap());
            assert_eq!(p.selected_timeline_index, expected);
        }
        assert_eq!(serde_json::to_value(&p).unwrap(), original);
        for expected in [1, 0, 2] {
            assert!(history.redo(&mut p).unwrap());
            assert_eq!(p.selected_timeline_index, expected);
        }
        let saved = project_for_save(&p, 2);
        assert_eq!(saved.tracks[0].name, "first");
        assert_eq!(saved.additional_scenes[1].tracks[0].name, "second");
    }

    #[test]
    fn deleting_scene_removes_only_its_references_and_restores_order_and_selection() {
        for active in 0..=2 {
            for index in 0..=2 {
                let mut p = Project::sample();
                p.title = "Root".into();
                let mut history = History::default();
                assert!(history.execute(&mut p, EditCommand::DeleteScene { index: 0, select: 0 }).is_err());
                add_empty_scene(&mut p);
                add_empty_scene(&mut p);
                p.additional_scenes[0].width = 720;
                p.additional_scenes[1].width = 640;
                let owner = (index + 1) % 3;
                let other = (index + 2) % 3;
                let scene = if owner == 0 { &mut p } else { &mut p.additional_scenes[owner - 1] };
                scene.tracks[0].clips = [index, other, index].into_iter().enumerate().map(|(i, target)| {
                    let mut c = document::clip(900 + i as u64, "scene", 10 * i as u64, 10, ClipKind::Video);
                    c.scene_ref = Some(target);
                    c
                }).collect();
                p.selected_timeline_index = active;
                restore_active_scene(&mut p);
                let original = serde_json::to_value(&p).unwrap();
                let select = if active > index { active - 1 } else { active.min(1) };
                history.execute(&mut p, EditCommand::DeleteScene { index, select }).unwrap();
                let saved = project_for_save(&p, p.selected_timeline_index);
                let clips = &saved.scene(owner - usize::from(owner > index)).unwrap().tracks[0].clips;
                assert_eq!(clips.len(), 1);
                assert_eq!(clips[0].scene_ref, Some(other - usize::from(other > index)));
                assert_eq!(saved.selected_timeline_index, if active > index { active - 1 } else { active.min(1) });
                let deleted = serde_json::to_value(&p).unwrap();
                history.undo(&mut p).unwrap();
                assert_eq!(serde_json::to_value(&p).unwrap(), original);
                history.redo(&mut p).unwrap();
                assert_eq!(serde_json::to_value(&p).unwrap(), deleted);
            }
        }
    }

    #[test]
    fn scene_moves_preserve_active_timeline_and_references_across_root_and_undo() {
        for active in 0..=2 {
            let mut project = Project::sample();
            project.title = "Root".into();
            add_empty_scene(&mut project);
            add_empty_scene(&mut project);
            project.tracks[0].clips[0].scene_ref = Some(1);
            project.additional_scenes[0].width = 720;
            project.additional_scenes[1].width = 640;
            project.selected_timeline_index = active;
            restore_active_scene(&mut project);
            let original = serde_json::to_value(&project).unwrap();
            let width = project.width;
            let mut history = History::default();
            for left in [0, 1] {
                history.execute(&mut project, EditCommand::SwapScenes { left }).unwrap();
                assert_eq!(project.width, width);
                let saved = project_for_save(&project, project.selected_timeline_index);
                assert_eq!(saved.title, "Scene 1");
                assert_eq!(saved.width, 720);
                let moved = &saved.additional_scenes[left];
                assert_eq!(moved.title, "Root");
                assert_eq!(moved.tracks[0].clips[0].scene_ref, Some(0));
            }
            assert!(history.execute(&mut project, EditCommand::SwapScenes { left: 2 }).is_err());
            let final_state = serde_json::to_value(&project).unwrap();
            for _ in 0..2 { assert!(history.undo(&mut project).unwrap()); }
            assert_eq!(serde_json::to_value(&project).unwrap(), original);
            for _ in 0..2 { assert!(history.redo(&mut project).unwrap()); }
            assert_eq!(serde_json::to_value(&project).unwrap(), final_state);
        }
    }

    #[test]
    fn renaming_an_active_child_keeps_root_and_supports_undo_and_redo() {
        let mut project = Project::sample();
        let root_title = project.title.clone();
        add_empty_scene(&mut project);
        assert!(switch_project_scene(&mut project, 0, 1));
        let mut history = History::default();
        history.execute(&mut project, EditCommand::RenameScene {
            index: 1, title: "立ち絵シーン".into(),
        }).unwrap();
        let saved = project_for_save(&project, 1);
        assert_eq!(saved.title, root_title);
        assert_eq!(saved.additional_scenes[0].title, "立ち絵シーン");
        history.undo(&mut project).unwrap();
        assert_eq!(project.additional_scenes[0].title, "Scene 1");
        history.redo(&mut project).unwrap();
        assert_eq!(project.additional_scenes[0].title, "立ち絵シーン");
    }

    #[test]
    fn adjacent_scenes_stop_at_both_ends_without_wrapping() {
        assert_eq!(adjacent_scene(0, 0, true), None);
        assert_eq!(adjacent_scene(0, 2, false), None);
        assert_eq!(adjacent_scene(2, 2, true), None);
        assert_eq!(adjacent_scene(1, 2, true), Some(2));
        assert_eq!(adjacent_scene(1, 2, false), Some(0));
    }

    fn first_clip_id(project: &Project) -> u64 {
        project.tracks[0].clips[0].id
    }

    #[test]
    fn switching_keeps_each_scene_and_saves_in_canonical_order() {
        let mut project = Project::sample();
        let mut first_scene = Project::sample();
        first_scene.tracks[0].clips[0].id = 1_000;
        first_scene.frame_rate_num = 24;
        first_scene.audio_sample_rate = 44_100;
        first_scene.background_argb = 0;
        let mut second_scene = Project::sample();
        second_scene.tracks[0].clips[0].id = 2_000;
        second_scene.current_frame = 123;
        second_scene.grid = timeline_grid::Grid::parse("120bpm 15 3").unwrap();
        second_scene.width = 1280;
        second_scene.background_argb = 0x8099_2200;
        project.additional_scenes = vec![first_scene, second_scene];

        assert!(matches!(project_for_save(&project, 0), Cow::Borrowed(_)));
        assert!(switch_project_scene(&mut project, 0, 1));
        assert_eq!(first_clip_id(&project), 1_000);
        assert_eq!(project.frame_rate_num, 24);
        assert_eq!(project.audio_sample_rate, 44_100);
        assert_eq!(project.background_argb, 0);
        assert!(switch_project_scene(&mut project, 1, 2));
        assert_eq!(first_clip_id(&project), 2_000);
        assert_eq!(project.width, 1280);
        assert_eq!(first_clip_id(&project.additional_scenes[0]), 1_000);

        let saved = project_for_save(&project, 2);
        assert_eq!(first_clip_id(&saved), 100);
        assert_eq!(saved.width, 1920);
        assert_eq!(saved.frame_rate_num, 30);
        assert_eq!(first_clip_id(&saved.additional_scenes[0]), 1_000);
        assert_eq!(saved.additional_scenes[0].frame_rate_num, 24);
        assert_eq!(saved.additional_scenes[0].audio_sample_rate, 44_100);
        assert_eq!(first_clip_id(&saved.additional_scenes[1]), 2_000);
        assert_eq!(saved.additional_scenes[1].width, 1280);
        assert_eq!(saved.background_argb, 0xff00_0000);
        assert_eq!(saved.additional_scenes[0].background_argb, 0);
        assert_eq!(saved.additional_scenes[1].background_argb, 0x8099_2200);
        let mut reopened = saved.into_owned();
        assert_eq!(restore_active_scene(&mut reopened), 2);
        assert_eq!(first_clip_id(&reopened), 2_000);
        assert_eq!(reopened.current_frame, 123);
        assert_eq!(reopened.grid.unwrap().settings(), "120bpm 15 3");
        assert_eq!(reopened.additional_scenes[1].current_frame, 0);
        assert_eq!(first_clip_id(&reopened.additional_scenes[1]), 100);
        assert!(switch_project_scene(&mut project, 2, 0));
        assert_eq!(first_clip_id(&project), 100);
        assert_eq!(project.width, 1920);
    }
}

#[cfg(test)]
mod scene_placement_tests {
    use super::*;

    #[test]
    fn voice_timeline_shows_the_line_not_the_generated_wav_name() {
        let project = Project::sample();
        let mut clip = document::clip(1, "話者 (VOICEVOX 3)", 0, 30, ClipKind::Audio);
        clip.source = Some("0001.wav".into());
        assert_eq!(timeline_item_label(&project, &clip), "話者 (VOICEVOX 3)");
        assert_eq!(timeline_item_description(&project, &clip), "音声 / 0001.wav");
        clip.voice = Some(document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "話者".into(), speaker: 3, text: "明日\r\nまたね".into(), spoken_text: "あしたまたね".into(),
            custom_reading: true, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None,
        });
        clip.remark = "メモ".into();
        assert_eq!(timeline_item_label(&project, &clip), "明日またね");
        assert_eq!(timeline_item_description(&project, &clip), "話者 / 明日\r\nまたね\n読み：あしたまたね\n0001.wav\nメモ");
    }

    #[test]
    fn grouped_portrait_runs_show_the_dialogue_line() {
        let mut standalone = Project::sample();
        standalone.tracks = vec![document::Track::empty_layer(1)];
        for (id, name, file) in [(1, "Mouth closed", "closed.png"), (2, "Mouth open", "open.png")] {
            let mut pose = document::clip(id, name, (id - 1) * 5, 5, ClipKind::Image);
            pose.source = Some(format!("素材/ずんだもん/{file}"));
            pose.group_id = Some(7);
            standalone.tracks[0].clips.push(pose);
        }
        for pose in &standalone.tracks[0].clips {
            assert_eq!(timeline_item_description(&standalone, pose), "立ち絵 / ずんだもん\n10 フレーム");
        }
        let mut project = Project::sample();
        let mut voice = document::clip(1, "voice", 0, 30, ClipKind::Audio);
        voice.group_id = Some(7);
        voice.voice = Some(document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "ずんだもん".into(), speaker: 3, text: "こんにちは".into(), spoken_text: "こんにちは".into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None,
        });
        let line = voice.voice.as_ref().unwrap();
        assert_eq!(dialogue_reading(line, "字幕のみ変更"), "こんにちは");
        assert_eq!(dialogue_reading(line, "こんにちは"), "");
        let mut caption = document::clip(2, "字幕のみ変更", 0, 30, ClipKind::Text);
        caption.group_id = Some(7);
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2), Track::empty_layer(3)];
        project.tracks[0].clips.push(voice);
        project.tracks[1].clips.push(caption);
        for (index, (name, file)) in [("Mouth closed", "closed.png"), ("Mouth open", "open.png"),
            ("Blink (mouth open)", "blink-open.png")].into_iter().enumerate() {
            let mut pose = document::clip(3 + index as u64, name, index as u64 * 10, 10, ClipKind::Image);
            pose.source = Some(file.into());
            pose.group_id = Some(7);
            project.tracks[2].clips.push(pose);
        }
        project.voice_characters = serde_json::from_str(r#"{"ずんだもん":{"style":3,"defaults":{"color":4278255360}}}"#).unwrap();
        for (row, expected) in [(0, Some(0xff00ff00)), (1, None), (2, Some(0xff00ff00))] {
            let item = &project.tracks[row].clips[0];
            let character = item_color_editor::character(&project, item);
            assert_eq!(item_color_editor::custom_color(&project, &[None; 6], item, character), expected);
        }
        let poses = &project.tracks[2].clips;
        assert_eq!(poses.chunk_by(regenerate::matching_poses).count(), 1);
        assert_eq!(timeline_item_label(&project, &project.tracks[0].clips[0]), "ずんだもん / こんにちは");
        assert_eq!(timeline_item_label(&project, &project.tracks[1].clips[0]), "字幕のみ変更");
        let voice = &project.tracks[0].clips[0];
        assert_eq!(inline_target(&project, voice, ItemText::Caption).unwrap().id, 2);
        assert_eq!(inline_target(&project, voice, ItemText::Remark).unwrap().id, 1);
        assert_eq!(timeline_item_label(&project, &poses[0]), "立ち絵 / ずんだもん");
        assert_eq!(timeline_item_description(&project, &poses[1]), "立ち絵 / ずんだもん\n30 フレーム");
        assert_eq!(regenerate::editor_pair(&project, &poses[2]).unwrap().1.id, 2);
        assert!(clip_selection::Direction::Right.target(&project, poses[0].id, 0, 30, &[]).is_none());
        assert_eq!(clip_selection::folded_layers(&project, Some(1), true), [1, 2]);
        assert_eq!(clip_selection::folded_layers(&project, Some(2), true), [2]);
        assert_eq!(clip_selection::folded_layers(&project, Some(3), true), [1]);
        assert!(clip_selection::folded_layers(&project, None, false).is_empty());
        let mut linked = project.clone();
        portrait_timeline::add_continuous(&project, &mut linked.tracks).unwrap();
        assert_eq!(clip_selection::folded_layers(&linked, Some(1), false), [2]);
        assert!(clip_selection::folded_layers(&linked, Some(4), false).is_empty());
        linked.tracks[3].clips[0].duration_frames = 29;
        assert!(clip_selection::folded_layers(&linked, None, false).is_empty());
        linked.tracks[3].clips[0].duration_frames = 30;
        linked.tracks[3].visible = false;
        assert!(clip_selection::folded_layers(&linked, None, false).is_empty());
        linked.tracks[3].visible = true;
        linked.tracks[2].clips.push(document::clip(20, "Decoration", 30, 10, ClipKind::Image));
        assert!(clip_selection::folded_layers(&linked, None, false).is_empty());
        assert_eq!(physical_layer(&[1, 2, 5], 1), 3);
        assert_eq!(physical_layer(&[1, 2, 5], 3), 6);
        for frame in [10, 14] {
            let (edit, right) = project.split_clips(frame, None).unwrap().unwrap();
            assert_eq!(clip_selection::split_focus(&project, &edit, 2, frame), Some(right[1]));
            let focus = clip_selection::split_focus(&project, &edit, 3, frame).unwrap();
            let mut split = project.clone();
            split.execute(edit).unwrap();
            let run = clip_selection::portrait_run(&split, focus).unwrap();
            assert_eq!(run[0].start_frame, frame);
            assert_eq!(regenerate::editor_pair(&split, &run[0]).unwrap().0.id, right[0]);
        }
        let mut history = document::History::default();
        history.execute(&mut project, EditCommand::SetClipEffects {
            clip_id: 4, effects: vec![ClipEffect::Grayscale],
        }).unwrap();
        assert!(project.tracks[2].clips.iter().all(|pose| pose.effects == [ClipEffect::Grayscale]));
        assert!(project.tracks[..2].iter().all(|track| track.clips[0].effects.is_empty()));
        assert!(regenerate::retake_sources(&project, 1).is_ok());
        history.undo(&mut project).unwrap();
        assert!(project.tracks[2].clips.iter().all(|pose| pose.effects.is_empty()));
        history.redo(&mut project).unwrap();
        assert_eq!(clip_selection::portrait_run(&project, 4).unwrap().len(), 3);
        history.undo(&mut project).unwrap();
        for command in [
            EditCommand::SetClipHidden { clip_id: 4, hidden: true },
            EditCommand::SetClipFlipHorizontal { clip_id: 4, flip_horizontal: true },
            EditCommand::SetClipClipping { clip_id: 4, clipping: true },
            EditCommand::SetClipAlwaysOnTop { clip_id: 4, always_on_top: true },
            EditCommand::SetClipDepth { clip_id: 4, depth: document::ClipDepth { z: 45., ordered: true } },
            EditCommand::SetClipBlend { clip_id: 4, blend: blend::Blend::Multiply },
        ] {
            let edit = display_command(&project, command);
            history.execute(&mut project, edit).unwrap();
        }
        assert!(project.tracks[2].clips.iter().all(|p| p.hidden && p.flip_horizontal && p.clipping && p.always_on_top));
        assert!(!project.tracks[0].clips[0].hidden && !project.tracks[1].clips[0].hidden);
        assert_eq!(clip_selection::portrait_run(&project, 4).unwrap().len(), 3);
        assert!(regenerate::retake_sources(&project, 1).is_ok());
        assert!(project.tracks[2].clips.iter().all(|p| p.depth.z == 45. && p.depth.ordered && p.blend == blend::Blend::Multiply));
        for _ in 0..6 { assert!(history.undo(&mut project).unwrap()); }
        assert!(project.tracks[2].clips.iter().all(|p| !p.hidden && !p.flip_horizontal && !p.clipping && !p.always_on_top
            && p.depth == Default::default() && p.blend == blend::Blend::Normal));
        let fade = NumberField::FadeIn.command(&project.tracks[2].clips[1], 0.5).unwrap();
        let edit = display_command(&project, fade);
        history.execute(&mut project, edit).unwrap();
        assert!(regenerate::retake_sources(&project, 1).is_ok());
        let rendered = portrait_timeline::resolve(&project).unwrap();
        assert!(rendered.tracks[2].clips.iter().all(|p| p.fade.in_seconds == 0.5 && p.portrait_fade_span == Some((0, 30))));
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[2].clips.iter().all(|p| p.fade.in_seconds == 0.));
        for clip in project.tracks.iter_mut().flat_map(|t| &mut t.clips) { clip.group_id = None; }
        let link = |project: &Project| clip_selection::link_dialogue(project, &project.tracks[0].clips[0]);
        let mut history = document::History::default();
        let command = link(&project).unwrap();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.tracks[2].clips.chunk_by(regenerate::matching_poses).count(), 1);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[2].clips.chunk_by(regenerate::matching_poses).count(), 3);

        project.tracks[2].clips[1].preview_locked = true;
        assert!(link(&project).is_none());

        {
            let mut project = project.clone();
            project.tracks[2].clips.truncate(1);
            project.tracks[2].clips[0].duration_frames = 30;
            assert!(clip_selection::portrait_run(&project, 3).is_none());
            for clip in project.tracks.iter_mut().flat_map(|t| &mut t.clips) { clip.group_id = Some(7); }
            assert_eq!(clip_selection::portrait_run(&project, 3).unwrap().len(), 1);
            assert_eq!(timeline_item_description(&project, &project.tracks[2].clips[0]), "立ち絵 / ずんだもん\n30 フレーム");
            project.tracks[2].clips[0].duration_frames = 15;
            assert!(clip_selection::portrait_run(&project, 3).is_none());
            project.tracks[2].clips[0].duration_frames = 30;
            project.tracks[2].clips[0].name = "独立画像".into();
            assert!(clip_selection::portrait_run(&project, 3).is_none());
        }
        project.tracks[2].clips[1].preview_locked = false;
        project.tracks[2].clips.remove(1);
        assert!(link(&project).is_none());
    }

    #[test]
    fn scene_uses_distinguish_same_clip_id_in_swapped_timelines() {
        let mut project = Project::sample();
        project.additional_scenes = vec![Project::sample(), Project::sample()];
        project.tracks[0].clips[0].scene_ref = Some(2);
        project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(2);
        project.additional_scenes[0].tracks[0].clips[0].start_frame = 49;
        project.tracks[0].clips[0].start_frame = 21;
        switch_project_scene(&mut project, 0, 1);
        let uses: Vec<_> = scene_uses(&project, 1, 2).map(|(owner, _, clip)| (owner, clip.start_frame)).collect();
        assert_eq!(uses, [(0, 21), (1, 49)]);
    }

    #[test]
    fn scene_item_label_follows_the_referenced_scene_name() {
        let mut project = Project::sample();
        add_empty_scene(&mut project);
        let root_clip = &mut project.tracks[0].clips[0];
        root_clip.scene_ref = Some(1);
        root_clip.name = "old label".into();
        let label = |p: &Project| timeline_item_label(p, &p.tracks[0].clips[0]);
        assert_eq!(label(&project), "Scene 1");
        let mut history = History::default();
        history.execute(&mut project, EditCommand::RenameScene { index: 1, title: "差し替え".into() }).unwrap();
        assert_eq!(label(&project), "差し替え");
        assert_eq!(timeline_item_description(&project, &project.tracks[0].clips[0]), "シーン / 差し替え");
        history.undo(&mut project).unwrap();
        assert_eq!(label(&project), "Scene 1");
    }

    #[test]
    fn duration_covers_source_length_across_frame_rates() {
        let mut owner = Project::sample();
        owner.frame_rate_num = 30_000;
        owner.frame_rate_den = 1_001;
        add_empty_scene(&mut owner);
        let mut child = owner.additional_scenes.remove(0);
        assert_eq!(scene_clip_duration(&child, &owner), 30);
        child.frame_rate_num = 24;
        child.frame_rate_den = 1;
        child.tracks[0].clips.push(Project::sample().tracks.remove(0).clips.remove(0));
        child.tracks[0].clips[0].start_frame = 1;
        child.tracks[0].clips[0].duration_frames = 48;
        assert_eq!(scene_clip_duration(&child, &owner), 62);
    }

    #[test]
    fn scene_cycle_check_follows_references_for_active_non_root() {
        let mut project = Project::sample();
        project.additional_scenes = vec![Project::sample(), Project::sample()];
        project.tracks[0].clips[0].scene_ref = Some(2);
        project.additional_scenes[1].tracks[0].clips[0].scene_ref = Some(1);
        assert!(switch_project_scene(&mut project, 0, 1));
        assert!(project.scene_reaches(0, 1));
        assert!(project.scene_reaches(1, 1));
        assert!(project.scene_reaches(2, 1));
        add_empty_scene(&mut project);
        assert!(!project.scene_reaches(3, 1));
    }

    #[test]
    fn changing_a_scene_reference_preserves_timing_and_can_be_undone() {
        let mut project = Project::sample();
        for _ in 0..3 { add_empty_scene(&mut project); }
        let (track_id, clip_id) = (project.tracks[0].id, project.tracks[0].clips[0].id);
        let clip = &mut project.tracks[0].clips[0];
        clip.source = None;
        clip.scene_ref = Some(1);
        let timing = (clip.start_frame, clip.duration_frames, clip.source_start_frame);
        let mut dependency = clip.clone();
        dependency.scene_ref = Some(0);
        project.additional_scenes[2].tracks[0].clips.push(dependency);
        let mut history = History::default();
        let command = |target| EditCommand::SetSceneReference { track_id, clip_id, owner: 0, target };
        assert!(history.execute(&mut project, command(0)).is_err());
        assert!(history.execute(&mut project, command(3)).is_err());
        assert_eq!(project.tracks[0].clips[0].scene_ref, Some(1));
        history.execute(&mut project, command(2)).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.scene_ref, Some(2));
        assert_eq!((clip.start_frame, clip.duration_frames, clip.source_start_frame), timing);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].scene_ref, Some(1));
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].scene_ref, Some(2));
    }
}
