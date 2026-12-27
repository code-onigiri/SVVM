use crate::document::{Clip, ClipEffect, ClipFade, ClipKind, TextStyle, VoiceFace};
use crate::animation::Keyframe;
use serde::{Deserialize, Serialize};

pub mod shortcut;
pub use shortcut::SpeakerKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part { Audio, Caption, Face }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Defaults {
    #[serde(skip_serializing_if = "zero_layer")]
    pub layer: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<SpeakerKey>,
    audio: Option<Audio>,
    caption: Option<Caption>,
    face: Option<Face>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Face {
    start_frame: u64,
    duration_frames: u64,
    value: VoiceFace,
    shared_keyframes: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Audio {
    start_frame: u64,
    duration_frames: u64,
    sound: crate::document::ClipAudio,
    #[serde(default)]
    playback: crate::document::ClipPlayback,
    echo: crate::document::ClipEcho,
    fade: ClipFade,
    effects: Vec<ClipEffect>,
    volume_keyframes: Vec<Keyframe>,
    pan_keyframes: Vec<Keyframe>,
    shared_keyframes: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Caption {
    start_frame: u64,
    duration_frames: u64,
    hidden: bool,
    #[serde(default)]
    locked: bool,
    fade: ClipFade,
    depth: crate::document::ClipDepth,
    opacity: f32,
    scale: f32,
    position_x: f32,
    position_y: f32,
    #[serde(default)]
    z_keyframes: Vec<Keyframe>,
    rotation: f32,
    flip_horizontal: bool,
    clipping: bool,
    always_on_top: bool,
    blend: crate::blend::Blend,
    text_style: Option<TextStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    text_font_size_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    text_line_height_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    text_letter_spacing_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    text_max_width_keyframes: Vec<Keyframe>,
    effects: Vec<ClipEffect>,
    scale_keyframes: Vec<Keyframe>,
    position_x_keyframes: Vec<Keyframe>,
    position_y_keyframes: Vec<Keyframe>,
    rotation_keyframes: Vec<Keyframe>,
    opacity_keyframes: Vec<Keyframe>,
    shared_keyframes: Vec<u64>,
}

fn zero_layer(layer: &u16) -> bool { *layer == 0 }

impl Defaults {
    pub fn capture(&mut self, part: Part, source: &Clip) -> Result<(), String> {
        crate::document::validate_clip(source)?;
        let mut draft = Self::default();
        match part {
            Part::Audio if matches!(source.kind, ClipKind::Audio | ClipKind::Video) => {
                draft.audio = Some(Audio {
                    start_frame: source.start_frame, duration_frames: source.duration_frames,
                    sound: source.sound, echo: source.echo, fade: source.fade,
                    playback: crate::document::ClipPlayback {
                        percent: source.speed_keyframes.first().map_or(source.playback.percent, |k| k.value),
                        preserve_pitch: source.playback.preserve_pitch, looped: false,
                    },
                    effects: source.effects.iter().filter(|effect| effect.is_audio()).cloned().collect(),
                    volume_keyframes: source.volume_keyframes.clone(), pan_keyframes: source.pan_keyframes.clone(),
                    shared_keyframes: source.shared_keyframes.clone(),
                });
            }
            Part::Caption if source.is_caption() => {
                draft.caption = Some(Caption {
                    start_frame: source.start_frame, duration_frames: source.duration_frames,
                    hidden: source.hidden, opacity: source.opacity, scale: source.scale,
                    locked: source.preview_locked,
                    fade: source.fade, depth: source.depth,
                    position_x: source.position_x, position_y: source.position_y,
                    z_keyframes: source.z_keyframes.clone(), rotation: source.rotation,
                    flip_horizontal: source.flip_horizontal, clipping: source.clipping,
                    always_on_top: source.always_on_top, blend: source.blend,
                    text_style: source.text_style.clone(), effects: source.effects.clone(),
                    text_font_size_keyframes: source.text_font_size_keyframes.clone(),
                    text_line_height_keyframes: source.text_line_height_keyframes.clone(),
                    text_letter_spacing_keyframes: source.text_letter_spacing_keyframes.clone(),
                    text_max_width_keyframes: source.text_max_width_keyframes.clone(),
                    scale_keyframes: source.scale_keyframes.clone(),
                    position_x_keyframes: source.position_x_keyframes.clone(),
                    position_y_keyframes: source.position_y_keyframes.clone(),
                    rotation_keyframes: source.rotation_keyframes.clone(),
                    opacity_keyframes: source.opacity_keyframes.clone(),
                    shared_keyframes: source.shared_keyframes.clone(),
                });
            }
            Part::Face if matches!(source.kind, ClipKind::Audio | ClipKind::Video) => {
                draft.face = Some(Face {
                    start_frame: source.start_frame,
                    duration_frames: source.duration_frames,
                    value: source.voice_face.as_deref().ok_or("No voice face to copy")?.clone(),
                    shared_keyframes: source.shared_keyframes.clone(),
                });
            }
            _ => return Err(format!("Cannot capture {part:?} defaults from this clip")),
        }
        draft.validate()?;
        match part {
            Part::Audio => self.audio = draft.audio,
            Part::Caption => self.caption = draft.caption,
            Part::Face => self.face = draft.face,
        }
        Ok(())
    }

    pub fn playback(&self) -> crate::document::ClipPlayback {
        self.audio.as_ref().map_or_else(Default::default, |audio| audio.playback)
    }

    pub fn set_audio_playback(&mut self, playback: crate::document::ClipPlayback) {
        self.audio.as_mut().expect("captured audio defaults").playback = playback;
    }

    pub fn apply(&self, audio: &mut Clip, caption: &mut Clip, inherit_caption: bool) -> Result<(), String> {
        self.apply_part(Part::Audio, audio)?;
        if inherit_caption { self.apply_part(Part::Caption, caption)?; }
        self.apply_face(audio)?;
        crate::document::validate_clip(audio)?;
        crate::document::validate_clip(caption)?;
        Ok(())
    }

    pub fn apply_part(&self, part: Part, target: &mut Clip) -> Result<(), String> {
        match part {
            Part::Audio => {
                if let Some(audio) = &self.audio { audio.copy_to(target)?; }
            }
            Part::Caption => {
                if let Some(caption) = &self.caption { caption.copy_to(target)?; }
            }
            Part::Face => self.apply_face(target)?,
        }
        Ok(())
    }

    pub fn apply_face(&self, audio: &mut Clip) -> Result<(), String> {
        if let Some(face) = &self.face {
            let effects = retime_effects(&face.value.effects, face.start_frame, face.duration_frames, audio.start_frame, audio.duration_frames)?;
            audio.voice_face = Some(Box::new(VoiceFace { source: face.value.source.clone(), effects }));
            audio.shared_keyframes.extend(retime_frames(&face.shared_keyframes, face.start_frame, face.duration_frames, audio.start_frame, audio.duration_frames)?);
            audio.shared_keyframes.sort_unstable();
            audio.shared_keyframes.dedup();
        }
        Ok(())
    }

    pub fn sample(&self, part: Part) -> Result<Option<Clip>, String> {
        use crate::document::clip;
        let sample = match part {
            Part::Audio => {
                let Some(audio) = &self.audio else { return Ok(None) };
                let mut sample = clip(1, "", audio.start_frame, audio.duration_frames, ClipKind::Audio);
                audio.copy_to(&mut sample)?;
                sample
            }
            Part::Caption => {
                let Some(caption) = &self.caption else { return Ok(None) };
                let mut sample = clip(1, "字幕", caption.start_frame, caption.duration_frames, ClipKind::Text);
                caption.copy_to(&mut sample)?;
                sample
            }
            Part::Face => {
                let Some(face) = &self.face else { return Ok(None) };
                let mut sample = clip(1, "", face.start_frame, face.duration_frames, ClipKind::Audio);
                sample.voice_face = Some(Box::new(face.value.clone()));
                sample.shared_keyframes.clone_from(&face.shared_keyframes);
                sample
            }
        };
        Ok(Some(sample))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.layer > 500 { return Err("キャラクターのレイヤーは0〜500で指定してください。".into()); }
        for part in [Part::Audio, Part::Caption] {
            if let Some(mut sample) = self.sample(part)? {
                // A defaults sample has no media source; validate its rate independently.
                if !sample.playback.validate() || sample.playback.looped {
                    return Err("Invalid character playback settings".into());
                }
                sample.playback = Default::default();
                crate::document::Project::validate_project_clip(&sample)?;
            }
        }
        if let Some(face) = &self.face {
            if face.duration_frames == 0 || face.start_frame.checked_add(face.duration_frames).is_none()
                || !face.value.valid() || face.shared_keyframes.windows(2).any(|pair| pair[0] >= pair[1])
                || face.shared_keyframes.iter().any(|&frame| frame < face.start_frame)
                || face.value.effects.iter().flat_map(ClipEffect::channels).flatten().any(|key| key.frame < face.start_frame)
            {
                return Err("Invalid face voice defaults".into());
            }
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.layer == 0 && self.color.is_none() && self.shortcut.is_none()
            && self.audio.is_none() && self.caption.is_none() && self.face.is_none()
    }
    pub fn has(&self, part: Part) -> bool { match part { Part::Audio => self.audio.is_some(), Part::Caption => self.caption.is_some(), Part::Face => self.face.is_some() } }
    pub fn clear(&mut self, part: Part) { match part { Part::Audio => self.audio = None, Part::Caption => self.caption = None, Part::Face => self.face = None } }

    pub fn map_paths(&mut self, mut map: impl FnMut(&mut String) -> Result<(), String>) -> Result<(), String> {
        if let Some(face) = &mut self.face { if let Some(source) = &mut face.value.source { map(source)?; } }
        let mut effects = self.audio.iter_mut().flat_map(|v| &mut v.effects)
            .chain(self.caption.iter_mut().flat_map(|v| &mut v.effects))
            .chain(self.face.iter_mut().flat_map(|v| &mut v.value.effects));
        for effect in &mut effects {
            if let ClipEffect::Standard(data) = effect.base_mut() {
                if data.entry.spec.file && !data.text.is_empty() { map(&mut data.text)?; }
            }
        }
        Ok(())
    }
}

impl Audio {
    fn copy_to(&self, clip: &mut Clip) -> Result<(), String> {
        clip.sound = self.sound;
        if !clip.voice.as_ref().is_some_and(|v| v.timed_duration.is_some()) && !crate::speed::animated(clip) {
            clip.playback.percent = self.playback.percent;
            clip.playback.preserve_pitch = self.playback.preserve_pitch;
        }
        clip.echo = self.echo;
        clip.fade = self.fade;
        clip.effects = retime_effects(&self.effects, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.volume_keyframes = retime(&self.volume_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.pan_keyframes = retime(&self.pan_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.shared_keyframes = retime_frames(&self.shared_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        Ok(())
    }
}

impl Caption {
    fn copy_to(&self, clip: &mut Clip) -> Result<(), String> {
        clip.hidden = self.hidden;
        clip.preview_locked = self.locked;
        clip.fade = self.fade;
        clip.depth = self.depth;
        clip.opacity = self.opacity;
        clip.scale = self.scale;
        clip.position_x = self.position_x;
        clip.position_y = self.position_y;
        clip.rotation = self.rotation;
        clip.flip_horizontal = self.flip_horizontal;
        clip.clipping = self.clipping;
        clip.always_on_top = self.always_on_top;
        clip.blend = self.blend;
        clip.text_style = self.text_style.clone();
        for (to, from) in [
            (&mut clip.text_font_size_keyframes, &self.text_font_size_keyframes),
            (&mut clip.text_line_height_keyframes, &self.text_line_height_keyframes),
            (&mut clip.text_letter_spacing_keyframes, &self.text_letter_spacing_keyframes),
            (&mut clip.text_max_width_keyframes, &self.text_max_width_keyframes),
        ] {
            *to = retime(from, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        }
        clip.scale_keyframes = retime(&self.scale_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.position_x_keyframes = retime(&self.position_x_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.position_y_keyframes = retime(&self.position_y_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.z_keyframes = retime(&self.z_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.rotation_keyframes = retime(&self.rotation_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.opacity_keyframes = retime(&self.opacity_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.shared_keyframes = retime_frames(&self.shared_keyframes, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        clip.effects = retime_effects(&self.effects, self.start_frame, self.duration_frames, clip.start_frame, clip.duration_frames)?;
        Ok(())
    }
}

fn retime_channel(keys: &mut [Keyframe], old_start: u64, old_duration: u64, new_start: u64, new_duration: u64) -> Result<(), String> {
    let mut next = 0;
    for key in keys {
        key.frame = retimed_frame(key.frame, old_start, old_duration, new_start, new_duration)?.max(next);
        next = key.frame.checked_add(1).ok_or("Keyframe retiming overflow")?;
    }
    Ok(())
}

fn retime(keys: &[Keyframe], old_start: u64, old_duration: u64, new_start: u64, new_duration: u64) -> Result<Vec<Keyframe>, String> {
    let mut keys = keys.to_vec();
    retime_channel(&mut keys, old_start, old_duration, new_start, new_duration)?;
    Ok(keys)
}

pub fn resize_caption(clip: &mut Clip, duration: u64) -> Result<(), String> {
    let start = clip.start_frame;
    let old = clip.duration_frames;
    for keys in clip.animation_channels_mut().1 {
        retime_channel(keys, start, old, start, duration)?;
    }
    clip.shared_keyframes = retime_frames(&clip.shared_keyframes, start, old, start, duration)?;
    clip.duration_frames = duration;
    Ok(())
}

fn retime_frames(keys: &[u64], old_start: u64, old_duration: u64, new_start: u64, new_duration: u64) -> Result<Vec<u64>, String> {
    let mut frames = keys.iter().map(|&key| retimed_frame(key, old_start, old_duration, new_start, new_duration)).collect::<Result<Vec<_>, _>>()?;
    frames.dedup();
    Ok(frames)
}

fn retime_effects(effects: &[ClipEffect], old_start: u64, old_duration: u64, new_start: u64, new_duration: u64) -> Result<Vec<ClipEffect>, String> {
    let mut effects = effects.to_vec();
    for effect in &mut effects {
        for channel in effect.channels_mut() {
            retime_channel(channel, old_start, old_duration, new_start, new_duration)?;
        }
    }
    Ok(effects)
}
fn retimed_frame(frame: u64, old_start: u64, old_duration: u64, new_start: u64, new_duration: u64) -> Result<u64, String> {
    if old_duration == 0 { return Err("Cannot retime a zero-length clip".into()); }
    let offset = frame.checked_sub(old_start).ok_or("Keyframe precedes clip start")?;
    let scaled = u128::from(offset) * u128::from(new_duration) + u128::from(old_duration / 2);
    let offset = u64::try_from(scaled / u128::from(old_duration)).map_err(|_| "Keyframe retiming overflow")?;
    new_start.checked_add(offset).ok_or_else(|| "Keyframe retiming overflow".into())
}

#[test]
fn duration_changes_move_audio_caption_and_effect_keys_without_copying_content() {
    use crate::document::clip;
    let mut source = clip(1, "old", 20, 10, ClipKind::Audio);
    source.sound.pan = -25.;
    source.shared_keyframes = vec![25];
    source.volume_keyframes = vec![Keyframe { frame: 25, value: 55., interpolation: Default::default() }];
    let mut text = clip(2, "old", 20, 10, ClipKind::Text);
    text.fade.out_seconds = 0.25;
    text.text_font_size_keyframes = vec![Keyframe { frame: 25, value: 60., interpolation: Default::default() }];
    text.z_keyframes = [20, 25, 30].map(|frame| Keyframe {
        frame, value: frame as f32, interpolation: Default::default(),
    }).to_vec();
    text.effects = vec![ClipEffect::AnimatedGaussianBlur {
        keys: [20, 30].map(|frame| Keyframe { frame, value: 8., interpolation: Default::default() }).to_vec(),
        hard_border: false,
    }];
    let mut defaults = Defaults::default();
    defaults.capture(Part::Audio, &source).unwrap();
    defaults.capture(Part::Caption, &text).unwrap();
    text.opacity = 101.;
    assert!(defaults.capture(Part::Caption, &text).is_err());
    let mut voice = clip(3, "new", 45, 20, ClipKind::Audio);
    voice.source = Some("new.wav".into());
    let mut caption = clip(4, "new", 45, 20, ClipKind::Text);
    defaults.apply(&mut voice, &mut caption, true).unwrap();
    assert_eq!(voice.source.as_deref(), Some("new.wav"));
    assert_eq!(voice.shared_keyframes, [55]);
    assert_eq!((voice.volume_keyframes[0].frame, voice.sound.pan), (55, -25.));
    assert_eq!((caption.name.as_str(), caption.fade.out_seconds), ("new", 0.25));
    assert_eq!(caption.effects[0].keys().iter().map(|k| k.frame).collect::<Vec<_>>(), [45, 65]);
    assert_eq!(caption.z_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [45, 55, 65]);
    assert_eq!(caption.text_font_size_keyframes[0].frame, 55);
    resize_caption(&mut caption, 12).unwrap();
    assert_eq!(caption.text_font_size_keyframes[0].frame, 51);
}
