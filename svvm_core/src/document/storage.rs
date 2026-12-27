use super::{Clip, ClipEffect, Project, is_ymmp};
use std::{
    fs,
    io::{self, BufWriter, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) static SAVE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

impl Project {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|error| format!("Could not read project: {error}"))?;
        let mut project: Self = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid project file: {error}"))?;
        for scene in std::iter::once(&mut project.tracks).chain(project.additional_scenes.iter_mut().map(|s| &mut s.tracks)) {
            for effect in scene.iter_mut().flat_map(|t| &mut t.clips).flat_map(Clip::all_effects_mut) {
                let ClipEffect::Animated { effect, channels } = effect.configured_mut() else { continue };
                match effect.as_ref() {
                    ClipEffect::Outline { .. } if channels.len() == 2 => channels.resize_with(4, Vec::new),
                    ClipEffect::Standard(data) if !data.entry.audio() && crate::standard::noise::legacy(data.entry.spec.id, channels.len()) =>
                        channels.resize_with(data.values.len(), Vec::new),
                    _ => {}
                }
            }
        }
        project.validate()?;
        for scene in std::iter::once((&mut project.tracks, project.frame_rate_num, project.frame_rate_den))
            .chain(project.additional_scenes.iter_mut().map(|s| (&mut s.tracks, s.frame_rate_num, s.frame_rate_den)))
        {
            let fps = (scene.1 as f64 / scene.2 as f64).round() as u32;
            for clip in scene.0.iter_mut().flat_map(|track| &mut track.clips) {
                let (start, duration) = (clip.start_frame, clip.duration_frames);
                for effect in clip.all_effects_mut() {
                    crate::standard::upgrade_mesh(effect, start, duration, fps)?;
                }
            }
        }
        Ok(project)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if is_ymmp(path) {
            return Err("SVVMプロジェクトは .json で保存してください。YMM4互換コピーは別のメニューから保存できます。".into());
        }
        self.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create project directory: {error}"))?;
        }
        let (temporary, file) = loop {
            let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let temporary =
                path.with_file_name(format!(".svvm-save-{}-{sequence}.tmp", std::process::id()));
            if temporary == path {
                continue;
            }
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(file) => break (temporary, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("Could not create temporary project file: {error}")),
            }
        };
        let result = (|| {
            let mut writer = BufWriter::new(file);
            serde_json::to_writer_pretty(&mut writer, self)
                .map_err(|error| format!("Could not write project: {error}"))?;
            writer
                .flush()
                .map_err(|error| format!("Could not flush project: {error}"))?;
            drop(writer);
            fs::rename(&temporary, path)
                .map_err(|error| format!("Could not finish saving project: {error}"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}
