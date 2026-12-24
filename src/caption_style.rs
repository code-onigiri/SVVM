use super::{ButtonAction, Gallery, button_click_handler, button_key_handler, file_button, inspector_row, selected_clip_in_project, schedule_autosave, INSPECTOR_LABEL_WIDTH};
use crate::document::{ClipKind, EditCommand, TextAlign, TextBorderJoin, TextDropShadow, TextOuterOutline, TextShadow, TextStyle, TextVerticalAlign, TypewriterDirection};
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px, rgba};
use std::rc::Rc;

const FIELDS: [&str; 10] = ["文字サイズ (1–4096 px)", "文字色 (#RRGGBB / #AARRGGBB)", "縁取り色 (#RRGGBB)", "縁取り幅 (0–1024 px)", "行間 (px)", "最大折り返し幅 (0=無効, px)", "フォント名 (空欄で既定)", "文字表示間隔 (ms, 0=無効)", "文字非表示間隔 (ms, 0=無効)", "文字間隔 (px)"];

pub(super) struct Edit {
    clip_id: u64,
    original: Option<TextStyle>,
    fields: [(Entity<TextInput>, Subscription); FIELDS.len()],
    effects: [(Entity<TextInput>, Subscription); 6],
    pickers: [super::item_color_editor::Picker; 4],
    color_picker_open: Option<usize>,
    outer_outline: bool,
    drop_shadow: bool,
    alignment: TextAlign,
    vertical_alignment: TextVerticalAlign,
    vertical: bool,
    whole_word: bool,
    trim_end_space: bool,
    split_by_character: bool,
    display_direction: TypewriterDirection,
    hide_direction: TypewriterDirection,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    shadow: Option<TextShadow>,
    border_join: TextBorderJoin,
    pub(super) focus: FocusHandle,
    error: Option<&'static str>,
    fit_margin: u8,
    fit_min_size: u16,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &gpui::App) -> bool {
        self.fields.iter().chain(&self.effects).any(|(field, _)| field.read(cx).is_composing())
    }
}

#[derive(Clone, Copy)]
enum Finish { Apply, Reset, Cancel }

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    finish(view, Finish::Cancel, window, cx);
}

fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| matches!(clip.kind, ClipKind::Text)) else { return };
    let original = clip.text_style.clone();
    let default = TextStyle::default();
    let style = original.as_ref().unwrap_or(&default);
    let theme = view.theme;
    let mut field = |text| {
        let input = cx.new(|cx| TextInput::new(text, theme, cx));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            TextInputEvent::Submit => finish(view, Finish::Apply, window, cx),
            TextInputEvent::Cancel => cancel(view, window, cx),
        });
        (input, subscription)
    };
    let fields = [style.font_size.to_string(), if style.fill_alpha == 255 { format!("#{:06X}", style.fill) } else { format!("#{:02X}{:06X}", style.fill_alpha, style.fill) }, format!("#{:06X}", style.outline),
        style.outline_width.to_string(), style.line_spacing.to_string(), style.wrap_width.to_string(), style.font_family.clone(),
        style.display_interval_ms.to_string(), style.hide_interval_ms.to_string(), style.letter_spacing.to_string()].map(&mut field);
    let edge = style.outer_outline.unwrap_or_default();
    let shadow = style.drop_shadow.unwrap_or_default();
    let effects = [
        format!("#{:08X}", edge.color_argb), edge.width.to_string(), format!("#{:08X}", shadow.color_argb),
        shadow.x.to_string(), shadow.y.to_string(), shadow.blur.to_string(),
    ].map(field);
    window.focus(&fields[0].0.read(cx).focus_handle(cx));
    view.caption_style = Some(Edit {
        pickers: [fields[1].0.clone(), fields[2].0.clone(), effects[0].0.clone(), effects[2].0.clone()]
            .map(|input| super::item_color_editor::Picker::new(&input, cx)),
        color_picker_open: None,
        outer_outline: style.outer_outline.is_some(), drop_shadow: style.drop_shadow.is_some(),
        clip_id: clip.id, fields, effects, alignment: style.alignment, vertical_alignment: style.vertical_alignment,
        vertical: style.vertical, whole_word: style.whole_word,
        trim_end_space: style.trim_end_space,
        split_by_character: style.split_by_character,
        display_direction: style.display_direction, hide_direction: style.hide_direction, bold: style.bold, italic: style.italic, underline: style.underline,
        strikethrough: style.strikethrough, shadow: style.shadow, border_join: style.border_join, original, focus: cx.focus_handle(), error: None,
        fit_margin: 10, fit_min_size: 8,
    });
    view.editing = None;
    view.dialogue_menu_open = false;
    cx.notify();
}

fn finish(view: &mut Gallery, action: Finish, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.caption_style else { return };
    let change = match action {
        Finish::Cancel => None,
        Finish::Reset => edit.original.as_ref().map(|_| None),
        Finish::Apply => {
            if edit.is_composing(cx) { return; }
            let mut values = std::array::from_fn(|index| edit.fields[index].0.read(cx).text().trim());
            if edit.shadow.is_some() { values[3] = "0"; }
            let effects = std::array::from_fn(|index| edit.effects[index].0.read(cx).text().trim());
            match parse_style(values, edit.alignment, edit.vertical_alignment, edit.display_direction, edit.hide_direction, edit.bold, edit.italic, edit.underline, edit.strikethrough, effects, edit.outer_outline, edit.drop_shadow) {
                Ok(mut style) => {
                    style.shadow = edit.shadow;
                    style.vertical = edit.vertical;
                    style.trim_end_space = edit.trim_end_space;
                    style.split_by_character = edit.split_by_character;
                    style.whole_word = edit.whole_word && style.wrap_width != 0;
                    if style.outline_width > 0 { style.border_join = edit.border_join; }
                    (&style != edit.original.as_ref().unwrap_or(&TextStyle::default())).then_some(Some(style))
                }
                Err(error) => { edit.error = Some(error); cx.notify(); return; }
            }
        }
    };
    if let Some(style) = change {
        let reset = style.is_none();
        let command = EditCommand::SetTextStyle { clip_id: edit.clip_id, style };
        if view.history.execute(&mut view.project, command).is_err() {
            edit.error = Some("書式を適用できませんでした。値の範囲を確認してください。");
            cx.notify();
            return;
        }
        view.status = if reset { "字幕の書式を既定に戻しました" } else { "字幕の書式を変更しました" };
        schedule_autosave(view, cx);
    }
    view.caption_style = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn parse_style(
    [size, fill, outline, border, spacing, wrap_width, family, display_interval, hide_interval, letter_spacing]: [&str; FIELDS.len()],
    alignment: TextAlign,
    vertical_alignment: TextVerticalAlign,
    display_direction: TypewriterDirection,
    hide_direction: TypewriterDirection,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    [outer_color, outer_width, shadow_color, shadow_x, shadow_y, shadow_blur]: [&str; 6],
    outer_enabled: bool,
    drop_enabled: bool,
) -> Result<TextStyle, &'static str> {
    let fill = crate::ymmp::parse_argb_hex(fill)
        .ok_or("文字色は #RRGGBB または #AARRGGBB 形式で入力してください。")?;
    let outline = crate::ymmp::parse_argb_hex(outline)
        .filter(|_| outline.len() == 7)
        .ok_or("縁取り・影の色は #RRGGBB 形式で入力してください。")?;
    let outer_outline = if outer_enabled {
        Some(TextOuterOutline {
            color_argb: crate::ymmp::parse_argb_hex(outer_color)
                .ok_or("外縁取り色は #RRGGBB または #AARRGGBB 形式で入力してください。")?,
            width: crate::normalize_number(outer_width).parse().ok().filter(|n| (1..=500).contains(n))
                .ok_or("外縁取り幅は 1–500 の整数で入力してください。")?,
        })
    } else { None };
    let drop_shadow = if drop_enabled {
        Some(TextDropShadow {
            color_argb: crate::ymmp::parse_argb_hex(shadow_color)
                .ok_or("影色は #RRGGBB または #AARRGGBB 形式で入力してください。")?,
            x: crate::normalize_number(shadow_x).parse().ok().filter(|n| (-4096..=4096).contains(n))
                .ok_or("影の X 位置は −4096–4096 の整数で入力してください。")?,
            y: crate::normalize_number(shadow_y).parse().ok().filter(|n| (-4096..=4096).contains(n))
                .ok_or("影の Y 位置は −4096–4096 の整数で入力してください。")?,
            blur: crate::normalize_number(shadow_blur).parse().ok().filter(|n| *n <= 250)
                .ok_or("影のぼかしは 0–250 の整数で入力してください。")?,
        })
    } else { None };
    if !crate::document::valid_font_family(family) {
        return Err("フォント名は改行を含めず、256バイト以内で入力してください。");
    }
    Ok(TextStyle {
        font_family: family.into(),
        font_size: crate::normalize_number(size).parse().ok().filter(|n| (1..=TextStyle::MAX_FONT_SIZE).contains(n))
            .ok_or("文字サイズは 1–4096 の整数で入力してください。")?,
        fill: fill & 0x00ff_ffff,
        fill_alpha: (fill >> 24) as u8,
        outline: outline & 0x00ff_ffff,
        shadow: None,
        outer_outline,
        drop_shadow,
        border_join: TextBorderJoin::Round,
        outline_width: crate::normalize_number(border).parse().ok().filter(|n| *n <= TextStyle::MAX_OUTLINE)
            .ok_or("縁取り幅は 0–1024 の整数で入力してください。")?,
        line_spacing: crate::normalize_number(spacing).parse().map_err(|_| "行間は 0–65535 の整数で入力してください。")?,
        wrap_width: crate::normalize_number(wrap_width).parse().ok().filter(|width| *width <= 100_000)
            .ok_or("最大折り返し幅は 0–100000 の整数で入力してください。")?,
        bold,
        italic,
        underline,
        strikethrough,
        alignment,
        vertical_alignment,
        display_interval_ms: crate::normalize_number(display_interval).parse::<f64>().ok()
            .filter(|value| value.is_finite() && (0.0..=100_000.0).contains(value))
            .ok_or("文字表示間隔は 0–100000 ミリ秒で入力してください。")?,
        hide_interval_ms: crate::normalize_number(hide_interval).parse::<f64>().ok()
            .filter(|value| value.is_finite() && (0.0..=100_000.0).contains(value))
            .ok_or("文字非表示間隔は 0–100000 ミリ秒で入力してください。")?,
        letter_spacing: crate::normalize_number(letter_spacing).parse::<f64>().ok()
            .filter(|value| value.is_finite() && (-100_000.0..=100_000.0).contains(value))
            .ok_or("文字間隔は −100000–100000 px の数値で入力してください。")?,
        display_direction,
        hide_direction,
        vertical: false,
        whole_word: false,
        trim_end_space: false,
        split_by_character: false,
    })
}

fn toggled_style(style: &TextStyle, field: fn(&mut TextStyle) -> &mut bool) -> TextStyle {
    let mut next = style.clone();
    let value = field(&mut next);
    *value = !*value;
    next
}

pub(super) fn property(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let default = TextStyle::default();
    let Some((_, clip)) = selected_clip_in_project(view) else { return div() };
    let style = clip.text_style.as_ref().unwrap_or(&default);
    let toggle = |id, label, checked, field: fn(&mut TextStyle) -> &mut bool| {
        let action = cx.listener(move |view, _, _, cx| {
            let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| matches!(clip.kind, ClipKind::Text)) else { return };
            let default = TextStyle::default();
            let current = clip.text_style.as_ref().unwrap_or(&default);
            let style = toggled_style(current, field);
            let command = EditCommand::SetTextStyle { clip_id: clip.id, style: Some(style) };
            if view.history.execute(&mut view.project, command).is_ok() {
                schedule_autosave(view, cx);
                cx.notify();
            }
        });
        super::inspector_toggle_cell(id, label, checked, INSPECTOR_LABEL_WIDTH, palette, Rc::new(action))
    };
    let emphasis = inspector_row()
        .child(toggle("caption-bold", "太字", style.bold, |s| &mut s.bold))
        .child(toggle("caption-italic", "斜体", style.italic, |s| &mut s.italic));
    let decorations = inspector_row()
        .child(toggle("caption-underline", "下線", style.underline, |s| &mut s.underline))
        .child(toggle("caption-strikethrough", "取り消し線", style.strikethrough, |s| &mut s.strikethrough));
    let trim = toggle("caption-trim", "行末空白を除く", style.trim_end_space, |s| &mut s.trim_end_space);
    let split = toggle("caption-split", "文字ごとに分割", style.split_by_character, |s| &mut s.split_by_character);
    div().flex().flex_col().flex_shrink_0()
        .child(inspector_row().child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child("書式"))
            .child(div().w(px(12.)))
            .child(controls::color_swatch(rgba((style.fill << 8) | u32::from(style.fill_alpha)), palette.theme()))
            .child(div().ml(px(7.)).flex_1().min_w_0().truncate().child(if style.font_family.is_empty() { "既定".to_owned() } else { style.font_family.clone() }))
            .child(file_button("書式設定…", "edit-caption-style", palette, cx.listener(|view, _, window, cx| open(view, window, cx)))))
        .map(|mut rows| {
            if !clip.is_caption() { return rows.child(super::NumberField::FontSize.row(view, clip, palette, cx)); }
            use super::Property::*;
            for (label, property, min, max, unit) in [
                ("文字サイズ", TextSize, 1., 256., "px"), ("行の高さ", TextHeight, 100., 200., "%"),
                ("文字間隔", TextSpacing, -20., 100., "px"), ("折り返し幅", TextWidth, 0., view.project.width as f32, "px"),
            ] {
                let value = property.value(view);
                rows = rows.child(super::property_row(view, clip.id, label, property, value,
                    value.min(min), value.max(max), unit, palette, clip.keyframes(property.model_property()), cx));
            }
            rows
        })
        .child(emphasis)
        .child(decorations)
        .child(inspector_row().child(trim))
        .when(clip.is_caption(), |rows| rows.child(inspector_row().child(split)))
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let toggle = |id: &'static str, label: &'static str, checked, field: fn(&mut Edit) -> &mut bool| {
        let action: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
            if let Some(edit) = &mut view.caption_style {
                let flag = field(edit);
                *flag = !*flag;
                cx.notify();
            }
        }));
        controls::check_box(id, label, checked, theme).focusable().tab_stop(true)
            .on_click(button_click_handler(action.clone())).on_key_down(button_key_handler(action))
    };
    let picker_button = |index: usize| {
        file_button("色", ("caption-picker", index), palette, cx.listener(move |view, _, _, cx| {
            if let Some(edit) = &mut view.caption_style {
                edit.color_picker_open = (edit.color_picker_open != Some(index)).then_some(index);
                cx.notify();
            }
        }))
    };
    div().absolute().inset_0().occlude().bg(rgba(0x00000050))
        .flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("caption-style").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(470.)).max_w_full().max_h_full().min_h_0().flex().flex_col().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header("テキストの書式設定", theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().id("style-fields").flex().flex_col().min_h_0().gap(px(6.)).p(px(12.)).text_size(px(12.)).overflow_y_scroll()
                .child(div().flex().items_center().gap(px(6.))
                    .child(file_button(format!("安全余白: {}%", edit.fit_margin), "caption-fit-margin", palette, cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.caption_style { edit.fit_margin = match edit.fit_margin { 5 => 10, 10 => 15, _ => 5 }; cx.notify(); }
                    })))
                    .child(file_button(format!("最小文字: {}px", edit.fit_min_size), "caption-fit-min-size", palette, cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.caption_style { edit.fit_min_size = match edit.fit_min_size { 8 => 12, 12 => 16, _ => 8 }; cx.notify(); }
                    })))
                    .child(file_button("画面内に自動調整", "caption-auto-fit", palette, cx.listener(|view, _, _, cx| {
                        let Some((_, clip)) = selected_clip_in_project(view) else { return };
                        let mut style = clip.text_style.clone().unwrap_or_default();
                        let text = clip.name.clone();
                        let (width, height) = (view.project.width, view.project.height);
                        let Some(edit) = &mut view.caption_style else { return };
                        let fits = crate::caption_layout::auto_fit(&mut style, &text, width, height, edit.fit_margin, edit.fit_min_size);
                        edit.fields[0].0.update(cx, |field, cx| field.set_text(style.font_size.to_string(), cx));
                        edit.fields[5].0.update(cx, |field, cx| field.set_text(style.wrap_width.to_string(), cx));
                        edit.error = (!fits).then_some("最小文字サイズでも画面内に収まりません。");
                        cx.notify();
                    })))
                )
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(163.)).child("装飾"))
                    .children([(None, TextBorderJoin::Round, "縁取り"), (None, TextBorderJoin::MiterOrBevel, "角縁取り"),
                        (Some(TextShadow::Normal), TextBorderJoin::Round, "影"), (Some(TextShadow::Light), TextBorderJoin::Round, "薄い影")]
                        .into_iter().enumerate().map(|(index, (shadow, join, label))| {
                            let select: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                                if let Some(edit) = &mut view.caption_style { edit.shadow = shadow; edit.border_join = join; cx.notify(); }
                            }));
                            controls::radio_button(("caption-shadow", index), label, edit.shadow == shadow && edit.border_join == join, true, theme)
                                .on_click(button_click_handler(select.clone())).on_key_down(button_key_handler(select))
                        })))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(163.)).child("追加装飾"))
                    .child(toggle("caption-outer-outline", "外縁取り", edit.outer_outline, |e| &mut e.outer_outline))
                    .child(toggle("caption-drop-shadow", "ドロップシャドウ", edit.drop_shadow, |e| &mut e.drop_shadow)))
                .child(div().flex().items_center().gap(px(6.)).child(div().w(px(163.)).child("かんたんスタイル"))
                    .children([
                        ("バラエティ", ["#FFFFFFFF", "#000000", "5"], true, ["#FFFFD400", "4", "#D9000000", "5", "5", "3"]),
                        ("映画字幕", ["#FFFFFFFF", "#000000", "3"], false, ["#FF000000", "3", "#CC000000", "2", "3", "2"]),
                        ("ネオン", ["#FFFF4DFF", "#180022", "2"], true, ["#FF00E5FF", "5", "#CC12002A", "0", "2", "8"]),
                    ].into_iter().enumerate().map(|(index, (label, colors, outer, effects))| {
                        let action = cx.listener(move |view, _, _, cx| {
                            if let Some(edit) = &mut view.caption_style {
                                for ((input, _), value) in edit.fields[1..4].iter().zip(colors).chain(edit.effects.iter().zip(effects)) {
                                    input.update(cx, |field, cx| field.set_text(value.to_owned(), cx));
                                }
                                edit.outer_outline = outer;
                                edit.drop_shadow = true;
                                edit.shadow = None;
                                edit.border_join = TextBorderJoin::Round;
                                edit.error = None;
                                cx.notify();
                            }
                        });
                        file_button(label, ("caption-look", index), palette, action)
                    })))
                .children([
                    (edit.outer_outline, "外縁取り色 (RGB / ARGB)", Some(2), 0., 0.),
                    (edit.outer_outline, "外縁取り幅 (1–500 px)", None, 1., 500.),
                    (edit.drop_shadow, "影色 (RGB / ARGB)", Some(3), 0., 0.),
                    (edit.drop_shadow, "影 X (px)", None, -4096., 4096.),
                    (edit.drop_shadow, "影 Y (px)", None, -4096., 4096.),
                    (edit.drop_shadow, "影のぼかし (px)", None, 0., 250.),
                ].into_iter().zip(&edit.effects).filter(|((enabled, ..), _)| *enabled).map(|((_, label, picker, min, max), (field, _))| {
                    div().id(("style-field", field.entity_id())).flex().flex_col().flex_shrink_0().gap(px(4.))
                        .when(picker.is_none(), |row| row.on_scroll_wheel(crate::wheel::field(cx, field, min, max, 1.)))
                        .child(div().flex().items_center().gap(px(8.)).child(div().w(px(163.)).flex_shrink_0().child(label)).child(field.clone())
                            .when_some(picker, |row, index| row.child(picker_button(index))))
                        .when_some(picker.filter(|i| Some(*i) == edit.color_picker_open), |row, i| {
                            row.child(edit.pickers[i].panel(true, palette, cx))
                        })
                }))
                .children(FIELDS.into_iter().zip(&edit.fields).enumerate()
                    .filter(|(index, _)| *index != 3 || edit.shadow.is_none())
                    .map(|(index, (label, (field, _)))| {
                    let label = match index {
                        2 if edit.shadow.is_some() => "影の色 (#RRGGBB)",
                        4 if edit.vertical => "列間 (px)",
                        5 if edit.vertical => "折り返し高さ (0=無効, px)",
                        _ => label,
                    };
                    let bounds = match index {
                        0 => Some((1., f64::from(TextStyle::MAX_FONT_SIZE), 1.)),
                        3 => Some((0., f64::from(TextStyle::MAX_OUTLINE), 1.)),
                        4 => Some((0., 65535., 1.)),
                        5 => Some((0., 100000., 1.)),
                        7 | 8 => Some((0., 100000., 0.1)),
                        9 => Some((-100000., 100000., 0.1)),
                        _ => None,
                    };
                    div().id(("style-field", field.entity_id())).flex().flex_col().flex_shrink_0().gap(px(4.))
                        .when_some(bounds, |row, (min, max, step)| row.on_scroll_wheel(crate::wheel::field(cx, field, min, max, step)))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().w(px(163.)).flex_shrink_0().child(label)).child(field.clone())
                            .when(index == 1 || index == 2, |row| {
                                let field = field.clone();
                                row.child(div().flex().gap(px(3.)).children(
                                    [0xff000000_u32, 0xffffffff, 0xffff0000, 0xff00ff00, 0xff0000ff, 0x80000000]
                                        .into_iter().filter(|color| index == 1 || color >> 24 == 255).map(|color| {
                                            let field = field.clone();
                                            let value = if index == 1 { format!("#{color:08X}") } else { format!("#{:06X}", color & 0x00ff_ffff) };
                                            div().id((if index == 1 { "caption-fill" } else { "caption-outline" }, color)).w(px(16.)).h(px(16.)).border_1()
                                                .border_color(palette.border).bg(rgba(color.rotate_left(8))).cursor_pointer()
                                                .on_click(cx.listener(move |_, _, _, cx| field.update(cx, |input, cx| input.set_text(value.clone(), cx))))
                                        })
                                )).child(picker_button(index - 1))
                            }))
                        .when(index == 1 || index == 2, |row| {
                            let picker_index = index - 1;
                            if edit.color_picker_open == Some(picker_index) {
                                row.child(edit.pickers[picker_index].panel(index == 1, palette, cx))
                            } else {
                                row
                            }
                        })
                }))
                .child(div().flex().items_center().gap(px(16.)).flex_shrink_0()
                    .child(toggle("caption-vertical-writing", "縦書き", edit.vertical, |e| &mut e.vertical))
                    .child(toggle("caption-whole-word", "単語の途中で折り返さない", edit.whole_word, |e| &mut e.whole_word))
                    .child(toggle("caption-trim-end", "行末空白を除く", edit.trim_end_space, |e| &mut e.trim_end_space))
                    .child(toggle("caption-split-dialog", "文字ごとに分割", edit.split_by_character, |e| &mut e.split_by_character)))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(163.)).child("横位置"))
                    .children([(TextAlign::Left, "左端"), (TextAlign::Center, "中央"), (TextAlign::Right, "右端")]
                        .into_iter().map(|(align, label)| {
                            let select: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                                if let Some(edit) = &mut view.caption_style { edit.alignment = align; cx.notify(); }
                            }));
                            controls::radio_button(("caption-horizontal", align as usize), label, edit.alignment == align, true, theme)
                                .on_click(button_click_handler(select.clone())).on_key_down(button_key_handler(select))
                        })))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(163.)).child("縦位置"))
                    .children([(TextVerticalAlign::Top, "上端"), (TextVerticalAlign::Center, "中央"), (TextVerticalAlign::Bottom, "下端")]
                        .into_iter().map(|(align, label)| {
                            let select: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                                if let Some(edit) = &mut view.caption_style { edit.vertical_alignment = align; cx.notify(); }
                            }));
                            controls::radio_button(("caption-vertical", align as usize), label, edit.vertical_alignment == align, true, theme)
                                .on_click(button_click_handler(select.clone())).on_key_down(button_key_handler(select))
                        })))
                .children([
                    ("表示方向", edit.display_direction, true),
                    ("非表示方向", edit.hide_direction, false),
                ].into_iter().map(|(label, direction, display)| {
                    div().flex().items_center().gap(px(8.))
                        .child(div().w(px(163.)).flex_shrink_0().child(label))
                        .children([
                            (TypewriterDirection::FromFirst, "先頭から"),
                            (TypewriterDirection::FromLast, "末尾から"),
                            (TypewriterDirection::Random, "ランダム"),
                        ].into_iter().enumerate().map(|(index, (value, choice))| {
                            let select: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                                if let Some(edit) = &mut view.caption_style {
                                    if display { edit.display_direction = value; } else { edit.hide_direction = value; }
                                    cx.notify();
                                }
                            }));
                            let id = if display { "caption-display-direction" } else { "caption-hide-direction" };
                            controls::radio_button((id, index), choice, direction == value, true, theme)
                                .on_click(button_click_handler(select.clone())).on_key_down(button_key_handler(select))
                        }))
                }))
                .child(div().flex().gap(px(16.))
                    .child(toggle("caption-bold", "太字", edit.bold, |e| &mut e.bold))
                    .child(toggle("caption-italic", "斜体", edit.italic, |e| &mut e.italic))
                    .child(toggle("caption-underline", "下線", edit.underline, |e| &mut e.underline))
                    .child(toggle("caption-strikethrough", "取り消し線", edit.strikethrough, |e| &mut e.strikethrough))))
            .children(edit.error.map(|error| div().flex_shrink_0().px(px(12.)).pb(px(6.)).text_size(px(12.)).text_color(palette.foreground).child(error)))
            .child(div().flex().flex_shrink_0().gap(px(6.)).px(px(12.)).pb(px(12.))
                .children([(Finish::Reset, "既定に戻す"), (Finish::Cancel, "キャンセル"), (Finish::Apply, "適用")]
                    .into_iter().map(|(action, label)| {
                        file_button(label, label, palette, cx.listener(move |view, _, window, cx| finish(view, action, window, cx)))
                            .into_any_element()
                    })))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_fields_accept_rgb_and_argb_but_keep_outline_rgb() {
        let settings = ["36", "#00aA1b", "#000000", "2", "4", "0", "源ノ明朝 JP", "0", "0", "-1.25"];
        let style = parse_style(settings, TextAlign::Right, TextVerticalAlign::Bottom, TypewriterDirection::FromFirst, TypewriterDirection::FromLast, true, true, true, true, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).unwrap();
        assert!(style.italic && style.underline && style.strikethrough);
        assert_eq!(style.font_family, "源ノ明朝 JP");
        assert_eq!((style.display_interval_ms, style.hide_interval_ms, style.display_direction, style.hide_direction),
            (0.0, 0.0, TypewriterDirection::FromFirst, TypewriterDirection::FromLast));
        assert_eq!(style.letter_spacing, -1.25);
        assert_eq!((style.fill, style.fill_alpha, style.outline, style.alignment, style.vertical_alignment, style.bold, style.wrap_width),
            (0x00AA1B, 255, 0, TextAlign::Right, TextVerticalAlign::Bottom, true, 0));

        let mut values = settings;
        values[1] = "#8000AA1B";
        values[9] = "0.375";
        let style = parse_style(values, TextAlign::Left, TextVerticalAlign::Top, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).unwrap();
        assert_eq!(style.letter_spacing, 0.375);

        let style = parse_style(values, TextAlign::Right, TextVerticalAlign::Top, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).unwrap();
        assert_eq!((style.fill, style.fill_alpha), (0x00AA1B, 128));

        for bad in ["#-0AA1B", "#GGAA1B", "00AA1B", "#1234567"] {
            values[1] = bad;
            assert!(parse_style(values, TextAlign::Right, TextVerticalAlign::Center, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).is_err(), "accepted {bad}");
        }
        values[1] = "#00AA1B";
        values[2] = "#80000000";
        assert!(parse_style(values, TextAlign::Right, TextVerticalAlign::Center, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).is_err());
        values[2] = "#000000";
        values[5] = "100001";
        assert!(parse_style(values, TextAlign::Left, TextVerticalAlign::Top, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).is_err());
        values[5] = "0";
        for invalid in ["-1", "100000.01", "NaN", "inf"] {
            values[7] = invalid;
            assert!(parse_style(values, TextAlign::Left, TextVerticalAlign::Top, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).is_err(), "accepted {invalid}");
        }
        values[9] = "100000.01";
        assert!(parse_style(values, TextAlign::Left, TextVerticalAlign::Top, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).is_err());
        values[9] = "NaN";
        assert!(parse_style(values, TextAlign::Left, TextVerticalAlign::Top, TypewriterDirection::FromFirst, TypewriterDirection::FromFirst, false, false, false, false, ["#FF000000", "3", "#99000000", "4", "4", "3"], false, false).is_err());
    }

    #[test]
    fn additional_paint_controls_validate_only_when_enabled() {
        let fields = ["36", "#FFFFFF", "#000000", "0", "4", "0", "", "0", "0", "0"];
        let defaults = ["#FF000000", "3", "#99000000", "4", "4", "3"];
        let parse = |effects, outer, drop| parse_style(
            fields, TextAlign::Center, TextVerticalAlign::Bottom, TypewriterDirection::FromFirst,
            TypewriterDirection::FromLast, false, false, false, false, effects, outer, drop,
        );
        assert!(parse(["bad", "0", "bad", "99999", "-99999", "999"], false, false).is_ok());
        assert!(parse(["bad", "0", "bad", "99999", "-99999", "999"], true, false).is_err());
        assert!(parse(defaults, false, true).is_ok());
        let style = parse(["#8000FFFF", "3", "#99000000", "-12", "24", "8"], true, true).unwrap();
        assert_eq!(style.outer_outline.unwrap().color_argb, 0x8000ffff);
        assert_eq!(style.drop_shadow.unwrap().x, -12);
    }

    #[test]
    fn toggling_style_flags_keeps_each_value_independent() {
        let original = TextStyle::default();
        let bold = toggled_style(&original, |style| &mut style.bold);
        let italic = toggled_style(&original, |style| &mut style.italic);
        assert!(!original.bold && !original.italic);
        assert!(bold.bold && !bold.italic);
        assert!(!italic.bold && italic.italic);
    }
}
