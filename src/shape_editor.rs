use super::{Gallery, file_button, schedule_autosave, selected_clip_in_project};
use crate::document::{AudioSpectrumChannel, AudioSpectrumDataType, AudioSpectrumDirection, AudioSpectrumLayout, AudioSpectrumType, ConcentrationLineStyle, EditCommand, LineCap, LineDashStyle, LineJoin, LineKind, LinePath, LinePoint, LineStyle, Shape, ShapeKind, StarRoundTarget};
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px, rgba};
pub(super) fn kind_label(kind: ShapeKind) -> &'static str {
    match kind {
        ShapeKind::Rectangle => "四角形",
        ShapeKind::Ellipse => "楕円",
        ShapeKind::Triangle => "三角形",
        ShapeKind::Pentagon => "五角形",
        ShapeKind::Hexagon => "六角形",
        ShapeKind::Star => "星形",
        ShapeKind::Background => "背景図形",
        ShapeKind::Arrow => "矢印",
        ShapeKind::Wedge => "くさび形",
        ShapeKind::Fan => "扇形",
        ShapeKind::Superformula => "スーパー多角形",
        ShapeKind::Line => "線",
        ShapeKind::ConcentrationLine => "集中線",
        ShapeKind::AudioSpectrum => "音声波形",
    }
}

pub(super) fn shape_named(name: &str, original: Shape) -> Option<Shape> {
    let kind = [
        ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Triangle, ShapeKind::Pentagon,
        ShapeKind::Hexagon, ShapeKind::Star, ShapeKind::Background, ShapeKind::Arrow, ShapeKind::Wedge,
        ShapeKind::Fan, ShapeKind::Superformula, ShapeKind::Line, ShapeKind::ConcentrationLine, ShapeKind::AudioSpectrum,
    ].into_iter().find(|&kind| kind_label(kind) == name)?;
    if kind == ShapeKind::ConcentrationLine {
        return Some(if original.kind == kind { original } else {
            Shape { kind, width: ConcentrationLineStyle::DEFAULT_SIZE, height: ConcentrationLineStyle::DEFAULT_SIZE,
                color_argb: original.color_argb, ..Shape::default() }
        });
    }
    Some(Shape {
        kind,
        width: if kind == ShapeKind::Background { 100.0 } else { original.width },
        height: if kind == ShapeKind::Background { 100.0 } else { original.height },
        round: round_for_kind(kind, original.kind, original.round),
        star_inflation: if kind == ShapeKind::Star {
            if original.kind == ShapeKind::Star { original.star_inflation } else { 50.0 }
        } else { 50.0 },
        star_round_target: if kind == ShapeKind::Star && original.kind == ShapeKind::Star {
            original.star_round_target
        } else { StarRoundTarget::OuterOnly },
        arrow_length: if kind == ShapeKind::Arrow { original.arrow_length } else { 100.0 },
        arrow_thickness: if kind == ShapeKind::Arrow { original.arrow_thickness } else { 50.0 },
        arrow_bar_shape: if kind == ShapeKind::Arrow { original.arrow_bar_shape } else { Default::default() },
        show_cut_line: matches!(kind, ShapeKind::Wedge | ShapeKind::Fan)
            && original.kind == kind && original.show_cut_line,
        center_angle: if kind == ShapeKind::Fan && original.kind == ShapeKind::Fan { original.center_angle } else { 270.0 },
        center_angle_base: if kind == ShapeKind::Fan && original.kind == ShapeKind::Fan { original.center_angle_base } else { 0.0 },
        superformula_m: if kind == ShapeKind::Superformula { original.superformula_m } else { 4.0 },
        superformula_n: if kind == ShapeKind::Superformula { original.superformula_n } else { 2.5 },
        line_thickness: if kind == ShapeKind::Line { original.line_thickness } else { 6.0 },
        line_style: if kind == ShapeKind::Line { original.line_style } else { LineStyle::default() },
        concentration: ConcentrationLineStyle::default(),
        stroke_thickness: if kind == ShapeKind::Line { None } else { original.stroke_thickness },
        color_argb: original.color_argb,
        ..if kind == ShapeKind::AudioSpectrum { original } else { Shape::default() }
    })
}

fn round_for_kind(kind: ShapeKind, original_kind: ShapeKind, round: f32) -> f32 {
    match kind {
        ShapeKind::Ellipse | ShapeKind::Background => 0.0,
        ShapeKind::Arrow | ShapeKind::Wedge
            if !matches!(original_kind, ShapeKind::Arrow | ShapeKind::Wedge) => 30.0,
        ShapeKind::Arrow => round.min(30.0),
        ShapeKind::Wedge => round.min(100.0),
        ShapeKind::Fan | ShapeKind::Superformula => 0.0,
        _ => round,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_named_normalizes_special_kinds() {
        let original = Shape { width: 240.0, height: 120.0, round: 8.0, color_argb: 0x1234_5678, ..Shape::default() };
        let ellipse = shape_named("楕円", original).unwrap();
        assert_eq!((ellipse.width, ellipse.height, ellipse.round, ellipse.color_argb), (240.0, 120.0, 0.0, 0x1234_5678));

        let background = shape_named("背景図形", original).unwrap();
        assert_eq!((background.width, background.height, background.round), (100.0, 100.0, 0.0));

        let star = shape_named("星形", original).unwrap();
        assert_eq!((star.star_inflation, star.star_round_target), (50.0, StarRoundTarget::OuterOnly));
        let arrow = shape_named("矢印", original).unwrap();
        assert_eq!(arrow.round, 30.0);
        let wedge = shape_named("くさび形", original).unwrap();
        assert_eq!((wedge.round, wedge.show_cut_line), (30.0, false));
        let fan = shape_named("扇形", original).unwrap();
        assert_eq!((fan.round, fan.center_angle, fan.center_angle_base, fan.show_cut_line), (0.0, 270.0, 0.0, false));
        let superformula = Shape {
            kind: ShapeKind::Superformula, superformula_m: 7.0, superformula_n: 3.25, ..original
        };
        assert_eq!(kind_label(superformula.kind), "スーパー多角形");
        let superformula = shape_named("スーパー多角形", superformula).unwrap();
        assert_eq!((superformula.superformula_m, superformula.superformula_n), (7.0, 3.25));
        assert_eq!((shape_named("スーパー多角形", original).unwrap().superformula_m,
            shape_named("スーパー多角形", original).unwrap().superformula_n), (4.0, 2.5));
        let fan = Shape { kind: ShapeKind::Fan, center_angle: 90.0, center_angle_base: 25.0, show_cut_line: true, ..original };
        assert_eq!(shape_named("扇形", fan).unwrap().center_angle, 90.0);
        let converted = shape_named("四角形", fan).unwrap();
        assert_eq!((converted.center_angle, converted.center_angle_base, converted.show_cut_line), (270.0, 0.0, false));
        let wedge = Shape { kind: ShapeKind::Wedge, round: 80.0, show_cut_line: true, ..original };
        let arrow = shape_named("矢印", wedge).unwrap();
        assert_eq!((arrow.round, arrow.show_cut_line), (30.0, false));
        assert_eq!(round_for_kind(ShapeKind::Arrow, ShapeKind::Wedge, 80.0), 30.0);
        assert_eq!(round_for_kind(ShapeKind::Wedge, ShapeKind::Arrow, 30.0), 30.0);
        assert_eq!(round_for_kind(ShapeKind::Wedge, ShapeKind::Wedge, 100.0), 100.0);
        assert_eq!(round_for_kind(ShapeKind::Wedge, ShapeKind::Wedge, 101.0), 100.0);
        assert_eq!(round_for_kind(ShapeKind::Wedge, ShapeKind::Rectangle, 0.0), 30.0);
        let star = Shape { kind: ShapeKind::Star, star_inflation: 35.0, star_round_target: StarRoundTarget::InnerOnly, ..original };
        let star = shape_named("星形", star).unwrap();
        assert_eq!((star.star_inflation, star.star_round_target), (35.0, StarRoundTarget::InnerOnly));
        assert!(shape_named("楕円 ", original).is_none());
        let outlined = Shape { stroke_thickness: Some(2.5), ..original };
        assert!(shape_named("線", outlined).unwrap().validate());
        assert_eq!(shape_named("星形", outlined).unwrap().stroke_thickness, Some(2.5));
    }

    #[test]
    fn custom_line_settings_survive_save_and_reset_on_conversion() {
        let style = LineStyle {
            dash_style: LineDashStyle::Custom, start_cap: LineCap::Square,
            end_cap: LineCap::Triangle, dash_cap: LineCap::Flat, ..Default::default()
        };
        let style = parse_line_style(style, "0, 1.5, 3", "75", "-10.5").unwrap();
        assert_eq!(style.dash_pattern.as_slice(), &[0., 1.5, 3., 1.]);
        assert_eq!((style.length_rate, style.dash_offset), (75., -10.5));
        let line = Shape { kind: ShapeKind::Line, line_style: style, ..Shape::default() };
        assert!(line.validate());
        assert_eq!(secondary_fields(line, ShapeKind::Line), ["0,1.5,3,1", "75", "-10.5"]);
        assert_eq!(secondary_fields(line, ShapeKind::Fan), ["50", "270", "0"]);
        assert_eq!(secondary_fields(line, ShapeKind::Superformula), ["2.5", "270", "0"]);
        let saved = serde_json::to_string(&line).unwrap();
        let restored: Shape = serde_json::from_str(&saved).unwrap();
        assert_eq!(shape_named("線", restored).unwrap(), line);
        let rectangle = shape_named("四角形", line).unwrap();
        assert!(rectangle.validate());
        assert_eq!(rectangle.line_style, LineStyle::default());
        assert!(!Shape { kind: ShapeKind::Rectangle, ..line }.validate());
        let legacy: Shape = serde_json::from_str(
            r#"{"kind":"line","width":100,"height":100,"round":0,"color_argb":4294967295}"#
        ).unwrap();
        assert_eq!(legacy.line_style.start_cap, LineCap::Round);
        assert_eq!(legacy.line_style.dash_style, LineDashStyle::Solid);
        assert_eq!(legacy.line_style.dash_pattern.to_string(), "10,2,1,2");
    }

    #[test]
    fn invalid_line_patterns_and_percentages_are_rejected() {
        let style = LineStyle { dash_style: LineDashStyle::Custom, ..Default::default() };
        for pattern in ["", "-1,2", "0,0", "NaN,1", "1,inf", "1,,2"] {
            assert!(parse_line_style(style, pattern, "100", "0").is_err());
        }
        let full = "1,2,".repeat(16);
        assert!(parse_line_style(style, full.trim_end_matches(','), "100", "0").is_ok());
        assert!(parse_line_style(style, &format!("{full}1"), "100", "0").is_err());
        assert!(parse_line_style(style, "1,2", "-1", "0").is_err());
        assert!(parse_line_style(style, "1,2", "100000", "-100000").is_ok());
        assert!(parse_line_style(style, "1,2", "100001", "0").is_err());
        assert!(parse_line_style(style, "1,2", "100", "-100001").is_err());
        assert!(parse_line_style(LineStyle::default(), "invalid", "100", "0").is_ok());
    }

    #[test]
    fn superformula_animation_blocks_switching_away_only() {
        assert!(!superformula_animation_blocks(ShapeKind::Superformula, true, true));
        assert!(superformula_animation_blocks(ShapeKind::Star, true, false));
        assert!(superformula_animation_blocks(ShapeKind::Star, false, true));
        assert!(!superformula_animation_blocks(ShapeKind::Star, false, false));
        assert_eq!(superformula_parameter("invalid", 7.0, true), Some(7.0));
        assert_eq!(superformula_parameter("3.5", 7.0, false), Some(3.5));
        assert_eq!(superformula_parameter("invalid", 7.0, false), None);
    }

    #[test]
    fn stroke_thickness_accepts_blank_and_bounded_decimals() {
        assert_eq!(parse_stroke_thickness(""), Some(None));
        assert_eq!(parse_stroke_thickness("  "), Some(None));
        assert_eq!(parse_stroke_thickness("0"), Some(Some(0.0)));
        assert_eq!(parse_stroke_thickness("12.5"), Some(Some(12.5)));
        assert_eq!(parse_stroke_thickness("100000"), Some(Some(100000.0)));
        assert_eq!(parse_stroke_thickness("-0.1"), None);
        assert_eq!(parse_stroke_thickness("100000.1"), None);
        assert_eq!(parse_stroke_thickness("abc"), None);
    }
}


pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    clip_id: u64,
    shape: Shape,
    animated_stroke: bool,
    animated_line_length: bool,
    animated_line_offset: bool,
    animated_line_thickness: bool,
    animated_width: bool,
    animated_height: bool,
    animated_center_angle: bool,
    animated_center_angle_base: bool,
    animated_superformula_m: bool,
    animated_superformula_n: bool,
    animated_round: bool,
    animated_dent: bool,
    inputs: [(Entity<TextInput>, Subscription); 18],
    line_path: LinePath,
    custom_line_path: bool,
    node: usize,
    point_fields: [(Entity<TextInput>, Subscription); 5],
    path_miter: (Entity<TextInput>, Subscription),
    path_fill: (Entity<TextInput>, Subscription),
    path_frame: u64,
    picker: super::item_color_editor::Picker,
    error: Option<String>,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.inputs.iter().chain(&self.point_fields).chain([&self.path_miter, &self.path_fill])
            .any(|(input, _)| input.read(cx).is_composing())
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return };
    let Some(shape) = clip.geometry().copied() else { return };
    let line_path = clip.line_path.as_deref().cloned().unwrap_or_else(|| LinePath::straight(shape.width));
    let custom_line_path = clip.line_path.is_some();
    let path_frame = view.project.current_frame.clamp(clip.start_frame, clip.start_frame + clip.duration_frames);
    let clip_id = clip.id;
    let animated_stroke = !clip.stroke_keyframes.is_empty();
    let animated_line_length = !clip.line_length_rate_keyframes.is_empty();
    let animated_line_offset = !clip.line_dash_offset_keyframes.is_empty();
    let animated_line_thickness = !clip.line_thickness_keyframes.is_empty();
    let animated_width = !clip.width_keyframes.is_empty();
    let animated_height = !clip.height_keyframes.is_empty();
    let animated_center_angle = !clip.center_angle_keyframes.is_empty();
    let animated_center_angle_base = !clip.center_angle_base_keyframes.is_empty();
    let animated_superformula_m = clip.supports_superformula() && !clip.superformula_m_keyframes.is_empty();
    let animated_superformula_n = clip.supports_superformula() && !clip.superformula_n_keyframes.is_empty();
    let animated_round = !clip.round_keyframes.is_empty();
    let animated_dent = !clip.dent_keyframes.is_empty();
    let extra = match shape.kind {
        ShapeKind::Arrow => shape.arrow_length,
        ShapeKind::Line => shape.line_thickness,
        ShapeKind::Superformula => shape.superformula_m,
        ShapeKind::ConcentrationLine => shape.concentration.density,
        ShapeKind::AudioSpectrum => shape.audio_spectrum_frequency_resolution,
        _ => shape.star_inflation,
    };
    let [secondary, first_percent, second_percent] = secondary_fields(shape, shape.kind);
    let fields = [
        shape.width.to_string(),
        if shape.kind == ShapeKind::ConcentrationLine { shape.concentration.speed } else { shape.height }.to_string(),
        shape.round.to_string(),
        format!("{:08X}", shape.color_argb), extra.to_string(),
        secondary, shape.stroke_thickness.map_or_else(String::new, |value| value.to_string()),
        first_percent, second_percent,
        clip.source.clone().unwrap_or_default(),
        shape.audio_spectrum_volume.to_string(),
        shape.audio_spectrum_content_offset.to_string(),
        shape.audio_spectrum_duration.to_string(), shape.audio_spectrum_waveform_resolution.to_string(),
        shape.audio_spectrum_frequency_range.to_string(), shape.audio_spectrum_frequency_position.to_string(),
        shape.audio_spectrum_smooth.to_string(), shape.audio_spectrum_block_height.to_string(),
    ];
    let mut input = |value: String| {
        let input = cx.new(|cx| TextInput::new(value, view.theme, cx));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            TextInputEvent::Submit => apply(view, window, cx),
            TextInputEvent::Cancel => cancel(view, window, cx),
        });
        (input, subscription)
    };
    let inputs = fields.map(&mut input);
    let point_fields = line_path.points[0].at(path_frame).map(|v| input(v.to_string()));
    let path_miter = input(line_path.miter_at(path_frame).to_string());
    let path_fill = input(format!("{:08X}", line_path.fill_argb));
    let picker = super::item_color_editor::Picker::new(&inputs[3].0, cx);
    let focus = cx.focus_handle();
    let initial = if custom_line_path { &point_fields[0] }
        else if shape.kind == ShapeKind::Background || animated_width { &inputs[3] } else { &inputs[0] };
    window.focus(&initial.0.read(cx).focus_handle(cx));
    view.shape_edit = Some(Edit { focus, clip_id, shape, animated_stroke, animated_width, animated_height,
        animated_line_length, animated_line_offset, animated_line_thickness,
        animated_center_angle, animated_center_angle_base, animated_superformula_m, animated_superformula_n,
        animated_round, animated_dent, inputs, line_path, custom_line_path,
        node: 0, point_fields, path_miter, path_fill, path_frame, picker, error: None });
    cx.notify();
}

impl Edit {
    fn save_point(&mut self, cx: &App) -> Result<(), String> {
        let point = &mut self.line_path.points[self.node];
        let old = point.at(self.path_frame);
        let count = if self.line_path.kind == LineKind::CubicBezier { 5 } else { 2 };
        for (i, (field, _)) in self.point_fields.iter().take(count).enumerate() {
            let value = crate::input_number(field.read(cx).text())
                .filter(|v| ((if i < 3 { -100000. } else { 0. })..=100000.).contains(v))
                .ok_or("操作点の値が範囲外です。")?;
            if value != old[i] { point.set(i, self.path_frame, value)?; }
        }
        Ok(())
    }

    fn show_point(&mut self, cx: &mut Context<Gallery>) {
        let values = self.line_path.points[self.node].at(self.path_frame);
        for ((field, _), v) in self.point_fields.iter().zip(values) {
            field.update(cx, |input, cx| input.set_text(v.to_string(), cx));
        }
        self.error = None;
        cx.notify();
    }
}

fn edit_point(edit: &mut Edit, action: &str, cx: &mut Context<Gallery>) {
    if let Err(error) = edit.save_point(cx) {
        edit.error = Some(error);
        cx.notify();
        return;
    }
    let points = &mut edit.line_path.points;
    match action {
        "前" => edit.node = edit.node.saturating_sub(1),
        "次" => edit.node = (edit.node + 1).min(points.len() - 1),
        "追加" => {
            let a = points[edit.node].at(edit.path_frame);
            let b = points.get(edit.node + 1).or_else(|| edit.line_path.closed.then(|| &points[0]));
            let [x, y] = b.map_or([a[0] + 40., a[1]], |p| {
                let b = p.at(edit.path_frame);
                [(a[0]+b[0])/2., (a[1]+b[1])/2.]
            });
            let mut p = LinePoint::default();
            p.values[..2].copy_from_slice(&[x, y]);
            edit.node += 1;
            points.insert(edit.node, p);
        }
        "削除" if points.len() > 2 => {
            points.remove(edit.node);
            edit.node = edit.node.min(points.len() - 1);
        }
        _ => return,
    }
    edit.show_point(cx);
}

fn secondary_fields(shape: Shape, kind: ShapeKind) -> [String; 3] {
    if kind == ShapeKind::ConcentrationLine {
        let style = shape.concentration;
        [style.thickness.to_string(), style.length.to_string(), style.center_width.to_string()]
    } else if kind == ShapeKind::Line {
        let style = shape.line_style;
        [style.dash_pattern.to_string(), style.length_rate.to_string(), style.dash_offset.to_string()]
    } else {
        let secondary = if kind == ShapeKind::Superformula { shape.superformula_n }
            else if kind == ShapeKind::AudioSpectrum { shape.audio_spectrum_thickness }
            else { shape.arrow_thickness };
        let first = if kind == ShapeKind::AudioSpectrum { shape.audio_spectrum_blocks } else { shape.center_angle };
        let second = if kind == ShapeKind::AudioSpectrum { shape.audio_spectrum_block_width } else { shape.center_angle_base };
        [secondary.to_string(), first.to_string(), second.to_string()]
    }
}

fn change_kind(view: &mut Gallery, kind: ShapeKind, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.shape_edit else { return };
    if (edit.animated_width || edit.animated_height)
        && !kind.supports_dimensions() {
        edit.error = Some("幅または高さのアニメーションを解除してから変更してください。".into());
        cx.notify();
        return;
    }
    if edit.animated_round && !kind.supports_round() {
        edit.error = Some("角丸のアニメーションを解除してから対応する図形以外に変更してください。".into());
        cx.notify();
        return;
    }
    if edit.animated_dent && !matches!(kind, ShapeKind::Arrow | ShapeKind::Wedge) {
        edit.error = Some("へこみのアニメーションを解除してから矢印またはくさび形以外に変更してください。".into());
        cx.notify();
        return;
    }
    if (edit.animated_center_angle || edit.animated_center_angle_base) && kind != ShapeKind::Fan {
        edit.error = Some("中心角のアニメーションを解除してから扇形以外に変更してください。".into());
        cx.notify();
        return;
    }
    if superformula_animation_blocks(kind, edit.animated_superformula_m, edit.animated_superformula_n) {
        edit.error = Some("頂点数または丸みのアニメーションを解除してからスーパー多角形以外に変更してください。".into());
        cx.notify();
        return;
    }
    if edit.animated_stroke && !kind.supports_stroke() {
        edit.error = Some("変更する前に、描画欄で輪郭線のアニメーションを解除してください。".into());
        cx.notify();
        return;
    }
    if (edit.animated_line_length || edit.animated_line_offset || edit.animated_line_thickness) && kind != ShapeKind::Line {
        edit.error = Some("変更する前に、描画欄で線のアニメーションを解除してください。".into());
        cx.notify();
        return;
    }
    edit.error = None;
    if edit.shape.kind == ShapeKind::Background && kind != ShapeKind::Background {
        edit.shape.width = 100.0;
        edit.shape.height = 100.0;
        edit.inputs[0].0.update(cx, |input, cx| input.set_text("100", cx));
        edit.inputs[1].0.update(cx, |input, cx| input.set_text("100", cx));
    }
    if matches!(edit.shape.kind, ShapeKind::Wedge | ShapeKind::Fan) && kind != edit.shape.kind {
        edit.shape.show_cut_line = false;
    }
    if edit.shape.kind == kind { cx.notify(); return; }
    if kind == ShapeKind::ConcentrationLine {
        edit.inputs[0].0.update(cx, |input, cx| input.set_text(ConcentrationLineStyle::DEFAULT_SIZE.to_string(), cx));
        edit.inputs[1].0.update(cx, |input, cx| input.set_text(edit.shape.concentration.speed.to_string(), cx));
    } else if edit.shape.kind == ShapeKind::ConcentrationLine {
        let size = edit.inputs[0].0.read(cx).text().to_owned();
        edit.inputs[1].0.update(cx, |input, cx| input.set_text(size, cx));
    }
    if matches!(kind, ShapeKind::Ellipse | ShapeKind::Background | ShapeKind::Fan | ShapeKind::Superformula | ShapeKind::ConcentrationLine) {
        edit.shape.round = 0.0;
        edit.inputs[2].0.update(cx, |input, cx| input.set_text("0", cx));
    } else {
        let round = round_for_kind(kind, edit.shape.kind, edit.shape.round);
        if round != edit.shape.round {
            edit.shape.round = round;
            edit.inputs[2].0.update(cx, |input, cx| input.set_text(round.to_string(), cx));
        }
    }
    let extra = match kind {
        ShapeKind::Arrow => edit.shape.arrow_length,
        ShapeKind::Line => edit.shape.line_thickness,
        ShapeKind::Superformula => edit.shape.superformula_m,
        ShapeKind::ConcentrationLine => edit.shape.concentration.density,
        ShapeKind::AudioSpectrum => edit.shape.audio_spectrum_frequency_resolution,
        _ => edit.shape.star_inflation,
    };
    edit.inputs[4].0.update(cx, |input, cx| input.set_text(extra.to_string(), cx));
    for (index, value) in [5, 7, 8].into_iter().zip(secondary_fields(edit.shape, kind)) {
        edit.inputs[index].0.update(cx, |input, cx| input.set_text(value, cx));
    }
    edit.shape.kind = kind;
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.shape_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn apply(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.shape_edit.as_mut() else { return };
    if edit.is_composing(cx) { return; }
    if edit.shape.kind == ShapeKind::Line && edit.custom_line_path
        && let Err(error) = edit.save_point(cx) {
        edit.error = Some(error);
        cx.notify();
        return;
    }
    let values = edit.inputs.each_ref().map(|(input, _)| input.read(cx).text().to_owned());
    let mut invalid = || {
        edit.error = Some("入力値が範囲外です。色は #RRGGBB または #AARRGGBB で入力してください。".into());
        cx.notify();
    };
    let color = values[3].trim();
    let prefixed;
    let color = if color.starts_with('#') { color } else {
        prefixed = format!("#{color}");
        &prefixed
    };
    let Some(color_argb) = crate::ymmp::parse_argb_hex(color) else { invalid(); return };
    let (width, height, round) = if edit.shape.kind == ShapeKind::Background {
        (100.0, 100.0, 0.0)
    } else if edit.shape.kind == ShapeKind::ConcentrationLine {
        let Some(size) = crate::input_number(&values[0]) else { invalid(); return };
        (size, size, 0.)
    } else {
        let width = if edit.animated_width { edit.shape.width } else {
            let Some(width) = crate::input_number(&values[0]) else { invalid(); return };
            width
        };
        let height = if edit.animated_height { edit.shape.height } else {
            let Some(height) = crate::input_number(&values[1]) else { invalid(); return };
            height
        };
        let round = if matches!(edit.shape.kind, ShapeKind::Ellipse | ShapeKind::Fan | ShapeKind::Superformula) {
            0.0
        } else if edit.animated_round || edit.animated_dent {
            edit.shape.round
        } else {
            let Some(round) = crate::input_number(&values[2]) else { invalid(); return };
            round
        };
        (width, height, round)
    };
    let (star_inflation, star_round_target) = if edit.shape.kind == ShapeKind::Star {
        let Some(inflation) = crate::input_number(&values[4]) else { invalid(); return };
        (inflation, edit.shape.star_round_target)
    } else { (50.0, StarRoundTarget::OuterOnly) };
    let stroke_thickness = if !edit.shape.kind.supports_stroke() {
        None
    } else {
        let Some(stroke_thickness) = parse_stroke_thickness(&values[6]) else {
            edit.error = Some("輪郭線の太さは 0～100000 px の数値か空欄にしてください。".into());
            cx.notify();
            return;
        };
        stroke_thickness
    };
    let (arrow_length, arrow_thickness, line_thickness) = match edit.shape.kind {
        ShapeKind::Arrow => {
            let (Some(length), Some(thickness)) = (
                crate::input_number(&values[4]), crate::input_number(&values[5]),
            ) else { invalid(); return };
            (length, thickness, 6.0)
        }
        ShapeKind::Line => {
            let thickness = if edit.animated_line_thickness { edit.shape.line_thickness } else {
                let Some(thickness) = crate::input_number(&values[4]) else { invalid(); return };
                thickness
            };
            (100.0, 50.0, thickness)
        }
        _ => (100.0, 50.0, Shape::default().line_thickness),
    };
    let line_style = if edit.shape.kind == ShapeKind::Line {
        match parse_line_style(edit.shape.line_style, &values[5], &values[7], &values[8]) {
            Ok(style) => style,
            Err(message) => {
                edit.error = Some(message);
                cx.notify();
                return;
            }
        }
    } else { LineStyle::default() };
    let arrow_bar_shape = if edit.shape.kind == ShapeKind::Arrow { edit.shape.arrow_bar_shape } else { Default::default() };
    let (center_angle, center_angle_base) = if edit.shape.kind == ShapeKind::Fan {
        let center_angle = if edit.animated_center_angle { edit.shape.center_angle } else {
            let Some(value) = crate::input_number(&values[7]) else { invalid(); return };
            value
        };
        let center_angle_base = if edit.animated_center_angle_base { edit.shape.center_angle_base } else {
            let Some(value) = crate::input_number(&values[8]) else { invalid(); return };
            value
        };
        (center_angle, center_angle_base)
    } else { (270.0, 0.0) };
    let (superformula_m, superformula_n) = if edit.shape.kind == ShapeKind::Superformula {
        let Some(m) = superformula_parameter(&values[4], edit.shape.superformula_m, edit.animated_superformula_m) else { invalid(); return };
        let Some(n) = superformula_parameter(&values[5], edit.shape.superformula_n, edit.animated_superformula_n) else { invalid(); return };
        (m, n)
    } else { (4., 2.5) };
    let concentration = if edit.shape.kind == ShapeKind::ConcentrationLine {
        let [Some(density), Some(thickness), Some(length), Some(center_width), Some(speed)] =
            [4, 5, 7, 8, 1].map(|i| crate::input_number(&values[i])) else { invalid(); return };
        ConcentrationLineStyle { density, thickness, length, center_width, speed }
    } else { ConcentrationLineStyle::default() };
    if edit.shape.kind == ShapeKind::AudioSpectrum {
        let [Some(frequency_resolution), Some(thickness), Some(blocks), Some(block_width),
            Some(volume), Some(offset), Some(duration), Some(resolution), Some(range), Some(position),
            Some(smooth), Some(block_height)] = [4, 5, 7, 8, 10, 11, 12, 13, 14, 15, 16, 17]
            .map(|i| crate::input_number(&values[i])) else { invalid(); return };
        edit.shape.audio_spectrum_volume = volume;
        edit.shape.audio_spectrum_content_offset = offset;
        edit.shape.audio_spectrum_frequency_resolution = frequency_resolution;
        edit.shape.audio_spectrum_thickness = thickness;
        edit.shape.audio_spectrum_blocks = blocks;
        edit.shape.audio_spectrum_block_width = block_width;
        edit.shape.audio_spectrum_block_height = block_height;
        edit.shape.audio_spectrum_duration = duration;
        edit.shape.audio_spectrum_waveform_resolution = resolution;
        edit.shape.audio_spectrum_frequency_range = range;
        edit.shape.audio_spectrum_frequency_position = position;
        edit.shape.audio_spectrum_smooth = smooth;
    }
    let shape = Shape {
        width, height, round, color_argb, star_inflation, star_round_target, concentration,
        arrow_length, arrow_thickness, arrow_bar_shape, center_angle, center_angle_base,
        superformula_m, superformula_n,
        show_cut_line: matches!(edit.shape.kind, ShapeKind::Wedge | ShapeKind::Fan) && edit.shape.show_cut_line,
        line_thickness, line_style, stroke_thickness, kind: edit.shape.kind,
        ..if edit.shape.kind == ShapeKind::AudioSpectrum { edit.shape } else { Shape::default() }
    };
    if !shape.validate() { invalid(); return; }
    let line_path = if shape.kind == ShapeKind::Line && edit.custom_line_path {
        let mut path = edit.line_path.clone();
        let miter_text = edit.path_miter.0.read(cx).text().to_owned();
        let fill_text = edit.path_fill.0.read(cx).text().to_owned();
        let Some(miter) = crate::input_number(&miter_text).filter(|value| (0.0..=100_000.0).contains(value)) else {
            edit.error = Some("マイター制限は0～100000%で入力してください。".into());
            cx.notify();
            return;
        };
        let fill_hex = fill_text.trim().trim_start_matches('#');
        let Ok(fill_argb) = u32::from_str_radix(fill_hex, 16) else {
            edit.error = Some("塗り色は #AARRGGBB の16進数で入力してください。".into());
            cx.notify();
            return;
        };
        if fill_hex.len() != 8 {
            edit.error = Some("塗り色は #AARRGGBB の16進数で入力してください。".into());
            cx.notify();
            return;
        }
        path.fill_argb = fill_argb;
        if path.miter_at(edit.path_frame) != miter {
            if let Err(message) = path.set_miter(edit.path_frame, miter) {
                edit.error = Some(message);
                cx.notify();
                return;
            }
        }
        if !path.validate() {
            edit.error = Some("操作点が無効です。".into());
            cx.notify();
            return;
        }
        Some(Box::new(path))
    } else { None };
    let valid_size = if let Some(path) = &line_path {
        let [w, h] = crate::shape_raster::path::size(path, edit.path_frame, shape.line_thickness);
        crate::shape_raster::validate_size(w, h)
    } else { crate::shape_raster::raster_height(shape).map(|_| ()) };
    if let Err(error) = valid_size {
        edit.error = Some(error.into());
        cx.notify();
        return;
    }
    let clip_id = edit.clip_id;
    let Some(clip) = view.project.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == clip_id) else { return };
    let shape_changed = clip.geometry().copied() != Some(shape);
    let path_changed = clip.line_path.as_deref() != line_path.as_deref();
    let source = (shape.kind == ShapeKind::AudioSpectrum && !values[9].trim().is_empty())
        .then(|| values[9].trim().to_owned());
    let source_changed = clip.shape.is_some() && clip.source != source;
    if source_changed && let Some(file) = &source
        && !matches!(crate::probe_import_media(std::path::Path::new(file)), Ok((crate::document::ClipKind::Audio | crate::document::ClipKind::Video, _, _))) {
        edit.error = Some("音源ファイルを開けません。パスを確認してください。".into());
        cx.notify();
        return;
    }
    if !shape_changed && !path_changed && !source_changed {
        cancel(view, window, cx);
        return;
    }
    let shape_command = || match clip.layer_item.as_ref() {
        Some(crate::document::LayerItem::Effect { invert, blur, .. }) => EditCommand::SetLayerItem {
            clip_id, item: crate::document::LayerItem::Effect { mask: shape, invert: *invert, blur: *blur },
        },
        _ => EditCommand::SetClipShape { clip_id, shape },
    };
    let path_command = |path| EditCommand::SetLinePath { clip_id, path };
    let mut commands = Vec::new();
    if source_changed && source.is_none() {
        commands.push(EditCommand::SetSpectrumSource { clip_id, source: None });
    }
    if path_changed && line_path.is_none() { commands.push(path_command(None)); }
    if shape_changed { commands.push(shape_command()); }
    if path_changed && line_path.is_some() { commands.push(path_command(line_path)); }
    if source_changed && source.is_some() {
        commands.push(EditCommand::SetSpectrumSource { clip_id, source });
    }
    let command = if commands.len() == 1 { commands.pop().unwrap() } else { EditCommand::Batch(commands) };
    if view.history.execute(&mut view.project, command).is_err() {
        edit.error = Some("図形を更新できませんでした。".into());
        cx.notify();
        return;
    }
    view.shape_edit = None;
    view.status = "Shape updated";
    schedule_autosave(view, cx);
    window.focus(&view.focus_handle);
    cx.notify();
}

pub(super) fn property(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let Some((_, clip)) = selected_clip_in_project(view) else {
        return div().into_any_element();
    };
    if clip.shape.is_none() { return div().into_any_element(); }
    div().flex().items_center().justify_between().px(px(8.)).py(px(4.))
        .child("図形")
        .child(file_button("図形を編集…", "edit-clip-shape", palette,
            cx.listener(|view, _, window, cx| open(view, window, cx))))
        .into_any_element()
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let kind = edit.shape.kind;
    let input = |index: usize| {
        let bounds = match (kind, index) {
            (_, 3 | 9) | (ShapeKind::Line, 5) => None,
            (ShapeKind::ConcentrationLine, 0) => Some((0., f64::from(ConcentrationLineStyle::MAX_SIZE), 1.)),
            (ShapeKind::ConcentrationLine, _) => Some((0., 100., 1.)),
            (_, 0 | 1) | (ShapeKind::Line, 2) => Some((0., 8192., 1.)),
            (ShapeKind::Arrow, 2) => Some((0., 30., 1.)),
            (ShapeKind::Wedge, 2) | (ShapeKind::Arrow, 5) | (ShapeKind::Star, 4)
            | (ShapeKind::AudioSpectrum, 13..=16) => Some((0., 100., 1.)),
            (ShapeKind::Superformula, 4 | 5) => Some((0., 100., 0.1)),
            (ShapeKind::Fan, 7) => Some((0., 360., 1.)),
            (ShapeKind::Fan, 8) => Some((-100., 100., 1.)),
            (ShapeKind::Line, 8) => Some((-100000., 100000., 1.)),
            (ShapeKind::AudioSpectrum, 4) => Some((0., 1000., 1.)),
            (ShapeKind::AudioSpectrum, 7) => Some((1., 100000., 1.)),
            (ShapeKind::AudioSpectrum, 10) => Some((0., 10000., 1.)),
            (ShapeKind::AudioSpectrum, 11) => Some((f64::from(f32::MIN), f64::from(f32::MAX), 0.1)),
            (ShapeKind::AudioSpectrum, 12) => Some((0., 10., 0.1)),
            _ => Some((0., 100000., 1.)),
        };
        (&edit.inputs[index].0, bounds)
    };
    let round_label = match kind {
        ShapeKind::Arrow => "へこみ（0～30%）",
        ShapeKind::Wedge => "へこみ（0～100%）",
        _ => "角丸",
    };
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("shape-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(420.)).max_w_full().max_h_full().flex().flex_col().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header("図形を編集", theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().id("shape-fields").flex().flex_col().min_h_0().overflow_y_scroll().gap(px(10.)).p(px(12.)).text_size(px(12.))
                .child(div().flex().flex_col().gap(px(4.))
                    .child("種類")
                    .child(div().flex().flex_wrap().gap(px(4.)).children([
                        ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Triangle, ShapeKind::Pentagon,
                        ShapeKind::Hexagon, ShapeKind::Star, ShapeKind::Background, ShapeKind::Arrow, ShapeKind::Wedge,
                        ShapeKind::Fan, ShapeKind::Superformula, ShapeKind::Line, ShapeKind::ConcentrationLine, ShapeKind::AudioSpectrum,
                    ].into_iter().map(|choice| {
                        let label = kind_label(choice);
                        let text = if kind == choice { format!("✓ {label}") } else { label.to_owned() };
                        controls::button(label, text, theme).w(px(92.)).min_w_0()
                            .on_click(cx.listener(move |view, _, _, cx| change_kind(view, choice, cx)))
                    }))))
                .when(kind == ShapeKind::ConcentrationLine, |form| form
                    .child(shape_input_row(cx, "サイズ（px）", input(0)))
                    .child(shape_input_row(cx, "密度（%）", input(4)))
                    .child(shape_input_row(cx, "太さ（%）", input(5)))
                    .child(shape_input_row(cx, "長さ（%）", input(7)))
                    .child(shape_input_row(cx, "中心幅（%）", input(8)))
                    .child(shape_input_row(cx, "速さ（0～100）", input(1))))
                .when(kind == ShapeKind::AudioSpectrum, |form| form
                    .child(shape_input_row(cx, "音源ファイルのパス", input(9)))
                    .child(shape_input_row(cx, "音量（%）", input(10)))
                    .child(shape_input_row(cx, "開始位置（秒）", input(11)))
                    .child(shape_choices("データ", edit.shape.audio_spectrum_data_type, [
                        (AudioSpectrumDataType::Spectrum, "スペクトラム"), (AudioSpectrumDataType::Waveform, "波形"),
                    ], |s, v| s.audio_spectrum_data_type = v, palette, cx))
                    .child(shape_choices("チャンネル", edit.shape.audio_spectrum_channel, [
                        (AudioSpectrumChannel::Both, "両方"), (AudioSpectrumChannel::Left, "左"), (AudioSpectrumChannel::Right, "右"),
                    ], |s, v| s.audio_spectrum_channel = v, palette, cx))
                    .when_else(edit.shape.audio_spectrum_data_type == AudioSpectrumDataType::Waveform,
                        |form| form.child(shape_input_row(cx, "表示時間（秒）", input(12)))
                            .child(shape_input_row(cx, "波形分解能（%）", input(13)))
                            .child(shape_choices("絶対値", edit.shape.audio_spectrum_absolute, [(false, "オフ"), (true, "オン")],
                                |s, v| s.audio_spectrum_absolute = v, palette, cx)),
                        |form| form.child(shape_input_row(cx, "周波数分解能", input(4)))
                            .child(shape_input_row(cx, "周波数範囲（%）", input(14)))
                            .child(shape_input_row(cx, "周波数位置（%）", input(15)))
                            .child(shape_input_row(cx, "滑らかさ", input(16))))
                    .child(shape_choices("種類", edit.shape.audio_spectrum_type, [
                        (AudioSpectrumType::Bar, "棒"), (AudioSpectrumType::Blocks, "箱"), (AudioSpectrumType::Bezier, "曲線"),
                    ], |s, v| s.audio_spectrum_type = v, palette, cx))
                    .child(shape_choices("配置", edit.shape.audio_spectrum_layout, [
                        (AudioSpectrumLayout::Linear, "直線"), (AudioSpectrumLayout::Circular, "円形"),
                    ], |s, v| s.audio_spectrum_layout = v, palette, cx))
                    .child(shape_choices("方向", edit.shape.audio_spectrum_direction, [
                        (AudioSpectrumDirection::Upward, "上・外"), (AudioSpectrumDirection::Downward, "下・内"), (AudioSpectrumDirection::Both, "両方向"),
                    ], |s, v| s.audio_spectrum_direction = v, palette, cx))
                    .when(edit.shape.audio_spectrum_type == AudioSpectrumType::Bezier, |form| form
                        .child(shape_choices("線のみ", edit.shape.audio_spectrum_line_only, [(false, "オフ"), (true, "オン")],
                            |s, v| s.audio_spectrum_line_only = v, palette, cx)))
                    .when(edit.shape.audio_spectrum_type == AudioSpectrumType::Bar ||
                        (edit.shape.audio_spectrum_type == AudioSpectrumType::Bezier && edit.shape.audio_spectrum_line_only),
                        |form| form.child(shape_input_row(cx, "太さ（px）", input(5))))
                    .when(edit.shape.audio_spectrum_type == AudioSpectrumType::Blocks, |form| form
                        .child(shape_input_row(cx, "ブロック数", input(7)))
                        .child(shape_input_row(cx, "ブロック幅（px）", input(8)))
                        .child(shape_input_row(cx, "ブロック高さ（px）", input(17)))
                        .child(shape_choices("先端のみ", edit.shape.audio_spectrum_edge_only, [(false, "オフ"), (true, "オン")],
                            |s, v| s.audio_spectrum_edge_only = v, palette, cx))))
                .when(kind == ShapeKind::Line, |form| form.child(line_controls(edit, palette, cx)))
                .when(!matches!(kind, ShapeKind::Background | ShapeKind::ConcentrationLine) && !(kind == ShapeKind::Line && edit.custom_line_path) && !edit.animated_width, |form| form
                    .child(shape_input_row(cx, "幅", input(0))))
                .when(!matches!(kind, ShapeKind::Background | ShapeKind::ConcentrationLine | ShapeKind::Line) && !edit.animated_height, |form| form
                    .child(shape_input_row(cx, "高さ", input(1))))
                .when(!matches!(kind, ShapeKind::Background | ShapeKind::ConcentrationLine | ShapeKind::Ellipse | ShapeKind::Fan | ShapeKind::Superformula | ShapeKind::Line | ShapeKind::AudioSpectrum)
                    && !edit.animated_round && !edit.animated_dent, |form| form
                    .child(shape_input_row(cx, round_label, input(2))))
                .when(edit.animated_round || edit.animated_dent, |form| form
                    .child(div().text_color(palette.muted).child(if edit.animated_round {
                        "角丸は「描画」欄でキーフレームを編集できます。"
                    } else { "へこみは「描画」欄でキーフレームを編集できます。" })))
                .when(kind == ShapeKind::Background, |form| form
                    .child(div().text_color(palette.muted).child("背景図形は包含するシーンの寸法に合わせて表示されます。")))
                .when(kind == ShapeKind::Arrow, |form| form
                    .child(shape_input_row(cx, "棒線の長さ（%）", input(4)))
                    .child(shape_input_row(cx, "棒線の太さ（%）", input(5)))
                    .child(div().flex().items_center().gap(px(4.)).child("棒線の形")
                        .children([
                            (crate::document::ArrowBarShape::Triangle, "三角形", "arrow-triangle"),
                            (crate::document::ArrowBarShape::Rectangle, "四角形", "arrow-rectangle"),
                            (crate::document::ArrowBarShape::Arrow, "矢印", "arrow-arrow"),
                        ].into_iter().map(|(bar, label, id)| {
                            let text = if edit.shape.arrow_bar_shape == bar { format!("✓ {label}") } else { label.to_owned() };
                            controls::button(id, text, theme).flex_1().on_click(cx.listener(move |view, _, _, cx| {
                                if let Some(edit) = &mut view.shape_edit { edit.shape.arrow_bar_shape = bar; cx.notify(); }
                            }))
                        }))))
                .when(matches!(kind, ShapeKind::Wedge | ShapeKind::Fan), |form| form
                    .child(controls::button("wedge-cut-line", if edit.shape.show_cut_line { "✓ 切れ込み線" } else { "切れ込み線" }, theme)
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(edit) = &mut view.shape_edit {
                                edit.shape.show_cut_line = !edit.shape.show_cut_line;
                                cx.notify();
                            }
                        }))))
                .when(kind == ShapeKind::Fan && !edit.animated_center_angle, |form| form.child(shape_input_row(cx, "中心角（°）", input(7))))
                .when(kind == ShapeKind::Fan && !edit.animated_center_angle_base, |form| form.child(shape_input_row(cx, "中心角基準（%）", input(8))))
                .when(kind == ShapeKind::Fan && (edit.animated_center_angle || edit.animated_center_angle_base), |form|
                    form.child("中心角は「描画」欄でキーフレームを編集できます。"))
                .when(kind == ShapeKind::Superformula && !edit.animated_superformula_m, |form|
                    form.child(shape_input_row(cx, "頂点数", input(4))))
                .when(kind == ShapeKind::Superformula && !edit.animated_superformula_n, |form|
                    form.child(shape_input_row(cx, "丸み", input(5))))
                .when(kind == ShapeKind::Superformula && (edit.animated_superformula_m || edit.animated_superformula_n), |form|
                    form.child("頂点数と丸みは「描画」欄でキーフレームを編集できます。"))
                .when(kind == ShapeKind::Line, |form| {
                    let style = edit.shape.line_style;
                    let caps = [(LineCap::Flat, "平端"), (LineCap::Square, "四角"),
                        (LineCap::Round, "丸"), (LineCap::Triangle, "三角")];
                    form.when(!edit.animated_line_thickness, |form| form.child(shape_input_row(cx, "線の太さ（px）", input(4))))
                        .when(edit.animated_line_thickness || edit.animated_line_offset || edit.animated_line_length,
                            |form| form.child("アニメーション中の項目は「描画」欄で編集できます。"))
                        .child(shape_choices("線種", style.dash_style, [
                            (LineDashStyle::Solid, "実線"), (LineDashStyle::Dash, "破線"),
                            (LineDashStyle::Dot, "点線"), (LineDashStyle::DashDot, "一点鎖線"),
                            (LineDashStyle::DashDotDot, "二点鎖線"), (LineDashStyle::Custom, "カスタム"),
                        ], |s, value| s.line_style.dash_style = value, palette, cx))
                        .when(style.dash_style == LineDashStyle::Custom, |form| form
                            .child(shape_input_row(cx, "破線パターン", input(5)))
                            .child(div().text_color(palette.muted).child("線と空白の長さを線幅の倍数で指定します。例：10,2,1,2")))
                        .when(!edit.animated_line_length, |form| form.child(shape_input_row(cx, "長さ（%）", input(7))))
                        .when(!edit.animated_line_offset, |form| form.child(shape_input_row(cx, "オフセット（%）", input(8))))
                        .child(shape_choices("始点", style.start_cap, caps, |s, value| s.line_style.start_cap = value, palette, cx))
                        .child(shape_choices("終点", style.end_cap, caps, |s, value| s.line_style.end_cap = value, palette, cx))
                        .child(shape_choices("破線の端", style.dash_cap, caps, |s, value| s.line_style.dash_cap = value, palette, cx))
                })
                .when(edit.animated_width || edit.animated_height, |form| form.child("幅と高さは「描画」欄でキーフレームを編集できます。"))
                .when(edit.animated_stroke, |form| form.child("輪郭線の太さは「描画」欄でキーフレームを編集できます。"))
                .when(kind.supports_stroke() && !edit.animated_stroke, |form| form
                    .child(shape_input_row(cx, "輪郭線の太さ（px）", input(6)))
                    .child(div().text_color(palette.muted).child("空欄で塗りつぶし、0 で非表示。内側に線を描きます。")))
                .when(kind == ShapeKind::Star, |form| form
                    .child(shape_input_row(cx, "星形の膨張（%）", input(4)))
                    .child(div().flex().items_center().gap(px(4.))
                        .child(div().w(px(134.)).flex_shrink_0().child("角丸対象"))
                        .child(controls::button("star-round-both", if edit.shape.star_round_target == StarRoundTarget::Both { "✓ 両方" } else { "両方" }, theme).flex_1()
                            .on_click(cx.listener(|view, _, _, cx| { if let Some(edit) = &mut view.shape_edit { edit.shape.star_round_target = StarRoundTarget::Both; cx.notify(); } })))
                        .child(controls::button("star-round-outer", if edit.shape.star_round_target == StarRoundTarget::OuterOnly { "✓ 外側のみ" } else { "外側のみ" }, theme).flex_1()
                            .on_click(cx.listener(|view, _, _, cx| { if let Some(edit) = &mut view.shape_edit { edit.shape.star_round_target = StarRoundTarget::OuterOnly; cx.notify(); } })))
                        .child(controls::button("star-round-inner", if edit.shape.star_round_target == StarRoundTarget::InnerOnly { "✓ 内側のみ" } else { "内側のみ" }, theme).flex_1()
                            .on_click(cx.listener(|view, _, _, cx| { if let Some(edit) = &mut view.shape_edit { edit.shape.star_round_target = StarRoundTarget::InnerOnly; cx.notify(); } })))))
                .child(shape_input_row(cx, "図形の色", input(3)))
                .child(edit.picker.panel(true, palette, cx))
                .child(div().text_color(palette.muted).child("色は #RRGGBB または #AARRGGBB（先頭のAAは不透明度）"))
                .children(edit.error.as_ref().map(|error| div().text_color(palette.foreground).child(error.clone())))
                .child(div().flex().justify_end().gap(px(6.))
                    .child(file_button("キャンセル", "cancel-shape-edit", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                    .child(file_button("適用", "apply-shape-edit", palette, cx.listener(|view, _, window, cx| apply(view, window, cx))))))))
}

fn line_controls(edit: &Edit, palette: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let theme = palette.theme();
    let path = &edit.line_path;
    let form = div().flex().flex_col().flex_shrink_0().gap(px(6.))
        .child(controls::button("line-mode", if edit.custom_line_path { "幅で指定する直線に戻す" } else { "操作点で編集（折れ線・ベジェ曲線）" }, theme)
            .on_click(cx.listener(|view, _, _, cx| {
                let Some(edit) = &mut view.shape_edit else { return };
                edit.custom_line_path = !edit.custom_line_path;
                cx.notify();
            })));
    if !edit.custom_line_path { return form; }
    form.child(div().flex().gap(px(4.)).children([
        (LineKind::Straight, "折れ線"), (LineKind::QuadraticBezier, "2次ベジェ"), (LineKind::CubicBezier, "3次ベジェ"),
    ].into_iter().map(|(kind, name)| {
        controls::button(name, if kind == path.kind { format!("✓ {name}") } else { name.to_owned() }, theme).flex_1()
            .on_click(cx.listener(move |view, _, _, cx| {
                let Some(edit) = &mut view.shape_edit else { return };
                if let Err(error) = edit.save_point(cx) { edit.error = Some(error); }
                else { edit.line_path.kind = kind; }
                cx.notify();
            }))
    })))
    .child(div().flex().items_center().gap(px(4.)).child(format!("点 {}/{}", edit.node + 1, path.points.len()))
        .children(["前", "次", "追加", "削除"].into_iter().map(|action|
            controls::button(action, action, theme).flex_1().on_click(cx.listener(move |view, _, _, cx| {
                if let Some(edit) = &mut view.shape_edit { edit_point(edit, action, cx); }
            })))))
    .children(["X（px）", "Y（px）", "接線の角度（°）", "入る側の長さ", "出る側の長さ"].into_iter()
        .zip(&edit.point_fields).take(if path.kind == LineKind::CubicBezier { 5 } else { 2 })
        .enumerate().map(|(i, (label, (input, _)))| {
            let min = if i < 3 { -100000. } else { 0. };
            shape_input_row(cx, label, (input, Some((min, 100000., 1.))))
        }))
    .child(controls::button("close-line", if path.closed { "✓ 線を閉じる" } else { "線を閉じる" }, theme)
        .on_click(cx.listener(|view, _, _, cx| {
            if let Some(edit) = &mut view.shape_edit { edit.line_path.closed = !edit.line_path.closed; cx.notify(); }
        })))
    .child(div().flex().gap(px(4.)).children([
        (LineJoin::Round, "丸"), (LineJoin::Bevel, "面取り"), (LineJoin::Miter, "マイター"), (LineJoin::MiterOrBevel, "自動面取り"),
    ].into_iter().enumerate().map(|(i, (join, name))| {
        controls::button(("line-join", i), if join == path.join { format!("✓ {name}") } else { name.to_owned() }, theme).flex_1()
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(edit) = &mut view.shape_edit { edit.line_path.join = join; cx.notify(); }
            }))
    })))
    .when(matches!(path.join, LineJoin::Miter | LineJoin::MiterOrBevel), |form|
        form.child(shape_input_row(cx, "マイター制限（%）", (&edit.path_miter.0, Some((0., 100000., 1.))))))
    .child(shape_input_row(cx, "塗り色（AARRGGBB）", (&edit.path_fill.0, None)))
}

fn shape_choices<T: Copy + PartialEq + 'static, const N: usize>(
    label: &'static str, current: T, choices: [(T, &'static str); N],
    set: fn(&mut Shape, T), palette: Palette, cx: &Context<Gallery>,
) -> gpui::Div {
    div().flex().gap(px(4.)).items_center()
        .child(div().w(px(62.)).flex_shrink_0().child(label))
        .child(div().flex_1().flex().flex_wrap().gap(px(4.)).children(
            choices.into_iter().enumerate().map(|(index, (value, name))| {
                let text = if current == value { format!("✓ {name}") } else { name.to_owned() };
                controls::button((label, index), text, palette.theme()).min_w_0()
                    .w(px(if N == 4 { 76. } else { 102. }))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(edit) = &mut view.shape_edit {
                            set(&mut edit.shape, value);
                            cx.notify();
                        }
                    }))
            })
        ))
}

fn parse_line_style(mut style: LineStyle, pattern: &str, length: &str, offset: &str) -> Result<LineStyle, String> {
    if style.dash_style == LineDashStyle::Custom {
        style.dash_pattern = pattern.parse()?;
    }
    let error = "長さは0～100000%、オフセットは-100000～100000%で指定してください。";
    style.length_rate = crate::input_number(length).ok_or(error)?;
    style.dash_offset = crate::input_number(offset).ok_or(error)?;
    style.validate().then_some(style).ok_or_else(|| error.into())
}

fn superformula_animation_blocks(kind: ShapeKind, animated_m: bool, animated_n: bool) -> bool {
    kind != ShapeKind::Superformula && (animated_m || animated_n)
}

fn superformula_parameter(input: &str, current: f32, animated: bool) -> Option<f32> {
    if animated { Some(current) } else { crate::input_number(input) }
}

fn parse_stroke_thickness(text: &str) -> Option<Option<f32>> {
    let text = text.trim();
    if text.is_empty() { return Some(None); }
    crate::input_number(text).filter(|value| (0.0..=100_000.0).contains(value)).map(Some)
}

fn shape_input_row(cx: &Context<Gallery>, label: &'static str,
    (input, bounds): (&Entity<TextInput>, Option<(f64, f64, f64)>)) -> gpui::Div {
    div().flex().items_center().gap(px(8.)).child(div().w(px(134.)).flex_shrink_0().child(label))
        .child(div().flex_1().child(input.clone()).when_some(bounds, |cell, (min, max, step)| {
            cell.on_scroll_wheel(crate::wheel::field(cx, input, min, max, step))
        }))
}
