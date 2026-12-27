use crate::animation::{
    FadeMode, InterpolationMode, Keyframe, Motion, check_bezier_edit, global_timing,
    interpolation_bezier_segments, random_seed, sample_keys, valid_channel_modes,
};
use crate::camera::CameraSettings;

mod commands;
mod storage;
mod validation;
pub use commands::{EditCommand, ItemReplacement, MediaTarget, PositionValue};
pub use validation::validate_clip;
mod dialogue;
pub use dialogue::*;
mod decorations;
mod line;
pub use line::{LineJoin, LineKind, LinePath, LinePoint};
pub use decorations::{TextDecoration, remap_decorations, valid_decorations};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Origin {
    pub key: String,
    pub external: String,
    pub local: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Stage {
    #[default] 下書き, 要確認, 素材待ち, 完了,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Review {
    pub stage: Stage,
    pub source: String,
    pub memo: String,
}

pub fn empty_timeline(title: String, [width, height]: [u32; 2], [frame_rate_num, frame_rate_den]: [u32; 2], background_argb: u32, audio_sample_rate: u32) -> Project {
    Project {
        schema_version: 1,
        title, width, height, frame_rate_num, frame_rate_den, background_argb,
        camera: None,
        audio_sample_rate,
        voice_characters: Default::default(),
        pronunciation: Default::default(),
        scale: 100.0,
        position_x: 0.0,
        position_y: 0.0,
        rotation: 0.0,
        opacity: 100.0,
        tracks: vec![Track::empty_layer(1)],
        additional_scenes: Vec::new(),
        current_frame: 0, grid: None,
        selected_timeline_index: 0,
        layout_xml: None,
        tool_states: None,
        characters: None,
        collapsed_groups: Vec::new(),
    }
}


pub fn swap_scene_timeline(project: &mut Project, scene_index: usize) -> bool {
    let Some(scene) = scene_index
        .checked_sub(1)
        .and_then(|index| project.additional_scenes.get_mut(index))
    else {
        return false;
    };
    std::mem::swap(&mut project.current_frame, &mut scene.current_frame);
    std::mem::swap(&mut project.grid, &mut scene.grid);
    std::mem::swap(&mut project.camera, &mut scene.camera);
    std::mem::swap(&mut project.width, &mut scene.width);
    std::mem::swap(&mut project.height, &mut scene.height);
    std::mem::swap(&mut project.frame_rate_num, &mut scene.frame_rate_num);
    std::mem::swap(&mut project.frame_rate_den, &mut scene.frame_rate_den);
    std::mem::swap(&mut project.audio_sample_rate, &mut scene.audio_sample_rate);
    std::mem::swap(&mut project.background_argb, &mut scene.background_argb);
    std::mem::swap(&mut project.scale, &mut scene.scale);
    std::mem::swap(&mut project.position_x, &mut scene.position_x);
    std::mem::swap(&mut project.position_y, &mut scene.position_y);
    std::mem::swap(&mut project.rotation, &mut scene.rotation);
    std::mem::swap(&mut project.opacity, &mut scene.opacity);
    std::mem::swap(&mut project.tracks, &mut scene.tracks);
    true
}

pub fn restore_active_scene(project: &mut Project) -> usize {
    let index = project.selected_timeline_index.min(project.additional_scenes.len());
    switch_project_scene(project, 0, index);
    project.selected_timeline_index = index;
    index
}

pub fn switch_project_scene(
    project: &mut Project,
    active_scene_index: usize,
    target_scene_index: usize,
) -> bool {
    let scene_count = project.additional_scenes.len() + 1;
    if active_scene_index >= scene_count || target_scene_index >= scene_count {
        return false;
    }
    if active_scene_index == target_scene_index {
        return true;
    }
    if active_scene_index > 0 && !swap_scene_timeline(project, active_scene_index) {
        return false;
    }
    target_scene_index == 0 || swap_scene_timeline(project, target_scene_index)
}

pub fn project_for_save(project: &Project, active_scene_index: usize) -> Cow<'_, Project> {
    let active_scene_index = active_scene_index.min(project.additional_scenes.len());
    if active_scene_index == 0 && project.selected_timeline_index == 0 {
        return Cow::Borrowed(project);
    }
    let mut canonical = project.clone();
    if active_scene_index > 0 {
        assert!(switch_project_scene(&mut canonical, active_scene_index, 0));
    }
    canonical.selected_timeline_index = active_scene_index;
    Cow::Owned(canonical)
}


pub fn markers(clip: &Clip) -> Vec<u64> {
    let mut frames: Vec<_> = clip.animation_frames().filter_map(|frame| {
        frame.checked_sub(clip.start_frame).filter(|&offset| 0 < offset && offset < clip.duration_frames)
    }).collect();
    frames.sort_unstable();
    frames.dedup();
    frames
}

pub fn is_ymmp(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("ymmp"))
}

pub const SVG_FILE_PREFIX: &str = "svg-file:";
pub const SVG_DATA_PREFIX: &str = "svg-data:";

pub fn is_svg_source(source: &str) -> bool {
    source.starts_with(SVG_FILE_PREFIX) || source.starts_with(SVG_DATA_PREFIX)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate_num: u32,
    pub frame_rate_den: u32,
    #[serde(default = "default_audio_sample_rate")]
    pub audio_sample_rate: u32,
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
    pub grid: Option<crate::timeline_grid::Grid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_xml: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_states: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_groups: Vec<String>,
}

fn is_zero_usize(value: &usize) -> bool {
    *value == 0
}

pub const DEFAULT_AUDIO_SAMPLE_RATE: u32 = 48_000;

fn default_audio_sample_rate() -> u32 { DEFAULT_AUDIO_SAMPLE_RATE }

pub fn valid_audio_sample_rate(rate: u32) -> bool {
    (8_000..=192_000).contains(&rate)
}

fn validate_video_edit(size: [u32; 2], rate: [u32; 2], audio_sample_rate: u32) -> Result<(), String> {
    if size.contains(&0) || rate.contains(&0) {
        return Err("動画サイズとフレームレートは正の値が必要です。".into());
    }
    if !valid_audio_sample_rate(audio_sample_rate) {
        return Err("音声サンプルレートは8000〜192000 Hzで指定してください。".into());
    }
    Ok(())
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
pub struct TrackAudio {
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
    pub compressor_ratio: f32,
    pub compressor_threshold_db: f32,
    pub duck_from: Option<u64>,
    #[serde(skip_serializing_if = "is_false")]
    pub duck_voices: bool,
    pub duck_amount_db: f32,
}

impl Default for TrackAudio {
    fn default() -> Self {
        Self { bass_db: 0., mid_db: 0., treble_db: 0., compressor_ratio: 1.,
            compressor_threshold_db: -18., duck_from: None, duck_voices: false, duck_amount_db: 12. }
    }
}

impl TrackAudio {
    pub fn is_default(value: &Self) -> bool { *value == Self::default() }

    pub fn validate(self) -> bool {
        (-24.0..=24.0).contains(&self.bass_db) && self.bass_db.is_finite()
            && (-24.0..=24.0).contains(&self.mid_db) && self.mid_db.is_finite()
            && (-24.0..=24.0).contains(&self.treble_db) && self.treble_db.is_finite()
            && (1.0..=20.0).contains(&self.compressor_ratio) && self.compressor_ratio.is_finite()
            && (-60.0..=0.0).contains(&self.compressor_threshold_db) && self.compressor_threshold_db.is_finite()
            && (0.0..=24.0).contains(&self.duck_amount_db) && self.duck_amount_db.is_finite()
            && !(self.duck_voices && self.duck_from.is_some())
    }
}

pub const DEFAULT_TRACK_COLOR: u32 = 0x00ff_ffff;

fn serialize_tracks<S: serde::Serializer>(tracks: &[Track], serializer: S) -> Result<S::Ok, S::Error> {
    persisted_tracks(tracks).serialize(serializer)
}

pub fn persisted_tracks(tracks: &[Track]) -> &[Track] {
    let end = tracks.iter().rposition(|track| !track.is_spare()).map_or(0, |i| i + 1);
    &tracks[..end]
}

impl Track {
    pub fn empty_layer(id: u64) -> Self {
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
pub enum VoiceProfile {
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
    pub fn source(&self) -> &crate::voice::Source {
        static LEGACY: crate::voice::Source = crate::voice::Source::VOICEVOX;
        match self {
            Self::Style(_) => &LEGACY,
            Self::Configured { source, .. } => source,
        }
    }

    pub fn defaults(&self) -> Option<&crate::voice_defaults::Defaults> {
        match self {
            Self::Style(_) => None,
            Self::Configured { defaults, .. } => defaults.as_deref(),
        }
    }

    pub fn settings(&self) -> (u32, crate::voice::VoiceTuning) {
        match self {
            Self::Style(style) => (*style, Default::default()),
            Self::Configured { style, tuning, .. } => (*style, tuning.clone()),
        }
    }

    pub fn portrait(&self) -> Option<&str> {
        match self {
            Self::Style(_) => None,
            Self::Configured { portrait, .. } => portrait.as_deref(),
        }
    }
}

pub fn validate_characters(characters: &BTreeMap<String, VoiceProfile>) -> Result<(), String> {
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
pub struct VoiceLine {
    #[serde(default, skip_serializing_if = "crate::voice::Source::is_default")]
    pub source: crate::voice::Source,
    pub character: String,
    pub text: String,
    pub spoken_text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub custom_reading: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_duration: Option<u64>,
    #[serde(default, skip_serializing_if = "no_voice_overrides")]
    pub custom_tuning: crate::voice::VoiceTuning,
    pub speaker: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub custom_style: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuning: Option<crate::voice::VoiceTuning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pronounce: Option<serde_json::Value>,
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
    pub fn as_slice(&self) -> &[f32] {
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
    pub fn pattern(&self) -> &[f32] {
        match self.dash_style {
            LineDashStyle::Solid => &[],
            LineDashStyle::Dash => &[2., 2.],
            LineDashStyle::Dot => &[0., 2.],
            LineDashStyle::DashDot => &[2., 2., 0., 2.],
            LineDashStyle::DashDotDot => &[2., 2., 0., 2., 0., 2.],
            LineDashStyle::Custom => self.dash_pattern.as_slice(),
        }
    }

    pub fn validate(self) -> bool {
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
    pub const DEFAULT_SIZE: f32 = 2000.;
    pub const MAX_SIZE: f32 = (16384. / std::f64::consts::PI) as f32;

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
    pub fn supports_stroke(self) -> bool {
        !matches!(self, Self::Line | Self::ConcentrationLine | Self::AudioSpectrum)
    }

    pub fn supports_dimensions(self) -> bool {
        !matches!(self, Self::Line | Self::Background | Self::ConcentrationLine)
    }

    pub fn supports_round(self) -> bool {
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
    pub fn resolved_stroke(self, canvas_width: u32, canvas_height: u32) -> f32 {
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
    pub fn validate(self) -> bool {
        (0.0..=2.0).contains(&self.interval) && (0.0..=90.0).contains(&self.attenuation)
    }

    pub fn repeats(self) -> u32 {
        if !self.enabled || self.interval <= 0.0 || self.attenuation <= 0.0 {
            0
        } else {
            (0.01_f64.ln() / (f64::from(self.attenuation) / 100.0).ln()).ceil() as u32
        }.min(50)
    }

    pub fn tail(self) -> f64 {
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

pub fn source_frame_offset(frames: u64, playback: ClipPlayback) -> Result<u64, String> {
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

    pub fn angle(self) -> Option<f32> {
        match self {
            Self::Push { angle } | Self::Slide { angle, .. }
            | Self::DoubleOpenDoor { angle, .. } | Self::DoubleSlideDoor { angle, .. }
            | Self::ShrinkRotate { angle, .. } | Self::Slice { angle, .. }
            | Self::RuleImage { angle, .. } => Some(angle),
            Self::Fade | Self::ColorFade { .. } | Self::Flip { .. } | Self::CubeRotation { .. }
            | Self::Swap { .. } | Self::RandomLine { .. } | Self::Switch | Self::Overlay { .. } | Self::GetUp { .. } => None,
        }
    }

    pub fn angle_mut(&mut self) -> Option<&mut f32> {
        match self {
            Self::Push { angle } | Self::Slide { angle, .. }
            | Self::DoubleOpenDoor { angle, .. } | Self::DoubleSlideDoor { angle, .. }
            | Self::ShrinkRotate { angle, .. } | Self::Slice { angle, .. }
            | Self::RuleImage { angle, .. } => Some(angle),
            Self::Fade | Self::ColorFade { .. } | Self::Flip { .. } | Self::CubeRotation { .. }
            | Self::Swap { .. } | Self::RandomLine { .. } | Self::Switch | Self::Overlay { .. } | Self::GetUp { .. } => None,
        }
    }

    pub fn valid(self) -> bool {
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
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<ClipEffect>,
}

impl VoiceFace {
    pub fn valid(&self) -> bool {
        self.source.as_ref().is_none_or(|s| !s.trim().is_empty())
            && self.effects.iter().all(|e| !e.is_audio() && e.supports_visual_kind(ClipKind::Image) && e.validate())
    }

    pub fn edit(self, clip_id: u64) -> EditCommand {
        let face = (self.source.is_some() || !self.effects.is_empty()).then(|| Box::new(self));
        EditCommand::SetVoiceFace { clip_id, face }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionAnchor { Start, End, Ratio }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TimeAnchor {
    Absolute,
    Speech { voice_id: u64, policy: CaptionAnchor, offset: u64, duration: u64 },
}

/// Losslessly preserved native YMMP plugin data. SVVM never renders or executes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct YmmpOpaque {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Box<YmmpOpaqueShape>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<YmmpOpaqueEffect>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct YmmpOpaqueShape {
    pub shape_type2: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub sources: std::collections::BTreeMap<String, String>,
    pub shape_parameter: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape_type: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct YmmpOpaqueEffect {
    pub field: String,
    #[serde(default)]
    pub normal_before: usize,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub sources: std::collections::BTreeMap<String, String>,
    pub value: serde_json::Value,
}


#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_anchor: Option<CaptionAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_anchor: Option<TimeAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_line: Option<Box<Origin>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Box<Review>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<VoiceLine>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub recorded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_face: Option<Box<VoiceFace>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait: Option<PortraitClip>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub manual_pose: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub follow_expressions: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub single_dialogue: bool,
    // Render-only source interval before mouth or face substitution.
    #[serde(skip)]
    pub portrait_fade_span: Option<(u64, u64)>,
    // A substituted face starts its animation independently of the base's fades.
    #[serde(skip)]
    pub face_start: Option<u64>,
    /// Camera flattening consumes perspective but not compositing order.
    #[serde(skip)]
    pub projected_z: f32,
    pub id: u64,
    pub name: String,
    pub start_frame: u64,
    pub duration_frames: u64,
    pub source: Option<String>,
    /// Scale percentages are relative to the image pixels, not a scene-fitted image.
    #[serde(default, skip_serializing_if = "is_false")]
    pub native_image_size: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<InterpolationMode>,
    #[serde(default, skip_serializing_if = "TransitionStyle::is_fade")]
    pub transition_style: TransitionStyle,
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
    pub transition_before_effects: Vec<ClipEffect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_after_effects: Vec<ClipEffect>,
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
    pub shared_keyframes: Vec<u64>,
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
    pub timer: Option<crate::timer::Timer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decorations: Vec<TextDecoration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<ClipEffect>,
    /// Native YMMP plugin metadata preserved verbatim without rendering or executing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ymmp_opaque: Option<Box<YmmpOpaque>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_effect: Option<crate::plugin::Effect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<crate::scene::Matte>,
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
    pub waveform_enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub preview_locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub clipping: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub always_on_top: bool,
    #[serde(default, skip_serializing_if = "crate::blend::Blend::is_normal")]
    pub blend: crate::blend::Blend,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_horizontal: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub remark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_color: Option<u32>,
    #[serde(default, skip_serializing_if = "ClipFade::is_zero")]
    pub fade: ClipFade,
    #[serde(default, skip_serializing_if = "is_default_clip_playback")]
    pub playback: ClipPlayback,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub audio_track_index: usize,
    #[serde(default, skip_serializing_if = "ClipDepth::is_default")]
    pub depth: ClipDepth,
    #[serde(default, skip_serializing_if = "is_false")]
    pub depth_test: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unlit: bool,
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
    pub fn is_expression(&self) -> bool {
        self.portrait.as_ref().is_some_and(|p| p.role == PortraitRole::Expression)
    }

    fn accepts_portrait(&self, portrait: &PortraitClip) -> bool {
        matches!(self.kind, ClipKind::Image) && self.source.is_some()
            && !portrait.character.trim().is_empty()
            && (portrait.role == PortraitRole::Base || !portrait.hide_when_no_speech)
    }

    pub fn is_caption(&self) -> bool {
        matches!(self.kind, ClipKind::Text) && self.timer.is_none()
    }

    pub fn has_text_animation(&self) -> bool {
        !self.text_font_size_keyframes.is_empty() || !self.text_line_height_keyframes.is_empty()
            || !self.text_letter_spacing_keyframes.is_empty() || !self.text_max_width_keyframes.is_empty()
    }

    pub fn text_style_at(&self, frame: u64) -> Option<TextStyle> {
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

    /// Parallel planes use stable back-to-front alpha compositing. Unordered
    /// layers stay at the origin even when projected with a Z offset.
    pub fn draw_z(&self, frame: u64) -> f32 {
        if !self.depth.ordered && !self.depth_test {
            0.
        } else if self.z_keyframes.is_empty() {
            self.depth.z + self.projected_z
        } else {
            self.depth_at(frame).z
        }
    }

    pub fn depth_at(&self, frame: u64) -> ClipDepth {
        ClipDepth { z: self.value_at(TransformProperty::PositionZ, frame), ..self.depth }
    }

    pub fn has_waveform_source(&self) -> bool {
        self.scene_ref.is_some() || self.source.is_some() && matches!(self.kind, ClipKind::Audio | ClipKind::Video)
    }
    pub fn supports_speed(&self) -> bool {
        self.voice.is_some() || self.scene_ref.is_some() || matches!(self.kind, ClipKind::Audio | ClipKind::Video)
    }


    pub fn supports_echo(&self) -> bool {
        matches!(self.kind, ClipKind::Video | ClipKind::Audio) && self.transition.is_none() && self.layer_item.is_none()
    }

    pub fn supports_audio_effects(&self) -> bool {
        matches!(self.layer_item, Some(LayerItem::Group { .. })) || matches!(self.kind, ClipKind::Audio)
            || matches!(self.kind, ClipKind::Video) && (self.source.is_some() || self.scene_ref.is_some())
    }
    pub fn supports_source_start(&self) -> bool {
        (matches!(self.kind, ClipKind::Video | ClipKind::Audio) && self.source.is_some())
            || (self.scene_ref.is_some() && self.scene_ref_is_valid())
    }

    fn stroke_shape(&self) -> Option<&Shape> {
        self.geometry().filter(|s| s.kind.supports_stroke())
    }

    pub fn supports_stroke(&self) -> bool {
        self.stroke_shape().is_some()
    }

    pub fn geometry(&self) -> Option<&Shape> {
        match &self.layer_item {
            Some(LayerItem::Effect { mask, .. }) => Some(mask),
            _ => self.shape.as_ref(),
        }
    }

    pub fn supports_dimensions(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind.supports_dimensions())
    }

    pub fn supports_fan(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Fan)
    }
    pub fn supports_superformula(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Superformula)
    }

    pub fn supports_line(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Line)
    }

    pub fn supports_round(&self) -> bool {
        self.geometry().is_some_and(|shape| shape.kind.supports_round())
    }

    pub fn supports_dent(&self) -> bool {
        self.geometry().is_some_and(|shape| matches!(shape.kind, ShapeKind::Arrow | ShapeKind::Wedge))
    }

    pub fn supports_property(&self, property: TransformProperty) -> bool {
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

    pub fn property_range(&self, property: TransformProperty) -> std::ops::RangeInclusive<f32> {
        match property {
            TransformProperty::Dent if self.geometry().is_some_and(|shape| shape.kind == ShapeKind::Arrow) => 0.0..=30.0,
            _ => property.range(),
        }
    }

    fn accepts_property_value(&self, property: TransformProperty, value: f32) -> bool {
        value.is_finite() && self.property_range(property).contains(&value)
    }

    pub fn geometry_at(&self, frame: u64) -> Option<Shape> {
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

    pub fn value_at(&self, property: TransformProperty, frame: u64) -> f32 {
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

    pub fn validate_move(&self, start: u64) -> Result<(), String> {
        let delta = i128::from(start) - i128::from(self.start_frame);
        if start.checked_add(self.duration_frames).is_none()
            || self.animation_frames().any(|key| u64::try_from(i128::from(key) + delta).is_err())
        {
            return Err(format!("Clip {} or its keyframes would exceed the timeline range", self.id));
        }
        Ok(())
    }

    pub fn move_to(&mut self, start: u64) -> u64 {
        let old = std::mem::replace(&mut self.start_frame, start);
        let delta = i128::from(start) - i128::from(old);
        for key in self.animation_frames_mut() { *key = (i128::from(*key) + delta) as u64; }
        old
    }

    pub fn effect_stack(&self, side: TransitionSide) -> &Vec<ClipEffect> {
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

    pub fn effect_command(&self, side: TransitionSide, effects: Vec<ClipEffect>) -> EditCommand {
        if self.transition.is_some() {
            EditCommand::SetTransitionEffects { clip_id: self.id, side, effects }
        } else {
            EditCommand::SetClipEffects { clip_id: self.id, effects }
        }
    }

    pub fn all_effects(&self) -> impl Iterator<Item = &ClipEffect> {
        self.effects.iter().chain(&self.transition_before_effects).chain(&self.transition_after_effects)
            .chain(self.voice_face.iter().flat_map(|face| &face.effects))
    }

    pub fn all_effects_mut(&mut self) -> impl Iterator<Item = &mut ClipEffect> {
        self.effects.iter_mut().chain(&mut self.transition_before_effects).chain(&mut self.transition_after_effects)
            .chain(self.voice_face.iter_mut().flat_map(|face| &mut face.effects))
    }

    pub fn animation_frames(&self) -> impl Iterator<Item = u64> + '_ {
        self.shared_keyframes.iter().copied().chain(
            TransformProperty::ALL.into_iter().flat_map(|property| self.keyframes(property))
                .chain(self.all_effects().flat_map(ClipEffect::channels).flatten())
                .chain(self.line_path.iter().flat_map(|p| p.channels()).flatten())
                .map(|key| key.frame)
        )
    }

    pub fn animation_channels_mut(&mut self) -> (&mut Vec<u64>, impl Iterator<Item = &mut Vec<Keyframe>>) {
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

    pub fn animation_frames_mut(&mut self) -> impl Iterator<Item = &mut u64> {
        let (shared, channels) = self.animation_channels_mut();
        shared.iter_mut().chain(channels.flatten().map(|key| &mut key.frame))
    }

    pub fn marker_limits(&self, frame: u64) -> Option<(u64, u64)> {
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

    pub fn has_interpolation_bezier(&self) -> bool {
        TransformProperty::ALL.into_iter().map(|p| self.keyframes(p))
            .chain(self.all_effects().flat_map(ClipEffect::channels).map(Vec::as_slice))
            .chain(self.line_path.iter().flat_map(|p| p.channels()).map(Vec::as_slice))
            .any(|keys| interpolation_bezier_segments(keys).is_some())
    }

    pub fn toggle_transform_frame(&self, frame: u64) -> Option<EditCommand> {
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
                else { crate::animation::insert_sampled(keys, frame); }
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

    pub fn keyframes_mut(&mut self, property: TransformProperty) -> &mut Vec<Keyframe> {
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

    pub fn keyframes(&self, property: TransformProperty) -> &[Keyframe] {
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
pub struct ClipDepth {
    pub z: f32,
    pub ordered: bool,
}

impl ClipDepth {
    pub fn validate(self) -> bool {
        self.z.is_finite() && (-100_000.0..=100_000.0).contains(&self.z)
    }

    pub fn projection(self) -> Option<f32> {
        crate::camera::depth_projection(self.z)
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipFade {
    pub in_seconds: f32,
    pub out_seconds: f32,
}

impl ClipFade {
    pub fn validate(&self) -> bool {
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

pub fn valid_font_family(name: &str) -> bool {
    name.len() <= 256 && name.trim() == name && !name.chars().any(char::is_control)
}

impl TextStyle {
    pub const MAX_FONT_SIZE: u16 = 4096;
    pub const MAX_OUTLINE: u16 = 1024;

    pub fn has_paint_layers(&self) -> bool {
        self.outer_outline.is_some() || self.drop_shadow.is_some()
    }

    // Layers belong to the glyphs, not the user's independently editable effect stack.
    pub fn paint_layers(&self, scale: f32) -> Vec<ClipEffect> {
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

    pub fn typewriter(&self) -> bool {
        self.display_interval_ms > 0. || self.hide_interval_ms > 0.
    }

    pub fn validate(&self) -> bool {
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

impl ClipEffect {
    pub fn base(&self) -> &Self {
        match self {
            Self::Configured { effect, .. } | Self::Animated { effect, .. } => effect.base(),
            _ => self,
        }
    }

    pub fn base_mut(&mut self) -> &mut Self {
        match self {
            Self::Configured { effect, .. } | Self::Animated { effect, .. } => effect.base_mut(),
            _ => self,
        }
    }

    pub fn channel(&self, parameter: usize) -> &[Keyframe] {
        match self {
            Self::Configured { effect, .. } => effect.channel(parameter),
            Self::Animated { channels, .. } => channels.get(parameter).map_or(&[], Vec::as_slice),
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } if parameter == 0 => keys,
            _ => &[],
        }
    }

    pub fn channel_range(&self, parameter: usize) -> Option<(f32, f32)> {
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

    pub fn set_channel(&mut self, parameter: usize, keys: Vec<Keyframe>) {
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

    pub fn set_channel_key(&mut self, parameter: usize, frame: u64, value: f32) {
        let keys = &mut self.channels_mut()[parameter];
        match keys.binary_search_by_key(&frame, |key| key.frame) {
            Ok(index) => keys[index].value = value,
            Err(index) => {
                let interpolation = keys[index.saturating_sub(1)].interpolation;
                keys.insert(index, Keyframe { frame, value, interpolation });
            }
        }
    }

    pub fn remove_channel_key(&mut self, parameter: usize, index: usize) {
        let keys = &mut self.channels_mut()[parameter];
        keys.remove(index);
        if keys.len() == 1 {
            let value = keys[0].value;
            self.freeze_channel(parameter, value);
        }
    }

    pub fn freeze_channel(&mut self, p: usize, value: f32) {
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

    pub fn configured_mut(&mut self) -> &mut Self {
        match self { Self::Configured { effect, .. } => effect, _ => self }
    }

    pub fn keys(&self) -> &[Keyframe] {
        match self.configured() {
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } => keys,
            Self::Animated { channels, .. } => channels.iter().find(|channel| !channel.is_empty()).map_or(&[], Vec::as_slice),
            _ => &[],
        }
    }

    pub fn channels(&self) -> &[Vec<Keyframe>] {
        match self.configured() {
            Self::Animated { channels, .. } => channels,
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } => std::slice::from_ref(keys),
            _ => &[],
        }
    }

    pub fn channels_mut(&mut self) -> &mut [Vec<Keyframe>] {
        match self.configured_mut() {
            Self::Animated { channels, .. } => channels,
            Self::AnimatedOpacity { keys, .. } | Self::AnimatedGaussianBlur { keys, .. } => std::slice::from_mut(keys),
            _ => &mut [],
        }
    }

    pub fn configured(&self) -> &Self {
        match self { Self::Configured { effect, .. } => effect, _ => self }
    }

    pub fn enabled(&self) -> bool {
        !matches!(self, Self::Configured { enabled: false, .. })
    }

    pub fn active(&self) -> Option<&Self> {
        self.enabled().then(|| self.configured())
    }

    pub fn remark(&self) -> &str {
        match self { Self::Configured { remark, .. } => remark, _ => "" }
    }

    pub fn with_options(self, enabled: bool, remark: String) -> Self {
        if enabled && remark.is_empty() { self } else { Self::Configured { effect: Box::new(self), enabled, remark } }
    }

    pub fn supports_visual_kind(&self, kind: ClipKind) -> bool {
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

    pub fn validate(&self) -> bool {
        let valid_band = |hz: f32, q: f32| {
            (0.0 < hz && hz < DEFAULT_AUDIO_SAMPLE_RATE as f32 / 2.0) && (0.001..=1000.0).contains(&q)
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
            Self::Peak { hz, q, db } => valid_band(*hz, *q) && (-60.0..=60.0).contains(db),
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

    pub fn is_audio(&self) -> bool {
        if let Self::Standard(e) = self.base() { return e.entry.audio(); }
        matches!(self.base(), Self::Volume { .. } | Self::Gain { .. } | Self::Pan { .. }
            | Self::FadeIn { .. } | Self::FadeOut { .. } | Self::LowPass { .. } | Self::HighPass { .. }
            | Self::BandPass { .. } | Self::Notch { .. } | Self::Peak { .. }
            | Self::LowShelf { .. } | Self::HighShelf { .. } | Self::AudioFade { .. }
            | Self::Monaural { .. } | Self::Delay { .. }
            | Self::Tremolo { .. } | Self::Vibrato { .. } | Self::BitCrusher { .. }
            | Self::Distortion { .. } | Self::Compressor { .. } | Self::Limiter { .. })
    }

    pub fn needs_stereo(&self) -> bool {
        self.active().is_some_and(|effect| match effect.base() {
            Self::Monaural { .. } => true,
            Self::Standard(e) => e.entry.audio(),
            Self::Pan { amount } => *amount != 0.0 || !effect.channel(0).is_empty(),
            _ => false,
        })
    }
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
    pub const ALL: [Self; 37] = [Self::Scale, Self::PositionX, Self::PositionY, Self::Rotation, Self::Opacity,
        Self::StrokeThickness, Self::ShapeWidth, Self::ShapeHeight, Self::CenterAngle, Self::CenterAngleBase,
        Self::SuperformulaM, Self::SuperformulaN, Self::LineLengthRate, Self::LineDashOffset, Self::LineThickness,
        Self::ShapeRound, Self::Dent, Self::MaskBlur, Self::Volume, Self::Pan, Self::Speed, Self::PositionZ,
        Self::TransitionAngle, Self::TransitionFadeStart, Self::TransitionSlices, Self::TransitionShift,
        Self::TransitionFov, Self::TransitionRadius, Self::TransitionFit, Self::TransitionShadow,
        Self::TransitionLines, Self::TransitionRandomness, Self::TransitionTolerance,
        Self::TextSize, Self::TextHeight, Self::TextSpacing, Self::TextWidth];

    pub fn is_transition_property(self) -> bool {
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
    pub fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::Scale | Self::StrokeThickness | Self::ShapeRound | Self::LineLengthRate | Self::LineThickness => 0.0..=100_000.0,
            Self::ShapeWidth | Self::ShapeHeight => 0.0..=8192.0,
            Self::CenterAngle => 0.0..=360.0,
            Self::CenterAngleBase | Self::Pan => -100.0..=100.0,
            Self::SuperformulaM | Self::SuperformulaN => 0.0..=100.0,
            Self::Volume => 0.0..=10_000.0,
            Self::Speed => crate::speed::PERCENT_RANGE,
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

    pub fn clamp(self, value: f32) -> f32 {
        let (min, max) = self.range().into_inner();
        value.clamp(min, max)
    }

}

pub type History = crate::history::History<Project>;

impl Project {
    pub fn timeline_video_edit(&self, size: [u32; 2], rate: [u32; 2], background: u32, audio_sample_rate: u32) -> Result<Option<EditCommand>, String> {
        validate_video_edit(size, rate, audio_sample_rate)?;
        let previous_rate = [self.frame_rate_num, self.frame_rate_den];
        if size == [self.width, self.height] && rate == previous_rate && background == self.background_argb && audio_sample_rate == self.audio_sample_rate {
            return Ok(None);
        }
        let mut retimed_tracks = None;
        if u64::from(previous_rate[0]) * u64::from(rate[1]) != u64::from(rate[0]) * u64::from(previous_rate[1]) {
            let overflow = || "変更後のフレーム番号が範囲を超えます。".to_owned();
            let convert = |frame| crate::time::convert_timeline_frame(frame, previous_rate, rate).ok_or_else(overflow);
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

    pub fn segment_keys(&self, clip_id: u64, property: TransformProperty, frame: u64) -> Option<&[Keyframe]> {
        self.clip_keyframes(clip_id, property)?.windows(2).find(|pair| pair[0].frame == frame)
    }

    pub fn animation_pair(&self, clip_id: u64, property: TransformProperty, frame: u64) -> Option<[Keyframe; 2]> {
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

    pub fn animation_edit(&self, clip_id: u64, property: TransformProperty, frame: u64,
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

    pub fn motion_edit(&self, clip_id: u64, property: TransformProperty, frame: u64, motion: Motion, input: &str)
        -> Result<EditCommand, String>
    {
        let pair = self.animation_pair(clip_id, property, frame).ok_or("次のキーフレームが必要です。")?;
        let (interpolation, end_value) = self.motion_parameters(pair[0], pair[1].frame, motion, input, random_seed(clip_id, property as usize))?;
        self.animation_edit(clip_id, property, frame, interpolation, end_value)
    }

    pub fn motion_parameters(&self, first: Keyframe, end: u64, motion: Motion, input: &str, seed: u32)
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
        crate::animation::set_keyframe_value(clip.keyframes_mut(property), frame, value)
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

    fn exchange_root(&mut self) {
        swap_scene_timeline(self, 1);
        std::mem::swap(&mut self.title, &mut self.additional_scenes[0].title);
    }

    /// Copy the first `count` layers and timeline metadata without the scene tree.
    pub fn copy_layers(&self, count: usize) -> Project {
        Project {
            tracks: self.tracks[..count].to_vec(),
            additional_scenes: Vec::new(),
            title: self.title.clone(),
            camera: self.camera.clone(),
            pronunciation: self.pronunciation.clone(),
            voice_characters: self.voice_characters.clone(),
            layout_xml: self.layout_xml.clone(),
            tool_states: self.tool_states.clone(),
            characters: self.characters.clone(),
            collapsed_groups: self.collapsed_groups.clone(),
            ..*self
        }
    }

    pub fn scene(&self, index: usize) -> Option<&Project> {
        if index == 0 {
            Some(self)
        } else {
            self.additional_scenes.get(index - 1)
        }
    }

    // The editor holds the active timeline in the root's track slot.
    pub fn editor_timeline(&self, index: usize, active: usize) -> Option<&Project> {
        self.scene(if index == active { 0 } else if index == 0 { active } else { index })
    }

    pub fn scene_reaches(&self, from: usize, active: usize) -> bool {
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

    pub fn used_layers(&self) -> usize {
        persisted_tracks(&self.tracks).len()
    }

    pub fn ensure_layer_space(&mut self, rows: usize, history: &History) {
        let count = (self.used_layers() + rows + 1).min(1000);
        if count <= self.tracks.len() { return; }
        // Deleted row IDs still belong to the undo stack, even after a viewport resize.
        let reserved = history.undo_commands().filter_map(|command| match command {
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

    pub fn prepare_editor_layers(&mut self) {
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

    pub fn in_dialogue(&self, clip: &Clip) -> bool {
        clip.group_id.is_some() && self.tracks.iter().flat_map(|row| &row.clips)
            .any(|other| other.group_id == clip.group_id && other.voice.is_some())
    }

    pub fn appearance(&self, clip_id: u64, dialogue: bool) -> Result<EditCommand, String> {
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

    #[cfg(any(test, feature = "test-fixtures"))]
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

    /// Each selected item uses its own closest marker (or all of its markers).
    /// Compute offsets from the original start so fractional rates round only once.
    pub fn split_at_markers(
        &self, selected: &BTreeSet<u64>, nearest: Option<u64>,
    ) -> Result<Option<(EditCommand, Vec<u64>)>, String> {
        let mut id = self.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max().unwrap_or(0);
        let mut remove = Vec::new();
        let mut insert = Vec::new();
        let mut added = Vec::new();
        for track in &self.tracks {
            for clip in track.clips.iter().filter(|clip| selected.contains(&clip.id)) {
                let mut frames = markers(clip);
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

    pub fn pose_boundaries(&self, frame: u64) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|track| track.clips.windows(2))
            .filter(move |pair| pair[1].start_frame == frame && pair[0].start_frame < frame
                && pair[1].duration_frames > 0 && matching_poses(&pair[0], &pair[1]))
            .map(|pair| &pair[1])
    }

    pub fn split_clips(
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

pub fn split_clip_keys(clip: &mut Clip, frame: u64, left: bool) {
    for keys in clip.animation_channels_mut().1 { split_keyframes(keys, frame, left); }
    clip.shared_keyframes.retain(|&key| if left { key < frame } else { key > frame });
}

fn split_clip_left(original: &Clip, frame: u64) -> Clip {
    let mut left = original.clone();
    split_clip_keys(&mut left, frame, true);
    left
}

pub fn split_clip_right(original: &Clip, frame: u64, right_id: u64) -> Result<Clip, String> {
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
pub fn swapped_index(index: usize, left: usize) -> usize {
    if index == left { left + 1 } else if index == left + 1 { left } else { index }
}

pub fn track(id: u64, name: &str, kind: TrackKind, clips: Vec<Clip>) -> Track {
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
pub fn clip(id: u64, name: impl Into<String>, start_frame: u64, duration_frames: u64, kind: ClipKind) -> Clip {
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
    ymmp_opaque: None,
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
    depth_test: false,
    unlit: false,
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
    projected_z: 0.,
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

pub fn valid_pronunciation_value(value: &str) -> bool {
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
mod tests;
