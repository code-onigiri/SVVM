/// Rolling alpha coverage of the last active, non-clipped visual item. This is
/// independent of the composited video and starts fully opaque (no clipping).
pub(super) struct Mask<'a> {
    previous: Option<String>,
    width: u32,
    height: u32,
    fps: &'a str,
    duration: f64,
}

impl<'a> Mask<'a> {
    pub(super) fn new(width: u32, height: u32, fps: &'a str, duration: f64) -> Self {
        Self { previous: None, width, height, fps, duration }
    }

    /// Input `plane` covers the entire canvas at the output frame rate, with
    /// straight alpha. A movie's interval is half-open in output frames. A
    /// still plane is always active and needs no interval selection.
    pub(super) fn apply(
        &mut self,
        filters: &mut Vec<String>,
        index: usize,
        plane: String,
        clipping: bool,
        interval: Option<(u64, u64)>,
        track_for_later: bool,
    ) -> String {
        if clipping {
            let Some(previous) = self.previous.take() else { return plane };
            let coverage = if track_for_later {
                let coverage = format!("clipcoverage{index}");
                let next = format!("clipcarry{index}");
                filters.push(format!("[{previous}]split[{coverage}][{next}]"));
                self.previous = Some(next);
                coverage
            } else {
                previous
            };
            let draw = format!("clipinput{index}");
            let tap = format!("cliptap{index}");
            let alpha = format!("clipalpha{index}");
            let product = format!("clipproduct{index}");
            let masked = format!("clipmasked{index}");
            filters.push(format!("[{plane}]split[{draw}][{tap}]"));
            filters.push(format!("[{tap}]format=rgba,alphaextract[{alpha}]"));
            filters.push(format!("[{alpha}][{coverage}]blend=all_mode=multiply[{product}]"));
            filters.push(format!("[{draw}][{product}]alphamerge[{masked}]"));
            return masked;
        }
        if !track_for_later { return plane; }

        let draw = format!("clipdraw{index}");
        let tap = format!("cliptap{index}");
        let alpha = format!("clipalpha{index}");
        filters.push(format!("[{plane}]split[{draw}][{tap}]"));
        filters.push(format!("[{tap}]format=rgba,alphaextract[{alpha}]"));
        if let Some((start, end)) = interval {
            let previous = self.previous.take().unwrap_or_else(|| {
                let initial = format!("clipopaque{index}");
                filters.push(format!(
                    "color=c=white:s={}x{}:r={}:d={:.12},format=gray[{initial}]",
                    self.width, self.height, self.fps, self.duration
                ));
                initial
            });
            let (num, den) = self.fps.split_once('/').unwrap_or((self.fps, "1"));
            let frame = format!("floor(T*{num}/{den}+0.5)");
            let coverage = format!("cliprolling{index}");
            // Replace coverage in the active interval rather than painting over
            // it: transparent pixels in the newer item must erase the old mask.
            filters.push(format!(
                "[{alpha}][{previous}]blend=all_expr='if(gte({frame},{start})*lt({frame},{end}),A,B)'[{coverage}]"
            ));
            self.previous = Some(coverage);
        } else {
            if let Some(previous) = self.previous.replace(alpha) {
                filters.push(format!("[{previous}]nullsink"));
            }
        }
        draw
    }
}
