//! FFmpeg backend. Hosts supply optional external effects; project data stays in svvm_core.
#![forbid(unsafe_code)]
use svvm_core::{caption_layout, document, export_range, portrait_timeline, speed, timer};
use document::{Clip, Project};
use std::{path::{Path, PathBuf}, sync::{OnceLock, atomic::AtomicBool}};

pub mod audio;
pub mod audio_spectrum;
mod blend;
pub mod caption_tags;
pub mod clipping;
pub mod export;
pub mod hardware;
pub mod media_audio;
pub mod meter;
pub mod portrait;
mod probe;
pub use probe::{MediaInfo, import_info, probe_import_media, probe_replacement};
pub mod scene_render;
pub mod shape_raster;
pub mod standard;
pub mod svg_shape;
pub mod waveform;

pub const JAPANESE_FONT: &str = if cfg!(target_os = "macos") { "Hiragino Sans" } else { "Noto Sans CJK JP" };

mod meshes;
pub use meshes::set_mesh_renderer;

type EffectRenderer = fn(&Clip, &Project, &Path, u64, u64, bool, &AtomicBool, bool) -> Result<Option<PathBuf>, String>;
static EFFECT_RENDERER: OnceLock<EffectRenderer> = OnceLock::new();

pub fn set_effect_renderer(render: EffectRenderer) {
    EFFECT_RENDERER.set(render).expect("effect renderer already installed");
}

fn render_effect(clip: &Clip, project: &Project, assets: &Path, first: u64, frames: u64,
    preview: bool, cancel: &AtomicBool, required: bool) -> Result<Option<PathBuf>, String> {
    if !clip.plugin_effect.as_ref().is_some_and(|chain| chain.has_enabled()) { return Ok(None); }
    match EFFECT_RENDERER.get() {
        Some(render) => render(clip, project, assets, first, frames, preview, cancel, required),
        None if required => Err(format!("No effect provider for {}", clip.name)),
        None => Ok(None),
    }
}

pub fn preview_bgra(project: &Project, scene: usize, frame: u64, playing: bool) -> Result<(u32, u32, Vec<u8>), String> {
    if scene_render::flat_preview(project, scene) {
        export::preview_bgra(project, frame, playing)
    } else {
        scene_render::composite_bgra(project, scene, frame, playing)
    }
}
