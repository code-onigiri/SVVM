use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use crate::{document::Project, ymmp_time};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Grid {
    pub enabled: bool,
    start: i32,
    group: u32,
    interval: Interval,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Interval { Bpm(f64), Frames(u32), Ticks(u64) }

impl Grid {
    pub fn validate(self) -> Result<(), String> {
        let valid = match self.interval {
            Interval::Bpm(n) => n.is_finite() && n > 0. && (60. / n).is_finite(),
            Interval::Frames(n) => (1..=i32::MAX as u32).contains(&n),
            Interval::Ticks(n) => (1..=i64::MAX as u64).contains(&n),
        };
        if !valid || !(1..=i32::MAX as u32).contains(&self.group) {
            return Err("縦ガイドの間隔とグループ数は正の値で指定してください。".into());
        }
        Ok(())
    }

    pub fn decode(value: &Value) -> Result<Self, String> {
        let line = &value["Line"];
        if !value.is_object() || !(line.is_null() || line.is_object()) { return Err("invalid VerticalLine".into()); }
        let field = |key: &str, default| value.get(key).map_or(Some(default), Value::as_i64)
            .ok_or_else(|| format!("VerticalLine: invalid {key}"));
        let start = i32::try_from(field("StartFrame", 0)?).map_err(|_| "invalid StartFrame")?;
        let group = u32::try_from(field("Group", 4)?).map_err(|_| "invalid Group")?;
        let enabled = value.get("IsEnabled").map_or(Some(false), Value::as_bool).ok_or("invalid IsEnabled")?;
        let kind = match value.get("LineType") {
            None if line.get("Frame").is_some() => 1,
            None if line.get("Span").is_some() => 2,
            None => 0,
            Some(v) if v == 0 || v == "BPM" => 0,
            Some(v) if v == 1 || v == "Frame" => 1,
            Some(v) if v == 2 || v == "Time" => 2,
            _ => return Err("unsupported VerticalLine.LineType".into()),
        };
        if ["BPM", "Frame", "Span"].iter().enumerate().any(|(i, key)| i != kind && line.get(*key).is_some()) {
            return Err("VerticalLine.LineType conflicts with Line".into());
        }
        let interval = match kind {
            1 => Self::frames(line)?,
            2 => Self::time(line)?,
            _ => Interval::Bpm(line.get("BPM").map_or(Some(100.), Value::as_f64).ok_or("invalid BPM")?),
        };
        let grid = Self { enabled, start, group, interval };
        grid.validate()?;
        Ok(grid)
    }

    fn frames(line: &Value) -> Result<Interval, String> {
        let n = line.get("Frame").map_or(Some(30), Value::as_u64).ok_or("invalid Frame")?;
        Ok(Interval::Frames(n.try_into().map_err(|_| "invalid Frame")?))
    }

    fn time(line: &Value) -> Result<Interval, String> {
        let span = line.get("Span").map_or(Some("00:00:00.5"), Value::as_str);
        Ok(Interval::Ticks(span.and_then(ymmp_time::parse_ticks).ok_or("invalid Span")?))
    }

    pub fn encode(self) -> Value {
        let (kind, name, mut line) = match self.interval {
            Interval::Bpm(n) => (0, "BPM", json!({"BPM":n})),
            Interval::Frames(n) => (1, "Frame", json!({"Frame":n})),
            Interval::Ticks(n) => (2, "Time", json!({"Span":ymmp_time::format_ticks(n)})),
        };
        line["$type"] = json!(format!("YukkuriMovieMaker.Project.Vertical{name}Line, YukkuriMovieMaker.Plugin"));
        json!({"IsEnabled":self.enabled,"StartFrame":self.start,"Group":self.group,"LineType":kind,"Line":line})
    }

    pub fn settings(self) -> String {
        let interval = match self.interval {
            Interval::Bpm(n) => format!("{n}bpm"),
            Interval::Frames(n) => format!("{n}f"),
            Interval::Ticks(n) => ymmp_time::format_ticks(n),
        };
        format!("{interval} {} {}", self.start, self.group)
    }

    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        let mut parts = text.split_whitespace();
        let Some(unit) = parts.next() else { return Ok(None) };
        let start = parts.next().unwrap_or("0").parse().map_err(|_| "開始フレームは整数で指定してください。")?;
        let group = parts.next().unwrap_or("4").parse().map_err(|_| "グループ数は整数で指定してください。")?;
        if parts.next().is_some() { return Err("間隔・開始フレーム・グループ数の順で指定してください。".into()); }
        let unit = unit.to_ascii_lowercase();
        let interval = if let Some(n) = unit.strip_suffix("bpm") { Interval::Bpm(n.parse().map_err(|_| "BPM が不正です。")?) }
            else if let Some(n) = unit.strip_suffix('f') { Interval::Frames(n.parse().map_err(|_| "フレーム数は整数で指定してください。")?) }
            else { Interval::Ticks(ymmp_time::parse_ticks(&unit).ok_or("例：120bpm、15f、00:00:00.5")?) };
        let grid = Self { enabled: true, start, group, interval };
        grid.validate()?;
        Ok(Some(grid))
    }

    pub fn spacing(self, project: &Project) -> Spacing {
        let fps = f64::from(project.frame_rate_num) / f64::from(project.frame_rate_den);
        let step = match self.interval {
            Interval::Bpm(n) => fps * 60. / n,
            Interval::Frames(n) => f64::from(n),
            Interval::Ticks(n) => fps * n as f64 / 10_000_000.,
        };
        Spacing { start: f64::from(self.start), step, group: f64::from(self.group) }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Spacing { start: f64, step: f64, group: f64 }

impl Spacing {
    fn frame(self, index: f64) -> f64 {
        if index == 0. { self.start } else { self.start + (index * self.step).round() }
    }

    fn stride(self, zoom: f32) -> f64 {
        // Snap only to displayed subdivisions, without enumerating the whole scene.
        if self.step * f64::from(zoom) < 4. {
            (4. / (self.step * f64::from(zoom) * self.group)).ceil().max(1.) * self.group
        } else { 1. }
    }

    pub fn neighbors(self, frame: u64, zoom: f32) -> impl Iterator<Item = u64> {
        let stride = self.stride(zoom);
        let i = ((frame as f64 - self.start) / self.step / stride).floor();
        [self.frame(i * stride), self.frame((i + 1.) * stride)].into_iter()
            .filter(|v| *v >= 0. && v.is_finite()).map(|v| v as u64)
    }

    pub fn marks(self, origin: u64, zoom: f32, width: f32) -> Vec<(f32, bool)> {
        let stride = self.stride(zoom);
        let first = ((origin as f64 - self.start) / self.step / stride).floor();
        (0..=(width / 4.) as usize + 2).map(|n| (first + n as f64) * stride)
            .map(|i| (((self.frame(i) - origin as f64) * f64::from(zoom)) as f32, i % self.group == 0.))
            .take_while(|(x, _)| *x <= width).filter(|(x, _)| *x >= 0.).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_uses_absolute_beats_and_preserves_time_and_frame_units() {
        let mut project = Project::sample();
        project.frame_rate_num = 25;
        for text in ["120bpm 30 3", "00:00:00.5 30 3", "15f 30 3"] {
            let grid = Grid::parse(text).unwrap().unwrap();
            assert_eq!(Grid::decode(&grid.encode()).unwrap(), grid);
            assert_eq!(Grid::parse(&grid.settings()).unwrap(), Some(grid));
            let spacing = grid.spacing(&project);
            let marks = spacing.marks(14, 1., 30.);
            assert_eq!(marks, if text.starts_with("15f") { vec![(1., false), (16., true)] }
                else { vec![(3., false), (16., true), (29., false)] });
            assert_eq!(spacing.neighbors(31, 1.).next(), Some(30));
        }
        for invalid in ["0bpm", "NaNbpm", "1f 0 0", "00:00:00", "0f", "15f x"] {
            assert!(Grid::parse(invalid).is_err());
        }
    }
}
