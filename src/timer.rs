use serde::{Deserialize, Serialize};
use crate::document::{EditCommand, ItemReplacement};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TimerFormat {
    S, Ss, Sss, Ssss, Ssff, Mmss, #[default] Mmssff, Hhmmss, Hhmmssff,
}

impl TimerFormat {
    pub(crate) const ALL: [Self; 9] = [Self::S, Self::Ss, Self::Sss, Self::Ssss, Self::Ssff,
        Self::Mmss, Self::Mmssff, Self::Hhmmss, Self::Hhmmssff];

    pub(crate) fn label(self) -> &'static str {
        ["1", "01", "001", "0001", "01.00", "00:01", "00:01.00", "00:00:01", "00:00:01.00"][self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Timer {
    pub format: TimerFormat,
    pub count_down: bool,
    pub initial_value: f64,
    pub playback_rate: f64,
}

impl Default for Timer {
    fn default() -> Self {
        Self { format: TimerFormat::default(), count_down: false, initial_value: 0., playback_rate: 100. }
    }
}

impl Timer {
    pub(crate) fn valid(self) -> bool {
        (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&self.initial_value)
            && (0.0..=100_000.).contains(&self.playback_rate)
    }

    pub(crate) fn command(self, clip_id: u64) -> EditCommand {
        EditCommand::ReplaceItemFields { changes: vec![(clip_id, ItemReplacement::Timer(self))] }
    }

    pub(crate) fn text(self, frame: u64, duration_frames: u64, fps: f64) -> String {
        use TimerFormat::*;
        // FrameTime rounds each frame position to the nearest 100 ns TimeSpan tick.
        let seconds = |frames: u64| (frames as f64 * 10_000_000. / fps).round() / 10_000_000.;
        let elapsed = seconds(frame) * (self.playback_rate / 100.);
        // YMM adds the unscaled item duration before reversing playback.
        let time = if self.count_down {
            self.initial_value + seconds(duration_frames) - elapsed
        } else { self.initial_value + elapsed };
        let ticks = (time * 100.).round_ties_even() as i64;
        if matches!(self.format, S | Ss | Sss | Ssss) {
            let seconds = ticks / 100;
            let width = self.format as usize + 1;
            let sign = if seconds < 0 { "-" } else { "" };
            return format!("{sign}{:0width$}", seconds.unsigned_abs());
        }
        // Custom TimeSpan component formats omit the sign and wrap hours at 24.
        let ticks = ticks.unsigned_abs();
        let ff = ticks % 100;
        let ss = ticks / 100 % 60;
        let mm = ticks / 6_000 % 60;
        let hh = ticks / 360_000 % 24;
        match self.format {
            Ssff => format!("{ss:02}.{ff:02}"),
            Mmss => format!("{mm:02}:{ss:02}"),
            Mmssff => format!("{mm:02}:{ss:02}.{ff:02}"),
            Hhmmss => format!("{hh:02}:{mm:02}:{ss:02}"),
            Hhmmssff => format!("{hh:02}:{mm:02}:{ss:02}.{ff:02}"),
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, ClipKind, History, Project, clip};

    #[test]
    fn timer_formats_signed_totals_and_unsigned_wrapping_components() {
        for (format, expected) in TimerFormat::ALL.into_iter().zip([
            "-90123", "-90123", "-90123", "-90123", "03.46", "02:03", "02:03.46", "01:02:03", "01:02:03.46",
        ]) {
            let timer = Timer { format, initial_value: -90123.456, ..Timer::default() };
            assert_eq!(timer.text(0, 90, 30.), expected);
            assert_eq!(Timer { format, ..Timer::default() }.text(30, 90, 30.), format.label());
        }
        let timer = Timer { format: TimerFormat::Ssss, initial_value: -1.99, ..Timer::default() };
        assert_eq!(timer.text(0, 90, 30.), "-0001");
    }

    #[test]
    fn timer_countdown_scales_only_elapsed_time_and_rounds_to_even() {
        let timer = Timer { count_down: true, playback_rate: 200., initial_value: -0.25, ..Timer::default() };
        assert_eq!(timer.text(0, 90, 30.), "00:02.75");
        assert_eq!(timer.text(60, 90, 30.), "00:01.25");
        let up = Timer::default();
        assert_eq!(up.text(1, 10, 8.), "00:00.12");
        assert_eq!(up.text(3, 10, 8.), "00:00.38");
        assert_eq!(up.text(300, 301, 30_000. / 1_001.), "00:10.01");
        assert_eq!(Timer { playback_rate: 30., ..up }.text(1, 60, 60.), "00:00.01");
    }

    #[test]
    fn timer_native_validation_and_undo() {
        let mut project = Project::sample();
        let mut item = clip(901, "タイマー", 0, 90, ClipKind::Text);
        item.timer = Some(Timer::default());
        let encoded = serde_json::to_value(&item).unwrap();
        assert_eq!(encoded["timer"]["format"], "mmssff");
        let decoded: Clip = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.timer, item.timer);
        project.tracks[0].clips.push(decoded);
        let mut history = History::default();
        let new = Timer { count_down: true, ..Timer::default() };
        history.execute(&mut project, new.command(901)).unwrap();
        assert_eq!(project.tracks[0].clips.last().unwrap().timer, Some(new));
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips.last().unwrap().timer, item.timer);
        assert!(project.execute(Timer { playback_rate: -1., ..new }.command(901)).is_err());
        assert!(project.execute(EditCommand::ReplaceItemFields { changes: vec![(901, ItemReplacement::Text("literal".into()))] }).is_err());
    }
}
