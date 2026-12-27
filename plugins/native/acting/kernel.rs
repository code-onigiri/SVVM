// Frame and template remain borrowed from the host for this call only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svvm_kernel_v1(
    pixels: *const u8, width: usize, height: usize, patch: *const u8,
    x: usize, y: usize, w: usize, h: usize, radius: usize,
) -> usize {
    let frame = unsafe { std::slice::from_raw_parts(pixels, width * height) };
    let template = unsafe { std::slice::from_raw_parts(patch, w * h) };
    match_template(frame, (width, height), template, Region { x, y, width: w, height: h }, radius)
        .map_or(usize::MAX, |(x, y)| y * width + x)
}

struct Region { x: usize, y: usize, width: usize, height: usize }

fn match_template(
    frame: &[u8],
    size: (usize, usize),
    template: &[u8],
    region: Region,
    radius: usize,
) -> Option<(usize, usize)> {
    let (w, h) = size;
    if w == 0
        || h == 0
        || region.width < 2
        || region.height < 2
        || region.x + region.width > w
        || region.y + region.height > h
        || template.len() != region.width * region.height
    {
        return None;
    }
    let (mut best, mut score) = ((region.x, region.y), f64::NEG_INFINITY);
    let x0 = region.x.saturating_sub(radius);
    let y0 = region.y.saturating_sub(radius);
    let x1 = region.x.saturating_add(radius).min(w - region.width);
    let y1 = region.y.saturating_add(radius).min(h - region.height);
    let tm = template.iter().map(|&v| f64::from(v)).sum::<f64>() / template.len() as f64;
    let tv = template
        .iter()
        .map(|&v| (f64::from(v) - tm).powi(2))
        .sum::<f64>();
    if tv <= 1e-8 {
        return None;
    }
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (mut sum, mut fv, mut dot) = (0., 0., 0.);
            for ty in 0..region.height {
                for tx in 0..region.width {
                    let a = f64::from(frame[(y + ty) * w + x + tx]);
                    let b = f64::from(template[ty * region.width + tx]);
                    sum += a;
                    fv += a * a;
                    dot += a * b;
                }
            }
            let n = template.len() as f64;
            let variance = fv - sum * sum / n;
            if variance > 1e-8 {
                let corr = (dot - sum * tm) / (variance * tv).sqrt();
                if corr > score {
                    score = corr;
                    best = (x, y);
                }
            }
        }
    }
    (score > 0.25).then_some(best)
}
