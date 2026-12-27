use super::*;

pub(super) fn mode(shape: &Value) -> u8 {
    match shape["LipSyncMode"].as_str() {
        Some("AutoVoiceAndAudio" | "1") => 1,
        Some("VoiceItemOnly" | "2") => 2,
        Some("TimelineAudioOnly" | "AudioOnly" | "3") => 3,
        _ => shape["LipSyncMode"]
            .as_u64()
            .filter(|m| *m <= 3)
            .unwrap_or(0) as u8,
    }
}
fn kana(text: &str, offset: u64, duration: u64) -> Option<(usize, f32)> {
    let chars = text.chars().filter(|c| !c.is_whitespace());
    let pos = (offset as f64 + 0.5) * chars.clone().count() as f64 / duration as f64;
    let mut c = chars.into_iter().nth(pos as usize)?;
    if ('ァ'..='ヶ').contains(&c) {
        c = char::from_u32(c as u32 - 0x60)?;
    }
    let index = [
        "あぁかがさざただなはばぱまやゃらわゎ",
        "いぃきぎしじちぢにひびぴみりゐ",
        "うぅくぐすずつづぬふぶぷむゆゅるゔ",
        "えぇけげせぜてでねへべぺめれゑ",
        "おぉこごそぞとどのほぼぽもよょろを",
    ]
    .iter()
    .position(|row| row.contains(c))?;
    Some((
        index,
        (pos.fract() as f32 * std::f32::consts::PI).sin() * 1.15,
    ))
}

#[derive(Default)]
pub(super) struct Audio(VecDeque<(String, SystemTime, svvm_renderer::waveform::Peaks)>);
impl Audio {
    fn level(&mut self, path: &str, clip: &Clip, local: u64, fps: f64) -> Option<f32> {
        let file = Path::new(path);
        let time = file.metadata().ok()?.modified().ok()?;
        let idx = if let Some(i) = self
            .0
            .iter()
            .position(|(name, m, _)| name == path && *m == time)
        {
            i
        } else {
            let peaks = svvm_renderer::waveform::peaks_with_duration(file, 16384).ok()?;
            self.0.push_front((path.to_owned(), time, peaks));
            self.0.truncate(16);
            0
        };
        let (duration, peaks) = &self.0[idx].2;
        let length = duration * fps;
        let pos = svvm_core::speed::position(clip, local as f64, length);
        if !(0.0..length).contains(&pos) {
            return None;
        }
        let first = (pos * peaks.len() as f64 / length) as usize;
        let end = (((pos + 1.) * peaks.len() as f64 / length).ceil() as usize).min(peaks.len());
        Some(peaks[first..end].iter().copied().fold(0f32, f32::max))
    }
    pub fn vowels(&mut self, project: &Project, frame: u64, shape: &Value, gain: f32) -> [f32; 5] {
        let mode = mode(shape);
        let mut weights = [0.; 5];
        if mode == 0 || gain <= 0. {
            return weights;
        }
        let filter = shape["LipSyncCharacterName"].as_str().unwrap_or("").trim();
        let fps = project.frame_rate_num as f64 / project.frame_rate_den as f64;
        let mut level = 0f32;
        for clip in project
            .tracks
            .iter()
            .filter(|t| t.visible && !t.muted)
            .flat_map(|t| &t.clips)
        {
            if clip.hidden
                || frame < clip.start_frame
                || frame - clip.start_frame >= clip.duration_frames
            {
                continue;
            }
            let offset = frame - clip.start_frame;
            if let Some(voice) = &clip.voice {
                if !voice.character.contains(filter) {
                    continue;
                }
                let text = if voice.spoken_text.is_empty() {
                    &voice.text
                } else {
                    &voice.spoken_text
                };
                if mode != 3
                    && let Some((i, amount)) = kana(text, offset, clip.duration_frames)
                {
                    weights[i] = (gain * amount).clamp(0., 1.);
                    return weights;
                }
            } else if !filter.is_empty() {
                continue;
            }
            if mode != 2
                && matches!(clip.kind, ClipKind::Audio | ClipKind::Video)
                && let Some(path) = &clip.source
                && let Some(v) = self.level(path, clip, offset, fps)
            {
                level = level.max(v)
            }
        }
        weights[0] = ((level - 0.02) * gain / 0.35).clamp(0., 1.);
        weights
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn kana_vowels_keep_silent_intervals() {
        for (tick, vowel) in [Some(0), Some(1), Some(2), Some(3), Some(4), None, None]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                super::kana("か キぐぜとん。", tick as u64, 7).map(|p| p.0),
                vowel
            );
        }
    }
}
