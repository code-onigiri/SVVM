//! A fast path declines unsupported scenes. Only then is the fallback evaluated.
use crate::document::Project;
use std::sync::atomic::{AtomicBool, Ordering};

pub type Bgra = (u32, u32, Vec<u8>);
pub type Preview = fn(&Project, usize, u64, bool) -> Option<Bgra>;

/// A per-view routing choice, independent of provider availability.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    #[default]
    Auto,
    Fallback,
}

impl Backend {
    pub fn providers(self, registered: &[Provider]) -> &[Provider] {
        match self {
            Self::Auto => registered,
            Self::Fallback => &[],
        }
    }
}

pub struct Provider {
    pub id: &'static str,
    render: Preview,
    enabled: AtomicBool,
}

impl Provider {
    pub const fn new(id: &'static str, render: Preview) -> Self {
        Self { id, render, enabled: AtomicBool::new(true) }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }
}

pub fn preview(
    project: &Project, scene: usize, frame: u64, playing: bool, providers: &[Provider],
    fallback: impl FnOnce(&Project, usize, u64, bool) -> Result<Bgra, String>,
) -> Result<Bgra, String> {
    let raw = providers.iter().filter(|p| p.enabled.load(Ordering::Relaxed))
        .find_map(|p| (p.render)(project, scene, frame, playing));
    let (w, h, data) = match raw {
        Some(pixels) => pixels,
        None => fallback(project, scene, frame, playing)?,
    };
    if w == 0 || h == 0 || (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)) != Some(data.len()) {
        return Err("Incomplete preview frame".into());
    }
    Ok((w, h, data))
}

#[test]
fn preview_validates_fallback_frames_and_preserves_backend_errors() {
    let project = Project::sample();
    let malformed = preview(&project, 0, 0, false, &[], |_, _, _, _| Ok((1, 1, vec![0; 5])));
    assert_eq!(malformed.unwrap_err(), "Incomplete preview frame");
    let failed = preview(&project, 0, 0, false, &[], |_, _, _, _| Err("decode failed".into()));
    assert_eq!(failed.unwrap_err(), "decode failed");
}

#[test]
fn ordered_preview_skips_disabled_and_rejects_incomplete_frames() {
    let project = Project::sample();
    let providers = [Provider::new("skip", |_, _, _, _| None), Provider::new("fast", |_, _, f, _| Some((1, 1, vec![1; f as usize])))];
    assert_eq!(preview(&project, 0, 4, false, &providers, |_, _, _, _| unreachable!()).unwrap().2, [1; 4]);
    assert!(preview(&project, 0, 3, false, &providers, |_, _, _, _| unreachable!()).is_err());
    for (backend, expected) in [(Backend::Fallback, 2), (Backend::Auto, 1)] {
        let pixels = preview(&project, 0, 4, false, backend.providers(&providers),
            |_, _, _, _| Ok((1, 1, vec![2; 4]))).unwrap();
        assert_eq!(pixels.2, [expected; 4]);
    }
    providers[1].set_enabled(false);
    assert_eq!(preview(&project, 0, 3, false, &providers, |_, _, _, _| Ok((1, 1, vec![2; 4]))).unwrap().2, [2; 4]);
}
