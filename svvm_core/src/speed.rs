use crate::animation::{InterpolationMode, Keyframe, sample_keys};

pub const PERCENT_RANGE: std::ops::RangeInclusive<f32> = -100_000.0..=100_000.0;

/// Speed keys use absolute timeline frames. Queries use frames relative to `start_frame`.
pub struct Curve<'a> {
    pub keys: &'a [Keyframe],
    pub start_frame: u64,
    pub duration_frames: u64,
    pub percent: f32,
    pub looped: bool,
    pub source_start_frame: u64,
    pub offset: f64,
    pub from_end: Option<bool>,
}

// YMM4 integrates the sampled frame endpoints, except for instantaneous switches.
#[derive(Clone, Copy)]
struct Segment { start: f64, rate: f64, slope: f64 }

impl Segment {
    fn integral(self, t: f64) -> f64 { self.start + t * (self.rate + self.slope * t * 0.5) }

    fn rate(self, t: f64) -> f64 { self.rate + self.slope * t }
}

impl Curve<'_> {
    pub fn animated(&self) -> bool {
        !self.keys.is_empty() || self.offset != 0. || self.from_end.is_some()
    }

    fn sample(&self, frame: u64) -> f64 {
        let percent = if self.keys.is_empty() { self.percent } else {
            let (min, max) = PERCENT_RANGE.into_inner();
            sample_keys(self.keys, frame).clamp(min, max)
        };
        f64::from(percent) / 100.
    }

    pub fn reverse(&self) -> bool {
        self.from_end.unwrap_or_else(|| self.sample(self.start_frame) < 0.)
    }

    fn step(&self, i: usize) -> bool {
        i == 0 || i == self.keys.len() || self.keys[i - 1].interpolation == InterpolationMode::Step
    }

    fn segment(&self, frame: u64, start: f64) -> Segment {
        let rate = self.sample(frame);
        let i = self.keys.partition_point(|k| k.frame <= frame);
        let slope = if self.step(i) { 0. } else { self.sample(frame.saturating_add(1)) - rate };
        Segment { start, rate, slope }
    }

    fn integral(&self, mut frame: u64, end: u64) -> f64 {
        let mut total = 0.;
        while frame < end {
            let i = self.keys.partition_point(|k| k.frame <= frame);
            let next = self.keys.get(i).map_or(end, |key| key.frame.min(end));
            if self.step(i) {
                total += self.sample(frame) * (next - frame) as f64;
                frame = next;
            } else {
                while frame < next {
                    total = self.segment(frame, total).integral(1.);
                    frame += 1;
                }
            }
        }
        total
    }

    pub fn consumed(&self, local: f64) -> f64 {
        if self.keys.is_empty() { return local * f64::from(self.percent) / 100.; }
        let whole = local.floor();
        let frame = self.start_frame.saturating_add_signed(whole as i64);
        let total = if frame < self.start_frame { -self.integral(frame, self.start_frame) }
            else { self.integral(self.start_frame, frame) };
        self.segment(frame, total).integral(local - whole)
    }

    pub fn rate(&self, local: f64) -> f64 {
        let whole = local.floor();
        let frame = self.start_frame.saturating_add_signed(whole as i64);
        self.segment(frame, 0.).rate(local - whole)
    }

    fn span(&self) -> u64 {
        self.keys.last().map_or(0, |k| k.frame.saturating_sub(self.start_frame)).min(self.duration_frames)
    }

    fn origin(&self, length: f64, from_end: bool) -> f64 {
        let offset = self.source_start_frame as f64 + self.offset;
        if from_end { length - offset } else { offset }
    }

    // Solve the first exit even when the rate crosses zero and both endpoints
    // of the frame are inside the source. Beyond the last frame YMM holds its rate.
    pub fn exhausted(&self, length: f64) -> Option<f64> {
        let mut pos = self.origin(length, self.reverse());
        if !(0.0..=length).contains(&pos) { return Some(0.); }
        let last = self.span();
        for i in 0..last {
            let segment = self.segment(self.start_frame + i, pos);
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
        let rate = self.sample(self.start_frame + last);
        if rate == 0. { return None; }
        Some(last as f64 + if rate > 0. { (length - pos) / rate } else { -pos / rate })
    }

    /// Source orientation and offset to retain when trimming the start.
    pub fn advance(&self, local: f64) -> (bool, f64) {
        let from_end = self.reverse();
        let delta = self.consumed(local);
        (from_end, self.offset + if from_end { -delta } else { delta })
    }

    fn source(&self, consumed: f64, length: f64, from_end: bool) -> f64 {
        let value = self.origin(length, from_end) + consumed;
        if !self.looped || length <= 0. { return value; }
        let wrapped = value.rem_euclid(length);
        if wrapped < 1e-9 || length - wrapped < 1e-9 {
            if from_end { length } else { 0. }
        } else { wrapped }
    }

    pub fn position(&self, local: f64, length: f64) -> f64 {
        self.source(self.consumed(local), length, self.reverse())
    }
}

/// Random access for audio samples and sequential renders. Single preview seeks use Curve::consumed.
pub struct CurveMap {
    segments: Vec<Segment>,
    from_end: bool,
}

impl CurveMap {
    pub fn new(curve: &Curve<'_>) -> Result<Self, String> {
        let len = curve.span().checked_add(1).filter(|&len| len <= 4_000_001)
            .ok_or("可変速の計算範囲が400万フレームを超えます。")?;
        let mut segments = Vec::new();
        segments.try_reserve_exact(len as usize).map_err(|_| "再生速度マップのメモリを確保できません。")?;
        let mut start = 0.;
        for local in 0..len {
            let segment = curve.segment(curve.start_frame.saturating_add(local), start);
            segments.push(segment);
            start = segment.integral(1.);
        }
        Ok(Self { segments, from_end: curve.reverse() })
    }

    fn segment(&self, local: f64) -> (Segment, f64) {
        let index = (local as usize).min(self.segments.len() - 1);
        (self.segments[index], local - index as f64)
    }

    pub fn consumed(&self, local: f64) -> f64 {
        let (segment, t) = self.segment(local);
        segment.integral(t)
    }

    pub fn rate(&self, local: f64) -> f64 {
        let (segment, t) = self.segment(local);
        segment.rate(t)
    }

    pub fn position(&self, curve: &Curve<'_>, local: f64, length: f64) -> f64 {
        curve.source(self.consumed(local), length, self.from_end)
    }
}

pub fn sampled_frame(pos: f64, from_end: bool) -> u64 {
    let frame = if from_end { (pos - 1e-9).ceil() - 1. } else { (pos + 1e-9).floor() };
    if frame < 0. { u64::MAX } else { frame as u64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(keys: &[Keyframe]) -> Curve<'_> {
        Curve {
            keys, start_frame: 10, duration_frames: 8, percent: 100., looped: false,
            source_start_frame: 0, offset: 0., from_end: None,
        }
    }

    #[test]
    fn signed_ramp_steps_to_freeze() {
        let c = curve(&[
            Keyframe { frame: 10, value: 100., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 14, value: -100., interpolation: InterpolationMode::Step },
            Keyframe { frame: 16, value: 0., interpolation: InterpolationMode::Linear },
        ]);
        let map = CurveMap::new(&c).unwrap();
        for (local, distance) in [(0.5, 0.4375), (1., 0.75), (2., 1.), (4., 0.), (5.5, -1.5), (8., -2.)] {
            assert_eq!(map.consumed(local), distance);
            assert_eq!(c.consumed(local), distance);
        }
        for (local, rate) in [(1.5, 0.25), (5.5, -1.), (7., 0.)] {
            assert_eq!(map.rate(local), rate);
            assert_eq!(c.rate(local), rate);
        }
        assert_eq!(Curve { source_start_frame: 2, ..c }.exhausted(10.), None);
    }

    #[test]
    fn reverse_loop_samples_last_frame_at_boundary() {
        let c = Curve { percent: -50., looped: true, ..curve(&[]) };
        let map = CurveMap::new(&c).unwrap();
        assert_eq!(c.advance(3.), (true, 1.5));
        assert_eq!(c.position(1., 10.), 9.5);
        assert_eq!(map.position(&c, 20., 10.), 10.);
        assert_eq!(sampled_frame(c.position(20., 10.), c.reverse()), 9);
        assert_eq!(sampled_frame(0., true), u64::MAX);
    }

    #[test]
    fn clamped_ramp_exits_and_returns_within_a_frame() {
        let c = curve(&[
            Keyframe { frame: 10, value: 110_000., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 11, value: -110_000., interpolation: InterpolationMode::Linear },
        ]);
        assert_eq!(c.consumed(1.), 0.);
        assert!((c.exhausted(187.5).unwrap() - 0.25).abs() < 1e-9);
    }
}

use crate::document::{Clip, Project};

fn curve(clip: &Clip) -> Curve<'_> {
    Curve {
        keys: &clip.speed_keyframes,
        start_frame: clip.start_frame,
        duration_frames: clip.duration_frames,
        percent: clip.playback.percent,
        looped: clip.playback.looped,
        source_start_frame: clip.source_start_frame,
        offset: clip.speed_offset,
        from_end: clip.speed_reverse,
    }
}

pub fn animated(clip: &Clip) -> bool { curve(clip).animated() }

pub fn reverse(clip: &Clip) -> bool { curve(clip).reverse() }

pub fn rate(clip: &Clip, local: f64) -> f64 { curve(clip).rate(local) }

pub fn exhausted(clip: &Clip, length: f64) -> Option<f64> { curve(clip).exhausted(length) }

pub fn advance(original: &Clip, part: &mut Clip, local: f64) {
    let (from_end, offset) = curve(original).advance(local);
    part.speed_reverse = Some(from_end);
    part.speed_offset = offset;
}

pub fn position(clip: &Clip, local: f64, length: f64) -> f64 {
    curve(clip).position(local, length)
}

pub struct Map(CurveMap);

impl Map {
    pub fn new(clip: &Clip) -> Result<Self, String> {
        CurveMap::new(&curve(clip)).map(Self)
    }

    pub fn consumed(&self, local: f64) -> f64 { self.0.consumed(local) }

    pub fn rate(&self, local: f64) -> f64 { self.0.rate(local) }

    pub fn position(&self, clip: &Clip, local: f64, length: f64) -> f64 {
        self.0.position(&curve(clip), local, length)
    }
}

pub fn scene_frame(clip: &Clip, local: u64, from: &Project, to: &Project) -> u64 {
    if !animated(clip) {
        return crate::scene::reference_frame(local, clip.source_start_frame, from, to, clip.playback);
    }
    let length = crate::export_range::scene_frames(to);
    let ratio = f64::from(from.frame_rate_den) * f64::from(to.frame_rate_num)
        / (f64::from(from.frame_rate_num) * f64::from(to.frame_rate_den));
    let pos = position(clip, local as f64, length as f64 / ratio) * ratio;
    if clip.playback.looped && length > 0 {
        sampled_frame(pos, false) % length
    } else { sampled_frame(pos, reverse(clip)) }
}

#[cfg(test)]
mod clip_tests {
    use super::*;
    use crate::document::{clip, ClipKind};
    use crate::animation::{InterpolationMode, Keyframe};

    #[test]
    fn integrates_signed_ramps_step_freeze_and_fractional_split() {
        let mut c = clip(1, "speed", 10, 8, ClipKind::Video);
        c.speed_keyframes = vec![
            Keyframe { frame: 10, value: 100., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 14, value: -100., interpolation: InterpolationMode::Step },
            Keyframe { frame: 16, value: 0., interpolation: InterpolationMode::Linear },
        ];
        let map = Map::new(&c).unwrap();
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
