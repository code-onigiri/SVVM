mod decorations;
mod line;
pub(crate) use line::{LineJoin, LineKind, LinePath, LinePoint};
pub(crate) use decorations::{TextDecoration, remap_decorations, valid_decorations};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::{self, BufWriter, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

static SAVE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate_num: u32,
    pub frame_rate_den: u32,
    #[serde(default = "default_audio_sample_rate")]
    pub(crate) audio_sample_rate: u32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f32,
    #[serde(default)]
    pub position_x: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub position_y: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default = "default_background_argb", skip_serializing_if = "is_opaque_black")]
    pub background_argb: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<CameraSettings>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pronunciation: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub voice_characters: BTreeMap<String, VoiceProfile>,
    #[serde(serialize_with = "serialize_tracks")]
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_scenes: Vec<Project>,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub selected_timeline_index: usize,
    #[serde(default)]
    pub current_frame: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) grid: Option<crate::timeline_grid::Grid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_xml: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_states: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_groups: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraSettings {
    pub position: [f32; 3],
    pub focal_length: f32,
    pub focal_distance: f32,
    pub aperture: f32,
    #[serde(default)]
    pub target_layer_start: Option<usize>,
    #[serde(default)]
    pub target_layer_end: Option<usize>,
    #[serde(default)]
    pub fov: Option<f32>,
    #[serde(default)]
    pub shake: f32,
    #[serde(default)]
    pub exclude_fixed_captions: bool,
    pub keyframes: Vec<CameraKeyframe>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraKeyframe {
    pub frame: u64,
    pub position: [f32; 3],
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self { position: [0.; 3], focal_length: 1_000., focal_distance: 0., aperture: 0., target_layer_start: None, target_layer_end: None, fov: None, shake: 0., exclude_fixed_captions: false, keyframes: Vec::new() }
    }
}

impl CameraSettings {
    pub(crate) fn view_at(&self, frame: u64, width: u32) -> ([f32; 3], f32) {
        let mut position = self.position_at(frame);
        if self.shake > 0. {
            let t = frame as f32;
            position[0] += self.shake * (t * 0.173).sin();
            position[1] += self.shake * (t * 0.137 + 1.7).sin();
        }
        (position, self.fov.map_or(self.focal_length, |degrees| width as f32 / (2. * (degrees.to_radians() * 0.5).tan())))
    }

    pub fn validate(&self) -> bool {
        self.position.into_iter().all(f32::is_finite)
            && self.keyframes.iter().all(|key| key.position.into_iter().all(f32::is_finite))
            && self.keyframes.windows(2).all(|pair| pair[0].frame < pair[1].frame)
            && self.focal_length.is_finite() && (10. ..=100_000.).contains(&self.focal_length)
            && self.focal_distance.is_finite() && (-100_000. ..=100_000.).contains(&self.focal_distance)
            && self.aperture.is_finite() && (0. ..=100.).contains(&self.aperture)
            && self.target_layer_start.zip(self.target_layer_end).is_none_or(|(start, end)| start <= end)
            && self.fov.is_none_or(|fov| fov.is_finite() && (1. ..=179.).contains(&fov))
            && self.shake.is_finite() && (0. ..=100.).contains(&self.shake)
            && self.position.into_iter().all(|value| (-100_000. ..=100_000.).contains(&value))
            && self.keyframes.iter().all(|key| key.position.into_iter().all(|value| (-100_000. ..=100_000.).contains(&value)))
    }

    pub fn position_at(&self, frame: u64) -> [f32; 3] {
        let Some(first) = self.keyframes.first() else { return self.position };
        if frame <= first.frame { return first.position; }
        let Some(pair) = self.keyframes.windows(2).find(|pair| frame <= pair[1].frame) else {
            return self.keyframes.last().unwrap().position;
        };
        let amount = (frame - pair[0].frame) as f32 / (pair[1].frame - pair[0].frame) as f32;
        std::array::from_fn(|axis| pair[0].position[axis] + (pair[1].position[axis] - pair[0].position[axis]) * amount)
    }
}

fn is_zero_usize(value: &usize) -> bool {
    *value == 0
}

pub(crate) const DEFAULT_AUDIO_SAMPLE_RATE: u32 = 48_000;

fn default_audio_sample_rate() -> u32 { DEFAULT_AUDIO_SAMPLE_RATE }

pub(crate) fn valid_audio_sample_rate(rate: u32) -> bool {
    (8_000..=192_000).contains(&rate)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub kind: TrackKind,
    pub visible: bool,
    pub muted: bool,
    #[serde(default = "default_track_color", skip_serializing_if = "is_default_track_color")]
    pub color_argb: u32,
    #[serde(default = "default_track_volume", skip_serializing_if = "is_default_track_volume")]
    pub volume: f64,
    #[serde(default, skip_serializing_if = "TrackAudio::is_default")]
    pub audio: TrackAudio,
    pub clips: Vec<Clip>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TrackAudio {
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
    pub compressor_ratio: f32,
    pub compressor_threshold_db: f32,
    pub duck_from: Option<u64>,
    pub duck_amount_db: f32,
}

impl Default for TrackAudio {
    fn default() -> Self {
        Self { bass_db: 0., mid_db: 0., treble_db: 0., compressor_ratio: 1.,
            compressor_threshold_db: -18., duck_from: None, duck_amount_db: 12. }
    }
}

impl TrackAudio {
    pub(crate) fn is_default(value: &Self) -> bool { *value == Self::default() }

    pub(crate) fn validate(self) -> bool {
        (-24.0..=24.0).contains(&self.bass_db) && self.bass_db.is_finite()
            && (-24.0..=24.0).contains(&self.mid_db) && self.mid_db.is_finite()
            && (-24.0..=24.0).contains(&self.treble_db) && self.treble_db.is_finite()
            && (1.0..=20.0).contains(&self.compressor_ratio) && self.compressor_ratio.is_finite()
            && (-60.0..=0.0).contains(&self.compressor_threshold_db) && self.compressor_threshold_db.is_finite()
            && (0.0..=24.0).contains(&self.duck_amount_db) && self.duck_amount_db.is_finite()
    }
}

pub(crate) const DEFAULT_TRACK_COLOR: u32 = 0x00ff_ffff;

fn serialize_tracks<S: serde::Serializer>(tracks: &[Track], serializer: S) -> Result<S::Ok, S::Error> {
    persisted_tracks(tracks).serialize(serializer)
}

pub(crate) fn persisted_tracks(tracks: &[Track]) -> &[Track] {
    let end = tracks.iter().rposition(|track| !track.is_spare()).map_or(0, |i| i + 1);
    &tracks[..end]
}

impl Track {
    pub(crate) fn empty_layer(id: u64) -> Self {
        track(id, "", TrackKind::Mixed, Vec::new())
    }

    fn is_spare(&self) -> bool {
        self.clips.is_empty() && self.name.is_empty() && self.visible && !self.muted
            && self.color_argb == DEFAULT_TRACK_COLOR && self.volume == 100. && TrackAudio::is_default(&self.audio)
            && matches!(self.kind, TrackKind::Spare)
    }
}

fn default_track_color() -> u32 {
    DEFAULT_TRACK_COLOR
}

fn is_default_track_color(value: &u32) -> bool {
    *value == DEFAULT_TRACK_COLOR
}

fn default_track_volume() -> f64 {
    100.0
}

fn is_default_track_volume(value: &f64) -> bool {
    *value == 100.0
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Video,
    Audio,
    Text,
    Mixed,
    // A viewport row becomes a regular layer once occupied, customized or needed as a gap.
    #[serde(rename = "mixed", skip_deserializing)]
    Spare,
}

impl TrackKind {
    pub fn accepts(self, clip: ClipKind) -> bool {
        matches!(
            (self, clip),
            (Self::Mixed | Self::Spare, _)
                | (Self::Video, ClipKind::Video | ClipKind::Image)
                | (Self::Audio, ClipKind::Audio)
                | (Self::Text, ClipKind::Text)
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum VoiceProfile {
    Style(u32),
    Configured {
        #[serde(default, skip_serializing_if = "crate::voice::Source::is_default")]
        source: crate::voice::Source,
        style: u32,
        #[serde(default)]
        tuning: crate::voice::VoiceTuning,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        portrait: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        defaults: Option<Box<crate::voice_defaults::Defaults>>,
    },
}

impl VoiceProfile {
    pub(crate) fn source(&self) -> &crate::voice::Source {
        static LEGACY: crate::voice::Source = crate::voice::Source::VOICEVOX;
        match self {
            Self::Style(_) => &LEGACY,
            Self::Configured { source, .. } => source,
        }
    }

    pub(crate) fn defaults(&self) -> Option<&crate::voice_defaults::Defaults> {
        match self {
            Self::Style(_) => None,
            Self::Configured { defaults, .. } => defaults.as_deref(),
        }
    }

    pub(crate) fn settings(&self) -> (u32, crate::voice::VoiceTuning) {
        match self {
            Self::Style(style) => (*style, Default::default()),
            Self::Configured { style, tuning, .. } => (*style, tuning.clone()),
        }
    }

    pub(crate) fn portrait(&self) -> Option<&str> {
        match self {
            Self::Style(_) => None,
            Self::Configured { portrait, .. } => portrait.as_deref(),
        }
    }
}

pub(crate) fn validate_characters(characters: &BTreeMap<String, VoiceProfile>) -> Result<(), String> {
    for (name, profile) in characters {
        if name.trim().is_empty() {
            return Err("Voice character names must not be whitespace-only".into());
        }
        profile.source().validate().map_err(|error| format!("{name}: {error}"))?;
        profile.settings().1.validate().map_err(|error| format!("{name}: {error}"))?;
        if let Some(defaults) = profile.defaults() { defaults.validate().map_err(|error| format!("{name}: {error}"))?; }
        if profile.portrait().is_some_and(|path| !std::path::Path::new(path).is_absolute()) {
            return Err(format!("{name}: portrait directory must be an absolute path"));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct VoiceLine {
    #[serde(default, skip_serializing_if = "crate::voice::Source::is_default")]
    pub(crate) source: crate::voice::Source,
    pub(crate) character: String,
    pub(crate) text: String,
    pub(crate) spoken_text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) custom_reading: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) timed_duration: Option<u64>,
    #[serde(default, skip_serializing_if = "no_voice_overrides")]
    pub(crate) custom_tuning: crate::voice::VoiceTuning,
    pub(crate) speaker: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) custom_style: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tuning: Option<crate::voice::VoiceTuning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pronounce: Option<serde_json::Value>,
}

fn no_voice_overrides(tuning: &crate::voice::VoiceTuning) -> bool {
    *tuning == Default::default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    Triangle,
    Pentagon,
    Hexagon,
    Star,
    Background,
    Wedge,
    Fan,
    Superformula,
    Arrow,
    Line,
    ConcentrationLine,
    AudioSpectrum,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSpectrumType {
    #[default]
    Bar,
    Blocks,
    Bezier,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSpectrumLayout {
    #[default]
    Linear,
    Circular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSpectrumDirection {
    #[default]
    Upward,
    Downward,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSpectrumDataType {
    #[default]
    Spectrum,
    Waveform,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSpectrumChannel {
    #[default]
    Both,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarRoundTarget {
    Both,
    #[default]
    OuterOnly,
    InnerOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowBarShape {
    #[default]
    Triangle,
    Rectangle,
    Arrow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineDashStyle {
    #[default]
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineCap {
    Flat,
    Square,
    #[default]
    Round,
    Triangle,
}

// Shapes are copied by value throughout preview and export. Keep up to 16 dash/gap pairs inline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineDashPattern {
    elements: [f32; 32],
    len: u8,
}

impl Default for LineDashPattern {
    fn default() -> Self {
        let mut elements = [0.; 32];
        elements[..4].copy_from_slice(&[10., 2., 1., 2.]);
        Self { elements, len: 4 }
    }
}

impl LineDashPattern {
    pub(crate) fn as_slice(&self) -> &[f32] {
        &self.elements[..usize::from(self.len)]
    }
}

impl std::str::FromStr for LineDashPattern {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut elements = [0.; 32];
        let mut len = 0;
        for token in text.split(',') {
            if len == elements.len() {
                return Err("破線パターンは32個以内の数値で指定してください。".into());
            }
            elements[len] = token.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.)
                .ok_or("破線パターンは0以上の数値をカンマで区切ってください。")?;
            len += 1;
        }
        // YMM4 supplies a one-unit gap after an unmatched final dash.
        if len % 2 != 0 {
            elements[len] = 1.;
            len += 1;
        }
        let period = elements[..len].iter().sum::<f32>();
        if period == 0. || !period.is_finite() {
            return Err("破線パターンの合計は0より大きい有限の数値にしてください。".into());
        }
        Ok(Self { elements, len: len as u8 })
    }
}

impl std::fmt::Display for LineDashPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, value) in self.as_slice().iter().enumerate() {
            if index != 0 { f.write_str(",")?; }
            write!(f, "{value}")?;
        }
        Ok(())
    }
}

impl Serialize for LineDashPattern {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for LineDashPattern {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LineStyle {
    pub dash_style: LineDashStyle,
    pub dash_pattern: LineDashPattern,
    pub dash_offset: f32,
    pub length_rate: f32,
    pub start_cap: LineCap,
    pub end_cap: LineCap,
    pub dash_cap: LineCap,
}

impl Default for LineStyle {
    fn default() -> Self {
        Self {
            dash_style: LineDashStyle::Solid, dash_pattern: LineDashPattern::default(),
            dash_offset: 0., length_rate: 100.,
            start_cap: LineCap::Round, end_cap: LineCap::Round, dash_cap: LineCap::Round,
        }
    }
}

impl LineStyle {
    pub(crate) fn pattern(&self) -> &[f32] {
        match self.dash_style {
            LineDashStyle::Solid => &[],
            LineDashStyle::Dash => &[2., 2.],
            LineDashStyle::Dot => &[0., 2.],
            LineDashStyle::DashDot => &[2., 2., 0., 2.],
            LineDashStyle::DashDotDot => &[2., 2., 0., 2., 0., 2.],
            LineDashStyle::Custom => self.dash_pattern.as_slice(),
        }
    }

    pub(crate) fn validate(self) -> bool {
        (-100_000.0..=100_000.0).contains(&self.dash_offset)
            && (0.0..=100_000.0).contains(&self.length_rate)
    }

    fn is_default(&self) -> bool { *self == Self::default() }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConcentrationLineStyle {
    pub density: f32,
    pub speed: f32,
    pub thickness: f32,
    pub length: f32,
    pub center_width: f32,
}

impl Default for ConcentrationLineStyle {
    fn default() -> Self {
        Self { density: 40., speed: 25., thickness: 0., length: 85., center_width: 10. }
    }
}

impl ConcentrationLineStyle {
    pub(crate) const DEFAULT_SIZE: f32 = 2000.;
    pub(crate) const MAX_SIZE: f32 = (16384. / std::f64::consts::PI) as f32;

    fn is_default(&self) -> bool { *self == Self::default() }

    fn validate(self) -> bool {
        [self.density, self.thickness, self.length, self.center_width, self.speed]
            .into_iter().all(|value| (0.0..=100.0).contains(&value))
    }
}

fn default_arrow_length() -> f32 { 100.0 }
fn is_default_arrow_length(value: &f32) -> bool { *value == 100.0 }
fn default_arrow_thickness() -> f32 { 50.0 }
fn is_default_arrow_thickness(value: &f32) -> bool { *value == 50.0 }
fn is_triangle_bar(value: &ArrowBarShape) -> bool { *value == ArrowBarShape::Triangle }
fn default_line_thickness() -> f32 { 6.0 }
fn is_default_line_thickness(value: &f32) -> bool { *value == 6.0 }
fn is_zero_f64(value: &f64) -> bool { *value == 0.0 }

fn default_center_angle() -> f32 { 270.0 }
fn is_default_center_angle(value: &f32) -> bool { *value == default_center_angle() }
fn default_superformula_m() -> f32 { 4.0 }
fn is_default_superformula_m(value: &f32) -> bool { *value == default_superformula_m() }
fn default_superformula_n() -> f32 { 2.5 }
fn is_default_superformula_n(value: &f32) -> bool { *value == default_superformula_n() }

fn default_star_inflation() -> f32 { 50.0 }
fn is_default_star_inflation(value: &f32) -> bool { *value == default_star_inflation() }
fn is_outer_only(target: &StarRoundTarget) -> bool { *target == StarRoundTarget::OuterOnly }
fn default_audio_spectrum_volume() -> f32 { 100.0 }
fn default_audio_spectrum_frequency_resolution() -> f32 { 32.0 }
fn default_audio_spectrum_frequency_range() -> f32 { 100.0 }
fn default_audio_spectrum_frequency_position() -> f32 { 50.0 }
fn default_audio_spectrum_smooth() -> f32 { 3.0 }
fn default_audio_spectrum_duration() -> f32 { 1.0 }
fn default_audio_spectrum_waveform_resolution() -> f32 { 100.0 }
fn default_audio_spectrum_thickness() -> f32 { 4.0 }
fn default_audio_spectrum_blocks() -> f32 { 10.0 }
fn default_audio_spectrum_block_width() -> f32 { 70.0 }
fn default_audio_spectrum_block_height() -> f32 { 70.0 }
fn is_default_audio_spectrum_type(value: &AudioSpectrumType) -> bool { *value == AudioSpectrumType::Bar }
fn is_default_audio_spectrum_layout(value: &AudioSpectrumLayout) -> bool { *value == AudioSpectrumLayout::Linear }
fn is_default_audio_spectrum_direction(value: &AudioSpectrumDirection) -> bool { *value == AudioSpectrumDirection::Upward }
fn is_default_audio_spectrum_data_type(value: &AudioSpectrumDataType) -> bool { *value == AudioSpectrumDataType::Spectrum }
fn is_default_audio_spectrum_channel(value: &AudioSpectrumChannel) -> bool { *value == AudioSpectrumChannel::Both }
fn is_default_audio_spectrum_volume(value: &f32) -> bool { *value == default_audio_spectrum_volume() }
fn is_default_audio_spectrum_frequency_resolution(value: &f32) -> bool { *value == default_audio_spectrum_frequency_resolution() }
fn is_default_audio_spectrum_frequency_range(value: &f32) -> bool { *value == default_audio_spectrum_frequency_range() }
fn is_default_audio_spectrum_frequency_position(value: &f32) -> bool { *value == default_audio_spectrum_frequency_position() }
fn is_default_audio_spectrum_smooth(value: &f32) -> bool { *value == default_audio_spectrum_smooth() }
fn is_default_audio_spectrum_duration(value: &f32) -> bool { *value == default_audio_spectrum_duration() }
fn is_default_audio_spectrum_waveform_resolution(value: &f32) -> bool { *value == default_audio_spectrum_waveform_resolution() }
fn is_default_audio_spectrum_thickness(value: &f32) -> bool { *value == default_audio_spectrum_thickness() }
fn is_default_audio_spectrum_blocks(value: &f32) -> bool { *value == default_audio_spectrum_blocks() }
fn is_default_audio_spectrum_block_width(value: &f32) -> bool { *value == default_audio_spectrum_block_width() }
fn is_default_audio_spectrum_block_height(value: &f32) -> bool { *value == default_audio_spectrum_block_height() }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub kind: ShapeKind,
    pub width: f32,
    pub height: f32,
    pub round: f32,
    pub color_argb: u32,
    #[serde(default = "default_star_inflation", skip_serializing_if = "is_default_star_inflation")]
    pub star_inflation: f32,
    #[serde(default, skip_serializing_if = "is_outer_only")]
    pub star_round_target: StarRoundTarget,
    #[serde(default = "default_arrow_length", skip_serializing_if = "is_default_arrow_length")]
    pub arrow_length: f32,
    #[serde(default = "default_arrow_thickness", skip_serializing_if = "is_default_arrow_thickness")]
    pub arrow_thickness: f32,
    #[serde(default, skip_serializing_if = "is_triangle_bar")]
    pub arrow_bar_shape: ArrowBarShape,
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_cut_line: bool,
    #[serde(default = "default_line_thickness", skip_serializing_if = "is_default_line_thickness")]
    pub line_thickness: f32,
    #[serde(default, skip_serializing_if = "LineStyle::is_default")]
    pub line_style: LineStyle,
    #[serde(default, skip_serializing_if = "ConcentrationLineStyle::is_default")]
    pub concentration: ConcentrationLineStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_thickness: Option<f32>,
    #[serde(default = "default_center_angle", skip_serializing_if = "is_default_center_angle")]
    pub center_angle: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub center_angle_base: f32,
    #[serde(default = "default_superformula_m", skip_serializing_if = "is_default_superformula_m")]
    pub superformula_m: f32,
    #[serde(default = "default_superformula_n", skip_serializing_if = "is_default_superformula_n")]
    pub superformula_n: f32,
    #[serde(default, skip_serializing_if = "is_default_audio_spectrum_type")]
    pub audio_spectrum_type: AudioSpectrumType,
    #[serde(default, skip_serializing_if = "is_default_audio_spectrum_layout")]
    pub audio_spectrum_layout: AudioSpectrumLayout,
    #[serde(default, skip_serializing_if = "is_default_audio_spectrum_direction")]
    pub audio_spectrum_direction: AudioSpectrumDirection,
    #[serde(default, skip_serializing_if = "is_default_audio_spectrum_data_type")]
    pub audio_spectrum_data_type: AudioSpectrumDataType,
    #[serde(default, skip_serializing_if = "is_default_audio_spectrum_channel")]
    pub audio_spectrum_channel: AudioSpectrumChannel,
    #[serde(default, skip_serializing_if = "is_false")]
    pub audio_spectrum_absolute: bool,
    #[serde(default = "default_audio_spectrum_volume", skip_serializing_if = "is_default_audio_spectrum_volume")]
    pub audio_spectrum_volume: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub audio_spectrum_content_offset: f32,
    #[serde(default = "default_audio_spectrum_frequency_resolution", skip_serializing_if = "is_default_audio_spectrum_frequency_resolution")]
    pub audio_spectrum_frequency_resolution: f32,
    #[serde(default = "default_audio_spectrum_frequency_range", skip_serializing_if = "is_default_audio_spectrum_frequency_range")]
    pub audio_spectrum_frequency_range: f32,
    #[serde(default = "default_audio_spectrum_frequency_position", skip_serializing_if = "is_default_audio_spectrum_frequency_position")]
    pub audio_spectrum_frequency_position: f32,
    #[serde(default = "default_audio_spectrum_smooth", skip_serializing_if = "is_default_audio_spectrum_smooth")]
    pub audio_spectrum_smooth: f32,
    #[serde(default = "default_audio_spectrum_duration", skip_serializing_if = "is_default_audio_spectrum_duration")]
    pub audio_spectrum_duration: f32,
    #[serde(default = "default_audio_spectrum_waveform_resolution", skip_serializing_if = "is_default_audio_spectrum_waveform_resolution")]
    pub audio_spectrum_waveform_resolution: f32,
    #[serde(default = "default_audio_spectrum_thickness", skip_serializing_if = "is_default_audio_spectrum_thickness")]
    pub audio_spectrum_thickness: f32,
    #[serde(default = "default_audio_spectrum_blocks", skip_serializing_if = "is_default_audio_spectrum_blocks")]
    pub audio_spectrum_blocks: f32,
    #[serde(default = "default_audio_spectrum_block_width", skip_serializing_if = "is_default_audio_spectrum_block_width")]
    pub audio_spectrum_block_width: f32,
    #[serde(default = "default_audio_spectrum_block_height", skip_serializing_if = "is_default_audio_spectrum_block_height")]
    pub audio_spectrum_block_height: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub audio_spectrum_edge_only: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub audio_spectrum_line_only: bool,
}


impl ShapeKind {
    pub(crate) fn supports_stroke(self) -> bool {
        !matches!(self, Self::Line | Self::ConcentrationLine | Self::AudioSpectrum)
    }

    pub(crate) fn supports_dimensions(self) -> bool {
        !matches!(self, Self::Line | Self::Background | Self::ConcentrationLine)
    }

    pub(crate) fn supports_round(self) -> bool {
        matches!(self, Self::Rectangle | Self::Triangle | Self::Pentagon | Self::Hexagon | Self::Star)
    }
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            kind: ShapeKind::Rectangle, width: 100.0, height: 100.0, round: 0.0, color_argb: 0xffff_ffff,
            star_inflation: default_star_inflation(), star_round_target: StarRoundTarget::default(),
            arrow_length: default_arrow_length(), arrow_thickness: default_arrow_thickness(),
            arrow_bar_shape: ArrowBarShape::default(), line_thickness: default_line_thickness(),
            line_style: LineStyle::default(),
            concentration: ConcentrationLineStyle::default(),
            stroke_thickness: None,
            show_cut_line: false,
            center_angle: default_center_angle(),
            center_angle_base: 0.0,
            superformula_m: default_superformula_m(),
            superformula_n: default_superformula_n(),
            audio_spectrum_type: AudioSpectrumType::default(),
            audio_spectrum_layout: AudioSpectrumLayout::default(),
            audio_spectrum_direction: AudioSpectrumDirection::default(),
            audio_spectrum_data_type: AudioSpectrumDataType::default(),
            audio_spectrum_channel: AudioSpectrumChannel::default(),
            audio_spectrum_absolute: false,
            audio_spectrum_volume: default_audio_spectrum_volume(),
            audio_spectrum_content_offset: 0.0,
            audio_spectrum_frequency_resolution: default_audio_spectrum_frequency_resolution(),
            audio_spectrum_frequency_range: default_audio_spectrum_frequency_range(),
            audio_spectrum_frequency_position: default_audio_spectrum_frequency_position(),
            audio_spectrum_smooth: default_audio_spectrum_smooth(),
            audio_spectrum_duration: default_audio_spectrum_duration(),
            audio_spectrum_waveform_resolution: default_audio_spectrum_waveform_resolution(),
            audio_spectrum_thickness: default_audio_spectrum_thickness(),
            audio_spectrum_blocks: default_audio_spectrum_blocks(),
            audio_spectrum_block_width: default_audio_spectrum_block_width(),
            audio_spectrum_block_height: default_audio_spectrum_block_height(),
            audio_spectrum_edge_only: false,
            audio_spectrum_line_only: false,
        }
    }
}

impl Shape {
    pub(crate) fn resolved_stroke(self, canvas_width: u32, canvas_height: u32) -> f32 {
        self.stroke_thickness.unwrap_or_else(|| {
            let extent = if self.kind == ShapeKind::Background {
                canvas_width.min(canvas_height) as f32
            } else {
                self.width.min(self.height)
            };
            (extent * 0.5 + 1.).max(4000.)
        })
    }

    pub fn validate(self) -> bool {
        [self.width, self.height].into_iter().all(|v| (0.0..=8192.0).contains(&v))
            && (0.0..=match self.kind {
                ShapeKind::Wedge => 100.,
                ShapeKind::Arrow => 30.,
                ShapeKind::Line => 8192.,
                ShapeKind::Ellipse | ShapeKind::Background | ShapeKind::Fan | ShapeKind::ConcentrationLine => 0.,
                _ => 100_000.,
            }).contains(&self.round)
            && self.stroke_thickness.is_none_or(|n| self.kind.supports_stroke() && (0.0..=100_000.0).contains(&n))
            && if self.kind == ShapeKind::ConcentrationLine {
                self.width == self.height && self.width <= ConcentrationLineStyle::MAX_SIZE && self.concentration.validate()
            } else {
                self.concentration.is_default()
            }
            && if self.kind == ShapeKind::AudioSpectrum {
                self.audio_spectrum_volume.is_finite() && (0.0..=10_000.0).contains(&self.audio_spectrum_volume)
                    && self.audio_spectrum_content_offset.is_finite()
                    && (0.0..=1000.0).contains(&self.audio_spectrum_frequency_resolution)
                    && (0.0..=100.0).contains(&self.audio_spectrum_frequency_range)
                    && (0.0..=100.0).contains(&self.audio_spectrum_frequency_position)
                    && (0.0..=100.0).contains(&self.audio_spectrum_smooth)
                    && (0.0..=10.0).contains(&self.audio_spectrum_duration)
                    && (0.0..=100.0).contains(&self.audio_spectrum_waveform_resolution)
                    && (0.0..=100_000.0).contains(&self.audio_spectrum_thickness)
                    && (1.0..=100_000.0).contains(&self.audio_spectrum_blocks)
                    && (0.0..=100_000.0).contains(&self.audio_spectrum_block_width)
                    && (0.0..=100_000.0).contains(&self.audio_spectrum_block_height)
            } else {
                self.audio_spectrum_type == AudioSpectrumType::Bar
                    && self.audio_spectrum_layout == AudioSpectrumLayout::Linear
                    && self.audio_spectrum_direction == AudioSpectrumDirection::Upward
                    && self.audio_spectrum_data_type == AudioSpectrumDataType::Spectrum
                    && self.audio_spectrum_channel == AudioSpectrumChannel::Both
                    && !self.audio_spectrum_absolute
                    && self.audio_spectrum_volume == default_audio_spectrum_volume()
                    && self.audio_spectrum_content_offset == 0.0
                    && self.audio_spectrum_frequency_resolution == default_audio_spectrum_frequency_resolution()
                    && self.audio_spectrum_frequency_range == default_audio_spectrum_frequency_range()
                    && self.audio_spectrum_frequency_position == default_audio_spectrum_frequency_position()
                    && self.audio_spectrum_smooth == default_audio_spectrum_smooth()
                    && self.audio_spectrum_duration == default_audio_spectrum_duration()
                    && self.audio_spectrum_waveform_resolution == default_audio_spectrum_waveform_resolution()
                    && self.audio_spectrum_thickness == default_audio_spectrum_thickness()
                    && self.audio_spectrum_blocks == default_audio_spectrum_blocks()
                    && self.audio_spectrum_block_width == default_audio_spectrum_block_width()
                    && self.audio_spectrum_block_height == default_audio_spectrum_block_height()
                    && !self.audio_spectrum_edge_only && !self.audio_spectrum_line_only
            }
            && (self.kind != ShapeKind::Background || (self.width == 100.0 && self.height == 100.0))
            && (!self.show_cut_line || matches!(self.kind, ShapeKind::Wedge | ShapeKind::Fan))
            && if self.kind == ShapeKind::Fan {
                (0.0..=360.0).contains(&self.center_angle) && (-100.0..=100.0).contains(&self.center_angle_base)
            } else {
                is_default_center_angle(&self.center_angle) && is_zero(&self.center_angle_base)
            }
            && if self.kind == ShapeKind::Superformula {
                (0.0..=100.0).contains(&self.superformula_m) && (0.0..=100.0).contains(&self.superformula_n)
            } else {
                is_default_superformula_m(&self.superformula_m) && is_default_superformula_n(&self.superformula_n)
            }
            && if self.kind == ShapeKind::Star {
                (0.0..=100.0).contains(&self.star_inflation)
            } else {
                is_default_star_inflation(&self.star_inflation) && is_outer_only(&self.star_round_target)
            }
            && if self.kind == ShapeKind::Arrow {
                (0.0..=100_000.0).contains(&self.arrow_length) && (0.0..=100.0).contains(&self.arrow_thickness)
            } else {
                is_default_arrow_length(&self.arrow_length) && is_default_arrow_thickness(&self.arrow_thickness) && is_triangle_bar(&self.arrow_bar_shape)
            }
            && if self.kind == ShapeKind::Line {
                (0.0..=100_000.0).contains(&self.line_thickness) && self.line_style.validate()
            } else {
                is_default_line_thickness(&self.line_thickness) && self.line_style.is_default()
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipAudio {
    pub volume: f32,
    pub pan: f32,
}

impl Default for ClipAudio {
    fn default() -> Self {
        Self { volume: 100.0, pan: 0.0 }
    }
}

impl ClipAudio {
    pub fn validate(self) -> bool {
        self.volume.is_finite() && (0.0..=10_000.0).contains(&self.volume)
            && self.pan.is_finite() && (-100.0..=100.0).contains(&self.pan)
    }
}

fn is_default_clip_audio(value: &ClipAudio) -> bool {
    *value == ClipAudio::default()
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipEcho {
    pub enabled: bool,
    pub interval: f32,
    pub attenuation: f32,
}

impl Default for ClipEcho {
    fn default() -> Self {
        Self { enabled: false, interval: 0.1, attenuation: 40.0 }
    }
}

impl ClipEcho {
    pub(crate) fn validate(self) -> bool {
        (0.0..=2.0).contains(&self.interval) && (0.0..=90.0).contains(&self.attenuation)
    }

    pub(crate) fn repeats(self) -> u32 {
        if !self.enabled || self.interval <= 0.0 || self.attenuation <= 0.0 {
            0
        } else {
            (0.01_f64.ln() / (f64::from(self.attenuation) / 100.0).ln()).ceil() as u32
        }.min(50)
    }

    pub(crate) fn tail(self) -> f64 {
        f64::from(self.interval) * f64::from(self.repeats())
    }
}

fn is_default_clip_echo(value: &ClipEcho) -> bool {
    *value == ClipEcho::default()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipPlayback {
    pub percent: f32,
    pub preserve_pitch: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub looped: bool,
}

impl Default for ClipPlayback {
    fn default() -> Self {
        Self { percent: 100.0, preserve_pitch: false, looped: false }
    }
}

impl ClipPlayback {
    pub fn rate(self) -> f64 {
        f64::from(self.percent.abs()) / 100.0
    }

    pub fn validate(self) -> bool {
        self.percent == 0. || (0.1..=100_000.).contains(&self.percent.abs())
    }
}

fn is_default_clip_playback(value: &ClipPlayback) -> bool {
    *value == ClipPlayback::default()
}

pub(crate) fn source_frame_offset(frames: u64, playback: ClipPlayback) -> Result<u64, String> {
    let offset = frames as f64 * playback.rate();
    if !offset.is_finite() || offset.fract() != 0.0 || offset >= u64::MAX as f64 {
        return Err("Playback rate produces a non-integral source frame offset".into());
    }
    Ok(offset as u64)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionSide { #[default] Before, After }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum SliceStart {
    #[default]
    Left,
    Right,
    Center,
    Outside,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum SliceDirection {
    Up,
    Down,
    #[default]
    Alternating,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TransitionStyle {
    #[default]
    Fade,
    ColorFade { color_argb: u32, hold: f32 },
    Push { angle: f32 },
    Slide { angle: f32, target: TransitionSide },
    DoubleOpenDoor { angle: f32, target: TransitionSide },
    DoubleSlideDoor { angle: f32, target: TransitionSide },
    ShrinkRotate { angle: f32, fade_start: f32, target: TransitionSide },
    Slice { angle: f32, slices: f32, shift: f32, target: TransitionSide, start: SliceStart, direction: SliceDirection },
    Flip { direction: TurnDirection, fov: f32, fit: f32, shadow: f32 },
    CubeRotation { direction: TurnDirection, fov: f32, fit: f32, shadow: f32 },
    Swap { orbit: SwapOrbit, direction: TurnDirection, radius: f32, fov: f32 },
    RandomLine { vertical: bool, lines: f32, randomness: f32 },
    RuleImage { angle: f32, tolerance: f32, keep_aspect: bool, fixed_scale: bool, reversed: bool },
    Switch,
    Overlay { target: TransitionSide },
    GetUp { base: TurnDirection, target: TransitionSide },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum SwapOrbit { HalfCircle, #[default] FullCircle }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnDirection { Left, Right, Up, Down }

impl TransitionStyle {
    fn is_fade(&self) -> bool { *self == Self::Fade }

    pub(crate) fn angle(self) -> Option<f32> {
        match self {
            Self::Push { angle } | Self::Slide { angle, .. }
            | Self::DoubleOpenDoor { angle, .. } | Self::DoubleSlideDoor { angle, .. }
            | Self::ShrinkRotate { angle, .. } | Self::Slice { angle, .. }
            | Self::RuleImage { angle, .. } => Some(angle),
            Self::Fade | Self::ColorFade { .. } | Self::Flip { .. } | Self::CubeRotation { .. }
            | Self::Swap { .. } | Self::RandomLine { .. } | Self::Switch | Self::Overlay { .. } | Self::GetUp { .. } => None,
        }
    }

    pub(crate) fn angle_mut(&mut self) -> Option<&mut f32> {
        match self {
            Self::Push { angle } | Self::Slide { angle, .. }
            | Self::DoubleOpenDoor { angle, .. } | Self::DoubleSlideDoor { angle, .. }
            | Self::ShrinkRotate { angle, .. } | Self::Slice { angle, .. }
            | Self::RuleImage { angle, .. } => Some(angle),
            Self::Fade | Self::ColorFade { .. } | Self::Flip { .. } | Self::CubeRotation { .. }
            | Self::Swap { .. } | Self::RandomLine { .. } | Self::Switch | Self::Overlay { .. } | Self::GetUp { .. } => None,
        }
    }

    pub(crate) fn valid(self) -> bool {
        match self {
            Self::Fade => true,
            Self::ColorFade { hold, .. } => (0.0..=100.).contains(&hold),
            Self::ShrinkRotate { angle, fade_start, .. } =>
                (-100_000.0..=100_000.).contains(&angle) && (0.0..=100.).contains(&fade_start),
            Self::Slice { angle, slices, shift, .. } =>
                (-100_000.0..=100_000.).contains(&angle) && (1.0..=100.0).contains(&slices)
                    && (0.0..=100_000.0).contains(&shift),
            Self::Flip { fov, fit, shadow, .. } | Self::CubeRotation { fov, fit, shadow, .. } =>
                (0.0..=179.9).contains(&fov) && (0.0..=100.0).contains(&fit)
                    && (0.0..=100.0).contains(&shadow),
            Self::Swap { radius, fov, .. } => (0.0..=100_000.0).contains(&radius) && (0.0..=179.9).contains(&fov),
            Self::RandomLine { lines, randomness, .. } =>
                (1.0..=100_000.0).contains(&lines) && (0.0..=100.0).contains(&randomness),
            Self::RuleImage { angle, tolerance, .. } =>
                (-100_000.0..=100_000.0).contains(&angle) && (-50.0..=450.0).contains(&tolerance),
            Self::Switch | Self::Overlay { .. } | Self::GetUp { .. } => true,
            Self::Push { angle } | Self::Slide { angle, .. }
            | Self::DoubleOpenDoor { angle, .. } | Self::DoubleSlideDoor { angle, .. } =>
                (-100_000.0..=100_000.).contains(&angle),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VoiceFace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) effects: Vec<ClipEffect>,
}

impl VoiceFace {
    pub(crate) fn valid(&self) -> bool {
        self.source.as_ref().is_none_or(|s| !s.trim().is_empty())
            && self.effects.iter().all(|e| !e.is_audio() && e.supports_visual_kind(ClipKind::Image) && e.validate())
    }

    pub(crate) fn edit(self, clip_id: u64) -> EditCommand {
        let face = (self.source.is_some() || !self.effects.is_empty()).then(|| Box::new(self));
        EditCommand::SetVoiceFace { clip_id, face }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionAnchor { Start, End, Ratio }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TimeAnchor {
    Absolute,
    Speech { voice_id: u64, policy: CaptionAnchor, offset: u64, duration: u64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_anchor: Option<CaptionAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) time_anchor: Option<TimeAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) imported_line: Option<Box<crate::vvproj::Origin>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) review: Option<Box<crate::script_list::Review>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) voice: Option<VoiceLine>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) recorded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) voice_face: Option<Box<VoiceFace>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait: Option<PortraitClip>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) manual_pose: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) follow_expressions: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) single_dialogue: bool,
    // Render-only source interval before mouth or face substitution.
    #[serde(skip)]
    pub(crate) portrait_fade_span: Option<(u64, u64)>,
    // A substituted face starts its animation independently of the base's fades.
    #[serde(skip)]
    pub(crate) face_start: Option<u64>,
    pub id: u64,
    pub name: String,
    pub start_frame: u64,
    pub duration_frames: u64,
    pub source: Option<String>,
    /// Scale percentages are relative to the image pixels, not a scene-fitted image.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) native_image_size: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transition: Option<InterpolationMode>,
    #[serde(default, skip_serializing_if = "TransitionStyle::is_fade")]
    pub(crate) transition_style: TransitionStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_rule_file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_angle_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_fade_start_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_slices_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_shift_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_fov_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_radius_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_fit_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_shadow_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_lines_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_randomness_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_tolerance_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) transition_before_effects: Vec<ClipEffect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) transition_after_effects: Vec<ClipEffect>,
    pub kind: ClipKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_item: Option<LayerItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    #[serde(default)]
    pub source_start_frame: u64,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default)]
    pub position_x: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub position_y: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f32,
    #[serde(default)]
    pub scale_keyframes: Vec<Keyframe>,
    #[serde(default)]
    pub position_x_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_y_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub z_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stroke_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub width_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub height_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub center_angle_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub center_angle_base_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superformula_m_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superformula_n_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_path: Option<Box<LinePath>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line_length_rate_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line_dash_offset_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line_thickness_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub round_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dent_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mask_blur_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volume_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pan_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub speed_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub speed_offset: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_reverse: Option<bool>,
    #[serde(default)]
    pub opacity_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) shared_keyframes: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<TextStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_font_size_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_line_height_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_letter_spacing_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_max_width_keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) timer: Option<crate::timer::Timer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decorations: Vec<TextDecoration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<ClipEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) plugin_effect: Option<crate::plugins::Effect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) matte: Option<crate::scene_render::Matte>,
    #[serde(default, skip_serializing_if = "is_default_clip_audio")]
    pub sound: ClipAudio,
    #[serde(default, skip_serializing_if = "is_default_clip_echo")]
    pub echo: ClipEcho,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<u64>,
    /// Zero-based referenced scene index: 0 is this project, 1+ indexes additional_scenes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_ref: Option<usize>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) waveform_enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) preview_locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub clipping: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub always_on_top: bool,
    #[serde(default, skip_serializing_if = "crate::blend::Blend::is_normal")]
    pub(crate) blend: crate::blend::Blend,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_horizontal: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub remark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) item_color: Option<u32>,
    #[serde(default, skip_serializing_if = "ClipFade::is_zero")]
    pub(crate) fade: ClipFade,
    #[serde(default, skip_serializing_if = "is_default_clip_playback")]
    pub playback: ClipPlayback,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub audio_track_index: usize,
    #[serde(default, skip_serializing_if = "ClipDepth::is_default")]
    pub(crate) depth: ClipDepth,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortraitClip {
    pub character: String,
    pub role: PortraitRole,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_when_no_speech: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortraitRole {
    Base,
    Expression,
}

impl Clip {
    pub(crate) fn is_expression(&self) -> bool {
        self.portrait.as_ref().is_some_and(|p| p.role == PortraitRole::Expression)
    }

    fn accepts_portrait(&self, portrait: &PortraitClip) -> bool {
        matches!(self.kind, ClipKind::Image) && self.source.is_some()
            && !portrait.character.trim().is_empty()
            && (portrait.role == PortraitRole::Base || !portrait.hide_when_no_speech)
    }

    pub(crate) fn is_caption(&self) -> bool {
        matches!(self.kind, ClipKind::Text) && self.timer.is_none()
    }

    pub(crate) fn has_text_animation(&self) -> bool {
        !self.text_font_size_keyframes.is_empty() || !self.text_line_height_keyframes.is_empty()
            || !self.text_letter_spacing_keyframes.is_empty() || !self.text_max_width_keyframes.is_empty()
    }

    pub(crate) fn text_style_at(&self, frame: u64) -> Option<TextStyle> {
        let mut style = self.text_style.clone().unwrap_or_default();
        if !self.text_font_size_keyframes.is_empty() {
            style.font_size = TransformProperty::TextSize.clamp(sample_keys(&self.text_font_size_keyframes, frame)).round() as u16;
        }
        if !self.text_line_height_keyframes.is_empty() {
            let percent = sample_keys(&self.text_line_height_keyframes, frame);
            style.line_spacing = ((percent - 100.) * f32::from(style.font_size) / 100.).round() as u16;
        }
        if !self.text_letter_spacing_keyframes.is_empty() {
            style.letter_spacing = f64::from(sample_keys(&self.text_letter_spacing_keyframes, frame));
        }
        if !self.text_max_width_keyframes.is_empty() {
            style.wrap_width = sample_keys(&self.text_max_width_keyframes, frame).round().clamp(0., 100_000.) as u32;
        }
        Some(style)
    }

    fn static_image(&self) -> bool {
        matches!(self.kind, ClipKind::Image) && self.source.is_some() && self.shape.is_none()
            && self.position_x_keyframes.is_empty() && self.position_y_keyframes.is_empty()
            && self.z_keyframes.is_empty() && self.scale_keyframes.is_empty()
    }

    pub fn scene_ref_is_valid(&self) -> bool {
        self.scene_ref.is_none()
            || (matches!(self.kind, ClipKind::Video) && self.source.is_none())
    }

    pub(crate) fn depth_at(&self, frame: u64) -> ClipDepth {
        ClipDepth { z: self.value_at(TransformProperty::PositionZ, frame), ..self.depth }
    }

    pub(crate) fn has_waveform_source(&self) -> bool {
        self.scene_ref.is_some() || self.source.is_some() && matches!(self.kind, ClipKind::Audio | ClipKind::Video)
    }
    pub(crate) fn supports_speed(&self) -> bool {
        self.voice.is_some() || self.scene_ref.is_some() || matches!(self.kind, ClipKind::Audio | ClipKind::Video)
    }


    pub(crate) fn supports_echo(&self) -> bool {
        matches!(self.kind, ClipKind::Video | ClipKind::Audio) && self.transition.is_none() && self.layer_item.is_none()
    }

    pub(crate) fn supports_audio_effects(&self) -> bool {
        matches!(self.layer_item, Some(LayerItem::Group { .. })) || matches!(self.kind, ClipKind::Audio)
            || matches!(self.kind, ClipKind::Video) && (self.source.is_some() || self.scene_ref.is_some())
    }
    pub(crate) fn supports_source_start(&self) -> bool {
        (matches!(self.kind, ClipKind::Video | ClipKind::Audio) && self.source.is_some())
            || (self.scene_ref.is_some() && self.scene_ref_is_valid())
    }

    fn stroke_shape(&self) -> Option<&Shape> {
        self.geometry().filter(|s| s.kind.supports_stroke())
    }

    pub(crate) fn supports_stroke(&self) -> bool {
        self.stroke_shape().is_some()
    }

    pub(crate) fn geometry(&self) -> Option<&Shape> {
        match &self.layer_item {
            Some(LayerItem::Effect { mask, .. }) => Some(mask),
            _ => self.shape.as_ref(),
        }
    }

    pub(crate) fn supports_dimensions(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind.supports_dimensions())
    }

    pub(crate) fn supports_fan(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Fan)
    }
    pub(crate) fn supports_superformula(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Superformula)
    }

    pub(crate) fn supports_line(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Line)
    }

    pub(crate) fn supports_round(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind.supports_round())
    }

    pub(crate) fn supports_dent(&self) -> bool {
        self.geometry().is_some_and(|shape| matches!(shape.kind, ShapeKind::Arrow | ShapeKind::Wedge))
    }

    pub(crate) fn supports_property(&self, property: TransformProperty) -> bool {
        match property {
            TransformProperty::TextSize | TransformProperty::TextHeight | TransformProperty::TextSpacing
            | TransformProperty::TextWidth => self.is_caption(),
            TransformProperty::StrokeThickness => self.supports_stroke(),
            TransformProperty::ShapeWidth | TransformProperty::ShapeHeight => self.supports_dimensions(),
            TransformProperty::CenterAngle | TransformProperty::CenterAngleBase => self.supports_fan(),
            TransformProperty::SuperformulaM | TransformProperty::SuperformulaN => self.supports_superformula(),
            TransformProperty::LineLengthRate | TransformProperty::LineDashOffset | TransformProperty::LineThickness => self.supports_line(),
            TransformProperty::ShapeRound => self.supports_round(),
            TransformProperty::Dent => self.supports_dent(),
            TransformProperty::MaskBlur => matches!(self.layer_item, Some(LayerItem::Effect { .. })),
            TransformProperty::Volume | TransformProperty::Pan => matches!(self.kind, ClipKind::Audio | ClipKind::Video),
            TransformProperty::Speed => self.supports_speed(),
            TransformProperty::TransitionAngle => self.transition.is_some() && self.transition_style.angle().is_some(),
            TransformProperty::TransitionFadeStart => self.transition.is_some() && matches!(self.transition_style, TransitionStyle::ShrinkRotate { .. }),
            TransformProperty::TransitionSlices | TransformProperty::TransitionShift =>
                self.transition.is_some() && matches!(self.transition_style, TransitionStyle::Slice { .. }),
            TransformProperty::TransitionFov =>
                self.transition.is_some() && matches!(self.transition_style,
                    TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. } | TransitionStyle::Swap { .. }),
            TransformProperty::TransitionFit | TransformProperty::TransitionShadow =>
                self.transition.is_some() && matches!(self.transition_style,
                    TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. }),
            TransformProperty::TransitionRadius =>
                self.transition.is_some() && matches!(self.transition_style, TransitionStyle::Swap { .. }),
            TransformProperty::TransitionLines | TransformProperty::TransitionRandomness =>
                self.transition.is_some() && matches!(self.transition_style, TransitionStyle::RandomLine { .. }),
            TransformProperty::TransitionTolerance =>
                self.transition.is_some() && matches!(self.transition_style, TransitionStyle::RuleImage { .. }),
            TransformProperty::PositionZ => true,
            _ => !matches!(self.kind, ClipKind::Audio),
        }
    }

    pub(crate) fn property_range(&self, property: TransformProperty) -> std::ops::RangeInclusive<f32> {
        match property {
            TransformProperty::Dent if self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Arrow) => 0.0..=30.0,
            _ => property.range(),
        }
    }

    fn accepts_property_value(&self, property: TransformProperty, value: f32) -> bool {
        value.is_finite() && self.property_range(property).contains(&value)
    }

    pub(crate) fn geometry_at(&self, frame: u64) -> Option<Shape> {
        let mut shape = *self.geometry()?;
        if !self.round_keyframes.is_empty() {
            shape.round = self.value_at(TransformProperty::ShapeRound, frame);
        } else if !self.dent_keyframes.is_empty() {
            shape.round = self.value_at(TransformProperty::Dent, frame);
        }
        if !self.width_keyframes.is_empty() {
            shape.width = self.value_at(TransformProperty::ShapeWidth, frame);
        }
        if !self.height_keyframes.is_empty() {
            shape.height = self.value_at(TransformProperty::ShapeHeight, frame);
        }
        if !self.center_angle_keyframes.is_empty() {
            shape.center_angle = self.value_at(TransformProperty::CenterAngle, frame);
        }
        if !self.center_angle_base_keyframes.is_empty() {
            shape.center_angle_base = self.value_at(TransformProperty::CenterAngleBase, frame);
        }
        if !self.superformula_m_keyframes.is_empty() {
            shape.superformula_m = self.value_at(TransformProperty::SuperformulaM, frame);
        }
        if !self.superformula_n_keyframes.is_empty() {
            shape.superformula_n = self.value_at(TransformProperty::SuperformulaN, frame);
        }
        if !self.line_length_rate_keyframes.is_empty() {
            shape.line_style.length_rate = self.value_at(TransformProperty::LineLengthRate, frame);
        }
        if !self.line_dash_offset_keyframes.is_empty() {
            shape.line_style.dash_offset = self.value_at(TransformProperty::LineDashOffset, frame);
        }
        if !self.line_thickness_keyframes.is_empty() {
            shape.line_thickness = self.value_at(TransformProperty::LineThickness, frame);
        }
        if !self.stroke_keyframes.is_empty() {
            shape.stroke_thickness = Some(self.value_at(TransformProperty::StrokeThickness, frame));
        }
        Some(shape)
    }

    fn check_property(&self, property: TransformProperty) -> Result<(), String> {
        if self.supports_property(property)
            || matches!(self.kind, ClipKind::Audio)
                && property.is_transform()
                && !property.is_transition_property()
        {
            Ok(())
        } else { Err("このアイテムには指定したプロパティを設定できません。".into()) }
    }

    fn check_shape_animation(&self, kind: Option<ShapeKind>) -> Result<(), String> {
        if !self.stroke_keyframes.is_empty() && !kind.is_some_and(ShapeKind::supports_stroke) {
            return Err("輪郭線のアニメーションを解除してください。".into());
        }
        if (!self.width_keyframes.is_empty() || !self.height_keyframes.is_empty())
            && !kind.is_some_and(ShapeKind::supports_dimensions) {
            return Err("寸法のアニメーションを解除してください。".into());
        }
        if (!self.center_angle_keyframes.is_empty() || !self.center_angle_base_keyframes.is_empty())
            && kind != Some(ShapeKind::Fan) {
            return Err("中心角のアニメーションを解除してください。".into());
        }
        if (!self.superformula_m_keyframes.is_empty() || !self.superformula_n_keyframes.is_empty())
            && kind != Some(ShapeKind::Superformula) {
            return Err("スーパー多角形のアニメーションを解除してください。".into());
        }
        if self.line_path.is_some() && kind != Some(ShapeKind::Line) {
            return Err("線の操作点を解除してください。".into());
        }
        if kind != Some(ShapeKind::Line) && (!self.line_length_rate_keyframes.is_empty()
            || !self.line_dash_offset_keyframes.is_empty() || !self.line_thickness_keyframes.is_empty()) {
            return Err("直線のアニメーションを解除してください。".into());
        }
        if !self.round_keyframes.is_empty() && !kind.is_some_and(ShapeKind::supports_round) {
            return Err("角丸半径のアニメーションを解除してください。".into());
        }
        if !self.dent_keyframes.is_empty() && !(kind == Some(ShapeKind::Wedge)
            || kind == Some(ShapeKind::Arrow) && self.dent_keyframes.iter().all(|k| k.value <= 30.)) {
            return Err("へこみのアニメーションを解除するか、矢印の場合は30%以下にしてください。".into());
        }
        Ok(())
    }

    pub(crate) fn value_at(&self, property: TransformProperty, frame: u64) -> f32 {
        let keys = self.keyframes(property);
        if keys.is_empty() {
            return match property {
                TransformProperty::TextSize => self.text_style.as_ref().map_or(48., |s| f32::from(s.font_size)),
                TransformProperty::TextHeight => self.text_style.as_ref().map_or(100., |s| 100. + 100.*f32::from(s.line_spacing)/f32::from(s.font_size)),
                TransformProperty::TextSpacing => self.text_style.as_ref().map_or(0., |s| s.letter_spacing as f32),
                TransformProperty::TextWidth => self.text_style.as_ref().map_or(0., |s| s.wrap_width as f32),
                TransformProperty::Scale => self.scale,
                TransformProperty::Volume => self.sound.volume,
                TransformProperty::Pan => self.sound.pan,
                TransformProperty::Speed => self.playback.percent,
                TransformProperty::PositionX => self.position_x,
                TransformProperty::PositionY => self.position_y,
                TransformProperty::PositionZ => self.depth.z,
                TransformProperty::Rotation => self.rotation,
                TransformProperty::Opacity => self.opacity,
                TransformProperty::TransitionAngle => self.transition_style.angle().unwrap_or(0.),
                TransformProperty::TransitionFadeStart => match self.transition_style {
                    TransitionStyle::ShrinkRotate { fade_start, .. } => fade_start,
                    _ => 50.,
                },
                TransformProperty::TransitionSlices => match self.transition_style {
                    TransitionStyle::Slice { slices, .. } => slices,
                    _ => 6.,
                },
                TransformProperty::TransitionShift => match self.transition_style {
                    TransitionStyle::Slice { shift, .. } => shift,
                    _ => 0.,
                },
                TransformProperty::TransitionFov => match self.transition_style {
                    TransitionStyle::Flip { fov, .. } | TransitionStyle::CubeRotation { fov, .. }
                    | TransitionStyle::Swap { fov, .. } => fov,
                    _ => 56.738094,
                },
                TransformProperty::TransitionRadius => match self.transition_style {
                    TransitionStyle::Swap { radius, .. } => radius,
                    _ => 100.,
                },
                TransformProperty::TransitionFit => match self.transition_style {
                    TransitionStyle::Flip { fit, .. } | TransitionStyle::CubeRotation { fit, .. } => fit,
                    _ => 100.,
                },
                TransformProperty::TransitionShadow => match self.transition_style {
                    TransitionStyle::Flip { shadow, .. } | TransitionStyle::CubeRotation { shadow, .. } => shadow,
                    _ => 50.,
                },
                TransformProperty::TransitionLines => match self.transition_style {
                    TransitionStyle::RandomLine { lines, .. } => lines,
                    _ => 4000.,
                },
                TransformProperty::TransitionRandomness => match self.transition_style {
                    TransitionStyle::RandomLine { randomness, .. } => randomness,
                    _ => 100.,
                },
                TransformProperty::TransitionTolerance => match self.transition_style {
                    TransitionStyle::RuleImage { tolerance, .. } => tolerance,
                    _ => 3.,
                },
                TransformProperty::StrokeThickness => self.stroke_shape().and_then(|s| s.stroke_thickness).unwrap_or(4000.),
                TransformProperty::ShapeWidth => self.geometry().map_or(100., |shape| shape.width),
                TransformProperty::ShapeHeight => self.geometry().map_or(100., |shape| shape.height),
                TransformProperty::CenterAngle => self.geometry().map_or(270., |shape| shape.center_angle),
                TransformProperty::CenterAngleBase => self.geometry().map_or(0., |shape| shape.center_angle_base),
                TransformProperty::SuperformulaM => self.geometry().map_or(4., |shape| shape.superformula_m),
                TransformProperty::SuperformulaN => self.geometry().map_or(2.5, |shape| shape.superformula_n),
                TransformProperty::LineLengthRate => self.geometry().map_or(100., |shape| shape.line_style.length_rate),
                TransformProperty::LineDashOffset => self.geometry().map_or(0., |shape| shape.line_style.dash_offset),
                TransformProperty::LineThickness => self.geometry().map_or(default_line_thickness(), |shape| shape.line_thickness),
                TransformProperty::ShapeRound | TransformProperty::Dent => self.geometry().map_or(0., |shape| shape.round),
                TransformProperty::MaskBlur => match &self.layer_item {
                    Some(LayerItem::Effect { blur, .. }) => *blur,
                    _ => 0.,
                },
            };
        };
        let value = sample_keys(keys, frame);
        match property {
            TransformProperty::ShapeWidth | TransformProperty::ShapeHeight | TransformProperty::StrokeThickness
            | TransformProperty::CenterAngle | TransformProperty::CenterAngleBase
            | TransformProperty::SuperformulaM | TransformProperty::SuperformulaN
            | TransformProperty::LineLengthRate | TransformProperty::LineDashOffset | TransformProperty::LineThickness
            | TransformProperty::ShapeRound | TransformProperty::MaskBlur
            | TransformProperty::Volume | TransformProperty::Pan | TransformProperty::Speed
            | TransformProperty::TransitionAngle | TransformProperty::TransitionFadeStart
            | TransformProperty::TransitionSlices | TransformProperty::TransitionShift
            | TransformProperty::TransitionFov | TransformProperty::TransitionFit | TransformProperty::TransitionShadow
            | TransformProperty::TransitionRadius | TransformProperty::TransitionLines
            | TransformProperty::TransitionRandomness | TransformProperty::TransitionTolerance => property.clamp(value),
            TransformProperty::Dent => value.clamp(0., *self.property_range(property).end()),
            _ => value,
        }
    }

    pub(crate) fn validate_move(&self, start: u64) -> Result<(), String> {
        let delta = i128::from(start) - i128::from(self.start_frame);
        if start.checked_add(self.duration_frames).is_none()
            || self.animation_frames().any(|key| u64::try_from(i128::from(key) + delta).is_err())
        {
            return Err(format!("Clip {} or its keyframes would exceed the timeline range", self.id));
        }
        Ok(())
    }

    pub(crate) fn move_to(&mut self, start: u64) -> u64 {
        let old = std::mem::replace(&mut self.start_frame, start);
        let delta = i128::from(start) - i128::from(old);
        for key in self.animation_frames_mut() { *key = (i128::from(*key) + delta) as u64; }
        old
    }

    pub(crate) fn effect_stack(&self, side: TransitionSide) -> &Vec<ClipEffect> {
        if self.transition.is_none() { return &self.effects; }
        match side {
            TransitionSide::Before => &self.transition_before_effects,
            TransitionSide::After => &self.transition_after_effects,
        }
    }

    fn effect_stack_mut(&mut self, side: TransitionSide) -> &mut Vec<ClipEffect> {
        if self.transition.is_none() { return &mut self.effects; }
        match side {
            TransitionSide::Before => &mut self.transition_before_effects,
            TransitionSide::After => &mut self.transition_after_effects,
        }
    }

    pub(crate) fn effect_command(&self, side: TransitionSide, effects: Vec<ClipEffect>) -> EditCommand {
        if self.transition.is_some() {
            EditCommand::SetTransitionEffects { clip_id: self.id, side, effects }
        } else {
            EditCommand::SetClipEffects { clip_id: self.id, effects }
        }
    }

    pub(crate) fn all_effects(&self) -> impl Iterator<Item = &ClipEffect> {
        self.effects.iter().chain(&self.transition_before_effects).chain(&self.transition_after_effects)
            .chain(self.voice_face.iter().flat_map(|face| &face.effects))
    }

    pub(crate) fn all_effects_mut(&mut self) -> impl Iterator<Item = &mut ClipEffect> {
        self.effects.iter_mut().chain(&mut self.transition_before_effects).chain(&mut self.transition_after_effects)
            .chain(self.voice_face.iter_mut().flat_map(|face| &mut face.effects))
    }

    pub(crate) fn animation_frames(&self) -> impl Iterator<Item = u64> + '_ {
        self.shared_keyframes.iter().copied().chain(
            TransformProperty::ALL.into_iter().flat_map(|property| self.keyframes(property))
                .chain(self.all_effects().flat_map(ClipEffect::channels).flatten())
                .chain(self.line_path.iter().flat_map(|p| p.channels()).flatten())
                .map(|key| key.frame)
        )
    }

    pub(crate) fn animation_channels_mut(&mut self) -> (&mut Vec<u64>, impl Iterator<Item = &mut Vec<Keyframe>>) {
        let channels = [&mut self.scale_keyframes, &mut self.position_x_keyframes, &mut self.position_y_keyframes,
            &mut self.z_keyframes, &mut self.rotation_keyframes, &mut self.opacity_keyframes, &mut self.stroke_keyframes,
            &mut self.width_keyframes, &mut self.height_keyframes, &mut self.center_angle_keyframes,
            &mut self.center_angle_base_keyframes, &mut self.superformula_m_keyframes,
            &mut self.superformula_n_keyframes, &mut self.line_length_rate_keyframes, &mut self.line_dash_offset_keyframes,
            &mut self.line_thickness_keyframes, &mut self.round_keyframes, &mut self.dent_keyframes,
            &mut self.mask_blur_keyframes, &mut self.volume_keyframes, &mut self.pan_keyframes, &mut self.speed_keyframes,
            &mut self.transition_angle_keyframes, &mut self.transition_fade_start_keyframes,
            &mut self.transition_slices_keyframes, &mut self.transition_shift_keyframes,
            &mut self.transition_fov_keyframes, &mut self.transition_radius_keyframes,
            &mut self.transition_fit_keyframes, &mut self.transition_shadow_keyframes,
            &mut self.transition_lines_keyframes, &mut self.transition_randomness_keyframes,
            &mut self.transition_tolerance_keyframes, &mut self.text_font_size_keyframes,
            &mut self.text_line_height_keyframes, &mut self.text_letter_spacing_keyframes,
            &mut self.text_max_width_keyframes];
        let effects = self.effects.iter_mut().chain(&mut self.transition_before_effects).chain(&mut self.transition_after_effects)
            .chain(self.voice_face.iter_mut().flat_map(|face| &mut face.effects));
        (&mut self.shared_keyframes, channels.into_iter().chain(effects.flat_map(ClipEffect::channels_mut))
            .chain(self.line_path.iter_mut().flat_map(|p| p.channels_mut())))
    }

    pub(crate) fn animation_frames_mut(&mut self) -> impl Iterator<Item = &mut u64> {
        let (shared, channels) = self.animation_channels_mut();
        shared.iter_mut().chain(channels.flatten().map(|key| &mut key.frame))
    }

    pub(crate) fn marker_limits(&self, frame: u64) -> Option<(u64, u64)> {
        let mut min = self.start_frame + 1;
        let mut max = self.start_frame + self.duration_frames - 1;
        if !(min..=max).contains(&frame) { return None; }
        let mut found = false;
        for key in self.animation_frames() {
            match key.cmp(&frame) {
                std::cmp::Ordering::Less => min = min.max(key + 1),
                std::cmp::Ordering::Greater => max = max.min(key - 1),
                std::cmp::Ordering::Equal => found = true,
            }
        }
        found.then_some((min, max))
    }

    pub(crate) fn has_interpolation_bezier(&self) -> bool {
        TransformProperty::ALL.into_iter().map(|p| self.keyframes(p))
            .chain(self.all_effects().flat_map(ClipEffect::channels).map(Vec::as_slice))
            .chain(self.line_path.iter().flat_map(|p| p.channels()).map(Vec::as_slice))
            .any(|keys| interpolation_bezier_segments(keys).is_some())
    }

    pub(crate) fn toggle_transform_frame(&self, frame: u64) -> Option<EditCommand> {
        if frame <= self.start_frame || frame - self.start_frame >= self.duration_frames || self.has_interpolation_bezier() {
            return None;
        }
        let remove = self.animation_frames().any(|key| key == frame);
        let values = TransformProperty::ALL.map(|property| {
            if remove || !self.supports_property(property)
                || self.transition.is_some() && !property.is_transition_property() { return None; }
            let keys = self.keyframes(property);
            if keys.is_empty() && !property.is_transform() { return None; }
            let index = keys.partition_point(|key| key.frame < frame);
            let interpolation = index.checked_sub(1).map_or_else(
                || keys.first().map(|k| k.interpolation).filter(|mode| matches!(mode, InterpolationMode::GlobalEasing(_))).unwrap_or_default(),
                |i| keys[i].interpolation,
            );
            // Inserting a key into periodic motion would restart its phase.
            if interpolation.ignores_markers() { return None; }
            Some((self.value_at(property, frame), interpolation))
        });
        let effects = [&self.effects, &self.transition_before_effects, &self.transition_after_effects]
            .map(|stack| Self::toggle_effect_frame(stack, frame, remove));
        let command = EditCommand::SetTransformFrame { clip_id: self.id, frame, shared: !remove, values, effects };
        if let Some(path) = &self.line_path && path.animated() {
            let mut updated = path.clone();
            for keys in updated.channels_mut() {
                if remove { keys.retain(|key| key.frame != frame); }
                else { crate::item_markers::insert_sampled(keys, frame); }
            }
            if updated != *path {
                return Some(EditCommand::Batch(vec![command, EditCommand::SetLinePath {
                    clip_id: self.id, path: Some(updated),
                }]));
            }
        }
        Some(command)
    }

    fn toggle_effect_frame(stack: &[ClipEffect], frame: u64, remove: bool) -> Option<Vec<ClipEffect>> {
        let mut effects = None;
        for (index, effect) in stack.iter().enumerate() {
            for parameter in 0..effect.channel_count() {
                let keys = effect.channel(parameter);
                let at = keys.partition_point(|key| key.frame < frame);
                if remove {
                    if keys.get(at).is_none_or(|key| key.frame != frame) { continue; }
                } else if at == 0 || at == keys.len()
                    || keys[at - 1].interpolation.ignores_markers() {
                    continue;
                }
                let updated = &mut effects.get_or_insert_with(|| stack.to_vec())[index];
                if remove {
                    updated.remove_channel_key(parameter, at);
                } else {
                    updated.set_channel_key(parameter, frame, sample_keys(keys, frame)
                        .clamp(effect.channel_range(parameter).unwrap().0, effect.channel_range(parameter).unwrap().1));
                }
            }
        }
        effects
    }

    fn auto_fill(&self, property: TransformProperty) -> bool {
        matches!(property, TransformProperty::StrokeThickness)
            && self.geometry().is_some_and(|s| s.stroke_thickness.is_none())
    }

    fn geometry_mut(&mut self) -> &mut Shape {
        match &mut self.layer_item {
            Some(LayerItem::Effect { mask, .. }) => mask,
            _ => self.shape.as_mut().expect("validated shape target"),
        }
    }

    fn replace_transform(&mut self, property: TransformProperty, value: f32) -> f32 {
        use TransformProperty::*;
        if matches!(property, TextSize | TextHeight | TextSpacing | TextWidth) {
            let style = self.text_style.get_or_insert_with(TextStyle::default);
            return match property {
                TextSize => f32::from(std::mem::replace(&mut style.font_size, value.round() as u16)),
                TextSpacing => std::mem::replace(&mut style.letter_spacing, f64::from(value)) as f32,
                TextWidth => std::mem::replace(&mut style.wrap_width, value.round() as u32) as f32,
                TextHeight => {
                    let size = f32::from(style.font_size);
                    let pixels = ((value - 100.) * size / 100.).round() as u16;
                    100. + 100. * f32::from(std::mem::replace(&mut style.line_spacing, pixels)) / size
                }
                _ => unreachable!(),
            };
        }
        std::mem::replace(self.transform_mut(property), value)
    }

    fn transform_mut(&mut self, property: TransformProperty) -> &mut f32 {
        match property {
            TransformProperty::Volume => &mut self.sound.volume,
            TransformProperty::Pan => &mut self.sound.pan,
            TransformProperty::TransitionAngle => self.transition_style.angle_mut().expect("validated transition angle"),
            TransformProperty::TransitionFadeStart => match &mut self.transition_style {
                TransitionStyle::ShrinkRotate { fade_start, .. } => fade_start,
                _ => unreachable!("validated transition fade start"),
            },
            TransformProperty::TransitionSlices => match &mut self.transition_style {
                TransitionStyle::Slice { slices, .. } => slices,
                _ => unreachable!("validated transition slice count"),
            },
            TransformProperty::TransitionShift => match &mut self.transition_style {
                TransitionStyle::Slice { shift, .. } => shift,
                _ => unreachable!("validated transition slice shift"),
            },
            TransformProperty::TransitionFov => match &mut self.transition_style {
                TransitionStyle::Flip { fov, .. } | TransitionStyle::CubeRotation { fov, .. }
                | TransitionStyle::Swap { fov, .. } => fov,
                _ => unreachable!("validated transition field of view"),
            },
            TransformProperty::TransitionRadius => match &mut self.transition_style {
                TransitionStyle::Swap { radius, .. } => radius,
                _ => unreachable!("validated transition radius"),
            },
            TransformProperty::TransitionFit => match &mut self.transition_style {
                TransitionStyle::Flip { fit, .. } | TransitionStyle::CubeRotation { fit, .. } => fit,
                _ => unreachable!("validated transition fit"),
            },
            TransformProperty::TransitionShadow => match &mut self.transition_style {
                TransitionStyle::Flip { shadow, .. } | TransitionStyle::CubeRotation { shadow, .. } => shadow,
                _ => unreachable!("validated transition shadow"),
            },
            TransformProperty::TransitionLines => match &mut self.transition_style {
                TransitionStyle::RandomLine { lines, .. } => lines,
                _ => unreachable!("validated transition lines"),
            },
            TransformProperty::TransitionRandomness => match &mut self.transition_style {
                TransitionStyle::RandomLine { randomness, .. } => randomness,
                _ => unreachable!("validated transition randomness"),
            },
            TransformProperty::TransitionTolerance => match &mut self.transition_style {
                TransitionStyle::RuleImage { tolerance, .. } => tolerance,
                _ => unreachable!("validated transition tolerance"),
            },
            TransformProperty::TextSize | TransformProperty::TextHeight | TransformProperty::TextSpacing
            | TransformProperty::TextWidth => unreachable!("typed caption property"),
            TransformProperty::Speed => &mut self.playback.percent,
            TransformProperty::Scale => &mut self.scale,
            TransformProperty::PositionX => &mut self.position_x,
            TransformProperty::PositionY => &mut self.position_y,
            TransformProperty::PositionZ => &mut self.depth.z,
            TransformProperty::Opacity => &mut self.opacity,
            TransformProperty::Rotation => &mut self.rotation,
            TransformProperty::StrokeThickness => self.geometry_mut().stroke_thickness.get_or_insert(4000.),
            TransformProperty::ShapeWidth => &mut self.geometry_mut().width,
            TransformProperty::ShapeHeight => &mut self.geometry_mut().height,
            TransformProperty::CenterAngle => &mut self.geometry_mut().center_angle,
            TransformProperty::CenterAngleBase => &mut self.geometry_mut().center_angle_base,
            TransformProperty::SuperformulaM => &mut self.geometry_mut().superformula_m,
            TransformProperty::SuperformulaN => &mut self.geometry_mut().superformula_n,
            TransformProperty::LineLengthRate => &mut self.geometry_mut().line_style.length_rate,
            TransformProperty::LineDashOffset => &mut self.geometry_mut().line_style.dash_offset,
            TransformProperty::LineThickness => &mut self.geometry_mut().line_thickness,
            TransformProperty::ShapeRound | TransformProperty::Dent => &mut self.geometry_mut().round,
            TransformProperty::MaskBlur => match &mut self.layer_item {
                Some(LayerItem::Effect { blur, .. }) => blur,
                _ => unreachable!("validated effect item"),
            },
        }
    }

    pub(crate) fn keyframes_mut(&mut self, property: TransformProperty) -> &mut Vec<Keyframe> {
        match property {
            TransformProperty::Scale => &mut self.scale_keyframes,
            TransformProperty::PositionX => &mut self.position_x_keyframes,
            TransformProperty::PositionY => &mut self.position_y_keyframes,
            TransformProperty::PositionZ => &mut self.z_keyframes,
            TransformProperty::Opacity => &mut self.opacity_keyframes,
            TransformProperty::Rotation => &mut self.rotation_keyframes,
            TransformProperty::StrokeThickness => &mut self.stroke_keyframes,
            TransformProperty::ShapeWidth => &mut self.width_keyframes,
            TransformProperty::ShapeHeight => &mut self.height_keyframes,
            TransformProperty::CenterAngle => &mut self.center_angle_keyframes,
            TransformProperty::CenterAngleBase => &mut self.center_angle_base_keyframes,
            TransformProperty::SuperformulaM => &mut self.superformula_m_keyframes,
            TransformProperty::SuperformulaN => &mut self.superformula_n_keyframes,
            TransformProperty::TextSize => &mut self.text_font_size_keyframes,
            TransformProperty::TextHeight => &mut self.text_line_height_keyframes,
            TransformProperty::TextSpacing => &mut self.text_letter_spacing_keyframes,
            TransformProperty::TextWidth => &mut self.text_max_width_keyframes,
            TransformProperty::LineLengthRate => &mut self.line_length_rate_keyframes,
            TransformProperty::LineDashOffset => &mut self.line_dash_offset_keyframes,
            TransformProperty::LineThickness => &mut self.line_thickness_keyframes,
            TransformProperty::ShapeRound => &mut self.round_keyframes,
            TransformProperty::Dent => &mut self.dent_keyframes,
            TransformProperty::MaskBlur => &mut self.mask_blur_keyframes,
            TransformProperty::Volume => &mut self.volume_keyframes,
            TransformProperty::Pan => &mut self.pan_keyframes,
            TransformProperty::Speed => &mut self.speed_keyframes,
            TransformProperty::TransitionAngle => &mut self.transition_angle_keyframes,
            TransformProperty::TransitionFadeStart => &mut self.transition_fade_start_keyframes,
            TransformProperty::TransitionSlices => &mut self.transition_slices_keyframes,
            TransformProperty::TransitionShift => &mut self.transition_shift_keyframes,
            TransformProperty::TransitionFov => &mut self.transition_fov_keyframes,
            TransformProperty::TransitionRadius => &mut self.transition_radius_keyframes,
            TransformProperty::TransitionFit => &mut self.transition_fit_keyframes,
            TransformProperty::TransitionShadow => &mut self.transition_shadow_keyframes,
            TransformProperty::TransitionLines => &mut self.transition_lines_keyframes,
            TransformProperty::TransitionRandomness => &mut self.transition_randomness_keyframes,
            TransformProperty::TransitionTolerance => &mut self.transition_tolerance_keyframes,
        }
    }

    pub(crate) fn keyframes(&self, property: TransformProperty) -> &[Keyframe] {
        match property {
            TransformProperty::Scale => &self.scale_keyframes,
            TransformProperty::PositionX => &self.position_x_keyframes,
            TransformProperty::PositionY => &self.position_y_keyframes,
            TransformProperty::PositionZ => &self.z_keyframes,
            TransformProperty::Opacity => &self.opacity_keyframes,
            TransformProperty::Rotation => &self.rotation_keyframes,
            TransformProperty::StrokeThickness => &self.stroke_keyframes,
            TransformProperty::ShapeWidth => &self.width_keyframes,
            TransformProperty::ShapeHeight => &self.height_keyframes,
            TransformProperty::CenterAngle => &self.center_angle_keyframes,
            TransformProperty::CenterAngleBase => &self.center_angle_base_keyframes,
            TransformProperty::SuperformulaM => &self.superformula_m_keyframes,
            TransformProperty::SuperformulaN => &self.superformula_n_keyframes,
            TransformProperty::TextSize => &self.text_font_size_keyframes,
            TransformProperty::TextHeight => &self.text_line_height_keyframes,
            TransformProperty::TextSpacing => &self.text_letter_spacing_keyframes,
            TransformProperty::TextWidth => &self.text_max_width_keyframes,
            TransformProperty::LineLengthRate => &self.line_length_rate_keyframes,
            TransformProperty::LineDashOffset => &self.line_dash_offset_keyframes,
            TransformProperty::LineThickness => &self.line_thickness_keyframes,
            TransformProperty::ShapeRound => &self.round_keyframes,
            TransformProperty::Dent => &self.dent_keyframes,
            TransformProperty::MaskBlur => &self.mask_blur_keyframes,
            TransformProperty::Volume => &self.volume_keyframes,
            TransformProperty::Pan => &self.pan_keyframes,
            TransformProperty::Speed => &self.speed_keyframes,
            TransformProperty::TransitionAngle => &self.transition_angle_keyframes,
            TransformProperty::TransitionFadeStart => &self.transition_fade_start_keyframes,
            TransformProperty::TransitionSlices => &self.transition_slices_keyframes,
            TransformProperty::TransitionShift => &self.transition_shift_keyframes,
            TransformProperty::TransitionFov => &self.transition_fov_keyframes,
            TransformProperty::TransitionRadius => &self.transition_radius_keyframes,
            TransformProperty::TransitionFit => &self.transition_fit_keyframes,
            TransformProperty::TransitionShadow => &self.transition_shadow_keyframes,
            TransformProperty::TransitionLines => &self.transition_lines_keyframes,
            TransformProperty::TransitionRandomness => &self.transition_randomness_keyframes,
            TransformProperty::TransitionTolerance => &self.transition_tolerance_keyframes,
        }
    }

}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ClipDepth {
    pub(crate) z: f32,
    pub(crate) ordered: bool,
}

impl ClipDepth {
    pub(crate) fn validate(self) -> bool {
        self.z.is_finite() && (-100_000.0..=100_000.0).contains(&self.z)
    }

    pub(crate) fn projection(self) -> Option<f32> {
        (self.z < 1_000.0).then(|| 1.0 / (1.0 - self.z / 1_000.0))
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ClipFade {
    pub(crate) in_seconds: f32,
    pub(crate) out_seconds: f32,
}

impl ClipFade {
    pub(crate) fn validate(&self) -> bool {
        self.in_seconds.is_finite()
            && (0.0..=100_000.0).contains(&self.in_seconds)
            && self.out_seconds.is_finite()
            && (0.0..=100_000.0).contains(&self.out_seconds)
    }

    fn is_zero(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextBorderJoin { #[default] Round, MiterOrBevel }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextShadow { Normal, Light }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TextOuterOutline {
    pub color_argb: u32,
    pub width: u16,
}

impl Default for TextOuterOutline {
    fn default() -> Self { Self { color_argb: 0xff00_0000, width: 3 } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TextDropShadow {
    pub color_argb: u32,
    pub x: i16,
    pub y: i16,
    pub blur: u16,
}

impl Default for TextDropShadow {
    fn default() -> Self { Self { color_argb: 0x9900_0000, x: 4, y: 4, blur: 3 } }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypewriterDirection {
    #[default]
    FromFirst,
    FromLast,
    Random,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TextStyle {
    #[serde(skip_serializing_if = "is_false")]
    pub vertical: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub whole_word: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub trim_end_space: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub split_by_character: bool,
    pub letter_spacing: f64,
    pub display_interval_ms: f64,
    pub hide_interval_ms: f64,
    pub display_direction: TypewriterDirection,
    pub hide_direction: TypewriterDirection,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub font_family: String,
    pub font_size: u16,
    pub fill: u32,
    #[serde(skip_serializing_if = "opaque")]
    pub fill_alpha: u8,
    pub outline: u32,
    pub outline_width: u16,
    #[serde(default, skip_serializing_if = "is_round_join")]
    pub border_join: TextBorderJoin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TextShadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outer_outline: Option<TextOuterOutline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop_shadow: Option<TextDropShadow>,
    pub line_spacing: u16,
    pub alignment: TextAlign,
    pub vertical_alignment: TextVerticalAlign,
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub strikethrough: bool,
    pub wrap_width: u32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            vertical: false,
            whole_word: false,
            trim_end_space: false,
            split_by_character: false,
            letter_spacing: 0.,
            display_interval_ms: 0.,
            hide_interval_ms: 0.,
            display_direction: TypewriterDirection::FromFirst,
            hide_direction: TypewriterDirection::FromFirst,
            font_family: String::new(),
            font_size: 48,
            fill: 0x00ff_ffff,
            fill_alpha: u8::MAX,
            outline: 0,
            outline_width: 0,
            border_join: TextBorderJoin::Round,
            shadow: None,
            outer_outline: None,
            drop_shadow: None,
            line_spacing: 0,
            alignment: TextAlign::Center,
            vertical_alignment: TextVerticalAlign::Center,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            wrap_width: 0,
        }
    }
}

fn is_round_join(join: &TextBorderJoin) -> bool {
    *join == TextBorderJoin::Round
}

fn opaque(alpha: &u8) -> bool {
    *alpha == u8::MAX
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextVerticalAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

pub(crate) fn valid_font_family(name: &str) -> bool {
    name.len() <= 256 && name.trim() == name && !name.chars().any(char::is_control)
}

impl TextStyle {
    pub(crate) const MAX_FONT_SIZE: u16 = 4096;
    pub(crate) const MAX_OUTLINE: u16 = 1024;

    pub(crate) fn has_paint_layers(&self) -> bool {
        self.outer_outline.is_some() || self.drop_shadow.is_some()
    }

    // Layers belong to the glyphs, not the user's independently editable effect stack.
    pub(crate) fn paint_layers(&self, scale: f32) -> Vec<ClipEffect> {
        let mut layers = Vec::with_capacity(usize::from(self.outer_outline.is_some()) + usize::from(self.drop_shadow.is_some()));
        if let Some(edge) = self.outer_outline {
            layers.push(ClipEffect::Outline {
                thickness: f32::from(edge.width) * scale, color_argb: edge.color_argb,
                opacity: 100., x: 0., y: 0., outline_only: false,
            });
        }
        if let Some(shadow) = self.drop_shadow {
            layers.push(ClipEffect::Shadow {
                x: (f32::from(shadow.x) * scale).round(), y: (f32::from(shadow.y) * scale).round(),
                blur: f32::from(shadow.blur) * scale, color_argb: shadow.color_argb, opacity: 100.,
            });
        }
        layers
    }

    pub(crate) fn typewriter(&self) -> bool {
        self.display_interval_ms > 0. || self.hide_interval_ms > 0.
    }

    pub(crate) fn validate(&self) -> bool {
        valid_font_family(&self.font_family)
            && (-100_000.0..=100_000.0).contains(&self.letter_spacing)
            && (0.0..=100_000.0).contains(&self.display_interval_ms)
            && (0.0..=100_000.0).contains(&self.hide_interval_ms)
            && (1..=Self::MAX_FONT_SIZE).contains(&self.font_size)
            && self.fill <= 0x00ff_ffff
            && self.outline <= 0x00ff_ffff
            && self.outline_width <= Self::MAX_OUTLINE
            && (self.shadow.is_none() || self.outline_width == 0)
            && self.outer_outline.is_none_or(|edge| (1..=500).contains(&edge.width))
            && self.drop_shadow.is_none_or(|s| s.x.unsigned_abs() <= 4096 && s.y.unsigned_abs() <= 4096 && s.blur <= 250)
            && self.wrap_width <= 100_000
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkewCenter {
    #[default]
    Center, Top, Bottom, Left, Right, Custom,
}

impl SkewCenter {
    pub const ALL: [Self; 6] = [Self::Center, Self::Top, Self::Bottom, Self::Left, Self::Right, Self::Custom];
    pub const NAMES: [&'static str; 6] = ["Center", "Top", "Bottom", "Left", "Right", "Custom"];

    pub fn name(self) -> &'static str { Self::NAMES[self as usize] }
    pub fn label(self) -> &'static str { ["中央", "上", "下", "左", "右", "指定"][self as usize] }
    pub fn next(self) -> Self { Self::ALL[(self as usize + 1) % Self::ALL.len()] }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MosaicShape {
    Circle, Triangle, #[default] Rectangle, Hexagon, Delaunay, Voronoi,
}

impl MosaicShape {
    pub const ALL: [Self; 6] = [Self::Circle, Self::Triangle, Self::Rectangle, Self::Hexagon, Self::Delaunay, Self::Voronoi];

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub fn name(self) -> &'static str {
        ["Circle", "Triangle", "Rectangle", "Hexagon", "Delaunay", "Voronoi"][self as usize]
    }

    pub fn label(self) -> &'static str {
        ["円形", "三角形", "四角形", "六角形", "ドロネー三角形分割", "ボロノイ分割"][self as usize]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipEffect {
    #[serde(alias = "disabled")]
    Configured {
        effect: Box<ClipEffect>,
        #[serde(default)]
        enabled: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        remark: String,
    },
    Animated { effect: Box<ClipEffect>, channels: Vec<Vec<Keyframe>> },
    Standard(Box<crate::standard::Effect>),
    Grayscale,
    ChromaticAberration { strength: f32 },
    FillForeground { color_argb: u32, opacity: f32, brush_only: bool },
    FillBackground {
        color_argb: u32, opacity: f32, round: f32,
        left: f32, right: f32, top: f32, bottom: f32, background_only: bool,
    },
    Margin { top: f32, bottom: f32, left: f32, right: f32 },
    Skew {
        angle_x: f32, angle_y: f32,
        #[serde(default)] center: SkewCenter,
        #[serde(default)] center_x: f32,
        #[serde(default)] center_y: f32,
    },
    Invert,
    Blur { sigma: f32 },
    Mosaic { size: f32, #[serde(default)] shape: MosaicShape },
    RoundCorner { radius: f32, blur: f32 },
    GaussianBlur { blur: f32, hard_border: bool },
    AnimatedGaussianBlur { keys: Vec<Keyframe>, hard_border: bool },
    ChromaKey { color_argb: u32, tolerance: f32, feather: bool, invert: bool },
    Monocolorization { color_argb: u32, strength: f32, keep_brightness: bool },
    Monaural { ratio: f32 },
    Delay { strength: f32, delay_ms: f32, feedback: f32 },
    Gain { db: f32 },
    LowPass { hz: f32, q: f32 },
    HighPass { hz: f32, q: f32 },
    BandPass { hz: f32, q: f32 },
    Notch { hz: f32, q: f32 },
    Peak { hz: f32, q: f32, db: f32 },
    LowShelf { hz: f32, q: f32, db: f32 },
    HighShelf { hz: f32, q: f32, db: f32 },
    Volume { percent: f32 },
    FlipHorizontal,
    FlipVertical,
    Flip { horizontal: bool, vertical: bool },
    Brightness { amount: f32 },
    FadeIn { seconds: f32 },
    FadeOut { seconds: f32 },
    Saturation { amount: f32 },
    Pan { amount: f32 },
    Crop {
        left: f32,
        right: f32,
        top: f32,
        bottom: f32,
        #[serde(default = "default_crop_center")]
        center: bool,
    },
    Gamma { gamma: f32, red: f32, green: f32, blue: f32 },
    Sharpen { sharpness: f32, threshold: f32 },
    Opacity { percent: f32, absolute: bool },
    AnimatedOpacity { keys: Vec<Keyframe>, absolute: bool },
    Exposure { percent: f32 },
    Sepia { strength: f32, intensity: f32 },
    LinearTransfer { slope: [f32; 4], intercept: [f32; 4] },
    Posterize { red: f32, green: f32, blue: f32 },
    Outline {
        color_argb: u32, thickness: f32, opacity: f32,
        #[serde(default, skip_serializing_if = "is_zero")]
        x: f32,
        #[serde(default, skip_serializing_if = "is_zero")]
        y: f32,
        outline_only: bool,
    },
    Binarization { threshold: f32, inverted: bool, keep_color: bool },
    Bloom { strength: f32, threshold: f32, blur: f32, fixed_size: bool, colorize: bool, color_argb: u32 },
    Tint { color_argb: u32 },
    Shadow { color_argb: u32, x: f32, y: f32, opacity: f32, blur: f32 },
    PreviewOnly { playing: bool, paused: bool },
    AudioFade { seconds: f32, volume: f32, fade_in: bool, fade_out: bool, easing: FadeEasing, mode: FadeMode },
    Tremolo { strength: f32, hz: f32, depth: f32, index: f32 },
    Vibrato { strength: f32, hz: f32, width_ms: f32 },
    BitCrusher { strength: f32, bits: u8 },
    Distortion { strength: f32, input_db: f32, output_db: f32, mode: DistortionMode },
    Compressor { ratio: f32, threshold_db: f32, makeup_gain_db: f32, attack: f32, release: f32, min_amplitude_db: f32 },
    Limiter { ratio: f32, threshold_db: f32, makeup_gain_db: f32, attack: f32, release: f32, min_amplitude_db: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistortionMode {
    SoftClipping,
    HardClipping,
    Exponential,
    FullWaveRectify,
    HalfWaveRectify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FadeEasing {
    Linear, Sine, Quad, Cubic, Quart, Quint, Expo, Circ, Back, Elastic, Bounce, Jump,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FadeMode {
    In, Out, InOut, OutIn,
}

impl ClipEffect {
    pub(crate) fn base(&self) -> &Self {
        match self {
            Self::Configured { effect, .. } | Self::Animated { effect, .. } => effect.base(),
            _ => self,
        }
    }

    pub(crate) fn base_mut(&mut self) -> &mut Self {
        match self {
            Self::Configured { effect, .. } | Self::Animated { effect, .. } => effect.base_mut(),
            _ => self,
        }
    }

    pub(crate) fn channel(&self, parameter: usize) -> &[Keyframe] {
        match self {
            Self::Configured { effect, .. } => effect.channel(parameter),
            Self::Animated { channels, .. } => channels.get(parameter).map_or(&[], Vec::as_slice),
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } if parameter == 0 => keys,
            _ => &[],
        }
    }

    pub(crate) fn channel_range(&self, parameter: usize) -> Option<(f32, f32)> {
        let effect = self.base();
        Some(match (effect, parameter) {
            (Self::Standard(e), i) => {
                let p = e.param(i)?;
                if p.kind != crate::standard::Kind::Animated { return None; }
                (p.min,p.max)
            }
            (Self::Gamma { .. }, 0..=3) => (0.01, 10.),
            (Self::Volume { .. }, 0) => (0., 10_000.),
            (Self::Pan { .. }, 0) => (-1., 1.),
            (Self::Gain { .. }, 0) => (-60., 60.),
            (Self::ChromaticAberration { .. } | Self::FillForeground { .. } | Self::FillBackground { .. }, 0) => (0., 100.),
            (Self::FillBackground { .. }, 1) => (0., 100_000.),
            (Self::FillBackground { .. }, 2..=5) => (-100_000., 100_000.),
            (Self::Posterize { .. }, 0..=2) => (2., 16.),
            (Self::LinearTransfer { .. }, 0..=7) => (-100_000., 100_000.),
            (Self::RoundCorner { .. }, 0) => (0., 250.),
            (Self::RoundCorner { .. }, 1) => (0., 100.),
            (Self::Shadow { .. }, 0 | 1) => (-100_000., 100_000.),
            (Self::Shadow { .. }, 2) => (0., 100.),
            (Self::Shadow { .. }, 3) => (0., 250.),
            (Self::Bloom { .. }, 0) => (0., 100_000.),
            (Self::Bloom { .. }, 1) => (0., 100.),
            (Self::Bloom { .. }, 2) => (0., 250.),
            (Self::Outline { .. }, 0) => (0., 500.),
            (Self::Outline { .. }, 1) => (0., 100.),
            (Self::Outline { .. }, 2 | 3) => (-100_000., 100_000.),
            (Self::Mosaic { .. }, 0) => (0., 2000.),
            (Self::Crop { .. } | Self::Margin { .. }, 0..=3) => (0., 100_000.),
            (Self::Skew { .. }, 0..=3) => (-100_000., 100_000.),
            (Self::Exposure { .. }, 0) => (-200., 200.),
            (Self::Monocolorization { .. }, 0) => (0., 100.),
            (Self::ChromaKey { .. }, 0) => (0., 100.),
            (Self::Sepia { .. }, 0 | 1) => (0., 100.),
            (Self::Binarization { .. }, 0) => (0., 100.),
            (Self::Sharpen { .. }, 0) => (0., 10.),
            (Self::Sharpen { .. }, 1) => (0., 100.),
            (Self::Brightness { .. } | Self::Saturation { .. }, 0) => (-1., 1.),
            (Self::Opacity { .. } | Self::AnimatedOpacity { .. }, 0) => (0., 100.),
            (Self::Blur { .. } | Self::GaussianBlur { .. } | Self::AnimatedGaussianBlur { .. }, 0) => (0., 250.),
            _ => return None,
        })
    }

    fn channel_count(&self) -> usize {
        if let Self::Standard(e) = self.base() { return e.values.len(); }
        (0..).take_while(|&p| self.channel_range(p).is_some()).count()
    }

    pub(crate) fn set_channel(&mut self, parameter: usize, keys: Vec<Keyframe>) {
        let effect = self.configured_mut();
        match effect {
            Self::Opacity { absolute, .. } if !keys.is_empty() =>
                *effect = Self::AnimatedOpacity { absolute: *absolute, keys },
            Self::GaussianBlur { hard_border, .. } if !keys.is_empty() =>
                *effect = Self::AnimatedGaussianBlur { hard_border: *hard_border, keys },
            Self::AnimatedOpacity { keys: old, absolute } if keys.is_empty() =>
                *effect = Self::Opacity { percent: old[0].value, absolute: *absolute },
            Self::AnimatedGaussianBlur { keys: old, hard_border } if keys.is_empty() =>
                *effect = Self::GaussianBlur { blur: old[0].value, hard_border: *hard_border },
            Self::AnimatedOpacity { keys: old, .. } | Self::AnimatedGaussianBlur { keys: old, .. } => *old = keys,
            Self::Animated { channels, .. } => {
                channels[parameter] = keys;
                if channels.iter().all(Vec::is_empty) {
                    let Self::Animated { effect: base, .. } = std::mem::replace(effect, Self::Grayscale) else { unreachable!() };
                    *effect = *base;
                }
            }
            _ if !keys.is_empty() => {
                let mut channels = vec![Vec::new(); effect.channel_count()];
                channels[parameter] = keys;
                let base = std::mem::replace(effect, Self::Grayscale);
                *effect = Self::Animated { effect: Box::new(base), channels };
            }
            _ => {}
        }
    }

    pub(crate) fn set_channel_key(&mut self, parameter: usize, frame: u64, value: f32) {
        let keys = &mut self.channels_mut()[parameter];
        match keys.binary_search_by_key(&frame, |key| key.frame) {
            Ok(index) => keys[index].value = value,
            Err(index) => {
                let interpolation = keys[index.saturating_sub(1)].interpolation;
                keys.insert(index, Keyframe { frame, value, interpolation });
            }
        }
    }

    pub(crate) fn remove_channel_key(&mut self, parameter: usize, index: usize) {
        let keys = &mut self.channels_mut()[parameter];
        keys.remove(index);
        if keys.len() == 1 {
            let value = keys[0].value;
            self.freeze_channel(parameter, value);
        }
    }

    pub(crate) fn freeze_channel(&mut self, p: usize, value: f32) {
        self.set_channel(p, Vec::new());
        let field = match self.base_mut() {
            Self::Standard(e) => &mut e.values[p],
            Self::Opacity { percent, .. } | Self::Exposure { percent } | Self::Volume { percent } => percent,
            Self::Gain { db } => db,
            Self::Pan { amount } => amount,
            Self::ChromaticAberration { strength } => strength,
            Self::FillForeground { opacity, .. } => opacity,
            Self::FillBackground { opacity, round, left, right, top, bottom, .. } =>
                [opacity, round, left, right, top, bottom].into_iter().nth(p).unwrap(),
            Self::GaussianBlur { blur, .. } => blur,
            Self::Blur { sigma } => sigma,
            Self::Brightness { amount } | Self::Saturation { amount } => amount,
            Self::Monocolorization { strength, .. } => strength,
            Self::ChromaKey { tolerance, .. } => tolerance,
            Self::Binarization { threshold, .. } => threshold,
            Self::Mosaic { size, .. } => size,
            Self::Skew { angle_x, angle_y, center_x, center_y, .. } =>
                [angle_x, angle_y, center_x, center_y].into_iter().nth(p).unwrap(),
            Self::Crop { left, right, top, bottom, .. } | Self::Margin { left, right, top, bottom } =>
                [left, right, top, bottom].into_iter().nth(p).unwrap(),
            Self::RoundCorner { radius, blur } => [radius, blur].into_iter().nth(p).unwrap(),
            Self::Outline { thickness, opacity, x, y, .. } => [thickness, opacity, x, y].into_iter().nth(p).unwrap(),
            Self::Sharpen { sharpness, threshold } => [sharpness, threshold].into_iter().nth(p).unwrap(),
            Self::Sepia { strength, intensity } => [strength, intensity].into_iter().nth(p).unwrap(),
            Self::Bloom { strength, threshold, blur, .. } => [strength, threshold, blur].into_iter().nth(p).unwrap(),
            Self::Shadow { x, y, opacity, blur, .. } => [x, y, opacity, blur].into_iter().nth(p).unwrap(),
            Self::Gamma { gamma, red, green, blue } => [gamma, red, green, blue].into_iter().nth(p).unwrap(),
            Self::Posterize { red, green, blue } => [red, green, blue].into_iter().nth(p).unwrap(),
            Self::LinearTransfer { slope, intercept } => slope.iter_mut().chain(intercept).nth(p).unwrap(),
            _ => unreachable!("only numeric animation channels can be frozen"),
        };
        *field = value;
    }

    pub(crate) fn configured_mut(&mut self) -> &mut Self {
        match self { Self::Configured { effect, .. } => effect, _ => self }
    }

    pub(crate) fn keys(&self) -> &[Keyframe] {
        match self.configured() {
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } => keys,
            Self::Animated { channels, .. } => channels.iter().find(|channel| !channel.is_empty()).map_or(&[], Vec::as_slice),
            _ => &[],
        }
    }

    pub(crate) fn channels(&self) -> &[Vec<Keyframe>] {
        match self.configured() {
            Self::Animated { channels, .. } => channels,
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } => std::slice::from_ref(keys),
            _ => &[],
        }
    }

    pub(crate) fn channels_mut(&mut self) -> &mut [Vec<Keyframe>] {
        match self.configured_mut() {
            Self::Animated { channels, .. } => channels,
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } => std::slice::from_mut(keys),
            _ => &mut [],
        }
    }

    pub(crate) fn configured(&self) -> &Self {
        match self { Self::Configured { effect, .. } => effect, _ => self }
    }

    pub(crate) fn enabled(&self) -> bool {
        !matches!(self, Self::Configured { enabled: false, .. })
    }

    pub(crate) fn active(&self) -> Option<&Self> {
        self.enabled().then(|| self.configured())
    }

    pub(crate) fn remark(&self) -> &str {
        match self { Self::Configured { remark, .. } => remark, _ => "" }
    }

    pub(crate) fn with_options(self, enabled: bool, remark: String) -> Self {
        if enabled && remark.is_empty() { self } else { Self::Configured { effect: Box::new(self), enabled, remark } }
    }

    pub(crate) fn supports_visual_kind(&self, kind: ClipKind) -> bool {
        match kind {
            ClipKind::Audio => false,
            // Text is rasterized on a canvas-sized plane, not a tight object rectangle.
            ClipKind::Text => match self.base() {
                Self::LinearTransfer { intercept, .. } => intercept[3] <= 0.0 && self.channel(7).iter().all(|k| k.value <= 0.),
                _ => true,
            },
            _ => true,
        }
    }

    pub(super) fn validate(&self) -> bool {
        let valid_band = |hz: f32, q: f32| {
            (0.0 < hz && hz < crate::audio::MIX_RATE as f32 / 2.0) && (0.001..=1000.0).contains(&q)
        };
        match self {
            Self::Configured { effect, .. } => !matches!(**effect, Self::Configured { .. }) && effect.validate(),
            Self::Standard(e) => e.valid(),
            Self::Crop { left, right, top, bottom, .. } | Self::Margin { top, bottom, left, right } =>
                [left, right, top, bottom].into_iter().all(|value| (0.0..=100_000.0).contains(value)),
            Self::Skew { angle_x, angle_y, center_x, center_y, .. } =>
                [angle_x, angle_y, center_x, center_y].into_iter().all(|value| (-100_000.0..=100_000.0).contains(value)),
            Self::Grayscale | Self::Invert | Self::FlipHorizontal | Self::FlipVertical
            | Self::Flip { .. } | Self::PreviewOnly { .. } => true,
            Self::Mosaic { size, .. } => (0.0..=2000.0).contains(size),
            Self::RoundCorner { radius, blur } => (0.0..=250.0).contains(radius) && (0.0..=100.0).contains(blur),
            Self::Blur { sigma: blur } | Self::GaussianBlur { blur, .. } => (0.0..=250.0).contains(blur),
            Self::ChromaKey { tolerance, .. } => (0.0..=100.0).contains(tolerance),
            Self::Monocolorization { strength, .. } | Self::ChromaticAberration { strength }
            | Self::FillForeground { opacity: strength, .. } => (0.0..=100.0).contains(strength),
            Self::FillBackground { opacity, round, left, right, top, bottom, .. } =>
                (0.0..=100.0).contains(opacity) && (0.0..=100_000.0).contains(round)
                    && [left, right, top, bottom].into_iter().all(|v| (-100_000.0..=100_000.0).contains(v)),
            Self::Monaural { ratio } => (-100.0..=100.0).contains(ratio),
            Self::Delay { strength, delay_ms, feedback } => (0.0..=100.0).contains(strength)
                && (0.0..=100_000.0).contains(delay_ms) && (0.0..=100.0).contains(feedback),
            Self::Gain { db } => (-60.0..=60.0).contains(db),
            Self::LowPass { hz, q } | Self::HighPass { hz, q }
            | Self::BandPass { hz, q } | Self::Notch { hz, q } =>
                valid_band(*hz, *q),
            Self::Peak { hz, q, db } => valid_band(*hz, *q) && (0.0..=60.0).contains(db),
            Self::LowShelf { hz, q, db } | Self::HighShelf { hz, q, db } => {
                if !valid_band(*hz, *q) || !(0.0..=60.0).contains(db) { return false; }
                // YMM4 uses Q as shelf slope. Alpha must be real and
                // positive to avoid an undamped pole pair.
                let gain = 10.0_f64.powf(f64::from(*db) / 40.0);
                (gain + gain.recip()) * (f64::from(*q).recip() - 1.0) + 2.0 > 0.0
            }
            Self::Volume { percent } => percent.is_finite() && (0.0..=10_000.0).contains(percent),
            Self::Brightness { amount } | Self::Saturation { amount } | Self::Pan { amount } =>
                amount.is_finite() && (-1.0..=1.0).contains(amount),
            Self::Gamma { gamma, red, green, blue } =>
                [gamma, red, green, blue].into_iter().all(|value| (0.01..=10.0).contains(value)),
            Self::Sharpen { sharpness, threshold } =>
                (0.0..=10.0).contains(sharpness) && (0.0..=100.0).contains(threshold),
            Self::Opacity { percent, .. } => (0.0..=100.0).contains(percent),
            Self::Animated { effect, channels } => {
                !matches!(**effect, Self::Configured { .. } | Self::Animated { .. } | Self::Opacity { .. }
                    | Self::GaussianBlur { .. } | Self::AnimatedOpacity { .. } | Self::AnimatedGaussianBlur { .. })
                    && channels.iter().any(|keys| !keys.is_empty())
                    && channels.len() == effect.channel_count()
                    && channels.iter().enumerate().all(|(parameter, keys)| {
                        match effect.channel_range(parameter) {
                            None => keys.is_empty(),
                            Some((min, max)) => keys.len() != 1 && keys.windows(2).all(|pair| pair[0].frame < pair[1].frame)
                                && valid_channel_modes(keys)
                                && keys.iter().all(|key| key.value.is_finite() && (min..=max).contains(&key.value)
                                    && key.interpolation.valid()),
                        }
                    })
                    && effect.validate()
            }
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } => keys.len() >= 2
                && valid_channel_modes(keys)
                && keys.windows(2).all(|pair| pair[0].frame < pair[1].frame)
                && keys.iter().all(|key| (0.0..=self.channel_range(0).unwrap().1).contains(&key.value) && key.interpolation.valid()),
            Self::Exposure { percent } => (-200.0..=200.0).contains(percent),
            Self::Sepia { strength, intensity } =>
                [strength, intensity].into_iter().all(|value| (0.0..=100.0).contains(value)),
            Self::LinearTransfer { slope, intercept } =>
                slope.iter().chain(intercept).all(|value| (-100_000.0..=100_000.0).contains(value)),
            Self::Posterize { red, green, blue } =>
                [red, green, blue].into_iter().all(|value| (2.0..=16.0).contains(value)),
            Self::Outline { thickness, opacity, x, y, .. } =>
                (0.0..=500.0).contains(thickness) && (0.0..=100.0).contains(opacity)
                    && (-100_000.0..=100_000.0).contains(x) && (-100_000.0..=100_000.0).contains(y),
            Self::Binarization { threshold, .. } => (0.0..=100.0).contains(threshold),
            Self::Bloom { strength, threshold, blur, .. } => (0.0..=100_000.).contains(strength)
                && (0.0..=100.).contains(threshold) && (0.0..=250.).contains(blur),
            Self::Tint { .. } => true,
            Self::Shadow { x, y, opacity, blur, .. } =>
                (-100_000.0..=100_000.0).contains(x) && (-100_000.0..=100_000.0).contains(y)
                    && (0.0..=100.0).contains(opacity) && (0.0..=250.0).contains(blur),
            Self::AudioFade { seconds, volume, .. } =>
                (0.0..=100_000.0).contains(seconds) && (0.0..=10_000.0).contains(volume),
            Self::Tremolo { strength, hz, depth, index } =>
                (0.0..=100.0).contains(strength) && (0.0..=192_000.0).contains(hz)
                    && (0.0..=100.0).contains(depth) && (0.0..=10.0).contains(index),
            // ponytail: cap at FFmpeg's 1s vibrato depth; use a custom delay line if YMM's wider range is needed.
            Self::Vibrato { strength, hz, width_ms } =>
                (0.0..=100.0).contains(strength) && (0.0..=100.0).contains(hz)
                    && (0.0..=1_000.0).contains(width_ms),
            Self::BitCrusher { strength, bits } =>
                (0.0..=100.0).contains(strength) && (1..=32).contains(bits),
            Self::Distortion { strength, input_db, output_db, .. } =>
                (0.0..=100.0).contains(strength)
                    && (-60.0..=60.0).contains(input_db) && (-60.0..=60.0).contains(output_db),
            Self::Compressor { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db } =>
                (0.0..=32.0).contains(ratio) && (-60.0..=0.0).contains(threshold_db)
                    && (-80.0..=80.0).contains(makeup_gain_db) && (0.01..=5.0).contains(attack)
                    && (0.12..=30.0).contains(release) && (-100_000.0..=0.0).contains(min_amplitude_db),
            Self::Limiter { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db } =>
                (0.0..=32.0).contains(ratio) && (-60.0..=0.0).contains(threshold_db)
                    && (-80.0..=80.0).contains(makeup_gain_db) && (0.01..=5.0).contains(attack)
                    && (0.12..=30.0).contains(release) && (-100_000.0..=0.0).contains(min_amplitude_db),
            Self::FadeIn { seconds } | Self::FadeOut { seconds } => {
                seconds.is_finite() && (0.0..=60.0).contains(seconds) && *seconds > 0.0
            }
        }
    }

    pub(crate) fn is_audio(&self) -> bool {
        if let Self::Standard(e) = self.base() { return e.entry.audio(); }
        matches!(self.base(), Self::Volume { .. } | Self::Gain { .. } | Self::Pan { .. }
            | Self::FadeIn { .. } | Self::FadeOut { .. } | Self::LowPass { .. } | Self::HighPass { .. }
            | Self::BandPass { .. } | Self::Notch { .. } | Self::Peak { .. }
            | Self::LowShelf { .. } | Self::HighShelf { .. } | Self::AudioFade { .. }
            | Self::Monaural { .. } | Self::Delay { .. }
            | Self::Tremolo { .. } | Self::Vibrato { .. } | Self::BitCrusher { .. }
            | Self::Distortion { .. } | Self::Compressor { .. } | Self::Limiter { .. })
    }

    pub(crate) fn needs_stereo(&self) -> bool {
        self.active().is_some_and(|effect| match effect.base() {
            Self::Monaural { .. } => true,
            Self::Standard(e) => e.entry.audio(),
            Self::Pan { amount } => *amount != 0.0 || !effect.channel(0).is_empty(),
            _ => false,
        })
    }
}


#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterpolationMode {
    #[default]
    Linear,
    Velocity,
    Repeat(f64), // one cycle in frames, zero alternates each frame
    Random(f64, u32), // interval in frames, stable per-channel seed
    Bezier([f32; 4]),
    // YMM4 stores a single timing curve independent of the value markers.
    // Its segments occupy the key prefix; controls are native relative offsets.
    InterpolationBezier { x: f32, y: f32, controls: [f32; 4] },
    Spline,
    Step,
    Smoothstep,
    SineIn,
    SineOut,
    SineInOut,
    SineOutIn,
    Acceleration,
    Power(Degree, FadeMode),
    Circ(FadeMode),
    Expo(FadeMode),
    Back(FadeMode),
    Elastic(FadeMode),
    Bounce(FadeMode),
    Jump(FadeMode), // EasingType only; YMM4 has no corresponding AnimationType.
    GlobalEasing(u16), // Native *_Int: ease time once, then interpolate the full array of values.
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Degree { Quad = 2, Cubic, Quart, Quint }

#[derive(Clone, Copy)]
pub(crate) enum Motion { Velocity, Repeat, Random }

pub(crate) fn random_seed(clip_id: u64, channel: usize) -> u32 {
    1 + ((clip_id % 65535 * 7919 + channel as u64 % 65535 * 104729) % 65535) as u32
}

fn random_ratio(offset: u64, period: f64, seed: u32) -> f32 {
    // Stateless so seeking, preview and FFmpeg renders agree regardless of render order.
    let point = |i: f64| {
        let n = ((i + f64::from(seed)) * 12.9898).sin() * 43758.5453;
        n - n.floor()
    };
    if period == 0. { return point(offset as f64) as f32; }
    let position = offset as f64 / period;
    let i = position.floor();
    let t = position - i;
    let (a, b, c, d) = (point(i - 1.), point(i), point(i + 1.), point(i + 2.));
    (b + 0.5 * t * (c - a + t * (2.*a - 5.*b + 4.*c - d + t * (3.*(b - c) + d - a)))) as f32
}

impl InterpolationMode {
    pub(crate) fn is_transition_easing(self) -> bool {
        matches!(self, Self::Linear | Self::Jump(_)) || Self::EASINGS.iter().any(|entry| entry.0 == self && entry.1 >= 10001)
    }

    pub(crate) fn global_curve(self) -> Option<Self> {
        let Self::GlobalEasing(id) = self else { return None };
        Self::EASINGS.iter().find(|entry| entry.1 >= 10001 && entry.1 + 4 == u64::from(id)).map(|entry| entry.0)
    }

    pub(crate) fn item_wide(self) -> bool {
        matches!(self, Self::Velocity | Self::Repeat(_) | Self::Random(..) | Self::InterpolationBezier { .. } | Self::GlobalEasing(_))
    }

    pub(crate) fn ignores_markers(self) -> bool {
        self.item_wide() && !matches!(self, Self::GlobalEasing(_))
    }

    pub(crate) fn valid(self) -> bool {
        match self {
            Self::Jump(_) => false,
            Self::GlobalEasing(_) => self.global_curve().is_some(),
            Self::Random(period, seed) => (1..=65535).contains(&seed) && period.is_finite()
                && (period == 0. || period >= 1e-9),
            Self::Repeat(period) => period.is_finite() && period >= 0.,
            Self::InterpolationBezier { x, y, controls } => x > 0. && x <= 1. && y.is_finite()
                && controls.into_iter().all(f32::is_finite),
            Self::Bezier([x1, y1, x2, y2]) => [x1, x2].iter().all(|x| (0.0..=1.0).contains(x))
                && [y1, y2].iter().all(|y| (-10.0..=10.0).contains(y)),
            _ => true,
        }
    }

    pub(crate) fn value_at(self, x: f32) -> f32 {
        if x == 0.0 || x == 1.0 { return x; }
        match self {
            Self::Linear | Self::Velocity | Self::InterpolationBezier { .. } => x,
            Self::GlobalEasing(_) => self.global_curve().unwrap().value_at(x),
            Self::Step | Self::Repeat(_) | Self::Random(..) | Self::Spline => unreachable!("motion needs the surrounding keys"),
            Self::Bezier([x1, y1, x2, y2]) => {
                let (x1, y1, x2, y2) = (f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2));
                let (a, b, c) = (1. + 3. * (x1 - x2), 3. * (x2 - 2. * x1), 3. * x1);
                let mut t = f64::from(x);
                for _ in 0..5 {
                    let slope = (3. * a * t + 2. * b) * t + c;
                    if slope.abs() < 1e-6 { break; }
                    let error = ((a * t + b) * t + c) * t - f64::from(x);
                    t = (t - error / slope).clamp(0., 1.);
                }
                let s = 1. - t;
                (t * (3. * s * (s * y1 + t * y2) + t * t)) as f32
            }
            Self::Smoothstep => x * x * (3.0 - 2.0 * x),
            Self::SineIn => (1.0 - (std::f64::consts::FRAC_PI_2 * f64::from(x)).cos()) as f32,
            Self::SineOut => (std::f64::consts::FRAC_PI_2 * f64::from(x)).sin() as f32,
            Self::SineInOut | Self::Acceleration =>
                ((1.0 - (std::f64::consts::PI * f64::from(x)).cos()) * 0.5) as f32,
            Self::SineOutIn => {
                let half = ((std::f64::consts::PI * f64::from(x)).sin() * 0.5) as f32;
                if x < 0.5 { half } else { 1.0 - half }
            }
            Self::Power(degree, mode) => apply_fade_mode(x, mode, |x| x.powi(degree as i32)),
            Self::Circ(mode) => apply_fade_mode(x, mode, |x| 1.0 - (1.0 - x * x).sqrt()),
            Self::Expo(mode) => apply_fade_mode(x, mode, |x| {
                if x == 0.0 { 0.0 } else { 2.0_f32.powf(10.0 * x - 10.0) }
            }),
            Self::Back(mode) => apply_fade_mode(x, mode, |x| {
                let c = 1.70158;
                (c + 1.0) * x * x * x - c * x * x
            }),
            Self::Elastic(mode) => apply_fade_mode(x, mode, |x| {
                let x = f64::from(x);
                (x * x * (((56.0 * x - 105.0) * x + 60.0) * x - 10.0)) as f32
            }),
            Self::Bounce(mode) => apply_fade_mode(x, mode, |x| 1.0 - bounce_out(1.0 - x)),
            Self::Jump(mode) => match mode {
                FadeMode::In => 0.,
                FadeMode::Out => 1.,
                FadeMode::InOut => if x < 0.5 { 0. } else { 1. },
                FadeMode::OutIn => 0.5,
            },
        }
    }

    pub(crate) fn uses_neighbors(self) -> bool {
        matches!(self, Self::Spline | Self::Acceleration)
    }

    pub(crate) fn spline_timing(self, i: usize, len: usize) -> Self {
        if self == Self::Spline { return Self::Linear; }
        match (i == 0, i + 2 == len) {
            (true, true) => Self::SineInOut,
            (true, false) => Self::SineIn,
            (false, true) => Self::SineOut,
            (false, false) => Self::Linear,
        }
    }

    pub(crate) const EASINGS: &'static [(Self, u64, &'static str, &'static str, &'static str)] = &[
        (Self::Acceleration, 103, "加減速移動", "acceleration", "加減速移動"),
        (Self::SineIn, 10401, "Sine_In", "sine-in", "サイン（加速）"),
        (Self::SineOut, 10402, "Sine_Out", "sine-out", "サイン（減速）"),
        (Self::SineInOut, 10403, "Sine_InOut", "sine-in-out", "サイン（加速 → 減速）"),
        (Self::SineOutIn, 10404, "Sine_OutIn", "sine-out-in", "サイン（減速 → 加速）"),
        (Self::Power(Degree::Quad, FadeMode::In), 10001, "Quad_In", "quad-in", "2次（加速）"),
        (Self::Power(Degree::Quad, FadeMode::Out), 10002, "Quad_Out", "quad-out", "2次（減速）"),
        (Self::Power(Degree::Quad, FadeMode::InOut), 10003, "Quad_InOut", "quad-in-out", "2次（加速 → 減速）"),
        (Self::Power(Degree::Quad, FadeMode::OutIn), 10004, "Quad_OutIn", "quad-out-in", "2次（減速 → 加速）"),
        (Self::Power(Degree::Cubic, FadeMode::In), 10101, "Cubic_In", "cubic-in", "3次（加速）"),
        (Self::Power(Degree::Cubic, FadeMode::Out), 10102, "Cubic_Out", "cubic-out", "3次（減速）"),
        (Self::Power(Degree::Cubic, FadeMode::InOut), 10103, "Cubic_InOut", "cubic-in-out", "3次（加速 → 減速）"),
        (Self::Power(Degree::Cubic, FadeMode::OutIn), 10104, "Cubic_OutIn", "cubic-out-in", "3次（減速 → 加速）"),
        (Self::Power(Degree::Quart, FadeMode::In), 10201, "Quart_In", "quart-in", "4次（加速）"),
        (Self::Power(Degree::Quart, FadeMode::Out), 10202, "Quart_Out", "quart-out", "4次（減速）"),
        (Self::Power(Degree::Quart, FadeMode::InOut), 10203, "Quart_InOut", "quart-in-out", "4次（加速 → 減速）"),
        (Self::Power(Degree::Quart, FadeMode::OutIn), 10204, "Quart_OutIn", "quart-out-in", "4次（減速 → 加速）"),
        (Self::Power(Degree::Quint, FadeMode::In), 10301, "Quint_In", "quint-in", "5次（加速）"),
        (Self::Power(Degree::Quint, FadeMode::Out), 10302, "Quint_Out", "quint-out", "5次（減速）"),
        (Self::Power(Degree::Quint, FadeMode::InOut), 10303, "Quint_InOut", "quint-in-out", "5次（加速 → 減速）"),
        (Self::Power(Degree::Quint, FadeMode::OutIn), 10304, "Quint_OutIn", "quint-out-in", "5次（減速 → 加速）"),
        (Self::Circ(FadeMode::In), 10501, "Circ_In", "circ-in", "円（加速）"),
        (Self::Circ(FadeMode::Out), 10502, "Circ_Out", "circ-out", "円（減速）"),
        (Self::Circ(FadeMode::InOut), 10503, "Circ_InOut", "circ-in-out", "円（加速 → 減速）"),
        (Self::Circ(FadeMode::OutIn), 10504, "Circ_OutIn", "circ-out-in", "円（減速 → 加速）"),
        (Self::Expo(FadeMode::In), 10601, "Expo_In", "expo-in", "指数（加速）"),
        (Self::Expo(FadeMode::Out), 10602, "Expo_Out", "expo-out", "指数（減速）"),
        (Self::Expo(FadeMode::InOut), 10603, "Expo_InOut", "expo-in-out", "指数（加速 → 減速）"),
        (Self::Expo(FadeMode::OutIn), 10604, "Expo_OutIn", "expo-out-in", "指数（減速 → 加速）"),
        (Self::Back(FadeMode::In), 10701, "Back_In", "back-in", "バック（加速）"),
        (Self::Back(FadeMode::Out), 10702, "Back_Out", "back-out", "バック（減速）"),
        (Self::Back(FadeMode::InOut), 10703, "Back_InOut", "back-in-out", "バック（加速 → 減速）"),
        (Self::Back(FadeMode::OutIn), 10704, "Back_OutIn", "back-out-in", "バック（減速 → 加速）"),
        (Self::Elastic(FadeMode::In), 10801, "Elastic_In", "elastic-in", "弾性（加速）"),
        (Self::Elastic(FadeMode::Out), 10802, "Elastic_Out", "elastic-out", "弾性（減速）"),
        (Self::Elastic(FadeMode::InOut), 10803, "Elastic_InOut", "elastic-in-out", "弾性（加速 → 減速）"),
        (Self::Elastic(FadeMode::OutIn), 10804, "Elastic_OutIn", "elastic-out-in", "弾性（減速 → 加速）"),
        (Self::Bounce(FadeMode::In), 10901, "Bounce_In", "bounce-in", "バウンス（加速）"),
        (Self::Bounce(FadeMode::Out), 10902, "Bounce_Out", "bounce-out", "バウンス（減速）"),
        (Self::Bounce(FadeMode::InOut), 10903, "Bounce_InOut", "bounce-in-out", "バウンス（加速 → 減速）"),
        (Self::Bounce(FadeMode::OutIn), 10904, "Bounce_OutIn", "bounce-out-in", "バウンス（減速 → 加速）"),
    ];
}

fn apply_fade_mode(x: f32, mode: FadeMode, ease_in: impl Fn(f32) -> f32) -> f32 {
    match mode {
        FadeMode::In => ease_in(x),
        FadeMode::Out => 1.0 - ease_in(1.0 - x),
        FadeMode::InOut if x < 0.5 => 0.5 * ease_in(2.0 * x),
        FadeMode::InOut => 1.0 - 0.5 * ease_in(2.0 - 2.0 * x),
        FadeMode::OutIn if x < 0.5 => 0.5 - 0.5 * ease_in(1.0 - 2.0 * x),
        FadeMode::OutIn => 0.5 + 0.5 * ease_in(2.0 * x - 1.0),
    }
}

fn bounce_out(mut x: f32) -> f32 {
    const N: f32 = 7.5625;
    const D: f32 = 2.75;
    if x < 1.0 / D {
        N * x * x
    } else if x < 2.0 / D {
        x -= 1.5 / D;
        N * x * x + 0.75
    } else if x < 2.5 / D {
        x -= 2.25 / D;
        N * x * x + 0.9375
    } else {
        x -= 2.625 / D;
        N * x * x + 0.984375
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub frame: u64,
    pub value: f32,
    #[serde(default)]
    pub interpolation: InterpolationMode,
}

// YMM4 補間移動: the missing leading tap is omitted and the trailing tap
// repeats the final value. The scalar sampler and FFmpeg share the polynomial.
pub(crate) fn spline_coefficients(keys: &[Keyframe], i: usize) -> [f32; 4] {
    let a = if i == 0 { 0. } else { keys[i - 1].value };
    let b = keys[i].value;
    let c = keys[i + 1].value;
    let d = keys.get(i + 2).map_or(c, |key| key.value);
    catmull_rom(a, b, c, d)
}

fn catmull_rom(a: f32, b: f32, c: f32, d: f32) -> [f32; 4] {
    [b, (c - a) / 2., a - 2.5*b + 2.*c - d/2., (d - a)/2. + 1.5*(b - c)]
}

// Unlike 補間移動, Interpolation_Bezier clamps every tap, including the
// missing leading tap and those reached by a timing curve overshoot.
pub(crate) fn clamped_spline_coefficients(keys: &[Keyframe], i: isize) -> [f32; 4] {
    let at = |j: isize| keys[j.clamp(0, keys.len() as isize - 1) as usize].value;
    catmull_rom(at(i - 1), at(i), at(i + 1), at(i + 2))
}

pub(crate) fn interpolation_bezier_segments(keys: &[Keyframe]) -> Option<&[Keyframe]> {
    if keys.len() < 2 { return None; }
    let (mut x0, mut y0) = (0., 0.);
    for (i, key) in keys.iter().enumerate() {
        let InterpolationMode::InterpolationBezier { x, y, controls: [a, b, c, d] } = key.interpolation else { return None };
        if !key.interpolation.valid() || x <= x0 || a < 0. || c > 0.
            || !(y0 + b).is_finite() || !(y + d).is_finite() {
            return None;
        }
        if x == 1. {
            return (y == 1. && keys[i+1..].iter().all(|k| k.interpolation == InterpolationMode::Linear))
                .then_some(&keys[..=i]);
        }
        (x0, y0) = (x, y);
    }
    None
}

// Inserting or deleting a single key changes the global value scale and can
// discard a timing segment. A whole-channel replacement remains undoable.
fn check_bezier_edit(keys: &[Keyframe], frame: u64, mode: Option<InterpolationMode>) -> Result<(), String> {
    if interpolation_bezier_segments(keys).is_some()
        && !keys.iter().any(|key| key.frame == frame && Some(key.interpolation) == mode)
    {
        return Err("補間ベジェのキー構成は個別に変更できません。先にアニメーションを解除してください。".into());
    }
    Ok(())
}

fn valid_channel_modes(keys: &[Keyframe]) -> bool {
    for key in keys {
        match key.interpolation {
            InterpolationMode::GlobalEasing(_) => return keys.len() >= 2 && keys.iter().all(|k| k.interpolation == key.interpolation),
            InterpolationMode::InterpolationBezier { .. } => return interpolation_bezier_segments(keys).is_some(),
            _ => {}
        }
    }
    true
}

pub(crate) fn global_timing(keys: &[Keyframe]) -> bool {
    keys.first().is_some_and(|k| matches!(k.interpolation,
        InterpolationMode::InterpolationBezier { .. } | InterpolationMode::GlobalEasing(_)))
}

// BezierAnimation.GetAnimation builds these coefficients in Vector2 (float)
// before solving X in double precision. Keep the same one-sided handle clamps.
pub(crate) fn interpolation_bezier_polynomial(
    [x0, y0]: [f32; 2], [x3, y3]: [f32; 2], [a, b, c, d]: [f32; 4],
) -> ([f32; 3], [f32; 4]) {
    let x1 = (x0 + a).min(x3);
    let x2 = (x3 + c).max(x0);
    ([-x0 + 3.*x1 - 3.*x2 + x3, 3.*x0 - 6.*x1 + 3.*x2, -3.*x0 + 3.*x1],
        [y0, y0 + b, y3 + d, y3])
}

fn sample_interpolation_bezier(keys: &[Keyframe], segments: &[Keyframe], frame: u64) -> f32 {
    let first = keys[0];
    let last = keys[keys.len() - 1];
    if frame <= first.frame { return first.value; }
    if frame >= last.frame { return last.value; }
    let rate = (frame - first.frame) as f64 / (last.frame - first.frame) as f64;
    let mut start = [0., 0.];
    for key in segments {
        let InterpolationMode::InterpolationBezier { x, y, controls } = key.interpolation else { unreachable!() };
        if rate > f64::from(x) { start = [x, y]; continue; }
        let (coeffs, points) = interpolation_bezier_polynomial(start, [x, y], controls);
        let [a, b, c] = coeffs.map(f64::from);
        let [y0, y1, y2, y3] = points.map(f64::from);
        let dx = rate - f64::from(start[0]);
        let mut t = (dx / f64::from(x - start[0])).clamp(0., 1.);
        for _ in 0..5 {
            let slope = (3. * a * t + 2. * b) * t + c;
            if slope.abs() < 1e-6 { break; }
            t = (t - (((a*t + b)*t + c)*t - dx) / slope).clamp(0., 1.);
        }
        let s = 1. - t;
        let pos = (s*s*s*y0 + 3.*s*s*t*y1 + 3.*s*t*t*y2 + t*t*t*y3) * (keys.len() - 1) as f64;
        return sample_clamped_spline(keys, pos);
    }
    unreachable!()
}

fn sample_clamped_spline(keys: &[Keyframe], pos: f64) -> f32 {
    if pos <= -1. { return keys[0].value; }
    if pos >= keys.len() as f64 { return keys[keys.len() - 1].value; }
    let [a, b, c, d] = clamped_spline_coefficients(keys, pos.floor() as isize);
    let u = (pos - pos.floor()) as f32;
    a + u * (b + u * (c + u * d))
}

pub(crate) fn sample_keys(keys: &[Keyframe], frame: u64) -> f32 {
    if let Some(curve) = keys[0].interpolation.global_curve() {
        let last = keys[keys.len() - 1];
        if frame <= keys[0].frame { return keys[0].value; }
        if frame >= last.frame { return last.value; }
        let rate = (frame - keys[0].frame) as f32 / (last.frame - keys[0].frame) as f32;
        return sample_clamped_spline(keys, f64::from(curve.value_at(rate)) * (keys.len() - 1) as f64);
    }
    if let Some(segments) = interpolation_bezier_segments(keys) {
        return sample_interpolation_bezier(keys, segments, frame);
    }
    let index = keys.partition_point(|key| key.frame <= frame);
    if index == 0 { return keys[0].value; }
    let left = keys[index - 1];
    let Some(right) = keys.get(index) else { return left.value };
    let offset = frame - left.frame;
    let ratio = match left.interpolation {
        InterpolationMode::Random(period, seed) => random_ratio(offset, period, seed),
        InterpolationMode::Repeat(0.0) => return if offset % 2 == 0 { right.value } else { left.value },
        InterpolationMode::Repeat(period) => {
            let phase = (offset as f64 % period) / period;
            ((1.0 - (std::f64::consts::TAU * phase).cos()) * 0.5) as f32
        }
        InterpolationMode::Step => return left.value,
        InterpolationMode::Spline | InterpolationMode::Acceleration => {
            let timing = left.interpolation.spline_timing(index - 1, keys.len());
            let t = timing.value_at(offset as f32 / (right.frame - left.frame) as f32);
            let [a, b, c, d] = spline_coefficients(keys, index - 1);
            let value = a + t * (b + t * (c + t * d));
            return if index == 1 { value / (1. + 0.5 * t * (1. - t).powi(2)) } else { value };
        }
        mode => mode.value_at(offset as f32 / (right.frame - left.frame) as f32),
    };
    left.value + (right.value - left.value) * ratio
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerItem {
    FrameBuffer { clear_background: bool, alpha: bool, frame_out: bool },
    Group { range: u32, group_only: bool, composite: bool, audio_composite: bool, center: String },
    Effect { mask: Shape, invert: bool, blur: f32 },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    Video,
    Audio,
    Text,
    Image,
}

#[derive(Clone, Debug)]
pub enum ItemReplacement {
    PortraitCharacter(String),
    Text(String),
    RichText(String, Vec<TextDecoration>, bool),
    RestoreCaption(String, Vec<TextDecoration>, bool, Option<TextStyle>),
    Remark(String),
    PluginEffect(Option<crate::plugins::Effect>),
    Shape(Shape),
    Effect(usize, ClipEffect),
    Source(String),
    FaceSource(String),
    TransitionRuleFile(String),
    CaptionStyle(Option<TextStyle>),
    Timer(crate::timer::Timer),
    ImagePlacement { x: f32, y: f32, scale: f32 },
    ImageDisplay { hidden: bool, flip_horizontal: bool, clipping: bool, always_on_top: bool,
        fade: ClipFade, depth: ClipDepth, blend: crate::blend::Blend },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaTarget {
    Clip(u64),
    VoiceFace(u64),
    TransitionRule(u64),
}

#[derive(Clone, Debug)]
pub enum EditCommand {
    Batch(Vec<EditCommand>),
    DialoguePlacement {
        edit: Box<EditCommand>,
        durations: Vec<(u64, u64, u64)>,
    },
    SetTimelineVideo {
        size: [u32; 2],
        rate: [u32; 2],
        background: u32,
        audio_sample_rate: u32,
        retimed_tracks: Option<Vec<Track>>,
    },
    SetCamera(Option<CameraSettings>),
    SetPronunciation {
        pronunciation: BTreeMap<String, String>,
    },
    SetVoiceCharacters {
        characters: BTreeMap<String, VoiceProfile>,
    },
    SetClipGroups {
        groups: Vec<(u64, Option<u64>)>,
    },
    RippleDelete {
        clips: Vec<(u64, u64)>,
        moves: Vec<(u64, u64)>,
    },
    RestoreRippleDelete {
        clips: Vec<(u64, Clip)>,
        moves: Vec<(u64, u64)>,
    },
    MoveClips {
        moves: Vec<(u64, u64)>,
    },
    DragClips {
        moves: Vec<(u64, u64)>,
        layers: isize,
    },
    MoveClipGroup {
        clip_id: u64,
        start_frame: u64,
    },
    SetClipAudio {
        clip_id: u64,
        sound: ClipAudio,
    },
    SetClipEcho {
        clip_id: u64,
        echo: ClipEcho,
    },
    SetClipPlayback {
        clip_id: u64,
        playback: ClipPlayback,
    },
    SetAudioTrackIndex {
        clip_id: u64,
        index: usize,
    },
    ResizeSelection {
        layers: HashMap<u64, usize>,
        delta: i128,
        playback: Option<(u64, ClipPlayback, u64, ClipEcho)>,
    },
    SetClipSourceStart {
        clip_id: u64,
        source_start_frame: u64,
    },
    SetClipFade {
        clip_id: u64,
        fade: ClipFade,
    },
    SetClipTransition {
        clip_id: u64,
        transition: InterpolationMode,
        style: TransitionStyle,
    },
    SetTransitionKeyframes { clip_id: u64, property: TransformProperty, keys: Vec<Keyframe> },
    SetTransitionRuleFile { clip_id: u64, file: Option<String> },
    SetClipEffects {
        clip_id: u64,
        effects: Vec<ClipEffect>,
    },
    SetVoiceFace {
        clip_id: u64,
        face: Option<Box<VoiceFace>>,
    },
    SetTransitionEffects {
        clip_id: u64,
        side: TransitionSide,
        effects: Vec<ClipEffect>,
    },
    SetClipEffectsMany {
        side: TransitionSide,
        changes: Vec<(u64, Vec<ClipEffect>)>,
    },
    SetTextStyle {
        clip_id: u64,
        style: Option<TextStyle>,
    },
    RestoreAutoFill {
        edit: Box<EditCommand>,
        ids: Vec<u64>,
    },
    SetPropertyAnimation {
        clip_id: u64,
        property: TransformProperty,
        keys: Vec<Keyframe>,
        base: Option<f32>,
    },
    SetKeyframeInterpolation {
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
        interpolation: InterpolationMode,
        end_value: Option<f32>,
    },
    RestoreKeyframe {
        clip_id: u64,
        property: TransformProperty,
        keyframe: Keyframe,
    },
    SetClipItemColor {
        clip_id: u64,
        color: Option<u32>,
    },
    SetClipAlwaysOnTop {
        clip_id: u64,
        always_on_top: bool,
    },
    SetClipDepth {
        clip_id: u64,
        depth: ClipDepth,
    },
    SetClipBlend {
        clip_id: u64,
        blend: crate::blend::Blend,
    },
    SetClipFlipHorizontal {
        clip_id: u64,
        flip_horizontal: bool,
    },
    SetClipClipping {
        clip_id: u64,
        clipping: bool,
    },
    SetClipShape {
        clip_id: u64,
        shape: Shape,
    },
    SetSpectrumSource { clip_id: u64, source: Option<String> },
    SetLinePath { clip_id: u64, path: Option<Box<LinePath>> },
    SetLayerItem { clip_id: u64, item: LayerItem },
    SetClipHidden {
        clip_id: u64,
        hidden: bool,
    },
    SetPortrait { clip_id: u64, portrait: Option<PortraitClip> },
    SetClipWaveform { clip_id: u64, enabled: bool },
    SetClipPreviewLocks { locks: Vec<(u64, bool)> },
    SetClipRemark {
        clip_id: u64,
        remark: String,
    },
    ReplaceItemFields {
        changes: Vec<(u64, ItemReplacement)>,
    },
    SetKeyframe {
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
        value: Option<f32>,
    },
    MoveMarker { clip_id: u64, from: u64, to: u64 },
    SetTransformFrame {
        clip_id: u64,
        frame: u64,
        shared: bool,
        values: [Option<(f32, InterpolationMode)>; TransformProperty::ALL.len()],
        effects: [Option<Vec<ClipEffect>>; 3],
    },
    MoveTracks {
        track_ids: BTreeSet<u64>,
        delta: isize,
    },
    RemoveTracks {
        track_ids: BTreeSet<u64>,
    },
    RestoreTracks {
        tracks: Vec<(usize, Track)>,
    },
    InsertTracks {
        index: usize,
        tracks: Vec<Track>,
    },
    PasteLayers {
        index: usize,
        layers: Vec<Vec<Clip>>,
    },
    UndoPasteLayers {
        index: usize,
        reused: usize,
        track_ids: Vec<u64>,
    },
    RestorePasteLayers {
        index: usize,
        reused: Vec<Vec<Clip>>,
        inserted: Vec<Track>,
    },
    SetTrackFlags {
        track_id: u64,
        visible: bool,
        muted: bool,
    },
    SetTrackFlagsMany(Vec<(u64, bool, bool)>),
    SetTrackStateMany(Vec<(u64, String, u32, f64, bool, bool)>),
    SetTrackSettings {
        track_id: u64,
        name: String,
        color_argb: u32,
        volume: f64,
    },
    RenameScene { index: usize, title: String },
    SetTrackMixer { track_id: u64, volume: f64, audio: TrackAudio },
    SwapScenes { left: usize },
    InsertSceneTemplate { index: usize, scenes: Vec<Project> },
    RemoveSceneTemplate { index: usize, count: usize },
    DeleteScene { index: usize, select: usize },
    RestoreScene { index: usize, active: usize, scene: Box<Project>, references: Vec<(usize, usize, usize, Clip)> },
    SetGrid(Option<crate::timeline_grid::Grid>),
    SetSceneReference { track_id: u64, clip_id: u64, owner: usize, target: usize },
    SetClipPosition {
        clip_id: u64,
        frame: u64,
        axes: [Option<PositionValue>; 2],
    },
    SetTransform {
        clip_id: Option<u64>,
        property: TransformProperty,
        value: f32,
    },
    SetTransformGroup {
        property: TransformProperty,
        frame: u64,
        edits: Vec<(u64, PositionValue)>,
    },
    AddTracks {
        tracks: Vec<Track>,
    },
    RemoveTracksAt {
        index: usize,
        track_ids: Vec<u64>,
    },
    AddClips {
        clips: Vec<(u64, Clip)>,
    },
    RemoveClips {
        clips: Vec<(u64, u64)>,
    },
    ReplaceClips {
        remove: Vec<(u64, u64)>,
        insert: Vec<(u64, Clip)>,
        moves: HashMap<u64, u64>,
    },
    AddClip {
        track_id: u64,
        clip: Clip,
    },
    RemoveClip {
        track_id: u64,
        clip_id: u64,
    },
    TrimClip {
        track_id: u64,
        clip_id: u64,
        duration_frames: u64,
    },
    SplitClip {
        track_id: u64,
        clip_id: u64,
        frame: u64,
        right_id: u64,
    },
    SplitClips {
        parts: Vec<(u64, Clip, Clip)>,
        group_changes: Vec<(u64, Option<u64>, Option<u64>)>,
        undo: bool,
    },
        TrimClipStart {
            track_id: u64,
            clip_id: u64,
            start_frame: u64,
        },
        RestoreTrimClipStart {
            track_id: u64,
            clip_id: u64,
            start_frame: u64,
            duration_frames: u64,
            source_start_frame: u64,
            speed_offset: f64,
            speed_reverse: Option<bool>,
        },
    RestoreSplit {
        track_id: u64,
        clip: Clip,
        frame: u64,
        right_id: u64,
    },
    MoveClipToTrack {
        clip_id: u64,
        track_id: u64,
    },
    ReplaceMediaSources {
        changes: Vec<(usize, MediaTarget, String)>,
    },
}

#[derive(Clone, Copy, Debug)]
pub enum PositionValue {
    Static(f32),
    Animated(Option<Keyframe>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformProperty {
    Scale,
    PositionX,
    PositionY,
    Rotation,
    Opacity,
    StrokeThickness,
    ShapeWidth,
    ShapeHeight,
    CenterAngle,
    CenterAngleBase,
    SuperformulaM,
    SuperformulaN,
    LineLengthRate,
    LineDashOffset,
    LineThickness,
    ShapeRound,
    Dent,
    MaskBlur,
    Volume,
    Pan,
    Speed,
    PositionZ,
    TransitionAngle,
    TransitionFadeStart,
    TransitionSlices,
    TransitionShift,
    TransitionFov,
    TransitionRadius,
    TransitionFit,
    TransitionShadow,
    TransitionLines,
    TransitionRandomness,
    TransitionTolerance,
    TextSize, TextHeight, TextSpacing, TextWidth,
}

impl TransformProperty {
    pub(crate) const ALL: [Self; 37] = [Self::Scale, Self::PositionX, Self::PositionY, Self::Rotation, Self::Opacity,
        Self::StrokeThickness, Self::ShapeWidth, Self::ShapeHeight, Self::CenterAngle, Self::CenterAngleBase,
        Self::SuperformulaM, Self::SuperformulaN, Self::LineLengthRate, Self::LineDashOffset, Self::LineThickness,
        Self::ShapeRound, Self::Dent, Self::MaskBlur, Self::Volume, Self::Pan, Self::Speed, Self::PositionZ,
        Self::TransitionAngle, Self::TransitionFadeStart, Self::TransitionSlices, Self::TransitionShift,
        Self::TransitionFov, Self::TransitionRadius, Self::TransitionFit, Self::TransitionShadow,
        Self::TransitionLines, Self::TransitionRandomness, Self::TransitionTolerance,
        Self::TextSize, Self::TextHeight, Self::TextSpacing, Self::TextWidth];

    pub(crate) fn is_transition_property(self) -> bool {
        matches!(self, Self::TransitionAngle | Self::TransitionFadeStart | Self::TransitionSlices | Self::TransitionShift
            | Self::TransitionFov | Self::TransitionRadius | Self::TransitionFit | Self::TransitionShadow
            | Self::TransitionLines | Self::TransitionRandomness | Self::TransitionTolerance)
    }

    fn is_transform(self) -> bool {
        matches!(self, Self::Scale | Self::PositionX | Self::PositionY | Self::PositionZ | Self::Rotation | Self::Opacity | Self::Speed
            | Self::TransitionAngle | Self::TransitionFadeStart | Self::TransitionSlices | Self::TransitionShift
            | Self::TransitionFov | Self::TransitionRadius | Self::TransitionFit | Self::TransitionShadow
            | Self::TransitionLines | Self::TransitionRandomness | Self::TransitionTolerance)
    }

    // The inspector slider only covers a convenient subset of the editable range.
    pub(crate) fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::Scale | Self::StrokeThickness | Self::ShapeRound | Self::LineLengthRate | Self::LineThickness => 0.0..=100_000.0,
            Self::ShapeWidth | Self::ShapeHeight => 0.0..=8192.0,
            Self::CenterAngle => 0.0..=360.0,
            Self::CenterAngleBase | Self::Pan => -100.0..=100.0,
            Self::SuperformulaM | Self::SuperformulaN => 0.0..=100.0,
            Self::Volume => 0.0..=10_000.0,
            Self::Speed => -100_000.0..=100_000.0,
            Self::Opacity | Self::Dent => 0.0..=100.0,
            Self::MaskBlur => 0.0..=250.0,
            Self::PositionX | Self::PositionY | Self::PositionZ | Self::Rotation | Self::LineDashOffset
            | Self::TransitionAngle => -100_000.0..=100_000.0,
            Self::TransitionFadeStart => 0.0..=100.0,
            Self::TransitionSlices => 1.0..=100.0,
            Self::TransitionShift => 0.0..=100_000.0,
            Self::TransitionFov => 0.0..=179.9,
            Self::TransitionRadius => 0.0..=100_000.0,
            Self::TransitionFit | Self::TransitionShadow | Self::TransitionRandomness => 0.0..=100.0,
            Self::TransitionTolerance => -50.0..=450.0,
            Self::TransitionLines => 1.0..=100_000.0,
            Self::TextSize => 1.0..=f32::from(TextStyle::MAX_FONT_SIZE),
            Self::TextHeight | Self::TextWidth => 0.0..=100_000.0,
            Self::TextSpacing => -100_000.0..=100_000.0,
        }
    }

    pub(crate) fn clamp(self, value: f32) -> f32 {
        let (min, max) = self.range().into_inner();
        value.clamp(min, max)
    }

}

#[derive(Default)]
pub struct History {
    undo: Vec<(usize, EditCommand)>,
    redo: Vec<(usize, EditCommand)>,
}

pub(super) fn convert_timeline_frame(frame: u64, from: [u32; 2], to: [u32; 2]) -> Option<u64> {
    let [old_num, old_den] = from.map(u128::from);
    let [new_num, new_den] = to.map(u128::from);
    u64::try_from(u128::from(frame) * old_den * new_num / (old_num * new_den)).ok()
}

impl Project {
    pub(super) fn timeline_video_edit(&self, size: [u32; 2], rate: [u32; 2], background: u32, audio_sample_rate: u32) -> Result<Option<EditCommand>, String> {
        let previous_rate = [self.frame_rate_num, self.frame_rate_den];
        if size == [self.width, self.height] && rate == previous_rate && background == self.background_argb && audio_sample_rate == self.audio_sample_rate {
            return Ok(None);
        }
        if size.contains(&0) || rate.contains(&0) {
            return Err("動画サイズとフレームレートは正の値が必要です。".into());
        }
        let mut retimed_tracks = None;
        if u64::from(previous_rate[0]) * u64::from(rate[1]) != u64::from(rate[0]) * u64::from(previous_rate[1]) {
            let overflow = || "変更後のフレーム番号が範囲を超えます。".to_owned();
            let convert = |frame| convert_timeline_frame(frame, previous_rate, rate).ok_or_else(overflow);
            let mut tracks = self.tracks.clone();
            for clip in tracks.iter_mut().flat_map(|track| &mut track.clips) {
                let end = convert(clip.start_frame + clip.duration_frames)?;
                clip.start_frame = convert(clip.start_frame)?;
                clip.duration_frames = (end - clip.start_frame).max(1);
                clip.start_frame.checked_add(clip.duration_frames).ok_or_else(overflow)?;
                clip.source_start_frame = convert(clip.source_start_frame)?;
                let (shared, channels) = clip.animation_channels_mut();
                for frames in channels {
                    let mut next = 0;
                    for key in frames {
                        key.frame = convert(key.frame)?.max(next);
                        if let InterpolationMode::Repeat(period) | InterpolationMode::Random(period, _) = &mut key.interpolation {
                            *period *= (f64::from(rate[0]) * f64::from(previous_rate[1]))
                                / (f64::from(previous_rate[0]) * f64::from(rate[1]));
                        }
                        next = key.frame.checked_add(1).ok_or_else(overflow)?;
                    }
                }
                for frame in shared.iter_mut() { *frame = convert(*frame)?; }
                shared.dedup();
            }
            retimed_tracks = Some(tracks);
        }
        Ok(Some(EditCommand::SetTimelineVideo { size, rate, background, audio_sample_rate, retimed_tracks }))
    }

    pub fn clip_has_animation(&self, clip_id: u64, property: TransformProperty) -> bool {
        self.clip_keyframes(clip_id, property)
            .is_some_and(|keyframes| !keyframes.is_empty())
    }

    pub fn keyframe_value(
        &self,
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
    ) -> Option<f32> {
        self.clip_keyframes(clip_id, property)?
            .iter()
            .find(|keyframe| keyframe.frame == frame)
            .map(|keyframe| keyframe.value)
    }

    pub(crate) fn segment_keys(&self, clip_id: u64, property: TransformProperty, frame: u64) -> Option<&[Keyframe]> {
        self.clip_keyframes(clip_id, property)?.windows(2).find(|pair| pair[0].frame == frame)
    }

    pub(crate) fn animation_pair(&self, clip_id: u64, property: TransformProperty, frame: u64) -> Option<[Keyframe; 2]> {
        let clip = self.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == clip_id)?;
        let keys = clip.keyframes(property);
        if keys.len() >= 2 {
            return keys.windows(2).find(|pair| pair[0].frame == frame).map(|pair| [pair[0], pair[1]]);
        }
        let value = clip.value_at(property, frame);
        let end = clip.start_frame + clip.duration_frames;
        let mut pair = [clip.start_frame, end].map(|frame| Keyframe { frame, value, interpolation: InterpolationMode::Linear });
        if let Some(&key) = keys.first() {
            pair[usize::from(key.frame >= end)] = key;
        }
        Some(pair)
    }

    pub(crate) fn animation_edit(&self, clip_id: u64, property: TransformProperty, frame: u64,
        interpolation: InterpolationMode, end_value: Option<f32>) -> Result<EditCommand, String>
    {
        let keys = self.clip_keyframes(clip_id, property).ok_or("対象が見つかりません。")?;
        if keys.len() >= 2 {
            return Ok(EditCommand::SetKeyframeInterpolation { clip_id, property, frame, interpolation, end_value });
        }
        let mut pair = self.animation_pair(clip_id, property, frame).ok_or("対象が見つかりません。")?;
        pair[0].interpolation = interpolation;
        if matches!(interpolation, InterpolationMode::GlobalEasing(_)) {
            pair[1].interpolation = interpolation;
        }
        if let Some(value) = end_value { pair[1].value = value; }
        Ok(EditCommand::SetPropertyAnimation { clip_id, property, keys: pair.into(), base: None })
    }

    pub(crate) fn motion_edit(&self, clip_id: u64, property: TransformProperty, frame: u64, motion: Motion, input: &str)
        -> Result<EditCommand, String>
    {
        let pair = self.animation_pair(clip_id, property, frame).ok_or("次のキーフレームが必要です。")?;
        let (interpolation, end_value) = self.motion_parameters(pair[0], pair[1].frame, motion, input, random_seed(clip_id, property as usize))?;
        self.animation_edit(clip_id, property, frame, interpolation, end_value)
    }

    pub(crate) fn motion_parameters(&self, first: Keyframe, end: u64, motion: Motion, input: &str, seed: u32)
        -> Result<(InterpolationMode, Option<f32>), String>
    {
        let value = input.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or("数値を入力してください。")?;
        let frames = value * f64::from(self.frame_rate_num) / f64::from(self.frame_rate_den);
        let mode = match motion {
            Motion::Velocity => return Ok((InterpolationMode::Velocity, Some((f64::from(first.value) + value * (end - first.frame) as f64) as f32))),
            Motion::Repeat => InterpolationMode::Repeat(frames),
            Motion::Random => InterpolationMode::Random(frames, match first.interpolation {
                InterpolationMode::Random(_, old) => old,
                _ => seed,
            }),
        };
        if !mode.valid() { return Err("周期は0以上の有効な秒数で指定してください。".into()); }
        Ok((mode, None))
    }

    /// The interpolation for the segment starting at this exact keyframe, if it has a successor.
    pub fn keyframe_segment(&self, clip_id: u64, property: TransformProperty, frame: u64) -> Option<InterpolationMode> {
        self.segment_keys(clip_id, property, frame).map(|pair| pair[0].interpolation)
    }

    pub fn value_at(&self, clip_id: u64, property: TransformProperty, frame: u64) -> Option<f32> {
        let clip = self
            .tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)?;
        Some(clip.value_at(property, frame))
    }

    fn drawable_mut(&mut self, id: u64) -> Result<&mut Clip, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == id).ok_or_else(|| format!("Clip {id} not found"))?;
        if clip.transition.is_some() {
            return Err("シーン切り替えには通常の描画設定を適用できません。".into());
        }
        Ok(clip)
    }

    fn property_clip_mut(&mut self, id: u64, property: TransformProperty) -> Result<&mut Clip, String> {
        let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
            .find(|clip| clip.id == id).ok_or_else(|| format!("Clip {id} not found"))?;
        if clip.transition.is_some() && !property.is_transition_property() {
            return Err("シーン切り替えには通常の描画設定を適用できません。".into());
        }
        Ok(clip)
    }

    pub fn set_keyframe_value(
        &mut self,
        clip_id: u64,
        property: TransformProperty,
        frame: u64,
        value: Option<f32>,
    ) -> Result<Option<f32>, String> {
        let clip = self.property_clip_mut(clip_id, property)?;
        clip.check_property(property)?;
        if value.is_some_and(|v| !clip.accepts_property_value(property, v)) {
            return Err("Keyframe value is outside its supported range".into());
        }
        let keyframes = clip.keyframes_mut(property);
        let index = keyframes
            .iter()
            .position(|keyframe| keyframe.frame == frame);
        check_bezier_edit(keyframes, frame, value.and(index).map(|i| keyframes[i].interpolation))?;
        let global = keyframes.first().map(|key| key.interpolation)
            .filter(|mode| matches!(mode, InterpolationMode::GlobalEasing(_)));
        if global.is_some() && value.is_none() && index.is_some() && keyframes.len() == 2 {
            return Err("補間イージングには始点と終点が必要です。".into());
        }
        let old = index.map(|index| keyframes[index].value);
        match (index, value) {
            (Some(index), Some(value)) => keyframes[index].value = value,
            (Some(index), None) => {
                keyframes.remove(index);
            }
            (None, Some(value)) => {
                keyframes.push(Keyframe {
                    frame,
                    value,
                    interpolation: global.unwrap_or_default(),
                });
                keyframes.sort_by_key(|keyframe| keyframe.frame);
            }
            (None, None) => {}
        }
        Ok(old)
    }

    fn clip_keyframes(&self, clip_id: u64, property: TransformProperty) -> Option<&[Keyframe]> {
        let clip = self
            .tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)?;
        clip.check_property(property).ok()?;
        Some(clip.keyframes(property))
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|error| format!("Could not read project: {error}"))?;
        let mut project: Self = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid project file: {error}"))?;
        for scene in std::iter::once(&mut project.tracks).chain(project.additional_scenes.iter_mut().map(|s| &mut s.tracks)) {
            for effect in scene.iter_mut().flat_map(|t| &mut t.clips).flat_map(Clip::all_effects_mut) {
                let ClipEffect::Animated { effect, channels } = effect.configured_mut() else { continue };
                match effect.as_ref() {
                    ClipEffect::Outline { .. } if channels.len() == 2 => channels.resize_with(4, Vec::new),
                    ClipEffect::Standard(data) if !data.entry.audio() && crate::standard::noise::legacy(data.entry.spec.id, channels.len()) =>
                        channels.resize_with(data.values.len(), Vec::new),
                    _ => {}
                }
            }
        }
        project.validate()?;
        for scene in std::iter::once((&mut project.tracks, project.frame_rate_num, project.frame_rate_den))
            .chain(project.additional_scenes.iter_mut().map(|s| (&mut s.tracks, s.frame_rate_num, s.frame_rate_den)))
        {
            let fps = (scene.1 as f64 / scene.2 as f64).round() as u32;
            for clip in scene.0.iter_mut().flat_map(|track| &mut track.clips) {
                let (start, duration) = (clip.start_frame, clip.duration_frames);
                for effect in clip.all_effects_mut() {
                    crate::standard::upgrade_mesh(effect, start, duration, fps)?;
                }
            }
        }
        Ok(project)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if crate::ymmp::is_ymmp(path) {
            return Err("SVVMプロジェクトは .json で保存してください。YMM4互換コピーは別のメニューから保存できます。".into());
        }
        self.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create project directory: {error}"))?;
        }
        let (temporary, file) = loop {
            let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let temporary =
                path.with_file_name(format!(".svvm-save-{}-{sequence}.tmp", std::process::id()));
            if temporary == path {
                continue;
            }
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(file) => break (temporary, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("Could not create temporary project file: {error}")),
            }
        };
        let result = (|| {
            let mut writer = BufWriter::new(file);
            serde_json::to_writer_pretty(&mut writer, self)
                .map_err(|error| format!("Could not write project: {error}"))?;
            writer
                .flush()
                .map_err(|error| format!("Could not flush project: {error}"))?;
            drop(writer);
            fs::rename(&temporary, path)
                .map_err(|error| format!("Could not finish saving project: {error}"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn exchange_root(&mut self) {
        crate::swap_scene_timeline(self, 1);
        std::mem::swap(&mut self.title, &mut self.additional_scenes[0].title);
    }

    pub fn scene(&self, index: usize) -> Option<&Project> {
        if index == 0 {
            Some(self)
        } else {
            self.additional_scenes.get(index - 1)
        }
    }

    // The editor holds the active timeline in the root's track slot.
    pub(super) fn editor_timeline(&self, index: usize, active: usize) -> Option<&Project> {
        self.scene(if index == active { 0 } else if index == 0 { active } else { index })
    }

    pub(super) fn scene_reaches(&self, from: usize, active: usize) -> bool {
        let mut pending = vec![from];
        let mut seen = vec![false; self.additional_scenes.len() + 1];
        while let Some(index) = pending.pop() {
            if index == active { return true; }
            let Some(visited) = seen.get_mut(index) else { continue; };
            if std::mem::replace(visited, true) { continue; }
            let scene = self.editor_timeline(index, active).expect("in-range scene");
            pending.extend(scene.tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| clip.scene_ref));
        }
        false
    }

    pub fn take_scene(mut self, index: usize) -> Result<Project, String> {
        let selected = self.scene(index)
            .ok_or_else(|| format!("Scene index {index} is out of range"))?;
        if selected.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.scene_ref.is_some()) {
            return Err(format!("Scene {index} contains references that would be unresolved"));
        }
        if index == 0 {
            self.additional_scenes.clear();
            Ok(self)
        } else {
            let pronunciation = std::mem::take(&mut self.pronunciation);
            let voice_characters = std::mem::take(&mut self.voice_characters);
            let mut selected = self.additional_scenes.remove(index - 1);
            selected.pronunciation = pronunciation;
            selected.voice_characters = voice_characters;
            Ok(selected)
        }
    }

    pub(crate) fn used_layers(&self) -> usize {
        persisted_tracks(&self.tracks).len()
    }

    pub(crate) fn ensure_layer_space(&mut self, rows: usize, history: &History) {
        let count = (self.used_layers() + rows + 1).min(1000);
        if count <= self.tracks.len() { return; }
        // Deleted row IDs still belong to the undo stack, even after a viewport resize.
        let reserved = history.undo.iter().filter_map(|(_, command)| match command {
            EditCommand::RestoreTracks { tracks } => tracks.iter().map(|(_, t)| t.id).max(),
            _ => None,
        });
        let mut id = self.tracks.iter().map(|t| t.id).chain(reserved).max().unwrap_or(0);
        for _ in self.tracks.len()..count {
            let Some(next) = id.checked_add(1) else { break };
            self.tracks.push(track(next, "", TrackKind::Spare, Vec::new()));
            id = next;
        }
    }

    pub(crate) fn prepare_editor_layers(&mut self) {
        // Old native projects began with a fixed Video/Audio/Text triplet.
        if self.tracks.len() >= 3 && self.tracks.iter().take(3).zip(["Video", "Audio", "Text"])
            .enumerate().all(|(i, (track, name))| track.id == i as u64 + 1 && track.name == name)
            && matches!((self.tracks[0].kind, self.tracks[1].kind, self.tracks[2].kind),
                (TrackKind::Video, TrackKind::Audio, TrackKind::Text))
        {
            for track in &mut self.tracks[..3] {
                track.name.clear();
                track.kind = TrackKind::Mixed;
            }
        }
    }

    pub(crate) fn in_dialogue(&self, clip: &Clip) -> bool {
        clip.group_id.is_some() && self.tracks.iter().flat_map(|row| &row.clips)
            .any(|other| other.group_id == clip.group_id && other.voice.is_some())
    }

    pub(crate) fn appearance(&self, clip_id: u64, dialogue: bool) -> Result<EditCommand, String> {
        let (track, source) = self.tracks.iter().find_map(|track| {
            track.clips.iter().find(|clip| clip.id == clip_id).map(|clip| (track, clip))
        }).ok_or("対象のアイテムが見つかりません。")?;
        let mut voices = HashMap::new();
        if dialogue {
            let group = source.group_id.ok_or("セリフとグループ化されたアイテムを選択してください。")?;
            for clip in self.tracks.iter().flat_map(|row| &row.clips) {
                if let (Some(id), Some(line)) = (clip.group_id, &clip.voice) {
                    // A manually merged group is not a reliable speaker association.
                    voices.entry(id).and_modify(|entry| *entry = None)
                        .or_insert(Some((line.character.as_str(), clip.start_frame, clip.duration_frames)));
                }
            }
            let &(name, start, duration) = voices.get(&group).and_then(Option::as_ref)
                .ok_or("グループ内のセリフ音声を一つにしてください。")?;
            if matches!(source.kind, ClipKind::Text) {
                if (source.start_frame, source.duration_frames) != (start, duration) {
                    return Err("音声と字幕の開始位置または長さが一致しません。".into());
                }
                voices.retain(|_, line| line.is_some_and(|(speaker, _, _)| speaker == name));
            } else {
                if source.start_frame < start || source.start_frame.saturating_add(source.duration_frames) > start.saturating_add(duration) {
                    return Err("立ち絵がセリフの範囲外です。".into());
                }
                voices.retain(|&id, _| id == group);
            }
        }
        let targets = self.tracks.iter().filter(|row| dialogue || row.id == track.id)
            .flat_map(|row| &row.clips).filter(|clip| {
                if !dialogue { return true; }
                let Some(&Some((_, start, duration))) = clip.group_id.and_then(|id| voices.get(&id)) else { return false };
                if matches!(source.kind, ClipKind::Text) {
                    (clip.start_frame, clip.duration_frames) == (start, duration)
                } else {
                    clip.start_frame >= start && clip.start_frame.saturating_add(clip.duration_frames) <= start.saturating_add(duration)
                }
            });
        let changes = if matches!(source.kind, ClipKind::Text) {
            targets.filter(|clip| matches!(clip.kind, ClipKind::Text) && clip.timer.is_some() == source.timer.is_some()
                && !clip.preview_locked && clip.text_style != source.text_style)
                .map(|clip| (clip.id, ItemReplacement::CaptionStyle(source.text_style.clone()))).collect::<Vec<_>>()
        } else if source.static_image() {
            // Mouth and blink poses are separate images in the same character folder.
            fn folder(clip: &Clip) -> Option<&Path> {
                Path::new(clip.source.as_deref()?).parent()
            }
            let source_folder = folder(source);
            let (x, y, scale) = (source.position_x, source.position_y, source.scale);
            targets.filter(|clip| clip.static_image() && !clip.preview_locked
                && clip.native_image_size == source.native_image_size && folder(clip) == source_folder
                && (clip.position_x, clip.position_y, clip.scale) != (x, y, scale))
                .map(|clip| (clip.id, ItemReplacement::ImagePlacement { x, y, scale })).collect()
        } else {
            return Err("テキストか、位置と拡大率にキーフレームのない画像を選択してください。".into());
        };
        if changes.is_empty() { return Err("反映できる変更対象がありません。".into()); }
        Ok(EditCommand::ReplaceItemFields { changes })
    }

    #[cfg(test)]
    pub fn sample() -> Self {
        Self {
            schema_version: 1,
            camera: None,
            title: "編集プロジェクト".into(),
            width: 1920,
            height: 1080,
            frame_rate_num: 30,
            frame_rate_den: 1,
            audio_sample_rate: DEFAULT_AUDIO_SAMPLE_RATE,
            background_argb: 0xff00_0000,
            rotation: 0.0,
            scale: 100.0,
            pronunciation: BTreeMap::new(),
            voice_characters: BTreeMap::new(),
            additional_scenes: Vec::new(),
            current_frame: 0, grid: None,
            selected_timeline_index: 0,
            layout_xml: None,
            tool_states: None,
            characters: None,
            collapsed_groups: Vec::new(),
            position_x: 0.0,
            position_y: 0.0,
            opacity: 100.0,
            tracks: vec![
                track(
                    0,
                    "レイヤー00",
                    TrackKind::Video,
                    vec![
                        clip(100, "背景.png", 0, 181, ClipKind::Image),
                        clip(101, "背景2.png", 181, 190, ClipKind::Image),
                    ],
                ),
                track(
                    1,
                    "レイヤー01",
                    TrackKind::Video,
                    vec![clip(200, "グループ制御（合成）", 0, 360, ClipKind::Video)],
                ),
                track(
                    2,
                    "レイヤー02",
                    TrackKind::Text,
                    vec![
                        clip(300, "立ち絵 / ゆっくり霊夢", 0, 180, ClipKind::Text),
                        clip(301, "立ち絵 / ゆっくり霊夢2", 180, 180, ClipKind::Text),
                    ],
                ),
                track(
                    3,
                    "レイヤー03",
                    TrackKind::Text,
                    vec![
                        clip(400, "こんにちは", 20, 85, ClipKind::Text),
                        clip(401, "ゆっくりしていってね！", 110, 105, ClipKind::Text),
                        clip(402, "そういうわけで", 230, 95, ClipKind::Text),
                    ],
                ),
                track(
                    4,
                    "レイヤー04",
                    TrackKind::Text,
                    vec![
                        clip(500, "タイトル", 0, 60, ClipKind::Text),
                        clip(501, "サンプルテキスト", 125, 104, ClipKind::Text),
                    ],
                ),
                track(
                    5,
                    "レイヤー05",
                    TrackKind::Audio,
                    vec![clip(600, "BGM.wav", 0, 732, ClipKind::Audio)],
                ),
                track(
                    6,
                    "レイヤー06",
                    TrackKind::Text,
                    vec![clip(700, "効果音", 125, 35, ClipKind::Text)],
                ),
                track(
                    7,
                    "レイヤー07",
                    TrackKind::Text,
                    vec![clip(800, "表情 / 笑顔", 200, 60, ClipKind::Text)],
                ),
                track(8, "レイヤー08", TrackKind::Video, vec![]),
                track(9, "レイヤー09", TrackKind::Text, vec![]),
            ],
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let scenes = std::iter::once(self).chain(self.additional_scenes.iter()).collect::<Vec<_>>();
        for (index, scene) in scenes.iter().enumerate() {
            if index != 0 && !scene.additional_scenes.is_empty() {
                return Err("Additional scenes must not contain additional scenes".into());
            }
            if index != 0 && !scene.voice_characters.is_empty() {
                return Err("Additional scenes must not define voice characters".into());
            }
            if index != 0 && !scene.pronunciation.is_empty() {
                return Err("Additional scenes must not define pronunciation".into());
            }
            scene.validate_local()?;
            crate::scene_render::validate_mattes(scene)?;
            for clip in scene.tracks.iter().flat_map(|track| &track.clips) {
                if let Some(target) = clip.scene_ref {
                    if target >= scenes.len() {
                        return Err(format!("Scene reference {target} for clip {} is out of range", clip.id));
                    }
                }
            }
        }
        let mut indegree = vec![0usize; scenes.len()];
        for scene in &scenes {
            for target in scene.tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| clip.scene_ref) {
                indegree[target] += 1;
            }
        }
        let mut ready = indegree.iter().enumerate().filter_map(|(i, &degree)| (degree == 0).then_some(i)).collect::<Vec<_>>();
        let mut visited = 0;
        while let Some(index) = ready.pop() {
            visited += 1;
            for target in scenes[index].tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| clip.scene_ref) {
                indegree[target] -= 1;
                if indegree[target] == 0 {
                    ready.push(target);
                }
            }
        }
        if visited != scenes.len() {
            return Err("Scene references contain a cycle".into());
        }
        Ok(())
    }

    fn validate_local(&self) -> Result<(), String> {
        if let Some(grid) = self.grid { grid.validate()?; }
        if self.schema_version != 1 {
            return Err(format!("Unsupported project schema {}", self.schema_version));
        }
        if self.width == 0 || self.height == 0 || self.frame_rate_num == 0 || self.frame_rate_den == 0 {
            return Err("Project dimensions and frame rate must be positive".into());
        }
        if !valid_audio_sample_rate(self.audio_sample_rate) {
            return Err("Audio sample rate must be between 8000 and 192000 Hz".into());
        }
        if self.camera.as_ref().is_some_and(|camera| !camera.validate()) {
            return Err("Invalid project camera settings".into());
        }
        use TransformProperty::*;
        if !Scale.range().contains(&self.scale)
            || !PositionX.range().contains(&self.position_x)
            || !PositionY.range().contains(&self.position_y)
            || !Opacity.range().contains(&self.opacity)
            || !Rotation.range().contains(&self.rotation)
        {
            return Err("Project transform values are outside their supported range".into());
        }
        validate_characters(&self.voice_characters)?;
        if !valid_pronunciation(&self.pronunciation) {
            return Err("Pronunciation terms and readings must not be blank or contain control or line-separator characters".into());
        }
        let mut track_ids = HashSet::new();
        let mut clip_ids = HashSet::new();
        for track in &self.tracks {
            if !track_ids.insert(track.id) {
                return Err(format!("Duplicate track ID {}", track.id));
            }
            if !track.volume.is_finite() || !(0.0..=10_000.0).contains(&track.volume) {
                return Err(format!("Invalid volume for track {}", track.id));
            }
            if !track.audio.validate() {
                return Err(format!("Invalid audio settings for track {}", track.id));
            }
            for clip in &track.clips {
                if !clip_ids.insert(clip.id) {
                    return Err(format!("Duplicate clip ID {}", clip.id));
                }
                Self::validate_project_clip(clip)?;
            }
        }
        Ok(())
    }

    pub(crate) fn validate_project_clip(clip: &Clip) -> Result<(), String> {
        use TransformProperty::*;
        validate_clip(clip)?;
        for (name, property, base) in [
            ("scale", Scale, clip.scale),
            ("font_size", TextSize, 48.),
            ("line_height", TextHeight, 100.),
            ("letter_spacing", TextSpacing, 0.),
            ("max_width", TextWidth, 0.),
            ("position_x", PositionX, clip.position_x),
            ("position_y", PositionY, clip.position_y),
            ("position_z", PositionZ, clip.depth.z),
            ("opacity", Opacity, clip.opacity),
            ("rotation", Rotation, clip.rotation),
            ("stroke", StrokeThickness, clip.stroke_shape().and_then(|s| s.stroke_thickness).unwrap_or(4000.)),
            ("width", ShapeWidth, clip.geometry().map_or(100., |shape| shape.width)),
            ("height", ShapeHeight, clip.geometry().map_or(100., |shape| shape.height)),
            ("center_angle", CenterAngle, clip.geometry().map_or(270., |shape| shape.center_angle)),
            ("center_angle_base", CenterAngleBase, clip.geometry().map_or(0., |shape| shape.center_angle_base)),
            ("superformula_m", SuperformulaM, clip.geometry().map_or(4., |shape| shape.superformula_m)),
            ("superformula_n", SuperformulaN, clip.geometry().map_or(2.5, |shape| shape.superformula_n)),
            ("line_length_rate", LineLengthRate, clip.geometry().map_or(100., |s| s.line_style.length_rate)),
            ("line_dash_offset", LineDashOffset, clip.geometry().map_or(0., |s| s.line_style.dash_offset)),
            ("line_thickness", LineThickness, clip.geometry().map_or(default_line_thickness(), |s| s.line_thickness)),
            ("round", ShapeRound, 0.),
            ("dent", Dent, 0.),
            ("mask_blur", MaskBlur, 0.),
            ("volume", Volume, clip.sound.volume),
            ("pan", Pan, clip.sound.pan),
            ("speed", Speed, clip.playback.percent),
            ("transition_angle", TransitionAngle, clip.transition_style.angle().unwrap_or(0.)),
            ("transition_fade_start", TransitionFadeStart, match clip.transition_style {
                TransitionStyle::ShrinkRotate { fade_start, .. } => fade_start, _ => 50.,
            }),
            ("transition_slices", TransitionSlices, match clip.transition_style {
                TransitionStyle::Slice { slices, .. } => slices, _ => 6.,
            }),
                    ("transition_shift", TransitionShift, match clip.transition_style {
                TransitionStyle::Slice { shift, .. } => shift, _ => 0.,
            }),
            ("transition_fov", TransitionFov, match clip.transition_style {
                TransitionStyle::Flip { fov, .. } | TransitionStyle::CubeRotation { fov, .. } | TransitionStyle::Swap { fov, .. } => fov, _ => 56.738094,
            }),
            ("transition_radius", TransitionRadius, match clip.transition_style {
                TransitionStyle::Swap { radius, .. } => radius, _ => 100.,
            }),
            ("transition_fit", TransitionFit, match clip.transition_style {
                TransitionStyle::Flip { fit, .. } | TransitionStyle::CubeRotation { fit, .. } => fit, _ => 100.,
            }),
            ("transition_shadow", TransitionShadow, match clip.transition_style {
                TransitionStyle::Flip { shadow, .. } | TransitionStyle::CubeRotation { shadow, .. } => shadow, _ => 50.,
            }),
            ("transition_lines", TransitionLines, match clip.transition_style {
                TransitionStyle::RandomLine { lines, .. } => lines, _ => 4000.,
            }),
            ("transition_randomness", TransitionRandomness, match clip.transition_style {
                TransitionStyle::RandomLine { randomness, .. } => randomness, _ => 100.,
            }),
            ("transition_tolerance", TransitionTolerance, match clip.transition_style {
                TransitionStyle::RuleImage { tolerance, .. } => tolerance, _ => 3.,
            }),
        ] {
            if !property.range().contains(&base) {
                return Err(format!("Invalid transform values for clip {}", clip.id));
            }
            let keyframes = clip.keyframes(property);
            if keyframes.iter().any(|keyframe| !keyframe.interpolation.valid() || !clip.accepts_property_value(property, keyframe.value))
                || !valid_channel_modes(keyframes)
                || keyframes.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
            {
                return Err(format!("Invalid {name} keyframes for clip {}", clip.id));
            }
        }
        Ok(())
    }

    /// Each selected item uses its own closest marker (or all of its markers).
    /// Compute offsets from the original start so fractional rates round only once.
    pub(crate) fn split_at_markers(
        &self, selected: &BTreeSet<u64>, nearest: Option<u64>,
    ) -> Result<Option<(EditCommand, Vec<u64>)>, String> {
        let mut id = self.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max().unwrap_or(0);
        let mut remove = Vec::new();
        let mut insert = Vec::new();
        let mut added = Vec::new();
        for track in &self.tracks {
            for clip in track.clips.iter().filter(|clip| selected.contains(&clip.id)) {
                let mut frames = crate::ymmp_animation::markers(clip);
                if frames.is_empty() { continue; }
                if let Some(cursor) = nearest {
                    let offset = *frames.iter().min_by_key(|&&f| (clip.start_frame + f).abs_diff(cursor)).unwrap();
                    frames.clear();
                    frames.push(offset);
                }
                remove.push((track.id, clip.id));
                let mut part = clip.clone();
                for offset in frames {
                    let frame = clip.start_frame + offset;
                    part.duration_frames = frame - part.start_frame;
                    // YMM4 splits marker targets individually, clearing singleton groups.
                    part.group_id = None;
                    split_clip_keys(&mut part, frame, true);
                    insert.push((track.id, part));
                    id = id.checked_add(1).ok_or("Clip ID range is exhausted")?;
                    part = split_clip_right(clip, frame, id)?;
                    added.push(id);
                }
                part.group_id = None;
                insert.push((track.id, part));
            }
        }
        Ok((!remove.is_empty()).then_some((EditCommand::ReplaceClips {
            remove, insert, moves: HashMap::new(),
        }, added)))
    }

    pub(crate) fn pose_boundaries(&self, frame: u64) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|track| track.clips.windows(2))
            .filter(move |pair| pair[1].start_frame == frame && pair[0].start_frame < frame
                && pair[1].duration_frames > 0 && crate::regenerate::matching_poses(&pair[0], &pair[1]))
            .map(|pair| &pair[1])
    }

    pub(crate) fn split_clips(
        &self,
        frame: u64,
        selected: Option<&BTreeSet<u64>>,
    ) -> Result<Option<(EditCommand, Vec<u64>)>, String> {
        let clips = self.tracks.iter().flat_map(|track| &track.clips).collect::<Vec<_>>();
        if let Some(selected) = selected {
            for id in selected {
                if !clips.iter().any(|clip| clip.id == *id) {
                    return Err(format!("Clip {id} not found"));
                }
            }
        }
        let mut targets = Vec::new();
        for track in &self.tracks {
            for clip in &track.clips {
                if selected.is_some_and(|ids| !ids.contains(&clip.id)) || clip.start_frame >= frame {
                    continue;
                }
                let end = clip.start_frame.checked_add(clip.duration_frames)
                    .ok_or_else(|| format!("Clip {} end exceeds timeline range", clip.id))?;
                if frame < end {
                    targets.push((track.id, clip));
                }
            }
        }
        let mut group_ids = BTreeMap::new();
        let mut boundaries = Vec::new();
        for pose in self.pose_boundaries(frame) {
            if selected.is_none_or(|ids| ids.contains(&pose.id)) {
                group_ids.insert(pose.group_id.unwrap(), 0);
                boundaries.push(pose.id);
            }
        }
        if targets.is_empty() && boundaries.is_empty() {
            return Ok(None);
        }
        let mut next_id = clips.iter().map(|clip| clip.id).max().unwrap_or(0);
        for (_, clip) in &targets {
            if let Some(group_id) = clip.group_id {
                group_ids.entry(group_id).or_insert(0);
            }
        }
        let mut next_group_id = clips.iter().filter_map(|clip| clip.group_id).max().unwrap_or(0);
        for group_id in group_ids.values_mut() {
            next_group_id = next_group_id.checked_add(1)
                .ok_or_else(|| "Clip group ID range is exhausted".to_string())?;
            *group_id = next_group_id;
        }
        let mut parts = Vec::with_capacity(targets.len());
        let mut right_ids = Vec::with_capacity(targets.len());
        for (track_id, clip) in targets {
            next_id = next_id.checked_add(1).ok_or_else(|| "Clip ID range is exhausted".to_string())?;
            let right_id = next_id;
            let mut right = split_clip_right(clip, frame, right_id)?;
            if let Some(group_id) = clip.group_id {
                right.group_id = Some(group_ids[&group_id]);
            }
            parts.push((track_id, clip.clone(), right));
            right_ids.push(right_id);
        }
        right_ids.extend(boundaries);
        let mut group_changes = Vec::new();
        for clip in clips {
            if let Some(new_group) = clip.group_id.and_then(|group| group_ids.get(&group)) {
                if clip.start_frame >= frame {
                    group_changes.push((clip.id, clip.group_id, Some(*new_group)));
                }
            }
        }
        Ok(Some((
            EditCommand::SplitClips { parts, group_changes, undo: false },
            right_ids,
        )))
    }

    pub fn execute(&mut self, command: EditCommand) -> Result<EditCommand, String> {
        match command {
            EditCommand::Batch(commands) => {
                let mut working = self.clone();
                let mut inverses = Vec::with_capacity(commands.len());
                for command in commands {
                    inverses.push(working.execute(command)?);
                }
                *self = working;
                inverses.reverse();
                Ok(EditCommand::Batch(inverses))
            }
            EditCommand::RestoreAutoFill { edit, ids } => {
                let redo = self.execute(*edit)?;
                for clip in self.tracks.iter_mut().flat_map(|track| &mut track.clips) {
                    if ids.contains(&clip.id) { clip.geometry_mut().stroke_thickness = None; }
                }
                Ok(redo)
            }
            EditCommand::SetTimelineVideo { size: [width, height], rate: [num, den], background, audio_sample_rate, retimed_tracks } => {
                if !valid_audio_sample_rate(audio_sample_rate) {
                    return Err("音声サンプルレートは8000〜192000 Hzで指定してください。".into());
                }
                Ok(EditCommand::SetTimelineVideo {
                    size: [std::mem::replace(&mut self.width, width), std::mem::replace(&mut self.height, height)],
                    rate: [std::mem::replace(&mut self.frame_rate_num, num), std::mem::replace(&mut self.frame_rate_den, den)],
                    background: std::mem::replace(&mut self.background_argb, background),
                    audio_sample_rate: std::mem::replace(&mut self.audio_sample_rate, audio_sample_rate),
                    retimed_tracks: retimed_tracks.map(|tracks| std::mem::replace(&mut self.tracks, tracks)),
                })
            }
            EditCommand::SetCamera(camera) => {
                if camera.as_ref().is_some_and(|settings| !settings.validate()) {
                    return Err("カメラ設定が範囲外です。".into());
                }
                Ok(EditCommand::SetCamera(std::mem::replace(&mut self.camera, camera)))
            }
            EditCommand::SetPronunciation { pronunciation } => {
                if !valid_pronunciation(&pronunciation) {
                    return Err("Pronunciation terms and readings must not be blank or contain control or line-separator characters".into());
                }
                let previous = std::mem::replace(&mut self.pronunciation, pronunciation);
                Ok(EditCommand::SetPronunciation {
                    pronunciation: previous,
                })
            }
            EditCommand::SetVoiceCharacters { characters } => {
                validate_characters(&characters)?;
                let previous = std::mem::replace(&mut self.voice_characters, characters);
                Ok(EditCommand::SetVoiceCharacters {
                    characters: previous,
                })
            }
            EditCommand::SetClipGroups { groups } => {
                let count = groups.len();
                let updates: std::collections::HashMap<_, _> = groups.into_iter().collect();
                if count != updates.len() || updates.values().any(|&group_id| group_id == Some(0)) {
                    return Err("Invalid clip group assignment".into());
                }
                if self.tracks.iter().flat_map(|track| &track.clips)
                    .filter(|clip| updates.contains_key(&clip.id)).count() != count
                {
                    return Err("Cannot group a clip that does not exist".into());
                }
                let groups = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .filter_map(|clip| updates.get(&clip.id).map(|&group| {
                        (clip.id, std::mem::replace(&mut clip.group_id, group))
                    })).collect();
                Ok(EditCommand::SetClipGroups { groups })
            }
            EditCommand::SetClipPreviewLocks { locks } => {
                let count = locks.len();
                let updates: HashMap<_, _> = locks.into_iter().collect();
                if updates.len() != count || self.tracks.iter().flat_map(|track| &track.clips)
                    .filter(|clip| updates.contains_key(&clip.id)).count() != count
                {
                    return Err("Invalid preview lock selection".into());
                }
                let locks = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .filter_map(|clip| updates.get(&clip.id).map(|&locked| {
                        (clip.id, std::mem::replace(&mut clip.preview_locked, locked))
                    })).collect();
                Ok(EditCommand::SetClipPreviewLocks { locks })
            }
            EditCommand::MoveClips { moves } => {
                let moves = self.move_clips(&moves, 0)?;
                Ok(EditCommand::MoveClips { moves })
            }
            EditCommand::DragClips { moves, layers } => {
                let moves = self.move_clips(&moves, layers)?;
                Ok(EditCommand::DragClips { moves, layers: -layers })
            }
            EditCommand::RippleDelete { clips, moves } => {
                let remove_ids: HashSet<_> = clips.iter().map(|(_, id)| *id).collect();
                if remove_ids.len() != clips.len() {
                    return Err("A clip appears more than once".into());
                }
                if let Some((clip_id, _)) = moves.iter().find(|(id, _)| remove_ids.contains(id)) {
                    return Err(format!("Clip {clip_id} cannot be both removed and moved"));
                }
                self.validate_remove_clips(&clips)?;
                if !moves.is_empty() {
                    self.validate_move_clips(&moves)?;
                }
                let inverse_moves = if moves.is_empty() {
                    Vec::new()
                } else {
                    let EditCommand::MoveClips { moves } = self.execute(EditCommand::MoveClips { moves })? else {
                        unreachable!()
                    };
                    moves
                };
                let EditCommand::AddClips { clips: removed } =
                    self.execute(EditCommand::RemoveClips { clips })? else {
                    unreachable!()
                };
                Ok(EditCommand::RestoreRippleDelete { clips: removed, moves: inverse_moves })
            }
            EditCommand::RestoreRippleDelete { clips, moves } => {
                let remove_ids: HashSet<_> = clips.iter().map(|(_, clip)| clip.id).collect();
                if remove_ids.len() != clips.len() {
                    return Err("A clip appears more than once".into());
                }
                if let Some((clip_id, _)) = moves.iter().find(|(id, _)| remove_ids.contains(id)) {
                    return Err(format!("Clip {clip_id} cannot be both restored and moved"));
                }
                self.validate_add_clips(&clips)?;
                if !moves.is_empty() {
                    self.validate_move_clips(&moves)?;
                }
                let inverse_moves = if moves.is_empty() {
                    Vec::new()
                } else {
                    let EditCommand::MoveClips { moves } = self.execute(EditCommand::MoveClips { moves })? else {
                        unreachable!()
                    };
                    moves
                };
                let EditCommand::RemoveClips { clips: removed } =
                    self.execute(EditCommand::AddClips { clips })? else {
                    unreachable!()
                };
                Ok(EditCommand::RippleDelete { clips: removed, moves: inverse_moves })
            }
            EditCommand::MoveClipGroup { clip_id, start_frame } => {
                let anchor = self.tracks.iter().flat_map(|track| &track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                let group = anchor.group_id;
                let previous = anchor.start_frame;
                let delta = i128::from(start_frame) - i128::from(previous);
                let moves = self.tracks.iter().flat_map(|track| &track.clips)
                    .filter(|clip| clip.id == clip_id || group.is_some() && clip.group_id == group)
                    .map(|clip| {
                        u64::try_from(i128::from(clip.start_frame) + delta)
                            .map(|target| (clip.id, target))
                            .map_err(|_| format!("Clip {} or its keyframes would exceed the timeline range", clip.id))
                    }).collect::<Result<Vec<_>, _>>()?;
                self.execute(EditCommand::MoveClips { moves })?;
                Ok(EditCommand::MoveClipGroup { clip_id, start_frame: previous })
            }
            EditCommand::SetClipSourceStart { clip_id, source_start_frame } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !clip.supports_source_start() {
                    return Err("Source start can only be set on sourced video or audio clips and scene references".into());
                }
                Ok(EditCommand::SetClipSourceStart {
                    clip_id,
                    source_start_frame: std::mem::replace(&mut clip.source_start_frame, source_start_frame),
                })
            }

            EditCommand::ResizeSelection { mut layers, delta, mut playback } => {
                if layers.is_empty() || layers.values().any(|&to| to >= self.tracks.len()) {
                    return Err("移動先のレイヤーがありません。".into());
                }
                if let Some((id, rate, _, echo)) = playback && (!layers.contains_key(&id) || !rate.validate() || !echo.validate()) {
                    return Err("再生速度を変更できません。".into());
                }
                let mut found = 0;
                let mut moving = 0;
                for (layer, track) in self.tracks.iter().enumerate() {
                    for clip in &track.clips {
                        let Some(&to) = layers.get(&clip.id) else { continue };
                        let duration = i128::from(clip.duration_frames).checked_add(delta)
                            .and_then(|n| u64::try_from(n).ok()).filter(|&n| n > 0)
                            .ok_or("アイテムの長さが範囲外です。")?;
                        clip.start_frame.checked_add(duration).ok_or("終了位置が範囲外です。")?;
                        if let Some((id, rate, offset, _)) = playback && id == clip.id
                            && (!clip.supports_echo()
                                || (!clip.supports_source_start() && (rate != clip.playback || offset != clip.source_start_frame))) {
                            return Err("動画・音声ファイルまたは逆再生でないシーンを選択してください。".into());
                        }
                        found += 1;
                        moving += usize::from(to != layer);
                    }
                }
                if found != layers.len() { return Err("アイテムが見つかりません。".into()); }
                let mut moved = Vec::with_capacity(moving);
                for (layer, track) in self.tracks.iter_mut().enumerate() {
                    moved.extend(track.clips.extract_if(.., |clip| {
                        let Some(&to) = layers.get(&clip.id) else { return false };
                        clip.duration_frames = (i128::from(clip.duration_frames) + delta) as u64;
                        if let Some((id, rate, offset, echo)) = &mut playback && *id == clip.id {
                            std::mem::swap(rate, &mut clip.playback);
                            std::mem::swap(offset, &mut clip.source_start_frame);
                            std::mem::swap(echo, &mut clip.echo);
                        }
                        to != layer
                    }).map(|clip| (layer as u64, clip)));
                }
                for (from, clip) in &mut moved {
                    let to = std::mem::replace(layers.get_mut(&clip.id).unwrap(), *from as usize);
                    *from = self.tracks[to].id;
                }
                if !moved.is_empty() { self.insert_validated_clips(moved); }
                Ok(EditCommand::ResizeSelection { layers, delta: -delta, playback })
            }
            EditCommand::SetClipEcho { clip_id, echo } => {
                if !echo.validate() {
                    return Err("Invalid clip echo settings".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !clip.supports_echo() {
                    return Err("Clip echo can only be set on video or audio clips".into());
                }
                Ok(EditCommand::SetClipEcho {
                    clip_id,
                    echo: std::mem::replace(&mut clip.echo, echo),
                })
            }
            EditCommand::SetClipPlayback { clip_id, playback } => {
                if !playback.validate() {
                    return Err("Clip playback speed must be zero or between 0.1 and 100000 percent in either direction".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                let direct_media = matches!(clip.kind, ClipKind::Video | ClipKind::Audio) && clip.source.is_some();
                let scene_playback = clip.scene_ref.is_some();
                if !direct_media && !scene_playback {
                    return Err("Playback speed requires direct media or a scene reference".into());
                }
                Ok(EditCommand::SetClipPlayback {
                    clip_id,
                    playback: std::mem::replace(&mut clip.playback, playback),
                })
            }
            EditCommand::SetAudioTrackIndex { clip_id, index } => {
                if index > 100_000 {
                    return Err("Audio track index must be between 0 and 100000".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
                    || clip.source.is_none() || clip.voice.is_some() || clip.scene_ref.is_some()
                {
                    return Err("Audio track index can only be set on directly sourced video or audio clips".into());
                }
                Ok(EditCommand::SetAudioTrackIndex {
                    clip_id,
                    index: std::mem::replace(&mut clip.audio_track_index, index),
                })
            }
            EditCommand::SetClipAudio { clip_id, sound } => {
                if !sound.validate() {
                    return Err("Invalid clip audio settings".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !matches!(clip.kind, ClipKind::Video | ClipKind::Audio) {
                    return Err("Clip audio can only be set on video or audio clips".into());
                }
                if !clip.volume_keyframes.is_empty() || !clip.pan_keyframes.is_empty() {
                    return Err("音量・左右バランスのアニメーションを解除してから固定値を設定してください。".into());
                }
                Ok(EditCommand::SetClipAudio {
                    clip_id,
                    sound: std::mem::replace(&mut clip.sound, sound),
                })
            }
            EditCommand::SetClipEffects { clip_id, effects } => {
                let clip = self
                    .tracks
                    .iter_mut()
                    .flat_map(|track| track.clips.iter_mut())
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                validate_effects(clip, &effects)?;
                Ok(EditCommand::SetClipEffects {
                    clip_id,
                    effects: std::mem::replace(&mut clip.effects, effects),
                })
            }
            EditCommand::SetVoiceFace { clip_id, face } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id && clip.voice.is_some())
                    .ok_or_else(|| format!("Voice {clip_id} not found"))?;
                if face.as_deref().is_some_and(|face| !face.valid()) {
                    return Err(format!("Invalid voice face for clip {clip_id}"));
                }
                Ok(EditCommand::SetVoiceFace { clip_id, face: std::mem::replace(&mut clip.voice_face, face) })
            }
            EditCommand::SetTransitionEffects { clip_id, side, effects } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id && clip.transition.is_some())
                    .ok_or_else(|| format!("Transition {clip_id} not found"))?;
                validate_transition_effects(clip, &effects)?;
                let stack = clip.effect_stack_mut(side);
                Ok(EditCommand::SetTransitionEffects { clip_id, side, effects: std::mem::replace(stack, effects) })
            }
            EditCommand::SetClipEffectsMany { side, mut changes } => {
                let count = changes.len();
                let ids: BTreeSet<_> = changes.iter().map(|(id, _)| *id).collect();
                if count != ids.len() || changes.iter().any(|(id, effects)| {
                    self.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == *id)
                        .is_none_or(|clip| if clip.transition.is_some() {
                            validate_transition_effects(clip, effects).is_err()
                        } else { validate_effects(clip, effects).is_err() })
                }) {
                    return Err("Invalid clip effect selection".into());
                }
                for (id, effects) in &mut changes {
                    let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                        .find(|clip| clip.id == *id).expect("prevalidated clip");
                    std::mem::swap(clip.effect_stack_mut(side), effects);
                }
                Ok(EditCommand::SetClipEffectsMany { side, changes })
            }
            EditCommand::SetClipFade { clip_id, fade } => {
                if !fade.validate() {
                    return Err("Invalid clip fade".into());
                }
                let clip = self.drawable_mut(clip_id)?;
                Ok(EditCommand::SetClipFade {
                    clip_id,
                    fade: std::mem::replace(&mut clip.fade, fade),
                })
            }
            EditCommand::SetClipTransition { clip_id, transition, style } => {
                if !transition.is_transition_easing() || !style.valid() {
                    return Err("Invalid transition settings".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                let easing = clip.transition.as_mut().ok_or("Clip is not a transition")?;
                let old_transition = std::mem::replace(easing, transition);
                let old_style = std::mem::replace(&mut clip.transition_style, style);
                let mut inverse = vec![EditCommand::SetClipTransition {
                    clip_id, transition: old_transition, style: old_style,
                }];
                if !matches!(style, TransitionStyle::RuleImage { .. }) && clip.transition_rule_file.is_some() {
                    inverse.push(EditCommand::SetTransitionRuleFile {
                        clip_id, file: clip.transition_rule_file.take(),
                    });
                }
                for property in TransformProperty::ALL {
                    if property.is_transition_property() && !clip.supports_property(property) && !clip.keyframes(property).is_empty() {
                        inverse.push(EditCommand::SetTransitionKeyframes {
                            clip_id, property, keys: std::mem::take(clip.keyframes_mut(property)),
                        });
                    }
                }
                Ok(if inverse.len() == 1 { inverse.remove(0) } else { EditCommand::Batch(inverse) })
            }
            EditCommand::SetTransitionRuleFile { clip_id, file } => {
                if file.as_ref().is_some_and(|file| file.trim().is_empty()) {
                    return Err("Invalid transition rule file".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !matches!(clip.transition_style, TransitionStyle::RuleImage { .. }) {
                    return Err("ルール画像を選択してください。".into());
                }
                Ok(EditCommand::SetTransitionRuleFile {
                    clip_id, file: std::mem::replace(&mut clip.transition_rule_file, file),
                })
            }
            EditCommand::SetTransitionKeyframes { clip_id, property, keys } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !property.is_transition_property() || !clip.supports_property(property)
                    || keys.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
                    || keys.iter().any(|key| !key.interpolation.valid() || !clip.accepts_property_value(property, key.value))
                    || !valid_channel_modes(&keys) {
                    return Err("Invalid transition keyframes".into());
                }
                Ok(EditCommand::SetTransitionKeyframes {
                    clip_id, property, keys: std::mem::replace(clip.keyframes_mut(property), keys),
                })
            }

            EditCommand::SetTextStyle { clip_id, style } => {
                if style.as_ref().is_some_and(|style| !style.validate()) {
                    return Err("Invalid text style".into());
                }
                let clip = self
                    .tracks
                    .iter_mut()
                    .flat_map(|track| track.clips.iter_mut())
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !matches!(clip.kind, ClipKind::Text) {
                    return Err("Text style can only be set on text clips".into());
                }
                Ok(EditCommand::SetTextStyle {
                    clip_id,
                    style: std::mem::replace(&mut clip.text_style, style),
                })
            }
            EditCommand::SetClipItemColor { clip_id, color } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                let previous = std::mem::replace(&mut clip.item_color, color);
                Ok(EditCommand::SetClipItemColor { clip_id, color: previous })
            }
            EditCommand::SetClipAlwaysOnTop { clip_id, always_on_top } => {
                let clip = self.drawable_mut(clip_id)?;
                if always_on_top && matches!(clip.kind, ClipKind::Audio) {
                    return Err("Audio clips cannot be always on top".into());
                }
                Ok(EditCommand::SetClipAlwaysOnTop {
                    clip_id,
                    always_on_top: std::mem::replace(&mut clip.always_on_top, always_on_top),
                })
            }
            EditCommand::SetClipDepth { clip_id, depth } => {
                if !depth.validate() {
                    return Err("Clip depth must be between -100000 and 100000".into());
                }
                let clip = self.drawable_mut(clip_id)?;
                Ok(EditCommand::SetClipDepth { clip_id, depth: std::mem::replace(&mut clip.depth, depth) })
            }
            EditCommand::SetClipBlend { clip_id, blend } => {
                let clip = self.drawable_mut(clip_id)?;
                if matches!(clip.kind, ClipKind::Audio) {
                    return Err("Audio clips cannot be blended".into());
                }
                Ok(EditCommand::SetClipBlend { clip_id, blend: std::mem::replace(&mut clip.blend, blend) })
            }
            EditCommand::SetClipFlipHorizontal { clip_id, flip_horizontal } => {
                let clip = self.drawable_mut(clip_id)?;
                if flip_horizontal && matches!(clip.kind, ClipKind::Audio) {
                    return Err("Audio clips cannot be flipped".into());
                }
                Ok(EditCommand::SetClipFlipHorizontal {
                    clip_id,
                    flip_horizontal: std::mem::replace(&mut clip.flip_horizontal, flip_horizontal),
                })
            }
            EditCommand::SetClipClipping { clip_id, clipping } => {
                let clip = self.drawable_mut(clip_id)?;
                Ok(EditCommand::SetClipClipping {
                    clip_id,
                    clipping: std::mem::replace(&mut clip.clipping, clipping),
                })
            }
            EditCommand::SetSpectrumSource { clip_id, source } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !clip.shape.is_some_and(|s| s.kind == ShapeKind::AudioSpectrum) {
                    return Err("音声波形の図形を選択してください。".into());
                }
                Ok(EditCommand::SetSpectrumSource { clip_id, source: std::mem::replace(&mut clip.source, source) })
            }
            EditCommand::SetLinePath { clip_id, path } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !clip.supports_line() || path.as_ref().is_some_and(|p| !p.validate()) {
                    return Err("線の操作点が無効です。".into());
                }
                Ok(EditCommand::SetLinePath { clip_id, path: std::mem::replace(&mut clip.line_path, path) })
            }
            EditCommand::SetClipShape { clip_id, shape } => {
                if !shape.validate() {
                    return Err("Invalid shape dimensions or corner radius".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                clip.check_shape_animation(Some(shape.kind))?;
                if clip.source.is_some() && shape.kind != ShapeKind::AudioSpectrum {
                    return Err("音声波形の音源を解除してください。".into());
                }
                let current = clip.shape.as_mut().ok_or_else(|| format!("Clip {clip_id} is not a shape"))?;
                Ok(EditCommand::SetClipShape { clip_id, shape: std::mem::replace(current, shape) })
            }
            EditCommand::SetLayerItem { clip_id, item } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !valid_layer_item(&item) {
                    return Err(format!("Invalid layer item for clip {clip_id}"));
                }
                if !clip.mask_blur_keyframes.is_empty() && !matches!(item, LayerItem::Effect { .. }) {
                    return Err("部分フィルタのぼかしのアニメーションを解除してください。".into());
                }
                clip.check_shape_animation(match &item {
                    LayerItem::Effect { mask, .. } => Some(mask.kind),
                    _ => None,
                })?;
                let current = clip.layer_item.as_mut().ok_or_else(|| format!("Clip {clip_id} has no layer item"))?;
                Ok(EditCommand::SetLayerItem { clip_id, item: std::mem::replace(current, item) })
            }
            EditCommand::SetClipHidden { clip_id, hidden } => {
                let clip = self
                    .tracks
                    .iter_mut()
                    .flat_map(|track| track.clips.iter_mut())
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                Ok(EditCommand::SetClipHidden {
                    clip_id,
                    hidden: std::mem::replace(&mut clip.hidden, hidden),
                })
            }
            EditCommand::SetPortrait { clip_id, portrait } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if portrait.as_ref().is_some_and(|p| !clip.accepts_portrait(p)) {
                    return Err("立ち絵には画像とキャラクターが必要です".into());
                }
                Ok(EditCommand::SetPortrait {
                    clip_id, portrait: std::mem::replace(&mut clip.portrait, portrait),
                })
            }
            EditCommand::SetClipWaveform { clip_id, enabled } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id && clip.has_waveform_source())
                    .ok_or_else(|| format!("Clip {clip_id} has no waveform source"))?;
                Ok(EditCommand::SetClipWaveform {
                    clip_id, enabled: std::mem::replace(&mut clip.waveform_enabled, enabled),
                })
            }
            EditCommand::SetClipRemark { clip_id, remark } => {
                let clip = self
                    .tracks
                    .iter_mut()
                    .flat_map(|track| track.clips.iter_mut())
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                Ok(EditCommand::SetClipRemark {
                    clip_id,
                    remark: std::mem::replace(&mut clip.remark, remark),
                })
            }
            EditCommand::ReplaceItemFields { changes } => {
                use ItemReplacement::*;
                let count = changes.len();
                let mut updates = HashMap::<_, Vec<_>>::new();
                for (id, change) in changes {
                    updates.entry(id).or_default().push(change);
                }
                let mut found = 0;
                for clip in self.tracks.iter().flat_map(|track| &track.clips) {
                    let Some(changes) = updates.get(&clip.id) else { continue };
                    if !changes.iter().all(|change| match change {
                        PortraitCharacter(character) => !clip.preview_locked
                            && !character.trim().is_empty()
                            && clip.portrait.as_ref().is_some_and(|portrait|
                                clip.accepts_portrait(&PortraitClip {
                                    character: character.clone(),
                                    role: portrait.role,
                                    hide_when_no_speech: portrait.hide_when_no_speech,
                                })),
                        Text(_) => clip.is_caption(),
                        RichText(text, ranges, _) => clip.is_caption() && valid_decorations(text, ranges),
                        RestoreCaption(text, ranges, _, style) => clip.is_caption() && valid_decorations(text, ranges)
                            && style.as_ref().is_none_or(TextStyle::validate),
                        Timer(timer) => clip.timer.is_some() && timer.valid(),
                        Remark(_) => true,
                        PluginEffect(effect) => effect.as_ref().is_none_or(|e| e.valid_for(clip)),
                        Shape(shape) => clip.shape.is_some() && (clip.source.is_none() || shape.kind == ShapeKind::AudioSpectrum)
                            && shape.validate() && clip.check_shape_animation(Some(shape.kind)).is_ok(),
                        CaptionStyle(style) => matches!(clip.kind, ClipKind::Text) && style.as_ref().is_none_or(TextStyle::validate),
                        ImageDisplay { fade, depth, .. } => matches!(clip.kind, ClipKind::Image) && !clip.preview_locked
                            && fade.validate() && depth.validate(),
                        ImagePlacement { x, y, scale } => clip.static_image() && !clip.preview_locked
                            && TransformProperty::PositionX.range().contains(x)
                            && TransformProperty::PositionY.range().contains(y)
                            && TransformProperty::Scale.range().contains(scale),
                        Source(_) => !matches!(clip.kind, ClipKind::Text) && clip.source.is_some(),
                        FaceSource(path) => !path.trim().is_empty() && clip.voice_face.as_ref().is_some_and(|f| f.source.is_some()),
                        TransitionRuleFile(path) => !path.trim().is_empty()
                            && matches!(clip.transition_style, TransitionStyle::RuleImage { .. })
                            && clip.transition_rule_file.is_some(),
                        Effect(index, effect) => effect.validate()
                            && clip.all_effects().nth(*index).is_some_and(|old| old.is_audio() == effect.is_audio())
                            && (effect.is_audio() || effect.supports_visual_kind(
                                if clip.voice_face.is_some() && *index >= clip.effects.len() { ClipKind::Image } else { clip.kind })),
                    }) {
                        return Err("置換対象のアイテムまたは設定が無効です。".into());
                    }
                    found += 1;
                }
                if found != updates.len() {
                    return Err("置換対象のアイテムが見つかりません。".into());
                }
                let mut changes = Vec::with_capacity(count);
                for clip in self.tracks.iter_mut().flat_map(|track| &mut track.clips) {
                    let Some(updates) = updates.remove(&clip.id) else { continue };
                    changes.extend(updates.into_iter().map(|change| (clip.id, match change {
                        PortraitCharacter(character) => PortraitCharacter(std::mem::replace(
                            &mut clip.portrait.as_mut().unwrap().character, character)),
                        Text(text) => {
                            let ranges = remap_decorations(&clip.name, &text, &clip.decorations);
                            let style = crate::caption_layout::refit_dialogue(clip, &text, self.width, self.height);
                            RestoreCaption(std::mem::replace(&mut clip.name, text),
                                std::mem::replace(&mut clip.decorations, ranges), clip.hidden, style)
                        }
                        RichText(text, ranges, hidden) => {
                            let style = crate::caption_layout::refit_dialogue(clip, &text, self.width, self.height);
                            RestoreCaption(std::mem::replace(&mut clip.name, text),
                                std::mem::replace(&mut clip.decorations, ranges),
                                std::mem::replace(&mut clip.hidden, hidden), style)
                        }
                        RestoreCaption(text, ranges, hidden, style) => RestoreCaption(
                            std::mem::replace(&mut clip.name, text),
                            std::mem::replace(&mut clip.decorations, ranges),
                            std::mem::replace(&mut clip.hidden, hidden),
                            style.and_then(|style| clip.text_style.replace(style)),
                        ),
                        Remark(remark) => Remark(std::mem::replace(&mut clip.remark, remark)),
                        PluginEffect(effect) => PluginEffect(std::mem::replace(&mut clip.plugin_effect, effect)),
                        Shape(shape) => Shape(clip.shape.replace(shape).unwrap()),
                        CaptionStyle(style) => CaptionStyle(std::mem::replace(&mut clip.text_style, style)),
                        Timer(timer) => Timer(clip.timer.replace(timer).unwrap()),
                        ImageDisplay { hidden, flip_horizontal, clipping, always_on_top, fade, depth, blend } => ImageDisplay {
                            depth: std::mem::replace(&mut clip.depth, depth),
                            blend: std::mem::replace(&mut clip.blend, blend),
                            fade: std::mem::replace(&mut clip.fade, fade),
                            hidden: std::mem::replace(&mut clip.hidden, hidden),
                            flip_horizontal: std::mem::replace(&mut clip.flip_horizontal, flip_horizontal),
                            clipping: std::mem::replace(&mut clip.clipping, clipping),
                            always_on_top: std::mem::replace(&mut clip.always_on_top, always_on_top),
                        },
                        ImagePlacement { x, y, scale } => ImagePlacement {
                            x: std::mem::replace(&mut clip.position_x, x),
                            y: std::mem::replace(&mut clip.position_y, y),
                            scale: std::mem::replace(&mut clip.scale, scale),
                        },
                        Source(path) => Source(clip.source.replace(path).expect("validated media source")),
                        FaceSource(path) => FaceSource(clip.voice_face.as_mut().unwrap().source.replace(path).expect("validated face source")),
                        TransitionRuleFile(path) => TransitionRuleFile(
                            clip.transition_rule_file.replace(path).expect("validated transition rule file")),
                        Effect(index, effect) =>
                            Effect(index, std::mem::replace(clip.all_effects_mut().nth(index).expect("validated effect slot"), effect)),
                    })));
                }
                changes.reverse();
                Ok(EditCommand::ReplaceItemFields { changes })
            }
            EditCommand::SetClipPosition { clip_id, frame, axes } => {
                if axes.iter().flatten().filter_map(|axis| match axis {
                    PositionValue::Static(value) => Some(*value),
                    PositionValue::Animated(key) => key.map(|key| key.value),
                }).any(|value| !TransformProperty::PositionX.range().contains(&value)) {
                    return Err("Position is outside its supported range".into());
                }
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if clip.preview_locked { return Err("Item is locked in the preview".into()); }
                for (keys, axis) in [&clip.position_x_keyframes, &clip.position_y_keyframes].into_iter().zip(&axes) {
                    if let Some(PositionValue::Animated(key)) = axis {
                        check_bezier_edit(keys, frame, key.map(|k| k.interpolation))?;
                    }
                }
                let mut previous = [None; 2];
                for (((base, keys), axis), old) in [
                    (&mut clip.position_x, &mut clip.position_x_keyframes),
                    (&mut clip.position_y, &mut clip.position_y_keyframes),
                ].into_iter().zip(axes).zip(&mut previous) {
                    *old = axis.map(|axis| match axis {
                        PositionValue::Static(value) => PositionValue::Static(std::mem::replace(base, value)),
                        PositionValue::Animated(new) => {
                            let new = new.map(|key| Keyframe { frame, ..key });
                            let old = match (keys.binary_search_by_key(&frame, |key| key.frame), new) {
                                (Ok(index), Some(new)) => Some(std::mem::replace(&mut keys[index], new)),
                                (Ok(index), None) => Some(keys.remove(index)),
                                (Err(index), Some(new)) => { keys.insert(index, new); None }
                                (Err(_), None) => None,
                            };
                            PositionValue::Animated(old)
                        }
                    });
                }
                Ok(EditCommand::SetClipPosition { clip_id, frame, axes: previous })
            }
            EditCommand::SetKeyframe {
                clip_id,
                property,
                frame,
                value,
            } => {
                let removed = if value.is_none() {
                    self.clip_keyframes(clip_id, property)
                        .and_then(|keys| keys.iter().find(|key| key.frame == frame))
                        .copied()
                } else {
                    None
                };
                let old = self.set_keyframe_value(clip_id, property, frame, value)?;
                if let Some(keyframe) = removed {
                    return Ok(EditCommand::RestoreKeyframe { clip_id, property, keyframe });
                }
                Ok(EditCommand::SetKeyframe {
                    clip_id,
                    property,
                    frame,
                    value: old,
                })
            }
            EditCommand::MoveMarker { clip_id, from, to } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                if !clip.marker_limits(from).is_some_and(|(min, max)| (min..=max).contains(&to)) {
                    return Err("キーフレームを隣のキーフレームやアイテムの端まで移動できません。".into());
                }
                for frame in clip.animation_frames_mut().filter(|frame| **frame == from) {
                    *frame = to;
                }
                Ok(EditCommand::MoveMarker { clip_id, from: to, to: from })
            }
            EditCommand::SetTransformFrame { clip_id, frame, shared, values, effects } => {
                let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                    .find(|clip| clip.id == clip_id).ok_or_else(|| format!("Clip {clip_id} not found"))?;
                for (property, value) in TransformProperty::ALL.into_iter().zip(values) {
                    if let Some((v, _)) = value {
                        if clip.transition.is_some() && !property.is_transition_property() {
                            return Err("シーン切り替えには通常の描画設定を適用できません。".into());
                        }
                        clip.check_property(property)?;
                        if !clip.accepts_property_value(property, v) {
                            return Err("Keyframe value is outside its supported range".into());
                        }
                    }
                }
                let [normal, before, after] = effects;
                if let Some(stack) = &normal { validate_effects(clip, stack)?; }
                for stack in before.iter().chain(&after) { validate_transition_effects(clip, stack)?; }
                let effects = [
                    normal.map(|v| std::mem::replace(&mut clip.effects, v)),
                    before.map(|v| std::mem::replace(&mut clip.transition_before_effects, v)),
                    after.map(|v| std::mem::replace(&mut clip.transition_after_effects, v)),
                ];
                let was_shared = match (clip.shared_keyframes.binary_search(&frame), shared) {
                    (Ok(index), false) => { clip.shared_keyframes.remove(index); true }
                    (Ok(_), true) => true,
                    (Err(index), true) => { clip.shared_keyframes.insert(index, frame); false }
                    (Err(_), false) => false,
                };
                let old = std::array::from_fn(|i| {
                    let keys = clip.keyframes_mut(TransformProperty::ALL[i]);
                    match (keys.binary_search_by_key(&frame, |key| key.frame), values[i]) {
                        (Ok(index), Some((value, interpolation))) => {
                            let old = std::mem::replace(&mut keys[index], Keyframe { frame, value, interpolation });
                            Some((old.value, old.interpolation))
                        }
                        (Ok(index), None) => {
                            let old = keys.remove(index);
                            Some((old.value, old.interpolation))
                        }
                        (Err(index), Some((value, interpolation))) => {
                            keys.insert(index, Keyframe { frame, value, interpolation });
                            None
                        }
                        (Err(_), None) => None,
                    }
                });
                Ok(EditCommand::SetTransformFrame { clip_id, frame, shared: was_shared, values: old, effects })
            }
            EditCommand::RestoreKeyframe { clip_id, property, keyframe } => {
                let inverse = self.execute(EditCommand::SetKeyframe {
                    clip_id, property, frame: keyframe.frame, value: Some(keyframe.value),
                })?;
                self.execute(EditCommand::SetKeyframeInterpolation {
                    clip_id, property, frame: keyframe.frame, interpolation: keyframe.interpolation, end_value: None,
                })?;
                Ok(inverse)
            }
            EditCommand::SetPropertyAnimation { clip_id, property, keys, base } => {
                let clip = self.property_clip_mut(clip_id, property)?;
                clip.check_property(property)?;
                if keys.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
                    || keys.iter().any(|k| !k.interpolation.valid() || !clip.accepts_property_value(property, k.value))
                    || !valid_channel_modes(&keys)
                    || base.is_some_and(|value| !clip.accepts_property_value(property, value)) {
                    return Err("キーフレームまたは移動後の値が範囲外です。".into());
                }
                let keys = std::mem::replace(clip.keyframes_mut(property), keys);
                let auto = base.is_some() && clip.auto_fill(property);
                let base = base.map(|value| clip.replace_transform(property, value));
                let inverse = EditCommand::SetPropertyAnimation { clip_id, property, keys, base };
                Ok(if auto { EditCommand::RestoreAutoFill { edit: Box::new(inverse), ids: vec![clip_id] } } else { inverse })
            }
            EditCommand::SetKeyframeInterpolation { clip_id, property, frame, interpolation, end_value } => {
                if !interpolation.valid() { return Err("補間の周期または制御点が範囲外です。".into()); }
                let clip = self.property_clip_mut(clip_id, property)?;
                clip.check_property(property)?;
                if end_value.is_some_and(|value| !clip.accepts_property_value(property, value)) {
                    return Err("移動後の値が設定範囲を超えます。".into());
                }
                let keys = clip.keyframes_mut(property);
                check_bezier_edit(keys, frame, Some(interpolation))?;
                let index = keys.binary_search_by_key(&frame, |key| key.frame)
                    .map_err(|_| format!("Keyframe at frame {frame} not found"))?;
                if matches!(interpolation, InterpolationMode::GlobalEasing(_))
                    || matches!(keys[0].interpolation, InterpolationMode::GlobalEasing(_))
                {
                    if keys.len() < 2 { return Err("補間イージングには始点と終点が必要です。".into()); }
                    let old = keys.clone();
                    if let Some(value) = end_value {
                        keys.get_mut(index + 1).ok_or("次のキーフレームが必要です。")?.value = value;
                    }
                    for key in keys { key.interpolation = interpolation; }
                    return Ok(EditCommand::SetPropertyAnimation { clip_id, property, keys: old, base: None });
                }
                let end_value = if let Some(value) = end_value {
                    let next = keys.get_mut(index + 1).ok_or("次のキーフレームが必要です。")?;
                    Some(std::mem::replace(&mut next.value, value))
                } else { None };
                let old = std::mem::replace(&mut keys[index].interpolation, interpolation);
                Ok(EditCommand::SetKeyframeInterpolation { clip_id, property, frame, interpolation: old, end_value })
            }
            EditCommand::SetTrackFlags {
                track_id,
                visible,
                muted,
            } => {
                let track = self.track_mut(track_id)?;
                let old_visible = track.visible;
                let old_muted = track.muted;
                track.visible = visible;
                track.muted = muted;
                Ok(EditCommand::SetTrackFlags {
                    track_id,
                    visible: old_visible,
                    muted: old_muted,
                })
            }
            EditCommand::SetTrackFlagsMany(flags) => {
                if flags.iter().any(|(id, _, _)| !self.tracks.iter().any(|track| track.id == *id)) {
                    return Err("選択したレイヤーが見つかりません".into());
                }
                let inverse = flags.into_iter().map(|(track_id, visible, muted)| {
                    let track = self.tracks.iter_mut().find(|track| track.id == track_id).unwrap();
                    let old = (track.id, track.visible, track.muted);
                    track.visible = visible;
                    track.muted = muted;
                    old
                }).collect();
                Ok(EditCommand::SetTrackFlagsMany(inverse))
            }
            EditCommand::SetGrid(grid) => {
                if let Some(grid) = grid { grid.validate()?; }
                Ok(EditCommand::SetGrid(std::mem::replace(&mut self.grid, grid)))
            }
            EditCommand::InsertSceneTemplate { index, scenes } => {
                let count = scenes.len();
                let active = self.selected_timeline_index;
                if count == 0 || index != active + 1 || active > self.additional_scenes.len() {
                    return Err("シーンの挿入先が範囲外です。".into());
                }
                crate::switch_project_scene(self, active, 0);
                for target in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
                    .flat_map(|track| &mut track.clips).filter_map(|clip| clip.scene_ref.as_mut()) {
                    if *target >= index { *target += count; }
                }
                self.additional_scenes.splice(index - 1..index - 1, scenes);
                self.selected_timeline_index = index;
                crate::switch_project_scene(self, 0, index);
                Ok(EditCommand::RemoveSceneTemplate { index, count })
            }
            EditCommand::RemoveSceneTemplate { index, count } => {
                if index == 0 || index != self.selected_timeline_index || count == 0
                    || index - 1 + count > self.additional_scenes.len() {
                    return Err("シーンの挿入を取り消せません。".into());
                }
                crate::switch_project_scene(self, index, 0);
                let scenes = self.additional_scenes.drain(index - 1..index - 1 + count).collect();
                for target in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
                    .flat_map(|track| &mut track.clips).filter_map(|clip| clip.scene_ref.as_mut()) {
                    if *target >= index + count { *target -= count; }
                }
                self.selected_timeline_index = index - 1;
                crate::switch_project_scene(self, 0, index - 1);
                Ok(EditCommand::InsertSceneTemplate { index, scenes })
            }
            EditCommand::DeleteScene { index, select } => {
                let active = self.selected_timeline_index;
                let last = self.additional_scenes.len();
                if index > last || active > last || select >= last {
                    return Err("削除できるシーンがありません。".into());
                }
                crate::switch_project_scene(self, active, 0);
                // Keep project-wide dictionaries and settings on the root.
                if index == 0 { self.exchange_root(); }
                let scene = self.additional_scenes.remove(index.saturating_sub(1));
                let mut references = Vec::new();
                for (s, timeline) in std::iter::once(&mut self.tracks).chain(self.additional_scenes.iter_mut().map(|s| &mut s.tracks)).enumerate() {
                    for (t, track) in timeline.iter_mut().enumerate() {
                        for i in (0..track.clips.len()).rev() {
                            if let Some(target) = &mut track.clips[i].scene_ref {
                                if *target == index {
                                    references.push((s, t, i, track.clips.remove(i)));
                                } else if *target > index { *target -= 1; }
                            }
                        }
                    }
                }
                self.selected_timeline_index = select;
                crate::switch_project_scene(self, 0, self.selected_timeline_index);
                Ok(EditCommand::RestoreScene { index, active, scene: Box::new(scene), references })
            }
            EditCommand::RestoreScene { index, active, scene, references } => {
                let count = self.additional_scenes.len() + 1;
                if index > count || active > count || self.selected_timeline_index >= count {
                    return Err("シーンを復元できません。".into());
                }
                let select = self.selected_timeline_index;
                crate::switch_project_scene(self, select, 0);
                for clip in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
                    .flat_map(|track| &mut track.clips) {
                    if let Some(target) = &mut clip.scene_ref && *target >= index { *target += 1; }
                }
                for (s, t, i, clip) in references.into_iter().rev() {
                    let tracks = if s == 0 { &mut self.tracks } else { &mut self.additional_scenes[s - 1].tracks };
                    tracks[t].clips.insert(i, clip);
                }
                self.additional_scenes.insert(index.saturating_sub(1), *scene);
                if index == 0 { self.exchange_root(); }
                self.selected_timeline_index = active;
                crate::switch_project_scene(self, 0, active);
                Ok(EditCommand::DeleteScene { index, select })
            }
            EditCommand::SwapScenes { left } => {
                let active = self.selected_timeline_index;
                if left >= self.additional_scenes.len() || active > self.additional_scenes.len() {
                    return Err("シーンの移動先が範囲外です。".into());
                }
                // Timeline contents live in the root while editing; titles stay in tab order.
                crate::switch_project_scene(self, active, 0);
                if left == 0 {
                    self.exchange_root();
                } else {
                    self.additional_scenes.swap(left - 1, left);
                }
                self.selected_timeline_index = swapped_index(active, left);
                crate::switch_project_scene(self, 0, self.selected_timeline_index);
                for clip in self.tracks.iter_mut().chain(self.additional_scenes.iter_mut().flat_map(|s| &mut s.tracks))
                    .flat_map(|track| &mut track.clips) {
                    if let Some(index) = &mut clip.scene_ref { *index = swapped_index(*index, left); }
                }
                Ok(EditCommand::SwapScenes { left })
            }
            EditCommand::RenameScene { index, title } => {
                let scene = if index == 0 { self } else {
                    self.additional_scenes.get_mut(index - 1)
                        .ok_or_else(|| format!("Scene index {index} is out of range"))?
                };
                let title = std::mem::replace(&mut scene.title, title);
                Ok(EditCommand::RenameScene { index, title })
            }
            EditCommand::SetSceneReference { track_id, clip_id, owner, target } => {
                if owner > self.additional_scenes.len() || target > self.additional_scenes.len() {
                    return Err("Scene index is out of range".into());
                }
                if self.scene_reaches(target, owner) {
                    return Err("Scene reference would create a cycle".into());
                }
                let clip = self.clip_mut(track_id, clip_id)?;
                let current = clip.scene_ref.as_mut().ok_or("Clip does not reference a scene")?;
                let target = std::mem::replace(current, target);
                Ok(EditCommand::SetSceneReference { track_id, clip_id, owner, target })
            }
            EditCommand::SetTrackSettings {
                track_id,
                name,
                color_argb,
                volume,
            } => {
                if !volume.is_finite() || !(0.0..=10_000.0).contains(&volume) {
                    return Err("Track volume must be finite and between 0 and 10000".into());
                }
                let track = self.track_mut(track_id)?;
                let old_name = std::mem::replace(&mut track.name, name);
                let old_color_argb = std::mem::replace(&mut track.color_argb, color_argb);
                let old_volume = std::mem::replace(&mut track.volume, volume);
                Ok(EditCommand::SetTrackSettings {
                    track_id,
                    name: old_name,
                    color_argb: old_color_argb,
                    volume: old_volume,
                })
            }
            EditCommand::SetTrackMixer { track_id, volume, audio } => {
                if !volume.is_finite() || !(0.0..=10_000.0).contains(&volume) || !audio.validate() {
                    return Err("Track mixer settings are invalid".into());
                }
                let track = self.track_mut(track_id)?;
                let old_volume = std::mem::replace(&mut track.volume, volume);
                let old_audio = std::mem::replace(&mut track.audio, audio);
                Ok(EditCommand::SetTrackMixer { track_id, volume: old_volume, audio: old_audio })
            }
            EditCommand::SetTrackStateMany(states) => {
                if states.iter().any(|(id, _, _, volume, _, _)| {
                    !volume.is_finite() || !(0.0..=10_000.0).contains(volume)
                        || !self.tracks.iter().any(|track| track.id == *id)
                }) {
                    return Err("レイヤー設定が無効です".into());
                }
                let inverse = states.into_iter().map(|(track_id, name, color_argb, volume, visible, muted)| {
                    let track = self.tracks.iter_mut().find(|track| track.id == track_id).unwrap();
                    let old = (track.id, std::mem::replace(&mut track.name, name),
                        std::mem::replace(&mut track.color_argb, color_argb),
                        std::mem::replace(&mut track.volume, volume),
                        std::mem::replace(&mut track.visible, visible),
                        std::mem::replace(&mut track.muted, muted));
                    old
                }).collect();
                Ok(EditCommand::SetTrackStateMany(inverse))
            }
            EditCommand::MoveTracks { track_ids, delta } => {
                let mut indices = self.track_indices(&track_ids)?;
                if indices.iter().any(|i| i.checked_add_signed(delta).is_none_or(|to| to >= self.tracks.len())) {
                    return Err("移動先のレイヤーがありません".into());
                }
                if delta > 0 { indices.reverse(); }
                for from in indices {
                    let to = from.wrapping_add_signed(delta);
                    if from < to {
                        self.tracks[from..=to].rotate_left(1);
                    } else {
                        self.tracks[to..=from].rotate_right(1);
                    }
                }
                Ok(EditCommand::MoveTracks { track_ids, delta: -delta })
            }
            EditCommand::RemoveTracks { track_ids } => {
                let indices = self.track_indices(&track_ids)?;
                let tracks = indices.into_iter().rev().map(|i| (i, self.tracks.remove(i))).collect();
                Ok(EditCommand::RestoreTracks { tracks })
            }
            EditCommand::RestoreTracks { tracks } => {
                let track_ids = tracks.iter().map(|(_, track)| track.id).collect::<BTreeSet<_>>();
                if track_ids.len() != tracks.len() || self.tracks.iter().any(|track| track_ids.contains(&track.id))
                    || tracks.iter().rev().enumerate().any(|(n, (i, _))| *i > self.tracks.len() + n)
                {
                    return Err("削除したレイヤーを復元できません".into());
                }
                for (index, track) in tracks.into_iter().rev() { self.tracks.insert(index, track); }
                Ok(EditCommand::RemoveTracks { track_ids })
            }
            EditCommand::SetTransform {
                clip_id,
                property,
                value,
            } => {
                if !value.is_finite() {
                    return Err("Transform value must be finite".into());
                }
                if !property.range().contains(&value) {
                    return Err("Transform value is outside its supported range".into());
                }
                let old_value = if let Some(clip_id) = clip_id {
                    let clip = self.property_clip_mut(clip_id, property)?;
                    clip.check_property(property)?;
                    if !clip.accepts_property_value(property, value) {
                        return Err("Transform value is outside its supported range".into());
                    }
                    let auto = clip.auto_fill(property);
                    let old = clip.replace_transform(property, value);
                    if auto {
                        let edit = EditCommand::SetTransform { clip_id: Some(clip_id), property, value: old };
                        return Ok(EditCommand::RestoreAutoFill { edit: Box::new(edit), ids: vec![clip_id] });
                    }
                    old
                } else {
                    let current = match property {
                        TransformProperty::Scale => &mut self.scale,
                        TransformProperty::PositionX => &mut self.position_x,
                        TransformProperty::PositionY => &mut self.position_y,
                        TransformProperty::PositionZ => return Err("Z position requires a clip".into()),
                        TransformProperty::TextSize | TransformProperty::TextHeight | TransformProperty::TextSpacing
                        | TransformProperty::TextWidth => return Err("テキストを選択してください。".into()),
                        TransformProperty::Opacity => &mut self.opacity,
                        TransformProperty::Rotation => &mut self.rotation,
                        TransformProperty::StrokeThickness => return Err("輪郭線には図形が必要です。".into()),
                        TransformProperty::ShapeWidth | TransformProperty::ShapeHeight => return Err("寸法には図形が必要です。".into()),
                        TransformProperty::CenterAngle | TransformProperty::CenterAngleBase => return Err("扇形には図形が必要です。".into()),
                        TransformProperty::SuperformulaM | TransformProperty::SuperformulaN => return Err("スーパー多角形には図形が必要です。".into()),
                        TransformProperty::LineLengthRate | TransformProperty::LineDashOffset | TransformProperty::LineThickness =>
                            return Err("直線の図形が必要です。".into()),
                        TransformProperty::ShapeRound | TransformProperty::Dent => return Err("角丸半径・へこみには図形が必要です。".into()),
                        TransformProperty::MaskBlur => return Err("マスクのぼかしには部分フィルタが必要です。".into()),
                        TransformProperty::Volume | TransformProperty::Pan | TransformProperty::Speed => return Err("音声または動画を選択してください。".into()),
                        TransformProperty::TransitionAngle | TransformProperty::TransitionFadeStart
                        | TransformProperty::TransitionSlices | TransformProperty::TransitionShift
                        | TransformProperty::TransitionFov | TransformProperty::TransitionFit | TransformProperty::TransitionShadow
                        | TransformProperty::TransitionRadius | TransformProperty::TransitionLines
                        | TransformProperty::TransitionRandomness | TransformProperty::TransitionTolerance =>
                            return Err("シーン切り替えを選択してください。".into()),
                    };
                    let old = *current;
                    *current = value;
                    old
                };
                Ok(EditCommand::SetTransform {
                    clip_id,
                    property,
                    value: old_value,
                })
            }
            EditCommand::SetTransformGroup { property, frame, edits } => {
                let mut updates = HashMap::with_capacity(edits.len());
                for (id, edit) in edits {
                    if updates.insert(id, edit).is_some() {
                        return Err("Transform value is outside its supported range".into());
                    }
                }
                if updates.is_empty() {
                    return Err("Transform value is outside its supported range".into());
                }
                let mut found = 0;
                for clip in self.tracks.iter().flat_map(|track| &track.clips) {
                    if let Some(edit) = updates.get(&clip.id) {
                        clip.check_property(property)?;
                        if let PositionValue::Animated(key) = edit {
                            check_bezier_edit(clip.keyframes(property), frame, key.map(|k| k.interpolation))?;
                        }
                        let valid = match edit {
                            PositionValue::Static(v) => clip.accepts_property_value(property, *v),
                            PositionValue::Animated(Some(k)) => k.frame == frame && k.interpolation.valid()
                                && clip.accepts_property_value(property, k.value),
                            PositionValue::Animated(None) => true,
                        };
                        if !valid { return Err("Transform value is outside its supported range".into()); }
                        if clip.preview_locked || clip.transition.is_some() {
                            return Err("Transform target is missing, locked, or transitioning".into());
                        }
                        found += 1;
                    }
                }
                if found != updates.len() {
                    return Err("Transform target is missing, locked, or transitioning".into());
                }

                let mut inverse = Vec::with_capacity(updates.len());
                let mut auto = Vec::new();
                for clip in self.tracks.iter_mut().flat_map(|track| &mut track.clips) {
                    let Some(edit) = updates.remove(&clip.id) else { continue };
                    if matches!(edit, PositionValue::Static(_)) && clip.auto_fill(property) { auto.push(clip.id); }
                    let previous = match edit {
                        PositionValue::Static(value) => PositionValue::Static(clip.replace_transform(property, value)),
                        PositionValue::Animated(key) => {
                            let keys = clip.keyframes_mut(property);
                            let index = keys.binary_search_by_key(&frame, |key| key.frame);
                            let old = index.ok().map(|index| keys[index]);
                            match (index, key) {
                                (Ok(index), Some(key)) => keys[index] = key,
                                (Ok(index), None) => { keys.remove(index); }
                                (Err(index), Some(key)) => keys.insert(index, key),
                                (Err(_), None) => {}
                            }
                            PositionValue::Animated(old)
                        }
                    };
                    inverse.push((clip.id, previous));
                }
                inverse.reverse();
                let inverse = EditCommand::SetTransformGroup { property, frame, edits: inverse };
                Ok(if auto.is_empty() { inverse } else { EditCommand::RestoreAutoFill { edit: Box::new(inverse), ids: auto } })
            }
            EditCommand::DialoguePlacement { edit, mut durations } => {
                // The wrapped edit only adds/removes new dialogue, never the existing bases.
                for &(track, id, duration) in &durations {
                    let base = self.clip_mut(track, id)?;
                    if duration == 0 || base.start_frame.checked_add(duration).is_none() {
                        return Err("立ち絵の長さがタイムラインの範囲外です。".into());
                    }
                }
                let inverse = self.execute(*edit)?;
                for (track, id, duration) in &mut durations {
                    std::mem::swap(&mut self.clip_mut(*track, *id)?.duration_frames, duration);
                }
                Ok(EditCommand::DialoguePlacement { edit: Box::new(inverse), durations })
            }
            EditCommand::AddTracks { tracks } => {
                // Generated dialogue, portraits and subtitles precede the editor's spare rows.
                self.execute(EditCommand::InsertTracks { index: self.used_layers(), tracks })
            }
            EditCommand::InsertTracks { index, mut tracks } => {
                if index > self.tracks.len() {
                    return Err(format!("Track index {index} is out of range"));
                }
                if tracks.is_empty() {
                    return Err("No tracks to add".into());
                }
                let mut track_ids = self.tracks.iter().map(|existing| existing.id).collect::<HashSet<_>>();
                let mut clip_ids = self.tracks.iter().flat_map(|existing| &existing.clips)
                    .map(|clip| clip.id).collect::<HashSet<_>>();
                for track in &mut tracks {
                    if !track_ids.insert(track.id) {
                        return Err(format!("Track {} already exists", track.id));
                    }
                    for clip in &track.clips {
                        validate_clip(clip)?;
                        if !clip_ids.insert(clip.id) {
                            return Err(format!("Clip {} already exists", clip.id));
                        }
                    }
                    track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
                }
                let track_ids = tracks.iter().map(|track| track.id).collect();
                self.tracks.splice(index..index, tracks);
                Ok(EditCommand::RemoveTracksAt { index, track_ids })
            }
            EditCommand::RemoveTracksAt { index, track_ids } => {
                let range = index..index.saturating_add(track_ids.len());
                if self.tracks.get(range.clone()).is_none_or(|tracks|
                    !tracks.iter().map(|track| track.id).eq(track_ids.iter().copied()))
                {
                    return Err("Layer order changed".into());
                }
                let tracks = self.tracks.drain(range).collect();
                Ok(EditCommand::InsertTracks { index, tracks })
            }
            EditCommand::PasteLayers { index, layers } => {
                if layers.is_empty() || layers.iter().all(Vec::is_empty) {
                    return Err("No clips to paste".into());
                }
                if index > self.tracks.len() {
                    return Err(format!("Track index {index} is out of range"));
                }

                let reused = self.tracks[index..].iter().take(layers.len()).take_while(|t| t.clips.is_empty()).count();
                let insert_count = layers.len() - reused;
                if index + layers.len() > 1000 || self.used_layers() + insert_count > 1000 {
                    return Err("Project cannot contain more than 1000 user layers".into());
                }
                let last = self.tracks.iter().map(|t| t.id).max().unwrap_or(0);
                last.checked_add(insert_count as u64).ok_or("Track ID range is exhausted")?;
                let mut ids: HashSet<_> = self.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
                for clip in layers.iter().flatten() {
                    validate_clip(clip)?;
                    if !ids.insert(clip.id) { return Err(format!("Clip {} already exists", clip.id)); }
                }
                let mut layers = layers;
                for clips in &mut layers { clips.sort_by_key(|clip| (clip.start_frame, clip.id)); }
                let inserted = layers.drain(reused..).enumerate().map(|(i, clips)| Track {
                    clips, ..Track::empty_layer(last + i as u64 + 1)
                }).collect();
                self.execute(EditCommand::RestorePasteLayers { index, reused: layers, inserted })
            }
            EditCommand::RestorePasteLayers { index, reused, inserted } => {
                let at = index + reused.len();
                let end = at + inserted.len();
                let Some(rows) = self.tracks.get_mut(index..at) else { return Err("Layer order changed".into()) };
                if rows.iter().any(|t| !t.clips.is_empty()) { return Err("Layer is occupied".into()); }
                for (track, clips) in rows.iter_mut().zip(reused) { track.clips = clips; }
                self.tracks.splice(at..at, inserted);
                let track_ids = self.tracks[index..end].iter().map(|t| t.id).collect();
                Ok(EditCommand::UndoPasteLayers { index, reused: at - index, track_ids })
            }
            EditCommand::UndoPasteLayers { index, reused, track_ids } => {
                let end = index + track_ids.len();
                let Some(rows) = self.tracks.get_mut(index..end) else { return Err("Layer order changed".into()) };
                if !rows.iter().map(|t| t.id).eq(track_ids) { return Err("Layer order changed".into()); }
                // Later edits may refer to inserted IDs even after viewport growth.
                let inserted = self.tracks.drain(index + reused..end).collect();
                let reused = self.tracks[index..index + reused].iter_mut().map(|t| std::mem::take(&mut t.clips)).collect();
                Ok(EditCommand::RestorePasteLayers { index, reused, inserted })
            }
            EditCommand::AddClips { clips } => {
                self.validate_add_clips(&clips)?;
                let inverse = clips.iter().map(|(track_id, clip)| (*track_id, clip.id)).collect();
                self.insert_validated_clips(clips);
                Ok(EditCommand::RemoveClips { clips: inverse })
            }
            EditCommand::RemoveClips { clips } => {
                self.validate_remove_clips(&clips)?;
                let mut removed = Vec::with_capacity(clips.len());
                for (track_id, clip_id) in clips {
                    let target = self.track_mut(track_id)?;
                    let index = target.clips.iter().position(|clip| clip.id == clip_id).unwrap();
                    removed.push((track_id, target.clips.remove(index)));
                }
                Ok(EditCommand::AddClips { clips: removed })
            }
            EditCommand::ReplaceClips { remove, insert, mut moves } => {
                if remove.is_empty() || insert.is_empty() {
                    return Err("置換には削除対象と追加対象の両方が必要です。".into());
                }

                let remove_ids: HashMap<_, _> = remove.iter().map(|&(track, id)| (id, track)).collect();
                if remove_ids.len() != remove.len() {
                    return Err("削除するアイテムが重複しています。".into());
                }
                let mut incoming = HashMap::with_capacity(insert.len());
                let mut ranges = HashMap::<u64, Vec<_>>::new();
                for (track_id, clip) in &insert {
                    validate_clip(clip)?;
                    if incoming.insert(clip.id, *track_id).is_some() {
                        return Err(format!("クリップ {} の追加指定が重複しています。", clip.id));
                    }
                    ranges.entry(*track_id).or_default().push((clip.start_frame, clip.start_frame + clip.duration_frames));
                }
                let mut found = HashSet::with_capacity(remove.len() + moves.len());
                for track in &self.tracks {
                    let mut old = Vec::new();
                    let mut new = ranges.remove(&track.id).unwrap_or_default();
                    for clip in &track.clips {
                        if incoming.contains_key(&clip.id) && !remove_ids.contains_key(&clip.id) {
                            return Err(format!("クリップ {} は既に存在します。", clip.id));
                        }
                        if let Some(&start) = moves.get(&clip.id) {
                            clip.validate_move(start)?;
                            new.push((start, start + clip.duration_frames));
                        } else if let Some(&id) = remove_ids.get(&clip.id) {
                            if track.id != id { return Err("置換対象のレイヤーが一致しません。".into()); }
                        } else { continue; }
                        if !found.insert(clip.id) { return Err("アイテムのIDが重複しています。".into()); }
                        old.push((clip.start_frame, clip.start_frame.saturating_add(clip.duration_frames)));
                    }
                    // Both directions must be valid: a shorter take must not make Undo impossible.
                    for mut spans in [old, new] {
                        if spans.is_empty() { continue; }
                        spans.sort_unstable();
                        if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                            return Err("置換対象のアイテム同士が重なります。".into());
                        }
                        for clip in &track.clips {
                            if found.contains(&clip.id) { continue; }
                            let i = spans.partition_point(|&(_, end)| end <= clip.start_frame);
                            if spans.get(i).is_some_and(|&(start, _)| start < clip.start_frame.saturating_add(clip.duration_frames)) {
                                return Err("別のアイテムと重なります。先に空きを作ってください。".into());
                            }
                        }
                    }
                }
                if found.len() != remove.len() + moves.len() || !ranges.is_empty() {
                    return Err("置換対象のアイテムまたはレイヤーが見つかりません。".into());
                }
                let inverse = insert.iter().map(|(track, clip)| (*track, clip.id)).collect();
                let mut removed = Vec::with_capacity(remove.len());
                for track in &mut self.tracks {
                    removed.extend(track.clips.extract_if(.., |clip| remove_ids.contains_key(&clip.id))
                        .map(|clip| (track.id, clip)));
                    for clip in &mut track.clips {
                        if let Some(start) = moves.get_mut(&clip.id) {
                            *start = clip.move_to(*start);
                        }
                    }
                }
                self.insert_validated_clips(insert);
                Ok(EditCommand::ReplaceClips { remove: inverse, insert: removed, moves })
            }
            EditCommand::AddClip { track_id, clip } => {
                validate_clip(&clip)?;
                let clip_id = clip.id;
                if self.tracks.iter().flat_map(|track| &track.clips).any(|existing| existing.id == clip_id) {
                    return Err(format!("Clip {clip_id} already exists"));
                }
                let target = self.track_mut(track_id)?;
                target.clips.push(clip);
                target.clips.sort_by_key(|item| (item.start_frame, item.id));
                Ok(EditCommand::RemoveClip {
                    track_id,
                    clip_id,
                })
            }
            EditCommand::RemoveClip { track_id, clip_id } => {
                let target = self.track_mut(track_id)?;
                let index = target
                    .clips
                    .iter()
                    .position(|item| item.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found"))?;
                let clip = target.clips.remove(index);
                Ok(EditCommand::AddClip { track_id, clip })
            }
            EditCommand::TrimClip {
                track_id,
                clip_id,
                duration_frames,
            } => {
                if duration_frames == 0 {
                    return Err("Clip duration must be positive".into());
                }
                let clip = self.clip_mut(track_id, clip_id)?;
                let old_duration = clip.duration_frames;
                if clip.start_frame.checked_add(duration_frames).is_none() {
                    return Err("Clip end exceeds timeline range".into());
                }
                clip.duration_frames = duration_frames;
                Ok(EditCommand::TrimClip {
                    track_id,
                    clip_id,
                    duration_frames: old_duration,
                })
            }
            EditCommand::SplitClips { parts, group_changes, undo } => {
                if parts.is_empty() && group_changes.is_empty() {
                    return Err("No clips to split".into());
                }
                let existing = self.tracks.iter().flat_map(|track| &track.clips)
                    .map(|clip| clip.id).collect::<HashSet<_>>();
                let mut ids = HashSet::new();
                for (track_id, original, right) in &parts {
                    if !ids.insert(original.id) || !ids.insert(right.id) {
                        return Err("Split contains duplicate clip IDs".into());
                    }
                    let track = self.tracks.iter().find(|track| track.id == *track_id)
                        .ok_or_else(|| format!("Track {track_id} not found"))?;
                    let left_count = track.clips.iter().filter(|clip| clip.id == original.id).count();
                    let right_count = track.clips.iter().filter(|clip| clip.id == right.id).count();
                    if (!undo && (left_count != 1 || right_count != 0 || existing.contains(&right.id)))
                        || (undo && (left_count != 1 || right_count != 1))
                    {
                        return Err(format!("Split clips are not present uniquely on track {track_id}"));
                    }
                    let end_frame = original.start_frame.checked_add(original.duration_frames)
                        .ok_or_else(|| "Clip end exceeds timeline range".to_string())?;
                    if right.start_frame <= original.start_frame
                        || right.start_frame >= end_frame
                        || right.start_frame.checked_add(right.duration_frames) != Some(end_frame)
                    {
                        return Err(format!("Invalid split range for clip {}", original.id));
                    }
                    if matches!(original.kind, ClipKind::Audio | ClipKind::Video) && !crate::speed::animated(original) {
                        let offset = right.start_frame - original.start_frame;
                        let expected = original.source_start_frame.checked_add(source_frame_offset(offset, original.playback)?)
                            .ok_or_else(|| "Clip source range exceeds frame range".to_string())?;
                        if right.source_start_frame != expected {
                            return Err(format!("Invalid source offset for split clip {}", original.id));
                        }
                    }
                    validate_clip(original)?;
                    validate_clip(right)?;
                }
                let mut group_ids = HashSet::new();
                for (clip_id, old_group, new_group) in &group_changes {
                    if !group_ids.insert(*clip_id) {
                        return Err(format!("Clip {clip_id} appears more than once in group changes"));
                    }
                    let expected = if undo { new_group } else { old_group };
                    let found = self.tracks.iter().flat_map(|track| &track.clips)
                        .filter(|clip| clip.id == *clip_id).collect::<Vec<_>>();
                    if found.len() != 1 || found[0].group_id != *expected {
                        return Err(format!("Clip {clip_id} group assignment changed"));
                    }
                }
                if undo {
                    for (track_id, original, right) in &parts {
                        let track = self.track_mut(*track_id)?;
                        let left_index = track.clips.iter().position(|clip| clip.id == original.id).unwrap();
                        let right_index = track.clips.iter().position(|clip| clip.id == right.id).unwrap();
                        track.clips[left_index] = original.clone();
                        track.clips.remove(right_index);
                        track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
                    }
                } else {
                    for (track_id, original, right) in &parts {
                        let track = self.track_mut(*track_id)?;
                        let index = track.clips.iter().position(|clip| clip.id == original.id).unwrap();
                        let mut left = split_clip_left(original, right.start_frame);
                        left.duration_frames = right.start_frame - original.start_frame;
                        track.clips[index] = left;
                        track.clips.push(right.clone());
                        track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
                    }
                }
                for &(clip_id, old_group, new_group) in &group_changes {
                    let clip = self.tracks.iter_mut().flat_map(|track| &mut track.clips)
                        .find(|clip| clip.id == clip_id).unwrap();
                    clip.group_id = if undo { old_group } else { new_group };
                }
                Ok(EditCommand::SplitClips { parts, group_changes, undo: !undo })
            }
            EditCommand::SplitClip {
                track_id,
                clip_id,
                frame,
                right_id,
            } => {
                if self.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == right_id) {
                    return Err(format!("Clip {right_id} already exists"));
                }
                let target = self.track_mut(track_id)?;
                let index = target.clips.iter().position(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("Clip {clip_id} not found on track {track_id}"))?;
                let original = target.clips[index].clone();
                let right = split_clip_right(&original, frame, right_id)?;
                let mut left = split_clip_left(&original, frame);
                left.duration_frames = frame - original.start_frame;
                target.clips[index] = left;
                target.clips.push(right);
                target.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
                Ok(EditCommand::RestoreSplit { track_id, clip: original, frame, right_id })
            }
            EditCommand::RestoreSplit { track_id, clip, frame, right_id } => {
                validate_clip(&clip)?;
                let target = self.track_mut(track_id)?;
                let left_index = target.clips.iter().position(|item| item.id == clip.id)
                    .ok_or_else(|| format!("Clip {} not found on track {track_id}", clip.id))?;
                let right_index = target.clips.iter().position(|item| item.id == right_id)
                    .ok_or_else(|| format!("Clip {right_id} not found on track {track_id}"))?;
                target.clips[left_index] = clip.clone();
                target.clips.remove(right_index);
                target.clips.sort_by_key(|item| (item.start_frame, item.id));
                Ok(EditCommand::SplitClip { track_id, clip_id: clip.id, frame, right_id })
            }
            EditCommand::TrimClipStart { track_id, clip_id, start_frame } => {
                let clip = self.clip_mut(track_id, clip_id)?;
                let end_frame = clip.start_frame.checked_add(clip.duration_frames)
                    .ok_or_else(|| "Clip end exceeds timeline range".to_string())?;
                if start_frame >= end_frame {
                    return Err("Clip start must be before its end".into());
                }
                if crate::speed::animated(clip) && end_frame - start_frame > 4_000_000 {
                    return Err("Animated speed clips cannot exceed 4,000,000 frames".into());
                }
                let old_start = clip.start_frame;
                let old_duration = clip.duration_frames;
                let old_source_start = clip.source_start_frame;
                let old_speed_offset = clip.speed_offset;
                let old_speed_reverse = clip.speed_reverse;
                if crate::speed::animated(clip) && clip.supports_speed() {
                    let original = clip.clone();
                    crate::speed::advance(&original, clip, (i128::from(start_frame) - i128::from(old_start)) as f64);
                } else if matches!(clip.kind, ClipKind::Audio | ClipKind::Video) {
                    let offset = source_frame_offset(old_start.abs_diff(start_frame), clip.playback)?;
                    clip.source_start_frame = if start_frame < old_start {
                        old_source_start.checked_sub(offset)
                            .ok_or_else(|| "Clip source cannot extend before its source start".to_string())?
                    } else {
                        old_source_start.checked_add(offset)
                            .ok_or_else(|| "Clip source range exceeds frame range".to_string())?
                    };
                }
                clip.start_frame = start_frame;
                clip.duration_frames = end_frame - start_frame;
                self.track_mut(track_id)?.clips.sort_by_key(|item| (item.start_frame, item.id));
                Ok(EditCommand::RestoreTrimClipStart {
                    track_id, clip_id, start_frame: old_start, duration_frames: old_duration,
                    source_start_frame: old_source_start, speed_offset: old_speed_offset, speed_reverse: old_speed_reverse,
                })
            }
            EditCommand::RestoreTrimClipStart {
                track_id, clip_id, start_frame, duration_frames, source_start_frame, speed_offset, speed_reverse,
            } => {
                if duration_frames == 0 || start_frame.checked_add(duration_frames).is_none() || !speed_offset.is_finite()
                    || duration_frames > 4_000_000 && (
                        speed_offset != 0.0 || speed_reverse.is_some()
                            || self.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == clip_id)
                                .is_some_and(crate::speed::animated)
                    )
                {
                    return Err("Invalid restored clip range or speed settings".into());
                }
                let clip = self.clip_mut(track_id, clip_id)?;
                let inverse = EditCommand::RestoreTrimClipStart {
                    track_id, clip_id, start_frame: clip.start_frame, duration_frames: clip.duration_frames,
                    source_start_frame: clip.source_start_frame, speed_offset: clip.speed_offset, speed_reverse: clip.speed_reverse,
                };
                clip.start_frame = start_frame;
                clip.duration_frames = duration_frames;
                clip.source_start_frame = source_start_frame;
                clip.speed_offset = speed_offset;
                clip.speed_reverse = speed_reverse;
                self.track_mut(track_id)?.clips.sort_by_key(|item| (item.start_frame, item.id));
                Ok(inverse)
            }
            EditCommand::ReplaceMediaSources { changes } => apply_media_source_changes(self, changes),
            EditCommand::MoveClipToTrack { clip_id, track_id } => {
                let track_id = self.move_clip_to_track(clip_id, track_id)?;
                Ok(EditCommand::MoveClipToTrack { clip_id, track_id })
            }
        }
    }

    pub fn move_clip_to_track(
        &mut self,
        clip_id: u64,
        target_track_id: u64,
    ) -> Result<u64, String> {
        let (source, anchor) = self.tracks.iter().enumerate().find_map(|(index, track)|
            track.clips.iter().find(|clip| clip.id == clip_id).map(|clip| (index, clip)))
            .ok_or_else(|| format!("Clip {clip_id} not found"))?;
        let target = self.tracks.iter().position(|track| track.id == target_track_id)
            .ok_or_else(|| format!("Track {target_track_id} not found"))?;
        if source != target {
            let moves: Vec<_> = self.tracks.iter().flat_map(|track| &track.clips)
                .filter(|clip| clip.id == clip_id || anchor.group_id.is_some() && clip.group_id == anchor.group_id)
                .map(|clip| (clip.id, clip.start_frame)).collect();
            self.move_clips(&moves, target as isize - source as isize)?;
        }
        Ok(self.tracks[source].id)
    }

    fn track_indices(&self, ids: &BTreeSet<u64>) -> Result<Vec<usize>, String> {
        let indices: Vec<_> = self.tracks.iter().enumerate()
            .filter_map(|(i, t)| ids.contains(&t.id).then_some(i)).collect();
        if indices.is_empty() || indices.len() != ids.len() {
            return Err("選択したレイヤーが見つかりません".into());
        }
        Ok(indices)
    }

    fn track_mut(&mut self, track_id: u64) -> Result<&mut Track, String> {
        self.tracks
            .iter_mut()
            .find(|track| track.id == track_id)
            .ok_or_else(|| format!("Track {track_id} not found"))
    }

    fn clip_mut(&mut self, track_id: u64, clip_id: u64) -> Result<&mut Clip, String> {
        self.track_mut(track_id)?
            .clips
            .iter_mut()
            .find(|clip| clip.id == clip_id)
            .ok_or_else(|| format!("Clip {clip_id} not found on track {track_id}"))
    }
    fn move_clips(&mut self, moves: &[(u64, u64)], layers: isize) -> Result<Vec<(u64, u64)>, String> {
        let inverse = self.validate_move_clips(moves)?;
        let targets: HashMap<_, _> = moves.iter().copied().collect();
        let count = self.tracks.len();
        if layers != 0 && self.tracks.iter().enumerate().any(|(index, track)|
            index.checked_add_signed(layers).is_none_or(|to| to >= count)
                && track.clips.iter().any(|clip| targets.contains_key(&clip.id)))
        {
            return Err("移動先のレイヤーがありません。".into());
        }
        // Visit destinations first so a clip can never move twice in one drag.
        for step in 0..count {
            let index = if layers > 0 { count - 1 - step } else { step };
            let track = &mut self.tracks[index];
            let mut touched = false;
            for clip in &mut track.clips {
                let Some(&start) = targets.get(&clip.id) else { continue };
                clip.move_to(start);
                touched = true;
            }
            if !touched { continue; }
            if layers == 0 {
                track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
            } else {
                let [src, dst] = self.tracks.get_disjoint_mut([index, index.wrapping_add_signed(layers)]).unwrap();
                dst.clips.extend(src.clips.extract_if(.., |clip| targets.contains_key(&clip.id)));
                dst.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
            }
        }
        Ok(inverse)
    }

    fn validate_move_clips(&self, moves: &[(u64, u64)]) -> Result<Vec<(u64, u64)>, String> {
        if moves.is_empty() {
            return Err("No clips to move".into());
        }
        let mut ids = HashSet::new();
        let mut inverse = Vec::with_capacity(moves.len());
        for (clip_id, start_frame) in moves {
            if !ids.insert(*clip_id) {
                return Err(format!("Clip {clip_id} appears more than once"));
            }
            let mut matches = self.tracks.iter().flat_map(|track| &track.clips)
                .filter(|clip| clip.id == *clip_id);
            let clip = matches.next().ok_or_else(|| format!("Clip {clip_id} not found"))?;
            if matches.next().is_some() {
                return Err(format!("Clip {clip_id} not found uniquely"));
            }
            clip.validate_move(*start_frame)?;
            inverse.push((*clip_id, clip.start_frame));
        }
        Ok(inverse)
    }

    fn validate_remove_clips(&self, clips: &[(u64, u64)]) -> Result<(), String> {
        if clips.is_empty() {
            return Err("No clips to remove".into());
        }
        let mut clip_ids = HashSet::new();
        for (track_id, clip_id) in clips {
            let target = self.tracks.iter().find(|track| track.id == *track_id)
                .ok_or_else(|| format!("Track {track_id} not found"))?;
            if !clip_ids.insert(*clip_id) {
                return Err(format!("Clip {clip_id} appears more than once"));
            }
            if target.clips.iter().filter(|clip| clip.id == *clip_id).count() != 1
                || self.tracks.iter().flat_map(|track| &track.clips)
                    .filter(|clip| clip.id == *clip_id).count() != 1
            {
                return Err(format!("Clip {clip_id} not found uniquely on track {track_id}"));
            }
        }
        Ok(())
    }

    fn insert_validated_clips(&mut self, clips: Vec<(u64, Clip)>) {
        let mut touched = HashSet::new();
        for (track_id, clip) in clips {
            self.track_mut(track_id).expect("validated destination").clips.push(clip);
            touched.insert(track_id);
        }
        for track in self.tracks.iter_mut().filter(|track| touched.contains(&track.id)) {
            track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
        }
    }

    fn validate_add_clips(&self, clips: &[(u64, Clip)]) -> Result<(), String> {
        if clips.is_empty() {
            return Err("No clips to add".into());
        }
        let mut clip_ids: HashSet<_> = self.tracks.iter().flat_map(|track| &track.clips)
            .map(|clip| clip.id).collect();
        for (track_id, clip) in clips {
            if !self.tracks.iter().any(|track| track.id == *track_id) {
                return Err(format!("Track {track_id} not found"));
            }
            validate_clip(clip)?;
            if !clip_ids.insert(clip.id) {
                return Err(format!("Clip {} already exists", clip.id));
            }
        }
        Ok(())
    }
}

fn split_keyframes(keys: &mut Vec<Keyframe>, frame: u64, left: bool) {
    // Both the original duration and the full value array define this curve.
    if global_timing(keys) { return; }
    let index = keys.partition_point(|key| key.frame < frame);
    // Keep both endpoints for animated effects, and one extra neighbor on
    // either side of a cubic segment so a cut does not change its tangent.
    let spline = index > 0 && keys[index - 1].interpolation.uses_neighbors();
    if left {
        keys.truncate((index + 1 + usize::from(spline)).max(2));
    } else {
        let start = index.saturating_sub(1 + usize::from(spline)).min(keys.len().saturating_sub(2));
        keys.drain(..start);
    }
}

fn split_clip_keys(clip: &mut Clip, frame: u64, left: bool) {
    for keys in clip.animation_channels_mut().1 { split_keyframes(keys, frame, left); }
    clip.shared_keyframes.retain(|&key| if left { key < frame } else { key > frame });
}

fn split_clip_left(original: &Clip, frame: u64) -> Clip {
    let mut left = original.clone();
    split_clip_keys(&mut left, frame, true);
    left
}

fn split_clip_right(original: &Clip, frame: u64, right_id: u64) -> Result<Clip, String> {
    let end_frame = original.start_frame.checked_add(original.duration_frames)
        .ok_or_else(|| "Clip end exceeds timeline range".to_string())?;
    if frame <= original.start_frame || frame >= end_frame {
        return Err("Split frame must be strictly inside the clip".into());
    }
    let left_duration = frame - original.start_frame;
    let mut right = original.clone();
    right.id = right_id;
    right.start_frame = frame;
    right.duration_frames = end_frame - frame;
    split_clip_keys(&mut right, frame, false);
    if crate::speed::animated(original) && original.supports_speed() {
        crate::speed::advance(original, &mut right, left_duration as f64);
    } else if matches!(right.kind, ClipKind::Audio | ClipKind::Video) {
        right.source_start_frame = original.source_start_frame.checked_add(source_frame_offset(left_duration, original.playback)?)
            .ok_or_else(|| "Clip source range exceeds frame range".to_string())?;
    }

    validate_clip(&right)?;
    Ok(right)
}
 
 

// Scene slots refer to the current in-memory track layout. A scene switch resets History.
fn apply_media_source_changes(
    project: &mut Project,
    mut changes: Vec<(usize, MediaTarget, String)>,
) -> Result<EditCommand, String> {
    let mut positions = HashMap::with_capacity(changes.len());
    for (slot, clip_id, _) in &changes {
        if *slot > project.additional_scenes.len() {
            return Err(format!("Scene slot {slot} not found"));
        }
        if positions.insert((*slot, *clip_id), None).is_some() {
            return Err(format!("{clip_id:?} appears more than once in scene slot {slot}"));
        }
    }

    for (slot, scene) in std::iter::once(&project.tracks)
        .chain(project.additional_scenes.iter().map(|scene| &scene.tracks)).enumerate()
    {
        for (track_index, track) in scene.iter().enumerate() {
            for (clip_index, clip) in track.clips.iter().enumerate() {
                for (target, source) in [
                    (MediaTarget::Clip(clip.id), clip.source.as_ref().filter(|_| !matches!(clip.kind, ClipKind::Text))),
                    (MediaTarget::VoiceFace(clip.id), clip.voice_face.as_ref().and_then(|face| face.source.as_ref())),
                    (MediaTarget::TransitionRule(clip.id), clip.transition_rule_file.as_ref()),
                ] {
                    if source.is_some() && let Some(position) = positions.get_mut(&(slot, target))
                        && position.replace((track_index, clip_index)).is_some()
                    {
                        return Err(format!("{target:?} is not unique in scene slot {slot}"));
                    }
                }
            }
        }
    }
    if let Some(((slot, clip_id), _)) = positions.iter().find(|(_, position)| position.is_none()) {
        return Err(format!("Media target {clip_id:?} not found in scene slot {slot}"));
    }

    for (slot, clip_id, source) in &mut changes {
        let (track_index, clip_index) = positions[&(*slot, *clip_id)].expect("validated clip");
        let tracks = if *slot == 0 { &mut project.tracks }
            else { &mut project.additional_scenes[*slot - 1].tracks };
        let clip = &mut tracks[track_index].clips[clip_index];
        let old_source = match clip_id {
            MediaTarget::Clip(_) => clip.source.as_mut(),
            MediaTarget::VoiceFace(_) => clip.voice_face.as_mut().and_then(|face| face.source.as_mut()),
            MediaTarget::TransitionRule(_) => clip.transition_rule_file.as_mut(),
        }.expect("validated source");
        std::mem::swap(old_source, source);
    }
    Ok(EditCommand::ReplaceMediaSources { changes })
}

pub(super) fn swapped_index(index: usize, left: usize) -> usize {
    if index == left { left + 1 } else if index == left + 1 { left } else { index }
}

impl History {
    pub(super) fn pending(&self, redo: bool) -> Option<&(usize, EditCommand)> {
        if redo { self.redo.last() } else { self.undo.last() }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn record_inverse(&mut self, scene: usize, inverse: EditCommand) {
        self.undo.push((scene, inverse));
        self.redo.clear();
    }

    pub(crate) fn expand_effects(project: &Project, mut command: EditCommand) -> Result<EditCommand, String> {
        if let EditCommand::SetClipEffects { clip_id, effects } = &command
            && let Some(run) = crate::clip_selection::portrait_run(project, *clip_id)
        {
            if effects.iter().any(|effect| effect.channels().iter().any(|keys| !keys.is_empty())) {
                return Err("立ち絵の各コマにキーフレームを設定するにはグループを解除してください".into());
            }
            command = EditCommand::SetClipEffectsMany {
                side: TransitionSide::Before,
                changes: run.iter().map(|pose| (pose.id, effects.clone())).collect(),
            };
        }
        Ok(command)
    }

    pub fn execute(&mut self, project: &mut Project, command: EditCommand) -> Result<(), String> {
        // Expand only new edits: undo/redo already carry the exact affected IDs.
        let command = Self::expand_effects(project, command)?;
        let inverse = project.execute(command)?;
        self.record_inverse(project.selected_timeline_index, inverse);
        Ok(())
    }

    fn replay(&mut self, project: &mut Project, redo: bool) -> Result<bool, String> {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some((scene, command)) = from.pop() else { return Ok(false) };
        // Scene indices are relative to the order at this exact point in history.
        let previous = project.selected_timeline_index;
        if !crate::switch_project_scene(project, previous, scene) {
            from.push((scene, command));
            return Err("編集対象のシーンが見つかりません。".into());
        }
        project.selected_timeline_index = scene;
        let inverse = project.execute(command).inspect_err(|_| {
            crate::switch_project_scene(project, scene, previous);
            project.selected_timeline_index = previous;
        })?;
        to.push((project.selected_timeline_index, inverse));
        Ok(true)
    }

    pub fn undo(&mut self, project: &mut Project) -> Result<bool, String> {
        self.replay(project, false)
    }

    pub fn redo(&mut self, project: &mut Project) -> Result<bool, String> {
        self.replay(project, true)
    }
}

pub(crate) fn validate_clip(clip: &Clip) -> Result<(), String> {
    if clip.plugin_effect.as_ref().is_some_and(|e| !e.valid_for(clip)) {
        return Err(format!("Invalid plugin effect for clip {}", clip.id));
    }
    if clip.portrait.as_ref().is_some_and(|p| !clip.accepts_portrait(p)) {
        return Err(format!("Invalid portrait for clip {}", clip.id));
    }
    if clip.audio_track_index > 100_000 || clip.audio_track_index != 0
        && (!matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
            || clip.source.is_none() || clip.voice.is_some() || clip.scene_ref.is_some())
    {
        return Err(format!("Invalid audio track index for clip {}", clip.id));
    }
    clip.check_shape_animation(clip.geometry().map(|s| s.kind))?;
    if clip.line_path.as_ref().is_some_and(|p| !p.validate()) {
        return Err(format!("Invalid line path for clip {}", clip.id));
    }
    if !clip.mask_blur_keyframes.is_empty() { clip.check_property(TransformProperty::MaskBlur)?; }
    if matches!(clip.kind, ClipKind::Audio) && !clip.blend.is_normal() {
        return Err(format!("Invalid audio blend for clip {}", clip.id));
    }
    if !clip.scene_ref_is_valid() {
        return Err(format!("Invalid scene reference clip {}", clip.id));
    }
    if clip.shape.is_some_and(|shape| !shape.validate() || !matches!(clip.kind, ClipKind::Image)
        || clip.source.as_deref().is_some_and(|source| {
            !matches!(shape.kind, ShapeKind::AudioSpectrum) && !crate::svg_shape::is_source(source)
        })
        || clip.source_start_frame != 0) {
        return Err(format!("Invalid shape clip {}", clip.id));
    }
    if !clip.transition_style.valid() || (clip.transition.is_none() && !clip.transition_style.is_fade())
        || clip.transition_style.angle().is_none() && !clip.transition_angle_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::ShrinkRotate { .. }) && !clip.transition_fade_start_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::Slice { .. })
            && (!clip.transition_slices_keyframes.is_empty() || !clip.transition_shift_keyframes.is_empty())
        || !matches!(clip.transition_style, TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. } | TransitionStyle::Swap { .. })
            && !clip.transition_fov_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::Swap { .. }) && !clip.transition_radius_keyframes.is_empty()
        || !matches!(clip.transition_style, TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. })
            && (!clip.transition_fit_keyframes.is_empty() || !clip.transition_shadow_keyframes.is_empty())
        || !matches!(clip.transition_style, TransitionStyle::RandomLine { .. })
            && (!clip.transition_lines_keyframes.is_empty() || !clip.transition_randomness_keyframes.is_empty())
        || !matches!(clip.transition_style, TransitionStyle::RuleImage { .. })
            && (!clip.transition_tolerance_keyframes.is_empty() || clip.transition_rule_file.is_some())
        || clip.transition_rule_file.as_ref().is_some_and(|file| file.trim().is_empty()) {
        return Err(format!("Invalid transition settings for clip {}", clip.id));
    }
    if let Some(mode) = clip.transition {
        if !mode.is_transition_easing() || !matches!(clip.kind, ClipKind::Image) || clip.source.is_some()
            || clip.source_start_frame != 0 || clip.shape.is_some() || clip.layer_item.is_some() || !clip.effects.is_empty()
            || clip.opacity != 100. || clip.scale != 100. || clip.rotation != 0.
            || clip.position_x != 0. || clip.position_y != 0. || clip.fade != ClipFade::default()
            || clip.depth != ClipDepth::default() || !clip.blend.is_normal() || clip.flip_horizontal
            || clip.always_on_top || clip.clipping
            || TransformProperty::ALL.iter().any(|&p| {
                !(p.is_transition_property() && clip.supports_property(p))
                    && !clip.keyframes(p).is_empty()
            })
        {
            return Err(format!("Invalid scene transition {}", clip.id));
        }
    }
    if clip.layer_item.as_ref().is_some_and(|item| !valid_layer_item(item)
        || !matches!(clip.kind, ClipKind::Image) || clip.source.is_some() || clip.shape.is_some()) {
        return Err(format!("Invalid layer item clip {}", clip.id));
    }
    if clip.native_image_size && (!matches!(clip.kind, ClipKind::Image)
        || clip.shape.is_some() || clip.source.is_none())
    {
        return Err(format!("Native image sizing requires a file-backed image clip ({})", clip.id));
    }
    if clip.duration_frames == 0 || clip.start_frame.checked_add(clip.duration_frames).is_none() {
        return Err(format!("Invalid time range for clip {}", clip.id));
    }
    if clip.shared_keyframes.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(format!("Unsorted or duplicate shared keyframes for clip {}", clip.id));
    }
    if !clip.fade.validate() {
        return Err(format!("Invalid clip fade for clip {}", clip.id));
    }
    if !clip.sound.validate()
        || (!matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
            && (clip.sound != ClipAudio::default() || !clip.volume_keyframes.is_empty() || !clip.pan_keyframes.is_empty()))
    {
        return Err(format!("Invalid audio settings for clip {}", clip.id));
    }
    if !clip.echo.validate()
        || (!clip.supports_echo() && clip.echo != ClipEcho::default())
    {
        return Err(format!("Invalid echo settings for clip {}", clip.id));
    }
    if !clip.speed_offset.is_finite()
        || crate::speed::animated(clip) && (!clip.supports_speed() || clip.duration_frames > 4_000_000)
    {
        return Err(format!("Invalid speed settings for clip {}", clip.id));
    }
    if !clip.playback.validate()
        || (clip.playback != ClipPlayback::default()
            && !((matches!(clip.kind, ClipKind::Video | ClipKind::Audio)
                && (clip.source.is_some() || clip.voice.is_some()))
                || clip.scene_ref.is_some()))
    {
        return Err(format!("Invalid playback settings for clip {}", clip.id));
    }
    validate_effects(clip, &clip.effects)?;
    validate_transition_effects(clip, &clip.transition_before_effects)?;
    validate_transition_effects(clip, &clip.transition_after_effects)?;
    if clip.timer.is_some_and(|timer| !timer.valid() || !matches!(clip.kind, ClipKind::Text)
        || clip.source.is_some() || clip.source_start_frame != 0) {
        return Err(format!("Invalid timer for clip {}", clip.id));
    }
    if !clip.decorations.is_empty() && (!clip.is_caption() || !valid_decorations(&clip.name, &clip.decorations)) {
        return Err(format!("Invalid text decorations for clip {}", clip.id));
    }
    if clip.text_style.as_ref().is_some_and(|style| {
        !matches!(clip.kind, ClipKind::Text) || !style.validate()
    }) || clip.has_text_animation() && !clip.is_caption() {
        return Err(format!("Invalid text style for clip {}", clip.id));
    }
    if !clip.depth.validate() {
        return Err(format!("Invalid depth settings for clip {}", clip.id));
    }
    if clip.always_on_top && matches!(clip.kind, ClipKind::Audio) {
        return Err(format!("Audio clip {} cannot be always on top", clip.id));
    }
    if clip.flip_horizontal && matches!(clip.kind, ClipKind::Audio) {
        return Err(format!("Audio clip {} cannot be flipped", clip.id));
    }
    if clip.group_id == Some(0) {
        return Err(format!("Invalid group ID for clip {}", clip.id));
    }
    if let Some(face) = &clip.voice_face && (clip.voice.is_none() || !face.valid())
    {
        return Err(format!("Invalid voice face for clip {}", clip.id));
    }
    if clip.voice.as_ref().is_some_and(|voice| {
        !matches!(clip.kind, ClipKind::Audio)
            || voice.character.trim().is_empty()
            || voice.text.trim().is_empty()
            || voice.spoken_text.trim().is_empty()
            || voice.timed_duration == Some(0)
            || voice.source.validate().is_err()
            || voice.pronounce.as_ref().is_some_and(|p| crate::ymmp_voice::validate_pronounce(p).is_err())
            || (voice.custom_reading && !valid_pronunciation_value(&voice.spoken_text))
            || voice.tuning.is_some_and(|tuning| tuning.validate().is_err())
            || voice.custom_tuning.validate().is_err()
    }) {
        return Err(format!("Invalid voice metadata for clip {}", clip.id));
    }
    Ok(())
}

fn valid_layer_item(item: &LayerItem) -> bool {
    match item {
        LayerItem::FrameBuffer { .. } => true,
        LayerItem::Group { range, center, .. } => (1..=999).contains(range)
            && matches!(center.as_str(), "ScreenCenter" | "ImageCenter"),
        LayerItem::Effect { mask, blur, .. } => mask.validate() && blur.is_finite() && (0.0..=250.0).contains(blur),
    }
}

fn validate_transition_effects(clip: &Clip, effects: &[ClipEffect]) -> Result<(), String> {
    if effects.iter().any(|effect| clip.transition.is_none() || effect.is_audio()
        || !effect.supports_visual_kind(clip.kind) || !effect.validate()) {
        return Err(format!("Invalid transition effects for clip {}", clip.id));
    }
    Ok(())
}

fn validate_effects(clip: &Clip, effects: &[ClipEffect]) -> Result<(), String> {
    if effects.iter().any(|effect| {
        clip.transition.is_some() || !effect.validate()
            || if effect.is_audio() {
                !clip.supports_audio_effects()
            } else {
                !effect.supports_visual_kind(clip.kind)
            }
    }) {
        return Err(format!("Invalid effects for clip {}", clip.id));
    }
    Ok(())
}

pub(crate) fn track(id: u64, name: &str, kind: TrackKind, clips: Vec<Clip>) -> Track {
    Track {
        id,
        name: name.into(),
        kind,
        visible: true,
        muted: false,
        color_argb: DEFAULT_TRACK_COLOR,
        volume: 100.0,
        audio: TrackAudio::default(),
        clips,
    }
}
pub(crate) fn clip(id: u64, name: impl Into<String>, start_frame: u64, duration_frames: u64, kind: ClipKind) -> Clip {
    Clip { portrait: None, voice_face: None, id,
    name: name.into(),
    start_frame,
    duration_frames,
    source: None,
    sound: ClipAudio::default(),
    kind,
    layer_item: None,
    playback: ClipPlayback::default(),
    echo: ClipEcho::default(),
    audio_track_index: 0,
    source_start_frame: 0,
    scale: 100.0,
    position_x: 0.0,
    position_y: 0.0,
    rotation: 0.0,
    opacity: 100.0,
    text_style: None,
    text_font_size_keyframes: Vec::new(),
    text_line_height_keyframes: Vec::new(),
    text_letter_spacing_keyframes: Vec::new(),
    text_max_width_keyframes: Vec::new(),
    timer: None,
    decorations: Vec::new(),
    group_id: None,
    effects: Vec::new(),
    plugin_effect: None,
    matte: None,
    scale_keyframes: Vec::new(),
    shared_keyframes: Vec::new(),
    position_x_keyframes: Vec::new(),
    position_y_keyframes: Vec::new(),
    z_keyframes: Vec::new(),
    rotation_keyframes: Vec::new(),
    stroke_keyframes: Vec::new(),
    width_keyframes: Vec::new(),
    height_keyframes: Vec::new(),
    center_angle_keyframes: Vec::new(),
    center_angle_base_keyframes: Vec::new(),
    superformula_m_keyframes: Vec::new(),
    superformula_n_keyframes: Vec::new(),
    line_path: None,
    line_length_rate_keyframes: Vec::new(),
    line_dash_offset_keyframes: Vec::new(),
    line_thickness_keyframes: Vec::new(),
    round_keyframes: Vec::new(),
    dent_keyframes: Vec::new(),
    mask_blur_keyframes: Vec::new(),
    volume_keyframes: Vec::new(),
    pan_keyframes: Vec::new(),
    speed_keyframes: Vec::new(),
    speed_offset: 0.0,
    speed_reverse: None,
    opacity_keyframes: Vec::new(),
    scene_ref: None,
    hidden: false,
    waveform_enabled: false,
    preview_locked: false,
    always_on_top: false,
    depth: Default::default(),
    blend: Default::default(),
    flip_horizontal: false,
    clipping: false,
    shape: None,
    remark: String::new(),
    item_color: None,
    voice: None,
    recorded: false,
    manual_pose: false,
    follow_expressions: false,
    single_dialogue: false,
    caption_anchor: None,
    time_anchor: None,
    imported_line: None,
    review: None,
    portrait_fade_span: None,
    face_start: None,
    native_image_size: false,
    transition: None,
    transition_style: TransitionStyle::Fade,
    transition_rule_file: None,
    transition_angle_keyframes: Vec::new(),
    transition_fade_start_keyframes: Vec::new(),
    transition_slices_keyframes: Vec::new(),
    transition_shift_keyframes: Vec::new(),
    transition_fov_keyframes: Vec::new(),
    transition_radius_keyframes: Vec::new(),
    transition_fit_keyframes: Vec::new(),
    transition_shadow_keyframes: Vec::new(),
    transition_lines_keyframes: Vec::new(),
    transition_randomness_keyframes: Vec::new(),
    transition_tolerance_keyframes: Vec::new(),
    transition_before_effects: Vec::new(),
    transition_after_effects: Vec::new(),
    fade: ClipFade::default(), }
}

pub(super) fn valid_pronunciation_value(value: &str) -> bool {
    !value.trim().is_empty()
        && !value.chars().any(|character| {
            character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')
        })
}

fn valid_pronunciation(pronunciation: &BTreeMap<String, String>) -> bool {
    pronunciation.iter().all(|(term, reading)| {
        valid_pronunciation_value(term) && valid_pronunciation_value(reading)
    })
}

fn default_crop_center() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !value
}
fn default_scale() -> f32 {
    100.0
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}
fn default_opacity() -> f32 {
    100.0
}

fn default_background_argb() -> u32 {
    0xff00_0000
}

fn is_opaque_black(value: &u32) -> bool {
    *value == 0xff00_0000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_lock_is_undoable_and_does_not_lock_timeline_movement() {
        let mut project = Project::sample();
        let a = project.tracks[0].clips[0].id;
        let b = project.tracks[1].clips[0].id;
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipPreviewLocks { locks: vec![(a, true), (b, true)] }).unwrap();
        assert!(project.tracks[0].clips[0].preview_locked && project.tracks[1].clips[0].preview_locked);
        assert!(project.execute(EditCommand::SetClipPosition { clip_id: a, frame: 0,
            axes: [Some(PositionValue::Static(20.)), None] }).is_err());
        assert_eq!(project.tracks[0].clips[0].position_x, 0.);
        let move_clip = EditCommand::MoveClips { moves: vec![(a, 1)] };
        history.execute(&mut project, move_clip).unwrap();
        assert_eq!(project.tracks[0].clips[0].start_frame, 1);
        history.undo(&mut project).unwrap();
        history.undo(&mut project).unwrap();
        assert!(!project.tracks[0].clips[0].preview_locked && !project.tracks[1].clips[0].preview_locked);
    }

    #[test]
    fn clip_waveform_edit_is_undoable_without_changing_audio() {
        let mut project = Project::sample();
        let audio = &mut project.tracks[5].clips[0];
        audio.source = Some("tone.wav".into());
        let (id, sound) = (audio.id, audio.sound);
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipWaveform { clip_id: id, enabled: true }).unwrap();
        assert!(project.tracks[5].clips[0].waveform_enabled);
        assert_eq!(project.tracks[5].clips[0].sound, sound);
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks[5].clips[0].waveform_enabled);
        assert!(history.redo(&mut project).unwrap());
        assert!(project.tracks[5].clips[0].waveform_enabled);
    }

    #[test]
    fn timeline_video_edit_retimes_only_active_timeline_and_undo_restores_exact_frames() {
        let mut project = Project::sample();
        project.frame_rate_num = 60;
        project.frame_rate_den = 1;
        let mut child = Project::sample();
        child.frame_rate_num = 24;
        project.additional_scenes.push(child);
        let clip = &mut project.tracks[1].clips[0];
        clip.start_frame = 121;
        clip.duration_frames = 179;
        clip.source_start_frame = 31;
        clip.scale_keyframes = [(128, 20.0), (129, 80.0)].map(|(frame, value)| Keyframe {
            frame, value, interpolation: InterpolationMode::Step,
        }).into();
        clip.shared_keyframes = vec![128, 129, 137];
        clip.effects.push(ClipEffect::AnimatedOpacity { keys: clip.scale_keyframes.clone(), absolute: false });
        let original = serde_json::to_value(&project).unwrap();
        let mut history = History::default();
        let edit = project.timeline_video_edit([640, 360], [30, 1], 0xff20_4060, 44_100).unwrap().unwrap();
        history.execute(&mut project, edit).unwrap();
        project.validate().unwrap();
        let clip = &project.tracks[1].clips[0];
        assert_eq!((clip.start_frame, clip.duration_frames, clip.source_start_frame), (60, 90, 15));
        assert_eq!(clip.scale_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(), [(64, 20.0), (65, 80.0)]);
        assert_eq!(clip.shared_keyframes, [64, 68]);
        assert_eq!(clip.effects[0].keys(), clip.scale_keyframes);
        assert_eq!([project.width, project.height, project.frame_rate_num, project.background_argb], [640, 360, 30, 0xff20_4060]);
        assert_eq!(project.audio_sample_rate, 44_100);
        let changed = serde_json::to_value(&project).unwrap();
        assert_eq!(changed["additional_scenes"], original["additional_scenes"]);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), original);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project).unwrap(), changed);
    }
    #[test]
    fn playback_split_uses_rate_and_rejects_fractional_source_offsets_atomically() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].source = Some("audio.wav".into());
        project.tracks[5].clips[0].playback = ClipPlayback { percent: -150.0, preserve_pitch: false, looped: false };
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SplitClip {
            track_id: 5, clip_id: 600, frame: 100, right_id: 601,
        }).unwrap();
        assert_eq!(project.tracks[5].clips[0].duration_frames, 100);
        assert_eq!(project.tracks[5].clips[1].start_frame, 100);
        assert_eq!(project.tracks[5].clips[1].source_start_frame, 150);
        let mut project = Project::sample();

        project.tracks[5].clips[0].source = Some("audio.wav".into());
        project.tracks[5].clips[0].playback = ClipPlayback { percent: 150.0, preserve_pitch: false, looped: false };
        let before = project.tracks[5].clips[0].clone();
        assert!(project.execute(EditCommand::SplitClip {
            track_id: 5, clip_id: 600, frame: 1, right_id: 601,
        }).is_err());
        assert_eq!(serde_json::to_value(&project.tracks[5].clips).unwrap(), serde_json::json!([before]));
    }

    #[test]
    fn source_start_edit_is_undoable_without_changing_clip_timing_or_rate() {
        let mut project = Project::sample();
        let video = &mut project.tracks[1].clips[0];
        video.source = Some("video.mp4".into());
        video.start_frame = 37;
        video.duration_frames = 120;
        video.source_start_frame = 18;
        video.playback = ClipPlayback { percent: 150.0, preserve_pitch: false, looped: true };
        video.scale_keyframes = vec![Keyframe {
            frame: 42, value: 80.0, interpolation: InterpolationMode::Smoothstep,
        }];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipSourceStart {
            clip_id: 200, source_start_frame: 900,
        }).unwrap();
        let video = &project.tracks[1].clips[0];
        assert_eq!((video.source_start_frame, video.start_frame, video.duration_frames), (900, 37, 120));
        assert_eq!(video.playback.percent, 150.0);
        assert_eq!(video.scale_keyframes[0].frame, 42);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].source_start_frame, 18);

        let mut image = project.tracks[0].clips[0].clone();
        image.source = Some("image.png".into());
        image.source_start_frame = 0;
        project.tracks[0].clips[0] = image;
        let before = project.tracks[0].clips[0].clone();
        assert!(history.execute(&mut project, EditCommand::SetClipSourceStart {
            clip_id: 100, source_start_frame: 12,
        }).is_err());
        assert_eq!(project.tracks[0].clips[0].source_start_frame, before.source_start_frame);
        assert!(history.can_redo());

        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].source_start_frame, 900);

        let scene_ref = &mut project.tracks[1].clips[0];
        scene_ref.source = None;
        scene_ref.scene_ref = Some(0);
        assert!(project.tracks[1].clips[0].supports_source_start());
        history.execute(&mut project, EditCommand::SetClipSourceStart {
            clip_id: 200, source_start_frame: 1_000,
        }).unwrap();
        assert_eq!(project.tracks[1].clips[0].source_start_frame, 1_000);
    }

    #[test]
    fn playback_rate_is_absolute_and_reverse_percentages_validate() {
        for (percent, valid, rate) in [
            (-100_000.0, true, 1000.0), (-0.1, true, 0.001), (-0.09, false, 0.0),
            (0.0, true, 0.0), (0.09, false, 0.0), (100_000.0, true, 1000.0),
            (100_001.0, false, 0.0), (f32::INFINITY, false, 0.0),
        ] {
            let playback = ClipPlayback { percent, ..Default::default() };
            assert_eq!(playback.validate(), valid);
            if valid { assert!((playback.rate() - rate).abs() < 1e-9); }
        }
    }

    #[test]
    fn changing_playback_direction_keeps_explicit_timing_and_source_offset() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[1].clips[0];
        clip.source = Some("video.mp4".into());
        clip.start_frame = 37;
        clip.duration_frames = 120;
        clip.source_start_frame = 18;
        let clip_id = clip.id;
        let playback = ClipPlayback { percent: -125.0, ..clip.playback };
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipPlayback { clip_id, playback }).unwrap();
        let clip = &project.tracks[1].clips[0];
        assert_eq!((clip.start_frame, clip.duration_frames, clip.source_start_frame), (37, 120, 18));
        assert_eq!(clip.playback.percent, -125.0);

        let mut child = project.clone();
        child.additional_scenes.clear();
        project.additional_scenes.push(child);
        let scene = &mut project.tracks[1].clips[0];
        scene.source = None;
        scene.scene_ref = Some(1);
        scene.playback = ClipPlayback::default();
        let reverse = ClipPlayback { percent: -125.0, ..scene.playback };
        history.execute(&mut project, EditCommand::SetClipPlayback { clip_id, playback: reverse }).unwrap();
        assert_eq!(project.tracks[1].clips[0].playback.percent, -125.0);
        project.validate().unwrap();
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[1].clips[0].playback, ClipPlayback::default());
        assert!(history.redo(&mut project).unwrap());
        project.validate().unwrap();
    }

    #[test]
    fn playback_loop_defaults_and_serializes_only_when_enabled() {
        let default = ClipPlayback::default();
        let json = serde_json::to_value(default).unwrap();
        assert_eq!(json, serde_json::json!({"percent": 100.0, "preserve_pitch": false}));
        assert_eq!(serde_json::from_value::<ClipPlayback>(json).unwrap(), default);

        let looped = ClipPlayback { looped: true, ..default };
        assert_eq!(serde_json::to_value(looped).unwrap()["looped"], true);
    }

    #[test]
    fn clip_echo_defaults_validate_calculate_tail_and_round_trip_history() {
        let default = ClipEcho::default();
        assert_eq!((default.enabled, default.interval, default.attenuation), (false, 0.1, 40.0));
        assert!(default.validate());
        assert_eq!((default.repeats(), default.tail()), (0, 0.0));
        assert_eq!(ClipEcho { enabled: true, interval: 0.0, ..default }.repeats(), 0);
        assert_eq!(ClipEcho { enabled: true, attenuation: 0.0, ..default }.repeats(), 0);
        let echo = ClipEcho { enabled: true, interval: 0.25, attenuation: 50.0 };
        assert_eq!(echo.repeats(), 7);
        assert_eq!(echo.tail(), 1.75);
        assert_eq!(ClipEcho { attenuation: 90.0, ..echo }.repeats(), 44);
        for invalid in [
            ClipEcho { interval: -0.1, ..default },
            ClipEcho { interval: f32::INFINITY, ..default },
            ClipEcho { attenuation: -0.1, ..default },
            ClipEcho { attenuation: f32::NAN, ..default },
            ClipEcho { attenuation: 90.1, ..default },
            ClipEcho { interval: 2.01, ..default },
        ] {
            assert!(!invalid.validate());
        }

        let mut project = Project::sample();
        let mut serialized = serde_json::to_value(&project).unwrap();
        assert!(!serialized["tracks"][5]["clips"][0].as_object().unwrap().contains_key("echo"));
        serialized["tracks"][5]["clips"][0].as_object_mut().unwrap().remove("echo");
        project = serde_json::from_value(serialized).unwrap();
        assert_eq!(project.tracks[5].clips[0].echo, default);

        let mut history = History::default();
        let clip_id = project.tracks[5].clips[0].id;
        history.execute(&mut project, EditCommand::SetClipEcho { clip_id, echo }).unwrap();
        assert_eq!(project.tracks[5].clips[0].echo, echo);
        assert_eq!(serde_json::to_value(&project).unwrap()["tracks"][5]["clips"][0]["echo"],
            serde_json::json!({"enabled": true, "interval": 0.25, "attenuation": 50.0}));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[5].clips[0].echo, default);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.tracks[5].clips[0].echo, echo);
        let before = project.tracks[5].clips[0].echo;
        assert!(history.execute(&mut project, EditCommand::SetClipEcho {
            clip_id,
            echo: ClipEcho { attenuation: f32::NAN, ..echo },
        }).is_err());
        assert_eq!(project.tracks[5].clips[0].echo, before);
    }
    #[test]
    fn native_validation_accepts_forward_frozen_and_reverse_scene_playback() {
        let mut project = Project::sample();
        let mut child = project.clone();
        child.additional_scenes.clear();
        child.voice_characters.clear();
        child.pronunciation.clear();
        project.additional_scenes.push(child);
        let clip = &mut project.tracks[1].clips[0];
        clip.source = None;
        clip.scene_ref = Some(1);
        clip.playback = ClipPlayback { percent: 125., preserve_pitch: true, looped: true };
        let clip_id = clip.id;
        assert!(project.validate().is_ok());

        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipPlayback {
            clip_id,
            playback: ClipPlayback { percent: 75., preserve_pitch: true, looped: false },
        }).unwrap();
        assert_eq!(project.tracks[1].clips[0].playback.percent, 75.);
        history.undo(&mut project).unwrap();

        history.execute(&mut project, EditCommand::SetClipPlayback {
            clip_id, playback: ClipPlayback { percent: 0., ..Default::default() },
        }).unwrap();
        project.validate().unwrap();
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].playback.percent, 125.);
        let playback = ClipPlayback { percent: -125., ..Default::default() };
        project.execute(EditCommand::SetClipPlayback { clip_id, playback }).unwrap();
        project.validate().unwrap();
        assert_eq!(project.tracks[1].clips[0].playback, playback);
        let mut direct = Project::sample();
        direct.tracks[1].clips[0].source = Some("video.mp4".into());
        let id = direct.tracks[1].clips[0].id;
        assert!(direct.execute(EditCommand::SetClipPlayback {
            clip_id: id, playback: ClipPlayback { percent: 100., preserve_pitch: true, looped: false },
        }).is_ok());
    }

    #[test]
    fn legacy_outline_keeps_thickness_keys_when_adding_position_channels() {
        let mut project = Project::sample();
        let keys = [0, 30].map(|frame| Keyframe {
            frame, value: 2. + frame as f32, interpolation: InterpolationMode::Linear,
        }).to_vec();
        project.tracks[0].clips[0].effects.push(ClipEffect::Animated {
            effect: Box::new(ClipEffect::Outline {
                color_argb: u32::MAX, thickness: 2., opacity: 100., x: 0., y: 0., outline_only: false,
            }),
            channels: vec![keys.clone(), vec![]],
        });
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("legacy.json")).unwrap();
        let file = dir.0.join("legacy.json");
        fs::write(&file, serde_json::to_vec(&project).unwrap()).unwrap();
        let mut loaded = Project::load(&file).unwrap();
        let outline = &mut loaded.tracks[0].clips[0].effects[0];
        outline.set_channel(3, keys.clone());
        assert_eq!(outline.channel(0), keys);
        assert_eq!(outline.channel(3), keys);
        loaded.validate().unwrap();
    }

    #[test]
    fn project_save_does_not_overwrite_a_sibling_with_tmp_extension() {
        let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir()
            .join(format!("svvm-document-test-{}-{sequence}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("project.svvm");
        let sibling = directory.join("project.tmp");
        fs::write(&sibling, "keep me").unwrap();
        let project = Project::sample();
        project.save(&path).unwrap();
        let title = Project::load(&path).unwrap().title;
        let sibling_contents = fs::read_to_string(sibling);
        let original = directory.join("source.YMMP");
        fs::write(&original, "original").unwrap();
        assert!(project.save(&original).is_err());
        assert_eq!(fs::read_to_string(original).unwrap(), "original");
        fs::remove_dir_all(directory).unwrap();
        assert_eq!(title, project.title);
        assert_eq!(sibling_contents.unwrap(), "keep me");
    }

    #[test]
    fn scene_references_validate_indices_cycles_and_legacy_defaults() {
        let mut project = Project::sample();
        project.additional_scenes = vec![Project::sample(), Project::sample()];
        project.tracks[0].clips[0].kind = ClipKind::Video;
        project.additional_scenes[0].tracks[0].clips[0].kind = ClipKind::Video;
        project.additional_scenes[1].tracks[0].clips[0].kind = ClipKind::Video;
        project.tracks[0].clips[0].scene_ref = Some(2);
        project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(2);
        assert!(project.validate().is_ok());
        assert!(std::ptr::eq(project.scene(0).unwrap(), &project));
        project.additional_scenes[0].tracks[0].clips[0].kind = ClipKind::Image;
        assert!(project.validate().is_err());
        project.additional_scenes[0].tracks[0].clips[0].kind = ClipKind::Video;
        project.additional_scenes[0].tracks[0].clips[0].source = Some("media.mp4".into());
        assert!(project.validate().is_err());
        project.additional_scenes[0].tracks[0].clips[0].source = None;
        project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(3);
        assert!(project.validate().is_err());
        project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(2);
        project.additional_scenes[1].tracks[0].clips[0].scene_ref = Some(1);
        assert!(project.validate().unwrap_err().contains("cycle"));
        project.additional_scenes[1].tracks[0].clips[0].scene_ref = None;
        project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(1);
        assert!(project.validate().unwrap_err().contains("cycle"));
        let mut old = serde_json::to_value(Project::sample()).unwrap();
        old["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("scene_ref");
        let legacy: Project = serde_json::from_value(old).unwrap();
        assert_eq!(legacy.tracks[0].clips[0].scene_ref, None);
    }

    #[test]
    fn always_on_top_defaults_serializes_omitted_and_is_undoable() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].kind = ClipKind::Video;
        let mut legacy = serde_json::to_value(&project).unwrap();
        legacy["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("always_on_top");
        let legacy: Project = serde_json::from_value(legacy).unwrap();
        assert!(!legacy.tracks[0].clips[0].always_on_top);
        assert!(!serde_json::to_value(&legacy).unwrap()["tracks"][0]["clips"][0]
            .as_object().unwrap().contains_key("always_on_top"));

        let clip_id = project.tracks[0].clips[0].id;
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipAlwaysOnTop {
            clip_id, always_on_top: true,
        }).unwrap();
        let encoded = serde_json::to_value(&project).unwrap();
        let decoded: Project = serde_json::from_value(encoded).unwrap();
        assert!(decoded.tracks[0].clips[0].always_on_top);
        assert!(project.tracks[0].clips[0].always_on_top);
        history.undo(&mut project).unwrap();
        assert!(!project.tracks[0].clips[0].always_on_top);
        history.redo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].always_on_top);
    }

    #[test]
    fn clip_depth_defaults_validates_projection_and_is_undoable() {
        let mut project = Project::sample();
        let clip_id = project.tracks[0].clips[0].id;
        let mut legacy = serde_json::to_value(&project).unwrap();
        legacy["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("depth");
        let legacy: Project = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.tracks[0].clips[0].depth, ClipDepth::default());

        let depth = ClipDepth { z: 500.0, ordered: true };
        assert_eq!(depth.projection(), Some(2.0));
        assert_eq!(ClipDepth { z: 1_000.0, ordered: false }.projection(), None);
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipDepth { clip_id, depth }).unwrap();
        assert_eq!(project.tracks[0].clips[0].depth, depth);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].depth, ClipDepth::default());
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].depth, depth);
    }

    #[test]
    fn clip_depth_rejects_invalid_values_and_accepts_audio_settings() {
        let mut project = Project::sample();
        let clip_id = project.tracks[0].clips[0].id;
        for z in [f32::NAN, f32::INFINITY, 100_001.0, -100_001.0] {
            assert!(project.execute(EditCommand::SetClipDepth {
                clip_id, depth: ClipDepth { z, ordered: false },
            }).is_err());
        }
        let audio_id = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| matches!(clip.kind, ClipKind::Audio)).unwrap().id;
        assert!(project.execute(EditCommand::SetClipDepth {
            clip_id: audio_id, depth: ClipDepth { z: 1.0, ordered: false },
        }).is_ok());
        let mut audio = clip(99, "Audio", 0, 1, ClipKind::Audio);
        audio.depth.ordered = true;
        assert!(validate_clip(&audio).is_ok());
    }

    #[test]
    fn clipping_defaults_and_accepts_audio_clips() {
        let mut project = Project::sample();
        let mut legacy = serde_json::to_value(&project).unwrap();
        legacy["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("clipping");
        let legacy: Project = serde_json::from_value(legacy).unwrap();
        assert!(!legacy.tracks[0].clips[0].clipping);
        assert!(!serde_json::to_value(&legacy).unwrap()["tracks"][0]["clips"][0]
            .as_object().unwrap().contains_key("clipping"));

        let mut video = clip(10, "Video", 0, 1, ClipKind::Video);
        video.clipping = true;
        assert!(validate_clip(&video).is_ok());
        let mut audio = clip(11, "Audio", 0, 1, ClipKind::Audio);
        audio.clipping = true;
        assert!(validate_clip(&audio).is_ok());
        let clip_id = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| matches!(clip.kind, ClipKind::Audio)).unwrap().id;
        assert!(project.execute(EditCommand::SetClipClipping { clip_id, clipping: true }).is_ok());
    }
    #[test]
    fn audio_cannot_be_always_on_top() {
        let mut audio = clip(9, "Audio", 0, 1, ClipKind::Audio);
        audio.always_on_top = true;
        assert!(validate_clip(&audio).is_err());
        let mut project = Project::sample();
        let clip_id = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| matches!(clip.kind, ClipKind::Audio)).unwrap().id;
        assert!(project.execute(EditCommand::SetClipAlwaysOnTop {
            clip_id, always_on_top: true,
        }).is_err());
    }

    #[test]
    fn adding_a_scene_track_can_be_undone_and_redone_as_one_edit() {
        let mut project = Project::sample();
        project.additional_scenes.push(Project::sample());
        let mut track = project.tracks.remove(0);
        project.tracks.clear();
        track.clips.truncate(1);
        track.kind = TrackKind::Video;
        track.clips[0].kind = ClipKind::Video;
        track.clips[0].scene_ref = Some(1);
        let mut history = History::default();
        history.execute(&mut project, EditCommand::AddTracks { tracks: vec![track] }).unwrap();
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks.is_empty());
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].scene_ref, Some(1));
        project.validate().unwrap();
    }

    #[test]
    fn voice_character_replacement_rejects_whitespace_and_undoes_redoes() {
        let mut project = Project::sample();
        project.voice_characters.insert("original".into(), VoiceProfile::Style(1));
        let original = project.voice_characters.clone();
        let mut history = History::default();

        assert!(history
            .execute(
                &mut project,
                EditCommand::SetVoiceCharacters {
                    characters: [(" \t\n".into(), VoiceProfile::Style(2))].into(),
                },
            )
            .is_err());
        assert_eq!(project.voice_characters, original);
        assert!(!history.can_undo());

        let replacement = BTreeMap::from([("replacement".to_owned(), VoiceProfile::Configured { source: Default::default(),
            style: 3, tuning: crate::voice::VoiceTuning { pitch: Some(-0.12), ..Default::default() },
            portrait: Some("/tmp/portrait".into()),
            defaults: None,
        })]);
        history
            .execute(
                &mut project,
                EditCommand::SetVoiceCharacters {
                    characters: replacement.clone(),
                },
            )
            .unwrap();
        assert_eq!(project.voice_characters, replacement);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.voice_characters, original);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.voice_characters, replacement);
    }
    #[test]
    fn voice_metadata_round_trips_and_survives_split_history() {
        let mut project = Project::sample();
        project.tracks.truncate(1);
        project.tracks[0].kind = TrackKind::Audio;
        project.tracks[0].clips.truncate(1);
        let clip = &mut project.tracks[0].clips[0];
        clip.kind = ClipKind::Audio;
        clip.source = Some("voice.wav".into());
        clip.duration_frames = 20;
        clip.voice = Some(VoiceLine { source: Default::default(), character: "ずんだもん".into(),
        text: "こんにちは".into(),
        spoken_text: "コンニチハ".into(),
        custom_reading: true, custom_style: true, timed_duration: None,
        custom_tuning: crate::voice::VoiceTuning { volume: Some(0.), ..Default::default() },
        speaker: 3,
        tuning: None, pronounce: None });
        project.validate().unwrap();
        let mut missing_audio = project.clone();
        missing_audio.tracks[0].clips[0].source = None;
        missing_audio.validate().unwrap();
        let mut invalid = project.clone();
        invalid.tracks[0].clips[0].voice.as_mut().unwrap().character = " \t".into();
        assert!(invalid.validate().is_err());

        let encoded = serde_json::to_value(&project).unwrap();
        let mut project: Project = serde_json::from_value(encoded).unwrap();
        assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().spoken_text, "コンニチハ");
        assert!(project.tracks[0].clips[0].voice.as_ref().unwrap().custom_reading);
        assert!(project.tracks[0].clips[0].voice.as_ref().unwrap().custom_style);
        assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().custom_tuning.volume, Some(0.));
        let track_id = project.tracks[0].id;
        let clip_id = project.tracks[0].clips[0].id;
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SplitClip {
            track_id, clip_id, frame: 10, right_id: 999,
        }).unwrap();
        assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().speaker, 3);
        assert_eq!(project.tracks[0].clips[1].voice.as_ref().unwrap().text, "こんにちは");
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips.len(), 1);
        assert_eq!(project.tracks[0].clips[0].voice.as_ref().unwrap().character, "ずんだもん");
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[1].voice.as_ref().unwrap().spoken_text, "コンニチハ");
    }
    #[test]
    fn pronunciation_is_global_persisted_and_reversible() {
        let mut legacy = serde_json::to_value(Project::sample()).unwrap();
        legacy.as_object_mut().unwrap().remove("pronunciation");
        let mut project: Project = serde_json::from_value(legacy).unwrap();
        assert!(project.pronunciation.is_empty());
        project.pronunciation.insert("漢字".into(), "かんじ".into());
        project.additional_scenes.push(Project::sample());
        assert!(project.validate().is_ok());
        assert!(!serde_json::to_string(&Project::sample()).unwrap().contains("pronunciation"));

        let mut history = History::default();
        for invalid in [
            [(" \t".into(), "よみ".into())].into(),
            [("語".into(), "よ\u{2028}み".into())].into(),
            [("語".into(), "よ\nみ".into())].into(),
        ] {
            assert!(history.execute(&mut project, EditCommand::SetPronunciation { pronunciation: invalid }).is_err());
        }
        assert_eq!(project.pronunciation, [("漢字".into(), "かんじ".into())].into());
        assert!(!history.can_undo());

        let replacement = BTreeMap::from([("東京 タワー".to_owned(), "とうきょう タワー".to_owned())]);
        history.execute(&mut project, EditCommand::SetPronunciation { pronunciation: replacement.clone() }).unwrap();
        assert_eq!(project.pronunciation, replacement);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.pronunciation, [("漢字".into(), "かんじ".into())].into());
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.pronunciation, replacement);

        let persisted = serde_json::to_value(&project).unwrap();
        assert_eq!(persisted["pronunciation"]["東京 タワー"], "とうきょう タワー");
        assert!(persisted["additional_scenes"][0].get("pronunciation").is_none());
        let extracted = project.take_scene(1).unwrap();
        assert_eq!(extracted.pronunciation, replacement);
    }



    #[test]
    fn layer_space_is_not_saved_but_explicit_layers_gaps_and_customizations_are() {
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1)];
        project.ensure_layer_space(6, &History::default());
        let saved = serde_json::to_vec(&project).unwrap();
        project.ensure_layer_space(30, &History::default());
        assert_eq!(serde_json::to_vec(&project).unwrap(), saved);
        let mut scene = project.clone();
        scene.tracks[4].visible = false;
        project.additional_scenes.push(scene);
        project.tracks[3].clips.push(clip(1, "text", 0, 5, ClipKind::Text));
        let restored: Project = serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        assert_eq!(restored.tracks.len(), 4);
        assert_eq!(restored.tracks[3].clips[0].name, "text");
        assert_eq!(restored.additional_scenes[0].tracks.len(), 5);
        assert!(!restored.additional_scenes[0].tracks[4].visible);
        assert_eq!(serde_json::from_slice::<Project>(&saved).unwrap().tracks.len(), 1);
    }

    #[test]
    fn layer_space_keeps_old_clips_and_places_new_dialogue_before_spare_rows() {
        let mut project = Project::sample();
        project.tracks = vec![
            track(1, "Video", TrackKind::Video, vec![]),
            track(2, "Audio", TrackKind::Audio, vec![]),
            track(3, "Text", TrackKind::Text, vec![clip(20, "hello", 0, 30, ClipKind::Text)]),
        ];
        project.prepare_editor_layers();
        project.ensure_layer_space(5, &History::default());
        assert_eq!(project.tracks.len(), 9);
        assert!(project.tracks.iter().all(|t| t.name.is_empty() && t.kind.accepts(ClipKind::Audio) && t.kind.accepts(ClipKind::Text)));
        assert_eq!(project.tracks[2].clips[0].id, 20);
        let mut history = History::default();
        let tracks = vec![track(10, "voice", TrackKind::Audio, vec![])];
        history.execute(&mut project, EditCommand::AddTracks { tracks }).unwrap();
        assert_eq!(project.tracks[3].name, "voice");
        project.ensure_layer_space(8, &history);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[3].id, 4);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[3].id, 10);
        project.validate().unwrap();
    }

    #[test]
    fn adding_multiple_tracks_is_atomic_and_undoes_as_one_edit() {
        let mut project = Project::sample();
        let first = track(20, "first", TrackKind::Text, vec![]);
        let invalid = track(21, "invalid", TrackKind::Text, vec![clip(901, "bad", 0, 0, ClipKind::Text)]);
        assert!(project.execute(EditCommand::AddTracks { tracks: vec![first, invalid] }).is_err());
        assert_eq!(project.tracks.len(), 10);

        let original_len = project.tracks.len();
        let tracks = vec![
            track(20, "first", TrackKind::Text, vec![]),
            track(21, "second", TrackKind::Text, vec![]),
        ];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::AddTracks { tracks }).unwrap();
        assert_eq!(project.tracks[original_len].id, 20);
        assert_eq!(project.tracks[original_len + 1].id, 21);
        assert!(project.execute(EditCommand::RemoveTracksAt { index: original_len + 1, track_ids: vec![20] }).is_err());
        assert_eq!(project.tracks.len(), original_len + 2);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks.len(), original_len);
        assert!(!history.undo(&mut project).unwrap());
    }
    #[test]
    fn deleting_a_reordered_track_undoes_with_its_clips_and_flags() {
        let mut project = Project::sample();
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetTrackFlags {
            track_id: 1,
            visible: false,
            muted: true,
        }).unwrap();
        history.execute(&mut project, EditCommand::MoveTracks {
            track_ids: BTreeSet::from([1]), delta: 4,
        }).unwrap();
        let before = project.tracks.clone();
        history.execute(&mut project, EditCommand::RemoveTracks { track_ids: BTreeSet::from([3]) }).unwrap();
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(
            serde_json::to_value(&project.tracks).unwrap(),
            serde_json::to_value(&before).unwrap(),
        );
    }

    #[test]
    fn deleted_layers_can_be_restored_after_growing_the_viewport() {
        let mut project = Project::sample();
        project.tracks = (1..=3).map(Track::empty_layer).collect();
        let mut history = History::default();
        history.execute(&mut project, EditCommand::RemoveTracks { track_ids: BTreeSet::from([2, 3]) }).unwrap();
        project.ensure_layer_space(6, &history);
        history.undo(&mut project).unwrap();
        assert_eq!(persisted_tracks(&project.tracks).iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(project.tracks.iter().map(|t| t.id).collect::<HashSet<_>>().len(), project.tracks.len());
    }

    #[test]
    fn selected_layers_move_and_delete_together_with_atomic_boundaries() {
        let mut project = Project::sample();
        project.tracks = (1..=6).map(Track::empty_layer).collect();
        let ids = |p: &Project| p.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
        let track_ids = BTreeSet::from([1, 2, 4]);
        let shift = |delta| EditCommand::MoveTracks { track_ids: track_ids.clone(), delta };
        let mut history = History::default();
        assert!(history.execute(&mut project, shift(-1)).is_err());
        assert!(history.execute(&mut project, shift(3)).is_err());
        assert_eq!(ids(&project), [1, 2, 3, 4, 5, 6]);
        history.execute(&mut project, shift(1)).unwrap();
        assert_eq!(ids(&project), [3, 1, 2, 5, 4, 6]);
        history.execute(&mut project, EditCommand::RemoveTracks { track_ids }).unwrap();
        assert_eq!(ids(&project), [3, 5, 6]);
        history.undo(&mut project).unwrap();
        assert_eq!(ids(&project), [3, 1, 2, 5, 4, 6]);
        history.undo(&mut project).unwrap();
        assert_eq!(ids(&project), [1, 2, 3, 4, 5, 6]);
        history.redo(&mut project).unwrap();
        history.redo(&mut project).unwrap();
        assert_eq!(ids(&project), [3, 5, 6]);
    }

    #[test]
    fn paste_layers_redoes_inside_existing_empty_rows_without_insertion() {
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(7)];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::PasteLayers {
            index: 0, layers: vec![vec![clip(901, "first", 10, 5, ClipKind::Text)]],
        }).unwrap();
        history.undo(&mut project).unwrap();
        assert!(project.tracks[0].clips.is_empty());
        history.redo(&mut project).unwrap();
        assert_eq!((project.tracks.len(), project.tracks[0].id, project.tracks[0].clips[0].start_frame), (1, 7, 10));
    }

    #[test]
    fn paste_layers_reuses_empty_rows_inserts_before_occupied_and_round_trips() {
        let mut project = Project::sample();
        let mut reusable = track(10, "custom", TrackKind::Mixed, vec![]);
        reusable.visible = false;
        reusable.volume = 42.0;
        project.tracks = vec![
            reusable,
            track(20, "occupied", TrackKind::Mixed, vec![clip(100, "keep", 0, 10, ClipKind::Text)]),
            Track::empty_layer(30),
        ];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::PasteLayers {
            index: 0,
            layers: vec![
                vec![clip(901, "first", 10, 5, ClipKind::Text)],
                vec![],
                vec![clip(902, "last", 20, 5, ClipKind::Text)],
            ],
        }).unwrap();

        assert_eq!(project.tracks.iter().map(|track| track.id).collect::<Vec<_>>(), [10, 31, 32, 20, 30]);
        assert_eq!((project.tracks[0].name.as_str(), project.tracks[0].visible, project.tracks[0].volume), ("custom", false, 42.0));
        assert_eq!(project.tracks[0].clips[0].id, 901);
        assert!(project.tracks[1].clips.is_empty());
        assert_eq!(project.tracks[2].clips[0].id, 902);
        assert_eq!(project.tracks[3].clips[0].id, 100);
        project.ensure_layer_space(8, &history);

        assert!(history.undo(&mut project).unwrap());
        assert_eq!(persisted_tracks(&project.tracks).iter().map(|track| track.id).collect::<Vec<_>>(), [10, 20, 30]);
        assert!(project.tracks[0].clips.is_empty());
        assert_eq!(project.tracks[0].name, "custom");
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(persisted_tracks(&project.tracks).iter().map(|track| track.id).collect::<Vec<_>>(), [10, 31, 32, 20, 30]);
        assert_eq!(project.tracks[2].clips[0].id, 902);
    }

    #[test]
    fn paste_layers_validates_atomically_before_inserting_or_recording_history() {
        let mut project = Project::sample();
        project.tracks = vec![
            track(10, "occupied", TrackKind::Mixed, vec![clip(100, "keep", 0, 10, ClipKind::Text)]),
            Track::empty_layer(11),
        ];
        let before = serde_json::to_value(&project.tracks).unwrap();
        let mut history = History::default();
        assert!(history.execute(&mut project, EditCommand::PasteLayers {
            index: 0,
            layers: vec![
                vec![clip(901, "valid", 10, 5, ClipKind::Text)],
                vec![clip(902, "invalid", 20, 0, ClipKind::Text)],
            ],
        }).is_err());
        assert_eq!(serde_json::to_value(&project.tracks).unwrap(), before);
        assert!(!history.can_undo());
    }

    #[test]
    fn adding_clips_is_atomic_and_undoes_redoes_as_one_edit() {
        let mut project = Project::sample();
        let before = project.clone();
        let invalid = vec![
            (3, clip(901, "first", 0, 10, ClipKind::Text)),
            (99, clip(902, "invalid", 0, 10, ClipKind::Text)),
        ];
        assert!(project.execute(EditCommand::AddClips { clips: invalid }).is_err());
        assert_eq!(project.tracks[3].clips.len(), before.tracks[3].clips.len());

        let mut history = History::default();
        let clips = vec![
            (3, clip(901, "first", 20, 10, ClipKind::Text)),
            (4, clip(902, "second", 10, 10, ClipKind::Text)),
        ];
        history.execute(&mut project, EditCommand::AddClips { clips }).unwrap();
        assert!(project.tracks[3].clips.iter().any(|clip| clip.id == 901));
        assert!(project.tracks[4].clips.iter().any(|clip| clip.id == 902));
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks.iter().flat_map(|track| &track.clips)
            .any(|clip| clip.id == 901 || clip.id == 902));
        assert!(!history.undo(&mut project).unwrap());
        assert!(history.redo(&mut project).unwrap());
        assert!(project.tracks[3].clips.iter().any(|clip| clip.id == 901));
        assert!(project.tracks[4].clips.iter().any(|clip| clip.id == 902));
    }

    #[test]
    fn replacing_clips_is_atomic_and_round_trips_through_history() {
        let mut project = Project::sample();
        project.tracks = vec![track(1, "voice", TrackKind::Audio, vec![
            clip(10, "old", 0, 10, ClipKind::Audio),
        ])];
        let original = serde_json::to_value(&project.tracks[0].clips).unwrap();
        let mut history = History::default();
        let replacement = vec![
            (1, clip(10, "same id", 0, 5, ClipKind::Audio)),
            (1, clip(11, "new id", 5, 5, ClipKind::Audio)),
        ];

        history.execute(&mut project, EditCommand::ReplaceClips {
            moves: HashMap::new(),
            remove: vec![(1, 10)],
            insert: replacement.clone(),
        }).unwrap();
        assert_eq!(project.tracks[0].clips.iter().map(|clip| clip.id).collect::<Vec<_>>(), [10, 11]);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips.iter().map(|clip| clip.id).collect::<Vec<_>>(), [10]);
        assert_eq!(serde_json::to_value(&project.tracks[0].clips).unwrap(), original);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips.iter().map(|clip| clip.id).collect::<Vec<_>>(), [10, 11]);

        let before = serde_json::to_value(&project.tracks[0].clips).unwrap();
        assert!(history.execute(&mut project, EditCommand::ReplaceClips {
            moves: HashMap::new(),
            remove: vec![(1, 10), (1, 11)],
            insert: vec![
                (1, clip(12, "overlap", 0, 6, ClipKind::Audio)),
                (1, clip(13, "overlap", 5, 5, ClipKind::Audio)),
            ],
        }).is_err());
        assert_eq!(serde_json::to_value(&project.tracks[0].clips).unwrap(), before);
    }

    #[test]
    fn media_source_replacement_is_slot_scoped_atomic_and_reversible() {
        use MediaTarget::Clip as Source;
        let mut project = Project::sample();
        let mut base = clip(901, "base", 0, 10, ClipKind::Video);
        base.source = Some("replacement.mp4".into());
        let mut scene_clip = clip(901, "scene", 0, 10, ClipKind::Image);
        scene_clip.source = Some("old.png".into());
        let mut empty_source = clip(902, "empty", 0, 10, ClipKind::Video);
        empty_source.source = Some(String::new());
        project.tracks = vec![track(1, "base", TrackKind::Video, vec![base.clone()])];
        project.additional_scenes = vec![Project {
            tracks: vec![track(2, "scene", TrackKind::Video, vec![scene_clip.clone(), empty_source.clone()])],
            ..Project::sample()
        }];

        assert!(project.execute(EditCommand::ReplaceMediaSources {
            changes: vec![(1, Source(901), "new.png".into()), (1, Source(999), "missing.png".into())],
        }).is_err());
        assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source, scene_clip.source);
        assert_eq!(project.tracks[0].clips[0].source, base.source);

        let mut history = History::default();
        history.execute(&mut project, EditCommand::ReplaceMediaSources {
            changes: vec![(1, Source(901), "new.png".into()), (1, Source(902), "new.mp4".into())],
        }).unwrap();
        assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source.as_deref(), Some("new.png"));
        assert_eq!(project.additional_scenes[0].tracks[0].clips[1].source.as_deref(), Some("new.mp4"));
        assert_eq!(project.tracks[0].clips[0].source.as_deref(), Some("replacement.mp4"));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source, scene_clip.source);
        assert_eq!(project.additional_scenes[0].tracks[0].clips[1].source, empty_source.source);
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.additional_scenes[0].tracks[0].clips[0].source.as_deref(), Some("new.png"));
        assert_eq!(project.additional_scenes[0].tracks[0].clips[1].source.as_deref(), Some("new.mp4"));
    }

    #[test]
    fn voice_characters_are_root_global_and_scene_extraction_inherits_them() {
        let mut project = Project::sample();
        project.voice_characters.insert("reimu".into(), VoiceProfile::Style(1));
        project.additional_scenes.push(Project::sample());
        assert!(project.validate().is_ok());
        let selected = project.take_scene(1).unwrap();
        assert_eq!(selected.voice_characters.get("reimu"), Some(&VoiceProfile::Style(1)));

        let mut project = Project::sample();
        project.voice_characters.insert("   ".into(), VoiceProfile::Style(1));
        assert!(project.validate().is_err());
        let mut project = Project::sample();
        let mut scene = Project::sample();
        scene.voice_characters.insert("marisa".into(), VoiceProfile::Style(2));
        project.additional_scenes.push(scene);
        assert!(project.validate().is_err());
    }

    #[test]
    fn voice_characters_default_and_skip_serializing_when_empty() {
        let mut old = serde_json::to_value(Project::sample()).unwrap();
        old.as_object_mut().unwrap().remove("voice_characters");
        let legacy: Project = serde_json::from_value(old).unwrap();
        assert!(legacy.voice_characters.is_empty());
        let encoded = serde_json::to_value(Project::sample()).unwrap();
        assert!(!encoded.as_object().unwrap().contains_key("voice_characters"));
    }

    #[test]
    fn extracting_a_scene_with_references_is_rejected() {
        let mut project = Project::sample();
        project.additional_scenes.push(Project::sample());
        project.additional_scenes[0].tracks[0].clips[0].scene_ref = Some(0);
        assert!(project.clone().take_scene(1).is_err());
        project.tracks[0].clips[0].scene_ref = Some(1);
        assert!(project.take_scene(0).is_err());
    }
    #[test]
    fn legacy_project_defaults_optional_fields_and_scene_selection_is_flat() {
        let mut project = Project::sample();
        project.additional_scenes = vec![Project::sample(), Project::sample()];
        project.additional_scenes[0].tracks[0].clips[0].id = 100;
        project.validate().unwrap();
        let selected = project.clone().take_scene(1).unwrap();
        assert!(selected.additional_scenes.is_empty());
        assert_eq!(selected.tracks[0].clips[0].id, 100);
        let root = project.clone().take_scene(0).unwrap();
        assert!(root.additional_scenes.is_empty());
        assert!(project.take_scene(3).is_err());
        let mut old = serde_json::to_value(Project::sample()).unwrap();
        old.as_object_mut().unwrap().remove("additional_scenes");
        for track in old["tracks"].as_array_mut().unwrap() {
            for clip in track["clips"].as_array_mut().unwrap() {
                clip.as_object_mut().unwrap().remove("effects");
            }
        }
        let legacy: Project = serde_json::from_value(old).unwrap();
        assert!(legacy.additional_scenes.is_empty());
        assert!(legacy.tracks[0].clips[0].effects.is_empty());
        assert_eq!(legacy.schema_version, 1);
    }

    #[test]
    fn background_argb_defaults_and_round_trips() {
        let mut old = serde_json::to_value(Project::sample()).unwrap();
        old.as_object_mut().unwrap().remove("background_argb");
        let legacy: Project = serde_json::from_value(old).unwrap();
        assert_eq!(legacy.background_argb, 0xff00_0000);

        let mut project = Project::sample();
        for background_argb in [0x0000_0000, 0x8040_2010] {
            project.background_argb = background_argb;
            let path = std::env::temp_dir().join(format!(
                "svvm-background-test-{}-{}.svvm",
                std::process::id(),
                SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
            ));
            project.save(&path).unwrap();
            let loaded = Project::load(&path).unwrap();
            fs::remove_file(path).unwrap();
            assert_eq!(loaded.background_argb, background_argb);
        }
        let encoded = serde_json::to_value(Project::sample()).unwrap();
        assert!(!encoded.as_object().unwrap().contains_key("background_argb"));
    }

    #[test]
    fn nested_scenes_and_invalid_effects_are_rejected() {
        let mut project = Project::sample();
        let mut child = Project::sample();
        child.tracks[0].clips[0].effects = vec![ClipEffect::Blur { sigma: f32::NAN }];
        project.additional_scenes.push(child);
        assert!(project.validate().is_err());

        let mut project = Project::sample();
        project.additional_scenes.push(Project::sample());
        project.additional_scenes[0].additional_scenes.push(Project::sample());
        assert!(project.validate().is_err());

        let mut clip = clip(1, "test", 0, 10, ClipKind::Video);
        clip.source = Some("test.mp4".into());
        clip.effects = vec![ClipEffect::Gain { db: 61.0 }];
        assert!(validate_clip(&clip).is_err());
    }

    #[test]
    fn shadow_validates_reference_ranges() {
        assert!(ClipEffect::Shadow {
            color_argb: 0xffff_ffff, x: 100_000., y: -100_000., opacity: 100., blur: 250.,
        }.validate());
        for effect in [
            ClipEffect::Shadow { color_argb: 0, x: f32::NAN, y: 0., opacity: 50., blur: 3. },
            ClipEffect::Shadow { color_argb: 0, x: 0., y: 100_001., opacity: 50., blur: 3. },
            ClipEffect::Shadow { color_argb: 0, x: 0., y: 0., opacity: -0.1, blur: 3. },
            ClipEffect::Shadow { color_argb: 0, x: 0., y: 0., opacity: 50., blur: 250.1 },
        ] {
            assert!(!effect.validate());
        }
    }

    #[test]
    fn crop_effect_validates_bounds_and_visual_clip_kind() {
        let maximum = ClipEffect::Crop {
            left: 100_000., right: 100_000., top: 100_000., bottom: 100_000., center: true,
        };
        assert!(maximum.validate());
        let mut video = clip(1, "video", 0, 10, ClipKind::Video);
        video.source = Some("video.mp4".into());
        assert!(validate_effects(&video, std::slice::from_ref(&maximum)).is_ok());
        assert!(validate_effects(&clip(2, "image", 0, 10, ClipKind::Image), std::slice::from_ref(&maximum)).is_ok());
        assert!(!ClipEffect::Crop {
            left: 100_001., right: 0., top: 0., bottom: 0., center: true,
        }.validate());
        assert!(validate_effects(&clip(3, "audio", 0, 10, ClipKind::Audio), std::slice::from_ref(&maximum)).is_err());
    }

    #[test]
    fn replacing_clip_effects_is_atomic_and_round_trips_through_history() {
        let mut project = Project::sample();
        let original = vec![ClipEffect::Gain { db: 2.0 }, ClipEffect::Gain { db: -3.0 }];
        project.tracks[5].clips[0].effects = original.clone();
        assert!(ClipEffect::Brightness { amount: -1.0 }.validate());
        assert!(ClipEffect::Brightness { amount: 1.0 }.validate());
        assert!(!ClipEffect::Brightness { amount: 1.01 }.validate());
        assert!(ClipEffect::FadeIn { seconds: 24.4 }.validate());
        assert!(ClipEffect::FlipHorizontal.validate());
        assert!(ClipEffect::Gamma { gamma: 0.01, red: 10.0, green: 1.0, blue: 1.0 }.validate());
        assert!(!ClipEffect::Gamma { gamma: 1.0, red: f32::NAN, green: 1.0, blue: 1.0 }.validate());
        assert!(ClipEffect::Sharpen { sharpness: 10.0, threshold: 100.0 }.validate());
        assert!(!ClipEffect::Sharpen { sharpness: 1.0, threshold: 100.01 }.validate());
        for effects in [
            vec![ClipEffect::Grayscale],
            vec![ClipEffect::Gain { db: f32::NAN }],
            vec![ClipEffect::Brightness { amount: f32::NAN }],
            vec![ClipEffect::Brightness { amount: 1.01 }],
            vec![ClipEffect::FlipHorizontal],
            vec![ClipEffect::Gamma { gamma: 1.0, red: 1.0, green: 1.0, blue: 1.0 }],
            vec![ClipEffect::Sharpen { sharpness: 1.0, threshold: 0.0 }],
            vec![ClipEffect::FadeIn { seconds: 0.0 }],
            vec![ClipEffect::FadeOut { seconds: 60.1 }],
        ] {
            assert!(project.execute(EditCommand::SetClipEffects { clip_id: 600, effects }).is_err());
            assert_eq!(project.tracks[5].clips[0].effects, original);
        }

        let replacement = vec![ClipEffect::Gain { db: 5.0 }, ClipEffect::FadeOut { seconds: 60.0 }];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipEffects {
            clip_id: 600,
            effects: replacement.clone(),
        }).unwrap();
        assert_eq!(project.tracks[5].clips[0].effects, replacement);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].effects, original);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].effects, replacement);
    }

    #[test]
    fn video_effects_allow_mixed_audio_and_visual_on_files_and_scene_references() {
        let mut video = clip(1, "video", 0, 10, ClipKind::Video);
        video.source = Some("video.mp4".into());
        let mixed = vec![ClipEffect::Invert, ClipEffect::Volume { percent: 100.0 }];
        assert!(validate_effects(&video, &mixed).is_ok());
        assert!(ClipEffect::Volume { percent: 0.0 }.validate());
        assert!(ClipEffect::Volume { percent: 10_000.0 }.validate());
        assert!(!ClipEffect::Volume { percent: f32::NAN }.validate());
        assert!(!ClipEffect::Volume { percent: 10_000.1 }.validate());

        let mut scene = clip(2, "scene", 0, 10, ClipKind::Video);
        scene.scene_ref = Some(1);
        assert!(validate_effects(&scene, &mixed).is_ok());
        assert!(validate_effects(&clip(3, "generated", 0, 10, ClipKind::Video), &[ClipEffect::Volume { percent: 100.0 }]).is_err());

        let mut project = Project::sample();
        project.tracks[1].clips[0].source = Some("video.mp4".into());
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipEffects { clip_id: 200, effects: mixed.clone() }).unwrap();
        assert_eq!(project.tracks[1].clips[0].effects, mixed);
        history.undo(&mut project).unwrap();
        assert!(project.tracks[1].clips[0].effects.is_empty());
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].effects, mixed);

        let mut project = Project::sample();
        project.additional_scenes.push(Project::sample());
        project.tracks[1].clips[0].scene_ref = Some(1);
        project.execute(EditCommand::SetClipEffects { clip_id: 200, effects: mixed.clone() }).unwrap();
        project.validate().unwrap();
        assert_eq!(project.tracks[1].clips[0].effects, mixed);
    }

    #[test]
    fn audio_track_index_is_sparse_bounded_and_undoable() {
        let mut project = Project::sample();
        let mut history = History::default();
        let default_json = serde_json::to_value(&project).unwrap();
        assert!(!default_json["tracks"][1]["clips"][0].as_object().unwrap().contains_key("audio_track_index"));
        let video_id = 200;
        assert!(history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id: video_id, index: 1 }).is_err());
        project.tracks[1].clips[0].source = Some("multi.mkv".into());
        for index in [100_001, usize::MAX] {
            assert!(history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id: video_id, index }).is_err());
            assert_eq!(project.tracks[1].clips[0].audio_track_index, 0);
        }
        for clip_id in [100, 300] {
            assert!(history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id, index: 1 }).is_err());
        }

        history.execute(&mut project, EditCommand::SetAudioTrackIndex { clip_id: video_id, index: 2 }).unwrap();
        assert_eq!(project.tracks[1].clips[0].audio_track_index, 2);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].audio_track_index, 0);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].audio_track_index, 2);

        let json = serde_json::to_value(&project).unwrap();
        assert_eq!(json["tracks"][1]["clips"][0]["audio_track_index"], 2);
        let mut legacy = json;
        legacy["tracks"][1]["clips"][0].as_object_mut().unwrap().remove("audio_track_index");
        assert_eq!(serde_json::from_value::<Project>(legacy).unwrap().tracks[1].clips[0].audio_track_index, 0);
    }

    #[test]
    fn clip_audio_rejects_invalid_values_and_kinds_atomically_and_undoes() {
        let mut project = Project::sample();
        let mut history = History::default();
        let original = project.tracks[5].clips[0].sound;
        for sound in [
            ClipAudio { volume: -1.0, pan: 0.0 },
            ClipAudio { volume: 10_001.0, pan: 0.0 },
            ClipAudio { volume: f32::NAN, pan: 0.0 },
            ClipAudio { volume: 100.0, pan: 101.0 },
        ] {
            assert!(history.execute(&mut project, EditCommand::SetClipAudio { clip_id: 600, sound }).is_err());
            assert_eq!(project.tracks[5].clips[0].sound, original);
        }
        assert!(history.execute(&mut project, EditCommand::SetClipAudio {
            clip_id: 300,
            sound: ClipAudio { volume: 125.0, pan: -20.0 },
        }).is_err());
        assert_eq!(project.tracks[2].clips[0].sound, ClipAudio::default());

        assert!(project.execute(EditCommand::SetClipAudio {
            clip_id: 100,
            sound: ClipAudio { volume: 100.0, pan: 0.0 },
        }).is_err());
        assert_eq!(project.tracks[0].clips[0].sound, original);

        let mut invalid = clip(1, "invalid", 0, 1, ClipKind::Text);
        invalid.sound.volume = 101.0;
        assert!(validate_clip(&invalid).is_err());
        let encoded = serde_json::to_value(Project::sample()).unwrap();
        let sample_clip = &encoded["tracks"][0]["clips"][0];
        assert!(!sample_clip.as_object().unwrap().contains_key("sound"));
        assert_eq!(serde_json::from_value::<ClipAudio>(serde_json::json!({})).unwrap(), ClipAudio::default());

        let sound = ClipAudio { volume: 250.0, pan: 35.0 };
        history.execute(&mut project, EditCommand::SetClipAudio { clip_id: 200, sound }).unwrap();
        assert_eq!(project.tracks[1].clips[0].sound, sound);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].sound, ClipAudio::default());
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].sound, sound);
    }

    #[test]
    fn clip_fade_validates_defaults_legacy_json_and_history_for_audio_and_video() {
        let mut project = Project::sample();
        let sample_clip = &mut project.tracks[0].clips[0];
        assert_eq!(sample_clip.fade, ClipFade::default());
        assert!(!serde_json::to_value(&project).unwrap()["tracks"][0]["clips"][0]
            .as_object().unwrap().contains_key("fade"));

        let fade = ClipFade { in_seconds: 1.25, out_seconds: 2.5 };
        assert!(fade.validate());
        assert!(ClipFade { in_seconds: 100_000.0, out_seconds: 100_000.0 }.validate());
        for invalid in [
            ClipFade { in_seconds: f32::NAN, out_seconds: 0.0 },
            ClipFade { in_seconds: f32::INFINITY, out_seconds: 0.0 },
            ClipFade { in_seconds: -0.1, out_seconds: 0.0 },
            ClipFade { in_seconds: 100_000.1, out_seconds: 0.0 },
            ClipFade { in_seconds: 0.0, out_seconds: f32::NEG_INFINITY },
        ] {
            assert!(!invalid.validate());
            assert!(project.execute(EditCommand::SetClipFade { clip_id: 100, fade: invalid }).is_err());
        }
        project.execute(EditCommand::SetClipFade { clip_id: 100, fade }).unwrap();
        assert_eq!(project.tracks[0].clips[0].fade, fade);
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipFade { clip_id: 100, fade: ClipFade::default() }).unwrap();
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].fade, fade);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].fade, ClipFade::default());

        let legacy: Clip = serde_json::from_str(
            r#"{"id":1,"name":"old","start_frame":0,"duration_frames":10,"source":null,"kind":"video"}"#,
        ).unwrap();
        assert_eq!(legacy.fade, ClipFade::default());

        history.execute(&mut project, EditCommand::SetClipFade { clip_id: 600, fade }).unwrap();
        assert_eq!(project.tracks[5].clips[0].fade, fade);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].fade, ClipFade::default());
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].fade, fade);
    }

    #[test]
    fn old_clip_json_defaults_source_frame_and_keyframe_mode() {
        let clip: Clip = serde_json::from_str(
            r#"{"id":1,"name":"media","start_frame":0,"duration_frames":10,"source":null,"kind":"audio","scale_keyframes":[{"frame":0,"value":10.0}]}"#,
        )
        .unwrap();
        assert_eq!(clip.source_start_frame, 0);
        assert_eq!(clip.rotation, 0.0);
        assert!(clip.rotation_keyframes.is_empty());
        assert_eq!(clip.scale_keyframes[0].interpolation, InterpolationMode::Linear);
    }

    #[test]
    fn rotation_defaults_serializes_compactly_and_validates_bounds() {
        let project = Project::sample();
        let encoded = serde_json::to_value(&project).unwrap();
        assert!(!encoded.as_object().unwrap().contains_key("rotation"));
        assert!(!encoded["tracks"][0]["clips"][0].as_object().unwrap().contains_key("rotation"));
        assert!(!encoded["tracks"][0]["clips"][0].as_object().unwrap().contains_key("rotation_keyframes"));

        let mut project = project;
        project.rotation = 100_000.0;
        project.tracks[0].clips[0].rotation = -100_000.0;
        project.tracks[0].clips[0].rotation_keyframes = vec![Keyframe {
            frame: 0, value: 100_000.0, interpolation: InterpolationMode::Linear,
        }];
        assert!(project.validate().is_ok());
        project.tracks[0].clips[0].rotation_keyframes[0].value = 100_001.0;
        assert!(project.validate().is_err());
    }


    #[test]
    fn portrait_assignment_and_speech_visibility_are_undoable() {
        let mut project = Project::sample();
        let mut image = clip(100, "base", 0, 20, ClipKind::Image);
        image.source = Some("base.png".into());
        project.tracks[0].clips = vec![image];
        let mut history = History::default();
        let command = |name: &str, hide| EditCommand::SetPortrait {
            clip_id: 100,
            portrait: Some(PortraitClip { character: name.into(), role: PortraitRole::Base, hide_when_no_speech: hide }),
        };
        assert!(history.execute(&mut project, command(" ", true)).is_err());
        history.execute(&mut project, command("A", false)).unwrap();
        history.execute(&mut project, command("A", true)).unwrap();
        let saved: Project = serde_json::from_value(serde_json::to_value(&project).unwrap()).unwrap();
        assert!(crate::portrait_timeline::resolve(&saved).unwrap().tracks[0].clips[0].hidden);
        history.undo(&mut project).unwrap();
        assert!(!crate::portrait_timeline::resolve(&project).unwrap().tracks[0].clips[0].hidden);
        history.undo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].portrait.is_none());
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "A");
        let expression = |hide| EditCommand::SetPortrait {
            clip_id: 100,
            portrait: Some(PortraitClip { character: "B".into(), role: PortraitRole::Expression, hide_when_no_speech: hide }),
        };
        assert!(history.execute(&mut project, expression(true)).is_err());
        history.execute(&mut project, expression(false)).unwrap();
        assert!(project.tracks[0].clips[0].is_expression());
        history.undo(&mut project).unwrap();
        assert!(!project.tracks[0].clips[0].is_expression());
        assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "A");
    }

    #[test]
    fn clip_hidden_and_remark_default_legacy_and_history() {
        let legacy: Clip = serde_json::from_str(
            r#"{"id":1,"name":"old","start_frame":0,"duration_frames":10,"source":null,"kind":"video"}"#,
        )
        .unwrap();
        assert!(!legacy.hidden);
        assert!(legacy.remark.is_empty());
        let encoded = serde_json::to_value(&legacy).unwrap();
        assert!(!encoded.as_object().unwrap().contains_key("hidden"));
        assert!(!encoded.as_object().unwrap().contains_key("remark"));

        let mut project = Project::sample();
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipHidden {
            clip_id: 100, hidden: true,
        }).unwrap();
        history.execute(&mut project, EditCommand::SetClipRemark {
            clip_id: 100, remark: "note".into(),
        }).unwrap();
        assert!(project.tracks[0].clips[0].hidden);
        assert_eq!(project.tracks[0].clips[0].remark, "note");
        history.undo(&mut project).unwrap();
        history.undo(&mut project).unwrap();
        assert!(!project.tracks[0].clips[0].hidden);
        assert!(project.tracks[0].clips[0].remark.is_empty());
        history.redo(&mut project).unwrap();
        history.redo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].hidden);
        assert_eq!(project.tracks[0].clips[0].remark, "note");
    }

    #[test]
    fn caption_only_edits_refit_automatic_text_and_undo_preserves_manual_sizes() {
        let mut project = Project::sample();
        let (w, h) = (project.width, project.height);
        let caption = &mut project.tracks[0].clips[0];
        caption.kind = ClipKind::Text;
        caption.name = "短い".into();
        crate::caption_layout::style_dialogue(caption, w, h);
        let id = caption.id;
        let initial = caption.text_style.clone();
        let long = "長い字幕です。".repeat(100);
        let edit = |change| EditCommand::ReplaceItemFields { changes: vec![(id, change)] };
        let mut history = History::default();
        history.execute(&mut project, edit(ItemReplacement::Text(long.clone()))).unwrap();
        let small = project.tracks[0].clips[0].text_style.clone();
        assert!(small.as_ref().unwrap().font_size < initial.as_ref().unwrap().font_size);
        history.execute(&mut project, edit(ItemReplacement::RichText("短い".into(), vec![], true))).unwrap();
        assert_eq!(project.tracks[0].clips[0].text_style, initial);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].text_style, small);
        // A manually chosen size can coincide with the automatic size of the replacement.
        project.tracks[0].clips[0].text_style = initial.clone();
        history.execute(&mut project, edit(ItemReplacement::Text("短い".into()))).unwrap();
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].name, long);
        assert_eq!(project.tracks[0].clips[0].text_style, initial);
    }

    #[test]
    fn batch_commands_are_atomic_and_undo_as_one_history_action() {
        let mut project = Project::sample();
        let id = project.tracks[0].clips[0].id;
        let mut history = History::default();

        history.execute(&mut project, EditCommand::Batch(vec![
            EditCommand::SetClipHidden { clip_id: id, hidden: true },
            EditCommand::ReplaceItemFields {
                changes: vec![(id, ItemReplacement::Remark("batched".into()))],
            },
        ])).unwrap();
        assert!(project.tracks[0].clips[0].hidden);
        assert_eq!(project.tracks[0].clips[0].remark, "batched");
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks[0].clips[0].hidden);
        assert!(project.tracks[0].clips[0].remark.is_empty());
        assert!(history.redo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].hidden);
        assert_eq!(project.tracks[0].clips[0].remark, "batched");

        let before = serde_json::to_value(&project).unwrap();
        assert!(history.execute(&mut project, EditCommand::Batch(vec![
            EditCommand::SetClipHidden { clip_id: id, hidden: false },
            EditCommand::ReplaceItemFields {
                changes: vec![(u64::MAX, ItemReplacement::Remark("failure".into()))],
            },
        ])).is_err());
        assert_eq!(serde_json::to_value(&project).unwrap(), before);
        assert!(history.can_undo());
    }

    #[test]
    fn portrait_character_replacement_is_undoable_and_validated() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        clip.kind = ClipKind::Image;
        clip.source = Some("image.png".into());
        clip.portrait = Some(PortraitClip {
            character: "old".into(),
            role: PortraitRole::Expression,
            hide_when_no_speech: false,
        });
        let id = clip.id;
        let mut history = History::default();
        let edit = |character: &str| EditCommand::ReplaceItemFields {
            changes: vec![(id, ItemReplacement::PortraitCharacter(character.into()))],
        };

        history.execute(&mut project, edit("new")).unwrap();
        assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "new");
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "old");

        assert!(history.execute(&mut project, edit(" ")).is_err());
        project.tracks[0].clips[0].preview_locked = true;
        assert!(history.execute(&mut project, edit("locked")).is_err());
        assert_eq!(project.tracks[0].clips[0].portrait.as_ref().unwrap().character, "old");
    }

    #[test]
    fn item_text_replacement_is_atomic_and_undoable() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        clip.kind = ClipKind::Text;
        clip.name = "before".into();
        clip.remark = "old note".into();
        let id = clip.id;
        let mut history = History::default();
        let command = |other_id| EditCommand::ReplaceItemFields {
            changes: vec![
                (id, ItemReplacement::RichText("after".into(), vec![], true)),
                (other_id, ItemReplacement::Remark("new note".into())),
            ],
        };
        let value = |project: &Project| {
            let clip = &project.tracks[0].clips[0];
            format!("{}/{}", clip.name, clip.remark)
        };
        assert!(history.execute(&mut project, command(u64::MAX)).is_err());
        assert_eq!(value(&project), "before/old note");
        assert!(!history.can_undo());
        history.execute(&mut project, command(id)).unwrap();
        assert_eq!(value(&project), "after/new note");
        assert!(project.tracks[0].clips[0].hidden);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(value(&project), "before/old note");
        assert!(!project.tracks[0].clips[0].hidden);
        assert!(!history.can_undo());
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(value(&project), "after/new note");
    }

    #[test]
    fn animated_text_style_samples_and_round_trips_in_native_json() {
        let mut caption = clip(1, "caption", 0, 10, ClipKind::Text);
        caption.text_style = Some(TextStyle::default());
        caption.text_font_size_keyframes = vec![
            Keyframe { frame: 0, value: 20., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 9, value: 40., interpolation: InterpolationMode::Linear },
        ];
        assert_eq!(caption.text_style_at(0).unwrap().font_size, 20);
        assert_eq!(caption.text_style_at(9).unwrap().font_size, 40);
        let encoded = serde_json::to_vec(&caption).unwrap();
        let decoded: Clip = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.text_style_at(5).unwrap().font_size, 31);
        caption.text_font_size_keyframes[1].value = 640.;
        caption.text_line_height_keyframes = vec![Keyframe { frame: 0, value: 150., interpolation: InterpolationMode::Linear }];
        let style = caption.text_style_at(9).unwrap();
        assert_eq!((style.font_size, style.line_spacing), (640, 320));
    }

    #[test]
    fn text_style_defaults_validates_and_round_trips_through_history() {
        let legacy: Clip = serde_json::from_str(
            r#"{"id":1,"name":"old","start_frame":0,"duration_frames":10,"source":null,"kind":"text"}"#,
        )
        .unwrap();
        assert_eq!(legacy.text_style, None);
        assert!(!serde_json::to_value(&legacy).unwrap().as_object().unwrap().contains_key("text_style"));
        let style = TextStyle { font_family: "源ノ角ゴシック JP".into(), font_size: 512,
            outline_width: 300, line_spacing: 400,
            outer_outline: Some(TextOuterOutline { width: 500, color_argb: 0x80ab_cdef }),
            drop_shadow: Some(TextDropShadow { x: -4096, y: 4096, blur: 250, color_argb: 0x9900_0000 }),
            ..Default::default() };
        assert_eq!(serde_json::from_value::<TextStyle>(serde_json::to_value(&style).unwrap()).unwrap(), style);
        let old: TextStyle = serde_json::from_str(r#"{"fill":65280}"#).unwrap();
        assert!(old.font_family.is_empty());
        assert!(serde_json::to_value(&old).unwrap().get("font_family").is_none());
        assert_eq!(old.fill, 0x00ff00);
        assert_eq!(old.fill_alpha, u8::MAX);
        assert!(!old.has_paint_layers());
        for field in ["outer_outline", "drop_shadow"] {
            assert!(serde_json::to_value(&old).unwrap().get(field).is_none());
        }
        assert!(serde_json::to_value(&old).unwrap().get("fill_alpha").is_none());
        assert!(!old.underline && !old.strikethrough);
        let styled = TextStyle { underline: true, strikethrough: true, ..Default::default() };
        let encoded = serde_json::to_value(&styled).unwrap();
        assert_eq!(encoded["underline"], true);
        assert_eq!(encoded["strikethrough"], true);
        let mut project = Project::sample();
        project.tracks[0].clips.push(clip(700, "caption", 0, 10, ClipKind::Text));
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetTextStyle {
            clip_id: 700, style: Some(style.clone()),
        }).unwrap();
        assert_eq!(project.tracks[0].clips.last().unwrap().text_style.as_ref(), Some(&style));
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips.last().unwrap().text_style, None);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips.last().unwrap().text_style.as_ref(), Some(&style));
        for style in [
            TextStyle { font_family: "x\nbook".into(), ..Default::default() },
            TextStyle { font_family: "a".repeat(257), ..Default::default() },
            TextStyle { font_size: 0, ..Default::default() },
            TextStyle { font_size: TextStyle::MAX_FONT_SIZE + 1, ..Default::default() },
            TextStyle { fill: 0x0100_0000, ..Default::default() },
            TextStyle { outline: 0x0100_0000, ..Default::default() },
            TextStyle { outline_width: TextStyle::MAX_OUTLINE + 1, ..Default::default() },
            TextStyle { outline_width: 1, shadow: Some(TextShadow::Normal), ..Default::default() },
            TextStyle { outer_outline: Some(TextOuterOutline { width: 0, ..Default::default() }), ..Default::default() },
            TextStyle { outer_outline: Some(TextOuterOutline { width: 501, ..Default::default() }), ..Default::default() },
            TextStyle { drop_shadow: Some(TextDropShadow { x: i16::MIN, ..Default::default() }), ..Default::default() },
            TextStyle { drop_shadow: Some(TextDropShadow { y: 4097, ..Default::default() }), ..Default::default() },
            TextStyle { drop_shadow: Some(TextDropShadow { blur: 251, ..Default::default() }), ..Default::default() },
            TextStyle { wrap_width: 100_001, ..Default::default() },
        ] {
            assert!(validate_clip(&Clip {
                text_style: Some(style),
                ..project.tracks[0].clips.last().unwrap().clone()
            }).is_err());
        }
        let mut non_text = clip(701, "media", 0, 10, ClipKind::Video);
        non_text.text_style = Some(style.clone());
        assert!(validate_clip(&non_text).is_err());
        assert!(project.execute(EditCommand::SetTextStyle { clip_id: 1, style: Some(style) }).is_err());
    }

    #[test]
    fn easing_curves_preserve_endpoints_and_overshoot() {
        let close = |actual: f32, expected: f32| assert!((actual - expected).abs() < 0.0001, "{actual} != {expected}");
        close(InterpolationMode::Back(FadeMode::In).value_at(0.0), 0.0);
        close(InterpolationMode::Back(FadeMode::In).value_at(1.0), 1.0);
        close(InterpolationMode::Back(FadeMode::In).value_at(0.5), -0.0876975);
        close(InterpolationMode::Bounce(FadeMode::Out).value_at(1.0), 1.0);
        close(InterpolationMode::Bounce(FadeMode::Out).value_at(0.5), 0.765625);
        close(InterpolationMode::Elastic(FadeMode::Out).value_at(0.0), 0.0);
        close(InterpolationMode::Elastic(FadeMode::Out).value_at(1.0), 1.0);
        close(InterpolationMode::Elastic(FadeMode::In).value_at(0.5), 0.1875);
        close(InterpolationMode::Expo(FadeMode::In).value_at(0.0), 0.0);
        close(InterpolationMode::Expo(FadeMode::Out).value_at(1.0), 1.0);
    }

    #[test]
    fn animation_menu_creates_endpoints_and_freezes_value_in_one_undo_step() {
        let mut project = Project::sample();
        let mut history = History::default();
        let clip = &mut project.tracks[0].clips[0];
        clip.start_frame = 15;
        clip.duration_frames = 60;
        clip.rotation = 5.;
        let id = clip.id;
        let p = TransformProperty::Rotation;
        let edit = project.motion_edit(id, p, 15, Motion::Velocity, "2").unwrap();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(project.keyframe_value(id, p, 75), Some(125.));
        history.execute(&mut project, EditCommand::SetPropertyAnimation { clip_id: id, property: p, keys: vec![], base: Some(65.) }).unwrap();
        assert_eq!(project.value_at(id, p, 15), Some(65.));
        history.undo(&mut project).unwrap();
        assert_eq!(project.value_at(id, p, 45), Some(65.));
        history.undo(&mut project).unwrap();
        assert!(!project.clip_has_animation(id, p));
        assert_eq!(project.value_at(id, p, 45), Some(5.));
    }

    #[test]
    fn bezier_and_random_keyframe_sampling_is_stable_across_save_and_seek() {
        let curve = InterpolationMode::Bezier([0., 0., 1., 0.]);
        assert_eq!(curve.value_at(0.5), 0.125);
        assert!(!InterpolationMode::Bezier([-0.1, 0., 1., 1.]).valid());
        let mut clip = clip(7, "text", 20, 40, ClipKind::Text);
        clip.position_x_keyframes = vec![
            Keyframe { frame: 20, value: 0., interpolation: InterpolationMode::Random(5., 123) },
            Keyframe { frame: 60, value: 100., interpolation: curve },
        ];
        let saved: Clip = serde_json::from_str(&serde_json::to_string(&clip).unwrap()).unwrap();
        assert_eq!(saved.value_at(TransformProperty::PositionX, 25), random_ratio(1, 0., 123) * 100.);
        assert_eq!(saved.value_at(TransformProperty::PositionX, 22), clip.value_at(TransformProperty::PositionX, 22));
        assert_ne!(random_ratio(1, 0., 123), random_ratio(2, 0., 123));
        assert!(!InterpolationMode::Random(-1., 123).valid());
    }

    #[test]
    fn motion_edit_tracks_phase_and_restores_endpoint_on_undo() {
        let mut project = Project::sample();
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        let property = TransformProperty::PositionX;
        let clip = &mut project.tracks[5].clips[0];
        let id = clip.id;
        let start = clip.start_frame;
        clip.position_x_keyframes = vec![
            Keyframe { frame: start, value: 10., interpolation: InterpolationMode::Linear },
            Keyframe { frame: start + 60, value: 50., interpolation: InterpolationMode::Linear },
        ];
        let mut history = History::default();
        let edit = project.motion_edit(id, property, start, Motion::Velocity, "-1.5").unwrap();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(project.value_at(id, property, start + 20), Some(-20.));
        assert_eq!(project.keyframe_value(id, property, start + 60), Some(-80.));
        history.undo(&mut project).unwrap();
        assert_eq!(project.keyframe_value(id, property, start + 60), Some(50.));
        assert_eq!(project.keyframe_segment(id, property, start), Some(InterpolationMode::Linear));
        let edit = project.motion_edit(id, property, start, Motion::Repeat, "0.4").unwrap();
        project.execute(edit).unwrap();
        let marker = project.tracks[5].clips[0].toggle_transform_frame(start + 3).unwrap();
        project.execute(marker).unwrap();
        for (offset, value) in [(0, 10.), (3, 30.), (6, 50.), (12, 10.), (18, 50.), (60, 50.)] {
            assert_eq!(project.value_at(id, property, start + offset), Some(value));
        }
        let edit = project.motion_edit(id, property, start, Motion::Repeat, "0").unwrap();
        project.execute(edit).unwrap();
        for (offset, value) in [(0, 50.), (1, 10.), (2, 50.)] {
            assert_eq!(project.value_at(id, property, start + offset), Some(value));
        }
        for (motion, text) in [(Motion::Repeat, "-1"), (Motion::Velocity, "2000"), (Motion::Repeat, "NaN")] {
            assert!(project.motion_edit(id, property, start, motion, text).and_then(|edit| project.execute(edit)).is_err());
            assert_eq!(project.keyframe_segment(id, property, start), Some(InterpolationMode::Repeat(0.)));
        }
    }

    #[test]
    fn keyframe_interpolation_modes_use_exact_switch_frame() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].scale_keyframes = vec![
            Keyframe { frame: 0, value: 0.0, interpolation: InterpolationMode::Step },
            Keyframe { frame: 10, value: 100.0, interpolation: InterpolationMode::Smoothstep },
            Keyframe { frame: 20, value: 0.0, interpolation: InterpolationMode::Linear },
        ];
        project.tracks[5].clips[0].rotation_keyframes = vec![
            Keyframe { frame: 0, value: 350.0, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 10, value: 370.0, interpolation: InterpolationMode::Linear },
        ];
        assert_eq!(project.value_at(600, TransformProperty::Rotation, 5), Some(360.0));
        assert_eq!(project.value_at(600, TransformProperty::Rotation, 10), Some(370.0));
        let inverse = project.execute(EditCommand::SetKeyframe {
            clip_id: 600,
            property: TransformProperty::Rotation,
            frame: 10,
            value: Some(380.0),
        }).unwrap();
        assert_eq!(project.value_at(600, TransformProperty::Rotation, 5), Some(365.0));
        project.execute(inverse).unwrap();
        assert_eq!(project.value_at(600, TransformProperty::Rotation, 5), Some(360.0));
        assert_eq!(project.value_at(600, TransformProperty::Scale, 5), Some(0.0));
        assert_eq!(project.value_at(600, TransformProperty::Scale, 9), Some(0.0));
        assert_eq!(project.value_at(600, TransformProperty::Scale, 10), Some(100.0));
        assert_eq!(project.value_at(600, TransformProperty::Scale, 12), Some(89.6));
        assert_eq!(project.value_at(600, TransformProperty::Scale, 15), Some(50.0));
        let inverse = project.execute(EditCommand::SetKeyframeInterpolation {
            clip_id: 600,
            property: TransformProperty::Scale,
            frame: 0,
            interpolation: InterpolationMode::Linear,
            end_value: None,
        }).unwrap();
        assert_eq!(project.tracks[5].clips[0].scale_keyframes[0].interpolation, InterpolationMode::Linear);
        project.execute(inverse).unwrap();
        assert_eq!(project.tracks[5].clips[0].scale_keyframes[0].interpolation, InterpolationMode::Step);
        assert!(project.execute(EditCommand::SetKeyframeInterpolation {
            clip_id: 600,
            property: TransformProperty::Scale,
            frame: 1,
            interpolation: InterpolationMode::Step,
            end_value: None,
        }).is_err());
        assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 20), None);
        assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 9), None);
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetKeyframe {
            clip_id: 600, property: TransformProperty::Scale, frame: 0, value: None,
        }).unwrap();
        history.undo(&mut project).unwrap();
        assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 0), Some(InterpolationMode::Step));
        assert_eq!(project.value_at(600, TransformProperty::Scale, 9), Some(0.0));
        history.redo(&mut project).unwrap();
        assert_eq!(project.keyframe_segment(600, TransformProperty::Scale, 0), None);
    }

    #[test]
    fn grouped_transform_preserves_each_targets_animation_and_undoes_atomically() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].scale_keyframes = vec![
            Keyframe { frame: 0, value: 100., interpolation: InterpolationMode::Step },
        ];
        let mut static_clip = clip(601, "static", 0, 10, ClipKind::Image);
        static_clip.scale = 80.;
        project.tracks[5].clips.push(static_clip);
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetTransformGroup {
            property: TransformProperty::Scale,
            frame: 5,
            edits: vec![
                (600, PositionValue::Animated(Some(Keyframe {
                    frame: 5, value: 125., interpolation: InterpolationMode::Step,
                }))),
                (601, PositionValue::Static(125.)),
            ],
        }).unwrap();
        assert_eq!(project.tracks[5].clips[0].scale_keyframes[1].value, 125.);
        assert_eq!(project.tracks[5].clips[1].scale, 125.);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].scale_keyframes, vec![
            Keyframe { frame: 0, value: 100., interpolation: InterpolationMode::Step },
        ]);
        assert_eq!(project.tracks[5].clips[1].scale, 80.);

        project.tracks[5].clips[1].transition = Some(InterpolationMode::Linear);
        assert!(project.execute(EditCommand::SetTransformGroup {
            property: TransformProperty::Scale,
            frame: 5,
            edits: vec![(600, PositionValue::Static(50.)), (601, PositionValue::Static(50.))],
        }).is_err());
        assert_eq!(project.tracks[5].clips[0].scale, 100.);
        assert_eq!(project.tracks[5].clips[1].scale, 80.);
        project.tracks[5].clips[1].transition = None;

        project.tracks[5].clips[1].preview_locked = true;
        assert!(project.execute(EditCommand::SetTransformGroup {
            property: TransformProperty::Scale,
            frame: 5,
            edits: vec![(600, PositionValue::Static(50.)), (601, PositionValue::Static(50.))],
        }).is_err());
        assert_eq!(project.tracks[5].clips[0].scale, 100.);
    }

    #[test]
    fn changing_clip_length_keeps_its_start_and_rejects_invalid_ends() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].start_frame = 5;
        let original = project.tracks[5].clips[0].duration_frames;
        let mut history = History::default();
        let trim = |duration_frames| EditCommand::TrimClip { track_id: 5, clip_id: 600, duration_frames };
        for invalid in [0, u64::MAX] {
            assert!(history.execute(&mut project, trim(invalid)).is_err());
            assert_eq!(project.tracks[5].clips[0].duration_frames, original);
            assert!(!history.can_undo());
        }
        history.execute(&mut project, trim(1)).unwrap();
        assert_eq!(project.tracks[5].clips[0].duration_frames, 1);
        assert_eq!(project.tracks[5].clips[0].start_frame, 5);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[5].clips[0].duration_frames, original);
    }
    #[test]
    fn split_and_trim_validate_bounds_without_mutating() {
        let mut project = Project::sample();
        let before = project.tracks[5].clips[0].clone();
        assert!(project.execute(EditCommand::SplitClip {
            track_id: 5, clip_id: 600, frame: 0, right_id: 601,
        }).is_err());
        assert!(project.execute(EditCommand::SplitClip {
            track_id: 5, clip_id: 600, frame: 1, right_id: 600,
        }).is_err());
        assert!(project.execute(EditCommand::TrimClipStart {
            track_id: 5, clip_id: 600, start_frame: 733,
        }).is_err());
        assert_eq!(project.tracks[5].clips.len(), 1);
        assert_eq!(project.tracks[5].clips[0].start_frame, before.start_frame);
        assert_eq!(project.tracks[5].clips[0].duration_frames, before.duration_frames);

        let media = &mut project.tracks[5].clips[0];
        media.start_frame = 5;
        assert!(project.execute(EditCommand::TrimClipStart {
            track_id: 5, clip_id: 600, start_frame: 0,
        }).is_err());
        assert_eq!(project.tracks[5].clips[0].start_frame, 5);
    }

    #[test]
    fn split_and_head_trim_preserve_source_offsets_through_history() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].source_start_frame = 20;
        let effects = vec![ClipEffect::Gain { db: 2.0 }, ClipEffect::Gain { db: -3.0 }];
        project.tracks[5].clips[0].effects = effects.clone();
        project.tracks[5].clips[0].scale_keyframes = vec![Keyframe {
            frame: 100,
            value: 90.0,
            interpolation: InterpolationMode::Linear,
        }];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SplitClip {
            track_id: 5, clip_id: 600, frame: 100, right_id: 601,
        }).unwrap();
        assert_eq!(project.tracks[5].clips[1].source_start_frame, 120);
        assert_eq!(project.tracks[5].clips[1].scale_keyframes[0].frame, 100);
        assert_eq!(project.tracks[5].clips[1].effects, effects);
        assert_eq!(project.tracks[5].clips[1].effects.len(), 2);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips.len(), 1);
        assert_eq!(project.tracks[5].clips[0].source_start_frame, 20);
        assert_eq!(project.tracks[5].clips[0].effects.len(), 2);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[1].source_start_frame, 120);
        assert_eq!(project.tracks[5].clips[1].effects.len(), 2);
        history.execute(&mut project, EditCommand::TrimClipStart {
            track_id: 5, clip_id: 600, start_frame: 10,
        }).unwrap();
        assert_eq!(project.tracks[5].clips[0].duration_frames, 90);
        assert_eq!(project.tracks[5].clips[0].source_start_frame, 30);
        assert_eq!(project.tracks[5].clips[1].start_frame, 100);
        assert_eq!(project.tracks[5].clips[1].source_start_frame, 120);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].source_start_frame, 20);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].source_start_frame, 30);
    }

    #[test]
    fn animated_speed_split_and_head_trim_are_fractional_and_undoable() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[5].clips[0];
        clip.source = Some("voice.wav".into());
        clip.source_start_frame = 20;
        clip.speed_keyframes = vec![
            Keyframe { frame: 0, value: 100., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 100, value: 200., interpolation: InterpolationMode::Linear },
        ];
        let original = clip.clone();
        let expected_offset = 62.5;
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SplitClip {
            track_id: 5, clip_id: 600, frame: 50, right_id: 601,
        }).unwrap();
        let right = &project.tracks[5].clips[1];
        assert_eq!(right.source_start_frame, original.source_start_frame);
        assert!((right.speed_offset - expected_offset).abs() < 1e-5);
        assert!((crate::speed::position(right, 10., 200.) - 98.).abs() < 1e-5);
        assert_eq!(right.speed_reverse, Some(crate::speed::reverse(&original)));
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].speed_offset, original.speed_offset);
        assert_eq!(project.tracks[5].clips[0].speed_reverse, original.speed_reverse);
        history.redo(&mut project).unwrap();
        let before_trim = project.tracks[5].clips[0].clone();
        history.execute(&mut project, EditCommand::TrimClipStart {
            track_id: 5, clip_id: 600, start_frame: 10,
        }).unwrap();
        assert_eq!(project.tracks[5].clips[0].source_start_frame, before_trim.source_start_frame);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].start_frame, before_trim.start_frame);
        assert_eq!(project.tracks[5].clips[0].speed_offset, before_trim.speed_offset);
        assert_eq!(project.tracks[5].clips[0].speed_reverse, before_trim.speed_reverse);
    }

    #[test]
    fn layer_appearance_is_undoable_without_touching_other_characters_or_locked_poses() {
        let mut project = Project::sample();
        let mut poses: Vec<_> = ["a/open", "a/closed", "a/blink", "b/open", "a/locked", "a/keyed"]
            .into_iter().enumerate().map(|(i, path)| Clip { portrait: None, source: Some(path.to_owned()),
            ..clip(i as u64 + 1, path, i as u64, 1, ClipKind::Image) }).collect();
        poses[0].position_x = -220.;
        poses[0].position_y = 10.;
        poses[0].scale = 75.;
        poses[4].preview_locked = true;
        poses[5].scale_keyframes.push(Keyframe { frame: 0, value: 110., interpolation: InterpolationMode::Linear });
        project.tracks = vec![track(1, "poses", TrackKind::Video, poses)];
        let mut history = History::default();
        let command = project.appearance(1, false).unwrap();
        history.execute(&mut project, command).unwrap();
        for pose in &project.tracks[0].clips[1..3] {
            assert_eq!((pose.position_x, pose.position_y, pose.scale), (-220., 10., 75.));
        }
        assert!(project.tracks[0].clips[3..].iter().all(|pose| pose.scale == 100.));
        assert!(project.appearance(6, false).is_err());
        history.undo(&mut project).unwrap();
        assert!(project.tracks[0].clips[1..].iter().all(|pose| pose.scale == 100.));
    }

    #[test]
    fn dialogue_appearance_limits_portraits_to_one_line_and_captions_to_one_speaker() {
        let mut project = Project::sample();
        project.tracks.clear();
        for (i, speaker) in ["A", "B", "A", "A"].into_iter().enumerate() {
            let id = i as u64 * 10 + 1;
            let make = |n, kind| Clip { portrait: None, group_id: Some(id), ..clip(id + n, speaker, id, 8, kind) };
            let voice = Clip { portrait: None, voice: Some(VoiceLine { source: Default::default(), character: speaker.into(), text: speaker.into(), spoken_text: speaker.into(),
                custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(),
                tuning: None, speaker: 3, pronounce: None }),
            ..make(0, ClipKind::Audio) };
            let mut caption = make(1, ClipKind::Text);
            if i == 0 { caption.text_style = Some(TextStyle { font_size: 80, ..Default::default() }); }
            if i == 3 { caption.preview_locked = true; }
            let mut pose = make(2, ClipKind::Image);
            pose.duration_frames = 4;
            pose.source = Some("char/open.png".into());
            let mut blink = pose.clone();
            blink.id += 1;
            blink.start_frame += 4;
            if i == 0 { pose.position_x = 125.; }
            project.tracks.push(track(id, "audio", TrackKind::Audio, vec![voice]));
            project.tracks.push(track(id + 1, "text", TrackKind::Text, vec![caption]));
            project.tracks.push(track(id + 2, "face", TrackKind::Video, vec![pose, blink]));
        }
        let mut history = History::default();
        for source in [2, 3] {
            let change = project.appearance(source, true).unwrap();
            history.execute(&mut project, change).unwrap();
        }
        assert_eq!(project.tracks[7].clips[0].text_style.as_ref().unwrap().font_size, 80);
        assert!(project.tracks[4].clips[0].text_style.is_none());
        assert!(project.tracks[10].clips[0].text_style.is_none());
        assert_eq!(project.tracks[2].clips[1].position_x, 125.);
        assert_eq!(project.tracks[8].clips[1].position_x, 0.);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[2].clips[1].position_x, 0.);
        history.undo(&mut project).unwrap();
        assert!(project.tracks[7].clips[0].text_style.is_none());
        project.tracks[3].clips[0].group_id = Some(1);
        assert!(project.appearance(2, true).is_err());
    }

    #[test]
    fn grouped_layer_change_is_atomic_and_undoable() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].group_id = Some(7);
        project.tracks[5].clips[0].group_id = Some(7);
        let mut history = History::default();
        let top = project.tracks[0].id;
        let next = project.tracks[1].id;
        let positions = |p: &Project| [100, 600].map(|id|
            p.tracks.iter().position(|track| track.clips.iter().any(|clip| clip.id == id)).unwrap());
        assert!(history.execute(&mut project, EditCommand::MoveClipToTrack { clip_id: 600, track_id: top }).is_err());
        assert_eq!(positions(&project), [0, 5]);
        history.execute(&mut project, EditCommand::MoveClipToTrack { clip_id: 100, track_id: next }).unwrap();
        assert_eq!(positions(&project), [1, 6]);
        history.undo(&mut project).unwrap();
        assert_eq!(positions(&project), [0, 5]);
        history.redo(&mut project).unwrap();
        assert_eq!(positions(&project), [1, 6]);
    }

    #[test]
    fn grouped_motion_keeps_relative_timing_and_undoes_across_tracks() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].start_frame = 10;
        project.tracks[5].clips[0].start_frame = 2;
        project.tracks[5].clips[0].source_start_frame = 6;
        project.tracks[5].clips[0].rotation_keyframes = vec![Keyframe {
            frame: 5, value: 725.0, interpolation: InterpolationMode::Linear,
        }];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipGroups {
            groups: vec![(100, Some(1)), (600, Some(1))],
        }).unwrap();
        assert!(history.execute(&mut project, EditCommand::MoveClipGroup { clip_id: 100, start_frame: 0 }).is_err());
        assert_eq!(project.tracks[5].clips[0].start_frame, 2);
        history.execute(&mut project, EditCommand::MoveClipGroup { clip_id: 100, start_frame: 20 }).unwrap();
        assert_eq!(project.tracks[5].clips[0].start_frame, 12);
        assert_eq!(project.tracks[5].clips[0].source_start_frame, 6);
        assert_eq!(project.tracks[5].clips[0].rotation_keyframes[0].frame, 15);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].start_frame, 2);
        assert_eq!(project.tracks[5].clips[0].rotation_keyframes[0].frame, 5);
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips[0].start_frame, 12);
        assert_eq!(project.tracks[5].clips[0].rotation_keyframes[0].frame, 15);
    }
    #[test]
    fn moving_clips_supports_independent_offsets_across_groups_and_history() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].start_frame = 10;
        project.tracks[5].clips[0].start_frame = 20;
        project.tracks.push(track(99, "extra", TrackKind::Text, vec![clip(701, "extra", 30, 10, ClipKind::Text)]));
        project.tracks[0].clips[0].group_id = Some(1);
        project.tracks[5].clips[0].group_id = Some(2);
        project.tracks.last_mut().unwrap().clips[0].scale_keyframes = vec![Keyframe {
            frame: 35,
            value: 80.0,
            interpolation: InterpolationMode::Linear,
        }];
        project.tracks.last_mut().unwrap().clips[0].position_y_keyframes = vec![
            Keyframe { frame: 35, value: -10.0, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 45, value: 10.0, interpolation: InterpolationMode::Smoothstep },
        ];
        assert_eq!(project.value_at(701, TransformProperty::PositionY, 40), Some(0.0));
        let mut history = History::default();
        history.execute(&mut project, EditCommand::MoveClips {
            moves: vec![(100, 50), (600, 5), (701, 100)],
        }).unwrap();
        assert_eq!(project.tracks[0].clips[0].start_frame, 50);
        assert_eq!(project.tracks[5].clips[0].start_frame, 5);
        assert_eq!(project.tracks.last().unwrap().clips[0].start_frame, 100);
        assert_eq!(project.tracks.last().unwrap().clips[0].scale_keyframes[0].frame, 105);
        assert_eq!(project.tracks.last().unwrap().clips[0].position_y_keyframes[0].frame, 105);
        assert_eq!(project.value_at(701, TransformProperty::PositionY, 110), Some(0.0));
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].start_frame, 10);
        assert_eq!(project.tracks[5].clips[0].start_frame, 20);
        assert_eq!(project.tracks.last().unwrap().clips[0].scale_keyframes[0].frame, 35);
        assert_eq!(project.tracks.last().unwrap().clips[0].position_y_keyframes[0].frame, 35);
        assert_eq!(project.value_at(701, TransformProperty::PositionY, 40), Some(0.0));
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks.last().unwrap().clips[0].scale_keyframes[0].frame, 105);
        assert_eq!(project.tracks.last().unwrap().clips[0].position_y_keyframes[0].frame, 105);
        assert_eq!(project.value_at(701, TransformProperty::PositionY, 110), Some(0.0));
    }

    #[test]
    fn drag_clips_moves_adjacent_layers_and_keyframes_as_one_edit() {
        let mut project = Project::sample();
        let mut a = clip(1, "a", 10, 5, ClipKind::Text);
        a.position_x_keyframes.push(Keyframe { frame: 12, value: 4., interpolation: Default::default() });
        a.effects.push(ClipEffect::AnimatedOpacity { keys: [(10, 0.), (15, 100.)]
            .map(|(frame, value)| Keyframe { frame, value, interpolation: InterpolationMode::Linear }).into(), absolute: true });
        project.tracks = vec![
            track(11, "first", TrackKind::Mixed, vec![a]),
            track(12, "second", TrackKind::Mixed, vec![clip(2, "b", 30, 5, ClipKind::Text)]),
            Track::empty_layer(13),
        ];
        let drag = |layers| EditCommand::DragClips { moves: vec![(1, 15), (2, 35)], layers };
        let mut history = History::default();
        assert!(history.execute(&mut project, drag(-1)).is_err());
        assert!(history.execute(&mut project, drag(2)).is_err());
        assert_eq!(project.tracks[0].clips[0].start_frame, 10);
        history.execute(&mut project, drag(1)).unwrap();
        assert!(project.tracks[0].clips.is_empty());
        assert_eq!(project.tracks[1].clips[0].position_x_keyframes[0].frame, 17);
        let right = split_clip_right(&project.tracks[1].clips[0], 17, 3).unwrap();
        assert_eq!(sample_keys(right.effects[0].keys(), right.start_frame), 40.);
        assert_eq!(project.tracks[2].clips[0].id, 2);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 12);
        assert_eq!(project.tracks[0].clips[0].effects[0].keys()[0].frame, 10);
        assert_eq!(project.tracks[1].clips[0].start_frame, 30);
        assert!(project.tracks[2].clips.is_empty());
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[2].clips[0].start_frame, 35);
    }

    #[test]
    fn moving_clips_rejects_invalid_targets_atomically() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].start_frame = 10;
        project.tracks[5].clips[0].start_frame = 20;
        project.tracks[5].clips[0].scale_keyframes = vec![Keyframe {
            frame: u64::MAX,
            value: 80.0,
            interpolation: InterpolationMode::Linear,
        }];
        let before = project.clone();
        assert!(project.execute(EditCommand::MoveClips {
            moves: vec![(100, 50), (600, 21)],
        }).is_err());
        assert_eq!(project.tracks[0].clips[0].start_frame, before.tracks[0].clips[0].start_frame);
        assert_eq!(project.tracks[5].clips[0].start_frame, before.tracks[5].clips[0].start_frame);
        let frames = |clip: &Clip| clip.scale_keyframes.iter().map(|key| (key.frame, key.value, key.interpolation)).collect::<Vec<_>>();
        assert_eq!(frames(&project.tracks[5].clips[0]), frames(&before.tracks[5].clips[0]));
        assert!(project.execute(EditCommand::MoveClips {
            moves: vec![(100, 50), (100, 60)],
        }).is_err());
        assert!(project.execute(EditCommand::MoveClips {
            moves: vec![(100, 50), (999, 60)],
        }).is_err());
        assert_eq!(project.tracks[0].clips[0].start_frame, before.tracks[0].clips[0].start_frame);
    }
    #[test]
    fn ripple_delete_moves_survivors_and_restores_all_clip_data_through_history() {
        let mut project = Project::sample();
        let survivor = &mut project.tracks[0].clips[0];
        survivor.start_frame = 20;
        survivor.group_id = Some(7);
        survivor.position_x_keyframes = vec![Keyframe {
            frame: 25,
            value: 42.0,
            interpolation: InterpolationMode::Smoothstep,
        }];
        let removed = &mut project.tracks[5].clips[0];
        removed.group_id = Some(7);
        removed.source_start_frame = 12;
        removed.remark = "preserve this metadata".into();
        removed.hidden = true;
        removed.scale_keyframes = vec![Keyframe {
            frame: 8,
            value: 75.0,
            interpolation: InterpolationMode::Step,
        }];

        assert!(project.execute(EditCommand::RippleDelete {
            clips: vec![(5, 600)],
            moves: vec![(600, 1), (100, 250)],
        }).is_err());
        assert_eq!(project.tracks[0].clips[0].start_frame, 20);
        assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 25);
        assert_eq!(project.tracks[5].clips[0].id, 600);

        assert!(project.execute(EditCommand::RippleDelete {
            clips: vec![(5, 600)],
            moves: vec![(100, 250), (101, u64::MAX)],
        }).is_err());
        assert_eq!(project.tracks[0].clips[0].start_frame, 20);
        assert_eq!(project.tracks[0].clips[1].start_frame, 181);
        assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 25);
        assert_eq!(project.tracks[5].clips[0].id, 600);

        let original_removed = project.tracks[5].clips[0].clone();
        let mut history = History::default();
        history.execute(&mut project, EditCommand::RippleDelete {
            clips: vec![(5, 600)],
            moves: vec![(100, 250)],
        }).unwrap();
        assert!(project.tracks[5].clips.is_empty());
        assert_eq!(project.tracks[0].clips[0].id, 101);
        assert_eq!(project.tracks[0].clips[1].id, 100);
        assert_eq!(project.tracks[0].clips[1].start_frame, 250);
        assert_eq!(project.tracks[0].clips[1].group_id, Some(7));
        assert_eq!(project.tracks[0].clips[1].position_x_keyframes[0].frame, 255);

        assert!(history.undo(&mut project).unwrap());
        let restored = &project.tracks[5].clips[0];
        assert_eq!(restored.id, original_removed.id);
        assert_eq!(restored.start_frame, original_removed.start_frame);
        assert_eq!(restored.source_start_frame, 12);
        assert_eq!(restored.remark, "preserve this metadata");
        assert!(restored.hidden);
        assert_eq!(restored.group_id, Some(7));
        assert_eq!(restored.scale_keyframes[0].frame, 8);
        assert_eq!(restored.scale_keyframes[0].value, 75.0);
        assert_eq!(restored.scale_keyframes[0].interpolation, InterpolationMode::Step);
        assert_eq!(project.tracks[0].clips[0].id, 100);
        assert_eq!(project.tracks[0].clips[0].start_frame, 20);
        assert_eq!(project.tracks[0].clips[0].position_x_keyframes[0].frame, 25);

        assert!(history.redo(&mut project).unwrap());
        assert!(project.tracks[5].clips.is_empty());
        assert_eq!(project.tracks[0].clips[1].start_frame, 250);
        assert_eq!(project.tracks[0].clips[1].position_x_keyframes[0].frame, 255);
    }

    #[test]
    fn split_clips_grouped_parts_atomically_and_round_trip_history() {
        let mut project = Project::sample();
        project.tracks.truncate(6);
        project.tracks[0].clips[0].start_frame = 10;
        project.tracks[0].clips[0].duration_frames = 30;
        project.tracks[0].clips[0].group_id = Some(7);
        project.tracks[0].clips[1].start_frame = 25;
        project.tracks[0].clips[1].group_id = Some(7);
        project.tracks[5].clips[0].start_frame = 5;
        project.tracks[5].clips[0].duration_frames = 35;
        project.tracks[5].clips[0].kind = ClipKind::Audio;
        project.tracks[5].clips[0].source_start_frame = 12;
        project.tracks[5].clips[0].group_id = Some(7);
        project.tracks[5].clips[0].effects = vec![ClipEffect::Gain { db: 2.0 }];
        project.tracks[5].clips[0].scale_keyframes = vec![Keyframe {
            frame: 24,
            value: 90.0,
            interpolation: InterpolationMode::Smoothstep,
        }];
        let original_left = project.tracks[0].clips[0].clone();
        let original_audio = project.tracks[5].clips[0].clone();
        let selected = [100, 600].into_iter().collect();
        let (command, right_ids) = project.split_clips(20, Some(&selected)).unwrap().unwrap();
        assert_eq!(right_ids, vec![601, 602]);
        let mut invalid = command.clone();
        if let EditCommand::SplitClips { parts, .. } = &mut invalid {
            parts[1].2.duration_frames = 0;
        }
        let before_left = project.tracks[0].clips[0].duration_frames;
        let before_audio = project.tracks[5].clips[0].duration_frames;
        assert!(project.execute(invalid).is_err());
        assert_eq!(project.tracks[0].clips[0].duration_frames, before_left);
        assert_eq!(project.tracks[5].clips[0].duration_frames, before_audio);

        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        let right_audio = project.tracks[5].clips.iter().find(|clip| clip.id == 602).unwrap();
        assert_eq!(right_audio.source_start_frame, 27);
        assert_eq!(right_audio.effects, original_audio.effects);
        assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().scale_keyframes[0].frame, 24);
        assert_eq!(right_audio.scale_keyframes[0].frame, original_audio.scale_keyframes[0].frame);
        assert_eq!(right_audio.scale_keyframes[0].value, original_audio.scale_keyframes[0].value);
        assert_eq!(right_audio.scale_keyframes[0].interpolation, original_audio.scale_keyframes[0].interpolation);
        assert_eq!(right_audio.group_id, Some(8));
        assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 100).unwrap().group_id, Some(7));
        assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 101).unwrap().group_id, Some(8));
        assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().group_id, Some(7));
        assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 602).unwrap().start_frame, 20);

        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 100).unwrap().duration_frames, original_left.duration_frames);
        assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().source_start_frame, original_audio.source_start_frame);
        assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 600).unwrap().scale_keyframes, original_audio.scale_keyframes);
        assert_eq!(project.tracks[0].clips.iter().find(|clip| clip.id == 101).unwrap().group_id, Some(7));
        assert!(!project.tracks.iter().flat_map(|track| &track.clips).any(|clip| clip.id == 601 || clip.id == 602));
        history.redo(&mut project).unwrap();
        assert_eq!(project.tracks[5].clips.iter().find(|clip| clip.id == 602).unwrap().group_id, Some(8));
    }

    #[test]
    fn split_at_markers_uses_nearest_per_item_and_undoes_all_cuts_together() {
        let mut project = Project::sample();
        let mut item = clip(1, "test", 10, 30, ClipKind::Audio);
        item.source = Some("voice.wav".into());
        item.source_start_frame = 5;
        item.shared_keyframes = vec![15, 25];
        let mut second = item.clone();
        second.id = 2;
        second.shared_keyframes = vec![11, 23];
        project.tracks = vec![track(1, "A", TrackKind::Audio, vec![item]), track(2, "B", TrackKind::Audio, vec![second])];
        let mut history = History::default();
        let selected = BTreeSet::from([1, 2]);
        let (edit, _) = project.split_at_markers(&selected, Some(20)).unwrap().unwrap();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(project.tracks[0].clips[1].start_frame, 15);
        assert_eq!(project.tracks[1].clips[1].start_frame, 23);
        history.undo(&mut project).unwrap();
        let (edit, ids) = project.split_at_markers(&selected, None).unwrap().unwrap();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(ids.len(), 4);
        assert_eq!(project.tracks[0].clips.iter().map(|c| (c.start_frame, c.duration_frames, c.source_start_frame))
            .collect::<Vec<_>>(), [(10, 5, 5), (15, 10, 10), (25, 15, 20)]);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].shared_keyframes, [15, 25]);
        assert_eq!(project.tracks[1].clips.len(), 1);
    }

    #[test]
    fn global_easing_uses_whole_item_time_and_preserves_raw_knots_on_edit_split_and_undo() {
        let mut project = Project::sample();
        let mut item = clip(1, "motion", 10, 40, ClipKind::Text);
        let property = TransformProperty::PositionX;
        let keys = [(10, 0.), (12, 80.), (50, 0.)].map(|(frame, value)| Keyframe {
            frame, value, interpolation: InterpolationMode::Linear,
        });
        item.position_x_keyframes = keys.to_vec();
        project.tracks[0].clips = vec![item];
        let mode = InterpolationMode::GlobalEasing(10005);
        let edit = project.animation_edit(1, property, 12, mode, None).unwrap();
        let undo = project.execute(edit).unwrap();
        // At t=.5, Quad_In gives .25, halfway between knots zero and one.
        assert_eq!(project.value_at(1, property, 30), Some(45.));
        assert!(project.value_at(1, property, 12).unwrap() < 1.);
        let clip = &project.tracks[0].clips[0];
        let right = split_clip_right(clip, 24, 2).unwrap();
        assert_eq!(right.value_at(property, 30), 45.);
        let add = clip.toggle_transform_frame(20).unwrap();
        let remove = project.execute(add).unwrap();
        assert_eq!(project.clip_keyframes(1, property).unwrap()[2].interpolation, mode);
        project.execute(remove).unwrap();
        project.execute(undo).unwrap();
        assert_eq!(project.clip_keyframes(1, property).unwrap(), keys);
    }

    #[test]
    fn interpolation_bezier_keeps_timing_on_split_and_rejects_destructive_key_edits() {
        let mut project = Project::sample();
        let mut item = clip(1, "motion", 10, 30, ClipKind::Text);
        let mode = InterpolationMode::InterpolationBezier { x: 1., y: 1., controls: [0.2, 0.1, -0.2, -0.4] };
        let keys = vec![
            Keyframe { frame: 10, value: 10., interpolation: mode },
            Keyframe { frame: 12, value: 80., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 40, value: 20., interpolation: InterpolationMode::Linear },
        ];
        item.position_x_keyframes = keys.clone();
        assert!(item.toggle_transform_frame(12).is_none());
        let right = split_clip_right(&item, 20, 2).unwrap();
        assert_eq!(right.value_at(TransformProperty::PositionX, 32), sample_keys(&keys, 32));
        project.tracks[0].clips = vec![item];
        let property = TransformProperty::PositionX;
        assert!(project.set_keyframe_value(1, property, 12, None).is_err());
        assert!(project.set_keyframe_value(1, property, 30, Some(2.)).is_err());
        let edit = project.animation_edit(1, property, 10, InterpolationMode::Step, None).unwrap();
        assert!(project.execute(edit).is_err());
        assert_eq!(project.tracks[0].clips[0].position_x_keyframes, keys);
        assert_eq!(project.set_keyframe_value(1, property, 12, Some(70.)).unwrap(), Some(80.));
    }

    #[test]
    fn split_preserves_motion_with_off_range_anchors_and_partitions_markers() {
        let mut original = clip(1, "motion", 10, 30, ClipKind::Text);
        let keys = vec![
            Keyframe { frame: 10, value: 0., interpolation: InterpolationMode::Elastic(FadeMode::OutIn) },
            Keyframe { frame: 18, value: 80., interpolation: InterpolationMode::Smoothstep },
            Keyframe { frame: 20, value: 50., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 25, value: 20., interpolation: InterpolationMode::Bezier([0.2, 0.8, 0.8, 0.1]) },
            Keyframe { frame: 39, value: 100., interpolation: InterpolationMode::Linear },
        ];
        original.position_x_keyframes = keys.clone();
        original.shared_keyframes = vec![12, 17, 20, 39];
        original.effects.push(ClipEffect::AnimatedOpacity { keys: keys.iter()
            .map(|key| Keyframe { value: key.value.min(100.), ..*key }).collect(), absolute: false }
            .with_options(true, "animated".into()));
        let left = split_clip_left(&original, 20);
        let right = split_clip_right(&original, 20, 2).unwrap();

        assert_eq!(left.position_x_keyframes.last().unwrap().frame, 20);
        assert_eq!(right.position_x_keyframes.first().unwrap().frame, 18);
        assert_eq!(left.shared_keyframes, vec![12, 17]);
        assert_eq!(right.shared_keyframes, vec![39]);
        assert_eq!(left.effects[0].keys().last().unwrap().frame, 20);
        assert_eq!(right.effects[0].keys().first().unwrap().frame, 18);
        for frame in 10..40 {
            let expected = sample_keys(&keys, frame);
            let actual = if frame < 20 { sample_keys(&left.position_x_keyframes, frame) }
                else { sample_keys(&right.position_x_keyframes, frame) };
            let actual_effect = if frame < 20 {
                sample_keys(left.effects[0].keys(), frame)
            } else {
                sample_keys(right.effects[0].keys(), frame)
            };
            assert!((actual - expected).abs() < 0.001, "frame {frame}: {actual} != {expected}");
            assert!((actual_effect - expected).abs() < 0.001, "effect at {frame}: {actual_effect} != {expected}");
        }
    }

    #[test]
    fn split_clips_at_standalone_mouth_boundary_only_regroups_existing_frames() {
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1)];
        for (id, start, name, file) in [(1, 0, "Mouth closed", "closed.png"),
            (2, 5, "Mouth open", "open.png"), (3, 10, "Mouth closed", "closed.png")] {
            let mut pose = clip(id, name, start, 5, ClipKind::Image);
            pose.source = Some(file.into());
            pose.group_id = Some(7);
            project.tracks[0].clips.push(pose);
        }
        for frame in [0, 15] {
            assert!(project.split_clips(frame, None).unwrap().is_none());
        }
        assert!(project.split_clips(5, Some(&BTreeSet::new())).unwrap().is_none());
        let (edit, right) = project.split_clips(5, Some(&BTreeSet::from([1, 2, 3]))).unwrap().unwrap();
        assert_eq!(right, [2]);
        let groups = |p: &Project| p.tracks[0].clips.iter().map(|c| (c.id, c.group_id.unwrap())).collect::<Vec<_>>();
        let mut history = History::default();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(groups(&project), [(1, 7), (2, 8), (3, 8)]);
        assert!(project.split_clips(5, None).unwrap().is_none());
        history.undo(&mut project).unwrap();
        assert_eq!(groups(&project), [(1, 7), (2, 7), (3, 7)]);
        history.redo(&mut project).unwrap();
        assert_eq!(groups(&project), [(1, 7), (2, 8), (3, 8)]);
    }

    #[test]
    fn split_clips_skips_items_touching_the_playhead() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].start_frame = 0;
        project.tracks[0].clips[0].duration_frames = 20;
        project.tracks[0].clips[1].start_frame = 20;
        project.tracks[0].clips[1].duration_frames = 10;
        let selected = [100, 101].into_iter().collect();
        assert!(project.split_clips(20, Some(&selected)).unwrap().is_none());
    }

    #[test]
    fn transition_style_round_trip_validation_and_undo_preserve_both_stacks() {
        let mut project = Project::sample();
        let mut item = clip(99, "fade", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_before_effects.push(ClipEffect::Invert);
        item.transition_after_effects.push(ClipEffect::Grayscale);
        let legacy = serde_json::to_value(&item).unwrap();
        assert!(legacy.get("transition_style").is_none());
        project.tracks[0].clips = vec![serde_json::from_value(legacy).unwrap()];
        let mut history = History::default();
        let change = |style| EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Expo(FadeMode::InOut), style,
        };
        for style in [
            TransitionStyle::ColorFade { color_argb: 0x80123456, hold: 100. },
            TransitionStyle::Push { angle: -100000. },
            TransitionStyle::Slide { angle: 75.5, target: TransitionSide::After },
            TransitionStyle::DoubleOpenDoor { angle: 100000., target: TransitionSide::After },
            TransitionStyle::DoubleSlideDoor { angle: -42.5, target: TransitionSide::Before },
            TransitionStyle::Slice { angle: 0., slices: 6., shift: 0., target: TransitionSide::Before,
                start: SliceStart::Left, direction: SliceDirection::Alternating },
            TransitionStyle::Flip { direction: TurnDirection::Down, fov: 56.738094, fit: 100., shadow: 50. },
            TransitionStyle::CubeRotation { direction: TurnDirection::Right, fov: 30., fit: 100., shadow: 50. },
            TransitionStyle::Swap { orbit: SwapOrbit::FullCircle, direction: TurnDirection::Right, radius: 100., fov: 56.738094 },
            TransitionStyle::RandomLine { vertical: false, lines: 4000., randomness: 100. },
            TransitionStyle::RuleImage { angle: 0., tolerance: 3., keep_aspect: true, fixed_scale: false, reversed: false },
            TransitionStyle::Switch,
            TransitionStyle::Overlay { target: TransitionSide::Before },
            TransitionStyle::GetUp { base: TurnDirection::Up, target: TransitionSide::After },
        ] {
            history.execute(&mut project, change(style)).unwrap();
            let item = &project.tracks[0].clips[0];
            let restored: Clip = serde_json::from_value(serde_json::to_value(item).unwrap()).unwrap();
            validate_clip(&restored).unwrap();
            assert_eq!(restored.transition_style, style);
            assert_eq!(restored.transition, Some(InterpolationMode::Expo(FadeMode::InOut)));
            assert_eq!(restored.transition_before_effects, [ClipEffect::Invert]);
            assert_eq!(restored.transition_after_effects, [ClipEffect::Grayscale]);
            history.undo(&mut project).unwrap();
            let item = &project.tracks[0].clips[0];
            assert_eq!(item.transition_style, TransitionStyle::Fade);
            assert_eq!(item.transition, Some(InterpolationMode::Linear));
        }
        for style in [
            TransitionStyle::ColorFade { color_argb: 0, hold: 100.01 },
            TransitionStyle::Push { angle: f32::NAN },
            TransitionStyle::Slide { angle: -100001., target: TransitionSide::Before },
            TransitionStyle::DoubleOpenDoor { angle: f32::INFINITY, target: TransitionSide::After },
            TransitionStyle::DoubleSlideDoor { angle: 100001., target: TransitionSide::Before },
            TransitionStyle::Slice { angle: 0., slices: 0., shift: 0., target: TransitionSide::Before,
                start: SliceStart::Left, direction: SliceDirection::Alternating },
            TransitionStyle::Slice { angle: 0., slices: 100.1, shift: 0., target: TransitionSide::Before,
                start: SliceStart::Left, direction: SliceDirection::Alternating },
            TransitionStyle::Slice { angle: 0., slices: 6., shift: -0.1, target: TransitionSide::Before,
                start: SliceStart::Left, direction: SliceDirection::Alternating },
            TransitionStyle::Flip { direction: TurnDirection::Left, fov: 179.91, fit: 100., shadow: 50. },
            TransitionStyle::CubeRotation { direction: TurnDirection::Right, fov: 30., fit: -0.1, shadow: 50. },
            TransitionStyle::Swap { orbit: SwapOrbit::HalfCircle, direction: TurnDirection::Down, radius: 100_000.1, fov: 56.738094 },
            TransitionStyle::Swap { orbit: SwapOrbit::FullCircle, direction: TurnDirection::Up, radius: 100., fov: 179.91 },
            TransitionStyle::RandomLine { vertical: true, lines: 0., randomness: 50. },
            TransitionStyle::RuleImage { angle: 0., tolerance: 450.1, keep_aspect: true, fixed_scale: false, reversed: false },
        ] {
            assert!(project.execute(change(style)).is_err());
        }
        let mut plain = clip(100, "image", 0, 30, ClipKind::Image);
        plain.transition_style = TransitionStyle::Push { angle: 0. };
        assert!(validate_clip(&plain).is_err());
    }

    #[test]
    fn transition_angle_markers_move_and_survive_fade_undo() {
        let mut project = Project::sample();
        let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::Push { angle: 12. };
        project.tracks[0].clips = vec![item];
        let mut history = History::default();
        let keys = [40, 70].map(|frame| Keyframe {
            frame, value: frame as f32, interpolation: InterpolationMode::Linear,
        });
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: 99, property: TransformProperty::TransitionAngle, keys: keys.into(), base: None,
        }).unwrap();
        assert_eq!(project.tracks[0].clips[0].value_at(TransformProperty::TransitionAngle, 40), 40.);
        assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [40, 70]);

        history.execute(&mut project, EditCommand::MoveMarker { clip_id: 99, from: 40, to: 50 }).unwrap();
        assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [50, 70]);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [40, 70]);

        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
        }).unwrap();
        assert!(project.tracks[0].clips[0].transition_angle_keyframes.is_empty());
        assert!(project.tracks[0].clips[0].animation_frames().next().is_none());
        history.undo(&mut project).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_style, TransitionStyle::Push { angle: 12. });
        assert_eq!(item.animation_frames().collect::<Vec<_>>(), [40, 70]);
    }
    #[test]
    fn flip_and_cube_transition_channels_round_trip_retime_split_and_style_undo() {
        let mut project = Project::sample();
        let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::SineInOut);
        item.transition_style = TransitionStyle::Flip {
            direction: TurnDirection::Right, fov: 56.738094, fit: 100., shadow: 50.,
        };
        let keys = [40, 70].map(|frame| Keyframe {
            frame, value: frame as f32, interpolation: InterpolationMode::Linear,
        });
        item.transition_fov_keyframes = keys.map(|k| Keyframe { value: 70., ..k }).into();
        item.transition_fit_keyframes = keys.map(|k| Keyframe { value: 80., ..k }).into();
        item.transition_shadow_keyframes = keys.map(|k| Keyframe { value: 30., ..k }).into();
        project.tracks[0].clips = vec![serde_json::from_slice(&serde_json::to_vec(&item).unwrap()).unwrap()];
        let mut history = History::default();
        let cube = TransitionStyle::CubeRotation {
            direction: TurnDirection::Up, fov: 30., fit: 100., shadow: 50.,
        };
        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::SineInOut, style: cube,
        }).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_fov_keyframes, item.transition_fov_keyframes);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_style, item.transition_style);

        let edit = project.timeline_video_edit([640, 360], [60, 1], 0xff00_0000, 48_000).unwrap().unwrap();
        project.execute(edit).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.transition_fov_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [80, 140]);
        let right = split_clip_right(clip, 100, 1000).unwrap();
        assert_eq!(right.transition_fit_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [80, 140]);
        validate_clip(&right).unwrap();
        assert_eq!(right.transition_shadow_keyframes, clip.transition_shadow_keyframes);
    }

    #[test]
    fn rule_image_transition_file_is_cleared_and_restored_by_style_undo() {
        let mut project = Project::sample();
        let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::RuleImage {
            angle: 0., tolerance: 3., keep_aspect: true, fixed_scale: false, reversed: false,
        };
        item.transition_rule_file = Some("rule.png".into());
        project.tracks[0].clips = vec![serde_json::from_slice(&serde_json::to_vec(&item).unwrap()).unwrap()];
        let mut history = History::default();

        let changed_flags = TransitionStyle::RuleImage {
            angle: 0., tolerance: 3., keep_aspect: false, fixed_scale: true, reversed: true,
        };
        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Linear, style: changed_flags,
        }).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_rule_file.as_deref(), Some("rule.png"));
        history.undo(&mut project).unwrap();

        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
        }).unwrap();
        assert!(project.tracks[0].clips[0].transition_rule_file.is_none());

        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_style, item.transition_style);
        assert_eq!(project.tracks[0].clips[0].transition_rule_file, item.transition_rule_file);
        history.redo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].transition_rule_file.is_none());
    }

    #[test]
    fn swap_transition_radius_keys_retime_markers_and_style_undo() {
        let mut project = Project::sample();
        let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::CubeRotation {
            direction: TurnDirection::Right, fov: 56.738094, fit: 100., shadow: 50.,
        };
        let keys = |value| [40, 70].map(|frame| Keyframe {
            frame, value, interpolation: InterpolationMode::Linear,
        }).into();
        item.transition_fov_keyframes = keys(70.);
        item.transition_fit_keyframes = keys(80.);
        item.transition_shadow_keyframes = keys(30.);
        project.tracks[0].clips = vec![item];
        let mut history = History::default();

        let swap = TransitionStyle::Swap {
            orbit: SwapOrbit::HalfCircle, direction: TurnDirection::Left, radius: 100., fov: 56.738094,
        };
        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Linear, style: swap,
        }).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_fov_keyframes, keys(70.));
        assert!(item.transition_fit_keyframes.is_empty());
        assert!(item.transition_shadow_keyframes.is_empty());
        assert!(item.supports_property(TransformProperty::TransitionRadius));
        assert!(!item.supports_property(TransformProperty::TransitionFit));

        let radius_keys = [40, 70].map(|frame| Keyframe {
            frame, value: 500. + frame as f32, interpolation: InterpolationMode::Linear,
        });
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: 99, property: TransformProperty::TransitionRadius, keys: radius_keys.into(), base: None,
        }).unwrap();
        history.execute(&mut project, EditCommand::MoveMarker { clip_id: 99, from: 40, to: 50 }).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_radius_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [50, 70]);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_radius_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);

        let edit = project.timeline_video_edit([640, 360], [60, 1], 0xff00_0000, 48_000).unwrap().unwrap();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_radius_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [80, 140]);
        for value in [-0.1, 100_000.1, f32::NAN, f32::INFINITY] {
            assert!(project.execute(EditCommand::SetPropertyAnimation {
                clip_id: 99, property: TransformProperty::TransitionRadius,
                keys: vec![Keyframe { frame: 80, value, interpolation: InterpolationMode::Linear }],
                base: None,
            }).is_err());
        }

        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
        }).unwrap();
        assert!(project.tracks[0].clips[0].transition_radius_keyframes.is_empty());
        history.undo(&mut project).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_radius_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [80, 140]);
        assert!(item.transition_fit_keyframes.is_empty());
        assert!(item.transition_shadow_keyframes.is_empty());
        assert_eq!(item.transition_fov_keyframes.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), [(80, 70.), (140, 70.)]);
        validate_clip(item).unwrap();

        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_fov_keyframes, keys(70.));
        history.undo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].transition_radius_keyframes.is_empty());
        history.undo(&mut project).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_style, TransitionStyle::CubeRotation {
            direction: TurnDirection::Right, fov: 56.738094, fit: 100., shadow: 50.,
        });
        assert!(item.transition_radius_keyframes.is_empty());
        assert_eq!(item.transition_fov_keyframes, keys(70.));
        assert_eq!(item.transition_fit_keyframes, keys(80.));
        assert_eq!(item.transition_shadow_keyframes, keys(30.));
        validate_clip(item).unwrap();
    }

    #[test]
    fn transition_marker_move_undo_restores_all_shared_transition_channels() {
        let mut project = Project::sample();
        let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::Flip {
            direction: TurnDirection::Left, fov: 56.738094, fit: 100., shadow: 50.,
        };
        let keys = |value| [40, 70].map(|frame| Keyframe {
            frame, value, interpolation: InterpolationMode::Linear,
        }).into();
        item.transition_fov_keyframes = keys(30.);
        item.transition_fit_keyframes = keys(60.);
        item.transition_shadow_keyframes = keys(90.);
        project.tracks[0].clips = vec![item];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::MoveMarker { clip_id: 99, from: 40, to: 50 }).unwrap();
        assert_eq!(project.tracks[0].clips[0].animation_frames().collect::<Vec<_>>(), [50, 70, 50, 70, 50, 70]);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[0].clips[0].transition_fov_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);
        assert_eq!(project.tracks[0].clips[0].transition_fit_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);
        assert_eq!(project.tracks[0].clips[0].transition_shadow_keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), [40, 70]);
    }

    #[test]
    fn shrink_rotate_fade_markers_are_restored_when_undoing_style_switch() {
        let mut project = Project::sample();
        let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::ShrinkRotate {
            angle: 360., fade_start: 50., target: TransitionSide::Before,
        };
        item.transition_fade_start_keyframes = vec![Keyframe {
            frame: 45, value: 25., interpolation: InterpolationMode::Linear,
        }];
        validate_clip(&item).unwrap();
        project.tracks[0].clips = vec![item];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
        }).unwrap();
        assert!(project.tracks[0].clips[0].transition_fade_start_keyframes.is_empty());
        history.undo(&mut project).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_style, TransitionStyle::ShrinkRotate {
            angle: 360., fade_start: 50., target: TransitionSide::Before,
        });
        assert_eq!(item.transition_fade_start_keyframes, [Keyframe {
            frame: 45, value: 25., interpolation: InterpolationMode::Linear,
        }]);
        assert_eq!(item.animation_frames().collect::<Vec<_>>(), [45]);
        validate_clip(item).unwrap();
    }

    #[test]
    fn slice_transition_channels_restore_on_style_undo() {
        let mut project = Project::sample();
        let mut item = clip(99, "transition", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::Slice {
            angle: 0., slices: 6., shift: 0., target: TransitionSide::Before,
            start: SliceStart::Center, direction: SliceDirection::Down,
        };
        project.tracks[0].clips = vec![item];
        let keys = |value| vec![Keyframe { frame: 45, value, interpolation: InterpolationMode::Linear }];
        let mut history = History::default();
        for (property, value) in [(TransformProperty::TransitionSlices, 12.), (TransformProperty::TransitionShift, 500.)] {
            history.execute(&mut project, EditCommand::SetPropertyAnimation {
                clip_id: 99, property, keys: keys(value), base: None,
            }).unwrap();
        }
        history.execute(&mut project, EditCommand::SetClipTransition {
            clip_id: 99, transition: InterpolationMode::Linear, style: TransitionStyle::Fade,
        }).unwrap();
        let item = &project.tracks[0].clips[0];
        assert!(item.transition_slices_keyframes.is_empty());
        assert!(item.transition_shift_keyframes.is_empty());
        history.undo(&mut project).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_slices_keyframes, keys(12.));
        assert_eq!(item.transition_shift_keyframes, keys(500.));
        assert_eq!(item.value_at(TransformProperty::TransitionSlices, 45), 12.);
        assert_eq!(item.value_at(TransformProperty::TransitionShift, 45), 500.);
        validate_clip(item).unwrap();
    }

    #[test]
    fn transition_side_keys_survive_native_round_trip_retime_and_split() {
        let mut project = Project::sample();
        let mut item = clip(99, "fade", 30, 60, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::Slice {
            angle: 30., slices: 6., shift: 0., target: TransitionSide::Before,
            start: SliceStart::Outside, direction: SliceDirection::Up,
        };
        let keys = [30, 45, 60, 75, 90].map(|frame| Keyframe {
            frame, value: frame as f32, interpolation: InterpolationMode::Linear,
        });
        item.transition_slices_keyframes = keys.map(|key| Keyframe { value: 6., ..key }).into();
        item.transition_shift_keyframes = keys.map(|key| Keyframe { value: 500., ..key }).into();
        item.transition_before_effects = vec![ClipEffect::AnimatedOpacity { keys: keys.into(), absolute: false }];
        item.transition_after_effects = vec![ClipEffect::AnimatedGaussianBlur { keys: keys.into(), hard_border: true }
            .with_options(false, "mask".into())];
        project.tracks[0].clips = vec![serde_json::from_slice(&serde_json::to_vec(&item).unwrap()).unwrap()];
        let edit = project.timeline_video_edit([640, 360], [60, 1], 0xff00_0000, 48_000).unwrap().unwrap();
        project.execute(edit).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_slices_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [60, 90, 120, 150, 180]);
        assert_eq!(item.transition_shift_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [60, 90, 120, 150, 180]);
        let right = split_clip_right(item, 130, 1000).unwrap();
        assert_eq!(right.transition_slices_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [120, 150, 180]);
        assert_eq!(right.transition_shift_keyframes.iter().map(|key| key.frame).collect::<Vec<_>>(), [120, 150, 180]);
        assert_eq!(right.transition_after_effects[0].remark(), "mask");
        assert!(!right.transition_after_effects[0].enabled());
        for stack in [&right.transition_before_effects, &right.transition_after_effects] {
            assert_eq!(stack[0].keys().iter().map(|k| k.frame).collect::<Vec<_>>(), [120, 150, 180]);
        }
    }

    #[test]
    fn transition_effects_follow_shared_markers_moves_and_undo() {
        let mut project = Project::sample();
        let mut item = clip(99, "fade", 10, 20, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        project.tracks[0].clips = vec![item];
        let mut history = History::default();
        for (side, end) in [(TransitionSide::Before, 80.), (TransitionSide::After, 40.)] {
            let keys = [(10, 0.), (30, end)].map(|(frame, value)| Keyframe {
                frame, value, interpolation: InterpolationMode::Linear,
            }).into();
            let effects = vec![ClipEffect::AnimatedOpacity { keys, absolute: false }];
            history.execute(&mut project, EditCommand::SetTransitionEffects { clip_id: 99, side, effects }).unwrap();
        }
        let marker = project.tracks[0].clips[0].toggle_transform_frame(20).unwrap();
        history.execute(&mut project, marker).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.transition_before_effects[0].keys()[1].value, 40.);
        assert_eq!(item.transition_after_effects[0].keys()[1].value, 20.);
        assert!(item.scale_keyframes.is_empty());
        validate_clip(item).unwrap();
        history.undo(&mut project).unwrap();
        let item = &mut project.tracks[0].clips[0];
        item.move_to(50);
        assert_eq!(item.animation_frames().collect::<Vec<_>>(), [50, 70, 50, 70]);
        history.undo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].transition_after_effects.is_empty());
        let invalid = EditCommand::SetTransitionEffects {
            clip_id: 99, side: TransitionSide::Before, effects: vec![ClipEffect::Gain { db: 1. }],
        };
        assert!(history.execute(&mut project, invalid).is_err());
        let item = &mut project.tracks[0].clips[0];
        assert_eq!(item.transition_before_effects[0].keys()[1].value, 80.);
        item.transition = None;
        assert!(validate_clip(item).is_err());
    }

    #[test]
    fn blur_keys_keep_their_range_and_border_when_editing_shared_frames() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let start = clip.start_frame;
        clip.effects = vec![ClipEffect::AnimatedGaussianBlur {
            keys: vec![
                Keyframe { frame: start, value: 100., interpolation: InterpolationMode::Linear },
                Keyframe { frame: start + 10, value: 250., interpolation: InterpolationMode::Linear },
            ], hard_border: true,
        }.with_options(false, "note".into())];
        let edit = clip.toggle_transform_frame(start + 5).unwrap();
        let mut history = History::default();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(project.tracks[0].clips[0].effects[0].keys()[1].value, 175.);
        history.undo(&mut project).unwrap();
        let effect = &mut project.tracks[0].clips[0].effects[0];
        effect.remove_channel_key(0, 0);
        assert_eq!(effect, &ClipEffect::GaussianBlur { blur: 250., hard_border: true }.with_options(false, "note".into()));
    }

    #[test]
    fn undo_restores_automatic_fill_not_a_fixed_width() {
        let mut project = Project::sample();
        let item = &mut project.tracks[0].clips[0];
        item.shape = Some(Shape::default());
        let id = item.id;
        let property = TransformProperty::StrokeThickness;
        for edit in [
            EditCommand::SetTransform { clip_id: Some(id), property, value: 5. },
            EditCommand::SetTransformGroup { property, frame: 0, edits: vec![(id, PositionValue::Static(5.))] },
            EditCommand::SetPropertyAnimation { clip_id: id, property, keys: vec![], base: Some(5.) },
        ] {
            let mut history = History::default();
            history.execute(&mut project, edit).unwrap();
            for _ in 0..2 {
                assert_eq!(project.tracks[0].clips[0].shape.unwrap().stroke_thickness, Some(5.));
                history.undo(&mut project).unwrap();
                assert_eq!(project.tracks[0].clips[0].shape.unwrap().stroke_thickness, None);
                history.redo(&mut project).unwrap();
            }
            history.undo(&mut project).unwrap();
        }
    }

    #[test]
    fn audio_markers_sample_only_animated_sound_and_keep_writes_atomic() {
        let mut project = Project::sample();
        project.tracks[5].clips = vec![clip(600, "music", 10, 20, ClipKind::Audio)];
        let mut history = History::default();
        let edit = project.animation_edit(600, TransformProperty::Pan, 10, InterpolationMode::Linear, Some(-100.)).unwrap();
        history.execute(&mut project, edit).unwrap();
        let item = &mut project.tracks[5].clips[0];
        item.move_to(20);
        let marker = item.toggle_transform_frame(30).unwrap();
        history.execute(&mut project, marker).unwrap();
        assert_eq!(project.keyframe_value(600, TransformProperty::Pan, 30), Some(-50.));
        assert!(project.tracks[5].clips[0].volume_keyframes.is_empty());
        assert!(project.tracks[5].clips[0].scale_keyframes.is_empty());
        assert!(project.set_keyframe_value(600, TransformProperty::Pan, 30, Some(-101.)).is_err());
        assert!(project.set_keyframe_value(300, TransformProperty::Volume, 30, Some(50.)).is_err());
        history.undo(&mut project).unwrap();
        assert_eq!(project.keyframe_value(600, TransformProperty::Pan, 30), None);
        assert_eq!(project.value_at(600, TransformProperty::Pan, 40), Some(-100.));
    }

    #[test]
    fn stroke_keys_follow_moves_and_marker_undo() {
        let mut project = Project::sample();
        let mut item = clip(99, "shape", 2, 10, ClipKind::Image);
        let prop = TransformProperty::StrokeThickness;
        assert!(item.check_property(prop).is_err());
        item.shape = Some(Shape { stroke_thickness: Some(0.), ..Default::default() });
        project.tracks[0].clips = vec![item];
        let mut history = History::default();
        let edit = project.animation_edit(99, prop, 2, InterpolationMode::Linear, Some(20.)).unwrap();
        history.execute(&mut project, edit).unwrap();
        let item = &mut project.tracks[0].clips[0];
        item.move_to(7);
        assert_eq!(item.value_at(prop, 12), 10.);
        let marker = item.toggle_transform_frame(12).unwrap();
        history.execute(&mut project, marker).unwrap();
        assert_eq!(project.keyframe_value(99, prop, 12), Some(10.));
        history.undo(&mut project).unwrap();
        assert_eq!(project.keyframe_value(99, prop, 12), None);
        assert_eq!(project.value_at(99, prop, 17), Some(20.));
    }

    #[test]
    fn timeline_marker_moves_all_channels_without_crossing_neighbors() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[1].clips[0];
        clip.start_frame = 10;
        clip.duration_frames = 90;
        clip.shared_keyframes = vec![30, 60];
        let key = Keyframe { frame: 30, value: 4., interpolation: InterpolationMode::Linear };
        clip.position_x_keyframes = vec![key.clone()];
        let mut blur = ClipEffect::Blur { sigma: 4. };
        blur.set_channel(0, vec![Keyframe { frame: 20, ..key.clone() }, key]);
        clip.effects = vec![blur];
        let clip_id = clip.id;
        let mut history = History::default();
        let before = serde_json::to_value(&project).unwrap();
        for to in [10, 19, 20, 60, 65, 100] {
            assert!(history.execute(&mut project, EditCommand::MoveMarker { clip_id, from: 30, to }).is_err());
        }
        history.execute(&mut project, EditCommand::MoveMarker { clip_id, from: 30, to: 59 }).unwrap();
        let clip = &project.tracks[1].clips[0];
        assert_eq!(clip.shared_keyframes, [59, 60]);
        assert_eq!(clip.position_x_keyframes[0].frame, 59);
        assert_eq!(clip.effects[0].channel(0)[1].frame, 59);
        history.undo(&mut project).unwrap();
        assert_eq!(serde_json::to_value(&project).unwrap(), before);
    }

    #[test]
    fn timeline_transform_frame_samples_values_and_restores_interpolation_in_one_undo() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        clip.start_frame = 0;
        clip.duration_frames = 24;
        clip.position_x_keyframes = vec![
            Keyframe { frame: 0, value: 10.0, interpolation: InterpolationMode::Step },
            Keyframe { frame: 20, value: 60.0, interpolation: InterpolationMode::Linear },
        ];
        clip.effects.push(ClipEffect::AnimatedOpacity { keys: clip.position_x_keyframes.clone(), absolute: false }
            .with_options(false, "disabled".into()));
        assert!(clip.toggle_transform_frame(0).is_none());
        assert!(clip.toggle_transform_frame(24).is_none());
        let id = clip.id;
        let add = clip.toggle_transform_frame(8).unwrap();
        let mut history = History::default();
        history.execute(&mut project, add).unwrap();
        assert_eq!(project.keyframe_value(id, TransformProperty::PositionX, 8), Some(10.0));
        assert_eq!(project.value_at(id, TransformProperty::PositionX, 19), Some(10.0));
        assert_eq!(project.tracks[0].clips[0].shared_keyframes, [8]);
        assert_eq!(project.tracks[0].clips[0].effects[0].keys()[1].value, 10.);
        for property in [TransformProperty::Scale, TransformProperty::Rotation, TransformProperty::Opacity,
            TransformProperty::PositionY, TransformProperty::PositionZ] {
            assert_eq!(project.keyframe_value(id, property, 8), project.value_at(id, property, 8));
        }
        assert_eq!(project.keyframe_value(id, TransformProperty::TransitionAngle, 8), None);
        let remove = project.tracks[0].clips[0].toggle_transform_frame(8).unwrap();
        history.execute(&mut project, remove).unwrap();
        assert!(!project.tracks[0].clips[0].animation_frames().any(|frame| frame == 8));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.keyframe_segment(id, TransformProperty::PositionX, 8), Some(InterpolationMode::Step));
        assert!(history.undo(&mut project).unwrap());
        assert!(!project.tracks[0].clips[0].animation_frames().any(|frame| frame == 8));
    }

    #[test]
    fn track_settings_default_legacy_validation_and_atomic_history() {
        let mut legacy = serde_json::to_value(Project::sample()).unwrap();
        legacy["tracks"][0].as_object_mut().unwrap().remove("color_argb");
        legacy["tracks"][0].as_object_mut().unwrap().remove("volume");
        let mut project: Project = serde_json::from_value(legacy).unwrap();
        assert_eq!(project.tracks[0].color_argb, DEFAULT_TRACK_COLOR);
        assert_eq!(project.tracks[0].volume, 100.0);
        assert_eq!(project.tracks[0].audio, TrackAudio::default());
        let encoded = serde_json::to_value(&project).unwrap();
        assert!(!encoded["tracks"][0].as_object().unwrap().contains_key("color_argb"));
        assert!(!encoded["tracks"][0].as_object().unwrap().contains_key("volume"));
        assert!(!encoded["tracks"][0].as_object().unwrap().contains_key("audio"));

        let mut scene = Project::sample();
        scene.tracks[0].volume = 10_000.0;
        project.additional_scenes.push(scene);
        assert!(project.validate().is_ok());
        project.additional_scenes[0].tracks[0].volume = f64::NAN;
        assert!(project.validate().is_err());
        project.additional_scenes.clear();

        let original = (project.tracks[0].name.clone(), project.tracks[0].color_argb, project.tracks[0].volume);
        let track_id = project.tracks[0].id;
        let mut history = History::default();
        for volume in [-0.1, 10_000.1, f64::INFINITY, f64::NAN] {
            assert!(history.execute(&mut project, EditCommand::SetTrackSettings {
                track_id,
                name: "invalid".into(),
                color_argb: 42,
                volume,
            }).is_err());
            assert_eq!((project.tracks[0].name.clone(), project.tracks[0].color_argb, project.tracks[0].volume), original);
            assert!(!history.can_undo());
        }
        history.execute(&mut project, EditCommand::SetTrackSettings {
            track_id,
            name: "renamed".into(),
            color_argb: 0xff12_3456,
            volume: 0.0,
        }).unwrap();
        assert_eq!(project.tracks[0].volume, 0.0);
        assert!(history.undo(&mut project).unwrap());
        let audio = TrackAudio { bass_db: 8., compressor_ratio: 4., duck_from: Some(2), ..Default::default() };
        history.execute(&mut project, EditCommand::SetTrackMixer { track_id, volume: 25., audio }).unwrap();
        assert_eq!(project.tracks[0].audio, audio);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].audio, TrackAudio::default());
        assert!(history.redo(&mut project).unwrap());
        assert_eq!((project.tracks[0].volume, project.tracks[0].audio), (25., audio));
        assert_eq!(project.tracks[0].name, original.0);
    }

    #[test]
    fn bulk_track_layer_commands_are_atomic_and_undo_as_one() {
        let mut project = Project::sample();
        project.tracks[0].visible = false;
        project.tracks[0].muted = true;
        project.tracks[0].name = "custom".into();
        project.tracks[0].color_argb = 0xff12_3456;
        project.tracks[0].volume = 42.0;
        project.tracks[1].visible = true;
        let original_flags: Vec<_> = project.tracks.iter().map(|track| (track.id, track.visible, track.muted)).collect();
        let flags = project.tracks.iter().map(|track| (track.id, true, track.muted)).collect();
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetTrackFlagsMany(flags)).unwrap();
        assert!(project.tracks.iter().all(|track| track.visible));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks.iter().map(|track| (track.id, track.visible, track.muted)).collect::<Vec<_>>(), original_flags);

        let only = project.tracks.iter().map(|track| (track.id, track.id == 1, track.muted)).collect();
        history.execute(&mut project, EditCommand::SetTrackFlagsMany(only)).unwrap();
        assert!(project.tracks.iter().all(|track| track.visible == (track.id == 1)));
        assert!(project.tracks[0].muted);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks.iter().map(|track| (track.id, track.visible, track.muted)).collect::<Vec<_>>(), original_flags);

        let states = project.tracks.iter().map(|track| (
            track.id, String::new(), DEFAULT_TRACK_COLOR, 100.0, true, false,
        )).collect();
        history.execute(&mut project, EditCommand::SetTrackStateMany(states)).unwrap();
        assert!(project.tracks.iter().all(|track| track.name.is_empty()
            && track.color_argb == DEFAULT_TRACK_COLOR && track.volume == 100.0
            && track.visible && !track.muted));
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].name, "custom");
        assert_eq!(project.tracks[0].color_argb, 0xff12_3456);
        assert_eq!(project.tracks[0].volume, 42.0);
        assert!(!project.tracks[0].visible);
        assert!(project.tracks[0].muted);
        assert!(project.tracks[1].visible);

        let before = project.tracks[0].name.clone();
        let id = project.tracks[0].id;
        assert!(history.execute(&mut project, EditCommand::SetTrackStateMany(vec![
            (id, "changed".into(), DEFAULT_TRACK_COLOR, 100.0, true, false),
            (u64::MAX, "invalid".into(), DEFAULT_TRACK_COLOR, 100.0, true, false),
        ])).is_err());
        assert_eq!(project.tracks[0].name, before);
        assert!(!history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].name, "custom");
    }

    #[test]
    fn shape_dimensions_animate_and_cannot_become_special_shapes() {
        let mut project = Project::sample();
        let shape_clip = &mut project.tracks[0].clips[0];
        let id = shape_clip.id;
        shape_clip.shape = Some(Shape { width: 100., height: 80., ..Shape::default() });
        assert!(shape_clip.supports_dimensions());
        assert_eq!(shape_clip.geometry(), shape_clip.shape.as_ref());
        let keys = |a, b| vec![
            Keyframe { frame: 0, value: a, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 10, value: b, interpolation: InterpolationMode::Linear },
        ];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: id,
            property: TransformProperty::ShapeWidth,
            keys: keys(100., 300.),
            base: None,
        }).unwrap();
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: id,
            property: TransformProperty::ShapeHeight,
            keys: keys(80., 180.),
            base: None,
        }).unwrap();
        let geometry = project.tracks[0].clips[0].geometry_at(5).unwrap();
        assert_eq!((geometry.width, geometry.height), (200., 130.));
        assert!(project.execute(EditCommand::SetClipShape {
            clip_id: id,
            shape: Shape { kind: ShapeKind::Background, ..Shape::default() },
        }).is_err());
        assert!(project.execute(EditCommand::SetClipShape {
            clip_id: id,
            shape: Shape { kind: ShapeKind::Line, ..Shape::default() },
        }).is_err());
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].height_keyframes.is_empty());
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].width_keyframes.is_empty());

        let mut mask_clip = clip(901, "mask", 0, 20, ClipKind::Image);
        mask_clip.layer_item = Some(LayerItem::Effect { mask: Shape::default(), invert: false, blur: 0. });
        assert!(mask_clip.supports_dimensions());
        assert_eq!(mask_clip.geometry(), match mask_clip.layer_item.as_ref().unwrap() {
            LayerItem::Effect { mask, .. } => Some(mask),
            _ => None,
        });

        let media = clip(900, "media", 0, 20, ClipKind::Video);
        let marker = media.toggle_transform_frame(5).unwrap();
        project.tracks[0].clips.push(media);
        project.execute(marker).unwrap();
        let media = project.tracks[0].clips.last().unwrap();
        assert!(media.width_keyframes.is_empty() && media.height_keyframes.is_empty());
        assert_eq!(TransformProperty::ShapeWidth.range(), 0.0..=8192.0);
        assert!(!TransformProperty::ShapeWidth.range().contains(&8192.1));
    }

    #[test]
    fn fan_angle_animation_round_trips_through_transform_history_and_markers() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let id = clip.id;
        clip.shape = Some(Shape { kind: ShapeKind::Fan, ..Shape::default() });
        let keys = |a, b| vec![
            Keyframe { frame: 2, value: a, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 12, value: b, interpolation: InterpolationMode::Linear },
        ];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: id, property: TransformProperty::CenterAngle, keys: keys(270., 90.), base: None,
        }).unwrap();
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: id, property: TransformProperty::CenterAngleBase, keys: keys(-100., 100.), base: None,
        }).unwrap();
        let fan = project.tracks[0].clips[0].geometry_at(7).unwrap();
        assert_eq!((fan.center_angle, fan.center_angle_base), (180., 0.));
        assert!(project.validate().is_ok());

        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.animation_frames().filter(|&frame| frame == 7).count(), 0);
        let marker = clip.toggle_transform_frame(7).unwrap();
        project.execute(marker).unwrap();
        assert_eq!(project.tracks[0].clips[0].center_angle_keyframes[1].frame, 7);
        assert_eq!(project.tracks[0].clips[0].center_angle_base_keyframes[1].frame, 7);

        let moved = project.tracks[0].clips[0].clone();
        let start = moved.start_frame + 1;
        assert!(moved.validate_move(start).is_ok());
        let mut moved = moved;
        moved.move_to(start);
        assert!(moved.center_angle_keyframes.iter().all(|key| key.frame >= start));
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].center_angle_base_keyframes.is_empty());
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].center_angle_keyframes.is_empty());

        let mut ordinary = super::clip(902, "ordinary", 0, 20, ClipKind::Image);
        ordinary.shape = Some(Shape::default());
        let marker = ordinary.toggle_transform_frame(5).unwrap();
        project.tracks[0].clips.push(ordinary);
        project.execute(marker).unwrap();
        let ordinary = project.tracks[0].clips.last().unwrap();
        assert!(ordinary.center_angle_keyframes.is_empty() && ordinary.center_angle_base_keyframes.is_empty());
    }

    #[test]
    fn fan_angles_default_serialize_validate_and_block_shape_switches() {
        let default = Shape { kind: ShapeKind::Fan, ..Shape::default() };
        assert_eq!((default.center_angle, default.center_angle_base), (270., 0.));
        assert!(default.validate());
        let mut legacy = serde_json::to_value(default).unwrap();
        legacy.as_object_mut().unwrap().remove("center_angle");
        legacy.as_object_mut().unwrap().remove("center_angle_base");
        let legacy: Shape = serde_json::from_value(legacy).unwrap();
        assert_eq!((legacy.center_angle, legacy.center_angle_base), (270., 0.));

        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let id = clip.id;
        clip.shape = Some(default);
        clip.center_angle_keyframes = vec![
            Keyframe { frame: 1, value: 270., interpolation: InterpolationMode::Linear },
        ];
        assert!(project.validate().is_ok());
        assert!(project.execute(EditCommand::SetClipShape {
            clip_id: id, shape: Shape::default(),
        }).is_err());
        assert_eq!(project.tracks[0].clips[0].shape.unwrap().kind, ShapeKind::Fan);

        project.tracks[0].clips[0].center_angle_keyframes[0].value = 360.1;
        assert!(project.validate().is_err());
        assert_eq!(TransformProperty::CenterAngle.range(), 0.0..=360.0);
        assert_eq!(TransformProperty::CenterAngleBase.range(), -100.0..=100.0);
    }

    #[test]
    fn line_animation_survives_split_move_and_undo() {
        use TransformProperty::{LineDashOffset, LineLengthRate, LineThickness};
        let mut project = Project::sample();
        let track = &mut project.tracks[0];
        let track_id = track.id;
        let mut line = clip(903, "line", 0, 20, ClipKind::Image);
        line.shape = Some(Shape { kind: ShapeKind::Line, ..Default::default() });
        let mut path = LinePath::default();
        path.points[1].channels[1] = [0, 10].map(|frame| Keyframe {
            frame, value: frame as f32 * 4., interpolation: InterpolationMode::Linear,
        }).to_vec();
        line.line_path = Some(Box::new(path));
        track.clips = vec![line];
        let mut history = History::default();
        for (property, start, end) in [
            (LineLengthRate, 0., 100.), (LineDashOffset, -50., 0.), (LineThickness, 2., 10.),
        ] {
            let keys = [(0, start), (10, end)].map(|(frame, value)| Keyframe {
                frame, value, interpolation: InterpolationMode::Linear,
            }).to_vec();
            history.execute(&mut project, EditCommand::SetPropertyAnimation {
                clip_id: 903, property, keys, base: None,
            }).unwrap();
        }
        assert!(project.execute(EditCommand::SetClipShape { clip_id: 903, shape: Shape::default() }).is_err());
        let marker = project.tracks[0].clips[0].toggle_transform_frame(5).unwrap();
        history.execute(&mut project, marker).unwrap();
        history.execute(&mut project, EditCommand::SplitClip { track_id, clip_id: 903, frame: 5, right_id: 904 }).unwrap();
        history.execute(&mut project, EditCommand::MoveClips { moves: vec![(904, 20)] }).unwrap();
        let right = &project.tracks[0].clips[1];
        for property in [LineLengthRate, LineDashOffset, LineThickness] {
            assert!(right.keyframes(property).iter().any(|key| key.frame == 20));
        }
        let shape = right.geometry_at(20).unwrap();
        let point = &right.line_path.as_ref().unwrap().points[1];
        assert!(point.channels[1].iter().any(|k| k.frame == 20 && k.value == 20.));
        assert!((point.at(22)[1] - 28.).abs() < 1e-4);
        assert_eq!((shape.line_style.length_rate, shape.line_style.dash_offset, shape.line_thickness), (50., -25., 6.));
        project.validate().unwrap();
        for _ in 0..4 { assert!(history.undo(&mut project).unwrap()); }
        let line = &mut project.tracks[0].clips[0];
        assert!(line.line_thickness_keyframes.is_empty());
        line.line_length_rate_keyframes[0].value = -1.;
        assert!(project.validate().is_err());
    }

    #[test]
    fn superformula_animation_round_trips_through_history_and_masks() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[0].clips[0];
        let id = clip.id;
        clip.shape = Some(Shape { kind: ShapeKind::Superformula, ..Shape::default() });
        let mut history = History::default();
        let keys = |a, b| vec![
            Keyframe { frame: 2, value: a, interpolation: InterpolationMode::Linear },
            Keyframe { frame: 12, value: b, interpolation: InterpolationMode::Linear },
        ];
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: id, property: TransformProperty::SuperformulaM, keys: keys(2., 8.), base: None,
        }).unwrap();
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: id, property: TransformProperty::SuperformulaN, keys: keys(1., 4.), base: None,
        }).unwrap();
        let shape = project.tracks[0].clips[0].geometry_at(7).unwrap();
        assert_eq!((shape.superformula_m, shape.superformula_n), (5., 2.5));
        assert!(project.validate().is_ok());

        let marker = project.tracks[0].clips[0].toggle_transform_frame(7).unwrap();
        project.execute(marker).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.superformula_m_keyframes[1].frame, 7);
        assert_eq!(clip.superformula_n_keyframes[1].frame, 7);
        assert!(project.execute(EditCommand::SetClipShape {
            clip_id: id, shape: Shape::default(),
        }).is_err());
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].superformula_n_keyframes.is_empty());
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].superformula_m_keyframes.is_empty());

        let mut mask = super::clip(903, "mask", 0, 20, ClipKind::Image);
        mask.layer_item = Some(LayerItem::Effect {
            mask: Shape { kind: ShapeKind::Superformula, ..Shape::default() }, invert: false, blur: 0.,
        });
        assert!(mask.supports_superformula());
        assert!(mask.supports_property(TransformProperty::SuperformulaM));

        let default = Shape { kind: ShapeKind::Superformula, ..Shape::default() };
        assert_eq!((default.superformula_m, default.superformula_n), (4., 2.5));
        assert!(default.validate());
        let mut legacy = serde_json::to_value(default).unwrap();
        legacy.as_object_mut().unwrap().remove("superformula_m");
        legacy.as_object_mut().unwrap().remove("superformula_n");
        let legacy: Shape = serde_json::from_value(legacy).unwrap();
        assert_eq!((legacy.superformula_m, legacy.superformula_n), (4., 2.5));

        project.execute(EditCommand::SetClipShape { clip_id: id, shape: Shape::default() }).unwrap();
        assert!(!Shape { superformula_m: 100.1, ..default }.validate());
        assert_eq!(TransformProperty::SuperformulaM.range(), 0.0..=100.0);
    }

    #[test]
    fn z_animation_samples_splits_and_undoes_without_applying_to_audio() {
        let mut project = Project::sample();
        let track = &mut project.tracks[0];
        let track_id = track.id;
        let mut item = clip(990, "depth", 0, 20, ClipKind::Image);
        item.depth = ClipDepth { z: 7., ordered: true };
        track.clips = vec![item];
        let mut history = History::default();
        history.execute(&mut project, EditCommand::SetPropertyAnimation {
            clip_id: 990,
            property: TransformProperty::PositionZ,
            keys: vec![
                Keyframe { frame: 0, value: -100_000., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 10, value: 100_000., interpolation: InterpolationMode::Linear },
            ],
            base: None,
        }).unwrap();
        let item = &project.tracks[0].clips[0];
        assert_eq!(item.depth_at(5), ClipDepth { z: 0., ordered: true });
        assert_eq!(item.depth_at(20), ClipDepth { z: 100_000., ordered: true });
        assert!(project.execute(EditCommand::SetKeyframe {
            clip_id: 990, property: TransformProperty::PositionZ, frame: 11, value: Some(100_001.),
        }).is_err());

        history.execute(&mut project, EditCommand::SplitClip {
            track_id, clip_id: 990, frame: 5, right_id: 991,
        }).unwrap();
        assert_eq!(project.tracks[0].clips[1].value_at(TransformProperty::PositionZ, 5), 0.);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].z_keyframes.len(), 2);
        assert!(history.undo(&mut project).unwrap());
        assert!(project.tracks[0].clips[0].z_keyframes.is_empty());

        let mut audio = clip(992, "audio", 0, 20, ClipKind::Audio);
        audio.z_keyframes.push(Keyframe {
            frame: 1, value: 1., interpolation: InterpolationMode::Linear,
        });
        assert!(validate_clip(&audio).is_ok());
        assert!(audio.check_property(TransformProperty::PositionZ).is_ok());
    }

    #[test]
    fn limiter_and_vibrato_validation_reject_unsupported_values() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].kind = ClipKind::Audio;
        project.tracks[5].clips[0].effects = vec![
            ClipEffect::Limiter {
                ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 1.,
                min_amplitude_db: -120.,
            },
            ClipEffect::Vibrato { strength: 100., hz: 1., width_ms: 1000. },
        ];
        assert!(project.validate().is_ok());
        project.tracks[5].clips[0].effects[0] = ClipEffect::Limiter {
            ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 0.1,
            min_amplitude_db: -120.,
        };
        assert!(project.validate().is_err());
        project.tracks[5].clips[0].effects[0] = ClipEffect::Limiter {
            ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 1.,
            min_amplitude_db: -120.,
        };
        project.tracks[5].clips[0].effects[1] = ClipEffect::Vibrato {
            strength: 100., hz: 1., width_ms: 1000.1,
        };
        assert!(project.validate().is_err());
    }
}
