use svvm_renderer::{
    audio, caption_tags, export, hardware, media_audio, portrait, probe_import_media,
    scene_render, shape_raster, svg_shape, waveform, JAPANESE_FONT,
};
use svvm_core::{
    blend, caption_layout, document, export_range, item_arrange, item_duplicate, item_markers,
    item_placement, playback_clock, ripple, speed, timeline_grid, timeline_snap, timer,
    ymmp_animation, ymmp_time,
};
use document::{empty_timeline, project_for_save, restore_active_scene, switch_project_scene};
use crate::voice::TuningFields as _;
use gpui::{
    App, Application, Context, ElementId, FocusHandle, MouseButton, PathPromptOptions, Render,
    SharedString, Timer, Window, WindowDecorations, WindowOptions, div, img,
    prelude::*, px, rgb, rgba, size,
};

include!("../plugins/native/mod.rs");
mod icons;
use icons::Icon;
mod clipboard;
mod meter_ui;
mod cli;
mod recovery;
mod setup;
mod file_menu;
mod native_menu;
mod preview_queue;
use preview_queue::{queue_preview, schedule_preview};
mod playback_editor;
mod wheel;
mod thumbnail;
mod scene_anchor;
mod scene_preview;
mod preset_pack;
mod clip_selection;
mod item_menu;
mod timeline_menu;
use timeline_menu::{gap_menu_entries, global_track_entries, space_menu_entry, timeline_menu, track_menu, track_menu_entries};
mod plugins;
mod plugin_editor;
mod packages;
use plugins::launch_plugin;
use plugins::live::{clear_plugin_preview, preview_plugin_effect};
use script_list::cloud_sync;
mod track_editor;
mod field_editor;
mod item_color_editor;
mod preview_position;
mod preview_menu;
mod property_menu;
mod popup;
mod workspace;
use dock::{EditorPane, focus_dialogue};
mod layout;
mod export_range_editor;
mod space_editor;
mod project_open;
mod text_file;
use media_import::{import_paths, media_direction_toggle, open_media_import};
use std::borrow::Cow;
use std::collections::BTreeSet;
use document::{LayerItem, TransitionSide, TransitionStyle};
use document::{Clip, ClipEffect, ClipKind, EditCommand, History, Project, Track, TransformProperty};
use svvm_core::animation::InterpolationMode;
use dynamic_aero2_for_gpui::{Palette, ThemeKind, controls, text_input::{self, TextInput, TextInputEvent}};
use gpui::Focusable;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::path::Path;
use std::rc::Rc;
use workspace::WaveformVisibility;

fn preview_bgra(
    project: &Arc<Project>,
    scene: usize,
    frame: u64,
    playing: bool,
    backend: svvm_core::render::Backend,
) -> Result<svvm_core::render::Bgra, String> {
    if backend == svvm_core::render::Backend::Auto
        && let Some(image) = plugins::preview::render(project, scene, frame, playing)
    {
        return Ok(image);
    }
    svvm_core::render::preview(
        project, scene, frame, playing, backend.providers(&NATIVE_PREVIEWS), svvm_renderer::preview_bgra,
    )
}

fn main() {
    svvm_renderer::set_effect_renderer(plugins::render_effect);
    caption_tags::replacement::set_rule_loader(|| workspace::Workspace::load().asterisk_word_sets);
    packages::Packages::load().apply_preview_providers();
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let worker = match arguments.as_slice() {
        [flag, id] if flag == "--native-worker" => Some((id, None)),
        [flag, id, digest] if flag == "--preview-worker" => Some((id, Some(digest.to_string_lossy()))),
        _ => None,
    };
    if let Some((id, digest)) = worker {
        if let Err(error) = plugins::worker::serve(&id.to_string_lossy(), digest.as_deref()) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let live = arguments.first().is_some_and(|flag| flag == "--mcp-gui");
    let startup_path = match arguments.as_slice() {
        [_, root, rest @ ..] if live && rest.len() <= 1 => {
            match cli::mcp::startup(Path::new(root), rest.first().map(Path::new)) {
                Ok(path) => path,
                Err(error) => { eprintln!("{error}"); std::process::exit(1); }
            }
        }
        [path] if document::is_ymmp(Path::new(path)) ||
            Path::new(path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json")) => {
            Some(std::path::PathBuf::from(path))
        }
        [] => None,
        _ => {
            let result = cli::run(&arguments);
            plugins::worker::unload_all();
            if let Err(error) = result {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return;
        }
    };
    NATIVE_EDITOR(startup_path, live);
    plugins::worker::unload_all();
}
