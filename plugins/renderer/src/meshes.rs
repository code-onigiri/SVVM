use crate::{Clip, Project};
use std::{ops::Range, sync::OnceLock};

type Render = fn(
    &Project,
    &[&Clip],
    u64,
    [u32; 2],
    fn(&Clip, u64, &Project) -> f32,
) -> Result<Vec<u8>, String>;
static PROVIDER: OnceLock<(fn(&Clip) -> bool, Render)> = OnceLock::new();

pub fn set_mesh_renderer(accept: fn(&Clip) -> bool, render: Render) {
    PROVIDER.get_or_init(|| (accept, render));
}

pub(super) fn matches(clip: &Clip) -> bool {
    PROVIDER.get().is_some_and(|(accept, _)| accept(clip))
}

// Scene controls (including environment maps) are sampled from the project by
// the provider. They are not visible media and must not split a depth group.
pub(super) fn control(clip: &Clip) -> bool {
    clip.ymmp_opaque.as_ref().is_some_and(|m| m.shape.is_some()) && !matches(clip)
}

pub(super) fn postprocess(clip: &Clip) -> bool {
    !clip.effects.is_empty()
        || clip
            .plugin_effect
            .as_ref()
            .is_some_and(|fx| fx.has_enabled())
        || clip.clipping
        || clip.matte.is_some()
        || !clip.blend.is_normal()
}

fn plane(clip: &Clip) -> bool {
    clip.depth_test
        && !postprocess(clip)
        && clip.source.is_some()
        && matches!(
            clip.kind,
            crate::document::ClipKind::Video | crate::document::ClipKind::Image
        )
        && clip.shape.is_none()
        && clip.ymmp_opaque.as_ref().is_none_or(|m| m.shape.is_none())
        && clip.transition.is_none()
        && clip.layer_item.is_none()
}

// A caption, regular layer or topmost boundary splits the depth domain.
pub(super) fn groups(active: &[&Clip]) -> Vec<Range<usize>> {
    if !active.iter().any(|clip| matches(clip)) {
        return vec![];
    }
    let mut groups: Vec<Range<usize>> = Vec::new();
    for (i, clip) in active.iter().enumerate() {
        if !matches(clip) && !plane(clip) {
            continue;
        }
        if let Some(last) = groups.last_mut()
            && last.end == i
            && active[last.start].always_on_top == clip.always_on_top
            && !postprocess(clip)
            && !postprocess(active[last.start])
        {
            last.end += 1;
        } else {
            groups.push(i..i + 1);
        }
    }
    groups.retain(|range| active[range.clone()].iter().any(|clip| matches(clip)));
    groups
}

pub(super) fn render(
    project: &Project,
    clips: &[&Clip],
    frame: u64,
    size: [u32; 2],
) -> Result<Vec<u8>, String> {
    let (_, render) = PROVIDER.get().ok_or("No mesh provider")?;
    render(
        project,
        clips,
        frame,
        size,
        crate::export::visual_fade_value,
    )
}

pub(super) fn flatten_bgra(pixels: &mut [u8], background: u32) {
    let [a, r, g, b] = background.to_be_bytes();
    let bg = [b, g, r].map(|c| u16::from(c) * u16::from(a) / 255);
    let solid = [bg[0] as u8, bg[1] as u8, bg[2] as u8, 255];
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        if alpha == 0 {
            pixel.copy_from_slice(&solid);
            continue;
        }
        pixel.swap(0, 2);
        if alpha == 255 {
            continue;
        }
        for i in 0..3 {
            pixel[i] = ((u16::from(pixel[i]) * alpha + bg[i] * (255 - alpha) + 127) / 255) as u8;
        }
        pixel[3] = 255;
    }
}
