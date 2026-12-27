use super::{
    ButtonAction, Gallery, INSPECTOR_PADDING, button_click_handler, button_key_handler,
    file_button, restart_playback_from_cursor, schedule_autosave, selected_clip_in_project,
};
use crate::document::{Clip, ClipEffect, ClipKind, DistortionMode, EditCommand, FadeEasing, TransitionSide};
use svvm_core::animation::{FadeMode, InterpolationMode, Keyframe, sample_keys};
use dynamic_aero2_for_gpui::{Palette, ThemeKind, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px, rgba};
use std::rc::Rc;

struct Row {
    effect: ClipEffect,
    enabled: bool,
    remark: String,
    values: Vec<(Entity<TextInput>, Subscription)>,
    initial_values: Vec<f32>,
}

#[derive(Clone, Copy)]
pub(super) enum Target { Clip(TransitionSide), VoiceFace }

impl Target {
    fn stack(self, clip: &Clip) -> &[ClipEffect] {
        match self {
            Self::Clip(side) => clip.effect_stack(side),
            Self::VoiceFace => clip.voice_face.as_ref().map_or(&[], |face| face.effects.as_slice()),
        }
    }

    fn command(self, clip: &Clip, effects: Vec<ClipEffect>) -> EditCommand {
        match self {
            Self::Clip(side) => clip.effect_command(side, effects),
            Self::VoiceFace => crate::document::VoiceFace {
                source: clip.voice_face.as_ref().and_then(|face| face.source.clone()), effects,
            }.edit(clip.id),
        }
    }
}

pub(super) struct Edit {
    clip_id: u64,
    target: Target,
    rows: Vec<Row>,
    pub(super) focus: FocusHandle,
    error: Option<&'static str>,
    audio: bool,
    kind: ClipKind,
    frame: u64,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.rows.iter().flat_map(|row| &row.values).any(|(field, _)| field.read(cx).is_composing())
    }
}

#[derive(Clone, Copy)]
enum Finish { Apply, Cancel }

#[derive(Clone)]
enum RowAction { Add(ClipEffect), Toggle(usize), Duplicate(usize), Remove(usize), Swap(usize, usize), NextFadeEasing(usize), NextFadeMode(usize), NextDistortionMode(usize), NextMosaicShape(usize), NextSkewCenter(usize) }

#[derive(Clone, Copy)]
enum ListAction { Up, Down, Duplicate, Remove, Toggle }

#[derive(Clone, Copy)]
enum EffectFlag { HardBorder, Feather, Invert, KeepBrightness, KeepColor, Center, Absolute, Playing, Paused, FadeIn, FadeOut, OutlineOnly, FixedSize, Colorize, BrushOnly, BackgroundOnly }

fn toggle_flag(effect: &mut ClipEffect, flag: EffectFlag) {
    let value = match (effect.base_mut(), flag) {
        (ClipEffect::GaussianBlur { hard_border, .. } | ClipEffect::AnimatedGaussianBlur { hard_border, .. }, EffectFlag::HardBorder) => hard_border,
        (ClipEffect::ChromaKey { feather, .. }, EffectFlag::Feather) => feather,
        (ClipEffect::ChromaKey { invert, .. }, EffectFlag::Invert) => invert,
        (ClipEffect::Monocolorization { keep_brightness, .. }, EffectFlag::KeepBrightness) => keep_brightness,
        (ClipEffect::Binarization { inverted, .. }, EffectFlag::Invert) => inverted,
        (ClipEffect::Binarization { keep_color, .. }, EffectFlag::KeepColor) => keep_color,
        (ClipEffect::Outline { outline_only, .. }, EffectFlag::OutlineOnly) => outline_only,
        (ClipEffect::Bloom { fixed_size, .. }, EffectFlag::FixedSize) => fixed_size,
        (ClipEffect::Bloom { colorize, .. }, EffectFlag::Colorize) => colorize,
        (ClipEffect::FillForeground { brush_only, .. }, EffectFlag::BrushOnly) => brush_only,
        (ClipEffect::FillBackground { background_only, .. }, EffectFlag::BackgroundOnly) => background_only,
        (ClipEffect::Crop { center, .. }, EffectFlag::Center) => center,
        (ClipEffect::Opacity { absolute, .. } | ClipEffect::AnimatedOpacity { absolute, .. }, EffectFlag::Absolute) => absolute,
        (ClipEffect::PreviewOnly { playing, .. }, EffectFlag::Playing) => playing,
        (ClipEffect::PreviewOnly { paused, .. }, EffectFlag::Paused) => paused,
        (ClipEffect::AudioFade { fade_in, .. }, EffectFlag::FadeIn) => fade_in,
        (ClipEffect::AudioFade { fade_out, .. }, EffectFlag::FadeOut) => fade_out,
        _ => return,
    };
    *value = !*value;
}

fn flags(effect: &ClipEffect, index: usize, clip_id: Option<u64>, palette: Palette, cx: &Context<Gallery>) -> Option<gpui::Div> {
    let toggle = |name, checked, flag| super::inspector_clip_toggle(name, name, checked, palette,
        Rc::new(cx.listener(move |view, _, _, cx| {
            if let Some(id) = clip_id {
                let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == id) else { return };
                let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                toggle_flag(effects[index].configured_mut(), flag);
                apply_effect_list(view, id, effects, cx);
            } else if let Some(edit) = &mut view.effects_edit {
                toggle_flag(&mut edit.rows[index].effect, flag);
                edit.error = None;
                cx.notify();
            }
        })));
    let row = div().flex().flex_wrap();
    Some(match *effect {
        ClipEffect::GaussianBlur { hard_border, .. } | ClipEffect::AnimatedGaussianBlur { hard_border, .. } =>
            row.child(toggle("境界を固定", hard_border, EffectFlag::HardBorder)),
        ClipEffect::ChromaKey { feather, invert, .. } => row
            .child(toggle("境界をぼかす", feather, EffectFlag::Feather)).child(toggle("反転", invert, EffectFlag::Invert)),
        ClipEffect::Monocolorization { keep_brightness, .. } =>
            row.child(toggle("明るさを維持", keep_brightness, EffectFlag::KeepBrightness)),
        ClipEffect::Binarization { inverted, keep_color, .. } => row
            .child(toggle("反転", inverted, EffectFlag::Invert)).child(toggle("色を保持", keep_color, EffectFlag::KeepColor)),
        ClipEffect::Outline { outline_only, .. } => row.child(toggle("縁取りのみ", outline_only, EffectFlag::OutlineOnly)),
        ClipEffect::Bloom { fixed_size, colorize, .. } => row
            .child(toggle("サイズを固定", fixed_size, EffectFlag::FixedSize))
            .child(toggle("光に着色", colorize, EffectFlag::Colorize)),
        ClipEffect::FillForeground { brush_only, .. } => row.child(toggle("ブラシのみ", brush_only, EffectFlag::BrushOnly)),
        ClipEffect::FillBackground { background_only, .. } => row.child(toggle("背景のみ", background_only, EffectFlag::BackgroundOnly)),
        ClipEffect::Crop { center, .. } => row.child(toggle("中心位置を変更", center, EffectFlag::Center)),
        ClipEffect::Opacity { absolute, .. } | ClipEffect::AnimatedOpacity { absolute, .. } =>
            row.child(toggle("絶対", absolute, EffectFlag::Absolute)),
        ClipEffect::PreviewOnly { playing, paused } => row
            .child(toggle("再生中", playing, EffectFlag::Playing)).child(toggle("停止中", paused, EffectFlag::Paused)),
        ClipEffect::AudioFade { fade_in, fade_out, .. } => row
            .child(toggle("フェードイン", fade_in, EffectFlag::FadeIn)).child(toggle("フェードアウト", fade_out, EffectFlag::FadeOut)),
        _ => return None,
    })
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    finish(view, Finish::Cancel, window, cx);
}

fn numeric_values(effect: &ClipEffect) -> Vec<f32> {
    match effect.base() {
        ClipEffect::Standard(data) => data.values.clone(),
        ClipEffect::Posterize { red, green, blue } => vec![*red, *green, *blue],
        ClipEffect::Binarization { threshold, .. } => vec![*threshold],
        ClipEffect::Bloom { strength, threshold, blur, .. } => vec![*strength, *threshold, *blur],
        ClipEffect::Shadow { x, y, opacity, blur, .. } => vec![*x, *y, *opacity, *blur],
        ClipEffect::Outline { thickness, opacity, x, y, .. } => vec![*thickness, *opacity, *x, *y],
        ClipEffect::BitCrusher { strength, bits } => vec![*strength, *bits as f32],
        ClipEffect::Distortion { strength, input_db, output_db, .. } => vec![*strength, *input_db, *output_db],
        ClipEffect::Compressor { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db }
        | ClipEffect::Limiter { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db } =>
            vec![*ratio, *threshold_db, *makeup_gain_db, *attack, *release, *min_amplitude_db],
        ClipEffect::Tremolo { strength, hz, depth, index } => vec![*strength, *hz, *depth, *index],
        ClipEffect::Vibrato { strength, hz, width_ms } => vec![*strength, *hz, *width_ms],
        ClipEffect::AudioFade { seconds, volume, .. } => vec![*seconds, *volume],
        ClipEffect::Volume { percent } | ClipEffect::Opacity { percent, .. } => vec![*percent],
        ClipEffect::ChromaticAberration { strength } => vec![*strength],
        ClipEffect::FillForeground { opacity, .. } => vec![*opacity],
        ClipEffect::FillBackground { opacity, round, left, right, top, bottom, .. } =>
            vec![*opacity, *round, *left, *right, *top, *bottom],
        ClipEffect::Exposure { percent } => vec![*percent],
        ClipEffect::Sepia { strength, intensity } => vec![*strength, *intensity],
        ClipEffect::Blur { sigma } => vec![*sigma],
        ClipEffect::Gain { db } => vec![*db],
        ClipEffect::LowPass { hz, q } | ClipEffect::HighPass { hz, q }
        | ClipEffect::BandPass { hz, q } | ClipEffect::Notch { hz, q } => vec![*hz, *q],
        ClipEffect::Peak { hz, q, db } | ClipEffect::LowShelf { hz, q, db }
        | ClipEffect::HighShelf { hz, q, db } => vec![*hz, *q, *db],
        ClipEffect::Brightness { amount }
        | ClipEffect::Saturation { amount }
        | ClipEffect::Pan { amount } => vec![*amount],
        ClipEffect::Monaural { ratio } => vec![*ratio],
        ClipEffect::Delay { strength, delay_ms, feedback } => vec![*strength, *delay_ms, *feedback],
        ClipEffect::GaussianBlur { blur, .. } => vec![*blur],
        ClipEffect::ChromaKey { tolerance, .. } => vec![*tolerance],
        ClipEffect::Monocolorization { strength, .. } => vec![*strength],
        ClipEffect::FadeIn { seconds } | ClipEffect::FadeOut { seconds } => vec![*seconds],
        ClipEffect::Gamma { gamma, red, green, blue } => vec![*gamma, *red, *green, *blue],
        ClipEffect::Sharpen { sharpness, threshold } => vec![*sharpness, *threshold],
        ClipEffect::Mosaic { size, .. } => vec![*size],
        ClipEffect::RoundCorner { radius, blur } => vec![*radius, *blur],
        ClipEffect::LinearTransfer { slope, intercept } => slope.iter().chain(intercept).copied().collect(),
        ClipEffect::Crop { left, right, top, bottom, .. }
        | ClipEffect::Margin { left, right, top, bottom } => vec![*left, *right, *top, *bottom],
        ClipEffect::Skew { angle_x, angle_y, center_x, center_y, .. } => vec![*angle_x, *angle_y, *center_x, *center_y],
        _ => Vec::new(),
    }
}

fn check_values(effect: &ClipEffect, values: &[f32]) -> Result<(), &'static str> {
    match effect {
        ClipEffect::BitCrusher { .. } if !(1.0..=32.0).contains(&values[1]) || values[1].fract() != 0.0 =>
            Err("ビット深度は 1 から 32 までの整数で入力してください。"),
        ClipEffect::Skew { .. } if values.iter().any(|v| !(-100_000.0..=100_000.0).contains(v)) =>
            Err("傾きと中心位置は -100000 から 100000 の数値で入力してください。"),
        ClipEffect::Crop { .. } | ClipEffect::Margin { .. } if values.iter().any(|v| !(0.0..=100_000.0).contains(v)) =>
            Err("余白・切り抜き量は 0 から 100000 までの数値で入力してください。"),
        _ => Ok(()),
    }
}

pub(super) fn change_value(clip: &Clip, side: TransitionSide, index: usize, parameter: usize, value: f32, frame: u64) -> Result<EditCommand, &'static str> {
    let mut effects = clip.effect_stack(side).clone();
    let effect = effects[index].configured_mut();
    if matches!(effect.base(), ClipEffect::Blur { .. } | ClipEffect::GaussianBlur { .. } | ClipEffect::AnimatedGaussianBlur { .. })
        && !(0.0..=250.0).contains(&value)
    {
        return Err("ぼかし量は 0 から 250 の数値で入力してください。");
    }
    set_parameter(effect, parameter, value, frame.clamp(clip.start_frame, clip.start_frame + clip.duration_frames))?;
    if !effect.validate() || (!effect.is_audio() && !effect.supports_visual_kind(clip.kind)) {
        return Err("エフェクトの値が設定範囲外です");
    }
    Ok(clip.effect_command(side, effects))
}

pub(super) fn set_parameter(effect: &mut ClipEffect, parameter: usize, value: f32, frame: u64) -> Result<(), &'static str> {
    let keys = effect.channel(parameter);
    if keys.is_empty() {
        let mut values = numeric_values(effect.base());
        *values.get_mut(parameter).ok_or("対象の値がありません")? = value;
        check_values(effect.base(), &values)?;
        set_numeric_values(effect.base_mut(), &values);
    } else {
        if keys[0].interpolation.ignores_markers() && !keys.iter().any(|key| key.frame == frame) {
            return Err("前／次で端のキーに移動して値を変更してください");
        }
        effect.set_channel_key(parameter, frame, value);
    }
    Ok(())
}

pub(super) fn current_value(effect: &ClipEffect, parameter: usize, frame: u64) -> Option<f32> {
    let values = values_at(effect, frame);
    values.get(parameter).copied()
}

fn values_at(effect: &ClipEffect, frame: u64) -> Vec<f32> {
    let mut values = match effect.base() {
        ClipEffect::AnimatedOpacity { .. } | ClipEffect::AnimatedGaussianBlur { .. } => vec![effect.channel(0)[0].value],
        _ => numeric_values(effect),
    };
    for (parameter, value) in values.iter_mut().enumerate() {
        let keys = effect.channel(parameter);
        if !keys.is_empty() {
            let (min, max) = effect.channel_range(parameter).unwrap();
            *value = keys.iter().find(|key| key.frame == frame).map_or_else(
                || sample_keys(keys, frame).clamp(min, max), |key| key.value);
        }
    }
    values
}

fn set_numeric_values(effect: &mut ClipEffect, values: &[f32]) {
    match effect {
        ClipEffect::Standard(data) => data.values.copy_from_slice(values),
        ClipEffect::BitCrusher { strength, bits } => {
            *strength = values[0];
            *bits = values[1] as u8;
        }
        ClipEffect::Distortion { strength, input_db, output_db, .. } => {
            *strength = values[0];
            *input_db = values[1];
            *output_db = values[2];
        }
        ClipEffect::Compressor { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db }
        | ClipEffect::Limiter { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db } => {
            *ratio = values[0];
            *threshold_db = values[1];
            *makeup_gain_db = values[2];
            *attack = values[3];
            *release = values[4];
            *min_amplitude_db = values[5];
        }
        ClipEffect::Volume { percent } | ClipEffect::Opacity { percent, .. } => *percent = values[0],
        ClipEffect::ChromaticAberration { strength } => *strength = values[0],
        ClipEffect::FillForeground { opacity, .. } => *opacity = values[0],
        ClipEffect::FillBackground { opacity, round, left, right, top, bottom, .. } =>
            (*opacity, *round, *left, *right, *top, *bottom) = (values[0], values[1], values[2], values[3], values[4], values[5]),
        ClipEffect::Exposure { percent } => *percent = values[0],
        ClipEffect::Sepia { strength, intensity } => {
            *strength = values[0];
            *intensity = values[1];
        }
        ClipEffect::Blur { sigma } => *sigma = values[0],
        ClipEffect::Gain { db } => *db = values[0],
        ClipEffect::LowPass { hz, q } | ClipEffect::HighPass { hz, q }
        | ClipEffect::BandPass { hz, q } | ClipEffect::Notch { hz, q } => {
            *hz = values[0];
            *q = values[1];
        }
        ClipEffect::Peak { hz, q, db } | ClipEffect::LowShelf { hz, q, db }
        | ClipEffect::HighShelf { hz, q, db } => {
            *hz = values[0];
            *q = values[1];
            *db = values[2];
        }
        ClipEffect::Brightness { amount }
        | ClipEffect::Saturation { amount }
        | ClipEffect::Pan { amount } => *amount = values[0],
        ClipEffect::Monaural { ratio } => *ratio = values[0],
        ClipEffect::Delay { strength, delay_ms, feedback } => {
            *strength = values[0];
            *delay_ms = values[1];
            *feedback = values[2];
        }
        ClipEffect::GaussianBlur { blur, .. } => *blur = values[0],
        ClipEffect::ChromaKey { tolerance, .. } => *tolerance = values[0],
        ClipEffect::Monocolorization { strength, .. } => *strength = values[0],
        ClipEffect::Tremolo { strength, hz, depth, index } => {
            *strength = values[0];
            *hz = values[1];
            *depth = values[2];
            *index = values[3];
        }
        ClipEffect::Vibrato { strength, hz, width_ms } => {
            *strength = values[0];
            *hz = values[1];
            *width_ms = values[2];
        }
        ClipEffect::FadeIn { seconds } | ClipEffect::FadeOut { seconds } => *seconds = values[0],
        ClipEffect::AudioFade { seconds, volume, .. } => {
            *seconds = values[0];
            *volume = values[1];
        }
        ClipEffect::Posterize { red, green, blue } => {
            [red, green, blue].into_iter().zip(values).for_each(|(target, value)| *target = *value);
        }
        ClipEffect::Binarization { threshold, .. } => *threshold = values[0],
        ClipEffect::Bloom { strength, threshold, blur, .. } => (*strength, *threshold, *blur) = (values[0], values[1], values[2]),
        ClipEffect::Shadow { x, y, opacity, blur, .. } => {
            (*x, *y, *opacity, *blur) = (values[0], values[1], values[2], values[3]);
        }
        ClipEffect::Outline { thickness, opacity, x, y, .. } =>
            (*thickness, *opacity, *x, *y) = (values[0], values[1], values[2], values[3]),
        ClipEffect::Gamma { gamma, red, green, blue } => {
            [gamma, red, green, blue].into_iter().zip(values).for_each(|(target, value)| *target = *value);
        }
        ClipEffect::Sharpen { sharpness, threshold } => {
            *sharpness = values[0];
            *threshold = values[1];
        }
        ClipEffect::Mosaic { size, .. } => *size = values[0],
        ClipEffect::RoundCorner { radius, blur } => {
            *radius = values[0];
            *blur = values[1];
        }
        ClipEffect::LinearTransfer { slope, intercept } => {
            slope.copy_from_slice(&values[..4]);
            intercept.copy_from_slice(&values[4..8]);
        }
        ClipEffect::Crop { left, right, top, bottom, .. }
        | ClipEffect::Margin { left, right, top, bottom } => {
            (*left, *right, *top, *bottom) = (values[0], values[1], values[2], values[3]);
        }
        ClipEffect::Skew { angle_x, angle_y, center_x, center_y, .. } => {
            (*angle_x, *angle_y, *center_x, *center_y) = (values[0], values[1], values[2], values[3]);
        }
        _ => {}
    }
}

pub(super) fn color(effect: &ClipEffect) -> Option<u32> {
    if let ClipEffect::Standard(data) = effect.base() { return data.color; }
    match *effect.base() {
        ClipEffect::Tint { color_argb } | ClipEffect::ChromaKey { color_argb, .. }
        | ClipEffect::Monocolorization { color_argb, .. } | ClipEffect::Shadow { color_argb, .. } | ClipEffect::Bloom { color_argb, .. }
        | ClipEffect::Outline { color_argb, .. } | ClipEffect::FillForeground { color_argb, .. }
        | ClipEffect::FillBackground { color_argb, .. } => Some(color_argb),
        _ => None,
    }
}

pub(super) fn set_color(effect: &mut ClipEffect, value: u32) {
    match effect.base_mut() {
        ClipEffect::Standard(data) => data.color = Some(value),
        ClipEffect::Tint { color_argb } | ClipEffect::ChromaKey { color_argb, .. }
        | ClipEffect::Monocolorization { color_argb, .. } | ClipEffect::Shadow { color_argb, .. } | ClipEffect::Bloom { color_argb, .. }
        | ClipEffect::Outline { color_argb, .. } | ClipEffect::FillForeground { color_argb, .. }
        | ClipEffect::FillBackground { color_argb, .. } => *color_argb = value,
        _ => unreachable!("effect without a color field"),
    }
}

fn make_row(effect: ClipEffect, theme: ThemeKind, frame: u64, window: &mut Window, cx: &mut Context<Gallery>) -> Row {
    let (effect, enabled, remark) = match effect {
        ClipEffect::Configured { effect, enabled, remark } => (*effect, enabled, remark),
        effect => (effect, true, String::new()),
    };
    let color = color(&effect).map(|argb| format!("#{argb:08X}"));
    let initial_values = values_at(&effect, frame);
    let extras = match effect.base() {
        ClipEffect::Standard(data) => [data.color2.map(|n|format!("#{n:08X}")), data.entry.spec.text.filter(|_| data.mesh_size.is_none()).map(|_|data.text.clone())],
        _ => [None,None],
    };
    let values = color.into_iter().chain(initial_values.iter().map(|value| value.to_string()))
        .chain(extras.into_iter().flatten()).map(|value| {
        let input = cx.new(|cx| TextInput::new(value, theme, cx));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            TextInputEvent::Submit => finish(view, Finish::Apply, window, cx),
            TextInputEvent::Cancel => cancel(view, window, cx),
        });
        (input, subscription)
    }).collect();
    Row { effect, enabled, remark, values, initial_values }
}

pub(super) fn remark(view: &Gallery, index: usize) -> Option<&str> {
    Some(view.effects_edit.as_ref()?.rows.get(index)?.remark.as_str())
}

pub(super) fn set_remark(view: &mut Gallery, index: usize, remark: String) {
    if let Some(row) = view.effects_edit.as_mut().and_then(|edit| edit.rows.get_mut(index)) {
        row.remark = remark;
    }
}

pub(super) fn open(view: &mut Gallery, target: Target, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("effects")) { return; }
    if !view.packages.enabled("effects") {
        view.status = "プラグイン管理で effects を有効にしてください";
        cx.notify();
        return;
    }
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    let (audio, kind) = match target {
        Target::Clip(_) => (clip.supports_audio_effects(), clip.kind),
        Target::VoiceFace if clip.voice.is_some() && !clip.preview_locked => (false, ClipKind::Image),
        Target::VoiceFace => return,
    };
    let clip_id = clip.id;
    let frame = view.project.current_frame.clamp(clip.start_frame, clip.start_frame + clip.duration_frames);
    let rows = target.stack(clip).iter().cloned().map(|effect| make_row(effect, view.theme, frame, window, cx)).collect::<Vec<_>>();
    let has_field = rows.iter().find_map(|row| row.values.first()).map(|(field, _)| field.read(cx).focus_handle(cx));
    let focus = cx.focus_handle();
    if let Some(field) = has_field { window.focus(&field); } else { window.focus(&focus); }
    view.effects_edit = Some(Edit { clip_id, target, rows, focus, error: None, audio, kind, frame });
    view.editing = None;
    view.dialogue_menu_open = false;
    cx.notify();
}

fn finish(view: &mut Gallery, action: Finish, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.effects_edit else { return };
    if matches!(action, Finish::Cancel) {
        view.effects_edit = None;
        window.focus(&view.focus_handle);
        cx.notify();
        return;
    }
    if edit.is_composing(cx) { return; }
    let mut effects = Vec::with_capacity(edit.rows.len());
    for row in &edit.rows {
        let mut effect = row.effect.clone();
        let mut fields = row.values.iter();
        if color(&effect).is_some() {
            let field = fields.next().expect("color field").0.read(cx);
            let Some(color) = crate::ymmp::parse_argb_hex(field.text().trim()) else {
                edit.error = Some("色は #RRGGBB または #AARRGGBB で入力してください。");
                cx.notify();
                return;
            };
            set_color(&mut effect, color);
        }
        let values = fields.by_ref().take(row.initial_values.len())
            .map(|(field, _)| crate::input_number(field.read(cx).text()).unwrap_or(f32::NAN)).collect::<Vec<_>>();
        if let ClipEffect::Standard(data) = effect.base_mut() {
            if data.color2.is_some() {
                let Some(color) = crate::ymmp::parse_argb_hex(fields.next().unwrap().0.read(cx).text().trim()) else {
                    edit.error = Some("終了色は #RRGGBB または #AARRGGBB で入力してください。");
                    cx.notify();
                    return;
                };
                data.color2 = Some(color);
            }
            if data.entry.spec.text.is_some() && data.mesh_size.is_none() { data.text = fields.next().unwrap().0.read(cx).text().to_owned(); }
        }
        if let Err(error) = check_values(&effect, &values) {
            edit.error = Some(error);
            cx.notify();
            return;
        }
        if effect.keys().is_empty() {
            set_numeric_values(&mut effect, &values);
        } else {
            for (parameter, value) in values.into_iter().enumerate() {
                if row.initial_values[parameter] != value
                    && let Err(error) = set_parameter(&mut effect, parameter, value, edit.frame)
                {
                    edit.error = Some(error);
                    cx.notify();
                    return;
                }
            }
        }
        if !effect.validate() {
            edit.error = Some(match &effect {
                ClipEffect::AudioFade { .. } => "秒は 0 から 100000、終了音量は 0 から 10000% の数値で入力してください。",
                ClipEffect::Posterize { .. } => "減色の赤・緑・青チャンネルは 2 から 16 の数値で入力してください。",
                ClipEffect::Binarization { .. } => "二値化のしきい値は 0 から 100% の数値で入力してください。",
                ClipEffect::Gamma { .. } => "ガンマ値と RGB 各チャンネルは 0.01 から 10 の数値で入力してください。",
                ClipEffect::Sharpen { .. } => "シャープネスは 0 から 10、しきい値は 0 から 100% の数値で入力してください。",
                ClipEffect::Mosaic { .. } => "モザイクのサイズは 0 から 2000 の数値で入力してください。",
                ClipEffect::RoundCorner { .. } => "角丸めの半径は 0 から 250 px、ぼかしは 0 から 100% の数値で入力してください。",
                ClipEffect::Blur { .. } | ClipEffect::GaussianBlur { .. } => "ぼかし量は 0 から 250 の数値で入力してください。",
                ClipEffect::Opacity { .. } => "不透明度は 0 から 100% の数値で入力してください。",
                ClipEffect::Outline { .. } => "縁取りの太さは 0–500 px、不透明度は 0–100%、X・Y は ±100000 px の数値で入力してください。",
                ClipEffect::Shadow { .. } => "影の位置は ±100000 px、不透明度は 0–100%、ぼかしは 0–250 px で入力してください。",
                ClipEffect::BitCrusher { .. } => "強さは 0–100%、ビット深度は 1–32 の整数で入力してください。",
                ClipEffect::Distortion { .. } => "強さは 0–100%、入力・出力ゲインは -60 から 60 dB で入力してください。",
                ClipEffect::Gain { .. } => "ゲインは -60 から 60 dB の数値で入力してください。",
                ClipEffect::LowPass { .. } | ClipEffect::HighPass { .. }
                | ClipEffect::BandPass { .. } | ClipEffect::Notch { .. } => "周波数は 0 より大きく 24000 Hz 未満、Q は 0.001 から 1000 までで入力してください。",
                ClipEffect::Peak { .. } => "周波数は 0 より大きく 24000 Hz 未満、Q は 0.001 から 1000、ゲインは -60 から 60 dB で入力してください。",
                ClipEffect::LowShelf { .. } | ClipEffect::HighShelf { .. } => "シェルフフィルターは周波数 0 より大きく 24000 Hz 未満、Q 0.001–1000、ゲイン 0–60 dB の範囲で、安定する Q/ゲインの組み合わせを入力してください。",
                ClipEffect::Brightness { .. } => "明るさは -1 から 1 の数値で入力してください。",
                ClipEffect::Saturation { .. } => "彩度は -1 から 1 の数値で入力してください。",
                ClipEffect::Pan { .. } => "左右バランスは -1 から 1 の数値で入力してください（負の値は左、正の値は右）。",
                ClipEffect::Tremolo { .. } => "トレモロの強さ・深さは 0 から 100%、周波数は 0 から 192000 Hz、変調指数は 0 から 10 の数値で入力してください。",
                _ => "エフェクトを適用できませんでした。",
            });
            cx.notify();
            return;
        }
        effects.push(effect.with_options(row.enabled, row.remark.clone()));
    }
    let clip_id = edit.clip_id;
    let Some(clip) = view.project.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == clip_id) else { return };
    let old = edit.target.stack(clip);
    if old != effects {
        let audio_changed = audio_effects(old).ne(audio_effects(&effects));
        let command = edit.target.command(clip, effects);
        if view.history.execute(&mut view.project, command).is_err() {
            edit.error = Some("エフェクトを適用できませんでした。");
            cx.notify();
            return;
        }
        view.status = "エフェクトを適用しました";
        schedule_autosave(view, cx);
        if audio_changed { restart_playback_from_cursor(view, cx); }
    }
    view.effects_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn row_action(view: &mut Gallery, action: RowAction, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.effects_edit else { return };
    match action {
        RowAction::Add(effect) => edit.rows.push(make_row(effect, view.theme, edit.frame, window, cx)),
        RowAction::Toggle(i) => edit.rows[i].enabled = !edit.rows[i].enabled,
        RowAction::Duplicate(i) => {
            let source = &edit.rows[i];
            let effect = source.effect.clone().with_options(source.enabled, source.remark.clone());
            let values = source.values.iter().map(|(field, _)| field.read(cx).text().to_owned()).collect::<Vec<_>>();
            let duplicate = make_row(effect, view.theme, edit.frame, window, cx);
            for ((field, _), value) in duplicate.values.iter().zip(values) {
                field.update(cx, |field, cx| field.set_text(value, cx));
            }
            edit.rows.insert(i + 1, duplicate);
        }
        RowAction::Remove(i) => { edit.rows.remove(i); }
        RowAction::Swap(i, j) => edit.rows.swap(i, j),

        RowAction::NextFadeEasing(index) => {
            let ClipEffect::AudioFade { easing, .. } = &mut edit.rows[index].effect else { return };
            *easing = match easing {
                FadeEasing::Linear => FadeEasing::Sine,
                FadeEasing::Sine => FadeEasing::Quad,
                FadeEasing::Quad => FadeEasing::Cubic,
                FadeEasing::Cubic => FadeEasing::Quart,
                FadeEasing::Quart => FadeEasing::Quint,
                FadeEasing::Quint => FadeEasing::Expo,
                FadeEasing::Expo => FadeEasing::Circ,
                FadeEasing::Circ => FadeEasing::Back,
                FadeEasing::Back => FadeEasing::Elastic,
                FadeEasing::Elastic => FadeEasing::Bounce,
                FadeEasing::Bounce => FadeEasing::Jump,
                FadeEasing::Jump => FadeEasing::Linear,
            };
        }
        RowAction::NextFadeMode(index) => {
            let ClipEffect::AudioFade { mode, .. } = &mut edit.rows[index].effect else { return };
            *mode = match mode {
                FadeMode::In => FadeMode::Out,
                FadeMode::Out => FadeMode::InOut,
                FadeMode::InOut => FadeMode::OutIn,
                FadeMode::OutIn => FadeMode::In,
            };
        }
        RowAction::NextDistortionMode(index) => {
            let ClipEffect::Distortion { mode, .. } = &mut edit.rows[index].effect else { return };
            *mode = match mode {
                DistortionMode::SoftClipping => DistortionMode::HardClipping,
                DistortionMode::HardClipping => DistortionMode::Exponential,
                DistortionMode::Exponential => DistortionMode::FullWaveRectify,
                DistortionMode::FullWaveRectify => DistortionMode::HalfWaveRectify,
                DistortionMode::HalfWaveRectify => DistortionMode::SoftClipping,
            };
        }
        RowAction::NextMosaicShape(index) => {
            let ClipEffect::Mosaic { shape, .. } = edit.rows[index].effect.base_mut() else { return };
            *shape = shape.next();
        }
        RowAction::NextSkewCenter(index) => {
            let ClipEffect::Skew { center, .. } = edit.rows[index].effect.base_mut() else { return };
            *center = center.next();
        }
    }
    edit.error = None;
    cx.notify();
}

fn action_button(label: &'static str, id: &'static str, palette: Palette, cx: &mut Context<Gallery>, action: RowAction, enabled: bool) -> gpui::Stateful<gpui::Div> {
    controls::button_with_state(id, label, palette.theme(), controls::ButtonState { enabled, ..Default::default() })
        .when(enabled, |button| {
            let callback: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| row_action(view, action.clone(), window, cx)));
            button.focusable().tab_stop(true)
                .on_click(button_click_handler(callback.clone())).on_key_down(button_key_handler(callback))
        })
}

const VISUAL_EFFECTS: &[(&str, ClipEffect)] = &[
        ("白黒を追加", ClipEffect::Grayscale),
        ("セピアを追加", ClipEffect::Sepia { strength: 100., intensity: 0.5 }),
        ("反転を追加", ClipEffect::Invert),
        ("左右反転を追加", ClipEffect::FlipHorizontal),
        ("上下反転を追加", ClipEffect::FlipVertical),
        ("上下左右反転を追加", ClipEffect::Flip { horizontal: true, vertical: true }),
        ("不透明度を追加", ClipEffect::Opacity { percent: 100.0, absolute: false }),
        ("露出を追加", ClipEffect::Exposure { percent: 0.0 }),
        ("線形変換（RGBA）を追加", ClipEffect::LinearTransfer { slope: [100.0; 4], intercept: [0.0; 4] }),
        ("ぼかしを追加", ClipEffect::Blur { sigma: 1.0 }),
        ("色収差を追加", ClipEffect::ChromaticAberration { strength: 1. }),
        ("前景塗りつぶしを追加", ClipEffect::FillForeground { color_argb: u32::MAX, opacity: 100., brush_only: false }),
        ("背景塗りつぶしを追加", ClipEffect::FillBackground {
            color_argb: u32::MAX, opacity: 100., round: 0., left: 0., right: 0., top: 0., bottom: 0., background_only: false,
        }),
        ("モザイクを追加", ClipEffect::Mosaic { size: 10.0, shape: crate::document::MosaicShape::Rectangle }),
        ("角丸めを追加", ClipEffect::RoundCorner { radius: 10.0, blur: 1.0 }),
        ("明るさを追加", ClipEffect::Brightness { amount: 0.0 }),
        ("彩度を追加", ClipEffect::Saturation { amount: 0.0 }),
        ("ガンマ補正を追加", ClipEffect::Gamma { gamma: 1.0, red: 1.0, green: 1.0, blue: 1.0 }),
        ("色味調整を追加", ClipEffect::Tint { color_argb: 0xffff_ffff }),
        ("縁取りを追加", ClipEffect::Outline { color_argb: u32::MAX, thickness: 3., opacity: 100., x: 0., y: 0., outline_only: false }),
        ("影を追加", ClipEffect::Shadow { color_argb: u32::MAX, x: 0., y: 0., opacity: 50., blur: 3. }),
        ("発光を追加", ClipEffect::Bloom { strength: 100., threshold: 50., blur: 50., fixed_size: false, colorize: false, color_argb: u32::MAX }),
        ("ぼかし（ガウス）を追加", ClipEffect::GaussianBlur { blur: 10.0, hard_border: false }),
        ("クロマキーを追加", ClipEffect::ChromaKey { color_argb: 0xffff_ffff, tolerance: 10.0, feather: false, invert: false }),
        ("単色化を追加", ClipEffect::Monocolorization { color_argb: 0xffff_ffff, strength: 100.0, keep_brightness: true }),
        ("減色を追加", ClipEffect::Posterize { red: 4.0, green: 4.0, blue: 4.0 }),
        ("二値化を追加", ClipEffect::Binarization { threshold: 50.0, inverted: false, keep_color: false }),
        ("シャープ化を追加", ClipEffect::Sharpen { sharpness: 1.0, threshold: 0.0 }),
        ("余白を追加", ClipEffect::Margin { left: 0., right: 0., top: 0., bottom: 0. }),
        ("傾斜変形を追加", ClipEffect::Skew { angle_x: 0., angle_y: 0., center: crate::document::SkewCenter::Center, center_x: 0., center_y: 0. }),
        ("クリッピング（切り抜き）を追加", ClipEffect::Crop { left: 0., right: 0., top: 0., bottom: 0., center: true }),
        ("プレビュー時にのみ表示を追加", ClipEffect::PreviewOnly { playing: true, paused: false }),
];

pub(super) fn builtin_effects() -> impl Iterator<Item = &'static ClipEffect> {
    VISUAL_EFFECTS.iter().chain(AUDIO_EFFECTS).map(|(_, effect)| effect)
}

pub(super) fn effect_named(name: &str, audio: bool) -> Option<ClipEffect> {
    let choices = if audio { AUDIO_EFFECTS } else { VISUAL_EFFECTS };
    choices.iter().chain(crate::standard::catalog(audio)).find(|(_, effect)| label(effect) == name
        || matches!(effect,ClipEffect::Standard(data) if data.entry.name == name))
        .map(|(_, effect)| effect.clone())
}
pub(super) fn label(effect: &ClipEffect) -> &'static str {
    match effect {
        ClipEffect::Standard(data) => data.entry.spec.label,
        ClipEffect::Configured { effect, .. } | ClipEffect::Animated { effect, .. } => label(effect),
        ClipEffect::Grayscale => "白黒", ClipEffect::Invert => "反転",
        ClipEffect::FlipHorizontal => "左右反転", ClipEffect::FlipVertical => "上下反転",
        ClipEffect::Flip { horizontal, vertical } => match (*horizontal, *vertical) {
            (true, true) => "上下左右反転",
            (true, false) => "左右反転",
            (false, true) => "上下反転",
            (false, false) => "反転（軸なし）",
        },
        ClipEffect::Blur { .. } => "ぼかし", ClipEffect::Gain { .. } => "ゲイン",
        ClipEffect::Mosaic { .. } => "モザイク", ClipEffect::RoundCorner { .. } => "角丸め",
        ClipEffect::LowPass { .. } => "ローパスフィルター",
        ClipEffect::HighPass { .. } => "ハイパスフィルター",
        ClipEffect::BandPass { .. } => "バンドパスフィルター",
        ClipEffect::Peak { .. } => "ピークフィルター",
        ClipEffect::LowShelf { .. } => "ローシェルフフィルター",
        ClipEffect::HighShelf { .. } => "ハイシェルフフィルター",
        ClipEffect::Notch { .. } => "ノッチフィルター",
        ClipEffect::Volume { .. } => "音量", ClipEffect::Opacity { .. } | ClipEffect::AnimatedOpacity { .. } => "不透明度",
        ClipEffect::ChromaticAberration { .. } => "色収差",
        ClipEffect::FillForeground { .. } => "前景塗りつぶし",
        ClipEffect::FillBackground { .. } => "背景塗りつぶし",
        ClipEffect::Exposure { .. } => "露出",
        ClipEffect::Sepia { .. } => "セピア",
        ClipEffect::LinearTransfer { .. } => "線形変換（RGBA）",
        ClipEffect::Brightness { .. } => "明るさ", ClipEffect::Saturation { .. } => "彩度",
        ClipEffect::Pan { .. } => "左右バランス", ClipEffect::FadeIn { .. } => "フェードイン",
        ClipEffect::FadeOut { .. } => "フェードアウト",
        ClipEffect::AudioFade { .. } => "音量フェード",
        ClipEffect::BitCrusher { .. } => "ビットクラッシャー",
        ClipEffect::Distortion { .. } => "ディストーション",
        ClipEffect::Compressor { .. } => "コンプレッサー",
        ClipEffect::Limiter { .. } => "リミッター",
        ClipEffect::Vibrato { .. } => "ビブラート",
        ClipEffect::Tint { .. } => "色味調整",
        ClipEffect::Outline { .. } => "縁取り",
        ClipEffect::Shadow { .. } => "影",
        ClipEffect::Bloom { .. } => "発光",
        ClipEffect::Monaural { .. } => "モノラル化",
        ClipEffect::Delay { .. } => "ディレイ",
        ClipEffect::GaussianBlur { .. } | ClipEffect::AnimatedGaussianBlur { .. } => "ぼかし（ガウス）",
        ClipEffect::ChromaKey { .. } => "クロマキー",
        ClipEffect::Monocolorization { .. } => "単色化",
        ClipEffect::Tremolo { .. } => "トレモロ",
        ClipEffect::Posterize { .. } => "減色",
        ClipEffect::Binarization { .. } => "二値化",
        ClipEffect::Gamma { .. } => "ガンマ補正", ClipEffect::Sharpen { .. } => "シャープ化",
        ClipEffect::Crop { .. } => "クリッピング（切り抜き）",
        ClipEffect::Margin { .. } => "余白",
        ClipEffect::Skew { .. } => "傾斜変形",
        ClipEffect::PreviewOnly { .. } => "プレビュー時にのみ表示",
    }

}
fn easing_button_label(easing: FadeEasing) -> &'static str {
    match easing {
        FadeEasing::Linear => "イージング: linear",
        FadeEasing::Sine => "イージング: sine",
        FadeEasing::Quad => "イージング: quad",
        FadeEasing::Cubic => "イージング: cubic",
        FadeEasing::Quart => "イージング: quart",
        FadeEasing::Quint => "イージング: quint",
        FadeEasing::Expo => "イージング: expo",
        FadeEasing::Circ => "イージング: circ",
        FadeEasing::Back => "イージング: back",
        FadeEasing::Elastic => "イージング: elastic",
        FadeEasing::Bounce => "イージング: bounce",
        FadeEasing::Jump => "イージング: jump",
    }
}

fn mode_button_label(mode: FadeMode) -> &'static str {
    match mode {
        FadeMode::In => "モード: in",
        FadeMode::Out => "モード: out",
        FadeMode::InOut => "モード: in_out",
        FadeMode::OutIn => "モード: out_in",
    }
}
fn distortion_mode_button_label(mode: DistortionMode) -> &'static str {
    match mode {
        DistortionMode::SoftClipping => "方式: ソフトクリッピング",
        DistortionMode::HardClipping => "方式: ハードクリッピング",
        DistortionMode::Exponential => "方式: 指数",
        DistortionMode::FullWaveRectify => "方式: 全波整流",
        DistortionMode::HalfWaveRectify => "方式: 半波整流",
    }
}
pub(super) fn effect_animation_mode(clip: &Clip, side: TransitionSide, index: usize, parameter: usize, frame: u64, mode: Option<InterpolationMode>) -> Vec<ClipEffect> {
    let mut effects = clip.effect_stack(side).clone();
    let effect = &mut effects[index];
    let Some((min, max)) = effect.channel_range(parameter) else { return effects };
    let keys = effect.channel(parameter);
    match mode {
        Some(interpolation) if keys.is_empty() => {
            let value = numeric_values(effect.base())[parameter];
            effect.set_channel(parameter, [clip.start_frame, clip.start_frame + clip.duration_frames]
                .map(|frame| Keyframe { frame, value, interpolation }).into());
        }
        Some(mode) => for key in &mut effect.channels_mut()[parameter] { key.interpolation = mode; },
        None if !keys.is_empty() => {
            let frame = frame.clamp(clip.start_frame, clip.start_frame + clip.duration_frames);
            effect.freeze_channel(parameter, sample_keys(keys, frame).clamp(min, max));
        }
        None => {}
    }
    effects
}

fn motion_pair(clip: &Clip, side: TransitionSide, index: usize, parameter: usize) -> Option<[Keyframe; 2]> {
    let effect = clip.effect_stack(side).get(index)?;
    effect.channel_range(parameter)?;
    let keys = effect.channel(parameter);
    if !keys.is_empty() { return keys.try_into().ok(); }
    let value = numeric_values(effect.base())[parameter];
    Some([clip.start_frame, clip.start_frame + clip.duration_frames]
        .map(|frame| Keyframe { frame, value, interpolation: InterpolationMode::Linear }))
}

pub(super) fn motion_value(view: &Gallery, clip_id: u64, index: usize, parameter: usize, motion: svvm_core::animation::Motion) -> Option<f64> {
    use svvm_core::animation::Motion;
    let (_, clip) = selected_clip_in_project(view).filter(|(_, c)| c.id == clip_id)?;
    let [first, last] = motion_pair(clip, view.transition_effect_side, index, parameter)?;
    Some(match (motion, first.interpolation) {
        (Motion::Velocity, _) => f64::from(last.value - first.value) / (last.frame - first.frame) as f64,
        (Motion::Random, InterpolationMode::Random(period, _)) | (Motion::Repeat, InterpolationMode::Repeat(period)) =>
            period * f64::from(view.project.frame_rate_den) / f64::from(view.project.frame_rate_num),
        (Motion::Repeat, _) => 1.,
        (Motion::Random, _) => 0.,
    })
}

pub(super) fn motion_command(view: &Gallery, clip_id: u64, index: usize, parameter: usize, motion: svvm_core::animation::Motion, text: &str)
    -> Result<EditCommand, String>
{
    let (_, clip) = selected_clip_in_project(view).filter(|(_, c)| c.id == clip_id).ok_or("対象が見つかりません。")?;
    let side = view.transition_effect_side;
    let [first, last] = motion_pair(clip, side, index, parameter).ok_or("途中にキーがある場合は指定できません。")?;
    let (mode, end) = view.project.motion_parameters(first, last.frame, motion, text, svvm_core::animation::random_seed(clip_id, 5 + index * 8 + parameter))?;
    let mut effects = effect_animation_mode(clip, side, index, parameter, first.frame, Some(mode));
    if let Some(value) = end {
        let (min, max) = effects[index].channel_range(parameter).unwrap();
        if !(min..=max).contains(&value) { return Err("移動後の値が設定範囲を超えます。".into()); }
        effects[index].set_channel_key(parameter, last.frame, value);
    }
    Ok(clip.effect_command(side, effects))
}

pub(super) fn animation_menu(view: &Gallery, clip_id: u64, index: usize, parameter: usize, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let side = view.transition_effect_side;
    let effect = selected_clip_in_project(view).and_then(|(_, clip)| clip.effect_stack(side).get(index));
    let keys = effect.map_or(&[][..], |e| e.channel(parameter));
    let title = effect.and_then(|e| field_labels(e.base()).get(parameter + usize::from(color(e).is_some())))
        .map_or("アニメーション", |field| field.0);
    let current = keys.first().map(|key| key.interpolation);
    controls::menu_popup(theme).id("effect-animation-modes").w(px(188.)).max_h(px(320.)).overflow_y_scroll()
        .child(controls::menu_group_label(title, theme))
        .child(super::editor_menu_command("ベジェ曲線…", None, matches!(current, Some(InterpolationMode::Bezier(_))), true, theme, cx,
            move |view, window, cx| super::field_editor::open_bezier(view, clip_id, super::NumberTarget::Effect(index, parameter), view.project.current_frame, window, cx)))
        .children(super::motion_choices(current).map(|(motion, name, checked)| {
            super::editor_menu_command(name, None, checked, keys.len() <= 2, theme, cx,
                move |view, window, cx| super::field_editor::open_effect_motion(view, clip_id, index, parameter, motion, window, cx))
        }))
        .children(std::iter::once((None, "なし".into())).chain(super::interpolation_choices().map(|(m, label)| (Some(m), label)))
            .enumerate().map(|(i, (mode, label))| super::editor_menu_command_element(("curve", i), label, None, mode == current, true, theme, cx, move |view, _, cx| {
                let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id && index < clip.effect_stack(side).len()) else { return };
                let effects = effect_animation_mode(clip, side, index, parameter, view.project.current_frame, mode);
                apply_effect_list(view, clip_id, effects, cx);
            })))
}

pub(super) fn move_stop(clip: &Clip, side: TransitionSide, index: usize, stop: usize, percent: f32) -> Result<EditCommand, &'static str> {
    if !(0.0..=100.).contains(&percent) { return Err("位置は0～100%で入力してください"); }
    let mut effects = clip.effect_stack(side).clone();
    let error = "グラデーションの位置が不正です";
    let ClipEffect::Standard(data) = effects.get_mut(index).ok_or(error)?.base_mut() else { return Err(error) };
    let mut stops = crate::standard::gradient_stops(data.stops(), data.color.ok_or(error)?, data.color2.ok_or(error)?).map_err(|_| error)?;
    stops.get_mut(stop).ok_or(error)?.0 = percent / 100.;
    stops.sort_by(|a,b| a.0.total_cmp(&b.0));
    data.color = Some(stops[0].1);
    data.color2 = Some(stops.last().unwrap().1);
    *data.stops_mut() = crate::standard::stop_text(&stops);
    Ok(clip.effect_command(side, effects))
}

fn gradient_controls(view: &Gallery, clip_id: u64, index: usize, data: &crate::standard::Effect,
    palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let Ok(stops) = crate::standard::gradient_stops(data.stops(), data.color.unwrap(), data.color2.unwrap()) else {
        return div().child("グラデーションの設定が不正です");
    };
    div().flex().flex_col().children(stops.iter().enumerate().map(|(i, &(offset, color))| {
        let target = super::NumberTarget::Gradient(index, i);
        let value = target.display_value(view, clip_id, offset * 100.);
        let last = i+1 == stops.len();
        let slot = if i == 0 { super::item_color_editor::Slot::First } else if last { super::item_color_editor::Slot::Last }
            else { super::item_color_editor::Slot::Stop(i) };
        super::inspector_row().gap(px(5.)).child(div().id(("stop-color",i)).w(px(36.)).h(px(19.)).border_1()
            .border_color(palette.border).bg(rgba(color.rotate_left(8))).cursor_pointer()
            .on_click(cx.listener(move |view, _, window, cx| super::item_color_editor::open_color(view,
                super::item_color_editor::Target::Effect(index, slot), color, window, cx))))
            .child(super::number_input(view,clip_id,target,("stop-position",i),value,format!("{value:.1}%"),1,palette,cx))
            .child(target.slider(view,clip_id,("stop-slider",i),offset*100.,0.,100.,1,palette,cx))
            .children([false,true].into_iter().filter(|add| if *add { !last && stops.len()<128 } else { i>0 && !last }).map(|add| {
                super::action_button_sized(if add { "＋" } else { "−" },format!("stop-{i}-{add}"),palette,24.,cx.listener(move |view,_,_,cx| {
                    let Some((_,clip))=selected_clip_in_project(view).filter(|(_,c)|c.id==clip_id) else {return};
                    let mut effects=clip.effect_stack(view.transition_effect_side).clone();
                    let ClipEffect::Standard(d)=effects[index].base_mut() else {return};
                    let Ok(mut stops)=crate::standard::gradient_stops(d.stops(),d.color.unwrap(),d.color2.unwrap()) else {return};
                    if add {
                        let (offset2,color2)=stops[i+1];
                        let mid=(color & color2) + (((color ^ color2) & 0xfefefefe)>>1);
                        stops.insert(i+1,((offset+offset2)/2.,mid));
                    } else {stops.remove(i);}
                    *d.stops_mut()=crate::standard::stop_text(&stops);
                    apply_effect_list(view,clip_id,effects,cx);
                }))
            }))
    }))
}

fn resize_mesh(effect: &mut ClipEffect, size: [usize; 2]) {
    let ClipEffect::Standard(data) = effect.base() else { return };
    let Some(old) = data.mesh_size else { return };
    let mut next = data.entry.create();
    next.mesh_size = Some(size);
    next.values.resize(1 + 2 * size[0] * size[1], 0.);
    next.values[0] = data.values[0];
    let mut channels = vec![(0, effect.channel(0))];
    // Like YMM, insert/remove immediately before the last row or column.
    for i in 0..size[0] * size[1] {
        let mut coord = [i % size[0], i / size[0]];
        for axis in 0..2 {
            if coord[axis] == size[axis] - 1 { coord[axis] = old[axis] - 1; }
            else if coord[axis] >= old[axis] - 1 { coord[axis] = old[axis]; }
        }
        if coord[0] >= old[0] || coord[1] >= old[1] { continue; }
        for axis in 0..2 {
            let from = 1 + 2 * (coord[1] * old[0] + coord[0]) + axis;
            let to = 1 + 2 * i + axis;
            next.values[to] = data.values[from];
            if !effect.channel(from).is_empty() { channels.push((to, effect.channel(from))); }
        }
    }
    let mut result = ClipEffect::Standard(Box::new(next));
    for (p, keys) in channels { result.set_channel(p, keys.to_vec()); }
    *effect.configured_mut() = result;
}

fn mesh_controls(clip_id: u64, index: usize, size: [usize; 2], point: usize, palette: Palette,
    cx: &mut Context<Gallery>) -> impl IntoElement {
    div().flex().flex_col().children(["横の点数", "縦の点数", "操作点"].into_iter().enumerate().map(|(axis, label)| {
        let n = [size[0], size[1], point + 1][axis];
        super::inspector_row().gap(px(6.))
            .child(div().w(px(super::INSPECTOR_LABEL_WIDTH)).text_right().child(label))
            .child(div().w(px(34.)).text_right().child(n.to_string()))
            .children(["−", "＋"].into_iter().enumerate().map(|(add, text)| {
                super::action_button_sized(text, format!("mesh-{axis}-{add}"), palette, 30.,
                    cx.listener(move |view, _, _, cx| {
                        let next = if add == 1 { n + 1 } else { n - 1 };
                        if axis == 2 {
                            view.mesh_point = next.clamp(1, size[0] * size[1]) - 1;
                            cx.notify();
                        } else if (2..=32).contains(&next) {
                            let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, c)| c.id == clip_id) else { return };
                            let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                            let mut new = size;
                            new[axis] = next;
                            resize_mesh(&mut effects[index], new);
                            view.mesh_point = 0;
                            apply_effect_list(view, clip_id, effects, cx);
                        }
                    }))
            }))
    }))
}

fn audio_effects(effects: &[ClipEffect]) -> impl Iterator<Item = &ClipEffect> {
    effects.iter().filter_map(ClipEffect::active).filter(|effect| effect.is_audio())
}
fn set_effects_enabled(effects: &mut [ClipEffect], audio: bool, enabled: bool) {
    for effect in effects.iter_mut().filter(|effect| effect.is_audio() == audio && effect.enabled() != enabled) {
        *effect = effect.configured().clone().with_options(enabled, effect.remark().to_owned());
    }
}


fn apply_effect_list(view: &mut Gallery, clip_id: u64, effects: Vec<ClipEffect>, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
    let old = clip.effect_stack(view.transition_effect_side);
    if *old == effects { return; }
    let audio_changed = audio_effects(old).ne(audio_effects(&effects));
    let command = clip.effect_command(view.transition_effect_side, effects);
    match view.history.execute(&mut view.project, command) {
        Ok(()) => {
            schedule_autosave(view, cx);
            if audio_changed { restart_playback_from_cursor(view, cx); }
        }
        Err(error) => super::report_project_error(view, "エフェクトを変更できませんでした", error),
    }
    cx.notify();
}

fn swap_effect(effects: &mut [ClipEffect], index: usize, up: bool) {
    let Some(effect) = effects.get(index) else { return };
    let audio = effect.is_audio();
    let other = if up {
        effects[..index].iter().rposition(|candidate| candidate.is_audio() == audio)
    } else {
        effects[index + 1..].iter().position(|candidate| candidate.is_audio() == audio).map(|at| index + at + 1)
    };
    if let Some(other) = other {
        effects.swap(index, other);
    }
}

fn set_stack_enabled(view: &mut Gallery, clip_id: u64, audio: bool, enabled: bool, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
    let mut effects = clip.effect_stack(view.transition_effect_side).clone();
    set_effects_enabled(&mut effects, audio, enabled);
    apply_effect_list(view, clip_id, effects, cx);
}

fn list_action(view: &mut Gallery, clip_id: u64, index: usize, row: usize, action: ListAction, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
    let stack = clip.effect_stack(view.transition_effect_side);
    let Some(effect) = stack.get(index) else { return };
    let category = usize::from(effect.is_audio());
    let mut effects = stack.clone();
    let selected = match action {
        ListAction::Up => row.saturating_sub(1),
        ListAction::Duplicate | ListAction::Down => row + 1,
        ListAction::Remove | ListAction::Toggle => row,
    };
    match action {
        ListAction::Toggle => {
            effects[index] = effect.configured().clone()
                .with_options(!effect.enabled(), effect.remark().to_owned());
        }
        ListAction::Duplicate => effects.insert(index + 1, effect.clone()),
        ListAction::Remove => { effects.remove(index); }
        ListAction::Up => swap_effect(&mut effects, index, true),
        ListAction::Down => swap_effect(&mut effects, index, false),
    }
    view.effect_rows[category] = selected;
    apply_effect_list(view, clip_id, effects, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_face_stack_is_undoable_and_isolated_from_audio() {
        use crate::document::{History, Project, Track, VoiceLine, clip};
        let mut project = Project::sample();
        let mut voice = clip(1, "声", 5, 12, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
        custom_style: false, custom_reading: false, custom_tuning: Default::default(),
        tuning: None, timed_duration: None, pronounce: None });
        let audio = ClipEffect::Gain { db: 3. };
        voice.effects.push(audio.clone());
        let target = Target::VoiceFace;
        let add = target.command(&voice, vec![ClipEffect::Grayscale]);
        let invalid = target.command(&voice, vec![audio.clone()]);
        let clear = target.command(&voice, Vec::new());
        project.tracks = vec![Track::empty_layer(1)];
        project.tracks[0].clips.push(voice);
        let mut history = History::default();
        history.execute(&mut project, add).unwrap();
        assert!(history.execute(&mut project, invalid).is_err());
        assert_eq!(target.stack(&project.tracks[0].clips[0]), [ClipEffect::Grayscale]);
        history.execute(&mut project, clear).unwrap();
        assert!(project.tracks[0].clips[0].voice_face.is_none());
        history.undo(&mut project).unwrap();
        assert_eq!(target.stack(&project.tracks[0].clips[0]), [ClipEffect::Grayscale]);
        assert_eq!(project.tracks[0].clips[0].effects, [audio]);
        history.undo(&mut project).unwrap();
        assert!(project.tracks[0].clips[0].voice_face.is_none());
    }

    #[test]
    fn bulk_enable_preserves_effect_settings_and_other_categories() {
        let keyframes = vec![
            Keyframe { frame: 0, value: 1., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 10, value: 9., interpolation: InterpolationMode::Linear },
        ];
        let mut visual = ClipEffect::GaussianBlur { blur: 3., hard_border: true };
        visual.set_channel(0, keyframes.clone());
        let visual = visual.with_options(false, "soft".into());
        let audio = ClipEffect::Gain { db: 4. }.with_options(false, "audio".into());
        let mut effects = vec![visual.clone(), audio.clone()];
        set_effects_enabled(&mut effects, false, true);
        assert_eq!(effects[0], visual.configured().clone().with_options(true, "soft".into()));
        assert_eq!(effects[1], audio);
        set_effects_enabled(&mut effects, true, true);
        assert_eq!(effects[1], audio.configured().clone().with_options(true, "audio".into()));
        set_effects_enabled(&mut effects, false, false);
        assert_eq!(effects[0], visual);
        assert_eq!(effects[0].channel(0), keyframes);
        assert!(effects[1].enabled());
    }

    #[test]
    fn transition_inspector_edits_only_the_active_side() {
        let mut clip = crate::document::clip(1, "fade", 20, 40, ClipKind::Image);
        clip.transition = Some(InterpolationMode::Linear);
        clip.transition_before_effects = vec![ClipEffect::Invert];
        clip.transition_after_effects = vec![ClipEffect::Blur { sigma: 1. }.with_options(false, "after".into())];
        let command = change_value(&clip, TransitionSide::After, 0, 0, 8., 30).unwrap();
        let EditCommand::SetTransitionEffects { side: TransitionSide::After, effects, .. } = command else { panic!() };
        assert_eq!(effects, [ClipEffect::Blur { sigma: 8. }.with_options(false, "after".into())]);
        clip.transition_after_effects = effects;
        let animated = effect_animation_mode(&clip, TransitionSide::After, 0, 0, 30, Some(InterpolationMode::Linear));
        assert_eq!(animated[0].channel(0).iter().map(|k| k.frame).collect::<Vec<_>>(), [20, 60]);
    }

    #[test]
    fn inspector_blur_accepts_full_width_numbers_and_zero() {
        let mut clip = crate::document::clip(1, "図形", 0, 60, ClipKind::Image);
        clip.effects = vec![ClipEffect::Blur { sigma: 1. }];
        for (text, sigma) in [("０", 0.), (" ３５．５ ", 35.5), ("250", 250.)] {
            let value = crate::input_number(text).unwrap();
            let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, 0, value, 0).unwrap() else { panic!() };
            assert_eq!(effects[0], ClipEffect::Blur { sigma });
        }
        assert!(change_value(&clip, TransitionSide::Before, 0, 0, 251., 0).is_err());
        assert!(crate::input_number("NaN").is_none());
    }

    #[test]
    fn inspector_effect_values_preserve_other_parameters_and_disabled_state() {
        let mut clip = crate::document::clip(1, "音声", 0, 60, ClipKind::Audio);
        clip.effects = vec![
            ClipEffect::Tremolo { strength: 80., hz: 8., depth: 55., index: 0.5 }.with_options(false, "揺れ".into()),
            ClipEffect::BitCrusher { strength: 15., bits: 8 },
        ];
        let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, 1, 12.5, 0).unwrap() else { panic!() };
        assert_eq!(effects[0], ClipEffect::Tremolo { strength: 80., hz: 12.5, depth: 55., index: 0.5 }
            .with_options(false, "揺れ".into()));
        assert_eq!(effects[1], clip.effects[1]);
        assert!(change_value(&clip, TransitionSide::Before, 1, 1, 3.5, 0).is_err());
        assert!(change_value(&clip, TransitionSide::Before, 0, 2, 101., 0).is_err());
    }

    #[test]
    fn limiter_and_vibrato_inspector_values_are_editable_and_validated() {
        let mut clip = crate::document::clip(1, "音声", 0, 60, ClipKind::Audio);
        clip.effects = vec![
            ClipEffect::Limiter {
                ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 1.,
                min_amplitude_db: -120.,
            }.with_options(false, "master".into()),
            ClipEffect::Vibrato { strength: 50., hz: 1., width_ms: 10. },
        ];
        let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, 4, 4., 0).unwrap() else { panic!() };
        clip.effects = effects;
        assert_eq!(clip.effects[0], ClipEffect::Limiter {
            ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 4.,
            min_amplitude_db: -120.,
        }.with_options(false, "master".into()));
        let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 1, 0, 35., 0).unwrap() else { panic!() };
        clip.effects = effects;
        assert_eq!(clip.effects[1], ClipEffect::Vibrato { strength: 35., hz: 1., width_ms: 10. });
        assert!(change_value(&clip, TransitionSide::Before, 0, 4, 0.1, 0).is_err());
        assert!(change_value(&clip, TransitionSide::Before, 1, 2, 1000.1, 0).is_err());
    }

    #[test]
    fn global_easing_allows_editing_control_values_without_restarting_the_curve() {
        let mut clip = crate::document::clip(1, "字幕", 20, 40, ClipKind::Text);
        clip.effects = vec![ClipEffect::Opacity { percent: 0., absolute: true }];
        let side = TransitionSide::Before;
        clip.effects = effect_animation_mode(&clip, side, 0, 0, 20, Some(InterpolationMode::GlobalEasing(10005)));
        let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, side, 0, 0, 80., 22).unwrap() else { panic!() };
        clip.effects = effects;
        assert_eq!(values_at(&clip.effects[0], 22), [80.]);
        assert_eq!(values_at(&clip.effects[0], 40), [45.]);
        let effects = effect_animation_mode(&clip, side, 0, 0, 22, Some(InterpolationMode::Linear));
        assert_eq!(values_at(&effects[0], 21), [40.]);
    }

    #[test]
    fn inspector_opacity_animation_preserves_options_and_edits_only_the_target_frame() {
        let mut clip = crate::document::clip(1, "字幕", 20, 40, ClipKind::Text);
        clip.effects = vec![ClipEffect::Opacity { percent: 20., absolute: true }.with_options(false, "test".into())];
        clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, 0, 20, Some(InterpolationMode::Linear));
        for (frame, value) in [(60, 100.), (40, 30.), (40, 50.)] {
            let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, 0, value, frame).unwrap() else { panic!() };
            clip.effects = effects;
        }
        assert_eq!(clip.effects[0].keys().iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), [(20,20.), (40,50.), (60,100.)]);
        assert_eq!(values_at(&clip.effects[0], 30), [35.]);
        assert!(change_value(&clip, TransitionSide::Before, 0, 0, 101., 30).is_err());
        clip.effects[0].remove_channel_key(0, 1);
        assert_eq!(effect_animation_mode(&clip, TransitionSide::Before, 0, 0, 40, None), [ClipEffect::Opacity { percent: 60., absolute: true }.with_options(false, "test".into())]);
    }

    #[test]
    fn independent_shadow_channels_survive_freezing_another_field() {
        let mut clip = crate::document::clip(1, "影", 20, 40, ClipKind::Image);
        clip.effects = vec![ClipEffect::Shadow { x: -10., y: 0., blur: 1., opacity: 50., color_argb: 0xff112233 }
            .with_options(false, "shadow".into())];
        for (p, value) in [(0, 10.), (3, 200.)] {
            clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, p, 20, Some(InterpolationMode::Linear));
            let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, p, value, 60).unwrap() else { panic!() };
            clip.effects = effects;
        }
        let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, 1, -8., 40).unwrap() else { panic!() };
        clip.effects = effects;
        clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, 3, 40, None);
        let effect = &clip.effects[0];
        assert_eq!(sample_keys(effect.channel(0), 50), 5.);
        assert!(effect.channel(3).is_empty());
        assert_eq!(numeric_values(effect.base()), [-10., -8., 50., 100.5]);
        assert_eq!(color(effect), Some(0xff112233));
        assert!(!effect.enabled());
        assert_eq!(effect.remark(), "shadow");
    }

    #[test]
    fn inspector_gaussian_blur_animation_preserves_border_and_clamps_to_blur_range() {
        let mut clip = crate::document::clip(1, "画像", 20, 40, ClipKind::Image);
        clip.effects = vec![ClipEffect::GaussianBlur { blur: 10., hard_border: true }.with_options(false, "test".into())];
        clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, 0, 20, Some(InterpolationMode::Linear));
        assert!(matches!(clip.effects[0].configured(), ClipEffect::AnimatedGaussianBlur { hard_border: true, .. }));
        let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, 0, 250., 40).unwrap() else { panic!() };
        clip.effects = effects;
        assert!(change_value(&clip, TransitionSide::Before, 0, 0, 250.1, 40).is_err());
        assert_eq!(effect_animation_mode(&clip, TransitionSide::Before, 0, 0, 40, None),
            [ClipEffect::GaussianBlur { blur: 250., hard_border: true }.with_options(false, "test".into())]);
    }

    #[test]
    fn volume_pan_and_gain_support_inspector_animation() {
        for (effect, value) in [
            (ClipEffect::Volume { percent: 100. }, 150.),
            (ClipEffect::Pan { amount: 0. }, 0.5),
            (ClipEffect::Gain { db: 0. }, 6.),
        ] {
            let mut clip = crate::document::clip(1, "音声", 20, 40, ClipKind::Audio);
            clip.effects = vec![effect];
            clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, 0, 20, Some(InterpolationMode::Linear));
            let EditCommand::SetClipEffects { effects, .. } = change_value(&clip, TransitionSide::Before, 0, 0, value, 40).unwrap() else { panic!() };
            clip.effects = effects;
            assert_eq!(values_at(&clip.effects[0], 40), [value]);
            assert!(change_value(&clip, TransitionSide::Before, 0, 0, f32::INFINITY, 40).is_err());
            clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, 0, 40, None);
            assert_eq!(numeric_values(&clip.effects[0]), [value]);
            assert!(clip.effects[0].channel(0).is_empty());
        }
    }

    #[test]
    fn new_visual_effect_controls_enforce_contract_ranges() {
        let clip = crate::document::clip(1, "画像", 0, 60, ClipKind::Image);
        let effects = [
            ClipEffect::ChromaticAberration { strength: 1. },
            ClipEffect::FillForeground { color_argb: u32::MAX, opacity: 100., brush_only: false },
            ClipEffect::FillBackground {
                color_argb: u32::MAX, opacity: 100., round: 0., left: 0., right: 0., top: 0., bottom: 0., background_only: false,
            },
        ];
        let mut clip = clip;
        clip.effects = effects.to_vec();
        for (index, parameter, edge, invalid) in [
            (0, 0, 100., 100.1),
            (1, 0, 0., 100.1),
            (2, 0, 0., 100.1),
            (2, 1, 100_000., 100_000.1),
            (2, 2, -100_000., -100_000.1),
            (2, 5, 100_000., 100_000.1),
        ] {
            assert!(change_value(&clip, TransitionSide::Before, index, parameter, edge, 0).is_ok());
            assert!(change_value(&clip, TransitionSide::Before, index, parameter, invalid, 0).is_err());
        }
    }

    #[test]
    fn mesh_resize_preserves_animated_corners_and_options() {
        let mut mesh = effect_named("MeshDeformationEffect", false).unwrap().with_options(false, "格子".into());
        let keys = vec![Keyframe { frame: 0, value: 0., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 10, value: 30., interpolation: InterpolationMode::Linear }];
        mesh.set_channel(8, keys.clone());
        let original = mesh.clone();
        resize_mesh(&mut mesh, [3, 3]);
        assert!(mesh.validate());
        assert_eq!(mesh.channel(18), keys);
        assert!(mesh.channel(8).is_empty());
        resize_mesh(&mut mesh, [2, 2]);
        assert_eq!(mesh, original);
    }

    #[test]
    fn adding_effect_follows_selected_row_in_its_own_category() {
        let mut effects = vec![ClipEffect::Invert, ClipEffect::Gain { db: 3. }, ClipEffect::Grayscale];
        assert_eq!(insert_effect(&mut effects, 0, ClipEffect::FlipVertical), 1);
        assert_eq!(insert_effect(&mut effects, 4, ClipEffect::Pan { amount: 0.5 }), 1);
        assert_eq!(effects, [ClipEffect::Invert, ClipEffect::FlipVertical, ClipEffect::Gain { db: 3. },
            ClipEffect::Pan { amount: 0.5 }, ClipEffect::Grayscale]);
    }

    #[test]
    fn effect_editor_round_trips_all_addable_effect_parameters() {
        for (_, effect) in VISUAL_EFFECTS.iter().chain(AUDIO_EFFECTS).chain(crate::standard::catalog(false)).chain(crate::standard::catalog(true)) {
            let mut updated = effect.clone();
            let values = numeric_values(effect);
            let color = color(effect).is_some();
            let extra = if let ClipEffect::Standard(d) = effect { usize::from(d.color2.is_some()) + usize::from(d.entry.spec.text.is_some()) } else { 0 };
            assert_eq!(field_labels(effect).len(), values.len() + usize::from(color) + extra, "{}", label(effect));
            set_numeric_values(&mut updated, &values);
            assert_eq!(&updated, effect);
            assert!(updated.validate(), "{}", label(effect));
            for parameter in 0..values.len() {
                if let Some((min, max, _, _)) = slider_range(effect, parameter) {
                    for endpoint in [min, max] {
                        let mut changed = values.clone();
                        changed[parameter] = endpoint;
                        set_numeric_values(&mut updated, &changed);
                        assert!(updated.validate(), "{updated:?}");
                        assert_eq!(numeric_values(&updated), changed);
                    }
                }
            }
        }
    }

    #[test]
    fn animated_skew_pivot_edits_independently_of_angles() {
        let mut clip = crate::document::clip(1, "画像", 20, 40, ClipKind::Image);
        clip.effects = vec![ClipEffect::Skew {
            angle_x: 1., angle_y: 2., center: crate::document::SkewCenter::Custom, center_x: 3., center_y: 4.,
        }];
        for parameter in 0..4 {
            clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, parameter, 20, Some(InterpolationMode::Linear));
        }
        let EditCommand::SetClipEffects { effects, .. } =
            change_value(&clip, TransitionSide::Before, 0, 2, 30., 20).unwrap()
        else { panic!() };
        let skew = &effects[0];
        assert_eq!(skew.channel(0)[0].value, 1.);
        assert_eq!(skew.channel(1)[0].value, 2.);
        assert_eq!(skew.channel(2)[0].value, 30.);
        assert_eq!(skew.channel(3)[0].value, 4.);
    }

    #[test]
    fn animated_crop_edges_edit_independent_channels() {
        let mut clip = crate::document::clip(1, "画像", 20, 40, ClipKind::Image);
        clip.effects = vec![ClipEffect::Crop { left: 1.25, right: 2.5, top: 3.75, bottom: 4.5, center: true }];
        for p in 0..4 {
            clip.effects = effect_animation_mode(&clip, TransitionSide::Before, 0, p, 20, Some(InterpolationMode::Linear));
        }
        toggle_flag(&mut clip.effects[0], EffectFlag::Center);
        assert!(matches!(clip.effects[0].base(), ClipEffect::Crop { center: false, .. }));

        let EditCommand::SetClipEffects { effects, .. } =
            change_value(&clip, TransitionSide::Before, 0, 1, 2.75, 20).unwrap()
        else { panic!() };
        let crop = &effects[0];
        assert_eq!(crop.channel(0)[0].value, 1.25);
        assert_eq!(crop.channel(1)[0].value, 2.75);
        assert_eq!(crop.channel(2)[0].value, 3.75);
        assert_eq!(crop.channel(3)[0].value, 4.5);
        assert_eq!(numeric_values(crop), [1.25, 2.5, 3.75, 4.5]);
    }

    #[test]
    fn moving_effects_uses_mixed_list_indices_without_crossing_categories() {
        let mut effects = vec![
            ClipEffect::Invert,
            ClipEffect::Volume { percent: 75.0 }.with_options(false, "音声メモ".into()),
            ClipEffect::Crop { left: 1., right: 2., top: 3., bottom: 4., center: true },
            ClipEffect::Gain { db: 3.0 },
        ];

        swap_effect(&mut effects, 2, true);
        assert!(matches!(&effects[0], ClipEffect::Crop { .. }));
        assert_eq!(effects[1].remark(), "音声メモ");
        assert!(!effects[1].enabled());
        assert!(matches!(&effects[2], ClipEffect::Invert));
        swap_effect(&mut effects, 0, false);
        assert!(matches!(&effects[0], ClipEffect::Invert));
        assert!(matches!(effects[1].configured(), ClipEffect::Volume { percent: 75.0 }));
        assert!(matches!(&effects[2], ClipEffect::Crop { .. }));

        swap_effect(&mut effects, 3, true);
        assert!(matches!(&effects[1], ClipEffect::Gain { .. }));
        assert!(matches!(effects[2], ClipEffect::Crop { .. }));
        assert!(!effects[3].enabled());
        assert_eq!(effects[3].remark(), "音声メモ");
    }
}

pub(super) struct Search {
    input: Entity<TextInput>,
    category: &'static str,
    _observe: Subscription,
    _submit: Subscription,
}

impl Search {
    pub(super) fn new(audio: bool, theme: ThemeKind, window: &mut Window, cx: &mut Context<Gallery>) -> Self {
        let input = cx.new(|cx| TextInput::new("", theme, cx).with_height(24.).with_placeholder("エフェクトを検索"));
        let focus = input.read(cx).focus_handle(cx);
        window.on_next_frame(move |window, _| window.focus(&focus));
        let observe = cx.observe(&input, |_, _, cx| cx.notify());
        let submit = cx.subscribe_in(&input, window, move |view, input, event, window, cx| {
            if matches!(event, TextInputEvent::Submit) {
                let Some(effect) = choices(view, audio, input.read(cx).text()).next() else { return };
                add(view, effect, cx);
            }
            view.open_menu = None;
            window.focus(&view.focus_handle);
            cx.notify();
        });
        Self { input, category: "すべて", _observe: observe, _submit: submit }
    }

    pub(super) fn focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }
}

// Presets expand to ordinary keys, so timing and endpoints stay editable.
struct Preset {
    title: &'static str,
    effect: ClipEffect,
    edge: f32,
    normal: f32,
}

const PRESETS: &[Preset] = &[
    Preset { title: "フェード", effect: ClipEffect::Opacity { percent: 100., absolute: false }, edge: 0., normal: 100. },
    Preset { title: "ぼかし", effect: ClipEffect::GaussianBlur { blur: 0., hard_border: false }, edge: 20., normal: 0. },
    Preset { title: "モザイク", effect: ClipEffect::Mosaic { size: 1., shape: crate::document::MosaicShape::Rectangle }, edge: 40., normal: 1. },
    Preset { title: "白く光る", effect: ClipEffect::Brightness { amount: 0. }, edge: 1., normal: 0. },
    Preset { title: "暗転", effect: ClipEffect::Brightness { amount: 0. }, edge: -1., normal: 0. },
    Preset { title: "モノクロ", effect: ClipEffect::Saturation { amount: 0. }, edge: -1., normal: 0. },
    Preset { title: "セピア", effect: ClipEffect::Sepia { strength: 0., intensity: 100. }, edge: 100., normal: 0. },
    Preset { title: "発光", effect: ClipEffect::Bloom { strength: 0., threshold: 20., blur: 40., fixed_size: false,
        colorize: false, color_argb: u32::MAX }, edge: 180., normal: 0. },
    Preset { title: "色収差", effect: ClipEffect::ChromaticAberration { strength: 0. }, edge: 100., normal: 0. },
    Preset { title: "紙めくり風の傾斜", effect: ClipEffect::Skew { angle_x: 0., angle_y: 0.,
        center: crate::document::SkewCenter::Center, center_x: 0., center_y: 0. }, edge: -65., normal: 0. },
    Preset { title: "水彩にじみ", effect: ClipEffect::GaussianBlur { blur: 0., hard_border: false }, edge: 12., normal: 0. },
];

impl Preset {
    fn create(&self, clip: &Clip, span: u64, exit: bool) -> ClipEffect {
        let start = clip.start_frame;
        let end = start + clip.duration_frames;
        let span = span.clamp(1, clip.duration_frames);
        let key = |frame, value| Keyframe { frame, value, interpolation: InterpolationMode::Linear };
        let mut keys = vec![key(start, if exit { self.normal } else { self.edge })];
        if span < clip.duration_frames {
            keys.push(key(if exit { end - span } else { start + span }, self.normal));
        }
        keys.push(key(end, if exit { self.edge } else { self.normal }));
        let mut effect = self.effect.clone();
        effect.set_channel(0, keys);
        effect
    }
}

#[test]
fn entrance_and_exit_presets_anchor_to_clip_edges_even_on_short_items() {
    let mut item = crate::document::clip(1, "画像", 37, 40, ClipKind::Image);
    for preset in PRESETS {
        let enter = preset.create(&item, 15, false);
        let exit = preset.create(&item, 15, true);
        assert!(enter.validate() && exit.validate());
        assert_eq!(sample_keys(enter.channel(0), 37), preset.edge);
        assert_eq!(sample_keys(enter.channel(0), 52), preset.normal);
        assert_eq!(sample_keys(exit.channel(0), 62), preset.normal);
        assert_eq!(sample_keys(exit.channel(0), 77), preset.edge);
        item.duration_frames = 1;
        assert!(preset.create(&item, 15, true).validate());
        item.duration_frames = 40;
    }
}

#[derive(Clone, Copy)]
enum Choice { Effect(&'static ClipEffect), Preset(&'static Preset, bool) }

fn choices<'a>(view: &'a Gallery, audio: bool, query: &str) -> impl Iterator<Item = Choice> + use<'a> {
    let items = if audio { AUDIO_EFFECTS } else { VISUAL_EFFECTS };
    let clip = selected_clip_in_project(view).map(|(_, clip)| clip);
    let query = query.trim().to_ascii_lowercase();
    let category = view.effect_search.as_ref().unwrap().category;
    let portrait = clip.is_some_and(|clip| crate::clip_selection::portrait_run(&view.project, clip.id).is_some());
    let effects = items.iter().chain(crate::standard::catalog(audio)).map(|(_, effect)| Choice::Effect(effect));
    let presets = [false, true].into_iter().flat_map(|exit| PRESETS.iter().map(move |p| Choice::Preset(p, exit)));
    effects.chain(presets).filter(move |&choice| {
        use ClipEffect::*;
        let (effect, group, name) = match choice {
            Choice::Preset(p, exit) if !audio && !portrait => (&p.effect, if exit { "退場" } else { "登場" }, p.title),
            Choice::Preset(..) => return false,
            Choice::Effect(e) => (e, match e {
                Standard(data) if category == "退場" && data.entry.spec.params.iter().any(|p|p.key == "IsOutEffect") => "退場",
                Standard(data) => data.entry.spec.group,
                FlipHorizontal | FlipVertical | Flip { .. } | Crop { .. } | Margin { .. } | Skew { .. } => "変形",
                Outline { .. } | Shadow { .. } | Bloom { .. } | Mosaic { .. } | RoundCorner { .. } | Blur { .. }
                | GaussianBlur { .. } | PreviewOnly { .. } | Sharpen { .. } | ChromaticAberration { .. } => "加工",
                _ if audio => "音声",
                _ => "色",
            }, label(e)),
        };
        (category == "すべて" || category == group)
            && (name.contains(&query) || group.contains(&query) || aliases(effect).contains(&query)
                || matches!(effect, Standard(data) if data.entry.name.to_ascii_lowercase().contains(&query)))
            && clip.is_some_and(|clip| if audio { clip.supports_audio_effects() } else { effect.supports_visual_kind(clip.kind) })
    })
}

fn aliases(effect: &ClipEffect) -> &'static str {
    match effect {
        ClipEffect::Outline { .. } => "ふちどり アウターアウトライン アウターボーダー outer outline outer border",
        ClipEffect::Shadow { .. } => "陰 shadow",
        ClipEffect::Bloom { .. } => "ブルーム bloom グロー glow",
        ClipEffect::ChromaticAberration { .. } => "chromatic aberration 色ずれ",
        ClipEffect::FillForeground { .. } => "foreground fill",
        ClipEffect::FillBackground { .. } => "background fill",
        ClipEffect::Binarization { .. } => "2値化 binarization threshold しきい値 いき値 閾値 スレッショルド スレショルド",
        ClipEffect::Compressor { .. } => "compressor",
        ClipEffect::Limiter { .. } => "limiter",
        ClipEffect::Vibrato { .. } => "vibrato",
        ClipEffect::ChromaKey { .. } => "chroma key",
        ClipEffect::Tremolo { .. } => "tremolo",
        ClipEffect::Volume { .. } => "volume",
        ClipEffect::Opacity { .. } | ClipEffect::AnimatedOpacity { .. } => "opacity",
        ClipEffect::GaussianBlur { .. } | ClipEffect::AnimatedGaussianBlur { .. } => "gaussian blur",
        ClipEffect::Invert => "invert",
        ClipEffect::Gamma { .. } => "gamma",
        ClipEffect::Sepia { .. } => "sepia",
        ClipEffect::Mosaic { .. } => "mosaic",
        ClipEffect::Delay { .. } => "delay",
        ClipEffect::Distortion { .. } => "distortion",
        ClipEffect::BitCrusher { .. } => "bit crusher bitcrusher",
        _ => "",
    }
}

fn add(view: &mut Gallery, choice: Choice, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    let effect = match choice {
        Choice::Effect(effect) => {
            let mut effect = effect.clone();
            if let ClipEffect::Standard(data) = &mut effect && view.effect_search.as_ref().is_some_and(|s| s.category == "退場") {
                for (p,n) in data.entry.spec.params.iter().zip(&mut data.values) {
                    match p.key { "IsInEffect" => *n = 0., "IsOutEffect" => *n = 1., _ => {} }
                }
            }
            effect
        }
        Choice::Preset(preset, exit) => {
            let fps = f64::from(view.project.frame_rate_num) / f64::from(view.project.frame_rate_den);
            preset.create(clip, (fps * 0.5).round() as u64, exit)
        }
    };
    let id = clip.id;
    let mut effects = clip.effect_stack(view.transition_effect_side).clone();
    let row = &mut view.effect_rows[usize::from(effect.is_audio())];
    *row = insert_effect(&mut effects, *row, effect);
    apply_effect_list(view, id, effects, cx);
}

pub(super) fn add_menu(view: &Gallery, audio: bool, bounds: gpui::Bounds<gpui::Pixels>,
    height: f32, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let search = view.effect_search.as_ref().unwrap();
    let mut items = choices(view, audio, search.input.read(cx).text()).peekable();
    let empty = items.peek().is_none();
    super::combo_panel(bounds, height, if audio { 200. } else { 310. }, 340., palette.theme(),
        div().flex().flex_col().min_h_0().child(search.input.clone())
            .when(!audio, |panel| panel.child(div().flex().flex_shrink_0().my(px(3.)).gap(px(2.))
                .children(["すべて", "色", "加工", "変形", "登場", "退場"].into_iter().enumerate().map(|(i, category)| {
                    let selected = category == search.category;
                    div().id(("effect-tab", i))
                        .flex_1().text_center().py(px(3.)).cursor_pointer()
                        .bg(if selected { palette.selected } else { palette.surface })
                        .hover(|tab| tab.bg(palette.hover))
                        .text_color(palette.foreground)
                        .child(category).on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(search) = &mut view.effect_search {
                                search.category = category;
                                window.focus(&search.input.read(cx).focus_handle(cx));
                                cx.notify();
                            }
                        }))
                }))))
            .child(div().id(search.category).min_h_0().overflow_y_scroll().flex().flex_col()
                .when(empty, |list| list.child(div().p(px(6.)).text_color(palette.muted).child("該当するエフェクトはありません")))
                .children(items.enumerate().map(|(i, choice)| {
                    let (name, shortcut) = match choice {
                        Choice::Effect(e) => (label(e), None),
                        Choice::Preset(p, exit) => (p.title, Some(if exit { "退場" } else { "登場" })),
                    };
                    div().id(("effect-choice", i)).flex_shrink_0().child(
                        super::editor_menu_command(name, shortcut, false, true, palette.theme(), cx,
                            move |view, _, cx| add(view, choice, cx)))
                }))))
}

fn insert_effect(effects: &mut Vec<ClipEffect>, selected: usize, effect: ClipEffect) -> usize {
    let rows = effects.iter().enumerate().filter(|(_, old)| old.is_audio() == effect.is_audio());
    let Some((row, (index, _))) = rows.take(selected + 1).enumerate().last() else {
        effects.push(effect);
        return 0;
    };
    effects.insert(index + 1, effect);
    row + 1
}

fn slider_range(effect: &ClipEffect, parameter: usize) -> Option<(f32, f32, usize, &'static str)> {
    match (effect, parameter) {
        (ClipEffect::Standard(data), i) => {
            let p = data.param(i)?;
            Some((p.slider.0, p.slider.1, if p.slider.1-p.slider.0 <= 10. { 3 } else { 2 }, ""))
        }
        (ClipEffect::Outline { .. }, 2 | 3) | (ClipEffect::Shadow { .. }, 0 | 1) => Some((-100_000., 100_000., 1, " px")),
        (ClipEffect::Skew { .. }, 0 | 1) => Some((-90., 90., 1, "°")),
        (ClipEffect::Skew { .. }, 2 | 3) => Some((-500., 500., 1, " px")),
        (ClipEffect::Crop { .. }, _) => Some((0., 500., 1, " px")),
        (ClipEffect::Margin { .. }, _) => Some((0., 100., 1, " px")),
        (ClipEffect::Shadow { .. }, 3) | (ClipEffect::Outline { .. }, 0) => Some((0., 10., 1, " px")),
        (ClipEffect::Blur { .. } | ClipEffect::GaussianBlur { .. } | ClipEffect::AnimatedGaussianBlur { .. }, _) => Some((0., 250., 1, "")),
        (ClipEffect::Bloom { .. }, 2) => Some((0., 250., 1, " px")),
        (ClipEffect::Bloom { .. }, _) => Some((0., 100., 1, "%")),
        (ClipEffect::RoundCorner { .. }, 0) => Some((0., 50., 1, " px")),
        (ClipEffect::RoundCorner { .. }, 1) => Some((0., 50., 1, "%")),
        (ClipEffect::Posterize { .. }, _) => Some((2., 16., 0, "")),
        (ClipEffect::Gamma { .. }, _) => Some((0.01, 2., 2, "")),
        (ClipEffect::Sharpen { .. }, 0) => Some((0., 10., 1, "")),
        (ClipEffect::Exposure { .. } | ClipEffect::Monaural { .. }, _) => Some((-100., 100., 1, "%")),
        (ClipEffect::Shadow { .. } | ClipEffect::Outline { .. } | ClipEffect::Binarization { .. }
            | ClipEffect::Opacity { .. } | ClipEffect::AnimatedOpacity { .. } | ClipEffect::Volume { .. } | ClipEffect::Monocolorization { .. }
            | ClipEffect::ChromaKey { .. } | ClipEffect::Sepia { .. }, _)
            | (ClipEffect::Tremolo { .. } | ClipEffect::BitCrusher { .. }, 0)
            | (ClipEffect::AudioFade { .. } | ClipEffect::Sharpen { .. }, 1) => Some((0., 100., 1, "%")),
        (ClipEffect::Tremolo { .. }, 1) => Some((0., 20., 2, " Hz")),
        (ClipEffect::Vibrato { .. }, 0) => Some((0., 100., 0, "%")),
        (ClipEffect::Vibrato { .. }, 1) => Some((0., 100., 1, " Hz")),
        (ClipEffect::Vibrato { .. }, 2) => Some((0., 50., 1, " ms")),
        (ClipEffect::Tremolo { .. }, 3) => Some((0., 1., 2, "")),
        (ClipEffect::Tremolo { .. }, 2) | (ClipEffect::Delay { .. }, 0 | 2)
            | (ClipEffect::Distortion { .. }, 0) => Some((0., 100., 0, "%")),
        (ClipEffect::Delay { .. }, 1) => Some((0., 50., 0, " ms")),
        (ClipEffect::Distortion { .. }, 1 | 2) => Some((-20., 20., 0, " dB")),
        (ClipEffect::AudioFade { .. }, 0) => Some((0., 0.5, 2, " 秒")),
        (ClipEffect::Gain { .. }, _) => Some((-60., 60., 1, " dB")),
        (ClipEffect::Pan { .. }, _) => Some((-1., 1., 2, "")),
        (ClipEffect::ChromaticAberration { .. }, _) => Some((0., 5., 1, "%")),
        (ClipEffect::FillForeground { .. }, _) | (ClipEffect::FillBackground { .. }, 0) => Some((0., 100., 1, "%")),
        (ClipEffect::FillBackground { .. }, 1) => Some((0., 10., 1, " px")),
        (ClipEffect::FillBackground { .. }, 2..=5) => Some((-100., 100., 1, " px")),
        (ClipEffect::Compressor { .. } | ClipEffect::Limiter { .. }, 0) => Some((0., 10., 1, ":1")),
        (ClipEffect::Compressor { .. } | ClipEffect::Limiter { .. }, 1) => Some((-60., 0., 0, " dB")),
        (ClipEffect::Compressor { .. } | ClipEffect::Limiter { .. }, 2) => Some((-30., 30., 0, " dB")),
        (ClipEffect::Compressor { .. } | ClipEffect::Limiter { .. }, 3) => Some((0.01, 5., 2, " 秒")),
        (ClipEffect::Compressor { .. }, 4) => Some((0.12, 30., 2, " 秒")),
        (ClipEffect::Limiter { .. }, 4) => Some((0.12, 30., 2, " 秒")),
        (ClipEffect::Compressor { .. } | ClipEffect::Limiter { .. }, 5) => Some((-100., 0., 0, " dB")),
        _ => None,
    }
}

const TRANSITION_EFFECTS: &str = "切り替え前後の映像エフェクト";

pub(super) fn select_transition_side(view: &mut Gallery, side: TransitionSide) {
    view.transition_effect_side = side;
    view.effect_rows[0] = 0;
    view.mesh_point = 0;
    view.inspector_number_drag = None;
    view.collapsed_inspector_sections.remove(TRANSITION_EFFECTS);
}

pub(super) fn transition_property(view: &Gallery, clip: &Clip, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    super::inspector_section(view, TRANSITION_EFFECTS, palette, cx, |cx| {
        let tabs = [(TransitionSide::Before, "切り替え前", "transition-before"),
                    (TransitionSide::After, "切り替え後", "transition-after")];
        div().flex().flex_col().gap(px(4.))
            .child(super::inspector_row().gap(px(4.)).children(tabs.into_iter().map(|(side, label, id)| {
                file_button(format!("{label} ({})", clip.effect_stack(side).len()), id, palette,
                    cx.listener(move |view, _, window, cx| {
                        super::finish_inline_text_edit(view, true, window, cx);
                        if view.inline_text_edit.is_some() { return; }
                        super::finish_number_edit(view, true, window, cx);
                        if view.editing.is_some() { return; }
                        select_transition_side(view, side);
                        cx.notify();
                    }))
                    .flex_1().min_w_0().h(px(22.)).text_size(px(11.))
                    .when(view.transition_effect_side == side, |button| button.bg(palette.selected))
            })))
            .child(property(view, clip, false, palette, cx))
    })
}

pub(super) fn property(view: &Gallery, clip: &Clip, audio: bool, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Stateful<gpui::Div> {
    let clip_id = clip.id;
    let effects = clip.effect_stack(view.transition_effect_side).iter().enumerate().filter(|(_, effect)| effect.is_audio() == audio);
    let count = effects.clone().count();
    let category = usize::from(audio);
    let selected = view.effect_rows[category].min(count.saturating_sub(1));
    let current = effects.clone().nth(selected);
    let bounds = Rc::new(std::cell::Cell::new(None));
    let measured = bounds.clone();
    let empty_transition = clip.transition.is_some() && count == 0;
    let add = file_button(if empty_transition { "＋ 映像エフェクトを追加" } else { "＋" }, "add-effect", palette, cx.listener(move |view, _, window, cx| {
        if let Some(bounds) = bounds.get() {
            view.toggle_menu(super::EditorMenu::AddEffect { bounds, audio }, window, cx);
        }
    })).min_w_0().h(px(26.)).px(px(0.));
    let measure = gpui::canvas(move |rect, _, _| measured.set(Some(rect)), |_, _, _, _| {}).absolute().inset_0();
    if empty_transition {
        return div().id("empty-transition-effects").relative().mx(px(INSPECTOR_PADDING)).flex_shrink_0()
            .child(measure).child(add.w_full().text_size(px(11.)));
    }
    let toolbar = div().flex().flex_col().w(px(26.)).flex_shrink_0().child(add.w(px(26.)).text_size(px(16.)))
        .children([
            ("−", ListAction::Remove, true), ("複製", ListAction::Duplicate, true),
            ("▲", ListAction::Up, selected > 0), ("▼", ListAction::Down, selected + 1 < count),
        ].into_iter().map(|(title, op, allowed)| {
            let enabled = allowed && current.is_some();
            controls::button_with_state(title, title, palette.theme(), controls::ButtonState { enabled, ..Default::default() })
                .w(px(26.)).min_w_0().h(px(26.)).px(px(0.)).text_size(px(if title == "−" { 16. } else { 10. }))
                .when(matches!(op, ListAction::Up), |b| b.mt(px(26.)))
                .when_some(current.filter(|_| enabled), |b, (index, _)| {
                    let action: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                        list_action(view, clip_id, index, selected, op, cx)
                    }));
                    b.focusable().tab_stop(true)
                        .on_click(button_click_handler(action.clone())).on_key_down(button_key_handler(action))
                })
        }))
        .child(file_button("編集", "edit-effects", palette, cx.listener(|view, _, window, cx| open(view, Target::Clip(view.transition_effect_side), window, cx)))
            .min_w_0().w(px(26.)).h(px(26.)).px(px(0.)).text_size(px(10.)));
    let list = div().id(("effect-list", category)).flex_1().min_w_0().flex().flex_col()
                .bg(palette.input).border_1().border_color(palette.border).overflow_y_scroll()
                .children(effects.enumerate().map(|(row, (slot, item))| {
                    let toggle: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                        list_action(view, clip_id, slot, row, ListAction::Toggle, cx)
                    }));
                    let select: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                        view.effect_rows[category] = row;
                        cx.notify();
                    }));
                    let title = match item.configured() {
                        ClipEffect::Outline { thickness, .. } => format!("縁取り {thickness:.0}px"),
                        _ => label(item).to_owned(),
                    };
                    div().id(("effect-row", slot)).h(px(22.)).flex_shrink_0().flex().items_center().pl(px(4.))
                        .when(row == selected, |r| r.bg(palette.selected))
                        .when(row != selected, |r| r.hover(|s| s.bg(palette.hover)))
                        .child(controls::check_box("enabled", "", item.enabled(), palette.theme())
                            .w(px(22.)).focusable().tab_stop(true)
                            .on_click(button_click_handler(toggle.clone())).on_key_down(button_key_handler(toggle)))
                        .child(div().id("select").flex_1().min_w_0().h_full().flex().items_center().gap(px(6.))
                            .focusable().tab_stop(true).cursor_pointer()
                            .focus(|s| s.border_1().border_dashed().border_color(palette.foreground))
                            .on_click(button_click_handler(select.clone())).on_key_down(button_key_handler(select))
                            .child(div().flex_shrink_0().child(title))
                            .child(div().min_w_0().truncate().text_color(palette.muted)
                                .child(super::caption_lines(item.remark()).next().unwrap_or("").to_owned())))
                }));
    div().id(("inspector-effects", category)).flex().flex_col().flex_shrink_0().text_size(px(11.))
        .child(div().relative().h(px(182.)).flex_shrink_0().flex().mx(px(INSPECTOR_PADDING))
            .child(measure)
            .child(list).child(toolbar))
        .when(count > 0, |panel| panel.child(div().flex().justify_end().gap(px(4.)).mx(px(INSPECTOR_PADDING))
            .child(file_button("すべて有効", "enable-all-effects", palette, cx.listener(move |view, _, _, cx| {
                set_stack_enabled(view, clip_id, audio, true, cx);
            })))
            .child(file_button("すべて無効", "disable-all-effects", palette, cx.listener(move |view, _, _, cx| {
                set_stack_enabled(view, clip_id, audio, false, cx);
            })))))
        .when_some(current, |panel, (index, effect)| {
            let item = effect;
            let effect = item.base();
            let fields = field_labels(effect);
            let has_color = color(effect).is_some();
            let portrait = crate::clip_selection::portrait_run(&view.project, clip.id).is_some();
            let frame = view.project.current_frame.clamp(clip.start_frame, clip.start_frame + clip.duration_frames);
            let values = values_at(item, frame);
            let mesh = match effect { ClipEffect::Standard(data) => data.mesh_size, _ => None };
            let selected = mesh.map(|[w, h]| view.mesh_point.min(w*h-1));
            panel.child(div().id(("effect-fields", index)).flex().flex_col().flex_shrink_0().mt(px(6.))
                    .when_some(mesh, |panel, size| panel.child(mesh_controls(clip_id, index, size, selected.unwrap(), palette, cx)))
                    .children(values.into_iter().enumerate().filter(|&(p, _)| {
                        (p == 0 || selected.is_none_or(|point| (p - 1) / 2 == point))
                            && !matches!(effect, ClipEffect::Standard(data) if !crate::standard::noise::visible(data, p))
                    }).filter(|&(parameter, _)| !matches!(effect, ClipEffect::Skew { center, .. } if parameter >= 2 && *center != crate::document::SkewCenter::Custom)).map(|(parameter, saved)| {
                        let (name, range) = if mesh.is_some() && parameter > 0 {
                            (if parameter % 2 == 1 { "点 X" } else { "点 Y" }, "px")
                        } else { fields[parameter + usize::from(has_color)] };
                        if let ClipEffect::Standard(data) = effect {
                            use crate::standard::Kind;
                            let names = match data.param(parameter).unwrap().kind {
                                Kind::Flag => &["オフ", "オン"][..], Kind::Choice(names) => names, _ => &[],
                            };
                            if let Some(&current) = names.get(saved as usize) {
                                let current = if data.param(parameter).unwrap().key == "NoiseType" && !data.entry.audio() {
                                    ["フラクタル", "ランダム", "ブロック", "パーリン", "セルラー", "ボロノイ", "シンプレックス", "カール", "大理石", "フロー"][saved as usize]
                                } else { current };
                                let next = ((saved as usize + 1) % names.len()) as f32;
                                return div().id(("channel", parameter)).flex_shrink_0().child(super::inspector_row()
                                    .child(div().w(px(super::INSPECTOR_LABEL_WIDTH)).text_right().child(name))
                                    .child(div().w(px(12.)))
                                    .child(super::action_button_sized(current, "effect-option".into(), palette, 150.,
                                        cx.listener(move |view, _, _, cx| {
                                            let Some((_,clip)) = selected_clip_in_project(view) else { return };
                                            let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                                            if let ClipEffect::Standard(data) = effects[index].base_mut() { data.values[parameter] = next; }
                                            apply_effect_list(view, clip_id, effects, cx);
                                        }))));
                            }
                        }
                        let keys = item.channel(parameter);
                        let limits = item.channel_range(parameter).filter(|_| !portrait && view.packages.enabled("motion"));
                        let target = super::NumberTarget::Effect(index, parameter);
                        let value = target.display_value(view, clip_id, saved);
                        let slider = slider_range(effect, parameter);
                        let text = slider.map_or_else(|| value.to_string(), |(_, _, decimals, unit)| format!("{value:.decimals$}{unit}"));
                        if !keys.is_empty() && !view.packages.enabled("motion") {
                            return div().id(("channel", parameter)).child(super::inspector_row().child(name).child(text));
                        }
                        let row = super::inspector_row()
                            .child(div().w(px(super::INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child(name))
                            .child(div().w(px(12.)))
                            .child(super::number_input(view, clip_id, target, ("effect-parameter", parameter), value, text,
                                slider.map_or(0, |(_, _, decimals, _)| decimals), palette, cx))
                            .child(div().w(px(6.)))
                            .child(match slider {
                                Some((min, max, decimals, _)) => target.slider(view, clip_id, ("effect-slider", parameter),
                                    saved, min, max, decimals, palette, cx).into_any_element(),
                                None => div().flex_1().min_w_0().text_color(palette.muted).child(range).into_any_element(),
                            });
                        div().id(("channel", parameter)).flex().flex_col().flex_shrink_0().child(row)
                            .when_some(limits, |panel, (min, max)| {
                        let mode = keys.first().map_or("なし", |key| super::interpolation_label(key.interpolation));
                        panel.child(super::inspector_row().gap(px(6.))
                            .child(div().w(px(super::INSPECTOR_LABEL_WIDTH)).text_right().child("アニメーション"))
                            .child(super::action_button_sized(format!("{mode} ▾"), "opacity-animation".into(), palette, 75.,
                                cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                                    view.toggle_menu(super::EditorMenu::EffectAnimation { position: event.position(), clip_id, index, parameter }, window, cx);
                                })))
                            .when(!keys.is_empty(), |row| {
                                row.when(view.inspector_key_controls(), |row| row.child(super::key_navigation(clip, keys.iter().map(|key| key.frame), view.project.current_frame, "effect", palette, cx)))
                                    .when(view.inspector_key_edit() && !keys[0].interpolation.ignores_markers() && frame > clip.start_frame && frame < clip.start_frame + clip.duration_frames, |row| {
                                        let key = keys.binary_search_by_key(&frame, |key| key.frame);
                                        row.child(super::property_keyframe_button(if key.is_ok() { "−" } else { "+" },
                                            "opacity-key".into(), palette, cx.listener(move |view, _, _, cx| {
                                                let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, c)| c.id == clip_id) else { return };
                                                let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                                                match key {
                                                    Ok(at) => effects[index].remove_channel_key(parameter, at),
                                                    Err(_) => {
                                                        let value = sample_keys(effects[index].channel(parameter), frame).clamp(min, max);
                                                        effects[index].set_channel_key(parameter, frame, value);
                                                    }
                                                }
                                                apply_effect_list(view, clip_id, effects, cx);
                                            })))
                                    })
                            }))
                        })
                    }))

                    .when_some(match effect { ClipEffect::Skew { center, .. } => Some(*center), _ => None },
                        |panel, center| panel.child(super::inspector_row()
                            .child(div().w(px(super::INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("基準位置"))
                            .child(div().w(px(12.)))
                            .child(super::action_button_sized(center.label(), "effect-skew-center".into(), palette, 150.,
                                cx.listener(move |view, _, _, cx| {
                                    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
                                    let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                                    let ClipEffect::Skew { center, .. } = effects[index].base_mut() else { return };
                                    *center = center.next();
                                    apply_effect_list(view, clip_id, effects, cx);
                                })))))
                    .when_some(match effect { ClipEffect::Mosaic { shape, .. } => Some(*shape), _ => None },
                        |panel, shape| panel.child(super::inspector_row()
                            .child(div().w(px(super::INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("形状"))
                            .child(div().w(px(12.)))
                            .child(super::action_button_sized(shape.label(), "effect-mosaic-shape".into(), palette, 150.,
                                cx.listener(move |view, _, _, cx| {
                                    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
                                    let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                                    if let ClipEffect::Mosaic { shape, .. } = effects[index].base_mut() {
                                        *shape = shape.next();
                                    }
                                    apply_effect_list(view, clip_id, effects, cx);
                                })))))
                    .when(has_color && !matches!(effect, ClipEffect::Bloom { colorize: false, .. }), |r|
                        r.child(super::item_text_property(view, super::ItemText::EffectColor(index), palette, cx)))

                    .when_some(match effect { ClipEffect::Crop { center, .. } => Some(*center), _ => None },
                        |panel, center| panel.child(super::inspector_row()
                            .child(div().w(px(super::INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child("中心位置を変更"))
                            .child(div().w(px(12.)))
                            .child(super::action_button_sized(if center { "オン" } else { "オフ" }, "effect-crop-center".into(), palette, 150.,
                                cx.listener(move |view, _, _, cx| {
                                    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return };
                                    let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                                    toggle_flag(&mut effects[index], EffectFlag::Center);
                                    apply_effect_list(view, clip_id, effects, cx);
                                })))))
                    .when(matches!(effect,ClipEffect::Standard(d) if d.color2.is_some()), |r|
                        r.child(super::item_text_property(view, super::ItemText::EffectColor2(index), palette, cx)))
                    .when(matches!(effect,ClipEffect::Standard(d) if d.entry.spec.text.is_some() && d.mesh_size.is_none()), |r| {
                        if let ClipEffect::Standard(d) = effect && matches!(d.entry.spec.id, "GradientEffect" | "GradientMapEffect") {
                            r.when(d.entry.spec.file, |r| r.child(super::item_text_property(view, super::ItemText::EffectText(index), palette, cx)))
                                .when(!d.entry.spec.file || d.text.is_empty(), |r| r.child(gradient_controls(view, clip_id, index, d, palette, cx)))
                        } else { r.child(super::item_text_property(view, super::ItemText::EffectText(index), palette, cx)) }
                    })
                    .child(super::item_text_property(view, super::ItemText::EffectRemark(index), palette, cx)))
        })
}

const AUDIO_EFFECTS: &[(&str, ClipEffect)] = &[
        ("音量を追加", ClipEffect::Volume { percent: 100.0 }),
        ("モノラル化を追加", ClipEffect::Monaural { ratio: 0.0 }),
        ("ディレイを追加", ClipEffect::Delay { strength: 100.0, delay_ms: 20.0, feedback: 50.0 }),
        ("ゲインを追加", ClipEffect::Gain { db: 0.0 }),
        ("ローパスフィルターを追加", ClipEffect::LowPass { hz: 60.0, q: 1.0 }),
        ("ハイパスフィルターを追加", ClipEffect::HighPass { hz: 1000.0, q: 1.0 }),
        ("バンドパスフィルターを追加", ClipEffect::BandPass { hz: 1000.0, q: 1.0 }),
        ("ノッチフィルターを追加", ClipEffect::Notch { hz: 1000.0, q: 1.0 }),
        ("ピークフィルターを追加", ClipEffect::Peak { hz: 1000.0, q: 1.0, db: 1.0 }),
        ("ローシェルフフィルターを追加", ClipEffect::LowShelf { hz: 1000.0, q: 1.0, db: 1.0 }),
        ("ハイシェルフフィルターを追加", ClipEffect::HighShelf { hz: 1000.0, q: 1.0, db: 1.0 }),
        ("ビットクラッシャーを追加", ClipEffect::BitCrusher { strength: 100.0, bits: 4 }),
        ("ディストーションを追加", ClipEffect::Distortion {
            strength: 100.0, input_db: 12.0, output_db: -12.0, mode: DistortionMode::SoftClipping,
        }),
        ("コンプレッサーを追加", ClipEffect::Compressor {
            ratio: 2.0, threshold_db: -12.0, makeup_gain_db: 0.0, attack: 0.03, release: 0.12,
            min_amplitude_db: -120.0,
        }),
        ("リミッターを追加", ClipEffect::Limiter {
            ratio: 2.0, threshold_db: -12.0, makeup_gain_db: 0.0, attack: 0.03, release: 0.12,
            min_amplitude_db: -120.0,
        }),
        ("ビブラートを追加", ClipEffect::Vibrato { strength: 100.0, hz: 1.0, width_ms: 10.0 }),
        ("トレモロを追加", ClipEffect::Tremolo { strength: 100.0, hz: 10.0, depth: 50.0, index: 0.5 }),
        ("左右バランスを追加", ClipEffect::Pan { amount: 0.0 }),
        ("フェードインを追加", ClipEffect::FadeIn { seconds: 1.0 }),
        ("フェードアウトを追加", ClipEffect::FadeOut { seconds: 1.0 }),
        ("音量フェードを追加", ClipEffect::AudioFade {
            seconds: 0.3, volume: 0.0, fade_in: true, fade_out: true,
            easing: FadeEasing::Linear, mode: FadeMode::Out,
        }),
];

fn field_labels(effect: &ClipEffect) -> &'static [(&'static str, &'static str)] {
    match effect {
        ClipEffect::Standard(data) => &data.entry.fields,
        ClipEffect::Volume { .. } => &[("音量", "0–10000%")],
        ClipEffect::Opacity { .. } | ClipEffect::AnimatedOpacity { .. } => &[("不透明度", "0–100%")],
        ClipEffect::GaussianBlur { .. } | ClipEffect::AnimatedGaussianBlur { .. } => &[("ぼかし", "0–250")],
        ClipEffect::Exposure { .. } => &[("露出", "-200–200%")],
        ClipEffect::Blur { .. } => &[("ぼかし量", "0–250")],
        ClipEffect::Gain { .. } => &[("ゲイン", "-60–60 dB（-60 で消音）")],
        ClipEffect::ChromaticAberration { .. } => &[("強度", "0–100%")],
        ClipEffect::FillForeground { .. } => &[("色", "#RRGGBB / #AARRGGBB"), ("不透明度", "0–100%")],
        ClipEffect::FillBackground { .. } => &[
            ("色", "#RRGGBB / #AARRGGBB"), ("不透明度", "0–100%"), ("角丸", "0–100000"),
            ("左", "±100000"), ("右", "±100000"), ("上", "±100000"), ("下", "±100000"),
        ],
        ClipEffect::Brightness { .. } => &[("明るさ", "-1–1")],
        ClipEffect::Saturation { .. } => &[("彩度", "-1–1")],
        ClipEffect::Pan { .. } => &[("左右バランス", "-1–1")],
        ClipEffect::FadeIn { .. } | ClipEffect::FadeOut { .. } => &[("秒", "0 より大きく 60 以下")],
        ClipEffect::Tint { .. } => &[("色", "#RRGGBB / #AARRGGBB")],
        ClipEffect::Bloom { .. } => &[("色", "#RRGGBB / #AARRGGBB"), ("強度", "0–100000%"), ("閾値", "0–100%"), ("ぼかし", "0–250 px")],
        ClipEffect::Shadow { .. } => &[("色", "#RRGGBB / #AARRGGBB"), ("X", "±100000 px"), ("Y", "±100000 px"),
            ("不透明度", "0–100%"), ("ぼかし", "0–250 px")],
        ClipEffect::Outline { .. } => &[("色", "#RRGGBB / #AARRGGBB"), ("太さ", "0–500 px"), ("不透明度", "0–100%"), ("X", "±100000 px"), ("Y", "±100000 px")],
                    ClipEffect::LowPass { .. } | ClipEffect::HighPass { .. }
                    | ClipEffect::BandPass { .. } | ClipEffect::Notch { .. } => &[("周波数", "0 < Hz < 24000"), ("Q", "0.001–1000")],
                    ClipEffect::Peak { .. } => &[
                        ("周波数", "0 < Hz < 24000"), ("Q", "0.001–1000"), ("ゲイン", "−60–60 dB"),
                    ],
                    ClipEffect::LowShelf { .. } | ClipEffect::HighShelf { .. } => &[
                        ("周波数", "0 < Hz < 24000"), ("Q", "0.001–1000"), ("ゲイン", "0–60 dB"),
                    ],
                    ClipEffect::Tremolo { .. } => &[
                        ("強さ", "0–100%"), ("周波数", "0–192000 Hz"),
                        ("深さ", "0–100%"), ("変調指数", "0–10"),
                    ],
                    ClipEffect::Vibrato { .. } => &[
                        ("強さ", "0–100%"), ("LFO 周波数", "0–100 Hz"), ("幅", "0–1000 ms"),
                    ],
                    ClipEffect::BitCrusher { .. } => &[("強さ", "0–100%"), ("ビット深度", "1–32 の整数")],
                    ClipEffect::Distortion { .. } => &[
                        ("強さ", "0–100%"), ("入力ゲイン", "-60–60 dB"), ("出力ゲイン", "-60–60 dB"),
                    ],
                    ClipEffect::Compressor { .. } | ClipEffect::Limiter { .. } => &[
                        ("レシオ", "0–32:1"), ("しきい値", "-60–0 dB"), ("メイクアップゲイン", "-80–80 dB"),
                        ("アタック", "0.01–5 秒"), ("リリース", "0.12–30 秒"), ("最小振幅", "-100000–0 dB"),
                    ],
                    ClipEffect::Posterize { .. } => &[("赤", "2–16"), ("緑", "2–16"), ("青", "2–16")],
                    ClipEffect::Binarization { .. } => &[("しきい値", "0–100%")],
                    ClipEffect::Mosaic { .. } => &[("サイズ", "0–2000 px")],
                    ClipEffect::RoundCorner { .. } => &[("半径", "0–250 px"), ("ぼかし", "0–100%")],
                    ClipEffect::Sepia { .. } => &[("強さ", "0–100%"), ("セピアの強さ", "0–100%")],
                    ClipEffect::Gamma { .. } => &[("ガンマ", "0.01–10"), ("赤", "0.01–10"), ("緑", "0.01–10"), ("青", "0.01–10")],
                    ClipEffect::LinearTransfer { .. } => &[
                        ("赤チャンネル傾き", "-100000–100000%"),
                        ("緑チャンネル傾き", "-100000–100000%"),
                        ("青チャンネル傾き", "-100000–100000%"),
                        ("アルファチャンネル傾き", "-100000–100000%"),
                        ("赤チャンネルオフセット", "-100000–100000%"),
                        ("緑チャンネルオフセット", "-100000–100000%"),
                        ("青チャンネルオフセット", "-100000–100000%"),
                        ("アルファチャンネルオフセット", "-100000–100000%"),
                    ],
                    ClipEffect::Sharpen { .. } => &[("シャープネス", "0–10"), ("しきい値", "0–100%")],
                    ClipEffect::AudioFade { .. } => &[("秒", "0–100000"), ("終了音量", "0–10000%")],
                    ClipEffect::Monaural { .. } => &[("LR 比", "-100–100")],
                    ClipEffect::Delay { .. } => &[("強さ", "0–100%"), ("遅延", "0–100000 ms"), ("フィードバック", "0–100%")],
                    ClipEffect::ChromaKey { .. } => &[("色", "#RRGGBB / #AARRGGBB"), ("許容値", "0–100")],
                    ClipEffect::Monocolorization { .. } => &[("色", "#RRGGBB / #AARRGGBB"), ("強さ", "0–100%")],
                    ClipEffect::Skew { .. } => &[("X 軸", "-100000–100000°"), ("Y 軸", "-100000–100000°"), ("中心 X", "±100000 px"), ("中心 Y", "±100000 px")],
        ClipEffect::Crop { .. } | ClipEffect::Margin { .. } => &[
            ("左", "0–100000 px"), ("右", "0–100000 px"),
            ("上", "0–100000 px"), ("下", "0–100000 px"),
        ],
        _ => &[],
    }
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("clip-effects").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(500.)).max_w_full().max_h_full().flex().flex_col()
            .border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header(match edit.target {
                Target::VoiceFace => "表情エフェクト", Target::Clip(_) => "クリップエフェクト",
            }, theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().id("effect-stack").flex().flex_col().min_h_0().overflow_y_scroll().gap(px(6.)).p(px(12.)).text_size(px(12.))
                .child(div().flex().flex_col().flex_shrink_0().gap(px(6.))
                .children(edit.rows.iter().enumerate().map(|(index, row)| {
                let field_labels = field_labels(row.effect.base());
                div().id(("effect-row", index)).flex().flex_col().gap(px(4.)).flex_shrink_0()
                    .child(div().flex().items_center().gap(px(4.))
                        .child(div().flex_1().child(label(&row.effect)))
                        .child(action_button(if row.enabled { "無効化" } else { "有効化" }, "toggle-row", palette, cx, RowAction::Toggle(index), true))
                        .child(action_button("複製", "duplicate-row", palette, cx, RowAction::Duplicate(index), true))
                        .child(action_button("↑", "up-row", palette, cx, RowAction::Swap(index, index.saturating_sub(1)), index > 0))
                        .child(action_button("↓", "down-row", palette, cx, RowAction::Swap(index, index + 1), index + 1 < edit.rows.len()))
                        .child(action_button("削除", "remove-row", palette, cx, RowAction::Remove(index), true)))
                    .child(div().flex().items_center().gap(px(6.))
                        .child(file_button("備考…", "edit-effect-remark", palette, cx.listener(move |view, _, window, cx| {
                            super::begin_item_text_edit(view, super::ItemText::EffectRemark(index), window, cx);
                        })))
                        .child(div().flex_1().min_w_0().truncate().text_color(palette.muted)
                            .child(super::caption_lines(&row.remark).next().unwrap_or("").to_owned())))
                    .when(!field_labels.is_empty(), |row_ui| row_ui.child(div().flex().flex_wrap().gap(px(6.)).children(
                        row.values.iter().enumerate().filter(|&(i, _)| !matches!(row.effect.base(), ClipEffect::Skew { center, .. } if i >= usize::from(color(&row.effect).is_some()) + 2 && *center != crate::document::SkewCenter::Custom)).map(|(i, (field, _))| {
                            let (name, bounds) = if i > 0 && matches!(row.effect.base(), ClipEffect::Standard(d) if d.mesh_size.is_some()) {
                                (format!("点 {} {}", (i+1)/2, if i%2==1 {"X"} else {"Y"}), "px")
                            } else { (field_labels[i].0.to_owned(), field_labels[i].1) };
                            let parameter = i.checked_sub(usize::from(color(&row.effect).is_some()))
                                .filter(|&n| n < row.initial_values.len());
                            div().w(px(if field_labels.len() == 1 { 215. } else { 106. }))
                                .when_some(parameter, |cell, n| {
                                    let decimals = slider_range(row.effect.base(), n).map_or(0, |(_, _, d, _)| d);
                                    let (min, max) = row.effect.channel_range(n).unwrap_or((f32::MIN, f32::MAX));
                                    cell.on_scroll_wheel(crate::wheel::field(cx, field, min.into(), max.into(), 10f64.powi(-(decimals as i32))))
                                })
                                .child(div().text_size(px(10.)).child(format!("{name} ({bounds})"))).child(field.clone())
                        })
                    )))
                    .when(!row.effect.keys().is_empty(), |r| r.child(format!("フレーム {} の値を編集", edit.frame)))
                    .children(flags(row.effect.base(), index, None, palette, cx))
                    .when_some(match &row.effect { ClipEffect::AudioFade { easing, .. } => Some(*easing), _ => None },
                        |row_ui, easing| row_ui.child(action_button(
                            easing_button_label(easing), "effect-audio-fade-easing", palette, cx,
                            RowAction::NextFadeEasing(index), true
                        )))
                    .when_some(match &row.effect { ClipEffect::AudioFade { mode, .. } => Some(*mode), _ => None },
                        |row_ui, mode| row_ui.child(action_button(
                            mode_button_label(mode), "effect-audio-fade-mode", palette, cx,
                            RowAction::NextFadeMode(index), true
                        )))
                    .when_some(match &row.effect { ClipEffect::Distortion { mode, .. } => Some(*mode), _ => None },
                        |row_ui, mode| row_ui.child(action_button(
                            distortion_mode_button_label(mode), "effect-distortion-mode", palette, cx,
                            RowAction::NextDistortionMode(index), true
                        )))
                    .when_some(match row.effect.base() { ClipEffect::Skew { center, .. } => Some(*center), _ => None },
                        |row_ui, center| row_ui.child(action_button(
                            center.label(), "effect-skew-center", palette, cx,
                            RowAction::NextSkewCenter(index), true
                        )))
                    .when_some(match row.effect.base() { ClipEffect::Mosaic { shape, .. } => Some(*shape), _ => None },
                        |row_ui, shape| row_ui.child(action_button(
                            shape.label(), "effect-mosaic-shape", palette, cx,
                            RowAction::NextMosaicShape(index), true
                        )))
                })))
                .when(!matches!(edit.kind, ClipKind::Audio), |content| content
                    .child(div().text_size(px(11.)).child("映像エフェクト"))
                    .child(div().flex().flex_wrap().flex_shrink_0().gap(px(6.)).children(VISUAL_EFFECTS.iter()
                    .chain(crate::standard::catalog(false))
                    .filter(|(_, effect)| effect.supports_visual_kind(edit.kind))
                    .map(|(label, effect)| {
                        action_button(label, label, palette, cx, RowAction::Add(effect.clone()), true)
                    }))))
                .when(edit.audio, |content| content
                    .child(div().text_size(px(11.)).child("音声エフェクト"))
                    .child(div().flex().flex_wrap().flex_shrink_0().gap(px(6.)).children(AUDIO_EFFECTS.iter().chain(crate::standard::catalog(true)).map(|(label, effect)| {
                        action_button(label, label, palette, cx, RowAction::Add(effect.clone()), true)
                    }))))
                .children(edit.error.map(|error| div().text_color(palette.foreground).child(error))))
            .child(div().flex().flex_shrink_0().justify_end().gap(px(6.)).px(px(12.)).pb(px(12.))
                .child(file_button("キャンセル", "cancel-clip-effects", palette, cx.listener(|view, _, window, cx| finish(view, Finish::Cancel, window, cx))))
                .child(file_button("適用", "apply-clip-effects", palette, cx.listener(|view, _, window, cx| finish(view, Finish::Apply, window, cx)))))))
}
