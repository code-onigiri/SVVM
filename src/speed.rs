use crate::document::{Clip, InterpolationMode, Project, TransformProperty};

pub(crate) fn animated(clip: &Clip) -> bool {
    !clip.speed_keyframes.is_empty() || clip.speed_offset != 0. || clip.speed_reverse.is_some()
}

fn sample(clip: &Clip, frame: u64) -> f64 {
    f64::from(clip.value_at(TransformProperty::Speed, frame)) / 100.
}

pub(crate) fn reverse(clip: &Clip) -> bool {
    clip.speed_reverse.unwrap_or_else(|| sample(clip, clip.start_frame) < 0.)
}

fn mode(clip: &Clip, frame: u64) -> InterpolationMode {
    let keys = &clip.speed_keyframes;
    let i = keys.partition_point(|k| k.frame <= frame);
    if i == 0 || i == keys.len() { InterpolationMode::Step } else { keys[i - 1].interpolation }
}

// YMM4 integrates the sampled frame endpoints, except for instantaneous switches.
#[derive(Clone, Copy)]
struct Segment { start: f64, rate: f64, slope: f64 }

impl Segment {
    fn at(clip: &Clip, frame: u64, start: f64) -> Self {
        let rate = sample(clip, frame);
        let slope = if mode(clip, frame) == InterpolationMode::Step { 0. }
            else { sample(clip, frame.saturating_add(1)) - rate };
        Self { start, rate, slope }
    }

    fn integral(self, t: f64) -> f64 { self.start + t * (self.rate + self.slope * t * 0.5) }
}

fn integral(clip: &Clip, mut frame: u64, end: u64) -> f64 {
    let mut total = 0.;
    while frame < end {
        let keys = &clip.speed_keyframes;
        let i = keys.partition_point(|k| k.frame <= frame);
        let next = keys.get(i).map_or(end, |key| key.frame.min(end));
        if mode(clip, frame) == InterpolationMode::Step {
            total += sample(clip, frame) * (next - frame) as f64;
            frame = next;
        } else {
            while frame < next {
                total = Segment::at(clip, frame, total).integral(1.);
                frame += 1;
            }
        }
    }
    total
}

pub(crate) fn consumed(clip: &Clip, local: f64) -> f64 {
    if clip.speed_keyframes.is_empty() { return local * f64::from(clip.playback.percent) / 100.; }
    let whole = local.floor();
    let frame = clip.start_frame.saturating_add_signed(whole as i64);
    let total = if frame < clip.start_frame { -integral(clip, frame, clip.start_frame) }
        else { integral(clip, clip.start_frame, frame) };
    Segment::at(clip, frame, total).integral(local - whole)
}

pub(crate) fn rate(clip: &Clip, local: f64) -> f64 {
    let frame = clip.start_frame.saturating_add_signed(local.floor() as i64);
    let segment = Segment::at(clip, frame, 0.);
    segment.rate + segment.slope * (local - local.floor())
}

// Solve the first exit even when the rate crosses zero and both endpoints
// of the frame are inside the source. Beyond the last frame YMM holds its rate.
pub(crate) fn exhausted(clip: &Clip, length: f64) -> Option<f64> {
    let offset = clip.source_start_frame as f64 + clip.speed_offset;
    let mut pos = if reverse(clip) { length - offset } else { offset };
    if !(0.0..=length).contains(&pos) { return Some(0.); }
    let last = clip.speed_keyframes.last().map_or(0, |k| k.frame.saturating_sub(clip.start_frame))
        .min(clip.duration_frames);
    for i in 0..last {
        let segment = Segment::at(clip, clip.start_frame + i, pos);
        let extreme = -segment.rate / segment.slope;
        for t in [extreme, 1.] {
            if !(0.0..=1.).contains(&t) { continue; }
            let end = segment.integral(t);
            if !(0.0..=length).contains(&end) {
                let mut lo = 0.;
                let mut hi = t;
                for _ in 0..32 {
                    let mid = (lo + hi) * 0.5;
                    if (0.0..=length).contains(&segment.integral(mid)) { lo = mid; } else { hi = mid; }
                }
                return Some(i as f64 + hi);
            }
        }
        pos = segment.integral(1.);
    }
    let rate = sample(clip, clip.start_frame + last);
    if rate == 0. { return None; }
    Some(last as f64 + if rate > 0. { (length - pos) / rate } else { -pos / rate })
}

pub(crate) fn advance(original: &Clip, part: &mut Clip, local: f64) {
    let from_end = reverse(original);
    part.speed_reverse = Some(from_end);
    let delta = consumed(original, local);
    part.speed_offset = original.speed_offset + if from_end { -delta } else { delta };
}

fn source(clip: &Clip, consumed: f64, length: f64, from_end: bool) -> f64 {
    let offset = clip.source_start_frame as f64 + clip.speed_offset;
    let value = if from_end { length - offset } else { offset } + consumed;
    if !clip.playback.looped || length <= 0. { return value; }
    let wrapped = value.rem_euclid(length);
    if wrapped < 1e-9 || length - wrapped < 1e-9 {
        if from_end { length } else { 0. }
    } else { wrapped }
}

pub(crate) fn position(clip: &Clip, local: f64, length: f64) -> f64 {
    source(clip, consumed(clip, local), length, reverse(clip))
}

// Random access for audio samples and sequential renders. Single preview seeks use consumed().
pub(crate) struct Map {
    segments: Vec<Segment>,
    from_end: bool,
}

impl Map {
    pub(crate) fn new(clip: &Clip) -> Result<Self, String> {
        let span = clip.speed_keyframes.last().map_or(0, |k| k.frame.saturating_sub(clip.start_frame));
        let len = span.min(clip.duration_frames).checked_add(1).filter(|&len| len <= 4_000_001)
            .ok_or("可変速の計算範囲が400万フレームを超えます。")?;
        let mut segments = Vec::new();
        segments.try_reserve_exact(len as usize).map_err(|_| "再生速度マップのメモリを確保できません。")?;
        let mut start = 0.;
        for local in 0..len {
            let segment = Segment::at(clip, clip.start_frame.saturating_add(local), start);
            segments.push(segment);
            start = segment.integral(1.);
        }
        Ok(Self { segments, from_end: reverse(clip) })
    }

    fn segment(&self, local: f64) -> (Segment, f64) {
        let index = (local as usize).min(self.segments.len() - 1);
        (self.segments[index], local - index as f64)
    }

    pub(crate) fn consumed(&self, local: f64) -> f64 {
        let (segment, t) = self.segment(local);
        segment.integral(t)
    }

    pub(crate) fn rate(&self, local: f64) -> f64 {
        let (segment, t) = self.segment(local);
        segment.rate + t * segment.slope
    }

    pub(crate) fn position(&self, clip: &Clip, local: f64, length: f64) -> f64 {
        source(clip, self.consumed(local), length, self.from_end)
    }
}

pub(crate) fn scene_frame(clip: &Clip, local: u64, from: &Project, to: &Project) -> u64 {
    if !animated(clip) {
        return crate::scene_render::reference_frame(local, clip.source_start_frame, from, to, clip.playback);
    }
    let length = crate::export_range::scene_frames(to);
    let ratio = f64::from(from.frame_rate_den) * f64::from(to.frame_rate_num)
        / (f64::from(from.frame_rate_num) * f64::from(to.frame_rate_den));
    let pos = position(clip, local as f64, length as f64 / ratio) * ratio;
    if clip.playback.looped && length > 0 {
        sampled_frame(pos, false) % length
    } else { sampled_frame(pos, reverse(clip)) }
}

pub(crate) fn sampled_frame(pos: f64, from_end: bool) -> u64 {
    let frame = if from_end { (pos - 1e-9).ceil() - 1. } else { (pos + 1e-9).floor() };
    if frame < 0. { u64::MAX } else { frame as u64 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, ClipKind, Keyframe};

    #[test]
    fn integrates_signed_ramps_step_freeze_and_fractional_split() {
        let mut c = clip(1, "speed", 10, 8, ClipKind::Video);
        c.speed_keyframes = vec![
            Keyframe { frame: 10, value: 100., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 14, value: -100., interpolation: InterpolationMode::Step },
            Keyframe { frame: 16, value: 0., interpolation: InterpolationMode::Linear },
        ];
        let map = Map::new(&c).unwrap();
        for (local, distance) in [(0.5, 0.4375), (1., 0.75), (2., 1.), (4., 0.), (5.5, -1.5), (8., -2.)] {
            assert_eq!(map.consumed(local), distance);
            assert_eq!(consumed(&c, local), distance);
        }
        assert_eq!(map.rate(1.5), 0.25);
        assert_eq!(map.rate(5.5), -1.);
        c.playback.looped = true;
        assert_eq!(map.position(&c, 5., 10.), 9.);
        let mut part = c.clone();
        part.start_frame += 3;
        advance(&c, &mut part, 3.);
        for i in 0..5 { assert_eq!(position(&part, i as f64, 10.), position(&c, (i + 3) as f64, 10.)); }
        c.speed_keyframes[0].value = -100.;
        assert_eq!(position(&c, 0., 10.), 10.);
        assert_eq!(position(&c, 2., 10.), 8.);
    }
}
